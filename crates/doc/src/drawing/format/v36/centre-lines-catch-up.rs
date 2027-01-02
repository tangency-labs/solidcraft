//! A drawing's centre line can run between two straight edges instead of through two points: it
//! saves `between`, the two edges by their persistent names, in place of `a` and `b`, and is drawn
//! midway between the edges when they are parallel, else halving the angle between them, over the
//! length both share. A line through points saves `a` and `b` as before, byte for byte, and an
//! older drawing has no `between`, so nothing in it is rewritten. The last release (v0.64.0) warns
//! about the newer drawing format, opens what it can read and keeps each line between edges as it
//! was saved, through a save, without drawing it (`crates/doc/src/newer_file.rs`,
//! `drawing/newer.rs`).
//!
//! A drawing can save `centre_style`: how its centre marks and lines are drawn, as lengths on paper
//! (`extension_mm`, how far automatic marks and lines run past their circle or ends; `gap_mm`, the
//! gap between a mark's small cross and its arms; `mark_mm`, that small cross's size; `break_mm`,
//! the break each side of a dimension's line or text that a mark or line crosses). It is saved
//! only when the drawing has a style of its own; a drawing at the default saves none, as before, and
//! an older drawing has none, so nothing in it is rewritten. The last release (v0.64.0) warns about
//! the newer drawing format, opens the drawing and draws its centre marks and lines as it always did:
//! automatic ones 2 mm past their circle or ends, every mark one stroke each way, each broken 1 mm
//! each side of a dimension it crosses. It keeps `centre_style` as it was saved, through a save,
//! as a field it doesn't understand (`drawing/newer.rs`).
//!
//! The style can also save `breaks`, `text` when a centre mark or line breaks only at a dimension's
//! text and runs on through its lines, and `break_at_text`, true when it also breaks at every other
//! annotation that carries text: notes, balloons, GD&T frames and datum boxes, view labels, detail
//! and section letters, placed symbols' text and revision tags. Each is saved only when set; a style
//! without them breaks at a dimension's lines and text and at nothing else, as every drawing did.
//! v0.64.0 keeps them with the rest of `centre_style` and draws today's breaks.
//!
//! A drawing's centre mark can lie along a straight edge instead of the sheet's axes: it saves
//! `along`, the edge by its persistent name, and is drawn turned with the edge as its view shows it.
//! A mark on the sheet's axes saves no `along`, byte for byte as before, and an older drawing has
//! none, so nothing in it is rewritten. The last release (v0.64.0) reads a centre mark with
//! unknown fields refused, so it warns about the newer drawing format, opens the drawing, lists
//! each aligned mark as one it doesn't understand and keeps it as it was saved, through a save,
//! without drawing it. Until it is updated it won't delete the view such a mark is on
//! (`crates/doc/src/newer_file.rs`, `drawing/newer.rs`).
//!
//! A drawing's dimension can measure a pitch circle: kind `pitch`, the circle by its id, with
//! `diameter` saved only when true, as a radial dimension saves it. It finds the circle again by
//! that id, so it follows the holes the circle goes through, and is lost while the circle is
//! deleted. Every other dimension saves as before, byte for byte. A drawing can also save
//! `pitch_text`, the text a new pitch circle dimension starts with, only when it isn't the default
//! `{value} PCD`; each dimension keeps its own copy as its `override_text`. An older drawing has
//! neither, so nothing in it is rewritten. The last release (v0.64.0) warns about the newer drawing
//! format and opens the drawing. It reads dimensions one record at a time, so it lists each pitch
//! circle dimension as one it doesn't understand and keeps it as it was saved, through a save,
//! without drawing it. It keeps `pitch_text` the same way, as a field it doesn't understand. Until
//! it is updated it won't delete the pitch circle or the view such a dimension names, as the
//! dimension refers to them (`drawing/newer.rs`).
//!
//! A dimension can also measure between centres: kind `centres`, with ends `a` and `b`, each a
//! centre mark (`mark`), a centre line or one of its ends (`line`, `line_end` with `end` 0 or 1)
//! or a pitch circle's centre (`circle`), by id, or a model point (`point`) or straight edge
//! (`edge`) as a linear dimension names them, and `direction` and `reading` as a linear one's.
//! It is lost while an annotation it names is deleted. Every other dimension saves as before. The
//! last release (v0.64.0) lists each such dimension as one it doesn't understand and keeps it as
//! it was saved, through a save, without drawing it; until it is updated it won't delete the centre
//! annotations or the view such a dimension names (`drawing/newer.rs`).
//!
//! A dimension can also measure the angle between centre lines: kind `centre_angle`, with lines `a`
//! and `b`, each a centre line (`line`, by id), a straight model edge (`edge`), or a pitch circle's
//! radius through one of its holes (`radius`: the circle's id and the hole's edge), with `reading`
//! and `other_side` (saved only when true) as an angle's. v0.64.0 sets each one aside, keeps it
//! through a save without drawing it, and won't delete the centre line, pitch circle or view it
//! names (`drawing/newer.rs`).
//!
//! A chain's point, or a set's origin or target, can also be a centre annotation of its view: a
//! centre mark (`mark`), one of a centre line's own ends (`line_end` with `end` 0 or 1) or a pitch
//! circle's centre (`circle`), by id, saved as a dimension between centres saves the same end. It is
//! lost while that annotation is deleted. A chain or set of model corners saves as before, byte for
//! byte, and an older drawing has none, so nothing in it is rewritten. v0.64.0 reads such a point as
//! no point it knows, so it lists the dimension as one it doesn't understand and keeps it as it was
//! saved, through a save, without drawing it; until it is updated it won't delete the centre
//! annotations or the view such a dimension names (`drawing/newer.rs`).
//!
//! A note's leader can end on a centre annotation of its view: an anchor `centre` with its `view`
//! and `on`, or a branch `centre`, each naming a centre mark (`mark`), a centre line (`line`) or
//! one of its own ends (`line_end` with `end` 0 or 1), or a pitch circle's centre (`circle`), by
//! id, as a dimension between centres names the same end. A leader on a centre line ends on its
//! middle. It is lost while that annotation is deleted. A placed symbol's anchor can be one too.
//! Every other note and placed symbol saves as before, byte for byte, and an older drawing has
//! none, so nothing in it is rewritten. v0.64.0 reads such an anchor or branch as none it knows, so
//! it lists the note or placed symbol as one it doesn't understand and keeps it as it was saved,
//! through a save, without drawing it; until it is updated it won't delete the centre annotations
//! or the view such a note names (`drawing/newer.rs`).
//!
//! A drawing can save `auto_centres`: whether new views start with automatic centre marks
//! (`new_views`: a base view on, a view made from another as its parent has them) and `kinds`,
//! which automatic marks and lines its views draw (`holes`, other round edges `rounds`, centre
//! lines seen from the side `axes`, `bolt_circles`, centre lines through the rows and columns of
//! hole grids `patterns`, saved only when on; a radius from `min_radius_mm` up to
//! `max_radius_mm`; arcs that cover at least `min_arc_deg` of their circle). A view's automatic
//! marks can save `kinds` of their own in the same shape; a view with none follows its nearest
//! parent that has some, then the drawing's. Each is saved only when set; the default is what every
//! drawing drew before (every kind but hole grids' lines, any radius, whole circles only, new views
//! off), so a drawing at the default saves none, and an older drawing has none, so nothing in it is
//! rewritten. v0.64.0 draws no hole grid's lines, as before. A view a
//! rule started saves only `centre_marks`, as before. The last release (v0.64.0) warns about the
//! newer drawing format and opens the drawing. It draws each view's automatic marks as it always
//! did, every kind at any radius on whole circles, and its own new views start without them; it
//! keeps `auto_centres` as it was saved, through a save, as a field it doesn't understand. It reads
//! a view with unknown fields in its automatic marks refused, so it lists a view with `kinds` of
//! its own as one it doesn't understand, with what is on that view or made from it (its
//! dimensions, notes, marks and the views projected from it), and keeps them as they were saved,
//! through a save, without drawing them. Until it is updated it won't delete the sheet such a view
//! is on, or the view it is made from (`crates/doc/src/newer_file.rs`, `drawing/newer.rs`).
