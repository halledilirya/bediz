//! The label window: a short notice drawn near where it happened, or beside a selection still
//! open, kept out of captures and announced to screen readers.

use bediz_core::geometry::{self, Point, Rect, Side};
use windows::Win32::Foundation::{HINSTANCE, HWND};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_ROUNDED_RECT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, D2D1CreateFactory, ID2D1Factory,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
    DWRITE_FONT_WEIGHT_SEMI_BOLD, DWRITE_MEASURING_MODE_NATURAL,
    DWRITE_READING_DIRECTION_RIGHT_TO_LEFT, DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_METRICS,
    DWriteCreateFactory, IDWriteFactory, IDWriteFontCollection,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, HWND_TOPMOST, IsWindowVisible, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowDisplayAffinity, SetWindowPos, SetWindowTextW, ShowWindow,
    WDA_EXCLUDEFROMCAPTURE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{HSTRING, Result, w};

use super::automation::{Announcer, Role};
use super::contrast::Colours;
use super::layered::Canvas;
use super::monitor::Monitor;
use super::window_class::{LABEL_CLASS, OwnedWindow};
use crate::event::Label;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Over,
    Beside(Option<Rect>),
}

const FONT_SIZE: f32 = 14.0;
const LARGE: f32 = 5.0;
const PADDING_X: f32 = 14.0;
const PADDING_Y: f32 = 9.0;
const RADIUS: f32 = 6.0;
const MAX_TEXT_WIDTH: f32 = 420.0;
const MARGIN: f32 = 8.0;
const TRANSPARENT: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 0.0,
};
const BACKGROUND: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 0.12,
    g: 0.12,
    b: 0.12,
    a: 0.94,
};
const WARNING: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 0.6,
    g: 0.11,
    b: 0.11,
    a: 0.96,
};
const TEXT: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 1.0,
    g: 1.0,
    b: 1.0,
    a: 1.0,
};

pub enum Shown {
    Opened,
    Replaced,
}

pub struct LabelWindow {
    window: OwnedWindow,
    announcer: Announcer,
    d2d: ID2D1Factory,
    text: IDWriteFactory,
}

impl LabelWindow {
    pub fn create(instance: HINSTANCE) -> Result<Self> {
        let window = OwnedWindow(unsafe {
            CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_TOOLWINDOW
                    | WS_EX_NOACTIVATE,
                LABEL_CLASS,
                w!("Bediz"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance),
                None,
            )
        }?);
        let announcer = Announcer::attach(window.0, Role::Label);
        unsafe { SetWindowDisplayAffinity(window.0, WDA_EXCLUDEFROMCAPTURE) }?;
        Ok(Self {
            window,
            announcer,
            d2d: unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }?,
            text: unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }?,
        })
    }

    pub fn is(&self, window: HWND) -> bool {
        self.window.0 == window
    }

    pub fn show(&self, label: &Label, colours: Option<&Colours>) -> Result<Shown> {
        self.draw(label, colours, 1.0, Place::Over)
    }

    pub fn show_large(&self, label: &Label, colours: Option<&Colours>) -> Result<Shown> {
        self.draw(label, colours, LARGE, Place::Over)
    }

    pub fn show_beside(
        &self,
        label: &Label,
        colours: Option<&Colours>,
        clear_of: Option<Rect>,
    ) -> Result<Shown> {
        self.draw(label, colours, 1.0, Place::Beside(clear_of))
    }

    fn draw(
        &self,
        label: &Label,
        colours: Option<&Colours>,
        magnify: f32,
        place: Place,
    ) -> Result<Shown> {
        let center = Point::new(
            label.near.left + i32::try_from(label.near.width() / 2).unwrap_or(0),
            label.near.top + i32::try_from(label.near.height() / 2).unwrap_or(0),
        );
        let monitor = Monitor::at(center);
        let work = monitor
            .work()
            .unwrap_or(Rect::new(center.x, center.y, center.x, center.y));
        let scale = monitor.scale() * magnify;

        let format = unsafe {
            self.text.CreateTextFormat(
                w!("Segoe UI"),
                None::<&IDWriteFontCollection>,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                FONT_SIZE * scale,
                &HSTRING::from(label.language.as_str()),
            )
        }?;
        unsafe { format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER) }?;
        if label.right_to_left {
            unsafe { format.SetReadingDirection(DWRITE_READING_DIRECTION_RIGHT_TO_LEFT) }?;
        }
        let message = label.lines.join("\n");
        let wide: Vec<u16> = message.encode_utf16().collect();
        let layout = unsafe {
            self.text
                .CreateTextLayout(&wide, &format, MAX_TEXT_WIDTH * scale, f32::MAX)
        }?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe { layout.GetMetrics(&mut metrics) }?;
        let (padding_x, padding_y) = (PADDING_X * scale, PADDING_Y * scale);
        let text_width = metrics.width.ceil();
        let width = (text_width + 2.0 * padding_x).ceil() as i32;
        let height = (metrics.height + 2.0 * padding_y).ceil() as i32;
        let margin = (MARGIN * scale).round() as i32;
        let (x, y) = match place {
            Place::Over => (
                (center.x - width / 2)
                    .min(work.right - margin - width)
                    .max(work.left + margin),
                (center.y - height / 2)
                    .min(work.bottom - margin - height)
                    .max(work.top + margin),
            ),
            Place::Beside(clear_of) => {
                let within = Rect::new(
                    work.left + margin,
                    work.top + margin,
                    work.right - margin,
                    work.bottom - margin,
                );
                let size = (width, height);
                let at = geometry::beside(label.near, clear_of, within, size, margin, Side::Above);
                (at.x, at.y)
            }
        };

        let canvas = Canvas::new(width, height)?;
        let target = canvas.target(&self.d2d)?;
        let (background, text) = match colours {
            Some(colours) => (colours.ground, colours.ink),
            None if label.warning => (WARNING, TEXT),
            None => (BACKGROUND, TEXT),
        };
        let fill = unsafe { target.CreateSolidColorBrush(&background, None) }?;
        let ink = unsafe { target.CreateSolidColorBrush(&text, None) }?;
        let radius = RADIUS * scale;
        let whole = D2D_RECT_F {
            left: 0.0,
            top: 0.0,
            right: width as f32,
            bottom: height as f32,
        };
        let text_area = D2D_RECT_F {
            left: (width as f32 - text_width) / 2.0,
            top: padding_y,
            right: (width as f32 + text_width) / 2.0,
            bottom: height as f32 - padding_y,
        };
        unsafe {
            target.BeginDraw();
            // ClearType needs an opaque target; this one has transparent corners.
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            target.Clear(Some(&TRANSPARENT));
            target.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: whole,
                    radiusX: radius,
                    radiusY: radius,
                },
                &fill,
            );
            target.DrawText(
                &wide,
                &format,
                &text_area,
                &ink,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
                DWRITE_MEASURING_MODE_NATURAL,
            );
            target.EndDraw(None, None)?;
        }

        let shown = if unsafe { IsWindowVisible(self.window.0) }.as_bool() {
            Shown::Replaced
        } else {
            Shown::Opened
        };
        unsafe { SetWindowTextW(self.window.0, &HSTRING::from(message.as_str())) }?;
        canvas.put(self.window.0, Point::new(x, y))?;
        unsafe {
            SetWindowPos(
                self.window.0,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
        }
        Ok(shown)
    }

    pub fn announce(&self, label: &Label, shown: Shown) -> Result<()> {
        let text = label.lines.join("\n");
        match shown {
            Shown::Opened => self.announcer.opened(&text, label.warning),
            Shown::Replaced => self.announcer.replaced(&text, label.warning),
        }
    }

    pub fn raise(&self) -> Result<()> {
        if !unsafe { IsWindowVisible(self.window.0) }.as_bool() {
            return Ok(());
        }
        unsafe {
            SetWindowPos(
                self.window.0,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            )
        }
    }

    pub fn hide(&self) -> Result<()> {
        if !unsafe { IsWindowVisible(self.window.0) }.as_bool() {
            return Ok(());
        }
        let _ = unsafe { ShowWindow(self.window.0, SW_HIDE) };
        self.announcer.closed()
    }
}
