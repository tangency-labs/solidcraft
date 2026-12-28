//! solidcore's T-splines ([`TSplines`]): kernel-api's plain T-spline read into
//! `solidcore_nurbs::tspline`'s, which does the maths, and written back as plain values. Errors keep
//! solidcore's words. An attached sheet's edge picks are read as Patch, Blend and Match read
//! theirs, and its faces built by `solidcore_ops::tspline_attach` and assembled here, by the one
//! assembly every T-spline sheet goes through (`crate::tspline::sheet_body`).
//!
//! A cage of several charts (an atlas) is read through
//! `TSpline::from_charts`, chart 0 from the definition's own grid and the rest from its `charts`,
//! and written back through `TSpline::chart_defs`, whose derived knot values are `None`. A cage of
//! one chart takes the path it always took, so its plain form is what it was.
//!
//! A side tied to sketch curves (`TChain::Curves`) reads no body: its curves' exact pieces go to
//! `solidcore_ops::tspline_attach` as a `CurveTie`, at the tolerance the sheet's edges are made with
//! (`PATCH_TOLERANCE`), and are put end to end there first (`curve_chain`), so a gap, a branch or a
//! closed chain is refused naming the curves by their labels.
//!
//! An edge of a chain with its own order (`TChain::Edges`'s `orders`, per-edge orders) is named by
//! the pick whose edge it is, found as the chain finds its picks (`bridge::chain_picked`), and given
//! to `solidcore_ops::tspline_attach::attached_sheet_ordered` by its place in the chain; one that
//! names no edge of the chain is refused. With no such edge every side is built as before.
//!
//! A fill (`tspline_fill`) is solidcore-ops' `tspline_fill::fill_on` once:
//! the picks' edges made the opening's loops there (`rim_loops`: the rim and its holes), laid out,
//! started, attached and, with Join, sewn with its history. Its refusals keep solidcore's words. The offsets a design saves are taken
//! from the start on the cage's own grid (`fill_start_on`, at unit weights: a weight is the user's
//! shaping), per free point. A saved fill rebuilds as that start plus its offsets, given to
//! `fill_on`, which refits the locked rows and sews it in as a new fill; a cage split, merged or
//! reweighted is rebased (`tspline_fill_rebase`): closed under its sides' attach rule, its start
//! solved, its offsets the absolute points less the start, so its shape does not move.
//!
//! A cage point's weight changes through `TSpline::weighted_by`, its safe factors through
//! `TSpline::weight_range`: the hidden frame points take their share, so the sheet's edge follows its
//! edge points.
//!
//! An attached side is `(chart, side)`. On an atlas it is the whole side of the sheet that chart
//! side lies on (a run of chart sides through the points where two charts meet on the sheet's
//! side, `TSpline::sheet_run`), named by the run's lowest chart; solidcore's
//! calls take any part of a run and name it so in what they give back. On a cage of one chart every
//! side is chart 0's, and the calls are the one-chart ones.

use solidcore_nurbs::layout::{Class, Family};
use solidcore_nurbs::tspline::attach::Side;
use solidcore_nurbs::tspline::start::{self as fill_start, Role};
use solidcore_nurbs::tspline::{AddedLine, ChartDef, Dir, Join, RowCut, Segment, SplineError, TMesh, TSpline, WeightChange, weighted_points};
use solidcore_ops::tspline_attach::{self as attach, AttachedSheet, Band, ChainBreak, CurveTie, EdgeOrders, SideSeam, Tie, Tied};
use solidcore_ops::tspline_fill::{self as fill_ops, FillBody, FillRim, FillStart, ReplaceBody, ReplaceFace, RimMark};
use solidcraft_kernel_api::tspline::{
    CageSquare, FILL_SPANS, TAddedLine, TAttached, TChain, TChart, TCurve, TDir, TFill, TFillFamily, TFillLayout, TFillRebased, TFilled, TFlip,
    TJoin, TNet, TReweighted, TRowCut, TRuled, TRun, TSeam, TSheetSide, TSide, TSplineDef, TSplineError, TSplit, TStar, TTie, TWeightChange,
    TWeightRange, sentence,
};
use solidcraft_kernel_api::tspline::{TBand, TBandSeam, TFillSide, TMarkClass, TReplace, TReplaceFit, TReplaced, TTightCorners};
use solidcraft_kernel_api::{Construction, Continuity, TSplines, Vec3};

use super::Solidcore;
use crate::body::Body;
use crate::surfaces::PATCH_TOLERANCE;
use crate::{KernelError, Result};

fn invalid(e: SplineError) -> TSplineError {
    TSplineError::Invalid(e.to_string().into())
}

/// `runs` in solidcore's terms.
fn segments(runs: &[TRun]) -> Vec<Segment> {
    runs.iter()
        .map(|r| match *r {
            TRun::Column { i, j0, j1 } => Segment::Column { i, j0, j1 },
            TRun::Row { j, i0, i1 } => Segment::Row { j, i0, i1 },
        })
        .collect()
}

/// A run in the interface's terms.
fn run(s: &Segment) -> TRun {
    match *s {
        Segment::Column { i, j0, j1 } => TRun::Column { i, j0, j1 },
        Segment::Row { j, i0, i1 } => TRun::Row { j, i0, i1 },
    }
}

/// The T-spline `ts` describes, checked: a plain T-spline for one chart, else an atlas of chart 0
/// (the definition's own grid) and `ts.charts`, glued by `ts.joins`.
fn spline(ts: &TSplineDef) -> std::result::Result<TSpline, TSplineError> {
    if ts.charts.is_empty() && ts.joins.is_empty() {
        let mesh = TMesh::from_segments(ts.s.clone(), ts.t.clone(), &segments(&ts.runs)).map_err(invalid)?;
        return TSpline::new(mesh, ts.degree, &ts.points, &ts.weights).map_err(invalid);
    }
    let first = ChartDef { s: ts.s.iter().copied().map(Some).collect(), t: ts.t.iter().copied().map(Some).collect(), segments: segments(&ts.runs) };
    let charts: Vec<ChartDef> =
        std::iter::once(first).chain(ts.charts.iter().map(|c| ChartDef { s: c.s.clone(), t: c.t.clone(), segments: segments(&c.runs) })).collect();
    let joins: Vec<Join> = ts.joins.iter().map(|j| Join { a: (j.a.0, side(j.a.1)), b: (j.b.0, side(j.b.1)) }).collect();
    let ctrl = weighted_points(&ts.points, &ts.weights).map_err(invalid)?;
    TSpline::from_charts(ts.degree, &charts, &joins, ctrl).map_err(invalid)
}

/// `ts` in plain values: chart 0's grid lines, the maximal runs of present edges along each column
/// and then each row, its points and weights, and on an atlas its further charts (as solidcore
/// saves them, derived knot values `None`) and its joins.
fn plain(ts: &TSpline) -> TSplineDef {
    let (charts, joins) = if ts.chart_count() > 1 || !ts.joins().is_empty() {
        let charts = ts.chart_defs().into_iter().skip(1).map(|c| TChart { s: c.s, t: c.t, runs: c.segments.iter().map(run).collect() }).collect();
        let joins = ts.joins().iter().map(|j| TJoin { a: (j.a.0, plain_side(j.a.1)), b: (j.b.0, plain_side(j.b.1)) }).collect();
        (charts, joins)
    } else {
        (Vec::new(), Vec::new())
    };
    // Chart 0's own grid: every value of the lowest chart is its own.
    let mesh = ts.mesh();
    let (ns, nt) = (mesh.s_knots().len(), mesh.t_knots().len());
    let mut runs = Vec::new();
    for i in 0..ns {
        let mut from = None;
        for j in 0..nt {
            let here = j + 1 < nt && mesh.column_edge(i, j);
            match (here, from) {
                (true, None) => from = Some(j),
                (false, Some(f)) => {
                    runs.push(TRun::Column { i, j0: f, j1: j });
                    from = None;
                }
                _ => {}
            }
        }
    }
    for j in 0..nt {
        let mut from = None;
        for i in 0..ns {
            let here = i + 1 < ns && mesh.row_edge(i, j);
            match (here, from) {
                (true, None) => from = Some(i),
                (false, Some(f)) => {
                    runs.push(TRun::Row { j, i0: f, i1: i });
                    from = None;
                }
                _ => {}
            }
        }
    }
    TSplineDef {
        degree: ts.degree(),
        s: mesh.s_knots().to_vec(),
        t: mesh.t_knots().to_vec(),
        runs,
        points: ts.points(),
        weights: ts.weights(),
        charts,
        joins,
    }
}

/// The squares of `ts` in the interface's terms.
fn squares(ts: &TSpline) -> std::result::Result<Vec<CageSquare>, TSplineError> {
    let squares = ts.cage_squares().map_err(invalid)?;
    Ok(squares.into_iter().map(|q| CageSquare { at: q.at, point: q.point, outline: q.outline, chart: q.chart, star: q.star }).collect())
}

/// The star points of `ts` in the interface's terms, each with its note.
fn stars(ts: &TSpline) -> Vec<TStar> {
    // `star_notes` is one note per star point without a certified tangent plane, in the order
    // `star_points` lists them: each such point takes the next note.
    let mut notes = ts.star_notes().into_iter();
    ts.star_points()
        .into_iter()
        .map(|s| TStar { point: s.point, valence: s.valence, note: if s.tangent_plane { None } else { notes.next() } })
        .collect()
}

/// Why a side that closes on itself round a hole is not attached yet.
const CLOSED_SIDE: &str = "this side closes on itself round a hole, which can't be attached yet: Fill (coming next) attaches such sides";

/// The sheet's sides of `ts` in the interface's terms, each with the name of the side of the sheet
/// it lies on (`TSpline::sheet_run`): none for a side the run refuses, and none for a loop round a ring until Fill.
fn sheet_sides(ts: &TSpline) -> Vec<TSheetSide> {
    ts.sheet_sides()
        .into_iter()
        .map(|s| {
            // A loop round a ring (a closed run) offers no attach until Fill gives
            // closed sides their anchor and stops.
            let run = ts.sheet_run(s.chart, s.side).ok().filter(|r| !r.closed).map(|r| (r.chart, plain_side(r.side)));
            TSheetSide { chart: s.chart, side: plain_side(s.side), run, points: s.points }
        })
        .collect()
}

/// A line the closure to analysis-suitability added, in the interface's terms.
fn added(a: &AddedLine) -> TAddedLine {
    let along = match a.along {
        Dir::S => TDir::S,
        Dir::T => TDir::T,
    };
    TAddedLine { chart: a.chart, along, at: a.at, range: a.range }
}

/// solidcore's side for the interface's.
fn side(s: TSide) -> Side {
    match s {
        TSide::S0 => Side::S0,
        TSide::S1 => Side::S1,
        TSide::T0 => Side::T0,
        TSide::T1 => Side::T1,
    }
}

/// The interface's side for solidcore's.
fn plain_side(s: Side) -> TSide {
    match s {
        Side::S0 => TSide::S0,
        Side::S1 => TSide::S1,
        Side::T0 => TSide::T0,
        Side::T1 => TSide::T1,
    }
}

/// The number of derivatives an attached side holds: 0 to 2 for G0 to G2. G3 and up are refused.
fn order(g: Continuity) -> std::result::Result<usize, TSplineError> {
    match g {
        Continuity::G0 => Ok(0),
        Continuity::G1 => Ok(1),
        Continuity::G2 => Ok(2),
        Continuity::G3 | Continuity::G4 => Err(TSplineError::Invalid(format!("a T-spline side attaches at g0, g1 or g2, not {}", g.as_str()).into())),
    }
}

/// `sides` in solidcore's terms: `(chart, side, derivatives)`.
fn sides_of(sides: &[(usize, TSide, Continuity)]) -> std::result::Result<Vec<(usize, Side, usize)>, TSplineError> {
    sides.iter().map(|&(c, s, g)| Ok((c, side(s), order(g)?))).collect()
}

/// The pin `(edge point, face point)` of a tie whose chain is `chain` on `target`: the chain's edge
/// nearest the edge point (the body's nearest edge), and the face among that edge's own faces
/// nearest the face point. `None` when the nearest edge is not on the chain.
fn pin(target: &Body, chain: &[(usize, bool)], (on_edge, on_face): (Vec3, Vec3)) -> Result<Option<(usize, usize)>> {
    // A pin left from an earlier chain (a re-attach, or a target that changed) names no edge of
    // this chain: it no longer applies, and the edge chooses its face automatically.
    // Where a seam ends on a rim, the chain may run along either: its picks decided which.
    let mut picked = crate::surfaces::edges_picked(target, &[on_edge]).into_iter().chain([crate::surfaces::edge_near(target, on_edge)]).flatten();
    let Some(edge) = picked.find(|e| chain.iter().any(|&(c, _)| c == *e)) else {
        return Ok(None);
    };
    let faces: Vec<usize> = target
        .record()
        .edges
        .get(edge)
        .map(|e| e.uses.iter().map(|u| u.face as usize).collect())
        .ok_or_else(|| KernelError::Invalid("an edge reference".into()))?;
    let reach = target.size().max(1.0) * 100.0;
    let near = target.face_distances_near(on_face, reach)?;
    near.into_iter()
        .filter(|(f, _)| faces.contains(f))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(f, _)| Some((edge, f)))
        .ok_or_else(|| KernelError::Invalid("no face beside a pinned edge near its picked point".into()))
}

/// The number of derivatives a tie (or one edge of its chain) holds at order `g`, as the kernel
/// builds it ([`Construction::TsplineAttach`]).
fn derivatives_of(g: Continuity) -> Result<usize> {
    let g = crate::continuity_order::built_by(g, Construction::TsplineAttach)?;
    order(g).map_err(|e| KernelError::Invalid(e.to_string()))
}

/// The per-edge orders `(pick, order)` of a tie whose chain is `chain`, each pick an index into
/// the tie's picks whose edges are `picked` (as [`crate::bridge::chain_picked`] found them), as
/// places in the chain. A pick past the list, an edge not in the chain and two orders on one edge
/// are refused, naming them: the document ties each order to an edge of the chain by name, so a
/// miss here is an error, never skipped.
fn edge_orders(chain: &[(usize, bool)], picked: &[usize], orders: &[(usize, Continuity)]) -> Result<EdgeOrders> {
    let mut out: EdgeOrders = Vec::with_capacity(orders.len());
    for &(k, g) in orders {
        let edge = picked.get(k).ok_or_else(|| KernelError::Invalid(format!("a per-edge order names pick {k} of {} picks", picked.len())))?;
        let place = chain
            .iter()
            .position(|&(c, _)| c == *edge)
            .ok_or_else(|| KernelError::Invalid(format!("a per-edge order's edge (pick {k}) is not on the side's chain")))?;
        if out.iter().any(|&(p, _)| p == place) {
            return Err(KernelError::Invalid(format!("two per-edge orders on one edge of the chain (pick {k})")));
        }
        out.push((place, derivatives_of(g)?));
    }
    Ok(out)
}

/// Why the picked `curves` make no open chain (`attach::curve_chain`), in words naming them by
/// their labels, with the tip.
fn chain_break(b: &ChainBreak, curves: &[TCurve]) -> String {
    let label = |i: usize| curves.get(i).map_or_else(|| format!("curve {}", i + 1), |c| c.label.clone());
    match b {
        ChainBreak::Unreadable => "a picked curve can't be read: its ends are not finite points".into(),
        ChainBreak::Gap { curves: [a, b], distance } => format!(
            "{} and {} don't meet end to end ({distance:.3} mm apart). Tip: join their ends in the sketch (Coincident), or pick curves that run end to end.",
            sentence(&label(*a)),
            label(*b)
        ),
        ChainBreak::Branch { curves: at } => format!(
            "The picked curves don't make one chain: {} meet at one point ({}). Tip: pick curves that run one after another.",
            at.len(),
            at.iter().map(|i| label(*i)).collect::<Vec<_>>().join(", ")
        ),
        ChainBreak::Closed => match curves {
            [one] => {
                format!("{} closes on itself, and a side has two ends. Tip: use an arc, or split the circle in the sketch.", sentence(&one.label))
            }
            _ => "The picked curves close on themselves, and a side has two ends. Tip: use an arc, or split the circle in the sketch.".into(),
        },
    }
}

/// A side tied to sketch curves in solidcore's terms, its curves put end to end first: a gap, a
/// branch or a closed chain is refused naming the curves by their labels.
fn curve_tie(side: Side, order: usize, curves: &[TCurve]) -> Result<CurveTie> {
    let tie = CurveTie { side, order, curves: curves.iter().map(|c| c.pieces.clone()).collect(), tolerance: PATCH_TOLERANCE };
    if let Err(b) = attach::curve_chain(&tie).map_err(|e| crate::body::ops_failure("reading a T-spline side's curves", e))? {
        return Err(KernelError::Invalid(chain_break(&b, curves)));
    }
    Ok(tie)
}

/// How an attached side meets its chain, in the interface's terms. Two charts' strips that differed
/// at a join past the body's tolerance before one was copied onto the other moved the sheet there:
/// solidcore measures it without a counted floor, so it is judged here by the tolerance the sheet's
/// edges are made with.
fn seam(m: SideSeam) -> TSeam {
    let parted = m.join_mismatch > PATCH_TOLERANCE;
    TSeam {
        chart: m.chart,
        side: plain_side(m.side),
        exact: m.exact && !parted,
        gap: m.gap,
        angle: m.angle,
        curvature: m.curvature,
        join_mismatch: if parted { m.join_mismatch } else { 0.0 },
        turned_back: m.turned_back,
        tight_corners: m.tight_corners.map(|c| TTightCorners {
            count: c.count,
            at: Vec3::new(c.at[0], c.at[1], c.at[2]),
            radius: c.radius,
            bend: c.bend,
        }),
        ease_angle: m.ease_angle,
        ease_curvature: m.ease_curvature,
        band: m.band.map(|b| TBandSeam {
            fraction: b.fraction,
            width: b.width,
            radius: b.radius,
            inner: b.inner.into_iter().map(|p| Vec3::new(p[0], p[1], p[2])).collect(),
        }),
    }
}

/// What `attach::attached_sheet_ordered` made, in the interface's terms, its faces assembled into a body.
fn attached(sheet: AttachedSheet) -> Result<TAttached<Body>> {
    let form = crate::tspline::sheet_body(&sheet.faces)?;
    let point = |p: [f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let seams = sheet.seams.into_iter().map(seam).collect();
    let flips = sheet
        .flips
        .into_iter()
        .map(|f| TFlip {
            chart: f.chart,
            side: plain_side(f.side),
            at: point(f.at),
            into: point(f.into),
            faces: f.points.map(point),
            pinned: f.pinned,
        })
        .collect();
    Ok(TAttached { form, cage: plain(&sheet.cage), locked: sheet.locked, banded: plain(&sheet.banded), seams, flips })
}

/// A refusal of a fill: the user's rim or sizes declined keeps solidcore's words (each names its
/// cause and a way out), as invalid input; anything else as `ops_failure` words it.
fn fill_err(e: solidcore_ops::Error) -> KernelError {
    match e {
        solidcore_ops::Error::Declined { words, .. } => KernelError::Invalid(words),
        // A saved or edited cage that is not of the layout the rim gives now (the only refusal of
        // this kind a fill makes): solidcore's reason, with what most likely caused it and the way out.
        solidcore_ops::Error::Refused { reason, .. } => KernelError::Invalid(format!(
            "the saved cage no longer fits the layout its rim gives ({reason}): the rim's corners likely changed upstream. Tip: fill the opening again."
        )),
        e => crate::body::ops_failure("filling an opening", e),
    }
}

/// A defect of the fill's own pieces, never the user's input.
fn fill_defect(what: impl std::fmt::Display) -> KernelError {
    KernelError::Internal(format!("filling an opening: {what}"))
}

/// A layout's family in the interface's terms.
fn family(f: Family) -> TFillFamily {
    match f {
        Family::OGrid => TFillFamily::OGrid,
        Family::CornerRing => TFillFamily::CornerRing,
        Family::Lens => TFillFamily::Lens,
        Family::Fan(n) => TFillFamily::Fan(n),
        Family::OneChart => TFillFamily::OneChart,
        Family::Cut(n) => TFillFamily::Cut(n),
        Family::Ring => TFillFamily::Ring,
        Family::Pieces(n) => TFillFamily::Pieces(n),
    }
}

/// The layout of a fill whose loops are `links` (the rim's links, then each hole's: record edges of
/// `start.record`, loop vertex `k` the start of link `k`), with the star points of `sheet`'s cage and the corners its seams report in
/// the degenerate band. Points are read from the record and the cage, never computed.
fn fill_layout(start: &FillStart, links: &[(usize, bool)], sheet: &AttachedSheet) -> TFillLayout {
    let record = &start.record;
    let at = |k: usize| -> Option<Vec3> {
        let &(e, along) = links.get(k)?;
        let [first, last] = record.edges.get(e)?.vertices;
        let v = if along { first } else { last };
        record.vertices.get(v as usize).map(|x| Vec3::new(x.point[0], x.point[1], x.point[2]))
    };
    // A place inside link `k` at the fraction `f` of it: the edge's point at the affine image of
    // `f` on its interval, as the layout places it (for display; a converted conic's parameter is
    // its angle, so its point is near, not on, the cage's place).
    let along = |k: usize, f: f64| -> Option<Vec3> {
        let &(e, forward) = links.get(k)?;
        let edge = record.edges.get(e)?;
        let curve = solidcore_ops::eval_curve::ExactCurve::read(edge.parameters()).ok()?;
        curve.point(solidcore_nurbs::tspline::atlas_layout::interval_at(edge.interval, f, forward))
    };
    let layout = start.layout();
    let points = sheet.cage.points();
    let stars = sheet.cage.star_points().into_iter().filter_map(|s| points.get(s.point).map(|p| (*p, s.valence))).collect();
    let mut degenerate_corners = Vec::new();
    for (side, m) in start.sides.iter().zip(&sheet.seams) {
        let run = start.plan.runs.iter().find(|r| r.chart == side.chart && r.side == side.side);
        for (end, hold) in m.corners.iter().enumerate() {
            let Some(hold) = hold.as_ref().filter(|h| h.degenerate) else { continue };
            let vertex = if end == 0 { Some(side.from) } else { run.map(|r| r.to) };
            if let (Some(p), Some(g)) = (vertex.and_then(at), Continuity::from_order(hold.at_point)) {
                degenerate_corners.push((p, g));
            }
        }
    }
    // Each side with its edges, a piece of a marked edge as one, at its own order where it has one.
    let sides = start
        .sides
        .iter()
        .filter_map(|s| {
            let run = sheet.cage.sheet_run(s.chart, s.side).ok()?;
            let edges = s.chain.iter().enumerate().filter_map(|(k, &(e, forward))| {
                let own = s.orders.iter().find(|&&(i, _)| i == k).map_or(s.order, |&(_, o)| o);
                let edge = record.edges.get(e)?;
                let curve = solidcore_ops::eval_curve::ExactCurve::read(edge.parameters()).ok()?;
                let at = curve.point(solidcore_nurbs::tspline::atlas_layout::interval_at(edge.interval, 0.5, forward))?;
                Some((at, Continuity::from_order(own)?))
            });
            Some(TFillSide {
                chart: s.chart,
                side: plain_side(s.side),
                parts: run.parts.iter().map(|p| (p.chart, plain_side(p.side))).collect(),
                order: Continuity::from_order(s.order)?,
                edges: edges.collect(),
            })
        })
        .collect();
    TFillLayout {
        family: family(layout.family),
        charts: start.plan.charts.len(),
        stars,
        corners: layout.corners.iter().filter_map(|&k| at(k)).collect(),
        split_vertices: layout.splits.iter().filter_map(|s| s.vertex.and_then(at)).collect(),
        split_points: layout.splits.iter().filter_map(|s| s.vertex.map_or_else(|| along(s.at.edge, s.at.at), at)).collect(),
        splits: layout.splits.len(),
        passed_reflex: layout.passed.iter().filter_map(|p| at(p.vertex)).collect(),
        degenerate_corners,
        sides,
    }
}

/// The body a fill made, in the interface's terms: joined, with its history over the target (the
/// target's faces kept, the fill's generated, each rim piece from its edge); else the fill alone.
fn fill_form(body: &solidcore_ops::Body, history: solidcore_ops::history::History, joined: bool, target: &Body) -> Result<Body> {
    let (record, _) = body.to_record().map_err(fill_err)?;
    if joined {
        crate::record::body_from_ops_edit(record, history, &std::collections::BTreeSet::new(), target)
    } else {
        crate::surfaces::surface_body(&record)
    }
}

/// How far apart, in mm, a mark and an edge are one place: the kernel's working tolerance.
const SAME_POINT: f64 = 1e-5;

/// A fill's opening as its call names it, read once: the target's kernel form, the picks' edges
/// made the opening's loops (ops' `rim_loops`: the rim and its holes, ordered and turned by the
/// kernel's nesting query, refusing an open chain, a branch and separate openings in its own
/// words), each own order by its link's number (the rim's links first, then each hole's), and the
/// rim's order, and the marks on its edges (each on the record edge nearest its point).
struct RimPicks {
    form: crate::body::OpsForm,
    chain: Vec<(usize, bool)>,
    holes: Vec<Vec<(usize, bool)>>,
    marks: Vec<RimMark>,
    orders: Vec<(usize, usize)>,
    order: usize,
}

impl RimPicks {
    /// The rim in solidcore's terms, with `fill`'s spans and degree.
    fn rim(&self, fill: &TFill<'_, Body>) -> FillRim<'_> {
        FillRim {
            body: &self.form.0,
            chain: self.chain.clone(),
            holes: self.holes.clone(),
            order: self.order,
            orders: self.orders.clone(),
            pins: Vec::new(),
            marks: self.marks.clone(),
            classes: Vec::new(),
            spans: fill.spans,
            degree: fill.degree,
        }
    }
}

/// `fill`'s rim read and checked ([`RimPicks`]): each pick's edge the body's nearest
/// ([`crate::surfaces::edge_near`]).
fn rim_picks(fill: &TFill<'_, Body>) -> Result<RimPicks> {
    let target: &Body = fill.target;
    target.require_brep("filling an opening")?;
    if fill.edges.is_empty() || fill.edges.len() > 10_000 || fill.edges.iter().any(|p| !p.is_finite()) {
        return Err(KernelError::Invalid("pick 1 to 10000 points on the edges round the opening".into()));
    }
    if !FILL_SPANS.contains(&fill.spans) {
        return Err(KernelError::Invalid(format!("a fill takes {} to {} spans, not {}", FILL_SPANS.start(), FILL_SPANS.end(), fill.spans)));
    }
    if !matches!(fill.degree, 1 | 3) {
        return Err(KernelError::Invalid(format!("a fill's cage is cubic (3) or linear (1), not degree {}", fill.degree)));
    }
    let mut picked: Vec<usize> = Vec::with_capacity(fill.edges.len());
    for p in &fill.edges {
        picked.push(
            crate::surfaces::edge_near(target, *p)
                .ok_or_else(|| KernelError::Invalid("a picked point of the rim is on no edge of the body".into()))?,
        );
    }
    let form = target.ops_body_result("filling an opening", || KernelError::Invalid("a mesh body has no exact edges to fill".into()))?;
    // The ops record is the body's own, in canonical order: the picks' edge indices are its.
    let (record, _) = form.0.to_record().map_err(fill_err)?;
    if record.edges.len() != target.record().edges.len() {
        return Err(fill_defect("the body's record and its kernel form number their edges differently"));
    }
    let fill_ops::RimLoops { rim: chain, holes } = fill_ops::rim_loops(&record, &picked).map_err(fill_err)?;
    let mut orders: Vec<(usize, usize)> = Vec::with_capacity(fill.orders.len());
    for &(k, g) in &fill.orders {
        let edge = picked.get(k).ok_or_else(|| KernelError::Invalid(format!("an edge's own order names pick {k} of {} picks", picked.len())))?;
        // The opening's links: the rim's first, then each hole's in turn.
        let place = chain
            .iter()
            .chain(holes.iter().flatten())
            .position(|&(c, _)| c == *edge)
            .ok_or_else(|| KernelError::Invalid(format!("an edge's own order (pick {k}) is on no edge of the opening")))?;
        if orders.iter().any(|&(p, _)| p == place) {
            return Err(KernelError::Invalid(format!("two orders on one edge of the rim (pick {k})")));
        }
        orders.push((place, derivatives_of(g)?));
    }
    // Each mark on the edge nearest its point, as the picks are found; at a vertex, where an edge
    // off the opening (a tube's seam) is as near as the rim's, on the rim's.
    let on_opening = |edge: usize, at: Vec3| -> Result<usize> {
        let links = || chain.iter().chain(holes.iter().flatten()).map(|&(e, _)| e);
        if !links().any(|e| e == edge) {
            for e in links() {
                if crate::curvature_comb::edge_distance(target, e, at)?.is_some_and(|d| d <= SAME_POINT) {
                    return Ok(e);
                }
            }
        }
        Ok(edge)
    };
    let mut marks: Vec<RimMark> = Vec::with_capacity(fill.marks.len());
    for m in &fill.marks {
        if !m.at.is_finite() {
            return Err(KernelError::Invalid("a mark on the rim must be a finite point".into()));
        }
        let edge =
            crate::surfaces::edge_near(target, m.at).ok_or_else(|| KernelError::Invalid("a mark on the rim is on no edge of the body".into()))?;
        let edge = on_opening(edge, m.at)?;
        let class = match m.class {
            TMarkClass::Corner => Class::Corner,
            TMarkClass::Straight => Class::Straight,
        };
        marks.push(RimMark { edge, at: [m.at.x, m.at.y, m.at.z], class });
    }
    Ok(RimPicks { form, chain, holes, marks, orders, order: derivatives_of(fill.order)? })
}

/// The start on `cage`'s grid (ops' `fill_start_on`): one point per cage point, with
/// their roles. The start is solved at unit weights: a cage point's weight is the user's shaping,
/// as its offset is, and the start's points are read from the grid alone.
fn start_on(rim: &FillRim<'_>, cage: &TSpline) -> Result<(Vec<Vec3>, Vec<Role>)> {
    start_by(cage, |unit| fill_ops::fill_start_on(rim, unit))
}

/// The start `solve` gives on `cage`'s grid at unit weights ([`start_on`]), its points with their
/// roles, checked to be one per cage point.
fn start_by(cage: &TSpline, solve: impl FnOnce(&TSpline) -> solidcore_ops::Result<(TSpline, Vec<Role>)>) -> Result<(Vec<Vec3>, Vec<Role>)> {
    let mut def = plain(cage);
    def.weights = vec![1.0; def.weights.len()];
    let unit = spline(&def).map_err(fill_defect)?;
    let (start, roles) = solve(&unit).map_err(fill_err)?;
    let start = start.points();
    if start.len() != roles.len() || start.len() != def.points.len() {
        return Err(fill_defect("the start and the cage have different grids"));
    }
    Ok((start, roles))
}

/// A replacement's face read and checked: the target's kernel form, the face,
/// and each own order by its link's number in Replace's numbering (the face's loops as the record
/// lists them, the outer first, each run as the record runs it).
struct FacePicks {
    form: crate::body::OpsForm,
    face: usize,
    order: Option<usize>,
    orders: Vec<(usize, usize)>,
}

impl FacePicks {
    /// The face in solidcore's terms, with `replace`'s spans and degree.
    fn face(&self, replace: &TReplace<'_, Body>) -> ReplaceFace<'_> {
        ReplaceFace {
            body: &self.form.0,
            face: self.face,
            order: self.order,
            orders: self.orders.clone(),
            spans: replace.spans,
            degree: replace.degree,
        }
    }
}

/// `replace`'s face read and checked ([`FacePicks`]).
fn face_picks(replace: &TReplace<'_, Body>) -> Result<FacePicks> {
    let target: &Body = replace.target;
    target.require_brep("replacing a face")?;
    if !FILL_SPANS.contains(&replace.spans) {
        return Err(KernelError::Invalid(format!("a replacement takes {} to {} spans, not {}", FILL_SPANS.start(), FILL_SPANS.end(), replace.spans)));
    }
    if !matches!(replace.degree, 1 | 3) {
        return Err(KernelError::Invalid(format!("a replacement's cage is cubic (3) or linear (1), not degree {}", replace.degree)));
    }
    let form = target.ops_body_result("replacing a face", || KernelError::Invalid("a mesh body has no exact faces to replace".into()))?;
    // The ops record is the body's own, in canonical order: the face's and edges' indices are its.
    let (record, _) = form.0.to_record().map_err(fill_err)?;
    if record.edges.len() != target.record().edges.len() || record.faces.len() != target.record().faces.len() {
        return Err(fill_defect("the body's record and its kernel form number their faces and edges differently"));
    }
    let face = record.faces.get(replace.face).ok_or_else(|| KernelError::Invalid(format!("the body has no face {}", replace.face)))?;
    // The face's links, as Replace numbers them: its loops in the record's order, each as it runs.
    let links: Vec<usize> = face
        .loops
        .iter()
        .flat_map(|l| match l {
            solidcore_record::brep::Loop::Edges { edges } => edges.iter().map(|u| u.edge as usize).collect::<Vec<usize>>(),
            solidcore_record::brep::Loop::Vertex { .. } => Vec::new(),
        })
        .collect();
    let mut orders: Vec<(usize, usize)> = Vec::with_capacity(replace.orders.len());
    for &(edge, g) in &replace.orders {
        let place = links.iter().position(|&e| e == edge).ok_or_else(|| {
            KernelError::Invalid(format!(
                "an edge's own order is on edge {edge}, which is not one of the face's edges. Tip: pick an edge round the face"
            ))
        })?;
        if orders.iter().any(|&(p, _)| p == place) {
            return Err(KernelError::Invalid(format!("two orders on one edge of the face (edge {edge})")));
        }
        orders.push((place, derivatives_of(g)?));
    }
    let order = replace.order.map(derivatives_of).transpose()?;
    Ok(FacePicks { form, face: replace.face, order, orders })
}

impl TSplines for Solidcore {
    fn tspline_flat_cage(&self, size: [f64; 2], spans: [usize; 2], degree: usize) -> std::result::Result<TSplineDef, TSplineError> {
        TSpline::flat_cage(size, spans, degree).map(|ts| plain(&ts)).map_err(invalid)
    }

    fn tspline_polygon_cage(&self, n: usize, size: [f64; 2], spans: usize, degree: usize) -> std::result::Result<TSplineDef, TSplineError> {
        TSpline::polygon_cage(n, size, spans, degree).map(|ts| plain(&ts)).map_err(invalid)
    }

    fn tspline_stars(&self, ts: &TSplineDef) -> std::result::Result<Vec<TStar>, TSplineError> {
        Ok(stars(&spline(ts)?))
    }

    fn tspline_sides(&self, ts: &TSplineDef) -> std::result::Result<Vec<TSheetSide>, TSplineError> {
        Ok(sheet_sides(&spline(ts)?))
    }

    fn tspline_sheet_run(&self, ts: &TSplineDef, chart: usize, s: TSide) -> std::result::Result<(usize, TSide), TSplineError> {
        let run = spline(ts)?.sheet_run(chart, side(s)).map_err(invalid)?;
        if run.closed {
            return Err(TSplineError::Invalid(CLOSED_SIDE.into()));
        }
        Ok((run.chart, plain_side(run.side)))
    }

    fn tspline_net(&self, ts: &TSplineDef) -> std::result::Result<TNet, TSplineError> {
        let spline = spline(ts)?;
        Ok(TNet {
            lines: spline.cage_lines(),
            squares: squares(&spline)?,
            frame: spline.frame_vertices(),
            stars: stars(&spline),
            sides: sheet_sides(&spline),
        })
    }

    fn tspline_check(&self, ts: &TSplineDef) -> std::result::Result<TSplineDef, TSplineError> {
        spline(ts).map(|t| plain(&t))
    }

    fn tspline_frame_vertices(&self, ts: &TSplineDef) -> std::result::Result<Vec<bool>, TSplineError> {
        Ok(spline(ts)?.frame_vertices())
    }

    fn tspline_cage_lines(&self, ts: &TSplineDef) -> std::result::Result<Vec<[usize; 2]>, TSplineError> {
        Ok(spline(ts)?.cage_lines())
    }

    fn tspline_cage_squares(&self, ts: &TSplineDef) -> std::result::Result<Vec<CageSquare>, TSplineError> {
        squares(&spline(ts)?)
    }

    fn tspline_edge_shares(&self, ts: &TSplineDef, delta: &mut [Vec3]) -> std::result::Result<(), TSplineError> {
        spline(ts)?.edge_shares(delta);
        Ok(())
    }

    fn tspline_weighted(&self, ts: &TSplineDef, picks: &[usize], change: TWeightChange<'_>) -> std::result::Result<TReweighted, TSplineError> {
        let change = match change {
            TWeightChange::By(f) => WeightChange::By(f),
            TWeightChange::To(w) => WeightChange::To(w),
        };
        let r = spline(ts)?.weighted_by(picks, change).map_err(invalid)?;
        Ok(TReweighted { weights: r.weights, moved: r.moved })
    }

    fn tspline_weight_range(&self, ts: &TSplineDef, picks: &[usize]) -> std::result::Result<TWeightRange, TSplineError> {
        let r = spline(ts)?.weight_range(picks).map_err(invalid)?;
        Ok(TWeightRange { min: r.min, max: r.max })
    }

    fn tspline_split(&self, ts: &TSplineDef, squares: &[(usize, [f64; 2])]) -> std::result::Result<TSplit, TSplineError> {
        let (split, report) = spline(ts)?.split_squares_report(squares).map_err(invalid)?;
        Ok(TSplit { cage: plain(&split), round_star: report.round_star, closed: report.closed.iter().map(added).collect() })
    }

    fn tspline_merge(&self, ts: &TSplineDef, squares: &[(usize, [f64; 2])]) -> std::result::Result<TSplineDef, TSplineError> {
        spline(ts)?.merge_squares_in(squares).map(|t| plain(&t)).map_err(invalid)
    }

    fn tspline_split_in_two(&self, ts: &TSplineDef, squares: &[(usize, [f64; 2])], cut: TRowCut) -> std::result::Result<TSplit, TSplineError> {
        let cut = match cut {
            TRowCut::Lengthwise => RowCut::Lengthwise,
            TRowCut::Crosswise => RowCut::Crosswise,
        };
        let (split, report) = spline(ts)?.split_squares_in_two(squares, cut).map_err(invalid)?;
        Ok(TSplit { cage: plain(&split), round_star: report.round_star, closed: report.closed.iter().map(added).collect() })
    }

    fn tspline_merge_ruled(
        &self,
        ts: &TSplineDef,
        squares: &[(usize, [f64; 2])],
        sides: &[(usize, TSide, Continuity)],
    ) -> std::result::Result<TRuled, TSplineError> {
        let (ruled, report) = spline(ts)?.merge_squares_ruled(squares, &sides_of(sides)?).map_err(invalid)?;
        Ok(TRuled { cage: plain(&ruled), closed: report.closed.iter().map(added).collect(), round_star: report.round_star })
    }

    fn tspline_attach_rule(&self, ts: &TSplineDef, sides: &[(usize, TSide, Continuity)]) -> std::result::Result<TRuled, TSplineError> {
        let sides = sides_of(sides)?;
        // On a cage of one chart (every side chart 0's) this is the one-chart rule, which closes
        // the cage itself and splits no ring; on an atlas the closure's ring splits give `round_star`. A
        // run that would need the cage refined across its joins is refused by solidcore, naming it.
        let (ruled, report) = spline(ts)?.attach_rule_report(&sides).map_err(invalid)?;
        Ok(TRuled { cage: plain(&ruled), closed: report.closed.iter().map(added).collect(), round_star: report.round_star })
    }

    fn tspline_locked(&self, ts: &TSplineDef, sides: &[(usize, TSide, Continuity)]) -> std::result::Result<Vec<bool>, TSplineError> {
        let sides = sides_of(sides)?;
        // A side that names no side of the sheet, or a chart the cage lacks, is refused, not skipped.
        spline(ts)?.try_locked_on(&sides).map_err(invalid)
    }

    fn tspline_attached_sheet(&self, ts: &TSplineDef, ties: &[TTie<'_, Body>]) -> Result<TAttached<Body>> {
        let spline = spline(ts).map_err(|e| KernelError::Invalid(format!("T-spline: {e}")))?;
        if ties.is_empty() {
            // Nothing attached: the sheet as `tspline_sheet` builds it, the cage as it is. An atlas
            // is its own one-tensor form, so its faces are `sheet_faces`' (one tensor per chart,
            // and the star faces).
            let form = crate::tspline_sheet(&spline.as_one_tensor())?;
            let locked = vec![false; spline.points().len()];
            let cage = plain(&spline);
            return Ok(TAttached { form, banded: cage.clone(), cage, locked, seams: Vec::new(), flips: Vec::new() });
        }
        let mut ops_ties: Vec<(usize, Tied<'_>)> = Vec::with_capacity(ties.len());
        let mut orders: Vec<EdgeOrders> = Vec::with_capacity(ties.len());
        let mut bands: Vec<Band> = Vec::with_capacity(ties.len());
        for tie in ties {
            let derivatives = derivatives_of(tie.order)?;
            let (tied, own) = match &tie.chain {
                TChain::Edges { target, edges, pins, orders: own_orders } => {
                    let target: &Body = target;
                    target.require_brep("attaching a T-spline side")?;
                    let (chain, picked) = crate::bridge::chain_picked(target, edges)?;
                    let pins = pins.iter().filter_map(|&p| pin(target, &chain, p).transpose()).collect::<Result<Vec<_>>>()?;
                    let own = edge_orders(&chain, &picked, own_orders)?;
                    (Tied::Edges(Tie { side: side(tie.side), order: derivatives, target: target.record(), chain, pins }), own)
                }
                // A curve has no faces beside it: solidcore refuses an order above G0, naming the side.
                TChain::Curves(curves) => (Tied::Curves(curve_tie(side(tie.side), derivatives, curves)?), Vec::new()),
            };
            bands.push(match tie.band {
                TBand::Spread => Band::Spread,
                TBand::Thin(f) => Band::Thin(f),
            });
            ops_ties.push((tie.chart, tied));
            orders.push(own);
        }
        // With no edge of its own order, no list at all: every side is then built as before
        // per-edge orders, call for call.
        if orders.iter().all(Vec::is_empty) {
            orders.clear();
        }
        // A refusal of the cage or of a side keeps solidcore's words (on a cage of several charts
        // `Declined`, naming the chart), which `ops_failure` passes on.
        let sheet = attach::attached_sheet_banded(&spline, &ops_ties, &[], &orders, &bands)
            .map_err(|e| crate::body::ops_failure("attaching a T-spline's sides", e))?;
        attached(sheet)
    }

    fn tspline_sheet(&self, ts: &TSplineDef, one_face: bool) -> Result<Body> {
        self.tspline_sheet_noted(ts, one_face).map(|(form, _)| form)
    }

    fn tspline_sheet_noted(&self, ts: &TSplineDef, one_face: bool) -> Result<(Body, Vec<String>)> {
        let spline = spline(ts).map_err(|e| KernelError::Invalid(format!("T-spline: {e}")))?;
        let form = if one_face { crate::tspline_sheet(&spline.as_one_tensor())? } else { crate::tspline_sheet(&spline)? };
        Ok((form, spline.star_notes()))
    }

    fn tspline_fill(&self, fill: &TFill<'_, Body>) -> Result<TFilled<Body>> {
        let target: &Body = fill.target;
        let picks = rim_picks(fill)?;
        let rim = picks.rim(fill);
        // A saved fill: the start on its own grid (which may be split, merged or refined since the
        // layout made it), each free point the start plus its offset, every other point as saved;
        // ops refits the locked rows. A new fill is the layout's own start.
        let mut known: Option<(Vec<Vec3>, Vec<Role>)> = None;
        let shaped = match fill.saved {
            None => None,
            Some(saved) => {
                let given = spline(saved.cage).map_err(|e| KernelError::Invalid(format!("the saved fill's cage: {e}")))?;
                let (start, roles) = start_on(&rim, &given)?;
                let free_count = roles.iter().filter(|r| **r == Role::Free).count();
                if saved.offsets.len() != free_count || saved.offsets.iter().any(|o| !o.is_finite()) {
                    return Err(KernelError::Invalid(format!(
                        "the saved fill is malformed: it has {} offsets for the {free_count} free points of its start",
                        saved.offsets.len()
                    )));
                }
                let mut def = saved.cage.clone();
                def.points = fill_start::rebuilt(&start, saved.offsets, &roles).map_err(fill_defect)?;
                known = Some((start, roles));
                Some(spline(&def).map_err(fill_defect)?)
            }
        };
        let FillBody { filled, join: joined, body, history, closed, pieces, .. } =
            fill_ops::fill_on(&rim, fill.join, shaped.as_ref()).map_err(fill_err)?;
        let sheet = &filled.sheet;
        let absolute = sheet.cage.points();
        // The start of the cage as built: the given one's, or the new cage's own.
        let (start, roles) = match known.filter(|(start, _)| start.len() == absolute.len()) {
            Some(known) => known,
            None => start_on(&rim, &sheet.cage)?,
        };
        if sheet.locked.len() != absolute.len() || start.len() != absolute.len() {
            return Err(fill_defect("the fitted cage and its start have different grids"));
        }
        let free: Vec<bool> = roles.iter().map(|r| *r == Role::Free).collect();
        // Taken from the cage as built, so they always match `free`: a saved fill's are its saved
        // offsets to rounding, a new fill's zero to rounding.
        let offsets = fill_start::offsets(&start, &absolute, &roles).map_err(fill_defect)?;
        Ok(TFilled {
            form: fill_form(&body, history, joined, target)?,
            joined,
            closed,
            cage: plain(&sheet.cage),
            start,
            free,
            offsets,
            locked: sheet.locked.clone(),
            seams: sheet.seams.iter().cloned().map(seam).collect(),
            turned_over: sheet.turned_over.map(|p| Vec3::new(p[0], p[1], p[2])),
            pieces,
            layout: fill_layout(&filled.start, &filled.start.links, sheet),
        })
    }

    fn tspline_fill_rebase(&self, fill: &TFill<'_, Body>, cage: &TSplineDef) -> Result<TFillRebased> {
        let picks = rim_picks(fill)?;
        let rim = picks.rim(fill);
        // The edited cage is closed under its sides' rule at their orders first, as an attachment
        // closes its cage, then the start is solved on it.
        let edited = spline(cage).map_err(|e| KernelError::Invalid(format!("T-spline: {e}")))?;
        let (ruled, report) = fill_ops::fill_ruled_on(&rim, &edited).map_err(fill_err)?;
        let (start, roles) = start_on(&rim, &ruled)?;
        let absolute = ruled.points();
        let offsets = fill_start::offsets(&start, &absolute, &roles).map_err(fill_defect)?;
        Ok(TFillRebased {
            cage: plain(&ruled),
            free: roles.iter().map(|r| *r == Role::Free).collect(),
            start,
            offsets,
            closed: report.closed.iter().map(added).collect(),
            round_star: report.round_star,
        })
    }

    fn tspline_replace(&self, replace: &TReplace<'_, Body>) -> Result<TReplaced<Body>> {
        let target: &Body = replace.target;
        let picks = face_picks(replace)?;
        let rf = picks.face(replace);
        // A saved replacement: the start and fit on its own grid, each free point the start plus
        // its offset, every other point and every weight as saved; ops refits the locked rows and
        // sews it, with no fit of its own. A new one is fitted on the layout's own cage.
        let mut known: Option<(Vec<Vec3>, Vec<Role>)> = None;
        let shaped = match replace.saved {
            None => None,
            Some(saved) => {
                let given = spline(saved.cage).map_err(|e| KernelError::Invalid(format!("the saved replacement's cage: {e}")))?;
                let (start, roles) = start_by(&given, |unit| fill_ops::replace_start_on(&rf, unit))?;
                let free_count = roles.iter().filter(|r| **r == Role::Free).count();
                if saved.offsets.len() != free_count || saved.offsets.iter().any(|o| !o.is_finite()) {
                    return Err(KernelError::Invalid(format!(
                        "the saved fill is malformed: it has {} offsets for the {free_count} free points of its start",
                        saved.offsets.len()
                    )));
                }
                let mut def = saved.cage.clone();
                def.points = fill_start::rebuilt(&start, saved.offsets, &roles).map_err(fill_defect)?;
                known = Some((start, roles));
                Some(spline(&def).map_err(fill_defect)?)
            }
        };
        let ReplaceBody { fill, fit, .. } = fill_ops::replace_on(&rf, shaped.as_ref()).map_err(fill_err)?;
        let FillBody { filled, join: joined, body, history, closed, pieces, .. } = fill;
        let sheet = &filled.sheet;
        let absolute = sheet.cage.points();
        let (start, roles) = match known.filter(|(start, _)| start.len() == absolute.len()) {
            Some(known) => known,
            None => start_by(&sheet.cage, |unit| fill_ops::replace_start_on(&rf, unit))?,
        };
        if sheet.locked.len() != absolute.len() || start.len() != absolute.len() {
            return Err(fill_defect("the fitted cage and its start have different grids"));
        }
        let offsets = fill_start::offsets(&start, &absolute, &roles).map_err(fill_defect)?;
        Ok(TReplaced {
            filled: TFilled {
                form: fill_form(&body, history, joined, target)?,
                joined,
                closed,
                cage: plain(&sheet.cage),
                free: roles.iter().map(|r| *r == Role::Free).collect(),
                start,
                offsets,
                locked: sheet.locked.clone(),
                seams: sheet.seams.iter().cloned().map(seam).collect(),
                turned_over: sheet.turned_over.map(|p| Vec3::new(p[0], p[1], p[2])),
                pieces,
                layout: fill_layout(&filled.start, &filled.start.links, sheet),
            },
            fit: TReplaceFit { worst: fit.worst, mean: fit.mean, stations: fit.stations, left_out: fit.left_out },
        })
    }

    fn tspline_replace_rebase(&self, replace: &TReplace<'_, Body>, cage: &TSplineDef) -> Result<TFillRebased> {
        let picks = face_picks(replace)?;
        let rf = picks.face(replace);
        // The edited cage is closed under its sides' rule at their orders first, as an attachment
        // closes its cage, then the start and fit are solved on it.
        let edited = spline(cage).map_err(|e| KernelError::Invalid(format!("T-spline: {e}")))?;
        let (ruled, report) = fill_ops::replace_ruled_on(&rf, &edited).map_err(fill_err)?;
        let (start, roles) = start_by(&ruled, |unit| fill_ops::replace_start_on(&rf, unit))?;
        let absolute = ruled.points();
        let offsets = fill_start::offsets(&start, &absolute, &roles).map_err(fill_defect)?;
        Ok(TFillRebased {
            cage: plain(&ruled),
            free: roles.iter().map(|r| *r == Role::Free).collect(),
            start,
            offsets,
            closed: report.closed.iter().map(added).collect(),
            round_star: report.round_star,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The plain form round-trips: a T-spline written out and read back is the same T-spline, so
    /// every call through the interface sees what solidcore's own calls see.
    #[test]
    fn a_tspline_round_trips_through_its_plain_form() {
        let flat = TSpline::flat_cage([100.0, 60.0], [4, 4], 3).unwrap();
        let split = flat.split_squares(&[[1.5, 1.5]]).unwrap();
        for ts in [&flat, &split] {
            let def = plain(ts);
            let back = spline(&def).unwrap();
            assert_eq!(plain(&back), def);
            assert_eq!(back.cage_lines(), ts.cage_lines());
            assert_eq!(back.frame_vertices(), ts.frame_vertices());
        }
        let made = Solidcore.tspline_split(&plain(&flat), &[(0, [1.5, 1.5])]).unwrap();
        assert_eq!(made.cage, plain(&split));
        assert!(made.round_star.is_empty() && made.closed.is_empty(), "a plain split splits no ring and closes nothing");
        let quarters = [[1.25, 1.25], [1.75, 1.25], [1.25, 1.75], [1.75, 1.75]].map(|q| (0, q));
        let merged = Solidcore.tspline_merge(&plain(&split), &quarters).unwrap();
        assert_eq!(merged, plain(&flat));
        assert!(plain(&flat).charts.is_empty() && plain(&flat).joins.is_empty(), "one chart has no charts or joins");
        assert!(matches!(Solidcore.tspline_split(&plain(&flat), &[(1, [1.5, 1.5])]), Err(TSplineError::Invalid(_))), "no chart 1");
        let squares = Solidcore.tspline_cage_squares(&plain(&split)).unwrap();
        assert!(squares.iter().all(|q| q.chart == 0 && q.star.is_none()));
    }

    /// The uncut cubic cage over grid lines −1…7 each way (unit knots), its points `(10 s, 10 t, z)`
    /// with an uneven `z`, and the same cage cut along the full column s = 3 into two charts joined
    /// there: chart 0 is lines −1…3 along s, chart 1 lines 3…7
    /// with its rows carried from chart 0 (`None` but its first), and the 9 points on the join
    /// listed once, so both list the 81 points of the grid.
    fn uncut_and_cut() -> (TSplineDef, TSplineDef) {
        let lines = |a: i32, b: i32| (a..=b).map(f64::from).collect::<Vec<_>>();
        let tensor = |ns: usize, nt: usize| {
            let columns = (0..ns).map(|i| TRun::Column { i, j0: 0, j1: nt - 1 });
            columns.chain((0..nt).map(|j| TRun::Row { j, i0: 0, i1: ns - 1 })).collect::<Vec<_>>()
        };
        let at = |s: f64, t: f64| Vec3::new(10.0 * s, 10.0 * t, 3.0 * (((s + 2.0) * 7.0 + (t + 2.0) * 3.0) % 5.0));
        let grid = lines(-1, 7);
        let uncut_points: Vec<Vec3> = grid.iter().flat_map(|&t| grid.iter().map(move |&s| at(s, t))).collect();
        let uncut = TSplineDef {
            degree: [3, 3],
            s: grid.clone(),
            t: grid.clone(),
            runs: tensor(9, 9),
            weights: vec![1.0; uncut_points.len()],
            points: uncut_points,
            charts: Vec::new(),
            joins: Vec::new(),
        };
        // Chart 0's vertices row by row, then chart 1's not on the join.
        let (left, right) = (lines(-1, 3), lines(4, 7));
        let points: Vec<Vec3> = grid
            .iter()
            .flat_map(|&t| left.iter().map(move |&s| at(s, t)))
            .chain(grid.iter().flat_map(|&t| right.iter().map(move |&s| at(s, t))))
            .collect();
        let cut = TSplineDef {
            degree: [3, 3],
            s: left,
            t: grid.clone(),
            runs: tensor(5, 9),
            weights: vec![1.0; points.len()],
            points,
            charts: vec![TChart {
                s: lines(3, 7).into_iter().map(Some).collect(),
                t: std::iter::once(Some(-1.0)).chain(std::iter::repeat_n(None, 8)).collect(),
                runs: tensor(5, 9),
            }],
            joins: vec![TJoin { a: (0, TSide::S1), b: (1, TSide::S0) }],
        };
        (uncut, cut)
    }

    /// A cage of two charts through the interface: its plain form round-trips, derived
    /// knots `None`; its squares name their charts; its sheet is one face per chart, passes the
    /// B-rep check, and is the uncut sheet's surface at sampled points. A split in chart 1 and the
    /// merge of its quarters give the cage back; hostile charts are refused.
    #[test]
    fn a_cage_of_two_charts_round_trips_and_is_the_uncut_sheet() {
        use solidcore_ops::eval_surface::ExactSurface;
        let (uncut, cut) = uncut_and_cut();
        assert_eq!(Solidcore.tspline_check(&cut).unwrap(), cut, "the plain form of an atlas round-trips");
        assert_eq!(plain(&spline(&cut).unwrap()), cut);
        let squares = Solidcore.tspline_cage_squares(&cut).unwrap();
        assert_eq!(squares.len(), 36, "6 × 6 squares in all");
        assert_eq!(squares.iter().filter(|q| q.chart == 1).count(), 18, "half of them in chart 1");
        assert!(squares.iter().all(|q| q.star.is_none() && (q.chart == 1) == (q.at[0] > 3.0)), "{squares:?}");

        let split = Solidcore.tspline_split(&cut, &[(1, [4.5, 1.5])]).unwrap().cage;
        assert_eq!(split.points.len(), cut.points.len() + 5, "a cross inside chart 1");
        let quarters = [[4.25, 1.25], [4.75, 1.25], [4.25, 1.75], [4.75, 1.75]].map(|q| (1, q));
        assert_eq!(Solidcore.tspline_merge(&split, &quarters).unwrap(), cut, "the merge gives the cage back");
        for bad in [(2, [4.5, 1.5]), (usize::MAX, [4.5, 1.5])] {
            assert!(matches!(Solidcore.tspline_split(&cut, &[bad]), Err(TSplineError::Invalid(_))), "{bad:?}");
        }
        assert!(Solidcore.tspline_merge(&cut, &[(0, [2.5, 1.5]), (1, [3.5, 1.5])]).is_err(), "squares on both sides of the join");
        let mut hostile = cut.clone();
        hostile.joins.push(TJoin { a: (0, TSide::S1), b: (1, TSide::S0) });
        assert!(matches!(Solidcore.tspline_check(&hostile), Err(TSplineError::Invalid(_))), "a side joined twice");
        hostile.joins = vec![TJoin { a: (0, TSide::S1), b: (9, TSide::S0) }];
        assert!(Solidcore.tspline_check(&hostile).is_err(), "a join to a chart the cage lacks");

        let one = Solidcore.tspline_sheet(&uncut, true).unwrap();
        let two = Solidcore.tspline_sheet(&cut, true).unwrap();
        assert_eq!(two.face_count(), 2, "one tensor face per chart");
        assert!(two.is_surface() && two.shell_count() == 1);
        let native = solidcraft_smlib::Brep::from_record(two.record(), true).unwrap();
        assert!(native.check(solidcraft_smlib::CheckLevel::All).unwrap().is_valid(), "the sheet of two charts fails the B-rep check");
        let surfaces = |b: &Body| -> Vec<(ExactSurface, [[f64; 2]; 2])> {
            b.record().faces.iter().map(|f| (ExactSurface::new(f.parameters()).unwrap(), f.domain)).collect()
        };
        let (whole, halves) = (surfaces(&one), surfaces(&two));
        assert_eq!(whole.len(), 1);
        let (before, domain) = &whole[0];
        assert_eq!(*domain, [[0.0, 6.0], [0.0, 6.0]]);
        // Both sheets are the cage's one surface cut by knot insertion (each chart's face from its
        // extended chart, which here is the uncut grid line for line, cut to the chart's domain):
        // each coefficient a convex combination of the cage's points through at most one insertion
        // per line each way, each with two factors in [0, 1] and at most 8 roundings, and each point
        // evaluated by a convex scheme of at most 64 more. So each face point is within γ_K M of the
        // exact surface, M the largest coordinate of the points and K = 8(ns + nt) + 64 for the
        // uncut grid's 9 + 9 lines; the two within twice that, and √3 < 2 makes it a length.
        let size = uncut.points.iter().fold(0.0f64, |m, p| m.max(p.x.abs()).max(p.y.abs()).max(p.z.abs()));
        let k = (8 * (uncut.s.len() + uncut.t.len()) + 64) as f64;
        let unit = f64::EPSILON / 2.0;
        let floor = 4.0 * (k * unit / (1.0 - k * unit)) * size;
        for i in 0..=12 {
            for j in 0..=12 {
                let uv = [6.0 * f64::from(i) / 12.0, 6.0 * f64::from(j) / 12.0];
                let inside = |d: &[[f64; 2]; 2]| (d[0][0]..=d[0][1]).contains(&uv[0]) && (d[1][0]..=d[1][1]).contains(&uv[1]);
                let (after, _) = halves.iter().find(|(_, d)| inside(d)).expect("a chart's face holds every point of the domain");
                let (p, q) = (before.point(uv).unwrap(), after.point(uv).unwrap());
                let (dx, dy, dz) = (p.x - q.x, p.y - q.y, p.z - q.z);
                let d = (dx * dx + dy * dy + dz * dz).sqrt();
                assert!(d <= floor, "the cut sheet is {d} from the uncut one at {uv:?} (floor {floor})");
            }
        }
    }

    /// A pentagon start through the interface: five kites round
    /// one star point, so chart 0 and four more, each kite joined to the next. Its plain form
    /// round-trips; it has one star point of valence 5 at the origin, with no note (its ring is the
    /// flat polygon's, not degenerate), the squares at it name it, and the sheet has ten sides,
    /// each kite's two outer ones with `spans + 1` cage points. Its sheet is three faces per kite
    /// (two core rectangles and the star face on its own `[0, 9]²`, whose corner keys past the
    /// point count are no cage points), one shell passing the B-rep check. A cage of one chart
    /// has no star point, and the starts the kernel refuses are refused through the interface.
    #[test]
    fn a_pentagon_start_builds_its_sheet_and_round_trips() {
        let def = Solidcore.tspline_polygon_cage(5, [40.0, 30.0], 3, 3).unwrap();
        assert_eq!((def.charts.len(), def.joins.len()), (4, 5), "five kites, joined round the star point");
        assert_eq!(Solidcore.tspline_check(&def).unwrap(), def, "the plain form of a pentagon round-trips");
        assert_eq!(plain(&spline(&def).unwrap()), def);

        let stars = Solidcore.tspline_stars(&def).unwrap();
        assert_eq!(stars.len(), 1, "{stars:?}");
        assert_eq!((stars[0].valence, stars[0].note.as_deref()), (5, None));
        assert_eq!(def.points[stars[0].point], Vec3::ZERO, "the star point is the polygon's middle");
        let squares = Solidcore.tspline_cage_squares(&def).unwrap();
        assert!(squares.iter().any(|q| q.star == Some(stars[0].point)), "the squares round it name it");
        let sides = Solidcore.tspline_sides(&def).unwrap();
        assert_eq!(sides.len(), 10, "two sheet sides per kite: {sides:?}");
        assert!(sides.iter().all(|s| s.points.len() == 4 && matches!(s.side, TSide::S1 | TSide::T1)), "{sides:?}");
        // Each side of the pentagon is two chart sides joined at a spoke's end: five runs, each
        // named by one of its two parts, and each part's run is the run's own name.
        let mut runs: Vec<(usize, TSide)> = sides.iter().filter_map(|s| s.run).collect();
        assert_eq!(runs.len(), 10, "every side of a pentagon attaches: {sides:?}");
        runs.sort();
        runs.dedup();
        assert_eq!(runs.len(), 5, "five sides of the sheet: {runs:?}");
        for s in &sides {
            assert_eq!(s.run, Some(Solidcore.tspline_sheet_run(&def, s.chart, s.side).unwrap()), "{s:?}");
        }
        assert!(Solidcore.tspline_sheet_run(&def, 0, TSide::S0).is_err(), "a joined side is no side of the sheet");
        assert!(Solidcore.tspline_sheet_run(&def, 5, TSide::S1).is_err(), "no chart 5");

        let net = Solidcore.tspline_net(&def).unwrap();
        assert_eq!(net.lines, Solidcore.tspline_cage_lines(&def).unwrap());
        assert_eq!(net.squares, squares);
        assert_eq!(net.frame, Solidcore.tspline_frame_vertices(&def).unwrap());
        assert_eq!((net.stars, net.sides), (stars.clone(), sides.clone()), "the net from one build is the calls' own");

        let (body, notes) = Solidcore.tspline_sheet_noted(&def, true).unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(body.record(), Solidcore.tspline_sheet(&def, true).unwrap().record());
        assert_eq!(body.face_count(), 3 * 5, "two core rectangles and a star face per kite");
        assert!(body.is_surface() && body.shell_count() == 1);
        let native = solidcraft_smlib::Brep::from_record(body.record(), true).unwrap();
        assert!(native.check(solidcraft_smlib::CheckLevel::All).unwrap().is_valid(), "the pentagon's sheet fails the B-rep check");

        let flat = Solidcore.tspline_flat_cage([10.0, 10.0], [2, 3], 3).unwrap();
        assert!(Solidcore.tspline_stars(&flat).unwrap().is_empty());
        assert_eq!(Solidcore.tspline_sides(&flat).unwrap().len(), 4);
        for (n, size, spans, degree) in [
            (2, [40.0, 30.0], 3, 3),
            (solidcraft_kernel_api::tspline::MAX_VALENCE + 1, [40.0, 30.0], 3, 3),
            (5, [f64::NAN, 30.0], 3, 3),
            (5, [40.0, 30.0], 1, 3),
            (5, [40.0, 30.0], 3, 2),
            (8, [40.0, 30.0], 50, 3),
        ] {
            assert!(Solidcore.tspline_polygon_cage(n, size, spans, degree).is_err(), "{n} {size:?} {spans} {degree}");
        }
    }

    /// The sheet through the interface is the sheet solidcore makes of the same T-spline.
    #[test]
    fn the_sheet_is_solidcores_own() {
        let flat = TSpline::flat_cage([100.0, 60.0], [4, 4], 3).unwrap();
        let split = flat.split_squares(&[[1.5, 1.5]]).unwrap();
        let def = plain(&split);
        let one = Solidcore.tspline_sheet(&def, true).unwrap();
        assert_eq!(one.record(), crate::tspline_sheet(&split.as_one_tensor()).unwrap().record());
        let faces = Solidcore.tspline_sheet(&def, false).unwrap();
        assert_eq!(faces.record(), crate::tspline_sheet(&split).unwrap().record());
        let mut bad = def;
        bad.weights[0] = -1.0;
        assert!(matches!(Solidcore.tspline_check(&bad), Err(TSplineError::Invalid(_))));
    }

    /// The attachment rule through the interface: its result round-trips through the plain form,
    /// and its sheet is the same surface as the closed cage's (the closure to analysis-suitability,
    /// then knot insertion only), point for point on a grid of the one-face sheet. Its locked flags
    /// are one per point, and G3 is refused.
    #[test]
    fn the_attach_rule_keeps_the_sheet() {
        use solidcore_ops::eval_surface::ExactSurface;
        let flat = TSpline::flat_cage([100.0, 60.0], [4, 4], 3).unwrap();
        // A split square at a corner puts T-junctions next to both attached sides.
        let mut def = plain(&flat.split_squares(&[[0.5, 0.5]]).unwrap());
        for (k, p) in def.points.iter_mut().enumerate() {
            p.z = 3.0 * ((k * 7) % 5) as f64;
        }
        let sides = [(0, TSide::T0, Continuity::G2), (0, TSide::S0, Continuity::G1)];
        let ruled = Solidcore.tspline_attach_rule(&def, &sides).unwrap();
        assert!(!ruled.closed.is_empty() && ruled.closed.iter().all(|l| l.chart == 0), "the split cage is closed first, and says so");
        let ruled = ruled.cage;
        assert_eq!(plain(&spline(&ruled).unwrap()), ruled);
        let locked = Solidcore.tspline_locked(&ruled, &sides).unwrap();
        assert_eq!(locked.len(), ruled.points.len());
        assert!(locked.iter().any(|l| *l) && !locked.iter().all(|l| *l));
        let face = |d: &TSplineDef| {
            let body = Solidcore.tspline_sheet(d, true).unwrap();
            let f = body.record().faces[0].clone();
            (ExactSurface::new(f.parameters()).unwrap(), f.domain)
        };
        // The split leaves the cage short of analysis-suitability, so the rule closes it first,
        // placing the closure's points by the split rule: the sheet the
        // rule's knot insertion keeps is the closed cage's.
        let closed = plain(&spline(&def).unwrap().closed_to_suitable().unwrap().0);
        let ((before, domain), (after, other)) = (face(&closed), face(&ruled));
        assert_eq!(domain, other);
        // Both faces are the closed cage's surface cut by knot insertion (the rule's refinement, then
        // each sheet's one-tensor form): each coefficient a convex combination of the cage's points,
        // reached through at most one insertion per line each way, each insertion's two factors in
        // [0, 1] with at most 8 roundings, and each point evaluated by a convex scheme of at most 64
        // more. So each face point is within γ_K M of the exact surface, M the largest coordinate of
        // the points and K = 8(ns + nt) + 64; the two within twice that, and √3 < 2 makes it a length.
        let size = ruled.points.iter().chain(&closed.points).fold(0.0f64, |m, p| m.max(p.x.abs()).max(p.y.abs()).max(p.z.abs()));
        let k = (8 * (ruled.s.len() + ruled.t.len()) + 64) as f64;
        let unit = f64::EPSILON / 2.0;
        let floor = 4.0 * (k * unit / (1.0 - k * unit)) * size;
        let [[s0, s1], [t0, t1]] = domain;
        for i in 0..=8 {
            for j in 0..=8 {
                let uv = [s0 + (s1 - s0) * i as f64 / 8.0, t0 + (t1 - t0) * j as f64 / 8.0];
                let (p, q) = (before.point(uv).unwrap(), after.point(uv).unwrap());
                let (dx, dy, dz) = (p.x - q.x, p.y - q.y, p.z - q.z);
                let d = (dx * dx + dy * dy + dz * dz).sqrt();
                assert!(d <= floor, "the rule moved the sheet by {d} at {uv:?} (floor {floor})");
            }
        }
        assert!(matches!(Solidcore.tspline_attach_rule(&def, &[(0, TSide::T0, Continuity::G3)]), Err(TSplineError::Invalid(_))));
        // A cage of one chart has no chart 1, and each of its sides is its own side of the sheet.
        assert!(matches!(Solidcore.tspline_attach_rule(&def, &[(1, TSide::T0, Continuity::G1)]), Err(TSplineError::Invalid(_))));
        for s in [TSide::S0, TSide::S1, TSide::T0, TSide::T1] {
            assert_eq!(Solidcore.tspline_sheet_run(&def, 0, s).unwrap(), (0, s));
        }
        assert!(Solidcore.tspline_sheet_run(&def, 1, TSide::T0).is_err(), "no chart 1");
        let sides = Solidcore.tspline_sides(&def).unwrap();
        assert!(sides.iter().all(|q| q.run == Some((0, q.side))), "{sides:?}");
    }

    /// The box [0, 10] x [-10, 0] x [-10, 0]: its top face at z = 0, its front face at y = 0, so
    /// its top front edge runs from (0, 0, 0) to (10, 0, 0).
    fn block() -> Body {
        crate::box_solid(Vec3::new(0.0, -10.0, -10.0), Vec3::new(10.0, 0.0, 0.0)).unwrap()
    }

    /// A flat 4 x 4 cubic cage beyond the box's top front edge (y >= 0), its side T0 a little off
    /// the edge: moved 0.25 along it, 0.2 away from it and 0.1 up.
    fn cage_off_the_edge() -> TSplineDef {
        let mut def = Solidcore.tspline_flat_cage([10.0, 5.0], [4, 4], 3).unwrap();
        for p in &mut def.points {
            *p += Vec3::new(0.25, 0.2, 0.1);
        }
        def
    }

    /// The distance between `a` and `b`.
    fn apart(a: Vec3, b: Vec3) -> f64 {
        let d = a - b;
        (d.x * d.x + d.y * d.y + d.z * d.z).sqrt()
    }

    /// Side T0 tied to the box's top front edge at G1, with `pins`.
    fn tie_top_front<'a>(target: &'a Body, pins: Vec<(Vec3, Vec3)>) -> TTie<'a, Body> {
        TTie {
            side: TSide::T0,
            chart: 0,
            order: Continuity::G1,
            chain: TChain::Edges { target, edges: vec![Vec3::new(5.0, 0.0, 0.0)], pins, orders: Vec::new() },
            band: TBand::Spread,
        }
    }

    /// Side T0 attached at G1 to a box's top front edge through the interface: the sheet is a
    /// valid body of the core and its strip, met exactly, with one flip (the edge has two faces)
    /// chosen automatically. A pin naming the other face flips it; a pin on an edge off the chain
    /// (one left from an earlier chain) is skipped, the result the same as with no pin.
    #[test]
    fn a_side_attached_to_a_box_edge_at_g1_is_exact_and_its_flip_pins() {
        let target = block();
        let def = cage_off_the_edge();
        let out = Solidcore.tspline_attached_sheet(&def, &[tie_top_front(&target, Vec::new())]).unwrap();

        let body = &out.form;
        assert!(body.is_surface());
        assert_eq!(body.shell_count(), 1);
        assert!(body.face_count() > 1, "the core and a strip along T0, got {} faces", body.face_count());
        let native = solidcraft_smlib::Brep::from_record(body.record(), true).unwrap();
        assert!(native.check(solidcraft_smlib::CheckLevel::All).unwrap().is_valid(), "the attached sheet fails the B-rep check");
        assert_eq!(out.locked.len(), out.cage.points.len());

        // A plane's field is exact: the strip's edge row is the edge's own line and its next row
        // lies in the top face's plane, so the gap (mm, on a 10 mm box) and the angle (radians)
        // are floating rounding, some 1e-15 of the size; 1e-9 leaves room for the measuring query.
        assert_eq!(out.seams.len(), 1);
        let seam = &out.seams[0];
        assert_eq!((seam.chart, seam.side), (0, TSide::T0));
        assert!(seam.exact, "a plane's field is exact");
        assert!(seam.gap < 1e-9, "gap {}", seam.gap);
        assert!(seam.angle < 1e-9, "angle {}", seam.angle);

        // The sheet runs on from the edge in +y: it continues the top face (the face whose way in,
        // -y, is farthest from the sheet's own), not the front face.
        assert_eq!(out.flips.len(), 1, "one edge with two faces at G1");
        let flip = out.flips[0].clone();
        assert_eq!((flip.chart, flip.side), (0, TSide::T0));
        assert!(!flip.pinned);
        assert!(flip.faces[0].z.abs() < 1e-9 && flip.faces[0].y < 0.0, "continues the top face: {:?}", flip.faces);
        assert!(flip.faces[1].y.abs() < 1e-9 && flip.faces[1].z < 0.0, "the other is the front face: {:?}", flip.faces);

        // A pin naming the other face flips the choice.
        let pinned = Solidcore.tspline_attached_sheet(&def, &[tie_top_front(&target, vec![(flip.at, flip.faces[1])])]).unwrap();
        assert_eq!(pinned.flips.len(), 1);
        assert!(pinned.flips[0].pinned);
        assert!(apart(pinned.flips[0].faces[0], flip.faces[1]) < 1e-9, "pinned to the front face: {:?}", pinned.flips[0].faces);
        assert!(apart(pinned.flips[0].faces[1], flip.faces[0]) < 1e-9, "the top face is now the other: {:?}", pinned.flips[0].faces);

        // A pin on the box's top back edge, not on the chain, no longer applies.
        let stale = Solidcore.tspline_attached_sheet(&def, &[tie_top_front(&target, vec![(Vec3::new(5.0, -10.0, 0.0), flip.faces[1])])]).unwrap();
        assert_eq!(stale.flips, out.flips);
        assert_eq!(stale.seams, out.seams);
        assert_eq!(stale.cage, out.cage);
        assert_eq!(stale.locked, out.locked);
        assert_eq!(stale.form.record(), out.form.record());
    }

    /// A pentagon start's bottom side (through the interface), the side
    /// from kite 1's far corner to kite 2's: kite 1's `T1` from the spoke's end to vertex 2, and
    /// kite 2's `S1` on from it, one side of the sheet named `(1, T1)`. Attached at G1 to the top
    /// front edge of a box under it, the sheet is one shell of faces joined edge to edge that passes
    /// the B-rep check, met exactly (a plane's field), and the seam and the flip are named by the
    /// run. Tied by the other part, `(2, S1)`, everything is the same; the rule and the locked
    /// points name the run either way. Tied by both parts, the side is tied twice, refused.
    #[test]
    fn a_pentagons_side_attached_at_g1_to_a_box_edge_builds_one_joined_sheet() {
        let def = Solidcore.tspline_polygon_cage(5, [20.0, 20.0], 2, 3).unwrap();
        assert_eq!(Solidcore.tspline_sheet_run(&def, 2, TSide::S1).unwrap(), (1, TSide::T1));
        assert_eq!(Solidcore.tspline_sheet_run(&def, 1, TSide::T1).unwrap(), (1, TSide::T1));
        // The side's ends: each kite's far corner, (spans, spans) in its parameters.
        let cage = spline(&def).unwrap();
        let (a, b) = (cage.eval_in(1, 2.0, 2.0).unwrap(), cage.eval_in(2, 2.0, 2.0).unwrap());
        assert!((a.y - b.y).abs() < 1e-9 && a.x < b.x, "the bottom side runs along x: {a:?} {b:?}");
        // The box [a.x, b.x] × [a.y − 10, a.y] × [−10, 0], outside the polygon: its top front edge
        // is the side, and its top face is in the sheet's plane.
        let block = crate::box_solid(Vec3::new(a.x, a.y - 10.0, -10.0), Vec3::new(b.x, a.y, 0.0)).unwrap();
        let target = &block;
        let middle = Vec3::new((a.x + b.x) / 2.0, a.y, 0.0);
        let tie = move |chart: usize, side: TSide| TTie {
            side,
            chart,
            order: Continuity::G1,
            chain: TChain::Edges { target, edges: vec![middle], pins: Vec::new(), orders: Vec::new() },
            band: TBand::Spread,
        };

        let out = Solidcore.tspline_attached_sheet(&def, &[tie(1, TSide::T1)]).unwrap();
        let body = &out.form;
        assert!(body.is_surface());
        assert_eq!(body.shell_count(), 1, "one sheet, its faces joined edge to edge");
        // Kites 0, 3 and 4 are not attached: each is its domain [0, 2]² less its star square
        // [0, 1]², two core rectangles (an L), so 6. Kites 1 and 2 each hold one part of the run:
        // the band next to it, [1, 2] across, is one strip (the chain is one edge, so no split
        // point cuts it), and the rest less the star square is one core rectangle, so 4. The five
        // star faces make 15; the rule adds no line at 2 spans (the start keeps the band), and the
        // assembly orders faces without merging them.
        assert_eq!(body.face_count(), 15, "the cores, the run's two strips and the star faces");
        let native = solidcraft_smlib::Brep::from_record(body.record(), true).unwrap();
        assert!(native.check(solidcraft_smlib::CheckLevel::All).unwrap().is_valid(), "the attached pentagon fails the B-rep check");
        assert_eq!(out.locked.len(), out.cage.points.len());
        assert!(out.locked.iter().any(|l| *l) && !out.locked.iter().all(|l| *l));
        assert_eq!(out.seams.len(), 1);
        let seam = &out.seams[0];
        assert_eq!((seam.chart, seam.side), (1, TSide::T1), "the seam is named by the run");
        assert_eq!(seam.join_mismatch, 0.0, "the two kites' strips agree at the join to the tolerance");
        // As at a box edge on a cage of one chart: the strip's edge row is the edge's line and its
        // next row lies in the
        // top face's plane, so the gap and the angle are rounding (1e-9 leaves room for the query).
        assert!(seam.exact, "a plane's field is exact");
        assert!(seam.gap < 1e-9 && seam.angle < 1e-9, "gap {} angle {}", seam.gap, seam.angle);
        assert!(out.flips.iter().all(|f| (f.chart, f.side) == (1, TSide::T1)), "{:?}", out.flips);
        assert_eq!(out.flips.len(), 1, "one edge with two faces at G1");

        let other = Solidcore.tspline_attached_sheet(&def, &[tie(2, TSide::S1)]).unwrap();
        assert_eq!(other.form.record(), out.form.record(), "the other part names the same side");
        assert_eq!(
            (other.cage, other.locked, other.seams, other.flips),
            (out.cage.clone(), out.locked.clone(), out.seams.clone(), out.flips.clone())
        );
        assert!(Solidcore.tspline_attached_sheet(&def, &[tie(1, TSide::T1), tie(2, TSide::S1)]).is_err(), "one side tied twice");

        let rule = |chart: usize| Solidcore.tspline_attach_rule(&def, &[(chart, TSide::T1, Continuity::G1)]);
        let ruled = rule(1).unwrap();
        assert_eq!(Solidcore.tspline_attach_rule(&def, &[(2, TSide::S1, Continuity::G1)]).unwrap(), ruled);
        let locked = Solidcore.tspline_locked(&def, &[(1, TSide::T1, Continuity::G1)]).unwrap();
        assert_eq!(locked, Solidcore.tspline_locked(&def, &[(2, TSide::S1, Continuity::G1)]).unwrap());
        assert!(locked.iter().any(|l| *l) && !locked.iter().all(|l| *l));
        assert!(Solidcore.tspline_attach_rule(&def, &[(0, TSide::S0, Continuity::G1)]).is_err(), "a joined side");
        assert!(rule(9).is_err(), "no chart 9");
    }

    /// solidcore's refusal of a side on a cage of several charts (`Declined`, its words naming the
    /// chart) reaches the caller with its words, as a one-chart refusal does.
    #[test]
    fn an_atlas_sides_refusal_keeps_its_words() {
        let words = "chart 1: side T1: its chain of edges is closed; a side has two ends (Fill covers loops)";
        let e =
            crate::body::ops_failure("attaching a T-spline's sides", solidcore_ops::Error::Declined { kind: "tspline_attach", words: words.into() });
        assert!(e.to_string().contains(words), "{e}");
        let pentagon = Solidcore.tspline_polygon_cage(5, [20.0, 20.0], 2, 3).unwrap();
        for bad in [(0, TSide::S0, Continuity::G1), (7, TSide::S1, Continuity::G0)] {
            assert!(matches!(Solidcore.tspline_locked(&pentagon, &[bad]), Err(TSplineError::Invalid(_))), "{bad:?} names no side of the sheet");
        }
        let flat = Solidcore.tspline_flat_cage([10.0, 5.0], [4, 4], 3).unwrap();
        assert!(Solidcore.tspline_locked(&flat, &[(1, TSide::T0, Continuity::G0)]).is_err(), "no chart 1");
    }

    /// An attached sheet keeps its record: its faces, keyed and
    /// assembled by the one assembly, give, tolerance fields aside, the record the rectangle
    /// assembly gave before it (`crate::tspline::before_keys`), its strip's T-points included.
    #[test]
    fn an_attached_sheet_keeps_its_record() {
        use crate::tspline::before_keys::{self, masked};
        let target = block();
        let spline = spline(&cage_off_the_edge()).unwrap();
        let chain = crate::bridge::chain(&target, &[Vec3::new(5.0, 0.0, 0.0)]).unwrap();
        let tie = Tie { side: Side::T0, order: 1, target: target.record(), chain, pins: Vec::new() };
        let sheet = attach::attached_sheet(&spline, &[tie]).unwrap();
        assert!(sheet.faces.len() > 1);
        let pairs: Vec<_> = sheet.faces.iter().map(|f| (f.rect, f.surface.clone())).collect();
        let now = crate::tspline::sheet_body(&sheet.faces).unwrap();
        let before = before_keys::rectangle_sheet(&pairs).unwrap();
        assert_eq!(masked(now.record()), masked(before.record()));
    }

    /// No ties is refused as a bad argument, typed and without a panic: an attached sheet needs a
    /// side to attach (a sheet with none is `tspline_sheet`).
    #[test]
    fn an_attached_sheet_with_no_ties_is_the_plain_sheet() {
        let def = Solidcore.tspline_flat_cage([10.0, 5.0], [4, 4], 3).unwrap();
        let none: [TTie<'_, Body>; 0] = [];
        let made = Solidcore.tspline_attached_sheet(&def, &none).unwrap();
        assert_eq!(made.form.record(), Solidcore.tspline_sheet(&def, true).unwrap().record());
        assert_eq!(made.cage, Solidcore.tspline_check(&def).unwrap());
        assert!(made.locked.iter().all(|l| !l) && made.seams.is_empty() && made.flips.is_empty());
    }
}
