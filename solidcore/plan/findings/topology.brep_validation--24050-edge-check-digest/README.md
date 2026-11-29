# #24050: one more hole leaves the other edges of its face clean

![Two panels, each a top view of a plate with a three by three grid of holes and one smaller new hole between the first four. Left, main: the top face gained a loop, so its digest changed, and with it the digest of every edge on it; every other rim and the plate's outer edges are tested again, and 104 of 315 edges are clean after the cut. Right, with the change: an edge's digest holds of each face only its surface, tolerance and domain and the face use's sense, which did not change; the other rims and the outer edges are clean and their tests skipped, only the new hole's edges are tested, and 312 of 315 edges are clean.](24050-edge-check-digest.svg)

Look at the rims of the old holes: on main the check tests them all again after one more hole is cut, though nothing they read changed. With the change, only the new hole's edges are tested.

The editable `.vectorcraft` document and the live-text SVG were made and exported by the official VectorCraft 0.24.1 headless CLI (Linux x86_64 release archive, SHA-256 checked against the release's digest). No SVG was written by hand. Every drawing step is in `commands.json`, and `provenance.json` records the commands, the release and file hashes, and the export. Output paths in `commands.json` are relative to `solidcore/plan/findings/`.

The figure is a schematic of the mechanism, not to scale: nine holes stand for the hundred of the counted case. Its counts are `CheckMemo::last_clean` on main `490b85e010`: a plate less 100 holes, one more hole cut, the result read back from its record and checked, 104 of 315 edges clean before the change and 312 after; the 3 edges not clean are the new hole's. Hole seams and the plate's side edges stay clean either way, since their faces don't change. `check_memo_incremental.rs::moving_one_hole_leaves_the_other_edges_clean` pins the same behaviour on a smaller plate.

The source and the SVG ask for Helvetica (20 pt bold title, 14 pt labels, 12 pt notes) on a white artboard, in the palette of `docs/agent-style.md`. The SVG keeps its text live (`outlineText: false`) and was exported after the rendered PNG was inspected.

**Preview font:** Helvetica is not installed on the machine that drew this. VectorCraft drew the PNG preview in its bundled Source Sans 3; the editable source and the SVG keep Helvetica.
