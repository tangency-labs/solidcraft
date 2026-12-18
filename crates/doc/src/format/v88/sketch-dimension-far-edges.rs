//! Sketch dimensions to the far edge of a circle or arc (#26202). A line-to-circle dimension
//! saves `"far": true` when it measures to the far edge of the circle. A circle-to-circle
//! dimension saves `"circles": "overall"`, `"far_a"` or `"far_b"` when it measures to the far edge
//! of both circles or of one of them. Both are saved only when set: older designs have neither
//! and keep measuring to the near edges.
//! The last release warns about the newer format, opens what it can read and keeps the rest.
