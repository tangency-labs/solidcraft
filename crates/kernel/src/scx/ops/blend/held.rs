//! Blends on held bodies: fillets (constant, per-edge radius, setback, overflow-aware) and
//! chamfers, on edges picked by point.
//!
//! Each function answers the `HeldKernel`/`HeldBody` method of its name; `None` falls back to
//! solidcore (counted). Every blend is one `scx_blend::blend_with` of the picked edges
//! ([`picks::edges`], each edge once): a round is [`Size::Radius`] with a circular section, a
//! chamfer [`Size::Chamfer`] with a chord. The result's history is scx's changes ([`made`]): a
//! blend face comes from the edge it rounds (`Origin::Edge`).
//!
//! Refusals are sorted as the kernel's own blends sort them ([`super::refusal::sort`]), so that a
//! feature's search for the largest size that builds (`fillet_max`) reads them alike: a blend too
//! large for its faces is [`BackendError::TooLarge`] (with scx's largest size that builds where it
//! names one), one whose bands cross or that breaks through a wall too; a refusal of the input's
//! geometry is [`BackendError::Refused`] in scx's words (decision 38); what scx does not build yet
//! is [`BackendError::Unported`] naming scx's refusal and its row.
//!
//! Not taken (solidcore runs them, counted): the face carried on past a concave blend's flat face
//! (`chamfer_carrying_face`, `chamfer_sides_carrying_face`) where scx refuses the plain blend, and
//! a chamfer by two sides where the edge's faces lean alike along the chooser's direction (before
//! the port to scx, the old kernel took its own first face, which scx's face order does not tell).

use solidcraft_math::det::DetMath as _;
use std::collections::BTreeMap;
use std::sync::Arc;

use scx_blend::{BlendAsk, BlendOptions, Chamfer, InsertError, SetBack, Size, TurnChoice};
use scx_brep::{EdgeId, FaceId, VertexId};
use scx_num::units::Length;
use scx_surface::blend::Section;
use solidcraft_kernel_api::{BackendError, ChamferSide, FilletTurn, FirstFace, HeldBody, Vec3};

use super::{size_ok, turn_choice};
use crate::scx::gaps::{Gap, unported};
use crate::scx::{ScxBody, ScxKernel, made, ours, picks, with_cx};

type Made = Result<Arc<dyn HeldBody>, BackendError>;

/// What a blend is, for its words.
#[derive(Clone, Copy)]
enum What {
    Fillet,
    Chamfer,
    /// A chamfer by two sides: its largest fit is a scale of its distances.
    ChamferSides,
}

impl What {
    fn word(self) -> &'static str {
        match self {
            What::Fillet => "fillet",
            What::Chamfer | What::ChamferSides => "chamfer",
        }
    }
}

/// Solidcore's checks of the inputs (the same refusals, so solidcore's run gives the same).
fn inputs_ok(what: What, edges: &[Vec3], sizes: &[f64]) -> Result<(), BackendError> {
    if edges.is_empty() || edges.len() > crate::blend::MAX_BLEND_EDGES {
        return Err(BackendError::Invalid(format!("{}: select 1…{} edges", what.word(), crate::blend::MAX_BLEND_EDGES)));
    }
    if edges.iter().any(|p| ![p.x, p.y, p.z].into_iter().all(f64::is_finite)) {
        return Err(BackendError::Invalid("edge picks must be finite points".into()));
    }
    if let Some(bad) = sizes.iter().copied().find(|s| !size_ok(*s)) {
        let what = what.word();
        let words = crate::checks::blend_size_words(bad, &format!("{what}: the size"), &format!("{what}: the size must be positive and finite"));
        return Err(BackendError::Invalid(words));
    }
    Ok(())
}

/// scx's refusal of a blend as SolidCraft's kind of refusal ([`super::refusal::sort_on`], shared
/// with the kernel's own blends so the two classify alike).
fn refusal(on: &scx_brep::Brep, what: What, e: &InsertError) -> BackendError {
    use super::refusal::Refusal;
    match super::refusal::sort_on(Some(on), what.word(), matches!(what, What::ChamferSides), e) {
        Refusal::TooLarge { why, largest } => BackendError::TooLarge { why, largest }.at(super::refusal::edge_place(on, e).located()),
        Refusal::TooSmall(why) => BackendError::Invalid(why),
        Refusal::Refused(why) => BackendError::Refused(why),
        Refusal::Unported(why) => unported(Gap::ScxRefuses, why),
        Refusal::Cancelled => BackendError::Cancelled(what.word().into()),
        Refusal::Exhausted(why) => BackendError::Numerical(why),
        Refusal::Failed(why) => BackendError::Failed(why),
    }
}

/// The scx edges the picks take, each once, in the order first picked, with each pick's place
/// among them.
fn picked(b: &ScxBody, edges: &[Vec3]) -> Result<(Vec<EdgeId>, Vec<usize>), BackendError> {
    let ids = picks::edges(b, edges)?;
    let mut once: Vec<EdgeId> = Vec::with_capacity(ids.len());
    let mut place = Vec::with_capacity(ids.len());
    for e in ids {
        let at = once.iter().position(|x| *x == e).unwrap_or_else(|| {
            once.push(e);
            once.len() - 1
        });
        place.push(at);
    }
    Ok((once, place))
}

/// `asks` blended on `b` under `opts`, held with its history; the edges given a face, and the
/// asked edges a larger round took away whole, which scx names (PF3045).
fn blended(b: &ScxBody, what: What, asks: &[BlendAsk], opts: &BlendOptions) -> Result<(Arc<dyn HeldBody>, Rounded), BackendError> {
    let done =
        super::blend_keeping_or_rolling_past(&b.body, asks, opts).map_err(|e| match super::refusal::of_many_faces(&b.body, what.word(), &e) {
            Some(why) => BackendError::Refused(why),
            None => refusal(&b.body, what, &e),
        })?;
    if done.made.is_empty() {
        return Err(BackendError::Failed(format!("scx: the {} made no face", what.word())));
    }
    if let Some((why, at)) = super::at_another_size(&b.body, &b.as_body(), &done.done.report.warnings) {
        return Err(BackendError::TooLarge { why, largest: None }.at(at.located()));
    }
    // An asked edge a larger round took away whole, its own round adding nothing (PF3045).
    let removed = super::unhonoured(&b.body, &b.as_body(), what.word(), &done.done.report.warnings);
    let rounded = Rounded { faced: done.made.iter().map(scx_blend::MadeFace::edge).collect(), removed };
    let held = made(done.done.body, &done.done.changes, &[b])?;
    Ok((held, rounded))
}

/// What became of the asked edges: given a face, or taken away whole by a larger round.
struct Rounded {
    faced: Vec<EdgeId>,
    removed: Vec<EdgeId>,
}

/// Every asked edge has a face of its own or was taken away whole by a larger round (as
/// solidcore's blend drops it, built first); [`HeldKernel::fillet_removing`] reports those.
fn all_rounded(what: What, asked: &[EdgeId], rounded: &Rounded) -> Result<(), BackendError> {
    match asked.iter().filter(|e| !rounded.faced.contains(e) && !rounded.removed.contains(e)).count() {
        0 => Ok(()),
        n => Err(BackendError::Failed(format!("scx: {n} picked edge(s) got no {} face and were not removed by a larger one", what.word()))),
    }
}

/// Constant-radius rounds of `asked`, turning as `turn` says.
fn rounds(b: &ScxBody, asked: &[EdgeId], radius: f64, turn: FilletTurn) -> Result<(Arc<dyn HeldBody>, Vec<EdgeId>), BackendError> {
    let asks = [BlendAsk { edges: asked.to_vec(), size: Size::Radius(Length::from_mm(radius)), section: Section::Circle }];
    let opts = BlendOptions { turn: turn_choice(turn), ..BlendOptions::default() };
    let (held, rounded) = blended(b, What::Fillet, &asks, &opts)?;
    all_rounded(What::Fillet, asked, &rounded)?;
    Ok((held, rounded.removed))
}

pub(crate) fn fillet(k: &ScxKernel, body: &dyn HeldBody, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Option<Made> {
    let _ = k;
    Some((|| {
        inputs_ok(What::Fillet, edges, &[radius])?;
        let b = ours(body)?;
        let (asked, _) = picked(b, edges)?;
        rounds(b, &asked, radius, turn).map(|(held, _)| held)
    })())
}

pub(crate) fn fillet_removing(
    k: &ScxKernel,
    body: &dyn HeldBody,
    edges: &[Vec3],
    radius: f64,
    turn: FilletTurn,
) -> Option<Result<(Arc<dyn HeldBody>, Vec<Vec3>), BackendError>> {
    let _ = k;
    Some((|| {
        inputs_ok(What::Fillet, edges, &[radius])?;
        let b = ours(body)?;
        let (asked, place) = picked(b, edges)?;
        let (held, removed) = rounds(b, &asked, radius, turn)?;
        // The picks whose edge a larger round took away, in the order picked.
        let gone = edges.iter().zip(&place).filter(|(_, at)| asked.get(**at).is_some_and(|e| removed.contains(e))).map(|(p, _)| *p).collect();
        Ok((held, gone))
    })())
}

pub(crate) fn fillet_each(k: &ScxKernel, body: &dyn HeldBody, edges: &[Vec3], radii: &[f64], turn: FilletTurn) -> Option<Made> {
    let _ = k;
    Some((|| {
        if radii.len() != edges.len() {
            return Err(BackendError::Invalid("one radius per edge".into()));
        }
        inputs_ok(What::Fillet, edges, radii)?;
        let b = ours(body)?;
        let (asked, place) = picked(b, edges)?;
        // Each edge's radius (the last pick of it rules, as the old kernel read its points in
        // order before the port to scx), one ask per radius.
        let mut radius_of: Vec<f64> = vec![0.0; asked.len()];
        for (&at, &r) in place.iter().zip(radii) {
            if let Some(slot) = radius_of.get_mut(at) {
                *slot = r;
            }
        }
        let mut by_radius: BTreeMap<u64, Vec<EdgeId>> = BTreeMap::new();
        for (e, r) in asked.iter().zip(&radius_of) {
            by_radius.entry(r.to_bits()).or_default().push(*e);
        }
        let asks: Vec<BlendAsk> = by_radius
            .into_iter()
            .map(|(r, edges)| BlendAsk { edges, size: Size::Radius(Length::from_mm(f64::from_bits(r))), section: Section::Circle })
            .collect();
        let opts = BlendOptions { turn: turn_choice(turn), ..BlendOptions::default() };
        let (held, rounded) = blended(b, What::Fillet, &asks, &opts)?;
        all_rounded(What::Fillet, &asked, &rounded)?;
        Ok(held)
    })())
}

/// The face of `edge` that takes a two-sided chamfer's first distance: the one leaning most
/// along up, or the direction `first` gives (the other way with `flip`), as the old kernel chose it
/// before the port to scx. A held body has no history, so a surface it was sewn from is not told here
/// (`crate::route::chamfer_sides_carrying_face` asks SolidCraft's own chamfer for that).
fn first_face(b: &ScxBody, edge: EdgeId, first: FirstFace) -> Result<FaceId, BackendError> {
    if first.sewn_from.is_some() {
        return Err(unported(Gap::ChamferSides, "a chamfer's first distance along the surface an edge's face was sewn from, on a held body"));
    }
    let way = if first.flip { -1.0 } else { 1.0 };
    let [x, y, z] = first.along.map_or([0.0, 0.0, 1.0], crate::scx::arr);
    let dir = crate::scx::vector([way * x, way * y, way * z]);
    let [(f0, l0), (f1, l1)] = with_cx(|cx| {
        let mut budget = cx.budget();
        scx_blend::edge_faces_along(&b.body, edge, dir, &mut budget, cx.stop)
    })
    .map_err(|e| BackendError::Failed(format!("scx: scx_blend::edge_faces_along: {e}")))?;
    if (l1 - l0).abs() <= scx_blend::SIDES_LEAN_APART {
        return Err(unported(
            Gap::ChamferSides,
            "scx adapter: the chamfer's edge has two faces that lean alike along the chooser's direction; the old kernel gave the \
             first distance to the first face in its own order, which scx's face order does not reproduce",
        ));
    }
    Ok(if l1 > l0 { f1 } else { f0 })
}

fn chamfer_by_sides(b: &ScxBody, edges: &[Vec3], d1: f64, side: ChamferSide, first: FirstFace) -> Made {
    // Each refusal names the size that is wrong: a second distance of 0 is not an angle.
    match side {
        ChamferSide::Distance(d) if !size_ok(d) => {
            let words = crate::checks::blend_size_words(d, "the chamfer's second distance", "the chamfer's second distance must be positive");
            return Err(BackendError::Invalid(words));
        }
        ChamferSide::Angle(a) if !(a.is_finite() && a > 1e-3 && a < std::f64::consts::PI - 1e-3) => {
            return Err(BackendError::Invalid("the chamfer angle must be more than 0° and less than 180°".into()));
        }
        _ => {}
    }
    inputs_ok(What::ChamferSides, edges, &[d1])?;
    let (asked, _) = picked(b, edges)?;
    // One ask per first face: an ask's first face must be one of each of its edges' faces.
    let mut by_face: Vec<(FaceId, Vec<EdgeId>)> = Vec::new();
    for &e in &asked {
        let f = first_face(b, e, first)?;
        match by_face.iter_mut().find(|(g, _)| *g == f) {
            Some((_, list)) => list.push(e),
            None => by_face.push((f, vec![e])),
        }
    }
    let asks: Vec<BlendAsk> = by_face
        .into_iter()
        .map(|(along, edges)| {
            let chamfer = match side {
                ChamferSide::Distance(d2) => Chamfer::Distances { first: Length::from_mm(d1), second: Length::from_mm(d2), along },
                ChamferSide::Angle(angle) => Chamfer::DistanceAngle { distance: Length::from_mm(d1), angle, along },
            };
            BlendAsk { edges, size: Size::Chamfer(chamfer), section: Section::Chord }
        })
        .collect();
    let (held, rounded) = blended(b, What::ChamferSides, &asks, &super::chamfer_options())?;
    all_rounded(What::ChamferSides, &asked, &rounded)?;
    Ok(held)
}

pub(crate) fn chamfer_sides(k: &ScxKernel, body: &dyn HeldBody, edges: &[Vec3], d1: f64, side: ChamferSide, flip: bool) -> Option<Made> {
    let _ = k;
    Some(ours(body).and_then(|b| chamfer_by_sides(b, edges, d1, side, flip.into())))
}

/// The vertex of `b` nearest `at`, within solidcore's pick reach (5% of the body's size).
fn nearest_vertex(b: &ScxBody, at: Vec3) -> Result<VertexId, BackendError> {
    let p = crate::scx::point(crate::scx::arr(at));
    let pts: Vec<(VertexId, scx_num::vector3d::Point3)> = b.body.vertices().map(|v| (v.id(), v.point())).collect();
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for (_, q) in &pts {
        for (i, c) in [q.x, q.y, q.z].into_iter().enumerate() {
            if let (Some(l), Some(h)) = (lo.get_mut(i), hi.get_mut(i)) {
                *l = l.min(c);
                *h = h.max(c);
            }
        }
    }
    let size = (0..3).map(|i| (hi[i] - lo[i]).det_powi(2)).sum::<f64>().sqrt();
    let reach = if size.is_finite() { size * 0.05 + 1e-3 } else { 1e-3 };
    pts.iter().map(|(v, q)| (q.distance(p), *v)).filter(|(d, _)| *d <= reach).min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, v)| v).ok_or_else(|| {
        BackendError::Invalid(format!("no corner near the setback point ({:.3}, {:.3}, {:.3})", at.x, at.y, at.z))
            .at(crate::failure::location::Site::at([at.x, at.y, at.z]).into())
    })
}

pub(crate) fn fillet_setback(k: &ScxKernel, body: &dyn HeldBody, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Option<Made> {
    let _ = k;
    // scx's set-back corner is not the old kernel's: on a block's corner (three 4 mm rounds, 8 mm set
    // back) it leaves 59491.14 mm³ where solidcore leaves 59568.68. Until the corner patches
    // agree, solidcore builds every set-back corner.
    if SETBACK_CORNERS_AGREE {
        setback_on_scx(body, edges, radius, setbacks)
    } else {
        Some(Err(unported(Gap::OpenCorners, "a set-back round: scx's corner differs from solidcore's (SETBACK_CORNERS_AGREE)")))
    }
}

/// Whether scx's set-back corners match solidcore's (they do not yet; see [`fillet_setback`]).
const SETBACK_CORNERS_AGREE: bool = false;

fn setback_on_scx(body: &dyn HeldBody, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Option<Made> {
    Some((|| {
        inputs_ok(What::Fillet, edges, &[radius])?;
        if setbacks.is_empty() || setbacks.len() > 1000 {
            return Err(BackendError::Invalid("fillet with corner setbacks: give 1…1000 corners".into()));
        }
        if setbacks.iter().any(|(p, d)| ![p.x, p.y, p.z].into_iter().all(f64::is_finite) || !size_ok(*d)) {
            return Err(BackendError::Invalid("fillet with corner setbacks: each corner is a finite point with a positive, finite setback".into()));
        }
        let b = ours(body)?;
        let (asked, _) = picked(b, edges)?;
        let mut asked_setbacks: Vec<SetBack> = Vec::new();
        for &(at, distance) in setbacks {
            let v = nearest_vertex(b, at)?;
            // Every edge at the corner is rounded: solidcore sets back no other corner.
            let at_corner: Vec<EdgeId> = b.body.edges().filter(|e| e.ends().contains(&v)).map(|e| e.id()).collect();
            if at_corner.is_empty() || at_corner.iter().any(|e| !asked.contains(e)) {
                return Err(unported(
                    Gap::OpenCorners,
                    format!("setting back the corner at ({:.3}, {:.3}, {:.3}): not every edge meeting it is rounded", at.x, at.y, at.z),
                )
                .at(crate::failure::location::Site::at([at.x, at.y, at.z]).into()));
            }
            for e in at_corner {
                asked_setbacks.push(SetBack { edge: e, vertex: Some(v), distance: Length::from_mm(distance) });
            }
        }
        let asks = [BlendAsk { edges: asked.clone(), size: Size::Radius(Length::from_mm(radius)), section: Section::Circle }];
        let opts = BlendOptions { setbacks: asked_setbacks, turn: TurnChoice::Mitre, ..BlendOptions::default() };
        let (held, rounded) = blended(b, What::Fillet, &asks, &opts)?;
        all_rounded(What::Fillet, &asked, &rounded)?;
        Ok(held)
    })())
}

/// Where scx refuses the plain chamfer of one edge, solidcore carries the flat face on: scx has no
/// carried-face query, so that falls back.
fn or_carried(made: Made, edges: &[Vec3]) -> Made {
    match (made, edges) {
        // A refusal of the geometry (too large, too small, or scx's reason) is the answer as it is
        // (decision 38); only a failure, or what scx does not build, is the missing carried face.
        (Err(e @ (BackendError::Failed(_) | BackendError::Unsupported(_) | BackendError::Unported { .. })), [_]) => Err(unported(
            Gap::CarriedFace,
            format!(
                "no carried-face blend (the flat face carried on past a concave blend that runs off it; inventory `CarriedFace`, \
             ledger PT204), and the plain blend is refused: {e}"
            ),
        )),
        (made, _) => made,
    }
}

pub(crate) fn chamfer_carrying_face(k: &ScxKernel, body: &dyn HeldBody, edges: &[Vec3], distance: f64) -> Option<Made> {
    chamfer(k, body, edges, distance).map(|m| or_carried(m, edges))
}

pub(crate) fn chamfer_sides_carrying_face(
    k: &ScxKernel,
    body: &dyn HeldBody,
    edges: &[Vec3],
    d1: f64,
    side: ChamferSide,
    first: FirstFace,
) -> Option<Made> {
    let _ = k;
    Some(or_carried(ours(body).and_then(|b| chamfer_by_sides(b, edges, d1, side, first)), edges))
}

pub(crate) fn chamfer(k: &ScxKernel, body: &dyn HeldBody, edges: &[Vec3], distance: f64) -> Option<Made> {
    let _ = k;
    Some((|| {
        inputs_ok(What::Chamfer, edges, &[distance])?;
        let b = ours(body)?;
        let (asked, _) = picked(b, edges)?;
        let asks = [BlendAsk { edges: asked.clone(), size: Size::Chamfer(Chamfer::Equal(Length::from_mm(distance))), section: Section::Chord }];
        let (held, rounded) = blended(b, What::Chamfer, &asks, &super::chamfer_options())?;
        all_rounded(What::Chamfer, &asked, &rounded)?;
        Ok(held)
    })())
}
