//! The testbed window: plain Win32 controls in a per-monitor DPI aware window, so every size
//! and position is in physical pixels, like the rest of Aeris.

use std::cell::RefCell;
use std::io::Write;

use serde_json::{Value, json};
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, COLOR_WINDOW, ClientToScreen, CreateSolidBrush, DEFAULT_GUI_FONT, DeleteObject,
    EndPaint, FillRect, GetStockObject, HBRUSH, PAINTSTRUCT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemServices::SS_LEFT;
use windows::Win32::UI::Controls::BST_CHECKED;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{ReleaseCapture, SetCapture};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, BM_GETCHECK, BN_CLICKED, BS_AUTOCHECKBOX, BS_PUSHBUTTON, CB_ADDSTRING,
    CB_GETCURSEL, CB_GETLBTEXT, CBN_SELCHANGE, CBS_DROPDOWNLIST, CreateWindowExW, DefWindowProcW,
    DispatchMessageW, EN_CHANGE, ES_AUTOHSCROLL, ES_AUTOVSCROLL, ES_MULTILINE, ES_PASSWORD,
    ES_WANTRETURN, GetMessageW, GetWindowTextLengthW, GetWindowTextW, HMENU, HWND_TOPMOST,
    IDC_ARROW, LoadCursorW, MSG, PostQuitMessage, RegisterClassW, SWP_NOMOVE, SWP_NOSIZE,
    SendMessageW, SetWindowDisplayAffinity, SetWindowPos, SetWindowTextW, TranslateMessage,
    WDA_EXCLUDEFROMCAPTURE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_COMMAND, WM_DESTROY, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEWHEEL, WM_PAINT, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WM_SETFONT, WNDCLASSW, WS_BORDER, WS_CHILD, WS_EX_CLIENTEDGE, WS_OVERLAPPEDWINDOW, WS_TABSTOP,
    WS_VISIBLE, WS_VSCROLL,
};
use windows_core::{PCWSTR, w};

/// Marker colour of the canvas; the capture tests look for it.
const CANVAS_RGB: (u8, u8, u8) = (32, 160, 96);
const CLIENT_W: i32 = 640;
const CLIENT_H: i32 = 560;
/// The canvas (client coordinates): mouse and wheel events there are reported.
const CANVAS: RECT = RECT {
    left: 16,
    top: 380,
    right: 624,
    bottom: 544,
};

const ID_LABEL: i32 = -1;
const ID_STATUS: i32 = 100;
const ID_APPLY: i32 = 101;
const ID_REMEMBER: i32 = 102;
const ID_NAME: i32 = 103;
const ID_PASSWORD: i32 = 104;
const ID_NOTES: i32 = 105;
const ID_COLOR: i32 = 106;

#[derive(Default)]
struct State {
    status: HWND,
    apply: HWND,
    applied: u32,
    brush: HBRUSH,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn emit(value: Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{value}");
    let _ = out.flush();
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn text_of(hwnd: HWND) -> String {
    // SAFETY: reading the text of one of our own controls into a sized buffer.
    unsafe {
        let len = GetWindowTextLengthW(hwnd).max(0) as usize;
        let mut buf = vec![0u16; len + 1];
        let n = GetWindowTextW(hwnd, &mut buf).max(0) as usize;
        String::from_utf16_lossy(&buf[..n])
    }
}

fn set_text(hwnd: HWND, text: &str) {
    let text = wide(text);
    // SAFETY: NUL-terminated text for one of our own controls.
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(text.as_ptr()));
    }
}

struct Spec<'a> {
    class: PCWSTR,
    text: &'a str,
    style: WINDOW_STYLE,
    ex: WINDOW_EX_STYLE,
    rect: (i32, i32, i32, i32),
    id: i32,
}

fn child(parent: HWND, module: HINSTANCE, spec: Spec<'_>) -> HWND {
    let text = wide(spec.text);
    let (x, y, cx, cy) = spec.rect;
    // SAFETY: a child control of our window; the control id travels as the menu handle, as
    // Win32 expects for child windows.
    let hwnd = unsafe {
        CreateWindowExW(
            spec.ex,
            spec.class,
            PCWSTR(text.as_ptr()),
            WS_CHILD | WS_VISIBLE | spec.style,
            x,
            y,
            cx,
            cy,
            Some(parent),
            Some(HMENU(spec.id as isize as *mut core::ffi::c_void)),
            Some(module),
            None,
        )
    }
    .unwrap_or_default();
    // SAFETY: giving our control the stock GUI font.
    unsafe {
        let font = GetStockObject(DEFAULT_GUI_FONT);
        SendMessageW(
            hwnd,
            WM_SETFONT,
            Some(WPARAM(font.0 as usize)),
            Some(LPARAM(1)),
        );
    }
    hwnd
}

fn build_controls(main: HWND, module: HINSTANCE) {
    let none = WINDOW_EX_STYLE(0);
    let label = |text: &str, y: i32| {
        let style = WINDOW_STYLE(SS_LEFT.0);
        child(
            main,
            module,
            Spec {
                class: w!("STATIC"),
                text,
                style,
                ex: none,
                rect: (16, y + 4, 96, 22),
                id: ID_LABEL,
            },
        )
    };
    let static_style = WINDOW_STYLE(SS_LEFT.0);
    let status = child(
        main,
        module,
        Spec {
            class: w!("STATIC"),
            text: "Ready",
            style: static_style,
            ex: none,
            rect: (16, 16, 400, 22),
            id: ID_STATUS,
        },
    );
    let apply = child(
        main,
        module,
        Spec {
            class: w!("BUTTON"),
            text: "Apply",
            style: WS_TABSTOP | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            ex: none,
            rect: (16, 48, 140, 30),
            id: ID_APPLY,
        },
    );
    child(
        main,
        module,
        Spec {
            class: w!("BUTTON"),
            text: "Remember",
            style: WS_TABSTOP | WINDOW_STYLE(BS_AUTOCHECKBOX as u32),
            ex: none,
            rect: (176, 52, 160, 24),
            id: ID_REMEMBER,
        },
    );
    label("Name:", 96);
    child(
        main,
        module,
        Spec {
            class: w!("EDIT"),
            text: "",
            style: WS_TABSTOP | WS_BORDER | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
            ex: WS_EX_CLIENTEDGE,
            rect: (120, 96, 300, 26),
            id: ID_NAME,
        },
    );
    label("Password:", 132);
    child(
        main,
        module,
        Spec {
            class: w!("EDIT"),
            text: "",
            style: WS_TABSTOP | WS_BORDER | WINDOW_STYLE((ES_PASSWORD | ES_AUTOHSCROLL) as u32),
            ex: WS_EX_CLIENTEDGE,
            rect: (120, 132, 300, 26),
            id: ID_PASSWORD,
        },
    );
    label("Color:", 168);
    let combo = child(
        main,
        module,
        Spec {
            class: w!("COMBOBOX"),
            text: "",
            style: WS_TABSTOP | WS_VSCROLL | WINDOW_STYLE(CBS_DROPDOWNLIST as u32),
            ex: none,
            rect: (120, 168, 200, 200),
            id: ID_COLOR,
        },
    );
    for color in ["Red", "Green", "Blue"] {
        let text = wide(color);
        // SAFETY: adding a NUL-terminated item to our own combo box (it copies the text).
        unsafe {
            SendMessageW(
                combo,
                CB_ADDSTRING,
                None,
                Some(LPARAM(text.as_ptr() as isize)),
            );
        }
    }
    label("Notes:", 210);
    child(
        main,
        module,
        Spec {
            class: w!("EDIT"),
            text: "",
            style: WS_TABSTOP
                | WS_VSCROLL
                | WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32),
            ex: WS_EX_CLIENTEDGE,
            rect: (120, 210, 480, 150),
            id: ID_NOTES,
        },
    );
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.status = status;
        s.apply = apply;
    });
}

fn on_command(wparam: WPARAM, lparam: LPARAM) {
    let id = (wparam.0 & 0xFFFF) as i32;
    let code = ((wparam.0 >> 16) & 0xFFFF) as u32;
    let control = HWND(lparam.0 as *mut core::ffi::c_void);
    match (id, code) {
        (ID_APPLY, BN_CLICKED) => {
            let (n, status, apply) = STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.applied += 1;
                (s.applied, s.status, s.apply)
            });
            set_text(status, &format!("Applied {n}"));
            if n == 1 {
                set_text(apply, "Apply again"); // a renamed control: revalidation must notice
            }
            emit(json!({"event": "clicked", "control": "apply", "count": n}));
        }
        (ID_REMEMBER, BN_CLICKED) => {
            // SAFETY: state query on our own checkbox.
            let state = unsafe { SendMessageW(control, BM_GETCHECK, None, None) };
            emit(
                json!({"event": "checked", "control": "remember", "value": state.0 == BST_CHECKED.0 as isize}),
            );
        }
        (ID_NAME, EN_CHANGE) => {
            emit(json!({"event": "text", "control": "name", "text": text_of(control)}))
        }
        (ID_NOTES, EN_CHANGE) => {
            emit(json!({"event": "text", "control": "notes", "text": text_of(control)}))
        }
        (ID_PASSWORD, EN_CHANGE) => {
            // SAFETY: length only; the password itself is never read.
            let length = unsafe { GetWindowTextLengthW(control) };
            emit(json!({"event": "password", "length": length}));
        }
        (ID_COLOR, CBN_SELCHANGE) => {
            let mut buf = [0u16; 64];
            // SAFETY: CB_GETLBTEXT writes the selected item (our short colour names) into `buf`.
            let n = unsafe {
                let index = SendMessageW(control, CB_GETCURSEL, None, None).0;
                SendMessageW(
                    control,
                    CB_GETLBTEXT,
                    Some(WPARAM(index as usize)),
                    Some(LPARAM(buf.as_mut_ptr() as isize)),
                )
                .0
            };
            let value = if n > 0 {
                String::from_utf16_lossy(&buf[..n as usize])
            } else {
                String::new()
            };
            emit(json!({"event": "selected", "control": "color", "value": value}));
        }
        _ => {}
    }
}

fn on_mouse(hwnd: HWND, msg: u32, lparam: LPARAM, down: bool) {
    let x = (lparam.0 & 0xFFFF) as u16 as i16 as i32;
    let y = ((lparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32;
    let mut p = POINT { x, y };
    // SAFETY: plain coordinate conversion and mouse capture on our own window.
    unsafe {
        let _ = ClientToScreen(hwnd, &mut p);
        if down {
            SetCapture(hwnd); // so the release arrives even outside the window (drags)
        } else {
            let _ = ReleaseCapture();
        }
    }
    let button = if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONUP) {
        "left"
    } else {
        "right"
    };
    emit(
        json!({"event": "mouse", "kind": if down { "down" } else { "up" }, "button": button, "x": p.x, "y": p.y}),
    );
}

fn paint(hwnd: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let brush = STATE.with(|s| s.borrow().brush);
    // SAFETY: standard WM_PAINT handling on our window.
    unsafe {
        let hdc = BeginPaint(hwnd, &mut ps);
        FillRect(hdc, &CANVAS, brush);
        let _ = EndPaint(hwnd, &ps);
    }
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_COMMAND => on_command(wparam, lparam),
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => on_mouse(hwnd, msg, lparam, true),
        WM_LBUTTONUP | WM_RBUTTONUP => on_mouse(hwnd, msg, lparam, false),
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            let delta = ((wparam.0 >> 16) & 0xFFFF) as u16 as i16;
            let axis = if msg == WM_MOUSEWHEEL { "v" } else { "h" };
            emit(json!({"event": "wheel", "axis": axis, "delta": delta}));
        }
        WM_PAINT => paint(hwnd),
        WM_DESTROY => {
            emit(json!({"event": "closed"}));
            // SAFETY: ends our message loop.
            unsafe { PostQuitMessage(0) };
        }
        // SAFETY: default handling for everything else.
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    LRESULT(0)
}

fn rgb((r, g, b): (u8, u8, u8)) -> COLORREF {
    COLORREF(u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16))
}

fn screen_rect(hwnd: HWND, r: RECT) -> Value {
    let (mut a, mut b) = (
        POINT {
            x: r.left,
            y: r.top,
        },
        POINT {
            x: r.right,
            y: r.bottom,
        },
    );
    // SAFETY: plain coordinate conversions on our window.
    unsafe {
        let _ = ClientToScreen(hwnd, &mut a);
        let _ = ClientToScreen(hwnd, &mut b);
    }
    json!({"x": a.x, "y": a.y, "w": b.x - a.x, "h": b.y - a.y})
}

fn arg_value(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

/// Options: `--title <text>`, `--topmost`, `--exclude-from-capture`.
pub fn run(args: Vec<String>) -> i32 {
    let title = arg_value(&args, "--title").unwrap_or_else(|| "Aeris Testbed".to_string());
    // SAFETY: process DPI awareness, set before any window exists.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    // SAFETY: module handle of this executable.
    let Ok(module) = (unsafe { GetModuleHandleW(None) }) else {
        return 1;
    };
    let module = HINSTANCE(module.0);
    // SAFETY: a brush owned by this process, deleted on exit.
    let brush = unsafe { CreateSolidBrush(rgb(CANVAS_RGB)) };
    STATE.with(|s| s.borrow_mut().brush = brush);
    let class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: module,
        lpszClassName: w!("AerisTestbed"),
        hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as isize as *mut core::ffi::c_void),
        // SAFETY: a stock system cursor.
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        ..Default::default()
    };
    // SAFETY: registering our window class.
    unsafe { RegisterClassW(&class) };
    let mut frame = RECT {
        left: 0,
        top: 0,
        right: CLIENT_W,
        bottom: CLIENT_H,
    };
    // SAFETY: computing the outer size for the wanted client size.
    let _ =
        unsafe { AdjustWindowRectEx(&mut frame, WS_OVERLAPPEDWINDOW, false, WINDOW_EX_STYLE(0)) };
    let title_w = wide(&title);
    // SAFETY: creating our top-level window.
    let created = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("AerisTestbed"),
            PCWSTR(title_w.as_ptr()),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            120,
            120,
            frame.right - frame.left,
            frame.bottom - frame.top,
            None,
            None,
            Some(module),
            None,
        )
    };
    let Ok(main) = created else { return 1 };
    build_controls(main, module);
    if args.iter().any(|a| a == "--topmost") {
        // SAFETY: z-order change of our own window.
        let _ = unsafe {
            SetWindowPos(
                main,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE,
            )
        };
    }
    if args.iter().any(|a| a == "--exclude-from-capture") {
        // SAFETY: capture affinity of our own window.
        let ok = unsafe { SetWindowDisplayAffinity(main, WDA_EXCLUDEFROMCAPTURE) }.is_ok();
        emit(json!({"event": "excluded", "ok": ok}));
    }
    emit(json!({
        "event": "ready",
        "window_id": format!("w{}", main.0 as usize),
        "pid": std::process::id(),
        "canvas": screen_rect(main, CANVAS),
        "rgb": [CANVAS_RGB.0, CANVAS_RGB.1, CANVAS_RGB.2],
    }));
    let mut msg = MSG::default();
    // SAFETY: standard message loop.
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
        // SAFETY: dispatching messages retrieved above.
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    // SAFETY: deleting the brush created above.
    unsafe {
        let _ = DeleteObject(brush.into());
    }
    0
}
