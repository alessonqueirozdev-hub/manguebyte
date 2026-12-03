//! A connection to a message bus: the `EXTERNAL` authentication, `Hello`,
//! and messages in and out.
//!
//! The socket is blocking for the few calls that must wait (the
//! authentication and `Hello`, with time limits) and read without waiting
//! after that: [`Connection::receive`] gives a message if a whole one is
//! there, and the caller waits for the descriptor
//! ([`Connection::descriptor`]) in its own loop. Nothing here starts a
//! thread or keeps anything in a static, and writes never raise `SIGPIPE`.

use std::fmt;
use std::io::Read as _;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::linux::net::SocketAddrExt as _;
use std::os::unix::net::{SocketAddr, UnixStream};
use std::time::{Duration, Instant};

use rustix::io::Errno;
use rustix::net::{RecvFlags, SendFlags, recv, send};

use super::address::{self, Target};
use super::message::{Kind, MAX_MESSAGE, Message};
use super::wire::Value;

/// How long the authentication and `Hello` may take in all, and how long a
/// write may wait for room.
const SETUP: Duration = Duration::from_secs(5);

/// The longest line of the authentication protocol this client reads.
const MAX_LINE: usize = 4096;

/// Why a bus could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BusError(pub(crate) String);

impl fmt::Display for BusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn error<T>(why: impl Into<String>) -> Result<T, BusError> {
    Err(BusError(why.into()))
}

/// Where to connect.
pub(crate) enum Endpoint {
    /// The session bus the environment names.
    Session,
    /// A bus at an address, as `DBUS_SESSION_BUS_ADDRESS` writes it.
    #[cfg_attr(not(test), allow(dead_code))]
    Address(String),
    /// A socket already connected, whose other end plays the bus.
    #[cfg_attr(not(test), allow(dead_code))]
    Stream(UnixStream),
}

/// A connection that has said `Hello`.
pub(crate) struct Connection {
    stream: UnixStream,
    unique: String,
    input: Vec<u8>,
    serial: u32,
}

/// The hexadecimal of each byte of the decimal `uid`, as `EXTERNAL` sends
/// it.
fn external_response(uid: u32) -> String {
    uid.to_string()
        .bytes()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl Connection {
    /// Connects, authenticates and says `Hello`.
    pub(crate) fn open(endpoint: Endpoint) -> Result<Connection, BusError> {
        let stream = match endpoint {
            Endpoint::Stream(stream) => stream,
            Endpoint::Session => {
                let address = std::env::var_os("DBUS_SESSION_BUS_ADDRESS");
                let runtime = std::env::var_os("XDG_RUNTIME_DIR");
                let targets = address::session(address.as_deref(), runtime.as_deref());
                if targets.is_empty() {
                    return error(
                        "there is no session bus: DBUS_SESSION_BUS_ADDRESS is not a Unix \
                         address and XDG_RUNTIME_DIR is not set",
                    );
                }
                connect(&targets)?
            }
            Endpoint::Address(address) => {
                let targets = address::targets(&address, None);
                if targets.is_empty() {
                    return error("the address names no Unix socket");
                }
                connect(&targets)?
            }
        };
        let io = |what: &'static str| move |why: std::io::Error| BusError(format!("{what}: {why}"));
        stream
            .set_write_timeout(Some(SETUP))
            .map_err(io("setting a time limit on the bus"))?;
        let mut connection = Connection {
            stream,
            unique: String::new(),
            input: Vec::new(),
            serial: 0,
        };
        connection.begin()?;
        Ok(connection)
    }

    /// The name the bus gave this connection (`:1.42`).
    pub(crate) fn unique_name(&self) -> &str {
        &self.unique
    }

    /// The descriptor to wait on for the next message.
    pub(crate) fn descriptor(&self) -> BorrowedFd<'_> {
        self.stream.as_fd()
    }

    /// A serial no message of this connection has had.
    pub(crate) fn next_serial(&mut self) -> u32 {
        self.serial = self.serial.wrapping_add(1).max(1);
        self.serial
    }

    fn write_all(&self, mut bytes: &[u8]) -> Result<(), BusError> {
        while !bytes.is_empty() {
            match send(&self.stream, bytes, SendFlags::NOSIGNAL) {
                Ok(0) => return error("the bus took nothing more"),
                Ok(written) => bytes = &bytes[written..],
                Err(Errno::INTR) => {}
                Err(Errno::AGAIN) => return error("the bus did not take the message in time"),
                Err(why) => return error(format!("writing to the bus: {why}")),
            }
        }
        Ok(())
    }

    /// Sends a message.
    pub(crate) fn send(&self, message: &Message) -> Result<(), BusError> {
        let bytes = message
            .encode(false)
            .map_err(|why| BusError(why.to_string()))?;
        self.write_all(&bytes)
    }

    /// Reads a line of the authentication protocol, up to `deadline`.
    fn line(&mut self, deadline: Instant) -> Result<String, BusError> {
        loop {
            if let Some(end) = self.input.windows(2).position(|pair| pair == b"\r\n") {
                let line: Vec<u8> = self.input.drain(..end + 2).take(end).collect();
                return String::from_utf8(line)
                    .or_else(|_| error("the bus answered with bytes that are not text"));
            }
            if self.input.len() > MAX_LINE {
                return error("the bus answered with a line that never ends");
            }
            self.fill(deadline)?;
        }
    }

    /// Reads what the bus sent, waiting until `deadline` for something.
    fn fill(&mut self, deadline: Instant) -> Result<(), BusError> {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return error("the bus did not answer in time");
        }
        self.stream
            .set_read_timeout(Some(left))
            .map_err(|why| BusError(format!("setting a time limit on the bus: {why}")))?;
        let mut chunk = [0u8; 4096];
        match (&self.stream).read(&mut chunk) {
            Ok(0) => error("the bus closed the connection"),
            Ok(count) => {
                self.input.extend_from_slice(&chunk[..count]);
                Ok(())
            }
            Err(why) if why.kind() == std::io::ErrorKind::Interrupted => Ok(()),
            Err(why)
                if matches!(
                    why.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                error("the bus did not answer in time")
            }
            Err(why) => error(format!("reading from the bus: {why}")),
        }
    }

    /// The authentication, then `Hello`.
    fn begin(&mut self) -> Result<(), BusError> {
        let deadline = Instant::now() + SETUP;
        let uid = rustix::process::getuid().as_raw();
        // One nul byte first, as the protocol says.
        self.write_all(format!("\0AUTH EXTERNAL {}\r\n", external_response(uid)).as_bytes())?;
        let line = self.line(deadline)?;
        if !line.starts_with("OK ") && line != "OK" {
            let shown: String = line.chars().take(80).collect();
            return error(format!(
                "the bus refused to authenticate this user: {shown}"
            ));
        }
        // BEGIN, and the first message right behind it.
        let serial = self.next_serial();
        let hello = Message::call(
            serial,
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "Hello",
            Vec::new(),
        );
        let mut bytes = b"BEGIN\r\n".to_vec();
        bytes.extend(
            hello
                .encode(false)
                .map_err(|why| BusError(why.to_string()))?,
        );
        self.write_all(&bytes)?;
        loop {
            self.fill_until_message(deadline)?;
            let Some(message) = self.receive()? else {
                continue;
            };
            if message.reply_serial != Some(serial) {
                continue;
            }
            return match (message.kind, message.body.first().and_then(Value::as_str)) {
                (Kind::MethodReturn, Some(name)) => {
                    self.unique = name.to_owned();
                    Ok(())
                }
                (Kind::Error, _) => error(format!(
                    "the bus refused Hello: {}",
                    message.error_name.unwrap_or_default()
                )),
                _ => error("the bus answered Hello with something else than a name"),
            };
        }
    }

    /// Waits until a whole message may be there.
    fn fill_until_message(&mut self, deadline: Instant) -> Result<(), BusError> {
        if matches!(Message::frame_len(&self.input), Ok(Some(len)) if self.input.len() >= len) {
            return Ok(());
        }
        self.fill(deadline)
    }

    /// The next message, if a whole one has arrived; never waits.
    pub(crate) fn receive(&mut self) -> Result<Option<Message>, BusError> {
        loop {
            let frame = Message::frame_len(&self.input)
                .map_err(|why| BusError(format!("the bus sent a message that is wrong: {why}")))?;
            if let Some(len) = frame.filter(|&len| self.input.len() >= len) {
                let bytes: Vec<u8> = self.input.drain(..len).collect();
                return Message::decode(&bytes).map(Some).map_err(|why| {
                    BusError(format!("the bus sent a message that is wrong: {why}"))
                });
            }
            // Never more than one more message's worth is kept.
            if self.input.len() > MAX_MESSAGE {
                return error("the bus sent more than this client keeps");
            }
            let mut chunk = [0u8; 4096];
            match recv(&self.stream, &mut chunk[..], RecvFlags::DONTWAIT) {
                Ok((0, _)) => return error("the bus closed the connection"),
                Ok((count, _)) => self.input.extend_from_slice(&chunk[..count]),
                Err(Errno::INTR) => {}
                Err(Errno::AGAIN) => return Ok(None),
                Err(why) => return error(format!("reading from the bus: {why}")),
            }
        }
    }
}

/// The first of `targets` that takes a connection.
fn connect(targets: &[Target]) -> Result<UnixStream, BusError> {
    let mut last = String::from("nothing to connect to");
    for target in targets {
        let connected = match target {
            Target::Path(path) => UnixStream::connect(path),
            Target::Abstract(name) => SocketAddr::from_abstract_name(name)
                .and_then(|address| UnixStream::connect_addr(&address)),
        };
        match connected {
            Ok(stream) => return Ok(stream),
            Err(why) => last = why.to_string(),
        }
    }
    error(format!("the session bus cannot be reached: {last}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_uid_is_sent_as_the_hexadecimal_of_its_decimal_text() {
        // The specification's example: uid 1000.
        assert_eq!(external_response(1000), "31303030");
        assert_eq!(external_response(0), "30");
        assert_eq!(external_response(65534), "3635353334");
    }

    #[test]
    // A socket, which Miri's isolation refuses.
    #[cfg_attr(miri, ignore)]
    fn serials_are_never_zero() {
        let (ours, _theirs) = UnixStream::pair().expect("a pair");
        let mut connection = Connection {
            stream: ours,
            unique: String::new(),
            input: Vec::new(),
            serial: u32::MAX - 1,
        };
        assert_eq!(connection.next_serial(), u32::MAX);
        assert_eq!(connection.next_serial(), 1);
        assert_eq!(connection.next_serial(), 2);
    }
}
