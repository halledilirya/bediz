//! The windows shown on screen, top first, with their bounds, handles and classes, so a click on
//! the overlay can pick a whole window and know which windows lay above it.

use bediz_core::geometry::{Point, Rect};
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetClassNameW, GetWindowDisplayAffinity, GetWindowLongW, IsIconic,
    IsWindowVisible, WDA_EXCLUDEFROMCAPTURE, WS_EX_TRANSPARENT,
};
use windows::core::BOOL;

use super::window_class::guarded;

// The shell draws the wallpaper and the icons in these; they span every monitor.
const DESKTOP_CLASSES: [&str; 2] = ["Progman", "WorkerW"];
// A class name has at most 256 characters, and the null after them needs room too.
const CLASS_NAME_ROOM: usize = 257;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Listed {
    pub rect: Rect,
    pub handle: HWND,
}

pub struct WindowList {
    listed: Vec<Listed>,
}

impl WindowList {
    pub fn new() -> Self {
        Self {
            listed: Vec::with_capacity(256),
        }
    }

    pub fn refresh(&mut self) -> usize {
        self.listed.clear();
        let listed = &mut self.listed;
        each_window(|handle| {
            if let Some(rect) = selectable_bounds(handle) {
                listed.push(Listed { rect, handle });
            }
        });
        self.listed.len()
    }

    pub fn window_at(&self, at: Point) -> Option<Listed> {
        self.listed
            .iter()
            .copied()
            .find(|listed| listed.rect.contains(at))
    }

    // Only selectable windows count: an invisible click-through one could cover them all.
    pub fn above(&self, window: Listed) -> Vec<Listed> {
        self.listed
            .iter()
            .take_while(|listed| listed.handle != window.handle)
            .filter_map(|listed| {
                let rect = listed.rect.intersection(&window.rect)?;
                Some(Listed {
                    rect,
                    handle: listed.handle,
                })
            })
            .collect()
    }
}

pub fn shown_windows() -> Vec<HWND> {
    let mut shown = Vec::new();
    each_window(|window| {
        if is_shown(window) {
            shown.push(window);
        }
    });
    shown
}

fn each_window(mut visit: impl FnMut(HWND)) {
    let mut visit: &mut dyn FnMut(HWND) = &mut visit;
    let target = LPARAM(&mut visit as *mut &mut dyn FnMut(HWND) as isize);
    let _ = unsafe { EnumWindows(Some(visit_one), target) };
}

unsafe extern "system" fn visit_one(window: HWND, target: LPARAM) -> BOOL {
    let visit = unsafe { &mut *(target.0 as *mut &mut dyn FnMut(HWND)) };
    guarded(false, || {
        visit(window);
        true
    })
    .into()
}

pub fn is_shown(window: HWND) -> bool {
    if !unsafe { IsWindowVisible(window) }.as_bool() || unsafe { IsIconic(window) }.as_bool() {
        return false;
    }
    let mut cloaked = 0u32;
    let cloaked_read = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            (&mut cloaked as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
    };
    !(cloaked_read.is_ok() && cloaked != 0)
}

fn selectable_bounds(window: HWND) -> Option<Rect> {
    let extended = unsafe { GetWindowLongW(window, GWL_EXSTYLE) } as u32;
    if extended & WS_EX_TRANSPARENT.0 != 0
        || !is_shown(window)
        || is_desktop(window)
        || is_left_out_of_captures(window)
    {
        return None;
    }
    frame_bounds(window)
}

pub fn frame_bounds(window: HWND) -> Option<Rect> {
    let mut bounds = RECT::default();
    unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&mut bounds as *mut RECT).cast(),
            size_of::<RECT>() as u32,
        )
    }
    .ok()?;
    let rect = Rect::new(bounds.left, bounds.top, bounds.right, bounds.bottom);
    (!rect.is_empty()).then_some(rect)
}

// A window kept out of captures is missing from the screenshot, so it has nothing to select.
fn is_left_out_of_captures(window: HWND) -> bool {
    let mut affinity = 0u32;
    unsafe { GetWindowDisplayAffinity(window, &mut affinity) }.is_ok()
        && affinity == WDA_EXCLUDEFROMCAPTURE.0
}

fn is_desktop(window: HWND) -> bool {
    DESKTOP_CLASSES.contains(&class_name(window).as_str())
}

pub fn class_name(window: HWND) -> String {
    let mut class = [0u16; CLASS_NAME_ROOM];
    let length = unsafe { GetClassNameW(window, &mut class) };
    usize::try_from(length)
        .ok()
        .and_then(|length| class.get(..length))
        .map(String::from_utf16_lossy)
        .unwrap_or_default()
}
