//! Not upstream (solidcraft#41079): the cavity of a sharp inward shell of a body with a modelled
//! internal thread whose teeth the wall thins but does not consume.
//!
//! A sharp inset's cavity is the body less the sharp dilation of its air: what lies within the
//! wall of an air face, by the face's exact offset, mitred where two faces' offsets part. The air
//! of a tapped body is the air of the body with its grooves filled, a plain bore, and the grooves
//! themselves, so the cavity is the plain body's cavity less the grooves' dilation. The plain
//! body offsets quickly; the general offset of the thread's turns is slow, and refused once the
//! crest's inset closes on every turn (from P/4 cos 30 = 0.2165 pitches for a metric thread).
//!
//! A groove's dilation is screw-invariant along the thread: a screw sweep, with the thread's
//! motion, of one section in an axial half-plane. Its sides are the two flanks' exact insets into
//! their teeth (`ScrewOffsetSection`, read in the half-plane), its outer side the root's inset,
//! the cylinder R + t, which meets each flank's inset at the root corner's mitre. Its inner side
//! lies inside the bore's inset, the cylinder r + t, which the plain cavity already leaves out:
//! there the bore's dilation and the grooves' join, as the faces of the body meet at the crest,
//! with no mitre. Once the flanks' insets meet beyond the crest the section is higher than a
//! pitch and the sweep's turns overlap; the screw sweep unites them. At an end that opens into a
//! space as wide as the root the sweep is cut at the end's plane: everything within the wall of
//! that space is out of the plain cavity already. At the groove's end cap, a plane that holds
//! the axis, the sweep starts a little before the cap and is cut by the cap's plane moved the
//! wall into the material beyond it: the cap's inset, mitred with the flanks' and the root's.
//! That first half turn is a sweep of its own, cut so, and the rest a second sweep from the
//! half-plane opposite the cap, where the cut plane lies far from the groove.
//!
//! This is done only where the filled body is the plain bore: the thread is one stretch, its
//! grooves are empty (`consumed_thread::groove_empty`), the material within the root outside the
//! bore is its teeth, all of it (a screw sweep of the groove drawn out a little leaves no gap in
//! it), and each open end opens into a space as wide as the root. The bore is one cylinder, the
//! crest of every tooth. Where any of this fails, or a step is refused, the general offset runs.
//!
//! Upstream: none (regularized inner offsets).
//! Deviations: a fixed number of topology walks; at most eighteen Booleans, four screw sweeps and
//! the plain body's offset; the insets' samples (at most 257 a flank, 64 Newton steps a radius).
//! No recursion.

use std::f64::consts::{PI, TAU};

use super::cancel::privately;
use super::consumed_thread::{self as ct, EndCap, FlankLine, Thread};
use super::isolated;
use super::p2::{OffsetNotifications, ShellOptions};
use super::past_opening::{as_it_came, declined};
use super::step_gaps::LoopGaps;
use crate::boolean::api_brep::{boolean_difference, boolean_intersection, boolean_union};
use crate::curve::curve::Curve;
use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::b_spline_curve::p1::BSplineCurve;
use crate::nurbs::crv_fit::p1::ParamMethod;
use crate::query::api_queries::brep_is_manifold_solid;
use crate::surface::procedural_sweep::screw_offset::ScrewOffsetSection;
use crate::sweep::screw::screw_sweep;
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p5::remove_topological_edges_and_vertices;
use crate::topology::{Brep, FaceId};

const OP: &str = "offset::offset_executive::thin_thread";

/// How far inside the bore's inset the dilated section reaches, as a share of the wall: its
/// inner side lies clear of the plain cavity's cylinder r + t.
const INSIDE: f64 = 0.5;
/// The turn, in radians, the cap's sweep starts before the angle at which the cap's moved plane
/// leaves the section.
const BEFORE: f64 = 0.1;
/// The fewest and the most samples of a flank's inset.
const SAMPLES: (usize, usize) = (16, 256);

fn bad(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// One flank's exact inset by the wall into its tooth, read in the half-plane of the thread's
/// radial.
struct Inset {
    section: ScrewOffsetSection,
    /// The radial of the half-plane of its source copy, in which it is read first.
    radial: Vec3,
    /// The height its reading lies above the thread's half-plane's (the copy's turn and its
    /// whole turns).
    above: f64,
    /// Its parameters where it is as far from the axis as the section's inner side and as the
    /// root's inset.
    from: f64,
    to: f64,
}

impl Inset {
    /// The inset at `s` as (radius, height) in the thread's half-plane, and its rate.
    fn at(&self, s: f64) -> Result<((f64, f64), f64)> {
        let m = self.section.meridian(s, self.radial)?;
        Ok(((m.point.x, m.point.y - self.above), m.tangent.x))
    }

    /// The parameter at which the inset lies `radius` from the axis, from `s` (Newton steps on
    /// its radius, which the parameter moves along the flank's line).
    fn reaching(&self, radius: f64, mut s: f64) -> Result<f64> {
        for _ in 0..64 {
            let ((r, _), rate) = self.at(s)?;
            if (r - radius).abs() <= 1e-13 * radius.max(1.0) {
                return Ok(s);
            }
            if !rate.is_finite() || rate.abs() < 1e-12 {
                return Err(bad("a flank's inset runs round the axis"));
            }
            s -= (r - radius) / rate;
        }
        Err(bad("a flank's inset does not reach the radius"))
    }
}

/// `flank`'s inset by `t` into its tooth, from `inner` to `outer` from the axis; `middle` is the
/// groove's middle height at the root, which the inset moves away from. `None` where neither
/// side's inset is read so, or both are.
fn inset(
    th: &Thread,
    flank: &FlankLine,
    middle: f64,
    t: f64,
    (inner, outer): (f64, f64),
) -> Result<Option<Inset>> {
    let motion = &th.motion;
    let Some(radial) = ct::outer_radial(motion, &flank.source) else {
        return Ok(None);
    };
    let across = motion.axis().cross(th.radial);
    let angle = det::atan2(radial.dot(across), radial.dot(th.radial));
    let above = motion.pitch() * angle / TAU + flank.above;
    let [a, b] = flank.source;
    let [ra, rb] = flank.source.map(|p| ct::axial(motion, p).1.length());
    if (rb - ra).abs() <= 1e-12 {
        return Ok(None);
    }
    let on_line = |r: f64| (r - ra) / (rb - ra);
    let corner = flank.corner();
    let mut kept = None;
    for d in [t, -t] {
        let mut i = Inset {
            section: ScrewOffsetSection::new(a, b, motion, d)?,
            radial,
            above,
            from: 0.0,
            to: 0.0,
        };
        let ((_, height), _) = i.at(on_line(th.root))?;
        // into the tooth: on the far side of the corner from the groove's middle (the other
        // side's inset may pass the middle, the root being narrower than two walls)
        if (height - corner) * (corner - middle) > 0.0 {
            if kept.is_some() {
                return Ok(None);
            }
            i.from = i.reaching(inner, on_line(inner))?;
            i.to = i.reaching(outer, on_line(outer))?;
            kept = Some(i);
        }
    }
    Ok(kept)
}

/// Where the sweeps start: the half-plane, the heights' shift into it, and the axis they turn
/// about (the thread's axis or its reverse, so that the sweep runs along the thread from there).
struct Frame {
    origin: Point3,
    axis: Vec3,
    pitch: f64,
    radial: Vec3,
    shift: f64,
    sweep_axis: Vec3,
}

impl Frame {
    /// The point (radius, height) of the thread's half-plane in the frame's, turned `turn`.
    fn place(&self, (r, h): (f64, f64), turn: f64) -> Point3 {
        let (sin, cos) = det::sin_cos(turn);
        let d = self.radial * r;
        let turned = d * cos + self.sweep_axis.cross(d) * sin;
        self.origin
            + self.axis * (h + self.shift)
            + self.sweep_axis * (self.pitch * turn / TAU)
            + turned
    }

    fn sweep(&self, k: &mut Kernel, profile: &[Curve], turns: f64, tol: f64) -> Result<Brep> {
        screw_sweep(
            k,
            profile,
            self.origin,
            self.sweep_axis,
            self.pitch,
            turns,
            (tol * 10.0).max(1e-6),
        )
    }
}

/// The frame at the end cap `(middle, radial, sense)`: the cap's half-plane, at the cap's turn.
fn cap_frame(th: &Thread, groove: f64, (middle, radial, sense): (f64, Vec3, f64)) -> Frame {
    let axis = th.motion.axis();
    let pitch = th.motion.pitch();
    let across = axis.cross(th.radial);
    let angle = det::atan2(radial.dot(across), radial.dot(th.radial));
    let lift = pitch * angle / TAU;
    let n = ((middle - (groove + lift)) / pitch.abs()).round();
    Frame {
        origin: th.motion.origin(),
        axis,
        pitch,
        radial,
        shift: lift + n * pitch.abs(),
        sweep_axis: if sense > 0.0 { axis } else { axis * -1.0 },
    }
}

/// The frame of a thread with no end cap, in the thread's half-plane, a whole turn below `from`
/// for a section whose lowest height is `lowest`: the sweep rises along the axis.
fn open_frame(th: &Thread, from: f64, lowest: f64) -> Frame {
    let axis = th.motion.axis();
    let pitch = th.motion.pitch();
    let rise = pitch.abs();
    Frame {
        origin: th.motion.origin(),
        axis,
        pitch,
        radial: th.radial,
        shift: ((from - rise - lowest) / rise).floor() * rise,
        sweep_axis: if pitch > 0.0 { axis } else { axis * -1.0 },
    }
}

fn line(a: Point3, b: Point3) -> Result<Curve> {
    ct::line(a, b)
}

/// `inset`'s curve placed by `frame` turned `turn`, root's inset last (`outward`) or first: a
/// cubic through samples of the exact inset, as many as bring it within `tol` of the inset
/// between them.
fn inset_curve(
    k: &Kernel,
    inset: &Inset,
    frame: &Frame,
    turn: f64,
    outward: bool,
    tol: f64,
) -> Result<Curve> {
    // the curve's parameter runs from 0 to 1 along it, the inset's from one end to the other
    let (start, end) = if outward {
        (inset.from, inset.to)
    } else {
        (inset.to, inset.from)
    };
    let s_at = |u: f64| {
        if u >= 1.0 {
            end
        } else {
            start + (end - start) * u
        }
    };
    let mut n = SAMPLES.0;
    while n <= SAMPLES.1 {
        let params: Vec<f64> = (0..=n).map(|i| i as f64 / n as f64).collect();
        let points = params
            .iter()
            .map(|&u| Ok(frame.place(inset.at(s_at(u))?.0, turn)))
            .collect::<Result<Vec<_>>>()?;
        let curve = Curve::from(BSplineCurve::create_interpolating_curve_with_params(
            ParamMethod::ChordLength,
            3,
            3,
            &points,
            &[],
            None,
            false,
            Some(&params),
        )?);
        let mut worst: f64 = 0.0;
        for pair in params.windows(2) {
            let [p, q] = pair else { continue };
            let mid = 0.5 * (p + q);
            let exact = frame.place(inset.at(s_at(mid))?.0, turn);
            worst = worst.max(curve.evaluate_point(k, mid)?.distance(exact));
        }
        if worst <= tol {
            return Ok(curve);
        }
        n *= 2;
    }
    Err(bad("a flank's inset is not fitted within the tolerance"))
}

/// The dilation's section placed by `frame` turned `turn`: the first flank's inset out to the
/// root's, the root's inset, the second flank's inset in, and the inner side.
fn profile(
    k: &Kernel,
    insets: &[Inset; 2],
    frame: &Frame,
    turn: f64,
    tol: f64,
) -> Result<Vec<Curve>> {
    let [i0, i1] = insets;
    let end = |i: &Inset, s: f64| -> Result<Point3> { Ok(frame.place(i.at(s)?.0, turn)) };
    let (in0, out0, out1, in1) = (
        end(i0, i0.from)?,
        end(i0, i0.to)?,
        end(i1, i1.to)?,
        end(i1, i1.from)?,
    );
    Ok(vec![
        inset_curve(k, i0, frame, turn, true, tol)?,
        line(out0, out1)?,
        inset_curve(k, i1, frame, turn, false, tol)?,
        line(in1, in0)?,
    ])
}

/// The closed four-sided section `(radius, height)` placed by `frame` turned `turn`.
fn polygon(section: &[(f64, f64); 4], frame: &Frame, turn: f64) -> Result<Vec<Curve>> {
    let points = section.map(|p| frame.place(p, turn));
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(&p, &q)| line(p, q))
        .collect()
}

/// The cylinder of `radius` from `from` along the unit `along` for `height`.
fn hole(k: &mut Kernel, from: Point3, along: Vec3, radius: f64, height: f64) -> Result<Brep> {
    ct::hole(k, from, along, radius, height)
}

/// `cavity` less the cap's two sweeps, which meet on the half-plane opposite the cap: their
/// faces there are one face's two sides, and which order of the Booleans takes that face is a
/// matter of rounding, so the three that give the same body are tried in turn (the rest, then the
/// first half turn; the other way round; the two united first), under the caller's private
/// notifications. A cancellation, or an unported step, stops the tries.
fn less_both(k: &mut Kernel, cavity: &Brep, first: &Brep, rest: &Brep) -> Result<Brep> {
    let copy = |b: &Brep| b.clone_standing_for_self_keeping_definitions();
    let mut last = None;
    for order in 0..3 {
        let made = as_it_came(k, |k| match order {
            0 => {
                let less = boolean_difference(k, copy(cavity)?, copy(rest)?)?;
                boolean_difference(k, less, copy(first)?)
            }
            1 => {
                let less = boolean_difference(k, copy(cavity)?, copy(first)?)?;
                boolean_difference(k, less, copy(rest)?)
            }
            _ => {
                let both = boolean_union(k, copy(first)?, copy(rest)?)?;
                boolean_difference(k, copy(cavity)?, both)
            }
        });
        match made {
            Ok(mut made) => {
                made.refresh_cached_topology();
                if brep_is_manifold_solid(&made)? {
                    return Ok(made);
                }
            }
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| bad("the cap's sweeps leave no manifold cavity")))
}

fn empty(b: &Brep) -> Result<bool> {
    Ok(bp1::faces(b, None)?.is_empty())
}

/// The cavity of `b`'s sharp inset by `t` (module docs), private; `None` where the construction
/// does not apply.
fn build(k: &mut Kernel, b: &Brep, t: f64, options: ShellOptions) -> Result<Option<Brep>> {
    let tol = b.tolerance();
    let Some((th, screws)) = ct::read_thread(b, tol)? else {
        return Ok(None);
    };
    if ct::teeth_consumed(&th, t)? {
        return Ok(None);
    }
    // the roots, and the bore: one cylinder beside the flanks, the crest of every tooth
    let mut roots = Vec::new();
    let mut crest: Option<f64> = None;
    for &f in &screws {
        for g in ct::neighbours(b, f)? {
            let Some((r, outside)) = ct::coaxial_cylinder(k, b, g, &th.motion, tol)? else {
                continue;
            };
            if !outside {
                return Ok(None);
            }
            if (r - th.root).abs() <= tol {
                if !roots.contains(&g) {
                    roots.push(g);
                }
            } else if crest.is_some_and(|c| (c - r).abs() > tol) {
                return Ok(None);
            } else {
                crest = Some(r);
            }
        }
    }
    let Some(crest) = crest else {
        return Ok(None);
    };
    if roots.is_empty() || crest >= th.root || crest < th.inner - tol {
        return Ok(None);
    }
    let Some(cap) = ct::end_cap(b, &th, &screws, tol)? else {
        return Ok(None);
    };
    let thread: Vec<FaceId> = screws.iter().chain(&roots).copied().collect();
    let [(low, high)] = ct::stretches(b, &th.motion, &thread, tol)?[..] else {
        return Ok(None);
    };
    let axis = th.motion.axis();
    let o = th.motion.origin();
    let rise = th.motion.pitch().abs();
    let gap = ct::GAP * rise;
    let cap = match cap {
        EndCap::At {
            middle,
            radial,
            sense,
        } => Some((middle, radial, sense)),
        EndCap::Open => None,
    };
    // the open ends open into a space as wide as the root
    let along = match cap {
        Some((_, _, sense)) if sense * th.motion.pitch() < 0.0 => axis * -1.0,
        _ => axis,
    };
    let ahead = if let Some((middle, _, _)) = cap {
        let end = if along.dot(axis) > 0.0 { high } else { low };
        if middle < low - tol || middle > high + tol || !ct::opens(k, b, &th, end, along)? {
            return Ok(None);
        }
        (end - middle) * along.dot(axis)
    } else {
        if !ct::opens(k, b, &th, low, axis * -1.0)? || !ct::opens(k, b, &th, high, axis)? {
            return Ok(None);
        }
        high - low
    };
    if ahead <= rise {
        return Ok(None);
    }
    // the grooves are empty
    let slim = crest.min(th.inner) - (100.0 * tol).max(1e-3 * crest);
    if slim <= 0.0 || !ct::groove_empty(k, b, &th, slim, (low, high), cap)? {
        return Ok(None);
    }
    let [f0, f1] = th.flanks;
    let groove = 0.5 * (f0.corner() + f1.corner());
    // and the material within the root outside the bore is the teeth, all of it: a sweep of the
    // groove drawn out by the gap leaves none of the ring between them uncovered
    let drawn = |f: &FlankLine, r: f64| {
        let [(r0, h0), (r1, h1)] = f.line;
        let h = h0 + (h1 - h0) * (r - r0) / (r1 - r0);
        if f.corner() < groove {
            h - gap
        } else {
            h + gap
        }
    };
    let (inner, outer) = (crest - gap, th.root + gap);
    let wide = [
        (inner, drawn(&f0, inner)),
        (outer, drawn(&f0, outer)),
        (outer, drawn(&f1, outer)),
        (inner, drawn(&f1, inner)),
    ];
    let span = |section: &[(f64, f64)]| {
        section
            .iter()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &(_, h)| {
                (a.min(h), b.max(h))
            })
    };
    let (lowest, highest) = span(&wide);
    let teeth = as_it_came(k, |k| {
        privately(k, |k| {
            let (frame, turn, turns) = match cap {
                Some(at) => {
                    let turn = -2.0 * gap / crest;
                    (
                        cap_frame(&th, groove, at),
                        turn,
                        (ahead + highest - lowest) / rise + 2.0,
                    )
                }
                None => (
                    open_frame(&th, low, lowest),
                    0.0,
                    (high - low + highest - lowest) / rise + 3.0,
                ),
            };
            let profile = polygon(&wide, &frame, turn)?;
            let grooves = frame.sweep(k, &profile, turns, tol)?;
            let outer = hole(
                k,
                o + axis * (low + gap),
                axis,
                th.root - gap,
                high - low - 2.0 * gap,
            )?;
            let bore = hole(
                k,
                o + axis * (low - rise),
                axis,
                crest + gap,
                high - low + 2.0 * rise,
            )?;
            let ring = boolean_difference(k, outer, bore)?;
            let teeth = boolean_difference(k, ring, grooves)?;
            boolean_difference(k, teeth, b.clone_standing_for_self_keeping_definitions()?)
        })
    });
    match teeth {
        Ok(left) if empty(&left)? => {}
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        _ => return Ok(None),
    }
    k.check_cancelled(OP)?;
    // the plain body: the grooves filled, the ring between the bore and the root along the thread
    let Some(mut plain) = declined(as_it_came(k, |k| {
        privately(k, |k| {
            let outer = hole(k, o + axis * low, axis, th.root, high - low)?;
            let bore = hole(
                k,
                o + axis * (low - rise),
                axis,
                crest,
                high - low + 2.0 * rise,
            )?;
            let ring = boolean_difference(k, outer, bore)?;
            let mut plain =
                boolean_union(k, b.clone_standing_for_self_keeping_definitions()?, ring)?;
            remove_topological_edges_and_vertices(k, &mut plain, None, None)?;
            Ok(plain)
        })
    }))?
    else {
        return Ok(None);
    };
    plain.refresh_cached_topology();
    if !brep_is_manifold_solid(&plain)? {
        return Ok(None);
    }
    // the dilation's section
    let reach = (crest + t - INSIDE * t, th.root + t);
    let (Some(i0), Some(i1)) = (
        inset(&th, &f0, groove, t, reach)?,
        inset(&th, &f1, groove, t, reach)?,
    ) else {
        return Ok(None);
    };
    let insets = [i0, i1];
    let mut heights = Vec::new();
    for i in &insets {
        for s in [i.from, i.to] {
            heights.push(i.at(s)?.0 .1);
        }
    }
    let (lowest, highest) = heights
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), &h| {
            (a.min(h), b.max(h))
        });
    let height = highest - lowest;
    k.check_cancelled(OP)?;
    let Some(plain_cavity) = declined(as_it_came(k, |k| {
        isolated::private_cavity(k, &mut plain, options, &[], false, LoopGaps::default())
    }))?
    else {
        return Ok(None);
    };
    k.check_cancelled(OP)?;
    let fit = 0.1 * tol;
    let wide = th.root + t + rise;
    let cavity = declined(as_it_came(k, |k| {
        privately(k, |k| {
            let mut cavity = plain_cavity;
            if let Some(at @ (middle, radial, _)) = cap {
                let frame = cap_frame(&th, groove, at);
                // past the open end
                let clip = |k: &mut Kernel| {
                    hole(
                        k,
                        o + axis * middle - along * (height + rise),
                        along,
                        wide,
                        ahead + gap + height + rise,
                    )
                };
                // the first half turn, from before the cap, cut by the cap's plane moved
                // the wall into the material beyond it
                let start = det::asin((t / reach.0).min(1.0)) + BEFORE;
                if start >= 0.5 * PI {
                    return Err(bad("the wall is too thick for the bore"));
                }
                let first = frame.sweep(
                    k,
                    &profile(k, &insets, &frame, -start, fit)?,
                    (PI + start) / TAU,
                    tol,
                )?;
                let back = frame.sweep_axis.cross(radial) * -1.0;
                let beyond = hole(
                    k,
                    o + axis * middle + back * t,
                    back,
                    wide + height + rise,
                    wide,
                )?;
                let first = boolean_difference(k, first, beyond)?;
                let tool = clip(k)?;
                let first = boolean_intersection(k, first, tool)?;
                let rest = frame.sweep(
                    k,
                    &profile(k, &insets, &frame, PI, fit)?,
                    (ahead + height) / rise + 1.0,
                    tol,
                )?;
                let tool = clip(k)?;
                let rest = boolean_intersection(k, rest, tool)?;
                cavity = less_both(k, &cavity, &first, &rest)?;
            } else {
                let frame = open_frame(&th, low - gap, lowest);
                let turns = (high + gap - (lowest + frame.shift)) / rise + 2.0;
                let all = frame.sweep(k, &profile(k, &insets, &frame, 0.0, fit)?, turns, tol)?;
                let tool = hole(
                    k,
                    o + axis * (low - gap),
                    axis,
                    wide,
                    high - low + 2.0 * gap,
                )?;
                let all = boolean_intersection(k, all, tool)?;
                cavity = boolean_difference(k, cavity, all)?;
            }
            Ok(cavity)
        })
    }))?;
    let Some(mut cavity) = cavity else {
        return Ok(None);
    };
    cavity.refresh_cached_topology();
    if !brep_is_manifold_solid(&cavity)? {
        return Ok(None);
    }
    Ok(Some(cavity))
}

/// The cavity of the sharp inset shell of `source` (closed, `options` inward) where a modelled
/// internal thread's teeth are thinned by the wall, not consumed: the plain body's cavity less the
/// grooves' dilation (module docs), registered with `caller` as the offset's result. `None` where
/// it declines; the general offset then runs.
///
/// # Errors
///
/// A cancellation, or an unported step, of any call made; those of the attribute stores.
pub(super) fn cavity(
    k: &mut Kernel,
    source: &Brep,
    open: &[FaceId],
    options: ShellOptions,
    caller: &mut OffsetNotifications<'_>,
) -> Result<Option<Brep>> {
    let t = -options.offset.distance;
    if !open.is_empty() || t.is_nan() || t <= 0.0 {
        return Ok(None);
    }
    let made = match build(k, source, t, options) {
        Ok(made) => made,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => None,
    };
    let Some(cavity) = made else {
        return Ok(None);
    };
    // adopting writes into the caller's stores: a cancellation stops before it
    k.check_cancelled(OP)?;
    isolated::adopt(cavity, caller).map(Some)
}

#[cfg(test)]
mod tests {
    use super::super::p2::OffsetOptions;
    use super::*;
    use crate::mass::integrator::properties::brep_volume_default;
    use crate::primitive::api_primitives::create_box;

    /// The groove of an internal M6 x 1 thread, wound `turns` up the z axis from `origin`: 60
    /// degree flanks from radius 2.4585 out to a root P/8 wide at radius 3 (as
    /// `consumed_thread`'s tests).
    fn m6_groove(k: &mut Kernel, origin: Point3, turns: f64) -> Brep {
        let inner = 4.917 / 2.0;
        let low = 1.0 / 16.0;
        let high = low + (3.0 - inner) / 3f64.sqrt();
        let at = |r: f64, z: f64| origin + Vec3::new(0.0, r, z);
        let c = [
            at(inner, -high),
            at(3.0, -low),
            at(3.0, low),
            at(inner, high),
        ];
        let profile: Vec<Curve> = (0..4)
            .map(|i| line(c[i], c[(i + 1) % 4]).unwrap())
            .collect();
        screw_sweep(k, &profile, origin, Vec3::Z, 1.0, turns, 1e-4).unwrap()
    }

    /// A 20 x 20 x 12 block bored to radius 2.5 through about x = y = 10 and grooved M6 x 1 from
    /// z = `from` up out of the top: through it (no end cap) from below the block.
    fn tapped(k: &mut Kernel, from: f64) -> Brep {
        let axis = Point3::new(10.0, 10.0, 0.0);
        let block = create_box(k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 12.0).unwrap();
        let bore = hole(k, axis - Vec3::Z, Vec3::Z, 2.5, 14.0).unwrap();
        let bored = boolean_difference(k, block, bore).unwrap();
        let groove = m6_groove(k, axis + Vec3::Z * from, 14.0 - from);
        boolean_difference(k, bored, groove).unwrap()
    }

    fn inset_by(t: f64) -> ShellOptions {
        ShellOptions {
            offset: OffsetOptions {
                distance: -t,
                extend_convex_edges: true,
                merge_results: true,
            },
            ..ShellOptions::default()
        }
    }

    fn cut(k: &mut Kernel, b: Brep, tool: Brep) -> Brep {
        boolean_difference(k, b, tool).unwrap()
    }

    /// solidcraft#41079: the cavity of the tapped block through, wall 0.3 or 0.5, is the plain
    /// block's, (20 - 2t)^2 (12 - 2t) less the bore's cylinder of radius 2.5 + t, less the grooves'
    /// dilation, which takes I(t) per unit of height off all along: I = the integral from 2.5 + t
    /// to 3 + t of 2 pi r min(w(r), P) / P, w(r) the height between the flanks' exact insets at r
    /// (its turns overlap where w passes the pitch). I is evaluated apart from the kernel, to 30
    /// digits, from the screw offset of each flank's line (its point moved t along the screw
    /// surface's normal) read in its axial half-plane.
    #[test]
    fn a_through_threads_thin_cavity_is_the_plain_one_less_the_grooves_dilation() {
        let mut k = Kernel::default();
        let b = tapped(&mut k, -2.0);
        for (t, per_height) in [(0.3, 7.195_734_524_079_87), (0.5, 9.392_923_598_128_42)] {
            let mut cavity = build(&mut k, &b, t, inset_by(t))
                .unwrap()
                .unwrap_or_else(|| panic!("wall {t}: a thin wall's cavity"));
            let got = brep_volume_default(&k, &mut cavity, 1e-9).unwrap();
            let height = 12.0 - 2.0 * t;
            let (side, bore) = (20.0 - 2.0 * t, 2.5 + t);
            let plain = side * side * height - PI * bore * bore * height;
            let want = plain - per_height * height;
            assert!(
                (got - want).abs() < 1e-7 * want,
                "wall {t}: {got}, want {want}"
            );
        }
    }

    /// solidcraft#41079: the construction runs only where the grooves are filled to the plain
    /// bore: not for a thread with its end cap inside the block where the groove is not one
    /// stretch (a slot across it), where material lies in the groove (a pin), where air lies in
    /// the teeth (a keyway along the thread, or a chamfer at its top end, from inside the bore at
    /// z = 11.3 out past the root), nor where the wall consumes the teeth (`consumed_thread`).
    #[test]
    fn a_thin_threads_cavity_is_made_only_where_the_grooves_fill_to_the_plain_bore() {
        let mut k = Kernel::default();
        let t = 0.3;
        let capped = tapped(&mut k, 4.0);
        assert!(
            build(&mut k, &capped, t, inset_by(t)).unwrap().is_some(),
            "a thread from an end cap"
        );
        let slot = create_box(&mut k, Point3::new(-1.0, -1.0, 5.0), 15.0, 22.0, 3.0).unwrap();
        let b = tapped(&mut k, -2.0);
        let slotted = cut(&mut k, b, slot);
        assert!(
            build(&mut k, &slotted, t, inset_by(t)).unwrap().is_none(),
            "a slot across the thread"
        );
        let pin = hole(&mut k, Point3::new(12.6, 10.0, 6.0), Vec3::X, 1.5, 6.0).unwrap();
        let b = tapped(&mut k, -2.0);
        let pinned = boolean_union(&mut k, b, pin).unwrap();
        assert!(
            build(&mut k, &pinned, t, inset_by(t)).unwrap().is_none(),
            "a pin across the groove"
        );
        let key = create_box(&mut k, Point3::new(12.2, 9.5, -1.0), 1.4, 1.0, 14.0).unwrap();
        let b = tapped(&mut k, -2.0);
        let keyed = cut(&mut k, b, key);
        assert!(
            build(&mut k, &keyed, t, inset_by(t)).unwrap().is_none(),
            "a keyway along the thread"
        );
        let chamfer = crate::primitive::api_primitives::create_cone(
            &mut k,
            Point3::new(10.0, 10.0, 11.3),
            2.4,
            3.4,
            1.0,
        )
        .unwrap();
        let b = tapped(&mut k, -2.0);
        let chamfered = cut(&mut k, b, chamfer);
        assert!(
            build(&mut k, &chamfered, t, inset_by(t)).unwrap().is_none(),
            "a chamfer at the top end"
        );
        let b = tapped(&mut k, -2.0);
        assert!(
            build(&mut k, &b, 1.2, inset_by(1.2)).unwrap().is_none(),
            "a wall that consumes the teeth"
        );
    }
}
