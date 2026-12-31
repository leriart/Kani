// Pure-Rust headless smoke fixture: parsed/loaded by `kani check` and `kani -p FILE`.
import QtQuick

Rectangle {
    width: 320
    height: 180
    color: "#111827"
    Text {
        x: 20
        y: 20
        text: "Kani pure-Rust engine"
        color: "#e5e7eb"
    }
}
