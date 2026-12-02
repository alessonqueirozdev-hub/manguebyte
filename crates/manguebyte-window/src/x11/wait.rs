//! Waiting for the server with a time limit, on descriptors or on a
//! connection's next event.

use std::time::{Duration, Instant};

use rustix::event::{PollFd, Timespec, poll};
use rustix::io::Errno;
use x11rb::connection::Connection as _;
use x11rb::protocol::Event as XEvent;

use super::connect::Connection;

/// Waits until one of `fds` has something to say, or `wait` passes (for
/// ever when `None`). A signal that interrupts the wait ends it early, as
/// if the time had passed; the caller looks and waits again. `false` when
/// the system refuses to wait.
pub(super) fn wait(fds: &mut [PollFd<'_>], wait: Option<Duration>) -> bool {
    let timeout = wait.map(|wait| Timespec {
        // A wait too long for the system's type is as long as it takes.
        tv_sec: i64::try_from(wait.as_secs()).unwrap_or(i64::MAX),
        tv_nsec: wait.subsec_nanos() as _,
    });
    match poll(fds, timeout.as_ref()) {
        Ok(_) | Err(Errno::INTR) => true,
        Err(_) => false,
    }
}

/// The next event of `connection`, waiting for it until `deadline`: `None`
/// when none came by then, `Err` when the connection is gone.
pub(super) fn event_by(connection: &Connection, deadline: Instant) -> Result<Option<XEvent>, ()> {
    loop {
        if let Some(event) = connection.poll_for_event().map_err(|_| ())? {
            return Ok(Some(event));
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(None);
        }
        connection.flush().map_err(|_| ())?;
        let mut fds = [PollFd::new(
            connection.stream(),
            rustix::event::PollFlags::IN,
        )];
        if !wait(&mut fds, Some(left)) {
            return Err(());
        }
    }
}
