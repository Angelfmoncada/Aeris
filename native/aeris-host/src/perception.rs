//! What the engine may see: frames (with excluded apps masked), element trees, the window list,
//! waiting for the screen to settle and the host.state summary. Nothing is read without the
//! user's screen consent.

use std::sync::Arc;
use std::time::Instant;

use aeris_platform::desktop::{ErrorKind, TreeLimits};
use aeris_platform::geometry::{FrameGeometry, display_at};
use aeris_platform::pixels::{self, Bgra};
use aeris_platform::settle::{SettleTracker, THUMB_EDGE};
use aeris_platform::{Desktop, HostPolicy, PlatformError};
use aeris_protocol::rpc::{
    FORBIDDEN, INTERNAL_ERROR, INVALID_PARAMS, NOT_FOUND, RpcError, TIMEOUT, UNAVAILABLE,
};
use aeris_protocol::{
    Display, ElementSnapshot, FrameHeader, FrameReason, ObserveElementsParams, ObserveFrameParams,
    ObserveSettleParams, Rect, WindowInfo, WindowList, media,
};
use image::GrayImage;
use serde_json::{Value, json};

use crate::api::CaptureTarget;
use crate::link::Peer;
use crate::shared::{Core, now_ms, to_json};

const DEFAULT_MAX_EDGE: u32 = 1280;
const MASK: [u8; 4] = [48, 48, 48, 255];
/// Clock slack when matching a baseline to the engine's action time (same machine clock).
const BASELINE_SLACK_MS: f64 = 20.0;

/// Where pixels come from.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Source {
    Region {
        rect: Rect,
        display_id: Option<String>,
    },
    /// One window only (private capture).
    Window { id: String },
}

pub(crate) struct FrameRecord {
    pub geometry: FrameGeometry,
    /// Luma of the frame as sent, for the pixel-patch check of point targets.
    pub luma: GrayImage,
    pub captured_ms: f64,
    pub source: Source,
}

/// Small grayscale picture of a source at a moment, for observe.settle.
pub(crate) struct Baseline {
    pub at_ms: f64,
    pub source: Source,
    pub thumb: GrayImage,
}

pub(crate) fn platform_rpc(e: PlatformError) -> RpcError {
    let code = match e.kind {
        ErrorKind::NotFound | ErrorKind::Stale => NOT_FOUND,
        ErrorKind::Denied | ErrorKind::PermissionDenied | ErrorKind::PasswordField => FORBIDDEN,
        ErrorKind::Timeout => TIMEOUT,
        ErrorKind::Unsupported => UNAVAILABLE,
        ErrorKind::Disabled | ErrorKind::LaunchFailed | ErrorKind::Os => INTERNAL_ERROR,
    };
    RpcError::new(code, e.message)
}

fn join_error(e: tokio::task::JoinError) -> RpcError {
    RpcError::new(INTERNAL_ERROR, format!("host worker failed: {e}"))
}

pub(crate) fn require_screen(core: &Core) -> Result<(), RpcError> {
    if core.with(|s| s.consent.screen) {
        Ok(())
    } else {
        Err(RpcError::new(
            FORBIDDEN,
            "the user has not allowed Aeris to see the screen",
        ))
    }
}

/// Which pixels to read: the engine's explicit request, else the user's capture target, else
/// the monitor that shows the window in front.
pub(crate) fn choose_source(
    window_id: Option<&str>,
    display_id: Option<&str>,
    target: &CaptureTarget,
    displays: &[Display],
    foreground: Option<&WindowInfo>,
) -> Result<Source, RpcError> {
    if let Some(id) = window_id {
        return Ok(Source::Window { id: id.to_string() });
    }
    let region_of = |d: &Display| Source::Region {
        rect: d.bounds,
        display_id: Some(d.id.clone()),
    };
    if let Some(id) = display_id {
        return displays
            .iter()
            .find(|d| d.id == id)
            .map(region_of)
            .ok_or_else(|| RpcError::new(NOT_FOUND, format!("no display {id}")));
    }
    match target {
        CaptureTarget::Window { id } => return Ok(Source::Window { id: id.clone() }),
        CaptureTarget::Display { id } => {
            if let Some(d) = displays.iter().find(|d| d.id == *id) {
                return Ok(region_of(d));
            }
        }
        CaptureTarget::Auto => {}
    }
    let by_foreground = foreground
        .filter(|w| w.minimized != Some(true))
        .and_then(|w| display_at(displays, w.bounds.center()));
    by_foreground
        .or_else(|| displays.iter().find(|d| d.primary))
        .or_else(|| displays.first())
        .map(region_of)
        .ok_or_else(|| RpcError::new(UNAVAILABLE, "no display is available"))
}

/// The source the engine looked at last (settle and pre-action baselines follow it).
pub(crate) fn current_source(core: &Core) -> Result<Source, RpcError> {
    if let Some(source) = core.with(|s| s.frames.latest().map(|(_, f)| f.source.clone())) {
        return Ok(source);
    }
    let target = core.with(|s| s.capture_target.clone());
    let displays = core.desktop.displays().map_err(platform_rpc)?;
    let foreground = core.desktop.foreground().ok().flatten();
    choose_source(None, None, &target, &displays, foreground.as_ref())
}

/// Paint over windows the engine must not see (excluded apps; Aeris windows when their capture
/// exclusion failed). Covered parts of other windows are masked too: hiding too much is safe.
fn mask_hidden(
    desktop: &dyn Desktop,
    policy: &HostPolicy,
    mask_own: bool,
    region: Rect,
    img: &mut Bgra,
) {
    let Ok(windows) = desktop.windows() else {
        // Unknown layout: hide everything rather than risk showing an excluded app.
        img.fill_rect(0, 0, i64::from(img.width()), i64::from(img.height()), MASK);
        return;
    };
    for w in windows {
        let hide =
            policy.is_excluded(&w.app.process_name) || (mask_own && policy.is_own(w.app.pid));
        if !hide || w.minimized == Some(true) {
            continue;
        }
        if let Some(r) = w.bounds.intersect(&region) {
            img.fill_rect(
                (r.x - region.x).floor() as i64,
                (r.y - region.y).floor() as i64,
                r.w.ceil() as i64,
                r.h.ceil() as i64,
                MASK,
            );
        }
    }
}

fn thumb_of(img: &Bgra) -> GrayImage {
    let (w, h) = pixels::fit_size(img.width(), img.height(), THUMB_EDGE);
    pixels::luma(&pixels::downscale_to_rgb(img, w, h))
}

fn read_source(
    desktop: &dyn Desktop,
    policy: &HostPolicy,
    source: &Source,
) -> Result<(Bgra, Rect, Option<WindowInfo>), RpcError> {
    match source {
        Source::Region { rect, .. } => {
            let img = desktop.capture(*rect).map_err(platform_rpc)?;
            Ok((img, *rect, None))
        }
        Source::Window { id } => {
            let window = desktop
                .window(id)
                .map_err(platform_rpc)?
                .ok_or_else(|| RpcError::new(NOT_FOUND, "that window is gone"))?;
            if policy.is_own(window.app.pid) || policy.is_excluded(&window.app.process_name) {
                return Err(RpcError::new(
                    FORBIDDEN,
                    "Aeris does not capture that window",
                ));
            }
            let (img, rect) = desktop.capture_window(id).map_err(platform_rpc)?;
            Ok((img, rect, Some(window)))
        }
    }
}

/// Grayscale thumbnail of a source (never leaves the host).
pub(crate) fn thumbnail(core: &Core, source: &Source) -> Result<GrayImage, RpcError> {
    let policy = core.with(|s| s.policy.clone());
    let (img, _, _) = read_source(&*core.desktop, &policy, source)?;
    core.with(|s| s.last_capture_ms = now_ms());
    Ok(thumb_of(&img))
}

/// Screen state right before an action, so observe.settle can tell whether it changed anything.
pub(crate) fn record_baseline(core: &Core) {
    if !core.with(|s| s.consent.screen) {
        return;
    }
    let Ok(source) = current_source(core) else {
        return;
    };
    match thumbnail(core, &source) {
        Ok(thumb) => core.with(|s| {
            s.push_baseline(Baseline {
                at_ms: now_ms(),
                source,
                thumb,
            })
        }),
        Err(e) => tracing::debug!("no pre-action baseline: {}", e.message),
    }
}

struct Captured {
    header: FrameHeader,
    encoded: Vec<u8>,
    record: FrameRecord,
    thumb: GrayImage,
}

fn capture_frame(core: &Core, params: &ObserveFrameParams) -> Result<Captured, RpcError> {
    let (target, policy, mask_own) = core.with(|s| {
        (
            s.capture_target.clone(),
            s.policy.clone(),
            s.exclusion_failed,
        )
    });
    let desktop = &*core.desktop;
    let displays = desktop.displays().map_err(platform_rpc)?;
    let foreground = desktop.foreground().ok().flatten();
    let source = choose_source(
        params.window_id.as_deref(),
        params.display_id.as_deref(),
        &target,
        &displays,
        foreground.as_ref(),
    )?;
    let started = Instant::now();
    let captured_ms = now_ms();
    let (mut img, region, window) = read_source(desktop, &policy, &source)?;
    // Settle thumbnails are compared with unmasked ones: take it before masking.
    let thumb = thumb_of(&img);
    if matches!(source, Source::Region { .. }) {
        mask_hidden(desktop, &policy, mask_own, region, &mut img);
    }
    let capture_ms = started.elapsed().as_secs_f64() * 1000.0;
    let encode_start = Instant::now();
    let max_edge = params.max_edge.unwrap_or(DEFAULT_MAX_EDGE).clamp(64, 4096);
    let (w, h) = pixels::fit_size(img.width(), img.height(), max_edge);
    let rgb = pixels::downscale_to_rgb(&img, w, h);
    let format = params.format.unwrap_or_default();
    let quality = params.quality.unwrap_or(80).clamp(1, 100);
    let encoded = pixels::encode(&rgb, format, quality)
        .map_err(|e| RpcError::new(INTERNAL_ERROR, e.to_string()))?;
    let encode_ms = encode_start.elapsed().as_secs_f64() * 1000.0;
    let geometry = FrameGeometry {
        region,
        width: rgb.width(),
        height: rgb.height(),
    };
    let cursor = desktop.cursor().ok().filter(|p| region.contains(*p));
    let display_id = match &source {
        Source::Region { display_id, .. } => display_id.clone(),
        Source::Window { .. } => window.as_ref().and_then(|w| w.display_id.clone()),
    };
    let header = FrameHeader {
        frame_id: String::new(),
        display_id,
        window_id: window.map(|w| w.window_id),
        captured_ms,
        width: geometry.width,
        height: geometry.height,
        format,
        region,
        scale: (geometry.scale() * 10_000.0).round() / 10_000.0,
        change: None,
        dirty: Vec::new(),
        cursor,
        reason: Some(FrameReason::Request),
        capture_ms: Some((capture_ms * 10.0).round() / 10.0),
        encode_ms: Some((encode_ms * 10.0).round() / 10.0),
    };
    Ok(Captured {
        header,
        encoded,
        thumb,
        record: FrameRecord {
            luma: pixels::luma(&rgb),
            geometry,
            captured_ms,
            source,
        },
    })
}

/// observe.frame: capture, send the binary frame, answer with its id.
pub(crate) async fn observe_frame(
    core: &Arc<Core>,
    peer: &Peer,
    params: Value,
) -> Result<Value, RpcError> {
    let params: ObserveFrameParams =
        serde_json::from_value(params).map_err(|e| RpcError::new(INVALID_PARAMS, e.to_string()))?;
    require_screen(core)?;
    let worker = Arc::clone(core);
    let mut captured = tokio::task::spawn_blocking(move || capture_frame(&worker, &params))
        .await
        .map_err(join_error)??;
    let frame_id = core.with(|s| s.frame_ids.next_id());
    captured.header.frame_id = frame_id.clone();
    let bytes = media::encode(
        media::MediaKind::ScreenFrame,
        &captured.header,
        &captured.encoded,
    )
    .map_err(|e| RpcError::new(INTERNAL_ERROR, e.to_string()))?;
    let at = captured.record.captured_ms;
    let source = captured.record.source.clone();
    core.with(|s| {
        s.frames.insert(frame_id.clone(), captured.record);
        s.push_baseline(Baseline {
            at_ms: at,
            source,
            thumb: captured.thumb,
        });
        s.last_capture_ms = now_ms();
    });
    core.publish();
    peer.send_binary(bytes)
        .await
        .map_err(|e| RpcError::new(UNAVAILABLE, e.to_string()))?;
    Ok(json!({ "frame_id": frame_id }))
}

fn empty_snapshot(window: Option<WindowInfo>) -> ElementSnapshot {
    ElementSnapshot {
        snapshot_id: "s0".into(),
        captured_ms: now_ms(),
        window,
        elements: Vec::new(),
        truncated: false,
        hidden_password_fields: None,
    }
}

fn read_elements(core: &Core, params: &ObserveElementsParams) -> Result<ElementSnapshot, RpcError> {
    let policy = core.with(|s| s.policy.clone());
    let desktop = &*core.desktop;
    let window = match params.window_id.as_deref() {
        Some(id) => desktop
            .window(id)
            .map_err(platform_rpc)?
            .ok_or_else(|| RpcError::new(NOT_FOUND, "that window is gone"))?,
        None => match desktop.foreground().map_err(platform_rpc)? {
            Some(w) => w,
            None => return Ok(empty_snapshot(None)),
        },
    };
    if policy.is_own(window.app.pid) {
        return Ok(empty_snapshot(None));
    }
    if policy.is_excluded(&window.app.process_name) {
        // The engine learns that an excluded app is in front, nothing about its content.
        let mut shown = window;
        shown.title = None;
        return Ok(empty_snapshot(Some(shown)));
    }
    let limits = TreeLimits {
        max_nodes: params.max_nodes.unwrap_or(300).clamp(1, 1500),
        max_depth: params.max_depth.unwrap_or(25).clamp(1, 60),
    };
    desktop
        .snapshot(Some(&window.window_id), limits)
        .map_err(platform_rpc)
}

/// observe.elements: the accessibility tree of a window (password values never included).
pub(crate) async fn observe_elements(core: &Arc<Core>, params: Value) -> Result<Value, RpcError> {
    let params: ObserveElementsParams =
        serde_json::from_value(params).map_err(|e| RpcError::new(INVALID_PARAMS, e.to_string()))?;
    require_screen(core)?;
    let worker = Arc::clone(core);
    let snapshot = tokio::task::spawn_blocking(move || read_elements(&worker, &params))
        .await
        .map_err(join_error)??;
    if !snapshot.elements.is_empty() {
        core.with(|s| {
            s.snapshots
                .insert(snapshot.snapshot_id.clone(), snapshot.clone())
        });
    }
    Ok(to_json(&snapshot))
}

/// apps.list: open windows the engine may know about (not Aeris, not excluded apps).
pub(crate) async fn apps_list(core: &Arc<Core>) -> Result<Value, RpcError> {
    require_screen(core)?;
    let policy = core.with(|s| s.policy.clone());
    let desktop = Arc::clone(&core.desktop);
    let windows = tokio::task::spawn_blocking(move || desktop.windows())
        .await
        .map_err(join_error)?
        .map_err(platform_rpc)?;
    let windows = windows
        .into_iter()
        .filter(|w| !policy.is_own(w.app.pid) && !policy.is_excluded(&w.app.process_name))
        .collect();
    Ok(to_json(&WindowList { windows }))
}

/// The thumbnail to compare against: taken right before the action that started at `since_ms`
/// (the first one after it), else the last one before it.
pub(crate) fn pick_baseline<'a>(
    baselines: impl IntoIterator<Item = &'a Baseline>,
    since_ms: f64,
    source: &Source,
) -> Option<&'a Baseline> {
    let mut after: Option<&Baseline> = None;
    let mut before: Option<&Baseline> = None;
    for b in baselines.into_iter().filter(|b| b.source == *source) {
        if b.at_ms >= since_ms - BASELINE_SLACK_MS {
            if after.is_none_or(|a| b.at_ms < a.at_ms) {
                after = Some(b);
            }
        } else if before.is_none_or(|a| b.at_ms > a.at_ms) {
            before = Some(b);
        }
    }
    after.or(before)
}

fn settle_blocking(core: &Core, params: &ObserveSettleParams) -> Result<Value, RpcError> {
    let source = current_source(core)?;
    let baseline = core.with(|s| {
        pick_baseline(s.baselines.iter(), params.since_ms, &source).map(|b| b.thumb.clone())
    });
    let first = thumbnail(core, &source)?;
    let start = Instant::now();
    let elapsed = || start.elapsed().as_secs_f64() * 1000.0;
    let mut tracker = SettleTracker::new(
        baseline.unwrap_or_else(|| first.clone()),
        first,
        0.0,
        params.quiet_ms.unwrap_or(300).min(5000),
        params.timeout_ms.unwrap_or(2000).min(15_000),
    );
    loop {
        if let Some(result) = tracker.poll(elapsed()) {
            return Ok(to_json(&result));
        }
        std::thread::sleep(std::time::Duration::from_millis(60));
        let thumb = thumbnail(core, &source)?;
        if let Some(result) = tracker.observe(elapsed(), thumb) {
            return Ok(to_json(&result));
        }
    }
}

/// observe.settle: wait until the screen stops changing (or time is up).
pub(crate) async fn settle(core: &Arc<Core>, params: Value) -> Result<Value, RpcError> {
    let params: ObserveSettleParams =
        serde_json::from_value(params).map_err(|e| RpcError::new(INVALID_PARAMS, e.to_string()))?;
    require_screen(core)?;
    let worker = Arc::clone(core);
    let result = tokio::task::spawn_blocking(move || settle_blocking(&worker, &params))
        .await
        .map_err(join_error)?;
    core.publish();
    result
}

/// Full host.state (foreground details only with screen consent).
/// What the engine may learn about a window it is told about (host.state, act results):
/// nothing without screen consent, nothing about Aeris's own windows, and no title or
/// executable path for an excluded app (its process name stays, so the engine can refuse it).
pub(crate) fn visible_window(
    screen: bool,
    policy: &HostPolicy,
    window: Option<WindowInfo>,
) -> Option<WindowInfo> {
    let mut w = window.filter(|_| screen)?;
    if policy.is_own(w.app.pid) {
        return None;
    }
    if policy.is_excluded(&w.app.process_name) {
        w.title = None;
        w.app.exe_path = None;
    }
    Some(w)
}

pub(crate) fn host_state(core: &Core) -> Value {
    let now = now_ms();
    let (screen, control, capture_active, mic_active) = core.with(|s| {
        (
            s.consent.screen,
            s.interrupts.control_task().is_some(),
            s.capture_active(now),
            s.mic_active,
        )
    });
    let desktop = &*core.desktop;
    let mut state = serde_json::Map::new();
    let window = if screen {
        desktop.foreground().ok().flatten()
    } else {
        None
    };
    let foreground = core.with(|s| visible_window(screen, &s.policy, window));
    state.insert("foreground".into(), to_json(&foreground));
    if screen && let Ok(p) = desktop.cursor() {
        state.insert("cursor".into(), to_json(&p));
    }
    if let Ok(displays) = desktop.displays() {
        let displays: Vec<Display> = displays.into_iter().take(16).collect();
        state.insert("displays".into(), to_json(&displays));
    }
    state.insert("control_authorized".into(), Value::Bool(control));
    state.insert("capture_active".into(), Value::Bool(capture_active));
    state.insert("mic_active".into(), Value::Bool(mic_active));
    Value::Object(state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aeris_protocol::AppIdentity;

    fn window_of(pid: u32, process: &str) -> WindowInfo {
        WindowInfo {
            window_id: "w1".into(),
            app: AppIdentity {
                pid,
                process_name: process.into(),
                exe_path: Some(format!("C:\\Apps\\{process}")),
                ..Default::default()
            },
            title: Some("Personal vault".into()),
            ..Default::default()
        }
    }

    #[test]
    fn the_engine_sees_no_own_window_and_no_excluded_details() {
        let mut policy = HostPolicy::new([7]);
        policy.set_excluded(["keepass.exe"]);
        let plain = window_of(42, "notepad.exe");
        assert_eq!(
            visible_window(true, &policy, Some(plain.clone())),
            Some(plain.clone())
        );
        assert_eq!(visible_window(false, &policy, Some(plain)), None);
        assert_eq!(
            visible_window(true, &policy, Some(window_of(7, "aeris.exe"))),
            None
        );
        let hidden = visible_window(true, &policy, Some(window_of(9, "keepass.exe"))).unwrap();
        assert_eq!(hidden.title, None);
        assert_eq!(hidden.app.exe_path, None);
        assert_eq!(hidden.app.process_name, "keepass.exe");
    }

    fn display(id: &str, x: f64, primary: bool) -> Display {
        Display {
            id: id.into(),
            name: None,
            bounds: Rect::new(x, 0.0, 1920.0, 1080.0),
            work_area: None,
            scale: 1.0,
            primary,
        }
    }

    fn window_at(x: f64) -> WindowInfo {
        WindowInfo {
            window_id: "w9".into(),
            bounds: Rect::new(x, 100.0, 800.0, 600.0),
            ..Default::default()
        }
    }

    #[test]
    fn source_follows_request_then_target_then_foreground() {
        let displays = [display("d0", 0.0, true), display("d1", 1920.0, false)];
        let fg = window_at(2200.0);
        let auto = CaptureTarget::Auto;
        let pick = |w: Option<&str>, d: Option<&str>, t: &CaptureTarget, f: Option<&WindowInfo>| {
            choose_source(w, d, t, &displays, f)
        };
        assert_eq!(
            pick(Some("w5"), None, &auto, None),
            Ok(Source::Window { id: "w5".into() })
        );
        assert_eq!(
            pick(None, Some("d0"), &auto, Some(&fg)),
            Ok(Source::Region {
                rect: displays[0].bounds,
                display_id: Some("d0".into())
            })
        );
        assert!(pick(None, Some("d7"), &auto, None).is_err());
        assert_eq!(
            pick(None, None, &auto, Some(&fg)),
            Ok(Source::Region {
                rect: displays[1].bounds,
                display_id: Some("d1".into())
            })
        );
        let pinned = CaptureTarget::Display { id: "d0".into() };
        assert_eq!(
            pick(None, None, &pinned, Some(&fg)),
            Ok(Source::Region {
                rect: displays[0].bounds,
                display_id: Some("d0".into())
            })
        );
        let app = CaptureTarget::Window { id: "w3".into() };
        assert_eq!(
            pick(None, None, &app, Some(&fg)),
            Ok(Source::Window { id: "w3".into() })
        );
        let mut minimized = window_at(2200.0);
        minimized.minimized = Some(true);
        assert_eq!(
            pick(None, None, &auto, Some(&minimized)),
            Ok(Source::Region {
                rect: displays[0].bounds,
                display_id: Some("d0".into())
            })
        );
        assert!(choose_source(None, None, &auto, &[], None).is_err());
    }

    #[test]
    fn baseline_is_the_one_taken_right_before_the_action() {
        let source = Source::Window { id: "w1".into() };
        let other = Source::Window { id: "w2".into() };
        let b = |at: f64, s: &Source, v: u8| Baseline {
            at_ms: at,
            source: s.clone(),
            thumb: GrayImage::from_pixel(2, 2, image::Luma([v])),
        };
        let list = [
            b(900.0, &source, 1),
            b(1010.0, &source, 2),
            b(1500.0, &source, 3),
            b(1005.0, &other, 4),
        ];
        let value = |since: f64, s: &Source| {
            pick_baseline(list.iter(), since, s).map(|b| b.thumb.get_pixel(0, 0).0[0])
        };
        assert_eq!(value(1000.0, &source), Some(2));
        assert_eq!(value(1400.0, &source), Some(3));
        assert_eq!(value(2000.0, &source), Some(3));
        assert_eq!(value(100.0, &source), Some(1));
        assert_eq!(value(1000.0, &other), Some(4));
        assert_eq!(value(1000.0, &Source::Window { id: "w3".into() }), None);
    }
}
