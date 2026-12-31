import QtQuick
Rectangle {
    id: root
    width: 160
    height: 90
    color: "#202020"
    border.width: 2
    border.color: "#ffffff"

    Rectangle {
        width: 20
        height: 10
        x: 10
        y: 10
        color: "#ff0000"
        NumberAnimation on x {
            from: 10
            to: 50
            duration: 100
            loops: 1
        }
    }

    Text {
        x: 10
        y: 60
        text: "hi"
        color: "#00ff00"
        font.pixelSize: 12
    }

    Image {
        x: 100
        y: 10
        width: 8
        height: 8
        source: "tile.png"
    }

    Item {
        x: 10
        y: 40
        width: 40
        height: 20
        clip: true
        opacity: 0.5
        z: 2
        Rectangle {
            width: 80
            height: 80
            color: "#0000ff"
        }
    }
}
