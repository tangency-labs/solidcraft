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
use crate::joint_rules::{self, BoltGrade, Confidence, EdgeGrade, Exc, HoleMaking, Limit, Mode, Set, SteelGrade};
use crate::lineage::Traced;
use crate::{DocError, Document, Expr, Feature, FeatureKind, ModelState, PlaneRef, Result, ScrewThread};
use cad_values::{Loop2, Plane, Region2, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use solidcraft_feature_frames::frames_api::JointPlateFailure;
use solidcraft_feature_frames::frames_route::JOINT_PLATE_OFF_SQUARE;
use solidcraft_feature_frames::joint_plate_data as recipe;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::KernelError;

/// Most joints one feature plates.
pub const MAX_JOINTS: usize = 64;
/// Most members one joint takes (the recipe's limit).
pub const MAX_MEMBERS: usize = 6;
/// Most holes a member may be fitted with: feature-frames' `joint_plate::MAX_HOLES_PER_RUN`,
/// which its route doesn't carry.
pub const MAX_HOLES_PER_RUN: u32 = 60;
/// The longest reach: feature-frames' `joint_plate::MAX_REACH`, which its route doesn't carry.
/// Each member's placeholder reach when its reach is fitted to its holes.
const MAX_REACH: f64 = 1500.0;

/// A member at a joint, and its own reach when it isn't the feature's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, solidcraft_derive::Walk)]
#[serde(deny_unknown_fields)]
pub struct JointMember {
    pub member: Member,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[walk(length = "Reach")]
    pub reach: Option<Expr>,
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
}

impl Fixing {
    pub fn is_bolt(&self) -> bool {
        *self == Fixing::Bolt
    }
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

/// A joint laid out: its members, their tube walls and the recipe's layout.
struct Laid {
    members: Vec<Member>,
    walls: Vec<f64>,
    layout: recipe::Layout,
}

/// The layout of every joint of joint plate `kind` in `component`, in order, and the settings it
/// was laid out with: what [`evaluate`] extrudes and [`checks_for`] reads.
fn laid_out(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    kind: &FeatureKind,
    component: u64,
    st: &ModelState,
) -> Result<(Vec<Laid>, recipe::Settings)> {
    let FeatureKind::FrameJointPlate {
        joints,
        reach,
        fit_holes,
        edges,
        thickness,
        sides,
        cutback,
        setback,
        lines,
        pattern,
        hole_diameter,
        edge_distance,
        pitch,
        gauge,
        end_clearance,
        fixing: _,
        thread: _,
        rules: _,
    } = kind
    else {
        return Err(invalid("not a joint plate"));
    };
    let (fixing, tap) = fixing_of(kind)?;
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
            edge: value(edge_distance, true)?,
            pitch: value(pitch, true)?,
            end_clear: value(end_clearance, false)?,
            lines,
        }),
    };
    // A setscrew passes the plate's clearance hole: one narrower than its thread holds nothing.
    if let (Fixing::Setscrew, Some(t), Some(h)) = (fixing, &tap, &holes)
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
    let settings = recipe::Settings {
        edges: match edges {
            Edges::Straight => recipe::Edges::Straight,
            Edges::Arc => recipe::Edges::Arc,
        },
        setback: value(setback, false)?,
        cutback: value(cutback, false)?,
        thickness: value(thickness, true)?,
        sides: match sides {
            Sides::One => recipe::Sides::One,
            Sides::Both => recipe::Sides::Both,
        },
        holes,
        fit_holes,
    };
    let reach = value(reach, true)?;
    // `member_segments` gives the lines in the world: back into the component's frame.
    let to_component =
        crate::mat_inverse(&doc.component_transform(component)).ok_or_else(|| invalid("the joint plate's component frame is degenerate"))?;
    // Each member feature's lines, worked out once.
    let mut segments = BTreeMap::new();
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
        let mut lay = || -> Result<Option<(Vec<f64>, recipe::Layout)>> {
            // The members before the face: a member gone fails the joint by name, even the one
            // whose face was picked.
            let mut lines = Vec::with_capacity(joint.members.len());
            let mut found = Vec::with_capacity(joint.members.len());
            // The members whose bodies were changed after they were made (a Move), by name.
            let mut moved = Vec::new();
            for m in &joint.members {
                let Some((line, body, section)) = member(doc, vals, st, component, &m.member, &to_component, &mut segments)? else {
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
            let joint = match solidcraft_feature_frames::frames_route::joint_plate_joint(&face, &lines) {
                Ok(joint) => joint,
                Err(JointPlateFailure::Unmet(why)) => {
                    unmet = Some(why);
                    return Ok(None);
                }
                Err(e) => return Err(geometry_error(e)),
            };
            let mut measured = Vec::with_capacity(found.len());
            let mut walls = Vec::with_capacity(found.len());
            for (axes, (body, (width, height, outer_radius, wall), reach)) in joint.axes.iter().zip(found) {
                let bounds = solidcraft_kernel::transform_matrix(body, axes.to_local)?.exact_bounds()?;
                measured.push(recipe::Measured { lo: bounds.min, hi: bounds.max, width, height, outer_radius, wall, reach });
                walls.push(wall);
            }
            match solidcraft_feature_frames::frames_route::joint_plate_layout(&joint, &measured, &settings) {
                // Measured off its line's frame because it was moved, not because it was turned.
                Err(JointPlateFailure::Refused(why)) if why == JOINT_PLATE_OFF_SQUARE && !moved.is_empty() => {
                    Err(invalid(format!("not supported yet: a frame member moved after it was made ({})", moved.join(", "))))
                }
                laid => laid.map(|layout| Some((walls, layout))).map_err(geometry_error),
            }
        };
        // Every other refusal names its joint too; kernel faults and reselects keep their kind.
        let (walls, layout) = lay()
            .map_err(|e| match e {
                DocError::Invalid(_) | DocError::Unknown(_) | DocError::Expr(_) => invalid(format!("joint of {named}: {e}")),
                e => e,
            })?
            .ok_or_else(|| match &unmet {
                Some(why) => invalid(format!("joint of {named} doesn't meet at one point: {why}")),
                None => invalid(format!("joint of {named} doesn't meet at one point")),
            })?;
        laid.push(Laid { members: joint.members.iter().map(|m| m.member.clone()).collect(), walls, layout });
    }
    Ok((laid, settings))
}

/// The lines of a member feature, by id, in the joint plate's component frame.
type Lines3 = Vec<(String, Vec3, Vec3)>;

/// Member `m`'s line (in `component`'s frame, through `to_component`), its body and its section's
/// stored width, height, outer corner radius and wall; none when its feature, line or body is gone.
/// `segments` keeps each member feature's lines once worked out.
fn member<'a>(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &'a ModelState,
    component: u64,
    m: &Member,
    to_component: &crate::Mat,
    segments: &mut BTreeMap<u64, Lines3>,
) -> Result<Option<((Vec3, Vec3), &'a solidcraft_kernel::Body, (f64, f64, f64, f64))>> {
    let Some(source) = doc.feature(m.feature.0) else { return Ok(None) };
    let FeatureKind::FrameMember { profile, .. } = &source.kind else { return Ok(None) };
    let Some(body) = line_body(st, source.id, &m.line) else { return Ok(None) };
    // The member's line, its body and the face are then all in the plate's component's frame.
    if source.component != component || doc.model_body_component(body) != component || doc.model_body_offset(body).is_some() {
        return Err(invalid("not supported yet: a joint plate on members of another component"));
    }
    let section = section(vals, profile)?;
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

/// The stored width, height, outer corner radius and wall of a member's section, which must be a
/// rectangular hollow section's.
fn section(vals: &BTreeMap<String, Value>, profile: &MemberProfile) -> Result<(f64, f64, f64, f64)> {
    let rhs = || invalid("not supported yet: a joint plate takes rectangular hollow sections");
    let MemberProfile::Library { profile } = profile else { return Err(rhs()) };
    let profile = profile.resolve(|name, e, kind| crate::eval::val(vals, e, kind).map_err(|err| invalid(format!("profile `{name}`: {err}"))))?;
    let Profile::RectTube { width, height, wall, outer_radius: Some(outer_radius), .. } = profile.filled() else { return Err(rhs()) };
    Ok((width, height, outer_radius, wall))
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
    let (width, height, ..) = section(vals, profile)?;
    let to_component =
        crate::mat_inverse(&doc.component_transform(component)).ok_or_else(|| invalid("the joint plate's component frame is degenerate"))?;
    let mut members = Vec::new();
    let mut lines = Vec::new();
    for f in &doc.features {
        let FeatureKind::FrameMember { profile: member_profile, .. } = &f.kind else { continue };
        let built = || st.bodies.iter().any(|b| b.feature == f.id);
        // A member the plate can't take (a round tube, a bar) is in no joint it offers.
        if f.component != component || !built() || section(vals, member_profile).is_err() {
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

/// Lays out every joint and adds its plates, then its packers, each a body of its own, named
/// from its slot ([`JOINT_SLOTS`]; the slots left empty go to `st.pattern_left_out`). Under a
/// rule set's Enforce, a limit broken fails the feature with the first break; under Warn only it
/// builds with a `warning` counting them.
pub(crate) fn evaluate(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &mut ModelState, warning: &mut Option<String>) -> Result<()> {
    let (laid, settings) = laid_out(doc, vals, &f.kind, f.component, st)?;
    let (fixing, tap) = fixing_of(&f.kind)?;
    let rules = rule_checks(&f.kind, &laid, &settings, fixing)?;
    if let Some(first) = rules.iter().find(|c| c.level == Level::Error) {
        return Err(invalid(format!("{}: edit the plate, or switch to Warn only", first.text)));
    }
    if bare_level(&f.kind) == Level::Error
        && let Some(first) = laid.iter().flat_map(bare_texts).next()
    {
        return Err(invalid(format!("{first}: edit the plate, or switch to Warn only")));
    }
    let breaks = rules.iter().filter(|c| c.level == Level::Warn).count();
    if let (FeatureKind::FrameJointPlate { rules: Some(r), .. }, 1..) = (&f.kind, breaks) {
        let s = if breaks == 1 { "" } else { "s" };
        let draft = if r.snapshot.draft { ", draft" } else { "" };
        let note = format!("{breaks} rule break{s} ({}{draft}): see the plate's checks", rules_name(&r.snapshot));
        crate::eval::append_warning(warning, note);
    }
    let mut filled = Vec::new();
    for (j, joint) in laid.iter().enumerate() {
        let base = j.saturating_mul(JOINT_SLOTS);
        // (slot in the joint, is a plate, slab), in slot order: the near plate, the far one, then
        // each side's packers by member, a member's pieces together.
        let mut slabs: Vec<(usize, bool, &recipe::Slab)> = joint.layout.plates.iter().enumerate().map(|(p, s)| (p, true, s)).collect();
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
                slabs.push((slot, false, slab));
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
            } else if plate {
                free_name(st, |i| if i == 1 { "Joint plate".into() } else { format!("Joint plate ({i})") })
            } else {
                free_name(st, |i| format!("Joint plate packer {i}"))
            };
            filled.push(k);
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
        cut_members(st, f.id, f.component, &laid, fixing, h.d0, tap.as_ref(), warning)?;
    }
    Ok(())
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
    let name = match (fixing, thread, rules) {
        (Fixing::Setscrew, None, Some(r)) => r.bolt.as_str(),
        (Fixing::Setscrew, Some(t), None) => t.as_str(),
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
            let shown: String = name.chars().take(16).collect();
            Err(invalid(format!("thread {shown:?}: a setscrew takes an ISO metric coarse thread from M3 to M36")))
        }
    }
}

/// Cuts each joint's holes through its members as `fixing` goes: a bolt's `d0` through both walls
/// (and on through the far plate's hole), a rivet's `d0` through the wall under each plate (the
/// near wall, and the far wall too with plates on both sides), a setscrew's tap drill into those
/// walls, with its thread `tap` listed on each bore as a cosmetic thread; a plug weld's stay in
/// the plate. The plates and packers already have their holes. Each member is written back in
/// place, keeping its name and line, as a trimmed member is; a cut that removes nothing fails the
/// plate, naming the member, and a kernel error does too, keeping its kind
/// ([`member_cut_error`]). `id` names the threads.
///
/// A bolt never fails the plate for that: bolted plates were made before their members were
/// drilled, so one that builds without its member holes still builds. A bolt drills the walls it
/// finds, a cut the kernel can't make leaves the member as it was there, and `warning` names the
/// member either way. A stopped rebuild still stops.
// ponytail: one boolean a hole, so each hole's own face count catches one that cuts no metal.
// Cutting a member's tools as one (`eval::clear_tools_as_one`) took the 90 member holes of a K
// joint at the hole cap from 12.2 s to 7.2 s, but needs an exact miss check for each hole first
// (a box test passes a hole past an angled member's end): say `Body::classify_points` on a point
// solidcore gives on each hole's axis inside its wall.
#[allow(clippy::too_many_arguments)]
fn cut_members(
    st: &mut ModelState,
    id: u64,
    component: u64,
    laid: &[Laid],
    fixing: Fixing,
    d0: f64,
    tap: Option<&ScrewThread>,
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
        _ => d0 / 2.0,
    };
    for (j, joint) in laid.iter().enumerate() {
        for (i, m) in joint.members.iter().enumerate() {
            let holes: Vec<&recipe::HoleCut> = joint.layout.holes.iter().filter(|h| h.member == i).collect();
            if holes.is_empty() {
                continue;
            }
            let at = st.bodies.iter().position(|b| b.feature == m.feature.0 && b.frame_member_line.as_deref() == Some(m.line.as_str()));
            let Some((at, mb)) = at.and_then(|at| Some((at, st.bodies.get(at)?))) else {
                return Err(invalid(format!("joint plate: member {} is gone", m.line)));
            };
            let name = mb.name.clone();
            let mut piece = mb.traced();
            let what = format!("a hole through `{name}`");
            // A hole through the far wall must find it there: on a member cut on a slant the far
            // wall can be gone under the hole while the near wall's cut still adds faces. A point
            // on the bore half way through the far wall, before the cut, is in the wall.
            let mut far = Vec::new();
            for h in holes.iter().filter(|h| fixing == Fixing::Bolt || h.far_plate.is_some()) {
                far.push(solidcraft_feature_frames::frames_route::joint_plate_bore_point(h, r, h.far_wall).map_err(geometry_error)?);
            }
            if !far.is_empty() {
                let missed = match piece.body.classify_points(&far) {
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
            let (mut empty, mut uncut) = (0usize, 0usize);
            for (k, h) in holes.iter().enumerate() {
                // A bolt passes both walls; so does a rivet or setscrew with a plate on each side,
                // each plate fastened into the wall under it.
                let to = match (fixing, h.far_plate) {
                    (_, Some(far)) => far.1,
                    (Fixing::Bolt, None) => h.far_wall.1,
                    _ => h.near_wall.1,
                };
                let plane = Plane::from_normal(h.origin, h.dir).ok_or_else(|| invalid(format!("{what}: its axis is degenerate")))?;
                let disc = Region2 { outer: Loop2::circle_from(Vec2::ZERO, r, 0.0), holes: Vec::new() };
                let mut tools = solidcraft_kernel::extrude(&plane, &[disc], h.plate.0, to).map_err(|e| member_cut_error(&what, e))?;
                let tool = tools.pop().filter(|_| tools.is_empty()).ok_or_else(|| invalid(format!("{what}: its tool isn't one solid")))?;
                let tool = crate::lineage::part_tool(tool, &format!("joint {j} hole {k}"));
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
                for h in &holes {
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
/// text for each such member of `joint`, short of a fitted count or not.
fn bare_texts(joint: &Laid) -> Vec<String> {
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

/// What joint plate `kind` in `component` would be, without building anything: its rule set's
/// checks (none without one), then what the layout changed or couldn't do, the packers it adds
/// (one line a member and side) and the gaps too thin for one, joint by joint.
pub fn checks_for(doc: &Document, vals: &BTreeMap<String, Value>, kind: &FeatureKind, component: u64, st: &ModelState) -> Result<Vec<Check>> {
    let fit = match kind {
        FeatureKind::FrameJointPlate { fit_holes, .. } => fit_holes.unwrap_or(0),
        _ => 0,
    };
    let (laid, settings) = laid_out(doc, vals, kind, component, st)?;
    let (fixing, _) = fixing_of(kind)?;
    let mut out = rule_checks(kind, &laid, &settings, fixing)?;
    let warn = |text: String| Check::new(Level::Warn, text);
    for joint in &laid {
        let line = |i: usize| joint.members.get(i).map_or("?", |m| m.line.as_str());
        for note in &joint.layout.notes {
            out.push(warn(match note {
                recipe::Note::ArcRefused => "Arc refused: the corners don't sit on one circle; straight edges used".into(),
                recipe::Note::CutbackLimited => "Corner cut-back limited by a short edge".into(),
            }));
        }
        // A member with no hole at all has its own text, below.
        for &i in joint.layout.short.iter().filter(|i| !joint.layout.bare.contains(i)) {
            out.push(warn(format!("Can't fit {fit} holes on {} within 1500 mm", line(i))));
        }
        let level = bare_level(kind);
        out.extend(bare_texts(joint).into_iter().map(|text| Check::new(level, text)));
        let layout = &joint.layout;
        for (far, slabs, thin) in [(false, &layout.packers, &layout.thin), (true, &layout.far_packers, &layout.far_thin)] {
            let at = |i: usize| if far { format!("over the far plate at {}", line(i)) } else { format!("under {}", line(i)) };
            let info = |text: String| Check::new(Level::Info, text);
            // A member's slabs come together: one line for them.
            let mut last = None;
            for (i, slab) in slabs {
                if last.replace(*i) != Some(*i) {
                    out.push(info(format!("Packer {} mm {}", crate::frame::short(slab.to - slab.from), at(*i))));
                }
            }
            for &(i, gap) in thin {
                out.push(info(format!("Gap {} mm {}: no packer", crate::frame::short(gap), at(i))));
            }
        }
    }
    Ok(out)
}

fn set_name(set: Set) -> &'static str {
    match set {
        Set::None => "None",
        Set::Eurocode => "Eurocode",
    }
}

/// The company set's name, else the built-in set's.
fn rules_name(s: &joint_rules::Snapshot) -> &str {
    s.company.as_ref().map_or(set_name(s.set), |c| c.name.as_str())
}

/// The rule set's checks of joint plate `kind`, laid out as `laid` with `settings` and held by
/// `fixing`; none without a rule set. First an Info naming the set, then a company set's
/// restrictions, then each limit (tightened by the company set's factors), `Ok` when met and, when
/// broken, an `Error` under Enforce or a `Warn` under Warn only. Arithmetic on the stored
/// dimensions; t is the thinner of the plate and the thinnest tube wall (spec §11). A rivet's
/// hole is typed, so it isn't held to a bolt's; a plug weld has no limits yet; a setscrew's thread
/// engagement is checked where Table 5.10 has a confirmed value.
fn rule_checks(kind: &FeatureKind, laid: &[Laid], settings: &recipe::Settings, fixing: Fixing) -> Result<Vec<Check>> {
    let FeatureKind::FrameJointPlate { rules: Some(rules), .. } = kind else { return Ok(Vec::new()) };
    let s = &rules.snapshot;
    // A stored company set is held to the same bounds as a new one: a hand-edited design can't
    // loosen its base through it.
    if let Some(c) = &s.company {
        c.validate().map_err(invalid)?;
        if c.base != s.set {
            return Err(invalid(format!("company set \"{}\": base {} isn't the stored rule set {}", c.name, set_name(c.base), set_name(s.set))));
        }
    }
    // Only bolts and setscrews have a bolt size.
    let d = match (fixing, joint_rules::bolt(&rules.bolt)) {
        (Fixing::Rivet | Fixing::PlugWeld, _) => None,
        (_, Some(d)) => Some(d),
        (_, None) => {
            let names: Vec<&str> = joint_rules::BOLTS.iter().map(|(n, _)| *n).collect();
            return Err(invalid(format!("unknown bolt `{:.20}`: a joint plate's rule set takes {}", rules.bolt, names.join(", "))));
        }
    };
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
    // d₀ limits below.
    match (&settings.holes, d) {
        (Some(h), _) if fixing == Fixing::Rivet => {
            out.push(Check::new(Level::Info, format!("rivet hole {} mm: from the rivet maker's data, not checked", mm(h.d0))));
        }
        (Some(_), _) if fixing == Fixing::PlugWeld => out.push(Check::new(Level::Info, "no rule-set limits for plug welds yet")),
        _ => {}
    }
    if let (Some(h), Some(d)) = (&settings.holes, d) {
        let (l, hole, bolt) = (s.clearance(d), s.hole(d), &rules.bolt);
        out.push(if (h.d0 - hole).abs() <= 1e-9 {
            Check::rule(Level::Ok, format!("hole {} mm = {bolt} + {} mm", mm(h.d0), mm(l.value)), l)
        } else {
            let text = format!("hole {} mm isn't {bolt}'s normal round hole {} mm ({}); make it {} mm", mm(h.d0), mm(hole), l.clause, mm(hole));
            Check::rule(broken, text, l)
        });
    }
    // Notes pushed while `check` holds `out`, put after the limits.
    let mut notes = Vec::new();
    // `what` `v` mm against `bound` (its text, such as "1.2 d₀ = 26.4 mm") at least or at most
    // `limit` mm, `l` tightened by the company set's `factor`: met, or broken with the fix. A
    // tightened limit's clause is "<clause> × <factor>, <company>" (plan Ruling 6).
    let mut check = |what: &str, v: f64, at_least: bool, limit: f64, bound: String, l: &Limit, factor: f64, fix: Option<&str>| {
        // A value typed as the limit itself passes, whatever the last bit of its product.
        let met = if at_least { v >= limit - 1e-9 } else { v <= limit + 1e-9 };
        let (sign, word, least) = if at_least { ("≥", "under", "least") } else { ("≤", "over", "most") };
        let cite = match &s.company {
            Some(c) if factor > 1.0 => format!("{} × {}, {}", l.clause, mm(factor), c.name),
            _ => l.clause.clone(),
        };
        let mut c = if met {
            Check::rule(Level::Ok, format!("{what} {} mm {sign} {bound}", mm(v)), l)
        } else {
            let fix = fix.map_or_else(|| format!("make it at {least} {} mm", mm(limit)), String::from);
            Check::rule(broken, format!("{what} {} mm is {word} {bound} ({cite}); {fix}", mm(v)), l)
        };
        c.clause = Some(cite);
        out.push(c);
    };
    let d0_bound = |l: &Limit, factor: f64, limit: f64| {
        let factor = if factor > 1.0 { format!(" × {}", mm(factor)) } else { String::new() };
        format!("{} d₀{factor} = {} mm", mm(l.value), mm(limit))
    };
    let (ef, pf) = (s.edge_factor(), s.pitch_factor());
    // A plug weld has no bolt spacing limits; punching holds for any hole in the plate.
    if let Some(h) = settings.holes.as_ref().filter(|_| fixing != Fixing::PlugWeld) {
        // An edited hole smaller than the bolt's normal one doesn't lower the limits; a rivet's
        // typed hole is its own.
        let d0 = d.map_or(h.d0, |d| h.d0.max(s.hole(d)));
        check("edge distance", h.edge, true, s.edge_min(d0), d0_bound(&s.edge_min, ef, s.edge_min(d0)), &s.edge_min, ef, None);
        if let Some(max) = s.edge_max(t, rules.exposed) {
            let bound = format!("{}t + {} = {} mm for t = {} mm", mm(s.edge_max_factor.value), mm(s.edge_max_add.value), mm(max), mm(t));
            check("edge distance", h.edge, false, max, bound, &s.edge_max_factor, 1.0, None);
        }
        check("pitch", h.pitch, true, s.pitch_min(d0), d0_bound(&s.pitch_min, pf, s.pitch_min(d0)), &s.pitch_min, pf, None);
        let max = s.pitch_max(t);
        let bound = format!("min({}t, {}) = {} mm for t = {} mm", mm(s.pitch_max_factor.value), mm(s.pitch_max_cap.value), mm(max), mm(t));
        check("pitch", h.pitch, false, max, bound, &s.pitch_max_factor, 1.0, None);
        if let recipe::Lines::Two { gauge, staggered } = h.lines {
            if staggered {
                let min = s.gauge_min(d0, true);
                check("gauge", gauge, true, min, d0_bound(&s.stagger_gauge, pf, min), &s.stagger_gauge, pf, None);
                // Note 5 holds every pair: two holes of one line, a pitch apart, as well as a
                // diagonal pair of the two lines.
                let pair = solidcraft_feature_frames::frames_route::joint_plate_stagger_pair(gauge, h.pitch).min(h.pitch);
                let min = s.stagger_pair_min(d0);
                let fix = format!("make the gauge or the pitch larger, for at least {} mm", mm(min));
                check("staggered hole spacing", pair, true, min, d0_bound(&s.stagger_pair, pf, min), &s.stagger_pair, pf, Some(&fix));
            } else {
                let min = s.gauge_min(d0, false);
                check("gauge", gauge, true, min, d0_bound(&s.gauge_min, pf, min), &s.gauge_min, pf, None);
            }
        }
        check("end clearance", h.end_clear, true, s.end_min(d0), d0_bound(&s.end_min, ef, s.end_min(d0)), &s.end_min, ef, None);
    }
    if let Some(h) = &settings.holes {
        let d0 = h.d0;
        if rules.holes == HoleMaking::Punched {
            let max = s.punch.value * d0;
            // A plug weld punches the plate only: the members aren't holed.
            let punched = if fixing == Fixing::PlugWeld { settings.thickness } else { thickest };
            check("punched holes: thickness", punched, false, max, d0_bound(&s.punch, 1.0, max), &s.punch, 1.0, Some("drill the holes"));
            // The note is of bolted lap joints: not a rivet's or a plug weld's.
            if d.is_some() && matches!(rules.bolt_grade, BoltGrade::G8_8 | BoltGrade::G10_9) {
                let grade = if rules.bolt_grade == BoltGrade::G8_8 { "8.8" } else { "10.9" };
                let exc = match rules.exc {
                    Exc::Exc1 => "EXC1",
                    Exc::Exc2 => "EXC2",
                    Exc::Exc3 => "EXC3",
                    Exc::Exc4 => "EXC4",
                };
                let text =
                    format!("Punched holes not reamed don't suit fatigue loading, slip-resistant joints or lap joints with {grade} bolts ({exc})");
                notes.push(Check::rule(Level::Info, text, &s.punch));
            }
            if matches!(rules.exc, Exc::Exc3 | Exc::Exc4) {
                let exc = if rules.exc == Exc::Exc3 { "EXC3" } else { "EXC4" };
                notes.push(Check {
                    level: Level::Info,
                    text: format!("{exc}: what EN 1090-2 6.6.3 asks of punched holes in this class (reaming) isn't confirmed here; check it by hand"),
                    clause: Some("EN 1090-2 6.6.3".into()),
                    edition: None,
                    confidence: Some(Confidence::Unconfirmed),
                });
            }
        }
    }
    // The tapped wall holds the setscrew's thread: Appendix A confirms Table 5.10 for 8.8 in S355
    // only; any other pair is left to the engineer, never passed or failed.
    if let (Fixing::Setscrew, Some(d), Some(_)) = (fixing, d, &settings.holes) {
        match (&s.setscrew_engagement, rules.bolt_grade, rules.steel) {
            (Some(l), BoltGrade::G8_8, SteelGrade::S355) => {
                let min = l.value * d;
                let bound = format!("{} d = {} mm for 8.8 in S355", mm(l.value), mm(min));
                let fix = "use members with a thicker wall, or bolts through them";
                check("near wall", thinnest_wall, true, min, bound, l, 1.0, Some(fix));
            }
            (_, grade, steel) => {
                let text = format!("no confirmed Table 5.10 value for {} in {}: check by hand", grade.name(), steel.name());
                notes.push(Check::new(Level::Info, text));
            }
        }
    }
    out.extend(notes);
    if rules.edge_grade == EdgeGrade::P3 {
        out.push(Check {
            level: Level::Info,
            text: "Edge grade P3 needs edges rounded to a radius of at least 2 mm; the plate's edges are drawn square".into(),
            clause: Some("ISO 8501-3 Table 1".into()),
            edition: None,
            confidence: Some(Confidence::Checked),
        });
    }
    Ok(out)
}
