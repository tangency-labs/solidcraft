//! Joint Plate (#21885): a joint plate's rule set may be `aisc` or `as` as well as `eurocode`,
//! and its snapshot takes any set's shape: the `basis` the spacing factors multiply (`d0` or
//! `d`), its `bolts` (each bolt's designation, diameter, hole and tabulated edge distance, in place
//! of the three clearances), the edge factors by cutting (`edge_min_cut`), the weathering steel
//! pitch limit (`pitch_max_weathering`), the greatest edge distance's cap (`edge_max_cap`) and
//! whether it holds only when exposed (`edge_max_exposed_only`), and the P3 edge radius
//! (`p3_radius`); a missing staggered gauge, punching limit or edge addend means the set has none.
//! The rule set also saves how the edges are cut (`edge_cut`: sheared, machine or rolled; sheared
//! when missing). A company set's `base` may be any of the three. A snapshot stored by stages 4
//! to 6 (the three clearances, no `bolts`), which reach main one at a time, is read as the
//! Eurocode snapshot it stood for (`joint_rules::Stage4Snapshot`) and saved in this shape; no step.
//! The last release warns about the newer format number, opens what it can read and keeps the rest.
