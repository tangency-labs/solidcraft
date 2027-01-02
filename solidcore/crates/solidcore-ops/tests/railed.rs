//! tangency-labs/solidcore#3140: the loft guided by rails and the blend through ordered
//! cross-sections, through ops.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::float_arithmetic
)]

mod common;

use common::edge_at;
use solidcore_ops::make_cylinder;
use solidcore_ops::sweep::railed::{
    blend_folds, blend_least_radius, loft_blend, loft_rails, open_section_turns, point_frames,
    polyline_rail, section_frames, section_positions, share_in_face, skin_rail_stations,
    BlendFrame, Continuity, RailFit, RailLoft, RailSection,
};
use solidcore_ops::sweep::{Curve, LoftCurve, LoftLeave};
use solidcore_ops::{Error, PointClass};

fn line(start: [f64; 3], end: [f64; 3]) -> Curve {
    Curve::Line { start, end }
}

/// A square of side `2 s` about the z axis at height `z`, as four lines.
fn square(s: f64, z: f64) -> Vec<Curve> {
    let c = [[s, -s, z], [s, s, z], [-s, s, z], [-s, -s, z]];
    (0..4).map(|i| line(c[i], c[(i + 1) % 4])).collect()
}

fn section(s: f64, z: f64) -> RailSection {
    RailSection {
        origin: [0.0, 0.0, z],
        normal: [0.0, 0.0, 1.0],
        curves: square(s, z),
    }
}

/// A square frustum: sections of side 2 at z = 0 and side 4 at z = 10, one straight rail
/// through a corner of each. Every station is the frustum's square there, so the solid is the
/// frustum, `h / 3 (A_0 + A_1 + sqrt(A_0 A_1)) = 10 / 3 (4 + 16 + 8)`.
#[test]
fn a_straight_rail_lofts_the_square_frustum() {
    let rail = line([1.0, -1.0, 0.0], [2.0, -2.0, 10.0]);
    let body = loft_rails(
        &[section(1.0, 0.0), section(2.0, 10.0)],
        &[rail],
        &RailLoft::new(1e-6),
    )
    .unwrap();
    let v = body.volume(1e-10).unwrap();
    let want = 10.0 / 3.0 * 28.0;
    assert!((v - want).abs() <= 1e-6 * want, "{v} against {want}");
}

/// Squares at seven heights skinned in three pieces, split at the third and the fifth: each piece
/// has a wall along each of the four columns, so the skin has twelve and says the column of each.
/// The squares are apart in size at every height, and a wall along column `k` has its corners at
/// the ends of the squares' side `k` and nowhere else, whatever its height. That holds where the
/// sizes fall evenly, whose walls are planes, and where they don't; as a sheet and capped, the
/// caps along no column.
#[test]
fn a_skin_in_pieces_names_the_column_of_every_wall() {
    let even = [10.0, 9.0, 8.0, 7.0, 6.0, 5.0, 4.0];
    let bent = [10.0, 9.5, 8.0, 7.5, 5.0, 4.5, 4.0];
    for (sizes, cap) in [(even, false), (even, true), (bent, false), (bent, true)] {
        let heights = [0.0, 10.0, 20.0, 30.0, 40.0, 50.0, 60.0];
        let corners = |s: f64, z: f64| [[s, -s, z], [s, s, z], [-s, s, z], [-s, -s, z]];
        let rows: Vec<Vec<LoftCurve>> = sizes
            .into_iter()
            .zip(heights)
            .map(|(s, z)| {
                let c = corners(s, z);
                let side = |i: usize| [c[i], c[(i + 1) % 4]].map(|[x, y, z]| [x, y, z, 1.0]);
                (0..4)
                    .map(|i| LoftCurve {
                        degree: 1,
                        knots: vec![0.0, 0.0, 1.0, 1.0],
                        points: side(i).to_vec(),
                    })
                    .collect()
            })
            .collect();
        let how = RailLoft {
            cap,
            ..RailLoft::new(1e-6)
        };
        let (body, columns) =
            skin_rail_stations(&rows, &[2, 4], &how, [LoftLeave::default(); 2]).unwrap();
        let columns = columns.expect("the skin's own account");
        let (record, _) = body.to_record().unwrap();
        assert_eq!(columns.len(), record.faces.len());
        assert_eq!(columns.len(), if cap { 14 } else { 12 });
        for k in 0..4 {
            let along = columns.iter().filter(|c| c.as_slice() == [k]).count();
            assert_eq!(along, 3, "column {k}: {columns:?}");
        }
        let caps = columns.iter().filter(|c| c.is_empty()).count();
        assert_eq!(caps, if cap { 2 } else { 0 });
        for e in &record.edges {
            for u in &e.uses {
                let [k] = columns[u.face as usize][..] else {
                    continue;
                };
                for v in e.vertices {
                    let [x, y, _] = record.vertices[v as usize].point;
                    let corner = match (x > 0.0, y > 0.0) {
                        (true, false) => 0,
                        (true, true) => 1,
                        (false, true) => 2,
                        (false, false) => 3,
                    };
                    assert!(
                        corner == k || corner == (k + 1) % 4,
                        "a wall along column {k} at corner {corner}"
                    );
                }
            }
        }
    }
}

/// Stretched instead of scaled, the loft along the same rail builds (the station stretched
/// across to the rail only).
#[test]
fn a_stretched_straight_rail_lofts_the_same_frustum() {
    let rail = line([1.0, -1.0, 0.0], [2.0, -2.0, 10.0]);
    let how = RailLoft {
        fit: RailFit::Stretch,
        ..RailLoft::new(1e-6)
    };
    let body = loft_rails(&[section(1.0, 0.0), section(2.0, 10.0)], &[rail], &how);
    assert!(body.is_ok(), "{body:?}");
}

/// Four straight rails through the corners of the square frustum (three or more rails warp the
/// stations; straight rails along the frustum's wall leave every station the frustum's square):
/// the solid is the same frustum, `h / 3 (A_0 + A_1 + sqrt(A_0 A_1))`.
#[test]
fn four_straight_rails_loft_the_square_frustum() {
    let corners = [[1.0, -1.0], [1.0, 1.0], [-1.0, 1.0], [-1.0, -1.0]];
    let rails: Vec<Curve> = corners
        .iter()
        .map(|c| line([c[0], c[1], 0.0], [2.0 * c[0], 2.0 * c[1], 10.0]))
        .collect();
    let body = loft_rails(
        &[section(1.0, 0.0), section(2.0, 10.0)],
        &rails,
        &RailLoft::new(1e-6),
    )
    .unwrap();
    let v = body.volume(1e-10).unwrap();
    let want = 10.0 / 3.0 * 28.0;
    assert!((v - want).abs() <= 1e-6 * want, "{v} against {want}");
}

/// Ends square to their sections on a loft along four rails (tangency-labs/solidcraft#7830):
/// four straight rails up the corners of a square of side 2 from z = 0 to 10 leave every
/// station that square and leave each section square already, so with either end square, to
/// any order, the solid is still the box, 2 · 2 · 10 = 40. Along the frustum's slanting rails
/// (as [`four_straight_rails_loft_the_square_frustum`]) square ends bend the walls near the
/// sections; the loft still builds with every guided edge certified within the tolerance asked
/// (`RailLoft::relative(1e-4)`, the application's): the certificate is what is checked.
#[test]
fn four_rails_take_square_ends() {
    use solidcore_ops::sweep::LoftEnd;
    let corners = [[1.0, -1.0], [1.0, 1.0], [-1.0, 1.0], [-1.0, -1.0]];
    let up: Vec<Curve> = corners
        .iter()
        .map(|c| line([c[0], c[1], 0.0], [c[0], c[1], 10.0]))
        .collect();
    for order in 1..=3 {
        let square = LoftEnd::Square {
            weight: 1.0,
            order,
            by_control_points: false,
        };
        for ends in [
            [square, LoftEnd::Free],
            [LoftEnd::Free, square],
            [square, square],
        ] {
            let how = RailLoft {
                ends,
                ..RailLoft::new(1e-6)
            };
            let body = loft_rails(&[section(1.0, 0.0), section(1.0, 10.0)], &up, &how).unwrap();
            let v = body.volume(1e-10).unwrap();
            assert!((v - 40.0).abs() <= 1e-6 * 40.0, "{ends:?}: {v}");
        }
    }
    let slanting: Vec<Curve> = corners
        .iter()
        .map(|c| line([c[0], c[1], 0.0], [2.0 * c[0], 2.0 * c[1], 10.0]))
        .collect();
    for order in 1..=3 {
        let square = LoftEnd::Square {
            weight: 1.0,
            order,
            by_control_points: false,
        };
        let how = RailLoft {
            ends: [square, square],
            ..RailLoft::relative(1e-4)
        };
        let body = loft_rails(&[section(1.0, 0.0), section(2.0, 10.0)], &slanting, &how)
            .unwrap_or_else(|e| panic!("order {order}: {e}"));
        let v = body.volume(1e-10).unwrap();
        assert!(v > 0.0, "order {order}: {v}");
    }
    // Both free, the loft is the frustum as before.
    let how = RailLoft {
        ends: [LoftEnd::Free; 2],
        ..RailLoft::new(1e-6)
    };
    let body = loft_rails(&[section(1.0, 0.0), section(2.0, 10.0)], &slanting, &how).unwrap();
    let want = 10.0 / 3.0 * 28.0;
    let v = body.volume(1e-10).unwrap();
    assert!((v - want).abs() <= 1e-6 * want, "{v} against {want}");
}

/// Square ends along three rails that are not alike, on a circle of radius 10 carried a quarter
/// turn round an axis 40 away: each rail runs 45° round the circle on the way, and one bulges
/// out by 2 between the ends. The stations are started alike, as the rails guide them, so the
/// wall comes in the same three faces whichever order the ends are square to. (A station started
/// instead at its knot nearest the one before slides round the circle by a knot now and then,
/// which cuts the wall into seven.) The ends bend the wall only near the sections: the volume is
/// the loft's with free ends to a ten-thousandth.
#[test]
#[allow(clippy::disallowed_methods)] // the rails' own points, not ops computing geometry
fn unlike_rails_with_square_ends_keep_the_stations_starts() {
    use solidcore_ops::sweep::LoftEnd;
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, PI};
    // The point at angle `t` of the circle of radius `r`, the part `s` of the quarter turn on.
    let on = |s: f64, t: f64, r: f64| {
        let (sin, cos) = (s * FRAC_PI_2).sin_cos();
        let out = 40.0 + r * t.cos();
        [out * cos, out * sin, r * t.sin()]
    };
    let circle = |s: f64, normal: [f64; 3]| RailSection {
        origin: on(s, 0.0, 0.0),
        normal,
        curves: vec![Curve::Nurbs {
            degree: 2,
            points: (0..9)
                .map(|i| {
                    let w = if i % 2 == 1 { FRAC_1_SQRT_2 } else { 1.0 };
                    let [x, y, z] = on(s, f64::from(i) * FRAC_PI_4, 10.0 / w);
                    [x, y, z, w]
                })
                .collect(),
            knots: vec![
                0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
            ],
        }],
    };
    let sections = [circle(0.0, [0.0, 1.0, 0.0]), circle(1.0, [-1.0, 0.0, 0.0])];
    let rail = |start: f64, bulge: f64| {
        let points: Vec<[f64; 3]> = (0..=64)
            .map(|i| {
                let s = f64::from(i) / 64.0;
                // Level at both ends, so the rail leaves each section square.
                let round = FRAC_PI_4 * s * s * (3.0 - 2.0 * s);
                on(s, start + round, 10.0 + bulge * (PI * s).sin().powi(2))
            })
            .collect();
        polyline_rail(&points).unwrap()
    };
    let rails = [rail(0.3, 2.0), rail(2.4, 0.0), rail(4.5, 0.0)];
    let made = |end: LoftEnd| {
        let how = RailLoft {
            ends: [end, end],
            ..RailLoft::relative(1e-3)
        };
        loft_rails(&sections, &rails, &how).unwrap()
    };
    let free = made(LoftEnd::Free).volume(1e-9).unwrap();
    for order in 1..=2 {
        let body = made(LoftEnd::Square {
            weight: 1.0,
            order,
            by_control_points: false,
        });
        assert_eq!(body.counts().unwrap(), [5, 9, 6], "order {order}");
        let v = body.volume(1e-9).unwrap();
        assert!((v - free).abs() < 1e-4 * free, "order {order}: {v}, {free}");
    }
}

/// The kernel's refusal past the wires reaches ops as its own error, naming the bound.
#[test]
fn a_rail_loft_past_its_wires_is_refused_naming_the_bound() {
    // a rail that winds between the sections: a cubic through the corners, which the skin
    // through three wires (the sections and one station) cannot follow to 1e-9
    let rail = Curve::Nurbs {
        degree: 3,
        points: vec![
            [1.0, -1.0, 0.0, 1.0],
            [4.0, -4.0, 3.0, 1.0],
            [0.0, 0.0, 7.0, 1.0],
            [2.0, -2.0, 10.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    };
    let how = RailLoft {
        max_wires: 3,
        ..RailLoft::new(1e-9)
    };
    match loft_rails(&[section(1.0, 0.0), section(2.0, 10.0)], &[rail], &how) {
        Err(Error::RailPastTolerance {
            asked,
            reached,
            wires,
        }) => {
            assert_eq!(asked, 1e-9);
            assert!(reached > asked, "{reached}");
            assert!(wires <= 3, "{wires}");
        }
        other => panic!("{other:?}"),
    }
}

/// Two straight sections held at G0 are the ruled sheet between them: a 4 by 3 rectangle.
#[test]
fn a_g0_blend_of_two_lines_is_the_rectangle() {
    let frame = |p: [f64; 3]| BlendFrame {
        p,
        ..BlendFrame::default()
    };
    let a = vec![frame([0.0, 0.0, 0.0]), frame([4.0, 0.0, 0.0])];
    let b = vec![frame([0.0, 3.0, 0.0]), frame([4.0, 3.0, 0.0])];
    let body = loft_blend(&[a, b], [Continuity::G0, Continuity::G0], [0.0, 0.0]).unwrap();
    assert_eq!(body.counts().unwrap()[0], 1);
    let area = body.area(1e-10).unwrap();
    assert!((area - 12.0).abs() <= 1e-9, "{area}");
}

/// The refusals reach ops: one section, no rail, three rails; a blend of one section.
#[test]
fn malformed_lofts_are_refused() {
    let rail = line([1.0, -1.0, 0.0], [2.0, -2.0, 10.0]);
    let how = RailLoft::new(1e-6);
    assert_eq!(
        loft_rails(&[section(1.0, 0.0)], std::slice::from_ref(&rail), &how).err(),
        Some(Error::Argument)
    );
    assert_eq!(
        loft_rails(&[section(1.0, 0.0), section(2.0, 10.0)], &[], &how).err(),
        Some(Error::Argument)
    );
    assert_eq!(
        loft_rails(
            &[section(1.0, 0.0), section(2.0, 10.0)],
            &vec![rail; 17],
            &how
        )
        .err(),
        Some(Error::Argument)
    );
    let one = vec![vec![BlendFrame::default(); 2]];
    assert!(loft_blend(&one, [Continuity::G0; 2], [0.0; 2]).is_err());
}

/// The rims of two coaxial cylinders of radius 5 (one up to z = 10, the other from z = 20) read
/// as frames leaving along their walls (SolidCraft's 0.2 rule), up from the lower and down,
/// back into the blend, from the upper: blended at G1 the sheet leaves each rim along the axis,
/// and is the cylinder's wall between them to its stations' interpolation.
#[test]
fn two_rims_read_as_frames_blend_into_the_wall_between() {
    let lower = make_cylinder([0.0, 0.0, 0.0], 5.0, 10.0).unwrap();
    let upper = make_cylinder([0.0, 0.0, 20.0], 5.0, 10.0).unwrap();
    let a = section_frames(
        &lower,
        &[edge_at(&lower, [0.0, 5.0, 10.0])],
        [0.0, 0.0, 1.0],
        17,
        0.2,
    )
    .unwrap();
    let b = section_frames(
        &upper,
        &[edge_at(&upper, [0.0, 5.0, 20.0])],
        [0.0, 0.0, -1.0],
        17,
        0.2,
    )
    .unwrap();
    for f in a.iter().chain(&b) {
        assert!(f.bend.iter().all(|x| x.abs() <= 1e-9), "{f:?}");
    }
    let sheet = loft_blend(&[a, b], [Continuity::G1, Continuity::G1], [0.0, 0.0]).unwrap();
    assert_eq!(sheet.counts().unwrap()[0], 1);
    let area = sheet.area(1e-8).unwrap();
    let wall = 2.0 * std::f64::consts::PI * 5.0 * 10.0;
    assert!((area - wall).abs() <= 1e-3 * wall, "{area} vs {wall}");
}

/// A frame query on an edge the body does not have is refused.
#[test]
fn a_frame_query_off_the_body_is_refused() {
    let body = make_cylinder([0.0, 0.0, 0.0], 5.0, 10.0).unwrap();
    assert_eq!(
        section_frames(&body, &[99_999], [0.0, 0.0, 1.0], 5, 0.2).err(),
        Some(Error::Argument)
    );
}

/// Two chains of points 3 apart, the second drawn back: read as frames at 5 stations, the
/// second is turned to run as the first, and blended at G0 they are the 4 by 3 rectangle of one
/// face, four edges and four vertices. Left as drawn, the stations would pair across and the
/// sheet would twist through itself.
#[test]
fn two_point_chains_turned_one_way_blend_into_the_rectangle() {
    let a = point_frames(
        &[[0.0, 0.0, 0.0], [1.5, 0.0, 0.0], [4.0, 0.0, 0.0]],
        [0.0, 1.0, 0.0],
        5,
    )
    .unwrap();
    let mut b = point_frames(&[[4.0, 3.0, 0.0], [0.0, 3.0, 0.0]], [0.0, -1.0, 0.0], 5).unwrap();
    for (f, x) in a.iter().zip([0.0, 1.0, 2.0, 3.0, 4.0]) {
        assert!((f.p[0] - x).abs() <= 1e-12 && f.p[1] == 0.0, "{f:?}");
    }
    let ends = |s: &[BlendFrame]| [s[0].p, s[s.len() - 1].p];
    assert_eq!(
        open_section_turns(&[ends(&a), ends(&b)]).unwrap(),
        vec![false, true]
    );
    b.reverse();
    let body = loft_blend(&[a, b], [Continuity::G0, Continuity::G0], [0.0, 0.0]).unwrap();
    assert_eq!(body.counts().unwrap(), [1, 4, 4]);
    let area = body.area(1e-10).unwrap();
    assert!((area - 12.0).abs() <= 1e-9, "{area}");
}

/// The refusals of point chains and turns reach ops: a chain of one point; an end not finite;
/// a closed section, not supported.
#[test]
fn malformed_point_sections_are_refused() {
    assert!(matches!(
        point_frames(&[[1.0, 2.0, 3.0]], [0.0, 0.0, 1.0], 5),
        Err(Error::Refused { .. })
    ));
    let open = [[0.0, 0.0, 0.0], [4.0, 0.0, 0.0]];
    assert_eq!(
        open_section_turns(&[open, [[0.0, 3.0, 0.0], [f64::NAN, 3.0, 0.0]]]).err(),
        Some(Error::Argument)
    );
    assert!(matches!(
        open_section_turns(&[open, [[0.0, 3.0, 0.0], [0.0, 3.0, 0.0]]]),
        Err(Error::Unsupported(_))
    ));
}

/// A polyline rail is solidcore's degree-1 curve through its points, in ops' form: its points
/// with unit weights, its knots spaced as the points are in order; a loft along it builds.
#[test]
fn a_polyline_rail_is_a_degree_one_nurbs_and_guides_a_loft() {
    let points = [[1.0, -1.0, 0.0], [1.5, -1.5, 5.0], [2.0, -2.0, 10.0]];
    match polyline_rail(&points).unwrap() {
        Curve::Nurbs {
            degree,
            points: cp,
            knots,
        } => {
            assert_eq!(degree, 1);
            assert_eq!(
                cp,
                vec![
                    [1.0, -1.0, 0.0, 1.0],
                    [1.5, -1.5, 5.0, 1.0],
                    [2.0, -2.0, 10.0, 1.0]
                ]
            );
            assert_eq!(knots, vec![0.0, 0.0, 0.5, 1.0, 1.0]);
        }
        other => panic!("{other:?}"),
    }
    let rail = polyline_rail(&points).unwrap();
    let body = loft_rails(
        &[section(1.0, 0.0), section(2.0, 10.0)],
        &[rail],
        &RailLoft::new(1e-6),
    )
    .unwrap();
    assert!(body.volume(1e-10).unwrap() > 0.0);
    assert!(polyline_rail(&[[0.0, 0.0, 0.0]]).is_err());
}

/// One rail through the middle of both lines, bowing to y = -5 between them: each station moves
/// with the rail, so the sheet is the line, 20 long, times the parabola's length
/// `10 (sqrt(5) / 2 + asinh(2) / 4)`.
#[test]
fn a_rail_through_the_sections_middles_moves_them_along_it() {
    let sections = [0.0, 10.0].map(|z| RailSection {
        origin: [0.0, 0.0, z],
        normal: [0.0, 0.0, 1.0],
        curves: vec![line([-10.0, 0.0, z], [10.0, 0.0, z])],
    });
    let rail = Curve::Nurbs {
        degree: 2,
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        points: vec![
            [0.0, 0.0, 0.0, 1.0],
            [0.0, -10.0, 5.0, 1.0],
            [0.0, 0.0, 10.0, 1.0],
        ],
    };
    // Open sections make a sheet, which has nothing to cap.
    let how = RailLoft {
        cap: false,
        ..RailLoft::new(1e-6)
    };
    let body = loft_rails(&sections, &[rail], &how).unwrap();
    let area = body.area(1e-10).unwrap();
    // 200 (√5/2 + asinh 2 / 4), written out: ops computes no geometry.
    let want = 295.788_571_508_919_5;
    assert!((area - want).abs() <= 1e-5 * want, "{area} against {want}");
    // A rail crossing the middle between the sections still has nothing to turn about there.
    let crossing = line([-5.0, 0.0, 0.0], [5.0, 0.0, 10.0]);
    let refused = loft_rails(&sections, &[crossing], &how)
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("through the middle of the loft"),
        "{refused}"
    );
}

/// A section held by position alone sits on the stations `section_frames` reads on the same
/// rim, leaves along the unit of `leave` and bends nowhere; an edge off the body is refused.
#[test]
fn a_section_held_by_position_sits_on_its_frames_stations() {
    let lower = make_cylinder([0.0, 0.0, 0.0], 5.0, 10.0).unwrap();
    let rim = [edge_at(&lower, [0.0, 5.0, 10.0])];
    let frames = section_frames(&lower, &rim, [0.0, 0.0, 1.0], 17, 0.2).unwrap();
    let held = section_positions(&lower, &rim, [0.0, 0.0, 5.0], 17).unwrap();
    assert_eq!(held.len(), 17);
    for (h, f) in held.iter().zip(&frames) {
        assert_eq!(h.p, f.p);
        assert_eq!(h.leave, [0.0, 0.0, 1.0]);
        assert_eq!((h.bend, h.bend_change), ([0.0; 3], [0.0; 3]));
    }
    assert_eq!(
        section_positions(&lower, &[99_999], [0.0, 0.0, 1.0], 5).err(),
        Some(Error::Argument)
    );
}

/// Three sections, the middle one twice as deep, with four rails bent at it: two straight
/// runs each. The walls between the rails' corners have to follow the rails in both halves,
/// though the flat walls beside them hold each rail whatever the curved walls do.
#[test]
fn four_bent_rails_hold_the_curved_walls_between_the_flat_ones() {
    let corners = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]];
    let levels = [(1.0, 0.0), (2.0, 10.0), (1.0, 20.0)];
    let sections: Vec<RailSection> = levels
        .iter()
        .map(|&(y, z)| {
            let c = corners.map(|[a, b]| [a, b * y, z]);
            RailSection {
                origin: [0.0, 0.0, z],
                normal: [0.0, 0.0, 1.0],
                curves: (0..4).map(|i| line(c[i], c[(i + 1) % 4])).collect(),
            }
        })
        .collect();
    let rails: Vec<Curve> = corners
        .iter()
        .map(|&[a, b]| polyline_rail(&levels.map(|(y, z)| [a, b * y, z])).unwrap())
        .collect();
    let body = loft_rails(&sections, &rails, &RailLoft::relative(1e-4)).unwrap();
    let v = body.volume(1e-10).unwrap();
    assert!((v - 120.0).abs() <= 1e-4 * 120.0, "{v} against 120");
    for z in [2.0, 5.0, 8.0, 12.0, 15.0, 18.0] {
        let wall = if z < 10.0 {
            1.0 + z / 10.0
        } else {
            3.0 - z / 10.0
        };
        for side in [-1.0, 1.0] {
            let at = |y: f64| [0.0, side * y, z];
            assert_eq!(
                body.classify_point(at(wall - 0.02)).unwrap(),
                PointClass::Inside,
                "inside the wall at z {z}"
            );
            assert_eq!(
                body.classify_point(at(wall + 0.02)).unwrap(),
                PointClass::Outside,
                "outside the wall at z {z}"
            );
        }
    }
}

/// Where the way to the next section starts: at the middle of the points of the wall's edge, or at
/// the middle of the edge.
#[derive(Clone, Copy)]
enum From {
    Points,
    Edge,
}

/// A blend at 41 stations from the lower edge of a wall over an arc of radius `r` and `degrees`,
/// down the wall, to the arc of radius `to` that lies `below`: its frames at the wall, the way
/// from the middle of the one arc's length to the other's that they are left along, and the
/// blend. A frame leaves by that way's part in the wall's plane and bends as the cylinder does.
#[allow(clippy::disallowed_methods)] // the closed form the test compares with
fn below_an_arc_wall(
    (r, to, below, degrees): (f64, f64, f64, f64),
    from: From,
    order: Continuity,
) -> (Vec<BlendFrame>, [f64; 3], solidcore_ops::Body) {
    let half = degrees.to_radians() / 2.0;
    // How far out the middle of an arc's length lies, as a share of its radius.
    let middle = half.sin() / half;
    let out = match from {
        From::Points => (to - r) * middle,
        From::Edge => to * middle - r,
    };
    let way = out.hypot(below);
    let at = |i: usize| (half * (i as f64 / 20.0 - 1.0)).sin_cos();
    let wall: Vec<BlendFrame> = (0..41)
        .map(|i| {
            let (sin, cos) = at(i);
            // The way's parts round the wall and down it.
            let (round, down) = (-out * sin, below);
            let along = round.hypot(down);
            let bend = -(round / along).powi(2) / r;
            BlendFrame {
                p: [r * cos, r * sin, 0.0],
                leave: [-sin * round / along, cos * round / along, -down / along],
                bend: [bend * cos, bend * sin, 0.0],
                bend_change: [0.0; 3],
            }
        })
        .collect();
    let leave = [out / way, 0.0, -below / way];
    let arc = (0..41).map(|i| {
        let (sin, cos) = at(i);
        BlendFrame {
            p: [to * cos, to * sin, -below],
            leave: leave.map(|x| -x),
            ..BlendFrame::default()
        }
    });
    let sections = [wall.clone(), arc.collect()];
    let sheet = loft_blend(&sections, [order, Continuity::G0], [0.0; 2]).unwrap();
    (wall, leave, sheet)
}

/// A blend left almost across the wall it starts at runs over itself at its middle where the next
/// section is wide: the leaving directions beside the middle point at each other. A narrower one,
/// one left more steeply and one straight on do not.
#[test]
fn a_wide_shallow_blend_folds_at_its_middle() {
    for order in [Continuity::G1, Continuity::G2] {
        for (which, over, share) in [
            ((20.0, 40.0, 1.0, 90.0), true, 0.055_451),
            // This one only at G2, where its net doubles back.
            ((20.0, 26.0, 0.3, 120.0), order == Continuity::G2, 0.060_349),
            ((12.0, 15.6, 0.6, 90.0), false, 0.182_027),
            ((20.0, 40.0, 10.0, 90.0), false, 0.485_513),
            ((20.0, 20.0, 5.0, 90.0), false, 1.0),
        ] {
            let (wall, leave, sheet) = below_an_arc_wall(which, From::Points, order);
            assert_eq!(blend_folds(&sheet).unwrap(), over, "{which:?} at {order:?}");
            let kept = share_in_face(&wall, leave);
            assert!((kept - share).abs() < 1e-6, "{which:?}: {kept}");
        }
    }
}

/// Left straight on, from the middle of the points of its edge, a blend from a round wall to a wider
/// arc a little lower folds at its middle or bends too tightly there for a wall of 0.05. Left from
/// the middle of the edge itself, which lies further out, it is steeper and does neither.
#[test]
fn a_wide_shallow_blend_left_from_the_middle_of_its_edge_bends_less() {
    for (which, order) in [
        ((20.0, 36.0, 0.8, 170.0), Continuity::G2),
        ((20.0, 36.0, 0.4, 190.0), Continuity::G2),
        ((20.0, 34.0, 0.6, 175.0), Continuity::G2),
        ((20.0, 34.0, 2.4, 150.0), Continuity::G1),
    ] {
        let sheet = |from| below_an_arc_wall(which, from, order).2;
        let (straight, steeper) = (sheet(From::Points), sheet(From::Edge));
        let least = |sheet| blend_least_radius(sheet).unwrap().unwrap();
        assert!(
            blend_folds(&straight).unwrap() || least(&straight) < 0.05,
            "{which:?}: {}",
            least(&straight)
        );
        assert!(
            !blend_folds(&steeper).unwrap() && least(&steeper) > 0.1,
            "{which:?}: {}",
            least(&steeper)
        );
    }
    // Below a round wall to the same arc the blend is the next part of the wall: radius 20. The
    // curve through its 41 stations bends more tightly than the arc by less than the square of the
    // angle between two of them, as a share: a quarter of that with twice the stations.
    let on = below_an_arc_wall((20.0, 20.0, 5.0, 90.0), From::Points, Continuity::G2).2;
    let radius = blend_least_radius(&on).unwrap().unwrap();
    let step = std::f64::consts::FRAC_PI_2 / 40.0;
    assert!((1.0 - radius / 20.0).abs() < step * step, "{radius}");
}
