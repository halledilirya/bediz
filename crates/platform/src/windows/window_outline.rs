//! What Windows draws around a clicked window: how wide its border is and the scale it is shown at,
//! and one frame of the window itself from Windows.Graphics.Capture, for its corners and border,
//! and when that frame was made.

use std::ffi::c_void;
use std::time::{Duration, Instant};

use bediz_core::geometry::Rect;
use bediz_core::image::Image;
use bediz_core::window_frame;
use bediz_core::window_shape::Outline;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{E_FAIL, E_POINTER, HMODULE, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11CreateDevice,
    ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dwm::{DWMWA_VISIBLE_FRAME_BORDER_THICKNESS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Dxgi::{DXGI_ERROR_WAS_STILL_DRAWING, IDXGIAdapter, IDXGIDevice};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsZoomed, PostMessageW};
use windows::core::{Error, IInspectable, Interface, Result, factory};

use super::clock::{Clock, Tick};
use super::gpu;
use super::monitor::Monitor;
use super::readback;
use super::window_list;

const POLL: Duration = Duration::from_millis(5);
const READ_POLL: Duration = Duration::from_millis(1);
// The frame is read on the thread that takes the keys, so a busy GPU is waited for only so long.
const READ_WITHIN: Duration = Duration::from_millis(50);

// A maximized window is neither rounded nor bordered, so it is left as the screen showed it.
pub fn outline_of(window: HWND, bounds: Rect) -> Option<Outline> {
    if !window_list::is_shown(window) || unsafe { IsZoomed(window) }.as_bool() {
        return None;
    }
    Some(Outline {
        window: bounds,
        border: border_of(window),
        scale: Monitor::of(window).scale(),
    })
}

pub fn window_rect(window: HWND) -> Option<Rect> {
    let mut rect = RECT::default();
    unsafe { GetWindowRect(window, &mut rect) }.ok()?;
    Some(Rect::new(rect.left, rect.top, rect.right, rect.bottom))
}

fn border_of(window: HWND) -> u32 {
    let mut thickness = 0u32;
    let read = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_VISIBLE_FRAME_BORDER_THICKNESS,
            (&mut thickness as *mut u32).cast(),
            size_of::<u32>() as u32,
        )
    };
    if read.is_ok() { thickness } else { 1 }
}

pub enum WindowFrame {
    InTime { image: Image, composed: Duration },
    Late(Duration),
}

pub struct WindowCapture {
    context: ID3D11DeviceContext,
    device: ID3D11Device,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    arrived: i64,
    started: Instant,
    set_up: Duration,
    clock: Clock,
    start: Tick,
}

impl WindowCapture {
    pub fn start(window: HWND, notify: HWND, message: u32) -> Result<Self> {
        let (started, clock) = (Instant::now(), Clock::new());
        let start = clock.now();
        if !GraphicsCaptureSession::IsSupported()? {
            return Err(Error::new(
                E_FAIL,
                "Windows.Graphics.Capture is not supported",
            ));
        }
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(window) }?;
        let (device, context) = device()?;
        let dxgi: IDXGIDevice = device.cast()?;
        let direct3d: IDirect3DDevice =
            unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }?.cast()?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            &direct3d,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            1,
            item.Size()?,
        )?;
        let target = notify.0 as isize;
        let handler =
            TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |_, _| {
                let target = HWND(target as *mut c_void);
                let _ = unsafe { PostMessageW(Some(target), message, WPARAM(0), LPARAM(0)) };
                Ok(())
            });
        let arrived = pool.FrameArrived(&handler)?;
        let session = pool.CreateCaptureSession(&item)?;
        let _ = session.SetIsCursorCaptureEnabled(false);
        let _ = session.SetIsBorderRequired(false);
        session.StartCapture()?;
        Ok(Self {
            context,
            device,
            pool,
            session,
            arrived,
            started,
            set_up: started.elapsed(),
            clock,
            start,
        })
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    pub fn set_up(&self) -> Duration {
        self.set_up
    }

    pub fn wait(&self, within: Duration) -> Result<Option<WindowFrame>> {
        loop {
            if let Some(frame) = self.take()? {
                return Ok(Some(frame));
            }
            let left = within.saturating_sub(self.started.elapsed());
            if left.is_zero() {
                return Ok(None);
            }
            std::thread::sleep(POLL.min(left));
        }
    }

    pub fn take(&self) -> Result<Option<WindowFrame>> {
        let frame = match self.pool.TryGetNextFrame() {
            Ok(frame) => frame,
            Err(error) if error.code().is_ok() => return Ok(None),
            Err(error) => return Err(error),
        };
        let stamped = frame
            .SystemRelativeTime()
            .ok()
            .and_then(|time| self.clock.span_since(self.start, time.Duration));
        let composed = window_frame::composed(stamped, self.started.elapsed());
        if window_frame::is_late(composed) {
            let _ = frame.Close();
            return Ok(Some(WindowFrame::Late(composed)));
        }
        let content = frame.ContentSize()?;
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        let texture: ID3D11Texture2D = unsafe { access.GetInterface() }?;
        let read = self.read(&texture, (content.Width, content.Height));
        let _ = frame.Close();
        read.map(|image| Some(WindowFrame::InTime { image, composed }))
    }

    fn read(&self, texture: &ID3D11Texture2D, (width, height): (i32, i32)) -> Result<Image> {
        let mut description = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut description) };
        let width = u32::try_from(width).unwrap_or(0).min(description.Width);
        let height = u32::try_from(height).unwrap_or(0).min(description.Height);
        if width == 0 || height == 0 {
            return Err(Error::new(E_FAIL, "the window's frame is empty"));
        }
        let staging = gpu::staging_texture(&self.device, width, height)?;
        let region = D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: width,
            bottom: height,
            back: 1,
        };
        unsafe {
            self.context
                .CopySubresourceRegion(&staging, 0, 0, 0, 0, texture, 0, Some(&region));
            self.context.Flush();
        }
        let mapped = self.mapped(&staging)?;
        let image = readback::mapped_image(&mapped, width, height);
        unsafe { self.context.Unmap(&staging, 0) };
        image
    }

    fn mapped(&self, staging: &ID3D11Texture2D) -> Result<D3D11_MAPPED_SUBRESOURCE> {
        let (begun, flags) = (Instant::now(), D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32);
        let map = || {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            let result = unsafe {
                self.context
                    .Map(staging, 0, D3D11_MAP_READ, flags, Some(&mut mapped))
            };
            match result {
                Ok(()) => Ok(Some(mapped)),
                Err(error) if error.code() == DXGI_ERROR_WAS_STILL_DRAWING => Ok(None),
                Err(error) => Err(error),
            }
        };
        within_budget(|| begun.elapsed(), std::thread::sleep, map)?
            .ok_or_else(|| Error::from(DXGI_ERROR_WAS_STILL_DRAWING))
    }
}

// No try starts past the budget, even after a sleep the scheduler stretched beyond it.
fn within_budget<T>(
    elapsed: impl Fn() -> Duration,
    mut sleep: impl FnMut(Duration),
    mut try_once: impl FnMut() -> Result<Option<T>>,
) -> Result<Option<T>> {
    loop {
        if let Some(done) = try_once()? {
            return Ok(Some(done));
        }
        let left = READ_WITHIN.saturating_sub(elapsed());
        if left.is_zero() {
            return Ok(None);
        }
        sleep(READ_POLL.min(left));
        if elapsed() >= READ_WITHIN {
            return Ok(None);
        }
    }
}

impl Drop for WindowCapture {
    fn drop(&mut self) {
        let _ = self.pool.RemoveFrameArrived(self.arrived);
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

// A device of its own, since the frame pool's thread works on it while this one reads frames back.
fn device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let mut device = None;
    let mut context = None;
    unsafe {
        D3D11CreateDevice(
            None::<&IDXGIAdapter>,
            D3D_DRIVER_TYPE_HARDWARE,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
    }?;
    let device: ID3D11Device = device.ok_or_else(|| Error::from(E_POINTER))?;
    let context: ID3D11DeviceContext = context.ok_or_else(|| Error::from(E_POINTER))?;
    let protected: ID3D11Multithread = context.cast()?;
    let _ = unsafe { protected.SetMultithreadProtected(true) };
    Ok((device, context))
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    const NEVER: Duration = Duration::from_secs(1);

    fn polled(
        start: Duration,
        ready_from: Duration,
        overslept: Duration,
    ) -> (Option<Duration>, Vec<Duration>) {
        let now = Cell::new(start);
        let mut asked = Vec::new();
        let read = within_budget(
            || now.get(),
            |sleep| {
                asked.push(sleep);
                now.set(now.get() + sleep + overslept);
            },
            || Ok((now.get() >= ready_from).then(|| now.get())),
        );
        (read.unwrap(), asked)
    }

    #[test]
    fn a_copy_ready_within_the_budget_is_taken() {
        let ms = Duration::from_millis;
        assert_eq!(polled(ms(0), ms(0), ms(0)), (Some(ms(0)), vec![]));
        assert_eq!(polled(ms(0), ms(3), ms(0)), (Some(ms(3)), vec![ms(1); 3]));
    }

    #[test]
    fn no_try_starts_after_a_sleep_that_ran_past_the_budget() {
        let ms = Duration::from_millis;
        assert_eq!(polled(ms(49), ms(50), ms(5)), (None, vec![ms(1)]));
    }

    #[test]
    fn a_sleep_asks_for_no_more_than_the_budget_left() {
        let left = Duration::from_micros(500);
        let start = READ_WITHIN - left;
        assert_eq!(polled(start, NEVER, Duration::ZERO), (None, vec![left]));
    }

    #[test]
    fn a_failed_try_ends_the_polling_at_once() {
        let failed = || Err::<Option<()>, Error>(Error::from(E_FAIL));
        assert!(within_budget(|| Duration::ZERO, |_| {}, failed).is_err());
    }
}
