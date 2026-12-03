//! Tests of the file dialogs' client: the options it sends, and the whole
//! conversation with a bus, against a scripted fake over a socket pair and
//! against a private `dbus-daemon` with a fake portal on it.
//!
//! What a real desktop's dialog looks like cannot be tested here: no test
//! clicks a real portal backend.

use std::io::{Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags};

use super::*;
use crate::dbus::message::Message;
use crate::x11::wait::wait;

const LIMIT: Duration = Duration::from_secs(10);

// ---------------------------------------------------------------------------
// What is sent.

fn get<'a>(options: &'a [(String, Value)], key: &str) -> Option<&'a Value> {
    options
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value)
}

fn patterns(filter: &Value) -> Vec<String> {
    let Value::Struct(parts) = filter else {
        panic!("a filter is a struct");
    };
    let Value::Array { items, .. } = &parts[1] else {
        panic!("the patterns are an array");
    };
    items
        .iter()
        .map(|item| match item {
            Value::Struct(pair) => {
                assert_eq!(pair[0], Value::UInt32(0), "globs only");
                pair[1].as_str().expect("a pattern").to_owned()
            }
            other => panic!("{other:?}"),
        })
        .collect()
}

#[test]
fn patterns_match_whatever_the_case_of_the_letters() {
    assert_eq!(glob("wav"), "*.[wW][aA][vV]");
    assert_eq!(glob("mp3"), "*.[mM][pP]3");
    assert_eq!(glob("c++"), "*.[cC]++");
    assert_eq!(glob("a*b?[c]"), "*.[aA][*][bB][?][[][cC][]]");
}

#[test]
fn an_open_dialog_sends_its_filters_and_flags() {
    let dialog = FileDialog::new()
        .with_filter("Audio", ["wav", ".flac"])
        .with_filter("Everything", [""; 0])
        .multiple();
    let sent = options(DialogKind::OpenFiles, &dialog, "tok");
    assert_eq!(get(&sent, "handle_token"), Some(&Value::text("tok")));
    assert_eq!(get(&sent, "modal"), Some(&Value::Bool(true)));
    assert_eq!(get(&sent, "multiple"), Some(&Value::Bool(true)));
    assert_eq!(get(&sent, "directory"), None);
    assert_eq!(get(&sent, "current_name"), None);
    let Some(Value::Array { items, element }) = get(&sent, "filters") else {
        panic!("filters are sent");
    };
    assert_eq!(element, "(sa(us))");
    assert_eq!(
        patterns(&items[0]),
        ["*.[wW][aA][vV]", "*.[fF][lL][aA][cC]"]
    );
    assert_eq!(patterns(&items[1]), ["*"]);
    // The first is the one chosen at the start.
    assert_eq!(get(&sent, "current_filter"), Some(&items[0]));
    assert_eq!(items[0].signature(), "(sa(us))");
    // The options of a dialog are a dictionary the bus takes.
    let mut writer = crate::dbus::wire::Writer::new(false);
    writer.value(&Value::vardict(sent)).expect("marshals");
}

#[test]
fn a_single_file_dialog_has_no_multiple_and_a_folder_dialog_no_filters() {
    let dialog = FileDialog::new().with_filter("Audio", ["wav"]);
    let sent = options(DialogKind::OpenFiles, &dialog, "t");
    assert_eq!(get(&sent, "multiple"), None);
    let sent = options(DialogKind::PickFolder, &dialog.clone().multiple(), "t");
    assert_eq!(get(&sent, "directory"), Some(&Value::Bool(true)));
    assert_eq!(get(&sent, "filters"), None);
    assert_eq!(get(&sent, "current_filter"), None);
    assert_eq!(get(&sent, "multiple"), None);
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_save_dialog_sends_the_name_and_the_folder_if_it_is_there() {
    let dialog = FileDialog::new()
        .with_file_name("song\0.wav")
        .in_folder("/");
    let sent = options(DialogKind::SaveFile, &dialog, "t");
    // A nul cannot be on the bus: the name ends there.
    assert_eq!(get(&sent, "current_name"), Some(&Value::text("song")));
    // A folder is the bytes of its path and a nul.
    let Some(Value::Array { items, element }) = get(&sent, "current_folder") else {
        panic!("the folder is sent");
    };
    assert_eq!(element, "y");
    assert_eq!(items, &[Value::Byte(b'/'), Value::Byte(0)]);
    // A folder that is not there is left to the portal.
    let missing = FileDialog::new().in_folder("/no/such/folder/for/a/test");
    assert_eq!(
        get(
            &options(DialogKind::SaveFile, &missing, "t"),
            "current_folder"
        ),
        None
    );
    // A relative one is made absolute.
    let here = FileDialog::new().in_folder(".");
    let sent = options(DialogKind::OpenFiles, &here, "t");
    let Some(Value::Array { items, .. }) = get(&sent, "current_folder") else {
        panic!("the folder is sent");
    };
    assert_eq!(items[0], Value::Byte(b'/'));
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_name_with_no_extension_gets_the_first_filters_unless_that_file_exists() {
    let dialog = FileDialog::new().with_filter("Presets", ["mbpreset", "json"]);
    let folder = std::env::temp_dir().join(format!("manguebyte-dialog-ext-{}", std::process::id()));
    std::fs::create_dir_all(&folder).expect("a folder");
    let made = |name: &str| folder.join(name);
    assert_eq!(
        with_default_extension(made("song"), &dialog),
        made("song.mbpreset")
    );
    // A name with an extension is the person's.
    assert_eq!(
        with_default_extension(made("song.txt"), &dialog),
        made("song.txt")
    );
    // The file that would be overwritten without the person being asked.
    std::fs::write(made("taken.mbpreset"), b"x").expect("a file");
    assert_eq!(
        with_default_extension(made("taken"), &dialog),
        made("taken")
    );
    // No filter, no extension.
    assert_eq!(
        with_default_extension(made("song"), &FileDialog::new()),
        made("song")
    );
    std::fs::remove_dir_all(&folder).expect("cleaned up");
}

#[test]
fn failures_are_said_in_words() {
    let error = |name: &str, text: &str| Message {
        error_name: Some(name.into()),
        body: vec![Value::text(text)],
        reply_serial: Some(1),
        ..Message::call(1, "a.b", "/a", "a.b", "M", Vec::new())
    };
    let unknown = failure(
        &error("org.freedesktop.DBus.Error.ServiceUnknown", "x"),
        true,
    );
    assert!(
        unknown.to_string().contains("no desktop portal"),
        "{unknown}"
    );
    let none = failure(&error("org.freedesktop.DBus.Error.InvalidArgs", "x"), true);
    assert!(none.to_string().contains("no file chooser"), "{none}");
    // The same error to a dialog's own request is the portal's word.
    let invalid = failure(
        &error("org.freedesktop.DBus.Error.InvalidArgs", "bad\noption"),
        false,
    );
    assert!(
        invalid.to_string().contains("InvalidArgs: badoption"),
        "{invalid}"
    );
    assert!(matches!(invalid, WindowError::DialogService(_)));
}

// ---------------------------------------------------------------------------
// A scripted bus over a socket pair.

/// The other end: it plays the bus (the authentication, `Hello`, the
/// matches) and, as the script says, the portal.
struct Peer {
    stream: UnixStream,
    input: Vec<u8>,
    serial: u32,
    big: bool,
}

const PORTAL_NAME: &str = ":1.7";

impl Peer {
    fn new(stream: UnixStream) -> Peer {
        stream.set_read_timeout(Some(LIMIT)).expect("a limit");
        Peer {
            stream,
            input: Vec::new(),
            serial: 100,
            big: false,
        }
    }

    fn fill(&mut self) -> bool {
        let mut chunk = [0u8; 4096];
        match self.stream.read(&mut chunk) {
            Ok(0) | Err(_) => false,
            Ok(count) => {
                self.input.extend_from_slice(&chunk[..count]);
                true
            }
        }
    }

    fn line(&mut self) -> String {
        loop {
            if let Some(end) = self.input.windows(2).position(|pair| pair == b"\r\n") {
                let line: Vec<u8> = self.input.drain(..end + 2).take(end).collect();
                return String::from_utf8(line).expect("text");
            }
            assert!(self.fill(), "the client went away in the authentication");
        }
    }

    /// The next message, or `None` once the client has closed the socket.
    fn read(&mut self) -> Option<Message> {
        loop {
            if let Ok(Some(len)) = Message::frame_len(&self.input) {
                if self.input.len() >= len {
                    let bytes: Vec<u8> = self.input.drain(..len).collect();
                    return Some(Message::decode(&bytes).expect("the client sends valid messages"));
                }
            }
            if !self.fill() {
                return None;
            }
        }
    }

    fn send(&mut self, mut message: Message) {
        self.serial += 1;
        message.serial = self.serial;
        let bytes = message.encode(self.big).expect("encodes");
        // The client may have gone: a script that ends early is not an error.
        let _ = self.stream.write_all(&bytes);
    }

    fn reply(&mut self, to: &Message, sender: &str, body: Vec<Value>) {
        self.send(Message {
            kind: Kind::MethodReturn,
            reply_serial: Some(to.serial),
            sender: Some(sender.into()),
            destination: Some(":1.42".into()),
            body,
            ..Message::blank(Kind::Signal, 0)
        });
    }

    fn fail(&mut self, to: &Message, sender: &str, name: &str, text: &str) {
        self.send(Message {
            kind: Kind::Error,
            reply_serial: Some(to.serial),
            error_name: Some(name.into()),
            sender: Some(sender.into()),
            body: vec![Value::text(text)],
            ..Message::blank(Kind::Signal, 0)
        });
    }

    fn signal(
        &mut self,
        sender: &str,
        path: &str,
        interface: &str,
        member: &str,
        body: Vec<Value>,
    ) {
        self.send(Message {
            kind: Kind::Signal,
            path: Some(path.into()),
            interface: Some(interface.into()),
            member: Some(member.into()),
            sender: Some(sender.into()),
            body,
            ..Message::blank(Kind::Signal, 0)
        });
    }

    /// The authentication and `Hello`.
    fn handshake(&mut self) {
        assert_eq!(
            self.read_nul_and_auth(),
            format!("AUTH EXTERNAL {}", external_for_this_user())
        );
        self.stream
            .write_all(b"OK 0123456789abcdef0123456789abcdef\r\n")
            .expect("writes");
        assert_eq!(self.line(), "BEGIN");
        let hello = self.read().expect("Hello");
        assert_eq!(hello.member.as_deref(), Some("Hello"));
        assert_eq!(hello.destination.as_deref(), Some("org.freedesktop.DBus"));
        self.reply(&hello, "org.freedesktop.DBus", vec![Value::text(":1.42")]);
    }

    fn read_nul_and_auth(&mut self) -> String {
        let line = self.line();
        line.strip_prefix('\0')
            .expect("a nul byte first")
            .to_owned()
    }

    /// The next call that is not a match rule, which are answered.
    fn call(&mut self) -> Message {
        loop {
            let message = self.read().expect("the client's next call");
            if message.member.as_deref() == Some("AddMatch") {
                self.reply(&message, "org.freedesktop.DBus", Vec::new());
                continue;
            }
            return message;
        }
    }

    /// Answers the question of the chooser's version.
    fn version(&mut self, version: u32) {
        let call = self.call();
        assert_eq!(call.member.as_deref(), Some("Get"));
        assert_eq!(
            call.destination.as_deref(),
            Some("org.freedesktop.portal.Desktop")
        );
        assert_eq!(
            call.interface.as_deref(),
            Some("org.freedesktop.DBus.Properties")
        );
        assert_eq!(
            call.body[0],
            Value::text("org.freedesktop.portal.FileChooser")
        );
        assert_eq!(call.body[1], Value::text("version"));
        self.reply(
            &call,
            PORTAL_NAME,
            vec![Value::variant(Value::UInt32(version))],
        );
    }

    /// Takes the dialog's call, answers with the request's path, and gives
    /// both back.
    fn open(&mut self) -> (Message, String) {
        let call = self.call();
        let options = call.body[2].clone();
        let token = options
            .lookup("handle_token")
            .and_then(Value::as_str)
            .expect("a token");
        let handle = format!("/org/freedesktop/portal/desktop/request/1_42/{token}");
        self.reply(&call, PORTAL_NAME, vec![Value::Path(handle.clone())]);
        (call, handle)
    }

    fn response(&mut self, sender: &str, handle: &str, code: u32, uris: &[&str]) {
        let results = Value::vardict(vec![(
            "uris".into(),
            Value::Array {
                element: "s".into(),
                items: uris.iter().map(|uri| Value::text(*uri)).collect(),
            },
        )]);
        self.signal(
            sender,
            handle,
            "org.freedesktop.portal.Request",
            "Response",
            vec![Value::UInt32(code), results],
        );
    }
}

fn external_for_this_user() -> String {
    rustix::process::getuid()
        .as_raw()
        .to_string()
        .bytes()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A bus that plays `script`, and the endpoint to it.
fn fake(script: impl FnOnce(&mut Peer) + Send + 'static) -> (Endpoint, JoinHandle<()>) {
    let (ours, theirs) = UnixStream::pair().expect("a pair");
    let thread = std::thread::spawn(move || {
        let mut peer = Peer::new(theirs);
        peer.handshake();
        script(&mut peer);
    });
    (Endpoint::Stream(ours), thread)
}

/// Starts a request and polls it until it ends, or too long has passed.
fn drive(request: &mut Request) -> Result<Option<Vec<PathBuf>>, WindowError> {
    let end = Instant::now() + LIMIT;
    loop {
        match request.poll()? {
            Poll::Done(paths) => return Ok(paths),
            Poll::Pending => {}
        }
        assert!(Instant::now() < end, "the dialog never ended");
        let descriptor = request.descriptor();
        let mut fds = [PollFd::new(&descriptor, PollFlags::IN)];
        assert!(wait(&mut fds, Some(Duration::from_millis(50))));
    }
}

fn ask(
    endpoint: Endpoint,
    kind: DialogKind,
    dialog: &FileDialog,
) -> Result<Option<Vec<PathBuf>>, WindowError> {
    let mut request = Request::start(endpoint, kind, dialog, 0x2a)?;
    drive(&mut request)
}

fn finished(thread: JoinHandle<()>) {
    thread.join().expect("the script's assertions held");
}

fn error_text(result: Result<Option<Vec<PathBuf>>, WindowError>) -> String {
    match result {
        Err(WindowError::DialogService(why)) => why,
        other => panic!("expected a dialog service error, got {other:?}"),
    }
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_dialog_asks_the_portal_and_returns_what_was_chosen() {
    let (endpoint, thread) = fake(|portal| {
        portal.version(4);
        let (call, handle) = portal.open();
        assert_eq!(call.member.as_deref(), Some("OpenFile"));
        assert_eq!(
            call.interface.as_deref(),
            Some("org.freedesktop.portal.FileChooser")
        );
        assert_eq!(
            call.path.as_deref(),
            Some("/org/freedesktop/portal/desktop")
        );
        // The parent is the window as X11 hexadecimal; the title is ours.
        assert_eq!(call.body[0], Value::text("x11:2a"));
        assert_eq!(call.body[1], Value::text("Add samples"));
        let options = &call.body[2];
        assert_eq!(options.lookup("multiple"), Some(&Value::Bool(true)));
        assert_eq!(options.lookup("modal"), Some(&Value::Bool(true)));
        assert!(options.lookup("filters").is_some());
        portal.response(
            PORTAL_NAME,
            &handle,
            0,
            &[
                "file:///tmp/a%20b.wav",
                "file://localhost/tmp/%C3%B3rg%C3%A3o.flac",
            ],
        );
    });
    let dialog = FileDialog::new()
        .with_title("Add samples")
        .with_filter("Audio", ["wav", "flac"])
        .multiple();
    let chosen = ask(endpoint, DialogKind::OpenFiles, &dialog);
    assert_eq!(
        chosen,
        Ok(Some(vec![
            PathBuf::from("/tmp/a b.wav"),
            PathBuf::from("/tmp/órgão.flac")
        ]))
    );
    finished(thread);
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_dialog_without_a_title_has_the_default_for_its_kind() {
    for (kind, title, member) in [
        (DialogKind::OpenFiles, "Open", "OpenFile"),
        (DialogKind::PickFolder, "Select Folder", "OpenFile"),
        (DialogKind::SaveFile, "Save", "SaveFile"),
    ] {
        let (endpoint, thread) = fake(move |portal| {
            portal.version(4);
            let (call, handle) = portal.open();
            assert_eq!(call.member.as_deref(), Some(member));
            assert_eq!(call.body[1], Value::text(title));
            portal.response(PORTAL_NAME, &handle, 1, &[]);
        });
        assert_eq!(ask(endpoint, kind, &FileDialog::new()), Ok(None));
        finished(thread);
    }
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_folder_is_asked_for_with_the_directory_option() {
    let (endpoint, thread) = fake(|portal| {
        portal.version(3);
        let (call, handle) = portal.open();
        assert_eq!(call.body[2].lookup("directory"), Some(&Value::Bool(true)));
        portal.response(PORTAL_NAME, &handle, 0, &["file:///home/a/Samples"]);
    });
    let chosen = ask(endpoint, DialogKind::PickFolder, &FileDialog::new());
    assert_eq!(chosen, Ok(Some(vec![PathBuf::from("/home/a/Samples")])));
    finished(thread);
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_save_gets_the_default_extension() {
    let (endpoint, thread) = fake(|portal| {
        portal.version(4);
        let (call, handle) = portal.open();
        assert_eq!(call.member.as_deref(), Some("SaveFile"));
        assert_eq!(
            call.body[2].lookup("current_name"),
            Some(&Value::text("organ"))
        );
        portal.response(
            PORTAL_NAME,
            &handle,
            0,
            &["file:///nonexistent-folder/organ"],
        );
    });
    let dialog = FileDialog::new()
        .with_filter("Organ", ["mborgan"])
        .with_file_name("organ");
    let chosen = ask(endpoint, DialogKind::SaveFile, &dialog);
    assert_eq!(
        chosen,
        Ok(Some(vec![PathBuf::from(
            "/nonexistent-folder/organ.mborgan"
        )]))
    );
    finished(thread);
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn the_answer_may_come_before_the_requests_path() {
    let (endpoint, thread) = fake(|portal| {
        portal.version(4);
        let call = portal.call();
        let token = call.body[2]
            .lookup("handle_token")
            .and_then(Value::as_str)
            .expect("a token");
        let handle = format!("/org/freedesktop/portal/desktop/request/1_42/{token}");
        // The signal, and then the reply that names the request.
        portal.response(PORTAL_NAME, &handle, 0, &["file:///tmp/early.wav"]);
        portal.reply(&call, PORTAL_NAME, vec![Value::Path(handle)]);
    });
    let chosen = ask(endpoint, DialogKind::OpenFiles, &FileDialog::new());
    assert_eq!(chosen, Ok(Some(vec![PathBuf::from("/tmp/early.wav")])));
    finished(thread);
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn an_answer_from_anyone_but_the_portal_or_about_another_request_is_ignored() {
    let (endpoint, thread) = fake(|portal| {
        portal.version(4);
        let (_, handle) = portal.open();
        // Another program on the bus, and the right sender about another
        // request: neither is the person's answer.
        portal.response(":1.99", &handle, 0, &["file:///etc/shadow"]);
        portal.response(
            PORTAL_NAME,
            "/org/freedesktop/portal/desktop/request/1_42/other",
            0,
            &["file:///etc/passwd"],
        );
        // The portal's own: cancelled.
        portal.response(PORTAL_NAME, &handle, 1, &[]);
    });
    assert_eq!(
        ask(endpoint, DialogKind::OpenFiles, &FileDialog::new()),
        Ok(None)
    );
    finished(thread);
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_dialog_ended_in_another_way_is_dismissed_not_failed() {
    // What the GTK backend answers to Escape: "ended some other way".
    for code in [1, 2, 3] {
        let (endpoint, thread) = fake(move |portal| {
            portal.version(4);
            let (_, handle) = portal.open();
            portal.response(PORTAL_NAME, &handle, code, &[]);
        });
        assert_eq!(
            ask(endpoint, DialogKind::OpenFiles, &FileDialog::new()),
            Ok(None)
        );
        finished(thread);
    }
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn what_is_not_a_chosen_file_is_an_error() {
    for (code, uris, wanted) in [
        (
            0,
            &["https://example.com/a.wav"][..],
            "not a file on this machine",
        ),
        (
            0,
            &["file://elsewhere/tmp/a.wav"][..],
            "not a file on this machine",
        ),
    ] {
        let (endpoint, thread) = fake(move |portal| {
            portal.version(4);
            let (_, handle) = portal.open();
            portal.response(PORTAL_NAME, &handle, code, uris);
        });
        let why = error_text(ask(endpoint, DialogKind::OpenFiles, &FileDialog::new()));
        assert!(why.contains(wanted), "{why}");
        finished(thread);
    }
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn no_portal_is_said_in_words() {
    let (endpoint, thread) = fake(|portal| {
        let call = portal.call();
        portal.fail(
            &call,
            "org.freedesktop.DBus",
            "org.freedesktop.DBus.Error.ServiceUnknown",
            "The name org.freedesktop.portal.Desktop was not provided by any .service files",
        );
    });
    let why = error_text(ask(endpoint, DialogKind::OpenFiles, &FileDialog::new()));
    assert!(why.contains("no desktop portal answers"), "{why}");
    finished(thread);
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_portal_without_a_file_chooser_is_said_in_words() {
    let (endpoint, thread) = fake(|portal| {
        let call = portal.call();
        portal.fail(
            &call,
            PORTAL_NAME,
            "org.freedesktop.DBus.Error.InvalidArgs",
            "No such interface 'org.freedesktop.portal.FileChooser'",
        );
    });
    let why = error_text(ask(endpoint, DialogKind::OpenFiles, &FileDialog::new()));
    assert!(why.contains("no file chooser"), "{why}");
    finished(thread);
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_chooser_too_old_for_folders_is_said_in_words_and_still_opens_files() {
    let (endpoint, thread) = fake(|portal| {
        portal.version(2);
    });
    let why = error_text(ask(endpoint, DialogKind::PickFolder, &FileDialog::new()));
    assert!(why.contains("too old to pick folders (version 2"), "{why}");
    finished(thread);
    let (endpoint, thread) = fake(|portal| {
        portal.version(2);
        let (_, handle) = portal.open();
        portal.response(PORTAL_NAME, &handle, 0, &["file:///a"]);
    });
    let chosen = ask(endpoint, DialogKind::OpenFiles, &FileDialog::new());
    assert_eq!(chosen, Ok(Some(vec![PathBuf::from("/a")])));
    finished(thread);
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_refused_dialog_is_the_portals_word() {
    let (endpoint, thread) = fake(|portal| {
        portal.version(4);
        let call = portal.call();
        portal.fail(
            &call,
            PORTAL_NAME,
            "org.freedesktop.portal.Error.Failed",
            "No backend",
        );
    });
    let why = error_text(ask(endpoint, DialogKind::OpenFiles, &FileDialog::new()));
    assert!(
        why.contains("org.freedesktop.portal.Error.Failed: No backend"),
        "{why}"
    );
    finished(thread);
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_refused_match_rule_ends_the_dialog() {
    let (endpoint, thread) = fake(|portal| {
        let call = portal.read().expect("AddMatch");
        portal.fail(
            &call,
            "org.freedesktop.DBus",
            "org.freedesktop.DBus.Error.LimitsExceeded",
            "",
        );
        // The client is still sending; the bus stays until it goes.
        while portal.read().is_some() {}
    });
    let why = error_text(ask(endpoint, DialogKind::OpenFiles, &FileDialog::new()));
    assert!(why.contains("refused a request"), "{why}");
    finished(thread);
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn the_portal_leaving_the_bus_ends_the_dialog() {
    let (endpoint, thread) = fake(|portal| {
        portal.version(4);
        let (_, _) = portal.open();
        // Someone else's names changing is nothing to it.
        portal.signal(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameOwnerChanged",
            vec![
                Value::text("org.example.Other"),
                Value::text(PORTAL_NAME),
                Value::text(""),
            ],
        );
        portal.signal(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameOwnerChanged",
            vec![
                Value::text(PORTAL),
                Value::text(PORTAL_NAME),
                Value::text(""),
            ],
        );
    });
    let why = error_text(ask(endpoint, DialogKind::OpenFiles, &FileDialog::new()));
    assert!(why.contains("left the session bus"), "{why}");
    finished(thread);
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_closed_bus_ends_the_dialog() {
    let (endpoint, thread) = fake(|portal| {
        portal.version(4);
        let (_, _) = portal.open();
    });
    let why = error_text(ask(endpoint, DialogKind::OpenFiles, &FileDialog::new()));
    assert!(why.contains("closed the connection"), "{why}");
    finished(thread);
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn nonsense_from_the_bus_ends_the_dialog_with_an_error() {
    let (endpoint, thread) = fake(|portal| {
        portal.version(4);
        let (_, _) = portal.open();
        let _ = portal.stream.write_all(b"this is not a message....");
        // Held open until the client has read it.
        std::thread::sleep(Duration::from_millis(300));
    });
    let why = error_text(ask(endpoint, DialogKind::OpenFiles, &FileDialog::new()));
    assert!(why.contains("a message that is wrong"), "{why}");
    finished(thread);
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_portal_that_does_not_answer_in_time_ends_the_dialog() {
    let (endpoint, thread) = fake(|portal| {
        let _ = portal.read();
        std::thread::sleep(Duration::from_millis(300));
    });
    let mut request =
        Request::start(endpoint, DialogKind::OpenFiles, &FileDialog::new(), 1).expect("starts");
    request.until = Some(Instant::now() - Duration::from_millis(1));
    let why = error_text(drive(&mut request));
    assert!(why.contains("did not answer in time"), "{why}");
    drop(request);
    finished(thread);
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_peer_in_the_other_byte_order_is_understood() {
    let (endpoint, thread) = fake(|portal| {
        portal.big = true;
        portal.version(4);
        let (_, handle) = portal.open();
        portal.response(PORTAL_NAME, &handle, 0, &["file:///tmp/big.wav"]);
    });
    let chosen = ask(endpoint, DialogKind::OpenFiles, &FileDialog::new());
    assert_eq!(chosen, Ok(Some(vec![PathBuf::from("/tmp/big.wav")])));
    finished(thread);
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn cancelling_closes_the_portals_request() {
    let (endpoint, thread) = fake(|portal| {
        portal.version(4);
        let (_, handle) = portal.open();
        let close = portal.read().expect("the request is closed");
        assert_eq!(close.member.as_deref(), Some("Close"));
        assert_eq!(
            close.interface.as_deref(),
            Some("org.freedesktop.portal.Request")
        );
        assert_eq!(close.path.as_deref(), Some(handle.as_str()));
        assert_eq!(close.destination.as_deref(), Some(PORTAL_NAME));
        assert_eq!(close.flags & 1, 1, "no reply is expected");
    });
    let mut request =
        Request::start(endpoint, DialogKind::OpenFiles, &FileDialog::new(), 1).expect("starts");
    // Until the request has a path there is nothing to close: it is waited
    // for.
    let end = Instant::now() + LIMIT;
    while request.handle.is_none() {
        assert!(matches!(request.poll(), Ok(Poll::Pending)));
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(5));
    }
    // Closed at once: nothing is left to wait for.
    assert!(request.cancel().is_none());
    finished(thread);
}

/// Polls a request being closed until nothing is left to do.
fn settle(request: &mut Request) {
    let end = Instant::now() + LIMIT;
    while !request.settle() {
        assert!(Instant::now() < end, "the request was never closed");
        let descriptor = request.descriptor();
        let mut fds = [PollFd::new(&descriptor, PollFlags::IN)];
        assert!(wait(&mut fds, Some(Duration::from_millis(50))));
    }
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_request_cancelled_before_the_portal_names_it_is_closed_when_it_does() {
    // A slow portal: it names the request only once the client has given up
    // waiting, longer after the call than any fixed wait would allow for.
    let (cancelled, told) = std::sync::mpsc::channel::<()>();
    let (endpoint, thread) = fake(move |portal| {
        portal.version(4);
        let call = portal.call();
        assert_eq!(call.member.as_deref(), Some("OpenFile"));
        let token = call.body[2]
            .lookup("handle_token")
            .and_then(Value::as_str)
            .expect("a token");
        let handle = format!("/org/freedesktop/portal/desktop/request/1_42/{token}");
        told.recv_timeout(LIMIT).expect("the client cancelled");
        std::thread::sleep(Duration::from_millis(1500));
        portal.reply(&call, PORTAL_NAME, vec![Value::Path(handle.clone())]);
        let close = portal.read().expect("the request is closed");
        assert_eq!(close.member.as_deref(), Some("Close"));
        assert_eq!(close.path.as_deref(), Some(handle.as_str()));
        assert_eq!(close.destination.as_deref(), Some(PORTAL_NAME));
        assert_eq!(close.flags & 1, 1, "no reply is expected");
    });
    let mut request =
        Request::start(endpoint, DialogKind::OpenFiles, &FileDialog::new(), 1).expect("starts");
    let end = Instant::now() + LIMIT;
    while !matches!(request.state, State::Opening(_)) {
        assert!(matches!(request.poll(), Ok(Poll::Pending)));
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(5));
    }
    // Not closed yet, and the cancel did not wait for the portal.
    let asked = Instant::now();
    let mut request = request.cancel().expect("kept until the portal names it");
    assert!(asked.elapsed() < Duration::from_millis(500));
    cancelled.send(()).expect("the portal waits");
    settle(&mut request);
    drop(request);
    finished(thread);
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_request_cancelled_before_the_chooser_was_asked_asks_nothing() {
    let (endpoint, thread) = fake(|portal| {
        // The version question is never answered; the client goes.
        let get = portal.call();
        assert_eq!(get.member.as_deref(), Some("Get"));
        assert!(portal.read().is_none(), "nothing more is asked");
    });
    let request =
        Request::start(endpoint, DialogKind::OpenFiles, &FileDialog::new(), 1).expect("starts");
    assert!(request.cancel().is_none());
    finished(thread);
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_request_being_closed_that_is_answered_meanwhile_needs_no_close() {
    let (cancelled, told) = std::sync::mpsc::channel::<()>();
    let (endpoint, thread) = fake(move |portal| {
        portal.version(4);
        let call = portal.call();
        let token = call.body[2]
            .lookup("handle_token")
            .and_then(Value::as_str)
            .expect("a token");
        let handle = format!("/org/freedesktop/portal/desktop/request/1_42/{token}");
        told.recv_timeout(LIMIT).expect("the client cancelled");
        // The answer before the path, as a portal may send them.
        portal.response(PORTAL_NAME, &handle, 1, &[]);
        portal.reply(&call, PORTAL_NAME, vec![Value::Path(handle)]);
        assert!(portal.read().is_none(), "no Close for an answered request");
    });
    let mut request =
        Request::start(endpoint, DialogKind::OpenFiles, &FileDialog::new(), 1).expect("starts");
    let end = Instant::now() + LIMIT;
    while !matches!(request.state, State::Opening(_)) {
        assert!(matches!(request.poll(), Ok(Poll::Pending)));
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut request = request.cancel().expect("kept until the portal names it");
    cancelled.send(()).expect("the portal waits");
    settle(&mut request);
    drop(request);
    finished(thread);
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_request_being_closed_gives_up_when_its_time_is_up() {
    let (endpoint, thread) = fake(|portal| {
        portal.version(4);
        let _call = portal.call();
        // Never named; the client gives up and goes.
        assert!(portal.read().is_none());
    });
    let mut request =
        Request::start(endpoint, DialogKind::OpenFiles, &FileDialog::new(), 1).expect("starts");
    let end = Instant::now() + LIMIT;
    while !matches!(request.state, State::Opening(_)) {
        assert!(matches!(request.poll(), Ok(Poll::Pending)));
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut request = request.cancel().expect("kept until the portal names it");
    request.until = Some(Instant::now() - Duration::from_millis(1));
    assert!(request.settle(), "nothing more to wait for");
    drop(request);
    finished(thread);
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_bus_that_cannot_be_reached_is_said_in_words() {
    let why = match Request::start(
        Endpoint::Address("unix:path=/nonexistent/for/a/test".into()),
        DialogKind::OpenFiles,
        &FileDialog::new(),
        1,
    ) {
        Err(WindowError::DialogService(why)) => why,
        Err(other) => panic!("{other:?}"),
        Ok(_) => panic!("there is no bus there"),
    };
    assert!(why.contains("cannot be reached"), "{why}");
    let why = match Request::start(
        Endpoint::Address("tcp:host=h,port=1".into()),
        DialogKind::OpenFiles,
        &FileDialog::new(),
        1,
    ) {
        Err(WindowError::DialogService(why)) => why,
        Err(other) => panic!("{other:?}"),
        Ok(_) => panic!("there is no bus there"),
    };
    assert!(why.contains("no Unix socket"), "{why}");
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_bus_that_refuses_the_user_is_said_in_words() {
    let (ours, theirs) = UnixStream::pair().expect("a pair");
    let thread = std::thread::spawn(move || {
        let mut peer = Peer::new(theirs);
        let _ = peer.line();
        peer.stream
            .write_all(b"REJECTED EXTERNAL\r\n")
            .expect("writes");
    });
    let why = match Request::start(
        Endpoint::Stream(ours),
        DialogKind::OpenFiles,
        &FileDialog::new(),
        1,
    ) {
        Err(WindowError::DialogService(why)) => why,
        Err(other) => panic!("{other:?}"),
        Ok(_) => panic!("refused"),
    };
    assert!(why.contains("refused to authenticate"), "{why}");
    finished(thread);
}

// ---------------------------------------------------------------------------
// A private `dbus-daemon` with a fake portal on it.

/// A bus of its own, whose configuration lists no service directory, so
/// that the portal of the person's desktop can never be started on it.
struct Daemon {
    child: std::process::Child,
    address: String,
    folder: PathBuf,
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// Starts a daemon, listening on a file, or on an abstract socket. `None`
/// where `dbus-daemon` is not installed, unless `MANGUEBYTE_REQUIRE_DBUS`
/// says the tests must have it.
fn daemon(abstract_socket: bool) -> Option<Daemon> {
    use std::io::BufRead as _;
    use std::process::{Command, Stdio};
    static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let folder = std::env::temp_dir().join(format!(
        "manguebyte-bus-{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&folder).expect("a folder");
    let listen = if abstract_socket {
        format!("unix:abstract={}", folder.join("bus").display())
    } else {
        format!("unix:path={}", folder.join("bus").display())
    };
    let configuration = format!(
        "<!DOCTYPE busconfig PUBLIC \"-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN\" \
         \"http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd\">\n\
         <busconfig><type>session</type><listen>{listen}</listen><auth>EXTERNAL</auth>\
         <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/>\
         <allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>"
    );
    let file = folder.join("bus.conf");
    std::fs::write(&file, configuration).expect("a configuration");
    let child = Command::new("dbus-daemon")
        .arg("--config-file")
        .arg(&file)
        .args(["--nofork", "--print-address=1"])
        .stdout(Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(why) => {
            let _ = std::fs::remove_dir_all(&folder);
            assert!(
                std::env::var_os("MANGUEBYTE_REQUIRE_DBUS").is_none(),
                "dbus-daemon is required for these tests: {why}"
            );
            eprintln!("skipped: no dbus-daemon ({why})");
            return None;
        }
    };
    let stdout = child.stdout.take().expect("a pipe");
    let mut address = String::new();
    std::io::BufReader::new(stdout)
        .read_line(&mut address)
        .expect("the daemon's address");
    let address = address.trim().to_owned();
    assert!(address.starts_with("unix:"), "{address}");
    Some(Daemon {
        child,
        address,
        folder,
    })
}

/// A client of the bus that owns the portal's name and answers as the
/// script says.
struct Service {
    connection: Connection,
}

impl Service {
    /// Connects, takes the name and says so on `ready`.
    fn start(address: &str) -> Service {
        let mut connection =
            Connection::open(Endpoint::Address(address.to_owned())).expect("a connection");
        let serial = connection.next_serial();
        connection
            .send(&Message::call(
                serial,
                BUS,
                BUS_PATH,
                BUS,
                "RequestName",
                vec![Value::text(PORTAL), Value::UInt32(0)],
            ))
            .expect("sends");
        let mut service = Service { connection };
        // The bus says first that it gave this connection its own name.
        let answer = loop {
            let message = service.message();
            if message.reply_serial == Some(serial) {
                break message;
            }
        };
        assert_eq!(answer.body, [Value::UInt32(1)], "the name was not given");
        service
    }

    /// The next message, waiting for it.
    fn message(&mut self) -> Message {
        let end = Instant::now() + LIMIT;
        loop {
            if let Some(message) = self.connection.receive().expect("the bus") {
                return message;
            }
            assert!(Instant::now() < end, "nothing came");
            let descriptor = self.connection.descriptor();
            let mut fds = [PollFd::new(&descriptor, PollFlags::IN)];
            assert!(wait(&mut fds, Some(Duration::from_millis(50))));
        }
    }

    /// The next call to the portal.
    fn call(&mut self) -> Message {
        loop {
            let message = self.message();
            if message.kind == Kind::MethodCall {
                return message;
            }
        }
    }

    fn send(&mut self, mut message: Message) {
        message.serial = self.connection.next_serial();
        self.connection.send(&message).expect("sends");
    }

    fn reply(&mut self, call: &Message, body: Vec<Value>) {
        self.send(Message {
            kind: Kind::MethodReturn,
            reply_serial: Some(call.serial),
            destination: call.sender.clone(),
            body,
            ..Message::blank(Kind::Signal, 0)
        });
    }

    /// Answers the version question, and the dialog's call with the path
    /// the portal gives a request; returns the call and the path.
    fn open(&mut self, version: u32) -> (Message, String) {
        let (call, handle) = self.asked(version);
        self.reply(&call, vec![Value::Path(handle.clone())]);
        (call, handle)
    }

    /// Answers the version question and takes the dialog's call, without
    /// answering it; returns the call and the path it is to get.
    fn asked(&mut self, version: u32) -> (Message, String) {
        let get = self.call();
        assert_eq!(get.member.as_deref(), Some("Get"));
        self.reply(&get, vec![Value::variant(Value::UInt32(version))]);
        let call = self.call();
        let token = call.body[2]
            .lookup("handle_token")
            .and_then(Value::as_str)
            .expect("a token");
        // What the portal does: the caller's name without its colon and
        // with underscores for dots, and the token.
        let sender = call
            .sender
            .as_deref()
            .expect("a sender")
            .trim_start_matches(':')
            .replace('.', "_");
        let handle = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
        (call, handle)
    }

    fn respond(&mut self, call: &Message, handle: &str, code: u32, uris: &[&str]) {
        let results = Value::vardict(vec![(
            "uris".into(),
            Value::Array {
                element: "s".into(),
                items: uris.iter().map(|uri| Value::text(*uri)).collect(),
            },
        )]);
        self.send(Message {
            kind: Kind::Signal,
            path: Some(handle.into()),
            interface: Some(REQUEST.into()),
            member: Some("Response".into()),
            destination: call.sender.clone(),
            body: vec![Value::UInt32(code), results],
            ..Message::blank(Kind::Signal, 0)
        });
    }
}

/// Runs `script` as the portal on `address`, once it owns its name.
fn portal<R: Send + 'static>(
    address: &str,
    script: impl FnOnce(&mut Service) -> R + Send + 'static,
) -> JoinHandle<R> {
    let address = address.to_owned();
    let (ready, started) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        let mut service = Service::start(&address);
        ready.send(()).expect("the test is waiting");
        script(&mut service)
    });
    started.recv_timeout(LIMIT).expect("the portal started");
    thread
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_real_bus_takes_what_is_sent_and_gives_the_answer_back() {
    for abstract_socket in [false, true] {
        let Some(bus) = daemon(abstract_socket) else {
            return;
        };
        assert_eq!(
            bus.address.contains("unix:abstract="),
            abstract_socket,
            "{}",
            bus.address
        );
        let thread = portal(&bus.address, |portal| {
            let (call, handle) = portal.open(4);
            assert_eq!(call.member.as_deref(), Some("OpenFile"));
            portal.respond(&call, &handle, 0, &["file:///tmp/real%20bus.wav"]);
            handle
        });
        let dialog = FileDialog::new()
            .with_title("Add")
            .with_filter("Audio", ["wav"])
            .in_folder("/");
        let mut request = Request::start(
            Endpoint::Address(bus.address.clone()),
            DialogKind::OpenFiles,
            &dialog,
            0xabc,
        )
        .expect("starts");
        let predicted = request.predicted.clone();
        let chosen = drive(&mut request);
        assert_eq!(chosen, Ok(Some(vec![PathBuf::from("/tmp/real bus.wav")])));
        // The name the portal gave is the one the client foresaw.
        assert_eq!(thread.join().expect("the portal's script"), predicted);
    }
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_real_bus_with_no_portal_says_so() {
    let Some(bus) = daemon(false) else {
        return;
    };
    let result = ask(
        Endpoint::Address(bus.address.clone()),
        DialogKind::OpenFiles,
        &FileDialog::new(),
    );
    let why = error_text(result);
    assert!(why.contains("no desktop portal answers"), "{why}");
}

#[test]
// Sockets, threads, processes or files, which Miri's isolation refuses.
#[cfg_attr(miri, ignore)]
fn a_real_bus_tells_the_portal_when_the_dialog_is_cancelled() {
    let Some(bus) = daemon(false) else {
        return;
    };
    let thread = portal(&bus.address, |portal| {
        let (_, handle) = portal.open(4);
        let close = portal.call();
        (handle, close)
    });
    let mut request = Request::start(
        Endpoint::Address(bus.address.clone()),
        DialogKind::SaveFile,
        &FileDialog::new(),
        1,
    )
    .expect("starts");
    let end = Instant::now() + LIMIT;
    while request.handle.is_none() {
        assert!(matches!(request.poll(), Ok(Poll::Pending)));
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(request.cancel().is_none());
    let (handle, close) = thread.join().expect("the portal's script");
    assert_eq!(close.member.as_deref(), Some("Close"));
    assert_eq!(close.path.as_deref(), Some(handle.as_str()));
}

// ---------------------------------------------------------------------------
// An application window on a real X server, and a fake portal on a private
// bus. They are ignored unless asked for: run them on a server nobody is
// using, as the Window probe (X11) job does.
//
//     xvfb-run -a -s "-screen 0 2560x2560x24" \
//         cargo test -p manguebyte-window --lib -- --ignored x11::dialog

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use manguebyte_gfx::Size;
use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::{BUTTON_PRESS_EVENT, ButtonPressEvent, EventMask};
use x11rb::rust_connection::RustConnection;

use crate::app::{App, AppWindowOptions, RunEnd};
use crate::event::{Event, Handled, TimerId};
use crate::window::{Window, WindowCx};

const ASK: TimerId = TimerId(1);
const WATCH: TimerId = TimerId(9);

/// One test on the server at a time: the pointer and the windows are the
/// whole server's. A server starts afresh when its last client leaves, and a
/// client that connects meanwhile is dropped, so one connection stays for
/// the whole run, as in the other X11 tests.
fn x_server() -> std::sync::MutexGuard<'static, ()> {
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    static KEPT: std::sync::OnceLock<RustConnection> = std::sync::OnceLock::new();
    let guard = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    KEPT.get_or_init(|| RustConnection::connect(None).expect("an X server").0);
    guard
}

/// What an application window with a dialog went through.
#[derive(Default)]
struct Shared {
    /// 0 before the dialog, 1 while it is open, 2 after.
    phase: Cell<u8>,
    /// The application's timer ticks so far, and when the dialog opened.
    ticks: Cell<u32>,
    opened_at: Cell<u32>,
    during: Cell<u32>,
    result: RefCell<Option<Result<Option<Vec<PathBuf>>, WindowError>>>,
    events: RefCell<Vec<Event>>,
}

struct Outcome {
    shared: Rc<Shared>,
    end: Result<RunEnd, WindowError>,
}

/// Opens an application window, asks `ask` of it from its handler on a
/// timer, and runs the application's loop. `watch` is called on every tick
/// of the application's own timer, with the dialog's phase in `shared`.
/// The window is closed after the dialog unless `watch` closes it.
fn scenario(
    bus: &Daemon,
    ask: impl Fn(&WindowCx<'_>) -> Result<Option<Vec<PathBuf>>, WindowError> + 'static,
    keep_open: bool,
    mut watch: impl FnMut(&App, &Window, &Shared) + 'static,
) -> Outcome {
    // The window asks this bus, not the person's.
    use_bus_once(Endpoint::Address(bus.address.clone()));
    let app = App::new().expect("an X server");
    let shared = Rc::new(Shared::default());
    let handler = {
        let shared = Rc::clone(&shared);
        move |cx: &WindowCx<'_>, event: Event| {
            shared.events.borrow_mut().push(event);
            if event == Event::Timer(ASK) && shared.phase.get() == 0 {
                cx.kill_timer(ASK);
                shared.phase.set(1);
                shared.opened_at.set(shared.ticks.get());
                let result = ask(cx);
                shared
                    .during
                    .set(shared.ticks.get() - shared.opened_at.get());
                *shared.result.borrow_mut() = Some(result);
                shared.phase.set(2);
                if !keep_open {
                    cx.close();
                }
            }
            Handled::Yes
        }
    };
    let window = Rc::new(
        app.open_window(
            AppWindowOptions::new("Dialog", Size::new(120.0, 80.0)).with_file_drops(),
            handler,
        )
        .expect("a window"),
    );
    window.set_timer(ASK, 10).expect("a timer");
    {
        let (shared, window) = (Rc::clone(&shared), Rc::clone(&window));
        app.set_timer(WATCH, 10, move |app: &App| {
            shared.ticks.set(shared.ticks.get() + 1);
            watch(app, &window, &shared);
        })
        .expect("a timer");
    }
    // Neither a dialog nor a test may hang the run.
    let guard = Instant::now() + LIMIT;
    {
        let window = Rc::clone(&window);
        app.set_timer(TimerId(8), 100, move |app: &App| {
            if Instant::now() > guard {
                window.close();
                app.quit();
            }
        })
        .expect("a timer");
    }
    let end = app.run();
    // The timers hold the window, which holds the application.
    app.kill_timer(WATCH);
    app.kill_timer(TimerId(8));
    Outcome { shared, end }
}

fn xid_of(parent: &Value) -> u32 {
    let text = parent.as_str().expect("a string");
    u32::from_str_radix(text.strip_prefix("x11:").expect("an X11 parent"), 16).expect("hex")
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn the_application_goes_on_while_a_dialog_is_open_and_gets_the_answer() {
    let _server = x_server();
    let Some(bus) = daemon(false) else { return };
    let thread = portal(&bus.address, |portal| {
        let (call, handle) = portal.open(4);
        // The person takes their time.
        std::thread::sleep(Duration::from_millis(400));
        portal.respond(&call, &handle, 0, &["file:///tmp/organ.mborgan"]);
        call
    });
    let outcome = scenario(
        &bus,
        |cx| {
            cx.open_files(
                &FileDialog::new()
                    .with_title("Open organ")
                    .with_filter("Organs", ["mborgan"]),
            )
        },
        false,
        |_, _, _| {},
    );
    let call = thread.join().expect("the portal's script");
    assert_eq!(outcome.end, Ok(RunEnd::LastWindowClosed));
    assert_eq!(
        *outcome.shared.result.borrow(),
        Some(Ok(Some(vec![PathBuf::from("/tmp/organ.mborgan")])))
    );
    // The application's timer ticked inside the call, about every 10 ms
    // for 400 ms.
    assert!(
        outcome.shared.during.get() >= 10,
        "{} ticks",
        outcome.shared.during.get()
    );
    // The parent is the application window.
    assert_eq!(
        call.body[0].as_str().map(|text| text.starts_with("x11:")),
        Some(true)
    );
    assert_eq!(call.body[1], Value::text("Open organ"));
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn the_parent_is_the_window_and_cancelling_gives_nothing() {
    let _server = x_server();
    let Some(bus) = daemon(false) else { return };
    let thread = portal(&bus.address, |portal| {
        let (call, handle) = portal.open(4);
        portal.respond(&call, &handle, 1, &[]);
        call
    });
    let xid = Rc::new(Cell::new(0));
    let noted = Rc::clone(&xid);
    let outcome = scenario(
        &bus,
        move |cx| {
            noted.set(u32::try_from(cx.raw_handle().expect("open")).expect("an X id"));
            cx.save_file(&FileDialog::new())
                .map(|path| path.map(|path| vec![path]))
        },
        false,
        |_, _, _| {},
    );
    let call = thread.join().expect("the portal's script");
    assert_eq!(*outcome.shared.result.borrow(), Some(Ok(None)));
    assert_eq!(call.member.as_deref(), Some("SaveFile"));
    assert_eq!(xid_of(&call.body[0]), xid.get());
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn a_bus_with_no_portal_gives_a_clear_error_and_the_window_goes_on() {
    let _server = x_server();
    let Some(bus) = daemon(false) else { return };
    let outcome = scenario(
        &bus,
        |cx| {
            cx.pick_folder(&FileDialog::new())
                .map(|path| path.map(|path| vec![path]))
        },
        false,
        |_, _, _| {},
    );
    let result = outcome.shared.result.borrow().clone();
    let Some(Err(WindowError::DialogService(why))) = result else {
        panic!("{result:?}");
    };
    assert!(why.contains("no desktop portal answers"), "{why}");
    assert_eq!(outcome.end, Ok(RunEnd::LastWindowClosed));
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn closing_the_window_closes_the_dialog() {
    let _server = x_server();
    let Some(bus) = daemon(false) else { return };
    let thread = portal(&bus.address, |portal| {
        let (_, handle) = portal.open(4);
        // No answer: the next thing the portal hears is the close.
        let close = portal.call();
        (handle, close)
    });
    let outcome = scenario(
        &bus,
        |cx| cx.open_files(&FileDialog::new()),
        true,
        |_, window, shared| {
            if shared.phase.get() == 1 && shared.ticks.get() - shared.opened_at.get() >= 20 {
                window.close();
            }
        },
    );
    let (handle, close) = thread.join().expect("the portal's script");
    assert_eq!(close.member.as_deref(), Some("Close"));
    assert_eq!(close.path.as_deref(), Some(handle.as_str()));
    assert_eq!(*outcome.shared.result.borrow(), Some(Ok(None)));
    assert_eq!(outcome.end, Ok(RunEnd::LastWindowClosed));
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn asking_the_application_to_quit_closes_the_dialog() {
    let _server = x_server();
    let Some(bus) = daemon(false) else { return };
    let thread = portal(&bus.address, |portal| {
        let (_, handle) = portal.open(4);
        (handle, portal.call())
    });
    let outcome = scenario(
        &bus,
        |cx| cx.open_files(&FileDialog::new()),
        true,
        |app, _, shared| {
            if shared.phase.get() == 1 && shared.ticks.get() - shared.opened_at.get() >= 20 {
                app.quit();
            }
        },
    );
    let (handle, close) = thread.join().expect("the portal's script");
    assert_eq!(close.member.as_deref(), Some("Close"));
    assert_eq!(close.path.as_deref(), Some(handle.as_str()));
    assert_eq!(*outcome.shared.result.borrow(), Some(Ok(None)));
    assert_eq!(outcome.end, Ok(RunEnd::Quit));
}

/// A press of the primary button on `window`, as a program sends one to
/// another's window.
fn press(connection: &RustConnection, window: u32) {
    let root = connection.setup().roots[0].root;
    let event = ButtonPressEvent {
        response_type: BUTTON_PRESS_EVENT,
        detail: 1,
        sequence: 0,
        time: 0,
        root,
        event: window,
        child: 0,
        root_x: 5,
        root_y: 5,
        event_x: 5,
        event_y: 5,
        state: 0u16.into(),
        same_screen: true,
    };
    connection
        .send_event(false, window, EventMask::BUTTON_PRESS, event)
        .expect("sent");
    connection.flush().expect("sent");
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn the_window_takes_no_pointer_input_while_a_dialog_is_open() {
    let _server = x_server();
    let Some(bus) = daemon(false) else { return };
    let thread = portal(&bus.address, |portal| {
        let (call, handle) = portal.open(4);
        // The person clicks the window the dialog is for, as far as the
        // server is concerned.
        let other = RustConnection::connect(None).expect("an X server").0;
        press(&other, xid_of(&call.body[0]));
        std::thread::sleep(Duration::from_millis(300));
        portal.respond(&call, &handle, 1, &[]);
    });
    let control = RustConnection::connect(None).expect("an X server").0;
    let window_id = Rc::new(Cell::new(0));
    let noted = Rc::clone(&window_id);
    let after = Cell::new(None);
    let outcome = scenario(
        &bus,
        move |cx| {
            noted.set(u32::try_from(cx.raw_handle().expect("open")).expect("an X id"));
            cx.open_files(&FileDialog::new())
        },
        true,
        move |_, window, shared| {
            if shared.phase.get() != 2 {
                return;
            }
            // Whatever waited for the handler is delivered at once. Then
            // the same press from the person is delivered: the way the
            // test sends it works.
            let since = after.get().unwrap_or(shared.ticks.get());
            after.set(Some(since));
            let waited = shared.ticks.get() - since;
            if waited == 10 {
                press(&control, window_id.get());
            }
            if waited >= 30 {
                window.close();
            }
        },
    );
    thread.join().expect("the portal's script");
    assert_eq!(*outcome.shared.result.borrow(), Some(Ok(None)));
    let downs = outcome
        .shared
        .events
        .borrow()
        .iter()
        .filter(|event| matches!(event, Event::PointerDown { .. }))
        .count();
    // The press of the dialog's time was not for the handler; the one
    // after it was.
    assert_eq!(downs, 1, "{:#?}", outcome.shared.events.borrow());
    assert_eq!(outcome.end, Ok(RunEnd::LastWindowClosed));
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn a_drag_over_the_window_ends_when_a_dialog_opens() {
    let _server = x_server();
    let Some(bus) = daemon(false) else { return };
    let thread = portal(&bus.address, |portal| {
        let (call, handle) = portal.open(4);
        std::thread::sleep(Duration::from_millis(200));
        portal.respond(&call, &handle, 1, &[]);
    });
    // The program the drag comes from: a window of another connection,
    // which hears what the window tells it.
    let source = RustConnection::connect(None).expect("an X server").0;
    let source_window = source.generate_id().expect("an id");
    let root = source.setup().roots[0].root;
    source
        .create_window(
            0,
            source_window,
            root,
            0,
            0,
            1,
            1,
            0,
            x11rb::protocol::xproto::WindowClass::INPUT_ONLY,
            0,
            &x11rb::protocol::xproto::CreateWindowAux::new(),
        )
        .expect("a window");
    source.flush().expect("sent");
    let finished = source
        .intern_atom(false, b"XdndFinished")
        .expect("asked")
        .reply()
        .expect("an atom")
        .atom;
    let still_there = Rc::new(Cell::new(None));
    let seen = Rc::clone(&still_there);
    let outcome = scenario(
        &bus,
        move |cx| {
            // A drag was dropped and its data is still on its way when the
            // dialog opens.
            let inner = cx.shared_inner();
            let crate::window::Platform::X11(platform) = &inner.platform else {
                panic!("an X11 window");
            };
            let top = platform.top.as_ref().expect("an application window");
            platform.fake_drag(top, source_window, false, true);
            let chosen = cx.open_files(&FileDialog::new());
            seen.set(Some(platform.has_drag(top)));
            chosen
        },
        false,
        |_, _, _| {},
    );
    thread.join().expect("the portal's script");
    assert_eq!(*outcome.shared.result.borrow(), Some(Ok(None)));
    // The drag is gone, and nothing of it reached the handler.
    assert_eq!(still_there.get(), Some(false));
    assert!(
        !outcome.shared.events.borrow().iter().any(|event| matches!(
            event,
            Event::DragEnter(_) | Event::DragOver(_) | Event::Drop(_) | Event::DragLeave
        )),
        "{:#?}",
        outcome.shared.events.borrow()
    );
    // The source that dropped is told that nothing was taken.
    let end = Instant::now() + LIMIT;
    let answer = loop {
        if let Some(x11rb::protocol::Event::ClientMessage(message)) =
            source.poll_for_event().expect("the server")
        {
            if message.type_ == finished {
                break message.data.as_data32();
            }
        }
        assert!(Instant::now() < end, "the source heard nothing");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert_eq!(answer[1] & 1, 0, "refused");
    assert_eq!(answer[2], 0, "no action");
}

/// What a window does with a press that is in its connection, unread, when
/// a dialog's answer ends it: the race of the answer and the person's last
/// click. With `drop` the pending input is handled before the window is
/// enabled again, as the dialog does; without, as it did before.
fn pending_press(bus: &Daemon, drop: bool) -> usize {
    let outcome = scenario(
        bus,
        move |cx| {
            let inner = cx.shared_inner();
            let crate::window::Platform::X11(platform) = &inner.platform else {
                panic!("an X11 window");
            };
            let modal = Modal::enter(platform, inner);
            // The click comes while the dialog is open, and is still in the
            // window's connection when the answer is read.
            let other = RustConnection::connect(None).expect("an X server").0;
            press(&other, platform.id().expect("open"));
            other
                .get_input_focus()
                .expect("asked")
                .reply()
                .expect("the server took the press");
            if drop {
                platform.drop_pending_input(inner);
            }
            std::mem::drop(modal);
            Ok(None)
        },
        true,
        {
            let after = Cell::new(None);
            move |_, window: &Window, shared: &Shared| {
                if shared.phase.get() != 2 {
                    return;
                }
                let since = after.get().unwrap_or(shared.ticks.get());
                after.set(Some(since));
                if shared.ticks.get() - since >= 20 {
                    window.close();
                }
            }
        },
    );
    outcome
        .shared
        .events
        .borrow()
        .iter()
        .filter(|event| matches!(event, Event::PointerDown { .. }))
        .count()
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn input_waiting_when_the_answer_comes_is_dropped_with_the_dialog() {
    let _server = x_server();
    let Some(bus) = daemon(false) else { return };
    // Without the last look the press reaches the handler after the
    // dialog, which is the race; with it, it does not.
    assert_eq!(pending_press(&bus, false), 1);
    assert_eq!(pending_press(&bus, true), 0);
}

/// A portal slow to name the request: it takes the dialog's call, says so on
/// `asked`, and names the request only a while after `go`, longer than any
/// fixed wait for it would allow. Gives back the path and the next call,
/// which should be the close.
fn slow_portal(
    bus: &Daemon,
    asked: std::sync::mpsc::Sender<()>,
    go: Option<std::sync::mpsc::Receiver<()>>,
) -> JoinHandle<(String, Message)> {
    portal(&bus.address, move |portal| {
        let (call, handle) = portal.asked(4);
        asked.send(()).expect("the test waits");
        if let Some(go) = go {
            go.recv_timeout(LIMIT).expect("the test goes on");
        }
        std::thread::sleep(Duration::from_millis(1500));
        portal.reply(&call, vec![Value::Path(handle.clone())]);
        (handle, portal.call())
    })
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn the_application_closes_a_dialog_the_portal_names_late() {
    let _server = x_server();
    let Some(bus) = daemon(false) else { return };
    let (asked, was_asked) = std::sync::mpsc::channel();
    let (go, gone) = std::sync::mpsc::channel();
    let thread = slow_portal(&bus, asked, Some(gone));
    let x11 = super::super::app::X11App::new().expect("an X server");
    let ticks = Rc::new(Cell::new(0u32));
    let token = {
        let ticks = Rc::clone(&ticks);
        x11.every(10, move || ticks.set(ticks.get() + 1))
    };
    let mut request = Request::start(
        Endpoint::Address(bus.address.clone()),
        DialogKind::OpenFiles,
        &FileDialog::new(),
        1,
    )
    .expect("starts");
    let end = Instant::now() + LIMIT;
    while !matches!(request.state, State::Opening(_)) {
        assert!(matches!(request.poll(), Ok(Poll::Pending)));
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(5));
    }
    was_asked.recv_timeout(LIMIT).expect("the portal was asked");
    // The window went: the dialog is the application's to close, and the
    // call that closed it did not wait.
    let asked_at = Instant::now();
    x11.close_dialog(request);
    assert!(asked_at.elapsed() < Duration::from_millis(500));
    assert_eq!(x11.dialogs_closing(), 1);
    go.send(()).expect("the portal waits");
    while x11.dialogs_closing() > 0 {
        assert!(Instant::now() < end, "the dialog was never closed");
        x11.pump(&[], None, None).expect("the loop");
    }
    let (handle, close) = thread.join().expect("the portal's script");
    assert_eq!(close.member.as_deref(), Some("Close"));
    assert_eq!(close.path.as_deref(), Some(handle.as_str()));
    // The application's timer went on meanwhile, every 10 ms for 1.5 s.
    assert!(ticks.get() >= 50, "{} ticks", ticks.get());
    x11.cancel(token);
}

#[test]
#[ignore = "needs an X server; the Window probe (X11) job runs it under xvfb-run"]
fn quitting_before_the_portal_names_the_dialog_still_closes_it() {
    let _server = x_server();
    let Some(bus) = daemon(false) else { return };
    let (asked, was_asked) = std::sync::mpsc::channel();
    let thread = slow_portal(&bus, asked, None);
    let outcome = scenario(
        &bus,
        |cx| cx.open_files(&FileDialog::new()),
        true,
        move |app, _, shared| {
            if shared.phase.get() == 1 && was_asked.try_recv().is_ok() {
                app.quit();
            }
        },
    );
    // The run waited for the portal before it returned.
    let (handle, close) = thread.join().expect("the portal's script");
    assert_eq!(close.member.as_deref(), Some("Close"));
    assert_eq!(close.path.as_deref(), Some(handle.as_str()));
    assert_eq!(*outcome.shared.result.borrow(), Some(Ok(None)));
    assert_eq!(outcome.end, Ok(RunEnd::Quit));
}
