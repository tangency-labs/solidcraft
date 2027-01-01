//! The tests of `prism::measure` that build sweeps: they run above it, in `solidcore-sweep`.

use crate::eval::Frame;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::Vec2;
use crate::prism::measure::wall_error;
use crate::prism::profile::Loop2;
use crate::prism::profile::Region2;
use crate::prism::profile::Seg2;
use crate::surface::surface::Surface;
use crate::surface::surface::SurfaceKind;

/// The faces of a 10 x 20 x 30 block, each held as the bilinear net of its own plane, give the
/// band their planes give; with one corner of the net lifted by a tenth of the zone they lose
/// part of it, and lifted by ten zones they give none. The corners of a rectangle with one lifted
/// by `h` have `h = p00 - p01 - p10 + p11` along any near normal, so one is at least `h / 4` off
/// every plane; none is over `h` off the one taken. A direction on the edge of the band given is
/// one the face is proved straight along within the zone.
#[test]
fn a_flat_net_gives_its_plane_s_band_less_what_it_is_off() {
    use crate::geom::tol::ZONE_TOL_3D;
    use crate::nurbs::b_spline_curve::ControlPointForm;
    use crate::prism::measure::{face_run, face_straying, FaceRun};
    let corners =
        [[0.0, 0.0], [10.0, 0.0], [10.0, 20.0], [0.0, 20.0]].map(|[x, y]| Vec2::new(x, y));
    let region = Region2 {
        outer: Loop2 {
            segs: (0..4)
                .map(|i| Seg2::Line {
                    a: corners[i],
                    b: corners[(i + 1) % 4],
                })
                .collect(),
        },
        holes: Vec::new(),
    };
    let frame = Frame {
        origin: [0.0, 0.0, 0.0],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    };
    let zone = ZONE_TOL_3D;
    for share in [0.0, 0.1, 10.0] {
        let mut k = Kernel::default();
        let mut b =
            crate::prism::extrude::extrude_region(&mut k, &frame, &region, 0.0, 30.0).unwrap();
        for f in b.face_list().to_vec() {
            let FaceRun::Plane { slope: plain, .. } = face_run(&k, &b, f, zone, false) else {
                panic!("a block's face is a plane");
            };
            let old = b.face(f).unwrap().surface.clone().unwrap();
            let SurfaceKind::Plane(plane) = old.kind() else {
                panic!("a block's face is a plane");
            };
            let mut net = plane.base_with_nurb().unwrap().into_owned();
            let points = net.control_point_net().unwrap().points;
            let n = (points[1] - points[0])
                .cross(points[2] - points[0])
                .unitize()
                .unwrap();
            let lifted = points[0] + n * (share * zone);
            net.set_control_point(ControlPointForm::NonRational, 0, 0, lifted, 1.0)
                .unwrap();
            let mut new = Surface::from(net);
            new.set_owner(old.owner());
            b.face_mut(f).unwrap().surface = Some(new);
            assert_eq!(face_run(&k, &b, f, zone, false), FaceRun::Other);
            let run = face_run(&k, &b, f, zone, true);
            if share > 1.0 {
                assert_eq!(run, FaceRun::Other);
                continue;
            }
            let FaceRun::Plane { normal, slope, .. } = run else {
                panic!("lifted by {share} of the zone: {run:?}");
            };
            let left = slope / plain;
            assert!(
                left > 1.0 - 2.0 * share - 1e-3 && left < 1.0 - 0.5 * share + 1e-3,
                "lifted by {share} of the zone: {left}"
            );
            let across = normal
                .cross(Vec3::new(normal.y, normal.z, normal.x))
                .unitize()
                .unwrap();
            let d = normal * slope + across * (1.0 - slope * slope).sqrt();
            let strays = face_straying(&k, &b, f, d).unwrap();
            assert!(strays <= zone, "lifted by {share} of the zone: {strays}");
        }
    }
}

/// An extrusion's wall (here a free-form curve swept along z) is bounded by its direction
/// against the prism's, whatever its generator: straight along z, and a degree off is not.
#[test]
fn an_extrusion_wall_is_bounded_by_its_direction() {
    let mut k = Kernel::default();
    let p = |x: f64, y: f64| Vec2::new(x, y);
    let region = Region2 {
        outer: Loop2 {
            segs: vec![
                Seg2::Cubic {
                    p0: p(0.0, 0.0),
                    p1: p(4.0, -2.0),
                    p2: p(8.0, 2.0),
                    p3: p(12.0, 0.0),
                },
                Seg2::Line {
                    a: p(12.0, 0.0),
                    b: p(12.0, 6.0),
                },
                Seg2::Line {
                    a: p(12.0, 6.0),
                    b: p(0.0, 6.0),
                },
                Seg2::Line {
                    a: p(0.0, 6.0),
                    b: p(0.0, 0.0),
                },
            ],
        },
        holes: Vec::new(),
    };
    let frame = Frame {
        origin: [0.0, 0.0, 0.0],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    };
    let b = crate::prism::extrude::extrude_region(&mut k, &frame, &region, 0.0, 120.0).unwrap();
    let extrusions: Vec<&Surface> = b
        .face_list()
        .iter()
        .filter_map(|&f| b.face(f).ok()?.surface.as_ref())
        .filter(|s| matches!(s.kind(), SurfaceKind::SurfOfExtrusion(_)))
        .collect();
    assert_eq!(extrusions.len(), 1);
    let mut work = usize::MAX;
    let along = wall_error(
        extrusions[0],
        Vec3::new(0.0, 0.0, 1.0),
        120.0,
        &mut work,
        true,
    )
    .unwrap();
    assert!(along < 1e-9, "{along}");
    let off = Vec3::new(
        0.0,
        det::sin(1.0_f64.to_radians()),
        det::cos(1.0_f64.to_radians()),
    );
    let skew = wall_error(extrusions[0], off, 120.0, &mut work, true).unwrap();
    // 4 x 120 x sin(1 degree), and the 1024 eps
    assert!(
        (skew - 480.0 * det::sin(1.0_f64.to_radians())).abs() < 1e-9,
        "{skew}"
    );
}
