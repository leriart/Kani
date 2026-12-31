import QtQuick 2.15
import Quickshell

Rectangle {
    property bool active: true
    property list<string> names: ["a", "b"]
    signal tapped()

    onTapped: active = !active

    function reset() { active = true }
}
