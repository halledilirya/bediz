//! A pin's button and the actions it unfolds: one small window of its own just off the pin, drawn
//! in software, kept out of captures and never activated, the timers the actions unfold and turn
//! into a checkmark by, and that checkmark.

use std::cell::RefCell;
use std::time::Duration;

use bediz_core::geometry::{Point, Rect, length};
use bediz_core::pin::button::{FAINT, Look, SIDE, UNFOLD_FRAME_MS};
use windows::Win32::Foundation::{HINSTANCE, HWND};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Factory, ID2D1RenderTarget,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_NORMAL, DWRITE_MEASURING_MODE_NATURAL, DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection,
    IDWriteTextFormat,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, KillTimer, SW_HIDE, SW_SHOWNOACTIVATE, SetTimer, SetWindowDisplayAffinity,
    ShowWindow, WDA_EXCLUDEFROMCAPTURE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{BOOL, PCWSTR, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

use crate::windows::contrast::{self, Colours};
use crate::windows::layered::{self, Canvas};
use crate::windows::window_class::{OwnedWindow, PIN_BUTTON_CLASS};

const UNFOLD_TIMER: usize = 1;
pub const CHECK_TIMER: usize = 2;
const RADIUS: f32 = 6.0;
const ICON: f32 = 16.0;
const CHECKMARK: u16 = 0xE73E;
const FADED_SCALE: f32 = 0.75;
const ICON_FACES: [PCWSTR; 2] = [w!("Segoe Fluent Icons"), w!("Segoe MDL2 Assets")];
// A layered window lets the pointer through where it is fully clear, so the gaps keep a trace.
const TRACE: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 2.0 / 255.0,
};
const GROUND: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 0.12,
    g: 0.12,
    b: 0.12,
    a: 0.94,
};
const POINTED: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 0.25,
    g: 0.25,
    b: 0.25,
    a: 0.96,
};
const EDGE: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 1.0,
    g: 1.0,
    b: 1.0,
    a: 0.35,
};
const INK: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 1.0,
    g: 1.0,
    b: 1.0,
    a: 1.0,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Heard {
    Moved(Point),
    Left,
    Pressed(Point),
    Released(Point),
    Lost,
    Menu,
    Step,
    Checkmark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Resting,
    Pointed,
    Pressed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chip {
    pub at: Rect,
    pub glyph: u16,
    pub state: State,
    pub checked: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Drawn {
    look: Look,
    size: (u32, u32),
    chips: Vec<Chip>,
}

pub struct Button {
    window: OwnedWindow,
    d2d: ID2D1Factory,
    text: IDWriteFactory,
    face: PCWSTR,
    shown: RefCell<Option<(Point, Drawn)>>,
}

impl Button {
    pub fn create(instance: HINSTANCE, pin: HWND) -> Result<Self> {
        let window = OwnedWindow(unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                PIN_BUTTON_CLASS,
                w!(""),
                WS_POPUP,
                0,
                0,
                0,
                0,
                Some(pin),
                None,
                Some(instance),
                None,
            )
        }?);
        // The button is no part of what was pinned, so it stays out of captures whatever pins do.
        unsafe { SetWindowDisplayAffinity(window.0, WDA_EXCLUDEFROMCAPTURE) }?;
        let text: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }?;
        let face = icon_face(&text);
        Ok(Self {
            window,
            d2d: unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }?,
            text,
            face,
            shown: RefCell::new(None),
        })
    }

    pub fn window(&self) -> HWND {
        self.window.0
    }

    pub fn start_unfolding(&self) -> bool {
        let started = unsafe { SetTimer(Some(self.window.0), UNFOLD_TIMER, UNFOLD_FRAME_MS, None) };
        started != 0
    }

    pub fn stop_unfolding(&self) {
        let _ = unsafe { KillTimer(Some(self.window.0), UNFOLD_TIMER) };
    }

    pub fn check_in(&self, after: Option<Duration>) -> bool {
        let Some(after) = after else {
            let _ = unsafe { KillTimer(Some(self.window.0), CHECK_TIMER) };
            return true;
        };
        let millis = u32::try_from(after.as_millis()).unwrap_or(u32::MAX);
        unsafe { SetTimer(Some(self.window.0), CHECK_TIMER, millis, None) != 0 }
    }

    pub fn show(&self, look: Look, window: Rect, chips: &[Chip]) -> Result<()> {
        let corner = Point::new(window.left, window.top);
        let drawn = Drawn {
            look,
            size: (window.width(), window.height()),
            chips: chips
                .iter()
                .map(|chip| Chip {
                    at: chip.at.translated(-corner.x, -corner.y),
                    ..*chip
                })
                .collect(),
        };
        let (visible, moved) = match self.shown.borrow().as_ref() {
            Some((at, before)) => (true, (*before == drawn).then_some(*at != corner)),
            None => (false, None),
        };
        match moved {
            Some(false) => return Ok(()),
            Some(true) => layered::move_to(self.window.0, corner)?,
            None => self.draw(&drawn, corner)?,
        }
        if !visible {
            let _ = unsafe { ShowWindow(self.window.0, SW_SHOWNOACTIVATE) };
        }
        *self.shown.borrow_mut() = Some((corner, drawn));
        Ok(())
    }

    pub fn hide(&self) {
        if self.shown.borrow_mut().take().is_some() {
            let _ = unsafe { ShowWindow(self.window.0, SW_HIDE) };
        }
    }

    pub fn repaint(&self) -> Result<()> {
        let shown = self.shown.borrow().clone();
        match shown {
            Some((corner, drawn)) => self.draw(&drawn, corner),
            None => Ok(()),
        }
    }

    fn draw(&self, drawn: &Drawn, corner: Point) -> Result<()> {
        let (width, height) = drawn.size;
        let canvas = Canvas::new(length(width), length(height))?;
        let target = canvas.target(&self.d2d)?;
        let fade = if drawn.look == Look::Faint {
            FAINT
        } else {
            1.0
        };
        let high_contrast = contrast::contrast_colours();
        let unit = drawn
            .chips
            .first()
            .map_or(1.0, |chip| chip.at.width() as f32 / SIDE);
        let format = self.icon_format(unit)?;
        unsafe {
            target.BeginDraw();
            // ClearType needs an opaque target; this one is clear around the chips.
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            target.Clear(Some(&TRACE));
        }
        for chip in &drawn.chips {
            draw_chip(&target, &format, chip, fade, high_contrast)?;
        }
        unsafe { target.EndDraw(None, None) }?;
        canvas.put(self.window.0, corner)
    }

    fn icon_format(&self, unit: f32) -> Result<IDWriteTextFormat> {
        let format = unsafe {
            self.text.CreateTextFormat(
                self.face,
                None::<&IDWriteFontCollection>,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                ICON * unit,
                w!("en-us"),
            )
        }?;
        unsafe { format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER) }?;
        unsafe { format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER) }?;
        Ok(format)
    }
}

fn draw_chip(
    target: &ID2D1RenderTarget,
    format: &IDWriteTextFormat,
    chip: &Chip,
    fade: f32,
    high_contrast: Option<Colours>,
) -> Result<()> {
    let unit = chip.at.width() as f32 / SIDE;
    let line = unit.round().max(1.0);
    let (ground, edge, ink) = colours(chip.state, high_contrast);
    let fill = brush(target, ground, fade)?;
    let outline = brush(target, edge, fade)?;
    let inset = line / 2.0;
    let rect = D2D_RECT_F {
        left: chip.at.left as f32 + inset,
        top: chip.at.top as f32 + inset,
        right: chip.at.right as f32 - inset,
        bottom: chip.at.bottom as f32 - inset,
    };
    let rounded = D2D1_ROUNDED_RECT {
        rect,
        radiusX: RADIUS * unit,
        radiusY: RADIUS * unit,
    };
    unsafe {
        target.FillRoundedRectangle(&rounded, &fill);
        target.DrawRoundedRectangle(&rounded, &outline, line, None);
    }
    let checked = f32::from(chip.checked.min(100)) / 100.0;
    let icon = Icon {
        format,
        rect: &rect,
        ink,
    };
    icon.draw(target, chip.glyph, fade * (1.0 - checked), 1.0 - checked)?;
    if checked > 0.0 {
        icon.draw(target, CHECKMARK, fade * checked, checked)?;
    }
    Ok(())
}

struct Icon<'a> {
    format: &'a IDWriteTextFormat,
    rect: &'a D2D_RECT_F,
    ink: D2D1_COLOR_F,
}

impl Icon<'_> {
    fn draw(&self, target: &ID2D1RenderTarget, glyph: u16, opacity: f32, grown: f32) -> Result<()> {
        let paint = brush(target, self.ink, opacity)?;
        let scale = FADED_SCALE + (1.0 - FADED_SCALE) * grown;
        let centre = Vector2 {
            X: (self.rect.left + self.rect.right) / 2.0,
            Y: (self.rect.top + self.rect.bottom) / 2.0,
        };
        unsafe {
            target.SetTransform(&Matrix3x2::scale_around(scale, scale, centre));
            target.DrawText(
                &[glyph],
                self.format,
                self.rect,
                &paint,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
            target.SetTransform(&Matrix3x2::identity());
        }
        Ok(())
    }
}

fn brush(
    target: &ID2D1RenderTarget,
    colour: D2D1_COLOR_F,
    opacity: f32,
) -> Result<ID2D1SolidColorBrush> {
    let faded = D2D1_COLOR_F {
        a: colour.a * opacity,
        ..colour
    };
    unsafe { target.CreateSolidColorBrush(&faded, None) }
}

// Windows 11 has Fluent Icons; MDL2 Assets, with the same code points, is there since Windows 10.
fn icon_face(text: &IDWriteFactory) -> PCWSTR {
    let [fluent, assets] = ICON_FACES;
    let mut fonts = None;
    if unsafe { text.GetSystemFontCollection(&mut fonts, false) }.is_err() {
        return assets;
    }
    let (mut index, mut exists) = (0, BOOL::default());
    let found = fonts.is_some_and(|fonts| {
        unsafe { fonts.FindFamilyName(fluent, &mut index, &mut exists) }.is_ok() && exists.as_bool()
    });
    if found { fluent } else { assets }
}

fn colours(
    state: State,
    high_contrast: Option<Colours>,
) -> (D2D1_COLOR_F, D2D1_COLOR_F, D2D1_COLOR_F) {
    match (high_contrast, state) {
        (Some(Colours { ink, ground }), State::Resting) => (ground, ink, ink),
        (Some(Colours { ink, ground }), _) => (ink, ink, ground),
        (None, State::Resting) => (GROUND, EDGE, INK),
        (None, State::Pointed) => (POINTED, EDGE, INK),
        (None, State::Pressed) => (contrast::highlight(), EDGE, INK),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const YELLOW: D2D1_COLOR_F = D2D1_COLOR_F {
        r: 1.0,
        g: 1.0,
        b: 0.0,
        a: 1.0,
    };
    const BLACK: D2D1_COLOR_F = D2D1_COLOR_F {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    };

    #[test]
    fn high_contrast_draws_the_chips_in_its_colours_and_swaps_them_when_pointed_or_pressed() {
        let system = || {
            Some(Colours {
                ink: YELLOW,
                ground: BLACK,
            })
        };
        assert_eq!(colours(State::Resting, system()), (BLACK, YELLOW, YELLOW));
        assert_eq!(colours(State::Pointed, system()), (YELLOW, YELLOW, BLACK));
        assert_eq!(colours(State::Pressed, system()), (YELLOW, YELLOW, BLACK));
        assert_eq!(colours(State::Resting, None), (GROUND, EDGE, INK));
        assert_eq!(colours(State::Pointed, None), (POINTED, EDGE, INK));
    }

    #[test]
    fn the_gaps_keep_just_enough_alpha_to_be_hit_and_not_be_seen() {
        let stored = (TRACE.a * 255.0).round();
        assert!((1.0..=2.0).contains(&stored));
    }
}
