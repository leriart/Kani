.pragma library
function answer() { return 7 }
function add(a, b) { return a + b }

var sharedCount = 0
function bump() { sharedCount += 1; return sharedCount }
function current() { return sharedCount }
