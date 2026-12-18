//! act.execute: the host's own checks (mode, stop/pause, Control grant, window policy, task
//! scope, fresh targets) wrapped around the platform primitives. Runs on a blocking thread, one
//! action at a time; every wait checks for stop and takeover.

use std::str::FromStr;
use std::time::{Duration, Instant};

use aeris_platform::desktop::{ElementOp, ErrorKind};
use aeris_platform::elements::{Revalidation, revalidate};
use aeris_platform::pixels;
use aeris_platform::policy::{Refusal, mode_gate, normalize_process};
use aeris_platform::{Key, KeyCombo, Modifier, PlatformError};
use aeris_protocol::{
    ActErrorCode, ActRequest, ActResult, ActVia, Action, ElementAction, ElementTarget, Mode,
    MouseButton, Point, PointTarget, ScrollDirection, Target, UiElement, WindowCommand, WindowInfo,
};

use crate::perception::{self, Source, visible_window};
use crate::shared::{ActiveTask, Core, now_ms};

/// Frames older than this are not trusted for point targets.
const FRAME_MAX_AGE_MS: f64 = 120_000.0;
/// Half size of the pixel patch compared before acting on a point (frame pixels).
const PATCH_RADIUS: u32 = 24;
const TYPE_CHUNK: usize = 24;
const LAUNCH_WAIT: Duration = Duration::from_secs(8);

struct Done {
    via: ActVia,
    foreground: Option<WindowInfo>,
}

impl Done {
    fn via(via: ActVia) -> Result<Self, Refusal> {
        Ok(Self {
            via,
            foreground: None,
        })
    }
}

/// Run one action and describe the outcome. Never panics on bad input.
pub(crate) fn execute(core: &Core, req: &ActRequest) -> ActResult {
    let started = Instant::now();
    let ctx = Ctx { core, req };
    let outcome = ctx.run();
    if outcome.is_err() && ctx.uses_real_input() {
        // Never leave a key or button down after a refusal or an interruption.
        let released = core.desktop.release_all();
        if !released.is_empty() {
            tracing::info!(?released, "released held input after an unfinished action");
        }
    }
    let mut result = match outcome {
        Ok(done) => {
            let mut r = ActResult::ok(&req.action_id, done.via);
            r.foreground = done.foreground;
            r
        }
        Err(refusal) => refusal.to_result(&req.action_id),
    };
    let window = result.foreground.take();
    result.foreground = core.with(|s| visible_window(s.consent.screen, &s.policy, window));
    result.exec_ms = Some((started.elapsed().as_secs_f64() * 10_000.0).round() / 10.0);
    result
}

fn platform_refusal(e: PlatformError) -> Refusal {
    let code = e.code();
    match e.kind {
        ErrorKind::Stale | ErrorKind::NotFound => Refusal::stale(code, e.message),
        ErrorKind::Denied | ErrorKind::PermissionDenied | ErrorKind::PasswordField => {
            Refusal::refused(code, e.message)
        }
        ErrorKind::Unsupported
        | ErrorKind::Disabled
        | ErrorKind::Timeout
        | ErrorKind::LaunchFailed
        | ErrorKind::Os => Refusal::failed(code, e.message),
    }
}

fn needs_real_input(what: &str) -> Refusal {
    Refusal::needs_control(format!(
        "{what} needs the real mouse or keyboard; Control mode must be authorized by the user"
    ))
}

/// A character key typed without ctrl/alt/win would write into the focused field.
fn writes_text(combo: &KeyCombo) -> bool {
    let shortcut =
        combo.has(Modifier::Ctrl) || combo.has(Modifier::Alt) || combo.has(Modifier::Win);
    !shortcut && matches!(combo.key, Some(Key::Char(_)))
}

struct Ctx<'a> {
    core: &'a Core,
    req: &'a ActRequest,
}

impl Ctx<'_> {
    fn task(&self) -> &str {
        &self.req.task_id
    }

    fn control(&self) -> bool {
        self.req.mode == Mode::Control
    }

    fn uses_real_input(&self) -> bool {
        self.control()
            && matches!(
                self.req.action,
                Action::Click { .. }
                    | Action::Move { .. }
                    | Action::Drag { .. }
                    | Action::Scroll { .. }
                    | Action::Type { .. }
                    | Action::Key { .. }
            )
    }

    /// Stop latch, takeover pause and (in Control mode) the grant, re-checked between steps.
    fn check(&self) -> Result<(), Refusal> {
        self.core.check_task(self.task())?;
        if self.control() && !self.core.control_granted(self.task()) {
            return Err(Refusal::refused(
                ActErrorCode::ControlNotAuthorized,
                "Control mode is no longer authorized for this task",
            ));
        }
        Ok(())
    }

    /// Sleep in small slices so a stop or takeover interrupts it at once.
    fn pause(&self, ms: u64) -> Result<(), Refusal> {
        let until = Instant::now() + Duration::from_millis(ms);
        loop {
            self.check()?;
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(());
            }
            std::thread::sleep(left.min(Duration::from_millis(20)));
        }
    }

    fn run(&self) -> Result<Done, Refusal> {
        self.req
            .action
            .validate()
            .map_err(|m| Refusal::refused(ActErrorCode::InvalidAction, m))?;
        self.core.check_task(self.task())?;
        mode_gate(
            self.req.mode,
            &self.req.action,
            self.core.control_granted(self.task()),
        )?;
        self.core.with(|s| {
            s.active = Some(ActiveTask {
                task_id: self.req.task_id.clone(),
                mode: self.req.mode,
            })
        });
        if self.control() && !self.core.with(|s| s.monitor_armed) {
            // Fail closed: without takeover detection the user could not get control back.
            self.core.set_monitor(true).map_err(|e| {
                Refusal::refused(
                    ActErrorCode::ControlNotAuthorized,
                    format!(
                        "Aeris cannot watch for the user taking over ({e}); Control mode is off"
                    ),
                )
            })?;
        }
        match &self.req.action {
            Action::Wait { ms } => {
                self.pause(u64::from(*ms))?;
                Done::via(ActVia::None)
            }
            Action::OpenApp { name } => self.open_app(name),
            Action::OpenUrl { url } => self.open_url(url),
            Action::SwitchWindow {
                window_id,
                title,
                process,
            } => self.switch_window(window_id.as_deref(), title.as_deref(), process.as_deref()),
            Action::Window { action, window_id } => self.window(*action, window_id.as_deref()),
            Action::Invoke { target } => self.element(target, ElementOp::Invoke),
            Action::Toggle { target } => self.element(target, ElementOp::Toggle),
            Action::Select { target } => self.element(target, ElementOp::Select),
            Action::Expand { target } => self.element(target, ElementOp::Expand),
            Action::Collapse { target } => self.element(target, ElementOp::Collapse),
            Action::SetValue { target, text } => self.element(target, ElementOp::SetValue(text)),
            Action::Focus { target } => {
                if !self.control() {
                    return Err(needs_real_input("Moving the keyboard focus"));
                }
                self.element(target, ElementOp::Focus)
            }
            Action::Click {
                target,
                button,
                count,
            } => self.click(target, *button, *count),
            Action::Move { target } => {
                if !self.control() {
                    return Err(needs_real_input("Moving the pointer"));
                }
                let (p, _) = self.point_of(target)?;
                self.core
                    .desktop
                    .move_pointer(p)
                    .map_err(platform_refusal)?;
                Done::via(ActVia::InputMouse)
            }
            Action::Drag { from, to } => self.drag(from, to),
            Action::Scroll {
                target,
                direction,
                amount,
            } => self.scroll(target.as_ref(), *direction, *amount),
            Action::Type { text, target } => self.type_text(text, target.as_ref()),
            Action::Key { keys, repeat } => self.key(keys, *repeat),
        }
    }

    // ------------------------------------------------------------------ windows and policy
    fn guard_window(&self, window: &WindowInfo) -> Result<(), Refusal> {
        let policy = self.core.with(|s| s.policy.clone());
        policy.check_window(window)?;
        if let Some(guard) = &self.req.guard {
            let guard_pid = guard
                .window_id
                .as_deref()
                .and_then(|id| self.core.desktop.window(id).ok().flatten())
                .map(|w| w.app.pid);
            policy.check_guard(window, guard, guard_pid)?;
        }
        Ok(())
    }

    fn foreground(&self) -> Result<WindowInfo, Refusal> {
        self.core
            .desktop
            .foreground()
            .map_err(platform_refusal)?
            .ok_or_else(|| Refusal::stale(ActErrorCode::OffTarget, "no window is in front"))
    }

    fn find_window(
        &self,
        window_id: Option<&str>,
        title: Option<&str>,
        process: Option<&str>,
    ) -> Result<WindowInfo, Refusal> {
        let windows = self.core.desktop.windows().map_err(platform_refusal)?;
        let policy = self.core.with(|s| s.policy.clone());
        let title = title.map(str::to_lowercase);
        let process = process.map(normalize_process);
        let found = windows.into_iter().find(|w| {
            if policy.is_own(w.app.pid) {
                return false;
            }
            if let Some(id) = window_id {
                return w.window_id == id;
            }
            let process_ok = process
                .as_ref()
                .is_none_or(|p| normalize_process(&w.app.process_name) == *p);
            let title_ok = title.as_ref().is_none_or(|t| {
                w.title
                    .as_deref()
                    .is_some_and(|wt| wt.to_lowercase().contains(t.as_str()))
            });
            process_ok && title_ok
        });
        found
            .ok_or_else(|| Refusal::failed(ActErrorCode::ElementNotFound, "no open window matches"))
    }

    /// Wait for a window of a just-started app (or any new window in front).
    fn wait_for_window(&self, pid: Option<u32>, before: Option<&str>) -> Option<WindowInfo> {
        let deadline = Instant::now() + LAUNCH_WAIT;
        while Instant::now() < deadline {
            if self.core.check_task(self.task()).is_err() {
                return None;
            }
            if let Some(pid) = pid
                && let Ok(windows) = self.core.desktop.windows()
                && let Some(w) = windows.into_iter().find(|w| w.app.pid == pid)
            {
                return Some(w);
            }
            if let Ok(Some(fg)) = self.core.desktop.foreground()
                && Some(fg.window_id.as_str()) != before
            {
                return Some(fg);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        None
    }

    fn open_app(&self, name: &str) -> Result<Done, Refusal> {
        if self.core.with(|s| s.policy.is_excluded(name)) {
            return Err(Refusal::refused(
                ActErrorCode::ExcludedApp,
                "the user excluded this app from Aeris",
            ));
        }
        let before = self.core.desktop.foreground().ok().flatten();
        let pid = self.core.desktop.open_app(name).map_err(platform_refusal)?;
        let foreground = self.wait_for_window(pid, before.as_ref().map(|w| w.window_id.as_str()));
        Ok(Done {
            via: ActVia::Shell,
            foreground,
        })
    }

    fn open_url(&self, url: &str) -> Result<Done, Refusal> {
        let before = self.core.desktop.foreground().ok().flatten();
        self.core.desktop.open_url(url).map_err(platform_refusal)?;
        let foreground = self.wait_for_window(None, before.as_ref().map(|w| w.window_id.as_str()));
        Ok(Done {
            via: ActVia::Shell,
            foreground,
        })
    }

    fn switch_window(
        &self,
        window_id: Option<&str>,
        title: Option<&str>,
        process: Option<&str>,
    ) -> Result<Done, Refusal> {
        let window = self.find_window(window_id, title, process)?;
        self.core.with(|s| s.policy.check_window(&window))?;
        if !self.control() {
            // Background mode works on the window where it is; nothing comes to the front.
            return Ok(Done {
                via: ActVia::None,
                foreground: Some(window),
            });
        }
        match self.core.desktop.activate(&window.window_id) {
            Ok(()) => {}
            Err(e) if e.kind == ErrorKind::Unsupported => self.activate_by_click(&window)?,
            Err(e) => return Err(platform_refusal(e)),
        }
        let foreground = self
            .core
            .desktop
            .foreground()
            .ok()
            .flatten()
            .or(Some(window));
        Ok(Done {
            via: ActVia::WindowApi,
            foreground,
        })
    }

    /// Windows refused to bring the window forward: click its top edge, like a person would.
    fn activate_by_click(&self, window: &WindowInfo) -> Result<(), Refusal> {
        let b = window.bounds;
        let p = Point {
            x: (b.x + b.w / 2.0).floor(),
            y: (b.y + 3.0).floor(),
        };
        let under = self
            .core
            .desktop
            .window_at(p)
            .map_err(platform_refusal)?
            .ok_or_else(|| Refusal::stale(ActErrorCode::OffTarget, "the window is not visible"))?;
        if under.window_id != window.window_id {
            return Err(Refusal::stale(
                ActErrorCode::OffTarget,
                "another window covers the one to switch to",
            ));
        }
        self.real_click(p, MouseButton::Left, 1)?;
        self.pause(150)?;
        match self.core.desktop.foreground() {
            Ok(Some(fg)) if fg.window_id == window.window_id => Ok(()),
            _ => Err(Refusal::failed(
                ActErrorCode::PlatformError,
                "Windows did not bring the window to the front",
            )),
        }
    }

    fn window(&self, command: WindowCommand, window_id: Option<&str>) -> Result<Done, Refusal> {
        let window = match window_id {
            Some(id) => self
                .core
                .desktop
                .window(id)
                .map_err(platform_refusal)?
                .ok_or_else(|| Refusal::stale(ActErrorCode::OffTarget, "that window is gone"))?,
            None => self.foreground()?,
        };
        self.guard_window(&window)?;
        self.core
            .desktop
            .window_command(&window.window_id, command)
            .map_err(platform_refusal)?;
        Done::via(ActVia::WindowApi)
    }

    // ------------------------------------------------------------------ targets
    fn seen_element(&self, t: &ElementTarget) -> Result<UiElement, Refusal> {
        self.core
            .with(|s| {
                s.snapshots
                    .get(&t.snapshot)
                    .and_then(|snap| snap.elements.iter().find(|e| e.id == t.element).cloned())
            })
            .ok_or_else(|| {
                Refusal::stale(
                    ActErrorCode::StaleTarget,
                    "that element list is too old; observe the screen again",
                )
            })
    }

    /// The element as it is now: same identity, visible, enabled, not a password field, in a
    /// window Aeris may touch and inside the task's scope. Returns the seen element, the fresh
    /// rect and its window.
    fn live_element(
        &self,
        t: &ElementTarget,
    ) -> Result<(UiElement, aeris_protocol::Rect, WindowInfo), Refusal> {
        let seen = self.seen_element(t)?;
        let probe = self
            .core
            .desktop
            .probe(&t.snapshot, &t.element)
            .map_err(platform_refusal)?;
        let rect = match revalidate(&seen, &probe) {
            Revalidation::Valid { rect } => rect,
            Revalidation::Stale(why) => return Err(Refusal::stale(ActErrorCode::StaleTarget, why)),
            Revalidation::Disabled => {
                return Err(Refusal::failed(
                    ActErrorCode::ElementDisabled,
                    "the element is disabled",
                ));
            }
            Revalidation::Password => {
                return Err(Refusal::refused(
                    ActErrorCode::PasswordField,
                    "Aeris never acts on password fields",
                ));
            }
        };
        let window_id = probe.window_id.ok_or_else(|| {
            Refusal::stale(ActErrorCode::StaleTarget, "the element's window is gone")
        })?;
        let window = self
            .core
            .desktop
            .window(&window_id)
            .map_err(platform_refusal)?
            .ok_or_else(|| {
                Refusal::stale(ActErrorCode::StaleTarget, "the element's window is gone")
            })?;
        self.guard_window(&window)?;
        Ok((seen, rect, window))
    }

    /// A physical point for a target, verified fresh: elements are revalidated and must not be
    /// covered; frame points must show the same pixels as when the engine saw them.
    fn point_of(&self, target: &Target) -> Result<(Point, WindowInfo), Refusal> {
        match target {
            Target::Element(t) => {
                let (_, rect, window) = self.live_element(t)?;
                let p = rect.center();
                let p = Point {
                    x: p.x.floor(),
                    y: p.y.floor(),
                };
                let under = self.window_at(p)?;
                if under.window_id != window.window_id && under.app.pid != window.app.pid {
                    return Err(Refusal::stale(
                        ActErrorCode::OffTarget,
                        "another window covers the element",
                    ));
                }
                Ok((p, under))
            }
            Target::Point(t) => self.fresh_point(t),
        }
    }

    fn window_at(&self, p: Point) -> Result<WindowInfo, Refusal> {
        let window = self
            .core
            .desktop
            .window_at(p)
            .map_err(platform_refusal)?
            .ok_or_else(|| {
                Refusal::stale(ActErrorCode::OffTarget, "there is no window at that point")
            })?;
        self.guard_window(&window)?;
        Ok(window)
    }

    fn fresh_point(&self, t: &PointTarget) -> Result<(Point, WindowInfo), Refusal> {
        let stale = |why: &str| Refusal::stale(ActErrorCode::StaleTarget, why);
        let (geometry, reference, captured_ms, source) = self
            .core
            .with(|s| {
                s.frames.get(&t.frame).map(|f| {
                    (
                        f.geometry.clone(),
                        f.luma.clone(),
                        f.captured_ms,
                        f.source.clone(),
                    )
                })
            })
            .ok_or_else(|| stale("that screenshot is too old; observe the screen again"))?;
        if now_ms() - captured_ms > FRAME_MAX_AGE_MS {
            return Err(stale(
                "that screenshot is too old; observe the screen again",
            ));
        }
        if let Source::Window { id } = &source {
            let moved = match self.core.desktop.window(id) {
                Ok(Some(w)) => w.bounds != geometry.region,
                _ => true,
            };
            if moved {
                return Err(stale("the window moved or closed since the screenshot"));
            }
        }
        let p = geometry.to_physical(t.point);
        let center = geometry.to_frame(p);
        let (bx, by, bw, bh) =
            pixels::patch_bounds(geometry.width, geometry.height, center, PATCH_RADIUS)
                .ok_or_else(|| stale("the point is outside the screenshot"))?;
        let scale = geometry.scale();
        let r = geometry.region;
        let patch = aeris_protocol::Rect::new(
            (r.x + f64::from(bx) / scale).floor(),
            (r.y + f64::from(by) / scale).floor(),
            (f64::from(bw) / scale).ceil().max(1.0),
            (f64::from(bh) / scale).ceil().max(1.0),
        );
        let fresh = self.core.desktop.capture(patch).map_err(platform_refusal)?;
        self.core.with(|s| s.last_capture_ms = now_ms());
        let fresh = pixels::luma(&pixels::downscale_to_rgb(&fresh, bw, bh));
        let check = pixels::compare_patch(&reference, (bx, by, bw, bh), &fresh)
            .ok_or_else(|| stale("could not verify the point on screen"))?;
        if check.is_stale() {
            return Err(stale(
                "the screen changed at that point since the screenshot; observe again",
            ));
        }
        let window = self.window_at(p)?;
        Ok((p, window))
    }

    // ------------------------------------------------------------------ element actions
    fn element(&self, t: &ElementTarget, op: ElementOp<'_>) -> Result<Done, Refusal> {
        self.live_element(t)?;
        perception::record_baseline(self.core);
        self.check()?;
        let via = self
            .core
            .desktop
            .element_op(&t.snapshot, &t.element, op)
            .map_err(|e| {
                if e.kind == ErrorKind::Unsupported && !self.control() {
                    needs_real_input("This app does not accept that action in the background; it")
                } else {
                    platform_refusal(e)
                }
            })?;
        Done::via(via)
    }

    // ------------------------------------------------------------------ real input
    fn real_click(&self, p: Point, button: MouseButton, count: u32) -> Result<(), Refusal> {
        let desktop = &self.core.desktop;
        desktop.move_pointer(p).map_err(platform_refusal)?;
        self.pause(40)?;
        for _ in 0..count {
            desktop.button(button, true).map_err(platform_refusal)?;
            self.pause(30)?;
            desktop.button(button, false).map_err(platform_refusal)?;
            self.pause(50)?;
        }
        Ok(())
    }

    fn click(&self, target: &Target, button: MouseButton, count: u32) -> Result<Done, Refusal> {
        if !self.control() {
            // A plain left click on an element can often be done through accessibility.
            let Target::Element(t) = target else {
                return Err(needs_real_input("Clicking a point on the screen"));
            };
            if button != MouseButton::Left || count != 1 {
                return Err(needs_real_input("This kind of click"));
            }
            let seen = self.seen_element(t)?;
            let op = [
                (ElementAction::Invoke, ElementOp::Invoke),
                (ElementAction::Toggle, ElementOp::Toggle),
                (ElementAction::Select, ElementOp::Select),
                (ElementAction::Expand, ElementOp::Expand),
            ]
            .into_iter()
            .find(|(a, _)| seen.actions.contains(a))
            .map(|(_, op)| op)
            .ok_or_else(|| needs_real_input("Clicking this element"))?;
            return self.element(t, op);
        }
        let (p, _) = self.point_of(target)?;
        perception::record_baseline(self.core);
        self.check()?;
        self.real_click(p, button, count)?;
        Done::via(ActVia::InputMouse)
    }

    fn drag(&self, from: &Target, to: &Target) -> Result<Done, Refusal> {
        if !self.control() {
            return Err(needs_real_input("Dragging"));
        }
        let (a, _) = self.point_of(from)?;
        let (b, _) = self.point_of(to)?;
        perception::record_baseline(self.core);
        let desktop = &self.core.desktop;
        desktop.move_pointer(a).map_err(platform_refusal)?;
        self.pause(60)?;
        desktop
            .button(MouseButton::Left, true)
            .map_err(platform_refusal)?;
        self.pause(80)?;
        const STEPS: u32 = 12;
        for i in 1..=STEPS {
            let f = f64::from(i) / f64::from(STEPS);
            let p = Point {
                x: (a.x + (b.x - a.x) * f).round(),
                y: (a.y + (b.y - a.y) * f).round(),
            };
            desktop.move_pointer(p).map_err(platform_refusal)?;
            self.pause(16)?;
        }
        self.pause(60)?;
        desktop
            .button(MouseButton::Left, false)
            .map_err(platform_refusal)?;
        Done::via(ActVia::InputMouse)
    }

    fn scroll(
        &self,
        target: Option<&Target>,
        direction: ScrollDirection,
        amount: u32,
    ) -> Result<Done, Refusal> {
        if !self.control() {
            return match target {
                Some(Target::Element(t)) => self.element(t, ElementOp::Scroll(direction, amount)),
                _ => Err(needs_real_input("Scrolling without an element")),
            };
        }
        match target {
            Some(target) => {
                let (p, _) = self.point_of(target)?;
                self.core
                    .desktop
                    .move_pointer(p)
                    .map_err(platform_refusal)?;
                self.pause(30)?;
            }
            None => {
                let p = self.core.desktop.cursor().map_err(platform_refusal)?;
                self.window_at(p)?;
            }
        }
        perception::record_baseline(self.core);
        self.check()?;
        self.core
            .desktop
            .wheel(direction, amount)
            .map_err(platform_refusal)?;
        Done::via(ActVia::InputMouse)
    }

    fn refuse_password_focus(&self) -> Result<(), Refusal> {
        match self.core.desktop.focused() {
            Ok(Some(probe)) if probe.password => Err(Refusal::refused(
                ActErrorCode::PasswordField,
                "Aeris never types into password fields",
            )),
            Ok(_) => Ok(()),
            // Unknown focus: do not type blind.
            Err(e) => Err(Refusal::failed(
                ActErrorCode::PlatformError,
                format!("could not check the focused field: {}", e.message),
            )),
        }
    }

    fn type_text(&self, text: &str, target: Option<&Target>) -> Result<Done, Refusal> {
        if !self.control() {
            return match target {
                Some(Target::Element(t)) => self.element(t, ElementOp::TypeText(text)),
                _ => Err(needs_real_input("Typing without a target field")),
            };
        }
        let window = match target {
            Some(Target::Element(t)) => self.focus_element(t)?,
            Some(target) => {
                let (p, window) = self.point_of(target)?;
                self.real_click(p, MouseButton::Left, 1)?;
                self.pause(80)?;
                window
            }
            None => {
                let window = self.foreground()?;
                self.guard_window(&window)?;
                window
            }
        };
        self.refuse_password_focus()?;
        perception::record_baseline(self.core);
        let chars: Vec<char> = text.chars().collect();
        for chunk in chars.chunks(TYPE_CHUNK) {
            self.check()?;
            let fg = self.foreground()?;
            if fg.window_id != window.window_id && fg.app.pid != window.app.pid {
                return Err(Refusal::stale(
                    ActErrorCode::OffTarget,
                    "the window in front changed while typing",
                ));
            }
            let piece: String = chunk.iter().collect();
            self.core
                .desktop
                .type_text(&piece)
                .map_err(platform_refusal)?;
        }
        Done::via(ActVia::InputKeyboard)
    }

    /// Put the keyboard focus on an element: accessibility focus first, a real click on it when
    /// the app ignores that or its window does not come to the front.
    fn focus_element(&self, t: &ElementTarget) -> Result<WindowInfo, Refusal> {
        let (_, _, window) = self.live_element(t)?;
        let focused = match self
            .core
            .desktop
            .element_op(&t.snapshot, &t.element, ElementOp::Focus)
        {
            Ok(_) => {
                self.pause(60)?;
                matches!(self.core.desktop.foreground(), Ok(Some(fg)) if fg.window_id == window.window_id || fg.app.pid == window.app.pid)
            }
            Err(e) if e.kind == ErrorKind::Unsupported => false,
            Err(e) => return Err(platform_refusal(e)),
        };
        if !focused {
            let (p, _) = self.point_of(&Target::Element(t.clone()))?;
            self.real_click(p, MouseButton::Left, 1)?;
            self.pause(80)?;
        }
        Ok(window)
    }

    fn key(&self, keys: &str, repeat: u32) -> Result<Done, Refusal> {
        if !self.control() {
            return Err(needs_real_input("Pressing keys"));
        }
        let combo = KeyCombo::from_str(keys)
            .map_err(|e| Refusal::refused(ActErrorCode::InvalidAction, e.to_string()))?;
        if let Some(reason) = combo.host_denied_reason() {
            return Err(Refusal::refused(ActErrorCode::InvalidAction, reason));
        }
        let window = self.foreground()?;
        self.guard_window(&window)?;
        if writes_text(&combo) {
            self.refuse_password_focus()?;
        }
        perception::record_baseline(self.core);
        for _ in 0..repeat {
            self.check()?;
            self.core.desktop.key(&combo).map_err(platform_refusal)?;
            self.pause(25)?;
        }
        Done::via(ActVia::InputKeyboard)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn character_keys_without_shortcut_modifiers_write_text() {
        let combo = |k: &str| {
            KeyCombo::from_str(k).unwrap_or(KeyCombo {
                modifiers: vec![],
                key: None,
            })
        };
        assert!(writes_text(&combo("a")));
        assert!(writes_text(&combo("shift+a")));
        assert!(!writes_text(&combo("ctrl+a")));
        assert!(!writes_text(&combo("tab")));
        assert!(!writes_text(&combo("enter")));
        assert!(!writes_text(&combo("alt+f4")));
    }
}
