//! Signals for Stop-Process and Wait-Process.
#![allow(unsafe_code)]

use std::io;

#[cfg(unix)]
unsafe extern "C" {
    fn kill(pid: i32, signal: i32) -> i32;
}

/// Send `signal` to one process. kill(2) reads zero and negative IDs as whole
/// process groups, or as every process, so only positive IDs are passed on.
#[cfg(unix)]
fn signal_one(pid: i32, signal: i32) -> io::Result<()> {
    if pid <= 0 {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    // SAFETY: kill takes no pointers, and `pid` names a single process.
    if unsafe { kill(pid, signal) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// SIGKILL, which Process.Kill sends on Unix.
pub fn kill_process(pid: i32) -> io::Result<()> {
    #[cfg(unix)]
    {
        signal_one(pid, 9)
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
}

/// Whether a process with this ID exists, running or not yet reaped.
pub fn process_exists(pid: i32) -> bool {
    #[cfg(unix)]
    {
        // Signal 0 only checks; EPERM still proves that the process exists.
        match signal_one(pid, 0) {
            Ok(()) => true,
            Err(error) => error.kind() == io::ErrorKind::PermissionDenied,
        }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::{kill_process, process_exists};

    #[test]
    fn group_and_broadcast_ids_are_never_signalled() {
        for pid in [0, -1, -2, i32::MIN] {
            assert!(kill_process(pid).is_err());
            assert!(!process_exists(pid));
        }
    }
}
