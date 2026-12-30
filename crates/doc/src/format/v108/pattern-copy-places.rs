//! A Pattern or Mirror of features saves `copy_places`: the grids it laid its copies out in, in the
//! order they added places (#39109). A copy's number, which names its faces and edges
//! (`F2:side@F4.3`), is the one its place got first, where it was counted through the grid as it
//! is now and moved to another copy when the second count changed. An older design has none and is
//! numbered through its grid as before, so every pick stays on the copy it was saved on; the
//! session then stores that grid, and the picks stay when a count changes later. No step is
//! needed. The last release warns about the newer format, opens what it can read and keeps the
//! rest: it counts through the present grid, which is another copy where the second count was
//! changed after the pick.
