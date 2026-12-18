//! Windows Graphics Capture for single windows, including windows composed by the GPU.
//!
//! - Every request is one-shot: create the session, take its first frame, close everything. No
//!   session outlives a request, so the OS capture border only flashes while Aeris reads.
//! - The yellow capture border is never turned off: it is a visible capture indicator.
//! - The cursor is not captured, as with GDI and Desktop Duplication.
//! - The OS leaves out windows marked WDA_EXCLUDEFROMCAPTURE and blacks out protected content;
//!   Aeris never works around either (and `Capturer::window` refuses excluded windows first).
//! - The pixels cover the window's visible frame (DWM extended frame bounds), read before and
//!   after the capture: a window that moved meanwhile is captured again, once.
//! - Any failure, a missing frame or a size that does not match the frame falls back to
//!   PrintWindow.

use std::time::{Duration, Instant};

use aeris_platform::Bgra;
use aeris_protocol::Rect;
use windows::Graphics::Capture::{
    Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows_core::Interface;

use super::capture::{Canvas, PixelRect, WINDOW_ATTEMPTS, check_size, frame_bounds};
use super::d3d::{self, Gpu, HwError, HwResult};

/// Longest wait for the first frame of a window. A window that never sends one (hidden on
/// another virtual desktop, for example) falls back to PrintWindow.
const FRAME_TIMEOUT: Duration = Duration::from_millis(500);
/// Pause between polls of the frame pool while waiting for that frame.
const POLL: Duration = Duration::from_millis(1);

/// Closes the capture objects when a request ends, on every path, so no session (and no capture
/// border) outlives it.
#[derive(Default)]
struct OneShot {
    frame: Option<Direct3D11CaptureFrame>,
    session: Option<GraphicsCaptureSession>,
    pool: Option<Direct3D11CaptureFramePool>,
}

impl Drop for OneShot {
    fn drop(&mut self) {
        // Best effort: the objects are released anyway when they drop.
        if let Some(frame) = self.frame.take() {
            let _ = frame.Close();
        }
        if let Some(session) = self.session.take() {
            let _ = session.Close();
        }
        if let Some(pool) = self.pool.take() {
            let _ = pool.Close();
        }
    }
}

fn supported() -> HwResult<()> {
    match GraphicsCaptureSession::IsSupported() {
        Ok(true) => Ok(()),
        Ok(false) => Err(HwError::Unsupported(
            "Windows Graphics Capture is not supported here",
        )),
        Err(e) => Err(HwError::api("GraphicsCaptureSession.IsSupported", &e)),
    }
}

fn interop() -> HwResult<IGraphicsCaptureItemInterop> {
    windows_core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
        .map_err(|e| HwError::api("GraphicsCaptureItem factory", &e))
}

/// The WinRT wrapper of our Direct3D device that the frame pool needs.
fn winrt_device(gpu: &Gpu) -> HwResult<IDirect3DDevice> {
    let dxgi: IDXGIDevice = gpu
        .device()
        .cast()
        .map_err(|e| HwError::api("QueryInterface(IDXGIDevice)", &e))?;
    // SAFETY: wraps our live device for WinRT; the wrapper holds its own reference to it.
    let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
        .map_err(|e| HwError::api("CreateDirect3D11DeviceFromDXGIDevice", &e))?;
    inspectable
        .cast()
        .map_err(|e| HwError::api("QueryInterface(IDirect3DDevice)", &e))
}

/// Wait for the first frame of a started session.
fn first_frame(pool: &Direct3D11CaptureFramePool) -> HwResult<Direct3D11CaptureFrame> {
    let deadline = Instant::now() + FRAME_TIMEOUT;
    loop {
        match pool.TryGetNextFrame() {
            Ok(frame) => return Ok(frame),
            // An empty pool returns a null frame with S_OK.
            Err(e) if e.code().is_ok() => {}
            Err(e) => return Err(HwError::api("TryGetNextFrame", &e)),
        }
        if Instant::now() >= deadline {
            return Err(HwError::Unsupported("no frame arrived in time"));
        }
        std::thread::sleep(POLL);
    }
}

/// The frame's pixels, cropped to its content size (and to the texture).
fn read_frame(gpu: &mut Gpu, frame: &Direct3D11CaptureFrame) -> HwResult<Bgra> {
    let content = frame
        .ContentSize()
        .map_err(|e| HwError::api("Direct3D11CaptureFrame.ContentSize", &e))?;
    let access: IDirect3DDxgiInterfaceAccess = frame
        .Surface()
        .map_err(|e| HwError::api("Direct3D11CaptureFrame.Surface", &e))?
        .cast()
        .map_err(|e| HwError::api("QueryInterface(IDirect3DDxgiInterfaceAccess)", &e))?;
    // SAFETY: asks the WinRT surface for its Direct3D texture (a new reference of our own).
    let texture: ID3D11Texture2D = unsafe { access.GetInterface() }
        .map_err(|e| HwError::api("IDirect3DDxgiInterfaceAccess.GetInterface", &e))?;
    let desc = d3d::describe(&texture);
    let width = u32::try_from(content.Width).unwrap_or(0).min(desc.Width);
    let height = u32::try_from(content.Height).unwrap_or(0).min(desc.Height);
    let area = PixelRect {
        x: 0,
        y: 0,
        w: width as i32,
        h: height as i32,
    };
    if check_size(area.w, area.h).is_err() {
        return Err(HwError::Unsupported("the frame is empty or too large"));
    }
    let mut canvas = Canvas::black(width, height);
    gpu.read(&texture, area, &mut canvas, (0, 0))?;
    canvas
        .into_bgra()
        .map_err(|_| HwError::Unsupported("the frame has an invalid size"))
}

/// One-shot capture of a capture item: start a session, read its first frame, close it all.
fn capture_item(gpu: &mut Gpu, item: &GraphicsCaptureItem) -> HwResult<Bgra> {
    let size = item
        .Size()
        .map_err(|e| HwError::api("GraphicsCaptureItem.Size", &e))?;
    let device = winrt_device(gpu)?;
    let mut shot = OneShot::default();
    let pool = shot.pool.insert(
        Direct3D11CaptureFramePool::CreateFreeThreaded(
            &device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            1,
            size,
        )
        .map_err(|e| HwError::api("Direct3D11CaptureFramePool.CreateFreeThreaded", &e))?,
    );
    let session = pool
        .CreateCaptureSession(item)
        .map_err(|e| HwError::api("CreateCaptureSession", &e))?;
    let session = shot.session.insert(session);
    // The capture border keeps its default (shown): it is the visible capture indicator.
    session
        .SetIsCursorCaptureEnabled(false)
        .map_err(|e| HwError::api("GraphicsCaptureSession.IsCursorCaptureEnabled", &e))?;
    session
        .StartCapture()
        .map_err(|e| HwError::api("GraphicsCaptureSession.StartCapture", &e))?;
    let frame = first_frame(pool)?;
    let frame = shot.frame.insert(frame);
    read_frame(gpu, frame)
}

/// Pixels of one window and the screen rect they cover: the window's visible frame, the same
/// before and after the pixels were read, and exactly the size of those pixels.
pub(super) fn capture_window(gpu: &mut Gpu, hwnd: HWND) -> HwResult<(Bgra, Rect)> {
    supported()?;
    // SAFETY: creates a capture item for a window handle; an invalid or gone handle just fails.
    let item: GraphicsCaptureItem = unsafe { interop()?.CreateForWindow(hwnd) }
        .map_err(|e| HwError::api("CreateForWindow", &e))?;
    for _ in 0..WINDOW_ATTEMPTS {
        let before =
            frame_bounds(hwnd).ok_or(HwError::Unsupported("the window has no DWM frame"))?;
        let pixels = capture_item(gpu, &item)?;
        if frame_bounds(hwnd) != Some(before) {
            continue; // the window moved or resized while it was read
        }
        if (pixels.width(), pixels.height()) != (before.w as u32, before.h as u32) {
            return Err(HwError::Unsupported(
                "the captured size differs from the window frame",
            ));
        }
        return Ok((pixels, before.to_rect()));
    }
    Err(HwError::Unsupported(
        "the window moved or resized while it was captured",
    ))
}

/// One-shot capture of a whole monitor. Aeris captures screen regions with Desktop Duplication;
/// this exists only so the benchmark can time Windows Graphics Capture on a full display.
#[cfg(test)]
pub(super) fn capture_monitor(
    gpu: &mut Gpu,
    monitor: windows::Win32::Graphics::Gdi::HMONITOR,
) -> HwResult<Bgra> {
    supported()?;
    // SAFETY: creates a capture item for a monitor handle; an invalid handle just fails.
    let item: GraphicsCaptureItem = unsafe { interop()?.CreateForMonitor(monitor) }
        .map_err(|e| HwError::api("CreateForMonitor", &e))?;
    capture_item(gpu, &item)
}
