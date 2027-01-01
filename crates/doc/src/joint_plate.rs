//! Joint plates (#21885): a plate laid over the frame members meeting at a joint, a second one
//! under them when both sides are plated, and packers under the members whose faces stop short of
//! a plate. The layout is feature-frames', through its route (`solidcraft_feature_frames::
//! frames_route::joint_plate_joint`, `joint_plate_find_joints`, `joint_plate_layout`,
//! `joint_plate_bore_point`, `joint_plate_stagger_pair`, its values
//! `solidcraft_feature_frames::joint_plate_data`); this module finds each joint's members,
//! measures their bodies, extrudes what it lays out and cuts its holes through the members.
use std::collections::{BTreeMap, btree_map};

use crate::expr::{Kind, Value};
use crate::frame::{MemberProfile, Profile};
use crate::gusset::{Member, free_name, length};
use crate::joint_rules::{
    self, Basis, BoltGrade, Confidence, EdgeCut, EdgeGrade, Exc, Family, HoleMaking, Limit, Mode, PlateMaterial, Set, SteelGrade,
};
use crate::lineage::Traced;
use crate::{DocError, Document, Expr, Feature, FeatureKind, ModelState, PlaneRef, Result, ScrewThread};
use cad_geom::plane_geom::{remap_loops, same_plane};
use cad_geom::vec_geom::{ray_point, same_way};
use cad_values::{Loop2, Plane, Region2, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_feature_frames::frames_api::JointPlateFailure;
use solidcraft_feature_frames::frames_route::JOINT_PLATE_OFF_SQUARE;
use solidcraft_feature_frames::joint_plate_data as recipe;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::KernelError;

/// Most joints one feature plates.
pub const MAX_JOINTS: usize = 64;
/// Most members one joint takes: the kernel's.
pub const MAX_MEMBERS: usize = solidcraft_feature_frames::frames_route::FRAME_JOINT_PLATE_MAX_MEMBERS;
/// Most holes a member may be fitted with: the kernel's (60, so the cast keeps it).
pub const MAX_HOLES_PER_RUN: u32 = solidcraft_feature_frames::frames_route::FRAME_JOINT_PLATE_MAX_HOLES_PER_RUN as u32;
/// Most points a weld run has: the kernel's.
pub const MAX_RUN_POINTS: usize = solidcraft_feature_frames::frames_route::FRAME_JOINT_PLATE_MAX_RUN_POINTS;
/// Most weld runs one model state keeps: two plates a joint, each with at most one run per
/// outline segment.
pub const MAX_WELD_RUNS: usize = MAX_JOINTS * 2 * solidcraft_feature_frames::frames_route::FRAME_JOINT_PLATE_MAX_OUTLINE_SEGMENTS;
/// The longest reach (mm): the kernel's. Each member's placeholder reach when its reach is fitted
/// to its holes.
const MAX_REACH: f64 = solidcraft_feature_frames::frames_route::FRAME_JOINT_PLATE_MAX_REACH;

/// A member at a joint, its own reach when it isn't the feature's, and whether its end is loaded
/// (a timber member's end distance follows it).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct JointMember {
    pub member: Member,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(length = "Reach")]
    pub reach: Option<Expr>,
    #[serde(default = "loaded", skip_serializing_if = "is_loaded")]
    pub loaded: bool,
}

/// A member's end as a plate saved before timber has it: loaded.
fn loaded() -> bool {
    true
}

fn is_loaded(b: &bool) -> bool {
    *b
}

/// A joint: the picked face the plate lies on (its outward side) and the members meeting there.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct Joint {
    pub plane: PlaneRef,
    pub members: Vec<JointMember>,
}

/// The outline's edges between the corners the plate covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(rename_all = "snake_case")]
pub enum Edges {
    Straight,
    Arc,
}

/// Which sides of the joint are plated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(rename_all = "snake_case")]
pub enum Sides {
    One,
    Both,
}

/// The hole lines along each member.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(rename_all = "snake_case")]
pub enum Lines {
    None,
    One,
    Two,
}

/// How two hole lines' holes sit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(rename_all = "snake_case")]
pub enum Pattern {
    Opposite,
    Staggered,
}

/// What goes through a joint plate's holes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(rename_all = "snake_case")]
pub enum Fixing {
    /// Through the plates and both walls of the member.
    #[default]
    Bolt,
    /// Through the plate and the member's near wall, at the hole typed.
    Rivet,
    /// Through the plate at clearance, into the near wall tapped.
    Setscrew,
    /// A hole of the plug's diameter in the plate only.
    PlugWeld,
    /// Through the plate's hole into timber, in a pilot hole from each plated side.
    WoodScrew,
}

impl Fixing {
    pub fn is_bolt(&self) -> bool {
        *self == Fixing::Bolt
    }
}

/// How a joint plate's edge is prepared where it is welded to a member, named from each plate's
/// outer face (the face away from the members).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(rename_all = "snake_case")]
pub enum Prep {
    /// A square edge, fillet welded.
    #[default]
    Square,
    /// Bevelled from the outer face.
    BevelTop,
    /// Bevelled from the face against the members.
    BevelUnder,
}

/// What is welded along a member's side edge under the plate's overhang.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(rename_all = "snake_case")]
pub enum Overhang {
    /// A flare-bevel weld into the groove of the tube's corner radius.
    #[default]
    Flare,
    None,
}

/// The welding process, which the flare-bevel throat guide reads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(rename_all = "snake_case")]
pub enum Process {
    /// GMAW or FCAW-G.
    #[default]
    Gmaw,
    /// SMAW, FCAW-S or SAW.
    Smaw,
}

/// The finish, which the sealing checks read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(rename_all = "snake_case")]
pub enum Finish {
    /// Painted or bare.
    #[default]
    Paint,
    Galvanized,
}

/// A joint plate's welds and edges as stored: its lengths and angle are expressions, read with
/// the design's parameters. A setting that doesn't apply to `prep` is kept as it is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(default, deny_unknown_fields)]
pub struct Weld {
    pub prep: Prep,
    /// The fillet's leg z, with `square`; none: the set's default ([`default_leg`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    #[walk(length = "Fillet Leg")]
    pub leg: Option<Expr>,
    /// The bevel's angle β from the plate's normal, with the bevels.
    #[walk(angle = "Bevel Angle")]
    pub angle: Expr,
    /// The bevel's land: the height of edge left square.
    #[walk(length = "Bevel Land")]
    pub land: Expr,
    /// The chamfer round the outline's outer edges; 0: none.
    #[walk(length = "Top Edge Chamfer")]
    pub top_chamfer: Expr,
    pub overhang: Overhang,
    pub process: Process,
    pub finish: Finish,
}

impl Default for Weld {
    fn default() -> Self {
        Weld {
            prep: Prep::Square,
            leg: None,
            angle: "45 deg".into(),
            land: "2 mm".into(),
            top_chamfer: NO_CHAMFER.into(),
            overhang: Overhang::Flare,
            process: Process::Gmaw,
            finish: Finish::Paint,
        }
    }
}

impl Weld {
    pub fn is_default(&self) -> bool {
        *self == Weld::default()
    }

    /// The settings worked out with `vals`, and `hole_chamfer`'s size, on a plate under rule set
    /// `set`: a value that doesn't evaluate is refused naming it. The limits are [`check_weld`]'s.
    pub fn sizes(&self, vals: &BTreeMap<String, Value>, hole_chamfer: &Expr, set: Set) -> Result<WeldSizes> {
        let read = |what: &str, e: &Expr, k| crate::eval::val(vals, e, k).map_err(|err| invalid(format!("the joint plate's {what}: {err}")));
        Ok(WeldSizes {
            prep: self.prep,
            leg: self.leg.as_ref().map(|e| read("fillet leg", e, Kind::Length)).transpose()?,
            angle: read("bevel angle", &self.angle, Kind::Angle)?,
            land: read("bevel land", &self.land, Kind::Length)?,
            top_chamfer: read("top edge chamfer", &self.top_chamfer, Kind::Length)?,
            hole_chamfer: read("hole chamfer", hole_chamfer, Kind::Length)?,
            overhang: self.overhang,
            process: self.process,
            finish: self.finish,
            set,
        })
    }
}

/// A joint plate's welds and edges worked out: lengths in mm, the angle in radians.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeldSizes {
    pub prep: Prep,
    /// The fillet's leg z, as stored; none: the set's default ([`default_leg`]).
    pub leg: Option<f64>,
    pub angle: f64,
    pub land: f64,
    pub top_chamfer: f64,
    /// The chamfer round the holes' outer edges; 0: none.
    pub hole_chamfer: f64,
    pub overhang: Overhang,
    pub process: Process,
    pub finish: Finish,
    /// The plate's rule set, which the default leg follows.
    pub set: Set,
}

impl WeldSizes {
    /// The fillet's leg on a plate `t` thick: the one stored, else the set's default.
    pub fn leg(&self, t: f64) -> f64 {
        self.leg.unwrap_or_else(|| default_leg(t, self.set))
    }
}

/// The fillet leg of a plate `t` thick under rule set `set` that stores none: min(6 mm, t), or
/// under a set with a greatest leg along a plate's edge (AISC J2.2b: t − 2 from 6 mm) min(6 mm,
/// that leg), so the default never breaks it.
pub fn default_leg(t: f64, set: Set) -> f64 {
    let most = joint_rules::weld_limits(set).and_then(|w| w.leg_max(t)).unwrap_or(t);
    6f64.min(most)
}

/// A chamfer of none, as a new plate stores it.
pub const NO_CHAMFER: &str = "0 mm";

/// The hole chamfer a plate saved before welds has: none.
pub fn no_chamfer() -> Expr {
    NO_CHAMFER.into()
}

/// Whether a stored chamfer is none as a new plate stores it (left out when saved).
pub fn is_no_chamfer(e: &Expr) -> bool {
    e.as_str() == NO_CHAMFER
}

/// A sharp-corner threshold angle of none (disabled), as a new plate stores it.
pub const NO_SHARP_ANGLE: &str = "0 deg";

/// The sharp-corner angle a plate saved before sharp-corner cut-back has: disabled (`0 deg`).
pub fn no_sharp_angle() -> Expr {
    NO_SHARP_ANGLE.into()
}

/// Whether a stored sharp-corner angle is disabled as a new plate stores it (left out when saved).
pub fn is_no_sharp_angle(e: &Expr) -> bool {
    e.as_str() == NO_SHARP_ANGLE
}

/// What a weld run is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JointWeldKind {
    /// Along a square plate edge on a member's face.
    Fillet,
    /// Along a bevelled plate edge on a member's face.
    Bevel,
    /// Along an unpacked member's side edge under the plate's overhang.
    Flare,
    /// Along a packed member's side edge under the overhang, to the packer's square edge.
    PackerFillet,
}

/// A joint plate's weld run, worked out at each evaluation for display
/// ([`ModelState::joint_welds`]), never stored in the feature.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JointWeld {
    pub feature: u64,
    /// The plate's body name.
    pub plate: String,
    pub kind: JointWeldKind,
    /// A fillet's leg, or a bevel's depth (t − land); none for a flare, whose throat is a guide.
    pub size: Option<f64>,
    /// Its length, the kernel's.
    pub length: f64,
    /// The member (its index in the joint) whose side edge an overhang run is along; none for a
    /// run along the plate's edge, which may cross several (each member's length of those is
    /// `recipe::Layout::edge_per_member`).
    pub member: Option<usize>,
    /// Under the plate: drawn dashed.
    pub hidden: bool,
    /// Its points, in the plate's component's frame.
    pub points: Vec<Vec3>,
}

/// How much a check matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// A rule's limit met.
    Ok,
    Info,
    Warn,
    Error,
}

/// What a joint plate's layout or its rule set says about it: with a rule, its clause, edition
/// and confidence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub level: Level,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clause: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edition: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<Confidence>,
}

impl Check {
    /// A check no rule applies to.
    pub fn new(level: Level, text: impl Into<String>) -> Self {
        Check { level, text: text.into(), clause: None, edition: None, confidence: None }
    }

    /// A check of `limit`.
    fn rule(level: Level, text: String, limit: &Limit) -> Self {
        Check { level, text, clause: Some(limit.clause.clone()), edition: Some(limit.edition.clone()), confidence: Some(limit.confidence) }
    }

    /// An Info that a rule has no confirmed value (ruling 8), citing `clause` where there is one:
    /// never passed or failed.
    fn unconfirmed(text: &str, clause: Option<&str>) -> Self {
        Check {
            level: Level::Info,
            text: format!("{text} (unconfirmed: check by hand)"),
            clause: clause.map(String::from),
            edition: None,
            confidence: Some(Confidence::Unconfirmed),
        }
    }
}

fn invalid(s: impl Into<String>) -> DocError {
    DocError::Invalid(s.into())
}

/// The kernel's refusal in its words, or its error as the application's.
fn geometry_error(error: JointPlateFailure<KernelError>) -> DocError {
    match error {
        JointPlateFailure::Unmet(reason) | JointPlateFailure::Refused(reason) => invalid(reason),
        JointPlateFailure::Kernel(e) => e.into(),
    }
}

/// A joint laid out: its members, whether each one's end is loaded, their widths across the plate
/// and tube walls (a timber bar's whole depth under the plate), as measured, whether each one runs
/// through the joint (its ends elsewhere), whether they are timber, and the recipe's layout.
struct Laid {
    members: Vec<Member>,
    loaded: Vec<bool>,
    widths: Vec<f64>,
    walls: Vec<f64>,
    through: Vec<bool>,
    timber: bool,
    layout: recipe::Layout,
}

/// A member's section as stored: its width, height, outer corner radius and wall (a timber bar's
/// larger side, which the kernel takes as the whole depth under the plate whichever way up the
/// bar lies), and whether it is timber.
#[derive(Clone, Copy)]
struct Section {
    width: f64,
    height: f64,
    outer_radius: f64,
    wall: f64,
    timber: bool,
}

/// The layout of every joint of joint plate `kind` in `component`, in order, the settings it was
/// laid out with and a wood screw's pilot diameter: what [`evaluate`] extrudes and [`checks_for`]
/// reads. A timber joint's holes may sit across the whole bar ([`recipe::Band::Whole`]), or
/// under the Timber rule set within its side distance a₄ of the bar's sides
/// ([`recipe::Band::WholeLess`]), each with a wood screw's pilot (under Timber 0.7 d of the
/// set's screw, else stored); it takes wood screws or bolts, square edges and no steel rule set.
/// A stored rule set is first held to its set ([`joint_rules::Snapshot::validate`]).
#[allow(clippy::type_complexity)]
fn laid_out(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    kind: &FeatureKind,
    component: u64,
    st: &ModelState,
) -> Result<(Vec<Laid>, recipe::Settings, WeldSizes, Option<f64>, Option<f64>)> {
    let FeatureKind::FrameJointPlate {
        joints,
        reach,
        fit_holes,
        edges,
        thickness,
        sides,
        cutback,
        setback,
        sharp_corner_angle,
        sharp_corner_cutback,
        lines,
        pattern,
        hole_diameter,
        member_hole_diameter,
        edge_distance,
        pitch,
        gauge,
        end_clearance,
        fixing,
        thread: _,
        pilot_depth,
        pilot_diameter,
        rules,
        weld,
        hole_chamfer,
    } = kind
    else {
        return Err(invalid("not a joint plate"));
    };
    let fixing = *fixing;
    if !(1..=MAX_JOINTS).contains(&joints.len()) {
        return Err(invalid(format!("a joint plate takes 1 to {MAX_JOINTS} joints")));
    }
    let refusal = "joint plate sizes must be 0.01…1e6 mm; set-backs and clearances must be finite and within 1e6 mm";
    let value = |e: &Expr, positive| length(crate::eval::val(vals, e, Kind::Length)?, positive, refusal);
    let hole_lines = match lines {
        Lines::None => None,
        Lines::One => Some(recipe::Lines::One),
        Lines::Two => Some(recipe::Lines::Two { gauge: value(gauge, true)?, staggered: *pattern == Pattern::Staggered }),
    };
    let holes = match hole_lines {
        None => None,
        Some(lines) => Some(recipe::HoleSettings {
            d0: value(hole_diameter, true)?,
            member_d0: None,
            edge: value(edge_distance, true)?,
            pitch: value(pitch, true)?,
            end_clear: value(end_clearance, false)?,
            lines,
            band: recipe::Band::Flat,
            pilot_depth: None,
        }),
    };
    if let Some(r) = rules {
        r.snapshot.validate().map_err(invalid)?;
    }
    // Under the Timber set: its limits, and with holes the set's screw or bolt `rules.bolt`
    // names, which must be the fixing's kind.
    let timber_set = rules.as_deref().and_then(|r| r.snapshot.timber.as_ref().map(|t| (r, t)));
    let timber_row = match (timber_set, &holes) {
        (Some((r, t)), Some(_)) if matches!(fixing, Fixing::WoodScrew | Fixing::Bolt) => {
            let screw = fixing == Fixing::WoodScrew;
            let is_screw = |b: &joint_rules::BoltRow| t.screws.iter().any(|s| s.name == b.name);
            match r.snapshot.bolt(&r.bolt).filter(|b| is_screw(b) == screw) {
                Some(b) => Some(b),
                None => {
                    // A hostile name is shown cut short.
                    let shown: String = r.bolt.chars().take(joint_rules::MAX_BOLT_NAME_CHARS).collect();
                    let (what, list) = if screw { ("wood screw", &t.screws) } else { ("bolt", &r.snapshot.bolts) };
                    let names: Vec<&str> = list.iter().map(|b| b.name.as_str()).collect();
                    return Err(invalid(format!("unknown {what} `{shown}`: the Timber rule set takes {}", names.join(", "))));
                }
            }
        }
        _ => None,
    };
    // A wood screw's pilot depth and diameter, with holes.
    let pilot = match (fixing, &holes) {
        (Fixing::WoodScrew, Some(h)) => {
            let need = |e: &Option<Expr>, what: &str| match e {
                Some(e) => value(e, true),
                None => Err(invalid(format!("a wood screw joint plate needs a pilot {what}"))),
            };
            let depth = need(pilot_depth, "depth")?;
            let diameter = match (timber_set, timber_row) {
                (Some((_, t)), Some(b)) => {
                    if pilot_diameter.is_some() {
                        let f = crate::frame::short(t.pilot.value);
                        return Err(invalid(format!("under the Timber rule set a wood screw's pilot is {f} d: leave out the pilot diameter")));
                    }
                    t.pilot.value * b.d
                }
                _ => need(pilot_diameter, "diameter")?,
            };
            if !(diameter < h.d0) {
                return Err(invalid("a wood screw's pilot diameter must be less than the plate's hole diameter"));
            }
            Some((depth, diameter))
        }
        (Fixing::WoodScrew, None) => None,
        _ if pilot_depth.is_some() || pilot_diameter.is_some() => {
            return Err(invalid("a joint plate's pilot depth and pilot diameter are for wood screws only"));
        }
        _ => None,
    };
    // A setscrew passes the plate's clearance hole: one narrower than its thread holds nothing.
    if fixing == Fixing::Setscrew
        && let (Some(h), (_, Some(t))) = (&holes, fixing_of(kind)?)
        && h.d0 < t.major_diameter - 1e-9
    {
        let mm = crate::frame::short;
        return Err(invalid(format!(
            "the plate's clearance hole {} mm is narrower than the {} setscrew: make it at least the thread's {} mm",
            mm(h.d0),
            t.designation,
            mm(t.major_diameter)
        )));
    }
    let fit_holes = match fit_holes {
        None => None,
        Some(n) if (1..=MAX_HOLES_PER_RUN).contains(n) => usize::try_from(*n).ok(),
        Some(_) => return Err(invalid(format!("a joint plate fits 1 to {MAX_HOLES_PER_RUN} holes a member"))),
    };
    let t = value(thickness, true)?;
    let weld = weld.sizes(vals, hole_chamfer, rules.as_ref().map_or(Set::None, |r| r.snapshot.set))?;
    check_weld(&weld, t)?;
    let face = match weld.prep {
        Prep::Square => None,
        Prep::BevelTop => Some(recipe::BevelFace::Outer),
        Prep::BevelUnder => Some(recipe::BevelFace::Inner),
    };
    let sharp_angle =
        crate::eval::val(vals, sharp_corner_angle, Kind::Angle).map_err(|err| invalid(format!("the joint plate's sharp corner angle: {err}")))?;
    if !(sharp_angle.is_finite() && (0.0..std::f64::consts::PI).contains(&sharp_angle)) {
        return Err(invalid("the joint plate's sharp corner angle must be from 0° to under 180°"));
    }
    let sharp_cutback = value(sharp_corner_cutback, false)?;
    let mut settings = recipe::Settings {
        edges: match edges {
            Edges::Straight => recipe::Edges::Straight,
            Edges::Arc => recipe::Edges::Arc,
        },
        setback: value(setback, false)?,
        cutback: value(cutback, false)?,
        sharp_corner_angle: sharp_angle,
        sharp_corner_cutback: sharp_cutback,
        thickness: t,
        sides: match sides {
            Sides::One => recipe::Sides::One,
            Sides::Both => recipe::Sides::Both,
        },
        holes,
        fit_holes,
        bevel: face.map(|face| recipe::BevelSettings { land: weld.land, angle: weld.angle, face }),
    };
    let member_hole = match (holes.as_ref(), fixing, member_hole_diameter.as_ref()) {
        (Some(_), Fixing::Bolt | Fixing::Rivet, Some(expr)) => {
            let d = value(expr, true)?;
            if d < 1.0 {
                return Err(invalid("member hole diameter must be at least 1 mm"));
            }
            Some(d)
        }
        _ => None,
    };
    if let Some(h) = &mut settings.holes {
        h.member_d0 = member_hole;
    }
    let reach = value(reach, true)?;
    // The Timber set's side distance a₄ for the fastener: the band its holes keep to.
    let timber_side = timber_set.zip(timber_row).and_then(|((r, _), b)| r.snapshot.timber_mins(b, r.plate)).map(|m| m.side);
    // `member_segments` gives the lines in the world: back into the component's frame.
    let to_component =
        crate::mat_inverse(&doc.component_transform(component)).ok_or_else(|| invalid("the joint plate's component frame is degenerate"))?;
    // Each member feature's lines, worked out once.
    let mut segments = BTreeMap::new();
    // Planar top-face loops cached per member body and plane, avoiding repeated B-rep face scans
    // when a member participates in several joints on the same face plane.
    let mut face_cache: BTreeMap<(u64, String), Vec<(Plane, Vec<cad_values::Loop2>)>> = BTreeMap::new();
    let mut laid = Vec::with_capacity(joints.len());
    for joint in joints {
        if !(2..=MAX_MEMBERS).contains(&joint.members.len()) {
            return Err(invalid(format!("a joint takes 2 to {MAX_MEMBERS} members")));
        }
        let names: Vec<String> = joint.members.iter().map(|m| m.member.line.clone()).collect();
        let named = names.join(", ");
        // Why the lines don't meet, in the layout's words, when that is why there is no layout.
        let mut unmet = None;
        // The joint's members' walls and layout; none when a member is gone or the lines don't meet
        // at one point.
        let mut lay = || -> Result<Option<(Vec<f64>, Vec<f64>, Vec<bool>, bool, recipe::Layout)>> {
            // The members before the face: a member gone fails the joint by name, even the one
            // whose face was picked.
            let mut lines = Vec::with_capacity(joint.members.len());
            let mut found = Vec::with_capacity(joint.members.len());
            // The members whose bodies were changed after they were made (a Move), by name.
            let mut moved = Vec::new();
            for m in &joint.members {
                let Some((line, body, section)) = member(doc, vals, st, component, &m.member, &to_component, &mut segments, fixing)? else {
                    return Ok(None);
                };
                let record = st.frame_members.iter().find(|r| r.feature == m.member.feature.0 && r.line == m.member.line);
                if !record.is_some_and(|r| r.is_unchanged(body)) {
                    moved.push(m.member.line.clone());
                }
                // A fitted reach replaces the measured one, which must still be valid: the same for
                // every member, so neither the typed reach nor a member's own moves the fit.
                let reach = match (fit_holes, &m.reach) {
                    (Some(_), _) => MAX_REACH,
                    (None, Some(e)) => value(e, true)?,
                    (None, None) => reach,
                };
                lines.push(line);
                found.push((body, section, reach));
            }
            // Rulings 2 and 3: timber takes wood screws or bolts, no welds and no steel rule set;
            // the Timber set takes timber only.
            let timber = found.iter().all(|(_, s, _)| s.timber);
            if !timber && found.iter().any(|(_, s, _)| s.timber) {
                return Err(invalid("not supported yet: a joint plate's members must be all steel or all timber"));
            }
            if !timber && timber_set.is_some() {
                return Err(invalid("the Timber rule set is for timber members, not steel"));
            }
            let mut settings = settings;
            if timber {
                if holes.is_some() && !matches!(fixing, Fixing::WoodScrew | Fixing::Bolt) {
                    return Err(invalid("a joint plate on timber takes wood screws or bolts"));
                }
                if let Some(r) = rules.as_ref().filter(|_| timber_set.is_none()) {
                    return Err(invalid(format!("the {} rule set is for steel members, not timber", set_name(r.snapshot.set))));
                }
                if weld.prep != Prep::Square {
                    return Err(invalid("a joint plate on timber isn't welded: its edge preparation must be square"));
                }
                if let Some(h) = &mut settings.holes {
                    h.band = timber_side.map_or(recipe::Band::Whole, recipe::Band::WholeLess);
                    h.pilot_depth = pilot.map(|p| p.0);
                }
            }
            let on_member = || invalid("a joint plate needs a planar face picked on a frame member");
            let PlaneRef::Face { anchor: Some(anchor), .. } = &joint.plane else {
                return Err(on_member());
            };
            // As discovery: the face is a member's, so the plate depends on the frame alone.
            if !st.body(&anchor.target.body).is_some_and(|b| b.frame_member_line.is_some()) {
                return Err(on_member());
            }
            // The face's plane in the feature's frame, its normal out of the member: the plate's side.
            let face = doc.resolve_face_anchor(anchor, component, st)?;
            let joint_members = &joint.members;
            let joint = match solidcraft_feature_frames::frames_route::joint_plate_joint(&face, &lines) {
                Ok(joint) => joint,
                Err(JointPlateFailure::Unmet(why)) => {
                    unmet = Some(why);
                    return Ok(None);
                }
                Err(e) => return Err(geometry_error(e)),
            };
            let mut measured = Vec::with_capacity(found.len());
            let mut widths = Vec::with_capacity(found.len());
            let mut walls = Vec::with_capacity(found.len());
            let frame_normal = joint.frame.normal();
            for ((axes, jm), (body, Section { width, height, outer_radius, wall, .. }, reach)) in joint.axes.iter().zip(joint_members).zip(found) {
                let bounds = solidcraft_kernel::transform_matrix(body, axes.to_local)?.exact_bounds()?;
                let top_plane = joint.frame.offset(bounds.max.z);
                let faces = cached_planar_faces(&mut face_cache, (jm.member.feature.0, jm.member.line.as_str()), body, &top_plane, frame_normal);
                measured.push(recipe::Measured { lo: bounds.min, hi: bounds.max, width, height, outer_radius, wall, reach, faces });
                // Across the plate and under it, as the kernel measures them: a bar may lie
                // either way up.
                widths.push(bounds.size().y);
                walls.push(if timber { bounds.size().z } else { wall });
            }
            let through = joint.axes.iter().map(|a| a.through).collect();
            match solidcraft_feature_frames::frames_route::joint_plate_layout(&joint, &measured, &settings) {
                // Measured off its line's frame because it was moved, not because it was turned.
                Err(JointPlateFailure::Refused(why)) if why == JOINT_PLATE_OFF_SQUARE && !moved.is_empty() => {
                    Err(invalid(format!("not supported yet: a frame member moved after it was made ({})", moved.join(", "))))
                }
                laid => laid.map(|layout| Some((widths, walls, through, timber, layout))).map_err(geometry_error),
            }
        };
        // Every other refusal names its joint too; kernel faults and reselects keep their kind.
        let (widths, walls, through, timber, layout) = lay()
            .map_err(|e| match e {
                DocError::Invalid(_) | DocError::Unknown(_) | DocError::Expr(_) => invalid(format!("joint of {named}: {e}")),
                e => e,
            })?
            .ok_or_else(|| match &unmet {
                Some(why) => invalid(format!("joint of {named} doesn't meet at one point: {why}")),
                None => invalid(format!("joint of {named} doesn't meet at one point")),
            })?;
        let members = joint.members.iter().map(|m| m.member.clone()).collect();
        laid.push(Laid { members, loaded: joint.members.iter().map(|m| m.loaded).collect(), widths, walls, through, timber, layout });
    }
    Ok((laid, settings, weld, pilot.map(|p| p.1), member_hole))
}

/// Warning text when the typed member hole diameter is smaller than the plate hole diameter.
fn member_hole_smaller_warning(member_d0: f64, plate_d0: f64) -> String {
    format!("Member hole diameter ({} mm) is smaller than plate hole diameter ({} mm)", crate::frame::short(member_d0), crate::frame::short(plate_d0))
}

/// Refuses `weld` and `hole_chamfer` where they can't be built on a plate `t` thick: a value not
/// finite, a bevel's land or angle out of range, a chamfer over t/3 (a hole's over 5 mm too) or
/// under 0.01 mm. A setting that doesn't apply to the preparation is kept unchecked.
fn check_weld(weld: &WeldSizes, t: f64) -> Result<()> {
    let WeldSizes { angle, land, top_chamfer, hole_chamfer, .. } = *weld;
    if ![weld.leg(t), angle, land, top_chamfer, hole_chamfer].iter().all(|x| x.is_finite()) {
        return Err(invalid("a joint plate's weld sizes, angle and chamfers must be finite numbers"));
    }
    let short = crate::frame::short;
    if weld.prep != Prep::Square {
        if !(land == 0.0 || (0.01..t).contains(&land)) {
            return Err(invalid(format!("the bevel's land must be 0 or 0.01 mm to under the plate's {} mm", short(t))));
        }
        // Every rounding of 70° in radians passes, as the kernel's limit does.
        if !(angle > 0.0 && angle <= 70f64.to_radians() + 1e-12) {
            return Err(invalid("the bevel's angle must be over 0° and at most 70°"));
        }
    }
    for (what, c, most) in [("top edge chamfer", top_chamfer, t / 3.0), ("hole chamfer", hole_chamfer, (t / 3.0).min(5.0))] {
        if c != 0.0 && !(0.01..=most).contains(&c) {
            return Err(invalid(format!("the {what} must be 0 (none) or 0.01 to {} mm", short(most))));
        }
    }
    Ok(())
}

/// The lines of a member feature, by id, in the joint plate's component frame.
type Lines3 = Vec<(String, Vec3, Vec3)>;

/// Member `m`'s line (in `component`'s frame, through `to_component`), its body and its section;
/// none when its feature, line or body is gone. A `fixing` of wood screws fails on a member that
/// isn't timber, naming it. `segments` keeps each member feature's lines once worked out.
#[allow(clippy::too_many_arguments)]
fn member<'a>(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &'a ModelState,
    component: u64,
    m: &Member,
    to_component: &crate::Mat,
    segments: &mut BTreeMap<u64, Lines3>,
    fixing: Fixing,
) -> Result<Option<((Vec3, Vec3), &'a solidcraft_kernel::Body, Section)>> {
    let Some(source) = doc.feature(m.feature.0) else { return Ok(None) };
    let FeatureKind::FrameMember { profile, .. } = &source.kind else { return Ok(None) };
    let Some(body) = line_body(st, source.id, &m.line) else { return Ok(None) };
    // The member's line, its body and the face are then all in the plate's component's frame.
    if source.component != component || doc.model_body_component(body) != component || doc.model_body_offset(body).is_some() {
        return Err(invalid("not supported yet: a joint plate on members of another component"));
    }
    // Review Focus 2: a member whose material stops being wood fails a wood screw by name.
    let wood = doc.is_wood(&body.name);
    let not_timber = || invalid(format!("member {} isn't timber: a wood screw goes into timber", m.line));
    if fixing == Fixing::WoodScrew && !wood {
        return Err(not_timber());
    }
    let section = section(vals, profile, wood)?;
    if fixing == Fixing::WoodScrew && !section.timber {
        return Err(not_timber());
    }
    let lines = match segments.entry(source.id) {
        btree_map::Entry::Occupied(e) => e.into_mut(),
        btree_map::Entry::Vacant(e) => e.insert(component_lines(doc, st, source, to_component)?),
    };
    let Some((_, a, b)) = lines.iter().find(|(id, ..)| *id == m.line) else { return Ok(None) };
    Ok(Some(((*a, *b), &body.body, section)))
}

/// The body of `source`'s member on `line`, found by its line as Gusset finds a member
/// (`frame_members` keeps only members built without corners). A Split's other pieces belong to
/// the Split, without the line: the piece found keeps it.
pub fn line_body<'a>(st: &'a ModelState, source: u64, line: &str) -> Option<&'a crate::ModelBody> {
    st.bodies.iter().find(|b| b.feature == source && b.frame_member_line.as_deref() == Some(line))
}

/// Whether member body `body` is timber (ruling 1): a Frame Member's bar on a body of wood.
pub fn is_timber(doc: &Document, vals: &BTreeMap<String, Value>, st: &ModelState, body: &str) -> bool {
    let Some(b) = st.body(body).filter(|b| b.frame_member_line.is_some()) else { return false };
    let Some(FeatureKind::FrameMember { profile, .. }) = doc.feature(b.feature).map(|f| &f.kind) else { return false };
    section(vals, profile, doc.is_wood(body)).is_ok_and(|s| s.timber)
}

/// A timber joint of member bodies `members` in `component`, plated on face `index` of body
/// `face`: each member's depth under the plate, along the face's normal as [`laid_out`] measures
/// it (a bar may lie either way up), which a wood screw's pilot goes into, and whether it runs
/// through the joint (its ends elsewhere); none unless every member is timber and their lines meet.
pub fn timber_joint(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    component: u64,
    face: &str,
    index: usize,
    members: &[String],
) -> Option<Vec<(f64, bool)>> {
    let face = st.body(face).and_then(|b| b.body.face_plane(index).or_else(|| b.body.planar_face(index)))?;
    let to_component = crate::mat_inverse(&doc.component_transform(component))?;
    let mut segments = BTreeMap::new();
    let mut found = Vec::with_capacity(members.len());
    for name in members {
        let b = st.body(name)?;
        let m = Member { feature: b.feature.into(), line: b.frame_member_line.as_deref()?.to_string() };
        let (line, body, section) = member(doc, vals, st, component, &m, &to_component, &mut segments, Fixing::Bolt).ok()??;
        if !section.timber {
            return None;
        }
        found.push((line, body));
    }
    let lines: Vec<_> = found.iter().map(|(line, _)| *line).collect();
    let joint = solidcraft_feature_frames::frames_route::joint_plate_joint(&face, &lines).ok()?;
    joint
        .axes
        .iter()
        .zip(&found)
        .map(|(axes, (_, body))| {
            let bounds = solidcraft_kernel::transform_matrix(body, axes.to_local).ok()?.exact_bounds().ok()?;
            Some((bounds.size().z, axes.through))
        })
        .collect()
}

/// A member's section, which must be a rectangular hollow section's or, on a body of `wood`, a
/// bar's: timber (ruling 1), whose wall is its larger side, which the kernel takes as the whole
/// depth under the plate whichever way up the bar lies.
fn section(vals: &BTreeMap<String, Value>, profile: &MemberProfile, wood: bool) -> Result<Section> {
    let rhs = || invalid("not supported yet: a joint plate takes rectangular hollow sections, or bars of wood");
    let MemberProfile::Library { profile } = profile else { return Err(rhs()) };
    let profile = profile.resolve(|name, e, kind| crate::eval::val(vals, e, kind).map_err(|err| invalid(format!("profile `{name}`: {err}"))))?;
    match profile.filled() {
        Profile::RectTube { width, height, wall, outer_radius: Some(outer_radius), .. } => {
            Ok(Section { width, height, outer_radius, wall, timber: false })
        }
        Profile::Bar { width, height, corner_radius } if wood => {
            Ok(Section { width, height, outer_radius: corner_radius.unwrap_or(0.0), wall: width.max(height), timber: true })
        }
        _ => Err(rhs()),
    }
}

/// Member feature `source`'s lines, by id, in the frame `to_component` maps the world into.
// `st` is later than `member_segments` asks for (the state before `source`), which a feature's
// evaluation doesn't have. A sketch's lines are the same in both; a pair's point on a body a
// later feature changed is read where it is now.
// ponytail: the state before `source` if pair-point frames ever need it.
fn component_lines(doc: &Document, st: &ModelState, source: &Feature, to_component: &crate::Mat) -> Result<Lines3> {
    let place = |p: Vec3| crate::apply_point(to_component, p);
    Ok(crate::frame::member_segments(doc, st, source)?.into_iter().map(|(id, a, b)| (id, place(a), place(b))).collect())
}

/// Every joint of `component`'s frame in the plane of `plane`, a face picked on a frame member:
/// the 2 to [`MAX_MEMBERS`] members whose lines meet at one point, lying within the picked
/// member's section depth below the face, nearest the picked point first. Each joint's members
/// come in feature order, then line order.
pub fn joints_in_plane(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &ModelState,
    component: u64,
    plane: &PlaneRef,
) -> Result<Vec<Vec<Member>>> {
    let not_member = || invalid("pick a face of a frame member");
    let PlaneRef::Face { anchor: Some(anchor), at, .. } = plane else { return Err(not_member()) };
    let picked = st.body(&anchor.target.body).filter(|b| b.frame_member_line.is_some()).and_then(|b| doc.feature(b.feature));
    let Some(Feature { kind: FeatureKind::FrameMember { profile, .. }, component: picked_component, .. }) = picked else {
        return Err(not_member());
    };
    if *picked_component != component {
        return Err(invalid("not supported yet: a joint plate on members of another component"));
    }
    let face = doc.resolve_face_anchor(anchor, component, st)?;
    let Section { width, height, .. } = section(vals, profile, doc.is_wood(&anchor.target.body))?;
    let to_component =
        crate::mat_inverse(&doc.component_transform(component)).ok_or_else(|| invalid("the joint plate's component frame is degenerate"))?;
    let mut members = Vec::new();
    let mut lines = Vec::new();
    for f in &doc.features {
        let FeatureKind::FrameMember { profile: member_profile, .. } = &f.kind else { continue };
        let Some(body) = st.bodies.iter().find(|b| b.feature == f.id) else { continue };
        // A member the plate can't take (a round tube, a bar of steel) is in no joint it offers.
        if f.component != component || section(vals, member_profile, doc.is_wood(&body.name)).is_err() {
            continue;
        }
        for (line, a, b) in component_lines(doc, st, f, &to_component)? {
            let here = |b: &crate::ModelBody| doc.model_body_component(b) == component && doc.model_body_offset(b).is_none();
            if line_body(st, f.id, &line).is_some_and(here) {
                members.push(Member { feature: f.id.into(), line });
                lines.push((a, b));
            }
        }
    }
    let found = solidcraft_feature_frames::frames_route::joint_plate_find_joints(&face, &lines, width.max(height), *at).map_err(geometry_error)?;
    // Two straight lines meet at most once, so a joint whose members are a strict subset of
    // another's only comes of near-concurrent lines: it is dropped. Only the few joints of more
    // than two members can hold another, so a grid of crossings isn't compared pair by pair.
    let larger: Vec<&Vec<usize>> = found.iter().filter(|k| k.len() > 2).collect();
    let within = |j: &Vec<usize>| larger.iter().any(|k| k.len() > j.len() && j.iter().all(|i| k.contains(i)));
    Ok(found.iter().filter(|j| !within(j)).map(|j| j.iter().filter_map(|&i| members.get(i).cloned()).collect()).collect())
}

/// Most pieces one member's packer on one side may come in: each has a body-name slot.
const PACKER_PIECES: usize = 8;
/// The body-name slots each joint keeps, so a body's name stays with it whatever comes and goes
/// beside it (a packer, the far plate): its near plate, its far plate, then for each side (near,
/// far) and each of its members, [`PACKER_PIECES`] packer pieces.
const JOINT_SLOTS: usize = 2 + 2 * MAX_MEMBERS * PACKER_PIECES;

/// The body-name slot, within its joint's, of piece `piece` of member `member`'s packer on the
/// `far` side (or near); none past the slots kept.
fn packer_slot(far: bool, member: usize, piece: usize) -> Option<usize> {
    (member < MAX_MEMBERS && piece < PACKER_PIECES).then(|| 2 + (usize::from(far) * MAX_MEMBERS + member) * PACKER_PIECES + piece)
}

/// Returns `body`'s planar face loops on `top_plane` (outward along `frame_normal`), reusing a
/// previously extracted loop set when another joint already scanned the same member body on the
/// same plane (re-projecting the 2D loops into `top_plane`'s local axes).
fn cached_planar_faces(
    cache: &mut BTreeMap<(u64, String), Vec<(Plane, Vec<cad_values::Loop2>)>>,
    key: (u64, &str),
    body: &solidcraft_kernel::Body,
    top_plane: &Plane,
    frame_normal: Vec3,
) -> Vec<cad_values::Loop2> {
    let entries = cache.entry((key.0, key.1.to_string())).or_default();
    for (cached_plane, loops) in entries.iter() {
        if same_plane(cached_plane, frame_normal, top_plane.origin, 1e-9, 1e-7) {
            return remap_loops(loops, cached_plane, top_plane);
        }
    }
    let faces: Vec<cad_values::Loop2> = solidcraft_kernel::planar_faces_on(body, top_plane, 1e-4)
        .unwrap_or_default()
        .into_iter()
        .filter(|f| same_way(f.outward, frame_normal, 1e-4))
        .flat_map(|f| f.regions.into_iter().map(|r| r.outer))
        .collect();
    entries.push((*top_plane, faces.clone()));
    faces
}

/// Lays out every joint and adds its plates, then its packers, each a body of its own, named
/// from its slot ([`JOINT_SLOTS`]; the slots left empty go to `st.pattern_left_out`). Under a
/// rule set's Enforce, a limit broken fails the feature with the first break; under Warn only it
/// builds with a `warning` counting them.
pub(crate) fn evaluate(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &mut ModelState, warning: &mut Option<String>) -> Result<()> {
    let (laid, settings, weld, pilot, member_hole) = laid_out(doc, vals, &f.kind, f.component, st)?;
    let weld = &weld;
    let (fixing, tap) = fixing_of(&f.kind)?;
    // A hard limit fails under every rule set, with its own fix; timber isn't welded (ruling 3).
    if let Some(c) = leg_limit(weld, settings.thickness).filter(|_| laid.iter().any(|j| !j.timber)) {
        return Err(invalid(c.text));
    }
    let rules = rule_checks(&f.kind, &laid, &settings, weld, fixing)?;
    let welds = weld_checks(&f.kind, &laid, &settings, weld)?;
    if let Some(first) = rules.iter().chain(&welds).find(|c| c.level == Level::Error) {
        return Err(invalid(format!("{}: edit the plate, or switch to Warn only", first.text)));
    }
    if bare_level(&f.kind) == Level::Error
        && let Some(first) = laid.iter().flat_map(bare_texts).next()
    {
        return Err(invalid(format!("{first}: edit the plate, or switch to Warn only")));
    }
    for note in warnings(&f.kind, &rules, &welds) {
        crate::eval::append_warning(warning, note);
    }
    if let (Some(h), Some(md)) = (&settings.holes, member_hole)
        && md < h.d0 - 1e-9
    {
        crate::eval::append_warning(warning, member_hole_smaller_warning(md, h.d0));
    }
    let checks = assemble_checks(&f.kind, &laid, &settings, member_hole, rules, welds);
    // The holes' chamfer (their radius in the plate, and its size), with holes it applies to.
    let hole_edges = match &settings.holes {
        Some(h) if weld.hole_chamfer > 0.0 && fixing != Fixing::PlugWeld => Some((h.d0 / 2.0, weld.hole_chamfer)),
        _ => None,
    };
    let mut filled = Vec::new();
    for (j, joint) in laid.iter().enumerate() {
        let base = j.saturating_mul(JOINT_SLOTS);
        // (slot in the joint, plate number or none for a packer, slab), in slot order: the near plate, the far one, then
        // each side's packers by member, a member's pieces together.
        let mut slabs: Vec<(usize, Option<usize>, &recipe::Slab)> = joint.layout.plates.iter().enumerate().map(|(p, s)| (p, Some(p), s)).collect();
        for (far, packers) in [(false, &joint.layout.packers), (true, &joint.layout.far_packers)] {
            let mut last: Option<(usize, usize)> = None;
            for (i, slab) in packers {
                let piece = match last {
                    Some((m, p)) if m == *i => p.saturating_add(1),
                    _ => 0,
                };
                last = Some((*i, piece));
                let slot =
                    packer_slot(far, *i, piece).ok_or_else(|| invalid(format!("not supported yet: a packer in more than {PACKER_PIECES} pieces")))?;
                slabs.push((slot, None, slab));
            }
        }
        // Pieces of one member's packer can touch at a vertex: each is extruded alone.
        for (slot, plate, slab) in slabs {
            let k = base.saturating_add(slot);
            let mut bodies = solidcraft_kernel::extrude(&slab.plane, std::slice::from_ref(&slab.region), slab.from, slab.to)?;
            let body = bodies.pop().filter(|_| bodies.is_empty()).ok_or_else(|| invalid("a joint plate or packer must be one solid"))?;
            // A stored name (a body name given, a rename or a copy's names) in its slot wins.
            let name = if f.body_names.get(k).is_some_and(|n| !n.is_empty()) {
                crate::eval::new_name(st, f, k)
            } else if plate.is_some() {
                free_name(st, |i| if i == 1 { "Joint plate".into() } else { format!("Joint plate ({i})") })
            } else {
                free_name(st, |i| format!("Joint plate packer {i}"))
            };
            filled.push(k);
            let body = match plate {
                Some(p) => {
                    if !joint.timber {
                        st.joint_welds.extend(weld_runs(f.id, &name, p, &joint.layout, weld, settings.thickness));
                    }
                    edge_plate(body, &name, p, &joint.layout, weld, hole_edges)?
                }
                None => body,
            };
            st.bodies.push(crate::ModelBody::traced_new(name, crate::lineage::numbered_tool(body), f.id));
        }
    }
    // The slots left empty, so the session pins each name in its own (`Feature::body_name_slots_left_out`).
    let end = filled.last().map_or(0, |k| k.saturating_add(1));
    let left_out: Vec<usize> = (0..end).filter(|k| !filled.contains(k)).collect();
    st.pattern_left_out.remove(&f.id);
    if !left_out.is_empty() {
        st.pattern_left_out.insert(f.id, left_out);
    }
    if let Some(h) = &settings.holes {
        cut_members(st, f.id, f.component, &laid, fixing, h.d0, member_hole, tap.as_ref(), pilot, warning)?;
    }
    st.joint_plate_checks.insert(f.id, checks);
    Ok(())
}

/// The notes joint plate `kind`'s warning gives, from its rule set's checks `rules` and the weld
/// checks under every set `welds`: the rule breaks counted (under Warn only), then each member
/// with no weld (ruling 11: a warning under Warn only or no set, the only warning `welds` gives).
pub(crate) fn warnings(kind: &FeatureKind, rules: &[Check], welds: &[Check]) -> Vec<String> {
    let mut out = Vec::new();
    let breaks = rules.iter().filter(|c| c.level == Level::Warn).count();
    if let (FeatureKind::FrameJointPlate { rules: Some(r), .. }, 1..) = (kind, breaks) {
        let s = if breaks == 1 { "" } else { "s" };
        let draft = if r.snapshot.draft { ", draft" } else { "" };
        out.push(format!("{breaks} rule break{s} ({}{draft}): see the plate's checks", rules_name(&r.snapshot)));
    }
    out.extend(welds.iter().filter(|c| c.level == Level::Warn).map(|c| c.text.clone()));
    out
}

/// Plate `p` of a joint laid out as `layout`, extruded as `body` and named `name`, edged in
/// ruling 7's order: its outline's outer edges chamfered by `weld`'s top chamfer (0: not), its
/// holes' outer edges by `hole_edges` (their radius and the chamfer's size), then each bevel tool
/// cut away. A failure names what failed; a bevel tool that removes nothing is an internal error,
/// unless it opens onto the chamfered top face, whose chamfer may already have taken its material.
fn edge_plate(
    mut body: solidcraft_kernel::Body,
    name: &str,
    p: usize,
    layout: &recipe::Layout,
    weld: &WeldSizes,
    hole_edges: Option<(f64, f64)>,
) -> Result<solidcraft_kernel::Body> {
    let top_chamfer = weld.top_chamfer;
    if top_chamfer > 0.0 {
        let points: Vec<Vec3> = layout.outline_points.iter().filter(|(q, _)| *q == p).flat_map(|(_, points)| points.iter().copied()).collect();
        let what = format!("the top edge chamfer of `{name}`");
        body = solidcraft_kernel::chamfer(&body, &points, top_chamfer).map_err(|e| member_cut_error(&what, e))?;
    }
    if let Some((r, size)) = hole_edges {
        // Each hole's bore at the plate's outer face: the near plate's top, the far plate's bottom.
        let mut points = Vec::with_capacity(layout.holes.len());
        for h in &layout.holes {
            let face = if p == 0 { Some(h.plate.0) } else { h.far_plate.map(|far| far.1) };
            if let Some(d) = face {
                points.push(solidcraft_feature_frames::frames_route::joint_plate_bore_point(h, r, (d, d)).map_err(geometry_error)?);
            }
        }
        if !points.is_empty() {
            let what = format!("the hole chamfer of `{name}`");
            body = solidcraft_kernel::chamfer(&body, &points, size).map_err(|e| member_cut_error(&what, e))?;
        }
    }
    let internal = |m: String| DocError::Kernel(solidcraft_kernel::KernelError::Internal(m));
    let in_chamfer = weld.prep == Prep::BevelTop && top_chamfer > 0.0;
    for (k, (_, tool)) in layout.bevels.iter().filter(|(q, _)| *q == p).enumerate() {
        let what = format!("the bevel along `{name}`'s edge, tool {k}");
        let tool = match tool {
            recipe::BevelTool::Loft { sections } => solidcraft_kernel::loft(sections),
            recipe::BevelTool::Revolve { plane, region, axis_origin, axis_dir, angle } => {
                solidcraft_kernel::revolve(plane, std::slice::from_ref(region), *axis_origin, *axis_dir, *angle).and_then(|mut bodies| {
                    let one = bodies.pop().filter(|_| bodies.is_empty());
                    one.ok_or_else(|| solidcraft_kernel::KernelError::Internal("its tool isn't one solid".into()))
                })
            }
        }
        .map_err(|e| member_cut_error(&what, e))?;
        let volume = |b: &solidcraft_kernel::Body| solidcraft_kernel::measure_mass(b).map(|m| m.volume).map_err(|e| member_cut_error(&what, e));
        let (before, removing) = (volume(&body)?, volume(&tool)?);
        body = match solidcraft_kernel::boolean(&body, &tool, solidcraft_kernel::BoolOp::Cut) {
            Ok(Some(cut)) => cut,
            Ok(None) => return Err(internal(format!("{what}: it removed the whole plate"))),
            Err(e) => return Err(member_cut_error(&what, e)),
        };
        // A tool lies inside the plate, so it removes its own volume, less where it overlaps the
        // one before it at a square corner, or where the top chamfer took it already.
        if !in_chamfer && before - volume(&body)? <= 1e-3 * removing {
            return Err(internal(format!("{what}: it removed nothing")));
        }
    }
    Ok(body)
}

/// The weld runs of plate `p` (named `name`) of a joint laid out as `layout`, by feature `id`,
/// with `weld` on a plate `t` thick: a fillet or bevel along each edge run, and along each
/// member's side edge under the overhang a flare (none with `overhang: none`) or, on a packed
/// member, a fillet to the packer.
fn weld_runs<'a>(id: u64, name: &'a str, p: usize, layout: &'a recipe::Layout, weld: &'a WeldSizes, t: f64) -> impl Iterator<Item = JointWeld> + 'a {
    let (kind, size) = match weld.prep {
        Prep::Square => (JointWeldKind::Fillet, weld.leg(t)),
        Prep::BevelTop | Prep::BevelUnder => (JointWeldKind::Bevel, t - weld.land),
    };
    let packers = if p == 0 { &layout.packers } else { &layout.far_packers };
    let run = move |r: &recipe::Run, kind, size, hidden| JointWeld {
        feature: id,
        plate: name.to_string(),
        kind,
        size,
        length: r.length,
        member: r.member,
        hidden,
        points: r.points.clone(),
    };
    let edges = layout.edges.iter().filter(move |r| r.plate == p).map(move |r| run(r, kind, Some(size), false));
    let overhangs = layout.overhangs.iter().filter(move |r| r.plate == p).filter_map(move |r| {
        let packed = r.member.is_some_and(|m| packers.iter().any(|(i, _)| *i == m));
        match (packed, weld.overhang) {
            (true, _) => Some(run(r, JointWeldKind::PackerFillet, Some(weld.leg(t)), true)),
            (false, Overhang::Flare) => Some(run(r, JointWeldKind::Flare, None, true)),
            (false, Overhang::None) => None,
        }
    });
    edges.chain(overhangs)
}

/// Kernel error `e` of `what` (a cut or thread in a named member), its kind kept: a caught panic
/// stays one, so it is reported as internal and not cached, as `kept_refused` keeps it.
pub(crate) fn member_cut_error(what: &str, e: solidcraft_kernel::KernelError) -> DocError {
    use solidcraft_kernel::KernelError;
    DocError::Kernel(match e {
        KernelError::Internal(m) => KernelError::Internal(format!("{what}: {m}")),
        // The wrapper's status is the evaluator's failure code: kept, the member named in its call.
        KernelError::Wrapper { call, error, note } => KernelError::Wrapper { call: format!("{what}: {call}"), error, note },
        e => KernelError::Failed(format!("{what}: {e}")),
    })
}

/// Joint plate `kind`'s fixing, and a setscrew's thread: the rule set's bolt, else `thread`, an ISO
/// metric coarse size M3–M36. A stored plate whose fixing and thread don't agree (a thread on
/// anything but a setscrew, a setscrew without one, or both a rule set's bolt and a thread) fails.
pub fn fixing_of(kind: &FeatureKind) -> Result<(Fixing, Option<ScrewThread>)> {
    let FeatureKind::FrameJointPlate { fixing, thread, rules, .. } = kind else { return Err(invalid("not a joint plate")) };
    let (name, ruled) = match (fixing, thread, rules) {
        (Fixing::Setscrew, None, Some(r)) => (r.bolt.as_str(), true),
        (Fixing::Setscrew, Some(t), None) => (t.as_str(), false),
        (Fixing::Setscrew, None, None) => return Err(invalid("a setscrew joint plate needs a thread, such as M12")),
        (Fixing::Setscrew, Some(_), Some(_)) => {
            return Err(invalid("a setscrew under a rule set takes the rule set's bolt as its thread: leave out the thread"));
        }
        (_, Some(_), _) => return Err(invalid("a joint plate's thread is for setscrews only")),
        (fixing, None, _) => return Ok((*fixing, None)),
    };
    let coarse = |t: &ScrewThread| {
        t.series == crate::thread_forms::ThreadItem::IsoMetricCoarse && (3.0..=36.0).contains(&t.major_diameter) && !t.left_hand && t.starts == 1
    };
    match crate::tapped_thread(name).ok().filter(coarse) {
        Some(t) => Ok((Fixing::Setscrew, Some(t))),
        None => {
            // A hostile name is shown cut short.
            let shown: String = name.chars().take(joint_rules::MAX_BOLT_NAME_CHARS).collect();
            // Ruling 11: the tapped thread is ISO metric coarse only, so no inch setscrews yet.
            Err(invalid(if ruled {
                format!("bolt {shown:?}: a setscrew takes a metric bolt (an ISO metric coarse thread); pick a metric bolt such as M20")
            } else {
                format!("thread {shown:?}: a setscrew takes an ISO metric coarse thread from M3 to M36")
            }))
        }
    }
}

/// Cuts each joint's holes through its members as `fixing` goes: a bolt's `d0` through both walls
/// (and on through the far plate's hole), or through the whole of a timber bar; a rivet's `d0`
/// through the wall under each plate (the near wall, and the far wall too with plates on both
/// sides), a setscrew's tap drill into those walls, with its thread `tap` listed on each bore as a
/// cosmetic thread; a wood screw's `pilot` diameter along each of its pilot ranges, from the
/// timber's face under each plate; a plug weld's stay in the plate. The plates and packers
/// already have their holes. Each member is written back in place, keeping its name and line, as
/// a trimmed member is; a cut that removes nothing fails the plate, naming the member, and a
/// kernel error does too, keeping its kind ([`member_cut_error`]). `id` names the threads.
///
/// A bolt never fails the plate for that: bolted plates were made before their members were
/// drilled, so one that builds without its member holes still builds. A bolt drills the walls it
/// finds, a cut the kernel can't make leaves the member as it was there, and `warning` names the
/// member either way. A stopped rebuild still stops.
#[allow(clippy::too_many_arguments)]
fn cut_members(
    st: &mut ModelState,
    id: u64,
    component: u64,
    laid: &[Laid],
    fixing: Fixing,
    d0: f64,
    member_d0: Option<f64>,
    tap: Option<&ScrewThread>,
    pilot: Option<f64>,
    warning: &mut Option<String>,
) -> Result<()> {
    use solidcraft_kernel::KernelError;
    // A failure a bolt's member is kept whole for: any but a stopped job's.
    let stopped = || {
        solidcraft_kernel::stop_token().is_some_and(|token| token.is_cancelled())
            || solidcraft_kernel::watch::cancelled()
            || crate::progress::cancelled()
    };
    let bolt = fixing == Fixing::Bolt;
    let kept_whole = |e: &KernelError| bolt && !matches!(e, KernelError::Stopped(_)) && !stopped();
    let r = match (fixing, tap) {
        (Fixing::PlugWeld, _) => return Ok(()),
        (Fixing::Setscrew, Some(t)) => t.tap_drill().map_err(DocError::Invalid)? / 2.0,
        (Fixing::Setscrew, None) => return Err(invalid("a setscrew joint plate needs a thread, such as M12")),
        (Fixing::WoodScrew, _) => pilot.ok_or_else(|| invalid("a wood screw joint plate needs a pilot diameter"))? / 2.0,
        _ => member_d0.unwrap_or(d0) / 2.0,
    };
    // Group holes across all joints by target member body (preserving first-seen member order) so
    // a member shared by several joints is cut in batched boolean groups instead of one boolean per hole.
    let mut by_member: Vec<(usize, Vec<(usize, usize, &recipe::HoleCut)>)> = Vec::new();
    let mut member_slot: BTreeMap<usize, usize> = BTreeMap::new();
    for (j, joint) in laid.iter().enumerate() {
        for (i, m) in joint.members.iter().enumerate() {
            let holes: Vec<&recipe::HoleCut> = joint.layout.holes.iter().filter(|h| h.member == i).collect();
            if holes.is_empty() {
                continue;
            }
            let Some(at) = st.bodies.iter().position(|b| b.feature == m.feature.0 && b.frame_member_line.as_deref() == Some(m.line.as_str())) else {
                return Err(invalid(format!("joint plate: member {} is gone", m.line)));
            };
            let idx = match member_slot.get(&at).copied() {
                Some(idx) => idx,
                None => {
                    let idx = by_member.len();
                    member_slot.insert(at, idx);
                    by_member.push((at, Vec::new()));
                    idx
                }
            };
            if let Some((_, list)) = by_member.get_mut(idx) {
                for (k, h) in holes.into_iter().enumerate() {
                    list.push((j, k, h));
                }
            }
        }
    }

    for (at, holes) in by_member {
        let Some(mb) = st.bodies.get(at) else {
            return Err(invalid("joint plate: member body is gone"));
        };
        let name = mb.name.clone();
        let original = mb.traced();
        let what = format!("a hole through `{name}`");
        // A hole through the far wall must find it there: on a member cut on a slant the far
        // wall can be gone under the hole while the near wall's cut still adds faces. A point on
        // the bore half way through the far wall, before the cut, is in the wall.
        let mut far = Vec::new();
        for &(_, _, h) in holes.iter().filter(|(_, _, h)| fixing == Fixing::Bolt || h.far_plate.is_some()) {
            far.push(solidcraft_feature_frames::frames_route::joint_plate_bore_point(h, r, h.far_wall).map_err(geometry_error)?);
        }
        if !far.is_empty() {
            let missed = match original.body.classify_points(&far) {
                Ok(classes) => classes.len() != far.len() || classes.iter().any(|c| !matches!(c, solidcraft_kernel::PointClass::Inside)),
                // Not known: the cut below drills what it finds.
                Err(e) if kept_whole(&e) => false,
                Err(e) => return Err(member_cut_error(&what, e)),
            };
            if missed {
                let note = format!("a hole misses the far wall of `{name}`: check where the member lies under the plate");
                if !bolt {
                    return Err(invalid(note));
                }
                crate::eval::append_warning(warning, note);
            }
        }
        let mut tools: Vec<Traced> = Vec::with_capacity(holes.len());
        let mut probes: Vec<Vec3> = Vec::with_capacity(holes.len());
        for &(j, k, h) in &holes {
            // A bolt passes both walls (on timber, near_wall and far_wall are both the whole
            // bar); so does a rivet or setscrew with a plate on each side, each plate fastened
            // into the wall under it. A wood screw's pilots run from each plate's outer face
            // (through the plate's and any packer's wider hole) to the pilot's end in the
            // timber, so no tool face lies on the timber's.
            let to = match (fixing, h.far_plate) {
                (_, Some(far)) => far.1,
                (Fixing::Bolt, None) => h.far_wall.1,
                _ => h.near_wall.1,
            };
            let ranges: Vec<(f64, f64, f64)> = match fixing {
                Fixing::WoodScrew => {
                    let near = h.pilot.map(|p| (h.plate.0, p.1, 0.5 * (p.0 + p.1)));
                    // The kernel gives a far pilot only with a far plate, which it runs out
                    // through; one without would end on the timber's face.
                    let far = match (h.far_pilot, h.far_plate) {
                        (Some(p), Some(f)) => Some((p.0, f.1, 0.5 * (p.0 + p.1))),
                        (Some(_), None) => return Err(invalid(format!("{what}: a far pilot without a far plate"))),
                        (None, _) => None,
                    };
                    near.into_iter().chain(far).collect()
                }
                _ => vec![(h.plate.0, to, 0.5 * (h.near_wall.0 + h.near_wall.1))],
            };
            if ranges.is_empty() {
                return Err(invalid(format!("{what}: a wood screw's hole has no pilot")));
            }
            let plane = Plane::from_normal(h.origin, h.dir).ok_or_else(|| invalid(format!("{what}: its axis is degenerate")))?;
            for (p, (from, to, probe_d)) in ranges.into_iter().enumerate() {
                let disc = Region2 { outer: Loop2::circle_from(Vec2::ZERO, r, 0.0), holes: Vec::new() };
                let mut made = solidcraft_kernel::extrude(&plane, &[disc], from, to).map_err(|e| member_cut_error(&what, e))?;
                let tool = made.pop().filter(|_| made.is_empty()).ok_or_else(|| invalid(format!("{what}: its tool isn't one solid")))?;
                let tool_name = if p == 0 { format!("joint {j} hole {k}") } else { format!("joint {j} hole {k} far pilot") };
                tools.push(crate::lineage::part_tool(tool, &tool_name));
                probes.push(ray_point(h.origin, h.dir, probe_d));
            }
        }

        // Fast path: when every hole's wall midpoint is strictly inside the member solid, batch
        // disjoint tools via `eval::clear_tools_as_one` instead of one boolean per hole. Any
        // hole whose probe is not strictly inside (or any compound cut failure) falls back to the
        // per-hole loop so miss detection and edge-clip behaviour are preserved identically.
        let all_inside =
            tools.len() > 1
                && original.body.classify_points(&probes).ok().is_some_and(|classes| {
                    classes.len() == probes.len() && classes.iter().all(|c| matches!(c, solidcraft_kernel::PointClass::Inside))
                });
        let batched_piece = if all_inside {
            crate::eval::clear_tools_as_one(tools.clone()).ok().and_then(|groups| {
                let mut piece = original.clone();
                for group in groups {
                    let faces = piece.body.face_count();
                    match solidcraft_kernel::boolean(&piece.body, &group.body, solidcraft_kernel::BoolOp::Cut) {
                        Ok(Some(cut)) if cut.face_count() > faces => piece = Traced::step(cut, &[&piece, &group]),
                        _ => return None,
                    }
                }
                Some(piece)
            })
        } else {
            None
        };
        let (mut empty, mut uncut) = (0usize, 0usize);
        let piece = match batched_piece {
            Some(piece) => piece,
            None => {
                let mut piece = original;
                for tool in tools {
                    let faces = piece.body.face_count();
                    piece = match solidcraft_kernel::boolean(&piece.body, &tool.body, solidcraft_kernel::BoolOp::Cut) {
                        Ok(Some(cut)) if cut.face_count() > faces => Traced::step(cut, &[&piece, &tool]),
                        Ok(_) if bolt => {
                            empty = empty.saturating_add(1);
                            piece
                        }
                        Ok(_) => return Err(invalid(format!("a hole misses the wall of `{name}`: check where the member lies under the plate"))),
                        Err(e) if kept_whole(&e) => {
                            uncut = uncut.saturating_add(1);
                            piece
                        }
                        Err(e) => return Err(member_cut_error(&what, e)),
                    };
                }
                piece
            }
        };
        for (n, why) in [(empty, "found no wall to drill"), (uncut, "couldn't be drilled")] {
            if n > 0 {
                let s = if n == 1 { "" } else { "s" };
                let note = format!("{n} hole{s} {why} in `{name}`: check where the member lies under the plate");
                crate::eval::append_warning(warning, note);
            }
        }
        if let Some(slot) = st.bodies.get_mut(at) {
            let line = slot.frame_member_line.clone();
            *slot = slot.remade(piece);
            slot.frame_member_line = line;
        }
        if let Some(t) = tap {
            let what = format!("the thread in `{name}`");
            for &(_, _, h) in &holes {
                for wall in std::iter::once(h.near_wall).chain(h.far_plate.map(|_| h.far_wall)) {
                    let at = solidcraft_feature_frames::frames_route::joint_plate_bore_point(h, r, wall).map_err(geometry_error)?;
                    crate::eval::tapped_thread_at(st, id, component, at, &t.designation).map_err(|e| match e {
                        DocError::Kernel(e) => member_cut_error(&what, e),
                        DocError::Invalid(m) => invalid(format!("{what}: {m}")),
                        e => e,
                    })?;
                }
            }
        }
    }
    Ok(())
}

/// The members of `joint` by feature and line, sorted: which joint it is, whatever order its
/// members are listed in. A joint plate has no two joints with the same members.
pub fn member_set(joint: &Joint) -> Vec<(u64, String)> {
    let mut set: Vec<(u64, String)> = joint.members.iter().map(|m| (m.member.feature.0, m.member.line.clone())).collect();
    set.sort();
    set
}

/// The stored body names `names` of a joint plate with joints `before`, moved to the slots of the
/// same bodies with joints `after` ([`JOINT_SLOTS`]): a joint kept (the same members, in any
/// order) keeps its plates' names and each member's packers', a new joint or member has none.
/// Also the names left behind (removed joints' and members'), not empty.
pub fn names_for_joints(before: &[Joint], after: &[Joint], names: &[String]) -> (Vec<String>, Vec<String>) {
    let name = |k: usize| names.get(k).cloned().unwrap_or_default();
    let mut moved = Vec::new();
    let mut taken = std::collections::BTreeSet::new();
    for (j, joint) in after.iter().enumerate() {
        let Some(old) = before.iter().position(|b| member_set(b) == member_set(joint)) else { continue };
        let (from, to) = (old.saturating_mul(JOINT_SLOTS), j.saturating_mul(JOINT_SLOTS));
        let mut pairs = vec![(0, 0), (1, 1)];
        for (m, member) in joint.members.iter().enumerate() {
            let Some(o) = before.get(old).and_then(|b| b.members.iter().position(|x| x.member == member.member)) else { continue };
            for (far, piece) in [false, true].into_iter().flat_map(|far| (0..PACKER_PIECES).map(move |p| (far, p))) {
                if let (Some(a), Some(b)) = (packer_slot(far, o, piece), packer_slot(far, m, piece)) {
                    pairs.push((a, b));
                }
            }
        }
        for (a, b) in pairs {
            let (a, b) = (from.saturating_add(a), to.saturating_add(b));
            if !name(a).is_empty() {
                moved.push((b, name(a)));
                taken.insert(a);
            }
        }
    }
    let mut out = vec![String::new(); moved.iter().map(|(k, _)| k.saturating_add(1)).max().unwrap_or(0)];
    for (k, n) in moved {
        if let Some(slot) = out.get_mut(k) {
            *slot = n;
        }
    }
    let removed = names.iter().enumerate().filter(|(k, n)| !n.is_empty() && !taken.contains(k)).map(|(_, n)| n.clone()).collect();
    (out, removed)
}

/// A member the hole lines miss, or the plate leaves no room on, is held by nothing there: one
/// text for each such member of `joint`, short of a fitted count or not (timber says so
/// with its own check).
fn bare_texts(joint: &Laid) -> Vec<String> {
    if joint.timber {
        return Vec::new();
    }
    let line = |i: usize| joint.members.get(i).map_or("?", |m| m.line.as_str());
    joint.layout.bare.iter().map(|&i| format!(
        "No holes fit on {}: the hole lines miss its face or the plate leaves no room; give it a longer reach (or fit the reach to the holes), or a smaller gauge, edge distance or end clearance",
        line(i)
    )).collect()
}

/// A member with no hole is an Error under a rule set's Enforce, which refuses the plate as a
/// broken limit does, else a Warn.
fn bare_level(kind: &FeatureKind) -> Level {
    match kind {
        FeatureKind::FrameJointPlate { rules: Some(r), .. } if r.mode == Mode::Enforce => Level::Error,
        _ => Level::Warn,
    }
}

/// [`checks_for`] of feature `f`.
pub fn checks(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &ModelState) -> Result<Vec<Check>> {
    checks_for(doc, vals, &f.kind, f.component, st)
}

/// The bevel tools feature `f`'s plates are cut with, read from the state `st` before it.
#[cfg(test)]
pub(crate) fn bevel_tools(doc: &Document, f: &Feature, st: &ModelState) -> Result<Vec<recipe::BevelTool>> {
    let (laid, ..) = laid_out(doc, &doc.evaluation_values(), &f.kind, f.component, st)?;
    Ok(laid.into_iter().flat_map(|j| j.layout.bevels.into_iter().map(|(_, t)| t)).collect())
}

/// Assembles a Joint Plate's complete check list from its rule checks, weld checks and laid-out
/// joints so [`evaluate`] and [`checks_for`] always agree.
fn assemble_checks(
    kind: &FeatureKind,
    laid: &[Laid],
    settings: &recipe::Settings,
    member_hole: Option<f64>,
    mut rules: Vec<Check>,
    welds: Vec<Check>,
) -> Vec<Check> {
    let fit = match kind {
        FeatureKind::FrameJointPlate { fit_holes, .. } => fit_holes.unwrap_or(0),
        _ => 0,
    };
    rules.extend(welds);
    let warn = |text: String| Check::new(Level::Warn, text);
    if let (Some(h), Some(md)) = (&settings.holes, member_hole)
        && md < h.d0 - 1e-9
    {
        rules.push(warn(member_hole_smaller_warning(md, h.d0)));
    }
    for joint in laid {
        let line = |i: usize| joint.members.get(i).map_or("?", |m| m.line.as_str());
        for note in &joint.layout.notes {
            rules.push(warn(match note {
                recipe::Note::ArcRefused => "Arc refused: the corners don't sit on one circle; straight edges used".into(),
                recipe::Note::CutbackLimited => "Corner cut-back limited by a short edge".into(),
            }));
        }
        // A member with no hole at all has its own text, below.
        for &i in joint.layout.short.iter().filter(|i| !joint.layout.bare.contains(i)) {
            rules.push(warn(format!("Can't fit {fit} holes on {} within {MAX_REACH} mm", line(i))));
        }
        let level = bare_level(kind);
        rules.extend(bare_texts(joint).into_iter().map(|text| Check::new(level, text)));
        let layout = &joint.layout;
        for (far, slabs, thin) in [(false, &layout.packers, &layout.thin), (true, &layout.far_packers, &layout.far_thin)] {
            let at = |i: usize| if far { format!("over the far plate at {}", line(i)) } else { format!("under {}", line(i)) };
            let info = |text: String| Check::new(Level::Info, text);
            // A member's slabs come together: one line for them.
            let mut last = None;
            for (i, slab) in slabs {
                if last.replace(*i) != Some(*i) {
                    rules.push(info(format!("Packer {} mm {}", crate::frame::short(slab.to - slab.from), at(*i))));
                }
            }
            for &(i, gap) in thin {
                rules.push(info(format!("Gap {} mm {}: no packer", crate::frame::short(gap), at(i))));
            }
        }
    }
    rules
}

/// What joint plate `kind` in `component` would be, without building anything: its rule set's
/// checks (the welds' toe and finish without one), then what the layout changed or couldn't do, the packers it adds
/// (one line a member and side) and the gaps too thin for one, joint by joint.
pub fn checks_for(doc: &Document, vals: &BTreeMap<String, Value>, kind: &FeatureKind, component: u64, st: &ModelState) -> Result<Vec<Check>> {
    let (laid, settings, weld, _, member_hole) = laid_out(doc, vals, kind, component, st)?;
    let (fixing, _) = fixing_of(kind)?;
    let rules = rule_checks(kind, &laid, &settings, &weld, fixing)?;
    let welds = weld_checks(kind, &laid, &settings, &weld)?;
    Ok(assemble_checks(kind, &laid, &settings, member_hole, rules, welds))
}

/// A rule set's name, as checks and refusals give it.
pub fn set_name(set: Set) -> &'static str {
    match set {
        Set::None => "None",
        Set::Eurocode => "Eurocode",
        Set::Aisc => "AISC",
        Set::As => "AS",
        Set::Timber => "Timber",
    }
}

/// The company set's name, else the built-in set's.
fn rules_name(s: &joint_rules::Snapshot) -> &str {
    s.company.as_ref().map_or(set_name(s.set), |c| c.name.as_str())
}

/// The rule set's checks of joint plate `kind`, laid out as `laid` with `settings` and held by
/// `fixing`; without a rule set only the welds' toe and finish ([`finish_checks`]). With one, a bolt,
/// bolt grade or steel the set doesn't take fails,
/// naming it and the set. First an Info naming the set, then a company set's restrictions, then
/// each limit (tightened by the company set's factors), `Ok` when met and, when broken, an `Error`
/// under Enforce or a `Warn` under Warn only; an unconfirmed limit is an Info either way. Each
/// text uses the set's basis (d₀ or d) and names a tabulated edge distance's table and an AS
/// edge's cutting. Arithmetic on the stored dimensions; t is the thinner of the plate and the
/// thinnest tube wall (spec §11). A rivet's hole is typed, so it isn't held to a bolt's; a plug
/// weld has no limits; a setscrew's thread engagement is checked where Table 5.10 has a confirmed
/// value. A rule the set has no value for is one Info (ruling 8). Then P3's top edge chamfer and
/// the weld rules ([`weld_rule_checks`]).
///
/// Under Timber (EN 1995-1-1), after the company set's restrictions: a screw's plate hole against
/// ISO 273 medium and its pilot 0.7 d, a bolt's hole d + 1 as an Info (10.4.3, ?); then member by
/// member, each check naming the member and its rule family, the pitch a₁ and opposite lines'
/// gauge a₂ (the nail rules' × the plate's factor), the end clearance a₃ by the member's loaded
/// tick, the side distance a₄ the band keeps, and a plywood plate's edge distance by the tick;
/// then an Info that a steel plate's edges have no EN 1995-1-1 rule (ruling 6), and one for
/// staggered lines (ruling 9). Bolt grades and steels aren't checked under Timber.
fn rule_checks(kind: &FeatureKind, laid: &[Laid], settings: &recipe::Settings, weld: &WeldSizes, fixing: Fixing) -> Result<Vec<Check>> {
    let FeatureKind::FrameJointPlate { rules: Some(rules), .. } = kind else {
        let mut out = Vec::new();
        finish_checks(&mut out, weld, laid, settings);
        return Ok(out);
    };
    // The stored snapshot, its company set too, was validated when the plate was laid out
    // (`Snapshot::validate`).
    let s = &rules.snapshot;
    let set = set_name(s.set);
    // Only bolts and setscrews have a bolt size.
    let bolt_row = match (fixing, s.bolt(&rules.bolt)) {
        (Fixing::Rivet | Fixing::PlugWeld, _) => None,
        (_, Some(b)) => Some(b),
        (_, None) => {
            // A hostile name is shown cut short.
            let shown: String = rules.bolt.chars().take(joint_rules::MAX_BOLT_NAME_CHARS).collect();
            // A hand-edited empty table never reads as "takes " and nothing.
            let takes = if s.bolts.is_empty() { "no bolts".to_string() } else { s.bolt_list() };
            return Err(invalid(format!("unknown bolt `{shown}`: the {set} rule set takes {takes}")));
        }
    };
    // A hand-edited grade or steel from another set is refused, naming both sets; Timber checks
    // neither.
    for (what, name, of) in [("bolt grade", rules.bolt_grade.name(), rules.bolt_grade.set()), ("steel", rules.steel.name(), rules.steel.set())] {
        if of != s.set && s.timber.is_none() {
            return Err(invalid(format!("{what} {name} belongs to the {} rule set, not {set}", set_name(of))));
        }
    }
    let d = bolt_row.map(|b| b.d);
    let walls = laid.iter().flat_map(|j| j.walls.iter().copied());
    let thinnest_wall = walls.clone().fold(f64::INFINITY, f64::min);
    let t = walls.clone().fold(settings.thickness, f64::min);
    // Every part is punched: the thickest is the one the limit holds to.
    let thickest = walls.fold(settings.thickness, f64::max);
    if !(t.is_finite() && t > 0.0 && thickest.is_finite()) {
        return Err(invalid("a joint plate's thickness and its members' walls must be finite and positive"));
    }
    let mm = crate::frame::short;
    let broken = match rules.mode {
        Mode::Enforce => Level::Error,
        Mode::Warn => Level::Warn,
    };
    let draft = if s.draft { " (draft: not yet signed off against the standards)" } else { "" };
    let mut out = vec![Check {
        level: Level::Info,
        text: format!("{} rules, {}{draft}", rules_name(s), s.edition),
        clause: None,
        edition: Some(s.edition.clone()),
        confidence: None,
    }];
    // The company set's restrictions: each cites the set by name, with no edition.
    if let Some(c) = &s.company {
        let rule = |level, text| Check { level, text, clause: Some(c.name.clone()), edition: None, confidence: Some(Confidence::Checked) };
        let t = settings.thickness;
        if !c.thicknesses.is_empty() {
            out.push(if s.thickness_allowed(t) {
                rule(Level::Ok, format!("plate thickness {} mm is one of {}'s thicknesses", mm(t), c.name))
            } else {
                let list: Vec<String> = c.thicknesses.iter().map(|&x| mm(x)).collect();
                rule(broken, format!("plate thickness {} mm isn't one of {}'s thicknesses ({} mm); pick one of them", mm(t), c.name, list.join(", ")))
            });
        }
        if settings.holes.is_some() {
            let bolt = &rules.bolt;
            if d.is_some() && !c.bolts.is_empty() {
                out.push(if s.bolt_allowed(bolt) {
                    rule(Level::Ok, format!("bolt {bolt} is one of {}'s bolt sizes", c.name))
                } else {
                    rule(broken, format!("bolt {bolt} isn't one of {}'s bolt sizes ({}); pick one of them", c.name, c.bolts.join(", ")))
                });
            }
            if rules.holes == HoleMaking::Punched && !c.punching {
                out.push(rule(broken, format!("punched holes: {} doesn't allow punching; drill the holes", c.name)));
            }
        }
    }
    // The hole is the bolt's normal round hole: an edit of the stored hole doesn't loosen the
    // limits below.
    match (&settings.holes, d) {
        (Some(h), _) if fixing == Fixing::Rivet => {
            out.push(Check::new(Level::Info, format!("rivet hole {} mm: from the rivet maker's data, not checked", mm(h.d0))));
        }
        (Some(_), _) if fixing == Fixing::PlugWeld => out.push(Check::new(Level::Info, "no rule-set limits for plug welds")),
        _ => {}
    }
    if let (Some(h), Some(b)) = (&settings.holes, bolt_row) {
        let (l, hole, bolt) = (&b.hole, b.hole.value, &rules.bolt);
        let same = (h.d0 - hole).abs() <= 1e-9;
        match &s.timber {
            None if same => out.push(Check::rule(Level::Ok, format!("hole {} mm = {bolt} + {} mm", mm(h.d0), mm(hole - b.d)), l)),
            None => {
                let text = format!("hole {} mm isn't {bolt}'s normal round hole {} mm ({}); make it {} mm", mm(h.d0), mm(hole), l.clause, mm(hole));
                out.push(Check::rule(broken, text, l));
            }
            // A screw's plate hole is ISO 273's, and its pilot the set's factor × d, as laid out.
            Some(t) if fixing == Fixing::WoodScrew => {
                out.push(if same {
                    Check::rule(Level::Ok, format!("hole {} mm = {}'s ISO 273 medium clearance", mm(h.d0), bolt), l)
                } else {
                    let text = format!("hole {} mm isn't {bolt}'s ISO 273 medium clearance {} mm; make it {} mm", mm(h.d0), mm(hole), mm(hole));
                    Check::rule(broken, text, l)
                });
                let pilot = t.pilot.value * b.d;
                out.push(Check::rule(Level::Ok, format!("pilot {} mm = {} d for {bolt}", mm(pilot), mm(t.pilot.value)), &t.pilot));
            }
            // A hole no wider than the bolt makes a bore it can't pass (Paul, 2026-12-21).
            Some(_) if h.d0 <= b.d + 1e-9 => {
                let text = format!("hole {} mm is no wider than {bolt} (d {} mm): the bolt can't pass; make it {} mm", mm(h.d0), mm(b.d), mm(hole));
                out.push(Check::rule(broken, text, l));
            }
            // Ruling 8: d + 1 (10.4.3) has no public source, so it is never passed or failed.
            Some(_) => {
                let text = format!("hole {} mm, {bolt}: d + 1 mm = {} mm ({}, unconfirmed: check by hand)", mm(h.d0), mm(hole), l.clause);
                out.push(Check::rule(Level::Info, text, l));
            }
        }
    }
    // Notes pushed while `check` holds `out`, put after the limits.
    let mut notes = Vec::new();
    // `what` `v` mm against `bound` (its text, such as "1.2 d₀ = 26.4 mm") at least or at most
    // `limit` mm, `l` tightened by the company set's `factor`: met, or broken with the fix. A
    // tightened limit's clause is "<clause> × <factor>, <company>" (plan Ruling 6). An
    // unconfirmed limit is never passed or failed: an Info saying so.
    let mut check = |what: &str, v: f64, at_least: bool, limit: f64, bound: String, l: &Limit, factor: f64, fix: Option<&str>| {
        // A value typed as the limit itself passes, whatever the last bit of its product.
        let met = if at_least { v >= limit - 1e-9 } else { v <= limit + 1e-9 };
        let (sign, word, least) = if at_least { ("≥", "under", "least") } else { ("≤", "over", "most") };
        let cite = match &s.company {
            Some(c) if factor > 1.0 => format!("{} × {}, {}", l.clause, mm(factor), c.name),
            _ => l.clause.clone(),
        };
        let mut c = if l.confidence == Confidence::Unconfirmed {
            let text = if met { format!("{what} {} mm {sign} {bound}", mm(v)) } else { format!("{what} {} mm is {word} {bound}", mm(v)) };
            Check::rule(Level::Info, format!("{text} ({cite}, unconfirmed: check by hand)"), l)
        } else if met {
            Check::rule(Level::Ok, format!("{what} {} mm {sign} {bound}", mm(v)), l)
        } else {
            let fix = fix.map_or_else(|| format!("make it at {least} {} mm", mm(limit)), String::from);
            Check::rule(broken, format!("{what} {} mm is {word} {bound} ({cite}); {fix}", mm(v)), l)
        };
        c.clause = Some(cite);
        out.push(c);
    };
    // The set's basis (rule 3): "d₀" (Eurocode) or "d" (AISC, AS); factors are shown to 0.01
    // (AISC's 2⅔ as 2.67).
    let sym = match s.basis {
        Basis::D0 => "d₀",
        Basis::D => "d",
    };
    let fx = |f: f64| mm((f * 100.0).round() / 100.0);
    let times = |factor: f64| if factor > 1.0 { format!(" × {}", mm(factor)) } else { String::new() };
    let basis_bound = |l: &Limit, factor: f64, limit: f64| format!("{} {sym}{} = {} mm", fx(l.value), times(factor), mm(limit));
    // A least limit that isn't a whole 0.01 mm (2⅔ d = 53.333…) is held at it rounded up to
    // 0.1 mm, as the presets store it (rulings 3 and 4): the text gives a value to type.
    let least = joint_rules::least_to_type;
    let (ef, pf) = (s.edge_factor(), s.pitch_factor());
    if let Some(t) = &s.timber {
        if let (Some(h), Some(b)) = (&settings.holes, bolt_row)
            && let Some(m) = s.timber_mins(b, rules.plate)
        {
            let family = match m.family {
                Family::Nail => format!("nail rules, d ≤ {}", mm(t.nail_max_d.value)),
                Family::Bolt => "bolt rules".to_string(),
            };
            // "0.7 × 5 d × 1.1 = 23.1 mm": the plate's factor (nail rules), the rule, the company
            // set's factor.
            let plate = m.plate_factor.map_or_else(String::new, |l| format!("{} × ", fx(l.value)));
            let spaced = |l: &Limit, limit: f64| format!("{plate}{} d{} = {} mm", fx(l.value), times(pf), mm(limit));
            let edged = |l: &Limit, limit: f64| format!("{} d{} = {} mm", fx(l.value), times(ef), mm(limit));
            let offset = match h.lines {
                recipe::Lines::One => 0.0,
                recipe::Lines::Two { gauge, .. } => gauge / 2.0,
            };
            for joint in laid {
                for (i, member) in joint.members.iter().enumerate() {
                    let name = &member.line;
                    let loaded = joint.loaded.get(i).copied().unwrap_or(true);
                    let end = if loaded { "loaded end" } else { "unloaded end" };
                    let (of, of_end) = (format!("member {name} ({family})"), format!("member {name} ({family}, {end})"));
                    let min = least(m.pitch);
                    check(&format!("{of}: pitch"), h.pitch, true, min, spaced(&m.rules.a1, min), &m.rules.a1, pf, None);
                    // A member running through the joint carries the others' force across its grain:
                    // a₂ and a₄ there take α = 90° (Paul, 2026-12-21).
                    let through = joint.through.get(i).copied().unwrap_or(false);
                    let across = if through { " across the grain" } else { "" };
                    if let recipe::Lines::Two { gauge, staggered: false } = h.lines {
                        let (l, min) = if through { (&m.rules.a2_through, least(m.gauge_through)) } else { (&m.rules.a2, least(m.gauge)) };
                        check(&format!("{of}: gauge{across}"), gauge, true, min, spaced(l, min), l, pf, None);
                    }
                    // a₃ holds at a member's end: one running through the joint has none here.
                    if !through {
                        let (l, min) = (if loaded { &m.rules.end_loaded } else { &m.rules.end_unloaded }, least(m.end(loaded)));
                        let bound = if loaded && m.family == Family::Bolt {
                            format!("max({} d, {} mm){} = {} mm", fx(l.value), mm(t.bolt_end_floor.value), times(ef), mm(min))
                        } else {
                            edged(l, min)
                        };
                        check(&format!("{of_end}: end clearance"), h.end_clear, true, min, bound, l, ef, None);
                    }
                    // The band keeps the holes a₄ in from the sides: lines nearer the sides get no
                    // holes on this member.
                    if let Some(&width) = joint.widths.get(i) {
                        let (l, min) = if through { (m.side_through_rule, least(m.side_through)) } else { (&m.rules.side, least(m.side)) };
                        let fix = match h.lines {
                            recipe::Lines::One => "no holes fit on it: use a wider member or a smaller fastener".to_string(),
                            recipe::Lines::Two { .. } => {
                                format!("no holes fit on it: make the gauge at most {} mm, or use one line", mm((width - 2.0 * min).max(0.0)))
                            }
                        };
                        check(&format!("{of}: side distance{across}"), width / 2.0 - offset, true, min, edged(l, min), l, ef, Some(&fix));
                    }
                    if let Some([at_loaded, at_unloaded]) = m.plywood_edge {
                        let (l, min) =
                            if loaded { (&t.plywood_edge_loaded, least(at_loaded)) } else { (&t.plywood_edge_unloaded, least(at_unloaded)) };
                        check(&format!("{of_end}: plywood plate edge distance"), h.edge, true, min, edged(l, min), l, ef, None);
                    }
                }
            }
            if rules.plate == PlateMaterial::Steel {
                notes.push(Check::new(Level::Info, "steel plate edge distances: EN 1995-1-1 gives no rule for them; check them by hand"));
            } else if m.plywood_edge.is_none() {
                // 8.3.1.3's plywood edges are for the nail rules.
                notes.push(Check::new(
                    Level::Info,
                    "plywood plate edge distances: EN 1995-1-1 gives no rule for them under the bolt rules; check them by hand",
                ));
            }
            if let recipe::Lines::Two { staggered: true, .. } = h.lines {
                notes.push(Check::new(
                    Level::Info,
                    "staggered lines: EN 1995-1-1 gives no staggered spacing here; check the gauge and the hole spacing by hand",
                ));
            }
        }
        out.extend(notes);
        return Ok(out);
    }
    // The steel limits, which a steel set's stored snapshot has (`laid_out` validated it).
    let (Some(edge_min_l), Some(end_min_l), Some(pitch_min_l), Some(gauge_min_l), Some(pair_l), Some(edge_max_l)) =
        (&s.edge_min, &s.end_min, &s.pitch_min, &s.gauge_min, &s.stagger_pair, &s.edge_max_factor)
    else {
        return Err(invalid(format!("the {set} rule set's stored limits are incomplete")));
    };
    // A plug weld has no bolt spacing limits; punching holds for any hole in the plate.
    if let Some(h) = settings.holes.as_ref().filter(|_| fixing != Fixing::PlugWeld) {
        // An edited hole smaller than the bolt's normal one doesn't lower the limits; a rivet's
        // typed hole is its own.
        let d0 = bolt_row.map_or(h.d0, |b| h.d0.max(b.hole.value));
        // A rivet's typed hole has no bolt row: its limits take its hole as d (and d₀), with no
        // tabulated edge distance.
        let (d, table) = bolt_row.map_or((d0, None), |b| (b.d, b.edge.as_ref()));
        // The edge or end rule's bound: a tabulated distance ("Table J3.4M's 26 mm for M20"), or
        // factor × basis, naming the edge cutting where the set has a factor per cut. A tabulated
        // distance held at another value (tightened, or rounded up to 0.1 mm: 7/8 in's 28.575 mm
        // → 28.6 mm) shows the value checked.
        let edge_bound = |l: &Limit, limit: f64| {
            if table.is_some() {
                let name = l.clause.strip_prefix(&format!("{} ", l.edition)).unwrap_or(&l.clause);
                let tightened = if ef > 1.0 {
                    format!(" × {} = {} mm", mm(ef), mm(limit))
                } else if (limit - l.value).abs() > 1e-9 {
                    format!(" → {} mm", mm(limit))
                } else {
                    String::new()
                };
                format!("{name}'s {} mm for {}{tightened}", mm(l.value), rules.bolt)
            } else if s.edge_min_cut.is_some() {
                format!("{} for {}", basis_bound(l, ef, limit), cut_name(rules.edge_cut))
            } else {
                basis_bound(l, ef, limit)
            }
        };
        let (edge_min, l) = s.edge_rule(edge_min_l, table, d, d0, rules.edge_cut);
        let edge_min = least(edge_min);
        check("edge distance", h.edge, true, edge_min, edge_bound(l, edge_min), l, ef, None);
        if let Some(max) = s.edge_max(t, rules.exposed) {
            let add = s.edge_max_add.as_ref().map_or_else(String::new, |l| format!(" + {}", mm(l.value)));
            let rule = format!("{}t{add}", mm(edge_max_l.value));
            let rule = s.edge_max_cap.as_ref().map_or_else(|| rule.clone(), |c| format!("min({rule}, {})", mm(c.value)));
            let bound = format!("{rule} = {} mm for t = {} mm", mm(max), mm(t));
            check("edge distance", h.edge, false, max, bound, edge_max_l, 1.0, None);
        }
        let min = least(s.pitch_min(d, d0));
        check("pitch", h.pitch, true, min, basis_bound(pitch_min_l, pf, min), pitch_min_l, pf, None);
        if let Some((f, cap)) = s.pitch_max_limits(rules.steel) {
            let max = s.pitch_max(t, rules.steel);
            let bound = format!("min({}t, {}) = {} mm for t = {} mm", mm(f.value), mm(cap.value), mm(max), mm(t));
            check("pitch", h.pitch, false, max, bound, f, 1.0, None);
        }
        if let recipe::Lines::Two { gauge, staggered } = h.lines {
            if staggered {
                if let Some(l) = &s.stagger_gauge {
                    let min = least(s.gauge_min(d, d0, true));
                    check("gauge", gauge, true, min, basis_bound(l, pf, min), l, pf, None);
                }
                // The pair limit holds every pair: two holes of one line, a pitch apart, as well as
                // a diagonal pair of the two lines.
                let pair = solidcraft_feature_frames::frames_route::joint_plate_stagger_pair(gauge, h.pitch).min(h.pitch);
                let min = least(s.stagger_pair_min(d, d0));
                let fix = format!("make the gauge or the pitch larger, for at least {} mm", mm(min));
                check("staggered hole spacing", pair, true, min, basis_bound(pair_l, pf, min), pair_l, pf, Some(&fix));
            } else {
                let min = least(s.gauge_min(d, d0, false));
                check("gauge", gauge, true, min, basis_bound(gauge_min_l, pf, min), gauge_min_l, pf, None);
            }
        }
        // The end takes the edge rule under AISC and AS: its value and clause are the edge's,
        // its confidence the end rule's where that is the weaker.
        let (end_min, l) = s.edge_rule(end_min_l, table, d, d0, rules.edge_cut);
        let end_min = least(end_min);
        let confidence = if end_min_l.confidence == Confidence::Unconfirmed { Confidence::Unconfirmed } else { l.confidence };
        let l = Limit { confidence, ..l.clone() };
        check("end clearance", h.end_clear, true, end_min, edge_bound(&l, end_min), &l, ef, None);
    }
    if let Some(h) = &settings.holes
        && rules.holes == HoleMaking::Punched
    {
        let d0 = h.d0;
        match (&s.punch, s.set) {
            (Some(punch), _) => {
                let max = punch.value * d0;
                let bound = format!("{} d₀ = {} mm", fx(punch.value), mm(max));
                // A plug weld punches the plate only: the members aren't holed.
                let punched = if fixing == Fixing::PlugWeld { settings.thickness } else { thickest };
                check("punched holes: thickness", punched, false, max, bound, punch, 1.0, Some("drill the holes"));
                // The note is EN 1090-2's (ruling 12: execution classes are Eurocode only), of
                // bolted lap joints: not a rivet's or a plug weld's.
                if s.set == Set::Eurocode && d.is_some() && matches!(rules.bolt_grade, BoltGrade::G8_8 | BoltGrade::G10_9) {
                    let grade = if rules.bolt_grade == BoltGrade::G8_8 { "8.8" } else { "10.9" };
                    let exc = match rules.exc {
                        Exc::Exc1 => "EXC1",
                        Exc::Exc2 => "EXC2",
                        Exc::Exc3 => "EXC3",
                        Exc::Exc4 => "EXC4",
                    };
                    let text = format!(
                        "Punched holes not reamed don't suit fatigue loading, slip-resistant joints or lap joints with {grade} bolts ({exc})"
                    );
                    notes.push(Check::rule(Level::Info, text, punch));
                }
                if s.set == Set::Eurocode && matches!(rules.exc, Exc::Exc3 | Exc::Exc4) {
                    let exc = if rules.exc == Exc::Exc3 { "EXC3" } else { "EXC4" };
                    notes.push(Check {
                        level: Level::Info,
                        text: format!(
                            "{exc}: what EN 1090-2 6.6.3 asks of punched holes in this class (reaming) isn't confirmed here; check it by hand"
                        ),
                        clause: Some("EN 1090-2 6.6.3".into()),
                        edition: None,
                        confidence: Some(Confidence::Unconfirmed),
                    });
                }
            }
            // Ruling 8: AISC has no thickness limit (✓); AS/NZS 5131's isn't confirmed.
            (None, Set::Aisc) => notes.push(Check {
                level: Level::Info,
                text: "punched holes: no thickness limit (AISC 360-22 M2.5, RCSC 3.3)".into(),
                clause: Some("AISC 360-22 M2.5, RCSC 3.3".into()),
                edition: Some("AISC 360-22".into()),
                confidence: Some(Confidence::Checked),
            }),
            (None, Set::As) => notes.push(Check::unconfirmed("punched holes: AS/NZS 5131 6.7's limit isn't confirmed", Some("AS/NZS 5131 6.7"))),
            // Eurocode has a limit; no set, no checks.
            (None, Set::None | Set::Eurocode | Set::Timber) => {}
        }
    }
    // The tapped wall holds the setscrew's thread: Appendix A confirms Table 5.10 for 8.8 in S355
    // only; any other pair, and any set without a value (ruling 8), is left to the engineer,
    // never passed or failed.
    if let (Fixing::Setscrew, Some(d), Some(_)) = (fixing, d, &settings.holes) {
        match (&s.setscrew_engagement, rules.bolt_grade, rules.steel) {
            (Some(l), BoltGrade::G8_8, SteelGrade::S355) => {
                let min = l.value * d;
                let bound = format!("{} d = {} mm for 8.8 in S355", mm(l.value), mm(min));
                let fix = "use members with a thicker wall, or bolts through them";
                check("near wall", thinnest_wall, true, min, bound, l, 1.0, Some(fix));
            }
            (_, grade, steel) if s.set == Set::Eurocode => {
                let text = format!("no confirmed Table 5.10 value for {} in {}: check by hand", grade.name(), steel.name());
                notes.push(Check::new(Level::Info, text));
            }
            _ => notes.push(Check::unconfirmed(&format!("setscrew: no {set} value for the thread's engagement in the tapped wall"), None)),
        }
    }
    out.extend(notes);
    // P3 edges are rounded to a radius of at least 2 mm: the top edge chamfer stands for it.
    // Where the set gives no radius, one note (ruling 8).
    if rules.edge_grade == EdgeGrade::P3 && s.p3_radius.is_none() {
        match s.set {
            Set::Aisc => {
                out.push(Check::new(Level::Info, "edge grade P3: AISC leaves edges for coating to the specification; check the edge radius by hand"));
            }
            Set::As => out.push(Check::unconfirmed(
                "edge grade P3: AS/NZS 5131 9.8.4 takes P1–P3, but its edge radius isn't confirmed",
                Some("AS/NZS 5131 9.8.4"),
            )),
            // Eurocode has a radius; no set, no checks.
            Set::None | Set::Eurocode | Set::Timber => {}
        }
    } else if rules.edge_grade == EdgeGrade::P3 {
        let c = weld.top_chamfer;
        let (level, text) = if c >= P3_EDGE - 1e-9 {
            (Level::Ok, format!("top edge chamfer {} mm ≥ {} mm for edge grade P3", mm(c), mm(P3_EDGE)))
        } else {
            let e = mm(P3_EDGE);
            // The chamfer can't be more than a third of the plate.
            let plate = settings.thickness;
            let fix = if plate / 3.0 < P3_EDGE - 1e-9 {
                format!(
                    "the chamfer can't be more than a third of the plate's {} mm: it needs a plate at least {} mm thick",
                    mm(plate),
                    mm(3.0 * P3_EDGE)
                )
            } else {
                format!("make it at least {e} mm")
            };
            let text = format!(
                "top edge chamfer {} mm is under {e} mm for edge grade P3, edges rounded to a radius of at least {e} mm (ISO 8501-3 Table 1); {fix}",
                mm(c)
            );
            (broken, text)
        };
        out.push(Check { level, text, clause: Some("ISO 8501-3 Table 1".into()), edition: None, confidence: Some(Confidence::Checked) });
    }
    weld_rule_checks(&mut out, weld, joint_rules::weld_limits(s.set).as_ref(), s.set, laid, settings, broken);
    Ok(out)
}

/// How a plate's edges are cut, as the AS edge checks name it.
fn cut_name(cut: EdgeCut) -> &'static str {
    match cut {
        EdgeCut::Sheared => "sheared or hand flame-cut edges",
        EdgeCut::Machine => "machine flame-cut, sawn or planed edges",
        EdgeCut::Rolled => "rolled edges",
    }
}

/// ISO 8501-3 Table 1: grade P3's least edge radius, mm.
pub const P3_EDGE: f64 = 2.0;
/// The least fillet leg under every rule set, mm (the prototype's range); a plate thinner than
/// this takes its thickness ([`leg_floor`]).
pub const LEG_MIN: f64 = 2.0;
/// A member welded less than this (mm) has no weld: the prototype's test.
const NO_WELD: f64 = 1.0;

/// Why a plate on timber without hole lines is refused by the command, and checked: it is held by
/// nothing (ruling 3).
pub const TIMBER_NEEDS_HOLES: &str = "a timber joint plate needs hole lines: timber takes no welds";
/// The galvanizing checks' sources (Appendix A, "Sealing the lap"): the GAA's table, with UK
/// galvanizers' guidance on ISO 14713-2 as the second.
const GALVANIZING: &str = "GAA Design Manual T1, UK galvanizers on ISO 14713-2 (secondary)";
/// EN 1993-1-8's edition the flare clauses cite.
const EN_1993_EDITION: &str = "EN 1993-1-8:2005";
/// AISC 360's edition the flare clauses cite.
const AISC_EDITION: &str = "AISC 360-22";
/// AISC 360-22 J2.1a: a flare's radius under this (mm) makes it a reinforcing fillet only.
const FLARE_R_MIN: f64 = 10.0;

/// The least fillet leg on a plate `t` thick: [`LEG_MIN`], or `t` on a thinner plate, so the
/// set's default ([`default_leg`]) always meets it.
pub fn leg_floor(t: f64) -> f64 {
    LEG_MIN.min(t)
}

/// The fillet leg's hard limit under every rule set, with a square edge: [`leg_floor`] to the
/// plate's thickness `t`. An error naming its fix; none when met.
fn leg_limit(weld: &WeldSizes, t: f64) -> Option<Check> {
    if weld.prep != Prep::Square {
        return None;
    }
    let (z, mm) = (weld.leg(t), crate::frame::short);
    let text = if z >= leg_floor(t) - 1e-9 {
        if z <= t + 1e-9 {
            return None;
        }
        format!("fillet leg {} mm is over the plate's thickness {} mm; make it at most {} mm", mm(z), mm(t), mm(t))
    } else if t < LEG_MIN {
        // As the command refuses it.
        format!("fillet leg {} mm must be the plate's thickness {} mm on a plate under {} mm thick; make it {} mm", mm(z), mm(t), mm(LEG_MIN), mm(t))
    } else {
        format!("fillet leg {} mm is under {} mm; make it at least {} mm", mm(z), mm(LEG_MIN), mm(LEG_MIN))
    };
    Some(Check::new(Level::Error, text))
}

/// Whether overhang run `r` of a joint laid out as `layout` lies on a packed member.
fn packed(layout: &recipe::Layout, r: &recipe::Run) -> bool {
    let packers = if r.plate == 0 { &layout.packers } else { &layout.far_packers };
    r.member.is_some_and(|m| packers.iter().any(|(i, _)| *i == m))
}

/// What one member of a joint is welded with, over all its plates.
#[derive(Clone, Copy, Default)]
struct MemberWelds {
    /// Length along the plates' edges, mm.
    edge: f64,
    /// Length welded under the overhang, mm: flares and fillets to packers.
    overhang: f64,
    /// Of that, the flares (on an unpacked member), mm.
    flare: f64,
    /// An overhang run left unwelded (`overhang: none` on an unpacked member): the lap is open.
    open: bool,
}

/// Each member's welds of a joint laid out as `layout` with `weld`, in member order (ruling 10:
/// a lap is sealed when every overhang run is welded or lies on a packed member).
fn member_welds(layout: &recipe::Layout, weld: &WeldSizes) -> Vec<MemberWelds> {
    // The edge runs are the same on each plate.
    let plates = layout.plates.len() as f64;
    let mut out: Vec<MemberWelds> = layout.edge_per_member.iter().map(|e| MemberWelds { edge: e * plates, ..MemberWelds::default() }).collect();
    for r in &layout.overhangs {
        let packed = packed(layout, r);
        let Some(m) = r.member.and_then(|m| out.get_mut(m)) else { continue };
        match (packed, weld.overhang) {
            (true, _) => m.overhang += r.length,
            (false, Overhang::Flare) => {
                m.overhang += r.length;
                m.flare += r.length;
            }
            (false, Overhang::None) => m.open = true,
        }
    }
    out
}

/// What a plate's welds are under any rule set (ruling 8): the leg's hard limit, each joint's run
/// lengths and, on a welded-only plate, each member with no weld; on timber, which takes no welds,
/// a plate without hole lines ([`TIMBER_NEEDS_HOLES`]) or each member no hole fits on: an error
/// under Enforce, else a warning.
fn weld_checks(kind: &FeatureKind, laid: &[Laid], settings: &recipe::Settings, weld: &WeldSizes) -> Result<Vec<Check>> {
    let FeatureKind::FrameJointPlate { lines, rules, .. } = kind else { return Err(invalid("not a joint plate")) };
    let t = settings.thickness;
    // Timber isn't welded (ruling 3): no weld checks on its joints.
    let mut out: Vec<Check> = leg_limit(weld, t).filter(|_| laid.iter().any(|j| !j.timber)).into_iter().collect();
    // Lengths to 0.1 mm.
    let len = |x: f64| crate::frame::short((x * 10.0).round() / 10.0);
    let edge = match weld.prep {
        Prep::Square => format!("{} mm fillet", crate::frame::short(weld.leg(t))),
        Prep::BevelTop | Prep::BevelUnder => "bevel weld".into(),
    };
    for joint in laid.iter().filter(|j| !j.timber) {
        let welds = member_welds(&joint.layout, weld);
        let line = |i: usize| joint.members.get(i).map_or("?", |m| m.line.as_str());
        let edges: Vec<String> = welds.iter().enumerate().map(|(i, w)| format!("{} {}", line(i), len(w.edge))).collect();
        let total: f64 = welds.iter().map(|w| w.edge).sum();
        let mut text = format!("Weld runs: {} mm of {edge} where the plate's edge sits on the members ({})", len(total), edges.join(", "));
        let over: Vec<String> =
            welds.iter().enumerate().filter(|(_, w)| w.overhang > 0.0).map(|(i, w)| format!("{} {}", line(i), len(w.overhang))).collect();
        if !over.is_empty() {
            let total: f64 = welds.iter().map(|w| w.overhang).sum();
            text.push_str(&format!("; {} mm under the overhang along the members' edges ({})", len(total), over.join(", ")));
        }
        out.push(Check::new(Level::Info, text));
        if *lines == Lines::None {
            let welded = welds.iter().enumerate().map(|(i, w)| (line(i), w.edge + w.overhang));
            out.extend(no_weld_checks(welded, rules.as_ref().map(|r| r.mode)));
        }
    }
    // On timber the holes are all that hold the plate: no hole lines at all, or no hole on a
    // member (an edge distance or end clearance that leaves no room on its face).
    let level = if rules.as_ref().is_some_and(|r| r.mode == Mode::Enforce) { Level::Error } else { Level::Warn };
    if *lines == Lines::None && laid.iter().any(|j| j.timber) {
        out.push(Check::new(level, TIMBER_NEEDS_HOLES));
    } else {
        for joint in laid.iter().filter(|j| j.timber) {
            let bare = joint.members.iter().enumerate().filter(|(i, _)| !joint.layout.holes.iter().any(|h| h.member == *i));
            out.extend(
                bare.map(|(_, m)| {
                    Check::new(
                        level,
                        format!(
                            "Can't fit a hole on {}: timber takes no welds, so nothing holds the plate there; give it a longer reach (or fit the reach to the holes), a smaller end clearance or a smaller bolt or screw",
                            m.line
                        ),
                    )
                }),
            );
        }
    }
    Ok(out)
}

/// On a welded-only plate under rule-set `mode` (none: no set), each member (its name and the
/// length welded on it) welded less than [`NO_WELD`]: an error under Enforce, else a warning.
pub(crate) fn no_weld_checks<'a>(members: impl IntoIterator<Item = (&'a str, f64)>, mode: Option<Mode>) -> Vec<Check> {
    let level = if mode == Some(Mode::Enforce) { Level::Error } else { Level::Warn };
    // Not finite counts as none.
    members
        .into_iter()
        .filter(|&(_, welded)| !(welded >= NO_WELD))
        .map(|(name, _)| Check::new(level, format!("{name} has no weld: the plate doesn't reach its face")))
        .collect()
}

/// EN 10219-2 Table 3: the largest outside corner radius of a hollow section of wall `wall`.
fn corner_radius(wall: f64) -> f64 {
    let k = if wall <= 6.0 {
        2.4
    } else if wall <= 10.0 {
        3.0
    } else {
        3.6
    };
    k * wall
}

/// The vents a sealed galvanized lap of `area` mm² needs ([`GALVANIZING`]); none up to
/// 10,000 mm².
pub(crate) fn galvanizing_vents(area: f64) -> Option<&'static str> {
    if area <= 10_000.0 {
        None
    } else if area <= 100_000.0 {
        Some("2 vent holes Ø12+ (or 2 × 25 mm gaps)")
    } else if area <= 250_000.0 {
        Some("4 vent holes Ø12+")
    } else {
        Some("Ø20+ corner holes plus more along the overlap")
    }
}

/// A check at `level` that names its source: `clause` of `edition` (none: its clause says it).
fn cited(level: Level, text: String, clause: &str, edition: Option<&str>, confidence: Confidence) -> Check {
    Check { level, text, clause: Some(clause.into()), edition: edition.map(String::from), confidence: Some(confidence) }
}

/// The checks of a plate's welds that hold whatever the rule set, none too, all warnings: the
/// fillet's toe on the tube's corner radius, open laps on a painted plate, and a galvanized one's
/// open laps and vents. Timber isn't welded.
fn finish_checks(out: &mut Vec<Check>, weld: &WeldSizes, laid: &[Laid], settings: &recipe::Settings) {
    let mm = crate::frame::short;
    let rule = cited;
    let steel = || laid.iter().filter(|j| !j.timber);
    if steel().next().is_none() {
        return;
    }
    if weld.prep == Prep::Square {
        let z = weld.leg(settings.thickness);
        // Ruling 9: the toe from the set-back s, against the thickest wall's largest radius.
        let r = steel().flat_map(|j| j.walls.iter().copied()).map(corner_radius).fold(0.0, f64::max);
        let s = settings.setback;
        if s - z < r - 1e-9 {
            let text = format!(
                "the fillet's toe reaches {} mm from the tube's edge, onto its corner radius (up to {} mm); set-back s ≥ z + {} mm keeps it on the flat",
                mm((s - z).max(0.0)),
                mm(r),
                mm(r)
            );
            out.push(rule(Level::Warn, text, "EN 10219-2 Table 3", None, Confidence::Checked));
        }
    }
    let per_joint: Vec<Vec<MemberWelds>> = steel().map(|j| member_welds(&j.layout, weld)).collect();
    // Each member of each joint: its name, wall, welds and contact area.
    let members = || {
        steel()
            .zip(&per_joint)
            .flat_map(|(j, welds)| j.members.iter().zip(&j.walls).zip(welds).zip(&j.layout.contact).map(|(((m, w), ws), a)| (m, *w, ws, *a)))
    };
    match weld.finish {
        Finish::Paint => {
            if per_joint.iter().flatten().any(|w| w.open) {
                let text =
                    "the plate-to-tube laps are open along the tube edges; lap joints should be sealed by continuous welds against crevice corrosion";
                out.push(rule(Level::Warn, text.into(), "ISO 12944-3 5.3", Some("ISO 12944-3:2017"), Confidence::Checked));
            }
        }
        Finish::Galvanized => {
            for (m, _, welds, area) in members() {
                let line = &m.line;
                let (level, text) = if welds.open {
                    let text = format!(
                        "galvanizing: the laps on {line} are open along the tube's edges; seal-weld them or keep a gap of at least 2.5 mm so acid can't be trapped"
                    );
                    (Level::Warn, text)
                } else if !(area > 0.0) {
                    continue;
                } else {
                    match galvanizing_vents(area) {
                        None => (Level::Ok, format!("galvanizing: {area:.0} mm² sealed lap on {line}, small enough to seal fully")),
                        Some(need) => (Level::Warn, format!("galvanizing: {area:.0} mm² sealed lap on {line} needs {need}, or a 2.5 mm gap")),
                    }
                };
                out.push(rule(level, text, GALVANIZING, None, Confidence::Checked));
            }
        }
    }
}

/// The rule set's weld checks of a plate laid out as `laid` with `settings` and welded as `weld`,
/// against `w`, the weld limits of `set` (none: AS, ruling 8, one note), a limit broken at
/// `broken` (ruling 11): the fillet's least and greatest leg and the bevel's ranges are limits;
/// the run length is a warning in every mode. The flare throat is a guide, or the set's rule (AISC,
/// ruling 10). Then the toe and the finish ([`finish_checks`]), which run under every set (ruling
/// 9).
fn weld_rule_checks(
    out: &mut Vec<Check>,
    weld: &WeldSizes,
    w: Option<&joint_rules::WeldLimits>,
    set: Set,
    laid: &[Laid],
    settings: &recipe::Settings,
    broken: Level,
) {
    let mm = crate::frame::short;
    let t = settings.thickness;
    let rule = cited;
    if w.is_none() && set == Set::As {
        let text = "weld sizes and preparation: AS/NZS 1554.1 and AS 4100 9.6.3.2's limits aren't confirmed";
        out.push(Check::unconfirmed(text, Some("AS/NZS 1554.1, AS 4100 9.6.3.2")));
    }
    let per_joint: Vec<Vec<MemberWelds>> = laid.iter().map(|j| member_welds(&j.layout, weld)).collect();
    // Each member of each joint: its name, wall, welds and contact area.
    let members = || {
        laid.iter()
            .zip(&per_joint)
            .flat_map(|(j, welds)| j.members.iter().zip(&j.walls).zip(welds).zip(&j.layout.contact).map(|(((m, w), ws), a)| (m, *w, ws, *a)))
    };
    if weld.prep == Prep::Square {
        let z = weld.leg(t);
        if let Some(w) = w {
            // The least leg: by the throat (EN), or by the thinner of the plate and the wall at
            // each weld (AISC Table J2.4), where the welded member that asks for most governs.
            let governing = members()
                .filter(|(_, _, welds, _)| welds.edge + welds.overhang > 0.0)
                .map(|(m, wall, ..)| (m, t.min(wall)))
                .reduce(|most, next| if w.leg_min(next.1) > w.leg_min(most.1) { next } else { most });
            let thinner = governing.map_or(t, |(_, thinner)| thinner);
            let need = w.leg_min(thinner);
            // AISC on a plate 6 < t < 7 mm: J2.2b's greatest along its edge (t − 2) is under Table
            // J2.4's least, so no leg meets both; each check says so rather than contradict the other.
            let clash = match (w.leg_max(t), &w.leg_max, w.leg_min_limit(thinner)) {
                (Some(max), Some([_, less]), Some(l)) if max < need - 1e-9 => Some(format!(
                    "{}'s {} mm along this plate's edge is under {}'s {} mm: use a bevel or a thicker plate",
                    less.clause,
                    mm(max),
                    l.clause,
                    mm(need)
                )),
                _ => None,
            };
            // The leg can't be more than the plate is thick: a thinner plate can't meet it.
            let fix = if t < need - 1e-9 {
                format!("the leg can't be more than the plate's {} mm: it needs a plate at least {} mm thick, or a bevel", mm(t), mm(need))
            } else if let Some(clash) = &clash {
                clash.clone()
            } else {
                format!("make the leg at least {} mm", mm(need))
            };
            match &w.leg_min {
                joint_rules::LegMin::Throat(l) => {
                    let a = joint_rules::THROAT * z;
                    out.push(if a >= l.value - 1e-9 {
                        Check::rule(Level::Ok, format!("fillet leg {} mm: throat {} mm ≥ {} mm", mm(z), mm(a), mm(l.value)), l)
                    } else {
                        let text = format!("fillet leg {} mm: throat {} mm is under {} mm ({}); {fix}", mm(z), mm(a), mm(l.value), l.clause);
                        Check::rule(broken, text, l)
                    });
                }
                joint_rules::LegMin::ByThickness(_) => {
                    if let Some(l) = w.leg_min_limit(thinner) {
                        let at = governing.map_or(String::new(), |(m, _)| format!(" at {}", m.line));
                        let of = format!("for a thinner part of {} mm{at}", mm(thinner));
                        out.push(if z >= need - 1e-9 {
                            Check::rule(Level::Ok, format!("fillet leg {} mm ≥ {} mm {of}", mm(z), mm(need)), l)
                        } else {
                            Check::rule(broken, format!("fillet leg {} mm is under {} mm {of} ({}); {fix}", mm(z), mm(need), l.clause), l)
                        });
                    }
                }
            }
            // The greatest leg along the plate's edge (AISC J2.2b).
            if let (Some(max), Some([under, less])) = (w.leg_max(t), &w.leg_max) {
                let bound =
                    if t < under.value { format!("the plate's {} mm", mm(t)) } else { format!("{} − {} = {} mm", mm(t), mm(less.value), mm(max)) };
                out.push(if z <= max + 1e-9 {
                    Check::rule(Level::Ok, format!("fillet leg {} mm ≤ {bound} along the plate's edge", mm(z)), less)
                } else {
                    let fix = clash.clone().unwrap_or_else(|| format!("make it at most {} mm", mm(max)));
                    let text = format!("fillet leg {} mm is over {bound} along the plate's edge ({}); {fix}", mm(z), less.clause);
                    Check::rule(broken, text, less)
                });
            }
            let shortest = laid.iter().flat_map(|j| &j.layout.edges).map(|r| r.length).fold(f64::INFINITY, f64::min);
            let least = w.run_min(z);
            if shortest < least - 1e-9 {
                let size = match w.length_of {
                    joint_rules::LengthOf::Throat => "a",
                    joint_rules::LengthOf::Leg => "z",
                };
                let factor = format!("{}{size}", mm(w.length_factor.value));
                let bound = if w.length_min.value > 0.0 { format!("max({} mm, {factor})", mm(w.length_min.value)) } else { factor };
                let text = format!(
                    "the shortest weld run, {} mm, is under {bound} = {} mm ({}); it shouldn't be counted as carrying load",
                    mm((shortest * 10.0).round() / 10.0),
                    mm(least),
                    w.length_factor.clause
                );
                out.push(Check::rule(Level::Warn, text, &w.length_factor));
            }
        }
    } else if let Some(w) = w {
        let [first, _] = &w.bevel_angle;
        let text = format!("{} is the nearest reference; a plate laid flat on a tube face isn't in its public part", first.clause);
        out.push(rule(Level::Info, text, &first.clause, Some(&first.edition), Confidence::Unconfirmed));
        // `what` `v` within the limits `lo`–`hi` (none: at least `lo`), shown by `show`: met, or
        // broken with `fix`.
        let range = |what: &str, v: f64, lo: &Limit, hi: Option<&Limit>, show: fn(f64) -> String, fix: Option<&str>| {
            let (word, least, l) = match hi {
                _ if v < lo.value - 1e-9 => ("under", "least", lo),
                Some(hi) if v > hi.value + 1e-9 => ("over", "most", hi),
                Some(hi) => return Check::rule(Level::Ok, format!("{what} {} is within {}–{}", show(v), show(lo.value), show(hi.value)), lo),
                None => return Check::rule(Level::Ok, format!("{what} {} ≥ {}", show(v), show(lo.value)), lo),
            };
            let fix = fix.map_or_else(|| format!("make it at {least} {}", show(l.value)), String::from);
            Check::rule(broken, format!("{what} {} is {word} {} ({}); {fix}", show(v), show(l.value), l.clause), l)
        };
        let length: fn(f64) -> String = |x| format!("{} mm", crate::frame::short(x));
        let degrees: fn(f64) -> String = |x| format!("{}°", crate::frame::short(x.to_degrees()));
        if let Some([lo, hi]) = &w.bevel_thickness {
            out.push(range("plate thickness", t, lo, Some(hi), length, Some("use a square edge (fillet weld) or a thinner plate")));
        }
        let [lo, hi] = &w.bevel_angle;
        out.push(range("bevel angle", weld.angle, lo, Some(hi), degrees, None));
        out.push(range("bevel land", weld.land, &w.bevel_land_min, w.bevel_land_max.as_ref(), length, None));
    }
    // The flare throat, AISC 360-22 Table J2.2's: the rule under AISC (ruling 10), a guide under
    // EN; AS has none (ruling 8's note covers it).
    let (k, name) = match weld.process {
        Process::Gmaw => (5.0 / 8.0, "5/8"),
        Process::Smaw => (5.0 / 16.0, "5/16"),
    };
    for (m, wall, welds, _) in members() {
        if welds.flare <= 0.0 {
            continue;
        }
        let throat = format!("throat {name} R = {} mm, R = 2 × its {} mm wall", mm(k * 2.0 * wall), mm(wall));
        match w {
            Some(w) if w.flare_rule => {
                let text = format!("flare-bevel weld along {}: {throat}", m.line);
                out.push(rule(Level::Info, text, "AISC 360-22 Table J2.2", Some(AISC_EDITION), Confidence::Checked));
                if 2.0 * wall < FLARE_R_MIN - 1e-9 {
                    let text = format!(
                        "flare-bevel weld along {}: R = {} mm is under {} mm, so it is a reinforcing fillet only, not counted as carrying load",
                        m.line,
                        mm(2.0 * wall),
                        mm(FLARE_R_MIN)
                    );
                    out.push(rule(Level::Warn, text, "AISC 360-22 J2.1a", Some(AISC_EDITION), Confidence::Checked));
                }
            }
            Some(_) => {
                let text = format!(
                    "flare-bevel weld along {}: {throat} (AISC 360-22 Table J2.2). EN 1993-1-8 Figure 7.5 gives no formula: the throat a is the weld's depth into the groove; the AISC value is a guide only",
                    m.line
                );
                out.push(rule(Level::Info, text, "EN 1993-1-8 4.3.6, 7.3.1(7), Figure 7.5", Some(EN_1993_EDITION), Confidence::Checked));
            }
            None => {}
        }
    }
    finish_checks(out, weld, laid, settings);
}
