//! The preview beside a scrolling capture's area: the whole image shrunk as it grows and, while the
//! pointer is over it, the part under the pointer outlined and shown at full size in a lens, all
//! kept out of capture.

use bediz_core::geometry::{Point, Rect};
use bediz_core::image::Image;
use bediz_core::scroll::Stitch;
use bediz_core::scroll::preview::{self, Place, Side};
use windows::Win32::Foundation::{E_OUTOFMEMORY, HINSTANCE, HWND};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_INTERPOLATION_MODE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_BITMAP_PROPERTIES,
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_ROUNDED_RECT, D2D1CreateFactory, ID2D1Bitmap,
    ID2D1DCRenderTarget, ID2D1Factory, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::UI::HiDpi::GetSystemMetricsForDpi;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, IsWindowVisible, SM_CXVSCROLL, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowDisplayAffinity, SetWindowPos, ShowWindow,
    USER_DEFAULT_SCREEN_DPI, WDA_EXCLUDEFROMCAPTURE, WINDOW_EX_STYLE, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{Error, HSTRING, Result};

use crate::windows::contrast::contrast_colours;
use crate::windows::layered::Canvas;
use crate::windows::monitor::scale_of;
use crate::windows::window_class::{OwnedWindow, PREVIEW_CLASS};

const GAP: f32 = 10.0;
const WIDEST: f32 = 200.0;
const PADDING: f32 = 4.0;
const RADIUS: f32 = 6.0;
const LENS: (f32, f32) = (480.0, 320.0);
const EDGE: f32 = 2.0;
// Inside the area the preview covers the page being scrolled, so it lets it show through.
const FADED: u8 = 128;
const TRANSPARENT: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 0.0,
};
const GROUND: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 0.125,
    g: 0.125,
    b: 0.125,
    a: 1.0,
};
const FRAME: D2D1_COLOR_F = D2D1_COLOR_F {
    r: 0.91,
    g: 0.067,
    b: 0.137,
    a: 1.0,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    Over(Point),
    Gone,
}

struct Drawn {
    panel: Rect,
    canvas: Canvas,
    shown: (u32, u32),
    image: (u32, u32),
}

struct Aim {
    lens: Rect,
    part: Rect,
}

pub struct Preview {
    panel: OwnedWindow,
    marker: OwnedWindow,
    lens: OwnedWindow,
    bar: HWND,
    d2d: ID2D1Factory,
    place: Place,
    scale: f32,
    drawn: Option<Drawn>,
    pointer: Option<Point>,
}

impl Preview {
    pub fn create(
        instance: HINSTANCE,
        (area, work): (Rect, Rect),
        (bar, bounds): (HWND, Option<Rect>),
        dpi: u32,
        title: &str,
        right_to_left: bool,
    ) -> Result<Self> {
        let scale = scale_of(dpi);
        let widest = pixels(WIDEST + 2.0 * PADDING, scale);
        let gap = to_i32(pixels(GAP, scale));
        let scroll_bar = unsafe { GetSystemMetricsForDpi(SM_CXVSCROLL, dpi) };
        let spacing = (gap, scroll_bar);
        let place = preview::place((area, work), bounds, widest, spacing, right_to_left);
        // The marker and the lens let the pointer through, so only the preview hears it.
        let panel = window(instance, WINDOW_EX_STYLE(0), title)?;
        let marker = window(instance, WS_EX_TRANSPARENT, title)?;
        let lens = window(instance, WS_EX_TRANSPARENT, title)?;
        Ok(Self {
            panel,
            marker,
            lens,
            bar,
            d2d: unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }?,
            place,
            scale,
            drawn: None,
            pointer: None,
        })
    }

    pub fn owns(&self, window: HWND) -> bool {
        window == self.panel.0
    }

    pub fn draw(&mut self, stitch: &mut Stitch) -> Result<()> {
        let padding = pixels(PADDING, self.scale).saturating_mul(2);
        let (wide, tall) = self.place.most;
        let room = (wide.saturating_sub(padding), tall.saturating_sub(padding));
        let picture = stitch.preview(room).ok_or_else(|| {
            Error::new(E_OUTOFMEMORY, "no memory was left for the preview's copy")
        })?;
        let image = (stitch.width(), stitch.height());
        let shown = preview::shown(image, room);
        let panel = self.place.panel((
            shown.0.saturating_add(padding),
            shown.1.saturating_add(padding),
        ));
        let canvas = self.paint_panel(&picture, panel, shown)?;
        canvas.put_faded(self.panel.0, corner(panel), self.opacity())?;
        self.show_once(self.panel.0)?;
        self.drawn = Some(Drawn {
            panel,
            canvas,
            shown,
            image,
        });
        self.paint_aim(stitch)
    }

    // Drawing the whole preview again at each move would hold up the capture's timer.
    pub fn point(&mut self, pointer: Pointer, stitch: &Stitch, grown: bool) -> Result<()> {
        let pointer = match pointer {
            Pointer::Over(at) => Some(at),
            Pointer::Gone => None,
        };
        if pointer == self.pointer {
            return Ok(());
        }
        let crossed = pointer.is_some() != self.pointer.is_some();
        self.pointer = pointer;
        if crossed && let Some(drawn) = &self.drawn {
            drawn
                .canvas
                .put_faded(self.panel.0, corner(drawn.panel), self.opacity())?;
        }
        // The image has grown past what the preview shows, so the lens waits for its next draw.
        if grown && pointer.is_some() {
            return Ok(());
        }
        self.paint_aim(stitch)
    }

    pub fn raise(&self) -> Result<()> {
        [&self.panel, &self.marker, &self.lens]
            .into_iter()
            .filter(|window| unsafe { IsWindowVisible(window.0) }.as_bool())
            .try_for_each(|window| self.show(window.0))
    }

    // Right under the bar, so its buttons stay in sight and take their clicks wherever it is.
    fn show(&self, window: HWND) -> Result<()> {
        unsafe {
            SetWindowPos(
                window,
                Some(self.bar),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        }
    }

    fn show_once(&self, window: HWND) -> Result<()> {
        if unsafe { IsWindowVisible(window) }.as_bool() {
            return Ok(());
        }
        self.show(window)
    }

    // High contrast keeps it whole, as fading it would lower the contrast asked for.
    fn opacity(&self) -> u8 {
        let inside = matches!(self.place.side, Side::InsideRight | Side::InsideLeft);
        if inside && self.pointer.is_none() && contrast_colours().is_none() {
            FADED
        } else {
            u8::MAX
        }
    }

    fn aim(&self) -> Option<Aim> {
        let drawn = self.drawn.as_ref()?;
        let pointer = self.pointer?;
        let edge = pixels(EDGE, self.scale).saturating_mul(2);
        let size = (
            pixels(LENS.0, self.scale).min(drawn.image.0),
            pixels(LENS.1, self.scale).min(drawn.image.1),
        );
        let lens = self.place.lens(
            drawn.panel,
            (size.0.saturating_add(edge), size.1.saturating_add(edge)),
            pointer.y,
        )?;
        let padding = to_i32(pixels(PADDING, self.scale));
        let at = Point::new(
            pointer
                .x
                .saturating_sub(drawn.panel.left.saturating_add(padding)),
            pointer
                .y
                .saturating_sub(drawn.panel.top.saturating_add(padding)),
        );
        let inside = (
            lens.width().checked_sub(edge).filter(|width| *width > 0)?,
            lens.height()
                .checked_sub(edge)
                .filter(|height| *height > 0)?,
        );
        Some(Aim {
            lens,
            part: preview::under(at, drawn.shown, drawn.image, inside),
        })
    }

    fn paint_panel(&self, picture: &Image, panel: Rect, shown: (u32, u32)) -> Result<Canvas> {
        let (width, height) = (to_i32(panel.width()), to_i32(panel.height()));
        let canvas = Canvas::new(width, height)?;
        let target = canvas.target(&self.d2d)?;
        let ground = contrast_colours().map_or(GROUND, |colours| colours.ground);
        let fill = unsafe { target.CreateSolidColorBrush(&ground, None) }?;
        let bitmap = bitmap(&target, picture)?;
        let padding = pixels(PADDING, self.scale) as f32;
        let radius = RADIUS * self.scale;
        unsafe {
            target.BeginDraw();
            target.Clear(Some(&TRANSPARENT));
            target.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: 0.0,
                        top: 0.0,
                        right: width as f32,
                        bottom: height as f32,
                    },
                    radiusX: radius,
                    radiusY: radius,
                },
                &fill,
            );
            draw(
                &target,
                &bitmap,
                D2D_RECT_F {
                    left: padding,
                    top: padding,
                    right: padding + shown.0 as f32,
                    bottom: padding + shown.1 as f32,
                },
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
            );
            target.EndDraw(None, None)?;
        }
        Ok(canvas)
    }

    fn paint_aim(&self, stitch: &Stitch) -> Result<()> {
        let aim = self.aim();
        self.paint_marker(aim.as_ref())?;
        self.paint_lens(aim.as_ref(), stitch)
    }

    fn paint_marker(&self, aim: Option<&Aim>) -> Result<()> {
        let (Some(drawn), Some(aim)) = (&self.drawn, aim) else {
            return hide(self.marker.0);
        };
        let padding = pixels(PADDING, self.scale) as f32;
        let across = drawn.shown.0 as f32 / drawn.image.0.max(1) as f32;
        let down = drawn.shown.1 as f32 / drawn.image.1.max(1) as f32;
        let (x, y) = (
            drawn.panel.left as f32 + padding,
            drawn.panel.top as f32 + padding,
        );
        let line = self.scale.round().max(1.0);
        let left = (x + aim.part.left as f32 * across).floor();
        let top = (y + aim.part.top as f32 * down).floor();
        let right = (x + aim.part.right as f32 * across)
            .ceil()
            .max(left + 2.0 * line);
        let bottom = (y + aim.part.bottom as f32 * down)
            .ceil()
            .max(top + 2.0 * line);
        let (width, height) = ((right - left) as i32, (bottom - top) as i32);
        let canvas = Canvas::new(width, height)?;
        let target = canvas.target(&self.d2d)?;
        let mark = contrast_colours().map_or(FRAME, |colours| colours.ink);
        let ink = unsafe { target.CreateSolidColorBrush(&mark, None) }?;
        let half = line / 2.0;
        unsafe {
            target.BeginDraw();
            target.Clear(Some(&TRANSPARENT));
            target.DrawRectangle(
                &D2D_RECT_F {
                    left: half,
                    top: half,
                    right: width as f32 - half,
                    bottom: height as f32 - half,
                },
                &ink,
                line,
                None::<&ID2D1StrokeStyle>,
            );
            target.EndDraw(None, None)?;
        }
        canvas.put(self.marker.0, Point::new(left as i32, top as i32))?;
        self.show_once(self.marker.0)
    }

    fn paint_lens(&self, aim: Option<&Aim>, stitch: &Stitch) -> Result<()> {
        let Some((aim, seen)) = aim.and_then(|aim| Some((aim, stitch.part(aim.part)?))) else {
            return hide(self.lens.0);
        };
        let (width, height) = (to_i32(aim.lens.width()), to_i32(aim.lens.height()));
        let canvas = Canvas::new(width, height)?;
        let target = canvas.target(&self.d2d)?;
        let bitmap = bitmap(&target, &seen)?;
        let edge = pixels(EDGE, self.scale) as f32;
        let mark = contrast_colours().map_or(FRAME, |colours| colours.ink);
        let inside = D2D_RECT_F {
            left: edge,
            top: edge,
            right: edge + seen.width() as f32,
            bottom: edge + seen.height() as f32,
        };
        unsafe {
            target.BeginDraw();
            target.Clear(Some(&mark));
            draw(
                &target,
                &bitmap,
                inside,
                D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
            );
            target.EndDraw(None, None)?;
        }
        canvas.put(self.lens.0, corner(aim.lens))?;
        self.show_once(self.lens.0)
    }
}

fn window(instance: HINSTANCE, extended: WINDOW_EX_STYLE, title: &str) -> Result<OwnedWindow> {
    let window = OwnedWindow(unsafe {
        CreateWindowExW(
            extended | WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PREVIEW_CLASS,
            &HSTRING::from(title),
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
    unsafe { SetWindowDisplayAffinity(window.0, WDA_EXCLUDEFROMCAPTURE) }?;
    Ok(window)
}

// The image is the screen's, which has no transparency of its own.
fn bitmap(target: &ID2D1DCRenderTarget, image: &Image) -> Result<ID2D1Bitmap> {
    let dpi = USER_DEFAULT_SCREEN_DPI as f32;
    unsafe {
        target.CreateBitmap(
            D2D_SIZE_U {
                width: image.width(),
                height: image.height(),
            },
            Some(image.bgra().as_ptr().cast()),
            image.width().saturating_mul(4),
            &D2D1_BITMAP_PROPERTIES {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_IGNORE,
                },
                dpiX: dpi,
                dpiY: dpi,
            },
        )
    }
}

fn draw(
    target: &ID2D1DCRenderTarget,
    bitmap: &ID2D1Bitmap,
    at: D2D_RECT_F,
    interpolation: D2D1_BITMAP_INTERPOLATION_MODE,
) {
    unsafe { target.DrawBitmap(bitmap, Some(&at), 1.0, interpolation, None) };
}

fn hide(window: HWND) -> Result<()> {
    if unsafe { IsWindowVisible(window) }.as_bool() {
        let _ = unsafe { ShowWindow(window, SW_HIDE) };
    }
    Ok(())
}

fn corner(rect: Rect) -> Point {
    Point::new(rect.left, rect.top)
}

fn pixels(value: f32, scale: f32) -> u32 {
    (value * scale).round().max(0.0) as u32
}

fn to_i32(length: u32) -> i32 {
    i32::try_from(length).unwrap_or(i32::MAX)
}
