//! A `move` feature's `rotate_about` can be a construction axis (`{"type": "axis", "feature": id}`),
//! where it was an edge or round face of the model before. The turn follows that axis, and goes the
//! way the axis points however far it has swung. Its `rotate_axis` and `origin` are still saved, and
//! are used when the axis is not there. Older designs have no such value, so nothing in them is
//! rewritten and their moves keep turning about the saved line. The last release warns about the
//! newer format number and opens the design; it turns the other way once the axis has swung past a
//! right angle, and can turn about the wrong place when the axis is in a component that was moved.
