//! A construction axis with Reverse direction saves `reverse` (#30164): it points the other way
//! from the way its definition gives it, so a circular pattern or a plane at an angle about it
//! turns the other way. A revolve about it keeps its own direction option and stays as it was.
//! An axis saved before has none, and points as it was built. The last release opens a design
//! saved by this build with a warning about its newer format number, ignores `reverse`, and points
//! the axis the way its definition gives it. (A construction plane with Reverse normal saves as the
//! plane seen from its other side, `flipped`, which the last release already reads.)
