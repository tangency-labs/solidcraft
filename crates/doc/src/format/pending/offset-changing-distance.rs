//! A SurfaceOffset feature (Offset Surface) may save `changing` (#40206): a distance that changes
//! along the picked faces. `along` is the direction it runs in, a vector or a picked line as a Rib's
//! `growth` saves it, or a curved edge it runs along, saved as a picked edge is; `then`, the distances after the feature's own `distance`, each `[position,
//! distance]`, the position from 0, where the picked faces begin along the direction (or the curved
//! edge begins) and `distance` is, to 1, where they end (or it does); `smooth`, whether it runs smoothly through three or more.
//! An offset by one distance saves none of these, as before, so older designs need no
//! transformation. The last release warns about the newer format number; it can't read `changing`,
//! so it keeps what it can't read and offsets the faces by `distance` everywhere.
//! With it, the feature also saves `distances_saved_with`, as a Thicken with a varying thickness
//! does: the `distance` it goes with, and in `inputs` the design's `units` and the parameter `names`
//! of the distances in `then`. An older build writes both back as they came. Where the distance is
//! not the same any more, or one of `then` is another length in the design's units of now, this
//! build drops `changing` with a warning, and the faces are offset by `distance` everywhere, as
//! that build showed. The model that build saved with the design is not taken for the feature's:
//! the design is evaluated.
