//! Blends the unit tests build on, here and in the layer crates above (`test-support`).

use super::*;
use crate::surface::procedural_blend::ProceduralBlend;

/// A ball of radius 2 between the planes y = 0 (side -1) and z = 0 (side +1) along the
/// leader (0, 2, 2) -> (10, 2, 2), of order `order`, on a toy net (a unit square, bound
/// 1e-3); with `certified`, on its own net and bound ([`net_of_definition`]). The planes
/// run to x = 20, so the feet have room along.
pub fn round_blend(order: u32, certified: bool) -> (Kernel, ProceduralBlend) {
    round_blend_with(order, certified, 0.5)
}

/// [`round_blend`] of order 1 on its own net, stated to lie within `bound` of it.
pub(crate) fn round_blend_within(bound: f64) -> (Kernel, ProceduralBlend) {
    round_blend_made(1, true, 0.5, Some(bound))
}

/// [`round_blend`] with the G^n section's thumbweight rule `thumbweight`.
pub(crate) fn round_blend_with(
    order: u32,
    certified: bool,
    thumbweight: f64,
) -> (Kernel, ProceduralBlend) {
    round_blend_made(order, certified, thumbweight, None)
}

fn round_blend_made(
    order: u32,
    certified: bool,
    thumbweight: f64,
    stated: Option<f64>,
) -> (Kernel, ProceduralBlend) {
    use crate::blend::fillet_section::recertify::net_of_definition;
    use crate::blend::fillet_section::section::GnSectionFsg;
    use crate::geom::vector3d::Point3;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::surface::procedural_blend::BlendDefinitionInput;
    let kk = Kernel::default();
    let (l, r) = (10.0, 2.0);
    let bilinear =
        |p: [Point3; 4]| BSplineSurface::create_bilinear_surface(p[0], p[1], p[2], p[3]).unwrap();
    let o = Point3::new(0.0, 0.0, 0.0);
    let a = Surface::from(bilinear([
        o,
        Point3::new(2.0 * l, 0.0, 0.0),
        Point3::new(0.0, 0.0, l),
        Point3::new(2.0 * l, 0.0, l),
    ]));
    let b = Surface::from(bilinear([
        o,
        Point3::new(2.0 * l, 0.0, 0.0),
        Point3::new(0.0, l, 0.0),
        Point3::new(2.0 * l, l, 0.0),
    ]));
    let toy = bilinear([
        o,
        Point3::new(1.0, 0.0, 0.0),
        Point3::new(0.0, 1.0, 0.0),
        Point3::new(1.0, 1.0, 0.0),
    ]);
    let line = |a: Point3, b: Point3| BSplineCurve::create_line_segment(3, a, b).unwrap();
    let leader = line(Point3::new(0.0, r, r), Point3::new(l, r, r));
    let seed = line(Point3::new(0.0, r / l, 0.0), Point3::new(0.5, r / l, 0.0));
    let input = BlendDefinitionInput {
        supports: [&a, &b],
        sides: [-1.0, 1.0],
        offsets: [r, r],
        law: None,
        order,
        thumbweight: if order >= 2 { thumbweight } else { 0.0 },
        leader: &leader,
        seeds: [&seed, &seed],
        bound: 1e-3,
        chamfer: None,
    };
    let valid = |n: u32, w: f64| GnSectionFsg::is_valid(n as usize, w);
    let pb = ProceduralBlend::create(&kk, &toy, &input, valid).unwrap();
    if !certified {
        return (kk, pb);
    }
    let (net, proved) = net_of_definition(&kk, &pb, 1e-12).unwrap();
    let bound = stated.unwrap_or(proved);
    let input = BlendDefinitionInput { bound, ..input };
    let pb = ProceduralBlend::create(&kk, &net, &input, valid).unwrap();
    (kk, pb)
}
