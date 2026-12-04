//! The window a click selected in a screenshot: one frame of it taken just after the click, its
//! corners and border taken from that frame into what is copied, saved or pinned and a shadow
//! drawn around what is copied or saved, or the window left as shown without one.

use std::time::{Duration, Instant};

use bediz_core::geometry::{Point, Rect};
use bediz_core::image::Image;
use bediz_core::window_frame::{self, Read, Seen, Settled, Wait};
use bediz_core::window_shadow::{self, Open, Shadow};
use bediz_core::window_shape::{self, Area, Outline};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, SetTimer};
use windows::core::Result;

use super::{Runtime, WINDOW_FRAME_TIMER, WM_WINDOW_FRAME};
use crate::windows::session::{Purpose, Session};
use crate::windows::window_list::{self, Listed};
use crate::windows::window_outline::{self, WindowCapture, WindowFrame};

pub(super) struct Clicked {
    window: Listed,
    outline: Option<Outline>,
    capture: Option<WindowCapture>,
    wait: Wait,
    frame: Option<(Image, Point)>,
    above: Vec<Rect>,
}

impl Clicked {
    fn keep(&mut self, taken: Result<Option<WindowFrame>>, last: bool) -> Option<String> {
        let capture = self.capture.as_ref()?;
        let (waited, set_up) = (capture.elapsed(), capture.set_up().as_millis());
        let shown = window_list::is_shown(self.window.handle);
        let (mut detail, mut kept) = (String::new(), None);
        let read = match taken {
            Err(error) => {
                detail = format!(": {error}");
                Read::Failed
            }
            Ok(None) => Read::Nothing,
            Ok(Some(WindowFrame::Late(composed))) => Read::Late(composed),
            Ok(Some(WindowFrame::InTime { image, composed })) => {
                let (seen, origin) = self.look_at(&image);
                if seen == Seen::OtherSize {
                    let bounds = self.window.rect;
                    detail = format!(
                        ": it is {}x{}, the window {}x{}",
                        image.width(),
                        image.height(),
                        bounds.width(),
                        bounds.height()
                    );
                }
                kept = origin.map(|origin| (image, origin));
                Read::Frame(composed, seen)
            }
        };
        let settled = self.wait.settle(read, shown, waited, last)?;
        self.capture = None;
        let within = window_frame::WITHIN.as_millis();
        let came = match settled {
            Settled::Used(after) => {
                self.frame = kept;
                let (after, cut) = (after.as_millis(), self.cut_note());
                return Some(format!(
                    "a clicked window's own frame came {after} ms after the click, its capture \
                     set up in {set_up} ms{cut}"
                ));
            }
            Settled::Hidden => {
                self.outline = None;
                return Some(
                    "a clicked window was closed or hidden before its own frame came; its \
                     corners are left as shown"
                        .to_owned(),
                );
            }
            Settled::Failed => "could not be read".to_owned(),
            Settled::Moved => "came after the window moved".to_owned(),
            Settled::OtherSize => "is not the window's size".to_owned(),
            Settled::Late(after) => format!("came only {} ms after the click", after.as_millis()),
            Settled::Blank => format!("came only blank within {within} ms"),
            Settled::Missing => format!("did not come within {within} ms"),
        };
        Some(format!(
            "a clicked window's own frame {came}, its capture set up in {set_up} ms; the window \
             is left as shown{detail}"
        ))
    }

    fn cut_note(&self) -> String {
        let (Some((frame, origin)), Some(outline)) = (&self.frame, &self.outline) else {
            return String::new();
        };
        let names = ["top left", "top right", "bottom left", "bottom right"];
        let kept: Vec<&str> = window_shape::cut_corners(frame, *origin, outline)
            .into_iter()
            .zip(names)
            .filter_map(|(cut, name)| (!cut).then_some(name))
            .collect();
        let see_through = window_shape::is_see_through(frame, *origin, outline)
            .then(|| "; it is see-through, so only what lies outside it is cut".to_owned());
        let kept = kept.join(", ");
        let corners = (!kept.is_empty()).then(|| format!("; corners not cut: {kept}"));
        see_through.into_iter().chain(corners).collect()
    }

    fn look_at(&self, frame: &Image) -> (Seen, Option<Point>) {
        let bounds = self.window.rect;
        if window_list::frame_bounds(self.window.handle) != Some(bounds) {
            return (Seen::Moved, None);
        }
        let size = (frame.width(), frame.height());
        let origin = window_outline::window_rect(self.window.handle)
            .and_then(|rect| window_shape::frame_origin(size, bounds, rect));
        match origin {
            None => (Seen::OtherSize, None),
            Some(origin) if window_shape::shows_window(frame, origin, bounds) => {
                (Seen::Window, Some(origin))
            }
            Some(_) => (Seen::Blank, None),
        }
    }
}

impl Runtime {
    pub(super) fn follow_click(&mut self) {
        if let Some(session) = self.session.as_mut() {
            // A press can end where it began, so the frame waits for the selection to settle.
            if session.reshaping() {
                return;
            }
            session.forget_moved_window();
        }
        let wanted = self
            .session
            .as_ref()
            .filter(|session| self.window_transparency && session.purpose() == Purpose::Screenshot)
            .and_then(Session::window);
        let kept = self.clicked.as_ref().map(|clicked| clicked.window);
        match wanted {
            None => self.forget_click(),
            Some(window) if kept == Some(window) => {}
            Some(window) => {
                self.clicked = Some(self.click_window(window));
                self.check_frame_later();
            }
        }
    }

    // On, it is offered only where a frame was taken, since without one it changes nothing.
    pub(super) fn offers_transparency(&self) -> bool {
        if self.window_transparency {
            return self.shapes_window();
        }
        self.session
            .as_ref()
            .filter(|session| session.purpose() == Purpose::Screenshot)
            .and_then(Session::window)
            .is_some_and(|window| window_outline::outline_of(window.handle, window.rect).is_some())
    }

    fn click_window(&self, window: Listed) -> Clicked {
        if !window_list::is_shown(window.handle) {
            self.emit_notes(vec![
                "a clicked window was closed or hidden after the screenshot; its corners are left \
                 as shown"
                    .to_owned(),
            ]);
        }
        let outline = window_outline::outline_of(window.handle, window.rect);
        let moved = window_list::frame_bounds(window.handle) != Some(window.rect);
        let capture = if outline.is_none() {
            None
        } else if moved {
            self.emit_notes(vec![
                "a clicked window moved since the screenshot; it is left as shown".to_owned(),
            ]);
            None
        } else {
            WindowCapture::start(window.handle, self.window.0, WM_WINDOW_FRAME)
                .inspect_err(|error| {
                    self.emit_notes(vec![format!(
                        "a clicked window's own frame could not be captured; it is left as \
                         shown: {error}"
                    )]);
                })
                .ok()
        };
        let above = self.windows.above(window);
        if let (Some(outline), Some(_)) = (outline.as_ref(), capture.as_ref()) {
            self.emit_notes(above_note(&above, outline).into_iter().collect());
        }
        Clicked {
            window,
            outline,
            capture,
            wait: Wait::default(),
            frame: None,
            above: above.iter().map(|part| part.rect).collect(),
        }
    }

    fn capture_waited(&self) -> Option<Duration> {
        let capture = self.clicked.as_ref()?.capture.as_ref()?;
        Some(capture.elapsed())
    }

    fn check_frame_later(&mut self) {
        let Some(left) = self.capture_waited().map(window_frame::left) else {
            self.end_frame_timer();
            return;
        };
        let milliseconds = u32::try_from(left.as_millis()).unwrap_or(u32::MAX).max(1);
        let armed =
            unsafe { SetTimer(Some(self.window.0), WINDOW_FRAME_TIMER, milliseconds, None) } != 0;
        if !armed {
            self.emit_notes(vec![
                "a clicked window's own frame could not be timed; the window is left as shown"
                    .to_owned(),
            ]);
            if let Some(clicked) = self.clicked.as_mut() {
                clicked.capture = None;
            }
        }
    }

    pub(super) fn on_window_frame(&mut self) {
        self.read_window_frame(false);
    }

    // The timer of an earlier click can still come after a later click started its own capture.
    pub(super) fn on_window_frame_due(&mut self) {
        self.end_frame_timer();
        match self.capture_waited().map(window_frame::left) {
            Some(left) if !left.is_zero() => self.check_frame_later(),
            Some(_) => self.read_window_frame(true),
            None => {}
        }
    }

    fn read_window_frame(&mut self, last: bool) {
        let note = self.clicked.as_mut().and_then(|clicked| {
            let taken = clicked.capture.as_ref()?.take();
            clicked.keep(taken, last)
        });
        self.emit_notes(note.into_iter().collect());
        if self.capture_waited().is_none() {
            self.end_frame_timer();
        }
    }

    // Enter can come before the frame, and a menu's loop ignores the timer, so both wait here.
    pub(super) fn settle_window_frame(&mut self) {
        let note = self.clicked.as_mut().and_then(|clicked| {
            loop {
                let taken = clicked.capture.as_ref()?.wait(window_frame::WITHIN);
                if let Some(note) = clicked.keep(taken, false) {
                    break Some(note);
                }
            }
        });
        self.emit_notes(note.into_iter().collect());
        if self.capture_waited().is_none() {
            self.end_frame_timer();
        }
    }

    pub(super) fn forget_click(&mut self) {
        if self.clicked.take().is_some() {
            self.end_frame_timer();
        }
    }

    fn end_frame_timer(&self) {
        let _ = unsafe { KillTimer(Some(self.window.0), WINDOW_FRAME_TIMER) };
    }

    fn shaping(&self) -> Option<(&Clicked, &Outline, &Image, Point)> {
        let clicked = self.clicked.as_ref().filter(|_| self.window_transparency)?;
        let (outline, (frame, origin)) = (clicked.outline.as_ref()?, clicked.frame.as_ref()?);
        let selected = self.session.as_ref().and_then(Session::window);
        (selected == Some(clicked.window)).then_some((clicked, outline, frame, *origin))
    }

    pub(super) fn shapes_window(&self) -> bool {
        self.shaping().is_some()
    }

    pub(super) fn shape_window(&self, mut image: Image, shown: Rect) -> Image {
        let Some((clicked, outline, frame, origin)) = self.shaping() else {
            return image;
        };
        let area = Area {
            shown,
            above: &clicked.above,
        };
        window_shape::take_outline(&mut image, &area, outline, frame, origin);
        image
    }

    // Read before the overlay closes, which forgets the click; a pin keeps its own border instead.
    pub(super) fn shadow(&self, shown: Rect) -> Option<Shadow> {
        let (_, outline, _, _) = self.shaping().filter(|_| self.window_shadow)?;
        let monitors = self
            .scene
            .as_ref()
            .map_or(&[][..], |scene| scene.monitor_rects());
        if !window_shadow::shown_whole(shown, monitors) {
            self.emit_notes(vec![
                "a clicked window lies partly where no monitor shows it; it is left without a \
                 shadow"
                    .to_owned(),
            ]);
            return None;
        }
        Some(Shadow {
            scale: outline.scale,
            open: Open::between(shown, outline.window),
        })
    }

    pub(super) fn cast_shadow(&self, image: Image, shadow: Option<Shadow>) -> Image {
        let Some(shadow) = shadow else {
            return image;
        };
        let started = Instant::now();
        let Some(cast) = window_shadow::cast(&image, shadow) else {
            self.emit_notes(vec![
                "a clicked window's shadow could not be drawn; it is left without one".to_owned(),
            ]);
            return image;
        };
        let took = started.elapsed().as_millis();
        self.emit_notes(vec![format!(
            "a clicked window's shadow drawn in {took} ms, the image {}x{}",
            cast.width(),
            cast.height()
        )]);
        cast
    }

    pub(super) fn window_leaves_alone(&self, area: Rect) -> bool {
        self.shaping()
            .is_none_or(|(_, outline, _, _)| window_shape::leaves_alone(area, outline))
    }
}

fn above_note(above: &[Listed], outline: &Outline) -> Option<String> {
    let parts: Vec<String> = above
        .iter()
        .filter(|part| !window_shape::leaves_alone(part.rect, outline))
        .map(|part| {
            let class = window_list::class_name(part.handle);
            let hidden = if window_list::is_shown(part.handle) {
                ""
            } else {
                ", hidden since"
            };
            let (width, height) = (part.rect.width(), part.rect.height());
            format!("{class} {width}x{height}{hidden}")
        })
        .collect();
    (!parts.is_empty()).then(|| {
        format!(
            "a clicked window's edges lie under windows above it, kept as shown there: {}",
            parts.join("; ")
        )
    })
}
