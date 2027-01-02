//! Surface matching of several sides at once (#46636): one to four sides of a face, each moved to
//! a picked edge chain of another body at an order of its own, all of them holding together.
//!
//! One side alone is [`super::match_surface_with_warning`]. Matched one after another, two sides
//! that share a corner undo each other, because each match rebuilds the sides beside the one it
//! moves. Here the face is read as the control net of one surface ([`patch`]) and every side's rows
//! are found together ([`solidcore_ops::surface_cvs::sides`]). A side no entry is for keeps its place and
//! its tangent planes, as the far side of a match of one does, where the side opposite it is matched, and
//! follows the corners it shares with a matched side; a corner between two such sides stays.
//!
//! What is the same as for one side is the same code: which side a chain is for, which face of the
//! target it goes on from and how smooth that face is there, the holes, and the other faces of the
//! sheet.

use solidcore_ops::surface_cvs::sides::{self as ops, Boundary, SidesLimits, SidesRefused, TargetSide};

use super::*;

/// The most sides of one face a match takes.
pub const MAX_SIDES: usize = 4;

/// The angle and the shares of curvature and of its change within which a seam holds: those
/// [`super::seam_continuity`] credits an order by.
const ANGLE: f64 = G1_DEG * std::f64::consts::PI / 180.0;

/// How far the net of a face that has none of its own (a cylinder's) may be from it, as a share of
/// the body's size.
const REFIT: f64 = 1e-5;

/// One side's target: the body, points on the edges the side goes to, and the order it is to hold
/// there.
pub struct SideTarget<'a> {
    /// The body whose edges are picked.
    pub target: &'a Body,
    /// Points on those edges.
    pub pick: &'a [Vec3],
    /// The order of contact, G0 to G3.
    pub order: Continuity,
}

/// What a side's target gives, read once.
struct Seam<'a> {
    target: &'a b::Brep,
    chain: Chain,
    side: Side,
    order: Continuity,
    /// The middle of the picked edges, on the edges themselves.
    mid: Vec3,
    /// The target's face the side goes on from, its surface, and whether its boundary runs the
    /// chain's way ([`TargetSide::runs_along`]).
    face: usize,
    /// Whether another face at the edges was passed over ([`FROM_ONE_FACE`]).
    one_face: bool,
    surface: ExactSurface,
    runs_along: Option<bool>,
    /// The same by the edges past which no other face goes on smoothly ([`TargetSide::ends_along`]).
    ends_along: Option<bool>,
    /// The widest tolerance of the picked edges.
    tolerance: f64,
}

/// The face of `body` picked by `faces` with the side nearest each of `sides` moved to that one's
/// edges and continuing the target there, all sides together. The sides no entry is for follow the
/// corners they share with a matched one, and the corner between two of them stays. The holes of the face are cut again where
/// they were, and the body's other faces stay, joined where the boundary still runs along the edges
/// they shared. The history is over `body` and the targets, in order. With it comes a warning that
/// says what an entry asked for and does not get, and where two targets disagree.
///
/// The order of `sides` changes nothing but the numbers the messages use.
///
/// # Errors
/// [`KernelError::Invalid`] for one entry or more than [`MAX_SIDES`], two entries for one side, two
/// targets whose edges end apart or whose tangent planes differ at the corner their sides share, a
/// side to be smooth that can only start back over its target (one that just starts so is turned, as a
/// match of one side turns it) or that runs into a point, a closed face or chain, a face whose
/// boundary leaves the sides of its surface, and everything one side is refused for.
pub fn match_sides_with_warning(body: &Body, faces: &[Vec3], sides: &[SideTarget<'_>]) -> Result<(Body, Option<String>)> {
    if !(1..=MAX_SIDES).contains(&sides.len()) {
        return Err(KernelError::Invalid(format!("a match takes 1 to {MAX_SIDES} sides of a face")));
    }
    if let [one] = sides {
        return match_surface_with_warning(body, faces, one.target, one.pick, one.order, true, true, true);
    }
    body.require_brep("match")?;
    for s in sides {
        s.target.require_brep("match")?;
    }
    if !body.is_surface() {
        return Err(KernelError::Invalid("match rebuilds a surface body: this one is closed".into()));
    }
    let record = body.record();
    let reach = body.size() * 0.05 + 1e-6;
    let trimmed: Trimmed = &|p| body.faces_within(p, reach);
    let (face, unsure) = face_near(body, faces, reach, Some(trimmed))?;
    let (sheet, refitted) = patch(body, face)?;
    let original = Patch::of(&sheet, 0)?;
    for (a, z) in [(Side::U0, Side::U1), (Side::V0, Side::V1)] {
        let apart = [0.25, 0.5, 0.75].into_iter().map(|t| Ok(original.at(a, t)?.dist(original.at(z, t)?))).collect::<Result<Vec<f64>>>()?;
        if apart.iter().all(|d| *d <= body.size() * 1e-6) {
            return Err(KernelError::Invalid("not supported yet: several sides of a face that closes on itself. Match them one at a time".into()));
        }
    }
    let seams = sides.iter().enumerate().map(|(i, s)| seam(&original, s).map_err(|e| of_side(i, e))).collect::<Result<Vec<_>>>()?;
    let made = built(body, &sheet, &seams)?;
    let (made, mut notes) = (made.sheet, findings(&seams, &made.matched, &limits(body, &seams)));
    if refitted > 0.0 {
        notes.push(format!("the face has no net of its own and was replaced by one within {refitted:.1e} mm of it before the match"));
    }
    // The rebuilt face faces as the targets do where they all face one way, and otherwise as the
    // face did.
    let centre = original.surface.point([0, 1].map(|d| 0.5 * (original.ranges[d].0 + original.ranges[d].1)));
    let centre = centre.ok_or_else(|| KernelError::Failed("match: the face has no middle".into()))?;
    let held: Vec<_> = seams.iter().filter(|s| s.order != Continuity::G0).collect();
    let against = |s: &&Seam<'_>| oppose(s.mid, (&made, 0), (s.target, s.face)) == Some(true);
    let turn = match held.iter().filter(|s| against(s)).count() {
        0 if !held.is_empty() => false,
        n if n == held.len() && n > 0 => true,
        _ => oppose(centre, (&sheet, 0), (record, face)) == Some(true),
    };
    let sheet = crate::surfaces::surface_body(&crate::surfaces::Parts::of(&made, &[(0, turn)])?.canonical()?.brep)?;
    // A point of the rebuilt boundary, which no hole may touch, tells the cut which region to keep.
    let rebuilt = Patch::of(sheet.record(), 0)?;
    let free = Side::ALL.into_iter().find(|s| seams.iter().all(|m| m.side != *s));
    let outside = rebuilt.at(free.unwrap_or(Side::U0), 0.5)?;
    let sheet = keep_holes(record, face, &outer_edges(record, face)?, sheet, outside)?;
    let targets: Vec<&Body> = sides.iter().map(|s| s.target).collect();
    let against: Vec<_> = held.iter().map(|s| (s.mid, s.target, s.face)).collect();
    let out = if record.faces.len() > 1 {
        let shared = match free {
            Some(side) => original.at(side, 0.5)?,
            None => centre,
        };
        let (out, more) = among_others(body, &targets, face, &sheet, shared, &against)?;
        notes.extend(more);
        out
    } else {
        if against.iter().any(|(at, r, f)| oppose(*at, (sheet.record(), 0), (r, *f)) == Some(true)) {
            notes.push("the targets do not all face one way, so the rebuilt face faces against some of them: an Offset or a Thicken made on it goes to their other side".into());
        }
        let history = History {
            operands: targets.len() + 1,
            faces: vec![crate::record::from_face(0, face, Change::Modified)],
            edges: (0..sheet.edge_count()).map(|_| EdgeProv { faces: vec![0], origins: Vec::new() }).collect(),
        };
        let operands: Vec<&Body> = std::iter::once(body).chain(targets).collect();
        sheet.with_history(history, &operands)?
    };
    let said: Vec<String> = unsure.into_iter().chain(notes).collect();
    Ok((out, (!said.is_empty()).then(|| said.join("; "))))
}

/// Refusal `e` of entry `i` (from 0), said to be that entry's.
fn of_side(i: usize, e: KernelError) -> KernelError {
    match e {
        KernelError::Invalid(why) => KernelError::Invalid(format!("side {}: {why}", i + 1)),
        e => e,
    }
}

/// The edges of the outer loop of face `face` of `r`, its first.
fn outer_edges(r: &b::Brep, face: usize) -> Result<Vec<usize>> {
    match r.faces.get(face).and_then(|f| f.loops.first()) {
        Some(b::Loop::Edges { edges }) => Ok(edges.iter().map(|u| u.edge as usize).collect()),
        _ => Err(KernelError::Invalid("the face has no edge loop".into())),
    }
}

/// Face `face` of `body` without its holes as a sheet on a net of its own, its four sides the sides
/// of that net's box ([`ops::sides_patch`]), and how far the sheet is from the face. The box is that
/// of a spline face's own surface, and of an analytic one (a cylinder) the part the face spans.
/// Refused where the face's boundary is not the sides of that box: a corner cut, a notch, and a
/// spline face cut smaller than its surface.
fn patch(body: &Body, face: usize) -> Result<(b::Brep, f64)> {
    use crate::surface_untrim::{UntrimHoles, UntrimOuter, untrim};

    let record = body.record();
    let holes = record.faces.get(face).is_some_and(|f| f.loops.len() > 1);
    let tol = body.size() * REFIT;
    let whole = if holes {
        let filled = untrim(body, face, UntrimHoles::All, UntrimOuter::Kept, false)?;
        ops::sides_patch(filled.record(), 0, tol)
    } else {
        ops::sides_patch(record, face, tol)
    };
    match whole {
        Ok(made) => return Ok(made),
        Err(solidcore_ops::Error::Unsupported(_)) => {}
        Err(e) => return Err(refused(e)),
    }
    let spanned = untrim(body, face, UntrimHoles::All, UntrimOuter::Span, false)?;
    let (sheet, refitted) = ops::sides_patch(spanned.record(), 0, tol).map_err(refused)?;
    let on = Patch::of(&sheet, 0)?;
    for e in outer_edges(record, face)? {
        let edge = record.edges.get(e).ok_or_else(|| KernelError::Invalid("an edge reference".into()))?;
        let c = ExactCurve::read(edge.parameters()).map_err(|e| KernelError::Failed(format!("match: {e}")))?;
        let (mid, _) = c.at(edge.interval, 0.5).ok_or_else(|| KernelError::Failed("match: an edge has no point".into()))?;
        let within = 2.0 * edge.tolerance.max(body.size() * 1e-6 + 1e-9) + refitted;
        if on.parameters(mid).is_none_or(|uv| sides_at(&on, uv, within).is_empty()) {
            return Err(KernelError::Invalid(format!(
                "not supported yet: several sides of a face that is cut, here at {mid}, along a line that is not a side of its surface. Match them one at a time, or take the cut away with Untrim first"
            )));
        }
    }
    Ok((sheet, refitted))
}

/// What entry `s` asks of the face read as `original`.
fn seam<'a>(original: &Patch, s: &SideTarget<'a>) -> Result<Seam<'a>> {
    if s.order.order() > Continuity::G3.order() {
        return Err(KernelError::Invalid(format!("a side holds g0 to g3, not {}", s.order.as_str())));
    }
    let target = s.target.record();
    let chain = bridge::chain(s.target, s.pick)?;
    if bridge::chain_closes(s.target, &chain) {
        return Err(KernelError::Invalid("not supported yet: a closed chain of edges beside other sides. Match it alone".into()));
    }
    let line = chain_polyline(target, &chain)?;
    let side = nearest_side(original, &line)?;
    let mid = edge_mid(target, &chain, &line)?;
    let across = ops::way(mid, original.at(side.opposite(), 0.5)?)
        .ok_or_else(|| KernelError::Invalid("the side opposite sits on the picked edges: there is nothing to match".into()))?;
    // A target close to square to the way to the side opposite can still be the one the face goes on
    // from: where it leaves that side steeply, its own direction there finds it.
    let leads = |leave: &Vec3| [Middle::Edge, Middle::Chord].into_iter().any(|at| support_faces(s.target, &chain, &line, *leave, at).is_ok());
    let inwards = if matches!(side, Side::U0 | Side::V0) { 1.0 } else { -1.0 };
    let steep = || original.seam_shape(side, 0.5).ok().map(|(_, own, ..)| own * inwards).filter(leads);
    let leave = if leads(&across) { across } else { steep().unwrap_or(across) };
    // As one side alone: where the faces at the edge cannot hold the seam, its chords may find one of
    // them alone, which then says so.
    let found = |at: Middle| -> Result<(Vec<(usize, f64)>, Continuity)> {
        let candidates = support_faces(s.target, &chain, &line, leave, at)?;
        let supply = supply_order(s.target, &candidates, &chain, leave)?;
        Ok((candidates, supply))
    };
    let holds = |supply: Continuity| s.order.conditions() <= supply.conditions();
    let mut one_face = false;
    let face = match found(Middle::Edge) {
        Err(e) if stops(&e) => return Err(e),
        Ok((candidates, supply)) if holds(supply) => candidates.first().map(|(f, _)| *f),
        // A side that only ends on the edges leaves them as it likes: any face there will do.
        at_edge if s.order == Continuity::G0 => match bounding(target, &chain) {
            Some(face) => Some(face),
            None => at_edge?.0.first().map(|(f, _)| *f),
        },
        at_edge => match found(Middle::Chord) {
            Err(e) if stops(&e) => return Err(e),
            Ok((candidates, supply)) if holds(supply) => {
                one_face = at_edge.is_ok();
                candidates.first().map(|(f, _)| *f)
            }
            _ => return Err(parts_company(at_edge?.1, s.order)),
        },
    };
    let face = face.ok_or_else(|| KernelError::Invalid("no face of the target holds the picked edges".into()))?;
    let edges: Vec<(&b::Edge, bool)> = chain.iter().filter_map(|(e, forward)| target.edges.get(*e).map(|x| (x, *forward))).collect();
    // The way the face's boundary runs is one thing for the whole chain. For reading a knot it matters
    // only where no other face shares any of the edges ([`bridge::frames`]). For which side of the chain
    // the face is on, the edges tell past which none goes on smoothly from it, however few they are:
    // past the others the match may leave either way, and along these it would start back over the face.
    let way = |&(e, forward): &(usize, bool)| Some(bridge::boundary_runs_along(target, face, e)? == forward);
    let agreed = |ways: Vec<bool>| ways.first().copied().filter(|first| ways.iter().all(|x| x == first));
    let free = |e: usize| target.edges.get(e).is_some_and(|x| x.uses.len() == 1);
    let ends = |e: usize| target.edges.get(e).is_some_and(|x| parts_from(target, face, x));
    let runs_along = if chain.iter().all(|(e, _)| free(*e)) { chain.iter().map(way).collect::<Option<Vec<bool>>>().and_then(agreed) } else { None };
    let ends_along = agreed(chain.iter().filter(|(e, _)| free(*e) || ends(*e)).filter_map(way).collect());
    Ok(Seam {
        target,
        side,
        order: s.order,
        mid,
        face,
        one_face,
        surface: Patch::of(target, face)?.surface,
        runs_along,
        ends_along,
        tolerance: edges.iter().fold(0.0, |t, (e, _)| t.max(e.tolerance)),
        chain,
    })
}

/// A face of `r` that every edge of `chain` bounds.
fn bounding(r: &b::Brep, chain: &Chain) -> Option<usize> {
    let bounds = |f: usize, e: usize| r.edges.get(e).is_some_and(|x| x.uses.iter().any(|u| u.face as usize == f));
    (0..r.faces.len()).find(|f| chain.iter().all(|(e, _)| bounds(*f, *e)))
}

/// Whether the other faces of `r` at its edge `e` all turn away from `face` there, by more than a
/// degree at the edge's middle.
fn parts_from(r: &b::Brep, face: usize, e: &b::Edge) -> bool {
    let mid = ExactCurve::read(e.parameters()).ok().and_then(|c| c.at(e.interval, 0.5)).map(|(p, _)| p);
    let normal = |f: usize| Patch::of(r, f).ok()?.normal_near(mid?).map(|(n, _)| n);
    let Some(own) = normal(face) else { return false };
    let mut others = e.uses.iter().map(|u| u.face as usize).filter(|f| *f != face);
    others.all(|f| normal(f).is_some_and(|n| angle_deg(own, n) > 1.0))
}

/// What counts as held by a match of `body` to `seams`: the gap the modelling tolerance or the
/// picked edges' own, the rest as [`super::seam_continuity`] has it. Two chains may end twice that
/// gap apart, which the corner between them halves.
fn limits(body: &Body, seams: &[Seam<'_>]) -> SidesLimits {
    let gap = seams.iter().fold(body.size() * 1e-6 + 1e-9, |t, s| t.max(s.tolerance));
    SidesLimits { gap, angle: ANGLE, curvature: G2_REL, change: G3_REL, corner: 2.0 * gap }
}

/// `sheet` with every one of `seams` held, or the refusal that says which two cannot be.
fn built(body: &Body, sheet: &b::Brep, seams: &[Seam<'_>]) -> Result<ops::SidesMade> {
    let asks: Vec<TargetSide<'_>> = seams
        .iter()
        .map(|s| {
            let chain = s.chain.iter().filter_map(|(e, forward)| {
                let edge = s.target.edges.get(*e)?;
                let [from, to] = edge.interval;
                Some((edge.parameters(), if *forward { [from, to] } else { [to, from] }))
            });
            TargetSide {
                side: match s.side {
                    Side::U0 => Boundary::Left,
                    Side::U1 => Boundary::Right,
                    Side::V0 => Boundary::Bottom,
                    Side::V1 => Boundary::Top,
                },
                order: s.order.order(),
                chain: chain.collect(),
                surface: &s.surface,
                runs_along: s.runs_along,
                ends_along: s.ends_along,
                // An edge may lie a fit tolerance off its own face, as the bridge allows.
                reach: (body.size() * 1e-4).max(2.0 * s.tolerance),
            }
        })
        .collect();
    let made = ops::match_sides(sheet, &asks, &limits(body, seams)).map_err(refused)?;
    made.map_err(|why| {
        let place = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
        KernelError::Invalid(match why {
            SidesRefused::OneSide { sides: [a, z] } => {
                format!("sides {} and {} are both for one side of the face: pick edges nearer the side each is for", a + 1, z + 1)
            }
            SidesRefused::Apart { sides: [a, z], at, distance } => format!(
                "the edges picked for sides {} and {} do not meet at the corner the two share: they end {} mm apart, near {}. Extend or trim the targets until they meet",
                a + 1,
                z + 1,
                apart(distance),
                place([at.x, at.y, at.z])
            ),
            SidesRefused::Planes { sides: [a, z], at, angle } => format!(
                "no smooth face meets the targets of sides {} and {} at the corner they share, {}: their tangent planes differ by {:.2} degrees there. Use g0 for one of them",
                a + 1,
                z + 1,
                place([at.x, at.y, at.z]),
                angle.to_degrees()
            ),
            SidesRefused::Back { side, at } => format!(
                "side {} cannot be smooth with its target: near {} the face, as the other sides set it, can only start back over the target's own face, or square to it. Match that side alone, or use g0 for it",
                side + 1,
                place([at.x, at.y, at.z])
            ),
            SidesRefused::Narrow { side, at } => format!(
                "side {} cannot be smooth with its target: at {} the face has no tangent plane (it closes to a point there, or its outermost control points coincide). Use g0 for that side",
                side + 1,
                place([at.x, at.y, at.z])
            ),
        })
    })
}

/// A distance that is too large, in mm: never rounded to nothing.
fn apart(distance: f64) -> String {
    if distance < 1e-3 { format!("{distance:.1e}") } else { format!("{distance:.3}") }
}

/// A failure of solidcore's as this kernel's: what it refuses in words, the words.
fn refused(e: solidcore_ops::Error) -> KernelError {
    match e {
        solidcore_ops::Error::Unsupported(why) => KernelError::Invalid(format!("the sides of this face cannot be matched together: {why}")),
        solidcore_ops::Error::PastTolerance { bound } => KernelError::Invalid(format!(
            "the face has no net of its own, and the nearest one found is {bound:.4} mm from it: rebuild it with Rebuild Surface first"
        )),
        e => crate::smlib_error("SMLib match: several sides", solidcraft_smlib::Error::Refused(e)),
    }
}

/// What the user should know of a match of several sides, in the order of the entries: a side that
/// holds less than it was asked, by how much, and why where two targets disagree at a corner.
fn findings(seams: &[Seam<'_>], matched: &ops::SidesMatched, limits: &SidesLimits) -> Vec<String> {
    let mut notes = Vec::new();
    let mut missed = false;
    for (i, (s, seam)) in seams.iter().zip(&matched.seams).enumerate() {
        let number = i + 1;
        if s.one_face {
            notes.push(format!("side {number}: {FROM_ONE_FACE}"));
        }
        let held = seam.held(s.order.order(), limits);
        if held == Some(s.order.order()) {
            continue;
        }
        missed = true;
        notes.push(match held {
            None => format!("side {number} is up to {:.2e} mm from its edges", seam.gap),
            Some(0) => format!("side {number} meets its edges but is not smooth with the target: up to {:.3} degrees off", seam.angle.to_degrees()),
            Some(1) => format!(
                "side {number} holds g1, not {}: its curvature across the seam differs by up to {:.1}%",
                s.order.as_str(),
                seam.curvature_share * 100.0
            ),
            Some(_) => format!(
                "side {number} holds g2, not {}: the change of its curvature differs by up to {:.0}%",
                s.order.as_str(),
                seam.change_share * 100.0
            ),
        });
    }
    if missed {
        for c in &matched.conflicts {
            let [a, z] = c.sides;
            let at = Vec3::new(c.at.x, c.at.y, c.at.z);
            notes.push(format!(
                "the targets of sides {} and {} curve differently at the corner they share, {at}, so no face holds both there",
                a + 1,
                z + 1
            ));
        }
    }
    if matched.folds {
        notes.push("the rebuilt face folds over: a side moved too far for the rest of it to follow".into());
    }
    notes
}

#[cfg(test)]
#[path = "sides_tests.rs"]
mod tests;
