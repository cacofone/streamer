//! Work that must not compete with anything else on the machine.

/// How nice the decoding is: the scheduler puts such a thread on the efficiency cores of a
/// machine that has them, and gives the cores it has to every other program first.
#[cfg(any(target_os = "linux", target_os = "android"))]
const NICE: i32 = 10;

/// Lowers the priority of the thread that calls it. The decoder runs far ahead of the speaker
/// (the buffer holds seconds), so it can always wait for a free moment. Where this machine has no
/// such setting, or refuses it, the thread goes on as it is.
pub(crate) fn lower_priority() {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        // on Linux the nice value is a setting of the thread, not of the process
        let thread = Some(rustix::thread::gettid());
        if let Err(error) = rustix::process::setpriority_process(thread, NICE) {
            tracing::debug!(%error, "the decoder keeps its priority");
        }
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "android")))]
mod tests {
    #[test]
    fn the_thread_that_asks_gets_a_lower_priority_and_no_other_does() {
        let nice_of = |thread: Option<rustix::thread::Pid>| {
            rustix::process::getpriority_process(thread).unwrap()
        };
        let before = nice_of(None);
        let lowered = std::thread::spawn(move || {
            super::lower_priority();
            nice_of(Some(rustix::thread::gettid()))
        })
        .join()
        .unwrap();
        assert!(lowered >= super::NICE.min(19));
        assert_eq!(
            nice_of(None),
            before,
            "the caller's own thread is not touched"
        );
    }
}
