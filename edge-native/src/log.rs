// What goes to stderr, which the Node side copies into its log line by line. Shared by the audio bridge and the
// Deck's key sender.

use std::io::Write;
use std::time::{Duration, Instant};

use crate::try_write_line;

/// A failure that stays is written to stderr once. After this long without any failure, one counts as new again.
/// Long enough for what is tried every few seconds. What is tried less often than this has a log with a time of its
/// own (`quiet_again_after`), or every try would count as new.
const QUIET_AGAIN_AFTER: Duration = Duration::from_secs(30);

/// Writes to stderr. A failure that stays (no sound device, a device
/// that another program holds) comes round every two seconds, so each is written once.
pub struct Log<W: Write> {
    to: W,
    /// After this long without any failure, one counts as new again.
    quiet_again_after: Duration,
    /// The failures that were written, by what tells one from another.
    told: Vec<String>,
    /// When something last failed, written or not.
    failed_at: Option<Instant>,
    /// The last line written.
    last: String,
}

impl<W: Write> Log<W> {
    pub fn new(to: W) -> Self {
        Self::quiet_again_after(to, QUIET_AGAIN_AFTER)
    }

    /// A log for failures that come round less often than every 30 seconds: one counts as new again after `after`
    /// without any.
    pub fn quiet_again_after(to: W, after: Duration) -> Self {
        Self {
            to,
            quiet_again_after: after,
            told: Vec::new(),
            failed_at: None,
            last: String::new(),
        }
    }

    /// Something that is not a failure. Not written twice in a row.
    pub fn note(&mut self, line: &str) {
        if self.last != line {
            self.write(line);
        }
    }

    /// A failure. `kind` tells it from another one; the line itself may say more (the command that failed).
    pub fn failure(&mut self, now: Instant, kind: &str, line: &str) {
        self.settle(now);
        self.failed_at = Some(now);
        if !self.told.iter().any(|told| told == kind) {
            // No list of failures gets long, but nothing here may grow without end.
            if self.told.len() >= 64 {
                self.told.clear();
            }
            self.told.push(kind.to_string());
            self.write(line);
        }
    }

    /// Forgets the failures that were written once nothing has failed for a while.
    pub fn settle(&mut self, now: Instant) {
        if self
            .failed_at
            .is_some_and(|at| now.saturating_duration_since(at) >= self.quiet_again_after)
        {
            self.failed_at = None;
            self.told.clear();
        }
    }

    fn write(&mut self, line: &str) {
        let _ = try_write_line(&mut self.to, line);
        self.last = line.to_string();
    }
}

#[cfg(test)]
impl Log<Vec<u8>> {
    /// The lines that were written.
    pub fn lines(&self) -> Vec<String> {
        String::from_utf8_lossy(&self.to)
            .lines()
            .map(str::to_string)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;

    fn written(log: &Log<Vec<u8>>) -> Vec<String> {
        log.lines()
    }

    const NO_DEVICE: &str = "capture error: Element not found. (0x80070490)";
    // Windows has no text for its sound errors: they go by their names (failure.rs).
    const IN_USE: &str = "capture error: AUDCLNT_E_DEVICE_IN_USE (0x8889000A)";
    const UNPLUGGED: &str = "AUDCLNT_E_DEVICE_INVALIDATED (0x88890004)";
    const SECOND: Duration = Duration::from_secs(1);

    #[test]
    fn a_failure_that_stays_is_written_once() {
        let start = Instant::now();
        let mut log = Log::new(Vec::new());
        // No sound device, tried every two seconds for a day.
        for try_ in 0..43_200 {
            let now = start + 2 * try_ * SECOND;
            log.settle(now);
            log.failure(now, NO_DEVICE, NO_DEVICE);
        }
        assert_eq!(written(&log), [NO_DEVICE]);
    }

    #[test]
    fn every_distinct_failure_is_written_once() {
        let start = Instant::now();
        let mut log = Log::new(Vec::new());
        let scan = "session scan failed: Element not found. (0x80070490)";
        for try_ in 0..100 {
            let now = start + 2 * try_ * SECOND;
            for line in [NO_DEVICE, IN_USE, scan] {
                log.failure(now, line, line);
            }
        }
        assert_eq!(written(&log), [NO_DEVICE, IN_USE, scan]);
    }

    #[test]
    fn a_failure_is_new_again_after_30_seconds_without_any() {
        let start = Instant::now();
        let mut log = Log::new(Vec::new());
        log.failure(start, NO_DEVICE, NO_DEVICE);
        log.failure(start + 29 * SECOND, NO_DEVICE, NO_DEVICE);
        // 29 seconds after the last one: still the same trouble.
        log.settle(start + 58 * SECOND);
        log.failure(start + 58 * SECOND, NO_DEVICE, NO_DEVICE);
        assert_eq!(written(&log).len(), 1);
        // A device was there for half a minute and is gone again.
        log.settle(start + 88 * SECOND);
        log.failure(start + 90 * SECOND, NO_DEVICE, NO_DEVICE);
        assert_eq!(written(&log), [NO_DEVICE, NO_DEVICE]);
        // Also when nothing looked at the clock in between.
        log.failure(start + 200 * SECOND, NO_DEVICE, NO_DEVICE);
        assert_eq!(written(&log).len(), 3);
    }

    #[test]
    fn a_log_for_what_fails_less_often_waits_as_long_as_it_is_told() {
        let start = Instant::now();
        let minute = 60 * SECOND;
        // Something that is tried once a minute, and fails every time for a day.
        let mut log = Log::quiet_again_after(Vec::new(), 5 * minute);
        for try_ in 0..1440 {
            log.failure(start + try_ * minute, NO_DEVICE, NO_DEVICE);
        }
        assert_eq!(written(&log), [NO_DEVICE]);
        // With the 30 seconds of a log for what fails every few seconds, each of those is new.
        let mut usual = Log::new(Vec::new());
        for try_ in 0..1440 {
            usual.failure(start + try_ * minute, NO_DEVICE, NO_DEVICE);
        }
        assert_eq!(written(&usual).len(), 1440);
        // It is new again after the time the log was given, and not a second sooner.
        let last = start + 1439 * minute;
        log.failure(last + 5 * minute - SECOND, NO_DEVICE, NO_DEVICE);
        assert_eq!(written(&log).len(), 1);
        log.failure(last + 10 * minute - SECOND, NO_DEVICE, NO_DEVICE);
        assert_eq!(written(&log), [NO_DEVICE, NO_DEVICE]);
    }

    #[test]
    fn failed_commands_of_one_kind_are_written_once_with_the_first_ones_line() {
        let start = Instant::now();
        let mut log = Log::new(Vec::new());
        for (i, level) in ["0.31", "0.32", "0.33"].iter().enumerate() {
            log.failure(
                start + i as u32 * SECOND,
                &format!("command vol failed: {UNPLUGGED}"),
                &format!("command 'vol {level}' failed: {UNPLUGGED}"),
            );
        }
        log.failure(
            start,
            &format!("command mute failed: {UNPLUGGED}"),
            &format!("command 'mute 1' failed: {UNPLUGGED}"),
        );
        assert_eq!(
            written(&log),
            [
                "command 'vol 0.31' failed: AUDCLNT_E_DEVICE_INVALIDATED (0x88890004)",
                "command 'mute 1' failed: AUDCLNT_E_DEVICE_INVALIDATED (0x88890004)"
            ]
        );
    }

    #[test]
    fn a_note_is_not_written_twice_in_a_row() {
        let start = Instant::now();
        let mut log = Log::new(Vec::new());
        let capturing = "capturing 48000 Hz, 2 ch, 32-bit float";
        log.note(capturing);
        log.note(capturing);
        assert_eq!(written(&log), [capturing]);
        // After a failure that was written it says that it is capturing again.
        log.failure(start, NO_DEVICE, NO_DEVICE);
        log.note(capturing);
        assert_eq!(written(&log), [capturing, NO_DEVICE, capturing]);
        // A capture that fails again and again right after it opened: nothing new, nothing written.
        for try_ in 1..100 {
            log.failure(start + 2 * try_ * SECOND, NO_DEVICE, NO_DEVICE);
            log.note(capturing);
        }
        assert_eq!(written(&log).len(), 3);
        log.note("default output changed, reopening capture");
        log.note(capturing);
        assert_eq!(written(&log).len(), 5);
    }

    #[test]
    fn the_list_of_failures_does_not_grow_without_end() {
        let start = Instant::now();
        let mut log = Log::new(Vec::new());
        for i in 0..1000 {
            let line = format!("capture error: {i}");
            log.failure(start, &line, &line);
        }
        assert!(log.told.len() <= 64);
        assert_eq!(written(&log).len(), 1000);
    }

    #[test]
    fn a_log_whose_pipe_is_gone_does_not_panic() {
        struct Broken;
        impl Write for Broken {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
        }
        let mut log = Log::new(Broken);
        log.note("capturing 48000 Hz, 2 ch, 32-bit float");
        log.failure(Instant::now(), NO_DEVICE, NO_DEVICE);
    }
}
