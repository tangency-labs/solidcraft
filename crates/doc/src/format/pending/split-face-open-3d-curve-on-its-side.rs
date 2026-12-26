//! Split Face by a sketch saves `open_on_side`: with no direction given, an open 3D curve that lies
//! on the faces cuts them along itself and its continuation only, where it also cut everywhere its
//! sweep met them again (the far side of a wall of more than half a turn, #40052). An older design
//! has no such field and keeps every cut it was saved with, so what is built on those pieces still
//! finds them. The last release warns about the newer format number, opens what it can read and
//! keeps the rest: it ignores `open_on_side` and cuts the far side too.
