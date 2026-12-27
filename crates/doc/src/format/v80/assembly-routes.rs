//! A design can save cable routes (#3719): `cable_routes`, each `{id, name, anchors,
//! od?}` — an ordered list of points on parts (`occurrence` path, expected `component`,
//! `point` in that component's own frame, optional bend `radius`, `round` flag for a corner
//! the cable may round past) with the linked sources each anchor was made against (`sources`
//! pins the link component, source fingerprint, selected configuration and exact imported
//! payload digest — or, for a STEP file linked directly, the source file's own fingerprint,
//! since the file is the payload — so a re-sourced link breaks the anchor instead of
//! silently moving the point). `route.check` walks a saved route along a motion as its
//! `anchors` form does, and the viewport draws its centreline at the pose the world shows.
//! Older designs have none, so nothing is rewritten. The last release does not know the key:
//! it opens a design that has it with a warning about the newer format, and keeps the routes
//! when it saves.
//!
//! The routes have their own file field. A reader that doesn't know about routes can then
//! preserve them even when it adds the first known record to `assembly` before saving.
