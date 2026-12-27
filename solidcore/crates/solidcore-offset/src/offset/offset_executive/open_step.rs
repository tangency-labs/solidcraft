//! Not upstream (#33621): an inset shell's step up to an open face, cut by the offset of a
//! face that runs on through it.
//!
//! Upstream: none (solidcore-native).
//!
//! **The event.** An open face O on a plane, a neighbour N1 tangent to it along a closed edge
//! T (a round on a cup's rim; the shell steps up from N1's offset to O along T's offset, the
//! step), and a neighbour N2 of N1 that does not touch O (the back wall of a notch through the
//! round). Where the shell moves N1 and N2 in by the wall, N2's offset runs on past N1's
//! offset into the step: the offset edge of N1 and N2 crosses the step's foot (T's offset on
//! N1's offset) twice, and between the crossings it lies on N1's offset run on past T, where
//! N1 has no face. Left so, the cavity under the opening keeps the whole step and the wall
//! beside N2 is thinner than asked there.
//!
//! **What is built.** With P and Q the two crossings and P', Q' their lifts onto O's plane:
//! - N1's offset: the edge with N2 cut at P and Q, its middle dropped, and the step's foot
//!   between them kept the other way round. A face that went round its axis no longer does:
//!   its seam, where it had one, now parts it into two faces on the same surface, which
//!   share the seam as an edge;
//! - the step: its foot and its rim on O cut at P, Q and P', Q', closed by the lines PP'
//!   and QQ' (parted by its seam the same way);
//! - N2's offset: the edge with N1 cut at P and Q, and between them the lines PP', P'Q' and
//!   Q'Q, carried up to the opening;
//! - O's offset: its rim cut at P' and Q' and closed by Q'P'.
//!
//! The merge joins them. Deviations: none (no upstream counterpart).

use super::open_lens::{chain_orientations, ends, outward_plane, Slot};
use super::p1::OffsetExecutive;
use super::p2::OffsetNotifications;
use crate::curve::curve::p8::CurveIntersectOptions;
use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::solution_array::SolutionType;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::edge;
use crate::topology::edgeuse::p2 as eu2;
use crate::topology::{Brep, EdgeId, FaceId};
use solidcore_kernel::sort::SliceSort as _;

const OP: &str = "offset::offset_executive::open_step";

fn missing(why: &'static str) -> SolidError {
    SolidError::invalid_input(OP, why)
}

/// `slot` over `[lo, hi]` of its curve's parameter, its UV curve cut the same way.
fn piece_slot(k: &Kernel, slot: &Slot, lo: f64, hi: f64) -> Result<Slot> {
    let mut c = slot.curve.copy(k)?;
    let mut ivl = Extent1d::from_min_max(lo, hi);
    c.trim(k, &mut ivl, TrimMode::Notify)?;
    // the UV curve runs over its edge's interval, so it is cut at the same parameters
    let uv = match &slot.uv {
        Some(uv) => {
            let mut u = uv.copy(k)?;
            let mut ivl = Extent1d::from_min_max(lo, hi);
            u.trim(k, &mut ivl, TrimMode::Notify)?;
            Some(u)
        }
        None => None,
    };
    // a piece no longer runs between its source edge's ends, so it stands for none: the
    // merge joins it by its place
    Ok(Slot {
        curve: c,
        uv,
        orientation: slot.orientation,
        sources: Vec::new(),
        chain: false,
        near: None,
        whole: None,
        vertices: None,
    })
}

/// The straight segment from `a` to `b`, as a slot oriented to follow the slot before it.
fn line_slot(a: Point3, b: Point3) -> Result<Slot> {
    Ok(Slot {
        curve: Curve::from(BSplineCurve::create_line_segment(3, a, b)?),
        uv: None,
        orientation: OrientType::Same,
        sources: Vec::new(),
        chain: true,
        near: None,
        whole: None,
        vertices: None,
    })
}

/// The parameter of `c` nearest `p`.
fn param_of(k: &Kernel, c: &Curve, p: Point3) -> Result<f64> {
    let ivl = c.natural_interval();
    let d = c.drop_point(k, &ivl, p, None, f64::MAX, None, SolverOperation::Minimize)?;
    if !d.success {
        return Err(missing("a point that does not drop onto its curve"));
    }
    Ok(d.parameter)
}

/// The transversal crossings of `a` and `b` inside both, as parameter pairs, in `a`'s order.
fn crossings(k: &Kernel, a: &Curve, b: &Curve, tol: f64) -> Result<Vec<(f64, f64)>> {
    let (ia, ib) = (a.natural_interval(), b.natural_interval());
    let roots = a.global_curve_intersect::<NoObject>(
        k,
        &ia,
        b,
        &ib,
        tol,
        &CurveIntersectOptions {
            skip_global_coincidence_check: false,
            handles: [None, None],
            analytic_handles: [None, None],
        },
    )?;
    let mut out = Vec::new();
    let inside = |t: f64, i: &Extent1d| {
        let m = 1e-9 * (1.0 + i.length());
        t > i.min() + m && t < i.max() - m
    };
    for r in roots.as_slice() {
        if r.solution_type != SolutionType::SingleValue {
            return Ok(Vec::new());
        }
        let (ta, tb) = (r.start.param(0)?, r.start.param(1)?);
        if inside(ta, &ia) && inside(tb, &ib) {
            out.push((ta, tb));
        }
    }
    out.sort_by_erased(|x, y| x.0.total_cmp(&y.0));
    Ok(out)
}

/// The closed curve of `slot` cut at `p` and `q`, without the arc between them that passes
/// nearer `hint`: the kept pieces in the slot's own direction, and where they start and end.
fn cut_closed(
    k: &Kernel,
    slot: &Slot,
    p: Point3,
    q: Point3,
    hint: Point3,
) -> Result<(Vec<Slot>, Point3, Point3)> {
    let c = &slot.curve;
    let ivl = c.natural_interval();
    let (tp, tq) = (param_of(k, c, p)?, param_of(k, c, q)?);
    let (lo, hi) = (tp.min(tq), tp.max(tq));
    let inner_mid = c.evaluate_point(k, 0.5 * (lo + hi))?;
    let outer_len = (ivl.max() - hi) + (lo - ivl.min());
    let mut m = hi + 0.5 * outer_len;
    if m > ivl.max() {
        m = ivl.min() + (m - ivl.max());
    }
    let outer_mid = c.evaluate_point(k, m)?;
    let remove_inner = inner_mid.distance(hint) < outer_mid.distance(hint);
    let tiny = 1e-9 * (1.0 + ivl.length());
    let o = slot.orientation;
    let same = o == OrientType::Same;
    let mut pieces = Vec::new();
    let (start, end);
    if remove_inner {
        let mut spans = vec![(hi, ivl.max()), (ivl.min(), lo)];
        if !same {
            spans.reverse();
        }
        for (a, b) in spans {
            if b - a > tiny {
                pieces.push(piece_slot(k, slot, a, b)?);
            }
        }
        (start, end) = if same {
            (c.evaluate_point(k, hi)?, c.evaluate_point(k, lo)?)
        } else {
            (c.evaluate_point(k, lo)?, c.evaluate_point(k, hi)?)
        };
    } else {
        pieces.push(piece_slot(k, slot, lo, hi)?);
        (start, end) = if same {
            (c.evaluate_point(k, lo)?, c.evaluate_point(k, hi)?)
        } else {
            (c.evaluate_point(k, hi)?, c.evaluate_point(k, lo)?)
        };
    }
    Ok((pieces, start, end))
}

/// The open (non-closed) curve of `slot` cut at `p` and `q`, its middle dropped: the piece
/// before the cut and the piece after it in the slot's direction, and the cut points in that
/// order.
fn cut_open(k: &Kernel, slot: &Slot, p: Point3, q: Point3) -> Result<(Slot, Slot, Point3, Point3)> {
    let c = &slot.curve;
    let ivl = c.natural_interval();
    let (tp, tq) = (param_of(k, c, p)?, param_of(k, c, q)?);
    let (lo, hi) = (tp.min(tq), tp.max(tq));
    let o = slot.orientation;
    let a = piece_slot(k, slot, ivl.min(), lo)?;
    let b = piece_slot(k, slot, hi, ivl.max())?;
    let (pl, ph) = (c.evaluate_point(k, lo)?, c.evaluate_point(k, hi)?);
    Ok(if o == OrientType::Same {
        (a, b, pl, ph)
    } else {
        (b, a, ph, pl)
    })
}

/// `slots` (one cut loop of a face on `surface` over `domain`) as the face's loops in its
/// parameters: each slot without a UV curve dropped onto the surface, then the slots walked
/// end to start in UV. A face that went round its seam and is cut across keeps the seam, which
/// now parts two loops. `None` where the walk does not close.
fn loops_by_uv(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    slots: Vec<Slot>,
    tol: f64,
) -> Result<Option<Vec<Vec<Slot>>>> {
    let mut with_uv = Vec::new();
    for mut slot in slots {
        if slot.uv.is_none() {
            let ivl = slot.curve.natural_interval();
            let dropped = surface.drop_curve::<NoObject>(
                k,
                domain,
                &slot.curve,
                &ivl,
                tol,
                false,
                None,
                true,
            )?;
            let Some(uv) = dropped.uv_curves.into_iter().next() else {
                return Ok(None);
            };
            slot.uv = Some(uv);
        }
        with_uv.push(slot);
    }
    let mut ends_uv = Vec::new();
    for slot in &with_uv {
        let uv = slot
            .uv
            .as_ref()
            .ok_or_else(|| missing("slot without UV curve"))?;
        ends_uv.push(ends(k, uv, slot.orientation)?);
    }
    let count = with_uv.len();
    let mut used = vec![false; count];
    let mut order: Vec<Vec<usize>> = Vec::new();
    let near = 1e-5;
    for first in 0..count {
        if used.get(first).copied().unwrap_or(true) {
            continue;
        }
        let mut lp = vec![first];
        if let Some(u) = used.get_mut(first) {
            *u = true;
        }
        let start = ends_uv.get(first).map(|e| e.0);
        let mut at = ends_uv.get(first).map(|e| e.1);
        for _ in 0..count {
            let (Some(s0), Some(a)) = (start, at) else {
                break;
            };
            if a.distance(s0) <= near {
                break;
            }
            let next = (0..count).find(|&j| {
                !used.get(j).copied().unwrap_or(true)
                    && ends_uv.get(j).is_some_and(|e| e.0.distance(a) <= near)
            });
            let Some(j) = next else {
                return Ok(None);
            };
            if let Some(u) = used.get_mut(j) {
                *u = true;
            }
            lp.push(j);
            at = ends_uv.get(j).map(|e| e.1);
        }
        order.push(lp);
    }
    let mut taken: Vec<Option<Slot>> = with_uv.into_iter().map(Some).collect();
    let mut loops = Vec::new();
    for lp in order {
        let mut slots = Vec::new();
        for i in lp {
            if let Some(s) = taken.get_mut(i).and_then(Option::take) {
                slots.push(s);
            }
        }
        loops.push(slots);
    }
    Ok(Some(loops))
}

/// The UV points of `slots` (a closed loop, each slot with its UV curve) in loop order,
/// sampled `PER_SLOT` times each.
fn uv_polygon(k: &Kernel, slots: &[Slot]) -> Result<Vec<Point3>> {
    const PER_SLOT: u32 = 16;
    let mut points = Vec::new();
    for slot in slots {
        let uv = slot
            .uv
            .as_ref()
            .ok_or_else(|| missing("slot without UV curve"))?;
        let ivl = uv.natural_interval();
        for i in 0..PER_SLOT {
            let f = f64::from(i) / f64::from(PER_SLOT);
            let f = if slot.orientation == OrientType::Same {
                f
            } else {
                1.0 - f
            };
            points.push(uv.evaluate_point(k, ivl.evaluate(f))?);
        }
    }
    Ok(points)
}

/// Whether `p` lies inside the closed polygon `poly` (even-odd rule, in x and y).
fn inside(poly: &[Point3], p: Point3) -> bool {
    let mut inside = false;
    let count = poly.len();
    for (i, a) in poly.iter().enumerate() {
        let Some(b) = poly.get((i + 1) % count.max(1)) else {
            continue;
        };
        if (a.y > p.y) != (b.y > p.y) {
            let x = a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x);
            if p.x < x {
                inside = !inside;
            }
        }
    }
    inside
}

/// The faces of a cut loop's `pieces` (each its outer loop), each with the `holes` (whole
/// loops of the face that was cut, with their UV curves) that lie in it. `None` where a
/// hole lies in no piece.
fn with_holes(
    k: &Kernel,
    pieces: Vec<Vec<Slot>>,
    holes: Vec<Vec<Slot>>,
) -> Result<Option<Vec<Vec<Vec<Slot>>>>> {
    let mut polygons = Vec::new();
    for piece in &pieces {
        polygons.push(uv_polygon(k, piece)?);
    }
    let mut faces: Vec<Vec<Vec<Slot>>> = pieces.into_iter().map(|p| vec![p]).collect();
    for hole in holes {
        let Some(at) = uv_polygon(k, &hole)?.first().copied() else {
            return Ok(None);
        };
        let Some(i) = polygons.iter().position(|poly| inside(poly, at)) else {
            return Ok(None);
        };
        let Some(face) = faces.get_mut(i) else {
            return Ok(None);
        };
        face.push(hole);
    }
    Ok(Some(faces))
}

impl OffsetExecutive {
    /// Not upstream (#33621): rebuilds the offsets round every step up to an open face that
    /// a face's offset runs on through (see the module notes). Run once every edge is mated,
    /// before the loop gaps are closed.
    ///
    /// # Errors
    ///
    /// Those of the topology queries, the curve cuts and the face builds.
    pub(super) fn rebuild_cut_open_steps(
        &mut self,
        kernel: &mut Kernel,
        original: &mut Brep,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        if !self.inset() || self.shell_faces().is_empty() || !self.merge_results() {
            return Ok(());
        }
        let open = self.shell_faces().to_vec();
        let tan_tol = self.tangency_tol_degrees();
        let mut steps = Vec::new();
        for &o in &open {
            let Some((on_open, out)) = outward_plane(original, o)? else {
                continue;
            };
            for t in crate::topology::face::p4::edges(original, o, None, false, None)? {
                if !edge::is_closed(original, t)? {
                    continue;
                }
                let fs = edge::faces(original, t, None)?;
                let [a, b] = fs.as_slice() else {
                    continue;
                };
                let n1 = if *a == o {
                    *b
                } else if *b == o {
                    *a
                } else {
                    continue;
                };
                if n1 == o || open.contains(&n1) || self.is_collapsed_face(n1) {
                    continue;
                }
                let Some(&u) = edge::edgeuses(original, t, None, None)?.first() else {
                    continue;
                };
                if !eu2::is_tangent_sector(kernel, original, u, tan_tol, false, true)? {
                    continue;
                }
                steps.push((o, n1, t, on_open, out));
            }
        }
        for (o, n1, t, on_open, out) in steps {
            self.cut_open_step(kernel, original, o, n1, t, on_open, out, notifications)?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn cut_open_step(
        &mut self,
        kernel: &mut Kernel,
        original: &mut Brep,
        o: FaceId,
        n1: FaceId,
        t: EdgeId,
        on_open: Point3,
        out: Vec3,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        let open = self.shell_faces().to_vec();
        let Ok(n1_face) = self.offset_face_of(original, n1) else {
            return Ok(());
        };
        let n1_loops = self.offset_loops(kernel, original, n1_face)?;
        let mut foot: Option<(usize, usize)> = None;
        for (li, l) in n1_loops.iter().enumerate() {
            for (si, (_, e)) in l.iter().enumerate() {
                if *e == Some(t) {
                    if foot.is_some() {
                        return Ok(());
                    }
                    foot = Some((li, si));
                }
            }
        }
        let Some((foot_li, foot_si)) = foot else {
            return Ok(());
        };
        let Some((foot_slot, _)) = n1_loops.get(foot_li).and_then(|l| l.get(foot_si)) else {
            return Ok(());
        };
        let tol = 10.0 * self.approximation_tol_3d().max(original.tolerance());

        // the edge of N1 and N2 whose offset crosses the foot twice
        let mut found = None;
        for (li, l) in n1_loops.iter().enumerate() {
            for (si, (s, e)) in l.iter().enumerate() {
                let Some(e) = *e else {
                    continue;
                };
                if e == t {
                    continue;
                }
                let fs = edge::faces(original, e, None)?;
                let [a, b] = fs.as_slice() else {
                    continue;
                };
                let n2 = if *a == n1 {
                    *b
                } else if *b == n1 {
                    *a
                } else {
                    continue;
                };
                if n2 == n1 || n2 == o || open.contains(&n2) {
                    continue;
                }
                let xs = crossings(kernel, &s.curve, &foot_slot.curve, tol)?;
                if let [x1, x2] = xs.as_slice() {
                    if found.is_some() {
                        return Ok(());
                    }
                    found = Some((li, si, e, n2, *x1, *x2));
                }
            }
        }
        let Some((cross_li, cross_si, e2, n2, x1, x2)) = found else {
            return Ok(());
        };
        if cross_li != foot_li {
            return Ok(());
        }
        let Some(cross_loop) = n1_loops.get(cross_li) else {
            return Ok(());
        };
        let Some((cross_slot, _)) = cross_loop.get(cross_si) else {
            return Ok(());
        };
        let p = cross_slot.curve.evaluate_point(kernel, x1.0)?;
        let q = cross_slot.curve.evaluate_point(kernel, x2.0)?;
        let mid = cross_slot
            .curve
            .evaluate_point(kernel, 0.5 * (x1.0 + x2.0))?;
        let lift = |x: Point3| x + out * (on_open - x).dot(out);
        let (p_up, q_up, mid_up) = (lift(p), lift(q), lift(mid));

        // N1's offset: the crossing edge cut, the foot kept the other way round
        let (before, after, first, second) = cut_open(kernel, cross_slot, p, q)?;
        let (foot_pieces, foot_start, foot_end) = cut_closed(kernel, foot_slot, p, q, mid)?;
        if foot_start.distance(first) > tol || foot_end.distance(second) > tol {
            return Ok(());
        }
        let n1_surface;
        let n1_domain;
        {
            let b = self
                .offset_brep_mut()
                .ok_or_else(|| missing("no offset B-rep"))?;
            n1_surface = b
                .face(n1_face)?
                .surface
                .as_ref()
                .ok_or_else(|| missing("offset face without surface"))?
                .copy(kernel)?;
            n1_domain = b.face(n1_face)?.uv_domain;
        }
        // N1's other loops (holes in it) are kept as they are, each in the piece it lies in
        let mut n1_holes: Vec<Vec<Slot>> = Vec::new();
        for (li, l) in n1_loops.iter().enumerate() {
            if li == cross_li {
                continue;
            }
            let mut hole = Vec::new();
            for (slot, _) in l {
                hole.push(Slot {
                    curve: slot.curve.copy(kernel)?,
                    uv: slot.uv.as_ref().map(|u| u.copy(kernel)).transpose()?,
                    orientation: slot.orientation,
                    sources: slot.sources.clone(),
                    chain: false,
                    near: None,
                    whole: None,
                    vertices: None,
                });
            }
            n1_holes.push(hole);
        }
        let mut n1_loop = Vec::new();
        let mut parts = Some((before, foot_pieces, after));
        for (si, (slot, _)) in cross_loop.iter().enumerate() {
            if si == cross_si {
                if let Some((before, foot_pieces, after)) = parts.take() {
                    n1_loop.push(before);
                    n1_loop.extend(foot_pieces);
                    n1_loop.push(after);
                }
                continue;
            }
            if si == foot_si {
                continue;
            }
            n1_loop.push(Slot {
                curve: slot.curve.copy(kernel)?,
                uv: slot.uv.as_ref().map(|u| u.copy(kernel)).transpose()?,
                orientation: slot.orientation,
                sources: slot.sources.clone(),
                chain: false,
                near: None,
                whole: None,
                vertices: None,
            });
        }

        // the step: the face the source edge's step was made as
        let step = self
            .edge_to_faces
            .seconds(t)
            .into_iter()
            .find(|f| self.closing_faces().contains(f));
        let Some(step) = step else {
            return Ok(());
        };
        let step_loops = self.offset_loops(kernel, original, step)?;
        let [step_loop] = step_loops.as_slice() else {
            return Ok(());
        };
        let (mut step_foot, mut step_rim) = (None, None);
        for (slot, _) in step_loop {
            let (s, e) = ends(kernel, &slot.curve, OrientType::Same)?;
            if s.distance(e) > tol {
                continue;
            }
            if (s - on_open).dot(out).abs() <= tol {
                step_rim = Some(slot);
            } else {
                step_foot = Some(slot);
            }
        }
        let (Some(step_foot), Some(step_rim)) = (step_foot, step_rim) else {
            return Ok(());
        };
        let mut step_seams = Vec::new();
        for (slot, _) in step_loop {
            let (s, e) = ends(kernel, &slot.curve, OrientType::Same)?;
            if s.distance(e) > tol {
                step_seams.push(Slot {
                    curve: slot.curve.copy(kernel)?,
                    uv: slot.uv.as_ref().map(|u| u.copy(kernel)).transpose()?,
                    orientation: slot.orientation,
                    sources: slot.sources.clone(),
                    chain: false,
                    near: None,
                    whole: None,
                    vertices: None,
                });
            }
        }
        let (foot_kept, fs0, fs1) = cut_closed(kernel, step_foot, p, q, mid)?;
        let (rim_kept, _, _) = cut_closed(kernel, step_rim, p_up, q_up, mid_up)?;
        // the foot's pieces, up a line to the rim's, down a line back
        let mut step_new = Vec::new();
        step_new.extend(foot_kept);
        step_new.push(line_slot(fs1, lift(fs1))?);
        step_new.extend(rim_kept);
        step_new.push(line_slot(lift(fs0), fs0)?);
        chain_orientations(kernel, &mut step_new)?;
        step_new.extend(step_seams);
        let (step_surface, step_domain) = {
            let b = self
                .offset_brep_mut()
                .ok_or_else(|| missing("no offset B-rep"))?;
            (
                b.face(step)?
                    .surface
                    .as_ref()
                    .ok_or_else(|| missing("step without surface"))?
                    .copy(kernel)?,
                b.face(step)?.uv_domain,
            )
        };

        // N2's offset: its edge with N1 cut, carried up to the opening between the cuts
        let Ok(n2_face) = self.offset_face_of(original, n2) else {
            return Ok(());
        };
        let n2_loops = self.offset_loops(kernel, original, n2_face)?;
        let mut n2_new = Vec::new();
        let mut cut_done = false;
        for l in &n2_loops {
            let mut slots = Vec::new();
            for (slot, e) in l {
                if *e == Some(e2) && !cut_done {
                    cut_done = true;
                    let (b0, b1, c0, c1) = cut_open(kernel, slot, p, q)?;
                    slots.push(b0);
                    slots.push(line_slot(c0, lift(c0))?);
                    slots.push(line_slot(lift(c0), lift(c1))?);
                    slots.push(line_slot(lift(c1), c1)?);
                    slots.push(b1);
                    continue;
                }
                slots.push(Slot {
                    curve: slot.curve.copy(kernel)?,
                    uv: slot.uv.as_ref().map(|u| u.copy(kernel)).transpose()?,
                    orientation: slot.orientation,
                    sources: slot.sources.clone(),
                    chain: false,
                    near: None,
                    whole: None,
                    vertices: None,
                });
            }
            chain_orientations(kernel, &mut slots)?;
            n2_new.push(slots);
        }
        if !cut_done {
            return Ok(());
        }

        // O's offset: its rim cut and closed across
        let Ok(o_face) = self.offset_face_of(original, o) else {
            return Ok(());
        };
        let o_loops = self.offset_loops(kernel, original, o_face)?;
        let mut o_new = Vec::new();
        let mut rim_done = false;
        for l in &o_loops {
            let mut slots = Vec::new();
            for (slot, e) in l {
                if *e == Some(t) && !rim_done {
                    rim_done = true;
                    let (kept, _, end) = cut_closed(kernel, slot, p_up, q_up, mid_up)?;
                    let (_, start, _) = cut_closed(kernel, slot, p_up, q_up, mid_up)?;
                    slots.extend(kept);
                    slots.push(line_slot(end, start)?);
                    continue;
                }
                slots.push(Slot {
                    curve: slot.curve.copy(kernel)?,
                    uv: slot.uv.as_ref().map(|u| u.copy(kernel)).transpose()?,
                    orientation: slot.orientation,
                    sources: slot.sources.clone(),
                    chain: false,
                    near: None,
                    whole: None,
                    vertices: None,
                });
            }
            chain_orientations(kernel, &mut slots)?;
            o_new.push(slots);
        }
        if !rim_done {
            return Ok(());
        }

        // N2's face runs on up to the opening: its parameter box grows to take it
        let (n2_surface, n2_domain) = {
            let b = self
                .offset_brep_mut()
                .ok_or_else(|| missing("no offset B-rep"))?;
            (
                b.face(n2_face)?
                    .surface
                    .as_ref()
                    .ok_or_else(|| missing("offset face without surface"))?
                    .copy(kernel)?,
                b.face(n2_face)?.uv_domain,
            )
        };
        let mut n2_box = n2_domain;
        let size = (n2_domain.max.x - n2_domain.min.x).max(n2_domain.max.y - n2_domain.min.y);
        let mut search = n2_domain;
        search.min.x -= 10.0 * size;
        search.min.y -= 10.0 * size;
        search.max.x += 10.0 * size;
        search.max.y += 10.0 * size;
        let mut points = vec![p_up, q_up];
        for slot in n2_new.iter().flatten() {
            let (a, b) = ends(kernel, &slot.curve, OrientType::Same)?;
            let ivl = slot.curve.natural_interval();
            points.extend([a, b, slot.curve.evaluate_point(kernel, ivl.evaluate(0.5))?]);
        }
        for x in points {
            let d = n2_surface.drop_point::<NoObject>(
                kernel,
                x,
                &search,
                &DropPointOptions::default(),
            )?;
            if !d.success || d.gap > tol {
                return Ok(());
            }
            n2_box.add_point(d.result_uv);
        }
        let mut n2_surface = n2_surface;
        let mut natural = n2_surface.natural_uv_domain_with_nurb(kernel)?;
        natural.add_point(n2_box.min);
        natural.add_point(n2_box.max);
        // a surface that cannot take the larger box leaves the faces as they were
        if n2_surface.adjust_step_uv_domain(kernel, &natural).is_err() {
            return Ok(());
        }
        // every slot dropped onto it afresh, in the grown box
        let n2_flat: Vec<Slot> = n2_new
            .into_iter()
            .flatten()
            .map(|s| Slot { uv: None, ..s })
            .collect();
        let Some(n2_new) = loops_by_uv(kernel, &n2_surface, &n2_box, n2_flat, tol)? else {
            return Ok(());
        };

        // N1's offset and the step: the seam, if the face went round, now parts two pieces
        chain_orientations(kernel, &mut n1_loop)?;
        let Some(n1_loops_new) = loops_by_uv(kernel, &n1_surface, &n1_domain, n1_loop, tol)? else {
            return Ok(());
        };
        let Some(step_loops_new) = loops_by_uv(kernel, &step_surface, &step_domain, step_new, tol)?
        else {
            return Ok(());
        };

        // every face's loops are known: rebuild them
        let Some(n1_pieces) = with_holes(kernel, n1_loops_new, n1_holes)? else {
            return Ok(());
        };
        self.split_offset_face_on(kernel, n1_face, None, n1_pieces, notifications)?;
        let step_pieces: Vec<Vec<Vec<Slot>>> =
            step_loops_new.into_iter().map(|l| vec![l]).collect();
        let new_steps =
            self.split_offset_face_on(kernel, step, None, step_pieces, notifications)?;
        let mut new_steps = new_steps.into_iter();
        if let Some(first) = new_steps.next() {
            self.replace_closing_face(step, first);
        }
        for more in new_steps {
            self.push_closing_face(more);
        }
        self.replace_offset_face_on(
            kernel,
            n2_face,
            Some((n2_surface, n2_box)),
            n2_new,
            notifications,
        )?;
        self.replace_offset_face(kernel, o_face, o_new, notifications)?;
        Ok(())
    }
}
