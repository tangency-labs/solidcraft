//! A Cone can be placed as a Cylinder is (#24230): `references` holds up to two straight edges of
//! the face it stands on, each `{"edge": [x, y, z], "distance": "…"}`, or one circle or arc edge
//! with its `circle` offset, the edges' persistent names in the feature's `edge_names`. Its base
//! centre sits where those put it and follows the edges when the part changes. Older designs need
//! no transformation: a cone without `references` stays at its `base`. The last release warns about
//! the newer format number, opens what it can read and keeps the rest.
