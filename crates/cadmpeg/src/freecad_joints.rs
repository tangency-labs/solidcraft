//! A FreeCAD assembly's joints, as [`crate::AssemblyJoints`]: each joint between two parts of the
//! assembly with the frame it has on each, where the file places them, and the parts the file
//! fixes in place.
//!
//! cadmpeg reads each joint as a design feature whose two connectors are frames on a part the
//! assembly places (an occurrence path from the assembly's definition) and each grounded part as
//! state of its occurrence. A connector's frame is in its part's coordinates; here it is in the
//! file's, through the placements above the part, so a caller needs only where its own copy of
//! the part is. The limits of a joint are in the coordinate of the second frame in the first's:
//! the turn about the first frame's z, and the distance along it.
//!
//! Revolute, slider and cylindrical joints between two parts the assembly places itself are
//! read. Each other joint is left out and named in a warning, as is a joint whose parts the file
//! does not place once. A joint left out still ties its parts in the file, so those parts are
//! given as held.

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::design::construction::{Construction, FrameAxis, InputReference, kinds};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ops::shared::{AxisLimits, Bounds, Joint, JointConnector, JointKind, JointMotion};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{PickContext, Picks, StepRef};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::Occurrence;

use crate::{AssemblyJoints, FileJoint, FileJointKind, JointPart, JointSide};

type M4 = [[f64; 4]; 4];

const IDENTITY: M4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// The most joints read from one file.
const MAX_JOINTS: usize = 10_000;

/// cadmpeg's loss code for a joint that names no object for a side, or no type.
const UNRESOLVED: &str = "feature.joint-unresolved";

/// The joints of the FreeCAD file `name`, a file of at most `max_bytes`.
pub(crate) fn read(name: &str, bytes: &[u8], max_bytes: u64) -> Result<AssemblyJoints, String> {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let (format, decoded) =
        crate::decode::decode_with_fcstd_depth(name, &ext, bytes, &["fcstd"], max_bytes, DecodeDepth::Design).map_err(|e| e.to_string())?;
    if format != "fcstd" {
        return Err(format!("{format} files carry no joints to import"));
    }
    let (ir, report, _) = decoded.into_parts();
    let mut out = joints_of(&ir);
    // A joint cadmpeg could not resolve is not among the design's features: its parts are not
    // told here.
    if let Some(unread) = report.losses.iter().find(|l| l.code.to_string() == UNRESOLVED) {
        out.held_unknown = true;
        out.warnings.push(format!("a joint of the file was not read: {}", unread.message));
    }
    Ok(out)
}

/// The joints and grounded parts of `ir`.
pub(crate) fn joints_of(ir: &CadIr) -> AssemblyJoints {
    let tree = Tree::of(ir);
    let mut out = AssemblyJoints::default();
    let mut left_out: Vec<(String, String)> = Vec::new();
    for feature in &ir.design.features {
        let FeatureOperation::Joint(joint) = &feature.definition.operation else { continue };
        let name = feature.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or(feature.id.as_str()).to_string();
        if out.joints.len() >= MAX_JOINTS {
            out.warnings.push(format!("more than {MAX_JOINTS} joints: the rest are left out"));
            out.held_unknown = true;
            break;
        }
        let suppressed = matches!(feature.suppressed, Some(Dimension::Literal(true)));
        match file_joint(ir, &tree, feature, joint, &name, suppressed) {
            Ok((joint, warnings)) => {
                out.warnings.extend(warnings);
                out.joints.push(joint);
            }
            Err(left) => {
                // A joint the file has switched off ties nothing.
                if !suppressed {
                    match left.parts {
                        Some(parts) => out.held.extend(parts),
                        None => out.held_unknown = true,
                    }
                }
                left_out.push((name, left.why));
            }
        }
    }
    for (name, why) in left_out {
        out.warnings.push(format!("joint {name} was not imported: {why}"));
    }
    for scope in &ir.design.scopes {
        for (occurrence, state) in &scope.occurrences {
            if state.grounded != Some(true) {
                continue;
            }
            match tree.placed(occurrence.as_str()) {
                Some(part) => out.grounded.push(part),
                None => out.warnings.push(format!("the grounded part {occurrence} was not found in the assembly: it is not held in place")),
            }
        }
    }
    out
}

/// A joint that is left out: why, and the parts it ties when the file tells both sides.
struct LeftOut {
    why: String,
    parts: Option<Vec<JointPart>>,
}

/// Joint `joint` (feature `feature`, called `name`) with its sides where the file places them,
/// and what it says that did not come in. The error says why the joint is left out.
fn file_joint(
    ir: &CadIr,
    tree: &Tree<'_>,
    feature: &Feature,
    joint: &Joint,
    name: &str,
    suppressed: bool,
) -> Result<(FileJoint, Vec<String>), LeftOut> {
    let untold = |why: &str| LeftOut { why: why.to_string(), parts: None };
    let root = match &feature.component {
        Some(definition) => definition.clone(),
        None => tree.document.clone().ok_or_else(|| untold("the file does not say which assembly it is in"))?,
    };
    let above = tree.placed_once(&root).ok_or_else(|| untold("the file places its assembly more than once"))?;
    let [first, second] = &joint.connectors;
    let (first, second) = (side(tree, &above, first).map_err(|why| untold(&why))?, side(tree, &above, second).map_err(|why| untold(&why))?);
    let tied = |why: String| LeftOut { why, parts: Some([&first, &second].into_iter().flat_map(Side::parts).collect()) };
    let JointKind::Motion { motion, axes, limits, .. } = &joint.kind else {
        return Err(tied(format!("{} joints are not imported yet", kind_name(&joint.kind))));
    };
    let kind = match motion {
        JointMotion::Revolute { axis: FrameAxis::Z } => FileJointKind::Revolute,
        JointMotion::Slider { axis: FrameAxis::Z } => FileJointKind::Slider,
        JointMotion::Cylindrical { axis: FrameAxis::Z } => FileJointKind::Cylindrical,
        other => return Err(tied(format!("{} joints are not imported yet", motion_name(other)))),
    };
    if axes.is_some() {
        return Err(tied("it moves about an axis that is not its frame's z".into()));
    }
    if !(first.direct && second.direct) {
        return Err(tied("one of its sides is on a part inside another part of the assembly; such a joint is not imported yet".into()));
    }
    let sides = [first.side, second.side];
    let mut warnings = Vec::new();
    let (mut turn, mut slide) = (None, None);
    for entry in limits {
        match entry {
            AxisLimits::Rotation { axis: FrameAxis::Z, limits: Some(bounds), .. } if kind != FileJointKind::Slider => {
                turn = both_ends(ir, bounds, |a| a.get(), name, "turn", &mut warnings);
            }
            AxisLimits::Translation { axis: FrameAxis::Z, limits: Some(bounds), .. } if kind != FileJointKind::Revolute => {
                slide = both_ends(ir, bounds, |l| l.get(), name, "distance", &mut warnings);
            }
            _ => {}
        }
    }
    Ok((FileJoint { name: name.to_string(), kind, sides, turn, slide, suppressed }, warnings))
}

/// Both ends of `bounds`, with `value` reading a literal: a limit with one end alone is left out
/// with a warning, since a joint's limit here has both.
fn both_ends<Q: Copy>(
    ir: &CadIr,
    bounds: &Bounds<Q>,
    value: impl Fn(Q) -> f64,
    name: &str,
    what: &str,
    warnings: &mut Vec<String>,
) -> Option<(f64, f64)> {
    let end = |d: &Dimension<Q>| match d {
        Dimension::Literal(q) => Some(value(*q)),
        Dimension::Parameter(id) => parameter(ir, id.as_str()),
        Dimension::Negated(id) => parameter(ir, id.as_str()).map(|v| -v),
    };
    match (bounds.min.as_ref().map(end), bounds.max.as_ref().map(end)) {
        (Some(Some(lo)), Some(Some(hi))) if lo <= hi => Some((lo, hi)),
        (Some(Some(_)), Some(Some(_))) => {
            warnings.push(format!("joint {name}: the {what} limit's minimum is above its maximum in the file, so the limit was left out"));
            None
        }
        (Some(_), None) | (None, Some(_)) => {
            let given = if bounds.min.is_some() { "minimum" } else { "maximum" };
            warnings.push(format!("joint {name}: the file limits only the {given} of its {what}; a limit needs both ends here, so it was left out"));
            None
        }
        (None, None) => None,
        _ => {
            warnings.push(format!("joint {name}: the {what} limit follows a value the file does not store, so the limit was left out"));
            None
        }
    }
}

/// The stored value of parameter `id`, in its canonical unit.
fn parameter(ir: &CadIr, id: &str) -> Option<f64> {
    match ir.design.parameters.iter().find(|p| p.id.as_str() == id)?.value.as_ref()? {
        ParameterValue::Number(v) => Some(v.get()),
        _ => None,
    }
}

/// One side of a joint as the file has it.
struct Side {
    /// The part the assembly itself places that the connector is on or in, and the connector's
    /// frame.
    side: JointSide,
    /// Whether the connector is on that part, not on a part inside it.
    direct: bool,
    /// The parts inside that part down to the one the connector is on, when it is not direct.
    inside: Vec<JointPart>,
}

impl Side {
    /// Every part the side ties: the part the assembly places, and those inside it down to the
    /// connector's.
    fn parts(&self) -> impl Iterator<Item = JointPart> {
        std::iter::once(&self.side.part).chain(&self.inside).cloned()
    }
}

/// One side of a joint: the part connector `connector` is on and its frame, both in the file's
/// coordinates, under an assembly placed by `above`.
fn side(tree: &Tree<'_>, above: &M4, connector: &JointConnector) -> Result<Side, String> {
    let JointConnector::Frame(frame) = connector else {
        return Err("one of its sides is not a frame on a part".into());
    };
    let path = occurrence_path(frame).ok_or("one of its sides is not on a part the assembly places")?;
    let local = frame.resolved.as_ref().ok_or("the file stores no frame for one of its sides")?;
    let x: cadmpeg_ir::math::Vector3 = local.x_axis.into();
    let y: cadmpeg_ir::math::Vector3 = local.y_axis.into();
    let z: cadmpeg_ir::math::Vector3 = local.z_axis.into();
    let o = local.origin.get();
    let local = [[x.x, x.y, x.z, 0.0], [y.x, y.y, y.z, 0.0], [z.x, z.y, z.z, 0.0], [o.x, o.y, o.z, 1.0]];
    let not_placed = "one of its parts is not placed in the assembly";
    let mut down = (1..=path.len()).map(|steps| tree.part(above, &path[..steps])).collect::<Option<Vec<JointPart>>>().ok_or(not_placed)?;
    let frame = solidcraft_doc::mat_mul(&down.last().ok_or(not_placed)?.placement, &local);
    let inside = down.split_off(1);
    let part = down.pop().ok_or(not_placed)?;
    Ok(Side { side: JointSide { part, frame }, direct: inside.is_empty(), inside })
}

/// The occurrences from the joint's assembly down to the part `frame` is on: those its picks
/// name, which all name one part.
fn occurrence_path(frame: &Construction<kinds::Frame>) -> Option<Vec<&str>> {
    let mut found: Option<Vec<&str>> = None;
    for input in &frame.inputs {
        let Some(InputReference::Picks(selection)) = &input.reference else { continue };
        let Picks::Named(members) = &selection.picks else { return None };
        for pick in members.as_slice() {
            let Some(PickContext::Occurrence(path)) = &pick.context else { return None };
            let steps: Option<Vec<&str>> = path
                .0
                .iter()
                .map(|step| match &step.occurrence {
                    StepRef::Occurrence(id) => Some(id.as_str()),
                    StepRef::Native(_) => None,
                })
                .collect();
            let steps = steps.filter(|s| !s.is_empty())?;
            match &found {
                Some(known) if *known != steps => return None,
                Some(_) => {}
                None => found = Some(steps),
            }
        }
    }
    found
}

/// The file's product structure, for where it places a part.
struct Tree<'a> {
    occurrences: HashMap<&'a str, &'a Occurrence>,
    /// The definition that places each occurrence.
    owner: HashMap<&'a str, &'a ProductDefinitionId>,
    /// The occurrences of each definition.
    placements: HashMap<&'a str, Vec<&'a Occurrence>>,
    names: HashMap<&'a str, String>,
    /// The document: the one definition no occurrence places.
    document: Option<ProductDefinitionId>,
}

impl<'a> Tree<'a> {
    fn of(ir: &'a CadIr) -> Self {
        let occurrences: HashMap<&str, &Occurrence> = ir.model.occurrences.iter().map(|o| (o.id.as_str(), o)).collect();
        let mut owner = HashMap::new();
        let mut placements: HashMap<&str, Vec<&Occurrence>> = HashMap::new();
        let mut names = HashMap::new();
        for d in &ir.model.product_definitions {
            names.insert(d.id.as_str(), crate::assembly::product_name(d));
            for id in &d.occurrences {
                if let Some(o) = occurrences.get(id.as_str()).copied() {
                    owner.entry(o.id.as_str()).or_insert(&d.id);
                    placements.entry(o.prototype.as_str()).or_default().push(o);
                }
            }
        }
        let mut roots = ir.model.product_definitions.iter().filter(|d| !placements.contains_key(d.id.as_str()));
        let document = match (roots.next(), roots.next()) {
            (Some(d), None) => Some(d.id.clone()),
            _ => None,
        };
        Tree { occurrences, owner, placements, names, document }
    }

    /// Where the file places `definition`, when it places it once (the document itself is where
    /// it is): through each definition above it, each placed once too.
    fn placed_once(&self, definition: &ProductDefinitionId) -> Option<M4> {
        let mut steps: Vec<&Occurrence> = Vec::new();
        let mut at = definition;
        // No deeper than there are occurrences: a file whose definitions place each other ends.
        for _ in 0..=self.occurrences.len() {
            let o = match self.placements.get(at.as_str()).map(Vec::as_slice) {
                None | Some([]) => {
                    steps.reverse();
                    return steps.into_iter().try_fold(IDENTITY, |world, o| Some(solidcraft_doc::mat_mul(&world, &local(o)?)));
                }
                Some([o]) => *o,
                Some(_) => return None,
            };
            steps.push(o);
            at = self.owner.get(o.id.as_str()).copied()?;
        }
        None
    }

    /// The part the occurrences `path` reach from an assembly placed by `above`: its name and
    /// where the file places it.
    fn part(&self, above: &M4, path: &[&str]) -> Option<JointPart> {
        let mut world = *above;
        let mut last = None;
        for id in path {
            let o = self.occurrences.get(id).copied()?;
            world = solidcraft_doc::mat_mul(&world, &local(o)?);
            last = Some(o);
        }
        Some(self.named(last?, world))
    }

    /// The part occurrence `id` places, when the file places the assembly it is in once.
    fn placed(&self, id: &str) -> Option<JointPart> {
        let o = self.occurrences.get(id).copied()?;
        let above = self.placed_once(self.owner.get(id).copied()?)?;
        Some(self.named(o, solidcraft_doc::mat_mul(&above, &local(o)?)))
    }

    /// Occurrence `o` as a part placed at `placement`: named as its product is, else as it is.
    fn named(&self, o: &Occurrence, placement: M4) -> JointPart {
        let name = self.names.get(o.prototype.as_str()).filter(|n| !n.is_empty()).cloned();
        let instance = o.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
        JointPart { name: name.or_else(|| instance.clone()).unwrap_or_default(), instance, placement }
    }
}

/// Occurrence `o`'s placement in its parent (none stated is none), when it neither mirrors nor
/// scales.
fn local(o: &Occurrence) -> Option<M4> {
    let t = o.transform.unwrap_or_else(cadmpeg_ir::transform::Transform::identity);
    t.is_proper_rigid().then(|| crate::assembly::column_major(&t))
}

/// What a joint that is not a motion joint is called in a warning.
fn kind_name(kind: &JointKind) -> String {
    let debug = format!("{kind:?}");
    let name = debug.split(|c: char| !c.is_alphanumeric()).next().unwrap_or_default();
    spaced(name)
}

/// What a motion that is not read is called in a warning.
fn motion_name(motion: &JointMotion) -> String {
    match motion {
        JointMotion::Rigid => "fixed".into(),
        JointMotion::Native(name) => name.to_string(),
        other => {
            let debug = format!("{other:?}");
            spaced(debug.split(|c: char| !c.is_alphanumeric()).next().unwrap_or_default())
        }
    }
}

/// `PinSlot` as `pin slot`.
fn spaced(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_uppercase() && !out.is_empty() {
            out.push(' ');
        }
        out.extend(c.to_lowercase());
    }
    out
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;

    use super::*;
    use crate::{Format, ImportOptions, import};

    /// Four boxes and a linked cylinder, made by `make_jointed_fcstd.py` beside it: the base is
    /// grounded, the arm turns on it (-30°, limits -45° to 60°), the carriage slides before it
    /// (-25 mm, limits -40 to -10 mm), the pin turns and slides in it (-160°, 12 mm, a maximum
    /// alone) and the knob is fixed to it.
    const JOINTED_FCSTD: &[u8] = include_bytes!("../../io/src/native_cad/fixtures/jointed.FCStd");
    const TIED_FCSTD: &[u8] = include_bytes!("../../io/src/native_cad/fixtures/tied.FCStd");
    const NESTED_FCSTD: &[u8] = include_bytes!("../../io/src/native_cad/fixtures/nested.FCStd");
    const BLOCK_FCSTD: &[u8] = include_bytes!("fixtures/block.FCStd");

    fn joints(bytes: &[u8], name: &str) -> AssemblyJoints {
        let options = ImportOptions { bodies: false, joints: true, ..ImportOptions::new(name) };
        import(bytes, Format::FreeCad, &options).unwrap().joints.unwrap().unwrap()
    }

    /// The joint's second frame in its first: its turn about z in degrees, and its origin.
    fn link(j: &FileJoint) -> (f64, [f64; 3]) {
        let [a, b] = &j.sides;
        let t = solidcraft_doc::mat_mul(&solidcraft_doc::mat_inverse(&a.frame).unwrap(), &b.frame);
        assert!((t[2][2] - 1.0).abs() < 1e-9, "{}: the two z axes run one way", j.name);
        (t[0][1].det_atan2(t[0][0]).to_degrees(), [t[3][0], t[3][1], t[3][2]])
    }

    fn near(got: (f64, [f64; 3]), turn: f64, origin: [f64; 3]) -> bool {
        (got.0 - turn).abs() < 1e-9 && got.1.iter().zip(origin).all(|(a, b)| (a - b).abs() < 1e-9)
    }

    #[test]
    fn a_freecad_assembly_gives_its_joints_where_it_places_their_parts() {
        let read = joints(JOINTED_FCSTD, "jointed.FCStd");
        let by_name = |name: &str| read.joints.iter().find(|j| j.name == name).unwrap_or_else(|| panic!("no joint {name}: {read:?}"));
        assert_eq!(read.joints.len(), 3, "{read:?}");

        let hinge = by_name("Hinge");
        assert_eq!(hinge.kind, FileJointKind::Revolute);
        assert_eq!([hinge.sides[0].part.name.as_str(), hinge.sides[1].part.name.as_str()], ["Arm", "Base"]);
        assert!(near(link(hinge), -30.0, [0.0; 3]), "{:?}", link(hinge));
        let (lo, hi) = hinge.turn.unwrap();
        assert!((lo.to_degrees() + 45.0).abs() < 1e-9 && (hi.to_degrees() - 60.0).abs() < 1e-9, "{lo} {hi}");
        assert_eq!(hinge.slide, None);
        // The arm where the file has it: the centre (40, 10) of its bottom face on (50, 30, 10),
        // turned 30°.
        let at = hinge.sides[0].part.placement[3];
        let (sin, cos) = (0.5, 3f64.sqrt() / 2.0);
        let want = [50.0 - (40.0 * cos - 10.0 * sin), 30.0 - (40.0 * sin + 10.0 * cos), 10.0];
        assert!(at.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-9), "{at:?}");

        let rail = by_name("Rail");
        assert_eq!(rail.kind, FileJointKind::Slider);
        assert_eq!([rail.sides[0].part.name.as_str(), rail.sides[1].part.name.as_str()], ["Base", "Carriage"]);
        assert!(near(link(rail), 0.0, [0.0, 0.0, -25.0]), "{:?}", link(rail));
        assert_eq!((rail.turn, rail.slide), (None, Some((-40.0, -10.0))));

        // The pin is a link: its part is the cylinder it places, where the link places it.
        let sleeve = by_name("Sleeve");
        assert_eq!(sleeve.kind, FileJointKind::Cylindrical);
        assert_eq!([sleeve.sides[0].part.name.as_str(), sleeve.sides[1].part.name.as_str()], ["Base", "PinShape"]);
        assert!(near(link(sleeve), -160.0, [0.0, 0.0, 12.0]), "{:?}", link(sleeve));
        let at = sleeve.sides[1].part.placement[3];
        assert!(at.iter().zip([112.0, 30.0, 5.0, 1.0]).all(|(a, b)| (a - b).abs() < 1e-9), "{at:?}");
        assert_eq!((sleeve.turn, sleeve.slide), (None, None));
        assert!(read.joints.iter().all(|j| !j.suppressed));

        assert_eq!(read.grounded.len(), 1, "{:?}", read.grounded);
        assert_eq!(read.grounded[0].name, "Base");
        assert_eq!(read.grounded[0].placement, IDENTITY);

        // The fixed joint is left out, and the two parts it ties are given as held.
        let mut held: Vec<&str> = read.held.iter().map(|p| p.name.as_str()).collect();
        held.sort_unstable();
        assert_eq!(held, ["Base", "Knob"]);
        assert!(!read.held_unknown);

        assert_eq!(
            read.warnings,
            [
                "joint Sleeve: the file limits only the maximum of its distance; a limit needs both ends here, so it was left out",
                "joint Weld was not imported: fixed joints are not imported yet",
            ]
        );
    }

    /// `make_tied_fcstd.py`'s file: a bracket fixed to the base, an arm hinged on the bracket, a
    /// carriage 25 mm before the base with limits of -20 to -10 mm, a part 25 mm and 15 mm off
    /// its hinge's axis, and a hinge that is switched off.
    #[test]
    fn a_joint_left_out_gives_the_parts_it_ties() {
        let read = joints(TIED_FCSTD, "tied.FCStd");
        let by_name = |name: &str| read.joints.iter().find(|j| j.name == name).unwrap_or_else(|| panic!("no joint {name}: {read:?}"));
        let mut names: Vec<&str> = read.joints.iter().map(|j| j.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["Hinge", "Loose", "Off", "Rail"], "{read:?}");
        assert_eq!(read.warnings, ["joint Weld was not imported: fixed joints are not imported yet"]);

        let mut held: Vec<&str> = read.held.iter().map(|p| p.name.as_str()).collect();
        held.sort_unstable();
        assert_eq!(held, ["Base", "Bracket"]);
        assert!(!read.held_unknown);

        // As the file has them, in force or not, inside their limits or not, on one axis or not.
        assert!(by_name("Off").suppressed && read.joints.iter().filter(|j| j.suppressed).count() == 1);
        let rail = by_name("Rail");
        assert!(near(link(rail), 0.0, [0.0, 0.0, -25.0]), "{:?}", link(rail));
        assert_eq!(rail.slide, Some((-20.0, -10.0)));
        let mut off_axis = link(by_name("Loose")).1.map(f64::abs);
        off_axis.sort_by(f64::total_cmp);
        assert!(off_axis.iter().zip([0.0, 15.0, 25.0]).all(|(a, b)| (a - b).abs() < 1e-9), "{off_axis:?}");
    }

    /// `make_nested_fcstd.py`'s file: the assembly "Sub" inside the top assembly has a hinge
    /// between its flag and its post, and the top assembly fixes its base to that post.
    #[test]
    fn a_joint_left_out_on_a_part_inside_another_holds_every_part_down_to_it() {
        let read = joints(NESTED_FCSTD, "nested.FCStd");
        let [hinge] = read.joints.as_slice() else { panic!("one joint: {read:?}") };
        assert_eq!(hinge.name, "Hinge");
        assert_eq!([hinge.sides[0].part.name.as_str(), hinge.sides[1].part.name.as_str()], ["Flag", "Post"]);
        assert_eq!(read.warnings, ["joint Weld was not imported: fixed joints are not imported yet"]);

        // The fixed joint ties the base, the assembly the post is in, and the post itself.
        let mut held: Vec<&str> = read.held.iter().map(|p| p.name.as_str()).collect();
        held.sort_unstable();
        assert_eq!(held, ["Base", "Post", "Sub"]);
        assert!(!read.held_unknown);
        let post = read.held.iter().find(|p| p.name == "Post").unwrap();
        assert!(post.placement[3].iter().zip([40.0, 20.0, 10.0, 1.0]).all(|(a, b)| (a - b).abs() < 1e-9), "{:?}", post.placement);
    }

    #[test]
    fn a_file_with_no_assembly_has_no_joints() {
        assert_eq!(joints(BLOCK_FCSTD, "block.FCStd"), AssemblyJoints::default());
        // Not asked for: not read.
        let plain = import(BLOCK_FCSTD, Format::FreeCad, &ImportOptions::new("block.FCStd")).unwrap();
        assert!(plain.joints.is_none());
    }

    #[test]
    fn a_joint_that_is_not_read_is_named_by_its_type() {
        assert_eq!(spaced("PinSlot"), "pin slot");
        assert_eq!(motion_name(&JointMotion::Rigid), "fixed");
        assert_eq!(motion_name(&JointMotion::Ball), "ball");
    }
}
