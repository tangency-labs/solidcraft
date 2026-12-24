//! Sheet metal: rules, Flange (base, edge, contour), Path Flange, Tab, Hem, Unfold/Refold, Convert to Sheet Metal,
//! the flat pattern (outline, bend lines, bend table) and its DXF export.

use cad_geom::det::DetMath;
use cad_values::{Vec2, Vec3};
use serde_json::{Value, json};
use solidcraft_doc::expr::Kind;
use solidcraft_doc::hardware_catalog::{HOLE_TOLERANCE, HardwareKind, hardware_size, hardware_sizes_of};
use solidcraft_doc::sheet::{self, SheetRule, compact_number as compact};
use solidcraft_doc::sheet_library as library;
use solidcraft_doc::{BodyName, CornerJoinKind, SheetEdgeName, SketchId};
use solidcraft_doc::{FacePick, Position};
use solidcraft_doc::{FeatureKind, FlangeEdge, FlangeSegment};
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Aabb2, Ring};

use super::CommandSpec;
use super::features::{add_feature, built_length, check_expr, default_extrude_profiles, feature_sketch, sketch_id};
use crate::params::{bad, bool_, expr, expr_problem, req_expr, str_, string_list, vec3};
use crate::schema::features::FeatureResult;
use crate::schema::sheet::{
    BeadParams, BendTableFormat, BendTableParams, BendTableResult, ConvertParams, CornerJoinParams, DxfFile, ExportDxfParams, ExportDxfResult,
    FlangeParams, FlatCircle, FlatHardware, FlatPatternParams, FlatPatternResult, FlatSegment, FlatShape, FoldParams, HardwareInfo,
    HardwareKindParam, HardwareParams, HardwareResult, HemParams, JogParams, LibraryRule, LibrarySource, ListedRule, ManageRulesParams,
    ManageRulesResult, MeasureBodyParams, PathFlangeParams, PerforateParams, RecognizeParams, RuleFeatureError, RuleLibraryParams, RuleLibraryResult,
    RuleReply, RulesParams, RulesResult, SheetBodyMeasure, TabParams, UnfoldParams,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const FLANGE_CONTRACT: TypedContract<FlangeParams> = TypedContract::new();
const CORNER_JOIN_CONTRACT: TypedContract<CornerJoinParams> = TypedContract::new();
const PERFORATE_CONTRACT: TypedContract<PerforateParams> = TypedContract::new();
const HARDWARE_CONTRACT: TypedContract<HardwareParams> = TypedContract::new();
const HEM_CONTRACT: TypedContract<HemParams> = TypedContract::new();
const FOLD_CONTRACT: TypedContract<FoldParams> = TypedContract::new();
const JOG_CONTRACT: TypedContract<JogParams> = TypedContract::new();
const UNFOLD_CONTRACT: TypedContract<UnfoldParams> = TypedContract::new();
const CONVERT_CONTRACT: TypedContract<ConvertParams> = TypedContract::new();
const TAB_CONTRACT: TypedContract<TabParams> = TypedContract::new();
const BEAD_CONTRACT: TypedContract<BeadParams> = TypedContract::new();
const RECOGNIZE_CONTRACT: TypedContract<RecognizeParams> = TypedContract::new();
const MEASURE_BODY_CONTRACT: TypedContract<MeasureBodyParams> = TypedContract::new();

const RULES_CONTRACT: TypedContract<RulesParams> = TypedContract::new();
const MANAGE_RULES_CONTRACT: TypedContract<ManageRulesParams> = TypedContract::new();
const RULE_LIBRARY_CONTRACT: TypedContract<RuleLibraryParams> = TypedContract::new();

const PATH_FLANGE_CONTRACT: TypedContract<PathFlangeParams> = TypedContract::new();
const FLAT_PATTERN_CONTRACT: TypedContract<FlatPatternParams> = TypedContract::new();
const BEND_TABLE_CONTRACT: TypedContract<BendTableParams> = TypedContract::new();
const EXPORT_DXF_CONTRACT: TypedContract<ExportDxfParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("sheet.flange", "Flange", crate::checked!("sheet.flange", flange)).begins_edit()
        .at("SHEET METAL", "CREATE")
        .icon("flange")
        .contract(&FLANGE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
        "base: sketch + profiles? (omitted: nested outlines keep holes; rule?, flip?) | contour: sketch + curves (open chain of lines and tangent arcs) + distance; radius? (default: rule); \
         orientation?: center|side1|side2 (where the contour lies across the sheet thickness; default side1); \
         symmetric?: bool (the distance each way across the sketch plane; total width is twice the distance); rule?, flip?, reverse? | \
         edge: edges: [[x,y,z] on top/bottom edges, or {point: [x,y,z], angle?, height?, segments?} for an edge with its own angle and height, \
         or split into 1…64 segments [{from, to, angle?, height?, flip?}] that tile the stretch the sheet still has there (from, to are \
         fractions 0…1 of it, first from 0, last to 1; consecutive segments that match make one bend)] + \
         height (along the flange, to its far edge), angle? (default 90 deg), radius? (default: rule), \
         height_from?: outer|inner|tangent (where the height is measured from: the outer virtual sharp (default), \
         the inner virtual sharp, or past 90 deg the line square to the flange touching the bend's outside (tangent; up to 90 deg the outer sharp)), \
         position?: inside|outside|middle|material_outside|tangent (where the bend starts: the outer virtual sharp on the edge (default), \
         the bend starting at the edge (bend_outside is the same), half way, the inner virtual sharp on the edge, \
         or the bend's outer face tangent to the edge's face (below 90 deg the bend's end on that face)), \
         offset? (how far each bend moves out past its position, the panel growing by that strip; negative moves it in; default 0), \
         start_setback?, end_setback? (how far each flange, its bend with it, stops short of its edge's start and end, the start met first walking along the edge with the sheet on the left; \
         only at an end no other edge of the feature meets, a corner between two of its edges closing as without them; \
         the rule's bend relief is cut beside each end it stops short of, or where the sheet runs on less than its width past the end, the sheet is cut back to the bend's tangent line; default 0), \
         start_extension?, end_extension? (how far each flange's flat runs on past its bend's start and end, at the same ends, the bend staying as long as the edge; default 0), flip?, body?, corner_relief_shape?: notch|round|rectangular|tear and corner_relief? (size across): \
         the relief at the corners these flanges make (default: the rule's); \
         bend_relief_shape?: rectangular|obround|tear (the relief beside a bend's end where the sheet runs on past it; default: the rule's); \
         k_factor?: 0…1 or bend_allowance?: length (one of them: these flanges' bends unfold by that K-factor, or by the one that gives each bend that flat length at its own angle, \
         K = (allowance / angle in radians − radius) / thickness, which may lie outside 0…1; the folded part is the same; default: the rule's K-factor); \
         then?: [{angle?, height, flip?}] further bends (at most 16), each a flange on the far edge of the one before, flip: true turns that bend the other way (edge only); \
         profile?: sketch (one closed profile on the flange's plane, bottom line on the edge: the flange's outline past the bend, its holes cut-outs, its stretch of the edge and its height; one plain edge) or profile_sketch?: true (draw that sketch first, a rectangle edge-long and `height` high on the flange's face, four joined lines with no constraints or dimensions; edit it to reshape the flange) (edge only); \
         type?: base|edge|contour (default from the inputs). \
         Thickness, K-factor and bend radius come from the rule (sheet.manage_rules); passing them here is refused \
         (but an edge flange's own k_factor), and so is the corner or bend relief, k_factor or bend_allowance on a base or contour flange",
        feature_common_doc!(),
    )),
    CommandSpec::new("sheet.path_flange", "Path Flange", crate::checked!("sheet.path_flange", path_flange)).begins_edit()
        .at("SHEET METAL", "CREATE")
        .icon("path_flange")
        .contract(&PATH_FLANGE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
        "edge: [x,y,z] on a top or bottom edge of the sheet; sketch + curves: an open chain of sketch lines drawn on a plane across \
         that edge, from the edge out (each line one flange as long as the line, to the outer face from the virtual sharp; each \
         corner one bend, turning the way the lines turn); radius? (default: rule); body?. One feature, one body",
        feature_common_doc!(),
    )),
    CommandSpec::new("sheet.tab", "Tab", crate::checked!("sheet.tab", tab)).begins_edit()
        .at("SHEET METAL", "CREATE")
        .icon("sheet_tab")
        .contract(&TAB_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "sketch?: id|name (default: active or last sketch), drawn on a flat face of a sheet (either side) or in a plane level with one; \
             profiles? (default: all): closed profiles touching or overlapping that face's outline; exact_regions?: bool (as solid.extrude); body? (default: the sheet whose face \
             the profile meets). The profile's area joins that panel of the same body through the sheet's thickness (no new body): it \
             unfolds with its panel, and later flanges, hems and folds can use its edges. Refused when the profile doesn't meet the \
             face, adds nothing, reaches into a bend zone, would overlap another panel once folded or flat or would join more than one panel, \
             or the sheet is unfolded",
            feature_common_doc!(),
    )),
    CommandSpec::new("sheet.corner_join", "Corner Join", crate::checked!("sheet.corner_join", corner_join))
        .at("SHEET METAL", "MODIFY")
        .icon("corner_join")
        .contract(&CORNER_JOIN_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "covering, covered: central edge names <face>|<face>, e.g. F3:bend.inner:F2:side:l1|F3:bottom:F2:side:l1; kind?: butt (default, a rip: both flanges cut back square by half the gap), partial_overlap or full_overlap; \
             overlap: length expression for partial_overlap only; gap?: length expression (default: sheet rule); body?: sheet body",
            feature_common_doc!(),
        )),
    CommandSpec::new("sheet.perforate", "Perforate", crate::checked!("sheet.perforate", perforate)).begins_edit()
        .at("SHEET METAL", "CREATE")
        .icon("perforate")
        .contract(&PERFORATE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
        "diameter, pitch: expr; margin?: expr (clear of edges, cut-outs, bends and the outline; default: the diameter); pattern?: staggered (60°, default) | square; cut?: annotate (default) | model (the holes cut into the solid too, each on a flat panel clear of every bend; margin at least 0.01 mm); body?; sketch? + profiles? (the outline: closed profiles of a sketch on a face of the sheet; holes only inside them, out of their inner loops) - a perforation field over the whole flat sheet or inside the outline: holes in the flat pattern (perforations), the DXF (layer PERFORATION) and the measured volume, and with cut: model in the B-rep (#732)",
        feature_common_doc!(),
    )),
    CommandSpec::new("sheet.bead", "Bead", crate::checked!("sheet.bead", bead)).begins_edit()
        .icon("rib")
        .contract(&BEAD_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "sketch? (default: active or last sketch) + curves: straight sketch lines on a face of a planar panel of a sheet, one bead along each (its ends where the end ramps meet \
             the face); depth, width: expr (on the side it stands out of, width between the flanks' virtual sharps); angle?: expr (flanks, default \
             45 deg) | crown_width?: expr; base_radius?, crown_radius?: expr (inner, default: the rule's bend radius); end_length?: expr (each end's \
             ramp, default 3 x depth); margin?: expr (warns nearer than this to edges, cut-outs, bends and beads; default 3 x thickness); shape?: \
             trapezoid; flip?: bool (out of the other face); body? (default: the one sheet whose planar panel the first centreline lies on) - formed \
             beads (stiffening ribs) that keep the sheet's thickness: in the folded solid, listed in the flat pattern (beads) and drawn in the DXF \
             (FORM_UP / FORM_DOWN); the flat blank stays flat",
            feature_common_doc!(),
        )),
    CommandSpec::new("sheet.hardware", "Press-in Hardware", crate::checked!("sheet.hardware", hardware)).begins_edit()
        .at("SHEET METAL", "CREATE")
        .icon("press_in_hardware")
        .contract(&HARDWARE_CONTRACT)
        .output(output_schema_for::<HardwareResult>)
        .params(concat!(
        "kind: nut|flush_nut|stud|standoff; thread: \"M3\" (ISO metric coarse; the sizes each kind has are in docs/hardware-catalogue.md); length?: expr (stud and standoff: required; a nut takes none); diameter?: expr (the mounting hole: the table's size to 0.08 mm over it; default the table's); sketch + points? (the holes' centres, as solid.hole), single?, flip? | position: [x,y,z] on the sheet's face; direction?; targets? - cuts the mounting hole of press-in hardware (a plain through hole, in the folded part, the flat pattern and the DXF) and records the hardware on it: kind, thread, length and part (e.g. nut.m3). A sheet thinner than the hardware's minimum is refused; a centre nearer an edge, a cut-out or a bend than its minimum is a warning (the hole is still cut). Redefine the hole with this command, not solid.hole",
        feature_common_doc!(),
    )),
    CommandSpec::new("sheet.hem", "Hem", crate::checked!("sheet.hem", hem)).begins_edit()
        .at("SHEET METAL", "CREATE")
        .icon("hem")
        .contract(&HEM_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!("edges: [[x,y,z] on sheet edges]; length (to the outer face); gap? (between the leg and the face it folds over, twice the bend's inner radius; default: rule); flip?; body?", feature_common_doc!())),
    CommandSpec::new("sheet.fold", "Fold", crate::checked!("sheet.fold", fold)).begins_edit()
        .at("SHEET METAL", "CREATE")
        .icon("fold")
        .contract(&FOLD_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
        "line: sketch + curve (a sketch line on a flat face of the sheet; followed when the sketch changes) or points: [[x,y,z], [x,y,z]]; \
         angle? (default 90 deg; at most 180 deg); radius? (default: rule); position?: centerline|start|end|mould (where the line sits in the bend, default centerline; a fold of 180 deg has no mould line); \
         stays?: left|right (the side of the line as drawn that stays, seen from the sheet's surface) or fixed?: [x,y,z] on the sheet, on that side \
         (default: the side with more of the sheet joined to it; decided once, as the fold is made, and kept); flip? (fold the other way); body?",
        feature_common_doc!(),
    )),
    CommandSpec::new("sheet.jog", "Jog", crate::checked!("sheet.jog", jog)).begins_edit()
        .at("SHEET METAL", "CREATE")
        .icon("jog")
        .contract(&JOG_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
        "line: sketch + curve (a sketch line across a flat panel; followed when the sketch changes) or points: [[x,y,z], [x,y,z]]; \
         offset: expr (the height of the step); measure?: outside|inside|faces (what the offset is measured between: outer face to outer face, \
         inner face to inner face, or a face to the same face; default outside); angle? (default 90 deg, both bends); radius? (default: rule); \
         position?: start|middle|end (where the line sits in the jog, from the line toward the side that moves; default start); \
         stays?: left|right (the side of the line as drawn that stays, seen from the sheet's surface) or fixed?: [x,y,z] on the sheet, on that side \
         (default: the side with more of the sheet joined to it; decided once, as the jog is made, and kept); flip? (step the other way); body? - two bends and a straight wall \
         in one feature; an offset too small for the bends is refused with the smallest that fits",
        feature_common_doc!(),
    )),
    CommandSpec::new("sheet.unfold", "Unfold", crate::checked!("sheet.unfold", unfold)).begins_edit()
        .at("SHEET METAL", "MODIFY")
        .icon("unfold")
        .contract(&UNFOLD_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!("body? (default: the last sheet body) — all bends; fixed?: [x,y,z] on the flat panel that stays where it is (default: the largest flat panel, or the one an earlier unfold of the sheet fixed)", feature_common_doc!())),
    CommandSpec::new("sheet.refold", "Refold", crate::checked!("sheet.refold", refold)).begins_edit()
        .at("SHEET METAL", "MODIFY")
        .icon("refold")
        .contract(&UNFOLD_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!("body? (default: the last unfolded sheet)", feature_common_doc!())),
    CommandSpec::new("sheet.convert", "Convert to Sheet Metal", crate::checked!("sheet.convert", convert)).begins_edit()
        .at("SHEET METAL", "CREATE")
        .icon("convert_sheet")
        .contract(&CONVERT_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "body (a solid or a surface body); rule?; bends?: [[x,y,z] on sharp edges]. (#6748) surfaces become the rule's \
             sheet, its thickness, radius and reliefs whatever the body's: every face of the body but skip?: [faces left out, \
             as points or names], each a panel however thin the body (a thin plate is six panels; sheet.recognize reads a \
             body that is sheet metal already as one sheet); or, with face?: [x,y,z] on a face or its name from model.faces, \
             and faces?: [more faces], those faces and every face a bend joins to them. No face is fixed. A cylinder or cone \
             is a roll at its own radius, and a bend modelled with its radius is a bend (pick it on its roll); every sharp \
             edge between two faces of the sheet is cut open with the rule's gap but the `bends`; a ring of bends that doesn't \
             close (a tube's walls) is refused, one that does (strips bent alike, side by side between two panels) is not; \
             the faces' holes become cut-outs, but engrave?: [the walls and floor of a recess in a face] makes that recess a \
             pocket of the face's panel, as deep as its floor lies; panels whose material would overlap are refused, naming \
             them; direction?: inside (default) | outside (the side of the faces the material lies on). The folded sheet takes \
             the body's place as a body of its own, named after the body, and sheet.flat_pattern shows its flat; \
             keep_body?: bool (true: the body stays beside the sheet, which takes the next free name, `Block (2)`, so one body \
             can be the template for several sheets; default false). Turning it off or on later never renames the sheet",
            feature_common_doc!(),
        )),
    CommandSpec::new("sheet.recognize", "Recognize Sheet Metal", crate::checked!("sheet.recognize", recognize)).begins_edit()
        .at("SHEET METAL", "CREATE")
        .icon("convert_sheet")
        .contract(&RECOGNIZE_CONTRACT)
        .output(output_schema_for::<FeatureResult>)
        .params(concat!(
            "body (sheet metal already: a shell, a plate, an imported part, of one even thickness); face?: [x,y,z] on a face, or its \
             name from model.faces, whose side is the sheet's surface (default: the body's largest face's side); skip?: [faces left \
             out]; bends?: [[x,y,z] on sharp edges]; rule? | new_rule?: name (a new rule of the body's own thickness and the radius \
             most of its modelled bends have, the rest the active rule's). (#6748) The body becomes the rule's sheet with no picks: \
             a cylinder modelled between two planes is a bend, other cylinders and cones are rolls, every other sharp edge is cut \
             open with the rule's gap but the `bends`; a body of walls of two thicknesses is refused, naming them (Convert takes \
             its surfaces). sheet.measure_body reads what Recognize reads",
            feature_common_doc!(),
        )),
    CommandSpec::new("sheet.measure_body", "Measure Sheet Metal Body", crate::checked!("sheet.measure_body", measure_body))
        .contract(&MEASURE_BODY_CONTRACT)
        .output(output_schema_for::<SheetBodyMeasure>)
        .icon("measure")
        .noundo()
        .params(
            "body; face? (as sheet.recognize) → thickness_mm (the body's own), bend_radii_mm (the inside radius of each bend \
             modelled with its radius) and surface (a point on a face of the side that is the sheet's surface); a body of no one \
             even thickness is refused, naming its thicknesses",
        ),
    CommandSpec::new("sheet.manage_rules", "Sheet Metal Rules", crate::checked!("sheet.manage_rules", rules))
        .contract(&MANAGE_RULES_CONTRACT).output(output_schema_for::<ManageRulesResult>).at("SHEET METAL", "MODIFY").icon("sheet_rules").params(
        "name (new or existing); thickness?, k_factor?, bend_radius?, relief_width?, relief_depth?, corner_relief?, hem_gap?, gap? (expressions; `Thickness` is the rule's; \
         gap: between flanges that meet at a corner, whose ends are closed toward each other at any angle); \
         corner_relief_shape?: notch|round|rectangular|tear (what is cut where two bends meet at a corner of the panel they stand on: round and rectangular a relief \
         `corner_relief` across; tear none, each bend's end is cut straight from the corner to its flange's end; default notch); \
         bend_relief_shape?: rectangular|obround|tear (the bend relief beside a bend's end where the base runs on: a slot relief_width wide and \
         relief_depth past the bend line, default rectangular; obround rounds its inner end and needs relief_depth at least half relief_width; \
         tear removes nothing and cuts the flat pattern along the bend's end); \
         angle_display?: bend|included (how the DXF bend notes read the bend angles: the bend angle, default, or the included angle \
         left between the bend's sides, 180° less it; the bend table gives both, and a flange's `angle` is always the bend angle); \
         unfold_method?: k_factor|deduction|allowance (where the bends' K-factor comes from: k_factor, default, or worked out from \
         unfold_value, a press brake chart's 90° bend deduction or allowance for this thickness and radius); unfold_value? (length expression); \
         active?: bool; delete?: bool (refused while a sheet metal feature uses the rule); material?: text (the material the rule is for, a label saved with it); \
         gauge?: with material, a gauge (16 ga) or metric thickness (1.5 mm) of the standard library (sheet.rule_library): the rule takes its thickness and keeps its own bend radius; \
         its K-factor is the bend model's estimate at the rule's R/T for bend_method?: air|bottoming|coining (default air), said in notes, \
         unless k_factor is given; notes also say when the radius is under the material's published minimum",
    ),
    CommandSpec::new("sheet.rule_library", "Sheet Metal Standard Library", crate::checked!("sheet.rule_library", rule_library))
        .contract(&RULE_LIBRARY_CONTRACT)
        .output(output_schema_for::<RuleLibraryResult>)
        .icon("sheet_rules")
        .noundo()
        .doc_only()
        .params(
            "material? → the standard library: common materials in standard gauges, each with its thickness (expression and mm), \
             the gauge's chart, the material's hardness for the generic K-factor chart, its published minimum inside radius where there \
             is one, and the ids of the published tables they come from (sources). The working radius is the tooling's. \
             sheet.manage_rules {name, material, gauge} makes a rule of one",
        ),
    CommandSpec::new("sheet.rules", "List Sheet Metal Rules", crate::checked!("sheet.rules", list_rules))
        .contract(&RULES_CONTRACT).output(output_schema_for::<RulesResult>).icon("sheet_rules").noundo().doc_only().params("→ rules with their expressions and values, and the active one"),
    CommandSpec::new("sheet.flat_pattern", "Create Flat Pattern", crate::checked!("sheet.flat_pattern", flat_pattern))
        .at("SHEET METAL", "CREATE")
        .icon("flat")
        .noundo()
        .contract(&FLAT_PATTERN_CONTRACT)
        .output(output_schema_for::<FlatPatternResult>)
        .params(
            "body?, summary?: bool (default false; replace outline and cutout point lists with compact shapes) → flat size (flat_size_mm), blank's own length × width (blank_size_mm), counter-clockwise turn in degrees to bring the blank's length horizontal (blank_angle_deg, kept to 0.01°), how its axes were chosen (blank_axes: bends|min_area), outline loops and cut-outs (flat coordinates, as point lists), cutout_shapes (the same cut-outs exactly, in the same order: {circle: {center, radius}} for a round hole, else {segments: [{line: [a, b]} | {arc: {center, radius, start_deg, sweep_deg}} | {polyline: [...]}]}), pockets (with their own cutout_shapes), bend lines and the bend table",
        ),
    CommandSpec::new("sheet.export_dxf", "Export Flat Pattern as DXF", crate::checked!("sheet.export_dxf", export_dxf)).icon("dxf")
        .noundo()
        .contract(&EXPORT_DXF_CONTRACT)
        .output(output_schema_for::<ExportDxfResult>)
        .params(
            "body?, path?, units?: mm|inches (default mm: the drawing in millimetres, $INSUNITS 4; inches: every coordinate, radius and text height in inches, $INSUNITS 1, $MEASUREMENT 0, \
              the bend notes' radii and the pocket layers' depths in inches too), \
            curves?: exact|arcs (default exact: an ellipse as ELLIPSE, splines, text outlines and other Béziers as SPLINE; arcs: tangent arcs and lines within 0.001 mm, for machines that read only those), \
             text?: cut|etch (default cut: letters that text cut through the sheet are cut contours on layer TEXT; etch: single contours on layer ETCH and the sheet keeps its material there; text machined to a depth is always on ETCH), \
             bend_notes?: bool (default false: a note beside each bend line on layer BEND_NOTES, `B1 UP 90° R1`, its angle the included angle \
              when the body's rule has angle_display: included), note_height?: mm (default 3), \
             hardware_notes?: bool (default false: the file is the sheet and its mounting holes, with no mention of the press-in hardware; true: a note beside each press-in hardware hole on layer HARDWARE, `M3 nut`, as high as note_height, with layers: roles), \
             bend_lines?: bool (default true; false leaves BEND_UP and BEND_DOWN out, for a cutter that would cut them), \
             markings?: bool (default true; false leaves the letter contours on TEXT/ETCH and the bend notes out, for a cutter that would etch them), \
             layers?: roles|single (default roles, the layers below; single: every entity on layer 0), \
             profile?: a DXF profile file's path, or the profile as an object (which layer, colour and linetype each role is written with, and the roles left out; docs/formats/dxf-profiles.md; default: the layers below; not with layers: single), \
             per_body?: bool (a file for every sheet body, `<path>-<body>.dxf`, or their DXF texts without a path → files: [{body, path | dxf, bends}]; not with `body`) \
             → DXF (AutoCAD 2000, in `units`): layers OUTLINE (the outer contour), CUT (what is cut out inside it), TEXT or ETCH (letters), BEND_UP and BEND_DOWN (dashed centre lines), BEND_NOTES, \
             POCKET_<BOTTOM|TOP|INTERNAL>_Z<from>_TO_<to>_MM (one per side and depth, named in `_IN` with their inches in an inches drawing), PERFORATION, and FORM_UP and FORM_DOWN (a bead's dashed \
             centreline and footprint, its note `BEAD UP D2 W10` on BEND_NOTES), and HARDWARE (only with hardware_notes: true and layers: roles); inner contours come before the outline",
        ),
    CommandSpec::new("sheet.export_bend_table", "Export Bend Table", crate::checked!("sheet.export_bend_table", export_bend_table)).icon("bendtable")
        .noundo()
        .contract(&BEND_TABLE_CONTRACT)
        .output(output_schema_for::<BendTableResult>)
        .params("body?, format?: csv|json (default csv), path? → bend table in mm and degrees, including rule and flat centre-line coordinates; angle_deg is the bend angle and included_angle_deg the angle left between the bend's sides (180° less it); a bend that cut-outs split has a row for each piece"),
];

fn points(p: &Value, k: &str, cmd: &str) -> Result<Vec<Vec3>> {
    sheet_points(p.get(k)).map_err(|why| bad(cmd, format!("`{k}` {why}")))
}

/// What [`points`] reads a list of sheet-edge picks as, without the design: 1…1000 points
/// `[x, y, z]`, `{x, y, z}` or `{point}`. The error follows the key's name.
pub(crate) fn sheet_points(v: Option<&Value>) -> std::result::Result<Vec<Vec3>, &'static str> {
    let a = v.and_then(Value::as_array).ok_or("must list points [x, y, z] on sheet edges")?;
    if a.is_empty() || a.len() > 1000 {
        return Err("must list 1…1000 points");
    }
    a.iter().map(|v| vec3(v).or_else(|| v.get("point").and_then(vec3)).ok_or("must contain [x, y, z] points")).collect()
}

/// The `edges` of an edge flange: points `[x, y, z]` on sheet edges, or `{point, angle?, height?}`
/// for an edge with its own angle and height (expressions, checked like the feature's).
/// Most bends `then` may add after an edge flange's own.
const MAX_THEN: usize = 16;

/// One further bend of an edge flange: its angle, its height and, if it has its own, which way
/// it turns (`flip`; the flange's own otherwise).
pub(crate) type ThenStep = (solidcraft_doc::Expr, solidcraft_doc::Expr, Option<bool>);

/// The further bends of an edge flange (`then`): each an angle and a height, made one after
/// the other, every one on the far edge of the flange before it.
fn then_steps(s: &Session, p: &Value, cmd: &str) -> Result<Vec<ThenStep>> {
    let steps = then_list(p.get("then")).map_err(|why| bad(cmd, why))?;
    for (i, (angle, height, _)) in steps.iter().enumerate() {
        check_expr(s, height, Kind::Length, cmd, &format!("then[{i}].height"))?;
        check_expr(s, angle, Kind::Angle, cmd, &format!("then[{i}].angle"))?;
    }
    Ok(steps)
}

/// What [`then_steps`] reads `then` as, without the design: up to [`MAX_THEN`] bends
/// `{angle?, height, flip?}` (the angle 90° when it is left out, null or not an expression).
/// Whether the expressions suit the design is checked by the handler.
pub(crate) fn then_list(v: Option<&Value>) -> std::result::Result<Vec<ThenStep>, String> {
    let Some(v) = v.filter(|v| !v.is_null()) else { return Ok(Vec::new()) };
    let list = "`then` must list further bends {angle?, height, flip?}: each on the far edge of the flange before it";
    let a = v.as_array().ok_or(list)?;
    if a.len() > MAX_THEN {
        return Err(format!("`then` may list at most {MAX_THEN} bends"));
    }
    let mut out = Vec::with_capacity(a.len());
    for (i, step) in a.iter().enumerate() {
        let o = step.as_object().ok_or_else(|| format!("then[{i}]: {list}"))?;
        if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "angle" | "height" | "flip")) {
            return Err(format!("then[{i}]: unknown key `{k}` (a bend takes angle, height and flip)"));
        }
        let flip = match o.get("flip").filter(|v| !v.is_null()) {
            Some(v) => Some(v.as_bool().ok_or_else(|| format!("then[{i}]: `flip` must be true or false"))?),
            None => None,
        };
        let height = expr(step, "height").ok_or_else(|| format!("then[{i}]: `height` is required"))?;
        let angle = expr(step, "angle").unwrap_or_else(|| "90 deg".into());
        out.push((angle, height, flip));
    }
    Ok(out)
}

/// How many panels each sheet made from surfaces has: what a feature added is past them.
fn surface_panel_counts(s: &Session) -> std::collections::BTreeMap<String, usize> {
    s.model.state().surface_sheets.iter().map(|sk| (sk.body.clone(), sk.sheet.panels.len())).collect()
}

/// Draw the profile sketch a flange from a profile starts with (#3516): the flange `plain` would
/// be, as a rectangle on its panel's face on the sheet's surface, its bottom line on the line the
/// bend's anchor marks (the edge, for a flange in the default position), as long as the bend and
/// as far out as the flange reaches: four lines joined at their corners and nothing else, no
/// constraints or dimensions, so it is free to be drawn over. Returns the sketch's feature id.
fn draw_profile_sketch(s: &mut Session, p: &Value, plain: FeatureKind, cmd: &str) -> Result<u64> {
    // The plain flange, in a scratch copy: where its panel lies.
    let mut probe = s.scratch();
    let before = surface_panel_counts(&probe);
    add_feature(&mut probe, &json!({}), plain)?;
    let st = probe.model.state();
    let frame = st
        .surface_sheets
        .iter()
        .find_map(|sk| {
            let from = before.get(&sk.body).copied().unwrap_or(sk.sheet.panels.len());
            (from..sk.sheet.panels.len()).find_map(|panel| sk.profile_frame(panel))
        })
        .ok_or_else(|| bad(cmd, "the flange's profile sketch could not be placed"))?;
    let (plane, len, high) = frame;
    let (o, x, y) = (plane.origin, plane.x, plane.y);
    let base = match str_(p, "name") {
        Some(n) => format!("{n} Profile"),
        None => "Flange Profile".to_string(),
    };
    // A second flange drawn the same way gets "Flange Profile 2", and so on: feature names are unique.
    let taken = |n: &str| s.doc.features.iter().any(|f| f.name == n);
    let name = if taken(&base) { (2..).map(|k| format!("{base} {k}")).find(|n| !taken(n)).unwrap_or(base) } else { base };
    let checkpoint = s.checkpoint();
    let drawn = (|| -> Result<u64> {
        let made = s.execute(
            "sketch.create",
            &json!({"plane": {"origin": [o.x, o.y, o.z], "x_dir": [x.x, x.y, x.z], "y_dir": [y.x, y.y, y.z]}, "name": name}),
        )?;
        let sk = made.get("sketch").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "the profile sketch was not made"))?;
        // Four lines sharing their corners; `connect: false` keeps the corner at the sketch's
        // origin from being made coincident with it.
        s.execute("sketch.line", &json!({"points": [[0, 0], [len, 0], [len, high], [0, high]], "closed": true, "connect": false}))?;
        s.execute("sketch.finish", &json!({}))?;
        Ok(sk)
    })();
    match drawn {
        Ok(sk) => {
            s.drop_checkpoint(checkpoint);
            Ok(sk)
        }
        Err(e) => {
            s.restore_checkpoint(checkpoint)?;
            Err(e)
        }
    }
}

/// Where to pick the far edges of the flanges the last feature made: a point on each, for the
/// flanges of the next bend of a chain. They are the far edges of the flange panels it added to
/// each sheet (#6748), past the panels `before` counts.
fn far_edge_picks(s: &Session, before: &std::collections::BTreeMap<String, usize>, cmd: &str) -> Result<Vec<FlangeEdge>> {
    let st = s.model.state();
    let mut picks: Vec<FlangeEdge> = Vec::new();
    for sk in &st.surface_sheets {
        let from = before.get(&sk.body).copied().unwrap_or(sk.sheet.panels.len());
        picks.extend((from..sk.sheet.panels.len()).filter_map(|p| sk.far_edge_point(p)).map(FlangeEdge::at));
    }
    if picks.is_empty() {
        return Err(bad(cmd, "the flange has no far edge to bend again"));
    }
    Ok(picks)
}

fn flange_edges(s: &Session, p: &Value, cmd: &str) -> Result<Vec<FlangeEdge>> {
    let a = flange_edge_list(p.get("edges")).map_err(|why| bad(cmd, why))?;
    let mut edges = Vec::with_capacity(a.len());
    for (i, v) in a.iter().enumerate() {
        let edge = flange_edge(i, v).map_err(|why| bad(cmd, why))?;
        for (k, e, kind) in [("angle", &edge.angle, Kind::Angle), ("height", &edge.height, Kind::Length)] {
            if let Some(e) = e {
                check_expr(s, e, kind, cmd, &format!("edges[{i}].{k}"))?;
            }
        }
        for (j, seg) in edge.segments.iter().enumerate() {
            for (k, e, kind) in [("angle", &seg.angle, Kind::Angle), ("height", &seg.height, Kind::Length)] {
                if let Some(e) = e {
                    check_expr(s, e, kind, cmd, &format!("edges[{i}].segments[{j}].{k}"))?;
                }
            }
            // A junction relief's width and depth are lengths of this segment's own.
            if let Some(relief) = &seg.relief {
                for (k, e) in [("width", &relief.width), ("depth", &relief.depth)] {
                    if let Some(e) = e {
                        check_expr(s, e, Kind::Length, cmd, &format!("edges[{i}].segments[{j}].relief.{k}"))?;
                    }
                }
            }
        }
        edges.push(edge);
    }
    Ok(edges)
}

/// The message for `edges` that are not a list of points or edges.
const FLANGE_EDGE_LIST: &str = "`edges` must list points [x, y, z] on sheet edges, or {point, angle?, height?}";

/// An edge flange's `edges` as a list of 1…1000 items, without the design.
pub(crate) fn flange_edge_list(v: Option<&Value>) -> std::result::Result<&Vec<Value>, &'static str> {
    let a = v.and_then(Value::as_array).ok_or(FLANGE_EDGE_LIST)?;
    if a.is_empty() || a.len() > 1000 {
        return Err("`edges` must list 1…1000 points");
    }
    Ok(a)
}

/// Most segments one picked edge may be split into (`sheet.flange`'s `segments`), in the style
/// of [`MAX_THEN`]; each bend costs two flat pieces, so this keeps the flat budget reachable.
pub(crate) const MAX_SEGMENTS: usize = 64;

/// Item `i` of an edge flange's `edges`, without the design: whether its expressions suit the
/// design is checked by the handler.
pub(crate) fn flange_edge(i: usize, v: &Value) -> std::result::Result<FlangeEdge, String> {
    const KEYS: [&str; 4] = ["point", "angle", "height", "segments"];
    // A bare point, as before: [x, y, z] or {x, y, z}.
    let Some(o) = v.as_object().filter(|o| KEYS.iter().any(|k| o.contains_key(*k))) else {
        return vec3(v).map(FlangeEdge::at).ok_or_else(|| format!("edges[{i}]: {FLANGE_EDGE_LIST}"));
    };
    if let Some(k) = o.keys().find(|k| !KEYS.contains(&k.as_str())) {
        return Err(format!("edges[{i}]: unknown key `{k}` (an edge takes point, angle, height and segments)"));
    }
    let point = o.get("point").and_then(vec3).ok_or_else(|| format!("edges[{i}]: `point` must be [x, y, z]"))?;
    let own = |k: &str| -> std::result::Result<Option<solidcraft_doc::Expr>, String> {
        if o.get(k).is_none_or(Value::is_null) {
            return Ok(None);
        }
        expr(v, k).map(Some).ok_or_else(|| format!("edges[{i}]: `{k}` {}", expr_problem(v.get(k))))
    };
    let segments = match o.get("segments").filter(|v| !v.is_null()) {
        Some(v) => flange_segments(i, v)?,
        None => Vec::new(),
    };
    Ok(FlangeEdge { point: Position(point), angle: own("angle")?, height: own("height")?, segments })
}

/// The `segments` of edge `i`: 1…[`MAX_SEGMENTS`] stretches of the edge that tile it, each
/// `{from, to, angle?, height?, flip?}`. `from` and `to` are fractions of the stretch the sheet
/// still has there, so they are read here; the angle and height expressions are checked by the
/// handler. Every refusal says which segment it is about, never clamps a value.
pub(crate) fn flange_segments(i: usize, v: &Value) -> std::result::Result<Vec<FlangeSegment>, String> {
    let list = format!("edges[{i}].segments must list segments {{from, to, angle?, height?, flip?, relief?}}");
    let a = v.as_array().ok_or_else(|| list.clone())?;
    if a.is_empty() || a.len() > MAX_SEGMENTS {
        return Err(format!("edges[{i}].segments must list 1…{MAX_SEGMENTS} segments"));
    }
    let mut out: Vec<FlangeSegment> = Vec::with_capacity(a.len());
    let mut last_to = 0.0;
    for (j, seg) in a.iter().enumerate() {
        let o = seg.as_object().ok_or_else(|| format!("edges[{i}].segments[{j}]: {list}"))?;
        if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "from" | "to" | "angle" | "height" | "flip" | "relief")) {
            return Err(format!("edges[{i}].segments[{j}]: unknown key `{k}` (a segment takes from, to, angle, height, flip and relief)"));
        }
        let fraction = |k: &str| -> std::result::Result<f64, String> {
            o.get(k)
                .and_then(Value::as_f64)
                .filter(|x| (0.0..=1.0).contains(x))
                .ok_or_else(|| format!("edges[{i}].segments[{j}].{k} must be a fraction from 0 to 1"))
        };
        let (from, to) = (fraction("from")?, fraction("to")?);
        if !(to > from) {
            return Err(format!("edges[{i}].segments[{j}].to must be more than its from"));
        }
        if j == 0 && from.abs() > sheet::SEGMENT_JOIN_EPS {
            return Err(format!("edges[{i}].segments[0].from must be 0: the segments cover the whole edge"));
        }
        if j > 0 && (from - last_to).abs() > sheet::SEGMENT_JOIN_EPS {
            return Err(format!(
                "edges[{i}].segments[{j}].from must equal the to of the segment before it (the segments must meet, with no gap or overlap)"
            ));
        }
        let flip = match o.get("flip").filter(|v| !v.is_null()) {
            Some(v) => Some(v.as_bool().ok_or_else(|| format!("edges[{i}].segments[{j}].flip must be true or false"))?),
            None => None,
        };
        let own = |k: &str| -> std::result::Result<Option<solidcraft_doc::Expr>, String> {
            if o.get(k).is_none_or(Value::is_null) {
                return Ok(None);
            }
            expr(seg, k).map(Some).ok_or_else(|| format!("edges[{i}].segments[{j}]: `{k}` {}", expr_problem(o.get(k))))
        };
        let angle = own("angle")?;
        let height = own("height")?;
        // The relief this segment asks for at the junction after it. Its shape is read here so an
        // unknown one is refused with the segment named; its width and depth are expressions, and
        // the handler checks what they are.
        let relief = match o.get("relief").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => {
                let r = v.as_object().ok_or_else(|| format!("edges[{i}].segments[{j}].relief must be {{shape, width?, depth?}}"))?;
                if let Some(k) = r.keys().find(|k| !matches!(k.as_str(), "shape" | "width" | "depth")) {
                    return Err(format!("edges[{i}].segments[{j}].relief: unknown key `{k}` (a relief takes shape, width and depth)"));
                }
                let shape = match r.get("shape") {
                    None | Some(Value::Null) => {
                        return Err(format!("edges[{i}].segments[{j}].relief needs a shape (straight, rectangular, obround, tear or notch)"));
                    }
                    Some(Value::String(shape)) => shape.clone(),
                    Some(_) => return Err(format!("edges[{i}].segments[{j}].relief.shape must be straight, rectangular, obround, tear or notch")),
                };
                // Refused here, where the segment is known, rather than at the build: neither name is
                // one a junction takes.
                if solidcraft_doc::sheet::JunctionShape::parse(&shape).is_none() {
                    if shape.trim().eq_ignore_ascii_case("round") {
                        return Err(format!(
                            "edges[{i}].segments[{j}].relief.shape: a round relief is a closed hole and does not part the junction; use obround with a depth of half its width"
                        ));
                    }
                    return Err(format!("edges[{i}].segments[{j}].relief.shape must be straight, rectangular, obround, tear or notch"));
                }
                let length = |k: &str| -> std::result::Result<Option<solidcraft_doc::Expr>, String> {
                    if r.get(k).is_none_or(Value::is_null) {
                        return Ok(None);
                    }
                    expr(v, k).map(Some).ok_or_else(|| format!("edges[{i}].segments[{j}].relief: `{k}` {}", expr_problem(r.get(k))))
                };
                let (width, depth) = (length("width")?, length("depth")?);
                Some(solidcraft_doc::FlangeRelief { shape, width, depth })
            }
        };
        last_to = to;
        out.push(FlangeSegment { from, to, angle, height, flip, relief });
    }
    if (last_to - 1.0).abs() > sheet::SEGMENT_JOIN_EPS {
        let n = out.len() - 1;
        return Err(format!("edges[{i}].segments[{n}].to must be 1: the segments cover the whole edge"));
    }
    Ok(out)
}

fn rule_param(s: &Session, p: &Value, cmd: &str) -> Result<Option<String>> {
    match str_(p, "rule") {
        Some(r) if s.doc.sheet.rules.iter().any(|x| x.name == r) || r == SheetRule::steel().name => Ok(Some(r.to_string())),
        Some(r) => Err(bad(cmd, format!("no sheet metal rule `{r}` (sheet.manage_rules makes one)"))),
        None => Ok(None),
    }
}

/// Sheet values a flange takes from its rule. Passing one to `sheet.flange` is refused rather
/// than ignored, so a script never gets a part of another thickness than it asked for.
const RULE_ONLY: &[&str] = &[
    "thickness",
    "k_factor",
    "bend_radius",
    "relief_width",
    "relief_depth",
    "corner_relief",
    "corner_relief_shape",
    "bend_relief_shape",
    "hem_gap",
    "unfold_method",
    "unfold_value",
];

/// The rule values an edge flange may set for itself: the corner relief, the bend relief's shape
/// and the K-factor its bends unfold by (#32315).
const EDGE_RELIEF: [&str; 4] = ["corner_relief", "corner_relief_shape", "bend_relief_shape", "k_factor"];

/// The edge flange's inputs that set where its ends stand on its edge.
const SET_BACKS: [&str; 4] = ["start_setback", "end_setback", "start_extension", "end_extension"];

/// Resolves an explicit `body` parameter for a sheet edge feature (`sheet.flange`, `sheet.hem`,
/// `sheet.path_flange`) to its definition body name and refuses bodies outside `s.active_component`
/// (#25467). Hidden or inactive sibling/parent components never take part.
fn sheet_body_in_active_component(s: &Session, p: &Value, cmd: &str) -> Result<Option<String>> {
    let Some(given) = str_(p, "body") else { return Ok(None) };
    let st = s.model.state();
    let name = if st.body(given).is_some() { given.to_string() } else { s.own_body_name(given).unwrap_or_else(|| given.to_string()) };
    if let Some(mb) = st.body(&name) {
        let owner = s.doc.model_body_component(mb);
        if !s.doc.component_within(owner, s.active_component) {
            let comp = s.doc.components.iter().find(|c| c.id == owner).map(|c| c.name.as_str()).unwrap_or(s.doc.name.as_str());
            return Err(bad(cmd, format!("`{name}` belongs to inactive component '{comp}': activate '{comp}' first")));
        }
    }
    Ok(Some(name))
}

/// A length or an angle under `key` that may be left out: `None` when absent, null or blank (a
/// dialog sends an empty field). A value given that is no number or expression (a number past
/// 1e9, `true`, a list) is refused naming it, never read as left out, which would build the rule's
/// value or the default angle instead.
fn optional_expr(p: &Value, key: &str, cmd: &str) -> Result<Option<solidcraft_doc::Expr>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(t)) if t.trim().is_empty() => Ok(None),
        given => expr(p, key).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` {}", expr_problem(given)))),
    }
}

fn flange(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sheet.flange";
    let nested = p.get("base").filter(|b| b.is_object());
    let ty = match str_(p, "type") {
        Some(t) => t.to_ascii_lowercase(),
        None if p.get("edges").is_some() => "edge".into(),
        None if p.get("curves").is_some() => "contour".into(),
        None => "base".into(),
    };
    let refused = |k: &&&str| !(ty == "edge" && EDGE_RELIEF.contains(*k));
    if let Some(key) = RULE_ONLY.iter().filter(refused).find(|k| p.get(**k).is_some() || nested.is_some_and(|b| b.get(**k).is_some())) {
        return Err(bad(
            cmd,
            format!(
                "`{key}` is not a sheet.flange parameter: the sheet metal rule sets it. Make a rule with \
                 sheet.manage_rules {{name, {key}, …}} and pass its name as `rule`"
            ),
        ));
    }
    if ty != "edge" && p.get("then").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "`then` (further bends) is only for edge flanges"));
    }
    if ty != "edge" && p.get("offset").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "`offset` is only for edge flanges (it moves an edge flange's bend out past its position)"));
    }
    if ty != "edge"
        && let Some(key) = SET_BACKS.iter().find(|k| p.get(**k).is_some_and(|v| !v.is_null()))
    {
        return Err(bad(cmd, format!("`{key}` is only for edge flanges (it sets where an edge flange's ends stand on its edge)")));
    }
    if ty != "edge" && p.get("segments").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "segments is only for edge flanges (a base or contour flange has no edge to divide)"));
    }
    // A top-level `segments` is a whole-edge bend's key, not a flange's: it belongs in an `edges`
    // item, and saying so is better than a flange that quietly ignores it.
    if ty == "edge" && p.get("segments").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "`segments` belongs inside an `edges` item: edges [{point, segments}]"));
    }
    if ty != "edge" && p.get("corners").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "`corners` is only for edge flanges"));
    }
    if ty != "edge" && p.get("bend_allowance").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "`bend_allowance` is only for edge flanges (a base or contour flange's bends unfold by its rule)"));
    }
    match flange_type(&ty).map_err(|why| bad(cmd, why))? {
        FlangeType::Base => {
            let sketch = feature_sketch(s, p, cmd)?;
            let rule = rule_param(s, p, cmd)?;
            let profiles =
                if p.get("profiles").is_none() { default_extrude_profiles(s, sketch) } else { super::feature_sketch_profiles(s, p, sketch, cmd)? };
            add_feature(s, p, FeatureKind::SheetBase { sketch: SketchId(sketch), profiles, rule, flip: bool_(p, "flip").unwrap_or(false) })
        }
        FlangeType::Contour => {
            let sketch = sketch_id(s, p.get("sketch"), cmd, "sketch")?;
            let curves = string_list(cmd, p, "curves")?;
            if curves.is_empty() || curves.len() > 1000 {
                return Err(bad(cmd, "`curves` must list the open chain's lines and arcs"));
            }
            let distance = req_expr(cmd, p, "distance")?;
            check_expr(s, &distance, Kind::Length, cmd, "distance")?;
            let radius = optional_expr(p, "radius", cmd)?;
            if let Some(r) = &radius {
                check_expr(s, r, Kind::Length, cmd, "radius")?;
            }
            let raw_orientation = str_(p, "orientation");
            if p.get("orientation").is_some() && raw_orientation.is_none() {
                return Err(bad(cmd, "`orientation` must be center, side1 or side2"));
            }
            let orientation = match raw_orientation {
                Some(orientation @ ("center" | "side1" | "side2")) => Some(orientation.to_string()),
                Some(other) => return Err(bad(cmd, format!("`orientation` must be center, side1 or side2, not `{other}`"))),
                None => None,
            };
            let symmetric = match p.get("symmetric") {
                None => false,
                Some(Value::Bool(value)) => *value,
                Some(_) => return Err(bad(cmd, "`symmetric` must be a boolean")),
            };
            let rule = rule_param(s, p, cmd)?;
            add_feature(
                s,
                p,
                FeatureKind::SheetContour {
                    sketch: SketchId(sketch),
                    curves,
                    distance,
                    radius,
                    rule,
                    orientation,
                    symmetric,
                    flip: bool_(p, "flip").unwrap_or(false),
                    reverse: bool_(p, "reverse").unwrap_or(false),
                },
            )
        }
        FlangeType::Edge => {
            let edges = flange_edges(s, p, cmd)?;
            let corners = flange_corners(s, p, cmd)?;
            let then = then_steps(s, p, cmd)?;
            if !then.is_empty() && edges.iter().any(|e| !e.segments.is_empty()) {
                return Err(bad(cmd, "not supported yet: then on a segmented edge (bend each segment's far edge in its own feature)"));
            }
            let height = req_expr(cmd, p, "height")?;
            check_expr(s, &height, Kind::Length, cmd, "height")?;
            let angle = optional_expr(p, "angle", cmd)?.unwrap_or_else(|| "90 deg".into());
            check_expr(s, &angle, Kind::Angle, cmd, "angle")?;
            let radius = optional_expr(p, "radius", cmd)?;
            if let Some(r) = &radius {
                check_expr(s, r, Kind::Length, cmd, "radius")?;
            }
            let position = flange_position(str_(p, "position").unwrap_or("inside"))
                .ok_or_else(|| bad(cmd, "`position` must be inside, outside, middle, material_outside or tangent"))?;
            // Where the heights are measured from; the outer sharp (the default) is saved as nothing.
            let height_from = match p.get("height_from").filter(|v| !v.is_null()) {
                Some(v) => v.as_str().and_then(sheet::HeightFrom::parse).ok_or_else(|| bad(cmd, "`height_from` must be outer, inner or tangent"))?,
                None => sheet::HeightFrom::Outer,
            };
            let height_from = (height_from != sheet::HeightFrom::Outer).then(|| height_from.name().to_string());
            if s.model.state().surface_sheets.is_empty() {
                return Err(no_sheet_body(cmd));
            }
            let body = sheet_body_in_active_component(s, p, cmd)?;
            // An edge flange is bent from the sheet it stands on, with that sheet's rule: another
            // rule given for it was read by nobody, and the bend unfolded with another K-factor
            // than asked (#32315). The sheet's own rule says nothing new and builds as none does.
            if let Some(given) = p.get("rule").filter(|v| !v.is_null()) {
                let stands_on = s.doc.flange_sheet_rule(&s.model.state(), body.as_deref(), &edges, s.active_component);
                if let Some(rule) = stands_on.filter(|rule| given.as_str() != Some(rule.as_str())) {
                    return Err(bad(
                        cmd,
                        format!(
                            "`rule` is only for base and contour flanges: an edge flange takes the rule of the sheet it stands on, and a sheet metal body has one rule: \
                             the sheet it stands on uses `{rule}` (give `k_factor` or `bend_allowance` for a K-factor of this bend's own)"
                        ),
                    ));
                }
            }
            // The corner relief these flanges make, in place of the rule's; null is not given.
            let corner_relief_shape = match p.get("corner_relief_shape").filter(|v| !v.is_null()) {
                Some(v) => Some(
                    v.as_str()
                        .and_then(solidcraft_doc::sheet::ReliefShape::parse)
                        .map(|shape| shape.name().to_string())
                        .ok_or_else(|| bad(cmd, "`corner_relief_shape` must be notch, round, rectangular or tear"))?,
                ),
                None => None,
            };
            // The bend relief beside these flanges' bend ends, in place of the rule's.
            let bend_relief_shape = match p.get("bend_relief_shape").filter(|v| !v.is_null()) {
                Some(v) => Some(
                    v.as_str()
                        .and_then(solidcraft_doc::sheet::BendReliefShape::parse)
                        .map(|shape| shape.name().to_string())
                        .ok_or_else(|| bad(cmd, "`bend_relief_shape` must be rectangular, obround or tear"))?,
                ),
                None => None,
            };
            let corner_relief = optional_expr(p, "corner_relief", cmd)?;
            if let Some(c) = &corner_relief {
                check_expr(s, c, Kind::Length, cmd, "corner_relief")?;
            }
            // How far the bends move out past their position; none is saved as nothing.
            let offset = optional_expr(p, "offset", cmd)?;
            if let Some(o) = &offset {
                check_expr(s, o, Kind::Length, cmd, "offset")?;
            }
            let [start_setback, end_setback, start_extension, end_extension] = SET_BACKS.map(|key| optional_expr(p, key, cmd));
            let (start_setback, end_setback, start_extension, end_extension) = (start_setback?, end_setback?, start_extension?, end_extension?);
            for (key, value) in SET_BACKS.iter().zip([&start_setback, &end_setback, &start_extension, &end_extension]) {
                if let Some(v) = value {
                    check_expr(s, v, Kind::Length, cmd, key)?;
                }
            }
            // The K-factor these flanges' bends unfold by in place of the rule's, given or as a
            // bend allowance (#32315). Its range is the evaluation's to check: it is an expression.
            let k_factor = optional_expr(p, "k_factor", cmd)?;
            if let Some(k) = &k_factor {
                check_expr(s, k, Kind::Unitless, cmd, "k_factor")?;
            }
            let bend_allowance = optional_expr(p, "bend_allowance", cmd)?;
            if let Some(a) = &bend_allowance {
                check_expr(s, a, Kind::Length, cmd, "bend_allowance")?;
            }
            if k_factor.is_some() && bend_allowance.is_some() {
                return Err(bad(cmd, "give `k_factor` or `bend_allowance`, not both: the allowance sets the bend's K-factor"));
            }
            let flip = bool_(p, "flip").unwrap_or(false);
            // The flange's profile sketch (#3516): one given by name, or a new one drawn for it.
            let mut profile = match p.get("profile").filter(|v| !v.is_null()) {
                Some(v) => Some(SketchId(sketch_id(s, Some(v), cmd, "profile")?)),
                None => None,
            };
            let make_profile = bool_(p, "profile_sketch").unwrap_or(false);
            if profile.is_some() || make_profile {
                if profile.is_some() && make_profile {
                    return Err(bad(cmd, "give `profile` (a sketch to use) or `profile_sketch: true` (draw one), not both"));
                }
                if edges.len() != 1 || edges.iter().any(|e| !e.segments.is_empty() || e.height.is_some() || e.angle.is_some()) {
                    return Err(bad(cmd, "a flange from a profile sketch takes one edge, as a plain point, without segments"));
                }
                if !then.is_empty() {
                    return Err(bad(cmd, "not supported yet: then on a flange from a profile sketch (bend its far edge in its own feature)"));
                }
                if height_from.is_some() {
                    return Err(bad(cmd, "a flange from a profile sketch is as high as its profile: leave out height_from"));
                }
                if !corners.is_empty()
                    || offset.is_some()
                    || [&start_setback, &end_setback, &start_extension, &end_extension].iter().any(|e| e.is_some())
                {
                    return Err(bad(cmd, "not supported yet: corners, offset, setbacks or extensions on a flange from a profile sketch"));
                }
            }
            let kind = |profile: Option<SketchId>| FeatureKind::SheetFlange {
                edges: edges.clone(),
                height: height.clone(),
                angle: angle.clone(),
                radius: radius.clone(),
                position: position.clone(),
                flip,
                body: body.clone().map(BodyName),
                corner_relief_shape: corner_relief_shape.clone(),
                corner_relief: corner_relief.clone(),
                height_from: height_from.clone(),
                bend_relief_shape: bend_relief_shape.clone(),
                profile,
                corners: corners.clone(),
                offset: offset.clone(),
                start_setback: start_setback.clone(),
                end_setback: end_setback.clone(),
                start_extension: start_extension.clone(),
                end_extension: end_extension.clone(),
                k_factor: k_factor.clone(),
                bend_allowance: bend_allowance.clone(),
            };
            let mut before = surface_panel_counts(s);
            // Drawing the profile, the sketch and the flange are one step to undo.
            let undo_from = s.undo.len();
            let checkpoint = make_profile.then(|| s.checkpoint());
            if let Some(c) = checkpoint {
                // The sketch is drawn whole or not at all (see `draw_profile_sketch`).
                match draw_profile_sketch(s, p, kind(None), cmd) {
                    Ok(sketch) => profile = Some(SketchId(sketch)),
                    Err(e) => {
                        s.drop_checkpoint(c);
                        return Err(e);
                    }
                }
            }
            let mut reply = match (add_feature(s, p, kind(profile)), checkpoint) {
                (Ok(made), checkpoint) => {
                    if let Some(c) = checkpoint {
                        s.drop_checkpoint(c);
                    }
                    made
                }
                // The sketch drawn for it goes with the flange that could not be made.
                (Err(e), Some(c)) => {
                    s.restore_checkpoint(c)?;
                    return Err(e);
                }
                (Err(e), None) => return Err(e),
            };
            if make_profile && s.undo.len() > undo_from + 1 {
                s.undo.truncate(undo_from + 1);
                if let Some(first) = s.undo.last_mut() {
                    first.label = "Flange".into();
                }
            }
            // The first bend owns the supplied name. Keep its identity and report the completed chain's result.
            let named_feature =
                str_(p, "name").filter(|name| !name.trim().is_empty() && !then.is_empty()).map(|_| (reply["feature"].clone(), reply["name"].clone()));
            // Each further bend stands on the far edge of the flange before it.
            for (angle, height, own_flip) in then {
                let edges = far_edge_picks(s, &before, cmd)?;
                before = surface_panel_counts(s);
                reply = add_feature(
                    s,
                    &json!({}),
                    FeatureKind::SheetFlange {
                        edges,
                        height,
                        angle,
                        radius: radius.clone(),
                        position: position.clone(),
                        flip: own_flip.unwrap_or(flip),
                        body: body.clone().map(BodyName),
                        corner_relief_shape: None,
                        corner_relief: None,
                        height_from: height_from.clone(),
                        profile: None,
                        bend_relief_shape: bend_relief_shape.clone(),
                        corners: Vec::new(),
                        offset: offset.clone(),
                        start_setback: None,
                        end_setback: None,
                        start_extension: None,
                        end_extension: None,
                        k_factor: k_factor.clone(),
                        bend_allowance: bend_allowance.clone(),
                    },
                )?;
            }
            if let Some((feature, name)) = named_feature {
                reply["feature"] = feature;
                reply["name"] = name;
            }
            Ok(reply)
        }
    }
}

pub(super) fn flange_corners(s: &Session, p: &Value, cmd: &str) -> Result<Vec<solidcraft_doc::CornerJoinParams>> {
    let Some(value) = p.get("corners").filter(|value| !value.is_null()) else {
        return Ok(Vec::new());
    };
    let items =
        value.as_array().filter(|items| items.len() <= 2000).ok_or_else(|| bad(cmd, "corners: expected an array of at most 2000 corner choices"))?;
    items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            serde_json::from_value::<crate::schema::sheet::FlangeCornerParams>(item.clone())
                .map_err(|error| bad(cmd, format!("corner {}: {error}", index + 1)))?;
            read_corner_join(s, item, cmd)
        })
        .collect()
}

fn corner_join(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sheet.corner_join";
    let corner = read_corner_join(s, p, cmd)?;
    add_feature(s, p, FeatureKind::SheetCornerJoin { body: str_(p, "body").map(|name| BodyName(name.to_string())), corner })
}

fn read_corner_join(s: &Session, p: &Value, cmd: &str) -> Result<solidcraft_doc::CornerJoinParams> {
    let source = |key| {
        let text = str_(p, key).ok_or_else(|| bad(cmd, format!("{key}: a central sheet edge name is required")))?;
        SheetEdgeName::parse(text).map_err(|error| bad(cmd, format!("{key}: {error}")))
    };
    let covering = source("covering")?;
    let covered = source("covered")?;
    let kind = match p.get("kind").filter(|value| !value.is_null()) {
        Some(value) => serde_json::from_value::<CornerJoinKind>(value.clone()).map_err(|error| bad(cmd, format!("kind: {error}")))?,
        None => CornerJoinKind::default(),
    };
    let overlap = if kind == CornerJoinKind::PartialOverlap {
        let length = req_expr(cmd, p, "overlap")?;
        check_expr(s, &length, Kind::Length, cmd, "overlap")?;
        Some(length)
    } else {
        None
    };
    let gap = if p.get("gap").is_some_and(|value| !value.is_null()) {
        let length = req_expr(cmd, p, "gap")?;
        check_expr(s, &length, Kind::Length, cmd, "gap")?;
        Some(length)
    } else {
        None
    };
    Ok(solidcraft_doc::CornerJoinParams { covering, covered, kind, overlap, gap })
}

/// The three kinds of flange.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FlangeType {
    Base,
    Edge,
    Contour,
}

/// A flange's `type`, in any case.
pub(crate) fn flange_type(t: &str) -> std::result::Result<FlangeType, String> {
    match t.to_ascii_lowercase().as_str() {
        "base" => Ok(FlangeType::Base),
        "edge" => Ok(FlangeType::Edge),
        "contour" => Ok(FlangeType::Contour),
        other => Err(format!("unknown flange type `{other}` (base, edge or contour)")),
    }
}

/// An edge flange's `position` (in any case), lower-cased; the bend starting at the edge is
/// `outside`, whichever name asked for it (`bend_outside` is the same).
pub(crate) fn flange_position(t: &str) -> Option<String> {
    match t.to_ascii_lowercase().as_str() {
        "bend_outside" => Some("outside".into()),
        t @ ("inside" | "outside" | "middle" | "material_outside" | "tangent") => Some(t.into()),
        _ => None,
    }
}

/// A fold's `position` (in any case), lower-cased.
pub(crate) fn fold_position(t: &str) -> Option<String> {
    Some(t.to_ascii_lowercase()).filter(|t| matches!(t.as_str(), "centerline" | "start" | "end" | "mould" | "mold"))
}

/// A jog's `measure` (in any case), lower-cased: outside, inside or faces.
pub(crate) fn jog_measure(t: &str) -> Option<String> {
    Some(t.to_ascii_lowercase()).filter(|t| matches!(t.as_str(), "outside" | "inside" | "faces"))
}

/// A jog's `position` (in any case), lower-cased: start, middle or end.
pub(crate) fn jog_position(t: &str) -> Option<String> {
    Some(t.to_ascii_lowercase()).filter(|t| matches!(t.as_str(), "start" | "middle" | "end"))
}

/// A fold's `stays` (in any case), lower-cased: left or right.
pub(crate) fn fold_stays(t: &str) -> Option<String> {
    Some(t.to_ascii_lowercase()).filter(|t| matches!(t.as_str(), "left" | "right"))
}

/// A fold's `points`: the fold line's two ends. The error follows the key's name.
pub(crate) fn fold_points(v: &Value) -> std::result::Result<(Vec3, Vec3), &'static str> {
    let pts = v.as_array().filter(|a| a.len() == 2).ok_or("must be two points [x, y, z]")?;
    let a = pts.first().and_then(vec3).ok_or("must be two finite points [x, y, z]")?;
    let b = pts.get(1).and_then(vec3).ok_or("must be two finite points [x, y, z]")?;
    Ok((a, b))
}

/// A perforation's `pattern`.
pub(crate) fn perforation_pattern(t: &str) -> std::result::Result<&str, &'static str> {
    match t {
        "staggered" | "square" => Ok(t),
        _ => Err("`pattern` is \"staggered\" (60°, default) or \"square\""),
    }
}

/// A perforation's `cut`.
pub(crate) fn perforation_cut(t: &str) -> std::result::Result<&str, &'static str> {
    match t {
        "annotate" | "model" => Ok(t),
        _ => Err("`cut` is \"annotate\" (default: the flat pattern, its DXF and the measured mass) or \"model\" (cut into the solid too)"),
    }
}

fn perforate(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sheet.perforate";
    let diameter = req_expr(cmd, p, "diameter")?;
    check_expr(s, &diameter, Kind::Length, cmd, "diameter")?;
    let pitch = req_expr(cmd, p, "pitch")?;
    check_expr(s, &pitch, Kind::Length, cmd, "pitch")?;
    let margin = optional_expr(p, "margin", cmd)?;
    if let Some(m) = &margin {
        check_expr(s, m, Kind::Length, cmd, "margin")?;
    }
    let pattern = str_(p, "pattern").map(|t| perforation_pattern(t).map(str::to_string).map_err(|why| bad(cmd, why))).transpose()?;
    let cut = str_(p, "cut").map(|t| perforation_cut(t).map(str::to_string).map_err(|why| bad(cmd, why))).transpose()?;
    // The outline: only a sketch named here, never the active one.
    let sketch = match p.get("sketch") {
        Some(_) => Some(SketchId(feature_sketch(s, p, cmd)?)),
        None if p.get("profiles").is_some() => return Err(bad(cmd, "`profiles` picks the outline's profiles: it needs `sketch`")),
        None => None,
    };
    let profiles = match sketch {
        Some(SketchId(id)) if p.get("profiles").is_some() => Some(super::feature_sketch_profiles(s, p, id, cmd)?),
        _ => None,
    };
    add_feature(
        s,
        p,
        FeatureKind::SheetPerforate { diameter, pitch, margin, pattern, body: str_(p, "body").map(BodyName::from), sketch, profiles, cut },
    )
}

/// The sizes a kind has, for a refusal.
fn hardware_sizes_text(kind: HardwareKind) -> String {
    hardware_sizes_of(kind).iter().map(|s| s.thread).collect::<Vec<_>>().join(", ")
}

/// The longest stud or standoff the command takes (mm): past it a length is a typo.
const LONGEST_HARDWARE: f64 = 1000.0;

/// What `solid.hole` takes to shape a hole other than a plain through hole: a depth or an end, a
/// head, a tip, a thread, a clearance fit, reference edges. `sheet.hardware` takes none of them.
const HOLE_SHAPE_KEYS: &[&str] = &[
    "depth",
    "measure_from",
    "type",
    "to",
    "all",
    "cb_diameter",
    "cb_depth",
    "cs_diameter",
    "cs_angle",
    "head_clearance",
    "far",
    "tip_angle",
    "bridge",
    "thread_depth",
    "thread_class",
    "series",
    "hand",
    "modeled",
    "ease_out",
    "references",
    "clearance",
];

fn hardware(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sheet.hardware";
    let kind = str_(p, "kind").and_then(HardwareKind::from_name).ok_or_else(|| bad(cmd, "`kind` is nut, flush_nut, stud or standoff"))?;
    let thread = str_(p, "thread").map(str::trim).filter(|t| !t.is_empty()).ok_or_else(|| bad(cmd, "`thread` names the size, such as \"M3\""))?;
    let size = hardware_size(kind, thread).ok_or_else(|| {
        bad(cmd, format!("the table has no {} in `{thread}`: its sizes are {} (docs/hardware-catalogue.md)", kind.label(), hardware_sizes_text(kind)))
    })?;
    // A stud's or a standoff's length is saved with the hardware; a nut has none.
    let length = match (kind.has_length(), optional_expr(p, "length", cmd)?) {
        (true, None) => return Err(bad(cmd, format!("a {} needs its `length`", kind.label()))),
        (false, Some(_)) => return Err(bad(cmd, format!("a {} has no `length`", kind.label()))),
        (false, None) => None,
        (true, Some(e)) => {
            // A bare number is in the design's unit, as `add_feature` will write it: check what it stores.
            let e: solidcraft_doc::Expr = s.doc.with_design_unit(e.as_str(), Kind::Length).into();
            check_expr(s, &e, Kind::Length, cmd, "length")?;
            let mm = built_length(s, &e).map_err(|err| bad(cmd, format!("length: {err}")))?;
            if !(mm.is_finite() && mm > 0.0 && mm <= LONGEST_HARDWARE) {
                return Err(bad(cmd, format!("`length` must be more than 0 and at most {LONGEST_HARDWARE} mm, not {mm}")));
            }
            Some(e)
        }
    };
    // The mounting hole: the table's size, or another within the makers' tolerance over it.
    let diameter = match optional_expr(p, "diameter", cmd)? {
        None => format!("{} mm", size.hole),
        Some(e) => {
            let e: solidcraft_doc::Expr = s.doc.with_design_unit(e.as_str(), Kind::Length).into();
            check_expr(s, &e, Kind::Length, cmd, "diameter")?;
            let mm = built_length(s, &e).map_err(|err| bad(cmd, format!("diameter: {err}")))?;
            let (low, high) = (size.hole, size.hole + HOLE_TOLERANCE);
            if !(mm.is_finite() && mm >= low - 1e-9 && mm <= high + 1e-9) {
                return Err(bad(cmd, format!("an {} {} takes a hole of {low} to {high} mm, not {mm}", thread, kind.label())));
            }
            e.as_str().to_string()
        }
    };
    let Some(mut q) = p.as_object().cloned() else { return Err(bad(cmd, "the parameters must be an object")) };
    // Press-in hardware is a plain through hole: what shapes any other hole is not its to take.
    if let Some(key) = HOLE_SHAPE_KEYS.iter().find(|k| q.contains_key(**k)) {
        return Err(bad(cmd, format!("press-in hardware cuts a plain through hole: remove `{key}`")));
    }
    for key in ["kind", "thread", "length"] {
        q.remove(key);
    }
    q.insert("diameter".into(), json!(diameter));
    let hardware = solidcraft_doc::Hardware { kind, thread: size.thread.to_string(), length: length.clone(), part: size.part() };
    let mut reply = super::features::hole_with(s, &Value::Object(q), cmd, Some(hardware))?;
    // The hole must lie in a sheet metal part, in a sheet thick enough for the hardware. A
    // refusal here undoes the feature; a design that is rebuilt thinner later only warns.
    let changed: Vec<&str> =
        reply.get("changed_bodies").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    let state = s.model.state();
    let cut: Vec<_> = state.surface_sheets.iter().filter(|sk| changed.contains(&sk.body.as_str())).collect();
    if cut.is_empty() {
        return Err(bad(cmd, "the hole is not in a sheet metal part: place it on a face of a sheet (`sheet.flange`, `sheet.convert`)"));
    }
    // Nor in anything else: a block the hole also cuts (named in `targets`) is no sheet.
    if changed.iter().any(|b| !state.surface_sheets.iter().any(|sk| sk.body == *b)) {
        return Err(bad(cmd, "a press-in hole cuts only sheet metal bodies: remove the other targets"));
    }
    if let Some(sk) = cut.iter().find(|sk| sk.thickness + 1e-9 < size.min_sheet) {
        return Err(bad(
            cmd,
            format!(
                "{} is {} mm thick: an {} {} is made for a sheet of at least {} mm (docs/hardware-catalogue.md); use a thicker sheet or another size",
                sk.body,
                sk.thickness,
                thread,
                kind.label(),
                size.min_sheet
            ),
        ));
    }
    let info = HardwareInfo {
        kind: kind_param(kind),
        thread: size.thread.to_string(),
        length: length.and_then(|e| built_length(s, &e).ok()),
        part: size.part(),
        hole_diameter: size.hole,
        min_sheet_thickness: size.min_sheet,
        min_edge_distance: size.edge,
    };
    if let Some(o) = reply.as_object_mut() {
        o.insert("hardware".into(), serde_json::to_value(info).map_err(|e| bad(cmd, e.to_string()))?);
    }
    Ok(reply)
}

fn kind_param(k: HardwareKind) -> HardwareKindParam {
    match k {
        HardwareKind::Nut => HardwareKindParam::Nut,
        HardwareKind::FlushNut => HardwareKindParam::FlushNut,
        HardwareKind::Stud => HardwareKindParam::Stud,
        HardwareKind::Standoff => HardwareKindParam::Standoff,
    }
}

fn hem(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sheet.hem";
    let edges = points(p, "edges", cmd)?;
    let length = req_expr(cmd, p, "length")?;
    check_expr(s, &length, Kind::Length, cmd, "length")?;
    let gap = optional_expr(p, "gap", cmd)?;
    if let Some(g) = &gap {
        check_expr(s, g, Kind::Length, cmd, "gap")?;
    }
    let body = sheet_body_in_active_component(s, p, cmd)?;
    add_feature(
        s,
        p,
        FeatureKind::SheetHem {
            edges: edges.into_iter().map(Position).collect(),
            length,
            gap,
            flip: bool_(p, "flip").unwrap_or(false),
            body: body.map(BodyName),
        },
    )
}

/// The line of a fold or jog: a sketch line (`sketch` + `curve`) or two `points`.
fn bend_line(s: &Session, p: &Value, cmd: &str) -> Result<(Option<SketchId>, Option<String>, Vec3, Vec3)> {
    let (sketch, curve, a, b) = match p.get("points") {
        Some(v) => {
            let (a, b) = fold_points(v).map_err(|why| bad(cmd, format!("`points` {why}")))?;
            (None, None, a, b)
        }
        None => {
            let sk = sketch_id(s, p.get("sketch"), cmd, "sketch")?;
            let c = str_(p, "curve").ok_or_else(|| bad(cmd, "give `sketch` + `curve` (a sketch line) or `points`"))?.to_string();
            let st = s.model.state();
            let ss = st.sketch(sk).ok_or_else(|| bad(cmd, "no such sketch"))?;
            let ci = ss.sketch.curve_index(&c).ok_or_else(|| bad(cmd, format!("no curve `{c}` in the sketch")))?;
            let (a, b) = match ss.sketch.segs(ci).as_slice() {
                [cad_values::Seg2::Line { a, b }] => (ss.plane.to_world(*a), ss.plane.to_world(*b)),
                _ => return Err(bad(cmd, "the fold line must be a sketch line")),
            };
            (Some(sk), Some(c), a, b)
        }
    };
    if a.dist(b) < 1e-9 {
        return Err(bad(cmd, "the fold line has no length"));
    }
    Ok((sketch.map(SketchId), curve, a, b))
}

fn fold(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sheet.fold";
    let (sketch, curve, a, b) = bend_line(s, p, cmd)?;
    let angle = optional_expr(p, "angle", cmd)?.unwrap_or_else(|| "90 deg".into());
    check_expr(s, &angle, Kind::Angle, cmd, "angle")?;
    let radius = optional_expr(p, "radius", cmd)?;
    if let Some(r) = &radius {
        check_expr(s, r, Kind::Length, cmd, "radius")?;
    }
    let position =
        fold_position(str_(p, "position").unwrap_or("centerline")).ok_or_else(|| bad(cmd, "`position` must be centerline, start, end or mould"))?;
    let stays = stays_param(p, cmd)?;
    // A side given says which side stays: `fixed` is then ignored, neither read nor kept, so it
    // is not checked against the sheet below.
    let fixed = match p.get("fixed") {
        Some(v) if stays.is_none() => Some(vec3(v).ok_or_else(|| bad(cmd, "`fixed` must be a point [x, y, z]"))?),
        _ => None,
    };
    let body = str_(p, "body").map(str::to_string);
    let mut kind = FeatureKind::SheetFold {
        sketch,
        curve,
        a: Position(a),
        b: Position(b),
        angle,
        radius,
        position,
        flip: bool_(p, "flip").unwrap_or(false),
        fixed: fixed.map(Position),
        stays,
        side_as_before: false,
        body: body.map(BodyName),
    };
    settle_side(s, &mut kind, cmd)?;
    add_feature(s, p, kind)
}

/// A fold's or a jog's `stays`: left or right of its line as drawn.
fn stays_param(p: &Value, cmd: &str) -> Result<Option<solidcraft_doc::FoldSide>> {
    Ok(match str_(p, "stays") {
        Some(t) => match fold_stays(t).as_deref() {
            Some("left") => Some(solidcraft_doc::FoldSide::Left),
            Some(_) => Some(solidcraft_doc::FoldSide::Right),
            None => return Err(bad(cmd, "`stays` must be left or right")),
        },
        None => None,
    })
}

/// Which side of a new fold or jog stays is decided once, here, on the sheet as it is now: by
/// `fixed`, else as the sheet joins on either side. The feature keeps that side and not the
/// point, so no later edit decides it again. One this cannot decide keeps its point and is left
/// to decide, or fail, as it is evaluated. It is decided on the feature as it will be evaluated:
/// in the active component's frame, bare lengths in the design's unit.
fn settle_side(s: &Session, kind: &mut FeatureKind, cmd: &str) -> Result<()> {
    let fixed = match kind {
        FeatureKind::SheetFold { stays: None, fixed, .. } | FeatureKind::SheetJog { stays: None, fixed, .. } => *fixed,
        _ => return Ok(()),
    };
    let mut authored = kind.clone();
    super::component::to_active_frame(s, &mut authored);
    if s.doc.units.trim() != "mm" {
        let doc = s.doc.clone();
        for (_, e, k) in authored.inputs_mut() {
            *e = doc.with_design_unit(e, k).into();
        }
    }
    let st = s.model.state();
    // A fixed point that touches no material of the sheet picks no side: refused, here and only
    // here, against the sheet the feature is made on (#263).
    if let Some(f) = fixed
        && s.doc.fold_fixed_off_sheet(&st, &authored, s.active_component)
    {
        return Err(bad(
            cmd,
            format!(
                "the fixed point ({:.3}, {:.3}, {:.3}) is not on the sheet: pick a point on the face of the side that stays",
                f.0.x, f.0.y, f.0.z
            ),
        ));
    }
    if let Ok(Some(side)) = s.doc.fold_side_at(&st, &authored, s.active_component)
        && let FeatureKind::SheetFold { stays, fixed, .. } | FeatureKind::SheetJog { stays, fixed, .. } = kind
    {
        *stays = Some(side);
        *fixed = None;
    }
    Ok(())
}

/// `sheet.bead`: formed beads along straight sketch lines on a planar panel of a sheet.
fn bead(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sheet.bead";
    let sketch = feature_sketch(s, p, cmd)?;
    let curves = string_list(cmd, p, "curves")?;
    if curves.is_empty() || curves.len() > solidcraft_doc::MAX_BEADS {
        return Err(bad(cmd, format!("`curves` must list the beads' centrelines (1…{})", solidcraft_doc::MAX_BEADS)));
    }
    let shape = str_(p, "shape").map(str::to_string);
    if !matches!(shape.as_deref(), None | Some("trapezoid")) {
        return Err(bad(cmd, "`shape` is \"trapezoid\" (the only cross-section so far)"));
    }
    let depth = req_expr(cmd, p, "depth")?;
    check_expr(s, &depth, Kind::Length, cmd, "depth")?;
    let width = req_expr(cmd, p, "width")?;
    check_expr(s, &width, Kind::Length, cmd, "width")?;
    let angle = optional_expr(p, "angle", cmd)?;
    if let Some(e) = &angle {
        check_expr(s, e, Kind::Angle, cmd, "angle")?;
    }
    let mut lengths = Vec::new();
    for key in ["crown_width", "base_radius", "crown_radius", "end_length", "margin"] {
        let e = optional_expr(p, key, cmd)?;
        if let Some(x) = &e {
            check_expr(s, x, Kind::Length, cmd, key)?;
        }
        lengths.push(e);
    }
    if angle.is_some() && lengths.first().is_some_and(Option::is_some) {
        return Err(bad(cmd, "give the flanks' `angle` or the `crown_width`, not both"));
    }
    let mut it = lengths.into_iter();
    let mut next = || it.next().flatten();
    let (crown_width, base_radius, crown_radius, end_length, margin) = (next(), next(), next(), next(), next());
    add_feature(
        s,
        p,
        FeatureKind::SheetBead {
            sketch: SketchId(sketch),
            curves,
            shape,
            depth,
            width,
            angle,
            crown_width,
            base_radius,
            crown_radius,
            end_length,
            margin,
            flip: bool_(p, "flip").unwrap_or(false),
            body: str_(p, "body").map(BodyName::from),
        },
    )
}

fn path_flange(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sheet.path_flange";
    let edge = p.get("edge").and_then(vec3).ok_or_else(|| bad(cmd, "`edge` must be a point [x, y, z] on a sheet edge"))?;
    let sketch = sketch_id(s, p.get("sketch"), cmd, "sketch")?;
    let curves = string_list(cmd, p, "curves")?;
    if curves.is_empty() || curves.len() > sheet::MAX_PATH_LINES {
        return Err(bad(cmd, format!("`curves` must list the path's lines (1…{})", sheet::MAX_PATH_LINES)));
    }
    let radius = optional_expr(p, "radius", cmd)?;
    if let Some(r) = &radius {
        check_expr(s, r, Kind::Length, cmd, "radius")?;
    }
    let body = sheet_body_in_active_component(s, p, cmd)?;
    add_feature(s, p, FeatureKind::SheetPath { edge: Position(edge), sketch: SketchId(sketch), curves, radius, body: body.map(BodyName) })
}

fn jog(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sheet.jog";
    let (sketch, curve, a, b) = bend_line(s, p, cmd)?;
    let offset = req_expr(cmd, p, "offset")?;
    check_expr(s, &offset, Kind::Length, cmd, "offset")?;
    // A value that is not one of the words, or not text at all, is refused, never read as the default.
    let measure = match p.get("measure") {
        None | Some(Value::Null) => "outside".to_string(),
        Some(v) => v.as_str().and_then(jog_measure).ok_or_else(|| bad(cmd, "`measure` must be outside, inside or faces"))?,
    };
    let angle = optional_expr(p, "angle", cmd)?.unwrap_or_else(|| "90 deg".into());
    check_expr(s, &angle, Kind::Angle, cmd, "angle")?;
    let radius = optional_expr(p, "radius", cmd)?;
    if let Some(r) = &radius {
        check_expr(s, r, Kind::Length, cmd, "radius")?;
    }
    let position = match p.get("position") {
        None | Some(Value::Null) => "start".to_string(),
        Some(v) => v.as_str().and_then(jog_position).ok_or_else(|| bad(cmd, "`position` must be start, middle or end"))?,
    };
    // As for a fold: a side given says which side stays, and `fixed` is then ignored.
    let stays = stays_param(p, cmd)?;
    let fixed = match p.get("fixed") {
        Some(v) if stays.is_none() => Some(vec3(v).ok_or_else(|| bad(cmd, "`fixed` must be a point [x, y, z]"))?),
        _ => None,
    };
    let mut kind = FeatureKind::SheetJog {
        sketch,
        curve,
        a: Position(a),
        b: Position(b),
        offset,
        measure,
        angle,
        radius,
        position,
        flip: bool_(p, "flip").unwrap_or(false),
        fixed: fixed.map(Position),
        stays,
        body: str_(p, "body").map(|b| BodyName(b.to_string())),
    };
    // As for a fold: a new jog refuses a fixed point off the sheet (#263).
    settle_side(s, &mut kind, cmd)?;
    add_feature(s, p, kind)
}

fn tab(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sheet.tab";
    let sketch = feature_sketch(s, p, cmd)?;
    let profiles = super::feature_sketch_profiles(s, p, sketch, cmd)?;
    add_feature(s, p, FeatureKind::SheetTab { sketch: SketchId(sketch), profiles, body: str_(p, "body").map(BodyName::from) })
}

fn unfold(s: &mut Session, p: &Value) -> Result<Value> {
    let fixed = match p.get("fixed") {
        None | Some(Value::Null) => None,
        Some(v) => Some(Position(vec3(v).ok_or_else(|| bad("sheet.unfold", "`fixed` must be a point [x, y, z]"))?)),
    };
    add_feature(s, p, FeatureKind::SheetUnfold { body: str_(p, "body").map(BodyName::from), refold: false, fixed })
}

fn refold(s: &mut Session, p: &Value) -> Result<Value> {
    add_feature(s, p, FeatureKind::SheetUnfold { body: str_(p, "body").map(BodyName::from), refold: true, fixed: None })
}

fn convert(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sheet.convert";
    let body = str_(p, "body").ok_or_else(|| bad(cmd, "`body` is required"))?.to_string();
    if s.model.state().body(&body).is_none() {
        return Err(bad(cmd, format!("no body `{body}`")));
    }
    let bends = match p.get("bends") {
        None | Some(Value::Null) => Vec::new(),
        Some(_) => points(p, "bends", cmd)?,
    };
    // The sheet's values are its rule's, whatever the body's.
    if let Some(key) = RULE_ONLY.iter().find(|k| p.get(**k).is_some()) {
        return Err(bad(cmd, format!("`{key}` is not a sheet.convert parameter: the sheet metal rule sets it. Pass a rule's name as `rule`")));
    }
    // Each list of faces is read before any is used: one not given as a list would be lost, and
    // with no face picked the conversion takes the whole body.
    let (faces, skipped, engraved) = (face_list(p, "faces", cmd)?, face_list(p, "skip", cmd)?, face_list(p, "engrave", cmd)?);
    // The faces picked, `face` then `faces`: the sheet is those, and every face a bend joins to
    // them. With none picked, it is every face of the body but the skipped ones.
    let picks: Vec<&Value> = p.get("face").filter(|f| !f.is_null()).into_iter().chain(faces).collect();
    if !picks.is_empty() && p.get("skip").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "`skip` leaves faces out of the whole body: with faces picked, the sheet is only those, so leave out `skip`"));
    }
    let mut picked = Vec::new();
    for f in picks {
        picked.push(FacePick(super::face::face_ref(s, f, Some(&body), cmd)?));
    }
    let mut skip = Vec::new();
    for f in skipped {
        skip.push(FacePick(super::face::face_ref(s, f, Some(&body), cmd)?));
    }
    // The faces of recesses the user brings in as engravings: no panels, but pockets of the
    // panels round them. A recess not picked stays panels, as a pocket the design may mean.
    let mut engrave = Vec::new();
    for f in engraved {
        engrave.push(FacePick(super::face::face_ref(s, f, Some(&body), cmd)?));
    }
    let direction = material_side_of(p, cmd)?;
    let rule = rule_param(s, p, cmd)?;
    let keep_body = match p.get("keep_body") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(keep)) => *keep,
        Some(_) => return Err(bad(cmd, "`keep_body` must be true or false")),
    };
    // The sheet is a body of its own, named after the body unless the body is kept: then the body
    // keeps its name, and the sheet takes the next free one (`Block (2)`). Both are kept on the
    // feature, so turning Keep Original Body off or on later never renames the sheet.
    let mut named = None;
    if keep_body && p.get("body_name").is_none() && p.get("body_names").is_none() {
        let state = s.model.state();
        let free = |n: &str| state.body(n).is_none() && !s.doc.reserved_body_names.contains(n);
        let sheet = (2..10_000).map(|i| format!("{body} ({i})")).find(|n| free(n)).ok_or_else(|| bad(cmd, "no free body name for the sheet"))?;
        let mut q = p.clone();
        q["body_names"] = json!([sheet, body]);
        named = Some(q);
    }
    let p = named.as_ref().unwrap_or(p);
    // A body that is sheet metal already (T-7526), converted whole, that Convert refuses is
    // recognized instead: Convert takes every face as a panel, the body's other side and the
    // walls of its openings too, so their material meets, or the walls round an opening with
    // rounded corners close a ring of bends. Recognize reads its two sides as one sheet of its own
    // thickness. A body Convert takes (a thin block under a foil's rule, six panels) is converted
    // as before. Only where nothing Convert alone does is asked for: no faces picked or engraved,
    // the material inside, and the body not kept beside the sheet.
    if picked.is_empty() && engrave.is_empty() && direction.is_empty() && !keep_body {
        let points: Vec<Vec3> = skip.iter().map(|f| f.0).collect();
        if let Ok(m) = measure(s, cmd, &body, None, &points)
            && refused_whole(s, &body, rule.as_deref(), &bends, &points)
        {
            let rule = match rule {
                Some(rule) => Some(rule),
                None => own_rule(s, cmd, &body, None, &skip, &m)?,
            };
            let kind = FeatureKind::SheetRecognize { body: BodyName(body), face: None, skip, bends: bends.into_iter().map(Position).collect(), rule };
            let mut reply = add_feature(s, p, kind)?;
            let said = format!("the body is sheet metal {} mm thick already: recognized as it is", compact(m.thickness, 3));
            let warning = match reply.get("warning").and_then(Value::as_str).filter(|w| !w.is_empty()) {
                Some(w) => format!("{said}; {w}"),
                None => said,
            };
            reply["warning"] = json!(warning);
            return Ok(reply);
        }
    }
    let (body, bends): (BodyName, Vec<Position>) = (BodyName(body), bends.into_iter().map(Position).collect());
    let kind = match picked.split_first() {
        Some((face, faces)) => FeatureKind::SheetConvert { body, face: *face, faces: faces.to_vec(), rule, bends, engrave, direction, keep_body },
        None => FeatureKind::SheetSurfaceConvert { body, rule, bends, skip, engrave, direction, keep_body },
    };
    add_feature(s, p, kind)
}

/// The faces listed at `key` (points on them, or their names): none where it is left out or null,
/// and anything but a list is refused.
fn face_list<'a>(p: &'a Value, key: &str, cmd: &str) -> Result<&'a [Value]> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(a)) => Ok(a.as_slice()),
        Some(_) => Err(bad(cmd, format!("`{key}` must list faces: points [x, y, z] on them, or their names from model.faces"))),
    }
}

/// A conversion's `direction` (in any case), lower-cased: the side of the faces the material
/// lies on.
pub(crate) fn material_side(t: &str) -> Option<String> {
    Some(t.to_ascii_lowercase()).filter(|t| matches!(t.as_str(), "inside" | "outside"))
}

/// `direction`: the side of the faces of a body its material lies on, inside (saved as nothing)
/// or outside.
fn material_side_of(p: &Value, cmd: &str) -> Result<String> {
    match p.get("direction").filter(|v| !v.is_null()) {
        None => Ok(String::new()),
        Some(v) => match v.as_str().and_then(material_side).as_deref() {
            Some("outside") => Ok("outside".into()),
            Some(_) => Ok(String::new()),
            None => Err(bad(cmd, "`direction` must be inside or outside")),
        },
    }
}

/// `sheet.recognize` (#6748): a body that is sheet metal already becomes the rule's sheet: the
/// rule named, with `new_rule` one made from the body, or with neither the active one where it is
/// as thick as the body, else one made from the body (see [`own_rule`], T-7526).
fn recognize(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sheet.recognize";
    let body = str_(p, "body").ok_or_else(|| bad(cmd, "`body` is required"))?.to_string();
    if s.model.state().body(&body).is_none() {
        return Err(bad(cmd, format!("no body `{body}`")));
    }
    let bends = match p.get("bends") {
        None | Some(Value::Null) => Vec::new(),
        Some(_) => points(p, "bends", cmd)?,
    };
    // The sheet's values are its rule's, whatever the body's.
    if let Some(key) = RULE_ONLY.iter().find(|k| p.get(**k).is_some()) {
        return Err(bad(
            cmd,
            format!(
                "`{key}` is not a sheet.recognize parameter: the sheet metal rule sets it. Pass a rule's name as `rule`, or make one from \
                 the body with `new_rule`"
            ),
        ));
    }
    let face = match p.get("face").filter(|f| !f.is_null()) {
        Some(f) => Some(FacePick(super::face::face_ref(s, f, Some(&body), cmd)?)),
        None => None,
    };
    let mut skip = Vec::new();
    for f in face_list(p, "skip", cmd)? {
        skip.push(FacePick(super::face::face_ref(s, f, Some(&body), cmd)?));
    }
    let rule = match p.get("new_rule").filter(|v| !v.is_null()) {
        Some(_) if p.get("rule").is_some_and(|r| !r.is_null()) => return Err(bad(cmd, "pass `rule` or `new_rule`, not both")),
        Some(v) => {
            let name = sheet_rule_name(v).map_err(|why| bad(cmd, why))?.to_string();
            Some(rule_from_body(s, cmd, &name, &body, face, &skip)?)
        }
        None => match rule_param(s, p, cmd)? {
            Some(rule) => Some(rule),
            // No rule named: the active one where it is as thick as the body (see `own_rule`). A
            // body that measures as no sheet takes it, and the feature says why it is none.
            None => {
                let points: Vec<Vec3> = skip.iter().map(|f| f.0).collect();
                match measure(s, cmd, &body, face.map(|f| f.0), &points) {
                    Ok(m) => own_rule(s, cmd, &body, face, &skip, &m)?,
                    Err(_) => None,
                }
            }
        },
    };
    let bends = bends.into_iter().map(Position).collect();
    add_feature(s, p, FeatureKind::SheetRecognize { body: BodyName(body), face, skip, bends, rule })
}

/// Whether Convert refuses body `body` taken whole, less the faces at `skip`, bent at `bends`,
/// under `rule` (the active one where none is named): see [`solidcraft_doc::Document::whole_convert_refusal`].
fn refused_whole(s: &Session, body: &str, rule: Option<&str>, bends: &[Vec3], skip: &[Vec3]) -> bool {
    let state = s.model.state();
    let Some(mb) = state.body(body) else { return false };
    let (vals, _) = s.doc.param_values();
    s.doc.whole_convert_refusal(&vals, &s.doc.sheet_rule(rule), mb, bends, skip).is_some()
}

/// Body `body` measured as sheet metal, as Recognize reads it (see `measure_sheet_body`): the
/// side of the face at `face`, or its larger side, less the faces at `skip`.
fn measure(s: &Session, cmd: &str, body: &str, face: Option<Vec3>, skip: &[Vec3]) -> Result<solidcraft_doc::SheetMeasure> {
    let state = s.model.state();
    let mb = state.body(body).ok_or_else(|| bad(cmd, format!("no body `{body}`")))?;
    solidcraft_doc::measure_sheet_body(mb, face, skip, &solidcraft_doc::IDENTITY).map_err(|e| bad(cmd, e.to_string()))
}

/// The rule `name` made from body `body` for Recognize (#6748), added to the design's rules: the
/// body's own thickness, and the inside radius most of its modelled bends have (of two as many,
/// the smaller; the active rule's where none is modelled), each read to 1e-9 mm as the body's
/// thickness is, and the gap its flanges stand apart at a corner where that is less than the active
/// rule's (a wider gap would cut them back). Its K-factor and reliefs are the active rule's: a
/// folded body shows none of them. A name taken already is refused.
fn rule_from_body(s: &mut Session, cmd: &str, name: &str, body: &str, face: Option<FacePick>, skip: &[FacePick]) -> Result<String> {
    if s.doc.sheet.rules.iter().any(|r| r.name == name) || name == SheetRule::steel().name {
        return Err(bad(cmd, format!("there is a sheet metal rule `{name}` already: pass it as `rule`, or name the new one otherwise")));
    }
    let points: Vec<Vec3> = skip.iter().map(|f| f.0).collect();
    let m = measure(s, cmd, body, face.map(|f| f.0), &points)?;
    let rule = body_rule(s, name, body, face, skip, &m);
    let doc = s.doc_mut();
    if doc.sheet.rules.len() >= 1000 {
        return Err(EngineError::Other("too many rules".into()));
    }
    doc.sheet.rules.push(rule);
    Ok(name.to_string())
}

/// The rule a body that is sheet metal already, measured `m`, is recognized under when the user
/// names none (T-7526): none (the active one) where the active rule is as thick as the body, else
/// one made from the body as `new_rule` makes it (see [`rule_from_body`]), so the sheet keeps the
/// body's own thickness instead of rebuilding it at the active rule's. A rule of the design with
/// the same values already is taken again; a new one is named after its thickness.
fn own_rule(
    s: &mut Session,
    cmd: &str,
    body: &str,
    face: Option<FacePick>,
    skip: &[FacePick],
    m: &solidcraft_doc::SheetMeasure,
) -> Result<Option<String>> {
    let (vals, _) = s.doc.param_values();
    let active = s.doc.rule_values(&vals, &s.doc.sheet_rule(None)).ok().map(|r| r.thickness);
    // The body's thickness is read to 1e-9 mm (see `rule_from_body`).
    if active.is_some_and(|t| (t - m.thickness).abs() <= 1e-9 * m.thickness.max(1.0)) {
        return Ok(None);
    }
    let rule = body_rule(s, "", body, face, skip, m);
    let same = |r: &SheetRule| SheetRule { name: String::new(), ..r.clone() } == rule;
    if let Some(r) = s.doc.sheet.rules.iter().find(|r| same(r)) {
        return Ok(Some(r.name.clone()));
    }
    let base = format!("{} mm sheet", compact(m.thickness, 3));
    let taken = |n: &str| s.doc.sheet.rules.iter().any(|r| r.name == n) || n == SheetRule::steel().name;
    let name = std::iter::once(base.clone())
        .chain((2..1000).map(|i| format!("{base} ({i})")))
        .find(|n| !taken(n))
        .ok_or_else(|| bad(cmd, "no free name for a rule made from the body"))?;
    let doc = s.doc_mut();
    if doc.sheet.rules.len() >= 1000 {
        return Err(EngineError::Other("too many rules".into()));
    }
    doc.sheet.rules.push(SheetRule { name: name.clone(), ..rule });
    Ok(Some(name))
}

/// The rule `name` made from body `body`, measured `m` (see [`rule_from_body`]).
fn body_rule(s: &Session, name: &str, body: &str, face: Option<FacePick>, skip: &[FacePick], m: &solidcraft_doc::SheetMeasure) -> SheetRule {
    let skip: Vec<Vec3> = skip.iter().map(|f| f.0).collect();
    let mut radii: Vec<f64> = m.radii.iter().map(|r| (r * 1e9).round() / 1e9).collect();
    radii.sort_by(f64::total_cmp);
    let smaller = |x: &[f64], y: &[f64]| match (x.first(), y.first()) {
        (Some(a), Some(b)) => b.total_cmp(a),
        _ => std::cmp::Ordering::Equal,
    };
    let common = radii.chunk_by(|a, b| a == b).max_by(|x, y| x.len().cmp(&y.len()).then_with(|| smaller(x, y))).and_then(|c| c.first().copied());
    let mut rule = SheetRule { name: name.to_string(), ..s.doc.sheet_rule(None) };
    rule.thickness = format!("{} mm", m.thickness);
    if let Some(r) = common {
        rule.bend_radius = format!("{r} mm");
    }
    // The gap the body's flanges stand apart at a corner, where that is less than the active
    // rule's: a gap wider cuts them back (#24293).
    let (vals, _) = s.doc.param_values();
    let own_gap = s.model.state().body(body).and_then(|mb| s.doc.recognized_gap(&vals, &rule, mb, face.map(|f| f.0), &skip));
    if let Some(g) = own_gap {
        rule.gap = format!("{} mm", (g * 1e9).round() / 1e9);
    }
    rule
}

/// `sheet.measure_body` (#6748): a body measured as sheet metal, as Recognize reads it.
fn measure_body(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sheet.measure_body";
    let body = str_(p, "body").ok_or_else(|| bad(cmd, "`body` is required"))?.to_string();
    let face = match p.get("face").filter(|f| !f.is_null()) {
        Some(f) => Some(super::face::face_ref(s, f, Some(&body), cmd)?),
        None => None,
    };
    // The body as it is shown, each placement of a component its own (`body` and `face` are not
    // mapped into the component's frame): the surface point is where the body is, so it picks
    // the same side again.
    let world = s.world_state()?;
    let mb = world.body(&body).ok_or_else(|| bad(cmd, format!("no body `{body}`")))?;
    let m = solidcraft_doc::measure_sheet_body(mb, face, &[], &solidcraft_doc::IDENTITY).map_err(|e| bad(cmd, e.to_string()))?;
    let reply = SheetBodyMeasure {
        thickness_mm: m.thickness,
        bend_radii_mm: m.radii,
        surface: [m.surface.x, m.surface.y, m.surface.z],
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

pub(crate) fn sheet_rule_name(v: &Value) -> std::result::Result<&str, &'static str> {
    v.as_str().map(str::trim).filter(|n| !n.is_empty() && n.len() <= 128).ok_or("`name` is required")
}

/// The unit a sheet metal or plastic rule reads its bare numbers in after `p` types into it
/// (#9015), and the untouched fields to write anew for that. What a person types reads in the
/// design's unit. A length field `p` leaves as it was that reads a bare number keeps what it
/// makes: the rule keeps the unit it was typed in (`now`), or, when a typed length reads a bare
/// number too, that field is written with `now` made explicit (`w - 0.15 in`) and the rule takes
/// the design's unit. A field is typed only when `p` gives it text other than the rule had
/// (`before`, by field name): the rule dialogs send every field on OK, and restating a field is
/// not typing it.
pub(super) fn typed_rule_units<'a>(
    s: &Session,
    p: &Value,
    fields: impl IntoIterator<Item = (&'static str, &'a String, solidcraft_doc::expr::Kind)>,
    before: &[(&'static str, String)],
    now: &str,
) -> std::result::Result<(String, Vec<(&'static str, String)>), String> {
    use solidcraft_doc::expr::{self, Kind, Value as Quantity};
    let typed = |k: &str| {
        self::expr(p, k).is_some_and(|given| before.iter().find(|(name, _)| *name == k).is_none_or(|(_, was)| was.trim() != given.as_str().trim()))
    };
    let fields: Vec<_> = fields.into_iter().collect();
    // A typed value is checked as one typed anywhere else (#37974); one the rule had stays.
    if let Some((k, why)) = fields.iter().filter(|(k, ..)| typed(k)).find_map(|(k, e, _)| Some((k, expr::thousands_separator(e)?))) {
        return Err(format!("{k}: {why}"));
    }
    let design = s.doc.rule_units();
    if now == design {
        return Ok((design, Vec::new()));
    }
    let (vals, _) = s.doc.param_values();
    let look = |n: &str| {
        if n == "Thickness" {
            Ok(Quantity::length(1.0))
        } else {
            vals.get(n).copied().ok_or_else(|| solidcraft_doc::DocError::Expr(format!("unknown parameter `{n}`")))
        }
    };
    let (mut kept, mut retyped) = (Vec::new(), false);
    for (k, e, kind) in fields {
        if kind == Kind::Length && expr::reads_bare_length(e, &look) {
            if typed(k) {
                retyped = true;
            } else {
                kept.push((k, e));
            }
        }
    }
    if kept.is_empty() {
        return Ok((design, Vec::new()));
    }
    if !retyped {
        return Ok((now.to_string(), Vec::new()));
    }
    // A rule with no unit reads its bare numbers in mm.
    let unit = if now.is_empty() { "mm" } else { now };
    let scale = expr::unit_info(unit).map_or(1.0, |(_, scale)| scale);
    let mut written = Vec::new();
    for (k, e) in kept {
        let new = expr::with_unit_on_added_numbers(e, unit, scale, &look)
            .ok_or_else(|| format!("`{k}` is `{e}`, whose bare number reads in {unit}: give `{k}` again with that unit written after the number"))?;
        written.push((k, new));
    }
    Ok((design, written))
}

fn rules(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sheet.manage_rules";
    let name = sheet_rule_name(p.get("name").unwrap_or(&Value::Null)).map_err(|why| bad(cmd, why))?.to_string();
    if bool_(p, "delete").unwrap_or(false) {
        // A feature that kept using a deleted rule would quietly take another rule's thickness.
        let users = s.doc.sheet_rule_users(&name);
        if !users.is_empty() && s.doc.sheet.rules.iter().any(|r| r.name == name) {
            let shown = users.iter().take(5).cloned().collect::<Vec<_>>().join(", ");
            let more = if users.len() > 5 { format!(" and {} more", users.len() - 5) } else { String::new() };
            return Err(bad(
                cmd,
                format!(
                    "the sheet metal rule `{name}` is used by {shown}{more}: give them another rule first \
                     (a feature that names no rule uses the active rule)"
                ),
            ));
        }
        let doc = s.doc_mut();
        let before = doc.sheet.rules.len();
        doc.sheet.rules.retain(|r| r.name != name);
        if doc.sheet.rules.len() == before {
            return Err(bad(cmd, format!("no rule `{name}`")));
        }
        if doc.sheet.active.as_deref() == Some(name.as_str()) {
            doc.sheet.active = None;
        }
        return serde_json::to_value(ManageRulesResult::Deleted { deleted: name, param_warnings: Vec::new() }).map_err(|e| bad(cmd, e.to_string()));
    }
    let mut rule =
        s.doc.sheet.rules.iter().find(|r| r.name == name).cloned().unwrap_or_else(|| SheetRule { name: name.clone(), ..s.doc.sheet_rule(None) });
    let before: Vec<(&'static str, String)> = rule.fields().into_iter().map(|(k, e, _)| (k, e.clone())).collect();
    let picked = library_material(cmd, p, &mut rule)?;
    // A bare length is in the design's unit, as the Sheet Metal Rules dialog saves it: `0.05` is
    // `0.05 in` in an inch design.
    let kinds = rule.fields().map(|(_, _, kind)| kind);
    for ((k, slot), kind) in rule.fields_mut().into_iter().zip(kinds) {
        if let Some(e) = expr(p, k) {
            *slot = s.doc.with_design_unit(&e, kind);
        } else if let Some(given) = p.get(k).filter(|v| !v.is_null() && !v.as_str().is_some_and(|t| t.trim().is_empty())) {
            // No number or expression (past 1e9, `true`, a list): refused naming it, never left as it was.
            return Err(bad(cmd, format!("`{k}` {}", expr_problem(Some(given)))));
        }
    }
    let unfold_given = p.get("unfold_method").filter(|v| !v.is_null());
    if let Some(method) = unfold_given {
        let method = method.as_str().and_then(sheet::UnfoldMethod::parse);
        rule.unfold_method = method.ok_or_else(|| bad(cmd, "`unfold_method` must be k_factor, deduction or allowance"))?.name().into();
    }
    let mut notes = Vec::new();
    if let Some(entry) = picked {
        // A library pick gives the rule a new thickness, and a 90° bend deduction or allowance is a
        // chart's value for one thickness: the rule goes back to its K-factor (the pick's), unless
        // the call says how it unfolds (#6794).
        let by_chart = sheet::UnfoldMethod::parse(&rule.unfold_method).is_some_and(|m| m != sheet::UnfoldMethod::KFactor);
        if by_chart && unfold_given.is_none() && expr(p, "unfold_value").is_none() {
            rule.unfold_method = sheet::UnfoldMethod::KFactor.name().into();
            rule.unfold_value.clear();
            notes.push("the rule now unfolds from its K-factor: its 90° bend deduction or allowance was for the thickness it had".to_string());
        }
        let (vals, _) = s.doc.param_values();
        library_k_and_radius(s, cmd, p, entry, &vals, &mut rule, &mut notes)?;
    }
    // A rule that unfolds from its K-factor keeps no 90° value: it saves as a rule did before the
    // setting existed, and a later switch to a chart method starts from the K-factor it has then.
    if sheet::UnfoldMethod::parse(&rule.unfold_method) == Some(sheet::UnfoldMethod::KFactor) {
        rule.unfold_value.clear();
    }
    if let Some(shape) = p.get("corner_relief_shape").filter(|v| !v.is_null()) {
        let shape = shape.as_str().and_then(solidcraft_doc::sheet::ReliefShape::parse);
        rule.corner_relief_shape = shape.ok_or_else(|| bad(cmd, "`corner_relief_shape` must be notch, round, rectangular or tear"))?.name().into();
    }
    if let Some(shape) = p.get("bend_relief_shape").filter(|v| !v.is_null()) {
        let shape = shape.as_str().and_then(sheet::BendReliefShape::parse);
        rule.bend_relief_shape = shape.ok_or_else(|| bad(cmd, "`bend_relief_shape` must be rectangular, obround or tear"))?.name().into();
    }
    if let Some(display) = p.get("angle_display").filter(|v| !v.is_null()) {
        let display = display.as_str().and_then(sheet::AngleDisplay::parse);
        rule.angle_display = display.ok_or_else(|| bad(cmd, "`angle_display` must be bend or included"))?.name().into();
    }
    let (units, written) = typed_rule_units(s, p, rule.fields(), &before, &rule.units).map_err(|why| bad(cmd, why))?;
    rule.units = units;
    for (k, slot) in rule.fields_mut() {
        if let Some((_, e)) = written.iter().find(|(name, _)| *name == k) {
            slot.clone_from(e);
        }
    }
    let (vals, _) = s.doc.param_values();
    let values = s.doc.rule_values(&vals, &rule).map_err(|e| bad(cmd, e.to_string()))?;
    let doc = s.doc_mut();
    match doc.sheet.rules.iter_mut().find(|r| r.name == name) {
        Some(r) => *r = rule.clone(),
        None => {
            if doc.sheet.rules.len() >= 1000 {
                return Err(EngineError::Other("too many rules".into()));
            }
            doc.sheet.rules.push(rule.clone());
        }
    }
    if bool_(p, "active").unwrap_or(doc.sheet.active.is_none()) {
        doc.sheet.active = Some(name.clone());
    }
    s.refresh();
    let errors =
        s.model.results.iter().filter_map(|r| r.error.as_ref().map(|e| RuleFeatureError { feature: r.name.clone(), error: e.clone() })).collect();
    serde_json::to_value(ManageRulesResult::Changed {
        rule: Box::new(RuleReply::from(&rule)),
        values: values.into(),
        errors,
        notes,
        param_warnings: Vec::new(),
    })
    .map_err(|e| bad(cmd, e.to_string()))
}

/// A library pick's K-factor and the radius check (#18304). The K-factor is the pack's own when it
/// gives one, else the bend model's estimate for `bend_method` (air by default) at the rule's
/// R/T, said so in `notes`; one given beside the pick wins. A working radius under the material's
/// published minimum is kept, with a note naming the minimum.
fn library_k_and_radius(
    s: &Session,
    cmd: &str,
    p: &Value,
    entry: &library::PackRule,
    vals: &std::collections::BTreeMap<String, solidcraft_doc::expr::Value>,
    rule: &mut SheetRule,
    notes: &mut Vec<String>,
) -> Result<()> {
    let method = match str_(p, "bend_method") {
        None => library::BendMethod::Air,
        Some(m) => library::BendMethod::parse(m).ok_or_else(|| bad(cmd, "`bend_method` must be air, bottoming or coining"))?,
    };
    let v = s.doc.rule_values(vals, rule).map_err(|e| bad(cmd, e.to_string()))?;
    // No estimate for a rule that unfolds from a 90° bend deduction or allowance: its K-factor is
    // that value's, not the rule's `k_factor`.
    if expr(p, "k_factor").is_none()
        && !entry.given.k_factor
        && sheet::UnfoldMethod::parse(&rule.unfold_method) == Some(sheet::UnfoldMethod::KFactor)
        && let Some(hardness) = entry.hardness
    {
        let r_over_t = v.bend_radius / v.thickness;
        let k = library::k_factor_estimate(method, hardness, r_over_t);
        rule.k_factor = format!("{k:.2}");
        notes.push(format!(
            "the K-factor {k:.2} is an estimate from the generic {} chart at R/T {r_over_t:.2}; your shop's measured value is better",
            method.name()
        ));
    }
    if let Some(min) = entry.min_bend_radius_mm(v.thickness)
        && v.bend_radius < min - 1e-9
    {
        // In the design's own length unit; a millimetre design says it to a thousandth of one.
        let show = |mm: f64| match s.doc.design_length(mm) {
            (unit, shown) if unit != "mm" => shown,
            _ => format!("{mm:.3} mm"),
        };
        notes.push(format!(
            "the bend radius {} is under {}'s published minimum of {} at {} thick",
            show(v.bend_radius),
            entry.rule.material,
            show(min),
            show(v.thickness)
        ));
    }
    Ok(())
}

/// A rule's `material`, and with `gauge` the standard library's thickness for it (#18304), and
/// the library entry picked. The values given beside them are set after, so they win.
fn library_material(cmd: &str, p: &Value, rule: &mut SheetRule) -> Result<Option<&'static library::PackRule>> {
    let material = match p.get("material").filter(|v| !v.is_null()) {
        None => None,
        Some(v) => Some(
            v.as_str()
                .map(str::trim)
                .filter(|m| m.chars().count() <= 128 && !m.chars().any(char::is_control))
                .ok_or_else(|| bad(cmd, "`material` must be text of at most 128 characters on one line"))?,
        ),
    };
    let Some(gauge) = str_(p, "gauge").map(str::trim).filter(|g| !g.is_empty()) else {
        if let Some(material) = material {
            rule.material = material.into();
        }
        return Ok(None);
    };
    let Some(material) = material.filter(|m| !m.is_empty()) else {
        return Err(bad(cmd, "`gauge` needs `material`: the standard library's gauges are by material"));
    };
    let Some(entry) = library::standard_rule(material, gauge) else {
        let gauges: Vec<&str> = library::standard_gauges(material).iter().map(|r| r.gauge.as_str()).collect();
        return Err(bad(
            cmd,
            if gauges.is_empty() {
                format!("`{material}` is not in the standard library; it has {}", library::standard_materials().join(", "))
            } else {
                format!("the standard library has no gauge `{gauge}` of {material}; it has {}", gauges.join(", "))
            },
        ));
    };
    rule.material.clone_from(&entry.rule.material);
    rule.thickness.clone_from(&entry.rule.thickness);
    // A pack's own K-factor and radius (a shop's); the library gives neither.
    if entry.given.k_factor {
        rule.k_factor.clone_from(&entry.rule.k_factor);
    }
    if entry.given.bend_radius {
        rule.bend_radius.clone_from(&entry.rule.bend_radius);
    }
    Ok(Some(entry))
}

fn rule_library(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sheet.rule_library";
    let lib = library::standard();
    let only = str_(p, "material").map(str::trim);
    if let Some(m) = only
        && library::standard_gauges(m).is_empty()
    {
        return Err(bad(cmd, format!("`{m}` is not in the standard library; it has {}", library::standard_materials().join(", "))));
    }
    let none = std::collections::BTreeMap::new();
    let rules = lib
        .rules
        .iter()
        .filter(|r| only.is_none_or(|m| r.rule.material.eq_ignore_ascii_case(m)))
        .filter_map(|r| {
            let v = s.doc.rule_values(&none, &r.rule).ok()?;
            Some(LibraryRule {
                name: r.rule.name.clone(),
                material: r.rule.material.clone(),
                gauge: r.gauge.clone(),
                chart: r.chart.clone(),
                thickness: r.rule.thickness.clone(),
                thickness_mm: v.thickness,
                hardness: r.hardness.map(|h| h.name().to_string()),
                min_bend_radius: (!r.min_bend_radius.is_empty()).then(|| r.min_bend_radius.clone()),
                min_bend_radius_mm: r.min_bend_radius_mm(v.thickness),
                sources: r.sources.clone(),
            })
        })
        .collect();
    let reply = RuleLibraryResult {
        name: lib.name.clone(),
        note: lib.note.clone(),
        materials: library::standard_materials().into_iter().map(str::to_string).collect(),
        sources: lib.sources.iter().map(|x| LibrarySource { id: x.id.clone(), title: x.title.clone(), url: x.url.clone() }).collect(),
        rules,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

fn list_rules(s: &mut Session, _p: &Value) -> Result<Value> {
    let (vals, _) = s.doc.param_values();
    let mut all = s.doc.sheet.rules.clone();
    if all.is_empty() {
        all.push(SheetRule::steel());
    }
    let rules = all.iter().map(|r| ListedRule { rule: r.into(), values: s.doc.rule_values(&vals, r).ok().map(Into::into) }).collect();
    let active = s.doc.sheet_rule(None).name;
    serde_json::to_value(RulesResult { rules, active, param_warnings: Vec::new() }).map_err(|e| bad("sheet.rules", e.to_string()))
}

fn no_sheet_body(cmd: &str) -> EngineError {
    bad(cmd, "there is no sheet metal body: start one with Flange > Base, or turn a body into sheet metal with Convert to Sheet Metal")
}

/// The sheet (#6748) whose flat a command reads: the named body's, or with none named, the last
/// sheet metal body. A named body that is no sheet is refused, and so is a design with none.
fn surfaces_of(s: &Session, p: &Value, cmd: &str) -> Result<solidcraft_doc::SurfaceSheet> {
    surfaces_named(s, str_(p, "body"), cmd)
}

/// The sheet metal body `body`, else the last one.
fn surfaces_named(s: &Session, body: Option<&str>, cmd: &str) -> Result<solidcraft_doc::SurfaceSheet> {
    sheet_named(&s.model.state(), body, cmd).cloned()
}

/// [`surfaces_named`]'s sheet in `st`, read where it is.
fn sheet_named<'a>(st: &'a solidcraft_doc::ModelState, body: Option<&str>, cmd: &str) -> Result<&'a solidcraft_doc::SurfaceSheet> {
    match body {
        Some(b) => st.surface_sheets.iter().find(|x| x.body == b).ok_or_else(|| bad(cmd, solidcraft_doc::sheet::not_sheet_metal(b))),
        None => st.surface_sheets.last().ok_or_else(|| no_sheet_body(cmd)),
    }
}

/// A pocket of a flat as `sheet.flat_pattern` reports it, on a sheet `t` thick.
fn pocket_json(p: &solidcraft_doc::sheet::SheetPocket, t: f64, summary: bool) -> Result<Value> {
    let pt = |v: &Vec2| json!([v.x, v.y]);
    let side = if p.z0 == 0.0 {
        "bottom"
    } else if p.z1 == t {
        "top"
    } else {
        "internal"
    };
    let mut out = json!({
        "cutout_shapes": p.region.holes.iter().map(loop_shape).collect::<Vec<_>>(),
        "side": side, "depth_mm": p.z1-p.z0, "z0_mm": p.z0, "z1_mm": p.z1
    });
    if summary {
        out["outline_shape"] = json!(summary_outline_shape(&p.region.outer)?);
    } else {
        out["outline"] = json!(p.region.outer.polyline(1e-3).iter().map(pt).collect::<Vec<_>>());
        out["cutouts"] = json!(p.region.holes.iter().map(|h| h.polyline(1e-3).iter().map(pt).collect::<Vec<_>>()).collect::<Vec<_>>());
    }
    Ok(out)
}

/// A converted body's flat as `sheet.flat_pattern` reports a sheet's, with how many of its panels are rolls
/// and the largest stretch any panel's flat leaves.
fn surface_flat_json(sk: &solidcraft_doc::SurfaceSheet) -> Result<Value> {
    surface_flat_json_with_summary(&sk.shown(), false)
}

#[cfg(test)]
thread_local! {
    /// How many flats [`surface_flat_json_with_summary`] has worked out on this thread, for the perf tests.
    static FLATS_WORKED_OUT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many flats this thread has worked out so far (outlines, bends, pockets and all), for the perf tests.
#[cfg(test)]
pub(crate) fn flats_worked_out() -> u64 {
    FLATS_WORKED_OUT.with(std::cell::Cell::get)
}

/// The flat reply from a validated sheet already mirrored by `SurfaceSheet::shown`. A drawing
/// creation shares that exact surface between its alignment and reply, transforming it only once.
pub(crate) fn surface_flat_json_with_summary(sk: &solidcraft_doc::SurfaceSheet, summary: bool) -> Result<Value> {
    #[cfg(test)]
    FLATS_WORKED_OUT.with(|n| n.set(n.get() + 1));
    let loops: Vec<Ring<Vec2>> = sk.regions.iter().map(|r| r.outer.polyline(1e-3)).collect();
    let size = loops.iter().fold(Aabb2::EMPTY, |b, l| b.union(&l.bounds())).size();
    let pt = |v: &Vec2| json!([v.x, v.y]);
    let hole_shapes: Vec<FlatShape> = sk.regions.iter().flat_map(|r| &r.holes).map(loop_shape).collect();
    let bend_infos = sk.bend_infos();
    let bend_lines: Vec<[Vec2; 2]> = bend_infos.iter().map(|b| [b.start, b.end]).collect();
    let (blank_size_mm, blank_angle_deg, blank_axes) = match solidcraft_doc::develop::blank_bounds(&sk.regions, &bend_lines) {
        Some(b) => (
            [b.length, b.width],
            b.angle_deg,
            match b.axes {
                solidcraft_doc::develop::BlankAxes::Bends => "bends",
                solidcraft_doc::develop::BlankAxes::MinArea => "min_area",
            },
        ),
        None => ([size.x.max(size.y), size.x.min(size.y)], 0.0, "min_area"),
    };
    let bends: Vec<Value> = bend_infos
        .iter()
        .map(|b| {
            let mut row = json!({"bend": b.index, "angle_deg": b.angle_deg, "included_angle_deg": b.included_angle_deg(), "radius": b.radius, "direction": if b.up { "up" } else { "down" },
                "allowance": b.allowance, "length": b.length, "start": pt(&b.start), "end": pt(&b.end)});
            // A bend that unfolds by a K-factor of its own says so; the rest unfold by `k_factor` above.
            if let Some(k) = b.k_factor {
                row["k_factor"] = json!(k);
            }
            row
        })
        .collect();
    let bend_zones: Vec<Value> = sk
        .bends
        .iter()
        .map(|b| {
            let z = b.zone.outer.polyline(1e-3).bounds();
            json!([z.min.x, z.max.x, z.min.y, z.max.y])
        })
        .collect();
    let pockets: Vec<Value> = sk.pockets.iter().map(|p| pocket_json(p, sk.thickness, summary)).collect::<Result<_>>()?;
    let roll_lines: Vec<Value> =
        sk.roll_lines.iter().map(|l| json!({"panel": l.panel, "line": l.kind.name(), "start": pt(&l.start), "end": pt(&l.end)})).collect();
    // Holes drilled along a panel into its rim (in the panel's frame): drilled after cutting.
    let bores: Vec<Value> = sk
        .bores
        .iter()
        .map(|b| json!({"panel": b.panel, "start": [b.base.x, b.base.y, b.base.z], "axis": [b.axis.x, b.axis.y, b.axis.z], "diameter": b.radius * 2.0, "length": b.height.abs()}))
        .collect();
    let perforations: Vec<Value> = sk
        .perforations
        .iter()
        .map(|p| {
            let n = sk.perforation_holes(p).len();
            json!({"feature": p.feature, "diameter": p.diameter, "pitch": p.pitch, "margin": p.margin,
                "pattern": if p.square { "square" } else { "staggered" }, "count": n,
                "open_area_mm2": n as f64 * std::f64::consts::PI * (p.diameter / 2.0).det_powi(2)})
        })
        .collect();
    let roll_table: Vec<Value> = sk
        .roll_infos()
        .iter()
        .map(|r| json!({"roll": r.index, "panel": r.panel, "radius": r.radius, "angle_deg": r.angle_deg, "length": r.length, "width": r.width}))
        .collect();
    let mut out = json!({"body": sk.body, "rule": sk.rule, "thickness": sk.thickness, "k_factor": sk.k_factor,
        "flat_size_mm": [size.x, size.y, sk.thickness], "blank_size_mm": blank_size_mm, "blank_angle_deg": blank_angle_deg, "blank_axes": blank_axes,
        "cutout_shapes": hole_shapes, "pockets": pockets, "bends": bends, "roll_lines": roll_lines, "roll_table": roll_table, "unfolded": sk.unfolded,
        "perforations": perforations, "bend_zones": bend_zones, "rolls": sk.rolls});
    if summary {
        out["outline_shapes"] = json!(sk.regions.iter().map(|r| summary_outline_shape(&r.outer)).collect::<Result<Vec<_>>>()?);
    } else {
        out["outline"] = Value::Array(loops.iter().map(|l| Value::Array(l.iter().map(pt).collect())).collect());
        out["cutouts"] =
            Value::Array(sk.regions.iter().flat_map(|r| &r.holes).map(|h| Value::Array(h.polyline(1e-3).iter().map(pt).collect())).collect());
    }
    if !bores.is_empty() {
        out["bores"] = Value::Array(bores);
    }
    // Press-in hardware: what each mounting hole is for, where it is in the flat (as read).
    let hardware: Vec<FlatHardware> = sk
        .hardware_copies()
        .into_iter()
        .map(|(h, copy)| FlatHardware {
            feature: h.feature,
            copy,
            kind: kind_param(h.kind),
            thread: h.thread.clone(),
            length: h.length,
            part: h.part.clone(),
            position: [h.center.x, h.center.y],
            // The reply gives the hole's diameter, as the table does: twice the radius the flat holds.
            hole_diameter: h.radius * 2.0,
        })
        .collect();
    if !hardware.is_empty() {
        out["hardware"] = serde_json::to_value(hardware).unwrap_or(Value::Null);
    }
    // Formed beads: not in the outline (the blank is flat), pressed after cutting. Up out of the
    // sheet's surface, the side the flat is drawn from.
    let beads: Vec<Value> = sk
        .beads
        .iter()
        .filter_map(|b| {
            let o = sk.bead_outline(b).ok()?;
            Some(json!({"feature": b.feature, "curve": b.curve, "direction": if b.far { "down" } else { "up" }, "start": pt(&o.start), "end": pt(&o.end),
                "footprint": o.footprint.iter().map(pt).collect::<Vec<_>>(), "depth": b.depth, "width": b.width, "angle_deg": b.angle.to_degrees(),
                "crown_width": o.crown_width, "crown_length": o.crown_length, "base_radius": b.base_radius, "crown_radius": b.crown_radius,
                "end_length": b.end_length}))
        })
        .collect();
    if !beads.is_empty() {
        out["beads"] = Value::Array(beads);
    }
    // Cuts with no width, beside the outline: along the junction of stretches of a split edge that
    // bend to opposite sides, and along the sides of a flange that fills its hole's edge.
    if !sk.slits.is_empty() {
        out["slits"] = Value::Array(sk.slits.iter().map(|[a, b]| json!([pt(a), pt(b)])).collect());
    }
    Ok(out)
}

/// The flat-pattern caller's historical whole-circle compatibility bound.
/// Keep this local: generic Loop2 recognition and DXF path admission stay strict.
fn loop_circle(lp: &cad_values::Loop2) -> Option<(Vec2, f64)> {
    use cad_values::Seg2;
    let Some(Seg2::Arc { center, radius, sweep, .. }) = lp.segs.first() else { return None };
    let total: f64 = lp.segs.iter().filter_map(|s| if let Seg2::Arc { sweep, .. } = s { Some(*sweep) } else { None }).sum();
    let circular = lp.segs.iter().all(
        |s| matches!(s, Seg2::Arc { center: c, radius: r, sweep: a, .. } if c.dist(*center) < 1e-9 && (*r - *radius).abs() < 1e-9 && a.signum() == sweep.signum()),
    );
    (circular && (total.abs() - std::f64::consts::TAU).abs() < 1e-9).then_some((*center, *radius))
}

/// Admit every original piece, style and input budget before this caller's legacy merge.
/// The selected CIRCLE still passes the shared converter's final representation checks.
fn flat_loop_shapes(lp: &cad_values::Loop2, style: solidcraft_io::DxfPathStyle) -> solidcraft_io::Result<Vec<solidcraft_io::DxfShape>> {
    use solidcraft_io::{DxfPath, IoError, admit_path, path_shapes};
    admit_path(DxfPath::Closed(lp), style)?;
    if let Some((c, r)) = loop_circle(lp) {
        let circle = cad_values::Loop2::circle(c, r);
        return path_shapes(DxfPath::Closed(&circle), style).map_err(|error| match error {
            IoError::Invalid(reason) => IoError::Invalid(format!("caller-compatible CIRCLE from {} source pieces: {reason}", lp.segs.len())),
            other => other,
        });
    }
    path_shapes(DxfPath::Closed(lp), style)
}

/// A loop's exact shape for the flat pattern JSON: a circle, or its lines and arcs (other
/// curves as point lists at the flat pattern's 0.001 mm tolerance).
fn loop_shape(lp: &cad_values::Loop2) -> FlatShape {
    use cad_values::Seg2;
    let pt = |v: Vec2| [v.x, v.y];
    if let Some((center, radius)) = loop_circle(lp) {
        return FlatShape::Circle { circle: FlatCircle { center: pt(center), radius } };
    }
    let segments: Vec<FlatSegment> = lp
        .segs
        .iter()
        .map(|seg| match *seg {
            Seg2::Line { a, b } => FlatSegment::Line([pt(a), pt(b)]),
            Seg2::Arc { center, radius, start, sweep } => {
                FlatSegment::Arc { center: pt(center), radius, start_deg: start.to_degrees(), sweep_deg: sweep.to_degrees() }
            }
            ref other => FlatSegment::Polyline(other.polyline(1e-3).into_iter().map(pt).collect()),
        })
        .collect();
    FlatShape::Segments { segments }
}

/// Summary outlines use the same bounded line/arc fitter as DXF export, but
/// retain the original traversal direction of the fitted segments.
fn summary_outline_shape(lp: &cad_values::Loop2) -> Result<FlatShape> {
    if lp.is_line_arc() {
        return Ok(loop_shape(lp));
    }
    // proved when the work runs certified (Certify Geometry), sampled when it runs fast
    let certify = solidcraft_kernel::rigor::rigor() == solidcraft_kernel::rigor::Rigor::Certified;
    let fitted = lp
        .fit_arcs_within(solidcraft_kernel::PLANAR_FIT_TOL, certify)
        .filter(|p| !p.segs.is_empty() && p.is_line_arc())
        .ok_or_else(|| bad("sheet.flat_pattern", "outline could not be fitted to lines and arcs within tolerance"))?;
    Ok(loop_shape(&fitted))
}

fn flat_pattern(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sheet.flat_pattern";
    let summary = match p.get("summary") {
        None => false,
        Some(Value::Bool(summary)) => *summary,
        _ => return Err(bad(cmd, "`summary` must be a boolean")),
    };
    let sk = surfaces_named(s, str_(p, "body"), cmd)?;
    sk.flat_matches_body()?;
    at_design_rigor(s, || surface_flat_json_with_summary(&sk.shown(), summary))
}

/// `sheet.flat_pattern`'s reply for the sheet metal body `body` (else the last one): what the
/// command reports and a flat pattern view draws, one reader for both.
pub(crate) fn flat_reply(s: &Session, body: Option<&str>, cmd: &str) -> Result<Value> {
    let sk = surfaces_named(s, body, cmd)?;
    sk.flat_matches_body()?;
    at_design_rigor(s, || surface_flat_json(&sk))
}

/// The validated, shown exact sheet behind the flat reply, before display-only outline sampling.
pub(crate) fn flat_sheet(s: &Session, body: Option<&str>, cmd: &str) -> Result<solidcraft_doc::SurfaceSheet> {
    let sk = surfaces_named(s, body, cmd)?;
    sk.flat_matches_body()?;
    Ok(at_design_rigor(s, || sk.shown()))
}

/// The press-in hardware holes (#20112) [`flat_reply`] lists for the sheet metal body `body` (else the last
/// one), each as its feature and copy, in its order, without working out the rest of the flat (its outlines,
/// bends, pockets, perforations and beads), which a drawing view's panel asks for on every frame. Refused
/// when `flat_reply` is, and only then: its reply never fails once the body is read, as only the summary's
/// outline fits can fail. Its `hardware` is this same list of the shown sheet's [`hardware_copies`], each
/// written with its feature and copy as integers, which read back as they were; with none, it has no
/// `hardware`, which reads as none.
///
/// [`hardware_copies`]: solidcraft_doc::SurfaceSheet::hardware_copies
pub(crate) fn flat_hardware(s: &Session, body: Option<&str>, cmd: &str) -> Result<Vec<(u64, u32)>> {
    let st = s.model.state();
    let sk = sheet_named(&st, body, cmd)?;
    sk.flat_matches_body()?;
    Ok(at_design_rigor(s, || sk.shown().hardware_copies().into_iter().map(|(h, copy)| (h.feature, copy)).collect()))
}

/// Runs `f` at the rigor of `s`'s design ("Certify geometry", as the application follows it): the
/// flat outline's and the DXF's arc fits are proved when it is on and sampled when it is off.
pub(crate) fn at_design_rigor<R>(s: &Session, f: impl FnOnce() -> R) -> R {
    solidcraft_kernel::with_rigor(solidcraft_kernel::rigor::for_design(s.doc.certify_geometry), f)
}

/// How the flat DXF writes the curves that are neither lines nor circular arcs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DxfCurves {
    /// Exactly: an ellipse as ELLIPSE, Béziers (spline pieces, text outlines) and the other conics as SPLINE.
    #[default]
    Exact,
    /// As tangent arcs and lines within 0.001 mm, for machines that read only those.
    Arcs,
}

/// Where the letters that text cut through the sheet go in the flat DXF.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DxfText {
    /// Cut contours on layer TEXT: the sheet has holes in the shape of the letters.
    #[default]
    Cut,
    /// Single contours on layer ETCH: the sheet keeps its material there.
    Etch,
}

/// The units the flat-pattern DXF is written in (the geometry of the part is in millimetres).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DxfUnits {
    /// Millimetres: `$INSUNITS 4`, `$MEASUREMENT 1`.
    #[default]
    Millimetres,
    /// Inches: `$INSUNITS 1`, `$MEASUREMENT 0`.
    Inches,
}

impl DxfUnits {
    /// The header's `$INSUNITS` (DXF: 1 inches, 4 millimetres).
    pub fn insunits(self) -> i32 {
        match self {
            DxfUnits::Millimetres => 4,
            DxfUnits::Inches => 1,
        }
    }
    /// A length in millimetres in the drawing's units.
    pub fn scale(self) -> f64 {
        match self {
            DxfUnits::Millimetres => 1.0,
            DxfUnits::Inches => 1.0 / 25.4,
        }
    }
}

/// What `sheet.export_dxf` is asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DxfOptions {
    /// The units the drawing's coordinates are written in (the geometry is in millimetres).
    pub units: DxfUnits,
    pub curves: DxfCurves,
    pub text: DxfText,
    /// The height (mm) of the note beside each bend line, when it is to have one.
    pub bend_notes: Option<f64>,
    /// Leave the bend lines out (BEND_UP, BEND_DOWN), for a cutter that would cut them (#4314).
    pub no_bend_lines: bool,
    /// Leave the markings out (the letters on TEXT/ETCH and the bend notes), for a cutter that
    /// would etch them.
    pub no_markings: bool,
    /// Everything on layer 0 instead of a layer for each role (#4314).
    pub one_layer: bool,
    /// The height (mm) of the note beside each press-in hardware hole, on layer HARDWARE (#17752);
    /// none: no notes, the default, so a file for a shop has the sheet and its holes only. Only
    /// with layers by role, as the note has a layer of its own.
    pub hardware_notes: Option<f64>,
}

/// The layer of a role: its AutoCAD colour index (1 red, 2 yellow, 3 green, 4 cyan, 5 blue,
/// 6 magenta, 7 white or black, 8 grey) and, for the bend lines, a dashed line. The pocket layers
/// and PERFORATION are green.
fn dxf_layer(
    file: &mut solidcraft_io::DxfFile<solidcraft_io::DxfShape>,
    name: &str,
    one_layer: bool,
) -> solidcraft_io::Result<solidcraft_io::DxfLayerId> {
    use solidcraft_io::DxfLinetype;
    if one_layer {
        return Ok(file.default_layer());
    }
    let (color, linetype) = match name {
        "OUTLINE" => (7, DxfLinetype::Continuous),
        "CUT" => (4, DxfLinetype::Continuous),
        "TEXT" => (2, DxfLinetype::Continuous),
        "ETCH" => (6, DxfLinetype::Continuous),
        "BEND_UP" => (1, DxfLinetype::Dashed),
        "BEND_DOWN" => (5, DxfLinetype::Dashed),
        "BEND_NOTES" | "HARDWARE" => (8, DxfLinetype::Continuous),
        "FORM_UP" => (1, DxfLinetype::Dashed),
        "FORM_DOWN" => (5, DxfLinetype::Dashed),
        _ => (3, DxfLinetype::Continuous),
    };
    file.declare_layer(name, color, linetype, None)
}

/// The note beside a bend line, `B1 UP 90° R2.5` (number, direction, angle as `display` reads
/// it, inner radius): as high as `height`, centred half a height beside the middle of the line,
/// parallel to it and readable from below or from the right. The radius is in the drawing's units.
fn bend_note(b: &solidcraft_doc::sheet::BendInfo, height: f64, display: sheet::AngleDisplay, units: DxfUnits) -> solidcraft_io::DxfShape {
    let along = (b.end - b.start).normalized().unwrap_or(Vec2::X);
    let mut angle = along.angle().to_degrees();
    if angle > 90.0 + 1e-9 {
        angle -= 180.0;
    } else if angle <= -90.0 + 1e-9 {
        angle += 180.0;
    }
    let beside = Vec2::from_angle(angle.to_radians()).perp();
    let digits = match units {
        DxfUnits::Millimetres => 3,
        DxfUnits::Inches => 4,
    };
    solidcraft_io::DxfShape::Text {
        at: (b.start + b.end) * 0.5 + beside * (height * 0.5),
        height,
        angle_deg: angle,
        text: b.note(display, units.scale(), digits),
    }
}

/// The note beside a hardware hole: its thread, kind and a stud's or standoff's length, `M4 stud 10 mm`.
fn hardware_note(h: &solidcraft_doc::sheet::SheetHardware) -> String {
    let kind = h.kind.name().replace('_', " ");
    match h.length {
        Some(length) => format!("{} {kind} {} mm", h.thread, compact(length, 3)),
        None => format!("{} {kind}", h.thread),
    }
}

/// A DXF (AutoCAD 2000) of a sheet's flat pattern (#6748) on layers by role, in `o.units`:
/// OUTLINE (the outer contour of each piece), CUT (what is cut out inside it, and the loose pieces
/// of a cut), TEXT or ETCH (letters), BEND_UP and BEND_DOWN (dashed centre lines), BEND_NOTES
/// (when asked for), one layer per pocket depth, PERFORATION, ROLL, and FORM_UP and FORM_DOWN
/// (each formed bead's centreline and footprint, dashed). Inner contours are written before the
/// outline, so a program that follows the file's order cuts inside-out. Free-form curves as
/// `o.curves` says. A DXF profile writes it its own way: its layer, colour and linetype for each
/// role, and the roles it turns off left out.
fn surface_dxf(s: &Session, sk: &solidcraft_doc::SurfaceSheet, o: &DxfOptions, profile: Option<&solidcraft_io::DxfExportProfile>) -> Result<String> {
    at_design_rigor(s, || surface_dxf_at(s, sk, o, profile))
}

/// [`surface_dxf`] at the thread's rigor.
fn surface_dxf_at(
    s: &Session,
    sk: &solidcraft_doc::SurfaceSheet,
    o: &DxfOptions,
    profile: Option<&solidcraft_io::DxfExportProfile>,
) -> Result<String> {
    let sk = &sk.shown();
    let rule = s.doc.sheet_rule(Some(&sk.rule));
    let display = sheet::AngleDisplay::parse(&rule.angle_display).unwrap_or_default();
    let mut beads = Vec::with_capacity(sk.beads.len());
    for b in &sk.beads {
        let line = sk.bead_outline(b)?;
        // Where its note stands, when bend notes are asked for.
        let note = o.bend_notes.map(|height| sk.bead_note(b, height)).transpose()?;
        // Up out of the sheet's surface, the side the flat is drawn from.
        beads.push(FlatBead { a: line.start, b: line.end, footprint: line.footprint, up: !b.far, depth: b.depth, width: b.width, note });
    }
    let drawing = FlatDrawing {
        body: sk.body.clone(),
        regions: sk.regions.clone(),
        pockets: sk.pockets.clone(),
        letters: sheet::Letters::of(&sk.labels),
        perforation: sk.perforations.iter().flat_map(|p| sk.perforation_holes(p).into_iter().map(|c| (c, p.diameter / 2.0))).collect(),
        bends: sk.bend_infos(),
        rolls: sk.roll_lines.iter().map(|l| (l.start, l.end)).collect(),
        slits: sk.slits.iter().map(|[a, b]| (*a, *b)).collect(),
        hardware: sk.hardware_holes().into_iter().map(|h| (h.center, h.radius, hardware_note(h))).collect(),
        display,
        thickness: sk.thickness,
        beads,
    };
    drawing.dxf(o, profile)
}

/// What a flat pattern's DXF draws: the flat material, the pockets machined in it, which of its
/// loops are text, the perforation's holes, the bends, their notes' angles read as `display`, the
/// rolls' lines (where each starts and ends, and its middle), the cuts with no width (see
/// `SurfaceSheet::slits`), and the formed beads.
struct FlatDrawing {
    body: String,
    regions: Vec<cad_values::Region2>,
    pockets: Vec<solidcraft_doc::sheet::SheetPocket>,
    letters: sheet::Letters,
    perforation: Vec<(Vec2, f64)>,
    bends: Vec<solidcraft_doc::sheet::BendInfo>,
    rolls: Vec<(Vec2, Vec2)>,
    slits: Vec<(Vec2, Vec2)>,
    /// Each press-in hardware hole: its centre, radius and the note that names it (#17752).
    hardware: Vec<(Vec2, f64, String)>,
    display: sheet::AngleDisplay,
    thickness: f64,
    beads: Vec<FlatBead>,
}

/// A formed bead in the flat: its centreline from `a` to `b`, its footprint, whether it stands
/// up (toward the side the flat is drawn from), its depth and width, and where its note stands
/// (its anchor, and its angle in radians), when notes are asked for.
struct FlatBead {
    a: Vec2,
    b: Vec2,
    footprint: [Vec2; 4],
    up: bool,
    depth: f64,
    width: f64,
    note: Option<(Vec2, f64)>,
}

impl FlatDrawing {
    fn dxf(&self, o: &DxfOptions, profile: Option<&solidcraft_io::DxfExportProfile>) -> Result<String> {
        use solidcraft_io::{DxfFile, DxfPathStyle, DxfShape};
        let (regions, pockets, letters) = (&self.regions, &self.pockets, &self.letters);
        let pocket_layer = |p: &solidcraft_doc::sheet::SheetPocket| {
            let side = if p.z0 == 0.0 {
                "BOTTOM"
            } else if p.z1 == self.thickness {
                "TOP"
            } else {
                "INTERNAL"
            };
            let (suffix, z0, z1) = match o.units {
                DxfUnits::Millimetres => ("MM", p.z0, p.z1),
                DxfUnits::Inches => ("IN", p.z0 * o.units.scale(), p.z1 * o.units.scale()),
            };
            format!("POCKET_{side}_Z{z0:.6}_TO_{z1:.6}_{suffix}")
        };
        // A piece inside another piece's hole (a letter's counter, the middle of a ring cut) is no
        // outline of the sheet but a loose piece the cut leaves.
        let nested: Vec<bool> = regions
            .iter()
            .enumerate()
            .map(|(j, r)| {
                let probe = r.outer.segs.first().map(cad_values::Seg2::mid);
                probe.is_some_and(|p| regions.iter().enumerate().any(|(i, other)| i != j && other.outer.contains(p)))
            })
            .collect();
        // The loops, in the order they are written: inner contours, markings, pockets, the outline.
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        enum Pass {
            Cut,
            Etch,
            Pocket,
            Outline,
        }
        let mut loops: Vec<(Pass, &_, String)> = Vec::new();
        for (j, r) in regions.iter().enumerate() {
            for (k, lp) in std::iter::once(&r.outer).chain(&r.holes).enumerate() {
                // A letter's cut contour is a marking; a piece whose outer contour is the sheet's own
                // outline stays.
                let (pass, layer) = if k == 0 && !nested.get(j).copied().unwrap_or(false) {
                    (Pass::Outline, "OUTLINE")
                } else if letters.is_letter(lp) {
                    match o.text {
                        DxfText::Cut => (Pass::Cut, "TEXT"),
                        DxfText::Etch => (Pass::Etch, "ETCH"),
                    }
                } else {
                    (Pass::Cut, "CUT")
                };
                if o.no_markings && (layer == "TEXT" || layer == "ETCH") {
                    continue;
                }
                loops.push((pass, lp, layer.to_string()));
            }
        }
        for p in pockets {
            let layer = pocket_layer(p);
            for lp in std::iter::once(&p.region.outer).chain(&p.region.holes) {
                // Text machined to a depth is a marking, whatever its depth.
                if o.no_markings && letters.is_letter(lp) {
                    continue;
                }
                if letters.is_letter(lp) {
                    loops.push((Pass::Etch, lp, "ETCH".to_string()));
                } else {
                    loops.push((Pass::Pocket, lp, layer.clone()));
                }
            }
        }
        loops.sort_by_key(|(pass, ..)| *pass);
        // Slits (two lines each) and rolls (one line each) are planned like bends: at most two
        // entities and a bend's few values apiece.
        // A bead's five lines and its note fit in four bends' allowance.
        let lines = self
            .bends
            .len()
            .saturating_add(self.rolls.len())
            .saturating_add(self.slits.len().saturating_mul(2))
            .saturating_add(self.hardware.len())
            .saturating_add(self.beads.len().saturating_mul(4));
        let mut file = DxfFile::for_flat_pattern_export_units(loops.len(), lines, self.perforation.len(), o.units.insunits())?;
        if !o.one_layer {
            // These four baseline roles exist even without matching geometry. The
            // compatibility writer keeps their historical sorted table order.
            for name in ["BEND_DOWN", "BEND_UP", "CUT", "OUTLINE"] {
                dxf_layer(&mut file, name, false)?;
            }
        }
        // In the file's units: every length scaled before it is written; the notes' text and the
        // layers' names read in those units.
        let k = o.units.scale();
        let push = |file: &mut DxfFile<DxfShape>, layer: solidcraft_io::DxfLayerId, shape: DxfShape| -> Result<()> {
            file.push(layer, shape.scaled(k), None)?;
            Ok(())
        };
        for (i, (_, h, layer)) in loops.into_iter().enumerate() {
            let style = match o.curves {
                DxfCurves::Exact => DxfPathStyle::Exact,
                DxfCurves::Arcs => DxfPathStyle::Arcs { tolerance_mm: solidcraft_kernel::PLANAR_FIT_TOL },
            };
            let shapes = flat_loop_shapes(h, style)
                .map_err(|e| EngineError::Other(format!("flat-pattern body {:?}, layer {layer:?}, contour {}: {e}", self.body, i + 1)))?;
            if !shapes.is_empty() {
                let layer = dxf_layer(&mut file, &layer, o.one_layer)?;
                for shape in shapes {
                    push(&mut file, layer, shape)?;
                }
            }
        }
        // Each cut with no width is cut with the outline, on its layer: out along it and
        // back, as the outline would run round a cut with no width.
        for (a, b) in &self.slits {
            let layer = dxf_layer(&mut file, "OUTLINE", o.one_layer)?;
            push(&mut file, layer, DxfShape::Line(*a, *b))?;
            push(&mut file, layer, DxfShape::Line(*b, *a))?;
        }
        for b in &self.bends {
            if !o.no_bend_lines {
                let layer = dxf_layer(&mut file, if b.up { "BEND_UP" } else { "BEND_DOWN" }, o.one_layer)?;
                push(&mut file, layer, DxfShape::Line(b.start, b.end))?;
            }
            if let Some(height) = o.bend_notes
                && !o.no_markings
            {
                let layer = dxf_layer(&mut file, "BEND_NOTES", o.one_layer)?;
                push(&mut file, layer, bend_note(b, height, self.display, o.units))?;
            }
        }
        if !self.perforation.is_empty() {
            let layer = dxf_layer(&mut file, "PERFORATION", o.one_layer)?;
            for (c, r) in &self.perforation {
                push(&mut file, layer, DxfShape::Circle { c: *c, r: *r })?;
            }
        }
        // The hardware's notes, each beside its hole on layer HARDWARE, as a bend's note is.
        if let Some(height) = o.hardware_notes {
            for (c, r, text) in &self.hardware {
                let layer = dxf_layer(&mut file, "HARDWARE", o.one_layer)?;
                let at = solidcraft_kernel::affine::note_beside((*c, *r), height);
                push(&mut file, layer, DxfShape::Text { at, height, angle_deg: 0.0, text: text.clone() })?;
            }
        }
        // Formed beads: the centreline and the footprint, dashed, and a note `BEAD UP D2 W10`.
        for b in &self.beads {
            let layer = dxf_layer(&mut file, if b.up { "FORM_UP" } else { "FORM_DOWN" }, o.one_layer)?;
            push(&mut file, layer, DxfShape::Line(b.a, b.b))?;
            for (i, corner) in b.footprint.iter().enumerate() {
                let next = b.footprint.get((i + 1) % 4).copied().unwrap_or(*corner);
                push(&mut file, layer, DxfShape::Line(*corner, next))?;
            }
            if let (Some(height), Some((at, angle))) = (o.bend_notes, b.note) {
                // Depth and width in the file's units, as a bend note's radius.
                let digits = match o.units {
                    DxfUnits::Millimetres => 3,
                    DxfUnits::Inches => 4,
                };
                let text = format!(
                    "BEAD {} D{} W{}",
                    if b.up { "UP" } else { "DOWN" },
                    compact(b.depth * o.units.scale(), digits),
                    compact(b.width * o.units.scale(), digits)
                );
                let notes = dxf_layer(&mut file, "BEND_NOTES", o.one_layer)?;
                push(&mut file, notes, DxfShape::Text { at, height, angle_deg: angle.to_degrees(), text })?;
            }
        }
        // A roll's lines on a layer of their own, so that a reader of the bend layers doesn't
        // take a roll for bends.
        if !o.no_bend_lines && !self.rolls.is_empty() {
            let layer = dxf_layer(&mut file, "ROLL", o.one_layer)?;
            for (a, b) in &self.rolls {
                push(&mut file, layer, DxfShape::Line(*a, *b))?;
            }
        }
        // The drawing is made on the standard layers either way; a profile restyles it as it is
        // written.
        Ok(match profile {
            None => solidcraft_io::write_dxf_file(&file)?,
            Some(profile) => solidcraft_io::write_dxf_file_as(&file, profile)?,
        })
    }
}

/// A DXF export's `units`: millimetres or inches, in any case.
pub(crate) fn dxf_units(t: &str) -> Option<DxfUnits> {
    match t.to_ascii_lowercase().as_str() {
        "mm" => Some(DxfUnits::Millimetres),
        "inches" => Some(DxfUnits::Inches),
        _ => None,
    }
}

/// A DXF export's `curves`: exact or arcs, in any case.
pub(crate) fn dxf_curves(t: &str) -> Option<DxfCurves> {
    match t.to_ascii_lowercase().as_str() {
        "exact" => Some(DxfCurves::Exact),
        "arcs" => Some(DxfCurves::Arcs),
        _ => None,
    }
}

/// Where a DXF export puts the letters text cut through the sheet: its `text` is cut or etch, in
/// any case.
pub(crate) fn dxf_text(t: &str) -> Option<DxfText> {
    match t.to_ascii_lowercase().as_str() {
        "cut" => Some(DxfText::Cut),
        "etch" => Some(DxfText::Etch),
        _ => None,
    }
}

/// A DXF export's `layers`: false for a layer for each role, true for everything on layer 0, in
/// any case.
pub(crate) fn dxf_layers(t: &str) -> Option<bool> {
    match t.to_ascii_lowercase().as_str() {
        "roles" => Some(false),
        "single" => Some(true),
        _ => None,
    }
}

/// A DXF export's `note_height`: how high a bend note's letters are, in mm, 0.1 to 100.
pub(crate) fn dxf_note_height(mm: f64) -> Option<f64> {
    (0.1..=100.0).contains(&mm).then_some(mm)
}

/// What a `sheet.export_dxf` call asks for; a value it cannot use is refused.
fn dxf_options(p: &Value, cmd: &str) -> Result<DxfOptions> {
    let units = match str_(p, "units") {
        None => DxfUnits::Millimetres,
        Some(v) => dxf_units(v).ok_or_else(|| bad(cmd, "`units` must be mm or inches"))?,
    };
    let curves = match str_(p, "curves") {
        None => DxfCurves::Exact,
        Some(v) => dxf_curves(v).ok_or_else(|| bad(cmd, "`curves` must be exact or arcs"))?,
    };
    let text = match p.get("text").filter(|v| !v.is_null()) {
        None => DxfText::Cut,
        Some(v) => v.as_str().and_then(dxf_text).ok_or_else(|| bad(cmd, "`text` must be cut or etch"))?,
    };
    let height = match p.get("note_height").filter(|v| !v.is_null()) {
        None => 3.0,
        Some(v) => v.as_f64().and_then(dxf_note_height).ok_or_else(|| bad(cmd, "`note_height` must be a number of mm from 0.1 to 100"))?,
    };
    let bend_notes = match p.get("bend_notes").filter(|v| !v.is_null()) {
        None | Some(Value::Bool(false)) => None,
        Some(Value::Bool(true)) => Some(height),
        Some(_) => return Err(bad(cmd, "`bend_notes` must be true or false")),
    };
    let no_bend_lines = match p.get("bend_lines").filter(|v| !v.is_null()) {
        None | Some(Value::Bool(true)) => false,
        Some(Value::Bool(false)) => true,
        Some(_) => return Err(bad(cmd, "`bend_lines` must be true or false")),
    };
    let no_markings = match p.get("markings").filter(|v| !v.is_null()) {
        None | Some(Value::Bool(true)) => false,
        Some(Value::Bool(false)) => true,
        Some(_) => return Err(bad(cmd, "`markings` must be true or false")),
    };
    let one_layer = match p.get("layers").filter(|v| !v.is_null()) {
        None => false,
        Some(v) => v.as_str().and_then(dxf_layers).ok_or_else(|| bad(cmd, "`layers` must be roles or single"))?,
    };
    // Press-in hardware is noted beside its hole only when asked, and on a layer of its own: with
    // the layers by role.
    let hardware_notes = match p.get("hardware_notes").filter(|v| !v.is_null()) {
        None | Some(Value::Bool(false)) => None,
        Some(Value::Bool(true)) => (!one_layer).then_some(height),
        Some(_) => return Err(bad(cmd, "`hardware_notes` must be true or false")),
    };
    Ok(DxfOptions { units, curves, text, bend_notes, no_bend_lines, no_markings, one_layer, hardware_notes })
}

/// A `sheet.export_dxf` call's `profile`: a profile file's path, or the profile itself as an
/// object (`docs/formats/dxf-profiles.md`). A profile that cannot be read or used as it stands is
/// refused, and so is one together with `layers: single`, which has no layers to style.
fn dxf_profile(p: &Value, cmd: &str, options: &DxfOptions) -> Result<Option<solidcraft_io::DxfExportProfile>> {
    use solidcraft_io::DxfExportProfile;
    let profile = match p.get("profile").filter(|v| !v.is_null()) {
        None => return Ok(None),
        Some(Value::String(path)) if !path.trim().is_empty() => {
            let bytes =
                solidcraft_io::vfs::read(path, solidcraft_io::MAX_DXF_PROFILE_BYTES).map_err(|e| bad(cmd, format!("`profile` {path}: {e}")))?;
            DxfExportProfile::read(&bytes).map_err(|e| bad(cmd, format!("`profile` {path}: {e}")))?
        }
        Some(given @ Value::Object(_)) => DxfExportProfile::from_json(given).map_err(|e| bad(cmd, format!("`profile`: {e}")))?,
        Some(_) => return Err(bad(cmd, "`profile` must be a DXF profile file's path or a profile object")),
    };
    if options.one_layer {
        return Err(bad(cmd, "`layers: single` writes everything on layer 0 and a `profile` gives each role its layer: use one of them"));
    }
    Ok(Some(profile))
}

/// Most bytes a file name may have on the file systems the app writes to.
const FILE_NAME_BYTES: usize = 255;

/// `text` cut to at most `max` bytes, between characters.
fn cut_at_boundary(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or_default()
}

/// The files of an export of every sheet body: `path` with `-<body>` before its extension
/// (`.dxf` when it has none). Characters a file name cannot hold become `_`, and a name another
/// body's file already has (in any case, or in another Unicode form of the same letters, as a
/// disk that ignores both sees it) gets `_2`, `_3`…. A body's name is cut only where the whole file
/// name would pass [`FILE_NAME_BYTES`]; `None` when `path`'s own name leaves no room for one.
fn body_paths(path: &str, bodies: &[String]) -> Option<Vec<String>> {
    let p = std::path::Path::new(path);
    let stem = p.file_stem().map_or_else(|| "flat".to_string(), |s| s.to_string_lossy().to_string());
    let ext = p.extension().map_or_else(|| "dxf".to_string(), |e| e.to_string_lossy().to_string());
    let room = FILE_NAME_BYTES.saturating_sub(stem.len() + ext.len() + "-.".len());
    let mut taken: Vec<String> = Vec::new();
    bodies
        .iter()
        .map(|body| {
            let clean: String = body.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { '_' } else { c }).collect();
            let clean = clean.trim().trim_end_matches(['.', ' ']);
            let base = if clean.is_empty() { "body" } else { clean };
            let mut n = 1;
            loop {
                let number = if n == 1 { String::new() } else { format!("_{n}") };
                let kept = cut_at_boundary(base, room.checked_sub(number.len())?).trim_end_matches(['.', ' ']);
                if kept.is_empty() {
                    return None;
                }
                let name = format!("{kept}{number}");
                let key = solidcraft_io::vfs::name_key(&name);
                if !taken.contains(&key) {
                    taken.push(key);
                    return Some(p.with_file_name(format!("{stem}-{name}.{ext}")).to_string_lossy().to_string());
                }
                n += 1;
            }
        })
        .collect()
}

fn export_dxf(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sheet.export_dxf";
    let options = dxf_options(p, cmd)?;
    let profile = dxf_profile(p, cmd, &options)?;
    let per_body = match p.get("per_body").filter(|v| !v.is_null()) {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`per_body` must be true or false")),
    };
    let path = str_(p, "path").filter(|x| !x.trim().is_empty());
    if per_body {
        if p.get("body").is_some_and(|b| !b.is_null()) {
            return Err(bad(cmd, "`per_body` writes every sheet body: leave `body` out"));
        }
        let st = s.model.state();
        if st.surface_sheets.is_empty() {
            return Err(no_sheet_body(cmd));
        }
        // Every file is made before the first is written: (body, text, bends).
        let mut made: Vec<(String, String, usize)> = Vec::new();
        for sk in &st.surface_sheets {
            sk.flat_matches_body()?;
            made.push((sk.body.clone(), surface_dxf(s, sk, &options, profile.as_ref())?, sk.bends.len()));
        }
        let names: Vec<String> = made.iter().map(|(body, ..)| body.clone()).collect();
        let paths = path
            .map(|path| {
                body_paths(path, &names)
                    .ok_or_else(|| bad(cmd, "`path`'s file name is too long to add the bodies' names to: a file name holds 255 bytes"))
            })
            .transpose()?;
        let mut files = Vec::new();
        for (i, (body, text, bends)) in made.iter().enumerate() {
            if let Some(file) = paths.as_ref().and_then(|paths| paths.get(i)) {
                if let Err(e) = solidcraft_io::vfs::write(file, text.as_bytes()) {
                    // Files before this one are new, those after it are as they were: say which.
                    let before = files.iter().filter_map(|f: &DxfFile| f.path.clone()).collect::<Vec<_>>();
                    let before = if before.is_empty() { "none".to_string() } else { before.join(", ") };
                    return Err(EngineError::Other(format!("{file}: {e} (the later bodies' files are not written; written before it: {before})")));
                }
                files.push(DxfFile { body: body.clone(), path: Some(file.clone()), dxf: None, bends: *bends });
            } else {
                files.push(DxfFile { body: body.clone(), path: None, dxf: Some(text.clone()), bends: *bends });
            }
        }
        return serde_json::to_value(ExportDxfResult::Files { files, param_warnings: Vec::new() }).map_err(|e| EngineError::Other(e.to_string()));
    }
    let sk = surfaces_of(s, p, cmd)?;
    sk.flat_matches_body()?;
    let text = surface_dxf(s, &sk, &options, profile.as_ref())?;
    let bends = sk.bends.len();
    let reply = if let Some(path) = path {
        solidcraft_io::vfs::write(path, text.as_bytes()).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
        ExportDxfResult::Written { path: path.to_string(), bends, param_warnings: Vec::new() }
    } else {
        ExportDxfResult::Text { dxf: text, bends, param_warnings: Vec::new() }
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// A bend table's `format`: csv or json, in any case.
pub(crate) fn bend_table_format(t: &str) -> Option<BendTableFormat> {
    match t.to_ascii_lowercase().as_str() {
        "csv" => Some(BendTableFormat::Csv),
        "json" => Some(BendTableFormat::Json),
        _ => None,
    }
}

fn export_bend_table(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sheet.export_bend_table";
    let format = str_(p, "format").map_or(Some(BendTableFormat::Csv), bend_table_format).ok_or_else(|| bad(cmd, "`format` must be csv or json"))?;
    let sk = surfaces_of(s, p, cmd)?;
    sk.flat_matches_body()?;
    let bends = sk.shown().bend_infos();
    let text = if format == BendTableFormat::Json {
        serde_json::to_string_pretty(&surface_flat_json(&sk)?).map_err(|e| EngineError::Other(e.to_string()))?
    } else {
        // Always quote text fields: body/rule names may include commas, quotes or newlines, or start
        // as a spreadsheet formula does.
        let quote = solidcraft_doc::csv::quoted;
        let mut csv =
            "body,rule,thickness_mm,k_factor,bend,angle_deg,direction,radius_mm,allowance_mm,length_mm,start_x_mm,start_y_mm,end_x_mm,end_y_mm,included_angle_deg\r\n"
                .to_string();
        for b in &bends {
            csv.push_str(&format!(
                "{},{},{:.9},{:.9},{},{:.9},{},{:.9},{:.9},{:.9},{:.9},{:.9},{:.9},{:.9},{:.9}\r\n",
                quote(&sk.body),
                quote(&sk.rule),
                sk.thickness,
                b.k_factor.unwrap_or(sk.k_factor),
                b.index,
                b.angle_deg,
                if b.up { "up" } else { "down" },
                b.radius,
                b.allowance,
                b.length,
                b.start.x,
                b.start.y,
                b.end.x,
                b.end.y,
                b.included_angle_deg()
            ));
        }
        csv
    };
    let reply = if let Some(path) = str_(p, "path").filter(|x| !x.trim().is_empty()) {
        solidcraft_io::vfs::write(path, text.as_bytes()).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
        BendTableResult::Written { path: path.to_string(), format, bends: bends.len(), param_warnings: Vec::new() }
    } else {
        BendTableResult::Text { format, text, bends: bends.len(), param_warnings: Vec::new() }
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

#[cfg(test)]
#[path = "sheet_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "sheet_convert_tests.rs"]
mod convert_tests;

#[cfg(test)]
#[path = "sheet_dxf_tests.rs"]
mod dxf_tests;
