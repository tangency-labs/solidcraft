//! Standard parts: ISO and GOST metric and ASME/ANSI inch fasteners, dowel pins and ball bearings,
//! generated in code from the dimensions in the public standards tables (no vendor geometry).
//! Inch parts are tabled in inches and built in millimetres like the rest. Each part is inserted as
//! its own component, built by ordinary features (so it stays parametric and editable), with a
//! cosmetic thread where it has one; at a hole it gets a rigid joint that puts its axis on the
//! hole's and seats it on the face. Inserted at several holes it is still one component, placed
//! once per hole, each placement with its own joint.
//!
//! Part frame: the seating plane is z = 0 (the underside of a head, the bottom of a nut or
//! washer, the top of a set screw or pin); the shank runs down −z. A countersunk screw is the
//! exception: its head sinks into the part, so z = 0 is the top of the head, level with the face.
//! Seated at a hole, its cone lies in the hole's 90 degree countersink: pick the rim where the
//! countersink meets the bore.

use cad_geom::det::DetMath;
use cad_geom::frame::ZFrameRefused;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::thread_forms::{self, ThreadItem};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::topology::TopoLoop;
use solidcraft_kernel::threads as kernel_threads;

use super::CommandSpec;
use super::component_link::references::{BodyNow, BuiltAnew, follow_faces};
use super::weld_on::{self, Dims, Made};
use crate::params::{bad, direction3, num, str_, vec3};
use crate::schema::parts::{
    BoreOrigin, BorePick, BorePickKind, BoreSeat, InsertedPart, PartFamily, PartsHoleSize, PartsHoleSizeParams, PartsInsertParams, PartsLibrary,
    PartsLibraryParams, PartsResizeParams, PartsSeats, PartsSeatsParams, ResizedPart,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const LIBRARY_CONTRACT: TypedContract<PartsLibraryParams> = TypedContract::new();
const INSERT_CONTRACT: TypedContract<PartsInsertParams> = TypedContract::new();
const RESIZE_CONTRACT: TypedContract<PartsResizeParams> = TypedContract::new();
const SEATS_CONTRACT: TypedContract<PartsSeatsParams> = TypedContract::new();
const HOLE_SIZE_CONTRACT: TypedContract<PartsHoleSizeParams> = TypedContract::new();

/// `auto_length`: a screw's length from the stack of its hole, and the same read for placed screws.
#[path = "fastener_stack.rs"]
pub(super) mod stack;

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("parts.library", "Standard Parts", crate::checked!("parts.library", library))
        .icon("library")
        .noundo()
        .contract(&LIBRARY_CONTRACT)
        .output(output_schema_for::<PartsLibrary>)
        .params("family? → families (name, standard, system: metric|inch, sizes, lengths) and, with family, each size's dimensions (mm); fine_pitches: the pitches a size also comes in, written into size (M10x1)"),
    CommandSpec::new("parts.fastener", "Insert Fastener", crate::checked!("parts.fastener", insert_atomic)).begins_edit()
        .at("SOLID", "INSERT")
        .icon("fastener")
        .contract(&INSERT_CONTRACT)
        .output(output_schema_for::<InsertedPart>)
        .params("the Insert Part dialog's command (same as parts.insert): family, size? (default with at or picks: the size the first hole was made for), length?, at?|picks?|point?+direction? (from the shank's tip toward the head)|placements? (many free poses, no joints), parent?, flip?, name?, body_name?, material?, \
                 auto_length? (length from the hole's stack), min_engagement_d?, washer_thickness_mm?, through_bolt?"),
    CommandSpec::new("parts.insert", "Insert Part", crate::checked!("parts.insert", insert_atomic)).begins_edit()
        .icon("fastener")
        .contract(&INSERT_CONTRACT)
        .output(output_schema_for::<InsertedPart>)
        .params(
            "family (socket_head_cap_screw | button_head_cap_screw | countersunk_socket_screw | pan_head_screw | socket_head_cap_screw_hexalobular | pan_head_screw_hexalobular | countersunk_screw_hexalobular | hex_bolt | hex_nut | hex_nut_thin | coupling_nut | hex_nut_flange | washer | set_screw | dowel_pin | \
         parallel_pin_unhardened | bearing | \
         shoulder_screw | hex_bolt_gost | socket_head_cap_screw_gost | set_screw_gost | set_screw_cone | set_screw_dog | hex_nut_gost | hex_nut_thin_gost | washer_gost | washer_large_gost | \
         dowel_pin_gost | hex_cap_screw_inch | socket_head_cap_screw_inch | button_head_cap_screw_inch | countersunk_socket_screw_inch | \
         set_screw_cup_inch | hex_nut_inch | machine_screw_nut_inch | washer_sae | washer_uss | lock_washer_inch | washer_narrow | washer_large | washer_extra_large, also iso_14579, iso_14583, iso_14581, iso_7092, din_433, narrow_washer, iso_7093, din_9021, fender_washer, iso_7094, din_6334, iso_4035, iso_4161, iso_2338 | \
         wood_screw | tee_nut); size? (\"M6\", \"M10x1\" with a fine pitch parts.library lists under fine_pitches (hex_bolt, hex_nut, socket_head_cap_screw), \"608\" or \"683ZZ\" for bearings, \"1/2-13 UNC\" for inch screws and nuts, \
         \"#10-32 UNF\" for the number sizes, \"1/2\" for inch washers, \"4\" for a 4 mm wood screw; left out with at or picks: the size the first picked hole was made for — the screw the hole is tapped for, or the bolt a clearance hole's feature was made for while the hole is ISO 273's for it, whatever allowance widened it, else the largest that fits it, \"parts.hole_size\" asks the same); \
         length? (mm, inch parts too; screws, bolts, set screws, pins, wood screws; a tee nut's overall height, one of its size's; default a standard length near 2.5 d, a tee nut's lowest height); \
         at?: [x,y,z] on a hole's rim or wall (the part seats on the hole's face with a rigid joint, head on the picked face and \
         shank into the hole, whichever way the face points; a countersunk screw picked anywhere on a countersink, its rim or its cone, \
         seats on the hole's axis with its head in the countersink) or on a flat face (seated at that point, head out of the face), or a list of \
         them (one component, placed and seated once per pick) | point?: [x,y,z] with direction?: [x,y,z] (no joint: the part's seating plane, under a head or \
         the bottom of a nut, washer or bearing, the top of a set screw, pin or countersunk head, goes to point, and direction is its +z, from the shank's tip toward the head; default [0,0,1], \
         head up, shank down -z) | placements?: up to 1000 free poses, each {point: [x,y,z], direction?: [x,y,z] (as point's), x_axis?: [x,y,z] \
         (the part's +x, setting its turn about direction; default: the shortest turn from +z)} or {matrix: a rigid row-major 3x4 or 4x4, as \
         occurrence.move's to_matrix} (one component placed once per pose, no joints: many copies in one undo step and one evaluation); \
         parent?: component id|name the new part goes inside (default: the active component; point and placements are in its frame); \
         flip?: bool (default false: turned over, head into the material with at, +z against direction \
         with point; each of placements turned over about its own x axis, its +x kept); material?: physical material (default \"Steel\"); hardness_class?: \"200 HV\" | \"300 HV\" | \"380 HV\" (washer, washer_narrow, washer_large: saved as a part property; a washer under 300 HV under a property class 10.9 or 12.9 screw adds a warning); property_class?: \"4.6\" … \"12.9\" (ISO 898-1, metric only) (screws and bolts: saved as a part property); grade?: the material it is made in, one of the family\'s own (parts.library: materials): \"8.8\" (the default when the dialog inserts), \"10.9\", \"12.9\", \"A2\", \"A4\" or \"Aluminium\" for a screw, bolt, nut or washer, \"Steel\", \"A1\" or \"A4\" for a pin, none for a bearing (saved as a part property, and added to the name the insert gives it); name?; body_name?: the new body's name (default the next free Body1, Body2…; a name another body has isn't given twice); thread?: for a part with a metric thread, cosmetic (default: recorded on the face, the body unchanged) | \
         modeled (cut into the body over the standard's thread length from the tip, the start chamfered; slower, and refused past 80 \
         turns); offset?: mm or an expression, with at or picks: how far the part is moved out of the face along its hole, negative into it; auto_length?: bool (default false; with at, and no length: measure the stack of coaxial holes under each picked rim and \
         take the shortest standard length that engages the tapped layer min_engagement_d? nominal diameters (default 1.5; capped at the \
         tapped layer's depth, with a warning) without passing a blind \
         tapped hole's floor less two thread pitches (bottoming clearance), or, with no thread, with through_bolt?: bool, clears a nut and two pitches; washer_thickness_mm? (default 0) is the thickness of a washer not placed in the model, added under the head (ignored, with a warning, when the pick is on a placed washer); \
         when nothing fits the default length stays and warnings says why) → component, occurrence, created_bodies (the body made, by name), thread? (how the thread was made, for a part with a metric thread), \
         joint?, directions (each placement's head direction in the world, the one \
         chosen), and with at: occurrences, joints (one per pick, in pick order), with placements: occurrences (one per pose, in order); hardness_class?, property_class?, grade?, length_mm?, warnings? (non-blocking)",
        ),
    CommandSpec::new("parts.seats", "Resolve Fastener Seats", crate::checked!("parts.seats", resolve_seats))
        .icon("fastener")
        .noundo()
        .read_only()
        .contract(&SEATS_CONTRACT)
        .output(output_schema_for::<PartsSeats>)
        .params("picks: face or edge selections on bore walls, countersinks or their rims; countersunk_shank_diameter?: mm for a 90-degree countersink → one named joint origin, world point and axes and signed shank offset per distinct hole"),
    CommandSpec::new("parts.hole_size", "Size for a Hole", crate::checked!("parts.hole_size", hole_size))
        .icon("fastener")
        .noundo()
        .read_only()
        .contract(&HOLE_SIZE_CONTRACT)
        .output(output_schema_for::<PartsHoleSize>)
        .params(
            "family: as parts.library lists it; picks: [{type: face|edge, body, index, point}] on a hole's bore wall or rim (the first is answered) \
             → diameter (mm), size? (the size parts.insert makes for that hole: the screw the hole is tapped for, or the bolt a clearance hole's feature was made for while the hole is ISO 273's for it, else the largest that fits it), \
             thread? (the thread the hole's own feature taps it with)",
        ),
    CommandSpec::new("parts.resize", "Change Part Size", crate::checked!("parts.resize", resize_atomic)).begins_edit()
        .icon("scale")
        .contract(&RESIZE_CONTRACT)
        .output(output_schema_for::<ResizedPart>)
        .params("component: id|name of an inserted part; size?; length?; typed?: {key: mm}, a weld-on part's dimensions — rebuilds it (joints keep it seated; a weld-on part's weld follows); thread?: cosmetic | modeled, as parts.insert takes it (left out: as the part has it)"),
];

/// A family: (id, name, standard).
const FAMILIES: &[(&str, &str, &str)] = &[
    ("socket_head_cap_screw", "Socket head cap screw", "ISO 4762"),
    ("button_head_cap_screw", "Button head cap screw", "ISO 7380-1"),
    ("countersunk_socket_screw", "Countersunk socket screw", "ISO 10642"),
    ("pan_head_screw", "Pan head screw, cross recess", "ISO 7045"),
    ("socket_head_cap_screw_hexalobular", "Socket head cap screw, hexalobular (Torx)", "ISO 14579"),
    ("pan_head_screw_hexalobular", "Pan head screw, hexalobular (Torx)", "ISO 14583"),
    ("countersunk_screw_hexalobular", "Countersunk screw, hexalobular (Torx)", "ISO 14581"),
    ("hex_bolt", "Hex head bolt / screw", "ISO 4014 / ISO 4017"),
    ("hex_nut", "Hex nut", "ISO 4032"),
    ("hex_nut_thin", "Thin hex nut", "ISO 4035"),
    ("coupling_nut", "Coupling nut", "DIN 6334"),
    ("hex_nut_flange", "Hex flange nut", "ISO 4161"),
    ("washer", "Plain washer", "ISO 7089"),
    ("washer_narrow", "Plain washer, narrow series", "ISO 7092 / DIN 433"),
    ("washer_large", "Plain washer, large series", "ISO 7093-1 / DIN 9021"),
    ("washer_extra_large", "Plain washer, extra large series", "ISO 7094"),
    ("spring_washer", "Spring washer", "DIN 127"),
    ("set_screw", "Hex socket set screw, flat point", "ISO 4026"),
    ("set_screw_cone", "Hex socket set screw, cone point", "ISO 4027"),
    ("set_screw_dog", "Hex socket set screw, dog point", "ISO 4028"),
    ("shoulder_screw", "Shoulder screw", "ISO 7379 (similar to)"),
    ("dowel_pin", "Parallel pin (dowel)", "ISO 8734"),
    ("parallel_pin_unhardened", "Parallel pin, unhardened", "ISO 2338"),
    ("bearing", "Deep groove ball bearing (envelope)", "ISO 15 (600/6000/6200/68/69 series)"),
    // The woodworking families stand with the metric ones, before the GOST block (which the tests keep last).
    ("wood_screw", "Countersunk wood screw", "DIN 7997"),
    ("tee_nut", "Tee nut (prongs not modeled)", "DIN 1624"),
    ("hex_bolt_gost", "Hex head bolt", "GOST 7798-70"),
    ("socket_head_cap_screw_gost", "Socket head cap screw", "GOST 11738-84"),
    ("set_screw_gost", "Hex socket set screw, flat point", "GOST 11074-93"),
    ("hex_nut_gost", "Hex nut", "GOST 5915-70"),
    ("hex_nut_thin_gost", "Thin hex nut", "GOST 5916-70"),
    ("washer_gost", "Plain washer, product grade A", "GOST 11371-78"),
    ("washer_large_gost", "Large plain washer, product grade A", "GOST 6958-78"),
    ("dowel_pin_gost", "Parallel pin, unhardened", "GOST 3128-70"),
    ("hex_cap_screw_inch", "Hex cap screw (inch)", "ASME B18.2.1"),
    ("socket_head_cap_screw_inch", "Socket head cap screw (inch)", "ASME B18.3"),
    ("button_head_cap_screw_inch", "Button head cap screw (inch)", "ASME B18.3"),
    ("countersunk_socket_screw_inch", "Countersunk socket screw, 82° (inch)", "ASME B18.3"),
    ("set_screw_cup_inch", "Hex socket set screw, cup point (inch)", "ASME B18.3"),
    ("hex_nut_inch", "Hex nut (inch)", "ASME B18.2.2"),
    ("machine_screw_nut_inch", "Machine screw nut, hex (inch)", "ASME B18.2.2"),
    ("washer_sae", "Plain washer, SAE (narrow)", "ANSI B18.22.1 Type A"),
    ("washer_uss", "Plain washer, USS (wide)", "ANSI B18.22.1 Type A"),
    ("lock_washer_inch", "Spring lock washer, regular (inch)", "ASME B18.21.1"),
];

/// The ids other than a family's own that `parts.insert` and `parts.library` take for it: the
/// standards' names and a common one, as (alias, family).
const FAMILY_ALIASES: &[(&str, &str)] = &[
    ("iso_14579", "socket_head_cap_screw_hexalobular"),
    ("torx_socket_head_cap_screw", "socket_head_cap_screw_hexalobular"),
    ("iso_14583", "pan_head_screw_hexalobular"),
    ("torx_pan_head_screw", "pan_head_screw_hexalobular"),
    ("iso_14581", "countersunk_screw_hexalobular"),
    ("torx_countersunk_screw", "countersunk_screw_hexalobular"),
    ("din_433", "washer_narrow"),
    ("iso_7092", "washer_narrow"),
    ("narrow_washer", "washer_narrow"),
    ("iso_7093", "washer_large"),
    ("din_9021", "washer_large"),
    ("fender_washer", "washer_large"),
    ("iso_7094", "washer_extra_large"),
    ("din_6334", "coupling_nut"),
    ("din_127", "spring_washer"),
    ("iso_4035", "hex_nut_thin"),
    ("iso_4161", "hex_nut_flange"),
    ("flange_nut", "hex_nut_flange"),
    ("iso_2338", "parallel_pin_unhardened"),
];

/// A family's id, from the id or the alias it was asked for by (any case).
fn canonical_family(id: &str) -> String {
    let wanted = id.trim().to_ascii_lowercase();
    FAMILY_ALIASES.iter().find(|a| a.0 == wanted).map_or_else(|| id.to_string(), |a| a.1.to_string())
}

/// The hardness classes of a plain washer, softest first. ISO 7089, ISO 7092 and ISO 7093-1 define
/// 200 HV and 300 HV; 380 HV is accepted too, for hardened washers.
const HARDNESS_CLASSES: &[&str] = &["200 HV", "300 HV", "380 HV"];

/// The families that have a hardness class: the ISO plain washers of product grade A. ISO 7094 is
/// grade C and comes in one class only, 100 HV.
fn has_hardness(family: &str) -> bool {
    matches!(family, "washer" | "washer_narrow" | "washer_large")
}

/// The property classes of a steel screw or bolt (ISO 898-1) that `property_class` takes.
const PROPERTY_CLASSES: &[&str] = &["4.6", "4.8", "5.6", "5.8", "6.8", "8.8", "9.8", "10.9", "12.9"];

/// The property classes at which a washer under 300 HV is too soft for the screw's clamp load.
const HIGH_PROPERTY_CLASSES: &[&str] = &["10.9", "12.9"];

/// The materials a threaded part or a washer is made in, softest steel first: an ISO 898-1
/// property class for a screw, bolt or nut, an ISO 3506 stainless grade, or aluminium. The first
/// is the default.
const MATERIALS: &[&str] = &["8.8", "10.9", "12.9", "A2", "A4", "Aluminium"];

/// A pin is drawn stock with no property class of its own: plain steel or a stainless grade.
const PIN_MATERIALS: &[&str] = &["Steel", "A1", "A4"];

/// The materials a family's parts are made in, the first its default. A bearing is a bought unit
/// of hardened races and has none. The ASME B18.3 screws, the machine screw nut and the lock washer
/// have none either: [`MATERIALS`] names metric property classes, which are not theirs (#10316).
fn materials(family: &str) -> &'static [&'static str] {
    match family {
        "dowel_pin" | "dowel_pin_gost" | "parallel_pin_unhardened" => PIN_MATERIALS,
        "bearing"
        | "socket_head_cap_screw_inch"
        | "button_head_cap_screw_inch"
        | "countersunk_socket_screw_inch"
        | "set_screw_cup_inch"
        | "machine_screw_nut_inch"
        | "lock_washer_inch" => &[],
        _ => MATERIALS,
    }
}

/// The key of a standard part's own properties in its component's metadata: an object under a
/// reverse-DNS key, kept by the metadata as it is (no change to the design format).
const PART_PROPERTIES: &str = "com.solidcraft.part";

/// ISO 4762: (size, head diameter dk, head height k, socket s, socket depth t).
const SHCS: [(&str, f64, f64, f64, f64); 14] = [
    ("M2", 3.8, 2.0, 1.5, 1.0),
    ("M2.5", 4.5, 2.5, 2.0, 1.1),
    ("M3", 5.5, 3.0, 2.5, 1.3),
    ("M4", 7.0, 4.0, 3.0, 2.0),
    ("M5", 8.5, 5.0, 4.0, 2.5),
    ("M6", 10.0, 6.0, 5.0, 3.0),
    ("M8", 13.0, 8.0, 6.0, 4.0),
    ("M10", 16.0, 10.0, 8.0, 5.0),
    ("M12", 18.0, 12.0, 10.0, 6.0),
    ("M14", 21.0, 14.0, 12.0, 7.0),
    ("M16", 24.0, 16.0, 14.0, 8.0),
    ("M20", 30.0, 20.0, 17.0, 10.0),
    ("M24", 36.0, 24.0, 19.0, 12.0),
    ("M30", 45.0, 30.0, 22.0, 15.5),
];

/// ISO 7380-1: (size, head diameter dk, head height k, socket s, socket depth t, the last being
/// the key engagement depth, which is 0.59 to 0.63 k in the standard's sizes). The standard runs
/// M3 to M16.
///
/// M2 and M2.5 are not in it, in the 2022 edition either, and no other standard we found has
/// them; they are here because they are sold everywhere as "ISO 7380" screws (`off_standard`
/// marks them). Their rows are suppliers' figures, which the PR that added them lists by source:
/// the tables agree on dk, k and s (one lists the M2 head as 3.5 to 3.8 and one its socket as
/// 1.27), and t is from the one table that gives it for both. The M14 some suppliers list is
/// still left out.
const BHCS: [(&str, f64, f64, f64, f64); 10] = [
    ("M2", 3.5, 1.3, 1.3, 0.8),
    ("M2.5", 4.5, 1.5, 1.5, 1.0),
    ("M3", 5.7, 1.65, 2.0, 1.04),
    ("M4", 7.6, 2.2, 2.5, 1.3),
    ("M5", 9.5, 2.75, 3.0, 1.56),
    ("M6", 10.5, 3.3, 4.0, 2.08),
    ("M8", 14.0, 4.4, 5.0, 2.6),
    ("M10", 17.5, 5.5, 6.0, 3.12),
    ("M12", 21.0, 6.6, 8.0, 4.16),
    ("M16", 28.0, 8.8, 10.0, 5.2),
];

/// A button head's cylindrical flank, as a fraction of the head height k, and the flat top it
/// keeps around its socket, as a fraction of the socket's across-flats s. The flat clears the
/// socket's corners (0.577 s) at every size.
///
/// ISO 7380-1 draws neither, and a real button head has no flat at all: its crown curves on and
/// the socket's corners break through it. The flat is ours, so that the socket is a plain cut on
/// a plane. It costs us the standard's crown radius r1, which the head's own dk and k then fix:
/// the result is inside r1's tolerance at six of the eight sizes, 0.08 under it at M3 and 0.12
/// over it at M12. No one pair of fractions is inside it at all eight, and taking r1 as given
/// instead leaves no flat clear of the socket below M10, so dk, k, s and t are what we keep exact.
const BUTTON_FLANK: f64 = 0.15;
const BUTTON_FLAT: f64 = 0.7;

/// ISO 10642: (size, theoretical head diameter dk, head height k, socket s, key engagement t).
/// dk is the diameter of the 90° cone where it meets the top plane, so k = (dk − d) / 2 at every
/// size; the standard's real rim is rounded and a little smaller (dk max 5.81 at M3), which the
/// sharp cone does not draw. t is the standard's minimum engagement depth: the 2013 edition has it
/// larger at M4, M5, M8 and M10 (1.5, 1.9, 3 and 3.6), and these are the newer edition's. M14 is
/// the standard's non-preferred size. The standard runs M2 to M20 since its 2019 edition, which
/// added M2 and M2.5; one of the tables we compared lists those two, and its dk and k fit the cone.
const CSK: &[(&str, f64, f64, f64, f64)] = &[
    ("M2", 4.7, 1.35, 1.3, 0.75),
    ("M2.5", 5.88, 1.69, 1.5, 1.0),
    ("M3", 6.72, 1.86, 2.0, 1.1),
    ("M4", 8.96, 2.48, 2.5, 1.4),
    ("M5", 11.2, 3.1, 3.0, 1.75),
    ("M6", 13.44, 3.72, 4.0, 2.2),
    ("M8", 17.92, 4.96, 5.0, 2.9),
    ("M10", 22.4, 6.2, 6.0, 3.5),
    ("M12", 26.88, 7.44, 8.0, 4.3),
    ("M14", 30.8, 8.4, 10.0, 4.5),
    ("M16", 33.6, 8.8, 10.0, 4.8),
    ("M20", 40.32, 10.16, 12.0, 5.6),
];

/// ISO 7045 pan head screws with a type H cross recess: (size, head diameter dk, head height k,
/// the crown's radius rf, the recess's width across m, its penetration depth), all from the
/// standard's table 1 (2011 edition). dk and k are the
/// standard's maxima (its nominal sizes), rf its approximate radius, m its reference size and the
/// depth its type H minimum, as ISO 10642's key engagement is taken. M3.5 is the size the standard
/// asks to avoid. The standard runs M1.6 to M10.
const PAN: &[(&str, f64, f64, f64, f64, f64)] = &[
    ("M1.6", 3.2, 1.3, 2.5, 1.7, 0.7),
    ("M2", 4.0, 1.6, 3.2, 1.9, 0.9),
    ("M2.5", 5.0, 2.1, 4.0, 2.7, 1.15),
    ("M3", 5.6, 2.4, 5.0, 3.0, 1.4),
    ("M3.5", 7.0, 2.6, 6.0, 3.9, 1.4),
    ("M4", 8.0, 3.1, 6.5, 4.4, 1.9),
    ("M5", 9.5, 3.7, 8.0, 4.9, 2.4),
    ("M6", 12.0, 4.6, 10.0, 6.9, 3.1),
    ("M8", 16.0, 6.0, 13.0, 9.0, 4.0),
    ("M10", 20.0, 7.5, 16.0, 10.1, 5.2),
];

/// A pan head's cross recess, simplified as the hex sockets are: a plus of straight walls, m
/// across and `depth` deep, each arm this share of m wide. The standard gauges the recess rather
/// than drawing its tapered wings; a third of m is about as wide as a cross recess's slot is at
/// each of these sizes.
const CROSS_ARM: f64 = 1.0 / 3.0;

/// ISO 10664 hexalobular (Torx) sockets: (socket number, the diameter A over the lobes, the
/// diameter B between them, the lobes' radius Re). A and B are table 1's nominal sizes (2014
/// edition). The standard has no nominal radius: it defines the curves by its gauges, so Re is the
/// GO gauge's largest (table 3), and the radius of the curves between the lobes follows from the
/// two being tangent ([`lobes`]). It comes out within 0.12 mm of the gauge's own at every socket.
/// Only the sockets the screws below use are listed.
const HEXALOBULAR: &[(u32, f64, f64, f64)] = &[
    (6, 1.75, 1.27, 0.134),
    (8, 2.4, 1.75, 0.193),
    (10, 2.8, 2.05, 0.231),
    (15, 3.35, 2.4, 0.269),
    (20, 3.95, 2.85, 0.307),
    (25, 4.5, 3.25, 0.378),
    (30, 5.6, 4.05, 0.454),
    (45, 7.93, 5.64, 0.576),
    (50, 8.95, 6.45, 0.777),
    (55, 11.35, 8.05, 0.769),
    (60, 13.45, 9.6, 1.069),
    (70, 15.7, 11.2, 1.196),
    (80, 17.75, 12.8, 1.529),
    (90, 20.2, 14.4, 1.534),
];

/// ISO 14579 hexalobular socket head cap screws: (size, head diameter dk of a plain head, head
/// height k, socket number, penetration depth t), from the standard's table 1. dk and k are its
/// maxima (its nominal sizes) and t its minimum, as in the tables above. M14 and M18 are the sizes
/// the standard asks to avoid. The standard runs M2 to M20.
const TORX_CAP: &[(&str, f64, f64, u32, f64)] = &[
    ("M2", 3.8, 2.0, 6, 0.71),
    ("M2.5", 4.5, 2.5, 8, 0.91),
    ("M3", 5.5, 3.0, 10, 1.01),
    ("M4", 7.0, 4.0, 20, 1.42),
    ("M5", 8.5, 5.0, 25, 1.65),
    ("M6", 10.0, 6.0, 30, 2.02),
    ("M8", 13.0, 8.0, 45, 2.92),
    ("M10", 16.0, 10.0, 50, 3.62),
    ("M12", 18.0, 12.0, 55, 4.82),
    ("M14", 21.0, 14.0, 60, 5.62),
    ("M16", 24.0, 16.0, 70, 6.62),
    ("M18", 27.0, 18.0, 80, 7.5),
    ("M20", 30.0, 20.0, 90, 8.69),
];

/// ISO 14583 hexalobular socket pan head screws: (size, head diameter dk, head height k, the
/// crown's radius rf, socket number, penetration depth t), with dk, k and t taken as ISO 14579's
/// are. The head is ISO 7045's. M3.5 is the size the standard asks to avoid. It runs M2 to M10.
const TORX_PAN: &[(&str, f64, f64, f64, u32, f64)] = &[
    ("M2", 4.0, 1.6, 3.2, 6, 0.63),
    ("M2.5", 5.0, 2.1, 4.0, 8, 0.91),
    ("M3", 5.6, 2.4, 5.0, 10, 1.01),
    ("M3.5", 7.0, 2.6, 6.0, 15, 1.07),
    ("M4", 8.0, 3.1, 6.5, 20, 1.27),
    ("M5", 9.5, 3.7, 8.0, 25, 1.52),
    ("M6", 12.0, 4.6, 10.0, 30, 2.02),
    ("M8", 16.0, 6.0, 13.0, 45, 2.79),
    ("M10", 20.0, 7.5, 16.0, 50, 3.62),
];

/// ISO 14581 hexalobular socket countersunk flat head screws, common head style: (size, theoretical
/// head diameter dk, head height k, socket number, penetration depth t), from the standard's table 1
/// (2013 edition). dk is the diameter of the 90° cone where it meets the top plane, so
/// k = (dk − d) / 2, as in ISO 10642's table, though the two standards' heads differ in size. t is the
/// minimum. M3.5 is the size the standard asks to avoid. It runs M2 to M10.
const TORX_CSK: &[(&str, f64, f64, u32, f64)] = &[
    ("M2", 4.4, 1.2, 6, 0.51),
    ("M2.5", 5.5, 1.5, 8, 0.66),
    ("M3", 6.3, 1.65, 10, 0.7),
    ("M3.5", 8.2, 2.35, 15, 1.16),
    ("M4", 9.4, 2.7, 20, 1.14),
    ("M5", 10.4, 2.7, 25, 1.12),
    ("M6", 12.6, 3.3, 30, 1.39),
    ("M8", 17.3, 4.65, 45, 2.15),
    ("M10", 20.0, 5.0, 50, 2.41),
];

/// ISO 4014/4017 hex head: (size, across flats s, head height k).
const HEX_BOLT: [(&str, f64, f64); 14] = [
    ("M2", 4.0, 1.4),
    ("M2.5", 5.0, 1.7),
    ("M3", 5.5, 2.0),
    ("M4", 7.0, 2.8),
    ("M5", 8.0, 3.5),
    ("M6", 10.0, 4.0),
    ("M8", 13.0, 5.3),
    ("M10", 16.0, 6.4),
    ("M12", 18.0, 7.5),
    ("M14", 21.0, 8.8),
    ("M16", 24.0, 10.0),
    ("M20", 30.0, 12.5),
    ("M24", 36.0, 15.0),
    ("M30", 46.0, 18.7),
];

/// ISO 4161, the hexagon nut with flange: (size, across flats s, height m, flange diameter dc, flange edge thickness c).
/// The largest s, m and dc the standard allows, as the other nuts have, and its smallest c.
const FLANGE_NUT: [(&str, f64, f64, f64, f64); 8] = [
    ("M5", 8.0, 5.0, 11.8, 1.0),
    ("M6", 10.0, 6.0, 14.2, 1.1),
    ("M8", 13.0, 8.0, 17.9, 1.2),
    ("M10", 15.0, 10.0, 21.8, 1.5),
    ("M12", 18.0, 12.0, 26.0, 1.8),
    ("M14", 21.0, 14.0, 29.9, 2.1),
    ("M16", 24.0, 16.0, 34.5, 2.4),
    ("M20", 30.0, 20.0, 42.8, 3.0),
];

/// How steeply a flange nut's flange rises from its edge to the hexagon: the middle of ISO 4161's 15 to 25 degrees.
const FLANGE_SLOPE: f64 = 20.0;

/// ISO 4032: (size, across flats s, height m).
const HEX_NUT: [(&str, f64, f64); 14] = [
    ("M2", 4.0, 1.6),
    ("M2.5", 5.0, 2.0),
    ("M3", 5.5, 2.4),
    ("M4", 7.0, 3.2),
    ("M5", 8.0, 4.7),
    ("M6", 10.0, 5.2),
    ("M8", 13.0, 6.8),
    ("M10", 16.0, 8.4),
    ("M12", 18.0, 10.8),
    ("M14", 21.0, 12.8),
    ("M16", 24.0, 14.8),
    ("M20", 30.0, 18.0),
    ("M24", 36.0, 21.5),
    ("M30", 46.0, 25.6),
];

/// ISO 4035 thin hex nuts (jam nuts), chamfered, with the coarse thread ([`metric`]): (size, across
/// flats s, height m). M14, M18, M22, M27 and M33 are the standard's non-preferred sizes. Only
/// M3 to M36 are here.
const ISO_THIN_NUT: &[(&str, f64, f64)] = &[
    ("M3", 5.5, 1.8),
    ("M4", 7.0, 2.2),
    ("M5", 8.0, 2.7),
    ("M6", 10.0, 3.2),
    ("M8", 13.0, 4.0),
    ("M10", 16.0, 5.0),
    ("M12", 18.0, 6.0),
    ("M14", 21.0, 7.0),
    ("M16", 24.0, 8.0),
    ("M18", 27.0, 9.0),
    ("M20", 30.0, 10.0),
    ("M22", 34.0, 11.0),
    ("M24", 36.0, 12.0),
    ("M27", 41.0, 13.5),
    ("M30", 46.0, 15.0),
    ("M33", 50.0, 16.5),
    ("M36", 55.0, 18.0),
];

/// DIN 6334 coupling nuts, chamfered, with the coarse thread ([`metric`]): (size, across flats s,
/// height m, three times the thread's diameter). M10, M12, M14 and M22 keep the widths of the older
/// DIN nuts (17, 19, 22 and 32), where ISO 4032 has 16, 18, 21 and 34.
const COUPLING_NUT: &[(&str, f64, f64)] = &[
    ("M6", 10.0, 18.0),
    ("M8", 13.0, 24.0),
    ("M10", 17.0, 30.0),
    ("M12", 19.0, 36.0),
    ("M14", 22.0, 42.0),
    ("M16", 24.0, 48.0),
    ("M18", 27.0, 54.0),
    ("M20", 30.0, 60.0),
    ("M22", 32.0, 66.0),
    ("M24", 36.0, 72.0),
    ("M30", 46.0, 90.0),
    ("M36", 55.0, 108.0),
];

/// ISO 7089: (size, inner d1, outer d2, thickness h).
const WASHER: [(&str, f64, f64, f64); 14] = [
    ("M2", 2.2, 5.0, 0.3),
    ("M2.5", 2.7, 6.0, 0.5),
    ("M3", 3.2, 7.0, 0.5),
    ("M4", 4.3, 9.0, 0.8),
    ("M5", 5.3, 10.0, 1.0),
    ("M6", 6.4, 12.0, 1.6),
    ("M8", 8.4, 16.0, 1.6),
    ("M10", 10.5, 20.0, 2.0),
    ("M12", 13.0, 24.0, 2.5),
    ("M14", 15.0, 28.0, 2.5),
    ("M16", 17.0, 30.0, 3.0),
    ("M20", 21.0, 37.0, 3.0),
    ("M24", 25.0, 44.0, 4.0),
    ("M30", 31.0, 56.0, 4.0),
];

/// ISO 7092 (DIN 433) narrow plain washers, small series: (size, inner d1, outer d2, thickness h).
const NARROW_WASHER: &[(&str, f64, f64, f64)] = &[
    ("M1.6", 1.7, 3.5, 0.3),
    ("M2", 2.2, 4.5, 0.3),
    ("M2.5", 2.7, 5.0, 0.5),
    ("M3", 3.2, 6.0, 0.5),
    ("M4", 4.3, 8.0, 0.5),
    ("M5", 5.3, 9.0, 1.0),
    ("M6", 6.4, 11.0, 1.6),
    ("M8", 8.4, 15.0, 1.6),
    ("M10", 10.5, 18.0, 1.6),
    ("M12", 13.0, 20.0, 2.0),
    ("M14", 15.0, 24.0, 2.5),
    ("M16", 17.0, 28.0, 2.5),
    ("M20", 21.0, 34.0, 3.0),
    ("M24", 25.0, 39.0, 4.0),
    ("M30", 31.0, 50.0, 4.0),
    ("M36", 37.0, 60.0, 5.0),
];

/// ISO 7093-1 plain washers, large series, product grade A: (size, inner d1, outer d2, thickness h).
/// M3.5, M14, M18, M22, M27 and M33 are the standard's non-preferred sizes. It replaced DIN 9021,
/// whose holes for M18, M20 and M24 were 1 mm wider.
const LARGE_WASHER: &[(&str, f64, f64, f64)] = &[
    ("M3", 3.2, 9.0, 0.8),
    ("M3.5", 3.7, 11.0, 0.8),
    ("M4", 4.3, 12.0, 1.0),
    ("M5", 5.3, 15.0, 1.0),
    ("M6", 6.4, 18.0, 1.6),
    ("M8", 8.4, 24.0, 2.0),
    ("M10", 10.5, 30.0, 2.5),
    ("M12", 13.0, 37.0, 3.0),
    ("M14", 15.0, 44.0, 3.0),
    ("M16", 17.0, 50.0, 3.0),
    ("M18", 19.0, 56.0, 4.0),
    ("M20", 21.0, 60.0, 4.0),
    ("M22", 23.0, 66.0, 5.0),
    ("M24", 25.0, 72.0, 5.0),
    ("M27", 30.0, 85.0, 6.0),
    ("M30", 33.0, 92.0, 6.0),
    ("M33", 36.0, 105.0, 6.0),
    ("M36", 39.0, 110.0, 8.0),
];

/// ISO 7094 plain washers, extra large series, product grade C: (size, inner d1, outer d2,
/// thickness h). M14, M18, M22, M27 and M33 are the standard's non-preferred sizes.
const EXTRA_LARGE_WASHER: &[(&str, f64, f64, f64)] = &[
    ("M5", 5.5, 18.0, 2.0),
    ("M6", 6.6, 22.0, 2.0),
    ("M8", 9.0, 28.0, 3.0),
    ("M10", 11.0, 34.0, 3.0),
    ("M12", 13.5, 44.0, 4.0),
    ("M14", 15.5, 50.0, 4.0),
    ("M16", 17.5, 56.0, 5.0),
    ("M18", 20.0, 60.0, 5.0),
    ("M20", 22.0, 72.0, 6.0),
    ("M22", 24.0, 80.0, 6.0),
    ("M24", 26.0, 85.0, 6.0),
    ("M27", 30.0, 98.0, 6.0),
    ("M30", 33.0, 105.0, 6.0),
    ("M33", 36.0, 115.0, 8.0),
    ("M36", 39.0, 125.0, 8.0),
];

/// ISO 4026: (size, socket s, socket depth t). The standard runs M1.6 to M24, with the same sockets as
/// ISO 4027 and ISO 4028 at each size.
const SET_SCREW: &[(&str, f64, f64)] = &[
    ("M1.6", 0.7, 0.7),
    ("M2", 0.9, 0.8),
    ("M2.5", 1.3, 1.2),
    ("M3", 1.5, 1.2),
    ("M4", 2.0, 1.5),
    ("M5", 2.5, 2.0),
    ("M6", 3.0, 2.0),
    ("M8", 4.0, 3.0),
    ("M10", 5.0, 4.0),
    ("M12", 6.0, 4.8),
    ("M16", 8.0, 6.4),
    ("M20", 10.0, 8.0),
    ("M24", 12.0, 10.0),
];

/// DIN 127 spring washers: (size, inner diameter, outer diameter, section width, section
/// thickness, free height). One coil of a rectangular section, so the free height is what it stands.
const SPRING_WASHER: &[(&str, f64, f64, f64, f64, f64)] = &[
    ("M3", 3.1, 6.2, 1.3, 0.8, 1.6),
    ("M4", 4.1, 7.6, 1.5, 0.9, 1.8),
    ("M5", 5.1, 9.2, 1.8, 1.2, 2.4),
    ("M6", 6.1, 11.8, 2.5, 1.6, 3.2),
    ("M8", 8.1, 14.8, 3.0, 2.0, 4.0),
    ("M10", 10.2, 18.1, 3.5, 2.2, 4.4),
    ("M12", 12.2, 21.1, 4.0, 2.5, 5.0),
    ("M14", 14.2, 24.1, 4.5, 3.0, 6.0),
    ("M16", 16.2, 27.4, 5.0, 3.5, 7.0),
    ("M18", 18.2, 29.4, 5.0, 3.5, 7.0),
    ("M20", 20.2, 33.6, 6.0, 4.0, 8.0),
    ("M22", 22.5, 35.9, 6.0, 4.0, 8.0),
    ("M24", 24.5, 40.0, 7.0, 5.0, 10.0),
];

/// The share of a spring washer's turn its ends leave open.
const SPRING_WASHER_GAP: f64 = 7.0;

/// ISO 7379 shoulder screws. The part is named by the ground shoulder under its head.
#[derive(Clone, Copy)]
struct Shoulder {
    shoulder: f64,
    thread: f64,
    thread_length: f64,
    head_diameter: f64,
    head_height: f64,
    socket: f64,
    socket_depth: f64,
    thread_chamfer: f64,
    thread_relief_dia: f64,
    thread_relief_width: f64,
    head_relief_dia: f64,
    head_relief_width: f64,
    head_chamfer: f64,
}

const SHOULDER: &[Shoulder] = &[
    Shoulder {
        shoulder: 4.0,
        thread: 3.0,
        thread_length: 7.0,
        head_diameter: 7.0,
        head_height: 3.0,
        socket: 2.0,
        socket_depth: 1.6,
        thread_chamfer: 0.31,
        thread_relief_dia: 2.5,
        thread_relief_width: 0.5,
        head_relief_dia: 3.5,
        head_relief_width: 0.5,
        head_chamfer: 0.4,
    },
    Shoulder {
        shoulder: 5.0,
        thread: 4.0,
        thread_length: 8.0,
        head_diameter: 9.0,
        head_height: 4.0,
        socket: 2.5,
        socket_depth: 2.0,
        thread_chamfer: 0.43,
        thread_relief_dia: 3.3,
        thread_relief_width: 0.7,
        head_relief_dia: 4.3,
        head_relief_width: 0.7,
        head_chamfer: 0.5,
    },
    Shoulder {
        shoulder: 6.0,
        thread: 5.0,
        thread_length: 9.5,
        head_diameter: 10.0,
        head_height: 4.5,
        socket: 3.0,
        socket_depth: 2.4,
        thread_chamfer: 0.49,
        thread_relief_dia: 4.2,
        thread_relief_width: 0.8,
        head_relief_dia: 5.2,
        head_relief_width: 0.8,
        head_chamfer: 0.6,
    },
    Shoulder {
        shoulder: 8.0,
        thread: 6.0,
        thread_length: 11.0,
        head_diameter: 13.0,
        head_height: 5.5,
        socket: 4.0,
        socket_depth: 3.3,
        thread_chamfer: 0.61,
        thread_relief_dia: 5.0,
        thread_relief_width: 1.0,
        head_relief_dia: 7.0,
        head_relief_width: 1.0,
        head_chamfer: 0.8,
    },
    Shoulder {
        shoulder: 10.0,
        thread: 8.0,
        thread_length: 13.0,
        head_diameter: 16.0,
        head_height: 7.0,
        socket: 5.0,
        socket_depth: 4.2,
        thread_chamfer: 0.77,
        thread_relief_dia: 6.75,
        thread_relief_width: 1.25,
        head_relief_dia: 8.75,
        head_relief_width: 1.25,
        head_chamfer: 1.0,
    },
    Shoulder {
        shoulder: 12.0,
        thread: 10.0,
        thread_length: 16.0,
        head_diameter: 18.0,
        head_height: 9.0,
        socket: 6.0,
        socket_depth: 4.9,
        thread_chamfer: 0.92,
        thread_relief_dia: 8.5,
        thread_relief_width: 1.5,
        head_relief_dia: 10.5,
        head_relief_width: 1.5,
        head_chamfer: 1.2,
    },
    Shoulder {
        shoulder: 16.0,
        thread: 12.0,
        thread_length: 18.0,
        head_diameter: 24.0,
        head_height: 11.0,
        socket: 8.0,
        socket_depth: 6.6,
        thread_chamfer: 1.07,
        thread_relief_dia: 10.25,
        thread_relief_width: 1.75,
        head_relief_dia: 14.25,
        head_relief_width: 1.75,
        head_chamfer: 1.6,
    },
    Shoulder {
        shoulder: 20.0,
        thread: 16.0,
        thread_length: 22.0,
        head_diameter: 30.0,
        head_height: 14.0,
        socket: 10.0,
        socket_depth: 8.8,
        thread_chamfer: 1.23,
        thread_relief_dia: 14.0,
        thread_relief_width: 2.0,
        head_relief_dia: 18.0,
        head_relief_width: 2.0,
        head_chamfer: 2.0,
    },
    Shoulder {
        shoulder: 24.0,
        thread: 20.0,
        thread_length: 27.0,
        head_diameter: 36.0,
        head_height: 16.0,
        socket: 12.0,
        socket_depth: 10.0,
        thread_chamfer: 1.53,
        thread_relief_dia: 17.5,
        thread_relief_width: 2.5,
        head_relief_dia: 21.5,
        head_relief_width: 2.5,
        head_chamfer: 2.4,
    },
];

/// The lengths a shoulder screw is sold in (mm), the union of the sizes' ladders.
const SHOULDER_LENGTHS: [f64; 22] =
    [4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0, 65.0, 70.0, 80.0, 90.0, 100.0, 120.0];

/// ISO 4027: (size, socket s, socket depth t, the flat the cone ends in). The standard starts at
/// M1.6.
const SET_SCREW_CONE: &[(&str, f64, f64, f64)] = &[
    ("M1.6", 0.7, 0.7, 0.4),
    ("M2", 0.9, 0.8, 0.5),
    ("M2.5", 1.3, 1.2, 0.65),
    ("M3", 1.5, 1.2, 0.75),
    ("M4", 2.0, 1.5, 1.0),
    ("M5", 2.5, 2.0, 1.25),
    ("M6", 3.0, 2.0, 1.5),
    ("M8", 4.0, 3.0, 2.0),
    ("M10", 5.0, 4.0, 2.5),
    ("M12", 6.0, 4.8, 3.0),
    ("M16", 8.0, 6.4, 4.0),
    ("M20", 10.0, 8.0, 5.0),
    ("M24", 12.0, 10.0, 6.0),
];

/// ISO 4028: (size, socket s, socket depth t, dog diameter, dog length).
const SET_SCREW_DOG: &[(&str, f64, f64, f64, f64)] = &[
    ("M1.6", 0.7, 0.7, 0.8, 0.5),
    ("M2", 0.9, 0.8, 1.0, 0.6),
    ("M2.5", 1.3, 1.2, 1.5, 0.8),
    ("M3", 1.5, 1.2, 2.0, 0.9),
    ("M4", 2.0, 1.5, 2.5, 1.1),
    ("M5", 2.5, 2.0, 3.5, 1.4),
    ("M6", 3.0, 2.0, 4.0, 1.6),
    ("M8", 4.0, 3.0, 5.5, 2.1),
    ("M10", 5.0, 4.0, 7.0, 2.6),
    ("M12", 6.0, 4.8, 8.5, 3.1),
    ("M16", 8.0, 6.4, 12.0, 4.2),
    ("M20", 10.0, 8.0, 15.0, 5.2),
    ("M24", 12.0, 10.0, 18.0, 6.2),
];

/// ISO 8734: the diameters, and each size's `max_round_length` — how far the rim of a rounded end
/// sits back from the tip.
const DOWEL: [(f64, f64); 9] = [(2.0, 0.27), (3.0, 0.4), (4.0, 0.54), (5.0, 0.67), (6.0, 0.8), (8.0, 1.07), (10.0, 1.34), (12.0, 1.61), (16.0, 2.14)];

/// ISO 2338 unhardened parallel pins: the diameters, and each size's end length c (the standard's
/// approximate chamfer). The end is drawn rounded over c, as the GOST pins' are.
const ISO_PIN: &[(f64, f64)] = &[
    (0.6, 0.12),
    (0.8, 0.16),
    (1.0, 0.2),
    (1.2, 0.25),
    (1.5, 0.3),
    (2.0, 0.35),
    (2.5, 0.4),
    (3.0, 0.5),
    (4.0, 0.63),
    (5.0, 0.8),
    (6.0, 1.2),
    (8.0, 1.6),
    (10.0, 2.0),
    (12.0, 2.5),
    (16.0, 3.0),
    (20.0, 3.5),
    (25.0, 4.0),
    (30.0, 5.0),
    (40.0, 6.3),
    (50.0, 8.0),
];

/// ISO 2338 pin lengths (mm): 2 to 6, then every 2 to 32, every 5 to 100 and every 20 to 200.
const ISO_PIN_LENGTHS: [f64; 37] = [
    2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0, 24.0, 26.0, 28.0, 30.0, 32.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0, 65.0,
    70.0, 75.0, 80.0, 85.0, 90.0, 95.0, 100.0, 120.0, 140.0, 160.0, 180.0, 200.0,
];

/// How deep the recess between a bearing's land and its shoulder is, in mm.
const BEARING_RECESS: f64 = 0.2;

/// Bearings, ISO 15's envelope of the rings: (designation, bore, outside diameter, width, the
/// chamfer on each face, and how wide the land around the bore and the outside is).
///
/// The 600, 6000 and 6200 series come first, as they always have (Insert Part opens on the first
/// row). From a 25 mm bore up (6005 and 6205) their chamfer and land are taken as for the 68 series;
/// the smaller ones have lands of their own, 0.19 to 0.26 of the ring section and 0.22 on average.
///
/// The thin-section 68 series follows: bore, outside diameter and width are ISO 15's
/// dimension series 18 (its table 2, diameter series 8), the chamfer its smallest permissible
/// r_s min, and the land 0.22 of the ring section, the average of those smaller rows. A shielded (`ZZ`) 68
/// bearing below a 10 mm bore is wider than the open one, so it has its own row: its width is
/// ISO 15's wider dimension series of the same bore and outside diameter (table 2 again), 38 up
/// to 685ZZ and 28 from 686ZZ, as the shielded ones are sold. Elsewhere a shielded bearing has the open one's
/// envelope.
///
/// The 69 series, a little thicker than the 68 at the same bore, comes last. Its sizes are ISO 15's
/// dimension series 19 (its table 3, diameter series 9), with the chamfer and the land taken as for
/// the 68 series. Only 692ZZ and 693ZZ are sold wider than the open bearing, at the width of
/// dimension series 39.
const BEARINGS: &[(&str, f64, f64, f64, f64, f64, f64)] = &[
    ("625", 5.0, 16.0, 5.0, 0.3, 0.3, 1.39),
    ("626", 6.0, 19.0, 6.0, 0.3, 0.3, 1.25),
    ("608", 8.0, 22.0, 7.0, 0.3, 0.3, 1.4),
    ("6000", 10.0, 26.0, 8.0, 0.3, 0.3, 1.7),
    ("6001", 12.0, 28.0, 8.0, 0.3, 0.3, 1.64),
    ("6002", 15.0, 32.0, 9.0, 0.3, 0.3, 1.9),
    ("6003", 17.0, 35.0, 10.0, 0.3, 0.3, 1.9),
    ("6004", 20.0, 42.0, 12.0, 0.6, 0.6, 2.41),
    ("6005", 25.0, 47.0, 12.0, 0.6, 0.6, 2.42),
    ("6006", 30.0, 55.0, 13.0, 1.0, 1.0, 2.75),
    ("6007", 35.0, 62.0, 14.0, 1.0, 1.0, 2.97),
    ("6008", 40.0, 68.0, 15.0, 1.0, 1.0, 3.08),
    ("6009", 45.0, 75.0, 16.0, 1.0, 1.0, 3.3),
    ("6010", 50.0, 80.0, 16.0, 1.0, 1.0, 3.3),
    ("6200", 10.0, 30.0, 9.0, 0.6, 0.6, 2.64),
    ("6201", 12.0, 32.0, 10.0, 0.6, 0.6, 2.33),
    ("6202", 15.0, 35.0, 11.0, 0.6, 0.6, 2.25),
    ("6203", 17.0, 40.0, 12.0, 0.6, 0.6, 2.51),
    ("6204", 20.0, 47.0, 14.0, 1.0, 1.0, 3.21),
    ("6205", 25.0, 52.0, 15.0, 1.0, 1.0, 2.97),
    ("6206", 30.0, 62.0, 16.0, 1.0, 1.0, 3.52),
    ("6207", 35.0, 72.0, 17.0, 1.1, 1.1, 4.07),
    ("6208", 40.0, 80.0, 18.0, 1.1, 1.1, 4.4),
    ("6209", 45.0, 85.0, 19.0, 1.1, 1.1, 4.4),
    ("6210", 50.0, 90.0, 20.0, 1.1, 1.1, 4.4),
    ("681", 1.0, 3.0, 1.0, 0.05, 0.05, 0.22),
    ("682", 2.0, 5.0, 1.5, 0.08, 0.08, 0.33),
    ("683", 3.0, 7.0, 2.0, 0.1, 0.1, 0.44),
    ("684", 4.0, 9.0, 2.5, 0.1, 0.1, 0.55),
    ("685", 5.0, 11.0, 3.0, 0.15, 0.15, 0.66),
    ("686", 6.0, 13.0, 3.5, 0.15, 0.15, 0.77),
    ("687", 7.0, 14.0, 3.5, 0.15, 0.15, 0.77),
    ("688", 8.0, 16.0, 4.0, 0.2, 0.2, 0.88),
    ("689", 9.0, 17.0, 4.0, 0.2, 0.2, 0.88),
    ("6800", 10.0, 19.0, 5.0, 0.3, 0.3, 0.99),
    ("6801", 12.0, 21.0, 5.0, 0.3, 0.3, 0.99),
    ("6802", 15.0, 24.0, 5.0, 0.3, 0.3, 0.99),
    ("6803", 17.0, 26.0, 5.0, 0.3, 0.3, 0.99),
    ("6804", 20.0, 32.0, 7.0, 0.3, 0.3, 1.32),
    ("6805", 25.0, 37.0, 7.0, 0.3, 0.3, 1.32),
    ("6806", 30.0, 42.0, 7.0, 0.3, 0.3, 1.32),
    ("6807", 35.0, 47.0, 7.0, 0.3, 0.3, 1.32),
    ("6808", 40.0, 52.0, 7.0, 0.3, 0.3, 1.32),
    ("6809", 45.0, 58.0, 7.0, 0.3, 0.3, 1.43),
    ("6810", 50.0, 65.0, 7.0, 0.3, 0.3, 1.65),
    ("682ZZ", 2.0, 5.0, 2.3, 0.08, 0.08, 0.33),
    ("683ZZ", 3.0, 7.0, 3.0, 0.1, 0.1, 0.44),
    ("684ZZ", 4.0, 9.0, 4.0, 0.1, 0.1, 0.55),
    ("685ZZ", 5.0, 11.0, 5.0, 0.15, 0.15, 0.66),
    ("686ZZ", 6.0, 13.0, 5.0, 0.15, 0.15, 0.77),
    ("687ZZ", 7.0, 14.0, 5.0, 0.15, 0.15, 0.77),
    ("688ZZ", 8.0, 16.0, 5.0, 0.2, 0.2, 0.88),
    ("689ZZ", 9.0, 17.0, 5.0, 0.2, 0.2, 0.88),
    ("691", 1.0, 4.0, 1.6, 0.1, 0.1, 0.33),
    ("692", 2.0, 6.0, 2.3, 0.15, 0.15, 0.44),
    ("693", 3.0, 8.0, 3.0, 0.15, 0.15, 0.55),
    ("694", 4.0, 11.0, 4.0, 0.15, 0.15, 0.77),
    ("695", 5.0, 13.0, 4.0, 0.2, 0.2, 0.88),
    ("696", 6.0, 15.0, 5.0, 0.2, 0.2, 0.99),
    ("697", 7.0, 17.0, 5.0, 0.3, 0.3, 1.1),
    ("698", 8.0, 19.0, 6.0, 0.3, 0.3, 1.21),
    ("699", 9.0, 20.0, 6.0, 0.3, 0.3, 1.21),
    ("6900", 10.0, 22.0, 6.0, 0.3, 0.3, 1.32),
    ("6901", 12.0, 24.0, 6.0, 0.3, 0.3, 1.32),
    ("6902", 15.0, 28.0, 7.0, 0.3, 0.3, 1.43),
    ("6903", 17.0, 30.0, 7.0, 0.3, 0.3, 1.43),
    ("6904", 20.0, 37.0, 9.0, 0.3, 0.3, 1.87),
    ("6905", 25.0, 42.0, 9.0, 0.3, 0.3, 1.87),
    ("6906", 30.0, 47.0, 9.0, 0.3, 0.3, 1.87),
    ("6907", 35.0, 55.0, 10.0, 0.6, 0.6, 2.2),
    ("6908", 40.0, 62.0, 12.0, 0.6, 0.6, 2.42),
    ("6909", 45.0, 68.0, 12.0, 0.6, 0.6, 2.53),
    ("6910", 50.0, 72.0, 12.0, 0.6, 0.6, 2.42),
    ("692ZZ", 2.0, 6.0, 3.0, 0.15, 0.15, 0.44),
    ("693ZZ", 3.0, 8.0, 4.0, 0.15, 0.15, 0.55),
];

/// GOST 7798-70 hex head bolts and GOST 5915-70 hex nuts, both product grade B, with the coarse
/// thread of GOST 24705 (ISO 261's coarse pitches: the thread is the thread service's ISO metric
/// coarse size of the same name, [`metric`]): (size, width across flats S, bolt head height k, nut
/// height m). The two standards share S; the bolts start at M6, so the smaller sizes have no k.
/// M3.5, M14, M18, M22 and M27 are the sizes both standards put in brackets (not recommended).
///
/// S is the main table's. Each standard's appendix 2 also allows the widths older hardware has:
/// 17, 19, 22 and 32 for M10, M12, M14 and M22. Those are not built here.
const GOST_HEX: &[(&str, f64, Option<f64>, f64)] = &[
    ("M1.6", 3.2, None, 1.3),
    ("M2", 4.0, None, 1.6),
    ("M2.5", 5.0, None, 2.0),
    ("M3", 5.5, None, 2.4),
    ("M3.5", 6.0, None, 2.8),
    ("M4", 7.0, None, 3.2),
    ("M5", 8.0, None, 4.7),
    ("M6", 10.0, Some(4.0), 5.2),
    ("M8", 13.0, Some(5.3), 6.8),
    ("M10", 16.0, Some(6.4), 8.4),
    ("M12", 18.0, Some(7.5), 10.8),
    ("M14", 21.0, Some(8.8), 12.8),
    ("M16", 24.0, Some(10.0), 14.8),
    ("M18", 27.0, Some(12.0), 16.4),
    ("M20", 30.0, Some(12.5), 18.0),
    ("M22", 34.0, Some(14.0), 19.8),
    ("M24", 36.0, Some(15.0), 21.5),
    ("M27", 41.0, Some(17.0), 23.6),
    ("M30", 46.0, Some(18.7), 25.6),
    ("M36", 55.0, Some(22.5), 31.0),
    ("M42", 65.0, Some(26.0), 34.0),
    ("M48", 75.0, Some(30.0), 38.0),
];

/// GOST 5916-70 thin hex nuts, product grade B, with the coarse thread of GOST 24705 ([`metric`]):
/// (size, width across flats S, height m). M1, M1.4, M3.5, M14, M18, M22 and M27 are the sizes the
/// standard puts in brackets. S is the main table's, as for the nuts above.
const GOST_THIN_NUT: &[(&str, f64, f64)] = &[
    ("M1", 3.2, 0.8),
    ("M1.4", 3.2, 0.8),
    ("M1.6", 3.2, 1.0),
    ("M2", 4.0, 1.2),
    ("M2.5", 5.0, 1.6),
    ("M3", 5.5, 1.8),
    ("M3.5", 6.0, 2.0),
    ("M4", 7.0, 2.2),
    ("M5", 8.0, 2.7),
    ("M6", 10.0, 3.2),
    ("M8", 13.0, 4.0),
    ("M10", 16.0, 5.0),
    ("M12", 18.0, 6.0),
    ("M14", 21.0, 7.0),
    ("M16", 24.0, 8.0),
    ("M18", 27.0, 9.0),
    ("M20", 30.0, 10.0),
    ("M22", 34.0, 11.0),
    ("M24", 36.0, 12.0),
    ("M27", 41.0, 13.5),
    ("M30", 46.0, 15.0),
    ("M36", 55.0, 18.0),
    ("M42", 65.0, 21.0),
    ("M48", 75.0, 24.0),
];

/// GOST 11738-84 socket head cap screws, product grade A: (size, head diameter D, head height k,
/// socket S, socket depth t, the last being the standard's minimum). The standard gives no pitch
/// of its own: the thread is GOST 24705's, here with the coarse pitch ([`metric`]). M14, M18, M22,
/// M27 and M33 are the sizes it puts in brackets.
const GOST_SHCS: &[(&str, f64, f64, f64, f64)] = &[
    ("M3", 5.5, 3.0, 2.5, 1.3),
    ("M4", 7.0, 4.0, 3.0, 2.0),
    ("M5", 8.5, 5.0, 4.0, 2.5),
    ("M6", 10.0, 6.0, 5.0, 3.0),
    ("M8", 13.0, 8.0, 6.0, 4.0),
    ("M10", 16.0, 10.0, 8.0, 5.0),
    ("M12", 18.0, 12.0, 10.0, 6.0),
    ("M14", 21.0, 14.0, 12.0, 7.0),
    ("M16", 24.0, 16.0, 14.0, 8.0),
    ("M18", 27.0, 18.0, 14.0, 9.0),
    ("M20", 30.0, 20.0, 17.0, 10.0),
    ("M22", 33.0, 22.0, 17.0, 11.0),
    ("M24", 36.0, 24.0, 19.0, 12.0),
    ("M27", 40.0, 27.0, 19.0, 13.5),
    ("M30", 45.0, 30.0, 22.0, 15.5),
    ("M33", 50.0, 33.0, 24.0, 17.5),
    ("M36", 54.0, 36.0, 27.0, 19.0),
];

/// GOST 11074-93 hex socket set screws with a flat point, with the coarse thread of GOST 24705
/// ([`metric`]): (size, socket S, socket depth t). t is the standard's minimum key engagement for
/// the shorter screws of each size (the longer ones have a deeper socket), as in the ISO 4026
/// table above.
const GOST_SET_SCREW: &[(&str, f64, f64)] = &[
    ("M1.6", 0.7, 0.7),
    ("M2", 0.9, 0.8),
    ("M2.5", 1.3, 1.2),
    ("M3", 1.5, 1.2),
    ("M4", 2.0, 1.5),
    ("M5", 2.5, 2.0),
    ("M6", 3.0, 2.0),
    ("M8", 4.0, 3.0),
    ("M10", 5.0, 4.0),
    ("M12", 6.0, 4.8),
    ("M16", 8.0, 6.4),
    ("M20", 10.0, 8.0),
    ("M24", 12.0, 10.0),
];

/// GOST 11371-78 plain washers, version 1 (no chamfer), product grade A: (size, the thread
/// diameter it is for; inner d1, outer d2, thickness s). Grade C has the same d2 and s and a
/// wider hole.
const GOST_WASHER: &[(&str, f64, f64, f64)] = &[
    ("M1", 1.1, 3.5, 0.3),
    ("M1.2", 1.3, 4.0, 0.3),
    ("M1.4", 1.5, 4.0, 0.3),
    ("M1.6", 1.7, 4.0, 0.3),
    ("M2", 2.2, 5.0, 0.3),
    ("M2.5", 2.7, 6.0, 0.5),
    ("M3", 3.2, 7.0, 0.5),
    ("M3.5", 3.7, 8.0, 0.5),
    ("M4", 4.3, 9.0, 0.8),
    ("M5", 5.3, 10.0, 1.0),
    ("M6", 6.4, 12.0, 1.6),
    ("M8", 8.4, 16.0, 1.6),
    ("M10", 10.5, 20.0, 2.0),
    ("M12", 13.0, 24.0, 2.5),
    ("M14", 15.0, 28.0, 2.5),
    ("M16", 17.0, 30.0, 3.0),
    ("M18", 19.0, 34.0, 3.0),
    ("M20", 21.0, 37.0, 3.0),
    ("M22", 23.0, 39.0, 3.0),
    ("M24", 25.0, 44.0, 4.0),
    ("M27", 28.0, 50.0, 4.0),
    ("M30", 31.0, 56.0, 4.0),
    ("M33", 34.0, 60.0, 5.0),
    ("M36", 37.0, 66.0, 5.0),
    ("M39", 40.0, 72.0, 6.0),
    ("M42", 43.0, 78.0, 7.0),
    ("M48", 50.0, 92.0, 8.0),
];

/// GOST 6958-78 large plain washers, product grade A: (size, inner d1, outer d2, thickness s).
/// The standard's M42 and M48 washers exist in grade C only, so they are not here.
const GOST_LARGE_WASHER: &[(&str, f64, f64, f64)] = &[
    ("M1", 1.1, 4.0, 0.3),
    ("M1.2", 1.3, 4.0, 0.3),
    ("M1.6", 1.7, 5.0, 0.3),
    ("M2", 2.2, 6.0, 0.5),
    ("M2.5", 2.7, 8.0, 0.5),
    ("M3", 3.2, 9.0, 0.8),
    ("M3.5", 3.7, 11.0, 0.8),
    ("M4", 4.3, 12.0, 1.0),
    ("M5", 5.3, 15.0, 1.2),
    ("M6", 6.4, 18.0, 1.6),
    ("M8", 8.4, 24.0, 2.0),
    ("M10", 10.5, 30.0, 2.5),
    ("M12", 13.0, 37.0, 3.0),
    ("M14", 15.0, 44.0, 3.0),
    ("M16", 17.0, 50.0, 3.0),
    ("M18", 19.0, 56.0, 4.0),
    ("M20", 21.0, 60.0, 4.0),
    ("M22", 23.0, 66.0, 5.0),
    ("M24", 25.0, 72.0, 5.0),
    ("M27", 28.0, 85.0, 6.0),
    ("M30", 31.0, 92.0, 6.0),
    ("M36", 37.0, 110.0, 8.0),
];

/// GOST 3128-70 unhardened parallel pins: the diameters, and each size's `max_round_length`. The
/// standard also allows 1.6 for 1.5 and 32 for 30, in brackets.
const GOST_PIN: &[(f64, f64)] = &[
    (0.6, 0.08),
    (0.8, 0.1),
    (1.0, 0.12),
    (1.2, 0.16),
    (1.5, 0.2),
    (2.0, 0.25),
    (2.5, 0.3),
    (3.0, 0.4),
    (4.0, 0.5),
    (5.0, 0.63),
    (6.0, 0.8),
    (8.0, 1.0),
    (10.0, 1.2),
    (12.0, 1.6),
    (16.0, 2.0),
    (20.0, 2.5),
    (25.0, 3.0),
    (30.0, 4.0),
    (40.0, 5.0),
    (50.0, 6.3),
];

/// GOST 7798-70 bolt lengths (mm), without the ones the standard puts in brackets.
const GOST_BOLT_LENGTHS: [f64; 35] = [
    8.0, 10.0, 12.0, 14.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0, 65.0, 70.0, 75.0, 80.0, 90.0, 100.0, 110.0, 120.0, 130.0,
    140.0, 150.0, 160.0, 170.0, 180.0, 190.0, 200.0, 220.0, 240.0, 260.0, 280.0, 300.0,
];

/// GOST 11738-84 screw lengths (mm).
const GOST_SCREW_LENGTHS: [f64; 32] = [
    5.0, 6.0, 8.0, 10.0, 12.0, 14.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0, 65.0, 70.0, 75.0, 80.0, 90.0, 100.0, 110.0, 120.0,
    130.0, 140.0, 150.0, 160.0, 170.0, 180.0, 190.0, 200.0,
];

/// GOST 11074-93 set screw lengths (mm).
const GOST_SET_SCREW_LENGTHS: [f64; 23] =
    [2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0, 70.0, 80.0, 90.0, 100.0];

/// GOST 3128-70 pin lengths (mm), without the 36 the standard puts in brackets.
const GOST_PIN_LENGTHS: [f64; 43] = [
    2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 14.0, 16.0, 18.0, 20.0, 22.0, 24.0, 25.0, 26.0, 28.0, 30.0, 32.0, 35.0, 40.0, 45.0, 50.0, 55.0,
    60.0, 65.0, 70.0, 75.0, 80.0, 85.0, 90.0, 95.0, 100.0, 110.0, 120.0, 140.0, 160.0, 180.0, 200.0, 220.0, 250.0, 280.0,
];

/// DIN 7997 countersunk wood screw: (size, d, head diameter dk, head height k). Two makers'
/// tables (Lederer, DIV) agree on these six sizes; 2.5 and 8 are each in one table only and are
/// left out. k is larger than the 90° cone needs, (dk − d) / 2, so the head is the cone and a short
/// cylindrical rim at the top. The cross recess is not modelled.
const WOOD_SCREW: &[(&str, f64, f64, f64)] =
    &[("3", 3.0, 5.6, 1.65), ("3.5", 3.5, 6.5, 1.93), ("4", 4.0, 7.5, 2.2), ("4.5", 4.5, 8.3, 2.35), ("5", 5.0, 9.2, 2.5), ("6", 6.0, 11.0, 3.0)];

/// DIN 7997 lengths (mm), head included.
const WOOD_SCREW_LENGTHS: [f64; 15] = [10.0, 12.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0, 60.0, 70.0, 80.0, 90.0, 100.0];

/// DIN 1624 tee nut: (size, barrel diameter, flange diameter, flange thickness, overall heights).
/// One maker's table (Fuller), which a second (Endercivata) agrees with on the barrel and flange;
/// other makers' differ by a few tenths. The four prongs have no dimensions in any table read and
/// are not modelled: the part is the flange, the barrel and the threaded bore.
const TEE_NUT: &[(&str, f64, f64, f64, &[f64])] = &[
    ("M4", 5.6, 15.0, 0.95, &[6.95, 8.95]),
    ("M5", 6.5, 17.0, 1.15, &[9.15]),
    ("M6", 7.7, 19.0, 1.3, &[10.3, 13.3]),
    ("M8", 10.0, 22.0, 1.75, &[12.75, 16.75]),
    ("M10", 12.0, 25.5, 1.5, &[14.5]),
];

/// Parse an unthreaded catalogue size, including a diameter copied from a measurement.
/// Older drawings and part configurations used the letter Ø.
pub fn part_diameter_mm(size: &str) -> Option<f64> {
    size.trim().trim_start_matches(['d', 'D', '⌀', 'Ø']).trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// A size written as a plain number, as the table lists it.
fn numbered<'a, T>(table: &'a [T], size: &str, key: impl Fn(&T) -> f64) -> Option<&'a T> {
    let v = part_diameter_mm(size)?;
    table.iter().find(|r| (key(r) - v).abs() < 1e-9)
}

/// The first of a family's standard lengths at or above `at_least`, else its longest.
fn first_length(lengths: &[f64], at_least: f64) -> f64 {
    lengths.iter().copied().find(|l| *l >= at_least).or(lengths.last().copied()).unwrap_or(at_least)
}

/// Standard lengths for screws, bolts and pins (mm).
const LENGTHS: [f64; 23] =
    [3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0, 65.0, 70.0, 80.0, 90.0, 100.0, 120.0];

/// The lengths a screw or bolt with a head is listed in (mm): [`LENGTHS`], then on in the steps
/// ISO 4762 and ISO 4014 take to 300, with their 110 (#33242). One ladder for every head, as
/// [`LENGTHS`] was: a size's own standard may stop sooner. Default lengths still come from
/// [`LENGTHS`].
const SCREW_LENGTHS: [f64; 35] = [
    3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 16.0, 20.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0, 55.0, 60.0, 65.0, 70.0, 80.0, 90.0, 100.0, 110.0, 120.0,
    130.0, 140.0, 150.0, 160.0, 180.0, 200.0, 220.0, 240.0, 260.0, 280.0, 300.0,
];

/// Millimetres per inch.
const INCH: f64 = 25.4;

/// ASME B18.2.1 hex cap screw, in inches: (nominal size, width across flats F, head height H).
/// 9/16 is not tabled here: the inch parts keep the nine sizes they had, so the UNC and UNF series'
/// 9/16-12 UNC and 9/16-18 UNF are refused as parts. Each row's threads are those series' sizes of
/// its nominal size ([`unified_threads`]).
const INCH_HEX_CAP: [(&str, f64, f64); 9] = [
    ("1/4", 0.4375, 0.156),
    ("5/16", 0.5, 0.203),
    ("3/8", 0.5625, 0.234),
    ("7/16", 0.625, 0.281),
    ("1/2", 0.75, 0.312),
    ("5/8", 0.9375, 0.391),
    ("3/4", 1.125, 0.469),
    ("7/8", 1.3125, 0.547),
    ("1", 1.5, 0.609),
];

/// ASME B18.2.2 hex nut, in inches: (nominal size, width across flats F, thickness H).
const INCH_HEX_NUT: [(&str, f64, f64); 9] = [
    ("1/4", 0.4375, 0.219),
    ("5/16", 0.5, 0.266),
    ("3/8", 0.5625, 0.328),
    ("7/16", 0.6875, 0.375),
    ("1/2", 0.75, 0.438),
    ("5/8", 0.9375, 0.547),
    ("3/4", 1.125, 0.641),
    ("7/8", 1.3125, 0.75),
    ("1", 1.5, 0.859),
];

/// ANSI B18.22.1 Type A plain washers, in inches: (nominal size, inside diameter, outside
/// diameter, thickness). SAE is the standard's narrow (N) series, USS its wide (W) one.
const WASHER_SAE: [(&str, f64, f64, f64); 9] = [
    ("1/4", 0.281, 0.625, 0.065),
    ("5/16", 0.344, 0.688, 0.065),
    ("3/8", 0.406, 0.812, 0.065),
    ("7/16", 0.469, 0.922, 0.065),
    ("1/2", 0.531, 1.062, 0.095),
    ("5/8", 0.656, 1.312, 0.095),
    ("3/4", 0.812, 1.469, 0.134),
    ("7/8", 0.938, 1.75, 0.134),
    ("1", 1.062, 2.0, 0.134),
];
const WASHER_USS: [(&str, f64, f64, f64); 9] = [
    ("1/4", 0.312, 0.734, 0.065),
    ("5/16", 0.375, 0.875, 0.083),
    ("3/8", 0.438, 1.0, 0.083),
    ("7/16", 0.5, 1.25, 0.083),
    ("1/2", 0.562, 1.375, 0.109),
    ("5/8", 0.688, 1.75, 0.134),
    ("3/4", 0.812, 2.0, 0.148),
    ("7/8", 0.938, 2.25, 0.165),
    ("1", 1.062, 2.5, 0.165),
];

/// ASME B18.3 socket head cap screws, in inches: (nominal size, head diameter A, hex socket J, key
/// engagement T). A is the standard's maximum and T its minimum, as ISO 4762's are taken; the head
/// height H is the nominal diameter at every size. The standard runs from #0 (0.060) to 4 in: the
/// table stops at 1 in and leaves out 9/16, as the hex cap screws do.
const INCH_SHCS: &[(&str, f64, f64, f64)] = &[
    ("#0", 0.096, 0.050, 0.025),
    ("#1", 0.118, 1.0 / 16.0, 0.031),
    ("#2", 0.140, 5.0 / 64.0, 0.038),
    ("#3", 0.161, 5.0 / 64.0, 0.044),
    ("#4", 0.183, 3.0 / 32.0, 0.051),
    ("#5", 0.205, 3.0 / 32.0, 0.057),
    ("#6", 0.226, 7.0 / 64.0, 0.064),
    ("#8", 0.270, 9.0 / 64.0, 0.077),
    ("#10", 0.312, 5.0 / 32.0, 0.090),
    ("1/4", 0.375, 3.0 / 16.0, 0.120),
    ("5/16", 0.469, 1.0 / 4.0, 0.151),
    ("3/8", 0.562, 5.0 / 16.0, 0.182),
    ("7/16", 0.656, 3.0 / 8.0, 0.213),
    ("1/2", 0.750, 3.0 / 8.0, 0.245),
    ("5/8", 0.938, 1.0 / 2.0, 0.307),
    ("3/4", 1.125, 5.0 / 8.0, 0.370),
    ("7/8", 1.312, 3.0 / 4.0, 0.432),
    ("1", 1.500, 3.0 / 4.0, 0.495),
];

/// ASME B18.3 button head cap screws, in inches: (nominal size, head diameter A, head height H, hex
/// socket J, key engagement T); A and H are the standard's maxima, T its minimum. The standard has
/// no 7/16 and nothing over 5/8. The head is drawn as ISO 7380-1's is ([`BUTTON_FLANK`]).
const INCH_BHCS: &[(&str, f64, f64, f64, f64)] = &[
    ("#0", 0.114, 0.032, 0.035, 0.020),
    ("#1", 0.139, 0.039, 0.050, 0.028),
    ("#2", 0.164, 0.046, 0.050, 0.028),
    ("#3", 0.188, 0.052, 1.0 / 16.0, 0.035),
    ("#4", 0.213, 0.059, 1.0 / 16.0, 0.035),
    ("#5", 0.238, 0.066, 5.0 / 64.0, 0.044),
    ("#6", 0.262, 0.073, 5.0 / 64.0, 0.044),
    ("#8", 0.312, 0.087, 3.0 / 32.0, 0.052),
    ("#10", 0.361, 0.101, 1.0 / 8.0, 0.070),
    ("1/4", 0.437, 0.132, 5.0 / 32.0, 0.087),
    ("5/16", 0.547, 0.166, 3.0 / 16.0, 0.105),
    ("3/8", 0.656, 0.199, 7.0 / 32.0, 0.122),
    ("1/2", 0.875, 0.265, 5.0 / 16.0, 0.175),
    ("5/8", 1.000, 0.331, 3.0 / 8.0, 0.210),
];

/// ASME B18.3 flat countersunk head cap screws, in inches: (nominal size, head diameter A, hex socket
/// J, key engagement T). A is the standard's theoretical sharp maximum, where the 82° cone meets the
/// top plane, as ISO 10642's dk is. The standard gives the head height H for reference only: it
/// follows from A and the cone ([`inch_countersunk_height`]).
const INCH_CSK: &[(&str, f64, f64, f64)] = &[
    ("#0", 0.138, 0.035, 0.025),
    ("#1", 0.168, 0.050, 0.031),
    ("#2", 0.197, 0.050, 0.038),
    ("#3", 0.226, 1.0 / 16.0, 0.044),
    ("#4", 0.255, 1.0 / 16.0, 0.055),
    ("#5", 0.281, 5.0 / 64.0, 0.061),
    ("#6", 0.307, 5.0 / 64.0, 0.066),
    ("#8", 0.359, 3.0 / 32.0, 0.076),
    ("#10", 0.411, 1.0 / 8.0, 0.087),
    ("1/4", 0.531, 5.0 / 32.0, 0.111),
    ("5/16", 0.656, 3.0 / 16.0, 0.135),
    ("3/8", 0.781, 7.0 / 32.0, 0.159),
    ("7/16", 0.844, 1.0 / 4.0, 0.159),
    ("1/2", 0.938, 5.0 / 16.0, 0.172),
    ("5/8", 1.188, 3.0 / 8.0, 0.220),
    ("3/4", 1.438, 1.0 / 2.0, 0.220),
    ("7/8", 1.688, 9.0 / 16.0, 0.248),
    ("1", 1.938, 5.0 / 8.0, 0.297),
];

/// The height (mm) of an ASME B18.3 countersunk head: its 82° cone's, from the shank's diameter `d`
/// to the head's `dk`.
fn inch_countersunk_height(dk: f64, d: f64) -> f64 {
    (dk - d) / 2.0 / 41.0_f64.to_radians().det_tan()
}

/// ASME B18.3 hexagon socket set screws with a cup point, in inches: (nominal size, hex socket J, key
/// engagement T, cup diameter C). T is the standard's minimum, C its maximum.
const INCH_SET_SCREW: &[(&str, f64, f64, f64)] = &[
    ("#0", 0.028, 0.050, 0.033),
    ("#1", 0.035, 0.060, 0.040),
    ("#2", 0.035, 0.060, 0.047),
    ("#3", 0.050, 0.070, 0.054),
    ("#4", 0.050, 0.070, 0.061),
    ("#5", 1.0 / 16.0, 0.080, 0.067),
    ("#6", 1.0 / 16.0, 0.080, 0.074),
    ("#8", 5.0 / 64.0, 0.090, 0.087),
    ("#10", 3.0 / 32.0, 0.100, 0.102),
    ("1/4", 1.0 / 8.0, 0.125, 0.132),
    ("5/16", 5.0 / 32.0, 0.156, 0.172),
    ("3/8", 3.0 / 16.0, 0.188, 0.212),
    ("7/16", 7.0 / 32.0, 0.219, 0.252),
    ("1/2", 1.0 / 4.0, 0.250, 0.291),
    ("5/8", 5.0 / 16.0, 0.312, 0.371),
    ("3/4", 3.0 / 8.0, 0.375, 0.450),
    ("7/8", 1.0 / 2.0, 0.500, 0.530),
    ("1", 9.0 / 16.0, 0.562, 0.609),
];

/// The most of an inch set screw's length its socket takes. The standard's T holds from a length on
/// (1/8 for #0, 1/4 for 1/4, 1 for 1 in), which this leaves as tabled at every size; the share is
/// ours, for the shorter screws that are sold too, whose socket is shallower.
const INCH_SET_SCREW_SOCKET: f64 = 0.6;

/// ASME B18.2.2 hex machine screw nuts (ASME B18.6.3 before), in inches: (nominal size, width across
/// flats F, thickness H, the standard's maximum). The number sizes only: from 1/4 on the hex nuts
/// ([`INCH_HEX_NUT`]) take over.
const INCH_MACHINE_NUT: &[(&str, f64, f64)] = &[
    ("#0", 5.0 / 32.0, 0.050),
    ("#1", 5.0 / 32.0, 0.050),
    ("#2", 3.0 / 16.0, 0.066),
    ("#3", 3.0 / 16.0, 0.066),
    ("#4", 1.0 / 4.0, 0.098),
    ("#5", 5.0 / 16.0, 0.114),
    ("#6", 5.0 / 16.0, 0.114),
    ("#8", 11.0 / 32.0, 0.130),
    ("#10", 3.0 / 8.0, 0.130),
];

/// ASME B18.21.1 regular helical spring lock washers, in inches: (nominal size, inside diameter,
/// outside diameter, section width, section thickness): the standard's minimum inside and maximum
/// outside diameter, minimum width and minimum mean thickness. The free height is twice the
/// thickness, as [`SPRING_WASHER`]'s is at every size.
const INCH_LOCK_WASHER: &[(&str, f64, f64, f64, f64)] = &[
    ("#2", 0.088, 0.172, 0.035, 0.020),
    ("#3", 0.101, 0.195, 0.040, 0.025),
    ("#4", 0.114, 0.209, 0.040, 0.025),
    ("#5", 0.127, 0.236, 0.047, 0.031),
    ("#6", 0.141, 0.250, 0.047, 0.031),
    ("#8", 0.167, 0.293, 0.055, 0.040),
    ("#10", 0.193, 0.334, 0.062, 0.047),
    ("1/4", 0.252, 0.487, 0.109, 0.062),
    ("5/16", 0.314, 0.583, 0.125, 0.078),
    ("3/8", 0.377, 0.680, 0.141, 0.094),
    ("7/16", 0.440, 0.776, 0.156, 0.109),
    ("1/2", 0.502, 0.869, 0.171, 0.125),
    ("5/8", 0.628, 1.073, 0.203, 0.156),
    ("3/4", 0.753, 1.265, 0.234, 0.188),
    ("7/8", 0.878, 1.459, 0.266, 0.219),
    ("1", 1.003, 1.656, 0.297, 0.250),
];

/// Standard lengths for inch hex cap screws (inches).
const INCH_LENGTHS: [f64; 23] =
    [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.25, 2.5, 2.75, 3.0, 3.5, 4.0, 4.5, 5.0, 5.5, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0];

/// Standard lengths for the ASME B18.3 screws with a head (inches), in the standard's steps: 1/16 to
/// 1/4, 1/8 to 1, 1/4 to 3-1/2, 1/2 to 7 and 1 to 10. One ladder for the three heads, as
/// [`SCREW_LENGTHS`] is.
const INCH_SOCKET_LENGTHS: [f64; 29] = [
    0.125, 0.1875, 0.25, 0.375, 0.5, 0.625, 0.75, 0.875, 1.0, 1.25, 1.5, 1.75, 2.0, 2.25, 2.5, 2.75, 3.0, 3.25, 3.5, 4.0, 4.5, 5.0, 5.5, 6.0, 6.5,
    7.0, 8.0, 9.0, 10.0,
];

/// Standard lengths for the ASME B18.3 set screws (inches), in the standard's steps: 1/16 to 1/4, 1/8
/// to 1, 1/4 to 2 and 1/2 to 6.
const INCH_SET_SCREW_LENGTHS: [f64; 21] =
    [0.125, 0.1875, 0.25, 0.375, 0.5, 0.625, 0.75, 0.875, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 3.5, 4.0, 4.5, 5.0, 5.5, 6.0];

/// A family's standard lengths in inches, none for one without lengths.
fn inch_ladder(family: &str) -> &'static [f64] {
    match family {
        "hex_cap_screw_inch" => &INCH_LENGTHS,
        "socket_head_cap_screw_inch" | "button_head_cap_screw_inch" | "countersunk_socket_screw_inch" => &INCH_SOCKET_LENGTHS,
        "set_screw_cup_inch" => &INCH_SET_SCREW_LENGTHS,
        _ => &[],
    }
}

fn inch_lengths(family: &str) -> Vec<f64> {
    inch_ladder(family).iter().map(|l| l * INCH).collect()
}

/// The first of a family's standard lengths at or above `least`. Both sides are inches turned into
/// mm, so the comparison allows for rounding: a 1/2 screw's 2.5 d is exactly 1-1/4.
fn default_inch_length(family: &str, least: f64) -> f64 {
    first_length(&inch_lengths(family), least - 1e-9)
}

/// The inch families sized by a UNC or UNF thread (`1/4-20 UNC`).
fn unified_family(family: &str) -> bool {
    matches!(
        family,
        "hex_cap_screw_inch"
            | "socket_head_cap_screw_inch"
            | "button_head_cap_screw_inch"
            | "countersunk_socket_screw_inch"
            | "set_screw_cup_inch"
            | "hex_nut_inch"
            | "machine_screw_nut_inch"
    )
}

fn is_inch(family: &str) -> bool {
    unified_family(family) || matches!(family, "washer_sae" | "washer_uss" | "lock_washer_inch")
}

/// A thread's major diameter and pitch (mm), as the document crate reads its designation through
/// the thread service.
fn thread_numbers(designation: &str) -> Option<(f64, f64)> {
    let t = thread_forms::read_thread(designation).ok()?;
    (t.major_diameter.is_finite() && t.pitch.is_finite() && t.major_diameter > 0.0 && t.pitch > 0.0).then_some((t.major_diameter, t.pitch))
}

/// A unified inch thread of the UNC or UNF series as the thread service lists their sizes
/// (`1/2-13 UNC`, in any spelling the service reads): its nominal size as its standard writes it
/// (`1/2`), and its major diameter and pitch (mm), the service's. The inch parts' tables are for
/// those two series: a size of another (UNEF, UN, UNS), one the series do not list, one written
/// with a class or a hand (a part's size names the size alone) or a callout whose symbol names
/// another series than its size's (`1/2-20 UNC`, which the service refuses) is refused, and a size
/// their tables have no row for is refused there.
fn unified(size: &str) -> Option<(String, f64, f64)> {
    let t = kernel_threads::find(size.trim()).ok()?;
    if !matches!(t.item, ThreadItem::Unc | ThreadItem::Unf)
        || t.class.is_some()
        || t.left_hand
        || !kernel_threads::designations(t.item).contains(&t.designation)
    {
        return None;
    }
    let (d, p) = (t.dimensions_mm.major, t.dimensions_mm.pitch);
    (d.is_finite() && p.is_finite() && d > 0.0 && p > 0.0).then_some((t.nominal, d, p))
}

/// A UNC or UNF thread of the thread service's lists ([`unified_threads`]): its designation, its
/// nominal size as its standard writes it (`1/2`, the service's), and its major diameter and
/// pitch (mm).
type UnifiedThread = (String, String, f64, f64);

/// The UNC and UNF threads the thread service lists, UNC before UNF, worked out once for a whole
/// table.
fn unified_threads() -> Vec<UnifiedThread> {
    [ThreadItem::Unc, ThreadItem::Unf]
        .into_iter()
        .flat_map(kernel_threads::designations)
        .filter_map(|designation| {
            let t = kernel_threads::find(&designation).ok()?;
            let (d, p) = (t.dimensions_mm.major, t.dimensions_mm.pitch);
            (d.is_finite() && p.is_finite() && d > 0.0 && p > 0.0).then_some((designation, t.nominal, d, p))
        })
        .collect()
}

/// The threads among `threads` ([`unified_threads`]) of a nominal inch size, by the nominal the
/// thread service gives each, in their order: a table's row takes the threads of its own size,
/// whatever other sizes the series list.
fn unified_sizes<'a>(threads: &'a [UnifiedThread], nominal: &'a str) -> impl Iterator<Item = &'a UnifiedThread> {
    threads.iter().filter(move |t| t.1 == nominal)
}

/// A length (mm) in fractional inches to the nearest 1/64 (`1-1/2`), or none off that grid.
fn inch_fraction(mm: f64) -> Option<String> {
    let n = mm / INCH * 64.0;
    let r = n.round();
    if !r.is_finite() || r <= 0.0 || r > 1e6 || (n - r).abs() > 1e-6 {
        return None;
    }
    let r = r as u64;
    let (whole, mut num, mut den) = (r / 64, r % 64, 64);
    while num > 0 && num % 2 == 0 {
        num /= 2;
        den /= 2;
    }
    Some(match (whole, num) {
        (w, 0) => w.to_string(),
        (0, n) => format!("{n}/{den}"),
        (w, n) => format!("{w}-{n}/{den}"),
    })
}

/// How a part's length (mm) is shown where its family has a unit of its own: `1-1/2 in` for an
/// inch family, none for a metric one (shown in the design's units).
pub fn part_length_label(family: &str, mm: f64) -> Option<String> {
    is_inch(family).then(|| inch_fraction(mm)).flatten().map(|f| format!("{f} in"))
}

/// A part's size with its length, as names and part numbers write it: `M6x20`, `1/2-13 UNC x 2`.
fn size_with_length(family: &str, size: &str, len: f64) -> String {
    match is_inch(family).then(|| inch_fraction(len)).flatten() {
        Some(l) => format!("{size} x {l}"),
        None => format!("{size}x{len}"),
    }
}

/// A metric size as the head tables write it, the nominal the thread service gives an ISO metric
/// thread (`M6`, `M1.6`), from any form `clearance` takes: `6`, `m6`, `M6.0`, `M6x1`. A size the
/// service reads as no ISO metric thread is returned as written (trimmed, a bare number with its
/// letter M), so the error can name it.
fn metric_size_key(size: &str) -> String {
    let size = size.trim();
    // `clearance` takes a size with or without its letter: `6` is M6 (`clearance_diameter`).
    let named = if size.starts_with(|c: char| c.is_ascii_digit()) { format!("M{size}") } else { size.to_string() };
    match kernel_threads::find(&named) {
        Ok(t) if matches!(t.item, ThreadItem::IsoMetricCoarse | ThreadItem::IsoMetricFine) => t.nominal,
        _ => named,
    }
}

/// An ISO metric coarse thread by its designation (`M8`, in any case), as the document crate lists
/// the series' sizes: its major diameter and pitch (mm), the thread service's. None for a size the
/// series does not have (a fine pitch, `M6x1`, is another series' size). Every metric family's
/// thread is read here: the ISO and the GOST tables hold no thread numbers of their own.
fn metric(size: &str) -> Option<(f64, f64)> {
    thread_numbers(&metric_listed(size)?)
}

/// An ISO metric coarse size as the series lists it (`M6` for `m6` or ` M6 `).
fn metric_listed(size: &str) -> Option<String> {
    let size = size.trim();
    thread_forms::series_sizes(ThreadItem::IsoMetricCoarse).into_iter().find(|s| s.eq_ignore_ascii_case(size))
}

/// The fine pitches (mm) of the hexagon bolts and screws of ISO 8765 and ISO 8676 and the nuts of ISO 8673, by
/// nominal size, the coarsest first. Of ISO 261's fine pitches the standards take only these, preferred and not.
/// The coarse tables' other sizes have none; their heads, nut heights and across-flats are the same.
const FINE_PITCHES: &[(&str, &[f64])] = &[
    ("M8", &[1.0]),
    ("M10", &[1.25, 1.0]),
    ("M12", &[1.5, 1.25]),
    ("M14", &[1.5]),
    ("M16", &[1.5]),
    ("M20", &[2.0, 1.5]),
    ("M24", &[2.0]),
    ("M30", &[2.0]),
];

/// The fine pitches (mm) a family's standard has at a nominal size (`M10`), the coarsest first: none for a family
/// or a size without one. ISO 12474's cap screws have [`FINE_PITCHES`] but for M20x2.
fn fine_pitches(family: &str, nominal: &str) -> &'static [f64] {
    match family {
        "socket_head_cap_screw" if nominal == "M20" => &[1.5],
        "hex_bolt" | "hex_nut" | "socket_head_cap_screw" => FINE_PITCHES.iter().find(|r| r.0 == nominal).map_or(&[], |r| r.1),
        _ => &[],
    }
}

/// The metric thread of a part whose size may name a fine pitch.
struct PartThread {
    /// The size as the thread service writes it: `M10`, or `M10x1` for a fine pitch.
    size: String,
    /// The row of the family's table: `M10` for both.
    nominal: String,
    d: f64,
    pitch: f64,
    fine: bool,
}

/// The thread a size of `family` names: an ISO metric coarse size ([`metric`]), or, where the family's standard has
/// it, one with a fine pitch (`M10x1`). None for any other text, a class, a hand or a lead of several starts included.
fn part_thread(family: &str, size: &str) -> Option<PartThread> {
    if let Some(listed) = metric_listed(size) {
        let (d, pitch) = thread_numbers(&listed)?;
        return Some(PartThread { size: listed.clone(), nominal: listed, d, pitch, fine: false });
    }
    let t = kernel_threads::find(size.trim()).ok()?;
    if t.item != ThreadItem::IsoMetricFine || t.class.is_some() || t.left_hand || t.starts != 1 {
        return None;
    }
    let (d, pitch) = thread_numbers(&t.designation)?;
    let listed = fine_pitches(family, &t.nominal).iter().any(|p| (p - pitch).abs() <= 1e-9);
    listed.then_some(PartThread { size: t.designation, nominal: t.nominal, d, pitch, fine: true })
}

/// These families have historically saved the spelling of a pin or shoulder diameter.
fn keeps_diameter_spelling(family: &str) -> bool {
    matches!(family, "dowel_pin" | "dowel_pin_gost" | "shoulder_screw")
}

/// A part's size as its standard writes it, whatever the spelling it was asked for in: `M6` for
/// `m6`, `1/4-20 UNC` for `1/4-20 unc`, and no stray spaces. A part's name, part number and
/// bill-of-materials row come from it, so two spellings of one size are one part, not two.
fn canonical_size(family: &str, size: &str) -> String {
    let listed = match family {
        _ if unified_family(family) => unified(size).and_then(|_| kernel_threads::find(size.trim()).ok()).map(|t| t.designation),
        // A size written as a plain number is the row it matches: `4.0` and `d4` are `4`.
        "wood_screw" => numbered(WOOD_SCREW, size, |r| r.1).map(|r| r.0.to_string()),
        "parallel_pin_unhardened" => part_diameter_mm(size).and_then(|d| ISO_PIN.iter().find(|r| r.0 == d).map(|r| format!("{}", r.0))),
        // Save a copied ⌀6 as the catalogue's 6 so earlier versions can edit it.
        _ if keeps_diameter_spelling(family) && size.contains('⌀') => part_diameter_mm(size).map(|d| d.to_string()),
        "bearing" => BEARINGS.iter().find(|r| r.0.eq_ignore_ascii_case(size.trim())).map(|r| r.0.to_string()),
        _ => match weld_on::kind(family) {
            Some(k) => weld_on::listed(k.rows, size).map(|r| r.size.to_string()),
            None => part_thread(family, size).map(|t| t.size),
        },
    };
    listed.unwrap_or_else(|| size.trim().to_string())
}

/// The standard a `head` names, as the Hole window lists it: `ISO 4762`, `ISO 7380-1`,
/// `ISO 10642` or `DIN 7997`, by that name or the family name `parts.insert` takes, in any case. None for any
/// other text.
pub(crate) fn head_standard(head: &str) -> Option<&'static str> {
    let h = head.trim();
    let heads = [
        ("ISO 4762", "socket_head_cap_screw"),
        ("ISO 7380-1", "button_head_cap_screw"),
        ("ISO 10642", "countersunk_socket_screw"),
        ("DIN 7997", "wood_screw"),
    ];
    heads.into_iter().find(|(standard, family)| h.eq_ignore_ascii_case(standard) || h.eq_ignore_ascii_case(family)).map(|(standard, _)| standard)
}

/// The head a counterbore seats, for `solid.hole`'s `head`: (head diameter dk, head height k)
/// of a metric cap screw, by its standard (`ISO 4762`, `ISO 7380-1`) or the family name
/// `parts.insert` takes. The size is written as `clearance` takes it (`M4`, or `M4x0.7` with the
/// pitch). The error names what is missing: the standard, or the size in it.
pub(crate) fn cap_screw_head(standard: &str, size: &str) -> std::result::Result<(f64, f64), String> {
    let (name, table): (&str, &[(&str, f64, f64, f64, f64)]) = match standard.trim() {
        s if s.eq_ignore_ascii_case("ISO 4762") || s.eq_ignore_ascii_case("socket_head_cap_screw") => ("ISO 4762", &SHCS),
        s if s.eq_ignore_ascii_case("ISO 7380-1") || s.eq_ignore_ascii_case("button_head_cap_screw") => ("ISO 7380-1", &BHCS),
        other => {
            return Err(format!(
                "no head standard `{}`: ISO 4762 (socket head), ISO 7380-1 (button head), ISO 10642 (countersunk head) or DIN 7997 (countersunk wood screw)",
                super::features::brief(other)
            ));
        }
    };
    let size = metric_size_key(size);
    let (first, last) = (table.first().map_or("", |r| r.0), table.last().map_or("", |r| r.0));
    table
        .iter()
        .find(|r| r.0.eq_ignore_ascii_case(&size))
        .map(|r| (r.1, r.2))
        .ok_or_else(|| format!("no {name} head for `{}`: {first} to {last}", super::features::brief(&size)))
}

/// The head a countersink seats, for `solid.hole`'s `head`: the theoretical head diameter dk of
/// a metric countersunk screw (ISO 10642 socket countersunk head, or the family name `parts.insert`
/// takes) or of a countersunk wood screw (DIN 7997, `wood_screw`), the 90° cone's width at the top
/// plane. The size is written as `clearance` takes it (`M4`; `DIN 7997 4` for a wood screw).
/// `None` for a standard that is not a countersunk head; the error names a size the table lacks.
pub(crate) fn countersunk_head(standard: &str, size: &str) -> Option<std::result::Result<f64, String>> {
    let s = standard.trim();
    if head_standard(s) == Some("DIN 7997") {
        let screw = solidcraft_doc::hole_clearance::wood_screw_diameter(size);
        return Some(screw.and_then(|d| WOOD_SCREW.iter().find(|r| (r.1 - d).abs() < 1e-9)).map(|r| r.2).ok_or_else(|| {
            format!("a DIN 7997 head needs a wood screw's `clearance`, such as \"DIN 7997 4\", not `{}`", super::features::brief(size))
        }));
    }
    if !(s.eq_ignore_ascii_case("ISO 10642") || s.eq_ignore_ascii_case("countersunk_socket_screw")) {
        return None;
    }
    let size = metric_size_key(size);
    let (first, last) = (CSK.first().map_or("", |r| r.0), CSK.last().map_or("", |r| r.0));
    Some(
        CSK.iter()
            .find(|r| r.0.eq_ignore_ascii_case(&size))
            .map(|r| r.1)
            .ok_or_else(|| format!("no ISO 10642 head for `{}`: {first} to {last}", super::features::brief(&size))),
    )
}

/// A size its family's standard does not have, sold under the standard's name all the same: the
/// M2 and M2.5 button heads. `parts.library` marks its row, and its part number names no standard.
fn off_standard(family: &str, size: &str) -> bool {
    family == "button_head_cap_screw" && ["M2", "M2.5"].iter().any(|s| s.eq_ignore_ascii_case(size.trim()))
}

/// The size Insert Part opens a family on, when it is not the family's first: the button head,
/// countersunk and set screws opened on M3 before M2 and M2.5 were added, and still do. The inch
/// families whose tables start at the number sizes open on 1/4, as the inch hex cap screw does, and
/// the machine screw nut, which stops short of it, on #10. `parts.library` marks its row
/// `default_size`.
fn default_size(family: &str) -> Option<&'static str> {
    match family {
        "button_head_cap_screw" | "countersunk_socket_screw" | "set_screw" => Some("M3"),
        "socket_head_cap_screw_inch" | "button_head_cap_screw_inch" | "countersunk_socket_screw_inch" | "set_screw_cup_inch" => Some("1/4-20 UNC"),
        "machine_screw_nut_inch" => Some("#10-24 UNC"),
        "lock_washer_inch" => Some("1/4"),
        _ => None,
    }
}

fn default_length(d: f64) -> f64 {
    LENGTHS.iter().copied().find(|l| *l >= 2.5 * d).unwrap_or(100.0)
}

/// How far a screw's thread dies out at its tip: the 45° chamfer the standards draw there, 0.6134
/// of the pitch, to the hundredth of a millimetre the tables print.
fn thread_chamfer(pitch: f64) -> f64 {
    (0.6134 * pitch * 100.0).round() / 100.0
}

/// How far a hex nut's face chamfer reaches in from the corner: 12 % of the width across flats, so
/// every size keeps the reach an M6 nut has (1.2 mm across a 10 mm nut).
fn nut_face_chamfer(af: f64) -> f64 {
    0.12 * af
}

/// A set screw's default length: the shortest standard one at least its diameter, and never under 4
/// (the length an M3 set screw had before the list began at 3).
fn set_screw_length(d: f64) -> f64 {
    LENGTHS.iter().copied().find(|l| *l >= d.max(4.0)).unwrap_or(d)
}

/// The round a socket head cap screw's top edge takes: a tenth of its diameter, as ISO 4762 draws it.
fn head_round(d: f64) -> f64 {
    0.1 * d
}

/// One part's shape, in its own frame.
#[derive(Clone, Debug, PartialEq)]
enum Shape {
    /// A head (round, domed or hex), a shank down −z, an optional recess for the driver in the head's top.
    /// `pitch` is that of a metric cosmetic thread; inch parts are built without a thread, as they
    /// always have been (#9571).
    /// `tip` is the chamfer where the thread dies out at the tip, 0 for a screw without one.
    Screw { d: f64, pitch: Option<f64>, len: f64, head: Head, socket: Option<Drive>, tip: f64 },
    /// A hex prism with a through hole (nut), z 0…m. `chamfer` is how far the chamfer on each face
    /// reaches in from the corner, 0 for square faces.
    Nut { d: f64, pitch: Option<f64>, s: f64, m: f64, chamfer: f64 },
    /// A ring (a washer), z 0…h.
    Ring { d_in: f64, d_out: f64, h: f64 },
    /// A spring washer: one coil of a rectangular section rising `free_height` over just under a turn.
    SpringWasher { inner: f64, outer: f64, width: f64, thickness: f64, free_height: f64 },
    /// A shoulder screw: the ground shoulder under the head, a short thread at the tip, and the head
    /// with the round on its top edge. z = 0 is the head's bearing face, the head up to z = head_height.
    Shoulder {
        shoulder: f64,
        len: f64,
        thread: f64,
        thread_length: f64,
        head_diameter: f64,
        head_height: f64,
        socket: f64,
        socket_depth: f64,
        thread_chamfer: f64,
        thread_relief_dia: f64,
        thread_relief_width: f64,
        head_relief_dia: f64,
        head_relief_width: f64,
        head_chamfer: f64,
    },
    /// A ball bearing's envelope, z 0…width: the land and its chamfer on both faces, and the recess
    /// between the land and the shoulder.
    Bearing { bore: f64, outer: f64, width: f64, od_chamfer: f64, id_chamfer: f64, boundary: f64 },
    /// A cylinder down −z with a socket in its top (set screw), or plain (pin). `foot` is what its
    /// tip looks like: flat, rounded (a pin), or a cone or a dog point (a set screw's).
    Rod { d: f64, pitch: Option<f64>, len: f64, socket: Option<(f64, f64)>, foot: Foot },
    /// A hexagon nut on a round flange (ISO 4161), z 0…m: the flange is `c` thick at its edge, `flange` across, and
    /// rises to the hexagon at [`FLANGE_SLOPE`]. Only the hexagon's free end is chamfered.
    FlangeNut { d: f64, pitch: f64, s: f64, m: f64, flange: f64, c: f64 },
    /// A tee nut: a flange of diameter `flange` and thickness `c` on z 0…c, a barrel down −z to
    /// an overall height `h`, and a bore of the thread's diameter through both.
    TeeNut { d: f64, pitch: f64, barrel: f64, flange: f64, c: f64, h: f64 },
    /// A weld-on part (stud, nut, tab, pin), z = 0 on the plate and +z away from it.
    WeldOn(Box<Made>),
}

/// What a rod's tip looks like.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Foot {
    /// Flat, with `chamfer` where the thread dies out (0 for a plain end).
    Flat { chamfer: f64 },
    /// Rounded: the rim sits `crown` back from the tip, as a dowel pin's ends.
    Crowned { crown: f64 },
    /// A cone from the shank down to a flat across `flat`, hollowed out from its rim to a point
    /// `cup` deep on the axis (a cup point), 0 for none.
    Cone { flat: f64, cup: f64, chamfer: f64 },
    /// A short cylinder of `diameter` and `length` under the shank.
    Dog { diameter: f64, length: f64, chamfer: f64 },
}

/// The recess in the top of a screw's head, with straight walls down to its depth.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Drive {
    /// A hexagon socket, `s` across its flats and `t` deep.
    Hex { s: f64, t: f64 },
    /// A cross recess, `m` across its arms and `depth` deep.
    Cross { m: f64, depth: f64 },
    /// A hexalobular (Torx) socket: `a` across its lobes, `b` between them, the lobes' radius `re`,
    /// `t` deep.
    Hexalobular { a: f64, b: f64, re: f64, t: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Head {
    /// A headed screw's round head, its cylindrical wall and flat top. The top edge is rounded by
    /// `chamfer`, sharp when that is 0.
    Round {
        dk: f64,
        k: f64,
        chamfer: f64,
    },
    /// A button head: a short cylindrical flank, a crown domed over it, and a flat top of
    /// radius `flat` around the socket, at z = k.
    Dome {
        dk: f64,
        k: f64,
        flat: f64,
    },
    /// A pan head: a cylindrical flank up to where a crown of radius `rf`, centred on the axis,
    /// meets it, and that crown up to z = k on the axis.
    Pan {
        dk: f64,
        k: f64,
        rf: f64,
    },
    /// A countersunk head: a cone from the shank, k deep, opening to dk at the top plane z = 0: 90°,
    /// or 82° for ASME B18.3. The screw's length is measured from that plane, head included. A wood screw's
    /// (DIN 7997) cone stops `rim` below the top plane, and a cylinder of dk rises from there to it;
    /// `rim` is 0 for ISO 10642.
    Countersunk {
        dk: f64,
        k: f64,
        rim: f64,
    },
    Hex {
        s: f64,
        k: f64,
    },
}

/// The hexalobular socket number `no` of ISO 10664, `t` deep.
fn hexalobular(no: u32, t: f64) -> Option<Drive> {
    HEXALOBULAR.iter().find(|r| r.0 == no).map(|&(_, a, b, re)| Drive::Hexalobular { a, b, re, t })
}

/// The shape of one part of a family, from its standard's table: the size and, for screws, bolts,
/// set screws and pins, a length in mm (a standard one near 2.5 d when none is given). The error
/// says which family, size or length does not exist.
fn shape(family: &str, size: &str, length: Option<f64>) -> std::result::Result<Shape, String> {
    let need = |what: &str| format!("no {what} size `{size}` (parts.library lists them)");
    let len = |d: f64| length.unwrap_or_else(|| default_length(d));
    Ok(match family {
        "socket_head_cap_screw" => {
            let PartThread { nominal, d, pitch, .. } = part_thread(family, size).ok_or_else(|| need("metric"))?;
            let (_, dk, k, s, t) = SHCS.iter().find(|r| r.0 == nominal).copied().ok_or_else(|| need("ISO 4762"))?;
            Shape::Screw {
                d,
                pitch: Some(pitch),
                len: len(d),
                head: Head::Round { dk, k, chamfer: head_round(d) },
                socket: Some(Drive::Hex { s, t }),
                tip: thread_chamfer(pitch),
            }
        }
        "button_head_cap_screw" => {
            let (d, pitch) = metric(size).ok_or_else(|| need("metric"))?;
            let (_, dk, k, s, t) = BHCS.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied().ok_or_else(|| need("ISO 7380-1"))?;
            Shape::Screw {
                d,
                pitch: Some(pitch),
                len: len(d),
                head: Head::Dome { dk, k, flat: BUTTON_FLAT * s },
                socket: Some(Drive::Hex { s, t }),
                tip: thread_chamfer(pitch),
            }
        }
        "countersunk_socket_screw" => {
            let (d, pitch) = metric(size).ok_or_else(|| need("metric"))?;
            let (_, dk, k, s, t) = CSK.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied().ok_or_else(|| need("ISO 10642"))?;
            let len = len(d);
            if len <= k {
                return Err(format!("a {size} countersunk screw's length counts its head, so it must be over {k} mm (it is {len} mm)"));
            }
            Shape::Screw {
                d,
                pitch: Some(pitch),
                len,
                head: Head::Countersunk { dk, k, rim: 0.0 },
                socket: Some(Drive::Hex { s, t }),
                tip: thread_chamfer(pitch),
            }
        }
        "wood_screw" => {
            let &(_, d, dk, k) = numbered(WOOD_SCREW, size, |r| r.1).ok_or_else(|| need("DIN 7997"))?;
            let len = length.unwrap_or_else(|| first_length(&WOOD_SCREW_LENGTHS, 2.5 * d));
            if len <= k {
                return Err(format!("a {size} wood screw's length counts its head, so it must be over {k} mm (it is {len} mm)"));
            }
            Shape::Screw { d, pitch: None, len, head: Head::Countersunk { dk, k, rim: k - (dk - d) / 2.0 }, socket: None, tip: 0.0 }
        }
        "tee_nut" => {
            let &(_, barrel, flange, c, heights) = TEE_NUT.iter().find(|r| r.0.eq_ignore_ascii_case(size.trim())).ok_or_else(|| need("DIN 1624"))?;
            let (d, pitch) = metric(size).ok_or_else(|| need("metric"))?;
            let h = match length {
                None => heights[0],
                Some(l) => heights.iter().copied().find(|h| (h - l).abs() < 1e-6).ok_or_else(|| {
                    let listed: Vec<String> = heights.iter().map(|h| format!("{h}")).collect();
                    format!("a {size} tee nut is {} mm high overall, not {l} mm", listed.join(" or "))
                })?,
            };
            Shape::TeeNut { d, pitch, barrel, flange, c, h }
        }
        "pan_head_screw" => {
            let (d, pitch) = metric(size).ok_or_else(|| need("metric"))?;
            let (_, dk, k, rf, m, depth) = PAN.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied().ok_or_else(|| need("ISO 7045"))?;
            Shape::Screw {
                d,
                pitch: Some(pitch),
                len: len(d),
                head: Head::Pan { dk, k, rf },
                socket: Some(Drive::Cross { m, depth }),
                tip: thread_chamfer(pitch),
            }
        }
        "socket_head_cap_screw_hexalobular" => {
            let (d, pitch) = metric(size).ok_or_else(|| need("metric"))?;
            let (_, dk, k, no, t) = TORX_CAP.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied().ok_or_else(|| need("ISO 14579"))?;
            Shape::Screw {
                d,
                pitch: Some(pitch),
                len: len(d),
                head: Head::Round { dk, k, chamfer: head_round(d) },
                socket: hexalobular(no, t),
                tip: thread_chamfer(pitch),
            }
        }
        "pan_head_screw_hexalobular" => {
            let (d, pitch) = metric(size).ok_or_else(|| need("metric"))?;
            let (_, dk, k, rf, no, t) = TORX_PAN.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied().ok_or_else(|| need("ISO 14583"))?;
            Shape::Screw { d, pitch: Some(pitch), len: len(d), head: Head::Pan { dk, k, rf }, socket: hexalobular(no, t), tip: thread_chamfer(pitch) }
        }
        "countersunk_screw_hexalobular" => {
            let (d, pitch) = metric(size).ok_or_else(|| need("metric"))?;
            let (_, dk, k, no, t) = TORX_CSK.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied().ok_or_else(|| need("ISO 14581"))?;
            let len = len(d);
            let tip = thread_chamfer(pitch);
            // Shorter than its head and the chamfer at its tip, the screw has no shank between them.
            let least = k + tip;
            if len <= least {
                return Err(format!(
                    "a {size} countersunk screw's length counts its head and the chamfer at its tip, so it must be over {least:.2} mm (it is {len} mm)"
                ));
            }
            Shape::Screw { d, pitch: Some(pitch), len, head: Head::Countersunk { dk, k, rim: 0.0 }, socket: hexalobular(no, t), tip }
        }
        "hex_bolt" => {
            let PartThread { nominal, d, pitch, .. } = part_thread(family, size).ok_or_else(|| need("metric"))?;
            let (_, s, k) = HEX_BOLT.iter().find(|r| r.0 == nominal).copied().ok_or_else(|| need("ISO 4014"))?;
            Shape::Screw { d, pitch: Some(pitch), len: len(d), head: Head::Hex { s, k }, socket: None, tip: thread_chamfer(pitch) }
        }
        "hex_nut" => {
            let PartThread { nominal, d, pitch, .. } = part_thread(family, size).ok_or_else(|| need("metric"))?;
            let (_, s, m) = HEX_NUT.iter().find(|r| r.0 == nominal).copied().ok_or_else(|| need("ISO 4032"))?;
            Shape::Nut { d, pitch: Some(pitch), s, m, chamfer: nut_face_chamfer(s) }
        }
        "hex_nut_flange" => {
            let (d, pitch) = metric(size).ok_or_else(|| need("metric"))?;
            let &(_, s, m, flange, c) = FLANGE_NUT.iter().find(|r| r.0.eq_ignore_ascii_case(size.trim())).ok_or_else(|| need("ISO 4161"))?;
            Shape::FlangeNut { d, pitch, s, m, flange, c }
        }
        "hex_nut_thin" => {
            let (d, pitch) = metric(size).ok_or_else(|| need("metric"))?;
            let (_, s, m) = ISO_THIN_NUT.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied().ok_or_else(|| need("ISO 4035"))?;
            Shape::Nut { d, pitch: Some(pitch), s, m, chamfer: nut_face_chamfer(s) }
        }
        "coupling_nut" => {
            let (d, pitch) = metric(size).ok_or_else(|| need("metric"))?;
            let (_, s, m) = COUPLING_NUT.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied().ok_or_else(|| need("DIN 6334"))?;
            Shape::Nut { d, pitch: Some(pitch), s, m, chamfer: nut_face_chamfer(s) }
        }
        "hex_bolt_gost" => {
            let row = GOST_HEX.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied();
            let Some((_, s, Some(k), _)) = row else { return Err(need("GOST 7798-70")) };
            let (d, pitch) = metric(size).ok_or_else(|| need("metric"))?;
            let len = length.unwrap_or_else(|| first_length(&GOST_BOLT_LENGTHS, 2.5 * d));
            Shape::Screw { d, pitch: Some(pitch), len, head: Head::Hex { s, k }, socket: None, tip: thread_chamfer(pitch) }
        }
        "socket_head_cap_screw_gost" => {
            let (_, dk, k, s, t) = GOST_SHCS.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied().ok_or_else(|| need("GOST 11738-84"))?;
            let (d, pitch) = metric(size).ok_or_else(|| need("metric"))?;
            let len = length.unwrap_or_else(|| first_length(&GOST_SCREW_LENGTHS, 2.5 * d));
            Shape::Screw {
                d,
                pitch: Some(pitch),
                len,
                head: Head::Round { dk, k, chamfer: head_round(d) },
                socket: Some(Drive::Hex { s, t }),
                tip: thread_chamfer(pitch),
            }
        }
        "set_screw_gost" => {
            let (_, s, t) = GOST_SET_SCREW.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied().ok_or_else(|| need("GOST 11074-93"))?;
            let (d, pitch) = metric(size).ok_or_else(|| need("metric"))?;
            let len = length.unwrap_or_else(|| first_length(&GOST_SET_SCREW_LENGTHS, d));
            Shape::Rod { d, pitch: Some(pitch), len, socket: Some((s, t)), foot: Foot::Flat { chamfer: thread_chamfer(pitch) } }
        }
        "spring_washer" => {
            let found = SPRING_WASHER.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied();
            let Some((_, inner, outer, width, thickness, free_height)) = found else { return Err(need("DIN 127")) };
            Shape::SpringWasher { inner, outer, width, thickness, free_height }
        }
        "shoulder_screw" => {
            let shoulder = part_diameter_mm(size).ok_or_else(|| need("shoulder screw"))?;
            let r = SHOULDER.iter().find(|r| r.shoulder == shoulder).copied().ok_or_else(|| need("ISO 7379"))?;
            Shape::Shoulder {
                shoulder: r.shoulder,
                len: length.unwrap_or_else(|| first_length(&SHOULDER_LENGTHS, 2.5 * r.shoulder)),
                thread: r.thread,
                thread_length: r.thread_length,
                head_diameter: r.head_diameter,
                head_height: r.head_height,
                socket: r.socket,
                socket_depth: r.socket_depth,
                thread_chamfer: r.thread_chamfer,
                thread_relief_dia: r.thread_relief_dia,
                thread_relief_width: r.thread_relief_width,
                head_relief_dia: r.head_relief_dia,
                head_relief_width: r.head_relief_width,
                head_chamfer: r.head_chamfer,
            }
        }
        "set_screw_cone" => {
            let (d, pitch) = metric(size).ok_or_else(|| need("metric"))?;
            let (_, s, t, flat) = SET_SCREW_CONE.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied().ok_or_else(|| need("ISO 4027"))?;
            Shape::Rod {
                d,
                pitch: Some(pitch),
                len: length.unwrap_or_else(|| set_screw_length(d)),
                socket: Some((s, t)),
                foot: Foot::Cone { flat, cup: 0.0, chamfer: thread_chamfer(pitch) },
            }
        }
        "set_screw_dog" => {
            let (d, pitch) = metric(size).ok_or_else(|| need("metric"))?;
            let (_, s, t, diameter, dl) = SET_SCREW_DOG.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied().ok_or_else(|| need("ISO 4028"))?;
            Shape::Rod {
                d,
                pitch: Some(pitch),
                len: length.unwrap_or_else(|| set_screw_length(d)),
                socket: Some((s, t)),
                foot: Foot::Dog { diameter, length: dl, chamfer: thread_chamfer(pitch) },
            }
        }
        "hex_nut_gost" => {
            let (_, s, _, m) = GOST_HEX.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied().ok_or_else(|| need("GOST 5915-70"))?;
            let (d, pitch) = metric(size).ok_or_else(|| need("metric"))?;
            Shape::Nut { d, pitch: Some(pitch), s, m, chamfer: nut_face_chamfer(s) }
        }
        "hex_nut_thin_gost" => {
            let (_, s, m) = GOST_THIN_NUT.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied().ok_or_else(|| need("GOST 5916-70"))?;
            let (d, pitch) = metric(size).ok_or_else(|| need("metric"))?;
            Shape::Nut { d, pitch: Some(pitch), s, m, chamfer: nut_face_chamfer(s) }
        }
        "washer_gost" | "washer_large_gost" => {
            let (table, standard) = if family == "washer_gost" { (GOST_WASHER, "GOST 11371-78") } else { (GOST_LARGE_WASHER, "GOST 6958-78") };
            let (_, d1, d2, h) = table.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied().ok_or_else(|| need(standard))?;
            Shape::Ring { d_in: d1, d_out: d2, h }
        }
        "dowel_pin_gost" => {
            let d = part_diameter_mm(size).ok_or_else(|| need("dowel pin"))?;
            let Some((_, crown)) = GOST_PIN.iter().find(|r| r.0 == d).copied() else {
                return Err(need("GOST 3128-70"));
            };
            Shape::Rod {
                d,
                pitch: None,
                len: length.unwrap_or_else(|| first_length(&GOST_PIN_LENGTHS, 4.0 * d)),
                socket: None,
                foot: Foot::Crowned { crown },
            }
        }
        "hex_cap_screw_inch" => {
            let (nominal, d, pitch) = unified(size).ok_or_else(|| need("UNC/UNF"))?;
            let (_, f, h) = INCH_HEX_CAP.iter().find(|r| r.0 == nominal).copied().ok_or_else(|| need("ASME B18.2.1"))?;
            // Inch screws are built without a thread (#9571); the tip is still chamfered where a
            // thread would die out.
            Shape::Screw {
                d,
                pitch: None,
                len: length.unwrap_or_else(|| default_inch_length(family, 2.5 * d)),
                head: Head::Hex { s: f * INCH, k: h * INCH },
                socket: None,
                tip: thread_chamfer(pitch),
            }
        }
        "socket_head_cap_screw_inch" | "button_head_cap_screw_inch" | "countersunk_socket_screw_inch" => {
            let (nominal, d, pitch) = unified(size).ok_or_else(|| need("UNC/UNF"))?;
            let of = |r: &&(&str, f64, f64, f64)| r.0 == nominal;
            let row = match family {
                "socket_head_cap_screw_inch" => {
                    INCH_SHCS.iter().find(of).map(|r| (Head::Round { dk: r.1 * INCH, k: d, chamfer: head_round(d) }, r.2, r.3))
                }
                "button_head_cap_screw_inch" => INCH_BHCS
                    .iter()
                    .find(|r| r.0 == nominal)
                    .map(|r| (Head::Dome { dk: r.1 * INCH, k: r.2 * INCH, flat: BUTTON_FLAT * r.3 * INCH }, r.3, r.4)),
                _ => INCH_CSK.iter().find(of).map(|r| {
                    let dk = r.1 * INCH;
                    (Head::Countersunk { dk, k: inch_countersunk_height(dk, d), rim: 0.0 }, r.2, r.3)
                }),
            };
            let (head, j, t) = row.ok_or_else(|| need("ASME B18.3"))?;
            let len = length.unwrap_or_else(|| default_inch_length(family, 2.5 * d));
            let tip = thread_chamfer(pitch);
            // Shorter than its head and the chamfer at its tip, a countersunk screw has no shank between them.
            if let Head::Countersunk { k, .. } = head
                && len <= k + tip
            {
                let least = k + tip;
                return Err(format!(
                    "a {size} countersunk screw's length counts its head and the chamfer at its tip, so it must be over {least:.2} mm (it is {len} mm)"
                ));
            }
            Shape::Screw { d, pitch: None, len, head, socket: Some(Drive::Hex { s: j * INCH, t: t * INCH }), tip }
        }
        "set_screw_cup_inch" => {
            let (nominal, d, pitch) = unified(size).ok_or_else(|| need("UNC/UNF"))?;
            let (_, j, t, c) = INCH_SET_SCREW.iter().find(|r| r.0 == nominal).copied().ok_or_else(|| need("ASME B18.3"))?;
            let len = length.unwrap_or_else(|| default_inch_length(family, d));
            let (t, flat) = ((t * INCH).min(INCH_SET_SCREW_SOCKET * len), c * INCH);
            // The cup is a 118° cone, as the standard draws it.
            let cup = flat / 2.0 / 59.0_f64.to_radians().det_tan();
            if len <= t + cup {
                return Err(format!("a {size} set screw's socket and cup point meet in {len} mm: it must be longer"));
            }
            Shape::Rod { d, pitch: None, len, socket: Some((j * INCH, t)), foot: Foot::Cone { flat, cup, chamfer: thread_chamfer(pitch) } }
        }
        "hex_nut_inch" => {
            let (nominal, d, _) = unified(size).ok_or_else(|| need("UNC/UNF"))?;
            let (_, f, h) = INCH_HEX_NUT.iter().find(|r| r.0 == nominal).copied().ok_or_else(|| need("ASME B18.2.2"))?;
            Shape::Nut { d, pitch: None, s: f * INCH, m: h * INCH, chamfer: nut_face_chamfer(f * INCH) }
        }
        "machine_screw_nut_inch" => {
            let (nominal, d, _) = unified(size).ok_or_else(|| need("UNC/UNF"))?;
            let (_, f, h) = INCH_MACHINE_NUT.iter().find(|r| r.0 == nominal).copied().ok_or_else(|| need("ASME B18.2.2"))?;
            Shape::Nut { d, pitch: None, s: f * INCH, m: h * INCH, chamfer: nut_face_chamfer(f * INCH) }
        }
        "washer_sae" | "washer_uss" => {
            let table = if family == "washer_sae" { &WASHER_SAE } else { &WASHER_USS };
            let (_, d1, d2, h) = table.iter().find(|r| r.0 == size.trim()).copied().ok_or_else(|| need("ANSI B18.22.1"))?;
            Shape::Ring { d_in: d1 * INCH, d_out: d2 * INCH, h: h * INCH }
        }
        "lock_washer_inch" => {
            let (_, inner, outer, width, t) = INCH_LOCK_WASHER.iter().find(|r| r.0 == size.trim()).copied().ok_or_else(|| need("ASME B18.21.1"))?;
            Shape::SpringWasher { inner: inner * INCH, outer: outer * INCH, width: width * INCH, thickness: t * INCH, free_height: 2.0 * t * INCH }
        }
        "washer" => {
            let (_, d1, d2, h) = WASHER.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied().ok_or_else(|| need("ISO 7089"))?;
            Shape::Ring { d_in: d1, d_out: d2, h }
        }
        "washer_narrow" => {
            let (_, d1, d2, h) = NARROW_WASHER.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied().ok_or_else(|| need("ISO 7092"))?;
            Shape::Ring { d_in: d1, d_out: d2, h }
        }
        "washer_large" | "washer_extra_large" => {
            let (table, standard) = if family == "washer_large" { (LARGE_WASHER, "ISO 7093-1") } else { (EXTRA_LARGE_WASHER, "ISO 7094") };
            let (_, d1, d2, h) = table.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied().ok_or_else(|| need(standard))?;
            Shape::Ring { d_in: d1, d_out: d2, h }
        }
        "set_screw" => {
            let (d, pitch) = metric(size).ok_or_else(|| need("metric"))?;
            let (_, s, t) = SET_SCREW.iter().find(|r| r.0.eq_ignore_ascii_case(size)).copied().ok_or_else(|| need("ISO 4026"))?;
            Shape::Rod {
                d,
                pitch: Some(pitch),
                // At least 4: the default an M3 set screw had before the list began at 3.
                len: length.unwrap_or_else(|| set_screw_length(d)),
                socket: Some((s, t)),
                foot: Foot::Flat { chamfer: thread_chamfer(pitch) },
            }
        }
        "dowel_pin" => {
            let d = part_diameter_mm(size).ok_or_else(|| need("dowel pin"))?;
            let Some((_, crown)) = DOWEL.iter().find(|r| r.0 == d).copied() else {
                return Err(need("ISO 8734"));
            };
            Shape::Rod { d, pitch: None, len: len(d * 1.6), socket: None, foot: Foot::Crowned { crown } }
        }
        "parallel_pin_unhardened" => {
            let d = part_diameter_mm(size).ok_or_else(|| need("parallel pin"))?;
            let Some((_, crown)) = ISO_PIN.iter().find(|r| r.0 == d).copied() else {
                return Err(need("ISO 2338"));
            };
            Shape::Rod {
                d,
                pitch: None,
                len: length.unwrap_or_else(|| first_length(&ISO_PIN_LENGTHS, 4.0 * d)),
                socket: None,
                foot: Foot::Crowned { crown },
            }
        }
        "bearing" => {
            let (_, bore, outer, width, co, ci, land) =
                BEARINGS.iter().find(|r| r.0.eq_ignore_ascii_case(size.trim())).copied().ok_or_else(|| need("bearing"))?;
            Shape::Bearing { bore, outer, width, od_chamfer: co, id_chamfer: ci, boundary: land }
        }
        _ => return shape_typed(family, size, length, &Dims::new()),
    })
}

/// [`shape`] with the dimensions (mm) typed for a weld-on part; every other family has none.
fn shape_typed(family: &str, size: &str, length: Option<f64>, typed: &Dims) -> std::result::Result<Shape, String> {
    let Some(k) = weld_on::kind(family) else {
        if FAMILIES.iter().any(|f| f.0 == family) {
            return shape(family, size, length);
        }
        return Err(format!("unknown part family `{family}` (parts.library lists them)"));
    };
    // With typed dimensions the size may be a name of its own (an inch thread).
    let listed = weld_on::listed(k.rows, size).is_some();
    let d = weld_on::dims(k, (listed || typed.is_empty()).then_some(size), typed, length)?;
    let mut made = weld_on::build::made(k, &d)?;
    // The length the part is named and rebuilt by: as asked for, not what stands after welding.
    made.len = d.get("len").map(|l| typed.get("len").copied().or(length).unwrap_or(*l));
    Ok(Shape::WeldOn(Box::new(made)))
}

/// `typed` as `weld.part.place` gives it: dimensions in mm by their key.
fn typed_param(p: &Value, cmd: &str) -> Result<Option<Dims>> {
    let given = match p.get("typed") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Object(m)) => m,
        Some(_) => return Err(bad(cmd, "`typed` must be an object of lengths in mm")),
    };
    let mut typed = Dims::new();
    for (key, v) in given {
        let v = v.as_f64().filter(|v| v.is_finite()).ok_or_else(|| bad(cmd, format!("`typed.{key}` must be a number (mm)")))?;
        typed.insert(key.clone(), v);
    }
    Ok(Some(typed))
}

/// The dimensions typed for a placed weld-on part; none for any other part.
fn typed_of(s: &Session, comp: u64) -> Dims {
    s.doc.weld_parts.get(&comp).map(|w| w.typed.clone()).unwrap_or_default()
}

/// A weld-on part's size with its length and, when dimensions were typed, the word `typed`.
pub(super) fn weld_on_size(size: &str, len: Option<f64>, typed: &Dims) -> String {
    let mut text = size.to_string();
    if let Some(l) = len
        && !size.split_whitespace().any(|word| word.ends_with(&format!("x{l}")))
    {
        text = format!("{size}x{l}");
    }
    if !typed.is_empty() && size != "typed" {
        text.push_str(" typed");
    }
    text
}

/// [`part_name`], for a part that may have typed dimensions.
fn name_typed(family: &str, size: &str, sh: &Shape, typed: &Dims) -> String {
    match (sh, weld_on::kind(family)) {
        (Shape::WeldOn(m), Some(k)) => {
            let text = weld_on_size(size, m.len, typed);
            if !typed.is_empty() || k.standard.is_empty() {
                return format!("{} {text}", k.name);
            }
            // (the standard ends in the type a stud's name ends in: "Weld Stud PT", "ISO 13918 PT")
            let kind = k.standard.rsplit(' ').next().unwrap_or_default();
            let name = k.name.strip_suffix(kind).unwrap_or(k.name).trim_end();
            format!("{name} {} {text}", k.standard)
        }
        _ => part_name(family, size, sh),
    }
}

/// [`identity`], for a part that may have typed dimensions: those name no standard, and the part
/// number lists them, so two different typed parts are two lines of the bill of materials.
fn identity_typed(family: &str, size: &str, sh: &Shape, mode: ThreadMode, typed: &Dims) -> (String, String) {
    let (Shape::WeldOn(m), Some(k)) = (sh, weld_on::kind(family)) else { return identity(family, size, sh, mode) };
    let text = weld_on_size(size, m.len, typed);
    let number = if typed.is_empty() && !k.standard.is_empty() {
        format!("{} {text}", k.standard)
    } else {
        typed.iter().fold(format!("{} {text}", k.name), |t, (key, v)| format!("{t} {key}{v}"))
    };
    (number, format!("{} {text}", k.label))
}

fn run(s: &mut Session, id: &str, p: Value) -> Result<Value> {
    s.execute(id, &p)
}

fn hex(s: &mut Session, af: f64, z0: f64, z1: f64, op: &str, body_name: Option<&str>) -> Result<()> {
    run(s, "sketch.create", json!({"plane": "XY", "offset": format!("{z0} mm")}))?;
    run(s, "sketch.polygon.circumscribed", json!({"center": [0, 0], "radius": af / 2.0, "sides": 6}))?;
    fix_all(s)?;
    run(s, "sketch.finish", json!({}))?;
    let (dist, dir) = if z1 >= z0 { (z1 - z0, "positive") } else { (z0 - z1, "negative") };
    run(s, "solid.extrude", json!({"distance": format!("{dist} mm"), "direction": dir, "operation": op, "body_name": body_name}))?;
    Ok(())
}

fn cyl(s: &mut Session, d: f64, z0: f64, z1: f64, op: &str) -> Result<()> {
    run(
        s,
        "solid.cylinder",
        json!({"diameter": format!("{d} mm"), "height": format!("{} mm", z1 - z0), "base": [0, 0, z0], "axis": [0, 0, 1], "operation": op}),
    )?;
    Ok(())
}

/// A solid of revolution about z from a closed (r, z) outline, as one body or joined.
/// The same, from points that may repeat once a detail is cut down to nothing: a repeated point is
/// no line, and a sketch cannot hold a zero-length line.
fn revolve_points(s: &mut Session, pts: impl IntoIterator<Item = (f64, f64)>, op: &str, body_name: Option<&str>) -> Result<()> {
    let mut kept: Vec<(f64, f64)> = Vec::new();
    for p in pts {
        if kept.last().is_none_or(|q| (q.0 - p.0).abs() > 1e-9 || (q.1 - p.1).abs() > 1e-9) {
            kept.push(p);
        }
    }
    revolve(s, &kept, op, body_name)
}

fn revolve(s: &mut Session, pts: &[(f64, f64)], op: &str, body_name: Option<&str>) -> Result<()> {
    revolve_outline(s, pts, None, op, body_name)
}

/// The same, with the outline closed from its last point back to its first by an arc through
/// `through`: a button head's domed crown.
fn revolve_domed(s: &mut Session, pts: &[(f64, f64)], through: (f64, f64), op: &str, body_name: Option<&str>) -> Result<()> {
    revolve_outline(s, pts, Some(through), op, body_name)
}

/// One piece of a revolved outline: straight lines through points, or an arc that runs to `end`
/// through `through`. The outline closes itself from its last point back to its first by a line.
#[derive(Clone)]
enum Seg {
    Line(Vec<(f64, f64)>),
    Arc { through: (f64, f64), end: (f64, f64) },
}

/// Draw one closed piece of a revolved outline: its lines and arcs, then the edge that closes it
/// back to where it started.
fn draw_loop(s: &mut Session, segs: &[Seg]) -> Result<()> {
    // (r, z) → the XZ sketch, where a point's y is −z.
    let at = |(r, z): (f64, f64)| [r, -z];
    let (mut first, mut last) = (None, None);
    for seg in segs {
        match seg {
            Seg::Line(pts) => {
                let points: Vec<[f64; 2]> = pts.iter().map(|p| at(*p)).collect();
                run(s, "sketch.line", json!({"points": points, "closed": false}))?;
                first = first.or_else(|| pts.first().copied());
                last = pts.last().copied();
            }
            Seg::Arc { through, end } => {
                let start = last.ok_or_else(|| bad("solid.revolve", "an outline starts with a line"))?;
                run(s, "sketch.arc.three_point", json!({"start": at(start), "through": at(*through), "end": at(*end)}))?;
                last = Some(*end);
            }
        }
    }
    if let (Some(f), Some(l)) = (first, last)
        && ((f.0 - l.0).abs() > 1e-9 || (f.1 - l.1).abs() > 1e-9)
    {
        run(s, "sketch.line", json!({"points": [at(l), at(f)], "closed": false}))?;
    }
    Ok(())
}

/// The same for a sketch of several closed loops, as a nut's two face chamfers are one cut.
fn revolve_loops(s: &mut Session, loops: &[Vec<Seg>], op: &str, body_name: Option<&str>) -> Result<()> {
    run(s, "sketch.create", json!({"plane": "XZ"}))?;
    for l in loops {
        draw_loop(s, l)?;
    }
    fix_all(s)?;
    run(s, "sketch.finish", json!({}))?;
    run(s, "solid.revolve", json!({"axis": "y", "operation": op, "body_name": body_name}))?;
    Ok(())
}

/// A solid of revolution about z from a closed (r, z) outline that may have arcs anywhere in it, as
/// one body or joined: a rounded head, a pin's crowned ends, a nut's chamfered faces.
fn revolve_profile(s: &mut Session, segs: &[Seg], op: &str, body_name: Option<&str>) -> Result<()> {
    revolve_loops(s, &[segs.to_vec()], op, body_name)
}

/// A hex nut's face chamfer: `width` off the face, down to the wall at 20 degrees, on both faces.
/// A width of 0 leaves the nut square.
fn nut_chamfer(s: &mut Session, af: f64, height: f64, width: f64, both: bool) -> Result<()> {
    let (w, r_hex) = (width.max(0.0), af / 3.0_f64.sqrt());
    if w <= 0.0 {
        return Ok(());
    }
    let drop = w * 20.0_f64.to_radians().det_tan();
    let mut loops = vec![vec![Seg::Line(vec![(r_hex - w, height), (r_hex, height - drop), (r_hex, height)])]];
    if both {
        loops.push(vec![Seg::Line(vec![(r_hex, drop), (r_hex, 0.0), (r_hex - w, 0.0)])]);
    }
    revolve_loops(s, &loops, "cut", None)
}

/// A rod down −z with both ends rounded, as ISO 8734 and GOST 3128 draw a pin: the tip is on the axis
/// and the rim sits `crown` back from it, so an end is a piece of the sphere of radius
/// `(r² + crown²) / 2 crown` that touches the end plane on the axis.
fn crowned_rod(s: &mut Session, d: f64, len: f64, crown: f64, body_name: Option<&str>) -> Result<()> {
    let (r, h) = (d / 2.0, crown);
    let radius = (r * r + h * h) / (2.0 * h);
    // Halfway round an end's arc: half its angle, seen from the sphere's centre on the axis.
    let half = (r / radius).det_asin() / 2.0;
    let (mid_r, mid_depth) = (radius * half.det_sin(), radius * (1.0 - half.det_cos()));
    // (r, z) → the XZ sketch, where a point's y is −z.
    let at = |(r, z): (f64, f64)| [r, -z];
    let (top, tip) = (0.0, -len);
    run(s, "sketch.create", json!({"plane": "XZ"}))?;
    run(s, "sketch.line", json!({"points": [at((0.0, tip)), at((0.0, top))], "closed": false}))?;
    run(s, "sketch.arc.three_point", json!({"start": at((0.0, top)), "through": at((mid_r, top - mid_depth)), "end": at((r, top - h))}))?;
    run(s, "sketch.line", json!({"points": [at((r, top - h)), at((r, tip + h))], "closed": false}))?;
    run(s, "sketch.arc.three_point", json!({"start": at((r, tip + h)), "through": at((mid_r, tip + mid_depth)), "end": at((0.0, tip))}))?;
    fix_all(s)?;
    run(s, "sketch.finish", json!({}))?;
    run(s, "solid.revolve", json!({"axis": "y", "operation": "new", "body_name": body_name}))?;
    Ok(())
}

fn revolve_outline(s: &mut Session, pts: &[(f64, f64)], arc: Option<(f64, f64)>, op: &str, body_name: Option<&str>) -> Result<()> {
    run(s, "sketch.create", json!({"plane": "XZ"}))?;
    let xz = |(r, z): &(f64, f64)| [*r, -*z];
    let points: Vec<[f64; 2]> = pts.iter().map(xz).collect();
    run(s, "sketch.line", json!({"points": points, "closed": arc.is_none()}))?;
    if let (Some(through), Some(first), Some(last)) = (arc, pts.first(), pts.last()) {
        run(s, "sketch.arc.three_point", json!({"start": xz(last), "through": xz(&through), "end": xz(first)}))?;
    }
    fix_all(s)?;
    run(s, "sketch.finish", json!({}))?;
    run(s, "solid.revolve", json!({"axis": "y", "operation": op, "body_name": body_name}))?;
    Ok(())
}

/// A point halfway along a button head's crown: on the circle centred on the axis that runs
/// from the top of the flank (a, c) to the rim of the flat top (b, k).
fn crown(a: f64, c: f64, b: f64, k: f64) -> (f64, f64) {
    // The centre on the axis, equidistant from both, and the radius from it.
    let zc = (b * b + k * k - a * a - c * c) / (2.0 * (k - c));
    let r = (b * b + (k - zc) * (k - zc)).sqrt();
    // Halfway between the directions to the two ends.
    let (x, z) = ((a + b) / r, (c - zc + k - zc) / r);
    let n = x.det_hypot(z);
    if n.is_finite() && n > 0.0 { (r * x / n, zc + r * z / n) } else { ((a + b) / 2.0, (c + k) / 2.0) }
}

/// A point halfway along a pan head's crown: on the circle of radius `rf` centred on the axis
/// under the top (0, k), between the top of the flank (a, c) and the top.
fn pan_crown(a: f64, c: f64, k: f64, rf: f64) -> (f64, f64) {
    let zc = k - rf;
    // Halfway between the directions from the centre to the two ends: the sum of the two radii.
    let (x, z) = (a, c - zc + rf);
    let n = x.det_hypot(z);
    if n.is_finite() && n > 0.0 { (rf * x / n, zc + rf * z / n) } else { (a / 2.0, (c + k) / 2.0) }
}

/// Cut a cross recess into a head's top: a plus `across` wide over its arms, each arm `arm` wide,
/// from z0 (the top) down to z1.
fn cross_recess(s: &mut Session, across: f64, arm: f64, z0: f64, z1: f64) -> Result<()> {
    let (e, w) = (across / 2.0, arm / 2.0);
    if !(e > w && w > 0.0 && z0 > z1) {
        return Ok(());
    }
    run(s, "sketch.create", json!({"plane": "XY", "offset": format!("{z0} mm")}))?;
    let plus = [[e, -w], [e, w], [w, w], [w, e], [-w, e], [-w, w], [-e, w], [-e, -w], [-w, -w], [-w, -e], [w, -e], [w, -w]];
    run(s, "sketch.line", json!({"points": plus, "closed": true}))?;
    fix_all(s)?;
    run(s, "sketch.finish", json!({}))?;
    run(s, "solid.extrude", json!({"distance": format!("{} mm", z0 - z1), "direction": "negative", "operation": "cut"}))?;
    Ok(())
}

/// The outline of a hexalobular socket, `a` across its lobes and `b` between them, as twelve arcs
/// (start, a point halfway, end), each tangent to the next: a lobe of radius `re` on every 60°, and
/// between two lobes a curve bulging in to `b`. `None` for sizes no such outline has.
fn lobes(a: f64, b: f64, re: f64) -> Option<Vec<[[f64; 2]; 3]>> {
    let (sin, cos) = (0.5, 3.0_f64.sqrt() / 2.0);
    // The lobe's centre is p out along its own direction and the curve's centre b/2 + ri out, 30°
    // further round. They are tangent when the centres are re + ri apart, which gives ri.
    let p = a / 2.0 - re;
    let ri = (re * re - p * p - b * b / 4.0 + p * b * cos) / (b - 2.0 * p * cos - 2.0 * re);
    if !(re > 0.0 && p > 0.0 && b > 0.0 && a > b && ri.is_finite() && ri > 0.0) {
        return None;
    }
    let q = b / 2.0 + ri;
    // Where the two touch: on the line between the centres, re from the lobe's.
    let share = re / (re + ri);
    let (x, y) = (p + share * (q * cos - p), share * q * sin);
    let mut arcs = Vec::with_capacity(12);
    for i in 0..6 {
        let turn = |x: f64, y: f64, sixths: i32| {
            // One table of values, so that an arc's end is the next one's start to the last bit.
            let (c, s) = match sixths.rem_euclid(6) {
                0 => (1.0, 0.0),
                1 => (sin, cos),
                2 => (-sin, cos),
                3 => (-1.0, 0.0),
                4 => (-sin, -cos),
                _ => (sin, -cos),
            };
            [c * x - s * y, s * x + c * y]
        };
        let (from, to, next) = (turn(x, -y, i), turn(x, y, i), turn(x, -y, i + 1));
        arcs.push([from, turn(a / 2.0, 0.0, i), to]);
        arcs.push([to, turn(b / 2.0 * cos, b / 2.0 * sin, i), next]);
    }
    Some(arcs)
}

/// Cut a hexalobular socket into a head's top, from z0 (the top) down to z1.
fn hexalobular_socket(s: &mut Session, (a, b, re): (f64, f64, f64), z0: f64, z1: f64) -> Result<()> {
    let Some(arcs) = lobes(a, b, re).filter(|_| z0 > z1) else { return Ok(()) };
    run(s, "sketch.create", json!({"plane": "XY", "offset": format!("{z0} mm")}))?;
    for [start, through, end] in arcs {
        run(s, "sketch.arc.three_point", json!({"start": start, "through": through, "end": end}))?;
    }
    fix_all(s)?;
    run(s, "sketch.finish", json!({}))?;
    run(s, "solid.extrude", json!({"distance": format!("{} mm", z0 - z1), "direction": "negative", "operation": "cut"}))?;
    Ok(())
}

/// Fix every point and curve of the sketch being drawn: a standard part's outline is its size, so
/// its sketches are fully defined and a check of the design finds nothing left free in them.
fn fix_all(s: &mut Session) -> Result<()> {
    let sketch = super::sketch_store::active(s).and_then(|id| super::sketch_store::read(&s.doc, id).ok());
    let entities: Vec<String> =
        sketch.map(|sk| sk.points.iter().map(|p| p.id.clone()).chain(sk.curves.iter().map(|c| c.id.clone())).collect()).unwrap_or_default();
    if !entities.is_empty() {
        run(s, "sketch.constraint.fix", json!({"entities": entities, "fixed": true}))?;
    }
    Ok(())
}

/// How a part's metric thread is made.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ThreadMode {
    /// Recorded on the face; the body stays a plain cylinder.
    #[default]
    Cosmetic,
    /// Cut into the body.
    Modeled,
}

impl ThreadMode {
    fn id(self) -> &'static str {
        match self {
            ThreadMode::Cosmetic => "cosmetic",
            ThreadMode::Modeled => "modeled",
        }
    }

    /// As a standard part saved it.
    fn of(part: &solidcraft_doc::StandardPart) -> Self {
        match part.thread.as_deref() {
            Some("modeled") => ThreadMode::Modeled,
            _ => ThreadMode::Cosmetic,
        }
    }

    /// As a standard part saves it: nothing for a cosmetic thread.
    fn saved(self) -> Option<String> {
        (self != ThreadMode::Cosmetic).then(|| self.id().to_string())
    }
}

/// The most turns a modelled thread is cut with. Cutting one takes longer than in proportion to
/// its length, and a part with more is asked for with a cosmetic thread instead.
const MAX_MODELED_TURNS: f64 = 80.0;

/// The families whose parts have a metric thread, which `thread` acts on.
fn threaded(family: &str) -> bool {
    matches!(
        family,
        "socket_head_cap_screw"
            | "button_head_cap_screw"
            | "countersunk_socket_screw"
            | "pan_head_screw"
            | "socket_head_cap_screw_hexalobular"
            | "pan_head_screw_hexalobular"
            | "countersunk_screw_hexalobular"
            | "hex_bolt"
            | "hex_nut"
            | "hex_nut_thin"
            | "coupling_nut"
            | "hex_nut_flange"
            | "set_screw"
            | "set_screw_cone"
            | "set_screw_dog"
            | "shoulder_screw"
            | "tee_nut"
    ) || weld_on::kind(family).is_some_and(|k| k.keys.contains(&"pitch"))
}

/// `thread` as a call gives it, or `base` when it is left out.
fn thread_mode(p: &Value, cmd: &str, family: &str, base: ThreadMode) -> Result<ThreadMode> {
    let mode = match p.get("thread") {
        None | Some(Value::Null) => return Ok(base),
        Some(Value::String(t)) => match t.as_str() {
            "cosmetic" => ThreadMode::Cosmetic,
            "modeled" | "modelled" => ThreadMode::Modeled,
            _ => return Err(bad(cmd, "`thread` must be cosmetic or modeled")),
        },
        Some(_) => return Err(bad(cmd, "`thread` must be cosmetic or modeled")),
    };
    if mode != ThreadMode::Cosmetic && !threaded(family) {
        return Err(bad(cmd, "`thread` is for a part with a metric thread: this one has none (parts.library: threads)"));
    }
    Ok(mode)
}

/// How far a part's external thread runs from its tip: the standard's thread length where the
/// shank is long enough to leave a plain part under the head, else the whole shank (none).
fn thread_length(family: &str, d: f64, pitch: f64, shank: f64) -> Option<f64> {
    match family {
        // ISO 4762, ISO 14579 and ISO 10642: b = 2d + 12.
        "socket_head_cap_screw" | "socket_head_cap_screw_hexalobular" | "countersunk_socket_screw" => {
            let b = 2.0 * d + 12.0;
            (shank - b > 7.0 * pitch).then_some(b)
        }
        // ISO 4014: b = 2d + 6 up to 125 mm long, 2d + 12 above.
        "hex_bolt" => {
            let b = if shank <= 125.0 { 2.0 * d + 6.0 } else { 2.0 * d + 12.0 };
            (shank - b > 10.0 * pitch).then_some(b)
        }
        _ => None,
    }
}

/// The length of the modelled thread a part would get, with its pitch.
fn modeled_turns(family: &str, sh: &Shape) -> Option<(f64, f64)> {
    match *sh {
        Shape::Screw { d, pitch: Some(p), len, head, .. } => {
            let shank = if let Head::Countersunk { k, .. } = head { len - k } else { len };
            Some((thread_length(family, d, p, shank).unwrap_or(shank), p))
        }
        Shape::Rod { pitch: Some(p), len, .. } => Some((len, p)),
        Shape::Nut { pitch: Some(p), m, .. } => Some((m, p)),
        Shape::FlangeNut { pitch, m, .. } => Some((m, pitch)),
        Shape::TeeNut { pitch, h, .. } => Some((h, pitch)),
        Shape::WeldOn(ref m) => m.thread.map(|(_, p)| (m.thread_from_to[1] - m.thread_from_to[0], p)),
        // ISO 7379's thread is the size the shoulder is named by, and it is cut at the tip.
        Shape::Shoulder { thread, thread_length, .. } => metric(&format!("M{thread}")).map(|(_, p)| (thread_length, p)),
        _ => None,
    }
}

/// A modelled thread is cut turn by turn: one too long to cut in reasonable time is refused, with
/// the way out.
fn check_turns(family: &str, sh: &Shape, mode: ThreadMode) -> std::result::Result<(), String> {
    match modeled_turns(family, sh) {
        Some((length, pitch)) if mode == ThreadMode::Modeled && length / pitch > MAX_MODELED_TURNS => Err(format!(
            "a modelled thread of {:.0} turns takes too long to cut (the limit is {MAX_MODELED_TURNS:.0}): use `thread: cosmetic` for this part, or a length of {} mm or less",
            length / pitch,
            (MAX_MODELED_TURNS * pitch).floor()
        )),
        _ => Ok(()),
    }
}

/// The thread of a part: on the cylindrical face at `at`, of diameter `d` and pitch `pitch`, the
/// ISO metric coarse size a metric part's thread is ([`metric`]) or the fine one its size names
/// ([`part_thread`]), as the thread service writes it (`M6`, `M10x1`). `start` is a point near the end the thread starts from and `length` how far it runs
/// from there (none: the whole face); `external` threads get their start chamfered when modelled,
/// as a real screw's end is.
fn thread(s: &mut Session, mode: ThreadMode, (d, pitch): (f64, f64), at: Vec3, start: Vec3, length: Option<f64>, external: bool) -> Result<()> {
    let designation = kernel_threads::write_size(ThreadItem::IsoMetricCoarse, d, pitch)
        .or_else(|_| kernel_threads::write_size(ThreadItem::IsoMetricFine, d, pitch))
        .map_err(|_| bad("solid.thread", format!("no ISO metric thread is {d} mm with a pitch of {pitch} mm")));
    match mode {
        // A cosmetic thread a part can't take is left off, as it always was.
        ThreadMode::Cosmetic => {
            if let Ok(designation) = designation {
                let _ = run(s, "solid.thread", json!({"face": at, "designation": designation}));
            }
            Ok(())
        }
        ThreadMode::Modeled => {
            let mut p = json!({"face": at, "designation": designation?});
            p["modeled"] = json!(true);
            p["from"] = json!(start);
            if external {
                p["tip"] = json!("start");
            }
            if let Some(l) = length {
                p["length"] = json!(format!("{l} mm"));
            }
            run(s, "solid.thread", p).map(|_| ())
        }
    }
}

/// The commands that draw a part's sketches. An outline has no dimension, expression or link to
/// the model, so nothing they read of the evaluated model reaches it.
const DRAWING: &[&str] = &["sketch.create", "sketch.line", "sketch.arc.three_point", "sketch.polygon.circumscribed", "sketch.constraint.fix"];

// The tests' reference: every command evaluates the design, as before #29955.
#[cfg(test)]
thread_local!(static EACH_EVALUATES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });

/// Build a part in the active component. Each of its sketches is evaluated once, when it is
/// finished, rather than after every command that draws it (#29955).
fn build(s: &mut Session, family: &str, sh: &Shape, mode: ThreadMode, body_name: Option<&str>) -> Result<()> {
    leaving_evaluation(s, DRAWING, |s| build_shape(s, family, sh, mode, body_name))
}

/// The commands that place a part's copies and seat them. A copy and a joint place parts: the
/// joint's solve moves them at once, and what they read of the evaluated model, where the picked
/// holes are, no new copy changes.
pub(super) const SEATING: &[&str] = &["occurrence.copy", "joint.create"];
/// What `placements` runs for each further pose, left to one evaluation at the end.
const PLACING: &[&str] = &["occurrence.copy"];

/// Run `f` with `commands` leaving the evaluation of their change to the next command that reads
/// the model.
pub(super) fn leaving_evaluation<T>(s: &mut Session, commands: &'static [&'static str], f: impl FnOnce(&mut Session) -> Result<T>) -> Result<T> {
    s.leaves_evaluation = commands;
    #[cfg(test)]
    if EACH_EVALUATES.get() {
        s.leaves_evaluation = &[];
    }
    let done = f(s);
    s.leaves_evaluation = &[];
    done
}

fn build_shape(s: &mut Session, family: &str, sh: &Shape, mode: ThreadMode, body_name: Option<&str>) -> Result<()> {
    let _frame = crate::frames::local_geometry();
    match *sh {
        Shape::WeldOn(ref made) => weld_on::build::build(s, made, mode == ThreadMode::Modeled, body_name)?,
        Shape::Screw { d, pitch, len, head, socket, tip } => {
            let k = match head {
                // One revolved outline: the chamfered tip, the shank, and a head whose top edge is
                // rounded by the standard's radius, or sharp when there is none.
                Head::Round { dk, k, chamfer } => {
                    let (r, hc) = (d / 2.0, chamfer.clamp(0.0, (k / 2.0).min(dk / 4.0)));
                    let shank = vec![(0.0, -len), (r - tip, -len), (r, -len + tip), (r, 0.0), (dk / 2.0, 0.0), (dk / 2.0, k - hc)];
                    let outline = if hc > 0.0 {
                        // The quarter round: centre under the edge, through the point 45° along it.
                        let (c, a) = ((dk / 2.0 - hc, k - hc), hc * std::f64::consts::FRAC_1_SQRT_2);
                        vec![
                            Seg::Line(shank),
                            Seg::Arc { through: (c.0 + a, c.1 + a), end: (dk / 2.0 - hc, k) },
                            Seg::Line(vec![(dk / 2.0 - hc, k), (0.0, k)]),
                        ]
                    } else {
                        let mut shank = shank;
                        shank.extend([(dk / 2.0, k), (0.0, k)]);
                        vec![Seg::Line(shank)]
                    };
                    revolve_profile(s, &outline, "new", body_name)?;
                    k
                }
                // The same outline up to the head's rim, then a short flank, and the arc of the
                // crown closing it back to the flat top.
                Head::Dome { dk, k, flat } => {
                    let (a, c, r) = (dk / 2.0, BUTTON_FLANK * k, d / 2.0);
                    let outline = [(flat, k), (0.0, k), (0.0, -len), (r - tip, -len), (r, -len + tip), (r, 0.0), (a, 0.0), (a, c)];
                    revolve_domed(s, &outline, crown(a, c, flat, k), "new", body_name)?;
                    k
                }
                // The same outline up to the head's rim, the flank up to where the crown meets it,
                // and the crown's arc closing it back to the top on the axis. A crown no wider
                // than the head (no table has one) is left a flat top.
                Head::Pan { dk, k, rf } => {
                    let (a, r) = (dk / 2.0, d / 2.0);
                    let rise = rf * rf - a * a;
                    let mut pts = vec![(0.0, k), (0.0, -len), (r - tip, -len), (r, -len + tip), (r, 0.0), (a, 0.0)];
                    // A screw no longer than its tip chamfer puts two points on one spot, and a
                    // sketch cannot hold a zero-length line.
                    pts.dedup_by(|p, q| (p.0 - q.0).abs() <= 1e-9 && (p.1 - q.1).abs() <= 1e-9);
                    if rf > a && rise > 0.0 {
                        let c = k - rf + rise.sqrt();
                        pts.push((a, c));
                        revolve_domed(s, &pts, pan_crown(a, c, k, rf), "new", body_name)?;
                    } else {
                        pts.push((a, k));
                        revolve(s, &pts, "new", body_name)?;
                    }
                    k
                }
                // One revolved outline again, but the head hangs below z = 0: the shank, the cone
                // opening up to dk at the top, and the top's flat, which the socket is cut into.
                Head::Countersunk { dk, k, rim } if rim > 0.0 => {
                    let r = d / 2.0;
                    let mut pts = vec![(0.0, -len), (r - tip, -len)];
                    if tip > 0.0 {
                        pts.push((r, -len + tip));
                    }
                    pts.extend([(r, -k), (dk / 2.0, -rim), (dk / 2.0, 0.0), (0.0, 0.0)]);
                    revolve(s, &pts, "new", body_name)?;
                    0.0
                }
                Head::Countersunk { dk, k, .. } => {
                    let r = d / 2.0;
                    revolve(s, &[(0.0, -len), (r - tip, -len), (r, -len + tip), (r, -k), (dk / 2.0, 0.0), (0.0, 0.0)], "new", body_name)?;
                    0.0
                }
                // A hex head joined over a shank that runs up into it.
                Head::Hex { s: af, k } => {
                    let r = d / 2.0;
                    hex(s, af, 0.0, k, "new", body_name)?;
                    revolve(s, &[(0.0, -len), (r - tip, -len), (r, -len + tip), (r, k / 2.0), (0.0, k / 2.0)], "join", None)?;
                    k
                }
            };
            match socket {
                Some(Drive::Hex { s: af, t }) => hex(s, af, k, k - t, "cut", None)?,
                Some(Drive::Cross { m, depth }) => cross_recess(s, m, CROSS_ARM * m, k, k - depth)?,
                Some(Drive::Hexalobular { a, b, re, t }) => hexalobular_socket(s, (a, b, re), k, k - t)?,
                None => {}
            }
            if let Some(p) = pitch {
                // The shank, which a countersunk head leaves shorter than the length; the face is
                // picked halfway down it, or on one so short that this is on the tip's chamfer,
                // halfway between the chamfer and the head. A modelled thread starts at the tip.
                let shank = match head {
                    Head::Countersunk { k, .. } => len - k,
                    _ => len,
                };
                let length = if mode == ThreadMode::Modeled { thread_length(family, d, p, shank) } else { None };
                let up = if shank > 2.0 * tip { shank / 2.0 } else { (shank + tip) / 2.0 };
                let (at, start) = (Vec3::new(d / 2.0, 0.0, up - len), Vec3::new(d / 2.0, 0.0, -len + 0.1 * shank));
                thread(s, mode, (d, p), at, start, length, true)?;
            }
        }
        Shape::Nut { d, pitch, s: af, m, chamfer } => {
            hex(s, af, 0.0, m, "new", body_name)?;
            cyl(s, d, -1.0, m + 1.0, "cut")?;
            nut_chamfer(s, af, m, chamfer, true)?;
            if let Some(p) = pitch {
                thread(s, mode, (d, p), Vec3::new(d / 2.0, 0.0, m / 2.0), Vec3::new(d / 2.0, 0.0, 0.1 * m), None, false)?;
            }
        }
        Shape::Shoulder {
            shoulder,
            len,
            thread: thread_dia,
            thread_length,
            head_diameter,
            head_height,
            socket,
            socket_depth,
            thread_chamfer,
            thread_relief_dia,
            thread_relief_width,
            head_relief_dia,
            head_relief_width,
            head_chamfer,
        } => {
            // The profile ISO 7379 draws, from the thread's chamfered tip up to the head's rounded top:
            // the thread, its relief, the ground shoulder, the relief under the head, and the head.
            let (sr, t, dk, k) = (shoulder / 2.0, thread_dia / 2.0, head_diameter / 2.0, head_height);
            let (top, hc) = (len + thread_length, head_chamfer.clamp(0.0, (k / 2.0).min(dk / 4.0)));
            let outline = vec![
                Seg::Line(vec![
                    (0.0, -top),
                    (t - thread_chamfer, -top),
                    (t, -top + thread_chamfer),
                    (t, -(len + thread_relief_width)),
                    (thread_relief_dia / 2.0, -(len + thread_relief_width)),
                    (thread_relief_dia / 2.0, -len),
                    (sr, -len),
                    (sr, -head_relief_width),
                    (head_relief_dia / 2.0, -head_relief_width),
                    (head_relief_dia / 2.0, 0.0),
                    (dk, 0.0),
                    (dk, k - hc),
                ]),
                Seg::Arc {
                    through: (dk - hc + hc * std::f64::consts::FRAC_1_SQRT_2, k - hc + hc * std::f64::consts::FRAC_1_SQRT_2),
                    end: (dk - hc, k),
                },
                Seg::Line(vec![(dk - hc, k), (0.0, k)]),
            ];
            revolve_profile(s, &outline, "new", body_name)?;
            hex(s, socket, k, k - socket_depth, "cut", None)?;
            // The thread at the tip, over the tabled length, as every other threaded part records
            // its own.
            if let Some((t, p)) = metric(&format!("M{thread_dia}")) {
                let at = Vec3::new(t / 2.0, 0.0, -len - thread_length / 2.0);
                thread(s, mode, (t, p), at, Vec3::new(t / 2.0, 0.0, -top), Some(thread_length), true)?;
            }
        }
        Shape::SpringWasher { inner, outer, width, thickness, free_height } => {
            // One turn of a spring washer, less the gap its ends leave: a rectangular section swept
            // along a helix that rises by the free height less the section's own thickness.
            let (mean, b, t) = ((inner + outer) / 4.0, width, thickness);
            run(s, "sketch.create", json!({"plane": "XZ"}))?;
            // The section starts on the seating plane, so the washer stands on it and rises by the
            // free height less its own thickness, as every other part starts at z = 0. The sketch's
            // y is −z, so the section runs from −t up to 0 there.
            let corners = [(mean - b / 2.0, -t), (mean + b / 2.0, -t), (mean + b / 2.0, 0.0), (mean - b / 2.0, 0.0)];
            let points: Vec<[f64; 2]> = corners.iter().map(|(u, v)| [*u, *v]).collect();
            run(s, "sketch.line", json!({"points": points, "closed": true}))?;
            fix_all(s)?;
            let section = super::sketch_store::active(s).ok_or_else(|| bad("solid.coil", "the section sketch is gone"))?;
            run(s, "sketch.finish", json!({}))?;
            run(
                s,
                "solid.coil",
                json!({
                    "sketch": section,
                    "axis": "Z",
                    "revolutions": 1.0 - SPRING_WASHER_GAP / 360.0,
                    "height": format!("{} mm", (free_height - t).max(0.0)),
                    "operation": "new",
                    "body_name": body_name,
                }),
            )?;
        }
        Shape::Ring { d_in, d_out, h } => {
            revolve(s, &[(d_in / 2.0, 0.0), (d_out / 2.0, 0.0), (d_out / 2.0, h), (d_in / 2.0, h)], "new", body_name)?;
        }
        // The flange first, up to where its slope is well inside the hexagon; then the hexagon, which starts inside the
        // flange, so that no two of their faces lie in one plane.
        Shape::FlangeNut { d, pitch, s: af, m, flange, c } => {
            let (rim, inside) = (flange / 2.0, 0.45 * af);
            let top = c + (rim - inside) * FLANGE_SLOPE.to_radians().det_tan();
            revolve(s, &[(0.0, 0.0), (rim, 0.0), (rim, c), (inside, top), (0.0, top)], "new", body_name)?;
            hex(s, af, c / 2.0, m, "join", None)?;
            cyl(s, d, -1.0, m + 1.0, "cut")?;
            nut_chamfer(s, af, m, nut_face_chamfer(af), false)?;
            thread(s, mode, (d, pitch), Vec3::new(d / 2.0, 0.0, m / 2.0), Vec3::new(d / 2.0, 0.0, 0.1 * m), None, false)?;
        }
        // One outline: the bore's wall, the barrel down to the foot, the flange's underside out to
        // its rim, and its top back to the bore. The thread is on the bore, flange and barrel, and
        // starts at the barrel's foot, where the screw comes in from the board's other face.
        Shape::TeeNut { d, pitch, barrel, flange, c, h } => {
            let (r, foot) = (d / 2.0, c - h);
            revolve(s, &[(r, foot), (barrel / 2.0, foot), (barrel / 2.0, 0.0), (flange / 2.0, 0.0), (flange / 2.0, c), (r, c)], "new", body_name)?;
            thread(s, mode, (d, pitch), Vec3::new(r, 0.0, (foot + c) / 2.0), Vec3::new(r, 0.0, foot + 0.1 * h), None, false)?;
        }
        Shape::Bearing { bore, outer, width, od_chamfer, id_chamfer, boundary } => {
            // One profile all the way round: the chamfer on each face, the land, and the recess the
            // shoulder leaves. Real chamfers, so a general hand geometry is not needed and the
            // envelope stays inside the standard's size.
            let (ri, ro, w) = (bore / 2.0, outer / 2.0, width);
            let (ci, co, bd, d5) = (id_chamfer.max(0.0), od_chamfer.max(0.0), boundary.max(0.0), BEARING_RECESS.min(width / 2.0));
            let outline = vec![Seg::Line(vec![
                (ri + ci, 0.0),
                (ri + bd, 0.0),
                (ri + bd, d5),
                (ro - bd, d5),
                (ro - bd, 0.0),
                (ro - co, 0.0),
                (ro, co),
                (ro, w - co),
                (ro - co, w),
                (ro - bd, w),
                (ro - bd, w - d5),
                (ri + bd, w - d5),
                (ri + bd, w),
                (ri + ci, w),
                (ri, w - ci),
                (ri, ci),
            ])];
            revolve_profile(s, &outline, "new", body_name)?;
            // The machined recess between the land and the shoulder reads lighter than the rings.
            let _ = run(s, "appearance.assign", json!({"faces": [[ri + bd, 0.0, d5 / 2.0], [ro - bd, 0.0, d5 / 2.0]], "color": "#c4c7cc"}));
        }
        Shape::Rod { d, pitch, len, socket, foot } => {
            let r = d / 2.0;
            match foot {
                // Both ends need a crown's depth each; a pin too short for them is left square.
                Foot::Crowned { crown } if crown > 0.0 && crown < r && 2.0 * crown <= len => {
                    crowned_rod(s, d, len, crown, body_name)?;
                }
                Foot::Crowned { .. } => revolve_points(s, [(0.0, -len), (r, -len), (r, 0.0), (0.0, 0.0)], "new", body_name)?,
                Foot::Cone { flat, cup, chamfer } => {
                    // A cone from the shank down to a flat of `flat` across, or to the rim of a cup,
                    // then the socket end, as tall as the length allows: a short screw is blunter
                    // rather than crossed.
                    let c = chamfer.min(d / 4.0).max(0.0).min((len / 4.0).max(0.0));
                    let f = (flat / 2.0).max(0.0).min(r);
                    let cone = (r - f).min((len - c).max(0.0));
                    revolve_points(s, [(0.0, -len + cup), (f, -len), (r, -len + cone), (r, -c), (r - c, 0.0), (0.0, 0.0)], "new", body_name)?;
                }
                Foot::Dog { diameter, length, chamfer } => {
                    // The chamfer, the dog and the cone it rises out of all have to fit in `len`, so
                    // a short screw gets a shorter dog and a blunter cone rather than an outline that
                    // turns back on itself.
                    let c = chamfer.min(d / 4.0).max(0.0).min((len / 4.0).max(0.0));
                    let room = (len - c).max(0.0);
                    let want = (diameter / 2.0).max(0.0).min(r);
                    let need = (r - want).max(0.0);
                    let (dd, dl) = if need >= room { (r, room) } else { (want, length.max(0.0).min(room - need)) };
                    let mut pts = vec![(0.0, -len), (dd, -len)];
                    if dl > 0.0 {
                        pts.push((dd, -len + dl));
                    }
                    if dd < r {
                        pts.push((r, -len + dl + (r - dd)));
                    }
                    pts.extend([(r, -c), (r - c, 0.0), (0.0, 0.0)]);
                    revolve_points(s, pts, "new", body_name)?;
                }
                Foot::Flat { chamfer } => {
                    // Two chamfers on one rod: together they cannot take more than its length, so a
                    // rod too short for them gets smaller ones.
                    let c = chamfer.clamp(0.0, d / 4.0).min((len / 4.0).max(0.0));
                    revolve_points(s, [(0.0, -len), (r - c, -len), (r, -len + c), (r, -c), (r - c, 0.0), (0.0, 0.0)], "new", body_name)?;
                }
            }
            if let Some((af, t)) = socket {
                hex(s, af, 0.0, -t, "cut", None)?;
            }
            if let Some(p) = pitch {
                thread(s, mode, (d, p), Vec3::new(d / 2.0, 0.0, -len / 2.0), Vec3::new(d / 2.0, 0.0, -0.9 * len), None, true)?;
            }
        }
    }
    Ok(())
}

/// A family's standard lengths (mm), for the families that have one.
fn family_lengths(id: &str) -> Option<Vec<f64>> {
    match id {
        "socket_head_cap_screw" | "socket_head_cap_screw_hexalobular" | "button_head_cap_screw" | "countersunk_socket_screw" | "hex_bolt" => {
            Some(SCREW_LENGTHS.to_vec())
        }
        "pan_head_screw"
        | "pan_head_screw_hexalobular"
        | "countersunk_screw_hexalobular"
        | "set_screw"
        | "dowel_pin"
        | "set_screw_cone"
        | "set_screw_dog" => Some(LENGTHS.to_vec()),
        "shoulder_screw" => Some(SHOULDER_LENGTHS.to_vec()),
        "hex_bolt_gost" => Some(GOST_BOLT_LENGTHS.to_vec()),
        "socket_head_cap_screw_gost" => Some(GOST_SCREW_LENGTHS.to_vec()),
        "set_screw_gost" => Some(GOST_SET_SCREW_LENGTHS.to_vec()),
        "dowel_pin_gost" => Some(GOST_PIN_LENGTHS.to_vec()),
        "parallel_pin_unhardened" => Some(ISO_PIN_LENGTHS.to_vec()),
        _ if !inch_ladder(id).is_empty() => Some(inch_lengths(id)),
        "wood_screw" => Some(WOOD_SCREW_LENGTHS.to_vec()),
        _ => None,
    }
}

/// A family's sizes (mm), as `parts.library` lists them: one row per size, in the sizes its
/// own standard tables them in.
fn family_sizes(id: &str) -> Vec<Value> {
    match id {
        "socket_head_cap_screw" => SHCS.iter().map(|r| json!({"size": r.0, "d": metric(r.0).map(|m| m.0), "pitch": metric(r.0).map(|m| m.1), "head_diameter": r.1, "head_height": r.2, "socket": r.3, "socket_depth": r.4})).collect(),
        "button_head_cap_screw" => BHCS
            .iter()
            .map(|r| {
                let mut row = json!({"size": r.0, "d": metric(r.0).map(|m| m.0), "pitch": metric(r.0).map(|m| m.1), "head_diameter": r.1, "head_height": r.2, "socket": r.3, "socket_depth": r.4});
                if off_standard(id, r.0)
                    && let Some(m) = row.as_object_mut()
                {
                    m.insert("in_standard".into(), json!(false));
                }
                row
            })
            .collect(),
        "countersunk_socket_screw" => CSK.iter().map(|r| json!({"size": r.0, "d": metric(r.0).map(|m| m.0), "pitch": metric(r.0).map(|m| m.1), "head_diameter": r.1, "head_height": r.2, "socket": r.3, "socket_depth": r.4})).collect(),
        "pan_head_screw" => PAN
            .iter()
            .map(|r| json!({"size": r.0, "d": metric(r.0).map(|m| m.0), "pitch": metric(r.0).map(|m| m.1), "head_diameter": r.1, "head_height": r.2, "crown_radius": r.3, "recess": r.4, "recess_depth": r.5}))
            .collect(),
        "socket_head_cap_screw_hexalobular" | "countersunk_screw_hexalobular" => {
            let table = if id == "countersunk_screw_hexalobular" { TORX_CSK } else { TORX_CAP };
            table
                .iter()
                .map(|r| json!({"size": r.0, "d": metric(r.0).map(|m| m.0), "pitch": metric(r.0).map(|m| m.1), "head_diameter": r.1, "head_height": r.2, "drive": format!("T{}", r.3), "socket_depth": r.4}))
                .collect()
        }
        "pan_head_screw_hexalobular" => TORX_PAN
            .iter()
            .map(|r| json!({"size": r.0, "d": metric(r.0).map(|m| m.0), "pitch": metric(r.0).map(|m| m.1), "head_diameter": r.1, "head_height": r.2, "crown_radius": r.3, "drive": format!("T{}", r.4), "socket_depth": r.5}))
            .collect(),
        "hex_bolt" => HEX_BOLT.iter().map(|r| json!({"size": r.0, "d": metric(r.0).map(|m| m.0), "pitch": metric(r.0).map(|m| m.1), "across_flats": r.1, "head_height": r.2})).collect(),
        "hex_nut" => HEX_NUT.iter().map(|r| json!({"size": r.0, "d": metric(r.0).map(|m| m.0), "pitch": metric(r.0).map(|m| m.1), "across_flats": r.1, "height": r.2})).collect(),
        "hex_nut_flange" => FLANGE_NUT
            .iter()
            .map(|r| {
                let (d, pitch) = metric(r.0).unzip();
                json!({"size": r.0, "d": d, "pitch": pitch, "across_flats": r.1, "height": r.2, "flange_diameter": r.3, "flange_thickness": r.4})
            })
            .collect(),
        "hex_nut_thin" => ISO_THIN_NUT.iter().map(|r| json!({"size": r.0, "d": metric(r.0).map(|m| m.0), "pitch": metric(r.0).map(|m| m.1), "across_flats": r.1, "height": r.2})).collect(),
        "coupling_nut" => COUPLING_NUT.iter().map(|r| json!({"size": r.0, "d": metric(r.0).map(|m| m.0), "pitch": metric(r.0).map(|m| m.1), "across_flats": r.1, "height": r.2})).collect(),
        "washer" => WASHER.iter().map(|r| json!({"size": r.0, "inner": r.1, "outer": r.2, "thickness": r.3})).collect(),
        "washer_narrow" => NARROW_WASHER.iter().map(|r| json!({"size": r.0, "inner": r.1, "outer": r.2, "thickness": r.3})).collect(),
        "washer_large" | "washer_extra_large" => {
            let table = if id == "washer_large" { LARGE_WASHER } else { EXTRA_LARGE_WASHER };
            table.iter().map(|r| json!({"size": r.0, "inner": r.1, "outer": r.2, "thickness": r.3})).collect()
        }
        "set_screw" => SET_SCREW.iter().map(|r| json!({"size": r.0, "d": metric(r.0).map(|m| m.0), "pitch": metric(r.0).map(|m| m.1), "socket": r.1, "socket_depth": r.2})).collect(),
        "dowel_pin" => DOWEL
            .iter()
            .map(|(d, crown)| json!({"size": format!("{d}"), "d": d, "max_round_length": crown}))
            .collect(),
        "parallel_pin_unhardened" => ISO_PIN
            .iter()
            .map(|(d, crown)| json!({"size": format!("{d}"), "d": d, "max_round_length": crown}))
            .collect(),
        "bearing" => BEARINGS
            .iter()
            .map(|r| json!({"size": r.0, "bore": r.1, "outer": r.2, "width": r.3, "od_chamfer": r.4, "id_chamfer": r.5, "boundary": r.6}))
            .collect(),
        "hex_bolt_gost" => GOST_HEX.iter().filter_map(|r| r.2.map(|k| json!({"size": r.0, "d": metric(r.0).map(|m| m.0), "pitch": metric(r.0).map(|m| m.1), "across_flats": r.1, "head_height": k}))).collect(),
        "socket_head_cap_screw_gost" => GOST_SHCS.iter().map(|r| json!({"size": r.0, "d": metric(r.0).map(|m| m.0), "pitch": metric(r.0).map(|m| m.1), "head_diameter": r.1, "head_height": r.2, "socket": r.3, "socket_depth": r.4})).collect(),
        "set_screw_gost" => GOST_SET_SCREW.iter().map(|r| json!({"size": r.0, "d": metric(r.0).map(|m| m.0), "pitch": metric(r.0).map(|m| m.1), "socket": r.1, "socket_depth": r.2})).collect(),
        "spring_washer" => SPRING_WASHER
            .iter()
            .map(|r| json!({"size": r.0, "inner": r.1, "outer": r.2, "width": r.3, "thickness": r.4, "free_height": r.5}))
            .collect(),
        "shoulder_screw" => SHOULDER
            .iter()
            .map(|r| json!({"size": format!("{}", r.shoulder), "shoulder": r.shoulder, "thread": r.thread, "thread_length": r.thread_length, "default_length": first_length(&SHOULDER_LENGTHS, 2.5 * r.shoulder), "head_diameter": r.head_diameter, "head_height": r.head_height, "socket": r.socket, "socket_depth": r.socket_depth}))
            .collect(),
        "set_screw_cone" => SET_SCREW_CONE
            .iter()
            .map(|r| json!({"size": r.0, "d": metric(r.0).map(|m| m.0), "pitch": metric(r.0).map(|m| m.1), "socket": r.1, "socket_depth": r.2, "point_flat_diameter": r.3}))
            .collect(),
        "set_screw_dog" => SET_SCREW_DOG
            .iter()
            .map(|r| json!({"size": r.0, "d": metric(r.0).map(|m| m.0), "pitch": metric(r.0).map(|m| m.1), "socket": r.1, "socket_depth": r.2, "dog_diameter": r.3, "dog_length": r.4}))
            .collect(),
        "hex_nut_gost" => GOST_HEX.iter().map(|r| json!({"size": r.0, "d": metric(r.0).map(|m| m.0), "pitch": metric(r.0).map(|m| m.1), "across_flats": r.1, "height": r.3})).collect(),
        "hex_nut_thin_gost" => GOST_THIN_NUT.iter().map(|r| json!({"size": r.0, "d": metric(r.0).map(|m| m.0), "pitch": metric(r.0).map(|m| m.1), "across_flats": r.1, "height": r.2})).collect(),
        "washer_gost" | "washer_large_gost" => {
            let table = if id == "washer_gost" { GOST_WASHER } else { GOST_LARGE_WASHER };
            table.iter().map(|r| json!({"size": r.0, "inner": r.1, "outer": r.2, "thickness": r.3})).collect()
        }
        "dowel_pin_gost" => GOST_PIN
            .iter()
            .map(|(d, crown)| json!({"size": format!("{d}"), "d": d, "max_round_length": crown}))
            .collect(),
        "hex_cap_screw_inch" => {
            let threads = unified_threads();
            INCH_HEX_CAP
                .iter()
                .flat_map(|r| unified_sizes(&threads, r.0).map(move |t| json!({"size": t.0, "d": t.2, "pitch": t.3, "across_flats": r.1 * INCH, "head_height": r.2 * INCH})))
                .collect()
        }
        "hex_nut_inch" => {
            let threads = unified_threads();
            INCH_HEX_NUT
                .iter()
                .flat_map(|r| unified_sizes(&threads, r.0).map(move |t| json!({"size": t.0, "d": t.2, "pitch": t.3, "across_flats": r.1 * INCH, "height": r.2 * INCH})))
                .collect()
        }
        "socket_head_cap_screw_inch" | "button_head_cap_screw_inch" | "countersunk_socket_screw_inch" => {
            let threads = unified_threads();
            let rows: Vec<(&str, f64, Option<f64>, f64, f64)> = match id {
                "socket_head_cap_screw_inch" => INCH_SHCS.iter().map(|r| (r.0, r.1, None, r.2, r.3)).collect(),
                "button_head_cap_screw_inch" => INCH_BHCS.iter().map(|r| (r.0, r.1, Some(r.2), r.3, r.4)).collect(),
                _ => INCH_CSK.iter().map(|r| (r.0, r.1, None, r.2, r.3)).collect(),
            };
            let mut sizes = Vec::new();
            for (nominal, a, h, j, t) in rows {
                for (size, _, d, pitch) in unified_sizes(&threads, nominal) {
                    let k = match h {
                        Some(h) => h * INCH,
                        None if id == "countersunk_socket_screw_inch" => inch_countersunk_height(a * INCH, *d),
                        None => *d,
                    };
                    sizes.push(json!({"size": size, "d": d, "pitch": pitch, "head_diameter": a * INCH, "head_height": k, "socket": j * INCH, "socket_depth": t * INCH}));
                }
            }
            sizes
        }
        "set_screw_cup_inch" => {
            let threads = unified_threads();
            INCH_SET_SCREW
                .iter()
                .flat_map(|r| unified_sizes(&threads, r.0).map(move |t| json!({"size": t.0, "d": t.2, "pitch": t.3, "socket": r.1 * INCH, "socket_depth": r.2 * INCH, "point_flat_diameter": r.3 * INCH})))
                .collect()
        }
        "machine_screw_nut_inch" => {
            let threads = unified_threads();
            INCH_MACHINE_NUT
                .iter()
                .flat_map(|r| unified_sizes(&threads, r.0).map(move |t| json!({"size": t.0, "d": t.2, "pitch": t.3, "across_flats": r.1 * INCH, "height": r.2 * INCH})))
                .collect()
        }
        "lock_washer_inch" => INCH_LOCK_WASHER
            .iter()
            .map(|r| json!({"size": r.0, "inner": r.1 * INCH, "outer": r.2 * INCH, "width": r.3 * INCH, "thickness": r.4 * INCH, "free_height": 2.0 * r.4 * INCH}))
            .collect(),
        "washer_sae" | "washer_uss" => {
            let table = if id == "washer_sae" { &WASHER_SAE } else { &WASHER_USS };
            table.iter().map(|r| json!({"size": r.0, "inner": r.1 * INCH, "outer": r.2 * INCH, "thickness": r.3 * INCH})).collect()
        }
        "wood_screw" => WOOD_SCREW.iter().map(|r| json!({"size": r.0, "d": r.1, "head_diameter": r.2, "head_height": r.3})).collect(),
        "tee_nut" => TEE_NUT
            .iter()
            .map(|r| json!({"size": r.0, "d": metric(r.0).map(|m| m.0), "pitch": metric(r.0).map(|m| m.1), "barrel_diameter": r.1, "flange_diameter": r.2, "flange_thickness": r.3, "lengths": r.4}))
            .collect(),
        _ => Vec::new(),
    }
}

/// `parts.library`: the families, or with `family` one family's sizes (the rows of its table, in
/// mm) and its standard lengths.
fn library(_s: &mut Session, p: &Value) -> Result<Value> {
    let fam = |id: &str| -> PartFamily {
        let mut sizes = family_sizes(id);
        let (_, name, standard) = FAMILIES.iter().find(|f| f.0 == id).copied().unwrap_or(("", "", ""));
        let lengths = family_lengths(id);
        if lengths.is_some() {
            for row in &mut sizes {
                let Some(size) = row.get("size").and_then(Value::as_str).map(str::to_string) else { continue };
                let Some(l) = shape(id, &size, None).ok().as_ref().and_then(shape_len) else { continue };
                if let Value::Object(m) = row {
                    m.insert("default_length".into(), json!(l));
                }
            }
        }
        for row in &mut sizes {
            let fine = row.get("size").and_then(Value::as_str).map_or(&[][..], |size| fine_pitches(id, size));
            if !fine.is_empty()
                && let Value::Object(m) = row
            {
                m.insert("fine_pitches".into(), json!(fine));
            }
        }
        if let Some(opens) = default_size(id) {
            for row in &mut sizes {
                if row.get("size").and_then(Value::as_str) == Some(opens)
                    && let Value::Object(m) = row
                {
                    m.insert("default_size".into(), json!(true));
                }
            }
        }
        let system = if is_inch(id) { "inch" } else { "metric" };
        let threads = threaded(id).then(|| [ThreadMode::Cosmetic, ThreadMode::Modeled].map(|m| m.id().to_string()).to_vec());
        let materials = (!materials(id).is_empty()).then(|| materials(id).iter().map(|m| (*m).to_string()).collect());
        PartFamily { family: id.into(), name: name.into(), standard: standard.into(), system: system.into(), sizes, lengths, threads, materials }
    };
    match str_(p, "family") {
        Some(f) if FAMILIES.iter().any(|x| x.0 == canonical_family(f)) => {
            reply("parts.library", PartsLibrary { families: None, family: Some(fam(&canonical_family(f))), param_warnings: Vec::new() })
        }
        Some(f) => Err(bad("parts.library", format!("unknown part family `{f}`"))),
        None => reply(
            "parts.library",
            PartsLibrary { families: Some(FAMILIES.iter().map(|f| fam(f.0)).collect()), family: None, param_warnings: Vec::new() },
        ),
    }
}

fn reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

fn part_name(family: &str, size: &str, sh: &Shape) -> String {
    match sh {
        Shape::Screw { len, .. } | Shape::Rod { len, .. } | Shape::Shoulder { len, .. } => {
            format!("{} {}", label(family), size_with_length(family, size, *len))
        }
        Shape::TeeNut { h, .. } => format!("{} {}", label(family), size_with_length(family, size, *h)),
        _ => format!("{} {size}", label(family)),
    }
}

/// A standard part's part number and description: its standard and size (`ISO 4762 M6x20`,
/// `GOST 7798-70 M12x60`, `ASME B18.2.1 1/2-13 UNC x 2`, an inch washer with its series: `ANSI B18.22.1 1/2 N`), or a
/// bearing's designation, and the family's name with the size. A hex bolt is ISO 4017 (threaded to
/// the head) unless its modelled thread leaves a plain shank under the head: that one is ISO 4014.
/// With a fine pitch they are ISO 8676 and ISO 8765, a cap screw ISO 12474 and a nut ISO 8673.
fn identity(family: &str, size: &str, sh: &Shape, mode: ThreadMode) -> (String, String) {
    let off_standard = off_standard(family, size);
    let fine = part_thread(family, size).is_some_and(|t| t.fine);
    let size = match sh {
        Shape::Screw { len, .. } | Shape::Rod { len, .. } | Shape::Shoulder { len, .. } => size_with_length(family, size, *len),
        Shape::TeeNut { h, .. } => size_with_length(family, size, *h),
        _ => size.to_string(),
    };
    let plain_shank =
        mode == ThreadMode::Modeled && matches!(*sh, Shape::Screw { d, pitch: Some(p), len, .. } if thread_length(family, d, p, len).is_some());
    let standard = match family {
        "hex_bolt" if fine && plain_shank => "ISO 8765",
        "hex_bolt" if fine => "ISO 8676",
        "socket_head_cap_screw" if fine => "ISO 12474",
        "hex_nut" if fine => "ISO 8673",
        "hex_bolt" if plain_shank => "ISO 4014",
        "socket_head_cap_screw" => "ISO 4762",
        "button_head_cap_screw" => "ISO 7380-1",
        "countersunk_socket_screw" => "ISO 10642",
        "pan_head_screw" => "ISO 7045",
        "socket_head_cap_screw_hexalobular" => "ISO 14579",
        "pan_head_screw_hexalobular" => "ISO 14583",
        "countersunk_screw_hexalobular" => "ISO 14581",
        "hex_bolt" => "ISO 4017",
        "hex_nut" => "ISO 4032",
        "hex_nut_thin" => "ISO 4035",
        "coupling_nut" => "DIN 6334",
        "hex_nut_flange" => "ISO 4161",
        "washer" => "ISO 7089",
        "washer_narrow" => "ISO 7092",
        "washer_large" => "ISO 7093-1",
        "washer_extra_large" => "ISO 7094",
        "set_screw" => "ISO 4026",
        "dowel_pin" => "ISO 8734",
        "parallel_pin_unhardened" => "ISO 2338",
        "hex_bolt_gost" => "GOST 7798-70",
        "socket_head_cap_screw_gost" => "GOST 11738-84",
        "set_screw_gost" => "GOST 11074-93",
        "shoulder_screw" => "ISO 7379 (similar to)",
        "spring_washer" => "DIN 127",
        "set_screw_cone" => "ISO 4027",
        "set_screw_dog" => "ISO 4028",
        "hex_nut_gost" => "GOST 5915-70",
        "hex_nut_thin_gost" => "GOST 5916-70",
        "washer_gost" => "GOST 11371-78",
        "washer_large_gost" => "GOST 6958-78",
        "dowel_pin_gost" => "GOST 3128-70",
        "hex_cap_screw_inch" => "ASME B18.2.1",
        "socket_head_cap_screw_inch" | "button_head_cap_screw_inch" | "countersunk_socket_screw_inch" | "set_screw_cup_inch" => "ASME B18.3",
        "hex_nut_inch" | "machine_screw_nut_inch" => "ASME B18.2.2",
        "lock_washer_inch" => "ASME B18.21.1",
        "washer_sae" | "washer_uss" => "ANSI B18.22.1",
        "wood_screw" => "DIN 7997",
        "tee_nut" => "DIN 1624",
        _ => "",
    };
    let series = match family {
        "washer_sae" => " N",
        "washer_uss" => " W",
        // One standard has the four screws, and the parts list counts what shares a number as one part.
        "socket_head_cap_screw_inch" => " SHCS",
        "button_head_cap_screw_inch" => " BHCS",
        "countersunk_socket_screw_inch" => " FHCS",
        "set_screw_cup_inch" => " SSS",
        _ => "",
    };
    let name = FAMILIES.iter().find(|f| f.0 == family).map_or("Part", |f| f.1);
    let part_number = if standard.is_empty() || off_standard { size.clone() } else { format!("{standard} {size}{series}") };
    (part_number, format!("{name} {size}"))
}

/// Give a standard part its part number and description; a field someone changed since the last
/// size (`was`) is theirs and stays.
fn set_identity(s: &mut Session, comp: u64, now: (String, String), was: Option<(String, String)>) {
    use solidcraft_doc::metadata::{DESCRIPTION, Owner, PART_NUMBER};
    let Some(c) = s.doc.components.iter().find(|c| c.id == comp) else { return };
    let mut m = c.metadata.clone();
    for (k, new, old) in [(PART_NUMBER, now.0, was.as_ref().map(|w| w.0.as_str())), (DESCRIPTION, now.1, was.as_ref().map(|w| w.1.as_str()))] {
        if m.text(k).is_none_or(|cur| Some(cur) == old) {
            let _ = m.set(Owner::Component, k, Value::String(new));
        }
    }
    if m != c.metadata
        && let Some(c) = s.doc_mut().components.iter_mut().find(|c| c.id == comp)
    {
        c.metadata = m;
    }
}

/// The short label a family's parts are named with: `SHCS` in `SHCS M6x20`, `CSK` in `CSK M6x20`.
fn label(family: &str) -> &'static str {
    match family {
        "socket_head_cap_screw" | "socket_head_cap_screw_gost" | "socket_head_cap_screw_inch" => "SHCS",
        "button_head_cap_screw" | "button_head_cap_screw_inch" => "BHCS",
        "countersunk_socket_screw" | "countersunk_socket_screw_inch" => "CSK",
        "pan_head_screw" => "Pan Head",
        "socket_head_cap_screw_hexalobular" => "Torx SHCS",
        "pan_head_screw_hexalobular" => "Torx Pan Head",
        "countersunk_screw_hexalobular" => "Torx CSK",
        "hex_bolt" | "hex_bolt_gost" => "Hex Bolt",
        "hex_nut" | "hex_nut_gost" => "Hex Nut",
        "washer" | "washer_gost" => "Washer",
        "shoulder_screw" => "Shoulder Screw",
        "spring_washer" => "Spring Washer",
        "set_screw" | "set_screw_gost" | "set_screw_cone" | "set_screw_dog" | "set_screw_cup_inch" => "Set Screw",
        "dowel_pin" | "dowel_pin_gost" | "parallel_pin_unhardened" => "Dowel Pin",
        "hex_nut_thin" | "hex_nut_thin_gost" => "Thin Hex Nut",
        "coupling_nut" => "Coupling Nut",
        "hex_nut_flange" => "Flange Nut",
        "washer_large" | "washer_large_gost" => "Large Washer",
        "washer_extra_large" => "Extra Large Washer",
        "washer_narrow" => "Narrow Washer",
        "hex_cap_screw_inch" => "Hex Cap Screw",
        "hex_nut_inch" => "Hex Nut",
        "washer_sae" => "SAE Washer",
        "machine_screw_nut_inch" => "Machine Screw Nut",
        "washer_uss" => "USS Washer",
        "lock_washer_inch" => "Lock Washer",
        "wood_screw" => "Wood Screw",
        "tee_nut" => "Tee Nut",
        _ => "Bearing",
    }
}

/// How near a hole must be to a size's own drill to be that size's tapped hole: the standards'
/// drill tables the thread service holds (ISO 2306 drills M8 at 6.8, where `d - pitch` reads 6.75),
/// and a drilled hole is modelled at the drill's own diameter.
const HOLE_MM: f64 = 0.03;

/// How near a hole must be to the bare bore the app cuts a modelled thread at, its thread's basic
/// minor diameter (M8: 6.647): that bore is cut at exactly it, and the nearest a standard clearance
/// hole comes to a larger size's bare bore is 0.02 mm (ISO 273's 8.4 mm hole for M8 beside M10's
/// 8.376), so it is held tighter than a drill.
const BORE_MM: f64 = 0.005;

/// The size a hole `hole` mm across was made for, out of a family's own sizes: the screw the hole's
/// own feature names (`thread`: the thread it taps, or the bolt a clearance hole was made for,
/// whatever allowance widened it, #36051), else the thread the thread service makes its drill of,
/// from the standards' drill tables (ISO 2306 drills M8 at 6.8, not at `d - pitch`, 6.75) — else
/// the largest size that goes through it as a clearance hole. A family with no
/// thread goes into its hole instead, so a Ø4 hole takes the Ø4 dowel, and so does a tee nut's
/// barrel: its hole is the barrel's, not its thread's. `None` for a family with no diameter to go
/// in a hole with (a washer, a bearing), and for a hole no size fits.
fn size_in_hole(family: &str, hole: f64, screw: Option<(&thread_forms::ScrewThread, bool)>) -> Option<String> {
    let rows = family_sizes(family);
    let barrel = family == "tee_nut";
    let diameter = |row: &Value| row.get(if barrel { "barrel_diameter" } else { "d" }).and_then(Value::as_f64);
    let name = |row: &Value| row.get("size").and_then(Value::as_str).map(str::to_string);
    let near = |a: Option<f64>, b: f64| a.is_some_and(|a| (a - b).abs() <= 1e-6);
    let of_diameter = |t: &thread_forms::ScrewThread| rows.iter().find(|row| near(diameter(row), t.major_diameter)).and_then(name);
    // The thread the hole's own feature taps is what it is tapped with, whatever drill it came out
    // at (a reamed or class-tuned bore is off the standard drill): a part with a thread of its own
    // takes the size of that thread, its pitch too (1/4-28 UNF, not 1/4-20 UNC), or none; one
    // without takes the size of its diameter. The bolt a clearance hole was made for (#36051,
    // `tapped` false) sizes a part with a thread of its own, of any standard, by its diameter.
    match screw {
        Some((thread, true)) if screws_into(family) => return of_thread(family, thread),
        Some((thread, true)) => {
            if let Some(size) = of_diameter(thread) {
                return Some(size);
            }
        }
        Some((thread, false)) if screws_into(family) => {
            if let Some(size) = of_diameter(thread) {
                return Some(size);
            }
        }
        _ => {}
    }
    if !(hole.is_finite() && hole > 0.0) {
        return None;
    }
    // The thread the hole is the drill or the bare bore of, by the thread service's own figures for
    // the sizes this family comes in: the standards' drill tables, or the diameter a modelled
    // thread is cut at.
    if threaded(family) && !barrel {
        let tapped = rows.iter().find(|row| {
            let Some(thread) = row.get("size").and_then(Value::as_str).and_then(|size| solidcraft_doc::read_thread(size).ok()) else {
                return false;
            };
            let Ok((bore, drill)) = thread.drill_range(None) else { return false };
            (hole - drill).abs() <= HOLE_MM || (hole - bore).abs() <= BORE_MM
        });
        if let Some(size) = tapped.and_then(name) {
            return Some(size);
        }
    }
    // Nothing is tapped for it: the largest size that goes through the hole with clearance, or
    // into it where the part has no thread of its own.
    let reach = if threaded(family) && !barrel { hole - HOLE_MM } else { hole + HOLE_MM };
    rows.iter()
        .filter(|row| diameter(row).is_some_and(|d| d <= reach))
        .max_by(|a, b| diameter(a).unwrap_or(0.0).total_cmp(&diameter(b).unwrap_or(0.0)))
        .and_then(name)
}

/// Whether `family`'s sizes are threads (they have a pitch), a tee nut's barrel aside: a tapped
/// hole sizes them by its thread, diameter and pitch.
fn screws_into(family: &str) -> bool {
    family != "tee_nut" && family_sizes(family).iter().any(|row| row.get("pitch").is_some())
}

/// The size of `family` (one that [`screws_into`] a thread) with tapped hole `thread`'s diameter
/// and pitch (#36051): 1/4-28 UNF, not 1/4-20 UNC. None where the family has no such thread.
fn of_thread(family: &str, thread: &thread_forms::ScrewThread) -> Option<String> {
    let near = |a: Option<f64>, b: f64| a.is_some_and(|a| (a - b).abs() <= 1e-6);
    family_sizes(family)
        .iter()
        .find(|row| near(row.get("d").and_then(Value::as_f64), thread.major_diameter) && near(row.get("pitch").and_then(Value::as_f64), thread.pitch))
        .and_then(|row| row.get("size").and_then(Value::as_str).map(str::to_string))
}

/// The screw the hole feature that made the picked wall was made for, when one did, and whether it
/// taps the hole: the thread it taps (the size the wall was made for, whatever drill it came out
/// at), or a clearance hole's bolt (#36051) while the hole is ISO 273's for it, whatever allowance
/// widened it. Read from the wall's face
/// name, which names the feature that made it, the way `inspect.holes` reads a hole's thread.
fn picked_screw(s: &Session, body: &str, pick: &BorePick) -> Option<(thread_forms::ScrewThread, bool)> {
    let world = s.world_state().ok()?;
    let (wall, face) = picked_wall(world.body(body)?, pick, true)?;
    face_screw(s, body, face, 2.0 * wall.radius)
}

/// [`picked_screw`] of face `face` of placed body `body`, a wall `wall` mm across.
fn face_screw(s: &Session, body: &str, face: usize, wall: f64) -> Option<(thread_forms::ScrewThread, bool)> {
    let st = s.model.state();
    let placed = s.placed_document();
    let placements = placed.body_frames_with_source(&st);
    let (_, source, _, _, _) = placements.iter().find(|(name, ..)| name == body)?;
    let source_body = st.body(source)?;
    let raw = solidcraft_doc::naming::face_names(source_body).get(face).filter(|n| !n.is_empty()).cloned()?;
    let name = solidcraft_doc::persistent_name::FaceName::parse(&raw).ok()?;
    let feature = s.doc.feature(name.made_by().or_else(|| name.feature())?.0)?;
    let vals = s.doc.param_values().0;
    // Only while the wall is the one the feature cut there, as wide as it cut it: a bore face as
    // its bore (or a modelled thread's wall), a counterbore's or countersink's as that recess, the
    // allowance included, and a face whose name doesn't say its part as any of them. One resized
    // later (a Scale) is sized by its wall, as any plain hole is.
    let as_cut = |wall: f64| {
        let Some(drilled) = s.doc.hole_drilled_with(feature, &vals) else { return false };
        match hole_face_part(&raw, feature.id) {
            Some(HoleFacePart::Bore) => drilled.is_bore(wall),
            Some(HoleFacePart::Recess { far }) => drilled.is_recess(wall, far),
            None => drilled.is_bore(wall) || drilled.is_recess(wall, false) || drilled.is_recess(wall, true),
        }
    };
    match &feature.kind {
        solidcraft_doc::FeatureKind::Hole { thread: Some(taps), .. } => {
            as_cut(wall).then_some(())?;
            solidcraft_doc::read_thread(&s.doc.eval_thread_designation(taps, &vals)).ok().map(|t| (t, true))
        }
        // Only while the hole is the table's for its bolt and fit, and the wall is as the feature
        // cut it: one drilled at a diameter of its own, or resized later, is sized by its wall.
        solidcraft_doc::FeatureKind::Hole { thread: None, clearance: Some(_), .. } => {
            as_cut(wall).then_some(())?;
            solidcraft_doc::read_thread(&s.doc.hole_table_bolt(feature, &vals)?).ok().map(|t| (t, false))
        }
        _ => None,
    }
}

/// The part of a hole's tool that cut a face: its bore, or its counterbore or countersink.
#[derive(Clone, Copy, Debug, PartialEq)]
enum HoleFacePart {
    Bore,
    Recess { far: bool },
}

/// The part of hole feature `id`'s tool a face of it is from, by its name (`F7:bore:…`,
/// `F7:point:3:cbore:…`, `F7:far_csink:…@F9.2#1`), as drawings read it. None for a face not named
/// by that feature's tool.
fn hole_face_part(name: &str, id: u64) -> Option<HoleFacePart> {
    let role = name.strip_prefix(format!("F{id}:").as_str())?;
    let head = role.split_once('@').map_or(role, |(head, _)| head);
    let part = ["point:", "point-digest:"]
        .into_iter()
        .find_map(|tag| head.strip_prefix(tag).and_then(|rest| rest.split_once(':')).map(|(_, part)| part))
        .unwrap_or(head);
    if part.starts_with("bore:") {
        Some(HoleFacePart::Bore)
    } else if part.starts_with("cbore:") || part.starts_with("csink:") {
        Some(HoleFacePart::Recess { far: false })
    } else if part.starts_with("far_cbore:") || part.starts_with("far_csink:") {
        Some(HoleFacePart::Recess { far: true })
    } else {
        None
    }
}

/// The screw ([`face_screw`]) at the hole wall `hole_wall_in` resolved for `at`: its face where it
/// knows it, else the face of a placed body that the wall's point lies on, with the wall's radius,
/// also one a modelled thread's groove cuts through, which has no two round rims.
fn screw_at(s: &Session, wall: &HoleWall) -> Option<(thread_forms::ScrewThread, bool)> {
    let world = s.world_state().ok()?;
    if let Some((body, face)) = wall.face {
        return face_screw(s, &world.bodies.get(body)?.name, face, 2.0 * wall.radius);
    }
    world.bodies.iter().filter(|b| !b.body.is_mesh()).find_map(|b| {
        let tol = b.display_tol().max(1e-3);
        let faces = b.body.faces_within(wall.at, tol).ok()?;
        faces.into_iter().find_map(|(face, _)| {
            let c = solidcraft_kernel::cylinder_face(&b.body, face)?;
            ((c.radius - wall.radius).abs() <= tol).then_some(())?;
            face_screw(s, &b.name, face, 2.0 * wall.radius)
        })
    })
}

/// The size the first picked hole was made for, for a `parts.insert` given no `size`: what the
/// hole's own thread feature names, else the thread its drill is, else what it clears.
fn first_hole_size(s: &Session, family: &str, p: &Value, cmd: &str) -> Result<String> {
    let none = || bad(cmd, "`size` is required: give one, or pick a hole with `at` or `picks`");
    let (hole, thread) = if p.get("picks").is_some_and(|v| !v.is_null()) {
        let pick = structured_picks(p, cmd)?.into_iter().next().ok_or_else(none)?;
        let world = s.world_state()?;
        let body = world.body(&pick.body).ok_or_else(|| bad(cmd, format!("no body `{}`", pick.body)))?;
        let (wall, _) = picked_wall(body, &pick, true).ok_or_else(|| bad(cmd, "pick 1 must be on a hole's wall or rim: give `size`"))?;
        (2.0 * wall.radius, picked_screw(s, &pick.body, &pick))
    } else if p.get("at").is_some_and(|v| !v.is_null()) {
        let at = hole_picks(p, cmd)?.first().copied().ok_or_else(none)?;
        let scene = hole_scene(s);
        let found = match countersink_wall_in(scene.as_ref(), at) {
            Ok(Some(found)) => Some(found),
            _ => match hole_wall_in(scene.as_ref(), at)? {
                Some(found) => Some(found),
                // The centre of a hole that something stands in, as `insert` seats the part there.
                None if super::joints::placement_at(s, at).is_some_and(|path| outward_normal(s, &path, at).is_none()) => {
                    hole_centred_at(scene.as_ref(), at)?
                }
                None => None,
            },
        };
        let (wall, _) = found.ok_or_else(|| bad(cmd, "the point at `at` is on no hole: give `size`"))?;
        // By `at` a tapped hole sizes a part without a thread of its own by its diameter, as before.
        (2.0 * wall.radius, screw_at(s, &wall).filter(|t| !t.1 || screws_into(family)))
    } else {
        return Err(none());
    };
    if let Some((thread, true)) = &thread
        && screws_into(family)
        && of_thread(family, thread).is_none()
    {
        return Err(untabled(cmd, family, thread));
    }
    size_in_hole(family, hole, thread.as_ref().map(|t| (&t.0, t.1)))
        .ok_or_else(|| bad(cmd, format!("no {family} size fits a {hole:.2} mm hole: give `size`")))
}

/// The refusal for a hole tapped with a thread no size of `family` has (#36051).
fn untabled(cmd: &str, family: &str, thread: &thread_forms::ScrewThread) -> crate::EngineError {
    // A fine pitch the family has is asked for by name: a hole on its own picks a coarse size.
    if let Some(size) = part_thread(family, &thread.designation).filter(|t| t.fine && thread.starts == 1 && !thread.left_hand).map(|t| t.size) {
        return bad(cmd, format!("the hole is tapped {size}: give `size` \"{size}\" for a {family} with that fine pitch"));
    }
    bad(cmd, format!("the hole is tapped {}, which no {family} size has: give `size`", thread.designation))
}

/// `parts.hole_size`: the size the hole a pick names was made for, in one family — the rule
/// `parts.insert` itself uses, so a dialog shows the part a script would insert.
fn hole_size(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parts.hole_size";
    let args: PartsHoleSizeParams = crate::schema::read(cmd, p)?;
    if args.picks.is_empty() || args.picks.len() > MAX_HOLES {
        return Err(bad(cmd, "`picks` takes 1 to 1000 bore wall or rim picks"));
    }
    let pick = &args.picks[0];
    let family = canonical_family(&args.family);
    let world = s.world_state()?;
    let body = world.body(&pick.body).ok_or_else(|| bad(cmd, format!("no body `{}`", pick.body)))?;
    let (wall, _) = picked_wall(body, pick, true).ok_or_else(|| bad(cmd, "the pick must be on a hole's wall or rim"))?;
    let hole = 2.0 * wall.radius;
    let screw = picked_screw(s, &pick.body, pick);
    let answer = PartsHoleSize {
        diameter: (hole.is_finite() && hole > 0.0).then_some(hole),
        size: size_in_hole(&family, hole, screw.as_ref().map(|t| (&t.0, t.1))),
        // The thread a hole is tapped with; a clearance hole's bolt is none.
        thread: screw.filter(|t| t.1).map(|t| t.0.designation),
        param_warnings: Vec::new(),
    };
    reply(cmd, answer)
}

fn length_param(p: &Value, cmd: &str) -> Result<Option<f64>> {
    match p.get("length") {
        None | Some(Value::Null) => Ok(None),
        Some(_) => {
            let l = num(p, "length").filter(|l| l.is_finite() && *l > 0.0 && *l <= 2000.0).ok_or_else(|| bad(cmd, "`length` must be 0…2000 mm"))?;
            Ok(Some(l))
        }
    }
}

/// Building the part and seating it runs many feature and joint commands: as in
/// [`resize_atomic`], they run on a scratch session and the insert is one undo step.
fn insert_atomic(s: &mut Session, p: &Value) -> Result<Value> {
    if str_(p, "family").is_some_and(|f| weld_on::kind(f).is_some()) {
        return Err(bad("parts.insert", "a weld-on part is placed with its weld: use weld.part.place"));
    }
    let mut computed = s.scratch();
    let result = insert(&mut computed, p)?;
    computed.undo.clear();
    computed.active_component = s.active_component;
    computed.active_occurrence_path = s.active_occurrence_path.clone();
    computed.active_sketch = s.active_sketch.filter(|id| computed.doc.feature(*id).is_some());
    computed.sketching_view = computed.active_sketch.and(s.sketching_view);
    s.accept_computed(computed)?;
    Ok(result)
}

/// `parts.insert`: build the part as its own component, then seat it with a rigid joint at each
/// hole picked in `at`, or place it at `point`, or once at each free pose in `placements`, or leave
/// it at the origin; inside `parent` when one is given.
pub(super) fn insert(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parts.insert (Insert Fastener)";
    let family = canonical_family(str_(p, "family").ok_or_else(|| bad(cmd, "`family` is required (parts.library)"))?);
    // The size as the call gives it, or — given none — the one the first picked hole was made for
    // (#27506), so a script and the dialog find the same part in it.
    let typed = typed_param(p, cmd)?.unwrap_or_default();
    let size = match p.get("size") {
        Some(Value::String(size)) => canonical_size(&family, size),
        Some(Value::Null) | None if !typed.is_empty() => "typed".to_string(),
        Some(Value::Null) | None if weld_on::kind(&family).is_some() => return Err(bad(cmd, "`size` or `typed` is required")),
        Some(Value::Null) | None => first_hole_size(s, &family, p, cmd)?,
        Some(_) => return Err(bad(cmd, "`size` must be text")),
    };
    let explicit = length_param(p, cmd)?;
    let mut sh = shape_typed(&family, &size, explicit, &typed).map_err(|e| bad(cmd, e))?;
    let hardness = hardness_param(p, cmd, &family)?;
    let property_class = property_class_param(p, cmd, &family, &sh)?;
    let grade = grade_param(p, cmd, &family)?;
    let mode = thread_mode(p, cmd, &family, ThreadMode::Cosmetic)?;
    check_turns(&family, &sh, mode).map_err(|e| bad(cmd, e))?;
    let mut auto = stack::Opts::parse(p, cmd)?;
    // A pick on a hole's rim also touches its end face: step onto the wall just inside the rim.
    // Each hole's occurrence is found before the part exists, so a pick off every body fails the
    // insert before anything is made.
    let flip = p.get("flip").and_then(Value::as_bool).unwrap_or(false);
    let has_at = p.get("at").is_some_and(|v| !v.is_null());
    let has_picks = p.get("picks").is_some_and(|v| !v.is_null());
    if has_at && has_picks {
        return Err(bad(cmd, "pass `picks` or `at`, not both"));
    }
    // How far each seat's joint moves the part along its hole. An expression is kept in the joint, so the part follows
    // the parameters it names.
    let offset = p.get("offset").filter(|v| !v.is_null());
    if let Some(v) = offset {
        if !has_at && !has_picks {
            return Err(bad(cmd, "`offset` is along the hole a part is seated in: it needs `at` or `picks`"));
        }
        auto.offset = super::joints::value(s, v, false, cmd)?;
    }
    // `placements` is read whole before anything is made: a bad pose fails the insert first.
    let poses = placement_poses(p, flip, cmd)?;
    let parent = match p.get("parent") {
        None | Some(Value::Null) => None,
        Some(_) => Some(super::component::component(s, p, "parent", cmd)?),
    };
    let mut seats = Vec::new();
    if has_picks {
        let picks = structured_picks(p, cmd)?;
        let world = s.world_state()?;
        let st = s.model.state();
        let placed = s.placed_document();
        let placements = placed.body_frames_with_source(&st);
        for (i, pick) in picks.iter().enumerate() {
            let (wall, host, origin) = resolve_insert_pick(s, &world, &st, &placed, &placements, &sh, pick, i, cmd)?;
            add_seat(&mut seats, i, host, wall, origin);
        }
    } else {
        let picks = hole_picks(p, cmd)?;
        let scene = if picks.is_empty() { None } else { hole_scene(s) };
        let names = if scene.is_some() && flat_reach(&sh).is_some() { Some(SeatNames::new(s)) } else { None };
        let countersunk = matches!(sh, Shape::Screw { head: Head::Countersunk { .. }, .. });
        for (i, a) in picks.into_iter().enumerate() {
            if let Some((wall, host, origin)) = flat_seat_at(s, scene.as_ref(), names.as_ref(), &sh, a, cmd) {
                add_seat(&mut seats, i, host, wall, origin);
                continue;
            }
            // Any other part on a countersink's or chamfer's cone sits on its outer rim, facing out of
            // the hole, wherever on the cone the point is: the rim nearer the point turned it over
            // into the hole below half way up (#45295). A countersunk head goes down into the cone.
            if !countersunk && let Some((wall, host, out)) = countersink_mouth_in(scene.as_ref(), a) {
                add_seat(&mut seats, i, host, wall, SeatOrigin::Rim(out));
                continue;
            }
            let in_countersink = if countersunk { countersink_wall_in(scene.as_ref(), a)? } else { None };
            let found = match in_countersink {
                Some(found) => Some(found),
                None => hole_wall_in(scene.as_ref(), a)?,
            };
            let (wall, host, flat) = match found {
                Some((wall, path)) => (wall, path, None),
                None => {
                    let path = super::joints::placement_at(s, a).ok_or_else(|| bad(cmd, "no body at `at` (pick a hole's rim or wall)"))?;
                    let flat = outward_normal(s, &path, a);
                    // A hole's centre with a bolt through it: the part nearest the point is the bolt,
                    // and the point lies on no face of it, so the hole round it is the one meant.
                    let round = if flat.is_none() { hole_centred_at(scene.as_ref(), a)? } else { None };
                    match round {
                        Some((wall, path)) => (wall, path, None),
                        None => {
                            (HoleWall { at: a, seat: a, axis: None, ends: None, open: true, radius: 0.0, face: None, flat_support: None }, path, flat)
                        }
                    }
                }
            };
            add_seat(&mut seats, i, host, wall, SeatOrigin::At(flat));
        }
    }
    // An empty list of holes makes the part free at the origin, where an offset would be lost without a word.
    if offset.is_some() && seats.is_empty() {
        return Err(bad(cmd, "`offset` is along the hole a part is seated in: `at` or `picks` has no hole"));
    }
    // `auto_length`: the length the holes' stacks ask for, where no `length` is given.
    let (mut auto_length, mut warnings) = (None, Vec::new());
    if auto.auto && explicit.is_some() {
        warnings.push("auto_length is ignored: `length` is given".to_string());
    } else if auto.auto {
        let walls: Vec<&HoleWall> = seats.iter().map(|seat| &seat.2).collect();
        let chosen = stack::resolve(s, &auto, &family, &size, &sh, &walls);
        warnings = chosen.warnings;
        if let Some(l) = chosen.length {
            match shape(&family, &size, Some(l)) {
                Ok(longer) if check_turns(&family, &longer, mode).is_ok() => {
                    sh = longer;
                    auto_length = Some(l);
                }
                _ => warnings.push(format!("auto_length: a {l} mm {family} cannot be made: the length is the default")),
            }
        }
    }
    // The material is part of what the part is called, so a design's tree says what it is made of.
    let name = str_(p, "name").map(str::to_string).unwrap_or_else(|| match grade {
        Some(grade) => format!("{} {grade}", part_name(&family, &size, &sh)),
        None => name_typed(&family, &size, &sh, &typed),
    });
    let active = s.active_component;
    // Hardware is fitted to other parts: it starts free even as the design's first part (#2804).
    let create = match parent {
        Some(parent) => json!({"name": name, "grounded": false, "parent": parent}),
        None => json!({"name": name, "grounded": false}),
    };
    let c = run(s, "component.create", create)?;
    let (comp, occ) = (c["component"].as_u64().unwrap_or(0), c["occurrence"].as_u64().unwrap_or(0));
    // A component takes its name trimmed, and a blank one is numbered: the reply and the seats say what it is called.
    let name = s.doc.components.iter().find(|x| x.id == comp).map_or(name, |x| x.name.clone());
    build(s, &family, &sh, mode, str_(p, "body_name"))?;
    let material_name = str_(p, "material").unwrap_or("Steel");
    let canonical = s.doc.material_name(material_name).ok_or_else(|| bad(cmd, format!("unknown material `{material_name}` (see material.list)")))?;
    let bodies: Vec<String> = s.model.state().bodies.iter().filter(|b| s.doc.model_body_component(b) == comp).map(|b| b.name.clone()).collect();
    for name in &bodies {
        if canonical == solidcraft_doc::DEFAULT_MATERIAL {
            s.doc_mut().materials.remove(name);
        } else {
            s.doc_mut().materials.insert(name.clone(), canonical.clone());
        }
    }
    s.doc_mut()
        .parts
        .insert(comp, solidcraft_doc::StandardPart { family: family.clone(), size: size.clone(), length: shape_len(&sh), thread: mode.saved() });
    set_identity(s, comp, identity_typed(&family, &size, &sh, mode, &typed), None);
    set_part_properties(s, comp, hardness, property_class, grade);
    run(s, "component.activate", json!({"component": active}))?;
    let mut out = InsertedPart {
        component: comp,
        occurrence: occ,
        size: size.clone(),
        thread: threaded(&family).then(|| mode.id().to_string()),
        name: name.clone(),
        created_bodies: bodies,
        joint: None,
        occurrences: None,
        joints: None,
        directions: Vec::new(),
        hardness_class: hardness.map(str::to_string),
        property_class: property_class.map(str::to_string),
        grade: grade.map(str::to_string),
        length_mm: auto_length,
        warnings,
        param_warnings: Vec::new(),
    };
    // The part's −z (its shank) mates with the seat's outward z; flipped, its +z does.
    let part_z = if flip { Vec3::Z } else { Vec3::new(0.0, 0.0, -1.0) };
    if !seats.is_empty() {
        // The first hole has the placement the component came with; each further hole places the
        // same part again. All are made before any is seated.
        let (occurrences, joints) = leaving_evaluation(s, SEATING, |s| {
            let mut occurrences = vec![occ];
            for _ in 1..seats.len() {
                occurrences.push(
                    run(s, "occurrence.copy", json!({"component": comp}))?["occurrence"]
                        .as_u64()
                        .ok_or_else(|| bad(cmd, "the copy has no occurrence"))?,
                );
            }
            let mut joints = Vec::new();
            for (i, ((_, h, wall, seat_origin), o)) in seats.into_iter().zip(&occurrences).enumerate() {
                // Seat it: its axis on the hole's, its seating plane on the hole's face, the shank
                // going into the hole (the joint mates the part's −z with the face's outward z).
                let seat = if i == 0 { format!("{name} seat") } else { format!("{name} seat {}", i + 1) };
                // A countersunk head sinks into the part: the foot of its cone, not its top, goes on
                // the rim picked (where the hole's cylinder meets its countersink), moved along the
                // axis by the bore's radius over the shank's, so that its 90 degree cone lies on the
                // countersink's, whose cone is as wide as the head's at the face. The difference is
                // signed: a clearance hole is wider than the shank and the cone goes deeper, a tap
                // drill is narrower and the cone goes higher. With no bore known, there is no move.
                // A wood screw's cone is seated the same way, so in a countersink only as wide as its
                // head its rim stands proud of the face by the rim's height.
                let at_rim = Vec3::new(0.0, 0.0, countersunk_seat(&sh, wall.radius).unwrap_or(0.0));
                // On a flat face: seated at the picked point, its z the face's outward normal.
                let host = match seat_origin {
                    SeatOrigin::Named(origin) => origin,
                    SeatOrigin::At(flat) => wall.origin(&h, flat),
                    SeatOrigin::Rim(out) => wall.rim_origin(&h, out),
                };
                // The joint reads its origins in the world, and the part stands wherever the component
                // it is made in does: moved or turned, as an aligned sub-assembly is (#42887).
                let placed = world_of(s, *o);
                let (seat_at, seat_z) = (solidcraft_doc::apply_point(&placed, at_rim), solidcraft_doc::apply_vector(&placed, part_z));
                let part = json!({"occurrence": o, "point": [seat_at.x, seat_at.y, seat_at.z], "z": [seat_z.x, seat_z.y, seat_z.z]});
                let mut joint = json!({"type": "rigid", "a": host, "b": part, "name": seat});
                if let Some(offset) = offset {
                    joint["offset"] = offset.clone();
                }
                let j = run(s, "joint.create", joint)?;
                joints.push(j["joint"].as_u64().ok_or_else(|| bad(cmd, "the joint has no id"))?);
            }
            Ok((occurrences, joints))
        })?;
        // Once for all of them: a hole costs what its own copy and joint do, whatever the design.
        s.refresh();
        out.joint = joints.first().copied();
        out.directions = occurrences.iter().map(|o| head_direction(s, *o)).collect();
        out.occurrences = Some(occurrences);
        out.joints = Some(joints);
    } else if let Some(poses) = poses {
        // The first pose has the placement the component came with; each further one places the
        // same part again, as `at` does, but free: no joint holds any of them.
        let occurrences = leaving_evaluation(s, PLACING, |s| {
            let mut occurrences = vec![occ];
            for _ in 1..poses.len() {
                occurrences.push(
                    run(s, "occurrence.copy", json!({"component": comp}))?["occurrence"]
                        .as_u64()
                        .ok_or_else(|| bad(cmd, "the copy has no occurrence"))?,
                );
            }
            Ok(occurrences)
        })?;
        for (o, m) in occurrences.iter().zip(poses) {
            if let Some(o) = s.doc_mut().occurrences.iter_mut().find(|x| x.id == *o) {
                o.transform = m;
            }
        }
        s.refresh();
        out.directions = occurrences.iter().map(|o| head_direction(s, *o)).collect();
        out.occurrences = Some(occurrences);
    } else if let Some(pt) = p.get("point").and_then(vec3) {
        // Placed at a point, its +z along `direction`.
        let dir = p.get("direction").and_then(direction3).and_then(|d| d.normalized()).unwrap_or(Vec3::Z);
        let dir = if flip { dir * -1.0 } else { dir };
        let m = pose_at(pt, dir, None).ok().filter(solidcraft_doc::is_placement);
        let m = m.ok_or_else(|| bad(cmd, "`point` must be within 1e9 mm and `direction` finite"))?;
        if let Some(o) = s.doc_mut().occurrences.iter_mut().find(|o| o.id == occ) {
            o.transform = m;
        }
    }
    if out.directions.is_empty() {
        out.directions = vec![head_direction(s, occ)];
    }
    out.warnings.extend(soft_washer_warnings(s, comp));
    reply(cmd, out)
}

/// `hardness_class` as a call gives it, as the class's own spelling (`300HV` and `300 hv` read as
/// `300 HV`); only the ISO plain washers of product grade A have one.
fn hardness_param(p: &Value, cmd: &str, family: &str) -> Result<Option<&'static str>> {
    let given = match p.get("hardness_class") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(v)) => v,
        Some(_) => return Err(bad(cmd, format!("`hardness_class` must be one of {}", HARDNESS_CLASSES.join(", ")))),
    };
    let key = |t: &str| t.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
    let class = HARDNESS_CLASSES.iter().copied().find(|c| key(c) == key(given)).ok_or_else(|| {
        bad(cmd, format!("`hardness_class` must be one of {}, not `{}`", HARDNESS_CLASSES.join(", "), super::features::brief(given)))
    })?;
    if !has_hardness(family) {
        return Err(bad(cmd, "`hardness_class` is for the ISO plain washers of grade A (washer, washer_narrow, washer_large)"));
    }
    Ok(Some(class))
}

/// `grade` as a call gives it: the material the part is made in, out of its family's own list.
fn grade_param(p: &Value, cmd: &str, family: &str) -> Result<Option<&'static str>> {
    let given = match p.get("grade") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(v)) => v,
        Some(_) => return Err(bad(cmd, format!("`grade` must be one of {}", materials(family).join(", ")))),
    };
    let list = materials(family);
    if list.is_empty() {
        let why = if is_inch(family) { "the metric classes and grades are not an inch part's" } else { "it is bought as a unit" };
        return Err(bad(cmd, format!("`grade` is for a family parts.library lists `materials` for, and {family} has none: {why}")));
    }
    let key = |t: &str| t.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
    match list.iter().copied().find(|m| key(m) == key(given)) {
        Some(material) => Ok(Some(material)),
        None => Err(bad(cmd, format!("`grade` must be one of {}, not `{}`", list.join(", "), super::features::brief(given)))),
    }
}

/// `property_class` as a call gives it: a class of ISO 898-1, for a screw or a bolt.
fn property_class_param(p: &Value, cmd: &str, family: &str, sh: &Shape) -> Result<Option<&'static str>> {
    let given = match p.get("property_class") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(v)) => v.trim(),
        Some(_) => return Err(bad(cmd, format!("`property_class` must be one of {}", PROPERTY_CLASSES.join(", ")))),
    };
    let class = PROPERTY_CLASSES.iter().copied().find(|c| *c == given).ok_or_else(|| {
        bad(cmd, format!("`property_class` must be one of {}, not `{}`", PROPERTY_CLASSES.join(", "), super::features::brief(given)))
    })?;
    if is_inch(family) {
        return Err(bad(
            cmd,
            "`property_class` is an ISO 898-1 class, for a metric screw or bolt: inch parts have none here (SAE and ASTM grades are not supported)",
        ));
    }
    if !matches!(sh, Shape::Screw { .. }) {
        return Err(bad(cmd, "`property_class` is for a screw or a bolt"));
    }
    Ok(Some(class))
}

/// Save a standard part's hardness class and property class as its part properties: an object
/// under [`PART_PROPERTIES`] in its component's metadata. Nothing is saved when neither is given.
fn set_part_properties(s: &mut Session, comp: u64, hardness: Option<&str>, property_class: Option<&str>, grade: Option<&str>) {
    use solidcraft_doc::metadata::Owner;
    let mut props = serde_json::Map::new();
    for (key, value) in [("hardness_class", hardness), ("property_class", property_class), ("grade", grade)] {
        if let Some(v) = value {
            props.insert(key.to_string(), Value::String(v.to_string()));
        }
    }
    if props.is_empty() {
        return;
    }
    let Some(c) = s.doc.components.iter().find(|c| c.id == comp) else { return };
    let mut m = c.metadata.clone();
    if m.set(Owner::Component, PART_PROPERTIES, Value::Object(props)).is_ok()
        && m != c.metadata
        && let Some(c) = s.doc_mut().components.iter_mut().find(|c| c.id == comp)
    {
        c.metadata = m;
    }
}

/// One of a standard part's saved part properties (`hardness_class`, `property_class`).
fn part_property(s: &Session, comp: u64, key: &str) -> Option<String> {
    let c = s.doc.components.iter().find(|c| c.id == comp)?;
    c.metadata.get(PART_PROPERTIES)?.get(key)?.as_str().map(str::to_string)
}

/// Warnings for a washer of 200 HV, the softest class, under a screw of property class 10.9 or
/// 12.9: the clamp load of such a screw can embed it. A washer and a screw are one when the
/// screw's axis passes through the washer's bore and the washer lies on its shank, under the
/// head. Only pairs with `comp`, the part just inserted (a washer or a screw), are reported, so
/// each call warns of what it has made.
fn soft_washer_warnings(s: &Session, comp: u64) -> Vec<String> {
    let soft = HARDNESS_CLASSES.first().copied().unwrap_or("");
    let name = |c: u64| s.doc.components.iter().find(|x| x.id == c).map_or_else(String::new, |x| x.name.clone());
    let washer = |c: u64| -> Option<f64> {
        let part = s.doc.parts.get(&c)?;
        if !has_hardness(&part.family) || part_property(s, c, "hardness_class").as_deref() != Some(soft) {
            return None;
        }
        match shape(&part.family, &part.size, None) {
            Ok(Shape::Ring { d_in, .. }) => Some(d_in),
            _ => None,
        }
    };
    let screw = |c: u64| -> Option<(String, f64)> {
        let part = s.doc.parts.get(&c)?;
        let class = part_property(s, c, "property_class").filter(|k| HIGH_PROPERTY_CLASSES.contains(&k.as_str()))?;
        match shape(&part.family, &part.size, part.length) {
            Ok(Shape::Screw { len, .. }) => Some((class, len)),
            _ => None,
        }
    };
    let mut out = Vec::new();
    for w in &s.doc.occurrences {
        let Some(d_in) = washer(w.component) else { continue };
        let at = solidcraft_doc::apply_point(&world_of(s, w.id), Vec3::ZERO);
        for sc in s.doc.occurrences.iter().filter(|o| w.component == comp || o.component == comp) {
            let Some((class, len)) = screw(sc.component) else { continue };
            // The washer's point in the screw's own frame (a rigid placement): z along its axis.
            let Some(inv) = solidcraft_doc::mat_inverse(&world_of(s, sc.id)) else { continue };
            let local = solidcraft_doc::apply_point(&inv, at);
            let (along, off_axis) = (local.z, (local.x * local.x + local.y * local.y).sqrt());
            // On the shank: from its tip to the underside of the head, a little past it.
            if off_axis <= d_in / 2.0 && along <= 1e-6 && along >= -len - 1e-6 {
                let message = format!(
                    "{} is {soft}, softer than 300 HV, under a property class {class} screw ({}): it can embed under the clamp load; use 300 HV or harder",
                    name(w.component),
                    name(sc.component)
                );
                if !out.contains(&message) {
                    out.push(message);
                }
            }
        }
    }
    out
}

/// The way a placed part's head points in the world: its +z.
fn head_direction(s: &Session, occ: u64) -> [f64; 3] {
    let z = solidcraft_doc::apply_vector(&world_of(s, occ), Vec3::Z);
    let z = z.normalized().unwrap_or(z);
    // Rounding noise reads as zero.
    let tidy = |v: f64| if v.abs() < 1e-12 { 0.0 } else { v };
    [tidy(z.x), tidy(z.y), tidy(z.z)]
}

/// An occurrence's placement in the world (the design itself: none).
fn world_of(s: &Session, occ: u64) -> solidcraft_doc::Mat {
    if occ == 0 { solidcraft_doc::IDENTITY } else { solidcraft_doc::joints::occurrence_world(&s.doc, occ) }
}

/// The outward normal (world) of the flat face at `a`, on the placement `path` the pick is on.
fn outward_normal(s: &Session, path: &[u64], a: Vec3) -> Option<Vec3> {
    use solidcraft_doc::joints::{JointOrigin, Snap};
    let placed = s.placed_document();
    let t = if path.is_empty() { solidcraft_doc::IDENTITY } else { placed.path_placement(path)?.1 };
    let inv = solidcraft_doc::mat_inverse(&t)?;
    let pick = solidcraft_doc::apply_point(&inv, a);
    let occurrence = path.last().copied().unwrap_or(0);
    let st = s.model.state();
    let o = JointOrigin::new(occurrence, Snap::FaceCenter { pick, face: None, x: None, mesh_centre: false });
    let m = solidcraft_doc::joints::resolve_origin(&placed, &st, &o).ok()?;
    let (c, n) = (Vec3::new(m[3][0], m[3][1], m[3][2]), Vec3::new(m[2][0], m[2][1], m[2][2]));
    // The nearest plane must be the one picked: the point lies on it.
    if (pick - c).dot(n).abs() > 1e-6 {
        return None;
    }
    solidcraft_doc::apply_vector(&t, n).normalized()
}

/// The most holes one insert seats a part in, and the most free poses it places one at.
const MAX_HOLES: usize = 1000;

/// A part's pose with its origin at `pt` and its +z along `dir` (any finite non-zero length):
/// turned about `dir` so its +x is `x_axis`'s part across `dir`, or, with none, by the shortest
/// turn from +z. The frame is solidcore's (`cad_geom::frame::z_frame`), which says why there is
/// none.
fn pose_at(pt: Vec3, dir: Vec3, x_axis: Option<Vec3>) -> std::result::Result<solidcraft_doc::Mat, ZFrameRefused> {
    let axes = cad_geom::frame::z_frame(dir.into(), x_axis.map(Into::into))?;
    let mut m = solidcraft_doc::IDENTITY;
    for (column, v) in m.iter_mut().zip(axes) {
        *column = [v[0], v[1], v[2], 0.0];
    }
    m[3] = [pt.x, pt.y, pt.z, 1.0];
    Ok(m)
}

/// `placements`: each item's pose in the parent component's frame, `flip` turning each part over
/// (its +z the other way, its +x kept), or `None` without the key. Refused, naming the item, for
/// a missing point, an unknown key, a zero direction, an x axis along the direction, a matrix that
/// is not a rigid placement, more than [`MAX_HOLES`] items, or together with `at`, `picks`,
/// `point` or `direction`.
fn placement_poses(p: &Value, flip: bool, cmd: &str) -> Result<Option<Vec<solidcraft_doc::Mat>>> {
    let items = match p.get("placements") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Array(items)) => items,
        Some(_) => return Err(bad(cmd, "`placements` must be a list of {point, direction?, x_axis?} or {matrix}")),
    };
    if let Some(k) = ["at", "picks", "point", "direction"].into_iter().find(|k| p.get(*k).is_some_and(|v| !v.is_null())) {
        let why = if k == "direction" { " (each placement takes its own direction)" } else { "" };
        return Err(bad(cmd, format!("pass `placements` or `{k}`, not both{why}")));
    }
    if items.is_empty() {
        return Err(bad(cmd, "`placements` is empty: give at least one pose"));
    }
    if items.len() > MAX_HOLES {
        return Err(bad(cmd, format!("`placements` takes at most {MAX_HOLES} poses, not {}", items.len())));
    }
    let given = |item: &Value, k: &str| item.get(k).filter(|v| !v.is_null()).cloned();
    items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let at = |msg: String| bad(cmd, format!("placements[{i}]: {msg}"));
            let fields = item.as_object().ok_or_else(|| at("must be {point, direction?, x_axis?} or {matrix}".into()))?;
            if let Some(k) = fields.keys().find(|k| !matches!(k.as_str(), "point" | "direction" | "x_axis" | "matrix")) {
                return Err(at(format!("unknown key `{k}` (point, direction, x_axis, matrix)")));
            }
            let mut m = if let Some(matrix) = given(item, "matrix") {
                if let Some(k) = ["point", "direction", "x_axis"].into_iter().find(|k| given(item, k).is_some()) {
                    return Err(at(format!("give either `matrix` or `{k}`, not both")));
                }
                super::component::matrix::rigid(&matrix, super::component::matrix::TOLERANCE, cmd).map_err(|e| match e {
                    EngineError::BadParams { msg, .. } => at(msg),
                    other => other,
                })?
            } else {
                let pt = given(item, "point").as_ref().and_then(vec3).ok_or_else(|| at("needs a `point` [x, y, z] or a `matrix`".into()))?;
                let given_vector = |k: &str| match given(item, k) {
                    None => Ok(None),
                    Some(v) => direction3(&v).map(Some).ok_or_else(|| at(format!("`{k}` must be a finite [x, y, z]"))),
                };
                let dir = given_vector("direction")?.unwrap_or(Vec3::Z);
                pose_at(pt, dir, given_vector("x_axis")?).map_err(|why| {
                    at(match why {
                        ZFrameRefused::NoZ => "`direction` must be a finite, non-zero [x, y, z]",
                        ZFrameRefused::NoX => "`x_axis` must be a finite, non-zero [x, y, z]",
                        ZFrameRefused::XAlongZ => "`x_axis` lies along `direction`: give one across it",
                    }
                    .into())
                })?
            };
            if flip {
                // Turned over about its own x axis, whichever way the pose was given: +z and +y
                // the other way, +x kept.
                for column in &mut m[1..3] {
                    for v in &mut column[..3] {
                        *v = -*v;
                    }
                }
            }
            if !solidcraft_doc::is_placement(&m) {
                return Err(at("the pose must be within 1e9 mm".into()));
            }
            Ok(m)
        })
        .collect::<Result<Vec<_>>>()
        .map(Some)
}

/// The hole picks in `at`: one point, or a list of them.
fn hole_picks(p: &Value, cmd: &str) -> Result<Vec<Vec3>> {
    let finite = |a: Vec3| a.x.is_finite() && a.y.is_finite() && a.z.is_finite();
    let one = |v: &Value| vec3(v).filter(|a| finite(*a)).ok_or_else(|| bad(cmd, "`at` must be [x,y,z] or a list of them"));
    match p.get("at") {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(list)) if list.first().is_some_and(Value::is_array) || list.is_empty() => {
            if list.len() > MAX_HOLES {
                return Err(bad(cmd, format!("`at` takes at most {MAX_HOLES} holes")));
            }
            list.iter().map(one).collect()
        }
        Some(v) => Ok(vec![one(v)?]),
    }
}

/// The shank's radius less the bore's (`radius`, 0 where no bore is known, which moves nothing):
/// how far a countersunk head's seat moves along the axis past the foot of its cone.
fn bore_offset(radius: f64, diameter: Option<f64>) -> f64 {
    diameter.filter(|_| radius > 0.0).map_or(0.0, |d| d / 2.0 - radius)
}

/// How far a screw's `head` on a shank of diameter `d` moves along the axis in a bore of `radius` (0:
/// none known), where it is countersunk: [`bore_offset`] along its own cone, which runs as far down
/// as in at 90° and further at ASME B18.3's 82°.
fn cone_offset(head: Head, d: f64, radius: f64) -> f64 {
    match head {
        Head::Countersunk { dk, k, rim } if dk > d => bore_offset(radius, Some(d)) * (k - rim) / ((dk - d) / 2.0),
        _ => 0.0,
    }
}

/// Where on its axis a countersunk screw `sh` is seated in a bore of `radius` (0: none known): the
/// foot of its head's cone, moved by the bore's radius over the shank's ([`cone_offset`]), so that
/// its cone lies on the countersink's. `None` for any other part, seated at its origin.
fn countersunk_seat(sh: &Shape, radius: f64) -> Option<f64> {
    match *sh {
        Shape::Screw { d, head: head @ Head::Countersunk { k, .. }, .. } => Some(-k - cone_offset(head, d, radius)),
        _ => None,
    }
}

/// How far from its axis a part's flat seating face reaches: a round head's or a ring's radius, a
/// hexagon's corners, or the circle a nut's chamfered corners leave. `None` for a part without
/// one (a countersunk head, a pin, a set screw, a split spring washer).
fn flat_reach(sh: &Shape) -> Option<f64> {
    let corner = |across_flats: f64| across_flats / 3.0_f64.sqrt();
    match *sh {
        Shape::Screw { head: Head::Round { dk, .. } | Head::Dome { dk, .. } | Head::Pan { dk, .. }, .. } => Some(dk / 2.0),
        Shape::Screw { head: Head::Hex { s, .. }, .. } => Some(corner(s)),
        Shape::Nut { s, chamfer, .. } => Some(corner(s) - chamfer),
        Shape::Ring { d_out, .. } => Some(d_out / 2.0),
        Shape::Shoulder { head_diameter, .. } => Some(head_diameter / 2.0),
        Shape::Bearing { outer, od_chamfer, .. } => Some(outer / 2.0 - od_chamfer),
        Shape::FlangeNut { flange, .. } | Shape::TeeNut { flange, .. } => Some(flange / 2.0),
        _ => None,
    }
}

/// The insert-time choice to span a widening chamfer: the part must reach the outer rim.
fn flat_wall(body: &solidcraft_kernel::Body, wall: HoleWall, face: usize, sh: &Shape) -> Option<HoleWall> {
    let support = solidcraft_kernel::flat_hole_support(body, face, wall.at)?;
    if !support.widened || support.radius > flat_reach(sh)? + body.tolerance().max(1e-6) {
        return None;
    }
    Some(HoleWall { at: support.point, seat: support.centre, flat_support: Some(support.centre), ..wall })
}

/// Naming data shared by every coordinate pick in one insert, like the world in `HoleScene`.
struct SeatNames<'a> {
    state: std::sync::Arc<solidcraft_doc::ModelState>,
    document: std::borrow::Cow<'a, solidcraft_doc::Document>,
    placements: Vec<(String, String, u64, Vec<u64>, solidcraft_doc::Mat)>,
}

impl<'a> SeatNames<'a> {
    fn new(s: &'a Session) -> Self {
        let state = s.model.state();
        let document = s.placed_document();
        let placements = document.body_frames_with_source(&state);
        Self { state, document, placements }
    }
}

/// Coordinate picks use the same support rule and persistent origin as structured picks.
/// When support cannot be proved, the caller retains its coordinate-pick behaviour exactly.
fn flat_seat_at(
    s: &Session,
    scene: Option<&HoleScene>,
    names: Option<&SeatNames<'_>>,
    sh: &Shape,
    at: Vec3,
    cmd: &str,
) -> Option<(HoleWall, Vec<u64>, SeatOrigin)> {
    let (world, _) = scene?;
    let names = names?;
    let mut hits = Vec::new();
    for body in world.bodies.iter().filter(|b| !b.body.is_mesh()) {
        let tol = body.display_tol().max(1e-6);
        if body.body.exact_bounds().is_ok_and(|bounds| !bounds.inflated(tol + 2.0 * body.body.tolerance()).contains(at)) {
            continue;
        }
        let Ok(near) = body.body.faces_within(at, tol) else { continue };
        for (face, distance) in near {
            let pick = BorePick { body: body.name.clone(), kind: BorePickKind::Face, index: face, point: crate::schema::types::Point3(at) };
            let Some((wall, bore)) = picked_wall(body, &pick, true) else { continue };
            let Some((_, source, component, path, _)) = names.placements.iter().find(|(name, ..)| name == &body.name) else { continue };
            // A hole without such a support counts too: a point as near to it as to a chamfered one is ambiguous.
            let seat = flat_wall(&body.body, wall, bore, sh).and_then(|supported| {
                let origin = named_bore_origin(s, &names.document, &names.state, source, *component, path, &supported, bore, cmd)?;
                Some((supported, origin))
            });
            hits.push((distance, wall, path.clone(), seat));
        }
    }
    let Ok(Some((wall, path))) = nearest_hole(hits.iter().map(|(distance, wall, path, _)| (*distance, *wall, path.clone())).collect()) else {
        // An uncertain promotion must not make a previously valid coordinate pick fail.
        return None;
    };
    let of_hole = hits.into_iter().filter(|(_, w, p, _)| p == &path && w.same_hole(&wall));
    let (_, supported, origin) = of_hole
        .filter_map(|(distance, _, _, seat)| seat.map(|(supported, origin)| (distance, supported, origin)))
        .min_by(|a, b| a.0.total_cmp(&b.0))?;
    Some((supported, path, SeatOrigin::Named(origin)))
}

/// Where a pick on a hole's rim seats a part.
#[derive(Clone, Copy, Debug)]
struct HoleWall {
    /// A point on the cylindrical wall just inside the picked rim, or on a proven support rim.
    at: Vec3,
    /// The point on the hole's axis level with `at`, or the selected flat support's centre.
    seat: Vec3,
    /// The hole's axis, when the pick is on a hole.
    axis: Option<Vec3>,
    /// The two ends of the picked cylindrical wall, on the axis.
    ends: Option<[Vec3; 2]>,
    /// The picked rim opens onto air, not onto the floor of a blind hole.
    open: bool,
    /// The wall's radius (0 when the pick is not on a hole).
    radius: f64,
    /// The placed body (its place among the world's bodies) and face the wall was found on, where
    /// the search knows them.
    face: Option<(usize, usize)>,
    /// A proven flat support beyond the cylindrical wall, used as the stack's actual seat.
    flat_support: Option<Vec3>,
}

impl HoleWall {
    fn origin(&self, path: &[u64], flat: Option<Vec3>) -> Value {
        let occurrence = path.last().copied().unwrap_or(0);
        let mut o = match flat {
            Some(n) => json!({"occurrence": occurrence, "point": self.at, "z": n}),
            None => json!({"occurrence": occurrence, "circle": self.at}),
        };
        if !path.is_empty()
            && let Some(m) = o.as_object_mut()
        {
            m.insert("path".into(), json!(path));
        }
        o
    }

    /// The round end centred at `at` that faces `out` (world), as a joint origin: a `circle` at
    /// that centre with its `z`, which the joint keeps by its face's and its end's names.
    fn rim_origin(&self, path: &[u64], out: Vec3) -> Value {
        let mut o = self.origin(path, None);
        if let Some(m) = o.as_object_mut() {
            m.insert("z".into(), json!(out));
        }
        o
    }

    fn shank_offset(&self, diameter: Option<f64>) -> f64 {
        bore_offset(self.radius, diameter)
    }

    /// The two picks seat on one hole: at one point, or on one axis line with walls that meet.
    /// Two blind holes drilled towards each other from opposite faces share an axis, but solid
    /// material between their walls keeps them two holes.
    fn same_hole(&self, other: &HoleWall) -> bool {
        if (self.seat - other.seat).len() < 1e-3 {
            return true;
        }
        match (self.axis, other.axis, self.ends, other.ends) {
            (Some(a), Some(b), Some(e), Some(f)) if a.cross(b).len() < 1e-6 && (other.seat - self.seat).cross(a).len() < 1e-3 => {
                let along = |p: Vec3| (p - self.seat).dot(a);
                let ([e0, e1], [f0, f1]) = (e.map(along), f.map(along));
                e0.min(e1) <= f0.max(f1) + 1e-3 && f0.min(f1) <= e0.max(e1) + 1e-3
            }
            _ => false,
        }
    }
}

/// Structured face or edge picks in `picks`.
fn structured_picks(p: &Value, cmd: &str) -> Result<Vec<BorePick>> {
    let Some(val) = p.get("picks").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let picks: Vec<BorePick> = serde_json::from_value(val.clone()).map_err(|e| bad(cmd, format!("`picks`: {e}")))?;
    if picks.is_empty() || picks.len() > MAX_HOLES {
        return Err(bad(cmd, format!("`picks` takes 1 to {MAX_HOLES} face or edge picks")));
    }
    Ok(picks)
}

/// How a resolved seat passes its host origin to `joint.create`.
enum SeatOrigin {
    /// Named persistent bore origin from a structured pick.
    Named(Value),
    /// World point on a cylinder wall (`None`) or flat face with outward normal (`Some`).
    At(Option<Vec3>),
    /// The centre of a cone's outer rim (the wall's `at`) and the way out of the hole there (world).
    Rim(Vec3),
}

/// Resolve a structured face or edge pick to a bore seat (binding directly to its named face when
/// available) or a flat-face seat.
#[allow(clippy::too_many_arguments)]
fn resolve_insert_pick(
    s: &Session,
    world: &solidcraft_doc::ModelState,
    st: &solidcraft_doc::ModelState,
    placed: &solidcraft_doc::Document,
    placements: &[(String, String, u64, Vec<u64>, solidcraft_doc::Mat)],
    sh: &Shape,
    pick: &BorePick,
    index: usize,
    cmd: &str,
) -> Result<(HoleWall, Vec<u64>, SeatOrigin)> {
    let body = world.body(&pick.body).ok_or_else(|| bad(cmd, format!("no body `{}`", pick.body)))?;
    let (_, source, component, path, _) =
        placements.iter().find(|(name, ..)| name == &pick.body).ok_or_else(|| bad(cmd, "the picked placement is missing"))?;
    if let Some((wall, face)) = picked_wall(body, pick, false) {
        if let Some(supported) = flat_wall(&body.body, wall, face, sh)
            && let Some(origin) = named_bore_origin(s, placed, st, source, *component, path, &supported, face, cmd)
        {
            return Ok((supported, path.clone(), SeatOrigin::Named(origin)));
        }
        let origin = named_bore_origin(s, placed, st, source, *component, path, &wall, face, cmd).map_or(SeatOrigin::At(None), SeatOrigin::Named);
        return Ok((wall, path.clone(), origin));
    }
    if let Some((wall, outward)) = curved_mouth(body, pick) {
        // A hole that opens into a cross bore has a circular rim at one end only: that end, by name,
        // so the part follows the hole and not a point (#34468).
        // The rim is also an edge of the face it is drilled into, round or not: the wall's own radius.
        let named = pick_cylinder_face(body, pick, Some(wall.radius))
            .and_then(|face| named_bore_origin(s, placed, st, source, *component, path, &wall, face, cmd))
            .map(SeatOrigin::Named);
        return Ok((wall, path.clone(), named.unwrap_or(SeatOrigin::At(Some(outward)))));
    }
    let planar_faces: Vec<usize> = match pick.kind {
        BorePickKind::Face => vec![pick.index],
        BorePickKind::Edge => {
            let mut faces: Vec<usize> = body.body.topology().edge_faces(pick.index);
            faces.sort_unstable();
            faces.dedup();
            faces
        }
    };
    let tol = body.display_tol().max(1e-6);
    for face in planar_faces {
        if let Some(solidcraft_kernel::FaceSurface::Plane { normal, .. }) = solidcraft_kernel::face_surface(&body.body, face)
            && let Some(on) = body.body.point_lies_on_face(face, pick.point.0, tol).ok().flatten()
        {
            // A round rim with no cylinder under it (a countersink right through a wall) seats on
            // its centre: a whole-rim click picks every arc of it, and they name one hole.
            let centre = match pick.kind {
                BorePickKind::Edge => round_loop_centre(&body.body, face, pick.index),
                BorePickKind::Face => None,
            };
            let at = centre.unwrap_or(on);
            let wall = HoleWall { at, seat: at, axis: None, ends: None, open: true, radius: 0.0, face: None, flat_support: None };
            // The rim of a hole that opens into a cross bore: its round face has one circular rim only, so
            // the part is joined to that rim by name and follows the hole (#34468).
            let named = matches!(pick.kind, BorePickKind::Edge)
                .then(|| pick_cylinder_face(body, pick, None))
                .flatten()
                .and_then(|round| named_bore_origin(s, placed, st, source, *component, path, &wall, round, cmd))
                // At a hole's floor the wall's end points into the material: the face's own way counts.
                .filter(|origin| points_along(s, origin, placed.path_transform(*component, path), normal.vec(), cmd))
                .map(SeatOrigin::Named);
            return Ok((wall, path.clone(), named.unwrap_or(SeatOrigin::At(Some(normal.vec())))));
        }
    }
    Err(bad(cmd, format!("pick {} must be on a cylindrical face, rim, or flat face", index + 1)))
}

/// Whether the named origin's z points along `outward`, a world direction at the placement `at`.
fn points_along(s: &Session, origin: &Value, at: Option<solidcraft_doc::Mat>, outward: Vec3, cmd: &str) -> bool {
    let Some(inv) = at.and_then(|m| solidcraft_doc::mat_inverse(&m)) else { return false };
    let want: [f64; 3] = solidcraft_doc::apply_vector(&inv, outward).into();
    super::joints::origin_param(s, Some(origin), cmd)
        .ok()
        .and_then(|o| solidcraft_doc::joints::resolve_origin(&s.doc, &s.model.state(), &o).ok())
        .is_some_and(|m| solidcraft_kernel::points::same_direction([m[2][0], m[2][1], m[2][2]], want))
}

/// The centre of the circle `edge` lies on, when the whole loop of face `face` that holds it is
/// arcs of that circle.
fn round_loop_centre(body: &solidcraft_kernel::Body, face: usize, edge: usize) -> Option<Vec3> {
    let circle = solidcraft_kernel::edge_circle(body, edge)?;
    let on_circle = |e: usize| {
        let tol = body.edge_tolerance(e).unwrap_or(0.0).max(body.tolerance());
        solidcraft_kernel::edge_circle(body, e).is_some_and(|c| (c.center - circle.center).len() <= tol && (c.radius - circle.radius).abs() <= tol)
    };
    body.topology()
        .face_loops(face)?
        .iter()
        .any(|l| {
            matches!(l, TopoLoop::Edges(edges)
                if edges.iter().any(|&(e, _)| e as usize == edge) && edges.iter().all(|&(e, _)| on_circle(e as usize)))
        })
        .then_some(circle.center)
}

/// The cylindrical face a bore pick is on: the face itself, or the round one of the picked rim's faces.
fn pick_cylinder_face(body: &solidcraft_doc::ModelBody, pick: &BorePick, of_radius: Option<f64>) -> Option<usize> {
    let faces = match pick.kind {
        BorePickKind::Face => vec![pick.index],
        BorePickKind::Edge => body.body.topology().edge_faces(pick.index),
    };
    faces.into_iter().find(|&face| {
        matches!(solidcraft_kernel::face_surface(&body.body, face), Some(solidcraft_kernel::FaceSurface::Cylinder { radius, .. }) if of_radius.is_none_or(|r| (radius - r).abs() <= 1e-9 * r.max(1.0)))
    })
}

#[allow(clippy::too_many_arguments)]
fn named_bore_origin(
    s: &Session,
    placed: &solidcraft_doc::Document,
    st: &solidcraft_doc::ModelState,
    source: &str,
    component: u64,
    path: &[u64],
    wall: &HoleWall,
    face: usize,
    cmd: &str,
) -> Option<Value> {
    let source_body = st.body(source)?;
    let circle = solidcraft_doc::naming::face_names(source_body).get(face).filter(|n| !n.is_empty()).cloned()?;
    let inv = placed.path_transform(component, path).and_then(|m| solidcraft_doc::mat_inverse(&m))?;
    let at = solidcraft_doc::apply_point(&inv, wall.at);
    let mut snap = solidcraft_doc::joints::Snap::CircleCenter {
        pick: at,
        face: Some(circle.clone()),
        end: None,
        past_chamfer: wall.flat_support.is_some(),
        x: None,
    };
    solidcraft_doc::joints::pin_end(placed, st, component, &mut snap);
    // A round face with one circular rim only (a hole into a cross bore) has no two rims to pin an end by.
    // That rim must be where the part is seated: under a curved mouth the one circle is the hole's floor.
    let lone_rim = solidcraft_kernel::cylinder_between_rims(&source_body.body, face).is_none()
        && solidcraft_kernel::cone_face(&source_body.body, face).is_none();
    if matches!(snap, solidcraft_doc::joints::Snap::CircleCenter { end: None, .. })
        && let Some(single) = solidcraft_doc::joints::single_rim_end(placed, st, component, at, &circle)
    {
        snap = single;
    }
    let solidcraft_doc::joints::Snap::CircleCenter { face: Some(circle), end: Some(end), .. } = snap else {
        return None;
    };
    let origin = BoreOrigin {
        body: source.to_string(),
        occurrence: path.last().copied().unwrap_or(0),
        path: path.to_vec(),
        circle,
        end,
        past_chamfer: wall.flat_support.is_some(),
    };
    let value = reply(cmd, &origin).ok()?;
    let resolved = super::joints::origin_param(s, Some(&value), cmd).ok()?;
    (!lone_rim || super::joints::same_place(s, &resolved, at)).then_some(value)
}

/// [`hole_wall_in`] for a single pick, reading the scene itself.
#[cfg(test)]
fn hole_wall(s: &Session, a: Vec3) -> Result<Option<(HoleWall, Vec<u64>)>> {
    hole_wall_in(hole_scene(s).as_ref(), a)
}

/// The world and each placed body's occurrence path, which picks in world coordinates (including
/// rims on already placed standard parts) look at: computed once for all the picks of a call.
type HoleScene = (std::sync::Arc<solidcraft_doc::ModelState>, std::collections::HashMap<String, Vec<u64>>);

fn hole_scene(s: &Session) -> Option<HoleScene> {
    #[cfg(test)]
    HOLE_SCENES.with(|n| n.set(n.get() + 1));
    let world = s.world_state().ok()?;
    let st = s.model.state();
    let placed = s.placed_document();
    let paths = placed.body_frames_with_source(&st).into_iter().map(|(name, _, _, path, _)| (name, path)).collect();
    Some((world, paths))
}

#[cfg(test)]
thread_local!(static HOLE_SCENES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });

/// The wall of the hole at `a`, a little in from the picked rim, and whether that rim is an open
/// end of the hole: the centre of its rim lies in free space. Also returns the exact occurrence
/// path of the placed body whose cylindrical face was hit. Refuses a coordinate pick that is
/// equidistant from multiple distinct holes. Without a scene (the world could not be read), no
/// hole is found.
fn hole_wall_in(scene: Option<&HoleScene>, a: Vec3) -> Result<Option<(HoleWall, Vec<u64>)>> {
    // Project `a` onto the exact cylindrical wall `c`, inset slightly from either rim so
    // `joint.create` binds to the cylinder cleanly.
    let project = |c: solidcraft_kernel::CylinderFace| -> Option<Vec3> {
        cad_geom::cylinder::wall_point(a.into(), c.axis_point.into(), Vec3::from(c.axis).into(), c.radius, c.start, c.end).map(Vec3::from)
    };
    let Some((world, body_paths)) = scene else {
        return Ok(None);
    };
    let dirs = [Vec3::Z * -1.0, Vec3::Z, Vec3::X, Vec3::X * -1.0, Vec3::Y, Vec3::Y * -1.0];
    let steps = [0.2, 0.5, 1.0, 2.0];
    // Only B-rep bodies a probe can reach are inspected, each through a copy that keeps its mesh
    // if a fallback needs one, leaving mesh bodies and distant bodies untouched (#6552, #27268).
    let reach = steps.iter().copied().fold(0.0, f64::max);
    let bodies: Vec<_> = world
        .bodies
        .iter()
        .enumerate()
        .filter(|(_, b)| {
            if b.body.is_mesh() {
                return false;
            }
            let tol = b.display_tol().max(1e-3);
            b.body.exact_bounds().map_or(true, |bb| bb.inflated(reach + tol + 2.0 * b.body.tolerance()).contains(a))
        })
        .map(|(i, b)| (b.body.keeping_meshes(), b.display_tol().max(1e-3), body_paths.get(&b.name).cloned().unwrap_or_default(), i))
        .collect();
    // Check exact trimmed cylindrical faces within display tolerance at `a` first so picks on a
    // tessellated display mesh (slightly off the mathematical cylinder), tilted walls, thin
    // walls, and rims resolve cleanly, and genuinely equidistant distinct bores are refused.
    let mut direct_hits: Vec<(f64, HoleWall, Vec<u64>)> = Vec::new();
    for (b, tol, path, index) in &bodies {
        let mut found_on_body = false;
        let mut needs_mesh_fallback = false;
        match b.faces_within(a, *tol) {
            Ok(near_faces) => {
                for (face, dist) in near_faces {
                    if let Some(c) = solidcraft_kernel::cylinder_between_rims(b, face) {
                        let v = a - c.axis_point;
                        let along = v.dot(c.axis);
                        let radial_err = ((v - c.axis * along).len() - c.radius).abs();
                        if radial_err <= *tol
                            && along >= c.start - *tol
                            && along <= c.end + *tol
                            && let Some(q) = project(c)
                        {
                            let wall = HoleWall { face: Some((*index, face)), ..wall_from_cylinder(b, c, q) };
                            direct_hits.push((dist, wall, path.clone()));
                            found_on_body = true;
                        }
                    } else if matches!(solidcraft_kernel::face_surface(b, face), Some(solidcraft_kernel::FaceSurface::Cylinder { .. })) {
                        needs_mesh_fallback = true;
                    }
                }
            }
            Err(_) => needs_mesh_fallback = true,
        }
        if !found_on_body
            && needs_mesh_fallback
            && let Some(c) = solidcraft_doc::kernel::cylinder_face_at(b, a)
        {
            let v = a - c.axis_point;
            let along = v.dot(c.axis);
            let radial_err = ((v - c.axis * along).len() - c.radius).abs();
            if radial_err <= *tol
                && along >= c.start - *tol
                && along <= c.end + *tol
                && let Some(q) = project(c)
            {
                direct_hits.push((c.off(a), wall_from_cylinder(b, c, q), path.clone()));
            }
        }
    }
    if !direct_hits.is_empty() {
        return nearest_hole(direct_hits);
    }
    // A pick deep inside a shaft, nearer its axis than its wall, names the hole the shaft stands in, not
    // the shaft, whose wall a step of its radius lands on (an M4 bolt's 2 mm).
    let in_shaft =
        |c: &solidcraft_kernel::CylinderFace| !c.internal && cad_geom::vec_geom::line_point_distance(c.axis_point, c.axis.vec(), a) < 0.5 * c.radius;
    for step in steps {
        for (b, _, path, _) in &bodies {
            for d in dirs {
                let q = a + d * step;
                if let Some(c) = solidcraft_doc::kernel::cylinder_face_at(b, q).filter(|c| !in_shaft(c)) {
                    let v = q - c.axis_point;
                    let along = v.dot(c.axis);
                    let on_wall = ((v - c.axis * along).len() - c.radius).abs() < 1e-3 && along > c.start && along < c.end;
                    if on_wall {
                        return Ok(Some((wall_from_cylinder(b, c, q), path.clone())));
                    }
                }
            }
        }
    }
    Ok(None)
}

/// The hole `a` lies on the axis of, by the rim nearest `a`; where the bores of a stepped hole meet,
/// the narrowest one, whose rim is the seat a head or a nut rests on. For a pick at the centre of a
/// hole that something else stands in, where the nearest body is not the one with the hole.
fn hole_centred_at(scene: Option<&HoleScene>, a: Vec3) -> Result<Option<(HoleWall, Vec<u64>)>> {
    let Some((world, body_paths)) = scene else {
        return Ok(None);
    };
    let mut hits = Vec::new();
    for (index, b) in world.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh()) {
        let tol = b.display_tol().max(1e-3);
        if b.body.exact_bounds().is_ok_and(|bb| !bb.inflated(tol + 2.0 * b.body.tolerance()).contains(a)) {
            continue;
        }
        for face in 0..b.body.face_count() {
            // Its rims are asked for only where `a` is on its axis: that question reads the whole body.
            let Some(solidcraft_kernel::FaceSurface::Cylinder { origin, axis, .. }) = solidcraft_kernel::face_surface(&b.body, face) else {
                continue;
            };
            if cad_geom::vec_geom::line_point_distance(origin, axis.vec(), a) > 2.0 * tol {
                continue;
            }
            let Some(c) = solidcraft_kernel::cylinder_between_rims(&b.body, face).filter(|c| c.internal) else { continue };
            let near =
                cad_geom::cylinder::rim_centred_near(a.into(), c.axis_point.into(), Vec3::from(c.axis).into(), c.radius, [c.start, c.end], tol);
            if let Some((dist, q)) = near {
                // (kept with its face: the hole's size is that face's, whichever other wall lies there)
                let wall = HoleWall { face: Some((index, face)), ..wall_from_cylinder(&b.body, c, Vec3::from(q)) };
                hits.push((dist, wall, body_paths.get(&b.name).cloned().unwrap_or_default()));
            }
        }
    }
    hits.sort_by(|(_, a, _), (_, b, _)| a.radius.total_cmp(&b.radius));
    nearest_hole(hits)
}

/// The hole of the nearest hits `(distance, wall, path)`, one hole counted once (its open end
/// kept over a blind floor); several distinct holes at that distance are refused.
fn nearest_hole(hits: Vec<(f64, HoleWall, Vec<u64>)>) -> Result<Option<(HoleWall, Vec<u64>)>> {
    let min_dist = hits.iter().map(|(d, _, _)| *d).fold(f64::INFINITY, f64::min);
    let tie_tol = 1e-6;
    let mut tied: Vec<(HoleWall, Vec<u64>)> = Vec::new();
    for (dist, wall, path) in hits {
        if dist <= min_dist + tie_tol {
            if let Some(prior) = tied.iter_mut().find(|(w, _)| w.same_hole(&wall)) {
                if !prior.0.open && wall.open {
                    // (with its path: the hole may lie in another placement)
                    *prior = (wall, path);
                }
            } else {
                tied.push((wall, path));
            }
        }
    }
    if tied.len() > 1 {
        return Err(bad("parts.insert (Insert Fastener)", "ambiguous `at` pick: equidistant from multiple holes (select the hole face or edge)"));
    }
    Ok(tied.into_iter().next())
}

/// For a countersunk head: the bore under the countersink whose cone or outer rim `a` lies on,
/// as [`picked_wall`] reads a structured pick there, so the head's cone goes into the countersink
/// instead of onto the face at the pick or onto the countersink's outer rim. `None` when `a` is on
/// no countersink (or the world could not be read).
fn countersink_wall_in(scene: Option<&HoleScene>, a: Vec3) -> Result<Option<(HoleWall, Vec<u64>)>> {
    let Some((world, body_paths)) = scene else {
        return Ok(None);
    };
    let mut hits = Vec::new();
    for b in world.bodies.iter().filter(|b| !b.body.is_mesh()) {
        let tol = b.display_tol().max(1e-3);
        if b.body.exact_bounds().is_ok_and(|bb| !bb.inflated(tol + 2.0 * b.body.tolerance()).contains(a)) {
            continue;
        }
        let Ok(near_faces) = b.body.faces_within(a, tol) else { continue };
        for (face, dist) in near_faces {
            let Some((_, bore, _)) = countersink_bore(&b.body, face) else { continue };
            // A point on the bore's wall just below the countersink: its circle is the seat.
            let q = cad_geom::cylinder::wall_point(a.into(), bore.axis_point.into(), Vec3::from(bore.axis).into(), bore.radius, bore.start, bore.end);
            if let Some(q) = q.map(Vec3::from) {
                hits.push((dist, wall_from_cylinder(&b.body, bore, q), body_paths.get(&b.name).cloned().unwrap_or_default()));
            }
        }
    }
    if hits.is_empty() {
        return Ok(None);
    }
    nearest_hole(hits)
}

/// For a part that is not countersunk: the outer rim of the countersink or chamfer whose cone `a`
/// lies on, over a bore (as [`countersink_bore`] finds it). The seat is that rim's centre, and the
/// third value the way out of the hole there: the cone's axis, which runs from its narrow rim to its
/// wide one. A part wide enough to rest on the face around the hole is seated there first
/// ([`flat_seat_at`]); a narrower one still sits at the hole's mouth, facing out. `None` when `a`
/// is on no such cone, when it is on the bore's wall as well (a point on the narrow rim picks the
/// bore), or when it is as near to another hole: the caller then reads the point as before.
fn countersink_mouth_in(scene: Option<&HoleScene>, a: Vec3) -> Option<(HoleWall, Vec<u64>, Vec3)> {
    let (world, body_paths) = scene?;
    let mut hits = Vec::new();
    for b in world.bodies.iter().filter(|b| !b.body.is_mesh()) {
        let tol = b.display_tol().max(1e-3);
        if b.body.exact_bounds().is_ok_and(|bb| !bb.inflated(tol + 2.0 * b.body.tolerance()).contains(a)) {
            continue;
        }
        let Ok(near_faces) = b.body.faces_within(a, tol) else { continue };
        for &(face, dist) in &near_faces {
            let Some((bore, ..)) = countersink_bore(&b.body, face) else { continue };
            if near_faces.iter().any(|&(other, _)| other == bore) {
                continue;
            }
            let Some((cone, _)) = solidcraft_kernel::cone_face(&b.body, face) else { continue };
            let out = Vec3::from(cone.axis);
            let centre = cone.axis_point + out * cone.end;
            // The cone's own stretch of the axis, from its narrow rim (the bore's end) to its wide one:
            // a pick on the bore's wall names the same hole, one on the cone at the hole's other end does not
            // ([`HoleWall::same_hole`]).
            let ends = Some([cone.axis_point + out * cone.start, centre]);
            let wall = HoleWall { at: centre, seat: centre, axis: Some(out), ends, open: true, radius: 0.0, face: None, flat_support: None };
            hits.push((dist, wall, body_paths.get(&b.name).cloned().unwrap_or_default()));
        }
    }
    let (wall, path) = nearest_hole(hits).ok().flatten()?;
    Some((wall, path, wall.axis?))
}

/// Keep the first pick's position in the batch. Prefer an open end over a blind floor.
fn add_seat<K: PartialEq, T>(seats: &mut Vec<(usize, K, HoleWall, T)>, index: usize, key: K, wall: HoleWall, details: T) {
    if let Some((_, _, prior, extra)) = seats.iter_mut().find(|(_, k, w, _)| *k == key && w.same_hole(&wall)) {
        if !prior.open && wall.open {
            *prior = wall;
            *extra = details;
        }
    } else {
        seats.push((index, key, wall, details));
    }
}

fn wall_from_cylinder(body: &solidcraft_kernel::Body, c: solidcraft_kernel::CylinderFace, q: Vec3) -> HoleWall {
    let axis = Vec3::from(c.axis);
    let along = (q - c.axis_point).dot(axis);
    let end = if along - c.start < c.end - along { c.start } else { c.end };
    // At an open rim the centre lies in free space; at a blind floor it lies on the face.
    let rim_center = c.axis_point + axis * end;
    HoleWall {
        at: q,
        seat: c.axis_point + axis * along,
        axis: Some(axis),
        ends: Some([c.axis_point + axis * c.start, c.axis_point + axis * c.end]),
        open: matches!(body.classify_point(rim_center), Ok(solidcraft_kernel::PointClass::Outside)),
        radius: c.radius,
        face: None,
        flat_support: None,
    }
}

/// Follow the narrow rim of an internal cone to the bore that shares it.
/// A blind drill tip meets the bore only at its wide rim.
fn countersink_bore(body: &solidcraft_kernel::Body, face: usize) -> Option<(usize, solidcraft_kernel::CylinderFace, Vec3)> {
    let (cone, _) = solidcraft_kernel::cone_face(body, face).filter(|(cone, _)| cone.internal)?;
    let topology = body.topology();
    for index in solidcraft_kernel::face_edge_indices(body, face) {
        let edge_tolerance = body.edge_tolerance(index)?;
        let Some(rim) = solidcraft_kernel::edge_circle(body, index) else { continue };
        let tolerance = edge_tolerance.max(body.tolerance());
        if rim.radius + tolerance >= cone.radius {
            continue;
        }
        for u in topology.edge_uses(index)? {
            let neighbour = u.face as usize;
            if neighbour != face
                && let Some(bore) = solidcraft_kernel::cylinder_between_rims(body, neighbour)
                && bore.internal
                && (bore.radius - rim.radius).abs() <= tolerance
            {
                return Some((neighbour, bore, rim.start));
            }
        }
    }
    None
}

/// [`countersink_bore`] from any cone of a chamfer made in several steps: in over the narrow rim of
/// each internal cone to the next one, down to the cone that meets the bore.
fn stepped_countersink_bore(body: &solidcraft_kernel::Body, mut face: usize) -> Option<(usize, solidcraft_kernel::CylinderFace, Vec3)> {
    let topology = body.topology();
    loop {
        if let Some(seat) = countersink_bore(body, face) {
            return Some(seat);
        }
        let (cone, _) = solidcraft_kernel::cone_face(body, face).filter(|(cone, _)| cone.internal)?;
        // Each cone is narrower than the one before, so the walk ends.
        face = solidcraft_kernel::face_edge_indices(body, face).into_iter().find_map(|edge| {
            let rim = solidcraft_kernel::edge_circle(body, edge)?;
            let tolerance = body.edge_tolerance(edge)?.max(body.tolerance());
            if rim.radius + tolerance >= cone.radius {
                return None;
            }
            topology.edge_uses(edge)?.map(|u| u.face as usize).find(|&next| {
                next != face
                    && solidcraft_kernel::cone_face(body, next)
                        .is_some_and(|(inner, _)| inner.internal && (inner.radius - rim.radius).abs() <= tolerance)
            })
        })?;
    }
}

/// A structured pick identifies the surface and placement, including coincident copies.
fn picked_wall(body: &solidcraft_doc::ModelBody, pick: &BorePick, require_internal: bool) -> Option<(HoleWall, usize)> {
    let tol = body.display_tol().max(1e-6);
    let faces: Vec<usize> = match pick.kind {
        BorePickKind::Face => vec![pick.index],
        BorePickKind::Edge => {
            let rim = solidcraft_kernel::edge_circle(&body.body, pick.index)?;
            let v = pick.point.0 - rim.center;
            if v.dot(rim.axis).abs() > tol || (v.len() - rim.radius).abs() > tol {
                return None;
            }
            body.body.topology().edge_uses(pick.index)?.map(|u| u.face as usize).collect()
        }
    };
    let on_face = |face| body.body.point_lies_on_face(face, pick.point.0, tol).ok().flatten();
    // A recessed countersink shares its outer rim with the wider cylinder above it.
    // Either pick on the countersink refers to the narrower bore below.
    let countersink = faces.iter().find_map(|&face| {
        let seat = countersink_bore(&body.body, face)?;
        on_face(face)?;
        Some(seat)
    });
    let found = countersink.or_else(|| {
        faces.into_iter().find_map(|face| {
            let c = solidcraft_kernel::cylinder_between_rims(&body.body, face).filter(|c| !require_internal || c.internal)?;
            Some((face, c, on_face(face)?))
        })
    });
    // The outer cone of a chamfer in steps meets no bore itself.
    let stepped = || {
        let face = matches!(pick.kind, BorePickKind::Face).then_some(pick.index)?;
        on_face(face)?;
        stepped_countersink_bore(&body.body, face)
    };
    let (face, c, on) = found.or_else(stepped)?;
    let along = (on - c.axis_point).dot(c.axis);
    // A point just inside the wall makes a rim pick unambiguous for the circle joint.
    let inset = (c.end - c.start).min(1.0) * 0.1;
    let q = on + c.axis * (along.clamp(c.start + inset, c.end - inset) - along);
    Some((wall_from_cylinder(&body.body, c, q), face))
}

/// A hole drilled into a curved surface has no circle at its mouth, so its wall is not one
/// "between rims". A wall all round the axis is still a hole: a flat head comes to rest on the
/// outermost points of the mouth's edge (#30194). The second value is the way out of the hole.
fn curved_mouth(body: &solidcraft_doc::ModelBody, pick: &BorePick) -> Option<(HoleWall, Vec3)> {
    let tol = body.display_tol().max(1e-6);
    let faces = match pick.kind {
        BorePickKind::Face => vec![pick.index],
        BorePickKind::Edge => body.body.topology().edge_faces(pick.index),
    };
    let query = solidcraft_kernel::query::Query::of(&body.body);
    faces.into_iter().find_map(|face| {
        let Some(solidcraft_kernel::FaceSurface::Cylinder { origin, axis, radius }) = solidcraft_kernel::face_surface(&body.body, face) else {
            return None;
        };
        body.body.point_lies_on_face(face, pick.point.0, tol).ok().flatten()?;
        let axis = axis.vec();
        // How far along the axis the face's own edges reach: the curved mouth's outermost points.
        let (start, end) = solidcraft_kernel::face_edge_indices(&body.body, face)
            .into_iter()
            .filter_map(|edge| query.edge_points(edge, 1e-3))
            .flatten()
            .map(|(_, p)| cad_geom::cylinder::station(p.into(), origin.into(), axis.into()))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), s| (low.min(s), high.max(s)));
        if end <= start {
            return None;
        }
        let radials = cad_geom::cylinder::quarter_radials(axis.into(), radius).map(Vec3::from);
        let [u, ..] = radials;
        let middle = origin + axis * ((start + end) / 2.0);
        // A straight edge shared with another face: the wall is opened along its length.
        let opened = solidcraft_kernel::face_edge_indices(&body.body, face)
            .into_iter()
            .any(|edge| query.edge_is_line(edge) && query.edge_faces(edge).into_iter().any(|other| other != face));
        if opened {
            return None;
        }
        // A slot's end or a rounded corner goes only part of the way round, and a hole has air
        // inside its wall and material behind it (a boss the other way about).
        if radials.into_iter().any(|r| body.body.point_lies_on_face(face, middle + r, tol).ok().flatten().is_none()) {
            return None;
        }
        let at = |scale: f64| body.body.classify_point(middle + u * scale);
        let behind = (0.05 / radius).min(0.01);
        if !matches!(at(1.0 - behind), Ok(solidcraft_kernel::PointClass::Outside))
            || !matches!(at(1.0 + behind), Ok(solidcraft_kernel::PointClass::Inside))
        {
            return None;
        }
        let along = cad_geom::cylinder::station(pick.point.0.into(), origin.into(), axis.into());
        let (end_at, outward) = [(start, axis * -1.0), (end, axis)]
            .into_iter()
            // A mouth has air beyond it. A drill point also leaves the centre of its rim in air,
            // with material a little further on.
            .filter(|(end_at, outward)| {
                [0.0, 0.75, 1.1, 1.5].into_iter().all(|radii| {
                    let beyond = origin + axis * *end_at + *outward * (radius * radii);
                    matches!(body.body.classify_point(beyond), Ok(solidcraft_kernel::PointClass::Outside))
                })
            })
            .min_by(|a, b| (a.0 - along).abs().total_cmp(&(b.0 - along).abs()))?;
        let seat = origin + axis * end_at;
        let ends = Some([origin + axis * start, origin + axis * end]);
        Some((HoleWall { at: seat, seat, axis: Some(axis), ends, open: true, radius, face: None, flat_support: None }, outward))
    })
}

fn resolve_seats(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parts.seats";
    let args: PartsSeatsParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    if args.picks.is_empty() || args.picks.len() > MAX_HOLES {
        return Err(bad(cmd, "`picks` takes 1 to 1000 bore wall or rim picks"));
    }
    if args.countersunk_shank_diameter.is_some_and(|d| !d.is_finite() || d <= 0.0) {
        return Err(bad(cmd, "`countersunk_shank_diameter` must be positive"));
    }
    let world = s.world_state()?;
    let st = s.model.state();
    let placed = s.placed_document();
    let placements = placed.body_frames_with_source(&st);
    let mut distinct = Vec::new();
    for (i, pick) in args.picks.iter().enumerate() {
        let body = world.body(&pick.body).ok_or_else(|| bad(cmd, format!("no body `{}`", pick.body)))?;
        let (wall, face) = picked_wall(body, pick, true).ok_or_else(|| bad(cmd, format!("pick {} must be on a bore wall or its rim", i + 1)))?;
        add_seat(&mut distinct, i, &pick.body, wall, face);
    }
    let mut seats = Vec::new();
    for (pick_index, body, wall, face) in distinct {
        let (_, source, component, path, _) =
            placements.iter().find(|(name, ..)| name == body).ok_or_else(|| bad(cmd, "the picked placement is missing"))?;
        let source_body = st.body(source).ok_or_else(|| bad(cmd, "the picked bore body is missing"))?;
        let circle = solidcraft_doc::naming::face_names(source_body)
            .get(face)
            .filter(|n| !n.is_empty())
            .cloned()
            .ok_or_else(|| bad(cmd, "the bore needs a named cylindrical wall"))?;
        let inv = placed
            .path_transform(*component, path)
            .and_then(|m| solidcraft_doc::mat_inverse(&m))
            .ok_or_else(|| bad(cmd, "invalid bore placement"))?;
        let mut snap = solidcraft_doc::joints::Snap::CircleCenter {
            pick: solidcraft_doc::apply_point(&inv, wall.at),
            face: Some(circle),
            end: None,
            past_chamfer: false,
            x: None,
        };
        solidcraft_doc::joints::pin_end(&placed, &st, *component, &mut snap);
        let solidcraft_doc::joints::Snap::CircleCenter { face: Some(circle), end: Some(end), .. } = snap else {
            return Err(bad(cmd, "the bore needs a named end face"));
        };
        let origin =
            BoreOrigin { body: source.clone(), occurrence: path.last().copied().unwrap_or(0), path: path.clone(), circle, end, past_chamfer: false };
        let resolved = super::joints::origin_param(s, Some(&reply(cmd, &origin)?), cmd)?;
        let m = placed.origin_world(&st, &resolved)?;
        seats.push(BoreSeat {
            pick_index,
            origin,
            point: [m[3][0], m[3][1], m[3][2]],
            normal: [m[2][0], m[2][1], m[2][2]],
            x_dir: [m[0][0], m[0][1], m[0][2]],
            shank_offset: wall.shank_offset(args.countersunk_shank_diameter),
        });
    }
    reply(cmd, PartsSeats { seats, param_warnings: Vec::new() })
}

fn shape_len(sh: &Shape) -> Option<f64> {
    match sh {
        Shape::Screw { len, .. } | Shape::Rod { len, .. } | Shape::Shoulder { len, .. } => Some(*len),
        Shape::TeeNut { h, .. } => Some(*h),
        Shape::WeldOn(m) => m.len,
        _ => None,
    }
}

/// Building the replacement runs several feature commands. Keep their intermediate history
/// and any failed build on a scratch session; the outer command records one complete undo.
fn resize_atomic(s: &mut Session, p: &Value) -> Result<Value> {
    let mut computed = s.scratch();
    let result = match weld_on_component(s, p) {
        Some(comp) => resize_weld_on(&mut computed, comp, p)?,
        None => resize(&mut computed, p)?,
    };
    computed.undo.clear();
    computed.active_component = s.active_component;
    computed.active_occurrence_path = s.active_occurrence_path.clone();
    computed.active_sketch = s.active_sketch.filter(|id| computed.doc.feature(*id).is_some());
    computed.sketching_view = computed.active_sketch.and(s.sketching_view);
    s.accept_computed(computed)?;
    Ok(result)
}

/// The weld-on part a `parts.resize` names, when it is one.
fn weld_on_component(s: &Session, p: &Value) -> Option<u64> {
    let key = match p.get("component")? {
        Value::Number(n) => n.to_string(),
        Value::String(x) => x.clone(),
        _ => return None,
    };
    s.doc.resolve_component(&key).ok().flatten().filter(|c| s.doc.weld_parts.contains_key(c))
}

/// A weld-on part changes size together with its weld: `weld.part.edit` does both.
fn resize_weld_on(s: &mut Session, comp: u64, p: &Value) -> Result<Value> {
    let cmd = "parts.resize";
    let part = s.doc.parts.get(&comp).cloned().ok_or_else(|| bad(cmd, "that component is not a standard part"))?;
    let mut edit = json!({"component": comp});
    for key in ["size", "typed", "length", "thread"] {
        if let Some(v) = p.get(key).filter(|v| !v.is_null()) {
            edit[key] = v.clone();
        }
    }
    run(s, "weld.part.edit", edit)?;
    let name = s.doc.components.iter().find(|c| c.id == comp).map_or_else(String::new, |c| c.name.clone());
    let now = s.doc.parts.get(&comp).cloned().unwrap_or(part);
    let thread = threaded(&now.family).then(|| ThreadMode::of(&now).id().to_string());
    reply(cmd, ResizedPart { component: comp, name, size: now.size, length: now.length, thread, param_warnings: Vec::new() })
}

/// A placement renamed to `{name}:{k}` that meets another component's placement of that name takes the
/// first free number, as `add_occurrence` does (a name lookup takes the first match).
pub(super) fn free_placement_names(d: &mut solidcraft_doc::Document, comp: u64, name: &str) {
    let mut taken: std::collections::HashSet<String> = d.occurrences.iter().filter(|o| o.component != comp).map(|o| o.name.clone()).collect();
    for i in 0..d.occurrences.len() {
        if d.occurrences[i].component != comp {
            continue;
        }
        let Some(k) = d.occurrences[i].name.strip_prefix(name).and_then(|r| r.strip_prefix(':')).map(str::to_string) else { continue };
        if k.is_empty() || !k.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let mut candidate = d.occurrences[i].name.clone();
        let mut n = 0u64;
        while taken.contains(&candidate) {
            n += 1;
            candidate = format!("{name}:{n}");
        }
        taken.insert(candidate.clone());
        d.occurrences[i].name = candidate;
    }
}

/// Each of features `ids` with its kind, in timeline order.
pub(super) fn feature_kinds(s: &Session, ids: &[u64]) -> Vec<(u64, &'static str)> {
    s.doc.features.iter().filter(|f| ids.contains(&f.id)).map(|f| (f.id, f.kind.type_name())).collect()
}

/// Which of `new` stands in for each of `old`, features a command deleted and built again: the
/// n-th feature of a kind for the n-th of that kind. One with no counterpart is left out.
pub(super) fn same_kinds_map(old: &[(u64, &'static str)], new: &[(u64, &'static str)]) -> std::collections::BTreeMap<u64, u64> {
    let mut map = std::collections::BTreeMap::new();
    let mut taken: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for (id, kind) in old {
        let nth = taken.entry(kind).or_insert(0);
        if let Some((made, _)) = new.iter().filter(|(_, k)| k == kind).nth(*nth) {
            map.insert(*id, *made);
        }
        *nth += 1;
    }
    map
}

/// What a sketch among a command's features draws: how many points, which curves in which order,
/// and the features built on it. Faces are named after the curves, so two builds of a part with
/// the same outlines give a name the same meaning.
pub(super) struct Outline {
    sketch: u64,
    shape: (usize, Vec<(String, std::mem::Discriminant<solidcraft_sketch::CurveKind>)>),
    users: Vec<u64>,
}

/// The outlines of the sketches among `ids`.
pub(super) fn outlines(s: &Session, ids: &[u64]) -> Vec<Outline> {
    s.doc
        .features
        .iter()
        .filter(|f| ids.contains(&f.id))
        .filter_map(|f| {
            let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &f.kind else { return None };
            let curves = sketch.curves.iter().map(|c| (c.id.clone(), std::mem::discriminant(&c.kind))).collect();
            let users = s.doc.features.iter().filter(|u| u.kind.input_sketches().contains(&f.id)).map(|u| u.id).collect();
            Some(Outline { sketch: f.id, shape: (sketch.points.len(), curves), users })
        })
        .collect()
}

/// Features a command deleted and built again: which stands in for which, by id (every other for itself),
/// and the sides of an outline drawn otherwise, whose names mean another face now.
struct BuiltAgain {
    features: std::collections::BTreeMap<u64, u64>,
    sides: Vec<String>,
    /// The world with the new features, where a placement's copy is called as it was.
    world: std::sync::Arc<solidcraft_doc::ModelState>,
    state: std::sync::Arc<solidcraft_doc::ModelState>,
}

impl BuiltAgain {
    /// What the face or edge `name` is called now. An edge is named after both its faces, so the side of an outline
    /// may come second.
    fn name(&self, name: &str) -> Option<String> {
        if self.sides.iter().any(|side| name.contains(side.as_str())) {
            return None;
        }
        super::component_clone_assembly::face_name(name, &self.features, &std::collections::BTreeMap::new())
    }
}

impl BuiltAnew for BuiltAgain {
    fn world(&self) -> &solidcraft_doc::ModelState {
        &self.world
    }

    /// Its name can have changed with its feature: Edit Gear makes a new body.
    fn body(&self, body: &str, maker: Option<u64>) -> Option<BodyNow> {
        let maker = maker.or_else(|| self.state.body(body).map(|b| b.feature))?;
        let now = *self.features.get(&maker)?;
        if now == maker {
            return Some((body.to_string(), now));
        }
        let mut made = self.state.bodies.iter().filter(|b| b.feature == now).map(|b| &b.name);
        let name = match (made.next(), made.next()) {
            (Some(only), None) => only.clone(),
            _ => body.to_string(),
        };
        Some((name, now))
    }

    fn face(&self, body: &str, maker: Option<u64>, name: &str, _near: Vec3) -> Option<(BodyNow, String)> {
        let name = self.name(name)?;
        // An edge's and a corner's faces stand in the order of their names, which the new ids can change.
        let name = match solidcraft_doc::persistent_name::EdgeName::parse(&name) {
            Ok(edge) if edge.faces.len() > 1 => {
                let mut faces: Vec<String> = edge.faces.iter().map(ToString::to_string).collect();
                faces.sort();
                let tie = edge.tie.map(|k| format!("~{k}")).unwrap_or_default();
                format!("{}{tie}", faces.join("|"))
            }
            _ => name,
        };
        Some((self.body(body, maker)?, name))
    }

    /// By its name alone, so no other edge that ends where it ends can be taken for it.
    fn edge(&self, body: &str, maker: Option<u64>, name: &str, _picked: Option<Vec3>) -> Option<(BodyNow, String)> {
        self.face(body, maker, name, Vec3::ZERO)
    }

    /// Named by its faces, as an edge is.
    fn vertex(&self, body: &str, name: &str) -> Option<(BodyNow, String)> {
        self.face(body, None, name, Vec3::ZERO)
    }
}

/// Joints, named joint origins and coupling radii picked on the faces of features a command
/// deleted and built again (`old` for `new`, each in timeline order), and the face colours, named
/// selections and annotations on them, go to the new faces, whose names carry the new feature ids.
/// Faces starting with `renumbered` are left as they are (and so reported as gone): what they were
/// is now another face's name. Nothing moves over when the features are not built the same way,
/// since the n-th of a kind is then another solid.
pub(super) fn follow_rebuilt_faces(s: &mut Session, old: &[(u64, &'static str)], new: &[(u64, &'static str)], drawn: &[Outline]) {
    use solidcraft_doc::joints::{Coupling, JointOrigin, Size};
    if !old.iter().zip(new).all(|(a, b)| a.1 == b.1) {
        return;
    }
    let rebuilt = same_kinds_map(old, new);
    let mut features: std::collections::BTreeMap<u64, u64> = s.doc.features.iter().map(|f| (f.id, f.id)).collect();
    features.extend(rebuilt.iter().map(|(a, b)| (*a, *b)));
    // An outline drawn otherwise (another tooth count, a screw too short for its dog) gives its
    // curve and point ids other meanings: what names them is left to be reported as lost.
    let made: Vec<u64> = rebuilt.values().copied().collect();
    let now = outlines(s, &made);
    let mut sketches = rebuilt.clone();
    let mut sides = Vec::new();
    for old in drawn {
        if rebuilt.get(&old.sketch).is_some_and(|id| now.iter().any(|n| n.sketch == *id && n.shape == old.shape)) {
            continue;
        }
        sketches.remove(&old.sketch);
        sides.extend(old.users.iter().map(|u| format!("F{u}:side")));
    }
    let state = s.model.state();
    let again = BuiltAgain { features, sides, world: s.world_state().unwrap_or_else(|_| state.clone()), state };
    let follow = |o: &mut JointOrigin| {
        if let Some(sketch) = o.snap.sketch_feature_mut() {
            *sketch = sketches.get(sketch).copied().unwrap_or(*sketch);
        }
        if let Some(feature) = o.snap.secondary_axis_feature_mut() {
            *feature = sketches.get(feature).copied().unwrap_or(*feature);
        }
        for face in o.snap.face_names_mut() {
            if let Some(name) = again.name(face) {
                *face = name;
            }
        }
    };
    let mut assembly = s.doc.assembly.clone();
    for j in &mut assembly.joints {
        follow(&mut j.a);
        follow(&mut j.b);
    }
    for o in &mut assembly.origins {
        follow(&mut o.origin);
    }
    for c in assembly.links.iter_mut().filter_map(|l| l.coupling.as_mut()) {
        for size in c.sizes_mut() {
            if let Size::Circle(o) = size {
                follow(o);
            }
        }
        if let Coupling::Cam(c) = c
            && let Some(tip) = &mut c.tip
        {
            follow(tip);
        }
    }
    if assembly != s.doc.assembly {
        s.doc_mut().assembly = assembly;
    }
    let mut faces = s.doc.appearances.faces.clone();
    for look in &mut faces {
        if let Some((_, name)) = look.name.as_ref().and_then(|name| again.face(&look.body, None, name, look.point)) {
            look.name = Some(name);
            look.certificate = None;
        }
    }
    if faces != s.doc.appearances.faces {
        s.doc_mut().appearances.faces = faces;
    }
    follow_faces(s, &again);
}

/// A countersunk screw's seats follow a change of its size (#35494). Its seat joint holds it at
/// the point on its axis that [`countersunk_seat`] gives for its size and the hole's bore, as
/// `parts.fastener` seated it, and the size changes both the head and the shank. So each joint
/// that holds an occurrence of `comp` at the old size's seat point, its z along the axis, goes to
/// the new size's: the bore is the round face the joint's other side is on, as `st` (the design
/// before the resize rolled it back) has it, and a flat face has none. A joint at any other point
/// of the part (one made by hand) stays where it is, as does a seat whose hole has changed size
/// since, in its own feature or a later one (it is at no seat of the old size, or its face is
/// gone), or one on the mouth of a hole in a curved face, whose joint names no bore. A change of
/// length alone moves nothing.
fn reseat_countersunk(s: &mut Session, st: &solidcraft_doc::ModelState, comp: u64, old: &Shape, new: &Shape) {
    use solidcraft_doc::joints::{JointOrigin, Snap};
    let doc = &s.doc;
    // The new seat of `o`, held against `host`, where it is on the part at the old size's seat.
    let reseated = |o: &JointOrigin, host: &JointOrigin| -> Option<f64> {
        let Snap::Point { point, z: Some(z), x: None, slot_faces: None } = &o.snap else { return None };
        let on_part = doc.occurrences.iter().any(|x| x.id == o.part() && x.component == comp);
        if !on_part || point.x != 0.0 || point.y != 0.0 || z.x != 0.0 || z.y != 0.0 || z.z.abs() != 1.0 {
            return None;
        }
        let radius = match host.snap {
            Snap::CircleCenter { .. } => doc.origin_radius(st, host).ok()?,
            _ => 0.0,
        };
        let was = countersunk_seat(old, radius)?;
        if (point.z - was).abs() > 1e-9 * was.abs().max(1.0) {
            return None;
        }
        countersunk_seat(new, radius)
    };
    let moves: Vec<(usize, bool, f64)> = doc
        .assembly
        .joints
        .iter()
        .enumerate()
        .flat_map(|(i, j)| [reseated(&j.a, &j.b).map(|z| (i, true, z)), reseated(&j.b, &j.a).map(|z| (i, false, z))])
        .flatten()
        .collect();
    if moves.is_empty() {
        return;
    }
    let joints = &mut s.doc_mut().assembly.joints;
    for (i, on_a, z) in moves {
        let Some(j) = joints.get_mut(i) else { continue };
        if let Snap::Point { point, .. } = &mut (if on_a { &mut j.a } else { &mut j.b }).snap {
            point.z = z;
        }
    }
}

/// Whether `rest`, what a component's name has behind its part's library name `default`, is only what
/// [`solidcraft_doc::copy_name`] numbers copies with (` (2)`, ` (2)(3)`) or nothing: the name is then
/// as automatic as the library's.
fn is_copy_number(default: &str, rest: &str) -> bool {
    let number = |n: &str| n.strip_suffix(')').is_some_and(|n| n.parse::<u64>().is_ok_and(|i| i >= 2 && i.to_string() == n));
    let open = if default.ends_with(')') { "(" } else { " (" };
    rest.is_empty() || rest.strip_prefix(open).is_some_and(|numbers| numbers.split('(').all(number))
}

/// The name a resized part takes: the library's for the new size, with the number its copy had
/// (#36033), or the next free one when another component has that name.
fn resized_name(d: &solidcraft_doc::Document, comp: u64, default: &str, copy_number: &str) -> String {
    let name = format!("{default}{copy_number}");
    let taken = |n: &str| d.components.iter().any(|c| c.id != comp && c.name == n);
    if copy_number.is_empty() || !taken(&name) { name } else { solidcraft_doc::copy_name(default, taken) }
}

/// What building a standard part again would lose for good, by name.
#[derive(Debug, Default)]
struct Lost {
    /// Added to the part itself: a hole, a cut.
    added: Vec<String>,
    /// Built on one of the part's own sketches, in the part or in another component.
    on_sketches: Vec<String>,
}

/// What a sketch draws, and the kinds of the features built on it.
#[derive(PartialEq)]
struct Drawn {
    shape: (usize, Vec<(String, std::mem::Discriminant<solidcraft_sketch::CurveKind>)>),
    users: Vec<&'static str>,
}

fn drawn(s: &Session, ids: &[u64]) -> Vec<Drawn> {
    outlines(s, ids)
        .into_iter()
        .map(|o| {
            let on_it = s.doc.features.iter().filter(|f| ids.contains(&f.id) && o.users.contains(&f.id));
            let mut users: Vec<&'static str> = on_it.map(|f| f.kind.type_name()).collect();
            users.sort_unstable();
            Drawn { shape: o.shape, users }
        })
        .collect()
}

/// Whether each of `own` has one of `library` to itself.
fn all_among<T: PartialEq>(own: &[T], mut library: Vec<T>) -> bool {
    own.iter().all(|x| library.iter().position(|y| y == x).map(|at| library.swap_remove(at)).is_some())
}

/// The features that deleting those of the standard part `comp`, of shape `sh`, would lose for
/// good (#42548). The part is built in an empty design and the component's features are compared
/// with that one's. If each is one of the library's by kind, and each sketch by its outline and
/// what is built on it, nothing was added, whatever the order: a copy of a part whose features
/// were reordered has its ids in the new order. Otherwise they are matched by kind in the order
/// they were made, and what is left over was added. Names say nothing, they can be changed. A step
/// the part lacks is no fault: a nut from before nuts had face chamfers has two features fewer. An
/// added feature can pass for such a step if it is of the same kind and no later step of the
/// library follows it: a sketch and a revolve added to an old inch nut, which has no thread. The
/// ids can't tell them apart, they run on without a gap from the library's to those of a feature
/// made right after it.
fn lost_features(s: &Session, comp: u64, family: &str, sh: &Shape, mode: ThreadMode) -> Result<Lost> {
    let mut library = Session::default();
    match sh {
        // (its hole is drilled plain for a cut thread, and turned with its countersinks otherwise)
        Shape::WeldOn(made) if mode == ThreadMode::Modeled => leaving_evaluation(&mut library, DRAWING, |s| weld_on::build::before_cut(s, made))?,
        _ => build(&mut library, family, sh, ThreadMode::Cosmetic, None)?,
    }
    let library_ids: Vec<u64> = library.doc.features.iter().map(|f| f.id).collect();
    let mut steps: Vec<&'static str> = library.doc.features.iter().map(|f| f.kind.type_name()).collect();
    // A cut thread takes seconds and is the same one feature as a cosmetic one, which is left off
    // where the part can't take it.
    let thread = "ThreadFeature";
    if mode == ThreadMode::Modeled && !steps.contains(&thread) {
        steps.push(thread);
    }
    let mut own: Vec<_> = s.doc.features.iter().filter(|f| f.component == comp).collect();
    own.sort_by_key(|f| f.id);
    let ids: Vec<u64> = own.iter().map(|f| f.id).collect();
    let kinds: Vec<&'static str> = own.iter().map(|f| f.kind.type_name()).collect();
    let mut added: Vec<u64> = Vec::new();
    if !all_among(&kinds, steps.clone()) || !all_among(&drawn(s, &ids), drawn(&library, &library_ids)) {
        let mut left = steps.as_slice();
        for (id, kind) in ids.iter().zip(&kinds) {
            let step = left.iter().position(|k| k == kind);
            match step.and_then(|at| left.get(at + 1..)) {
                Some(rest) => left = rest,
                None => added.push(*id),
            }
        }
    }
    let mut lost = Lost::default();
    for f in s.doc.features.iter().filter(|f| f.component != comp || added.contains(&f.id)) {
        // An added feature on an added sketch can be moved out together with it.
        let of_part = |sketch: &u64| ids.contains(sketch) && (f.component != comp || !added.contains(sketch));
        if f.kind.deleted_with_sketches().iter().any(of_part) {
            lost.on_sketches.push(f.name.clone());
        } else if f.component == comp {
            lost.added.push(f.name.clone());
        }
    }
    Ok(lost)
}

pub(super) fn resize(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "parts.resize";
    let key = match p.get("component") {
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::String(x)) => x.clone(),
        _ => return Err(bad(cmd, "`component` must be an id or a name")),
    };
    let comp =
        s.doc.resolve_component(&key).map_err(|error| bad(cmd, error.to_string()))?.ok_or_else(|| bad(cmd, format!("no component `{key}`")))?;
    let part = s.doc.parts.get(&comp).cloned().ok_or_else(|| bad(cmd, "that component is not a standard part"))?;
    let size = str_(p, "size").map(|s| canonical_size(&part.family, s)).unwrap_or(part.size.clone());
    // A part saved with another spelling (`m6`) is still that size: it keeps its length.
    let same_size = if keeps_diameter_spelling(&part.family) {
        part_diameter_mm(&size).is_some_and(|d| part_diameter_mm(&part.size) == Some(d))
    } else {
        canonical_size(&part.family, &size) == canonical_size(&part.family, &part.size)
    };
    // Another pitch of the same diameter keeps the length too (#42212), an inch screw's as well.
    let nominal = |size: &str| {
        if unified_family(&part.family) { unified(size).map(|t| t.0) } else { part_thread(&part.family, size).map(|t| t.nominal) }
    };
    let same_diameter = same_size || nominal(&size).is_some_and(|n| nominal(&part.size) == Some(n));
    let length = length_param(p, cmd)?.or(if same_diameter { part.length } else { None });
    let old_typed = typed_of(s, comp);
    // A new listed size drops what was typed for the old one, unless the call types it again.
    let typed = typed_param(p, cmd)?.unwrap_or_else(|| if same_size { old_typed.clone() } else { Dims::new() });
    if !typed.is_empty() && weld_on::kind(&part.family).is_none() {
        return Err(bad(cmd, "`typed` is for weld-on parts (weld.part.library)"));
    }
    // A typed length is the new one: the saved one does not stand against it.
    let length = if typed.contains_key("len") && p.get("length").is_none_or(Value::is_null) { None } else { length };
    let sh = shape_typed(&part.family, &size, length, &typed).map_err(|e| bad(cmd, e))?;
    let mode = thread_mode(p, cmd, &part.family, ThreadMode::of(&part))?;
    check_turns(&part.family, &sh, mode).map_err(|e| bad(cmd, e))?;
    let old_shape = shape_typed(&part.family, &part.size, part.length, &old_typed).ok();
    let lost = lost_features(s, comp, &part.family, old_shape.as_ref().unwrap_or(&sh), ThreadMode::of(&part))?;
    let quoted = |names: &[String]| names.iter().map(|name| format!("`{name}`")).collect::<Vec<_>>().join(", ");
    let mut refused = Vec::new();
    if !lost.added.is_empty() {
        // Features of a part placed more than once can't be moved out of it.
        let placed_once = s.doc.occurrences.iter().filter(|o| o.component == comp).count() == 1;
        let first = if placed_once { "Delete that yourself or move it to another component first" } else { "Delete that yourself first" };
        refused.push(format!("building the part again would delete what was added to it: {}. {first}", quoted(&lost.added)));
    }
    if !lost.on_sketches.is_empty() {
        // Moved, it would still be on the part's sketch.
        let start = if refused.is_empty() { "building the part again would" } else { "It would also" };
        let names = quoted(&lost.on_sketches);
        refused.push(format!(
            "{start} delete what is built on the part's sketches: {names}. Delete that yourself or draw it on a sketch of its own first"
        ));
    }
    if !refused.is_empty() {
        return Err(bad(cmd, format!("{}, or keep the part as it is", refused.join(". "))));
    }
    // A feature already failing is not the resize's to answer for (#28328).
    let failing: std::collections::HashSet<u64> = s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.id).collect();
    // Later features can use the body by name. Build its replacement at the original slot
    // and give the new producer that name before evaluating the rest of the timeline.
    // The component's name before the resize: it follows the size only while it is still the library default (#24143).
    let old_name = s.doc.components.iter().find(|c| c.id == comp).map(|c| c.name.clone());
    // A graded part carries its grade in its name, so the default it is compared with does too.
    let grade = part_property(s, comp, "grade");
    let named = |size: &str, sh: &Shape, typed: &Dims| match &grade {
        Some(g) => format!("{} {g}", part_name(&part.family, size, sh)),
        None => name_typed(&part.family, size, sh, typed),
    };
    let old_default = old_shape.as_ref().map(|old| named(&part.size, old, &old_typed));
    let copy_number = match (&old_name, &old_default) {
        (Some(name), Some(default)) => name.strip_prefix(default.as_str()).filter(|rest| is_copy_number(default, rest)),
        _ => None,
    };
    let follows = copy_number.is_some();
    // The placed bodies as they are named now, to keep links to them (sketches, combine tools) through the rename.
    let before = follows.then(|| {
        let st = s.model.state();
        let placed = s.doc.body_frames_with_source(&st);
        (st, placed)
    });
    // The holes a countersunk screw is seated in, as the design has them (#35494): rolled back to
    // rebuild the part below, it would show a hole a later feature widened as it was before.
    let seated_in = old_shape.as_ref().and_then(|old| countersunk_seat(old, 0.0)).map(|_| s.model.state());
    let features: Vec<_> = s.doc.features.iter().enumerate().filter(|(_, f)| f.component == comp).collect();
    let position = features.first().map(|(index, _)| *index);
    let body_name = features.iter().flat_map(|(_, f)| &f.body_names).find(|name| !name.trim().is_empty()).cloned();
    let count = features.len();
    let before_marker = s.doc.marker.map_or(0, |marker| features.partition_point(|(index, _)| *index < marker));
    let ids: Vec<_> = features.into_iter().map(|(_, f)| f.id).collect();
    // What the configurations say of the part's features goes to the features of the new size.
    let held = s.doc.hold_feature_configuration(&ids);
    let old_kinds = feature_kinds(s, &ids);
    let drawn = outlines(s, &ids);
    for id in ids.into_iter().rev() {
        let _ = s.doc_mut().delete_feature(id);
    }
    let marker = s.doc.marker;
    let position = position.or(marker).unwrap_or(s.doc.features.len());
    s.doc_mut().marker = Some(position);
    let active = s.active_component;
    run(s, "component.activate", json!({"component": comp}))?;
    build(s, &part.family, &sh, mode, body_name.as_deref())?;
    let made: Vec<u64> = s.doc.features.iter().filter(|f| f.component == comp).map(|f| f.id).collect();
    let new_kinds = feature_kinds(s, &made);
    s.doc_mut().restore_feature_configuration(held, &same_kinds_map(&old_kinds, &new_kinds));
    follow_rebuilt_faces(s, &old_kinds, &new_kinds, &drawn);
    if let (Some(old), Some(st)) = (&old_shape, &seated_in) {
        reseat_countersunk(s, st, comp, old, &sh);
    }
    let bodies: Vec<String> = s.model.state().bodies.iter().filter(|b| s.doc.model_body_component(b) == comp).map(|b| b.name.clone()).collect();
    for name in bodies {
        s.doc_mut().materials.entry(name).or_insert_with(|| "Steel".to_string());
    }
    let added = s.doc.marker.unwrap_or(position).saturating_sub(position);
    // Keep the rollback boundary among the surviving features. If it was inside the
    // part's feature block, leave the same number of replacement features active.
    s.doc_mut().marker = marker.map(|marker| {
        let active = if marker > position || before_marker == count { added } else { before_marker.min(added) };
        marker.saturating_add(active)
    });
    let default_name = named(&size, &sh, &typed);
    let was = old_shape.map(|old| identity_typed(&part.family, &part.size, &old, ThreadMode::of(&part), &old_typed));
    set_identity(s, comp, identity_typed(&part.family, &size, &sh, mode, &typed), was);
    s.doc_mut()
        .parts
        .insert(comp, solidcraft_doc::StandardPart { family: part.family.clone(), size: size.clone(), length: shape_len(&sh), thread: mode.saved() });
    let mut name = old_name.clone().unwrap_or_else(|| default_name.clone());
    if let (true, Some(old)) = (follows, old_name.as_deref()) {
        name = resized_name(&s.doc, comp, &default_name, copy_number.unwrap_or_default());
        let d = s.doc_mut();
        if let Some(c) = d.components.iter_mut().find(|c| c.id == comp) {
            c.name = name.clone();
        }
        super::component::rename_placements(d, comp, old, &name);
        free_placement_names(d, comp, &name);
        // Sketch links and combine tools naming a renamed placement follow it, before anything is rebuilt.
        if let Some((st, placed)) = &before {
            super::sketch_project::follow_placed_renames(d, st, placed, None);
        }
    }
    run(s, "component.activate", json!({"component": active}))?;
    s.refresh();
    if let Some(e) = s.model.results.iter().filter(|r| !failing.contains(&r.id)).find_map(|r| r.error.clone()) {
        return Err(EngineError::Other(e));
    }
    let thread = threaded(&part.family).then(|| mode.id().to_string());
    reply(cmd, ResizedPart { component: comp, name, size, length: shape_len(&sh), thread, param_warnings: Vec::new() })
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use serde_json::{Value, json};
    use solidcraft_geom::prelude::*;

    use crate::Session;
    use crate::params::vec3;
    use cad_values::Vec3;

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        match s.execute(id, &p) {
            Ok(v) => v,
            Err(e) => panic!("{id} {p}: {e}"),
        }
    }

    fn bbox(s: &Session, prefix: &str) -> (cad_values::Vec3, cad_values::Vec3) {
        let st = s.world_state().unwrap();
        let comp = s.doc.components.iter().find(|c| c.name.starts_with(prefix)).map(|c| c.id).unwrap_or(0);
        let b = st
            .bodies
            .iter()
            .filter(|b| s.doc.model_body_component(b) == comp)
            .fold(solidcraft_geom::Aabb3::EMPTY, |a, b| a.union(&b.mesh().bounds()));
        (b.min, b.max)
    }

    /// What a weld-on part is called and its part number: size, length once, standard where there is one, typed sizes.
    #[test]
    fn weld_on_parts_are_named_by_size_and_length_w902() {
        let named = |family: &str, size: &str, length: Option<f64>, typed: &[(&str, f64)]| {
            let typed: super::Dims = typed.iter().map(|(key, v)| ((*key).to_owned(), *v)).collect();
            let sh = super::shape_typed(family, size, length, &typed).unwrap();
            let (number, description) = super::identity_typed(family, size, &sh, super::ThreadMode::Cosmetic, &typed);
            (super::name_typed(family, size, &sh, &typed), number, description, super::shape_len(&sh))
        };
        let text = |a: &str, b: &str, c: &str, len: Option<f64>| (a.to_owned(), b.to_owned(), c.to_owned(), len);
        // The stud stands 19.7 high and is still called 20 long.
        assert_eq!(
            named("stud_pt", "M8", Some(20.0), &[]),
            text("Weld Stud ISO 13918 PT M8x20", "ISO 13918 PT M8x20", "Weld stud, threaded with flange, tip ignition M8x20", Some(20.0))
        );
        assert_eq!(named("nut_hexagon", "M8", None, &[]).0, "Hexagon Weld Nut DIN 929 M8");
        // Its length is in the size's name already, and a tab has no standard.
        assert_eq!(named("earth_flange", "M6x19 disc 13", None, &[]).0, "Large Flange Stud M6x19 disc 13");
        assert_eq!(named("earth_tab", "6.3", None, &[]).1, "Earth Tab 6.3");
        // Two typed heights are two parts.
        assert_eq!(named("nut_square", "M8", None, &[("height", 7.0)]).1, "Square Weld Nut M8 typed height7");
        assert_eq!(named("nut_square", "M8", None, &[("height", 8.0)]).1, "Square Weld Nut M8 typed height8");
        // A fastener is named as before.
        assert_eq!(named("hex_nut", "M8", None, &[]).1, "ISO 4032 M8");
    }

    /// Square nut DIN 928, its corners within a circle and a round neck on it, less its thread and countersink: M8 within 18, neck 12.8 x 1.55;
    /// M10 within 22, neck 15.6 x 1.725; M8 typed 8 high.
    #[test]
    fn weld_on_nuts_are_built_and_resized_as_standard_parts_w902() {
        let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        let mut s = Session::default();
        let nut = super::insert(&mut s, &json!({"family": "nut_square", "size": "m8"})).unwrap();
        assert!((volume(&mut s) - 825.8175).abs() < 0.9);
        super::resize(&mut s, &json!({"component": nut["component"], "size": "M10"})).unwrap();
        assert!((volume(&mut s) - 1486.8369).abs() < 1.6);
        let mut s = Session::default();
        super::insert(&mut s, &json!({"family": "nut_square", "size": "M8", "typed": {"height": 8}})).unwrap();
        assert!((volume(&mut s) - 1039.3892).abs() < 1.1);
    }

    /// Placed as a fastener, a weld-on part would come without its weld: refused, and nothing is made.
    #[test]
    fn weld_on_parts_are_not_inserted_as_fasteners_w902() {
        let mut s = Session::default();
        let why = s.execute("parts.insert", &json!({"family": "nut_square", "size": "M8"})).unwrap_err().to_string();
        assert!(why.contains("weld.part.place"), "{why}");
        assert!(s.doc.parts.is_empty() && s.doc.features.is_empty());
    }

    /// A new size builds the part's features again under new ids: a joint picked on one of its
    /// faces follows to the new face instead of reporting that the face no longer exists.
    #[test]
    fn a_joint_on_a_parts_face_stays_on_it_through_a_resize() {
        let mut s = Session::default();
        let washer = run(&mut s, "parts.insert", json!({"family": "washer", "size": "M6"}));
        let base = run(&mut s, "component.create", json!({"name": "Base", "grounded": true}))["occurrence"].clone();
        run(&mut s, "component.activate", json!({"component": "root"}));
        let (a, b) =
            (json!({"occurrence": base, "point": [0, 0, 1.6], "z": [0, 0, 1]}), json!({"occurrence": washer["occurrence"], "face": [4, 0, 1.6]}));
        run(&mut s, "joint.create", json!({"type": "revolute", "a": a, "b": b, "flip": true}));
        run(&mut s, "parts.resize", json!({"component": washer["component"], "size": "M8"}));
        let list = run(&mut s, "joint.list", json!({}));
        assert_eq!(list["errors"], json!([]), "{list}");
        let turned = run(&mut s, "joint.drive", json!({"joint": list["joints"][0]["id"], "value": 30}));
        assert_eq!(turned["moved"], json!(true), "{turned}");
    }

    /// A screw too short for its dog has a shorter outline: the shank's face name is then the top
    /// face's, so a joint origin on the shank is left to be reported as lost.
    #[test]
    fn an_origin_on_a_screws_shank_is_not_moved_to_another_face() {
        let mut s = Session::default();
        let screw = run(&mut s, "parts.insert", json!({"family": "set_screw_dog", "size": "M6", "length": 16}));
        run(&mut s, "joint.origin", json!({"name": "Shank", "occurrence": screw["occurrence"], "face": [3, 0, -8]}));
        let snap = |s: &Session| s.doc.assembly.origins.first().map(|o| format!("{:?}", o.origin.snap)).unwrap_or_default();
        let before = snap(&s);
        assert!(before.contains(":side"), "{before}");
        run(&mut s, "parts.resize", json!({"component": screw["component"], "length": 1}));
        assert_eq!(snap(&s), before, "left on the face that is gone");
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "parts.resize", json!({"component": screw["component"], "length": 20}));
        assert_ne!(snap(&s), before);
    }

    #[cfg(feature = "solidcore")]
    #[test]
    fn bore_seats_choose_the_open_end_and_return_a_reusable_origin() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":40, "width":30, "height":20, "body_name":"Block"}));
        run(&mut s, "solid.hole", json!({"position":[20,15,20], "diameter":6.4, "depth":19.9}));
        let st = s.model.state();
        let b = &st.body("Block").unwrap().body;
        let rim_pick = |z: f64| {
            let (index, rim) = (0..b.record().edges.len())
                .find_map(|i| {
                    let rim = solidcraft_kernel::edge_circle(b, i)?;
                    ((rim.center.z - z).abs() < 1e-6).then_some((i, rim))
                })
                .unwrap();
            json!({"body":"Block", "type":"edge", "index":index, "point":rim.start})
        };
        let (floor, rim) = (rim_pick(0.1), rim_pick(20.0));
        let before = s.doc.clone();
        let r = run(&mut s, "parts.seats", json!({"picks":[floor, rim], "countersunk_shank_diameter":6.0}));
        assert_eq!(before, s.doc);
        let seats = r["seats"].as_array().unwrap();
        assert_eq!(seats.len(), 1);
        let seat = &seats[0];
        assert_eq!(seat["pick_index"], 0);
        assert!(vec3(&seat["point"]).unwrap().dist(Vec3::new(20., 15., 20.)) < 1e-6, "{seat}");
        assert!(vec3(&seat["normal"]).unwrap().dist(Vec3::Z) < 1e-6, "{seat}");
        assert!((seat["shank_offset"].as_f64().unwrap() + 0.2).abs() < 1e-6);
        let origin = super::super::joints::origin_param(&s, Some(&seat["origin"]), "joint.create").unwrap();
        let frame = s.doc.origin_world(&st, &origin).unwrap();
        assert_eq!(seat["point"], json!(&frame[3][..3]));
        assert_eq!(seat["x_dir"], json!(&frame[0][..3]));
    }

    #[test]
    fn countersink_face_and_outer_rim_resolve_the_same_seat_as_the_bore() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":40, "width":30, "height":20, "body_name":"Block"}));
        run(&mut s, "solid.hole", json!({"position":[20,15,20], "clearance":"M6", "head":"ISO 10642", "depth":12, "tip_angle":90}));
        let faces = run(&mut s, "model.faces", json!({"body":"Block"}));
        let edges = run(&mut s, "model.edges", json!({"body":"Block"}));
        let face_pick = |name: &str, point: [f64; 3]| {
            let face = faces["faces"].as_array().unwrap().iter().find(|f| f["name"] == name).unwrap();
            json!({"body":"Block", "type":"face", "index":face["index"], "point":point})
        };
        let rim = edges["edges"].as_array().unwrap().iter().find(|e| e["name"] == "F1:+z|F2:csink:side:0").unwrap();
        let rim = json!({"body":"Block", "type":"edge", "index":rim["index"], "point":rim["mid"]});
        // The 90-degree cone runs from radius 3.3 at z=16.08 to radius 7.22 at z=20.
        let bore = face_pick("F2:bore:side:1", [23.3, 15., 14.]);
        let cone = face_pick("F2:csink:side:0", [25.3, 15., 18.08]);
        let mut seats = |picks: Value| run(&mut s, "parts.seats", json!({"picks":picks, "countersunk_shank_diameter":6.0}));
        let expected = seats(json!([bore]));
        let seat = &expected["seats"][0];
        assert!(vec3(&seat["point"]).unwrap().dist(Vec3::new(20., 15., 16.08)) < 1e-6);
        assert!((seat["shank_offset"].as_f64().unwrap() + 0.3).abs() < 1e-6);
        assert_eq!(seats(json!([cone])), expected);
        assert_eq!(seats(json!([rim])), expected);
        assert_eq!(seats(json!([rim, cone, bore])), expected);
        // The blind drill tip also meets the bore, but it narrows away from it.
        let tip = face_pick("F2:bore:side:2", [22.3, 15., 7.]);
        assert!(s.execute("parts.seats", &json!({"picks":[tip]})).is_err());
    }

    /// A through bore of radius 3.3 in a 20 mm plate, chamfered by the ordinary command.
    /// A 1 x 45-degree chamfer has its foot at z=top-1, outer radius 3.3+1=4.3.
    /// In a counterbore 4 mm deep, that same construction starts at its z=16 floor.
    fn chamfered_fastener_plate(counterbore: bool) -> (Session, u64) {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":60, "width":30, "height":20, "body_name":"Plate", "name":"Blank"}));
        let mut hole = json!({"position":[20,15,20], "diameter":6.6, "name":"Bore"});
        if counterbore {
            hole["type"] = json!("counterbore");
            hole["cb_diameter"] = json!(16);
            hole["cb_depth"] = json!(4);
        }
        run(&mut s, "solid.hole", hole);
        let top = if counterbore { 16.0 } else { 20.0 };
        let bevel = run(&mut s, "solid.chamfer", json!({"edges":[[23.3,15,top]], "distance":1, "name":"Mouth"}));
        (s, bevel["feature"].as_u64().unwrap())
    }

    /// All four picks refer to the same end of the narrow bore. Read exact entities rather
    /// than relying on face indices or a tessellation's vertices.
    fn chamfered_fastener_picks(s: &Session, x: f64, top: f64) -> Vec<Value> {
        let state = s.model.state();
        let b = &state.body("Plate").unwrap().body;
        let edge = |radius: f64, height: f64| {
            let (index, circle) = (0..b.edge_count())
                .find_map(|i| {
                    let circle = solidcraft_kernel::edge_circle(b, i)?;
                    (circle.center.dist(Vec3::new(x, 15., height)) < 1e-6 && (circle.radius - radius).abs() < 1e-6).then_some((i, circle))
                })
                .unwrap();
            json!({"body":"Plate", "type":"edge", "index":index, "point":circle.start})
        };
        let face = |cone: bool, point: Vec3| {
            let index = (0..b.face_count())
                .find(|&i| {
                    let kind = if cone {
                        solidcraft_kernel::cone_face(b, i).is_some()
                    } else {
                        solidcraft_kernel::cylinder_between_rims(b, i).is_some_and(|c| (c.radius - 3.3).abs() < 1e-6)
                    };
                    kind && b.point_lies_on_face(i, point, 1e-6).unwrap().is_some()
                })
                .unwrap();
            json!({"body":"Plate", "type":"face", "index":index, "point":point})
        };
        vec![edge(4.3, top), face(true, Vec3::new(x + 3.8, 15., top - 0.5)), edge(3.3, top - 1.), face(false, Vec3::new(x + 3.3, 15., top - 2.))]
    }

    fn fastener_seat(s: &Session, inserted: &Value) -> Vec3 {
        let joint = s.doc.assembly.joints.iter().find(|j| Some(j.id) == inserted["joint"].as_u64()).unwrap();
        let placed = s.placed_document();
        let state = s.model.state();
        let host = placed.origin_world(&state, &joint.a).unwrap();
        let part = placed.origin_world(&state, &joint.b).unwrap();
        let at = |m: solidcraft_doc::Mat| Vec3::new(m[3][0], m[3][1], m[3][2]);
        assert!(at(host).dist(at(part)) < 1e-6, "the solved joint mates both seats");
        at(host)
    }

    #[test]
    fn flat_fasteners_span_a_chamfer_for_each_rim_cone_and_bore_pick() {
        let (base, _) = chamfered_fastener_plate(false);
        let picks = chamfered_fastener_picks(&base, 20., 20.);
        // Cap r=5, washer r=6, flange nut r=7.1, and the nut's turned flat r=10/sqrt(3)-1.2 > 4.3:
        // all bear on the z=20 plane beyond the 4.3 mm mouth, never its z=19 foot.
        for family in ["socket_head_cap_screw", "washer", "hex_nut", "hex_bolt", "button_head_cap_screw", "pan_head_screw", "hex_nut_flange"] {
            for pick in &picks {
                for structured in [true, false] {
                    let mut s = base.scratch();
                    let mut args = json!({"family":family, "size":"M6"});
                    if structured {
                        args["picks"] = json!([pick]);
                    } else {
                        args["at"] = pick["point"].clone();
                    }
                    let inserted = run(&mut s, "parts.fastener", args);
                    assert!(fastener_seat(&s, &inserted).dist(Vec3::new(20., 15., 20.)) < 1e-6, "{family}, {pick}, structured={structured}");
                    let joint = s.doc.assembly.joints.iter().find(|j| Some(j.id) == inserted["joint"].as_u64()).unwrap();
                    assert!(matches!(&joint.a.snap, solidcraft_doc::joints::Snap::CircleCenter { face: Some(_), end: Some(_), .. }));
                }
            }
        }
    }

    #[test]
    fn a_flat_fastener_uses_the_chamfered_counterbore_floor_and_keeps_the_far_end() {
        let (base, _) = chamfered_fastener_plate(true);
        // The 4 mm counterbore leaves a floor at 20-4=16. Its radius 8 clears even
        // the washer's r=6 and the nut's enclosing r=10/sqrt(3).
        for family in ["socket_head_cap_screw", "washer", "hex_nut"] {
            for pick in chamfered_fastener_picks(&base, 20., 16.) {
                let mut s = base.scratch();
                let inserted = run(&mut s, "parts.fastener", json!({"family":family, "size":"M6", "picks":[pick]}));
                assert!(fastener_seat(&s, &inserted).dist(Vec3::new(20., 15., 16.)) < 1e-6);
            }
            let mut s = base.scratch();
            let inserted = run(&mut s, "parts.fastener", json!({"family":family, "size":"M6", "at":[23.3,15,0]}));
            assert!(fastener_seat(&s, &inserted).dist(Vec3::new(20., 15., 0.)) < 1e-6, "the far end is still z=0");
            assert!(vec3(&inserted["directions"][0]).unwrap().dist(-Vec3::Z) < 1e-6);
        }
    }

    #[test]
    fn flat_chamfer_seats_follow_edits_and_resize_without_replacing_the_joint() {
        let (mut s, bevel) = chamfered_fastener_plate(false);
        let picks = chamfered_fastener_picks(&s, 20., 20.);
        let inserted = run(&mut s, "parts.fastener", json!({"family":"socket_head_cap_screw", "size":"M6", "picks":[picks[2]]}));
        let joint = s.doc.assembly.joints.iter().find(|j| Some(j.id) == inserted["joint"].as_u64()).unwrap().clone();
        run(&mut s, "timeline.edit", json!({"feature":bevel, "set":{"distance":"0.5 mm"}}));
        assert!(fastener_seat(&s, &inserted).dist(Vec3::new(20., 15., 20.)) < 1e-6, "a smaller chamfer lowers no support plane");
        run(&mut s, "timeline.edit", json!({"feature":"Blank", "set":{"height":"28 mm"}}));
        assert!(fastener_seat(&s, &inserted).dist(Vec3::new(20., 15., 28.)) < 1e-6, "the named end follows the thicker plate");
        run(&mut s, "timeline.edit", json!({"feature":"Bore", "set":{"diameter":"6.8 mm"}}));
        assert!(fastener_seat(&s, &inserted).dist(Vec3::new(20., 15., 28.)) < 1e-6, "the bore's radius does not pin an old point");
        run(&mut s, "parts.resize", json!({"component":inserted["component"], "size":"M5"}));
        assert!(fastener_seat(&s, &inserted).dist(Vec3::new(20., 15., 28.)) < 1e-6);
        let now = s.doc.assembly.joints.iter().find(|j| j.id == joint.id).unwrap();
        assert_eq!((now.a.clone(), now.b.clone()), (joint.a, joint.b));
        // Opening the same saved document must not run insertion's seat selection again.
        let before = s.doc.assembly.clone();
        let bytes = crate::io::write_design_container(&s.doc).unwrap();
        let reopened = Session::new(crate::io::read_design(&bytes).unwrap());
        assert_eq!(reopened.doc.assembly, before);
        assert!(fastener_seat(&reopened, &inserted).dist(Vec3::new(20., 15., 28.)) < 1e-6);
    }

    /// The 60 x 30 x 20 plate has a 6.6 bore (r=3.3). Its 1 x 45-degree chamfer
    /// ends at r=4.3 on z=20, within the M6 cap's r=5 and washer's r=6. Removing the
    /// chamfer extends the wall to the face; thickening the plate moves that face to z=28.
    #[test]
    fn flat_fasteners_follow_the_plate_when_its_chamfer_is_suppressed_or_deleted() {
        use solidcraft_doc::joints::{Snap, named_end_kept, named_round_radius};
        let (base, bevel) = chamfered_fastener_plate(false);
        let picks = chamfered_fastener_picks(&base, 20., 20.);
        let reopen = |s: &Session| Session::new(crate::io::read_design(&crate::io::write_design_container(&s.doc).unwrap()).unwrap());
        for family in ["socket_head_cap_screw", "washer"] {
            for pick in &picks {
                for delete in [false, true] {
                    let mut s = base.scratch();
                    let inserted = run(&mut s, "parts.fastener", json!({"family":family, "size":"M6", "picks":[pick]}));
                    let host = s.doc.assembly.joints.iter().find(|j| Some(j.id) == inserted["joint"].as_u64()).unwrap().a.clone();
                    let Snap::CircleCenter { face: Some(wall), end: Some(end), past_chamfer: true, .. } = &host.snap else {
                        panic!("a flat seat names the wall and the face past its chamfer");
                    };
                    let names = solidcraft_doc::naming::face_names(s.model.state().body("Plate").unwrap());
                    let state = s.model.state();
                    let body = &state.body("Plate").unwrap().body;
                    let wall_index = names.iter().position(|n| n == wall).unwrap();
                    let end_index = names.iter().position(|n| n == end).unwrap();
                    assert!(solidcraft_kernel::cylinder_between_rims(body, wall_index).is_some());
                    assert!(matches!(solidcraft_kernel::face_surface(body, end_index), Some(solidcraft_kernel::FaceSurface::Plane { .. })));
                    assert!(fastener_seat(&s, &inserted).dist(Vec3::new(20., 15., 20.)) < 1e-6);
                    assert_eq!(named_end_kept(&s.doc, &state, &host), Some(true));
                    assert!((named_round_radius(&s.doc, &state, &host).unwrap() - 3.3).abs() < 1e-6, "sizing reads the bore, not the mouth");
                    s = reopen(&s);
                    if delete {
                        run(&mut s, "timeline.delete", json!({"feature":bevel}));
                    } else {
                        run(&mut s, "timeline.suppress", json!({"feature":bevel, "suppressed":true}));
                    }
                    run(&mut s, "timeline.edit", json!({"feature":"Blank", "set":{"height":"28 mm"}}));
                    assert!(fastener_seat(&s, &inserted).dist(Vec3::new(20., 15., 28.)) < 1e-6, "{family}, {pick}, delete={delete}");
                    assert_eq!(named_end_kept(&s.doc, &s.model.state(), &host), Some(true));
                    s = reopen(&s);
                    assert!(fastener_seat(&s, &inserted).dist(Vec3::new(20., 15., 28.)) < 1e-6);
                    if !delete {
                        run(&mut s, "timeline.suppress", json!({"feature":bevel, "suppressed":false}));
                        assert!(fastener_seat(&s, &inserted).dist(Vec3::new(20., 15., 28.)) < 1e-6);
                        assert_eq!(named_end_kept(&s.doc, &s.model.state(), &host), Some(true));
                        assert!(fastener_seat(&reopen(&s), &inserted).dist(Vec3::new(20., 15., 28.)) < 1e-6);
                    }
                }
            }
        }
    }

    /// If the named flat end is gone, the pick chooses the wall's end as before, but its
    /// widening chamfer still leads to z=20. With no widening cone, the fallback is z=0.
    #[test]
    fn a_flat_chamfer_joint_with_a_lost_end_walks_from_the_end_nearer_its_pick() {
        use solidcraft_doc::joints::{Snap, named_end_kept, resolve_origin};
        let (mut s, _) = chamfered_fastener_plate(false);
        let pick = bore_pick_at(&s, [23.3, 15., 18.]);
        let inserted = run(&mut s, "parts.fastener", json!({"family":"socket_head_cap_screw", "size":"M6", "picks":[pick]}));
        let mut host = s.doc.assembly.joints.iter().find(|j| Some(j.id) == inserted["joint"].as_u64()).unwrap().a.clone();
        let Snap::CircleCenter { end, .. } = &mut host.snap else { panic!("circle seat") };
        *end = Some("F999:+z".into());
        let state = s.model.state();
        assert_eq!(named_end_kept(&s.doc, &state, &host), Some(false));
        let frame = resolve_origin(&s.doc, &state, &host).unwrap();
        assert!((frame[3][2] - 20.).abs() < 1e-6 && frame[2][2] > 0.999);
        let Snap::CircleCenter { pick, .. } = &mut host.snap else { panic!("circle seat") };
        *pick = Vec3::new(23.3, 15., 0.);
        let frame = resolve_origin(&s.doc, &state, &host).unwrap();
        assert!(frame[3][2].abs() < 1e-6 && frame[2][2] < -0.999);
    }

    #[test]
    fn countersunk_heads_and_partless_seats_keep_the_bore_below_a_chamfer() {
        let (base, _) = chamfered_fastener_plate(false);
        let picks = chamfered_fastener_picks(&base, 20., 20.);
        for pick in &picks {
            let mut s = base.scratch();
            for diameter in [None, Some(6.0)] {
                let mut args = json!({"picks":[pick]});
                if let Some(d) = diameter {
                    args["countersunk_shank_diameter"] = json!(d);
                }
                let seat = run(&mut s, "parts.seats", args);
                assert!(vec3(&seat["seats"][0]["point"]).unwrap().dist(Vec3::new(20., 15., 19.)) < 1e-6);
            }
            let sizes = run(&mut s, "parts.hole_size", json!({"family":"socket_head_cap_screw", "picks":[pick]}));
            assert!((sizes["diameter"].as_f64().unwrap() - 6.6).abs() < 1e-6);
            assert_eq!(sizes["size"], "M6");
            // Reusing one selection with flat -> countersunk -> flat recipes, as the dialog's
            // preview does, must recompute the rule for each part instead of caching a seat.
            for family in ["socket_head_cap_screw", "countersunk_socket_screw", "socket_head_cap_screw"] {
                let mut preview = base.scratch();
                let inserted = run(&mut preview, "parts.fastener", json!({"family":family, "size":"M6", "picks":[pick]}));
                let height = if family == "countersunk_socket_screw" { 19. } else { 20. };
                assert!(fastener_seat(&preview, &inserted).dist(Vec3::new(20., 15., height)) < 1e-6);
                if family == "countersunk_socket_screw" {
                    let joint = preview.doc.assembly.joints.iter().find(|j| Some(j.id) == inserted["joint"].as_u64()).unwrap();
                    // ISO 10642 M6 k=(13.44-6)/2=3.72, shank offset=3-3.3=-0.3;
                    // the part's seat stays -3.72-(-0.3)=-3.42, exactly as before.
                    assert!(matches!(&joint.b.snap, solidcraft_doc::joints::Snap::Point { point, .. } if (point.z + 3.42).abs() < 1e-9));
                }
            }
        }
    }

    #[test]
    fn repeated_chamfer_picks_count_once_and_several_holes_keep_their_seats() {
        let (mut s, _) = chamfered_fastener_plate(false);
        run(&mut s, "solid.hole", json!({"position":[40,15,20], "diameter":6.6}));
        run(&mut s, "solid.chamfer", json!({"edges":[[43.3,15,20]], "distance":1}));
        let mut picks = chamfered_fastener_picks(&s, 20., 20.);
        picks.extend(chamfered_fastener_picks(&s, 40., 20.));
        let inserted = run(&mut s, "parts.fastener", json!({"family":"socket_head_cap_screw", "picks":picks}));
        assert_eq!(inserted["size"], "M6", "size is chosen from the 6.6 mm bore");
        assert_eq!(inserted["joints"].as_array().unwrap().len(), 2);
        for (joint, x) in inserted["joints"].as_array().unwrap().iter().zip([20., 40.]) {
            assert!(fastener_seat(&s, &json!({"joint":joint})).dist(Vec3::new(x, 15., 20.)) < 1e-6);
        }
    }

    /// A 0.5 mm chamfer on the 1 mm one's mouth, r=4.3, goes 0.5 out along the plate and 0.5 down
    /// the cone: rims at r=4.8, z=20 and r=4.3-0.5/sqrt(2), z=20-0.5/sqrt(2). The point halfway
    /// between is on the outer cone, which meets no bore. A cap's r=5 rests on the outer rim.
    #[test]
    fn the_outer_cone_of_a_chamfer_in_two_steps_leads_to_its_bore() {
        let (base, _) = chamfered_fastener_plate(false);
        let mut s = base.scratch();
        run(&mut s, "solid.chamfer", json!({"edges":[[24.3,15,20]], "distance":0.5, "name":"Second"}));
        let half = 0.25 * 0.5_f64.sqrt();
        let point = Vec3::new(20. + (4.8 + 4.3 - 2. * half) / 2., 15., 20. - half);
        let index = {
            let state = s.model.state();
            let b = &state.body("Plate").unwrap().body;
            (0..b.face_count())
                .find(|&f| solidcraft_kernel::cone_face(b, f).is_some() && b.point_lies_on_face(f, point, 1e-6).unwrap().is_some())
                .unwrap()
        };
        for pick in [json!({"picks":[{"body":"Plate", "type":"face", "index":index, "point":point}]}), json!({"at":point})] {
            let mut s = s.scratch();
            let mut args = json!({"family":"socket_head_cap_screw", "size":"M6"});
            for (key, value) in pick.as_object().unwrap() {
                args[key.as_str()] = value.clone();
            }
            let inserted = run(&mut s, "parts.fastener", args);
            assert!(fastener_seat(&s, &inserted).dist(Vec3::new(20., 15., 20.)) < 1e-6, "{pick}");
        }
    }

    /// Two plates overlap beside x=0, each with a bore of r=1.1 whose wall is 0.003 from the point:
    /// as near to the chamfered bore as to the plain one. Only one has a chamfer to seat on, and
    /// that must not decide which hole was meant.
    #[test]
    fn a_point_as_near_to_a_plain_hole_as_to_a_chamfered_one_is_still_ambiguous() {
        let mut s = Session::default();
        for (name, x) in [("Left", -1.103), ("Right", 1.103)] {
            run(&mut s, "solid.box", json!({"corner":[-10,-10,0], "length":20, "width":20, "height":8, "operation":"new", "body_name":name}));
            run(&mut s, "solid.cylinder", json!({"base":[x,0,-1], "radius":1.1, "height":10, "operation":"cut", "targets":[name]}));
        }
        run(&mut s, "solid.chamfer", json!({"body":"Left", "edges":[[-0.003,0,8]], "distance":0.2}));
        let pick = json!({"family":"socket_head_cap_screw", "size":"M2", "at":[0,0,4]});
        let refused = s.execute("parts.fastener", &pick).unwrap_err().to_string();
        assert!(refused.contains("equidistant from multiple holes"), "{refused}");
    }

    #[test]
    fn undersized_flat_faces_and_interrupted_chamfers_keep_the_existing_seat() {
        let (mut wide, bevel) = chamfered_fastener_plate(false);
        run(&mut wide, "timeline.edit", json!({"feature":bevel, "set":{"distance":"2.5 mm"}}));
        // Mouth r=3.3+2.5=5.8: larger than a cap's r=5 or narrow washer's r=5.5.
        // No complete planar bearing circle is established, so keep the z=17.5 bore end.
        for family in ["socket_head_cap_screw", "washer_narrow", "hex_nut"] {
            let mut s = wide.scratch();
            let pick = bore_pick_at(&s, [23.3, 15., 16.]);
            let inserted = run(&mut s, "parts.fastener", json!({"family":family, "size":"M6", "picks":[pick]}));
            assert!(fastener_seat(&s, &inserted).dist(Vec3::new(20., 15., 17.5)) < 1e-6);
        }
        let (mut interrupted, _) = chamfered_fastener_plate(false);
        run(
            &mut interrupted,
            "solid.box",
            json!({"length":20, "width":30, "height":0.6, "corner":[0,0,19.4], "operation":"cut", "targets":["Plate"]}),
        );
        let pick = bore_pick_at(&interrupted, [23.3, 15., 18.]);
        let inserted = run(&mut interrupted, "parts.fastener", json!({"family":"socket_head_cap_screw", "size":"M6", "picks":[pick]}));
        assert!(fastener_seat(&interrupted, &inserted).dist(Vec3::new(20., 15., 19.)) < 1e-6, "a partial mouth supplies no new support");
    }

    fn bore_pick_at(s: &Session, point: [f64; 3]) -> Value {
        let state = s.model.state();
        let b = &state.body("Plate").unwrap().body;
        let index = (0..b.face_count())
            .find(|&f| {
                solidcraft_kernel::cylinder_between_rims(b, f).is_some_and(|c| c.internal)
                    && b.point_lies_on_face(f, point.into(), 1e-6).unwrap().is_some()
            })
            .unwrap();
        json!({"body":"Plate", "type":"face", "index":index, "point":point})
    }

    #[test]
    fn a_washer_screw_and_far_side_nut_keep_the_chamfer_out_of_the_stack() {
        let (mut s, _) = chamfered_fastener_plate(false);
        let picks = chamfered_fastener_picks(&s, 20., 20.);
        let washer = run(&mut s, "parts.fastener", json!({"family":"washer", "size":"M6", "picks":[picks[0]]}));
        assert!(fastener_seat(&s, &washer).dist(Vec3::new(20., 15., 20.)) < 1e-6);
        // ISO 7089 M6 is 1.6 thick: the screw seats at 20+1.6=21.6. A through bolt
        // needs 21.6 + 5.2 (nut) + 2*1 (pitches) = 28.8, so the catalogue selects 30.
        let screw = run(
            &mut s,
            "parts.fastener",
            json!({"family":"socket_head_cap_screw", "size":"M6", "at":[23.2,15,21.6], "auto_length":true, "through_bolt":true}),
        );
        assert!(fastener_seat(&s, &screw).dist(Vec3::new(20., 15., 21.6)) < 1e-6);
        assert_eq!(screw["length_mm"], 30.0);
        let nut = run(&mut s, "parts.fastener", json!({"family":"hex_nut", "size":"M6", "at":[23.3,15,0]}));
        assert!(fastener_seat(&s, &nut).dist(Vec3::new(20., 15., 0.)) < 1e-6);
    }

    #[test]
    fn auto_length_starts_at_the_flat_chamfer_support_instead_of_the_bore_end() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":60, "width":30, "height":18.5, "body_name":"Plate"}));
        run(&mut s, "solid.hole", json!({"position":[20,15,18.5], "diameter":6.6}));
        run(&mut s, "solid.chamfer", json!({"edges":[[23.3,15,18.5]], "distance":1}));
        // Required length is 18.5 + 5.2 + 2 = 25.7: the 30 mm standard screw. Measuring
        // from the chamfer's foot at 17.5 would incorrectly select 25 for a 24.7 mm stack.
        let screw = run(
            &mut s,
            "parts.fastener",
            json!({"family":"socket_head_cap_screw", "size":"M6", "at":[23.3,15,17.4], "auto_length":true, "through_bolt":true}),
        );
        assert_eq!(screw["length_mm"], 30.0);
        assert!(fastener_seat(&s, &screw).dist(Vec3::new(20., 15., 18.5)) < 1e-6);
    }

    #[test]
    fn a_flat_fastener_follows_several_widening_chamfer_steps() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":60, "width":30, "height":20, "body_name":"Plate"}));
        run(&mut s, "solid.hole", json!({"position":[20,15,20], "diameter":6.6, "type":"countersink", "cs_diameter":8.6, "cs_angle":"60 deg"}));
        run(&mut s, "solid.chamfer", json!({"edges":[[24.3,15,20]], "distance":0.3}));
        // The 30-degree cone and the outer chamfer both widen towards the same z=20
        // support plane. Their mouth radius is 4.3+0.3=4.6, below the cap's r=5.
        let pick = bore_pick_at(&s, [23.3, 15., 17.]);
        let screw = run(&mut s, "parts.fastener", json!({"family":"socket_head_cap_screw", "size":"M6", "picks":[pick]}));
        assert!(fastener_seat(&s, &screw).dist(Vec3::new(20., 15., 20.)) < 1e-6);
    }

    #[test]
    fn opening_a_saved_flat_fastener_keeps_its_existing_bore_joint() {
        let (mut s, bevel) = chamfered_fastener_plate(false);
        run(&mut s, "timeline.edit", json!({"feature":bevel, "set":{"distance":"2.5 mm"}}));
        let pick = bore_pick_at(&s, [23.3, 15., 16.]);
        let screw = run(&mut s, "parts.fastener", json!({"family":"socket_head_cap_screw", "size":"M6", "picks":[pick]}));
        let host = &s.doc.assembly.joints.iter().find(|j| Some(j.id) == screw["joint"].as_u64()).unwrap().a;
        assert!(matches!(host.snap, solidcraft_doc::joints::Snap::CircleCenter { past_chamfer: false, .. }));
        let saved_snap = serde_json::to_value(&host.snap).unwrap();
        assert!(saved_snap.get("past_chamfer").is_none(), "old seats omit the new field");
        let old_snap: solidcraft_doc::joints::Snap = serde_json::from_value(saved_snap).unwrap();
        assert_eq!(old_snap, host.snap, "an absent field keeps the old joint");
        // The undersized cap cannot span r=3.3+2.5=5.8, so the legacy wall end is z=20-2.5=17.5.
        assert!(fastener_seat(&s, &screw).dist(Vec3::new(20., 15., 17.5)) < 1e-6);
        // This joint has the old bore-end form. After narrowing the chamfer, a fresh insert
        // would choose z=20; the existing joint still names the bore's end, now at 20-1=19.
        run(&mut s, "timeline.edit", json!({"feature":bevel, "set":{"distance":"1 mm"}}));
        assert!(fastener_seat(&s, &screw).dist(Vec3::new(20., 15., 19.)) < 1e-6);
        let before = s.doc.assembly.clone();
        let bytes = crate::io::write_design_container(&s.doc).unwrap();
        let opened = Session::new(crate::io::read_design(&bytes).unwrap());
        assert_eq!(opened.doc.assembly, before);
        assert!(fastener_seat(&opened, &screw).dist(Vec3::new(20., 15., 19.)) < 1e-6);
    }

    /// A 1.7 mm chamfer opens the 6.6 mm hole to r=3.3+1.7=5.0, just as wide as the M6 cap's head:
    /// at the chamfer's foot, z=18.3, that head would stand inside the plate.
    #[test]
    fn a_head_as_wide_as_the_chamfers_rim_rests_on_the_face() {
        let (mut s, bevel) = chamfered_fastener_plate(false);
        run(&mut s, "timeline.edit", json!({"feature":bevel, "set":{"distance":"1.7 mm"}}));
        let pick = bore_pick_at(&s, [23.3, 15., 17.]);
        let inserted = run(&mut s, "parts.fastener", json!({"family":"socket_head_cap_screw", "size":"M6", "picks":[pick]}));
        assert!(fastener_seat(&s, &inserted).dist(Vec3::new(20., 15., 20.)) < 1e-6);
        assert!(vec3(&inserted["directions"][0]).unwrap().dist(Vec3::Z) < 1e-6, "the head is outside");
    }

    /// The hole's axis is 5 mm from the plate's edge, less than the M6 washer's r=6: the washer
    /// hangs over the edge and still lies on the plate's face.
    #[test]
    fn a_washer_over_the_plates_edge_still_rests_on_the_face() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":60, "width":30, "height":20, "body_name":"Plate"}));
        run(&mut s, "solid.hole", json!({"position":[20,5,20], "diameter":6.6}));
        run(&mut s, "solid.chamfer", json!({"edges":[[23.3,5,20]], "distance":1}));
        let pick = bore_pick_at(&s, [23.3, 5., 18.]);
        let inserted = run(&mut s, "parts.fastener", json!({"family":"washer", "size":"M6", "picks":[pick]}));
        assert!(fastener_seat(&s, &inserted).dist(Vec3::new(20., 5., 20.)) < 1e-6);
    }

    #[test]
    fn a_nuts_corner_chamfer_does_not_count_as_a_flat_bearing_face() {
        let (mut base, bevel) = chamfered_fastener_plate(false);
        run(&mut base, "timeline.edit", json!({"feature":bevel, "set":{"distance":"1.5 mm"}}));
        let pick = bore_pick_at(&base, [23.3, 15., 17.]);
        // Mouth r=3.3+1.5=4.8. The nut's corners are at 10/sqrt(3)=5.77, but their chamfer
        // leaves its flat face only 10/sqrt(3)-1.2=4.57: narrower than that rim. The cap's r=5 is not.
        for (family, height) in [("hex_nut", 18.5), ("socket_head_cap_screw", 20.)] {
            let mut s = base.scratch();
            let inserted = run(&mut s, "parts.fastener", json!({"family":family, "size":"M6", "picks":[pick]}));
            assert!(fastener_seat(&s, &inserted).dist(Vec3::new(20., 15., height)) < 1e-6);
        }
    }

    #[test]
    fn a_bore_pick_uses_uncaptured_placements_without_capturing_them() {
        let mut s = Session::default();
        let component = run(&mut s, "component.create", json!({"name": "Plate"}));
        let occurrence = component["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length":40, "width":30, "height":20, "body_name":"Block"}));
        run(&mut s, "solid.hole", json!({"position":[20,15,20], "diameter":6.4}));
        run(
            &mut s,
            "occurrence.move",
            json!({
                "occurrence": occurrence, "capture": false, "move_grounded": true,
                "to_matrix": [0,0,1,100, 0,1,0,0, -1,0,0,-100]
            }),
        );
        let edges = run(&mut s, "model.edges", json!({"body": "Block"}));
        let rim = edges["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|edge| edge["name"].as_str().unwrap().contains("bore") && (vec3(&edge["mid"]).unwrap().x - 120.0).abs() < 1e-8)
            .unwrap();
        let picks = json!({"picks":[{"type":"edge", "body":"Block", "index":rim["index"], "point":rim["mid"]}]});
        let doc = s.doc.clone();
        let moves = s.pending_moves.clone();
        let pending = run(&mut s, "parts.seats", picks.clone());
        assert_eq!(s.doc, doc);
        assert_eq!(s.pending_moves, moves);
        assert!(s.pending_moves.contains_key(&occurrence));
        let seat = &pending["seats"][0];
        assert!(vec3(&seat["point"]).unwrap().dist(Vec3::new(120., 15., -120.)) < 1e-8, "{seat}");
        assert!(vec3(&seat["normal"]).unwrap().dist(Vec3::X) < 1e-8, "{seat}");
        assert_eq!(seat["origin"]["path"], json!([occurrence]));
        run(&mut s, "component.capture_position", json!({}));
        assert_eq!(pending, run(&mut s, "parts.seats", picks), "capturing preserves the selected end and the whole world frame");
    }

    #[test]
    fn bore_seats_reject_flat_faces_and_exterior_cylinders() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":40, "width":30, "height":20, "body_name":"Block"}));
        run(&mut s, "solid.hole", json!({"position":[20,15,20], "diameter":6.4, "depth":10}));
        let st = s.model.state();
        let b = &st.body("Block").unwrap().body;
        let face = (0..b.face_count())
            .find(|&face| {
                matches!(solidcraft_kernel::face_surface(b, face),
            Some(solidcraft_kernel::FaceSurface::Plane { normal, .. }) if normal.z > 0.99)
            })
            .unwrap();
        let err = s.execute("parts.seats", &json!({"picks":[{"body":"Block", "type":"face", "index":face, "point":[23.2,15.,20.]}]})).unwrap_err();
        assert!(err.to_string().contains("bore wall"), "{err}");

        let mut s = Session::default();
        run(&mut s, "solid.cylinder", json!({"radius":5, "height":12,"body_name":"Boss"}));
        let st = s.model.state();
        let b = &st.body("Boss").unwrap().body;
        let face = (0..b.face_count()).find(|&f| solidcraft_kernel::cylinder_between_rims(b, f).is_some()).unwrap();
        let err = s.execute("parts.seats", &json!({"picks":[{"body":"Boss", "type":"face", "index":face, "point":[5.,0.,1.]}]})).unwrap_err();
        assert!(err.to_string().contains("bore wall"), "{err}");
    }

    #[test]
    fn dimensions_follow_the_standard_tables() {
        let l = run(&mut Session::default(), "parts.library", json!({"family": "socket_head_cap_screw"}));
        // #33242: the Length list of every screw and bolt with a head runs on to 300 mm, with 110
        // and 150 on the way (it stopped at 120); set screws and pins keep theirs; an inch cap
        // screw's runs to 12 in (it stopped at 8).
        let lengths = |family: &str| -> Vec<f64> {
            let l = run(&mut Session::default(), "parts.library", json!({"family": family}));
            l["lengths"].as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default()
        };
        for family in ["socket_head_cap_screw", "button_head_cap_screw", "countersunk_socket_screw", "hex_bolt"] {
            let list = lengths(family);
            assert_eq!((list.first().copied(), list.last().copied()), (Some(3.0), Some(300.0)), "{family} {list:?}");
            assert!([110.0, 120.0, 130.0, 150.0, 200.0].iter().all(|l| list.contains(l)), "{family} {list:?}");
            assert!(list.windows(2).all(|w| w[0] < w[1]), "{family} {list:?}");
        }
        assert_eq!(lengths("set_screw").last().copied(), Some(120.0));
        let inch = lengths("hex_cap_screw_inch");
        assert!(inch.last().is_some_and(|l| (l - 12.0 * 25.4).abs() < 1e-9) && inch.windows(2).all(|w| w[0] < w[1]), "{inch:?}");
        for (family, name) in [("button_head_cap_screw", "BHCS M10x150"), ("hex_bolt", "Hex Bolt M10x150")] {
            let out = run(&mut Session::default(), "parts.insert", json!({"family": family, "size": "M10", "length": 150}));
            assert_eq!(out["name"], name, "{family}");
        }
        let long = run(&mut Session::default(), "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M10", "length": 150}));
        assert_eq!(long["name"], "SHCS M10x150");
        let m6 = l["sizes"].as_array().and_then(|a| a.iter().find(|x| x["size"] == "M6")).cloned().unwrap_or_default();
        assert_eq!((m6["head_diameter"].as_f64(), m6["head_height"].as_f64(), m6["socket"].as_f64()), (Some(10.0), Some(6.0), Some(5.0)));
        // An M6 x 20 cap screw: head Ø10 x 6, shank 20 long.
        let mut s = Session::default();
        run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20}));
        let (lo, hi) = bbox(&s, "SHCS M6x20");
        assert!((hi.x - lo.x - 10.0).abs() < 1e-6 && (lo.z + 20.0).abs() < 1e-6 && (hi.z - 6.0).abs() < 1e-6, "{lo:?} {hi:?}");
        assert!(s.model.state().threads.iter().any(|t| t.designation.starts_with("M6")), "{:?}", s.model.state().threads);
        // An M8 nut: 13 across flats (14.43 across corners), 6.8 high.
        let mut n = Session::default();
        run(&mut n, "parts.insert", json!({"family": "hex_nut", "size": "M8"}));
        let (lo, hi) = bbox(&n, "Hex Nut M8");
        let (w, h) = ((hi.x - lo.x).max(hi.y - lo.y), hi.z - lo.z);
        assert!((w - 13.0 / (std::f64::consts::PI / 6.0).det_cos()).abs() < 1e-6 && (h - 6.8).abs() < 1e-6, "{w} {h}");
        // A 608 bearing: 8 x 22 x 7.
        let mut b = Session::default();
        run(&mut b, "parts.insert", json!({"family": "bearing", "size": "608"}));
        let (lo, hi) = bbox(&b, "Bearing 608");
        assert!((hi.x - lo.x - 22.0).abs() < 1e-6 && (hi.z - lo.z - 7.0).abs() < 1e-6);
        assert!(b.execute("parts.insert", &json!({"family": "hex_nut", "size": "M7"})).is_err());
    }

    /// The Length list of a dialog opens on the length an insert gets when none is asked for,
    /// so the library reports that length for every size of every family that has lengths. The
    /// rule differs by family, so the reported value is the one the part is actually built to.
    #[test]
    fn the_library_reports_the_default_length_of_every_size() {
        let all = run(&mut Session::default(), "parts.library", json!({}));
        let families = all["families"].as_array().cloned().unwrap_or_default();
        assert!(!families.is_empty(), "{all}");
        for fam in families {
            let id = fam["family"].as_str().unwrap_or_default().to_string();
            let standard: Vec<f64> = fam["lengths"].as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
            for row in fam["sizes"].as_array().cloned().unwrap_or_default() {
                let size = row["size"].as_str().unwrap_or_default().to_string();
                let reported = row["default_length"].as_f64();
                if standard.is_empty() {
                    assert!(reported.is_none(), "{id} {size} has no lengths of its own but reports a default");
                    continue;
                }
                // What an insert that asks for no length is actually built to.
                let mut s = Session::default();
                let out = run(&mut s, "parts.insert", json!({"family": id, "size": size}));
                let built = s.doc.parts.get(&out["component"].as_u64().unwrap_or(0)).and_then(|p| p.length);
                assert_eq!(reported, built, "{id} {size}: reported default is not what an insert builds");
                assert!(standard.iter().any(|l| Some(*l) == reported), "{id} {size}: {reported:?} is not one of the standard lengths");
            }
        }
    }

    /// #10316: ASME/ANSI inch hex cap screws, hex nuts and SAE/USS washers, tabled in inches and
    /// built in millimetres, with sizes from the UNC/UNF thread catalogue and fractional-inch names.
    #[test]
    fn inch_parts_follow_the_asme_and_ansi_tables() {
        const IN: f64 = 25.4;
        let across_corners = |af: f64| af / (std::f64::consts::PI / 6.0).det_cos();
        let part_number = |s: &Session, out: &Value| {
            let comp = out["component"].as_u64().unwrap_or(0);
            s.doc.components.iter().find(|c| c.id == comp).and_then(|c| c.metadata.text(solidcraft_doc::metadata::PART_NUMBER)).map(str::to_string)
        };
        // Every nominal size 1/4 to 1 but 9/16, coarse and fine.
        let l = run(&mut Session::default(), "parts.library", json!({"family": "hex_cap_screw_inch"}));
        let sizes: Vec<&str> = l["sizes"].as_array().map(|a| a.iter().filter_map(|x| x["size"].as_str()).collect()).unwrap_or_default();
        assert_eq!(sizes.len(), 18, "{sizes:?}");
        assert_eq!(sizes[..2], ["1/4-20 UNC", "1/4-28 UNF"]);
        assert_eq!(sizes[16..], ["1-8 UNC", "1-12 UNF"]);
        assert_eq!((l["standard"].as_str(), l["system"].as_str()), (Some("ASME B18.2.1"), Some("inch")));
        let lengths: Vec<f64> = l["lengths"].as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
        assert_eq!((lengths.first().copied(), lengths.last().copied(), lengths.len()), (Some(0.5 * IN), Some(12.0 * IN), 23));
        // A 1/2-13 x 2 cap screw: 3/4 across flats, head 0.312 high, shank 2 in long, no thread mark.
        let mut s = Session::default();
        let out = run(&mut s, "parts.insert", json!({"family": "hex_cap_screw_inch", "size": "1/2-13 UNC", "length": 2.0 * IN}));
        assert_eq!(out["name"], "Hex Cap Screw 1/2-13 UNC x 2");
        assert_eq!(part_number(&s, &out).as_deref(), Some("ASME B18.2.1 1/2-13 UNC x 2"));
        let (lo, hi) = bbox(&s, "Hex Cap Screw 1/2-13 UNC x 2");
        let w = (hi.x - lo.x).max(hi.y - lo.y);
        assert!((w - across_corners(0.75 * IN)).abs() < 1e-6 && (lo.z + 2.0 * IN).abs() < 1e-6 && (hi.z - 0.312 * IN).abs() < 1e-6, "{lo:?} {hi:?}");
        assert!(s.model.state().threads.is_empty(), "solid.thread takes only metric designations (#9571)");
        // Its default length is the first standard length at or above 2.5 d: 1-1/4 for a 1/2.
        let mut d = Session::default();
        assert_eq!(
            run(&mut d, "parts.insert", json!({"family": "hex_cap_screw_inch", "size": "1/2-20 UNF"}))["name"],
            "Hex Cap Screw 1/2-20 UNF x 1-1/4"
        );
        // A 1/2-13 nut: 3/4 across flats, 0.438 thick, with the 1/2 in hole through it.
        let mut n = Session::default();
        let out = run(&mut n, "parts.insert", json!({"family": "hex_nut_inch", "size": "1/2-13 UNC"}));
        assert_eq!(part_number(&n, &out).as_deref(), Some("ASME B18.2.2 1/2-13 UNC"));
        let (lo, hi) = bbox(&n, "Hex Nut 1/2-13 UNC");
        let (w, h) = ((hi.x - lo.x).max(hi.y - lo.y), hi.z - lo.z);
        assert!((w - across_corners(0.75 * IN)).abs() < 1e-6 && (h - 0.438 * IN).abs() < 1e-6, "{w} {h}");
        // 1/2 washers: SAE 1.062 x 0.095, USS 1.375 x 0.109, the series in the part number.
        for (family, label, od, t, number) in [
            ("washer_sae", "SAE Washer 1/2", 1.062, 0.095, "ANSI B18.22.1 1/2 N"),
            ("washer_uss", "USS Washer 1/2", 1.375, 0.109, "ANSI B18.22.1 1/2 W"),
        ] {
            let mut w = Session::default();
            let out = run(&mut w, "parts.insert", json!({"family": family, "size": "1/2"}));
            assert_eq!(part_number(&w, &out).as_deref(), Some(number));
            let (lo, hi) = bbox(&w, label);
            assert!((hi.x - lo.x - od * IN).abs() < 1e-6 && (hi.z - lo.z - t * IN).abs() < 1e-6, "{family}: {lo:?} {hi:?}");
        }
        // Resizing keeps it inch, and sizes the tables don't have are refused.
        let r = run(&mut s, "parts.resize", json!({"component": "Hex Cap Screw 1/2-13 UNC x 2", "size": "3/8-16 UNC", "length": 1.0 * IN}));
        assert_eq!(r["name"], "Hex Cap Screw 3/8-16 UNC x 1");
        for (family, size) in [
            ("hex_cap_screw_inch", "9/16-12 UNC"),
            ("hex_cap_screw_inch", "#10-24 UNC"),
            ("hex_cap_screw_inch", "M12"),
            ("hex_cap_screw_inch", "1/2-20 UNC"),
            ("hex_nut_inch", "1/2"),
            ("washer_sae", "9/16"),
            ("washer_uss", "1/2-13 UNC"),
        ] {
            assert!(Session::default().execute("parts.insert", &json!({"family": family, "size": size})).is_err(), "{family} {size}");
        }
    }

    /// Every part's thread is the document crate's thread model, the thread service's: the d and
    /// pitch `parts.library` lists for a metric size are the ISO metric coarse size of that name
    /// (ISO 261 and ISO 262: M3.5 is 3.5 x 0.6, M12 12 x 1.75, M33 33 x 3.5, the GOST tables' coarse
    /// pitches too), and an inch size's are its UNC or UNF thread's (1/2-13 UNC: 12.7 mm, 25.4/13
    /// mm). A part's cosmetic thread is that size.
    #[test]
    fn parts_read_their_threads_from_the_thread_service() {
        use solidcraft_doc::thread_forms::ThreadItem;
        let coarse = solidcraft_doc::series_sizes(ThreadItem::IsoMetricCoarse);
        let all = run(&mut Session::default(), "parts.library", json!({}));
        let mut checked = 0;
        for family in all["families"].as_array().unwrap() {
            let id = family["family"].as_str().unwrap();
            for row in family["sizes"].as_array().into_iter().flatten().filter(|r| r.get("pitch").is_some()) {
                let size = row["size"].as_str().unwrap();
                let thread = solidcraft_doc::read_thread(size).unwrap();
                assert_eq!((row["d"].as_f64(), row["pitch"].as_f64()), (Some(thread.major_diameter), Some(thread.pitch)), "{id} {size}");
                if family["system"] == "metric" {
                    assert!(coarse.iter().any(|c| c == size), "{id} {size} is an ISO metric coarse size");
                } else {
                    assert!(matches!(thread.series, ThreadItem::Unc | ThreadItem::Unf), "{id} {size}");
                }
                checked += 1;
            }
        }
        assert!(checked > 100, "{checked} sizes");
        for (family, size, d, pitch) in [
            ("hex_bolt_gost", "M12", 12.0, 1.75),
            ("hex_nut_thin_gost", "M3.5", 3.5, 0.6),
            ("socket_head_cap_screw_gost", "M33", 33.0, 3.5),
            ("hex_cap_screw_inch", "1/2-13 UNC", 12.7, 25.4 / 13.0),
        ] {
            let listed = run(&mut Session::default(), "parts.library", json!({"family": family}));
            let row = listed["sizes"].as_array().and_then(|a| a.iter().find(|x| x["size"] == size)).cloned().unwrap();
            let (got_d, got_pitch) = (row["d"].as_f64().unwrap(), row["pitch"].as_f64().unwrap());
            assert!((got_d - d).abs() < 1e-9 && (got_pitch - pitch).abs() < 1e-12, "{family} {size}: {row}");
        }
        let mut s = Session::default();
        run(&mut s, "parts.insert", json!({"family": "hex_nut_thin_gost", "size": "M3.5"}));
        let threads = s.model.state().threads.clone();
        let m3_5 =
            |t: &solidcraft_doc::ThreadInfo| t.designation == "M3.5" && (t.pitch - 0.6).abs() < 1e-12 && t.series == ThreadItem::IsoMetricCoarse;
        assert!(threads.iter().any(m3_5), "{threads:?}");
    }

    /// The thread catalogue lists more unified sizes than the tables have rows for (9/16, 1 1/8 and
    /// up, #5, and the UNEF, UN and UNS series): the inch screws and nuts keep their nine sizes.
    #[test]
    fn inch_parts_keep_their_nine_sizes_beside_the_thread_catalogue() {
        for family in ["hex_cap_screw_inch", "hex_nut_inch"] {
            let listed = run(&mut Session::default(), "parts.library", json!({"family": family}));
            assert_eq!(listed["sizes"].as_array().map(Vec::len), Some(18), "{family}");
            for size in ["9/16-18 UNF", "1 1/8-7 UNC", "#5-40 UNC", "1/4-32 UNEF"] {
                assert!(Session::default().execute("parts.insert", &json!({"family": family, "size": size})).is_err(), "{family} {size}");
            }
        }
    }

    /// The GOST families are metric families of their own: hex bolts (GOST 7798-70), socket head cap
    /// screws (GOST 11738-84), set screws (GOST 11074-93), hex nuts (GOST 5915-70), thin hex nuts
    /// (GOST 5916-70), plain and large washers (GOST 11371-78, GOST 6958-78) and parallel pins
    /// (GOST 3128-70). Their sizes, lengths and part numbers are their standards', which run further
    /// than the ISO tables here and differ from them at some sizes.
    #[test]
    fn gost_parts_follow_the_gost_tables() {
        let across_corners = |af: f64| af / (std::f64::consts::PI / 6.0).det_cos();
        let part_number = |s: &Session, component: &Value| {
            let comp = component.as_u64().unwrap_or(0);
            s.doc.components.iter().find(|c| c.id == comp).and_then(|c| c.metadata.text(solidcraft_doc::metadata::PART_NUMBER)).map(str::to_string)
        };
        let library = |family: &str| run(&mut Session::default(), "parts.library", json!({"family": family}));
        // A family's standard, its first and last size and how many it has, and the same of its lengths.
        let range = |l: &Value| -> (String, String, String, usize, Option<(f64, f64, usize)>) {
            let sizes: Vec<&str> = l["sizes"].as_array().map(|a| a.iter().filter_map(|x| x["size"].as_str()).collect()).unwrap_or_default();
            let lengths: Vec<f64> = l["lengths"].as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
            (
                l["standard"].as_str().unwrap_or_default().to_string(),
                sizes.first().copied().unwrap_or_default().to_string(),
                sizes.last().copied().unwrap_or_default().to_string(),
                sizes.len(),
                lengths.first().zip(lengths.last()).map(|(a, b)| (*a, *b, lengths.len())),
            )
        };
        let row = |l: &Value, size: &str| l["sizes"].as_array().and_then(|a| a.iter().find(|x| x["size"] == size)).cloned().unwrap_or_default();
        // They are listed with the metric families, after the ISO ones.
        let all = run(&mut Session::default(), "parts.library", json!({}));
        let metric: Vec<&str> = all["families"]
            .as_array()
            .map(|a| a.iter().filter(|f| f["system"] == "metric").filter_map(|f| f["family"].as_str()).collect())
            .unwrap_or_default();
        let gost = [
            "hex_bolt_gost",
            "socket_head_cap_screw_gost",
            "set_screw_gost",
            "hex_nut_gost",
            "hex_nut_thin_gost",
            "washer_gost",
            "washer_large_gost",
            "dowel_pin_gost",
        ];
        assert_eq!(metric[metric.len() - gost.len()..], gost, "{metric:?}");
        // Each family's range is its standard's.
        for (family, standard, first, last, sizes, lengths) in [
            ("hex_bolt_gost", "GOST 7798-70", "M6", "M48", 15, Some((8.0, 300.0, 35))),
            ("socket_head_cap_screw_gost", "GOST 11738-84", "M3", "M36", 17, Some((5.0, 200.0, 32))),
            ("set_screw_gost", "GOST 11074-93", "M1.6", "M24", 13, Some((2.0, 100.0, 23))),
            ("hex_nut_gost", "GOST 5915-70", "M1.6", "M48", 22, None),
            ("hex_nut_thin_gost", "GOST 5916-70", "M1", "M48", 24, None),
            ("washer_gost", "GOST 11371-78", "M1", "M48", 27, None),
            ("washer_large_gost", "GOST 6958-78", "M1", "M36", 22, None),
            ("dowel_pin_gost", "GOST 3128-70", "0.6", "50", 20, Some((2.0, 280.0, 43))),
        ] {
            let l = library(family);
            assert_eq!(range(&l), (standard.to_string(), first.to_string(), last.to_string(), sizes, lengths), "{family}");
            assert_eq!(l["system"], "metric", "{family}");
        }
        let m12 = row(&library("hex_bolt_gost"), "M12");
        assert_eq!((m12["pitch"].as_f64(), m12["across_flats"].as_f64(), m12["head_height"].as_f64()), (Some(1.75), Some(18.0), Some(7.5)));
        let m22 = row(&library("socket_head_cap_screw_gost"), "M22");
        let dims = [&m22["head_diameter"], &m22["head_height"], &m22["socket"], &m22["socket_depth"]].map(|v| v.as_f64());
        assert_eq!(dims, [Some(33.0), Some(22.0), Some(17.0), Some(11.0)]);
        // An M12 x 60 bolt: 18 across flats, head 7.5 high, shank 60 long, an M12 thread on it.
        let mut s = Session::default();
        let out = run(&mut s, "parts.insert", json!({"family": "hex_bolt_gost", "size": "M12", "length": 60}));
        assert_eq!(out["name"], "Hex Bolt M12x60");
        assert_eq!(part_number(&s, &out["component"]).as_deref(), Some("GOST 7798-70 M12x60"));
        let (lo, hi) = bbox(&s, "Hex Bolt M12x60");
        let w = (hi.x - lo.x).max(hi.y - lo.y);
        assert!((w - across_corners(18.0)).abs() < 1e-6 && (lo.z + 60.0).abs() < 1e-6 && (hi.z - 7.5).abs() < 1e-6, "{lo:?} {hi:?}");
        assert!(s.model.state().threads.iter().any(|t| t.designation.starts_with("M12")), "{:?}", s.model.state().threads);
        // A default length is the first of the standard's at or above 2.5 d for a bolt or a screw
        // (120 for an M48 bolt, where the ISO families' lengths stop), d for a set screw and 4 d for
        // a pin.
        for (family, size, name) in [
            ("hex_bolt_gost", "M12", "Hex Bolt M12x30"),
            ("hex_bolt_gost", "M48", "Hex Bolt M48x120"),
            ("socket_head_cap_screw_gost", "M36", "SHCS M36x90"),
            ("set_screw_gost", "M16", "Set Screw M16x16"),
            ("dowel_pin_gost", "0.6", "Dowel Pin 0.6x2.5"),
            ("dowel_pin_gost", "50", "Dowel Pin 50x200"),
        ] {
            assert_eq!(run(&mut Session::default(), "parts.insert", json!({"family": family, "size": size}))["name"], name, "{family} {size}");
        }
        // An M22 x 60 socket head cap screw: head Ø33 x 22, shank 60 long.
        let mut c = Session::default();
        let out = run(&mut c, "parts.insert", json!({"family": "socket_head_cap_screw_gost", "size": "M22", "length": 60}));
        assert_eq!(part_number(&c, &out["component"]).as_deref(), Some("GOST 11738-84 M22x60"));
        let (lo, hi) = bbox(&c, "SHCS M22x60");
        assert!((hi.x - lo.x - 33.0).abs() < 1e-6 && (lo.z + 60.0).abs() < 1e-6 && (hi.z - 22.0).abs() < 1e-6, "{lo:?} {hi:?}");
        // An M16 x 16 set screw and a 10 x 40 pin: plain rods below the seating plane.
        for (family, size, name, number, d, len) in [
            ("set_screw_gost", "M16", "Set Screw M16x16", "GOST 11074-93 M16x16", 16.0, 16.0),
            ("dowel_pin_gost", "10", "Dowel Pin 10x40", "GOST 3128-70 10x40", 10.0, 40.0),
        ] {
            let mut r = Session::default();
            let out = run(&mut r, "parts.insert", json!({"family": family, "size": size}));
            assert_eq!(part_number(&r, &out["component"]).as_deref(), Some(number));
            let (lo, hi) = bbox(&r, name);
            assert!((hi.x - lo.x - d).abs() < 1e-6 && (lo.z + len).abs() < 1e-6 && hi.z.abs() < 1e-6, "{family}: {lo:?} {hi:?}");
        }
        // Nuts: an M27 nut is 41 across flats and 23.6 high (ISO 4032 has 23.8), an M12 thin nut
        // 18 across flats and 6 high.
        for (family, size, name, number, af, m) in [
            ("hex_nut_gost", "M27", "Hex Nut M27", "GOST 5915-70 M27", 41.0, 23.6),
            ("hex_nut_thin_gost", "M12", "Thin Hex Nut M12", "GOST 5916-70 M12", 18.0, 6.0),
        ] {
            let mut n = Session::default();
            let out = run(&mut n, "parts.insert", json!({"family": family, "size": size}));
            assert_eq!(part_number(&n, &out["component"]).as_deref(), Some(number));
            let (lo, hi) = bbox(&n, name);
            let (w, h) = ((hi.x - lo.x).max(hi.y - lo.y), hi.z - lo.z);
            assert!((w - across_corners(af)).abs() < 1e-6 && (h - m).abs() < 1e-6, "{family}: {w} {h}");
        }
        // Washers: M42 is Ø78 x 7, and a large M12 washer Ø37 x 3 where the plain one is Ø24 x 2.5.
        for (family, size, name, number, od, t) in [
            ("washer_gost", "M42", "Washer M42", "GOST 11371-78 M42", 78.0, 7.0),
            ("washer_gost", "M12", "Washer M12", "GOST 11371-78 M12", 24.0, 2.5),
            ("washer_large_gost", "M12", "Large Washer M12", "GOST 6958-78 M12", 37.0, 3.0),
        ] {
            let mut w = Session::default();
            let out = run(&mut w, "parts.insert", json!({"family": family, "size": size}));
            assert_eq!(part_number(&w, &out["component"]).as_deref(), Some(number));
            let (lo, hi) = bbox(&w, name);
            assert!((hi.x - lo.x - od).abs() < 1e-6 && (hi.z - lo.z - t).abs() < 1e-6, "{family} {size}: {lo:?} {hi:?}");
        }
        // Resizing keeps the family, and a size its standard does not have is refused: the bolts
        // start at M6, the screws at M3, the large grade A washers stop at M36.
        let r = run(&mut s, "parts.resize", json!({"component": "Hex Bolt M12x60", "size": "M16", "length": 80}));
        assert_eq!(r["name"], "Hex Bolt M16x80");
        assert_eq!(part_number(&s, &r["component"]).as_deref(), Some("GOST 7798-70 M16x80"));
        for (family, size) in [
            ("hex_bolt_gost", "M5"),
            ("hex_bolt_gost", "M33"),
            ("socket_head_cap_screw_gost", "M2"),
            ("set_screw_gost", "M14"),
            ("hex_nut_gost", "M33"),
            ("hex_nut_thin_gost", "M33"),
            ("washer_gost", "1/2"),
            ("washer_large_gost", "M42"),
            ("dowel_pin_gost", "7"),
        ] {
            assert!(Session::default().execute("parts.insert", &json!({"family": family, "size": size})).is_err(), "{family} {size}");
        }
    }

    /// Two spellings of one size are one part: the name, part number and bill-of-materials row
    /// are the standard's (`M6`, `1/4-20 UNC`), not the spelling the caller used.
    #[test]
    fn a_size_spelled_two_ways_is_one_part() {
        let mut s = Session::default();
        for size in ["M6", "m6"] {
            let out = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": size, "length": 20}));
            assert!(out["name"].as_str().is_some_and(|n| n.starts_with("SHCS M6x20")), "{size}: {out}");
        }
        for size in ["1/4-20 UNC", "1/4-20 unc", " 1/4-20 UNC "] {
            let out = run(&mut s, "parts.insert", json!({"family": "hex_cap_screw_inch", "size": size, "length": 25.4}));
            assert!(out["name"].as_str().is_some_and(|n| n.starts_with("Hex Cap Screw 1/4-20 UNC x 1")), "{size:?}: {out}");
        }
        let rows = run(&mut s, "assembly.bom", json!({}))["rows"].as_array().cloned().unwrap_or_default();
        let parts: Vec<(&str, u64)> = rows.iter().map(|r| (r["part_number"].as_str().unwrap_or(""), r["count"].as_u64().unwrap_or(0))).collect();
        assert_eq!(parts, [("ASME B18.2.1 1/4-20 UNC x 1", 3), ("ISO 4762 M6x20", 2)], "{rows:?}");
        // A nut is named by its standard's size too.
        let out = run(&mut s, "parts.insert", json!({"family": "hex_nut_inch", "size": "1/4-20 unc"}));
        assert_eq!(out["name"].as_str().map(|n| n.starts_with("Hex Nut 1/4-20 UNC")), Some(true), "{out}");
    }

    #[test]
    fn a_copied_diameter_keeps_the_length_only_for_the_same_size() {
        // At 8 mm the first standard length at least 4d (pins) or 2.5d (shoulder) differs by family.
        for (family, default_at_8) in [("dowel_pin", 35.0), ("shoulder_screw", 20.0), ("dowel_pin_gost", 32.0)] {
            let mut s = Session::default();
            let inserted = run(&mut s, "parts.insert", json!({"family": family, "size": "⌀6", "length": 40}));
            let comp = inserted["component"].as_u64().unwrap();
            assert_eq!(s.doc.parts[&comp].size, "6", "{family}");
            for size in ["⌀6", "Ø6", "6.0", "6"] {
                run(&mut s, "parts.resize", json!({"component": comp, "size": size}));
                assert_eq!(s.doc.parts[&comp].length, Some(40.0), "{family} {size}");
            }
            run(&mut s, "parts.resize", json!({"component": comp, "size": "⌀8"}));
            let part = &s.doc.parts[&comp];
            assert_eq!((part.size.as_str(), part.length), ("8", Some(default_at_8)), "{family}");
        }
    }

    #[test]
    fn a_part_saved_with_another_spelling_keeps_its_length() {
        for (family, size, saved, length) in [("socket_head_cap_screw", "M6", "m6", 20.0), ("hex_cap_screw_inch", "1/4-20 UNC", "1/4-20 unc", 25.4)] {
            let mut s = Session::default();
            let out = run(&mut s, "parts.insert", json!({"family": family, "size": size, "length": length}));
            let comp = out["component"].as_u64().unwrap_or(0);
            // As a design saved before the size was respelled holds it.
            if let Some(part) = s.doc_mut().parts.get_mut(&comp) {
                part.size = saved.to_string();
            }
            let held = |s: &Session| s.doc.parts.get(&comp).map(|p| (p.size.clone(), p.length));
            // Only a metric part has a thread mode to change.
            let mut change = json!({"component": comp});
            if family == "socket_head_cap_screw" {
                change["thread"] = json!("modeled");
            }
            run(&mut s, "parts.resize", change);
            assert_eq!(held(&s), Some((saved.to_string(), Some(length))), "{saved}: no size given");
            run(&mut s, "parts.resize", json!({"component": comp, "size": saved}));
            assert_eq!(held(&s), Some((size.to_string(), Some(length))), "{saved}: its own size given");
        }
    }

    #[test]
    fn inch_lengths_read_as_fractions() {
        assert_eq!(super::part_length_label("hex_cap_screw_inch", 1.5 * 25.4).as_deref(), Some("1-1/2 in"));
        assert_eq!(super::part_length_label("hex_cap_screw_inch", 0.75 * 25.4).as_deref(), Some("3/4 in"));
        assert_eq!(super::part_length_label("hex_cap_screw_inch", 8.0 * 25.4).as_deref(), Some("8 in"));
        // Off the 1/64 grid, or a metric family: shown as millimetres in the design's units.
        assert_eq!(super::part_length_label("hex_cap_screw_inch", 20.0), None);
        assert_eq!(super::part_length_label("socket_head_cap_screw", 25.4), None);
        for bad in [f64::NAN, f64::INFINITY, -25.4, 0.0, 1e300] {
            assert_eq!(super::part_length_label("hex_cap_screw_inch", bad), None, "{bad}");
        }
    }

    /// #7692: a button head cap screw (ISO 7380-1) takes the same parameters as a socket head
    /// cap screw, with a domed crown in place of the cylindrical head.
    #[test]
    fn a_button_head_is_domed_over_the_shank() {
        let l = run(&mut Session::default(), "parts.library", json!({"family": "button_head_cap_screw"}));
        let m6 = l["sizes"].as_array().and_then(|a| a.iter().find(|x| x["size"] == "M6")).cloned().unwrap_or_default();
        assert_eq!((m6["head_diameter"].as_f64(), m6["head_height"].as_f64(), m6["socket"].as_f64()), (Some(10.5), Some(3.3), Some(4.0)));
        // ISO 7380-1 has no M14 or larger than M16; the lengths are a screw's. M2 and M2.5 are the
        // suppliers' sizes, which the standard does not have: their rows say so.
        let sizes: Vec<&str> = l["sizes"].as_array().map(|a| a.iter().filter_map(|x| x["size"].as_str()).collect()).unwrap_or_default();
        assert_eq!(sizes, ["M2", "M2.5", "M3", "M4", "M5", "M6", "M8", "M10", "M12", "M16"]);
        let off: Vec<&str> = l["sizes"]
            .as_array()
            .map(|a| a.iter().filter(|x| x["in_standard"] == false).filter_map(|x| x["size"].as_str()).collect())
            .unwrap_or_default();
        assert_eq!(off, ["M2", "M2.5"]);
        // Insert Part still opens the button head, countersunk and set screws on M3, as before
        // the smaller sizes came first; every other metric family opens on its first size.
        let all = run(&mut Session::default(), "parts.library", json!({}));
        let opening: Vec<(String, String)> = all["families"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|f| f["system"] == "metric")
            .flat_map(|f| {
                let id = f["family"].as_str().unwrap_or_default().to_string();
                f["sizes"].as_array().into_iter().flatten().filter(|x| x["default_size"] == true).map(move |x| (id.clone(), x["size"].to_string()))
            })
            .collect();
        let want = [("button_head_cap_screw", "\"M3\""), ("countersunk_socket_screw", "\"M3\""), ("set_screw", "\"M3\"")];
        assert_eq!(opening, want.map(|(a, b)| (a.to_string(), b.to_string())));
        // An M2 x 5: head Ø3.5, 1.3 high, and a part number that names no standard.
        let mut small = Session::default();
        run(&mut small, "parts.insert", json!({"family": "button_head_cap_screw", "size": "M2", "length": 5}));
        let (lo, hi) = bbox(&small, "BHCS M2x5");
        assert!((hi.x - lo.x - 3.5).abs() < 1e-6 && (lo.z + 5.0).abs() < 1e-6 && (hi.z - 1.3).abs() < 1e-6, "{lo:?} {hi:?}");
        let comp = small.doc.components.iter().find(|c| c.name.starts_with("BHCS")).map(|c| c.id).unwrap_or(0);
        let number = small.doc.components.iter().find(|c| c.id == comp).and_then(|c| c.metadata.text(solidcraft_doc::metadata::PART_NUMBER));
        assert_eq!(number, Some("M2x5"));
        assert!(l["lengths"].as_array().is_some_and(|a| !a.is_empty()), "{l}");
        // An M6 x 20 button head: head Ø10.5, 3.3 high over the seating plane, shank 20 long.
        let mut s = Session::default();
        run(&mut s, "parts.insert", json!({"family": "button_head_cap_screw", "size": "M6", "length": 20}));
        let (lo, hi) = bbox(&s, "BHCS M6x20");
        assert!((hi.x - lo.x - 10.5).abs() < 1e-3 && (lo.z + 20.0).abs() < 1e-6 && (hi.z - 3.3).abs() < 1e-3, "{lo:?} {hi:?}");
        assert!(s.model.state().threads.iter().any(|t| t.designation.starts_with("M6")), "{:?}", s.model.state().threads);
        // The profile: full width at the rim and up the flank (0.15 k = 0.50 high), drawing in
        // over the crown (r = 4.62 halfway up the head), and a flat top of 0.7 s = 2.8, which
        // leaves a ring of material around the socket's corners at r = 2.31.
        let st = s.world_state().unwrap();
        let widest = |above: f64| {
            st.bodies.iter().flat_map(|b| b.mesh().positions.clone()).filter(|p| p.z > above).map(|p| p.x.det_hypot(p.y)).fold(0.0, f64::max)
        };
        assert!((5.2..5.26).contains(&widest(-0.1)), "the rim: {}", widest(-0.1));
        assert!((5.2..5.26).contains(&widest(0.3)), "the flank: {}", widest(0.3));
        assert!((3.5..4.7).contains(&widest(1.65)), "the crown halfway up: {}", widest(1.65));
        assert!((2.6..2.9).contains(&widest(3.29)), "the flat top: {}", widest(3.29));
        // Its part number is the standard and size, as the other families' are.
        let comp = s.doc.components.iter().find(|c| c.name.starts_with("BHCS")).map(|c| c.id).unwrap_or(0);
        let number = s.doc.components.iter().find(|c| c.id == comp).and_then(|c| c.metadata.text(solidcraft_doc::metadata::PART_NUMBER));
        assert_eq!(number, Some("ISO 7380-1 M6x20"));
    }

    /// #13361: a countersunk socket screw (ISO 10642) takes the same parameters as the other
    /// screws, with a 90° cone sunk below its seating plane: the top of the head is level with
    /// the face, and the length counts the head.
    #[test]
    fn head_sizes_are_read_in_every_form_clearance_takes() {
        // `clearance` reads `6`, `m6`, `M6.0` and `M6x1` as M6 (clearance_diameter); `head` must too.
        for size in ["M6", "6", "m6", "M6.0", " M6x1 ", "6X1"] {
            assert_eq!(
                super::countersunk_head("ISO 10642", size).unwrap().unwrap(),
                super::countersunk_head("ISO 10642", "M6").unwrap().unwrap(),
                "{size}"
            );
            assert_eq!(super::cap_screw_head("ISO 4762", size).unwrap(), super::cap_screw_head("ISO 4762", "M6").unwrap(), "{size}");
        }
        assert_eq!(super::cap_screw_head("ISO 4762", "3.0").unwrap(), super::cap_screw_head("ISO 4762", "M3").unwrap());
        // Still refused, and named as written: a size the table lacks, or not a size at all.
        assert!(super::countersunk_head("ISO 10642", "1.6").unwrap().unwrap_err().contains("`M1.6`"));
        assert!(super::cap_screw_head("ISO 4762", "big").unwrap_err().contains("`big`"));
    }

    #[test]
    fn a_countersunk_head_is_a_cone_sunk_below_the_seating_plane() {
        let l = run(&mut Session::default(), "parts.library", json!({"family": "countersunk_socket_screw"}));
        let row = |size: &str| l["sizes"].as_array().and_then(|a| a.iter().find(|x| x["size"] == size)).cloned().unwrap_or_default();
        let m6 = row("M6");
        let dims = [&m6["head_diameter"], &m6["head_height"], &m6["socket"], &m6["socket_depth"]].map(|v| v.as_f64());
        assert_eq!(dims, [Some(13.44), Some(3.72), Some(4.0), Some(2.2)]);
        // The cone is 90° at every size: k is half the way from the shank to dk.
        let sizes: Vec<&str> = l["sizes"].as_array().map(|a| a.iter().filter_map(|x| x["size"].as_str()).collect()).unwrap_or_default();
        assert_eq!(sizes, ["M2", "M2.5", "M3", "M4", "M5", "M6", "M8", "M10", "M12", "M14", "M16", "M20"]);
        for size in sizes {
            let (d, dk, k) = (
                row(size)["d"].as_f64().unwrap_or(0.0),
                row(size)["head_diameter"].as_f64().unwrap_or(0.0),
                row(size)["head_height"].as_f64().unwrap_or(0.0),
            );
            assert!(((dk - d) / 2.0 - k).abs() < 0.006, "{size}: dk {dk}, d {d}, k {k}");
        }
        assert!(l["lengths"].as_array().is_some_and(|a| !a.is_empty()), "{l}");
        // An M6 x 20: head Ø13.44 at the top, which is z = 0; the whole 20 hangs below it.
        let mut s = Session::default();
        run(&mut s, "parts.insert", json!({"family": "countersunk_socket_screw", "size": "M6", "length": 20}));
        let (lo, hi) = bbox(&s, "CSK M6x20");
        assert!((hi.x - lo.x - 13.44).abs() < 1e-3 && (lo.z + 20.0).abs() < 1e-6 && hi.z.abs() < 1e-6, "{lo:?} {hi:?}");
        assert!(s.model.state().threads.iter().any(|t| t.designation.starts_with("M6")), "{:?}", s.model.state().threads);
        // The profile: the rim at the top, the shank (Ø6) below the cone, and the cone's foot
        // 3.72 down, where it meets the shank.
        let st = s.world_state().unwrap();
        let points: Vec<_> = st.bodies.iter().flat_map(|b| b.mesh().positions.clone()).collect();
        let radius = |p: &cad_values::Vec3| p.x.det_hypot(p.y);
        let rim = points.iter().filter(|p| p.z > -0.01).map(radius).fold(0.0, f64::max);
        let shank = points.iter().filter(|p| p.z < -3.8).map(radius).fold(0.0, f64::max);
        // The cone's foot is the highest ring of the shank's radius below the top; the mesh
        // splits the cone itself into rings of its own, so the cone is not measured by vertices.
        let foot = points.iter().filter(|p| (radius(p) - 3.0).abs() < 1e-3 && p.z < -0.5).map(|p| p.z).fold(f64::MIN, f64::max);
        assert!((rim - 6.72).abs() < 1e-3, "the rim: {rim}");
        assert!((shank - 3.0).abs() < 1e-3, "the shank: {shank}");
        assert!((foot + 3.72).abs() < 1e-3, "the cone's foot: {foot}");
        let comp = s.doc.components.iter().find(|c| c.name.starts_with("CSK")).map(|c| c.id).unwrap_or(0);
        let number = s.doc.components.iter().find(|c| c.id == comp).and_then(|c| c.metadata.text(solidcraft_doc::metadata::PART_NUMBER));
        assert_eq!(number, Some("ISO 10642 M6x20"));
        // The length counts the head, so one no longer than the head is refused, and nothing is made.
        let mut short = Session::default();
        assert!(short.execute("parts.insert", &json!({"family": "countersunk_socket_screw", "size": "M20", "length": 8})).is_err());
        assert!(short.doc.components.is_empty());
    }

    /// #13361: seated at a countersunk hole (picked where the countersink meets the bore), the
    /// head's cone lies in the countersink and its top is level with the face, not at the bore.
    #[test]
    fn a_countersunk_screw_seats_flush_in_a_countersunk_hole() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
        let hole = json!({"position": [20, 15, 10], "type": "countersink", "diameter": 6.6, "cs_diameter": 13.44, "cs_angle": "90 deg", "depth": 10});
        run(&mut s, "solid.hole", hole);
        let r = run(&mut s, "parts.fastener", json!({"family": "countersunk_socket_screw", "size": "M6", "length": 20, "at": [23.3, 15, 6.4]}));
        assert!(r["joint"].as_u64().is_some(), "{r}");
        // The plate's face is z = 10: the head's top is there, and the 20 mm length hangs from it.
        let (lo, hi) = bbox(&s, "CSK M6x20");
        assert!((hi.z - 10.0).abs() < 0.02 && (lo.z + 10.0).abs() < 0.02, "{lo:?} {hi:?}");
        assert!((hi.x - lo.x - 13.44).abs() < 1e-3, "{lo:?} {hi:?}");
    }

    /// #13361: in a tapped countersink the bore is a tap drill, narrower than the screw's shank, so
    /// the cone sits higher on the rim than in a clearance hole, and the head is still level with
    /// the face (it was 0.6 mm off for an M8 when the difference of the radii was cut off at 0).
    #[test]
    fn a_countersunk_screw_seats_flush_in_a_tapped_countersink() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
        let hole =
            json!({"position": [20, 15, 10], "type": "countersink", "thread": "M8x1.25", "cs_diameter": 17.92, "cs_angle": "90 deg", "depth": 10});
        run(&mut s, "solid.hole", hole);
        // The tap drill is 6.8, so the bore's wall is at r = 3.4 and meets the countersink at z = 4.44.
        let r = run(&mut s, "parts.fastener", json!({"family": "countersunk_socket_screw", "size": "M8", "length": 20, "at": [23.4, 15, 4.3]}));
        assert!(r["joint"].as_u64().is_some(), "{r}");
        let (lo, hi) = bbox(&s, "CSK M8x20");
        assert!((hi.z - 10.0).abs() < 0.02 && (lo.z + 10.0).abs() < 0.02, "{lo:?} {hi:?}");
        assert!((hi.x - lo.x - 17.92).abs() < 1e-3, "{lo:?} {hi:?}");
    }

    /// #35494: a countersunk screw resized to another size sits as one inserted at that size does,
    /// its seat moved for the new head and shank. In the clearance countersink of an M6, an M5
    /// resized to M6 sits flush (it kept the M5's seat, 1.12 mm lower), and resized back it sits as
    /// an M5 inserted there does. In a tapped countersink, whose bore is narrower than the shank, an
    /// M6 resized to M8 sits flush too. A change of length alone keeps the seat.
    #[test]
    fn a_countersunk_screw_resized_sits_as_one_inserted_at_its_new_size() {
        let clearance =
            json!({"position": [20, 15, 10], "type": "countersink", "diameter": 6.6, "cs_diameter": 13.44, "cs_angle": "90 deg", "depth": 10});
        let tapped =
            json!({"position": [20, 15, 10], "type": "countersink", "thread": "M8x1.25", "cs_diameter": 17.92, "cs_angle": "90 deg", "depth": 10});
        // A plate with `hole`, a `size` screw 20 long seated at `at` on its rim, and that screw's component.
        let seated = |hole: &Value, size: &str, at: [f64; 3]| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
            run(&mut s, "solid.hole", hole.clone());
            let r = run(&mut s, "parts.fastener", json!({"family": "countersunk_socket_screw", "size": size, "length": 20, "at": at}));
            assert!(r["joint"].as_u64().is_some(), "{r}");
            (s, r["component"].clone())
        };
        let z = |s: &Session| {
            let (lo, hi) = bbox(s, "CSK");
            [lo.z, hi.z]
        };
        let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6;

        let rim = [23.3, 15.0, 6.4];
        let (m6, _) = seated(&clearance, "M6", rim);
        let (m5, _) = seated(&clearance, "M5", rim);
        let (want6, want5) = (z(&m6), z(&m5));
        assert!((want6[1] - 10.0).abs() < 0.02 && (want5[1] - 8.88).abs() < 0.02, "{want6:?} {want5:?}");
        let (mut s, screw) = seated(&clearance, "M5", rim);
        run(&mut s, "parts.resize", json!({"component": screw, "size": "M6", "length": 20}));
        assert!(near(z(&s), want6), "{:?} {want6:?}", z(&s));
        run(&mut s, "parts.resize", json!({"component": screw, "size": "M5", "length": 20}));
        assert!(near(z(&s), want5), "{:?} {want5:?}", z(&s));
        run(&mut s, "parts.resize", json!({"component": screw, "length": 25}));
        assert!(near(z(&s), [want5[1] - 25.0, want5[1]]), "{:?} {want5:?}", z(&s));

        // The tap drill is 6.8, so the bore's wall is at r = 3.4 and meets the countersink at z = 4.44.
        let rim = [23.4, 15.0, 4.3];
        let (m8, _) = seated(&tapped, "M8", rim);
        let want8 = z(&m8);
        assert!((want8[1] - 10.0).abs() < 0.02, "{want8:?}");
        let (mut s, screw) = seated(&tapped, "M6", rim);
        run(&mut s, "parts.resize", json!({"component": screw, "size": "M8", "length": 20}));
        assert!(near(z(&s), want8), "{:?} {want8:?}", z(&s));

        // A DIN 7997 wood screw has a rim above its cone and is seated the same way: in a 90°
        // countersink Ø9 over a Ø4.5 bore, a 4 resized to 3.5 sits as a 3.5 inserted there, its
        // head top at 9.18, not at the 4's 9.70.
        let wood = json!({"position": [20, 15, 10], "type": "countersink", "diameter": 4.5, "cs_diameter": 9, "cs_angle": "90 deg", "depth": 10});
        let screwed = |size: &str| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Board"}));
            run(&mut s, "solid.hole", wood.clone());
            let r = run(&mut s, "parts.fastener", json!({"family": "wood_screw", "size": size, "length": 30, "at": [23.5, 15, 9]}));
            assert!(r["joint"].as_u64().is_some(), "{r}");
            (s, r["component"].clone())
        };
        let wood_z = |s: &Session| {
            let (lo, hi) = bbox(s, "Wood Screw");
            [lo.z, hi.z]
        };
        let (want4, want35) = (wood_z(&screwed("4").0), wood_z(&screwed("3.5").0));
        assert!((want4[1] - 9.70).abs() < 0.02 && (want35[1] - 9.18).abs() < 0.02, "{want4:?} {want35:?}");
        let (mut s, screw) = screwed("4");
        run(&mut s, "parts.resize", json!({"component": screw, "size": "3.5", "length": 30}));
        assert!(near(wood_z(&s), want35), "{:?} {want35:?}", wood_z(&s));
        run(&mut s, "parts.resize", json!({"component": screw, "size": "4", "length": 30}));
        assert!(near(wood_z(&s), want4), "{:?} {want4:?}", wood_z(&s));

        // A bore widened since by a later hole is not the one the screw was seated in (its joint no
        // longer finds the face): its seat stays at the point it had, though the resize rebuilds the
        // screw in the timeline before that hole, where the bore is still the old one.
        let (mut s, screw) = seated(&clearance, "M5", [23.3, 15.0, 6.4]);
        run(&mut s, "solid.hole", json!({"position": [20, 15, 10], "type": "simple", "diameter": 6.8, "depth": 10}));
        let seat = |s: &Session| match &s.doc.assembly.joints[0].b.snap {
            solidcraft_doc::joints::Snap::Point { point, .. } => point.z,
            other => panic!("{other:?}"),
        };
        let was = seat(&s);
        run(&mut s, "parts.resize", json!({"component": screw, "size": "M6", "length": 20}));
        assert_eq!(seat(&s), was);
    }

    /// #2091: the second and larger ISO sizes, M2, M2.5, M14, M24 and M30, are in the screw, bolt,
    /// nut and washer tables (they stopped at M3 and M20).
    #[test]
    fn small_and_large_iso_sizes_insert() {
        for family in ["socket_head_cap_screw", "hex_bolt", "hex_nut", "washer"] {
            let l = run(&mut Session::default(), "parts.library", json!({"family": family}));
            let sizes: Vec<&str> = l["sizes"].as_array().unwrap().iter().filter_map(|x| x["size"].as_str()).collect();
            for size in ["M2", "M2.5", "M14", "M24", "M30"] {
                assert!(sizes.contains(&size), "{family} has {size}: {sizes:?}");
            }
        }
        // An M2.5 x 8 cap screw: head Ø4.5 x 2.5, shank 8 long.
        let mut s = Session::default();
        run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M2.5", "length": 8}));
        let (lo, hi) = bbox(&s, "SHCS M2.5x8");
        assert!((hi.x - lo.x - 4.5).abs() < 1e-6 && (lo.z + 8.0).abs() < 1e-6 && (hi.z - 2.5).abs() < 1e-6, "{lo:?} {hi:?}");
        // An M24 nut: 36 across flats, 21.5 high.
        let mut n = Session::default();
        run(&mut n, "parts.insert", json!({"family": "hex_nut", "size": "M24"}));
        let (lo, hi) = bbox(&n, "Hex Nut M24");
        let (w, h) = ((hi.x - lo.x).max(hi.y - lo.y), hi.z - lo.z);
        assert!((w - 36.0 / (std::f64::consts::PI / 6.0).det_cos()).abs() < 1e-6 && (h - 21.5).abs() < 1e-6, "{w} {h}");
        // An M30 washer: Ø56 x 4.
        let mut w = Session::default();
        run(&mut w, "parts.insert", json!({"family": "washer", "size": "M30"}));
        let (lo, hi) = bbox(&w, "Washer M30");
        assert!((hi.x - lo.x - 56.0).abs() < 1e-6 && (hi.z - lo.z - 4.0).abs() < 1e-6, "{lo:?} {hi:?}");
    }

    #[test]
    fn a_screw_seats_in_a_hole_and_resizes() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [20, 15, 10], "diameter": 6.4}));
        // Pick the hole's rim at the top face.
        let r = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "at": [23.2, 15, 10]}));
        assert!(r["joint"].is_number(), "{r}");
        let (lo, hi) = bbox(&s, "SHCS M6x20");
        // The head sits flush on the top face, the shank down the hole's axis.
        assert!((hi.z - 16.0).abs() < 1e-6 && (lo.z + 10.0).abs() < 1e-6, "{lo:?} {hi:?}");
        assert!(((lo.x + hi.x) / 2.0 - 20.0).abs() < 1e-6 && ((lo.y + hi.y) / 2.0 - 15.0).abs() < 1e-6);
        // M8 x 25: rebuilt in place, still seated.
        let comp = r["component"].as_u64().unwrap_or(0);
        run(&mut s, "parts.resize", json!({"component": comp, "size": "M8", "length": 25}));
        let (lo, hi) = bbox(&s, "SHCS M8x25");
        assert!((hi.z - 18.0).abs() < 1e-6 && (lo.z + 15.0).abs() < 1e-6, "{lo:?} {hi:?}");
        assert!(s.model.state().threads.iter().any(|t| t.designation == "M8" && (t.pitch - 1.25).abs() < 1e-9));
    }

    /// The size a hole was made for, out of a family's own sizes (#24972, #27506): the screw it is
    /// tapped for, else the largest size that goes through it as a clearance hole. The tap drill is
    /// the thread service's, from the standards' tables (ISO 2306 drills M8 at 6.8, where `d -
    /// pitch` reads 6.75), and a modelled thread's bore is its minor diameter (M8 at 6.647). A
    /// family with no thread goes into its hole instead, and one with no diameter has no answer.
    #[test]
    fn a_hole_sizes_the_part_it_was_drilled_for() {
        let sized = |family: &str, hole: f64| super::size_in_hole(family, hole, None);
        // A drilled hole: ISO 2306's drill (M8 at 6.8), or the bare bore a modelled thread is cut
        // at (M8 at 6.647).
        for (hole, size) in [(2.5, "M3"), (6.8, "M8"), (10.2, "M12"), (6.6468, "M8")] {
            assert_eq!(sized("socket_head_cap_screw", hole).as_deref(), Some(size), "a tapped hole of {hole} mm");
        }
        for (hole, size) in [(1.6, "M2"), (3.2, "M3"), (3.4, "M3"), (4.5, "M4"), (5.3, "M5"), (6.4, "M6")] {
            assert_eq!(sized("socket_head_cap_screw", hole).as_deref(), Some(size), "a clearance hole of {hole} mm");
        }
        // ISO 273's 8.4 mm hole for M8 is 0.02 mm off M10's bare bore, 8.376: it clears M8.
        assert_eq!(sized("socket_head_cap_screw", 8.4).as_deref(), Some("M8"));
        assert_eq!(sized("socket_head_cap_screw", 0.5), None, "no size is that small");
        // A dowel goes into its own hole, not one size under: Ø4 takes the Ø4 pin.
        for (hole, pin) in [(4.0, "4"), (4.1, "4"), (3.0, "3")] {
            assert_eq!(sized("dowel_pin", hole).as_deref(), Some(pin), "{hole}");
        }
        // A washer or a bearing has no diameter to go in a hole with.
        assert_eq!(sized("washer", 3.2), None);
        assert_eq!(sized("bearing", 8.0), None);
        // A tee nut goes into the hole of its barrel (DIN 1624), not of its thread: M4's 5.6 mm
        // barrel hole is not an M5 clearance hole, and a tapped M6 hole takes no tee nut.
        for (hole, size) in [(5.6, "M4"), (6.5, "M5"), (7.7, "M6"), (8.0, "M6"), (10.0, "M8"), (12.0, "M10")] {
            assert_eq!(sized("tee_nut", hole).as_deref(), Some(size), "a barrel hole of {hole} mm");
        }
        assert_eq!(sized("tee_nut", 5.0), None, "M6's tap drill is no barrel hole");
        // A wood screw has no machine thread: it goes into its hole, as a dowel does.
        for (hole, size) in [(3.0, "3"), (4.0, "4"), (4.2, "4"), (6.5, "6")] {
            assert_eq!(sized("wood_screw", hole).as_deref(), Some(size), "a hole of {hole} mm");
        }
        assert_eq!(sized("wood_screw", 2.5), None, "no wood screw is that thin");
    }

    /// A part dropped in a hole the app itself drilled takes the size that hole was made for
    /// (#27506), given no `size`: the thread its own feature names, cosmetic or modelled, and what
    /// a plain hole clears. `parts.hole_size` answers the dialog's own question the same way.
    #[test]
    fn a_hole_from_solid_hole_sizes_the_insert() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 80, "width": 40, "height": 12, "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [12, 20, 12], "thread": "M8"}));
        run(&mut s, "solid.hole", json!({"position": [32, 20, 12], "thread": "M8", "modeled": true}));
        run(&mut s, "solid.hole", json!({"position": [52, 20, 12], "thread": "M12"}));
        run(&mut s, "solid.hole", json!({"position": [70, 20, 12], "diameter": 3.4}));
        // A point on the bore wall of the hole whose axis is at `x`: its narrowest cylinder, a
        // modelled thread's wall being its bare bore inside the thread's own grooves.
        let wall = |s: &Session, x: f64| -> Value {
            let st = s.model.state();
            let b = &st.body("Plate").expect("the plate").body;
            let radius = (0..b.face_count())
                .filter_map(|face| match solidcraft_kernel::face_surface(b, face) {
                    Some(solidcraft_kernel::FaceSurface::Cylinder { origin, radius, .. })
                        if (origin.x - x).abs() < 1e-6 && (origin.y - 20.0).abs() < 1e-6 =>
                    {
                        Some(radius)
                    }
                    _ => None,
                })
                .fold(f64::INFINITY, f64::min);
            assert!(radius.is_finite(), "the bore at {x} mm");
            json!([x + radius, 20.0, 6.0])
        };
        for (x, size) in [(12.0, "M8"), (32.0, "M8"), (52.0, "M12"), (70.0, "M3")] {
            let at = wall(&s, x);
            let r = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "at": at}));
            assert_eq!(r["size"], size, "the bore at {x} mm: {r}");
        }
        // A hole tapped off the standard drill (6.9 mm, inside M8's 6H limits) is M8 all the same:
        // the thread the hole's own feature names settles it, where the drill alone reads M6.
        run(&mut s, "solid.hole", json!({"position": [30, 32, 12], "thread": "M8", "diameter": 6.9, "thread_class": "6H"}));
        let face = {
            let st = s.model.state();
            let b = &st.body("Plate").expect("the plate").body;
            (0..b.face_count())
                .find(|&face| {
                    matches!(solidcraft_kernel::cylinder_between_rims(b, face),
                        Some(c) if c.internal && (c.radius - 3.45).abs() < 1e-6 && (c.axis_point.x - 30.0).abs() < 1e-6)
                })
                .expect("the tapped bore")
        };
        let pick = json!({"type": "face", "body": "Plate", "index": face, "point": [33.45, 32.0, 6.0]});
        let answer = run(&mut s, "parts.hole_size", json!({"family": "socket_head_cap_screw", "picks": [pick.clone()]}));
        assert_eq!((answer["size"].as_str(), answer["thread"].as_str()), (Some("M8"), Some("M8")), "{answer}");
        assert!((answer["diameter"].as_f64().unwrap_or(0.0) - 6.9).abs() < 1e-6, "{answer}");
        let r = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "picks": [pick]}));
        assert_eq!(r["size"], "M8", "{r}");
    }

    /// #36051: a clearance hole widened by a print allowance takes the screw it was made for, the
    /// bolt its own feature names: ISO 273's normal M6 hole (6.6 mm) plus 0.2 mm is 6.8 mm, ISO
    /// 2306's tap drill for M8, yet it is an M6 hole, picked on its wall (`picks`, `parts.hole_size`
    /// as the dialog asks it) or at a point (`at`). Its bolt given as a text parameter is the size
    /// that comes to; the answer names no thread, the hole being tapped for none.
    #[test]
    fn a_clearance_hole_with_an_allowance_takes_its_own_bolt() {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "screw", "expression": "M6", "unit": "text"}));
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 12, "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [15, 20, 12], "clearance": "M6", "allowance": "0.2 mm"}));
        run(&mut s, "solid.hole", json!({"position": [40, 20, 12], "clearance": "screw", "allowance": "0.2 mm"}));
        // The wall of the hole at `x`: its face and a point on it, 3.4 mm out from the axis.
        let wall = |s: &Session, x: f64| -> (usize, [f64; 3]) {
            let st = s.model.state();
            let b = &st.body("Plate").expect("the plate").body;
            let face = (0..b.face_count())
                .find(|&face| {
                    matches!(solidcraft_kernel::cylinder_between_rims(b, face),
                        Some(c) if c.internal && (c.radius - 3.4).abs() < 1e-6 && (c.axis_point.x - x).abs() < 1e-6)
                })
                .unwrap_or_else(|| panic!("a 6.8 mm bore at {x} mm"));
            (face, [x + 3.4, 20.0, 6.0])
        };
        for x in [15.0, 40.0] {
            let (face, point) = wall(&s, x);
            let pick = json!({"type": "face", "body": "Plate", "index": face, "point": point});
            let answer = run(&mut s, "parts.hole_size", json!({"family": "socket_head_cap_screw", "picks": [pick.clone()]}));
            assert_eq!(answer["size"], "M6", "{x}: {answer}");
            assert!(answer.get("thread").is_none_or(Value::is_null), "{x}: {answer}");
            assert!((answer["diameter"].as_f64().unwrap_or(0.0) - 6.8).abs() < 1e-6, "{x}: {answer}");
            let picked = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "picks": [pick]}));
            assert_eq!(picked["size"], "M6", "{x}: {picked}");
            run(&mut s, "edit.undo", json!({}));
            let at = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "at": point}));
            assert_eq!(at["size"], "M6", "{x}: {at}");
            run(&mut s, "edit.undo", json!({}));
        }
    }

    /// #36051: a clearance hole drilled at a diameter of its own is sized by that diameter, as a
    /// plain hole is, not by the bolt its record names: an M3 record at 10.5 mm, and an M6 hole
    /// given 4 mm afterwards, take the screw a plain 10.5 or 4 mm hole takes.
    #[test]
    fn a_clearance_hole_at_its_own_diameter_takes_the_screw_its_diameter_fits() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 100, "width": 40, "height": 12, "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [15, 20, 12], "clearance": "M3", "diameter": "10.5 mm"}));
        run(&mut s, "solid.hole", json!({"position": [35, 20, 12], "diameter": "10.5 mm"}));
        run(&mut s, "solid.hole", json!({"position": [60, 20, 12], "clearance": "M6", "name": "Narrowed"}));
        run(&mut s, "timeline.edit", json!({"feature": "Narrowed", "set": {"diameter": "4 mm"}}));
        run(&mut s, "solid.hole", json!({"position": [85, 20, 12], "diameter": "4 mm"}));
        let mut size_at = |x: f64, r: f64| {
            let r = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "at": [x + r, 20.0, 6.0]}));
            run(&mut s, "edit.undo", json!({}));
            r["size"].clone()
        };
        let (own, plain) = (size_at(15.0, 5.25), size_at(35.0, 5.25));
        assert!(own != "M3" && own == plain, "{own} beside {plain}");
        let (narrowed, plain) = (size_at(60.0, 2.0), size_at(85.0, 2.0));
        assert!(narrowed != "M6" && narrowed == plain, "{narrowed} beside {plain}");
    }

    /// A part with no thread of its own goes into the hole, whatever screw the hole's feature was
    /// made for: a wood screw in an M4 clearance hole (ISO 273 normal 4.5 mm) and a dowel pin in
    /// an M10 one (loose 12 mm) and in a hole tapped M8 (6.8 mm drill) take what a plain hole of
    /// that size takes, not 4, 10 or 8.
    #[test]
    fn a_part_without_a_thread_goes_into_the_hole_not_by_its_screw() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 140, "width": 40, "height": 12, "body_name": "Plate"}));
        let holes = [
            (10.0, json!({"clearance": "M4"}), 4.5),
            (30.0, json!({"clearance": "M10", "fit": "loose"}), 12.0),
            (50.0, json!({"thread": "M8"}), 6.8),
        ];
        for (x, mut hole, d) in holes {
            hole["position"] = json!([x, 20, 12]);
            run(&mut s, "solid.hole", hole);
            run(&mut s, "solid.hole", json!({"position": [x + 60.0, 20, 12], "diameter": format!("{d} mm")}));
        }
        let mut size_at = |family: &str, x: f64, r: f64| {
            let r = run(&mut s, "parts.insert", json!({"family": family, "at": [x + r, 20.0, 6.0]}));
            run(&mut s, "edit.undo", json!({}));
            r["size"].clone()
        };
        for (family, x, d, screw) in [("wood_screw", 10.0, 4.5, "4"), ("dowel_pin", 30.0, 12.0, "10"), ("dowel_pin", 50.0, 6.8, "8")] {
            let (made_for, plain) = (size_at(family, x, d / 2.0), size_at(family, x + 60.0, d / 2.0));
            assert!(made_for != screw && made_for == plain, "{family} at {x}: {made_for} beside {plain}");
        }
    }

    /// A picked hole's thread sizes the part, of any family, as before, and by `at` a part with a
    /// thread: a GOST screw and bolt at an M8 hole (6.8 mm drill, which M6 goes through) are M8, and
    /// so is a picked dowel pin; an inch screw
    /// at a 1/4-20 UNC hole, which no inch size goes through, is 1/4-20 UNC, and at a 1/4-28 UNF
    /// one 1/4-28 UNF, the size of the thread's pitch too, not the first of its diameter.
    #[test]
    fn a_picked_holes_thread_sizes_the_part() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 90, "width": 40, "height": 12, "body_name": "Plate"}));
        for (x, thread) in [(15.0, "M8"), (45.0, "1/4-20 UNC"), (75.0, "1/4-28 UNF")] {
            run(&mut s, "solid.hole", json!({"position": [x, 20, 12], "thread": thread}));
        }
        let holes = run(&mut s, "inspect.holes", json!({}))["holes"].clone();
        let pick = |s: &Session, x: f64| {
            let of = |h: &&Value| (h["center"][0].as_f64().unwrap() - x).abs() < 1e-6;
            let r = holes.as_array().unwrap().iter().find(of).unwrap()["diameter"].as_f64().unwrap() / 2.0;
            let st = s.model.state();
            let b = &st.body("Plate").expect("the plate").body;
            let face = (0..b.face_count())
                .find(|&face| {
                    matches!(solidcraft_kernel::cylinder_between_rims(b, face),
                        Some(c) if c.internal && (c.radius - r).abs() < 1e-6 && (c.axis_point.x - x).abs() < 1e-6)
                })
                .expect("the tapped bore");
            json!({"type": "face", "body": "Plate", "index": face, "point": [x + r, 20.0, 6.0]})
        };
        for (family, x, size) in [
            ("socket_head_cap_screw_gost", 15.0, "M8"),
            ("hex_bolt_gost", 15.0, "M8"),
            ("dowel_pin", 15.0, "8"),
            ("hex_cap_screw_inch", 45.0, "1/4-20 UNC"),
            ("hex_cap_screw_inch", 75.0, "1/4-28 UNF"),
        ] {
            let picked = pick(&s, x);
            let at = picked["point"].clone();
            let r = run(&mut s, "parts.insert", json!({"family": family, "picks": [picked]}));
            assert_eq!(r["size"], size, "{family}: {r}");
            run(&mut s, "edit.undo", json!({}));
            if family != "dowel_pin" {
                let r = run(&mut s, "parts.insert", json!({"family": family, "at": at}));
                assert_eq!(r["size"], size, "{family} by `at`: {r}");
                run(&mut s, "edit.undo", json!({}));
            }
        }
    }

    /// #36051: by `at`, the bolt counts of the hole wall the point resolved to. Two bodies in the
    /// same place, each with its own hole on one axis: A's blind M6 clearance hole with 0.2 mm
    /// allowance (6.6 + 0.2 = 6.8 mm) and B's plain 6.8 mm through hole. A point on the wall low
    /// in A's hole resolves to B's open wall, not A's blind one, so the screw is the one a plain
    /// 6.8 mm hole takes (M8's drill), not A's M6.
    #[test]
    fn a_screw_at_a_point_takes_the_bolt_of_the_wall_it_resolved() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 12, "body_name": "A"}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 12, "body_name": "B", "operation": "new_body"}));
        run(&mut s, "solid.hole", json!({"position": [20, 20, 12], "clearance": "M6", "allowance": "0.2 mm", "depth": 8, "targets": ["A"]}));
        run(&mut s, "solid.hole", json!({"position": [20, 20, 12], "diameter": "6.8 mm", "targets": ["B"]}));
        let r = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "at": [23.4, 20.0, 5.0]}));
        assert_eq!(r["size"], "M8", "{r}");
    }

    /// #36051: a hole resized after it was drilled is sized by its wall, as a plain hole of that
    /// size is (and as before), not by the bolt or thread its feature was made for: scaled by 2, an
    /// M6 clearance hole (13.2 mm) takes M12, a tapped M6 one (10 mm) M8, by `at` and by `picks`.
    #[test]
    fn a_scaled_hole_takes_the_screw_its_wall_fits() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 10, "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [10, 10, 10], "clearance": "M6"}));
        run(&mut s, "solid.hole", json!({"position": [30, 10, 10], "thread": "M6"}));
        run(&mut s, "solid.scale", json!({"bodies": ["Plate"], "factor": 2, "origin": [0, 0, 0]}));
        for (x, r, size) in [(20.0, 6.6, "M12"), (60.0, 5.0, "M8")] {
            let at = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "at": [x + r, 20.0, 10.0]}));
            run(&mut s, "edit.undo", json!({}));
            let face = {
                let st = s.model.state();
                let b = &st.body("Plate").expect("the plate").body;
                (0..b.face_count())
                    .find(|&face| {
                        matches!(solidcraft_kernel::cylinder_between_rims(b, face),
                            Some(c) if c.internal && (c.radius - r).abs() < 1e-6 && (c.axis_point.x - x).abs() < 1e-6)
                    })
                    .expect("the scaled bore")
            };
            let pick = json!({"type": "face", "body": "Plate", "index": face, "point": [x + r, 20.0, 10.0]});
            let picked = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "picks": [pick]}));
            run(&mut s, "edit.undo", json!({}));
            assert_eq!((at["size"].as_str(), picked["size"].as_str()), (Some(size), Some(size)), "{at} {picked}");
        }
    }

    /// A point on the wall `radius` around the vertical axis at (`x`, `y`) of `Plate` that a modelled
    /// thread's groove leaves standing, at mid height of a 12 mm plate.
    fn on_thread_wall(s: &Session, x: f64, y: f64, radius: f64) -> Value {
        let st = s.model.state();
        let b = &st.body("Plate").expect("the plate").body;
        let on =
            (0..360).map(|deg| f64::from(deg).to_radians()).map(|t| Vec3::new(x + radius * t.det_cos(), y + radius * t.det_sin(), 6.0)).find(|on| {
                b.faces_within(*on, 1e-4).unwrap().into_iter().any(|(face, _)| {
                    matches!(solidcraft_kernel::face_surface(b, face),
                    Some(solidcraft_kernel::FaceSurface::Cylinder { radius: r, .. }) if (r - radius).abs() < 1e-3)
                })
            });
        let on = on.expect("a point on the thread's wall");
        json!([on.x, on.y, on.z])
    }

    /// #36051: a pick on any wall the hole's feature cut finds its screw: by `at` a modelled M6 thread
    /// with class 6H, whose wall is its crest (5.035 mm), not its drill; the counterbore of an M6
    /// clearance hole for ISO 4762 with 0.2 mm allowance (11.2 mm), by `at`; a tapped M6 hole's
    /// 11 mm counterbore, by `picks`. Scaled by 2, the counterbores are no longer its walls.
    #[test]
    fn a_pick_on_any_wall_the_hole_cut_finds_its_screw() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 20, "height": 12, "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [10, 10, 12], "thread": "M6", "modeled": true, "thread_class": "6H"}));
        run(&mut s, "solid.hole", json!({"position": [30, 10, 12], "clearance": "M6", "head": "ISO 4762", "allowance": "0.2 mm"}));
        run(&mut s, "solid.hole", json!({"position": [50, 10, 12], "thread": "M6", "diameter": "5 mm", "clearance": "M6", "head": "ISO 4762"}));
        let face_of = |s: &Session, x: f64, r: f64| {
            let st = s.model.state();
            let b = &st.body("Plate").expect("the plate").body;
            (0..b.face_count()).find(|&face| {
                matches!(solidcraft_kernel::face_surface(b, face),
                    Some(solidcraft_kernel::FaceSurface::Cylinder { origin, radius, .. }) if (origin.x - x).abs() < 1e-6 && (radius - r).abs() < 1e-3)
            })
        };
        let insert = |s: &mut Session, by: Value| match s.execute("parts.insert", &by) {
            Ok(r) => {
                run(s, "edit.undo", json!({}));
                r["size"].as_str().unwrap_or_default().to_string()
            }
            Err(e) => format!("refused: {e}"),
        };
        let modelled = on_thread_wall(&s, 10.0, 10.0, 5.035 / 2.0);
        assert_eq!(insert(&mut s, json!({"family": "socket_head_cap_screw", "at": modelled})), "M6", "modelled, at");
        assert_eq!(insert(&mut s, json!({"family": "socket_head_cap_screw", "at": [35.6, 10.0, 10.0]})), "M6", "the counterbore's wall, at");
        let counterbore = face_of(&s, 50.0, 5.5).expect("the tapped hole's counterbore");
        let pick = json!({"type": "face", "body": "Plate", "index": counterbore, "point": [55.5, 10.0, 10.0]});
        assert_eq!(insert(&mut s, json!({"family": "socket_head_cap_screw", "picks": [pick]})), "M6", "the tapped hole's counterbore, picked");
        run(&mut s, "solid.scale", json!({"bodies": ["Plate"], "factor": 2, "origin": [0, 0, 0]}));
        let scaled = insert(&mut s, json!({"family": "socket_head_cap_screw", "at": [71.2, 20.0, 20.0]}));
        assert!(scaled != "M6", "a scaled counterbore is no wall of the feature: {scaled}");
        let counterbore = face_of(&s, 100.0, 11.0).expect("the scaled counterbore");
        let pick = json!({"type": "face", "body": "Plate", "index": counterbore, "point": [111.0, 20.0, 20.0]});
        let scaled = insert(&mut s, json!({"family": "socket_head_cap_screw", "picks": [pick]}));
        assert!(scaled != "M6", "a scaled tapped counterbore is no wall of the feature: {scaled}");
    }

    /// #36051: a scaled hole's bore as wide as its recess was is still no wall of the feature: an M2
    /// clearance hole for ISO 4762 (2.4 mm bore, 4.8 mm counterbore) scaled by 2 has a 4.8 mm bore,
    /// which takes M4, as a plain 4.8 mm hole does; a tapped M6 hole with a 10 mm counterbore scaled
    /// by 2 has a 10 mm bore, which takes M8. By `at` and by `picks`.
    #[test]
    fn a_scaled_bore_as_wide_as_the_recess_was_is_no_wall_of_the_feature() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 12, "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [10, 10, 12], "clearance": "M2", "head": "ISO 4762"}));
        run(
            &mut s,
            "solid.hole",
            json!({"position": [30, 10, 12], "thread": "M6", "type": "counterbore", "cb_diameter": "10 mm", "cb_depth": "4 mm"}),
        );
        run(&mut s, "solid.scale", json!({"bodies": ["Plate"], "factor": 2, "origin": [0, 0, 0]}));
        for (x, r, size) in [(20.0, 2.4, "M4"), (60.0, 5.0, "M8")] {
            let face = {
                let st = s.model.state();
                let b = &st.body("Plate").expect("the plate").body;
                (0..b.face_count())
                    .find(|&face| {
                        matches!(solidcraft_kernel::face_surface(b, face),
                            Some(solidcraft_kernel::FaceSurface::Cylinder { origin, radius, .. }) if (origin.x - x).abs() < 1e-6 && (radius - r).abs() < 1e-4)
                    })
                    .expect("the scaled bore")
            };
            let point = json!([x + r, 20.0, 4.0]);
            let at = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "at": point.clone()}));
            run(&mut s, "edit.undo", json!({}));
            let pick = json!({"type": "face", "body": "Plate", "index": face, "point": point});
            let picked = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "picks": [pick]}));
            run(&mut s, "edit.undo", json!({}));
            assert_eq!((at["size"].as_str(), picked["size"].as_str()), (Some(size), Some(size)), "{at} {picked}");
        }
    }

    /// #36051: the wall of a tapped M6 hole's 11 mm counterbore with a bridge layer finds its screw,
    /// also at the layer's arcs, which are part of the counterbore's face.
    #[test]
    fn a_pick_on_a_bridged_counterbore_finds_the_holes_screw() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 30, "width": 30, "height": 12, "body_name": "Plate"}));
        run(
            &mut s,
            "solid.hole",
            json!({"position": [15, 15, 12], "thread": "M6", "type": "counterbore", "cb_diameter": "11 mm", "cb_depth": "4 mm", "bridge": "0.2 mm"}),
        );
        // Points around the counterbore's wall (z 8 to 12) and at the heights of the two layers below
        // it, 0.2 mm each: one on each round face found there.
        let mut points = std::collections::BTreeMap::new();
        {
            let st = s.model.state();
            let b = &st.body("Plate").expect("the plate").body;
            for (step, z) in (0..72).flat_map(|step| [10.0, 7.9, 7.7].map(|z| (step, z))) {
                let turn = f64::from(step) * std::f64::consts::TAU / 72.0;
                let on = Vec3::new(15.0 + 5.5 * turn.det_cos(), 15.0 + 5.5 * turn.det_sin(), z);
                for (face, _) in b.faces_within(on, 1e-4).unwrap() {
                    if solidcraft_kernel::cylinder_between_rims(b, face).is_some_and(|c| c.internal && (c.radius - 5.5).abs() < 1e-6) {
                        points.entry(face).or_insert(on);
                    }
                }
            }
        }
        assert!(!points.is_empty());
        for (face, on) in points {
            let pick = json!({"type": "face", "body": "Plate", "index": face, "point": [on.x, on.y, on.z]});
            let r = run(&mut s, "parts.hole_size", json!({"family": "socket_head_cap_screw", "picks": [pick]}));
            assert_eq!(r["size"], "M6", "face {face} at {on:?}: {r}");
        }
    }

    /// #36051: an older design's modelled tapped hole (saved before its drill was set to the thread's
    /// size, `drilled_then_sized`) has the wall its thread moves it to all the same: by `at`, an M6 6H
    /// one takes M6, and an M8x1 one asks for a `size`.
    #[test]
    fn an_older_designs_modelled_thread_wall_finds_its_screw() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 20, "height": 12, "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [10, 10, 12], "thread": "M6", "modeled": true, "thread_class": "6H"}));
        run(&mut s, "solid.hole", json!({"position": [30, 10, 12], "thread": "M8x1", "modeled": true}));
        let mut saved: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        crate::format_test_util::saved_without(&mut saved, "hole-tapped-drilled-at-size");
        let mut old = Session::new(solidcraft_doc::Document::from_json(&saved.to_string()).unwrap());
        assert!(old.doc.features.iter().any(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Hole { drilled_then_sized: true, .. })));
        let crest =
            |thread: &str, class: Option<&str>| solidcraft_doc::read_thread(thread).unwrap().modelled_crest_diameter(true, class).unwrap() / 2.0;
        let at = on_thread_wall(&old, 10.0, 10.0, crest("M6", Some("6H")));
        let r = run(&mut old, "parts.insert", json!({"family": "socket_head_cap_screw", "at": at}));
        assert_eq!(r["size"], "M6", "{r}");
        run(&mut old, "edit.undo", json!({}));
        let at = on_thread_wall(&old, 30.0, 10.0, crest("M8x1", None));
        let e = old.execute("parts.insert", &json!({"family": "socket_head_cap_screw", "at": at})).expect_err("no M8x1 screw").to_string();
        assert!(e.contains("M8x1") && e.contains("`size`"), "{e}");
    }

    /// #36051: a hole tapped with a thread a threaded family lacks (a fine M8x1) gets none of its
    /// screws or nuts, by `picks` or `at`, but a request for a `size`; a 1/2-20 UNF hole gets a
    /// 1/2-20 UNF screw or none, never 1/2-13 UNC. A part without a thread takes the size of the
    /// thread's diameter, as before.
    #[test]
    fn a_hole_tapped_with_a_thread_the_family_lacks_asks_for_a_size() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 60, "width": 40, "height": 12, "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [15, 20, 12], "thread": "M8x1"}));
        run(&mut s, "solid.hole", json!({"position": [45, 20, 12], "thread": "1/2-20 UNF"}));
        let holes = run(&mut s, "inspect.holes", json!({}))["holes"].clone();
        let pick = |s: &Session, x: f64| {
            let of = |h: &&Value| (h["center"][0].as_f64().unwrap() - x).abs() < 1e-6;
            let r = holes.as_array().unwrap().iter().find(of).unwrap()["diameter"].as_f64().unwrap() / 2.0;
            let st = s.model.state();
            let b = &st.body("Plate").expect("the plate").body;
            let face = (0..b.face_count())
                .find(|&face| {
                    matches!(solidcraft_kernel::cylinder_between_rims(b, face),
                        Some(c) if c.internal && (c.radius - r).abs() < 1e-6 && (c.axis_point.x - x).abs() < 1e-6)
                })
                .expect("the tapped bore");
            (json!({"type": "face", "body": "Plate", "index": face, "point": [x + r, 20.0, 6.0]}), json!([x + r, 20.0, 6.0]))
        };
        let (picked, at) = pick(&s, 15.0);
        for family in ["socket_head_cap_screw", "hex_nut", "socket_head_cap_screw_gost"] {
            for by in [json!({"family": family, "picks": [picked.clone()]}), json!({"family": family, "at": at.clone()})] {
                let e = s.execute("parts.insert", &by).expect_err(family).to_string();
                assert!(e.contains("M8x1") && e.contains("`size`"), "{family}: {e}");
            }
        }
        let dowel = run(&mut s, "parts.insert", json!({"family": "dowel_pin", "picks": [picked]}));
        assert_eq!(dowel["size"], "8", "{dowel}");
        run(&mut s, "edit.undo", json!({}));
        let (picked, at) = pick(&s, 45.0);
        for family in ["hex_cap_screw_inch", "hex_nut_inch"] {
            for by in [json!({"family": family, "picks": [picked.clone()]}), json!({"family": family, "at": at.clone()})] {
                match s.execute("parts.insert", &by) {
                    Ok(r) => {
                        assert_eq!(r["size"], "1/2-20 UNF", "{family}: {r}");
                        run(&mut s, "edit.undo", json!({}));
                    }
                    Err(e) => assert!(e.to_string().contains("`size`"), "{family}: {e}"),
                }
            }
        }
    }

    /// A part with no `size` and no hole to take one from is refused, and says what to give.
    #[test]
    fn an_insert_without_a_size_needs_a_hole() {
        let mut s = Session::default();
        let err = s.execute("parts.insert", &json!({"family": "socket_head_cap_screw"})).unwrap_err().to_string();
        assert!(err.contains("`size` is required"), "{err}");
    }

    /// #12393: a command that runs other commands is one undo step, and a failed one leaves the
    /// undo and redo lists as they were.
    #[test]
    fn a_command_built_from_commands_is_one_undo_step() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":40,"width":40,"height":10,"body_name":"Plate"}));
        let (undo, before) = (s.undo.len(), s.doc.clone());
        run(&mut s, "parts.insert", json!({"family":"socket_head_cap_screw","size":"M6","length":20}));
        assert_eq!(s.undo.len(), undo + 1, "parts.insert");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc, before, "one undo removes the whole screw");
        // A combine into a new component is "Combine" alone.
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10,"corner":[50,0,0],"operation":"new","body_name":"Block"}));
        let undo = s.undo.len();
        run(&mut s, "solid.combine", json!({"target":"Plate","tools":["Block"],"operation":"join","new_component":true}));
        assert_eq!(s.undo.len(), undo + 1, "solid.combine new_component");
        // A failed command (a pick off every body): no inner step stays, and redo is kept.
        run(&mut s, "edit.undo", json!({}));
        let (undo, redo, doc) = (s.undo.len(), s.redo.len(), s.doc.clone());
        assert!(redo > 0);
        let failed = s.execute("parts.insert", &json!({"family":"socket_head_cap_screw","size":"M6","length":20,"at":[200,200,200]}));
        assert!(failed.is_err());
        assert_eq!((s.undo.len(), s.redo.len()), (undo, redo), "a failed insert leaves the history alone");
        assert_eq!(s.doc, doc);
    }

    #[test]
    fn a_screw_seats_on_a_translated_washer() {
        for z in [11.6, 11.2] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length":60,"width":60,"height":10,"body_name":"Plate"}));
            run(&mut s, "solid.hole", json!({"position":[19.6,33.948,10],"diameter":8.4}));
            let washer = run(&mut s, "parts.insert", json!({"family":"washer","size":"M8","at":[23.8,33.948,10]}));
            let before = s.doc.clone();
            let undo = s.undo.len();
            // Both the top bore rim and the wall are world picks on the seated washer (#9648).
            let screw = run(&mut s, "parts.fastener", json!({"family":"socket_head_cap_screw","size":"M8","length":20,"at":[23.8,33.948,z]}));
            let joint = s.doc.assembly.joints.iter().find(|j| Some(j.id) == screw["joint"].as_u64()).unwrap();
            assert_eq!(Some(joint.a.occurrence), washer["occurrence"].as_u64());
            let (lo, hi) = bbox(&s, "SHCS M8x20");
            assert!((lo.z + 8.4).abs() < 1e-6 && (hi.z - 19.6).abs() < 1e-6, "{lo:?} {hi:?}");
            assert!(((lo.x + hi.x) / 2.0 - 19.6).abs() < 1e-6 && ((lo.y + hi.y) / 2.0 - 33.948).abs() < 1e-6, "{lo:?} {hi:?}");
            assert_eq!(s.undo.len(), undo + 1);
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(s.doc, before);
        }
    }

    #[test]
    fn a_screw_seats_on_a_rotated_washer() {
        let mut s = Session::default();
        let washer = run(&mut s, "parts.insert", json!({"family":"washer","size":"M8","point":[40,50,60],"direction":[1,0,0]}));
        run(&mut s, "occurrence.ground", json!({"occurrence":washer["occurrence"],"grounded":true}));
        let screw = run(&mut s, "parts.insert", json!({"family":"socket_head_cap_screw","size":"M8","length":20,"at":[41.6,54.2,60]}));
        let joint = s.doc.assembly.joints.iter().find(|j| Some(j.id) == screw["joint"].as_u64()).unwrap();
        assert_eq!(Some(joint.a.occurrence), washer["occurrence"].as_u64());
        // The seating face is X = 41.6: the 20 mm shank runs along -X and the 8 mm head along +X.
        let (lo, hi) = bbox(&s, "SHCS M8x20");
        assert!(lo.dist(cad_values::Vec3::new(21.6, 43.5, 53.5)) < 1e-6, "{lo:?}");
        assert!(hi.dist(cad_values::Vec3::new(49.6, 56.5, 66.5)) < 1e-6, "{hi:?}");
    }

    /// The reply names the component the insert made, as the design holds it: a name is trimmed, and a
    /// blank one is numbered like any new component.
    #[test]
    fn the_reply_names_the_component_as_the_design_holds_it() {
        let mut s = Session::default();
        let padded = run(&mut s, "parts.insert", json!({"family": "washer", "size": "M6", "name": "  Pin A  "}));
        assert_eq!(padded["name"], json!("Pin A"), "{padded}");
        let blank = run(&mut s, "parts.insert", json!({"family": "washer", "size": "M6", "name": "   "}));
        let held = s.doc.components.iter().find(|c| Some(c.id) == blank["component"].as_u64()).map(|c| c.name.clone());
        assert_eq!(blank["name"].as_str(), held.as_deref(), "{blank}");
        assert_ne!(blank["name"], json!("   "), "{blank}");
        // The name the reply gives finds the part again.
        let resized = run(&mut s, "parts.resize", json!({"component": blank["name"], "size": "M8"}));
        assert_eq!(resized["component"], blank["component"], "{resized}");
    }

    /// #11729: placed at a point, the part's seating plane is at `point` and `direction` points
    /// from the shank's tip toward the head, as the help now says: `[0, 0, 1]` puts a screw head
    /// up with its shank down into a plate's top face, `[0, 0, -1]` upside down.
    #[test]
    fn a_part_placed_at_a_point_points_its_head_along_direction() {
        let help = super::COMMANDS.iter().find(|c| c.id == "parts.insert").map(|c| c.params).unwrap_or_default();
        assert!(help.contains("seating plane") && help.contains("from the shank's tip toward the head"), "{help}");
        // A direction a hair off -Z builds too: its frame is orthonormal to rounding, not
        // refused as a non-rigid pose.
        for (direction, head_up) in [([0.0_f64, 0.0, 1.0], true), ([0.0, 0.0, -1.0], false), ([2e-6, 0.0, -1.0], false)] {
            let mut s = Session::default();
            run(
                &mut s,
                "parts.insert",
                json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "point": [5, 5, 10], "direction": direction}),
            );
            let (lo, hi) = bbox(&s, "SHCS M6x20");
            // The 6 mm head on one side of z = 10, the 20 mm shank on the other. Tilted by t rad, a
            // round end of radius r (the head's is 5 mm, the widest) reaches r * t further along z.
            let (head, shank) = if head_up { (hi.z - 10.0, 10.0 - lo.z) } else { (10.0 - lo.z, hi.z - 10.0) };
            let tilt = (direction[0] * direction[0] + direction[1] * direction[1]).sqrt() / direction[2].abs();
            let tol = 1e-6 + 5.0 * tilt;
            assert!((head - 6.0).abs() < tol && (shank - 20.0).abs() < tol, "{direction:?}: {lo:?} {hi:?}");
        }
    }

    /// `placements`: one component placed at many free poses in one call (a point and direction,
    /// a turn about it from `x_axis`, or a matrix), each in the frame of the `parent` it goes
    /// inside, with no joints, as one undo step, and counted once per pose in the parts list.
    #[test]
    fn placements_put_one_part_at_each_pose_inside_the_parent() {
        let mut s = Session::default();
        let frame = run(&mut s, "component.create", json!({"name": "Frame", "parent": "root", "activate": false, "grounded": false}));
        let frame_id = frame["component"].as_u64().unwrap();
        run(&mut s, "occurrence.move", json!({"occurrence": frame["occurrence"], "translate": [100, 0, 0]}));
        let (undo, before, joints) = (s.undo.len(), s.doc.clone(), s.doc.assembly.joints.len());
        let out = run(
            &mut s,
            "parts.insert",
            json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "parent": "Frame", "placements": [
                {"point": [0, 0, 10]},
                {"point": [10, 0, 0], "direction": [2, 0, 0], "x_axis": [0.3, 1, 0]},
                {"matrix": [[0, -1, 0, 5], [1, 0, 0, 6], [0, 0, 1, 7]]},
            ]}),
        );
        let occurrences: Vec<u64> = out["occurrences"].as_array().unwrap().iter().map(|o| o.as_u64().unwrap()).collect();
        assert_eq!(occurrences.len(), 3, "{out}");
        assert_eq!(occurrences[0], out["occurrence"].as_u64().unwrap());
        assert_eq!(s.doc.components.iter().filter(|c| c.name.starts_with("SHCS")).count(), 1, "one component");
        let comp = out["component"].as_u64().unwrap();
        assert_eq!(s.doc.components.iter().find(|c| c.id == comp).map(|c| c.parent), Some(frame_id));
        assert_eq!((s.active_component, s.doc.assembly.joints.len(), out.get("joints")), (0, joints, None), "{out}");
        // World poses: (x, y, z columns, origin), the frame's 100 mm move included.
        let expected = [
            ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [100.0, 0.0, 10.0]),
            ([0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [110.0, 0.0, 0.0]),
            ([0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [105.0, 6.0, 7.0]),
        ];
        for (o, (x, y, z, at)) in occurrences.iter().zip(expected) {
            let placement = s.doc.occurrences.iter().find(|p| p.id == *o).unwrap();
            assert_eq!((placement.component, placement.parent), (comp, frame_id));
            let m = solidcraft_doc::joints::occurrence_world(&s.doc, *o);
            for (column, want) in m.iter().zip([x, y, z, at]) {
                assert!(column[..3].iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9), "{o}: {m:?}");
            }
        }
        assert_eq!(out["directions"], json!([[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]));
        let bom = run(&mut s, "assembly.bom", json!({}));
        assert!(bom["rows"].as_array().unwrap().iter().any(|r| r["count"] == 3 && r.to_string().contains("M6")), "{bom}");
        // A single part at a point goes inside the parent too.
        let washer = run(&mut s, "parts.insert", json!({"family": "washer", "size": "M6", "parent": frame_id, "point": [0, 0, 0]}));
        let washer_occ = s.doc.occurrences.iter().find(|o| Some(o.id) == washer["occurrence"].as_u64()).unwrap();
        assert_eq!(washer_occ.parent, frame_id);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.undo.len(), undo + 1, "the placements are one undo step");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc, before);
    }

    /// `flip` turns each placement over about its own x axis, however the pose is given: the +x
    /// it has unflipped stays, and +y and +z turn the other way.
    #[test]
    fn flipped_placements_keep_their_x_axis() {
        let poses = json!([
            {"point": [0, 0, 0], "direction": [1, 0, 0]},
            {"point": [0, 0, 0], "direction": [0, 1, 0], "x_axis": [1, 0, 1]},
            {"matrix": [[0, -1, 0, 0], [1, 0, 0, 0], [0, 0, 1, 0]]},
        ]);
        let place = |flip: bool| {
            let mut s = Session::default();
            let p = json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "flip": flip, "placements": poses});
            let out = run(&mut s, "parts.insert", p);
            out["occurrences"]
                .as_array()
                .unwrap()
                .iter()
                .map(|o| solidcraft_doc::joints::occurrence_world(&s.doc, o.as_u64().unwrap()))
                .collect::<Vec<_>>()
        };
        for (plain, flipped) in place(false).iter().zip(place(true)) {
            for (column, sign) in [(0, 1.0), (1, -1.0), (2, -1.0), (3, 1.0)] {
                assert!((0..3).all(|i| (flipped[column][i] - sign * plain[column][i]).abs() < 1e-12), "{plain:?} {flipped:?}");
            }
        }
    }

    /// `placements` refuses, before anything is made, a call that mixes it with another way of
    /// placing the part and any pose it cannot place, naming the pose.
    #[test]
    fn placements_refuse_mixed_or_bad_poses() {
        let screw = |extra: Value| {
            let mut p = json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20});
            p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            p
        };
        let many: Vec<Value> = (0..1001).map(|i| json!({"point": [i, 0, 0]})).collect();
        let cases = [
            (json!({"placements": [{"point": [0, 0, 0]}], "at": [0, 0, 0]}), "not both"),
            (json!({"placements": [{"point": [0, 0, 0]}], "point": [0, 0, 0]}), "not both"),
            (json!({"placements": [{"point": [0, 0, 0]}], "direction": [1, 0, 0]}), "its own direction"),
            (json!({"placements": []}), "placements"),
            (json!({"placements": many}), "1000"),
            (json!({"placements": [{"point": [0, 0, 0]}, {"direction": [0, 0, 1]}]}), "placements[1]"),
            (json!({"placements": [{"point": [0, 0, 0], "roll": 1}]}), "roll"),
            (json!({"placements": [{"point": [0, 0, 0], "matrix": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0]}]}), "matrix"),
            (json!({"placements": [{"point": [0, 0, 0], "direction": [0, 0, 0]}]}), "direction"),
            (json!({"placements": [{"point": [0, 0, 0], "direction": [0, 0, 1], "x_axis": [0, 0, -3]}]}), "x_axis"),
            (json!({"placements": [{"matrix": [2, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0]}]}), "placements[0]"),
            (json!({"placements": [{"point": [0, 0, 0]}], "parent": "Nowhere"}), "Nowhere"),
        ];
        for (extra, says) in cases {
            let mut s = Session::default();
            let before = s.doc.clone();
            let p = screw(extra);
            let err = s.execute("parts.insert", &p).unwrap_err().to_string();
            assert!(err.contains(says), "{p}: {err}");
            assert_eq!(s.doc, before, "{p}");
        }
    }

    /// #12150: a fastener picked on a flat face, off any hole, seats there with its head out of
    /// the face, whichever way the face points, also on a component that is turned over; the
    /// reply says which way each head points.
    #[test]
    fn a_fastener_picked_on_a_flat_face_seats_head_out_of_it() {
        let screw = |at: Value| json!({"family": "socket_head_cap_screw", "size": "M3", "length": 8, "at": at});
        // (pick, the face normal's axis, the part's extent on it: the 3 mm head outside the face,
        // the 8 mm shank inside, the head's direction)
        let cases: [(Value, usize, (f64, f64), [f64; 3]); 3] = [
            (json!([10, 10, 10]), 2, (2.0, 13.0), [0.0, 0.0, 1.0]),
            (json!([10, 10, 0]), 2, (-3.0, 8.0), [0.0, 0.0, -1.0]),
            (json!([40, 10, 5]), 0, (32.0, 43.0), [1.0, 0.0, 0.0]),
        ];
        for (at, axis, span, direction) in cases {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
            let r = run(&mut s, "parts.insert", screw(at.clone()));
            assert!(r["joint"].is_number(), "{at}: {r}");
            assert_eq!(r["directions"], json!([direction]), "{at}: {r}");
            let (lo, hi) = bbox(&s, "SHCS M3x8");
            let (lo, hi) = ([lo.x, lo.y, lo.z][axis], [hi.x, hi.y, hi.z][axis]);
            assert!((lo - span.0).abs() < 1e-6 && (hi - span.1).abs() < 1e-6, "{at}: {lo} {hi}");
        }
        // A plate component turned over: its top face now faces down, and the head goes below it.
        let mut s = Session::default();
        let plate = run(&mut s, "component.create", json!({"name": "P"}))["occurrence"].clone();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(
            &mut s,
            "occurrence.move",
            json!({"occurrence": plate, "axis": [1, 0, 0], "angle": "180 deg", "origin": [0, 0, 0], "move_grounded": true}),
        );
        let r = run(&mut s, "parts.insert", screw(json!([10, -10, -10])));
        assert_eq!(r["directions"], json!([[0.0, 0.0, -1.0]]), "{r}");
        let (lo, hi) = bbox(&s, "SHCS M3x8");
        assert!((lo.z + 13.0).abs() < 1e-6 && (hi.z + 2.0).abs() < 1e-6, "{lo:?} {hi:?}");
    }

    /// #16688: a pick on the outer edge of a counterbore's floor seats the screw at the floor end
    /// of the counterbore's wall, head down into the plate. `flip` turns it the right way up: the
    /// head in the counterbore, the shank down the bore.
    #[test]
    fn flip_rights_a_screw_picked_at_a_counterbore_floor() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [20, 15, 10], "type": "counterbore", "diameter": 6.6, "cb_diameter": 11, "cb_depth": 6.4}));
        // The counterbore's floor is at z = 3.6; its outer edge is 5.5 mm from the axis.
        let seat = |flip: bool| json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "at": [25.5, 15, 3.6], "flip": flip});
        let r = run(&mut s, "parts.insert", seat(false));
        assert_eq!(r["directions"], json!([[0.0, 0.0, -1.0]]), "{r}");
        run(&mut s, "edit.undo", json!({}));
        let r = run(&mut s, "parts.insert", seat(true));
        assert_eq!(r["directions"], json!([[0.0, 0.0, 1.0]]), "{r}");
        // The 6 mm head on the floor, inside the counterbore; the 20 mm shank down through the bore.
        let (lo, hi) = bbox(&s, "SHCS M6x20");
        assert!((lo.z + 16.4).abs() < 1e-6 && (hi.z - 9.6).abs() < 1e-6, "{lo:?} {hi:?}");
    }

    fn volume(s: &mut Session) -> f64 {
        run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
    }

    /// A hex nut's faces are chamfered 12 % of their width across flats, 20 degrees down to the wall,
    /// and a bearing is the standard's envelope: both expected volumes are worked out from the
    /// standard's dimensions, not from this code.
    #[test]
    fn a_nut_has_chamfered_faces_and_a_bearing_its_envelope() {
        for (size, expected) in [("M6", 297.4140), ("M8", 640.4850), ("M20", 8215.6432)] {
            let mut s = Session::default();
            run(&mut s, "parts.insert", json!({"family": "hex_nut", "size": size}));
            let got = volume(&mut s);
            assert!((got - expected).abs() < 1e-2, "hex nut {size}: {got} against {expected}");
        }

        // The spring washer builds at its standard sizes. Its volume follows the drawing's major
        // dimensions; how much of its turn the ends leave open is a construction choice.
        {
            let (family, size, low, high) = ("spring_washer", "M6", 60.0, 200.0);
            let mut s = Session::default();
            run(&mut s, "parts.insert", json!({"family": family, "size": size}));
            let got = volume(&mut s);
            assert!(got > low && got < high, "{family} {size}: {got}");
        }

        // A shoulder screw, ISO 7379, at the two lengths the template was measured at.
        for (len, expected) in [(16.0, 959.266), (20.0, 1072.363)] {
            let mut s = Session::default();
            run(&mut s, "parts.insert", json!({"family": "shoulder_screw", "size": "6", "length": len}));
            let got = volume(&mut s);
            assert!((got - expected).abs() < 1e-2, "shoulder screw 6x{len}: {got} against {expected}");
        }

        // 608: 8 bore, 22 outside, 7 wide, a 0.3 chamfer on each face, a 1.4 land, a 0.2 recess.
        let mut s = Session::default();
        run(&mut s, "parts.insert", json!({"family": "bearing", "size": "608"}));
        let got = volume(&mut s);
        assert!((got - 2221.420).abs() < 1e-2, "bearing 608: {got} against 2221.420");
        // The envelope the standard tables, unchanged by the chamfers.
        let (lo, hi) = bbox(&s, "Bearing");
        assert!((hi.x - 11.0).abs() < 1e-6 && (lo.z).abs() < 1e-6 && (hi.z - 7.0).abs() < 1e-6, "{lo:?} {hi:?}");
        // The machine-building sizes, worked out the same way: 6010 is 50 x 80 x 16 with a 1 chamfer
        // and a 3.3 land, 6205 is 25 x 52 x 15 with 1 and 2.97, 6210 is 50 x 90 x 20 with 1.1 and 4.4.
        for (size, expected) in [("6010", 47914.3145), ("6205", 23884.9823), ("6210", 86447.2050)] {
            let mut s = Session::default();
            run(&mut s, "parts.insert", json!({"family": "bearing", "size": size}));
            let got = volume(&mut s);
            assert!((got - expected).abs() < 1e-2, "bearing {size}: {got} against {expected}");
        }
    }

    /// ISO 7045 pan head screws and the thin-section 68 series bearings. The volumes are
    /// worked out from the standards' dimensions, not from this code: a pan head is its shank with
    /// the tip chamfer, the flank up to where the crown of radius rf meets it and the crown's
    /// spherical cap up to k, less the plus-shaped recess (m across, arms m / 3 wide, the type H
    /// penetration deep) under the crown, integrated numerically; a bearing is its profile turned
    /// about the axis (Pappus), as the 608 above.
    #[test]
    fn pan_head_screws_and_thin_section_bearings_build_at_their_standard_sizes() {
        let part_number = |s: &Session, out: &Value| {
            let comp = out["component"].as_u64().unwrap_or(0);
            s.doc.components.iter().find(|c| c.id == comp).and_then(|c| c.metadata.text(solidcraft_doc::metadata::PART_NUMBER)).map(str::to_string)
        };
        // Every pan head builds, dk across and the length below the seating plane. The recess takes
        // the top of the crown off: the highest point left is on the crown at the recess's inner
        // corners, m / 6 out along both axes.
        for &(size, dk, k, rf, m, _) in super::PAN {
            let mut s = Session::default();
            let out = run(&mut s, "parts.insert", json!({"family": "pan_head_screw", "size": size}));
            let name = out["name"].as_str().unwrap_or_default().to_string();
            assert!(name.starts_with(&format!("Pan Head {size}x")), "{name}");
            let len: f64 = name.rsplit('x').next().and_then(|l| l.parse().ok()).unwrap_or(f64::NAN);
            let (lo, hi) = bbox(&s, &name);
            let top = k - rf + (rf * rf - 2.0 * (m / 6.0) * (m / 6.0)).sqrt();
            assert!((hi.x - lo.x - dk).abs() < 1e-6 && (lo.z + len).abs() < 1e-6 && (hi.z - top).abs() < 1e-6, "{size}: {lo:?} {hi:?}");
        }
        for (size, len, expected) in [("M2", 6.0, 32.8644), ("M3", 10.0, 112.6364)] {
            let mut s = Session::default();
            let out = run(&mut s, "parts.insert", json!({"family": "pan_head_screw", "size": size, "length": len}));
            assert_eq!(part_number(&s, &out).as_deref(), Some(format!("ISO 7045 {size}x{len}").as_str()));
            let got = volume(&mut s);
            assert!((got - expected).abs() < 1e-2, "pan head {size}x{len}: {got} against {expected}");
        }
        // A screw no longer than its tip chamfer (0.61 at M6) still builds: a head on a cone.
        let mut s = Session::default();
        let out = run(&mut s, "parts.insert", json!({"family": "pan_head_screw", "size": "M6", "length": 0.61}));
        let (lo, hi) = bbox(&s, out["name"].as_str().unwrap_or_default());
        assert!((lo.z + 0.61).abs() < 1e-6 && (hi.x - lo.x - 12.0).abs() < 1e-6, "{lo:?} {hi:?}");
        // Every bearing builds at its envelope: the outside diameter across, the width high.
        for &(size, _, outer, width, ..) in super::BEARINGS {
            let mut s = Session::default();
            run(&mut s, "parts.insert", json!({"family": "bearing", "size": size}));
            let (lo, hi) = bbox(&s, "Bearing");
            assert!((hi.x - lo.x - outer).abs() < 1e-6 && lo.z.abs() < 1e-6 && (hi.z - width).abs() < 1e-6, "{size}: {lo:?} {hi:?}");
        }
        // 683 is 3 x 7 x 2 open and 3 x 7 x 3 shielded, asked for in any case.
        for (size, name, width, expected) in [("683", "Bearing 683", 2.0, 55.4805), ("683zz", "Bearing 683ZZ", 3.0, 86.8965)] {
            let mut s = Session::default();
            let out = run(&mut s, "parts.insert", json!({"family": "bearing", "size": size}));
            assert_eq!(out["name"], name);
            assert_eq!(part_number(&s, &out).as_deref(), name.strip_prefix("Bearing "));
            let (lo, hi) = bbox(&s, name);
            assert!((hi.x - lo.x - 7.0).abs() < 1e-6 && (hi.z - lo.z - width).abs() < 1e-6, "{size}: {lo:?} {hi:?}");
            let got = volume(&mut s);
            assert!((got - expected).abs() < 1e-2, "bearing {size}: {got} against {expected}");
        }
    }

    /// The thin-section 69 series bearings, 691 to 6910, and the two shielded ones wider than the
    /// open bearing. The sizes are ISO 15's table for diameter series 9 (bore, outside diameter,
    /// width, smallest chamfer), and the volumes the profile turned about its axis (Pappus), as for
    /// the 68 series above.
    #[test]
    fn the_69_series_bearings_have_iso_15s_sizes() {
        for (size, bore, outer, width, chamfer) in [
            ("691", 1.0, 4.0, 1.6, 0.1),
            ("692", 2.0, 6.0, 2.3, 0.15),
            ("693", 3.0, 8.0, 3.0, 0.15),
            ("694", 4.0, 11.0, 4.0, 0.15),
            ("695", 5.0, 13.0, 4.0, 0.2),
            ("696", 6.0, 15.0, 5.0, 0.2),
            ("697", 7.0, 17.0, 5.0, 0.3),
            ("698", 8.0, 19.0, 6.0, 0.3),
            ("699", 9.0, 20.0, 6.0, 0.3),
            ("6900", 10.0, 22.0, 6.0, 0.3),
            ("6901", 12.0, 24.0, 6.0, 0.3),
            ("6902", 15.0, 28.0, 7.0, 0.3),
            ("6903", 17.0, 30.0, 7.0, 0.3),
            ("6904", 20.0, 37.0, 9.0, 0.3),
            ("6905", 25.0, 42.0, 9.0, 0.3),
            ("6906", 30.0, 47.0, 9.0, 0.3),
            ("6907", 35.0, 55.0, 10.0, 0.6),
            ("6908", 40.0, 62.0, 12.0, 0.6),
            ("6909", 45.0, 68.0, 12.0, 0.6),
            ("6910", 50.0, 72.0, 12.0, 0.6),
            ("692ZZ", 2.0, 6.0, 3.0, 0.15),
            ("693ZZ", 3.0, 8.0, 4.0, 0.15),
        ] {
            let row = super::BEARINGS.iter().find(|r| r.0 == size).copied();
            assert!(row.is_some_and(|r| (r.1, r.2, r.3, r.4, r.5) == (bore, outer, width, chamfer, chamfer)), "{size}: {row:?}");
        }
        for (size, name, across, width, expected) in [
            ("693", "Bearing 693", 8.0, 3.0, 119.1370),
            ("693zz", "Bearing 693ZZ", 8.0, 4.0, 162.3339),
            ("6905", "Bearing 6905", 42.0, 9.0, 7831.7894),
        ] {
            let mut s = Session::default();
            let out = run(&mut s, "parts.insert", json!({"family": "bearing", "size": size}));
            assert_eq!(out["name"], name);
            let (lo, hi) = bbox(&s, name);
            assert!((hi.x - lo.x - across).abs() < 1e-6 && (hi.z - lo.z - width).abs() < 1e-6, "{size}: {lo:?} {hi:?}");
            let got = volume(&mut s);
            assert!((got - expected).abs() < 1e-2, "bearing {size}: {got} against {expected}");
        }
    }

    /// The chamfers the standards draw: where a screw's thread dies out at the tip (0.6134 of the
    /// pitch), the round on a socket head cap screw's top edge (a tenth of d), and the cone and dog
    /// points of ISO 4027 and ISO 4028. The volumes are those of the library's templates for the
    /// same rows, measured independently of this code.
    #[test]
    fn a_screws_tip_and_head_carry_the_standards_chamfers() {
        for (family, size, len, expected) in [
            ("socket_head_cap_screw", "M6", 30.0, 1248.8857),
            ("button_head_cap_screw", "M6", 30.0, 1026.5437),
            ("countersunk_socket_screw", "M6", 30.0, 998.8090),
            ("hex_bolt", "M6", 30.0, 1191.3709),
            ("set_screw", "M6", 30.0, 826.1030),
            ("set_screw_cone", "M6", 30.0, 793.5876),
            ("set_screw_dog", "M6", 30.0, 795.8620),
        ] {
            let mut s = Session::default();
            run(&mut s, "parts.insert", json!({"family": family, "size": size, "length": len}));
            let got = volume(&mut s);
            assert!((got - expected).abs() < 1e-2, "{family}: {got} against {expected}");
        }
    }

    /// ISO 4026's flat point set screw comes in every size ISO 4027 and ISO 4028 do (M1.6 to M24),
    /// with the same socket at each: it stopped at M12, so an M16 to M24 flat point screw was refused
    /// beside cone and dog point ones.
    #[test]
    fn the_flat_point_set_screw_comes_in_every_size_its_siblings_do() {
        let rows = |family: &str| -> Vec<(String, f64, f64)> {
            super::family_sizes(family)
                .iter()
                .map(|r| {
                    (
                        r["size"].as_str().unwrap_or_default().to_string(),
                        r["socket"].as_f64().unwrap_or(0.0),
                        r["socket_depth"].as_f64().unwrap_or(0.0),
                    )
                })
                .collect()
        };
        assert_eq!(rows("set_screw"), rows("set_screw_cone"));
        assert_eq!(rows("set_screw"), rows("set_screw_dog"));
        // The ends of the range build at the thread's own diameter, standing on the seating plane.
        for (size, d) in [("M1.6", 1.6), ("M24", 24.0)] {
            let mut s = Session::default();
            run(&mut s, "parts.insert", json!({"family": "set_screw", "size": size}));
            let name = s.doc.components.last().map(|c| c.name.clone()).unwrap_or_default();
            let (lo, hi) = bbox(&s, &name);
            assert!((hi.x - d / 2.0).abs() < 1e-6 && hi.z.abs() < 1e-6 && lo.z < 0.0, "{size}: {lo:?} {hi:?}");
        }
    }

    /// A dowel pin's ends are rounded: ISO 8734's `max_round_length` (0.27 for size 2) is how far the
    /// rim of an end sits back from the tip, so an end is the piece of the sphere of radius
    /// `(r² + crown²) / 2 crown` that touches the end plane on the axis. For Ø2 × 8 that takes
    /// 0.413809 mm³ off each end of the 25.1327 mm³ cylinder: 24.3051, the volume the library's
    /// `dowel_pin` template gives for the same row.
    #[test]
    fn a_dowel_pins_ends_are_rounded() {
        let mut s = Session::default();
        run(&mut s, "parts.insert", json!({"family": "dowel_pin", "size": "2", "length": 8}));
        let (r, crown, len) = (1.0_f64, 0.27_f64, 8.0_f64);
        let radius = (r * r + crown * crown) / (2.0 * crown);
        let cap = 2.0 * std::f64::consts::PI * (radius * r * r / 2.0 - (radius.det_powi(3) - (radius - crown).det_powi(3)) / 3.0);
        let cylinder = std::f64::consts::PI * r * r * len;
        let got = volume(&mut s);
        assert!((got - (cylinder - 2.0 * cap)).abs() < 1e-3, "{got} against {cylinder} less two caps of {cap}");
        // Rounded ends stay inside the cylinder: the envelope is the size the standard tables.
        let (lo, hi) = bbox(&s, "Dowel Pin 2x8");
        assert!((lo.z + 8.0).abs() < 1e-6 && hi.z.abs() < 1e-6, "{lo:?} {hi:?}");
        assert!((hi.x - 1.0).abs() < 1e-6 && (lo.x + 1.0).abs() < 1e-6, "{lo:?} {hi:?}");
    }

    /// A part starts on its seating plane, z = 0, and stays on its own side of it. The point
    /// geometry, the rounded ends and the face chamfers are all cut to the part's length, so a
    /// length too short for the standard's own would still build, only blunter.
    #[test]
    fn a_short_part_keeps_to_its_seating_plane() {
        for (family, size, len) in [
            ("set_screw", "M6", 0.5),
            ("set_screw_cone", "M6", 1.0),
            ("set_screw_dog", "M6", 2.0),
            ("set_screw_dog", "M24", 3.0),
            ("dowel_pin", "16", 3.0),
        ] {
            let mut s = Session::default();
            run(&mut s, "parts.insert", json!({"family": family, "size": size, "length": len}));
            let name = s.doc.components.last().map(|c| c.name.clone()).unwrap_or_default();
            let (lo, hi) = bbox(&s, &name);
            assert!(hi.z <= 1e-6, "{family} {size} x {len} reaches above its seating plane: {hi:?}");
            assert!(lo.z >= -len - 1e-6, "{family} {size} x {len} runs past its length: {lo:?} {hi:?}");
            assert!(volume(&mut s).is_finite(), "{family} {size} x {len} does not measure");
        }
        // A spring washer stands on the plane and rises by its free height, not around it.
        let mut s = Session::default();
        run(&mut s, "parts.insert", json!({"family": "spring_washer", "size": "M6"}));
        let (lo, hi) = bbox(&s, "Spring Washer");
        assert!(lo.z.abs() < 1e-6 && (hi.z - 3.2).abs() < 1e-6, "{lo:?} {hi:?}");
    }

    /// The families whose thread is their own take `thread: modeled` too, so the dialog offers it
    /// and the turn limit applies. A shoulder screw records its thread on the tip, not the shoulder.
    #[test]
    fn the_new_families_take_a_modeled_thread() {
        for (family, size, len) in [("set_screw_cone", "M6", 16), ("set_screw_dog", "M6", 16), ("shoulder_screw", "6", 20)] {
            let mut plain = Session::default();
            run(&mut plain, "parts.insert", json!({"family": family, "size": size, "length": len}));
            let mut cut = Session::default();
            run(&mut cut, "parts.insert", json!({"family": family, "size": size, "length": len, "thread": "modeled"}));
            assert!(volume(&mut cut) < volume(&mut plain), "{family} takes no modeled thread");
        }
        // The cosmetic thread a shoulder screw is drawn with is recorded, as a screw's is.
        let mut s = Session::default();
        run(&mut s, "parts.insert", json!({"family": "shoulder_screw", "size": "6", "length": 20}));
        assert_eq!(s.model.state().threads.len(), 1, "the shoulder screw records its thread");
    }

    /// `thread: modeled` cuts the thread into the shank instead of recording it: the screw loses
    /// less than the whole ring between its major and minor diameters over its thread, and more
    /// than a third of it.
    #[test]
    fn a_modeled_thread_is_cut_into_the_shank() {
        let screw = |thread: &str| {
            let mut s = Session::default();
            let r = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "thread": thread}));
            (volume(&mut s), s.model.state().threads.len(), r)
        };
        let (plain, recorded, r) = screw("cosmetic");
        assert_eq!((recorded, r["thread"].as_str()), (1, Some("cosmetic")), "{r}");
        let (cut, modeled, r) = screw("modeled");
        assert_eq!((modeled, r["thread"].as_str()), (0, Some("modeled")), "{r}");
        // M6: the external minor diameter is d - 1.226869 P = 4.773.
        let ring = std::f64::consts::PI / 4.0 * (36.0 - 4.773 * 4.773) * 20.0;
        assert!(plain - cut > ring / 3.0 && plain - cut < ring, "{plain} - {cut} against a ring of {ring}");
        let m = run(&mut Session::default(), "parts.library", json!({"family": "socket_head_cap_screw"}));
        assert_eq!(m["threads"], json!(["cosmetic", "modeled"]), "{m}");
        let w = run(&mut Session::default(), "parts.library", json!({"family": "washer"}));
        assert!(w.get("threads").is_none_or(Value::is_null), "{w}");
    }

    /// A long screw is threaded over its standard's thread length only (ISO 4762: 2d + 12), so
    /// its plain shank keeps its full diameter and the cut stays short. Past 80 turns a
    /// modelled thread is refused, with the way out; a part with no metric thread refuses one.
    #[test]
    fn a_long_modeled_screw_keeps_a_plain_shank_under_its_head() {
        let mut s = Session::default();
        run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 60, "thread": "modeled"}));
        let plain = std::f64::consts::PI * 9.0 * 60.0 + std::f64::consts::PI * 25.0 * 6.0 - 3f64.sqrt() / 2.0 * 25.0 * 3.0;
        let ring = std::f64::consts::PI / 4.0 * (36.0 - 4.773 * 4.773);
        let lost = plain - volume(&mut s);
        // Thread over 24 mm of the 60: more than a third of that ring, and less than all of it.
        assert!(lost > ring * 24.0 / 3.0 && lost < ring * 24.0 * 1.05, "lost {lost}; a 24 mm ring is {}", ring * 24.0);
        let made = s.doc.components.len();
        let e = s.execute("parts.insert", &json!({"family": "set_screw", "size": "M3", "length": 60, "thread": "modeled"})).unwrap_err().to_string();
        assert!(e.contains("cosmetic") && e.contains("120 turns"), "{e}");
        for (family, size) in [("washer", "M6"), ("bearing", "608"), ("dowel_pin", "6"), ("hex_cap_screw_inch", "1/4-20 UNC")] {
            let e = s.execute("parts.insert", &json!({"family": family, "size": size, "thread": "modeled"})).unwrap_err().to_string();
            assert!(e.contains("metric thread"), "{family}: {e}");
        }
        let e = s.execute("parts.insert", &json!({"family": "hex_nut", "size": "M6", "thread": "cut"})).unwrap_err().to_string();
        assert!(e.contains("cosmetic or modeled"), "{e}");
        assert_eq!(s.doc.components.len(), made, "nothing is made for a refused call");
    }

    /// A hex bolt whose modelled thread leaves a plain shank is an ISO 4014 bolt, and its part
    /// number says so; threaded to the head, or with a cosmetic thread, it stays ISO 4017.
    #[test]
    fn a_modeled_hex_bolt_with_a_plain_shank_is_iso_4014() {
        let mut s = Session::default();
        let number = |s: &Session, comp: u64| {
            s.doc.components.iter().find(|c| c.id == comp).and_then(|c| c.metadata.text(solidcraft_doc::metadata::PART_NUMBER)).map(str::to_string)
        };
        let r = run(&mut s, "parts.insert", json!({"family": "hex_bolt", "size": "M6", "length": 60, "thread": "modeled"}));
        let comp = r["component"].as_u64().unwrap();
        assert_eq!(number(&s, comp).as_deref(), Some("ISO 4014 M6x60"));
        run(&mut s, "parts.resize", json!({"component": comp, "thread": "cosmetic"}));
        assert_eq!(number(&s, comp).as_deref(), Some("ISO 4017 M6x60"), "a cosmetic thread runs to the head");
        run(&mut s, "parts.resize", json!({"component": comp, "thread": "modeled"}));
        assert_eq!(number(&s, comp).as_deref(), Some("ISO 4014 M6x60"));
        run(&mut s, "parts.resize", json!({"component": comp, "length": 16}));
        assert_eq!(number(&s, comp).as_deref(), Some("ISO 4017 M6x16"), "a short modelled bolt is threaded to the head");
    }

    /// #42212: a hex bolt, nut or cap screw takes one of its size's fine pitches, in any spelling the thread
    /// service reads. The pitch is in its name, its part number (with the fine series' own standard) and its
    /// thread, and the head is the coarse size's. A pitch its standard lacks is refused.
    #[test]
    fn a_fine_pitch_is_in_the_name_the_part_number_and_the_thread() {
        for (family, size, name, number, thread) in [
            ("hex_bolt", "M10x1", "Hex Bolt M10x1x40", "ISO 8676 M10x1x40", "M10x1"),
            ("hex_bolt", " m10X1.25 ", "Hex Bolt M10x1.25x40", "ISO 8676 M10x1.25x40", "M10x1.25"),
            ("socket_head_cap_screw", "M12x1.5", "SHCS M12x1.5x40", "ISO 12474 M12x1.5x40", "M12x1.5"),
            ("hex_nut", "M20x2", "Hex Nut M20x2", "ISO 8673 M20x2", "M20x2"),
        ] {
            let mut p = json!({"family": family, "size": size});
            if family != "hex_nut" {
                p["length"] = json!(40);
            }
            let mut s = Session::default();
            let r = run(&mut s, "parts.insert", p.clone());
            assert_eq!((r["name"].as_str(), r["size"].as_str()), (Some(name), Some(thread)), "{r}");
            assert_eq!(part_number(&s, name).as_deref(), Some(number));
            let threads: Vec<String> = s.model.state().threads.iter().map(|t| t.designation.clone()).collect();
            assert!(matches!(threads.as_slice(), [t] if t.starts_with(thread)), "{family}: {threads:?}");
            let mut coarse = Session::default();
            p["size"] = json!(thread.split('x').next());
            let r = run(&mut coarse, "parts.insert", p);
            let ((lo, hi), (l, h)) = (bbox(&s, name), bbox(&coarse, r["name"].as_str().unwrap()));
            assert!((lo - l).length() < 1e-9 && (hi - h).length() < 1e-9, "{family} {size}: {lo:?} {hi:?}");
        }
        let mut s = Session::default();
        for (family, size) in [
            ("hex_bolt", "M10x0.75"),
            ("hex_bolt", "M6x0.75"),
            ("hex_bolt", "M10x1-6g"),
            ("hex_bolt", "M10x1-LH"),
            ("hex_bolt", "M16xPh3P1.5"),
            ("hex_nut", "M16xPh3P1.5"),
            ("socket_head_cap_screw", "M20x2"),
            ("washer", "M10x1"),
            ("hex_nut_thin", "M10x1"),
            ("hex_bolt_gost", "M10x1"),
        ] {
            let e = s.execute("parts.insert", &json!({"family": family, "size": size})).expect_err(size).to_string();
            assert!(e.contains(size), "{family} {size}: {e}");
        }
        assert!(s.doc.parts.is_empty());
    }

    /// #42212: the library lists the fine pitches beside the coarse sizes, every one makes a part, and the
    /// coarse sizes are what they were. Fine and coarse parts are separate rows of the parts list.
    #[test]
    fn the_library_lists_the_fine_pitches_and_the_bill_of_materials_keeps_them_apart() {
        let mut s = Session::default();
        let all = run(&mut s, "parts.library", json!({}));
        let mut made = 0;
        for f in all["families"].as_array().unwrap() {
            for row in f["sizes"].as_array().unwrap() {
                let (family, size) = (f["family"].as_str().unwrap(), row["size"].as_str().unwrap());
                let Some(fine) = row.get("fine_pitches") else { continue };
                for pitch in fine.as_array().unwrap().iter().filter_map(Value::as_f64) {
                    assert!(pitch < row["pitch"].as_f64().unwrap(), "{family} {size}x{pitch}");
                    let (now, was) = (super::shape(family, &format!("{size}x{pitch}"), None), super::shape(family, size, None));
                    let pitch_of = |sh: std::result::Result<super::Shape, String>| match sh {
                        Ok(super::Shape::Screw { pitch, .. } | super::Shape::Nut { pitch, .. }) => pitch,
                        other => panic!("{family} {size}x{pitch}: {other:?}"),
                    };
                    assert_eq!((pitch_of(now), pitch_of(was)), (Some(pitch), row["pitch"].as_f64()), "{family} {size}");
                    made += 1;
                }
            }
        }
        assert_eq!(made, 11 + 11 + 10, "the bolts, the nuts, and the cap screws without M20x2");
        for size in ["M10", "M10x1", "M10x1", "M10x1.25"] {
            run(&mut s, "parts.insert", json!({"family": "hex_nut", "size": size}));
        }
        let rows = run(&mut s, "assembly.bom", json!({}))["rows"].clone();
        let mut parts: Vec<_> = rows.as_array().unwrap().iter().map(|r| (r["part_number"].as_str().unwrap(), r["count"].as_u64().unwrap())).collect();
        parts.sort_unstable();
        assert_eq!(parts, [("ISO 4032 M10", 1), ("ISO 8673 M10x1", 2), ("ISO 8673 M10x1.25", 1)]);
    }

    /// #42212: Change Part Size takes a coarse part to a fine pitch and back, keeping its length and its
    /// modelled thread, and a modelled fine bolt with a plain shank is an ISO 8765 one.
    #[test]
    fn change_part_size_changes_the_pitch() {
        let mut s = Session::default();
        let r = run(&mut s, "parts.insert", json!({"family": "hex_bolt", "size": "M8", "length": 40, "thread": "modeled"}));
        let comp = r["component"].clone();
        assert_eq!(part_number(&s, "Hex Bolt").as_deref(), Some("ISO 4014 M8x40"));
        let r = run(&mut s, "parts.resize", json!({"component": comp, "size": "M8x1", "length": 40}));
        assert_eq!((r["name"].as_str(), r["thread"].as_str()), (Some("Hex Bolt M8x1x40"), Some("modeled")), "{r}");
        assert_eq!(part_number(&s, "Hex Bolt").as_deref(), Some("ISO 8765 M8x1x40"));
        let r = run(&mut s, "parts.resize", json!({"component": comp, "thread": "cosmetic"}));
        assert_eq!((r["size"].as_str(), r["length"].as_f64()), (Some("M8x1"), Some(40.0)), "{r}");
        assert_eq!(part_number(&s, "Hex Bolt").as_deref(), Some("ISO 8676 M8x1x40"));
        let r = run(&mut s, "parts.resize", json!({"component": comp, "size": "M8", "length": 40}));
        assert_eq!(r["name"], "Hex Bolt M8x40", "{r}");
        assert_eq!(part_number(&s, "Hex Bolt").as_deref(), Some("ISO 4017 M8x40"));
        // Left out, the length stays with the diameter, whatever the pitch; another diameter has its own.
        for (size, name) in [("M8x1", "Hex Bolt M8x1x40"), ("M8", "Hex Bolt M8x40"), ("M10x1", "Hex Bolt M10x1x25")] {
            let r = run(&mut s, "parts.resize", json!({"component": comp, "size": size}));
            assert_eq!(r["name"], name, "{r}");
        }
    }

    /// #42212: a hole tapped with a fine pitch still picks no size by itself; the refusal names the size to
    /// give, and with it the screw is seated in the hole.
    #[test]
    fn a_hole_with_a_fine_thread_takes_the_fine_size_it_is_given() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 40, "height": 12, "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [20, 20, 12], "thread": "M8x1"}));
        let r = run(&mut s, "inspect.holes", json!({}))["holes"][0]["diameter"].as_f64().unwrap() / 2.0;
        let at = json!([20.0 + r, 20.0, 12.0]);
        let e = s.execute("parts.insert", &json!({"family": "hex_bolt", "at": at})).expect_err("no size").to_string();
        assert!(e.contains("`size` \"M8x1\""), "{e}");
        let r = run(&mut s, "parts.insert", json!({"family": "hex_bolt", "size": "M8x1", "length": 16, "at": at}));
        assert!(r["joint"].as_u64().is_some() && r["size"] == "M8x1", "{r}");
    }

    /// The thread type is saved with the part: Change Part Size keeps it when it is left out,
    /// and changes it when it is given. A design saved before has none and keeps a cosmetic thread.
    #[test]
    fn change_part_size_keeps_or_changes_the_thread_type() {
        let mut s = Session::default();
        let r = run(&mut s, "parts.insert", json!({"family": "hex_nut", "size": "M6", "thread": "modeled"}));
        let comp = r["component"].as_u64().unwrap();
        assert_eq!(s.doc.parts.get(&comp).and_then(|p| p.thread.clone()).as_deref(), Some("modeled"));
        let r = run(&mut s, "parts.resize", json!({"component": comp, "size": "M8"}));
        assert_eq!(r["thread"], "modeled", "{r}");
        assert!(s.model.state().threads.is_empty(), "a modelled thread is cut, not recorded");
        let r = run(&mut s, "parts.resize", json!({"component": comp, "thread": "cosmetic"}));
        assert_eq!((r["thread"].as_str(), r["size"].as_str()), (Some("cosmetic"), Some("M8")), "{r}");
        assert_eq!(s.model.state().threads.len(), 1);
        assert_eq!(s.doc.parts.get(&comp).and_then(|p| p.thread.clone()), None, "a cosmetic thread is not saved");
        // A part saved before the thread type existed reads as cosmetic.
        let old: solidcraft_doc::StandardPart = serde_json::from_value(json!({"family": "hex_nut", "size": "M6"})).unwrap();
        assert_eq!(old.thread, None);
    }

    /// Insert Fastener's `offset` (#31199) moves the part along its hole, out of the face for a positive one and into it
    /// for a negative one: in both holes picked, turned over, and with a countersunk head. An expression stays in the
    /// joint, so a set screw follows the thickness it was written from. Without a hole there is nothing to move along.
    #[test]
    fn an_offset_moves_a_fastener_along_its_hole() {
        let plate = || {
            let mut s = Session::default();
            run(&mut s, "parameters.add", json!({"name": "gap", "expression": "4 mm"}));
            run(&mut s, "solid.box", json!({"length": 60, "width": 30, "height": 10, "body_name": "Plate"}));
            for x in [15, 45] {
                run(&mut s, "solid.hole", json!({"position": [x, 15, 10], "diameter": 6.4}));
            }
            s
        };
        let heights = |s: &Session, r: &Value| -> Vec<f64> {
            let ids = r["occurrences"].as_array().cloned().unwrap_or_default();
            ids.iter().filter_map(Value::as_u64).map(|id| s.occurrence_placement(&[id]).unwrap().world[3][2]).collect()
        };
        let near = |got: &[f64], want: &[f64]| got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6);
        let at = json!([[18.2, 15, 10], [48.2, 15, 10]]);
        for (offset, flip, want) in [(json!(0), false, 10.0), (json!(-3), false, 7.0), (json!("gap - 1 mm"), false, 13.0), (json!(2.5), true, 12.5)] {
            let mut s = plate();
            let r =
                run(&mut s, "parts.fastener", json!({"family": "set_screw", "size": "M6", "length": 8, "at": at, "offset": offset, "flip": flip}));
            assert!(near(&heights(&s, &r), &[want, want]), "{offset} {flip}: {:?} for {want}", heights(&s, &r));
        }

        // From the face down past the gap, less the screw's own length: its tip stays on what lies under the plate.
        let mut s = plate();
        let r = run(&mut s, "parts.fastener", json!({"family": "set_screw", "size": "M6", "length": 8, "at": at, "offset": "8 mm - (10 mm + gap)"}));
        assert!(near(&heights(&s, &r), &[4.0, 4.0]), "{:?}", heights(&s, &r));
        run(&mut s, "parameters.change", json!({"name": "gap", "expression": "1 mm"}));
        assert!(near(&heights(&s, &r), &[7.0, 7.0]), "both follow the parameter: {:?}", heights(&s, &r));

        // A countersunk head keeps its own seat, and the offset counts from there.
        let head = |offset: f64| {
            let mut s = plate();
            let screw = json!({"family": "countersunk_socket_screw", "size": "M6", "length": 20, "at": [18.2, 15, 10], "offset": offset});
            let r = run(&mut s, "parts.fastener", screw);
            heights(&s, &r)[0]
        };
        assert!((head(1.5) - head(0.0) - 1.5).abs() < 1e-6);

        let mut s = plate();
        for wrong in [
            json!({"offset": 2}),
            json!({"offset": 2, "point": [0, 0, 0]}),
            json!({"offset": 2, "at": []}),
            json!({"offset": 2, "picks": []}),
            json!({"offset": "nothing * 2", "at": at}),
            json!({"offset": true, "at": at}),
        ] {
            let mut p = json!({"family": "set_screw", "size": "M6", "length": 8});
            p.as_object_mut().unwrap().extend(wrong.as_object().unwrap().clone());
            assert!(s.execute("parts.fastener", &p).is_err(), "{p}");
        }
        assert!(s.doc.occurrences.is_empty(), "a refused call makes nothing");
    }

    /// #12150: `flip` turns a seated part over (head into the hole, shank out of the face) and a
    /// part placed at a point against `direction`; the reply reports the direction chosen.
    #[test]
    fn flip_turns_an_inserted_part_over() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [20, 15, 10], "diameter": 6.4}));
        let seat = |flip: bool| json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "at": [23.2, 15, 10], "flip": flip});
        let r = run(&mut s, "parts.insert", seat(false));
        assert_eq!(r["directions"], json!([[0.0, 0.0, 1.0]]), "{r}");
        run(&mut s, "edit.undo", json!({}));
        let r = run(&mut s, "parts.insert", seat(true));
        assert_eq!(r["directions"], json!([[0.0, 0.0, -1.0]]), "{r}");
        // The 6 mm head down in the hole under the top face, the 20 mm shank standing out of it.
        let (lo, hi) = bbox(&s, "SHCS M6x20");
        assert!((lo.z - 4.0).abs() < 1e-6 && (hi.z - 30.0).abs() < 1e-6, "{lo:?} {hi:?}");
        let mut s = Session::default();
        let r = run(
            &mut s,
            "parts.insert",
            json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "point": [5, 5, 10], "direction": [0, 0, 1], "flip": true}),
        );
        assert_eq!(r["directions"], json!([[0.0, 0.0, -1.0]]), "{r}");
        let (lo, hi) = bbox(&s, "SHCS M6x20");
        assert!((lo.z - 4.0).abs() < 1e-6 && (hi.z - 30.0).abs() < 1e-6, "{lo:?} {hi:?}");
    }

    /// Several holes in one insert: one component placed and seated once per hole, in one undo
    /// step (#9341); two picks of one rim are one hole; a pick off every body fails the whole
    /// insert.
    #[test]
    fn one_insert_seats_a_screw_in_each_hole() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
        let centres = [(8.0, 8.0), (32.0, 8.0), (32.0, 22.0), (8.0, 22.0)];
        for (x, y) in centres {
            run(&mut s, "solid.hole", json!({"position": [x, y, 10], "diameter": 3.4}));
        }
        let (comps, occs, undo) = (s.doc.components.len(), s.doc.occurrences.len(), s.undo.len());
        // A hole off the plate fails the insert, and nothing is made.
        let off = json!({"family": "socket_head_cap_screw", "size": "M3", "length": 8, "at": [[9.7, 8, 10], [100, 100, 100]]});
        assert!(s.execute("parts.insert", &off).is_err());
        assert_eq!((s.doc.components.len(), s.doc.occurrences.len()), (comps, occs));
        // Each rim picked at the top face.
        // The first hole is picked twice, on both halves of its rim, as one click on a rim picks
        // every edge of it: it still gets one screw.
        let mut at: Vec<_> = centres.iter().map(|(x, y)| json!([x + 1.7, y, 10])).collect();
        at.insert(1, json!([centres[0].0 - 1.7, centres[0].1, 10]));
        let r = run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M3", "length": 8, "at": at}));
        assert_eq!(s.doc.components.len(), comps + 1, "one part: {r}");
        let comp = r["component"].as_u64().unwrap_or(0);
        let placed: Vec<u64> = r["occurrences"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
        assert_eq!(placed.len(), 4, "{r}");
        assert!(placed.iter().all(|o| s.doc.occurrences.iter().any(|x| x.id == *o && x.component == comp)), "{r}");
        assert_eq!(r["joints"].as_array().map(|j| j.iter().filter(|j| j.is_number()).count()), Some(4), "{r}");
        assert_eq!(r["joint"], r["joints"][0]);
        // Each placement sits in its own hole: the head flush on the top face, the shank down
        // the hole's axis.
        let st = s.world_state().unwrap();
        let mut seated: Vec<(f64, f64)> = Vec::new();
        for b in st.bodies.iter().filter(|b| s.doc.model_body_component(b) == comp) {
            let (lo, hi) = (b.mesh().bounds().min, b.mesh().bounds().max);
            assert!((hi.z - 13.0).abs() < 1e-6 && (lo.z - 2.0).abs() < 1e-6, "{lo:?} {hi:?}");
            seated.push(((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0));
        }
        assert_eq!(seated.len(), 4, "{seated:?}");
        for (x, y) in centres {
            assert!(seated.iter().any(|c| (c.0 - x).abs() < 1e-6 && (c.1 - y).abs() < 1e-6), "no screw at ({x}, {y}): {seated:?}");
        }
        // One undo takes them all away.
        assert_eq!(s.undo.len(), undo + 1);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!((s.doc.components.len(), s.doc.occurrences.len()), (comps, occs));
    }

    /// #6552: finding the hole under a pick looks only at the bodies the pick can reach. Each
    /// probe meshed every body in the design, 24 probes per pick, so a fastener inserted beside
    /// a large imported part spent seconds meshing it again and again. A pick away from every
    /// body meshes none of them; a pick on a hole's rim still finds the hole.
    #[test]
    fn finding_a_hole_meshes_no_body_out_of_the_picks_reach() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [20, 15, 10], "diameter": 3.4}));
        run(&mut s, "solid.box", json!({"corner": [500, 0, 0], "length": 40, "width": 30, "height": 10, "body_name": "Far"}));
        run(&mut s, "solid.hole", json!({"position": [520, 15, 10], "diameter": 3.4}));
        let (wall, work) = solidcraft_kernel::profile::capture(|| super::hole_wall(&s, Vec3::new(250.0, 15.0, 5.0)).unwrap());
        assert!(wall.is_none());
        assert_eq!(work.tessellate_ms, 0.0, "a pick away from every body meshes none of them");
        let (wall, path) = super::hole_wall(&s, Vec3::new(21.7, 15.0, 10.0)).unwrap().unwrap_or_else(|| panic!("the rim pick finds the hole"));
        assert!(path.is_empty(), "{path:?}");
        assert!((wall.radius - 1.7).abs() < 1e-3 && (wall.seat - Vec3::new(20.0, 15.0, wall.seat.z)).len() < 1e-3, "{wall:?}");
        let r = run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M3", "length": 8, "at": [21.7, 15, 10]}));
        assert!(r["joint"].is_number(), "{r}");
    }

    /// #12191: a hole picked at both ends (a blind hole's rim and its floor edge, a through
    /// hole's top and bottom rims) gets one fastener, head at the open end, not a second one
    /// turned over.
    #[test]
    fn a_hole_picked_at_both_ends_gets_one_fastener_at_its_open_end() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
        let blind = [(8.0, 8.0), (32.0, 8.0), (32.0, 22.0)];
        for ((x, y), depth) in blind.into_iter().zip([19.9, 10.0, 10.0]) {
            run(&mut s, "solid.hole", json!({"position": [x, y, 20], "diameter": 3.4, "depth": depth}));
        }
        let through = (8.0, 22.0);
        run(&mut s, "solid.hole", json!({"position": [through.0, through.1, 20], "diameter": 3.4}));
        // The first blind hole is picked at its floor edge first, then at its rim; the second at
        // its rim, then its floor; the third at its rim only; the through hole at both rims.
        let rim = |(x, y): (f64, f64), z: f64| json!([x + 1.7, y, z]);
        let at = vec![
            rim(blind[0], 0.1),
            rim(blind[0], 20.0),
            rim(blind[1], 20.0),
            rim(blind[1], 10.0),
            rim(blind[2], 20.0),
            rim(through, 20.0),
            rim(through, 0.0),
        ];
        let r = run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M3", "length": 8, "at": at}));
        let comp = r["component"].as_u64().unwrap_or(0);
        assert_eq!(r["occurrences"].as_array().map(Vec::len), Some(4), "one screw per hole: {r}");
        let st = s.world_state().unwrap();
        let mut seated: Vec<(f64, f64)> = Vec::new();
        for b in st.bodies.iter().filter(|b| s.doc.model_body_component(b) == comp) {
            let (lo, hi) = (b.mesh().bounds().min, b.mesh().bounds().max);
            // Head on the top face (3 mm tall), shank 8 mm down the hole.
            assert!((hi.z - 23.0).abs() < 1e-6 && (lo.z - 12.0).abs() < 1e-6, "{lo:?} {hi:?}");
            seated.push(((lo.x + hi.x) / 2.0, (lo.y + hi.y) / 2.0));
        }
        assert_eq!(seated.len(), 4, "{seated:?}");
        for (x, y) in blind.into_iter().chain([through]) {
            assert!(seated.iter().any(|c| (c.0 - x).abs() < 1e-6 && (c.1 - y).abs() < 1e-6), "no screw at ({x}, {y}): {seated:?}");
        }
    }

    /// #12191: two blind holes drilled towards each other from opposite faces share an axis, but
    /// the material between them keeps them two holes: each rim picked gets its own fastener.
    #[test]
    fn coaxial_blind_holes_from_opposite_faces_get_a_fastener_each() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "body_name": "Block"}));
        run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 3.4, "depth": 6}));
        run(&mut s, "solid.hole", json!({"position": [20, 15, 0], "direction": [0, 0, 1], "diameter": 3.4, "depth": 6}));
        let at = json!([[21.7, 15, 20], [21.7, 15, 0]]);
        let r = run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M3", "length": 6, "at": at}));
        assert_eq!(r["occurrences"].as_array().map(Vec::len), Some(2), "one screw per hole: {r}");
    }

    /// #36082: a hole tapered right through a plate has no cylinder to seat on, and its rim is two
    /// arcs that one click picks together. They are one hole, seated on its centre.
    #[test]
    fn both_arcs_of_a_tapered_holes_rim_get_one_fastener_on_its_axis() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 2, "body_name": "Plate"}));
        // Two circles of radius 5 on the top face, each drawn as two half arcs, cut down with a
        // 45 degree taper: radius 3 on the bottom face.
        run(&mut s, "sketch.create", json!({"name": "S", "plane": {"origin": [0, 0, 2], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}}));
        for x in [10, 30] {
            for (from, through, to) in [(x + 5, 20, x - 5), (x - 5, 10, x + 5)] {
                run(&mut s, "sketch.arc.three_point", json!({"start": [from, 15], "through": [x, through], "end": [to, 15]}));
            }
        }
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": -2, "taper": "-45 deg", "operation": "cut"}));
        let edges = run(&mut s, "model.edges", json!({"body": "Plate"}));
        // The arc of a top rim whose middle is at (x, y, 2).
        let arc = |x: f64, y: f64| {
            let edge = edges["edges"].as_array().into_iter().flatten().find(|e| {
                e["mid"].as_array().is_some_and(|m| m.iter().zip([x, y, 2.0]).all(|(a, b)| a.as_f64().is_some_and(|a| (a - b).abs() < 1e-6)))
            });
            let index = edge.and_then(|e| e["index"].as_u64()).unwrap_or_else(|| panic!("no arc at ({x}, {y}): {edges}"));
            json!({"type": "edge", "body": "Plate", "index": index, "point": [x, y, 2]})
        };
        let picks = json!([arc(10.0, 20.0), arc(10.0, 10.0), arc(30.0, 20.0), arc(30.0, 10.0)]);
        let r = run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M3", "length": 8, "picks": picks}));
        let comp = r["component"].as_u64().unwrap_or(0);
        assert_eq!(r["occurrences"].as_array().map(Vec::len), Some(2), "one screw per hole: {r}");
        let st = s.world_state().unwrap();
        let mut seated: Vec<f64> = Vec::new();
        for b in st.bodies.iter().filter(|b| s.doc.model_body_component(b) == comp) {
            let (lo, hi) = (b.mesh().bounds().min, b.mesh().bounds().max);
            // The 3 mm head on the top face (z = 2), the 8 mm shank below it.
            assert!((hi.z - 5.0).abs() < 1e-6 && (lo.z + 6.0).abs() < 1e-6, "{lo:?} {hi:?}");
            assert!(((lo.y + hi.y) / 2.0 - 15.0).abs() < 1e-6, "{lo:?} {hi:?}");
            seated.push((lo.x + hi.x) / 2.0);
        }
        seated.sort_by(f64::total_cmp);
        assert!(seated.len() == 2 && seated.iter().zip([10.0, 30.0]).all(|(a, b)| (a - b).abs() < 1e-6), "{seated:?}");
    }

    /// A blind hole that starts inside a bore of nearly its own diameter has one round end, its floor.
    /// A screw picked on the floor's rim stands on it, on the centre and out of the hole: the wall's
    /// end there points into the block.
    #[test]
    fn a_screw_on_the_floor_of_a_hole_from_a_cross_bore_points_out_of_the_hole() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 30, "body_name": "Block"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [20, -1, 20], "axis": [0, 1, 0], "diameter": 6, "height": 32, "operation": "cut", "targets": ["Block"]}),
        );
        run(&mut s, "solid.cylinder", json!({"base": [20, 15, 8], "diameter": 5.9, "height": 12, "operation": "cut", "targets": ["Block"]}));
        let edges = run(&mut s, "model.edges", json!({"body": "Block"}));
        let on_floor = |e: &&Value| {
            let mid: Vec<f64> = e["mid"].as_array().into_iter().flatten().filter_map(Value::as_f64).collect();
            matches!(mid[..], [x, y, z] if (z - 8.0).abs() < 1e-6 && (Vec3::new(x - 20.0, y - 15.0, 0.0).len() - 2.95).abs() < 1e-6)
        };
        let rim = edges["edges"].as_array().into_iter().flatten().find(on_floor).unwrap_or_else(|| panic!("no rim on the floor: {edges}"));
        let pick = json!({"type": "edge", "body": "Block", "index": rim["index"], "point": rim["mid"]});
        let r = run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M3", "length": 8, "picks": [pick]}));
        let comp = r["component"].as_u64().unwrap_or(0);
        let st = s.world_state().unwrap();
        let screw = st.bodies.iter().find(|b| s.doc.model_body_component(b) == comp).unwrap();
        let (lo, hi) = (screw.mesh().bounds().min, screw.mesh().bounds().max);
        // The 3 mm head stands on the floor (z = 8), the 8 mm shank below it.
        assert!((hi.z - 11.0).abs() < 1e-6 && lo.z.abs() < 1e-6, "{lo:?} {hi:?}");
        assert!(((lo.x + hi.x) / 2.0 - 20.0).abs() < 1e-6 && ((lo.y + hi.y) / 2.0 - 15.0).abs() < 1e-6, "{lo:?} {hi:?}");
    }

    /// Every family's sketches are fully defined when the part is inserted and when it is resized.
    #[test]
    fn every_sketch_of_a_standard_part_is_fully_defined() {
        for (family, size, resized) in [
            ("socket_head_cap_screw", "M6", "M8"),
            ("button_head_cap_screw", "M6", "M8"),
            ("countersunk_socket_screw", "M6", "M8"),
            ("socket_head_cap_screw_hexalobular", "M6", "M8"),
            ("pan_head_screw_hexalobular", "M6", "M8"),
            ("countersunk_screw_hexalobular", "M6", "M8"),
            ("hex_bolt", "M6", "M8"),
            ("hex_nut", "M6", "M8"),
            ("washer", "M6", "M8"),
            ("set_screw", "M6", "M8"),
            ("dowel_pin", "6", "8"),
            ("bearing", "608", "6200"),
            ("hex_bolt_gost", "M6", "M8"),
            ("socket_head_cap_screw_gost", "M6", "M8"),
            ("set_screw_gost", "M6", "M8"),
            ("hex_nut_gost", "M6", "M8"),
            ("hex_nut_thin_gost", "M6", "M8"),
            ("washer_gost", "M6", "M8"),
            ("washer_large_gost", "M6", "M8"),
            ("dowel_pin_gost", "6", "8"),
            ("hex_cap_screw_inch", "1/2-13 UNC", "5/8-11 UNC"),
            ("socket_head_cap_screw_inch", "#10-32 UNF", "1/4-20 UNC"),
            ("button_head_cap_screw_inch", "#10-32 UNF", "1/4-20 UNC"),
            ("countersunk_socket_screw_inch", "#10-32 UNF", "1/4-20 UNC"),
            ("set_screw_cup_inch", "#10-32 UNF", "1/4-20 UNC"),
            ("hex_nut_inch", "1/2-13 UNC", "5/8-18 UNF"),
            ("machine_screw_nut_inch", "#8-32 UNC", "#10-32 UNF"),
            ("washer_sae", "1/2", "5/8"),
            ("washer_uss", "1/2", "5/8"),
            ("wood_screw", "4", "5"),
            ("tee_nut", "M6", "M8"),
            ("hex_nut_flange", "M6", "M20"),
        ] {
            let mut s = Session::default();
            let part = run(&mut s, "parts.insert", json!({"family": family, "size": size}));
            for step in ["inserted", "resized"] {
                let st = s.model.state();
                let free: Vec<_> =
                    st.sketches.iter().filter(|k| k.report.dof != 0 || !k.report.fully_constrained()).map(|k| (&k.name, k.report.dof)).collect();
                assert!(!st.sketches.is_empty() && free.is_empty(), "{family} {step}: {free:?}");
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{family} {step}");
                run(&mut s, "parts.resize", json!({"component": part["component"], "size": resized}));
            }
        }
    }

    /// A placed part is resized in its own frame and in millimetres, whatever the design's units.
    #[test]
    fn resizing_placed_parts_uses_local_geometry_and_millimetres_in_every_design_unit() {
        for (family, initial, resized, prefix) in [
            ("socket_head_cap_screw", "M6", "M8", "SHCS"),
            ("button_head_cap_screw", "M6", "M8", "BHCS"),
            ("countersunk_socket_screw", "M6", "M8", "CSK"),
            ("hex_bolt", "M6", "M8", "Hex Bolt"),
            ("hex_nut", "M6", "M8", "Hex Nut"),
            ("washer", "M6", "M8", "Washer"),
            ("set_screw", "M6", "M8", "Set Screw"),
            ("dowel_pin", "6", "8", "Dowel Pin"),
            ("bearing", "608", "6200", "Bearing"),
        ] {
            let mut bounds = Vec::new();
            for units in ["mm", "in"] {
                let mut s = Session::default();
                run(&mut s, "document.units", json!({"units":units}));
                let part = run(&mut s, "parts.insert", json!({"family":family,"size":initial,"length":20,"point":[40,50,60],"direction":[1,0,0]}));
                run(&mut s, "parts.resize", json!({"component":part["component"],"size":resized,"length":30}));
                assert!(s.model.results.iter().all(|r| r.error.is_none()), "{family} {units}");
                let b = bbox(&s, prefix);
                assert!(b.0.x < b.1.x && b.0.y < b.1.y && b.0.z < b.1.z, "{family} {units}: {b:?}");
                if matches!(
                    family,
                    "socket_head_cap_screw" | "button_head_cap_screw" | "countersunk_socket_screw" | "hex_bolt" | "hex_nut" | "set_screw"
                ) {
                    assert!(s.model.state().threads.iter().any(|t| t.designation == "M8" && (t.pitch - 1.25).abs() < 1e-9), "{family} {units}");
                }
                if family == "dowel_pin" {
                    assert!(b.0.dist(cad_values::Vec3::new(10., 46., 56.)) < 1e-6, "{b:?}");
                    assert!(b.1.dist(cad_values::Vec3::new(40., 54., 64.)) < 1e-6, "{b:?}");
                }
                bounds.push(b);
            }
            assert!(bounds[0].0.dist(bounds[1].0) < 1e-6 && bounds[0].1.dist(bounds[1].1) < 1e-6, "{family}: {bounds:?}");
        }
    }

    #[test]
    fn resizing_a_screw_keeps_its_body_and_timeline_position_for_combine() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":20,"width":20,"height":10,"corner":[-10,-10,0]}));
        let part = run(&mut s, "parts.insert", json!({"family":"socket_head_cap_screw","size":"M8","length":20,"point":[0,0,10]}));
        let component = part["component"].as_u64().unwrap();
        let combine = run(&mut s, "solid.combine", json!({"target":"Body1","tools":["Body2"],"operation":"cut","keep_tools":true}));
        let combine = combine["feature"].as_u64().unwrap();
        let combine_position = s.doc.feature_index(combine);
        let part_position = |s: &Session| s.doc.features.iter().position(|f| f.component == component);
        let original_position = part_position(&s);

        run(&mut s, "parts.resize", json!({"component":component,"size":"M8","length":35}));

        assert_eq!(part_position(&s), original_position);
        assert_eq!(s.doc.feature_index(combine), combine_position);
        let cut = s.model.result(combine).unwrap();
        assert!(!cut.skipped && cut.error.is_none(), "{:?}", cut.error);
        let measured = run(&mut s, "inspect.measure", json!({"bodies":["Body2"]}));
        let tip_z = measured["bodies"][0]["bbox"]["min"][2].as_f64().unwrap();
        assert!((tip_z + 25.0).abs() < 1e-6, "{measured}");
    }

    /// #28328: a sketch elsewhere that already fails does not refuse a screw's new size.
    #[test]
    fn a_feature_already_failing_does_not_refuse_a_resize() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "SketchA"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [50, 0], "p1": [60, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "SketchA", "distance": 5, "name": "ExtrudeA"}));
        run(&mut s, "timeline.reorder", json!({"feature": "ExtrudeA", "position": 0, "allow_errors": true}));
        let part = run(&mut s, "parts.insert", json!({"family":"socket_head_cap_screw","size":"M6","length":20}));
        let failed = |s: &Session| -> Vec<String> { s.model.results.iter().filter(|r| r.error.is_some()).map(|r| r.name.clone()).collect() };
        assert_eq!(failed(&s), ["ExtrudeA"]);
        let resized = run(&mut s, "parts.resize", json!({"component":part["component"],"size":"M8","length":25}));
        assert_eq!(resized["size"], "M8");
        assert_eq!(failed(&s), ["ExtrudeA"]);
    }

    /// An M6x20 socket head cap screw with a 2 mm hole across its head, made in the part itself, and
    /// the part's component.
    fn screw_with_a_wire_hole() -> (Session, u64) {
        let mut s = Session::default();
        let part = run(&mut s, "parts.insert", json!({"family":"socket_head_cap_screw","size":"M6","length":20}));
        let comp = part["component"].as_u64().unwrap();
        run(&mut s, "component.activate", json!({"component":comp}));
        wire_hole(&mut s, "WireHole", 3.0);
        run(&mut s, "component.activate", json!({"component":"root"}));
        (s, comp)
    }

    fn wire_hole(s: &mut Session, name: &str, z: f64) {
        let cut = json!({"radius":1,"height":30,"base":[0,-15,z],"axis":[0,1,0],"operation":"cut","targets":["Body1"],"name":name});
        run(s, "solid.cylinder", cut);
    }

    /// The message `parts.resize` refuses `p` with, the design and its history left as they were.
    fn refused_resize(s: &mut Session, p: Value) -> String {
        let (doc, undo) = (s.doc.clone(), s.undo.len());
        let error = s.execute("parts.resize", &p).unwrap_err().to_string();
        assert_eq!(s.doc, doc, "{p}");
        assert_eq!(s.undo.len(), undo, "{p}");
        error
    }

    /// #42548: a new size, length or thread type builds the part again, and a hole someone made in
    /// it was gone without a word. It is refused, by name, until the hole is deleted or moved out.
    #[test]
    fn a_resize_that_would_delete_an_added_hole_is_refused() {
        let (mut s, comp) = screw_with_a_wire_hole();
        for mut p in [json!({"length":25}), json!({"size":"M8"}), json!({"thread":"modeled"}), json!({})] {
            p["component"] = json!(comp);
            let error = refused_resize(&mut s, p);
            assert!(error.contains("`WireHole`") && error.contains("move it to another component"), "{error}");
            assert!(!error.contains("`Sketch1`") && !error.contains("`Thread1`"), "the part's own features are not named: {error}");
        }
        // Every one of them is named, under the name it has now. A part placed twice is one part, and
        // nothing can be moved out of it.
        run(&mut s, "occurrence.copy", json!({"component":comp,"translate":[40,0,0]}));
        run(&mut s, "timeline.rename", json!({"feature":"WireHole","name":"Extrude9"}));
        run(&mut s, "component.activate", json!({"component":comp}));
        wire_hole(&mut s, "Second", 4.0);
        run(&mut s, "component.activate", json!({"component":"root"}));
        let error = refused_resize(&mut s, json!({"component":comp,"length":25}));
        assert!(error.contains("`Extrude9`, `Second`") && !error.contains("move it"), "{error}");
        // Without them the part takes its new length.
        run(&mut s, "timeline.delete", json!({"features":["Extrude9","Second"]}));
        run(&mut s, "parts.resize", json!({"component":comp,"length":25}));
        assert_eq!(s.doc.parts[&comp].length, Some(25.0));
    }

    /// The way out the refusal names: a hole moved to the root component is still there after it.
    #[test]
    fn an_added_hole_moved_out_of_the_part_stays_through_a_resize() {
        let (mut s, comp) = screw_with_a_wire_hole();
        run(&mut s, "component.move_features", json!({"features":["WireHole"],"component":0}));
        run(&mut s, "parts.resize", json!({"component":comp,"length":25}));
        let volume = |s: &mut Session| run(s, "inspect.measure", json!({"bodies":["Body1"]}))["bodies"][0]["volume_mm3"].as_f64().unwrap();
        let drilled = volume(&mut s);
        assert!(s.doc.features.iter().any(|f| f.name == "WireHole"));
        let mut plain = Session::default();
        run(&mut plain, "parts.insert", json!({"family":"socket_head_cap_screw","size":"M6","length":25}));
        let whole = volume(&mut plain);
        assert!(drilled < whole - 10.0, "{drilled} {whole}");
    }

    /// A feature that uses the part's sketch goes with the sketch, in another component or in the
    /// part, and moving it doesn't take it off the sketch.
    #[test]
    fn a_resize_that_would_delete_a_feature_built_on_the_parts_sketch_is_refused() {
        let mut s = Session::default();
        let part = run(&mut s, "parts.insert", json!({"family":"socket_head_cap_screw","size":"M6","length":20}));
        let comp = part["component"].as_u64().unwrap();
        run(&mut s, "solid.extrude", json!({"sketch":"Sketch2","distance":4,"operation":"new","name":"Key"}));
        let error = refused_resize(&mut s, json!({"component":comp,"length":25}));
        assert!(error.contains("built on the part's sketches: `Key`.") && error.contains("sketch of its own"), "{error}");
        assert!(!error.contains("move it") && !error.contains("added to it"), "{error}");
        // In the part itself, with a hole that can be moved out: each has its own advice.
        run(&mut s, "component.activate", json!({"component":comp}));
        run(&mut s, "solid.extrude", json!({"sketch":"Sketch2","distance":6,"operation":"new","name":"Inner"}));
        wire_hole(&mut s, "WireHole", 3.0);
        run(&mut s, "component.activate", json!({"component":"root"}));
        let error = refused_resize(&mut s, json!({"component":comp,"length":25}));
        assert!(error.contains("added to it: `WireHole`. Delete that yourself or move it to another component first. It would also"), "{error}");
        assert!(error.contains("built on the part's sketches: `Key`, `Inner`."), "{error}");
        run(&mut s, "timeline.delete", json!({"features":["Key","Inner","WireHole"]}));
        run(&mut s, "parts.resize", json!({"component":comp,"length":25}));
        assert_eq!(s.doc.parts[&comp].length, Some(25.0));
    }

    /// A copy numbers its features in timeline order. One made after a reorder has the library's
    /// features in another order, and nothing was added to it.
    #[test]
    fn a_copy_of_a_reordered_part_still_resizes() {
        for (family, moved, position, size) in [("socket_head_cap_screw", "Sketch2", 0, "M8"), ("hex_nut", "Thread1", 3, "M8")] {
            let mut s = Session::default();
            let part = run(&mut s, "parts.insert", json!({"family":family,"size":"M6"}));
            run(&mut s, "timeline.reorder", json!({"feature":moved,"position":position}));
            let copy = run(&mut s, "component.paste_new", json!({"component":part["component"]}))["component"].as_u64().unwrap();
            let kinds = |s: &Session, comp: u64| {
                let mut own: Vec<_> = s.doc.features.iter().filter(|f| f.component == comp).map(|f| (f.id, f.kind.type_name())).collect();
                own.sort_unstable();
                own.into_iter().map(|(_, kind)| kind).collect::<Vec<_>>()
            };
            assert_ne!(kinds(&s, copy), kinds(&s, part["component"].as_u64().unwrap()), "{family}: the copy's ids follow the new order");
            // A hole added to the copy is still named.
            let mut drilled = s.scratch();
            run(&mut drilled, "component.activate", json!({"component":copy}));
            run(
                &mut drilled,
                "solid.cylinder",
                json!({"radius":1,"height":30,"base":[0,-15,2.5],"axis":[0,1,0],"operation":"cut","name":"WireHole"}),
            );
            let error = drilled.execute("parts.resize", &json!({"component":copy,"size":size})).unwrap_err().to_string();
            assert!(error.contains("`WireHole`"), "{family}: {error}");
            run(&mut s, "parts.resize", json!({"component":copy,"size":size}));
            assert_eq!(s.doc.parts[&copy].size, size, "{family}");
        }
    }

    /// Nothing the library made counts as added, under any name: every family, at its first and its
    /// last size.
    #[test]
    fn no_feature_of_a_library_part_counts_as_added() {
        use super::{FAMILIES, ThreadMode, family_sizes, lost_features, shape};
        for (family, _, _) in FAMILIES {
            let sizes = family_sizes(family);
            for size in [sizes.first(), sizes.last()].into_iter().flatten().map(|row| &row["size"]) {
                let mut s = Session::default();
                let part = run(&mut s, "parts.insert", json!({"family":family,"size":size}));
                let comp = part["component"].as_u64().unwrap();
                for f in &mut s.doc_mut().features {
                    f.name = format!("Mine {}", f.id);
                }
                let part = s.doc.parts[&comp].clone();
                let sh = shape(&part.family, &part.size, part.length).unwrap();
                let lost = lost_features(&s, comp, family, &sh, ThreadMode::of(&part)).unwrap();
                assert!(lost.added.is_empty() && lost.on_sketches.is_empty(), "{family} {size}: {lost:?}");
            }
        }
    }

    /// A nut from before nuts had face chamfers has no sketch and revolve for them. It still takes a
    /// new size, and of what is in it only the added hole is named.
    #[test]
    fn a_nut_saved_without_face_chamfers_still_resizes() {
        let mut s = Session::default();
        let part = run(&mut s, "parts.insert", json!({"family":"hex_nut","size":"M6"}));
        let comp = part["component"].as_u64().unwrap();
        let chamfer = s.doc.features.iter().find(|f| f.kind.type_name() == "RevolveFeature").unwrap();
        let sketches = chamfer.kind.input_sketches();
        for sketch in sketches {
            s.doc_mut().delete_feature(sketch).unwrap();
        }
        s.refresh();
        assert!(!s.doc.features.iter().any(|f| f.kind.type_name() == "RevolveFeature"));
        let mut drilled = s.scratch();
        run(&mut drilled, "component.activate", json!({"component":comp}));
        wire_hole(&mut drilled, "WireHole", 2.5);
        let error = drilled.execute("parts.resize", &json!({"component":comp,"size":"M8"})).unwrap_err().to_string();
        assert!(error.contains("added to it: `WireHole`."), "{error}");
        // A sketch and a revolve of one's own don't pass for the chamfers: they come after the thread.
        let mut grooved = s.scratch();
        run(&mut grooved, "component.activate", json!({"component":comp}));
        run(&mut grooved, "sketch.create", json!({"plane":"XZ","name":"MySketch"}));
        run(&mut grooved, "sketch.rectangle.two_point", json!({"p0":[2,1],"p1":[4,2]}));
        run(&mut grooved, "sketch.finish", json!({}));
        run(&mut grooved, "solid.revolve", json!({"sketch":"MySketch","axis":"y","operation":"cut","targets":["Body1"],"name":"MyGroove"}));
        let error = grooved.execute("parts.resize", &json!({"component":comp,"size":"M8"})).unwrap_err().to_string();
        assert!(error.contains("added to it: `MySketch`, `MyGroove`."), "{error}");
        run(&mut s, "parts.resize", json!({"component":comp,"size":"M8"}));
        assert_eq!(s.doc.parts[&comp].size, "M8");
    }

    #[test]
    fn resizing_a_part_is_one_undo_and_keeps_the_active_occurrence() {
        let mut s = Session::default();
        let part = run(&mut s, "parts.insert", json!({"family":"socket_head_cap_screw","size":"M6","length":20}));
        let id = part["component"].as_u64().unwrap_or(0);
        let copied = run(&mut s, "occurrence.copy", json!({"component":id,"translate":[40,0,0]}));
        let path = vec![copied["occurrence"].as_u64().unwrap_or(0)];
        run(&mut s, "component.activate", json!({"component":id,"occurrence":copied["occurrence"],"path":path}));
        let before = s.doc.clone();
        let undo = s.undo.len();
        run(&mut s, "parts.resize", json!({"component":id,"size":"M8","length":25}));
        assert_eq!(s.undo.len(), undo + 1);
        assert_eq!(s.active_component, id);
        assert_eq!(s.active_occurrence_path, Some(path.clone()));
        let after = s.doc.clone();
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc, before);
        let redo = s.redo.len();
        assert!(s.execute("parts.resize", &json!({"component":id,"length":0})).is_err());
        assert_eq!(s.doc, before);
        assert_eq!(s.redo.len(), redo);
        assert_eq!(s.active_occurrence_path, Some(path));
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.doc, after);
    }

    #[test]
    fn resizing_a_part_at_the_history_limit_drops_only_one_old_step() {
        let mut s = Session::default();
        let part = run(&mut s, "parts.insert", json!({"family":"washer","size":"M6"}));
        let Some(snapshot) = s.undo.last().cloned() else { panic!("insert did not record history") };
        s.undo = (0..crate::MAX_UNDO)
            .map(|index| {
                let mut old = snapshot.clone();
                old.label = format!("Earlier step {index}");
                old
            })
            .collect();
        run(&mut s, "parts.resize", json!({"component":part["component"],"size":"M8"}));
        assert_eq!(s.undo.len(), crate::MAX_UNDO);
        assert_eq!(s.undo.first().map(|step| step.label.as_str()), Some("Earlier step 1"));
        assert_eq!(s.undo.last().map(|step| step.label.as_str()), Some("Change Part Size"));
    }

    #[test]
    fn inserted_fastener_defaults_to_steel_and_accepts_custom_material() {
        let mut s = Session::default();
        let part = run(&mut s, "parts.fastener", json!({"family":"socket_head_cap_screw","size":"M5","length":16}));
        let Some(comp) = part["component"].as_u64() else { panic!("component id missing") };
        let Some(body_name) = s.model.state().bodies.iter().find(|b| s.doc.model_body_component(b) == comp).map(|b| b.name.clone()) else {
            panic!("part body missing")
        };
        assert_eq!(s.doc.body_material(&body_name), "Steel");
        assert!((s.doc.density(&body_name) - 7.85).abs() < 1e-6);

        // BOM reports Steel
        let bom = run(&mut s, "assembly.bom", json!({"mass": true}));
        let Some(rows) = bom["rows"].as_array() else { panic!("rows missing") };
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["material"], "Steel");
        let Some(mass) = rows[0]["mass_g"].as_f64() else { panic!("mass_g missing") };
        assert!(mass > 4.0 && mass < 5.0, "M5x16 steel screw mass should be ~4.42g, got {mass}");

        // Insert with explicit material (Brass)
        let brass_part = run(&mut s, "parts.insert", json!({"family":"washer","size":"M8","material":"Brass"}));
        let Some(brass_comp) = brass_part["component"].as_u64() else { panic!("brass component missing") };
        let Some(brass_body) = s.model.state().bodies.iter().find(|b| s.doc.model_body_component(b) == brass_comp).map(|b| b.name.clone()) else {
            panic!("brass body missing")
        };
        assert_eq!(s.doc.body_material(&brass_body), "Brass");

        // Resizing preserves material
        run(&mut s, "parts.resize", json!({"component": brass_comp, "size": "M10"}));
        let Some(resized_body) = s.model.state().bodies.iter().find(|b| s.doc.model_body_component(b) == brass_comp).map(|b| b.name.clone()) else {
            panic!("resized body missing")
        };
        assert_eq!(s.doc.body_material(&resized_body), "Brass");

        // Unknown material error
        assert!(s.execute("parts.insert", &json!({"family":"hex_nut","size":"M6","material":"Vibranium"})).is_err());
    }

    /// #24109: the ISO 7092 (DIN 433) narrow washers, M1.6 to M36, under their id and aliases.
    #[test]
    fn iso_7092_narrow_washers_follow_the_standard_table() {
        let l = run(&mut Session::default(), "parts.library", json!({"family": "washer_narrow"}));
        assert_eq!((l["standard"].as_str(), l["system"].as_str()), (Some("ISO 7092 / DIN 433"), Some("metric")), "{l}");
        let sizes: Vec<&str> = l["sizes"].as_array().unwrap().iter().filter_map(|x| x["size"].as_str()).collect();
        assert_eq!((sizes.len(), sizes.first().copied(), sizes.last().copied()), (16, Some("M1.6"), Some("M36")), "{sizes:?}");
        // (size, inner d1, outer d2, thickness h)
        for (size, d1, d2, h) in
            [("M6", 6.4, 11.0, 1.6), ("M8", 8.4, 15.0, 1.6), ("M12", 13.0, 20.0, 2.0), ("M1.6", 1.7, 3.5, 0.3), ("M36", 37.0, 60.0, 5.0)]
        {
            let row = l["sizes"].as_array().unwrap().iter().find(|r| r["size"] == size).cloned().unwrap();
            assert_eq!((row["inner"].as_f64(), row["outer"].as_f64(), row["thickness"].as_f64()), (Some(d1), Some(d2), Some(h)), "{size}");
            let mut s = Session::default();
            let r = run(&mut s, "parts.insert", json!({"family": "washer_narrow", "size": size}));
            assert_eq!(r["name"], format!("Narrow Washer {size}"), "{r}");
            let (lo, hi) = bbox(&s, &format!("Narrow Washer {size}"));
            assert!((hi.x - lo.x - d2).abs() < 1e-6 && (hi.z - lo.z - h).abs() < 1e-6, "{size}: {lo:?} {hi:?}");
        }
        // Narrower than the ISO 7089 washer of the same size, which is unchanged.
        let w = run(&mut Session::default(), "parts.library", json!({"family": "washer"}));
        let m6 = w["sizes"].as_array().unwrap().iter().find(|r| r["size"] == "M6").cloned().unwrap();
        assert_eq!((m6["inner"].as_f64(), m6["outer"].as_f64(), m6["thickness"].as_f64()), (Some(6.4), Some(12.0), Some(1.6)), "{m6}");
        assert_eq!(w["standard"], "ISO 7089");
        // The ids that mean the same family.
        for alias in ["iso_7092", "din_433", "narrow_washer", "ISO_7092"] {
            assert_eq!(run(&mut Session::default(), "parts.library", json!({"family": alias}))["family"], "washer_narrow", "{alias}");
            let mut s = Session::default();
            let r = run(&mut s, "parts.insert", json!({"family": alias, "size": "M8"}));
            let comp = r["component"].as_u64().unwrap();
            assert_eq!(s.doc.parts.get(&comp).map(|p| p.family.as_str()), Some("washer_narrow"), "{alias}");
            let number = s.doc.components.iter().find(|c| c.id == comp).and_then(|c| c.metadata.text(solidcraft_doc::metadata::PART_NUMBER));
            assert_eq!(number, Some("ISO 7092 M8"), "{alias}");
        }
        let e = Session::default().execute("parts.insert", &json!({"family": "washer_narrow", "size": "M64"})).unwrap_err().to_string();
        assert!(e.contains("ISO 7092"), "{e}");
    }

    fn part_number(s: &Session, prefix: &str) -> Option<String> {
        let c = s.doc.components.iter().find(|c| c.name.starts_with(prefix))?;
        c.metadata.text(solidcraft_doc::metadata::PART_NUMBER).map(str::to_string)
    }

    fn radii(s: &Session) -> Vec<(f64, f64)> {
        let st = s.world_state().unwrap();
        st.bodies.iter().flat_map(|b| b.mesh().positions.clone()).map(|p| (p.x.det_hypot(p.y), p.z)).collect()
    }

    /// A DIN 7997 wood screw is a 90° cone under a short cylindrical rim, with no thread
    /// and no socket; its length counts the head.
    #[test]
    fn a_wood_screw_has_a_cone_under_a_rim_and_no_thread() {
        let l = run(&mut Session::default(), "parts.library", json!({"family": "wood_screw"}));
        let sizes: Vec<&str> = l["sizes"].as_array().map(|a| a.iter().filter_map(|x| x["size"].as_str()).collect()).unwrap_or_default();
        assert_eq!(sizes, ["3", "3.5", "4", "4.5", "5", "6"]);
        assert_eq!(l["standard"], "DIN 7997");
        assert!(l["threads"].is_null(), "{l}");
        let mut s = Session::default();
        let r = run(&mut s, "parts.insert", json!({"family": "wood_screw", "size": "4", "length": 30}));
        assert!(r["thread"].is_null(), "{r}");
        assert!(s.model.state().threads.is_empty());
        let (lo, hi) = bbox(&s, "Wood Screw 4x30");
        assert!((hi.x - lo.x - 7.5).abs() < 1e-3 && (lo.z + 30.0).abs() < 1e-6 && hi.z.abs() < 1e-6, "{lo:?} {hi:?}");
        // k 2.2, dk 7.5, d 4: the cone rises 1.75 from the shank to dk, so the rim is 0.45 high.
        let pts = radii(&s);
        let rim_foot = pts.iter().filter(|(r, _)| (r - 3.75).abs() < 1e-3).map(|p| p.1).fold(f64::MAX, f64::min);
        let cone_foot = pts.iter().filter(|(r, z)| (r - 2.0).abs() < 1e-3 && *z > -29.0).map(|p| p.1).fold(f64::MIN, f64::max);
        assert!((rim_foot + 0.45).abs() < 1e-3, "the rim's foot: {rim_foot}");
        assert!((cone_foot + 2.2).abs() < 1e-3, "the cone's foot: {cone_foot}");
        assert_eq!(part_number(&s, "Wood Screw").as_deref(), Some("DIN 7997 4x30"));
        // With no length: the first DIN 7997 length at or above 2.5 d.
        let mut d = Session::default();
        run(&mut d, "parts.insert", json!({"family": "wood_screw", "size": "3.5"}));
        assert!(d.doc.components.iter().any(|c| c.name == "Wood Screw 3.5x10"), "{:?}", d.doc.components.iter().map(|c| &c.name).collect::<Vec<_>>());
        // Every spelling of a size is the table's: one part number, and a resize to another
        // spelling of the same size keeps the length.
        let mut w = Session::default();
        run(&mut w, "parts.insert", json!({"family": "wood_screw", "size": "4.0", "length": 30}));
        assert_eq!(part_number(&w, "Wood Screw").as_deref(), Some("DIN 7997 4x30"));
        let comp = w.doc.parts.keys().copied().next().unwrap();
        run(&mut w, "parts.resize", json!({"component": comp, "size": "d4"}));
        assert_eq!((w.doc.parts[&comp].size.as_str(), w.doc.parts[&comp].length), ("4", Some(30.0)));
        // A length no longer than the head, and a size the tables do not agree on, are refused.
        let mut bad = Session::default();
        assert!(bad.execute("parts.insert", &json!({"family": "wood_screw", "size": "6", "length": 3})).is_err());
        assert!(bad.execute("parts.insert", &json!({"family": "wood_screw", "size": "8"})).is_err());
        assert!(bad.execute("parts.insert", &json!({"family": "wood_screw", "size": "4", "thread": "modeled"})).is_err());
        assert!(bad.doc.components.is_empty());
    }

    /// In a countersink as wide as its head, a wood screw's cone bears on the countersink's,
    /// so its rim stands proud of the face by the rim's height.
    #[test]
    fn a_wood_screw_seats_its_cone_in_a_countersink() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Board"}));
        let hole = json!({"position": [20, 15, 10], "type": "countersink", "diameter": 4.0, "cs_diameter": 7.5, "cs_angle": "90 deg", "depth": 10});
        run(&mut s, "solid.hole", hole);
        // The bore (r 2) meets the countersink 1.75 below the face.
        let r = run(&mut s, "parts.fastener", json!({"family": "wood_screw", "size": "4", "length": 30, "at": [22.0, 15, 8.0]}));
        assert!(r["joint"].as_u64().is_some(), "{r}");
        let (lo, hi) = bbox(&s, "Wood Screw 4x30");
        assert!((hi.z - 10.45).abs() < 0.02 && (lo.z + 19.55).abs() < 0.02, "{lo:?} {hi:?}");
    }

    /// A DIN 1624 tee nut: the flange on the seating plane, the barrel down into the hole,
    /// and a threaded bore; its overall height is one of its size's.
    #[test]
    fn a_tee_nut_has_a_flange_a_barrel_and_a_threaded_bore() {
        let l = run(&mut Session::default(), "parts.library", json!({"family": "tee_nut"}));
        let m6 = l["sizes"].as_array().and_then(|a| a.iter().find(|x| x["size"] == "M6")).cloned().unwrap_or_default();
        assert_eq!(m6["lengths"], json!([10.3, 13.3]), "{m6}");
        assert!(l["lengths"].is_null() && m6["default_length"].is_null(), "{l}");
        let mut s = Session::default();
        let r = run(&mut s, "parts.insert", json!({"family": "tee_nut", "size": "M6"}));
        assert_eq!(r["thread"], "cosmetic");
        let (lo, hi) = bbox(&s, "Tee Nut M6x10.3");
        assert!((hi.x - lo.x - 19.0).abs() < 1e-3 && (lo.z + 9.0).abs() < 1e-6 && (hi.z - 1.3).abs() < 1e-6, "{lo:?} {hi:?}");
        let pts = radii(&s);
        let barrel = pts.iter().filter(|(_, z)| *z < -0.5).map(|p| p.0).fold(0.0, f64::max);
        let bore = pts.iter().map(|p| p.0).fold(f64::MAX, f64::min);
        assert!((barrel - 3.85).abs() < 1e-3 && (bore - 3.0).abs() < 1e-3, "barrel {barrel}, bore {bore}");
        assert!(s.model.state().threads.iter().any(|t| t.designation.starts_with("M6")), "{:?}", s.model.state().threads);
        assert_eq!(part_number(&s, "Tee Nut").as_deref(), Some("DIN 1624 M6x10.3"));
        // The other height, resized and modelled; a height the size does not have is refused.
        let comp = r["component"].clone();
        run(&mut s, "parts.resize", json!({"component": comp, "length": 13.3, "thread": "modeled"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        let (lo, _) = bbox(&s, "Tee Nut M6x13.3");
        assert!((lo.z + 12.0).abs() < 1e-6, "{lo:?}");
        assert!(s.execute("parts.resize", &json!({"component": comp, "length": 12})).is_err());
        let mut bad = Session::default();
        assert!(bad.execute("parts.insert", &json!({"family": "tee_nut", "size": "M12"})).is_err());
    }

    /// Every ISO 4161 flange nut (#42071) has the table's flange, hexagon and height, and exactly the volume that those
    /// give: worked out here by integrating the hexagon, the flange's slope and the chamfer over an angle of 30 degrees.
    /// Its flat side seats on the bolt's part, and it is named, numbered, resized and modelled as the other nuts are.
    #[test]
    fn a_flange_nut_has_the_sizes_and_the_volume_of_its_table() {
        let l = run(&mut Session::default(), "parts.library", json!({"family": "iso_4161"}));
        let rows = l["sizes"].as_array().cloned().unwrap_or_default();
        assert_eq!(rows.len(), 8, "{l}");
        let slope = 20.0_f64.to_radians().det_tan();
        for row in rows {
            let of = |k: &str| row[k].as_f64().unwrap();
            let (size, d, af, m, dc, c) =
                (row["size"].as_str().unwrap(), of("d"), of("across_flats"), of("height"), of("flange_diameter"), of("flange_thickness"));
            let mut s = Session::default();
            run(&mut s, "parts.insert", json!({"family": "hex_nut_flange", "size": size}));
            let (lo, hi) = bbox(&s, &format!("Flange Nut {size}"));
            assert!((hi.x - lo.x - dc).abs() < 1e-3, "{size}: {lo:?} {hi:?}");
            assert!(lo.z.abs() < 1e-6 && (hi.z - m).abs() < 1e-6, "{size}: {lo:?} {hi:?}");
            let corner = af / 3.0_f64.sqrt();
            let chamfer = corner - 0.12 * af;
            // The solid's top over the radius `r`, where the hexagon reaches out to `flat`.
            let top = |r: f64, flat: f64| if r < flat { m - (r - chamfer).max(0.0) * slope } else { c + (dc / 2.0 - r) * slope };
            let (n, mut want) = (400, 0.0);
            for a in 0..n {
                let flat = af / 2.0 / ((f64::from(a) + 0.5) / f64::from(n) * std::f64::consts::FRAC_PI_6).det_cos();
                for (from, to) in [(d / 2.0, flat), (flat, dc / 2.0)] {
                    let step = (to - from) / f64::from(n);
                    want += (0..n).map(|i| from + (f64::from(i) + 0.5) * step).map(|r| top(r, flat) * r * step).sum::<f64>();
                }
            }
            want *= std::f64::consts::TAU / f64::from(n);
            let got = volume(&mut s);
            assert!((got / want - 1.0).abs() < 1e-4, "{size}: {got} mm3 for {want}");
        }
        // The nut turns out of its size, keeps its thread, and takes the place of the one that was there.
        let mut s = Session::default();
        let r = run(&mut s, "parts.insert", json!({"family": "flange_nut", "size": "M8"}));
        assert_eq!(part_number(&s, "Flange Nut").as_deref(), Some("ISO 4161 M8"));
        assert!(s.model.state().threads.iter().any(|t| t.designation.starts_with("M8")), "{:?}", s.model.state().threads);
        run(&mut s, "parts.resize", json!({"component": r["component"], "size": "M6", "thread": "modeled"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        assert_eq!(part_number(&s, "Flange Nut").as_deref(), Some("ISO 4161 M6"));
        assert!(Session::default().execute("parts.insert", &json!({"family": "hex_nut_flange", "size": "M4"})).is_err());
    }

    /// A narrow washer seats on a hole's face as a plain one does, and resizes in place.
    #[test]
    fn a_narrow_washer_seats_on_a_hole_like_a_plain_one() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
        run(&mut s, "solid.hole", json!({"position": [20, 15, 10], "diameter": 6.4}));
        let narrow = run(&mut s, "parts.insert", json!({"family": "washer_narrow", "size": "M6", "at": [23.2, 15, 10]}));
        assert_eq!(narrow["directions"], json!([[0.0, 0.0, 1.0]]), "{narrow}");
        assert!(narrow["joint"].is_u64() && narrow["occurrences"].as_array().map(Vec::len) == Some(1), "{narrow}");
        let (lo, hi) = bbox(&s, "Narrow Washer M6");
        assert!((lo.z - 10.0).abs() < 1e-6 && (hi.z - 11.6).abs() < 1e-6 && (hi.x - lo.x - 11.0).abs() < 1e-6, "{lo:?} {hi:?}");
        assert!(((hi.x + lo.x) / 2.0 - 20.0).abs() < 1e-6 && ((hi.y + lo.y) / 2.0 - 15.0).abs() < 1e-6, "on the hole's axis: {lo:?} {hi:?}");
        let r = run(&mut s, "parts.resize", json!({"component": narrow["component"], "size": "M8"}));
        assert_eq!(r["name"], "Narrow Washer M8", "{r}");
        let (lo, hi) = bbox(&s, "Narrow Washer M8");
        assert!((hi.x - lo.x - 15.0).abs() < 1e-6, "{lo:?} {hi:?}");
        // A plain washer of the same size sits at the same height.
        let mut p = Session::default();
        run(&mut p, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"}));
        run(&mut p, "solid.hole", json!({"position": [20, 15, 10], "diameter": 6.4}));
        let plain = run(&mut p, "parts.insert", json!({"family": "washer", "size": "M6", "at": [23.2, 15, 10]}));
        assert_eq!(plain["directions"], narrow["directions"]);
    }

    /// #24109: the hardness class is saved as a part property and comes back in the reply; without
    /// it the reply and the part are as they were.
    #[test]
    fn a_washers_hardness_class_is_a_part_property() {
        let mut s = Session::default();
        for (family, alias) in [("washer", "washer"), ("washer_narrow", "din_433"), ("washer_large", "din_9021")] {
            for class in ["200 HV", "300 HV", "380 HV"] {
                let r = run(&mut s, "parts.insert", json!({"family": alias, "size": "M6", "hardness_class": class}));
                assert_eq!(r["hardness_class"], class, "{family}: {r}");
                assert!(r.get("warnings").is_none() && r.get("property_class").is_none(), "{r}");
                let comp = r["component"].as_u64().unwrap();
                let c = s.doc.components.iter().find(|c| c.id == comp).unwrap();
                assert_eq!(c.metadata.get(super::PART_PROPERTIES), Some(&json!({"hardness_class": class})), "{family}");
                // A resize keeps it.
                run(&mut s, "parts.resize", json!({"component": comp, "size": "M8"}));
                assert_eq!(super::part_property(&s, comp, "hardness_class").as_deref(), Some(class));
            }
        }
        // Spelt another way, it is the same class.
        let r = run(&mut s, "parts.insert", json!({"family": "washer", "size": "M6", "hardness_class": "300hv"}));
        assert_eq!(r["hardness_class"], "300 HV", "{r}");
        // Left out: no property, no field.
        let r = run(&mut s, "parts.insert", json!({"family": "washer", "size": "M6"}));
        assert!(r.get("hardness_class").is_none() && r.get("warnings").is_none(), "{r}");
        let comp = r["component"].as_u64().unwrap();
        assert!(s.doc.components.iter().find(|c| c.id == comp).unwrap().metadata.get(super::PART_PROPERTIES).is_none());
        // Refused: an unknown class, a family without classes.
        let made = s.doc.components.len();
        for p in [
            json!({"family": "washer", "size": "M6", "hardness_class": "250 HV"}),
            json!({"family": "washer", "size": "M6", "hardness_class": 300}),
            json!({"family": "washer_gost", "size": "M6", "hardness_class": "300 HV"}),
            json!({"family": "washer_extra_large", "size": "M6", "hardness_class": "300 HV"}),
            json!({"family": "hex_nut", "size": "M6", "hardness_class": "300 HV"}),
            json!({"family": "washer", "size": "M6", "property_class": "10.9"}),
            json!({"family": "hex_bolt", "size": "M6", "property_class": "11.9"}),
        ] {
            assert!(s.execute("parts.insert", &p).is_err(), "{p}");
        }
        assert_eq!(s.doc.components.len(), made, "nothing is made for a refused call");
    }

    /// The material a part is made in is part of the name the insert gives it and is saved beside
    /// its class; a family bought as a unit has none, and a material it does not come in is
    /// refused (#24215).
    #[test]
    fn the_material_is_named_with_the_part() {
        let mut s = Session::default();
        let r = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M3", "length": 8, "grade": "A2"}));
        assert_eq!(r["name"], "SHCS M3x8 A2", "{r}");
        assert_eq!(r["grade"], "A2", "{r}");
        let comp = r["component"].as_u64().unwrap();
        assert_eq!(super::part_property(&s, comp, "grade").as_deref(), Some("A2"));
        // A pin comes in its own list, spelt however it is asked for, and a resize keeps it.
        let r = run(&mut s, "parts.insert", json!({"family": "dowel_pin", "size": "4", "grade": "a1"}));
        assert_eq!(r["grade"], "A1", "{r}");
        assert!(r["name"].as_str().is_some_and(|n| n.starts_with("Dowel Pin 4x") && n.ends_with(" A1")), "{r}");
        let pin = r["component"].as_u64().unwrap();
        run(&mut s, "parts.resize", json!({"component": pin, "size": "6"}));
        assert_eq!(super::part_property(&s, pin, "grade").as_deref(), Some("A1"));
        // Left out: the name keeps to the size, and nothing is saved.
        let r = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M3", "length": 8}));
        assert_eq!(r["name"], "SHCS M3x8", "{r}");
        assert!(r.get("grade").is_none(), "{r}");
        // Refused: a material the family does not come in, and one for a bearing.
        let made = s.doc.components.len();
        for p in [
            json!({"family": "socket_head_cap_screw", "size": "M3", "grade": "Titanium"}),
            json!({"family": "dowel_pin", "size": "4", "grade": "8.8"}),
            json!({"family": "bearing", "size": "608", "grade": "A2"}),
            json!({"family": "hex_nut", "size": "M6", "grade": 8.8}),
        ] {
            assert!(s.execute("parts.insert", &p).is_err(), "{p}");
        }
        assert_eq!(s.doc.components.len(), made, "nothing is made for a refused call");
    }

    /// `parts.library` says which materials a family comes in, and leaves it out for one that has
    /// none.
    #[test]
    fn the_library_lists_a_family_s_materials() {
        let mut s = Session::default();
        let lib = run(&mut s, "parts.library", json!({}));
        let materials = |family: &str| -> Option<Vec<String>> {
            lib["families"]
                .as_array()?
                .iter()
                .find(|f| f["family"] == family)?
                .get("materials")?
                .as_array()
                .map(|a| a.iter().filter_map(|m| m.as_str().map(str::to_string)).collect())
        };
        assert_eq!(materials("socket_head_cap_screw").unwrap().first().map(String::as_str), Some("8.8"));
        assert_eq!(materials("washer").unwrap().len(), super::MATERIALS.len());
        assert_eq!(materials("dowel_pin").unwrap(), vec!["Steel", "A1", "A4"]);
        assert!(lib["families"].as_array().is_some_and(|f| f.iter().any(|f| f["family"] == "bearing" && f.get("materials").is_none())));
    }

    /// #24109: `property_class` takes every ISO 898-1 class on a metric screw and is refused on an
    /// inch part, with the reason.
    #[test]
    fn property_class_is_for_metric_screws() {
        let mut s = Session::default();
        let r = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "property_class": "5.6"}));
        assert_eq!(r["property_class"], "5.6", "{r}");
        let comp = r["component"].as_u64().unwrap();
        assert_eq!(super::part_property(&s, comp, "property_class").as_deref(), Some("5.6"));
        let made = s.doc.components.len();
        let e = s
            .execute("parts.insert", &json!({"family": "hex_cap_screw_inch", "size": "1/2-13 UNC", "property_class": "8.8"}))
            .unwrap_err()
            .to_string();
        assert!(e.contains("ISO 898-1") && e.contains("inch parts have none"), "{e}");
        assert_eq!(s.doc.components.len(), made, "nothing is made for a refused call");
    }

    /// #24109: a washer of 200 HV on the shank of a 10.9 or 12.9 screw warns, whichever is placed
    /// last; a washer of 300 HV or more, a lower class or a washer off the screw's axis does not.
    #[test]
    fn a_soft_washer_under_a_high_class_screw_warns() {
        let warnings = |r: &Value| r["warnings"].as_array().cloned().unwrap_or_default();
        for class in ["10.9", "12.9"] {
            // The washer first, the screw on it (head underside 1.6 above the washer's seating plane).
            let mut s = Session::default();
            let w = run(&mut s, "parts.insert", json!({"family": "washer_narrow", "size": "M6", "hardness_class": "200 HV", "point": [0, 0, 0]}));
            assert!(warnings(&w).is_empty(), "{w}");
            let r = run(
                &mut s,
                "parts.insert",
                json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "property_class": class, "point": [0, 0, 1.6]}),
            );
            assert_eq!(r["property_class"], class, "{r}");
            let list = warnings(&r);
            assert_eq!(list.len(), 1, "{r}");
            let text = list[0].as_str().unwrap_or_default();
            assert!(text.contains("Narrow Washer M6") && text.contains("200 HV") && text.contains(class) && text.contains("300 HV"), "{text}");
            // The screw first, the washer under its head.
            let mut s = Session::default();
            run(&mut s, "parts.insert", json!({"family": "hex_bolt", "size": "M6", "length": 20, "property_class": class, "point": [0, 0, 2]}));
            let r = run(&mut s, "parts.insert", json!({"family": "washer", "size": "M6", "hardness_class": "200 HV", "point": [0, 0, 0.4]}));
            assert_eq!(warnings(&r).len(), 1, "{r}");
            assert_eq!(r["hardness_class"], "200 HV", "{r}");
        }
        // No warning for 300 HV or 380 HV, a class under 10.9, a washer with no class, one beside
        // the screw, or one past the screw's tip.
        let screw = json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "property_class": "12.9", "point": [0, 0, 1.6]});
        for (washer, screw) in [
            (json!({"family": "washer_narrow", "size": "M6", "hardness_class": "300 HV", "point": [0, 0, 0]}), screw.clone()),
            (json!({"family": "washer", "size": "M6", "hardness_class": "380 HV", "point": [0, 0, 0]}), screw.clone()),
            (json!({"family": "washer", "size": "M6", "point": [0, 0, 0]}), screw.clone()),
            (
                json!({"family": "washer", "size": "M6", "hardness_class": "200 HV", "point": [0, 0, 0]}),
                json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "property_class": "8.8", "point": [0, 0, 1.6]}),
            ),
            (
                json!({"family": "washer", "size": "M6", "hardness_class": "200 HV", "point": [0, 0, 0]}),
                json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "point": [0, 0, 1.6]}),
            ),
            (json!({"family": "washer", "size": "M6", "hardness_class": "200 HV", "point": [30, 0, 0]}), screw.clone()),
            (json!({"family": "washer", "size": "M6", "hardness_class": "200 HV", "point": [0, 0, -30]}), screw.clone()),
        ] {
            let mut s = Session::default();
            run(&mut s, "parts.insert", washer.clone());
            let r = run(&mut s, "parts.insert", screw);
            assert!(warnings(&r).is_empty(), "{washer} {r}");
        }
    }

    fn names_of(s: &Session, comp: u64) -> (String, Vec<String>) {
        let name = s.doc.components.iter().find(|c| c.id == comp).map(|c| c.name.clone()).unwrap_or_default();
        (name, s.doc.occurrences.iter().filter(|o| o.component == comp).map(|o| o.name.clone()).collect())
    }

    fn screw(s: &mut Session, extra: Value) -> u64 {
        let mut p = json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        run(s, "parts.insert", p)["component"].as_u64().unwrap()
    }

    /// A graded part is named with its grade (`SHCS M6x20 A2`), and that name follows the size the
    /// same way an ungraded one does: the grade is part of the default name, not of what the person
    /// chose.
    #[test]
    fn resize_renames_a_graded_part_too() {
        let mut s = Session::default();
        let comp = screw(&mut s, json!({"grade": "A2"}));
        run(&mut s, "occurrence.copy", json!({"component": comp, "translate": [40, 0, 0]}));
        let (old, before) = names_of(&s, comp);
        assert!(old.ends_with("A2"), "the inserted name carries the grade: {old}");
        assert_eq!(before, vec![format!("{old}:1"), format!("{old}:2")]);
        let r = run(&mut s, "parts.resize", json!({"component": comp, "size": "M8"}));
        let new = r["name"].as_str().unwrap().to_string();
        assert_ne!(new, old);
        assert!(new.ends_with("A2") && new.contains("M8"), "the resized name keeps the grade: {new}");
        assert_eq!(names_of(&s, comp), (new.clone(), vec![format!("{new}:1"), format!("{new}:2")]));
    }

    /// #24143: a name the user chose survives Change Part Size, and the placements keep following it.
    #[test]
    fn resize_keeps_a_renamed_component_name() {
        let mut s = Session::default();
        let comp = screw(&mut s, json!({"name": "SCREW_M6x20"}));
        run(&mut s, "component.rename", json!({"component": comp, "name": "SCREW_M8x20"}));
        let r = run(&mut s, "parts.resize", json!({"component": comp, "size": "M8"}));
        assert_eq!(r["name"], "SCREW_M8x20", "{r}");
        assert_eq!(names_of(&s, comp), ("SCREW_M8x20".to_string(), vec!["SCREW_M8x20:1".to_string()]));
    }

    #[test]
    fn resize_keeps_a_custom_name_and_a_later_rename_still_reaches_the_placement() {
        let mut s = Session::default();
        let comp = screw(&mut s, json!({"name": "SCREW_M6x20"}));
        let r = run(&mut s, "parts.resize", json!({"component": comp, "size": "M8"}));
        assert_eq!(r["name"], "SCREW_M6x20", "{r}");
        assert_eq!(names_of(&s, comp), ("SCREW_M6x20".to_string(), vec!["SCREW_M6x20:1".to_string()]));
        run(&mut s, "component.rename", json!({"component": comp, "name": "SCREW_M8x20"}));
        assert_eq!(names_of(&s, comp), ("SCREW_M8x20".to_string(), vec!["SCREW_M8x20:1".to_string()]));
    }

    /// #24143: a default-named part renames its `<name>:<k>` placements with it, and a later rename follows.
    #[test]
    fn resize_renames_the_placements_of_a_default_named_part() {
        let mut s = Session::default();
        let comp = screw(&mut s, json!({}));
        run(&mut s, "occurrence.copy", json!({"component": comp, "translate": [40, 0, 0]}));
        let (old, before) = names_of(&s, comp);
        assert_eq!(before, vec![format!("{old}:1"), format!("{old}:2")]);
        let undo = s.undo.len();
        let r = run(&mut s, "parts.resize", json!({"component": comp, "size": "M8"}));
        assert_eq!(s.undo.len(), undo + 1);
        let new = r["name"].as_str().unwrap().to_string();
        assert_ne!(new, old);
        assert_eq!(names_of(&s, comp), (new.clone(), vec![format!("{new}:1"), format!("{new}:2")]));
        run(&mut s, "component.rename", json!({"component": comp, "name": "MY_BOLT"}));
        assert_eq!(names_of(&s, comp), ("MY_BOLT".to_string(), vec!["MY_BOLT:1".to_string(), "MY_BOLT:2".to_string()]));
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(names_of(&s, comp), (old.clone(), vec![format!("{old}:1"), format!("{old}:2")]));
    }

    /// A Paste New copy's name is the library's with a number: it follows the size and keeps the
    /// number, or takes the next free one. A name somebody typed stays (#36033).
    #[test]
    fn resizing_a_pasted_copy_renames_it_with_its_number() {
        let mut s = Session::default();
        let bolt = |size: &str, length: u32| json!({"family": "hex_bolt", "size": size, "length": length});
        let id = |r: &Value| r["component"].as_u64().unwrap();
        let first = id(&run(&mut s, "parts.insert", bolt("M8", 25)));
        let copy = id(&run(&mut s, "component.paste_new", json!({"component": first, "translate": [40, 0, 0]})));
        let old = names_of(&s, copy);
        assert_eq!(old, ("Hex Bolt M8x25 (2)".to_string(), vec!["Hex Bolt M8x25 (2):1".to_string()]));

        let r = run(&mut s, "parts.resize", json!({"component": copy, "size": "M6", "length": 35}));
        assert_eq!(r["name"], "Hex Bolt M6x35 (2)");
        assert_eq!(names_of(&s, copy), ("Hex Bolt M6x35 (2)".to_string(), vec!["Hex Bolt M6x35 (2):1".to_string()]));
        assert_eq!(names_of(&s, first).0, "Hex Bolt M8x25");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(names_of(&s, copy), old, "one undo");

        // Another component has the number at the new size: the next free one.
        let small = id(&run(&mut s, "parts.insert", bolt("M6", 35)));
        let taken = id(&run(&mut s, "component.paste_new", json!({"component": small, "translate": [80, 0, 0]})));
        assert_eq!(names_of(&s, taken).0, "Hex Bolt M6x35 (2)");
        let r = run(&mut s, "parts.resize", json!({"component": copy, "size": "M6", "length": 35}));
        assert_eq!(r["name"], "Hex Bolt M6x35 (3)");
        // A change that is no change of size keeps the number it has.
        let r = run(&mut s, "parts.resize", json!({"component": copy, "thread": "modeled"}));
        assert_eq!(r["name"], "Hex Bolt M6x35 (3)");

        // A copy of a copy, and names nobody but the user gives.
        for (name, after) in [
            ("Hex Bolt M6x35 (3)(2)", "Hex Bolt M8x25 (3)(2)"),
            ("Hex Bolt M6x35 (custom)", "Hex Bolt M6x35 (custom)"),
            ("Hex Bolt M6x35 (2) left", "Hex Bolt M6x35 (2) left"),
            ("Hex Bolt M6x350", "Hex Bolt M6x350"),
            ("Hex Bolt M6x35 (02)", "Hex Bolt M6x35 (02)"),
            ("Hex Bolt M6x35(2)", "Hex Bolt M6x35(2)"),
            ("Hinge bolt (2)", "Hinge bolt (2)"),
        ] {
            run(&mut s, "component.rename", json!({"component": copy, "name": name}));
            let r = run(&mut s, "parts.resize", json!({"component": copy, "size": "M8", "length": 25}));
            assert_eq!(r["name"], after, "{name}");
            assert_eq!(names_of(&s, copy), (after.to_string(), vec![format!("{after}:1")]));
            run(&mut s, "edit.undo", json!({}));
        }
    }

    /// The copy keeps the grade the library put in its name, and what names its placement follows.
    #[test]
    fn resizing_a_graded_copy_keeps_the_grade_and_a_combine_naming_it() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [-10, -10, 0]}));
        let first = screw(&mut s, json!({"point": [0, 0, 10], "grade": "A2"}));
        let copy = run(&mut s, "component.paste_new", json!({"component": first, "translate": [100, 0, 0]}))["component"].as_u64().unwrap();
        run(&mut s, "occurrence.copy", json!({"component": copy, "translate": [100, 0, 0]}));
        let (first_name, _) = names_of(&s, first);
        let (old, _) = names_of(&s, copy);
        assert_eq!(old, format!("{first_name} (2)"));
        let body = s.model.state().bodies.iter().find(|b| s.doc.model_body_component(b) == copy).unwrap().name.clone();
        let tool = format!("{body} ({old}:2)");
        let r = run(&mut s, "solid.combine", json!({"target": "Body1", "tools": [tool], "operation": "cut", "keep_tools": true}));
        let combine = r["feature"].as_u64().unwrap();
        let r = run(&mut s, "parts.resize", json!({"component": copy, "size": "M8"}));
        let new = first_name.replace("M6", "M8") + " (2)";
        assert_eq!(r["name"], new);
        assert!(new.ends_with("A2 (2)"), "{new}");
        assert!(s.model.result(combine).unwrap().error.is_none());
        let tools = s.doc.features.iter().find_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::Combine { tools, .. } => Some(tools.iter().map(|t| t.0.clone()).collect::<Vec<_>>()),
            _ => None,
        });
        assert_eq!(tools, Some(vec![format!("{body} ({new}:2)")]));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(names_of(&s, copy), (old.clone(), vec![format!("{old}:1"), format!("{old}:2")]), "one undo");

        // A copy of the copy has a number of its own behind the first one.
        let again = run(&mut s, "component.paste_new", json!({"component": copy, "translate": [0, 100, 0]}))["component"].as_u64().unwrap();
        assert_eq!(names_of(&s, again).0, format!("{first_name} (2)(2)"));
        let r = run(&mut s, "parts.resize", json!({"component": again, "size": "M8"}));
        assert_eq!(r["name"], first_name.replace("M6", "M8") + " (2)(2)");
    }

    #[test]
    fn resize_leaves_a_hand_named_placement_alone() {
        let mut s = Session::default();
        let comp = screw(&mut s, json!({}));
        run(&mut s, "occurrence.copy", json!({"component": comp, "translate": [40, 0, 0]}));
        let (old, _) = names_of(&s, comp);
        let kept = s.doc.occurrences.iter().position(|o| o.component == comp).unwrap();
        s.doc_mut().occurrences[kept].name = "Left screw".to_string();
        let r = run(&mut s, "parts.resize", json!({"component": comp, "size": "M8"}));
        let new = r["name"].as_str().unwrap().to_string();
        assert_ne!(new, old);
        assert_eq!(names_of(&s, comp), (new.clone(), vec!["Left screw".to_string(), format!("{new}:2")]));
    }

    /// #24143: a combine tool naming a placement (`Body2 (Old:2)`) follows the placement's rename, so the
    /// resize still rebuilds.
    #[test]
    fn resize_keeps_a_combine_tool_naming_a_renamed_placement() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [-10, -10, 0]}));
        let comp = screw(&mut s, json!({"point": [0, 0, 10]}));
        run(&mut s, "occurrence.copy", json!({"component": comp, "translate": [100, 0, 0]}));
        let (old, _) = names_of(&s, comp);
        let r =
            run(&mut s, "solid.combine", json!({"target": "Body1", "tools": [format!("Body2 ({old}:2)")], "operation": "cut", "keep_tools": true}));
        let combine = r["feature"].as_u64().unwrap();
        let r = run(&mut s, "parts.resize", json!({"component": comp, "size": "M8"}));
        let new = r["name"].as_str().unwrap().to_string();
        assert_ne!(new, old);
        assert!(s.model.result(combine).unwrap().error.is_none());
        let tools = s.doc.features.iter().find_map(|f| match &f.kind {
            solidcraft_doc::FeatureKind::Combine { tools, .. } => Some(tools.iter().map(|t| t.0.clone()).collect::<Vec<_>>()),
            _ => None,
        });
        assert_eq!(tools, Some(vec![format!("Body2 ({new}:2)")]));
    }

    /// A renamed placement never takes the name of another component's placement.
    #[test]
    fn resize_does_not_rename_a_placement_onto_another_components_name() {
        let mut s = Session::default();
        let a = screw(&mut s, json!({}));
        let b = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M8", "length": 20}))["component"].as_u64().unwrap();
        let (b_name, b_occ) = names_of(&s, b);
        assert_eq!(b_occ, vec![format!("{b_name}:1")]);
        let r = run(&mut s, "parts.resize", json!({"component": a, "size": "M8"}));
        assert_eq!(r["name"].as_str().unwrap(), b_name);
        let (_, a_occ) = names_of(&s, a);
        assert_eq!(a_occ.len(), 1);
        assert_ne!(a_occ[0], format!("{b_name}:1"));
        assert!(a_occ[0].starts_with(&format!("{b_name}:")));
        assert_eq!(names_of(&s, b).1, b_occ);
    }

    /// A 40 x 30 plate from z0, `t` thick, as its own body, with a Ø6.4 hole through it at (20, 15).
    fn clamped_plate(s: &mut Session, name: &str, z0: f64, t: f64) {
        run(s, "solid.box", json!({"length": 40, "width": 30, "height": t, "corner": [0, 0, z0], "operation": "new", "body_name": name}));
        run(s, "solid.hole", json!({"position": [20, 15, z0 + t], "diameter": 6.4, "depth": t}));
    }

    /// A 5 mm plate on a 20 mm block with a tapped M6 hole `depth` deep, the plate's hole over it.
    fn plate_on_tapped_block(s: &mut Session, depth: f64) {
        run(s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "operation": "new", "body_name": "Block"}));
        run(s, "solid.hole", json!({"position": [20, 15, 20], "thread": "M6", "depth": depth}));
        clamped_plate(s, "Plate", 20.0, 5.0);
    }

    fn placed_length(s: &Session, r: &Value) -> Option<f64> {
        s.doc.parts.get(&r["component"].as_u64().unwrap_or(0)).and_then(|p| p.length)
    }

    fn warnings(r: &Value) -> String {
        r["warnings"].as_array().map(|w| w.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" | ")).unwrap_or_default()
    }

    /// #24115: `auto_length` takes the shortest standard length that engages the tapped hole under
    /// a clamped plate by `min_engagement_d` diameters, and without it the length is the default.
    #[test]
    fn auto_length_engages_the_tapped_hole_under_a_plate() {
        // A fresh design for each screw: the plate and the 18 mm tapped hole under it.
        let screw = |extra: Value| {
            let mut s = Session::default();
            plate_on_tapped_block(&mut s, 18.0);
            let mut p = json!({"family": "socket_head_cap_screw", "size": "M6", "at": [23.2, 15, 25]});
            if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
                p.extend(extra.clone());
            }
            let r = run(&mut s, "parts.fastener", p);
            (placed_length(&s, &r), r)
        };
        // 5 mm of plate and 2 diameters (12 mm) of thread: 17 mm asks for the 20 mm screw.
        let (length, r) = screw(json!({"auto_length": true, "min_engagement_d": 2}));
        assert_eq!((length, r["length_mm"].as_f64()), (Some(20.0), Some(20.0)), "{r}");
        assert_eq!(warnings(&r), "", "{r}");
        // The default engagement of 1.5 diameters (14 mm) asks for 16 mm, as does the default length.
        assert_eq!(screw(json!({"auto_length": true})).0, Some(16.0));
        // A washer under the head is clamped too: 5 + 3 + 12 = 20 mm.
        assert_eq!(screw(json!({"auto_length": true, "min_engagement_d": 2, "washer_thickness_mm": 3})).0, Some(20.0));
        // Sunk 10 mm, past the plate into the thread: 9 mm engage from where the screw starts, not from the plate (#31199).
        assert_eq!(screw(json!({"auto_length": true, "offset": -10})).0, Some(10.0));
        // Without it, and with an explicit length, nothing changes.
        let (length, r) = screw(json!({"min_engagement_d": 3}));
        assert_eq!((length, r.get("length_mm"), r.get("warnings")), (Some(16.0), None, None), "{r}");
        let (length, r) = screw(json!({"auto_length": true, "length": 12}));
        assert_eq!((length, r.get("length_mm")), (Some(12.0), None), "{r}");
        assert!(warnings(&r).contains("`length` is given"), "{r}");
        let mut s = Session::default();
        assert!(s.execute("parts.fastener", &json!({"family": "socket_head_cap_screw", "size": "M6", "auto_length": 1})).is_err());
        assert!(
            s.execute("parts.fastener", &json!({"family": "socket_head_cap_screw", "size": "M6", "auto_length": true, "min_engagement_d": 0}))
                .is_err()
        );
        // Read only with `auto_length`: a call without it behaves as before.
        assert!(s.execute("parts.fastener", &json!({"family": "socket_head_cap_screw", "size": "M6", "min_engagement_d": 0})).is_ok());
    }

    /// #24115: a blind hole's floor stops the length: the longest that fits, with a warning that it
    /// engages less than asked, or the default when not even a plate's grip fits.
    #[test]
    fn auto_length_stops_at_a_blind_hole_floor_and_says_so() {
        let mut s = Session::default();
        plate_on_tapped_block(&mut s, 8.0);
        // 5 mm of plate and 8 mm of hole: a floor 13 mm from the seat, less two pitches (2 x 1 mm)
        // of bottoming clearance: 11 mm at most, where 1.5 diameters ask for 5 + 9 = 14 mm. The
        // longest standard length under 11 mm and over the 5 mm grip is 10.
        let r = run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M6", "at": [23.2, 15, 25], "auto_length": true}));
        assert_eq!(placed_length(&s, &r), Some(10.0), "{r}");
        assert!(warnings(&r).contains("blind hole's floor"), "{r}");
    }

    /// #24115: a drilled hole's cone leaves empty space past its wall, which is still a floor: with
    /// 10 mm of hole under 5 mm of plate (a floor 15 mm from the seat, 13 mm with the clearance) the
    /// length stops at 12 (the default engagement asks for 14 mm), where a hole read as open would
    /// have taken 16.
    #[test]
    fn auto_length_sees_a_drill_point_as_a_floor() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "operation": "new", "body_name": "Block"}));
        run(&mut s, "solid.hole", json!({"position": [20, 15, 20], "diameter": 5, "depth": 10, "type": "drilled", "tip_angle": "118 deg"}));
        clamped_plate(&mut s, "Plate", 20.0, 5.0);
        let r = run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M6", "at": [23.2, 15, 25], "auto_length": true}));
        assert_eq!(placed_length(&s, &r), Some(12.0), "{r}");
        assert!(warnings(&r).contains("blind hole's floor"), "{r}");
    }

    /// #24115: a floor thinner than the bore is still a floor. The tapped hole is 18 mm deep in a
    /// 20 mm block (a 2 mm floor) under 5 mm of plate; 3 diameters of thread ask for 5 + 18 = 23 mm.
    /// The floor is 23 mm from the seat, 21 mm less two 1 mm pitches: the longest standard length
    /// under 21 mm is 20.
    #[test]
    fn auto_length_sees_a_thin_floor() {
        let mut s = Session::default();
        plate_on_tapped_block(&mut s, 18.0);
        let r = run(
            &mut s,
            "parts.fastener",
            json!({"family": "socket_head_cap_screw", "size": "M6", "at": [23.2, 15, 25], "auto_length": true, "min_engagement_d": 3}),
        );
        assert_eq!(placed_length(&s, &r), Some(20.0), "{r}");
        assert!(warnings(&r).contains("blind hole's floor"), "{r}");
    }

    /// #24115: a plate with a through hole resting on a block with none ends on the block: the
    /// block is the floor, so no length is sized into it (no thread, so the default stays and the
    /// reply says why).
    #[test]
    fn auto_length_does_not_size_a_screw_into_a_solid_block() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 20, "corner": [0, 0, 0], "operation": "new", "body_name": "Block"}));
        clamped_plate(&mut s, "Plate", 20.0, 5.0);
        let r = run(
            &mut s,
            "parts.fastener",
            json!({"family": "socket_head_cap_screw", "size": "M6", "at": [23.2, 15, 25], "auto_length": true, "through_bolt": true}),
        );
        assert_eq!((placed_length(&s, &r), r.get("length_mm")), (Some(16.0), None), "{r}");
        assert!(warnings(&r).contains("blind hole"), "{r}");
    }

    /// #24115: through two plates with no thread, the screw is sized for a nut (5.2 mm for an M6)
    /// and two pitches (2 mm), and washers add to the grip; without `through_bolt` the length stays
    /// the default and the reply says why.
    #[test]
    fn auto_length_clears_a_nut_through_a_stack() {
        let screw = |through_bolt: bool, washer: f64| {
            let mut s = Session::default();
            clamped_plate(&mut s, "Bottom", 0.0, 5.0);
            clamped_plate(&mut s, "Top", 5.0, 5.0);
            let p = json!({"family": "socket_head_cap_screw", "size": "M6", "at": [23.2, 15, 10], "auto_length": true, "through_bolt": through_bolt, "washer_thickness_mm": washer});
            let r = run(&mut s, "parts.fastener", p);
            (placed_length(&s, &r), r)
        };
        // 10 + 5.2 + 2 = 17.2 mm: the 20 mm screw.
        assert_eq!(screw(true, 0.0).0, Some(20.0));
        // 10 + 3 + 5.2 + 2 = 20.2 mm: the 25 mm screw.
        let (length, r) = screw(true, 3.0);
        assert_eq!((length, r["length_mm"].as_f64()), (Some(25.0), Some(25.0)), "{r}");
        let (length, r) = screw(false, 0.0);
        assert_eq!((length, r.get("length_mm")), (Some(16.0), None), "{r}");
        assert!(warnings(&r).contains("through_bolt"), "{r}");
    }

    /// A hole a keyway interrupts, or one that breaks out of the plate's edge but keeps more than
    /// half a turn of wall and 0.1 rad more, is a bore its fastener is sized through: 10 + 5.2 +
    /// 2 = 17.2 mm, the 20 mm screw. A half hole on the edge is a notch, not a bore: no stack, and
    /// the length stays the default with the reason.
    #[test]
    fn auto_length_sizes_through_a_keyway_hole_and_an_edge_breakout_but_not_a_notch() {
        // Ø6.4 through a 40 x 30 x 10 plate at (x, 15); a keyway 2 wide along +y when asked.
        let screw = |x: f64, keyway: bool| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "Plate"}));
            run(
                &mut s,
                "solid.cylinder",
                json!({"radius": 3.2, "height": 12, "base": [x, 15, -1], "axis": "Z", "operation": "cut", "targets": ["Plate"]}),
            );
            if keyway {
                run(
                    &mut s,
                    "solid.box",
                    json!({"corner": [x - 1.0, 15, -1], "length": 2, "width": 5, "height": 12, "operation": "cut", "targets": ["Plate"]}),
                );
            }
            let p = json!({"family": "socket_head_cap_screw", "size": "M6", "at": [x + 3.2, 15, 10], "auto_length": true, "through_bolt": true});
            let r = run(&mut s, "parts.fastener", p);
            (placed_length(&s, &r), r)
        };
        assert_eq!(screw(20.0, true).0, Some(20.0), "keyway");
        // At x = 1.6 the edge cuts the wall where cos = -1/2: 240 degrees of wall are left.
        assert_eq!(screw(1.6, false).0, Some(20.0), "edge breakout");
        let (length, r) = screw(0.0, false);
        assert_eq!((length, r.get("length_mm")), (Some(16.0), None), "notch: {r}");
        assert!(warnings(&r).contains("no hole stack"), "{r}");
    }

    /// #24091: a fastener placed on a hole (including a split two-half-cylinder bore) inside an
    /// inner component whose bounding box is enclosed by an earlier hollow frame attaches to the
    /// inner component rather than the enclosing frame.
    #[test]
    fn fastener_in_enclosing_frame_and_split_bore_attaches_to_inner_part() {
        let mut s = Session::default();
        // Earlier root body whose AABB [0..100, 0..100, 0..60] completely encloses the inner part.
        run(&mut s, "solid.box", json!({"length": 100, "width": 100, "height": 60, "body_name": "Frame"}));
        run(&mut s, "solid.box", json!({"corner": [10, 10, 10], "length": 80, "width": 80, "height": 60, "body_name": "Cavity"}));
        run(&mut s, "solid.combine", json!({"target": "Frame", "tools": ["Cavity"], "operation": "cut"}));

        // Inner component inside the frame cavity with a through-bore split into two 180-degree halves.
        let inner = run(&mut s, "component.create", json!({"name": "SplitBorePart", "grounded": true}));
        let inner_occ = inner["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"corner": [30, 30, 20], "length": 40, "width": 40, "height": 10, "body_name": "Housing"}));
        run(&mut s, "solid.hole", json!({"position": [50, 50, 30], "diameter": 6.4}));
        run(
            &mut s,
            "solid.split_face",
            json!({"body": "Housing", "faces": [[53.2, 50, 25]], "plane": {"origin": [50, 50, 25], "normal": [1, 0, 0]}}),
        );
        run(&mut s, "component.activate", json!({"component": 0}));

        let st = s.model.state();
        let housing = &st.body("Housing").unwrap().body;
        let cyl_faces = (0..housing.face_count())
            .filter(|&f| matches!(solidcraft_kernel::face_surface(housing, f), Some(solidcraft_kernel::FaceSurface::Cylinder { .. })))
            .count();
        assert!(cyl_faces >= 2, "bore should be split into half-cylinder faces, got {cyl_faces}");
        drop(st);

        // Exact surface distance in placement_at must pick the inner housing, not the enclosing frame.
        assert_eq!(super::super::joints::placement_at(&s, Vec3::new(53.2, 50.0, 28.0)), Some(vec![inner_occ]));

        // Seating on either half-cylinder wall succeeds and joins to the inner component.
        for pick in [[53.2, 50.0, 28.0], [46.8, 50.0, 28.0]] {
            let r = run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 16, "at": pick}));
            let jid = r["joint"].as_u64().unwrap();
            let j = s.doc.assembly.joints.iter().find(|j| j.id == jid).unwrap();
            assert_eq!(j.a.occurrence, inner_occ, "joint must attach to inner component for pick {pick:?}");
            assert_eq!(r["directions"], json!([[0.0, 0.0, 1.0]]), "{r}");
            let (lo, hi) = bbox(&s, "SHCS M6x16");
            assert!((hi.z - 36.0).abs() < 1e-6 && (lo.z - 14.0).abs() < 1e-6, "{pick:?}: {lo:?} {hi:?}");
            assert!(((lo.x + hi.x) / 2.0 - 50.0).abs() < 1e-6 && ((lo.y + hi.y) / 2.0 - 50.0).abs() < 1e-6, "{pick:?}: {lo:?} {hi:?}");
            run(&mut s, "edit.undo", json!({}));
        }
    }

    /// #24091: placing a fastener on a hole in the second copy of a nested repeated sub-assembly
    /// (`path.len() > 1`) carries the full occurrence path into `joint.create` and seats the screw
    /// at the second copy rather than failing or jumping to the first copy.
    #[test]
    fn fastener_in_repeated_nested_subassembly_attaches_to_second_instance() {
        let mut s = Session::default();
        let sub = run(&mut s, "component.create", json!({"name": "SubAsm", "grounded": true}));
        let sub_comp = sub["component"].as_u64().unwrap();
        let child = run(&mut s, "component.create", json!({"name": "BrakeBlock", "parent": sub_comp, "grounded": true}));
        let child_occ = child["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"length": 40, "width": 30, "height": 10, "body_name": "Block"}));
        run(&mut s, "solid.hole", json!({"position": [20, 15, 10], "diameter": 6.4}));
        run(&mut s, "component.activate", json!({"component": 0}));

        let copy = run(&mut s, "occurrence.copy", json!({"component": sub_comp, "translate": [100, 0, 0]}));
        let sub_occ2 = copy["occurrence"].as_u64().unwrap();
        run(&mut s, "occurrence.ground", json!({"occurrence": sub_occ2, "grounded": true}));

        let (_, path) = super::hole_wall(&s, Vec3::new(123.2, 15.0, 10.0)).unwrap().expect("hole wall on second sub-assembly copy");
        assert_eq!(path, vec![sub_occ2, child_occ]);

        let r = run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 16, "at": [123.2, 15.0, 10.0]}));
        let jid = r["joint"].as_u64().unwrap();
        let j = s.doc.assembly.joints.iter().find(|j| j.id == jid).unwrap();
        assert_eq!(j.a.occurrence, sub_occ2, "joint anchor must be the second sub-assembly copy");
        assert_eq!(j.a.inside, vec![child_occ], "joint origin must preserve nested path inside second copy");
        let (lo, hi) = bbox(&s, "SHCS M6x16");
        assert!((hi.z - 16.0).abs() < 1e-6 && (lo.z + 6.0).abs() < 1e-6, "{lo:?} {hi:?}");
        assert!(((lo.x + hi.x) / 2.0 - 120.0).abs() < 1e-6 && ((lo.y + hi.y) / 2.0 - 15.0).abs() < 1e-6, "{lo:?} {hi:?}");
    }

    /// #24091: picking directly on a tilted (45-degree) or thin (<0.2 mm) cylindrical hole wall
    /// seats the fastener concentrically on the hole without relying on cardinal axis probes.
    #[test]
    fn fastener_seats_on_tilted_and_thin_hole_walls() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [-20, -15, 0], "length": 40, "width": 30, "height": 10, "body_name": "AngledPlate"}));
        run(&mut s, "solid.hole", json!({"position": [0, 0, 10], "diameter": 6.4}));
        run(&mut s, "solid.move", json!({"bodies": ["AngledPlate"], "origin": [0, 0, 0], "axis": [0, 1, 0], "angle": "45 deg"}));

        let s45 = std::f64::consts::FRAC_1_SQRT_2;
        let pick = [8.0 * s45, 3.2, 8.0 * s45];
        let (wall, path) = super::hole_wall(&s, Vec3::new(pick[0], pick[1], pick[2])).unwrap().expect("tilted cylindrical wall hit");
        assert!(path.is_empty(), "{path:?}");
        assert!((wall.radius - 3.2).abs() < 1e-3, "{wall:?}");

        let r = run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 16, "at": pick}));
        assert!(r["joint"].is_number(), "{r}");
        let dir = vec3(&r["directions"][0]).unwrap();
        assert!(dir.dist(Vec3::new(s45, 0.0, s45)) < 1e-6, "head must align with the 45-degree bore axis: {r}");
        let occ = r["occurrence"].as_u64().unwrap();
        let m = solidcraft_doc::joints::occurrence_world(&s.doc, occ);
        let seat = Vec3::new(m[3][0], m[3][1], m[3][2]);
        assert!(seat.dist(Vec3::new(10.0 * s45, 0.0, 10.0 * s45)) < 1e-5, "screw must seat at tilted rim centre: {seat:?}");

        // Thin wall (<0.2 mm) where all cardinal step probes overshoot the plate thickness.
        let mut thin = Session::default();
        run(&mut thin, "solid.box", json!({"length": 20, "width": 20, "height": 0.15, "body_name": "Shim"}));
        run(&mut thin, "solid.hole", json!({"position": [10, 10, 0.15], "diameter": 3.4}));
        let r = run(&mut thin, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M3", "length": 6, "at": [11.7, 10.0, 0.1]}));
        assert!(r["joint"].is_number(), "{r}");
        assert_eq!(r["directions"], json!([[0.0, 0.0, 1.0]]), "{r}");
    }

    /// #27268: a B-rep bore inside the bounding box of an imported hollow mesh body accepts a
    /// display-mesh pick slightly off the exact cylinder, and `placement_at` scores the mesh by
    /// its surface distance rather than bounding-box distance.
    #[test]
    fn fastener_seats_on_bore_inside_imported_hollow_mesh_frame() {
        let mut frame = Session::default();
        run(
            &mut frame,
            "solid.box",
            json!({"corner": [-10, -10, 0], "length": 20, "width": 20, "height": 10.5, "operation": "new", "body_name": "Frame"}),
        );
        run(
            &mut frame,
            "solid.box",
            json!({"corner": [-7, -7, -1], "length": 14, "width": 14, "height": 13, "operation": "cut", "targets": ["Frame"]}),
        );
        let stl_dir = tempfile::tempdir().unwrap();
        let stl_path = stl_dir.path().join("frame.stl");
        run(&mut frame, "file.export", json!({"path": stl_path.to_str().unwrap()}));

        let mut s = Session::default();
        run(&mut s, "file.insert_mesh", json!({"path": stl_path.to_str().unwrap(), "name": "Imported frame"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let plate = run(&mut s, "component.create", json!({"name": "Bore plate", "grounded": true}));
        let plate_occ = plate["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"corner": [-6, -6, 0], "length": 12, "width": 12, "height": 10.5, "operation": "new", "body_name": "Plate"}));
        run(
            &mut s,
            "solid.cylinder",
            json!({"radius": 2.1, "height": 12, "base": [0, 0, -1], "axis": "Z", "operation": "cut", "targets": ["Plate"]}),
        );
        run(&mut s, "component.activate", json!({"component": 0}));

        // Point on the display-mesh chord (~0.005 mm inside the R2.1 bore), well inside the mesh
        // frame's bounding box but ~4.9 mm away from its cavity walls.
        let chord_pick = Vec3::new(2.094, -0.07, 5.25);
        assert_eq!(super::super::joints::placement_at(&s, chord_pick), Some(vec![plate_occ]));
        // A point inside the mesh frame's solid wall still resolves to the frame occurrence.
        assert_ne!(super::super::joints::placement_at(&s, Vec3::new(8.5, 0.0, 5.25)), Some(vec![plate_occ]));

        let r = run(&mut s, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M2", "length": 10, "at": [2.094, -0.07, 5.25]}));
        let jid = r["joint"].as_u64().unwrap();
        let j = s.doc.assembly.joints.iter().find(|j| j.id == jid).unwrap();
        assert_eq!(j.a.occurrence, plate_occ, "joint must attach to the B-rep bore plate, not the mesh frame");
        let (lo, hi) = bbox(&s, "SHCS M2x10");
        assert!(((lo.x + hi.x) / 2.0).abs() < 1e-5 && ((lo.y + hi.y) / 2.0).abs() < 1e-5, "{lo:?} {hi:?}");
    }

    #[cfg(feature = "solidcore")]
    /// #27268: coordinate-only `at` refuses points equidistant from two close or intersecting
    /// bores, while structured `picks` resolve each bore deterministically and still allow flat
    /// face picks.
    #[test]
    fn fastener_refuses_ambiguous_at_and_resolves_structured_picks() {
        // Two close bores (0.006 mm web): [0, 0, 4] is 0.003 mm from both bore walls.
        let mut close = Session::default();
        run(&mut close, "component.create", json!({"name": "Plate component", "grounded": true}));
        run(
            &mut close,
            "solid.box",
            json!({"corner": [-6, -6, 0], "length": 12, "width": 12, "height": 6, "operation": "new", "body_name": "Plate"}),
        );
        run(
            &mut close,
            "solid.cylinder",
            json!({"radius": 1.1, "height": 8, "base": [-1.103, 0, -1], "axis": "Z", "operation": "cut", "targets": ["Plate"]}),
        );
        run(
            &mut close,
            "solid.cylinder",
            json!({"radius": 1.1, "height": 8, "base": [1.103, 0, -1], "axis": "Z", "operation": "cut", "targets": ["Plate"]}),
        );
        run(&mut close, "component.activate", json!({"component": 0}));
        let err = close
            .execute("parts.fastener", &json!({"family": "socket_head_cap_screw", "size": "M2", "length": 10, "at": [0, 0, 4]}))
            .unwrap_err()
            .to_string();
        assert!(err.contains("ambiguous"), "expected ambiguous error, got: {err}");

        // Two intersecting bores: [0, 0.754983443527075, 3] lies on their shared seam.
        let mut overlap = Session::default();
        run(&mut overlap, "component.create", json!({"name": "Plate component", "grounded": true}));
        run(
            &mut overlap,
            "solid.box",
            json!({"corner": [-6, -6, 0], "length": 12, "width": 12, "height": 6, "operation": "new", "body_name": "Plate"}),
        );
        run(
            &mut overlap,
            "solid.cylinder",
            json!({"radius": 1.1, "height": 8, "base": [-0.8, 0, -1], "axis": "Z", "operation": "cut", "targets": ["Plate"]}),
        );
        run(
            &mut overlap,
            "solid.cylinder",
            json!({"radius": 1.1, "height": 8, "base": [0.8, 0, -1], "axis": "Z", "operation": "cut", "targets": ["Plate"]}),
        );
        run(&mut overlap, "component.activate", json!({"component": 0}));
        let seam = [0.0, 0.754983443527075, 3.0];
        let err = overlap
            .execute("parts.fastener", &json!({"family": "socket_head_cap_screw", "size": "M2", "length": 10, "at": seam}))
            .unwrap_err()
            .to_string();
        assert!(err.contains("ambiguous"), "expected ambiguous seam error, got: {err}");

        // Structured `picks` on the same seam coordinates select whichever bore face was picked.
        let world = overlap.world_state().unwrap();
        let body = world.bodies.iter().find(|b| b.name.ends_with("Plate")).unwrap();
        let body_name = body.name.clone();
        let mut left_face = None;
        let mut right_face = None;
        let mut top_face = None;
        for f in 0..body.body.face_count() {
            match solidcraft_kernel::face_surface(&body.body, f) {
                Some(solidcraft_kernel::FaceSurface::Cylinder { origin, .. }) if origin.x < 0.0 => left_face = Some(f),
                Some(solidcraft_kernel::FaceSurface::Cylinder { origin, .. }) if origin.x > 0.0 => right_face = Some(f),
                Some(solidcraft_kernel::FaceSurface::Plane { normal, point }) if normal.z > 0.9 && (point.z - 6.0).abs() < 1e-6 => {
                    top_face = Some(f);
                }
                _ => {}
            }
        }
        let (left_face, right_face, top_face) = (left_face.unwrap(), right_face.unwrap(), top_face.unwrap());
        drop(world);

        for (face, want_x) in [(left_face, -0.8), (right_face, 0.8)] {
            let pick = json!({"type": "face", "body": body_name, "index": face, "point": seam});
            let r = run(&mut overlap, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M2", "length": 10, "picks": [pick]}));
            assert!(r["joint"].is_number(), "{r}");
            let (lo, hi) = bbox(&overlap, "SHCS M2x10");
            assert!(((lo.x + hi.x) / 2.0 - want_x).abs() < 1e-5, "face {face}: {lo:?} {hi:?}");
            run(&mut overlap, "edit.undo", json!({}));
        }

        // Structured `picks` also seats on a flat face, head out of the face.
        let flat = json!({"type": "face", "body": body_name, "index": top_face, "point": [-4.0, -4.0, 6.0]});
        let r = run(&mut overlap, "parts.fastener", json!({"family": "socket_head_cap_screw", "size": "M2", "length": 10, "picks": [flat]}));
        assert_eq!(r["directions"], json!([[0.0, 0.0, 1.0]]), "{r}");
        let (lo, hi) = bbox(&overlap, "SHCS M2x10");
        assert!(((lo.x + hi.x) / 2.0 + 4.0).abs() < 1e-5 && ((lo.y + hi.y) / 2.0 + 4.0).abs() < 1e-5 && (hi.z - 8.0).abs() < 1e-5, "{lo:?} {hi:?}");

        // Passing both `at` and `picks` is refused cleanly.
        assert!(
            overlap
                .execute(
                    "parts.fastener",
                    &json!({"family": "socket_head_cap_screw", "size": "M2", "length": 10, "at": [-4.0, -4.0, 6.0], "picks": [flat]}),
                )
                .is_err()
        );

        // Structured `picks` on an exterior cylinder (shaft) face and its rim edge still seat
        // shaft-mounted parts, while `parts.seats` keeps rejecting exterior cylinders.
        let mut shaft = Session::default();
        run(&mut shaft, "solid.cylinder", json!({"radius": 3.0, "height": 12.0, "base": [0, 0, 0], "axis": "Z", "body_name": "Shaft"}));
        let world = shaft.world_state().unwrap();
        let sb = world.body("Shaft").unwrap();
        let cyl_face = (0..sb.body.face_count())
            .find(|&f| matches!(solidcraft_kernel::face_surface(&sb.body, f), Some(solidcraft_kernel::FaceSurface::Cylinder { .. })))
            .unwrap();
        let rim_edge = solidcraft_kernel::face_edge_indices(&sb.body, cyl_face)
            .into_iter()
            .find(|&e| solidcraft_kernel::edge_circle(&sb.body, e).is_some_and(|c| (c.center.z - 12.0).abs() < 1e-6))
            .unwrap();
        drop(world);
        for pick in [
            json!({"type": "face", "body": "Shaft", "index": cyl_face, "point": [3.0, 0.0, 9.0]}),
            json!({"type": "edge", "body": "Shaft", "index": rim_edge, "point": [3.0, 0.0, 12.0]}),
        ] {
            let r = run(&mut shaft, "parts.fastener", json!({"family": "washer", "size": "M6", "picks": [pick]}));
            assert!(r["joint"].is_number(), "{r}");
            let (lo, hi) = bbox(&shaft, "Washer M6");
            assert!(((lo.x + hi.x) / 2.0).abs() < 1e-5 && ((lo.y + hi.y) / 2.0).abs() < 1e-5, "{lo:?} {hi:?}");
            run(&mut shaft, "edit.undo", json!({}));
        }

        // Structured `picks` on a straight box edge fall back deterministically to an incident
        // planar face instead of failing.
        let mut block = Session::default();
        run(&mut block, "solid.box", json!({"corner": [0, 0, 0], "length": 10, "width": 10, "height": 6, "body_name": "Block"}));
        let world = block.world_state().unwrap();
        let bb = world.body("Block").unwrap();
        let straight_edge = (0..bb.body.edge_count())
            .find(|&e| {
                solidcraft_kernel::edge_circle(&bb.body, e).is_none()
                    && bb.body.record().edges.get(e).is_some_and(|edge| {
                        edge.uses.iter().all(|u| bb.body.point_lies_on_face(u.face as usize, Vec3::new(5.0, 0.0, 6.0), 1e-3).ok().flatten().is_some())
                    })
            })
            .unwrap();
        drop(world);
        let r = run(
            &mut block,
            "parts.fastener",
            json!({"family": "socket_head_cap_screw", "size": "M2", "length": 8, "picks": [{"type": "edge", "body": "Block", "index": straight_edge, "point": [5.0, 0.0, 6.0]}]}),
        );
        assert!(r["joint"].is_number(), "{r}");
    }

    /// #29955: a part's sketch is evaluated once, when it is finished, not after every command
    /// that draws it. The part, the rest of the design and the reply come out the same.
    mod drawing_a_part {
        use super::super::{EACH_EVALUATES, insert, resize};
        use super::*;

        type Command = fn(&mut Session, &Value) -> crate::Result<Value>;

        /// `command` on a scratch session of `s`, as it runs, with the design evaluated after
        /// every drawing command (as before) and then once per sketch: the same reply, design
        /// and bodies. Returns the session and how many evaluations it saved.
        fn same_part(s: &Session, command: Command, p: &Value) -> (Session, usize) {
            let (_nested, _) = crate::frames::Nested::enter("parts.insert");
            let [(old, was), (new, now)] = [true, false].map(|each| {
                let mut c = s.scratch();
                EACH_EVALUATES.set(each);
                let reply = command(&mut c, p).unwrap_or_else(|e| panic!("{p}: {e}"));
                EACH_EVALUATES.set(false);
                (c, reply)
            });
            let bodies = |s: &Session| -> Vec<_> { s.model.state().bodies.iter().map(|b| (b.name.clone(), b.mesh().bounds())).collect() };
            assert_eq!((now, bodies(&new)), (was, bodies(&old)), "{p}");
            assert!(new.doc.to_json() == old.doc.to_json(), "{p}: another design");
            assert!(!new.sketch_finish_pending && new.leaves_evaluation.is_empty(), "{p}");
            let saved = old.evaluations - new.evaluations;
            (new, saved)
        }

        /// Beside a driven dimension a feature follows, a four-bar whose loop is solved, and a
        /// screw already seated, which is resized under a later feature.
        #[test]
        fn evaluates_the_design_once_per_sketch() {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [200, 0], "p1": [230, 40]}));
            run(&mut s, "sketch.dimension", json!({"entities": ["p1", "p3"], "driven": true, "name": "diag"}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"distance": "diag / 2", "body_name": "Block"}));
            for (name, [x, y]) in [("Ground", [0, 0]), ("Crank", [0, 20]), ("Coupler", [23, 30]), ("Rocker", [46, 40])] {
                run(&mut s, "component.activate", json!({"component": "root"}));
                run(&mut s, "component.create", json!({"name": name, "grounded": name == "Ground"}));
                run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [x, y, -5]}));
            }
            for (a, b, [x, y]) in
                [("Ground", "Crank", [0, 0]), ("Crank", "Coupler", [0, 20]), ("Coupler", "Rocker", [46, 40]), ("Ground", "Rocker", [45, 0])]
            {
                let at = |part: &str| json!({"occurrence": part, "point": [x, y, 0], "z": [0, 0, 1]});
                run(&mut s, "joint.create", json!({"type": "revolute", "name": format!("{a} {b}"), "flip": true, "a": at(a), "b": at(b)}));
            }
            run(&mut s, "joint.drive", json!({"joint": "Ground Crank", "value": 37}));
            run(&mut s, "component.activate", json!({"component": "root"}));
            run(&mut s, "solid.box", json!({"corner": [100, 0, 0], "length": 40, "width": 30, "height": 10, "operation": "new"}));
            for x in [110, 130] {
                run(&mut s, "solid.hole", json!({"position": [x, 15, 10], "diameter": 6.4}));
            }
            let seated = run(&mut s, "parts.insert", json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "at": [113.2, 15, 10]}));
            run(&mut s, "solid.box", json!({"corner": [100, 50, 0], "length": 9, "width": 9, "height": 9, "operation": "new", "body_name": "Later"}));
            for (command, p) in [
                (insert as Command, json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "at": [133.2, 15, 10]})),
                (resize as Command, json!({"component": seated["component"], "size": "M5", "length": 25})),
            ] {
                // The head's outline (three lines, an arc) and the socket's hexagon: nine drawing
                // commands, two evaluations.
                assert_eq!(same_part(&s, command, &p).1, 7, "{p}");
            }
        }

        /// A part seated at several holes is evaluated once, when all its copies are placed and
        /// joined, not after each copy and each joint.
        #[test]
        fn seats_every_hole_and_evaluates_the_design_once() {
            let mut s = Session::default();
            // A plate that is free, on a hinge: each screw is joined to a part that can move.
            run(&mut s, "component.create", json!({"name": "Base", "grounded": true}));
            run(&mut s, "solid.box", json!({"corner": [0, 0, -5], "length": 5, "width": 5, "height": 5}));
            run(&mut s, "component.activate", json!({"component": "root"}));
            run(&mut s, "component.create", json!({"name": "Plate", "grounded": false}));
            run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 30, "height": 10}));
            for x in [20, 40, 60, 80] {
                run(&mut s, "solid.hole", json!({"position": [x, 15, 10], "diameter": 6.4}));
            }
            run(&mut s, "component.activate", json!({"component": "root"}));
            let at = |part: &str| json!({"occurrence": part, "point": [0, 0, 0], "z": [0, 0, 1]});
            run(&mut s, "joint.create", json!({"type": "revolute", "name": "Hinge", "flip": true, "a": at("Base"), "b": at("Plate")}));
            // With a position captured, a design is evaluated after every change of a placement.
            run(&mut s, "component.create", json!({"name": "Cover", "grounded": false}));
            run(&mut s, "solid.box", json!({"corner": [0, 0, 30], "length": 5, "width": 5, "height": 5}));
            run(&mut s, "component.activate", json!({"component": "root"}));
            run(&mut s, "occurrence.move", json!({"occurrence": "Cover:1", "translate": [0, 0, 50]}));
            run(&mut s, "component.capture_position", json!({}));
            assert!(s.doc.has_capture_position_timeline());
            let insert_at = |picks: Value| json!({"family": "socket_head_cap_screw", "size": "M6", "length": 20, "at": picks});
            let [one, four] = [1, 4].map(|n| {
                let picks: Vec<_> = [20., 40., 60., 80.].iter().take(n).map(|x| json!([x + 3.2, 15., 10.])).collect();
                let p = insert_at(json!(picks));
                let (_nested, _) = crate::frames::Nested::enter("parts.insert");
                let mut c = s.scratch();
                let before = c.evaluations;
                let reply = insert(&mut c, &p).unwrap();
                assert_eq!(reply["joints"].as_array().unwrap().len(), n, "{reply}");
                (c.evaluations - before, same_part(&s, insert, &p).1)
            });
            assert_eq!(one.0, four.0, "four holes evaluate the design as often as one");
            // Each further hole's copy and joint evaluated it, once each at least.
            assert!(four.1 >= one.1 + 6, "{one:?} {four:?}");
        }

        /// Every family, inserted and resized. What a drawing command reads of the evaluated model
        /// (the driven dimensions' values) reaches only dimensions, patterns and placed points,
        /// and no outline has any.
        #[test]
        fn draws_every_family_the_same() {
            let all = run(&mut Session::default(), "parts.library", json!({}));
            for (family, sizes) in all["families"].as_array().unwrap().iter().map(|f| (&f["family"], &f["sizes"])) {
                let (s, inserted) = same_part(&Session::default(), insert, &json!({"family": family, "size": sizes[0]["size"]}));
                for f in &s.doc.features {
                    let solidcraft_doc::FeatureKind::Sketch { sketch, .. } = &f.kind else { continue };
                    assert!(sketch.links.is_empty() && sketch.wires.is_empty() && sketch.patterns.is_empty(), "{family} {}", f.name);
                    assert!(sketch.points.iter().all(|p| p.exprs.is_none()), "{family} {}", f.name);
                    assert!(!sketch.constraints.iter().any(|c| c.kind.is_dimension()), "{family} {}", f.name);
                }
                let part = s.doc.parts.keys().next().unwrap();
                let (_, resized) = same_part(&s, resize, &json!({"component": part, "size": sizes[1]["size"]}));
                assert!(inserted > 0 && resized > 0, "{family}: {inserted} {resized}");
            }
        }
    }
}

#[cfg(test)]
#[path = "parts_hole_scene_tests.rs"]
mod hole_scene_tests;
