//! A sketch offset's distance dimension can be driven: its `offset_distance` constraint saves
//! `"driven": true`, and its `value` is the distance other constraints set. The offset's curves
//! are then unknowns of the sketch's solve, held one offset of their sources, and the
//! association's `distance` is the distance last solved for. Older designs have only driving
//! offset dimensions, so nothing is rewritten. The last release opens such a design with a
//! warning about the newer format and refuses that offset ("an offset must have exactly one
//! driving distance").
