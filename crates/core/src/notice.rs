//! What the user is told after a capture, copy, save, recording, pin, an image opened to mark up
//! or a reading of text and QR codes, with each notice's locale id and argument and whether it
//! shows as a label, as a Windows notification or not at all.

use thiserror::Error;

use crate::delivery::{CopyError, DeliveryError, SaveError};
use crate::picture::OpenError;
use crate::recording::{RecordingStop, clock_text};
use crate::scroll::ScrollStop;
use crate::settings::Confirmations;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum Notice {
    #[error("copied")]
    Copied,
    #[error("saved")]
    Saved,
    #[error("copied and saved")]
    CopiedAndSaved,
    #[error("copied colour")]
    ColourCopied(String),
    #[error("not copied: {0}")]
    CopyFailed(CopyError),
    #[error("not saved: {0}")]
    SaveFailed(SaveError),
    #[error("not copied or saved: {0}")]
    DeliveryFailed(DeliveryError),
    #[error("capture failed: {0}")]
    CaptureFailed(String),
    #[error("GIF saved")]
    GifSaved,
    #[error("GIF copied and saved")]
    GifCopiedAndSaved,
    #[error("GIF not deleted: {0}")]
    GifNotDeleted(String),
    #[error("recording stopped: {0}")]
    RecordingStopped(RecordingStop),
    #[error("scrolling capture stopped: {0}")]
    ScrollingStopped(ScrollStop),
    #[error("image not opened: {0}")]
    ImageNotOpened(OpenError),
    #[error("copied text")]
    TextCopied,
    #[error("copied a QR code")]
    CodeCopied(String),
    #[error("copied QR codes")]
    CodesCopied(String),
    #[error("no text found")]
    NoTextFound,
    #[error("no Windows language can read text")]
    NoTextLanguage,
    #[error("the language chosen to read text is not installed")]
    TextLanguageMissing,
    #[error("text not read: {0}")]
    TextNotRead(String),
    #[error("text not read in a language installed while Bediz was running: {0}")]
    TextNeedsRestart(String),
    #[error("pinned")]
    Pinned,
    #[error("not pinned: the graphics card has no room left for it")]
    PinNoRoom,
    #[error("not pinned: {0}")]
    PinFailed(String),
    #[error("pin not shown, kept hidden: {0}")]
    PinNotShown(String),
}

impl Notice {
    pub fn locale_id(&self) -> &'static str {
        match self {
            Self::Copied => "label-copied",
            Self::Saved => "label-saved",
            Self::CopiedAndSaved => "label-copied-and-saved",
            Self::ColourCopied(_) => "label-colour-copied",
            Self::CopyFailed(error) => error.locale_id(),
            Self::SaveFailed(error) => error.locale_id(),
            Self::DeliveryFailed(error) => error.locale_id(),
            Self::CaptureFailed(_) => "capture-error",
            Self::GifSaved => "label-gif-saved",
            Self::GifCopiedAndSaved => "label-gif-copied-and-saved",
            Self::GifNotDeleted(_) => "label-gif-not-deleted",
            Self::RecordingStopped(stop) => stop.locale_id(),
            Self::ScrollingStopped(stop) => stop.locale_id(),
            Self::ImageNotOpened(error) => error.locale_id(),
            Self::TextCopied => "overlay-text-copied",
            Self::CodeCopied(_) => "overlay-qr-copied",
            Self::CodesCopied(_) => "overlay-qrs-copied",
            Self::NoTextFound => "overlay-text-not-found",
            Self::NoTextLanguage => "overlay-text-no-language",
            Self::TextLanguageMissing => "overlay-text-language-missing",
            Self::TextNotRead(_) => "overlay-text-failed",
            Self::TextNeedsRestart(_) => "overlay-text-restart",
            Self::Pinned => "label-pinned",
            Self::PinNoRoom => "pin-error-no-room",
            Self::PinFailed(_) => "pin-error-unexpected",
            Self::PinNotShown(_) => "pin-error-not-shown",
        }
    }

    // Other holds Windows' own text in the user's language; English details stay in the log.
    pub fn argument(&self) -> Option<(&'static str, String)> {
        match self {
            Self::ColourCopied(colour) => Some(("colour", colour.clone())),
            Self::CodeCopied(content) | Self::CodesCopied(content) => {
                Some(("content", content.clone()))
            }
            Self::CopyFailed(CopyError::Other(reason))
            | Self::SaveFailed(SaveError::Other(reason))
            | Self::DeliveryFailed(DeliveryError::Other(reason))
            | Self::ImageNotOpened(OpenError::Other(reason))
            | Self::GifNotDeleted(reason) => Some(("reason", reason.clone())),
            Self::RecordingStopped(RecordingStop::TimeLimit(limit)) => {
                Some(("limit", clock_text(*limit)))
            }
            _ => None,
        }
    }

    // Words copied leave the selection open, so nothing else shows that the copy happened; a QR
    // code can hide a link, so what it says is always shown.
    pub fn is_announcement(&self) -> bool {
        matches!(
            self,
            Self::RecordingStopped(_)
                | Self::ScrollingStopped(_)
                | Self::TextCopied
                | Self::CodeCopied(_)
                | Self::CodesCopied(_)
        )
    }

    pub fn is_saved_gif(&self) -> bool {
        matches!(self, Self::GifSaved | Self::GifCopiedAndSaved)
    }

    pub fn is_failure(&self) -> bool {
        matches!(
            self,
            Self::CopyFailed(_)
                | Self::SaveFailed(_)
                | Self::DeliveryFailed(_)
                | Self::CaptureFailed(_)
                | Self::GifNotDeleted(_)
                | Self::ImageNotOpened(_)
                | Self::NoTextFound
                | Self::NoTextLanguage
                | Self::TextLanguageMissing
                | Self::TextNotRead(_)
                | Self::TextNeedsRestart(_)
                | Self::PinNoRoom
                | Self::PinFailed(_)
                | Self::PinNotShown(_)
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shown {
    Label,
    Notification,
}

// Failures and announcements stay labels whatever is chosen: a notification can be silenced.
pub fn shown_as(notices: &[Notice], confirmations: Confirmations) -> Option<Shown> {
    if notices.is_empty() {
        return None;
    }
    if notices
        .iter()
        .any(|notice| notice.is_failure() || notice.is_announcement())
    {
        return Some(Shown::Label);
    }
    match confirmations {
        Confirmations::Off => None,
        Confirmations::Label => Some(Shown::Label),
        Confirmations::Notification => Some(Shown::Notification),
    }
}

// The GIF's own window already says it was saved; a label beside it would say it twice.
pub fn beside_gif_window(notices: Vec<Notice>, window_shown: bool) -> Vec<Notice> {
    if window_shown {
        notices
            .into_iter()
            .filter(|notice| !notice.is_saved_gif())
            .collect()
    } else {
        notices
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const EVERY: [Confirmations; 3] = [
        Confirmations::Off,
        Confirmations::Label,
        Confirmations::Notification,
    ];

    fn always_a_label(notices: &[Notice]) -> bool {
        EVERY
            .iter()
            .all(|chosen| shown_as(notices, *chosen) == Some(Shown::Label))
    }

    fn as_chosen(notices: &[Notice]) -> bool {
        shown_as(notices, Confirmations::Off).is_none()
            && shown_as(notices, Confirmations::Label) == Some(Shown::Label)
            && shown_as(notices, Confirmations::Notification) == Some(Shown::Notification)
    }

    #[test]
    fn failures_are_a_label_whatever_is_chosen_and_successes_show_as_chosen() {
        let partly = [Notice::Copied, Notice::SaveFailed(SaveError::DiskFull)];
        assert!(always_a_label(&partly));
        assert!(as_chosen(&[Notice::CopiedAndSaved]));
        assert!(as_chosen(&[Notice::Copied]));
        assert!(as_chosen(&[Notice::Saved]));
        assert!(EVERY.iter().all(|chosen| shown_as(&[], *chosen).is_none()));
    }

    #[test]
    fn copied_text_is_always_said_and_text_not_read_is_a_failure() {
        assert!(always_a_label(&[Notice::TextCopied]));
        assert!(!Notice::TextCopied.is_failure());
        assert!(always_a_label(&[Notice::NoTextFound]));
        assert!(always_a_label(&[Notice::NoTextLanguage]));
        assert!(always_a_label(&[Notice::TextLanguageMissing]));
        assert!(Notice::TextNotRead("reason".to_owned()).is_failure());
        assert!(always_a_label(&[Notice::TextNeedsRestart(
            "reason".to_owned()
        )]));
        assert_eq!(Notice::TextCopied.locale_id(), "overlay-text-copied");
    }

    #[test]
    fn what_a_qr_code_says_is_always_shown_and_never_logged() {
        let link = Notice::CodeCopied("https://example.com".to_owned());
        assert!(always_a_label(std::slice::from_ref(&link)));
        assert!(!link.is_failure());
        assert_eq!(
            link.argument(),
            Some(("content", "https://example.com".to_owned()))
        );
        assert!(!link.to_string().contains("example"));
        let several = Notice::CodesCopied("secret\nlink".to_owned());
        assert!(always_a_label(std::slice::from_ref(&several)));
        assert!(!several.to_string().contains("secret"));
    }

    #[test]
    fn a_recording_that_stopped_by_itself_is_always_announced() {
        let stopped = [
            Notice::RecordingStopped(RecordingStop::Memory),
            Notice::GifSaved,
        ];
        assert!(always_a_label(&stopped));
        assert!(!stopped.iter().any(Notice::is_failure));
        assert!(as_chosen(&[Notice::GifSaved]));
    }

    #[test]
    fn the_gif_window_takes_the_place_of_a_saved_label_but_never_of_a_problem() {
        let saved = vec![
            Notice::RecordingStopped(RecordingStop::Memory),
            Notice::GifSaved,
            Notice::CopyFailed(CopyError::Busy),
        ];
        assert_eq!(
            beside_gif_window(saved.clone(), true),
            [
                Notice::RecordingStopped(RecordingStop::Memory),
                Notice::CopyFailed(CopyError::Busy),
            ]
        );
        assert_eq!(beside_gif_window(saved.clone(), false), saved);
        assert!(beside_gif_window(vec![Notice::GifCopiedAndSaved], true).is_empty());
        assert!(as_chosen(&[Notice::GifCopiedAndSaved]));
        assert_eq!(
            Notice::GifCopiedAndSaved.locale_id(),
            "label-gif-copied-and-saved"
        );
    }

    #[test]
    fn a_pin_is_confirmed_like_a_copy_and_one_not_made_is_always_said() {
        assert!(as_chosen(&[Notice::Pinned]));
        assert!(always_a_label(&[Notice::PinNoRoom]));
        let failed = Notice::PinFailed("the device was removed".to_owned());
        assert!(always_a_label(std::slice::from_ref(&failed)));
        assert_eq!(failed.argument(), None);
        assert!(failed.to_string().contains("device was removed"));
        let hidden = Notice::PinNotShown("out of memory".to_owned());
        assert!(always_a_label(std::slice::from_ref(&hidden)));
        assert_eq!(hidden.argument(), None);
        assert!(hidden.to_string().contains("out of memory"));
    }

    #[test]
    fn a_time_limit_is_passed_as_minutes_and_seconds() {
        let notice = Notice::RecordingStopped(RecordingStop::TimeLimit(Duration::from_secs(90)));
        assert_eq!(notice.locale_id(), "recording-stopped-time-limit");
        assert_eq!(notice.argument(), Some(("limit", "1:30".to_owned())));
        assert_eq!(
            Notice::RecordingStopped(RecordingStop::Display).argument(),
            None
        );
    }

    #[test]
    fn a_stopped_scrolling_capture_is_always_said_and_is_no_failure() {
        let stopped = Notice::ScrollingStopped(ScrollStop::Longest);
        assert_eq!(stopped.locale_id(), "scrolling-stopped-longest");
        assert!(always_a_label(std::slice::from_ref(&stopped)));
        assert!(!stopped.is_failure());
        assert_eq!(stopped.argument(), None);
    }

    #[test]
    fn the_colour_is_never_in_the_log_text() {
        let notice = Notice::ColourCopied("#FFA010".to_owned());
        assert!(as_chosen(std::slice::from_ref(&notice)));
        assert!(!notice.to_string().contains("FFA010"));
        assert_eq!(notice.argument(), Some(("colour", "#FFA010".to_owned())));
    }

    #[test]
    fn reasons_are_passed_to_the_message() {
        let notice = Notice::SaveFailed(SaveError::Other("network gone".to_owned()));
        assert_eq!(notice.locale_id(), "save-error-other");
        assert_eq!(
            notice.argument(),
            Some(("reason", "network gone".to_owned()))
        );
        assert!(notice.is_failure());
        assert_eq!(Notice::Saved.argument(), None);
        assert!(!Notice::Saved.is_failure());
        let kept = Notice::GifNotDeleted("in use".to_owned());
        assert_eq!(kept.locale_id(), "label-gif-not-deleted");
        assert_eq!(kept.argument(), Some(("reason", "in use".to_owned())));
        assert!(kept.is_failure());
    }

    #[test]
    fn an_image_not_opened_is_a_failure_with_windows_own_reason_only() {
        let other = Notice::ImageNotOpened(OpenError::Other("access denied".to_owned()));
        assert_eq!(other.locale_id(), "open-error-other");
        assert_eq!(
            other.argument(),
            Some(("reason", "access denied".to_owned()))
        );
        assert!(other.is_failure());
        let unreadable = Notice::ImageNotOpened(OpenError::Unreadable("bad header".to_owned()));
        assert_eq!(unreadable.argument(), None);
        assert!(unreadable.to_string().contains("bad header"));
        assert!(Notice::ImageNotOpened(OpenError::NoImage).is_failure());
    }

    #[test]
    fn an_unexpected_detail_goes_to_the_log_but_not_to_the_label() {
        let detail = "the selection is on no monitor";
        for notice in [
            Notice::CopyFailed(CopyError::Unexpected(detail.to_owned())),
            Notice::SaveFailed(SaveError::Unexpected(detail.to_owned())),
            Notice::DeliveryFailed(DeliveryError::Unexpected(detail.to_owned())),
            Notice::CaptureFailed(detail.to_owned()),
        ] {
            assert_eq!(notice.argument(), None, "{notice}");
            assert!(notice.to_string().contains(detail), "{notice}");
            assert!(notice.is_failure());
        }
        assert_eq!(
            Notice::CopyFailed(CopyError::Unexpected(detail.to_owned())).locale_id(),
            "copy-error-unexpected"
        );
    }
}
