use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kani_runtime::{Runtime, RuntimeConfig};
use qml_runtime::{ObjectId, QmlValue};

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "kani-p4-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn escape_qml(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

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

fn number(runtime: &Runtime, object: ObjectId, name: &str) -> f64 {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::Number(value) => value,
        other => panic!("expected number {name}, got {other:?}"),
    }
}

fn string(runtime: &Runtime, object: ObjectId, name: &str) -> String {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::String(value) => value,
        other => panic!("expected string {name}, got {other:?}"),
    }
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
        assert!(Instant::now() < deadline, "timed out waiting for runtime state");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn fileview_background_watcher_reacts_without_ticks_and_blocks_are_safe() {
    let dir = temp_dir("filewatch");
    let path = dir.join("state.txt");
    std::fs::write(&path, "one").unwrap();
    std::fs::write(dir.join("atomic.txt"), "initial").unwrap();

    let mut config = RuntimeConfig::isolated().with_write_root(&dir);
    config.allow_real_reads = true;
    let mut runtime = Runtime::with_config(config);
    let root = runtime
        .load_str(&format!(
            r#"
            import QtQuick
            import Quickshell.Io
            QtObject {{
                id: root
                property int changed: 0
                property int saved: 0
                property int failed: 0
                FileView {{
                    id: watched
                    preload: true
                    path: "{}"
                    watchChanges: true
                    onLoaded: root.changed += 0
                    onFileChanged: root.changed += 1
                }}
                FileView {{
                    id: atomic
                    preload: false
                    path: "{}"
                    watchChanges: true
                    atomicWrites: true
                    onFileChanged: root.changed += 1
                    onSaved: root.saved += 1
                    onSaveFailed: root.failed += 1
                }}
                function reloadAtomic() {{ atomic.reload(); }}
                function writeAtomic(value) {{ atomic.setText(value); }}
                function setBlocked(value) {{ watched.blockAllReads = value; }}
            }}
            "#,
            escape_qml(&path.to_string_lossy()),
            escape_qml(&dir.join("atomic.txt").to_string_lossy()),
        ))
        .unwrap();
    let watched = find_id(&runtime, "watched");
    let atomic = find_id(&runtime, "atomic");
    runtime.engine_mut().flush();
    assert_eq!(string(&runtime, watched, "text"), "one");
    assert_eq!(number(&runtime, root, "changed"), 0.0);

    // External change detected by the background thread; flush applies it
    // without any engine clock tick.
    std::fs::write(&path, "two").unwrap();
    wait_until(&mut runtime, Duration::from_secs(2), |runtime| {
        number(runtime, root, "changed") >= 1.0 && string(runtime, watched, "text") == "two"
    });

    // Atomic rename replacement is also noticed.
    let tmp = dir.join("state.txt.tmp");
    std::fs::write(&tmp, "three").unwrap();
    std::fs::rename(&tmp, &path).unwrap();
    wait_until(&mut runtime, Duration::from_secs(2), |runtime| {
        string(runtime, watched, "text") == "three" && number(runtime, root, "changed") >= 2.0
    });

    // blockAllReads suspends background reloads.
    runtime
        .engine_mut()
        .invoke(root, "setBlocked", vec![QmlValue::Bool(true)])
        .unwrap();
    runtime.engine_mut().flush();
    std::fs::write(&path, "blocked").unwrap();
    std::thread::sleep(Duration::from_millis(100));
    runtime.engine_mut().flush();
    assert_eq!(string(&runtime, watched, "text"), "three");
    let changed_blocked = number(&runtime, root, "changed");
    runtime
        .engine_mut()
        .invoke(root, "setBlocked", vec![QmlValue::Bool(false)])
        .unwrap();
    runtime.engine_mut().flush();
    wait_until(&mut runtime, Duration::from_secs(2), |runtime| {
        string(runtime, watched, "text") == "blocked"
    });
    assert!(number(&runtime, root, "changed") >= changed_blocked);

    // atomicWrites writes through a temporary file + rename and does not emit
    // a spurious fileChanged for our own write.
    runtime.engine_mut().invoke(root, "reloadAtomic", vec![]).unwrap();
    runtime.engine_mut().flush();
    let before_saved = number(&runtime, root, "changed");
    runtime
        .engine_mut()
        .invoke(root, "writeAtomic", vec![QmlValue::String("written".into())])
        .unwrap();
    runtime.engine_mut().flush();
    std::thread::sleep(Duration::from_millis(100));
    runtime.engine_mut().flush();
    assert_eq!(std::fs::read_to_string(dir.join("atomic.txt")).unwrap(), "written");
    assert_eq!(number(&runtime, root, "saved"), 1.0);
    assert_eq!(number(&runtime, root, "changed"), before_saved);
    assert_eq!(string(&runtime, atomic, "text"), "written");
    let entries: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(!entries.iter().any(|name| name.contains("kani-tmp")), "{entries:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn process_datastream_stdin_signal_kill_and_no_zombie() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated().with_real_processes(true));
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell.Io
            QtObject {
                id: root
                property var lines: []
                property string errText: ""
                property int exited: 0
                property int code: -99
                property int status: -99
                Process {
                    id: proc
                    stdinEnabled: true
                    command: ["/bin/sh", "-c", "read line; printf 'out:%s\n' \"$line\"; printf 'err:%s\n' \"$line\" >&2; sleep 10"]
                    stdout: DataStream {
                        parser: SplitParser {
                            onRead: function(line) { root.lines.push(line); }
                        }
                    }
                    stderr: StdioCollector {
                        onStreamFinished: root.errText = text
                    }
                    onStarted: proc.write("hello\n")
                    onExited: function(code, status) {
                        root.exited += 1;
                        root.code = code;
                        root.status = status;
                    }
                }
                function start() { proc.running = true; }
                function killIt() { proc.kill(); }
            }
            "#,
        )
        .unwrap();
    let proc = find_id(&runtime, "proc");
    runtime.engine_mut().invoke(root, "start", vec![]).unwrap();
    wait_until(&mut runtime, Duration::from_secs(3), |runtime| {
        runtime.engine().get_property(root, "lines").ok()
            == Some(QmlValue::Array(vec![QmlValue::String("out:hello".into())]))
            && number(runtime, proc, "processId") > 0.0
    });
    let pid = number(&runtime, proc, "processId") as u32;
    assert!(Path::new(&format!("/proc/{pid}")).exists());
    runtime.engine_mut().invoke(root, "killIt", vec![]).unwrap();
    wait_until(&mut runtime, Duration::from_secs(3), |runtime| {
        number(runtime, root, "exited") >= 1.0
    });
    assert_eq!(
        runtime.engine().get_property(proc, "running").unwrap(),
        QmlValue::Bool(false)
    );
    assert_eq!(string(&runtime, root, "errText"), "err:hello\n");
    assert!(!Path::new(&format!("/proc/{pid}")).exists(), "killed child {pid} reaped");
    assert_eq!(number(&runtime, root, "status"), 1.0, "killed child reports crashed status");
    assert_eq!(runtime.process_log().len(), 1);
    let _ = runtime;
}
