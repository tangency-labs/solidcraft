//! Points on every face of a body, each with the area it stands for ([`Body::area_samples`],
//! main's kernel's): the midpoint rule over each face's trimmed parameter box, on scx's own
//! trims and surfaces (`scx_bodyq::trimmed_face`). No mesh.

use scx_num::domain::ParamDomain;
use scx_num::vector2d::Point2;
use scx_nurbs::Approach;
use solidcraft_kernel_api::{AreaSample, AreaSamples};

use crate::body::bodyq_error;
use crate::{Body, KernelError, Result};

/// The most times the spacing is coarsened to keep within the points asked for.
const SPACING_ROUNDS: usize = 40;

/// Points a side of [`Sampled::lengths`]' grid: the corners and middle of the box and the quarters
/// between, so a surface whose derivative peaks inside the box is read there too.
const LENGTH_GRID: u32 = 9;

const WHAT: &str = "area samples";

/// One face, its trims and its surface.
struct Sampled<'a> {
    trims: scx_bodyq::TrimmedFace<'a>,
    surface: &'a scx_surface::Surface,
}

/// `uv` in the surface's domain: a trim's parameters may stray from it by a rounding.
fn clamped(surface: &scx_surface::Surface, uv: Point2) -> Point2 {
    let domain = surface.domain();
    let within = |d: ParamDomain, x: f64| match d {
        ParamDomain::Bounded(e) => x.max(e.min()).min(e.max()),
        ParamDomain::AtLeast { from, .. } => x.max(from),
        ParamDomain::AtMost { to, .. } => x.min(to),
        ParamDomain::Periodic { .. } | ParamDomain::Unbounded => x,
    };
    Point2::new(within(domain.u, uv.x), within(domain.v, uv.y))
}

/// Why a face gives no points.
enum Unread {
    /// scx can't open, cut or evaluate it.
    Unsampled,
    /// The whole question ends.
    Ends(KernelError),
}

fn unread(e: scx_bodyq::BodyqError) -> Unread {
    use scx_bodyq::BodyqError;
    match e {
        BodyqError::Cancelled => Unread::Ends(KernelError::Stopped(format!("{WHAT} cancelled"))),
        BodyqError::Exhausted { .. } => Unread::Ends(bodyq_error(WHAT, e)),
        _ => Unread::Unsampled,
    }
}

fn unless_stopped(stop: &crate::scx::CallStop) -> std::result::Result<(), Unread> {
    stop.check().map_err(|_| Unread::Ends(KernelError::Stopped(format!("{WHAT} cancelled"))))
}

/// `None` for a face that gives no points; an error that ends the whole question.
fn sampled<T>(made: std::result::Result<T, Unread>) -> Result<Option<T>> {
    match made {
        Ok(made) => Ok(Some(made)),
        Err(Unread::Unsampled) => Ok(None),
        Err(Unread::Ends(e)) => Err(e),
    }
}

impl Sampled<'_> {
    /// How long the face's box is on the surface across u and across v: the largest first
    /// derivative over a grid of the box, times the box's width. An estimate, taken only to choose
    /// how finely to cut the box.
    fn lengths(&self, stop: &crate::scx::CallStop) -> std::result::Result<[f64; 2], Unread> {
        let bounds = self.trims.uv_bounds();
        let (lo, hi) = (bounds.min(), bounds.max());
        let step = 1.0 / f64::from(LENGTH_GRID - 1);
        let mut most = [0.0_f64; 2];
        for i in 0..LENGTH_GRID {
            unless_stopped(stop)?;
            for j in 0..LENGTH_GRID {
                let uv = Point2::new(lo.x + f64::from(i) * step * (hi.x - lo.x), lo.y + f64::from(j) * step * (hi.y - lo.y));
                let jet = self.surface.jet::<1>(clamped(self.surface, uv), [Approach::Above; 2]);
                let (Some(du), Some(dv)) = (jet.get(1, 0), jet.get(0, 1)) else { return Err(Unread::Unsampled) };
                let (du, dv) = (du.length(), dv.length());
                if !(du.is_finite() && dv.is_finite()) {
                    return Err(Unread::Unsampled);
                }
                most = [most[0].max(du), most[1].max(dv)];
            }
        }
        Ok([most[0] * (hi.x - lo.x), most[1] * (hi.y - lo.y)])
    }

    /// The face's points, its box cut into `nu` strips across u and each strip's middle line, span
    /// by span inside the trims, into pieces no longer than the box over `nv`: the middle of each
    /// piece, with the strip's width times the piece's length times the area element there. Then
    /// the points of the trims, standing for no area, so that the edges and vertices are read.
    fn points(&self, [nu, nv]: [u32; 2], stop: &crate::scx::CallStop) -> std::result::Result<Vec<([f64; 3], f64)>, Unread> {
        let bounds = self.trims.uv_bounds();
        let (lo, hi) = (bounds.min(), bounds.max());
        let du = (hi.x - lo.x) / f64::from(nu);
        let longest = (hi.y - lo.y) / f64::from(nv);
        let mut budget = crate::scx::budget();
        let mut out = Vec::new();
        for i in 0..nu {
            let u = lo.x + (f64::from(i) + 0.5) * du;
            for span in self.trims.v_spans(u, &mut budget, stop).map_err(unread)? {
                let (a, b) = (span.min(), span.max());
                let pieces = ((b - a) / longest).ceil().max(1.0).min(f64::from(nv));
                let dv = (b - a) / pieces;
                for j in (0..nv).map(f64::from).take_while(|j| *j < pieces) {
                    unless_stopped(stop)?;
                    let s = self.trims.sample(Point2::new(u, a + (j + 0.5) * dv)).map_err(unread)?;
                    out.push(([s.point.x, s.point.y, s.point.z], s.jacobian * du * dv));
                }
            }
        }
        let along = nu.max(nv).saturating_mul(2).saturating_add(1).clamp(2, 257);
        let along = u16::try_from(along).unwrap_or(257);
        for uv in self.trims.boundary_samples(along, stop).map_err(unread)? {
            unless_stopped(stop)?;
            let p = self.surface.point(clamped(self.surface, uv));
            if ![p.x, p.y, p.z].iter().all(|c| c.is_finite()) {
                return Err(Unread::Unsampled);
            }
            out.push(([p.x, p.y, p.z], 0.0));
        }
        Ok(out)
    }
}

impl Body {
    /// Points on every face, about `spacing` apart, each with the area of its face it stands for,
    /// the spacing coarsened to keep to about `max` points at most: points of the faces' own
    /// surfaces inside their trims, exact, no mesh. The points of the trims come too, standing for
    /// no area and outside that count. A face scx can't open, cut or evaluate gives none and is
    /// listed as unsampled. Stops with the work over this thread.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] for a spacing that is not a length above zero or a `max` of zero;
    /// [`KernelError::Stopped`] for a stop; a mesh body; scx's work allowance spent.
    pub fn area_samples(&self, spacing: f64, max: usize) -> Result<AreaSamples> {
        if !(spacing.is_finite() && spacing > 0.0) || max == 0 {
            return Err(KernelError::Invalid(format!("{WHAT}: a spacing of {spacing} mm and at most {max} points")));
        }
        let body = self.scx()?;
        let stop = crate::scx::call_stop();
        let mut faces = Vec::with_capacity(self.face_count());
        for index in 0..self.face_count() {
            let id = self.face_id(index)?;
            let surface = body.face(id).ok_or_else(|| KernelError::Internal(format!("{WHAT}: no face {index}")))?.surface();
            let read = scx_bodyq::trimmed_face(body, id).map_err(unread).and_then(|trims| {
                let face = Sampled { trims, surface };
                face.lengths(&stop).map(|lengths| (face, lengths))
            });
            faces.push(sampled(read)?);
        }
        let lengths: Vec<[f64; 2]> = faces.iter().flatten().map(|(_, l)| *l).collect();
        let pieces = |length: f64, h: f64| (length / h).ceil().max(1.0).min(f64::from(u32::MAX));
        let total = |h: f64| lengths.iter().map(|[u, v]| pieces(*u, h) * pieces(*v, h)).sum::<f64>();
        let most = max as f64;
        // At a spacing as long as the longest face, every face is one piece.
        let longest = lengths.iter().flatten().fold(0.0_f64, |a, l| a.max(*l));
        // A face u by v long needs at least u v / h² pieces: the search starts where those reach `most`.
        let least: f64 = lengths.iter().map(|[u, v]| u * v).sum();
        let mut h = spacing.max((least / most).sqrt()).min(longest.max(spacing));
        for _ in 0..SPACING_ROUNDS {
            let n = total(h);
            if n <= most || h >= longest {
                break;
            }
            h = (h * (n / most).sqrt() * 1.02).min(longest);
        }
        let mut out = AreaSamples { spacing: h, points: Vec::new(), unsampled: Vec::new() };
        for (index, read) in faces.iter().enumerate() {
            let made = match read {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // whole, 1 to u32::MAX
                Some((face, [u, v])) => sampled(face.points([pieces(*u, h) as u32, pieces(*v, h) as u32], &stop))?,
                None => None,
            };
            match made {
                Some(made) if !made.is_empty() => out.points.extend(made.into_iter().map(|(point, area)| AreaSample { face: index, point, area })),
                _ => out.unsampled.push(index),
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use solidcraft_geom::prelude::*;
    use solidcraft_values::Vec3;

    use crate::{KernelError, box_solid};

    /// A box of 2 by 3 by 4 at a spacing of 0.45 is cut into ⌈2 / 0.45⌉ = 5, 7 and 9 pieces a side:
    /// 2 (5·7 + 5·9 + 7·9) = 286 points with an area. The midpoint rule on a plane gives each
    /// face's area and centre exactly, and the points of its trims take in its four corners.
    #[test]
    fn area_samples_cover_each_face_of_a_box_with_its_area() {
        let size = [2.0, 3.0, 4.0];
        let b = box_solid(Vec3::ZERO, Vec3::new(2.0, 3.0, 4.0)).unwrap();
        let s = b.area_samples(0.45, 1_000_000).unwrap();
        assert_eq!(s.spacing, 0.45);
        assert!(s.unsampled.is_empty(), "{:?}", s.unsampled);
        assert_eq!(s.points.iter().filter(|p| p.area > 0.0).count(), 286);
        for f in 0..6 {
            let (on, edge): (Vec<&solidcraft_kernel_api::AreaSample>, Vec<&solidcraft_kernel_api::AreaSample>) =
                s.points.iter().filter(|p| p.face == f).partition(|p| p.area > 0.0);
            let k = (0..3).find(|&k| on.iter().chain(&edge).all(|p| (p.point[k] - on[0].point[k]).abs() < 1e-12)).unwrap();
            assert!(on[0].point[k].abs() < 1e-12 || (on[0].point[k] - size[k]).abs() < 1e-12, "face {f}");
            let [i, j] = [(k + 1) % 3, (k + 2) % 3];
            let area: f64 = on.iter().map(|p| p.area).sum();
            assert!((area - size[i] * size[j]).abs() < 1e-11, "face {f}: {area}");
            for m in [i, j] {
                assert!(on.iter().all(|p| p.point[m] > 0.0 && p.point[m] < size[m]), "face {f}");
                let centre = on.iter().map(|p| p.area * p.point[m]).sum::<f64>() / area;
                assert!((centre - size[m] / 2.0).abs() < 1e-11, "face {f}: {centre}");
            }
            for corner in [[0.0, 0.0], [size[i], 0.0], [0.0, size[j]], [size[i], size[j]]] {
                assert!(
                    edge.iter().any(|p| (p.point[i] - corner[0]).abs() < 1e-12 && (p.point[j] - corner[1]).abs() < 1e-12),
                    "face {f}: {corner:?}"
                );
            }
        }
    }

    /// A spacing that is no length, or room for no point, is refused; the smallest spacing there is
    /// starts at the one the points asked for allow.
    #[test]
    fn area_samples_refuse_a_spacing_or_count_that_is_no_size() {
        let b = box_solid(Vec3::ZERO, Vec3::new(2.0, 3.0, 4.0)).unwrap();
        for spacing in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(matches!(b.area_samples(spacing, 1000), Err(KernelError::Invalid(_))), "{spacing}");
        }
        assert!(b.area_samples(0.5, 0).is_err());
        let s = b.area_samples(f64::MIN_POSITIVE, 1000).unwrap();
        assert!(s.points.iter().filter(|p| p.area > 0.0).count() <= 1000 && s.spacing > 0.1, "{} at {}", s.points.len(), s.spacing);
    }

    /// Area samples asked for under a stopped token end as `Stopped`, not with the points.
    #[test]
    fn area_samples_stop_with_the_work_over_the_thread() {
        let b = box_solid(Vec3::ZERO, Vec3::new(2.0, 3.0, 4.0)).unwrap();
        let stop = crate::stop::Stop::new();
        stop.stop();
        let made = stop.within(|| b.area_samples(0.5, 1000));
        assert!(matches!(made, Err(KernelError::Stopped(_))), "{made:?}");
    }

    /// A plate of 20 by 20 by 2 with a bore of radius 5: no point of its flats lies in the bore, and
    /// the flats' areas are 400 − 25π within the width of a strip times the bore's change of chord.
    #[test]
    fn area_samples_keep_out_of_a_hole() {
        let plate = box_solid(Vec3::new(-10.0, -10.0, 0.0), Vec3::new(10.0, 10.0, 2.0)).unwrap();
        let bore = crate::cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 5.0, 4.0).unwrap();
        let b = crate::boolean(&plate, &bore, crate::BoolOp::Cut).unwrap().unwrap();
        let s = b.area_samples(0.5, 100_000).unwrap();
        assert!(s.unsampled.is_empty());
        for z in [0.0, 2.0] {
            let flat = |p: &&solidcraft_kernel_api::AreaSample| {
                b.planar_face(p.face).is_some_and(|n| n.normal().z.abs() > 0.5) && (p.point[2] - z).abs() < 1e-9
            };
            let on: Vec<_> = s.points.iter().filter(flat).filter(|p| p.area > 0.0).collect();
            assert!(on.iter().all(|p| p.point[0] * p.point[0] + p.point[1] * p.point[1] > 25.0));
            let area: f64 = on.iter().map(|p| p.area).sum();
            let want = 400.0 - 25.0 * std::f64::consts::PI;
            assert!((area - want).abs() <= 0.5 * 20.0, "z = {z}: {area} against {want}");
        }
    }
}
