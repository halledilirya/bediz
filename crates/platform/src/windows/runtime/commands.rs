//! Acts on the commands the app sends and shows the labels: held back while a selection is open
//! unless they are about it, errors kept up as long as Windows keeps its notifications; a success
//! goes as a Windows notification when chosen, and every label too while a screen reader runs.

use std::sync::PoisonError;
use std::time::Duration;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    KillTimer, SPI_GETMESSAGEDURATION, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SetTimer,
    SystemParametersInfoW,
};

use super::markup_bar::MarkupBar;
use super::{LABEL_MILLISECONDS, LABEL_TIMER, Runtime};
use crate::event::{Command, Event, Label};
use crate::windows::session::Purpose;
use crate::windows::{startup, toast};

impl Runtime {
    pub(super) fn on_commands(&mut self) {
        let commands =
            std::mem::take(&mut *self.commands.lock().unwrap_or_else(PoisonError::into_inner));
        for command in commands {
            match command {
                Command::Capture | Command::CaptureAfterMenu | Command::RecordGif
                    if self.recording.is_some() =>
                {
                    self.stop_recording(None);
                }
                Command::Capture | Command::CaptureAfterMenu if self.scrolling.is_some() => {
                    self.end_scrolling(Some(self.enter), None);
                }
                Command::RecordGif | Command::MarkUp(_) if self.scrolling.is_some() => {}
                Command::Capture => self.open(Duration::ZERO, Purpose::Screenshot),
                Command::CaptureAfterMenu => self.open_after_menu(),
                Command::CaptureIn(delay) => self.capture_in(delay),
                Command::CancelDelay => self.cancel_delay(),
                Command::MarkUp(from) => self.mark_up(from),
                Command::RecordGif if self.closing() => {}
                Command::RecordGif => self.open(Duration::ZERO, Purpose::Recording),
                Command::RetryHotkey => {
                    let change = self.hotkey.refresh();
                    self.report_hotkey(change);
                    let change = self.gif_hotkey.refresh();
                    self.report_gif_hotkey(change);
                }
                Command::TakePrintScreen => {
                    let mut notes = Vec::new();
                    let change = self.hotkey.take_from_snipping_tool(&mut notes);
                    let gif_change = self.gif_hotkey.setting_changed(&mut notes);
                    self.emit_notes(notes);
                    self.report_hotkey(change);
                    self.report_gif_hotkey(gif_change);
                }
                Command::SetHotkey { hotkey, yields } => {
                    let change = self.hotkey.set(hotkey, yields);
                    self.report_hotkey(change);
                }
                Command::SetGifHotkey { hotkey, yields } => {
                    let change = self.gif_hotkey.set_or_clear(hotkey, yields);
                    self.report_gif_hotkey(change);
                }
                Command::RecordHotkey(recording) => self.recording_hotkey = recording,
                Command::SetAllocation(allocation) => self.set_allocation(allocation),
                Command::SetWindowDetection(detect) => self.detect_windows = detect,
                Command::SetWindowTransparency(on) => {
                    self.window_transparency = on;
                    self.follow_click();
                }
                Command::SetWindowShadow(on) => self.window_shadow = on,
                Command::SetEnter(delivery) => self.enter = delivery,
                Command::SetSaving { folder, file_name } => {
                    self.save_folder = folder;
                    self.file_name = file_name;
                }
                Command::KeepOutOfHistory(keep_out) => self.keep_out_of_history = keep_out,
                Command::SetTextLayout(layout) => self.text_layout = layout,
                Command::SetTextLanguage(language) => self.text_language = language,
                Command::ShowPinsInCaptures(shown) => self.show_pins_in_captures(shown),
                Command::Pins(action) if self.holds_pins_back(action) => {
                    self.hold_pins_back(action);
                }
                Command::Pins(action) => {
                    // Actions held back before it reach the shelf first, so the last click wins.
                    self.let_held_actions_go();
                    self.on_pin_action(action);
                }
                Command::SetRecordingOptions(options) => self.recording_options = options,
                Command::Quit(step) => self.on_quit(step),
                Command::ReserveGifCopy { id } => self.reserve_gif_copy(id),
                Command::CopyGif { id, path } => self.copy_gif(id, &path),
                Command::SetLastRegion(region) => self.last_region = region,
                Command::SetStartWithWindows { on, request } => {
                    self.start_with_windows(on, request);
                }
                Command::ShowLabel(label) => self.show_label(label),
                Command::SetMenuTexts(texts) => {
                    self.retitle_pins(&texts.pins);
                    self.menu_texts = Some(*texts);
                }
                Command::Resume => self.resume(),
                Command::Recording(action) => self.on_recording_action(action),
            }
        }
    }

    fn start_with_windows(&self, on: bool, request: u64) {
        let failure = startup::start_with_windows(on)
            .err()
            .map(|error| error.to_string());
        (self.sink)(Event::StartWithWindows {
            on,
            request,
            failure,
        });
    }

    // A label from a save that ended in the background must not cover the screen being selected.
    pub(super) fn show_label(&mut self, label: Label) {
        self.toasts.count_label();
        if self.session.is_some() && !label.at_once {
            let waiting = self.label_after_overlay.take();
            self.label_after_overlay = Some(deferred(waiting, label));
            return;
        }
        let label = if label.notification {
            match self.toasts.send(label, true) {
                Ok(()) => return,
                Err((label, error)) => {
                    self.note_not_notified(&error.to_string());
                    label
                }
            }
        } else {
            label
        };
        let Some(window) = &self.label else {
            return;
        };
        let colours = self.colours.as_ref();
        let shown = if self.session.is_some() {
            let bar = self.markup_bar.as_ref().and_then(MarkupBar::bounds);
            window.show_beside(&label, colours, bar)
        } else {
            window.show(&label, colours)
        };
        let shown = match shown {
            Ok(shown) => shown,
            Err(error) => {
                self.emit_notes(vec![format!(
                    "the confirmation could not be shown: {error}"
                )]);
                return;
            }
        };
        if let Err(error) = window.announce(&label, shown) {
            self.emit_notes(vec![format!(
                "the confirmation could not be passed to a screen reader: {error}"
            )]);
        }
        if toast::screen_reader_running()
            && let Err((_, error)) = self.toasts.send(label.clone(), false)
        {
            self.note_not_notified(&error.to_string());
        }
        let shown_for = if label.warning {
            warning_milliseconds()
        } else {
            LABEL_MILLISECONDS
        };
        let _ = unsafe { SetTimer(Some(self.window.0), LABEL_TIMER, shown_for, None) };
    }

    pub(super) fn on_toasts_not_shown(&mut self) {
        for not_shown in self.toasts.take_not_shown() {
            self.note_not_notified(&not_shown.problem);
            if let Some(label) = not_shown.label {
                self.show_label(Label {
                    notification: false,
                    ..label
                });
            }
        }
    }

    fn note_not_notified(&self, problem: &str) {
        self.emit_notes(vec![format!(
            "the confirmation could not be shown as a Windows notification: {problem}"
        )]);
    }

    pub(super) fn hide_label(&mut self) {
        let _ = unsafe { KillTimer(Some(self.window.0), LABEL_TIMER) };
        let Some(window) = &self.label else {
            return;
        };
        if let Err(error) = window.hide() {
            self.emit_notes(vec![format!(
                "the closing confirmation could not be passed to a screen reader: {error}"
            )]);
        }
    }

    pub(super) fn close_label(&mut self, window: HWND) {
        if self.label.as_ref().is_some_and(|label| label.is(window)) {
            self.hide_label();
        } else if self.counts_down_in(window) {
            self.cancel_delay();
        }
    }
}

const SHORTEST_WARNING_SECONDS: u32 = 5;
const LONGEST_WARNING_SECONDS: u32 = 300;

// Errors stay as long as Windows keeps notifications up, which people who read slowly lengthen.
fn warning_milliseconds() -> u32 {
    let mut seconds = 0u32;
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETMESSAGEDURATION,
            0,
            Some((&mut seconds as *mut u32).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    warning_for(read.ok().map(|()| seconds))
}

// Settings offers 5 seconds to 5 minutes; anything else, or no answer, is held to that range.
fn warning_for(seconds: Option<u32>) -> u32 {
    seconds
        .unwrap_or(SHORTEST_WARNING_SECONDS)
        .clamp(SHORTEST_WARNING_SECONDS, LONGEST_WARNING_SECONDS)
        .saturating_mul(1000)
}

// Errors not shown yet are joined, never dropped; each comes from a job asked for before the selection opened.
fn deferred(waiting: Option<Label>, label: Label) -> Label {
    match waiting {
        Some(waiting) if waiting.warning && !label.warning => waiting,
        Some(waiting) if waiting.warning => {
            let mut lines = waiting.lines;
            for line in &label.lines {
                if !lines.contains(line) {
                    lines.push(line.clone());
                }
            }
            Label { lines, ..label }
        }
        _ => label,
    }
}

#[cfg(test)]
mod tests {
    use bediz_core::geometry::Rect;

    use super::{deferred, warning_for};
    use crate::event::Label;

    #[test]
    fn an_error_stays_as_long_as_windows_keeps_notifications() {
        assert_eq!(warning_for(Some(5)), 5_000);
        assert_eq!(warning_for(Some(7)), 7_000);
        assert_eq!(warning_for(Some(300)), 300_000);
    }

    #[test]
    fn a_duration_outside_what_settings_offers_is_held_to_its_range() {
        assert_eq!(warning_for(None), 5_000);
        assert_eq!(warning_for(Some(0)), 5_000);
        assert_eq!(warning_for(Some(2)), 5_000);
        assert_eq!(warning_for(Some(u32::MAX)), 300_000);
    }

    fn label(lines: &[&str], warning: bool, left: i32) -> Label {
        Label {
            lines: lines.iter().map(|line| (*line).to_owned()).collect(),
            near: Rect {
                left,
                top: 0,
                right: left + 10,
                bottom: 10,
            },
            warning,
            notification: !warning,
            at_once: false,
            language: "en".to_owned(),
            right_to_left: false,
        }
    }

    #[test]
    fn a_success_never_takes_the_place_of_an_error_not_shown_yet() {
        let error = label(&["Not saved: the disk is full"], true, 0);
        let success = label(&["Copied"], false, 50);
        assert_eq!(deferred(Some(error.clone()), success), error);
    }

    #[test]
    fn an_error_takes_the_place_of_a_success_not_shown_yet() {
        let success = label(&["Copied"], false, 0);
        let error = label(&["Not saved: the disk is full"], true, 50);
        assert_eq!(deferred(Some(success.clone()), error.clone()), error);
        assert_eq!(deferred(None, success.clone()), success);
        let later = label(&["Saved"], false, 50);
        assert_eq!(deferred(Some(success), later.clone()), later);
    }

    #[test]
    fn errors_not_shown_yet_are_joined_once_each_near_the_latest() {
        let first = label(&["Copied", "Not saved: the disk is full"], true, 0);
        let second = label(&["Not copied: something unexpected happened"], true, 50);
        let again = label(&["Copied", "Not saved: the disk is full"], true, 90);
        let joined = deferred(Some(deferred(Some(first), second)), again);
        assert_eq!(
            joined.lines,
            [
                "Copied",
                "Not saved: the disk is full",
                "Not copied: something unexpected happened"
            ]
        );
        assert_eq!(joined.near.left, 90);
        assert!(joined.warning);
        assert!(!joined.notification);
    }

    #[test]
    fn every_error_not_shown_yet_is_kept_in_order() {
        let mut waiting = None;
        for number in 0..10 {
            let line = format!("Not saved: error {number}");
            waiting = Some(deferred(waiting, label(&[&line], true, 0)));
            let success = label(&["Copied"], false, 0);
            waiting = Some(deferred(waiting, success));
        }
        let lines = waiting.map(|label| label.lines).unwrap_or_default();
        let expected: Vec<String> = (0..10)
            .map(|number| format!("Not saved: error {number}"))
            .collect();
        assert_eq!(lines, expected);
    }
}
