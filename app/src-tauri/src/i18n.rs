//! Picks the user's language and gives every text in it from the translations built into the app.

use std::sync::{Mutex, PoisonError};

use bediz_core::notice::Notice;
use bediz_platform::{MarkupTexts, MenuTexts, PinTexts};
use fluent_bundle::{FluentArgs, FluentBundle, FluentResource};
use unic_langid::LanguageIdentifier;

const ENGLISH: (&str, &str) = ("en", include_str!("../../../locales/en/bediz.ftl"));
const LOCALES: [(&str, &str); 13] = [
    ENGLISH,
    ("ar", include_str!("../../../locales/ar/bediz.ftl")),
    ("de", include_str!("../../../locales/de/bediz.ftl")),
    ("es", include_str!("../../../locales/es/bediz.ftl")),
    ("fr", include_str!("../../../locales/fr/bediz.ftl")),
    ("hi", include_str!("../../../locales/hi/bediz.ftl")),
    ("it", include_str!("../../../locales/it/bediz.ftl")),
    ("ja", include_str!("../../../locales/ja/bediz.ftl")),
    ("ko", include_str!("../../../locales/ko/bediz.ftl")),
    ("pt", include_str!("../../../locales/pt/bediz.ftl")),
    ("ru", include_str!("../../../locales/ru/bediz.ftl")),
    ("tr", include_str!("../../../locales/tr/bediz.ftl")),
    ("zh", include_str!("../../../locales/zh/bediz.ftl")),
];
const RIGHT_TO_LEFT: [&str; 1] = ["ar"];
const FIRST_STRONG_ISOLATE: char = '\u{2068}';
const POP_DIRECTIONAL_ISOLATE: char = '\u{2069}';

pub struct Language(Mutex<&'static str>);

impl Language {
    pub fn new(language: &'static str) -> Self {
        Self(Mutex::new(language))
    }

    pub fn get(&self) -> &'static str {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set(&self, language: &'static str) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = language;
    }
}

pub struct Texts {
    language: &'static str,
    bundle: FluentBundle<FluentResource>,
}

impl Texts {
    pub fn for_choice(choice: Option<&str>, system: &[String]) -> Self {
        match choice {
            Some(code) => Self::for_languages(&[code.to_owned()]),
            None => Self::for_languages(system),
        }
    }

    pub fn menu_texts(&self) -> MenuTexts {
        MenuTexts {
            copy_and_save: self.get("overlay-menu-copy-and-save"),
            copy: self.get("overlay-menu-copy"),
            save: self.get("overlay-menu-save"),
            save_as: self.get("overlay-menu-save-as"),
            copy_colour: self.get("overlay-menu-copy-colour"),
            read_text: self.get("overlay-menu-read-text"),
            text_copied: self.get("overlay-text-copied"),
            join_lines: self.get("overlay-menu-join-lines"),
            keep_indentation: self.get("overlay-menu-keep-indentation"),
            transparent_background: self.get("overlay-menu-transparent-background"),
            window_shadow: self.get("overlay-menu-window-shadow"),
            whole_monitor: self.get("overlay-menu-whole-monitor"),
            last_region: self.get("overlay-menu-last-region"),
            cancel: self.get("overlay-menu-cancel"),
            record: self.get("overlay-menu-record"),
            recording: self.get("recording-title"),
            start_recording: self.get("recording-start"),
            pause_recording: self.get("recording-pause"),
            resume_recording: self.get("recording-resume"),
            finish_recording: self.get("recording-finish"),
            restart_recording: self.get("recording-restart"),
            cancel_recording: self.get("recording-cancel"),
            discard_recording: self.get("recording-discard"),
            lock_area: self.get("recording-lock"),
            unlock_area: self.get("recording-unlock"),
            scroll_capture: self.get("scrolling-title"),
            scroll_back: self.get("scrolling-back"),
            selection_size: self.sized("overlay-selection-size"),
            images: self.get("open-images"),
            pin: self.get("overlay-menu-pin"),
            pins: self.pin_texts(),
            markup: self.markup_texts(),
            right_to_left: self.right_to_left(),
        }
    }

    fn pin_texts(&self) -> PinTexts {
        PinTexts {
            title: self.sized("pin-title"),
            zoom: self.get("pin-zoom"),
            zoom_in: self.get("pin-zoom-in"),
            zoom_out: self.get("pin-zoom-out"),
            actual_size: self.get("pin-actual-size"),
            fit_monitor: self.get("pin-fit-monitor"),
            more: self.get("pin-more"),
            opacity: self.get("pin-opacity"),
            percent: self.template("pin-percent", &[("percent", PinTexts::PERCENT)]),
            close: self.get("pin-close"),
            hide_all: self.get("pin-hide-all"),
            close_all: self.get("pin-close-all"),
        }
    }

    fn sized(&self, id: &str) -> String {
        self.template(
            id,
            &[("width", MenuTexts::WIDTH), ("height", MenuTexts::HEIGHT)],
        )
    }

    // The platform fills the placeholders in later, so Fluent's isolation marks are taken out.
    fn template(&self, id: &str, placeholders: &[(&'static str, &'static str)]) -> String {
        let mut args = FluentArgs::new();
        for (name, placeholder) in placeholders {
            args.set(*name, *placeholder);
        }
        self.format(id, Some(&args))
            .replace([FIRST_STRONG_ISOLATE, POP_DIRECTIONAL_ISOLATE], "")
    }

    fn markup_texts(&self) -> MarkupTexts {
        MarkupTexts {
            title: self.get("markup-title"),
            pen: self.get("markup-pen"),
            highlighter: self.get("markup-highlighter"),
            line: self.get("markup-line"),
            arrow: self.get("markup-arrow"),
            rectangle: self.get("markup-rectangle"),
            ellipse: self.get("markup-ellipse"),
            text: self.get("markup-text"),
            step: self.get("markup-step"),
            redact: self.get("markup-redact"),
            blur: self.get("markup-blur"),
            pixelate: self.get("markup-pixelate"),
            no_tool: self.get("markup-no-tool"),
            colour: self.get("markup-colour"),
            undo: self.get("markup-undo"),
            redo: self.get("markup-redo"),
            red: self.get("markup-colour-red"),
            orange: self.get("markup-colour-orange"),
            yellow: self.get("markup-colour-yellow"),
            green: self.get("markup-colour-green"),
            blue: self.get("markup-colour-blue"),
            purple: self.get("markup-colour-purple"),
            black: self.get("markup-colour-black"),
            white: self.get("markup-colour-white"),
        }
    }

    pub fn for_languages(preferred: &[String]) -> Self {
        let (code, source) = preferred
            .iter()
            .find_map(|tag| {
                let primary = tag.split('-').next()?;
                LOCALES
                    .iter()
                    .find(|(code, _)| code.eq_ignore_ascii_case(primary))
            })
            .copied()
            .unwrap_or(ENGLISH);
        let language: LanguageIdentifier = code.parse().unwrap_or_default();
        let mut bundle = FluentBundle::new(vec![language]);
        let resource =
            FluentResource::try_new(source.to_owned()).unwrap_or_else(|(resource, _)| resource);
        let _ = bundle.add_resource(resource);
        Self {
            language: code,
            bundle,
        }
    }

    pub const fn language(&self) -> &'static str {
        self.language
    }

    pub fn right_to_left(&self) -> bool {
        RIGHT_TO_LEFT.contains(&self.language)
    }

    pub fn get(&self, id: &str) -> String {
        self.format(id, None)
    }

    // Win32 menus and task dialogs draw Fluent's isolation marks as boxes; the label's DirectWrite needs them.
    pub fn get_with(&self, id: &str, name: &'static str, value: &str) -> String {
        let mut args = FluentArgs::new();
        args.set(name, value.to_owned());
        self.format(id, Some(&args))
            .replace([FIRST_STRONG_ISOLATE, POP_DIRECTIONAL_ISOLATE], "")
    }

    pub fn notice(&self, notice: &Notice) -> String {
        let mut args = FluentArgs::new();
        if let Some((name, value)) = notice.argument() {
            args.set(name, value);
        }
        self.format(notice.locale_id(), Some(&args))
    }

    fn format(&self, id: &str, args: Option<&FluentArgs>) -> String {
        let Some(pattern) = self
            .bundle
            .get_message(id)
            .and_then(|message| message.value())
        else {
            return id.to_owned();
        };
        let mut errors = Vec::new();
        self.bundle
            .format_pattern(pattern, args, &mut errors)
            .into_owned()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use bediz_core::delivery::{CopyError, DeliveryError, SaveError};
    use bediz_core::picture::OpenError;
    use bediz_core::recording::{RecordingStop, TimeLimit};
    use bediz_core::scroll::ScrollStop;

    use super::*;

    const SETTINGS_PAGE: &str = include_str!("../../index.html");
    const PAGES: [&str; 2] = [SETTINGS_PAGE, include_str!("../../gif.html")];
    const SCRIPTS: [&str; 9] = [
        include_str!("../../src/settings.ts"),
        include_str!("../../src/search.ts"),
        include_str!("../../src/shortcuts.ts"),
        include_str!("../../src/folder.ts"),
        include_str!("../../src/file-name.ts"),
        include_str!("../../src/updates.ts"),
        include_str!("../../src/about.ts"),
        include_str!("../../src/recording-options.ts"),
        include_str!("../../src/gif.ts"),
    ];

    const USED: [&str; 113] = [
        "settings-title",
        "gif-title",
        "tray-record",
        "tray-record-gif",
        "tray-open-image",
        "tray-open-image-clipboard",
        "tray-open-image-file",
        "open-images",
        "tray-settings",
        "tray-check-updates",
        "tray-update-to",
        "tray-tooltip",
        "tray-tooltip-hotkey-taken",
        "tray-tooltip-snipping-tool",
        "tray-take-screenshot",
        "tray-delayed-screenshot",
        "tray-delay-three",
        "tray-delay-five",
        "tray-delay-ten",
        "tray-cancel-delay",
        "tray-hotkey-taken",
        "tray-hotkey-snipping-tool",
        "tray-retry",
        "tray-take-print-screen",
        "tray-help",
        "tray-open-logs",
        "tray-about",
        "tray-quit",
        "overlay-menu-copy-and-save",
        "overlay-menu-copy",
        "overlay-menu-save",
        "overlay-menu-save-as",
        "overlay-menu-copy-colour",
        "overlay-menu-read-text",
        "overlay-text-copied",
        "overlay-menu-join-lines",
        "overlay-menu-keep-indentation",
        "overlay-menu-transparent-background",
        "overlay-menu-window-shadow",
        "overlay-menu-whole-monitor",
        "overlay-menu-last-region",
        "overlay-menu-cancel",
        "overlay-menu-record",
        "overlay-selection-size",
        "recording-title",
        "recording-start",
        "recording-pause",
        "recording-resume",
        "recording-finish",
        "recording-restart",
        "recording-cancel",
        "recording-discard",
        "recording-lock",
        "recording-unlock",
        "scrolling-title",
        "scrolling-back",
        "markup-title",
        "markup-pen",
        "markup-highlighter",
        "markup-line",
        "markup-arrow",
        "markup-rectangle",
        "markup-ellipse",
        "markup-text",
        "markup-step",
        "markup-redact",
        "markup-blur",
        "markup-pixelate",
        "markup-no-tool",
        "markup-colour",
        "markup-undo",
        "markup-redo",
        "markup-colour-red",
        "markup-colour-orange",
        "markup-colour-yellow",
        "markup-colour-green",
        "markup-colour-blue",
        "markup-colour-purple",
        "markup-colour-black",
        "markup-colour-white",
        "question-title",
        "question-snipping-tool",
        "question-snipping-tool-detail",
        "question-snipping-tool-accept",
        "question-taken",
        "question-taken-detail",
        "question-taken-accept",
        "question-not-now",
        "question-never-again",
        "quit-unsaved",
        "quit-unsaved-detail",
        "quit-waiting",
        "quit-when-saved",
        "quit-discard",
        "quit-stay",
        "tray-pins",
        "tray-pins-hide",
        "tray-pins-show",
        "tray-pins-restore",
        "tray-pins-close-all",
        "overlay-menu-pin",
        "pin-title",
        "pin-zoom",
        "pin-zoom-in",
        "pin-zoom-out",
        "pin-actual-size",
        "pin-fit-monitor",
        "pin-more",
        "pin-opacity",
        "pin-percent",
        "pin-close",
        "pin-hide-all",
        "pin-close-all",
    ];

    fn messages(source: &str) -> BTreeMap<String, BTreeSet<String>> {
        let mut messages: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut message: Option<String> = None;
        let mut key: Option<String> = None;
        for line in source.lines() {
            let trimmed = line.trim_start();
            if trimmed.is_empty() {
                continue;
            }
            let value = if trimmed.len() == line.len() {
                let (id, value) = line.split_once('=').unwrap_or((line, ""));
                let id = id.trim();
                message = (!id.starts_with(['#', '-'])).then(|| id.to_owned());
                key = message.clone();
                value
            } else if let (Some(id), Some(attribute)) = (&message, trimmed.strip_prefix('.')) {
                let (name, value) = attribute.split_once('=').unwrap_or((attribute, ""));
                key = Some(format!("{id}.{}", name.trim()));
                value
            } else {
                trimmed
            };
            if let Some(key) = &key {
                messages
                    .entry(key.clone())
                    .or_default()
                    .extend(variables(value));
            }
        }
        messages
    }

    fn variables(text: &str) -> impl Iterator<Item = String> + '_ {
        text.split('$').skip(1).filter_map(|rest| {
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            name.starts_with(|c: char| c.is_ascii_alphabetic())
                .then_some(name)
        })
    }

    fn format_errors(texts: &Texts, key: &str, variables: &BTreeSet<String>) -> Vec<String> {
        let (id, attribute) = match key.split_once('.') {
            Some((id, attribute)) => (id, Some(attribute)),
            None => (key, None),
        };
        let Some(message) = texts.bundle.get_message(id) else {
            return vec![format!("{key} is missing")];
        };
        let pattern = match attribute {
            Some(name) => message.get_attribute(name).map(|found| found.value()),
            None => message.value(),
        };
        let Some(pattern) = pattern else {
            return vec![format!("{key} has no value")];
        };
        let mut args = FluentArgs::new();
        for variable in variables {
            args.set(variable.clone(), 1);
        }
        let mut errors = Vec::new();
        texts
            .bundle
            .format_pattern(pattern, Some(&args), &mut errors);
        errors
            .iter()
            .map(|error| format!("{key}: {error}"))
            .collect()
    }

    #[test]
    fn the_scanner_finds_messages_attributes_and_variables() {
        let source = "\
# A comment = not a message
-brand = Bediz
copied = Copied { $width } × { $height }
saved =
    Saved to { $folder }

    as { $name }
count = { $count ->
        [one] One file
       *[other] { $count } files
    }
button = Save
    .title = Save to { $folder }
price = Costs $5
";
        let found = messages(source);
        let expected: BTreeMap<String, BTreeSet<String>> = [
            ("copied", vec!["width", "height"]),
            ("saved", vec!["folder", "name"]),
            ("count", vec!["count"]),
            ("button", vec![]),
            ("button.title", vec!["folder"]),
            ("price", vec![]),
        ]
        .into_iter()
        .map(|(key, names)| {
            (
                key.to_owned(),
                names.into_iter().map(str::to_owned).collect(),
            )
        })
        .collect();
        assert_eq!(found, expected);
    }

    #[test]
    fn the_selection_size_names_its_width_and_height_in_every_locale() {
        for (code, _) in LOCALES {
            let said = Texts::for_languages(&[code.to_owned()])
                .menu_texts()
                .selection_size_of(714, 105);
            let width = said.find("714");
            let height = said.find("105");
            assert!(width.is_some() && height.is_some(), "{code}: {said}");
            assert!(!said.contains(['{', '}']), "{code}: {said}");
            assert!(said.chars().any(char::is_alphabetic), "{code}: {said}");
        }
    }

    #[test]
    fn a_pins_title_and_opacities_take_their_numbers_in_every_locale() {
        for (code, _) in LOCALES {
            let pins = Texts::for_languages(&[code.to_owned()]).menu_texts().pins;
            let title = pins.title_of(640, 480);
            assert!(
                title.contains("640") && title.contains("480"),
                "{code}: {title}"
            );
            let percent = pins.percent_of(70);
            assert!(percent.contains("70"), "{code}: {percent}");
            for said in [title, percent] {
                assert!(!said.contains(['{', '}']), "{code}: {said}");
                assert!(!said.contains([FIRST_STRONG_ISOLATE, POP_DIRECTIONAL_ISOLATE]));
            }
        }
    }

    #[test]
    fn every_delay_in_the_tray_names_its_own_seconds_in_every_locale() {
        for (code, _) in LOCALES {
            let texts = Texts::for_languages(&[code.to_owned()]);
            for (id, seconds) in crate::tray::DELAYS {
                let said = texts.get(id);
                let numbers: Vec<&str> = said
                    .split(|letter: char| !letter.is_ascii_digit())
                    .filter(|number| !number.is_empty())
                    .collect();
                assert_eq!(numbers, [seconds.to_string()], "{code} {id}: {said}");
            }
        }
    }

    #[test]
    fn every_locale_parses() {
        for (code, source) in LOCALES {
            let resource = FluentResource::try_new(source.to_owned());
            assert!(resource.is_ok(), "{code} has syntax errors");
        }
    }

    #[test]
    fn every_locale_has_the_english_messages_with_the_same_variables() {
        let english = messages(ENGLISH.1);
        for (code, source) in LOCALES {
            assert_eq!(messages(source), english, "{code} differs from en");
        }
    }

    #[test]
    fn every_message_formats_without_errors() {
        let english = messages(ENGLISH.1);
        for (code, _) in LOCALES {
            let texts = Texts::for_languages(&[code.to_owned()]);
            let errors: Vec<String> = english
                .iter()
                .flat_map(|(key, variables)| format_errors(&texts, key, variables))
                .collect();
            assert!(errors.is_empty(), "{code}: {errors:?}");
        }
    }

    #[test]
    fn the_app_uses_only_english_messages() {
        let english = messages(ENGLISH.1);
        for id in USED {
            assert!(english.contains_key(id), "en is missing {id}");
        }
    }

    fn quoted_after<'a>(source: &'a str, marker: &'a str) -> impl Iterator<Item = &'a str> {
        source
            .split(marker)
            .skip(1)
            .filter_map(|rest| rest.split('"').next())
    }

    #[test]
    fn the_pages_use_only_english_messages() {
        let english = messages(ENGLISH.1);
        let pages: Vec<&str> = PAGES
            .iter()
            .flat_map(|page| quoted_after(page, "data-l10n-id=\""))
            .collect();
        let scripts: Vec<&str> = SCRIPTS
            .iter()
            .flat_map(|script| quoted_after(script, "text(\""))
            .collect();
        assert!(
            pages.len() > 5 && scripts.len() >= 3,
            "{pages:?} {scripts:?}"
        );
        for id in pages.into_iter().chain(scripts) {
            assert!(english.contains_key(id), "en is missing {id}");
        }
    }

    #[test]
    fn every_searchable_setting_has_english_keywords() {
        let english = messages(ENGLISH.1);
        let searchable: Vec<&str> = quoted_after(SETTINGS_PAGE, "data-search=\"").collect();
        assert!(!searchable.is_empty());
        for id in searchable {
            assert!(english.contains_key(id), "en is missing {id}");
            let keywords = format!("{id}.keywords");
            assert!(english.contains_key(&keywords), "en is missing {keywords}");
        }
    }

    fn every_notice() -> Vec<Notice> {
        let reason = || "reason".to_owned();
        let copy_errors = [
            CopyError::Busy,
            CopyError::Other(reason()),
            CopyError::Unexpected(reason()),
        ];
        let save_errors = [
            SaveError::DiskFull,
            SaveError::AccessDenied,
            SaveError::FolderMissing,
            SaveError::InUse,
            SaveError::NoFreeName,
            SaveError::Busy,
            SaveError::Other(reason()),
            SaveError::Unexpected(reason()),
        ];
        let delivery_errors = [
            DeliveryError::Busy,
            DeliveryError::Other(reason()),
            DeliveryError::Unexpected(reason()),
        ];
        let open_errors = [
            OpenError::NoImage,
            OpenError::ClipboardBusy,
            OpenError::TooLarge {
                width: 1,
                height: 1,
            },
            OpenError::Unreadable(reason()),
            OpenError::Other(reason()),
            OpenError::Unexpected(reason()),
        ];
        [
            Notice::Copied,
            Notice::Saved,
            Notice::CopiedAndSaved,
            Notice::ColourCopied("#FFA010".to_owned()),
            Notice::CaptureFailed(reason()),
            Notice::GifSaved,
            Notice::GifCopiedAndSaved,
            Notice::GifNotDeleted(reason()),
            Notice::RecordingStopped(RecordingStop::TimeLimit(TimeLimit::default().duration())),
            Notice::RecordingStopped(RecordingStop::Memory),
            Notice::RecordingStopped(RecordingStop::Display),
            Notice::ScrollingStopped(ScrollStop::Longest),
            Notice::ScrollingStopped(ScrollStop::Memory),
            Notice::ScrollingStopped(ScrollStop::Display),
            Notice::TextCopied,
            Notice::CodeCopied(reason()),
            Notice::CodesCopied(reason()),
            Notice::NoTextFound,
            Notice::NoTextLanguage,
            Notice::TextLanguageMissing,
            Notice::TextNotRead(reason()),
            Notice::TextNeedsRestart(reason()),
            Notice::Pinned,
            Notice::PinNoRoom,
            Notice::PinFailed(reason()),
            Notice::PinNotShown(reason()),
        ]
        .into_iter()
        .chain(copy_errors.map(Notice::CopyFailed))
        .chain(save_errors.map(Notice::SaveFailed))
        .chain(delivery_errors.map(Notice::DeliveryFailed))
        .chain(open_errors.map(Notice::ImageNotOpened))
        .collect()
    }

    #[test]
    fn every_notice_has_an_english_message_with_its_variable() {
        let english = messages(ENGLISH.1);
        for notice in every_notice() {
            let id = notice.locale_id();
            let Some(variables) = english.get(id) else {
                panic!("en is missing {id}");
            };
            let expected: BTreeSet<String> = notice
                .argument()
                .map(|(name, _)| name.to_owned())
                .into_iter()
                .collect();
            assert_eq!(variables, &expected, "{id} has other variables");
        }
    }

    #[test]
    fn notices_are_formatted_with_their_values() {
        let texts = Texts::for_languages(&["tr-TR".to_owned()]);
        let colour = texts.notice(&Notice::ColourCopied("#FFA010".to_owned()));
        assert!(colour.contains("#FFA010"), "{colour}");
        let reason = texts.notice(&Notice::SaveFailed(SaveError::Other(
            "network gone".to_owned(),
        )));
        assert!(reason.contains("network gone"), "{reason}");
        let unexpected = texts.notice(&Notice::CaptureFailed("GDI failed as well".to_owned()));
        assert!(!unexpected.contains("GDI"), "{unexpected}");
        let code = texts.notice(&Notice::CodeCopied("https://example.com".to_owned()));
        let (heading, content) = code.split_once('\n').unwrap_or_default();
        assert!(!heading.contains("example"), "{code:?}");
        assert!(content.contains("https://example.com"), "{code:?}");
        let codes = texts.notice(&Notice::CodesCopied("first\nsecond".to_owned()));
        let (first, second) = codes.split_once("first").unwrap_or_default();
        assert!(
            !first.contains("second") && second.contains("\nsecond"),
            "{codes:?}"
        );
        for notice in every_notice() {
            assert_ne!(texts.notice(&notice), notice.locale_id());
        }
    }

    #[test]
    fn a_message_names_the_shortcut_it_is_about() {
        let texts = Texts::for_languages(&["en".to_owned()]);
        let taken = texts.get_with("tray-hotkey-taken", "key", "Ctrl+Shift+A");
        assert!(taken.contains("Ctrl+Shift+A"), "{taken}");
    }

    #[test]
    fn a_text_for_a_windows_control_has_no_isolation_marks() {
        let marks = [FIRST_STRONG_ISOLATE, POP_DIRECTIONAL_ISOLATE];
        for code in ["tr", "ar"] {
            let texts = Texts::for_languages(&[code.to_owned()]);
            for id in [
                "question-taken",
                "question-taken-detail",
                "tray-hotkey-taken",
            ] {
                let text = texts.get_with(id, "key", "Print Screen");
                assert!(text.contains("Print Screen"), "{code} {id}: {text}");
                assert!(!text.contains(marks), "{code} {id}: {text:?}");
            }
            let update = texts.get_with("tray-update-to", "version", "1.2.3");
            assert!(
                update.contains("1.2.3") && !update.contains(marks),
                "{update:?}"
            );
            for id in ["tray-pins-hide", "tray-pins-show"] {
                let pins = texts.get_with(id, "count", "3");
                assert!(pins.contains('3') && !pins.contains(marks), "{pins:?}");
            }
        }
    }

    #[test]
    fn a_notice_keeps_its_value_isolated_for_right_to_left_text() {
        let texts = Texts::for_languages(&["ar".to_owned()]);
        let colour = texts.notice(&Notice::ColourCopied("#FFA010".to_owned()));
        let isolated = format!("{FIRST_STRONG_ISOLATE}#FFA010{POP_DIRECTIONAL_ISOLATE}");
        assert!(colour.contains(&isolated), "{colour:?}");
    }

    #[test]
    fn picks_the_first_supported_language() {
        let texts = Texts::for_languages(&["fi-FI".to_owned(), "tr-TR".to_owned()]);
        assert_eq!(texts.get("tray-open-logs"), "Günlük klasörünü aç");
    }

    #[test]
    fn a_regional_windows_language_finds_its_translation() {
        for (tag, code) in [
            ("pt-BR", "pt"),
            ("pt-PT", "pt"),
            ("zh-CN", "zh"),
            ("zh-Hans-CN", "zh"),
            ("ar-SA", "ar"),
            ("de-AT", "de"),
            ("ja-JP", "ja"),
        ] {
            assert_eq!(Texts::for_languages(&[tag.to_owned()]).language(), code);
        }
    }

    #[test]
    fn every_locale_names_its_own_language() {
        let names: BTreeSet<String> = LOCALES
            .iter()
            .map(|(code, _)| Texts::for_languages(&[(*code).to_owned()]).get("language-name"))
            .collect();
        assert_eq!(names.len(), LOCALES.len(), "{names:?}");
        assert!(names.contains("English") && names.contains("Türkçe"));
    }

    #[test]
    fn only_arabic_is_written_right_to_left() {
        for (code, _) in LOCALES {
            let texts = Texts::for_languages(&[code.to_owned()]);
            assert_eq!(texts.right_to_left(), code == "ar", "{code}");
            assert_eq!(texts.menu_texts().right_to_left, code == "ar", "{code}");
        }
    }

    #[test]
    fn a_chosen_language_wins_over_windows() {
        let system = ["tr-TR".to_owned()];
        assert_eq!(Texts::for_choice(Some("en"), &system).language(), "en");
        assert_eq!(Texts::for_choice(None, &system).language(), "tr");
        assert_eq!(Texts::for_choice(Some("xx"), &system).language(), "en");
    }

    #[test]
    fn falls_back_to_english() {
        let texts = Texts::for_languages(&["fi-FI".to_owned()]);
        assert_eq!(texts.get("tray-open-logs"), "Open log folder");
        let texts = Texts::for_languages(&[]);
        assert_eq!(texts.get("tray-quit"), "Quit Bediz");
    }
}
