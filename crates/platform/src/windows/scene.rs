//! Every monitor's overlay with its display and capture, handled as one: capturing, laying an
//! opened picture over the screen, drawing, showing and hiding, reading a selection across
//! monitors, freeing GPU memory and turning input methods on only while a text is typed.

use std::cell::Cell;
use std::time::Instant;

use bediz_core::capture::{Allocation, Pixels};
use bediz_core::geometry::{Point, Rect};
use bediz_core::image::Image;
use bediz_core::measurement::{Memory, MonitorCapture};
use bediz_core::picture;
use windows::Win32::Foundation::{E_FAIL, HINSTANCE, HWND, POINT};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow};
use windows::core::{Error, Result};

use super::capture::Capturer;
use super::clock;
use super::contrast::Colours;
use super::displays::Displays;
use super::foreground::{self, Foreground};
use super::gpu::Gpu;
use super::ime;
use super::marking::Decor;
use super::memory;
use super::overlay::{Overlay, View};
use super::readback;

const GRIP_REACH: f32 = 8.0;
const DRAWN_WITHIN_MILLISECONDS: u32 = 100;

pub struct Scene {
    overlays: Vec<Overlay>,
    capturer: Capturer,
    displays: Displays,
    rects: Vec<Rect>,
    typing: Cell<Option<bool>>,
    kept_out: Vec<bool>,
}

impl Scene {
    pub fn new(
        instance: HINSTANCE,
        allocation: Allocation,
        notes: &mut Vec<String>,
    ) -> Result<Self> {
        let displays = Displays::enumerate(notes)?;
        if displays.monitors.is_empty() {
            return Err(Error::new(E_FAIL, "no monitor is attached to the desktop"));
        }
        let mut overlays = Vec::with_capacity(displays.monitors.len());
        for monitor in &displays.monitors {
            let gpu = gpu(&displays, monitor.gpu)?;
            overlays.push(Overlay::create(
                instance,
                gpu,
                monitor.rect,
                allocation == Allocation::Ahead,
            )?);
        }
        let capturer = Capturer::new(&displays, notes);
        let kept_out = vec![false; overlays.len()];
        let rects = displays
            .monitors
            .iter()
            .map(|monitor| monitor.rect)
            .collect();
        let scene = Self {
            overlays,
            capturer,
            displays,
            rects,
            typing: Cell::new(None),
            kept_out,
        };
        if allocation == Allocation::Ahead {
            scene.warm_up()?;
        }
        Ok(scene)
    }

    pub fn monitor_rects(&self) -> &[Rect] {
        &self.rects
    }

    pub fn reach_at(&self, at: Point) -> i32 {
        (GRIP_REACH * self.scale_at(at)).round() as i32
    }

    pub fn owns(&self, window: HWND) -> bool {
        self.overlays
            .iter()
            .any(|overlay| overlay.window() == window)
    }

    pub fn allow_input_method(&self, typing: bool) {
        if self.typing.replace(Some(typing)) == Some(typing) {
            return;
        }
        for overlay in &self.overlays {
            ime::allow(overlay.window(), typing);
        }
    }

    pub fn announce(&self, text: &str, activity: &str) -> Result<()> {
        let front = unsafe { GetForegroundWindow() };
        let overlay = self
            .overlays
            .iter()
            .find(|overlay| overlay.window() == front)
            .or(self.overlays.first());
        match overlay {
            Some(overlay) => overlay.announce(text, activity),
            None => Ok(()),
        }
    }

    pub fn origin_of(&self, window: HWND) -> Option<Point> {
        self.overlays
            .iter()
            .find(|overlay| overlay.window() == window)
            .map(|overlay| Point::new(overlay.rect().left, overlay.rect().top))
    }

    pub fn allocate(&mut self) -> Result<()> {
        for (overlay, monitor) in self.overlays.iter_mut().zip(&self.displays.monitors) {
            overlay.allocate(gpu(&self.displays, monitor.gpu)?)?;
        }
        Ok(())
    }

    // Allocations become resident on first use; drawing once keeps that cost off the hotkey.
    pub fn warm_up(&self) -> Result<()> {
        for (overlay, monitor) in self.overlays.iter().zip(&self.displays.monitors) {
            overlay.warm_up(gpu(&self.displays, monitor.gpu)?)?;
        }
        Ok(())
    }

    pub fn release(&mut self) -> Result<()> {
        self.capturer.forget_targets();
        let released = every(self.overlays.iter_mut().map(Overlay::release));
        let freed = every(self.displays.gpus.iter().map(Gpu::free_released));
        released.and(freed)
    }

    pub fn trim(&self) -> Result<()> {
        every(self.displays.gpus.iter().map(Gpu::trim))
    }

    // The settled marks' layer can hold the outline of a blur still being made, in these colours.
    pub fn use_colours(&self, colours: Option<&Colours>) {
        for gpu in &self.displays.gpus {
            gpu.use_colours(colours);
        }
        self.overlays.iter().for_each(Overlay::forget_marks);
    }

    pub fn capture(&mut self, notes: &mut Vec<String>) -> Result<Vec<MonitorCapture>> {
        self.capturer.capture(&self.displays, &self.overlays, notes)
    }

    pub fn show_picture(&mut self, picture: &Image, at: Point) -> Result<Rect> {
        let monitor = self
            .rects
            .iter()
            .position(|rect| rect.contains(at))
            .unwrap_or(0);
        let shown = self
            .rects
            .get(monitor)
            .and_then(|room| picture::shown_on(picture.width(), picture.height(), *room))
            .ok_or_else(|| Error::new(E_FAIL, "no monitor has room for the image"))?;
        let (Some(overlay), Some(found)) = (
            self.overlays.get_mut(monitor),
            self.displays.monitors.get(monitor),
        ) else {
            return Err(Error::new(E_FAIL, "the monitor is gone"));
        };
        self.capturer.forget_targets();
        overlay.show_picture(gpu(&self.displays, found.gpu)?, picture, shown)?;
        Ok(shown)
    }

    // The overlay held the picture over the screen, which capture would otherwise keep when unchanged.
    pub fn forget_picture(&mut self) {
        self.overlays.iter_mut().for_each(Overlay::forget_picture);
        self.capturer.forget_targets();
    }

    pub fn reopen_capture(&mut self) {
        self.capturer.reopen();
    }

    pub fn gpu_for(&self, monitor: usize) -> Result<&Gpu> {
        let found = self
            .displays
            .monitors
            .get(monitor)
            .ok_or_else(|| Error::new(E_FAIL, "the monitor is gone"))?;
        gpu(&self.displays, found.gpu)
    }

    pub fn image_of(&self, monitor: usize) -> Option<&ID3D11Texture2D> {
        self.overlays.get(monitor)?.image()
    }

    pub fn begin_recording(&mut self) {
        self.capturer.begin_recording();
    }

    pub fn exclude_from_capture(&mut self, exclude: bool) -> Result<()> {
        let excluded: Vec<Result<()>> = self
            .overlays
            .iter()
            .map(|overlay| overlay.exclude_from_capture(exclude))
            .collect();
        self.kept_out = kept_out_of_capture(&excluded, exclude);
        every(excluded.into_iter())
    }

    pub fn refresh_live(&mut self) -> Result<Vec<usize>> {
        let changed = self.capturer.refresh(&self.displays, &self.overlays)?;
        for &index in &changed {
            if let (Some(overlay), Some(found)) =
                (self.overlays.get(index), self.displays.monitors.get(index))
            {
                overlay.lay_picture(gpu(&self.displays, found.gpu)?);
            }
        }
        Ok(changed)
    }

    pub fn grab(
        &mut self,
        monitor: usize,
        draw: impl FnOnce(&Gpu, &ID3D11Texture2D, Pixels) -> Result<()>,
    ) -> Result<bool> {
        self.capturer
            .grab(&self.displays, &self.overlays, monitor, draw)
    }

    pub fn pointer_apart(&self, monitor: usize) -> bool {
        self.capturer.pointer_apart(monitor)
    }

    pub fn end_recording(&mut self, monitor: usize) {
        self.capturer.end_recording(monitor);
    }

    pub fn refresh_scales(&mut self) -> Result<()> {
        for (overlay, monitor) in self.overlays.iter_mut().zip(&self.displays.monitors) {
            overlay.refresh_scale(gpu(&self.displays, monitor.gpu)?)?;
        }
        Ok(())
    }

    pub fn place(&self) -> Result<()> {
        self.overlays.iter().try_for_each(Overlay::place)
    }

    pub fn draw_all(&self) -> Result<()> {
        for index in 0..self.overlays.len() {
            self.draw_one(index, &View::default(), &Decor::default())?;
        }
        Ok(())
    }

    pub fn wait_for_frames(&self) -> bool {
        let mut in_time = true;
        for overlay in &self.overlays {
            in_time &= overlay.wait_for_frame();
        }
        in_time
    }

    pub fn draw_one(&self, monitor: usize, view: &View, decor: &Decor) -> Result<()> {
        let (Some(overlay), Some(found)) = (
            self.overlays.get(monitor),
            self.displays.monitors.get(monitor),
        ) else {
            return Ok(());
        };
        overlay.draw(gpu(&self.displays, found.gpu)?, view, decor)
    }

    pub fn gpu_near(&self, at: Point) -> Result<&Gpu> {
        let monitor = self
            .rects
            .iter()
            .position(|rect| rect.contains(at))
            .unwrap_or(0);
        self.gpu_for(monitor)
    }

    pub fn scale_at(&self, at: Point) -> f32 {
        self.overlays
            .iter()
            .find(|overlay| overlay.rect().contains(at))
            .map_or(1.0, Overlay::scale)
    }

    pub fn pixel(&self, at: Point) -> Option<[u8; 4]> {
        let (overlay, monitor) = self
            .overlays
            .iter()
            .zip(&self.displays.monitors)
            .find(|(overlay, _)| overlay.rect().contains(at))?;
        overlay.pixel(gpu(&self.displays, monitor.gpu).ok()?, at)
    }

    pub fn uncloak(&mut self, notes: &mut Vec<String>) -> Result<()> {
        let (drawn, asked) = self.wait_until_drawn();
        if let Err(error) = asked {
            notes.push(format!(
                "the overlay showed without waiting for its first frame on a device: {error}"
            ));
        }
        if !drawn {
            notes.push(format!(
                "the overlay's first frame was not drawn within {DRAWN_WITHIN_MILLISECONDS} ms, \
                 so the overlay showed before it"
            ));
        }
        // An overlay kept out never reaches the capture, so no new image would come after it.
        for (monitor, &kept) in self.kept_out.iter().enumerate() {
            if !kept {
                self.capturer.mark_overlay_shown(monitor);
            }
        }
        self.overlays.iter().try_for_each(Overlay::uncloak)
    }

    // A window uncloaked before a busy GPU finished its new frame showed the one before it.
    fn wait_until_drawn(&self) -> (bool, Result<()>) {
        let started = Instant::now();
        let asked: Vec<(&Gpu, Result<()>)> = self
            .displays
            .gpus
            .iter()
            .map(|gpu| (gpu, gpu.signal_when_drawn()))
            .collect();
        let waits = asked
            .iter()
            .filter(|(_, asked)| asked.is_ok())
            .map(|(gpu, _)| move |left| gpu.drawn_within(left));
        let drawn = drawn_within(waits, DRAWN_WITHIN_MILLISECONDS, || {
            u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX)
        });
        (drawn, every(asked.into_iter().map(|(_, asked)| asked)))
    }

    pub fn window_at(&self, at: Point) -> Option<HWND> {
        self.overlays
            .iter()
            .find(|overlay| overlay.rect().contains(at))
            .or_else(|| self.overlays.first())
            .map(Overlay::window)
    }

    pub fn windows(&self) -> Vec<HWND> {
        self.overlays.iter().map(Overlay::window).collect()
    }

    pub fn focus_under_cursor(&self) -> Foreground {
        let mut cursor = POINT::default();
        let point = match unsafe { GetCursorPos(&mut cursor) } {
            Ok(()) => Point::new(cursor.x, cursor.y),
            Err(_) => Point::default(),
        };
        let overlay = self
            .overlays
            .iter()
            .find(|overlay| overlay.rect().contains(point))
            .or_else(|| self.overlays.first());
        match overlay {
            Some(overlay) => foreground::take(overlay.window()),
            None => Foreground::Refused,
        }
    }

    pub fn hide(&mut self) -> Result<()> {
        self.overlays.iter().for_each(Overlay::forget_marks);
        let mut hidden = Ok(());
        for (monitor, overlay) in self.overlays.iter().enumerate() {
            // Read first, so every image Windows makes once this overlay is gone counts as later.
            let at = clock::counter();
            match overlay.hide() {
                Ok(()) => self.capturer.mark_overlay_hidden(monitor, at),
                Err(error) => hidden = hidden.and(Err(error)),
            }
        }
        hidden
    }

    pub fn hold_frames(&mut self) {
        self.capturer.hold_frames();
    }

    pub fn rearm(&mut self) {
        self.capturer.rearm();
    }

    pub fn read(&self, rect: Rect) -> Result<Image> {
        let mut canvas = Image::blank(rect.width(), rect.height())
            .map_err(|error| Error::new(E_FAIL, error.to_string()))?;
        let mut covered = false;
        for (overlay, monitor) in self.overlays.iter().zip(&self.displays.monitors) {
            let Some(part) = rect.intersection(&monitor.rect) else {
                continue;
            };
            let image = overlay
                .image()
                .ok_or_else(|| Error::new(E_FAIL, "the overlay holds no image"))?;
            let pixels = readback::read(
                gpu(&self.displays, monitor.gpu)?,
                image,
                part.translated(-monitor.rect.left, -monitor.rect.top),
            )?;
            let (Ok(x), Ok(y)) = (
                u32::try_from(part.left - rect.left),
                u32::try_from(part.top - rect.top),
            ) else {
                continue;
            };
            canvas.paste_opaque(&pixels, x, y);
            covered = true;
        }
        if covered {
            Ok(canvas)
        } else {
            Err(Error::new(E_FAIL, "the selection is on no monitor"))
        }
    }

    // The overlay shows an opened image over a checker, but its effects are made from it alone.
    pub fn read_picture(&self, rect: Rect) -> Result<Image> {
        let mut canvas = Image::blank(rect.width(), rect.height())
            .map_err(|error| Error::new(E_FAIL, error.to_string()))?;
        let found = self
            .overlays
            .iter()
            .zip(&self.displays.monitors)
            .find(|(overlay, _)| overlay.shows_picture());
        let Some((overlay, monitor)) = found else {
            return Err(Error::new(E_FAIL, "no image is open"));
        };
        let Some((part, pixels)) = overlay.read_picture(gpu(&self.displays, monitor.gpu)?, rect)
        else {
            return Err(Error::new(E_FAIL, "the effect lies past the image"));
        };
        canvas.paste_clipped(&pixels?, part.left - rect.left, part.top - rect.top);
        Ok(canvas)
    }

    pub fn memory(&self) -> Memory {
        memory::measure(self.displays.gpus.iter().map(|gpu| &gpu.adapter))
    }
}

// Each one is tried even after a failure, so one stuck overlay does not keep the others on screen.
fn every(results: impl Iterator<Item = Result<()>>) -> Result<()> {
    let mut all = Ok(());
    for result in results {
        all = all.and(result);
    }
    all
}

fn drawn_within<Wait: FnOnce(u32) -> bool>(
    waits: impl IntoIterator<Item = Wait>,
    within: u32,
    elapsed: impl Fn() -> u32,
) -> bool {
    let mut drawn = true;
    for wait in waits {
        drawn &= wait(within.saturating_sub(elapsed()));
    }
    drawn
}

fn kept_out_of_capture(excluded: &[Result<()>], exclude: bool) -> Vec<bool> {
    excluded
        .iter()
        .map(|result| exclude && result.is_ok())
        .collect()
}

fn gpu(displays: &Displays, index: usize) -> Result<&Gpu> {
    displays
        .gpus
        .get(index)
        .ok_or_else(|| Error::new(E_FAIL, "the monitor has no device"))
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use windows::Win32::Foundation::{E_ACCESSDENIED, E_FAIL};
    use windows::core::Error;

    use super::{drawn_within, every, kept_out_of_capture};

    #[test]
    fn each_device_waits_only_for_what_is_left_of_one_bound() {
        let elapsed = Cell::new(0);
        let given = RefCell::new(Vec::new());
        let device = |takes: u32, drawn: bool| {
            let (elapsed, given) = (&elapsed, &given);
            move |left: u32| {
                given.borrow_mut().push(left);
                elapsed.set(elapsed.get() + takes.min(left));
                drawn
            }
        };
        let clock = || elapsed.get();
        assert!(drawn_within(
            [device(30, true), device(50, true)],
            100,
            clock
        ));
        assert_eq!(given.take(), [100, 70]);
        elapsed.set(0);
        assert!(!drawn_within(
            [device(500, false), device(0, true), device(0, true)],
            100,
            clock
        ));
        assert_eq!(given.take(), [100, 0, 0]);
        elapsed.set(0);
        assert!(!drawn_within(
            [device(10, true), device(20, false)],
            100,
            clock
        ));
        assert_eq!(given.take(), [100, 90]);
        assert!(drawn_within(Vec::<fn(u32) -> bool>::new(), 100, clock));
    }

    #[test]
    fn only_an_overlay_that_could_not_be_kept_out_is_seen_by_the_capture() {
        let excluded = [Ok(()), Err(Error::from(E_ACCESSDENIED)), Ok(())];
        assert_eq!(kept_out_of_capture(&excluded, true), [true, false, true]);
        assert_eq!(kept_out_of_capture(&excluded, false), [false, false, false]);
        assert!(kept_out_of_capture(&[], true).is_empty());
    }

    #[test]
    fn every_overlay_is_tried_and_the_first_failure_is_reported() {
        let tried = Cell::new(0);
        let results = [
            Ok(()),
            Err(Error::from(E_FAIL)),
            Err(Error::from(E_ACCESSDENIED)),
            Ok(()),
        ];
        let outcome = every(results.into_iter().inspect(|_| tried.set(tried.get() + 1)));
        assert_eq!(tried.get(), 4);
        assert_eq!(outcome.map_err(|error| error.code()), Err(E_FAIL));
        assert!(every([Ok(()), Ok(())].into_iter()).is_ok());
    }
}
