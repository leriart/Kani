//! QML Polkit/Pam live-helper and local-fallback flow tests. The live PAM
//! test uses a temporary scripted Python helper (no real PAM/auth) and skips
//! cleanly when python3 is unavailable.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use kani_runtime::{Runtime, RuntimeConfig};
use qml_runtime::{ObjectId, QmlValue};

const HELPER_SCRIPT: &str = r#"
import sys, struct, json
def send(obj):
    data = json.dumps(obj).encode('utf-8')
    sys.stdout.buffer.write(struct.pack('>I', len(data)) + data)
    sys.stdout.buffer.flush()
def recv():
    hdr = sys.stdin.buffer.read(4)
    if len(hdr) < 4:
        return None
    n = struct.unpack('>I', hdr)[0]
    return json.loads(sys.stdin.buffer.read(n).decode('utf-8'))
while True:
    msg = recv()
    if msg is None:
        break
    kind = msg.get('type')
    if kind == 'start':
        send({'type':'prompt','text':'Password for ' + msg.get('user','') + ': ','kind':'secret','is_error':False,'response_required':True})
    elif kind == 'response':
        ok = msg.get('value') == 'secret'
        send({'type':'completed','result':'success' if ok else 'failed'})
        break
    elif kind == 'abort':
        break
"#;

fn get_bool(engine: &qml_runtime::Engine, object: ObjectId, prop: &str) -> bool {
    engine
        .get_property(object, prop)
        .ok()
        .map(|v| v.is_truthy())
        .unwrap_or(false)
}

fn get_number(engine: &qml_runtime::Engine, object: ObjectId, prop: &str) -> f64 {
    engine
        .get_property(object, prop)
        .ok()
        .and_then(|v| v.as_f64())
        .unwrap_or(-1.0)
}

fn get_string(engine: &qml_runtime::Engine, object: ObjectId, prop: &str) -> String {
    engine
        .get_property(object, prop)
        .ok()
        .map(|v| v.to_js_string())
        .unwrap_or_default()
}

fn python_available() -> bool {
    Command::new("python3")
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[test]
fn pam_context_local_fallback_still_works_in_isolated_runtime() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell.Services.Pam
            QtObject {
                id: root
                property bool completed: false
                property int result: -1
                property string message: ""
                property var pam: PamContext {
                    onPamMessage: function(stage, text, isError) { root.message = text; }
                    onCompleted: function(r) { root.completed = true; root.result = r; }
                }
            }
            "#,
        )
        .unwrap();
    let pam = match runtime.engine().get_property(root, "pam").unwrap() {
        QmlValue::Object(id) => id,
        other => panic!("expected PamContext object, got {other:?}"),
    };
    runtime.engine_mut().invoke(pam, "start", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert!(get_bool(runtime.engine(), pam, "responseRequired"));
    assert_eq!(get_string(runtime.engine(), pam, "message"), "Password: ");
    runtime
        .engine_mut()
        .invoke(pam, "respond", vec![QmlValue::String("secret".into())])
        .unwrap();
    runtime.engine_mut().flush();
    assert!(get_bool(runtime.engine(), root, "completed"));
    assert_eq!(get_number(runtime.engine(), root, "result"), 0.0);
}

#[test]
fn pam_context_dispatches_external_helper_flow_and_error_state() {
    if !python_available() {
        eprintln!("skipping live PAM QML test: python3 not available");
        return;
    }
    let script = std::env::temp_dir().join(format!(
        "kani-runtime-pam-helper-{}.py",
        std::process::id()
    ));
    std::fs::write(&script, HELPER_SCRIPT).unwrap();
    let config = RuntimeConfig::isolated()
        .with_pam_helper("python3", [script.to_string_lossy().into_owned()]);
    let mut runtime = Runtime::with_config(config);
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell.Services.Pam
            QtObject {
                id: root
                property bool gotPrompt: false
                property bool promptWasSecret: false
                property bool completed: false
                property int result: -1
                property string errorText: ""
                property var pam: PamContext {
                    onPamMessage: function(stage, text, isError) {
                        root.gotPrompt = true;
                        root.promptWasSecret = !isError && text.length > 0;
                    }
                    onError: function(e) { root.errorText = String(e); }
                }
            }
            "#,
        )
        .unwrap();
    let pam = match runtime.engine().get_property(root, "pam").unwrap() {
        QmlValue::Object(id) => id,
        other => panic!("expected PamContext object, got {other:?}"),
    };
    runtime
        .engine_mut()
        .invoke(pam, "start", vec![QmlValue::String("alice".into())])
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        runtime.poll_services();
        runtime.engine_mut().flush();
        if get_bool(runtime.engine(), root, "gotPrompt") {
            break;
        }
        assert!(Instant::now() < deadline, "timed out waiting for PAM prompt");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(get_bool(runtime.engine(), root, "promptWasSecret"));
    assert!(get_bool(runtime.engine(), pam, "responseRequired"));
    assert!(!get_bool(runtime.engine(), pam, "responseVisible"));
    let message = get_string(runtime.engine(), pam, "message");
    assert!(message.contains("Password for alice"));

    runtime
        .engine_mut()
        .invoke(pam, "respond", vec![QmlValue::String("secret".into())])
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        runtime.poll_services();
        runtime.engine_mut().flush();
        if !get_bool(runtime.engine(), pam, "active")
            && !get_bool(runtime.engine(), pam, "responseRequired")
        {
            break;
        }
        assert!(Instant::now() < deadline, "timed out waiting for PAM completion");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!get_bool(runtime.engine(), pam, "active"));
    assert_eq!(get_string(runtime.engine(), root, "errorText"), "");

    // Missing helper binary reports an error state without panicking.
    let missing = RuntimeConfig::isolated()
        .with_pam_helper("/nonexistent/kani-pam-helper", Vec::<String>::new());
    let mut runtime = Runtime::with_config(missing);
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell.Services.Pam
            QtObject {
                id: root
                property bool gotError: false
                property string errorText: ""
                property var pam: PamContext {
                    onError: function(e) { root.gotError = true; root.errorText = String(e); }
                }
            }
            "#,
        )
        .unwrap();
    let pam = match runtime.engine().get_property(root, "pam").unwrap() {
        QmlValue::Object(id) => id,
        _ => panic!("expected PamContext"),
    };
    runtime.engine_mut().invoke(pam, "start", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert!(get_bool(runtime.engine(), root, "gotError"));
    assert!(!get_bool(runtime.engine(), pam, "active"));
    assert!(!get_string(runtime.engine(), root, "errorText").is_empty());
    let _ = std::fs::remove_file(script);
}

#[test]
fn polkit_authflow_local_fallback_keeps_deterministic_state() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let flow = runtime.engine_mut().create_object("AuthFlow", None);
    runtime
        .engine_mut()
        .invoke(flow, "request", vec![])
        .unwrap();
    runtime.engine_mut().flush();
    assert!(get_bool(runtime.engine(), flow, "isResponseRequired"));
    runtime
        .engine_mut()
        .invoke(flow, "submit", vec![QmlValue::String("secret".into())])
        .unwrap();
    runtime.engine_mut().flush();
    assert!(get_bool(runtime.engine(), flow, "isCompleted"));
    assert!(get_bool(runtime.engine(), flow, "isSuccessful"));
    let _ = &mut runtime;
}


#[test]
fn missing_private_service_buses_do_not_fail_runtime_startup() {
    let config = RuntimeConfig::isolated()
        .with_service_session_bus_address("unix:path=/tmp/kani-missing-session-bus.sock")
        .with_service_system_bus_address("unix:path=/tmp/kani-missing-system-bus.sock")
        .with_service_poll_interval_ms(20);
    let mut runtime = Runtime::with_config(config);
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell.Services.Notifications
            QtObject {
                property var server: NotificationServer {}
            }
            "#,
        )
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        runtime.poll_services();
        runtime.engine_mut().flush();
        if !runtime.take_service_errors().is_empty() {
            break;
        }
        assert!(Instant::now() < deadline, "expected reconnect/bus errors to be reported");
        std::thread::sleep(Duration::from_millis(10));
    }
    // Runtime remains alive and can still serve local QML state.
    assert!(runtime.engine().get_property(root, "server").is_ok());
}


#[test]
fn polkit_agent_missing_system_bus_reports_error_without_breaking_qml() {
    let config = RuntimeConfig::isolated()
        .with_service_system_bus_address("unix:path=/tmp/kani-missing-polkit-system-bus.sock")
        .with_polkit_agent(true)
        .with_pam_helper("/nonexistent/kani-pam-helper", Vec::<String>::new());
    let mut runtime = Runtime::with_config(config);
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell.Services.Polkit
            QtObject {
                id: root
                property var agent: PolkitAgent {}
            }
            "#,
        )
        .unwrap();
    let agent = match runtime.engine().get_property(root, "agent").unwrap() {
        QmlValue::Object(id) => id,
        other => panic!("expected PolkitAgent object, got {other:?}"),
    };
    assert_eq!(get_string(runtime.engine(), agent, "path"), "");
    assert!(!get_bool(runtime.engine(), agent, "isActive"));
    assert!(!runtime.take_service_errors().is_empty());
    runtime
        .engine_mut()
        .invoke(agent, "cancel", vec![])
        .unwrap();
    runtime
        .engine_mut()
        .invoke(agent, "respond", vec![QmlValue::String("secret".into())])
        .unwrap();
    runtime.engine_mut().flush();
}
