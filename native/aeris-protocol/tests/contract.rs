//! Contract tests: the documented examples parse into the Rust types, and what the host serializes
//! validates against the JSON Schema (the source of truth shared with the Python engine).

#![allow(clippy::expect_used, clippy::unwrap_used)] // test helpers: a panic is the failure report

use aeris_protocol::*;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../protocol")
}

fn load(path: &str) -> Value {
    let text = std::fs::read_to_string(root().join(path)).expect("protocol file is readable");
    serde_json::from_str(&text).expect("protocol file is JSON")
}

struct Schema {
    doc: Value,
}

impl Schema {
    fn new() -> Self {
        Self {
            doc: load("aeris-protocol.v1.schema.json"),
        }
    }

    fn validator(&self, reference: &str) -> jsonschema::Validator {
        let sub =
            json!({"$schema": self.doc["$schema"], "$defs": self.doc["$defs"], "$ref": reference});
        jsonschema::validator_for(&sub).expect("schema compiles")
    }

    fn assert_valid(&self, reference: &str, instance: &Value) {
        let validator = self.validator(reference);
        let errors: Vec<String> = validator
            .iter_errors(instance)
            .map(|e| e.to_string())
            .collect();
        assert!(errors.is_empty(), "{reference}: {errors:?}\n{instance}");
    }

    fn method_ref(&self, method: &str, part: &str) -> String {
        self.doc["x-methods"][method][part]
            .as_str()
            .expect("method part")
            .to_string()
    }
}

/// Parse an example into T, serialize it back and validate the result against the schema.
fn roundtrip<T: DeserializeOwned + Serialize>(schema: &Schema, reference: &str, example: &Value) {
    let parsed: T = serde_json::from_value(example.clone())
        .unwrap_or_else(|e| panic!("{reference}: {e}\n{example}"));
    let back = serde_json::to_value(&parsed).expect("serializes");
    schema.assert_valid(reference, &back);
}

#[test]
fn examples_parse_into_rust_types_and_back() {
    let schema = Schema::new();
    let examples = load("examples/messages.json");
    let mut checked = 0;
    for example in examples.as_array().expect("examples list") {
        let method = example["method"].as_str().expect("method");
        let params = &example["params"];
        let result = &example["result"];
        let p = schema.method_ref(method, "params");
        let r = if result.is_null() {
            String::new()
        } else {
            schema.method_ref(method, "result")
        };
        match method {
            "auth.challenge" => roundtrip::<AuthChallenge>(&schema, &p, params),
            "session.hello" => {
                roundtrip::<SessionHelloParams>(&schema, &p, params);
                roundtrip::<SessionHelloResult>(&schema, &r, result);
            }
            "observe.frame" => {
                roundtrip::<ObserveFrameParams>(&schema, &p, params);
                roundtrip::<FrameRef>(&schema, &r, result);
            }
            "observe.elements" => {
                roundtrip::<ObserveElementsParams>(&schema, &p, params);
                roundtrip::<ElementSnapshot>(&schema, &r, result);
            }
            "observe.settle" => {
                roundtrip::<ObserveSettleParams>(&schema, &p, params);
                roundtrip::<SettleResult>(&schema, &r, result);
            }
            "apps.list" => roundtrip::<WindowList>(&schema, &r, result),
            "act.execute" => {
                roundtrip::<ActRequest>(&schema, &p, params);
                roundtrip::<ActResult>(&schema, &r, result);
                let request: ActRequest =
                    serde_json::from_value(params.clone()).expect("act request");
                assert_eq!(request.action.validate(), Ok(()));
            }
            "ui.confirm" => {
                roundtrip::<UiConfirmParams>(&schema, &p, params);
                roundtrip::<UiConfirmResult>(&schema, &r, result);
            }
            "ui.request_control" => {
                roundtrip::<UiRequestControlParams>(&schema, &p, params);
                roundtrip::<UiRequestControlResult>(&schema, &r, result);
            }
            "speech.native" => {
                roundtrip::<SpeechNativeParams>(&schema, &p, params);
                roundtrip::<OkResult>(&schema, &r, result);
            }
            "ui.point" => roundtrip::<UiPoint>(&schema, &p, params),
            "host.state" => {
                let parsed: HostState = serde_json::from_value(params.clone()).expect("host state");
                assert!(parsed.displays.len() <= 16);
            }
            "user.interrupt" => roundtrip::<UserInterrupt>(&schema, &p, params),
            _ => continue,
        }
        checked += 1;
    }
    assert!(
        checked >= 14,
        "only {checked} host-relevant examples were checked"
    );
}

#[test]
fn media_examples_roundtrip() {
    let schema = Schema::new();
    for example in load("examples/media.json").as_array().expect("media list") {
        let header = &example["header"];
        match example["kind"].as_u64() {
            Some(1) => roundtrip::<FrameHeader>(&schema, "#/$defs/FrameHeader", header),
            Some(2) => roundtrip::<AudioInHeader>(&schema, "#/$defs/AudioInHeader", header),
            Some(3) => roundtrip::<AudioOutHeader>(&schema, "#/$defs/AudioOutHeader", header),
            other => panic!("unknown media kind {other:?}"),
        }
    }
}

#[test]
fn every_action_variant_serializes_to_schema() {
    let schema = Schema::new();
    let el = || ElementTarget {
        element: "e1".into(),
        snapshot: "s1".into(),
    };
    let pt = || {
        Target::Point(PointTarget {
            point: NormPoint { x: 0.25, y: 0.75 },
            frame: "f2".into(),
        })
    };
    let actions = vec![
        Action::Click {
            target: Target::Element(el()),
            button: MouseButton::Right,
            count: 2,
        },
        Action::Move { target: pt() },
        Action::Drag {
            from: Target::Element(el()),
            to: pt(),
        },
        Action::Scroll {
            target: None,
            direction: ScrollDirection::Down,
            amount: 3,
        },
        Action::Type {
            text: "hola\n".into(),
            target: Some(Target::Element(el())),
        },
        Action::Key {
            keys: "ctrl+shift+s".into(),
            repeat: 1,
        },
        Action::Invoke { target: el() },
        Action::Toggle { target: el() },
        Action::Select { target: el() },
        Action::Expand { target: el() },
        Action::Collapse { target: el() },
        Action::Focus { target: el() },
        Action::SetValue {
            target: el(),
            text: String::new(),
        },
        Action::OpenApp {
            name: "notepad".into(),
        },
        Action::OpenUrl {
            url: "https://example.com".into(),
        },
        Action::SwitchWindow {
            window_id: None,
            title: Some("Inbox".into()),
            process: None,
        },
        Action::Window {
            action: WindowCommand::Maximize,
            window_id: Some("w1".into()),
        },
        Action::Wait { ms: 250 },
    ];
    for action in actions {
        assert_eq!(action.validate(), Ok(()), "{action:?}");
        let value = serde_json::to_value(&action).expect("serializes");
        schema.assert_valid("#/$defs/Action", &value);
        let back: Action = serde_json::from_value(value).expect("parses back");
        assert_eq!(back, action);
    }
}

#[test]
fn host_results_validate() {
    let schema = Schema::new();
    let window = WindowInfo {
        window_id: "w65812".into(),
        app: AppIdentity {
            pid: 4120,
            process_start: Some("133000000000000000".into()),
            process_name: "notepad.exe".into(),
            exe_path: None,
        },
        title: Some("Sin título: Bloc de notas".into()),
        bounds: Rect::new(-1920.0, 0.0, 1280.0, 800.0),
        display_id: Some("d1".into()),
        focused: Some(true),
        minimized: Some(false),
        elevated: Some(false),
    };
    let mut result = ActResult::ok("a17", ActVia::UiaValue);
    result.exec_ms = Some(4.2);
    result.foreground = Some(window.clone());
    schema.assert_valid(
        "#/$defs/ActResult",
        &serde_json::to_value(&result).expect("json"),
    );
    let refused = ActResult::error(
        "a18",
        ActStatus::Refused,
        ActErrorCode::ElevatedTarget,
        "x".repeat(900),
    );
    schema.assert_valid(
        "#/$defs/ActResult",
        &serde_json::to_value(&refused).expect("json"),
    );
    let missing = ActResult::error(
        "a19",
        ActStatus::Refused,
        ActErrorCode::PermissionDenied,
        "allow Aeris in System Settings",
    );
    let missing = serde_json::to_value(&missing).expect("json");
    assert_eq!(missing["error"]["code"], "permission_denied");
    schema.assert_valid("#/$defs/ActResult", &missing);

    let snapshot = ElementSnapshot {
        snapshot_id: "s3".into(),
        captured_ms: 1_797_465_600_000.0,
        window: Some(window.clone()),
        elements: vec![UiElement {
            id: "e1".into(),
            role: "button".into(),
            name: Some("Guardar".into()),
            rect: Rect::new(0.0, 0.0, 80.0, 24.0),
            enabled: true,
            actions: vec![ElementAction::Invoke, ElementAction::Focus],
            depth: Some(3),
            ..Default::default()
        }],
        truncated: false,
        hidden_password_fields: Some(0),
    };
    schema.assert_valid(
        "#/$defs/ElementSnapshot",
        &serde_json::to_value(&snapshot).expect("json"),
    );

    let state = HostState {
        foreground: Some(Some(window)),
        cursor: Some(Point { x: 10.0, y: 20.0 }),
        displays: vec![Display {
            id: "d1".into(),
            name: Some("DISPLAY1".into()),
            bounds: Rect::new(0.0, 0.0, 2560.0, 1440.0),
            work_area: Some(Rect::new(0.0, 0.0, 2560.0, 1392.0)),
            scale: 1.5,
            primary: true,
        }],
        control_authorized: Some(false),
        capture_active: Some(true),
        mic_active: Some(false),
    };
    schema.assert_valid(
        "#/$defs/HostState",
        &serde_json::to_value(&state).expect("json"),
    );
    let empty = HostState {
        foreground: Some(None),
        ..Default::default()
    };
    schema.assert_valid(
        "#/$defs/HostState",
        &serde_json::to_value(&empty).expect("json"),
    );

    let header = FrameHeader {
        frame_id: "f9".into(),
        display_id: Some("d1".into()),
        window_id: None,
        captured_ms: 1_797_465_600_000.0,
        width: 1280,
        height: 720,
        format: ImageFormat::Jpeg,
        region: Rect::new(0.0, 0.0, 2560.0, 1440.0),
        scale: 0.5,
        change: Some(0.02),
        dirty: vec![Rect::new(0.0, 0.0, 10.0, 10.0)],
        cursor: None,
        reason: Some(FrameReason::Request),
        capture_ms: Some(7.5),
        encode_ms: Some(9.1),
    };
    schema.assert_valid(
        "#/$defs/FrameHeader",
        &serde_json::to_value(&header).expect("json"),
    );

    let interrupt = UserInterrupt {
        kind: InterruptKind::Takeover,
        released: vec!["ctrl".into(), "mouse_left".into()],
    };
    schema.assert_valid(
        "#/$defs/UserInterrupt",
        &serde_json::to_value(&interrupt).expect("json"),
    );
}

#[test]
fn rust_proofs_match_python_engine() {
    // Vectors produced by the Python engine (aeris_engine.server.auth.client_proof / engine_proof)
    // with token "a"*64 and nonce "b"*64: both sides must derive byte-identical proofs.
    let token = "a".repeat(64);
    let nonce = "b".repeat(64);
    assert_eq!(
        auth::client_proof(&token, "host", &nonce),
        "72bbd299e0cbe976b779443477b7b618a08c383a2a72697426d976afea7355c1"
    );
    let engine = "3d9a45987e897f2eeab795bb224474e3fddd964543a15afe4a3ea149b793af5c";
    assert_eq!(auth::engine_proof(&token, "control", &nonce), engine);
    assert!(auth::verify_engine_proof(&token, "control", &nonce, engine));
    assert!(!auth::verify_engine_proof(&token, "host", &nonce, engine));
    assert!(!auth::verify_engine_proof(&token, "control", &nonce, "zz"));
}
