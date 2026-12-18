//! Desktop Duplication (DXGI 1.2) for screen regions.
//!
//! - One duplication per monitor, created on a device of the adapter that drives that monitor
//!   (found by enumerating DXGI adapters and outputs, so hybrid GPUs work).
//! - The last desktop image of each duplication stays on the GPU; a capture copies only the
//!   requested area to system memory.
//! - The OS leaves out windows marked WDA_EXCLUDEFROMCAPTURE and blacks out protected content;
//!   Aeris never works around either.
//! - The secure desktop (UAC, lock screen), rotated outputs and any other failure fall back to GDI
//!   for that monitor. The capture thread drops duplications, kept frames and readback textures
//!   after a short idle period, and the devices (which hold no pixels) after a longer one.

use std::time::{Duration, Instant};

use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_MODE_ROTATION, DXGI_MODE_ROTATION_IDENTITY,
    DXGI_MODE_ROTATION_ROTATE90, DXGI_MODE_ROTATION_ROTATE180, DXGI_MODE_ROTATION_ROTATE270,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, IDXGIAdapter1,
    IDXGIFactory1, IDXGIOutput, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource,
};
use windows_core::Interface;

use super::capture::{Canvas, Part, PixelRect};
use super::d3d::{self, Gpu, HwError, HwResult};

/// Longest wait for the first desktop image of a new duplication. When it does not arrive in
/// time, GDI serves the request.
const FIRST_FRAME_WAIT: Duration = Duration::from_millis(250);
/// Bounds for the enumeration, so a misbehaving driver cannot keep it looping.
const MAX_ADAPTERS: u32 = 16;
const MAX_OUTPUTS: u32 = 16;
/// Outputs shown rotated: Desktop Duplication returns them unrotated, so GDI serves them.
const ROTATED: [DXGI_MODE_ROTATION; 3] = [
    DXGI_MODE_ROTATION_ROTATE90,
    DXGI_MODE_ROTATION_ROTATE180,
    DXGI_MODE_ROTATION_ROTATE270,
];

struct Adapter {
    adapter: IDXGIAdapter1,
    gpu: Option<Gpu>,
}

struct Output {
    monitor: isize,
    bounds: PixelRect,
    adapter: usize,
    output: IDXGIOutput1,
}

/// Adapters and outputs as DXGI enumerated them, with a device per adapter once one is needed.
struct Topology {
    factory: IDXGIFactory1,
    adapters: Vec<Adapter>,
    outputs: Vec<Output>,
}

fn describe_output(output: &IDXGIOutput, adapter: usize) -> Option<Output> {
    // SAFETY: GetDesc only reads the output's description.
    let desc = unsafe { output.GetDesc() }.ok()?;
    if !desc.AttachedToDesktop.as_bool() {
        return None;
    }
    Some(Output {
        monitor: desc.Monitor.0 as isize,
        bounds: PixelRect::from_win(desc.DesktopCoordinates),
        adapter,
        output: output.cast().ok()?,
    })
}

impl Topology {
    fn enumerate() -> HwResult<Self> {
        // SAFETY: creates a DXGI factory; nothing else is touched.
        let factory: IDXGIFactory1 =
            unsafe { CreateDXGIFactory1() }.map_err(|e| HwError::api("CreateDXGIFactory1", &e))?;
        let mut adapters = Vec::new();
        let mut outputs = Vec::new();
        for a in 0..MAX_ADAPTERS {
            // SAFETY: enumeration by index; an error (DXGI_ERROR_NOT_FOUND) ends the list.
            let Ok(adapter) = (unsafe { factory.EnumAdapters1(a) }) else {
                break;
            };
            for o in 0..MAX_OUTPUTS {
                // SAFETY: as above, for the outputs of this adapter.
                let Ok(output) = (unsafe { adapter.EnumOutputs(o) }) else {
                    break;
                };
                outputs.extend(describe_output(&output, adapters.len()));
            }
            adapters.push(Adapter { adapter, gpu: None });
        }
        Ok(Self {
            factory,
            adapters,
            outputs,
        })
    }

    /// False once adapters or outputs were added or removed since the enumeration.
    fn current(&self) -> bool {
        // SAFETY: IsCurrent only reads the factory state.
        unsafe { self.factory.IsCurrent() }.as_bool()
    }

    fn find(&self, monitor: isize, screen: PixelRect) -> Option<usize> {
        self.outputs
            .iter()
            .position(|o| o.monitor == monitor && o.bounds == screen)
    }

    /// Index of the output that shows `monitor` at `screen`.
    fn output(&mut self, monitor: isize, screen: PixelRect) -> HwResult<usize> {
        if let Some(i) = self.find(monitor, screen) {
            return Ok(i);
        }
        // A mode change moves or resizes outputs without changing the enumeration.
        for out in &mut self.outputs {
            // SAFETY: GetDesc only reads the output's description.
            if let Ok(desc) = unsafe { out.output.GetDesc() } {
                out.monitor = desc.Monitor.0 as isize;
                out.bounds = PixelRect::from_win(desc.DesktopCoordinates);
            }
        }
        self.find(monitor, screen)
            .ok_or(HwError::Unsupported("no DXGI output shows this monitor"))
    }

    /// The device of an adapter, created on first use.
    fn gpu(&mut self, adapter: usize) -> HwResult<&mut Gpu> {
        let slot = self
            .adapters
            .get_mut(adapter)
            .ok_or(HwError::Unsupported("no DXGI adapter"))?;
        match &mut slot.gpu {
            Some(gpu) => Ok(gpu),
            empty @ None => Ok(empty.insert(Gpu::new(Some(&slot.adapter))?)),
        }
    }
}

/// A live duplication of one monitor.
struct Dup {
    monitor: isize,
    adapter: usize,
    bounds: PixelRect,
    duplication: IDXGIOutputDuplication,
    /// GPU copy of the last desktop image acquired since this duplication was created. `None`
    /// until the first one arrives: only after that may "no new frame" reuse it.
    frame: Option<ID3D11Texture2D>,
}

/// Duplicate one output on a device of its own adapter.
fn open(topology: &mut Topology, index: usize) -> HwResult<Dup> {
    let out = topology
        .outputs
        .get(index)
        .ok_or(HwError::Unsupported("no DXGI output"))?;
    let (monitor, bounds, adapter, output) =
        (out.monitor, out.bounds, out.adapter, out.output.clone());
    // SAFETY: GetDesc only reads the output's description.
    if unsafe { output.GetDesc() }.is_ok_and(|d| ROTATED.contains(&d.Rotation)) {
        return Err(HwError::Unsupported("rotated output"));
    }
    let gpu = topology.gpu(adapter)?;
    // SAFETY: the device was created on the adapter that owns this output, as DuplicateOutput
    // requires.
    let duplication = unsafe { output.DuplicateOutput(gpu.device()) }
        .map_err(|e| HwError::api("DuplicateOutput", &e))?;
    // SAFETY: GetDesc only reads the duplication's description.
    let desc = unsafe { duplication.GetDesc() };
    if desc.Rotation != DXGI_MODE_ROTATION_IDENTITY {
        return Err(HwError::Unsupported("rotated output"));
    }
    if (desc.ModeDesc.Width, desc.ModeDesc.Height) != (bounds.w as u32, bounds.h as u32) {
        return Err(HwError::Unsupported(
            "the duplication size differs from the monitor",
        ));
    }
    Ok(Dup {
        monitor,
        adapter,
        bounds,
        duplication,
        frame: None,
    })
}

fn millis_until(deadline: Instant) -> u32 {
    let left = deadline
        .saturating_duration_since(Instant::now())
        .as_millis();
    u32::try_from(left).unwrap_or(u32::MAX)
}

/// Keep a GPU copy of the desktop image of an acquired frame. A frame that only moved or changed
/// the pointer leaves the desktop image, and so our copy, as it was.
fn keep(
    gpu: &Gpu,
    dup: &mut Dup,
    info: &DXGI_OUTDUPL_FRAME_INFO,
    resource: Option<IDXGIResource>,
) -> HwResult<()> {
    if info.LastPresentTime == 0 {
        return Ok(());
    }
    let texture: ID3D11Texture2D = resource
        .ok_or(HwError::Unsupported(
            "a frame came without its desktop image",
        ))?
        .cast()
        .map_err(|e| HwError::api("QueryInterface(ID3D11Texture2D)", &e))?;
    let desc = d3d::describe(&texture);
    let (width, height) = (dup.bounds.w as u32, dup.bounds.h as u32);
    if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM || (desc.Width, desc.Height) != (width, height) {
        return Err(HwError::Unsupported(
            "the desktop image is not BGRA at the monitor's size",
        ));
    }
    let copy = match dup.frame.take() {
        Some(copy) => copy,
        None => gpu.frame_copy(width, height)?,
    };
    gpu.copy_whole(&copy, &texture);
    dup.frame = Some(copy);
    Ok(())
}

/// Bring `dup.frame` up to date with the screen.
///
/// With a frame already copied from this duplication, "no new frame" (DXGI_ERROR_WAIT_TIMEOUT
/// after a zero wait) means the screen has not changed since, so the copy is the current screen.
/// A new duplication waits up to [`FIRST_FRAME_WAIT`] for its first desktop image instead and
/// fails (GDI then serves the request) when none arrives. A failed copy drops the kept frame, so
/// a stale image is never served later.
fn refresh(gpu: &Gpu, dup: &mut Dup) -> HwResult<()> {
    let deadline = Instant::now() + FIRST_FRAME_WAIT;
    loop {
        let wait = if dup.frame.is_some() {
            0
        } else {
            millis_until(deadline)
        };
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        // SAFETY: the out pointers are locals; a frame acquired here is released right below.
        match unsafe {
            dup.duplication
                .AcquireNextFrame(wait, &mut info, &mut resource)
        } {
            Ok(()) => {
                let kept = keep(gpu, dup, &info, resource);
                // SAFETY: releases the frame acquired above; only our own copy is kept.
                let released = unsafe { dup.duplication.ReleaseFrame() }
                    .map_err(|e| HwError::api("ReleaseFrame", &e));
                if let Err(e) = kept.and(released) {
                    dup.frame = None;
                    return Err(e);
                }
            }
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {}
            Err(e) => return Err(HwError::api("AcquireNextFrame", &e)),
        }
        if dup.frame.is_some() {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(HwError::Unsupported(
                "the new duplication delivered no frame in time",
            ));
        }
    }
}

/// Desktop Duplication state of the capture thread.
pub(super) struct Screens {
    topology: Option<Topology>,
    dups: Vec<Dup>,
}

impl Screens {
    pub(super) fn new() -> Self {
        Self {
            topology: None,
            dups: Vec::new(),
        }
    }

    /// True while duplications, kept frames or readback textures hold screen pixels.
    pub(super) fn holds_captures(&self) -> bool {
        !self.dups.is_empty()
            || self.topology.as_ref().is_some_and(|t| {
                t.adapters
                    .iter()
                    .any(|a| a.gpu.as_ref().is_some_and(Gpu::holds_pixels))
            })
    }

    /// True while devices or the adapter enumeration exist.
    pub(super) fn holds_devices(&self) -> bool {
        self.topology.is_some()
    }

    /// Drop every duplication, kept frame and readback texture. Devices stay: creating one takes
    /// about 150 ms, and they hold no pixels.
    pub(super) fn release_captures(&mut self) {
        self.dups.clear();
        let adapters = self.topology.iter_mut().flat_map(|t| t.adapters.iter_mut());
        for gpu in adapters.filter_map(|a| a.gpu.as_mut()) {
            gpu.drop_staging();
        }
    }

    /// Drop everything: duplications, kept frames, readback textures and devices.
    pub(super) fn release(&mut self) {
        self.dups.clear();
        self.topology = None;
    }

    /// Copy one monitor's share of a capture into `canvas`.
    pub(super) fn copy(&mut self, part: &Part, canvas: &mut Canvas) -> HwResult<()> {
        let index = self.duplication(part.monitor, part.screen)?;
        let result = self.read(index, part, canvas);
        if let Err(e) = &result {
            self.forget(index, e);
        }
        result
    }

    /// A device for one-shot window capture: the adapter that drives `monitor`, else the first.
    pub(super) fn gpu_for(&mut self, monitor: isize) -> HwResult<&mut Gpu> {
        let topology = self.topology()?;
        let adapter = topology
            .outputs
            .iter()
            .find(|o| o.monitor == monitor)
            .map_or(0, |o| o.adapter);
        topology.gpu(adapter)
    }

    /// The enumeration, made again when DXGI reports it out of date.
    fn topology(&mut self) -> HwResult<&mut Topology> {
        if self.topology.as_ref().is_some_and(|t| !t.current()) {
            self.release();
        }
        match &mut self.topology {
            Some(topology) => Ok(topology),
            empty @ None => Ok(empty.insert(Topology::enumerate()?)),
        }
    }

    /// Index of the live duplication of `monitor`, created (with its device) when needed.
    fn duplication(&mut self, monitor: isize, screen: PixelRect) -> HwResult<usize> {
        if self.topology.as_ref().is_some_and(|t| !t.current()) {
            self.release();
        }
        if let Some(i) = self.dups.iter().position(|d| d.monitor == monitor) {
            if self.dups[i].bounds == screen {
                return Ok(i);
            }
            // The monitor moved or changed mode since this duplication was made.
            self.dups.remove(i);
        }
        let topology = self.topology()?;
        let output = topology.output(monitor, screen)?;
        let dup = open(topology, output)?;
        self.dups.push(dup);
        Ok(self.dups.len() - 1)
    }

    fn read(&mut self, index: usize, part: &Part, canvas: &mut Canvas) -> HwResult<()> {
        let Self { topology, dups } = self;
        let dup = dups
            .get_mut(index)
            .ok_or(HwError::Unsupported("no duplication"))?;
        let gpu = topology
            .as_mut()
            .and_then(|t| t.adapters.get_mut(dup.adapter))
            .and_then(|a| a.gpu.as_mut())
            .ok_or(HwError::Unsupported("no device for the duplication"))?;
        refresh(gpu, dup)?;
        let frame = dup
            .frame
            .as_ref()
            .ok_or(HwError::Unsupported("no desktop image yet"))?;
        gpu.read(frame, part.area.relative_to(&dup.bounds), canvas, part.at)
    }

    /// After a failure: a lost device takes its duplications with it; an API error (such as
    /// DXGI_ERROR_ACCESS_LOST after a desktop switch or a mode change) drops the duplication so
    /// the next call creates a new one. Other failures keep it.
    fn forget(&mut self, index: usize, error: &HwError) {
        let Some(adapter) = self.dups.get(index).map(|d| d.adapter) else {
            return;
        };
        if error.device_lost() {
            self.dups.retain(|d| d.adapter != adapter);
            if let Some(slot) = self
                .topology
                .as_mut()
                .and_then(|t| t.adapters.get_mut(adapter))
            {
                slot.gpu = None;
            }
        } else if matches!(error, HwError::Api { .. }) {
            self.dups.remove(index);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_are_clamped_and_never_negative() {
        assert_eq!(millis_until(Instant::now()), 0);
        let soon = millis_until(Instant::now() + Duration::from_millis(200));
        assert!((150..=200).contains(&soon), "{soon}");
    }

    #[test]
    fn only_explicit_rotations_count_as_rotated() {
        assert!(!ROTATED.contains(&DXGI_MODE_ROTATION_IDENTITY));
        assert_eq!(ROTATED.len(), 3);
    }
}
