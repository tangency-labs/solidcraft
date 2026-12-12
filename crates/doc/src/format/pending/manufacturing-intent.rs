//! A design can keep its manufacturing intent (`"manufacturing_intent": {"setups"?: [{"id", "name",
//! "process": "fdm" | "cnc" | "none", "target"?: {"type": "body", "body"}, "profile"?:
//! {"direction"?: [x, y, z], "layer_height"?, "line_width"?, "min_wall"?}}], "active_setup"?: id,
//! "items"?: [{"id", "kind", "target": {"body", "faces": [names]}, "state": "on" | "off",
//! "visible"?: false, "values"?: {process: {"type", "value"}}}]}, #21070, RFC 0023): the ways
//! the design is made (setups, each a process, what it covers and the process's profile: for FDM
//! the print direction, default +Z, the layer height, default 0.2 mm, the nozzle's line width,
//! default 0.45 mm, and the thinnest wall, default 0.8 mm; none by default), the one that is
//! active, and the things the user switched on or off or gave a value, each of a named kind
//! (`print_bridge` first) and held by the exact names of its faces. The bodies and features never
//! change; an export from a setup adds that setup's intent to its own copy. The field is saved
//! only when something is set. An older design has none and opens as before.
//!
//! A counterbore hole may still save a `bridge` length (the older printing aid that builds two
//! layers into the model): a design that has it opens and builds as before, with the layers cut.
//! New holes cannot set it; `intent.move_from_hole` converts one into a `print_bridge` item on
//! purpose. Nothing is converted on load.
