//! The user's settings with their defaults, read so an unreadable value gets its default without
//! losing the others, and merged so a window's changes keep those made elsewhere meanwhile.

use std::path::PathBuf;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;

use crate::capture::Allocation;
use crate::delivery::Delivery;
use crate::file_name::Pattern;
use crate::geometry::Rect;
use crate::hotkey::Hotkey;
use crate::ocr::Layout;
use crate::recording::{FrameRate, LongestSide, RecordingOptions, TimeLimit};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub start_with_windows: bool,
    pub language: Option<String>,
    pub theme: Theme,
    pub accent: Accent,
    pub hotkey: Hotkey,
    pub gif_hotkey: Option<Hotkey>,
    pub ask_about_hotkey: bool,
    pub print_screen_yields: bool,
    pub detect_windows: bool,
    pub window_transparency: bool,
    pub window_shadow: bool,
    pub confirmations: Confirmations,
    pub enter: Enter,
    pub save_folder: Option<PathBuf>,
    pub file_name: Pattern,
    pub keep_out_of_history: bool,
    pub text_join_lines: bool,
    pub text_keep_indentation: bool,
    #[serde(deserialize_with = "language_tag")]
    pub text_language: Option<String>,
    pub pins_in_captures: bool,
    pub gif_frame_rate: FrameRate,
    pub gif_longest_side: LongestSide,
    pub gif_time_limit: TimeLimit,
    pub gif_cursor: bool,
    pub gif_countdown: bool,
    pub gif_copy: bool,
    pub gif_window: bool,
    pub release_gpu_while_idle: bool,
    pub check_for_updates: bool,
    pub last_region: Option<Rect>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Accent {
    #[default]
    Blue,
    Teal,
    Purple,
    Pink,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Confirmations {
    #[default]
    Off,
    Label,
    Notification,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Enter {
    #[default]
    CopyAndSave,
    Copy,
    Save,
}

const SWITCHED_CONFIRMATIONS: &str = "successLabels";

#[derive(Debug, Error)]
#[error("the settings are not valid: {0}")]
pub struct InvalidSettings(String);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    pub settings: Settings,
    pub rejected: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            start_with_windows: true,
            language: None,
            theme: Theme::System,
            accent: Accent::Blue,
            hotkey: Hotkey::PRINT_SCREEN,
            gif_hotkey: None,
            ask_about_hotkey: true,
            print_screen_yields: false,
            detect_windows: false,
            window_transparency: true,
            window_shadow: false,
            confirmations: Confirmations::Off,
            enter: Enter::CopyAndSave,
            save_folder: None,
            file_name: Pattern::default(),
            keep_out_of_history: false,
            text_join_lines: false,
            text_keep_indentation: false,
            text_language: None,
            pins_in_captures: false,
            gif_frame_rate: FrameRate::default(),
            gif_longest_side: LongestSide::default(),
            gif_time_limit: TimeLimit::default(),
            gif_cursor: true,
            gif_countdown: false,
            gif_copy: true,
            gif_window: true,
            release_gpu_while_idle: false,
            check_for_updates: false,
            last_region: None,
        }
    }
}

impl Settings {
    // One value an older or newer version cannot read must not cost every other setting.
    pub fn parse(json: &str) -> Result<Parsed, InvalidSettings> {
        let invalid = |error: serde_json::Error| InvalidSettings(error.to_string());
        let Value::Object(mut fields) = serde_json::from_str(json).map_err(invalid)? else {
            return Err(InvalidSettings("the file holds no object".to_owned()));
        };
        // Earlier versions kept confirmations as a switch, on meaning the label.
        if let Some(Value::Bool(on)) = fields.remove(SWITCHED_CONFIRMATIONS) {
            let chosen = if on { "label" } else { "off" };
            fields
                .entry("confirmations")
                .or_insert_with(|| Value::from(chosen));
        }
        let mut rejected = Vec::new();
        fields.retain(|name, value| {
            let alone = Map::from_iter([(name.clone(), value.clone())]);
            let readable = serde_json::from_value::<Self>(Value::Object(alone)).is_ok();
            if !readable {
                rejected.push(name.clone());
            }
            readable
        });
        let settings = serde_json::from_value(Value::Object(fields)).map_err(invalid)?;
        Ok(Parsed { settings, rejected })
    }

    pub fn to_json(&self) -> Result<String, InvalidSettings> {
        serde_json::to_string_pretty(self).map_err(|error| InvalidSettings(error.to_string()))
    }

    // A file edited by hand can give both actions one key, which Windows registers only once.
    pub fn distinct_gif_hotkey(&self) -> Option<Hotkey> {
        self.gif_hotkey.filter(|gif| *gif != self.hotkey)
    }

    pub const fn recording_options(&self) -> RecordingOptions {
        RecordingOptions {
            frame_rate: self.gif_frame_rate,
            longest_side: self.gif_longest_side,
            time_limit: self.gif_time_limit,
            cursor: self.gif_cursor,
            countdown: self.gif_countdown,
            copy: self.gif_copy,
        }
    }

    pub const fn text_layout(&self) -> Layout {
        Layout {
            join_lines: self.text_join_lines,
            keep_indentation: self.text_keep_indentation,
        }
    }

    pub const fn allocation(&self) -> Allocation {
        if self.release_gpu_while_idle {
            Allocation::OnHotkey
        } else {
            Allocation::Ahead
        }
    }

    // Only what the window changed is taken, so a change made elsewhere meanwhile is kept.
    pub fn with_changes(&self, shown: &Self, wanted: &Self) -> Self {
        fn pick<T: Clone + PartialEq>(current: &T, shown: &T, wanted: &T) -> T {
            if wanted == shown {
                current.clone()
            } else {
                wanted.clone()
            }
        }
        Self {
            start_with_windows: pick(
                &self.start_with_windows,
                &shown.start_with_windows,
                &wanted.start_with_windows,
            ),
            language: pick(&self.language, &shown.language, &wanted.language),
            theme: pick(&self.theme, &shown.theme, &wanted.theme),
            accent: pick(&self.accent, &shown.accent, &wanted.accent),
            hotkey: pick(&self.hotkey, &shown.hotkey, &wanted.hotkey),
            gif_hotkey: pick(&self.gif_hotkey, &shown.gif_hotkey, &wanted.gif_hotkey),
            ask_about_hotkey: pick(
                &self.ask_about_hotkey,
                &shown.ask_about_hotkey,
                &wanted.ask_about_hotkey,
            ),
            print_screen_yields: self.print_screen_yields,
            detect_windows: pick(
                &self.detect_windows,
                &shown.detect_windows,
                &wanted.detect_windows,
            ),
            window_transparency: pick(
                &self.window_transparency,
                &shown.window_transparency,
                &wanted.window_transparency,
            ),
            window_shadow: pick(
                &self.window_shadow,
                &shown.window_shadow,
                &wanted.window_shadow,
            ),
            confirmations: pick(
                &self.confirmations,
                &shown.confirmations,
                &wanted.confirmations,
            ),
            enter: pick(&self.enter, &shown.enter, &wanted.enter),
            save_folder: pick(&self.save_folder, &shown.save_folder, &wanted.save_folder),
            file_name: pick(&self.file_name, &shown.file_name, &wanted.file_name),
            keep_out_of_history: pick(
                &self.keep_out_of_history,
                &shown.keep_out_of_history,
                &wanted.keep_out_of_history,
            ),
            text_join_lines: pick(
                &self.text_join_lines,
                &shown.text_join_lines,
                &wanted.text_join_lines,
            ),
            text_keep_indentation: pick(
                &self.text_keep_indentation,
                &shown.text_keep_indentation,
                &wanted.text_keep_indentation,
            ),
            text_language: pick(
                &self.text_language,
                &shown.text_language,
                &wanted.text_language,
            ),
            pins_in_captures: pick(
                &self.pins_in_captures,
                &shown.pins_in_captures,
                &wanted.pins_in_captures,
            ),
            gif_frame_rate: pick(
                &self.gif_frame_rate,
                &shown.gif_frame_rate,
                &wanted.gif_frame_rate,
            ),
            gif_longest_side: pick(
                &self.gif_longest_side,
                &shown.gif_longest_side,
                &wanted.gif_longest_side,
            ),
            gif_time_limit: pick(
                &self.gif_time_limit,
                &shown.gif_time_limit,
                &wanted.gif_time_limit,
            ),
            gif_cursor: pick(&self.gif_cursor, &shown.gif_cursor, &wanted.gif_cursor),
            gif_countdown: pick(
                &self.gif_countdown,
                &shown.gif_countdown,
                &wanted.gif_countdown,
            ),
            gif_copy: pick(&self.gif_copy, &shown.gif_copy, &wanted.gif_copy),
            gif_window: pick(&self.gif_window, &shown.gif_window, &wanted.gif_window),
            release_gpu_while_idle: pick(
                &self.release_gpu_while_idle,
                &shown.release_gpu_while_idle,
                &wanted.release_gpu_while_idle,
            ),
            check_for_updates: pick(
                &self.check_for_updates,
                &shown.check_for_updates,
                &wanted.check_for_updates,
            ),
            last_region: self.last_region,
        }
    }
}

impl Enter {
    pub const fn delivery(self) -> Delivery {
        match self {
            Self::CopyAndSave => Delivery::COPY_AND_SAVE,
            Self::Copy => Delivery::COPY,
            Self::Save => Delivery::SAVE,
        }
    }
}

fn language_tag<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    Ok(Option::<String>::deserialize(deserializer)?.filter(|tag| !tag.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hotkey::Key;

    fn parse(json: &str) -> Settings {
        let parsed = Settings::parse(json).unwrap();
        assert_eq!(parsed.rejected, Vec::<String>::new(), "{json}");
        parsed.settings
    }

    #[test]
    fn the_defaults_start_with_windows_on_print_screen() {
        let settings = parse("{}");
        assert_eq!(settings, Settings::default());
        assert!(settings.start_with_windows);
        assert_eq!(settings.language, None);
        assert_eq!(settings.theme, Theme::System);
        assert_eq!(settings.accent, Accent::Blue);
        assert_eq!(settings.last_region, None);
        assert_eq!(settings.hotkey, Hotkey::PRINT_SCREEN);
        assert_eq!(settings.gif_hotkey, None);
        assert!(settings.ask_about_hotkey);
        assert!(!settings.print_screen_yields);
        assert!(!settings.detect_windows);
        assert!(settings.window_transparency);
        assert!(!settings.window_shadow);
        assert_eq!(settings.confirmations, Confirmations::Off);
        assert_eq!(settings.enter.delivery(), Delivery::COPY_AND_SAVE);
        assert_eq!(settings.save_folder, None);
        assert_eq!(settings.file_name, Pattern::default());
        assert!(!settings.keep_out_of_history);
        assert_eq!(settings.text_layout(), Layout::default());
        assert_eq!(settings.text_language, None);
        assert!(!settings.pins_in_captures);
        assert_eq!(settings.recording_options(), RecordingOptions::default());
        assert!(settings.gif_window);
        assert_eq!(settings.allocation(), Allocation::Ahead);
        assert!(!settings.check_for_updates);
    }

    #[test]
    fn missing_fields_keep_their_defaults() {
        let settings = parse(r#"{ "confirmations": "notification" }"#);
        assert_eq!(
            settings,
            Settings {
                confirmations: Confirmations::Notification,
                ..Settings::default()
            }
        );
    }

    #[test]
    fn confirmations_switched_on_in_an_earlier_version_stay_a_label() {
        assert_eq!(
            parse(r#"{ "successLabels": true }"#).confirmations,
            Confirmations::Label
        );
        assert_eq!(
            parse(r#"{ "successLabels": false }"#).confirmations,
            Confirmations::Off
        );
        let both = r#"{ "successLabels": true, "confirmations": "notification" }"#;
        assert_eq!(parse(both).confirmations, Confirmations::Notification);
        let unreadable = Settings::parse(r#"{ "successLabels": "yes" }"#).unwrap();
        assert_eq!(unreadable.rejected, Vec::<String>::new());
        assert_eq!(unreadable.settings, Settings::default());
        let written = parse(r#"{ "successLabels": true }"#).to_json().unwrap();
        assert!(written.contains(r#""confirmations": "label""#), "{written}");
        assert!(!written.contains("successLabels"), "{written}");
    }

    #[test]
    fn fields_from_a_newer_version_are_ignored() {
        let settings = parse(r#"{ "detectWindows": true, "later": [1, 2] }"#);
        assert!(settings.detect_windows);
    }

    #[test]
    fn a_value_that_cannot_be_read_gets_its_default_and_keeps_the_others() {
        for (field, value) in [
            ("detectWindows", r#""yes""#),
            ("windowTransparency", "1"),
            ("windowShadow", r#""on""#),
            ("hotkey", r#""Q""#),
            ("gifHotkey", r#""Shift+G""#),
            ("fileName", r#""a/b""#),
            ("enter", r#""copyAndUpload""#),
            ("theme", r#""sepia""#),
            ("lastRegion", "[1, 2]"),
            ("gifFrameRate", "16"),
            ("gifLongestSide", "1000"),
            ("gifTimeLimit", "3600"),
            ("gifCountdown", "3"),
            ("confirmations", r#""toast""#),
        ] {
            let json = format!(r#"{{ "gifWindow": false, "{field}": {value}, "language": "tr" }}"#);
            let parsed = Settings::parse(&json).unwrap();
            assert_eq!(parsed.rejected, [field], "{json}");
            assert_eq!(
                parsed.settings,
                Settings {
                    gif_window: false,
                    language: Some("tr".to_owned()),
                    ..Settings::default()
                },
                "{json}"
            );
        }
    }

    #[test]
    fn every_value_that_cannot_be_read_is_named() {
        let parsed = Settings::parse(r#"{ "theme": 3, "accent": "teal", "enter": null }"#).unwrap();
        let mut rejected = parsed.rejected;
        rejected.sort();
        assert_eq!(rejected, ["enter", "theme"]);
        assert_eq!(parsed.settings.accent, Accent::Teal);
    }

    #[test]
    fn a_damaged_file_is_rejected() {
        assert!(Settings::parse(r#"{ "detectWindows": true"#).is_err());
        assert!(Settings::parse("").is_err());
        assert!(Settings::parse("null").is_err());
        assert!(Settings::parse("[]").is_err());
    }

    #[test]
    fn written_settings_read_back_the_same() {
        let settings = Settings {
            start_with_windows: false,
            language: Some("tr".to_owned()),
            theme: Theme::Dark,
            accent: Accent::Teal,
            hotkey: Hotkey {
                ctrl: true,
                alt: false,
                shift: true,
                key: Key::Letter('A'),
            },
            gif_hotkey: Some(Hotkey {
                ctrl: true,
                alt: true,
                shift: false,
                key: Key::Letter('G'),
            }),
            ask_about_hotkey: false,
            print_screen_yields: true,
            detect_windows: true,
            window_transparency: false,
            window_shadow: true,
            confirmations: Confirmations::Notification,
            enter: Enter::Copy,
            save_folder: Some(PathBuf::from(r"D:\Captures")),
            file_name: Pattern::parse("Shot {width}x{height}").unwrap(),
            keep_out_of_history: true,
            text_join_lines: true,
            text_keep_indentation: true,
            text_language: Some("ja-JP".to_owned()),
            pins_in_captures: true,
            gif_frame_rate: FrameRate::try_from(25).unwrap(),
            gif_longest_side: LongestSide::KEPT,
            gif_time_limit: TimeLimit::try_from(300).unwrap(),
            gif_cursor: false,
            gif_countdown: true,
            gif_copy: false,
            gif_window: false,
            release_gpu_while_idle: true,
            check_for_updates: true,
            last_region: Some(Rect::new(-1920, 0, 640, 480)),
        };
        let json = settings.to_json().unwrap();
        assert!(json.contains(r#""gifFrameRate": 25"#), "{json}");
        assert!(json.contains(r#""gifLongestSide": null"#), "{json}");
        assert!(json.contains(r#""gifTimeLimit": 300"#), "{json}");
        assert!(json.contains(r#""gifWindow": false"#), "{json}");
        assert!(json.contains(r#""theme": "dark""#), "{json}");
        assert!(json.contains(r#""left": -1920"#), "{json}");
        assert!(json.contains(r#""hotkey": "Ctrl+Shift+A""#), "{json}");
        assert!(json.contains(r#""gifHotkey": "Ctrl+Alt+G""#), "{json}");
        assert!(json.contains(r#""enter": "copy""#), "{json}");
        assert!(json.contains(r#""releaseGpuWhileIdle": true"#), "{json}");
        assert!(json.contains(r#""checkForUpdates": true"#), "{json}");
        assert!(json.contains(r#""textJoinLines": true"#), "{json}");
        assert!(json.contains(r#""textKeepIndentation": true"#), "{json}");
        assert!(json.contains(r#""textLanguage": "ja-JP""#), "{json}");
        assert!(json.contains(r#""pinsInCaptures": true"#), "{json}");
        assert!(json.contains(r#""windowTransparency": false"#), "{json}");
        assert!(json.contains(r#""windowShadow": true"#), "{json}");
        assert!(
            json.contains(r#""confirmations": "notification""#),
            "{json}"
        );
        assert_eq!(parse(&json), settings);
    }

    #[test]
    fn enter_does_what_was_chosen() {
        assert_eq!(Enter::Copy.delivery(), Delivery::COPY);
        assert_eq!(Enter::Save.delivery(), Delivery::SAVE);
        assert_eq!(parse(r#"{ "enter": "save" }"#).enter, Enter::Save);
    }

    #[test]
    fn the_settings_window_never_changes_a_fact_it_does_not_show() {
        let region = Rect::new(10, 20, 30, 40);
        let current = Settings {
            print_screen_yields: true,
            last_region: Some(region),
            ..Settings::default()
        };
        let wanted = Settings {
            detect_windows: true,
            ..Settings::default()
        };
        let kept = current.with_changes(&Settings::default(), &wanted);
        assert!(kept.print_screen_yields);
        assert_eq!(kept.last_region, Some(region));
        assert!(kept.detect_windows);
    }

    #[test]
    fn a_change_made_elsewhere_while_the_window_changed_another_one_is_kept() {
        let shown = Settings::default();
        let current = Settings {
            start_with_windows: false,
            ..shown.clone()
        };
        let wanted = Settings {
            confirmations: Confirmations::Label,
            ..shown.clone()
        };
        let kept = current.with_changes(&shown, &wanted);
        assert!(!kept.start_with_windows);
        assert_eq!(kept.confirmations, Confirmations::Label);
    }

    #[test]
    fn every_field_the_window_changed_is_taken() {
        let shown = Settings::default();
        let wanted = Settings {
            start_with_windows: false,
            language: Some("de".to_owned()),
            theme: Theme::Light,
            accent: Accent::Pink,
            hotkey: Hotkey {
                ctrl: true,
                alt: true,
                shift: false,
                key: Key::Letter('B'),
            },
            gif_hotkey: Some(Hotkey {
                ctrl: false,
                alt: false,
                shift: false,
                key: Key::Function(9),
            }),
            ask_about_hotkey: false,
            detect_windows: true,
            window_transparency: false,
            window_shadow: true,
            confirmations: Confirmations::Notification,
            enter: Enter::Save,
            save_folder: Some(PathBuf::from(r"E:\Shots")),
            file_name: Pattern::parse("Shot {date}").unwrap(),
            keep_out_of_history: true,
            text_join_lines: true,
            text_keep_indentation: true,
            text_language: Some("ar-SA".to_owned()),
            pins_in_captures: true,
            gif_frame_rate: FrameRate::try_from(10).unwrap(),
            gif_longest_side: LongestSide::try_from(Some(640)).unwrap(),
            gif_time_limit: TimeLimit::try_from(15).unwrap(),
            gif_cursor: false,
            gif_countdown: true,
            gif_copy: false,
            gif_window: false,
            release_gpu_while_idle: true,
            check_for_updates: true,
            ..shown.clone()
        };
        assert_eq!(Settings::default().with_changes(&shown, &wanted), wanted);
        assert_eq!(
            Settings::default().with_changes(&wanted, &wanted),
            Settings::default()
        );
    }

    #[test]
    fn a_gif_key_is_none_by_default_and_can_be_taken_away_again() {
        let set = parse(r#"{ "gifHotkey": "Ctrl+Shift+G" }"#);
        assert_eq!(set.gif_hotkey, Some("Ctrl+Shift+G".parse().unwrap()));
        assert_eq!(parse(r#"{ "gifHotkey": null }"#).gif_hotkey, None);
        assert!(
            set.to_json()
                .unwrap()
                .contains(r#""gifHotkey": "Ctrl+Shift+G""#)
        );
        assert!(
            Settings::default()
                .to_json()
                .unwrap()
                .contains(r#""gifHotkey": null"#)
        );
    }

    #[test]
    fn a_gif_key_that_is_also_the_region_key_is_not_used() {
        let both = parse(r#"{ "hotkey": "F9", "gifHotkey": "F9" }"#);
        assert_eq!(both.distinct_gif_hotkey(), None);
        let apart = parse(r#"{ "hotkey": "F9", "gifHotkey": "F10" }"#);
        assert_eq!(apart.distinct_gif_hotkey(), Some("F10".parse().unwrap()));
        assert_eq!(Settings::default().distinct_gif_hotkey(), None);
    }

    #[test]
    fn the_gif_settings_become_the_recording_options() {
        let settings = parse(
            r#"{ "gifFrameRate": 30, "gifLongestSide": 960, "gifTimeLimit": 30,
                 "gifCursor": false, "gifCountdown": true, "gifCopy": false }"#,
        );
        let options = settings.recording_options();
        assert_eq!(options.frame_rate.per_second(), 30);
        assert_eq!(options.longest_side.limit(), Some(960));
        assert_eq!(options.time_limit.duration().as_secs(), 30);
        assert!(!options.cursor);
        assert!(options.countdown);
        assert!(!options.copy);
        assert_eq!(
            parse(r#"{ "gifLongestSide": null }"#).gif_longest_side,
            LongestSide::KEPT
        );
    }

    #[test]
    fn the_text_settings_become_the_layout_of_copied_text() {
        let settings = parse(r#"{ "textJoinLines": true, "textKeepIndentation": false }"#);
        assert_eq!(
            settings.text_layout(),
            Layout {
                join_lines: true,
                keep_indentation: false,
            }
        );
        let parsed = Settings::parse(r#"{ "textKeepIndentation": "yes" }"#).unwrap();
        assert_eq!(parsed.rejected, ["textKeepIndentation"]);
        assert_eq!(parsed.settings.text_layout(), Layout::default());
    }

    #[test]
    fn the_reading_language_is_automatic_until_one_is_chosen() {
        assert_eq!(parse(r#"{ "textLanguage": null }"#).text_language, None);
        assert_eq!(parse(r#"{ "textLanguage": "" }"#).text_language, None);
        assert_eq!(
            parse(r#"{ "textLanguage": "tr-TR" }"#).text_language,
            Some("tr-TR".to_owned())
        );
        let parsed = Settings::parse(r#"{ "textLanguage": 7 }"#).unwrap();
        assert_eq!(parsed.rejected, ["textLanguage"]);
        assert_eq!(parsed.settings.text_language, None);
    }

    #[test]
    fn releasing_gpu_memory_allocates_on_the_hotkey() {
        let settings = Settings {
            release_gpu_while_idle: true,
            ..Settings::default()
        };
        assert_eq!(settings.allocation(), Allocation::OnHotkey);
    }
}
