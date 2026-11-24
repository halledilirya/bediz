//! Tooltips that name the actions a pin's button unfolds, kept out of captures.

use std::cell::RefCell;

use bediz_core::geometry::Rect;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::UI::Controls::{
    ICC_BAR_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, TOOLTIPS_CLASSW, TTF_RTLREADING,
    TTF_SUBCLASS, TTM_ADDTOOLW, TTM_NEWTOOLRECTW, TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CW_USEDEFAULT, CreateWindowExW, SendMessageW, SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE,
    WINDOW_STYLE, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{PCWSTR, PWSTR, Result};

use crate::windows::window_class::OwnedWindow;

pub struct Tips {
    tip: OwnedWindow,
    owner: HWND,
    placed: RefCell<Vec<Rect>>,
    _texts: Vec<Vec<u16>>,
}

impl Tips {
    pub fn create(
        instance: HINSTANCE,
        owner: HWND,
        right_to_left: bool,
        names: &[String],
    ) -> Result<Self> {
        let classes = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES,
        };
        let _ = unsafe { InitCommonControlsEx(&classes) };
        let tip = OwnedWindow(unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST,
                TOOLTIPS_CLASSW,
                PCWSTR::null(),
                WS_POPUP | WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX),
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                Some(owner),
                None,
                Some(instance),
                None,
            )
        }?);
        unsafe { SetWindowDisplayAffinity(tip.0, WDA_EXCLUDEFROMCAPTURE) }?;
        let mut flags = TTF_SUBCLASS;
        if right_to_left {
            flags |= TTF_RTLREADING;
        }
        let mut texts = Vec::with_capacity(names.len());
        for (id, name) in names.iter().enumerate() {
            let mut wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            let mut info = TTTOOLINFOW {
                cbSize: size_of::<TTTOOLINFOW>() as u32,
                uFlags: flags,
                hwnd: owner,
                uId: id,
                lpszText: PWSTR(wide.as_mut_ptr()),
                ..Default::default()
            };
            send(tip.0, TTM_ADDTOOLW, &mut info);
            texts.push(wide);
        }
        Ok(Self {
            tip,
            owner,
            placed: RefCell::new(Vec::new()),
            _texts: texts,
        })
    }

    pub fn place(&self, rects: &[Rect]) {
        if *self.placed.borrow() == rects {
            return;
        }
        for (id, at) in rects.iter().enumerate() {
            let mut info = TTTOOLINFOW {
                cbSize: size_of::<TTTOOLINFOW>() as u32,
                hwnd: self.owner,
                uId: id,
                rect: RECT {
                    left: at.left,
                    top: at.top,
                    right: at.right,
                    bottom: at.bottom,
                },
                ..Default::default()
            };
            send(self.tip.0, TTM_NEWTOOLRECTW, &mut info);
        }
        *self.placed.borrow_mut() = rects.to_vec();
    }
}

fn send(tip: HWND, message: u32, info: &mut TTTOOLINFOW) {
    unsafe {
        SendMessageW(
            tip,
            message,
            Some(WPARAM(0)),
            Some(LPARAM(info as *mut TTTOOLINFOW as isize)),
        )
    };
}
