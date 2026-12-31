import "root:lib" as Lib
QtObject {
    Lib.Thing { id: thing }
    property int thingValue: thing.value
}
