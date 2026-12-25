//! Replace: one face of a body replaced
//! by a T-spline sheet laid out on the face's loops, fitted to the face, attached to its
//! neighbours and sewn back in.
//!
//! Sequencing only, as Fill's (the parent module's notes): every point, direction and length is
//! a kernel call's, the maths of ψ and the fit `solidcore_nurbs::tspline::correspondence`'s.
//!
//! **The sequence** ([`replace_on`]):
//! 1. **The face's loops**: its record's loops, the first its outer loop (the
//!    kernel's records list it first, as SMLib requires) and the rim, the others its holes, each
//!    run as the record runs it: the face on its left about the face's natural normal, the
//!    opening's way round as Fill takes a rim and its holes, so the nesting is not asked. Refused,
//!    each naming a point and the way out: a vertex loop (a pole), an edge the face uses twice (a
//!    periodic face's seam) or a loop that runs round its surface's period in (u, v)
//!    (`correspondence::loop_winds`), an edge of the loops that bounds no other face (an open
//!    edge) or more than one other, and a vertex two of the loops' links start at (a hole touching
//!    the outer loop, not laid out yet).
//! 2. **Orders** (as the old face was): per link, G1 where the face meets its
//!    neighbour smoothly all along the edge (the kernel's exact `tangent_all_along` at the face
//!    check's angle, [`crate::tangent::edges_smooth_ordered`]), else G0; or the order asked for
//!    every link; then the orders asked per link. Each link's neighbour is pinned to its other
//!    face, so the attachment never continues the face being replaced.
//! 3. **The layout and the start**: Fill's (parent module, steps 3–6) in Replace's face mode
//!    (`laid_out_on`): each vertex's turn is the old face's own corner angle in its tangent plane,
//!    each kink's bisector lies in that plane. A place where the face's parameters do not chart
//!    its tangent plane (the kernel's `face_chart::natural_normal`: a pole, a cone's tip) is
//!    refused, naming it.
//! 4. **ψ**: the start's pass 1 again on the layout's cage placed in the face's
//!    (u, v): each run's edge row fitted at G0 to the loops' pcurves at the run's stations (the same
//!    stations and the same map of the chain's vertices onto the run as the 3D start), each kink's
//!    inner point at `λ_v J⁺ b` from its edge point (`λ_v` copied, `J⁺ b` the kernel's
//!    `face_chart::tangent_preimage` of the 3D bisector). ψ is always solved on the layout's own
//!    cage: a cage the user split or merged has the same charts and parameters, so the same ψ.
//!    On a plane the start is opened where it folds (parent module, step 6), and ψ is the start itself read in the face's (u, v): the two are one there
//!    (`correspondence` notes, Planar exactness), so the fit has nothing to move.
//! 5. **The fit**: where an edge asks G1 or G2, the start's pass 2 first (as Fill's
//!    `filled_sheet`); then at the start's fit stations, ψ there, left out where ψ folds or the
//!    kernel's exact point-in-face test does not hold its (u, v) (`Query::face_holds_uv`), the old
//!    face's point there (`Query::face_point`) as the target, and `TSpline::fit_solve` under the
//!    start's roles. The attachment is made on the fitted cage, at the asked orders.
//! 6. **The report**: at the attached cage's check stations (each square's middle),
//!    the distance from the sheet's point there to its foot on the old face's surface (the
//!    kernel's projection, `Query::face_foot`, sought from ψ there), where the face holds the foot
//!    (`Query::face_holds_uv`): worst and mean, in mm, `FitMeasure::of`. A geometric distance,
//!    measured on the sheet the attachment made, not the fit's residual `|S(σ) − S_old(ψ(σ))|`:
//!    the attachment refits the corners after the fit, sliding points within the surface (a plane
//!    stays the plane), which the residual would report as distance. Left out and counted: a
//!    station where ψ folds (counted apart too), a foot the projection does not settle, or one off
//!    the face.
//! 7. **Sewn** (Join always on): the parent's `sewn_replaced`: the target split at the
//!    sheet's breaks, the face removed, the sheet sewn in, glued both ways, history composed
//!    (the face gone, the sheet's faces generated, the rest kept); a solid must close.
//!
//! **A cage the user shaped or edited**: [`replace_on`] with a cage attaches that
//! cage (its locked points fitted again, its free points kept) and sews it, with no fit;
//! [`replace_start_on`] gives the start and fit on its T-mesh, which the app measures its offsets
//! from.
//!
//! Not upstream. Not built: periodic faces (a seam, or a loop round the period)
//! are refused; they need ψ lifted by the period across the ring's closing join: that
//! needs a period shift through the G0 fit of a closed run and the start's solve, not built; a
//! sphere cap round its pole is therefore refused too (turning its frame is not built). A
//! hole touching the outer loop is refused, as Fill refuses a loop touching itself. No
//! crossing check.

use std::collections::{BTreeMap, BTreeSet};

use solidcore::geom::tol::ANG_TOL_RAD;
use solidcore::query::face_chart::tangent_preimage;
use solidcore_nurbs::tspline::attach::{RunFit, Side};
use solidcore_nurbs::tspline::correspondence::{loop_winds, FitMeasure, Station};
use solidcore_nurbs::tspline::start::{KinkColumn, Role};
use solidcore_nurbs::tspline::{SplitReport, TSpline};
use solidcore_record::brep::{Brep, Loop, Surface};
use solidcore_record::Vec3 as PlainVec3;

use super::join::{sewn_replaced, FillBody, RimLoops};
use super::{
    cage_err, cancelled, declined, laid_out_on, partials_on, pass_one, pass_two, place_param,
    pole_at, rim_jets, rule_of, ruled_on, same_atlas, seated, side_sheet, sound_at_more_spans,
    uv_on, FillRim, FillStart, Filled, Laid, Link, ON_CAGE,
};
use crate::body::Body;
use crate::pcurve;
use crate::query::Query;
use crate::tangent::edges_smooth_ordered;
use crate::tspline_attach::Told;
use crate::{Error, Result};

/// A face to replace (module notes).
#[derive(Clone, Debug)]
pub struct ReplaceFace<'a> {
    /// The body.
    pub body: &'a Body,
    /// The face: an index into the body's record faces.
    pub face: usize,
    /// The order of every link: 0 (G0), 1 (G1) or 2 (G2); `None` for the old face's own (G1 where
    /// it meets its neighbour smoothly, G0 elsewhere).
    pub order: Option<usize>,
    /// An order per link where it differs, the links numbered round the face's outer loop first,
    /// then each hole's ([`ReplaceBody::loops`]).
    pub orders: Vec<(usize, usize)>,
    /// The spans per region side: 2 to 16 (1 to 16 for a linear cage).
    pub spans: usize,
    /// The cage's degree: 3, or 1.
    pub degree: usize,
}

/// How closely the new surface follows the old face, in the model's units (mm).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReplaceFit {
    /// The largest distance from the new surface's point at a station to its foot on the old face.
    pub worst: f64,
    /// The mean of those distances.
    pub mean: f64,
    /// The stations measured.
    pub stations: usize,
    /// The stations left out: ψ folded there, or the foot not settled or off the face.
    pub left_out: usize,
    /// Of those, the ones where ψ folds.
    pub folded: usize,
}

/// What [`replace_on`] made.
#[derive(Debug)]
pub struct ReplaceBody {
    /// The sheet and the body it was sewn into, as Fill's Join gives them (`join` always on): the
    /// layout and pass 1's start in `fill.filled.start`, the cage the attachment was made on (the
    /// fitted start, or the cage given) in `fill.filled.cage`, the body, its history over the
    /// target (the face gone, the sheet's faces generated), whether it is closed, the rim's
    /// pieces and the glued edges.
    pub fill: FillBody,
    /// The face's loops as the layout took them: its outer loop, then its holes.
    pub loops: RimLoops,
    /// Each link's order as used, the links numbered as [`ReplaceFace::orders`] numbers them.
    pub orders: Vec<usize>,
    /// The fit's report.
    pub fit: ReplaceFit,
}

/// The face read (module notes, steps 1 and 2).
struct Read<'a> {
    rim: FillRim<'a>,
    loops: RimLoops,
    orders: Vec<usize>,
    face: u32,
}

/// A record vertex's point, for refusals.
fn point_of(record: &Brep, v: u32) -> [f64; 3] {
    record
        .vertices
        .get(v as usize)
        .map_or([f64::NAN; 3], |x| x.point)
}

/// The face's loops (module notes, step 1), refusing what Replace does not take.
fn face_loops(record: &Brep, face: usize) -> Result<RimLoops> {
    let f = record.faces.get(face).ok_or(Error::Argument)?;
    let fi = u32::try_from(face).map_err(|_| Error::Argument)?;
    let mut on_face: BTreeMap<u32, usize> = BTreeMap::new();
    for l in &f.loops {
        if let Loop::Edges { edges } = l {
            for u in edges {
                *on_face.entry(u.edge).or_insert(0) += 1;
            }
        }
    }
    let mut loops = Vec::new();
    for l in &f.loops {
        let edges = match l {
            Loop::Vertex { vertex } => return Err(pole_at(record, fi, point_of(record, *vertex))),
            Loop::Edges { edges } => edges,
        };
        let mut chain = Vec::new();
        let mut ends = Vec::new();
        for u in edges {
            let e = record.edges.get(u.edge as usize).ok_or(Error::Argument)?;
            let [a, b] = e.vertices.map(|v| point_of(record, v));
            if on_face.get(&u.edge).copied().unwrap_or(0) > 1 {
                return Err(declined(format!(
                    "the face wraps round its surface's seam (as a cylinder's or a cone's whole side does; the seam runs from {a:?} to {b:?}), which Replace does not lay a surface round yet: split the face along its length into two faces, and replace each"
                )));
            }
            match e.uses.len() {
                2 => {}
                1 => {
                    return Err(declined(format!(
                        "the face's edge from {a:?} to {b:?} bounds no other face: Replace sews the new surface to the face's neighbours along its edges, and an open edge has none: fill the opening with Fill instead"
                    )))
                }
                n => {
                    return Err(declined(format!(
                        "the face's edge from {a:?} to {b:?} is shared by {n} faces: Replace sews the new surface along edges of two faces: separate the faces that meet there first"
                    )))
                }
            }
            let [s, t] = e.interval;
            let (from, to) = if u.forward { (s, t) } else { (t, s) };
            ends.push([
                pcurve::eval(&u.pcurve, from).ok_or(Error::Degenerate)?,
                pcurve::eval(&u.pcurve, to).ok_or(Error::Degenerate)?,
            ]);
            chain.push((u.edge as usize, u.forward));
        }
        if loop_winds(&ends, f.domain) {
            let at = chain
                .first()
                .and_then(|&(e, along)| record.edges.get(e).map(|x| (x, along)))
                .map_or([f64::NAN; 3], |(x, along)| {
                    point_of(record, if along { x.vertices[0] } else { x.vertices[1] })
                });
            return Err(declined(format!(
                "the face's loop through {at:?} runs round its surface's period (as a cylinder's whole side does), which Replace does not lay a surface round yet: split the face along its length into two faces, and replace each"
            )));
        }
        loops.push(chain);
    }
    // each vertex starts one link: no loop touches another or itself
    let mut seen: BTreeSet<u32> = BTreeSet::new();
    for &(e, along) in loops.iter().flatten() {
        let [v0, v1] = record.edges.get(e).ok_or(Error::Argument)?.vertices;
        let v = if along { v0 } else { v1 };
        if !seen.insert(v) {
            return Err(declined(format!(
                "the face's loops meet at {:?} (a hole touching the outer loop, or a loop touching itself), which Replace does not lay out yet: split the face there so that its loops stay apart, and replace each part",
                point_of(record, v)
            )));
        }
    }
    let mut each = loops.into_iter();
    let rim = each.next().ok_or(Error::Argument)?;
    Ok(RimLoops {
        rim,
        holes: each.collect(),
    })
}

/// The face read (module notes, steps 1 and 2).
fn read<'a>(rf: &ReplaceFace<'a>) -> Result<Read<'a>> {
    let (record, order) = rf.body.to_record()?;
    let loops = face_loops(&record, rf.face)?;
    let face = u32::try_from(rf.face).map_err(|_| Error::Argument)?;
    let links: Vec<(usize, bool)> = loops
        .rim
        .iter()
        .chain(loops.holes.iter().flatten())
        .copied()
        .collect();
    let mut pins = Vec::new();
    for &(e, _) in &links {
        let other = record
            .edges
            .get(e)
            .and_then(|x| x.uses.iter().find(|u| u.face != face))
            .ok_or(Error::Argument)?;
        pins.push((e, other.face as usize));
    }
    let mut orders = match rf.order {
        Some(o) if o <= 2 => vec![o; links.len()],
        Some(_) => return Err(Error::Argument),
        None => {
            let edges: Vec<usize> = links.iter().map(|&(e, _)| e).collect();
            edges_smooth_ordered(rf.body, &order, &edges, ANG_TOL_RAD)?
                .into_iter()
                .map(|smooth| usize::from(smooth == Some(true)))
                .collect()
        }
    };
    for &(i, o) in &rf.orders {
        if o > 2 {
            return Err(Error::Argument);
        }
        *orders.get_mut(i).ok_or(Error::Argument)? = o;
    }
    let rim = FillRim {
        body: rf.body,
        chain: loops.rim.clone(),
        holes: loops.holes.clone(),
        order: 0,
        orders: orders
            .iter()
            .copied()
            .enumerate()
            .filter(|&(_, o)| o != 0)
            .collect(),
        pins,
        marks: Vec::new(),
        classes: Vec::new(),
        spans: rf.spans,
        degree: rf.degree,
    };
    Ok(Read {
        rim,
        loops,
        orders,
        face,
    })
}

/// ψ (module notes, step 4), on the layout's own cage; on a plane, pass 1's `start` in
/// the face's parameters.
fn psi_of(laid: &Laid, face: u32, start: &TSpline) -> Result<TSpline> {
    let record = &laid.record;
    if on_plane(record, face) {
        return psi_on_plane(laid, face, start);
    }
    let uv = |l: &Link, s: f64| -> Result<[f64; 3]> {
        let [u, v] = uv_on(record, face, l, l.record_at(s)?)?;
        Ok([u, v, 0.0])
    };
    let mut places = Vec::new();
    for &pos in &laid.plan.boundary_at {
        let l = laid.links.get(pos.edge).ok_or(Error::Argument)?;
        let [u, v, w] = uv(l, l.param(pos.at, true))?;
        places.push(PlainVec3::new(u, v, w));
    }
    let cage = laid.plan.cage(&places).map_err(|e| cage_err(&e))?;
    let mut jets = Vec::new();
    for s in &laid.sides {
        cancelled()?;
        jets.push(rim_jets(&cage, s, &laid.links, &laid.bounds, &uv)?);
    }
    let fits: Vec<RunFit<'_>> = laid
        .sides
        .iter()
        .zip(&jets)
        .map(|(s, j)| (s.chart, s.side, 0, j.as_slice()))
        .collect();
    let fitted = cage.fit_sides_on(&fits).map_err(|e| cage_err(&e))?;
    let runs: Vec<(usize, Side)> = laid.sides.iter().map(|s| (s.chart, s.side)).collect();
    let mut kinks: Vec<KinkColumn> = Vec::new();
    for ((k, pk), b) in laid.kinks.iter().zip(&laid.plan.kinks).zip(&laid.bisectors) {
        let l = laid.links.get(pk.at.edge).ok_or(Error::Argument)?;
        let (su, sv) = partials_on(record, face, l, place_param(l, pk.at.at)?)?;
        let Some([bu, bv]) = tangent_preimage(su, sv, *b) else {
            let at = l
                .point(l.param(pk.at.at, true))
                .map_or([f64::NAN; 3], |p| [p.x, p.y, p.z]);
            return Err(pole_at(record, face, at));
        };
        kinks.push(KinkColumn {
            bisector: PlainVec3::new(bu, bv, 0.0),
            ..*k
        });
    }
    cancelled()?;
    let roles = fitted
        .start_roles(&runs, &kinks)
        .map_err(|e| cage_err(&e))?;
    fitted.start_solve(&roles).map_err(|e| cage_err(&e))
}

/// Whether the face is a plane's.
fn on_plane(record: &Brep, face: u32) -> bool {
    record.faces.get(face as usize).is_some_and(|f| {
        matches!(
            f.surface,
            Surface::Plane { .. } | Surface::PlaneThrough { .. }
        )
    })
}

/// ψ on a plane: `start` read in the face's parameters, point by point (module notes, step 4).
fn psi_on_plane(laid: &Laid, face: u32, start: &TSpline) -> Result<TSpline> {
    let record = &laid.record;
    let l = laid.links.first().ok_or(Error::Argument)?;
    let t = place_param(l, 0.0)?;
    let at = l.point(l.param(0.0, true))?;
    let uv = uv_on(record, face, l, t)?;
    let (su, sv) = partials_on(record, face, l, t)?;
    start
        .psi_on_plane((at.into(), uv), &|step| {
            tangent_preimage(su, sv, step.into())
        })
        .map_err(|e| cage_err(&e))
}

/// Stations with their targets on the old face (module notes, steps 5 and 6).
struct Targets {
    at: Vec<(Station, PlainVec3)>,
    outside: usize,
    folded: usize,
}

/// The old face's points at `stations` through ψ, the stations ψ folds at or puts off the face
/// counted and left out (module notes, step 5).
fn targets_at(
    psi: &TSpline,
    query: &Query<'_>,
    face: usize,
    stations: &[Station],
) -> Result<Targets> {
    let mut out = Targets {
        at: Vec::new(),
        outside: 0,
        folded: 0,
    };
    for &st in stations {
        match psi.psi_at(st).map_err(|e| cage_err(&e))? {
            None => out.folded += 1,
            Some(uv) if query.face_holds_uv(face, uv) == Some(true) => {
                let p = query.face_point(face, uv).ok_or_else(|| {
                    Error::Internal(format!(
                        "tspline_replace: the old face has no point at its parameters {uv:?}, inside it"
                    ))
                })?;
                out.at.push((st, p));
            }
            Some(_) => out.outside += 1,
        }
    }
    Ok(out)
}

/// The fitted start (module notes, step 5) from pass 1's `start` on a cage of `laid`'s layout:
/// pass 2 where an edge asks G1 or G2, then the fit; with the roles the fit held.
fn fitted(
    laid: &Laid,
    start: (TSpline, Vec<Role>),
    psi: &TSpline,
    query: &Query<'_>,
    face: usize,
) -> Result<(TSpline, Vec<Role>)> {
    let (start, roles) = if laid.sides.iter().any(|s| s.order > 0) {
        let face = u32::try_from(face).map_err(|_| Error::Argument)?;
        let opening = on_plane(&laid.record, face).then_some(laid.tolerance);
        let (cage, roles, _) = pass_two(&start.0, &laid.record, &laid.sides, opening)?;
        (cage, roles)
    } else {
        start
    };
    cancelled()?;
    let stations = start.fit_stations().map_err(|e| cage_err(&e))?;
    let targets = targets_at(psi, query, face, &stations)?;
    cancelled()?;
    let fitted = start
        .fit_solve(&roles, &targets.at)
        .map_err(|e| cage_err(&e))?;
    Ok((fitted, roles))
}

/// The report (module notes, step 6) on the attached cage: at each check station where ψ does not
/// fold, the sheet's point there and its foot on the old face's surface, sought from ψ there (the
/// kernel's projection), kept where the face holds the foot.
fn report(cage: &TSpline, psi: &TSpline, query: &Query<'_>, face: usize) -> Result<ReplaceFit> {
    let stations = cage.check_stations().map_err(|e| cage_err(&e))?;
    let mut distances = Vec::new();
    let (mut left_out, mut folded) = (0usize, 0usize);
    for st in stations {
        let Some(near) = psi.psi_at(st).map_err(|e| cage_err(&e))? else {
            folded += 1;
            left_out += 1;
            continue;
        };
        let p = cage
            .eval_in(st.chart, st.at[0], st.at[1])
            .map_err(|e| cage_err(&e))?;
        match query.face_foot(face, p, near) {
            Some((uv, d)) if query.face_holds_uv(face, uv) == Some(true) => distances.push(d),
            _ => left_out += 1,
        }
    }
    let measured = FitMeasure::of(&distances);
    Ok(ReplaceFit {
        worst: measured.worst,
        mean: measured.mean,
        stations: measured.stations,
        left_out,
        folded,
    })
}

/// A face replaced (module notes): [`replace_on`] with no cage given. Runs within the current
/// cancel token ([`crate::cancel`]).
///
/// # Errors
/// As [`replace_on`].
pub fn replace(rf: &ReplaceFace<'_>) -> Result<ReplaceBody> {
    replace_on(rf, None)
}

/// A face replaced (module notes, steps 1–7), on `cage` where one is given: a cage of the face's
/// layout as the user has shaped and edited it, attached with the layout's ties (its locked points
/// fitted again, its free points kept) and sewn, with no fit; the report measured on it as on a
/// fitted one. Deterministic.
///
/// # Errors
/// [`Error::Argument`] for a face index past the record's faces, an order above G2, an order for
/// no link, or Fill's own argument errors (spans, degree); declined, naming a point and the way
/// out, for each refusal of the module notes (a pole or a cone's tip, a seam or a loop round the
/// period, an open or shared edge, touching loops) and for Fill's (a cusp, a slit, a size past the
/// cage's limits, a layout the loops cannot take, a corner whose walls both lean out at G1);
/// [`Error::Refused`] for a cage not of the face's layout; declined where the sewing does not glue
/// along an edge of the loops, or does not close a solid; the kernel's.
pub fn replace_on(rf: &ReplaceFace<'_>, cage: Option<&TSpline>) -> Result<ReplaceBody> {
    let tolerance = rf.body.tolerance()?;
    let asked = filled_at(rf, rf.spans, cage)?;
    let (read, filled, fit) = if cage.is_some() {
        asked
    } else {
        let holes = asked.0.rim.holes.len();
        sound_at_more_spans(
            asked,
            holes,
            tolerance,
            |made| &made.1,
            |spans| filled_at(rf, spans, None),
        )?
    };
    let fill = sewn_replaced(&read.rim, filled, rf.face, tolerance)?;
    Ok(ReplaceBody {
        fill,
        loops: read.loops,
        orders: read.orders,
        fit,
    })
}

/// [`replace_on`]'s sheet at `spans`, before it is sewn: the face read, the sheet and its fit.
fn filled_at<'a>(
    rf: &ReplaceFace<'a>,
    spans: usize,
    cage: Option<&TSpline>,
) -> Result<(Read<'a>, Filled, ReplaceFit)> {
    let mut read = read(rf)?;
    read.rim.spans = spans;
    let laid = laid_out_on(&read.rim, Some(read.face), cage)?;
    let (start, roles) = pass_one(&laid.cage, &laid, on_plane(&laid.record, read.face))?;
    let psi = psi_of(&laid, read.face, &start)?;
    let record = laid.record.clone();
    let query = Query::new(&record);
    let (used, sheet) = {
        if let Some(given) = cage {
            same_atlas(&laid.cage, &laid.sides, given)?;
            let sheet = side_sheet(given, &laid.record, &laid.sides, Told::Replace)?;
            (given.clone(), sheet)
        } else {
            let (fit, _) = fitted(&laid, (start.clone(), roles.clone()), &psi, &query, rf.face)?;
            let sheet = side_sheet(&fit, &laid.record, &laid.sides, Told::Replace)?;
            (fit, sheet)
        }
    };
    cancelled()?;
    let fit = report(&sheet.cage, &psi, &query, rf.face)?;
    let Laid {
        record: laid_record,
        plan,
        sides,
        links,
        ..
    } = laid;
    let filled = Filled {
        start: FillStart {
            record: laid_record,
            plan,
            cage: start,
            roles,
            sides,
            links: links.iter().map(|l| (l.edge, l.along)).collect(),
        },
        cage: used,
        sheet,
    };
    Ok((read, filled, fit))
}

/// `cage`, a cage of the face's layout as an edit left it (or the orders changed since), closed
/// under its sides' attach rule at the face's orders, as Fill's `fill_ruled_on`: what
/// [`replace_start_on`] takes.
///
/// # Errors
/// [`replace_on`]'s reading and layout errors; [`Error::Refused`] for a cage not of the face's
/// layout; the rule's.
pub fn replace_ruled_on(rf: &ReplaceFace<'_>, cage: &TSpline) -> Result<(TSpline, SplitReport)> {
    let read = read(rf)?;
    let laid = laid_out_on(&read.rim, Some(read.face), Some(cage))?;
    ruled_on(&laid, cage)
}

/// The start and fit on `cage`, a cage of the face's layout as the user has edited it (the rebase;
/// as Fill's `fill_start_on`): pass 1, pass 2 where an edge asks G1 or G2, and
/// the fit, on its T-mesh, ψ from the layout's own cage. The cage the app's offsets are measured
/// from (offset = absolute − this), one point per point of `cage`, with the roles the fit held.
/// Deterministic.
///
/// # Errors
/// [`replace_on`]'s reading and layout errors; [`Error::Refused`] for a cage not of the face's
/// layout or that its sides' attach rule would still refine; the fit's.
pub fn replace_start_on(rf: &ReplaceFace<'_>, cage: &TSpline) -> Result<(TSpline, Vec<Role>)> {
    let read = read(rf)?;
    let laid = laid_out_on(&read.rim, Some(read.face), Some(cage))?;
    same_atlas(&laid.cage, &laid.sides, cage)?;
    let (ruled, _) = rule_of(cage, &laid.sides).map_err(|e| cage_err(&e))?;
    if ruled != *cage {
        return Err(Error::Refused {
            operation: ON_CAGE,
            reason: "a cage its sides' attach rule would still refine: apply the rule to it first",
        });
    }
    let first = pass_one(
        &seated(&laid, cage)?,
        &laid,
        on_plane(&laid.record, read.face),
    )?;
    let psi = psi_of(&laid, read.face, &first.0)?;
    let record = laid.record.clone();
    let query = Query::new(&record);
    let (fit, roles) = fitted(&laid, first, &psi, &query, rf.face)?;
    if fit.points().len() != cage.points().len() {
        return Err(Error::Internal(
            "tspline_replace: the attachment refined a cage its rule had closed".into(),
        ));
    }
    Ok((fit, roles))
}

#[cfg(test)]
mod tests;
