//! Direct3D 11 pieces shared by the hardware capture backends (Desktop Duplication and Windows
//! Graphics Capture): a device on a chosen adapter and the GPU-to-CPU readback of a texture area
//! into BGRA rows. Only the requested area is copied to system memory.

use std::fmt;

use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread,
    ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED, DXGI_ERROR_DEVICE_RESET, IDXGIAdapter,
    IDXGIAdapter1,
};
use windows_core::{HRESULT, Interface};

use super::capture::{Canvas, PixelRect};

/// Why a hardware capture produced no pixels; the caller then uses GDI or PrintWindow. It names
/// the failing call and its HRESULT only: never a window title or pixel data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum HwError {
    /// An OS call failed.
    Api { call: &'static str, code: HRESULT },
    /// The backend cannot serve this request (no frame, rotation, format, size...).
    Unsupported(&'static str),
}

impl HwError {
    pub(super) fn api(call: &'static str, error: &windows_core::Error) -> Self {
        Self::Api {
            call,
            code: error.code(),
        }
    }

    /// The device is gone (driver update, TDR, adapter removed): drop it and everything on it.
    pub(super) fn device_lost(&self) -> bool {
        matches!(self, Self::Api { code, .. } if [
            DXGI_ERROR_DEVICE_REMOVED,
            DXGI_ERROR_DEVICE_RESET,
            DXGI_ERROR_DEVICE_HUNG,
        ]
        .contains(code))
    }
}

impl fmt::Display for HwError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Api { call, code } => write!(f, "{call} failed (0x{:08X})", code.0 as u32),
            Self::Unsupported(reason) => f.write_str(reason),
        }
    }
}

pub(super) type HwResult<T> = Result<T, HwError>;

/// Size, format and usage of a texture.
pub(super) fn describe(texture: &ID3D11Texture2D) -> D3D11_TEXTURE2D_DESC {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: GetDesc writes one D3D11_TEXTURE2D_DESC into `desc`.
    unsafe { texture.GetDesc(&mut desc) };
    desc
}

fn plain_desc(width: u32, height: u32) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: 0,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    }
}

struct Staging {
    texture: ID3D11Texture2D,
    width: u32,
    height: u32,
}

/// A Direct3D 11 device, its immediate context and a reusable staging texture for readback. It
/// lives on the capture thread only: the immediate context is not thread-safe.
pub(super) struct Gpu {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    staging: Option<Staging>,
}

impl Gpu {
    /// A device on `adapter` (the one that drives the output to duplicate) or, with `None`, on
    /// the default hardware adapter.
    pub(super) fn new(adapter: Option<&IDXGIAdapter1>) -> HwResult<Self> {
        let adapter: Option<&IDXGIAdapter> = adapter.map(Into::into);
        // An explicit adapter requires the "unknown" driver type.
        let driver = if adapter.is_some() {
            D3D_DRIVER_TYPE_UNKNOWN
        } else {
            D3D_DRIVER_TYPE_HARDWARE
        };
        let mut device = None;
        let mut context = None;
        // SAFETY: the out pointers are locals that outlive the call; `adapter`, when given, is a
        // live DXGI adapter. BGRA support is what Windows Graphics Capture needs.
        unsafe {
            D3D11CreateDevice(
                adapter,
                driver,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .map_err(|e| HwError::api("D3D11CreateDevice", &e))?;
        match (device, context) {
            (Some(device), Some(context)) => {
                protect(&context);
                Ok(Self {
                    device,
                    context,
                    staging: None,
                })
            }
            _ => Err(HwError::Unsupported("D3D11CreateDevice returned no device")),
        }
    }

    pub(super) fn device(&self) -> &ID3D11Device {
        &self.device
    }

    /// True while the readback texture (a copy of the last area read) exists.
    pub(super) fn holds_pixels(&self) -> bool {
        self.staging.is_some()
    }

    /// Drop the readback texture, which holds a copy of the last area read.
    pub(super) fn drop_staging(&mut self) {
        self.staging = None;
    }

    fn create(&self, desc: &D3D11_TEXTURE2D_DESC, call: &'static str) -> HwResult<ID3D11Texture2D> {
        let mut texture = None;
        // SAFETY: `desc` describes a plain 2D texture without initial data; `texture` is a local
        // out pointer.
        unsafe { self.device.CreateTexture2D(desc, None, Some(&mut texture)) }
            .map_err(|e| HwError::api(call, &e))?;
        texture.ok_or(HwError::Unsupported("CreateTexture2D returned no texture"))
    }

    /// A GPU-only BGRA texture to keep a copy of a frame.
    pub(super) fn frame_copy(&self, width: u32, height: u32) -> HwResult<ID3D11Texture2D> {
        self.create(&plain_desc(width, height), "CreateTexture2D")
    }

    /// GPU copy of a whole texture into another one of the same size and format.
    pub(super) fn copy_whole(&self, dst: &ID3D11Texture2D, src: &ID3D11Texture2D) {
        debug_assert!(
            {
                let (d, s) = (describe(dst), describe(src));
                (d.Width, d.Height, d.Format) == (s.Width, s.Height, s.Format)
            },
            "CopyResource needs two textures of the same size and format"
        );
        // SAFETY: both textures belong to this device and have the same size and format (the
        // callers check it before copying).
        unsafe { self.context.CopyResource(dst, src) };
    }

    /// The staging texture, grown when the request does not fit in it.
    fn staging(&mut self, width: u32, height: u32) -> HwResult<ID3D11Texture2D> {
        if let Some(s) = &self.staging
            && s.width >= width
            && s.height >= height
        {
            return Ok(s.texture.clone());
        }
        let (width, height) = match &self.staging {
            Some(s) => (s.width.max(width), s.height.max(height)),
            None => (width, height),
        };
        let desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..plain_desc(width, height)
        };
        let texture = self.create(&desc, "CreateTexture2D (staging)")?;
        self.staging = Some(Staging {
            texture: texture.clone(),
            width,
            height,
        });
        Ok(texture)
    }

    /// Copy `area` (pixels of `src`) into `canvas` at `at`, with alpha forced to 255. Only that
    /// area travels from video memory to system memory.
    pub(super) fn read(
        &mut self,
        src: &ID3D11Texture2D,
        area: PixelRect,
        canvas: &mut Canvas,
        at: (u32, u32),
    ) -> HwResult<()> {
        let desc = describe(src);
        if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
            return Err(HwError::Unsupported("the frame is not 8-bit BGRA"));
        }
        let region = texture_box(area, desc.Width, desc.Height)
            .ok_or(HwError::Unsupported("the area is outside the frame"))?;
        let (width, height) = (region.right - region.left, region.bottom - region.top);
        let staging = self.staging(width, height)?;
        // SAFETY: the box lies inside `src` (checked above), the staging texture is at least
        // width x height, both are BGRA and belong to this device.
        unsafe {
            self.context
                .CopySubresourceRegion(&staging, 0, 0, 0, 0, src, 0, Some(&region));
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: maps our own CPU-readable staging texture; it is unmapped below on every path.
        unsafe {
            self.context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
        }
        .map_err(|e| HwError::api("Map", &e))?;
        let copied = copy_rows(&mapped, width, height, canvas, at);
        // SAFETY: undoes the Map above; `mapped` is not used afterwards.
        unsafe { self.context.Unmap(&staging, 0) };
        copied
    }
}

/// Serialize the device's use by other threads: the free-threaded frame pool of Windows Graphics
/// Capture works on this device from its own threads. Without it, captures still work as long as
/// those threads do not race the capture thread, so a failure here is only logged.
fn protect(context: &ID3D11DeviceContext) {
    match context.cast::<ID3D11Multithread>() {
        Ok(multithread) => {
            // SAFETY: turns on the device's own lock around its context calls; no other effect.
            let _ = unsafe { multithread.SetMultithreadProtected(true) };
        }
        Err(e) => {
            let e = HwError::api("QueryInterface(ID3D11Multithread)", &e);
            tracing::debug!(cause = %e, "the capture device runs without multithread protection");
        }
    }
}

/// Rows of a mapped staging texture into the canvas.
fn copy_rows(
    mapped: &D3D11_MAPPED_SUBRESOURCE,
    width: u32,
    height: u32,
    canvas: &mut Canvas,
    at: (u32, u32),
) -> HwResult<()> {
    let pitch = mapped.RowPitch as usize;
    let row_bytes = width as usize * 4;
    if mapped.pData.is_null() || pitch < row_bytes {
        return Err(HwError::Unsupported("the mapped frame has no usable rows"));
    }
    // A 2D mapping reports its size as the depth pitch: the rows read below must fit in it.
    let needed = pitch * height.saturating_sub(1) as usize + row_bytes;
    if mapped.DepthPitch != 0 && needed > mapped.DepthPitch as usize {
        return Err(HwError::Unsupported(
            "the mapped frame is smaller than the area",
        ));
    }
    let base = mapped.pData.cast::<u8>();
    for row in 0..height {
        // SAFETY: the mapping holds at least `height` rows of `pitch` bytes each (the staging
        // texture is at least that tall, `pitch` >= `row_bytes`, and the depth pitch, when the
        // driver reports one, covers them); it stays valid until Unmap, which the caller runs
        // after this function returns.
        let line = unsafe { std::slice::from_raw_parts(base.add(row as usize * pitch), row_bytes) };
        canvas.put_row(at.0, at.1 + row, line);
    }
    Ok(())
}

/// A D3D11 box for `area` when it lies inside a `width` x `height` texture.
fn texture_box(area: PixelRect, width: u32, height: u32) -> Option<D3D11_BOX> {
    let left = u32::try_from(area.x).ok()?;
    let top = u32::try_from(area.y).ok()?;
    let right = left.checked_add(u32::try_from(area.w).ok()?)?;
    let bottom = top.checked_add(u32::try_from(area.h).ok()?)?;
    (area.w > 0 && area.h > 0 && right <= width && bottom <= height).then_some(D3D11_BOX {
        left,
        top,
        front: 0,
        right,
        bottom,
        back: 1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxes_must_lie_inside_the_texture() {
        let inside = PixelRect {
            x: 10,
            y: 20,
            w: 64,
            h: 32,
        };
        let b = texture_box(inside, 1920, 1080).expect("inside");
        assert_eq!((b.left, b.top, b.right, b.bottom), (10, 20, 74, 52));
        assert_eq!((b.front, b.back), (0, 1));
        let whole = PixelRect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
        };
        assert!(texture_box(whole, 1920, 1080).is_some());
        for bad in [
            PixelRect { x: -1, ..inside },
            PixelRect { y: -5, ..inside },
            PixelRect { w: 0, ..inside },
            PixelRect { h: -3, ..inside },
            PixelRect { x: 1900, ..inside },
            PixelRect { y: 1060, ..inside },
        ] {
            assert!(texture_box(bad, 1920, 1080).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn errors_name_the_call_and_code_only() {
        let e = HwError::Api {
            call: "AcquireNextFrame",
            code: DXGI_ERROR_DEVICE_REMOVED,
        };
        assert_eq!(e.to_string(), "AcquireNextFrame failed (0x887A0005)");
        assert!(e.device_lost());
        let other = HwError::Api {
            call: "DuplicateOutput",
            code: HRESULT(0x8007_0005_u32 as i32),
        };
        assert!(!other.device_lost());
        assert!(!HwError::Unsupported("rotated output").device_lost());
        assert_eq!(
            HwError::Unsupported("rotated output").to_string(),
            "rotated output"
        );
    }
}
