//! The design file format version and the migrations that bring older files up to date.
//!
//! A design file starts with `"format": "solidcraft/N"`. A file of an older format is read and
//! upgraded step by step (N → N+1 → … → current): JSON-level steps first, for changes in the
//! file's shape, then document-level steps. A file a newer build saved opens too, with a warning:
//! what this build reads is read, what it doesn't is reported by name and kept for the next save
//! (`crate::newer_file`).
//!
//! History:
//! - 1: every design up to 2026-10-08 (format string since M0). Fields added over time all
//!   have defaults; designs from before feature input names and before occurrences are filled
//!   in on upgrade.
//! - 2: the same shape; files say 2 once they have been upgraded, so later readers can tell.
//! - 3: appearances per body, face and component with names and opacity
//!   (`"appearances": {"bodies": {name: {name, color, opacity}}, "faces": […], "components": {…}}`);
//!   before, `"appearances"` mapped body names to bare `[r, g, b]` colours.
//! - 5: joins, cuts and intersects change only their own component's bodies unless bodies are
//!   named as `participants`; older features in designs with components get `participants:
//!   ["*"]` (every body), which is what they did, so those designs keep their shape.
//! - 4: joint origins mate by default (B's z against A's); `flip` now means
//!   "don't mate". Older joints keep their placement: their `flip` is inverted.
//! - 6: XZ origin planes use sketch y = -Z and normal +Y. Older XZ references become
//!   explicit planes retaining their previous axes, including offset-plane expressions.
//! - 7: configuration tables can include body material and appearance columns. Version 6
//!   rows need no transformation; the version stamp lets older readers request an update
//!   instead of encountering an unknown column variant.
//! - 8: ordered configuration rules and persistent signed line-angle, arc-sweep and slot
//!   dimensions. Version 7 geometry and table values retain their meaning without changes.
//! - 9: configured component/semantic-face styles, associative free-form offsets and
//!   explicit cylindrical emboss targets. Existing version 8 geometry and rules are
//!   preserved; new fields use defaults rather than guessing a target or an association.
//! - 10: timeline body transfers, explicit 3D wire coordinate spaces and certified face
//!   bindings. Legacy ownership maps remain unchanged. Retained wire associations determine
//!   their space; saved coordinates are never rewritten during migration.
//! - 11: durable sketch face anchors, explicitly periodic fit splines and versioned revolve
//!   conventions. Absent markers retain legacy attachment and interpolation behavior.
//! - 12: persistent analytic offset boundary roles and association profile references.
//!   Older analytic chains retain their source/output correspondence and saved geometry;
//!   migration never invents retired entities or renumbers existing curves.
//! - 13: exact planar shell face anchors retain the shell producer, original certified
//!   source and distinct inner/outer role. Version 12 anchors retain their identities;
//!   migration never guesses attachments for older designs.
//! - 14: persistent names follow the kernel's exact face history. Pieces of a split face are
//!   named by the faces around them (`F2:top#[F2:side:l4,F4:side:l4]`) instead of numbered by
//!   where their centres lay (`F2:top#2`). Names stored by older formats were worked out from
//!   geometry, and a few of them name a face that history names differently; they get the
//!   legacy mark (`?F2:top#2`) and are found again as the build that saved them found them.
//!   Pieces a feature splits a body into are named after their faces; features saved before
//!   keep the kernel's shell order (`shell_piece_order`), which their stored body names mean.
//! - 15: sketch face anchors and face bindings can name a cylinder primitive's cap
//!   (`cylinder_cap`), sketches can link lines to their own axes (`sketch_axis`), and sketch
//!   anchors can name a sheet metal panel side (`sheet:<body>:<panel>:<side>`). Version 14
//!   designs need no transformation; the version stamp lets older readers request an update
//!   instead of encountering an unknown certificate or link kind.
//! - 16: sheet metal rules can choose a corner relief shape (`corner_relief_shape`: notch,
//!   round or rectangular). Version 15 designs need no transformation (an absent shape is the
//!   notch they always had); the version stamp lets older readers request an update instead of
//!   silently building notches where a design asks for another shape.
//!   Under the same version, sketch text can be set in a font other than the built-in one
//!   (`font` in the text link's source: an installed family or a font file); a text without
//!   `font` is in the built-in font, as it always was.
//!   A Move feature can also keep its source bodies and transform a copy (`copy: true`); a
//!   move without it saves as before.
//!   A component can link to another design file (`links`: component id → `{path, feature}`,
//!   the path relative to the design's folder); the linked bodies are kept in the component's
//!   Import feature, so an older build opens the design with them and only loses the link.
//!   A design can also define its own physical materials (`user_materials`: name, density in
//!   g/cm³, optional look), which bodies (`materials`) and configuration material cells name
//!   like built-in ones; a design without them saves as before.
//!   A design can also keep what was hidden when it was saved (`visibility`: hidden bodies,
//!   occurrence placements, sketches and origin items; `browser.visibility`). A design without
//!   it shows everything, as it always did; a reader that ignores it loses only the hiding.
//!   Sketch face anchors can name a flat face by its exact history name (a `lineage`
//!   certificate: the target's `name`, e.g. a cut wall `F5:side:l1` or a pattern copy
//!   `F4:top@F6.2`), where no construction certificate names it alone. Anchors with
//!   construction certificates resolve as before.
//! - 17: a `lineage` face name can be a piece's own, qualified by the faces around it
//!   (`F2:top#[F2:side:l4,F4:side:l4]`), where Offset Face moved one piece of a face off the
//!   others' plane; never a numbered piece. Sheet face names can also name a rim, the sheet's
//!   thickness along a panel's straight edge (`sheet:<body>:<panel>:rim.<edge>`, the edge a base
//!   sketch line's id, `edge<k>`, or a flange's `far`, `side0` or `side1`), or a flat end of a
//!   bend (`rim.bend0`, `rim.bend1`). Version 16 designs need no transformation; the version
//!   stamp makes 0.8.0 (which reads up to 16) ask for an update instead of meeting names it
//!   can't resolve.
//!   Convert to Sheet Metal can take bend edges (`bends` in the feature: points on the sharp
//!   edges of a solid or shelled body that become bends). A conversion without `bends` is the
//!   plate conversion it always was and saves as before; 0.8.0 would drop the bend edges and
//!   refuse the body as no plate.
//!   A sketch's link to a projected edge can also keep the edge's persistent name (`edge_name`,
//!   beside `face_name`) and is then found by it, wherever the edge went. A link without it is
//!   the edge nearest its point, as it always was, and takes the name when its sketch is next
//!   edited.
//!   A fillet's `fit` can be `taper` (the radius follows the room along each edge it doesn't
//!   fit). Fillets with `exact` or `reduce` save as before; 0.8.0 would refuse the unknown fit.
//!   Feature-history folders are also first saved in 17 (`timeline_groups`: stable folder id,
//!   name, optional parent folder and feature ids). Version 16 designs have no saved timeline
//!   folders and open with the empty default.
//!   A fillet's `type` can be `spline` (the radius along each edge a B-spline: `start`, `knots`,
//!   and the control radii after `radius` in `radii`). Other fillets save as before; 0.8.0 would
//!   refuse the unknown type.
//!   Under the same version, a sheet metal rule's corner relief shape can also be `tear` (no
//!   relief: each bend is cut straight from the bends' corner to where its flange's end
//!   starts); a rule that says `notch`, `round` or `rectangular` builds what it did.
//!   A sketch's view options can also say `hide_construction` (the Sketch Palette's
//!   Construction Geometries); a sketch that shows its construction geometry saves as before.
//!   A `SurfaceExtrude` feature (Surface Extrude: `sketch`, optional `profiles`, `curves` and
//!   `extent`, walls only) is first saved in 17; 0.8.0 would refuse the unknown feature.
//! - 18: surface features 0.9.0 doesn't know: `Unstitch` (a body's faces taken out as surface
//!   bodies) and `ReverseNormal` (a surface body's faces turned over), each a `body` and
//!   optional `faces` points. Version 17 designs need no transformation; the version stamp makes
//!   0.9.0 (which reads up to 17) ask for an update instead of meeting a feature it can't read.
//!   Under the same version, a sketch text's link source can carry a `style`: `bold` and
//!   `italic` (the font's bold or italic face), `align` (`left`, `center` or `right`),
//!   `letter_spacing` (mm), `line_spacing` (times the font's line distance), `path` (the id of a
//!   curve of the same sketch the baseline follows) and `reverse`. A text without `style` is set
//!   as it always was; 0.9.0 would drop the style and set the text plain, off its curve.
//!   Under the same version, Delete Face can leave the gap open (`heal: false` on the feature:
//!   the faces left are a surface body); a Delete Face without it heals, as it always did, and
//!   saves as before. 0.9.0 would heal a gap the design leaves open.
//!   A `SurfaceRevolve` feature (Surface Revolve: `sketch`, optional `profiles`, `curves`,
//!   `axis`, `angle`, optional `angle2` and `symmetric`) is also first saved in 18.
//!   A `SurfaceSweep` feature (Surface Sweep: `sketch`, optional `profiles` and `curves`,
//!   `path_sketch`, `path`) is also first saved in 18.
//!   A `SurfaceLoft` feature (Surface Loft: `sections`, each a `sketch` with optional `profiles`
//!   and `curves`) is also first saved in 18.
//!   A `SurfaceOffset` feature (Offset Surface: `faces` points, optional `body`, `distance`,
//!   `chain` and `tolerance`) is also first saved in 18.
//!   Nothing new is saved for holes, but a hole on a face is now drilled into the material: a
//!   saved `direction` that leaves the face the hole starts on (designs up to 17 could save one,
//!   taken from another face whose plane passed near the point, such as the far side of a thin
//!   plate or a face of another body at the same height) is mirrored into that face when the
//!   design is evaluated. Holes whose direction enters their face build as before.
//!   Holes at sketch points can be flipped (`flip: true` in the hole's `points`): they drill away
//!   from the side they would go into by themselves. Holes without it save as before; 0.9.0 would
//!   drop the flip and drill the other way.

//! - 19: editable associative offset-distance dimensions. Older offsets retain their saved
//!   fixed distances; migration does not invent dimensions or change geometry.
//!   Under the same version, a fillet's style can be `curvature` (a G2 blend; `radius`
//!   is the equivalent circular setback). Fillets of the other styles save as before; 0.9.0
//!   would refuse the unknown style.
//! - 20: an Extrude can be thin (`thin`: `curves`, `thickness`, optional `side` and
//!   `thickness2`): a wall along sketch curves instead of its profiles. Version 19 designs need
//!   no transformation, and an extrude without `thin` saves as before; the version stamp makes
//!   0.10.0 (which reads up to 19) ask for an update instead of ignoring the wall and filling
//!   the sketch's profiles.
//!   A `sheet_perforate` feature (Perforate: `diameter`, `pitch`, optional `margin`,
//!   `pattern` and `body`): a perforation field stored on a sheet, for the flat pattern, the DXF
//!   and the measure. It is also first saved in 20; 0.10.0 asks for an update instead of
//!   meeting a feature it can't read.
//!   Associative, editable sketch patterns (`patterns` in a sketch) and their point/radius
//!   relations are also first saved in 20. Old sketch copies stay independent: migration cannot
//!   infer which curves formed a pattern.
//!   The saved visibility can also list hidden assembly joints (`visibility.hidden_joints`,
//!   joint ids): their glyphs aren't drawn, but they still constrain and drive the parts. A
//!   design without it shows every joint, as it always did; 0.10.0 would show them all.
//! - 21: named render setups (`render: {setups: {name: setup}}`): renderer-independent render
//!   intent (camera, resolution, exposure, environment). Version 20 designs need no
//!   transformation (an absent field means no setups, and empty render state is not saved); the
//!   version stamp makes 0.11.0 (which reads up to 20) ask for an update instead of silently
//!   dropping saved setups.
//!   Also first saved in 21, a design can carry `metadata` (#1015): design properties
//!   (`project`, `part_number`, `revision`, `author`, `organization`, `description`, `license`,
//!   each text) and other tools' data, each tool's under its own reverse-DNS key
//!   (`com.example.tool`). Every key is kept as it is, and nothing in it is checked when the
//!   design opens. A design without it saves as before. 0.11.x refuses format 21, so no
//!   released build drops the properties when it saves.
//!   Under the same version, looks can explicitly select opaque PBR parameters (`pbr`: metal
//!   fraction, roughness, dielectric IOR). Absent fields keep the scalar shading a look always
//!   had; 0.11.0 asks for an update instead of silently dropping the response.
//!   A `SurfaceUntrim` feature (Untrim: a `face` as `body` and `point`, optional `holes`
//!   points, `outer` and `in_place`) is also first saved in 21; 0.11.0 asks for an update
//!   instead of meeting a feature it can't read.
//!   A `SurfaceRuled` feature (Ruled Surface: `body`, `edges` points, `distance`, optional
//!   `mode`, `angle`, `direction`, `flip`, `corners` and `face`) is also first saved in 21;
//!   0.11.0 asks for an update instead of meeting a feature it can't read.
//!   Under the same version, a `SurfaceExtend` can say how it continues the surface (`mode`:
//!   `tangent` or `curvature`; `natural` when absent), extend up to something instead of its
//!   `distance` (`up_to`: a `plane`, a `face` as `body` and `point`, or `bounds`) and keep the
//!   neighbouring edges as they are (`neighbours: false`). An Extend without them builds the
//!   planar extension it always did and saves as before; 0.11.0 asks for an update instead of
//!   dropping them and extending a plane by the distance.
//!   Under the same version, an extrude's extent records how a symmetric `distance` is read
//!   (`convention`: `total_distance`, split evenly around the start plane, which new solid
//!   extrudes save; or `legacy_per_side`). An extent without it keeps the per-side reading
//!   designs always had, so their thickness and parameters don't change; 0.11.0 asks for an
//!   update instead of doubling a total-distance extrude.
//!   Under the same version, a Convert to Sheet Metal bend point can lie in the middle of a
//!   chamfer (a flat strip between two faces), which then is one bend at the two faces' virtual
//!   sharp; 0.11.0 bent the chamfer's nearest edge instead or found no edge there. Bend points
//!   on edges convert as before.
//!   A bend point can also lie on a bend modelled with its radius (a cylinder between two flat
//!   faces tangent to it), which then is one bend at the two faces' virtual sharp with the
//!   rule's radius; 0.11.0 found no edge there or refused the curved face.
//!   Also under 21, a Sweep and a Surface Sweep can carry `orientation` (`parallel`, or
//!   `{direction: [x, y, z]}`; absent: perpendicular), `twist` (an angle expression) and `scale`
//!   (the end scale, an expression). A sweep without them saves as before; 0.11.x refuses
//!   format 21, so no released build sweeps a twisted or scaled profile straight.
//!   Nothing new is saved for converted sheets' corners and bend ends, but a design converts as
//!   the rule says when it is evaluated: corners between the walls take the rule's corner relief
//!   and a bend ending beside more of the fixed face its bend relief (0.11.0 left every corner a
//!   notch and cut no bend relief), and a wall on part of an edge bends only where it stands
//!   (0.11.0 refused it).
//! - 22: an Import (STEP) feature can list `skip`: indices of the file's bodies it does not
//!   build, because they are later instances of a part the file places more than once and the
//!   other occurrences of that part's component show them (#1386: an imported file becomes a
//!   component, an assembly in it nested components). Version 21 designs need no
//!   transformation: an Import without it builds every body, as it always did, and designs
//!   whose imports sit loose in a component are left as they are. The version stamp makes
//!   0.12.0 (which reads up to 21) ask for an update instead of building those instances again
//!   on top of their occurrences.
//!   Also under 22, a number in an expression can be written with a decimal comma outside
//!   parentheses (`2,5 mm` is `2.5 mm`, #1347; inside a function's parentheses the comma still
//!   separates its arguments). Nothing new is saved, but an expression typed that way is saved as
//!   typed; 0.12.0 asks for an update instead of failing to evaluate it.
//!   Also under 22, a design can hold a `SurfaceBlend` (Blend Surface: `from`/`to` edge chains of
//!   two bodies, optional `continuity`, `bulge`, `align`, `stitch`), and a `Patch` can carry a
//!   `crown` (0 by default, and then not saved: a bump that vanishes on the loop, so the face
//!   still meets the picked edges). Version 21 designs need no transformation; 0.12.0 asks for an
//!   update instead of meeting a feature it can't read or dropping a patch's crown.
//!   Also under 22, a sketch text's link source can say that its place, height or angle are
//!   expressions (`exprs`: `x`, `y`, `height`, `angle`, each an expression over the design's
//!   parameters); the source's `at`, `height` and `angle` then hold the numbers they last came
//!   to. A text without `exprs` is set as it always was; 0.12.0 asks for an update instead of
//!   dropping the expressions and keeping the text at its last numbers.
//!
//! Later formats are one file per change, so changes made side by side never edit the same line
//! (`src/format/pending/README.md`):
//! - `src/format/v<N>/`: the changes format N added, one file each, its `//!` note saying what is
//!   saved and what older designs get, and a `step` when older designs are rewritten as they open
//!   (23: motion link couplings, FreeCAD and Rhino imports; 24: an Edge Flange's own corner relief).
//! - `src/format/pending/`: changes no release has fixed a number for yet. While there are any,
//!   this build writes the next number (which no release reads), with the names of these changes
//!   in `format_pending`, so a later build applies just the steps a file is missing. At release
//!   time `scripts/fold-format-pending.sh` moves them into the next `v<N>/`.
//!
//! Drawings (`solidcraft-drawing/N`, #3890) are versioned by the same code ([`Family`]) from their
//! own first format, 1 (the record in [`crate::drawing`]): each later change is one file in
//! `src/drawing/format/`, in `v<N>/` or `pending/` as above, and the release script folds that
//! folder too.

use serde_json::Value;

#[path = "format_stream.rs"]
mod stream;
pub(crate) use stream::{deserialize_features, serialize_features, validate_columns_list, validate_profile_selection, validate_rules_list};

use crate::{DocError, Document, Result};

pub use solidcraft_format::{Alias, Newer};

/// A kind of file whose format is versioned here: designs, and drawings (#3890). Each family has
/// its own format tag, its own numbers and its own folder of change files (`build.rs` lists them);
/// reading a file's format, telling a file a newer build saved and the upgrade are the same code
/// for every family, the shared `solidcraft_format`.
pub type Family<'a> = solidcraft_format::Family<'a, DocError>;

/// A family's upgrade path: the steps written out by hand (designs' up to [`HAND_WRITTEN`]), the
/// folded formats after them (each a list of changes) and the pending changes, which make the
/// next format.
pub(crate) type Formats<'a> = solidcraft_format::Formats<'a, DocError>;

/// One change to a family's file format: a file in its `v<N>/` or `pending/` folder.
pub(crate) type Part = solidcraft_format::Part<DocError>;

impl From<solidcraft_format::FormatError> for DocError {
    fn from(e: solidcraft_format::FormatError) -> Self {
        match e {
            solidcraft_format::FormatError::Invalid(why) => DocError::Invalid(why),
            solidcraft_format::FormatError::Cancelled => DocError::Invalid("cancelled".into()),
            too_large @ solidcraft_format::FormatError::TooLarge { .. } => DocError::Invalid(too_large.to_string()),
        }
    }
}

/// The format this build writes: the last folded one, or the next while changes are pending.
pub const FORMAT: u32 = FORMATS.current();

/// The last format whose upgrade step is written out in [`JSON_STEPS`]; later formats are made
/// of [`Part`]s (`src/format/`, listed by `build.rs`).
const HAND_WRITTEN: u32 = 22;

include!(concat!(env!("OUT_DIR"), "/format_parts.rs"));

/// Every format this build knows and how to upgrade a design through them.
const FORMATS: Formats<'static> = Formats { hand: &JSON_STEPS, folded: FOLDED, pending: PENDING };

/// Another spelling a design of format 29 may carry: the personal format-29 renderer's name for
/// the engineering material cards. Its card schema is unchanged; recognising the alias must never
/// grant support to another reader, so it counts only while this build has the change.
const DESIGN_ALIASES: [Alias; 1] = [Alias { format: 29, name: "physical-material-cards", known_as: "material-engineering-cards" }];

/// Designs (`solidcraft/N`): the upgrade steps written out up to format 22, then the change files
/// in `src/format/`.
pub const DESIGN: Family<'static> = Family {
    app: "SolidCraft",
    noun: "design",
    prefix: "solidcraft/",
    legacy_prefix: Some(LEGACY_FORMAT_PREFIX),
    untagged: Some(1),
    aliases: &DESIGN_ALIASES,
    formats: FORMATS,
    read: |text| value_to_upgrade(text, crate::json_budget::MAX_VALUE_MEMORY_BYTES),
};

/// Drawings (`solidcraft-drawing/N`, #3890): format 1 is the first drawing record, and every later
/// change is a file in `src/drawing/format/`.
pub const DRAWING: Family<'static> = Family {
    app: "SolidCraft",
    noun: "drawing",
    prefix: "solidcraft-drawing/",
    legacy_prefix: None,
    untagged: None,
    aliases: &[],
    formats: Formats { hand: &[], folded: DRAWING_FOLDED, pending: DRAWING_PENDING },
    read: |text| value_to_upgrade(text, crate::json_budget::MAX_VALUE_MEMORY_BYTES),
};

/// Every number a file of a family holds is in range ([`crate::json_budget::check_numbers_str`]),
/// but for its top-level `kept` field: other tools' data (a design's `metadata`, a drawing's
/// `properties`), kept as it is and never read as a number (#1015); parsing already bounds its
/// nesting.
pub(crate) trait CheckNumbers {
    fn check_numbers(&self, v: &Value, kept: &str) -> Result<()>;
}

impl CheckNumbers for Family<'_> {
    fn check_numbers(&self, v: &Value, kept: &str) -> Result<()> {
        // The one range rule is the streaming one; a `Value` is written out as text for it.
        let noun = self.noun();
        let check = |value: &Value, depth: usize| -> Result<()> {
            let text = serde_json::to_string(value).map_err(|e| DocError::Invalid(format!("damaged {noun}: {e}")))?;
            crate::json_budget::check_numbers_str(&text, noun, depth)
        };
        match v {
            Value::Object(m) => m.iter().filter(|(k, _)| k.as_str() != kept).try_for_each(|(_, x)| check(x, 1)),
            v => check(v, 0),
        }
    }
}

/// The names of the pending changes this build writes into a design (`format_pending`).
pub fn pending_names() -> Vec<String> {
    DESIGN.pending_names()
}

/// Where format steps list the parameters, text parameters and feature inputs of an older design
/// named after what a newer build made a unit (`g`, `kg`…). [`read`] takes the list out and
/// renames them (`Document::rename_unit_word_params`), as the build that saved the design read
/// them.
const UNIT_WORD_PARAMS: &str = "unit_word_params";

/// List under [`UNIT_WORD_PARAMS`] which of `words` name a parameter, a text parameter or a
/// feature input of `v`, in the order of `words`, after the names an earlier step listed (a
/// damaged list is refused, as `read` refuses it). The names are read once, each looked up in
/// `words`, so a hostile file's size can't make it slow. A change that makes words units calls this from its step, with its
/// own words as they were when it was made.
fn list_unit_word_params(v: &mut Value, words: &[&str]) -> Result<()> {
    let mut listed = solidcraft_format::take_names(v, UNIT_WORD_PARAMS, "design")?.unwrap_or_default();
    let mut hit = vec![false; words.len()];
    let params =
        ["params", "text_params"].into_iter().filter_map(|key| v.get(key)).filter_map(Value::as_array).flatten().filter_map(|p| p.get("name"));
    let inputs =
        v.get("features").and_then(Value::as_array).into_iter().flatten().filter_map(|f| f.get("param_names")).filter_map(Value::as_array).flatten();
    for name in params.chain(inputs).filter_map(Value::as_str) {
        if let Some(h) = words.iter().position(|w| *w == name).and_then(|i| hit.get_mut(i)) {
            *h = true;
        }
    }
    for (word, _) in words.iter().zip(&hit).filter(|(_, h)| **h) {
        if !listed.iter().any(|n| n.as_str() == *word) {
            listed.push(word.to_string());
        }
    }
    if !listed.is_empty()
        && let Some(o) = v.as_object_mut()
    {
        o.insert(UNIT_WORD_PARAMS.into(), listed.into());
    }
    Ok(())
}

pub fn format_string(n: u32) -> String {
    DESIGN.format_string(n)
}

/// The format tag of designs saved before the rename. Compatibility shim (docs/compatibility.md):
/// read, never written.
pub const LEGACY_FORMAT_PREFIX: &str = "solvecraft/";

/// The version in a design's format string (`solidcraft/N`, or the legacy `solvecraft/N`).
pub fn version_of(s: &str) -> Option<u32> {
    DESIGN.version_of(s)
}

/// JSON-level upgrades up to [`HAND_WRITTEN`]: entry `i` turns format `i + 1` into `i + 2`.
/// Never add to it: a new format is a file in `src/format/pending/`.
type JsonStep = solidcraft_format::Step<DocError>;
const JSON_STEPS: [JsonStep; HAND_WRITTEN as usize - 1] = [
    |_| Ok(()),
    v2_to_v3,
    v3_to_v4,
    v4_to_v5,
    v5_to_v6,
    |_| Ok(()),
    |_| Ok(()),
    |_| Ok(()),
    |_| Ok(()),
    |_| Ok(()),
    |_| Ok(()),
    |_| Ok(()),
    v13_to_v14,
    |_| Ok(()),
    |_| Ok(()),
    |_| Ok(()),
    |_| Ok(()),
    |_| Ok(()),
    |_| Ok(()),
    |_| Ok(()),
    |_| Ok(()),
];

/// Stored face and edge names were worked out from geometry before format 14; they get the
/// legacy mark (`?`, see `naming::LEGACY_MARK`), which finds no face or edge: a feature holding
/// one fails, asking for its reference to be picked again. The step marks the fields that store
/// such a name, by their place in the schema:
/// - each feature's `face_names`, and fillets' and chamfers' `edge_names` (other features' edge
///   names are sheet metal's own);
/// - a sketch feature's links' `face_name`;
/// - face and edge references (`PlaneRef::Face`, `GeoRef::Face`, `GeoRef::Edge`: tagged
///   `"type": "face"|"edge"`, picked `at` a point), wherever a feature holds one;
/// - joint snaps on a face (`face_center`, `circle_center`), in joints and named origins;
/// - face appearances, but not strict ones, whose names are certified lineage.
///
/// Every feature also keeps naming the pieces it splits a body into in the kernel's shell order
/// (`Feature::shell_piece_order`): the body names stored after it (bodies, targets, participants,
/// materials, appearances, joints) mean the pieces in that order.
fn v13_to_v14(v: &mut Value) -> Result<()> {
    if let Some(Value::Array(features)) = v.get_mut("features") {
        for f in features.iter_mut() {
            let Value::Object(o) = f else { continue };
            let kind = o.get("type").and_then(Value::as_str).map(str::to_string);
            if matches!(kind.as_deref(), Some("fillet" | "chamfer")) {
                mark_all(o.get_mut("edge_names"));
            }
            mark_all(o.get_mut("face_names"));
            if kind.as_deref() == Some("sketch")
                && let Some(Value::Array(links)) = o.get_mut("sketch").and_then(|s| s.get_mut("links"))
            {
                links.iter_mut().filter_map(|l| l.get_mut("face_name")).for_each(mark);
            }
            o.insert("shell_piece_order".into(), Value::Bool(true));
            visit_picked_names(f, &mut mark);
        }
    }
    if let Some(Value::Array(joints)) = v.get_mut("assembly").and_then(|a| a.get_mut("joints")) {
        for j in joints.iter_mut() {
            for side in ["a", "b"] {
                snap(j.get_mut(side));
            }
        }
    }
    if let Some(Value::Array(origins)) = v.get_mut("assembly").and_then(|a| a.get_mut("origins")) {
        origins.iter_mut().for_each(|o| snap(o.get_mut("origin")));
    }
    // Face appearances carry the face's name without a type tag.
    if let Some(Value::Array(faces)) = v.get_mut("appearances").and_then(|a| a.get_mut("faces")) {
        for face in faces.iter_mut().filter(|f| f.get("strict_name").and_then(Value::as_bool) != Some(true)) {
            if let Some(n) = face.get_mut("name") {
                mark(n);
            }
        }
    }
    Ok(())
}

/// Visit the `name` of every picked face or edge, wherever a feature stores the reference.
pub(crate) fn visit_picked_names(v: &mut Value, visit: &mut dyn FnMut(&mut Value)) {
    match v {
        Value::Object(o) => {
            let reference = matches!(o.get("type").and_then(Value::as_str), Some("face" | "edge")) && o.contains_key("at");
            for (key, x) in o.iter_mut() {
                if reference && key == "name" {
                    visit(x);
                } else {
                    visit_picked_names(x, visit);
                }
            }
        }
        Value::Array(a) => a.iter_mut().for_each(|x| visit_picked_names(x, visit)),
        _ => {}
    }
}

/// Mark the face name of a joint origin's snap on a face.
fn snap(origin: Option<&mut Value>) {
    if let Some(snap) = origin.and_then(|o| o.get_mut("snap"))
        && matches!(snap.get("type").and_then(Value::as_str), Some("face_center" | "circle_center"))
        && let Some(n) = snap.get_mut("face")
    {
        mark(n);
    }
}

/// Mark every name in a list of stored names.
fn mark_all(names: Option<&mut Value>) {
    if let Some(Value::Array(names)) = names {
        names.iter_mut().for_each(mark);
    }
}

/// `features` (a design's, as JSON) as an upgrade from before format 14 leaves them: each keeps
/// the shell order of the pieces it makes (see [`v13_to_v14`]).
#[cfg(test)]
pub(crate) fn pieces_in_shell_order(features: &mut Value) {
    for f in features.as_array_mut().into_iter().flatten().filter_map(Value::as_object_mut) {
        f.insert("shell_piece_order".into(), Value::Bool(true));
    }
}

/// A stored name with the legacy mark (an empty name stays empty: no reference).
fn mark(n: &mut Value) {
    if let Value::String(s) = n
        && !s.is_empty()
        && crate::naming::legacy_name(s).is_none()
    {
        s.insert(0, crate::naming::LEGACY_MARK);
    }
}

/// Old XZ references retain their exact frame, including nested offset and angled planes.
/// New origin references use +Y; freezing the old frame avoids changing sketch coordinates,
/// dimensions, profiles, extrude directions or parameter expressions in saved designs.
fn v5_to_v6(v: &mut Value) -> Result<()> {
    fn preserve(v: &mut Value) {
        match v {
            Value::Object(o) => {
                let old_xz = o.get("type").and_then(Value::as_str) == Some("origin")
                    && o.get("name").and_then(Value::as_str).is_some_and(|n| n.eq_ignore_ascii_case("XZ") || n.eq_ignore_ascii_case("FRONT"));
                if old_xz {
                    *v = serde_json::json!({"type": "custom", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}});
                } else {
                    o.values_mut().for_each(preserve);
                }
            }
            Value::Array(a) => a.iter_mut().for_each(preserve),
            _ => {}
        }
    }
    preserve(v);
    Ok(())
}

/// Features in designs with components keep reaching every body.
fn v4_to_v5(v: &mut Value) -> Result<()> {
    let has_components = v.get("components").and_then(Value::as_array).is_some_and(|c| !c.is_empty());
    if !has_components {
        return Ok(());
    }
    if let Some(Value::Array(fs)) = v.get_mut("features") {
        for f in fs.iter_mut() {
            if let Some(o) = f.as_object_mut()
                && o.get("type").and_then(Value::as_str) != Some("sketch")
                && o.get("participants").is_none()
            {
                o.insert("participants".into(), serde_json::json!(["*"]));
            }
        }
    }
    Ok(())
}

/// Joints placed with the old convention (aligned unless flipped) keep their placement.
fn v3_to_v4(v: &mut Value) -> Result<()> {
    if let Some(Value::Array(js)) = v.get_mut("assembly").and_then(|a| a.get_mut("joints")) {
        for j in js.iter_mut() {
            if let Some(o) = j.as_object_mut() {
                let f = o.get("flip").and_then(Value::as_bool).unwrap_or(false);
                o.insert("flip".into(), Value::Bool(!f));
            }
        }
    }
    Ok(())
}

/// Body colours `{name: [r, g, b]}` become named, opaque body appearances.
fn v2_to_v3(v: &mut Value) -> Result<()> {
    let Some(Value::Object(old)) = v.get("appearances") else { return Ok(()) };
    if !old.values().all(Value::is_array) {
        return Ok(());
    }
    let bodies: serde_json::Map<String, Value> =
        old.iter().map(|(k, c)| (k.clone(), serde_json::json!({"name": "Custom", "color": c, "opacity": 1.0}))).collect();
    if let Some(o) = v.as_object_mut() {
        o.insert("appearances".into(), serde_json::json!({ "bodies": bodies }));
    }
    Ok(())
}

enum RawDrawings<'a> {
    List(Vec<&'a serde_json::value::RawValue>),
    NotAList,
    TooMany,
}

/// Parse a top-level `drawings` slice into bounded raw elements without collecting more than
/// [`crate::drawing::MAX_DRAWINGS`] entries.
fn parse_raw_drawings(raw: &serde_json::value::RawValue) -> RawDrawings<'_> {
    use serde::de::{self, Deserializer as _, SeqAccess, Visitor};

    struct DrawingsVisitor<'b> {
        too_many: &'b mut bool,
    }
    impl<'de> Visitor<'de> for DrawingsVisitor<'_> {
        type Value = Vec<&'de serde_json::value::RawValue>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a list of drawings")
        }
        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> std::result::Result<Self::Value, A::Error> {
            let mut list = Vec::new();
            while let Some(elem) = seq.next_element::<&'de serde_json::value::RawValue>()? {
                if list.len() >= crate::drawing::MAX_DRAWINGS {
                    *self.too_many = true;
                    return Err(de::Error::custom("too many drawings"));
                }
                list.push(elem);
            }
            Ok(list)
        }
    }
    let mut too_many = false;
    let mut de = serde_json::Deserializer::from_str(raw.get());
    match de.deserialize_seq(DrawingsVisitor { too_many: &mut too_many }).and_then(|list| de.end().map(|()| list)) {
        Ok(list) => RawDrawings::List(list),
        Err(_) if too_many => RawDrawings::TooMany,
        Err(_) => RawDrawings::NotAList,
    }
}

/// Read a design file's JSON, upgrading older formats.
///
/// Current-version files that need no JSON-level upgrade steps are validated and deserialized
/// directly from `s` without allocating an intermediate whole-document `serde_json::Value` tree.
/// An older design whose upgrade rewrites features one by one, as the last release's does, is read
/// the same way once those features are rewritten in its text ([`upgrade_features`]).
/// Legacy migrations and newer-format files still use `Value`, bounded by
/// [`crate::json_budget::MAX_VALUE_MEMORY_BYTES`]: an older design is upgraded as a `Value`, then
/// written back out as text and validated by the same streaming validator as a current one
/// (`decode`), so every design rule exists once.
pub fn read(s: &str) -> Result<Document> {
    read_within(s, crate::json_budget::MAX_SHARED_VALUE_BYTES)
}

/// [`read`], where everything opaque the design keeps may take `shared` bytes of memory together
/// ([`crate::json_budget::share_budget`]).
fn read_within(s: &str, shared: usize) -> Result<Document> {
    let header = crate::json_budget::peek_header(&DESIGN, s, true, true)?;
    if header.too_large {
        return Err(match DESIGN.newer(header.version, header.applied.as_deref()) {
            Some(newer) => crate::newer_file::unreadable(&newer, "a list in it is past what a design may hold (document too large)"),
            None => DocError::Invalid("document too large".into()),
        });
    }
    let parsed_drawings = header.drawings.map(parse_raw_drawings);
    let raw_drawings = match &parsed_drawings {
        Some(RawDrawings::List(list)) => Some(list.as_slice()),
        _ => None,
    };
    if let Some(newer) = DESIGN.newer(header.version, header.applied.as_deref()) {
        let mut v = crate::json_budget::from_str_bounded(s, crate::json_budget::MAX_VALUE_MEMORY_BYTES)
            .map_err(|e| DocError::Invalid(format!("not a SolidCraft design: {e}")))?;
        let (version, applied) = DESIGN.take_version(&mut v)?;
        return crate::newer_file::read(v, version, applied, newer, raw_drawings);
    }
    if let Some(steps) = DESIGN.each_feature_steps(header.version, header.applied.as_deref())
        && header.version >= 10
        && !header.has_unit_word_params
    {
        let marked = |s: &str| [FACES_RENUMBERED, EDGES_KEPT].map(|mark| s.strip_prefix('{').is_some_and(|fields| fields.starts_with(mark)));
        // The file's own fields of these names, if it has them, say nothing.
        let own = marked(s);
        let s = &*upgrade_features(s, &steps, header.applied.as_deref())?;
        // The drawings and the design come out of one budget: they are one file.
        let _shared = crate::json_budget::share_budget(shared);
        let drawings = match &parsed_drawings {
            None => Vec::new(),
            Some(RawDrawings::NotAList) => return Err(DocError::Invalid("damaged design: `drawings` is not a list".into())),
            Some(RawDrawings::TooMany) => {
                return Err(match crate::drawing::check_count(crate::drawing::MAX_DRAWINGS + 1) {
                    Err(e) => DocError::Invalid(format!("damaged design: {e}")),
                    Ok(()) => DocError::Invalid("damaged design: too many drawings".into()),
                });
            }
            Some(RawDrawings::List(list)) => list
                .iter()
                .enumerate()
                .map(|(i, d)| crate::drawing::Drawing::from_json_inline(d.get()).map_err(|e| DocError::Invalid(format!("drawing {}: {e}", i + 1))))
                .collect::<Result<Vec<_>>>()?,
        };
        stream::validate_raw_streaming(s)?;
        let mut d = typed(s)?;
        d.rounds_named_before |= DESIGN.predates_change(header.version, header.applied.as_deref(), ROUNDS_NAMED);
        mark_piece_names(&mut d, header.version, header.applied.as_deref());
        mark_unstitch_names(&mut d, header.version, header.applied.as_deref());
        tell_rebuilt_welds(&mut d, header.version, header.applied.as_deref());
        d.tangents_estimated = DESIGN.predates_change(header.version, header.applied.as_deref(), TANGENTS_EXACT);
        keep_mesh_parts_apart(&mut d, header.version, header.applied.as_deref());
        keep_mesh_centres(&mut d, header.version, header.applied.as_deref());
        keep_blended_toes(&mut d, header.version, header.applied.as_deref());
        keep_spots_apart(&mut d, header.version, header.applied.as_deref());
        mark_sampled_sections(&mut d, header.version, header.applied.as_deref());
        keep_numbered_pieces(&mut d, header.version, header.applied.as_deref());
        renumber_profiles(&mut d, header.version, header.applied.as_deref());
        keep_stitched_geometry_names(&mut d, header.version);
        if DESIGN.predates_change(header.version, header.applied.as_deref(), CAPS_NAMED_BY_END) {
            crate::old_cap_names::mark(&mut d);
        }
        let [renumbered, kept] = marked(s);
        Told { faces_renumbered: renumbered && !own[0], edges_kept: kept && !own[1] }.tell(&mut d);
        return finish_decode(d, drawings, Vec::new(), &[], &[]);
    }
    let mut v = value_to_upgrade(s, crate::json_budget::MAX_VALUE_MEMORY_BYTES)?;
    // Another program's `.json` has none of a design's marks; say that, not which field is missing.
    if v.as_object().is_some_and(|o| ["format", "name", "features"].iter().all(|mark| !o.contains_key(*mark))) {
        return Err(DocError::Invalid("not a SolidCraft design".into()));
    }
    let (version, applied) = DESIGN.take_version(&mut v)?;
    let mut d = decode(v, version, applied.as_deref(), raw_drawings)?;
    d.rounds_named_before |= DESIGN.predates_change(version, applied.as_deref(), ROUNDS_NAMED);
    mark_piece_names(&mut d, version, applied.as_deref());
    mark_unstitch_names(&mut d, version, applied.as_deref());
    tell_rebuilt_welds(&mut d, version, applied.as_deref());
    d.tangents_estimated = DESIGN.predates_change(version, applied.as_deref(), TANGENTS_EXACT);
    keep_mesh_parts_apart(&mut d, version, applied.as_deref());
    keep_mesh_centres(&mut d, version, applied.as_deref());
    keep_blended_toes(&mut d, version, applied.as_deref());
    keep_spots_apart(&mut d, version, applied.as_deref());
    mark_sampled_sections(&mut d, version, applied.as_deref());
    keep_numbered_pieces(&mut d, version, applied.as_deref());
    renumber_profiles(&mut d, version, applied.as_deref());
    keep_stitched_geometry_names(&mut d, version);
    if DESIGN.predates_change(version, applied.as_deref(), CAPS_NAMED_BY_END) {
        crate::old_cap_names::mark(&mut d);
    }
    Ok(d)
}

/// A design's text as the document it holds, with nothing checked yet.
fn typed(s: &str) -> Result<Document> {
    stream::with_streaming_features(|| crate::json_budget::from_str_bounded_typed(s, crate::json_budget::MAX_VALUE_MEMORY_BYTES))
        .map_err(|e| DocError::Invalid(format!("design file: {e}")))
}

/// One feature's text as the feature it holds, with nothing checked yet.
fn typed_feature(s: &str) -> Result<crate::Feature> {
    crate::json_budget::from_str_bounded_typed(s, crate::json_budget::MAX_VALUE_MEMORY_BYTES)
        .map_err(|e| DocError::Invalid(format!("design file: {e}")))
}

/// The most memory a feature of `len` bytes of text may take as a `Value` while
/// [`upgrade_features`] rewrites it: 32 times its text, where designs take up to about 20 times and
/// text made to blow up 80 times or more, and 1 GB at most, for a sketch of the most points a design
/// may hold. A feature of up to 2 MB may take 64 MB, however it is written.
fn feature_budget(len: usize) -> usize {
    len.saturating_mul(32).clamp(64 << 20, 1 << 30)
}

/// A design's text with the features its upgrade `steps` change rewritten, and every other byte as
/// it was: no more than one feature is held as a `Value` at a time, so a design needs little more
/// memory than one that needs no upgrade, however large it is. A step's features are found by its
/// words ([`solidcraft_format::Part::each_feature`]); text with a `\u` escape may spell a word
/// another way, so a feature with one is always looked at. A step that takes the design's text
/// ([`solidcraft_format::Part::text_step`]) runs at its place among them, when the text has one of its words.
fn upgrade_features<'s>(
    s: &'s str,
    steps: &[solidcraft_format::PartStep<DocError>],
    applied: Option<&[String]>,
) -> Result<std::borrow::Cow<'s, str>> {
    use solidcraft_format::PartStep;
    let mut text = std::borrow::Cow::Borrowed(s);
    let mut each = Vec::new();
    for step in steps {
        match step {
            PartStep::Feature(step, words) => each.push((*step, *words)),
            PartStep::Text(step, words) => {
                if !words.iter().any(|word| text.contains(word)) && !text.contains("\\u") {
                    continue;
                }
                if let Some(upgraded) = rewrite_features(&text, &std::mem::take(&mut each))? {
                    text = upgraded.into();
                }
                if let Some(upgraded) = step(&text, applied)? {
                    text = upgraded.into();
                }
            }
        }
    }
    if let Some(upgraded) = rewrite_features(&text, &each)? {
        text = upgraded.into();
    }
    Ok(text)
}

/// [`upgrade_features`] for steps that each rewrite features one by one: `None` when they change none.
fn rewrite_features(s: &str, steps: &[solidcraft_format::FeatureStep<DocError>]) -> Result<Option<String>> {
    #[derive(serde::Deserialize)]
    struct Timeline<'a> {
        #[serde(borrow, default)]
        features: Option<&'a serde_json::value::RawValue>,
    }
    if steps.is_empty() {
        return Ok(None);
    }
    let damaged = |e: serde_json::Error| DocError::Invalid(format!("design file: {e}"));
    let timeline: Timeline = serde_json::from_str(s).map_err(damaged)?;
    // Anything but a list is refused by the reader of the features, which says so.
    let Some(list) = timeline.features.map(|f| f.get()).filter(|f| f.starts_with('[')) else { return Ok(None) };
    // As many as a design may hold at most: the header was read first.
    let features: Vec<&serde_json::value::RawValue> = serde_json::from_str(list).map_err(damaged)?;
    let mut upgraded = String::new();
    let mut copied = 0;
    for feature in features.into_iter().map(|f| f.get()) {
        let escaped = feature.contains("\\u");
        let mut due = steps.iter().filter(|(_, words)| escaped || words.iter().any(|word| feature.contains(word))).peekable();
        if due.peek().is_none() {
            continue;
        }
        let mut file = serde_json::json!({});
        file["features"] = Value::Array(vec![value_to_upgrade(feature, feature_budget(feature.len()))?]);
        for (step, _) in due {
            step(&mut file)?;
        }
        // A feature is a slice of the design's text: where it starts is how far into it it is.
        let start = feature.as_ptr() as usize - s.as_ptr() as usize;
        upgraded.push_str(&s[copied..start]);
        upgraded.push_str(&serde_json::to_string(&file["features"][0]).map_err(damaged)?);
        copied = start + feature.len();
    }
    if copied == 0 {
        return Ok(None);
    }
    upgraded.push_str(&s[copied..]);
    Ok(Some(upgraded))
}

/// The part of an older design its upgrade steps rewrite (a whole design, or one feature) as a
/// `Value`, in at most `budget` bytes of memory.
fn value_to_upgrade(s: &str, budget: usize) -> Result<Value> {
    crate::json_budget::from_str_bounded(s, budget).map_err(|e| {
        DocError::Invalid(if crate::json_budget::is_past_budget(&e) {
            format!(
                "this design is too large to open here: an older version of SolidCraft saved it, and updating it to this version's format would take more than {} MB of memory. Open it in the version that saved it, and save it as smaller designs",
                budget >> 20
            )
        } else {
            format!("not a SolidCraft design: {e}")
        })
    })
}

/// Whether a design's text says a newer build saved it, read before anything else in it is.
pub fn says_newer(text: &str) -> bool {
    #[derive(serde::Deserialize)]
    struct Says {
        format: Option<String>,
        format_pending: Option<Vec<String>>,
    }
    serde_json::from_str::<Says>(text)
        .ok()
        .and_then(|says| Some((DESIGN.version_of(&says.format?)?, says.format_pending)))
        .is_some_and(|(version, applied)| DESIGN.newer(version, applied.as_deref()).is_some())
}

/// The design validator for a design held as a `Value`, which an older design is until it is
/// upgraded: written back out as text and checked by [`stream::validate_raw_streaming`], the
/// one place a design's rules live, so an older file meets every rule a current one does. Older
/// files are the rare, slow path, so the extra serialisation costs nothing that matters.
pub(crate) fn validate_design_value(v: &Value) -> Result<()> {
    let text = serde_json::to_string(v).map_err(|e| DocError::Invalid(format!("design file: {e}")))?;
    stream::validate_raw_streaming(&text)
}

/// Clear a `cut_from` (#8979) that names no curve, or a curve that is not linked: the piece
/// stays where it is as an ordinary curve.
pub(crate) fn repair_cut_pieces(sketch: &mut solidcraft_sketch::Sketch) {
    let linked: std::collections::BTreeSet<String> = sketch.curves.iter().filter(|c| c.link.is_some()).map(|c| c.id.clone()).collect();
    for curve in &mut sketch.curves {
        if curve.cut_from.as_ref().is_some_and(|id| !linked.contains(id)) {
            curve.cut_from = None;
        }
    }
}

/// Recover a sketch pattern whose preserved `groups` / `instances[*].groups` metadata names a
/// group removed while the design was edited in an older build (which preserves unknown pattern
/// fields via `newer_file` without knowing to retire the pattern on Ungroup). Hostile/malformed
/// group metadata (empty/overlong ids, duplicates, self-pairs, incomplete mappings) is left
/// untouched so `validate_patterns` still refuses it.
pub(crate) fn repair_stale_pattern_groups(sketch: &mut solidcraft_sketch::Sketch) -> Vec<String> {
    if sketch.patterns.is_empty() && sketch.groups.iter().all(|b| b.patterns.is_empty()) {
        return Vec::new();
    }
    let group_ids: std::collections::HashSet<String> = sketch.groups.iter().map(|g| g.id.clone()).collect();
    let curve_ids: std::collections::HashSet<&str> = sketch.curves.iter().map(|c| c.id.as_str()).collect();
    let point_ids: std::collections::HashSet<&str> = sketch.points.iter().map(|p| p.id.as_str()).collect();
    let pattern_constraint_ids: std::collections::HashSet<&str> = sketch
        .constraints
        .iter()
        .filter(|c| {
            matches!(c.kind, solidcraft_sketch::ConstraintKind::PatternPoint { .. } | solidcraft_sketch::ConstraintKind::PatternRadius { .. })
        })
        .map(|c| c.id.as_str())
        .collect();
    let valid_id = |id: &str| !id.is_empty() && id.len() <= 512;
    // Retiring a pattern erases its claims. Check ownership across the whole sketch first
    // so even a missing copy claimed twice reaches normal validation unchanged.
    let mut seen_pat_ids = std::collections::HashSet::new();
    let mut claimed_copies = std::collections::HashSet::new();
    for pat in &sketch.patterns {
        if !valid_id(&pat.id) || !seen_pat_ids.insert(pat.id.as_str()) {
            return Vec::new();
        }
        for (_, copy) in pat.instances.iter().flat_map(|inst| &inst.groups) {
            if !claimed_copies.insert(copy.as_str()) {
                return Vec::new();
            }
        }
    }
    let mut stale_ids: Vec<String> = Vec::new();
    let mut claimed_cids: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for pat in &sketch.patterns {
        if !pat.patterns_groups() {
            continue;
        }
        let counts = match &pat.kind {
            solidcraft_sketch::SketchPatternKind::Circular { count, .. } => (1..=500).contains(count).then_some((*count, 1usize)),
            solidcraft_sketch::SketchPatternKind::Rectangular { count, count2, .. } => {
                ((1..=500).contains(count) && (1..=500).contains(count2) && count.checked_mul(*count2).is_some_and(|n| n <= 500))
                    .then_some((*count, *count2))
            }
        };
        let Some((n1, n2)) = counts else {
            continue;
        };
        if pat.entities.is_empty()
            || pat.entities.len() > solidcraft_sketch::CEILING_CURVES + solidcraft_sketch::CEILING_POINTS
            || pat.groups.len() > solidcraft_sketch::CEILING_CURVES
            || pat.instances.len() >= 500
            || pat.instances.len() != n1 * n2 - 1
        {
            continue;
        }
        let mut declared: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let mut shape_ok = pat.groups.iter().all(|g| valid_id(g) && declared.insert(g.as_str()));
        let mut missing_group = pat.groups.iter().any(|g| !group_ids.contains(g));
        let mut pat_cids: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let mut slots: std::collections::BTreeSet<[usize; 2]> = std::collections::BTreeSet::new();
        if shape_ok {
            for inst in &pat.instances {
                let [i, j] = inst.index;
                if i >= n1 || j >= n2 || (i == 0 && j == 0) || !slots.insert(inst.index) {
                    shape_ok = false;
                    break;
                }
                let mut mapped: std::collections::HashSet<&str> = std::collections::HashSet::new();
                for (s, c) in &inst.groups {
                    if !valid_id(s) || !valid_id(c) || s == c || !declared.contains(s.as_str()) || !mapped.insert(s.as_str()) {
                        shape_ok = false;
                        break;
                    }
                    if !group_ids.contains(s) || !group_ids.contains(c) {
                        missing_group = true;
                    }
                }
                if !shape_ok
                    || mapped.len() != declared.len()
                    || !inst.curves.iter().all(|id| valid_id(id) && curve_ids.contains(id.as_str()))
                    || !inst.points.iter().all(|(p, q)| valid_id(p) && valid_id(q) && point_ids.contains(q.as_str()))
                    || !inst.constraints.iter().all(|cid| {
                        valid_id(cid)
                            && pattern_constraint_ids.contains(cid.as_str())
                            && !claimed_cids.contains(cid.as_str())
                            && pat_cids.insert(cid.as_str())
                    })
                {
                    shape_ok = false;
                    break;
                }
            }
        }
        if shape_ok && missing_group {
            claimed_cids.extend(pat_cids);
            stale_ids.push(pat.id.clone());
        }
    }
    let mut notes: Vec<String> = Vec::new();
    if !stale_ids.is_empty() {
        let stale_set: std::collections::HashSet<String> = stale_ids.iter().cloned().collect();
        let mut drop_cids: std::collections::HashSet<String> = std::collections::HashSet::new();
        for pat in &sketch.patterns {
            if stale_set.contains(&pat.id) {
                for inst in &pat.instances {
                    drop_cids.extend(inst.constraints.iter().cloned());
                }
            }
        }
        sketch.constraints.retain(|c| {
            if drop_cids.contains(&c.id) {
                return false;
            }
            !matches!(&c.kind, solidcraft_sketch::ConstraintKind::PatternSpacing { pattern, .. } if stale_set.contains(pattern))
        });
        sketch.patterns.retain(|p| !stale_set.contains(&p.id));
        notes.extend(
            stale_ids.into_iter().map(|pid| format!("retired sketch pattern `{pid}` because a group it copied was removed in an older version")),
        );
    }
    // Also clear stale carried-pattern records preserved as opaque fields when an older build
    // either deleted the referenced pattern or opened a carrying group and saved before closing
    // it (so `validate_groups` and `close_open_groups_as_saved` can re-close and recapture intact
    // patterns cleanly). Malformed or duplicate carried-pattern metadata is left untouched so
    // `validate_groups` still rejects hostile files.
    let pat_ids: std::collections::HashSet<String> = sketch.patterns.iter().map(|p| p.id.clone()).collect();
    let mut seen_carried: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut malformed_carried = false;
    for b in &sketch.groups {
        for gp in &b.patterns {
            if !gp.is_valid_shape() || !seen_carried.insert(gp.pattern.clone()) {
                malformed_carried = true;
            }
        }
    }
    if !malformed_carried {
        for b in &mut sketch.groups {
            if b.patterns.is_empty() {
                continue;
            }
            if b.is_open() {
                b.patterns.clear();
                notes.push(format!("cleared stale carried patterns from open group `{}` saved in an older version", b.id));
                continue;
            }
            let mut removed = Vec::new();
            b.patterns.retain(|gp| {
                if pat_ids.contains(&gp.pattern) {
                    true
                } else {
                    removed.push(gp.pattern.clone());
                    false
                }
            });
            for pid in removed {
                notes.push(format!("cleared stale carried pattern `{pid}` from group `{}` after an older version removed it", b.id));
            }
        }
    }
    notes
}

/// Restore display guides without changing tangent points. A failed candidate loses only
/// its tangent data; the normal validators still check the remaining sketch strictly.
pub(crate) fn repair_spline_handles(sketch: &mut solidcraft_sketch::Sketch) -> Result<Vec<String>> {
    use solidcraft_sketch::{CurveKind, Sketch};
    use std::collections::{BTreeMap, BTreeSet};
    let splines: BTreeSet<_> = sketch.curves.iter().filter(|c| matches!(c.kind, CurveKind::Spline { .. })).map(|c| c.id.clone()).collect();
    let mut orphaned = 0;
    for curve in &mut sketch.curves {
        let mut orphan = false;
        for owner in [&mut curve.spline_handle_of, &mut curve.spline_control_polygon_of] {
            if owner.as_ref().is_some_and(|id| !splines.contains(id)) {
                *owner = None;
                orphan = true;
            }
        }
        if orphan {
            curve.construction = true;
            orphaned += 1;
        }
    }
    let mut guides = BTreeMap::<String, Vec<usize>>::new();
    let mut pairs = BTreeMap::<String, BTreeSet<(usize, usize)>>::new();
    for (i, curve) in sketch.curves.iter().enumerate() {
        if let Some(owner) = curve.spline_guide_owner() {
            guides.entry(owner.to_owned()).or_default().push(i);
            if let CurveKind::Line { a, b } = curve.kind {
                pairs.entry(owner.to_owned()).or_default().insert((a.min(b), a.max(b)));
            }
        }
    }
    let mut notes = Vec::new();
    if orphaned > 0 {
        let noun = if orphaned == 1 { "line belonged to no spline; it was" } else { "lines belonged to no spline; they were" };
        notes.push(format!("{orphaned} tangent {noun} kept as a construction line"));
    }
    let guide_snapshot: BTreeMap<_, Vec<_>> =
        guides.iter().map(|(id, indices)| (id.clone(), indices.iter().filter_map(|i| sketch.curves.get(*i).cloned()).collect())).collect();
    let original_count = sketch.curves.len();
    let mut work = 0usize;
    let mut added = Vec::new();
    let mut removed = Vec::new();
    for spline in &mut sketch.curves {
        let CurveKind::Spline { pts, handles, control, .. } = &spline.kind else { continue };
        let indices = guides.get(&spline.id).map_or(&[][..], Vec::as_slice);
        if *control || (handles.is_empty() && indices.is_empty()) {
            continue;
        }
        // Only splines the repair works on count, so a large design that loads today still loads.
        work = work.saturating_add(pts.len()).saturating_add(handles.len()).saturating_add(indices.len());
        if work > 1_000_000 {
            return Err(DocError::Invalid("spline handle repair exceeds the 1000000 work budget".into()));
        }
        // Only local points and guides are copied. Map indices in sorted order, retaining
        // invalid references as out-of-range indices for the ordinary validator to reject.
        let mut candidate = Sketch::new();
        let mut local = BTreeMap::new();
        for point in pts.iter().chain(handles) {
            if let Some(p) = sketch.points.get(*point) {
                let next = local.len();
                if let std::collections::btree_map::Entry::Vacant(entry) = local.entry(*point) {
                    entry.insert(next);
                    candidate.points.push(p.clone());
                }
            }
        }
        let map = |p| local.get(&p).copied().unwrap_or(usize::MAX);
        let mut curve = spline.clone();
        curve.kind.map_points(&map);
        candidate.curves.push(curve);
        // Guides are populated below from the immutable snapshot, not the whole sketch.
        let snapshot = guide_snapshot.get(&spline.id).map_or(&[][..], Vec::as_slice);
        for guide in snapshot {
            let mut guide = guide.clone();
            guide.kind.map_points(&map);
            candidate.curves.push(guide);
        }
        let start = added.len();
        let mut line_template = spline.clone();
        line_template.kind = CurveKind::Line { a: 0, b: 0 };
        line_template.reversed = false;
        line_template.link = None;
        line_template.centerline = false;
        line_template.fixed = false;
        line_template.infinite = false;
        for (&a, &b) in pts.iter().zip(handles) {
            if !pairs.get(&spline.id).is_some_and(|pairs| pairs.contains(&(a.min(b), a.max(b)))) {
                let mut line = line_template.clone();
                line.kind = CurveKind::Line { a, b };
                line.id = String::new();
                line.construction = true;
                line.spline_handle_of = Some(spline.id.clone());
                line.spline_control_polygon_of = None;
                let mut local_line = line.clone();
                local_line.kind.map_points(&map);
                candidate.curves.push(local_line);
                added.push(line);
            }
        }
        if candidate.validate_spline_handles().is_ok() && original_count.saturating_add(added.len()) <= solidcraft_sketch::CEILING_CURVES {
            let count = added.len() - start;
            if count > 0 {
                let noun = if count == 1 { "line; it was" } else { "lines; they were" };
                notes.push(format!("spline {} was missing {count} tangent {noun} restored", spline.id));
            }
        } else {
            added.truncate(start);
            removed.extend(indices.iter().copied());
            if let CurveKind::Spline { handles, .. } = &mut spline.kind {
                handles.clear();
            }
            notes.push(format!(
                "spline {} had invalid tangent handles; its handles and tangent lines were removed, leaving a fit-point spline",
                spline.id
            ));
        }
    }
    // Reserve against all original identities, even those about to be removed.
    let ids = sketch.fresh_ids_on_load("h", added.len()).map_err(|e| DocError::Invalid(e.to_string()))?;
    for (curve, id) in added.iter_mut().zip(ids) {
        curve.id = id;
    }
    if !removed.is_empty() {
        sketch.drop_guides_on_load(&removed);
    }
    sketch.curves.extend(added);
    Ok(notes)
}

/// The wires of a design older than format 10 saved without a coordinate `space`, as
/// `(feature, wire)` positions: [`finish_decode`] gives each the space its link implies. Nothing
/// is judged here; the validator checks the wires once the design is upgraded.
fn legacy_wire_spaces(value: &Value, version: u32) -> Vec<(usize, usize)> {
    if version >= 10 {
        return Vec::new();
    }
    let Some(features) = value.get("features").and_then(Value::as_array) else { return Vec::new() };
    let mut legacy = Vec::new();
    for (feature_index, feature) in features.iter().enumerate() {
        if feature.get("type").and_then(Value::as_str) != Some("sketch") {
            continue;
        }
        let Some(wires) = feature.get("sketch").and_then(|sketch| sketch.get("wires")).and_then(Value::as_array) else { continue };
        legacy.extend(
            wires
                .iter()
                .enumerate()
                .filter(|(_, wire)| wire.is_object() && wire.get("space").is_none())
                .map(|(wire_index, _)| (feature_index, wire_index)),
        );
    }
    legacy
}

/// The change since which every open settles which piece of a join keeps the body's name: see
/// [`Document::pieces_named_before`].
const PIECES_NAMED: &str = "join-piece-names-settled";
/// The change since which the faces of rounds have the names of today: see
/// [`Document::rounds_named_before`].
const ROUNDS_NAMED: &str = "round-face-names-settled";
/// The change since which a join made in a design stores which piece keeps the body's name.
const PIECES_STORED: &str = "join-largest-piece-keeps-name";
/// The change since which Unstitch orders its pieces by each piece itself rather than kernel face
/// order: see [`Document::unstitch_names_unsettled`].
const UNSTITCH_NAMED: &str = "unstitch-piece-order";

/// Say in `d`, read from a file of format `version`, what an older build may have left open about the
/// names of the pieces its joins split bodies into.
fn mark_piece_names(d: &mut Document, version: u32, applied: Option<&[String]>) {
    let before = |change: &str| DESIGN.predates_change(version, applied, change);
    if before(PIECES_NAMED) {
        d.pieces_named_before = true;
        d.pieces_never_asked = !before(PIECES_STORED);
    }
}

/// Record in `d`, when read from a format before [`UNSTITCH_NAMED`], the IDs of all Unstitch
/// features without explicit face picks, so opening settles each active one once against the
/// saved model and keeps suppressed or post-marker ones pending until brought back (#42831).
fn mark_unstitch_names(d: &mut Document, version: u32, applied: Option<&[String]>) {
    if DESIGN.predates_change(version, applied, UNSTITCH_NAMED) {
        for f in &d.features {
            if matches!(&f.kind, crate::FeatureKind::Unstitch { faces, .. } if faces.is_empty()) && !d.unstitch_names_unsettled.contains(&f.id) {
                d.unstitch_names_unsettled.push(f.id);
            }
        }
    }
}

/// The newest change that gives welds saved before it other beads. A later one that does so too takes this
/// one's place: a design from before either is told. This one: a weld picked over a hole in its joint is read
/// beside the hole.
const WELD_BEADS_CHANGED: &str = "weld-joint-read-beside-holes";

/// Say of `d`, just read from a design from before then, that its welds can differ in size, length, number or place:
/// their beads are built again as it opens. Only where it shows one: a suppressed weld has no bead, and one converted to
/// bodies keeps those as they were saved.
fn tell_rebuilt_welds(d: &mut Document, version: u32, applied: Option<&[String]>) {
    if !DESIGN.predates_change(version, applied, WELD_BEADS_CHANGED) {
        return;
    }
    let shown = |feature: u64| d.features.iter().any(|f| f.id == feature && !f.suppressed);
    let converted = |weld: u64| d.weld_bodies.iter().any(|b| b.weld == weld && shown(b.feature));
    if d.welds.iter().any(|w| !w.suppressed && !converted(w.id)) {
        d.load_warnings.push("Welds were built again in this version and can differ in size, length, number or place. Check them.".into());
    }
}

/// The change since which a line or circle tangent to a free-form curve touches the exact curve: see
/// [`Document::tangents_estimated`].
pub(crate) const TANGENTS_EXACT: &str = "tangent-to-exact-freeform-curve";

/// The first change of format 99 made after joint origins took a face's exact centre (#34711, which
/// saved nothing and has no change of its own): 0.70.0 has both, 0.69.0 neither.
const FACE_CENTRES_EXACT: &str = "import-closed-surface-models";

/// Leave the joint origins of `d`, read from a file of format `version`, at the face centres the
/// build that saved it had: see [`crate::joints::Assembly::keep_mesh_centres`].
pub(crate) fn keep_mesh_centres(d: &mut Document, version: u32, applied: Option<&[String]>) {
    if DESIGN.predates_change(version, applied, FACE_CENTRES_EXACT) {
        d.assembly.keep_mesh_centres();
    }
}

/// The change since which a weld's own other side says whether its toes are blended.
const OTHER_TOES_OWN: &str = "weld-other-side-blended-toes";

/// Have each weld of `d`, just read from a design from before then, keep the blended toes of its own
/// other side: it was built with the arrow side's. Only a fillet or a butt weld has any.
fn keep_blended_toes(d: &mut Document, version: u32, applied: Option<&[String]>) {
    if !DESIGN.predates_change(version, applied, OTHER_TOES_OWN) {
        return;
    }
    for weld in &mut d.welds {
        let blended = weld.settings.blend_toes;
        if let Some(other) = &mut weld.settings.other_side {
            other.blend_toes |= blended && matches!(other.weld_type.as_str(), "fillet" | "butt");
        }
    }
}

/// The change since which a resistance spot is laid across no more than a small gap between its sheets.
const SPOTS_PRESSED: &str = "weld-spots-apart";

/// Have each spot weld of `d`, just read from a design from before then, keep the spots it has across a
/// wider gap ([`crate::weld::WeldSettings::spots_apart`]). A weld that melts its sheets or has projections
/// never reads it.
fn keep_spots_apart(d: &mut Document, version: u32, applied: Option<&[String]>) {
    if !DESIGN.predates_change(version, applied, SPOTS_PRESSED) {
        return;
    }
    for weld in d.welds.iter_mut().filter(|w| w.settings.weld_type == "spot") {
        weld.settings.spots_apart = true;
    }
}

/// The last format change of 0.72.0, the release that began to unite parts of a mesh that run
/// through each other in Convert Mesh (#37394). That changed no format of its own: a design without
/// this change was converted the old way.
const MESH_PARTS_UNITED: &str = "joins-saved-as-one";

/// Have each Convert Mesh of `d`, just read from a design from before parts were united, keep them
/// apart: its later features name the body's faces by the facets they were (#40036).
fn keep_mesh_parts_apart(d: &mut Document, version: u32, applied: Option<&[String]>) {
    if !DESIGN.predates_change(version, applied, MESH_PARTS_UNITED) {
        return;
    }
    for f in &mut d.features {
        if let crate::FeatureKind::MeshConvert { method: crate::MeshConvertMethod::Standard, parts_apart, .. } = &mut f.kind {
            *parts_apart = true;
        }
    }
}

/// The change since which a body past [`crate::naming::MAX_DEPTH`] features is named from its history.
const NAMED_PAST_LIMIT: &str = "names-past-400-features";

/// Mark the features of `d`, just read from a design from before then, that can be past the limit
/// (each feature adds one to the depth at most): the pieces they split a body into keep the names
/// they were saved with ([`crate::Feature::numbered_piece_order`]).
fn keep_numbered_pieces(d: &mut Document, version: u32, applied: Option<&[String]>) {
    if DESIGN.predates_change(version, applied, NAMED_PAST_LIMIT) {
        let past = d.features.iter_mut().skip(crate::naming::MAX_DEPTH - 1);
        past.filter(|f| !matches!(f.kind, crate::FeatureKind::Sketch { .. })).for_each(|f| f.numbered_piece_order = true);
    }
}

/// Mark every Stitch of `d`, just read from a design saved before #40540 (format 105 or older),
/// so its stitched body keeps naming its faces from geometry ([`crate::Feature::geometry_face_names`],
/// #44858). Designs saved by 0.77.0 (107) and later already hold history names and stay unmarked.
fn keep_stitched_geometry_names(d: &mut Document, version: u32) {
    if version <= 105 {
        for f in &mut d.features {
            if matches!(f.kind, crate::FeatureKind::Stitch { form_seam: None, .. }) {
                f.geometry_face_names = true;
            }
        }
    }
}

/// The change since which a section link says how it is read.
const SECTIONS_READ_AS_MADE: &str = "sections-read-as-made";

/// Mark the section links of `d`, just read from a design from before they said how they are read,
/// so those made before sections were exact keep their curves (#40999).
fn mark_sampled_sections(d: &mut Document, version: u32, applied: Option<&[String]>) {
    if DESIGN.predates_change(version, applied, SECTIONS_READ_AS_MADE) {
        crate::project::mark_sampled_sections(d, version);
    }
}

/// The first change of 0.62.0 made after the areas of profiles were summed about a point of their
/// loop (#29898), which saved nothing and has no change of its own.
const PROFILES_LISTED_AS_NOW: &str = "extrude-to-sketch-point";

/// The format 0.79.0 saved, the last release that listed the cap where a circle rises a hair over a
/// line as a profile (#45523 took it out of the list and has no change of its own here).
const LAST_WITH_HAIRLINE_CAPS: u32 = 109;

/// The format 0.81.0 saved, the last release that missed a profile beside another where a side of it is
/// drawn twice. #44941 finds it and has no change of its own. It was on main while this format was
/// pending and was taken out of that release alone: a design with this number and a list of its changes is
/// from a build of main and has today's numbers, one without a list is the release's.
const LAST_MISSING_BESIDE_A_DOUBLED_SIDE: u32 = 111;

/// The change that puts the numbers saved up to then right.
const FOUND_BESIDE_A_DOUBLED_SIDE: &str = "areas-beside-a-doubled-side";

/// Give each profile that a feature of `d` picks by its number the number it has today, for a design
/// just read from before the list was as it is now, or the feature takes another one:
/// - Up to 0.61 profiles of equal size could stand in another order
///   ([`solidcraft_sketch::profile_numbers_up_to_0_61`], #16276).
/// - Up to 0.79 a hairline cap was a profile too, and moved those after it up by one
///   ([`solidcraft_sketch::profile_numbers_up_to_0_79`], #46902).
/// - Up to 0.81 a profile beside another was missing where a side of it is drawn twice, and those after
///   it stood one lower ([`solidcraft_sketch::profile_numbers_up_to_0_81`]).
///
/// What changes the list again needs a line here, or saved designs take other areas.
fn renumber_profiles(d: &mut Document, version: u32, applied: Option<&[String]>) {
    let other_order = DESIGN.predates_change(version, applied, PROFILES_LISTED_AS_NOW);
    let missing_beside = version < LAST_MISSING_BESIDE_A_DOUBLED_SIDE || version == LAST_MISSING_BESIDE_A_DOUBLED_SIDE && applied.is_none();
    let numbers_now = if other_order {
        solidcraft_sketch::profile_numbers_up_to_0_61
    } else if (1..=LAST_WITH_HAIRLINE_CAPS).contains(&version) {
        solidcraft_sketch::profile_numbers_up_to_0_79
    } else if missing_beside && DESIGN.predates_change(version, applied, FOUND_BESIDE_A_DOUBLED_SIDE) {
        solidcraft_sketch::profile_numbers_up_to_0_81
    } else {
        return;
    };
    fn by_number(pick: &crate::ProfileSel) -> bool {
        match pick {
            crate::ProfileSel::Indices { indices } => !indices.is_empty(),
            crate::ProfileSel::Mixed { picks } => picks.iter().any(by_number),
            _ => false,
        }
    }
    fn renumber(pick: &mut crate::ProfileSel, numbers: &solidcraft_sketch::ProfileNumbers) {
        match pick {
            crate::ProfileSel::Indices { indices } => {
                let gone = numbers.gone;
                // A number the older list did not have picked nothing, and is not to pick one found since.
                indices.iter_mut().for_each(|n| *n = numbers.now.get(*n).copied().unwrap_or((*n).max(gone + 1)));
                // A hairline cap picked with others is left out: it holds nothing. Alone it keeps a number
                // no profile has, and its step fails.
                if indices.iter().any(|n| *n < gone) {
                    indices.retain(|n| *n != gone);
                }
            }
            crate::ProfileSel::Mixed { picks } => picks.iter_mut().for_each(|pick| renumber(pick, numbers)),
            _ => {}
        }
    }
    // `profile_sels_mut` leaves out thin extrudes, whose wall can follow the picked profiles' outline.
    fn picks(kind: &mut crate::FeatureKind) -> Vec<(u64, &mut crate::ProfileSel)> {
        match kind {
            crate::FeatureKind::Extrude { sketch, profiles, thin: Some(_), .. } => vec![(sketch.0, profiles)],
            kind => kind.profile_sels_mut(),
        }
    }
    let mut picked = std::collections::BTreeSet::new();
    for f in &mut d.features {
        picked.extend(picks(&mut f.kind).into_iter().filter(|(_, pick)| by_number(pick)).map(|(sketch, _)| sketch));
    }
    let numbers: std::collections::BTreeMap<u64, solidcraft_sketch::ProfileNumbers> = d
        .features
        .iter()
        .filter(|f| picked.contains(&f.id))
        .filter_map(|f| match &f.kind {
            crate::FeatureKind::Sketch { sketch, .. } => Some((f.id, numbers_now(sketch))),
            _ => None,
        })
        // Where the two lists agree every number stays. One past them can be right too: the sketch is counted
        // as it is stored, and can have more areas once it is solved again.
        .filter(|(_, numbers)| !numbers.same())
        .collect();
    for (sketch, pick) in d.features.iter_mut().flat_map(|f| picks(&mut f.kind)) {
        if let Some(now) = numbers.get(&sketch) {
            renumber(pick, now);
        }
    }
    if !other_order {
        return;
    }
    let runs = d
        .features
        .iter()
        .filter(|f| picked.contains(&f.id))
        .filter_map(|f| match &f.kind {
            crate::FeatureKind::Sketch { sketch, .. } => Some((f.id, crate::old_profile_places::unsure_runs(sketch, version))),
            _ => None,
        })
        .collect();
    let mut unsure = Vec::new();
    for f in &mut d.features {
        let id = f.id;
        unsure.extend(crate::old_profile_places::unsure_picks(picks(&mut f.kind).into_iter().map(|(sketch, pick)| (id, sketch, &*pick)), &runs));
    }
    d.unsure_picks = unsure;
}

/// The change since which a two-sided extrude's caps are named by the end they close: see
/// [`crate::old_cap_names`].
const CAPS_NAMED_BY_END: &str = "two-sided-cut-cap-names";

/// Told by an upgrade step as the first field of the design it rewrote, never saved: see
/// [`Document::faces_renumbered`].
const FACES_RENUMBERED: &str = "\"faces_renumbered\":true,";
/// Told the same way by a step that could not work out the new numbers of edges picked on a patch, and left them.
const EDGES_KEPT: &str = "\"patch_edges_kept\":true,";

/// What the upgrade steps say about a design, beside what they change in it.
pub(crate) struct Told {
    faces_renumbered: bool,
    edges_kept: bool,
}

impl Told {
    fn take(v: &mut Value) -> Told {
        let mut has = |key: &str| v.as_object_mut().is_some_and(|design| design.remove(key).is_some());
        Told { faces_renumbered: has("faces_renumbered"), edges_kept: has("patch_edges_kept") }
    }

    fn tell(&self, d: &mut Document) {
        d.faces_renumbered = self.faces_renumbered;
        if self.edges_kept {
            d.load_warnings.push(
                "The edges picked on a Patch by an older version could not be matched to its edges now. Check the features and joints on it, and pick their edges again where needed."
                    .into(),
            );
        }
    }
}

/// Upgrade a design's JSON.
pub(crate) fn upgrade(v: &mut Value, version: u32, applied: Option<&[String]>) -> Result<Told> {
    Told::take(v);
    DESIGN.upgrade(v, version, applied)?;
    Ok(Told::take(v))
}

/// The upgrade, the validator, the typed record and its point clouds alone: what a piece of a design must pass by
/// itself ([`crate::newer_file`]), with nothing else in the file for it to refer to.
pub(crate) fn check_piece(mut v: Value, version: u32, applied: Option<&[String]>) -> Result<()> {
    // Each drawing is a record of its own family, read by its own rules, numbers and all.
    take_drawings(&mut v, None)?;
    upgrade(&mut v, version, applied)?;
    validate_design_value(&v)?;
    let d: Document = serde_json::from_value(v).map_err(|e| DocError::Invalid(format!("design file: {e}")))?;
    check_typed_numbers(&d)?;
    check_point_clouds(&d)
}

/// Every point cloud is whole, but for the numbers a container's reader still has to read
/// ([`crate::render_resources::ContainerParts::defer_point_cloud_complex`]).
fn check_point_clouds(d: &Document) -> Result<()> {
    crate::point_cloud::check_all_for_read(&d.point_clouds, !crate::render_resources::defer_point_cloud_complex())
}

/// A design's JSON, its format taken out, as the document it holds.
pub(crate) fn decode(
    mut v: Value,
    version: u32,
    applied: Option<&[String]>,
    drawing_text: Option<&[&serde_json::value::RawValue]>,
) -> Result<Document> {
    // Each drawing is a record of its own family, read by its own rules, numbers and all.
    let drawings = take_drawings(&mut v, drawing_text)?;
    let legacy_wires = legacy_wire_spaces(&v, version);
    let told = upgrade(&mut v, version, applied)?;
    let unit_words = solidcraft_format::take_names(&mut v, UNIT_WORD_PARAMS, "design")?.unwrap_or_default();
    let recovered = solidcraft_format::take_names(&mut v, "recovered_unit_word_params", "design")?.unwrap_or_default();
    validate_design_value(&v)?;
    let mut d: Document = serde_json::from_value(v).map_err(|e| DocError::Invalid(format!("design file: {e}")))?;
    told.tell(&mut d);
    finish_decode(d, drawings, legacy_wires, &unit_words, &recovered)
}

fn finish_decode(
    mut d: Document,
    drawings: Vec<crate::drawing::Drawing>,
    legacy_wires: Vec<(usize, usize)>,
    unit_words: &[String],
    recovered: &[String],
) -> Result<Document> {
    check_typed_numbers(&d)?;
    settle_links(&mut d);
    let mut legacy_by_feature = std::collections::BTreeMap::<usize, Vec<usize>>::new();
    for (feature, wire) in legacy_wires {
        legacy_by_feature.entry(feature).or_default().push(wire);
    }
    for (feature_index, wire_indices) in legacy_by_feature {
        if let Some(crate::Feature { kind: crate::FeatureKind::Sketch { sketch, .. }, .. }) = d.features.get_mut(feature_index) {
            let mut spaces = std::collections::BTreeMap::new();
            for link in &sketch.links {
                spaces.entry(link.id.as_str()).or_insert_with(|| solidcraft_sketch::WireSpace::from_legacy_link(link));
            }
            for wire_index in wire_indices {
                if let Some(wire) = sketch.wires.get_mut(wire_index) {
                    wire.space = wire.link.as_deref().and_then(|id| spaces.get(id)).copied().unwrap_or_default();
                }
            }
        }
    }
    if d.features.len() > crate::document::MAX_FEATURES
        || d.params.len() > crate::document::MAX_PARAMS
        || d.components.len() > crate::document::MAX_FEATURES
        || d.timeline_groups.len() > crate::document::MAX_FEATURES
        || d.timeline_groups
            .iter()
            .any(|group| group.features.len() > crate::document::MAX_FEATURES || group.joints.len() > crate::document::MAX_FEATURES)
    {
        return Err(DocError::Invalid("document too large".into()));
    }
    check_point_clouds(&d)?;
    let feature_ids: std::collections::BTreeSet<_> = d.features.iter().map(|feature| feature.id).collect();
    let mut group_ids = std::collections::BTreeSet::new();
    let mut grouped_features = std::collections::BTreeSet::new();
    let joint_ids: std::collections::BTreeSet<_> = d.assembly.joints.iter().map(|joint| joint.id).collect();
    let mut grouped_joints = std::collections::BTreeSet::new();
    // A folder entry naming a feature or joint the design doesn't have, or one a folder already
    // holds, is dropped, and the design opens: folders only group the timeline, so nothing else
    // is lost. Editing a feature inside a folder used to leave such entries (#9373).
    for group in &mut d.timeline_groups {
        group.joints.retain(|joint| joint_ids.contains(joint) && grouped_joints.insert(*joint));
        group.features.retain(|feature| feature_ids.contains(feature) && grouped_features.insert(*feature));
    }
    for group in &d.timeline_groups {
        if group.name.trim().is_empty() || group.name.chars().count() > 128 || !group_ids.insert(group.id) {
            return Err(DocError::Invalid("damaged design: invalid timeline folder".into()));
        }
        if group.parent.is_some_and(|parent| parent == group.id) {
            return Err(DocError::Invalid("damaged design: timeline folder cannot contain itself".into()));
        }
    }
    // Each folder's chain of parents ends at the top, walked once: a chain stops at a folder
    // already known to end there. Walking every chain with a search per step took minutes on a
    // design with 10 000 nested folders.
    let parents: std::collections::BTreeMap<crate::ids::ObjectId, Option<crate::ids::ObjectId>> =
        d.timeline_groups.iter().map(|g| (g.id, g.parent)).collect();
    let mut ends = std::collections::BTreeSet::new();
    for group in &d.timeline_groups {
        if group.parent.is_some_and(|parent| !group_ids.contains(&parent)) {
            return Err(DocError::Invalid("damaged design: timeline folder has an unknown parent".into()));
        }
        let mut chain = std::collections::BTreeSet::new();
        let mut current = Some(group.id);
        while let Some(id) = current.filter(|id| !ends.contains(id)) {
            if !chain.insert(id) {
                return Err(DocError::Invalid("damaged design: cyclic timeline folders".into()));
            }
            current = parents.get(&id).copied().flatten();
        }
        ends.extend(chain);
    }
    if let Some(id) = crate::non_contiguous_timeline_group(&d.features, &d.timeline_groups) {
        return Err(DocError::Invalid(format!("damaged design: timeline folder {id} is not contiguous")));
    }
    // Every occurrence whose placement is not a rigid motion within range, by name.
    let unplaced: Vec<String> = d.occurrences.iter().filter(|o| !crate::is_placement(&o.transform)).map(|o| format!("`{}`", o.name)).collect();
    if !unplaced.is_empty() {
        return Err(DocError::Invalid(format!(
            "damaged design: {} not placed by a rigid motion within 1e9 mm: {}",
            if unplaced.len() == 1 { "an occurrence is" } else { "occurrences are" },
            unplaced.join(", ")
        )));
    }
    let bad_base: Vec<String> = d
        .occurrences
        .iter()
        .filter(|o| o.base_transform.as_ref().is_some_and(|m| !crate::is_placement(m)))
        .map(|o| format!("`{}`", o.name))
        .collect();
    if !bad_base.is_empty() {
        return Err(DocError::Invalid(format!(
            "damaged design: {} an invalid base placement: {}",
            if bad_base.len() == 1 { "an occurrence has" } else { "occurrences have" },
            bad_base.join(", ")
        )));
    }
    for j in &d.assembly.joints {
        if j.base_values.as_ref().is_some_and(|v| v.len() > 64) || j.base_exprs.len() > 64 {
            return Err(DocError::Invalid(format!("damaged design: joint `{}` has too many base values", j.name)));
        }
        if j.base_values.as_ref().is_some_and(|v| v.iter().any(|x| !x.is_finite() || x.abs() > MAX_REAL)) {
            return Err(DocError::Invalid(format!("damaged design: joint `{}` has an out-of-range base value", j.name)));
        }
    }
    for study in &d.assembly.studies {
        if study.configs.len() > 256 {
            return Err(DocError::Invalid(format!("damaged design: motion study `{}` has too many configuration keys", study.name)));
        }
        if study.params.len() > 1024 {
            return Err(DocError::Invalid(format!("damaged design: motion study `{}` has too many parameter keys", study.name)));
        }
        for cfg in &study.configs {
            if cfg.config.trim().is_empty() || cfg.config.len() > 128 {
                return Err(DocError::Invalid(format!("damaged design: motion study `{}` has an invalid configuration key", study.name)));
            }
        }
        if study.configs.windows(2).any(|w| w[1].step < w[0].step) {
            return Err(DocError::Invalid(format!("damaged design: motion study `{}` has out-of-order configuration keys", study.name)));
        }
        for param in &study.params {
            if param.name.trim().is_empty() || param.name.len() > 128 || param.value.trim().is_empty() || param.value.len() > 4096 {
                return Err(DocError::Invalid(format!("damaged design: motion study `{}` has an invalid parameter key", study.name)));
            }
        }
        if study.params.windows(2).any(|w| w[1].step < w[0].step) {
            return Err(DocError::Invalid(format!("damaged design: motion study `{}` has out-of-order parameter keys", study.name)));
        }
        for key in &study.keys {
            if key.exprs.len() > key.points.len() {
                return Err(DocError::Invalid(format!("damaged design: motion study `{}` has more expressions than points", study.name)));
            }
            if key.exprs.iter().flatten().any(|e| e.len() > 4096) {
                return Err(DocError::Invalid(format!("damaged design: motion study `{}` has an overly long expression", study.name)));
            }
            let max_segments = key.points.len().saturating_sub(1);
            if key.easings.len() > max_segments {
                return Err(DocError::Invalid(format!("damaged design: motion study `{}` has more easings than segments", study.name)));
            }
            if key.curves.len() > max_segments {
                return Err(DocError::Invalid(format!("damaged design: motion study `{}` has more curve formulas than segments", study.name)));
            }
            if key.curves.iter().flatten().any(|e| e.len() > 4096) {
                return Err(DocError::Invalid(format!("damaged design: motion study `{}` has an overly long curve formula", study.name)));
            }
        }
    }
    if !all_unique(d.features.iter().map(|f| f.id))
        || !all_unique(d.components.iter().map(|c| c.id))
        || !all_unique(d.occurrences.iter().map(|o| o.id))
        || !all_unique(d.configs.rows.iter().map(|r| r.id))
    {
        return Err(DocError::Invalid("damaged design: duplicate feature, component, occurrence or configuration row id".into()));
    }
    let component_ids: std::collections::BTreeSet<_> = d.components.iter().map(|component| component.id).chain(std::iter::once(0)).collect();
    // A 3D constraint that no longer checks out (it names a fit point its curve no longer has)
    // is dropped rather than refusing the design (#10608); damaged ids still refuse it.
    for feature in &mut d.features {
        if let crate::FeatureKind::Sketch { sketch, .. } = &mut feature.kind {
            for note in repair_stale_pattern_groups(sketch) {
                d.load_warnings.push(format!("{}: {note}", feature.name));
            }
        }
        if let crate::FeatureKind::Sketch { sketch, .. } = &mut feature.kind
            && sketch.validate_wires().is_ok()
        {
            sketch.prune_wire_constraints();
        }
        // A group saved open for editing its contents (the design saved while its sketch was
        // edited) opens closed, its members as the file lists them: no sketch is edited in a
        // design just opened.
        if let crate::FeatureKind::Sketch { sketch, .. } = &mut feature.kind
            && sketch.validate_patterns().is_ok()
            && sketch.validate_groups().is_ok()
        {
            sketch.close_open_groups_as_saved();
        }
    }
    for feature in &mut d.features {
        if let crate::FeatureKind::Sketch { sketch, .. } = &mut feature.kind {
            repair_cut_pieces(sketch);
            for note in repair_spline_handles(sketch)? {
                d.load_warnings.push(format!("{}: {note}", feature.name));
            }
        }
        // A circular symmetry that is not the cage's own is turned off: the Form opens without it.
        if let crate::FeatureKind::Form { definition, .. } = &mut feature.kind
            && let Some(note) = definition.turn_off_mismatched_symmetry()
        {
            d.load_warnings.push(format!("{}: {note}", feature.name));
        }
    }
    // Sizes that vary, or of a pick's own, which an older build edited the feature around, are dropped.
    let dropped = crate::pick_distances::settle(&mut d);
    d.load_warnings.extend(dropped);
    for feature in &d.features {
        if let crate::FeatureKind::Sketch { sketch, .. } = &feature.kind {
            sketch.validate_freeform_offsets().map_err(|e| DocError::Invalid(format!("damaged design: {e}")))?;
            sketch.validate_freeform_chain_offsets().map_err(|e| DocError::Invalid(format!("damaged design: {e}")))?;
            sketch.validate_wires().map_err(|e| DocError::Invalid(format!("damaged design: {e}")))?;
            sketch.validate_wire_constraints().map_err(|e| DocError::Invalid(format!("damaged design: {e}")))?;
            sketch.validate_patterns().map_err(|e| DocError::Invalid(format!("damaged design: {e}")))?;
            sketch.validate_groups().map_err(|e| DocError::Invalid(format!("damaged design: {e}")))?;
            sketch.validate_periodic_splines().map_err(|e| DocError::Invalid(format!("damaged design: {e}")))?;
            sketch.validate_spline_knots().map_err(|e| DocError::Invalid(format!("damaged design: {e}")))?;
            sketch.validate_spline_handles().map_err(|e| DocError::Invalid(format!("damaged design: {e}")))?;
        }
        if let crate::FeatureKind::BodyTransfer { from, to, .. } = &feature.kind
            && [from, to].into_iter().any(|id| !component_ids.contains(id))
        {
            return Err(DocError::Invalid("damaged design: body transfer references an unknown component".into()));
        }
        if let crate::FeatureKind::BodyTransfer { to, .. } = &feature.kind
            && feature.component != *to
        {
            return Err(DocError::Invalid("damaged design: body transfer owner must match its destination".into()));
        }
        if let Some(frame) = &feature.profile_frame
            && !crate::is_placement(frame)
        {
            return Err(DocError::Invalid(format!("damaged design: feature `{}` has an invalid profile frame", feature.name)));
        }
        if let crate::FeatureKind::CapturePosition { moves, joints } = &feature.kind {
            if moves.len() > crate::MAX_PLACEMENTS || joints.len() > crate::MAX_PLACEMENTS {
                return Err(DocError::Invalid(format!("damaged design: feature `{}` has too many captured entries", feature.name)));
            }
            for m in moves {
                if let Some(rot) = &m.rotation
                    && (!crate::is_placement(rot) || rot[3][..3].iter().any(|v| v.abs() >= 1e-9))
                {
                    return Err(DocError::Invalid(format!("damaged design: feature `{}` has an invalid captured rotation", feature.name)));
                }
                if let Some(axis) = m.rotate_axis
                    && axis.iter().any(|v| !v.is_finite())
                {
                    return Err(DocError::Invalid(format!("damaged design: feature `{}` has an invalid rotation axis", feature.name)));
                }
                if let Some(path) = &m.path
                    && path.len() > crate::MAX_PLACEMENT_DEPTH + 1
                {
                    return Err(DocError::Invalid(format!(
                        "damaged design: feature `{}` has a placement path deeper than {}",
                        feature.name,
                        crate::MAX_PLACEMENT_DEPTH
                    )));
                }
            }
            for cj in joints {
                if cj.values.len() > 64 || cj.exprs.len() > 64 {
                    return Err(DocError::Invalid(format!("damaged design: feature `{}` has too many captured joint values", feature.name)));
                }
                if cj.values.iter().any(|v| !v.is_finite() || v.abs() > MAX_REAL) {
                    return Err(DocError::Invalid(format!("damaged design: feature `{}` has an out-of-range captured joint value", feature.name)));
                }
            }
        }
    }
    crate::format_offsets::validate_typed(&d)?;
    // `next_id` is trusted by nothing: a hand-edited or generated file may omit it or leave it stale,
    // and the next feature, component or occurrence would then reuse an id that is already taken.
    // Raised before `normalise`, which adds the occurrences older designs lack under new ids.
    let largest =
        d.features.iter().map(|f| f.id).chain(d.components.iter().map(|c| c.id)).chain(d.occurrences.iter().map(|o| o.id)).max().unwrap_or(0);
    let floor = largest.checked_add(1).ok_or_else(|| DocError::Invalid("damaged design: the id space is exhausted".into()))?;
    d.next_id = d.next_id.max(floor).max(1);
    // Repair saved user parameter groups before they contribute to `next_item_id`, so bogus or
    // exhausted group ids (such as `u64::MAX` / `u64::MAX - 1`) are dropped with a warning while
    // valid group ids still raise the shared counter floor before `normalise` allocates new ids.
    d.validate_user_parameter_groups();
    // These lists used to allocate independently. Keep their existing identities, but never
    // let a later deletion make them available again after loading an older design.
    d.next_id = d.next_item_id()?;
    mint_plate_keys(&mut d)?;
    // Fill in what older designs (and hand-edited files) may lack; a no-op otherwise.
    normalise(&mut d, unit_words)?;
    d.recover_unit_word_params(recovered)?;
    warn_thousands_separators(&mut d);
    for drawing in &drawings {
        d.load_warnings.extend(drawing.load_warnings.iter().cloned());
    }
    for (name, count) in crate::weld_standard_unknown::named(&d.welds) {
        d.load_warnings.push(format!(
            "Weld symbol standard \"{name}\" is not known to this version (welds: {count}): built without their symbol and held to ISO limits. Saving keeps the name"
        ));
    }
    d.drawings = crate::drawing::in_design(drawings).map_err(|e| DocError::Invalid(format!("damaged design: {e}")))?;
    // A drawing's sketch with a group saved open opens with it closed, as the design's do.
    for drawing in &mut d.drawings {
        if drawing.sketches.iter().any(|r| r.sketch.open_group_now().is_some()) {
            for r in &mut std::sync::Arc::make_mut(drawing).sketches {
                if r.sketch.open_group_now().is_some() {
                    std::sync::Arc::make_mut(r).sketch.close_open_groups_as_saved();
                }
            }
        }
    }
    d.format = format_string(FORMAT);
    d.format_pending = pending_names();
    Ok(d)
}

/// A value saved as `2 500 mm` or `1,000.5` is still read as the product it was built with, and
/// the design says so: it may have been typed as a number with a thousands separator.
fn warn_thousands_separators(d: &mut Document) {
    /// Most values named one by one.
    const NAMED: usize = 20;
    let cells = d.configs.columns.iter().enumerate().filter_map(|(i, c)| match c {
        crate::config::Column::Param(name) => Some((i, name)),
        _ => None,
    });
    let cells = cells.flat_map(|(i, name)| {
        d.configs.rows.iter().filter_map(move |r| Some((format!("{name} in configuration {}", r.name), r.cells.get(i)?.clone(), name)))
    });
    let found: Vec<String> = d
        .param_defs()
        .into_iter()
        .map(|p| (p.name.clone(), p.expr, p.name))
        .chain(cells.map(|(at, value, name)| (at, value, name.clone())))
        .filter(|(_, _, name)| d.text_param(name).is_none())
        .filter_map(|(at, value, _)| crate::expr::thousands_separator(&value).map(|why| format!("{at}: {why}")))
        .collect();
    let more = found.len().saturating_sub(NAMED);
    d.load_warnings.extend(found.into_iter().take(NAMED));
    if more > 0 {
        d.load_warnings.push(format!("{more} more values read as a product where a thousands separator may have been meant"));
    }
}

/// Gives every Tab and Slot plate pick without a key one, as `next_id` is made safe above: a
/// hand-edited or generated file may leave keys out or `next_plate_key` stale. Runs on every load,
/// not as a format step. A keyless pick takes the next key in list order, tab plates first, and
/// `next_plate_key` ends one past the largest key, so no key is handed out twice. Duplicate keys
/// are left for the rebuild to report.
fn mint_plate_keys(d: &mut Document) -> Result<()> {
    let exhausted = || DocError::Invalid("damaged design: the plate key space of a tab and slot is exhausted".into());
    for feature in &mut d.features {
        let crate::FeatureKind::TabSlot { tab_plates, slot_plates, next_plate_key, .. } = &mut feature.kind else { continue };
        let largest = tab_plates.iter().chain(slot_plates.iter()).filter_map(|p| p.key).max();
        let mut next = match largest {
            Some(k) => k.checked_add(1).ok_or_else(exhausted)?,
            None => 1,
        }
        .max(*next_plate_key);
        for pick in tab_plates.iter_mut().chain(slot_plates.iter_mut()).filter(|p| p.key.is_none()) {
            pick.key = Some(next);
            next = next.checked_add(1).ok_or_else(exhausted)?;
        }
        *next_plate_key = next;
    }
    Ok(())
}

/// Take a plain JSON design's drawings out of its JSON and read each, before the design's own
/// rules see anything: a drawing this build can't read refuses the design, never dropped.
fn take_drawings(v: &mut Value, text: Option<&[&serde_json::value::RawValue]>) -> Result<Vec<crate::drawing::Drawing>> {
    let Some(list) = v.as_object_mut().and_then(|o| o.remove("drawings")) else { return Ok(Vec::new()) };
    let Value::Array(list) = list else { return Err(DocError::Invalid("damaged design: `drawings` is not a list".into())) };
    crate::drawing::check_count(list.len()).map_err(|e| DocError::Invalid(format!("damaged design: {e}")))?;
    list.into_iter()
        .enumerate()
        .map(|(i, drawing)| {
            let text = text.and_then(|records| records.get(i)).map(|raw| raw.get());
            crate::drawing::Drawing::read_value(drawing, text).map_err(|e| DocError::Invalid(format!("drawing {}: {e}", i + 1)))
        })
        .collect()
}

/// What a design file says its links keep, and the poses it has, made what this build would
/// have written: a design file is not trusted, and every command reads these records as sound.
///
/// - A component a link keeps is inside the linked one and is no linked component itself; an
///   occurrence it keeps is of such a component, in the linked one or in another such; each is
///   kept by one link.
/// - A flexible occurrence is an occurrence of the linked component, and a joint it has from
///   the linked design is on it with both sides; an inner occurrence the design holds still is
///   one the link keeps.
/// - A pose is for a flexible occurrence and an occurrence its link keeps, or for two
///   occurrences one link keeps (the linked design's own pose), under occurrences the same
///   link keeps, and is a placement. The poses are in order, one for each copy.
///
/// A record that is none of that is dropped, not the design refused: Update Links writes what a
/// link keeps again, and a pose is where joints last put something, which the next solve works
/// out again.
fn settle_links(d: &mut Document) {
    use std::collections::{HashMap, HashSet};
    if d.assembly.poses.is_empty() && d.links.values().all(|link| link.tree.is_none()) {
        return;
    }
    let parents: HashMap<u64, u64> = d.components.iter().map(|c| (c.id, c.parent)).collect();
    let linked: HashSet<u64> = d.links.keys().copied().collect();
    let placed: HashMap<u64, (u64, u64)> = d.occurrences.iter().map(|o| (o.id, (o.component, o.parent))).collect();
    let sides: HashMap<u64, (u64, u64)> = d.assembly.joints.iter().map(|j| (j.id, (j.a.occurrence, j.b.occurrence))).collect();
    let within = |component: u64, top: u64| {
        let mut at = component;
        for _ in 0..=crate::MAX_PLACEMENT_DEPTH {
            match parents.get(&at) {
                Some(parent) if *parent == top => return true,
                Some(parent) if *parent != 0 && *parent != at => at = *parent,
                _ => return false,
            }
        }
        false
    };
    // Each kept occurrence, with the linked component that keeps it; each flexible occurrence.
    let mut keeper: HashMap<u64, u64> = HashMap::new();
    let mut flexible: HashSet<u64> = HashSet::new();
    let (mut components, mut joints): (HashSet<u64>, HashSet<u64>) = (HashSet::new(), HashSet::new());
    for (top, link) in &mut d.links {
        let Some(tree) = link.tree.as_mut() else { continue };
        tree.components.retain(|_, c| *c != *top && !linked.contains(c) && within(*c, *top) && components.insert(*c));
        let mine: HashSet<u64> = tree.components.values().copied().collect();
        tree.occurrences.retain(|_, o| {
            placed.get(o).is_some_and(|(component, parent)| mine.contains(component) && (parent == top || mine.contains(parent)))
                && !keeper.contains_key(o)
                && {
                    keeper.insert(*o, *top);
                    true
                }
        });
        tree.fixed.retain(|o| keeper.get(o) == Some(top));
        tree.nested.retain(|o| keeper.get(o) == Some(top));
        tree.flexible.retain(|occurrence, _| placed.get(occurrence).is_some_and(|(component, _)| component == top));
        for (occurrence, own) in &mut tree.flexible {
            own.retain(|_, joint| sides.get(joint) == Some(&(*occurrence, *occurrence)) && joints.insert(*joint));
            flexible.insert(*occurrence);
        }
    }
    let of = |occurrence: u64| placed.get(&occurrence).map(|(component, _)| *component);
    d.assembly.poses.retain(|p| {
        let kept = keeper.get(&p.inner);
        crate::is_placement(&p.transform)
            && kept.is_some()
            && p.through.len() <= crate::MAX_PLACEMENT_DEPTH
            && p.through.iter().all(|under| keeper.get(under) == kept)
            && ((flexible.contains(&p.occurrence) && of(p.occurrence) == kept.copied()) || keeper.get(&p.occurrence) == kept)
    });
    d.assembly.order_poses();
    d.assembly.poses.truncate(crate::MAX_PLACEMENTS);
}

fn all_unique(ids: impl Iterator<Item = u64>) -> bool {
    let mut seen = std::collections::BTreeSet::new();
    ids.into_iter().all(|id| seen.insert(id))
}

fn validate_emboss_face(target: &Value) -> Result<()> {
    let invalid = || DocError::Invalid("damaged design: an emboss face needs a bounded body name and three finite coordinates".into());
    let object = target.as_object().ok_or_else(invalid)?;
    if object.keys().any(|key| !matches!(key.as_str(), "body" | "at" | "path" | "author_path")) {
        return Err(invalid());
    }
    let body = object.get("body").and_then(Value::as_str).ok_or_else(invalid)?;
    let point = object.get("at").and_then(Value::as_array).ok_or_else(invalid)?;
    if body.trim().is_empty()
        || body.len() > 512
        || body.chars().any(char::is_control)
        || point.len() != 3
        || point.iter().any(|coordinate| coordinate.as_f64().is_none_or(|number| !number.is_finite() || number.abs() > MAX_REAL))
    {
        return Err(invalid());
    }
    for path in ["path", "author_path"].into_iter().filter_map(|key| object.get(key)) {
        let path = path.as_array().ok_or_else(invalid)?;
        if path.len() > 64 {
            return Err(invalid());
        }
        let mut ids = std::collections::BTreeSet::new();
        for id in path {
            let id = id.as_u64().filter(|id| *id != 0).ok_or_else(invalid)?;
            if !ids.insert(id) {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

/// Largest coordinate or size a design may hold (mm): a kilometre-scale part is already far
/// outside what the kernel's tolerances serve.
pub const MAX_REAL: f64 = 1e9;

/// The range check again, on the typed design: an integer such as `9223372036854775808` passes
/// the validator in the file (ids and counters are integers and may be large), but once it
/// lands in a coordinate or size it is a float, and floats are written as floats. Integer fields
/// (ids, counters, indexes) stay integers and are never limited, so the field's type decides
/// what is checked, not its name.
fn check_typed_numbers(d: &Document) -> Result<()> {
    crate::json_budget::check_typed_design_numbers(d)
}

/// Feature input names and component occurrences, which format 1 files may predate, and new
/// names for the parameters an upgrade found named after what are now units (`unit_words`).
fn normalise(d: &mut Document, unit_words: &[String]) -> Result<()> {
    d.normalise_component_color_indices()?;
    d.name_all_feature_inputs();
    d.place_unplaced_components()?;
    d.rename_unit_word_params(unit_words)
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_geom::prelude::*;

    fn tangent_line_fixture() -> (Document, solidcraft_sketch::Sketch) {
        use solidcraft_sketch::{CurveKind, Sketch};
        let mut sketch = Sketch::new();
        // Keep the issue's point ordering and line orientation, using synthetic coordinates.
        for n in 1..=15 {
            sketch.add_point(cad_values::Vec2::new(n as f64, (n * n) as f64), None).unwrap();
        }
        sketch
            .add_curve(
                CurveKind::Spline {
                    pts: vec![9, 8, 3, 4, 5, 6],
                    handles: vec![10, 11, 15, 12, 13, 14],
                    degree: 3,
                    control: false,
                    periodic: false,
                    nurbs: None,
                },
                Some("s1"),
            )
            .unwrap();
        for (n, a, b) in [(1, 9, 10), (2, 8, 11), (3, 3, 15), (4, 4, 12), (5, 5, 13), (6, 14, 6)] {
            let line = sketch.add_line_pts(a, b, Some(&format!("h{n}"))).unwrap();
            sketch.curves[line].construction = true;
            sketch.curves[line].spline_handle_of = Some("s1".into());
        }
        let mut doc = Document::new("Tangent repair");
        doc.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: sketch.clone() }, Some("Sketch3"))
            .unwrap();
        (doc, sketch)
    }

    #[test]
    fn loading_restores_a_missing_spline_tangent_line_without_changing_the_curve() {
        use solidcraft_sketch::CurveKind;
        let (doc, expected) = tangent_line_fixture();
        let mut json = serde_json::to_value(doc).unwrap();
        json["features"][0]["sketch"]["curves"].as_array_mut().unwrap().retain(|c| c["id"] != "h3");
        let loaded = read(&json.to_string()).unwrap();
        assert_eq!(loaded.load_warnings, ["Sketch3: spline s1 was missing 1 tangent line; it was restored"]);
        let crate::FeatureKind::Sketch { sketch, .. } = &loaded.features[0].kind else { panic!("sketch") };
        sketch.validate_spline_handles().unwrap();
        assert!(
            sketch
                .curves
                .iter()
                .any(|c| c.construction && c.spline_handle_of.as_deref() == Some("s1") && matches!(c.kind, CurveKind::Line { a: 3, b: 15 }))
        );
        let sample = |sketch: &solidcraft_sketch::Sketch, t| {
            let CurveKind::Spline { pts, handles, .. } = &sketch.curves[0].kind else { panic!("spline") };
            let pts: Vec<_> = pts.iter().map(|p| sketch.point(*p).unwrap()).collect();
            let handles: Vec<_> = handles.iter().map(|p| sketch.point(*p).unwrap()).collect();
            solidcraft_sketch::spline_point_with_handles(&pts, &handles, false, t)
        };
        for n in 0..=100 {
            assert_eq!(sample(sketch, n as f64 / 100.0), sample(&expected, n as f64 / 100.0));
        }
        assert!(read(&serde_json::to_string(&loaded).unwrap()).unwrap().load_warnings.is_empty());
    }

    #[test]
    fn repair_multiple_splines_and_surviving_guides() {
        let (_, mut sketch) = tangent_line_fixture();
        let mut second = sketch.curves[0].clone();
        second.id = "s2".into();
        sketch.curves.push(second);
        sketch.curves.retain(|c| c.id != "h1" && c.id != "h3");
        let surviving = sketch.curves.iter().find(|c| c.id == "h2").unwrap().clone();
        let constraint = sketch.add_constraint(solidcraft_sketch::ConstraintKind::Horizontal { l: 1 }, None).unwrap();
        let notes = repair_spline_handles(&mut sketch).unwrap();
        assert_eq!(notes.len(), 2);
        sketch.validate_spline_handles().unwrap();
        assert!(sketch.curves.contains(&surviving));
        assert!(sketch.constraints.iter().any(|c| c.id == constraint));
        let ids: std::collections::BTreeSet<_> = sketch.curves.iter().map(|c| &c.id).collect();
        assert_eq!(ids.len(), sketch.curves.len());
    }

    #[test]
    fn cut_from_round_trips_and_an_orphan_is_cleared() {
        let (_, mut sketch) = tangent_line_fixture();
        let mut piece = sketch.curves[1].clone();
        piece.id = "piece".into();
        piece.cut_from = Some("missing".into());
        sketch.curves.push(piece);
        let mut source = sketch.curves[1].clone();
        source.id = "src".into();
        source.link = Some("k1".into());
        sketch.curves.push(source);
        let mut live = sketch.curves[1].clone();
        live.id = "live".into();
        live.cut_from = Some("src".into());
        sketch.curves.push(live);
        let text = serde_json::to_string(&sketch).unwrap();
        let back: solidcraft_sketch::Sketch = serde_json::from_str(&text).unwrap();
        assert_eq!(back.curves.iter().find(|c| c.id == "live").unwrap().cut_from.as_deref(), Some("src"));
        repair_cut_pieces(&mut sketch);
        let by = |id: &str| sketch.curves.iter().find(|c| c.id == id).unwrap().cut_from.clone();
        assert_eq!(by("piece"), None);
        assert_eq!(by("live").as_deref(), Some("src"));
    }

    #[test]
    fn repair_periodic_and_orphan_guides() {
        let (_, mut sketch) = tangent_line_fixture();
        if let solidcraft_sketch::CurveKind::Spline { pts, periodic, .. } = &mut sketch.curves[0].kind {
            pts.push(pts[0]);
            *periodic = true;
        }
        sketch.curves.retain(|c| c.id != "h3");
        let mut orphan = sketch.curves[1].clone();
        orphan.id = "orphan".into();
        orphan.spline_handle_of = Some("missing".into());
        sketch.curves.push(orphan);
        let notes = repair_spline_handles(&mut sketch).unwrap();
        assert_eq!(notes.len(), 2);
        sketch.validate_spline_handles().unwrap();
        let orphan = sketch.curves.iter().find(|c| c.id == "orphan").unwrap();
        assert!(orphan.construction && orphan.spline_guide_owner().is_none());
    }

    #[test]
    fn repair_twenty_thousand_small_splines() {
        let (_, mut sketch) = tangent_line_fixture();
        let template = sketch.curves.clone();
        sketch.curves.clear();
        for n in 0..20_000 {
            let owner = format!("s{n}");
            for (i, curve) in template.iter().enumerate() {
                if i == 3 {
                    continue;
                }
                let mut curve = curve.clone();
                curve.id = if i == 0 { owner.clone() } else { format!("guide{n}_{i}") };
                if i != 0 {
                    curve.spline_handle_of = Some(owner.clone());
                }
                sketch.curves.push(curve);
            }
        }
        assert_eq!(repair_spline_handles(&mut sketch).unwrap().len(), 20_000);
        sketch.validate_spline_handles().unwrap();
    }

    #[test]
    fn newer_file_save_keeps_repairs_and_unknown_curve_fields() {
        let (doc, _) = tangent_line_fixture();
        let mut raw = serde_json::to_value(doc).unwrap();
        raw["format"] = serde_json::json!(DESIGN.format_string(u32::MAX));
        let curves = raw["features"][0]["sketch"]["curves"].as_array_mut().unwrap();
        curves.retain(|c| c["id"] != "h3");
        curves[0]["future_field"] = serde_json::json!(42);
        let loaded = read(&raw.to_string()).unwrap();
        let mut saved = serde_json::to_value(&loaded).unwrap();
        crate::newer_file::restore(&loaded, &mut saved);
        let reloaded = read(&saved.to_string()).unwrap();
        assert!(reloaded.load_warnings.is_empty());
        assert_eq!(saved["features"][0]["sketch"]["curves"][0]["future_field"], 42);
    }

    #[test]
    fn loading_discards_unrepairable_spline_handles() {
        let (doc, _) = tangent_line_fixture();
        for handles in [vec![10, 11, 99, 12, 13, 14], vec![10, 11, 10, 12, 13, 14], vec![10, 11]] {
            let mut json = serde_json::to_value(&doc).unwrap();
            json["features"][0]["sketch"]["curves"][0]["handles"] = serde_json::json!(handles);
            let loaded = read(&json.to_string()).unwrap();
            assert!(loaded.load_warnings[0].starts_with("Sketch3: spline s1 had invalid tangent handles"));
            let crate::FeatureKind::Sketch { sketch, .. } = &loaded.features[0].kind else { panic!("sketch") };
            sketch.validate_spline_handles().unwrap();
            assert!(matches!(&sketch.curves[0].kind, solidcraft_sketch::CurveKind::Spline { handles, .. } if handles.is_empty()));
            assert!(sketch.curves.iter().all(|c| c.spline_handle_of.is_none()));
        }
    }

    #[test]
    fn captured_sketch_reference_placements_reject_damaged_metadata() {
        let valid = serde_json::json!({"features":[{"type":"sketch", "sketch":{"links":[{
            "id":"j1", "source":{"type":"sketch_point", "sketch":7, "point":"p1"},
            "sketch_placements":[{"sketch":7, "placement":crate::IDENTITY}]
        }]}}]});
        assert!(validate_design_value(&valid).is_ok());
        for pins in [
            serde_json::json!({}),
            serde_json::json!([{"sketch":8,"placement":crate::IDENTITY}]),
            serde_json::json!([{"sketch":7,"placement":crate::IDENTITY},{"sketch":7,"placement":crate::IDENTITY}]),
            serde_json::json!([{"sketch":7,"placement":[[1,0,0,0]]}]),
            serde_json::json!(vec![serde_json::json!({"sketch":7,"placement":crate::IDENTITY}); crate::project::MAX_SKETCH_PLACEMENTS + 1]),
        ] {
            let mut damaged = valid.clone();
            damaged["features"][0]["sketch"]["links"][0]["sketch_placements"] = pins;
            assert!(validate_design_value(&damaged).is_err());
        }
        let mut scaled = crate::IDENTITY;
        scaled[0][0] = 2.;
        let mut damaged = valid;
        damaged["features"][0]["sketch"]["links"][0]["sketch_placements"][0]["placement"] = serde_json::json!(scaled);
        assert!(validate_design_value(&damaged).is_err());
        let plane = serde_json::json!({"type":"construction", "feature":7,"placement":scaled});
        assert!(validate_design_value(&serde_json::json!({"features":[{"type":"sketch", "plane":plane}]})).is_err());
    }

    #[test]
    fn profile_frame_rejects_damaged_matrix() {
        let mut doc = Document::new("profile_frame");
        let id = doc
            .add_feature(
                crate::FeatureKind::Box {
                    corner: ["0".into(), "0".into(), "0".into()],
                    length: "10 mm".into(),
                    width: "10 mm".into(),
                    height: "10 mm".into(),
                    operation: crate::Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                Some("Box 1"),
            )
            .unwrap();
        doc.feature_mut(id).unwrap().profile_frame = Some(crate::IDENTITY);
        let mut valid: Value = serde_json::from_str(&doc.to_json()).unwrap();
        assert!(read(&valid.to_string()).is_ok());

        let mut scaled = crate::IDENTITY;
        scaled[0][0] = 2.0;
        valid["features"][0]["profile_frame"] = serde_json::json!(scaled);
        let err = read(&valid.to_string()).unwrap_err().to_string();
        assert!(err.contains("invalid profile frame"), "{err}");
    }

    fn older_design_with_anchored_component_sketch() -> (Value, u64) {
        let mut document = Document::new("anchored component");
        let base = document
            .add_feature(
                crate::FeatureKind::Box {
                    corner: ["0".into(), "0".into(), "0".into()],
                    length: "10".into(),
                    width: "10".into(),
                    height: "10".into(),
                    operation: crate::Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                Some("Base"),
            )
            .unwrap();
        document.feature_mut(base).unwrap().body_names = vec!["Base".into()];
        let component = document.add_component(Some("Part"), 0).unwrap();
        // The same certified box face as the raw anchor validation fixture below.
        let plane = serde_json::from_value(serde_json::json!({
            "type":"face", "plane":{"origin":[0,0,10], "x_dir":[1,0,0], "y_dir":[0,1,0]},
            "at":[0,0,10], "name":format!("F{base}:+z"),
            "anchor":{
                "target":{"body":"Base", "origin_feature":base, "name":format!("F{base}:+z"), "point":[0,0,10],
                    "certificate":{"kind":"box", "axis":2, "high":true}},
                "component":0, "path":[], "author_path":document.first_path(component),
                "coordinates":[0,0], "x_axis":[1,0]
            }
        }))
        .unwrap();
        let sketch = document.add_feature(crate::FeatureKind::Sketch { plane, sketch: solidcraft_sketch::Sketch::new() }, Some("Attached")).unwrap();
        document.feature_mut(sketch).unwrap().component = component;
        let mut file: Value = serde_json::from_str(&document.to_json()).unwrap();
        // Predates the sketch-reference migration, including after its pending file is folded.
        file["format"] = Value::from("solidcraft/56");
        file.as_object_mut().unwrap().remove("format_pending");
        (file, sketch)
    }

    #[test]
    fn sketch_reference_migration_keeps_missing_author_paths_as_feature_errors() {
        for author_path in [serde_json::json!([]), serde_json::json!([999_999])] {
            let (mut file, sketch) = older_design_with_anchored_component_sketch();
            file["features"][1]["plane"]["anchor"]["author_path"] = author_path.clone();
            let opened = read(&file.to_string()).unwrap();
            let feature = opened.feature(sketch).unwrap();
            let crate::FeatureKind::Sketch { plane, .. } = &feature.kind else { panic!("attached sketch was not retained") };
            let anchor = crate::face_anchor::plane_face_anchor(plane).unwrap();
            assert_eq!(serde_json::to_value(&anchor.author_path).unwrap(), author_path);
            assert!(anchor.author_frame(&opened, feature.component).is_err());
            assert!(opened.newer_file.is_none());
        }
    }

    #[test]
    fn sketch_reference_migration_preserves_anchored_sketches_during_newer_file_salvage() {
        let (mut file, sketch) = older_design_with_anchored_component_sketch();
        // Salvage checks each feature alone, without components or occurrences in its stub.
        let piece = serde_json::json!({"name":"", "params":[], "features":[file["features"][1].clone()]});
        check_piece(piece, 56, None).unwrap();
        file["format_pending"] = serde_json::json!(["a-later-change"]);
        file["features"].as_array_mut().unwrap().push(serde_json::json!({
            "id":900, "name":"Future", "type":"unknown_future_feature"
        }));
        let opened = read(&file.to_string()).unwrap();
        let feature = opened.feature(sketch).unwrap();
        let crate::FeatureKind::Sketch { plane, .. } = &feature.kind else { panic!("known sketch became a placeholder") };
        let anchor = crate::face_anchor::plane_face_anchor(plane).unwrap();
        assert!(anchor.author_frame(&opened, feature.component).is_ok());
        assert!(matches!(opened.feature(900).unwrap().kind, crate::FeatureKind::NewerFileFeature { .. }));
        let report = opened.newer_file.as_ref().unwrap();
        assert!(report.not_understood.iter().any(|note| note.contains("Future")), "{:?}", report.not_understood);
        assert!(!report.not_understood.iter().any(|note| note.contains("Attached")), "{:?}", report.not_understood);
    }

    /// A pending change that records that its step ran, in `trace`.
    fn traced(name: &'static str) -> Part {
        fn step_a(v: &mut Value) -> Result<()> {
            trace(v, "a")
        }
        fn step_b(v: &mut Value) -> Result<()> {
            trace(v, "b")
        }
        fn trace(v: &mut Value, s: &str) -> Result<()> {
            let o = v.as_object_mut().ok_or_else(|| DocError::Invalid("no object".into()))?;
            o.entry("trace").or_insert_with(|| Value::Array(Vec::new())).as_array_mut().into_iter().for_each(|t| t.push(Value::from(s)));
            Ok(())
        }
        Part { name, step: Some(if name.starts_with('a') { step_a } else { step_b }), each_feature: None, text_step: None }
    }

    fn trace_of(v: &Value) -> Vec<&str> {
        v["trace"].as_array().into_iter().flatten().filter_map(Value::as_str).collect()
    }

    /// Formats after the hand-written ones follow on from them, one folder each, and the build
    /// writes the next number exactly while changes are pending, so the last release (which
    /// reads up to 22) refuses what a development build saves.
    #[test]
    fn formats_follow_on_and_pending_changes_take_the_next_number() {
        assert_eq!(JSON_STEPS.len() as u32, HAND_WRITTEN - 1);
        for (i, (version, parts)) in FOLDED.iter().enumerate() {
            assert_eq!(*version, HAND_WRITTEN + 1 + i as u32);
            assert!(!parts.is_empty(), "format {version} has no changes");
        }
        let last_folded = HAND_WRITTEN + FOLDED.len() as u32;
        assert_eq!(FORMAT, last_folded + u32::from(!PENDING.is_empty()));
        const { assert!(FORMAT >= 24, "designs saved as 23 and 24 by nightlies still open") };
        assert_eq!(pending_names(), PENDING.iter().map(|p| p.name).collect::<Vec<_>>());
        assert_eq!(Document::new("A").format_pending, pending_names());
    }

    /// The build lists every change file there is, in file-name order: a change is a file, so
    /// two branches that each add one merge cleanly and the merged build has both.
    #[test]
    fn every_change_file_is_listed_in_name_order() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/format");
        let names = |dir: &str| -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(root.join(dir))
                .map(|d| d.filter_map(|e| e.ok()?.file_name().to_str()?.strip_suffix(".rs").map(str::to_string)).collect())
                .unwrap_or_default();
            names.sort();
            names
        };
        assert_eq!(names("pending"), pending_names());
        for (version, parts) in FOLDED {
            assert_eq!(names(&format!("v{version}")), parts.iter().map(|p| p.name).collect::<Vec<_>>());
        }
    }

    /// Two changes pending side by side both run, in name order, after every older format's
    /// steps: an old design upgrades through all of them, and one from the last folded format
    /// gets just the pending ones.
    #[test]
    fn pending_changes_apply_in_order_after_older_formats() {
        let pending = [traced("a-first"), traced("b-second")];
        let formats = Family { formats: Formats { hand: &JSON_STEPS, folded: FOLDED, pending: &pending }, ..DESIGN };
        let next = HAND_WRITTEN + FOLDED.len() as u32 + 1;
        assert_eq!(formats.current(), next);
        for version in [1, HAND_WRITTEN, next - 1] {
            let mut v = serde_json::json!({"features": [], "assembly": {"joints": [{"flip": false}]}});
            formats.upgrade(&mut v, version, None).unwrap();
            assert_eq!(trace_of(&v), ["a", "b"], "from format {version}");
            // The hand-written steps ran too: format 3's joints were flipped on the way up.
            assert_eq!(v["assembly"]["joints"][0]["flip"], Value::Bool(version < 4), "from format {version}");
        }
        // A design of the pending number written before `b-second` existed gets just that step.
        let mut v = serde_json::json!({});
        formats.upgrade(&mut v, next, Some(&["a-first".to_string()])).unwrap();
        assert_eq!(trace_of(&v), ["b"]);
        // One that has both, or that this build wrote, needs nothing.
        let mut v = serde_json::json!({});
        formats.upgrade(&mut v, next, Some(&["a-first".into(), "b-second".into()])).unwrap();
        assert_eq!(trace_of(&v), Vec::<&str>::new());
        // A change this build doesn't know is a newer build's: said, and kept.
        let said = formats.newer(next, Some(&["c-later".into()])).unwrap();
        assert_eq!(said, Newer { format: next, reads_up_to: next, unknown_changes: vec!["c-later".into()] });
        // A list on a format that isn't made of changes means nothing.
        let mut v = serde_json::json!({});
        formats.upgrade(&mut v, HAND_WRITTEN, Some(&["a-first".into()])).unwrap();
        assert_eq!(trace_of(&v), ["a", "b"]);
    }

    /// Folding the pending changes into a number (the release script) keeps every design
    /// opening the same: a file saved while they were pending gets the steps it missed.
    #[test]
    fn folded_changes_upgrade_like_pending_ones() {
        let parts = [traced("a-first"), traced("b-second")];
        let mut folded: Vec<(u32, &[Part])> = FOLDED.to_vec();
        let next = HAND_WRITTEN + folded.len() as u32 + 1;
        folded.push((next, &parts));
        let formats = Family { formats: Formats { hand: &JSON_STEPS, folded: &folded, pending: &[] }, ..DESIGN };
        assert_eq!(formats.current(), next);
        let mut old = serde_json::json!({});
        formats.upgrade(&mut old, HAND_WRITTEN, None).unwrap();
        assert_eq!(trace_of(&old), ["a", "b"]);
        let mut nightly = serde_json::json!({});
        formats.upgrade(&mut nightly, next, Some(&["a-first".into()])).unwrap();
        assert_eq!(trace_of(&nightly), ["b"]);
        let mut released = serde_json::json!({});
        formats.upgrade(&mut released, next, None).unwrap();
        assert_eq!(trace_of(&released), Vec::<&str>::new());
    }

    #[test]
    fn personal_format29_card_alias_requires_actual_canonical_support() {
        let hand: [JsonStep; 27] = [|_| Ok(()); 27];
        let first = [traced("a-first")];
        let cards = [traced("material-engineering-cards")];
        let pending = Family { formats: Formats { hand: &hand, folded: &[(29, &first)], pending: &cards }, ..DESIGN };
        let folded = Family { formats: Formats { hand: &hand, folded: &[(29, &first), (30, &cards)], pending: &[] }, ..DESIGN };
        for formats in [pending, folded] {
            let mut file = serde_json::json!({"trace": ["b"]});
            formats.upgrade(&mut file, 29, Some(&["physical-material-cards".into()])).unwrap();
            assert_eq!(trace_of(&file), ["b", "a"], "never replay existing card semantics");
        }
    }

    #[test]
    fn personal_card_alias_without_support_is_a_newer_builds() {
        let hand: [JsonStep; 27] = [|_| Ok(()); 27];
        let first = [traced("a-first")];
        let formats = Family { formats: Formats { hand: &hand, folded: &[(29, &first)], pending: &[] }, ..DESIGN };
        let said = formats.newer(29, Some(&["physical-material-cards".into()])).unwrap();
        assert_eq!(said.unknown_changes, ["physical-material-cards"]);
    }

    #[test]
    fn personal_card_alias_does_not_extend_to_other_format_numbers() {
        let hand: [JsonStep; 26] = [|_| Ok(()); 26];
        let first = [traced("a-first")];
        let second = [traced("b-second")];
        let cards = [traced("material-engineering-cards")];
        let formats = Family { formats: Formats { hand: &hand, folded: &[(28, &first), (29, &second), (30, &cards)], pending: &[] }, ..DESIGN };
        for version in [28, 30] {
            let said = formats.newer(version, Some(&["physical-material-cards".into()])).unwrap();
            assert_eq!(said.unknown_changes, ["physical-material-cards"]);
        }
    }

    #[test]
    fn personal_card_alias_never_hides_unknown_concepts() {
        let hand: [JsonStep; 27] = [|_| Ok(()); 27];
        let first = [traced("a-first")];
        let cards = [traced("material-engineering-cards")];
        let formats = Family { formats: Formats { hand: &hand, folded: &[(29, &first)], pending: &cards }, ..DESIGN };
        for names in
            [["physical-material-cards".into(), "unknown-card-codec".into()], ["unknown-card-codec".into(), "physical-material-cards".into()]]
        {
            assert_eq!(formats.newer(29, Some(&names)).unwrap().unknown_changes, ["unknown-card-codec"]);
        }
    }

    #[test]
    fn alias_and_canonical_markers_never_reapply_the_card_migration() {
        let hand: [JsonStep; 27] = [|_| Ok(()); 27];
        let first = [traced("a-first"), traced("material-engineering-cards")];
        let formats = Family { formats: Formats { hand: &hand, folded: &[(29, &first)], pending: &[] }, ..DESIGN };
        for names in [
            vec!["physical-material-cards".into()],
            vec!["physical-material-cards".into(), "material-engineering-cards".into()],
            vec!["material-engineering-cards".into(), "physical-material-cards".into()],
        ] {
            let mut file = serde_json::json!({"trace": ["b"]});
            formats.upgrade(&mut file, 29, Some(&names)).unwrap();
            assert_eq!(trace_of(&file), ["b", "a"]);
        }
    }

    #[test]
    fn ordinary_releases_still_receive_cards_and_metadata_remains_inert() {
        let hand: [JsonStep; 27] = [|_| Ok(()); 27];
        let first = [traced("a-first")];
        let cards = [traced("material-engineering-cards")];
        let formats = Family { formats: Formats { hand: &hand, folded: &[(29, &first)], pending: &cards }, ..DESIGN };
        let mut file = serde_json::json!({"trace": ["a"], "metadata": {"format_pending": ["physical-material-cards"]}});
        let metadata = file["metadata"].clone();
        formats.upgrade(&mut file, 29, None).unwrap();
        assert_eq!(trace_of(&file), ["a", "b"]);
        assert_eq!(file["metadata"], metadata);
    }

    /// A release moves the files in `pending/` to its own `v<N>/`. A merge can bring one back beside its moved copy,
    /// and the step then runs twice, on designs that release saved too.
    #[test]
    fn no_pending_change_is_in_a_released_format_too() {
        for (folder, formats) in [("format", &DESIGN.formats), ("drawing/format", &DRAWING.formats)] {
            let twice: Vec<String> = formats
                .folded
                .iter()
                .flat_map(|(version, parts)| parts.iter().map(move |part| (version, part.name)))
                .filter(|(_, name)| formats.pending.iter().any(|part| part.name == *name))
                .map(|(version, name)| format!("{folder}/pending/{name}.rs is in {folder}/v{version}/ too"))
                .collect();
            assert!(twice.is_empty(), "delete the pending copy, or name the file after its new change: {twice:?}");
        }
    }

    /// An experimental producer can use a number that a release later folds without its
    /// change. Its unknown concept is still a newer build's.
    #[test]
    fn unknown_pending_concepts_are_said_after_folding() {
        let parts = [traced("a-first")];
        let later = [traced("b-second")];
        for pending in [&[][..], &later[..]] {
            let formats = Family { formats: Formats { hand: &[], folded: &[(2, &parts)], pending }, ..DESIGN };
            assert_eq!(formats.newer(2, Some(&["experimental-card".into()])).unwrap().unknown_changes, ["experimental-card"]);
        }
    }

    /// The same concept can land at a later number than an experimental producer used.
    /// Recognize it anywhere in this reader's history and never apply its migration twice.
    #[test]
    fn pending_concepts_moved_to_later_formats_are_not_reapplied() {
        let first = [traced("a-first")];
        let later = [traced("b-second")];
        let pending = Family { formats: Formats { hand: &[], folded: &[(2, &first)], pending: &later }, ..DESIGN };
        let folded = Family { formats: Formats { hand: &[], folded: &[(2, &first), (3, &later)], pending: &[] }, ..DESIGN };
        for formats in [pending, folded] {
            let mut experimental = serde_json::json!({"trace": ["b"]});
            formats.upgrade(&mut experimental, 2, Some(&["b-second".into()])).unwrap();
            assert_eq!(trace_of(&experimental), ["b", "a"]);
            let mut released = serde_json::json!({"trace": ["a"]});
            formats.upgrade(&mut released, 2, None).unwrap();
            assert_eq!(trace_of(&released), ["a", "b"], "ordinary released files still get later migrations");
        }
    }

    /// A design naming a pending change this build doesn't have is a newer build's: what it can't
    /// read of it doesn't read as damage.
    #[test]
    fn a_newer_builds_pending_change_opens_and_its_fields_are_not_damage() {
        let mut file: Value = serde_json::from_str(&Document::new("A").to_json()).unwrap();
        file["format_pending"] = serde_json::json!(["not-a-change-anyone-made"]);
        file["features"] = serde_json::json!([{"type": "emboss", "face": {"body": "Body", "at": [0, 0, 0], "a_newer_key": true}}]);
        let opened = read(&file.to_string()).unwrap();
        // With changes pending, FORMAT is made of them; once they are folded it is the folded
        // format, which is made of changes too. Either way an unknown change is a newer build's.
        let said = opened.newer_file.as_ref().unwrap();
        assert_eq!(said.unknown_changes, ["not-a-change-anyone-made"]);
        assert!(said.notice().contains(&format!("format {FORMAT} with `not-a-change-anyone-made`")), "{}", said.notice());
        assert!(matches!(opened.features[0].kind, crate::FeatureKind::NewerFileFeature { .. }));
    }

    /// Drawings follow the same rules from their own first format: folded formats follow on from 1
    /// (`v2/`, `v3/`, …), the next number is written while changes are pending, and the build lists
    /// every change file in the drawing's folder, in file-name order.
    #[test]
    fn drawing_formats_follow_on_from_one_and_every_change_file_is_listed() {
        for (i, (version, parts)) in DRAWING_FOLDED.iter().enumerate() {
            assert_eq!(*version, 2 + i as u32);
            assert!(!parts.is_empty(), "drawing format {version} has no changes");
        }
        assert_eq!(DRAWING.current(), 1 + DRAWING_FOLDED.len() as u32 + u32::from(!DRAWING_PENDING.is_empty()));
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/drawing/format");
        let names = |dir: &str| -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(root.join(dir))
                .map(|d| d.filter_map(|e| e.ok()?.file_name().to_str()?.strip_suffix(".rs").map(str::to_string)).collect())
                .unwrap_or_default();
            names.sort();
            names
        };
        assert_eq!(names("pending"), DRAWING.pending_names());
        for (version, parts) in DRAWING_FOLDED {
            assert_eq!(names(&format!("v{version}")), parts.iter().map(|p| p.name).collect::<Vec<_>>());
        }
    }

    /// A design's format tag never reads as a drawing's, nor a drawing's as a design's, at any
    /// number: no family's tag starts another's, the legacy tag is a design's only, and each family
    /// refuses the other's files by name.
    #[test]
    fn a_design_never_reads_as_a_drawing_or_the_other_way_round() {
        let families = [&DESIGN, &DRAWING];
        for a in families {
            assert!(a.prefix.len() > 1 && a.prefix.ends_with('/'), "{}", a.prefix);
            for b in families.into_iter().filter(|b| b.prefix != a.prefix) {
                assert!(!a.prefix.starts_with(b.prefix), "{} starts {}", b.prefix, a.prefix);
            }
        }
        for n in [0, 1, FORMAT, FORMAT + 1, DRAWING.current(), DRAWING.current() + 1, u32::MAX] {
            assert_eq!(DESIGN.version_of(&DESIGN.format_string(n)), Some(n));
            assert_eq!(DRAWING.version_of(&DRAWING.format_string(n)), Some(n));
            assert_eq!(DRAWING.version_of(&DESIGN.format_string(n)), None, "{n}");
            assert_eq!(DESIGN.version_of(&DRAWING.format_string(n)), None, "{n}");
            assert_eq!(DRAWING.version_of(&format!("{LEGACY_FORMAT_PREFIX}{n}")), None, "{n}: the legacy tag is a design's");
        }
        for tag in [
            "",
            "solidcraft-drawing/",
            "solidcraft-drawing",
            "solidcraft-drawing/x",
            "solidcraft-drawing/-1",
            "solidcraft-drawing/4294967296",
            "Solidcraft-drawing/1",
            "solidcraft-drawing/1 ",
            "solidcraft-drawings/1",
            "solidcraft/drawing/1",
        ] {
            assert_eq!(DRAWING.version_of(tag), None, "{tag:?}");
        }
        // The number reads as Rust reads a `u32`, a leading `+` included, as in a design's tag.
        assert_eq!(DRAWING.version_of("solidcraft-drawing/+1"), Some(1));
        let error = DRAWING.take_version(&mut serde_json::json!({"format": format_string(FORMAT)})).unwrap_err().to_string();
        assert_eq!(error, format!("not a SolidCraft drawing (format `solidcraft/{FORMAT}`)"));
        let error = read(&serde_json::json!({"format": DRAWING.format_string(1)}).to_string()).unwrap_err().to_string();
        assert_eq!(error, "not a SolidCraft design (format `solidcraft-drawing/1`)");
    }

    /// Every refusal names its family: a design's read exactly as they did before drawings had one
    /// (the troubleshooting guide quotes them), a drawing's say "drawing". A file that names no
    /// format is a design from before format strings, never a drawing.
    #[test]
    fn refusals_name_the_family_and_a_designs_read_as_before() {
        use serde_json::json;
        fn refusal(family: &Family<'_>, mut file: Value) -> String {
            family.take_version(&mut file).map_or_else(|e| e.to_string(), |opened| format!("read as {opened:?}"))
        }
        fn tagged(family: &Family<'_>, n: u32) -> Value {
            serde_json::json!({"format": family.format_string(n)})
        }
        // A newer number isn't refused: it is said.
        let says = |family: &Family<'_>, mut file: Value| {
            let (version, applied) = family.take_version(&mut file).unwrap();
            family.newer(version, applied.as_deref())
        };
        assert_eq!(says(&DESIGN, tagged(&DESIGN, FORMAT + 1)), Some(Newer { format: FORMAT + 1, reads_up_to: FORMAT, unknown_changes: vec![] }));
        assert_eq!(read(&tagged(&DESIGN, FORMAT + 1).to_string()).unwrap().newer_file.unwrap().format, FORMAT + 1);
        let current = DRAWING.current();
        assert!(matches!(DRAWING.take_version(&mut tagged(&DRAWING, current)), Ok((v, None)) if v == current));
        for n in [current + 1, u32::MAX] {
            assert_eq!(says(&DRAWING, tagged(&DRAWING, n)), Some(Newer { format: n, reads_up_to: current, unknown_changes: vec![] }));
        }
        for (family, noun) in [(&DESIGN, "design"), (&DRAWING, "drawing")] {
            assert_eq!(refusal(family, tagged(family, 0)), format!("not a SolidCraft {noun} (format 0)"));
            assert_eq!(refusal(family, json!([])), format!("not a SolidCraft {noun} (expected a JSON object)"));
            assert_eq!(refusal(family, json!({"format": 1})), format!("not a SolidCraft {noun} (format is not a string)"));
            assert_eq!(refusal(family, json!({"format": ""})), format!("not a SolidCraft {noun} (format ``)"));
            // `format_pending`'s caps, on both sides of each.
            let mut file = tagged(family, 1);
            file["format_pending"] = vec!["x".repeat(128); 1000].into();
            assert!(family.take_version(&mut file).is_ok(), "{noun}: 1,000 names of 128 bytes");
            for damaged in [vec!["x".repeat(128); 1001], vec!["x".repeat(129)]] {
                let mut file = tagged(family, 1);
                file["format_pending"] = damaged.into();
                assert_eq!(refusal(family, file), format!("damaged {noun}: `format_pending` is not a short list of names"));
            }
        }
        // A change this build doesn't know, in a design of the pending number.
        let pending = [traced("a-first")];
        let design = Family { formats: Formats { hand: &JSON_STEPS, folded: FOLDED, pending: &pending }, ..DESIGN };
        let next = design.current();
        let file = json!({"format": format_string(next), "format_pending": ["c-later"]});
        assert_eq!(says(&design, file), Some(Newer { format: next, reads_up_to: next, unknown_changes: vec!["c-later".into()] }));
        assert!(matches!(DESIGN.take_version(&mut json!({})), Ok((1, None))));
        assert_eq!(refusal(&DRAWING, json!({})), "not a SolidCraft drawing (no format)");
    }

    /// One drawing change pending, as a drawing's first change will be: the build writes format 2
    /// and names the change in `format_pending`. Its step runs for a drawing without the change and
    /// never for one with it; a drawing naming a change this build lacks, or of format 3, is a newer
    /// build's.
    #[test]
    fn a_pending_drawing_change_makes_format_two() {
        use serde_json::json;
        let pending = [traced("a-first")];
        let drawing = Family { formats: Formats { hand: &[], folded: &[], pending: &pending }, ..DRAWING };
        assert_eq!((drawing.current(), drawing.format_string(drawing.current())), (2, "solidcraft-drawing/2".to_string()));
        assert_eq!(drawing.pending_names(), ["a-first"]);
        let open = |mut file: Value| -> Result<Vec<String>> {
            let (version, applied) = drawing.take_version(&mut file)?;
            assert!(file.get("format_pending").is_none(), "taken out of the JSON before the record is read");
            drawing.upgrade(&mut file, version, applied.as_deref())?;
            Ok(trace_of(&file).into_iter().map(str::to_string).collect())
        };
        assert_eq!(open(json!({"format": "solidcraft-drawing/1"})).unwrap(), ["a"]);
        assert_eq!(open(json!({"format": "solidcraft-drawing/2", "format_pending": []})).unwrap(), ["a"]);
        assert_eq!(open(json!({"format": "solidcraft-drawing/2", "format_pending": ["a-first"]})).unwrap(), Vec::<String>::new());
        // A list beside format 1 means nothing: the step still runs.
        assert_eq!(open(json!({"format": "solidcraft-drawing/1", "format_pending": ["c-later"]})).unwrap(), ["a"]);
        // Of a newer build: said, and what can run runs.
        let list = ["a-first".to_string(), "c-later".to_string()];
        assert_eq!(drawing.newer(2, Some(&list)).unwrap().unknown_changes, ["c-later"]);
        assert_eq!(open(json!({"format": "solidcraft-drawing/2", "format_pending": list})).unwrap(), Vec::<String>::new());
        assert_eq!(drawing.newer(3, None).unwrap(), Newer { format: 3, reads_up_to: 2, unknown_changes: vec![] });
        assert_eq!(open(json!({"format": "solidcraft-drawing/3"})).unwrap(), Vec::<String>::new());
        // An upgrade called without `take_version` still says format 0 isn't one.
        assert_eq!(drawing.upgrade(&mut json!({}), 0, None).unwrap_err().to_string(), "not a SolidCraft drawing (format 0)");
    }

    /// `format_pending` is read and checked: a damaged list is refused, a list of changes this
    /// build doesn't have is a newer build's, and saving writes this build's own list.
    #[test]
    fn format_pending_in_a_file_is_checked() {
        let mut file: Value = serde_json::from_str(&Document::new("A").to_json()).unwrap();
        assert_eq!(file.get("format_pending").is_some(), !PENDING.is_empty());
        for damaged in [serde_json::json!("x"), serde_json::json!([1]), serde_json::json!(["x".repeat(200)])] {
            file["format_pending"] = damaged;
            assert!(read(&file.to_string()).is_err());
        }
        file["format_pending"] = serde_json::json!(["not-a-change-anyone-made"]);
        let newer = read(&file.to_string()).unwrap();
        assert_eq!(newer.newer_file.as_ref().unwrap().unknown_changes, ["not-a-change-anyone-made"], "even after folding");
        file["format_pending"] = Value::from(pending_names());
        let opened = read(&file.to_string()).unwrap();
        assert_eq!(opened.format_pending, pending_names());
    }

    /// The parameters an upgrade lists under `unit_word_params` (#4811) are renamed as the design
    /// opens when their names are reserved words now, as the build that saved it read them; the
    /// list is never saved, and a damaged one is refused.
    #[test]
    fn listed_parameters_named_after_reserved_words_are_renamed_as_the_design_opens() {
        let mut file: Value = serde_json::from_str(&Document::new("A").to_json()).unwrap();
        file["params"] = serde_json::json!([
            {"name": "mm", "expr": "3", "unit": ""},
            {"name": "twice", "expr": "2 mm", "unit": ""},
            {"name": "width", "expr": "10", "unit": "mm"}
        ]);
        file[UNIT_WORD_PARAMS] = serde_json::json!(["mm", "width", "absent"]);
        let opened = read(&file.to_string()).unwrap();
        let params: Vec<(&str, &str)> = opened.params.iter().map(|p| (p.name.as_str(), p.expr.as_str())).collect();
        assert_eq!(params, [("mm_param", "3"), ("twice", "2 mm_param"), ("width", "10")], "a free name is left alone");
        assert_eq!(opened.param_values().0["twice"].v, 6.0);
        assert_eq!(opened.param("mm_param").map(|p| p.comment.as_str()), Some("renamed from `mm`, which is now a unit"));
        let saved: Value = serde_json::from_str(&opened.to_json()).unwrap();
        assert_eq!(saved.get(UNIT_WORD_PARAMS), None);
        assert_eq!(read(&opened.to_json()).unwrap(), opened);
        for damaged in [serde_json::json!("mm"), serde_json::json!([1]), serde_json::json!(["x".repeat(200)]), serde_json::json!(vec!["mm"; 1001])] {
            file[UNIT_WORD_PARAMS] = damaged;
            let error = read(&file.to_string()).unwrap_err().to_string();
            assert!(error.contains("`unit_word_params` is not a short list"), "{error}");
        }
    }

    #[test]
    fn namespace_legacy_unit_rename_keeps_limit_sized_expressions_readable() {
        let mut file: Value = serde_json::from_str(&Document::new("Old").to_json()).unwrap();
        file["format"] = Value::from("solidcraft/69");
        file.as_object_mut().unwrap().remove("format_pending");
        file["params"] = serde_json::json!([
            {"name":"g","expr":"2","unit":""},
            {"name":"total","expr":format!("g{} + 1"," ".repeat(4091)), "unit":""}
        ]);
        let opened = read(&file.to_string()).unwrap();
        assert_eq!(opened.param("total").unwrap().expr, "g_param + 1");
        assert_eq!(opened.param_values().0["total"].v, 3.0);
        assert_eq!(read(&opened.to_json()).unwrap(), opened);
    }

    /// An older design whose parameters, feature inputs and dimensions are named after what are
    /// now units (#4811) opens with them renamed, and everything that uses them reads them as the
    /// build that saved it did: the same values, nothing failing, comments that say why, and the
    /// same design when it is saved and opened again. A design saved with the change already is
    /// read as it is: `50 g` there is 50 grams.
    #[test]
    fn older_parameters_named_after_new_units_are_renamed_as_they_open() {
        use crate::config::{Column, ConfigRow, ConfigRule, RuleCondition, RuleEffect, RuleOperator};
        // Built under stand-in names, which the older file then has as `g`, `lb`, `kg` and `ml`.
        let mut doc = Document::new("old");
        doc.set_param("qqg", "4", Some(""), Some("gap count")).unwrap();
        doc.set_param("qqlb", "10 mm", Some("mm"), None).unwrap();
        doc.set_param("twice", "2 qqg * qqlb", Some("mm"), None).unwrap();
        let kind = crate::FeatureKind::Box {
            corner: ["qqlb".into(), "0".into(), "0".into()],
            length: "qqlb + 1".into(),
            width: "qqg mm".into(),
            height: "twice".into(),
            operation: crate::Operation::NewBody,
            centred: false,
            turn: None,
        };
        let id = doc.add_feature(kind, None).unwrap();
        let length = doc.feature(id).unwrap().param_names[0].clone();
        doc.rename_param(&length, "qqkg").unwrap();
        doc.set_param("wide", "qqkg * 2", Some("mm"), None).unwrap();
        let mut sketch = solidcraft_sketch::Sketch::new();
        let a = sketch.add_point(cad_values::Vec2::ZERO, None).unwrap();
        let b = sketch.add_point(cad_values::Vec2::new(30.0, 0.0), None).unwrap();
        let line = sketch.add_line_pts(a, b, None).unwrap();
        let dimension = doc.new_model_param("qqlb * 3", "mm").unwrap();
        sketch.add_constraint(solidcraft_sketch::ConstraintKind::Length { l: line, value: 30.0 }, Some(dimension.clone())).unwrap();
        doc.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
        doc.rename_param(&dimension, "qqml").unwrap();
        doc.set_favorite("qqg", true).unwrap();
        doc.configs.columns = vec![Column::Param("qqlb".into())];
        let row = doc.allocate_id().unwrap();
        doc.configs.rows.push(std::sync::Arc::new(ConfigRow { id: row, name: "Default".into(), cells: vec!["qqg * 3 mm".into()] }));
        doc.configs.rules.push(ConfigRule {
            id: "r".into(),
            name: "r".into(),
            enabled: true,
            length_unit: None,
            enforce_on_edit: false,
            condition: RuleCondition::Parameter { parameter: "qqg".into(), operator: RuleOperator::Gt, expression: "1".into() },
            effect: RuleEffect::DriveParameter { parameter: "qqlb".into(), expression: "qqg * 2 mm".into() },
        });
        // Sheet metal and plastic rules and a canvas's plane hold expressions too (#4420).
        let mut steel = crate::sheet::SheetRule::steel();
        (steel.thickness, steel.gap) = ("qqlb / 5".into(), "qqg mm / 8".into());
        doc.sheet.rules.push(steel);
        let mut housing = crate::plastic::PlasticRule::library().remove(0);
        (housing.clearance, housing.draft) = ("qqg mm / 40".into(), "qqg deg".into());
        doc.plastic.rules.push(housing);
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend([0, 0, 0, 4, 0, 0, 0, 2, 8, 6, 0, 0, 0, 0, 0, 0, 0]);
        let canvas = doc.new_object_id().unwrap();
        doc.canvases.push(crate::canvas::Canvas {
            id: canvas,
            name: "Canvas1".into(),
            format: "png".into(),
            data: png.into(),
            pixels: [4, 2],
            orientation: 1,
            plane: crate::PlaneRef::Offset { base: Box::new(crate::PlaneRef::Origin { name: "XY".into() }), distance: "qqlb * 2".into() },
            center: cad_values::Vec2::ZERO,
            width: 40.0,
            height: None,
            angle: 0.0,
            opacity: 0.5,
            flip: false,
            visible: true,
            locked: false,
            whole: false,
            component: 0,
            anchor: None,
        });
        // (sheet thickness and gap, plastic clearance and draft, the canvas plane's height)
        let rule_and_plane_values = |d: &Document| {
            let vals = d.param_values().0;
            let sheet = d.rule_values(&vals, &d.sheet.rules[0]).map(|v| (v.thickness, v.gap)).ok();
            let plastic = d.plastic_values(&vals, &d.plastic.rules[0]).map(|v| (v.clearance, v.draft)).ok();
            (sheet, plastic, d.canvas_plane(&vals, &d.canvases[0], &crate::ModelState::default()).ok().map(|p| p.origin.z))
        };
        let rules_before = rule_and_plane_values(&doc);
        let draft_is_4_deg = |d: f64| (d - 4f64.to_radians()).abs() < 1e-12;
        let (sheet, plastic, height) = rules_before;
        assert_eq!((sheet, height), (Some((2.0, 0.5)), Some(20.0)));
        assert!(plastic.is_some_and(|(clearance, draft)| clearance == 0.1 && draft_is_4_deg(draft)), "{plastic:?}");
        let before = doc.param_values().0;
        let text = doc.to_json().replace("qqkg", "kg").replace("qqml", "ml").replace("qqlb", "lb").replace("qqg", "g");
        let mut file: Value = serde_json::from_str(&text).unwrap();
        file["format"] = Value::from("solidcraft/30");
        file.as_object_mut().unwrap().remove("format_pending");

        let opened = read(&file.to_string()).unwrap();
        let names: Vec<&str> = opened.params.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["g_param", "lb_param", "twice", "wide", "ml_param"]);
        let expr_of = |n: &str| opened.param(n).map(|p| p.expr.as_str());
        assert_eq!(
            (expr_of("twice"), expr_of("wide"), expr_of("ml_param")),
            (Some("2 g_param * lb_param"), Some("kg_param * 2"), Some("lb_param * 3"))
        );
        let f = opened.feature(id).unwrap();
        assert_eq!(f.param_names.first().map(String::as_str), Some("kg_param"));
        let crate::FeatureKind::Box { corner, length, width, .. } = &f.kind else { panic!("a box") };
        assert_eq!((corner[0].as_str(), length.as_str(), width.as_str()), ("lb_param", "lb_param + 1", "g_param mm"));
        let dimensions: Vec<&str> = opened
            .features
            .iter()
            .flat_map(|f| match &f.kind {
                crate::FeatureKind::Sketch { sketch, .. } => sketch.constraints.iter().filter_map(|c| c.param.as_deref()).collect::<Vec<_>>(),
                _ => Vec::new(),
            })
            .collect();
        assert_eq!(dimensions, ["ml_param"]);
        assert_eq!(opened.configs.columns, [Column::Param("lb_param".into())]);
        assert_eq!(opened.configs.rows[0].cells, ["g_param * 3 mm"]);
        let rule_uses = opened.configs.rules[0].parameter_references();
        assert!(rule_uses.iter().all(|n| n == "g_param" || n == "lb_param") && rule_uses.len() == 3, "{rule_uses:?}");
        assert!(opened.favorites.contains("g_param"));
        let steel = &opened.sheet.rules[0];
        assert_eq!((steel.thickness.as_str(), steel.gap.as_str()), ("lb_param / 5", "g_param mm / 8"));
        let housing = &opened.plastic.rules[0];
        assert_eq!((housing.clearance.as_str(), housing.draft.as_str()), ("g_param mm / 40", "g_param deg"));
        let crate::PlaneRef::Offset { distance, .. } = &opened.canvases[0].plane else { panic!("an offset plane") };
        assert_eq!(distance.as_ref(), "lb_param * 2");
        assert_eq!(rule_and_plane_values(&opened), rules_before);
        // The same values under the new names, and nothing fails.
        let (after, errors) = opened.param_values();
        assert!(errors.is_empty(), "{errors:?}");
        for (old, new) in [("qqg", "g_param"), ("qqlb", "lb_param"), ("twice", "twice"), ("qqkg", "kg_param"), ("wide", "wide"), ("qqml", "ml_param")]
        {
            assert_eq!(after.get(new), before.get(old), "{new}");
        }
        assert_eq!((after["twice"].v, after["wide"].v, after["ml_param"].v), (80.0, 22.0, 30.0));
        // The comments say why, after what they said.
        assert_eq!(opened.param("g_param").map(|p| p.comment.as_str()), Some("gap count (renamed from `g`, which is now a unit)"));
        assert_eq!(opened.param("lb_param").map(|p| p.comment.as_str()), Some("renamed from `lb`, which is now a unit"));
        assert_eq!(opened.param_comments.get("kg_param").map(String::as_str), Some("renamed from `kg`, which is now a unit"));
        // The model builds as it did, and the configuration's rule still drives its parameter.
        let mut model = crate::Model::new();
        model.evaluate(&opened);
        assert!(model.results.iter().all(|r| r.error.is_none()), "{:?}", model.results);
        let volume = model.state().bodies.first().and_then(|b| solidcraft_kernel::measure(&b.body).ok()).map(|m| m.volume);
        assert!(volume.is_some_and(|v| (v - 11.0 * 4.0 * 80.0).abs() < 1e-6), "{volume:?}");
        let mut configured = opened.clone();
        configured.apply_configuration("Default").unwrap();
        assert_eq!(configured.param_values().0["lb_param"].v, 8.0, "g_param * 2 mm");
        // Saved and opened again it is the same design: the step ran once, the list isn't saved.
        assert_eq!(read(&opened.to_json()).unwrap(), opened);

        // A design saved with this change reads its units as units.
        let mut new = Document::new("new");
        new.set_param("load", "50 g", None, None).unwrap();
        assert_eq!(new.param("load").map(|p| p.unit.as_str()), Some("kg"));
        let reopened = read(&new.to_json()).unwrap();
        assert_eq!(reopened, new);
        assert_eq!(reopened.param_values().0["load"], crate::expr::Value::mass(50.0));
    }

    /// A move's typed offset and a component's quantity follow a renamed parameter too: `g`
    /// alone would otherwise open as one gram.
    #[test]
    fn older_offsets_and_quantities_follow_a_parameter_named_after_a_unit() {
        let mut doc = Document::new("old");
        doc.set_param("qqg", "4", Some(""), None).unwrap();
        doc.add_component(Some("Part"), 0).unwrap();
        let mut file: Value = serde_json::from_str(&doc.to_json().replace("qqg", "g")).unwrap();
        file["format"] = Value::from("solidcraft/69");
        file.as_object_mut().unwrap().remove("format_pending");
        file["occurrences"][0]["expressed_moves"] = serde_json::json!([{"translate": ["g", null, null], "at": [4.0, 0.0, 0.0]}]);
        file["components"][0]["metadata"] = serde_json::json!({"bom_quantity": "g"});
        // The first part is grounded as it is made, and a grounded part stays put.
        file["occurrences"][0]["grounded"] = Value::from(false);

        let mut opened = read(&file.to_string()).unwrap();
        assert_eq!(opened.occurrences[0].expressed_moves[0].translate[0].as_deref(), Some("g_param"));
        assert_eq!(opened.components[0].metadata.bom_quantity(), Some("g_param"));
        // Nothing moves as it opens, and the move still follows the parameter.
        assert!(opened.expressed_move_shifts().is_empty());
        opened.set_param("g_param", "6", None, None).unwrap();
        let shifts = opened.expressed_move_shifts();
        assert_eq!(shifts.first().map(|s| s.shift.x), Some(2.0));
    }

    /// A reader that saved an affected design with the units migration already stamped must
    /// still recover its parameter. The existing `_param` name must not be overwritten.
    #[test]
    fn resaved_unit_word_parameters_remain_editable() {
        let mut doc = Document::new("resaved legacy parameters");
        doc.set_param("old_ml", "12 mm", None, None).unwrap();
        doc.set_param("ml_param", "7 mm", None, None).unwrap();
        doc.set_param("twice", "2 * ml", None, None).unwrap();
        doc.set_param("capacity", "50 ml", None, None).unwrap();
        // Format 70 already recognises these units but predates recovery. This fixture
        // remains older than recovery after the pending change is folded.
        let mut file: Value = serde_json::from_str(&doc.to_json().replace("old_ml", "ml")).unwrap();
        file["format"] = Value::from("solidcraft/70");
        file.as_object_mut().unwrap().remove("format_pending");
        let mut opened = read(&file.to_string()).unwrap();
        assert!(opened.param("ml").is_none());
        assert_eq!(opened.param_values().0["ml_param"].v, 7.0);
        assert_eq!(opened.param_values().0["ml_param2"].v, 12.0);
        assert_eq!(opened.param_values().0["twice"], crate::expr::Value::of_kind(crate::expr::Kind::Volume, 2000.0));
        assert_eq!(opened.param("capacity").unwrap().expr, "50 ml");
        assert_eq!(opened.param_values().0["capacity"], doc.param_values().0["capacity"]);
        opened.set_param("ml_param2", "20 mm", None, None).unwrap();
        assert_eq!(opened.param_values().0["twice"], crate::expr::Value::of_kind(crate::expr::Kind::Volume, 2000.0));
        opened.rename_param("ml_param2", "ml_len").unwrap();
        opened.set_param("new_length", "ml_len", None, None).unwrap();
        let (values, errors) = opened.param_values();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(values["new_length"].v, 20.0);
        assert_eq!(values["twice"], crate::expr::Value::of_kind(crate::expr::Kind::Volume, 2000.0));
        assert_eq!(read(&opened.to_json()).unwrap(), opened);
    }

    #[test]
    fn opens_strokes_from_the_standalone_grease_pencil_patch() {
        use cad_values::Vec3;
        use solidcraft_sketch::{Sketch, WireSpace};

        let mut document = Document::new("Studio notes");
        let mut sketch = Sketch::new();
        let points = [Vec3::ZERO, Vec3::X];
        sketch.add_drawn_wire_in(&points, WireSpace::Component).unwrap();
        sketch.view.three_d = true;
        let plane = crate::PlaneRef::Origin { name: "XY".into() };
        let id = document.add_feature(crate::FeatureKind::Sketch { plane, sketch }, Some("SketchGP1")).unwrap();
        let mut file: Value = serde_json::from_str(&document.to_json()).unwrap();
        file["format"] = Value::from("solidcraft/69");
        // An early patch saved widths in screen points.
        file["format_pending"] = serde_json::json!(["grease-pencil-width"]);
        file["features"][0]["sketch"]["wires"][0]["ink_width"] = Value::from(8.0);
        let opened = read(&file.to_string()).unwrap();
        assert!(opened.newer_file.is_none());
        assert_eq!(opened.sketch(id).unwrap().wires[0].ink_diameter, Some(1.0));
        for (width, diameter) in [(1e-10, 1e-9), (1e11, 1e9)] {
            file["features"][0]["sketch"]["wires"][0]["ink_width"] = Value::from(width);
            let opened = read(&file.to_string()).unwrap();
            assert_eq!(opened.sketch(id).unwrap().wires[0].ink_diameter, Some(diameter));
        }
        // Only a wire's own width is a screen width; anywhere else the number is checked as any other.
        let mut damaged = file.clone();
        damaged["features"][0]["sketch"]["ink_width"] = Value::from(1e11);
        assert!(read(&damaged.to_string()).unwrap_err().to_string().contains("out of range"));
        // A width that is no number is dropped by the upgrade, as it always was, before the design is
        // checked: nothing out of range is left in the upgraded design to refuse.
        let mut dropped = file.clone();
        dropped["features"][0]["sketch"]["wires"][0]["ink_width"] = serde_json::json!({"nested": 1e11});
        assert_eq!(read(&dropped.to_string()).unwrap().sketch(id).unwrap().wires[0].ink_diameter, None);

        // The next patch added a physical diameter and color. An old screen width
        // alongside the diameter must not override it.
        file["format_pending"] = serde_json::json!(["grease-pencil-color", "grease-pencil-diameter", "grease-pencil-width"]);
        let wire = &mut file["features"][0]["sketch"]["wires"][0];
        wire["ink_diameter"] = Value::from(2.0);
        wire["ink_color"] = serde_json::json!([235, 64, 65]);
        let opened = read(&file.to_string()).unwrap();
        assert!(opened.newer_file.is_none());
        let wire = &opened.sketch(id).unwrap().wires[0];
        assert_eq!(wire.ink_diameter, Some(2.0));
        assert_eq!(wire.ink_color, Some([235, 64, 65]));
        assert_eq!(wire.fit, points);
    }

    /// 24 added the corner relief of an edge flange: a no-op step carries a 23 design up, a flange
    /// without a relief of its own saves as before, and one with it is saved under 24 and kept.
    #[test]
    fn version_twenty_three_designs_open_and_an_edge_flange_relief_is_saved_in_twenty_four() {
        let flange = |shape: Option<&str>, size: Option<&str>| crate::FeatureKind::SheetFlange {
            balance_returns: false,
            edges: vec![crate::FlangeEdge::at(cad_values::Vec3::ZERO)],
            height: "10 mm".into(),
            angle: "90 deg".into(),
            radius: None,
            position: "inside".into(),
            flip: false,
            body: None,
            corner_relief_shape: shape.map(Into::into),
            corner_relief: size.map(Into::into),
            height_from: None,
            profile: None,
            bend_relief_shape: None,
            corners: Vec::new(),
            offset: None,
            start_setback: None,
            end_setback: None,
            start_extension: None,
            end_extension: None,
            k_factor: None,
            bend_allowance: None,
            open_picks: Vec::new(),
            setback_from: Vec::new(),
        };
        let saved = |document: &Document| -> Value { serde_json::from_str(&document.to_json()).unwrap() };
        // A flange that follows the rule saves neither key, and a design of format 23 opens as it was.
        let mut plain = Document::new("A");
        plain.add_feature(flange(None, None), None).unwrap();
        let mut file = saved(&plain);
        let feature = file["features"].as_array().and_then(|f| f.last()).cloned().unwrap();
        assert_eq!(feature["type"], "sheet_flange");
        assert!(feature.get("corner_relief_shape").is_none() && feature.get("corner_relief").is_none(), "{feature}");
        file["format"] = Value::from("solidcraft/23");
        // A file of format 23 lists no pending changes: with this build's list, their steps would be left out.
        file.as_object_mut().unwrap().remove("format_pending");
        let opened = read(&file.to_string()).unwrap();
        assert_eq!(opened.format, format_string(FORMAT));
        let mut kept = plain.features.clone();
        // It names no body, so two later steps mark it too: `sheet-found-by-its-pick` and `box-pick-exact`.
        kept.iter_mut().for_each(|f| (f.kernel_piece_order, f.least_face_piece_order, f.sheet_by_order, f.exact_box_pick) = (true, true, true, true));
        assert_eq!(opened.features, kept);
        // One that chooses its relief says so in the file, which is stamped 24 and keeps it.
        let mut own = Document::new("A");
        own.add_feature(flange(Some("round"), Some("6 mm")), None).unwrap();
        let file = saved(&own);
        let feature = file["features"].as_array().and_then(|f| f.last()).cloned().unwrap();
        assert_eq!((&feature["corner_relief_shape"], &feature["corner_relief"]), (&Value::from("round"), &Value::from("6 mm")));
        // A build that reads up to 23 asks for an update on that stamp instead of dropping the relief.
        assert_eq!(version_of(file["format"].as_str().unwrap_or_default()), Some(FORMAT));
        assert_eq!(read(&file.to_string()).unwrap(), own);
    }

    #[test]
    fn version_thirteen_names_keep_their_meaning_under_the_legacy_mark() {
        let file = serde_json::json!({
            "format": "solidcraft/13",
            "features": [
                {"type": "fillet", "edge_names": ["F2:side:l2|F2:top#2~1", ""], "face_names": ["F2:top#1", ""]},
                {"type": "sheet_flange", "edge_names": ["base:l1:top"]},
                {"type": "sketch", "plane": {"type": "face", "plane": {}, "at": [0, 0, 0], "name": "F2:top#1"},
                 "sketch": {"links": [{"id": "l1", "face_name": "F2:top#2"}]}},
                {"type": "construction_axis", "def": {"type": "two_points",
                 "a": {"type": "edge", "at": [0, 0, 0], "name": "F2:start|F2:side:l1"},
                 "b": {"type": "face", "at": [0, 0, 0], "name": "F2:start"}}},
                {"name": "Hole #2", "type": "extrude"},
                {"type": "thread", "face": [1, 2, 3]}
            ],
            "assembly": {
                "joints": [{"a": {"occurrence": 0, "snap": {"type": "face_center", "pick": [0, 0, 0], "face": "F2:top#2"}},
                            "b": {"occurrence": 1, "snap": {"type": "point", "point": [0, 0, 0]}}}],
                "origins": [{"name": "O1", "origin": {"occurrence": 0, "snap": {"type": "circle_center", "pick": [0, 0, 0], "face": "F3:side"}}}]
            },
            "appearances": {"faces": [{"body": "Body1", "name": "F2:top#1"}, {"body": "Body1", "name": "F2:+x", "strict_name": true}]}
        });
        let mut v = file.clone();
        v13_to_v14(&mut v).unwrap();
        assert_eq!(v["features"][0]["edge_names"], serde_json::json!(["?F2:side:l2|F2:top#2~1", ""]));
        assert_eq!(v["features"][0]["face_names"], serde_json::json!(["?F2:top#1", ""]));
        assert_eq!(v["features"][1]["edge_names"][0], "base:l1:top", "sheet metal's edge names are its own");
        assert_eq!(v["features"][2]["plane"]["name"], "?F2:top#1");
        assert_eq!(v["features"][2]["sketch"]["links"][0]["face_name"], "?F2:top#2");
        assert_eq!(v["features"][3]["def"]["a"]["name"], "?F2:start|F2:side:l1");
        assert_eq!(v["features"][3]["def"]["b"]["name"], "?F2:start");
        assert_eq!(v["features"][4]["name"], "Hole #2", "a feature's own name is not a face name");
        assert_eq!(v["features"][5]["face"], serde_json::json!([1, 2, 3]));
        assert_eq!(v["assembly"]["joints"][0]["a"]["snap"]["face"], "?F2:top#2");
        assert_eq!(v["assembly"]["origins"][0]["origin"]["snap"]["face"], "?F3:side");
        assert_eq!(v["appearances"]["faces"][0]["name"], "?F2:top#1");
        assert_eq!(v["appearances"]["faces"][1]["name"], "F2:+x", "strict appearance names are certified lineage");
        // Every feature keeps naming the pieces it splits a body into as the saving build did.
        assert!(v["features"].as_array().unwrap().iter().all(|f| f["shell_piece_order"] == true));
        // The step never marks twice.
        let once = v.clone();
        v13_to_v14(&mut v).unwrap();
        assert_eq!(v, once);
    }

    /// Only the fields that store a face or edge name are marked: other fields with the same key
    /// names, and objects tagged `face` or `edge` that are not references, are left alone.
    #[test]
    fn version_thirteen_marking_targets_name_fields_not_key_names() {
        let file = serde_json::json!({
            "format": "solidcraft/13",
            "features": [
                {"type": "extrude", "options": {"face": "flat", "face_name": "label", "face_names": ["a"]}},
                {"type": "fillet", "settings": {"edge_names": ["kept"]}},
                {"type": "sketch", "sketch": {"style": {"face_name": "kept"}}},
                {"type": "split_body", "tool": {"type": "face", "name": "not a reference"}}
            ],
            "assembly": {"joints": [{"a": {"occurrence": 0, "snap": {"type": "frame", "face": "kept"}}}]},
            "notes": {"face": "F2:top", "face_name": "F2:top", "face_names": ["F2:top"]}
        });
        let mut v = file.clone();
        v13_to_v14(&mut v).unwrap();
        for f in v["features"].as_array_mut().unwrap() {
            f.as_object_mut().unwrap().remove("shell_piece_order");
        }
        assert_eq!(v, file);
    }

    #[test]
    fn version_nine_wire_spaces_preserve_saved_points_and_explicit_markers() {
        use cad_values::Vec3;
        use solidcraft_sketch::{LinkKind, LinkSource, Sketch, WireSpace};
        let mut sketch = Sketch::new();
        sketch.add_drawn_wire(&[Vec3::new(12.0, 3.0, 4.0)]).unwrap();
        let link = sketch
            .add_link_with_wires(
                LinkKind::Include,
                LinkSource::Edge { body: "Missing".into(), at: Vec3::ZERO },
                &[],
                &[vec![Vec3::new(2.0, 7.0, 9.0), Vec3::new(2.0, 8.0, 9.0)]],
            )
            .unwrap();
        sketch.set_link_lost(&link, true);
        let mut doc = Document::new("legacy wire spaces");
        doc.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
        let mut json: Value = serde_json::from_str(&doc.to_json()).unwrap();
        json["format"] = Value::from("solidcraft/9");
        for wire in json["features"][0]["sketch"]["wires"].as_array_mut().unwrap() {
            wire.as_object_mut().unwrap().remove("space");
        }
        let old = json["features"][0]["sketch"]["wires"].clone();
        let migrated = read(&json.to_string()).unwrap();
        let crate::FeatureKind::Sketch { sketch, .. } = &migrated.features[0].kind else { panic!("sketch") };
        assert_eq!(sketch.wires[0].space, WireSpace::World);
        assert_eq!(sketch.wires[1].space, WireSpace::Component);
        let saved: Value = serde_json::from_str(&migrated.to_json()).unwrap();
        for (a, b) in old.as_array().unwrap().iter().zip(saved["features"][0]["sketch"]["wires"].as_array().unwrap()) {
            assert_eq!(a["pts"], b["pts"]);
            assert_eq!(a["fit"], b["fit"]);
            assert_eq!(a["link"], b["link"]);
        }
        assert_eq!(read(&migrated.to_json()).unwrap(), migrated);
        json["features"][0]["sketch"]["wires"][1]["space"] = Value::from("world");
        let explicit = read(&json.to_string()).unwrap();
        let crate::FeatureKind::Sketch { sketch, .. } = &explicit.features[0].kind else { panic!("sketch") };
        assert_eq!(sketch.wires[1].space, WireSpace::World);
    }

    #[test]
    fn hostile_wire_and_transfer_shapes_are_refused_before_typed_decode() {
        let base: Value = serde_json::from_str(&Document::new("bounds").to_json()).unwrap();
        let wire = serde_json::json!({"id":"w1", "pts":[[1,2,3],[4,5,6]],"space":"world"});
        for damaged in [
            serde_json::json!({"space":"guess"}),
            serde_json::json!({"pts":[[1,2]]}),
            serde_json::json!({"pts":[[1e9,2,3],[4,5,6]]}),
            serde_json::json!({"fit": vec![[1,2,3];501]}),
        ] {
            let mut changed = wire.clone();
            for (key, value) in damaged.as_object().unwrap() {
                changed[key] = value.clone();
            }
            let mut file = base.clone();
            file["features"] = serde_json::json!([{"type":"sketch","sketch":{"wires":[changed]}}]);
            assert!(validate_design_value(&file).is_err());
        }
        let transfer = serde_json::json!({"type":"body_transfer","component":1,"bodies":["Body1"],"from":0,"to":1,"transform":crate::IDENTITY});
        for damaged in [
            serde_json::json!({"bodies":["Body1","Body1"]}),
            serde_json::json!({"from":-1}),
            serde_json::json!({"component":0}),
            serde_json::json!({"transform":[[2,0,0,0],[0,1,0,0],[0,0,1,0],[0,0,0,1]]}),
            serde_json::json!({"bodies":["\n"]}),
        ] {
            let mut changed = transfer.clone();
            for (key, value) in damaged.as_object().unwrap() {
                changed[key] = value.clone();
            }
            let mut file = base.clone();
            file["features"] = serde_json::json!([changed]);
            assert!(validate_design_value(&file).is_err());
        }
    }

    #[test]
    fn recorded_transfer_roundtrips_and_unknown_component_is_refused() {
        let mut doc = Document::new("recorded ownership boundary");
        doc.add_feature(crate::FeatureKind::BodyTransfer { bodies: vec!["Body1".into()], from: 0, to: 0, transform: crate::IDENTITY }, None).unwrap();
        assert_eq!(read(&doc.to_json()).unwrap(), doc);
        let mut json: Value = serde_json::from_str(&doc.to_json()).unwrap();
        assert_eq!(json["features"][0]["type"], "body_transfer");
        json["features"][0]["to"] = Value::from(12345);
        json["features"][0]["component"] = Value::from(12345);
        assert!(read(&json.to_string()).unwrap_err().to_string().contains("unknown component"));
        json["features"][0]["to"] = Value::from(0);
        assert!(read(&json.to_string()).unwrap_err().to_string().contains("owner must match"));
        json["features"][0]["component"] = Value::from(0);
        json["features"][0]["transform"][0][0] = Value::from(2);
        assert!(read(&json.to_string()).unwrap_err().to_string().contains("rigid placement"));
    }

    #[test]
    fn version_eight_to_object_offset_keeps_existing_model_parameter_names() {
        use crate::{Direction, Extent, FeatureKind, Operation, PlaneRef, ProfileSel};
        let mut document = Document::new("legacy named extent");
        document.set_param("offset", "2", Some("mm"), None).unwrap();
        let sketch = document
            .add_feature(FeatureKind::Sketch { plane: PlaneRef::Origin { name: "XY".into() }, sketch: solidcraft_sketch::Sketch::new() }, None)
            .unwrap();
        document
            .add_feature(
                FeatureKind::Extrude {
                    thin: None,
                    target_features: Vec::new(),
                    sketch: crate::SketchId(sketch),
                    profiles: ProfileSel::All,
                    extent: Extent {
                        convention: crate::ExtrudeConvention::LegacyPerSide,
                        distance: "10".into(),
                        direction: Direction::Negative,
                        distance2: None,
                        start_offset: None,
                        symmetric_offset: false,
                        through_all: false,
                        second_follows_first: false,
                        through_all_to_corner: false,
                        through_all_by_direction: false,
                        taper: Some("0 deg".into()),
                        taper2: None,
                        corner: Default::default(),
                        to: Some(crate::FacePick(cad_values::Vec3::new(0.0, 0.0, 10.0))),
                        to_offset: Some("offset + 1 mm".into()),
                        from: Some(crate::FacePick(cad_values::Vec3::new(0.0, 0.0, 5.0))),
                        to_body_apart: false,
                        through_all2: false,
                        to2: None,
                        to_offset2: None,
                        from_level: false,
                        pick_clamped: false,
                        from_curved_level: false,
                        picked_placements: Vec::new(),
                        one_sided_direction: None,
                        to_ref: None,
                        from_ref: None,
                        to2_ref: None,
                        extend_to_face: false,
                        to_snapped_face: false,
                        to_guessed_end: false,
                        to_next: false,
                        profile_offset: None,
                    },
                    operation: Operation::NewBody,
                    targets: vec![],
                },
                None,
            )
            .unwrap();
        document
            .add_feature(
                FeatureKind::Box {
                    corner: ["0".into(), "0".into(), "0".into()],
                    length: "d1".into(),
                    width: "4".into(),
                    height: "6".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                None,
            )
            .unwrap();
        let mut legacy: Value = serde_json::from_str(&document.to_json()).unwrap();
        legacy["format"] = Value::from("solidcraft/8");
        // Version 8 exposed distance and taper, but had no model slot for To Offset.
        legacy["features"][1]["param_names"] = serde_json::json!(["d1", "d2"]);
        legacy["features"][2]["param_names"] = serde_json::json!(["d3", "d4", "d5"]);
        let old_kind = legacy["features"][1].clone();
        let upgraded = read(&legacy.to_string()).unwrap();
        assert_eq!(&upgraded.features[1].param_names[..2], ["d1", "d2"]);
        assert_eq!(upgraded.features[2].param_names, ["d3", "d4", "d5"]);
        assert_eq!(upgraded.features[1].param_names.len(), 3);
        assert_eq!(upgraded.features[1].param_names[2], "d6");
        let saved: Value = serde_json::from_str(&upgraded.to_json()).unwrap();
        // The extent is kept, and its From Object keeps starting at the face's level (#17639).
        let mut old_kind = old_kind;
        old_kind["extent"]["from_level"] = Value::Bool(true);
        // And its To and From picks keep moving clear of the face's edges (`extrude-exact-object-pick`).
        old_kind["extent"]["pick_clamped"] = Value::Bool(true);
        old_kind["extent"]["from_curved_level"] = Value::Bool(true);
        // And its end on a face goes on without a name of its own (`to-object-end-name`).
        old_kind["extent"]["to_guessed_end"] = Value::Bool(true);
        for field in ["extent", "sketch", "operation", "profiles"] {
            assert_eq!(saved["features"][1][field], old_kind[field]);
        }
        let (values, errors) = upgraded.param_values();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(values.get("d1").unwrap().v, 10.0);
        assert_eq!(values.get("d3").unwrap().v, 10.0);
        assert_eq!(values.get("d6").unwrap().v, 3.0);
        assert_eq!(read(&upgraded.to_json()).unwrap(), upgraded);
    }

    #[test]
    fn saved_offset_cannot_alias_and_overwrite_its_source_geometry() {
        use cad_values::Vec2;
        use solidcraft_sketch::{CurveKind, Sketch};
        let mut sketch = Sketch::new();
        let center = sketch.add_point(Vec2::ZERO, None).unwrap();
        let major = sketch.add_point(Vec2::new(10.0, 0.0), None).unwrap();
        let source = sketch.add_curve(CurveKind::Ellipse { c: center, m: major, r: 5.0 }, None).unwrap();
        let output = sketch.add_freeform_offset(source, true, -1.0).unwrap();
        assert!(sketch.validate_freeform_offsets().is_ok());
        if let CurveKind::Spline { pts, .. } = &mut sketch.curves[output].kind {
            pts[0] = center;
        } else {
            panic!("offset must produce a fit spline");
        }
        let mut document = Document::new("aliased offset geometry");
        document.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
        let error = read(&document.to_json()).unwrap_err().to_string();
        assert!(error.contains("damaged design"), "{error}");
    }

    #[test]
    fn structurally_valid_offset_records_must_reference_real_sketch_geometry() {
        let mut document = Document::new("missing offset geometry");
        document
            .add_feature(
                crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: solidcraft_sketch::Sketch::new() },
                None,
            )
            .unwrap();
        let mut value: Value = serde_json::from_str(&document.to_json()).unwrap();
        value["features"][0]["sketch"]["freeform_offsets"] = serde_json::json!([{
            "source":"ellipse", "output":"offset", "forward":true, "distance":2.0,
            "divisions":8, "pieces":4, "closed":true, "tolerance":0.002, "certificate":1
        }]);
        assert!(validate_design_value(&value).is_ok());
        let error = read(&value.to_string()).unwrap_err().to_string();
        assert!(error.contains("damaged design"), "{error}");
    }

    #[test]
    fn large_extrude_cap_anchor_survives_upgrade_and_resave() {
        let mut file: Value = serde_json::from_str(include_str!("old_cap_anchor_fixture.json")).unwrap();
        file["name"] = Value::from("Plate");
        file["format"] = Value::from("solidcraft/58"); // 0.44.1
        let anchor = &mut file["features"][2]["plane"]["anchor"];
        // An extrude-cap certificate can name up to 2,000 curves of up to 128 bytes each.
        anchor["target"]["certificate"]["outer"] = serde_json::json!((0..2000).map(|i| format!("l{i:0127}")).collect::<Vec<_>>());
        let expected = anchor.clone();

        let upgraded = read(&file.to_string()).unwrap();
        let reopened = read(&upgraded.to_json()).unwrap();
        let saved = serde_json::to_value(reopened).unwrap();
        assert_eq!(saved["features"][2]["plane"]["anchor"], expected);
    }

    #[test]
    fn malformed_face_anchors_are_refused_before_typed_decoding() {
        let anchor = serde_json::json!({
            "target":{"body":"Base", "origin_feature":1, "name":"Base:+z", "point":[0,0,10],
                "certificate":{"kind":"box", "axis":2, "high":true}},
            "component":0, "path":[], "author_path":[], "coordinates":[0,0], "x_axis":[1,0]
        });
        let make = |anchor: Value| {
            serde_json::json!({"features":[{"type":"sketch", "plane":{
                "type":"face", "anchor":anchor
            }}]})
        };
        assert!(validate_design_value(&make(anchor.clone())).is_ok());
        let mut nested = serde_json::json!({"features":[{"type":"sketch", "plane":{
            "type":"offset", "base":{"type":"at_angle", "base":{"type":"face", "anchor":anchor.clone()}}
        }}]});
        assert!(validate_design_value(&nested).is_ok());
        nested["features"][0]["plane"]["base"]["base"]["anchor"]["coordinates"] = serde_json::json!([0, 0, 0]);
        assert!(validate_design_value(&nested).is_err());
        let mut malformed = Vec::new();
        for (key, damaged) in [
            ("component", serde_json::json!(-1)),
            ("path", serde_json::json!([0])),
            ("author_path", serde_json::json!((1..=65).collect::<Vec<u64>>())),
            ("coordinates", serde_json::json!([1_000_000_001_u64, 0])),
            ("coordinates", serde_json::json!([0])),
            ("x_axis", serde_json::json!([0, 0])),
            ("unknown", serde_json::json!(true)),
        ] {
            let mut candidate = anchor.clone();
            candidate[key] = damaged;
            malformed.push(candidate);
        }
        let mut missing_certificate = anchor.clone();
        missing_certificate["target"].as_object_mut().unwrap().remove("certificate");
        malformed.push(missing_certificate);
        let mut invalid_role = anchor;
        invalid_role["target"]["certificate"]["axis"] = Value::from(3);
        malformed.push(invalid_role);
        for candidate in malformed {
            let value = make(candidate);
            assert!(validate_design_value(&value).is_err());
            let error = read(&value.to_string()).unwrap_err().to_string();
            assert!(!error.contains("design file:"), "must refuse before typed decode: {error}");
        }
    }

    #[test]
    fn periodic_markers_are_bounded_before_typed_decoding() {
        let curve = serde_json::json!({"id":"closed", "type":"spline", "pts":[0,1,2,3], "periodic":true});
        let make = |curve: Value| {
            serde_json::json!({"features":[{"type":"sketch", "sketch":{
                "points":[{}, {}, {}, {}], "curves":[curve]
            }}]})
        };
        assert!(validate_design_value(&make(curve.clone())).is_ok());
        for (key, malformed) in [
            ("periodic", serde_json::json!("true")),
            ("control", serde_json::json!("yes")),
            ("degree", serde_json::json!(2)),
            ("pts", serde_json::json!([0, 1, 2])),
            ("pts", serde_json::json!([0, 1, 2, u64::MAX])),
            ("pts", serde_json::json!(vec![0; solidcraft_sketch::MAX_SPLINE_POINTS + 1])),
        ] {
            let mut damaged = curve.clone();
            damaged[key] = malformed;
            assert!(validate_design_value(&make(damaged)).is_err(), "{key}");
        }
        let mut legacy = curve.clone();
        legacy.as_object_mut().unwrap().remove("periodic");
        legacy["control"] = Value::Bool(true);
        assert!(validate_design_value(&make(legacy)).is_ok());
        // A closed control spline (#19337) of degree 3 over four points is a valid design.
        let mut closed = curve;
        closed["control"] = Value::Bool(true);
        assert!(validate_design_value(&make(closed)).is_ok());
        for convention in [serde_json::json!(null), serde_json::json!(false), serde_json::json!("unknown")] {
            assert!(validate_design_value(&serde_json::json!({"features":[{"type":"revolve", "convention":convention}]})).is_err());
        }
    }

    #[test]
    fn periodic_offset_certificate_requires_closed_periodic_output() {
        let record = serde_json::json!({"source":"ellipse", "output":"offset", "forward":true,
            "distance":2.0, "divisions":8, "pieces":4, "closed":true,
            "tolerance":0.002, "certificate":2});
        let mut value = serde_json::json!({"features":[{"type":"sketch", "sketch":{
            "points":[{}, {}, {}, {}], "freeform_offsets":[record],
            "curves":[{"id":"offset", "type":"spline", "pts":[0, 1, 2, 3], "periodic":true}]
        }}]});
        assert!(validate_design_value(&value).is_ok());
        let duplicate = value["features"][0]["sketch"]["curves"][0].clone();
        value["features"][0]["sketch"]["curves"].as_array_mut().unwrap().push(duplicate);
        assert!(validate_design_value(&value).is_err(), "periodic output ID must be unique");
        value["features"][0]["sketch"]["curves"].as_array_mut().unwrap().pop();
        value["features"][0]["sketch"]["curves"][0]["periodic"] = Value::Bool(false);
        assert!(validate_design_value(&value).is_err());
        value["features"][0]["sketch"]["curves"][0]["periodic"] = Value::Bool(true);
        value["features"][0]["sketch"]["freeform_offsets"][0]["closed"] = Value::Bool(false);
        assert!(validate_design_value(&value).is_err());
        value["features"][0]["sketch"]["freeform_offsets"][0]["certificate"] = Value::from(1);
        assert!(validate_design_value(&value).is_ok(), "legacy certificate semantics remain valid");
    }

    #[test]
    fn periodic_file_validation_refuses_damaged_closed_geometry() {
        use cad_values::Vec2;
        use solidcraft_sketch::{CurveKind, Sketch};
        let mut sketch = Sketch::new();
        let mut pts = Vec::new();
        for point in [Vec2::ZERO, Vec2::new(10.0, 0.0), Vec2::new(0.0, 10.0), Vec2::ZERO] {
            pts.push(sketch.add_point(point, None).unwrap());
        }
        let first = pts[0];
        let neighbor = pts[1];
        let closing = pts[3];
        sketch.add_curve(CurveKind::Spline { pts, control: false, degree: 3, periodic: true, nurbs: None, handles: Vec::new() }, None).unwrap();
        let mut document = Document::new("periodic file validation");
        document.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
        assert_eq!(read(&document.to_json()).unwrap(), document);
        let mut value: Value = serde_json::from_str(&document.to_json()).unwrap();
        value["features"][0]["sketch"]["points"][closing]["pos"] = serde_json::json!([1, 0]);
        assert!(read(&value.to_string()).unwrap_err().to_string().contains("periodic"));
        value["features"][0]["sketch"]["points"][closing]["pos"] = value["features"][0]["sketch"]["points"][first]["pos"].clone();
        value["features"][0]["sketch"]["points"][neighbor]["pos"] = value["features"][0]["sketch"]["points"][first]["pos"].clone();
        assert!(read(&value.to_string()).unwrap_err().to_string().contains("periodic"));
    }

    #[test]
    fn freeform_offset_metadata_is_bounded_before_typed_decoding() {
        let valid = serde_json::json!({"source":"ellipse", "output":"offset", "forward":true,
            "distance":2.0, "divisions":8, "pieces":4, "closed":true,
            "tolerance":0.002, "certificate":1});
        let mut malformed = Vec::new();
        for (key, value) in [
            ("divisions", serde_json::json!(u64::MAX)),
            ("pieces", serde_json::json!(u64::MAX)),
            ("divisions", serde_json::json!(3)),
            ("distance", serde_json::json!(0)),
            ("tolerance", serde_json::json!(0.003)),
            ("certificate", serde_json::json!(2)),
            ("output", serde_json::json!("x".repeat(513))),
            ("source", serde_json::json!("offset")),
            ("unknown", serde_json::json!(true)),
        ] {
            let mut record = valid.clone();
            record[key] = value;
            malformed.push(serde_json::json!([record]));
        }
        malformed.push(serde_json::json!(vec![valid.clone(); 129]));
        malformed.push(serde_json::json!([valid.clone(), valid.clone()]));
        let mut cycle = valid.clone();
        cycle["source"] = serde_json::json!("offset");
        cycle["output"] = serde_json::json!("ellipse");
        malformed.push(serde_json::json!([valid, cycle]));
        for records in malformed {
            let mut value: Value = serde_json::from_str(&Document::new("hostile offset").to_json()).unwrap();
            value["features"] = serde_json::json!([{"type":"sketch", "sketch":{"freeform_offsets":records}}]);
            let error = read(&value.to_string()).unwrap_err().to_string();
            assert!(error.contains("free-form offset metadata"), "{error}");
            // A newer build's file isn't held to this: the feature waits for that build.
            value["format"] = Value::from(format_string(FORMAT + 1));
            assert!(matches!(read(&value.to_string()).unwrap().features[0].kind, crate::FeatureKind::NewerFileFeature { .. }));
        }
    }

    #[test]
    fn explicit_emboss_target_bounds_precede_typed_decoding() {
        for target in [
            serde_json::json!({"body":"", "at":[0,0,0]}),
            serde_json::json!({"body":"Body", "at":[0,0]}),
            serde_json::json!({"body":"Body", "at":[0,"invalid",0]}),
            serde_json::json!({"body":"Body", "at":[0,0,0], "unknown":true}),
            serde_json::json!({"body":"x".repeat(513), "at":[0,0,0]}),
            serde_json::json!({"body":"Body", "at":[0,0,0], "path":"bad"}),
            serde_json::json!({"body":"Body", "at":[0,0,0], "path":[0]}),
            serde_json::json!({"body":"Body", "at":[0,0,0], "path":[1,1]}),
            serde_json::json!({"body":"Body", "at":[0,0,0], "path":(1..=65).collect::<Vec<u64>>()}),
            serde_json::json!({"body":"Body", "at":[0,0,0], "author_path":[1,1]}),
            serde_json::json!({"body":"Body", "at":[0,0,0], "author_path":(1..=65).collect::<Vec<u64>>()}),
        ] {
            let mut value: Value = serde_json::from_str(&Document::new("hostile target").to_json()).unwrap();
            value["features"] = serde_json::json!([{"type":"emboss", "face":target}]);
            let error = read(&value.to_string()).unwrap_err().to_string();
            assert!(error.contains("emboss face"), "{error}");
            value["format"] = Value::from(format_string(FORMAT + 1));
            assert!(matches!(read(&value.to_string()).unwrap().features[0].kind, crate::FeatureKind::NewerFileFeature { .. }));
        }
    }

    #[test]
    fn version_six_configuration_rows_upgrade_without_changing_values_or_features() {
        use crate::config::{Column, ConfigRow};
        let mut d = Document::new("legacy configurations");
        d.set_param("width", "10 mm", None, None).unwrap();
        let feature = d
            .add_feature(
                crate::FeatureKind::Box {
                    corner: ["0".into(), "0".into(), "0".into()],
                    length: "width".into(),
                    width: "20".into(),
                    height: "5".into(),
                    operation: crate::Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                None,
            )
            .unwrap();
        d.configs.columns = vec![Column::Param("width".into()), Column::Suppress(feature)];
        let ids = [d.allocate_id().unwrap(), d.allocate_id().unwrap()];
        d.configs.rows = vec![
            std::sync::Arc::new(ConfigRow { id: ids[0], name: "Default".into(), cells: vec!["10 mm".into(), "false".into()] }),
            std::sync::Arc::new(ConfigRow { id: ids[1], name: "Alternate".into(), cells: vec!["width / 2 + 5 mm".into(), "yes".into()] }),
        ];
        d.configs.active = Some("Default".into());
        let mut legacy: Value = serde_json::from_str(&d.to_json()).unwrap();
        legacy["format"] = Value::from("solidcraft/6");
        let original_table = legacy["configs"].clone();
        let upgraded = read(&legacy.to_string()).unwrap();
        d.features.iter_mut().for_each(|f| (f.shell_piece_order, f.kernel_piece_order, f.least_face_piece_order) = (true, true, true));
        assert_eq!(upgraded, d, "the identity migration preserves the complete design");
        assert_eq!(serde_json::to_value(&upgraded.configs).unwrap(), original_table);
        assert_eq!(upgraded.format, format_string(FORMAT));
        assert!(upgraded.configuration_matches());
        legacy.as_object_mut().unwrap().remove("configs");
        assert!(read(&legacy.to_string()).unwrap().configs.is_empty());
        legacy["configs"] = serde_json::json!({"columns":[],"rows":[]});
        assert!(read(&legacy.to_string()).unwrap().configs.is_empty());
    }

    #[test]
    fn version_seven_styles_upgrade_and_a_newer_versions_columns_are_kept() {
        use crate::config::{Column, ConfigRow};
        let mut d = Document::new("configured styles");
        d.configs.columns = vec![Column::Material("Body".into()), Column::Appearance("Body".into())];
        d.configs.rows = vec![std::sync::Arc::new(ConfigRow {
            id: d.allocate_id().unwrap(),
            name: "Blue steel".into(),
            cells: vec!["Steel".into(), r#"{"name":"Custom blue","color":[40,90,186],"opacity":0.4}"#.into()],
        })];
        d.apply_configuration("Blue steel").unwrap();
        let mut value: Value = serde_json::from_str(&d.to_json()).unwrap();
        value["format"] = Value::from("solidcraft/7");
        let original_table = value["configs"].clone();
        let roundtrip = read(&value.to_string()).unwrap();
        assert_eq!(roundtrip, d);
        assert_eq!(serde_json::to_value(&roundtrip.configs).unwrap(), original_table);
        assert_eq!(roundtrip.format, format_string(FORMAT));
        assert!(roundtrip.configuration_matches());
        value["format"] = Value::from(format_string(FORMAT + 1));
        value["configs"]["columns"] = serde_json::json!([{"unknown_future_column":"Body"}]);
        value["configs"]["rules"] = serde_json::json!({"unknown_future_rule": true});
        let opened = read(&value.to_string()).unwrap();
        let said = opened.newer_file.as_ref().unwrap();
        assert!(said.not_understood.iter().any(|what| what.contains("configs")), "{:?}", said.not_understood);
        let saved: Value = serde_json::from_str(&opened.to_json()).unwrap();
        assert_eq!(saved["configs"], value["configs"], "kept for the build that reads them");
    }

    #[test]
    fn configuration_joint_suppression_roundtrips() {
        use crate::config::{Column, ConfigRow};
        use crate::joints::{Joint, JointExprs, JointKind, JointOrigin, Snap};
        let mut d = Document::new("configured joint");
        let joint_id = d.allocate_id().unwrap();
        let origin = Snap::Frame { origin: cad_values::Vec3::ZERO, z: cad_values::Vec3::Z, x: None };
        d.assembly.joints.push(Joint {
            id: joint_id,
            name: "Angle1".into(),
            kind: JointKind::Rigid,
            a: JointOrigin::new(0, origin.clone()),
            b: JointOrigin::new(1, origin),
            values: Vec::new(),
            limits: Vec::new(),
            flip: false,
            offset: 0.0,
            offset_xy: [0.0; 2],
            angle: 0.0,
            suppressed: false,
            exprs: JointExprs::default(),
            captured: None,
            base_values: None,
            base_exprs: Vec::new(),
            starts_at: None,
            constraint: None,
            center_faces: false,
            dynamics: Vec::new(),
            reverse: false,
        });
        d.configs.columns = vec![Column::SuppressJoint(joint_id)];
        d.configs.rows = vec![
            std::sync::Arc::new(ConfigRow { id: d.allocate_id().unwrap(), name: "Fixed".into(), cells: vec!["false".into()] }),
            std::sync::Arc::new(ConfigRow { id: d.allocate_id().unwrap(), name: "Free".into(), cells: vec!["true".into()] }),
        ];
        d.apply_configuration("Free").unwrap();
        let opened = read(&d.to_json()).unwrap();
        assert_eq!(opened, d);
        assert!(opened.joint(joint_id).unwrap().suppressed);
        assert!(opened.configuration_matches());
    }

    /// #33176: the column is saved as `{"suppress_occurrence": id}`, and the occurrences the active
    /// row suppresses in `configs.suppressed_occurrences`, which is left out while there are none.
    #[test]
    fn configuration_occurrence_suppression_roundtrips() {
        use crate::config::{Column, ConfigRow};
        let mut d = Document::new("configured occurrence");
        let part = d.add_component(Some("Part"), 0).unwrap();
        let first = d.occurrence_of(part).unwrap().id;
        let spare = d.add_occurrence(part, 0, crate::IDENTITY).unwrap();
        d.configs.columns = vec![Column::SuppressOccurrence(spare)];
        d.configs.rows = vec![
            std::sync::Arc::new(ConfigRow { id: d.allocate_id().unwrap(), name: "With the spare".into(), cells: vec!["false".into()] }),
            std::sync::Arc::new(ConfigRow { id: d.allocate_id().unwrap(), name: "Without".into(), cells: vec!["true".into()] }),
        ];
        let saved: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        assert_eq!(saved["configs"]["columns"], serde_json::json!([{"suppress_occurrence": spare}]));
        assert!(saved["configs"].get("suppressed_occurrences").is_none(), "{}", saved["configs"]);
        d.apply_configuration("Without").unwrap();
        let saved: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        assert_eq!(saved["configs"]["suppressed_occurrences"], serde_json::json!([spare]));
        let opened = read(&d.to_json()).unwrap();
        assert_eq!(opened.configs, d.configs);
        assert_eq!(opened.active_occurrences().map(|o| o.id).collect::<Vec<_>>(), [first]);
        assert!(opened.configuration_matches());
    }

    #[test]
    fn configuration_folder_suppression_roundtrips() {
        use crate::config::{Column, ConfigRow};
        let mut d = Document::new("folder suppression");
        let feature = d
            .add_feature(
                crate::FeatureKind::Box {
                    corner: ["0".into(), "0".into(), "0".into()],
                    length: "10".into(),
                    width: "10".into(),
                    height: "10".into(),
                    operation: crate::Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                Some("Box1"),
            )
            .unwrap();
        let group = d.new_object_id().unwrap();
        d.timeline_groups.push(crate::TimelineGroup { id: group, name: "Details".into(), parent: None, features: vec![feature], joints: Vec::new() });
        d.configs.columns = vec![Column::SuppressFolder(group)];
        // The folder and its column hold the folder's id as a number, as before.
        let saved: serde_json::Value = serde_json::from_str(&d.to_json()).unwrap();
        let number = group.number().unwrap();
        let expected = (&serde_json::json!(number), &serde_json::json!({"suppress_folder": number}));
        assert_eq!((&saved["timeline_groups"][0]["id"], &saved["configs"]["columns"][0]), expected);
        d.configs.rows = vec![
            std::sync::Arc::new(ConfigRow { id: d.allocate_id().unwrap(), name: "On".into(), cells: vec!["false".into()] }),
            std::sync::Arc::new(ConfigRow { id: d.allocate_id().unwrap(), name: "Off".into(), cells: vec!["true".into()] }),
        ];
        d.apply_configuration("Off").unwrap();
        let opened = read(&d.to_json()).unwrap();
        assert_eq!(opened, d);
        assert!(opened.feature(feature).unwrap().suppressed);
        assert!(opened.configuration_matches());
    }

    #[test]
    fn version_seven_origin_sketch_keeps_geometry_dimension_ids_and_expressions() {
        use cad_values::Vec2;
        use solidcraft_sketch::{ConstraintKind, Sketch};
        let mut d = Document::new("legacy origin dimensions");
        d.set_param("reach", "25 mm", Some("mm"), None).unwrap();
        let dim = d.new_model_param("reach", "mm").unwrap();
        let mut sketch = Sketch::new();
        let end = sketch.add_point(Vec2::new(25.0, 0.0), Some("tip")).unwrap();
        let line = sketch.add_line_pts(0, end, Some("edge")).unwrap();
        sketch.add_constraint(ConstraintKind::Horizontal { l: line }, None).unwrap();
        sketch.add_constraint(ConstraintKind::Length { l: line, value: 25.0 }, Some(dim)).unwrap();
        d.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, Some("Dimensioned")).unwrap();
        let mut legacy: Value = serde_json::from_str(&d.to_json()).unwrap();
        legacy["format"] = Value::from("solidcraft/7");
        let mut features = legacy["features"].clone();
        pieces_in_shell_order(&mut features);
        for f in features.as_array_mut().into_iter().flatten() {
            f["kernel_piece_order"] = Value::Bool(true);
            f["least_face_piece_order"] = Value::Bool(true);
            f["guessed_side_names"] = Value::Bool(true);
        }
        let params = legacy["params"].clone();
        let upgraded = read(&legacy.to_string()).unwrap();
        d.features
            .iter_mut()
            .for_each(|f| (f.shell_piece_order, f.kernel_piece_order, f.least_face_piece_order, f.guessed_side_names) = (true, true, true, true));
        assert_eq!(upgraded, d);
        let upgraded_json: Value = serde_json::from_str(&upgraded.to_json()).unwrap();
        assert_eq!(upgraded_json["features"], features);
        assert_eq!(upgraded_json["params"], params);
        assert_eq!(read(&upgraded.to_json()).unwrap(), upgraded);
    }

    #[test]
    fn version_eight_persistent_angle_sweep_and_slot_dimensions_roundtrip() {
        use cad_values::Vec2;
        use solidcraft_sketch::{ConstraintKind, Sketch};
        let mut d = Document::new("persistent typed dimensions");
        let heading = d.new_model_param("45 deg", "deg").unwrap();
        let sweep = d.new_model_param("180 deg", "deg").unwrap();
        let overall = d.new_model_param("10 mm", "mm").unwrap();
        let mut sketch = Sketch::new();
        let end = sketch.add_point(Vec2::new(2.0, 2.0), None).unwrap();
        let line = sketch.add_line_pts(0, end, None).unwrap();
        let a = sketch.add_arc(Vec2::ZERO, Vec2::new(0.0, 2.0), Vec2::new(0.0, -2.0), [None; 3], None).unwrap();
        let b = sketch.add_arc(Vec2::new(6.0, 0.0), Vec2::new(6.0, -2.0), Vec2::new(6.0, 2.0), [None; 3], None).unwrap();
        sketch.add_constraint(ConstraintKind::LineAngle { l: line, value: std::f64::consts::FRAC_PI_4 }, Some(heading)).unwrap();
        sketch.add_constraint(ConstraintKind::ArcSweep { c: a, value: std::f64::consts::PI }, Some(sweep)).unwrap();
        sketch.add_constraint(ConstraintKind::SlotOverallLength { a, b, value: 10.0 }, Some(overall)).unwrap();
        d.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
        let mut saved: Value = serde_json::from_str(&d.to_json()).unwrap();
        assert_eq!(saved["format"], format_string(FORMAT));
        assert_eq!(read(&saved.to_string()).unwrap(), d);
        saved["format"] = Value::from(format_string(FORMAT + 1));
        saved["features"][0]["sketch"]["constraints"][0]["type"] = Value::from("future_dimension");
        let opened = read(&saved.to_string()).unwrap();
        assert!(matches!(opened.features[0].kind, crate::FeatureKind::NewerFileFeature { .. }));
        let again: Value = serde_json::from_str(&opened.to_json()).unwrap();
        assert_eq!(again["features"][0], saved["features"][0]);
    }

    #[test]
    fn bulk_input_repair_preserves_existing_names_and_reuses_surplus_names() {
        let mut d = Document::new("input repair");
        d.set_param("d2", "1", None, None).unwrap();
        for i in 0..5 {
            d.add_feature(
                crate::FeatureKind::Box {
                    corner: ["0".into(), "0".into(), "0".into()],
                    length: "10".into(),
                    width: "10".into(),
                    height: "10".into(),
                    operation: crate::Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                Some(&format!("Box{i}")),
            )
            .unwrap();
        }
        d.features[0].param_names = vec!["".into(), "custom".into(), "".into(), "d1".into(), "d2".into()];
        d.features[1].param_names.clear();
        d.features[2].param_names = vec!["d7".into(), "".into(), "d9".into()];
        d.features[3].param_names = vec!["d7".into(), "d11".into(), "d12".into(), "d1".into()];
        d.features[4].param_names.clear();
        let mut expected = d.clone();
        for id in expected.features.iter().map(|f| f.id).collect::<Vec<_>>() {
            expected.name_feature_inputs(id);
        }
        d.name_all_feature_inputs();
        assert_eq!(d, expected);
        assert_eq!(read(&d.to_json()).unwrap(), d);
    }

    #[test]
    fn large_unnamed_timeline_loads_with_unique_inputs() {
        let mut d = Document::new("large input repair");
        let id = d
            .add_feature(
                crate::FeatureKind::Box {
                    corner: ["0".into(), "0".into(), "0".into()],
                    length: "10".into(),
                    width: "10".into(),
                    height: "10".into(),
                    operation: crate::Operation::NewBody,
                    centred: false,
                    turn: None,
                },
                None,
            )
            .unwrap();
        let mut f = d.feature(id).unwrap().clone();
        f.param_names.clear();
        d.features = (1..=5000)
            .map(|id| {
                let mut f = f.clone();
                f.id = id;
                f
            })
            .collect();
        d.next_id = 5001;
        let back = read(&d.to_json()).unwrap();
        let names: Vec<_> = back.features.iter().flat_map(|f| &f.param_names).collect();
        assert_eq!(names.len(), 15000);
        assert_eq!(names.first().unwrap().as_str(), "d1");
        assert_eq!(names.last().unwrap().as_str(), "d15000");
        assert_eq!(names.iter().collect::<std::collections::BTreeSet<_>>().len(), names.len());
    }

    /// Deterministic draws for the input-name repair tests (xorshift64), so a failure names its case.
    struct Draws(u64);

    impl Draws {
        /// A number in `0..n`, for `n` above 0.
        fn below(&mut self, n: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % n as u64) as usize
        }
    }

    fn input_repair_box() -> crate::FeatureKind {
        crate::FeatureKind::Box {
            corner: ["0".into(), "0".into(), "0".into()],
            length: "10".into(),
            width: "10".into(),
            height: "10".into(),
            operation: crate::Operation::NewBody,
            centred: false,
            turn: None,
        }
    }

    /// `Document::name_all_feature_inputs` as it was while a freed `dN` lowered `next`, the
    /// reference for its names. Only the lines marked as counters are new. They return how often
    /// a freed name lowered `next`, and how often a name freed at or above `next` was given later.
    fn input_repair_that_restarts(d: &mut Document) -> (usize, usize) {
        let mut taken: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
        for name in d.params.iter().map(|p| &p.name).chain(d.features.iter().flat_map(|f| &f.param_names)) {
            *taken.entry(name.clone()).or_default() += 1;
        }
        let mut next = 1usize;
        let (mut lowered, mut given_later, mut freed_above) = (0, 0, std::collections::BTreeSet::new()); // counters
        for f in &mut d.features {
            let n = f.kind.inputs().len();
            for k in 0..n {
                if f.param_names.get(k).is_some_and(|name| !name.is_empty()) {
                    continue;
                }
                let name = loop {
                    let name = format!("d{next}");
                    next += 1;
                    if !taken.contains_key(&name) {
                        break name;
                    }
                };
                given_later += usize::from(freed_above.remove(&name)); // counter
                if f.param_names.len() <= k {
                    f.param_names.resize(k + 1, String::new());
                }
                if let Some(slot) = f.param_names.get_mut(k) {
                    *slot = name.clone();
                }
                taken.insert(name, 1);
            }
            for name in f.param_names.drain(n..) {
                if let Some(count) = taken.get_mut(&name) {
                    *count -= 1;
                    if *count == 0 {
                        taken.remove(&name);
                        if let Some(i) = name.strip_prefix('d').and_then(|s| s.parse::<usize>().ok())
                            && name == format!("d{i}")
                            && i > 0
                        {
                            if i < next {
                                lowered += 1; // counter
                            } else {
                                freed_above.insert(name.clone()); // counter
                            }
                            next = next.min(i);
                        }
                    }
                }
            }
        }
        (lowered, given_later)
    }

    /// A name as a damaged or hand-edited file may hold one. Often empty or a `dN` the repair
    /// also gives (up to d24), sometimes a `dN` the repair rarely reaches, sometimes a name that
    /// is not `dN` as the repair writes it (`d05` and `d+3` parse as 5 and 3).
    fn drawn_input_name(draws: &mut Draws) -> String {
        match draws.below(20) {
            0..=7 => String::new(),
            8..=14 => format!("d{}", 1 + draws.below(24)),
            15 | 16 => format!("d{}", 25 + draws.below(40)),
            _ => ["d0", "d05", "d007", "d-1", "dx", "d+3", "D2", "x1", "d", "d1.0"][draws.below(10)].to_string(),
        }
    }

    /// Up to four parameters and twelve features of zero to three inputs, each feature with up
    /// to three more names than inputs (fewer is missing names, more is surplus names).
    fn drawn_input_design(draws: &mut Draws, kinds: &[crate::Feature]) -> Document {
        let mut d = Document::new("drawn input names");
        for _ in 0..draws.below(5) {
            let name = drawn_input_name(draws);
            d.params.push(crate::Param { name, expr: "1".into(), unit: String::new(), comment: String::new(), model: false });
        }
        for id in 1..=draws.below(13) as u64 {
            let mut f = kinds[draws.below(kinds.len())].clone();
            f.id = id;
            f.param_names.clear();
            for _ in 0..draws.below(f.kind.inputs().len() + 4) {
                f.param_names.push(drawn_input_name(draws));
            }
            d.features.push(f);
            d.next_id = id + 1;
        }
        d
    }

    /// Thousands of drawn timelines get the names of the repair that lowered `next` to a freed
    /// name, and of `name_feature_inputs` feature by feature. The draws mix empty and missing
    /// names, repeats, names shared with parameters, surplus names written as `dN` or not, and
    /// freed names below and at or above `next`.
    #[test]
    fn bulk_input_repair_gives_the_names_of_the_repair_that_restarted_its_search() {
        let mut kinds_doc = Document::new("kinds");
        let at = || ["0".into(), "0".into(), "0".into()];
        let sketch = crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: solidcraft_sketch::Sketch::new() };
        let sphere = crate::FeatureKind::Sphere { center: at(), radius: "5".into(), operation: crate::Operation::NewBody };
        let torus = crate::FeatureKind::Torus { center: at(), major: "10".into(), minor: "2".into(), operation: crate::Operation::NewBody };
        for kind in [sketch, sphere, torus, input_repair_box()] {
            kinds_doc.add_feature(kind, None).unwrap();
        }
        let kinds = kinds_doc.features;
        assert_eq!(kinds.iter().map(|f| f.kind.inputs().len()).collect::<Vec<_>>(), [0, 1, 2, 3]);
        let names = |d: &Document| d.features.iter().map(|f| f.param_names.clone()).collect::<Vec<_>>();
        let mut draws = Draws(0x9e37_79b9_7f4a_7c15);
        let (mut lowered, mut given_later) = (0, 0);
        for case in 0..5000 {
            let drawn = drawn_input_design(&mut draws, &kinds);
            let mut old = drawn.clone();
            let (l, g) = input_repair_that_restarts(&mut old);
            (lowered, given_later) = (lowered + l, given_later + g);
            let mut new = drawn.clone();
            new.name_all_feature_inputs();
            assert_eq!(names(&new), names(&old), "case {case}, drawn {:?}", names(&drawn));
            assert_eq!(new.params, drawn.params);
            let mut one_by_one = drawn.clone();
            for id in drawn.features.iter().map(|f| f.id) {
                one_by_one.name_feature_inputs(id);
            }
            assert_eq!(names(&new), names(&one_by_one), "case {case}, drawn {:?}", names(&drawn));
        }
        assert!(lowered > 0 && given_later > 0, "the draws reach both kinds of freed name ({lowered}, {given_later})");
    }

    /// The shape of a slow file found by reading how designs are opened. Boxes 1 to m each have
    /// three unnamed inputs and one surplus name, dj for box j, and a last box names its inputs
    /// x1 to x3 and has the b surplus names d(m+2) to d(m+b+1). Before the repair the taken `dN`
    /// are d1 to dm and that block, so the lowest free name is d(m+1) and the lowest above the
    /// block d(m+b+2). Box 1 takes d(m+1), d(m+b+2) and d(m+b+3), then frees d1. When box j
    /// (from 2) is repaired, boxes 2 to j-1 hold d1 to d(j-2), box j-1 has just freed d(j-1),
    /// dj to dm are still surplus names, and boxes 1 to j-1 hold d(m+1) and d(m+b+2) to
    /// d(m+b+2j-1). So box j takes d(j-1), d(m+b+2j) and d(m+b+2j+1). The last box keeps its
    /// own three names and drops the block. Each name the search tries is either held before the
    /// repair (d1 to dm and the block), and tried once at most since the search never goes back
    /// down, or the name it then gives to one of the 3m unnamed inputs. So it tries at most
    /// 4m + b names (this repair tries 3m + b + 1). Lowering the search to each freed name made
    /// it pass the whole block again for every box, about m times (m+b) tries.
    #[test]
    fn freed_surplus_names_are_reused_without_passing_a_large_block_again() {
        let mut template = Document::new("freed input names");
        let id = template.add_feature(input_repair_box(), None).unwrap();
        let f = template.feature(id).unwrap().clone();
        assert_eq!(f.kind.inputs().len(), 3);
        let d = |i: usize| format!("d{i}");
        for (m, b) in [(2_000, 0), (2_000, 50_000)] {
            let mut design = Document::new("freed input names");
            for j in 1..=m {
                let mut f = f.clone();
                f.id = j as u64;
                f.param_names = vec![String::new(), String::new(), String::new(), d(j)];
                design.features.push(f);
            }
            let mut last = f.clone();
            last.id = m as u64 + 1;
            last.param_names = ["x1", "x2", "x3"].map(String::from).into_iter().chain((m + 2..=m + b + 1).map(d)).collect();
            design.features.push(last);
            design.next_id = m as u64 + 2;
            let json = design.to_json();
            crate::params::INPUT_NAME_TRIES.set(0);
            let back = read(&json).unwrap();
            let tries = crate::params::INPUT_NAME_TRIES.get();
            assert!(tries <= 4 * m + b, "{m} boxes, {b} block names, {tries} names tried");
            let mut expected = vec![vec![d(m + 1), d(m + b + 2), d(m + b + 3)]];
            expected.extend((2..=m).map(|j| vec![d(j - 1), d(m + b + 2 * j), d(m + b + 2 * j + 1)]));
            expected.push(["x1", "x2", "x3"].map(String::from).to_vec());
            assert_eq!(back.features.iter().map(|f| f.param_names.clone()).collect::<Vec<_>>(), expected, "{m} boxes, {b} block names");
        }
    }

    #[test]
    fn versions() {
        assert_eq!(version_of("solidcraft/1"), Some(1));
        assert_eq!(version_of("solidcraft/x"), None);
        // Compatibility shim: files saved before the rename carry the legacy tag.
        assert_eq!(version_of("solvecraft/13"), Some(13));
        assert_eq!(version_of("solvecraftx/13"), None);
        let d = Document::new("A");
        assert_eq!(d.format, format_string(FORMAT));
        let back = read(&d.to_json()).unwrap();
        assert_eq!(back, d);
    }

    #[test]
    fn old_xz_and_nested_offsets_keep_their_frame() {
        let mut doc = Document::new("old XZ");
        let id = doc
            .add_feature(
                crate::FeatureKind::ConstructionPlane {
                    plane: crate::PlaneRef::Offset { base: Box::new(crate::PlaneRef::Origin { name: "XZ".into() }), distance: "7 mm".into() },
                },
                None,
            )
            .unwrap();
        let mut json: Value = serde_json::from_str(&doc.to_json()).unwrap();
        json["format"] = Value::from("solidcraft/5");
        let migrated = read(&json.to_string()).unwrap();
        let crate::FeatureKind::ConstructionPlane { plane } = &migrated.feature(id).unwrap().kind else { panic!("plane") };
        let (values, errors) = migrated.param_values();
        assert!(errors.is_empty());
        let p = migrated.resolve_plane(&values, plane, 0).unwrap();
        assert_eq!(p.y, cad_values::Vec3::Z);
        assert_eq!(p.normal(), -cad_values::Vec3::Y);
        assert_eq!(p.origin, cad_values::Vec3::new(0.0, -7.0, 0.0));
        assert_eq!(read(&migrated.to_json()).unwrap(), migrated);
        let fresh = doc.resolve_plane(&values, &crate::PlaneRef::Origin { name: "XZ".into() }, 0).unwrap();
        assert_eq!(fresh.normal(), cad_values::Vec3::Y);
    }

    #[test]
    fn older_upgraded_newer_opened_others_rejected() {
        let mut v: Value = serde_json::from_str(&Document::new("A").to_json()).unwrap();
        v["format"] = Value::from("solidcraft/1");
        assert_eq!(read(&v.to_string()).unwrap().format, format_string(FORMAT));
        v.as_object_mut().unwrap().remove("format");
        assert!(read(&v.to_string()).is_ok(), "a file without a format is format 1");
        v["format"] = Value::from(format_string(FORMAT + 1));
        assert_eq!(read(&v.to_string()).unwrap().newer_file.unwrap().format, FORMAT + 1);
        for bad in ["solidcraft/0", "acad/3", "solidcraft/-1", "solidcraft/99999999999999999999"] {
            v["format"] = Value::from(bad);
            assert!(read(&v.to_string()).is_err(), "{bad}");
        }
        assert!(read("[]").is_err());
        // Format 2 body colours become body appearances.
        let mut old: Value = serde_json::from_str(&Document::new("A").to_json()).unwrap();
        old["format"] = Value::from("solidcraft/2");
        old["appearances"] = serde_json::json!({"Body1": [200, 10, 20]});
        let d = read(&old.to_string()).unwrap();
        let l = d.appearances.bodies.get("Body1").unwrap();
        // Format 3 joints (aligned unless flipped) keep their placement.
        let mut j: Value = serde_json::from_str(&Document::new("A").to_json()).unwrap();
        j["format"] = Value::from("solidcraft/3");
        j["assembly"] = serde_json::json!({"joints": [{"id": 1, "name": "J", "kind": "rigid", "a": {"occurrence": 0, "snap": {"type": "point", "point": [0, 0, 0]}}, "b": {"occurrence": 0, "snap": {"type": "point", "point": [0, 0, 0]}}}]});
        let dj = read(&j.to_string()).unwrap();
        assert!(dj.assembly.joints[0].flip, "aligned before = not mated now");
        assert_eq!((l.color, l.opacity, l.name.as_str()), ([200, 10, 20], 1.0, "Custom"));
        let mut v: Value = serde_json::from_str(&Document::new("A").to_json()).unwrap();
        v["huge"] = Value::from(1e300);
        assert!(read(&v.to_string()).is_err(), "out-of-range numbers anywhere");
        assert!(read("{\"format\": 2}").is_err());
    }

    /// Every sketch in the timeline is solved when the design opens, and the solver sizes its
    /// dense matrices by the sketch. The caps interactive editing enforces have to hold for a
    /// file too, before the arrays are deserialised.
    #[test]
    fn oversized_sketches_are_refused_before_typed_decoding() {
        use solidcraft_sketch::{CEILING_CONSTRAINTS, CEILING_CURVES, CEILING_POINTS, MAX_POINTS, Sketch};

        // A sketch right at the point cap, chained by coincident constraints.
        let mut sketch = Sketch::new();
        let mut previous = 0;
        while sketch.points.len() < MAX_POINTS {
            let i = sketch.add_point(cad_values::Vec2::new(0.001 * sketch.points.len() as f64, 0.0), None).unwrap();
            sketch.add_constraint(solidcraft_sketch::ConstraintKind::Coincident { p: previous, q: i }, None).unwrap();
            previous = i;
        }
        let mut doc = Document::new("big sketch");
        doc.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
        let at_cap: Value = serde_json::from_str(&doc.to_json()).unwrap();
        assert!(read(&at_cap.to_string()).is_ok(), "a sketch at the caps must still load");

        // One past each ceiling, grown at the JSON level: no typed array is ever built.
        for (key, cap) in [("points", CEILING_POINTS), ("constraints", CEILING_CONSTRAINTS), ("curves", CEILING_CURVES)] {
            let mut value = at_cap.clone();
            let slot = &mut value["features"][0]["sketch"][key];
            let first = slot.as_array().and_then(|a| a.first()).cloned().unwrap_or(Value::Null);
            *slot = Value::Array(vec![first; cap + 1]);
            let error = read(&value.to_string()).unwrap_err().to_string();
            assert!(error.contains("sketch too large"), "{key}: {error}");
        }

        // 3D constraints (#10608): a stale one (it names a fit point its curve does not have) is
        // pruned as the design opens, up to the ceiling; one past the ceiling is refused first, so a huge
        // list is neither built nor pruned away.
        let mut sketch = Sketch::new();
        let v = cad_values::Vec3::new;
        let w = sketch.add_drawn_wire_in(&[v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)], solidcraft_sketch::WireSpace::Component).unwrap();
        let p = solidcraft_sketch::WirePoint { wire: w, index: 0 };
        sketch.add_wire_constraint(solidcraft_sketch::WireConstraintKind::Fix { p, at: v(0.0, 0.0, 0.0), exprs: None }).unwrap();
        let mut doc = Document::new("3D constraints");
        doc.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
        let mut stale: Value = serde_json::from_str(&doc.to_json()).unwrap();
        let entry = &mut stale["features"][0]["sketch"]["wire_constraints"][0];
        assert!(entry.to_string().contains("\"index\":0"), "the Fix names fit point 0: {entry}");
        *entry = serde_json::from_str(&entry.to_string().replace("\"index\":0", "\"index\":9")).unwrap();
        let one = stale["features"][0]["sketch"]["wire_constraints"][0].clone();
        for (count, loads) in [(CEILING_CONSTRAINTS, true), (CEILING_CONSTRAINTS + 1, false)] {
            let mut value = stale.clone();
            value["features"][0]["sketch"]["wire_constraints"] = Value::Array(vec![one.clone(); count]);
            match read(&value.to_string()) {
                Ok(d) => {
                    assert!(loads, "{count} 3D constraints must be refused");
                    let crate::FeatureKind::Sketch { sketch, .. } = &d.features[0].kind else { panic!("sketch") };
                    assert!(sketch.wire_constraints.is_empty(), "the stale ones are pruned");
                }
                Err(e) => assert!(!loads && e.to_string().contains("sketch too large"), "{count}: {e}"),
            }
        }
    }

    /// #10874: a design whose sketch is past the default limit (made where Preferences › Sketch ›
    /// Largest sketch was raised) passes the size check when it opens, whatever the limit here.
    #[test]
    fn a_sketch_past_the_default_limit_opens() {
        use solidcraft_sketch::{MAX_CURVES, MAX_POINTS};
        let points: Vec<Value> = (0..MAX_POINTS + 1).map(|i| serde_json::json!({"id": format!("p{}", i + 1), "pos": [i as f64, 0.0]})).collect();
        let curves: Vec<Value> =
            (0..MAX_CURVES + 1).map(|i| serde_json::json!({"id": format!("l{}", i + 1), "kind": {"type": "line", "a": i, "b": i + 1}})).collect();
        let mut v: Value = serde_json::from_str(&Document::new("dense drawing").to_json()).unwrap();
        v["features"] = serde_json::json!([{"type": "sketch", "sketch": {"points": points, "curves": curves}}]);
        assert!(validate_design_value(&v).is_ok(), "{} points and {} curves", MAX_POINTS + 1, MAX_CURVES + 1);
    }

    fn two_components_one_occurrence() -> Document {
        let mut d = Document::new("ids");
        let a = d.add_component(None, 0).unwrap();
        d.add_component(None, 0).unwrap();
        d.add_occurrence(a, 0, crate::IDENTITY).unwrap();
        d
    }

    fn edited(d: &Document, f: impl FnOnce(&mut Value)) -> String {
        let mut v: Value = serde_json::from_str(&d.to_json()).unwrap();
        f(&mut v);
        v.to_string()
    }

    #[test]
    fn occurrences_added_on_open_take_fresh_ids_and_the_design_reopens() {
        let mut d = Document::new("Legacy");
        d.add_component(None, 0).unwrap();
        let b = d.add_component(None, 0).unwrap();
        // No `next_id`, `b` without its occurrence, and the other occurrence on id 1.
        let json = edited(&d, |v| {
            v.as_object_mut().unwrap().remove("next_id");
            let occurrences = v["occurrences"].as_array_mut().unwrap();
            occurrences.retain(|o| o["component"] != b);
            occurrences[0]["id"] = 1.into();
        });
        let back = read(&json).unwrap();
        assert_eq!(back.occurrences.len(), 2);
        assert!(back.occurrences.iter().any(|o| o.component == b));
        assert!(all_unique(back.occurrences.iter().map(|o| o.id)), "{:?}", back.occurrences);
        read(&back.to_json()).unwrap();
    }

    #[test]
    fn missing_or_stale_next_id_does_not_reuse_existing_ids() {
        let d = two_components_one_occurrence();
        let largest = d.components.iter().map(|c| c.id).chain(d.occurrences.iter().map(|o| o.id)).max().unwrap();
        for stale in [None, Some(0), Some(1)] {
            let json = edited(&d, |v| {
                let o = v.as_object_mut().unwrap();
                match stale {
                    Some(n) => o.insert("next_id".into(), n.into()),
                    None => o.remove("next_id"),
                };
            });
            let mut back = read(&json).unwrap();
            assert!(back.next_id > largest, "next_id {} after load with {stale:?}", back.next_id);
            let fresh = back.add_component(None, 0).unwrap();
            assert!(fresh > largest, "new component reused id {fresh}");
        }
    }

    /// #1017. An import's rigid group takes its id from the shared counter. A design whose saved
    /// `next_id` is missing or stale must not hand that id out again, in memory or after it opens.
    #[test]
    fn a_stale_next_id_never_reuses_a_rigid_group_id() {
        let mut d = two_components_one_occurrence();
        let component = d.components[0].id;
        let members = d.occurrences.iter().map(|o| o.id).collect();
        let group = d.allocate_id().unwrap();
        d.assembly.rigid_groups.push(crate::joints::RigidGroup { id: group, name: "Board".into(), component, members });
        d.next_id = group;
        assert!(d.next_item_id().unwrap() > group, "next_item_id {} with the group at {group}", d.next_item_id().unwrap());
        for stale in [None, Some(0), Some(group)] {
            let json = edited(&d, |v| {
                let o = v.as_object_mut().unwrap();
                match stale {
                    Some(n) => o.insert("next_id".into(), n.into()),
                    None => o.remove("next_id"),
                };
            });
            let mut back = read(&json).unwrap();
            assert_eq!(back.assembly.rigid_groups.len(), 1, "the group survives loading with {stale:?}");
            assert!(back.next_id > group, "next_id {} after load with {stale:?}, group at {group}", back.next_id);
            let fresh = back.allocate_id().unwrap();
            assert!(fresh > group, "a new object reused the rigid group's id {fresh} with {stale:?}");
        }
    }

    /// Loading gives an occurrence to each component that has none, as an older design may have.
    /// With a missing or stale saved `next_id`, that occurrence must not take an id the design
    /// already uses, a rigid group's included, so the counter is repaired before it is made.
    #[test]
    fn an_occurrence_made_while_loading_takes_no_id_in_use() {
        let mut d = two_components_one_occurrence();
        let (first, second) = (d.components[0].id, d.components[1].id);
        let members = d.occurrences.iter().filter(|o| o.component == first).map(|o| o.id).collect();
        let group = d.allocate_id().unwrap();
        d.assembly.rigid_groups.push(crate::joints::RigidGroup { id: group, name: "Board".into(), component: first, members });
        for stale in [None, Some(0), Some(1), Some(group)] {
            let json = edited(&d, |v| {
                let o = v.as_object_mut().unwrap();
                match stale {
                    Some(n) => o.insert("next_id".into(), n.into()),
                    None => o.remove("next_id"),
                };
                // The file leaves out the second component's occurrences, so loading makes one.
                if let Some(list) = o.get_mut("occurrences").and_then(Value::as_array_mut) {
                    list.retain(|x| x.get("component").and_then(Value::as_u64) != Some(second));
                }
            });
            let saved: Value = serde_json::from_str(&json).unwrap();
            let kept = saved["occurrences"].as_array().map_or(0, |l| l.iter().filter(|x| x["component"].as_u64() == Some(second)).count());
            assert_eq!(kept, 0, "the file holds no occurrence of the second component");
            let back = read(&json).unwrap();
            assert!(back.occurrences.iter().any(|x| x.component == second), "loading gave the second component an occurrence with {stale:?}");
            let mut ids: Vec<u64> = back
                .components
                .iter()
                .map(|c| c.id)
                .chain(back.occurrences.iter().map(|o| o.id))
                .chain(back.assembly.rigid_groups.iter().map(|g| g.id))
                .collect();
            let all = ids.len();
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(ids.len(), all, "an id is used twice after loading with {stale:?}: {ids:?}");
        }
    }

    /// How loading placed each component that has no occurrence before it kept what it looks up
    /// in sets and maps, copied as it was. It called `Document::add_occurrence` (copied below as
    /// it was) once per component, and each call looked through the whole design.
    fn old_place_unplaced(d: &mut Document) -> Result<()> {
        let missing: Vec<(u64, u64)> =
            d.components.iter().filter(|c| !d.occurrences.iter().any(|o| o.component == c.id)).map(|c| (c.id, c.parent)).collect();
        for (c, p) in missing {
            old_add_occurrence(d, c, p, crate::IDENTITY)?;
        }
        Ok(())
    }

    fn old_add_occurrence(d: &mut Document, component: u64, parent: u64, transform: crate::Mat) -> Result<u64> {
        if component == 0 || !d.components.iter().any(|c| c.id == component) {
            return Err(DocError::Unknown(format!("component {component}")));
        }
        if old_inside_component(d, parent, component) {
            return Err(DocError::Invalid("a component can't contain itself".into()));
        }
        if d.occurrences.len() >= 100_000 {
            return Err(DocError::Invalid("too many occurrences".into()));
        }
        if !crate::is_placement(&transform) {
            return Err(DocError::Invalid("an occurrence's placement must be a rigid motion (no scaling or mirroring) within 1e9 mm".into()));
        }
        let id = d.next_id.max(1);
        d.next_id = id.checked_add(1).ok_or_else(|| DocError::Invalid("too many items in the design".into()))?;
        let cname = d.components.iter().find(|c| c.id == component).map(|c| c.name.clone()).unwrap_or_default();
        let next = d.occurrences.iter().filter(|o| o.component == component).count() + 1;
        let free = |k: &usize| {
            let name = format!("{cname}:{k}");
            !d.occurrences.iter().any(|o| o.name == name)
        };
        let k = std::iter::once(next).chain(1..).find(free).unwrap_or(next);
        d.occurrences.push(crate::Occurrence {
            id,
            component,
            parent,
            name: format!("{cname}:{k}"),
            transform,
            base_transform: None,
            grounded: false,
            expressed_moves: Vec::new(),
            bom_type: None,
        });
        Ok(id)
    }

    fn old_component_within(d: &Document, a: u64, b: u64) -> bool {
        let mut c = a;
        for _ in 0..1000 {
            if c == b {
                return true;
            }
            if c == 0 {
                return false;
            }
            match d.components.iter().find(|x| x.id == c) {
                Some(x) => c = x.parent,
                None => return false,
            }
        }
        false
    }

    fn old_inside_component(d: &Document, parent: u64, component: u64) -> bool {
        if old_component_within(d, parent, component) {
            return true;
        }
        let tree = crate::occurrence_tree::OccurrenceTree::new(d);
        let mut stack = vec![component];
        let mut seen = std::collections::BTreeSet::new();
        while let Some(c) = stack.pop() {
            if !seen.insert(c) || seen.len() > crate::MAX_PLACEMENTS {
                continue;
            }
            for o in tree.children(c) {
                if o.component == parent {
                    return true;
                }
                stack.push(o.component);
            }
        }
        false
    }

    /// Numbers for drawn designs, the same on every run (splitmix64).
    struct Draw(u64);

    impl Draw {
        fn below(&mut self, n: u64) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            (z ^ (z >> 31)) % n.max(1)
        }

        fn pick<'a>(&mut self, of: &[&'a str]) -> &'a str {
            of[self.below(of.len() as u64) as usize]
        }
    }

    fn occurrence(id: u64, component: u64, parent: u64, name: String) -> crate::Occurrence {
        crate::Occurrence {
            id,
            component,
            parent,
            name,
            transform: crate::IDENTITY,
            base_transform: None,
            grounded: false,
            expressed_moves: Vec::new(),
            bom_type: None,
        }
    }

    /// A small design with components to place while loading. Components share a name or have
    /// their own, names hold colons and digits, occurrences take the names other components'
    /// occurrences would, leave gaps between numbers or end in what only looks like a number
    /// (`P:01`, `P:+2`), components sit in other components or in unknown ones, and some
    /// placements fail (an unknown component 0, a component inside itself through its parents or
    /// its placements, no id left).
    fn drawn_design(draw: &mut Draw) -> Document {
        const NAMES: [&str; 9] = ["P", "P", "A", "A:1", "P:2", "7", "", "x:y:3", "P:1:1"];
        let mut d = Document::new("drawn");
        let n = draw.below(8) + 1;
        for i in 1..=n {
            // Mostly its own id, sometimes 0 or another component's (a damaged file).
            let id = match draw.below(25) {
                0 => 0,
                1 => draw.below(n) + 1,
                _ => i,
            };
            // Mostly the root, else a component of the design (itself too) or an unknown one.
            let parent = match draw.below(8) {
                0..=3 => 0,
                4..=6 => draw.below(n + 1),
                _ => 900 + draw.below(2),
            };
            d.components.push(crate::Component { id, name: draw.pick(&NAMES).into(), parent, ..Default::default() });
        }
        for i in 0..draw.below(12) {
            let component = match draw.below(10) {
                0 => 0,
                1 => 900,
                _ => draw.below(n) + 1,
            };
            let parent = if draw.below(3) == 0 { draw.below(n) + 1 } else { 0 };
            let name = match draw.below(6) {
                0 => draw.pick(&NAMES).to_string(),
                1 => format!("o{i}"),
                2 => format!("{}:{}", draw.pick(&NAMES), draw.pick(&["01", "+2", "0", "2x", " 3", "18446744073709551617"])),
                _ => format!("{}:{}", draw.pick(&NAMES), draw.below(5) + 1),
            };
            d.occurrences.push(occurrence(500 + i, component, parent, name));
        }
        d.next_id = match draw.below(10) {
            0 => u64::MAX - draw.below(3),
            1 => 0,
            _ => 600 + draw.below(3),
        };
        d
    }

    /// Loading gives each component without an occurrence the occurrence one `add_occurrence`
    /// call per component gave, with the same names, ids, parents and order, or fails at the same
    /// component with the same error. A command adding occurrences afterwards gets what it got
    /// before too.
    #[test]
    fn loading_places_unplaced_components_as_one_add_occurrence_each_did() {
        let mut draw = Draw(0x5eed_1017);
        let mut scaled = crate::IDENTITY;
        scaled[0][0] = 2.0;
        let mut outcomes = std::collections::BTreeMap::<String, usize>::new();
        for case in 0..5000 {
            let design = drawn_design(&mut draw);
            let shown = || {
                let components: Vec<_> = design.components.iter().map(|c| (c.id, &c.name, c.parent)).collect();
                let occurrences: Vec<_> = design.occurrences.iter().map(|o| (o.id, o.component, o.parent, &o.name)).collect();
                format!("case {case}, next id {}, components {components:?}, occurrences {occurrences:?}", design.next_id)
            };
            let (mut old, mut new) = (design.clone(), design.clone());
            let was = old_place_unplaced(&mut old);
            assert_eq!(new.place_unplaced_components(), was, "{}", shown());
            assert_eq!(new.occurrences, old.occurrences, "{}", shown());
            assert_eq!(new.next_id, old.next_id, "{}", shown());
            *outcomes.entry(was.err().map_or("placed".into(), |e| e.to_string())).or_default() += 1;
            for _ in 0..3 {
                let (component, parent) = (draw.below(10), draw.below(10));
                let transform = if draw.below(8) == 0 { scaled } else { crate::IDENTITY };
                let was = old_add_occurrence(&mut old, component, parent, transform);
                assert_eq!(new.add_occurrence(component, parent, transform), was, "{}, then {component} into {parent}", shown());
                assert_eq!(new.occurrences, old.occurrences, "{}, then {component} into {parent}", shown());
                assert_eq!(new.next_id, old.next_id, "{}, then {component} into {parent}", shown());
            }
        }
        for outcome in ["placed", "unknown component 0", "a component can't contain itself", "too many items in the design"] {
            assert!(outcomes.contains_key(outcome), "no drawn design ended with {outcome}, outcomes {outcomes:?}");
        }
    }

    /// Near the cap of 100 000 occurrences, loading stops at the component where one
    /// `add_occurrence` per component stopped. Two short of the cap, three components named P
    /// are to be placed. The first takes `P:1` (no occurrence has a name starting with P) and
    /// the first id, the second finds `P:1` taken and takes `P:2`, and the third is refused. At
    /// the cap, a component inside itself is refused as that, since it is checked before the
    /// count.
    #[test]
    fn loading_stops_at_the_occurrence_cap_where_add_occurrence_did() {
        let component =
            |id: u64, parent: u64| crate::Component { id, name: if id == 1 { "Big".into() } else { "P".into() }, parent, ..Default::default() };
        let mut short = Document::new("two short of the cap");
        short.components = vec![component(1, 0), component(2, 0), component(3, 0), component(4, 0)].into();
        short.occurrences = (1..=99_998).map(|i| occurrence(10 + i, 1, 0, format!("Big:{i}"))).collect();
        short.next_id = 200_000;
        let mut full = short.clone();
        full.name = "at the cap".into();
        full.components[1].parent = 2;
        full.occurrences.extend((99_999..=100_000).map(|i| occurrence(10 + i, 1, 0, format!("Big:{i}"))));
        let expected = [Err(DocError::Invalid("too many occurrences".into())), Err(DocError::Invalid("a component can't contain itself".into()))];
        let mut loaded = Vec::new();
        for (design, expected) in [short, full].into_iter().zip(expected) {
            let (mut old, mut new) = (design.clone(), design.clone());
            assert_eq!(old_place_unplaced(&mut old), expected, "{}", design.name);
            assert_eq!(new.place_unplaced_components(), expected, "{}", design.name);
            assert_eq!(new.occurrences, old.occurrences, "{}", design.name);
            assert_eq!(new.next_id, old.next_id, "{}", design.name);
            loaded.push(new);
        }
        let placed: Vec<_> = loaded[0].occurrences[99_998..].iter().map(|o| (o.id, o.component, o.parent, o.name.as_str())).collect();
        assert_eq!(placed, [(200_000, 2, 0, "P:1"), (200_001, 3, 0, "P:2")]);
        assert_eq!(loaded[0].next_id, 200_002);
        assert_eq!(loaded[1].occurrences.len(), 100_000, "nothing is placed at the cap");
    }

    /// The shape of a design built by a code audit of how designs are read, at a tenth of its
    /// size. Component 1 (A) has 9 000 occurrences named `P:1` to `P:9000`, and the 999
    /// components named P (ids 2 to 1000) have none. Loading places them in file order. Each has
    /// no occurrence yet, so it tries `P:1` first, which is taken, and then takes the first free
    /// number. `P:1` to `P:9000` are taken by the file and the components before it took one
    /// each, so component `k` gets `P:{8999 + k}`, which is `P:9001` to `P:9999`. The largest id
    /// in the file is 109 000, so new ids start at 109 001 and component `k` gets `108 999 + k`,
    /// in the root, and the counter ends at 110 000.
    #[test]
    fn loading_names_many_unplaced_components_past_many_taken_numbers() {
        let components: Vec<Value> =
            std::iter::once(serde_json::json!({"id": 1, "name": "A"})).chain((2..=1000).map(|k| serde_json::json!({"id": k, "name": "P"}))).collect();
        let occurrences: Vec<Value> = (1..=9000).map(|i| serde_json::json!({"id": 100_000 + i, "component": 1, "name": format!("P:{i}")})).collect();
        let json = edited(&Document::new("audit shape"), |v| {
            v["components"] = components.into();
            v["occurrences"] = occurrences.into();
        });
        let d = read(&json).unwrap();
        let placed: Vec<_> = d.occurrences[9000..].iter().map(|o| (o.id, o.component, o.parent, o.name.clone())).collect();
        let expected: Vec<_> = (2..=1000u64).map(|k| (108_999 + k, k, 0, format!("P:{}", 8999 + k))).collect();
        assert_eq!(placed, expected);
        assert_eq!(d.next_id, 110_000);
    }

    /// Joint origins at a face's centre came from the face's mesh up to 0.69.0 (format 98) and are
    /// exact from 0.70.0 (format 99): only those an older design holds are kept at the mesh's
    /// centre, wherever the design has them, and a save keeps the mark (#39653).
    #[test]
    fn face_centre_origins_saved_before_format_99_keep_their_mesh_centre() {
        use crate::joints::{Coupling, Snap};
        use serde_json::json;

        let centre = json!({"type": "face_center", "pick": [0, 0, 5], "face": "F1:top"});
        let on = |snap: &Value| json!({"occurrence": 0, "snap": snap});
        let wall = |name: &str| json!({"pick": [0, 0, 0], "face": name});
        let between = json!({"type": "between_faces", "a": wall("F1:+x"), "b": wall("F1:-x"), "snap": centre});
        let rim = json!({"type": "circle_center", "pick": [0, 0, 5], "face": "F1:side"});
        let saved = |format: u32| {
            edited(&Document::new("Joined"), |v| {
                v["format"] = json!(format_string(format));
                v.as_object_mut().unwrap().remove("format_pending");
                v["assembly"] = json!({
                    "joints": [{"id": 100, "name": "Seat", "kind": "rigid", "a": on(&centre), "b": on(&between)}],
                    "origins": [{"name": "Middle", "origin": on(&centre)}, {"name": "Rim", "origin": on(&rim)}],
                    "links": [{"a": 100, "b": 100, "ratio": 1.0, "coupling": {
                        "type": "cam", "profile": {"type": "sketch", "sketch": 1}, "tip": on(&centre)}}]
                });
            })
        };
        let marked = |snap: &Snap| match snap {
            Snap::FaceCenter { mesh_centre, .. } => *mesh_centre,
            Snap::BetweenFaces { snap: Some(inner), .. } => matches!(**inner, Snap::FaceCenter { mesh_centre: true, .. }),
            other => panic!("{other:?}"),
        };
        for (format, kept) in [(98, true), (99, false), (100, false)] {
            let d = read(&saved(format)).unwrap_or_else(|e| panic!("format {format}: {e}"));
            let asm = &d.assembly;
            let Some(Coupling::Cam(cam)) = &asm.links[0].coupling else { panic!("the cam") };
            let snaps = [&asm.joints[0].a.snap, &asm.joints[0].b.snap, &asm.origins[0].origin.snap, &cam.tip.as_ref().unwrap().snap];
            assert_eq!(snaps.map(marked), [kept; 4], "format {format}");
            assert!(matches!(asm.origins[1].origin.snap, Snap::CircleCenter { .. }));
            assert_eq!(d.to_json().contains("mesh_centre"), kept, "format {format}: nothing is saved without the mark");
            assert_eq!(read(&d.to_json()).unwrap().assembly, d.assembly, "format {format}: saved and opened again");
        }
    }

    #[test]
    fn older_auxiliary_ids_advance_the_saved_counter_before_deletion() {
        use serde_json::json;

        let origin = json!({"occurrence": 0, "snap": {"type": "point", "point": [0, 0, 0]}});
        let cases = [
            ("browser_groups", json!({"id": 100, "name": "Group", "component": 0, "folder": "bodies", "items": []})),
            ("timeline_groups", json!({"id": 100, "name": "Folder", "features": []})),
            (
                "canvases",
                json!({"id": 100, "name": "Canvas", "format": "png", "data": "", "pixels": [1, 1],
                    "plane": {"type": "origin", "name": "XY"}, "center": [0, 0], "width": 10,
                    "angle": 0, "opacity": 0.5, "flip": false, "visible": true}),
            ),
            ("point_clouds", json!({"id": 100, "name": "Scan", "origin": [0, 0, 0], "points": ""})),
            ("notes", json!({"id": 100, "anchor": [0, 0, 0], "text": "Note"})),
            ("bend_notes", json!({"id": 100, "face": {"body": "Sheet1", "origin_feature": 3, "name": "f3:bend1:in"}})),
            ("joints", json!({"id": 100, "name": "Joint", "kind": "rigid", "a": origin, "b": origin})),
            ("contact_sets", json!({"id": 100, "name": "Contact", "occurrences": []})),
            ("studies", json!({"id": 100, "name": "Study", "steps": 10, "keys": []})),
            ("exploded", json!({"id": 100, "name": "View", "moves": []})),
            ("configs", json!({"columns": [], "rows": [{"id": 100, "name": "Row", "cells": []}]})),
        ];
        for (field, item) in cases {
            let json = edited(&Document::new("Legacy IDs"), |v| {
                v.as_object_mut().unwrap().remove("next_id");
                if matches!(field, "browser_groups" | "timeline_groups" | "canvases" | "point_clouds" | "notes" | "bend_notes") {
                    v[field] = json!([item]);
                } else if field == "configs" {
                    v[field] = item;
                } else {
                    v["assembly"] = json!({field: [item]});
                }
            });
            let mut back = read(&json).unwrap_or_else(|e| panic!("{field}: {e}"));
            assert_eq!(back.next_id, 101, "{field}");
            if matches!(field, "canvases" | "point_clouds" | "notes" | "bend_notes") {
                // A canvas's, point cloud's, note's or bend note's id saves as the number it
                // loaded as (#1017), and a text id does not load.
                let saved: Value = serde_json::from_str(&back.to_json()).unwrap();
                assert_eq!(saved[field][0]["id"], json!(100), "{field}");
                let text = json.replace("\"id\":100", "\"id\":\"00000000000000000000000034\"");
                assert_ne!(text, json, "{field}: the id is in the file");
                assert!(read(&text).is_err(), "{field}: a text id is refused");
            }
            back.browser_groups.clear();
            back.timeline_groups.clear();
            back.canvases.clear();
            back.point_clouds.clear();
            back.notes.clear();
            back.bend_notes.clear();
            back.assembly = Default::default();
            back.configs = Default::default();
            let mut reopened = read(&back.to_json()).unwrap();
            assert_eq!(reopened.allocate_id().unwrap(), 101, "{field}: deleted legacy id was forgotten");
            assert_eq!(reopened.allocate_id().unwrap(), 102, "{field}");
        }
    }

    #[test]
    fn duplicate_component_or_occurrence_ids_are_a_damaged_design() {
        let d = two_components_one_occurrence();
        let dup_component = edited(&d, |v| v["components"][1]["id"] = v["components"][0]["id"].clone());
        let dup_occurrence = edited(&d, |v| {
            let first = v["occurrences"][0].clone();
            v["occurrences"].as_array_mut().unwrap().push(first);
        });
        for json in [dup_component, dup_occurrence] {
            let error = read(&json).unwrap_err().to_string();
            assert!(error.contains("damaged design"), "{error}");
        }
    }

    /// An integer-valued coordinate is range-checked like a float one, while ids and counters
    /// may still be large integers (solidcraft#5021).
    #[test]
    fn integer_valued_coordinates_are_range_checked_and_large_ids_still_load() {
        let mut sketch = solidcraft_sketch::Sketch::new();
        sketch.add_point(cad_values::Vec2::new(40.0, 0.0), None).unwrap();
        let mut d = Document::new("range");
        d.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch }, None).unwrap();
        let last = |v: &Value| v["features"][0]["sketch"]["points"].as_array().map_or(0, |a| a.len() - 1);
        for huge in ["9223372036854775808", "4294967295", "2000000000", "-2000000000"] {
            let json = edited(&d, |v| {
                let i = last(v);
                v["features"][0]["sketch"]["points"][i]["pos"][1] = serde_json::from_str(huge).unwrap();
            });
            let error = read(&json).unwrap_err().to_string();
            assert!(error.contains("damaged design") && error.contains("out of range"), "{huge}: {error}");
        }
        // In range, an integer-valued coordinate is fine.
        let json = edited(&d, |v| {
            let i = last(v);
            v["features"][0]["sketch"]["points"][i]["pos"][1] = 1_000_000_000u64.into();
        });
        assert!(read(&json).is_ok());
        // Ids and counters are integers and may be past the coordinate limit.
        let json = edited(&d, |v| {
            v["features"][0]["id"] = 5_000_000_000u64.into();
            v["next_id"] = 5_000_000_001u64.into();
        });
        let back = read(&json).unwrap();
        assert_eq!(back.features[0].id, 5_000_000_000);
    }

    #[test]
    fn exhausted_id_space_is_an_error_not_a_panic() {
        let d = two_components_one_occurrence();
        let json = edited(&d, |v| v["next_id"] = u64::MAX.into());
        let mut back = read(&json).unwrap();
        let before = back.components.len();
        assert!(back.add_component(None, 0).is_err());
        assert_eq!(back.components.len(), before);
        let json = edited(&d, |v| v["components"][1]["id"] = u64::MAX.into());
        assert!(read(&json).unwrap_err().to_string().contains("damaged design"));
    }

    /// A sweep saved before its options existed loads as a plain sweep and saves as it was; the
    /// options round-trip.
    #[test]
    fn sweep_options_are_optional_and_round_trip() {
        use crate::{FeatureKind, SweepOrientation};
        let old =
            serde_json::json!({"type": "sweep", "sketch": 1, "profiles": {"type": "all"}, "path_sketch": 2, "path": ["l1"], "operation": "new_body"});
        let k: FeatureKind = serde_json::from_value(old.clone()).unwrap();
        let FeatureKind::Sweep { orientation, twist, scale, .. } = &k else { panic!("{k:?}") };
        assert!(orientation.is_perpendicular() && twist.is_none() && scale.is_none());
        assert_eq!(serde_json::to_value(&k).unwrap(), old);
        let old = serde_json::json!({"type": "surface_sweep", "sketch": 1, "path_sketch": 2, "path": ["l1"]});
        let k: FeatureKind = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(serde_json::to_value(&k).unwrap(), old);
        let new = serde_json::json!({"type": "surface_sweep", "sketch": 1, "path_sketch": 2, "path": ["l1"],
            "orientation": {"direction": [0.0, 1.0, 0.0]}, "twist": "90 deg", "scale": "0.5"});
        let k: FeatureKind = serde_json::from_value(new.clone()).unwrap();
        let FeatureKind::SurfaceSweep { orientation, .. } = &k else { panic!("{k:?}") };
        assert_eq!(*orientation, SweepOrientation::Direction(crate::Dir(cad_values::Vec3::Y)));
        assert_eq!(serde_json::to_value(&k).unwrap(), new);
        let parallel: SweepOrientation = serde_json::from_value(serde_json::json!("parallel")).unwrap();
        assert_eq!(parallel, SweepOrientation::Parallel);
        // Square to faces (#40204), with and without an angle.
        for angle in [Some("30 deg"), None] {
            let mut faces = serde_json::json!({"body": "Drum", "faces": [[10.0, 0.0, 5.0]]});
            if let Some(a) = angle {
                faces["angle"] = a.into();
            }
            for mut v in [
                old.clone(),
                serde_json::json!({"type": "sweep", "sketch": 1, "profiles": {"type": "all"}, "path_sketch": 2, "path": ["l1"], "operation": "new_body"}),
            ] {
                v["orientation"] = serde_json::json!({"faces": faces});
                let k: FeatureKind = serde_json::from_value(v.clone()).unwrap();
                let f = k.sweep_faces().unwrap();
                assert_eq!((f.body.0.as_str(), f.angle.as_ref().map(|a| a.as_str())), ("Drum", angle));
                assert_eq!(serde_json::to_value(&k).unwrap()["orientation"], v["orientation"]);
            }
        }
    }

    /// #37253: the open finds the pieces' names in the saved bodies of a design from before joins
    /// saved them, whichever way it is upgraded, and leaves this build's own designs alone.
    #[test]
    fn a_design_says_whether_its_joins_saved_which_piece_keeps_the_name() {
        let named_before = |tag: &str| {
            let saved = format!(r#"{{"format":"solidcraft/{tag},"name":"A","units":"mm","params":[],"features":[],"next_id":1}}"#);
            read(&saved).unwrap().pieces_named_before
        };
        assert!(named_before("22\""), "a design held whole to be upgraded");
        assert!(named_before("98\""), "0.69.0");
        assert!(named_before("99\""), "0.70.0");
        let first = r#"100","format_pending":["join-largest-piece-keeps-name"]"#;
        assert!(named_before(first), "a build that stored the names but not at every open");
        let never_asked = |tag: &str| {
            let saved = format!(r#"{{"format":"solidcraft/{tag},"name":"A","units":"mm","params":[],"features":[],"next_id":1}}"#);
            read(&saved).unwrap().pieces_never_asked
        };
        assert!(never_asked(first) && never_asked("100\""), "0.71.0 and the builds before it");
        assert!(!never_asked("99\""), "0.70.0 stored none");
        let d = Document::from_json(&Document::default().to_json()).unwrap();
        assert!(!d.pieces_named_before, "saved by this build");
        // Saved by this build while the open was still to settle them.
        let mut d = Document { pieces_named_before: true, ..Document::default() };
        d = Document::from_json(&d.to_json()).unwrap();
        assert!(d.pieces_named_before, "saved unsettled");
        d.pieces_named_before = false;
        assert!(!d.to_json().contains("pieces_named_before"));
    }

    /// A design with welds saved before their beads last changed says once that they were built again:
    /// saved by a release, or by a build without the change. Not one this build saved, and not where no
    /// weld shows a bead: none in the design, a suppressed one, one converted to bodies.
    #[test]
    fn a_design_with_welds_from_before_their_beads_changed_says_they_were_built_again() {
        let weld = |id: u64, suppressed: bool| serde_json::json!({"id": id, "number": id, "settings": crate::weld::WeldSettings::default(), "symbol": null, "suppressed": suppressed});
        let block = |suppressed: bool| {
            let mut d = Document::default();
            let kind =
                serde_json::json!({"type": "box", "corner": ["0", "0", "0"], "length": "1", "width": "1", "height": "1", "operation": "new_body"});
            d.add_feature(serde_json::from_value(kind).unwrap(), None).unwrap();
            let mut v: Value = serde_json::from_str(&d.to_json()).unwrap();
            v["features"][0]["suppressed"] = suppressed.into();
            v
        };
        let told = |welds: Value, converted: Option<bool>, format: Option<(u32, &[&str])>| {
            let mut v = block(converted == Some(false));
            v["welds"] = welds;
            if converted.is_some() {
                v["weld_bodies"] = serde_json::json!([{"weld": 1, "feature": v["features"][0]["id"]}]);
            }
            if let Some((format, pending)) = format {
                v["format"] = format_string(format).into();
                v.as_object_mut().unwrap().remove("format_pending");
                if !pending.is_empty() {
                    v["format_pending"] = pending.into();
                }
            }
            let d = read(&v.to_string()).unwrap();
            let told = |d: &Document| {
                let whole = "Welds were built again in this version and can differ in size, length, number or place. Check them.";
                d.load_warnings.iter().filter(|w| w.as_str() == whole).count()
            };
            assert_eq!(told(&read(&d.to_json()).unwrap()), 0, "saved again");
            told(&d)
        };
        // (0.77.0's format, and the next one before the change was in it)
        let before = || Some((107, &[][..]));
        let shown = || serde_json::json!([weld(1, false)]);
        assert_eq!(told(shown(), None, before()), 1, "saved by the last release");
        assert_eq!(told(shown(), None, Some((108, &[][..]))), 1, "saved by 0.78.0");
        assert_eq!(told(shown(), None, Some((109, &["axis-through-face-middle"][..]))), 1, "saved by a build before the change");
        assert_eq!(told(shown(), None, Some((108, &["closed-corner-picks"][..]))), 1, "saved by a build before the change");
        // (releases that had only the changes before the newest: beads that stop at holes, rows past notches, plugs on tilted floors)
        let earlier = ["weld-beads-stop-at-holes", "weld-rows-run-on-past-notches", "weld-plugs-on-tilted-floors"];
        assert_eq!(told(shown(), None, Some((108, &earlier[..1]))), 1, "saved by the first version");
        assert_eq!(told(shown(), None, Some((108, &earlier[..2]))), 1, "saved by the second version");
        assert_eq!(told(shown(), None, Some((108, &earlier[..]))), 1, "saved by the version before");
        assert_eq!(told(shown(), None, Some((111, &[super::WELD_BEADS_CHANGED][..]))), 0, "saved by this version");
        assert_eq!(told(shown(), None, None), 0, "saved by this build");
        assert_eq!(told(serde_json::json!([]), None, before()), 0, "no weld");
        assert_eq!(told(serde_json::json!([weld(1, true)]), None, before()), 0, "a suppressed weld");
        assert_eq!(told(shown(), Some(true), before()), 0, "a converted weld");
        assert_eq!(told(shown(), Some(false), before()), 1, "a converted weld whose body is suppressed");
        assert_eq!(told(serde_json::json!([weld(1, false), weld(2, false)]), Some(true), before()), 1, "one of two converted");
    }

    /// A spot weld from before the gap under a spot had a limit says so, whatever format before it the design is in, and
    /// still does saved again; no other weld does, nor one saved since.
    #[test]
    fn an_older_spot_weld_keeps_its_spots_across_a_wide_gap() {
        let apart = |weld_type: &str, format: &str| {
            let mut settings = serde_json::to_value(crate::weld::WeldSettings::default()).unwrap();
            assert!(settings.get("spots_apart").is_none(), "none saved");
            settings["weld_type"] = weld_type.into();
            settings["size"] = if weld_type == "spot" { serde_json::json!({"d": 5.0}) } else { serde_json::json!({"a": 3.0}) };
            let welds = serde_json::json!([{"id": 1, "number": 1, "settings": settings, "symbol": null}]);
            let saved = format!(r#"{{"format":"solidcraft/{format},"name":"A","units":"mm","params":[],"features":[],"next_id":2,"welds":{welds}}}"#);
            let d = read(&saved).unwrap();
            let apart = |d: &Document| d.welds[0].settings.spots_apart;
            assert_eq!(apart(&read(&d.to_json()).unwrap()), apart(&d), "saved again");
            apart(&d)
        };
        for before in [r#"107""#, r#"98""#, r#"108","format_pending":["closed-corner-picks"]"#] {
            assert!(apart("spot", before) && !apart("fillet", before), "{before}");
        }
        assert!(!apart("spot", r#"108","format_pending":["weld-spots-apart"]"#), "saved by this version");
    }

    /// A weld from before its own other side had toes of its own keeps the blended toes that side was
    /// built with, the arrow side's, however the design is upgraded; one saved since says it itself.
    #[test]
    fn an_older_weld_keeps_the_blended_toes_of_its_other_side() {
        let blended = |arrow: bool, other: &str, format: &str| {
            let mut settings = serde_json::to_value(crate::weld::WeldSettings::default()).unwrap();
            settings["both_sides"] = true.into();
            settings["blend_toes"] = arrow.into();
            settings["other_side"] = serde_json::to_value(crate::weld::WeldOtherSide::default()).unwrap();
            settings["other_side"]["weld_type"] = other.into();
            if other == "edge" {
                settings["other_side"]["size"] = serde_json::json!({"w": 4.0});
            }
            assert!(settings["other_side"].get("blend_toes").is_none(), "none saved");
            let welds = serde_json::json!([{"id": 1, "number": 1, "settings": settings, "symbol": null}]);
            let saved = format!(r#"{{"format":"solidcraft/{format},"name":"A","units":"mm","params":[],"features":[],"next_id":2,"welds":{welds}}}"#);
            let d = read(&saved).unwrap();
            let toes = |d: &Document| d.welds[0].settings.other_side.as_ref().unwrap().blend_toes;
            assert_eq!(toes(&read(&d.to_json()).unwrap()), toes(&d), "saved again");
            toes(&d)
        };
        // (0.77.0's format, an older one, and the next one before the change was in it)
        for before in [r#"107""#, r#"98""#, r#"108","format_pending":["closed-corner-picks"]"#] {
            assert!(blended(true, "fillet", before) && blended(true, "butt", before), "{before}");
            assert!(!blended(false, "fillet", before), "the arrow side has none: {before}");
            assert!(!blended(true, "edge", before), "no toes to blend: {before}");
        }
        assert!(!blended(true, "fillet", r#"108","format_pending":["weld-other-side-blended-toes"]"#), "saved since");
    }

    /// #36528: the open gives the steps on faces of rounds their names of today in a design from
    /// before that was done, however it is upgraded, and leaves this build's own designs alone.
    #[test]
    fn a_design_says_whether_its_faces_of_rounds_have_the_names_of_today() {
        let named_before = |tag: &str| {
            let saved = format!(r#"{{"format":"solidcraft/{tag},"name":"A","units":"mm","params":[],"features":[],"next_id":1}}"#);
            read(&saved).unwrap().rounds_named_before
        };
        assert!(named_before("22\"") && named_before("98\"") && named_before("99\""), "0.70.0 and older");
        assert!(named_before(r#"100","format_pending":["join-piece-names-settled"]"#), "a build before this change");
        let mut d = Document::from_json(&Document::default().to_json()).unwrap();
        assert!(!d.rounds_named_before, "saved by this build");
        // Saved by this build while the open was still to name them.
        d.rounds_named_before = true;
        d = Document::from_json(&d.to_json()).unwrap();
        assert!(d.rounds_named_before, "saved unsettled");
    }

    /// A design 0.69.0 saved opens however large it is: 18 sketches of 5,000 lines, as that
    /// release writes them, take more memory as a `Value` than an older design may, and 0.69.0
    /// never needed one to read them.
    #[test]
    fn a_large_design_an_older_release_saved_opens() {
        const LINES: usize = 5_000;
        const SKETCHES: usize = 18;
        let mut points = vec![r#"{"id":"origin","pos":[0.0,0.0],"fixed":true}"#.to_string()];
        let mut curves = Vec::new();
        for i in 0..LINES {
            let (x, y) = ((i % 100) as f64 * 2.0, (i / 100) as f64 * 2.0);
            points.push(format!(r#"{{"id":"p{}","pos":[{x:?},{y:?}],"fixed":false}}"#, 2 * i + 1));
            points.push(format!(r#"{{"id":"p{}","pos":[{:?},{:?}],"fixed":false}}"#, 2 * i + 2, x + 1.234567, y + 0.5));
            curves.push(format!(r#"{{"id":"l{}","type":"line","a":{},"b":{},"construction":false}}"#, i + 1, 2 * i + 1, 2 * i + 2));
        }
        let sketch = format!(
            r#"{{"points":[{}],"curves":[{}],"constraints":[],"counters":{{"l":{LINES},"p":{}}}}}"#,
            points.join(","),
            curves.join(","),
            2 * LINES
        );
        let features: Vec<String> = (1..=SKETCHES)
            .map(|id| {
                format!(
                    r#"{{"id":{id},"name":"Sketch{id}","suppressed":false,"type":"sketch","plane":{{"type":"origin","name":"XY"}},"sketch":{sketch}}}"#
                )
            })
            .collect();
        let saved = format!(
            r#"{{"format":"solidcraft/98","name":"Large","units":"mm","params":[],"features":[{}],"next_id":{}}}"#,
            features.join(","),
            SKETCHES + 1
        );
        assert!(DESIGN.needs_upgrade(98, None), "a 0.69.0 design has steps to run");
        let limit = crate::json_budget::MAX_VALUE_MEMORY_BYTES;
        let past = crate::json_budget::from_str_bounded(&saved, limit).unwrap_err();
        assert!(crate::json_budget::is_past_budget(&past), "large enough to need more than {limit} bytes: {past}");

        let opened = read(&saved).unwrap();
        assert_eq!(opened.features.len(), SKETCHES);
        for id in 1..=SKETCHES as u64 {
            let sketch = opened.sketch(id).unwrap();
            assert_eq!((sketch.points.len(), sketch.curves.len()), (2 * LINES + 1, LINES));
        }
        assert_eq!(read(&opened.to_json()).unwrap(), opened);
    }

    /// The features of format 98 the changes since rewrite, among others they leave alone. The
    /// second link's type is spelled with an escape, which means the same.
    fn features_the_last_release_saved() -> String {
        let link = |id: &str, kind: &str| {
            format!(r#"{{"id":"{id}","source":{{"type":"{kind}","sketch":1,"curve":"l1","body":"Body1","at":[1.0,2.0,3.0]}}}}"#)
        };
        format!(
            r#"[{{"id":1,"type":"sketch","sketch":{{"links":[{},{},{}]}}}},
              {{"id":2,"type":"box","length":"1e1","kept":0.1000000000000000055}},
              {{"id":3,"type":"loft","rails":[1,2,3]}},
              {{"id":4,"type":"surface_loft","rails":[1,2]}},
              {{"id":5,"type":"sheet_flange","corners":[{{"covering":1,"covered":2,"kind":"butt"}}, {{"covering":1,"covered":2}}]}},
              {{"id":6,"type":"sheet_corner_join","covering":1,"covered":2,"kind":"butt"}},
              {{"id":7,"type":"offset_face","face_names":["F2:top"]}}, null, 7]"#,
            link("a", "on_surface"),
            link("b", "on\\u005fsurface"),
            link("c", "edge")
        )
    }

    /// Upgrading a design feature by feature gives what upgrading it whole gives, and leaves the
    /// text of every other feature as it was.
    #[test]
    fn upgrading_feature_by_feature_is_upgrading_the_whole_design() {
        let steps = DESIGN.each_feature_steps(98, None).expect("every step since 0.69.0 rewrites features one by one");
        let saved = format!(r#"{{"name":"A","features": {} ,"next_id":7}}"#, features_the_last_release_saved());
        let by_feature = upgrade_features(&saved, &steps, None).unwrap();
        let mut whole: Value = serde_json::from_str(&saved).unwrap();
        DESIGN.upgrade(&mut whole, 98, None).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&by_feature).unwrap(), whole);
        assert_eq!(whole["features"][0]["sketch"]["links"][1]["source"]["whole"], true, "the escaped link too");
        assert_eq!(whole["features"][2]["rails_leaning"], true);
        assert!(by_feature.contains(r#"{"id":2,"type":"box","length":"1e1","kept":0.1000000000000000055}"#), "{by_feature}");

        let untouched = r#"{"features":[{"id":2,"type":"box"}]}"#;
        assert!(matches!(upgrade_features(untouched, &steps, None), Ok(std::borrow::Cow::Borrowed(_))));
        for odd in [r#"{"features":null}"#, r#"{"features":{"rails":1}}"#, "{}"] {
            assert_eq!(upgrade_features(odd, &steps, None).unwrap(), odd);
        }
    }

    /// The words a step's features are found by are in every feature it changes: each step alone,
    /// on a design's features one by one, changes none without them.
    #[test]
    fn a_step_changes_only_features_with_its_words() {
        let features: Vec<Value> = serde_json::from_str(&features_the_last_release_saved()).unwrap();
        for part in FOLDED.iter().flat_map(|(_, parts)| *parts).chain(PENDING) {
            let (Some(step), Some(words)) = (part.step, part.each_feature) else { continue };
            for feature in &features {
                let mut file = serde_json::json!({ "features": [feature] });
                step(&mut file).unwrap();
                let text = feature.to_string();
                assert!(file["features"][0] == *feature || words.iter().any(|w| text.contains(w)), "{}: {text}", part.name);
            }
        }
    }

    /// Releases come before their designs grow: no change waiting for the next one may bring back
    /// the whole design as a `Value` for a design the last release saved, which refuses large ones.
    #[test]
    fn a_design_the_last_release_saved_is_upgraded_feature_by_feature() {
        let last = HAND_WRITTEN + FOLDED.len() as u32;
        let whole: Vec<&str> = PENDING.iter().filter(|p| p.step.is_some() && p.each_feature.is_none()).map(|p| p.name).collect();
        assert!(whole.is_empty(), "give these an EACH_FEATURE (src/format/pending/README.md): {whole:?}");
        assert!(DESIGN.each_feature_steps(last, None).is_some());
        // A step that takes the design's text could build the whole of it unseen: only these do, and each has a test
        // that opens a design too large for that (`a_large_design_with_a_patch_saved_by_0_69_0_opens`,
        // `a_large_design_with_a_patterned_combine_saved_by_0_69_0_opens`).
        let on_text: Vec<&str> =
            FOLDED.iter().flat_map(|(_, parts)| *parts).chain(PENDING).filter(|p| p.text_step.is_some()).map(|p| p.name).collect();
        assert_eq!(
            on_text,
            ["patch-3d-loop-arc-names", "pattern-combine-names"],
            "rewrite features one by one instead, or open a large design in a test and name it here"
        );
    }

    /// A design 0.69.0 saved with a large field this build doesn't know opens without building it;
    /// an older one, which has to be held whole, is refused past its budget, for its size.
    #[test]
    fn a_crafted_older_design_is_not_built_in_memory() {
        let padding = vec![r#"{"":0}"#; 450_000].join(",");
        let crafted = |format: u32| format!(r#"{{"format":"solidcraft/{format}","name":"Crafted","params":[],"features":[],"x":[{padding}]}}"#);
        assert_eq!(read(&crafted(98)).unwrap().name, "Crafted");
        let why = read(&crafted(60)).unwrap_err().to_string();
        assert!(why.starts_with("this design is too large to open here") && why.contains("more than 256 MB of memory"), "{why}");
        // So is a small feature made to blow up that a step has to look at, long before 1 GB.
        let looked_at = format!(r#"{{"format":"solidcraft/98","name":"Crafted","params":[],"features":[{{"rails":[{padding}]}}]}}"#);
        let why = read(&looked_at).unwrap_err().to_string();
        assert!(why.contains(&format!("more than {} MB of memory", (32 * padding.len()) >> 20)), "{why}");
        assert_eq!([feature_budget(0), feature_budget(4 << 20), feature_budget(usize::MAX)], [64 << 20, 128 << 20, 1 << 30]);
        let why = value_to_upgrade(r#"{"rails":[1,2,3]}"#, 64).unwrap_err().to_string();
        assert!(why.starts_with("this design is too large to open here"), "{why}");
    }

    /// Issue #21257: current-version designs skip building a whole-document `serde_json::Value`
    /// DOM, so a large unknown field full of tiny objects (which expands ~83× in `Value`) reads
    /// directly without DOM expansion and preserves all validation and legacy upgrade behavior.
    #[test]
    fn direct_streaming_path_reads_current_version_without_value_dom_and_keeps_validation() {
        // The header the writer gives a current design: `format_pending` only while changes are
        // pending (`to_json`), so right after a release folds them it is absent, not `[]`.
        let pending = pending_names();
        let applied = (!pending.is_empty()).then_some(pending.as_slice());
        let pending_field =
            if pending.is_empty() { String::new() } else { format!(r#","format_pending":{}"#, serde_json::to_string(&pending).unwrap()) };
        assert!(!DESIGN.needs_upgrade(FORMAT, applied));
        assert!(DESIGN.needs_upgrade(1, None));

        let mut d = Document::new("Streaming");
        let mut sk = solidcraft_sketch::Sketch::new();
        sk.add_point(cad_values::Vec2::new(12.5, 3.0), None).unwrap();
        d.add_feature(crate::FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: sk }, Some("Sk")).unwrap();
        let base_json = d.to_json();
        assert_eq!(read(&base_json).unwrap(), d);

        // Inject a large unknown field of 50,000 tiny objects (which expands ~83× in Value).
        let mut payload = String::with_capacity(base_json.len() + 450_000);
        let close = base_json.rfind('}').unwrap();
        payload.push_str(&base_json[..close]);
        payload.push_str(r#","crafted_padding":["#);
        for i in 0..50_000 {
            if i > 0 {
                payload.push(',');
            }
            payload.push_str(r#"{"a":0}"#);
        }
        payload.push_str("]}");
        let reopened = read(&payload).unwrap();
        assert_eq!(reopened, d);

        // Streaming depth & float range checks preserve exact error contracts.
        let deep = format!(
            r#"{{"format":"{}"{},"name":"Deep","params":[],"features":[],"x":{}1{}}}"#,
            format_string(FORMAT),
            pending_field,
            "[".repeat(70),
            "]".repeat(70)
        );
        assert_eq!(read(&deep).unwrap_err().to_string(), "damaged design: nested too deeply");

        let huge_float = format!(r#"{{"format":"{}"{},"name":"Huge","params":[],"features":[],"x":1e10}}"#, format_string(FORMAT), pending_field);
        let why = read(&huge_float).unwrap_err().to_string();
        assert!(why.starts_with("damaged design: the number ") && why.ends_with(" is out of range"), "{why}");

        // Header errors match Family::take_version exactly.
        assert_eq!(read("[]").unwrap_err().to_string(), "not a SolidCraft design (expected a JSON object)");
        for other in ["{}", r#"{"hello":1}"#, r#"{"mcpServers":{"demo":{"command":"x"}}}"#] {
            assert_eq!(read(other).unwrap_err().to_string(), "not a SolidCraft design", "{other}");
        }
        assert_eq!(read(r#"{"format":123}"#).unwrap_err().to_string(), "not a SolidCraft design (format is not a string)");
        assert_eq!(read(r#"{"format":"solidcraft/0"}"#).unwrap_err().to_string(), "not a SolidCraft design (format 0)");
        assert_eq!(
            read(&format!(r#"{{"format":"{}","format_pending":42}}"#, format_string(FORMAT))).unwrap_err().to_string(),
            "damaged design: `format_pending` is not a short list of names"
        );
        assert!(read("{bad json").unwrap_err().to_string().starts_with("not a SolidCraft design: "));

        // Legacy format 1 still upgrades through Value-level migrations identically.
        let legacy = r#"{"format":"solidcraft/1","name":"Old","params":[],"features":[],"appearances":{"Body1":[51,102,153]}}"#;
        let upgraded = read(legacy).unwrap();
        assert_eq!(upgraded.format, format_string(FORMAT));
        assert_eq!(upgraded.appearances.bodies.get("Body1").map(|l| l.color), Some([51, 102, 153]));

        // Over-cap inline `drawings` arrays are rejected while streaming without collecting all items.
        let mut too_many =
            format!(r#"{{"format":"{}"{},"name":"TooManyDrawings","params":[],"features":[],"drawings":["#, format_string(FORMAT), pending_field);
        for i in 0..=crate::drawing::MAX_DRAWINGS {
            if i > 0 {
                too_many.push(',');
            }
            too_many.push_str("{}");
        }
        too_many.push_str("]}");
        let err = read(&too_many).unwrap_err().to_string();
        assert!(err.contains("at most") && err.contains("drawings"), "{err}");
    }

    /// The ceilings on the top-level record lists are checked on the raw text, before anything is
    /// built or upgraded: an older or current file is refused as too large, a newer one with the
    /// update hint.
    #[test]
    fn oversized_record_lists_are_refused_before_any_upgrade() {
        let ceilings: [(&str, usize, fn(usize) -> Value); 5] = [
            ("components", crate::document::MAX_FEATURES, |i| serde_json::json!({"id": i, "name": "C"})),
            ("features", crate::document::MAX_FEATURES, |i| serde_json::json!({"id": i, "name": "F", "type": "box"})),
            ("params", crate::document::MAX_PARAMS, |i| serde_json::json!({"name": format!("p{i}"), "expr": "1"})),
            ("timeline_groups", crate::document::MAX_FEATURES, |i| serde_json::json!({"id": i, "name": "G", "features": []})),
            ("occurrences", crate::assembly::MAX_OCCURRENCES, |i| serde_json::json!({"id": i, "component": 1, "parent": 0, "name": "A:1"})),
        ];
        for (key, max, record) in ceilings {
            for format in [None, Some(56), Some(70)] {
                let mut design: Value = serde_json::from_str(&Document::new("oversized").to_json()).unwrap();
                if let Some(format) = format {
                    design["format"] = Value::from(format_string(format));
                    design.as_object_mut().unwrap().remove("format_pending");
                }
                design[key] = Value::Array((1..=max + 1).map(record).collect());
                let why = read(&design.to_string()).unwrap_err().to_string();
                assert_eq!(why, "document too large", "{key} in format {format:?}");
            }
            let mut newer: Value = serde_json::from_str(&Document::new("oversized").to_json()).unwrap();
            newer["format"] = Value::from(format_string(FORMAT + 1));
            newer[key] = Value::Array((1..=max + 1).map(record).collect());
            let why = read(&newer.to_string()).unwrap_err().to_string();
            assert!(
                why.contains("saved by a newer SolidCraft") && why.contains("document too large") && why.ends_with("Update SolidCraft to open it"),
                "{key}: {why}"
            );
        }

        let u64_max_legacy = serde_json::json!({
            "format": "solidcraft/56",
            "name": "exhausted",
            "params": [],
            "components": [{"id": 1, "name": "A", "parent": 0}, {"id": 2, "name": "B", "parent": 0}],
            "occurrences": [{"id": u64::MAX, "component": 1, "parent": 0, "name": "A:1"}],
            "features": [],
        });
        assert!(read(&u64_max_legacy.to_string()).is_err());
    }

    #[test]
    fn out_of_order_motion_study_configs_and_params_are_refused() {
        let mut bad_cfg: Value = serde_json::from_str(&Document::new("bad-study-cfg").to_json()).unwrap();
        bad_cfg["assembly"]["studies"] = serde_json::json!([{
            "id": 1,
            "name": "S",
            "steps": 20,
            "keys": [],
            "configs": [{"step": 10, "config": "Open"}, {"step": 0, "config": "Closed"}],
        }]);
        let err_cfg = read(&bad_cfg.to_string()).unwrap_err().to_string();
        assert!(err_cfg.contains("out-of-order configuration keys"), "{err_cfg}");

        let mut bad_param: Value = serde_json::from_str(&Document::new("bad-study-param").to_json()).unwrap();
        bad_param["assembly"]["studies"] = serde_json::json!([{
            "id": 1,
            "name": "S",
            "steps": 20,
            "keys": [],
            "params": [{"step": 10, "name": "w", "value": "20 mm"}, {"step": 0, "name": "w", "value": "10 mm"}],
        }]);
        let err_param = read(&bad_param.to_string()).unwrap_err().to_string();
        assert!(err_param.contains("out-of-order parameter keys"), "{err_param}");
    }

    /// A design file whose components each keep less than one `metadata` may take is refused when
    /// together they take more than a design may (#43879).
    #[test]
    fn metadata_of_many_components_is_refused_past_one_budget() {
        let metadata = format!(r#"{{"a.b":[{}]}}"#, vec![r#"{"a":1}"#; 100].join(","));
        let design = |count: usize| {
            let components: Vec<String> = (1..=count).map(|id| format!(r#"{{"id":{id},"name":"c{id}","metadata":{metadata}}}"#)).collect();
            format!(r#"{{"format":"solidcraft/100","params":[],"features":[],"name":"m","components":[{}]}}"#, components.join(","))
        };
        assert_eq!(read_within(&design(10), 1 << 20).unwrap().components.len(), 10);
        assert_eq!(read(&design(50)).unwrap().components.len(), 50);
        let refused = read_within(&design(50), 1 << 20).unwrap_err().to_string();
        assert!(refused.contains("memory budget"), "{refused}");
    }

    /// Component `metadata` and `links.<id>.inherited_metadata` follow the same rules as top-level
    /// design `metadata`: arbitrary other-tool numbers (including floats beyond `±MAX_REAL`) round-trip
    /// through both current streaming reads and legacy upgrades, while every other field of a
    /// component or link still rejects out-of-range floats and excessive nesting (#25543).
    #[test]
    fn component_and_link_metadata_keep_large_floats_while_other_fields_stay_bounded() {
        let mut d = Document::new("large-meta");
        let comp = d.add_component(Some("Linked"), 0).unwrap();
        let meta = serde_json::json!({
            "com.example.test": {
                "figure": 3.1e11,
                "negative": -2_147_483_647.0,
                "huge": 1.0e22,
            }
        });
        let parsed: crate::Metadata = serde_json::from_value(meta.clone()).unwrap();
        d.components.iter_mut().find(|c| c.id == comp).unwrap().metadata = parsed.clone();
        d.links.insert(comp, crate::DesignLink { path: "part.sc".into(), feature: 0, inherited_metadata: parsed.clone(), ..Default::default() });

        // Current-format streaming path + check_typed_numbers.
        let json = d.to_json();
        let reopened = read(&json).expect("current format round-trip");
        assert_eq!(reopened.components.iter().find(|c| c.id == comp).unwrap().metadata, parsed);
        assert_eq!(reopened.links[&comp].inherited_metadata, parsed);

        // Legacy-format upgrade path (decode -> validate_design_value -> check_typed_numbers).
        let mut legacy: Value = serde_json::from_str(&json).unwrap();
        legacy["format"] = Value::from(format_string(56));
        legacy.as_object_mut().unwrap().remove("format_pending");
        let upgraded = read(&legacy.to_string()).expect("legacy format round-trip");
        assert_eq!(upgraded.components.iter().find(|c| c.id == comp).unwrap().metadata, parsed);
        assert_eq!(upgraded.links[&comp].inherited_metadata, parsed);

        // Non-metadata fields on components and links still reject out-of-range floats.
        let mut bad_comp: Value = serde_json::from_str(&json).unwrap();
        bad_comp["components"][0]["bad_extra"] = Value::from(1e10);
        let err = read(&bad_comp.to_string()).unwrap_err().to_string();
        assert!(err.contains("out of range"), "{err}");

        let mut bad_link: Value = serde_json::from_str(&json).unwrap();
        bad_link["links"][comp.to_string()]["bad_extra"] = Value::from(-2e9);
        let err = read(&bad_link.to_string()).unwrap_err().to_string();
        assert!(err.contains("out of range"), "{err}");

        // Non-metadata fields on components and links still enforce depth limits.
        let deep: Value = serde_json::from_str(&format!("{}1{}", "[".repeat(65), "]".repeat(65))).unwrap();
        let mut deep_comp: Value = serde_json::from_str(&json).unwrap();
        deep_comp["components"][0]["bad_nested"] = deep.clone();
        assert_eq!(read(&deep_comp.to_string()).unwrap_err().to_string(), "damaged design: nested too deeply");

        let mut deep_link: Value = serde_json::from_str(&json).unwrap();
        deep_link["links"][comp.to_string()]["bad_nested"] = deep;
        assert_eq!(read(&deep_link.to_string()).unwrap_err().to_string(), "damaged design: nested too deeply");
    }
}
