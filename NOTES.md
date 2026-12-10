# #29727

Cause: NOT found. The closed shell goes `solidcore_ops::offset::shell_with`
(solidcore/crates/solidcore-ops/src/offset.rs) -> `shell_brep`
(solidcore-offset thin_features.rs) -> `do_extended_offset`, then `shell_difference`
(offset_executive/p2.rs). Which step loses the walls is unconfirmed: the buildq
diagnosis runs were OOM-killed or hit the client time limit. The 20 s is unexplained.

Change: fallback only. `shell_with` refuses a closed inward shell with no new region.
The real fix needs the inner face and region counts after `run_shell_offset` and after
`shell_difference`, then a fix in whichever drops the cavity.

Unsure: that every lost-cavity path passes `shell_with` (CI's engine test shows it).
Walls 0.03 / 0.1 running past 4 minutes are untouched.

CI-FILTERS: solidcraft-engine a_closed_shell_of_a_cone; solidcore-ops offset
