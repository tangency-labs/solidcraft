//! Relief Groove (#36469): the rebuild of a `relief_groove` feature. The shoulder's edge is found again (by its
//! lasting name, else at its point), the shaft and its shoulder are read off the exact body, and the numbers are
//! handed to [`crate::relief_groove::plan`] with them. Then the groove is cut:
//!
//! - The edge must be the whole circle where the outside of a shaft's round face meets the flat face of its
//!   shoulder, square to the axis. Anything else is refused in words: an edge that is not round or not a whole
//!   circle, one at a bore, one beside a cone (a chamfer), a curved face (a round already there) or a face that
//!   leans, one at the shaft's end with nothing standing past it. So is a groove whose floor would open the bore
//!   of a hollow shaft.
//! - The groove is cut with a sharp corner first: solidcore's section ([`cad_geom::relief_groove`]) turned once
//!   about the axis, in the plane through the axis at angle 0. Then the kernel's fillet rounds that corner with
//!   the groove's radius: the round is tangent to the floor and to the flank where the standard draws it, and
//!   where it rises above the shaft on the shoulder's face, the fillet adds that material, as a round of a
//!   concave corner does.
//!
//! The round face, its frame, the shoulder's height, the edge's circle and the plane through the axis are the
//! kernel's; the section is solidcore's; this file sequences the steps and names the faces: `relief:runout`,
//! `relief:floor` (E and F) and `relief:face`, the flank (F, G and H; for E it lies on the shoulder's face, which
//! keeps its own name). The round is named as the kernel names the fillet of the edge it rounds.

use std::f64::consts::TAU;

use cad_geom::relief_groove::{Role, square_to_axis};
use solidcraft_feature_shaft_spline::ops::shaft_spline::nearer_start;
use solidcraft_feature_shaft_spline::round_face_body::round_face_stands_over;
use solidcraft_feature_shaft_spline::shaft_spline_data::{SeatFrame, SeatRefusal};

use super::shaft_spline::{built, change, round_face};
use super::*;
use crate::Expr;
use crate::relief_groove::{GrooveNumbers, GroovePlan, SeatSize, plan};
use crate::shaft_spline::{chamfer_plane, same_size, seat_frame};

/// What a refusal of the edge picked asks for instead.
const PICK_AGAIN: &str = "pick the round edge where the outside of a shaft meets the flat face of its shoulder";

/// Context for resolving a relief groove's saved lasting edge name on rebuild.
#[derive(Clone, Copy)]
struct SavedEdge<'a> {
    doc: &'a Document,
    feature: &'a Feature,
    name: &'a str,
}

/// Evaluate a Relief Groove feature.
pub(super) fn eval(doc: &Document, vals: &BTreeMap<String, Value>, f: &Feature, st: &mut ModelState, warning: &mut Option<String>) -> Result<()> {
    let FeatureKind::ReliefGroove { edge, body, form, load, designation, size, radius, depth, width, face_depth, .. } = &f.kind else {
        return Err(DocError::Invalid("not a relief groove".into()));
    };
    let opt = |e: &Option<Expr>| -> Result<Option<f64>> { e.as_deref().map(|e| val(vals, e, Kind::Length)).transpose() };
    let saved = trusted_edge_name(f, 0, edge.0).map(|name| SavedEdge { doc, feature: f, name });
    // The edge and the shaft are found on the model as it was before the feature.
    let seat = seat_at(st, f.component, edge.0, saved, body.as_deref(), warning)?;
    let numbers = GrooveNumbers {
        form: *form,
        load: *load,
        designation: *designation,
        size: size.clone(),
        radius: opt(radius)?,
        depth: opt(depth)?,
        width: opt(width)?,
        face_depth: opt(face_depth)?,
        seat: seat.size(),
    };
    let planned = plan(&numbers).map_err(|r| DocError::Invalid(r.words))?;
    solid_under(st, &seat, &planned, numbers.depth.is_some())?;
    for note in &planned.warnings {
        append_warning(warning, note.clone());
    }
    cut(st, &seat, &planned)
}

/// The shaft at the edge picked at `p`, as the rebuild reads it on the model `st` before the feature: what the
/// command checks its numbers against. `Err` holds the words the rebuild refuses the pick with.
pub fn relief_groove_seat_at(st: &ModelState, component: u64, p: Vec3, body: Option<&str>) -> std::result::Result<SeatSize, String> {
    let mut warning = None;
    seat_at(st, component, p, None, body, &mut warning).map(|seat| seat.size()).map_err(|e| e.to_string())
}

/// Persistent edge reference and name for the shoulder edge picked at `p`, choosing the body in the same
/// own-component-first order that rebuild uses ([`edge_at`]).
pub fn relief_groove_edge_picks(st: &ModelState, component: u64, p: Vec3, body: Option<&str>) -> (Vec<EdgeRef>, Vec<String>) {
    let mut warning = None;
    let picked = edge_at(st, component, p, None, body, &mut warning).ok().and_then(|(i, _, _)| st.bodies.get(i));
    let Some(b) = picked else {
        let named = body.map(crate::BodyName::from);
        return (edge_refs(st, &named, std::slice::from_ref(&p)), edge_names_for(st, &named, std::slice::from_ref(&p)));
    };
    let mut scoped = ModelState::default();
    scoped.bodies.push(b.clone());
    let named = Some(crate::BodyName::from(b.name.clone()));
    (edge_refs(&scoped, &named, std::slice::from_ref(&p)), edge_names_for(&scoped, &named, std::slice::from_ref(&p)))
}

/// Where a relief groove's saved shoulder edge sits now on `st` (resolved through its lasting name in the same
/// own-component-first order that rebuild uses), or `None` when the feature has no trusted saved name or the edge
/// can no longer be found.
pub fn relief_groove_resolved_edge(doc: &Document, st: &ModelState, f: &Feature) -> Option<Vec3> {
    let FeatureKind::ReliefGroove { edge, body, .. } = &f.kind else { return None };
    let name = trusted_edge_name(f, 0, edge.0)?;
    let mut warning = None;
    let (_, _, at) = edge_at(st, f.component, edge.0, Some(SavedEdge { doc, feature: f, name }), body.as_deref(), &mut warning).ok()?;
    Some(at)
}

/// Where a groove is cut: the body, the shaft's round face, the frame at its end at the shoulder, how far out
/// from the axis the shoulder's face reaches, and a point on the edge.
struct Seat {
    body: String,
    cylinder: kernel::CylinderFace,
    /// The plane square to the axis at the shoulder's face, its x angle 0, and which way the round face runs on
    /// from it, and its length.
    frame: SeatFrame,
    shoulder_radius: f64,
    at: Vec3,
}

impl Seat {
    /// The shaft's size, as the plan takes it.
    fn size(&self) -> SeatSize {
        SeatSize { diameter: 2.0 * self.cylinder.radius, length: self.frame.room, shoulder_diameter: 2.0 * self.shoulder_radius }
    }
}

/// Resolve a relief groove's lasting edge name across candidate bodies `order`, following Fillet/Chamfer's exact
/// edge path (#44674): `locate_rounded_edge` and `recover_complete_round_rim` first, then exact tie, positional
/// and feature-number recovery when the body has not moved.
fn named_edge_at(st: &ModelState, order: &[usize], p: Vec3, saved: SavedEdge<'_>, warning: &mut Option<String>) -> Result<(usize, usize, Vec3)> {
    let dir = saved.feature.edge_refs.first().map_or(Vec3::ZERO, |r| r.dir);
    let unmoved = |b: &ModelBody| {
        let moved_since = saved.feature.edge_refs.first().map(|r| {
            let tight = (b.body.size() * 2e-3).max(1e-3);
            !b.body.exact_bounds().is_ok_and(|now| now.min.dist(r.min) <= tight && now.max.dist(r.max) <= tight)
        });
        moved_since == Some(false) && !bodies_placed_before(saved.doc, saved.feature, b)
    };
    let at_pick = |b: &ModelBody, found: Option<usize>| {
        crate::name_lookup::retied_edge(b, saved.name, found, p)
            .or_else(|| crate::name_lookup::renumbered_positional_edge(b, saved.name, found, p, dir))
    };
    let closest_on = |b: &ModelBody, edge: usize| kernel::edge_closest_point(&b.body, edge, p).ok().flatten().unwrap_or(p);
    for &i in order {
        let Some(b) = st.bodies.get(i) else { continue };
        let Ok(hit) = crate::name_lookup::locate_rounded_edge(b, saved.name, p)
            .or_else(|miss| crate::name_lookup::recover_complete_round_rim(b, saved.name, p, &[]).ok_or(miss))
        else {
            continue;
        };
        if !hit.on_point
            && unmoved(b)
            && let Some(edge) = at_pick(b, Some(hit.edge))
        {
            return Ok((i, edge, closest_on(b, edge)));
        }
        if let Some(note) = hit.note(saved.name) {
            append_warning(warning, note);
        }
        return Ok((i, hit.edge, hit.point));
    }
    for &i in order {
        let Some(b) = st.bodies.get(i) else { continue };
        if !unmoved(b) {
            continue;
        }
        if let Some(edge) = at_pick(b, None) {
            return Ok((i, edge, closest_on(b, edge)));
        }
        if let Some(edge) = crate::name_lookup::renumbered_feature_edge(b, saved.name, p, dir) {
            append_warning(warning, crate::name_lookup::edge_found_by_geometry(saved.name));
            return Ok((i, edge, closest_on(b, edge)));
        }
    }
    Err(DocError::reselect(saved.name))
}

/// The body the edge picked at `p` is on (its place in `st.bodies`), the edge, and a point on it: the edge its
/// lasting name finds, where it has one, else the exact edge at the point. The bodies of the feature's own
/// component are looked at first, and only the body called `body` where one is named.
fn edge_at(
    st: &ModelState,
    component: u64,
    p: Vec3,
    saved: Option<SavedEdge<'_>>,
    body: Option<&str>,
    warning: &mut Option<String>,
) -> Result<(usize, usize, Vec3)> {
    let usable: Vec<usize> =
        st.bodies.iter().enumerate().filter(|(_, b)| !b.body.is_mesh() && body.is_none_or(|n| b.name == n)).map(|(i, _)| i).collect();
    if let Some(n) = body
        && usable.is_empty()
    {
        return Err(DocError::Invalid(format!("`body`: there is no solid body called `{n}`")));
    }
    let own = |i: &usize| st.bodies.get(*i).is_some_and(|b| b.component == component);
    let order: Vec<usize> = usable.iter().copied().filter(own).chain(usable.iter().copied().filter(|i| !own(i))).collect();
    if let Some(saved) = saved {
        return named_edge_at(st, &order, p, saved, warning);
    }
    let mut best: Option<(f64, usize, usize)> = None;
    for i in &order {
        let Some(b) = st.bodies.get(*i) else { continue };
        if let Some((d, e)) = kernel::comb_edge_near(&b.body, p)? {
            let reach = (b.body.size() * 1e-3).max(1e-6);
            if d <= reach && best.is_none_or(|(least, _, _)| d < least) {
                best = Some((d, *i, e));
            }
        }
    }
    let Some((_, i, e)) = best else {
        return Err(DocError::Invalid(format!(
            "`edge`: no edge at [{}, {}, {}]: {PICK_AGAIN}",
            show_coordinate(p.x),
            show_coordinate(p.y),
            show_coordinate(p.z)
        )));
    };
    let at = st.bodies.get(i).and_then(|b| kernel::edge_closest_point(&b.body, e, p).ok().flatten()).unwrap_or(p);
    Ok((i, e, at))
}

/// The shaft at the edge picked at `p` ([`edge_at`]), checked: the edge is a whole circle between the outside of
/// a round face of its radius and a flat face square to its axis that stands out past the shaft (a shoulder).
fn seat_at(st: &ModelState, component: u64, p: Vec3, saved: Option<SavedEdge<'_>>, body: Option<&str>, warning: &mut Option<String>) -> Result<Seat> {
    let (i, edge, at) = edge_at(st, component, p, saved, body, warning)?;
    let b = st.bodies.get(i).ok_or_else(|| DocError::Invalid("the shaft's body is gone".into()))?;
    let refused = |why: &str| DocError::Invalid(format!("`edge`: {why}; {PICK_AGAIN}"));
    let circle = kernel::edge_circle(&b.body, edge).ok_or_else(|| refused("the edge picked is not round"))?;
    if circle.angle < TAU - 1e-6 {
        return Err(refused("the edge picked is only part of a circle, and the groove runs all the way round"));
    }
    let faces = b.body.topology().edge_faces(edge);
    let tol = same_size(circle.radius);
    let round = faces.iter().find_map(|&face| {
        kernel::exact_cylinder_face(&b.body, face)
            .or_else(|| kernel::cylinder_face(&b.body, face))
            .filter(|c| (c.radius - circle.radius).abs() <= tol)
            .map(|c| (face, c))
    });
    let Some((round_index, cylinder)) = round else {
        return Err(refused("the edge picked is not on a round face of its size"));
    };
    if cylinder.internal {
        return Err(refused("the edge picked is at a bore, and relief grooves are cut into shafts"));
    }
    let Some(&shoulder) = faces.iter().find(|&&face| face != round_index) else {
        return Err(refused("the edge picked has no face beside the shaft"));
    };
    if kernel::cone_face(&b.body, shoulder).is_some() {
        return Err(refused("the face beside the shaft there is a cone (a chamfer?), not a flat shoulder"));
    }
    match b.body.face_plane_normal(shoulder)? {
        Some(n) if square_to_axis(Vec3::from(n.value), *cylinder.axis) => {}
        Some(_) => return Err(refused("the shoulder's face there leans to the shaft's axis; it must be square to it")),
        None => return Err(refused("the face beside the shaft there is curved (a round?), not a flat shoulder")),
    }
    let frame = seat_frame(&round_face(&cylinder), at, Some(at)).map_err(|why| {
        DocError::Invalid(
            match why {
                SeatRefusal::NoDirection => "the shaft's axis has no direction",
                SeatRefusal::NoPlane => "no plane square to the shaft's axis",
                SeatRefusal::NoSize => "the shaft's round face has no size",
            }
            .into(),
        )
    })?;
    // How far out from the axis the body reaches just past the end of the round face: the shoulder's face.
    let past = 1e-3 * (1.0 + cylinder.radius);
    let shoulder_radius = round_face_stands_over(&b.body, &frame, cylinder.radius, cylinder.radius, -past, 0.0)
        .map_err(|_| DocError::Invalid("the shoulder's height could not be read off the body".into()))?;
    if shoulder_radius <= cylinder.radius + tol {
        return Err(refused("the edge picked is at the shaft's end: nothing stands out past it"));
    }
    Ok(Seat { body: b.name.clone(), cylinder, frame, shoulder_radius, at })
}

/// Refuses a groove whose floor or sharp cutting corner (forms G and H) would open the bore of a hollow shaft:
/// under the groove's width, the shaft must have material within the floor's radius of its axis, and where the
/// pre-fillet cutting corner reaches deeper than the finished floor, material must exist at that corner so the
/// corner edge survives to be rounded. The depth is named where it was given (`depth_given`), else the size.
fn solid_under(st: &ModelState, seat: &Seat, k: &GroovePlan, depth_given: bool) -> Result<()> {
    let Some(b) = st.bodies.iter().find(|b| b.name == seat.body) else { return Ok(()) };
    let c = &seat.cylinder;
    let floor = c.radius - k.depth;
    let width = k.section.width;
    let at_start = nearer_start(&round_face(c), seat.at);
    let along = if at_start { (c.start, c.start + width) } else { (c.end - width, c.end) };
    let key = if depth_given { "depth" } else { "size" };
    if !kernel::material_in_ring(&b.body, c, 0.0, floor, along)? {
        return Err(DocError::Invalid(format!(
            "`{key}`: the shaft is hollow there, and the groove's floor, {} mm from its axis, would cut through into its bore: give a smaller groove",
            show_mm(floor)
        )));
    }
    let corner_r = k.section.corner.x;
    if corner_r < floor - 1e-9 {
        let corner_a = if at_start { c.start + k.section.corner.y } else { c.end - k.section.corner.y };
        let band = (k.radius * 1e-3).max(1e-4);
        if !kernel::material_in_ring(&b.body, c, 0.0, corner_r, (corner_a - band, corner_a + band))? {
            return Err(DocError::Invalid(format!(
                "`{key}`: the shaft is hollow there, and the groove's cutting corner, {} mm from its axis, would cut through into its bore: give a smaller groove",
                show_mm(corner_r)
            )));
        }
    }
    Ok(())
}

/// The name of the faces the tool's segment of role `role` leaves.
fn role_name(role: Role) -> &'static str {
    match role {
        Role::Runout => "relief:runout",
        Role::Floor => "relief:floor",
        Role::Flank => "relief:face",
        Role::Outside => "relief:outside",
    }
}

/// The groove `k` plans, cut into the shaft of `seat`: the section's tool turned once about the axis and cut,
/// then its corner rounded with the groove's radius.
fn cut(st: &mut ModelState, seat: &Seat, k: &GroovePlan) -> Result<()> {
    let s = &k.section;
    // A plane through the axis at angle 0: x out from the axis, y along it into the round face, as the section.
    let plane = chamfer_plane(&seat.frame.plane, seat.frame.inward, 0.0);
    let region = Region2 { outer: s.tool.clone(), holes: Vec::new() };
    let mut bodies = kernel::revolve(&plane, std::slice::from_ref(&region), Vec2::ZERO, Vec2::new(0.0, 1.0), TAU)?;
    let body = match (bodies.pop(), bodies.is_empty()) {
        (Some(body), true) => body,
        _ => return Err(DocError::Invalid("the relief groove's tool is not one solid".into())),
    };
    let names: Vec<String> = s.roles.iter().map(|role| role_name(*role).to_string()).collect();
    let tool = built(body, &|segment| names.get(segment).cloned(), ["relief:start", "relief:end"]);
    change(st, &seat.body, &tool, BoolOp::Cut, "the relief groove")?;
    // The sharp corner, rounded: the kernel's fillet of the edge the corner turned into.
    let corner = plane.to_world(s.corner);
    let gone = || DocError::Invalid(format!("the body `{}` is gone", seat.body));
    let i = st.bodies.iter().position(|b| b.name == seat.body).ok_or_else(gone)?;
    let Some(mb) = st.bodies.get(i).cloned() else { return Err(gone()) };
    let input = mb.traced();
    let rounded = kernel::fillet(&input.body, &[corner], k.radius)?;
    // Keep the intermediate cut stage so its supporting face names also name the new round.
    let _names = crate::lineage::CopiedBlendNames::on(true);
    if let Some(slot) = st.bodies.get_mut(i) {
        *slot = mb.remade(input.then(rounded));
    }
    Ok(())
}
