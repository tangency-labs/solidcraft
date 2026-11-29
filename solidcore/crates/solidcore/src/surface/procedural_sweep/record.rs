//! Screw definitions reconstructed from raw coefficients and certified against their nets.
//! Serialized bounds are never evidence: both the section and the complete net are
//! re-enclosed from the stored numbers before the surface is returned: a saved net on its
//! regenerated net's basis by their control nets span by span, any other by Bezier cells.
//! A face's record keeps its wall over the face's own turns alone ([`ProceduralSweep::to_record_over`]),
//! so a wall split into many faces is not written once per face in full.
//! Plain screw walls also have a compact definition label for their stored net.
//! A label leaves evaluation on the net and is not a certificate.
//! Deviations: no upstream counterpart. No recursion; counts use the screw-net budgets.

use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::recertify::{
    mapped_clamped_net_distance, same_basis, same_basis_net_distance,
};
use crate::error::{Result, SolidError};
use crate::eval::geometry::sweep as r;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::math::gamma;
use crate::surface::procedural_blend::{convert, record as raw};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::sweep::screw::{screw_net_with_half_angles, MAX_LAW, MAX_NET_POINTS, MAX_STATIONS};
use crate::topology::{Brep, FaceId};

use super::offset_profile::OffsetProfile;
use super::{Motion, ProceduralSweep, RadialLaw, ScrewMotion, SweepMap};

const OP: &str = "surface::procedural_sweep::record";

fn bad(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

fn raw_curve(r: &r::NurbsCurveRecord) -> raw::NurbsCurveRecord {
    raw::NurbsCurveRecord {
        dim: r.dim,
        points_3d: r.points_3d,
        degree: r.degree,
        knots: r.knots.clone(),
        points: r.points.clone(),
        weights: r.weights.clone(),
    }
}

fn curve(r: &r::NurbsCurveRecord) -> Result<BSplineCurve> {
    if r.points.len() > MAX_NET_POINTS || r.knots.len() > MAX_NET_POINTS + 17 || r.degree > 16 {
        return Err(bad("a saved screw profile exceeds its resource budget"));
    }
    let raw = raw_curve(r);
    raw.validate("profile")
        .map_err(|_| bad("invalid saved screw profile"))?;
    convert::curve_of(&raw)
}

fn curve_record(c: &BSplineCurve) -> Result<r::NurbsCurveRecord> {
    let raw = convert::curve_record(c)?;
    Ok(r::NurbsCurveRecord {
        dim: raw.dim,
        points_3d: raw.points_3d,
        degree: raw.degree,
        knots: raw.knots,
        points: raw.points,
        weights: raw.weights,
    })
}

fn net(r: &r::NurbsSurfaceRecord) -> Result<BSplineSurface> {
    if r.points.len() > MAX_NET_POINTS
        || r.u_knots.len() > MAX_NET_POINTS + 17
        || r.v_knots.len() > MAX_NET_POINTS + 17
        || r.u_degree > 16
        || r.v_degree > 16
    {
        return Err(bad("a saved screw net exceeds its resource budget"));
    }
    let raw = raw::NurbsSurfaceRecord {
        u_degree: r.u_degree,
        v_degree: r.v_degree,
        u_count: r.u_count,
        v_count: r.v_count,
        u_knots: r.u_knots.clone(),
        v_knots: r.v_knots.clone(),
        points: r.points.clone(),
        weights: r.weights.clone(),
    };
    raw.validate("net")
        .map_err(|_| bad("invalid saved screw net"))?;
    convert::surface_of(&raw)
}

fn net_record(net: &BSplineSurface) -> Result<r::NurbsSurfaceRecord> {
    let raw = convert::surface_record(net)?;
    Ok(r::NurbsSurfaceRecord {
        u_degree: raw.u_degree,
        v_degree: raw.v_degree,
        u_count: raw.u_count,
        v_count: raw.v_count,
        u_knots: raw.u_knots,
        v_knots: raw.v_knots,
        points: raw.points,
        weights: raw.weights,
    })
}

impl ProceduralSweep {
    /// Certifies an existing screw net against this exact definition and attaches
    /// the definition to the returned surface. This is the same bounded
    /// reconstruction and interval proof used when restoring a saved record.
    /// Call before face construction so subsequent reversals and parameter edits
    /// carry the definition map together with the net.
    ///
    /// # Errors
    /// Refuses non-screw definitions, malformed or oversized nets, unsupported
    /// sections and any net relationship not established by the certificate.
    pub fn certify_on_net(&self, net: &BSplineSurface) -> Result<Surface> {
        Self::from_record(&self.to_record(net)?)
    }

    /// Exports this screw definition and its actual net, retaining every raw coefficient.
    ///
    /// # Errors
    /// A general-path definition has no screw record; malformed internal data is refused.
    pub fn to_record(&self, net: &BSplineSurface) -> Result<r::ProceduralSweepRecord> {
        let Motion::Screw(motion) = &self.motion else {
            return Err(SolidError::Unsupported {
                operation: OP,
                reason: "a general-path sweep has no screw-definition record",
            });
        };
        let law = motion.law().map(|law| r::RadialLawRecord {
            direction: law.direction().to_array(),
            angles: law.angles().to_vec(),
            offsets: law.offsets().to_vec(),
        });
        let offset = self
            .offset
            .as_ref()
            .map(|offset| -> Result<_> {
                Ok(r::ScrewOffsetRecord {
                    source: curve_record(&offset.source)?,
                    signed_distance: offset.distance,
                    approximation_bound: offset.bound,
                })
            })
            .transpose()?;
        Ok(r::ProceduralSweepRecord {
            definition: r::SweepDefinitionRecord::Screw {
                profile: curve_record(&self.profile)?,
                motion: r::ScrewMotionRecord {
                    origin: motion.origin().to_array(),
                    axis: motion.axis().to_array(),
                    pitch: motion.pitch(),
                    law,
                },
                offset,
            },
            net: net_record(net)?,
            stations: self.stations.clone(),
            halves: self.half_angles().to_vec(),
            bound: self.bound,
            map_a: self.map.a,
            map_b: self.map.b,
            swapped: self.map.swapped,
        })
    }

    /// [`ProceduralSweep::to_record`] over the face box `uv` (in the net's own parameters):
    /// the same profile, motion and law, with only the stations and half angles of the spans
    /// the box's turns cross, the net's control points over those spans and the bound certified
    /// for that piece. A face cut from a long wall then carries its own turns, not the whole wall's. A
    /// wall the piece would not be the same surface of in the same parameters (an offset
    /// wall, a remapped turn parameter, a net not on its stations) goes whole.
    ///
    /// # Errors
    /// Those of [`ProceduralSweep::to_record`]; a net whose counts do not hold together.
    pub fn to_record_over(
        &self,
        net: &BSplineSurface,
        uv: &Extent2d,
    ) -> Result<r::ProceduralSweepRecord> {
        restricted(self.to_record(net)?, uv)
    }

    /// Reconstructs a saved screw surface and re-certifies its actual net against its
    /// exact definition. A claimed bound smaller than the newly established bound is
    /// replaced by the conservative certified bound; it never authorises net evaluation.
    ///
    /// # Errors
    /// Refuses malformed data, unsupported offset sources, singular maps, oversized
    /// records and nets whose relation to the definition cannot be certified.
    pub fn from_record(record: &r::ProceduralSweepRecord) -> Result<Surface> {
        let (mut definition, net) = Self::proved(record, false)?;
        if definition.offset.is_none() {
            definition.bound = record.bound.max(definition.bound);
        }
        let mut result = Surface::from(net);
        result.set_sweep_definition(definition);
        Ok(result)
    }

    /// The definition and net a saved screw record holds, the definition's bound the
    /// certificate of the net against it alone, the record's claimed bound no operand.
    fn proved(
        record: &r::ProceduralSweepRecord,
        from_label: bool,
    ) -> Result<(Self, BSplineSurface)> {
        if !record.bound.is_finite()
            || record.bound <= 0.0
            || record.stations.len() < 2
            || record.stations.len() as f64 > MAX_STATIONS + 1.0
            || record.halves.len() != record.stations.len().saturating_sub(1)
            || !record
                .map_a
                .iter()
                .chain(&record.map_b)
                .all(|x| x.is_finite())
            || record.map_b.contains(&0.0)
        {
            return Err(bad("invalid saved screw metadata"));
        }
        let r::SweepDefinitionRecord::Screw {
            profile,
            motion,
            offset,
        } = &record.definition;
        let profile = curve(profile)?;
        let law = motion
            .law
            .as_ref()
            .map(|law| {
                if law.angles.len() > MAX_LAW || law.offsets.len() > MAX_LAW {
                    return Err(bad("saved radial law exceeds its budget"));
                }
                RadialLaw::new(
                    Vec3::from(law.direction),
                    law.angles.clone(),
                    law.offsets.clone(),
                )
            })
            .transpose()?;
        let saved_axis = Vec3::from(motion.axis);
        // The writer stores the already-normalized axis. Re-normalizing it on
        // read changes valid coefficients by an ulp, so preserve its bits after
        // proving the stored vector fits the normalization-rounding invariant.
        // Three squares, two sums, sqrt, reciprocal and three component products,
        // with outward-rounded recomputation of the squared norm, fit gamma_32.
        // Inputs outside this bound are not certified outputs of that normalizer.
        let q = Ivl::from(saved_axis.x) * Ivl::from(saved_axis.x)
            + Ivl::from(saved_axis.y) * Ivl::from(saved_axis.y)
            + Ivl::from(saved_axis.z) * Ivl::from(saved_axis.z);
        let g = gamma(32);
        let limit = Ivl::checked(g, g).hi;
        if !q.lo.is_finite() || !q.hi.is_finite() || (q - Ivl::from(1.0)).mag() > limit {
            return Err(bad("saved screw axis is not a certified normalized axis"));
        }
        let mut motion =
            ScrewMotion::new(Vec3::from(motion.origin), saved_axis, motion.pitch, law)?;
        motion.axis = saved_axis;
        let mut definition =
            Self::create(&profile, motion.clone(), &record.stations, &record.halves)?;
        if let Some(offset) = offset {
            if !offset.signed_distance.is_finite()
                || !offset.approximation_bound.is_finite()
                || offset.approximation_bound < 0.0
                || motion.law().is_some()
            {
                return Err(bad("invalid saved screw offset source"));
            }
            let mut source = OffsetProfile {
                source: curve(&offset.source)?,
                distance: offset.signed_distance,
                bound: 0.0,
            };
            source.bound = source.certify(&profile, &motion)?;
            definition.invalidate_runtime_allowance();
            definition.offset = Some(source);
        }
        definition.invalidate_runtime_allowance();
        definition.map = SweepMap {
            a: record.map_a,
            b: record.map_b,
            swapped: record.swapped,
        };
        let net = net(&record.net)?;
        if definition.offset.is_some() {
            // Offset walls may have refined net cuts without changing the original
            // screw stations. Rebuild the certificate from the actual saved net;
            // a claimed record bound is never an operand in this proof.
            let pieces = super::refined_net::saved_reference_pieces(&definition, &net)?;
            definition.bound = super::refined_net::certify_refined(&definition, &net, pieces)?;
        } else {
            let expected =
                screw_net_with_half_angles(&profile, &motion, &record.stations, &record.halves)?;
            // A wall's saved net is on its regenerated net's own basis (the same knots,
            // read through an identity map, transposed when swapped) unless it was cut or
            // reparametrized. On one basis their control nets bound their distance span
            // by span; any other net is refined to Bezier cells against the regenerated one.
            let (a, b, swapped) = (record.map_a, record.map_b, record.swapped);
            let discrepancy = if same_basis(&net, &expected, a, b, swapped)? {
                same_basis_net_distance(&net, &expected, swapped)?
            } else {
                mapped_clamped_net_distance(&net, &expected, a, b, swapped)?
            };
            // A label may accompany a foreign net. Promote only when the discrepancy
            // fits within the regenerated wall's own construction bound.
            if from_label && (!discrepancy.is_finite() || discrepancy > definition.bound) {
                return Err(bad("a screw label does not describe this net"));
            }
            // The constructor stored `certify()` as the bound, and the certificate reads the
            // profile, motion, stations and half angles alone (not the map set since, and
            // there is no offset here): the same value, not derived twice
            let certified = (Ivl::from(definition.bound) + Ivl::from(discrepancy)).hi;
            if !certified.is_finite() {
                return Err(bad("saved screw net error is not certified finite"));
            }
            definition.bound = certified;
        }
        Ok((definition, net))
    }
}

/// `whole` restricted to the stations `t_i0 <= .. <= t_i1` whose spans hold the face box
/// `uv`'s turns, `i0` the last station at or below the box and `i1` the first at or above it,
/// and its half angles and net controls over them. The record is kept whole where that is not
/// the same wall in the same parameters: an offset wall (its net is refined independently of
/// its stations), a map that does not take the net's turn parameter to the definition's as
/// the identity, or turn knots that are not the stations (triple at the ends, double
/// between, degree 2).
///
/// **Why it is the same surface.** The wall's definition on a span reads only that span's two
/// stations and nominal half angle ([`ProceduralSweep::turn_at`]) and the motion and law,
/// which are absolute in the turn angle, so the restricted definition is identical on the
/// kept spans. On the net, a station is a knot of multiplicity 2 in degree 2: there the net
/// interpolates its control point, and the spans on either side read disjoint control points
/// but that one. The control points `2 i0 ..= 2 i1` with the knots
/// `t_i0 (3), t_i0+1 (2), .., t_i1 (3)` are then the same piecewise rational map over
/// `[t_i0, t_i1]`, every number copied, in the same parameters: every point, pcurve and name
/// on the face reads as it did. The box lies within `[t_i0, t_i1]` by the choice of `i0` and
/// `i1`, compared on the knots themselves.
///
/// **The bound.** Not the whole wall's, inherited: the piece's own certificate
/// ([`ProceduralSweep::proved`], the proof [`ProceduralSweep::from_record`] reads it back
/// with), the definition on the kept stations certified ([`ProceduralSweep::certify`]) plus
/// the kept net's enclosed distance from the net regenerated on those stations, so the bound
/// is sound whatever the whole wall's was. Against the whole wall's certificate: each term of
/// `certify` (the largest half angle, the law's largest change per span, the floor's largest
/// turn) is a largest over the stations, here over fewer of them, so none is larger; the kept
/// net is the whole net's own coefficients on the kept spans, and the regenerated one differs
/// from the whole regenerated net's only at the piece's last station, where the regeneration
/// places the end of the motion as its cap rather than turning the point (a rounding of the
/// point, which the floor's smaller largest turn exceeds). The regression test checks every
/// piece's certificate against its whole wall's.
fn restricted(whole: r::ProceduralSweepRecord, uv: &Extent2d) -> Result<r::ProceduralSweepRecord> {
    let r::SweepDefinitionRecord::Screw { offset, .. } = &whole.definition;
    let identity = whole.map_a.get(1) == Some(&0.0) && whole.map_b.get(1) == Some(&1.0);
    if offset.is_some() || !identity {
        return Ok(whole);
    }
    let n = &whole.net;
    let (u_degree, v_degree) = (n.u_degree, n.v_degree);
    let (degree, knots, [lo, hi]) = if whole.swapped {
        (n.u_degree, &n.u_knots, [uv.u_min(), uv.u_max()])
    } else {
        (n.v_degree, &n.v_knots, [uv.v_min(), uv.v_max()])
    };
    let st = &whole.stations;
    let last = st.len().saturating_sub(1);
    let pattern = |stations: &[f64]| -> Vec<f64> {
        let end = stations.len().saturating_sub(1);
        stations
            .iter()
            .enumerate()
            .flat_map(|(i, &t)| std::iter::repeat_n(t, if i == 0 || i == end { 3 } else { 2 }))
            .collect()
    };
    let on_stations = |knots: &[f64]| {
        let expected = pattern(st);
        knots.len() == expected.len()
            && knots
                .iter()
                .zip(&expected)
                .all(|(a, b)| a.to_bits() == b.to_bits())
    };
    if degree != 2 || last == 0 || !on_stations(knots) {
        return Ok(whole);
    }
    let i0 = st
        .partition_point(|&t| t <= lo)
        .saturating_sub(1)
        .min(last - 1);
    let i1 = st.partition_point(|&t| t < hi).max(i0 + 1).min(last);
    if i0 == 0 && i1 == last {
        return Ok(whole);
    }
    let stations = st
        .get(i0..=i1)
        .ok_or_else(|| bad("a face's turns are past its wall's stations"))?
        .to_vec();
    let halves = whole
        .halves
        .get(i0..i1)
        .ok_or_else(|| bad("a face's turns are past its wall's half angles"))?
        .to_vec();
    let rows = usize::try_from(n.u_count).map_err(|_| bad("a screw net's count"))?;
    let columns = usize::try_from(n.v_count).map_err(|_| bad("a screw net's count"))?;
    let kept = |k: usize| k >= 2 * i0 && k <= 2 * i1;
    let cell = |at: usize| {
        let (i, j) = (at.checked_div(columns)?, at.checked_rem(columns)?);
        Some(if whole.swapped { kept(i) } else { kept(j) })
    };
    if n.points.len() != rows.saturating_mul(columns)
        || n.weights
            .as_ref()
            .is_some_and(|w| w.len() != n.points.len())
    {
        return Err(bad("a screw net's points are not its counts"));
    }
    let pick = |at: usize| cell(at).unwrap_or(false);
    let points = n
        .points
        .iter()
        .enumerate()
        .filter(|&(at, _)| pick(at))
        .map(|(_, p)| *p)
        .collect();
    let weights = n.weights.as_ref().map(|w| {
        w.iter()
            .enumerate()
            .filter(|&(at, _)| pick(at))
            .map(|(_, w)| *w)
            .collect()
    });
    let count = u32::try_from(2 * (i1 - i0) + 1).map_err(|_| bad("a screw net's count"))?;
    let knots = pattern(&stations);
    let (u_count, v_count, u_knots, v_knots) = if whole.swapped {
        (count, n.v_count, knots, n.v_knots.clone())
    } else {
        (n.u_count, count, n.u_knots.clone(), knots)
    };
    let mut part = r::ProceduralSweepRecord {
        net: r::NurbsSurfaceRecord {
            u_degree,
            v_degree,
            u_count,
            v_count,
            u_knots,
            v_knots,
            points,
            weights,
        },
        stations,
        halves,
        ..whole
    };
    part.bound = ProceduralSweep::proved(&part, false)?.0.bound;
    Ok(part)
}

const OP_ADOPT: &str = "surface::procedural_sweep::record::adopt_sweeps";

/// A radial law's numbers.
#[derive(Debug, Clone, PartialEq)]
pub struct LawRecord {
    /// The unit direction, square to the axis.
    pub direction: [f64; 3],
    /// The angles, radians of turn, strictly ascending.
    pub angles: Vec<f64>,
    /// The offset at each angle.
    pub offsets: Vec<f64>,
}

/// A screw-swept wall's definition: [`ProceduralSweep`] with a screw motion, field for field.
#[derive(Debug, Clone, PartialEq)]
pub struct SweepRecord {
    /// The profile, as stored.
    pub profile: raw::NurbsCurveRecord,
    /// A point of the axis.
    pub origin: [f64; 3],
    /// The unit axis.
    pub axis: [f64; 3],
    /// The rise per turn, signed (positive is right-handed about the axis).
    pub pitch: f64,
    /// The radial law, if any.
    pub law: Option<LawRecord>,
    /// The net's stations across the turns, radians.
    pub stations: Vec<f64>,
    /// Each span's half angle.
    pub halves: Vec<f64>,
    /// The map's terms `(a, b, swapped)` ([`ProceduralSweep::definition_map`]).
    pub map: ([f64; 2], [f64; 2], bool),
    /// The bound the kernel held.
    pub bound: f64,
}

fn arr(p: Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// The definition of the wall `surface` is the net of, live or as its label, when it is a
/// screw-swept wall's ([`Surface::kept_sweep`] with a screw motion); `None` for any other surface
/// (a path sweep keeps its walls as their nets in a record).
///
/// # Errors
///
/// Those of reading the profile.
pub fn face_sweep(k: &Kernel, surface: &Surface) -> Result<Option<SweepRecord>> {
    let Some(d) = surface.kept_sweep() else {
        return Ok(None);
    };
    // A label is checked against its net before the record names the net by it: an edit of
    // the net in place that kept the label (a span added at an end) leaves the net alone.
    if d.is_label() && !agrees(k, surface, d).unwrap_or(false) {
        return Ok(None);
    }
    if d.is_normal_offset() {
        return Ok(None);
    }
    let Motion::Screw(m) = d.motion() else {
        return Ok(None);
    };
    Ok(Some(SweepRecord {
        profile: convert::curve_record(d.profile())?,
        origin: arr(m.origin()),
        axis: [m.axis().x, m.axis().y, m.axis().z],
        pitch: m.pitch(),
        law: m.law().map(|l| LawRecord {
            direction: [l.direction().x, l.direction().y, l.direction().z],
            angles: l.angles().to_vec(),
            offsets: l.offsets().to_vec(),
        }),
        stations: d.stations().to_vec(),
        halves: d.half_angles().to_vec(),
        map: d.definition_map(),
        bound: d.bound(),
    }))
}

/// The definition a record holds, rebuilt as a wall's label ([`ProceduralSweep::is_label`]): the
/// same checks as [`ProceduralSweep::create`]'s, its bound the record's (a label's is never read
/// as one, so it is not proved again).
///
/// # Errors
///
/// `InvalidInput` for a map whose terms are not finite or whose scales are nought, or a bound
/// that is not finite and nonnegative; those of rebuilding the profile, the motion and the law,
/// and of [`ProceduralSweep::create`]'s checks.
pub fn sweep_of(r: &SweepRecord) -> Result<ProceduralSweep> {
    let law = match &r.law {
        Some(l) => Some(RadialLaw::new(
            Vec3::new(l.direction[0], l.direction[1], l.direction[2]),
            l.angles.clone(),
            l.offsets.clone(),
        )?),
        None => None,
    };
    let motion = ScrewMotion::new(
        Point3::new(r.origin[0], r.origin[1], r.origin[2]),
        Vec3::new(r.axis[0], r.axis[1], r.axis[2]),
        r.pitch,
        law,
    )?;
    let (a, b, swapped) = r.map;
    let finite = a.iter().chain(&b).all(|x| x.is_finite()) && b.iter().all(|&x| x != 0.0);
    if !finite {
        return Err(SolidError::invalid_input(
            OP_ADOPT,
            "a sweep's map has finite terms and non-zero scales",
        ));
    }
    if !(r.bound.is_finite() && r.bound >= 0.0) {
        return Err(SolidError::invalid_input(
            OP_ADOPT,
            "a sweep's bound is finite and nonnegative",
        ));
    }
    let mut sweep = ProceduralSweep::checked(
        &convert::curve_of(&r.profile)?,
        motion,
        &r.stations,
        &r.halves,
    )?;
    sweep.map = SweepMap { a, b, swapped };
    sweep.bound = r.bound;
    sweep.make_label();
    Ok(sweep)
}

/// Whether the net `net` answers to `sweep` where both are known to meet: at the corners and the
/// middle of the net's domain, the net and the definition are within the bound (with the
/// coordinates' rounding). A net of another wall fails it; a check, not a proof, that keeps a
/// record's definition from riding on a net it does not describe.
fn agrees(k: &Kernel, net: &Surface, sweep: &ProceduralSweep) -> Result<bool> {
    let SurfaceKind::BSpline(spline) = net.kind() else {
        return Ok(false);
    };
    let d = spline.natural_uv_domain();
    let (u, v) = (d.u_interval(), d.v_interval());
    let mid = |i: crate::geom::extent1d::Extent1d| 0.5 * (i.min() + i.max());
    for uv in [
        Point2::new(u.min(), v.min()),
        Point2::new(u.max(), v.min()),
        Point2::new(u.min(), v.max()),
        Point2::new(u.max(), v.max()),
        Point2::new(mid(u), mid(v)),
    ] {
        let b = net.evaluate_point(k, uv)?;
        let s = sweep.evaluate_definition_point(uv)?;
        let scale = 1.0 + b.x.abs().max(b.y.abs()).max(b.z.abs());
        if !((b - s).length() <= sweep.bound + 1e-12 * scale) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Certifies a standard screw wall before using its exact definition in an offset operation.
/// The caller supplies the operation's own copy of the surface. Its net and parameters stay
/// in place. A regular import leaves the label inert.
///
/// Returns whether the surface's definition was promoted. A nonmatching or malformed label is a
/// typed refusal and leaves the surface unchanged.
pub(crate) fn reactivate_screw_label(surface: &mut Surface) -> Result<bool> {
    let Some(sweep) = surface
        .kept_sweep()
        .filter(|sweep| (sweep.is_label() || sweep.has_net_boundary()) && sweep.screw().is_some())
    else {
        return Ok(false);
    };
    let SurfaceKind::BSpline(net) = surface.kind() else {
        return Ok(false);
    };
    let (sweep, _) = ProceduralSweep::proved(&sweep.to_record(net)?, true)?;
    surface.set_sweep_definition(sweep);
    Ok(true)
}

/// Give the faces `faces` (each by its id in `b`) the definitions their record holds: each
/// face's surface, a B-spline net, carries its wall's definition again as its label
/// ([`sweep_of`]), which no evaluation reads. A face
/// whose surface is not a plain B-spline, or whose net does not agree with the definition (a
/// record whose definition belongs to another net), keeps its net alone: the face is valid as
/// it is, and is never refused.
///
/// # Errors
///
/// `InvalidInput` for a face `b` does not have.
pub fn adopt_sweeps(k: &Kernel, b: &mut Brep, faces: &[(FaceId, SweepRecord)]) -> Result<()> {
    for (face, record) in faces {
        let face = *face;
        // A definition that does not rebuild, or a net it does not describe, leaves the face on
        // its net, which is the face's geometry either way.
        let Ok(sweep) = sweep_of(record) else {
            continue;
        };
        let takes = match b.face(face)?.surface.as_ref() {
            Some(surface) => {
                matches!(surface.kind(), SurfaceKind::BSpline(_))
                    && surface.procedural_definition().is_none()
                    && surface.kept_sweep().is_none()
                    && agrees(k, surface, &sweep).unwrap_or(false)
            }
            None => false,
        };
        // The label goes on the face's own surface, in place: the net, its caches and its
        // trims stay exactly as they are (a copy of the surface would refit its knots).
        if takes {
            if let Some(surface) = b.face_mut(face)?.surface.as_mut() {
                surface.set_sweep_definition(sweep);
            }
        }
    }
    Ok(())
}

/// Expand the half angle saved by the older, uniform screw record. It reused one piece's
/// rounded half angle throughout a joined chart. On an earlier piece the rounding can exceed
/// the scale of just that piece, even when it fits the full chart that supplied the scalar.
/// Keep every half angle that already passes the local rule. When the full chart accounts
/// for the discrepancy, the others take their span's own half angle. The rebuilt definition
/// still has to pass the local check and certify the saved net again.
#[must_use]
pub fn legacy_half_angles(stations: &[f64], half: f64) -> Vec<f64> {
    let count = stations.len().saturating_sub(1);
    if count as f64 > MAX_STATIONS {
        return Vec::new();
    }
    let nominal = || vec![half; count];
    let (Some(&first), Some(&last)) = (stations.first(), stations.last()) else {
        return nominal();
    };
    if !half.is_finite()
        || half <= 0.0
        || half > super::MAX_HALF_ANGLE
        || stations.iter().any(|x| !x.is_finite())
    {
        return nominal();
    }
    let scale = first.abs().max(last.abs()).max(2.0 * half);
    let error = |a, b| (Ivl::from(b) - Ivl::from(a) - Ivl::from(2.0 * half)).mag();
    if stations
        .windows(2)
        .any(|p| !matches!(*p, [a, b] if a < b && error(a, b) <= gamma(16) * scale))
    {
        return nominal();
    }
    stations
        .windows(2)
        .filter_map(|pair| {
            let [a, b] = *pair else { return None };
            let local = a.abs().max(b.abs()).max(2.0 * half);
            Some(if error(a, b) <= gamma(16) * local {
                half
            } else {
                (b - a) * 0.5
            })
        })
        .collect()
}
