//! The window procedures of the pins and their buttons, which leave what those windows hear for
//! the runtime to pick up, and the request to hear when the pointer leaves one.

use std::cell::Cell;
use std::ffi::c_void;

use bediz_core::geometry::Point;
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{ClientToScreen, ValidateRect};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GW_OWNER, GetWindow, MA_NOACTIVATE, RemovePropW, SetPropW, WA_INACTIVE,
    WM_ACTIVATE, WM_CAPTURECHANGED, WM_CLOSE, WM_CREATE, WM_DISPLAYCHANGE, WM_DPICHANGED,
    WM_ERASEBKGND, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCDESTROY,
    WM_PAINT, WM_RBUTTONUP, WM_SETTINGCHANGE, WM_SYSCOLORCHANGE, WM_TIMER,
};
use windows::core::{PCWSTR, w};

use super::{COLOURS_CHANGED, DISPLAY_CHANGED, guarded};
use crate::windows::pin::PinEvent;
use crate::windows::pin::button::{CHECK_TIMER, Heard};

const NOT_FULL_SCREEN: PCWSTR = w!("NonRudeHWND");

thread_local! {
    static PIN_EVENTS: Cell<Vec<(HWND, PinEvent)>> = const { Cell::new(Vec::new()) };
}

pub fn take_pin_events() -> Vec<(HWND, PinEvent)> {
    PIN_EVENTS.with(Cell::take)
}

// A leave ends the tracking, so each move asks again.
pub fn hear_leave(window: HWND) {
    let mut leave = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: window,
        dwHoverTime: 0,
    };
    let _ = unsafe { TrackMouseEvent(&mut leave) };
}

fn heard_from_pin(window: HWND, event: PinEvent) {
    PIN_EVENTS.with(|events| {
        let mut heard = events.take();
        heard.push((window, event));
        events.set(heard);
    });
}

pub(super) unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    guarded(LRESULT(0), || on_message(window, message, wparam, lparam))
}

pub(super) unsafe extern "system" fn button_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    guarded(LRESULT(0), || {
        on_button_message(window, message, wparam, lparam)
    })
}

fn on_message(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        // Over a whole monitor a pin would pass for a full-screen app, with the taskbar under it.
        WM_CREATE => {
            let marked = HANDLE(std::ptr::without_provenance_mut::<c_void>(1));
            let _ = unsafe { SetPropW(window, NOT_FULL_SCREEN, Some(marked)) };
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        WM_NCDESTROY => {
            let _ = unsafe { RemovePropW(window, NOT_FULL_SCREEN) };
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ACTIVATE => {
            let active = (wparam.0 & 0xFFFF) as u32 != WA_INACTIVE;
            heard_from_pin(window, PinEvent::Activated(active));
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        // A pin keeps its pixels on every monitor; only its border follows the new scale.
        WM_DPICHANGED => {
            heard_from_pin(window, PinEvent::Rescaled);
            LRESULT(0)
        }
        // The runtime owns the pin, so Alt+F4 or a close asked through UI Automation is left to it.
        WM_CLOSE => {
            heard_from_pin(window, PinEvent::Close);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            heard_from_pin(window, PinEvent::Left);
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            DISPLAY_CHANGED.with(|flag| flag.set(true));
            LRESULT(0)
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            COLOURS_CHANGED.with(|flag| flag.set(true));
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        WM_ERASEBKGND => LRESULT(1),
        // DirectComposition paints every window whose device it lost, so a paint is when to check.
        WM_PAINT => {
            heard_from_pin(window, PinEvent::Painted);
            let _ = unsafe { ValidateRect(Some(window), None) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

fn on_button_message(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let pin = unsafe { GetWindow(window, GW_OWNER) }.unwrap_or_default();
    let heard = match message {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            hear_leave(window);
            Heard::Moved(on_screen(window, lparam))
        }
        WM_MOUSELEAVE => Heard::Left,
        WM_LBUTTONDOWN => {
            unsafe { SetCapture(window) };
            Heard::Pressed(on_screen(window, lparam))
        }
        // Heard before the capture goes, as losing it forgets the press.
        WM_LBUTTONUP => {
            heard_from_pin(
                pin,
                PinEvent::Button(Heard::Released(on_screen(window, lparam))),
            );
            let _ = unsafe { ReleaseCapture() };
            return LRESULT(0);
        }
        WM_CAPTURECHANGED => Heard::Lost,
        WM_RBUTTONUP => Heard::Menu,
        WM_TIMER if wparam.0 == CHECK_TIMER => Heard::Checkmark,
        WM_TIMER => Heard::Step,
        // Only the pin destroys its button, whoever asks the button to close.
        WM_DPICHANGED | WM_CLOSE => return LRESULT(0),
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    };
    heard_from_pin(pin, PinEvent::Button(heard));
    LRESULT(0)
}

pub(super) fn on_screen(window: HWND, lparam: LPARAM) -> Point {
    let mut at = POINT {
        x: i32::from(lparam.0 as u16 as i16),
        y: i32::from((lparam.0 >> 16) as u16 as i16),
    };
    let _ = unsafe { ClientToScreen(window, &mut at) };
    Point::new(at.x, at.y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_left_by_the_pointer_is_heard_once_whoever_dispatched_the_leave() {
        let _ = take_pin_events();
        let window = HWND::default();
        assert_eq!(
            on_message(window, WM_MOUSELEAVE, WPARAM(0), LPARAM(0)),
            LRESULT(0)
        );
        assert_eq!(take_pin_events(), vec![(window, PinEvent::Left)]);
        assert_eq!(take_pin_events(), Vec::new());
    }
}
