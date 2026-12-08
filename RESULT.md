# #18928 — retire edgeuse_convexity_propagates_step_off_failure

PR: not opened from here (lane leaves COMMIT_MSG.txt + LANE-PR-BODY.md for the harness to push as a draft from the fork).

## State of the branch (api-burn/sc-18928, on main c135bd7709)
1. Two cherry-picked commits from #20914, j4py's authorship kept:
   - bb0e5cce69 flag removed, loop-less edge use refused (conflicts resolved onto `solidcore-kernel`; addendum dropped since `plan/` left the tree).
   - f7d242fa28 p5 runner + tests; adapted to main's typed `TopologyFailure::EdgeUseNotInLoop` / `SteppedOffFace`.
2. Uncommitted (COMMIT_MSG.txt): the 50 golden rows in format 2, derived, not blessed by a run.

## What is proved
- No reference to the flag remains (`git grep` empty).
- All 50 rows on main equal #20914's bless-base rows case by case, so the derived rows equal #20914's Linux bless; diff touches `ints` only.
- Test helper types/APIs checked against main by reading (Region::new, Shell, ShellMembers::Edgeuse, Line::bounded, EdgeUseNotInLoop → 1007).

## Not proved here / left
- Nothing compiled or ran: buildq refuses this worktree (not under ~/Documents/GitHub) and SolidCraft cargo jobs; CI must run fmt, clippy, the wr84 tests, goldens and the kernel rig.
- Takeover etiquette: the comment on #20914 linking the new PR is public, so it is left for the coordinator.
- j4py's commits carry their own `Co-Authored-By: Claude` trailers; left as their text.
