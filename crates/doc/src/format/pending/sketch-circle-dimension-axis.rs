//! Horizontal and vertical sketch dimensions between two circles or arcs. A circle-to-circle
//! dimension saves `"axis": "horizontal"` or `"vertical"` when it measures along x or y instead
//! of along the line through the centres. It is saved only when set: older designs have none
//! and keep measuring along the line through the centres.
//! The last release warns about the newer format, opens what it can read and keeps the rest.
