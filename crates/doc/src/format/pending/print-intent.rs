//! A design can keep its print intent (`"print_intent": {"direction": [x, y, z]?, "layer_height"?,
//! "bridges"?: [{"body", "wall", "face"?, "state": "on" | "off"}]}`, #21070): the direction the
//! layers stack along (default +Z), the layer height in mm (default 0.2), and the holes whose
//! one-layer print bridge the user switched on or off, each held by the exact name of its wall
//! face. The bodies and features never change; an export adds the floors to its own copy. The
//! field is saved only when something is set. An older design has none and opens as before, and
//! a design that sets none saves exactly as it did. The last release opens a design that has it
//! with a warning about the newer format and keeps what it can't read.
