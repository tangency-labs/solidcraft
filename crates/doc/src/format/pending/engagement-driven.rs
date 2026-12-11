//! An engagement-driven clearing is saved as one operation kind, `engagement_driven`, with the
//! parameters it is cut with: `max_arc` (the engaged-arc limit, an angle), `min_cut`,
//! `wall_allowance`, `floor_allowance`, `tolerance`, `climb`, `max_steps` (a plain number),
//! `max_feed` and `ramp_angle`. Its heights, feeds and `stepdown` are the ones every operation
//! saves. No toolpath is saved: it is worked out from these and the evaluated model when the
//! operation is asked for. A design from before the change has no operation of that kind and
//! opens with its own operations as they were. A build from before the change opens a design that
//! has it with a warning about the newer format number, reads what it can and keeps the rest
//! (`crate::newer_file`), so the operation is not silently dropped on the next save.
