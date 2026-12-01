//! A design can keep its manufacturing intent (`"manufacturing_intent": {"mode"?: "fdm" | "cnc",
//! "fdm"?: {"direction"?: [x, y, z], "layer_height"?}, "items"?: [{"id", "kind", "target":
//! {"body", "faces": [names]}, "state": "on" | "off", "visible"?: false, "values"?: {mode: {"type", "value"}}}]},
//! #21070, RFC 0023): how the design is made (the fabrication mode, none by default), each
//! mode's settings (FDM: the print direction, default +Z, and the layer height in mm, default
//! 0.2), and the things the user switched on or off or gave a value, each of a named kind
//! (`print_bridge` first) and held by the exact names of its faces. The bodies and features never
//! change; an export of the mode's intent adds to its own copy. The field is saved only when
//! something is set. An older design has none and opens as before (mode none, no items), and a
//! design that sets none saves exactly as it did. The last release opens a design that has it
//! with a warning about the newer format and keeps what it can't read.
