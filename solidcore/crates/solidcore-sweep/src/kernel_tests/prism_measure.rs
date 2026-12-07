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
