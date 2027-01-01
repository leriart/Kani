import QtQuick
import "root:lib"
import "root:scripts/util.js" as Util
QtObject {
    LibUserA { id: userA }
    LibUserB { id: userB }
    property int total: userA.bump() + userB.bump() + Util.bump()
}
