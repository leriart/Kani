import QtQuick
import "root:lib"
QtObject {
    id: root
    property int created: 0
    property int destroyed: 0
    property bool enabled: true

    Component {
        id: inlineComp
        QtObject {
            id: inner
            property int value: 7
            Component.onCompleted: root.created += 1
            Component.onDestruction: root.destroyed += 1
        }
    }

    Loader {
        id: loader
        active: root.enabled
        sourceComponent: inlineComp
    }
    Loader {
        id: fileLoader
        active: true
        source: "lib/Thing.qml"
    }
    LazyLoader {
        id: rootLoader
        active: true
        source: "root:/lib/Thing.qml"
    }
    function reloadLoader() { loader.reload(); }
}
