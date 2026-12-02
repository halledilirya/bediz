//! Desktop Duplication of one monitor: acquiring and releasing its frames, reopening it when lost,
//! and reporting whether the pointer is kept apart from the image.

use std::time::Instant;

use bediz_core::capture::Pixels;
use windows::Win32::Foundation::{E_FAIL, E_POINTER};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_TEXTURE2D_DESC, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_INVALID_CALL, DXGI_ERROR_WAIT_TIMEOUT,
    DXGI_OUTDUPL_FRAME_INFO, IDXGIOutput, IDXGIOutput5, IDXGIOutputDuplication, IDXGIResource,
};
use windows::core::{Error, Interface, Result};

use super::copy_texture;
use super::scrgb::Converter;
use super::white_level::{DeviceName, WhiteLevels};

const FIRST_FRAME_MILLISECONDS: u32 = 500;
const REARM_MILLISECONDS: u32 = 50;
// A busy GPU was seen to bring the image the overlay made due later than one refresh period.
const AFTER_OVERLAY_MILLISECONDS: u32 = 250;

pub struct Duplicator {
    output: IDXGIOutput5,
    device: ID3D11Device,
    name: DeviceName,
    duplication: Option<IDXGIOutputDuplication>,
    held: Option<ID3D11Texture2D>,
    holding: bool,
    has_image: bool,
    target_holds_image: bool,
    overlay: OverlayTrace,
    pointer: PointerReport,
    pixels: Pixels,
    converter: Option<Converter>,
    refresh_milliseconds: u32,
}

// Until this duplication reports the pointer apart, the image may already hold it.
#[derive(Default)]
struct PointerReport {
    apart: bool,
}

// Once shown, the overlay is in every image Windows made before it began to hide again.
#[derive(Default)]
struct OverlayTrace {
    shown: bool,
    hidden_at: i64,
}

impl Duplicator {
    pub fn open(output: &IDXGIOutput, device: &ID3D11Device) -> Result<Self> {
        let mut duplicator = Self {
            output: output.cast()?,
            device: device.clone(),
            name: unsafe { output.GetDesc() }?.DeviceName,
            duplication: None,
            held: None,
            holding: false,
            has_image: false,
            target_holds_image: false,
            overlay: OverlayTrace::default(),
            pointer: PointerReport::default(),
            pixels: Pixels::Bgra8,
            converter: None,
            refresh_milliseconds: refresh_period(0, 0),
        };
        duplicator.reopen()?;
        Ok(duplicator)
    }

    pub fn begin(
        &mut self,
        context: &ID3D11DeviceContext,
        target: &ID3D11Texture2D,
        levels: &mut WhiteLevels,
    ) -> Result<()> {
        if self.has_image && self.held.is_some() {
            self.present(context, target, levels)?;
        }
        self.release()
    }

    // Every monitor's frame arrives while the first is waited for, so the waits overlap, not add up.
    pub fn finish(
        &mut self,
        begun: Result<()>,
        begun_at: Instant,
        context: &ID3D11DeviceContext,
        target: &ID3D11Texture2D,
        levels: &mut WhiteLevels,
    ) -> Result<(bool, Pixels)> {
        match begun.and_then(|()| self.wait_for_image(begun_at)) {
            Ok(true) => self
                .present(context, target, levels)
                .map(|pixels| (true, pixels)),
            Ok(false) if self.has_image && self.target_holds_image => Ok((false, self.pixels)),
            Ok(false) => Err(no_image()),
            Err(error) if is_lost(&error) => {
                self.reopen()?;
                self.present(context, target, levels)
                    .map(|pixels| (true, pixels))
            }
            Err(error) => Err(error),
        }
    }

    // A frame that only moved the pointer or may still show the overlay does not end the wait.
    fn wait_for_image(&mut self, since: Instant) -> Result<bool> {
        let longest = self.overlay.longest_wait(self.refresh_milliseconds);
        loop {
            let left = longest.saturating_sub(elapsed_milliseconds(since));
            let fresh = self.acquire(left)?;
            if fresh || !self.holding || !self.overlay.shown {
                return Ok(fresh);
            }
            self.release()?;
            if left == 0 {
                return Ok(false);
            }
        }
    }

    pub fn rearm(&mut self) {
        if self.overlay.may_hold(self.holding) && self.acquire(REARM_MILLISECONDS).is_err() {
            self.reopen_quietly();
        }
    }

    // Not held, against Microsoft's advice: a frame held until the next tick makes that tick miss its update.
    pub fn next(
        &mut self,
        context: &ID3D11DeviceContext,
        target: Option<&ID3D11Texture2D>,
        levels: &mut WhiteLevels,
        draw: impl FnOnce(&ID3D11Texture2D, Pixels) -> Result<()>,
    ) -> Result<bool> {
        if let Some(target) = target
            && self.has_image
            && self.held.is_some()
            && !self.target_holds_image
        {
            self.present(context, target, levels)?;
        }
        self.release()?;
        let drawn = self.draw_fresh(context, target, levels, draw);
        let released = self.release();
        drawn.and_then(|drawn| released.map(|()| drawn))
    }

    fn draw_fresh(
        &mut self,
        context: &ID3D11DeviceContext,
        target: Option<&ID3D11Texture2D>,
        levels: &mut WhiteLevels,
        draw: impl FnOnce(&ID3D11Texture2D, Pixels) -> Result<()>,
    ) -> Result<bool> {
        if !self.acquire(0)? {
            return Ok(false);
        }
        let Some(frame) = self.held.clone() else {
            return Ok(false);
        };
        let pixels = match (target, format(&frame)) {
            (Some(target), _) => self.present(context, target, levels)?,
            (None, DXGI_FORMAT_B8G8R8A8_UNORM) => Pixels::Bgra8,
            (None, DXGI_FORMAT_R16G16B16A16_FLOAT) => levels.pixels(&self.name)?,
            (None, other) => {
                return Err(Error::new(
                    E_FAIL,
                    format!("the desktop image came in format {}", other.0),
                ));
            }
        };
        draw(&frame, pixels).map(|()| true)
    }

    pub fn refresh(
        &mut self,
        context: &ID3D11DeviceContext,
        target: &ID3D11Texture2D,
        levels: &mut WhiteLevels,
    ) -> Result<bool> {
        self.release()?;
        let fresh = match self.acquire(0) {
            Ok(fresh) => fresh,
            Err(error) if is_lost(&error) => {
                self.reopen_quietly();
                return Ok(false);
            }
            Err(error) => return Err(error),
        };
        if fresh {
            self.present(context, target, levels)?;
        }
        self.release().map(|()| fresh)
    }

    // Opened again, a duplication was seen to bring no image while the desktop stayed still, so it is the last resort.
    pub fn settle(&mut self) {
        self.hold(Instant::now());
        if !(self.has_image && (self.holding || self.target_holds_image)) {
            self.reopen_quietly();
        }
    }

    // While no frame is held, Windows copies every desktop update into the duplication.
    pub fn hold(&mut self, since: Instant) {
        if self.overlay.may_hold(self.holding) {
            let left = self
                .refresh_milliseconds
                .saturating_sub(elapsed_milliseconds(since));
            let _ = self.acquire(left);
        }
    }

    pub fn mark_overlay_shown(&mut self) {
        self.overlay.show();
    }

    pub fn mark_overlay_hidden(&mut self, at: i64) {
        self.overlay.hide(at);
    }

    pub fn awaits_image(&self) -> bool {
        self.overlay.shown
    }

    pub fn reopen_quietly(&mut self) {
        let _ = self.reopen();
    }

    pub fn forget_target(&mut self) {
        self.target_holds_image = false;
    }

    pub fn pointer_apart(&self) -> bool {
        self.pointer.apart
    }

    fn present(
        &mut self,
        context: &ID3D11DeviceContext,
        target: &ID3D11Texture2D,
        levels: &mut WhiteLevels,
    ) -> Result<Pixels> {
        let frame = match (&self.held, self.has_image) {
            (Some(held), true) => held.clone(),
            _ => return Err(no_image()),
        };
        self.pixels = match format(&frame) {
            DXGI_FORMAT_B8G8R8A8_UNORM => {
                copy_texture(context, target, &frame)?;
                Pixels::Bgra8
            }
            DXGI_FORMAT_R16G16B16A16_FLOAT => {
                let pixels = levels.pixels(&self.name)?;
                self.converter()?
                    .convert(context, target, &frame, pixels.scale())?;
                pixels
            }
            other => {
                return Err(Error::new(
                    E_FAIL,
                    format!("the desktop image came in format {}", other.0),
                ));
            }
        };
        self.target_holds_image = true;
        Ok(self.pixels)
    }

    fn converter(&mut self) -> Result<&Converter> {
        let converter = match self.converter.take() {
            Some(converter) => converter,
            None => Converter::new(&self.device)?,
        };
        Ok(self.converter.insert(converter))
    }

    fn reopen(&mut self) -> Result<()> {
        self.held = None;
        self.holding = false;
        self.has_image = false;
        self.pointer = PointerReport::default();
        self.duplication = None;
        // A driver refusing the float format must not cost the monitor its duplication.
        let duplicate =
            |formats: &[_]| unsafe { self.output.DuplicateOutput1(&self.device, 0, formats) };
        let duplication = duplicate(&[DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_B8G8R8A8_UNORM])
            .or_else(|_| duplicate(&[DXGI_FORMAT_B8G8R8A8_UNORM]))?;
        let description = unsafe { duplication.GetDesc() };
        let rate = description.ModeDesc.RefreshRate;
        self.refresh_milliseconds = refresh_period(rate.Numerator, rate.Denominator);
        self.duplication = Some(duplication);
        self.acquire(FIRST_FRAME_MILLISECONDS)?;
        let linear = self
            .held
            .as_ref()
            .is_some_and(|held| format(held) == DXGI_FORMAT_R16G16B16A16_FLOAT);
        if linear {
            self.converter()?;
        }
        Ok(())
    }

    fn acquire(&mut self, timeout: u32) -> Result<bool> {
        let Some(duplication) = &self.duplication else {
            return Err(DXGI_ERROR_INVALID_CALL.into());
        };
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource: Option<IDXGIResource> = None;
        match unsafe { duplication.AcquireNextFrame(timeout, &mut info, &mut resource) } {
            Ok(()) => {
                self.holding = true;
                let resource = resource.ok_or_else(|| Error::from(E_POINTER))?;
                self.held = Some(resource.cast()?);
                self.pointer.update(&info);
                let fresh = self.overlay.image(info.LastPresentTime);
                self.has_image |= fresh;
                self.target_holds_image &= !fresh;
                Ok(fresh)
            }
            Err(error) if error.code() == DXGI_ERROR_WAIT_TIMEOUT => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn release(&mut self) -> Result<()> {
        self.held = None;
        if std::mem::take(&mut self.holding)
            && let Some(duplication) = &self.duplication
        {
            unsafe { duplication.ReleaseFrame() }?;
        }
        Ok(())
    }
}

fn format(texture: &ID3D11Texture2D) -> DXGI_FORMAT {
    let mut description = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut description) };
    description.Format
}

impl PointerReport {
    // The pointer is reported only with a mouse update, and as not visible when the image already holds it.
    fn update(&mut self, info: &DXGI_OUTDUPL_FRAME_INFO) {
        if info.LastMouseUpdateTime != 0 {
            self.apart = info.PointerPosition.Visible.as_bool();
        }
    }
}

impl OverlayTrace {
    fn show(&mut self) {
        self.shown = true;
        self.hidden_at = i64::MAX;
    }

    fn hide(&mut self, at: i64) {
        self.hidden_at = at;
    }

    fn image(&mut self, present_time: i64) -> bool {
        self.shown &= present_time <= self.hidden_at;
        present_time != 0 && !self.shown
    }

    fn longest_wait(&self, refresh_milliseconds: u32) -> u32 {
        if self.shown {
            AFTER_OVERLAY_MILLISECONDS
        } else {
            refresh_milliseconds
        }
    }

    fn may_hold(&self, holding: bool) -> bool {
        !holding && !self.shown
    }
}

fn elapsed_milliseconds(since: Instant) -> u32 {
    u32::try_from(since.elapsed().as_millis()).unwrap_or(u32::MAX)
}

fn no_image() -> Error {
    Error::new(E_POINTER, "the duplication has no desktop image yet")
}

fn is_lost(error: &Error) -> bool {
    error.code() == DXGI_ERROR_ACCESS_LOST || error.code() == DXGI_ERROR_INVALID_CALL
}

fn refresh_period(numerator: u32, denominator: u32) -> u32 {
    if numerator == 0 || denominator == 0 {
        return 17;
    }
    let milliseconds = (u64::from(denominator) * 1000).div_ceil(u64::from(numerator));
    u32::try_from(milliseconds).unwrap_or(u32::MAX).clamp(4, 34)
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::Dxgi::{DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTDUPL_POINTER_POSITION};

    use super::{AFTER_OVERLAY_MILLISECONDS, OverlayTrace, PointerReport, refresh_period};

    fn frame(present: i64, mouse_update: i64, visible: bool) -> DXGI_OUTDUPL_FRAME_INFO {
        DXGI_OUTDUPL_FRAME_INFO {
            LastPresentTime: present,
            LastMouseUpdateTime: mouse_update,
            PointerPosition: DXGI_OUTDUPL_POINTER_POSITION {
                Visible: visible.into(),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn a_duplication_holds_the_pointer_in_its_image_until_it_reports_it_apart() {
        let mut report = PointerReport::default();
        assert!(!report.apart);
        report.update(&frame(5, 0, true));
        assert!(!report.apart);
        report.update(&frame(0, 6, true));
        assert!(report.apart);
        report.update(&frame(7, 0, false));
        assert!(report.apart);
        report.update(&frame(8, 8, false));
        assert!(!report.apart);
        report.update(&frame(0, 9, true));
        assert!(report.apart);
    }

    #[test]
    fn a_reopened_duplication_forgets_the_last_report() {
        let mut report = PointerReport::default();
        report.update(&frame(1, 1, true));
        assert!(report.apart);
        report = PointerReport::default();
        report.update(&frame(2, 0, true));
        assert!(!report.apart);
    }

    #[test]
    fn an_image_windows_made_before_the_overlay_was_hidden_does_not_stand_for_the_screen() {
        let mut trace = OverlayTrace::default();
        assert!(trace.image(5));
        assert!(!trace.image(0));
        trace.show();
        assert!(!trace.image(10));
        trace.hide(20);
        assert!(!trace.image(15));
        assert!(!trace.image(0));
        assert!(!trace.image(20));
        assert!(trace.image(25));
        assert!(trace.image(26));
    }

    #[test]
    fn no_frame_is_held_until_an_image_made_after_the_overlay_was_hidden_comes() {
        let mut trace = OverlayTrace::default();
        assert!(trace.may_hold(false));
        assert!(!trace.may_hold(true));
        trace.show();
        trace.hide(100);
        assert!(!trace.may_hold(false));
        trace.image(90);
        assert!(!trace.may_hold(false));
        trace.image(0);
        assert!(!trace.may_hold(false));
        trace.image(110);
        assert!(trace.may_hold(false));
        assert!(!trace.may_hold(true));
    }

    #[test]
    fn the_image_the_overlay_made_due_is_waited_for_longer_than_a_refresh_period() {
        let mut trace = OverlayTrace::default();
        assert_eq!(trace.longest_wait(17), 17);
        trace.show();
        assert_eq!(trace.longest_wait(17), AFTER_OVERLAY_MILLISECONDS);
        assert!(AFTER_OVERLAY_MILLISECONDS > refresh_period(24, 1));
        trace.hide(100);
        trace.image(90);
        assert_eq!(trace.longest_wait(7), AFTER_OVERLAY_MILLISECONDS);
        trace.image(110);
        assert_eq!(trace.longest_wait(7), 7);
    }

    #[test]
    fn each_monitor_counts_from_the_moment_its_own_overlay_began_to_hide() {
        let (mut first, mut second) = (OverlayTrace::default(), OverlayTrace::default());
        first.show();
        second.show();
        first.hide(10);
        assert!(first.image(15));
        second.hide(20);
        assert!(!second.image(15));
        assert!(second.image(25));
    }

    #[test]
    fn an_overlay_that_could_not_be_hidden_leaves_no_image_standing_for_the_screen() {
        let mut trace = OverlayTrace::default();
        trace.show();
        assert!(!trace.image(1_000_000_000_000));
        assert!(!trace.may_hold(false));
        assert_eq!(trace.longest_wait(7), AFTER_OVERLAY_MILLISECONDS);
    }

    #[test]
    fn an_overlay_shown_again_waits_for_its_own_hiding() {
        let mut trace = OverlayTrace::default();
        trace.show();
        trace.hide(100);
        assert!(trace.image(110));
        trace.show();
        assert!(!trace.image(120));
        trace.hide(130);
        assert!(!trace.image(125));
        assert!(trace.image(140));
    }

    #[test]
    fn refresh_period_rounds_up_and_stays_in_range() {
        assert_eq!(refresh_period(60, 1), 17);
        assert_eq!(refresh_period(59_940, 1_000), 17);
        assert_eq!(refresh_period(144, 1), 7);
        assert_eq!(refresh_period(500, 1), 4);
        assert_eq!(refresh_period(24, 1), 34);
        assert_eq!(refresh_period(0, 1), 17);
        assert_eq!(refresh_period(60, 0), 17);
    }
}
