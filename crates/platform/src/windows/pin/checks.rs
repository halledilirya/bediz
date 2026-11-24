//! The checkmark that a pin's Copy or Save turns into once it is done, and the time during which
//! the same action is not repeated.

use std::time::{Duration, Instant};

use bediz_core::delivery::Delivery;
use bediz_core::pin::button::{self, Action, Checkmark};
use windows::core::Result;

use super::Pin;
use super::row::animates;

#[derive(Default)]
pub struct Checks {
    marked: Vec<(Action, Instant)>,
    turning: bool,
    timed: bool,
}

impl Checks {
    fn mark(&mut self, done: Delivery, now: Instant, turning: bool) -> bool {
        let actions = [(Action::Copy, done.copy), (Action::Save, done.save)];
        let mut marked = false;
        for (action, _) in actions.into_iter().filter(|(_, done)| *done) {
            self.marked.retain(|(each, _)| *each != action);
            self.marked.push((action, now));
            marked = true;
        }
        if marked {
            self.turning = turning;
        }
        marked
    }

    fn of(&self, action: Action, now: Instant) -> Option<Checkmark> {
        let (_, since) = self.marked.iter().find(|(each, _)| *each == action)?;
        button::checkmark(now.saturating_duration_since(*since), self.turning)
    }

    fn just_done(&self, asked: Delivery, now: Instant) -> bool {
        let copy = asked.copy && self.of(Action::Copy, now).is_some();
        let save = asked.save && self.of(Action::Save, now).is_some();
        copy || save
    }

    // Drawn only with a timer to take it away, the checkmark never stays after the action is free.
    fn shown(&self, action: Action, now: Instant) -> u8 {
        if !self.timed {
            return 0;
        }
        self.of(action, now)
            .map_or(0, |mark| (mark.shown * 100.0).round() as u8)
    }

    fn step(&mut self, now: Instant) {
        let turning = self.turning;
        self.marked.retain(|(_, since)| {
            button::checkmark(now.saturating_duration_since(*since), turning).is_some()
        });
    }

    fn next(&self, now: Instant) -> Option<Duration> {
        self.marked
            .iter()
            .filter_map(|(action, _)| self.of(*action, now))
            .map(|mark| mark.next)
            .min()
    }
}

impl Pin {
    pub fn delivered(&mut self, done: Delivery) -> Result<()> {
        let now = Instant::now();
        if !self.checks.mark(done, now, animates()) {
            return Ok(());
        }
        self.time_checks(now);
        self.place_button()
    }

    pub fn just_done(&self, asked: Delivery) -> bool {
        self.checks.just_done(asked, Instant::now())
    }

    pub(super) fn checked(&self, action: Action) -> u8 {
        self.checks.shown(action, Instant::now())
    }

    pub(super) fn step_checks(&mut self) {
        let now = Instant::now();
        self.checks.step(now);
        self.time_checks(now);
    }

    fn time_checks(&mut self, now: Instant) {
        self.checks.timed = self.button.check_in(self.checks.next(now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_millis(1000);

    #[test]
    fn a_checkmark_with_no_timer_to_end_it_is_not_drawn_but_still_keeps_the_save_from_repeating() {
        let now = Instant::now();
        let mut checks = Checks::default();
        assert!(checks.mark(Delivery::SAVE, now, false));
        checks.timed = false;
        assert_eq!(checks.shown(Action::Save, now), 0);
        assert!(checks.just_done(Delivery::SAVE, now));
        assert!(!checks.just_done(Delivery::COPY, now));
        assert!(!checks.just_done(Delivery::SAVE, now + SECOND));
    }

    #[test]
    fn a_timed_checkmark_shows_whole_with_animation_effects_off_until_its_second_ends() {
        let now = Instant::now();
        let mut checks = Checks::default();
        checks.mark(Delivery::COPY, now, false);
        checks.timed = true;
        assert_eq!(checks.shown(Action::Copy, now), 100);
        assert_eq!(checks.next(now), Some(SECOND));
        let later = now + SECOND;
        checks.step(later);
        assert_eq!(checks.next(later), None);
        assert_eq!(checks.shown(Action::Copy, later), 0);
        assert!(!checks.just_done(Delivery::COPY, later));
    }

    #[test]
    fn nothing_done_leaves_no_checkmark() {
        let mut checks = Checks::default();
        let nothing = Delivery {
            copy: false,
            save: false,
        };
        assert!(!checks.mark(nothing, Instant::now(), true));
        assert_eq!(checks.next(Instant::now()), None);
    }
}
