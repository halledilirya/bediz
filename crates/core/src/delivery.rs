//! Copying and saving a capture: what was asked, which copy may reach the clipboard last, whether
//! a pin copied again must be copied, the errors either can meet, and the report of what is still
//! under way, what was done and the notices for it.

use thiserror::Error;

use crate::notice::Notice;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Delivery {
    pub copy: bool,
    pub save: bool,
}

impl Delivery {
    pub const COPY_AND_SAVE: Self = Self {
        copy: true,
        save: true,
    };
    pub const COPY: Self = Self {
        copy: true,
        save: false,
    };
    pub const SAVE: Self = Self {
        copy: false,
        save: true,
    };
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CopyOrder {
    latest: u64,
}

impl CopyOrder {
    pub fn upcoming(&self) -> u64 {
        self.latest.wrapping_add(1)
    }

    pub fn accept(&mut self, ticket: u64) {
        self.latest = ticket;
    }

    pub fn is_latest(&self, ticket: u64) -> bool {
        ticket == self.latest
    }

    pub fn reserve(&mut self) -> u64 {
        let ticket = self.upcoming();
        self.accept(ticket);
        ticket
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyAgain {
    Make,
    Confirm,
    Leave,
}

// Left out only while the clipboard is sure to end with this pin, so the last copy asked wins.
pub fn copy_again(
    waiting: impl IntoIterator<Item = u64>,
    order: &CopyOrder,
    held: bool,
    just_done: bool,
) -> CopyAgain {
    if waiting.into_iter().any(|ticket| order.is_latest(ticket)) {
        return CopyAgain::Leave;
    }
    match (held, just_done) {
        (true, true) => CopyAgain::Leave,
        (true, false) => CopyAgain::Confirm,
        (false, _) => CopyAgain::Make,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PinCopy {
    pub pin: u64,
    pub ticket: u64,
    pub changes: u32,
    pub kept_out_of_history: bool,
}

impl PinCopy {
    // Zero is the count Windows gives a process kept from the clipboard, so it proves nothing.
    pub fn still_holds(
        &self,
        pin: u64,
        order: &CopyOrder,
        changes: u32,
        kept_out_of_history: bool,
    ) -> bool {
        self.changes != 0
            && self.pin == pin
            && order.is_latest(self.ticket)
            && self.changes == changes
            && self.kept_out_of_history == kept_out_of_history
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum CopyError {
    #[error("another app keeps the clipboard open")]
    Busy,
    #[error("{0}")]
    Other(String),
    #[error("{0}")]
    Unexpected(String),
}

impl CopyError {
    pub fn locale_id(&self) -> &'static str {
        match self {
            Self::Busy => "copy-error-busy",
            Self::Other(_) => "copy-error-other",
            Self::Unexpected(_) => "copy-error-unexpected",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum SaveError {
    #[error("the disk is full")]
    DiskFull,
    #[error("access to the folder is denied")]
    AccessDenied,
    #[error("the folder does not exist")]
    FolderMissing,
    #[error("another app is using the file")]
    InUse,
    #[error("every numbered file name is taken")]
    NoFreeName,
    #[error("earlier screenshots are still being written")]
    Busy,
    #[error("{0}")]
    Other(String),
    #[error("{0}")]
    Unexpected(String),
}

impl SaveError {
    pub fn locale_id(&self) -> &'static str {
        match self {
            Self::DiskFull => "save-error-disk-full",
            Self::AccessDenied => "save-error-access-denied",
            Self::FolderMissing => "save-error-folder-missing",
            Self::InUse => "save-error-in-use",
            Self::NoFreeName => "save-error-no-free-name",
            Self::Busy => "save-error-busy",
            Self::Other(_) => "save-error-other",
            Self::Unexpected(_) => "save-error-unexpected",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum DeliveryError {
    #[error("earlier screenshots are still being encoded")]
    Busy,
    #[error("{0}")]
    Other(String),
    #[error("{0}")]
    Unexpected(String),
}

impl DeliveryError {
    pub fn locale_id(&self) -> &'static str {
        match self {
            Self::Busy => "delivery-error-busy",
            Self::Other(_) => "delivery-error-other",
            Self::Unexpected(_) => "delivery-error-unexpected",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Part<E> {
    Skipped,
    Waiting,
    Done,
    Failed(E),
    Superseded,
}

impl<E> Part<E> {
    fn asked(asked: bool) -> Self {
        if asked { Self::Waiting } else { Self::Skipped }
    }

    fn settle(&mut self, result: Result<(), E>) {
        if matches!(self, Self::Waiting) {
            *self = match result {
                Ok(()) => Self::Done,
                Err(error) => Self::Failed(error),
            };
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Report {
    copy: Part<CopyError>,
    save: Part<SaveError>,
    failed: Option<DeliveryError>,
}

impl Report {
    pub fn new(delivery: Delivery) -> Self {
        Self {
            copy: Part::asked(delivery.copy),
            save: Part::asked(delivery.save),
            failed: None,
        }
    }

    pub fn copied(&mut self, result: Result<(), CopyError>) {
        self.copy.settle(result);
    }

    pub fn superseded(&mut self) {
        if matches!(self.copy, Part::Waiting) {
            self.copy = Part::Superseded;
        }
    }

    pub fn saved(&mut self, result: Result<(), SaveError>) {
        self.save.settle(result);
    }

    pub fn failed(&mut self, error: DeliveryError) {
        self.failed = Some(error);
    }

    pub fn is_complete(&self) -> bool {
        self.failed.is_some()
            || !(matches!(self.copy, Part::Waiting) || matches!(self.save, Part::Waiting))
    }

    pub fn waiting(&self) -> Delivery {
        Delivery {
            copy: matches!(self.copy, Part::Waiting),
            save: matches!(self.save, Part::Waiting),
        }
    }

    pub fn any_failed(&self) -> bool {
        self.failed.is_some()
            || matches!(self.copy, Part::Failed(_))
            || matches!(self.save, Part::Failed(_))
    }

    pub fn done(&self) -> Delivery {
        Delivery {
            copy: self.failed.is_none() && matches!(self.copy, Part::Done),
            save: self.failed.is_none() && matches!(self.save, Part::Done),
        }
    }

    pub fn notices(&self) -> Vec<Notice> {
        if let Some(error) = &self.failed {
            return vec![Notice::DeliveryFailed(error.clone())];
        }
        if matches!((&self.copy, &self.save), (Part::Done, Part::Done)) {
            return vec![Notice::CopiedAndSaved];
        }
        let copy = match &self.copy {
            Part::Done => Some(Notice::Copied),
            Part::Failed(error) => Some(Notice::CopyFailed(error.clone())),
            Part::Skipped | Part::Waiting | Part::Superseded => None,
        };
        let save = match &self.save {
            Part::Done => Some(Notice::Saved),
            Part::Failed(error) => Some(Notice::SaveFailed(error.clone())),
            Part::Skipped | Part::Waiting | Part::Superseded => None,
        };
        copy.into_iter().chain(save).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accepted(order: &mut CopyOrder) -> u64 {
        let ticket = order.upcoming();
        order.accept(ticket);
        ticket
    }

    fn copy_of(pin: u64, order: &mut CopyOrder) -> PinCopy {
        PinCopy {
            pin,
            ticket: order.reserve(),
            changes: 40,
            kept_out_of_history: false,
        }
    }

    const NOTHING: Delivery = Delivery {
        copy: false,
        save: false,
    };

    #[test]
    fn a_report_tells_what_it_still_waits_for_and_what_was_done() {
        let mut copy = Report::new(Delivery::COPY);
        assert_eq!(copy.waiting(), Delivery::COPY);
        copy.copied(Ok(()));
        assert_eq!(copy.waiting(), NOTHING);
        assert_eq!(copy.done(), Delivery::COPY);
        let mut both = Report::new(Delivery::COPY_AND_SAVE);
        both.superseded();
        both.saved(Err(SaveError::DiskFull));
        assert_eq!(both.done(), NOTHING);
        let mut unread = Report::new(Delivery::SAVE);
        unread.failed(DeliveryError::Busy);
        assert_eq!(unread.done(), NOTHING);
    }

    #[test]
    fn a_report_failed_when_any_part_or_the_whole_failed_but_not_when_superseded() {
        let mut superseded = Report::new(Delivery::COPY_AND_SAVE);
        superseded.superseded();
        superseded.saved(Ok(()));
        assert!(!superseded.any_failed());
        let mut copy = Report::new(Delivery::COPY_AND_SAVE);
        copy.saved(Ok(()));
        copy.copied(Err(CopyError::Busy));
        assert!(copy.any_failed());
        let mut save = Report::new(Delivery::SAVE);
        save.saved(Err(SaveError::FolderMissing));
        assert!(save.any_failed());
        let mut unread = Report::new(Delivery::COPY);
        unread.failed(DeliveryError::Busy);
        assert!(unread.any_failed());
    }

    #[test]
    fn a_pin_asked_again_after_another_copy_is_copied_while_its_first_still_encodes() {
        let mut order = CopyOrder::default();
        let first = order.reserve();
        assert_eq!(copy_again([first], &order, false, false), CopyAgain::Leave);
        order.reserve();
        assert_eq!(copy_again([first], &order, false, false), CopyAgain::Make);
    }

    #[test]
    fn a_pin_copied_again_while_its_checkmark_shows_is_copied_once_the_clipboard_changed() {
        let mut order = CopyOrder::default();
        let copy = copy_of(3, &mut order);
        let held = copy.still_holds(3, &order, 40, false);
        assert_eq!(copy_again([], &order, held, true), CopyAgain::Leave);
        assert_eq!(copy_again([], &order, held, false), CopyAgain::Confirm);
        let elsewhere = copy.still_holds(3, &order, 41, false);
        assert_eq!(copy_again([], &order, elsewhere, true), CopyAgain::Make);
        order.reserve();
        let other_pin = copy.still_holds(3, &order, 40, false);
        assert_eq!(copy_again([], &order, other_pin, true), CopyAgain::Make);
    }

    #[test]
    fn a_pin_copied_again_is_still_on_the_clipboard_while_nothing_changed_it() {
        let mut order = CopyOrder::default();
        let copy = copy_of(3, &mut order);
        assert!(copy.still_holds(3, &order, 40, false));
        assert!(!copy.still_holds(4, &order, 40, false));
        assert!(!copy.still_holds(3, &order, 41, false));
        let unknown = PinCopy { changes: 0, ..copy };
        assert!(!unknown.still_holds(3, &order, 0, false));
    }

    #[test]
    fn a_copy_asked_for_since_or_a_new_history_setting_copies_the_pin_again() {
        let mut order = CopyOrder::default();
        let copy = copy_of(3, &mut order);
        assert!(!copy.still_holds(3, &order, 40, true));
        order.reserve();
        assert!(!copy.still_holds(3, &order, 40, false));
    }

    #[test]
    fn only_the_latest_copy_reaches_the_clipboard() {
        let mut order = CopyOrder::default();
        let screenshot = accepted(&mut order);
        assert!(order.is_latest(screenshot));
        let colour = accepted(&mut order);
        assert!(!order.is_latest(screenshot));
        assert!(order.is_latest(colour));
    }

    #[test]
    fn a_refused_request_keeps_the_last_accepted_copy() {
        let mut order = CopyOrder::default();
        let accepted_copy = accepted(&mut order);
        let refused = order.upcoming();
        assert!(order.is_latest(accepted_copy));
        assert!(!order.is_latest(refused));
        assert_eq!(accepted(&mut order), refused);
        assert!(!order.is_latest(accepted_copy));
    }

    #[test]
    fn a_ticket_never_matches_before_it_is_accepted() {
        let order = CopyOrder::default();
        assert!(!order.is_latest(order.upcoming()));
    }

    #[test]
    fn a_gif_reserved_at_its_stop_is_copied_when_nothing_came_after() {
        let mut order = CopyOrder::default();
        let gif = order.reserve();
        assert!(order.is_latest(gif));
    }

    #[test]
    fn a_copy_asked_after_a_gif_stopped_wins_even_when_the_gif_ends_last() {
        let mut order = CopyOrder::default();
        let gif = order.reserve();
        let screenshot = accepted(&mut order);
        assert!(order.is_latest(screenshot));
        assert!(!order.is_latest(gif));
    }

    #[test]
    fn of_two_gifs_ending_in_reverse_order_the_later_stop_wins() {
        let mut order = CopyOrder::default();
        let first = order.reserve();
        let second = order.reserve();
        assert!(order.is_latest(second));
        assert!(!order.is_latest(first));
    }

    #[test]
    fn a_gif_copy_whose_file_is_checked_slowly_loses_to_a_copy_asked_meanwhile() {
        let mut order = CopyOrder::default();
        let gif = order.reserve();
        let screenshot = accepted(&mut order);
        let again = order.reserve();
        assert!(!order.is_latest(gif));
        assert!(!order.is_latest(screenshot));
        assert!(order.is_latest(again));
    }

    #[test]
    fn a_report_waits_for_every_part_asked_for() {
        let mut report = Report::new(Delivery::COPY_AND_SAVE);
        assert!(!report.is_complete());
        report.copied(Ok(()));
        assert!(!report.is_complete());
        report.saved(Ok(()));
        assert!(report.is_complete());
        assert_eq!(report.notices(), [Notice::CopiedAndSaved]);
    }

    #[test]
    fn a_single_part_reports_alone() {
        let mut copy = Report::new(Delivery::COPY);
        copy.copied(Ok(()));
        assert!(copy.is_complete());
        assert_eq!(copy.notices(), [Notice::Copied]);
        let mut save = Report::new(Delivery::SAVE);
        save.saved(Ok(()));
        assert_eq!(save.notices(), [Notice::Saved]);
    }

    #[test]
    fn a_failed_part_is_reported_next_to_the_one_that_worked() {
        let mut report = Report::new(Delivery::COPY_AND_SAVE);
        report.copied(Ok(()));
        report.saved(Err(SaveError::DiskFull));
        assert_eq!(
            report.notices(),
            [Notice::Copied, Notice::SaveFailed(SaveError::DiskFull)]
        );
    }

    #[test]
    fn a_superseded_copy_says_nothing() {
        let mut report = Report::new(Delivery::COPY);
        report.superseded();
        assert!(report.is_complete());
        assert!(report.notices().is_empty());
        let mut both = Report::new(Delivery::COPY_AND_SAVE);
        both.superseded();
        both.saved(Ok(()));
        assert_eq!(both.notices(), [Notice::Saved]);
    }

    #[test]
    fn a_delivery_that_never_ran_reports_one_failure() {
        let mut report = Report::new(Delivery::COPY_AND_SAVE);
        report.failed(DeliveryError::Busy);
        assert!(report.is_complete());
        assert_eq!(
            report.notices(),
            [Notice::DeliveryFailed(DeliveryError::Busy)]
        );
    }

    #[test]
    fn a_part_settles_only_once() {
        let mut report = Report::new(Delivery::COPY);
        report.copied(Err(CopyError::Busy));
        report.copied(Ok(()));
        report.superseded();
        assert_eq!(report.notices(), [Notice::CopyFailed(CopyError::Busy)]);
    }
}
