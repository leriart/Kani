// SPDX-License-Identifier: AGPL-3.0-only
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Self-cleaning temporary shell directory under the OS temporary directory.
pub struct TempShell {
    root: PathBuf,
}

impl TempShell {
    pub fn new(tag: &str) -> Self {
        let base = std::env::temp_dir();
        let id = COUNTER.fetch_add(1, Ordering::SeqCst);
        let root = base.join(format!(
            "kani-sdk-test-{}-{}-{}-{}",
            tag,
            std::process::id(),
            id,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&root).expect("create temp shell dir");
        Self { root }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn shell_qml(&self) -> PathBuf {
        self.root.join("shell.qml")
    }

    pub fn write(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.root.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("create parent dir");
        }
        std::fs::write(&path, contents).expect("write temp file");
        path
    }

    pub fn write_shell(&self, contents: impl AsRef<str>) -> PathBuf {
        self.write("shell.qml", contents.as_ref())
    }
}

impl Drop for TempShell {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub const BASIC_QML: &str = r##"
//@ pragma Theme: dark
//@ pragma FileOnly: 1
import QtQuick

Rectangle {
    id: root
    width: 200
    height: 100
    color: "#102030"
    property int ticks: 0
    property int doubled: ticks * 2

    Timer {
        interval: 50
        repeat: true
        running: true
        onTriggered: root.ticks += 1
    }

    Rectangle {
        id: bar
        x: 0
        y: 10
        width: 10
        height: 10
        color: "#ff0000"
        NumberAnimation on x {
            from: 0
            to: 100
            duration: 1000
        }
    }

    Text {
        x: 10
        y: 40
        text: "hello"
        color: "#ffffff"
    }
}
"##;

pub fn versioned_qml(version: u32, color: &str) -> String {
    format!(
        r##"
import QtQuick

Rectangle {{
    id: root
    width: 120
    height: 60
    color: "{color}"
    property int version: {version}
    property int ticks: 0

    Timer {{
        interval: 20
        repeat: true
        running: true
        onTriggered: root.ticks += 1
    }}
}}
"##
    )
}

pub fn basic_qml_with(extra: &str) -> String {
    format!(
        r##"
import QtQuick

Rectangle {{
    id: root
    width: 160
    height: 80
    color: "#202020"
    property int ticks: 0
    {extra}

    Timer {{
        interval: 25
        repeat: true
        running: true
        onTriggered: root.ticks += 1
    }}
}}
"##
    )
}

pub fn root_number(app: &kani_sdk::KaniApp, property: &str) -> Option<f64> {
    let engine = app.engine()?;
    engine
        .get_root_property(property)
        .ok()
        .and_then(|value| value.as_f64())
}

pub fn root_string(app: &kani_sdk::KaniApp, property: &str) -> Option<String> {
    let engine = app.engine()?;
    engine
        .get_root_property(property)
        .ok()
        .map(|value| value.to_js_string())
}
