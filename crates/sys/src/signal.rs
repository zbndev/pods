//! The stop signal mask inherited at process startup.

use std::io;

/// Unblocks SIGTERM, SIGINT and SIGHUP on this thread before it creates others.
pub fn unblock_stop_signals() -> io::Result<()> {
    #[expect(unsafe_code, reason = "libc exposes no safe sigset_t constructor")]
    // SAFETY: Linux sigset_t is integer storage, for which all-zero bytes are valid.
    let mut set: libc::sigset_t = unsafe { std::mem::zeroed() };

    #[expect(unsafe_code, reason = "libc initializes the empty signal set")]
    // SAFETY: set is writable and aligned for sigset_t.
    let result = unsafe { libc::sigemptyset(&raw mut set) };
    if result != 0 {
        return Err(named("sigemptyset", &io::Error::last_os_error()));
    }

    for (signal, name) in [
        (libc::SIGTERM, "sigaddset SIGTERM"),
        (libc::SIGINT, "sigaddset SIGINT"),
        (libc::SIGHUP, "sigaddset SIGHUP"),
    ] {
        #[expect(unsafe_code, reason = "libc adds a stop signal to the signal set")]
        // SAFETY: set was initialized by sigemptyset and signal is a valid signal number.
        let result = unsafe { libc::sigaddset(&raw mut set, signal) };
        if result != 0 {
            return Err(named(name, &io::Error::last_os_error()));
        }
    }

    #[expect(unsafe_code, reason = "libc changes the calling thread's signal mask")]
    // SAFETY: set is initialized and a null old-set pointer skips saving the previous mask.
    let result =
        unsafe { libc::pthread_sigmask(libc::SIG_UNBLOCK, &raw const set, std::ptr::null_mut()) };
    if result != 0 {
        return Err(named(
            "pthread_sigmask SIG_UNBLOCK",
            &io::Error::from_raw_os_error(result),
        ));
    }
    Ok(())
}

/// Prefixes an OS error with the libc call and signal that produced it.
fn named(call: &str, error: &io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{call}: {error}"))
}
