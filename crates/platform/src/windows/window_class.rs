//! The app's window classes and their window procedures, which leave what they hear for the runtime
//! to pick up, and the guard that stops a panic from leaving an OS callback.

mod pin;

pub use pin::{hear_leave, take_pin_events};

use std::cell::Cell;
use std::panic::AssertUnwindSafe;

use std::ffi::c_void;

use windows::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    CreateSolidBrush, HDC, RDW_ALLCHILDREN, RDW_ERASE, RDW_INVALIDATE, RedrawWindow, ValidateRect,
};
use windows::Win32::System::SystemServices::MK_LBUTTON;
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, WM_MOUSELEAVE};
use windows::Win32::UI::WindowsAndMessaging::{
    BN_CLICKED, CS_DBLCLKS, DefWindowProcW, DestroyWindow, EndMenu, HTCLIENT, HTTRANSPARENT,
    IDC_ARROW, IDC_CROSS, IDC_SIZEALL, LoadCursorW, MA_NOACTIVATE, RegisterClassExW, SetCursor,
    WM_APP, WM_CAPTURECHANGED, WM_CLOSE, WM_COMMAND, WM_CTLCOLORSTATIC, WM_DESTROY,
    WM_DISPLAYCHANGE, WM_DRAWITEM, WM_ERASEBKGND, WM_GETOBJECT, WM_HOTKEY, WM_IME_COMPOSITION,
    WM_IME_ENDCOMPOSITION, WM_IME_SETCONTEXT, WM_IME_STARTCOMPOSITION, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_NCHITTEST, WM_PAINT, WM_SETCURSOR,
    WM_SETTINGCHANGE, WM_SYSCOLORCHANGE, WNDCLASSEXW,
};
use windows::core::{Error, PCWSTR, Result, w};

use super::automation;
use super::cursor;
use super::hotkey::{GIF_HOTKEY, HOTKEY};
use super::ime;
use super::recording::border::{self, Line};
use super::recording::controls::{self, drag, paint};
use super::runtime::WM_STOP;
use super::scrolling::preview::Pointer;

pub const MESSAGE_CLASS: PCWSTR = w!("BedizMessage");
pub const OVERLAY_CLASS: PCWSTR = w!("BedizOverlay");
pub const LABEL_CLASS: PCWSTR = w!("BedizLabel");
pub const BORDER_CLASS: PCWSTR = w!("BedizRecordingBorder");
pub const DASHED_BORDER_CLASS: PCWSTR = w!("BedizLockedAreaBorder");
pub const CONTROLS_CLASS: PCWSTR = w!("BedizRecordingControls");
pub const PIN_CLASS: PCWSTR = w!("BedizPin");
pub const PIN_BUTTON_CLASS: PCWSTR = w!("BedizPinButton");
pub const PREVIEW_CLASS: PCWSTR = w!("BedizScrollingPreview");

thread_local! {
    static DISPLAY_CHANGED: Cell<bool> = const { Cell::new(false) };
    static CLOSE_REQUESTED: Cell<bool> = const { Cell::new(false) };
    static LABEL_CLOSE_REQUESTED: Cell<Option<HWND>> = const { Cell::new(None) };
    static CONTROLS_REQUEST: Cell<Option<controls::Request>> = const { Cell::new(None) };
    static COLOURS_CHANGED: Cell<bool> = const { Cell::new(false) };
    static MISSED: Cell<Vec<u32>> = const { Cell::new(Vec::new()) };
    static MISSED_HOTKEY: Cell<Option<LPARAM>> = const { Cell::new(None) };
    static MISSED_GIF_HOTKEY: Cell<Option<LPARAM>> = const { Cell::new(None) };
    static MOUSE_LEFT: Cell<Option<HWND>> = const { Cell::new(None) };
    static PREVIEW_POINTER: Cell<Option<(HWND, Pointer)>> = const { Cell::new(None) };
}

pub struct OwnedWindow(pub HWND);

impl Drop for OwnedWindow {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

pub fn take_missed() -> Vec<u32> {
    MISSED.with(Cell::take)
}

pub fn take_missed_hotkey() -> Option<LPARAM> {
    MISSED_HOTKEY.with(Cell::take)
}

pub fn take_missed_gif_hotkey() -> Option<LPARAM> {
    MISSED_GIF_HOTKEY.with(Cell::take)
}

pub fn hotkey_missed() -> bool {
    MISSED_HOTKEY.with(Cell::get).is_some() || MISSED_GIF_HOTKEY.with(Cell::get).is_some()
}

pub fn take_display_changed() -> bool {
    DISPLAY_CHANGED.with(|flag| flag.replace(false))
}

pub fn take_close_requested() -> bool {
    CLOSE_REQUESTED.with(|flag| flag.replace(false))
}

pub fn take_label_close_requested() -> Option<HWND> {
    LABEL_CLOSE_REQUESTED.with(Cell::take)
}

pub fn take_colours_changed() -> bool {
    COLOURS_CHANGED.with(|flag| flag.replace(false))
}

pub fn take_controls_request() -> Option<controls::Request> {
    CONTROLS_REQUEST.with(Cell::take)
}

pub fn take_mouse_left() -> Option<HWND> {
    MOUSE_LEFT.with(Cell::take)
}

pub fn take_preview_pointer() -> Option<(HWND, Pointer)> {
    PREVIEW_POINTER.with(Cell::take)
}

pub fn register(instance: HINSTANCE) -> Result<()> {
    let message = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(message_procedure),
        hInstance: instance,
        lpszClassName: MESSAGE_CLASS,
        ..Default::default()
    };
    register_class(&message)?;
    let overlay = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: CS_DBLCLKS,
        lpfnWndProc: Some(overlay_procedure),
        hInstance: instance,
        hCursor: unsafe { LoadCursorW(None, IDC_CROSS) }?,
        lpszClassName: OVERLAY_CLASS,
        ..Default::default()
    };
    register_class(&overlay)?;
    let label = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(label_procedure),
        hInstance: instance,
        lpszClassName: LABEL_CLASS,
        ..Default::default()
    };
    register_class(&label)?;
    let border = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(border_procedure),
        hInstance: instance,
        lpszClassName: BORDER_CLASS,
        ..Default::default()
    };
    register_class(&border)?;
    let dashed = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(dashed_border_procedure),
        hInstance: instance,
        lpszClassName: DASHED_BORDER_CLASS,
        ..Default::default()
    };
    register_class(&dashed)?;
    let controls = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(controls_procedure),
        hInstance: instance,
        hCursor: unsafe { LoadCursorW(None, IDC_SIZEALL) }?,
        hbrBackground: unsafe { CreateSolidBrush(paint::GROUND) },
        lpszClassName: CONTROLS_CLASS,
        ..Default::default()
    };
    register_class(&controls)?;
    let pin = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(pin::procedure),
        hInstance: instance,
        hCursor: unsafe { LoadCursorW(None, IDC_SIZEALL) }?,
        lpszClassName: PIN_CLASS,
        ..Default::default()
    };
    register_class(&pin)?;
    let button = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(pin::button_procedure),
        hInstance: instance,
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }?,
        lpszClassName: PIN_BUTTON_CLASS,
        ..Default::default()
    };
    register_class(&button)?;
    let preview = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(preview_procedure),
        hInstance: instance,
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }?,
        lpszClassName: PREVIEW_CLASS,
        ..Default::default()
    };
    register_class(&preview)
}

fn register_class(class: &WNDCLASSEXW) -> Result<()> {
    if unsafe { RegisterClassExW(class) } != 0 {
        return Ok(());
    }
    let error = Error::from_thread();
    if error.code() == ERROR_CLASS_ALREADY_EXISTS.to_hresult() {
        return Ok(());
    }
    Err(error)
}

// A panic leaving an extern "system" function aborts the process, which would take the hotkey with it.
pub fn guarded<T>(fallback: T, body: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(AssertUnwindSafe(body)).unwrap_or(fallback)
}

unsafe extern "system" fn message_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    guarded(LRESULT(0), || on_message(window, message, wparam, lparam))
}

fn on_message(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // The runtime's pump handles its own messages; a modal loop (a menu, a dialog) dispatches them here.
    if message >= WM_APP {
        if message == WM_STOP {
            let _ = unsafe { EndMenu() };
        }
        MISSED.with(|missed| {
            let mut messages = missed.take();
            if !messages.contains(&message) {
                messages.push(message);
            }
            missed.set(messages);
        });
        return LRESULT(0);
    }
    if message == WM_HOTKEY && wparam.0 == HOTKEY as usize {
        MISSED_HOTKEY.with(|missed| missed.set(Some(lparam)));
        return LRESULT(0);
    }
    if message == WM_HOTKEY && wparam.0 == GIF_HOTKEY as usize {
        MISSED_GIF_HOTKEY.with(|missed| missed.set(Some(lparam)));
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

unsafe extern "system" fn label_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    guarded(LRESULT(0), || {
        match message {
            // Without overlays the label is the only window that hears of a display change.
            WM_DISPLAYCHANGE => DISPLAY_CHANGED.with(|flag| flag.set(true)),
            WM_GETOBJECT => {
                if let Some(answer) = automation::answer(window, wparam, lparam) {
                    return answer;
                }
            }
            // The runtime owns the label, so a close asked through UI Automation is left to it.
            WM_CLOSE => {
                LABEL_CLOSE_REQUESTED.with(|asked| asked.set(Some(window)));
                return LRESULT(0);
            }
            WM_DESTROY => automation::detach(window),
            _ => {}
        }
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    })
}

unsafe extern "system" fn border_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    guarded(LRESULT(0), || {
        on_border_message(window, message, wparam, lparam, Line::Solid)
    })
}

unsafe extern "system" fn dashed_border_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    guarded(LRESULT(0), || {
        on_border_message(window, message, wparam, lparam, Line::Dashed)
    })
}

fn on_border_message(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    line: Line,
) -> LRESULT {
    match message {
        WM_DISPLAYCHANGE => DISPLAY_CHANGED.with(|flag| flag.set(true)),
        WM_NCHITTEST => return LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => {
            border::erase(window, HDC(wparam.0 as *mut c_void), line);
            return LRESULT(1);
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            let _ = unsafe { RedrawWindow(Some(window), None, None, RDW_INVALIDATE | RDW_ERASE) };
        }
        _ => {}
    }
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}

unsafe extern "system" fn controls_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    guarded(LRESULT(0), || {
        on_controls_message(window, message, wparam, lparam)
    })
}

fn on_controls_message(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // The frames come from the runtime's pump, which the system's modal move loop would stop.
        WM_LBUTTONDOWN => {
            drag::begin(window);
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            drag::follow(window, wparam.0 & MK_LBUTTON.0 as usize != 0);
            LRESULT(0)
        }
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            drag::end();
            LRESULT(0)
        }
        WM_COMMAND if (wparam.0 >> 16) as u32 == BN_CLICKED => {
            if let Some(button) = controls::Button::from_id((wparam.0 & 0xFFFF) as u16) {
                CONTROLS_REQUEST
                    .with(|request| request.set(Some(controls::Request::Press(button))));
            }
            LRESULT(0)
        }
        WM_DRAWITEM => {
            if let Some(item) = unsafe { (lparam.0 as *const DRAWITEMSTRUCT).as_ref() } {
                paint::draw_button(item);
            }
            LRESULT(1)
        }
        WM_CTLCOLORSTATIC => paint::colour_static(window, HDC(wparam.0 as *mut c_void)),
        WM_ERASEBKGND => {
            paint::erase(window, HDC(wparam.0 as *mut c_void));
            LRESULT(1)
        }
        // The runtime owns the controls, so a close asked through UI Automation is left to it.
        WM_CLOSE => {
            CONTROLS_REQUEST.with(|request| request.set(Some(controls::Request::Close)));
            LRESULT(0)
        }
        WM_DISPLAYCHANGE => {
            DISPLAY_CHANGED.with(|flag| flag.set(true));
            LRESULT(0)
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            let _ = unsafe {
                RedrawWindow(
                    Some(window),
                    None,
                    None,
                    RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
                )
            };
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

unsafe extern "system" fn preview_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    guarded(LRESULT(0), || {
        on_preview_message(window, message, wparam, lparam)
    })
}

// Only where the pointer is last matters, so a newer move or leave takes an older one's place.
fn on_preview_message(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let pointer = match message {
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            hear_leave(window);
            Pointer::Over(pin::on_screen(window, lparam))
        }
        WM_MOUSELEAVE => Pointer::Gone,
        // The runtime owns the preview, so a close asked through UI Automation is left to it.
        WM_CLOSE => return LRESULT(0),
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    };
    PREVIEW_POINTER.with(|heard| heard.set(Some((window, pointer))));
    LRESULT(0)
}

unsafe extern "system" fn overlay_procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    guarded(LRESULT(0), || {
        on_overlay_message(window, message, wparam, lparam)
    })
}

fn on_overlay_message(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_DISPLAYCHANGE => {
            DISPLAY_CHANGED.with(|flag| flag.set(true));
            LRESULT(0)
        }
        WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
            COLOURS_CHANGED.with(|flag| flag.set(true));
            unsafe { DefWindowProcW(window, message, wparam, lparam) }
        }
        WM_CLOSE => {
            CLOSE_REQUESTED.with(|flag| flag.set(true));
            LRESULT(0)
        }
        WM_GETOBJECT => automation::answer(window, wparam, lparam)
            .unwrap_or_else(|| unsafe { DefWindowProcW(window, message, wparam, lparam) }),
        WM_DESTROY => {
            automation::detach(window);
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            MOUSE_LEFT.with(|left| left.set(Some(window)));
            LRESULT(0)
        }
        WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT => match cursor::shown() {
            Some(cursor) => {
                unsafe { SetCursor(Some(cursor)) };
                LRESULT(1)
            }
            None => unsafe { DefWindowProcW(window, message, wparam, lparam) },
        },
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let _ = unsafe { ValidateRect(Some(window), None) };
            LRESULT(0)
        }
        WM_IME_SETCONTEXT
        | WM_IME_STARTCOMPOSITION
        | WM_IME_COMPOSITION
        | WM_IME_ENDCOMPOSITION => ime::answer(window, message, wparam, lparam),
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn either_hotkey_pressed_in_a_menu_is_kept_for_the_runtime_and_taken_once() {
        let press = |id: i32, keys: isize| {
            let id = WPARAM(usize::try_from(id).unwrap());
            on_message(HWND::default(), WM_HOTKEY, id, LPARAM(keys))
        };
        assert!(!hotkey_missed());
        assert_eq!(press(GIF_HOTKEY, 5), LRESULT(0));
        assert!(hotkey_missed());
        assert_eq!(take_missed_gif_hotkey(), Some(LPARAM(5)));
        assert_eq!(take_missed_gif_hotkey(), None);
        assert!(!hotkey_missed());
        assert_eq!(press(HOTKEY, 7), LRESULT(0));
        assert!(hotkey_missed());
        assert_eq!(take_missed_hotkey(), Some(LPARAM(7)));
        assert!(!hotkey_missed());
    }

    #[test]
    fn the_preview_keeps_only_where_the_pointer_went_last_for_the_runtime() {
        let window = HWND::default();
        let leave = || on_preview_message(window, WM_MOUSELEAVE, WPARAM(0), LPARAM(0));
        assert_eq!(take_preview_pointer(), None);
        assert_eq!(leave(), LRESULT(0));
        assert_eq!(leave(), LRESULT(0));
        assert_eq!(take_preview_pointer(), Some((window, Pointer::Gone)));
        assert_eq!(take_preview_pointer(), None);
        assert_eq!(
            on_preview_message(window, WM_CLOSE, WPARAM(0), LPARAM(0)),
            LRESULT(0)
        );
        assert_eq!(take_preview_pointer(), None);
    }

    #[test]
    fn a_leave_an_overlay_hears_is_kept_for_the_runtime_and_taken_once() {
        let leave = || on_overlay_message(HWND::default(), WM_MOUSELEAVE, WPARAM(0), LPARAM(0));
        assert_eq!(take_mouse_left(), None);
        assert_eq!(leave(), LRESULT(0));
        assert_eq!(take_mouse_left(), Some(HWND::default()));
        assert_eq!(take_mouse_left(), None);
        assert_eq!(leave(), LRESULT(0));
        assert_eq!(leave(), LRESULT(0));
        assert_eq!(take_mouse_left(), Some(HWND::default()));
        assert_eq!(take_mouse_left(), None);
    }
}
