//! Shows labels as Windows notifications, a success when the user chose that and every label
//! while a screen reader runs, which may miss the label; and tells whether Windows shows Bediz's
//! notifications at all.

use std::ffi::c_void;
use std::io;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SendError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::{DateTime, IReference, PropertyValue, TypedEventHandler};
use windows::UI::Notifications::{
    NotificationSetting, ToastFailedEventArgs, ToastNotification, ToastNotificationManager,
    ToastNotifier,
};
use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::Threading::{OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE};
use windows::Win32::UI::WindowsAndMessaging::{
    PostMessageW, SPI_GETSCREENREADER, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS, SystemParametersInfoW,
};
use windows::core::{BOOL, HSTRING, IInspectable, Interface, Result, w};

use super::package;
use super::runtime::WM_TOASTS;
use crate::event::Label;

// The installer gives Bediz's Start menu shortcut this ID, and Windows shows a toast only for it.
const APP_ID: &str = "io.github.halledilirya.bediz";
const TAG: &str = "confirmation";
const KEPT_SECONDS: i64 = 20;
const HELD: Duration = Duration::from_secs(KEPT_SECONDS.unsigned_abs());
const TICKS_PER_SECOND: i64 = 10_000_000;

pub fn screen_reader_running() -> bool {
    reader_flag_set() || narrator_running()
}

fn reader_flag_set() -> bool {
    let mut running = BOOL(0);
    unsafe {
        SystemParametersInfoW(
            SPI_GETSCREENREADER,
            0,
            Some((&mut running as *mut BOOL).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    }
    .is_ok_and(|()| running.as_bool())
}

// Narrator does not set the screen reader flag; it is known only by the mutex it holds while it runs.
fn narrator_running() -> bool {
    match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, w!("NarratorRunning")) } {
        Ok(mutex) => {
            let _ = unsafe { CloseHandle(mutex) };
            true
        }
        Err(error) => error.code() == ERROR_ACCESS_DENIED.to_hresult(),
    }
}

pub struct NotShown {
    pub label: Option<Label>,
    pub problem: String,
}

#[derive(Clone)]
struct Toast {
    label: Label,
    instead_of_label: bool,
    order: u64,
}

struct Left {
    order: u64,
    not_shown: NotShown,
}

type Leftovers = Arc<Mutex<Vec<Left>>>;

// Windows' notification service is another process, so the hotkey's thread never waits on it.
pub struct Toasts {
    window: isize,
    sent: Option<Sender<Toast>>,
    left: Leftovers,
    newest: u64,
}

impl Toasts {
    pub fn new(window: HWND) -> Self {
        Self {
            window: window.0 as isize,
            sent: None,
            left: Arc::default(),
            newest: 0,
        }
    }

    pub fn count_label(&mut self) {
        self.newest = self.newest.wrapping_add(1);
    }

    pub fn send(
        &mut self,
        label: Label,
        instead_of_label: bool,
    ) -> std::result::Result<(), (Label, io::Error)> {
        let toast = Toast {
            label,
            instead_of_label,
            order: self.newest,
        };
        let toast = match &self.sent {
            Some(sent) => match sent.send(toast) {
                Ok(()) => return Ok(()),
                Err(SendError(toast)) => toast,
            },
            None => toast,
        };
        let (sent, asked) = mpsc::channel();
        let left = Arc::clone(&self.left);
        let window = self.window;
        let started = std::thread::Builder::new()
            .name("bediz-notifications".to_owned())
            .spawn(move || serve(&asked, &left, window));
        if let Err(error) = started {
            self.sent = None;
            return Err((toast.label, error));
        }
        let _ = sent.send(toast);
        self.sent = Some(sent);
        Ok(())
    }

    pub fn take_not_shown(&self) -> Vec<NotShown> {
        let left = std::mem::take(&mut *self.left.lock().unwrap_or_else(PoisonError::into_inner));
        left.into_iter()
            .map(|left| still_due(left, self.newest))
            .collect()
    }
}

// An older confirmation must never take the place of a newer label, such as an error.
fn still_due(left: Left, newest: u64) -> NotShown {
    let Left {
        order,
        mut not_shown,
    } = left;
    if order != newest {
        not_shown.label = None;
    }
    not_shown
}

// Held until it leaves the notification centre, so its Activated and Failed handlers live on.
struct Held<T> {
    kept: Option<(T, Instant)>,
}

impl<T> Held<T> {
    const fn new() -> Self {
        Self { kept: None }
    }

    fn keep(&mut self, item: T, now: Instant) {
        self.kept = Some((item, now.checked_add(HELD).unwrap_or(now)));
    }

    fn wait(&mut self, now: Instant) -> Option<Duration> {
        let until = self.kept.as_ref().map(|(_, until)| *until)?;
        if until <= now {
            self.kept = None;
            return None;
        }
        Some(until.saturating_duration_since(now))
    }
}

fn serve(asked: &Receiver<Toast>, left: &Leftovers, window: isize) {
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let mut last = Held::new();
    loop {
        let next = match last.wait(Instant::now()) {
            Some(wait) => asked.recv_timeout(wait),
            None => asked.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let toast = match next {
            Ok(toast) => toast,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        match show(&toast, left, window) {
            Ok(Some(shown)) => last.keep(shown, Instant::now()),
            Ok(None) => {}
            Err(error) => leave(left, window, left_over(&toast, error.to_string())),
        }
    }
    drop(last);
    if com {
        unsafe { CoUninitialize() };
    }
}

fn leave(left: &Mutex<Vec<Left>>, window: isize, item: Left) {
    left.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(item);
    let window = HWND(window as *mut c_void);
    let _ = unsafe { PostMessageW(Some(window), WM_TOASTS, WPARAM(0), LPARAM(0)) };
}

fn left_over(toast: &Toast, problem: String) -> Left {
    Left {
        order: toast.order,
        not_shown: NotShown {
            label: toast.instead_of_label.then(|| toast.label.clone()),
            problem,
        },
    }
}

fn show(asked: &Toast, left: &Leftovers, window: isize) -> Result<Option<ToastNotification>> {
    let shown_by = notifier()?;
    if turned_off(&shown_by)? {
        return Ok(None);
    }
    let toast = toast(&asked.label.lines, &asked.label.language)?;
    let (asked, left) = (asked.clone(), Arc::clone(left));
    // Windows can accept a toast and report later that it could not raise it.
    toast.Failed(
        &TypedEventHandler::<ToastNotification, ToastFailedEventArgs>::new(move |_, failed| {
            if notifier()
                .and_then(|notifier| turned_off(&notifier))
                .unwrap_or(false)
            {
                return Ok(());
            }
            let problem = failed
                .ok()
                .and_then(|failed| failed.ErrorCode())
                .map_or_else(
                    |error| error.to_string(),
                    |code| windows::core::Error::from_hresult(code).to_string(),
                );
            leave(&left, window, left_over(&asked, problem));
            Ok(())
        }),
    )?;
    shown_by.Show(&toast)?;
    Ok(Some(toast))
}

// Turned off is the user's or an administrator's choice, so no label takes its place.
fn turned_off(notifier: &ToastNotifier) -> Result<bool> {
    Ok(notifier.Setting()? != NotificationSetting::Enabled)
}

pub fn notifications_turned_off() -> io::Result<bool> {
    std::thread::Builder::new()
        .name("bediz-notification-setting".to_owned())
        .spawn(|| {
            let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
            let off = notifier().and_then(|notifier| turned_off(&notifier));
            if com {
                unsafe { CoUninitialize() };
            }
            off.map_err(|error| io::Error::other(error.to_string()))
        })?
        .join()
        .unwrap_or_else(|_| {
            Err(io::Error::other(
                "the notification setting could not be read",
            ))
        })
}

fn notifier() -> Result<ToastNotifier> {
    if package::packaged() {
        ToastNotificationManager::CreateToastNotifier()
    } else {
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(APP_ID))
    }
}

fn toast(lines: &[String], language: &str) -> Result<ToastNotification> {
    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(content(lines, language)))?;
    let toast = ToastNotification::CreateToastNotification(&document)?;
    toast.SetTag(&HSTRING::from(TAG))?;
    toast.SetExpirationTime(&expiring()?)?;
    // Microsoft asks a desktop app to handle the click; it only closes the notification.
    toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(
        |_, _| Ok(()),
    ))?;
    Ok(toast)
}

fn expiring() -> Result<IReference<DateTime>> {
    let now = unsafe { GetSystemTimeAsFileTime() };
    let at = DateTime {
        UniversalTime: ticks_after(now.dwHighDateTime, now.dwLowDateTime, KEPT_SECONDS),
    };
    PropertyValue::CreateDateTime(at)?.cast()
}

fn ticks_after(high: u32, low: u32, seconds: i64) -> i64 {
    let now = (i64::from(high) << 32) | i64::from(low);
    now.saturating_add(seconds.saturating_mul(TICKS_PER_SECOND))
}

// A toast takes at most three texts, so every line after the first shares the second.
fn content(lines: &[String], language: &str) -> String {
    let (first, rest) = lines
        .split_first()
        .map_or(("", &[][..]), |(first, rest)| (first.as_str(), rest));
    let mut texts = format!("<text>{}</text>", escaped(first));
    if !rest.is_empty() {
        texts.push_str(&format!("<text>{}</text>", escaped(&rest.join("\n"))));
    }
    format!(
        "<toast><visual lang=\"{}\"><binding template=\"ToastGeneric\">{texts}</binding></visual>\
         <audio silent=\"true\"/></toast>",
        escaped(language)
    )
}

fn escaped(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            _ => escaped.push(character),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use bediz_core::geometry::Rect;

    use super::*;

    fn toast(instead_of_label: bool) -> Toast {
        Toast {
            label: Label {
                lines: vec!["Copied".to_owned()],
                near: Rect::new(0, 0, 10, 10),
                warning: false,
                notification: instead_of_label,
                at_once: false,
                language: "en".to_owned(),
                right_to_left: false,
            },
            instead_of_label,
            order: 7,
        }
    }

    #[test]
    fn a_confirmation_that_failed_comes_back_to_be_a_label() {
        let failed = still_due(left_over(&toast(true), "no shortcut".to_owned()), 7);
        assert_eq!(
            failed.label.map(|label| label.lines),
            Some(vec!["Copied".to_owned()])
        );
        assert_eq!(failed.problem, "no shortcut");
    }

    #[test]
    fn a_screen_readers_copy_of_a_label_shown_only_reports_a_failure() {
        let failed = still_due(left_over(&toast(false), "no shortcut".to_owned()), 7);
        assert!(failed.label.is_none());
        assert_eq!(failed.problem, "no shortcut");
    }

    #[test]
    fn a_shown_toast_is_let_go_twenty_seconds_on_whatever_comes_meanwhile() {
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let mut held = Held::new();
        assert_eq!(held.wait(start), None);
        held.keep("a QR code's text", start);
        assert_eq!(held.wait(at(5)), Some(Duration::from_secs(15)));
        assert_eq!(held.wait(at(19)), Some(Duration::from_secs(1)));
        assert_eq!(held.wait(at(20)), None);
        assert!(held.kept.is_none());
        held.keep("the next one", at(30));
        assert_eq!(held.wait(at(31)), Some(Duration::from_secs(19)));
        assert_eq!(held.wait(at(60)), None);
        assert!(held.kept.is_none());
    }

    #[test]
    fn a_failure_reported_after_a_newer_label_never_takes_its_place() {
        let late = still_due(left_over(&toast(true), "raised too late".to_owned()), 8);
        assert!(late.label.is_none());
        assert_eq!(late.problem, "raised too late");
    }

    #[test]
    fn every_label_counted_makes_earlier_failures_late() {
        let mut toasts = Toasts::new(HWND::default());
        let sent_at = toasts.newest;
        toasts.count_label();
        assert_ne!(toasts.newest, sent_at);
        toasts.newest = u64::MAX;
        toasts.count_label();
        assert_eq!(toasts.newest, 0);
    }

    #[test]
    fn each_line_is_a_text_with_its_markup_characters_escaped() {
        let lines = [
            "Not saved: <C:\\Pictures> & \"Bediz\"'s folder".to_owned(),
            "Copied".to_owned(),
        ];
        assert_eq!(
            content(&lines, "tr"),
            "<toast><visual lang=\"tr\"><binding template=\"ToastGeneric\">\
             <text>Not saved: &lt;C:\\Pictures&gt; &amp; &quot;Bediz&quot;&apos;s folder</text>\
             <text>Copied</text></binding></visual><audio silent=\"true\"/></toast>"
        );
    }

    #[test]
    fn many_lines_keep_to_the_texts_a_toast_takes_and_lose_none() {
        for count in [3, 4, 10] {
            let lines: Vec<String> = (1..=count).map(|n| format!("Error {n} <&>")).collect();
            let xml = content(&lines, "en");
            assert_eq!(xml.matches("<text>").count(), 2, "{count} lines");
            for n in 1..=count {
                assert!(
                    xml.contains(&format!("Error {n} &lt;&amp;&gt;")),
                    "{count} lines, line {n}"
                );
            }
        }
        assert_eq!(content(&[], "en").matches("<text>").count(), 1);
    }

    #[test]
    fn it_leaves_the_notification_centre_twenty_seconds_on() {
        assert_eq!(ticks_after(1, 5, 0), (1 << 32) + 5);
        assert_eq!(
            ticks_after(0x01DC_0000, 0, KEPT_SECONDS) - ticks_after(0x01DC_0000, 0, 0),
            200_000_000
        );
        assert_eq!(HELD, Duration::from_secs(20));
    }

    #[test]
    fn the_id_is_the_one_the_installer_gives_the_shortcut() {
        let config = include_str!("../../../../app/src-tauri/tauri.conf.json");
        assert!(config.contains(&format!("\"identifier\": \"{APP_ID}\"")));
    }
}
