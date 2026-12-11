//! Joint Plate (#21885): saves a joint plate's welds and edges (`weld`: the edge preparation
//! `prep`, fillet `leg`, bevel `angle` and `land`, `top_chamfer`, `overhang`, `process` and
//! `finish`, left out at their defaults) and its `hole_chamfer` (left out at none, `0 mm`). The
//! lengths and the angle are expressions, as the plate's other sizes are. Older plates have
//! neither and keep their square edges with no chamfers; no step. The weld runs are worked out at
//! each evaluation and not saved.
//! The last release warns about the newer format number, opens what it can read and keeps the rest.
