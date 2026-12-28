//! Sketch dimensions from a point to a circle's far edge, and along x or y. A point-to-circle
//! dimension saves `"far": true` when it measures to the far edge of the circle or arc, across
//! the centre from the point, and `"axis": "horizontal"` or `"vertical"` when it measures along
//! x or y instead of along the radius through the point. Both are saved only when set: older
//! designs have neither and keep measuring to the near edge along the radius.
//! The last release warns about the newer format, opens what it can read and keeps the rest.
