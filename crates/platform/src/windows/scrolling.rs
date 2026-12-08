//! A scrolling capture of an area of one monitor: the frame, bar and preview around it while the
//! user scrolls, and each new image of the screen cut out at full size, read back and joined.

pub mod preview;
mod tally;

use std::time::{Duration, Instant};

use bediz_core::geometry::Rect;
use bediz_core::image::Image;
use bediz_core::scroll::{ScrollStop, Step, Stitch};
use windows::Win32::Foundation::{E_FAIL, HANDLE, HINSTANCE, HWND};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows::core::{Error, Result};

use super::foreground;
use super::monitor::scale_of;
use super::recording::border::{Border, Line};
use super::recording::controls::{Controls, Stage};
use super::recording::ring::Ring;
use super::recording::scaler::Scaler;
use super::recording::{Timer, monitor_metrics};
use super::scene::Scene;
use crate::event::MenuTexts;
use preview::{Pointer, Preview};
use tally::Tally;

// Up to 60 frames a second, so the page moves little from one to the next and stays followed.
const INTERVAL: Duration = Duration::from_millis(17);
// An app may draw a scrolling page only every second or third tick, so rest takes more ticks.
const QUIET_TICKS: u32 = 3;
// One frame caught mid-repaint is no reason to tell the user to scroll back.
const MISS_SHOWN_AFTER: Duration = Duration::from_millis(100);
// Hiding the overlay makes a new image at once, so none taken or read back by then is a fault.
const FIRST_FRAME_WITHIN: Duration = Duration::from_secs(1);
// Drawn on the thread that joins the frames, so not at every frame they come at.
const PREVIEW_EVERY: Duration = Duration::from_millis(100);

pub struct Request<'a> {
    pub instance: HINSTANCE,
    pub previous: HWND,
    pub monitor: usize,
    pub monitor_rect: Rect,
    pub area: Rect,
    pub texts: &'a MenuTexts,
    pub first_capture: Duration,
    pub most_pixels: u64,
}

pub enum Next {
    Going,
    Stop(ScrollStop),
    Failed(Error),
}

pub struct Scrolling {
    monitor: usize,
    area: Rect,
    previous: HWND,
    scaler: Scaler,
    ring: Ring,
    timer: Timer,
    border: Border,
    controls: Controls,
    preview: Option<Preview>,
    grown: bool,
    previewed: Option<Instant>,
    texts: MenuTexts,
    shown: String,
    started: Instant,
    first_frame_due: Duration,
    first_sent: Option<Instant>,
    revealed: bool,
    missed: Option<Instant>,
    quiet: u32,
    stitch: Option<Stitch>,
    frozen: Option<Image>,
    most_pixels: u64,
    tally: Tally,
}

impl Scrolling {
    // Read while the overlay still holds it, for a capture ended before its first live frame.
    pub fn start(scene: &mut Scene, request: &Request, notes: &mut Vec<String>) -> Result<Self> {
        let area = request.area;
        let frozen = scene.read(area).ok();
        let (scaler, ring) = {
            let gpu = scene.gpu_for(request.monitor)?;
            let relative = area.translated(-request.monitor_rect.left, -request.monitor_rect.top);
            let scaler = Scaler::new(&gpu.device, relative, area.width(), area.height())?;
            let ring = Ring::new(gpu, area.width(), area.height())?;
            (scaler, ring)
        };
        let (dpi, work) = monitor_metrics(area);
        let border = Border::create(
            request.instance,
            area,
            request.monitor_rect,
            scale_of(dpi),
            Line::Solid,
        )?;
        let controls = Controls::create(
            request.instance,
            Stage::Scrolling,
            area,
            work,
            dpi,
            request.texts,
            None,
        )?;
        let shown = request.texts.selection_size_of(area.width(), area.height());
        controls.show_time(&shown)?;
        let preview = Preview::create(
            request.instance,
            (area, work),
            (controls.window(), controls.bounds()),
            dpi,
            &request.texts.scroll_capture,
            request.texts.right_to_left,
        )
        .inspect_err(|error| {
            notes.push(format!(
                "the scrolling capture goes on without a preview, which could not be made: {error}"
            ));
        })
        .ok();
        let timer = Timer::start(request.first_capture, INTERVAL)?;
        scene.begin_recording();
        Ok(Self {
            monitor: request.monitor,
            area,
            previous: request.previous,
            scaler,
            ring,
            timer,
            border,
            controls,
            preview,
            grown: false,
            previewed: None,
            texts: request.texts.clone(),
            shown,
            started: Instant::now(),
            first_frame_due: request.first_capture.saturating_add(FIRST_FRAME_WITHIN),
            first_sent: None,
            revealed: false,
            missed: None,
            quiet: 0,
            stitch: None,
            frozen,
            most_pixels: request.most_pixels,
            tally: Tally::default(),
        })
    }

    pub fn timer(&self) -> HANDLE {
        self.timer.handle()
    }

    pub fn area(&self) -> Rect {
        self.area
    }

    // A frame made while the overlay was still going away is not fresh, so none of it shows.
    pub fn tick(&mut self, scene: &mut Scene, notes: &mut Vec<String>) -> Next {
        let scaler = &self.scaler;
        match scene.grab(self.monitor, |gpu, frame, pixels| {
            scaler.draw(&gpu.context, frame, pixels)
        }) {
            Ok(true) => {
                self.quiet = 0;
                if let Ok(gpu) = scene.gpu_for(self.monitor) {
                    let at = self.started.elapsed();
                    self.ring
                        .submit(&gpu.context, self.scaler.target(), at, None);
                    self.first_sent.get_or_insert_with(Instant::now);
                }
            }
            Ok(false) => self.quiet = self.quiet.saturating_add(1),
            Err(error) => {
                notes.push(format!(
                    "the scrolling capture stopped; the screen could not be captured: {error}"
                ));
                return Next::Stop(ScrollStop::Display);
            }
        }
        let next = self.collect(scene, false, notes);
        if !matches!(next, Next::Going) {
            return next;
        }
        // Told only once no read-back is pending, so the rest never comes before the last move.
        if self.quiet >= QUIET_TICKS
            && !self.ring.waiting()
            && let Some(stitch) = self.stitch.as_mut()
        {
            stitch.rested(self.started.elapsed());
        }
        // A first frame sent late, as after a stalled tick, still gets its time to be read back.
        let out_of_time = self
            .first_sent
            .is_none_or(|sent| sent.elapsed() >= FIRST_FRAME_WITHIN);
        if self.stitch.is_none() && self.started.elapsed() >= self.first_frame_due && out_of_time {
            return Next::Failed(Error::new(
                E_FAIL,
                "no image of the screen was read in time after the overlay hid",
            ));
        }
        if !self.revealed && self.stitch.is_some() {
            self.revealed = true;
            if let Err(error) = self.reveal() {
                return Next::Failed(error);
            }
        }
        self.refresh(notes);
        self.tell();
        Next::Going
    }

    // The frame and bar wait for the first live frame, so the page is not scrolled before it.
    pub fn reveal(&self) -> Result<()> {
        if !self.revealed {
            return Ok(());
        }
        self.border.reveal()?;
        self.controls.reveal()?;
        self.preview.as_ref().map_or(Ok(()), Preview::raise)
    }

    pub fn repaint(&mut self, notes: &mut Vec<String>) {
        let (Some(preview), Some(stitch)) = (self.preview.as_mut(), self.stitch.as_mut()) else {
            return;
        };
        if self.revealed
            && let Err(error) = preview.draw(stitch)
        {
            self.drop_preview(&error, notes);
        }
    }

    pub fn point(&mut self, window: HWND, pointer: Pointer, notes: &mut Vec<String>) {
        let (Some(preview), Some(stitch)) = (self.preview.as_mut(), self.stitch.as_ref()) else {
            return;
        };
        if preview.owns(window)
            && let Err(error) = preview.point(pointer, stitch, self.grown)
        {
            self.drop_preview(&error, notes);
        }
    }

    pub fn finish(
        mut self,
        scene: Option<&mut Scene>,
        keep: bool,
        notes: &mut Vec<String>,
    ) -> (Option<Image>, Rect, Option<ScrollStop>) {
        let mut image = None;
        let mut ended = None;
        if let Some(scene) = scene {
            // Ended before the frame and bar showed, the frozen selection goes at once, unwaited.
            if keep
                && self.revealed
                && let Next::Stop(stop) = self.collect(scene, true, notes)
            {
                notes.push(format!(
                    "the last frames of the scrolling capture were not joined: {stop}"
                ));
                ended = Some(stop);
            }
            scene.end_recording(self.monitor);
        }
        if keep && let Some(stitch) = self.stitch.take() {
            let size = (stitch.width(), stitch.height());
            image = stitch.finish();
            if image.is_none() {
                notes.push(format!(
                    "the scrolling capture of {}x{} could not be put together; no memory was left",
                    size.0, size.1
                ));
            }
        } else if keep {
            notes.push(
                "the scrolling capture ended before its first live frame; the selection stands in"
                    .to_owned(),
            );
            image = self.frozen.take();
        }
        notes.push(self.tally.summary(self.area, image.as_ref()));
        (image, self.close(), ended)
    }

    // A click on a button may have made the bar the foreground; it goes back to the scrolled app.
    fn close(self) -> Rect {
        let focused = unsafe { GetForegroundWindow() } == self.controls.window();
        let Self {
            area,
            previous,
            border,
            controls,
            preview,
            ..
        } = self;
        drop(preview);
        drop(controls);
        drop(border);
        if focused {
            foreground::give_back(previous);
        }
        area
    }

    fn collect(&mut self, scene: &Scene, wait: bool, notes: &mut Vec<String>) -> Next {
        let Ok(gpu) = scene.gpu_for(self.monitor) else {
            return Next::Stop(ScrollStop::Display);
        };
        let frames = match self.ring.collect(&gpu.context, wait) {
            Ok(frames) => frames,
            Err(error) => {
                notes.push(format!(
                    "a frame of the scrolling capture could not be read back: {error}"
                ));
                return Next::Stop(ScrollStop::Display);
            }
        };
        for (image, at, _) in frames {
            if let Next::Stop(stop) = self.join(image, at) {
                return Next::Stop(stop);
            }
        }
        Next::Going
    }

    fn join(&mut self, image: Image, at: Duration) -> Next {
        let Some(stitch) = self.stitch.as_mut() else {
            self.stitch = Stitch::new(image, at, self.most_pixels);
            return match self.stitch {
                Some(_) => {
                    self.frozen = None;
                    self.grown = true;
                    Next::Going
                }
                None => Next::Stop(ScrollStop::Memory),
            };
        };
        let started = Instant::now();
        let step = stitch.push(image, at);
        self.tally.count(step, started.elapsed());
        match step {
            Step::Grew { .. } => {
                self.missed = None;
                self.grown = true;
            }
            Step::Still | Step::Back { .. } => self.missed = None,
            Step::Unsure { .. } | Step::Lost { .. } | Step::NoSeam { .. } => {
                self.missed.get_or_insert_with(Instant::now);
            }
            Step::Full => return Next::Stop(ScrollStop::Longest),
            Step::NoMemory => return Next::Stop(ScrollStop::Memory),
            Step::Unfit => return Next::Stop(ScrollStop::Display),
        }
        Next::Going
    }

    fn refresh(&mut self, notes: &mut Vec<String>) {
        let due = self
            .previewed
            .is_none_or(|drawn| drawn.elapsed() >= PREVIEW_EVERY);
        if !self.revealed || !self.grown || !due {
            return;
        }
        let (Some(preview), Some(stitch)) = (self.preview.as_mut(), self.stitch.as_mut()) else {
            return;
        };
        self.grown = false;
        self.previewed = Some(Instant::now());
        if let Err(error) = preview.draw(stitch) {
            self.drop_preview(&error, notes);
        }
    }

    fn drop_preview(&mut self, error: &Error, notes: &mut Vec<String>) {
        self.preview = None;
        notes.push(format!(
            "the scrolling capture goes on without its preview, which could not be drawn: {error}"
        ));
    }

    // A miss is told even when the screen then stays still and brings no frame to settle it.
    fn tell(&mut self) {
        let missing = self
            .missed
            .is_some_and(|missed| missed.elapsed() >= MISS_SHOWN_AFTER);
        let text = if missing {
            self.texts.scroll_back.clone()
        } else {
            let height = self
                .stitch
                .as_ref()
                .map_or(self.area.height(), Stitch::height);
            self.texts.selection_size_of(self.area.width(), height)
        };
        self.show(text);
    }

    fn show(&mut self, text: String) {
        if text != self.shown && self.controls.show_time(&text).is_ok() {
            self.shown = text;
        }
    }
}
