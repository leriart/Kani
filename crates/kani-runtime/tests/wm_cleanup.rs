// SPDX-License-Identifier: AGPL-3.0-only
//! Live provider cleanup: dropping the runtime stops the IPC thread, closes
//! its sockets/FDs and leaves no leaked thread behind.

use std::fs;
use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use kani_runtime::{Runtime, RuntimeConfig};

fn count_dir(path: &str) -> usize {
    fs::read_dir(path).map(|entries| entries.count()).unwrap_or(0)
}

#[test]
fn runtime_drop_releases_wm_thread_fds_and_clean_exit() {
    let id = std::process::id();
    let dir = std::env::temp_dir().join(format!("kani-runtime-wm-cleanup-{id}"));
    let _ = fs::remove_dir_all(&dir);
    let base = dir.join("hypr").join("sig");
    fs::create_dir_all(&base).unwrap();
    let request_listener = UnixListener::bind(base.join(".socket.sock")).unwrap();
    let event_listener = UnixListener::bind(base.join(".socket2.sock")).unwrap();
    request_listener.set_nonblocking(true).unwrap();
    event_listener.set_nonblocking(true).unwrap();

    let stop = Arc::new(AtomicBool::new(false));
    let stop_req = stop.clone();
    let request_thread = thread::spawn(move || {
        while !stop_req.load(Ordering::SeqCst) {
            match request_listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
                    let mut command = String::new();
                    let _ = stream.read_to_string(&mut command);
                    let response = match command.as_str() {
                        "j/monitors" => r#"[{"id":0,"name":"DP-1","width":1920,"height":1080,"x":0,"y":0,"scale":1.0,"focused":true,"activeWorkspace":{"id":1,"name":"1"}}]"#,
                        "j/workspaces" => r#"[{"id":1,"name":"1","monitor":"DP-1","windows":0}]"#,
                        "j/clients" => "[]",
                        "j/activewindow" => "{}",
                        _ => "ok",
                    };
                    let _ = stream.write_all(response.as_bytes());
                    let _ = stream.flush();
                }
                Err(_) => thread::sleep(Duration::from_millis(5)),
            }
        }
    });
    let stop_ev = stop.clone();
    let event_thread = thread::spawn(move || {
        let mut streams = Vec::new();
        while !stop_ev.load(Ordering::SeqCst) {
            if let Ok((stream, _)) = event_listener.accept() {
                streams.push(stream);
            }
            thread::sleep(Duration::from_millis(5));
        }
        drop(streams);
    });

    let fds_before = count_dir("/proc/self/fd");
    let threads_before = count_dir("/proc/self/task");

    let config = RuntimeConfig::isolated()
        .with_env("HYPRLAND_INSTANCE_SIGNATURE", "sig")
        .with_env("XDG_RUNTIME_DIR", dir.to_string_lossy());
    let mut runtime = Runtime::with_config(config);
    runtime
        .load_str("import QtQuick\nimport Quickshell\nItem {}\n")
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        runtime.engine_mut().flush();
        let hypr = runtime
            .engine()
            .global_value("Hyprland")
            .and_then(|v| v.as_object())
            .unwrap();
        if runtime
            .engine()
            .get_property(hypr, "focusedWorkspace")
            .ok()
            .is_some_and(|v| v.as_object().is_some())
        {
            break;
        }
        assert!(Instant::now() < deadline, "live snapshot did not arrive");
        thread::sleep(Duration::from_millis(10));
    }
    drop(runtime);

    stop.store(true, Ordering::SeqCst);
    let _ = request_thread.join();
    let _ = event_thread.join();

    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let fds = count_dir("/proc/self/fd");
        let threads = count_dir("/proc/self/task");
        if threads <= threads_before && fds <= fds_before + 1 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "leaked resources after drop: fds {fds_before}->{fds}, threads {threads_before}->{threads}"
        );
        thread::sleep(Duration::from_millis(10));
    }
    let _ = fs::remove_dir_all(&dir);
}
