pragma Singleton
import QtQuick 2.15
import QtQuick.Controls 2.15 as Controls
import Quickshell.Io
import "../components"
import "lib/util.js" as Util
import "root:theme"

Item {
    id: root
    property int count: 2
    property alias label: text.text
    readonly property string title: "demo"
    signal activated(int value)
    function double(x) { return x * 2 }

    enum Mode {
        Idle
        Busy = 2
    }

    component Badge: Rectangle {
        property color tint: "red"
        onColorChanged: tint = color
    }

    Text {
        id: text
        text: "hello"
        anchors.centerIn: parent
        onTextChanged: console.log(text)
    }

    Connections {
        target: root
        function onActivated(value) { console.log(value) }
    }

    Timer {
        onTriggered: root.double(1)
        Component.onCompleted: console.log("ready")
        Keys.onPressed: (event) => console.log(event)
    }

    property Component delegate: Item {
        Rectangle { width: 10 }
    }
}
