use super::*;
use crate::eval::{Curve, Frame};
use crate::geom::vector2d::Point2;
use crate::math::det;
use crate::surface::from_parameters::plane_axes_square;
use core::f64::consts::PI;

fn k() -> Kernel {
    Kernel {
        fixes: crate::kernel::UpstreamFixes::all(),
        ..Kernel::default()
    }
}

const IDENTITY: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

fn revolution(profile: Curve) -> Record {
    Record::PlacedRevolution {
        profile: Box::new(profile),
        origin: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        matrix: IDENTITY,
        forward: true,
    }
}

fn frame() -> Frame {
    Frame {
        origin: [0.0; 3],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    }
}

fn is_nurbs(f: &FaceSurface) -> bool {
    matches!(f.surface.kind(), SurfaceKind::BSpline(_))
}

/// The points of `s` at its box's corners and middle are at `r` from the z axis.
fn on_cylinder(k: &Kernel, f: &FaceSurface, r: f64) {
    let (lo, hi) = (f.uv_domain.min(), f.uv_domain.max());
    for (u, v) in [
        (lo.x, lo.y),
        (hi.x, hi.y),
        (0.5 * (lo.x + hi.x), 0.5 * (lo.y + hi.y)),
    ] {
        let p = f.surface.evaluate_point(k, Point2::new(u, v)).unwrap();
        assert!((det::hypot(p.x, p.y) - r).abs() <= 1e-14 * 16.0, "{p:?}");
    }
}

/// A revolution of a line parallel to its axis is that cylinder exactly: proved, holding the
/// revolution's exact form (its parameters unchanged).
#[test]
fn a_revolved_line_along_the_axis_is_its_cylinder() {
    let k = k();
    let line = Curve::Line {
        start: [5.0, 0.0, 0.0],
        end: [5.0, 0.0, 4.0],
    };
    let f = face_surface(&k, &revolution(line), None, [[0.0, 1.0], [0.0, PI]], &[]).unwrap();
    assert!(
        matches!(f.surface.kind(), SurfaceKind::Cone(c) if c.cylinder && c.base_radius == 5.0),
        "{:?}",
        f.surface.kind()
    );
    assert!(!f.trims);
    on_cylinder(&k, &f, 5.0);
}

/// A spline profile a hair off a line (solidcore#2540's sliver) is no cylinder: it stays the
/// revolution's NURBS, never a cylinder the check then refuses.
#[test]
fn a_sliver_off_a_cylinder_stays_its_nurbs() {
    let k = k();
    let bent = Curve::Spline {
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        points: vec![
            [5.0, 0.0, 0.0],
            [5.0 + 7e-7, 0.0, 4.0 / 3.0],
            [5.0 + 4e-7, 0.0, 8.0 / 3.0],
            [5.0, 0.0, 4.0],
        ],
    };
    let f = face_surface(&k, &revolution(bent), None, [[0.0, 1.0], [0.0, PI]], &[]).unwrap();
    assert!(
        matches!(f.surface.kind(), SurfaceKind::BSpline(_)),
        "{:?}",
        f.surface.kind()
    );
}

/// A cylinder face on its NURBS form is the cylinder holding that form; the form labelled a
/// sphere keeps no label (owner 22254): the face is its exact NURBS, not refused.
#[test]
fn an_analytic_face_on_its_form_is_proved_on_it() {
    let k = k();
    let label = Record::Cylinder {
        frame: frame(),
        radius: 3.0,
    };
    let (net, d) = form::surface(&label, [[0.0, PI], [0.0, 2.0]]).unwrap();
    let f = face_surface(&k, &label, Some(&net), d, &[]).unwrap();
    assert!(
        matches!(f.surface.kind(), SurfaceKind::Cone(c) if c.cylinder),
        "{:?}",
        f.surface.kind()
    );
    assert!(f.trims);
    on_cylinder(&k, &f, 3.0);
    let wrong = Record::Sphere {
        frame: frame(),
        radius: 3.0,
    };
    assert!(is_nurbs(
        &face_surface(&k, &wrong, Some(&net), d, &[]).unwrap()
    ));
}

/// F1: a label's own numbers are proved on its form. A cylinder label of radius 5 over the
/// form of a radius-7 cylinder is not read as a 7 mm cylinder under the label: the label is
/// dropped and the face is its exact NURBS.
#[test]
fn a_label_whose_numbers_are_off_its_form_is_dropped_not_rewritten() {
    let k = k();
    let seven = Record::Cylinder {
        frame: frame(),
        radius: 7.0,
    };
    let (net, d) = form::surface(&seven, [[0.0, PI], [0.0, 2.0]]).unwrap();
    let five = Record::Cylinder {
        frame: frame(),
        radius: 5.0,
    };
    let f = face_surface(&k, &five, Some(&net), d, &[]).unwrap();
    assert!(is_nurbs(&f), "{:?}", f.surface.kind());
    let r = record_face(&k, &f.surface, &f.uv_domain).unwrap();
    assert_eq!((r.surface, r.nurbs), (net, None));
}

/// A label whose frame's origin lies elsewhere on the axis than where the form's height starts
/// (a hole's frame on the solid's floor at z = -10, its form from z = 0) is that cylinder: its
/// own numbers, the form's parametrisation, and the same record back.
#[test]
fn a_label_with_its_origin_elsewhere_on_the_axis_keeps_its_numbers() {
    let k = k();
    let label = Record::Cylinder {
        frame: frame(),
        radius: 3.0,
    };
    let (net, d) = form::surface(&label, [[0.0, PI], [10.0, 12.0]]).unwrap();
    let lower = Record::Cylinder {
        frame: Frame {
            origin: [0.0, 0.0, -10.0],
            ..frame()
        },
        radius: 3.0,
    };
    let f = face_surface(&k, &lower, Some(&net), d, &[]).unwrap();
    assert!(
        matches!(f.surface.kind(), SurfaceKind::Cone(c) if c.cylinder),
        "{:?}",
        f.surface.kind()
    );
    let r = record_face(&k, &f.surface, &f.uv_domain).unwrap();
    assert_eq!((&r.surface, r.nurbs.as_ref()), (&lower, Some(&net)));
}

/// solidcore#3512: a cylinder or cone face whose angles do not start at its frame's x axis (a
/// STEP face from 180 to 360 degrees of its surface, or across its frame's 180 degrees) keeps
/// its label on the form `form::surface` makes for it, which starts at the quarter of the
/// frame's grid the face starts in. The label's own numbers are proved on the form and the
/// face goes back to the record as the same label on the same form. The kernel's reading of
/// the form starts its angles at the form's first meridian; carried onto the label's frame
/// unturned, the surface was off the form by up to the diameter, and the label was dropped.
/// The NIST `ctc_01` STEP file lost 51 of its 61 cylinder and cone labels so.
#[test]
fn a_label_whose_face_starts_past_its_frames_x_axis_keeps_its_numbers() {
    let k = k();
    let turned = Frame {
        origin: [-160.0, 45.0, 0.0],
        x_axis: [0.877_582_561_890_370_8, -0.479_425_538_604_206_9, 0.0],
        y_axis: [-0.479_425_538_604_206_9, -0.877_582_561_890_370_8, 0.0],
    };
    let labels = [
        Record::Cylinder {
            frame: frame(),
            radius: 3.0,
        },
        Record::Cylinder {
            frame: turned.clone(),
            radius: 12.5,
        },
        Record::Cone {
            frame: turned,
            radius_at_origin: 10.0,
            half_angle: 0.25,
        },
        // a drill point's cone: its apex at the frame's origin, so the form's first row of
        // control points lies on the axis
        Record::Cone {
            frame: Frame {
                origin: [30.0, -73.991_393_809_724_5, -25.0],
                x_axis: [0.877_582_561_890_372_2, 0.0, -0.479_425_538_604_204_1],
                y_axis: [0.479_425_538_604_204_1, 0.0, 0.877_582_561_890_372_2],
            },
            radius_at_origin: 0.0,
            half_angle: 1.029_744_258_676_658,
        },
    ];
    for label in &labels {
        for angles in [
            [PI, 2.0 * PI],
            [0.75 * PI, 1.25 * PI],
            [0.6 * PI, 1.4 * PI],
            [1.5 * PI, 1.9 * PI],
            [0.5 * PI, 2.0 * PI],
        ] {
            let (net, d) = form::surface(label, [angles, [0.0, 5.0]]).unwrap();
            let f = face_surface(&k, label, Some(&net), d, &[]).unwrap();
            assert!(
                matches!(f.surface.kind(), SurfaceKind::Cone(_)),
                "{label:?} over {angles:?}: label dropped, {:?}",
                f.surface.kind()
            );
            let r = record_face(&k, &f.surface, &f.uv_domain).unwrap();
            assert_eq!(r.nurbs.as_ref(), Some(&net), "{label:?} over {angles:?}");
            match (&r.surface, label) {
                (
                    Record::Cone {
                        frame,
                        radius_at_origin,
                        half_angle,
                    },
                    Record::Cone {
                        frame: f0,
                        radius_at_origin: r0,
                        half_angle: a0,
                    },
                ) => {
                    assert_eq!((frame, radius_at_origin), (f0, r0), "{angles:?}");
                    // the kernel holds the angle in degrees: to degrees and back is two
                    // products by rounded constants, each within eps (2u) relative, so the
                    // round trip is within 2 eps; 4 eps leaves a factor 2
                    assert!(
                        (half_angle - a0).abs() <= 4.0 * f64::EPSILON * a0,
                        "{angles:?}: {half_angle} for {a0}"
                    );
                }
                (got, want) => assert_eq!(got, want, "{angles:?}"),
            }
        }
    }
}

/// A small cylinder far from the origin (a 1.8 mm hole at (150, 150)) is proved on its form:
/// the form's points are held to the rounding at 150, which the proof's bound includes.
#[test]
fn a_small_cylinder_far_from_the_origin_is_proved_on_its_form() {
    let k = k();
    let label = Record::Cylinder {
        frame: Frame {
            origin: [150.0, 150.0, -2.0],
            x_axis: [0.8178681931580377, 0.5754056122600879, 0.0],
            y_axis: [-0.5754056122600879, 0.8178681931580377, 0.0],
        },
        radius: 1.8,
    };
    let (net, d) = form::surface(&label, [[0.0, 2.0 * PI], [2.0, 4.0]]).unwrap();
    let f = face_surface(&k, &label, Some(&net), d, &[]).unwrap();
    assert!(
        matches!(f.surface.kind(), SurfaceKind::Cone(c) if c.cylinder),
        "{:?}",
        f.surface.kind()
    );
    let moved = Record::Cylinder {
        frame: Frame {
            origin: [150.0, 150.0 + 1e-9, -2.0],
            x_axis: [0.8178681931580377, 0.5754056122600879, 0.0],
            y_axis: [-0.5754056122600879, 0.8178681931580377, 0.0],
        },
        radius: 1.8,
    };
    assert!(is_nurbs(
        &face_surface(&k, &moved, Some(&net), d, &[]).unwrap()
    ));
}

/// A cylinder of radius 0.1 about 1e4 from the origin, the label a STEP file gives a small
/// cylinder primitive, passes the kernel's check on its form (#35560). The cylinder the kernel
/// recognises in the form has its polar circle's knots made from arc lengths of points 1e4 out,
/// 7e-12 off the form's quarters at most here, and the converter measures each quarter's span
/// from two such points, 90 +- 1.2e-9 degrees under a weight of exactly cos 45 degrees: a span
/// it then does not flag exact, which kept the drifted knots, past `SmSurfOfRevolution` Test #7's
/// tolerance (2e-12 at a knot of 1). The origins and axes are those the four placements' files gave.
#[test]
fn a_small_cylinder_label_far_from_the_origin_passes_the_kernels_check_on_its_form() {
    let k = k();
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let frames = [
        (
            [-4686.863164378033, 1666.009372950469, 507.6676547087869],
            [-0.0771645245737157, -0.3974334878020786, 0.9143808062950509],
            [0.8154296152903993, 0.5025560920082913, 0.28724887622531314],
        ),
        (
            [3066.009363562935, -4778.341083578629, 8232.074044341985],
            [0.6999229043626178, -0.6530875250239533, 0.2891100354651933],
            [0.43633684788492466, 0.7114722069322582, 0.5508334175962731],
        ),
        (
            [-3591.3055101880072, -4291.355056999462, 8287.749785512253],
            [
                -0.28314210665079137,
                -0.6069848394501925,
                -0.7425630963891057,
            ],
            [0.5605665056852842, -0.7329648536851039, 0.385392937099481],
        ),
        (
            [-868.246375256829, 5162.938822529878, 8519.98890531362],
            [0.971689272482102, -0.1297864028852752, -0.19742200325522075],
            [0.220877034963458, 0.7956294116994465, 0.5640808228122492],
        ),
    ];
    for (origin, z, file_x) in frames {
        // the file's x, then others across the axis: the verdict must not hang on the seam
        for x0 in [file_x, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] {
            let x = cross(cross(z, x0), z);
            let n = det::hypot(det::hypot(x[0], x[1]), x[2]);
            let x = [x[0] / n, x[1] / n, x[2] / n];
            let label = Record::Cylinder {
                frame: Frame {
                    origin,
                    x_axis: x,
                    y_axis: cross(z, x),
                },
                radius: 0.1,
            };
            let (net, d) = form::surface(&label, [[0.0, 2.0 * PI], [0.0, 0.1]]).unwrap();
            let f = face_surface(&k, &label, Some(&net), d, &[]).unwrap();
            assert!(
                matches!(f.surface.kind(), SurfaceKind::Cone(c) if c.cylinder),
                "{origin:?} {x:?}: {:?}",
                f.surface.kind()
            );
            assert_eq!(check_failures(&k, &f.surface), vec![], "{origin:?} {x:?}");
        }
    }
}

/// A rational spline that is an extruded circle is its cylinder.
#[test]
fn an_extruded_circle_is_its_cylinder() {
    let k = k();
    let (net, d) = form::surface(
        &Record::Cylinder {
            frame: frame(),
            radius: 2.0,
        },
        [[0.0, PI / 2.0], [0.0, 1.0]],
    )
    .unwrap();
    let f = face_surface(&k, &net, None, d, &[]).unwrap();
    assert!(
        matches!(f.surface.kind(), SurfaceKind::Cone(c) if c.cylinder),
        "{:?}",
        f.surface.kind()
    );
    assert!(f.trims);
    on_cylinder(&k, &f, 2.0);
}

/// A ball patch is its net, certified on its sphere: the net of a sphere's patch is one, and the
/// same net about a centre moved by 1e-6 is refused.
#[test]
fn a_ball_patch_is_certified_on_its_sphere() {
    let k = k();
    let (net, d) = form::surface(
        &Record::Sphere {
            frame: frame(),
            radius: 4.0,
        },
        [[0.0, PI / 2.0], [0.0, PI / 4.0]],
    )
    .unwrap();
    let f = face_surface(
        &k,
        &Record::BallPatch {
            center: [0.0; 3],
            radius: 4.0,
        },
        Some(&net),
        d,
        &[],
    )
    .unwrap();
    assert!(matches!(f.surface.kind(), SurfaceKind::BallPatch(_)));
    // a net off its sphere keeps no label: the face is its exact NURBS (owner 22254)
    assert!(is_nurbs(
        &face_surface(
            &k,
            &Record::BallPatch {
                center: [1e-6, 0.0, 0.0],
                radius: 4.0
            },
            Some(&net),
            d,
            &[]
        )
        .unwrap()
    ));
    assert!(face_surface(
        &k,
        &Record::BallPatch {
            center: [0.0; 3],
            radius: 4.0
        },
        None,
        d,
        &[]
    )
    .is_err());
}

/// The corner ball's net (#39921) as a round's corner has it: an eighth of the sphere of `radius`
/// about `centre`, its pole at `v = 0` on +z. Along u a quarter turn as a quartic, the control
/// points (1, 0), (1, 1/2), (3/4, 3/4), (1/2, 1), (0, 1) with weights 1, 1/sqrt 2, 2/3, 1/sqrt 2, 1;
/// along v a quarter meridian as a quadratic of weights 1, 1, 2, both exact.
fn octant(centre: [f64; 3], radius: f64) -> Vec<Vec<[f64; 4]>> {
    quarter_cap(centre, radius, 1.0)
}

/// [`octant`] cut off at the colatitude whose half has the tangent `t`: the meridian's arc has the
/// control points (0, 1), (t, 1) and (2 t, 1 - t^2) / (1 + t^2), weights 1, 1, 1 + t^2, exact.
fn quarter_cap(centre: [f64; 3], radius: f64, t: f64) -> Vec<Vec<[f64; 4]>> {
    let s2 = core::f64::consts::FRAC_1_SQRT_2;
    let turn = [
        ([1.0, 0.0], 1.0),
        ([1.0, 0.5], s2),
        ([0.75, 0.75], 2.0 / 3.0),
        ([0.5, 1.0], s2),
        ([0.0, 1.0], 1.0),
    ];
    let w = 1.0 + t * t;
    let meridian = [
        (0.0, 1.0, 1.0),
        (t, 1.0, 1.0),
        (2.0 * t / w, (1.0 - t * t) / w, w),
    ];
    turn.iter()
        .map(|&([x, y], wu)| {
            meridian
                .iter()
                .map(|&(out, up, wv)| {
                    let w = wu * wv;
                    [
                        (centre[0] + radius * out * x) * w,
                        (centre[1] + radius * out * y) * w,
                        (centre[2] + radius * up) * w,
                        w,
                    ]
                })
                .collect()
        })
        .collect()
}

/// `homogeneous` as a record of one Bezier piece each way.
fn bezier_patch(homogeneous: Vec<Vec<[f64; 4]>>) -> Record {
    let knots = |count: usize| [vec![0.0; count], vec![1.0; count]].concat();
    Record::RationalSpline {
        u_knots: knots(homogeneous.len()),
        v_knots: knots(homogeneous[0].len()),
        homogeneous,
    }
}

const UNIT_BOX: [[f64; 2]; 2] = [[0.0, 1.0], [0.0, 1.0]];

/// #39921: the corner ball's net is read as its ball patch wherever it stands and whichever of its
/// sides the pole is, with no numbers but its own; [`recognise_revolved`] finds nothing in it.
#[test]
fn a_corner_ball_s_net_is_read_as_its_ball() {
    let k = k();
    for (centre, radius) in [
        ([0.0; 3], 5.0),
        ([5.0, 5.0, 15.0], 5.0),
        ([1000.6, -1999.8, 520.2], 0.5),
    ] {
        let net = octant(centre, radius);
        let turned: Vec<Vec<[f64; 4]>> = (0..3)
            .map(|j| net.iter().map(|row| row[j]).collect())
            .collect();
        let back = |rows: &[Vec<[f64; 4]>]| rows.iter().rev().cloned().collect::<Vec<_>>();
        let mirrored: Vec<Vec<[f64; 4]>> = net
            .iter()
            .map(|row| row.iter().rev().copied().collect())
            .collect();
        for rows in [net.clone(), mirrored, back(&turned), turned] {
            let patch = bezier_patch(rows);
            assert!(recognise_revolved(&k, &patch, UNIT_BOX).unwrap().is_none());
            let Some(Record::BallPatch { center, radius: r }) =
                recognise_ball_patch(&k, &patch, UNIT_BOX, &[]).unwrap()
            else {
                panic!("no ball about {centre:?}");
            };
            assert!((r - radius).abs() < 1e-11, "{r} {radius}");
            let off = Vec3::from_array(center) - Vec3::from_array(centre);
            assert!(off.length() < 1e-11, "{center:?} {centre:?}");
        }
    }
}

/// A net that is no ball's stays a spline, however near: one point of the corner's net moved by a
/// millionth, the net stretched along its axis by a millionth, and a loop off the sphere by as
/// much. So does the cap that goes three quarters round its pole, on its sphere to the last bit
/// but no corner.
#[test]
fn a_net_near_a_ball_or_past_a_corner_is_no_ball_patch() {
    let k = k();
    let ball = |rows: Vec<Vec<[f64; 4]>>, loops: &[Curve]| {
        recognise_ball_patch(&k, &bezier_patch(rows), UNIT_BOX, loops)
            .unwrap()
            .is_some()
    };
    let equator = |radius: f64| {
        let circle = Curve::Circle {
            frame: frame(),
            radius,
        };
        form::curve(&circle, [0.0, PI / 2.0]).unwrap().0
    };
    let net = octant([0.0; 3], 5.0);
    assert!(ball(net.clone(), &[equator(5.0)]));
    assert!(!ball(net.clone(), &[equator(5.0 + 1e-6)]));
    let mut moved = net.clone();
    moved[2][1][0] += 1e-6;
    assert!(!ball(moved, &[]));
    let mut stretched = net;
    for h in stretched.iter_mut().flatten() {
        h[2] *= 1.0 + 1e-6;
    }
    assert!(!ball(stretched, &[]));

    let (cap, domain) = form::surface(
        &Record::Sphere {
            frame: frame(),
            radius: 5.0,
        },
        [[0.0, 1.5 * PI], [0.0, PI / 2.0]],
    )
    .unwrap();
    assert!(recognise_ball_patch(&k, &cap, domain, &[])
        .unwrap()
        .is_none());
}

/// A shallow piece of a ball, a hundredth of a radian from its pole to its far side, is read as its
/// ball. A net as good as flat is not: its far corners stand a billionth over the pole's tangent
/// plane, which puts a sphere of radius 5e10 through them, and the certificate allows for 0.02 at
/// that size, so the bump of 0.01 in the middle of its far side passed for a ball's.
#[test]
fn a_shallow_ball_is_read_and_a_net_as_good_as_flat_is_not() {
    let k = k();
    let centre = [3.0, -4.0, 5.0];
    let cap = bezier_patch(quarter_cap(centre, 5.0, 0.005));
    let Some(Record::BallPatch { center, radius }) =
        recognise_ball_patch(&k, &cap, UNIT_BOX, &[]).unwrap()
    else {
        panic!("no ball");
    };
    assert!((radius - 5.0).abs() < 1e-8, "{radius}");
    let off = Vec3::from_array(center) - Vec3::from_array(centre);
    assert!(off.length() < 1e-8, "{center:?}");

    // the octant's rows drawn out flat: 5 and 10 from the pole, the far corners 1e-9 up
    let mut flat = octant([0.0; 3], 5.0);
    for (i, row) in flat.iter_mut().enumerate() {
        let far = row[2];
        let bump = if i == 2 { 0.01 } else { 0.0 };
        row[0] = [0.0, 0.0, 0.0, 1.0];
        row[1][2] = 0.0;
        row[2] = [2.0 * far[0], 2.0 * far[1], (1e-9 + bump) * far[3], far[3]];
    }
    assert!(recognise_ball_patch(&k, &bezier_patch(flat), UNIT_BOX, &[])
        .unwrap()
        .is_none());
}

/// A cylinder face goes to the record as its label (its own numbers, proved on its form) on
/// that form, over its box, and comes back to the same record; the form labelled a sphere comes
/// back as its NURBS alone.
#[test]
fn an_analytic_face_goes_back_as_its_label_on_its_form() {
    let k = k();
    let label = Record::Cylinder {
        frame: frame(),
        radius: 3.0,
    };
    let (net, d) = form::surface(&label, [[0.0, PI], [0.0, 2.0]]).unwrap();
    let f = face_surface(&k, &label, Some(&net), d, &[]).unwrap();
    let r = record_face(&k, &f.surface, &f.uv_domain).unwrap();
    // the kernel's reading of the form: the radius to its rounding
    assert!(
        matches!(r.surface, Record::Cylinder { radius, .. } if (radius - 3.0).abs() <= 1e-14),
        "{:?}",
        r.surface
    );
    assert_eq!(r.nurbs.as_ref(), Some(&net));
    assert_eq!((r.scale, r.agrees), ([1.0, 1.0], true));
    let back = face_surface(&k, &r.surface, r.nurbs.as_ref(), r.domain, &[]).unwrap();
    assert_eq!(record_face(&k, &back.surface, &back.uv_domain).unwrap(), r);
    let sphere = Record::Sphere {
        frame: frame(),
        radius: 3.0,
    };
    assert!(is_nurbs(
        &face_surface(&k, &sphere, r.nurbs.as_ref(), r.domain, &[]).unwrap()
    ));
}

/// A plane goes to the record on its placement, its box its kernel box times its scales; a
/// plane whose scales have opposite signs is turned over against the record's normal.
#[test]
fn a_plane_goes_back_on_its_axes_with_its_scales() {
    use crate::geom::vector2d::Vec2;
    use crate::geom::vector3d::Vec3;
    use crate::surface::plane::Plane;
    let k = k();
    let label = Record::Plane {
        origin: [1.0, 2.0, 3.0],
        u_axis: [2.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    let f = face_surface(&k, &label, None, [[0.0, 1.0], [0.0, 3.0]], &[]).unwrap();
    assert_eq!(f.scale, [2.0, 1.0]);
    let r = record_face(&k, &f.surface, &f.uv_domain).unwrap();
    assert_eq!(
        r.surface,
        Record::Plane {
            origin: [1.0, 2.0, 3.0],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
        }
    );
    assert_eq!((r.domain, r.agrees), ([[0.0, 2.0], [0.0, 3.0]], true));
    let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
    let flipped = Plane::new(
        Vec3::new(0.0, 0.0, 0.0),
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec2::new(-2.0, 1.0),
        &dom,
    );
    let r = record_face(&k, &Surface::from(flipped), &dom).unwrap();
    assert_eq!(
        (r.scale, r.domain, r.agrees),
        ([-2.0, 1.0], [[-2.0, 0.0], [0.0, 1.0]], false)
    );
}

/// A plane whose axes are skew is its spline at the record's own parameters, so its pcurves stay
/// as they are, however long its axes: the surface's point at a pcurve's point times the scales
/// is the record's point there. The same for a plane through three points.
#[test]
fn a_skew_planes_pcurves_are_not_scaled() {
    let k = k();
    let (o, du, dv) = ([1.0, 2.0, 3.0], [1.6, 0.6, 0.0], [-1.2, 0.8, 0.5]);
    let add = |a: [f64; 3], b: [f64; 3]| [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
    let labels = [
        Record::Plane {
            origin: o,
            u_axis: du,
            v_axis: dv,
        },
        Record::PlaneThrough {
            origin: o,
            u_point: add(o, du),
            v_point: add(o, dv),
        },
    ];
    for label in labels {
        let f = face_surface(&k, &label, None, [[0.0, 20.0], [0.0, 4.0]], &[]).unwrap();
        assert!(f.trims);
        for (u, v) in [(0.0, 0.0), (20.0, 4.0), (7.0, 3.0)] {
            let at = Point2::new(u * f.scale[0], v * f.scale[1]);
            let p = f.surface.evaluate_point(&k, at).unwrap();
            let want = [0, 1, 2].map(|i| o[i] + u * du[i] + v * dv[i]);
            let off = det::hypot(det::hypot(p.x - want[0], p.y - want[1]), p.z - want[2]);
            assert!(off < 1e-12, "({u}, {v}): {p:?}, not {want:?}");
        }
    }
}

/// A plane whose placement keeps its axes off square by 1e-13 (under the 1e-12 a placement
/// allows), far from the origin and with scales other than 1, goes to the record with its axes
/// square to the reader's rounding and opens again on the same points (solidcore#3377: the
/// record copied the skew and the reader refused it).
#[test]
fn a_plane_a_little_off_square_goes_back_square() {
    use crate::geom::vector2d::Vec2;
    use crate::geom::vector3d::Vec3;
    use crate::surface::plane::Plane;
    let k = k();
    let (s, c) = det::sin_cos(15f64.to_radians());
    let dom = Extent2d::from_bounds(-3.0, -1.0, 4.0, 2.0);
    let plane = Plane::new(
        Vec3::new(10010.0, 9997.58, 10.0),
        Vec3::new(c, s, 0.0),
        Vec3::new(1e-13 * c, 1e-13 * s, 1.0),
        Vec2::new(2.0, 0.5),
        &dom,
    );
    let (po, px, py) = plane.position().canonical();
    assert!(!plane_axes_square(px, py), "the placement keeps the skew");
    let s = Surface::from(plane);
    let r = record_face(&k, &s, &dom).unwrap();
    let Record::Plane {
        origin,
        u_axis,
        v_axis,
    } = r.surface
    else {
        panic!("a plane goes back as a plane: {:?}", r.surface)
    };
    let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    assert!(
        plane_axes_square(v(u_axis), v(v_axis)),
        "{u_axis:?} {v_axis:?}"
    );
    assert_eq!((v(origin), v(u_axis)), (po, px));
    assert_eq!(r.scale, [2.0, 0.5]);
    let back = face_surface(&k, &r.surface, None, r.domain, &[]).unwrap();
    assert_eq!(r.domain, [[-6.0, 8.0], [-0.5, 1.0]]);
    // the record's axes are unit, so it opens at scale 1 on the box times the scales
    for (a, b) in [(-3.0, -1.0), (4.0, 2.0), (0.5, 0.25)] {
        let was = s.evaluate_point(&k, Point2::new(a, b)).unwrap();
        let now = back
            .surface
            .evaluate_point(&k, Point2::new(2.0 * a, 0.5 * b))
            .unwrap();
        assert!(
            (was - now).length() < 1e-11,
            "({a}, {b}): {was:?} vs {now:?}"
        );
    }
    // a plane already square keeps its axes to the bit
    let (sn, cs) = det::sin_cos(15f64.to_radians());
    let square = Plane::new(
        Vec3::new(10010.0, 9997.58, 10.0),
        Vec3::new(cs, sn, 0.0),
        Vec3::new(-sn, cs, 0.0),
        Vec2::new(1.0, 1.0),
        &dom,
    );
    let (_, sx, sy) = square.position().canonical();
    assert!(plane_axes_square(sx, sy));
    let r = record_face(&k, &Surface::from(square), &dom).unwrap();
    let Record::Plane { u_axis, v_axis, .. } = r.surface else {
        panic!("a plane goes back as a plane: {:?}", r.surface)
    };
    assert_eq!((v(u_axis), v(v_axis)), (sx, sy));
}

/// Owner ruling (item 8, option B): a cone of half angle under 1e-12 and a torus whose tube
/// reaches its axis keep their analytic label on their form, both ways, with their own numbers.
#[test]
fn degenerate_cone_and_torus_faces_go_round_with_their_label() {
    let k = k();
    for (label, domain) in [
        (
            Record::Cone {
                frame: frame(),
                radius_at_origin: 3.0,
                half_angle: 1e-13,
            },
            [[0.0, PI], [0.0, 2.0]],
        ),
        (
            Record::Torus {
                frame: frame(),
                major_radius: 2.0,
                minor_radius: 3.0,
                tube_start: 0.0,
            },
            [[0.0, PI / 2.0], [-PI / 4.0, PI / 4.0]],
        ),
    ] {
        let (net, d) = form::surface(&label, domain).unwrap();
        let f = face_surface(&k, &label, Some(&net), d, &[]).unwrap();
        assert!(!is_nurbs(&f), "{label:?}: label dropped");
        let r = record_face(&k, &f.surface, &f.uv_domain).unwrap();
        assert_eq!(r.nurbs.as_ref(), Some(&net), "{label:?}");
        match (&r.surface, &label) {
            (
                Record::Cone {
                    radius_at_origin,
                    half_angle,
                    ..
                },
                Record::Cone { .. },
            ) => {
                assert_eq!(*radius_at_origin, 3.0);
                assert!((half_angle - 1e-13).abs() <= 1e-28, "{half_angle}");
            }
            (r, l) => assert_eq!(r, l),
        }
        let back = face_surface(&k, &r.surface, r.nurbs.as_ref(), r.domain, &[]).unwrap();
        assert_eq!(record_face(&k, &back.surface, &back.uv_domain).unwrap(), r);
    }
}

/// A torus label stands on a form that shows a short arc of its tube: the floor of a tooth
/// space a round cutter leaves, with the form the revolve that makes it leaves (one rational
/// quadratic arc of the tube, a degree or less of a tube of radius 13.725 about a circle of
/// radius 38.725, swept a quarter turn). The face is that torus, with the label's own
/// numbers, both ways. So short an arc does not fix the tube's circle, so the kernel found no
/// torus in the form, the label had no parametrisation to stand on, and the face became its
/// exact NURBS. (The form the kernel itself makes for a label, `form::surface`, lies on the
/// frame's quarter grid and shows a quarter of the tube at least.)
#[test]
fn a_torus_label_stands_on_a_short_arc_of_its_tube() {
    let k = k();
    // a frame off the origin and tilted off every axis
    let axis = Vec3::new(1.0, 2.0, 3.0);
    let axis = axis * (1.0 / axis.length());
    let ex = Vec3::new(3.0, -1.0, 0.0);
    let ex = ex - axis * ex.dot(axis);
    let ex = ex * (1.0 / ex.length());
    let ey = axis.cross(ex);
    let origin = Vec3::new(12.5, -7.25, 40.0);
    let (major, minor) = (38.725, 13.725);
    let label = Record::Torus {
        frame: Frame {
            origin: [origin.x, origin.y, origin.z],
            x_axis: [ex.x, ex.y, ex.z],
            y_axis: [ey.x, ey.y, ey.z],
        },
        major_radius: major,
        minor_radius: minor,
        tube_start: 0.0,
    };
    let quarter = PI / 4.0;
    for arc_deg in [1.2_f64, 0.3, 0.1, 0.05] {
        // the tube's arc about its inner equator, the sweep from the frame's x to its y
        let half = (0.5 * arc_deg).to_radians();
        let homogeneous: Vec<Vec<[f64; 4]>> = (0..3)
            .map(|i| {
                let u = f64::from(i) * quarter;
                let wu = if i == 1 { det::cos(quarter) } else { 1.0 };
                let radial = (ex * det::cos(u) + ey * det::sin(u)) * (1.0 / wu);
                (0..3)
                    .map(|j| {
                        let v = PI + (f64::from(j) - 1.0) * half;
                        let wv = if j == 1 { det::cos(half) } else { 1.0 };
                        let p = origin
                            + radial * (major + minor * det::cos(v) / wv)
                            + axis * (minor * det::sin(v) / wv);
                        let w = wu * wv;
                        [p.x * w, p.y * w, p.z * w, w]
                    })
                    .collect()
            })
            .collect();
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let net = Record::RationalSpline {
            u_knots: knots.clone(),
            v_knots: knots,
            homogeneous,
        };
        let d = [[0.0, 1.0], [0.0, 1.0]];
        let f = face_surface(&k, &label, Some(&net), d, &[]).unwrap();
        assert!(
            matches!(f.surface.kind(), SurfaceKind::Torus(_)),
            "{arc_deg} degrees: {:?}",
            f.surface.kind()
        );
        let r = record_face(&k, &f.surface, &f.uv_domain).unwrap();
        assert_eq!(
            (&r.surface, r.nurbs.as_ref()),
            (&label, Some(&net)),
            "{arc_deg} degrees"
        );
        let back = face_surface(&k, &r.surface, r.nurbs.as_ref(), r.domain, &[]).unwrap();
        assert_eq!(
            record_face(&k, &back.surface, &back.uv_domain).unwrap(),
            r,
            "{arc_deg} degrees"
        );
    }
}

/// A sphere label stands on a short patch of its ball, as the corner of a box cut by a ball
/// leaves it when the box is hollowed until the ball just reaches it (#31382): a patch of 1.1
/// by 1.6 degrees of a sphere of radius 35.6, and shorter ones. The face is that sphere, with
/// the label's own numbers, both ways. So short a patch does not fix the circles the kernel
/// finds a sphere's frame from, so the label had no parametrisation to stand on and the face
/// became its exact NURBS.
#[test]
fn a_sphere_label_stands_on_a_short_patch_of_its_ball() {
    let k = k();
    let (origin, r) = (Vec3::new(0.0, 0.0, 12.5), 35.6);
    let label = Record::Sphere {
        frame: Frame {
            origin: [origin.x, origin.y, origin.z],
            ..frame()
        },
        radius: r,
    };
    for (sweep_deg, rise_deg) in [(1.1_f64, 1.6_f64), (0.6, 0.9), (0.35, 0.35)] {
        let at = format!("{sweep_deg} by {rise_deg} degrees");
        let (across, up) = (
            (0.5 * sweep_deg).to_radians(),
            (0.5 * rise_deg).to_radians(),
        );
        let middle = (-17.4_f64).to_radians();
        let homogeneous: Vec<Vec<[f64; 4]>> = (0..3)
            .map(|i| {
                let u = f64::from(i) * across;
                let wu = if i == 1 { det::cos(across) } else { 1.0 };
                let radial = (Vec3::X * det::cos(u) + Vec3::Y * det::sin(u)) * (1.0 / wu);
                (0..3)
                    .map(|j| {
                        let v = middle + (f64::from(j) - 1.0) * up;
                        let wv = if j == 1 { det::cos(up) } else { 1.0 };
                        let p = origin
                            + radial * (r * det::cos(v) / wv)
                            + Vec3::Z * (r * det::sin(v) / wv);
                        let w = wu * wv;
                        [p.x * w, p.y * w, p.z * w, w]
                    })
                    .collect()
            })
            .collect();
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let net = Record::RationalSpline {
            u_knots: knots.clone(),
            v_knots: knots,
            homogeneous,
        };
        let f = face_surface(&k, &label, Some(&net), [[0.0, 1.0], [0.0, 1.0]], &[]).unwrap();
        let SurfaceKind::Sphere(sphere) = f.surface.kind() else {
            panic!("{at}: {:?}", f.surface.kind());
        };
        assert_eq!(
            (sphere.radius(), sphere.base().position().origin()),
            (r, origin),
            "{at}"
        );
        let back = record_face(&k, &f.surface, &f.uv_domain).unwrap();
        assert_eq!(
            (&back.surface, back.nurbs.as_ref()),
            (&label, Some(&net)),
            "{at}"
        );
    }
}

/// The kernel's own check of a face surface, at every level: the failed reports as
/// `(reporting type, test number, message)`.
fn check_failures(k: &Kernel, s: &Surface) -> Vec<(i64, u64, String)> {
    use crate::geom::assert_array::{AssertArray, ObjectKey};
    let mut failed = Vec::new();
    for level in [0, 1, 2, crate::surface::surface::assert_valid::LEVEL_GIVEN] {
        let mut list = AssertArray::new();
        s.assert_valid(k, Some(&mut list), level, ObjectKey(1))
            .unwrap();
        failed.extend(list.reports().iter().filter(|r| !r.ok).map(|r| {
            (
                r.reporting_type,
                r.test_index,
                r.message.as_deref().unwrap_or_default().to_string(),
            )
        }));
    }
    failed
}

/// A round read back from its record (ladder/09 005, a shelled box's r5 rounds): its
/// cylinder label's frame starts on the axis away from where its form's height does, so
/// the cylinder moves its heights by that offset, and its generator line moves with them.
/// The kernel's check passes (`SmSurfOfRevolution::Test` #2 and `SmCone::Test` #1 compare
/// the generator's interval with the surface's), for a cylinder and a cone, either way
/// along the axis.
#[test]
fn a_label_with_its_origin_elsewhere_on_the_axis_passes_the_kernels_check() {
    let k = k();
    for h in [-10.0, 7.5] {
        let at = |z: f64| Frame {
            origin: [0.0, 0.0, z],
            ..frame()
        };
        let labels = [
            (
                Record::Cylinder {
                    frame: frame(),
                    radius: 5.0,
                },
                Record::Cylinder {
                    frame: at(h),
                    radius: 5.0,
                },
            ),
            (
                Record::Cone {
                    frame: frame(),
                    radius_at_origin: 5.0,
                    half_angle: 0.25,
                },
                Record::Cone {
                    frame: at(h),
                    radius_at_origin: 5.0 + h * det::tan(0.25_f64),
                    half_angle: 0.25,
                },
            ),
        ];
        for (label, moved) in labels {
            let (net, d) = form::surface(&label, [[0.0, 0.5 * PI], [2.0, 6.0]]).unwrap();
            let f = face_surface(&k, &moved, Some(&net), d, &[]).unwrap();
            assert!(
                matches!(f.surface.kind(), SurfaceKind::Cone(_)),
                "{h} {:?}",
                f.surface.kind()
            );
            assert_eq!(check_failures(&k, &f.surface), vec![], "{h} {moved:?}");
            let r = record_face(&k, &f.surface, &f.uv_domain).unwrap();
            assert_eq!(r.nurbs.as_ref(), Some(&net));
        }
    }
}

#[test]
fn plane_axes_that_cannot_be_squared_are_refused() {
    let x = Vec3::new(1.0, 0.0, 0.0);
    // parallel axes have nothing left to square; a NaN axis never squares
    for y in [
        Vec3::new(3.0, 0.0, 0.0),
        Vec3::new(-1.0, 0.0, 0.0),
        Vec3::new(f64::NAN, 1.0, 0.0),
    ] {
        assert_eq!(square_plane_axis(x, y), None, "{y:?}");
    }
    // a skew pair squares to a unit y in the plane of the two
    let y = square_plane_axis(x, Vec3::new(1e-13, 1.0, 0.0)).unwrap();
    assert!(plane_axes_square(x, y));
    assert!((y.length() - 1.0).abs() <= 1e-15 && y.z == 0.0, "{y:?}");
}

/// The form of `label` over `turns` turns from angle `from`, heights 0 to 3 ([`form::wound_surface`]).
fn wound(label: &Record, from: f64, turns: f64) -> (Record, [[f64; 2]; 2]) {
    form::wound_surface(label, [[from, from + turns * 2.0 * PI], [0.0, 3.0]], 0.0).unwrap()
}

fn far_frame() -> Frame {
    Frame {
        origin: [2.0e6, -30.0, 7.0],
        x_axis: [0.6, 0.8, 0.0],
        y_axis: [-0.8, 0.6, 0.0],
    }
}

/// #17080: a thread's crest is a cylinder face that winds round its axis more than a turn, on
/// the form that runs on a quarter a span (2.75 turns: 11 spans). One turn's proof refuses it
/// ([`analytic_label`]); a turn at a time it is its cylinder, with the label's own numbers:
/// the radius 3 and the axis are read off control points that are the label's to a rounding
/// (the bound here is 16 ulps of the largest coordinate, not a fit), at the origin and 2e6 away.
#[test]
fn a_wound_cylinder_form_is_labelled_its_cylinder() {
    let k = k();
    for (f, size) in [(frame(), 3.0), (far_frame(), 2.0e6)] {
        let label = Record::Cylinder {
            frame: f.clone(),
            radius: 3.0,
        };
        let (net, d) = wound(&label, -2.0 * PI, 2.75);
        assert_eq!(d[0], [-4.0, 7.0]);
        assert!(analytic_label(&k, &net, d).unwrap().is_none());
        let Some(Record::Cylinder { frame: got, radius }) = wound_label(&k, &net, d).unwrap()
        else {
            panic!("not labelled a cylinder");
        };
        let room = 16.0 * f64::EPSILON * size;
        assert!((radius - 3.0).abs() <= room, "{radius}");
        // the axis is the label's: the same line (the origin may stand elsewhere on it)
        let z = |f: &Frame| {
            let (x, y) = (f.x_axis, f.y_axis);
            [
                x[1] * y[2] - x[2] * y[1],
                x[2] * y[0] - x[0] * y[2],
                x[0] * y[1] - x[1] * y[0],
            ]
        };
        let (z0, z1) = (z(&f), z(&got));
        for (a, b) in z0.iter().zip(z1) {
            assert!((a - b).abs() <= 16.0 * f64::EPSILON, "{z1:?}");
        }
        let off = [0, 1, 2].map(|i| got.origin[i] - f.origin[i]);
        let along: f64 = off.iter().zip(z0).map(|(a, b)| a * b).sum();
        for (o, zc) in off.iter().zip(z0) {
            assert!((o - along * zc).abs() <= room, "{:?}", got.origin);
        }
    }
}

/// A cone that winds (a tapered thread's crest) is labelled its cone the same way, and a form
/// that starts off the frame's first quarter (three quarters round, 1.5 turns) as well.
#[test]
fn a_wound_cone_form_is_labelled_its_cone() {
    let k = k();
    let label = Record::Cone {
        frame: frame(),
        radius_at_origin: 3.0,
        half_angle: 0.2,
    };
    let (net, d) = wound(&label, 0.0, 2.25);
    let Some(Record::Cone {
        radius_at_origin,
        half_angle,
        ..
    }) = wound_label(&k, &net, d).unwrap()
    else {
        panic!("not labelled a cone");
    };
    assert!(
        (radius_at_origin - 3.0).abs() <= 16.0 * f64::EPSILON * 4.0,
        "{radius_at_origin}"
    );
    assert!(
        (half_angle - 0.2).abs() <= 16.0 * f64::EPSILON,
        "{half_angle}"
    );
    let cylinder = Record::Cylinder {
        frame: frame(),
        radius: 3.0,
    };
    let (net, d) = wound(&cylinder, 1.5 * PI, 1.5);
    assert!(matches!(
        wound_label(&k, &net, d).unwrap(),
        Some(Record::Cylinder { .. })
    ));
}

/// What is not a cylinder that winds is not labelled one: a wound form with one control point a
/// micrometre off (in its first turn, and in its last), and a form of one turn, which is
/// [`analytic_label`]'s to prove.
#[test]
fn a_wound_form_with_a_control_point_moved_is_not_labelled() {
    let k = k();
    let label = Record::Cylinder {
        frame: frame(),
        radius: 3.0,
    };
    let (net, d) = wound(&label, -2.0 * PI, 2.75);
    for row in [1, 21] {
        let mut moved = net.clone();
        let Record::RationalSpline { homogeneous, .. } = &mut moved else {
            panic!("not a rational spline");
        };
        let w = homogeneous[row][0][3];
        homogeneous[row][0][0] += 1e-6 * w;
        assert!(wound_label(&k, &moved, d).unwrap().is_none(), "row {row}");
    }
    let (turn, d) = form::surface(&label, [[0.0, 2.0 * PI], [0.0, 3.0]]).unwrap();
    assert!(wound_label(&k, &turn, d).unwrap().is_none());
    assert!(analytic_label(&k, &turn, d).unwrap().is_some());
}

/// The pieces the proof is run on are the form itself: cut after every four spans (2.75 turns:
/// pieces of 4, 4 and 3 quarters that meet at whole quarters), each piece's points are the
/// form's at the same parameters, bit for bit, at its ends and inside each of its spans. A form
/// of one turn, and one that is not rational, has no pieces.
#[test]
fn a_wound_forms_pieces_are_the_form_over_their_spans() {
    let k = k();
    let label = Record::Cylinder {
        frame: far_frame(),
        radius: 3.0,
    };
    let (net, d) = wound(&label, -2.0 * PI, 2.75);
    let (whole, _) = spline(&k, &net, d).unwrap();
    let pieces = turn_pieces(&net, d[1]).unwrap();
    let boxes: Vec<[f64; 2]> = pieces.iter().map(|(_, b)| b[0]).collect();
    assert_eq!(boxes, [[-4.0, 0.0], [0.0, 4.0], [4.0, 7.0]]);
    for (piece, b) in &pieces {
        assert_eq!(b[1], d[1]);
        let (part, _) = spline(&k, piece, *b).unwrap();
        let [u0, u1] = b[0];
        let steps = 8 * (u1 - u0) as usize;
        for i in 0..=steps {
            let u = u0 + (u1 - u0) * i as f64 / steps as f64;
            for v in [0.0, 1.25, 3.0] {
                let uv = Point2::new(u, v);
                let (a, b) = (
                    part.evaluate_point(uv).unwrap(),
                    whole.evaluate_point(uv).unwrap(),
                );
                assert_eq!([a.x, a.y, a.z], [b.x, b.y, b.z], "u {u} v {v}");
            }
        }
    }
    let (turn, d) = form::surface(&label, [[0.0, 2.0 * PI], [0.0, 3.0]]).unwrap();
    assert!(turn_pieces(&turn, d[1]).is_none());
    let flat = Record::Spline {
        u_knots: vec![0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 5.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: (0..6)
            .map(|i| vec![[f64::from(i), 0.0, 0.0], [f64::from(i), 1.0, 0.0]])
            .collect(),
    };
    assert!(turn_pieces(&flat, [0.0, 1.0]).is_none());
}

#[test]
fn recognise_revolved_classifies_analytics_and_barrel() {
    let k = k();
    let s2 = core::f64::consts::FRAC_1_SQRT_2;
    let half_surface = |profile: [([f64; 2], f64); 3]| -> Record {
        let dir_xy = [
            (1.0, 0.0, 1.0),
            (1.0, 1.0, s2),
            (0.0, 1.0, 1.0),
            (-1.0, 1.0, s2),
            (-1.0, 0.0, 1.0),
        ];
        let homogeneous = dir_xy
            .iter()
            .map(|&(ux, uy, wu)| {
                profile
                    .iter()
                    .map(|&([r, z], wv)| {
                        let w = wu * wv;
                        [ux * r * w, uy * r * w, z * w, w]
                    })
                    .collect()
            })
            .collect();
        Record::RationalSpline {
            u_knots: vec![0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            homogeneous,
        }
    };
    let domain = [[0.0, 1.0], [0.0, 1.0]];
    let cyl = recognise_revolved(
        &k,
        &half_surface([([20.0, 0.0], 1.0), ([20.0, 15.0], 1.0), ([20.0, 30.0], 1.0)]),
        domain,
    )
    .unwrap();
    assert!(
        matches!(cyl, Some((Record::Cylinder { radius, .. }, _)) if (radius - 20.0).abs() < 1e-6),
        "{cyl:?}"
    );

    let cone = recognise_revolved(
        &k,
        &half_surface([([20.0, 0.0], 1.0), ([15.0, 15.0], 1.0), ([10.0, 30.0], 1.0)]),
        domain,
    )
    .unwrap();
    assert!(matches!(cone, Some((Record::Cone { .. }, _))), "{cone:?}");

    let sphere = recognise_revolved(
        &k,
        &half_surface([
            ([20.0 * s2, 20.0 - 20.0 * s2], 1.0),
            ([20.0 * core::f64::consts::SQRT_2, 20.0], s2),
            ([20.0 * s2, 20.0 + 20.0 * s2], 1.0),
        ]),
        domain,
    )
    .unwrap();
    assert!(
        matches!(sphere, Some((Record::Sphere { radius, .. }, _)) if (radius - 20.0).abs() < 1e-6),
        "{sphere:?}"
    );

    let torus = recognise_revolved(
        &k,
        &half_surface([
            ([20.0 + 10.0 * s2, 10.0 - 10.0 * s2], 1.0),
            ([20.0 + 10.0 * core::f64::consts::SQRT_2, 10.0], s2),
            ([20.0 + 10.0 * s2, 10.0 + 10.0 * s2], 1.0),
        ]),
        domain,
    )
    .unwrap();
    assert!(
        matches!(torus, Some((Record::Torus { major_radius, minor_radius, .. }, _)) if (major_radius - 20.0).abs() < 1e-6 && (minor_radius - 10.0).abs() < 1e-6),
        "{torus:?}"
    );

    let barrel = recognise_revolved(
        &k,
        &half_surface([([20.0, 0.0], 1.0), ([24.0, 15.0], 1.0), ([20.0, 30.0], 1.0)]),
        domain,
    )
    .unwrap();
    assert!(
        matches!(barrel, Some((Record::PlacedRevolution { .. }, _))),
        "{barrel:?}"
    );

    // An axially folded half-cylinder (z controls [0, 4, 1]) must NOT be promoted to an analytic
    // cylinder, whereas a monotone [0, 0.5, 1] half-cylinder promotes cleanly.
    let folded = recognise_revolved(
        &k,
        &half_surface([([20.0, 0.0], 1.0), ([20.0, 4.0], 1.0), ([20.0, 1.0], 1.0)]),
        domain,
    )
    .unwrap();
    assert!(
        !matches!(folded, Some((Record::Cylinder { .. }, _))),
        "folded cylinder must not promote: {folded:?}"
    );
    let monotone = recognise_revolved(
        &k,
        &half_surface([([20.0, 0.0], 1.0), ([20.0, 0.5], 1.0), ([20.0, 1.0], 1.0)]),
        domain,
    )
    .unwrap();
    assert!(
        matches!(monotone, Some((Record::Cylinder { radius, .. }, _)) if (radius - 20.0).abs() < 1e-6),
        "{monotone:?}"
    );
}

#[test]
fn recognise_revolved_recognises_multi_turn_cylinders_only_when_continuous_and_exact() {
    use core::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_4, SQRT_2};

    let k = k();
    let expand_knots = |knots: &[f64], mults: &[usize]| -> Vec<f64> {
        let mut out = Vec::new();
        for (&knot, &mult) in knots.iter().zip(mults) {
            out.extend(core::iter::repeat_n(knot, mult));
        }
        out
    };
    let make_cylinder = |quarters: usize,
                         origin: [f64; 3],
                         heights: &[f64],
                         lin_knots: &[f64],
                         lin_mults: &[usize],
                         top_offset: [f64; 3],
                         u_circ: bool|
     -> (Record, [[f64; 2]; 2]) {
        let r = 4.0;
        let circ_pt = |i: usize, h: f64, off: [f64; 3]| {
            let angle = i as f64 * FRAC_PI_4;
            let rad = if i.is_multiple_of(2) { r } else { r * SQRT_2 };
            let w = if i.is_multiple_of(2) {
                1.0
            } else {
                FRAC_1_SQRT_2
            };
            let px = origin[0] + rad * det::cos(angle) + off[0];
            let py = origin[1] + rad * det::sin(angle) + off[1];
            let pz = origin[2] + h + off[2];
            [px * w, py * w, pz * w, w]
        };
        let n_circ = 2 * quarters + 1;
        let circ_mults: Vec<usize> = (0..=quarters)
            .map(|i| if i == 0 || i == quarters { 3 } else { 2 })
            .collect();
        let circ_knots: Vec<f64> = (0..=quarters).map(|i| i as f64).collect();
        let circ_expanded = expand_knots(&circ_knots, &circ_mults);
        let lin_expanded = expand_knots(lin_knots, lin_mults);
        let (u_knots, v_knots, homogeneous) = if u_circ {
            let rows = (0..n_circ)
                .map(|i| {
                    heights
                        .iter()
                        .enumerate()
                        .map(|(j, &h)| {
                            let off = if j + 1 == heights.len() {
                                top_offset
                            } else {
                                [0.0; 3]
                            };
                            circ_pt(i, h, off)
                        })
                        .collect()
                })
                .collect();
            (circ_expanded, lin_expanded, rows)
        } else {
            let rows = heights
                .iter()
                .enumerate()
                .map(|(j, &h)| {
                    let off = if j + 1 == heights.len() {
                        top_offset
                    } else {
                        [0.0; 3]
                    };
                    (0..n_circ).map(|i| circ_pt(i, h, off)).collect()
                })
                .collect();
            (lin_expanded, circ_expanded, rows)
        };
        let domain = [
            [*u_knots.first().unwrap(), *u_knots.last().unwrap()],
            [*v_knots.first().unwrap(), *v_knots.last().unwrap()],
        ];
        (
            Record::RationalSpline {
                u_knots,
                v_knots,
                homogeneous,
            },
            domain,
        )
    };

    for (u_circ, heights, expected_flip) in [
        (true, &[0.0, 5.0][..], false),
        (true, &[5.0, 0.0][..], true),
        (false, &[0.0, 5.0][..], true),
        (false, &[5.0, 0.0][..], false),
    ] {
        let (rec, dom) = make_cylinder(
            10,
            [0.0; 3],
            heights,
            &[0.0, 1.0],
            &[2, 2],
            [0.0; 3],
            u_circ,
        );
        let got = recognise_revolved(&k, &rec, dom).unwrap();
        assert!(
            matches!(got, Some((Record::Cylinder { radius, .. }, flip)) if (radius - 4.0).abs() < 1e-6 && flip == expected_flip),
            "u_circ={u_circ} heights={heights:?}: {got:?}"
        );
    }

    // Continuous multi-span extrusion (`k == 1` interior) promotes cleanly.
    let (cont, dom) = make_cylinder(
        10,
        [0.0; 3],
        &[0.0, 1.0, 2.0],
        &[0.0, 0.5, 1.0],
        &[2, 1, 2],
        [0.0; 3],
        true,
    );
    assert!(matches!(
        recognise_revolved(&k, &cont, dom).unwrap(),
        Some((Record::Cylinder { radius, .. }, false)) if (radius - 4.0).abs() < 1e-6
    ));

    // Discontinuous linear knots (`k == 2` interior in degree 1) encode bands and stay NURBS.
    let (disc, dom) = make_cylinder(
        10,
        [0.0; 3],
        &[0.0, 1.0, 10.0, 11.0],
        &[0.0, 0.5, 1.0],
        &[2, 2, 2],
        [0.0; 3],
        true,
    );
    assert!(recognise_revolved(&k, &disc, dom).unwrap().is_none());

    // Far from the origin (`|p0| = 1e6`), exact cylinder promotes while a `1e-4` drift rejects.
    let (far_exact, dom) = make_cylinder(
        10,
        [1.0e6, 0.0, 0.0],
        &[0.0, 5.0],
        &[0.0, 1.0],
        &[2, 2],
        [0.0; 3],
        true,
    );
    assert!(matches!(
        recognise_revolved(&k, &far_exact, dom).unwrap(),
        Some((Record::Cylinder { radius, .. }, false)) if (radius - 4.0).abs() < 1e-6
    ));
    let (far_drifted, dom) = make_cylinder(
        10,
        [1.0e6, 0.0, 0.0],
        &[0.0, 5.0],
        &[0.0, 1.0],
        &[2, 2],
        [1.0e-4, 0.0, 0.0],
        true,
    );
    assert!(recognise_revolved(&k, &far_drifted, dom).unwrap().is_none());
}

/// A revolution placed far from the world origin keeps its profile's radius when its meridian is
/// turned into the canonical half-plane (#27204): a line 10 from the axis k = (0.768, -0.576,
/// 0.28) through C = (1e5, -2e5, 5e4), 12.5 either side of C along it. The frame's origin stays
/// beside the profile, not at the foot of the world origin on the axis 206 000 mm away (C·k =
/// 76 800 + 115 200 + 14 000), so the turned line's ends are still 10 from the axis to the
/// rounding of coordinates near 2.2e5. A guard: it passes on main as well.
#[test]
fn a_revolution_far_from_the_origin_keeps_its_radius_in_the_canonical_half_plane() {
    let c = Vec3::new(1.0e5, -2.0e5, 5.0e4);
    let k = Vec3::new(0.768, -0.576, 0.28);
    // square to k: 0.6 · 0.768 - 0.8 · 0.576 = 0
    let side = Vec3::new(0.6, 0.8, 0.0) * 10.0;
    let at = |p: Vec3| [p.x, p.y, p.z];
    let line = Curve::Line {
        start: at(c - k * 12.5 + side),
        end: at(c + k * 12.5 + side),
    };
    let (origin, axis, turned) = canonical_revolution(c, k, &line).unwrap();
    let Curve::Line { start, end } = turned else {
        panic!("a line: {turned:?}");
    };
    for p in [start, end] {
        let d = Vec3::new(p[0], p[1], p[2]) - origin;
        let radius = (d - axis * d.dot(axis)).length();
        assert!((radius - 10.0).abs() <= 1e-9, "radius {radius}");
    }
}

/// A corner wall of a block as a STEP file may write it: a cubic in u over three spans (the side
/// before the corner continued, the corner from (39.8, 0) to (40, 0.12) with handles 0.6 of the
/// way to (40, 0), the side after it continued), linear in v over a height of 20. With `bulge`
/// the continued sides bend off their line by `bulge k^2` of the corner's leg at `k` along
/// them; their first control points then leave the line, so the surface turns at the knots 1
/// and 2 (by 5.7 degrees at 0.3), the ends of the corner span. With none it is tangent
/// continuous there.
fn corner_spline(bulge: f64) -> Record {
    let (a, b, t) = ((39.8, 0.0), (40.0, 0.12), (40.0, 0.0));
    let mv = |p: (f64, f64), f: f64| (p.0 + (t.0 - p.0) * f, p.1 + (t.1 - p.1) * f);
    let off = |p: (f64, f64), k: f64| {
        let (x, y) = mv(p, -k);
        let (sx, sy) = (p.0 - t.0, p.1 - t.1);
        (x - sy * bulge * k * k, y + sx * bulge * k * k)
    };
    let mut c: Vec<(f64, f64)> = [1.0, 2.0 / 3.0, 1.0 / 3.0]
        .iter()
        .map(|&k| off(a, k))
        .collect();
    c.extend([a, mv(a, 0.6), mv(b, 0.6), b]);
    c.extend([1.0 / 3.0, 2.0 / 3.0, 1.0].iter().map(|&k| off(b, k)));
    Record::Spline {
        u_knots: vec![
            0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0, 2.0, 2.0, 3.0, 3.0, 3.0, 3.0,
        ],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: c
            .iter()
            .map(|p| vec![[p.0, p.1, 0.0], [p.0, p.1, 20.0]])
            .collect(),
    }
}

/// `on_smooth_piece`: a spline creased at the knots 1 and 2, whose face lies between them (its
/// loops within the rounding of a parameter of those knots), is kept to that piece: knots 1 to 2,
/// the same points to the rounding of the extraction, and its box cut to the piece. The whole
/// spline fails the kernel's `SmSurface` Test #4; the piece passes every test. Kept as it is:
/// the same spline under a face that crosses the crease at 1, or that reaches past it by more
/// than `100 SM_EFF_ZERO (1 + |t|)` (1e-9 past 1), and the spline with straight continued sides,
/// which turns at no knot.
#[test]
fn a_spline_creased_only_beyond_its_face_is_kept_to_the_piece_between_its_creases() {
    use crate::nurbs::b_spline_surface::SurfParamType;
    let k = k();
    let u_knots = |f: &FaceSurface| match f.surface.kind() {
        SurfaceKind::BSpline(net) => net.knots(SurfParamType::U, None).unwrap().0,
        other => panic!("not a B-spline: {other:?}"),
    };
    // the box a record gives such a face: its loops' box grown by 2e-6
    let made = |bulge: f64| {
        face_surface(
            &k,
            &corner_spline(bulge),
            None,
            [[1.0 - 2e-6, 2.0 + 2e-6], [0.0, 1.0]],
            &[],
        )
        .unwrap()
    };
    let creased = made(0.3);
    assert!(
        check_failures(&k, &creased.surface)
            .iter()
            .any(|f| f.1 == 4),
        "{:?}",
        check_failures(&k, &creased.surface)
    );
    // loops on the knots to the rounding of their coordinates, as a record's pcurves are
    let piece = on_smooth_piece(
        &k,
        creased.clone(),
        [[1.0 - 1e-13, 2.0 + 2e-13], [0.0, 1.0]],
    )
    .unwrap();
    assert_eq!(u_knots(&piece), vec![1.0, 2.0]);
    assert_eq!(check_failures(&k, &piece.surface), vec![]);
    assert_eq!(
        [piece.uv_domain.u_min(), piece.uv_domain.u_max()],
        [1.0, 2.0]
    );
    for u in [1.0, 1.25, 1.5, 1.75, 2.0] {
        for v in [0.0, 0.5, 1.0] {
            let uv = Point2::new(u, v);
            let (p, q) = (
                creased.surface.evaluate_point(&k, uv).unwrap(),
                piece.surface.evaluate_point(&k, uv).unwrap(),
            );
            assert!(
                p.distance(q) <= 1e-12 * 40.0,
                "({u}, {v}): {}",
                p.distance(q)
            );
        }
    }
    let kept = |f: FaceSurface, within: [[f64; 2]; 2]| {
        let before = u_knots(&f);
        assert_eq!(
            u_knots(&on_smooth_piece(&k, f, within).unwrap()),
            before,
            "{within:?}"
        );
    };
    kept(creased.clone(), [[0.5, 2.0], [0.0, 1.0]]);
    kept(creased.clone(), [[1.0 - 1e-9, 2.0], [0.0, 1.0]]);
    kept(creased, [[2.0, 3.5], [0.0, 1.0]]);
    let straight = made(0.0);
    assert_eq!(check_failures(&k, &straight.surface), vec![]);
    kept(straight, [[1.0, 2.0], [0.0, 1.0]]);
}

/// `on_smooth_piece` keeps a spline whole where a bound of the piece between its creases has a
/// second knot within `PATCH_SNAP_TOL` of it. The net is of degree 1 in u over the knots 0, `a`,
/// 1, 2, its points (0, -1), (0, 0), (1, 0), (1, 1) turning at each inner knot, and the face lies
/// on [1, 2]. A record's spline never has such knots: the kernel's knot fix-up
/// (`fixup_knot_vector` at `EFF_ZERO_PARAM`) spreads `a = 1 - 5e-9` and 1 more than
/// `PATCH_SNAP_TOL` apart. A surface over its NURB as given (borrowed, not fixed up) keeps them;
/// the extraction moves a bound to the first knot within that distance, so the piece it cuts for
/// [1, 2] starts at `a` and is scaled back to [1, 2], its first point (0, 0), not the surface's
/// (1, 0). That surface is kept whole; with `a = 0.5` it is cut on 1 and starts at (1, 0).
#[test]
fn a_spline_whose_crease_has_a_second_knot_beside_it_is_kept_whole() {
    use crate::nurbs::b_spline_surface::SurfParamType;
    use crate::nurbs::srf_tool::p1::PATCH_SNAP_TOL;
    let k = k();
    let label = |a: f64| Record::Spline {
        u_knots: vec![0.0, 0.0, a, 1.0, 2.0, 2.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: [(0.0, -1.0), (0.0, 0.0), (1.0, 0.0), (1.0, 1.0)]
            .iter()
            .map(|&(x, y)| vec![[x, y, 0.0], [x, y, 1.0]])
            .collect(),
    };
    let domain = [[0.0, 2.0], [0.0, 1.0]];
    let within = [[1.0 - 1e-13, 2.0], [0.0, 1.0]];
    let u_knots = |f: &FaceSurface| match f.surface.kind() {
        SurfaceKind::BSpline(net) => net.knots(SurfParamType::U, None).unwrap().0,
        other => panic!("not a B-spline: {other:?}"),
    };
    // the surface over the record's knots as they are, not fixed up
    let exact = |a: f64| {
        let made = face_surface(&k, &label(a), None, domain, &[]).unwrap();
        let SurfaceKind::BSpline(net) = made.surface.kind() else {
            panic!("not a B-spline")
        };
        let fixed = net.knots(SurfParamType::U, None).unwrap().0;
        let mut nurb = net.gw_nurb().unwrap().clone();
        nurb.u_knots_mut()
            .copy_from_slice(&[0.0, 0.0, a, 1.0, 2.0, 2.0]);
        let surface = Surface::from(BSplineSurface::from_nurb(nurb, true));
        (fixed, FaceSurface { surface, ..made })
    };
    let close = 1.0 - 5e-9;
    let (fixed, made) = exact(close);
    assert!(fixed[2] - fixed[1] > PATCH_SNAP_TOL, "{fixed:?}");
    assert_eq!(u_knots(&made), vec![0.0, close, 1.0, 2.0]);
    let SurfaceKind::BSpline(net) = made.surface.kind() else {
        panic!("not a B-spline")
    };
    let cut = Surface::from(
        net.copy_sub_patch(&Extent2d::from_bounds(1.0, 0.0, 2.0, 1.0))
            .unwrap(),
    );
    let start = cut.evaluate_point(&k, Point2::new(1.0, 0.0)).unwrap();
    assert!(
        start.distance(Point3::new(1.0, 0.0, 0.0)) > 0.5,
        "{start:?}"
    );
    let before = u_knots(&made);
    assert_eq!(u_knots(&on_smooth_piece(&k, made, within).unwrap()), before);
    let (_, far) = exact(0.5);
    let kept = on_smooth_piece(&k, far, within).unwrap();
    assert_eq!(u_knots(&kept), vec![1.0, 2.0]);
    let start = kept
        .surface
        .evaluate_point(&k, Point2::new(1.0, 0.0))
        .unwrap();
    assert!(
        start.distance(Point3::new(1.0, 0.0, 0.0)) <= 1e-15,
        "{start:?}"
    );
}

/// SolidCraft #40739: a shallow 40 mm arc rising 0.0001 mm is a cylinder of radius about
/// 2e6 mm. Its exported form and label agree, but the fitted generator's height datum was
/// 6.5790994e-5 mm off after carrying the label onto the form. A point drop must follow the
/// cylinder's own axial parameter, not the displaced line's.
#[test]
fn shallow_cylinder_label_drops_points_at_their_true_height() {
    use crate::geom::assert_array::{AssertArray, ObjectKey};
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::surface::implicit::AnalyticSupport;
    use crate::surface::surface::p4::NoObject;
    use crate::surface::surface::p5::DropPointOptions;

    let k = Kernel::default();
    let width = 40.000000001244516;
    let label = Record::Cylinder {
        frame: Frame {
            origin: [20.0, 20.0, -1999989.9999546614],
            x_axis: [0.000009999999999738034, 0.0, 0.99999999995],
            y_axis: [-0.99999999995, 0.0, 0.000009999999999738034],
        },
        radius: 2000000.0000546614,
    };
    let net = Record::RationalSpline {
        u_knots: vec![0.0, 0.0, 0.0, width, width, width],
        v_knots: vec![0.0, 0.0, 20.0, 20.0],
        homogeneous: vec![
            vec![
                [40.00000000002268, 20.0, 10.0, 1.0],
                [40.00000000002268, 0.0, 10.0, 1.0],
            ],
            vec![
                [
                    19.99999999890042,
                    19.999999999,
                    10.000199999490471,
                    0.99999999995,
                ],
                [19.99999999890042, 0.0, 10.000199999490471, 0.99999999995],
            ],
            vec![
                [-2.2183854753166088e-10, 20.0, 9.999999999980973, 1.0],
                [-2.2183854753166088e-10, 0.0, 9.999999999980973, 1.0],
            ],
        ],
    };
    let box_uv = [[0.0, width], [0.0, 20.0]];
    let (form, _) = spline(&k, &net, box_uv).unwrap();
    let mut f = face_surface(&k, &label, Some(&net), box_uv, &[]).unwrap();
    f.surface.set_owner_zone_tol_3d(Some(2e-5));
    let SurfaceKind::Cone(cylinder) = f.surface.kind() else {
        panic!("the exact form must retain its cylinder label");
    };
    assert!(cylinder.is_cylinder() && f.trims);
    let mut report = AssertArray::new();
    assert!(
        f.surface
            .assert_valid(&k, Some(&mut report), 2, ObjectKey(1))
            .unwrap(),
        "{report:?}"
    );
    let placement = cylinder.rev().position();
    let x = placement.x_axis();
    let y = placement.y_axis();
    let (ct, st) = (det::cos(1e-3_f64), det::sin(1e-3_f64));
    let turned = AnalyticSupport::Cylinder {
        placement: Axis2Placement::new(placement.origin(), x * ct + y * st, -x * st + y * ct),
        radius: cylinder.base_radius(),
    };
    assert!(
        turned.build(&k, form.copy()).is_err(),
        "#2588: turned shallow cylinder must be refused"
    );
    let surface = &f.surface;
    let domain = &f.uv_domain;
    // Both circular rims and both axial rulings, including endpoints, with a previous foot
    // as the next guess in the same way the edge/face gap sampling uses one.
    for side in 0..4 {
        let mut guess = None;
        for i in 0..=100 {
            let t = f64::from(i) / 100.0;
            let uv = match side {
                0 => Point2::new(t * width, 20.0),
                1 => Point2::new(0.0, t * 20.0),
                2 => Point2::new(width, t * 20.0),
                _ => Point2::new(t * width, 0.0),
            };
            let p = form.evaluate_point(uv).unwrap();
            let d = surface
                .drop_point::<NoObject>(
                    &k,
                    p,
                    domain,
                    &DropPointOptions {
                        guess_uv: guess,
                        ..Default::default()
                    },
                )
                .unwrap();
            assert!(d.success && d.gap < 1e-8, "side {side}, {i}: {d:?}");
            assert!(surface.evaluate_point(&k, d.result_uv).unwrap().distance(p) < 1e-8);
            guess = Some(d.result_uv);
        }
    }
    let frame = cylinder.rev().position();
    let mid = form.evaluate_point(Point2::new(width / 2.0, 10.0)).unwrap();
    let d = mid - frame.origin();
    let radial = (d - frame.z_axis() * d.dot(frame.z_axis()))
        .unitize()
        .unwrap();
    let end = form.evaluate_point(Point2::new(width / 2.0, 20.0)).unwrap();
    // Genuine gaps past the tolerance must remain gaps, radially and beyond the bounded
    // cylinder's height. Neither the tolerance nor the surface domain was changed.
    for p in [mid + radial * 1e-4, end + frame.z_axis() * 1e-4] {
        let d = surface
            .drop_point::<NoObject>(&k, p, domain, &DropPointOptions::default())
            .unwrap();
        assert!(d.success && (d.gap - 1e-4).abs() < 1e-7, "{d:?}");
    }
}
