import QtQuick
import "root:lib"
import "root:/scripts/util.js" as Util
import "root:singletons"

QtObject {
    id: root
    property int fromUtil: Util.answer()
    property int sum: Util.add(2, 5)
    property int bumped: { const before = Counter.value; Counter.bump(); return Counter.value - before }
    property int shared: Counter.value
    property int other: Counter.value
    Thing { id: thing }
    property int thingValue: thing.value
}
