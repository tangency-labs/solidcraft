//! Endplate Connectors: one end plate type fitted to many frame member ends.
use super::CommandSpec;
use crate::params::bad;
use crate::schema::end_cap::Direction;
use crate::schema::end_plate::{
    ChamfersParams, EndPlateParams, EndPlateResult, InspectCheck, InspectEnd, InspectFit, InspectParams, InspectResult, LeftOut,
};
use crate::schema::{Contract, TypedContract, output_schema_for};
use crate::{Result, Session};
use serde_json::{Value, json};
use solidcraft_doc::end_plate::{self, Chamfers, CheckLevel, End, FacePlate, Hole, Plate, PlateNums, TiltAxis};
use solidcraft_doc::expr::Kind;
use solidcraft_doc::{Expr, FeatureKind, PlaneRef, end_cap, frame};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec3;

const CONTRACT: TypedContract<EndPlateParams> = TypedContract::new();
const INSPECT_CONTRACT: TypedContract<InspectParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("frame.end_plate", "Endplate Connector", crate::checked!("frame.end_plate", end_plate_cmd)).begins_edit()
        .contract(&CONTRACT)
        .output(output_schema_for::<EndPlateResult>)
        .at("WELDMENTS", "CREATE")
        .icon("end_plate")
        .params("faces: [{face:[x,y,z],body,index,path?,number?}] planar end faces of frame members, picked in world mm (1–256): any flat end, square or cut about one profile axis; the first that fits sets the type's profile and cut, and ends of another profile or cut, picked twice, or already on another Endplate Connector are left out (listed in the reply's left_out with the reason; none fitting is refused); number: the end's number in the plate names (default: one past the highest); mark?: the type's mark (default the next free EP-n); plate?: {x0,x1,y0,y1 (the outline from the profile's centre along its x and y), thickness, hole? (default the bolt's clearance: M4 4.5, M5 5.5, M6 6.6, M8 9, M10 11, M12 up the bolt + 2), edge_limit? (the Hole Edge Limit: the least distance from a hole's edge to the plate's edge, for editing and the checks; default 0), chamfer?: {corner?, bottom? (the Top Chamfer: the member side, welded to it), top? (the Bottom Chamfer: the face away from the member), hole_bottom?, hole_top? (the same for the holes)}} (default: the section's bounding box and 20 mm all round, 10 thick, no chamfers); holes?: [{x,y,vertical?}] (at most 64, shared by both plates; vertical: the slot runs along y); bolt? (default 16); slot?: the end plate's slot length centre to centre (default 0: round holes); face_plate?: {plate's fields, slot?} (default none; hole defaults to the end plate's); direction?: outward|inward (default inward: the member is cut back by the plates' thickness; outward: the plates stand past the end). One end plate body per end, named `<mark>.<number>`, and `<mark>.<number> FP` for its face plate. Common name/body_names fields supported. → left_out: [{index, reason}]"),
    CommandSpec::new("frame.end_plate.inspect", "Inspect Endplate Connector", crate::checked!("frame.end_plate.inspect", inspect))
        .icon("inspect")
        .noundo()
        .read_only()
        .contract(&INSPECT_CONTRACT)
        .output(output_schema_for::<InspectResult>)
        .params("feature: id|name of an Endplate Connector → mark, variant (the profile and cut it fits), section: the profile's section on the end face in plate mm (outline first, then holes; from the first end that resolves), ends: [{number, body}] (body: the end plate's, null while the end is skipped), checks: [{level: ok|info|warn|err, text}], fitting: [{body, index, point}] (member end faces, as the design is now, that would fit and no Endplate Connector has yet; at most 256)"),
];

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
        let end = End { plane, member: member.clone(), number: 0 };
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
) -> std::result::Result<(End, end_plate::EndFrame, Vec3), String> {
    // A face an Endplate Connector made: its plate, or a member end it cut back.
    if let Some(anchor) = super::sketch::face::anchor(&plane)
        && let Some(FeatureKind::FrameEndPlate { mark, .. }) = s.doc.feature(anchor.target.origin_feature).map(|f| &f.kind)
    {
        return Err(format!("this end already has {mark}"));
    }
    let st = s.model.state();
    let member = end_cap::member(&s.doc, &st, &plane).map_err(|e| e.to_string())?;
    let end = End { plane, member, number: 0 };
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
        if let Ok((end, fr, normal)) = fit(s, &vals, &taken, &sides, variant.as_ref(), plane) {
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
        match fit(s, &vals, &taken, &sides, variant.as_ref(), plane) {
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
    let args: EndPlateParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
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
    let mut variant = s.doc.features.iter().find_map(|f| match &f.kind {
        FeatureKind::FrameEndPlate { ends, mark, variant, .. } if f.suppressed && ends.is_empty() && mark.is_empty() => Some(variant.clone()),
        _ => None,
    });
    let mut section = None;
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
        let (end, fr, normal) = match fit(s, &vals, &taken, &sides, variant.as_ref(), plane) {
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
        if section.is_none() {
            section = Some(fr.section);
            variant.get_or_insert(fr.variant);
        }
        super::sketch::face::capture_positions(s, &end.plane)?;
        fitted.push((index, end, pick.number, normal));
    }
    let Some(variant) = variant.filter(|_| section.is_some()) else {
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
        // The section's bounding box and 20 mm all round.
        None => {
            let outline = section.as_ref().and_then(|s| s.first()).map(Vec::as_slice).unwrap_or_default();
            let (lo, hi) = outline.iter().fold(([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]), |(lo, hi), q| {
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
        mating: None,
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
    serde_json::from_value::<InspectParams>(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let id = super::edit::feature_id(s, p.get("feature"), cmd)?;
    let f = s.doc.feature(id).ok_or_else(|| bad(cmd, "no such feature"))?;
    let FeatureKind::FrameEndPlate { mark, variant, ends, plate, holes, bolt, slot, face, .. } = &f.kind else {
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
    let d = s.doc.eval(bolt, Kind::Length).map_err(doc_err)?;
    // The checks get finite numbers only.
    let finite = |p: &PlateNums| [p.x0, p.x1, p.y0, p.y1, p.t, p.hole, p.slot, p.limit].iter().chain(&p.ch).all(|v| v.is_finite());
    if !(d.is_finite() && finite(&ep) && fp.as_ref().is_none_or(finite) && at.iter().all(|h| h.x.is_finite() && h.y.is_finite())) {
        return Err(bad(cmd, "the plate's sizes and hole positions must be finite numbers"));
    }
    let before = s.model.state_before(id);
    let section =
        ends.iter().find_map(|e| end_plate::end_frame(&s.doc, &vals, f.component, &before, e).ok()).map(|fr| fr.section).unwrap_or_default();
    // The bodies built, by their slots: 2·i is end i's plate, 2·i + 1 its face plate.
    let built: std::collections::BTreeMap<usize, String> = s
        .model
        .result(id)
        .filter(|r| r.error.is_none() && !r.skipped)
        .map(|r| {
            let made: Vec<String> = r.state.bodies.iter().filter(|b| b.feature == id).map(|b| b.name.clone()).collect();
            f.body_name_slots_left_out(made.len(), r.state.pattern_left_out(id)).into_iter().zip(made).collect()
        })
        .unwrap_or_default();
    let profile = match &variant.profile {
        frame::MemberProfile::Library { profile } => profile.resolve(|_, e, kind| s.doc.eval(e, kind)).map_err(doc_err)?.description(),
        frame::MemberProfile::Sketch { .. } => "Sketch profile".into(),
    };
    let variant_fit = variant;
    let variant = if variant.tilt < 0.05f64.to_radians() {
        format!("{profile}, square cut")
    } else {
        format!("{profile}, {:.1}° about {}", variant.tilt.to_degrees(), if variant.axis == TiltAxis::X { "x" } else { "y" })
    };
    let checks = end_plate::checks(&ep, fp.as_ref(), &at, d, &section)
        .into_iter()
        .map(|c| InspectCheck {
            level: match c.level {
                CheckLevel::Ok => "ok",
                CheckLevel::Info => "info",
                CheckLevel::Warn => "warn",
                CheckLevel::Err => "err",
            }
            .into(),
            text: c.text,
        })
        .collect();
    let out = InspectResult {
        mark: mark.clone(),
        variant,
        section,
        ends: ends
            .iter()
            .enumerate()
            .map(|(i, e)| InspectEnd { number: e.number, body: built.get(&(2 * i)).cloned(), face_body: built.get(&(2 * i + 1)).cloned() })
            .collect(),
        checks,
        fitting: fitting(s, variant_fit),
    };
    serde_json::to_value(out).map_err(|e| bad(cmd, e.to_string()))
}
