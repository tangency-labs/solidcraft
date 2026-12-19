//! Joint plates (#21885): a plate laid over the frame members meeting at a joint, a second one
//! under them when both sides are plated, and packers under the members whose faces stop short of
//! a plate. The layout is feature-frames', through its route (`solidcraft_feature_frames::
//! frames_route::joint_plate_joint`, `joint_plate_layout`, its values
//! `solidcraft_feature_frames::joint_plate_data`); this module finds each joint's members,
//! measures their bodies and extrudes what it lays out.
use std::collections::{BTreeMap, btree_map};

use crate::expr::{Kind, Value};
use crate::frame::{MemberProfile, Profile};
use crate::gusset::{Member, free_name, length};
use crate::{DocError, Document, Expr, Feature, FeatureKind, ModelState, PlaneRef, Result};
use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use solidcraft_feature_frames::frames_api::JointPlateFailure;
use solidcraft_feature_frames::frames_route::JOINT_PLATE_OFF_SQUARE;
use solidcraft_feature_frames::joint_plate_data as recipe;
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

/// How much a check matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Info,
    Warn,
    Error,
}

/// What a joint plate's layout says about it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub level: Level,
    pub text: String,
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

/// A joint laid out: its members' line ids and the recipe's layout.
struct Laid {
    lines: Vec<String>,
    layout: recipe::Layout,
}

/// The layout of every joint of `f`, in order: what [`evaluate`] extrudes and [`checks`] reads.
fn laid_out(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &ModelState) -> Result<Vec<Laid>> {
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
    } = &f.kind
    else {
        return Err(invalid("not a joint plate"));
    };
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
        crate::mat_inverse(&doc.component_transform(f.component)).ok_or_else(|| invalid("the joint plate's component frame is degenerate"))?;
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
        // The joint's layout; none when a member is gone or the lines don't meet at one point.
        let mut lay = || -> Result<Option<recipe::Layout>> {
            // The members before the face: a member gone fails the joint by name, even the one
            // whose face was picked.
            let mut lines = Vec::with_capacity(joint.members.len());
            let mut found = Vec::with_capacity(joint.members.len());
            // The members whose bodies were changed after they were made (a Move), by name.
            let mut moved = Vec::new();
            for m in &joint.members {
                let Some((line, body, section)) = member(doc, vals, st, f, &m.member, &to_component, &mut segments)? else {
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
            let face = doc.resolve_face_anchor(anchor, f.component, st)?;
            let joint = match solidcraft_feature_frames::frames_route::joint_plate_joint(&face, &lines) {
                Ok(joint) => joint,
                Err(JointPlateFailure::Unmet(why)) => {
                    unmet = Some(why);
                    return Ok(None);
                }
                Err(e) => return Err(geometry_error(e)),
            };
            let mut measured = Vec::with_capacity(found.len());
            for (axes, (body, (width, height, outer_radius), reach)) in joint.axes.iter().zip(found) {
                let bounds = solidcraft_kernel::transform_matrix(body, axes.to_local)?.exact_bounds()?;
                measured.push(recipe::Measured { lo: bounds.min, hi: bounds.max, width, height, outer_radius, reach });
            }
            match solidcraft_feature_frames::frames_route::joint_plate_layout(&joint, &measured, &settings) {
                // Measured off its line's frame because it was moved, not because it was turned.
                Err(JointPlateFailure::Refused(why)) if why == JOINT_PLATE_OFF_SQUARE && !moved.is_empty() => {
                    Err(invalid(format!("not supported yet: a frame member moved after it was made ({})", moved.join(", "))))
                }
                laid => laid.map(Some).map_err(geometry_error),
            }
        };
        // Every other refusal names its joint too; kernel faults and reselects keep their kind.
        let layout = lay()
            .map_err(|e| match e {
                DocError::Invalid(_) | DocError::Unknown(_) | DocError::Expr(_) => invalid(format!("joint of {named}: {e}")),
                e => e,
            })?
            .ok_or_else(|| match &unmet {
                Some(why) => invalid(format!("joint of {named} doesn't meet at one point: {why}")),
                None => invalid(format!("joint of {named} doesn't meet at one point")),
            })?;
        laid.push(Laid { lines: names, layout });
    }
    Ok(laid)
}

/// The lines of a member feature, by id, in the joint plate's component frame.
type Lines3 = Vec<(String, Vec3, Vec3)>;

/// Member `m`'s line (in `f`'s frame, through `to_component`), its body and its section's stored
/// width, height and outer corner radius; none when its feature, line or body is gone. `segments`
/// keeps each member feature's lines once worked out.
fn member<'a>(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    st: &'a ModelState,
    f: &Feature,
    m: &Member,
    to_component: &crate::Mat,
    segments: &mut BTreeMap<u64, Lines3>,
) -> Result<Option<((Vec3, Vec3), &'a solidcraft_kernel::Body, (f64, f64, f64))>> {
    let Some(source) = doc.feature(m.feature.0) else { return Ok(None) };
    let FeatureKind::FrameMember { profile, .. } = &source.kind else { return Ok(None) };
    let Some(body) = line_body(st, source.id, &m.line) else { return Ok(None) };
    // The member's line, its body and the face are then all in `f`'s component's frame.
    if source.component != f.component || doc.model_body_component(body) != f.component || doc.model_body_offset(body).is_some() {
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

/// The stored width, height and outer corner radius of a member's section, which must be a
/// rectangular hollow section's.
fn section(vals: &BTreeMap<String, Value>, profile: &MemberProfile) -> Result<(f64, f64, f64)> {
    let rhs = || invalid("not supported yet: a joint plate takes rectangular hollow sections");
    let MemberProfile::Library { profile } = profile else { return Err(rhs()) };
    let profile = profile.resolve(|name, e, kind| crate::eval::val(vals, e, kind).map_err(|err| invalid(format!("profile `{name}`: {err}"))))?;
    let Profile::RectTube { width, height, outer_radius: Some(outer_radius), .. } = profile.filled() else { return Err(rhs()) };
    Ok((width, height, outer_radius))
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
    let (width, height, _) = section(vals, profile)?;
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
/// from its slot ([`JOINT_SLOTS`]); the slots left empty go to `st.pattern_left_out`.
pub(crate) fn evaluate(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &mut ModelState) -> Result<()> {
    let mut filled = Vec::new();
    for (j, joint) in laid_out(doc, vals, f, st)?.into_iter().enumerate() {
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

/// What the layout changed or couldn't do, the packers it adds (one line a member and side) and
/// the gaps too thin for one, joint by joint, without building anything.
pub fn checks(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &ModelState) -> Result<Vec<Check>> {
    let fit = match &f.kind {
        FeatureKind::FrameJointPlate { fit_holes, .. } => fit_holes.unwrap_or(0),
        _ => 0,
    };
    let mut out = Vec::new();
    let warn = |text: String| Check { level: Level::Warn, text };
    for joint in laid_out(doc, vals, f, st)? {
        let line = |i: usize| joint.lines.get(i).map_or("?", String::as_str);
        for note in &joint.layout.notes {
            out.push(warn(match note {
                recipe::Note::ArcRefused => "Arc refused: the corners don't sit on one circle; straight edges used".into(),
                recipe::Note::CutbackLimited => "Corner cut-back limited by a short edge".into(),
            }));
        }
        for &i in &joint.layout.short {
            out.push(warn(format!("Can't fit {fit} holes on {} within 1500 mm", line(i))));
        }
        // A member the hole lines miss, or the plate leaves no room on, is held by nothing there.
        for i in joint.layout.bare.iter().filter(|i| !joint.layout.short.contains(i)) {
            out.push(warn(format!(
                "No holes fit on {}: the hole lines miss its face or the plate leaves no room; give it a longer reach (or fit the reach to the holes), or a smaller gauge, edge distance or end clearance",
                line(*i)
            )));
        }
        let layout = &joint.layout;
        for (far, slabs, thin) in [(false, &layout.packers, &layout.thin), (true, &layout.far_packers, &layout.far_thin)] {
            let at = |i: usize| if far { format!("over the far plate at {}", line(i)) } else { format!("under {}", line(i)) };
            let info = |text: String| Check { level: Level::Info, text };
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
