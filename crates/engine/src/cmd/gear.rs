//! The Gear Generator: `gear.create` builds a gear set (from `solidcraft_gear`'s plan) out of
//! ordinary sketches and features, grouped in the timeline as one undo step; `gear.calculate`
//! only works out its numbers and warnings.
//!
//! A set stays editable: `gear.create` keeps what it was asked for and which sketches and
//! features it made with the design (as plugin data, `gear-generator/sets/<folder id>.json`:
//! saved with the file and undone with the command), `gear.inspect` gives that back, and
//! `gear.update` regenerates the set from changed parameters. Where the new set has the same
//! bodies and steps, the update happens in place: each sketch's outline is redrawn (its curves
//! keeping their ids as far as there are as many), each sketch's plane is moved, and each
//! feature is redefined, so feature ids and names, body names and the faces named after the
//! sketch curves all stay, and what was built on the gear keeps its references. Where the
//! structure changed (another type, a hub or bore added, another planet count) the set's
//! features are deleted and made again under the same body names, in the same folder and at the
//! same place in the history; the reply says which features outside the set fail afterwards.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use solidcraft_doc::{Document, Expr, FeatureKind, PlaneRef};
use solidcraft_gear::axes::{self, Axis, Drive, Relation, Solved};
use solidcraft_gear::clearance::{BearingSize, Clearance, Seat};
use solidcraft_gear::drivetrain;
use solidcraft_gear::geom::{Outline, Region, Seg};
use solidcraft_gear::hub::{Bore, BoreKind, Chamfer, Hardware, Shaft, ShaftEnd};
use solidcraft_gear::involute::BasicRack;
use solidcraft_gear::plan::{Body, Fact, Frame, Kind, Op, Plan, Spec, Step, Unit, solid};
use solidcraft_gear::sketch_rules;
use solidcraft_geom::PlaneGeom as _;
use solidcraft_io::Geom2;
use solidcraft_kernel::api::record::{Vec2, Vec3};
use solidcraft_sketch::Analysis;

use super::CommandSpec;
use super::sketch::{Left, edit_solved};
use super::sketch_import::add_geometry;
use crate::params::bad;
use crate::schema::gear::{
    BearingSizeParams, BeltProfile, BoreParams, BoreType, ChainSize, ChamferParams, ClearanceBearing, ClearanceParams, ClearanceSeat, DiffDrive,
    DiffMount, DiffPartsParams, DiffStyle, DifferentialGoalParams, DifferentialParams, GearAxesResult, GearAxis, GearAxisLine, GearBevelPlanetMode,
    GearBroken, GearCandidate, GearContact, GearFact, GearFrame, GearInspectParams, GearInspectResult, GearMaterial, GearMember, GearOutline,
    GearParams, GearRatioParams, GearRatioResult, GearRelation, GearResult, GearSelection, GearSet, GearShaftInfo, GearSketchParams,
    GearSketchResult, GearType, HardwareParams, PlacementParams, RackStandard, SeatAlongParams, SeatPointParams, ShaftEndType, ShaftParams,
    SpiralHand, SplineStandardParam,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};
use solidcraft_gear::plan::SplineStandard;
use solidcraft_gear::strength::Material;

const GEAR_CONTRACT: TypedContract<GearParams> = TypedContract::new();
const INSPECT_CONTRACT: TypedContract<GearInspectParams> = TypedContract::new();
const SKETCH_CONTRACT: TypedContract<GearSketchParams> = TypedContract::new();
const RATIO_CONTRACT: TypedContract<GearRatioParams> = TypedContract::new();

#[path = "gear_items.rs"]
mod items;
#[path = "gear_sketch.rs"]
mod sketch_link;
pub use sketch_link::follow_sketches;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("gear.create", "Gear Generator", crate::checked!("gear.create", create))
        .at("SOLID", "CREATE")
        .icon("gear_generator")
        .contract(&GEAR_CONTRACT)
        .output(output_schema_for::<GearResult>)
        .params(
            "type?: spur|helical|herringbone|internal|rack|pair|planetary|bevel|spiral_bevel|hypoid|crossed_helical|worm|cycloidal|cycloidal_drive|sprocket|pulley|spline|face_gear|elliptical|bevel_planetary|differential; \
             module? (mm) | diametral_pitch?; teeth?, teeth2? (mate or planet), ring_teeth?, planets?; pressure_angle?, helix_angle? (deg, sign = hand); \
             profile_shift?, profile_shift2?; rack?: iso53_a|iso53_b|iso53_c|iso53_d|agma_full_depth|stub|print_fdm, addendum?, dedendum?, root_radius? (coefficients); \
             backlash? (mm); face_width?; center_distance? (pair: gear 2's shift reaches it); shaft_angle?, spiral_angle? (deg); offset?, ring_diameter? (hypoid, mm), hand?: left|right (hypoid pinion); \
             starts?, worm_diameter?, worm_length? (worm); rim?; rack_teeth?, rack_height?, rack_pinion? (rack plus a matching spur pinion); pins?, pin_circle?, pin_diameter?, eccentricity? (cycloidal drive); \
             bore?, bore2?: {type?: round|keyway|d_flat|hex|square|none, diameter, key_width?, key_depth?, flat?}; hub_diameter?, hub_length?; holes?, hole_diameter?; \
             sprocket: chain?: 04b|05b|06b|08b|10b|12b|16b|20b|24b|ansi25|ansi35|ansi40|ansi50|ansi60|ansi80|ansi100|ansi120|custom (chain_pitch?, roller_diameter?, roller_width?, strand_pitch?), \
             strands? (1…4), side_chamfer?; teeth2 > 0 and center_distance? for a pair (even links); pulley: belt?: gt2_2|gt2_3|gt2_5|htd_3m|htd_5m|htd_8m|t2_5|t5|t10|mxl|xl, \
             flanges?, face_width = belt width; spline: spline_standard?: din5480|ansi_b92, spline_diameter? (DIN reference Ø; default module × (teeth + 1.1)), fillet_root?, backlash = flank clearance, face_width = length; \
             face_gear: teeth (pinion), teeth2 (face gear), inner_diameter? (default: the undercut limit), face_width = tooth length; elliptical: ellipse_eccentricity? (0…0.7), teeth on each gear; \
             differential: differential?: {style?: open|biased|torsen_b|torsen_a, module?, side_teeth?, side_teeth2?, pinion_teeth?, pinions?, face_width?, spiral_angle?, helix_angle?, pressure_angle?, backlash?, friction?, \
             axle_diameter?, pin_diameter?, wall?, washer?, clearance?, bearing? (30207, 32008, 6006...), windows?, drive?: none|spiral_bevel|bevel|hypoid|helical, mount?: bolted|integral, ring_teeth?, drive_pinion_teeth?, \
             drive_module?, drive_face_width?, drive_spiral_angle?, drive_helix_angle?, drive_offset?, drive_position?, ring_bolts? (default false), bolts?, bolt_diameter?, keep_out? (the housing's keep-out body), parts?: {side_a?, side_b?, pinions?, which_pinions?: [n, ...], pins?, case?, ring?, drive_pinion?} (each built unless false; designed whole either way)} \
             or differential_goal?: {style?, drive?, mount?, axle_diameter?, ring_diameter?, ratio?, torque?, pinions?, bias?} (Simple mode: the solver picks teeth and modules); \
             only?: 1|2|3 (one member; differential: 1 the gears, 2 the case, 3 the drive); origin?: [x,y,z]; coupon?: bool, coupon_teeth? (pair, planetary: a print test coupon instead of the set); name?. Axis-first: axis1?, axis2?: X|Y|Z | construction axis name | {origin?, dir} | {edge|face: [x,y,z]} | \
             {sketch, curve} | {sketch, point} (a sketch point: the shaft through it normal to the sketch) (the shafts: the set is sized and placed on them, type? defaults to what fits, module/teeth/teeth2/starts not given are chosen), \
             Drawn in one sketch: sketch?: id|name (circles = pitch circles, lines = shafts; type = the mode or what the drawing looks like), picks?: [point/curve ids per slot, origin point first], sketch_turn?: [x°, y°, normal°] about the origin point, \
             Selected: selection?: [{sketch, point|curve} | {edge: [x,y,z]} | {face: [x,y,z]} | {axis}, role?: shaft|bearing, pitch_diameter?, teeth?, along? (mm along the shaft), bearing? (\"608\"...)] \
             (shafts in order: one a gear on it, two the set their lie implies, three or more parallel a gear train; a circle is a shaft with its pitch Ø; bearings are keep-out seats, with assembly bearing bodies), \
             Items (a drivetrain, one Gears feature): items?: [{id?, type: spur|helical|herringbone|internal|rack|compound|planetary|bevel|spiral_bevel|hypoid|worm|crossed_helical|shaft, \
             components: [{sketch, curve|point} | {edge|face: [x,y,z]} | {axis}, slot?] (kept by id: the set follows its sketches), gears?: [{gear?, size_by?: module|teeth, module?, teeth?, \
             face?: {preset?, a, b}, helix_angle?, hand?, herringbone?, profile_shift?: number|\"auto\", bore?: \"auto\"|null|Ø, hub?: {diameter, length_a, length_b}}], module_block?, rim?, starts?, \
             throated?, bevel_style?, spiral_angle?, back_height?, diameter?, keyway?, planets?, carrier?}], links?: [{a: {item, gear}, b: {item, gear}, kind: mesh|shaft}] (none: as the \
             drawing suggests), module_blocks?: [{id, name?, module?, members?, tooth_chamfer?, pressure_angle?, helix_angle?, herringbone?, face_width?, backlash?, shaft_diameter?, shaft?: make|bore|none (helix_angle: helical teeth on its gears on Auto, V teeth with herringbone, a straight bevel pair's spiral (chevron); a block: its settings go on every member gear that gives none; shaft make (default): a shaft of shaft_diameter along each of their axes, one body with its gears, no bore; bore: each gear bored to it, no shaft)}], drive?: {item, gear, rpm?, torque?}, keep_out_gap? → also gears: [{item, gear, teeth, module, pitch_d, ratio?, rpm?, torque?, \
             contact_ratio?, warnings, body?}], links: [{a, b, kind, ratio?, error?, hint?}], suggestions: [{a, b, kind, why}], error?; bodies named by item and gear (Gear A·1), \
             which keep their components and joints through sketch edits and updates; \
             ratio? (teeth2 ÷ teeth), cone_distance? (bevels, mm), flip1?, flip2?, swap_axes?, along? (mm along axis1); placement?: {origin, x, z}; \
             strength rating: torque? (N·m) | power? (kW), speed? (rpm) on the driver, \
             material?, material2?, material3?: steel_normalized|steel_through_hardened|steel_case_hardened|steel_nitrided|cast_iron|bronze|pom|pa66|pla|petg, \
             application_factor?, life_hours?, accuracy_grade? (5..12); tooth tuning: tip_round? (modules), xy_compensation?, elephant_foot?, elephant_foot_height?, nozzle? (mm), \
             clearance? (c*), tip_shortening?, tip_diameter?, tip_diameter2?, tip_relief?, tip_relief_height?, crowning?, backlash2?, face_width2?, face_offset2? (pair: gear 2's face and mid-plane offset; bevels: gear 2's or the planets' face width and heel offset in from the cone distance; hypoid: the pinion's face width and its offset towards the heel, face_width being the ring gear's); \
             tooth_chamfer_front?, tooth_chamfer_back?: {size, angle?}; bore_chamfer?, hub_chamfer?; shaft_front?, shaft_back?, shaft2_front?, shaft2_back?: \
             {diameter, length, step_diameter?, step_length?, end?: plain|d_flat|keyway|hex|cross|centre_hole, end_length?, end_size?, chamfer?}; \
             hardware?, hardware2?: {set_screw?, set_screws?, nut_width?, nut_thickness?, insert_diameter?, insert_depth?, clamp_slit?, clamp_screw?, bearing?: name (608, 625, 6001, MR105, ...), \
             bearing_od?, bearing_width?, bearing_fit?}; tooth_curves?: fitted (default) | equations (spur, helical, herringbone, internal, pair, planetary, rack: \
             one tooth of equation curves from the gear formulas, involute flank and trochoid root fillet, with tip and root arcs, repeated by a circular \
             pattern; tooth tuning that has no formula (tip relief, tip rounding, elephant foot, crowning) stays fitted), parametric?: bool (with equations: \
             design parameters <prefix>_module, _teeth, _teeth2, _teeth3, _pressure_angle, _helix, _shift, _backlash, _face_width and derived radii drive the \
             formulas, pattern counts and tooth extrusions: editing one regenerates the teeth; a pair's gear 2 and the planets follow too, at the working centre \
             distance <prefix>_mesh_cd and turned to mesh, and so does a clearance body's tip envelope and face length; hub, bore, shaft and seat sizes keep their \
             numbers until gear.update, which reads the parameters back; made fitted again, the set deletes the parameters it made that nothing else uses), \
             parameter_prefix? (default from the name); clearance_body?: {radial? (mm, default 0.5), axial? (0.5), shaft_extension? (past each gear, default 2 × face_width), \
             ring_as_housing? (default true: an internal ring or pin ring is part of the housing and left out), bearing?: name (608, 6001, 6902, MR105, ...) | {od, width, bore?}, \
             bearing_fit? (on the diameter), seats?: [{member: 1|2|..., along: mm from the middle of its teeth} | {point: [x,y,z]} (onto the nearest member's axis)], \
             travel? (rack: its slide, default its length)} (one more body, \"<name> clearance\": every member's swept tooth envelope, shafts and bearing seats \
             in one solid, to cut a housing with; facts: envelope sizes, the bearing; warnings: seats past a shaft or on the teeth, bearing bore ≠ shaft);              assembly?: bool (a complete assembly package: each gear a component of its own, a revolute joint per gear on its shaft (a slider for a rack,              held members such as a cycloidal drive's pin ring grounded), a joint.gear / joint.rack_pinion motion link per mesh with the set's ratio and              direction (a chain or belt turns both wheels the same way, a worm drives its wheel by starts/teeth, a spline's hub is rigid on its shaft), so              joint.drive on one gear turns the others; with clearance_body the keep-out body too, as a grounded see-through component \"<name> keep-out\";              all in the set's undo step and folder; gear.update keeps them in place: same components, joints moved onto the new shafts, links given the new ratios, user joints to them kept). Returns bodies (and clearance: the clearance body's name;              assembly: {members: [{body, component, occurrence, joint?, grounded}], keep_out?, joints, links}), group, facts (diameters, ratio, centre distance, contact ratio, span and over-pins \
             measurements; with a load: forces, stresses, safety factors SF and SH) and warnings (undercut, pointed teeth, low contact ratio, interference, SF < 1.4, SH < 1)",
        ),
    CommandSpec::new("gear.calculate", "Gear Calculator", crate::checked!("gear.calculate", calculate))
        .icon("gear_generator")
        .noundo()
        .read_only()
        .contract(&GEAR_CONTRACT)
        .output(output_schema_for::<GearResult>)
        .params("the same as gear.create; builds nothing: returns the facts and warnings gear.create would, and params (the set as explicit gear.create parameters)"),
    CommandSpec::new("gear.from_axes", "Gears From Axes", crate::checked!("gear.from_axes", from_axes))
        .icon("gear_generator")
        .noundo()
        .read_only()
        .contract(&GEAR_CONTRACT)
        .output(output_schema_for::<GearAxesResult>)
        .params(
            "axis1, axis2? and the rest as gear.create; builds nothing: returns how the axes lie (relation: parallel with distance, intersecting with angle and apex, \
             skew with angle and offset), candidates (every type: fits, natural, reason), the type solved, params (the solved set as explicit gear.create \
             parameters with its placement), derived (which the axes decided), frames (where gear 1 and gear 2 turn), facts, warnings, notes; error when the type \
             asked for can't be solved on these axes",
        ),
    CommandSpec::new("gear.update", "Update Gears", crate::checked!("gear.update", update))
        .icon("gear_generator")
        .contract(&GEAR_CONTRACT)
        .output(output_schema_for::<GearResult>)
        .params(
            "group: the set's timeline folder id | body: one of its bodies; then any gear.create parameters: they are laid over the ones the set was last made with \
             (null takes one away; reset?: true starts from the type's defaults instead). Regenerates the set, one undo step. In place where the new set has the same \
             bodies and steps: sketches are redrawn (curve ids kept), features redefined, so feature ids and names, body names and face names stay and features built \
             on the gears keep working; otherwise its features are deleted and made again under the same body names, in the same folder and place in the history. \
             Returns as gear.create, plus updated: in_place|rebuilt, rebuilt_because?, broken: [{feature, error}] (features outside the set that worked and now fail)",
        ),
    CommandSpec::new("gear.sketch", "Gear Sketch", crate::checked!("gear.sketch", sketch_link::make))
        .icon("gear_generator")
        .contract(&SKETCH_CONTRACT)
        .output(output_schema_for::<GearSketchResult>)
        .params(
            "type: the mode (as gear.create's type; the sketched ones); plane?: as sketch.create's (default XY); name?; gear?: gear.create parameters for its sizes \
             (module, teeth, teeth2, shaft_angle, offset, chain, belt...). Draws the mode's picture as a normal sketch: pitch circles, shaft lines and the origin \
             (a bevel's apex) point, held by native constraints (a pair's circles tangent, a planet tangent to sun and ring, a worm's or rack's line tangent to \
             the wheel, a bevel's first shaft vertical) and dimensions (pitch diameters, a bevel's shaft angle, a hypoid's or crossed set's offset, a rack's \
             length), editable with the sketch tools and Parameters. Returns sketch (its id), picks (the slots' entity ids for gear.create's picks), \
             dimensions ({diameter1, diameter2, shaft_angle, offset, length}: the parameter holding each) and constraints. A set made from it \
             (gear.create {sketch, picks}) follows it: when the sketch reads differently after a command, the set is updated in that command's step",
        ),
    CommandSpec::new("gear.inspect", "Inspect Gears", crate::checked!("gear.inspect", inspect))
        .icon("gear_generator")
        .noundo()
        .read_only()
        .contract(&INSPECT_CONTRACT)
        .output(output_schema_for::<GearInspectResult>)
        .params(
            "group?: a set's timeline folder id | body?: one of its bodies (neither: every set in the design) → sets: [{group, name, bodies, features, \
             request (the parameters as given, with ui), params (the set as explicit gear.create parameters), sketch? (the sketch it follows), sketch_changed}]",
        ),
    CommandSpec::new("gear.ratio", "Gear Ratio", crate::checked!("gear.ratio", items::ratio))
        .icon("gear_generator")
        .noundo()
        .read_only()
        .contract(&RATIO_CONTRACT)
        .output(output_schema_for::<GearRatioResult>)
        .params(
            "a, b: two gears of one set: a body's name, a component's id, or {item, gear} of a set made of items; group?: the set's folder or Gears feature (left out: the set a or b \
             belongs to); request?: a set not made yet, as gear.calculate's parameters (a, b then {item, gear}) → ratio (b's speed over a's, signed), direction (same|opposite), reduction, mm_per_rev? (b a rack), rev_per_mm? (a a rack), path: [{from, to, from_gear?, \
             to_gear?, kind: shaft|spur|helical|herringbone|internal|rack|bevel|spiral_bevel|hypoid|crossed_helical|worm|wrap, teeth?, ratio, efficiency, self_locking?}], efficiency, notes",
        ),
];

const KINDS: &[(GearType, Kind)] = &[
    (GearType::Spur, Kind::Spur),
    (GearType::Helical, Kind::Helical),
    (GearType::Herringbone, Kind::Herringbone),
    (GearType::Internal, Kind::Internal),
    (GearType::Rack, Kind::Rack),
    (GearType::Pair, Kind::Pair),
    (GearType::Planetary, Kind::Planetary),
    (GearType::Bevel, Kind::Bevel),
    (GearType::SpiralBevel, Kind::SpiralBevel),
    (GearType::Hypoid, Kind::Hypoid),
    (GearType::CrossedHelical, Kind::CrossedHelical),
    (GearType::Worm, Kind::Worm),
    (GearType::Cycloidal, Kind::Cycloidal),
    (GearType::CycloidalDrive, Kind::CycloidalDrive),
    (GearType::Sprocket, Kind::Sprocket),
    (GearType::Pulley, Kind::Pulley),
    (GearType::Spline, Kind::Spline),
    (GearType::FaceGear, Kind::FaceGear),
    (GearType::Elliptical, Kind::Elliptical),
    (GearType::BevelPlanetary, Kind::BevelPlanetary),
    (GearType::Differential, Kind::Differential),
];

const CHAINS: &[(ChainSize, &str)] = &[
    (ChainSize::B04, "04b"),
    (ChainSize::B05, "05b"),
    (ChainSize::B06, "06b"),
    (ChainSize::B08, "08b"),
    (ChainSize::B10, "10b"),
    (ChainSize::B12, "12b"),
    (ChainSize::B16, "16b"),
    (ChainSize::B20, "20b"),
    (ChainSize::B24, "24b"),
    (ChainSize::Ansi25, "ansi25"),
    (ChainSize::Ansi35, "ansi35"),
    (ChainSize::Ansi40, "ansi40"),
    (ChainSize::Ansi50, "ansi50"),
    (ChainSize::Ansi60, "ansi60"),
    (ChainSize::Ansi80, "ansi80"),
    (ChainSize::Ansi100, "ansi100"),
    (ChainSize::Ansi120, "ansi120"),
    (ChainSize::Custom, solidcraft_gear::sprocket::CUSTOM),
];

const BELTS: &[(BeltProfile, &str)] = &[
    (BeltProfile::Gt2_2, "gt2_2"),
    (BeltProfile::Gt2_3, "gt2_3"),
    (BeltProfile::Gt2_5, "gt2_5"),
    (BeltProfile::Htd3m, "htd_3m"),
    (BeltProfile::Htd5m, "htd_5m"),
    (BeltProfile::Htd8m, "htd_8m"),
    (BeltProfile::T2_5, "t2_5"),
    (BeltProfile::T5, "t5"),
    (BeltProfile::T10, "t10"),
    (BeltProfile::Mxl, "mxl"),
    (BeltProfile::Xl, "xl"),
];

const SPLINES: [(SplineStandardParam, SplineStandard); 2] =
    [(SplineStandardParam::Din5480, SplineStandard::Din5480), (SplineStandardParam::AnsiB92, SplineStandard::AnsiB92)];

const RACKS: [(RackStandard, &str); 7] = [
    (RackStandard::Iso53A, "iso53_a"),
    (RackStandard::Iso53B, "iso53_b"),
    (RackStandard::Iso53C, "iso53_c"),
    (RackStandard::Iso53D, "iso53_d"),
    (RackStandard::AgmaFullDepth, "agma_full_depth"),
    (RackStandard::Stub, "stub"),
    (RackStandard::PrintFdm, "print_fdm"),
];

const BORES: [(BoreType, BoreKind); 6] = [
    (BoreType::None, BoreKind::None),
    (BoreType::Round, BoreKind::Round),
    (BoreType::Keyway, BoreKind::Keyway),
    (BoreType::DFlat, BoreKind::DFlat),
    (BoreType::Hex, BoreKind::Hex),
    (BoreType::Square, BoreKind::Square),
];

const MATERIALS: [(GearMaterial, Material); 10] = [
    (GearMaterial::SteelNormalized, Material::SteelNormalized),
    (GearMaterial::SteelThroughHardened, Material::SteelThroughHardened),
    (GearMaterial::SteelCaseHardened, Material::SteelCaseHardened),
    (GearMaterial::SteelNitrided, Material::SteelNitrided),
    (GearMaterial::CastIron, Material::CastIron),
    (GearMaterial::Bronze, Material::Bronze),
    (GearMaterial::Pom, Material::Pom),
    (GearMaterial::Pa66, Material::Pa66),
    (GearMaterial::Pla, Material::Pla),
    (GearMaterial::Petg, Material::Petg),
];

fn material_of(m: GearMaterial) -> Material {
    MATERIALS.iter().find(|(g, _)| *g == m).map(|(_, k)| *k).unwrap_or_default()
}

fn material_param(m: Material) -> Option<GearMaterial> {
    MATERIALS.iter().find(|(_, k)| *k == m).map(|(g, _)| *g)
}

fn bore_of(b: &Option<BoreParams>) -> Bore {
    let Some(b) = b else { return Bore::default() };
    let kind = b.kind.unwrap_or(BoreType::Round);
    Bore {
        kind: BORES.iter().find(|(t, _)| *t == kind).map(|(_, k)| *k).unwrap_or(BoreKind::Round),
        diameter: b.diameter,
        key_width: b.key_width.unwrap_or(0.0),
        key_depth: b.key_depth.unwrap_or(0.0),
        flat: b.flat.unwrap_or(0.0),
        on_shaft: false,
    }
}

fn bore_params(b: &Bore) -> Option<BoreParams> {
    if b.kind == BoreKind::None || b.diameter <= 0.0 {
        return None;
    }
    let kind = BORES.iter().find(|(_, k)| *k == b.kind).map(|(t, _)| *t);
    let some = |v: f64| (v > 0.0).then_some(v);
    Some(BoreParams { kind, diameter: b.diameter, key_width: some(b.key_width), key_depth: some(b.key_depth), flat: some(b.flat) })
}

const SHAFT_ENDS: [(ShaftEndType, ShaftEnd); 6] = [
    (ShaftEndType::Plain, ShaftEnd::Plain),
    (ShaftEndType::DFlat, ShaftEnd::DFlat),
    (ShaftEndType::Keyway, ShaftEnd::Keyway),
    (ShaftEndType::Hex, ShaftEnd::Hex),
    (ShaftEndType::Cross, ShaftEnd::Cross),
    (ShaftEndType::CentreHole, ShaftEnd::CentreHole),
];

fn shaft_of(p: &Option<ShaftParams>) -> Shaft {
    let Some(p) = p else { return Shaft::default() };
    let end = p.end.unwrap_or(ShaftEndType::Plain);
    Shaft {
        diameter: p.diameter,
        length: p.length,
        step_diameter: p.step_diameter.unwrap_or(0.0),
        step_length: p.step_length.unwrap_or(0.0),
        end: SHAFT_ENDS.iter().find(|(t, _)| *t == end).map(|(_, k)| *k).unwrap_or(ShaftEnd::Plain),
        end_length: p.end_length.unwrap_or(0.0),
        end_size: p.end_size.unwrap_or(0.0),
        chamfer: p.chamfer.unwrap_or(0.0),
    }
}

fn shaft_params(s: &Shaft) -> Option<ShaftParams> {
    if *s == Shaft::default() {
        return None;
    }
    Some(ShaftParams {
        diameter: s.diameter,
        length: s.length,
        step_diameter: Some(s.step_diameter),
        step_length: Some(s.step_length),
        end: SHAFT_ENDS.iter().find(|(_, k)| *k == s.end).map(|(t, _)| *t),
        end_length: Some(s.end_length),
        end_size: Some(s.end_size),
        chamfer: Some(s.chamfer),
    })
}

fn chamfer_of(p: &Option<ChamferParams>) -> Chamfer {
    let Some(p) = p else { return Chamfer::default() };
    Chamfer { size: p.size, angle: p.angle.unwrap_or(45.0) }
}

fn chamfer_params(c: &Chamfer) -> Option<ChamferParams> {
    if *c == Chamfer::default() {
        return None;
    }
    Some(ChamferParams { size: c.size, angle: Some(c.angle) })
}

fn hardware_of(p: &Option<HardwareParams>) -> std::result::Result<Hardware, String> {
    let mut h = Hardware::default();
    let Some(p) = p else { return Ok(h) };
    if let Some(name) = &p.bearing
        && !h.set_bearing(name)
    {
        return Err(format!("`bearing`: no standard bearing is called '{name}'"));
    }
    macro_rules! set {
        ($field:ident) => {
            if let Some(v) = p.$field {
                h.$field = v;
            }
        };
    }
    set!(set_screw);
    set!(set_screws);
    set!(nut_width);
    set!(nut_thickness);
    set!(insert_diameter);
    set!(insert_depth);
    set!(clamp_slit);
    set!(clamp_screw);
    set!(bearing_od);
    set!(bearing_width);
    set!(bearing_fit);
    Ok(h)
}

fn hardware_params(h: &Hardware) -> Option<HardwareParams> {
    if *h == Hardware::default() {
        return None;
    }
    Some(HardwareParams {
        set_screw: Some(h.set_screw),
        set_screws: Some(h.set_screws),
        nut_width: Some(h.nut_width),
        nut_thickness: Some(h.nut_thickness),
        insert_diameter: Some(h.insert_diameter),
        insert_depth: Some(h.insert_depth),
        clamp_slit: Some(h.clamp_slit),
        clamp_screw: Some(h.clamp_screw),
        bearing: None,
        bearing_od: Some(h.bearing_od),
        bearing_width: Some(h.bearing_width),
        bearing_fit: Some(h.bearing_fit),
    })
}

/// The clearance body's settings from their parameters (the gear crate checks the ranges and
/// the bearing's name).
fn clearance_of(p: &ClearanceParams) -> Clearance {
    let mut c = Clearance::default();
    if let Some(v) = p.radial {
        c.radial = v;
    }
    if let Some(v) = p.axial {
        c.axial = v;
    }
    if let Some(v) = p.shaft_extension {
        c.shaft_extension = v;
    }
    if let Some(v) = p.ring_as_housing {
        c.ring_as_housing = v;
    }
    match &p.bearing {
        Some(ClearanceBearing::Named(name)) => c.bearing = Some(name.clone()),
        Some(ClearanceBearing::Size(b)) => c.bearing_size = Some(BearingSize { bore: b.bore.unwrap_or(0.0), od: b.od, width: b.width }),
        None => {}
    }
    if let Some(v) = p.bearing_fit {
        c.bearing_fit = v;
    }
    if let Some(v) = p.travel {
        c.travel = v;
    }
    if let Some(v) = p.keep_out {
        c.keep_out = v;
    }
    if let Some(v) = p.bearing_bodies {
        c.bearing_bodies = v;
    }
    c.seats = p
        .seats
        .iter()
        .flatten()
        .map(|seat| match seat {
            ClearanceSeat::Along(a) => Seat::Along { member: a.member, along: a.along },
            ClearanceSeat::Point(q) => Seat::Point(q.point),
        })
        .collect();
    c
}

fn clearance_params(c: &Clearance) -> ClearanceParams {
    let bearing = match (&c.bearing, &c.bearing_size) {
        (Some(name), _) => Some(ClearanceBearing::Named(name.clone())),
        (None, Some(b)) => Some(ClearanceBearing::Size(BearingSizeParams { od: b.od, width: b.width, bore: (b.bore > 0.0).then_some(b.bore) })),
        (None, None) => None,
    };
    ClearanceParams {
        radial: Some(c.radial),
        axial: Some(c.axial),
        shaft_extension: (c.shaft_extension > 0.0).then_some(c.shaft_extension),
        ring_as_housing: Some(c.ring_as_housing),
        bearing,
        bearing_fit: (c.bearing_fit != 0.0).then_some(c.bearing_fit),
        seats: (!c.seats.is_empty()).then(|| {
            c.seats
                .iter()
                .map(|seat| match seat {
                    Seat::Along { member, along } => ClearanceSeat::Along(SeatAlongParams { member: *member, along: *along }),
                    Seat::Point(p) => ClearanceSeat::Point(SeatPointParams { point: *p }),
                })
                .collect()
        }),
        travel: (c.travel > 0.0).then_some(c.travel),
        keep_out: (!c.keep_out).then_some(false),
        bearing_bodies: c.bearing_bodies.then_some(true),
    }
}

/// The bodies a plan builds, in order: the gears, then its clearance body when it has one.
fn built_bodies(plan: &Plan) -> Vec<Body> {
    plan.bodies.iter().chain(plan.clearance.iter()).cloned().collect()
}

/// The clearance body's name among what was built, when it was.
fn clearance_name(plan: &Plan, bodies: &[BodyRecord]) -> Option<String> {
    (plan.clearance.is_some() && bodies.len() > plan.bodies.len()).then(|| bodies[bodies.len() - 1].name.clone())
}

/// The gear set the parameters describe, starting from the type's defaults.
pub fn spec_of(p: &GearParams) -> std::result::Result<Spec, String> {
    let kind = p.kind.map(|k| KINDS.iter().find(|(t, _)| *t == k).map(|(_, k)| *k).unwrap_or(Kind::Spur)).unwrap_or(Kind::Spur);
    let mut s = Spec::defaults_for(kind);
    if let Some(dp) = p.diametral_pitch {
        if !(dp.is_finite() && dp > 0.0) {
            return Err("`diametral_pitch` must be greater than 0".into());
        }
        s.module = 25.4 / dp;
    }
    macro_rules! set {
        ($field:ident, $src:expr) => {
            if let Some(v) = $src {
                s.$field = v;
            }
        };
    }
    set!(module, p.module);
    set!(teeth, p.teeth);
    set!(teeth2, p.teeth2);
    set!(teeth3, p.ring_teeth);
    set!(planets, p.planets);
    set!(pressure_angle, p.pressure_angle);
    set!(helix, p.helix_angle);
    set!(shift, p.profile_shift);
    set!(shift2, p.profile_shift2);
    if let Some(r) = p.rack {
        let name = RACKS.iter().find(|(k, _)| *k == r).map(|(_, n)| *n).unwrap_or("iso53_a");
        s.rack = BasicRack::standard(name).unwrap_or_default();
    }
    set!(backlash, p.backlash);
    if let Some(v) = p.addendum {
        s.rack.addendum = v;
    }
    if let Some(v) = p.dedendum {
        s.rack.dedendum = v;
    }
    if let Some(v) = p.root_radius {
        s.rack.root_radius = v;
    }
    set!(face_width, p.face_width);
    set!(center_distance, p.center_distance);
    set!(shaft_angle, p.shaft_angle);
    set!(spiral_angle, p.spiral_angle);
    set!(offset, p.offset);
    set!(face_start, p.face_start);
    if let Some(h) = p.hand {
        s.left_hand = h == SpiralHand::Left;
    }
    set!(starts, p.starts);
    set!(worm_diameter, p.worm_diameter);
    set!(worm_length, p.worm_length);
    set!(rim, p.rim);
    set!(rack_teeth, p.rack_teeth);
    set!(rack_pinion, p.rack_pinion);
    set!(rack_height, p.rack_height);
    set!(pins, p.pins);
    set!(pin_circle, p.pin_circle);
    set!(pin_diameter, p.pin_diameter);
    set!(eccentricity, p.eccentricity);
    set!(hub_diameter, p.hub_diameter);
    set!(hub_length, p.hub_length);
    set!(holes, p.holes);
    set!(hole_diameter, p.hole_diameter);
    set!(only, p.only);
    set!(herringbone, p.herringbone);
    if let Some(a) = p.first_azimuth {
        if !a.is_finite() {
            return Err("`first_azimuth` must be a finite angle in degrees".into());
        }
        s.first_azimuth = a;
    }
    if let Some(m) = p.bevel_planet_mode {
        s.bevel_planet_mode = match m {
            GearBevelPlanetMode::Single => solidcraft_gear::plan::BevelPlanetMode::Single,
            GearBevelPlanetMode::Differential => solidcraft_gear::plan::BevelPlanetMode::Differential,
            GearBevelPlanetMode::Ring => solidcraft_gear::plan::BevelPlanetMode::Ring,
        };
    }
    set!(coupon, p.coupon);
    set!(coupon_teeth, p.coupon_teeth);
    set!(origin, p.origin);
    if let Some(n) = &p.name {
        s.name = n.clone();
    }
    if let Some(d) = p.ring_diameter {
        if !(d.is_finite() && d > 0.0) {
            return Err("`ring_diameter` must be greater than 0".into());
        }
        s.module = d / f64::from(s.teeth2.max(1));
    }
    s.bore = bore_of(&p.bore);
    s.bore2 = bore_of(&p.bore2);
    if let Some(f) = &p.placement {
        s.placement = Some(frame_of(f)?);
    }
    // Tooth tuning, chamfers, shafts and hub hardware (the gear crate checks the ranges).
    set!(tip_round, p.tip_round);
    set!(xy_compensation, p.xy_compensation);
    set!(elephant_foot, p.elephant_foot);
    set!(elephant_foot_height, p.elephant_foot_height);
    set!(nozzle, p.nozzle);
    set!(clearance, p.clearance);
    set!(tip_shortening, p.tip_shortening);
    set!(tip_diameter, p.tip_diameter);
    set!(tip_diameter2, p.tip_diameter2);
    set!(tip_relief, p.tip_relief);
    set!(tip_relief_height, p.tip_relief_height);
    set!(crowning, p.crowning);
    s.backlash2 = p.backlash2;
    set!(face_width2, p.face_width2);
    set!(face_offset2, p.face_offset2);
    s.tooth_chamfer_front = chamfer_of(&p.tooth_chamfer_front);
    s.tooth_chamfer_back = chamfer_of(&p.tooth_chamfer_back);
    set!(bore_chamfer, p.bore_chamfer);
    set!(hub_chamfer, p.hub_chamfer);
    s.shaft_front = shaft_of(&p.shaft_front);
    s.shaft_back = shaft_of(&p.shaft_back);
    s.shaft2_front = shaft_of(&p.shaft2_front);
    s.shaft2_back = shaft_of(&p.shaft2_back);
    s.hardware = hardware_of(&p.hardware)?;
    s.hardware2 = hardware_of(&p.hardware2)?;
    s.clearance_body = p.clearance_body.as_ref().map(clearance_of);
    if let Some(c) = p.chain {
        s.chain = CHAINS.iter().find(|(k, _)| *k == c).map(|(_, id)| *id).unwrap_or("08b");
    }
    set!(chain_pitch, p.chain_pitch);
    set!(roller_diameter, p.roller_diameter);
    set!(roller_width, p.roller_width);
    set!(strand_pitch, p.strand_pitch);
    set!(strands, p.strands);
    set!(side_chamfer, p.side_chamfer);
    if let Some(b) = p.belt {
        s.belt = BELTS.iter().find(|(k, _)| *k == b).map(|(_, id)| *id).unwrap_or("gt2_2");
    }
    set!(flanges, p.flanges);
    if let Some(st) = p.spline_standard {
        s.spline_standard = SPLINES.iter().find(|(k, _)| *k == st).map(|(_, v)| *v).unwrap_or_default();
    }
    set!(spline_diameter, p.spline_diameter);
    set!(fillet_root, p.fillet_root);
    set!(inner_diameter, p.inner_diameter);
    set!(ellipse_eccentricity, p.ellipse_eccentricity);
    // Strength rating (the gear crate checks the ranges).
    let load = &mut s.load;
    if let Some(v) = p.torque {
        load.torque = v;
    }
    if let Some(v) = p.power {
        load.power = v;
    }
    if let Some(v) = p.speed {
        load.speed = v;
    }
    if let Some(m) = p.material {
        load.material = material_of(m);
    }
    if let Some(m) = p.material2 {
        load.material2 = material_of(m);
    }
    load.material3 = p.material3.map(material_of);
    if let Some(v) = p.application_factor {
        load.application_factor = v;
    }
    if let Some(v) = p.life_hours {
        load.life_hours = v;
    }
    if let Some(v) = p.accuracy_grade {
        load.quality = v;
    }
    if kind == Kind::Differential {
        // Designed from what it must do, then any settings given laid over the answer.
        if let Some(g) = &p.differential_goal {
            let goal = diff_goal_of(g, &s);
            s = solidcraft_gear::diff::solve(&goal, &s)?.spec;
        }
        if let Some(d) = &p.differential {
            diff_apply(&mut s.diff, d);
        }
        // The spec's own sizes mirror the differential's (for the size checks below).
        s.module = s.diff.module;
        s.teeth = s.diff.side_teeth;
        s.teeth2 = s.diff.pinion_teeth;
    }
    let finite = [
        s.module,
        s.pressure_angle,
        s.helix,
        s.shift,
        s.shift2,
        s.backlash,
        s.face_width,
        s.center_distance,
        s.shaft_angle,
        s.spiral_angle,
        s.offset,
        s.face_start,
        s.worm_diameter,
        s.worm_length,
        s.rim,
        s.rack_height,
        s.pin_circle,
        s.pin_diameter,
        s.eccentricity,
        s.hub_diameter,
        s.hub_length,
        s.hole_diameter,
        s.bore.diameter,
        s.bore2.diameter,
        s.rack.addendum,
        s.rack.dedendum,
        s.rack.root_radius,
        s.chain_pitch,
        s.roller_diameter,
        s.roller_width,
        s.strand_pitch,
        s.spline_diameter,
        s.inner_diameter,
        s.ellipse_eccentricity,
    ];
    if finite.iter().chain(s.origin.iter()).any(|v| !v.is_finite()) {
        return Err("every number must be finite".into());
    }
    if [
        s.backlash,
        s.center_distance,
        s.offset,
        s.worm_diameter,
        s.worm_length,
        s.rim,
        s.rack_height,
        s.hub_diameter,
        s.hub_length,
        s.hole_diameter,
        s.bore.diameter,
        s.bore2.diameter,
        s.chain_pitch,
        s.roller_diameter,
        s.roller_width,
        s.strand_pitch,
        s.spline_diameter,
        s.inner_diameter,
    ]
    .iter()
    .any(|v| *v < 0.0)
    {
        return Err("lengths must not be negative".into());
    }
    if s.only > 3 {
        return Err("`only` must be 1, 2 or 3".into());
    }
    if s.name.len() > 120 {
        return Err("`name` is too long".into());
    }
    let size = s.module * f64::from(s.teeth.max(s.teeth2).max(s.teeth3).max(1));
    if size > 1e5 || s.face_width > 1e5 || s.module > 1e4 {
        return Err("the gear would be too large".into());
    }
    if s.module < 0.01 {
        return Err("`module` must be at least 0.01 mm".into());
    }
    Ok(s)
}

/// `s` as parameters with every value explicit.
fn explicit_params(s: &Spec) -> GearParams {
    let kind = KINDS.iter().find(|(_, k)| *k == s.kind).map(|(t, _)| *t);
    let rack = RACKS.iter().find(|(_, n)| BasicRack::standard(n) == Some(s.rack)).map(|(r, _)| *r);
    let custom = rack.is_none();
    let p = GearParams {
        kind,
        module: Some(s.module),
        diametral_pitch: None,
        teeth: Some(s.teeth),
        teeth2: Some(s.teeth2),
        ring_teeth: (s.teeth3 > 0).then_some(s.teeth3),
        planets: Some(s.planets),
        pressure_angle: Some(s.pressure_angle),
        helix_angle: Some(s.helix),
        profile_shift: Some(s.shift),
        profile_shift2: Some(s.shift2),
        rack,
        addendum: custom.then_some(s.rack.addendum),
        dedendum: custom.then_some(s.rack.dedendum),
        root_radius: custom.then_some(s.rack.root_radius),
        backlash: Some(s.backlash),
        face_width: Some(s.face_width),
        center_distance: (s.center_distance > 0.0).then_some(s.center_distance),
        shaft_angle: Some(s.shaft_angle),
        spiral_angle: Some(s.spiral_angle),
        offset: (s.offset > 0.0 || s.kind == Kind::Hypoid).then_some(s.offset),
        face_start: (s.face_start != 0.0).then_some(s.face_start),
        hand: (s.kind == Kind::Hypoid).then_some(if s.left_hand { SpiralHand::Left } else { SpiralHand::Right }),
        ring_diameter: None,
        starts: Some(s.starts),
        worm_diameter: (s.worm_diameter > 0.0).then_some(s.worm_diameter),
        worm_length: (s.worm_length > 0.0).then_some(s.worm_length),
        rim: (s.rim > 0.0).then_some(s.rim),
        rack_teeth: Some(s.rack_teeth),
        rack_pinion: s.rack_pinion.then_some(true),
        rack_height: (s.rack_height > 0.0).then_some(s.rack_height),
        pins: Some(s.pins),
        pin_circle: Some(s.pin_circle),
        pin_diameter: Some(s.pin_diameter),
        eccentricity: Some(s.eccentricity),
        bore: bore_params(&s.bore),
        bore2: bore_params(&s.bore2),
        hub_diameter: (s.hub_diameter > 0.0).then_some(s.hub_diameter),
        hub_length: (s.hub_length > 0.0).then_some(s.hub_length),
        holes: (s.holes > 0).then_some(s.holes),
        hole_diameter: (s.hole_diameter > 0.0).then_some(s.hole_diameter),
        only: (s.only > 0).then_some(s.only),
        herringbone: s.herringbone.then_some(true),
        first_azimuth: None,
        bevel_planet_mode: None,
        origin: (s.origin != [0.0; 3]).then_some(s.origin),
        name: (!s.name.is_empty()).then(|| s.name.clone()),
        placement: s.placement.map(|f| PlacementParams { origin: f.origin, x: f.x, z: f.z }),
        chain: None,
        chain_pitch: None,
        roller_diameter: None,
        roller_width: None,
        strand_pitch: None,
        strands: None,
        side_chamfer: None,
        belt: None,
        flanges: None,
        spline_standard: None,
        spline_diameter: None,
        fillet_root: None,
        inner_diameter: None,
        ellipse_eccentricity: None,
        torque: (s.load.torque > 0.0).then_some(s.load.torque),
        power: (s.load.power > 0.0).then_some(s.load.power),
        speed: (s.load.speed > 0.0).then_some(s.load.speed),
        material: material_param(s.load.material),
        material2: material_param(s.load.material2),
        material3: s.load.material3.and_then(material_param),
        application_factor: (s.load.application_factor != 1.0).then_some(s.load.application_factor),
        life_hours: (s.load.life_hours > 0.0).then_some(s.load.life_hours),
        accuracy_grade: (s.load.quality != 7).then_some(s.load.quality),
        tip_round: (s.tip_round != 0.0).then_some(s.tip_round),
        xy_compensation: (s.xy_compensation != 0.0).then_some(s.xy_compensation),
        elephant_foot: (s.elephant_foot != 0.0).then_some(s.elephant_foot),
        elephant_foot_height: (s.elephant_foot_height != 0.0).then_some(s.elephant_foot_height),
        nozzle: (s.nozzle != 0.0).then_some(s.nozzle),
        clearance: (s.clearance != 0.0).then_some(s.clearance),
        tip_shortening: (s.tip_shortening != 0.0).then_some(s.tip_shortening),
        tip_diameter: (s.tip_diameter != 0.0).then_some(s.tip_diameter),
        tip_diameter2: (s.tip_diameter2 != 0.0).then_some(s.tip_diameter2),
        tip_relief: (s.tip_relief != 0.0).then_some(s.tip_relief),
        tip_relief_height: (s.tip_relief_height != 0.0).then_some(s.tip_relief_height),
        crowning: (s.crowning != 0.0).then_some(s.crowning),
        backlash2: s.backlash2,
        face_width2: (s.face_width2 != 0.0).then_some(s.face_width2),
        face_offset2: (s.face_offset2 != 0.0).then_some(s.face_offset2),
        tooth_chamfer_front: chamfer_params(&s.tooth_chamfer_front),
        tooth_chamfer_back: chamfer_params(&s.tooth_chamfer_back),
        bore_chamfer: (s.bore_chamfer != 0.0).then_some(s.bore_chamfer),
        hub_chamfer: (s.hub_chamfer != 0.0).then_some(s.hub_chamfer),
        shaft_front: shaft_params(&s.shaft_front),
        shaft_back: shaft_params(&s.shaft_back),
        shaft2_front: shaft_params(&s.shaft2_front),
        shaft2_back: shaft_params(&s.shaft2_back),
        hardware: hardware_params(&s.hardware),
        hardware2: hardware_params(&s.hardware2),
        coupon: s.coupon.then_some(true),
        coupon_teeth: (s.coupon && s.coupon_teeth != 4).then_some(s.coupon_teeth),
        clearance_body: s.clearance_body.as_ref().map(clearance_params),
        ..GearParams::default()
    };
    with_extras(s, p)
}

/// The parameters that describe `s` (the inverse of [`spec_of`]), for front ends.
pub fn params_of(s: &Spec) -> Value {
    let p = explicit_params(s);
    serde_json::to_value(p).map(strip_nulls).unwrap_or(Value::Null)
}

/// The fields only sprockets, pulleys, splines and face gears use, for those types.
fn with_extras(s: &Spec, mut p: GearParams) -> GearParams {
    match s.kind {
        Kind::Sprocket => {
            p.chain = CHAINS.iter().find(|(_, id)| *id == s.chain).map(|(k, _)| *k);
            p.chain_pitch = Some(s.chain_pitch);
            p.roller_diameter = Some(s.roller_diameter);
            p.roller_width = Some(s.roller_width);
            p.strand_pitch = Some(s.strand_pitch);
            p.strands = Some(s.strands);
            p.side_chamfer = Some(s.side_chamfer);
        }
        Kind::Pulley => {
            p.belt = BELTS.iter().find(|(_, id)| *id == s.belt).map(|(k, _)| *k);
            p.flanges = Some(s.flanges);
        }
        Kind::Spline => {
            p.spline_standard = SPLINES.iter().find(|(_, v)| *v == s.spline_standard).map(|(k, _)| *k);
            p.spline_diameter = Some(s.spline_diameter);
            p.fillet_root = Some(s.fillet_root);
        }
        Kind::FaceGear => p.inner_diameter = (s.inner_diameter > 0.0).then_some(s.inner_diameter),
        Kind::Elliptical => p.ellipse_eccentricity = Some(s.ellipse_eccentricity),
        Kind::Differential => p.differential = Some(diff_params(&s.diff)),
        Kind::BevelPlanetary => {
            p.first_azimuth = Some(s.first_azimuth);
            p.bevel_planet_mode = Some(match s.bevel_planet_mode {
                solidcraft_gear::plan::BevelPlanetMode::Single => GearBevelPlanetMode::Single,
                solidcraft_gear::plan::BevelPlanetMode::Differential => GearBevelPlanetMode::Differential,
                solidcraft_gear::plan::BevelPlanetMode::Ring => GearBevelPlanetMode::Ring,
            });
        }
        _ => {}
    }
    p
}

fn diff_style(s: DiffStyle) -> solidcraft_gear::diff::Style {
    use solidcraft_gear::diff::Style;
    match s {
        DiffStyle::Open => Style::Open,
        DiffStyle::Biased => Style::Biased,
        DiffStyle::TorsenB => Style::TorsenB,
        DiffStyle::TorsenA => Style::TorsenA,
    }
}

fn diff_style_param(s: solidcraft_gear::diff::Style) -> DiffStyle {
    use solidcraft_gear::diff::Style;
    match s {
        Style::Open => DiffStyle::Open,
        Style::Biased => DiffStyle::Biased,
        Style::TorsenB => DiffStyle::TorsenB,
        Style::TorsenA => DiffStyle::TorsenA,
    }
}

fn diff_drive(d: DiffDrive) -> solidcraft_gear::diff::DriveKind {
    use solidcraft_gear::diff::DriveKind;
    match d {
        DiffDrive::None => DriveKind::None,
        DiffDrive::SpiralBevel => DriveKind::SpiralBevel,
        DiffDrive::Bevel => DriveKind::Bevel,
        DiffDrive::Hypoid => DriveKind::Hypoid,
        DiffDrive::Helical => DriveKind::Helical,
    }
}

fn diff_drive_param(d: solidcraft_gear::diff::DriveKind) -> DiffDrive {
    use solidcraft_gear::diff::DriveKind;
    match d {
        DriveKind::None => DiffDrive::None,
        DriveKind::SpiralBevel => DiffDrive::SpiralBevel,
        DriveKind::Bevel => DiffDrive::Bevel,
        DriveKind::Hypoid => DiffDrive::Hypoid,
        DriveKind::Helical => DiffDrive::Helical,
    }
}

fn diff_mount(m: DiffMount) -> solidcraft_gear::diff::Mount {
    match m {
        DiffMount::Bolted => solidcraft_gear::diff::Mount::Bolted,
        DiffMount::Integral => solidcraft_gear::diff::Mount::Integral,
    }
}

fn diff_mount_param(m: solidcraft_gear::diff::Mount) -> DiffMount {
    match m {
        solidcraft_gear::diff::Mount::Bolted => DiffMount::Bolted,
        solidcraft_gear::diff::Mount::Integral => DiffMount::Integral,
    }
}

/// A differential's settings laid over `d`: a new style starts from that style's defaults.
fn diff_apply(d: &mut solidcraft_gear::diff::Diff, p: &DifferentialParams) {
    if let Some(st) = p.style {
        let st = diff_style(st);
        if st != d.style {
            *d = solidcraft_gear::diff::Diff::defaults_for(st);
        }
    }
    macro_rules! put {
        ($field:ident, $src:expr) => {
            if let Some(v) = $src.clone() {
                d.$field = v;
            }
        };
    }
    put!(module, p.module);
    put!(side_teeth, p.side_teeth);
    put!(side_teeth2, p.side_teeth2);
    put!(pinion_teeth, p.pinion_teeth);
    put!(pinions, p.pinions);
    put!(face_width, p.face_width);
    put!(spiral, p.spiral_angle);
    put!(helix, p.helix_angle);
    put!(pressure_angle, p.pressure_angle);
    put!(backlash, p.backlash);
    put!(friction, p.friction);
    put!(axle_diameter, p.axle_diameter);
    put!(pin_diameter, p.pin_diameter);
    put!(wall, p.wall);
    put!(washer, p.washer);
    put!(clearance, p.clearance);
    put!(bearing, p.bearing);
    put!(windows, p.windows);
    if let Some(v) = p.drive {
        d.drive = diff_drive(v);
    }
    if let Some(v) = p.mount {
        d.mount = diff_mount(v);
    }
    put!(ring_teeth, p.ring_teeth);
    put!(drive_pinion_teeth, p.drive_pinion_teeth);
    put!(drive_module, p.drive_module);
    put!(drive_face, p.drive_face_width);
    put!(drive_spiral, p.drive_spiral_angle);
    put!(drive_helix, p.drive_helix_angle);
    put!(drive_offset, p.drive_offset);
    put!(drive_position, p.drive_position);
    put!(ring_bolts, p.ring_bolts);
    put!(bolts, p.bolts);
    put!(bolt_diameter, p.bolt_diameter);
    put!(keep_out, p.keep_out);
    if let Some(q) = &p.parts {
        let t = &mut d.parts;
        for (v, src) in [
            (&mut t.side_a, q.side_a),
            (&mut t.side_b, q.side_b),
            (&mut t.pinions, q.pinions),
            (&mut t.pins, q.pins),
            (&mut t.case, q.case),
            (&mut t.ring, q.ring),
            (&mut t.drive_pinion, q.drive_pinion),
        ] {
            if let Some(b) = src {
                *v = b;
            }
        }
        if let Some(w) = &q.which_pinions {
            t.which_pinions = w.clone();
        }
    }
}

/// Every differential setting, explicit.
fn diff_params(d: &solidcraft_gear::diff::Diff) -> DifferentialParams {
    DifferentialParams {
        style: Some(diff_style_param(d.style)),
        module: Some(d.module),
        side_teeth: Some(d.side_teeth),
        side_teeth2: Some(d.side_teeth2),
        pinion_teeth: Some(d.pinion_teeth),
        pinions: Some(d.pinions),
        face_width: Some(d.face_width),
        spiral_angle: Some(d.spiral),
        helix_angle: Some(d.helix),
        pressure_angle: Some(d.pressure_angle),
        backlash: Some(d.backlash),
        friction: Some(d.friction),
        axle_diameter: Some(d.axle_diameter),
        pin_diameter: Some(d.pin_diameter),
        wall: Some(d.wall),
        washer: Some(d.washer),
        clearance: Some(d.clearance),
        bearing: Some(d.bearing.clone()),
        windows: Some(d.windows),
        drive: Some(diff_drive_param(d.drive)),
        mount: Some(diff_mount_param(d.mount)),
        ring_teeth: Some(d.ring_teeth),
        drive_pinion_teeth: Some(d.drive_pinion_teeth),
        drive_module: Some(d.drive_module),
        drive_face_width: Some(d.drive_face),
        drive_spiral_angle: Some(d.drive_spiral),
        drive_helix_angle: Some(d.drive_helix),
        drive_offset: Some(d.drive_offset),
        drive_position: Some(d.drive_position),
        ring_bolts: Some(d.ring_bolts),
        bolts: Some(d.bolts),
        bolt_diameter: Some(d.bolt_diameter),
        keep_out: Some(d.keep_out),
        parts: Some(DiffPartsParams {
            side_a: Some(d.parts.side_a),
            side_b: Some(d.parts.side_b),
            pinions: Some(d.parts.pinions),
            which_pinions: Some(d.parts.which_pinions.clone()),
            pins: Some(d.parts.pins),
            case: Some(d.parts.case),
            ring: Some(d.parts.ring),
            drive_pinion: Some(d.parts.drive_pinion),
        }),
    }
}

/// A Simple-mode differential goal from its parameters (the set's torque and material when the
/// goal doesn't say).
fn diff_goal_of(g: &DifferentialGoalParams, s: &Spec) -> solidcraft_gear::diff::Goal {
    let base = solidcraft_gear::diff::Goal::default();
    solidcraft_gear::diff::Goal {
        style: g.style.map(diff_style).unwrap_or(s.diff.style),
        drive: g.drive.map(diff_drive).unwrap_or(base.drive),
        mount: g.mount.map(diff_mount).unwrap_or(base.mount),
        axle_diameter: g.axle_diameter.unwrap_or(base.axle_diameter),
        ring_diameter: g.ring_diameter.unwrap_or(0.0),
        ratio: g.ratio.unwrap_or(base.ratio),
        torque: g.torque.unwrap_or(s.load.torque),
        pinions: g.pinions.unwrap_or(0),
        bias: g.bias.unwrap_or(0.0),
        material: s.load.material,
    }
}
fn strip_nulls(v: Value) -> Value {
    match v {
        Value::Object(o) => Value::Object(o.into_iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k, strip_nulls(v))).collect()),
        v => v,
    }
}

/// A placement frame from its parameters: `z` as given, `x` made square to it.
fn frame_of(f: &PlacementParams) -> std::result::Result<Frame, String> {
    let bad = || "`placement` needs a finite `origin`, and `x` and `z` that are not zero or parallel".to_string();
    let len = |v: [f64; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let unit = |v: [f64; 3]| {
        let l = len(v);
        (l.is_finite() && l > 1e-9).then(|| v.map(|c| c / l))
    };
    let z = unit(f.z).ok_or_else(bad)?;
    let x = unit(f.x).ok_or_else(bad)?;
    let along: f64 = (0..3).map(|i| x[i] * z[i]).sum();
    let x = unit([0, 1, 2].map(|i| x[i] - along * z[i])).ok_or_else(bad)?;
    if !f.origin.iter().all(|v| v.is_finite() && v.abs() < 1e7) {
        return Err(bad());
    }
    Ok(Frame { origin: f.origin, x, z })
}

/// The mode a `type` is.
fn kind_of(t: GearType) -> Kind {
    KINDS.iter().find(|(x, _)| *x == t).map(|(_, k)| *k).unwrap_or(Kind::Spur)
}

fn gear_type(k: Kind) -> GearType {
    KINDS.iter().find(|(_, x)| *x == k).map(|(t, _)| *t).unwrap_or(GearType::Spur)
}

/// A shaft axis from its parameter, where it is now.
fn axis_of(s: &dyn Reads, v: &GearAxis, cmd: &str, what: &str) -> Result<Axis> {
    let v = &v.0;
    let (o, d) = if let Some(point) = v.get("point").filter(|p| !p.is_null() && v.get("sketch").is_some()) {
        // A sketch point: the shaft through it, normal to its sketch.
        let id = s.sketch_id(v.get("sketch"), cmd, what)?;
        let point = point.as_str().unwrap_or_default();
        let found = s.solved(id).and_then(|ss| Some((ss.plane.to_world(ss.sketch.point(ss.sketch.point_index(point)?)?), ss.plane.normal())));
        found.ok_or_else(|| bad(cmd, format!("`{what}`: sketch {id} has no point `{point}`")))?
    } else if v.get("curve").is_some() {
        let id = s.sketch_id(v.get("sketch"), cmd, what)?;
        let curve = v.get("curve").and_then(Value::as_str).unwrap_or_default();
        let line = s.solved(id).and_then(|ss| {
            let c = ss.sketch.curves.get(ss.sketch.curve_index(curve)?)?;
            let crate::sketch::CurveKind::Line { a, b } = c.kind else { return None };
            Some((ss.plane.to_world(ss.sketch.point(a)?), ss.plane.to_world(ss.sketch.point(b)?)))
        });
        let (a, b) = line.ok_or_else(|| bad(cmd, format!("`{what}`: sketch {id} has no straight line `{curve}`")))?;
        (a, b - a)
    } else {
        let (o, d) = s.axis_line(&json!({"axis": v}), cmd).map_err(|e| match e {
            EngineError::BadParams { msg, .. } => bad(cmd, format!("`{what}`: {msg}")),
            e => e,
        })?;
        (o, d)
    };
    Axis::new([o.x, o.y, o.z], [d.x, d.y, d.z]).ok_or_else(|| bad(cmd, format!("`{what}` has no direction")))
}

/// The set the parameters ask for: as they say, or solved on their axes.
struct Asked {
    spec: Spec,
    solved: Option<Solved>,
    /// Read from a sketch or a selection: what each member became, and each of the set's
    /// gears' member (its row).
    members: Vec<GearMember>,
    rows: Vec<usize>,
    /// Made of `items`: the items read and planned (the replies per gear and per link).
    items: Option<Box<items::Items>>,
}

/// The axes of an axis-first request, where they are now.
fn axes_of(s: &dyn Reads, cmd: &str, p: &GearParams) -> Result<Option<(Axis, Option<Axis>)>> {
    let Some(a1) = &p.axis1 else {
        let stray =
            [("axis2", p.axis2.is_some()), ("ratio", p.ratio.is_some()), ("cone_distance", p.cone_distance.is_some()), ("along", p.along.is_some())];
        return match stray.iter().find(|(_, given)| *given) {
            Some((name, _)) => Err(bad(cmd, format!("`{name}` needs `axis1`"))),
            None => Ok(None),
        };
    };
    if p.placement.is_some() {
        return Err(bad(cmd, "give `placement` or `axis1`, not both"));
    }
    let a1 = axis_of(s, a1, cmd, "axis1")?;
    let a2 = p.axis2.as_ref().map(|a| axis_of(s, a, cmd, "axis2")).transpose()?;
    Ok(Some((a1, a2)))
}

/// The type an axis-first request means: the one asked for, or what the axes suggest.
fn kind_for(p: &GearParams, a1: &Axis, a2: Option<&Axis>) -> Kind {
    let rel = a2.map(|a2| if p.swap_axes == Some(true) { axes::relate(a2, a1) } else { axes::relate(a1, a2) });
    p.kind.map(|k| KINDS.iter().find(|(t, _)| *t == k).map(|(_, k)| *k).unwrap_or(Kind::Spur)).unwrap_or_else(|| axes::natural(rel.as_ref()))
}

/// Sizes and places the set on its axes: what the parameters give is kept, the rest is chosen.
fn solve_on(p: &GearParams, a1: &Axis, a2: Option<&Axis>) -> std::result::Result<Solved, String> {
    let kind = kind_for(p, a1, a2);
    let base = spec_of(&GearParams { kind: Some(gear_type(kind)), ..p.clone() })?;
    for (name, v) in [("ratio", p.ratio), ("cone_distance", p.cone_distance), ("along", p.along)] {
        if v.is_some_and(|v| !v.is_finite() || v.abs() > 1e6) {
            return Err(format!("`{name}` must be a finite number"));
        }
    }
    let drive = Drive {
        ratio: p.ratio,
        module_free: p.module.is_none() && p.diametral_pitch.is_none(),
        teeth_free: p.teeth.is_none(),
        teeth2_free: p.teeth2.is_none(),
        starts_free: p.starts.is_none(),
        cone_distance: p.cone_distance,
        flip1: p.flip1 == Some(true),
        flip2: p.flip2 == Some(true),
        swap: p.swap_axes == Some(true),
        along: p.along.unwrap_or(0.0),
    };
    axes::solve(a1, a2, Some(kind), &base, &drive)
}

/// The parameters of a request for a set (not `gear.update`'s `group`, `body` and `reset`,
/// which it takes off before it asks).
fn read(cmd: &str, p: &Value) -> Result<GearParams> {
    let params: GearParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    for (name, given) in [("group", params.group.is_some()), ("body", params.body.is_some()), ("reset", params.reset.is_some())] {
        if given {
            return Err(bad(cmd, format!("`{name}` is for gear.update: this always starts a new set")));
        }
    }
    if params.ui.as_ref().is_some_and(|ui| ui.to_string().len() > 65_536) {
        return Err(bad(cmd, "`ui` is too large (64 KiB at most)"));
    }
    Ok(params)
}

/// A sketch's standalone points (not a curve's ends or centre), circles and lines, in its plane:
/// what a gear set drawn in one sketch is read from (`gear.create {sketch}` and the Gears
/// dialog). Construction curves are helpers, never gears or shafts: they are left out. A line
/// from one circle's centre to another's is a centre line saying the two mesh, not a shaft
/// (`centre_lines`). `frame` is the sketch's plane in the world (its z the normal), in which the
/// 2D coordinates are given.
#[derive(Clone, Debug, PartialEq)]
pub struct GearSketch {
    pub sketch: u64,
    pub frame: Frame,
    pub points: Vec<(String, solidcraft_gear::V2)>,
    pub circles: Vec<(String, sketch_rules::Circle)>,
    pub lines: Vec<(String, sketch_rules::Line)>,
    /// Lines joining two circles' centres (their id, and the two circles' indices).
    pub centre_lines: Vec<(String, usize, usize)>,
    /// The last point is the sketch's own origin (not one the user drew).
    pub has_origin: bool,
    /// A 3D sketch's curves and points off its plane (drawn or included), in world coordinates:
    /// exact arcs and circles, straight lines, single points. Empty for a flat sketch.
    pub things: Vec<(String, drivetrain::Thing)>,
}

impl GearSketch {
    pub fn drawn(&self) -> sketch_rules::Drawn {
        sketch_rules::Drawn {
            points: self.points.iter().map(|(_, p)| *p).collect(),
            circles: self.circles.iter().map(|(_, c)| *c).collect(),
            lines: self.lines.iter().map(|(_, l)| *l).collect(),
        }
    }
    /// What the user drew: [`Self::drawn`] without the sketch's own origin point (last), for
    /// recognising the set and picking its slots (the origin is not a dot the user placed; a
    /// bevel's apex away from it would otherwise be missed). Indices match [`Self::drawn`]'s.
    pub fn user_drawn(&self) -> sketch_rules::Drawn {
        let mut d = self.drawn();
        if self.has_origin {
            d.points.pop();
        }
        d
    }
    /// Two circles joined by a centre line (saying they mesh) that don't touch, named, and
    /// which (indices into `circles`).
    pub fn centre_line_problem(&self) -> Option<(String, Vec<usize>)> {
        use sketch_rules::Touch;
        for (id, a, b) in &self.centre_lines {
            let t = sketch_rules::touch(&self.circles[*a].1, &self.circles[*b].1);
            if !matches!(t, Touch::External | Touch::Internal) {
                let why = format!(
                    "circles {} and {} are joined by the centre line {id} but don't touch: make them tangent (Tangent constraint), or make the line construction",
                    self.circles[*a].0, self.circles[*b].0
                );
                return Some((why, vec![*a, *b]));
            }
        }
        None
    }
    /// Where the entity `id` is among the slots' role (points, circles or lines).
    pub fn index(&self, role: sketch_rules::Role, id: &str) -> Option<usize> {
        match role {
            sketch_rules::Role::Point => self.points.iter().position(|(k, _)| k == id),
            sketch_rules::Role::Circle => self.circles.iter().position(|(k, _)| k == id),
            sketch_rules::Role::Line => self.lines.iter().position(|(k, _)| k == id),
        }
    }
}

/// Reads sketch `sketch`'s standalone points, circles and lines (see [`GearSketch`]).
pub fn sketch_entities(s: &Session, sketch: u64) -> std::result::Result<GearSketch, String> {
    let st = s.world_state().map_err(|e| e.to_string())?;
    let ss = st.sketch(sketch).ok_or_else(|| format!("no sketch {sketch}"))?;
    Ok(entities_of(sketch, ss))
}

/// [`sketch_entities`] of a sketch as solved.
fn entities_of(sketch: u64, ss: &solidcraft_doc::SolvedSketch) -> GearSketch {
    let o = ss.plane.to_world(Vec2::new(0.0, 0.0));
    let ex = ss.plane.to_world(Vec2::new(1.0, 0.0)) - o;
    let n = ss.plane.normal();
    let unit = |v: [f64; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        if l > 1e-12 { v.map(|c| c / l) } else { [0.0, 0.0, 1.0] }
    };
    let z = unit([n.x, n.y, n.z]);
    let x = [ex.x, ex.y, ex.z];
    let along: f64 = (0..3).map(|i| x[i] * z[i]).sum();
    let x = unit([0, 1, 2].map(|i| x[i] - along * z[i]));
    let frame = Frame { origin: [o.x, o.y, o.z], x, z };
    let sk = &ss.sketch;
    let at = |i: usize| sk.point(i).map(|p| solidcraft_gear::V2::new(p.x, p.y));
    let mut used = vec![false; sk.points.len()];
    let (mut circles, mut lines) = (Vec::new(), Vec::new());
    // (Circles first: a line is a centre line when its ends are two of their centres.)
    let mut centres: Vec<(usize, solidcraft_gear::V2)> = Vec::new();
    for c in sk.curves.iter().filter(|c| !c.construction) {
        if let crate::sketch::CurveKind::Circle { c: ci, .. } = c.kind
            && let Some(pc) = at(ci)
        {
            centres.push((ci, pc));
        }
    }
    let centre_of = |i: usize, p: Option<solidcraft_gear::V2>| centres.iter().position(|(ci, pc)| *ci == i || p.is_some_and(|p| p.dist(*pc) < 1e-6));
    let mut centre_lines = Vec::new();
    for c in &sk.curves {
        // Construction geometry is a helper: never a gear or a shaft (its points stay out of
        // the dots too).
        if c.construction {
            match c.kind {
                crate::sketch::CurveKind::Line { a, b } => {
                    used.iter_mut().enumerate().filter(|(i, _)| *i == a || *i == b).for_each(|(_, u)| *u = true)
                }
                crate::sketch::CurveKind::Circle { c: ci, .. } => {
                    if let Some(u) = used.get_mut(ci) {
                        *u = true;
                    }
                }
                crate::sketch::CurveKind::Arc { c: ci, a, b } => {
                    used.iter_mut().enumerate().filter(|(i, _)| [ci, a, b].contains(i)).for_each(|(_, u)| *u = true)
                }
                _ => {}
            }
            continue;
        }
        match c.kind {
            crate::sketch::CurveKind::Line { a, b } => {
                let (ca, cb) = (centre_of(a, at(a)), centre_of(b, at(b)));
                if let (Some(ca), Some(cb)) = (ca, cb)
                    && ca != cb
                {
                    centre_lines.push((c.id.clone(), ca, cb));
                } else if let (Some(pa), Some(pb)) = (at(a), at(b)) {
                    lines.push((c.id.clone(), sketch_rules::Line { a: pa, b: pb }));
                }
                for i in [a, b] {
                    if let Some(u) = used.get_mut(i) {
                        *u = true;
                    }
                }
            }
            crate::sketch::CurveKind::Circle { c: ci, r } => {
                if let Some(pc) = at(ci) {
                    circles.push((c.id.clone(), sketch_rules::Circle { c: pc, r }));
                }
                if let Some(u) = used.get_mut(ci) {
                    *u = true;
                }
            }
            crate::sketch::CurveKind::Arc { c: ci, a, b } => {
                for i in [ci, a, b] {
                    if let Some(u) = used.get_mut(i) {
                        *u = true;
                    }
                }
            }
            _ => {}
        }
    }
    // The sketch's own origin point (every sketch has one) goes last: a dot the user drew comes
    // first, and the origin is only ever picked by name (`picks`), never by auto picking.
    let mut points: Vec<(String, solidcraft_gear::V2)> = Vec::new();
    let mut origin = None;
    for (i, p) in sk.points.iter().enumerate().filter(|(i, _)| !used[*i]) {
        let entry = (p.id.clone(), solidcraft_gear::V2::new(p.pos.x, p.pos.y));
        if i == 0 && p.id == "origin" { origin = Some(entry) } else { points.push(entry) }
    }
    let has_origin = origin.is_some();
    points.extend(origin);
    let things = sk.wires.iter().filter_map(|w| Some((w.id.clone(), wire_thing(w)?))).collect();
    GearSketch { sketch, frame, points, circles, lines, centre_lines, has_origin, things }
}

/// Where a set's references are read: the session (the commands), or the design before a Gears
/// feature as it is evaluated (`feature::Before`).
pub(crate) trait Reads {
    /// A sketch by id or name, as `features::sketch_id`.
    fn sketch_id(&self, v: Option<&Value>, cmd: &str, what: &str) -> Result<u64>;
    /// A sketch as solved where the set is read.
    fn solved(&self, id: u64) -> Option<solidcraft_doc::SolvedSketch>;
    /// An axis line (`{axis}`), as `features::axis_line`.
    fn axis_line(&self, p: &Value, cmd: &str) -> Result<(solidcraft_kernel::api::record::Vec3, solidcraft_kernel::api::record::Vec3)>;
    /// A sketch's points, circles and lines ([`sketch_entities`]).
    fn gear_sketch(&self, id: u64) -> std::result::Result<GearSketch, String> {
        self.solved(id).map(|ss| entities_of(id, &ss)).ok_or_else(|| format!("no sketch {id}"))
    }
    /// A sketch's name in the design (also when it isn't solved where the set is read).
    fn sketch_name(&self, id: u64) -> Option<String>;
}

impl Reads for Session {
    fn sketch_id(&self, v: Option<&Value>, cmd: &str, what: &str) -> Result<u64> {
        super::features::sketch_id(self, v, cmd, what)
    }
    fn solved(&self, id: u64) -> Option<solidcraft_doc::SolvedSketch> {
        self.world_state().ok()?.sketch(id).cloned()
    }
    fn axis_line(&self, p: &Value, cmd: &str) -> Result<(solidcraft_kernel::api::record::Vec3, solidcraft_kernel::api::record::Vec3)> {
        super::features::axis_line(self, p, cmd).map(|(o, d, _, _)| (o, d))
    }
    fn gear_sketch(&self, id: u64) -> std::result::Result<GearSketch, String> {
        sketch_entities(self, id)
    }
    fn sketch_name(&self, id: u64) -> Option<String> {
        self.doc.feature(id).map(|f| f.name.clone())
    }
}

/// The bevel planetary mode asked for, as the gear crate names it.
fn base_mode(p: &GearParams) -> Option<solidcraft_gear::plan::BevelPlanetMode> {
    p.bevel_planet_mode.map(|m| match m {
        GearBevelPlanetMode::Single => solidcraft_gear::plan::BevelPlanetMode::Single,
        GearBevelPlanetMode::Differential => solidcraft_gear::plan::BevelPlanetMode::Differential,
        GearBevelPlanetMode::Ring => solidcraft_gear::plan::BevelPlanetMode::Ring,
    })
}

/// What a sketch or a selection was read as: the set (and what each member became), or why it
/// can't be made with what each member became and what is wrong with it.
#[allow(clippy::large_enum_variant)]
enum Got {
    /// The set, each member, and each of the set's gears' member (its row).
    Set(Solved, Vec<GearMember>, Vec<usize>),
    Wrong {
        error: String,
        members: Vec<GearMember>,
        notes: Vec<String>,
    },
}

/// A member of [`drivetrain`]'s reading, for the reply.
fn member_of(m: &drivetrain::Member) -> GearMember {
    GearMember {
        index: m.index,
        role: m.role.to_string(),
        module: m.module,
        teeth: m.teeth,
        pitch_diameter: m.pitch_diameter,
        face_width: m.face_width,
        meshes_with: m.meshes_with.clone(),
        shaft: m.shaft,
        cluster: m.cluster,
        error: m.error.clone(),
        inferred: m.inferred,
        hand: m.hand.map(str::to_string),
        shaft_angle: m.shaft_angle,
    }
}

/// The members of a flat train sized from circles ([`sketch_rules::size_train`]): one per
/// circle, in their order.
fn train_members(sized: &sketch_rules::Sized, style: Kind) -> Vec<GearMember> {
    sized
        .members
        .iter()
        .zip(&sized.errors)
        .map(|(m, e)| GearMember {
            index: m.source,
            role: if m.ring { "internal" } else { drivetrain::Role::Gear(style).name() }.to_string(),
            module: (m.teeth > 0).then_some(m.module),
            teeth: (m.teeth > 0).then_some(m.teeth),
            pitch_diameter: (m.teeth > 0).then_some(m.pitch_diameter),
            face_width: (m.teeth > 0).then_some(m.face_width),
            meshes_with: m.meshes_with.clone(),
            shaft: None,
            cluster: m.cluster,
            error: e.clone(),
            inferred: true,
            hand: None,
            shaft_angle: None,
        })
        .collect()
}

/// The settings a reading takes from the parameters (besides what each member asks).
fn read_settings(p: &GearParams) -> solidcraft_gear::simple::Simple {
    solidcraft_gear::simple::Simple {
        module: p.module,
        face_width: p.face_width,
        helix: p.helix_angle,
        left_hand: p.hand.map(|h| h == SpiralHand::Left).or(p.helix_angle.map(|h| h < 0.0)),
        ..Default::default()
    }
}

/// A drivetrain read from 3D geometry ([`drivetrain::read`]): the set, placed where the
/// geometry is, with its bearing seats added to the keep-out body (a bearing size from
/// `bearing` or `clearance_body.bearing`).
fn read_drivetrain(cmd: &str, p: &GearParams, items: &[drivetrain::Item], bearing: Option<String>, assembly: bool) -> Result<Got> {
    let kind = p.kind.map(kind_of);
    // A tooth style for gears asked nothing else; a family asked for the whole set is each
    // gear's role.
    let (style, family) = match kind {
        Some(k) if sketch_rules::is_style(k) => (Some(k), None),
        Some(k) => (None, Some(k)),
        None => (None, None),
    };
    let items: Vec<drivetrain::Item> = items
        .iter()
        .map(|it| match (family, it.thing) {
            (Some(k), drivetrain::Thing::Circle(_)) if it.ask.role.is_none() => {
                drivetrain::Item { ask: drivetrain::Ask { role: Some(drivetrain::Role::Gear(k)), ..it.ask }, ..*it }
            }
            _ => *it,
        })
        .collect();
    let base = spec_of(&GearParams { kind: Some(gear_type(style.unwrap_or(Kind::Spur))), ..p.clone() }).map_err(|e| bad(cmd, e))?;
    let shafts = p.shafts.as_ref().and_then(|s| s.generate) != Some(false);
    let read = drivetrain::read_with(&items, style, &read_settings(p), &base, shafts);
    let members: Vec<GearMember> = read.members.iter().map(member_of).collect();
    let (Some(mut solved), None) = (read.solved, read.error.clone()) else {
        return Ok(Got::Wrong { error: read.error.unwrap_or_else(|| "the geometry makes no set".into()), members, notes: read.notes });
    };
    if !read.seats.is_empty() {
        let mut c = solved.spec.clearance_body.clone().unwrap_or_default();
        match (&c.bearing, &bearing) {
            (Some(b), Some(n)) if b.trim() != n => return Err(bad(cmd, format!("bearing {n} asked, but clearance_body.bearing is {b}"))),
            (None, Some(n)) => c.bearing = Some(n.clone()),
            (None, None) if c.bearing_size.is_none() => {
                let at: Vec<String> = members.iter().filter(|m| m.role == "bearing").map(|m| format!("member {}", m.index + 1)).collect();
                return Err(bad(
                    cmd,
                    format!(
                        "the bearings ({}) need a size: give `bearing` (a standard name such as 608), or `clearance_body.bearing`",
                        at.join(", ")
                    ),
                ));
            }
            _ => {}
        }
        c.seats.extend(read.seats.iter().map(|q| Seat::Point(*q)));
        if p.clearance_body.as_ref().and_then(|c| c.bearing_bodies).is_none() {
            c.bearing_bodies = assembly;
        }
        solved.spec.clearance_body = Some(c);
    }
    solved.notes.splice(0..0, read.notes);
    Ok(Got::Set(solved, members, read.gears))
}

/// A sketch's geometry as a drivetrain's items (world coordinates; circles, then lines, then
/// points), with their ids: a 3D sketch's drawn and included curves and points, and its flat
/// curves and points. Construction geometry is never a gear, shaft or bearing.
fn sketch_items(sk: &GearSketch) -> Vec<(String, drivetrain::Item)> {
    let item = |thing| drivetrain::Item { thing, ask: drivetrain::Ask::default() };
    let f = &sk.frame;
    let mut circles = Vec::new();
    let mut lines = Vec::new();
    let mut points = Vec::new();
    for (id, c) in &sk.circles {
        circles.push((id.clone(), item(drivetrain::Thing::Circle(drivetrain::Circle3 { c: f.world([c.c.x, c.c.y, 0.0]), n: f.z, r: c.r }))));
    }
    for (id, l) in &sk.lines {
        lines.push((
            id.clone(),
            item(drivetrain::Thing::Line(drivetrain::Line3 { a: f.world([l.a.x, l.a.y, 0.0]), b: f.world([l.b.x, l.b.y, 0.0]) })),
        ));
    }
    let drawn = if sk.has_origin { &sk.points[..sk.points.len().saturating_sub(1)] } else { &sk.points[..] };
    for (id, q) in drawn {
        points.push((id.clone(), item(drivetrain::Thing::Point(f.world([q.x, q.y, 0.0])))));
    }
    for (id, t) in &sk.things {
        let entry = (id.clone(), item(*t));
        match t {
            drivetrain::Thing::Circle(_) => circles.push(entry),
            drivetrain::Thing::Line(_) => lines.push(entry),
            drivetrain::Thing::Point(_) => points.push(entry),
        }
    }
    circles.into_iter().chain(lines).chain(points).collect()
}

/// The items `picks` names (all of them when it is left out), in the sketches' order: an
/// entity's id (in any of the sketches read), or `<sketch>/<id>` for one sketch's (its name or
/// id), when ids repeat across sketches.
fn pick_items(cmd: &str, items: Vec<(String, String, drivetrain::Item)>, picks: Option<&[Option<String>]>) -> Result<Vec<drivetrain::Item>> {
    let Some(ids) = picks else { return Ok(items.into_iter().map(|(_, _, it)| it).collect()) };
    let want: Vec<&str> = ids.iter().flatten().map(String::as_str).filter(|w| !w.is_empty()).collect();
    let hit = |sketch: &str, k: &str, w: &str| w == k || w.split_once('/').is_some_and(|(sk, id)| sk == sketch && id == k);
    if let Some(missing) = want.iter().find(|w| !items.iter().any(|(sk, k, _)| hit(sk, k, w))) {
        return Err(bad(cmd, format!("`picks`: no point, circle or line `{missing}` in the sketches read (picks come from them)")));
    }
    Ok(items.into_iter().filter(|(sk, k, _)| want.iter().any(|w| hit(sk, k, w))).map(|(_, _, it)| it).collect())
}

/// A 3D sketch curve or point (a drawn or included wire) as a drivetrain's thing: an exact arc
/// or an included circle is a pitch circle (a partial arc stands for its whole circle), a
/// straight one a shaft line, a single point a point. Other curves (splines) are none.
fn wire_thing(w: &crate::sketch::Wire) -> Option<drivetrain::Thing> {
    let v = |q: Vec3| [q.x, q.y, q.z];
    if let Some(a) = w.arc {
        return Some(drivetrain::Thing::Circle(drivetrain::Circle3 { c: v(a.center), n: v(a.normal), r: a.radius }));
    }
    if let [one] = w.exact.as_slice() {
        match &one.curve {
            solidcraft_kernel::api::record::brep::Curve::Circle { frame, radius } => {
                let (x, y) = (frame.x_axis, frame.y_axis);
                let n = [x[1] * y[2] - x[2] * y[1], x[2] * y[0] - x[0] * y[2], x[0] * y[1] - x[1] * y[0]];
                return Some(drivetrain::Thing::Circle(drivetrain::Circle3 { c: frame.origin, n, r: *radius }));
            }
            solidcraft_kernel::api::record::brep::Curve::Line { .. } => {
                let (a, b) = (w.pts.first()?, w.pts.last()?);
                return Some(drivetrain::Thing::Line(drivetrain::Line3 { a: v(*a), b: v(*b) }));
            }
            _ => {}
        }
    }
    match w.pts.as_slice() {
        [q] => Some(drivetrain::Thing::Point(v(*q))),
        [a, b] => Some(drivetrain::Thing::Line(drivetrain::Line3 { a: v(*a), b: v(*b) })),
        _ => None,
    }
}

/// A set drawn in one sketch (`sketch`), read as a whole by [`sketch_rules::read`]:
/// - a 3D sketch (one with 3D curves or points): a drivetrain ([`drivetrain::read`]): lines are
///   shafts in any direction, circles pitch circles on them, points on them bearings;
/// - `type` a tooth style (spur, helical, herringbone) or left out: the drawing decides the set
///   (one circle a gear, two touching a pair, sun/planet/ring a planetary set, more circles a gear
///   train, a circle and a line a rack, face gear, hypoid or crossed helicals, two lines from a
///   dot a bevel pair). `picks` (optional) are the ids of the points, circles and lines to read,
///   in order (the first point is the origin dot); left out, the whole sketch.
/// - `type` a family (pair, planetary, internal, rack, worm, bevel...): its own rule, `picks`
///   its slots in order, as before.
///
/// Then sized (the Simple solver for a mode, [`sketch_rules::size_train`] for a train) and
/// placed on the sketch. Construction geometry is left out.
fn from_sketch(s: &dyn Reads, cmd: &str, p: &GearParams, assembly: bool) -> Result<Got> {
    if p.axis1.is_some() || p.axis2.is_some() || p.placement.is_some() {
        return Err(bad(cmd, "give `sketch`, or `axis1` (`axis2`) or `placement`: not both"));
    }
    // Several sketches (`sketch: [a, b, ...]`): read together in model space, each through its
    // plane, as one drivetrain.
    if let Some(Value::Array(list)) = &p.sketch {
        if list.is_empty() || list.len() > 32 {
            return Err(bad(cmd, "`sketch`: a list of 1 to 32 sketches"));
        }
        let mut items: Vec<(String, String, drivetrain::Item)> = Vec::new();
        let mut names = Vec::new();
        for v in list {
            let id = s.sketch_id(Some(v), cmd, "sketch")?;
            if names.contains(&id) {
                continue;
            }
            names.push(id);
            let sk = s.gear_sketch(id).map_err(|e| bad(cmd, e))?;
            let name = super::features::sketch_key(Some(v)).unwrap_or_default();
            items.extend(sketch_items(&sk).into_iter().map(|(k, it)| (name.clone(), k, it)));
        }
        let only = pick_items(cmd, items, p.picks.as_deref())?;
        return read_drivetrain(cmd, p, &only, None, assembly);
    }
    let id = s.sketch_id(p.sketch.as_ref(), cmd, "sketch")?;
    let sk = s.gear_sketch(id).map_err(|e| bad(cmd, e))?;
    let turn = p.sketch_turn.unwrap_or([0.0; 3]);
    if turn.iter().any(|t| !t.is_finite()) {
        return Err(bad(cmd, "`sketch_turn` must be three finite angles"));
    }
    if !sk.things.is_empty() {
        let name = id.to_string();
        let items = sketch_items(&sk).into_iter().map(|(k, it)| (name.clone(), k, it)).collect();
        let only = pick_items(cmd, items, p.picks.as_deref())?;
        return read_drivetrain(cmd, p, &only, None, assembly);
    }
    let style = p.kind.map(kind_of);
    if let Some(kind) = style.filter(|k| !sketch_rules::is_style(*k)) {
        // A family named: its slots, as before.
        if !sketch_rules::sketched(kind) {
            return Err(bad(cmd, format!("a {} is not drawn from a sketch: give its numbers instead", kind.label())));
        }
        let picks = slot_picks(cmd, &sk, kind, p.picks.as_deref())?;
        let m = sketch_rules::measure(kind, &sk.drawn(), &picks).map_err(|e| bad(cmd, e))?;
        return Ok(Got::Set(solve_measured(cmd, p, &sk, m, None, turn)?, Vec::new(), Vec::new()));
    }
    // A tooth style: the whole drawing (or what is picked) read as one set.
    let view = match &p.picks {
        None => {
            if let Some((why, _)) = sk.centre_line_problem() {
                return Err(bad(cmd, why));
            }
            sk.user_drawn()
        }
        Some(ids) => picked(cmd, &sk, ids)?,
    };
    // The circles read, by their ids in the sketch (as members and errors name them).
    let circle_ids: Vec<String> = match &p.picks {
        None => sk.circles.iter().map(|(k, _)| k.clone()).collect(),
        Some(ids) => ids.iter().flatten().filter(|w| sk.index(sketch_rules::Role::Circle, w).is_some()).cloned().collect(),
    };
    match sketch_rules::read(style, &view).map_err(|e| bad(cmd, e))? {
        sketch_rules::Reading::Mode { measured, .. } => Ok(Got::Set(solve_measured(cmd, p, &sk, measured, style, turn)?, Vec::new(), Vec::new())),
        sketch_rules::Reading::Train { circles } => {
            let style = style.unwrap_or(Kind::Spur);
            let cs: Vec<sketch_rules::Circle> = circles.iter().map(|i| view.circles[*i]).collect();
            let base = spec_of(&GearParams { kind: Some(gear_type(style)), ..p.clone() }).map_err(|e| bad(cmd, e))?;
            let train: Vec<sketch_rules::TrainCircle> = cs.iter().map(|c| sketch_rules::TrainCircle::of(*c)).collect();
            let mut sized = sketch_rules::size_train(&train, style, &read_settings(p), &base);
            // Gears named by their circles' ids ("circle c3"), not their place in the train.
            let named =
                |k: usize| circles.get(k).and_then(|i| circle_ids.get(*i)).map_or_else(|| format!("gear {}", k + 1), |id| format!("circle {id}"));
            for e in sized.errors.iter_mut().flatten() {
                *e = sketch_rules::rename_gears(e, &named);
            }
            sized.error = sized.error.map(|e| sketch_rules::rename_gears(&e, &named));
            sized.notes = sized.notes.iter().map(|n| sketch_rules::rename_gears(n, &named)).collect();
            let members = train_members(&sized, style);
            let Some(mut spec) = sized.spec else {
                return Ok(Got::Wrong { error: sized.error.unwrap_or_else(|| "the circles make no gear train".into()), members, notes: sized.notes });
            };
            let origin = view.points.first().copied().unwrap_or(cs[0].c);
            let place = sketch_rules::train_placement(origin, &sk.frame, turn);
            spec.origin = [0.0; 3];
            spec.placement = Some(place);
            // Gear 1's shaft, twice (the train's other shafts are its bodies' frames).
            let gear1 = place.compose(&Frame::at([cs[0].c.x, cs[0].c.y, 0.0]));
            Ok(Got::Set(
                Solved { spec, relation: None, frames: [gear1; 2], facts: Vec::new(), notes: sized.notes, derived: Default::default() },
                members,
                (0..circles.len()).collect(),
            ))
        }
    }
}

/// The slots of family `kind` filled from `picks` (point and curve ids per slot, the origin
/// point first; null or "" leaves a slot to fill in drawing order), or all in drawing order.
fn slot_picks(cmd: &str, sk: &GearSketch, kind: Kind, picks: Option<&[Option<String>]>) -> Result<sketch_rules::Picks> {
    let slots = sketch_rules::slots(kind);
    let Some(ids) = picks else { return Ok(sketch_rules::auto_picks(kind, &sk.user_drawn())) };
    if ids.len() > slots.len() {
        return Err(bad(
            cmd,
            format!(
                "`picks`: a {} takes {} ({}), not {}",
                kind.label(),
                slots.len(),
                slots.iter().map(|s| s.label).collect::<Vec<_>>().join(", "),
                ids.len()
            ),
        ));
    }
    let mut out = vec![None; slots.len()];
    for (i, want) in ids.iter().enumerate() {
        let Some(want) = want.as_deref().filter(|w| !w.is_empty()) else { continue };
        let role = slots[i].role;
        out[i] = Some(sk.index(role, want).ok_or_else(|| {
            let what = match role {
                sketch_rules::Role::Point => "point",
                sketch_rules::Role::Circle => "circle",
                sketch_rules::Role::Line => "line",
            };
            bad(
                cmd,
                format!(
                    "`picks`: {} must be a {what} of sketch {}: there is none `{want}` (picks come from the one sketch)",
                    slots[i].label, sk.sketch
                ),
            )
        })?);
    }
    Ok(out)
}

/// The points, circles and lines picked by id (any order of roles; null or "" skipped), in the
/// order given: what a tooth style's reading reads.
fn picked(cmd: &str, sk: &GearSketch, ids: &[Option<String>]) -> Result<sketch_rules::Drawn> {
    let (mut points, mut circles, mut lines) = (Vec::new(), Vec::new(), Vec::new());
    for want in ids.iter().flatten().filter(|w| !w.is_empty()) {
        if let Some(i) = sk.index(sketch_rules::Role::Circle, want) {
            circles.push(i);
        } else if let Some(i) = sk.index(sketch_rules::Role::Line, want) {
            lines.push(i);
        } else if let Some(i) = sk.index(sketch_rules::Role::Point, want) {
            points.push(i);
        } else {
            return Err(bad(
                cmd,
                format!("`picks`: sketch {} has no standalone point, circle or line `{want}` (picks come from the one sketch)", sk.sketch),
            ));
        }
    }
    Ok(sketch_rules::subset(&sk.drawn(), &points, &circles, &lines))
}

/// A measured mode sized as the window's Simple mode sizes it and solved on the shafts the
/// drawing gives. `style`: the tooth style it was read in (helical or herringbone teeth for a
/// pair or planetary set read from circles).
fn solve_measured(cmd: &str, p: &GearParams, sk: &GearSketch, m: sketch_rules::Measured, style: Option<Kind>, turn: [f64; 3]) -> Result<Solved> {
    let kind = m.kind;
    let base = spec_of(&GearParams { kind: Some(gear_type(kind)), ..p.clone() }).map_err(|e| bad(cmd, e))?;
    // Sized as the window's Simple mode sizes it: what the drawing gives, and what the
    // parameters say besides (the shaft angle a single sketch can't show, a ratio).
    // Settings the drawing can't show are taken as given: face width, module, helix and
    // spiral, planets and starts (sizes the drawing shows win over teeth asked).
    let styled = style.is_some_and(|k| k != Kind::Spur) && kind != style.unwrap_or(Kind::Spur);
    let settings = solidcraft_gear::simple::Simple {
        shaft_angle: p.shaft_angle,
        ratio: p.ratio,
        face_width: p.face_width,
        face_width2: p.face_width2,
        module: p.module,
        helix: p.helix_angle.or(styled.then_some(20.0)),
        herringbone: p.herringbone == Some(true) || (styled && style == Some(Kind::Herringbone)),
        spiral_angle: p.spiral_angle,
        planets: p.planets,
        starts: p.starts,
        bevel_planet_mode: base_mode(p),
        ..Default::default()
    };
    let sized = solidcraft_gear::simple::solve(&sketch_rules::simple_of(&m, &settings), &base);
    if let Some(e) = sized.error {
        return Err(bad(cmd, e));
    }
    let (spec, notes) = (sized.spec, sized.notes);
    let (a1, a2) = sketch_rules::axes_for(&m, &spec, &sk.frame, turn);
    let mut solved = axes::solve(&a1, a2.as_ref(), Some(kind), &spec, &Drive::default()).map_err(|e| bad(cmd, e))?;
    // A rack lies on its drawn pitch line, not across the pinion's centre.
    if let Some(f) = sketch_rules::rack_frame(&m, &sk.frame, turn) {
        solved.frames = [f; 2];
        solved.spec.placement = Some(f);
    }
    solved.notes.extend(notes);
    Ok(solved)
}

/// A set on selected geometry (`selection`; see [`GearSelection`]), each thing resolved where it
/// is now:
/// - with a circle among them, or a gear role asked: a drivetrain ([`drivetrain::read`]):
///   circles are gears on their shafts, lines and axes shafts (or a gear on one, sized by
///   `pitch_diameter` or teeth and module), points on a shaft bearings;
/// - shafts only (sizes on them): the set they make ([`solidcraft_gear::select::set_on_shafts`]:
///   one shaft a gear, two the axis-first solver's set, three or more parallel a train, missing
///   sizes filling the spacing).
///
/// Bearings become seats of the keep-out body.
fn from_selection(s: &dyn Reads, cmd: &str, p: &GearParams, items: &[GearSelection], assembly: bool) -> Result<Got> {
    use solidcraft_gear::select::{Ask, Shaft, bearing_point, set_on_shafts};
    if p.sketch.is_some() || p.axis1.is_some() || p.axis2.is_some() || p.placement.is_some() {
        return Err(bad(cmd, "give `selection`, or `sketch`, or `axis1` (`axis2`) or `placement`: one of them"));
    }
    if items.is_empty() {
        return Err(bad(cmd, "`selection` is empty: select a shaft for the gear"));
    }
    if items.len() > 64 {
        return Err(bad(cmd, "`selection` takes 64 things at most"));
    }
    // Each thing where it is, and what it is asked to be.
    let mut read: Vec<drivetrain::Item> = Vec::with_capacity(items.len());
    let mut bearing: Option<String> = None;
    for (i, it) in items.iter().enumerate() {
        let what = format!("selection[{i}]");
        let given = [
            ("sketch point", it.point.is_some()),
            ("sketch curve", it.curve.is_some()),
            ("edge", it.edge.is_some()),
            ("face", it.face.is_some()),
            ("axis", it.axis.is_some()),
        ];
        let named: Vec<&str> = given.iter().filter(|(_, g)| *g).map(|(n, _)| *n).collect();
        if named.len() != 1 {
            let extra = if named.is_empty() { String::new() } else { format!(", not {}", named.join(" and ")) };
            return Err(bad(
                cmd,
                format!(
                    "`{what}`: give exactly one of {{sketch, point}}, {{sketch, curve}}, {{edge: [x,y,z]}}, {{face: [x,y,z]}} or {{axis}}{extra}"
                ),
            ));
        }
        if (it.point.is_some() || it.curve.is_some()) != it.sketch.is_some() {
            return Err(bad(cmd, format!("`{what}`: a sketch point or curve needs `sketch` (and `sketch` a point or curve)")));
        }
        for (name, v) in [("pitch_diameter", it.pitch_diameter), ("along", it.along), ("module", it.module), ("face_width", it.face_width)] {
            if v.is_some_and(|v| !v.is_finite() || v.abs() > 1e6 || (name != "along" && v <= 0.0)) {
                return Err(bad(cmd, format!("`{what}.{name}` must be a finite number{}", if name == "along" { "" } else { " greater than 0" })));
            }
        }
        let role = match it.role {
            Some(r) => drivetrain::Role::parse(r.name()),
            None if it.bearing.is_some() => Some(drivetrain::Role::Bearing),
            None => None,
        };
        if it.bearing.is_some() && role != Some(drivetrain::Role::Bearing) {
            return Err(bad(cmd, format!("`{what}`: only a bearing takes `bearing`")));
        }
        if role == Some(drivetrain::Role::Bearing) && (it.pitch_diameter.is_some() || it.teeth.is_some() || it.module.is_some()) {
            return Err(bad(cmd, format!("`{what}`: a bearing takes no pitch_diameter, teeth or module")));
        }
        if let Some(name) = it.bearing.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            if solidcraft_gear::hub::bearing(name).is_none() {
                return Err(bad(cmd, format!("`{what}.bearing`: no standard bearing is called {name}")));
            }
            match &bearing {
                Some(b) if b != name => {
                    return Err(bad(cmd, format!("`{what}.bearing`: the bearings of a set are one size for now: {b} and {name} given")));
                }
                _ => bearing = Some(name.to_string()),
            }
        }
        // A sketch's point, circle or line (flat or 3D), else an axis line.
        let thing = match (&it.sketch, it.curve.as_ref().or(it.point.as_ref())) {
            (Some(sk), Some(entity)) => {
                let id = s.sketch_id(Some(sk), cmd, &what)?;
                let gs = s.gear_sketch(id).map_err(|e| bad(cmd, format!("`{what}`: {e}")))?;
                let found = sketch_items(&gs).into_iter().find(|(k, _)| k == entity).map(|(_, t)| t.thing);
                match found {
                    Some(t) => t,
                    // The sketch's own origin and other points the drawing reads as none.
                    None => {
                        let a = axis_of(s, &GearAxis(json!({"sketch": sk, "point": it.point, "curve": it.curve})), cmd, &what)?;
                        if it.point.is_some() {
                            drivetrain::Thing::Point(a.origin)
                        } else {
                            drivetrain::Thing::Line(drivetrain::Line3 { a: a.origin, b: bearing_point(&a, 1.0) })
                        }
                    }
                }
            }
            _ => {
                let v = if let Some(e) = &it.edge {
                    json!({"edge": e})
                } else if let Some(f) = &it.face {
                    json!({"face": f})
                } else {
                    it.axis.clone().unwrap_or(Value::Null)
                };
                let a = axis_of(s, &GearAxis(v), cmd, &what)?;
                drivetrain::Thing::Line(drivetrain::Line3 { a: a.origin, b: bearing_point(&a, 1.0) })
            }
        };
        if matches!(thing, drivetrain::Thing::Point(_) | drivetrain::Thing::Circle(_)) && it.along.is_some() {
            return Err(bad(cmd, format!("`{what}.along`: `along` is for a gear or bearing on a shaft line; a point or circle sits where it is")));
        }
        // This row's own shaft setting.
        let own = p.shafts.as_ref().and_then(|s| s.overrides.as_ref()).and_then(|o| o.iter().find(|o| o.index == it.index.unwrap_or(i)));
        read.push(drivetrain::Item {
            thing,
            ask: drivetrain::Ask {
                role,
                module: it.module,
                teeth: it.teeth,
                face_width: it.face_width,
                pitch_diameter: it.pitch_diameter,
                along: it.along,
                helix: it.helix_angle,
                herringbone: it.herringbone,
                shaft_body: own.and_then(|o| o.enabled),
                shaft_diameter: own.and_then(|o| o.diameter),
                sides: None,
            },
        });
    }
    // A sketch point that is no bearing (not asked to be one, and on no selected shaft line, or
    // given a gear's size or role) is the shaft through it normal to its sketch, as it is
    // without circles.
    let lines: Vec<drivetrain::Line3> = read.iter().filter_map(|it| if let drivetrain::Thing::Line(l) = it.thing { Some(l) } else { None }).collect();
    for (i, it) in items.iter().enumerate() {
        let drivetrain::Thing::Point(q) = read[i].thing else { continue };
        if it.sketch.is_none() || it.point.is_none() || read[i].ask.role == Some(drivetrain::Role::Bearing) {
            continue;
        }
        let sized = it.pitch_diameter.is_some() || it.teeth.is_some() || it.module.is_some() || read[i].ask.role.is_some();
        let on_line = lines.iter().any(|l| solidcraft_gear::placement::on_line(l, q, 1e-6));
        if sized || !on_line {
            let a = axis_of(s, &GearAxis(json!({"sketch": it.sketch, "point": it.point})), cmd, &format!("selection[{i}]"))?;
            read[i].thing = drivetrain::Thing::Line(drivetrain::Line3 { a: a.origin, b: bearing_point(&a, 1.0) });
        }
    }
    // Circles, or gears asked by role: a drivetrain.
    let drivetrain = read.iter().any(|it| {
        matches!(it.thing, drivetrain::Thing::Circle(_))
            || it.ask.role.is_some_and(|r| !matches!(r, drivetrain::Role::Shaft | drivetrain::Role::Bearing))
    });
    if drivetrain {
        // A spiral angle asked of a bevel member is the set's.
        let spiral = items.iter().find_map(|it| it.spiral_angle);
        let p = GearParams { spiral_angle: p.spiral_angle.or(spiral), ..p.clone() };
        // Members by their rows.
        let row = |pos: usize| items.get(pos).and_then(|it| it.index).unwrap_or(pos);
        // A selected shaft given no size between the gears: the gear filling the spacing.
        let filled = drivetrain::fill_unsized_shafts(&mut read);
        return Ok(match read_drivetrain(cmd, &p, &read, bearing, assembly)? {
            Got::Set(mut solved, members, rows) => {
                solved.notes.splice(0..0, filled);
                Got::Set(solved, members.into_iter().map(|m| by_row(m, &row)).collect(), rows.into_iter().map(row).collect())
            }
            Got::Wrong { error, members, mut notes } => {
                notes.splice(0..0, filled);
                Got::Wrong { error, members: members.into_iter().map(|m| by_row(m, &row)).collect(), notes }
            }
        });
    }
    // Shafts with sizes (and bearings on them or at points): the set the shafts make.
    let mut shafts: Vec<Shaft> = Vec::new();
    let mut along: Option<f64> = None;
    let mut seats: Vec<Seat> = Vec::new();
    for (i, it) in read.iter().enumerate() {
        let what = format!("selection[{i}]");
        let axis = |l: &drivetrain::Line3| Axis::new(l.a, [l.b[0] - l.a[0], l.b[1] - l.a[1], l.b[2] - l.a[2]]);
        match (it.thing, it.ask.role) {
            (drivetrain::Thing::Point(q), _) if it.ask.role == Some(drivetrain::Role::Bearing) => seats.push(Seat::Point(q)),
            (drivetrain::Thing::Line(l), Some(drivetrain::Role::Bearing)) => {
                let a = axis(&l).ok_or_else(|| bad(cmd, format!("`{what}` has no direction")))?;
                seats.push(Seat::Point(bearing_point(&a, it.ask.along.unwrap_or(0.0))));
            }
            (drivetrain::Thing::Point(q), _) => {
                // A sketch point is the shaft through it, normal to its sketch.
                let a = axis_of(s, &GearAxis(json!({"sketch": items[i].sketch, "point": items[i].point})), cmd, &what)?;
                let _ = q;
                shafts.push(Shaft { axis: a, pitch_diameter: it.ask.pitch_diameter, teeth: it.ask.teeth });
                along.get_or_insert(0.0);
            }
            (drivetrain::Thing::Line(l), _) => {
                let a = axis(&l).ok_or_else(|| bad(cmd, format!("`{what}` has no direction")))?;
                let at = it.ask.along.unwrap_or(0.0);
                match along {
                    None => along = Some(at),
                    Some(first) if it.ask.along.is_some() && (at - first).abs() > 1e-9 => {
                        return Err(bad(
                            cmd,
                            format!("`{what}.along`: meshing gears sit at one place along their shafts: give `along` on the first shaft only"),
                        ));
                    }
                    _ => {}
                }
                shafts.push(Shaft { axis: a, pitch_diameter: it.ask.pitch_diameter, teeth: it.ask.teeth });
            }
            // (Circles are read as a drivetrain above: none come here.)
            (drivetrain::Thing::Circle(_), _) => continue,
        }
    }
    let kind = p.kind.map(kind_of);
    let mut base = spec_of(&GearParams { kind: Some(gear_type(kind.unwrap_or(Kind::Spur))), ..p.clone() }).map_err(|e| bad(cmd, e))?;
    if !seats.is_empty() {
        let mut c = base.clearance_body.clone().unwrap_or_default();
        match (&c.bearing, &bearing) {
            (Some(b), Some(n)) if b.trim() != n => {
                return Err(bad(cmd, format!("`selection`: bearing {n} selected, but clearance_body.bearing is {b}")));
            }
            (None, Some(n)) => c.bearing = Some(n.clone()),
            (None, None) if c.bearing_size.is_none() => {
                return Err(bad(
                    cmd,
                    "`selection`: the bearings need a size: give `bearing` (a standard name such as 608) on one of them, or `clearance_body.bearing`",
                ));
            }
            _ => {}
        }
        c.seats.extend(seats);
        // Bodies for the bearings with an assembly, unless asked otherwise.
        if p.clearance_body.as_ref().and_then(|c| c.bearing_bodies).is_none() {
            c.bearing_bodies = assembly;
        }
        base.clearance_body = Some(c);
    }
    let ask = Ask {
        kind,
        module: p.module,
        ratio: p.ratio,
        along: along.or(p.along).unwrap_or(0.0),
        face_width: p.face_width,
        helix: p.helix_angle,
        left_hand: p.hand == Some(SpiralHand::Left) || p.helix_angle.is_some_and(|h| h < 0.0),
    };
    Ok(Got::Set(set_on_shafts(&shafts, &ask, &base).map_err(|e| bad(cmd, e))?, Vec::new(), Vec::new()))
}

/// A member reported by its row (`index`) instead of its place in the selection.
fn by_row(mut m: GearMember, row: &dyn Fn(usize) -> usize) -> GearMember {
    m.index = row(m.index);
    m.meshes_with = m.meshes_with.into_iter().map(row).collect();
    m.shaft = m.shaft.map(row);
    m
}

/// The shafts built with the set, where its gears touch, and each gear's shape without teeth,
/// for the reply (members by row).
fn shafts_and_contacts(asked: &Asked, plan: &Plan) -> (Vec<GearShaftInfo>, Vec<GearContact>, Vec<GearOutline>) {
    let row = |g: usize| asked.rows.get(g).copied().unwrap_or(g);
    let shafts = plan
        .shafts
        .iter()
        .enumerate()
        .map(|(k, sh)| {
            let gears: Vec<usize> = sh.gears.iter().map(|g| row(*g)).collect();
            let line = gears.iter().find_map(|g| asked.members.iter().find(|m| m.index == *g).and_then(|m| m.shaft));
            GearShaftInfo {
                index: k,
                name: plan.bodies.get(sh.body).map(|b| b.name.clone()),
                diameter: Some(sh.diameter),
                length: Some(sh.length),
                gears,
                line,
            }
        })
        .collect();
    let contacts = plan.contacts.iter().map(|c| GearContact { a: c.from, b: (c.from != c.to).then_some(c.to) }).collect();
    let outlines = plan
        .shapes
        .iter()
        .map(|sh| GearOutline {
            index: row(sh.member),
            center: sh.center,
            axis: sh.axis,
            face_width: sh.face,
            pitch_diameter: sh.pitch_diameter,
            tip_diameter: sh.tip_diameter,
            root_diameter: sh.root_diameter,
            apex: sh.apex,
            toe_pitch_diameter: sh.toe_pitch_diameter,
        })
        .collect();
    (shafts, contacts, outlines)
}

/// What a request asks for: the set and its plan, or (read from a sketch or a selection) why
/// it can't be made, member by member.
#[allow(clippy::large_enum_variant)]
enum Read {
    Set(Asked, Plan),
    Wrong { error: String, members: Vec<GearMember>, notes: Vec<String>, items: Option<Box<items::Items>> },
}

fn ask_read(s: &dyn Reads, cmd: &str, p: &Value) -> Result<Read> {
    let _span = solidcraft_profile::span("gear", "ask");
    let params = read(cmd, p)?;
    // A drivetrain of gear items: planned whole.
    if let Some(list) = &params.items {
        let (it, plan, spec) = planned_items(s, cmd, p, &params, list)?;
        let notes = it.system.notes.clone();
        if let Some(error) = it.system.error.clone() {
            return Ok(Read::Wrong { error, members: Vec::new(), notes, items: Some(Box::new(it)) });
        }
        return Ok(Read::Set(Asked { spec, solved: None, members: Vec::new(), rows: Vec::new(), items: Some(Box::new(it)) }, plan));
    }
    let got = if let Some(items) = &params.selection {
        Some(from_selection(s, cmd, &params, items, assembly::wanted(p))?)
    } else if params.sketch.is_some() {
        Some(from_sketch(s, cmd, &params, assembly::wanted(p))?)
    } else {
        None
    };
    match got {
        Some(Got::Set(solved, members, rows)) => {
            let asked = Asked { spec: solved.spec.clone(), solved: Some(solved), members, rows, items: None };
            let plan = solidcraft_gear::plan(&asked.spec).map_err(|e| bad(cmd, e))?;
            return Ok(Read::Set(asked, plan));
        }
        Some(Got::Wrong { error, members, notes }) => return Ok(Read::Wrong { error, members, notes, items: None }),
        None => {}
    }
    let asked = match axes_of(s, cmd, &params)? {
        None => Asked { spec: spec_of(&params).map_err(|e| bad(cmd, e))?, solved: None, members: Vec::new(), rows: Vec::new(), items: None },
        Some((a1, a2)) => {
            let solved = solve_on(&params, &a1, a2.as_ref()).map_err(|e| bad(cmd, e))?;
            Asked { spec: solved.spec.clone(), solved: Some(solved), members: Vec::new(), rows: Vec::new(), items: None }
        }
    };
    let plan = solidcraft_gear::plan(&asked.spec).map_err(|e| bad(cmd, e))?;
    Ok(Read::Set(asked, plan))
}

/// Drivetrains of items planned before, by [`items_key`]: the dialog's `gear.calculate`, OK's
/// `gear.create` and the Gears feature's first evaluation read the same request from the same
/// sketches, and each planned the whole drivetrain again (seconds for a set of bevels and
/// hypoids). A plan is a function of what it reads, so the same reading gives the plan made
/// before.
static PLANNED: std::sync::Mutex<std::collections::VecDeque<(u64, (items::Items, Plan, Spec))>> =
    std::sync::Mutex::new(std::collections::VecDeque::new());

/// How many plans [`PLANNED`] keeps: the last few edits', with room for an undo.
const PLANNED_KEPT: usize = 8;

/// [`items::plan`], or the plan made before from the same reading.
fn planned_items(
    s: &dyn Reads,
    cmd: &str,
    p: &Value,
    params: &GearParams,
    list: &[crate::schema::gear::GearItemParams],
) -> Result<(items::Items, Plan, Spec)> {
    let key = items_key(s, cmd, p);
    if let Some(key) = key {
        let mut kept = PLANNED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(at) = kept.iter().position(|(k, _)| *k == key)
            && let Some(entry) = kept.remove(at)
        {
            let plan = entry.1.clone();
            kept.push_front(entry);
            return Ok(plan);
        }
    }
    let planned = items::plan(s, cmd, params, list)?;
    if let Some(key) = key {
        let mut kept = PLANNED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        kept.push_front((key, planned.clone()));
        kept.truncate(PLANNED_KEPT);
    }
    Ok(planned)
}

/// Keeps `asked`'s plan as the plan of `request`: the request as a Gears feature keeps it (its
/// sketches by id, its axes as lines: the same reading), so the feature's first evaluation
/// takes the plan `gear.create` or `gear.update` made.
fn prime_items(s: &dyn Reads, cmd: &str, request: &Value, asked: &Asked, plan: &Plan) {
    let (Some(it), Some(key)) = (&asked.items, items_key(s, cmd, request)) else { return };
    let mut kept = PLANNED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    kept.retain(|(k, _)| *k != key);
    kept.push_front((key, ((**it).clone(), plan.clone(), asked.spec.clone())));
    kept.truncate(PLANNED_KEPT);
}

/// What a request of items reads, hashed: the request, and each sketch it names (its id, its
/// name, its plane and its solved geometry). `None` (not kept) when it picks an edge or a face,
/// whose place is the model's, or names a sketch that isn't there.
fn items_key(s: &dyn Reads, cmd: &str, p: &Value) -> Option<u64> {
    fn walk(v: &Value, out: &mut Vec<Value>) -> bool {
        match v {
            Value::Object(o) => {
                if ["edge", "face"].iter().any(|k| o.get(*k).is_some_and(|x| !x.is_null())) {
                    return false;
                }
                // An axis named (a construction axis) is read where it is now, which the key
                // doesn't hold; the world's axes by letter stay where they are.
                let named_axis = |x: &Value| x.as_str().is_some_and(|a| !matches!(a.to_ascii_uppercase().as_str(), "X" | "Y" | "Z"));
                if ["axis", "axis1", "axis2"].iter().any(|k| o.get(*k).is_some_and(named_axis)) {
                    return false;
                }
                if let Some(sk) = o.get("sketch").filter(|x| x.is_number() || x.is_string()) {
                    out.push(sk.clone());
                }
                o.values().all(|x| walk(x, out))
            }
            Value::Array(a) => a.iter().all(|x| walk(x, out)),
            _ => true,
        }
    }
    let mut named = Vec::new();
    if !walk(p, &mut named) {
        return None;
    }
    let mut ids: Vec<u64> = named.iter().map(|v| s.sketch_id(Some(v), cmd, "sketch").ok()).collect::<Option<_>>()?;
    ids.sort_unstable();
    ids.dedup();
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    p.to_string().hash(&mut h);
    for id in ids {
        let ss = s.solved(id)?;
        (id, s.sketch_name(id), format!("{:?}{:?}", ss.plane, ss.sketch)).hash(&mut h);
    }
    Some(h.finish())
}

fn ask(s: &dyn Reads, cmd: &str, p: &Value) -> Result<(Asked, Plan)> {
    match ask_read(s, cmd, p)? {
        Read::Set(asked, plan) => Ok((asked, plan)),
        Read::Wrong { error, .. } => Err(bad(cmd, error)),
    }
}

fn fact_of(f: &Fact) -> GearFact {
    GearFact {
        label: f.label.clone(),
        value: f.value,
        unit: match f.unit {
            Unit::Mm => "mm",
            Unit::Deg => "deg",
            Unit::None => "",
        }
        .into(),
    }
}

/// The set's numbers: what its axes fixed first, then the plan's.
fn facts(asked: &Asked, plan: &Plan) -> Vec<GearFact> {
    asked.solved.iter().flat_map(|s| s.facts.iter()).chain(plan.facts.iter()).map(fact_of).collect()
}

fn notes(asked: &Asked) -> Vec<String> {
    asked.solved.as_ref().map(|s| s.notes.clone()).unwrap_or_default()
}

fn reply<T: serde::Serialize>(cmd: &str, r: T) -> Result<Value> {
    serde_json::to_value(r).map_err(|e| bad(cmd, e.to_string()))
}

fn calculate(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "gear.calculate";
    match ask_read(s, cmd, p)? {
        Read::Set(asked, plan) => {
            let (shafts, contacts, outlines) = shafts_and_contacts(&asked, &plan);
            let mut r = GearResult {
                facts: facts(&asked, &plan),
                warnings: plan.warnings.clone(),
                notes: notes(&asked),
                // (A drivetrain of items is no one gear.create type: its items are the request.)
                params: asked.items.is_none().then(|| params_of(&asked.spec)),
                members: asked.members.clone(),
                shafts,
                contacts,
                outlines,
                ..GearResult::default()
            };
            if let Some(it) = &asked.items {
                items::fill(&mut r, it, &plan, None);
            }
            reply(cmd, r)
        }
        // What is wrong with an item drivetrain: per gear and per link, for the dialog.
        Read::Wrong { error, notes, items: Some(it), .. } => {
            let mut r = GearResult { notes, ..GearResult::default() };
            items::fill(&mut r, &it, &Plan::default(), None);
            r.error = Some(error);
            reply(cmd, r)
        }
        // What each member became and what is wrong with it, for a front end to show.
        Read::Wrong { error, members, notes, .. } => reply(cmd, GearResult { warnings: vec![error], notes, members, ..GearResult::default() }),
    }
}

fn relation_of(rel: Option<&Relation>) -> GearRelation {
    let mut r = GearRelation {
        kind: rel.map(Relation::name).unwrap_or("single").into(),
        text: rel.map(Relation::describe).unwrap_or_else(|| "one axis".into()),
        distance: None,
        angle: None,
        apex: None,
        foot1: None,
        foot2: None,
    };
    match rel {
        Some(Relation::Parallel { distance, foot1, foot2 }) => (r.distance, r.foot1, r.foot2) = (Some(*distance), Some(*foot1), Some(*foot2)),
        Some(Relation::Intersecting { angle, apex }) => (r.angle, r.apex) = (Some(*angle), Some(*apex)),
        Some(Relation::Skew { angle, offset, foot1, foot2 }) => {
            (r.angle, r.distance, r.foot1, r.foot2) = (Some(*angle), Some(*offset), Some(*foot1), Some(*foot2))
        }
        _ => {}
    }
    r
}

/// The `gear.create` names of the parameters a solve decided.
fn derived_names(d: &axes::Derived) -> Vec<String> {
    [
        (d.module, "module"),
        (d.teeth, "teeth"),
        (d.teeth2, "teeth2"),
        (d.starts, "starts"),
        (d.center_distance, "center_distance"),
        (d.shaft_angle, "shaft_angle"),
        (d.offset, "offset"),
        (d.helix, "helix_angle"),
        (d.worm_diameter, "worm_diameter"),
        (d.shift, "profile_shift"),
    ]
    .iter()
    .filter(|(on, _)| *on)
    .map(|(_, n)| n.to_string())
    .collect()
}

fn from_axes(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "gear.from_axes";
    let params = read(cmd, p)?;
    let Some((a1, a2)) = axes_of(s, cmd, &params)? else { return Err(bad(cmd, "`axis1` is required")) };
    let line = |a: &Axis| GearAxisLine { origin: a.origin, dir: a.dir };
    // As the solver sees them: swapped when asked.
    let rel = a2.as_ref().map(|a2| if params.swap_axes == Some(true) { axes::relate(a2, &a1) } else { axes::relate(&a1, a2) });
    let candidates = axes::candidates(rel.as_ref())
        .into_iter()
        .map(|c| GearCandidate { kind: gear_type(c.kind), label: c.kind.label().into(), fits: c.fits, natural: c.natural, reason: c.reason })
        .collect();
    let mut out = GearAxesResult {
        axis1: line(&a1),
        axis2: a2.as_ref().map(line),
        relation: relation_of(rel.as_ref()),
        candidates,
        kind: gear_type(kind_for(&params, &a1, a2.as_ref())),
        error: None,
        params: None,
        derived: Vec::new(),
        frames: Vec::new(),
        facts: Vec::new(),
        warnings: Vec::new(),
        notes: Vec::new(),
    };
    match solve_on(&params, &a1, a2.as_ref()).and_then(|solved| solidcraft_gear::plan(&solved.spec).map(|plan| (solved, plan))) {
        Err(e) => out.error = Some(e),
        Ok((solved, plan)) => {
            out.params = Some(explicit_params(&solved.spec));
            out.derived = derived_names(&solved.derived);
            out.frames = solved.frames.iter().map(|f| GearFrame { origin: f.origin, x: f.x, z: f.z }).collect();
            out.warnings = plan.warnings.clone();
            let asked = Asked { spec: solved.spec.clone(), solved: Some(solved), members: Vec::new(), rows: Vec::new(), items: None };
            out.facts = facts(&asked, &plan);
            out.notes = notes(&asked);
        }
    }
    reply(cmd, out)
}

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "gear.create";
    // `sketch: "new"`: the drawing made first, in this step; the set is then made from it.
    let drawn = sketch_link::new_sketch(s, cmd, p)?;
    let p = drawn.as_ref().unwrap_or(p);
    let (asked, plan) = ask(s, cmd, p)?;
    let sketch_print = sketch_link::sketch_print(s, p);
    let spec = &asked.spec;
    if s.active_sketch.is_some() {
        return Err(bad(cmd, "finish the sketch being edited first"));
    }
    let mut warnings = plan.warnings.clone();
    let group_name = if !spec.name.trim().is_empty() {
        spec.name.trim().to_string()
    } else if spec.rack_pinion {
        "Rack and pinion".to_string()
    } else if spec.train.is_some() {
        "Gear train".to_string()
    } else {
        kind_title(spec.kind).to_string()
    };
    let mut request = if p.is_object() { p.clone() } else { json!({}) };
    if asked.items.is_some() && !feature::wanted(cmd, &request)? {
        return Err(bad(cmd, "a drivetrain of `items` is one Gears feature: leave `build` out (teeth drawn as formulas are not made for it)"));
    }
    if feature::wanted(cmd, &request)? {
        return feature::create(s, cmd, &asked, &plan, group_name, request, warnings, sketch_print);
    }
    let (mode, notes_eq) = equations::Mode::of(s, cmd, &request, spec, &plan, &group_name, true)?;
    warnings.extend(notes_eq);
    if let Some(prefix) = &mode.prefix {
        // Kept with the set, so an update names the same parameters.
        request["parameter_prefix"] = json!(prefix);
    }
    let mut bodies = build_set(s, &plan, &[], &mut warnings, &mode)?;
    // Every body has the generator's own name.
    for b in &mut bodies {
        b.auto = Some(b.name.clone());
    }
    let features: Vec<u64> = bodies.iter().flat_map(BodyRecord::features).collect();
    let group = if features.is_empty() {
        None
    } else {
        let r = s.execute("timeline.group", &json!({"name": group_name, "features": features}))?;
        r.get("group").and_then(Value::as_u64)
    };
    let made = bodies.iter().map(|b| b.name.clone()).collect();
    let clearance = clearance_name(&plan, &bodies);
    // Components, joints and motion links, when asked for: in this undo step and the set's folder.
    let mut built = None;
    if assembly::wanted(&request) && group.is_some() {
        let names: Vec<String> = bodies.iter().take(plan.bodies.len()).map(|b| b.name.clone()).collect();
        built = Some(assembly::sync(
            s,
            &plan,
            spec.kind,
            &group_name,
            &names,
            clearance.as_deref(),
            group,
            None,
            assembly::driver(&request),
            &mut warnings,
        )?);
    }
    let (assembly_record, assembly_made) = built.map_or((None, None), |(r, m)| (Some(r), Some(m)));
    if let Some(group) = group {
        keep(
            s,
            &Record {
                version: RECORD_VERSION,
                group,
                name: group_name,
                request,
                params: params_of(spec),
                bodies,
                assembly: assembly_record,
                sketch_print,
                feature: None,
            },
            &mut warnings,
        );
    }
    let (shafts, contacts, outlines) = shafts_and_contacts(&asked, &plan);
    reply(
        cmd,
        GearResult {
            bodies: made,
            group,
            clearance,
            assembly: assembly_made,
            facts: facts(&asked, &plan),
            warnings,
            notes: notes(&asked),
            members: asked.members.clone(),
            shafts,
            contacts,
            outlines,
            ..GearResult::default()
        },
    )
}

// ---------------------------------------------------------------------------------------------
// The sets a design keeps: what each was made from and of, so it can be regenerated
// ---------------------------------------------------------------------------------------------

/// Where the sets are kept in the design's plugin data: `gear-generator/sets/<folder id>.json`.
const STORE: &str = "gear-generator/sets/";
const RECORD_VERSION: u32 = 1;

/// A sketch a step was built from: its id, and what its plane and outline were made from, so an
/// update leaves the ones that did not change alone.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct SketchRecord {
    id: u64,
    plane: String,
    geometry: String,
}

/// One build step as made: its kind ([`StepDef::shape`]), the feature and its command and
/// parameters, and its sketches. A step the kernel refused and the build left out (a bevel's
/// cone trim) has the shape "skipped" and no feature.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct StepRecord {
    shape: String,
    command: String,
    #[serde(default)]
    feature: Option<u64>,
    #[serde(default)]
    params: Value,
    #[serde(default)]
    sketches: Vec<SketchRecord>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct BodyRecord {
    /// The body's name when it was made (it may have been renamed since: [`current_names`]).
    name: String,
    steps: Vec<StepRecord>,
    /// The name the generator gave it (from its tooth count and type, "Gear z32"), when it was
    /// last made or updated: a body still called that was not renamed by the user, so an update
    /// renames it to the new set's name ("Gear z40"). `None` in records from before: `name`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    auto: Option<String>,
}

impl BodyRecord {
    /// The body's sketches and features, in build order.
    fn features(&self) -> Vec<u64> {
        self.steps.iter().flat_map(|step| step.sketches.iter().map(|k| k.id).chain(step.feature)).collect()
    }
}

/// A gear set as the design keeps it.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Record {
    version: u32,
    /// The timeline folder made for the set.
    group: u64,
    name: String,
    /// The parameters as given.
    request: Value,
    /// The set they came to, as explicit `gear.create` parameters.
    params: Value,
    bodies: Vec<BodyRecord>,
    /// The components and joints made of the set (`assembly: true`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    assembly: Option<assembly::AssemblyRecord>,
    /// Made from a sketch: what the sketch rules read from it then ([`sketch_link::sketch_print`]);
    /// the set follows the sketch when it reads differently.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sketch_print: Option<String>,
    /// Built by one Gears feature (`build: feature`, [`feature`]): its id, which is also
    /// `group`. Its bodies have no steps of their own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    feature: Option<u64>,
}

impl Record {
    fn features(&self) -> Vec<u64> {
        if let Some(f) = self.feature {
            return vec![f];
        }
        self.bodies.iter().flat_map(BodyRecord::features).collect()
    }
}

fn record_key(group: u64) -> String {
    format!("{STORE}{group}.json")
}

/// A kept record: its JSON bytes (a design from before binary plugin data kept them as base64
/// text, which is decoded as the design opens).
fn decode(data: &solidcraft_doc::blob::Blob) -> Option<Record> {
    serde_json::from_slice::<Record>(data.as_bytes()).ok().filter(|r| r.version == RECORD_VERSION)
}

/// The sets the design keeps whose features (some of them at least) are still there.
fn records(doc: &Document) -> Vec<Record> {
    doc.plugin_data
        .iter()
        .filter(|(key, _)| key.starts_with(STORE))
        .filter_map(|(_, data)| decode(data))
        .filter(|r| r.features().iter().any(|f| doc.feature(*f).is_some()))
        .map(|r| renamed(doc, r))
        .collect()
}

/// A Gears feature's record with its bodies called what the feature calls them now: a body the
/// user renamed since the set was last made keeps its place, component and joint (the record
/// names them as they were called then).
fn renamed(doc: &Document, mut rec: Record) -> Record {
    let Some(names) = rec.feature.and_then(|f| doc.feature(f)).map(|f| f.body_names.clone()) else { return rec };
    // Every old name with its new one first, then each name in the assembly looked up once: two
    // bodies that swapped names swap them there too.
    let mut moves: Vec<(String, String)> = Vec::new();
    for (b, now) in rec.bodies.iter_mut().zip(&names) {
        if now.is_empty() || b.name == *now {
            continue;
        }
        moves.push((std::mem::replace(&mut b.name, now.clone()), now.clone()));
    }
    let new_name = |old: &str| moves.iter().find(|(was, _)| was == old).map(|(_, now)| now.clone());
    if let Some(a) = rec.assembly.as_mut() {
        for m in &mut a.members {
            if let Some(now) = new_name(&m.body) {
                m.body = now;
            }
        }
        if let Some(k) = a.keep_out.as_mut()
            && let Some(now) = new_name(&k.0)
        {
            k.0 = now;
        }
    }
    rec
}

/// Keeps `rec` with the design, and forgets the sets whose features are all gone.
fn keep(s: &mut Session, rec: &Record, warnings: &mut Vec<String>) {
    let key = record_key(rec.group);
    let dead: Vec<String> = s
        .doc
        .plugin_data
        .iter()
        .filter(|(k, _)| k.starts_with(STORE) && **k != key)
        // (A record this build can't read is another version's: it stays.)
        .filter(|(_, data)| decode(data).is_some_and(|r| !r.features().iter().any(|f| s.doc.feature(*f).is_some())))
        .map(|(k, _)| k.clone())
        .collect();
    let Ok(bytes) = serde_json::to_vec(rec) else { return };
    let doc = s.doc_mut();
    for k in dead {
        doc.plugin_data.remove(&k);
    }
    if doc.plugin_data.len() >= solidcraft_doc::plugin_data::MAX_FILES && !doc.plugin_data.contains_key(&key) {
        warnings.push("the design holds too much plugin data to keep this set's parameters: it can't be reopened in the Gear Generator".into());
        return;
    }
    doc.plugin_data.insert(key, bytes.into());
}

/// The names the set's bodies have now: a body follows the feature that made it through a
/// rename.
fn current_names(s: &Session, rec: &Record) -> Vec<String> {
    if let Some(f) = rec.feature {
        return feature::current_names(s, f, rec);
    }
    let state = s.model.state();
    rec.bodies
        .iter()
        .map(|b| {
            let made_by = b.steps.first().and_then(|step| step.feature);
            made_by.and_then(|f| state.bodies.iter().find(|body| body.feature == f)).map(|body| body.name.clone()).unwrap_or_else(|| b.name.clone())
        })
        .collect()
}

fn set_of(s: &Session, rec: &Record) -> GearSet {
    let name = s.doc.timeline_groups.iter().find(|g| g.id == rec.group).map(|g| g.name.clone());
    let name = name.or_else(|| rec.feature.and_then(|f| s.doc.feature(f)).map(|f| f.name.clone())).unwrap_or_else(|| rec.name.clone());
    GearSet {
        group: rec.group,
        feature: rec.feature,
        name,
        bodies: current_names(s, rec),
        features: rec.features(),
        request: rec.request.clone(),
        params: rec.params.clone(),
        sketch: rec.sketch_print.as_ref().and_then(|_| sketch_link::sketch_of(s, &rec.request)),
        sketch_changed: sketch_link::sketch_changed(s, rec),
    }
}

/// Every gear set kept in the session's design, for front ends.
pub fn sets(s: &Session) -> Vec<GearSet> {
    records(&s.doc).iter().map(|r| set_of(s, r)).collect()
}

/// The gear set something selected belongs to (a body, a face, edge or vertex of one, one of its
/// sketches and features, or a component of its assembly), for front ends: what "edit this
/// gear" means.
pub fn selected_set(s: &Session) -> Option<GearSet> {
    use crate::Sel;
    let kept = records(&s.doc);
    let all: Vec<GearSet> = kept.iter().map(|r| set_of(s, r)).collect();
    // The set whose assembly holds a component, or whose features its components' transfers are.
    let of_component = |component: u64| kept.iter().position(|r| r.assembly.as_ref().is_some_and(|a| a.holds(component))).map(|i| all[i].clone());
    s.selection.iter().find_map(|sel| match sel {
        Sel::Body { name } | Sel::Face { body: name, .. } | Sel::Edge { body: name, .. } | Sel::Vertex { body: name, .. } => {
            all.iter().find(|set| set.bodies.contains(name)).cloned()
        }
        Sel::Feature { id } => all.iter().find(|set| set.features.contains(id)).cloned(),
        Sel::Occurrence { path } => {
            path.iter().rev().find_map(|o| s.doc.occurrences.iter().find(|k| k.id == *o).and_then(|k| of_component(k.component)))
        }
        _ => None,
    })
}

fn find(s: &Session, cmd: &str, group: Option<u64>, body: Option<&str>) -> Result<Record> {
    let all = records(&s.doc);
    let found = match (group, body) {
        (Some(group), _) => all.into_iter().find(|r| r.group == group || r.feature == Some(group)),
        (None, Some(body)) => all.into_iter().find(|r| current_names(s, r).iter().any(|n| n == body)),
        (None, None) => return Err(bad(cmd, "`group` (the set's timeline folder or Gears feature) or `body` (one of its bodies) is required")),
    };
    found.ok_or_else(|| bad(cmd, "no gear set there: only a set made by gear.create and kept with the design can be inspected or updated"))
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "gear.inspect";
    let q: GearInspectParams = serde_json::from_value(if p.is_null() { json!({}) } else { p.clone() }).map_err(|e| bad(cmd, e.to_string()))?;
    let sets = if q.group.is_none() && q.body.is_none() { sets(s) } else { vec![set_of(s, &find(s, cmd, q.group, q.body.as_deref())?)] };
    reply(cmd, GearInspectResult { sets })
}

/// Why the set can't be regenerated in place (`None`: it can): the new plan has other bodies or
/// steps than the ones that were built, or something that was built is gone.
fn must_rebuild(s: &Session, rec: &Record, plan: &Plan, mode: &equations::Mode) -> Option<String> {
    let all = built_bodies(plan);
    if rec.bodies.len() != all.len() {
        let n = |k: usize| if k == 1 { "1 body".to_string() } else { format!("{k} bodies") };
        return Some(format!("the set had {} and now has {}", n(rec.bodies.len()), all.len()));
    }
    for (old, new) in rec.bodies.iter().zip(&all) {
        if old.steps.len() != new.steps.len() {
            return Some(format!("{} was built in {} steps and now takes {}", old.name, old.steps.len(), new.steps.len()));
        }
        for (i, (was, step)) in old.steps.iter().zip(&new.steps).enumerate() {
            let def = step_def(new, i, step, 0.0, mode);
            if was.shape != def.shape || was.sketches.len() != def.sketches.len() {
                return Some(format!("{}: step {} was a {} and is now a {}", old.name, i + 1, was.shape, def.shape));
            }
            let there = was.feature.is_some_and(|f| s.doc.feature(f).is_some()) && was.sketches.iter().all(|k| s.doc.sketch(k.id).is_ok());
            if !there {
                return Some(format!("{}: a sketch or the feature of step {} was deleted", old.name, i + 1));
            }
        }
    }
    None
}

/// Puts sketch `id` on the plane of `def`.
fn move_sketch(s: &mut Session, id: u64, def: &SketchDef) -> Result<()> {
    let plane = match def.placed_plane() {
        Some(p) => p,
        None => super::sketch::plane_ref(s, &json!({"plane": def.plane_json()}), "gear.update")?,
    };
    match s.doc_mut().feature_mut(id).map(|f| &mut f.kind) {
        Some(FeatureKind::Sketch { plane: slot, .. }) => {
            *slot = plane;
            Ok(())
        }
        _ => Err(EngineError::Other(format!("sketch {id} is gone"))),
    }
}

/// Draws the outline of `def` in sketch `id` in place of what it holds. The new curves take
/// the old ones' ids in order, as far as there are as many: the faces a feature makes from the
/// sketch are named after those ids, so what was built on them still finds them.
fn redraw_sketch(s: &mut Session, id: u64, def: &SketchDef) -> Result<()> {
    // Teeth from formulas, or points placed by expressions (now or before): the sketch is drawn
    // again from nothing.
    if def.eq.is_some() || def.poly.is_some() || equations::holds_formulas(s, id) {
        return equations::redraw(s, id, def);
    }
    let tol = 1e-7;
    edit_solved(s, id, false, Analysis::Freedom, |sk, _| {
        let old: Vec<String> = sk.curves.iter().map(|c| c.id.clone()).collect();
        let all: Vec<usize> = (0..sk.curves.len()).collect();
        sk.remove_curves(&all);
        let mut new = Vec::new();
        for g in &def.loops {
            let (cs, _) = add_geometry(sk, g, &|q| q, 1.0, tol)?;
            new.extend(cs);
        }
        for (i, id) in new.into_iter().zip(old) {
            if let Some(c) = sk.curves.get_mut(i) {
                c.id = id;
            }
        }
        Ok(((), Left::Unsolved))
    })?;
    Ok(())
}

/// Regenerates the set where it stands: every sketch and feature keeps its id.
fn in_place(s: &mut Session, rec: &Record, plan: &Plan, names: &[String], mode: &equations::Mode) -> Result<Vec<BodyRecord>> {
    // As a new set is built: without the kernel's full check of every face, which made an
    // update in place three times slower than building the set again (a 2-start worm 55 s
    // against 17 s). It runs when the features are next computed.
    let checked = s.validation();
    s.set_validation(solidcraft_kernel::Validation::Off);
    let r = in_place_steps(s, rec, plan, names, mode);
    s.set_validation(checked);
    r
}

fn in_place_steps(s: &mut Session, rec: &Record, plan: &Plan, names: &[String], mode: &equations::Mode) -> Result<Vec<BodyRecord>> {
    let gone = || EngineError::Other("a step of the set is gone".into());
    equations::ensure_placing(s, mode)?;
    let mut bodies = Vec::new();
    for (index, ((old, body), name)) in rec.bodies.iter().zip(&built_bodies(plan)).zip(names).enumerate() {
        let mut steps = Vec::new();
        for (i, (was, step)) in old.steps.iter().zip(&body.steps).enumerate() {
            let feature = was.feature.ok_or_else(gone)?;
            let ids: Vec<u64> = was.sketches.iter().map(|k| k.id).collect();
            // What each sketch holds now, as the tries below leave it.
            let mut held: Vec<(String, String)> = was.sketches.iter().map(|k| (k.plane.clone(), k.geometry.clone())).collect();
            let trims = matches!(step, Step::Revolve { op, .. } if *op != Op::New);
            let nudges: &[f64] = if trims { &solid::NUDGES } else { &solid::NUDGES[..1] };
            let mut done = None;
            let mut last = None;
            for nudge in nudges {
                let mut def = step_def(body, i, step, *nudge, mode);
                follow_def(&mut def, mode, plan, index, body, i, step, *nudge);
                let mut changed = false;
                for ((sk, id), held) in def.sketches.iter().zip(&ids).zip(&mut held) {
                    let (plane, geometry) = (sk.plane_key(), sk.geometry_key());
                    if plane != held.0 {
                        move_sketch(s, *id, sk)?;
                        held.0 = plane;
                        changed = true;
                    }
                    if geometry != held.1 {
                        redraw_sketch(s, *id, sk)?;
                        held.1 = geometry;
                        changed = true;
                    }
                }
                if changed {
                    s.refresh();
                }
                let params = def_params(s, &def, body, step, &ids, name, name)?;
                // The same feature over sketches that moved or were redrawn follows them by
                // itself; anything else is redefined.
                let outcome = if params == was.params {
                    match s.model.result(feature).and_then(|r| r.error.clone()) {
                        Some(e) => Err(EngineError::Other(e)),
                        None => Ok(()),
                    }
                } else {
                    let redefined = s.execute("timeline.redefine", &json!({"feature": feature, "command": def.command, "params": params}));
                    // Teeth from formulas keep their profiles by point, as when they were made.
                    if redefined.is_ok() && def.sketches.iter().any(|d| d.eq.is_some()) {
                        keep_point_picks(s, Some(feature), &params);
                    }
                    redefined.map(|_| ())
                };
                match outcome {
                    Ok(()) => {
                        done = Some((def, params));
                        break;
                    }
                    Err(e) => last = Some(e),
                }
            }
            let Some((def, params)) = done else { return Err(last.unwrap_or_else(gone)) };
            let sketches = ids.iter().zip(held).map(|(id, (plane, geometry))| SketchRecord { id: *id, plane, geometry }).collect();
            steps.push(StepRecord { shape: def.shape, command: def.command.into(), feature: Some(feature), params, sketches });
        }
        bodies.push(BodyRecord { name: name.clone(), steps, auto: None });
    }
    Ok(bodies)
}

/// Regenerates the set by deleting what was built and building it again: under the same body
/// names, back in the set's folder and at its place in the history. Returns the bodies and the
/// folder.
fn rebuild(
    s: &mut Session,
    rec: &Record,
    plan: &Plan,
    names: &[String],
    warnings: &mut Vec<String>,
    mode: &equations::Mode,
) -> Result<(Vec<BodyRecord>, Option<u64>)> {
    let old: Vec<u64> = rec.features().into_iter().filter(|f| s.doc.feature(*f).is_some()).collect();
    let first = old.iter().filter_map(|f| s.doc.feature_index(*f)).min();
    if !old.is_empty() {
        s.execute("timeline.delete", &json!({"features": old}))?;
    }
    let rest = s.doc.features.len();
    let bodies = build_set(s, plan, names, warnings, mode)?;
    let features: Vec<u64> = bodies.iter().flat_map(BodyRecord::features).collect();
    if features.is_empty() {
        return Ok((bodies, None));
    }
    if let Some(first) = first.filter(|first| *first < rest)
        && let Err(e) = s.execute("timeline.reorder_many", &json!({"features": features, "position": first, "allow_errors": true}))
    {
        warnings.push(format!("the regenerated features could not go back to the set's place in the history ({e}): they are at its end"));
    }
    // Back in the set's folder when it is still there (it may hold other features); otherwise a
    // folder of the same name, under the same id when nothing has taken it.
    let folder = s.doc.timeline_groups.iter().any(|g| g.id == rec.group);
    if folder && s.execute("timeline.move_to_group", &json!({"features": features, "group": rec.group})).is_ok() {
        return Ok((bodies, Some(rec.group)));
    }
    let r = s.execute("timeline.group", &json!({"name": rec.name, "features": features}))?;
    let Some(made) = r.get("group").and_then(Value::as_u64) else { return Ok((bodies, None)) };
    let free = !folder && s.doc.feature(rec.group).is_none();
    if free {
        for g in &mut s.doc_mut().timeline_groups {
            if g.id == made {
                g.id = rec.group;
            }
        }
        return Ok((bodies, Some(rec.group)));
    }
    Ok((bodies, Some(made)))
}

fn update(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "gear.update";
    if s.active_sketch.is_some() {
        return Err(bad(cmd, "finish the sketch being edited first"));
    }
    if s.doc.marker.is_some_and(|m| m < s.doc.features.len()) {
        return Err(bad(cmd, "roll the history marker to the end first: the set is regenerated in the whole design"));
    }
    let mut given = p.as_object().cloned().unwrap_or_default();
    let group = match given.remove("group") {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().ok_or_else(|| bad(cmd, "`group` must be a timeline folder id"))?),
    };
    let body = match given.remove("body") {
        None | Some(Value::Null) => None,
        Some(Value::String(name)) => Some(name),
        Some(_) => return Err(bad(cmd, "`body` must be a body's name")),
    };
    let reset = match given.remove("reset") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(reset)) => reset,
        Some(_) => return Err(bad(cmd, "`reset` must be true or false")),
    };
    if s.model.is_stale() {
        s.refresh();
    }
    let mut rec = find(s, cmd, group, body.as_deref())?;
    // The parameters its teeth were drawn with (parametric), to take away if it isn't now.
    let old_prefix = parametric_prefix(&rec.request);
    // What was asked last time, with what is given now laid over it.
    let mut request = if reset { serde_json::Map::new() } else { rec.request.as_object().cloned().unwrap_or_default() };
    let given_keys: Vec<String> = given.keys().cloned().collect();
    for (key, value) in given {
        if value.is_null() {
            request.remove(&key);
        } else {
            request.insert(key, value);
        }
    }
    // Parametric teeth: the same parameters as before, and what was changed through them.
    if !request.contains_key("parameter_prefix")
        && let Some(prefix) = rec.request.get("parameter_prefix").filter(|_| !given_keys.iter().any(|k| k == "parameter_prefix"))
    {
        request.insert("parameter_prefix".into(), prefix.clone());
    }
    // (A reset starts from what is given: nothing changed through the parameters comes back.)
    if !reset {
        equations::read_back(s, &mut request, &rec.params, &given_keys);
    }
    let request = Value::Object(request);
    let (asked, plan) = ask(s, cmd, &request)?;
    let sketch_print = sketch_link::sketch_print(s, &request);
    let mut warnings = plan.warnings.clone();
    if rec.feature.is_some() || asked.items.is_some() || feature::wanted(cmd, &request)? && request.get("build").is_some() {
        return feature::update(s, cmd, rec, request, &asked, &plan, warnings, sketch_print);
    }
    let (mode, notes_eq) = equations::Mode::of(s, cmd, &request, &asked.spec, &plan, &rec.name, false)?;
    warnings.extend(notes_eq);
    let own: std::collections::BTreeSet<u64> = rec.features().into_iter().collect();
    let worked: std::collections::BTreeSet<u64> =
        s.model.results.iter().filter(|r| r.error.is_none() && !r.skipped && !own.contains(&r.id)).map(|r| r.id).collect();
    let names = current_names(s, &rec);
    // The names the generator gave the bodies last time: a body still called that has its name
    // from the generator, not from the user.
    let auto_before: Vec<String> = rec.bodies.iter().map(|b| b.auto.clone().unwrap_or_else(|| b.name.clone())).collect();
    let before = s.doc.clone();
    let mut why = must_rebuild(s, &rec, &plan, &mode);
    if why.is_none() {
        match in_place(s, &rec, &plan, &names, &mode) {
            Ok(bodies) => rec.bodies = bodies,
            // Whatever it got done is taken back, and the set is built again instead.
            Err(e) => {
                s.doc = before;
                s.active_sketch = None;
                s.refresh();
                why = Some(format!("a step could not be changed in place ({e})"));
            }
        }
    }
    let mut group = Some(rec.group);
    if why.is_some() {
        // Bodies keep their names where the set still has as many; another set of members is
        // named afresh.
        let keep_names: &[String] = if names.len() == built_bodies(&plan).len() { &names } else { &[] };
        let (bodies, folder) = rebuild(s, &rec, &plan, keep_names, &mut warnings, &mode)?;
        rec.bodies = bodies;
        group = folder;
    }
    if let Some(old) = &old_prefix
        && mode.prefix.as_deref() != Some(old.as_str())
    {
        equations::prune(s, old);
    }
    // Bodies (and their components) still called what the generator named them take the new
    // set's names ("Gear z32" that now has 40 teeth becomes "Gear z40"); names the user gave stay.
    let bases: Vec<String> = built_bodies(&plan).into_iter().map(|b| b.name).collect();
    follow_auto_names(s, &mut rec, &bases, &names, &auto_before, &mut warnings);
    // The set's components, joints and links, brought up to date where they stand: the bodies
    // were regenerated inside their components (same names), the joints are moved onto the new
    // shafts and the links given the new ratios; what users built on them stays. Switched off,
    // the assembly comes down.
    let mut assembly_made = None;
    let old_assembly = rec.assembly.take();
    if assembly::wanted(&request) && group.is_some() {
        let names: Vec<String> = rec.bodies.iter().take(plan.bodies.len()).map(|b| b.name.clone()).collect();
        let clearance = clearance_name(&plan, &rec.bodies);
        let (made, out) = assembly::sync(
            s,
            &plan,
            asked.spec.kind,
            &rec.name,
            &names,
            clearance.as_deref(),
            group,
            old_assembly,
            assembly::driver(&request),
            &mut warnings,
        )?;
        rec.assembly = Some(made);
        assembly_made = Some(out);
    } else if let Some(old) = old_assembly {
        assembly::remove(s, &old, &mut warnings)?;
    }
    let old_key = record_key(rec.group);
    rec.request = request;
    if let Some(prefix) = &mode.prefix {
        // Kept with the set, as when it was made, so the next update names the same parameters.
        rec.request["parameter_prefix"] = json!(prefix);
    }
    rec.params = params_of(&asked.spec);
    rec.sketch_print = sketch_print;
    match group {
        Some(group) => {
            if group != rec.group {
                s.doc_mut().plugin_data.remove(&old_key);
                rec.group = group;
            }
            keep(s, &rec, &mut warnings);
        }
        None => {
            s.doc_mut().plugin_data.remove(&old_key);
        }
    }
    s.refresh();
    let broken = s
        .model
        .results
        .iter()
        .filter(|r| worked.contains(&r.id))
        .filter_map(|r| r.error.as_ref().map(|e| GearBroken { feature: r.name.clone(), error: e.clone() }))
        .collect();
    let clearance = clearance_name(&plan, &rec.bodies);
    reply(
        cmd,
        GearResult {
            bodies: rec.bodies.iter().map(|b| b.name.clone()).collect(),
            group,
            clearance,
            assembly: assembly_made,
            facts: facts(&asked, &plan),
            warnings,
            notes: notes(&asked),
            updated: Some(if why.is_some() { "rebuilt" } else { "in_place" }.into()),
            rebuilt_because: why,
            broken,
            ..GearResult::default()
        },
    )
}

/// Renames the set's bodies that still have the generator's name (`auto_before[i]`, the name
/// before the update was `names[i]`) to the generator's name for the new set, with `body.rename`
/// so every feature that names the body follows (the set's own steps, a component's Body
/// Transfer, the user's features); a member's component named after its body follows too, and
/// so does the set's record. Each body's generator name is kept for the next update.
fn follow_auto_names(s: &mut Session, rec: &mut Record, bases: &[String], names: &[String], auto_before: &[String], warnings: &mut Vec<String>) {
    if s.model.is_stale() {
        s.refresh();
    }
    // The generator names a body after the plan ("Gear z40"), or "Gear z40 (2)" where that is
    // taken (two equal gears, a second set), as `build_set` does.
    let mut taken: std::collections::BTreeSet<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    for (i, b) in rec.bodies.iter_mut().enumerate() {
        let old = b.name.clone();
        // A body still called what the generator named it last time (or one named afresh now).
        let generated = match (names.get(i), auto_before.get(i)) {
            (Some(now), Some(auto)) => now == auto,
            _ => true,
        };
        let Some(base) = bases.get(i).cloned() else { continue };
        if !generated {
            b.auto = auto_before.get(i).cloned();
            continue;
        }
        let fits = old == base
            || old
                .strip_prefix(base.as_str())
                .and_then(|r| r.strip_prefix(" ("))
                .and_then(|r| r.strip_suffix(')'))
                .is_some_and(|k| k.parse::<u32>().is_ok());
        if !fits {
            let mut new = base.clone();
            let mut k = 2;
            while taken.contains(&new) {
                new = format!("{base} ({k})");
                k += 1;
            }
            if s.model.is_stale() {
                s.refresh();
            }
            match s.execute("body.rename", &json!({"body": old, "name": new})) {
                Ok(_) => {
                    taken.remove(&old);
                    taken.insert(new.clone());
                    b.name = new.clone();
                    for step in &mut b.steps {
                        rename_in(&mut step.params, &old, &new);
                    }
                    if let Some(a) = rec.assembly.as_mut() {
                        for m in a.members.iter_mut().filter(|m| m.body == old) {
                            m.body = new.clone();
                            // A component still named after its body follows it.
                            let named = s.doc.components.iter().any(|c| c.id == m.component && c.name == old);
                            if named && let Err(e) = s.execute("component.rename", &json!({"component": m.component, "name": new})) {
                                warnings.push(format!("{old}'s component keeps its name ({e})"));
                            }
                        }
                        if let Some(k) = a.keep_out.as_mut().filter(|k| k.0 == old) {
                            k.0 = new.clone();
                        }
                    }
                }
                Err(e) => warnings.push(format!("{old} keeps its name: it can't be renamed {new} ({e})")),
            }
        }
        b.auto = Some(b.name.clone());
    }
}

/// Every string in `v` that is `old`, made `new` (a body named in a step's parameters).
fn rename_in(v: &mut Value, old: &str, new: &str) {
    match v {
        Value::String(t) if t == old => *t = new.to_string(),
        Value::Array(a) => a.iter_mut().for_each(|x| rename_in(x, old, new)),
        Value::Object(o) => o.values_mut().for_each(|x| rename_in(x, old, new)),
        _ => {}
    }
}

/// The prefix of the design parameters a set's request draws its teeth with, when parametric.
fn parametric_prefix(request: &Value) -> Option<String> {
    let on = request.get("parametric") == Some(&json!(true)) && request.get("tooth_curves") == Some(&json!("equations"));
    on.then(|| request.get("parameter_prefix").and_then(Value::as_str).map(str::to_string)).flatten()
}

fn kind_title(k: Kind) -> &'static str {
    match k {
        Kind::Pair => "Gear pair",
        Kind::Planetary => "Planetary set",
        Kind::Worm => "Worm and wheel",
        _ => k.label(),
    }
}

fn v2(p: solidcraft_gear::V2) -> Vec2 {
    Vec2::new(p.x, p.y)
}

/// An outline as sketch geometry.
fn geometry(o: &Outline, out: &mut Vec<Geom2>) {
    for seg in &o.segs {
        match seg {
            Seg::Line(a, b) => out.push(Geom2::Line(v2(*a), v2(*b))),
            Seg::Arc { c, a, b, ccw } => {
                let (a, b) = if *ccw { (*a, *b) } else { (*b, *a) };
                out.push(Geom2::Arc { c: v2(*c), a: v2(a), b: v2(b) });
            }
            Seg::Spline(pts) => out.push(Geom2::Spline { pts: pts.iter().map(|q| v2(*q)).collect(), control: false, degree: 3 }),
            Seg::Circle(c, r) => out.push(Geom2::Circle(v2(*c), *r)),
        }
    }
}

/// A region's loops as sketch geometry: the outer outlines first, then the holes.
fn region_loops(r: &Region) -> Vec<Vec<Geom2>> {
    r.outer
        .iter()
        .chain(r.holes.iter())
        .map(|o| {
            let mut g = Vec::new();
            geometry(o, &mut g);
            g
        })
        .collect()
}

/// The profiles to extrude for a region: with holes, each outer outline picked by its curves
/// (the default would also fill the holes, which are profiles of their own); without, all.
fn profiles_of(r: &Region) -> Option<Value> {
    if r.holes.is_empty() {
        return None;
    }
    // A point just inside each outer outline, by its farthest point from the middle (a tooth
    // tip or the rim), stepped in towards the middle: never inside a hole.
    let picks: Vec<Value> = r
        .outer
        .iter()
        .filter_map(|o| {
            let at = near_edge(o, true)?;
            Some(json!({"point": [at.x, at.y]}))
        })
        .collect();
    (!picks.is_empty()).then_some(Value::Array(picks))
}

/// A new sketch on the plane through `origin` with axes `x`, `y` (world), holding the loops;
/// returns its id.
fn new_sketch(s: &mut Session, def: &SketchDef) -> Result<u64> {
    let id = if def.eq.is_some() || def.poly.is_some() {
        equations::new_sketch(s, def)?
    } else {
        let id = def.create(s)?;
        let tol = 1e-7;
        edit_solved(s, id, false, Analysis::Freedom, |sk, _| {
            for g in &def.loops {
                add_geometry(sk, g, &|q| q, 1.0, tol)?;
            }
            Ok(((), Left::Unsolved))
        })?;
        s.execute("sketch.finish", &json!({}))?;
        id
    };
    // A member placed by formulas: the plane's origin follows them (it is where it was made).
    if def.origin_expr.is_some() {
        move_sketch(s, id, def)?;
    }
    Ok(id)
}

fn op_name(op: Op) -> &'static str {
    match op {
        Op::New => "new",
        Op::Join => "join",
        Op::Cut => "cut",
        Op::Intersect => "intersect",
    }
}

fn feature_params(op: Op, body: &str, name: &str) -> Value {
    let mut v = json!({"operation": op_name(op)});
    if op == Op::New {
        v["body_name"] = json!(name);
    } else {
        v["targets"] = json!([body]);
    }
    v
}

fn merge(mut a: Value, b: Value) -> Value {
    if let (Some(a), Value::Object(b)) = (a.as_object_mut(), b) {
        a.extend(b);
    }
    a
}

fn feature_id(r: &Value) -> Option<u64> {
    r.get("feature").and_then(Value::as_u64)
}

/// One sketch of a build step: its plane (origin and axes, world) and its closed loops.
struct SketchDef {
    name: String,
    origin: [f64; 3],
    x: [f64; 3],
    y: [f64; 3],
    loops: Vec<Vec<Geom2>>,
    /// Teeth drawn from their formulas instead (`tooth_curves: equations`).
    eq: Option<equations::EqSketch>,
    /// The plane's origin as expressions of the design parameters (world, mm), for a member
    /// placed by formulas ([`equations::Mode::moves`]); its value is `origin`.
    origin_expr: Option<[String; 3]>,
    /// The (one) loop as a polygon of points placed by expressions or numbers instead of
    /// `loops` ([`equations::Mode::follow_poly`]: a parametric clearance body's profile).
    poly: Option<Vec<[Value; 2]>>,
}

impl SketchDef {
    /// The plane as `sketch.create` takes it.
    fn plane_json(&self) -> Value {
        json!({"origin": self.origin, "x_dir": self.x, "y_dir": self.y})
    }
    /// A new sketch on this plane, named, open for drawing; returns its id.
    fn create(&self, s: &mut Session) -> Result<u64> {
        let r = s.execute("sketch.create", &json!({"plane": self.plane_json(), "name": self.name, "project_edges": false}))?;
        r.get("sketch").and_then(Value::as_u64).ok_or_else(|| EngineError::Other("no sketch".into()))
    }
    /// Tells this plane from another.
    fn plane_key(&self) -> String {
        match &self.origin_expr {
            None => digest(&format!("{:?}{:?}{:?}", self.origin, self.x, self.y)),
            Some(e) => digest(&format!("{:?}{:?}{:?}{e:?}", self.origin, self.x, self.y)),
        }
    }
    /// Tells this outline from another.
    fn geometry_key(&self) -> String {
        match (&self.eq, &self.poly) {
            (None, None) => digest(&format!("{:?}", self.loops)),
            (Some(eq), None) => digest(&format!("{:?}{:?}", self.loops, eq)),
            (eq, Some(poly)) => digest(&format!("{:?}{:?}{poly:?}", self.loops, eq)),
        }
    }
    /// The plane through `origin_expr`, when the origin follows parameters.
    fn placed_plane(&self) -> Option<PlaneRef> {
        let e = self.origin_expr.as_ref()?;
        let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
        Some(PlaneRef::Placed {
            origin: [Expr::new(e[0].clone()), Expr::new(e[1].clone()), Expr::new(e[2].clone())],
            x_dir: v(self.x),
            y_dir: v(self.y),
        })
    }
}

/// What follows the design parameters in step `i` of built body `index` of `plan` (`body`,
/// the step `step`, a revolved blank moved `nudge`): a member placed by formulas moves all its
/// sketches with it; a step of the clearance body on such a member's axis moves with it, and a
/// revolved clearance profile's vertices follow their tip envelopes and faces.
#[allow(clippy::too_many_arguments)]
fn follow_def(def: &mut StepDef, mode: &equations::Mode, plan: &Plan, index: usize, body: &Body, i: usize, step: &Step, nudge: f64) {
    if mode.prefix.is_none() {
        return;
    }
    let moves = if index < plan.bodies.len() {
        mode.moves(index, &plan.bodies[index])
    } else {
        let frame = match step {
            Step::Placed { frame, .. } => body.frame.compose(frame),
            _ => body.frame,
        };
        let on = mode
            .placing
            .centres
            .iter()
            .map(|(k, ..)| *k)
            .find(|k| plan.bodies.get(*k).is_some_and(|b| solidcraft_gear::placement::same_axis(&b.frame, &frame)));
        let poly = match (mode.follow.get(i), step) {
            (Some(f), Step::Placed { step: inner, .. }) => match inner.as_ref() {
                Step::Revolve { profile, .. } => mode.follow_poly(profile, f, nudge),
                _ => None,
            },
            _ => None,
        };
        if let (Some(poly), Some(sk)) = (poly, def.sketches.first_mut()) {
            sk.poly = Some(poly);
        }
        on.and_then(|k| mode.moves(k, &plan.bodies[k]))
    };
    let Some(moves) = moves else { return };
    let lit = |v: f64| solidcraft_gear::equations::literal(v, solidcraft_gear::equations::Quantity::Length);
    for sk in &mut def.sketches {
        let o = sk.origin;
        sk.origin_expr = Some([0, 1, 2].map(|c| match &moves[c] {
            Some(d) => format!("{} + {d}", lit(o[c])),
            None => lit(o[c]),
        }));
    }
}

/// FNV-1a of a text, in hex: the same in every build, which a set kept in a file needs.
fn digest(text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// What one build step is made of: its sketches, and the command that makes its feature from
/// them ([`step_params`]).
struct StepDef {
    sketches: Vec<SketchDef>,
    command: &'static str,
    /// The step's kind and operation: two steps of one shape differ only in numbers and
    /// outlines, so one can be turned into the other in place.
    shape: String,
    /// The feature picks profiles of its sketch by a point inside each (a region with holes).
    picks: bool,
    /// Parametric teeth: the extrusion's distance and the sweep's twist as expressions of the
    /// design parameters, in place of the numbers.
    distance: Option<String>,
    twist: Option<String>,
    /// A mirrored half ([`mirrored_half`]): the mirror plane's point and normal (world).
    mirror: Option<([f64; 3], [f64; 3])>,
}

impl StepDef {
    fn new(sketches: Vec<SketchDef>, command: &'static str, shape: String, picks: bool) -> StepDef {
        StepDef { sketches, command, shape, picks, distance: None, twist: None, mirror: None }
    }
    /// A step's feature parameters with the expressions put in.
    fn with_exprs(&self, mut params: Value) -> Value {
        if let Some(d) = &self.distance
            && params.get("distance").is_some()
        {
            params["distance"] = json!(d);
        }
        if let Some(t) = &self.twist
            && params.get("twist").is_some()
        {
            params["twist"] = json!(t);
        }
        params
    }
}

/// A herringbone's second half, when step `i` of `body` is it ([`solid::mirrored_half`]): one
/// sweep and a mirror in place of two sweeps. Teeth drawn from their formulas keep their two
/// sweeps: their heights follow the design's parameters, which the mirror's plane does not.
fn mirrored_half(body: &Body, i: usize, step: &Step, mode: &equations::Mode) -> Option<f64> {
    let z = solid::mirrored_half(body, i, step)?;
    let formulas = body.steps.iter().take(2).filter_map(prism_region).any(|r| mode.sketch_for(r).is_some());
    (!formulas).then_some(z)
}

/// The parameters of a step's feature: [`step_params`], or a mirrored half's own.
fn def_params(s: &Session, def: &StepDef, body: &Body, step: &Step, sketches: &[u64], target: &str, body_name: &str) -> Result<Value> {
    if let Some((origin, normal)) = def.mirror {
        return Ok(json!({"bodies": [target], "plane": {"origin": origin, "normal": normal}, "combine": true}));
    }
    let mut params = def.with_exprs(step_params(s, body, step, sketches, target, body_name)?);
    if let (Some(eq), Some(region)) = (def.sketches.first().and_then(|d| d.eq.as_ref()).filter(|e| e.path.is_none()), prism_region(step))
        && let Some(picks) = formula_picks(region, eq)
    {
        params["profiles"] = picks;
    }
    Ok(params)
}

/// A prism step's region.
fn prism_region(step: &Step) -> Option<&Region> {
    match step {
        Step::Prism { region, .. } => Some(region),
        Step::Placed { step, .. } => prism_region(step),
        _ => None,
    }
}

/// The profiles of a region whose teeth are formulas, each by a point that stays inside it
/// whatever the parameters do to the teeth: a toothed gear's by a point just outside its bore
/// (the plain hole nearest its middle), or its middle; a ring's by a point just inside its rim
/// (as [`profiles_of`]). A tooth count edited into undercut makes the fillet and the flank of
/// each tooth cross in small loops, profiles of their own that are not to be extruded. A rack
/// (one profile, straight flanks) takes them all.
fn formula_picks(r: &Region, eq: &equations::EqSketch) -> Option<Value> {
    if eq.cells.iter().any(|(_, c)| matches!(c.repeat, solidcraft_gear::equations::Repeat::Linear { .. })) {
        return None;
    }
    let n = r.outer.len();
    let toothed = |i: usize| eq.cells.iter().any(|(k, _)| *k == i);
    let middle = |o: &Outline| {
        let pts = o.polyline(0.01);
        let k = pts.len().max(1) as f64;
        pts.iter().fold(solidcraft_gear::V2::ZERO, |a, q| a + *q) * (1.0 / k)
    };
    let picks: Vec<Value> = r
        .outer
        .iter()
        .enumerate()
        .filter_map(|(i, o)| {
            let at = if toothed(i) {
                let mid = middle(o);
                let bore = r
                    .holes
                    .iter()
                    .enumerate()
                    .filter(|(j, _)| !toothed(n + j))
                    .map(|(_, h)| h)
                    .min_by(|a, b| middle(a).dist(mid).total_cmp(&middle(b).dist(mid)));
                match bore {
                    Some(h) => near_edge(h, false)?,
                    None => mid,
                }
            } else {
                near_edge(o, true)?
            };
            Some(json!({"point": [at.x, at.y]}))
        })
        .collect();
    (!picks.is_empty()).then_some(Value::Array(picks))
}

/// A point just inside (`inside`) or just outside an outline, by its farthest point from its
/// middle (a tooth tip, the rim, a bore's edge), stepped in towards the middle or out from it.
fn near_edge(o: &Outline, inside: bool) -> Option<solidcraft_gear::V2> {
    let pts = o.polyline(0.01);
    let n = pts.len().max(1) as f64;
    let mid = pts.iter().fold(solidcraft_gear::V2::ZERO, |a, q| a + *q) * (1.0 / n);
    let far = pts.iter().copied().max_by(|a, b| a.dist(mid).total_cmp(&b.dist(mid)))?;
    let reach = far.dist(mid);
    let step = (reach * 0.01).clamp(1e-4, 0.2);
    let toward = if inside { mid - far } else { far - mid };
    Some(far + toward.norm() * step)
}

/// The sketches and the command of step `i` of `body` (a revolved blank moved `nudge` along
/// the axis).
fn step_def(body: &Body, i: usize, step: &Step, nudge: f64, mode: &equations::Mode) -> StepDef {
    let f: &Frame = &body.frame;
    let (x, y, z) = (f.x, f.y(), f.z);
    let label = format!("{} {}", body.name, i + 1);
    let sketch = |name: String, origin: [f64; 3], x: [f64; 3], y: [f64; 3], loops: Vec<Vec<Geom2>>| SketchDef {
        name: format!("{label} {name}"),
        origin,
        x,
        y,
        loops,
        eq: None,
        origin_expr: None,
        poly: None,
    };
    // A sweep's path: a line up the axis, on the plane through it and x.
    let path = |z0: f64, height: f64| {
        sketch("path".into(), f.world([0.0, 0.0, z0]), z, x, vec![vec![Geom2::Line(Vec2::new(0.0, 0.0), Vec2::new(height, 0.0))]])
    };
    let outline = |o: &Outline| {
        let mut g = Vec::new();
        geometry(o, &mut g);
        vec![g]
    };
    if let Some(z_mid) = mirrored_half(body, i, step, mode) {
        let mut def = StepDef::new(Vec::new(), "solid.mirror", "mirrored half (join)".into(), false);
        def.mirror = Some((f.world([0.0, 0.0, z_mid]), z));
        return def;
    }
    match step {
        // A placed step (a radial hole, say): its own frame, given in the body's.
        Step::Placed { frame, step } => {
            let inner = Body { name: body.name.clone(), frame: body.frame.compose(frame), steps: Vec::new() };
            let mut def = step_def(&inner, i, step, nudge, mode);
            def.shape = format!("placed {}", def.shape);
            def
        }
        // A solid of its own (V bevel teeth's half) has no one feature: [`build_set`] refuses a
        // plan with one, so this is only its name (an update tells it apart from the steps before).
        Step::Group { op, .. } => StepDef::new(Vec::new(), "solid.group", format!("group ({})", op_name(*op)), false),
        Step::Prism { region, z0, height, twist, op } => {
            let mut profile = sketch("profile".into(), f.world([0.0, 0.0, *z0]), x, y, region_loops(region));
            // Teeth from their formulas: the profile's toothed loops, and with parameters the
            // extrusion (or the sweep's path and twist) from them too. Their profile is picked
            // by a point ([`formula_picks`]).
            profile.eq = mode.sketch_for(region);
            let picks = !region.holes.is_empty() || profile.eq.is_some();
            let (distance, turn) = profile.eq.as_ref().map(|eq| mode.prism_exprs(eq, *height, *twist)).unwrap_or_default();
            let mut def = if twist.abs() < 1e-12 {
                StepDef::new(vec![profile], "solid.extrude", format!("prism ({})", op_name(*op)), picks)
            } else {
                let mut along = path(*z0, *height);
                if let (Some(d), Some(eq)) = (&distance, &profile.eq) {
                    along.eq = Some(equations::EqSketch { cells: Vec::new(), prefix: eq.prefix.clone(), path: Some(d.clone()) });
                }
                StepDef::new(vec![profile, along], "solid.sweep", format!("twisted prism ({})", op_name(*op)), picks)
            };
            def.distance = distance;
            def.twist = turn;
            def
        }
        // Straight: a loft between the two ends builds faster than a scaled sweep.
        Step::Taper { outline: o, z0, height, twist, scale, op } if twist.abs() <= 1e-12 => {
            let ends = [(o.clone(), *z0), (o.scaled(*scale), z0 + height)];
            let sketches =
                ends.iter().enumerate().map(|(k, (o, h))| sketch(format!("section {}", k + 1), f.world([0.0, 0.0, *h]), x, y, outline(o))).collect();
            StepDef::new(sketches, "solid.loft", format!("taper ({})", op_name(*op)), false)
        }
        // Spiral: the turn follows the logarithm of the scale (`taper_turn`), which a sweep's even
        // twist does not, so the taper is a loft through its own sections, each the first one
        // scaled and turned.
        Step::Taper { outline: o, z0, height, twist, scale, op } => {
            // As many sections as keep the kernel's alignment (each section lined up with the one
            // before), at least 7.
            let n = solidcraft_gear::plan::taper_sections(o, *twist, *scale);
            let sketches = (0..n)
                .map(|i| {
                    let (section, t) = solidcraft_gear::plan::taper_section(o, *twist, *scale, i, n);
                    sketch(format!("section {}", i + 1), f.world([0.0, 0.0, z0 + height * t]), x, y, outline(&section))
                })
                .collect();
            StepDef::new(sketches, "solid.loft", format!("spiral taper ({})", op_name(*op)), false)
        }
        // An internal bevel's teeth and rim in one loft: every section the rim circle and the
        // toothed loop (scaled and turned as a taper's), the profile between them picked.
        Step::RingTaper { outline: o, rim, z0, height, twist, scale, op } => {
            let n = if twist.abs() <= 1e-12 { 2 } else { solidcraft_gear::plan::taper_sections(o, *twist, *scale) };
            let sketches = (0..n)
                .map(|i| {
                    let (section, t) = solidcraft_gear::plan::taper_section(o, *twist, *scale, i, n);
                    let mut loops = vec![vec![Geom2::Circle(Vec2::new(0.0, 0.0), *rim)]];
                    loops.extend(outline(&section));
                    sketch(format!("section {}", i + 1), f.world([0.0, 0.0, z0 + height * t]), x, y, loops)
                })
                .collect();
            StepDef::new(sketches, "solid.loft", format!("ring taper ({})", op_name(*op)), true)
        }
        Step::Loft { sections, op } => {
            let sketches: Vec<SketchDef> = sections
                .iter()
                .enumerate()
                .map(|(k, (o, h))| sketch(format!("section {}", k + 1), f.world([0.0, 0.0, *h]), x, y, outline(o)))
                .collect();
            let shape = format!("loft of {} ({})", sketches.len(), op_name(*op));
            StepDef::new(sketches, "solid.loft", shape, false)
        }
        Step::Revolve { profile, op } => {
            let moved = solid::nudged(profile, nudge);
            StepDef::new(
                vec![sketch("blank".into(), f.origin, x, z, vec![polygon(&moved)])],
                "solid.revolve",
                format!("revolve ({})", op_name(*op)),
                false,
            )
        }
        Step::Coil { section, op, .. } => StepDef::new(
            vec![sketch("thread".into(), f.origin, x, z, vec![polygon(section)])],
            "solid.coil",
            format!("coil ({})", op_name(*op)),
            false,
        ),
    }
}

/// The parameters of the feature of a step over its sketches (in [`step_def`]'s order). It
/// works on the body `target` (which the first step makes, as `body_name`).
fn step_params(s: &Session, body: &Body, step: &Step, sketches: &[u64], target: &str, body_name: &str) -> Result<Value> {
    let f: &Frame = &body.frame;
    let id = |k: usize| sketches.get(k).copied().ok_or_else(|| EngineError::Other("a gear step lost a sketch".into()));
    let own = |op: Op| feature_params(op, target, body_name);
    let turn = |twist: f64| format!("{} deg", twist.to_degrees());
    Ok(match step {
        Step::Placed { frame, step } => {
            let inner = Body { name: body.name.clone(), frame: body.frame.compose(frame), steps: Vec::new() };
            return step_params(s, &inner, step, sketches, target, body_name);
        }
        Step::Group { .. } => return Err(EngineError::Other(GROUP_AS_FEATURES.into())),
        Step::Prism { region, height, twist, op, .. } => {
            let mut pick = json!({"sketch": id(0)?});
            if let Some(p) = profiles_of(region) {
                pick["profiles"] = p;
            }
            if twist.abs() < 1e-12 {
                merge(merge(pick, json!({"distance": height})), own(*op))
            } else {
                let path = id(1)?;
                merge(merge(pick, json!({"path_sketch": path, "path": [first_curve(s, path)?], "twist": turn(*twist)})), own(*op))
            }
        }
        Step::Taper { twist, op, .. } if twist.abs() <= 1e-12 => merge(json!({"sections": [{"sketch": id(0)?}, {"sketch": id(1)?}]}), own(*op)),
        Step::Taper { op, .. } => {
            let ids = (0..sketches.len()).map(|k| id(k).map(|i| json!({"sketch": i}))).collect::<Result<Vec<Value>>>()?;
            merge(json!({"sections": ids}), own(*op))
        }
        Step::Loft { sections, op } => {
            let ids = (0..sections.len()).map(|k| id(k).map(|i| json!({"sketch": i}))).collect::<Result<Vec<Value>>>()?;
            merge(json!({"sections": ids}), own(*op))
        }
        // The profile between the rim and the teeth: picked by a point half way across the rim
        // at the large end (the teeth only shrink towards the small end).
        Step::RingTaper { outline, rim, op, .. } => {
            let r = 0.5 * (rim + outline.max_radius());
            let ids = (0..sketches.len())
                .map(|k| id(k).map(|i| json!({"sketch": i, "profiles": [{"point": [r, 0.0]}]})))
                .collect::<Result<Vec<Value>>>()?;
            merge(json!({"sections": ids}), own(*op))
        }
        Step::Revolve { op, .. } => merge(json!({"sketch": id(0)?, "axis": "y"}), own(*op)),
        Step::Coil { pitch, height, left, op, .. } => {
            merge(json!({"sketch": id(0)?, "pitch": pitch, "height": height, "base": f.origin, "axis": f.z, "clockwise": left}), own(*op))
        }
    })
}

/// Builds every body of the plan, each under its name in `names` where there is one (an
/// update keeps the names the bodies had).
/// Why a plan with a [`Step::Group`] (V bevel teeth, each half trimmed on its own) can't be built
/// as plain timeline features.
const GROUP_AS_FEATURES: &str =
    "V (chevron) bevel teeth are built as one Gears feature, not as separate timeline features: leave `build` out, or use plain spiral teeth";

fn build_set(s: &mut Session, plan: &Plan, names: &[String], warnings: &mut Vec<String>, mode: &equations::Mode) -> Result<Vec<BodyRecord>> {
    if plan.bodies.iter().any(|b| b.steps.iter().any(|st| matches!(st, Step::Group { .. }))) {
        return Err(EngineError::Other(GROUP_AS_FEATURES.into()));
    }
    // A gear's teeth are hundreds of faces: the kernel's full check of them takes about as long
    // as making them (a spiral bevel's twisted lofts 7 s of 13, a planetary set 3 s of 5, a
    // hypoid's minutes for the ring gear), so the set is built without it. The check still runs whenever the features are computed
    // again (an edit before them, or the design opened).
    let checked = s.validation();
    s.set_validation(solidcraft_kernel::Validation::Off);
    let mut made = Vec::new();
    let mut built = equations::ensure_placing(s, mode);
    let gears = plan.bodies.len();
    // New bodies take names no body has yet (two z20 gears, or a second set like the first,
    // would otherwise fall back to "Body1"): "Gear z20 (2)".
    let mut taken: std::collections::BTreeSet<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
    for (i, body) in built_bodies(plan).iter().enumerate() {
        if built.is_err() {
            break;
        }
        let name = match names.get(i) {
            Some(n) => n.clone(),
            None => {
                let mut n = body.name.clone();
                let mut k = 2;
                while taken.contains(&n) {
                    n = format!("{} ({k})", body.name);
                    k += 1;
                }
                n
            }
        };
        taken.insert(name.clone());
        let named = Body { name, ..body.clone() };
        match build_body(s, &named, warnings, mode, plan, i) {
            Ok(b) => made.push(b),
            // The clearance body is worth having, but not at the price of the gears.
            Err(e) if i >= gears => {
                warnings.push(format!("{}: the clearance body could not be made ({e}); the gears are made without it", named.name))
            }
            Err(e) => {
                built = Err(EngineError::Other(format!("{}: {e}", named.name)));
                break;
            }
        }
    }
    s.set_validation(checked);
    // Lofts, sweeps and coils leave their sketches showing (an extrude hides its own): a worm
    // wheel's sections would draw over its teeth. The set's sketches are hidden; they stay in
    // the browser to show again.
    let sketches: Vec<Value> = made.iter().flat_map(|b: &BodyRecord| b.steps.iter()).flat_map(|st| st.sketches.iter()).map(|k| json!(k.id)).collect();
    if built.is_ok() && !sketches.is_empty() {
        s.execute("browser.visibility", &json!({"visible": false, "items": sketches})).ok();
    }
    built.map(|()| made)
}

/// Builds one body; returns what it was made of, under the name the design gave it. A body that
/// fails takes the sketches and features its steps made with it.
fn build_body(s: &mut Session, body: &Body, warnings: &mut Vec<String>, mode: &equations::Mode, plan: &Plan, index: usize) -> Result<BodyRecord> {
    let mut made = BodyRecord { name: body.name.clone(), steps: Vec::new(), auto: None };
    match build_steps(s, body, warnings, mode, plan, index, &mut made) {
        Ok(()) => Ok(made),
        Err(e) => {
            let ids = made.features();
            if !ids.is_empty() {
                s.execute("timeline.delete", &json!({"features": ids})).ok();
            }
            Err(e)
        }
    }
}

/// [`build_body`]'s steps, each kept in `made` as it is made.
fn build_steps(
    s: &mut Session,
    body: &Body,
    warnings: &mut Vec<String>,
    mode: &equations::Mode,
    plan: &Plan,
    index: usize,
    made: &mut BodyRecord,
) -> Result<()> {
    let BodyRecord { name, steps, .. } = made;
    for (i, step) in body.steps.iter().enumerate() {
        // A blank that trims (a bevel's back and front cones) is tried again a hair further
        // along when the kernel refuses it. A loft the kernel refuses is tried again through
        // every other section, then through its two ends: a coarser twist beats no gear. Any
        // step that changes a body already made (a hub, web, bore or trim) is left out with a
        // warning if it still fails: the gear is still worth having.
        let trims = solid::trims(step);
        let optional = !matches!(step.op(), Op::New);
        let attempts = solid::attempts(step);
        let mut done = None;
        for (k, (step, nudge)) in attempts.iter().enumerate() {
            let mut def = step_def(body, i, step, *nudge, mode);
            follow_def(&mut def, mode, plan, index, body, i, step, *nudge);
            let mut ids = Vec::new();
            // (A sketch made for an attempt goes with it when the attempt fails.)
            let discard = |s: &mut Session, ids: &[u64]| {
                if !ids.is_empty() {
                    s.execute("timeline.delete", &json!({"features": ids})).ok();
                }
            };
            for sketch in &def.sketches {
                match new_sketch(s, sketch) {
                    Ok(id) => ids.push(id),
                    Err(e) => {
                        discard(s, &ids);
                        return Err(e);
                    }
                }
            }
            if def.picks {
                // Picks are checked against the sketch's profiles, which a command run inside
                // another has not worked out yet.
                s.refresh();
            }
            let params = match def_params(s, &def, body, step, &ids, name, &body.name) {
                Ok(params) => params,
                Err(e) => {
                    discard(s, &ids);
                    return Err(e);
                }
            };
            match s.execute(def.command, &params) {
                Ok(reply) => {
                    if k > 0
                        && let (Step::Loft { sections: all, .. }, Step::Loft { sections: used, .. }) = (&body.steps[i], step)
                    {
                        warnings.push(format!(
                            "{}: the loft through all {} sections failed; built through {} of them",
                            body.name,
                            all.len(),
                            used.len()
                        ));
                    }
                    done = Some((def, ids, params, reply));
                    break;
                }
                Err(e) => {
                    s.execute("timeline.delete", &json!({"features": ids})).ok();
                    if k + 1 < attempts.len() {
                        continue;
                    }
                    if trims {
                        warnings
                            .push(format!("{}: the back and front cones could not be trimmed ({e}); the teeth run on a little past them", body.name));
                    } else if optional {
                        warnings.push(format!("{}: step {} ({}) could not be made ({e}); it is left out", body.name, i + 1, op_name(step.op())));
                    } else {
                        return Err(e);
                    }
                }
            }
        }
        let Some((def, ids, params, reply)) = done else {
            steps.push(StepRecord { shape: "skipped".into(), command: String::new(), feature: None, params: Value::Null, sketches: Vec::new() });
            continue;
        };
        if i == 0
            && let Some(made) = reply.get("created_bodies").and_then(Value::as_array).and_then(|a| a.first()).and_then(Value::as_str)
        {
            *name = made.to_string();
        }
        if def.sketches.iter().any(|d| d.eq.is_some()) {
            keep_point_picks(s, feature_id(&reply), &params);
        }
        let sketches =
            def.sketches.iter().zip(&ids).map(|(d, id)| SketchRecord { id: *id, plane: d.plane_key(), geometry: d.geometry_key() }).collect();
        steps.push(StepRecord { shape: def.shape, command: def.command.into(), feature: feature_id(&reply), params, sketches });
    }
    Ok(())
}

/// Teeth drawn from formulas change their curves (and the curves' ids) when a parameter
/// changes the tooth count, so a profile the feature stored by its boundary's curve ids would be
/// lost. The gear's picks are points that stay inside the same profile for any tooth count (just
/// inside the rim or a tooth tip), so the feature keeps them as points.
fn keep_point_picks(s: &mut Session, feature: Option<u64>, params: &Value) {
    let Some(id) = feature else { return };
    let Some(picks) = params.get("profiles").and_then(Value::as_array) else { return };
    let points: Option<Vec<Vec2>> = picks
        .iter()
        .map(|p| {
            let q = p.get("point")?.as_array()?;
            Some(Vec2::new(q.first()?.as_f64()?, q.get(1)?.as_f64()?))
        })
        .collect();
    let Some(points) = points.filter(|p| !p.is_empty()) else { return };
    if let Some(f) = s.doc_mut().feature_mut(id) {
        for (_, sel) in f.kind.profile_sels_mut() {
            *sel = solidcraft_doc::ProfileSel::Points { points: points.clone() };
        }
    }
}

fn polygon(pts: &[solidcraft_gear::V2]) -> Vec<Geom2> {
    (0..pts.len()).map(|i| Geom2::Line(v2(pts[i]), v2(pts[(i + 1) % pts.len()]))).collect()
}

/// The first curve's id in a sketch.
fn first_curve(s: &Session, sketch: u64) -> Result<String> {
    let sk = super::sketch_store::read(&s.doc, sketch)?;
    sk.curves.first().map(|c| c.id.clone()).ok_or_else(|| EngineError::Other("the path sketch is empty".into()))
}

#[path = "gear_equations.rs"]
mod equations;

#[path = "gear_assembly.rs"]
mod assembly;

#[path = "gear_feature.rs"]
mod feature;
pub(crate) use feature::install as install_gears_feature;

#[cfg(test)]
#[path = "gear_test_util.rs"]
mod test_util;

#[cfg(test)]
#[path = "gear_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "gear_sketch_tests.rs"]
mod sketch_tests;

#[cfg(test)]
#[path = "gear_refs_tests.rs"]
mod refs_tests;
