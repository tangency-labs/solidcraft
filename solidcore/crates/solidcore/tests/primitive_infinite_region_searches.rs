//! The searches a solid primitive runs for its infinite region, as a count, and the side
//! of the solid the region it ends with is on.
//!
//! A box, a cylinder or a cone is made face by face and stitched. The stitch's glue that
//! closes the shell splits the B-rep's one region in two, and has to say which of the two
//! is the infinite one. Upstream's fires a ray at the new shell to find out
//! (`FindInfiniteRegion`), and the stitch ends with the same search over the whole B-rep.
//! A box or a cylinder made alone in its B-rep is convex and knows its own outside, so its
//! closing glue takes the half its outside face use is in and fires no ray, where that ray
//! would leave nothing else in the body: every length beyond the stitch's reach (80 times
//! the tolerance), and a size the tolerance serves. The stitch's end then reads the
//! infinite region off the same face use, the B-rep being that one closed solid, and fires
//! no ray either.
//!
//! A whole sphere or torus is one closed face, which splits the region it is made in as
//! it is made. Made alone, its outside is the side its normal points away from its centre
//! (a ring torus: from the middle of its tube there), and the split takes the half that
//! face use is in with no ray.
//! [`Kernel::work_counters`] counts each search (`infinite_region_searches`), the same on
//! every machine.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)] // test helpers

use std::f64::consts::PI;

use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::heal::stitch;
use solidcore::kernel::UpstreamFixes;
use solidcore::mass::integrator::properties::{brep_area, brep_volume_default};
use solidcore::math::{Point3, Vec3};
use solidcore::nurbs::knots::Side;
use solidcore::primitive::api_primitives::{
    create_box, create_cone, create_cylinder, create_sphere, create_torus,
};
use solidcore::primitive::primitive_creation::p1::PrimitiveCreation;
use solidcore::topology::brep::p1::SetRegionVoidType;
use solidcore::topology::brep::p5::{
    stitch_and_orient, stitch_and_orient_one_solid, StitchAndOrientOptions,
};
use solidcore::topology::brep::p6::outside_faceuses;
use solidcore::topology::brep::p7::unstitch;
use solidcore::topology::brep::{p1, p3};
use solidcore::topology::{edge, Brep};
use solidcore::{Kernel, Result};

fn kernel(solidcraft: bool) -> Kernel {
    let fixes = if solidcraft {
        UpstreamFixes::all()
    } else {
        UpstreamFixes::default()
    };
    Kernel {
        fixes,
        ..Kernel::default()
    }
}

/// Checks `b` is one solid with its outside as the infinite region: two regions, the
/// infinite one void and first on the list, the other not void, and `faces` faces whose
/// first has its normal pointing out of the solid. The solid is convex, so "out" is away
/// from any other point of it: the middle of the second face of a box, the point half a
/// turn on of a cylinder's side (`fractions` of the two UV boxes).
fn assert_outside_is_infinite(k: &Kernel, b: &Brep, faces: usize, cylinder: bool) {
    let regions = p1::regions(b, None).unwrap();
    assert_eq!(regions.len(), 2);
    let infinite = b.infinite_region().unwrap();
    assert_eq!(regions[0], infinite);
    assert_eq!(b.region(infinite).unwrap().is_void, 1);
    assert_eq!(b.region(regions[1]).unwrap().is_void, 0);
    let list = p1::faces(b, None).unwrap();
    assert_eq!(list.len(), faces);
    let first = b.face(list[0]).unwrap();
    let (at, other, inside) = if cylinder {
        ([0.25, 0.5], first, [0.75, 0.5])
    } else {
        ([0.5, 0.5], b.face(list[1]).unwrap(), [0.5, 0.5])
    };
    let surface = first.surface.as_ref().unwrap();
    let uv = first.uv_domain.evaluate(at[0], at[1]);
    let point = surface.evaluate_point(k, uv).unwrap();
    let normal = surface
        .evaluate_normal(k, uv, Side::Right, Side::Right)
        .unwrap();
    let within = other
        .surface
        .as_ref()
        .unwrap()
        .evaluate_point(k, other.uv_domain.evaluate(inside[0], inside[1]))
        .unwrap();
    assert!(
        normal.dot(point - within) > 0.0,
        "the first face's normal points into the solid"
    );
}

/// Makes one primitive with the entry SolidCraft uses, checks it
/// ([`assert_outside_is_infinite`], and the exact `volume`) and returns the searches for
/// the infinite region its making ran.
fn searches(
    solidcraft: bool,
    make: impl Fn(&mut Kernel) -> Result<Brep>,
    faces: usize,
    cylinder: bool,
    volume: f64,
) -> u64 {
    let mut k = kernel(solidcraft);
    k.work_counters.reset();
    let mut b = make(&mut k).unwrap();
    let n = k.work_counters.infinite_region_searches();
    assert_outside_is_infinite(&k, &b, faces, cylinder);
    let measured = brep_volume_default(&k, &mut b, 1e-6).unwrap();
    assert!(
        (measured - volume).abs() <= 1e-6 * volume,
        "volume {measured}, exact {volume}"
    );
    n
}

/// A box or a cylinder made alone in its B-rep runs no search: the glue that closes its
/// shell takes the infinite half of the region it splits from the solid's own outside, and
/// the stitch's end reads it off the same face use. With a ray fired at the closing glue
/// there were two searches, and one with a ray fired at the stitch's end alone.
#[test]
fn a_box_or_a_cylinder_made_alone_does_not_search_for_its_infinite_region() {
    for solidcraft in [true, false] {
        let p = Point3::new(10.0, 20.0, -1.0);
        let counts = (
            searches(
                solidcraft,
                |k| create_box(k, p, 8.0, 14.0, 3.0),
                6,
                false,
                336.0,
            ),
            searches(
                solidcraft,
                |k| create_cylinder(k, p, 4.0, 14.0),
                3,
                true,
                PI * 16.0 * 14.0,
            ),
        );
        assert_eq!(counts, (0, 0), "SolidCraft's fixes: {solidcraft}");
    }
}

/// A cylinder 5e-4 high is within the stitch's reach at the default tolerance of 1e-5
/// (8e-4), and one at 600 from the origin is past the size that tolerance serves (500):
/// each is stitched as every stitch is, with a search at its closing glue and one at the
/// stitch's end, and its outside is still the infinite region.
#[test]
fn a_thin_or_far_cylinder_searches_at_each_closure() {
    for solidcraft in [true, false] {
        let cylinder = |at: Point3, height: f64| {
            searches(
                solidcraft,
                |k| create_cylinder(k, at, 4.0, height),
                3,
                true,
                PI * 16.0 * height,
            )
        };
        let counts = (
            cylinder(Point3::new(10.0, 20.0, -1.0), 5e-4),
            cylinder(Point3::new(600.0, 0.0, 0.0), 14.0),
        );
        assert_eq!(counts, (2, 2), "SolidCraft's fixes: {solidcraft}");
    }
}

/// A cone's solid is stitched as every stitch is, with a search at the shell its glue
/// closes and one at the stitch's end.
#[test]
fn a_cone_searches_at_each_closure() {
    let p = Point3::new(10.0, 20.0, -1.0);
    let cone = |top: f64, faces: usize, volume: f64| {
        let mut k = kernel(true);
        let mut b = create_cone(&mut k, p, 5.0, top, 7.0).unwrap();
        assert_eq!(p1::faces(&b, None).unwrap().len(), faces);
        let measured = brep_volume_default(&k, &mut b, 1e-6).unwrap();
        assert!((measured - volume).abs() <= 1e-6 * volume);
        k.work_counters.infinite_region_searches()
    };
    let pointed = cone(0.0, 2, PI * 7.0 * 25.0 / 3.0);
    let frustum = cone(2.0, 3, PI * 7.0 * (25.0 + 10.0 + 4.0) / 3.0);
    assert_eq!((pointed, frustum), (2, 2));
}

/// Which uses of `b`'s edges hold a UV trim curve, edge by edge.
fn trimmed_uses(b: &Brep) -> Vec<bool> {
    let mut held = Vec::new();
    for e in p1::edges(b, None).unwrap() {
        for eu in edge::edgeuses(b, e, None, None).unwrap() {
            held.push(b.edgeuse(eu).unwrap().uv_trim_curve.is_some());
        }
    }
    held
}

/// The region a ray search finds in `b`, which [`stitch::p2::find_and_set_infinite_region`]
/// then makes the infinite one with its void flags: the region and the flags `b` already
/// has where the infinite region was taken without a search. The search leaves no edge use
/// with a UV trim it did not have: the seams already hold the trims a search gives them.
fn assert_search_agrees(k: &mut Kernel, b: &Brep) {
    let mut searched = b.clone_standing_for_self().unwrap();
    let before = k.work_counters.infinite_region_searches();
    stitch::p2::find_and_set_infinite_region(
        k,
        &mut searched,
        None,
        SetRegionVoidType::InfiniteRegionSwap,
        None,
    )
    .unwrap();
    assert_eq!(k.work_counters.infinite_region_searches(), before + 1);
    assert_eq!(searched.infinite_region(), b.infinite_region());
    assert_eq!(trimmed_uses(&searched), trimmed_uses(b));
    for region in p1::regions(b, None).unwrap() {
        assert_eq!(
            searched.region(region).unwrap().is_void,
            b.region(region).unwrap().is_void
        );
    }
}

/// Checks a whole sphere or torus `b`: two regions, the infinite one void and first on the
/// list, the other not void, one face whose surface normal at its middle points away from
/// `centre` of that point exactly where the face's face use in the infinite region has the
/// surface's orientation; and the exact `volume` and `area`.
fn assert_closed_solid(
    k: &Kernel,
    b: &mut Brep,
    centre: impl Fn(Point3) -> Point3,
    volume: f64,
    area: f64,
) {
    use solidcore::nurbs::b_spline_surface_n_lib::p2::OrientType;
    let regions = p1::regions(b, None).unwrap();
    assert_eq!(regions.len(), 2);
    let infinite = b.infinite_region().unwrap();
    assert_eq!(regions[0], infinite);
    assert_eq!(b.region(infinite).unwrap().is_void, 1);
    assert_eq!(b.region(regions[1]).unwrap().is_void, 0);
    let list = p1::faces(b, None).unwrap();
    assert_eq!(list.len(), 1);
    let face = b.face(list[0]).unwrap();
    let surface = face.surface.as_ref().unwrap();
    let uv = face.uv_domain.evaluate(0.5, 0.3);
    let point = surface.evaluate_point(k, uv).unwrap();
    let normal = surface
        .evaluate_normal(k, uv, Side::Right, Side::Right)
        .unwrap();
    let outward = normal.dot(point - centre(point)) > 0.0;
    let use_ = face.faceuse.unwrap();
    let uses = [use_, b.faceuse(use_).unwrap().mate.unwrap()];
    let outside = uses
        .into_iter()
        .find(|&u| {
            let shell = b.faceuse(u).unwrap().shell.unwrap();
            b.shell(shell).unwrap().region == Some(infinite)
        })
        .unwrap();
    let same = b.faceuse(outside).unwrap().orientation == OrientType::Same;
    assert_eq!(
        same, outward,
        "the infinite region's face use faces outward"
    );
    let measured = brep_volume_default(k, b, 1e-7).unwrap();
    assert!(
        (measured - volume).abs() <= 1e-6 * volume,
        "volume {measured}, exact {volume}"
    );
    let measured = brep_area(k, b, 1e-7).unwrap();
    assert!(
        (measured - area).abs() <= 1e-6 * area,
        "area {measured}, exact {area}"
    );
}

/// A whole sphere or ring torus made alone splits its region with no search: its face
/// takes the half its outside face use is in. The region is the one a search finds.
#[test]
fn a_sphere_or_a_torus_made_alone_does_not_search_for_its_infinite_region() {
    for solidcraft in [true, false] {
        let p = Point3::new(10.0, 20.0, -1.0);
        let mut k = kernel(solidcraft);
        k.work_counters.reset();
        let mut b = create_sphere(&mut k, p, 3.0).unwrap();
        assert_eq!(k.work_counters.infinite_region_searches(), 0);
        let r: f64 = 3.0;
        assert_closed_solid(
            &k,
            &mut b,
            |_| p,
            4.0 / 3.0 * PI * r * r * r,
            4.0 * PI * r * r,
        );
        assert_search_agrees(&mut k, &b);

        let (major, minor) = (6.0, 1.5);
        k.work_counters.reset();
        let mut b = create_torus(&mut k, p, major, minor).unwrap();
        assert_eq!(k.work_counters.infinite_region_searches(), 0);
        let tube = |q: Point3| {
            let off = q - p;
            let radial = Vec3::new(off.x, off.y, 0.0).unitize().unwrap();
            p + radial * major
        };
        assert_closed_solid(
            &k,
            &mut b,
            tube,
            2.0 * PI * PI * major * minor * minor,
            4.0 * PI * PI * major * minor,
        );
        assert_search_agrees(&mut k, &b);
    }
}

/// A horn torus (tube touching its axis) gets no known outside: its split searches as
/// upstream's does, once, and ends with its outside as the infinite region.
#[test]
fn a_horn_torus_searches_at_its_closure() {
    let p = Point3::new(10.0, 20.0, -1.0);
    let mut k = kernel(true);
    k.work_counters.reset();
    let b = create_torus(&mut k, p, 2.0, 2.0).unwrap();
    assert_eq!(k.work_counters.infinite_region_searches(), 1);
    assert_eq!(p1::regions(&b, None).unwrap().len(), 2);
    assert_search_agrees(&mut k, &b);
}

/// A sphere added to a B-rep that already holds a box is not alone: the region its face
/// splits need not be the one outside it, and the split searches as upstream's does.
#[test]
fn a_sphere_added_to_a_b_rep_that_holds_a_box_searches_at_its_closure() {
    let mut k = kernel(true);
    let mut b = p3::new_brep(&mut k, -1.0, -1.0).unwrap();
    let frame = Axis2Placement::new(Point3::ZERO, Vec3::X, Vec3::Y);
    let mut maker = PrimitiveCreation::new(b.infinite_region(), 0, true);
    maker
        .create_box(&mut k, &mut b, 8.0, 14.0, 3.0, &frame)
        .unwrap();
    let frame = Axis2Placement::new(Point3::new(100.0, 0.0, 0.0), Vec3::X, Vec3::Y);
    let mut maker = PrimitiveCreation::new(b.infinite_region(), 0, true);
    k.work_counters.reset();
    maker.create_sphere(&mut k, &mut b, 3.0, &frame).unwrap();
    assert_eq!(k.work_counters.infinite_region_searches(), 1);
    assert_eq!(p1::regions(&b, None).unwrap().len(), 3);
    // two solids: no one face use names the outside of a shell an edit closes again
    assert!(outside_faceuses(&b).unwrap().is_empty());
}

/// A solid opened at a face and sewn again, told a face use that was on its outside, closes with
/// no search and with the outside a search finds; told nothing, it searches at its closure and
/// at its end.
#[test]
fn a_solid_sewn_again_reads_its_outside_off_a_face_use_it_had() {
    for told in [true, false] {
        let mut k = kernel(true);
        let mut b = create_box(&mut k, Point3::new(10.0, 20.0, -1.0), 8.0, 14.0, 3.0).unwrap();
        let outside = outside_faceuses(&b).unwrap();
        assert_eq!(outside.len(), 6);
        let side = p1::faces(&b, None).unwrap()[2];
        unstitch(&mut k, &mut b, Some(&[side])).unwrap();
        assert!(outside_faceuses(&b).unwrap().is_empty(), "an open shell");
        let left = outside.into_iter().find(|&u| b.faceuse(u).is_ok());
        let left = left.unwrap();
        let options = StitchAndOrientOptions::default();
        k.work_counters.reset();
        if told {
            stitch_and_orient_one_solid(&mut k, &mut b, &options, None, left).unwrap();
        } else {
            stitch_and_orient(&mut k, &mut b, &options).unwrap();
        }
        let searches = k.work_counters.infinite_region_searches();
        assert_eq!(searches, if told { 0 } else { 2 });
        assert_eq!(outside_faceuses(&b).unwrap().len(), 6);
        assert!(outside_faceuses(&b).unwrap().contains(&left));
        let volume = brep_volume_default(&k, &mut b, 1e-6).unwrap();
        assert!((volume - 8.0 * 14.0 * 3.0).abs() <= 1e-3);
    }
}

/// Every primitive made alone with its infinite region taken from its own outside ends
/// with the region and void flags a ray search over the finished B-rep finds.
#[test]
fn the_infinite_region_taken_without_a_search_is_the_one_a_search_finds() {
    let p = Point3::new(10.0, 20.0, -1.0);
    let mut k = kernel(true);
    let b = create_box(&mut k, p, 8.0, 14.0, 3.0).unwrap();
    assert_search_agrees(&mut k, &b);
    let b = create_cylinder(&mut k, p, 4.0, 14.0).unwrap();
    assert_search_agrees(&mut k, &b);
}

/// A box added to a B-rep that already holds one is not alone: the region its closing
/// glue splits need not be the one outside it, and the glue searches as upstream's does.
#[test]
fn a_box_added_to_a_b_rep_that_holds_another_searches_at_its_closure() {
    let mut k = kernel(true);
    let mut b = p3::new_brep(&mut k, -1.0, -1.0).unwrap();
    let mut counts = Vec::new();
    for x in [0.0, 100.0] {
        let frame = Axis2Placement::new(Point3::new(x, 0.0, 0.0), Vec3::X, Vec3::Y);
        let mut maker = PrimitiveCreation::new(b.infinite_region(), 0, true);
        k.work_counters.reset();
        maker
            .create_box(&mut k, &mut b, 8.0, 14.0, 3.0, &frame)
            .unwrap();
        counts.push(k.work_counters.infinite_region_searches());
    }
    assert_eq!(counts, [0, 2]);
    assert_eq!(p1::regions(&b, None).unwrap().len(), 3);
    assert_eq!(p1::faces(&b, None).unwrap().len(), 12);
}

/// A box far larger than its tolerance serves, 1000 x 1e7 x 4e7 in a B-rep of tolerance
/// 1e-9, is stitched as every stitch is: two searches, with SolidCraft's fixes and
/// without, and its infinite region is the one outside it.
#[test]
fn a_box_far_larger_than_its_tolerance_serves_searches_at_each_closure() {
    for solidcraft in [true, false] {
        let mut k = kernel(solidcraft);
        let mut b = p3::new_brep(&mut k, 1e-8, -1.0).unwrap();
        assert!((b.tolerance() - 1e-9).abs() < 1e-24);
        let frame = Axis2Placement::from_stored(Point3::ZERO, Vec3::Z, Vec3::Y);
        let mut maker = PrimitiveCreation::new(b.infinite_region(), 0, true);
        k.work_counters.reset();
        maker
            .create_box(&mut k, &mut b, 1000.0, 1e7, 4e7, &frame)
            .unwrap();
        b.refresh_cached_topology();
        assert_eq!(k.work_counters.infinite_region_searches(), 2);
        assert_outside_is_infinite(&k, &b, 6, false);
    }
}
