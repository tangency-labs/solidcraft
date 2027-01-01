//! Fill on one strong case per layout family: a round hole in a plate (the
//! O-grid), a teardrop (the corner ring, refused), a lens, a triangle (a fan of 3), a square (one
//! chart), a pentagon (a fan of 5), an L-shaped hole (a reflex split point), and a slit,
//! refused. Most rims are the top of an uncapped prism whose profile lies at z = 0, extruded down:
//! the walls are the neighbours, the rim's plane z = 0 a coordinate plane, so the start is planar
//! exactly where the rim's record is. Each case checks the layout's structure
//! against the layouts derived by hand, the cage's star points, that every kink's first inner point
//! is `e + λ b` with `λ`
//! the mean arc length per knot unit, that the start minimises its energy (no free point
//! moves it lower), and, through `attached_sheet_ordered` at G0, that the cage's sides run along
//! the rim (every seam's gap at rounding).
//!
//! The result rides on the same cases, one per path: the round hole
//! filled beside its rim (Join off) and refused joined (the lid bounds no space with the
//! plate); the triangle joined onto its tube (the rim split at the fill's breaks, left open below)
//! and the tube then closed by filling its bottom rim (a solid, its volume derived); a lid joined
//! onto a solid's pocket rim (the pocket filled, the volume and history derived).
//!
//! Holes: a pocket round an island, round and hexagonal (the
//! ring), and a round pocket round four islands (two pieces), each joined into a
//! closed solid of the whole box's volume; and loops picked together read as a rim with holes only
//! where the kernel's nesting shows it (two holes far apart and a tube's two rims
//! refused, a saddle rim with a hole read as one).

// Every test runs under the app's fix set on its own thread (`test_corpus::rig_fixes`, SolidCraft's
// preset, as the app's kernel runs): what the app runs is what is tested, and a test that sets
// the process's fixes cannot change these.
//
// Test oracles: closed forms and measures of the result, not ops geometry.
#![allow(clippy::disallowed_methods)]

use super::*;
use crate::body::{make_box, make_cone, make_cylinder};
use crate::boolean::{boolean, BooleanOp};
use crate::eval_curve::ExactCurve;
use crate::history::{Change, FaceOrigin, History};
use crate::sweep::{extrude, Curve as Profile, DraftCorner};
use crate::tspline_attach::TightCorners;
use crate::tspline_sheet::sheet_record;
use solidcore::math::{det, Vec3};
use solidcore::nurbs::math::CPoint;
use solidcore::nurbs::srf_attach::strip::surface_from_nurbs;
use solidcore::query::sheet_bend::least_radius;
use solidcore_nurbs::layout::{quad_layout, Family, Point};
use solidcore_nurbs::tspline::attach::Side;
use solidcore_nurbs::tspline::start::Role;
use solidcore_nurbs::tspline::RowCut;
use solidcore_record::brep::{Curve, Edge, Loop};
use std::collections::BTreeSet;
use std::f64::consts::PI;

/// The uncapped prism of `profile` (at z = 0) 10 deep below it, and its rim at z = 0 as a closed
/// chain from its lowest edge (the rim [`rim_loops`] gives). The rim's edges are those whose
/// vertices lie above the prism's middle, z = −5: its top and bottom vertices lie at 0 and −10 to the kernel's
/// rounding, which may leave a top vertex a rounding off z = 0 (an arc's end under the app's
/// fixes), so no vertex is picked by an exact height.
fn rim_of(profile: &[Profile]) -> (Body, Vec<(usize, bool)>) {
    let body = extrude(
        profile,
        [0.0, 0.0, -1.0],
        10.0,
        0.0,
        DraftCorner::Round,
        false,
    )
    .unwrap();
    let rec = body.to_record().unwrap().0;
    let top = |v: u32| rec.vertices[v as usize].point[2] > -5.0;
    let on_top: Vec<usize> = (0..rec.edges.len())
        .filter(|&e| rec.edges[e].vertices.iter().all(|&v| top(v)))
        .collect();
    let chain = rim_loops(&rec, &on_top).unwrap().rim;
    (body, chain)
}

/// The closed polygon through `points` (at z = 0) as lines.
fn polygon(points: &[[f64; 2]]) -> Vec<Profile> {
    polygon_at(points, 0.0)
}

/// The closed polygon through `points` at height `z` as lines.
fn polygon_at(points: &[[f64; 2]], z: f64) -> Vec<Profile> {
    let k = points.len();
    (0..k)
        .map(|i| {
            let [x0, y0] = points[i];
            let [x1, y1] = points[(i + 1) % k];
            Profile::Line {
                start: [x0, y0, z],
                end: [x1, y1, z],
            }
        })
        .collect()
}

/// The circle about `centre` at height `z` of radius `r` as two half circles from the angle
/// `from`: its two vertices at `from` and `from + π`.
fn circle(centre: [f64; 2], z: f64, r: f64, from: f64) -> Vec<Profile> {
    [from, from + PI]
        .map(|a| Profile::Arc {
            center: [centre[0], centre[1], z],
            axis: [0.0, 0.0, 1.0],
            reference: [1.0, 0.0, 0.0],
            radius: r,
            start: a,
            end: a + PI,
        })
        .to_vec()
}

/// The solid prism of `profile` (at its height) `depth` deep below it, capped.
fn prism(profile: &[Profile], depth: f64) -> Body {
    extrude(
        profile,
        [0.0, 0.0, -1.0],
        depth,
        0.0,
        DraftCorner::Round,
        true,
    )
    .unwrap()
}

/// The edges of `rec` whose two vertices both pass `keep`.
fn edges_where(rec: &Brep, keep: impl Fn([f64; 3]) -> bool) -> Vec<usize> {
    (0..rec.edges.len())
        .filter(|&e| {
            rec.edges[e]
                .vertices
                .iter()
                .all(|&v| keep(rec.vertices[v as usize].point))
        })
        .collect()
}

/// An arc about `centre` (at z = 0) of radius `r` from angle `a` to `b`, anticlockwise.
fn arc(centre: [f64; 2], r: f64, a: f64, b: f64) -> Profile {
    Profile::Arc {
        center: [centre[0], centre[1], 0.0],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: r,
        start: a,
        end: b,
    }
}

fn rim<'a>(body: &'a Body, chain: &[(usize, bool)]) -> FillRim<'a> {
    FillRim {
        body,
        chain: chain.to_vec(),
        holes: Vec::new(),
        order: 0,
        orders: Vec::new(),
        pins: Vec::new(),
        marks: Vec::new(),
        classes: Vec::new(),
        spans: 2,
        degree: 3,
    }
}

/// The largest height off z = 0 of the rim's record: its edges' control points (a rational
/// curve's projected), a circle's frame. A curve lies in the hull of its control points, positive
/// weights, so the rim's points at the stations are no higher.
fn rim_height(s: &FillStart) -> f64 {
    let mut h = 0.0f64;
    for side in &s.sides {
        for &(e, _) in &side.chain {
            let edge = &s.record.edges[e];
            match edge.parameters() {
                Curve::Spline { points, .. } => {
                    for p in points {
                        h = h.max(p[2].abs());
                    }
                }
                Curve::RationalSpline { homogeneous, .. } => {
                    for p in homogeneous {
                        h = h.max((p[2] / p[3]).abs());
                    }
                }
                Curve::Line { start, end } => h = h.max(start[2].abs()).max(end[2].abs()),
                Curve::Circle { frame, radius } => {
                    h = h.max(
                        frame.origin[2].abs()
                            + radius * (frame.x_axis[2].abs() + frame.y_axis[2].abs()),
                    );
                }
                _ => {}
            }
        }
    }
    h
}

/// `cage` with its points at `points` (weights 1), its T-mesh, frames or charts kept.
fn with_points(cage: &TSpline, points: &[solidcore_record::Vec3]) -> TSpline {
    let ctrl = points
        .iter()
        .map(|&v| solidcore_nurbs::spline::HPoint::weighted(v, 1.0))
        .collect();
    if cage.chart_count() == 1 {
        TSpline::with_frames(cage.mesh().clone(), cage.degree(), cage.frames(), ctrl)
    } else {
        TSpline::from_charts(cage.degree(), &cage.chart_defs(), cage.joins(), ctrl)
    }
    .unwrap()
}

/// The start's promises (module notes of the test file): planar (below), every kink's first inner
/// point `e + λ b` with `|b| = 1` in the plane, and no free point able to lower the energy, or a start
/// opened where that one folds. Returns the kinks' λ.
///
/// **Planar.** Every step of the start keeps z = 0 exactly when its data has it: the G0 fit and
/// the start's solve work coordinate by coordinate (λ fixed), the bisectors lie in the plane of
/// tangents and vector area that have z = 0 exactly, and the initial cage is a bilinear map of
/// points with z = 0. So a rim whose record lies exactly in z = 0 gives z = 0.0 exactly, which is
/// asserted. A rim whose record carries a height of its own (a circle whose control points are
/// rounded where its quarter arcs are built) passes it on through the start's solve, whose gain
/// is not derived, so no bound is asserted there: the seams' gaps (`assert_attaches`) check that
/// sheet against its rim.
fn assert_start(s: &FillStart) -> Vec<f64> {
    let cage = &s.cage;
    let points = cage.points();
    let rim = rim_height(s);
    if rim == 0.0 {
        let high = points.iter().fold(0.0f64, |h, p| h.max(p.z.abs()));
        assert_eq!(high, 0.0, "the start stands off the rim's plane");
    }
    let mut lambdas = Vec::new();
    for k in &s.plan.kinks {
        let col = cage
            .side_columns(k.chart, k.side)
            .unwrap()
            .into_iter()
            .find(|c| c.along == k.along)
            .unwrap();
        let step = points[col.inner] - points[col.edge];
        let len = (step.x * step.x + step.y * step.y).sqrt();
        assert!(
            (len - k.lambda).abs() <= 1e-12 * k.lambda.max(1.0),
            "kink at {:?}: the inner point is {len} from the edge, λ is {}",
            k.at,
            k.lambda
        );
        lambdas.push(k.lambda);
    }
    // a start that was opened is no longer the energy's least, and has no fold instead: only where
    // the solved one folds, itself or in the sheet it makes
    let solved = cage.start_solve(&s.roles).unwrap();
    let folds = |cage: &TSpline| {
        cage.folds_flat(1e-6).unwrap()
            || side_sheet(cage, &s.record, &s.sides, Told::Fill)
                .is_ok_and(|sheet| sheet.turned_over.is_some())
    };
    let moved = |(a, b): (&PlainVec3, &PlainVec3)| (a.x - b.x).hypot(a.y - b.y) > 1e-6;
    if points.iter().zip(&solved.points()).any(moved) {
        assert!(folds(&solved), "a start without folds was moved");
        assert!(!cage.folds_flat(1e-6).unwrap(), "opened and still folded");
        return lambdas;
    }
    // the energy is a minimum: E is quadratic, so it may not drop under ±δ on any free point
    let e0 = cage.start_energy();
    let free: Vec<usize> = (0..points.len())
        .filter(|&p| s.roles[p] == Role::Free)
        .collect();
    assert!(!free.is_empty());
    for &p in free.iter().step_by(free.len().div_ceil(6).max(1)) {
        for d in [-1e-3, 1e-3] {
            let mut moved = points.clone();
            moved[p].x += d;
            for (q, r) in s.roles.iter().enumerate() {
                if let Role::Follows { coef, of, .. } = r {
                    if *of == p {
                        moved[q].x += coef * d;
                    }
                }
            }
            let other = with_points(cage, &moved);
            assert!(
                other.start_energy() >= e0 - 1e-12 * e0.max(1.0),
                "moving free point {p} by {d} lowers the energy from {e0} to {}",
                other.start_energy()
            );
        }
    }
    lambdas
}

/// The sheet attached at G0 on the start: every side meets the rim at rounding.
fn assert_attaches(f: &Filled) {
    for seam in &f.sheet.seams {
        assert!(seam.exact, "{seam:?}");
        assert!(seam.gap < 1e-9, "the side runs off the rim by {}", seam.gap);
    }
}

fn valences(s: &FillStart) -> Vec<usize> {
    let mut v: Vec<usize> = s.cage.star_points().iter().map(|p| p.valence).collect();
    v.sort_unstable();
    v
}

/// One corner: a teardrop, two lines from a 60° corner tangent to a circle of radius 10, lays out
/// as the corner ring: six charts, X of valence 4, Y, Z, W of 3, one run from the corner round to
/// it, the spans raised to 3. Its charts turn round the centre (the turns of the joins round it add
/// up to the 3 × 90° that its three valence-3 points leave, not a whole turn), which the atlas does
/// not build yet: the fill is refused once it is laid out, with the tip (add a split
/// point, or make a second corner), and the plan refuses it too, when it counts the cage's points.
#[test]
fn a_teardrop_lays_out_as_a_corner_ring_which_the_atlas_refuses() {
    crate::test_corpus::rig_fixes();
    let corner = [0.0, -20.0];
    let (s30, c30) = det::sin_cos(PI / 6.0);
    let t1 = [10.0 * c30, -10.0 * s30];
    let t2 = [-10.0 * c30, -10.0 * s30];
    let profile = vec![
        Profile::Line {
            start: [corner[0], corner[1], 0.0],
            end: [t1[0], t1[1], 0.0],
        },
        arc([0.0, 0.0], 10.0, -PI / 6.0, 7.0 * PI / 6.0),
        Profile::Line {
            start: [t2[0], t2[1], 0.0],
            end: [corner[0], corner[1], 0.0],
        },
    ];
    let (body, chain) = rim_of(&profile);
    let refused = fill_start(&rim(&body, &chain)).unwrap_err();
    assert!(
        matches!(&refused, Error::Declined { words, .. } if words.contains("turn")
            && words.contains("not yet built")
            && words.contains("add a split point on the rim, or make a second corner")),
        "{refused:?}"
    );
    // the layout and the plan, which come before the atlas: the teardrop's numbers (one corner of
    // 60°, two smooth joints; the arc of 240° between the two lines of 10√3)
    let line = 10.0 * 3f64.sqrt();
    let vertices = [
        (Class::Corner, 60.0, line),
        (Class::Straight, 180.0, 10.0 * 4.0 * PI / 3.0),
        (Class::Straight, 180.0, line),
    ]
    .map(|(class, turn, length)| LoopVertex {
        class,
        turn,
        length,
    });
    let layout = quad_layout(&vertices, 8, &mut |_| Ok(Lands::Inside)).unwrap();
    assert_eq!(layout.family, Family::CornerRing);
    let mut inner = layout.inner.clone();
    inner.sort_unstable();
    assert_eq!(inner, [3, 3, 3, 4]);
    assert_eq!(layout.runs.len(), 1);
    // the plan counts the cage's points on its charts and joins, which is where the atlas
    // refuses the ring whose charts turn
    let refused = fill_plan(layout, 2, 3).unwrap_err();
    assert!(
        matches!(&refused, SplineError::Unsupported(m) if m.contains("turn") && m.contains("not yet built")),
        "{refused:?}"
    );
}

/// Two corners: a lens of two arcs of radius 10 about (∓6, 0), meeting at (0, ±8) at 106°: four
/// charts, two star points of valence 3, two runs each split at thirds.
#[test]
fn a_lens_fills_with_two_star_points() {
    crate::test_corpus::rig_fixes();
    let a = det::atan2(8.0, 6.0);
    let (body, chain) = rim_of(&[
        arc([-6.0, 0.0], 10.0, -a, a),
        arc([6.0, 0.0], 10.0, PI - a, PI + a),
    ]);
    let f = filled_sheet(&rim(&body, &chain)).unwrap();
    let s = &f.start;
    assert_eq!(s.layout().family, Family::Lens);
    assert_eq!(s.layout().regions.len(), 4);
    assert_eq!(valences(s), [3, 3]);
    assert_eq!(s.sides.len(), 2);
    assert_eq!(assert_start(s).len(), 4);
    assert_attaches(&f);
}

/// c = 4: a square of side 20 is one chart with no star point and no kink.
#[test]
fn a_square_fills_as_one_chart() {
    crate::test_corpus::rig_fixes();
    let (body, chain) = rim_of(&polygon(&[
        [0.0, 0.0],
        [20.0, 0.0],
        [20.0, 20.0],
        [0.0, 20.0],
    ]));
    let f = filled_sheet(&rim(&body, &chain)).unwrap();
    let s = &f.start;
    assert_eq!(s.layout().family, Family::OneChart);
    assert_eq!(s.cage.chart_count(), 1);
    assert_eq!(s.sides.len(), 4);
    assert!(assert_start(s).is_empty());
    assert_attaches(&f);
}

/// Five corners: a regular pentagon is a fan of five round a star point of valence 5 (the layout
/// numbers its charts as `polygon_cage`). Laid out again with a twelve-pointed star (twelve sharp
/// corners and twelve reflex points between) it is cut in two pieces of 8 corners, each a fan
/// (the cut above 8), its seam's middle a regular point.
#[test]
fn a_pentagon_fills_as_a_fan_of_five_and_a_star_is_cut() {
    crate::test_corpus::rig_fixes();
    let corners: Vec<[f64; 2]> = (0..5)
        .map(|k| {
            let (s, c) = det::sin_cos(2.0 * PI * f64::from(k) / 5.0);
            [-10.0 * s, 10.0 * c]
        })
        .collect();
    let (body, chain) = rim_of(&polygon(&corners));
    let f = filled_sheet(&rim(&body, &chain)).unwrap();
    let s = &f.start;
    assert_eq!(s.layout().family, Family::Fan(5));
    assert_eq!(valences(s), [5]);
    assert_eq!(assert_start(s).len(), 5);
    assert_attaches(&f);
    // the twelve-pointed star, laid out alone
    let star: Vec<LoopVertex> = (0..24)
        .map(|k| LoopVertex {
            class: if k % 2 == 0 {
                Class::Corner
            } else {
                Class::Straight
            },
            turn: if k % 2 == 0 { 60.0 } else { 270.0 },
            length: 1.0,
        })
        .collect();
    let cut = quad_layout(&star, 8, &mut |_| Ok(Lands::Inside)).unwrap();
    assert_eq!(cut.family, Family::Cut(2));
    let mut inner = cut.inner.clone();
    inner.sort_unstable();
    assert_eq!(inner, [4, 8, 8]);
    assert!(cut.splits.iter().filter(|p| p.vertex.is_some()).count() >= 12);
    assert!(cut.regions.iter().all(|q| q
        .iter()
        .all(|p| !matches!(p, Point::Corner(v) if v % 2 == 1))));
}

/// A reflex vertex: an L-shaped hole has five corners and one reflex vertex, which is its side's
/// split
/// point: a fan of five. There the bisector is (−1, −1)/√2 into the hole, the region corners
/// 135° each, and λ the arc length per knot unit beside it, 10 over 2 spans.
#[test]
fn an_l_shaped_hole_splits_at_its_reflex_vertex() {
    crate::test_corpus::rig_fixes();
    let (body, chain) = rim_of(&polygon(&[
        [0.0, 0.0],
        [20.0, 0.0],
        [20.0, 10.0],
        [10.0, 10.0],
        [10.0, 20.0],
        [0.0, 20.0],
    ]));
    let f = filled_sheet(&rim(&body, &chain)).unwrap();
    let s = &f.start;
    assert_eq!(s.layout().family, Family::Fan(5));
    assert_eq!(valences(s), [5]);
    let reflex = s
        .plan
        .kinks
        .iter()
        .find(|k| k.vertex.is_some())
        .expect("the reflex vertex is a kink on its vertex");
    assert!((reflex.lambda - 5.0).abs() < 1e-9, "λ {}", reflex.lambda);
    let cage = &s.cage;
    let col = cage
        .side_columns(reflex.chart, reflex.side)
        .unwrap()
        .into_iter()
        .find(|c| c.along == reflex.along)
        .unwrap();
    let points = cage.points();
    let d = points[col.inner] - points[col.edge];
    // into the hole: the rim reaches (10, 10) along −x from (20, 10) and leaves along +y to
    // (10, 20) (or the other way round), and the square the L lacks, x, y > 10, is outside the
    // hole; the interior angle of 270° is bisected by (−1, −1)/√2 (an L corner's, its
    // `t₋ = x`, `t₊ = −y`, is the same corner turned half round: there `(1, 1)/√2`)
    let r = -(0.5f64.sqrt());
    assert!(
        (d.x / reflex.lambda - r).abs() < 1e-12 && (d.y / reflex.lambda - r).abs() < 1e-12,
        "the bisector at the reflex vertex: {d:?}"
    );
    assert_start(s);
    assert_attaches(&f);
}

/// A slit: a notch at 359.5° (a wall poking into the hole, its two sides 0.5° apart) is a slit,
/// refused naming its tip.
#[test]
fn a_slit_is_refused_naming_its_tip() {
    crate::test_corpus::rig_fixes();
    let (body, chain) = rim_of(&polygon(&[
        [0.0, 0.0],
        [10.0, 0.0],
        [10.0, 10.0],
        [5.04, 10.0],
        [5.0, 1.0],
        [4.96, 10.0],
        [0.0, 10.0],
    ]));
    let refused = fill_start(&rim(&body, &chain)).unwrap_err();
    assert!(
        matches!(&refused, Error::Declined { words, .. } if words.contains("slit") && words.contains("[5.0, 1.0, 0.0]")),
        "{refused:?}"
    );
}

/// The vertices a record face's loops reach.
fn face_vertices(rec: &Brep, f: usize) -> Vec<u32> {
    rec.faces[f]
        .loops
        .iter()
        .flat_map(|l| match l {
            Loop::Edges { edges } => edges
                .iter()
                .flat_map(|u| rec.edges[u.edge as usize].vertices)
                .collect::<Vec<_>>(),
            Loop::Vertex { vertex } => vec![*vertex],
        })
        .collect()
}

/// A joined fill's face history: every face of the target kept, each the one face of one target
/// face (`kept` of them, all of them once), and `generated` faces made by the fill, from nothing.
fn assert_faces(history: &History, kept: usize, generated: usize) {
    let mut from = BTreeSet::new();
    let mut made = 0;
    for f in &history.faces {
        match f.change {
            Change::Generated => {
                assert!(f.origins.is_empty(), "{f:?}");
                made += 1;
            }
            Change::Kept => {
                let [FaceOrigin::Face(i)] = f.origins[..] else {
                    panic!("{f:?}")
                };
                assert!(from.insert(i), "face {i} kept twice");
            }
            other => panic!("{other:?}: {f:?}"),
        }
    }
    assert_eq!(made, generated);
    assert_eq!(from, (0..kept).collect::<BTreeSet<_>>());
}

/// The open edges of a fill's sheet record: its boundary.
fn sheet_boundary(made: &FillBody, tolerance: f64) -> usize {
    sheet_record(&made.filled.sheet.faces, tolerance)
        .unwrap()
        .edges
        .iter()
        .filter(|e| e.uses.len() == 1)
        .count()
}

/// A lid joined onto a solid's pocket rim fills the pocket. A box 40 × 40 × 20 with
/// a square pocket 20 × 20 × 10 deep from its top (z = 20), volume 32000 − 4000 = 28000; its rim
/// filled at G0 with Join on. The rim is planar at z = 20 exactly, so the lid is too, and the
/// pocket becomes material: a valid closed solid of the whole box's volume, 40 · 40 · 20 = 32000.
/// History: the box's six outer faces kept, the pocket's four walls and floor gone (inside
/// the material), the fill's faces generated; every rim piece glued to a fill edge and from its
/// rim edge, the fill's boundary edges and the rim pieces one to one.
///
/// At Tangent (G1, the app's default) the same lid is a closed solid of the same volume: each rim
/// edge's neighbour is the top face (its continuation, horizontal, is nearest the flat start's free
/// row; the walls' runs down), so the lid continues the plane z = 20 tangentially and stays in it:
/// every control point of its faces at z = 20 to rounding (a surface lies in the hull of its
/// control points, positive weights).
///
/// Shaped and edited: at 4 spans, one free point of the start lifted 1 mm and the
/// cage filled on with Join ([`fill_on`]) gives a closed solid whose volume is larger than the
/// box's (the lid's basis functions are not negative, so lifting a point moves no part of the lid
/// down and the part over that point up). Then a square in the cage's middle split and the sides'
/// attach rule applied (as the app does), the start solved on that cage ([`fill_start_on`]): one
/// finite start point per cage point, and `start + (absolute − start)` gives each absolute point
/// back within the two roundings of that sum: with `d = fl(x − s)`, `fl(s + d) − x` is at most
/// `u|x − s| + u(|x| + u|x − s|) ≤ 2u(|x − s| + |x|)`, `u` the unit roundoff. Shaped and edited
/// at G0 and at G1, every side Spread at both: the sheet is built from the cage saved, whose grid
/// is the cage given's.
#[test]
fn a_lid_on_a_pocket_rim_fills_the_pocket_solid() {
    crate::test_corpus::rig_fixes();
    let block = make_box([0.0; 3], [40.0, 40.0, 20.0]).unwrap();
    let tool = make_box([10.0, 10.0, 10.0], [20.0, 20.0, 20.0]).unwrap();
    let body = boolean(block, tool, BooleanOp::Subtract).unwrap().unwrap();
    let before = body.volume(1e-9).unwrap();
    assert!(
        (before - 28000.0).abs() <= 1e-6 * 28000.0,
        "the pocketed box: {before}"
    );
    let rec = body.to_record().unwrap().0;
    let within = |v: u32, z: [f64; 2]| {
        let p = rec.vertices[v as usize].point;
        let inside = |x: f64, [lo, hi]: [f64; 2]| x >= lo - 1e-9 && x <= hi + 1e-9;
        inside(p[0], [10.0, 30.0]) && inside(p[1], [10.0, 30.0]) && inside(p[2], z)
    };
    let picked: Vec<usize> = (0..rec.edges.len())
        .filter(|&e| {
            rec.edges[e]
                .vertices
                .iter()
                .all(|&v| within(v, [20.0, 20.0]))
        })
        .collect();
    assert_eq!(picked.len(), 4, "the pocket's rim");
    let chain = rim_loops(&rec, &picked).unwrap().rim;
    let made = fill(&rim(&body, &chain), true).unwrap();
    assert!(made.join && made.closed);
    made.body.check_solid().unwrap();
    let after = made.body.volume(1e-9).unwrap();
    assert!(
        (after - 32000.0).abs() <= 1e-6 * 32000.0,
        "the filled box: {after}"
    );
    // the faces: the outer six kept, the fill's generated, the pocket's gone
    let pocket: BTreeSet<usize> = (0..rec.faces.len())
        .filter(|&f| {
            face_vertices(&rec, f)
                .iter()
                .all(|&v| within(v, [10.0, 20.0]))
        })
        .collect();
    assert_eq!(pocket.len(), 5, "four walls and a floor");
    let faces = &made.history.faces;
    let generated = faces
        .iter()
        .filter(|f| f.change == Change::Generated)
        .count();
    assert_eq!(generated, made.filled.sheet.faces.len());
    let mut kept = BTreeSet::new();
    for f in faces.iter().filter(|f| f.change != Change::Generated) {
        assert_eq!(f.change, Change::Kept, "{f:?}");
        assert_eq!(f.origins.len(), 1, "{f:?}");
        let FaceOrigin::Face(i) = f.origins[0] else {
            panic!("{f:?}")
        };
        assert!(kept.insert(i), "face {i} kept twice");
    }
    let outer: BTreeSet<usize> = (0..rec.faces.len())
        .filter(|f| !pocket.contains(f))
        .collect();
    assert_eq!(kept, outer);
    // the edges: every rim piece glued, from its rim edge, one per boundary edge of the fill
    let tolerance = body.tolerance().unwrap();
    assert_eq!(made.glued.len(), sheet_boundary(&made, tolerance));
    let glued: BTreeSet<usize> = made.glued.iter().map(|g| g.target).collect();
    assert_eq!(glued, picked.iter().copied().collect());
    for g in &made.glued {
        assert_eq!(made.history.edges[g.edge], [g.target], "{g:?}");
    }
    for (e, list) in &made.pieces {
        assert!(picked.contains(e) && list.len() >= 2, "{e}: {list:?}");
    }
    // Tangent (G1), the app's default: each rim edge's neighbour is the top face, so the lid
    // continues that plane and stays flat
    let tangent = FillRim {
        order: 1,
        ..rim(&body, &chain)
    };
    let smooth = fill(&tangent, true).unwrap();
    assert!(smooth.closed);
    smooth.body.check_solid().unwrap();
    for f in &smooth.filled.sheet.faces {
        for h in f.surface.homogeneous() {
            let z = h.z / h.w;
            assert!(
                (z - 20.0).abs() < 1e-9,
                "a G1 lid's control point at z = {z}"
            );
        }
    }
    let flat = smooth.body.volume(1e-9).unwrap();
    assert!(
        (flat - 32000.0).abs() <= 1e-6 * 32000.0,
        "the G1 lid's box: {flat}"
    );
    // shaped: a free point lifted, filled on with Join, at G0 and at G1, each side Spread
    for order in [0, 1] {
        let shaped = FillRim {
            spans: 4,
            order,
            ..rim(&body, &chain)
        };
        let plain = filled_sheet(&shaped).unwrap();
        let free = plain
            .start
            .roles
            .iter()
            .position(|r| *r == Role::Free)
            .unwrap();
        let mut points = plain.cage.points();
        points[free].z += 1.0;
        let lifted = with_points(&plain.cage, &points);
        let bumped = fill_on(&shaped, true, Some(&lifted)).unwrap();
        assert!(bumped.closed);
        bumped.body.check_solid().unwrap();
        let sheet = &bumped.filled.sheet;
        assert!(
            sheet.seams.iter().all(|s| s.band.is_none()),
            "G{order}: a fill's sides are Spread"
        );
        assert_eq!(
            sheet.cage.points().len(),
            lifted.points().len(),
            "G{order}: the cage saved is the one given"
        );
        assert_eq!(
            sheet.banded, sheet.cage,
            "G{order}: the sheet is built from the cage saved"
        );
        let bulged = bumped.body.volume(1e-9).unwrap();
        assert!(
            bulged > 32000.0 * (1.0 + 1e-6),
            "the lifted lid holds {bulged}, the box 32000"
        );
        // edited: a middle square split, the attach rule applied, the start solved on it
        let split = lifted.split_squares(&[[1.5, 1.5]]).unwrap();
        let sides: Vec<(usize, Side, usize)> = plain
            .start
            .sides
            .iter()
            .map(|s| (s.chart, s.side, s.order))
            .collect();
        let (edited, _) = split.attach_rule_report(&sides).unwrap();
        assert!(
            edited.points().len() > lifted.points().len(),
            "the split added points"
        );
        let (start, roles) = fill_start_on(&shaped, &edited).unwrap();
        let (absolute, starts) = (edited.points(), start.points());
        assert_eq!(starts.len(), absolute.len());
        assert_eq!(roles.len(), absolute.len());
        let u = f64::EPSILON / 2.0;
        for (a, s) in absolute.iter().zip(&starts) {
            for (x, y) in [(a.x, s.x), (a.y, s.y), (a.z, s.z)] {
                assert!(y.is_finite(), "a start point {s:?}");
                let back = y + (x - y);
                assert!(
                    (back - x).abs() <= 2.0 * u * ((x - y).abs() + x.abs()),
                    "{y} + ({x} − {y}) = {back}"
                );
            }
        }
    }
}

/// A linear lid: the pocket rim of [`a_lid_on_a_pocket_rim_fills_the_pocket_solid`] filled on a
/// cage of degree 1 (touch only, G0) at every spans from 2 to 8. A linear cage's squares meet at
/// kinks across every knot line: from 4 spans on, the lid's middle face is more than one square
/// across, and its edges along the cage's lines bend in the plane at their knots. The rim is
/// planar at z = 20 exactly, so every control point of the lid is too (to rounding), and the
/// pocket becomes material: a closed solid valid but for those kinks (the join module notes,
/// step 6) of the whole box's volume, 40 · 40 · 20 = 32000.
#[test]
fn a_linear_lid_on_a_pocket_rim_fills_the_pocket_solid() {
    crate::test_corpus::rig_fixes();
    let block = make_box([0.0; 3], [40.0, 40.0, 20.0]).unwrap();
    let tool = make_box([10.0, 10.0, 10.0], [20.0, 20.0, 20.0]).unwrap();
    let body = boolean(block, tool, BooleanOp::Subtract).unwrap().unwrap();
    let rec = body.to_record().unwrap().0;
    let picked: Vec<usize> = (0..rec.edges.len())
        .filter(|&e| {
            rec.edges[e].vertices.iter().all(|&v| {
                let p = rec.vertices[v as usize].point;
                let inside = |x: f64| (10.0 - 1e-9..=30.0 + 1e-9).contains(&x);
                inside(p[0]) && inside(p[1]) && (p[2] - 20.0).abs() <= 1e-9
            })
        })
        .collect();
    assert_eq!(picked.len(), 4, "the pocket's rim");
    let chain = rim_loops(&rec, &picked).unwrap().rim;
    for spans in 2..=8 {
        let linear = FillRim {
            spans,
            degree: 1,
            ..rim(&body, &chain)
        };
        let made = fill(&linear, true).unwrap_or_else(|e| panic!("{spans} spans: {e}"));
        assert!(made.join && made.closed, "{spans} spans");
        assert_eq!(made.filled.cage.degree(), [1, 1]);
        for f in &made.filled.sheet.faces {
            for h in f.surface.homogeneous() {
                let z = h.z / h.w;
                assert!(
                    (z - 20.0).abs() < 1e-9,
                    "{spans} spans: a control point at z = {z}"
                );
            }
        }
        made.body
            .check_solid_allowing_kinks()
            .unwrap_or_else(|e| panic!("{spans} spans: {e}"));
        let after = made.body.volume(1e-9).unwrap();
        assert!(
            (after - 32000.0).abs() <= 1e-6 * 32000.0,
            "{spans} spans: the filled box {after}"
        );
    }
}

/// No corner, beside its rim and refused joined: a plate 40 × 40 × 5, its top at z = 0, with a
/// round hole of radius 10 drilled through it. The hole's top rim is an O-grid: five charts, four
/// star points of valence 3, one closed run. The 2 spans asked are raised to 3, the ring rule's
/// least for the O-grid (`atlas_layout` notes: a line one square in from the centre is read `n + 2`
/// lines apart across it, and a cubic's knots span 4). Each split point is at a quarter of the rim,
/// a smooth kink, its λ the mean speed of its way to the opening's middle (`atlas_layout`'s notes,
/// λ across the opening): the middle is the mean of the four split points,
/// the circle's centre, 10 from each, over the 1.5 regions × 3 spans of the column to it,
/// `10 / 4.5`. (Not the along speed, a quarter of the circumference over 3 spans,
/// `2π·10/12 = 5.24`: a cell more than twice as deep as the hole has room for across.)
///
/// Join off: a sheet of its own; the target is not changed (nor split); every face of the
/// sheet is generated, every edge new; its open edges lie on the rim: at eighths of each, the point
/// is on the circle of radius 10 at z = 0 to rounding, the strips' first row being the rim's own
/// record. Join on: the hole is open below, so the lid bounds no space with the plate
/// and the stitch glues nothing to the solid's edges: refused, naming the rim's edge, with the tip
/// to set Join off; the target is not changed.
#[test]
fn a_round_hole_fills_as_an_o_grid_beside_its_rim_and_is_refused_joined() {
    crate::test_corpus::rig_fixes();
    let plate = make_box([-20.0, -20.0, -5.0], [40.0, 40.0, 5.0]).unwrap();
    let drill = make_cylinder([0.0, 0.0, -10.0], 10.0, 20.0).unwrap();
    let body = boolean(plate, drill, BooleanOp::Subtract).unwrap().unwrap();
    let rec = body.to_record().unwrap().0;
    let on_rim = |v: u32| {
        let p = rec.vertices[v as usize].point;
        p[2].abs() < 1e-9 && ((p[0] * p[0] + p[1] * p[1]).sqrt() - 10.0).abs() < 1e-9
    };
    let picked: Vec<usize> = (0..rec.edges.len())
        .filter(|&e| rec.edges[e].vertices.iter().all(|&v| on_rim(v)))
        .collect();
    let chain = rim_loops(&rec, &picked).unwrap().rim;
    let made = fill(&rim(&body, &chain), false).unwrap();
    let s = &made.filled.start;
    assert_eq!(s.layout().family, Family::OGrid);
    assert_eq!(s.layout().regions.len(), 5);
    assert_eq!(valences(s), [3, 3, 3, 3]);
    assert_eq!(s.sides.len(), 1);
    assert_eq!(s.plan.spans, 3, "raised to the ring rule's least");
    let lambdas = assert_start(s);
    assert_eq!(lambdas.len(), 4);
    for l in lambdas {
        assert!((l - 10.0 / 4.5).abs() < 1e-6, "λ {l}");
    }
    assert!(!made.join && !made.closed);
    assert!(made.pieces.is_empty() && made.glued.is_empty());
    assert_eq!(
        body.to_record().unwrap().0,
        rec,
        "the target is not changed"
    );
    assert!(made
        .history
        .faces
        .iter()
        .all(|f| f.change == Change::Generated && f.origins.is_empty()));
    assert!(made.history.edges.iter().all(Vec::is_empty));
    assert_attaches(&made.filled);
    let sheet = made.body.to_record().unwrap().0;
    let open: Vec<&Edge> = sheet.edges.iter().filter(|e| e.uses.len() == 1).collect();
    assert!(!open.is_empty());
    for e in open {
        let c = ExactCurve::new(e.parameters()).unwrap();
        for k in 0..=8 {
            let (p, _) = c.at(e.interval, f64::from(k) / 8.0).unwrap();
            let r = (p.x * p.x + p.y * p.y).sqrt();
            assert!(
                (r - 10.0).abs() < 1e-9 && p.z.abs() < 1e-9,
                "the sheet's edge leaves the rim at {p:?}"
            );
        }
    }
    let refused = fill(&rim(&body, &chain), true).unwrap_err();
    assert!(
        matches!(&refused, Error::Declined { words, .. }
            if words.contains("could not be joined to the body") && words.contains("set Join off")),
        "{refused:?}"
    );
    assert_eq!(
        body.to_record().unwrap().0,
        rec,
        "a refused join does not change the target"
    );
}

/// A window cut in a curved face: `base` less `tool`, the face of `base` that holds the window's
/// rim (the first whose surface passes `is_base`) copied out as a sheet of its own (offset 0), and
/// the window's rim on it: the sheet's edges whose vertices pass
/// `keep`.
fn window_sheet(
    base: Body,
    tool: Body,
    is_base: &dyn Fn(&Surface) -> bool,
    keep: &dyn Fn([f64; 3]) -> bool,
) -> (Body, Vec<(usize, bool)>) {
    let cut = boolean(base, tool, BooleanOp::Subtract).unwrap().unwrap();
    let (rec, order) = cut.to_record().unwrap();
    let face = (0..rec.faces.len())
        .find(|&f| {
            is_base(&rec.faces[f].surface)
                && face_vertices(&rec, f)
                    .iter()
                    .any(|&v| keep(rec.vertices[v as usize].point))
        })
        .unwrap();
    let tolerance = cut.tolerance().unwrap();
    let (sheet, _) = crate::offset::offset_surface(&cut, &order, &[face], 0.0, tolerance).unwrap();
    let window = edges_where(&sheet.to_record().unwrap().0, keep);
    let chain = rim_loops(&sheet.to_record().unwrap().0, &window)
        .unwrap()
        .rim;
    (sheet, chain)
}

/// A round bar across x, from x = −40, 80 long, its profile `profile` in the plane x = −40.
fn bar_across_x(profile: &[Profile]) -> Body {
    extrude(
        profile,
        [1.0, 0.0, 0.0],
        80.0,
        0.0,
        DraftCorner::Round,
        true,
    )
    .unwrap()
}

/// An arc about `center` (axis x, angle 0 along z) of radius `r` from angle `a` to `b`.
fn arc_about_x(center: [f64; 3], r: f64, a: f64, b: f64) -> Profile {
    Profile::Arc {
        center,
        axis: [1.0, 0.0, 0.0],
        reference: [0.0, 0.0, 1.0],
        radius: r,
        start: a,
        end: b,
    }
}

/// A window for [`fills_of_windows_in_curved_faces_continue_the_faces`]: its name, its sheet and
/// rim, the face's radius, the window's sagitta, and the distance from the face's axis.
type Window = (
    &'static str,
    Body,
    Vec<(usize, bool)>,
    f64,
    f64,
    Box<dyn Fn([f64; 3]) -> f64>,
);

/// The `i`-th of 13 stations from `lo` to `hi`, its ends exactly `lo` and `hi` (a sampled face's
/// last station must not round past its domain).
fn at(lo: f64, hi: f64, i: i32) -> f64 {
    if i >= 12 {
        hi
    } else {
        lo + (hi - lo) * f64::from(i) / 12.0
    }
}

/// The windows of [`fills_of_windows_in_curved_faces_continue_the_faces`], each with its name,
/// sheet and rim, the face's radius, the window's sagitta and the distance from the face's axis.
fn curved_windows() -> Vec<Window> {
    let tube_side = |s: &Surface| matches!(s, Surface::Cylinder { frame, .. } if frame.x_axis[2].abs() < 1e-9 && frame.y_axis[2].abs() < 1e-9);
    let tube = || make_cylinder([0.0; 3], 25.0, 220.0).unwrap();
    let on_tube = |lo: f64, hi: f64| move |p: [f64; 3]| p[1] > 0.0 && p[2] > lo && p[2] < hi;
    let from_axis = |p: [f64; 3]| (p[0] * p[0] + p[1] * p[1]).sqrt();
    let round =
        bar_across_x(&[0.0, PI].map(|a| arc_about_x([-40.0, 30.0, 110.0], 25.0, a, a + PI)));
    let long = bar_across_x(&[
        arc_about_x([-40.0, 30.0, 160.0], 25.0, -PI / 2.0, PI / 2.0),
        Profile::Line {
            start: [-40.0, 5.0, 160.0],
            end: [-40.0, 5.0, 60.0],
        },
        arc_about_x([-40.0, 30.0, 60.0], 25.0, PI / 2.0, 1.5 * PI),
        Profile::Line {
            start: [-40.0, 55.0, 60.0],
            end: [-40.0, 55.0, 160.0],
        },
    ]);
    // the lens: cos a = ±0.6, sin a = ±0.8 at its tips (125 · 0.6 = 75 along z, 125 · 0.8 = 100)
    let tip = det::atan2(0.8, 0.6);
    let pointed = bar_across_x(&[
        arc_about_x([-40.0, 130.0, 110.0], 125.0, tip, PI - tip),
        arc_about_x([-40.0, -70.0, 110.0], 125.0, PI + tip, 2.0 * PI - tip),
    ]);
    let (rr, rt) = (40.0f64, 15.0f64);
    let d = [
        std::f64::consts::FRAC_1_SQRT_2,
        std::f64::consts::FRAC_1_SQRT_2,
        0.0,
    ];
    let torus_bar = extrude(
        &[0.0, PI].map(|a| Profile::Arc {
            center: [40.0 * d[0], 40.0 * d[1], 0.0],
            axis: d,
            reference: [0.0, 0.0, 1.0],
            radius: 10.0,
            start: a,
            end: a + PI,
        }),
        d,
        30.0,
        0.0,
        DraftCorner::Round,
        true,
    )
    .unwrap();
    let mut windows: Vec<Window> = Vec::new();
    for (name, bar, keep) in [
        ("round", round, on_tube(60.0, 160.0)),
        ("long", long, on_tube(20.0, 200.0)),
        ("pointed", pointed, on_tube(20.0, 200.0)),
    ] {
        let (sheet, chain) = window_sheet(tube(), bar, &tube_side, &keep);
        windows.push((name, sheet, chain, 25.0, 20.0, Box::new(from_axis)));
    }
    let (sheet, chain) = window_sheet(
        crate::body::make_sphere([0.0; 3], rr).unwrap(),
        make_cylinder([0.0; 3], 20.0, 60.0).unwrap(),
        &|s: &Surface| matches!(s, Surface::Sphere { .. }),
        &|p: [f64; 3]| p[2] > 30.0,
    );
    let cap = rr - (rr * rr - 20.0 * 20.0).sqrt();
    windows.push((
        "cap",
        sheet,
        chain,
        rr,
        cap,
        Box::new(|p: [f64; 3]| (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt()),
    ));
    let (sheet, chain) = window_sheet(
        crate::body::make_torus([0.0; 3], rr, rt).unwrap(),
        torus_bar,
        &|s: &Surface| matches!(s, Surface::Torus { .. }),
        &|p: [f64; 3]| {
            (p[0] + p[1]) * std::f64::consts::FRAC_1_SQRT_2 > 45.0 && p[2].abs() < rt - 0.1
        },
    );
    windows.push((
        "torus",
        sheet,
        chain,
        rt,
        rt - (rt * rt - 10.0 * 10.0).sqrt(),
        Box::new(move |p: [f64; 3]| {
            let rho = (p[0] * p[0] + p[1] * p[1]).sqrt() - rr;
            (rho * rho + p[2] * p[2]).sqrt()
        }),
    ));
    windows
}

/// The square of side 20's tube, its top rim filled at G1 with 4 spans: one chart whose 3 × 3 middle
/// points are free, one of them beside a corner of the opening, whose hidden frame points follow it.
/// Every free point moved, the start is the unshaped fill's to the bit, so the offsets kept from it
/// put each free point back where it was moved to. Before, the start held those hidden points where
/// the shaped cage had them, and a move beside a corner shifted every other free point (by up to 2
/// here for a move of 1) at each build.
#[test]
fn a_start_reads_the_grid_and_not_the_shape() {
    crate::test_corpus::rig_fixes();
    let (sheet, chain) = rim_of(&polygon(&[
        [0.0, 0.0],
        [20.0, 0.0],
        [20.0, 20.0],
        [0.0, 20.0],
    ]));
    for order in [1, 2] {
        let r = FillRim {
            order,
            spans: 4,
            ..rim(&sheet, &chain)
        };
        let cage = fill(&r, true).unwrap().filled.sheet.cage;
        let (start, roles) = fill_start_on(&r, &cage).unwrap();
        let mut points = cage.points();
        let mut free = 0;
        for (k, p) in points.iter_mut().enumerate() {
            if roles[k] == Role::Free {
                p.z += 1.0;
                free += 1;
            }
        }
        assert_eq!(free, if order == 1 { 9 } else { 1 }, "G{order}");
        let shaped = fill_on(&r, true, Some(&with_points(&cage, &points)))
            .unwrap()
            .filled
            .sheet
            .cage;
        let (again, again_roles) = fill_start_on(&r, &shaped).unwrap();
        assert_eq!((again, again_roles), (start, roles), "G{order}");
    }
}

/// The fill of `chain`'s rim on `sheet` at order `from`, its cage `cage`, shaped (its middle free
/// point moved 1 along y) and then met at order `to` as the app changes it: the cage closed under
/// the new orders' rule, the start solved on it, each free point kept, filled on again. The cage
/// keeps the spans it was laid out with, though a new fill at `to` would take others (G1 at 4, G2
/// at 3): the rule adds no point and splits no star point's rings, each free
/// point is where it was to the bit (`fill_on` never moves one), and every seam meets the face
/// within the angle floor, its side Spread.
fn changes_order(
    name: &str,
    sheet: &Body,
    chain: &[(usize, bool)],
    from: usize,
    to: usize,
    cage: &TSpline,
) {
    let at = |order| FillRim {
        order,
        ..rim(sheet, chain)
    };
    let (start, roles) = fill_start_on(&at(from), cage).unwrap();
    let free: Vec<usize> = (0..roles.len())
        .filter(|&k| roles[k] == Role::Free)
        .collect();
    let mut points = cage.points();
    points[free[free.len() / 2]].y += 1.0;
    let shaped = with_points(cage, &points);
    let (again, _) = fill_start_on(&at(from), &shaped).unwrap();
    assert_eq!(
        again, start,
        "{name}: the start reads the grid, not the points"
    );
    let (ruled, report) = fill_ruled_on(&at(to), &shaped).unwrap();
    assert_eq!(ruled, shaped, "{name} G{from} to G{to}: the grid is kept");
    assert!(report.round_star.is_empty() && report.closed.is_empty());
    let made = fill_on(&at(to), true, Some(&ruled)).unwrap();
    let sheet = &made.filled.sheet;
    let kept = assert_free_as_attached(&at(to), &ruled, &sheet.locked);
    assert!(kept > 0, "{name} G{from} to G{to}: no free point");
    let (_, roles) = fill_start_on(&at(to), &ruled).unwrap();
    for ((a, b), role) in points.iter().zip(sheet.cage.points()).zip(&roles) {
        assert!(*role != Role::Free || *a == b, "{name}: {a:?} became {b:?}");
    }
    for seam in &sheet.seams {
        assert!(
            seam.angle <= solidcore::geom::tol::ANG_TOL_RAD && seam.band.is_none(),
            "{name} G{from} to G{to}: {}°, band {:?}",
            seam.angle.to_degrees(),
            seam.band
        );
    }
}

/// Windows in curved faces filled at G1 and at G2, each joined to its face copied out as a sheet.
/// Each rim is one smooth loop, so each fill is an O-grid, its
/// neighbour's field sampled or analytic. The windows:
/// - a cylinder of radius `R = 25` about z, cut by a round bar across it (radius 25 about y = 30,
///   z = 110; its seams off the cylinder, so the rim is one closed edge with one vertex);
/// - the same cylinder cut by a long bar: a stadium of half-circles of radius 25 about z = 60 and
///   z = 160 (a window 150 long);
/// - the same cylinder cut by a pointed bar: a lens of two arcs of radius 125 about y = 30 ± 100,
///   z = 110, its tips at z = 35 and 185 off the cylinder, so the window ends in narrow turns;
/// - a sphere of radius 40 cut by a cylinder of radius 20 about z: a cap;
/// - a torus of radii 40 and 15 cut on its outside by a bar of radius 10 along the bisector of x
///   and y.
///
/// **What is asserted.** Every seam's normals agree within the kernel's angle floor (`ANG_TOL_DEG`)
/// at every station. And the fill **continues the face**: no sampled point of it lies farther from
/// the face's axis (the sphere's centre, the torus's tube circle) than the face's own radius plus
/// a tenth of the window's sagitta, its depth below the face's top across it: `R − 5 = 20` for the
/// three cylinder windows (each bar reaches down to y = 5), `40 − √(40² − 20²) = 5.36` for the cap,
/// `15 − √(15² − 10²) = 3.82` for the torus. The sagitta is the scale of the window's shape: a
/// sheet that continues the face across it stays near the face's radius, while one that does not
/// stands out by a good part of it or more. A tenth leaves room for a fill that only approximates
/// the face (a T-spline cage, its interior from the start's energy, not the face's own surface).
/// Before the start took both into account, the G1 fills stood out by 0.59, 2.94, 1.61, 2.07 and
/// 0.67 of
/// their sagittas (round, long and pointed windows, cap, torus) and the G2 fills of the long and
/// pointed windows and the cap by 0.26, 0.41 and 0.34: the split points' first cells as deep across
/// as the rim's spans are long, and at G1 the start's rows straight along the face's tangent plane
/// (`atlas_layout`'s notes, λ across the opening; `start_pass_two`). With them each lies within
/// 0.05 of
/// its sagitta. The points are the faces' own at a 13 × 13 grid of each: a sample, so the farthest
/// point measured is at most the sheet's.
///
/// Before the sampled field's stations sat at their knots' Greville abscissae, the first window
/// at G1 met the cylinder at 13.2° (the field rang near the rim's one vertex).
///
/// **The grid and the reach**: the spans are 4 at G1 (`TANGENT_STAR_SPANS`) and the ring rule's 3
/// at G2, and every side is Spread at both orders (no band reported). Each fill is then shaped and
/// met at the other order ([`changes_order`]).
#[test]
fn fills_of_windows_in_curved_faces_continue_the_faces() {
    crate::test_corpus::rig_fixes();
    let windows = curved_windows();
    for (name, sheet, chain, radius, sagitta, from_face_axis) in &windows {
        for order in [1, 2] {
            let made = fill(
                &FillRim {
                    order,
                    ..rim(sheet, chain)
                },
                true,
            )
            .unwrap();
            assert!(made.join && !made.glued.is_empty(), "{name} G{order}");
            assert_eq!(made.filled.start.layout().family, Family::OGrid, "{name}");
            assert_eq!(
                made.filled.start.plan.spans,
                if order == 1 { 4 } else { 3 },
                "{name} G{order}: a Tangent fill's least beside star points, or the ring rule's"
            );
            for seam in &made.filled.sheet.seams {
                assert!(
                    seam.angle <= solidcore::geom::tol::ANG_TOL_RAD,
                    "{name} G{order}: the fill meets the face at {}°",
                    seam.angle.to_degrees()
                );
                assert!(seam.band.is_none(), "{name} G{order}: band {:?}", seam.band);
            }
            let told = (told_corners(&made.filled), made.filled.sheet.turned_over);
            assert_eq!(told, ((0, None), None), "{name} G{order}: nothing to tell");
            let mut farthest = 0.0f64;
            for f in &made.filled.sheet.faces {
                // the face's rectangle, within its surface's own domain: an end of the rectangle
                // can lie a rounding past it (the long window's at 4 spans), where the surface
                // gives no point
                let [[a0, a1], [b0, b1]] = f.rect;
                let [[du0, du1], [dv0, dv1]] = f.surface.domain();
                let [u0, u1, v0, v1] = [a0.max(du0), a1.min(du1), b0.max(dv0), b1.min(dv1)];
                for i in 0..=12 {
                    for j in 0..=12 {
                        let (p, _, _) = f.surface.derivs([at(u0, u1, i), at(v0, v1, j)]).unwrap();
                        farthest = farthest.max(from_face_axis([p.x, p.y, p.z]));
                    }
                }
            }
            assert!(
                farthest <= radius + 0.1 * sagitta,
                "{name} G{order}: the fill reaches {farthest} from the face's axis, past {radius} + {sagitta} / 10"
            );
            changes_order(
                name,
                sheet,
                chain,
                order,
                3 - order,
                &made.filled.sheet.cage,
            );
        }
    }
}

/// A slot ten times as long as it is wide in a tube, filled at Tangent and Curvature, never turns
/// back on itself: its normal stays on the tube's outward side at every sampled point. A bar with
/// round ends of radius 15 reaching down to y = 20 in a tube of radius 25 leaves a slot 30 wide and
/// 300 long. Read at the split points alone, the pull there (12) was taken all along sides whose own
/// first cells are 2 to 5 deep, and the sheet folded in the slot's middle. Two sizes of one slot.
#[test]
fn a_long_slot_in_a_tube_fills_without_folding() {
    crate::test_corpus::rig_fixes();
    for k in [1.0, 0.1] {
        let end = |z: f64, a: f64| arc_about_x([-40.0 * k, 35.0 * k, z * k], 15.0 * k, a, a + PI);
        let side = |y: f64, from: f64, to: f64| Profile::Line {
            start: [-40.0 * k, y * k, from * k],
            end: [-40.0 * k, y * k, to * k],
        };
        let bar = extrude(
            &[
                end(335.0, -PI / 2.0),
                side(20.0, 335.0, 65.0),
                end(65.0, PI / 2.0),
                side(50.0, 65.0, 335.0),
            ],
            [1.0, 0.0, 0.0],
            80.0 * k,
            0.0,
            DraftCorner::Round,
            true,
        )
        .unwrap();
        let (sheet, chain) = window_sheet(
            make_cylinder([0.0; 3], 25.0 * k, 400.0 * k).unwrap(),
            bar,
            &|s: &Surface| {
                matches!(s, Surface::Cylinder { frame, .. }
                    if frame.x_axis[2].abs() < 1e-9 && frame.y_axis[2].abs() < 1e-9)
            },
            &|p: [f64; 3]| p[1] > 0.0 && p[2] > k && p[2] < 399.0 * k,
        );
        for order in [1, 2] {
            let made = filled_sheet(&FillRim {
                order,
                spans: 3,
                ..rim(&sheet, &chain)
            })
            .unwrap();
            assert_eq!(made.sheet.turned_over, None, "size {k}, G{order}");
            if order == 1 {
                assert_eq!(told_corners(&made), (0, None), "size {k}");
            }
            for (n, f) in made.sheet.faces.iter().enumerate() {
                let [[a0, a1], [b0, b1]] = f.rect;
                let [[du0, du1], [dv0, dv1]] = f.surface.domain();
                let [u0, u1, v0, v1] = [a0.max(du0), a1.min(du1), b0.max(dv0), b1.min(dv1)];
                let mut sides = [0usize; 2];
                for i in 0..=12 {
                    for j in 0..=12 {
                        let (p, su, sv) = f.surface.derivs([at(u0, u1, i), at(v0, v1, j)]).unwrap();
                        let out = Vec3::new(p.x, p.y, 0.0);
                        let up = Vec3::from(su).cross(Vec3::from(sv)).dot(out) > 0.0;
                        sides[usize::from(up)] += 1;
                    }
                }
                assert!(
                    sides.contains(&0),
                    "size {k}, G{order}: face {n} turns over ({sides:?} of its points each way)"
                );
            }
        }
    }
}

/// The two slopes of a roof as one sheet, each falling by `fall` degrees from the ridge along x, with a
/// window 12 × 12 across the ridge, seen from above, the whole `k` times as large; and the window's rim:
/// six edges, a corner on each slope at each end and a vertex on the ridge at each side.
fn roof_window(fall: f64, k: f64) -> (Body, Vec<(usize, bool)>) {
    let ridge = 40.0 * k;
    let (s, c) = det::sin_cos(fall.to_radians());
    let eaves = ridge - 20.0 * k * s / c;
    let points = [
        [-20.0 * k, 0.0],
        [20.0 * k, 0.0],
        [20.0 * k, eaves],
        [0.0, ridge],
        [-20.0 * k, eaves],
    ];
    let at = |[y, z]: [f64; 2]| [-20.0 * k, y, z];
    let profile: Vec<Profile> = (0..5)
        .map(|i| Profile::Line {
            start: at(points[i]),
            end: at(points[(i + 1) % 5]),
        })
        .collect();
    let house = extrude(
        &profile,
        [1.0, 0.0, 0.0],
        40.0 * k,
        0.0,
        DraftCorner::Round,
        true,
    )
    .unwrap();
    let shaft = make_box([-6.0 * k, -6.0 * k, -k], [12.0 * k, 12.0 * k, 60.0 * k]).unwrap();
    let cut = boolean(house, shaft, BooleanOp::Subtract).unwrap().unwrap();
    let (rec, order) = cut.to_record().unwrap();
    let on_rim = |p: [f64; 3]| p[0].abs() < 7.0 * k && p[1].abs() < 7.0 * k && p[2] > k;
    // the slopes: the faces with a vertex on the window's rim and one at the eaves
    let slopes: Vec<usize> = (0..rec.faces.len())
        .filter(|&f| {
            let at: Vec<[f64; 3]> = face_vertices(&rec, f)
                .iter()
                .map(|&v| rec.vertices[v as usize].point)
                .collect();
            at.iter().any(|&p| on_rim(p)) && at.iter().any(|p| p[1].abs() > 19.0 * k)
        })
        .collect();
    assert_eq!(slopes.len(), 2);
    let tolerance = cut.tolerance().unwrap();
    let (sheet, _) = crate::offset::offset_surface(&cut, &order, &slopes, 0.0, tolerance).unwrap();
    let rec = sheet.to_record().unwrap().0;
    let chain = rim_loops(&rec, &edges_where(&rec, on_rim)).unwrap().rim;
    (sheet, chain)
}

/// A window across the edge between two faces: at the edge the rim passes from one face to the other,
/// and its turn there is what the two leave of a whole turn, 180° at any slope, a straight point.
/// Fill refused it, not measuring it. A slope of 1° (panels that do not quite run on into each other),
/// 10° and 45°, at two sizes, at every order: one chart with the window's own four corners, its
/// sides on the rim, joined to the sheet, its upper side up everywhere.
#[test]
fn a_window_across_an_edge_between_two_faces_fills() {
    crate::test_corpus::rig_fixes();
    for fall in [1.0, 10.0, 45.0] {
        for k in [1.0, 0.1] {
            let (sheet, chain) = roof_window(fall, k);
            assert_eq!(chain.len(), 6);
            for order in 0..=2 {
                let name = format!("{fall}°, size {k}, G{order}");
                let asked = FillRim {
                    order,
                    ..rim(&sheet, &chain)
                };
                let made = fill(&asked, true).unwrap_or_else(|e| panic!("{name}: {e:?}"));
                let layout = made.filled.start.layout();
                assert_eq!(layout.family, Family::OneChart, "{name}");
                assert_eq!(layout.corners.len(), 4, "{name}");
                let turns = layout.vertices.iter().filter(|v| v.turn == 180.0).count();
                assert_eq!(turns, 2, "{name}: the two on the ridge");
                assert!(made.join && !made.glued.is_empty(), "{name}");
                for seam in &made.filled.sheet.seams {
                    assert!(seam.gap < 1e-9, "{name}: gap {}", seam.gap);
                }
                for (n, f) in made.filled.sheet.faces.iter().enumerate() {
                    let [[a0, a1], [b0, b1]] = f.rect;
                    let mut ways = [0usize; 2];
                    for i in 1..12 {
                        for j in 1..12 {
                            let (_, su, sv) =
                                f.surface.derivs([at(a0, a1, i), at(b0, b1, j)]).unwrap();
                            let up = Vec3::from(su).cross(Vec3::from(sv)).z > 0.0;
                            ways[usize::from(up)] += 1;
                        }
                    }
                    assert!(ways.contains(&0), "{name}: face {n} turns over: {ways:?}");
                }
            }
        }
    }
}

/// The profile `profile` of a bar across x, `k` times as large.
fn scaled_profile(profile: &[Profile], k: f64) -> Vec<Profile> {
    let by = |p: [f64; 3]| p.map(|x| x * k);
    profile
        .iter()
        .map(|c| match c {
            Profile::Line { start, end } => Profile::Line {
                start: by(*start),
                end: by(*end),
            },
            Profile::Arc {
                center,
                axis,
                reference,
                radius,
                start,
                end,
            } => Profile::Arc {
                center: by(*center),
                axis: *axis,
                reference: *reference,
                radius: radius * k,
                start: *start,
                end: *end,
            },
            Profile::Nurbs { .. } => panic!("a profile of lines and arcs"),
        })
        .collect()
}

/// The window a bar of the profile `profile` across x cuts in a tube of radius 25 about z, `height`
/// high, the whole `k` times as large.
pub(crate) fn window_in_tube(
    profile: &[Profile],
    height: f64,
    k: f64,
) -> (Body, Vec<(usize, bool)>) {
    let bar = extrude(
        &scaled_profile(profile, k),
        [1.0, 0.0, 0.0],
        80.0 * k,
        0.0,
        DraftCorner::Round,
        true,
    )
    .unwrap();
    window_sheet(
        make_cylinder([0.0; 3], 25.0 * k, height * k).unwrap(),
        bar,
        &|s: &Surface| {
            matches!(s, Surface::Cylinder { frame, .. }
                if frame.x_axis[2].abs() < 1e-9 && frame.y_axis[2].abs() < 1e-9)
        },
        &|p: [f64; 3]| p[1] > 0.0 && p[2] > k && p[2] < (height - 1.0) * k,
    )
}

/// The stadium of the long window of [`curved_windows`]: half circles of radius 25 about y = 30 at
/// z = 60 and z = 160.
pub(crate) fn stadium() -> Vec<Profile> {
    vec![
        arc_about_x([-40.0, 30.0, 160.0], 25.0, -PI / 2.0, PI / 2.0),
        Profile::Line {
            start: [-40.0, 5.0, 160.0],
            end: [-40.0, 5.0, 60.0],
        },
        arc_about_x([-40.0, 30.0, 60.0], 25.0, PI / 2.0, 1.5 * PI),
        Profile::Line {
            start: [-40.0, 55.0, 60.0],
            end: [-40.0, 55.0, 160.0],
        },
    ]
}

/// A fill of a [`window_in_tube`] `k` times as large, measured and brought back to the size 1: its
/// tightest bend (`strip::least_radius` over every face), and its highest and lowest points from
/// the tube's face.
fn bend_and_heights(made: &Filled, k: f64) -> [f64; 3] {
    let (mut bend, mut high, mut low) = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY);
    for f in &made.sheet.faces {
        let net = surface_from_nurbs(&f.surface).unwrap();
        if let Some(r) = least_radius(&net, f.rect, [33, 17]).unwrap() {
            bend = bend.min(r / k);
        }
        let [[a0, a1], [b0, b1]] = f.rect;
        let [[du0, du1], [dv0, dv1]] = f.surface.domain();
        let [u0, u1, v0, v1] = [a0.max(du0), a1.min(du1), b0.max(dv0), b1.min(dv1)];
        for i in 0..=12 {
            for j in 0..=12 {
                let (p, _, _) = f.surface.derivs([at(u0, u1, i), at(v0, v1, j)]).unwrap();
                let h = det::hypot(p.x, p.y) / k - 25.0;
                (high, low) = (high.max(h), low.min(h));
            }
        }
    }
    [bend, high, low]
}

/// A flat fill of a pocket with rounded corners, much smaller than a span of its grid, is a sheet that takes a
/// wall: the pocket's own area, `4 x y - (4 - π) r²`, times 0.5, from whichever edge its rim starts. The
/// changes made to the first rows at the corners moved the fill's cage, and it turned back on itself.
#[test]
fn a_flat_fill_of_a_rounded_pocket_thickens() {
    crate::test_corpus::rig_fixes();
    let l = |a: [f64; 2], b: [f64; 2]| Profile::Line {
        start: [a[0], a[1], 0.0],
        end: [b[0], b[1], 0.0],
    };
    let q = PI / 2.0;
    // half the pocket's sides, its corners' radius; the order, the spans, the edges the rim starts at
    for ([x, y, r], order, spans, starts) in [
        ([39.2, 20.0, 5.0], 1, 6, vec![0, 1, 5]),
        ([25.0, 20.0, 2.0], 2, 2, vec![5]),
    ] {
        let pocket = [
            l([-x + r, -y], [x - r, -y]),
            arc([x - r, -y + r], r, 3.0 * q, 4.0 * q),
            l([x, -y + r], [x, y - r]),
            arc([x - r, y - r], r, 0.0, q),
            l([x - r, y], [-x + r, y]),
            arc([-x + r, y - r], r, q, 2.0 * q),
            l([-x, y - r], [-x, -y + r]),
            arc([-x + r, -y + r], r, 2.0 * q, 3.0 * q),
        ];
        let block = make_box(
            [-x - 15.0, -y - 15.0, -20.0],
            [2.0 * x + 30.0, 2.0 * y + 30.0, 20.0],
        )
        .unwrap();
        let body = boolean(block, prism(&pocket, 10.0), BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        let rec = body.to_record().unwrap().0;
        let picked = edges_where(&rec, |p| {
            p[2].abs() < 1e-9 && p[0].abs() < x + 1.0 && p[1].abs() < y + 1.0
        });
        let chain = rim_loops(&rec, &picked).unwrap().rim;
        for start in starts {
            let mut chain = chain.clone();
            chain.rotate_left(start);
            let name = format!("{x} by {y}, radius {r}, G{order}, from edge {start}");
            let made = fill(
                &FillRim {
                    order,
                    spans,
                    ..rim(&body, &chain)
                },
                false,
            )
            .unwrap();
            crate::offset::thicken(&made.body, 0.5, false).unwrap();
            let check = made.body.check(crate::check::CheckLevel::All).unwrap();
            assert!(check.is_valid(), "{name}: {check}");
            let want = 0.5 * (4.0 * x * y - (4.0 - PI) * r * r);
            let volume = made.body.volume(1e-9).unwrap();
            assert!(
                (volume - want).abs() < 1e-6 * want,
                "{name}: {volume}, {want}"
            );
        }
    }
}

/// A rectangle 50 high and 100 long, its two corners at y = 5 rounded to a radius of 3.
fn rounded_rectangle() -> Vec<Profile> {
    let line = |a: [f64; 2], b: [f64; 2]| Profile::Line {
        start: [-40.0, a[0], a[1]],
        end: [-40.0, b[0], b[1]],
    };
    vec![
        arc_about_x([-40.0, 8.0, 157.0], 3.0, 0.0, PI / 2.0),
        line([5.0, 157.0], [5.0, 63.0]),
        arc_about_x([-40.0, 8.0, 63.0], 3.0, PI / 2.0, PI),
        line([8.0, 60.0], [55.0, 60.0]),
        line([55.0, 60.0], [55.0, 160.0]),
        line([55.0, 160.0], [8.0, 160.0]),
    ]
}

/// How far the second derivative of a traced rim may lie from the true rim's, at the size 1: `32 τ /
/// h²`, `h` its shortest cubic piece ([`a_fill_of_a_scaled_part_is_the_scaled_fill`]).
pub(crate) fn rim_bend_error(sheet: &Body, chain: &[(usize, bool)], k: f64) -> f64 {
    let rec = sheet.to_record().unwrap().0;
    let mut shortest = f64::INFINITY;
    for &(e, _) in chain {
        let (c, _) = edge_curve(&rec, &rec.edges[e]).unwrap();
        for w in c.knots().windows(2) {
            if c.degree() == 3 && w[1] > w[0] {
                shortest = shortest.min((w[1] - w[0]) / k);
            }
        }
    }
    32.0 * sheet.tolerance().unwrap() / k / (shortest * shortest)
}

/// The rounded corners a fill tells of, over all its sides: how many, and the bend and the corner's
/// radius where it bends tightest.
fn told_corners(made: &Filled) -> (usize, Option<TightCorners>) {
    let told: Vec<TightCorners> = made
        .sheet
        .seams
        .iter()
        .filter_map(|s| s.tight_corners)
        .collect();
    let worst = told
        .iter()
        .copied()
        .min_by(|a, b| a.bend.total_cmp(&b.bend));
    (told.iter().map(|c| c.count).sum(), worst)
}

/// A fill that bends tighter than a rounded corner of its rim tells it: the [`rounded_rectangle`] at
/// Tangent and at Curvature with 3 spans, as drawn and eight times as large, a cell of whose grid
/// holds each corner whole. The corners are four (the bar's two round edges, each through the tube's
/// wall at x < 0 and at x > 0), the place told is on one of them, and its radius the bar's 3 to the
/// little the tube's side turns there: at y = 5 to 8 of a radius of 25 a length along the rim is
/// that across x times `1 / cos`, at most `25 / √(25² - 8²)` = 1.056. The fill still builds.
#[test]
fn a_fill_that_bends_tighter_than_a_rounded_corner_tells_it() {
    crate::test_corpus::rig_fixes();
    for k in [1.0, 8.0] {
        let (sheet, chain) = window_in_tube(&rounded_rectangle(), 220.0, k);
        for order in [1, 2] {
            let made = filled_sheet(&FillRim {
                order,
                spans: 3,
                ..rim(&sheet, &chain)
            })
            .unwrap();
            let name = format!("size {k}, G{order}");
            let (count, worst) = told_corners(&made);
            let c = worst.unwrap();
            assert_eq!(count, 4, "{name}: {c:?}");
            assert!(c.bend < c.radius, "{name}: {c:?}");
            let r = c.radius / k;
            assert!((3.0 / 1.056..3.0 * 1.056).contains(&r), "{name}: {c:?}");
            let [_, y, z] = c.at.map(|x| x / k);
            assert!((5.0..8.0).contains(&y), "{name}: {c:?}");
            assert!(
                (60.0..63.0).contains(&z) || (157.0..160.0).contains(&z),
                "{name}: {c:?}"
            );
        }
    }
}

/// A fill that turns over tells it: an arrowhead ([`side_window`]), whose reflex corner at (0, 55) the
/// sheet of 3 spans a side at Tangent does not get round, at two sizes. At Curvature it does, and
/// neither has a rounded corner.
#[test]
fn a_fill_that_turns_over_tells_it() {
    crate::test_corpus::rig_fixes();
    let arrowhead = [[-18.0, 30.0], [0.0, 55.0], [18.0, 30.0], [0.0, 90.0]];
    for k in [1.0, 8.0] {
        let (sheet, chain) = side_window(&arrowhead, 0.02, k);
        for (order, over) in [(1, true), (2, false)] {
            let made = filled_sheet(&FillRim {
                order,
                spans: 3,
                ..rim(&sheet, &chain)
            })
            .unwrap();
            assert_eq!(made.sheet.turned_over.is_some(), over, "size {k}, G{order}");
            assert_eq!(told_corners(&made).0, 0, "size {k}, G{order}");
        }
    }
}

/// A part and its scaled copy get the same fill: the [`stadium`] window in a tube at Curvature at 3
/// and 6 spans, and the [`rounded_rectangle`]'s at 6, as drawn and eight times as large, each
/// measured back at the size 1.
///
/// The rim is traced to a tolerance `τ` that does not scale, so the copies' rims are cut into other
/// pieces (cubics through points of the rim with its tangents there, by arc length). That gives the
/// two bounds:
/// - **Bend.** Such a cubic over a length `h` of a curve whose fourth derivative is at most `M`
///   strays from it by at most `h⁴ M / 384`, which the trace keeps within `τ`, and its second
///   derivative from the curve's by at most `h² M / 12`, so by at most `32 τ / h²`. The edge's
///   second derivative enters the sheet's curvature once and everything else the sheet is made of is
///   smoother, so the largest curvatures of the two fills differ by no more than the two rims'
///   `32 τ / h²`, `h` each rim's shortest piece: under 0.1 in all here.
/// - **Height.** A vertex of the rim that lies within `chain::SETTLE`, a 64th of a span, of a line of
///   the grid meets the side on it, and so nearly the same place in the copy may not: the sheet moves
///   along itself by no more than a 64th of the window's depth below the tube's top, 20, in height.
///   (The joints inside an edge keep their places. No vertex here lies that near a line, and the
///   heights agree to 2e-4.)
///
/// Before, what the rim's vertices bring was taken to 0 over the rim's first piece, shorter in the
/// larger part: the stadium bent to 0.19 where the part as drawn bent to 12 at 3 spans, and to 1.4
/// against 10 at 6 (curvatures 5 and 0.6 apart), the rectangle to 0.04 against 1.7. And the
/// pull was read anew at each joint on a line: at 6 spans the stadium's lowest point was 0.75 below
/// the tube in one and 1.22 in the other.
#[test]
fn a_fill_of_a_scaled_part_is_the_scaled_fill() {
    crate::test_corpus::rig_fixes();
    for (name, profile, spans) in [
        ("stadium", stadium(), &[3, 6][..]),
        ("rounded rectangle", rounded_rectangle(), &[6][..]),
    ] {
        let sizes = [1.0, 8.0].map(|k| (k, window_in_tube(&profile, 220.0, k)));
        let error: f64 = sizes
            .iter()
            .map(|(k, (sheet, chain))| rim_bend_error(sheet, chain, *k))
            .sum();
        for &spans in spans {
            let [drawn, large] = sizes.each_ref().map(|(k, (sheet, chain))| {
                let made = filled_sheet(&FillRim {
                    order: 2,
                    spans,
                    ..rim(sheet, chain)
                })
                .unwrap();
                bend_and_heights(&made, *k)
            });
            assert!(
                (1.0 / drawn[0] - 1.0 / large[0]).abs() <= error,
                "{name}, {spans} spans: bends to {} as drawn, {} eight times as large (curvatures within {error})",
                drawn[0],
                large[0]
            );
            for (a, b) in drawn.iter().zip(&large).skip(1) {
                assert!(
                    (a - b).abs() <= 20.0 * chain::SETTLE,
                    "{name}, {spans} spans: {a} from the tube as drawn, {b} eight times as large"
                );
            }
        }
    }
}

/// The window that a bar along y with the closed profile through `points` (x, z) cuts in the side
/// y > 0 of a tube of radius 25 about z, 120 high, the whole `k` times as large: a real corner at
/// each point. Each side of the profile is one cubic, bowed by `bow` of its length to its right.
pub(crate) fn side_window(points: &[[f64; 2]], bow: f64, k: f64) -> (Body, Vec<(usize, bool)>) {
    let n = points.len();
    let profile: Vec<Profile> = (0..n)
        .map(|i| {
            let (a, b) = (points[i], points[(i + 1) % n]);
            let d = [b[0] - a[0], b[1] - a[1]];
            let on = |f: f64, w: f64| {
                let [x, z] = [a[0] + d[0] * f + d[1] * w, a[1] + d[1] * f - d[0] * w];
                [x * k, 0.0, z * k, 1.0]
            };
            Profile::Nurbs {
                degree: 3,
                points: vec![on(0.0, 0.0), on(0.3, bow), on(0.7, bow), on(1.0, 0.0)],
                knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            }
        })
        .collect();
    let bar = extrude(
        &profile,
        [0.0, 1.0, 0.0],
        60.0 * k,
        0.0,
        DraftCorner::Round,
        true,
    )
    .unwrap();
    window_sheet(
        make_cylinder([0.0; 3], 25.0 * k, 120.0 * k).unwrap(),
        bar,
        &|s: &Surface| matches!(s, Surface::Cylinder { .. }),
        &|p: [f64; 3]| p[1] > 0.0 && p[2] > 5.0 * k && p[2] < 115.0 * k,
    )
}

/// An opening at a size, by name, with the orders and spans it is filled at.
type CorneredOpening<'a> = (
    &'a str,
    Box<dyn Fn(f64) -> (Body, Vec<(usize, bool)>) + 'a>,
    &'a [(usize, usize)],
);

/// A fill of an opening with real corners does not turn over, and a part and its scaled copy get
/// the same one: three, four and five corners of unequal angles ([`side_window`]), their sides bowed
/// outwards or inwards, and the [`cornered_window`], as drawn and eight times as large. Their rims are
/// traced, in some thirty pieces a side as drawn and fifty in the copies. The bends are compared as in
/// [`a_fill_of_a_scaled_part_is_the_scaled_fill`], within the two rims' own.
///
/// Before, what a corner brings was taken to 0 over the first of those pieces: every case here turned
/// over at one size or both, and its tightest bend was 0.1 or less there.
#[test]
fn a_fill_with_real_corners_does_not_turn_over_at_any_size() {
    crate::test_corpus::rig_fixes();
    let three = [[-17.0, 35.0], [18.0, 48.0], [-4.0, 88.0]];
    let four = [[-18.0, 40.0], [15.0, 30.0], [19.0, 85.0], [-10.0, 70.0]];
    let five = [
        [-16.0, 40.0],
        [8.0, 28.0],
        [20.0, 55.0],
        [6.0, 92.0],
        [-19.0, 74.0],
    ];
    let openings: [CorneredOpening<'_>; 5] = [
        (
            "four corners through the top",
            Box::new(|k| cornered_window(25.0 * k)),
            &[(1, 4), (1, 6), (2, 5)],
        ),
        (
            "three corners",
            Box::new(|k| side_window(&three, 0.12, k)),
            &[(2, 3), (2, 6)],
        ),
        (
            "four corners",
            Box::new(|k| side_window(&four, 0.1, k)),
            &[(1, 7), (2, 5)],
        ),
        (
            "four corners, sides bowed inwards",
            Box::new(|k| side_window(&four, -0.06, k)),
            &[(1, 4), (2, 8)],
        ),
        (
            "five corners",
            Box::new(|k| side_window(&five, 0.1, k)),
            &[(2, 4), (2, 7)],
        ),
    ];
    for (name, made, cases) in openings {
        let sizes = [1.0, 8.0].map(|k| (k, made(k)));
        let error: f64 = sizes
            .iter()
            .map(|(k, (sheet, chain))| rim_bend_error(sheet, chain, *k))
            .sum();
        for &(order, spans) in cases {
            let [drawn, large] = sizes.each_ref().map(|(k, (sheet, chain))| {
                let made = filled_sheet(&FillRim {
                    order,
                    spans,
                    ..rim(sheet, chain)
                })
                .unwrap();
                let over = made.sheet.turned_over;
                assert_eq!(over, None, "{name}, G{order}, {spans} spans, size {k}");
                bend_and_heights(&made, *k)[0]
            });
            assert!(
                (1.0 / drawn - 1.0 / large).abs() <= error,
                "{name}, G{order}, {spans} spans: bends to {drawn} as drawn, {large} eight times as large (curvatures within {error})"
            );
        }
    }
}

/// A round opening in a cone's side, filled at Tangent and Curvature, never turns back on itself:
/// its normal stays on the cone's outward side at every sampled point. A cone counts its angle and
/// its height in different scales, and the rim meets every slope between them. Where the direction
/// across the rim was turned in those two scales instead of on the cone, it ran almost along the
/// rim where the rim runs up the cone, and the strip beside it folded there. Two opening sizes on
/// one cone, so the fold is not one proportion's.
#[test]
fn a_round_opening_in_a_cone_fills_without_folding_at_its_rim() {
    crate::test_corpus::rig_fixes();
    // radius 25 at z = 0 and 15 at z = 70: 20 at the opening's middle, z = 35
    let slope = (25.0 - 15.0) / 70.0;
    for r in [9.0, 5.0] {
        let bar = bar_across_x(&[0.0, PI].map(|a| arc_about_x([-40.0, 0.0, 35.0], r, a, a + PI)));
        let (sheet, chain) = window_sheet(
            make_cone([0.0; 3], 25.0, 15.0, 70.0).unwrap(),
            bar,
            &|s: &Surface| matches!(s, Surface::Cone { .. }),
            &|p: [f64; 3]| p[0] > 0.0 && p[2] > 20.0 && p[2] < 50.0,
        );
        for order in [1, 2] {
            let made = fill(
                &FillRim {
                    order,
                    spans: 3,
                    ..rim(&sheet, &chain)
                },
                true,
            )
            .unwrap();
            for (k, f) in made.filled.sheet.faces.iter().enumerate() {
                let [[u0, u1], [v0, v1]] = f.rect;
                let mut facing = Vec::new();
                for i in 0..=96 {
                    for j in 0..=12 {
                        // inside the rectangle: its ends can lie a rounding past the domain
                        let u = u0 + (u1 - u0) * (f64::from(i) + 0.5) / 97.0;
                        let v = v0 + (v1 - v0) * (f64::from(j) + 0.5) / 13.0;
                        let (p, du, dv) = f.surface.derivs([u, v]).unwrap();
                        let out = Vec3::new(p.x, p.y, slope * p.x.hypot(p.y));
                        facing.push(Vec3::from(du).cross(Vec3::from(dv)).dot(out));
                    }
                }
                let ahead = facing.iter().filter(|&&d| d > 0.0).count();
                assert!(
                    ahead == 0 || ahead == facing.len(),
                    "radius {r} G{order}: face {k} turns back at {ahead} of {} points",
                    facing.len()
                );
            }
        }
    }
}

/// The points a start leaves free on `cage` ([`fill_start_on`]) are the points the fill's
/// attachment of `cage` leaves free (`locked` its locks): neither locked nor a frame point. The
/// app keeps the user's shaping as offsets over the free points only, so a point free in one and
/// held in the other is shaping lost, or a point drawn free that cannot move.
fn assert_free_as_attached(rim: &FillRim<'_>, cage: &TSpline, locked: &[bool]) -> usize {
    let (_, roles) = fill_start_on(rim, cage).unwrap();
    let frame = cage.frame_vertices();
    assert_eq!(roles.len(), locked.len());
    let mut free = 0;
    for (k, ((role, &l), &f)) in roles.iter().zip(locked).zip(&frame).enumerate() {
        assert_eq!(
            *role == Role::Free,
            !l && !f,
            "point {k}: {role:?}, locked {l}, frame {f}"
        );
        free += usize::from(!l && !f);
    }
    free
}

/// How deep below the tube's top [`cornered_window`]'s corners lie, over the tube's radius: its
/// corners are at `y = R / 5`.
const CORNER_DEPTH: f64 = 0.8;

/// A window with four real corners in the side of a cylinder of radius `r` about z, `7 r` high: cut
/// by a bar across x, a quadrilateral whose near side runs along `y = r / 5` from the window's top
/// corner `A = (r / 5, 6 r)` to its bottom corner `B = (r / 5, r)` and whose top and bottom sides
/// slope away from the window, and by a second bar whose near side is one cubic from `A` to `B`
/// that dips past the axis (its two middle control points at `y = -2 r / 5`, so it reaches `y = -r
/// / 4` at mid height). The tube's side face is copied out as a sheet of its own (offset 0). The
/// long sides are curves that cross to `y < 0`, so the one at x > 0 crosses the cylinder's seam (y
/// = 0) twice. The rim is run from its corner at `A`, x < 0, down the side at x < 0 (that side its
/// T0, the top edge its S0).
fn cornered_window(r: f64) -> (Body, Vec<(usize, bool)>) {
    let line = |x: f64, a: [f64; 2], b: [f64; 2]| Profile::Line {
        start: [x, a[0] * r, a[1] * r],
        end: [x, b[0] * r, b[1] * r],
    };
    let (a, b) = ([0.2, 6.0], [0.2, 1.0]);
    let (top, low) = ([1.2, 6.2], [1.2, 0.7]);
    let x = -1.2 * r;
    let quad = [
        line(x, top, a),
        line(x, a, b),
        line(x, b, low),
        line(x, low, top),
    ];
    let bar = extrude(
        &quad,
        [1.0, 0.0, 0.0],
        2.4 * r,
        0.0,
        DraftCorner::Round,
        true,
    )
    .unwrap();
    let x = -2.0 * r;
    let (back, front) = ([1.5, 5.5], [1.5, 1.5]);
    let wall = [
        line(x, back, a),
        Profile::Nurbs {
            degree: 3,
            points: [a, [-0.4, 4.4], [-0.4, 2.6], b]
                .iter()
                .map(|&[y, z]| [x, y * r, z * r, 1.0])
                .collect(),
            knots: [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0].to_vec(),
        },
        line(x, b, front),
        line(x, front, back),
    ];
    let cut = extrude(
        &wall,
        [1.0, 0.0, 0.0],
        4.0 * r,
        0.0,
        DraftCorner::Round,
        true,
    )
    .unwrap();
    let tube = make_cylinder([0.0; 3], r, 7.0 * r).unwrap();
    let barred = boolean(tube, bar, BooleanOp::Subtract).unwrap().unwrap();
    let (sheet, chain) = window_sheet(
        barred,
        cut,
        &|s: &Surface| matches!(s, Surface::Cylinder { .. }),
        &|p: [f64; 3]| p[2] > 0.1 * r && p[2] < 6.9 * r,
    );
    // from the side at x < 0, run down from `A`
    let rec = sheet.to_record().unwrap().0;
    let point = |v: u32| rec.vertices[v as usize].point;
    let k = chain
        .iter()
        .position(|&(e, _)| {
            rec.edges[e]
                .vertices
                .iter()
                .all(|&v| point(v)[0] < -0.8 * r)
        })
        .unwrap();
    let mut chain: Vec<(usize, bool)> = chain[k..].iter().chain(&chain[..k]).copied().collect();
    let (e, forward) = chain[0];
    let [v0, v1] = rec.edges[e].vertices;
    if point(if forward { v0 } else { v1 })[2] < 3.5 * r {
        chain = std::iter::once(chain[0])
            .chain(chain[1..].iter().rev().copied())
            .map(|(e, f)| (e, !f))
            .collect();
    }
    (sheet, chain)
}

/// Splits of a shaped Tangent fill keep its free points and its shape: the four-cornered
/// [`cornered_window`] filled at G1 with Join on at 3 spans, one chart, at two sizes. Each side
/// attaches at G1, so it locks only its frame and edge rows; pass 2's G2 rows
/// (`start_pass_two`) only seed the start, and the start's free points must be the attachment's. A
/// start that takes the G2 rows' locks (the first inner rows too) holds every column of the cage
/// once each side has its own first inner column (here at 3 spans): a rebase then finds no free
/// point, keeps no offset, and the sheet becomes the start: the shaping lost, and at each build the
/// rim's rows fitted again round a start every point of which is held.
///
/// Unshaped and shaped (every free point moved `2 r / 25` sideways, along x), each split as the app does
/// it: the saved cage's squares split, closed under the sides' rule, the start solved on
/// it and each free point rebuilt as `start + (absolute − start)`, then filled on again. At each
/// step the free points are the attachment's, and there are some. Each free point comes back
/// within the two roundings of that sum (`2u(|x − s| + |x|)`, as
/// [`a_lid_on_a_pocket_rim_fills_the_pocket_solid`] derives it). The splits:
/// - the corner square split lengthwise, after which a build again of the saved cage gives it
///   back: its free points within the same bound, and its held points, which at Tangent are fitted
///   to pulls read from the free ones, within what that moves them. A free point comes back within
///   `4u · 7 r` (every coordinate at most `7 r`, the start's too), and the fit passes a move on
///   multiplied by its own size: cubic interpolation along the side, the frame row's extrapolation
///   across it and the corners' solves, each a small number, a thousand together at the very most.
///   So by at most `1000 · 4u · 7 r < 4·10⁻¹² r`; `10⁻⁹ r` is asserted. A row that crept from build
///   to build, or was read from the held points themselves, moves by far more. And unshaped, the
///   fill still continues the face: no sampled point farther from the axis than `r + s/10`, `s =
///   4 r / 5` the window's depth below the face's top across its corners, as
///   [`fills_of_windows_in_curved_faces_continue_the_faces`] bounds it;
/// - on the shaped fill: every span along s halved (each column of squares split lengthwise), then
///   each of the 18 squares split crosswise and, apart, lengthwise (which way a lone square's cut
///   runs follows its sides' lengths on the cage, so either may be the line t = 2.5). Such a line
///   is the end of a stretch of the top side S0, whose vertex at x = 0 lands a rounding off t =
///   1.5; the vertex's fade of one span then ends a rounding short of 2.5, and left there it gave
///   the record a knot of too many copies ("knot multiplicity"; the kernel's `fade_ends`).
///
/// Where those roundings fall differs from size to size, so the whole is done on a small and a
/// larger tube, and the unshaped fill's corner square split lengthwise over sizes from 1 to 500.
#[test]
fn a_split_of_a_shaped_tangent_fill_keeps_its_free_points_and_shape() {
    crate::test_corpus::rig_fixes();
    for radius in [5.0, 30.0] {
        splits_keep_a_shaped_fill(radius);
    }
    let mut refused = Vec::new();
    for radius in [
        1.0, 2.0, 3.0, 7.0, 8.0, 10.0, 13.0, 20.0, 50.0, 100.0, 500.0,
    ] {
        let (sheet, chain) = cornered_window(radius);
        let r = FillRim {
            order: 1,
            spans: 3,
            ..rim(&sheet, &chain)
        };
        let made = fill(&r, true).unwrap().filled;
        let sides: Vec<(usize, Side, usize)> = made
            .start
            .sides
            .iter()
            .map(|s| (s.chart, s.side, s.order))
            .collect();
        let (split, _) = made
            .sheet
            .cage
            .split_squares_in_two(&[(0, [0.5, 0.5])], RowCut::Lengthwise)
            .unwrap();
        let (edited, _) = split.attach_rule_report(&sides).unwrap();
        if let Err(e) = fill_on(&r, true, Some(&edited)) {
            refused.push(format!("radius {radius}: {e}"));
        }
    }
    assert!(refused.is_empty(), "{refused:?}");
}

/// [`a_split_of_a_shaped_tangent_fill_keeps_its_free_points_and_shape`] on a tube of `radius`.
fn splits_keep_a_shaped_fill(radius: f64) {
    let (sheet, chain) = cornered_window(radius);
    assert_eq!(
        chain.len(),
        7,
        "four corners, the seam crossed twice, the top's middle"
    );
    let r = FillRim {
        order: 1,
        spans: 3,
        ..rim(&sheet, &chain)
    };
    let made = fill(&r, true).unwrap();
    assert_eq!(made.filled.start.layout().family, Family::OneChart);
    let cage = &made.filled.sheet.cage;
    assert_free_as_attached(&r, cage, &made.filled.sheet.locked);
    let sides: Vec<(usize, Side, usize)> = made
        .filled
        .start
        .sides
        .iter()
        .map(|s| (s.chart, s.side, s.order))
        .collect();
    let (_, roles) = fill_start_on(&r, cage).unwrap();
    let u = f64::EPSILON / 2.0;
    let kept = |x: f64, s: f64, back: f64| (back - x).abs() <= 2.0 * u * ((x - s).abs() + x.abs());
    // the app's rebuild of `cage`: each free point its start plus its offset, then filled on
    let rebuilt = |cage: &TSpline| {
        let (start, roles) = fill_start_on(&r, cage).unwrap();
        let mut points = start.points();
        for ((q, a), role) in points.iter_mut().zip(cage.points()).zip(&roles) {
            if *role == Role::Free {
                *q = *q + (a - *q);
            }
        }
        (
            fill_on(&r, true, Some(&with_points(cage, &points))).unwrap(),
            start,
        )
    };
    // the app's split of the saved cage `saved`: closed under the sides' rule, rebuilt, its free
    // points the attachment's and kept; the cage as built
    let split = |saved: &TSpline, squares: &[(usize, [f64; 2])], cut: RowCut, what: &str| {
        let (split, _) = saved.split_squares_in_two(squares, cut).unwrap();
        let (edited, _) = split.attach_rule_report(&sides).unwrap();
        assert!(
            edited.points().len() > saved.points().len(),
            "{what}: the split added points"
        );
        let (again, start) = rebuilt(&edited);
        let free = assert_free_as_attached(&r, &edited, &again.filled.sheet.locked);
        assert!(free > 0, "{what}: no free point after the split");
        let back = again.filled.sheet.cage.points();
        let (_, roles) = fill_start_on(&r, &edited).unwrap();
        for (((a, s), b), role) in edited
            .points()
            .iter()
            .zip(start.points())
            .zip(&back)
            .zip(&roles)
        {
            if *role == Role::Free {
                for (x, y, z) in [(a.x, s.x, b.x), (a.y, s.y, b.y), (a.z, s.z, b.z)] {
                    assert!(kept(x, y, z), "{what}: a free point {a:?} came back {b:?}");
                }
            }
        }
        again
    };
    for shaped in [false, true] {
        let mut points = cage.points();
        if shaped {
            for (p, role) in points.iter_mut().zip(&roles) {
                if *role == Role::Free {
                    p.x += 0.08 * radius;
                }
            }
        }
        let saved = fill_on(&r, true, Some(&with_points(cage, &points)))
            .unwrap()
            .filled
            .sheet
            .cage;
        let again = split(
            &saved,
            &[(0, [0.25, 0.5])],
            RowCut::Lengthwise,
            &format!("shaped {shaped}, the corner square lengthwise"),
        );
        let once = again.filled.sheet.cage;
        let (twice, _) = rebuilt(&once);
        let (_, once_roles) = fill_start_on(&r, &once).unwrap();
        for ((a, b), role) in once
            .points()
            .iter()
            .zip(twice.filled.sheet.cage.points())
            .zip(&once_roles)
        {
            for (x, z) in [(a.x, b.x), (a.y, b.y), (a.z, b.z)] {
                assert!(
                    if *role == Role::Free {
                        kept(x, x, z)
                    } else {
                        (z - x).abs() <= 1e-9 * radius
                    },
                    "shaped {shaped}: built again, {a:?} became {b:?}"
                );
            }
        }
        if !shaped {
            let mut farthest = 0.0f64;
            for f in &again.filled.sheet.faces {
                let [[a0, a1], [b0, b1]] = f.rect;
                let [[du0, du1], [dv0, dv1]] = f.surface.domain();
                let [u0, u1, v0, v1] = [a0.max(du0), a1.min(du1), b0.max(dv0), b1.min(dv1)];
                for i in 0..=12 {
                    for j in 0..=12 {
                        let (p, _, _) = f.surface.derivs([at(u0, u1, i), at(v0, v1, j)]).unwrap();
                        farthest = farthest.max(p.x.hypot(p.y));
                    }
                }
            }
            let depth = CORNER_DEPTH * radius;
            assert!(
                farthest <= radius + depth / 10.0,
                "after the split the fill reaches {farthest} from the axis"
            );
        }
        if !shaped {
            continue;
        }
        // on the shaped fill: every span along s halved, a column of squares
        // at a time, then each square split either way
        let mut halved = saved;
        for s in [0.5, 1.5, 2.5] {
            let column: Vec<(usize, [f64; 2])> = [0.5, 1.5, 2.5].map(|t| (0, [s, t])).to_vec();
            let what = format!("shaped {shaped}, the column at s = {s} lengthwise");
            halved = split(&halved, &column, RowCut::Lengthwise, &what)
                .filled
                .sheet
                .cage;
        }
        let squares = halved.cage_squares().unwrap();
        assert_eq!(squares.len(), 18, "shaped {shaped}: 6 × 3 squares");
        for q in &squares {
            for cut in [RowCut::Crosswise, RowCut::Lengthwise] {
                let what = format!("shaped {shaped}, the square at {:?} {cut:?}", q.at);
                split(&halved, &[(q.chart, q.at)], cut, &what);
            }
        }
    }
}

/// Three corners, joined onto a sheet and then closed: the tube of an
/// equilateral triangle of side 20 (its walls a sheet, open at both ends). Its top rim is a fan of
/// three kites round a star point of valence 3, each side split at its middle, a smooth kink: its λ
/// the mean speed of its way to the opening's middle, the centroid, `10/√3` from each
/// side's middle, over the one region (2 spans) to the star point: `5/√3` (the along speed, 10/2,
/// before). Joined:
/// every break of the fill's sides becomes a vertex of the rim, each side's middle among them, so
/// each rim edge is cut, and its pieces and the fill's boundary edges are glued one to one; the
/// three walls are kept, the fill's faces generated; the bottom rim stays open (three open edges,
/// not closed). Its bottom rim filled and joined next closes the tube: a valid solid of volume
/// area × height = (√3/4 · 20²) · 10 = 1000√3, every face of the first result kept and the second
/// fill's generated.
#[test]
fn a_triangle_fills_as_a_fan_of_three_joined_onto_its_tube_and_closes_it() {
    crate::test_corpus::rig_fixes();
    let h = 10.0 * 3f64.sqrt();
    let corners = [[-10.0, 0.0], [10.0, 0.0], [0.0, h]];
    let (body, chain) = rim_of(&polygon(&corners));
    let walls = body.to_record().unwrap().0.faces.len();
    assert_eq!(walls, 3);
    let made = fill(&rim(&body, &chain), true).unwrap();
    let s = &made.filled.start;
    assert_eq!(s.layout().family, Family::Fan(3));
    assert_eq!(valences(s), [3]);
    assert_eq!(s.sides.len(), 3);
    for l in assert_start(s) {
        assert!((l - 5.0 / 3f64.sqrt()).abs() < 1e-9, "λ {l}");
    }
    assert_attaches(&made.filled);
    assert!(made.join && !made.closed);
    assert_faces(&made.history, walls, made.filled.sheet.faces.len());
    let rec = made.body.to_record().unwrap().0;
    for (i, &[x0, y0]) in corners.iter().enumerate() {
        let [x1, y1] = corners[(i + 1) % 3];
        let m = [(x0 + x1) / 2.0, (y0 + y1) / 2.0];
        assert!(
            rec.vertices.iter().any(|v| {
                let [x, y, z] = v.point;
                (x - m[0]).abs() < 1e-9 && (y - m[1]).abs() < 1e-9 && z.abs() < 1e-9
            }),
            "side {i}'s middle {m:?} is a vertex"
        );
    }
    let mut cut: Vec<usize> = made.pieces.iter().map(|(e, _)| *e).collect();
    cut.sort_unstable();
    let mut rim_edges: Vec<usize> = chain.iter().map(|c| c.0).collect();
    rim_edges.sort_unstable();
    assert_eq!(cut, rim_edges, "every rim edge cut");
    let boundary = sheet_boundary(&made, body.tolerance().unwrap());
    let pieces: usize = made.pieces.iter().map(|(_, l)| l.len()).sum();
    assert_eq!(pieces, boundary);
    assert_eq!(made.glued.len(), boundary);
    for (e, list) in &made.pieces {
        assert!(list.len() >= 2, "{e}: {list:?}");
        for &r in list {
            assert_eq!(made.history.edges[r], [*e]);
        }
    }
    assert_eq!(crate::stitch::open_edges(&made.body).unwrap().len(), 3);
    // the bottom rim, at z = −10: its vertices below the middle
    let low = |v: u32| rec.vertices[v as usize].point[2] < -5.0;
    let bottom: Vec<usize> = (0..rec.edges.len())
        .filter(|&e| rec.edges[e].vertices.iter().all(|&v| low(v)))
        .collect();
    let chain = rim_loops(&rec, &bottom).unwrap().rim;
    let shut = fill(&rim(&made.body, &chain), true).unwrap();
    assert!(shut.closed);
    shut.body.check_solid().unwrap();
    let volume = shut.body.volume(1e-9).unwrap();
    let want = 1000.0 * 3f64.sqrt();
    assert!(
        (volume - want).abs() <= 1e-6 * want,
        "volume {volume}, want {want}"
    );
    assert_faces(
        &shut.history,
        rec.faces.len(),
        shut.filled.sheet.faces.len(),
    );
}

/// A fill joined into a closed solid of volume `want` (to a millionth): valid, the fill's faces
/// generated and every other face one face of the target kept (each once), every picked edge
/// glued (each glued result edge from its rim edge alone), one glued rim piece per boundary edge
/// of the fill.
fn assert_closes(made: &FillBody, body: &Body, picked: &[usize], want: f64) {
    assert!(made.join && made.closed);
    made.body.check_solid().unwrap();
    let volume = made.body.volume(1e-9).unwrap();
    assert!(
        (volume - want).abs() <= 1e-6 * want,
        "volume {volume}, want {want}"
    );
    let faces = &made.history.faces;
    let generated = faces
        .iter()
        .filter(|f| f.change == Change::Generated)
        .count();
    assert_eq!(generated, made.filled.sheet.faces.len());
    let mut kept = BTreeSet::new();
    for f in faces.iter().filter(|f| f.change != Change::Generated) {
        assert_eq!(f.change, Change::Kept, "{f:?}");
        let [FaceOrigin::Face(i)] = f.origins[..] else {
            panic!("{f:?}")
        };
        assert!(kept.insert(i), "face {i} kept twice");
    }
    let tolerance = body.tolerance().unwrap();
    assert_eq!(made.glued.len(), sheet_boundary(made, tolerance));
    let glued: BTreeSet<usize> = made.glued.iter().map(|g| g.target).collect();
    assert_eq!(glued, picked.iter().copied().collect());
    for g in &made.glued {
        assert_eq!(made.history.edges[g.edge], [g.target], "{g:?}");
    }
}

/// The fill's sheet covers its planar opening once: its area is the opening's. A sheet that folds
/// over itself in the plane covers some of it twice and has more (check #5 reads only the nets,
/// and a fold can stay below it). Its faces meet the rims exactly (G0), so in exact
/// arithmetic the two areas are equal; the kernel's area is asked to a relative accuracy of 1e-9,
/// and the bound allows ten times that for the sum over the faces.
pub(crate) fn assert_covers(made: &FillBody, tolerance: f64, opening: f64) {
    let record = sheet_record(&made.filled.sheet.faces, tolerance).unwrap();
    let (sheet, _) = Body::from_record(&record, true).unwrap();
    let area = sheet.area(1e-9).unwrap();
    assert!(
        (area - opening).abs() <= 1e-8 * opening,
        "the sheet's area {area}, the opening's {opening}: it folds over itself"
    );
}

/// A box 40 × 40 × 20 with a square pocket 20 × 20 × 10 from its top (as the lid's test), an
/// island `island` (a profile at the top, z = 20) standing in it up to the top, from 5 below the
/// pocket's floor; and the pocket's rim and the island's outline, picked.
fn pocket_round(island: &[Profile]) -> (Body, Vec<usize>) {
    let block = make_box([0.0; 3], [40.0, 40.0, 20.0]).unwrap();
    let tool = make_box([10.0, 10.0, 10.0], [20.0, 20.0, 20.0]).unwrap();
    let pocketed = boolean(block, tool, BooleanOp::Subtract).unwrap().unwrap();
    let body = boolean(pocketed, prism(island, 15.0), BooleanOp::Union)
        .unwrap()
        .unwrap();
    let rec = body.to_record().unwrap().0;
    let inside = |x: f64| (10.0 - 1e-9..=30.0 + 1e-9).contains(&x);
    let picked = edges_where(&rec, |p| {
        (p[2] - 20.0).abs() < 1e-9 && inside(p[0]) && inside(p[1])
    });
    (body, picked)
}

/// Each loop's split points of `layout` (`l` the loop) and how many of them lie on a vertex.
fn ends_on(layout: &Layout, l: usize) -> (usize, usize) {
    let on: Vec<_> = layout
        .splits
        .iter()
        .filter(|p| layout.loop_of(p.at.edge) == l)
        .collect();
    (on.len(), on.iter().filter(|p| p.vertex.is_some()).count())
}

/// One hole, the ring, joined: an island standing in a pocket up to the
/// top ([`pocket_round`]). The pocket's rim and the island's outline, picked together, are a rim
/// and its hole ([`rim_loops`]: the rim the larger), and the fill between them, joined, makes the
/// pocket round the island material: a valid closed solid of the whole box's volume, 40 · 40 · 20
/// = 32000, whatever the island. Every loop point has r = 2: no corner, no star point, each loop
/// one closed run. Every seam column has a kink at both ends, so the 2 spans asked are raised
/// until both inner points fit (`atlas_layout` notes, The room: `n ≥ (U_a + U_b + L) / L`, a
/// corner's `U` its along arc per span times `n`, a smooth end's at most the chord `L`).
/// A round island of radius 5 about the pocket's middle, its outline two half circles from
/// 45°. k = max(4, 4, 1) = 4 regions. At a pocket corner `U` = 20 (a side of 20 per region side),
/// at the island `U` = 5π/2 ≈ 7.85 (a quarter circle per region side, smooth), the chord from the
/// corner to the island `L` = 10√2 − 5 ≈ 9.14: `n ≥ 4.05`, so 5 spans, `5 · 4 = 20` squares round. The ring's start pair is a
/// corner of the pocket and the island's vertex nearest it, both at 45° about the middle, so the
/// slots are the rim's corners' quarters, and the island's four ends fall at 45°, 135°, 225° and
/// 315°: its two vertices and two placed by count halfway between them, where the join cuts the
/// island's edges. Every seam runs from a corner straight towards the middle: four trapezoids.
/// A hexagonal island (circumradius 6, a vertex at 0°): `m_in = 6 > m_out = 4`, so k = 6.
/// Every hexagon corner is a seam end (the opening turns 240° there, a corner of the island,
/// `rim_turn::hole_corner`), and the rim gets two extra ends, placed by count on two of its sides
/// where the hexagon's fractions put them; its four corners are the other four. Each sheet covers
/// its opening once ([`assert_covers`]: 400 − 25π, and 400 − 54√3 round the hexagon of side 6).
/// The extra ends'
/// seams are the tightest: an extra end in the middle of a side (`U` = 10, smooth, so at most its
/// chord `L` = 4 to the hexagon's corner across, 20 − 6 from the middle) and a hexagon corner
/// (`U` = 6, a side of 6 per region side): `n ≥ (4 + 6 + 4)/4 = 3.5`, so 4 spans.
#[test]
fn a_pocket_round_an_island_fills_as_a_ring() {
    crate::test_corpus::rig_fixes();
    let hexagon: Vec<[f64; 2]> = (0..6)
        .map(|k| {
            let (s, c) = det::sin_cos(PI * f64::from(k) / 3.0);
            [20.0 + 6.0 * c, 20.0 + 6.0 * s]
        })
        .collect();
    for (island, k, spans, opening_area) in [
        (
            circle([20.0, 20.0], 20.0, 5.0, PI / 4.0),
            4usize,
            5usize,
            400.0 - 25.0 * PI,
        ),
        (polygon_at(&hexagon, 20.0), 6, 4, 400.0 - 54.0 * 3f64.sqrt()),
    ] {
        let (body, picked) = pocket_round(&island);
        let rec = body.to_record().unwrap().0;
        let loops = rim_loops(&rec, &picked).unwrap();
        assert_eq!(loops.holes.len(), 1);
        assert_eq!(loops.rim.len(), 4, "the pocket's rim is the rim");
        let opening = FillRim {
            holes: loops.holes.clone(),
            ..rim(&body, &loops.rim)
        };
        let made = fill(&opening, true).unwrap();
        let s = &made.filled.start;
        let layout = s.layout();
        assert_eq!(layout.family, Family::Ring);
        assert_eq!(layout.regions.len(), k);
        assert!(layout.corners.is_empty() && layout.inner.is_empty());
        assert!(valences(s).is_empty(), "no star point");
        assert_eq!(
            s.plan.spans, spans,
            "raised for the kinks at both ends of a seam"
        );
        assert_eq!(s.sides.len(), 2);
        assert!(s.plan.runs.iter().all(|r| r.closed));
        assert_eq!(
            ends_on(layout, 0),
            (k, 4),
            "the rim's ends: its corners and k − 4 more"
        );
        assert_eq!(
            ends_on(layout, 1),
            (k, if k == 4 { 2 } else { 6 }),
            "the island's ends"
        );
        assert_start(s);
        assert_attaches(&made.filled);
        assert_closes(&made, &body, &picked, 32000.0);
        assert_covers(&made, body.tolerance().unwrap(), opening_area);
        if k == 4 {
            let rec = made.body.to_record().unwrap().0;
            let r = 5.0 * 0.5f64.sqrt();
            for (sx, sy) in [(1.0, 1.0), (-1.0, 1.0), (-1.0, -1.0), (1.0, -1.0)] {
                let m = [20.0 + sx * r, 20.0 + sy * r];
                assert!(
                    rec.vertices.iter().any(|v| {
                        let [x, y, z] = v.point;
                        (x - m[0]).abs() < 1e-9
                            && (y - m[1]).abs() < 1e-9
                            && (z - 20.0).abs() < 1e-9
                    }),
                    "a seam's end on the island at {m:?}"
                );
            }
        }
    }
}

/// Two square posts on one side of a square pocket's middle: the layout's regions close a ring too
/// short for the cage, whatever the spans. The fill is refused in plain words with what to do, not
/// as an internal error.
#[test]
fn two_posts_on_one_side_of_a_pocket_are_refused_in_plain_words() {
    crate::test_corpus::rig_fixes();
    let block = make_box([-20.0, -20.0, 0.0], [40.0, 40.0, 20.0]).unwrap();
    let pocket = make_box([-18.0, -18.0, 10.0], [36.0, 36.0, 15.0]).unwrap();
    let mut body = boolean(block, pocket, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    for x in [-12.0, 4.0] {
        let post = make_box([x, -12.0, 5.0], [8.0, 8.0, 15.0]).unwrap();
        body = boolean(body, post, BooleanOp::Union).unwrap().unwrap();
    }
    let rec = body.to_record().unwrap().0;
    let picked = edges_where(&rec, |p| {
        (p[2] - 20.0).abs() < 1e-9 && p[0].abs().max(p[1].abs()) < 18.0 + 1e-6
    });
    let loops = rim_loops(&rec, &picked).unwrap();
    assert_eq!(loops.holes.len(), 2);
    for spans in [2, 4, 9] {
        let opening = FillRim {
            holes: loops.holes.clone(),
            spans,
            ..rim(&body, &loops.rim)
        };
        let made = fill(&opening, true);
        assert!(
            matches!(&made, Err(Error::Declined { words, .. }) if words.contains("round the islands") && words.contains("Tip: ")),
            "{spans} spans: {:?}",
            made.err()
        );
    }
}

/// More holes, two pieces, joined: a box 60 × 60 × 20 with a round pocket of
/// radius 25 and depth 10 from its top about (30, 30), and four round islands of radius 3 standing
/// in it up to the top, 12 from its middle along x and y (each outline two half circles). The
/// pocket's rim and the four outlines are a rim and h = 4 holes; the seams O–H1, …, H4–O (the
/// kernel's `opening_seams`, at vertices) cut the opening into two pieces of 2(h + 1) = 10 corners
/// each (every loop round: no loop corner). Each piece's ten sides alternate loop and seam, so it
/// is cut once at two loop sides 4 apart (5 apart are a loop side and a seam), into fans of 6
/// and 8: `Pieces(4)`, 28 regions, stars of valence 6, 6, 8 and 8, and seven regular points of
/// valence 4, the five seams' middles and the two cuts'. The index: Σ(4 − valence) = 2·(−2) +
/// 2·(−4) = −12 = 4(1 − h), every loop point a seam end or a split point (r = 2). The spans are
/// raised to the cubic's 3 (the pieces meet along seams, as a cut's do), and no further: every
/// seam end is on a circle, smooth, so its `λ` is taken to its seam's mean speed (the rim's 6.5
/// to 10/6) and no column needs more room (`atlas_layout` notes). Every loop is one closed run, anchored
/// at a seam end on a vertex. Joined, the pocket round the islands becomes material: a valid closed
/// solid of the whole box's volume, 60 · 60 · 20 = 72000.
///
/// The sheet covers its opening once, 625π − 4 · 9π = 589π. A ten-sided piece's cut lands on a small
/// island, whose first cells there are about 1:10, and the smooth start shears them until they
/// overlap: opened, it no longer does.
#[test]
fn four_islands_in_a_round_pocket_fill_as_two_pieces() {
    crate::test_corpus::rig_fixes();
    let block = make_box([0.0; 3], [60.0, 60.0, 20.0]).unwrap();
    let cutter = prism(&circle([30.0, 30.0], 25.0, 25.0, 0.0), 15.0);
    let mut body = boolean(block, cutter, BooleanOp::Subtract)
        .unwrap()
        .unwrap();
    for (x, y) in [(42.0, 30.0), (30.0, 42.0), (18.0, 30.0), (30.0, 18.0)] {
        let island = prism(&circle([x, y], 20.0, 3.0, 0.0), 15.0);
        body = boolean(body, island, BooleanOp::Union).unwrap().unwrap();
    }
    let rec = body.to_record().unwrap().0;
    let picked = edges_where(&rec, |p| {
        (p[2] - 20.0).abs() < 1e-9
            && ((p[0] - 30.0).powi(2) + (p[1] - 30.0).powi(2)).sqrt() < 25.0 + 1e-6
    });
    let loops = rim_loops(&rec, &picked).unwrap();
    assert_eq!(loops.holes.len(), 4);
    let opening = FillRim {
        holes: loops.holes.clone(),
        ..rim(&body, &loops.rim)
    };
    let made = fill(&opening, true).unwrap();
    let s = &made.filled.start;
    let layout = s.layout();
    assert_eq!(layout.family, Family::Pieces(4));
    assert!(layout.corners.is_empty());
    assert_eq!(layout.regions.len(), 28);
    let mut inner = layout.inner.clone();
    inner.sort_unstable();
    assert_eq!(inner, [4, 4, 4, 4, 4, 4, 4, 6, 6, 8, 8]);
    assert_eq!(valences(s), [6, 6, 8, 8]);
    let index: i64 = layout
        .inner
        .iter()
        .map(|&v| 4 - i64::try_from(v).unwrap())
        .sum();
    assert_eq!(index, 4 * (1 - 4));
    assert_eq!(s.plan.spans, 3);
    assert_eq!(s.sides.len(), 5);
    assert!(s.plan.runs.iter().all(|r| r.closed));
    assert_start(s);
    assert_attaches(&made.filled);
    assert_closes(&made, &body, &picked, 72000.0);
    assert_covers(&made, body.tolerance().unwrap(), 589.0 * PI);
}

/// Loops picked together are an opening with holes only where the
/// kernel's nesting shows it, seen along the rim's vector area: every two outlines apart, each hole
/// held by the rim's outline and by no other's.
/// - Two round holes far apart in a plate 60 × 30 × 5, their top rims picked together: neither
///   outline holds the other, so they are separate openings, refused naming a point of each, with
///   the tip to fill each on its own.
/// - A tube's top and bottom rims (a square of 20, 10 apart): seen down the tube their outlines are
///   one square, so the nesting cannot place them: refused, naming a point of each, with the tip.
/// - A square tube 40 × 40 (walls 5 thick, open along z) with a hole of radius 8 through its
///   x = 40 wall and one of radius 4 through its x = 0 wall, about the same line, their outer rims
///   picked together: seen along x the small rim lies inside the large one, but 40 deep against a
///   rim 16 wide: not one shallow opening, refused with the tip to fill each on its own.
/// - A saddle rim, the four lines from (10, −10, −10) by (10, 10, 10), (−10, 10, −10) and
///   (−10, −10, 10) (the straight edges of the saddle z = xy/10), and an octagonal hole of radius 3
///   about the axis at z = 0 walked the same way round: the saddle's vector area is (0, 0, 400), so
///   seen down z it is the square and the hole lies inside it, clear of it: a rim and its hole, the
///   hole to be walked the other way round. Read only: no body here has the saddle for a rim, and
///   a rim with one hole is filled as the pocket's ring is.
#[test]
fn picked_loops_are_a_rim_with_holes_only_where_the_nesting_shows_it() {
    crate::test_corpus::rig_fixes();
    // two holes far apart
    let mut plate = make_box([0.0, 0.0, -5.0], [60.0, 30.0, 5.0]).unwrap();
    for x in [15.0, 45.0] {
        let drill = make_cylinder([x, 15.0, -10.0], 5.0, 20.0).unwrap();
        plate = boolean(plate, drill, BooleanOp::Subtract).unwrap().unwrap();
    }
    let rec = plate.to_record().unwrap().0;
    let picked = edges_where(&rec, |p| {
        p[2].abs() < 1e-9
            && [15.0, 45.0]
                .iter()
                .any(|&x| (((p[0] - x).powi(2) + (p[1] - 15.0).powi(2)).sqrt() - 5.0).abs() < 1e-9)
    });
    let refused = rim_loops(&rec, &picked).unwrap_err();
    assert!(
        matches!(&refused, Error::Declined { words, .. }
            if words.contains("separate openings")
                && words.contains("lies outside the loop through")
                && words.contains("fill each on its own")),
        "{refused:?}"
    );
    // a tube's two rims
    let (tube, _) = rim_of(&polygon(&[
        [0.0, 0.0],
        [20.0, 0.0],
        [20.0, 20.0],
        [0.0, 20.0],
    ]));
    let rec = tube.to_record().unwrap().0;
    let level = |v: u32| rec.vertices[v as usize].point[2];
    let flat: Vec<usize> = (0..rec.edges.len())
        .filter(|&e| {
            let [a, b] = rec.edges[e].vertices;
            (level(a) - level(b)).abs() < 5.0
        })
        .collect();
    assert_eq!(flat.len(), 8, "the tube's two rims");
    let refused = rim_loops(&rec, &flat).unwrap_err();
    assert!(
        matches!(&refused, Error::Declined { words, .. }
            if words.contains("cannot tell")
                && words.contains("fill each loop on its own")
                && words.contains(", 0.0]")
                && words.contains(", -10.0]")),
        "{refused:?}"
    );
    // holes on opposite walls of a tube
    let block = make_box([0.0; 3], [40.0, 40.0, 60.0]).unwrap();
    let bore = make_box([5.0, 5.0, -1.0], [30.0, 30.0, 62.0]).unwrap();
    let mut tube = boolean(block, bore, BooleanOp::Subtract).unwrap().unwrap();
    for (x, r) in [(33.0, 8.0), (-1.0, 4.0)] {
        let drill_profile: Vec<Profile> = [0.0, PI]
            .map(|a| Profile::Arc {
                center: [x, 20.0, 30.0],
                axis: [1.0, 0.0, 0.0],
                reference: [0.0, 1.0, 0.0],
                radius: r,
                start: a,
                end: a + PI,
            })
            .to_vec();
        let drill = extrude(
            &drill_profile,
            [1.0, 0.0, 0.0],
            8.0,
            0.0,
            DraftCorner::Round,
            true,
        )
        .unwrap();
        tube = boolean(tube, drill, BooleanOp::Subtract).unwrap().unwrap();
    }
    let rec = tube.to_record().unwrap().0;
    let rims = edges_where(&rec, |p| {
        let off = ((p[1] - 20.0).powi(2) + (p[2] - 30.0).powi(2)).sqrt();
        ((p[0] - 40.0).abs() < 1e-9 && (off - 8.0).abs() < 1e-9)
            || (p[0].abs() < 1e-9 && (off - 4.0).abs() < 1e-9)
    });
    let refused = rim_loops(&rec, &rims).unwrap_err();
    assert!(
        matches!(&refused, Error::Declined { words, .. }
            if words.contains("not one shallow opening")
                && words.contains("fill each on its own")),
        "{refused:?}"
    );
    // a saddle rim with a hole
    let line = |a: [f64; 3], b: [f64; 3]| {
        NurbsCurve::new(
            vec![
                CPoint::new(a[0], a[1], a[2], 1.0),
                CPoint::new(b[0], b[1], b[2], 1.0),
            ],
            1,
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap()
    };
    let closed = |p: &[[f64; 3]]| -> Vec<NurbsCurve> {
        (0..p.len())
            .map(|i| line(p[i], p[(i + 1) % p.len()]))
            .collect()
    };
    let saddle = closed(&[
        [10.0, -10.0, -10.0],
        [10.0, 10.0, 10.0],
        [-10.0, 10.0, -10.0],
        [-10.0, -10.0, 10.0],
    ]);
    let octagon: Vec<[f64; 3]> = (0..8)
        .map(|k| {
            let (s, c) = det::sin_cos(PI * f64::from(k) / 4.0);
            [3.0 * c, 3.0 * s, 0.0]
        })
        .collect();
    let hole = closed(&octagon);
    let loops: Vec<Vec<(&NurbsCurve, bool)>> = vec![
        saddle.iter().map(|c| (c, true)).collect(),
        hole.iter().map(|c| (c, true)).collect(),
    ];
    assert_eq!(
        loop_nesting(&loops, None).unwrap(),
        Nesting::Holes {
            outer: 0,
            reversed: vec![false, true]
        }
    );
}

/// The rim edge of `chain` on `body` nearest `p` (the test finds the edge a mark is on as the app
/// names it), by the kernel's closest point on each.
fn edge_nearest(body: &Body, chain: &[(usize, bool)], p: [f64; 3]) -> usize {
    let (_, order) = body.to_record().unwrap();
    chain
        .iter()
        .map(|&(e, _)| {
            let d = body
                .edge_closest_point(&order, e, p)
                .unwrap()
                .unwrap()
                .distance;
            (d, e)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .unwrap()
        .1
}

/// A mark of class `class` at `p` on the rim edge of `chain` nearest it.
fn mark(body: &Body, chain: &[(usize, bool)], p: [f64; 3], class: Class) -> RimMark {
    RimMark {
        edge: edge_nearest(body, chain, p),
        at: p,
        class,
    }
}

/// A window (a smooth rounded rectangle in a cylinder, filled as an O-grid of four star
/// points placed by arc length) with corners marked at its four bends, filled at G1 and joined:
/// each mark, where the rim runs on smoothly, is a turn of the grid (the module notes, step 2), so
/// the O-grid's four split points are on the marks, a star point inside each bend. The window:
/// the cylinder of radius 25 about z cut by a bar across x whose profile is the rectangle
/// y ∈ [5, 45], z ∈ [60, 160] with corners of radius 10, so the rim is its eight smooth pieces on
/// the cylinder (two lines along z at y = 5, four corner pieces, two arcs over the top at z = 60
/// and 160); each bend's mark is its corner piece's middle, the profile's corner at 45°
/// (y = 15 − 5√2, z 5√2 in from the end) on the cylinder, `x = ±√(25² − y²)`.
///
/// **What is asserted.** The O-grid with its split points on the four marks; the seam within the
/// kernel's angle floor; the fill continuing the face as the curved windows' test bounds it (no
/// sampled point past the radius plus a tenth of the window's sagitta, `25 + 20/10`); the body
/// valid (no flat corner: test #1 failed on all four corner faces when the bends were made region
/// corners). The four stars, one in each bend's quarter, are mirror images across x = 0 at
/// rounding (the window's record is mirror-symmetric across x: the boolean builds its two halves
/// alike, measured 7·10⁻¹² here) and across z = 110 within 0.05, the scale a person sees on a
/// window 100 long: the record is mirror-symmetric across z only to the fits of its intersection
/// curves
/// (measured 0.010 here, 4·10⁻⁴ already in the start).
///
/// The marks' refusals ride on it: a mark on an edge of the cylinder off the rim, and two marks on
/// one point. Neither changes the body.
#[test]
fn corners_marked_where_a_window_runs_on_smoothly_turn_its_o_grid() {
    crate::test_corpus::rig_fixes();
    let tube_side = |s: &Surface| matches!(s, Surface::Cylinder { frame, .. } if frame.x_axis[2].abs() < 1e-9 && frame.y_axis[2].abs() < 1e-9);
    let line = |a: [f64; 2], b: [f64; 2]| Profile::Line {
        start: [-40.0, a[0], a[1]],
        end: [-40.0, b[0], b[1]],
    };
    let corner = |y: f64, z: f64, a: f64| arc_about_x([-40.0, y, z], 10.0, a, a + PI / 2.0);
    let bar = bar_across_x(&[
        corner(15.0, 150.0, 0.0),
        line([5.0, 150.0], [5.0, 70.0]),
        corner(15.0, 70.0, PI / 2.0),
        line([15.0, 60.0], [35.0, 60.0]),
        corner(35.0, 70.0, PI),
        line([45.0, 70.0], [45.0, 150.0]),
        corner(35.0, 150.0, 1.5 * PI),
        line([35.0, 160.0], [15.0, 160.0]),
    ]);
    let (sheet, chain) = window_sheet(
        make_cylinder([0.0; 3], 25.0, 220.0).unwrap(),
        bar,
        &tube_side,
        &|p: [f64; 3]| p[1] > 0.0 && p[2] > 20.0 && p[2] < 200.0,
    );
    let before = sheet.to_record().unwrap().0;
    let plain = fill_start(&rim(&sheet, &chain)).unwrap();
    assert_eq!(plain.layout().family, Family::OGrid);
    assert_eq!(valences(&plain), [3, 3, 3, 3]);
    let s = 5.0 * 2f64.sqrt();
    let y = 15.0 - s;
    let x = (625.0 - y * y).sqrt();
    let bends = [
        [x, y, 60.0 + 10.0 - s],
        [-x, y, 60.0 + 10.0 - s],
        [x, y, 150.0 + s],
        [-x, y, 150.0 + s],
    ];
    let marks: Vec<RimMark> = bends
        .iter()
        .map(|&p| mark(&sheet, &chain, p, Class::Corner))
        .collect();
    let made = fill(
        &FillRim {
            order: 1,
            marks: marks.clone(),
            ..rim(&sheet, &chain)
        },
        true,
    )
    .unwrap();
    assert!(made.join && !made.glued.is_empty());
    let s = &made.filled.start;
    assert_eq!(s.layout().family, Family::OGrid);
    assert!(s.layout().corners.is_empty());
    assert_eq!(valences(s), [3, 3, 3, 3]);
    // the split points on the marks: each on a vertex, the bend's point on the rim
    let on: Vec<[f64; 3]> = s
        .layout()
        .splits
        .iter()
        .map(|sp| {
            let (e, along) = s.links[sp.vertex.expect("a split point on a mark's vertex")];
            vertex_of_link(&s.record, e, along)
        })
        .collect();
    // the vertex is the mark's point on the rim's edge, which the boolean fitted to the two
    // surfaces' intersection: a thousandth tells the four bends (15 or more apart)
    let near = |p: &[f64; 3], q: &[f64; 3]| (0..3).all(|i| (p[i] - q[i]).abs() < 1e-3);
    for b in &bends {
        assert_eq!(on.iter().filter(|p| near(p, b)).count(), 1, "{b:?}: {on:?}");
    }
    for seam in &made.filled.sheet.seams {
        assert!(
            seam.angle <= solidcore::geom::tol::ANG_TOL_RAD,
            "the fill meets the face at {}°",
            seam.angle.to_degrees()
        );
    }
    let mut farthest = 0.0f64;
    for f in &made.filled.sheet.faces {
        // within the surface's own domain, as the curved windows' test samples
        let [[a0, a1], [b0, b1]] = f.rect;
        let [[du0, du1], [dv0, dv1]] = f.surface.domain();
        let [u0, u1, v0, v1] = [a0.max(du0), a1.min(du1), b0.max(dv0), b1.min(dv1)];
        for i in 0..=12 {
            for j in 0..=12 {
                let (p, _, _) = f.surface.derivs([at(u0, u1, i), at(v0, v1, j)]).unwrap();
                farthest = farthest.max((p.x * p.x + p.y * p.y).sqrt());
            }
        }
    }
    assert!(
        farthest <= 25.0 + 0.1 * 20.0,
        "the fill reaches {farthest} from the cylinder's axis, past 25 + 20 / 10"
    );
    // one star inside each bend, the four mirror images of each other
    let points = made.filled.sheet.cage.points();
    let stars: Vec<[f64; 3]> = made
        .filled
        .sheet
        .cage
        .star_points()
        .iter()
        .map(|x| {
            let p = points[x.point];
            [p.x, p.y, p.z]
        })
        .collect();
    assert_eq!(stars.len(), 4);
    let quarter = |p: &[f64; 3]| (p[0] > 0.0, p[2] > 110.0);
    for b in &bends {
        let inside = stars.iter().filter(|p| quarter(p) == quarter(b)).count();
        assert_eq!(inside, 1, "{b:?}: {stars:?}");
    }
    let off = |m: [f64; 3]| {
        stars
            .iter()
            .map(|q| (0..3).map(|i| (q[i] - m[i]).abs()).fold(0.0f64, f64::max))
            .fold(f64::INFINITY, f64::min)
    };
    for p in &stars {
        assert!(off([-p[0], p[1], p[2]]) < 1e-9, "{p:?} across x: {stars:?}");
        assert!(
            off([p[0], p[1], 220.0 - p[2]]) < 0.05,
            "{p:?} across z = 110: {stars:?}"
        );
    }
    let check = made.body.check(crate::check::CheckLevel::All).unwrap();
    assert!(check.is_valid(), "{check}");
    // a mark off the rim: on the cylinder's bottom circle
    let (rec, _) = sheet.to_record().unwrap();
    let bottom = edges_where(&rec, |p| p[2].abs() < 1e-6)[0];
    let off = RimMark {
        edge: bottom,
        at: [25.0, 0.0, 0.0],
        class: Class::Corner,
    };
    let refused = fill_start(&FillRim {
        marks: vec![marks[0], off],
        ..rim(&sheet, &chain)
    })
    .unwrap_err();
    assert!(
        matches!(&refused, Error::Declined { words, .. }
            if words.contains("is not on the rim") && words.contains("click on the rim")),
        "{refused:?}"
    );
    // two marks on one point
    let refused = fill_start(&FillRim {
        marks: vec![marks[0], marks[1], marks[0]],
        ..rim(&sheet, &chain)
    })
    .unwrap_err();
    assert!(
        matches!(&refused, Error::Declined { words, .. }
            if words.contains("fall on one point of the rim") && words.contains("remove one")),
        "{refused:?}"
    );
    assert_eq!(
        sheet.to_record().unwrap().0,
        before,
        "the body is not changed"
    );
}

/// Marks that make a layout. At vertices: a regular hexagon of radius 10
/// (six corners of 120°, a fan of six round a star of valence 6) with its vertices at (±10, 0)
/// marked straight has four corners, one chart and no star point, on its own loop (no cut).
///
/// Inside an edge, joined: a square island of side 8 about the middle of the pocket of
/// [`a_pocket_round_an_island_fills_as_a_ring`], with a corner marked at the middle of its side
/// along y = 16, and a straight mark a third along the pocket's side from (10, 10) to (30, 10).
/// A corner marked where the island runs on straight is a turn of the grid (the module notes, step
/// 2), which a ring takes as an end, as it takes a corner: two region corners of 90° there (every
/// ring point has r = 2), not a flat one. Unmarked, the
/// island's four corners are its ends and the ring has four regions; marked, the corner mark cuts
/// its side on the copy the fill is laid out on (the island five links, the pocket's rim its own
/// four: the straight mark cuts nothing) and is a fifth end on its vertex, so the ring has five
/// regions, every island end on a vertex. Joined, the opening is closed as without marks (the
/// whole block's 32000), the mark is one vertex of the result (the sheet's seam end there adds
/// none), the marked side is in pieces, and the composed history takes every piece from its own
/// edge of the target.
#[test]
fn marks_on_a_rim_are_loop_vertices_of_their_class() {
    crate::test_corpus::rig_fixes();
    let hexagon: Vec<[f64; 2]> = (0..6)
        .map(|k| {
            let (s, c) = det::sin_cos(f64::from(k) * PI / 3.0);
            [10.0 * c, 10.0 * s]
        })
        .collect();
    let (body, chain) = rim_of(&polygon(&hexagon));
    let plain = fill_start(&rim(&body, &chain)).unwrap();
    assert_eq!(plain.layout().family, Family::Fan(6));
    assert_eq!(valences(&plain), [6]);
    let straight = [[10.0, 0.0, 0.0], [-10.0, 0.0, 0.0]]
        .map(|p| mark(&body, &chain, p, Class::Straight))
        .to_vec();
    let s = fill_start(&FillRim {
        marks: straight,
        ..rim(&body, &chain)
    })
    .unwrap();
    assert_eq!(s.layout().family, Family::OneChart);
    assert!(valences(&s).is_empty());
    assert_eq!(s.links, chain, "marks on vertices cut nothing");

    let square = [[16.0, 16.0], [24.0, 16.0], [24.0, 24.0], [16.0, 24.0]];
    let (body, picked) = pocket_round(&polygon_at(&square, 20.0));
    let target = body.to_record().unwrap().0;
    let loops = rim_loops(&target, &picked).unwrap();
    let island = &loops.holes[0];
    assert_eq!(island.len(), 4);
    let opening = FillRim {
        holes: loops.holes.clone(),
        ..rim(&body, &loops.rim)
    };
    let plain = fill_start(&opening).unwrap();
    assert_eq!(plain.layout().family, Family::Ring);
    assert_eq!(plain.layout().regions.len(), 4);
    let at = [20.0, 16.0, 20.0];
    let marked_side = edge_nearest(&body, island, at);
    let marks = vec![
        mark(&body, island, at, Class::Corner),
        mark(
            &body,
            &loops.rim,
            [10.0 + 20.0 / 3.0, 10.0, 20.0],
            Class::Straight,
        ),
    ];
    let made = fill(
        &FillRim {
            marks,
            ..opening.clone()
        },
        true,
    )
    .unwrap();
    assert_eq!(
        body.to_record().unwrap().0,
        target,
        "the target is not changed"
    );
    let s = &made.filled.start;
    assert_eq!(s.links.len(), 4 + 5);
    assert_eq!(
        &s.links[..4],
        loops.rim.as_slice(),
        "the straight mark cuts nothing"
    );
    let layout = s.layout();
    assert_eq!(layout.family, Family::Ring);
    assert_eq!(layout.regions.len(), 5);
    assert_eq!(ends_on(layout, 1), (5, 5), "the island's ends");
    assert_attaches(&made.filled);
    assert_closes(&made, &body, &picked, 32000.0);
    let rec = made.body.to_record().unwrap().0;
    let on = rec
        .vertices
        .iter()
        .filter(|v| (0..3).all(|i| (v.point[i] - at[i]).abs() < 1e-9))
        .count();
    assert_eq!(on, 1, "one vertex at the mark");
    let (_, list) = made.pieces.iter().find(|(x, _)| *x == marked_side).unwrap();
    assert!(list.len() >= 2, "{list:?}");
    for (e, list) in &made.pieces {
        for &r in list {
            assert_eq!(made.history.edges[r], [*e]);
        }
    }
}

/// A flat opening: its name, its outline, its island and its area.
type Opening = (&'static str, Vec<Profile>, Option<Vec<Profile>>, f64);

/// Flat openings whose smooth start folds, each with its area: two L's, the second with arms about
/// eight times as long as wide, a round opening with a round island near its side, and a hexagon
/// with one off its middle. Lines at z = 20, islands from there down.
fn folding_openings() -> Vec<Opening> {
    let l = |w: f64, h: f64, x: f64, y: f64| {
        let rim = [[5.0, 5.0], [w, 5.0], [w, y], [x, y], [x, h], [5.0, h]];
        let area = (w - 5.0) * (y - 5.0) + (x - 5.0) * (h - y);
        (polygon_at(&rim, 20.0), None, area)
    };
    let hexagon: Vec<[f64; 2]> = (0..6)
        .map(|k| {
            let (s, c) = det::sin_cos(PI * f64::from(k) / 3.0);
            [30.0 + 24.0 * c, 30.0 + 24.0 * s]
        })
        .collect();
    let island = |x: f64, y: f64, r: f64| Some(circle([x, y], 20.0, r, 0.0));
    let wide = l(45.0, 43.0, 17.0, 15.0);
    let slim = l(53.0, 29.0, 13.0, 11.0);
    vec![
        ("an L", wide.0, wide.1, wide.2),
        ("a slim L", slim.0, slim.1, slim.2),
        (
            "round an island near the side",
            circle([30.0, 30.0], 20.0, 25.0, 0.0),
            island(46.0, 34.0, 4.0),
            PI * (625.0 - 16.0),
        ),
        (
            "a hexagon round an island",
            polygon_at(&hexagon, 20.0),
            island(38.0, 34.0, 5.0),
            864.0 * 3f64.sqrt() - 25.0 * PI,
        ),
    ]
}

/// A flat fill lies in its opening once, at Touch and at Tangent: its area is the opening's. The
/// smooth start alone runs back over itself in each of these ([`folding_openings`]), which leaves
/// the rim, the seams and the solid's volume right, so only the area shows it. The L's take the
/// rim's own inner corner too: the cage rounds it, and the attachment puts the sharp one back.
#[test]
fn a_flat_fill_covers_its_opening_once() {
    crate::test_corpus::rig_fixes();
    for (name, outline, island, area) in folding_openings() {
        let block = make_box([0.0; 3], [60.0, 60.0, 20.0]).unwrap();
        let mut body = boolean(block, prism(&outline, 10.0), BooleanOp::Subtract)
            .unwrap()
            .unwrap();
        if let Some(i) = &island {
            body = boolean(body, prism(i, 15.0), BooleanOp::Union)
                .unwrap()
                .unwrap();
        }
        let rec = body.to_record().unwrap().0;
        let inside = |x: f64| (1.0..59.0).contains(&x);
        let picked = edges_where(&rec, |p| {
            (p[2] - 20.0).abs() < 1e-9 && inside(p[0]) && inside(p[1])
        });
        let loops = rim_loops(&rec, &picked).unwrap();
        for order in [0, 1] {
            let opening = FillRim {
                holes: loops.holes.clone(),
                spans: 3,
                order,
                ..rim(&body, &loops.rim)
            };
            let made = fill(&opening, true).unwrap_or_else(|e| panic!("{name}, G{order}: {e:?}"));
            println!("{name}, G{order}");
            assert_covers(&made, body.tolerance().unwrap(), area);
            assert_attaches(&made.filled);
            assert!(made.filled.sheet.turned_over.is_none());
        }
    }
}

/// A flat face with a hole, or an L, replaced: the new sheet covers it once, as a fill of the same
/// opening does, and lies on it.
#[test]
fn a_flat_face_replaced_is_covered_once() {
    crate::test_corpus::rig_fixes();
    for (name, outline, hole, area) in folding_openings() {
        let mut body = prism(&outline, 10.0);
        if let Some(h) = &hole {
            body = boolean(body, prism(h, 15.0), BooleanOp::Subtract)
                .unwrap()
                .unwrap();
        }
        let rec = body.to_record().unwrap().0;
        let on_top = |f: usize| {
            face_vertices(&rec, f)
                .iter()
                .all(|&v| (rec.vertices[v as usize].point[2] - 20.0).abs() < 1e-9)
        };
        let face = (0..rec.faces.len()).find(|&f| on_top(f)).unwrap();
        let made = replace(&ReplaceFace {
            body: &body,
            face,
            order: Some(0),
            orders: Vec::new(),
            spans: 3,
            degree: 3,
        })
        .unwrap_or_else(|e| panic!("{name}: {e:?}"));
        println!("{name}");
        assert_covers(&made.fill, body.tolerance().unwrap(), area);
        assert!(made.fit.worst < 1e-9, "{name}: {:?}", made.fit);
        assert_eq!(made.fit.folded, 0, "{name}");
    }
}
