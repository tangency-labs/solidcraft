//! tangency-labs/solidcore#3140 step 5: a body's edge chain read as a blend's frames, against
//! closed forms, and against SolidCraft's five-point stencils; a chain of points read as frames,
//! and the turns that make open sections run one way (#15367).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solidcore::math::det;
use solidcore::math::{Point2, Point3, Vec3};
use solidcore::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use solidcore::primitive::api_primitives::{create_box, create_cylinder, create_plane};
use solidcore::query::api_queries::{edge_closest_point, surface_closest_point};
use solidcore::sweep::section_blend::{
    chain_frames_outward, open_section_turns, pair_closed_sections, point_frames, section_frames,
    section_frames_outward, section_positions, ClosedSection, FrameOptions, Stop,
};
use solidcore::topology::{Brep, EdgeId};
use solidcore::{Kernel, SolidError};

/// SolidCraft's rules: 0.2 of `leave` in the face's plane, even arc-length stations.
fn opts(stations: usize) -> FrameOptions {
    FrameOptions {
        stations,
        min_in_plane: 0.2,
    }
}

fn pick(k: &Kernel, b: &Brep, p: [f64; 3]) -> EdgeId {
    let q = Point3::new(p[0], p[1], p[2]);
    let mut best = (f64::INFINITY, None);
    for &e in b.edge_list() {
        if let Ok(c) = edge_closest_point(k, b, e, q) {
            if c.closest.distance < best.0 {
                best = (c.closest.distance, Some(e));
            }
        }
    }
    best.1.unwrap()
}

fn near(a: Vec3, b: Vec3, tol: f64) -> bool {
    a.distance(b) <= tol
}

fn positive_u_sheet(k: &mut Kernel, net: solidcore::nurbs::srf_basic::Surface) -> (Brep, EdgeId) {
    sheet_from(k, net, -1.0)
}

/// `net` over u from 0 to 1 and v from 0 to 1, and its edge along u = 0.
fn positive_quarter_sheet(
    k: &mut Kernel,
    net: solidcore::nurbs::srf_basic::Surface,
) -> (Brep, EdgeId) {
    sheet_from(k, net, 0.0)
}

/// `net` over u from 0 to 1 and v from `start` to 1, and its edge along u = 0.
fn sheet_from(
    k: &mut Kernel,
    net: solidcore::nurbs::srf_basic::Surface,
    start: f64,
) -> (Brep, EdgeId) {
    use solidcore::geom::extent2d::Extent2d;
    use solidcore::geom::tol::USE_DEFAULT;
    use solidcore::nurbs::b_spline_surface::BSplineSurface;
    use solidcore::surface::surface::Surface;
    use solidcore::topology::brep::{p3::new_brep, sheet::face_on};

    let surface = Surface::from(BSplineSurface::from_nurb(net, false));
    let mut sheet = new_brep(k, USE_DEFAULT, USE_DEFAULT).unwrap();
    let trim = Extent2d::from_points(Point2::new(0.0, start), Point2::new(1.0, 1.0));
    face_on(k, &mut sheet, surface, &trim).unwrap();
    let edge = pick(k, &sheet, [0.0, 0.5 * (start + 1.0), 0.0]);
    (sheet, edge)
}

/// The sheet is z = x² + x³. Its trim follows x = 0, where dx/du changes from
/// 2 to 1. For a unit diagonal (a, b, 0), the vertical components of curvature
/// and its arc-length derivative at the trim are 2a² and 6a³.
#[test]
fn a_blend_reads_the_curvature_and_its_change_on_the_outgoing_span() {
    use solidcore::nurbs::math::{CPoint, NOW};
    use solidcore::nurbs::srf_basic::Surface as Net;

    let rows = [
        (-2.0, -4.0),
        (-4.0 / 3.0, 4.0 / 3.0),
        (-2.0 / 3.0, 0.0),
        (0.0, 0.0),
        (1.0 / 3.0, 0.0),
        (2.0 / 3.0, 1.0 / 3.0),
        (1.0, 2.0),
    ]
    .into_iter()
    .map(|(x, z)| [-1.0, 1.0].map(|y| CPoint::new(x, y, z, NOW)).to_vec())
    .collect();
    let net = Net::new(
        rows,
        3,
        1,
        vec![-1.0, -1.0, -1.0, -1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        vec![-1.0, -1.0, 1.0, 1.0],
    )
    .unwrap();
    let mut k = Kernel::default();
    let (sheet, edge) = positive_u_sheet(&mut k, net);
    for x in [-1.0, 1.0] {
        let leave = Vec3::new(x, 1.0, 0.0).unitize().unwrap();
        for f in section_frames(&k, &sheet, &[edge], leave, &opts(3)).unwrap() {
            assert!(f.p.x.abs() < 1e-10 && f.p.z.abs() < 1e-10, "{:?}", f.p);
            assert!((f.bend.z - 1.0).abs() < 1e-9, "{:?}", f.bend);
            assert!(
                (f.bend_change.z - 6.0 * det::powi(leave.x, 3)).abs() < 1e-9,
                "{:?}",
                f.bend_change
            );
        }
    }
}

/// On z = |x| the projection of a downward direction onto either side points
/// into the opposite span. No one-sided stationary frame follows that direction.
#[test]
fn a_support_frame_refuses_a_leave_direction_that_crosses_back_at_a_fold() {
    use solidcore::nurbs::math::{CPoint, NOW};
    use solidcore::nurbs::srf_basic::Surface as Net;

    let rows = [-1.0_f64, 0.0, 1.0]
        .into_iter()
        .map(|x| {
            [-1.0, 1.0]
                .map(|y| CPoint::new(x, y, x.abs(), NOW))
                .to_vec()
        })
        .collect();
    let net = Net::new(
        rows,
        1,
        1,
        vec![-1.0, -1.0, 0.0, 1.0, 1.0],
        vec![-1.0, -1.0, 1.0, 1.0],
    )
    .unwrap();
    let mut k = Kernel::default();
    let (sheet, edge) = positive_u_sheet(&mut k, net);
    let result = section_frames(&k, &sheet, &[edge], Vec3::new(0.0, 0.0, -1.0), &opts(3));
    assert!(
        matches!(result, Err(SolidError::InvalidInput { reason, .. })
        if reason.contains("outgoing span"))
    );
}

/// On z = |x| a direction that runs along the crease on the one side but for rounding, and down the
/// other side, leaves into that other one.
#[test]
fn a_direction_along_a_crease_on_one_side_only_leaves_into_the_other() {
    use solidcore::nurbs::math::{CPoint, NOW};
    use solidcore::nurbs::srf_basic::Surface as Net;

    let rows = [-1.0_f64, 0.0, 1.0]
        .map(|x| {
            [-1.0, 1.0]
                .map(|y| CPoint::new(x, y, x.abs(), NOW))
                .to_vec()
        })
        .to_vec();
    let net = Net::new(
        rows,
        1,
        1,
        vec![-1.0, -1.0, 0.0, 1.0, 1.0],
        vec![-1.0, -1.0, 1.0, 1.0],
    )
    .unwrap();
    let mut k = Kernel::default();
    let (sheet, edge) = positive_u_sheet(&mut k, net);
    let leave = Vec3::new(-1.0, 1.0, 1.0 - 1e-13);
    let want = Vec3::new(-1.0, 1.0, 1.0).unitize().unwrap();
    for f in section_frames(&k, &sheet, &[edge], leave, &opts(3)).unwrap() {
        assert!(near(f.leave, want, 1e-9), "{:?}", f.leave);
    }
}

/// Where knot lines of both parameters meet, the two spans of the one are compared on the same side
/// of the other. Four flat quarters meet at the origin with the slopes 1 and 3 in x and 0 and 1 in
/// y. The direction (3, -1, -3) runs along the x knot line in the quarter of (+, +) and in that of
/// (-, -), but for rounding towards the other sign of x. Only the quarter (+, -) between them holds
/// it: there its part in the plane x + y = z is (1, -2, -1).
#[test]
fn a_direction_at_a_corner_of_knot_lines_leaves_into_the_quarter_that_holds_it() {
    use solidcore::nurbs::math::{CPoint, NOW};
    use solidcore::nurbs::srf_basic::Surface as Net;

    let up = |x: f64| if x > 0.0 { 1.0 + 1e-13 } else { 3e-13 - 3.0 };
    let along = |y: f64| y.min(0.0);
    let rows = [-1.0_f64, 0.0, 1.0]
        .map(|x| {
            let slope = if x == 0.0 { 0.0 } else { up(x) };
            [-1.0_f64, 0.0, 1.0]
                .map(|y| CPoint::new(x, y, slope + along(y), NOW))
                .to_vec()
        })
        .to_vec();
    let knots = vec![-1.0, -1.0, 0.0, 1.0, 1.0];
    let net = Net::new(rows, 1, 1, knots.clone(), knots).unwrap();
    let mut k = Kernel::default();
    let (sheet, edge) = positive_quarter_sheet(&mut k, net);
    let leave = Vec3::new(3.0, -1.0, -3.0);
    let frames = section_frames(&k, &sheet, &[edge], leave, &opts(3)).unwrap();
    let corner = frames.iter().find(|f| f.p.length() < 1e-12).unwrap();
    let want = Vec3::new(1.0, -2.0, -1.0).unitize().unwrap();
    assert!(near(corner.leave, want, 1e-9), "{:?}", corner.leave);
}

/// A wall over an arc of more than 90° has a knot in its middle, where the middle one of an odd
/// number of stations stands. Left down and towards the axis, in the arc's plane of symmetry, the
/// frame there leaves straight down the wall: its part round the wall is rounding, which must not
/// decide the side of the knot. Every station leaves by the direction's part in the wall's plane
/// there and bends by the wall's normal curvature, `-sin^2(a) / R`, `sin(a)` that part's share
/// round the wall. That holds far from the origin too, where the rounding is larger (7.6 km, a
/// million times the smallest radius), and where the foot lies on a knot line of the wall's height.
#[test]
fn a_wall_is_left_smoothly_at_the_knot_in_its_middle() {
    use solidcore::geom::extent2d::Extent2d;
    use solidcore::geom::tol::USE_DEFAULT;
    use solidcore::nurbs::b_spline_surface::BSplineSurface;
    use solidcore::nurbs::math::CPoint;
    use solidcore::nurbs::srf_basic::Surface as Net;
    use solidcore::surface::surface::Surface;
    use solidcore::topology::brep::{p3::new_brep, sheet::face_on};

    let near_origin = (Vec3::ZERO, 1e-9);
    // Off the origin the place of the station on the wall is rounded as well.
    let far = [Vec3::new(3e4, -7e4, 0.0), Vec3::new(3e6, -7e6, 0.0)].map(|at| (at, 3e-9));
    // The rows of the wall, their knots, and the knot its face starts at, where the foot is.
    let plain = (vec![0.0, 20.0], vec![0.0, 0.0, 1.0, 1.0], 0.0);
    let crossed = (vec![-20.0, 0.0, 20.0], vec![0.0, 0.0, 0.5, 1.0, 1.0], 0.5);
    let places = [near_origin, far[0], far[1]];
    let cases = [plain, crossed]
        .into_iter()
        .flat_map(|wall| places.map(|place| (wall.clone(), place)))
        .flat_map(|(wall, place)| [5.0, 12.0, 25.0, 40.0].map(|r| (r, wall.clone(), place)));
    for (radius, (heights, height_knots, start), (centre, within)) in cases {
        for degrees in (95..=175).step_by(5) {
            let sweep = f64::from(degrees).to_radians();
            // Two rational quadratic arcs of half the sweep each.
            let w = det::cos(sweep / 4.0);
            let rows = (0..5)
                .map(|i| {
                    let (sin, cos) = det::sin_cos(sweep * f64::from(i) / 4.0);
                    let (reach, w) = if i % 2 == 1 {
                        (radius / w, w)
                    } else {
                        (radius, 1.0)
                    };
                    heights
                        .iter()
                        .map(|&z| {
                            CPoint::weighted(centre + Vec3::new(reach * cos, reach * sin, z), w)
                        })
                        .collect()
                })
                .collect();
            let net = Net::new(
                rows,
                2,
                1,
                vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
                height_knots.clone(),
            )
            .unwrap();
            let mut k = Kernel::default();
            let surface = Surface::from(BSplineSurface::from_nurb(net, false));
            let mut sheet = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
            let trim = Extent2d::from_points(Point2::new(0.0, start), Point2::new(1.0, 1.0));
            face_on(&mut k, &mut sheet, surface, &trim).unwrap();
            let (sin, cos) = det::sin_cos(sweep / 2.0);
            let foot = pick(
                &k,
                &sheet,
                [centre.x + radius * cos, centre.y + radius * sin, 0.0],
            );
            for inward in [0.1, 0.35, 0.6, 1.0, 1.7] {
                let leave = Vec3::new(-inward * cos, -inward * sin, -1.0);
                let frames =
                    section_frames(&k, &sheet, &[foot], leave, &opts(33)).unwrap_or_else(|e| {
                        panic!("R{radius} about {centre:?}, {degrees}°, inward {inward}: {e}")
                    });
                let to = leave.unitize().unwrap();
                for f in &frames {
                    let out = Vec3::new(f.p.x - centre.x, f.p.y - centre.y, 0.0)
                        .unitize()
                        .unwrap();
                    let round = Vec3::new(-out.y, out.x, 0.0);
                    let want = (to - out * to.dot(out)).unitize().unwrap();
                    let bend = -det::powi(want.dot(round), 2) / radius;
                    assert!(
                        near(f.leave, want, within) && (f.bend.dot(out) - bend).abs() < within,
                        "R{radius} about {centre:?}, {degrees}°, inward {inward}: {f:?}, not {want:?}, {bend}"
                    );
                }
            }
        }
    }
}

/// A cylinder's top rim (radius 5 at z = 10), left along the axis, down the wall: the wall's
/// generators are straight, so every frame's bend and change of bend are 0, and it leaves
/// straight down.
#[test]
fn a_cylinder_rim_left_down_its_wall_is_straight() {
    let mut k = Kernel::default();
    let b = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
    let rim = pick(&k, &b, [0.0, 5.0, 10.0]);
    let frames = section_frames(&k, &b, &[rim], Vec3::new(0.0, 0.0, -1.0), &opts(9)).unwrap();
    assert_eq!(frames.len(), 9);
    for f in &frames {
        assert!((f.p.z - 10.0).abs() <= 1e-9 && (det::hypot(f.p.x, f.p.y) - 5.0).abs() <= 1e-9);
        assert!(
            near(f.leave, Vec3::new(0.0, 0.0, -1.0), 1e-12),
            "{:?}",
            f.leave
        );
        assert!(f.bend.length() <= 1e-9, "{:?}", f.bend);
        assert!(f.bend_change.length() <= 1e-9, "{:?}", f.bend_change);
    }
}

/// The same rim left along `(1, 0, -3)`: at each station the leave direction is its part in the
/// wall's tangent plane, and the bend's part along the wall's outward normal `e_r` is the wall's
/// normal curvature there, `-sin^2(a) / R`, `sin(a)` the leave direction's part round the
/// cylinder (`w . e_theta`): Euler's, whatever the surface's parametrization.
#[test]
fn a_cylinder_rim_left_askew_bends_by_the_wall_s_normal_curvature() {
    let mut k = Kernel::default();
    let b = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
    let rim = pick(&k, &b, [0.0, 5.0, 10.0]);
    let leave = Vec3::new(1.0, 0.0, -3.0);
    let frames = section_frames(&k, &b, &[rim], leave, &opts(17)).unwrap();
    let l = leave.unitize().unwrap();
    for f in &frames {
        let e_r = Vec3::new(f.p.x, f.p.y, 0.0).unitize().unwrap();
        let e_theta = Vec3::new(-e_r.y, e_r.x, 0.0);
        let w = (l - e_r * l.dot(e_r)).unitize().unwrap();
        assert!(near(f.leave, w, 1e-9), "{:?} vs {w:?}", f.leave);
        let sin = w.dot(e_theta);
        let normal = f.bend.dot(e_r);
        assert!(
            (normal + sin * sin / 5.0).abs() <= 1e-9,
            "at {:?}: {normal} vs {}",
            f.p,
            -sin * sin / 5.0
        );
    }
}

/// A box's top front edge left into the top face: the plane bends nowhere.
#[test]
fn a_box_edge_left_into_its_top_is_flat() {
    let mut k = Kernel::default();
    let b = create_box(&mut k, Point3::ZERO, 20.0, 10.0, 5.0).unwrap();
    let e = pick(&k, &b, [10.0, 0.0, 5.0]);
    let frames = section_frames(&k, &b, &[e], Vec3::new(0.0, 1.0, 0.0), &opts(5)).unwrap();
    for f in &frames {
        assert!(
            near(f.leave, Vec3::new(0.0, 1.0, 0.0), 1e-12),
            "{:?}",
            f.leave
        );
        assert!(f.bend.length() <= 1e-12 && f.bend_change.length() <= 1e-12);
    }
}

/// SolidCraft's frames against these: at every station of the askew-left rim, SolidCraft's five
/// samples of the surface's parameter line (step a thousandth of the chain; central, or one-sided
/// into the face where the line leaves its parameters, as at the rim's seam) read the bend within
/// the stencils' truncation of the closed-form one. The measured difference is
/// printed (the PR states it).
#[test]
fn solidcraft_s_stencils_read_the_bend_within_their_truncation() {
    let mut k = Kernel::default();
    let b = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
    let rim = pick(&k, &b, [0.0, 5.0, 10.0]);
    let leave = Vec3::new(1.0, 0.0, -3.0);
    let frames = section_frames(&k, &b, &[rim], leave, &opts(17)).unwrap();
    // the wall: the face of the rim whose plane keeps more of `leave` (the frames' own)
    let wall = b
        .faces()
        .ids()
        .find(|&f| {
            b.face(f)
                .unwrap()
                .surface
                .as_ref()
                .is_some_and(|s| s.is_planar(&k, 1e-9).is_ok_and(|p| !p.is_planar))
        })
        .unwrap();
    let surf = b.face(wall).unwrap().surface.as_ref().unwrap();
    let flags = EvaluateFlags {
        non_zero_tangents: false,
        ..EvaluateFlags::default()
    };
    let length = 2.0 * std::f64::consts::PI * 5.0;
    let h = (length * 1e-3).clamp(1e-6, 0.5);
    // SolidCraft's choice of samples (bridge::Support::station): central where the five fit in
    // the face's parameters, else forward, else backward, the step quartered up to eight times
    let range = b.face(wall).unwrap().uv_domain;
    let (lo, hi) = (range.min(), range.max());
    let slack = 1e-9;
    let mut worst = 0.0_f64;
    for f in &frames {
        let uv = surface_closest_point(&k, surf, f.p).unwrap().uvs[0];
        let d = surf.evaluate(&k, uv, 1, 1, flags).unwrap();
        let (su, sv) = (d[1][0], d[0][1]);
        let (a, bb, c) = (su.dot(su), su.dot(sv), sv.dot(sv));
        let det = a * c - bb * bb;
        let du = (c * f.leave.dot(su) - bb * f.leave.dot(sv)) / det;
        let dv = (a * f.leave.dot(sv) - bb * f.leave.dot(su)) / det;
        let on = |t: f64, h: f64| {
            let (x, y) = (uv.x + t * h * du, uv.y + t * h * dv);
            x >= lo.x - slack && x <= hi.x + slack && y >= lo.y - slack && y <= hi.y + slack
        };
        let central = [-2.0, -1.0, 0.0, 1.0, 2.0];
        let forward = [0.0, 1.0, 2.0, 3.0, 4.0];
        let backward = [0.0, -1.0, -2.0, -3.0, -4.0];
        let pick_offsets = |h: f64| -> Option<[f64; 5]> {
            [central, forward, backward]
                .into_iter()
                .find(|o| o.iter().all(|t| on(*t, h)))
        };
        let mut step = h;
        let mut chosen = pick_offsets(step);
        for _ in 0..8 {
            if chosen.is_some() {
                break;
            }
            step *= 0.25;
            chosen = pick_offsets(step);
        }
        let offsets = chosen.expect("SolidCraft's samples fit at some step");
        let q: Vec<Vec3> = offsets
            .iter()
            .map(|t| {
                surf.evaluate_point(&k, Point2::new(uv.x + t * step * du, uv.y + t * step * dv))
                    .unwrap()
            })
            .collect();
        let h = step;
        let (d1, d2) = if offsets[0] == 0.0 && offsets[1] < 0.0 {
            (
                (q[0] * -25.0 + q[1] * 48.0 + q[2] * -36.0 + q[3] * 16.0 + q[4] * -3.0)
                    * (-1.0 / (12.0 * h)),
                (q[0] * 35.0 + q[1] * -104.0 + q[2] * 114.0 + q[3] * -56.0 + q[4] * 11.0)
                    * (1.0 / (12.0 * h * h)),
            )
        } else if offsets[0] == 0.0 {
            (
                (q[0] * -25.0 + q[1] * 48.0 + q[2] * -36.0 + q[3] * 16.0 + q[4] * -3.0)
                    * (1.0 / (12.0 * h)),
                (q[0] * 35.0 + q[1] * -104.0 + q[2] * 114.0 + q[3] * -56.0 + q[4] * 11.0)
                    * (1.0 / (12.0 * h * h)),
            )
        } else {
            (
                (q[0] + q[1] * -8.0 + q[3] * 8.0 + q[4] * -1.0) * (1.0 / (12.0 * h)),
                (q[0] * -1.0 + q[1] * 16.0 + q[2] * -30.0 + q[3] * 16.0 + q[4] * -1.0)
                    * (1.0 / (12.0 * h * h)),
            )
        };
        let sigma = d1.length();
        let t = d1 * (1.0 / sigma);
        let bend = (d2 - t * t.dot(d2)) * (1.0 / (sigma * sigma));
        worst = worst.max(bend.distance(f.bend));
    }
    println!(
        "RES stencil: SolidCraft's bend differs from the closed form by at most {worst:e} (h {h})"
    );
    // the one-sided second-derivative stencil's truncation, O(h^3), is about 1e-9 here
    assert!(worst <= 1e-8, "{worst}");
}

/// The refusals the query names.
#[test]
fn malformed_frame_queries_are_refused() {
    let mut k = Kernel::default();
    let b = create_box(&mut k, Point3::ZERO, 20.0, 10.0, 5.0).unwrap();
    let top_front = pick(&k, &b, [10.0, 0.0, 5.0]);
    let bottom_back = pick(&k, &b, [10.0, 10.0, 0.0]);
    let invalid = |r: solidcore::Result<Vec<_>>, why: &str| match r {
        Err(SolidError::InvalidInput { reason, .. }) => {
            assert!(reason.starts_with(why), "{reason:?} is not {why:?}");
        }
        other => panic!("{other:?}: expected {why:?}"),
    };
    invalid(
        section_frames(&k, &b, &[top_front], Vec3::Y, &opts(1)),
        "a section's frames take 2 to 257 stations",
    );
    invalid(
        section_frames(&k, &b, &[top_front, bottom_back], Vec3::Y, &opts(5)),
        "a chain whose edges do not join end to start",
    );
    invalid(
        section_frames(&k, &b, &[], Vec3::Y, &opts(5)),
        "an empty chain",
    );
    // halfway between the two faces at the edge: each plane keeps 0.71 of it, below 0.9
    let strict = FrameOptions {
        stations: 5,
        min_in_plane: 0.9,
    };
    invalid(
        section_frames(&k, &b, &[top_front], Vec3::new(0.0, -1.0, 1.0), &strict),
        "the leave direction lies in no face at the chain",
    );
}

/// A flat sheet's edges left outward: every frame leaves square to its edge, out of the sheet,
/// and flat, whichever way the blend is to go (one face bounds the edge, so `toward` chooses
/// nothing, even pointing back over the sheet).
#[test]
fn a_sheet_edge_is_left_outward_whatever_the_blend_s_direction() {
    let mut k = Kernel::default();
    // the sheet [0, 20] x [0, 10] in z = 0
    let mut b = create_plane(&mut k, Point3::ZERO, 20.0, 10.0).unwrap();
    let front = pick(&k, &b, [10.0, 0.0, 0.0]);
    let right = pick(&k, &b, [20.0, 5.0, 0.0]);
    for toward in [
        Vec3::Y,
        Vec3::new(0.0, -1.0, 0.0),
        Vec3::Z,
        Vec3::new(1.0, 1.0, -1.0),
    ] {
        // each edge, its outward direction, and the point of the edge's line nearest a station
        for (edge, out, on_edge) in [
            (front, Vec3::new(0.0, -1.0, 0.0), Point3::new(0.0, 0.0, 0.0)),
            (right, Vec3::X, Point3::new(20.0, 0.0, 0.0)),
        ] {
            let frames = section_frames_outward(&k, &mut b, &[edge], toward, 5).unwrap();
            assert_eq!(frames.len(), 5);
            for f in &frames {
                // the station lies on the edge's line: no part along the outward direction off it
                let off = (f.p - on_edge).dot(out).abs();
                assert!(off <= 1e-12 && f.p.z.abs() <= 1e-12, "{:?}", f.p);
                assert!(near(f.leave, out, 1e-12), "{toward:?}: {:?}", f.leave);
                assert!(f.bend.length() <= 1e-12 && f.bend_change.length() <= 1e-12);
            }
        }
    }
}

/// A box's top front edge bounds two faces: `toward` breaks the tie. Leaving towards -y the top
/// face is left (out across the edge, -y); leaving upwards the front face is (out across the
/// edge, +z).
#[test]
fn between_two_faces_the_blend_s_direction_picks_the_face() {
    let mut k = Kernel::default();
    let mut b = create_box(&mut k, Point3::ZERO, 20.0, 10.0, 5.0).unwrap();
    let e = pick(&k, &b, [10.0, 0.0, 5.0]);
    for (toward, out) in [
        (Vec3::new(0.0, -1.0, 0.1), Vec3::new(0.0, -1.0, 0.0)),
        (Vec3::new(0.0, 0.1, 1.0), Vec3::Z),
    ] {
        let frames = section_frames_outward(&k, &mut b, &[e], toward, 5).unwrap();
        for f in &frames {
            assert!(near(f.leave, out, 1e-12), "{toward:?}: {:?}", f.leave);
        }
    }
}

/// A cylinder's top rim left outward up its wall's continuation: straight up at every station,
/// with no bend (the wall's generators are straight), as `section_frames` reads the wall left
/// along its axis.
#[test]
fn a_cylinder_rim_left_outward_up_its_wall_is_straight() {
    let mut k = Kernel::default();
    let mut b = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
    let rim = pick(&k, &b, [0.0, 5.0, 10.0]);
    let frames = section_frames_outward(&k, &mut b, &[rim], Vec3::Z, 9).unwrap();
    assert_eq!(frames.len(), 9);
    for f in &frames {
        assert!((f.p.z - 10.0).abs() <= 1e-9 && (det::hypot(f.p.x, f.p.y) - 5.0).abs() <= 1e-9);
        assert!(near(f.leave, Vec3::Z, 1e-9), "{:?}", f.leave);
        assert!(f.bend.length() <= 1e-9, "{:?}", f.bend);
        assert!(f.bend_change.length() <= 1e-9, "{:?}", f.bend_change);
    }
}

/// The closed chain `chain` of `b` at `stations` stations from its own start.
fn stops_round(k: &Kernel, b: &Brep, chain: &[EdgeId], stations: usize) -> Vec<Stop> {
    let section = ClosedSection::of_edges(k, b, chain).unwrap();
    let place = pair_closed_sections(std::slice::from_ref(&section), 0)
        .unwrap()
        .places[0];
    section.stops(k, place, stations).unwrap()
}

/// A cylinder's top rim of radius 5 with a circle of radius 6 in its plane, its middle 9 aside.
/// On average the step to the partner runs out of the top face, by 1, and never up the wall, so
/// the top is left all round. The stations whose own partner lies inwards follow.
#[test]
fn a_round_rim_is_left_over_one_face_all_round() {
    let mut k = Kernel::default();
    let mut b = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
    let rim = [pick(&k, &b, [0.0, 5.0, 10.0])];
    let stops = stops_round(&k, &b, &rim, 41);
    let radial = |p: Point3| Vec3::new(p.x / 5.0, p.y / 5.0, 0.0);
    let paired: Vec<Point3> = stops
        .iter()
        .map(|s| s.p + radial(s.p) + Vec3::new(9.0, 0.0, 0.0))
        .collect();
    let frames = chain_frames_outward(&k, &mut b, &rim, &stops, &paired, true).unwrap();
    assert_eq!(frames.len(), 41);
    assert_eq!(frames.first(), frames.last());
    for f in &frames {
        assert!(near(f.leave, radial(f.p), 1e-6), "{:?}: {:?}", f.p, f.leave);
    }
}

/// A rim whose curve stops 5e-4 short of the vertex it set off from is closed: it comes back to
/// that vertex.
#[test]
fn a_rim_that_comes_back_to_its_vertex_is_closed_whatever_its_curve_s_gap() {
    use solidcore::geom::extent1d::Extent1d;
    use solidcore::topology::edge;

    let mut k = Kernel::default();
    let mut b = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
    let rim = pick(&k, &b, [0.0, 5.0, 10.0]);
    let whole = edge::interval(&b, rim).unwrap();
    let short = Extent1d::from_min_max(whole.min(), whole.max() - 1e-4);
    edge::set_interval(&mut b, rim, &short).unwrap();
    let section = ClosedSection::of_edges(&k, &b, &[rim]).unwrap();
    let pairing = pair_closed_sections(std::slice::from_ref(&section), 0).unwrap();
    assert!(!pairing.corners);
}

/// A box's top rim, 60 round, at 61 stations: one a unit, so four are its corners. Towards points
/// outside in its plane the top face is left, square to each edge, and at a corner along the
/// middle of the two edges' directions. Towards points above the four walls are, straight up,
/// corners too: one side of the rim, though it is four faces.
#[test]
fn a_box_rim_is_left_over_one_side_with_the_middle_direction_at_its_corners() {
    let mut k = Kernel::default();
    let mut b = create_box(&mut k, Point3::ZERO, 20.0, 10.0, 5.0).unwrap();
    let rim = [
        [10.0, 0.0, 5.0],
        [20.0, 5.0, 5.0],
        [10.0, 10.0, 5.0],
        [0.0, 5.0, 5.0],
    ]
    .map(|p| pick(&k, &b, p));
    let stops = stops_round(&k, &b, &rim, 61);
    // out of the rectangle 20 by 10, along both axes at a corner
    let out = |p: Point3| {
        let along = |c: f64, size: f64| {
            if c < 1e-6 {
                -1.0
            } else if c > size - 1e-6 {
                1.0
            } else {
                0.0
            }
        };
        Vec3::new(along(p.x, 20.0), along(p.y, 10.0), 0.0)
            .unitize()
            .unwrap()
    };
    let corners = stops[..60]
        .iter()
        .filter(|s| out(s.p).x.abs() > 0.1 && out(s.p).y.abs() > 0.1)
        .count();
    assert_eq!(corners, 4);
    for up in [false, true] {
        let way = |p: Point3| if up { Vec3::Z } else { out(p) };
        let paired: Vec<Point3> = stops.iter().map(|s| s.p + way(s.p) * 3.0).collect();
        let frames = chain_frames_outward(&k, &mut b, &rim, &stops, &paired, true).unwrap();
        for f in &frames {
            assert!(near(f.leave, way(f.p), 1e-6), "{:?}: {:?}", f.p, f.leave);
        }
    }
}

/// The refusals of the outward frames.
#[test]
fn malformed_outward_frame_queries_are_refused() {
    let mut k = Kernel::default();
    let mut b = create_box(&mut k, Point3::ZERO, 20.0, 10.0, 5.0).unwrap();
    let e = pick(&k, &b, [10.0, 0.0, 5.0]);
    let invalid = |r: solidcore::Result<Vec<_>>, why: &str| match r {
        Err(SolidError::InvalidInput { reason, .. }) => {
            assert!(reason.starts_with(why), "{reason:?} is not {why:?}");
        }
        other => panic!("{other:?}: expected {why:?}"),
    };
    invalid(
        section_frames_outward(&k, &mut b, &[e], Vec3::Y, 1),
        "a section's frames take 2 to 257 stations",
    );
    invalid(
        section_frames_outward(&k, &mut b, &[e], Vec3::new(f64::NAN, 0.0, 0.0), 5),
        "a direction towards the blend that is not finite",
    );
    invalid(
        section_frames_outward(&k, &mut b, &[e], Vec3::new(0.0, 0.0, 0.0), 5),
        "a direction towards the blend of no length",
    );
    invalid(
        section_frames_outward(&k, &mut b, &[], Vec3::Y, 5),
        "an empty chain",
    );
}

/// A chain of three legs, 3, 4 and 12 long (19 in all), at 20 stations: one a unit of arc
/// length apart, so the corners are stations 3 and 7 and the rest lie on the legs at whole
/// lengths. Every frame leaves as asked, with no bend. Drawn the other way round, the stations
/// are the same points in the opposite order.
#[test]
fn a_chain_of_points_is_read_at_even_arc_length() {
    let pts = [
        Point3::ZERO,
        Point3::new(3.0, 0.0, 0.0),
        Point3::new(3.0, 4.0, 0.0),
        Point3::new(3.0, 4.0, 12.0),
    ];
    let leave = Vec3::new(0.0, 0.0, 2.5);
    let frames = point_frames(&pts, leave, 20).unwrap();
    assert_eq!(frames.len(), 20);
    let at = |s: f64| {
        if s <= 3.0 {
            Point3::new(s, 0.0, 0.0)
        } else if s <= 7.0 {
            Point3::new(3.0, s - 3.0, 0.0)
        } else {
            Point3::new(3.0, 4.0, s - 7.0)
        }
    };
    for (i, f) in frames.iter().enumerate() {
        assert!(near(f.p, at(i as f64), 1e-12), "station {i}: {:?}", f.p);
        assert_eq!(f.leave, leave);
        assert_eq!((f.bend, f.bend_change), (Vec3::ZERO, Vec3::ZERO));
    }
    assert_eq!((frames[0].p, frames[19].p), (pts[0], pts[3]));
    let mut back = pts;
    back.reverse();
    let turned = point_frames(&back, leave, 20).unwrap();
    for (a, b) in frames.iter().zip(turned.iter().rev()) {
        assert!(near(a.p, b.p, 1e-12), "{:?} {:?}", a.p, b.p);
    }
}

/// A point repeating the one before it adds no length, so it moves no station; two stations
/// are the chain's ends.
#[test]
fn a_repeated_point_moves_no_station() {
    let pts = [
        Point3::ZERO,
        Point3::new(3.0, 0.0, 0.0),
        Point3::new(3.0, 0.0, 0.0),
        Point3::new(3.0, 4.0, 0.0),
    ];
    let once = [pts[0], pts[1], pts[3]];
    let a = point_frames(&pts, Vec3::Z, 8).unwrap();
    let b = point_frames(&once, Vec3::Z, 8).unwrap();
    assert_eq!(a, b);
    let ends = point_frames(&pts, Vec3::Z, 2).unwrap();
    assert_eq!(
        ends.iter().map(|f| f.p).collect::<Vec<_>>(),
        vec![pts[0], pts[3]]
    );
}

/// The refusals of a chain of points.
#[test]
fn malformed_point_chains_are_refused() {
    let invalid = |r: solidcore::Result<Vec<_>>, why: &str| match r {
        Err(SolidError::InvalidInput { reason, .. }) => {
            assert!(reason.starts_with(why), "{reason:?} is not {why:?}");
        }
        other => panic!("{other:?}: expected {why:?}"),
    };
    let line = [Point3::ZERO, Point3::new(1.0, 0.0, 0.0)];
    invalid(
        point_frames(&line, Vec3::Z, 1),
        "a section's frames take 2 to 257 stations",
    );
    invalid(
        point_frames(&line, Vec3::Z, 258),
        "a section's frames take 2 to 257 stations",
    );
    invalid(
        point_frames(&line, Vec3::new(f64::NAN, 0.0, 0.0), 5),
        "a leave direction that is not finite",
    );
    invalid(
        point_frames(
            &[Point3::ZERO, Point3::new(f64::INFINITY, 0.0, 0.0)],
            Vec3::Z,
            5,
        ),
        "a point that is not finite",
    );
    invalid(point_frames(&[], Vec3::Z, 5), "a chain of no length");
    invalid(
        point_frames(&[Point3::ZERO], Vec3::Z, 5),
        "a chain of no length",
    );
    invalid(
        point_frames(&[Point3::ZERO, Point3::ZERO], Vec3::Z, 5),
        "a chain of no length",
    );
}

/// A section held by position alone takes the stations `section_frames` reads, point for point,
/// leaves along the unit of `leave` and bends nowhere, and reads no face: along a sheet's normal,
/// where `section_frames` has no plane to leave in, the stations are still returned.
#[test]
fn section_positions_take_the_frames_stations_and_read_no_face() {
    use solidcore::nurbs::math::{CPoint, NOW};
    use solidcore::nurbs::srf_basic::Surface as Net;

    let mut k = Kernel::default();
    let b = create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap();
    let rim = pick(&k, &b, [0.0, 5.0, 10.0]);
    let down = Vec3::new(0.0, 0.0, -1.0);
    let frames = section_frames(&k, &b, &[rim], down, &opts(9)).unwrap();
    let held = section_positions(&k, &b, &[rim], Vec3::new(0.0, 0.0, -5.0), 9).unwrap();
    assert_eq!(held.len(), 9);
    for (h, f) in held.iter().zip(&frames) {
        assert_eq!(h.p, f.p);
        assert_eq!(h.leave, down);
        assert_eq!((h.bend, h.bend_change), (Vec3::ZERO, Vec3::ZERO));
    }

    // the sheet z = x^2 + x^3, as in the curvature test; its edge at x = 0, left along its normal
    let rows = [
        (-2.0, -4.0),
        (-4.0 / 3.0, 4.0 / 3.0),
        (-2.0 / 3.0, 0.0),
        (0.0, 0.0),
        (1.0 / 3.0, 0.0),
        (2.0 / 3.0, 1.0 / 3.0),
        (1.0, 2.0),
    ]
    .into_iter()
    .map(|(x, z)| [-1.0, 1.0].map(|y| CPoint::new(x, y, z, NOW)).to_vec())
    .collect();
    let net = Net::new(
        rows,
        3,
        1,
        vec![-1.0, -1.0, -1.0, -1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        vec![-1.0, -1.0, 1.0, 1.0],
    )
    .unwrap();
    let (sheet, edge) = positive_u_sheet(&mut k, net);
    assert!(section_frames(&k, &sheet, &[edge], Vec3::Z, &opts(5)).is_err());
    let held = section_positions(&k, &sheet, &[edge], Vec3::Z, 5).unwrap();
    assert_eq!(held.len(), 5);
    for (i, h) in held.iter().enumerate() {
        assert!(h.p.x.abs() < 1e-10 && h.p.z.abs() < 1e-10, "{:?}", h.p);
        assert!((h.p.y - (-1.0 + 0.5 * i as f64)).abs() < 1e-9, "{:?}", h.p);
        assert_eq!(h.leave, Vec3::Z);
        assert_eq!((h.bend, h.bend_change), (Vec3::ZERO, Vec3::ZERO));
    }
}

/// The refusals a section held by position names: its station count, a `leave` not finite or of
/// no length, and a chain that is empty or does not join.
#[test]
fn malformed_position_queries_are_refused() {
    let mut k = Kernel::default();
    let b = create_box(&mut k, Point3::ZERO, 20.0, 10.0, 5.0).unwrap();
    let top_front = pick(&k, &b, [10.0, 0.0, 5.0]);
    let bottom_back = pick(&k, &b, [10.0, 10.0, 0.0]);
    let invalid = |r: solidcore::Result<Vec<_>>, why: &str| match r {
        Err(SolidError::InvalidInput { reason, .. }) => {
            assert!(reason.starts_with(why), "{reason:?} is not {why:?}");
        }
        other => panic!("{other:?}: expected {why:?}"),
    };
    for count in [1, 258] {
        invalid(
            section_positions(&k, &b, &[top_front], Vec3::Y, count),
            "a section's frames take 2 to 257 stations",
        );
    }
    for bad in [
        Vec3::new(f64::NAN, 0.0, 1.0),
        Vec3::new(f64::INFINITY, 0.0, 0.0),
    ] {
        invalid(
            section_positions(&k, &b, &[top_front], bad, 5),
            "a leave direction that is not finite",
        );
    }
    invalid(
        section_positions(&k, &b, &[top_front], Vec3::ZERO, 5),
        "a leave direction of no length",
    );
    invalid(section_positions(&k, &b, &[], Vec3::Y, 5), "an empty chain");
    invalid(
        section_positions(&k, &b, &[top_front, bottom_back], Vec3::Y, 5),
        "a chain whose edges do not join end to start",
    );
}

/// Four open sections up a ladder, the second and fourth drawn back: each of those is turned,
/// the third (drawn as the first, so as the second once turned) is not. A section square to the
/// one before, its ends as far from either end, is a tie and is kept.
#[test]
fn open_sections_are_turned_to_run_as_the_one_before() {
    let k = Kernel::default();
    let rung = |x0: f64, x1: f64, z: f64| [Point3::new(x0, 0.0, z), Point3::new(x1, 0.0, z)];
    let ladder = [
        rung(0.0, 10.0, 0.0),
        rung(10.0, 0.0, 5.0),
        rung(0.0, 10.0, 10.0),
        rung(10.0, 0.0, 15.0),
    ];
    assert_eq!(
        open_section_turns(&k, &ladder).unwrap(),
        vec![false, true, false, true]
    );
    let across = [
        rung(-5.0, 5.0, 0.0),
        [Point3::new(0.0, -5.0, 5.0), Point3::new(0.0, 5.0, 5.0)],
    ];
    assert_eq!(open_section_turns(&k, &across).unwrap(), vec![false, false]);
    assert_eq!(open_section_turns(&k, &[]).unwrap(), Vec::<bool>::new());
}

/// A closed section (its ends within the kernel's zone tolerance, 1e-5) is not supported, and a
/// point not finite is refused; ends 1e-4 apart are an open section.
#[test]
fn closed_or_malformed_sections_are_not_turned() {
    let k = Kernel::default();
    let invalid = |r: solidcore::Result<Vec<bool>>, why: &str| match r {
        Err(SolidError::InvalidInput { reason, .. } | SolidError::Unsupported { reason, .. }) => {
            assert!(reason.starts_with(why), "{reason:?} is not {why:?}");
        }
        other => panic!("{other:?}: expected {why:?}"),
    };
    assert!(matches!(
        open_section_turns(&k, &[[Point3::ZERO, Point3::ZERO]]),
        Err(SolidError::Unsupported { .. })
    ));
    let open = [Point3::ZERO, Point3::new(10.0, 0.0, 0.0)];
    let near_shut = [Point3::ZERO, Point3::new(1e-6, 0.0, 0.0)];
    invalid(
        open_section_turns(&k, &[open, near_shut]),
        "a closed section",
    );
    invalid(
        open_section_turns(&k, &[[Point3::ZERO, Point3::ZERO]]),
        "a closed section",
    );
    invalid(
        open_section_turns(&k, &[[Point3::ZERO, Point3::new(f64::NAN, 0.0, 0.0)]]),
        "a section end that is not finite",
    );
    let barely_open = [Point3::ZERO, Point3::new(1e-4, 0.0, 0.0)];
    assert_eq!(
        open_section_turns(&k, &[open, barely_open]).unwrap(),
        vec![false, false]
    );
}

#[test]
fn outward_frames_read_material_span_at_interior_knot_on_trimmed_face() {
    use solidcore::nurbs::math::{CPoint, NOW};
    use solidcore::nurbs::srf_basic::Surface as Net;

    // C1 join at u = 0 between a flat trimmed-away span u in [-1, 0] (z = 0)
    // and the material span u in [0, 1] (z = x^2 + x^3).
    let rows = [
        (-1.0, 0.0),
        (-2.0 / 3.0, 0.0),
        (-1.0 / 3.0, 0.0),
        (0.0, 0.0),
        (1.0 / 3.0, 0.0),
        (2.0 / 3.0, 1.0 / 3.0),
        (1.0, 2.0),
    ]
    .into_iter()
    .map(|(x, z)| [-1.0, 1.0].map(|y| CPoint::new(x, y, z, NOW)).to_vec())
    .collect();
    let net = Net::new(
        rows,
        3,
        1,
        vec![-1.0, -1.0, -1.0, -1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        vec![-1.0, -1.0, 1.0, 1.0],
    )
    .unwrap();
    let mut k = Kernel::default();
    let (mut sheet, edge) = positive_u_sheet(&mut k, net);
    let frames =
        section_frames_outward(&k, &mut sheet, &[edge], Vec3::new(-1.0, 0.0, 0.0), 3).unwrap();
    assert_eq!(frames.len(), 3);
    for f in &frames {
        assert!(
            near(f.leave, Vec3::new(-1.0, 0.0, 0.0), 1e-12),
            "{:?}",
            f.leave
        );
        assert!((f.bend.z - 2.0).abs() < 1e-9, "{:?}", f.bend);
        assert!(
            (f.bend_change.z - (-6.0)).abs() < 1e-9,
            "{:?}",
            f.bend_change
        );
    }

    // C0 fold z = |x| trimmed to u in [0, 1].
    let fold_rows = [-1.0_f64, 0.0, 1.0]
        .into_iter()
        .map(|x| {
            [-1.0, 1.0]
                .map(|y| CPoint::new(x, y, x.abs(), NOW))
                .to_vec()
        })
        .collect();
    let fold_net = Net::new(
        fold_rows,
        1,
        1,
        vec![-1.0, -1.0, 0.0, 1.0, 1.0],
        vec![-1.0, -1.0, 1.0, 1.0],
    )
    .unwrap();
    let (mut fold_sheet, fold_edge) = positive_u_sheet(&mut k, fold_net);
    let fold_frames = section_frames_outward(
        &k,
        &mut fold_sheet,
        &[fold_edge],
        Vec3::new(-1.0, 0.0, 0.0),
        3,
    )
    .unwrap();
    let expected_leave = Vec3::new(-1.0, 0.0, -1.0).unitize().unwrap();
    assert_eq!(fold_frames.len(), 3);
    for f in &fold_frames {
        assert!(near(f.leave, expected_leave, 1e-12), "{:?}", f.leave);
        assert!(f.bend.length() < 1e-9, "{:?}", f.bend);
        assert!(f.bend_change.length() < 1e-9, "{:?}", f.bend_change);
    }

    // Sheared corner: S(u, v) = (u + v, v, f(v)) with f(v) = 0 for v < 0 and
    // f(v) = v^2 + v^3 for v >= 0, trimmed to [0, 1]^2. At the lower endpoint
    // (0, 0) of edge u = 0, outward leave = (-1, 1, 0) / sqrt(2) gives du < 0
    // and dv > 0; endpoint selection must follow the edge's inward tangent
    // (+v) so it reads the retained v >= 0 span instead of the discarded v < 0 span.
    let v_pts = [
        (-1.0, 0.0),
        (-2.0 / 3.0, 0.0),
        (-1.0 / 3.0, 0.0),
        (0.0, 0.0),
        (1.0 / 3.0, 0.0),
        (2.0 / 3.0, 1.0 / 3.0),
        (1.0, 2.0),
    ];
    let sheared_rows = [0.0, 1.0]
        .into_iter()
        .map(|u| {
            v_pts
                .into_iter()
                .map(|(v, z)| CPoint::new(u + v, v, z, NOW))
                .collect()
        })
        .collect();
    let sheared_net = Net::new(
        sheared_rows,
        1,
        3,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![-1.0, -1.0, -1.0, -1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    )
    .unwrap();
    let (mut sheared_sheet, sheared_edge) = {
        use solidcore::geom::extent2d::Extent2d;
        use solidcore::geom::tol::USE_DEFAULT;
        use solidcore::nurbs::b_spline_surface::BSplineSurface;
        use solidcore::surface::surface::Surface;
        use solidcore::topology::brep::{p3::new_brep, sheet::face_on};

        let surface = Surface::from(BSplineSurface::from_nurb(sheared_net, false));
        let mut sheet = new_brep(&mut k, USE_DEFAULT, USE_DEFAULT).unwrap();
        let trim = Extent2d::from_points(Point2::new(0.0, 0.0), Point2::new(1.0, 1.0));
        face_on(&mut k, &mut sheet, surface, &trim).unwrap();
        let edge = pick(&k, &sheet, [0.5, 0.5, 0.375]);
        (sheet, edge)
    };
    let sheared_frames = section_frames_outward(
        &k,
        &mut sheared_sheet,
        &[sheared_edge],
        Vec3::new(-1.0, 1.0, 0.0),
        3,
    )
    .unwrap();
    assert_eq!(sheared_frames.len(), 3);
    let corner = sheared_frames
        .iter()
        .find(|f| f.p.distance(Point3::ZERO) < 1e-9)
        .expect("sheared corner endpoint frame");
    assert!(
        near(
            corner.leave,
            Vec3::new(-1.0, 1.0, 0.0).unitize().unwrap(),
            1e-12
        ),
        "{:?}",
        corner.leave
    );
    assert!((corner.bend.z - 1.0).abs() < 1e-9, "{:?}", corner.bend);
    assert!(
        (corner.bend_change.z - 3.0 / 2.0_f64.sqrt()).abs() < 1e-9,
        "{:?}",
        corner.bend_change
    );
}

/// A chain that no one face bounds, read part by part: on a box
/// of 20 by 10 by 5, its top front edge (20), the vertical edge at its end (5) and the bottom
/// edge of the side beside that (10). The first two bound the front, the third does not, so the
/// chain breaks at 25 of its 35 mm. Each part's frames leave in its own face's plane, and the
/// two parts share the station they meet at.
#[test]
fn a_chain_over_several_faces_is_read_between_its_breaks() {
    use solidcore::sweep::section_blend::{
        face_breaks, section_frames_in_parts, section_positions_in_parts,
    };
    let mut k = Kernel::default();
    let b = create_box(&mut k, Point3::ZERO, 20.0, 10.0, 5.0).unwrap();
    let chain = [[10.0, 0.0, 5.0], [20.0, 0.0, 2.5], [20.0, 5.0, 0.0]].map(|p| pick(&k, &b, p));
    assert!(face_breaks(&k, &b, &chain[..2]).unwrap().is_empty());
    let breaks = face_breaks(&k, &b, &chain).unwrap();
    assert_eq!(breaks.len(), 1);
    assert!((breaks[0] - 25.0 / 35.0).abs() < 1e-12, "{breaks:?}");
    let leave = Vec3::new(1.0, 2.0, -3.0);
    assert!(section_frames(&k, &b, &chain, leave, &opts(5)).is_err());

    let parts = [[0.0, breaks[0]], [breaks[0], 1.0]];
    let frames = section_frames_in_parts(&k, &b, &chain, leave, &opts(6), &parts).unwrap();
    let [front, rest] = &frames[..] else {
        panic!("two parts: {frames:?}")
    };
    // the front is the plane y = 0; its stations stand 5 mm apart, the last on the vertical edge's end
    let in_front = Vec3::new(1.0, 0.0, -3.0).unitize().unwrap();
    for (i, f) in front.iter().enumerate() {
        let s = 5.0 * i as f64;
        let at = if s <= 20.0 {
            Point3::new(s, 0.0, 5.0)
        } else {
            Point3::new(20.0, 0.0, 25.0 - s)
        };
        assert!(
            near(f.p, at, 1e-9) && near(f.leave, in_front, 1e-12),
            "{f:?}"
        );
    }
    // the third edge bounds the side x = 20 and the bottom z = 0: the side's plane keeps
    // sqrt(13) of `leave`, the bottom's sqrt(5)
    let in_side = Vec3::new(0.0, 2.0, -3.0).unitize().unwrap();
    for (i, f) in rest.iter().enumerate() {
        assert!(
            near(f.p, Point3::new(20.0, 2.0 * i as f64, 0.0), 1e-9)
                && near(f.leave, in_side, 1e-12),
            "{f:?}"
        );
    }
    assert_eq!(front[5].p, rest[0].p);
    let held = section_positions_in_parts(&k, &b, &chain, leave, 6, &parts).unwrap();
    assert!(held
        .iter()
        .flatten()
        .zip(frames.iter().flatten())
        .all(|(h, f)| h.p == f.p));

    // The vertical edge alone also bounds the side, which keeps all of this direction, and the
    // front 1 / sqrt(10) of it: a part on that edge still runs in the front, as its whole run does.
    let sideways = Vec3::new(0.0, 3.0, -1.0);
    let parts = [[0.0, 22.0 / 35.0], [22.0 / 35.0, breaks[0]]];
    let one_run = section_frames_in_parts(&k, &b, &chain, sideways, &opts(5), &parts).unwrap();
    let down = Vec3::new(0.0, 0.0, -1.0);
    assert!(
        one_run.iter().flatten().all(|f| near(f.leave, down, 1e-12)),
        "{one_run:?}"
    );

    for part in [
        [0.5, 0.5],
        [0.7, 0.2],
        [-0.1, 0.5],
        [0.5, 1.1],
        [f64::NAN, 1.0],
    ] {
        assert!(
            section_frames_in_parts(&k, &b, &chain, leave, &opts(5), &[part]).is_err(),
            "{part:?}"
        );
    }
}

/// Two strips of a blend take one frame where they meet, and strips that leave there in
/// different directions are refused: by 0.001 rad, over the 0.01 degree given, at an end held
/// past G0, and not at one held by position.
#[test]
fn strips_share_the_frame_they_meet_at() {
    use solidcore::sweep::section_blend::{share_corners, EndOrder, SectionFrame};
    let frame = |x: f64, z: f64, tilt: f64| SectionFrame {
        p: Point3::new(x, 0.0, z),
        leave: Vec3::new(0.0, det::sin(tilt), -det::cos(tilt)),
        bend: Vec3::ZERO,
        bend_change: Vec3::ZERO,
    };
    let strip = |x: f64, tilt: f64| {
        vec![
            vec![frame(x, 0.0, tilt), frame(x + 1.0, 0.0, tilt)],
            vec![frame(x, -5.0, 0.0), frame(x + 1.0, -5.0, 0.0)],
        ]
    };
    let angle = 0.01;
    let g1 = [EndOrder::G1, EndOrder::G0];
    let mut close = [strip(0.0, 0.0), strip(1.0, 1e-9)];
    share_corners(&mut close, g1, angle).unwrap();
    assert_eq!(close[1][0][0], close[0][0][1]);
    assert_ne!(close[1][0][1].leave, close[0][0][1].leave);
    assert!(share_corners(&mut [strip(0.0, 0.0), strip(1.0, 1e-3)], g1, angle).is_err());
    assert!(share_corners(
        &mut [strip(0.0, 0.0), strip(1.0, 1e-3)],
        [EndOrder::G0; 2],
        angle
    )
    .is_ok());
    assert!(share_corners(&mut [strip(0.0, 0.0), strip(1.5, 0.0)], g1, angle).is_err());
    // corners 0.0005 mm apart are two places, however far the next section is
    assert!(share_corners(&mut [strip(0.0, 0.0), strip(1.0005, 0.0)], g1, angle).is_err());
    // the angle is judged whatever the length of the directions
    let mut short = [strip(0.0, 0.0), strip(1.0, 0.1)];
    for f in short.iter_mut().flatten().flatten() {
        f.leave *= 0.01;
    }
    assert!(share_corners(&mut short, g1, angle).is_err());
}

/// Each section of a blend is cut at the ends' breaks, in its own direction. A wall broken at a
/// third against one of three equal faces picked from its other end: two thirds from there is a
/// third from here, up to rounding, so there are two cuts and not three. With as many breaks at
/// both ends the section midway takes the mean of each pair.
#[test]
fn strips_are_cut_where_either_end_changes_face() {
    use solidcore::sweep::section_blend::strip_parts;
    let close = |got: &[[f64; 2]], want: &[[f64; 2]]| {
        got.len() == want.len()
            && got
                .iter()
                .flatten()
                .zip(want.iter().flatten())
                .all(|(g, w)| (g - w).abs() < 1e-12)
    };
    let third = 1.0 / 3.0;
    let parts = strip_parts(
        [&[10.0 / 30.0], &[10.0 / 30.0, 20.0 / 30.0]],
        &[false, true],
    );
    assert!(
        close(
            &parts[0],
            &[[0.0, third], [third, 2.0 * third], [2.0 * third, 1.0]]
        ),
        "{parts:?}"
    );
    assert!(
        close(
            &parts[1],
            &[[2.0 * third, 1.0], [third, 2.0 * third], [0.0, third]]
        ),
        "{parts:?}"
    );
    let parts = strip_parts([&[0.2], &[0.6]], &[false; 3]);
    assert!(close(&parts[1], &[[0.0, 0.4], [0.4, 1.0]]), "{parts:?}");
    let parts = strip_parts([&[0.5], &[]], &[false; 2]);
    assert!(
        parts.iter().all(|p| close(p, &[[0.0, 0.5], [0.5, 1.0]])),
        "{parts:?}"
    );
    // a face of half a millionth of the first chain, beside a break of the other end within a
    // millionth of both its ends: every part still runs forward
    let parts = strip_parts([&[0.5, 0.500_000_5], &[0.500_000_9]], &[false; 2]);
    assert!(
        parts.iter().flatten().all(|[from, to]| from < to),
        "{parts:?}"
    );
}
