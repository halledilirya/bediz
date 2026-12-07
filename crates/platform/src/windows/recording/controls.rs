//! The bar of buttons beside a selection, while marking up, before and during a recording and
//! during a scrolling capture: its window, its place, the clock or size it shows and its buttons.

mod buttons;
pub mod drag;
mod fonts;
mod layout;
pub mod paint;
mod tooltips;

use std::ffi::c_void;

use bediz_core::geometry::{Point, Rect};
use bediz_core::markup::Colour;
use bediz_core::recording;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{HFONT, RDW_ALLCHILDREN, RDW_INVALIDATE, RedrawWindow};
use windows::Win32::System::SystemServices::{SS_CENTER, SS_CENTERIMAGE};
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    BS_OWNERDRAW, CreateWindowExW, GetDlgItem, GetWindowRect, HMENU, HWND_TOPMOST, IsChild,
    SW_HIDE, SW_SHOWNA, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SendMessageW,
    SetWindowDisplayAffinity, SetWindowPos, SetWindowTextW, ShowWindow, WDA_EXCLUDEFROMCAPTURE,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_SETFONT, WS_CHILD, WS_CLIPCHILDREN, WS_EX_LAYOUTRTL,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};
use windows::core::{HSTRING, PCWSTR, Result, w};

use crate::event::MenuTexts;
use crate::windows::monitor::scale_of;
use crate::windows::window_class::{CONTROLS_CLASS, OwnedWindow};
use buttons::Face;
pub use buttons::{Button, Stage};
use fonts::{Font, icon_font, measure, message_font};
use layout::{Content, layout};

const DISTANCE: f32 = 10.0;
const LONGEST_TIME: &str = "00:00";
const WIDEST_SIDE: u32 = 88_888;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Press(Button),
    Close,
}

pub struct Controls {
    window: OwnedWindow,
    time: Option<HWND>,
    toggle: Option<(HWND, HWND)>,
    _font: Font,
    _icons: Option<Font>,
    _tips: Vec<Vec<u16>>,
    stage: Stage,
    dpi: u32,
    width: u32,
    height: u32,
    at: Point,
    work: Rect,
}

impl Controls {
    pub fn create(
        instance: HINSTANCE,
        stage: Stage,
        area: Rect,
        work: Rect,
        dpi: u32,
        texts: &MenuTexts,
        replacing: Option<Rect>,
    ) -> Result<Self> {
        let scale = scale_of(dpi);
        let font = message_font(dpi)?;
        let icons = icon_font(dpi);
        let slots = stage.slots();
        let contents: Vec<Content> = slots
            .iter()
            .map(|slot| content(slot, &font, icons.is_some(), texts))
            .collect();
        let widest_size = texts.selection_size_of(WIDEST_SIDE, WIDEST_SIDE);
        let texts_shown = match stage {
            Stage::Scrolling => vec![widest_size.as_str(), texts.scroll_back.as_str()],
            _ => vec![LONGEST_TIME],
        };
        let time_width = stage
            .shows_text()
            .then(|| measure(&font, &texts_shown).into_iter().max().unwrap_or(0));
        let room = i32::try_from(work.width()).unwrap_or(i32::MAX);
        let layout = layout(scale, time_width, &contents, room);
        let width = u32::try_from(layout.width).unwrap_or(0);
        let height = u32::try_from(layout.height).unwrap_or(0);
        let at = match replacing {
            Some(previous) => recording::controls_replacing(previous, width, height, work),
            None => recording::controls_at(area, work, width, height, pixels(DISTANCE, scale)),
        };
        let title = match stage {
            Stage::Ready => &texts.record,
            Stage::Recording => &texts.recording,
            Stage::Markup | Stage::PictureMarkup => &texts.markup.title,
            Stage::Scrolling => &texts.scroll_capture,
        };
        let mut extended = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        if texts.right_to_left {
            extended |= WS_EX_LAYOUTRTL;
        }
        let window = OwnedWindow(unsafe {
            CreateWindowExW(
                extended,
                CONTROLS_CLASS,
                &HSTRING::from(title.as_str()),
                WS_POPUP | WS_CLIPCHILDREN,
                at.x,
                at.y,
                layout.width,
                layout.height,
                None,
                None,
                Some(instance),
                None,
            )
        }?);
        let time = match layout.time {
            Some(rect) => Some(child(
                instance,
                window.0,
                w!("STATIC"),
                &recording::clock_text(std::time::Duration::ZERO),
                WINDOW_STYLE(SS_CENTER.0 | SS_CENTERIMAGE.0) | WS_VISIBLE,
                rect,
                0,
            )?),
            None => None,
        };
        let owner_drawn = WINDOW_STYLE(BS_OWNERDRAW as u32);
        let mut fonts: Vec<(HWND, HFONT)> = time.map(|time| (time, font.0)).into_iter().collect();
        let mut tools: Vec<(HWND, String)> = Vec::new();
        let mut toggle = None;
        for (slot, rect) in slots.iter().zip(&layout.buttons) {
            let mut sharing = Vec::with_capacity(slot.len());
            for (index, &button) in slot.iter().enumerate() {
                let style = if index == 0 {
                    owner_drawn | WS_VISIBLE
                } else {
                    owner_drawn
                };
                let label = button.label(stage, texts);
                let created = child(
                    instance,
                    window.0,
                    w!("BUTTON"),
                    &label,
                    style,
                    *rect,
                    button.id(),
                )?;
                let chosen = match (button.face(), &icons) {
                    (Face::Glyph(_), Some(icons)) => icons.0,
                    _ => font.0,
                };
                fonts.push((created, chosen));
                if button.face() != Face::Labelled {
                    tools.push((created, label));
                }
                sharing.push(created);
            }
            if let [first, second] = sharing.as_slice() {
                toggle = Some((*first, *second));
            }
        }
        for (control, chosen) in fonts {
            unsafe {
                SendMessageW(
                    control,
                    WM_SETFONT,
                    Some(WPARAM(chosen.0 as usize)),
                    Some(LPARAM(0)),
                )
            };
        }
        unsafe { SetWindowDisplayAffinity(window.0, WDA_EXCLUDEFROMCAPTURE) }?;
        let corner = DWMWCP_ROUND;
        let _ = unsafe {
            DwmSetWindowAttribute(
                window.0,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&corner as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
                size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
            )
        };
        let tools: Vec<(HWND, &str)> = tools
            .iter()
            .map(|(tool, label)| (*tool, label.as_str()))
            .collect();
        let tips =
            tooltips::add(instance, window.0, texts.right_to_left, &tools).unwrap_or_default();
        Ok(Self {
            window,
            time,
            toggle,
            _font: font,
            _icons: icons,
            _tips: tips,
            stage,
            dpi,
            width,
            height,
            at,
            work,
        })
    }

    pub fn window(&self) -> HWND {
        self.window.0
    }

    pub fn stage(&self) -> Stage {
        self.stage
    }

    pub fn suits(&self, stage: Stage, dpi: u32, work: Rect) -> bool {
        self.stage == stage && self.dpi == dpi && self.work.width() == work.width()
    }

    pub fn work(&self) -> Rect {
        self.work
    }

    pub fn moved(&self) -> Option<Rect> {
        self.bounds()
            .filter(|bounds| bounds.left != self.at.x || bounds.top != self.at.y)
    }

    pub fn bounds(&self) -> Option<Rect> {
        let mut bounds = RECT::default();
        unsafe { GetWindowRect(self.window.0, &mut bounds) }.ok()?;
        Some(Rect::new(
            bounds.left,
            bounds.top,
            bounds.right,
            bounds.bottom,
        ))
    }

    pub fn owns(&self, window: HWND) -> bool {
        window == self.window.0 || unsafe { IsChild(self.window.0, window) }.as_bool()
    }

    pub fn reveal(&self) -> Result<()> {
        unsafe {
            SetWindowPos(
                self.window.0,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        }
    }

    pub fn place(&mut self, area: Rect, work: Rect) -> Result<()> {
        let distance = pixels(DISTANCE, scale_of(self.dpi));
        let at = recording::controls_at(area, work, self.width, self.height, distance);
        unsafe {
            SetWindowPos(
                self.window.0,
                Some(HWND_TOPMOST),
                at.x,
                at.y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        }?;
        self.at = at;
        self.work = work;
        Ok(())
    }

    pub fn hide(&self) {
        let _ = unsafe { ShowWindow(self.window.0, SW_HIDE) };
    }

    pub fn show_time(&self, text: &str) -> Result<()> {
        match self.time {
            Some(time) => unsafe { SetWindowTextW(time, &HSTRING::from(text)) },
            None => Ok(()),
        }
    }

    pub fn show_choice(&self, chosen: Option<Button>, colour: Colour) {
        paint::choose(chosen.map(Button::id), colour);
        let _ = unsafe {
            RedrawWindow(
                Some(self.window.0),
                None,
                None,
                RDW_INVALIDATE | RDW_ALLCHILDREN,
            )
        };
    }

    pub fn enable(&self, button: Button, enabled: bool) {
        if let Ok(control) = unsafe { GetDlgItem(Some(self.window.0), i32::from(button.id())) } {
            let _ = unsafe { EnableWindow(control, enabled) };
        }
    }

    pub fn show_toggled(&self, toggled: bool) {
        let Some((first, second)) = self.toggle else {
            return;
        };
        let (shown, hidden) = if toggled {
            (second, first)
        } else {
            (first, second)
        };
        unsafe {
            let _ = ShowWindow(hidden, SW_HIDE);
            let _ = ShowWindow(shown, SW_SHOWNA);
        }
    }
}

fn content(slot: &[Button], font: &Font, icons: bool, texts: &MenuTexts) -> Content {
    let widest = || {
        let labels: Vec<&str> = slot.iter().map(|button| button.text(texts)).collect();
        measure(font, &labels).into_iter().max().unwrap_or(0)
    };
    match slot.first().map(|button| button.face()) {
        Some(Face::Labelled) => Content::Text {
            width: widest(),
            marked: true,
        },
        Some(Face::Glyph(_)) if !icons => Content::Text {
            width: widest(),
            marked: false,
        },
        Some(Face::Square | Face::Glyph(_) | Face::Step | Face::Swatch) | None => Content::Icon,
    }
}

fn child(
    instance: HINSTANCE,
    parent: HWND,
    class: PCWSTR,
    text: &str,
    style: WINDOW_STYLE,
    at: Rect,
    id: u16,
) -> Result<HWND> {
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            &HSTRING::from(text),
            WS_CHILD | style,
            at.left,
            at.top,
            i32::try_from(at.width()).unwrap_or(0),
            i32::try_from(at.height()).unwrap_or(0),
            Some(parent),
            Some(HMENU(usize::from(id) as *mut c_void)),
            Some(instance),
            None,
        )
    }
}

fn pixels(value: f32, scale: f32) -> i32 {
    (value * scale).round() as i32
}
