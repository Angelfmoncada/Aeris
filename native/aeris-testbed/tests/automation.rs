//! Native automation tests: the real Windows adapter against the real testbed app.
//!
//! They open windows on the desktop, and the `real_input_*` ones move the mouse and type, so
//! they are ignored by default. Run them on a desktop nobody is using at that moment:
//! `cargo test -p aeris-testbed -- --ignored --test-threads=1`
#![cfg(windows)]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::print_stdout)] // a panic is the failure report

use std::collections::HashSet;
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use aeris_platform::{
    Bgra, Desktop, DesktopEvent, ElementOp, ErrorKind, KeyCombo, Revalidation, TreeLimits,
    revalidate,
};
use aeris_platform_windows::WindowsDesktop;
use aeris_protocol::{
    ActVia, ElementAction, ElementSnapshot, MouseButton, Point, Rect, ScrollDirection, UiElement,
    WindowCommand,
};
use serde_json::Value;
use windows::Win32::System::SystemInformation::GetTickCount;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

const WAIT: Duration = Duration::from_secs(5);

/// One test at a time drives the desktop (cargo runs tests in parallel by default).
static DESKTOP: Mutex<()> = Mutex::new(());

fn exclusive() -> MutexGuard<'static, ()> {
    DESKTOP.lock().unwrap_or_else(|p| p.into_inner())
}

struct Testbed {
    child: Child,
    events: Receiver<Value>,
    early: Mutex<Vec<Value>>,
    window_id: String,
    pid: u32,
    canvas: Rect,
    rgb: [u8; 3],
}

impl Testbed {
    fn start(args: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_aeris-testbed"))
            .args(args)
            .stdout(Stdio::piped())
            .spawn()
            .expect("the testbed starts");
        let stdout = child.stdout.take().expect("piped stdout");
        let (tx, events) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Ok(value) = serde_json::from_str::<Value>(&line)
                    && tx.send(value).is_err()
                {
                    break;
                }
            }
        });
        let mut early = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(10);
        let ready = loop {
            let event = events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .expect("the testbed reports ready");
            if event["event"] == "ready" {
                break event;
            }
            early.push(event);
        };
        let c = &ready["canvas"];
        let n = |v: &Value| v.as_f64().expect("number");
        Self {
            child,
            events,
            early: Mutex::new(early),
            window_id: ready["window_id"].as_str().expect("window id").to_string(),
            pid: ready["pid"].as_u64().expect("pid") as u32,
            canvas: Rect::new(n(&c["x"]), n(&c["y"]), n(&c["w"]), n(&c["h"])),
            rgb: [0, 1, 2].map(|i| ready["rgb"][i].as_u64().expect("rgb") as u8),
        }
    }

    /// The next event that satisfies `pred` (earlier non-matching events are skipped).
    fn next_where(&self, what: &str, pred: impl Fn(&Value) -> bool) -> Value {
        {
            let mut early = self.early.lock().unwrap();
            if let Some(i) = early.iter().position(&pred) {
                return early.remove(i);
            }
        }
        let deadline = Instant::now() + WAIT;
        loop {
            match self
                .events
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Ok(v) if pred(&v) => return v,
                Ok(_) => {}
                Err(_) => panic!("the testbed did not report {what} within {WAIT:?}"),
            }
        }
    }

    fn next(&self, event: &str) -> Value {
        self.next_where(event, |v| v["event"] == event)
    }

    fn text(&self, control: &str, expected: &str) {
        self.next_where(&format!("{control} = {expected:?}"), |v| {
            v["event"] == "text" && v["control"] == control && v["text"] == expected
        });
    }

    /// Events reported during `period` (used to prove that nothing happened).
    fn during(&self, period: Duration) -> Vec<Value> {
        let deadline = Instant::now() + period;
        let mut seen = std::mem::take(&mut *self.early.lock().unwrap());
        while let Ok(v) = self
            .events
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            seen.push(v);
        }
        seen
    }

    fn canvas_point(&self, fx: f64, fy: f64) -> Point {
        Point {
            x: (self.canvas.x + self.canvas.w * fx).round(),
            y: (self.canvas.y + self.canvas.h * fy).round(),
        }
    }
}

impl Drop for Testbed {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn find<'a>(snap: &'a ElementSnapshot, automation_id: &str, name: &str) -> &'a UiElement {
    snap.elements
        .iter()
        .find(|e| e.automation_id.as_deref() == Some(automation_id))
        .or_else(|| {
            snap.elements
                .iter()
                .find(|e| e.name.as_deref().is_some_and(|n| n.starts_with(name)))
        })
        .unwrap_or_else(|| {
            let seen: Vec<_> = snap
                .elements
                .iter()
                .map(|e| format!("{} {} {:?} {:?}", e.id, e.role, e.name, e.automation_id))
                .collect();
            panic!("no element {automation_id}/{name} in {seen:#?}")
        })
}

/// Share of pixels that have the testbed's marker colour.
fn marker_fraction(img: &Bgra, rgb: [u8; 3]) -> f64 {
    let near = |a: u8, b: u8| a.abs_diff(b) <= 6;
    let pixels = img.data().len() / 4;
    let hits = img
        .data()
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| near(p[2], rgb[0]) && near(p[1], rgb[1]) && near(p[0], rgb[2]))
        .count();
    hits as f64 / pixels.max(1) as f64
}

fn wait_until<T>(what: &str, timeout: Duration, mut probe: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(value) = probe() {
            return value;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Milliseconds since the last input on this desktop (the user's or injected).
fn idle_ms() -> u32 {
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: `info` is a valid LASTINPUTINFO with cbSize set.
    let ok = unsafe { GetLastInputInfo(&mut info) }.as_bool();
    // SAFETY: no arguments.
    if ok {
        unsafe { GetTickCount() }.wrapping_sub(info.dwTime)
    } else {
        0
    }
}

/// Tests that use or watch the real mouse and keyboard share them with whoever sits at the
/// computer: they wait for a quiet desktop and refuse to run while someone is using it.
fn require_idle_desktop() {
    let deadline = Instant::now() + Duration::from_secs(20);
    while idle_ms() < 3_000 {
        assert!(
            Instant::now() < deadline,
            "the desktop is in use (input in the last 3 s): run the real-input tests on an idle desktop"
        );
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn click(desktop: &WindowsDesktop, p: Point) {
    desktop.move_pointer(p).unwrap();
    desktop.button(MouseButton::Left, true).unwrap();
    std::thread::sleep(Duration::from_millis(30));
    desktop.button(MouseButton::Left, false).unwrap();
}

fn is_front(desktop: &WindowsDesktop, bed: &Testbed) -> bool {
    desktop
        .foreground()
        .unwrap()
        .is_some_and(|w| w.window_id == bed.window_id)
}

/// Real keyboard input goes to whatever is in front: never type unless it is the testbed.
fn assert_front(desktop: &WindowsDesktop, bed: &Testbed) {
    assert!(
        is_front(desktop, bed),
        "the testbed is not in front: refusing to send real input"
    );
}

fn bring_to_front(desktop: &WindowsDesktop, bed: &Testbed) {
    if desktop.activate(&bed.window_id).is_err() {
        // Windows refused activation: click the title bar, as the host does in control mode.
        let w = desktop
            .window(&bed.window_id)
            .unwrap()
            .expect("testbed window");
        click(
            desktop,
            Point {
                x: w.bounds.x + w.bounds.w / 2.0,
                y: w.bounds.y + 12.0,
            },
        );
    }
    wait_until("the testbed in front", Duration::from_secs(2), || {
        is_front(desktop, bed).then_some(())
    });
}

// ---------------------------------------------------------------- background (no real input)

#[test]
#[ignore = "opens a window on the real desktop"]
fn snapshot_reads_the_testbed_controls() {
    let _one = exclusive();
    let desktop = WindowsDesktop::new().unwrap();
    let bed = Testbed::start(&[]);
    let snap = desktop
        .snapshot(Some(&bed.window_id), TreeLimits::default())
        .unwrap();
    let window = snap.window.as_ref().expect("window info");
    assert_eq!(window.app.pid, bed.pid);
    assert_eq!(window.app.process_name, "aeris-testbed.exe");
    assert_eq!(window.title.as_deref(), Some("Aeris Testbed"));
    assert_eq!(window.elevated, Some(false));

    let apply = find(&snap, "101", "Apply");
    assert_eq!(apply.role, "button");
    assert!(apply.actions.contains(&ElementAction::Invoke), "{apply:?}");
    assert!(apply.enabled);
    let remember = find(&snap, "102", "Remember");
    assert_eq!(remember.role, "checkbox");
    assert!(remember.actions.contains(&ElementAction::Toggle));
    assert_eq!(remember.checked, Some(false));
    // UI Automation presents a multi-line edit control as a document.
    let notes = find(&snap, "105", "Notes");
    assert_eq!(notes.role, "document", "{notes:?}");
    let name = find(&snap, "103", "Name");
    assert_eq!(name.role, "edit");
    assert!(name.actions.contains(&ElementAction::SetValue), "{name:?}");

    let password = find(&snap, "104", "Password");
    assert_eq!(password.password, Some(true));
    assert_eq!(password.value, None);
    assert!(!password.actions.contains(&ElementAction::SetValue));
    assert_eq!(snap.hidden_password_fields, Some(1));
    assert!(!snap.truncated);
}

#[test]
#[ignore = "opens a window on the real desktop"]
fn background_actions_change_the_app_without_real_input() {
    let _one = exclusive();
    require_idle_desktop();
    let desktop = WindowsDesktop::new().unwrap();
    let bed = Testbed::start(&[]);
    let cursor = desktop.cursor().unwrap();
    let snap = desktop
        .snapshot(Some(&bed.window_id), TreeLimits::default())
        .unwrap();
    let s = snap.snapshot_id.as_str();

    let apply = find(&snap, "101", "Apply").clone();
    assert_eq!(
        desktop.element_op(s, &apply.id, ElementOp::Invoke).unwrap(),
        ActVia::UiaInvoke
    );
    assert_eq!(bed.next("clicked")["count"], 1);
    // The button renamed itself ("Apply again"): acting on what was observed is now refused.
    let probe = desktop.probe(s, &apply.id).unwrap();
    assert!(
        matches!(revalidate(&apply, &probe), Revalidation::Stale(_)),
        "{probe:?}"
    );

    let remember = find(&snap, "102", "Remember").clone();
    let probe = desktop.probe(s, &remember.id).unwrap();
    assert!(
        matches!(revalidate(&remember, &probe), Revalidation::Valid { .. }),
        "{probe:?}"
    );
    assert_eq!(
        probe.window_id.as_deref(),
        Some(bed.window_id.as_str()),
        "probe reports the top-level window"
    );
    assert_eq!(
        desktop
            .element_op(s, &remember.id, ElementOp::Toggle)
            .unwrap(),
        ActVia::UiaToggle
    );
    assert_eq!(bed.next("checked")["value"], true);

    let name = find(&snap, "103", "Name").clone();
    assert_eq!(
        desktop
            .element_op(s, &name.id, ElementOp::SetValue("Ada Lovelace"))
            .unwrap(),
        ActVia::UiaValue
    );
    bed.text("name", "Ada Lovelace");

    let notes = find(&snap, "105", "Notes").clone();
    let via = desktop
        .element_op(s, &notes.id, ElementOp::TypeText("hola\nmundo ñ ✓"))
        .unwrap();
    assert_eq!(via, ActVia::WindowApi);
    bed.text("notes", "hola\r\nmundo ñ ✓");

    let password = find(&snap, "104", "Password").clone();
    for op in [ElementOp::SetValue("secret"), ElementOp::TypeText("secret")] {
        let err = desktop.element_op(s, &password.id, op).unwrap_err();
        assert_eq!(err.kind, ErrorKind::PasswordField, "{err:?}");
    }
    let leaked: Vec<_> = bed
        .during(Duration::from_millis(300))
        .into_iter()
        .filter(|v| v["event"] == "password")
        .collect();
    assert!(leaked.is_empty(), "the password field changed: {leaked:?}");

    assert_eq!(
        desktop.cursor().unwrap(),
        cursor,
        "background actions must not move the mouse"
    );
}

#[test]
#[ignore = "opens a window on the real desktop"]
fn capture_sees_the_window_and_private_window_capture_works() {
    let _one = exclusive();
    let desktop = WindowsDesktop::new().unwrap();
    let bed = Testbed::start(&["--topmost"]);
    std::thread::sleep(Duration::from_millis(400)); // first paint
    let screen = desktop.capture(bed.canvas).unwrap();
    assert_eq!(
        (screen.width(), screen.height()),
        (bed.canvas.w as u32, bed.canvas.h as u32)
    );
    let on_screen = marker_fraction(&screen, bed.rgb);
    assert!(on_screen > 0.9, "canvas colour on screen: {on_screen:.3}");

    let (pixels, rect) = desktop.capture_window(&bed.window_id).unwrap();
    assert_eq!(
        (pixels.width(), pixels.height()),
        (rect.w as u32, rect.h as u32)
    );
    let in_window = marker_fraction(&pixels, bed.rgb);
    assert!(
        in_window > 0.15,
        "canvas colour in the window capture: {in_window:.3}"
    );
}

#[test]
#[ignore = "opens a window on the real desktop"]
fn windows_excluded_from_capture_are_invisible_to_it() {
    let _one = exclusive();
    let desktop = WindowsDesktop::new().unwrap();
    let bed = Testbed::start(&["--topmost", "--exclude-from-capture"]);
    assert_eq!(bed.next("excluded")["ok"], true);
    std::thread::sleep(Duration::from_millis(400));
    let screen = desktop.capture(bed.canvas).unwrap();
    let seen = marker_fraction(&screen, bed.rgb);
    assert!(
        seen < 0.01,
        "an excluded window showed up in a capture ({seen:.3})"
    );
}

#[test]
#[ignore = "opens a window on the real desktop"]
fn windows_are_listed_found_and_closed() {
    let _one = exclusive();
    let desktop = WindowsDesktop::new().unwrap();
    let bed = Testbed::start(&["--topmost"]);
    let listed = desktop.windows().unwrap();
    let mine = listed
        .iter()
        .find(|w| w.window_id == bed.window_id)
        .expect("the testbed is listed");
    assert_eq!(mine.app.process_name, "aeris-testbed.exe");
    assert!(mine.display_id.is_some());
    assert!(desktop.window(&bed.window_id).unwrap().is_some());

    let center = bed.canvas_point(0.5, 0.5);
    let under = desktop
        .window_at(center)
        .unwrap()
        .expect("a window under the canvas");
    assert_eq!(under.window_id, bed.window_id);
    let displays = desktop.displays().unwrap();
    assert!(displays.iter().any(|d| d.primary));
    assert!(displays.iter().any(|d| d.bounds.contains(center)));

    desktop
        .window_command(&bed.window_id, WindowCommand::Close)
        .unwrap();
    bed.next("closed");
    wait_until("the window to disappear", WAIT, || {
        desktop
            .window(&bed.window_id)
            .unwrap()
            .is_none()
            .then_some(())
    });
    assert_eq!(
        desktop.activate(&bed.window_id).unwrap_err().kind,
        ErrorKind::Stale
    );
}

// ---------------------------------------------------------------- real input (control mode)

#[test]
#[ignore = "moves the real mouse and types: run on an idle desktop"]
fn real_input_clicks_types_scrolls_and_drags() {
    let _one = exclusive();
    require_idle_desktop();
    let desktop = WindowsDesktop::new().unwrap();
    let bed = Testbed::start(&["--topmost"]);
    let start = desktop.cursor().unwrap();
    bring_to_front(&desktop, &bed);
    let snap = desktop
        .snapshot(Some(&bed.window_id), TreeLimits::default())
        .unwrap();

    click(&desktop, find(&snap, "101", "Apply").rect.center());
    assert_eq!(bed.next("clicked")["count"], 1);

    click(&desktop, find(&snap, "105", "Notes").rect.center());
    assert_front(&desktop, &bed);
    desktop.type_text("Hola ñ ✓ 😀\nline 2").unwrap();
    bed.text("notes", "Hola ñ ✓ 😀\r\nline 2");
    assert_front(&desktop, &bed);
    desktop
        .key(&"shift+home".parse::<KeyCombo>().unwrap())
        .unwrap();
    desktop.type_text("z").unwrap();
    bed.text("notes", "Hola ñ ✓ 😀\r\nz");
    desktop
        .key(&"backspace".parse::<KeyCombo>().unwrap())
        .unwrap();
    bed.text("notes", "Hola ñ ✓ 😀\r\n");

    desktop.move_pointer(bed.canvas_point(0.5, 0.5)).unwrap();
    desktop.wheel(ScrollDirection::Down, 3).unwrap();
    let wheel = bed.next("wheel");
    assert_eq!(
        (wheel["axis"].as_str(), wheel["delta"].as_i64()),
        (Some("v"), Some(-360))
    );

    let (a, b) = (bed.canvas_point(0.1, 0.2), bed.canvas_point(0.6, 0.7));
    desktop.move_pointer(a).unwrap();
    desktop.button(MouseButton::Left, true).unwrap();
    for step in 1..=10 {
        let t = f64::from(step) / 10.0;
        desktop
            .move_pointer(Point {
                x: (a.x + (b.x - a.x) * t).round(),
                y: (a.y + (b.y - a.y) * t).round(),
            })
            .unwrap();
        std::thread::sleep(Duration::from_millis(10));
    }
    desktop.button(MouseButton::Left, false).unwrap();
    let down = bed.next_where("mouse down", |v| {
        v["event"] == "mouse" && v["kind"] == "down"
    });
    let up = bed.next_where("mouse up", |v| v["event"] == "mouse" && v["kind"] == "up");
    let at = |v: &Value| Point {
        x: v["x"].as_f64().unwrap(),
        y: v["y"].as_f64().unwrap(),
    };
    assert_eq!(at(&down), a, "drag start");
    assert_eq!(at(&up), b, "drag end");

    // Whatever Aeris still holds is released (and reported) on stop.
    desktop.move_pointer(bed.canvas_point(0.5, 0.5)).unwrap();
    desktop.button(MouseButton::Left, true).unwrap();
    bed.next_where("mouse down", |v| {
        v["event"] == "mouse" && v["kind"] == "down"
    });
    assert_eq!(desktop.release_all(), vec!["mouse_left".to_string()]);
    bed.next_where("mouse up", |v| v["event"] == "mouse" && v["kind"] == "up");
    assert!(desktop.release_all().is_empty());

    desktop.move_pointer(start).unwrap();
}

#[test]
#[ignore = "sends real key presses"]
fn hotkeys_fire_and_conflicts_are_reported() {
    let _one = exclusive();
    require_idle_desktop();
    let desktop = WindowsDesktop::new().unwrap();
    let (tx, rx) = mpsc::channel();
    desktop.set_event_sink(Arc::new(move |e| {
        let _ = tx.send(e);
    }));
    let combo: KeyCombo = "ctrl+alt+shift+f12".parse().unwrap();
    assert!(desktop.register_hotkeys(&[(7, combo.clone())]).is_empty());
    desktop.key(&combo).unwrap();
    let event = rx.recv_timeout(WAIT).expect("hotkey event");
    assert_eq!(event, DesktopEvent::Hotkey(7));

    let other = WindowsDesktop::new().unwrap();
    let failures = other.register_hotkeys(&[(8, combo)]);
    assert_eq!(failures.len(), 1, "a taken hotkey must be reported");
    assert!(desktop.register_hotkeys(&[]).is_empty());
}

#[test]
#[ignore = "moves the real mouse"]
fn input_monitor_arms_and_ignores_aeris_input() {
    let _one = exclusive();
    require_idle_desktop();
    let desktop = WindowsDesktop::new().unwrap();
    let (tx, rx) = mpsc::channel();
    desktop.set_event_sink(Arc::new(move |e| {
        let _ = tx.send(e);
    }));
    let start = desktop.cursor().unwrap();
    let primary = desktop
        .displays()
        .unwrap()
        .into_iter()
        .find(|d| d.primary)
        .expect("primary display");
    desktop.arm_input_monitor(true).unwrap();
    desktop.move_pointer(primary.bounds.center()).unwrap();
    desktop.key(&"shift".parse::<KeyCombo>().unwrap()).unwrap();
    std::thread::sleep(Duration::from_millis(400));
    let seen: Vec<_> = rx.try_iter().collect();
    desktop.arm_input_monitor(false).unwrap();
    desktop.move_pointer(start).unwrap();
    assert!(
        seen.is_empty(),
        "Aeris's own input was taken for the user's: {seen:?}"
    );
}

#[test]
#[ignore = "opens Character Map on the real desktop"]
fn opens_apps_by_command_and_by_start_menu_name() {
    let _one = exclusive();
    let desktop = WindowsDesktop::new().unwrap();
    let charmaps = || -> HashSet<String> {
        desktop
            .windows()
            .unwrap()
            .into_iter()
            .filter(|w| w.app.process_name == "charmap.exe")
            .map(|w| w.window_id)
            .collect()
    };
    let close_new = |before: &HashSet<String>| {
        let opened = wait_until(
            "a new Character Map window",
            Duration::from_secs(10),
            || charmaps().into_iter().find(|id| !before.contains(id)),
        );
        desktop
            .window_command(&opened, WindowCommand::Close)
            .unwrap();
        wait_until("Character Map to close", WAIT, || {
            desktop.window(&opened).unwrap().is_none().then_some(())
        });
    };

    let before = charmaps();
    assert!(
        desktop.open_app("charmap").unwrap().is_some(),
        "a program started by path has a process id"
    );
    close_new(&before);

    let before = charmaps();
    desktop
        .open_app("Character Map")
        .or_else(|_| desktop.open_app("Mapa de caracteres"))
        .unwrap();
    close_new(&before);

    for bad in [
        "C:\\Windows\\System32\\cmd.exe",
        "cmd /c echo hi",
        "https://example.com",
        "..\\x",
    ] {
        assert_eq!(
            desktop.open_app(bad).unwrap_err().kind,
            ErrorKind::LaunchFailed,
            "{bad}"
        );
    }
    assert_eq!(
        desktop
            .open_app("no app is called like this 42")
            .unwrap_err()
            .kind,
        ErrorKind::LaunchFailed
    );
}
