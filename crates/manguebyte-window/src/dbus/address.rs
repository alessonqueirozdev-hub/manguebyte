//! Where the session bus is: the addresses the specification describes.
//!
//! An address is `transport:key=value,key=value`; several are separated by
//! `;` and tried in order. Values are escaped: every byte but
//! `[-0-9A-Za-z_/.*]` is `%` and two hexadecimal digits. Only the `unix`
//! transport is spoken here.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

/// Where a Unix socket is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Target {
    /// A file.
    Path(PathBuf),
    /// A name in Linux's abstract namespace.
    Abstract(Vec<u8>),
}

/// The bytes `text` writes, or `None` if it escapes badly: a `%` that is
/// not followed by two hexadecimal digits, or a byte that must be escaped
/// and is not.
fn unescape(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        if first == b'%' {
            let digits = after.get(..2)?;
            let high = char::from(digits[0]).to_digit(16)?;
            let low = char::from(digits[1]).to_digit(16)?;
            // Two digits below 16 make a byte.
            bytes.push((high * 16 + low) as u8);
            rest = &after[2..];
        } else if first.is_ascii_alphanumeric() || b"-_/.*".contains(&first) {
            bytes.push(first);
            rest = after;
        } else {
            return None;
        }
    }
    Some(bytes)
}

/// The sockets `address` names that can be tried, in order. `runtime` is
/// `XDG_RUNTIME_DIR`, which `runtime=yes` means (the bus's socket there is
/// called `bus`). Transports other than `unix`, and malformed entries, give
/// nothing.
pub(crate) fn targets(address: &str, runtime: Option<&OsStr>) -> Vec<Target> {
    address
        .split(';')
        .filter_map(|entry| {
            let (transport, keys) = entry.split_once(':')?;
            if transport != "unix" {
                return None;
            }
            let mut found = None;
            for pair in keys.split(',') {
                let (key, value) = pair.split_once('=')?;
                let target = match key {
                    "path" => Target::Path(PathBuf::from(OsString::from_vec(unescape(value)?))),
                    "abstract" => Target::Abstract(unescape(value)?),
                    "runtime" if value == "yes" => {
                        Target::Path(PathBuf::from(runtime?).join("bus"))
                    }
                    // `guid` and the like say nothing about where.
                    _ => continue,
                };
                // Exactly one place is named.
                if found.replace(target).is_some() {
                    return None;
                }
            }
            found
        })
        .collect()
}

/// The addresses to try for the session bus: the environment's, else the
/// bus of the person's runtime directory, where systemd and `dbus-daemon`
/// put it by default.
pub(crate) fn session(address: Option<&OsStr>, runtime: Option<&OsStr>) -> Vec<Target> {
    match address {
        Some(address) => targets(&String::from_utf8_lossy(address.as_bytes()), runtime),
        None => targets("unix:runtime=yes", runtime),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &str) -> Target {
        Target::Path(PathBuf::from(text))
    }

    #[test]
    fn addresses_name_paths_and_abstract_sockets() {
        let run = Some(OsStr::new("/run/user/1000"));
        assert_eq!(
            targets("unix:path=/run/user/1000/bus", run),
            [path("/run/user/1000/bus")]
        );
        assert_eq!(
            targets("unix:abstract=/tmp/dbus-Ab12,guid=0123456789abcdef", run),
            [Target::Abstract(b"/tmp/dbus-Ab12".to_vec())]
        );
        assert_eq!(
            targets("unix:runtime=yes", run),
            [path("/run/user/1000/bus")]
        );
        // Several, tried in order; other transports are skipped.
        assert_eq!(
            targets("tcp:host=h,port=1;unix:path=/a;unix:path=/b", run),
            [path("/a"), path("/b")]
        );
    }

    #[test]
    fn escaped_bytes_are_unescaped_and_bad_escapes_refused() {
        assert_eq!(
            targets("unix:path=/tmp/a%20b%2Cc%3d%25", None),
            [path("/tmp/a b,c=%")]
        );
        assert_eq!(targets("unix:path=/tmp/%FF", None).len(), 1);
        assert_eq!(
            targets("unix:abstract=%00x", None),
            [Target::Abstract(b"\0x".to_vec())]
        );
        for bad in [
            "unix:path=/tmp/a%2",
            "unix:path=/tmp/a%zz",
            "unix:path=/tmp/a b",
            "unix:path=/tmp/é",
            "unix:path=/a,abstract=b",
            "unix:guid=1234",
            "unix:",
            "unix",
            "unix:path",
            "",
        ] {
            assert_eq!(targets(bad, None), [], "{bad}");
        }
        // `runtime=yes` needs a runtime directory.
        assert_eq!(targets("unix:runtime=yes", None), []);
    }

    #[test]
    fn the_session_bus_is_the_environments_else_the_runtime_directorys() {
        let run = Some(OsStr::new("/run/user/7"));
        let set = Some(OsStr::new("unix:path=/x/bus"));
        assert_eq!(session(set, run), [path("/x/bus")]);
        assert_eq!(session(None, run), [path("/run/user/7/bus")]);
        assert_eq!(session(None, None), []);
        // An address that is no use is not replaced by a guess.
        assert_eq!(session(Some(OsStr::new("autolaunch:")), run), []);
    }
}
