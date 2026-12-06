//! The tests of `surface::extend` that build blends: they run above the blend layer.

use crate::geom::vector3d::Vec3;
use crate::surface::extend::*;
use crate::surface::side::BoxSide;
use crate::surface::surface::Surface;
use crate::surface::surface::SurfaceKind;
use crate::Kernel;
use std::f64::consts::PI;

fn k() -> Kernel {
    Kernel::default()
}

/// The octant ball patch of radius 2 about `(1, -2, 0.5)`, its pole on +x.
fn octant_ball() -> (Surface, Vec3, f64) {
    let (c, r) = (Vec3::new(1.0, -2.0, 0.5), 2.0);
    let dirs = [Vec3::X, Vec3::Y, Vec3::Z];
    let (net, _, _) =
        crate::blend::blend_corner::ball::ball_triangle_patch(c, r, &dirs, 0, false).unwrap();
    let patch = crate::surface::ball_patch::BallPatch::create(&net, c, r).unwrap();
    (Surface::from(patch), c, r)
}

#[test]
fn a_ball_patch_extends_its_own_net_on_its_sphere_up_to_its_caps() {
    use crate::surface::implicit::{lies_on, Implicit};
    let kk = k();
    let (s, c, r) = octant_ball();
    let SurfaceKind::BallPatch(src) = s.kind() else {
        panic!("not a ball patch");
    };
    let src_net = src.net().gw_nurb().unwrap().clone();
    // a short ask is met on every side but the pole's; a long one stops at the caps: round
    // the pole r times a quarter of the 270 degrees left open, away half the 90 degrees
    // left from the third side to the antipode
    for (d, round, away) in [(0.1, 0.1, 0.1), (100.0, r * 0.375 * PI, r * 0.25 * PI)] {
        let e = s
            .extended_sides(&kk, &BoxSide::ALL, Continuity::Ruled, d)
            .unwrap();
        let SurfaceKind::BallPatch(out) = e.surface.kind() else {
            panic!("{d}: not a ball patch");
        };
        assert_eq!(e.sides[2], SideExtension::Collapsed, "{:?}", e.sides);
        for (i, want) in [(0, round), (1, round), (3, away)] {
            let a = match e.sides[i] {
                SideExtension::Extended(a) if d < 1.0 => a,
                SideExtension::UpToLimit(a) if d > 1.0 => a,
                other => panic!("{d}: side {i}: {other:?}"),
            };
            assert!(
                (a.enclosure.mid() - want).abs() <= 1e-9 * want,
                "{d}: {i}: {a:?}"
            );
        }
        // the source's net bit for bit, the whole result on the sphere
        let out_net = out.net().gw_nurb().unwrap();
        let kept = src_net.cpts().iter().flatten().all(|p| {
            out_net
                .cpts()
                .iter()
                .flatten()
                .any(|q| p.x == q.x && p.y == q.y && p.z == q.z && p.w == q.w)
        });
        assert!(kept, "{d}: the source's net moved");
        assert!(lies_on(
            out.net(),
            &Implicit::Sphere {
                centre: c,
                radius: r
            }
        )
        .unwrap());
        assert!((out.radius() - r).abs() == 0.0 && out.centre() == c);
    }
}

/// A ball patch far from the origin keeps the same small-distance certificate as at the
/// origin; the sphere centre is the local frame for its iso.
#[test]
fn a_far_ball_patch_extends_by_the_same_small_distance_as_at_the_origin() {
    use crate::surface::implicit::{lies_on, Implicit};
    let kk = k();
    for o in [0.0, 1e3, 1e5] {
        let c = Vec3::new(o, o, 0.0);
        let r = 2.0;
        let (net, _, _) = crate::blend::blend_corner::ball::ball_triangle_patch(
            c,
            r,
            &[Vec3::X, Vec3::Y, Vec3::Z],
            0,
            false,
        )
        .unwrap();
        let s = Surface::from(crate::surface::ball_patch::BallPatch::create(&net, c, r).unwrap());
        let d = 1e-3;
        let e = s
            .extended_sides(&kk, &[BoxSide::UMin], Continuity::Natural, d)
            .unwrap_or_else(|err| panic!("at {o:e} by {d:e}: {err:?}"));
        let SideExtension::Extended(a) = e.sides[0] else {
            panic!("at {o:e}: {:?}", e.sides);
        };
        assert!(exact(&a, e.extension, d), "at {o:e}: {a:?}");
        assert!(
            (a.enclosure.mid() - d).abs() <= 1e-12 * d,
            "at {o:e}: {a:?}"
        );
        let SurfaceKind::BallPatch(out) = e.surface.kind() else {
            panic!("not a ball patch");
        };
        assert!(lies_on(
            out.net(),
            &Implicit::Sphere {
                centre: c,
                radius: r
            }
        )
        .unwrap());
    }
}
