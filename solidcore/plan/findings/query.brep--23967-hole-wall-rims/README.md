# #23967: a hole wall's box, without solving its rims again

![Two panels, each a section through one hole of a plate with z up. In both, the plate's section is either side of the hole, the box so far fills the plate and the hole between them, the hole's wall runs from z 0 to 10, and its rims are at z 0 and 10. Left, main: the wall's loose box runs from z -1 to 11, past the box so far, so the face pass solves the wall, and the wall's own box solves both rims again: 2 edge solves per hole. Right, with the change: the rims are inside the box already. Only the cone's candidate points outside the box, at z -1 and 11, are classified against the face. They lie off it and add nothing: 0 edge solves per hole.](23967-hole-wall-rims.svg)

Look at the rims: on main, the wall's box solves them although the B-rep's box already holds them. With the change, only the cone's candidate points outside the box are tested.

The editable `.vectorcraft` document and the live-text SVG were made and exported by the official VectorCraft 0.24.1 headless CLI (Linux x86_64 release archive, SHA-256 checked against the release's digest). No SVG was written by hand. Every drawing step is in `commands.json`, and `provenance.json` records the commands, the release and file hashes, and the export. Output paths in `commands.json` are relative to `solidcore/plan/findings/`.

The figure is a schematic of the mechanism, not to scale: one hole of a 10 mm plate, cut by a tool from z -1 to 11. Its counts come from `solidcore/crates/solidcore/tests/tight_box_planar_face_edges.rs` on main `0275dbf3ad`: a 40 x 30 x 10 plate less 6 holes, 12 edge tight-box solves before and 0 after; a cylinder, 4 before and 2 after.

The source and the SVG ask for Helvetica (20 pt bold title, 14 pt labels, 12 pt notes) on a white artboard, in the palette of `docs/agent-style.md`. The SVG has 22 live text nodes (`outlineText: false`), exported after the rendered PNG was inspected.

**Preview font:** Helvetica is not installed on the machine that drew this. VectorCraft drew the PNG preview in its bundled Source Sans 3; the editable source and the SVG keep Helvetica.
