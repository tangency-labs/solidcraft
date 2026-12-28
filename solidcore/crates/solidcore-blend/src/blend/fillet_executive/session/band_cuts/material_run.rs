//! Not the fork's (#36542): the part's material followed from one section of a convex blend's
//! band to the next.
//!
//! [`keeps_material_behind`](super::keeps_material_behind) asks at each of a blend's sections
//! whether the section's middle lies in the part, and answers with a ray through the whole
//! part. On a plate with a chamfer round every hole a ray costs the more the more holes there
//! are, and there are 32 to each hole. But the middles of neighbouring sections lie side by
//! side: where no face of the part comes between two of them, both lie in the same region, and
//! one ray answers for the whole band.
//!
//! A step from one point to the next is taken as clear of a face only where that is certain:
//! their box and the face's are apart, for a face whose box holds all of it
//! ([`face_box_holds_surface`]: a spline may bulge out of the box of its edges), or it lies on a plane, a cylinder or a sphere whose
//! distance from the straight way between them is known in closed form (the whole surface, so
//! the face's trims do not matter). Anywhere else the point is asked with a ray, as before.

use super::CachedFace;
use crate::geom::extent3d::Extent3d;
use crate::intersect::topology_solver::p2::face_box_holds_surface;
use crate::math::{Point3, Vec3};
use crate::surface::surface::{Surface, SurfaceKind};

/// How many steps past a step's ends the faces about it are collected, so that the next steps
/// need no new collection. A closed edge's 32 stations go round a circle `32 / pi` (10.2) steps
/// across, which this holds with a step to spare: a rim's faces are collected once.
const STEPS_ABOUT: f64 = 11.5;

/// The last point known to lie in the part's material, and the faces about it.
#[derive(Debug, Default)]
pub(super) struct MaterialRun {
    /// The point.
    known: Option<Point3>,
    /// A box, and which of the part's faces ([`BandCutCache::faces`](super::BandCutCache)) may
    /// reach into it.
    about: Option<(Extent3d, Vec<usize>)>,
}

impl MaterialRun {
    /// Forgets the point: the next one belongs to another blend's band.
    pub(super) fn start(&mut self) {
        self.known = None;
    }

    /// `point` was found in the part's material.
    pub(super) fn found(&mut self, point: Point3) {
        self.known = Some(point);
    }

    /// Whether `point` certainly lies in the part's material: no face of `faces`, all the
    /// part's, comes within `tol` of the straight way to it from the last point known to. Then
    /// it is the point known from here on.
    pub(super) fn reaches(&mut self, faces: &[CachedFace], point: Point3, tol: f64) -> bool {
        let Some(from) = self.known else {
            return false;
        };
        let way = Extent3d::from_points(from, point);
        let held = self
            .about
            .take()
            .filter(|(about, _)| way.is_contained_by(about, 0.0));
        let (about, near) = held.unwrap_or_else(|| {
            let mut about = way;
            about.expand_absolute(STEPS_ABOUT * from.distance(point));
            let near = faces
                .iter()
                .enumerate()
                .filter(|(_, f)| !apart(f, &about, tol))
                .map(|(i, _)| i)
                .collect();
            (about, near)
        });
        let clear = near.iter().all(|&i| {
            faces
                .get(i)
                .is_some_and(|f| apart(f, &way, tol) || passes(&f.surface, from, point, tol))
        });
        self.about = Some((about, near));
        if clear {
            self.known = Some(point);
        }
        clear
    }
}

/// Whether all of the face and `b` are certainly more than `tol` apart, by the face's box. A
/// face without one never is, nor one that may leave its box: that of a spline is by its edges.
/// Pinned by `a_spline_is_not_apart_from_what_only_its_box_misses`.
fn apart(face: &CachedFace, b: &Extent3d, tol: f64) -> bool {
    face_box_holds_surface(&face.surface)
        && face
            .bbox
            .as_ref()
            .is_some_and(|own| own.are_disjoint(b, tol))
}

/// Whether the straight way from `a` to `b` stays more than `tol` off all of `surface`: on one
/// side of a plane, outside a cylinder or a sphere, or inside one. `false` where that is not
/// known in closed form, and for a number that is not finite.
fn passes(surface: &Surface, a: Point3, b: Point3, tol: f64) -> bool {
    match surface.kind() {
        SurfaceKind::Plane(plane) => {
            let (origin, normal, _) = plane.is_planar();
            let Some((_, n)) = normal.length_and_unit() else {
                return false;
            };
            let (da, db) = ((a - origin).dot(n), (b - origin).dot(n));
            (da > tol && db > tol) || (da < -tol && db < -tol)
        }
        // the kernel's own bound: it takes the radius at the height of either end, as a taper
        // under `is_cylinder`'s limit still widens, and allows for rounding far from the origin
        SurfaceKind::Cone(cylinder) => cylinder.segment_misses_by(a, b, tol),
        SurfaceKind::Sphere(sphere) => {
            let centre = sphere.base().position.origin();
            off_round(a - centre, b - centre, sphere.radius(), tol)
        }
        _ => false,
    }
}

/// Whether the straight way from `a` to `b`, measured from the centre of a ball of `radius`,
/// stays more than `tol` outside it or more than `tol` inside.
fn off_round(a: Vec3, b: Vec3, radius: f64, tol: f64) -> bool {
    if a.length() < radius - tol && b.length() < radius - tol {
        return true;
    }
    let step = b - a;
    let long = step.dot(step);
    let nearest = if long > 0.0 {
        let s = -a.dot(step) / long;
        if s <= 0.0 {
            a
        } else if s >= 1.0 {
            b
        } else {
            a + step * s
        }
    } else {
        a
    };
    nearest.length() > radius + tol
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::kernel::Kernel;
    use crate::nurbs::b_spline_curve::KnotType;
    use crate::nurbs::b_spline_surface::{
        BSplineSurface, BSplineSurfaceForm, CanonicalSurfaceData,
    };
    use crate::primitive::api_primitives::{create_box, create_cylinder};

    const TOL: f64 = 1.0e-5;

    fn p(x: f64, y: f64, z: f64) -> Point3 {
        Point3::new(x, y, z)
    }

    /// The faces of `body` as the band's checks keep them.
    fn faces_of(k: &Kernel, body: &mut crate::topology::Brep) -> Vec<CachedFace> {
        super::super::BandCutCache::new(k, body).unwrap().faces
    }

    /// A way that only just passes a face is no proof, whichever side it passes: the straight
    /// way between two points beside a cylinder bends into it where the points lie a wide angle
    /// apart, and a way within the tolerance of a plane may cross the face's own edge there.
    #[test]
    fn a_way_is_clear_only_where_no_point_of_it_comes_near_the_face() {
        let mut k = Kernel::default();
        let mut drum = create_cylinder(&mut k, Point3::ZERO, 10.0, 20.0).unwrap();
        let faces = faces_of(&k, &mut drum);
        let wall = faces
            .iter()
            .find(|f| matches!(f.surface.kind(), SurfaceKind::Cone(_)))
            .unwrap();
        let lid = faces
            .iter()
            .find(|f| {
                matches!(f.surface.kind(), SurfaceKind::Plane(_))
                    && f.bbox.as_ref().is_some_and(|b| b.min.z > 10.0)
            })
            .unwrap();
        let passes = |f: &CachedFace, a, b| passes(&f.surface, a, b, TOL);
        // outside the wall: 0.2 off it a chord of 11.25 degrees clears (10.2 cos 5.625 = 10.151),
        // one of 45 degrees dips to 9.424
        let at = |r: f64, deg: f64| {
            let t = deg * std::f64::consts::PI / 180.0;
            p(
                r * crate::math::det::cos(t),
                r * crate::math::det::sin(t),
                5.0,
            )
        };
        assert!(passes(wall, at(10.2, 0.0), at(10.2, 11.25)));
        assert!(!passes(wall, at(10.2, 0.0), at(10.2, 45.0)));
        // inside it a chord never bends out, and one that ends on it is no proof
        assert!(passes(wall, at(9.8, 0.0), at(9.8, 170.0)));
        assert!(!passes(wall, at(9.8, 0.0), at(10.0, 1.0)));
        // from the inside to the outside
        assert!(!passes(wall, at(9.0, 0.0), at(11.0, 0.0)));
        // the lid at z = 20: above, below, across, and within the tolerance of it
        assert!(passes(lid, p(1.0, 2.0, 19.0), p(3.0, 2.0, 19.9)));
        assert!(passes(lid, p(1.0, 2.0, 21.0), p(3.0, 2.0, 20.1)));
        assert!(!passes(lid, p(1.0, 2.0, 19.0), p(3.0, 2.0, 20.1)));
        assert!(!passes(
            lid,
            p(1.0, 2.0, 19.0),
            p(3.0, 2.0, 20.0 - 0.5 * TOL)
        ));
        assert!(!passes(lid, p(f64::NAN, 2.0, 19.0), p(3.0, 2.0, 19.0)));
    }

    /// (#36543 review) A cone tapering by less than `is_cylinder` tells from none is passed at the
    /// radius it has where the way lies. One of radius 10 at its origin and 9e-13 degrees is
    /// `1e9 tan(9e-13 deg)` = 1.57e-5 wider at a height of 1e9: a way 1.4e-5 off the first radius
    /// is inside it there, within the tolerance, and was taken as clear by the radius at the
    /// origin. At the origin's height ways on both sides are clear.
    #[test]
    fn a_way_past_a_faint_taper_is_measured_where_it_lies() {
        let k = Kernel::default();
        let cone = crate::surface::cone::Cone::new_unbounded(
            &k,
            Point3::ZERO,
            Vec3::X,
            Vec3::Y,
            10.0,
            9.0e-13,
            false,
            false,
        )
        .unwrap();
        assert!(cone.is_cylinder());
        let wider = cone.radius(1.0e9) - 10.0;
        assert!((wider - 1.570_8e-5).abs() < 1.0e-9, "{wider:e}");
        let wall = Surface::from(cone);
        let way = |x: f64, z: f64| passes(&wall, p(x, 0.0, z), p(x, 0.0, z + 1.0), TOL);
        assert!(
            !way(10.0 + 1.4e-5, 1.0e9),
            "within the tolerance of the wall"
        );
        assert!(way(10.001, 5.0), "outside, beside the origin");
        assert!(way(9.999, 5.0), "inside, beside the origin");
    }

    /// A spline's box is that of its edges, and a bulge between them leaves it: here the edges lie
    /// at z = 0 and the middle rises to 1. Half way up nothing is known of it, for all that the box
    /// is 0.5 away, and the run asks with a ray there. A plane's box holds the plane's face.
    #[test]
    fn a_spline_is_not_apart_from_what_only_its_box_misses() {
        let mut k = Kernel::default();
        let mut block = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let mut faces = faces_of(&k, &mut block);
        let way = Extent3d::from_points(p(4.0, 5.0, 0.5), p(6.0, 5.0, 0.5));
        let face = faces
            .iter_mut()
            .find(|f| f.bbox.as_ref().is_some_and(|b| b.max.z < 0.1))
            .unwrap();
        assert!(apart(face, &way, TOL), "the block's bottom");
        let points: Vec<Point3> = (0..9)
            .map(|i| {
                let (x, y) = (f64::from(i / 3) * 5.0, f64::from(i % 3) * 5.0);
                p(x, y, if i == 4 { 4.0 } else { 0.0 })
            })
            .collect();
        let bulge = BSplineSurface::create_canonical(&CanonicalSurfaceData {
            u_degree: 2,
            v_degree: 2,
            control_points: &points,
            form: BSplineSurfaceForm::Unspecified,
            u_multiplicities: &[3, 3],
            v_multiplicities: &[3, 3],
            u_knots: &[0.0, 1.0],
            v_knots: &[0.0, 1.0],
            knot_type: KnotType::Unspecified,
            weights: None,
            uv_domain: None,
        })
        .unwrap();
        face.surface = Surface::from(bulge);
        assert!(!apart(face, &way, TOL), "the bulge reaches z = 1");
        let mut run = MaterialRun::default();
        run.found(p(4.0, 5.0, 0.5));
        assert!(!run.reaches(&faces, p(6.0, 5.0, 0.5), TOL));
    }

    /// The run holds from step to step inside a block and stops where a step would leave it; the
    /// point known is then still the last one inside. A face without a box counts as one that
    /// may be anywhere.
    #[test]
    fn a_run_holds_until_a_step_would_cross_a_face() {
        let mut k = Kernel::default();
        let mut block = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let mut faces = faces_of(&k, &mut block);
        let mut run = MaterialRun::default();
        assert!(!run.reaches(&faces, p(1.0, 1.0, 1.0), TOL), "nothing known");
        run.found(p(1.0, 1.0, 1.0));
        for q in [p(2.0, 1.0, 1.0), p(9.0, 1.0, 1.0), p(9.0, 9.0, 9.0)] {
            assert!(run.reaches(&faces, q, TOL), "{q:?}");
        }
        // out through the side, and the point known stays the last one inside
        assert!(!run.reaches(&faces, p(11.0, 9.0, 9.0), TOL));
        assert!(run.reaches(&faces, p(9.0, 9.0, 8.0), TOL));
        run.start();
        assert!(!run.reaches(&faces, p(9.0, 9.0, 7.0), TOL));
        // a tilted plane's box holds the way: its side decides, not its box
        let tilted = crate::surface::plane::p1::Plane::create_canonical(&Axis2Placement::new(
            p(0.0, 0.0, 11.0),
            Vec3::new(1.0, 0.0, -1.0).unitize().unwrap(),
            Vec3::new(0.0, 1.0, 0.0),
        ))
        .unwrap();
        for f in &mut faces {
            f.bbox = None;
        }
        faces.first_mut().unwrap().surface = Surface::from(tilted);
        let mut run = MaterialRun::default();
        run.found(p(1.0, 5.0, 5.0));
        assert!(run.reaches(&faces, p(5.0, 5.0, 5.0), TOL));
        // x + z = 11 lies between these two
        assert!(!run.reaches(&faces, p(8.0, 5.0, 5.0), TOL));
    }
}
