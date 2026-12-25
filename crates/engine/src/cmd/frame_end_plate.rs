//! Endplate Connectors: one end plate type fitted to many frame member ends.
use super::CommandSpec;
use super::features::built_length;
use crate::params::bad;
use crate::schema::end_cap::Direction;
use crate::schema::end_plate::{
    ChamfersParams, EndPlateParams, EndPlateResult, InspectCheck, InspectEnd, InspectFit, InspectMating, InspectMatingHole, InspectParams,
    InspectPart, InspectResult, InspectRun, InspectScanLine, InspectUnsupported, LeftOut, MatingParams, SplitParams, SplitResult,
};
use crate::schema::{Contract, TypedContract, output_schema_for};
use crate::{Result, Session};
use serde_json::{Value, json};
use solidcraft_doc::config::{Column, ConfigFaceTarget};
use solidcraft_doc::end_plate::{self, Chamfers, CheckLevel, End, FacePlate, Hole, Mating, Plate, PlateNums, TiltAxis};
use solidcraft_doc::end_plate_mating::{self, HoleState, MatingKind};
use solidcraft_doc::end_plate_support;
use solidcraft_doc::expr::Kind;
use solidcraft_doc::{Expr, Feature, FeatureKind, PlaneRef, end_cap, frame};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::profile::line_family::LineFamily;
use solidcraft_kernel::api::{Vec2, Vec3, WallVerdict};
use solidcraft_kernel::hatch::Mark;
use std::collections::BTreeMap;

const CONTRACT: TypedContract<EndPlateParams> = TypedContract::new();
const INSPECT_CONTRACT: TypedContract<InspectParams> = TypedContract::new();
const SPLIT_CONTRACT: TypedContract<SplitParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("frame.end_plate", "Endplate Connector", crate::checked!("frame.end_plate", end_plate_cmd)).begins_edit()
        .contract(&CONTRACT)
        .output(output_schema_for::<EndPlateResult>)
        .at("WELDMENTS", "CREATE")
        .icon("end_plate")
        .params(concat!("faces: [{face:[x,y,z],body,index,path?,number?,turn?}] planar end faces of frame members, picked in world mm (1–256): any flat end, square or cut about one profile axis; the first that fits sets the type's profile and cut, and ends of another profile or cut, picked twice, or already on another Endplate Connector are left out (listed in the reply's left_out with the reason; none fitting is refused); number: the end's number in the plate names (default: one past the highest); turn: degrees the end's plates, their holes and mating holes are turned about the profile's centre, anticlockwise seen from outside the member (default 0; 180 flips them; the member stays); mark?: the type's mark (default the next EP-n no other type has and no body is called after); plate?: {x0,x1,y0,y1 (the outline from the profile's centre along its x and y), thickness, hole? (default the bolt's clearance: M4 4.5, M5 5.5, M6 6.6, M8 9, M10 11, M12 up the bolt + 2), edge_limit? (the Hole Edge Limit: the least distance from a hole's edge to the plate's edge, for editing and the checks; default 0), chamfer?: {corner?, bottom? (the Top Chamfer: the member side, welded to it), top? (the Bottom Chamfer: the face away from the member), hole_bottom?, hole_top? (the same for the holes)}} (default: the bounding box of every end's section where its member meets the plate, and 20 mm all round, 10 thick, no chamfers); holes?: [{x,y,vertical?}] (at most 64, shared by both plates; vertical: the slot runs along y); bolt? (default 16); slot?: the end plate's slot length centre to centre (default 0: round holes); face_plate?: {plate's fields, slot?} (default none; hole defaults to the end plate's); mating?: {hole?, slot?, hole_top?, hole_bottom?} the Mating Surface: holes cut through the member face each end plate bolts to, found by itself per end (default none; hole defaults to the end plate's, the rest to 0; not with face_plate; a redefine that leaves it out keeps the type's unless it gives a face plate, null takes it off); trim_unsupported?: cut off the parts of the plates with nothing underneath at any end that has something there, worked out again whenever the model changes (a flat face touching the outer plate counts, of any body, and the member's own outline is always kept; no hole is moved; a cut that would split the plate is left out with a warning; default false; a redefine that leaves it out keeps the type's); direction?: outward|inward (default inward: the member is cut back by the plates' thickness; outward: the plates stand past the end). One end plate body per end, named `<mark>.<number>`, and `<mark>.<number> FP` for its face plate", feature_common_doc!(), " → left_out: [{index, reason}]")),
    CommandSpec::new("frame.end_plate.inspect", "Inspect Endplate Connector", crate::checked!("frame.end_plate.inspect", inspect))
        .icon("inspect")
        .noundo()
        .read_only()
        .contract(&INSPECT_CONTRACT)
        .output(output_schema_for::<InspectResult>)
        .params("feature: id|name of an Endplate Connector, mating_kind?: the kind of mating face (its place in the reply's mating) to give scan lines and hole clearances for (default none: no kind's) → mark, variant (the profile and cut it fits), section: the profile's section where the member meets the end plate (the end face, or behind it for inward plates), in plate mm (outline first, then holes; from the first end that resolves), beside: the faces facing that end's plates of the nearest body in front of them (up to the plates' larger side away, at most 2000 mm, or the plates' thickness into them; each face only where no nearer one hides it), in plate mm (each region's outline, then its holes), ends: [{number, body, face_body, turn}] (body: the end plate's, null while the end is skipped; turn: degrees its plates are turned), checks: [{level: ok|info|warn|err, text, mating?, kind?}], fitting: [{body, index, point}] (member end faces, as the design is now, that would fit and no Endplate Connector has yet; at most 256), mating: [{label, ends, thickness, tube, taper, gap, outline, lines: [{from, to, runs: [{at, verdict}]}], holes: [{state, clearance}], plate: [verdict], conflicts}] (the kinds of mating face, most ends first, in plate mm; verdicts flat|root_radius|corner_radius|behind|off|open|proud; hole states clear|shared|on_root|on_corner|behind|off|no_partner|overlap); a check line of the Mating Surface's has mating: true, and kind when it is about one kind; unsupported: {can_trim, reason, parts: [{face, everywhere, ends, outline, hatch: [[from, to]]}]} (the parts of the plates with nothing underneath, in plate mm, cut off or not: everywhere: at every end that has something there, what trim_unsupported cuts; else at the ends listed)"),
    CommandSpec::new("frame.end_plate.split", "Split Endplate Connector", crate::checked!("frame.end_plate.split", split))
        .icon("end_plate")
        .contract(&SPLIT_CONTRACT)
        .output(output_schema_for::<SplitResult>)
        .params("feature: id|name of an Endplate Connector, ends: [number] (1–256; some of its ends, not all) → feature, mark, would_fail: [feature names] (those the moved plates' old names broke): a new Endplate Connector with the next free mark, a copy of the type and those ends, which leave the original; their plates take the new mark, and what is set on them (material, colour, mass, named selections) goes with them"),
];

/// What `frame.end_plate` refuses with a face plate and a Mating Surface together.
const FACE_OR_MATING: &str = "a connector has a face plate or a mating surface, not both";

/// The highest end number a pick may give.
const MAX_NUMBER: u32 = 1_000_000;

/// The picked face's outward normal, as stored.
fn picked_normal(plane: &PlaneRef) -> Option<Vec3> {
    match plane {
        PlaneRef::Face { plane, .. } => Some(plane.normal()),
        _ => None,
    }
}

/// `v`, a direction in the frame of the component `component` the end pick `plane` was made in,
/// in world coordinates: picks made in different components, and the frames of their ends,
/// compare there (as it is without an anchor).
fn world_dir(s: &Session, plane: &PlaneRef, component: u64, v: Vec3) -> Vec3 {
    match super::sketch::face::anchor(plane).and_then(|a| a.author_frame(&s.doc, component).ok()) {
        Some(frame) => solidcraft_doc::apply_vector(&frame, v),
        None => v,
    }
}

/// The ends the Endplate Connectors have, but `except`'s (the one being edited): an end is known
/// by its member and which way its face looks along it (in world coordinates, [`world_dir`]).
fn taken_ends(s: &Session, except: Option<u64>) -> Vec<(String, end_cap::Member, Vec3)> {
    s.doc
        .features
        .iter()
        .filter(|f| Some(f.id) != except)
        .filter_map(|f| match &f.kind {
            FeatureKind::FrameEndPlate { mark, ends, .. } => Some(ends.iter().filter_map(|e| {
                let n = world_dir(s, &e.plane, f.component, picked_normal(&e.plane)?);
                Some((mark.clone(), e.member.clone(), n))
            })),
            _ => None,
        })
        .flatten()
        .collect()
}

/// `a` · `b`: how far `b` reaches along `a` (the kernel's [`solidcraft_kernel::affine::distance_along`]).
fn along(a: Vec3, b: Vec3) -> f64 {
    solidcraft_kernel::affine::distance_along([0.0; 3], a.into(), b.into())
}

/// The planar faces looked at for [`fitting`], at most.
const MAX_FITTING_FACES: usize = 4096;

/// A planar face of a frame member's body that crosses the member's line: a face an end can be.
pub struct MemberEndFace {
    /// The body's place in the state's `bodies`.
    pub body: usize,
    /// The face's index on the body.
    pub index: usize,
    pub member: end_cap::Member,
    /// The face's outward normal.
    pub normal: Vec3,
}

/// The faces of the frame members' bodies in `st` (built from `doc`) that an end can be, body by
/// body in the state's order: the planar ones across the member's line. A face along the member is
/// never an end. What [`fitting`] tries, and what the view picks while the Endplate Connector
/// picks ends.
pub fn member_end_faces<'a>(doc: &'a solidcraft_doc::Document, st: &'a solidcraft_doc::ModelState) -> impl Iterator<Item = MemberEndFace> + 'a {
    // Each body's member and the direction of its line, each Frame Member feature laid out once
    // for all its bodies (once per body made it O(members²)).
    let mut by_feature = std::collections::BTreeMap::<u64, Vec<usize>>::new();
    for (i, b) in st.bodies.iter().enumerate() {
        if doc.feature(b.feature).is_some_and(|f| matches!(f.kind, FeatureKind::FrameMember { .. })) {
            by_feature.entry(b.feature).or_default().push(i);
        }
    }
    let mut members: Vec<Option<(end_cap::Member, Vec3)>> = vec![None; st.bodies.len()];
    for (feature, bodies) in by_feature {
        let Some(source) = doc.feature(feature) else { continue };
        let names: Vec<&str> = bodies.iter().filter_map(|&i| st.bodies.get(i)).map(|b| b.name.as_str()).collect();
        let Ok(lines) = frame::members_of_bodies(doc, st, source, &names) else { continue };
        let named: Vec<(usize, String)> = bodies.into_iter().zip(lines).filter_map(|(i, line)| Some((i, line?))).collect();
        let asked: Vec<&str> = named.iter().map(|(_, line)| line.as_str()).collect();
        for ((i, line), axis) in named.iter().zip(end_cap::member_axes(doc, st, source, &asked)) {
            if let (Ok(axis), Some(slot)) = (axis, members.get_mut(*i)) {
                *slot = Some((end_cap::Member { feature: source.id.into(), line: line.clone() }, axis));
            }
        }
    }
    st.bodies.iter().zip(members).enumerate().flat_map(|(i, (b, member))| {
        let faces = member.map(|(member, axis)| {
            (0..b.body.face_count()).filter_map(move |index| {
                let normal = b.body.planar_face(index)?.normal();
                (along(normal, axis).abs() > 1e-3).then(|| MemberEndFace { body: i, index, member: member.clone(), normal })
            })
        });
        faces.into_iter().flatten()
    })
}

/// The frame member end faces, as the design is now, that would fit `variant` and that no
/// Endplate Connector has yet (at most [`end_plate::MAX_ENDS`]): what the editor lights.
fn fitting(s: &Session, variant: &end_plate::Variant) -> Vec<InspectFit> {
    let st = s.model.state();
    let vals = s.doc.evaluation_values();
    let taken = taken_ends(s, None);
    let mut out = Vec::new();
    for (looked, MemberEndFace { body, index, member, normal }) in member_end_faces(&s.doc, &st).enumerate() {
        if looked >= MAX_FITTING_FACES || out.len() >= end_plate::MAX_ENDS {
            return out;
        }
        let Some(b) = st.bodies.get(body) else { continue };
        let Some(point) = end_cap::face_inside_point(&b.body, index) else { continue };
        let Ok(plane) =
            super::sketch::face::capture(s, &json!({"face": [point.x, point.y, point.z], "body": b.name, "index": index}), "frame.end_plate.inspect")
        else {
            continue;
        };
        let end = End { plane, member: member.clone(), number: 0, turn: 0.0 };
        let Ok(fr) = end_plate::end_frame(&s.doc, &vals, s.active_component, &st, &end) else { continue };
        let out_axis = world_dir(s, &end.plane, s.active_component, fr.plane.normal());
        let normal = picked_normal(&end.plane).map(|n| world_dir(s, &end.plane, s.active_component, n)).unwrap_or(normal);
        let side = |n: Vec3| along(n, out_axis) > 0.0;
        if taken.iter().any(|(_, m, n)| *m == member && side(*n) == side(normal)) || end_plate::misfit(variant, &fr.variant).is_some() {
            continue;
        }
        out.push(InspectFit { body: b.name.clone(), index, point: [point.x, point.y, point.z] });
    }
    out
}

/// `x` mm as an expression.
fn mm(x: f64) -> Expr {
    Expr::new(format!("{} mm", (x * 1e4).round() / 1e4 + 0.0))
}

fn chamfers(c: Option<ChamfersParams>) -> Chamfers {
    let c = c.unwrap_or_default();
    let len = |v: Option<crate::schema::LengthExpr>| v.map_or_else(|| Expr::from("0 mm"), |v| v.0);
    Chamfers { corner: len(c.corner), top: len(c.top), bottom: len(c.bottom), hole_top: len(c.hole_top), hole_bottom: len(c.hole_bottom) }
}

/// The Mating Surface `m` asks for: the hole more than 0, the slot and chamfers 0 or more, each a
/// length of at most 1000000 mm.
fn mating(s: &Session, m: MatingParams) -> Result<Mating> {
    let cmd = "frame.end_plate";
    let len = |v: Option<crate::schema::LengthExpr>| v.map_or_else(|| Expr::from("0 mm"), |v| v.0);
    let out = Mating { hole: m.hole.map(|v| v.0), slot: len(m.slot), hole_top: len(m.hole_top), hole_bottom: len(m.hole_bottom) };
    let sizes = [("hole", out.hole.as_ref()), ("slot", Some(&out.slot)), ("hole_top", Some(&out.hole_top)), ("hole_bottom", Some(&out.hole_bottom))];
    for (what, e) in sizes {
        let Some(e) = e else { continue };
        let v = built_length(s, e).map_err(|err| bad(cmd, format!("mating {what}: {err}")))?;
        let least = if what == "hole" { v > 0.0 } else { v >= 0.0 };
        if !(v.is_finite() && least && v <= 1e6) {
            let from = if what == "hole" { "more than 0" } else { "0 or more" };
            return Err(bad(cmd, format!("the mating {what} must be {from} and at most 1000000 mm")));
        }
    }
    Ok(out)
}

/// Whether the end face `plane` takes a plate of `variant` (none: the first end sets it): its end,
/// its frame and its picked normal, or why it is left out (another Endplate Connector has it, it is
/// `picked` already, it isn't a member end, or it is of another profile or cut).
fn fit(
    s: &Session,
    vals: &std::collections::BTreeMap<String, solidcraft_doc::expr::Value>,
    taken: &[(String, end_cap::Member, Vec3)],
    picked: &[(end_cap::Member, Vec3)],
    variant: Option<&end_plate::Variant>,
    plane: PlaneRef,
    turn: f64,
) -> std::result::Result<(End, end_plate::EndFrame, Vec3), String> {
    // A face an Endplate Connector made: its plate, or a member end it cut back.
    if let Some(anchor) = super::sketch::face::anchor(&plane)
        && let Some(FeatureKind::FrameEndPlate { mark, .. }) = s.doc.feature(anchor.target.origin_feature).map(|f| &f.kind)
    {
        return Err(format!("this end already has {mark}"));
    }
    let st = s.model.state();
    let member = end_cap::member(&s.doc, &st, &plane).map_err(|e| e.to_string())?;
    let end = End { plane, member, number: 0, turn };
    let fr = end_plate::end_frame(&s.doc, vals, s.active_component, &st, &end).map_err(|e| e.to_string())?;
    // In world coordinates, as `taken` has them: the pick is in the active component's frame.
    let axis = world_dir(s, &end.plane, s.active_component, fr.plane.normal());
    let side = |n: Vec3| along(n, axis) > 0.0;
    let normal = picked_normal(&end.plane).ok_or("the picked face is not an end of the member")?;
    let normal = world_dir(s, &end.plane, s.active_component, normal);
    let reason = if let Some((other, ..)) = taken.iter().find(|(_, m, n)| *m == end.member && side(*n) == side(normal)) {
        Some(format!("this end already has {other}"))
    } else if picked.iter().any(|(m, n)| *m == end.member && side(*n) == side(normal)) {
        Some("this end is picked twice".into())
    } else {
        match variant {
            None if matches!(fr.variant.profile, frame::MemberProfile::Sketch { .. }) => Some("not supported yet: sketch profiles".into()),
            None if matches!(fr.variant.profile, frame::MemberProfile::Custom { .. }) => Some("not supported yet: custom file profiles".into()),
            None => None,
            Some(want) => end_plate::misfit(want, &fr.variant),
        }
    };
    match reason {
        Some(reason) => Err(reason),
        None => Ok((end, fr, normal)),
    }
}

/// Why the face pick `pick` (as `frame.end_plate`'s `faces` take one) would be left out of the
/// Endplate Connector `feature` (none: a new type) that has the picks `picked` already, by the
/// rules `frame.end_plate` fits ends by; none when it fits. A new type takes its profile and cut
/// from the first of `picked` that fits, else from `pick` itself.
pub fn end_plate_refusal(s: &Session, feature: Option<u64>, picked: &[Value], pick: &Value) -> Option<String> {
    end_plate_refusals(s, feature, picked, std::slice::from_ref(pick)).pop().flatten()
}

/// [`end_plate_refusal`] for each of `picks` (at most [`end_plate::MAX_ENDS`]) in turn, as if
/// each one that fits were picked before the next: Apply to N's picks, in one pass.
pub fn end_plate_refusals(s: &Session, feature: Option<u64>, picked: &[Value], picks: &[Value]) -> Vec<Option<String>> {
    let cmd = "frame.end_plate";
    let vals = s.doc.evaluation_values();
    let taken = taken_ends(s, feature);
    let mut variant = feature.and_then(|id| match &s.doc.feature(id)?.kind {
        FeatureKind::FrameEndPlate { variant, .. } => Some(variant.clone()),
        _ => None,
    });
    let mut sides = Vec::new();
    for p in picked.iter().take(end_plate::MAX_ENDS) {
        let Ok(plane) = super::sketch::face::capture(s, p, cmd) else { continue };
        if let Ok((end, fr, normal)) = fit(s, &vals, &taken, &sides, variant.as_ref(), plane, 0.0) {
            variant.get_or_insert(fr.variant);
            sides.push((end.member, normal));
        }
    }
    let mut out = Vec::new();
    for pick in picks.iter().take(end_plate::MAX_ENDS) {
        let plane = match super::sketch::face::capture(s, pick, cmd) {
            Ok(plane) => plane,
            Err(e) => {
                out.push(Some(e.to_string()));
                continue;
            }
        };
        match fit(s, &vals, &taken, &sides, variant.as_ref(), plane, 0.0) {
            Ok((end, fr, normal)) => {
                variant.get_or_insert(fr.variant);
                sides.push((end.member, normal));
                out.push(None);
            }
            Err(why) => out.push(Some(why)),
        }
    }
    out
}

fn end_plate_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "frame.end_plate";
    let args: EndPlateParams = crate::schema::read(cmd, p)?;
    let allowed = CONTRACT.allowed_keys();
    if let Some(key) = p.as_object().and_then(|object| object.keys().find(|key| !allowed.contains(key.as_str()))) {
        return Err(bad(cmd, format!("unknown parameter `{key}`")));
    }
    if args.faces.is_empty() || args.faces.len() > end_plate::MAX_ENDS {
        return Err(bad(cmd, format!("pick 1 to {} member ends", end_plate::MAX_ENDS)));
    }
    if args.holes.len() > end_plate::MAX_HOLES {
        return Err(bad(cmd, format!("a plate has at most {} holes", end_plate::MAX_HOLES)));
    }
    if let Some(n) = args.faces.iter().filter_map(|f| f.number).find(|n| !(1..=MAX_NUMBER).contains(n)) {
        return Err(bad(cmd, format!("end number {n} must be from 1 to {MAX_NUMBER}")));
    }
    let most = crate::schema::frame::MAX_TURN_DEGREES;
    if args.faces.iter().filter_map(|f| f.turn).any(|t| !(t.is_finite() && t.abs() <= most)) {
        return Err(bad(cmd, format!("an end's `turn` must be a number of degrees within ±{most}")));
    }
    let marks: Vec<String> = s
        .doc
        .features
        .iter()
        .filter_map(|f| match &f.kind {
            FeatureKind::FrameEndPlate { mark, .. } => Some(mark.clone()),
            _ => None,
        })
        .collect();
    let mark = match args.mark.as_deref().map(str::trim) {
        Some("") => return Err(bad(cmd, "the mark can't be empty")),
        Some(mark) if mark.chars().count() > 64 => return Err(bad(cmd, "the mark can be at most 64 characters")),
        Some(mark) if marks.iter().any(|m| m == mark) => return Err(bad(cmd, format!("another Endplate Connector is already {mark}"))),
        Some(mark) => mark.to_string(),
        None => end_plate::next_mark(&s.doc),
    };
    let taken = taken_ends(s, None);
    let vals = s.doc.evaluation_values();
    // A redefine fits the ends to the type being edited: `timeline.redefine` leaves it in the
    // design suppressed, its ends and mark let go.
    let redefined = s.doc.features.iter().find_map(|f| match &f.kind {
        FeatureKind::FrameEndPlate { ends, mark, variant, mating, trim_unsupported, .. } if f.suppressed && ends.is_empty() && mark.is_empty() => {
            Some((variant.clone(), mating.clone(), *trim_unsupported))
        }
        _ => None,
    });
    let (mut variant, kept, trimmed) = redefined.map_or((None, None, false), |(v, m, t)| (Some(v), m, t));
    // Left out, a redefine keeps the type's Mating Surface, unless it gives a face plate (which
    // unticks it); null takes it off.
    let mating = match (p.get("mating"), args.mating) {
        (_, Some(m)) => Some(mating(s, m)?),
        (None, None) if args.face_plate.is_none() => kept,
        _ => None,
    };
    if args.face_plate.is_some() && mating.is_some() {
        return Err(bad(cmd, FACE_OR_MATING));
    }
    // The ends fitted: their sections set the default plate.
    let mut frames: Vec<end_plate::EndFrame> = Vec::new();
    // Each end fitted: its pick's index, the end, the number asked for, its side of the member.
    let mut fitted: Vec<(usize, End, Option<u32>, Vec3)> = Vec::new();
    let mut left_out = Vec::new();
    for (index, pick) in args.faces.into_iter().enumerate() {
        let mut value = json!({"face": pick.face.0, "body": pick.body, "index": pick.index});
        if let Some(path) = pick.path {
            value["path"] = json!(path);
        }
        let plane = super::sketch::face::capture(s, &value, cmd)?;
        let sides: Vec<_> = fitted.iter().map(|(_, e, _, n)| (e.member.clone(), *n)).collect();
        // Within one turn, so a whole turn is none.
        let turn = pick.turn.map_or(0.0, |t| t.rem_euclid(360.0)).min(360.0) % 360.0;
        let (end, fr, normal) = match fit(s, &vals, &taken, &sides, variant.as_ref(), plane, turn) {
            Ok(fit) => fit,
            Err(reason) => {
                left_out.push(LeftOut { index, reason });
                continue;
            }
        };
        // Pin each member's name to its line, so the plate finds its member after renames and
        // when other lines come and go.
        if let Some(anchor) = super::sketch::face::anchor(&end.plane)
            && let Some(pins) = super::browser::member_pins(s, anchor.target.origin_feature)
        {
            let source = s.doc_mut().feature_mut(anchor.target.origin_feature).ok_or_else(|| bad(cmd, "the member's feature disappeared"))?;
            if let FeatureKind::FrameMember { names, .. } = &mut source.kind {
                if names.len().saturating_add(pins.keys().filter(|id| !names.contains_key(*id)).count()) > frame::MAX_MEMBERS {
                    return Err(bad(cmd, "too many member names to pin"));
                }
                names.extend(pins);
                source.body_names.clear();
            }
        }
        variant.get_or_insert(fr.variant.clone());
        frames.push(fr);
        super::sketch::face::capture_positions(s, &end.plane)?;
        fitted.push((index, end, pick.number, normal));
    }
    let Some(variant) = variant.filter(|_| !frames.is_empty()) else {
        let first = left_out.into_iter().next().map_or_else(|| "no end takes a plate".into(), |l| l.reason);
        return Err(bad(cmd, first));
    };
    // Numbers asked for are kept; the rest count on from the highest.
    let mut next = fitted.iter().filter_map(|(_, _, n, _)| *n).max().unwrap_or(0);
    let mut ends = Vec::with_capacity(fitted.len());
    for (_, mut end, number, _) in fitted {
        end.number = match number {
            Some(n) if ends.iter().any(|e: &End| e.number == n) => return Err(bad(cmd, format!("two ends are numbered {n}"))),
            Some(n) => n,
            None => {
                next = next.saturating_add(1);
                next
            }
        };
        ends.push(end);
    }
    let len = |v: Option<crate::schema::LengthExpr>, default: &str| v.map_or_else(|| Expr::from(default), |v| v.0);
    let plate = match args.plate {
        Some(pl) => Plate {
            x0: pl.x0.0,
            x1: pl.x1.0,
            y0: pl.y0.0,
            y1: pl.y1.0,
            thickness: pl.thickness.0,
            hole: pl.hole.map(|v| v.0),
            edge_limit: pl.edge_limit.map(|v| v.0),
            chamfer: chamfers(pl.chamfer),
        },
        // The sections' bounding box and 20 mm all round: where each member meets the plate, 10
        // thick, behind any face plate (#30889). Mitres that slope opposite ways move them apart.
        None => {
            let inward = !matches!(args.direction, Some(Direction::Outward));
            let face_t = match &args.face_plate {
                Some(fp) if inward => Some(s.doc.eval(&fp.thickness.0, Kind::Length).map_err(|e| bad(cmd, e.to_string()))?),
                _ => None,
            };
            let direction = if inward { end_cap::Direction::Inward } else { end_cap::Direction::Outward };
            let depth = end_plate::back_depth(direction, 10.0, face_t);
            let outlines = frames.iter().flat_map(|fr| fr.section_at(depth).into_iter().next().unwrap_or_default());
            let (lo, hi) = outlines.fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(lo, hi), q| {
                ([lo[0].min(q[0]), lo[1].min(q[1])], [hi[0].max(q[0]), hi[1].max(q[1])])
            });
            if !lo.iter().chain(&hi).all(|v| v.is_finite()) {
                return Err(bad(cmd, "the member's section can't be worked out"));
            }
            Plate {
                x0: mm(lo[0] - 20.0),
                x1: mm(hi[0] + 20.0),
                y0: mm(lo[1] - 20.0),
                y1: mm(hi[1] + 20.0),
                thickness: "10 mm".into(),
                hole: None,
                edge_limit: None,
                chamfer: chamfers(None),
            }
        }
    };
    let face = args.face_plate.map(|fp| FacePlate {
        plate: Plate {
            x0: fp.x0.0,
            x1: fp.x1.0,
            y0: fp.y0.0,
            y1: fp.y1.0,
            thickness: fp.thickness.0,
            hole: fp.hole.map(|v| v.0),
            edge_limit: fp.edge_limit.map(|v| v.0),
            chamfer: chamfers(fp.chamfer),
        },
        slot: len(fp.slot, "0 mm"),
    });
    let kind = FeatureKind::FrameEndPlate {
        mark,
        variant,
        ends,
        plate,
        holes: args.holes.into_iter().map(|h| Hole { x: h.x.0, y: h.y.0, vertical: h.vertical }).collect(),
        bolt: len(args.bolt, "16 mm"),
        slot: len(args.slot, "0 mm"),
        face,
        mating,
        trim_unsupported: args.trim_unsupported.unwrap_or(trimmed),
        direction: match args.direction {
            Some(Direction::Outward) => end_cap::Direction::Outward,
            Some(Direction::Inward) | None => end_cap::Direction::Inward,
        },
    };
    for (label, expr, kind) in kind.inputs() {
        super::features::check_expr(s, &expr, kind, cmd, label)?;
    }
    let mut out = super::features::add_feature_in(s, p, kind, false)?;
    if let Some(o) = out.as_object_mut() {
        o.insert("left_out".into(), serde_json::to_value(&left_out).map_err(|e| bad(cmd, e.to_string()))?);
    }
    Ok(out)
}

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "frame.end_plate.inspect";
    let args: InspectParams = crate::schema::read(cmd, p)?;
    let id = super::edit::feature_id(s, p.get("feature"), cmd)?;
    let f = s.doc.feature(id).ok_or_else(|| bad(cmd, "no such feature"))?;
    let FeatureKind::FrameEndPlate { mark, variant, ends, plate, holes, bolt, slot, face, mating, trim_unsupported, direction, .. } = &f.kind else {
        return Err(bad(cmd, format!("{} is not an Endplate Connector", f.name)));
    };
    let doc_err = |e: solidcraft_doc::DocError| bad(cmd, e.to_string());
    let vals = s.doc.evaluation_values();
    let ep = end_plate::nums(&vals, plate, bolt, slot).map_err(doc_err)?;
    let fp = match face {
        Some(fc) => {
            let mut n = end_plate::nums(&vals, &fc.plate, bolt, &fc.slot).map_err(doc_err)?;
            if fc.plate.hole.is_none() {
                n.hole = ep.hole;
            }
            Some(n)
        }
        None => None,
    };
    let at = end_plate::holes_at(&vals, holes).map_err(doc_err)?;
    let d = built_length(s, bolt).map_err(doc_err)?;
    // The checks get finite numbers only.
    let finite = |p: &PlateNums| [p.x0, p.x1, p.y0, p.y1, p.t, p.hole, p.slot, p.limit].iter().chain(&p.ch).all(|v| v.is_finite());
    if !(d.is_finite() && finite(&ep) && fp.as_ref().is_none_or(finite) && at.iter().all(|h| h.x.is_finite() && h.y.is_finite())) {
        return Err(bad(cmd, "the plate's sizes and hole positions must be finite numbers"));
    }
    let before = s.model.state_before(id);
    let frame_of = |e: &End| end_plate::end_frame(&s.doc, &vals, f.component, &before, e).ok();
    let first = ends.iter().find_map(frame_of);
    // The faces of the body the first end's plates face, from the stack's outer face, over both
    // plates' bounds.
    let stack = ep.t + fp.as_ref().map_or(0.0, |p| p.t);
    let outer_z = if *direction == end_cap::Direction::Inward { 0.0 } else { stack };
    let bounds = fp.iter().fold([ep.x0, ep.y0, ep.x1, ep.y1], |b, p| [b[0].min(p.x0), b[1].min(p.y0), b[2].max(p.x1), b[3].max(p.y1)]);
    let beside = first.as_ref().map(|fr| end_plate_mating::beside(&s.doc, &before, f, fr, outer_z, bounds, stack)).unwrap_or_default();
    // Where the member meets the end plate (#30889): behind the end face for inward plates.
    let depth = end_plate::back_depth(*direction, ep.t, fp.as_ref().map(|p| p.t));
    let section = first.map(|fr| fr.section_at(depth)).unwrap_or_default();
    // The type's own lines are about its plate as it stands unturned (without such an end, only
    // what doesn't depend on the member); each turned plate gets a line of its own.
    let unturned = ends.iter().filter(|e| e.turn == 0.0).find_map(frame_of).map(|fr| fr.section_at(depth)).unwrap_or_default();
    let turned: Vec<InspectCheck> = ends
        .iter()
        .filter(|e| e.turn != 0.0)
        .filter_map(|e| {
            let line = end_plate::turned_check(&format!("{mark}.{}", e.number), e.turn, &ep, &at, &frame_of(e)?.section_at(depth))?;
            Some(InspectCheck { level: "warn".into(), text: line.text, mating: false, kind: None })
        })
        .collect();
    // What nothing touches from below, on the ends that take a plate (none when the plate can't be
    // built: its checks say why).
    let fits = |e: &End| frame_of(e).filter(|fr| end_plate::misfit(variant, &fr.variant).is_none()).map(|fr| (e.number, fr));
    let on: Vec<_> = ends.iter().filter_map(fits).collect();
    let bare = end_plate_support::unsupported(&s.doc, &before, f, &on, &ep, fp.as_ref(), &at, *direction).unwrap_or_default();
    // The holes the cut reaches, and why nothing was cut, while it is asked for.
    let trimmed = trim_unsupported.then(|| match &bare.why_not {
        Some(why) => vec![format!("The unsupported areas were not removed: {why}")],
        None => end_plate_support::holes_reached(&ep, &at, &bare.removed),
    });
    let trimmed = trimmed.into_iter().flatten().map(|text| InspectCheck { level: "warn".into(), text, mating: false, kind: None });
    let built = plates_built(s, f);
    let profile = match &variant.profile {
        frame::MemberProfile::Library { profile } => profile.resolve(|_, e, kind| s.doc.eval(e, kind)).map_err(doc_err)?.description(),
        frame::MemberProfile::Sketch { .. } => "Sketch profile".into(),
        frame::MemberProfile::Custom { label, .. } => label.clone(),
    };
    let variant_fit = variant;
    let variant = if variant.tilt < 0.05f64.to_radians() {
        format!("{profile}, square cut")
    } else {
        format!("{profile}, {:.1}° about {}", variant.tilt.to_degrees(), if variant.axis == TiltAxis::X { "x" } else { "y" })
    };
    // The mating faces the connector found as it placed its plates. A model read back from a saved
    // cache keeps none until the connector evaluates again: found again here, never read as none.
    let fresh;
    let report = match s.model.result(id).filter(|r| mating.is_some() && r.error.is_none() && !r.skipped) {
        Some(r) => match r.state.mating_report(id) {
            Some(report) => Some(report),
            None => {
                fresh = end_plate_mating::report_afresh(&s.doc, f, &before);
                fresh.as_ref()
            }
        },
        None => None,
    };
    // Its check lines come first, each kind's naming it: the info ones are its own two.
    let info = |t: &str| t.ends_with(": nothing behind this plate") || t.ends_with(": taper washers needed");
    let mating_checks = report.into_iter().flat_map(|r| {
        r.lines.iter().map(|t| InspectCheck {
            level: if info(t) { "info" } else { "warn" }.into(),
            text: t.clone(),
            mating: true,
            kind: r.kinds.iter().position(|k| k.checks.contains(t)),
        })
    });
    let checks = mating_checks
        .chain(turned)
        .chain(trimmed)
        .chain(end_plate::checks(&ep, fp.as_ref(), &at, d, &unturned).into_iter().map(|c| {
            InspectCheck {
                level: match c.level {
                    CheckLevel::Ok => "ok",
                    CheckLevel::Info => "info",
                    CheckLevel::Warn => "warn",
                    CheckLevel::Err => "err",
                }
                .into(),
                text: c.text,
                mating: false,
                kind: None,
            }
        }))
        .collect();
    // Each kind; the one asked for with its scan lines and clearances, asked of the kernel now
    // (without them when it refuses).
    let mating = report
        .map(|r| {
            let scanned = |k: usize| (args.mating_kind == Some(k)).then(|| r.scanned(k)).flatten();
            r.kinds.iter().enumerate().map(|(k, kind)| inspect_kind(scanned(k).unwrap_or_else(|| kind.clone()))).collect()
        })
        .unwrap_or_default();
    let out = InspectResult {
        mark: mark.clone(),
        variant,
        section,
        beside,
        ends: ends
            .iter()
            .enumerate()
            .map(|(i, e)| InspectEnd {
                number: e.number,
                body: built.get(&(2 * i)).cloned(),
                face_body: built.get(&(2 * i + 1)).cloned(),
                turn: e.turn,
            })
            .collect(),
        checks,
        fitting: fitting(s, variant_fit),
        mating,
        unsupported: inspect_unsupported(bare),
    };
    serde_json::to_value(out).map_err(|e| bad(cmd, e.to_string()))
}

/// The plates the Endplate Connector `f` builds, by their slots: 2·i is end i's plate, 2·i + 1 its face plate.
fn plates_built(s: &Session, f: &Feature) -> BTreeMap<usize, String> {
    let built = s.model.result(f.id).filter(|r| r.error.is_none() && !r.skipped);
    built
        .map(|r| {
            let made: Vec<String> = r.state.bodies.iter().filter(|b| b.feature == f.id).map(|b| b.name.clone()).collect();
            f.body_name_slots_left_out(made.len(), r.state.pattern_left_out(f.id)).into_iter().zip(made).collect()
        })
        .unwrap_or_default()
}

/// The unsupported parts, as inspect gives them: each with its hatch lines, 45° and an even step
/// for the plate's size apart.
fn inspect_unsupported(u: end_plate_support::Unsupported) -> InspectUnsupported {
    let mut parts = Vec::new();
    for (face, removed, partial) in [(false, u.removed, u.partial), (true, u.face_removed, u.face_partial)] {
        let all = std::iter::once((removed, Vec::new())).chain(partial);
        for (region, ends) in all.flat_map(|(regions, ends)| regions.into_iter().map(move |r| (r, ends.clone()))) {
            let bb = region.bounds();
            let step = ((bb.max - bb.min).len() / 40.0).clamp(4.0, 1000.0);
            let family = LineFamily { angle: std::f64::consts::FRAC_PI_4, origin: Vec2::ZERO, delta_x: 0.0, delta_y: step, dashes: Vec::new() };
            // A part the kernel won't hatch still has its outline.
            let marks = solidcraft_kernel::hatch::clip_line_family(&[family], &region).unwrap_or_default();
            let hatch = marks.into_iter().filter_map(|m| match m {
                Mark::Line { a, b } => Some([[a.x, a.y], [b.x, b.y]]),
                Mark::Dot { .. } => None,
            });
            let outline = region.loops().map(|l| l.polyline(0.05).iter().map(|v| [v.x, v.y]).collect()).collect();
            parts.push(InspectPart { face, everywhere: ends.is_empty(), ends, outline, hatch: hatch.collect() });
        }
    }
    InspectUnsupported { can_trim: u.supported, reason: u.why_not, parts }
}

/// A verdict of the kernel's wall scan, as inspect gives it.
fn verdict(v: WallVerdict) -> String {
    match v {
        WallVerdict::Flat => "flat",
        WallVerdict::RootRadius => "root_radius",
        WallVerdict::CornerRadius => "corner_radius",
        WallVerdict::Behind => "behind",
        WallVerdict::Off => "off",
        WallVerdict::Open => "open",
        WallVerdict::Proud => "proud",
    }
    .into()
}

/// A kind of mating face, as inspect gives it.
fn inspect_kind(k: MatingKind) -> InspectMating {
    let state = |s: HoleState| match s {
        HoleState::Clear => "clear",
        HoleState::Shared => "shared",
        HoleState::OnRoot => "on_root",
        HoleState::OnCorner => "on_corner",
        HoleState::Behind => "behind",
        HoleState::Off => "off",
        HoleState::NoPartner => "no_partner",
        HoleState::Overlap => "overlap",
    };
    InspectMating {
        conflicts: k.conflicts(),
        label: k.label,
        ends: k.ends,
        thickness: k.thickness,
        tube: k.tube,
        taper: k.taper,
        gap: k.gap,
        outline: k.outline,
        lines: k
            .lines
            .into_iter()
            .map(|((from, to), runs)| InspectScanLine {
                from,
                to,
                runs: runs.into_iter().map(|r| InspectRun { at: r.from, verdict: verdict(r.verdict) }).collect(),
            })
            .collect(),
        holes: k.holes.iter().map(|h| InspectMatingHole { state: state(h.state).into(), clearance: h.clearance }).collect(),
        plate: k.plate_on.into_iter().map(verdict).collect(),
    }
}

/// What the design keeps for the plates that went from the connector `from` to `to` (material, colour, own
/// mass, print face, named selections and so on) goes with them (#43213): `plates` gives each one's name
/// before and now. A face is known by the feature that made it as well, also of a plate that keeps its name.
/// The later features that name a plate do not follow: `split` reports them.
fn carry_plate_settings(s: &mut Session, (from, to): (u64, u64), plates: &BTreeMap<String, String>) {
    let ids = BTreeMap::from([(from, to)]);
    let renamed: Vec<(String, String)> = plates.iter().filter(|(was, now)| was != now).map(|(was, now)| (was.clone(), now.clone())).collect();
    let moved = |body: &str| plates.values().any(|now| now == body);
    let face_name = |name: &str| solidcraft_doc::remap_topology(name, &ids, plates);
    let face = |target: &mut ConfigFaceTarget| {
        if moved(&target.body) && target.origin_feature == from {
            target.origin_feature = to;
            target.name = face_name(&target.name);
        }
    };
    let doc = s.doc_mut();
    doc.rename_body_keys_batch(&renamed);
    doc.note_body_renames(renamed);
    for painted in doc.appearances.faces.iter_mut().filter(|painted| moved(&painted.body)) {
        painted.name = painted.name.as_deref().map(face_name);
    }
    doc.print_faces.values_mut().for_each(face);
    for column in &mut doc.configs.columns {
        if let Column::FaceAppearance(target) = column {
            face(target);
        }
    }
    for item in doc.named_selections.iter_mut().flat_map(|group| &mut group.items).filter_map(Value::as_object_mut) {
        let body = if item.get("type").and_then(Value::as_str) == Some("body") { "name" } else { "body" };
        if !item.get(body).and_then(Value::as_str).is_some_and(moved) || item.get("made_by").and_then(Value::as_u64) != Some(from) {
            continue;
        }
        item.insert("made_by".into(), json!(to));
        if body == "body"
            && let Some(name) = item.get("name").and_then(Value::as_str).map(face_name)
        {
            item.insert("name".into(), json!(name));
        }
    }
}

/// Moves some ends of an Endplate Connector to a new type: a copy of its fields with the next free
/// mark, right after it in the timeline, in one undo step. Each end keeps its number; its body
/// names go with it, a name the old mark made made again from the new one, and what was set on its
/// plates goes with them.
fn split(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "frame.end_plate.split";
    let args: SplitParams = crate::schema::read(cmd, p)?;
    let id = super::edit::feature_id(s, p.get("feature"), cmd)?;
    let f = s.doc.feature(id).cloned().ok_or_else(|| bad(cmd, "no such feature"))?;
    let FeatureKind::FrameEndPlate { mark: was, ends, face, .. } = &f.kind else {
        return Err(bad(cmd, format!("{} is not an Endplate Connector", f.name)));
    };
    if args.ends.is_empty() || args.ends.len() > end_plate::MAX_ENDS {
        return Err(bad(cmd, format!("name the ends to move (1 to {})", end_plate::MAX_ENDS)));
    }
    if let Some(n) = args.ends.iter().find(|n| !ends.iter().any(|e| e.number == **n)) {
        return Err(bad(cmd, format!("{was} has no end {n}")));
    }
    if ends.iter().all(|e| args.ends.contains(&e.number)) {
        return Err(bad(cmd, format!("every end of {was} would move: leave it at least one")));
    }
    let mark = end_plate::next_mark(&s.doc);
    let moves = |e: &End| args.ends.contains(&e.number);
    // Body-name slots go with their ends: 2·i for end i's plate, 2·i + 1 for its face plate.
    let slots = |names: &[String], moving: bool, rename: bool| -> Vec<String> {
        let made = |n: &str, e: &End| n == format!("{was}.{}", e.number) || n == format!("{was}.{} FP", e.number);
        names
            .iter()
            .enumerate()
            .filter_map(|(k, n)| ends.get(k / 2).filter(|e| moves(e) == moving).map(|e| if rename && made(n, e) { String::new() } else { n.clone() }))
            .collect()
    };
    let mut kind = f.kind.clone();
    if let FeatureKind::FrameEndPlate { mark: m, ends, .. } = &mut kind {
        m.clone_from(&mark);
        ends.retain(moves);
    }
    let idx = s.doc.feature_index(id).ok_or_else(|| bad(cmd, "no such feature"))?;
    // What fails already stays as it was: only what the split breaks is refused or reported.
    let (before_doc, before) = (s.doc.clone(), s.model.clone());
    let error = |s: &Session, f: u64| s.model.result(f).and_then(|r| r.error.clone());
    let was_failing = error(s, id);
    let selection = s.selection.clone();
    let doc = s.doc_mut();
    if let Some(src) = doc.feature_mut(id) {
        if let FeatureKind::FrameEndPlate { ends, .. } = &mut src.kind {
            ends.retain(|e| !moves(e));
        }
        src.body_names = slots(&f.body_names, false, false);
        src.requested_body_names = slots(&f.requested_body_names, false, false);
    }
    // Right after the type it comes from.
    let marker = doc.marker;
    doc.marker = Some(idx + 1);
    let made = doc.add_feature(kind, None);
    doc.marker = marker.map(|m| if m > idx { m + 1 } else { m });
    let new = made.map_err(|e| bad(cmd, e.to_string()))?;
    if let Some(nf) = doc.feature_mut(new) {
        nf.component = f.component;
        nf.body_names = slots(&f.body_names, true, true);
        nf.requested_body_names = slots(&f.requested_body_names, true, false);
    }
    // The moved ends' old names stay taken, as a redefine's removed ends' do: no later end of the
    // type takes one.
    for e in ends.iter().filter(|e| moves(e)) {
        doc.reserved_body_names.insert(format!("{was}.{}", e.number));
        if face.is_some() {
            doc.reserved_body_names.insert(format!("{was}.{} FP", e.number));
        }
    }
    s.refresh();
    if let Some(e) = error(s, id).filter(|e| was_failing.as_ref() != Some(e)).or_else(|| error(s, new).filter(|_| was_failing.is_none())) {
        return Err(bad(cmd, e));
    }
    // Each moved plate's name before and now; one that isn't built has the name it will get, unless another
    // body has that name (the end is skipped for it then): what is set on that body stays its own.
    let built = s.doc.feature(new).map(|f| plates_built(s, f)).unwrap_or_default();
    let state = s.model.state();
    let (before_names, own_names) = (slots(&f.body_names, true, false), slots(&f.body_names, true, true));
    let plates: BTreeMap<String, String> = before_names
        .into_iter()
        .zip(own_names)
        .enumerate()
        .filter(|(_, (name, _))| !name.is_empty())
        .map(|(slot, (name, own))| {
            let marked = || format!("{mark}{}", name.strip_prefix(was.as_str()).unwrap_or_default());
            let now = built.get(&slot).cloned().unwrap_or_else(|| if own.is_empty() { marked() } else { own });
            (name, now)
        })
        .filter(|(_, now)| state.body(now).is_none_or(|body| body.feature == new))
        .collect();
    carry_plate_settings(s, (id, new), &plates);
    // The rebuild let go of the plates selected under their old names.
    s.selection = selection;
    s.follow_body_renames_batch(&before_doc, &before.state(), &plates.into_iter().filter(|(was, now)| was != now).collect());
    // The features that used the moved plates' old names, as an edit reports them.
    let would_fail = super::edit::newly_broken_in_history(&before_doc, &before, &s.doc, &s.model).into_iter().map(|(name, _)| name).collect();
    serde_json::to_value(SplitResult { feature: new, mark, would_fail }).map_err(|e| bad(cmd, e.to_string()))
}
