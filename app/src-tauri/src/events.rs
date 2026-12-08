//! The events thread: handles platform events and app messages, updating the tray, the windows,
//! the labels and the log, and keeps the hotkeys' last known state.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Mutex, PoisonError};

use bediz_core::geometry::Rect;
use bediz_core::measurement::BUDGET;
use bediz_core::notice::{self, Notice, Shown};
use bediz_core::settings::Settings;
use bediz_platform::{
    Command, Event, HotkeyState, Label, Platform, QuitChoice, QuitDialog, Shortcut,
};
use tauri::{AppHandle, Manager};

use crate::gif_window;
use crate::i18n::{Language, Texts};
use crate::log::Log;
use crate::question;
use crate::quit::{self, Leaving};
use crate::settings::{self, Store};
use crate::settings_window;
use crate::startup::StartupStatus;
use crate::tray::Tray;
use crate::update::{self, UpdateStatus};
use crate::updater::{self, Updates};

pub enum Message {
    Platform(Event),
    OpenSettings,
    ShowUpdates,
    ShowAbout,
    Updates(UpdateStatus),
    Language,
    Note(String),
    Info(String),
    Quit,
    QuitChoice(QuitDialog, QuitChoice),
}

pub struct Events {
    pub receiver: Receiver<Message>,
    pub sender: Sender<Message>,
}

pub struct Messages(pub Sender<Message>);

#[derive(Default)]
pub struct HotkeyStatus(Mutex<States>);

#[derive(Clone, Copy, Default)]
struct States {
    region: Option<HotkeyState>,
    gif: Option<HotkeyState>,
}

impl HotkeyStatus {
    pub fn get(&self, shortcut: Shortcut) -> Option<HotkeyState> {
        let states = *self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match shortcut {
            Shortcut::Region => states.region,
            Shortcut::Gif => states.gif,
        }
    }

    fn set(&self, shortcut: Shortcut, state: HotkeyState) {
        let mut states = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match shortcut {
            Shortcut::Region => states.region = Some(state),
            Shortcut::Gif => states.gif = Some(state),
        }
    }
}

struct Dispatcher {
    app: AppHandle,
    log: Log,
    tray: Tray,
    texts: Texts,
    system_languages: Vec<String>,
    sender: Sender<Message>,
    started: bool,
    available: Option<String>,
    leaving: Option<Leaving>,
}

pub fn spawn(
    events: Events,
    log: Log,
    tray: Tray,
    app: AppHandle,
    system_languages: Vec<String>,
) -> std::io::Result<()> {
    let Events { receiver, sender } = events;
    std::thread::Builder::new()
        .name("bediz-events".to_owned())
        .spawn(move || {
            let choice = current(&app).language;
            let mut dispatcher = Dispatcher {
                texts: Texts::for_choice(choice.as_deref(), &system_languages),
                app,
                log,
                tray,
                system_languages,
                sender,
                started: false,
                available: None,
                leaving: None,
            };
            for message in receiver {
                if catch_unwind(AssertUnwindSafe(|| dispatcher.handle(message))).is_err() {
                    dispatcher
                        .log
                        .warn("an internal error was caught while handling an event");
                }
            }
        })?;
    Ok(())
}

impl Dispatcher {
    fn handle(&mut self, message: Message) {
        match message {
            Message::Platform(event) => {
                self.on_event(&event);
                record(&self.log, &event);
            }
            Message::OpenSettings => self.open_settings(None),
            Message::ShowUpdates => self.show_updates(),
            Message::ShowAbout => self.open_settings(Some(settings_window::ABOUT)),
            Message::Updates(status) => self.on_updates(&status),
            Message::Language => self.change_language(),
            Message::Note(note) => self.log.warn(&format!("note {note}")),
            Message::Info(line) => self.log.info(&line),
            Message::Quit => quit::ask(&self.app, &mut self.leaving),
            Message::QuitChoice(dialog, choice) => {
                let taken = quit::chosen(&self.app, &mut self.leaving, &dialog, choice);
                let line = if taken {
                    format!("quitting with a GIF unsaved: {}", quit::choice_name(choice))
                } else {
                    format!(
                        "a late answer to a closed question was dropped: {}",
                        quit::choice_name(choice)
                    )
                };
                self.log.info(&line);
            }
        }
    }

    fn on_event(&mut self, event: &Event) {
        match event {
            Event::Hotkey(state) => self.on_hotkey(*state),
            Event::GifHotkey(state) => {
                if let Some(status) = self.app.try_state::<HotkeyStatus>() {
                    status.set(Shortcut::Gif, *state);
                }
                update::gif_hotkey_state(&self.app, *state);
            }
            Event::PrintScreenYields => settings::change(&self.app, |current| Settings {
                print_screen_yields: true,
                ..current.clone()
            }),
            Event::TextLayout(layout) => settings::keep_text_layout(&self.app, *layout),
            Event::WindowTransparency(on) => settings::keep_window_transparency(&self.app, *on),
            Event::WindowShadow(on) => settings::keep_window_shadow(&self.app, *on),
            Event::HotkeyWhileRecording(shortcut) => update::hotkey_pressed(&self.app, *shortcut),
            Event::StartWithWindows {
                request, failure, ..
            } => {
                if self
                    .app
                    .try_state::<StartupStatus>()
                    .is_some_and(|status| status.answered(*request, failure.clone()))
                {
                    update::start_with_windows_problem(&self.app, failure.as_deref());
                }
            }
            Event::Notice {
                notices,
                near,
                at_once,
            } => {
                let settings = current(&self.app);
                let notices = notice::beside_gif_window(notices.clone(), settings.gif_window);
                if let Some(shown) = notice::shown_as(&notices, settings.confirmations) {
                    self.show_label(&notices, *near, *at_once, shown);
                }
            }
            Event::SecondStart => self.open_settings(None),
            Event::Recording(state) => self.tray.show_recording(*state),
            Event::Delaying(waiting) => self.tray.show_delay(*waiting),
            Event::Pins(count) => self.tray.show_pins(*count, &self.texts),
            Event::Gif(event) => {
                gif_window::on_event(&self.app, event, &self.texts.get("gif-title"), &self.sender);
            }
            Event::Unsaved(percent) => {
                quit::unsaved(&mut self.leaving, *percent, &self.texts, &self.sender);
            }
            Event::ReadyToQuit => quit::ready(&self.app, &mut self.leaving),
            Event::QuitCancelled => quit::cancelled(&self.app, &mut self.leaving),
            _ => {}
        }
    }

    fn on_hotkey(&mut self, state: HotkeyState) {
        let settings = current(&self.app);
        self.tray
            .show(state, &self.texts, &settings.hotkey.to_string());
        if let Some(status) = self.app.try_state::<HotkeyStatus>() {
            status.set(Shortcut::Region, state);
        }
        update::hotkey_state(&self.app, state);
        let first = !std::mem::replace(&mut self.started, true);
        if first && state != HotkeyState::Registered && settings.ask_about_hotkey {
            question::ask_about_hotkey(
                &self.app,
                &self.texts,
                state,
                settings.hotkey,
                &self.sender,
            );
        }
    }

    fn open_settings(&self, section: Option<&'static str>) {
        let title = self.texts.get("settings-title");
        if let Err(error) = settings_window::open(&self.app, &title, &self.sender, section) {
            self.log
                .warn(&format!("failed to open the settings: {error}"));
        }
    }

    fn show_updates(&self) {
        self.open_settings(Some(settings_window::UPDATES));
        let offered = self
            .app
            .try_state::<Updates>()
            .is_some_and(|updates| updates.status().available().is_some());
        if !offered {
            updater::check(&self.app);
        }
    }

    fn on_updates(&mut self, status: &UpdateStatus) {
        match status {
            UpdateStatus::UpToDate => self.log.info("update check: this is the latest version"),
            UpdateStatus::Available { version } => {
                self.log.info(&format!("update {version} available"));
            }
            UpdateStatus::Installing { version } => {
                self.log.info(&format!("installing update {version}"));
            }
            UpdateStatus::CheckFailed { reason, .. } => {
                self.log.warn(&format!("the update check failed: {reason}"));
            }
            UpdateStatus::InstallFailed {
                version, reason, ..
            } => self.log.warn(&format!(
                "update {version} could not be installed: {reason}"
            )),
            UpdateStatus::NotChecked
            | UpdateStatus::Checking
            | UpdateStatus::Downloading { .. } => {}
        }
        let available = status.available().map(str::to_owned);
        if available != self.available {
            self.available = available;
            self.tray
                .show_update(&self.texts, self.available.as_deref());
        }
    }

    fn change_language(&mut self) {
        let choice = current(&self.app).language;
        self.texts = Texts::for_choice(choice.as_deref(), &self.system_languages);
        if let Some(language) = self.app.try_state::<Language>() {
            language.set(self.texts.language());
        }
        self.tray.retext(&self.texts);
        self.tray
            .show_update(&self.texts, self.available.as_deref());
        self.tray.show_pins(self.tray.pins(), &self.texts);
        if let Some(state) = self
            .app
            .try_state::<HotkeyStatus>()
            .and_then(|status| status.get(Shortcut::Region))
        {
            let key = current(&self.app).hotkey.to_string();
            self.tray.show(state, &self.texts, &key);
        }
        if let Some(platform) = self.app.try_state::<Platform>() {
            platform.send(Command::SetMenuTexts(Box::new(self.texts.menu_texts())));
        }
        settings_window::retitle(&self.app, &self.texts.get("settings-title"));
        update::language_changed(&self.app);
        gif_window::language_changed(&self.app, &self.texts.get("gif-title"));
    }

    fn show_label(&self, notices: &[Notice], near: Rect, at_once: bool, shown: Shown) {
        let Some(platform) = self.app.try_state::<Platform>() else {
            return;
        };
        platform.send(Command::ShowLabel(Label {
            lines: notices
                .iter()
                .map(|notice| self.texts.notice(notice))
                .collect(),
            near,
            warning: notices.iter().any(Notice::is_failure),
            notification: shown == Shown::Notification,
            at_once,
            language: self.texts.language().to_owned(),
            right_to_left: self.texts.right_to_left(),
        }));
    }
}

fn current(app: &AppHandle) -> Settings {
    app.try_state::<Store>()
        .map(|store| store.current())
        .unwrap_or_default()
}

fn record(log: &Log, event: &Event) {
    match event {
        Event::Hotkey(state) => {
            let line = format!("hotkey {}", update::state_name(*state));
            if *state == HotkeyState::Registered {
                log.info(&line);
            } else {
                log.warn(&line);
            }
        }
        Event::GifHotkey(state) => {
            let line = format!("gif hotkey {}", update::state_name(*state));
            if *state == HotkeyState::Registered {
                log.info(&line);
            } else {
                log.warn(&line);
            }
        }
        Event::PrintScreenYields => log.info("print screen yields to Bediz; kept"),
        Event::HotkeyWhileRecording(shortcut) => log.info(&format!(
            "{} hotkey pressed while a new one was asked for",
            update::shortcut_name(*shortcut)
        )),
        Event::LastRegion(_)
        | Event::TextLayout(_)
        | Event::WindowTransparency(_)
        | Event::WindowShadow(_)
        | Event::Recording(_)
        | Event::Gif(_)
        | Event::Unsaved(_) => {}
        Event::Delaying(true) => log.info("a delayed screenshot is counting down"),
        Event::Delaying(false) => log.info("the delayed screenshot's countdown ended"),
        Event::Pins(count) => log.info(&format!(
            "pins {} open, {} shown, {}",
            count.open,
            count.shown,
            if count.restorable {
                "one closed to restore"
            } else {
                "none closed to restore"
            }
        )),
        Event::ReadyToQuit => log.info("quitting"),
        Event::QuitCancelled => log.warn("quitting was given up so a failure can be seen"),
        Event::StartWithWindows { on, failure, .. } => {
            let wanted = if *on { "on" } else { "off" };
            match failure {
                Some(reason) => log.warn(&format!(
                    "start with Windows could not be turned {wanted}: {reason}"
                )),
                None => log.info(&format!("start with Windows {wanted}")),
            }
        }
        Event::Idle(memory) => log.info(&format!("idle {}", memory.log_fields())),
        Event::Measured(measurement) if measurement.over_budget() => log.warn(&format!(
            "{} over the {} ms budget",
            measurement.log_line(),
            BUDGET.as_millis()
        )),
        Event::Measured(measurement) => log.info(&measurement.log_line()),
        Event::Notice { notices, near, .. } => {
            let said: Vec<String> = notices.iter().map(Notice::to_string).collect();
            let line = if near.width() > 1 || near.height() > 1 {
                format!("{} {}x{}", said.join("; "), near.width(), near.height())
            } else {
                said.join("; ")
            };
            if notices.iter().any(Notice::is_failure) {
                log.warn(&line);
            } else {
                log.info(&line);
            }
        }
        Event::Note(note) => log.warn(&format!("note {note}")),
        Event::Failed(failure) => log.warn(&format!("failed {failure}")),
        Event::SecondStart => log.info("second start"),
    }
}
