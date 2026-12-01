//! How long a clicked window's own frame is waited for, and whether a frame read is used: one
//! composed within the wait that shows the window where it was, or none, so the window is left as
//! shown.

use std::time::Duration;

// About twice what a window's frame took to come in testing, so a quick Enter still gets it.
pub const WITHIN: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Read {
    Nothing,
    Failed,
    Late(Duration),
    Frame(Duration, Seen),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seen {
    Window,
    Blank,
    Moved,
    OtherSize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settled {
    Used(Duration),
    Hidden,
    Failed,
    Moved,
    OtherSize,
    Late(Duration),
    Blank,
    Missing,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Wait {
    blank: bool,
}

impl Wait {
    // A frame is judged by when Windows composed it, so one read late still counts.
    pub fn settle(
        &mut self,
        read: Read,
        shown: bool,
        waited: Duration,
        last: bool,
    ) -> Option<Settled> {
        let over = last || waited >= WITHIN;
        let settled = match read {
            _ if !shown => Settled::Hidden,
            Read::Failed => Settled::Failed,
            Read::Late(composed) => Settled::Late(composed),
            Read::Frame(composed, _) if is_late(composed) => Settled::Late(composed),
            Read::Frame(composed, Seen::Window) => Settled::Used(composed),
            Read::Frame(_, Seen::Moved) => Settled::Moved,
            Read::Frame(_, Seen::OtherSize) => Settled::OtherSize,
            Read::Frame(_, Seen::Blank) => {
                self.blank = true;
                return over.then_some(Settled::Blank);
            }
            Read::Nothing if !over => return None,
            Read::Nothing if self.blank => Settled::Blank,
            Read::Nothing => Settled::Missing,
        };
        Some(settled)
    }
}

pub fn left(waited: Duration) -> Duration {
    WITHIN.saturating_sub(waited)
}

// A frame is composed before it is read, so a stamp missing or past that is replaced by the read.
pub fn composed(stamped: Option<Duration>, read: Duration) -> Duration {
    stamped.filter(|at| *at <= read).unwrap_or(read)
}

pub fn is_late(composed: Duration) -> bool {
    composed > WITHIN
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOON: Duration = Duration::from_millis(120);
    const LATER: Duration = Duration::from_millis(310);

    fn frame(seen: Seen) -> Read {
        Read::Frame(SOON, seen)
    }

    #[test]
    fn a_frame_showing_the_window_is_used_whenever_it_is_read() {
        for (waited, last) in [(SOON, false), (SOON, true), (LATER, false), (LATER, true)] {
            let settled = Wait::default().settle(frame(Seen::Window), true, waited, last);
            assert_eq!(settled, Some(Settled::Used(SOON)), "{waited:?}, {last}");
        }
    }

    #[test]
    fn a_frame_composed_after_the_wait_is_not_used_on_any_path() {
        for late in [Read::Frame(LATER, Seen::Window), Read::Late(LATER)] {
            for (waited, last) in [(SOON, false), (LATER, false), (LATER, true)] {
                let settled = Wait::default().settle(late, true, waited, last);
                assert_eq!(settled, Some(Settled::Late(LATER)), "{late:?}, {waited:?}");
            }
        }
        let at_the_end = Read::Frame(WITHIN, Seen::Window);
        let settled = Wait::default().settle(at_the_end, true, LATER, true);
        assert_eq!(settled, Some(Settled::Used(WITHIN)));
    }

    #[test]
    fn nothing_read_waits_until_the_time_is_up_or_the_read_is_the_last() {
        let mut wait = Wait::default();
        assert_eq!(wait.settle(Read::Nothing, true, SOON, false), None);
        assert_eq!(
            wait.settle(Read::Nothing, true, WITHIN, false),
            Some(Settled::Missing)
        );
        let settled = Wait::default().settle(Read::Nothing, true, Duration::ZERO, true);
        assert_eq!(settled, Some(Settled::Missing));
    }

    #[test]
    fn a_blank_frame_waits_for_another_and_is_named_when_none_comes() {
        let mut wait = Wait::default();
        assert_eq!(wait.settle(frame(Seen::Blank), true, SOON, false), None);
        assert_eq!(wait.settle(Read::Nothing, true, SOON, false), None);
        assert_eq!(
            wait.settle(Read::Nothing, true, LATER, false),
            Some(Settled::Blank)
        );
        let mut wait = Wait::default();
        assert_eq!(wait.settle(frame(Seen::Blank), true, SOON, false), None);
        assert_eq!(
            wait.settle(frame(Seen::Window), true, SOON, false),
            Some(Settled::Used(SOON))
        );
        let settled = Wait::default().settle(frame(Seen::Blank), true, SOON, true);
        assert_eq!(settled, Some(Settled::Blank));
    }

    #[test]
    fn a_window_gone_ends_the_wait_whatever_was_read() {
        let reads = [
            Read::Nothing,
            Read::Failed,
            frame(Seen::Window),
            frame(Seen::Blank),
            frame(Seen::Moved),
            Read::Frame(LATER, Seen::Window),
            Read::Late(LATER),
        ];
        for read in reads {
            for last in [false, true] {
                let settled = Wait::default().settle(read, false, SOON, last);
                assert_eq!(settled, Some(Settled::Hidden), "{read:?}, {last}");
            }
        }
    }

    #[test]
    fn a_failed_read_or_a_frame_that_does_not_fit_ends_the_wait() {
        let mut wait = Wait::default();
        assert_eq!(
            wait.settle(Read::Failed, true, SOON, false),
            Some(Settled::Failed)
        );
        assert_eq!(
            wait.settle(frame(Seen::Moved), true, SOON, false),
            Some(Settled::Moved)
        );
        assert_eq!(
            wait.settle(frame(Seen::OtherSize), true, SOON, false),
            Some(Settled::OtherSize)
        );
    }

    #[test]
    fn the_time_left_counts_from_the_start_and_never_goes_below_zero() {
        assert_eq!(left(Duration::ZERO), WITHIN);
        assert_eq!(left(SOON), Duration::from_millis(180));
        assert_eq!(left(LATER), Duration::ZERO);
    }

    #[test]
    fn a_stamp_missing_or_after_the_read_gives_way_to_the_read() {
        assert_eq!(composed(Some(SOON), LATER), SOON);
        assert_eq!(composed(Some(LATER), LATER), LATER);
        assert_eq!(composed(Some(Duration::ZERO), SOON), Duration::ZERO);
        assert_eq!(composed(None, SOON), SOON);
        assert_eq!(composed(Some(LATER), SOON), SOON);
        assert!(is_late(composed(None, LATER)));
        assert!(is_late(composed(Some(LATER * 2), LATER)));
        assert!(!is_late(composed(Some(SOON), LATER)));
    }

    #[test]
    fn a_frame_is_late_only_once_composed_past_the_wait() {
        assert!(!is_late(WITHIN));
        assert!(is_late(WITHIN + Duration::from_nanos(1)));
        assert!(!is_late(Duration::ZERO));
    }
}
