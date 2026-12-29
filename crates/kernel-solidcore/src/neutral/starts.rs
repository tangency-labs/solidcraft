//! Where the kernel starts to solve a round's sections, for a round read whose stated feet are not
//! on the stations of its net.
//!
//! The model says where a section meets a support only for a reader to start from: a foot may be
//! missing, a line, or on knots of its own. solidcore's record keeps both feet on one row of knots,
//! its stations, and its proof takes the net piece by piece between them. So the stations are the
//! net's own knots along the spine, taken through the map. The net's rail, its line at 0 or 1 across
//! the section, is where the section meets the support but for the net's own error, so each foot
//! starts there. A net that has no such line is started from the stated foot. One stated farther
//! from the rail than the ball is large is another branch of the round, and refused.
//!
//! Nothing here is taken for true. The kernel solves each section from these places and proves the
//! net against what it finds, or the definition is lost.

use cad_geom::vec_geom::Vec3Geom;
use solidcore_record::Vec3;
use solidcore_record::brep::Surface;
use solidcore_record::brep::blend::{NurbsCurveRecord, NurbsSurfaceRecord};
use solidcraft_kernel_api::neutral as model;
use solidcraft_kernel_api::neutral::definition::UvMap;
use solidcraft_kernel_services::brep::eval::{CurveEval, SurfaceEval};

use super::cover::nearest;
use super::define::{Stated, run};
use super::rebuild::{RECEIVED, foot_points, spline};
use crate::placement::Rigid;

/// How far a net's rail may end short of a support's edge, of its range across.
const ACROSS: f64 = 1e-9;

/// A round's net, to ask where its sections are.
pub(super) struct Rails<'a> {
    pub(super) net: &'a NurbsSurfaceRecord,
    pub(super) map: UvMap,
    /// From where the definition is to where the net is.
    pub(super) placed: Option<Rigid>,
}

/// The rounding of `offset + scale k` and of a knot that is to be it.
fn rounding(m: &UvMap, k: f64) -> f64 {
    8.0 * f64::EPSILON * (m.offset[0].abs() + (m.scale[0] * k).abs())
}

impl Rails<'_> {
    /// The net's knots along the spine and its degree there.
    fn along(&self) -> (&[f64], u32) {
        if self.map.swapped { (&self.net.v_knots, self.net.v_degree) } else { (&self.net.u_knots, self.net.u_degree) }
    }

    /// The net's knots along the spine by the spine's parameter, each once and rising, with their
    /// rounding.
    fn row(&self) -> Stated<Vec<(f64, f64)>> {
        let (knots, p) = self.along();
        let p = p as usize;
        let own = knots.len().checked_sub(p).and_then(|n| knots.get(p..n)).ok_or_else(|| "its net has no domain".to_owned())?;
        let mut row: Vec<(f64, f64)> = own.iter().map(|k| (self.map.offset[0] + self.map.scale[0] * k, rounding(&self.map, *k))).collect();
        if self.map.scale[0] < 0.0 {
            row.reverse();
        }
        row.dedup_by(|a, b| a.0 == b.0);
        Ok(row)
    }

    /// The round's stations: the net's knots, and where one of the spine's or the law's is that knot
    /// but for the rounding of the map, that one to the bit.
    pub(super) fn stations(&self, of: &[&NurbsCurveRecord]) -> Stated<Vec<f64>> {
        let mut row: Vec<f64> = self.row()?.into_iter().map(|(t, near)| of.iter().find_map(|c| nearest(&c.knots, t, near)).unwrap_or(t)).collect();
        row.dedup();
        if row.len() >= 2 && row.windows(2).all(|w| matches!(w, [a, b] if a < b)) {
            Ok(row)
        } else {
            Err("its net's knots are no row of its spine's parameters".into())
        }
    }

    /// Whether the two `feet` are on the net's stations as they stand: on one row of knots, over all
    /// of the net, with one at each of the net's inner knots and none between. Where the net itself
    /// starts and ends, inside a span of theirs, is no station and need not be.
    pub(super) fn hold(&self, feet: [&model::Pcurve; 2]) -> bool {
        let knots = |f: &model::Pcurve| match f {
            model::Pcurve::Nurbs(n) | model::Pcurve::NurbsWeighted(n) => {
                let mut knots = n.knots.clone();
                knots.dedup();
                Some(knots)
            }
            _ => None,
        };
        let ([Some(a), Some(b)], Ok(row)) = (feet.map(knots), self.row()) else { return false };
        let (Some((from, near)), Some((to, _))) = (row.first(), row.last()) else { return false };
        let places: Vec<f64> = row.iter().map(|x| x.0).collect();
        let over = matches!((a.first(), a.last()), (Some(x), Some(y)) if *x <= from + near && *y >= to - near);
        a == b
            && a.is_sorted()
            && over
            && row.iter().skip(1).take(row.len().saturating_sub(2)).all(|(t, near)| nearest(&a, *t, *near).is_some())
            && a.iter().filter(|t| from < *t && *t < to).all(|t| nearest(&places, *t, *near).is_some())
    }

    /// Where the section of each of `stations` meets support `i`, on the net, where the definition is.
    fn rail(&self, i: usize, stations: &[f64]) -> Option<Vec<Vec3>> {
        let (offset, scale) = (self.map.offset, self.map.scale);
        let across = (i as f64 - offset[1]) / scale[1];
        let on = SurfaceEval::new(&spline(self.net)).ok()?;
        let inside = |knots: &[f64], degree: u32, x: f64, near: f64| {
            let [a, b] = run(knots, degree, 0.0, 1.0).ok()?;
            (x >= a - near * (b - a) && x <= b + near * (b - a)).then(|| x.max(a).min(b))
        };
        let (knots, p) = self.along();
        let (over, q) = if self.map.swapped { (&self.net.u_knots, self.net.u_degree) } else { (&self.net.v_knots, self.net.v_degree) };
        let across = inside(over, q, across, ACROSS)?;
        let at = |t: &f64| {
            let s = inside(knots, p, (t - offset[0]) / scale[0], ACROSS)?;
            let p = on.point(if self.map.swapped { [across, s] } else { [s, across] })?;
            Some(match &self.placed {
                None => p,
                Some(m) => {
                    let (r, d) = (m.rotation, [p.x - m.translation[0], p.y - m.translation[1], p.z - m.translation[2]]);
                    let back = |j: usize| r[0][j] * d[0] + r[1][j] * d[1] + r[2][j] * d[2];
                    Vec3::from([back(0), back(1), back(2)])
                }
            })
        };
        stations.iter().map(at).collect()
    }

    /// The foot on support `i`, of the surface `on`, from each of `stations` straight to the next, in
    /// the parameters of `on`: by the net's rail, or where `stated` is. `size`: how large the
    /// section is.
    pub(super) fn foot(&self, i: usize, on: &Surface, stated: Option<&model::Pcurve>, stations: &[f64], size: f64) -> Stated<model::Pcurve> {
        let lost = || "where its section meets a support could not be followed on it".to_owned();
        let surface = SurfaceEval::new(on).map_err(|_| lost())?;
        // An analytic surface goes on; a net ends.
        let knots = match on {
            Surface::Spline { u_knots, v_knots, .. } | Surface::RationalSpline { u_knots, v_knots, .. } => Some([u_knots, v_knots]),
            _ => None,
        };
        let period = surface.domain().period;
        let ends = |i: usize| knots.and_then(|k| Some([*k[i].first()?, *k[i].last()?]));
        let stated = stated.map(|f| places(f, stations)).transpose()?;
        let rail = self.rail(i, stations);
        let mut points: Vec<[f64; 2]> = Vec::with_capacity(stations.len());
        for j in 0..stations.len() {
            let near = points.last().copied();
            let place = rail.as_ref().and_then(|r| r.get(j)).copied();
            let by_net = || {
                let p = place?;
                // Both nets may be that far off the surface they are.
                let mut uv = surface.project(p, near, 2.0 * RECEIVED)?;
                if let Some(last) = near {
                    for i in 0..2 {
                        if let Some(turn) = period[i] {
                            uv[i] += turn * ((last[i] - uv[i]) / turn).round();
                        }
                    }
                }
                Some(uv)
            };
            let Some(uv) = stated.as_ref().and_then(|s| s.get(j)).copied() else {
                points.push(by_net().ok_or_else(no_foot)?);
                continue;
            };
            let held: [f64; 2] = std::array::from_fn(|i| ends(i).map_or(uv[i], |[a, b]| uv[i].max(a).min(b)));
            if let Some(p) = place {
                let (s, su, sv) = surface.derivs(held[0], held[1]).ok_or_else(lost)?;
                let far = s.distance(p) + (uv[0] - held[0]).abs() * su.length() + (uv[1] - held[1]).abs() * sv.length();
                if !(far <= size) {
                    return Err(format!("its section is stated to meet a support {far} mm from where its net does, on another branch of it"));
                }
            }
            let of_net = if place.is_some() { by_net() } else { None };
            points.push(of_net.or((held == uv).then_some(uv)).ok_or_else(lost)?);
        }
        // A foot that is on a knot of its support at a station has to start on it: the kernel takes the
        // support's piece to each side of the station from there.
        for i in 0..2 {
            let Some((knots, [a, b])) = knots.and_then(|k| k.get(i).copied()).zip(ends(i)) else { continue };
            points.iter_mut().for_each(|p| p[i] = nearest(knots, p[i], ACROSS * (b - a)).unwrap_or(p[i]));
        }
        // Followed over the seam of a net closed on itself, a foot is brought back whole turns over it.
        for i in 0..2 {
            let (Some([a, b]), Some(turn)) = (ends(i), period[i]) else { continue };
            let (lo, hi) = points.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| (lo.min(p[i]), hi.max(p[i])));
            let by = turn * ((0.5 * (a + b) - 0.5 * (lo + hi)) / turn).round();
            points.iter_mut().for_each(|p| p[i] = (p[i] + by).max(a).min(b));
        }
        let (Some(first), Some(last)) = (stations.first(), stations.last()) else { return Err(lost()) };
        let knots = [&[*first], stations, &[*last]].concat();
        Ok(model::Pcurve::Nurbs(model::NurbsPcurve { degree: 1, knots, points, weights: None }))
    }
}

pub(super) fn no_foot() -> String {
    "it does not say where its section meets a support, where solidcore starts from, and its net does not either".into()
}

/// Where `foot` is at each of `stations`, and past its ends at its end.
fn places(foot: &model::Pcurve, stations: &[f64]) -> Stated<Vec<[f64; 2]>> {
    let lost = || "where its section meets a support could not be followed on it".to_owned();
    if let model::Pcurve::Line { origin, direction } = foot {
        return Ok(stations.iter().map(|t| [origin[0] + t * direction[0], origin[1] + t * direction[1]]).collect());
    }
    let (n, weighted) = foot_points(foot)?;
    let curve = super::rebuild::flat(n, weighted)?;
    let [a, b] = run(&n.knots, n.degree, 0.0, 1.0)?;
    let eval = CurveEval::new(&curve).map_err(|_| lost())?;
    stations.iter().map(|t| eval.point(t.max(a).min(b)).map(|p| [p.x, p.y]).ok_or_else(lost)).collect()
}
