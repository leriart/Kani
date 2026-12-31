use std::time::{Duration, Instant};

use kani_runtime::{Runtime, RuntimeConfig};
use qml_runtime::{ObjectId, QmlValue};

fn find_id(runtime: &Runtime, id_name: &str) -> ObjectId {
    runtime
        .engine()
        .object_ids()
        .into_iter()
        .find(|id| {
            runtime
                .engine()
                .object(*id)
                .and_then(|object| object.id_name.as_deref())
                == Some(id_name)
        })
        .unwrap_or_else(|| panic!("id {id_name} not found"))
}

fn wait_until(
    runtime: &mut Runtime,
    timeout: Duration,
    mut condition: impl FnMut(&Runtime) -> bool,
) {
    let deadline = Instant::now() + timeout;
    loop {
        runtime.engine_mut().flush();
        if condition(runtime) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for process state");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn property_string(runtime: &Runtime, object: ObjectId, name: &str) -> String {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::String(text) => text,
        other => panic!("expected string property {name}, got {other:?}"),
    }
}

fn property_number(runtime: &Runtime, object: ObjectId, name: &str) -> f64 {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::Number(value) => value,
        other => panic!("expected number property {name}, got {other:?}"),
    }
}

#[test]
fn default_dry_run_never_spawns() {
    let marker = std::env::temp_dir().join(format!(
        "kani-process-dry-run-marker-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&marker);
    let command = format!(
        "printf spawned > '{}'",
        marker.to_string_lossy().replace('\'', "'\\''")
    );
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(&format!(
            r#"
            import QtQuick
            import Quickshell.Io
            QtObject {{
                id: root
                property int exits: 0
                property int exitCode: -99
                property int exitStatus: -99
                property string collected: "unset"
                Process {{
                    id: proc
                    command: ["/bin/sh", "-c", "{command}"]
                    stdout: StdioCollector {{
                        id: collector
                        onStreamFinished: root.collected = text
                    }}
                    onExited: function(code, status) {{
                        root.exits += 1;
                        root.exitCode = code;
                        root.exitStatus = status;
                    }}
                }}
                function start() {{ proc.running = true; }}
            }}
            "#
        ))
        .unwrap();
    let proc = find_id(&runtime, "proc");
    runtime.engine_mut().invoke(root, "start", vec![]).unwrap();
    runtime.engine_mut().flush();

    assert!(!marker.exists(), "dry-run must not spawn the command");
    assert_eq!(
        runtime.process_log(),
        vec![vec![
            "/bin/sh".to_string(),
            "-c".to_string(),
            command.clone()
        ]]
    );
    assert_eq!(property_number(&runtime, root, "exits"), 1.0);
    assert_eq!(property_number(&runtime, root, "exitCode"), 0.0);
    assert_eq!(property_number(&runtime, root, "exitStatus"), 0.0);
    assert_eq!(property_string(&runtime, root, "collected"), "");
    match runtime.engine().get_property(proc, "running").unwrap() {
        QmlValue::Bool(false) => {}
        other => panic!("expected running=false after dry-run, got {other:?}"),
    }
}

#[test]
fn real_process_long_running_does_not_block_flush_and_stops() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated().with_real_processes(true));
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell.Io
            QtObject {
                id: root
                property int exits: 0
                property int exitStatus: -1
                Process {
                    id: proc
                    command: ["/bin/sh", "-c", "sleep 30"]
                    onExited: function(code, status) {
                        root.exits += 1;
                        root.exitStatus = status;
                    }
                }
                function start() { proc.running = true; }
                function stop() { proc.running = false; }
            }
            "#,
        )
        .unwrap();
    let proc = find_id(&runtime, "proc");
    runtime.engine_mut().invoke(root, "start", vec![]).unwrap();
    let started = Instant::now();
    runtime.engine_mut().flush();
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "starting a long-running process must not block flush"
    );
    assert_eq!(
        runtime.engine().get_property(proc, "running").unwrap(),
        QmlValue::Bool(true)
    );
    let pid = property_number(&runtime, proc, "processId") as u32;
    assert!(pid > 0, "processId should be set while running");
    assert!(std::path::Path::new(&format!("/proc/{pid}")).exists());

    runtime.engine_mut().invoke(root, "stop", vec![]).unwrap();
    let stopped = Instant::now();
    runtime.engine_mut().flush();
    assert!(
        stopped.elapsed() < Duration::from_secs(2),
        "stopping a long-running process must not block flush"
    );
    assert_eq!(
        runtime.engine().get_property(proc, "running").unwrap(),
        QmlValue::Bool(false)
    );
    assert_eq!(
        runtime.engine().get_property(proc, "processId").unwrap(),
        QmlValue::Undefined
    );
    assert!(
        !std::path::Path::new(&format!("/proc/{pid}")).exists(),
        "terminated child {pid} should be reaped"
    );
    wait_until(&mut runtime, Duration::from_secs(3), |runtime| {
        property_number(runtime, root, "exits") >= 1.0
    });
    assert_eq!(property_number(&runtime, root, "exits"), 1.0);
    assert_eq!(property_number(&runtime, root, "exitStatus"), 1.0);
}

#[test]
fn real_process_streams_lines_collectors_and_exit_code() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated().with_real_processes(true));
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell.Io
            QtObject {
                id: root
                property var lines: []
                property int splitExits: 0
                property int splitCode: -99
                property int splitStatus: -99
                property string collected: ""
                property string errorText: ""
                property int collectExits: 0
                property int collectCode: -99
                property int collectStatus: -99
                Process {
                    id: split
                    command: ["/bin/sh", "-c", "printf 'one\n'; sleep 0.05; printf 'two\n'"]
                    stdout: SplitParser {
                        onRead: function(line) { root.lines.push(line); }
                    }
                    onExited: function(code, status) {
                        root.splitExits += 1;
                        root.splitCode = code;
                        root.splitStatus = status;
                    }
                }
                Process {
                    id: collect
                    command: ["/bin/sh", "-c", "printf 'alpha\nbeta\n'; printf 'oops\n' >&2; exit 7"]
                    stdout: StdioCollector {
                        onStreamFinished: root.collected = text
                    }
                    stderr: StdioCollector {
                        onStreamFinished: root.errorText = text
                    }
                    onExited: function(code, status) {
                        root.collectExits += 1;
                        root.collectCode = code;
                        root.collectStatus = status;
                    }
                }
                function start() {
                    split.running = true;
                    collect.running = true;
                }
            }
            "#,
        )
        .unwrap();
    runtime.engine_mut().invoke(root, "start", vec![]).unwrap();
    wait_until(&mut runtime, Duration::from_secs(3), |runtime| {
        property_number(runtime, root, "splitExits") >= 1.0
            && property_number(runtime, root, "collectExits") >= 1.0
    });

    assert_eq!(
        runtime.engine().get_property(root, "lines").unwrap(),
        QmlValue::Array(vec![
            QmlValue::String("one".into()),
            QmlValue::String("two".into())
        ])
    );
    assert_eq!(property_string(&runtime, root, "collected"), "alpha\nbeta\n");
    assert_eq!(property_string(&runtime, root, "errorText"), "oops\n");
    assert_eq!(property_number(&runtime, root, "splitExits"), 1.0);
    assert_eq!(property_number(&runtime, root, "splitCode"), 0.0);
    assert_eq!(property_number(&runtime, root, "splitStatus"), 0.0);
    assert_eq!(property_number(&runtime, root, "collectExits"), 1.0);
    assert_eq!(property_number(&runtime, root, "collectCode"), 7.0);
    assert_eq!(property_number(&runtime, root, "collectStatus"), 0.0);
}

#[test]
fn real_process_environment_working_directory_and_stdin() {
    let dir = std::env::temp_dir().join(format!(
        "kani-process-workdir-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let expected_dir = std::fs::canonicalize(&dir).unwrap();
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated().with_real_processes(true));
    let root = runtime
        .load_str(&format!(
            r#"
            import QtQuick
            import Quickshell.Io
            QtObject {{
                id: root
                property string collected: ""
                property int exits: 0
                Process {{
                    id: proc
                    stdinEnabled: true
                    clearEnvironment: true
                    environment: ({{ "KANI_TEST_ENV": "hello", "PATH": "/usr/bin:/bin" }})
                    workingDirectory: "{}"
                    command: ["/bin/sh", "-c", "cat; printf '|%s|%s' \"$KANI_TEST_ENV\" \"$(pwd)\""]
                    stdout: StdioCollector {{
                        onStreamFinished: root.collected = text
                    }}
                    onStarted: {{
                        proc.write("stdin-data\n");
                        proc.stdinEnabled = false;
                    }}
                    onExited: function(code, status) {{
                        root.exits += 1;
                    }}
                }}
                function start() {{ proc.running = true; }}
            }}
            "#,
            expected_dir.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"")
        ))
        .unwrap();
    runtime.engine_mut().invoke(root, "start", vec![]).unwrap();
    wait_until(&mut runtime, Duration::from_secs(3), |runtime| {
        property_number(runtime, root, "exits") >= 1.0
    });
    let collected = property_string(&runtime, root, "collected");
    assert_eq!(
        collected,
        format!("stdin-data\n|hello|{}", expected_dir.to_string_lossy())
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn real_process_exec_runs_synchronously() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated().with_real_processes(true));
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell.Io
            QtObject {
                id: root
                property string collected: ""
                property int exits: 0
                property int exitCode: -99
                property int exitStatus: -99
                Process {
                    id: proc
                    command: ["/bin/sh", "-c", "printf sync; exit 4"]
                    stdout: StdioCollector {
                        onStreamFinished: root.collected = text
                    }
                    onExited: function(code, status) {
                        root.exits += 1;
                        root.exitCode = code;
                        root.exitStatus = status;
                    }
                }
                function run() { proc.exec(); }
            }
            "#,
        )
        .unwrap();
    runtime.engine_mut().invoke(root, "run", vec![]).unwrap();
    wait_until(&mut runtime, Duration::from_secs(3), |runtime| {
        property_number(runtime, root, "exits") >= 1.0
            && property_string(runtime, root, "collected") == "sync"
    });
    assert_eq!(property_string(&runtime, root, "collected"), "sync");
    assert_eq!(property_number(&runtime, root, "exitCode"), 4.0);
    assert_eq!(property_number(&runtime, root, "exitStatus"), 0.0);
}
