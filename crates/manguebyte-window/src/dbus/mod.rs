//! A small D-Bus client (ADR 0030): just what the XDG desktop portal's
//! file chooser needs.
//!
//! Marshalling ([`wire`]), messages ([`message`]), where the session bus is
//! ([`address`]) and a connection that authenticates with `EXTERNAL` and
//! says `Hello` ([`connection`]). It is not a D-Bus library: it does not
//! pass file descriptors, speak other transports or take messages above
//! 16 MiB. It starts no thread, keeps nothing in a static, and never
//! waits for the bus except while setting up.

pub(crate) mod address;
pub(crate) mod connection;
pub(crate) mod message;
pub(crate) mod wire;
