//! A control-net edit of one face of a multi-face body (u81): a capped cylinder's or cone's side
//! face with a CV of its top row moved, the cap that shares that row's edge following, the body
//! still closed, and its faces and edges still where they were in the record. A box's top with
//! a corner raised, its vertical edge following. Two lofted panels sewn along an edge: the
//! points of the seam tied across it, moving together, and a seam whose rows have other knots
//! refused by name. A rebuild of faces in place (`edit_faces`): each edge freed, shared, held
//! or followed, or the rebuild refused naming the edge. A wall split along a parameter line: each
//! piece on a surface of its own.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::float_cmp
)]

use solidcore::nurbs::srf_deviation::patch_points;
use solidcore::nurbs::srf_rebuild::{knots_onto, uniform_on};
use solidcore_ops::continuity::ContinuityTolerances;
use solidcore_ops::stitch::{open_edges, sew};
use solidcore_ops::surface_cvs::{
    edit_faces, face_net, falloff_weight, move_face_cvs, move_face_net, own_surfaces,
    parameter_line, past_parameter_line, tied_points, Direction, EdgeKind, EditLimits, EditRefusal,
    EditReport, FacePoint, FaceRebuild, Falloff, LineRefusal, Net, NetRefusal, OwnSurfaces, Picks,
    SeamMismatch, Shape, EDIT_MAX_SAMPLES, REBUILD_MAX_SAMPLES,
};
use solidcore_ops::sweep::{extrude, loft, Curve as Curve3, DraftCorner};
use solidcore_ops::trim::{split_face_along_line, split_face_by_curves};
use solidcore_ops::{
    blend_ordered, make_box, make_cone, make_cylinder, Blend, BlendOptions, Body, CheckLevel,
    Corners, Error,
};
use solidcore_record::brep::{Brep, Curve, Curve2, Edge, Loop, Shell, Surface};

/// The record of `body`.
fn record(body: &Body) -> Brep {
    body.to_record().unwrap().0
}

/// The index of the face on a cylinder or cone (the side).
fn side(r: &Brep) -> usize {
    r.faces
        .iter()
        .position(|f| matches!(f.surface, Surface::Cylinder { .. } | Surface::Cone { .. }))
        .expect("a side face")
}

/// The CV of the side's net at height `z` farthest along +y (a joint of its quarter arcs, off
/// the seam at +x) and the CVs on either side of it along its row, moved by `delta` together:
/// the three move as one, so the arcs' tangents at the joint stay one line and the surface keeps
/// its G1 continuity there.
fn joint_moves(net: &Net, z: f64, delta: [f64; 3]) -> Vec<((usize, usize), [f64; 3])> {
    let at = |(i, j): (usize, usize)| net.points[i * net.cols + j];
    let (i, j) = (0..net.rows)
        .flat_map(|i| (0..net.cols).map(move |j| (i, j)))
        .filter(|&p| (at(p)[2] - z).abs() < 1e-9)
        .max_by(|&a, &b| at(a)[1].total_cmp(&at(b)[1]))
        .expect("a CV at that height");
    assert!(i > 0 && i + 1 < net.rows, "the joint is inside its row");
    [(i - 1, j), (i, j), (i + 1, j)]
        .into_iter()
        .map(|p| {
            let q = at(p);
            (p, [q[0] + delta[0], q[1] + delta[1], q[2] + delta[2]])
        })
        .collect()
}

/// Each edge's uses as (face, loop, position), sorted.
fn uses(e: &Edge) -> Vec<(u32, u32, u32)> {
    let mut u: Vec<_> = e
        .uses
        .iter()
        .map(|u| (u.face, u.r#loop, u.position))
        .collect();
    u.sort_unstable();
    u
}

/// The edited body: valid, a closed manifold solid, its record the same faces (each on the
/// same kind of surface but the edited one, on a spline) and the same edges, each used by the
/// same faces at the same loop positions.
fn holds_its_record(before: &Brep, after: &Brep, edited: usize) -> Body {
    assert_eq!(after.faces.len(), before.faces.len());
    assert_eq!(after.edges.len(), before.edges.len());
    assert_eq!(after.vertices.len(), before.vertices.len());
    for (i, (a, b)) in before.faces.iter().zip(&after.faces).enumerate() {
        if i == edited {
            assert!(
                matches!(
                    b.surface,
                    Surface::Spline { .. } | Surface::RationalSpline { .. }
                ),
                "{:?}",
                b.surface
            );
        } else {
            assert_eq!(
                std::mem::discriminant(&a.surface),
                std::mem::discriminant(&b.surface),
                "face {i}"
            );
        }
        assert_eq!(a.loops.len(), b.loops.len(), "face {i}");
    }
    for (i, (a, b)) in before.edges.iter().zip(&after.edges).enumerate() {
        assert_eq!(uses(a), uses(b), "edge {i}");
    }
    let (body, _) = Body::from_record(after, false).unwrap();
    // every test of a closed solid facing out but the kinks a CV edit makes, the rule the edit
    // itself is held to: a circle's net is G1 at its joints only while the points around each
    // joint stay in line, which moving one row's points breaks at the next joints (the same
    // edit of a one-face sheet kinks it the same way)
    body.check_solid_allowing_kinks().unwrap();
    body
}

#[test]
fn a_cylinder_side_cv_moved_in_its_caps_plane_takes_the_cap_along() {
    let cylinder = make_cylinder([0.0, 0.0, 0.0], 2.0, 5.0).unwrap();
    let before = record(&cylinder);
    let f = side(&before);
    let net = face_net(&before, f).unwrap();
    assert_eq!(net.rows * net.cols, net.points.len());
    // the top row's joint at +y pulled out by 1, in the top cap's plane z = 5
    let moves = joint_moves(&net, 5.0, [0.0, 1.0, 0.0]);
    let after = move_face_cvs(&before, f, &moves).unwrap();
    let body = holds_its_record(&before, &after, f);
    // the moved CVs are the edited face's
    let moved = face_net(&after, f).unwrap();
    for &((i, j), to) in &moves {
        assert_eq!(moved.points[i * moved.cols + j], to);
    }
    // the side bulges out at the top and the cap grows with it: more material
    let v0 = std::f64::consts::PI * 4.0 * 5.0;
    let v = body.volume(1e-6).unwrap();
    assert!(v > v0 + 1e-3, "{v} {v0}");
}

#[test]
fn a_cylinder_side_cv_moved_out_of_its_caps_plane_is_refused_in_words() {
    let cylinder = make_cylinder([0.0, 0.0, 0.0], 2.0, 5.0).unwrap();
    let before = record(&cylinder);
    let f = side(&before);
    let net = face_net(&before, f).unwrap();
    let refused = move_face_cvs(&before, f, &joint_moves(&net, 5.0, [0.0, 0.0, 1.0]));
    assert!(
        matches!(&refused, Err(Error::Unsupported(why)) if why.contains("plane")),
        "{refused:?}"
    );
}

/// A move of the bottom row rebuilds the bottom cap only: the top cap and its edge stay as they
/// were.
#[test]
fn a_bottom_row_move_leaves_the_top_cap_as_it_is() {
    let cylinder = make_cylinder([0.0, 0.0, 0.0], 2.0, 5.0).unwrap();
    let before = record(&cylinder);
    let f = side(&before);
    let net = face_net(&before, f).unwrap();
    let after = move_face_cvs(&before, f, &joint_moves(&net, 0.0, [0.0, 0.5, 0.0])).unwrap();
    holds_its_record(&before, &after, f);
    // the cap on the top edge (z = 5), and that edge
    let top = |r: &Brep| {
        let e = r
            .edges
            .iter()
            .position(|e| {
                r.vertices[e.vertices[0] as usize].point[2] == 5.0 && e.vertices[0] == e.vertices[1]
            })
            .expect("the top circle");
        let cap = r.edges[e]
            .uses
            .iter()
            .map(|u| u.face as usize)
            .find(|&n| n != f)
            .expect("the top cap");
        (e, cap)
    };
    let (e, cap) = top(&before);
    assert_eq!(top(&after), (e, cap));
    assert_eq!(before.edges[e], after.edges[e]);
    assert_eq!(before.faces[cap], after.faces[cap]);
}

#[test]
fn a_cone_side_cv_moved_in_its_caps_plane_takes_the_cap_along() {
    let cone = make_cone([0.0, 0.0, 0.0], 3.0, 1.0, 4.0).unwrap();
    let before = record(&cone);
    let f = side(&before);
    let net = face_net(&before, f).unwrap();
    let after = move_face_cvs(&before, f, &joint_moves(&net, 4.0, [0.0, 0.5, 0.0])).unwrap();
    holds_its_record(&before, &after, f);
}

/// The whole top row moved across in its plane (`move_face_net`): the top circle moves without
/// a kink, the cap with it, and the body passes every check.
#[test]
fn the_top_row_moved_across_takes_its_cap_without_a_kink() {
    let cylinder = make_cylinder([0.0, 0.0, 0.0], 2.0, 5.0).unwrap();
    let before = record(&cylinder);
    let f = side(&before);
    let net = face_net(&before, f).unwrap();
    let at = |n: usize| net.points[n][2];
    // the top row: its side's index, along u or along v
    let top = if (0..net.cols).all(|j| at((net.rows - 1) * net.cols + j) == 5.0) {
        Picks::Rows(vec![net.rows - 1])
    } else if (0..net.rows).all(|i| at(i * net.cols + net.cols - 1) == 5.0) {
        Picks::Columns(vec![net.cols - 1])
    } else {
        panic!("no top row in {net:?}")
    };
    let after = move_face_net(&before, f, &top, [0.5, 0.0, 0.0], None).unwrap();
    let body = holds_its_record(&before, &after, f);
    let report = body.check(CheckLevel::Geometry).unwrap();
    assert!(report.is_valid(), "{}", report.text);
}

/// Every line edge of `r` runs from its start vertex to its end vertex: no gap at a corner.
fn lines_reach_their_vertices(r: &Brep) {
    for (i, e) in r.edges.iter().enumerate() {
        if let Curve::Line { start, end } = e.curve {
            let [a, b] = e.vertices.map(|v| r.vertices[v as usize].point);
            let at = |t: f64| -> [f64; 3] {
                std::array::from_fn(|k| start[k] + t * (end[k] - start[k]))
            };
            let [t0, t1] = e.interval;
            for (p, v) in [(at(t0), a), (at(t1), b)] {
                for k in 0..3 {
                    assert!((p[k] - v[k]).abs() <= r.tolerance, "edge {i}: {p:?} {v:?}");
                }
            }
        }
    }
}

/// The face of `r` whose edges all have both ends at height `z`.
fn face_at_height(r: &Brep, z: f64) -> usize {
    r.faces
        .iter()
        .position(|f| {
            let Some(Loop::Edges { edges }) = f.loops.first() else {
                return false;
            };
            edges.iter().all(|u| {
                r.edges[u.edge as usize]
                    .vertices
                    .iter()
                    .all(|&v| r.vertices[v as usize].point[2] == z)
            })
        })
        .expect("a face at that height")
}

/// The `(row, column)` of the point of `net` at `p`.
fn index_of(net: &Net, p: [f64; 3]) -> (usize, usize) {
    let n = net
        .points
        .iter()
        .position(|&q| q == p)
        .unwrap_or_else(|| panic!("no CV at {p:?} in {net:?}"));
    (n / net.cols, n % net.cols)
}

/// The top of a prism on the quadrilateral (0, 0), (4, 0), (t, t), (0, 4), 1 high: its Coons
/// spline is the bilinear patch of the four corners, whose normal component at (t, t) is the
/// cross product of its two sides there, `(t, t - 4) x (t - 4, t) = 8t - 16`. A dart (t below 2)
/// folds at its reflex corner however close t is to 2, where a grid inside the box misses the
/// fold (t = 1.95 was built and its edit came out with the wrong sign of volume, found by SCX's
/// truth catalogue); a convex outline (t above 2) folds nowhere and keeps its net.
#[test]
fn a_darts_coons_patch_folding_at_its_reflex_corner_is_refused_and_a_convex_one_is_not() {
    let top_of = |t: f64| {
        let corners = [
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [t, t, 0.0],
            [0.0, 4.0, 0.0],
        ];
        let outline: Vec<Curve3> = (0..4)
            .map(|i| Curve3::Line {
                start: corners[i],
                end: corners[(i + 1) % 4],
            })
            .collect();
        let prism = extrude(
            &outline,
            [0.0, 0.0, 1.0],
            1.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap();
        let r = record(&prism);
        let top = face_at_height(&r, 1.0);
        (r, top)
    };
    for t in [1.5, 1.95, 1.99] {
        let (r, top) = top_of(t);
        match face_net(&r, top) {
            Err(Error::Unsupported(why)) => assert!(why.contains("folds"), "t {t}: {why}"),
            other => panic!("t {t}: the folded patch must be refused, got {other:?}"),
        }
    }
    for t in [2.05, 2.5, 3.0] {
        let (r, top) = top_of(t);
        let net = face_net(&r, top).unwrap_or_else(|e| panic!("t {t}: {e}"));
        assert_eq!(net.points.len(), net.rows * net.cols, "t {t}");
    }
}

/// A box's top face with a corner CV raised along the box's vertical edge there (the corner gap
/// #16577 left): the two top edges at the corner tilt within their walls, and the vertical edge
/// between those walls runs on to the raised corner. The body stays a valid closed solid, its
/// volume the box's and the bilinear top's: the corner's rise times a quarter of the top's area.
#[test]
fn a_box_corner_raised_takes_its_vertical_edge_along() {
    let b = make_box([0.0, 0.0, 0.0], [2.0, 3.0, 4.0]).unwrap();
    let before = record(&b);
    let top = face_at_height(&before, 4.0);
    let net = face_net(&before, top).unwrap();
    let corner = index_of(&net, [0.0, 0.0, 4.0]);
    let after = move_face_cvs(&before, top, &[(corner, [0.0, 0.0, 5.0])]).unwrap();
    lines_reach_their_vertices(&after);
    let body = holds_its_record(&before, &after, top);
    let report = body.check(CheckLevel::Geometry).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    let v = body.volume(1e-9).unwrap();
    assert!((v - (24.0 + 1.5)).abs() < 1e-6, "{v}");
}

/// Every corner of a prism's flat end moved on its own, and all of them together, for a triangle
/// and a quadrilateral drawn from each of their corners: up as a control-point move, down as an
/// Edit Face field. A triangle's net has two of its points at the corner its loop starts at, one
/// side of its box collapsed there; the prism's upright edge at that corner was left behind, and
/// the body refused as no closed solid.
///
/// The end stays the bilinear patch of its corners, so a corner's rise adds the rise times the
/// integral of its weight over the end. For a triangle that is a third of the area. For a
/// quadrilateral the patch's Jacobian is the bilinear blend of its corners' cross products `J`,
/// and the integral is `(4 J + 2 J_next + 2 J_previous + J_opposite) / 36`.
#[test]
fn every_corner_of_a_flat_triangle_or_quadrilateral_takes_its_upright_edge_along() {
    use solidcore::nurbs::offset_field::Locks;
    use solidcore_ops::surface_cvs::{field_face, field_of_moves};
    let height = 4.0;
    let triangle = vec![[0.0, 0.0], [6.0, 0.0], [1.0, 5.0]];
    let quadrilateral = vec![[0.0, 0.0], [6.0, 0.0], [7.0, 5.0], [1.0, 4.0]];
    for outline in [triangle, quadrilateral] {
        let count = outline.len();
        for first in 0..count {
            let corners: Vec<[f64; 2]> = (0..count).map(|k| outline[(first + k) % count]).collect();
            let cross = |i: usize| {
                let (o, a, b) = (
                    corners[i % count],
                    corners[(i + 1) % count],
                    corners[(i + count - 1) % count],
                );
                (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0])
            };
            let share = |i: usize| {
                if count == 3 {
                    cross(i) / 6.0
                } else {
                    (4.0 * cross(i) + 2.0 * cross(i + 1) + 2.0 * cross(i + 3) + cross(i + 2)) / 36.0
                }
            };
            let area: f64 = (0..count).map(share).sum();
            let sides: Vec<Curve3> = (0..count)
                .map(|i| {
                    let (a, b) = (corners[i], corners[(i + 1) % count]);
                    Curve3::Line {
                        start: [a[0], a[1], 0.0],
                        end: [b[0], b[1], 0.0],
                    }
                })
                .collect();
            let up = [0.0, 0.0, 1.0];
            let prism = extrude(&sides, up, height, 0.0, DraftCorner::Curvature, true).unwrap();
            let before = record(&prism);
            // each corner alone, then all of them
            let mut picks: Vec<Vec<usize>> = (0..count).map(|i| vec![i]).collect();
            picks.push((0..count).collect());
            for z in [0.0, height] {
                let face = face_at_height(&before, z);
                let net = face_net(&before, face).unwrap();
                for pick in &picks {
                    let points: Vec<((usize, usize), [f64; 3])> = net
                        .points
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| {
                            pick.iter()
                                .any(|&i| near(**p, [corners[i][0], corners[i][1], z], 1e-9))
                        })
                        .map(|(n, p)| ((n / net.cols, n % net.cols), *p))
                        .collect();
                    for by in [0.5, -0.5] {
                        let what = format!("{corners:?} at {z}: {pick:?} by {by}");
                        let after = if by > 0.0 {
                            let to: Vec<_> = points
                                .iter()
                                .map(|&(at, [x, y, z])| (at, [x, y, z + by]))
                                .collect();
                            move_face_cvs(&before, face, &to)
                        } else {
                            let moves: Vec<_> =
                                points.iter().map(|&(at, _)| (at, [0.0, 0.0, by])).collect();
                            let field =
                                field_of_moves(&before, face, &moves, Locks::default()).unwrap();
                            field_face(&before, face, &field)
                        }
                        .unwrap_or_else(|e| panic!("{what}: {e}"));
                        lines_reach_their_vertices(&after);
                        let body = holds_its_record(&before, &after, face);
                        let rise: f64 = pick.iter().map(|&i| by * share(i)).sum();
                        let want = area * height + if z > 0.0 { rise } else { -rise };
                        let v = body.volume(1e-9).unwrap();
                        assert!((v - want).abs() <= 1e-6 * want, "{what}: {v} {want}");
                    }
                }
            }
        }
    }
}

/// The corner two points of a flat triangle's net lie on, moved by an Edit Face field, on
/// triangles whose sizes left those two points a few 1e-9 or less apart while flat faces' nets
/// were not exact: the field moves each point by itself, the upright edge followed one of them, and
/// the body was refused. Up and down, at both ends of the prism, from each corner the loop can
/// start at: a corner's rise adds a third of the area times it.
#[test]
fn a_flat_triangle_s_corner_moves_whatever_its_sizes() {
    use solidcore::nurbs::offset_field::Locks;
    use solidcore_ops::surface_cvs::{field_face, field_of_moves};
    let height = 40.0;
    for outline in [
        [[0.0, 0.0], [60.0, 0.0], [0.0, 47.7]],
        [[0.0, 0.0], [33.3, 7.1], [12.9, 41.7]],
        [[-3.7, 1.9], [17.3, -8.3], [9.1, 23.9]],
        [[0.1, 0.2], [2.7, 0.3], [0.4, 1.9]],
        [[1.1, 2.3], [613.7, 48.9], [271.3, 519.7]],
    ] {
        for first in 0..3 {
            let corners: [[f64; 2]; 3] = std::array::from_fn(|k| outline[(first + k) % 3]);
            let [a, b, c] = corners;
            let area = ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) / 2.0;
            let sides: Vec<Curve3> = [(a, b), (b, c), (c, a)]
                .into_iter()
                .map(|(p, q)| Curve3::Line {
                    start: [p[0], p[1], 0.0],
                    end: [q[0], q[1], 0.0],
                })
                .collect();
            let up = [0.0, 0.0, 1.0];
            let prism = extrude(&sides, up, height, 0.0, DraftCorner::Curvature, true).unwrap();
            let before = record(&prism);
            for z in [0.0, height] {
                let face = face_at_height(&before, z);
                let net = face_net(&before, face).unwrap();
                for corner in corners {
                    let here: Vec<((usize, usize), [f64; 3])> = net
                        .points
                        .iter()
                        .enumerate()
                        .filter(|(_, p)| near(**p, [corner[0], corner[1], z], 1e-7))
                        .map(|(n, p)| ((n / net.cols, n % net.cols), *p))
                        .collect();
                    for by in [0.125, -0.125] {
                        let what = format!("{corners:?} at {z}: {corner:?} by {by}");
                        let moves: Vec<_> =
                            here.iter().map(|&(at, _)| (at, [0.0, 0.0, by])).collect();
                        let field =
                            field_of_moves(&before, face, &moves, Locks::default()).unwrap();
                        let after = field_face(&before, face, &field)
                            .unwrap_or_else(|e| panic!("{what}: {e}"));
                        lines_reach_their_vertices(&after);
                        let body = holds_its_record(&before, &after, face);
                        let rise = if z > 0.0 { by } else { -by } * area / 3.0;
                        let want = area * height + rise;
                        let v = body.volume(1e-9).unwrap();
                        assert!((v - want).abs() <= 1e-6 * want, "{what}: {v} {want}");
                    }
                }
            }
        }
    }
}

/// A 2 x 3 x 1 box's top corner CV moved down to z = -3, through the bottom: the top's bilinear
/// patch crosses the bottom face there, so the body would no longer bound a solid (it measured no
/// volume and failed the kernel's pointer test before moves were gated). The move is refused
/// with the test it fails, as a rebuild that turns a solid inside out is (one rule in the splice
/// both take).
#[test]
fn a_box_corner_pushed_through_its_bottom_is_refused() {
    let b = make_box([0.0, 0.0, 0.0], [2.0, 3.0, 1.0]).unwrap();
    let before = record(&b);
    let top = face_at_height(&before, 1.0);
    let net = face_net(&before, top).unwrap();
    let corner = index_of(&net, [0.0, 0.0, 1.0]);
    match move_face_cvs(&before, top, &[(corner, [0.0, 0.0, -3.0])]) {
        Err(e) => assert!(e.not_solid_test().is_some(), "{e:?}"),
        Ok(_) => panic!("a corner pushed through the bottom was kept"),
    }
    // moved down to z = 0.5, within the box, it is kept, and the box stays a solid
    let after = move_face_cvs(&before, top, &[(corner, [0.0, 0.0, 0.5])]).unwrap();
    let (body, _) = Body::from_record(&after, false).unwrap();
    body.check_solid().unwrap();
}

/// Whether `p` is within `tol` of `q` in each coordinate.
fn near(p: [f64; 3], q: [f64; 3], tol: f64) -> bool {
    (0..3).all(|k| (p[k] - q[k]).abs() <= tol)
}

/// A box with its top front edge rounded: the top's corner at the round raised along the box's
/// left wall. The round's end arc on that wall ends at the moved vertex, but it is not a line
/// between planar faces (it bounds the round's cylinder), so it cannot run on to the vertex: the
/// edit is refused naming that arc.
#[test]
fn a_corner_raised_where_a_round_ends_is_refused_naming_the_round_s_arc() {
    let b = make_box([0.0, 0.0, 0.0], [2.0, 3.0, 4.0]).unwrap();
    let r = 0.5;
    // the top front edge: the line at y = 0, z = 4, by its record index
    let (before, order) = b.to_record().unwrap();
    let front = before
        .edges
        .iter()
        .position(|e| {
            e.vertices.iter().all(|&v| {
                let p = before.vertices[v as usize].point;
                p[1] == 0.0 && p[2] == 4.0
            })
        })
        .expect("the top front edge");
    blend_ordered(
        &b,
        &order,
        Blend::Round,
        &[front],
        &[r],
        &[],
        Corners::Filled,
        BlendOptions::default(),
    )
    .unwrap();
    let before = record(&b);
    let tol = before.tolerance;
    // the top: the planar face whose vertices are all at z = 4
    let top = before
        .faces
        .iter()
        .enumerate()
        .position(|(n, f)| {
            matches!(
                f.surface,
                Surface::Plane { .. } | Surface::PlaneThrough { .. }
            ) && before
                .edges
                .iter()
                .filter(|e| e.uses.iter().any(|u| u.face as usize == n))
                .all(|e| {
                    e.vertices
                        .iter()
                        .all(|&v| (before.vertices[v as usize].point[2] - 4.0).abs() <= tol)
                })
        })
        .expect("the top");
    // the round's arc on the left wall x = 0: from the top's corner (0, r, 4) down to (0, 0, 4 - r)
    let corner_at = [0.0, r, 4.0];
    let arc = before
        .edges
        .iter()
        .position(|e| {
            !matches!(e.curve, Curve::Line { .. })
                && e.vertices
                    .iter()
                    .any(|&v| near(before.vertices[v as usize].point, corner_at, tol))
        })
        .expect("the round's arc at the corner");
    let net = face_net(&before, top).unwrap();
    let corner = (0..net.points.len())
        .find(|&n| near(net.points[n], corner_at, tol))
        .map(|n| (n / net.cols, n % net.cols))
        .expect("the top's corner point");
    let refused = move_face_cvs(&before, top, &[(corner, [0.0, r, 5.0])]);
    assert!(
        matches!(refused, Err(Error::EdgeLeftBehind { edge }) if edge == arc),
        "{refused:?}, the arc is edge {arc}"
    );
}

/// A cubic along x at height `y`, through four control points (their heights `z`), as a Bezier.
fn cubic(y: f64, z: [f64; 4]) -> Curve3 {
    Curve3::Nurbs {
        degree: 3,
        points: (0..4).map(|i| [i as f64, y, z[i], 1.0]).collect(),
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    }
}

/// The seam's cubic, at `y = 1`.
fn seam_curve() -> Curve3 {
    cubic(1.0, [0.0, 0.5, -0.5, 0.0])
}

/// Two panels lofted at quadratic across their three sections (`y` 0 to 1, then 1 to 2), the
/// second starting with `seam` (the first ends with the seam's cubic), sewn along it; with the
/// sewn record, its open edges and the seam edge's record index.
fn sewn_panels(seam: Curve3) -> (Brep, Vec<usize>, usize) {
    let a = loft(
        &[
            vec![cubic(0.0, [0.0; 4])],
            vec![cubic(0.5, [0.2, 0.0, 0.0, 0.2])],
            vec![seam_curve()],
        ],
        2,
        false,
    )
    .unwrap();
    let b = loft(
        &[
            vec![seam],
            vec![cubic(1.5, [0.0, 0.3, 0.3, 0.0])],
            vec![cubic(2.0, [0.0; 4])],
        ],
        2,
        false,
    )
    .unwrap();
    let sewn = sew(&[&a, &b], 1e-6).unwrap();
    let r = record(&sewn.body);
    assert_eq!(r.faces.len(), 2);
    let shared: Vec<usize> = (0..r.edges.len())
        .filter(|&e| r.edges[e].uses.len() == 2)
        .collect();
    let [seam] = shared[..] else {
        panic!("one shared edge: {shared:?}")
    };
    (r, sewn.open_edges, seam)
}

/// The net point of `net` at `(row, column)`.
fn at(net: &Net, (i, j): (usize, usize)) -> [f64; 3] {
    net.points[i * net.cols + j]
}

/// The tied-points call lists the seam once, every point of its row paired with the point of
/// the other face's row at the same place, each point once.
#[test]
fn the_tied_points_of_two_sewn_panels_pair_their_seam_rows() {
    let (r, _, seam) = sewn_panels(seam_curve());
    let tied = tied_points(&r).unwrap();
    assert_eq!(tied.len(), 1, "{tied:?}");
    let t = &tied[0];
    assert_eq!(t.edge, seam);
    let pairs = t.ties.as_ref().unwrap();
    assert_eq!(pairs.len(), 4);
    let nets = t.faces.map(|f| face_net(&r, f).unwrap());
    let mut seen: Vec<FacePoint> = Vec::new();
    for [p, q] in pairs {
        assert_eq!([p.face, q.face], t.faces);
        let (a, b) = (
            at(&nets[0], (p.row, p.column)),
            at(&nets[1], (q.row, q.column)),
        );
        for k in 0..3 {
            assert!((a[k] - b[k]).abs() <= r.tolerance, "{a:?} {b:?}");
        }
        assert_eq!(a[1], 1.0, "on the seam: {a:?}");
        assert!(!seen.contains(p) && !seen.contains(q));
        seen.extend([*p, *q]);
    }
}

/// A seam point of one panel raised: the other panel's twin rises with it, the seam stays shut
/// (the same open edges, the seam still one edge of both faces) and the body is valid.
#[test]
fn a_seam_point_raised_moves_both_panels() {
    let (before, open, seam) = sewn_panels(seam_curve());
    let tied = tied_points(&before).unwrap();
    let [p, q] = tied[0].ties.as_ref().unwrap()[1];
    let net = face_net(&before, p.face).unwrap();
    let mut to = at(&net, (p.row, p.column));
    to[2] += 0.75;
    let after = move_face_cvs(&before, p.face, &[((p.row, p.column), to)]).unwrap();
    assert_eq!(after.faces.len(), 2);
    assert_eq!(after.edges.len(), before.edges.len());
    for (a, b) in before.edges.iter().zip(&after.edges) {
        assert_eq!(uses(a), uses(b));
    }
    assert_eq!(
        at(&face_net(&after, p.face).unwrap(), (p.row, p.column)),
        to
    );
    let twin = at(&face_net(&after, q.face).unwrap(), (q.row, q.column));
    for k in 0..3 {
        assert!(
            (twin[k] - to[k]).abs() <= before.tolerance,
            "{twin:?} {to:?}"
        );
    }
    let (body, _) = Body::from_record(&after, false).unwrap();
    assert_eq!(open_edges(&body).unwrap(), open);
    assert!(!open.contains(&seam));
    let report = body.check(CheckLevel::Geometry).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    // the same edit by a soft move of that point
    let soft = move_face_net(
        &before,
        p.face,
        &Picks::Cvs(vec![(p.row, p.column)]),
        [0.0, 0.0, 0.75],
        None,
    )
    .unwrap();
    let twin = at(&face_net(&soft, q.face).unwrap(), (q.row, q.column));
    for k in 0..3 {
        assert!(
            (twin[k] - to[k]).abs() <= before.tolerance,
            "{twin:?} {to:?}"
        );
    }
}

/// A point inside one panel (its middle section's, off the seam): only that face changes.
#[test]
fn an_inner_point_of_one_panel_moves_that_panel_alone() {
    let (before, _, seam) = sewn_panels(seam_curve());
    let f = before.edges[seam].uses[0].face as usize;
    let other = 1 - f;
    let net = face_net(&before, f).unwrap();
    let inner = (1, 1);
    assert!(net.rows > 2 && net.cols > 2, "{net:?}");
    let mut to = at(&net, inner);
    to[2] += 0.5;
    let after = move_face_cvs(&before, f, &[(inner, to)]).unwrap();
    assert_eq!(after.faces[other], before.faces[other]);
    assert_eq!(after.edges, before.edges);
    assert_ne!(after.faces[f], before.faces[f]);
}

/// The second panel starts on the seam's cubic with a knot inserted at its middle: the same
/// curve, so the panels sew, but their rows along the seam have other knots. Raising a seam point
/// is refused naming the seam.
#[test]
fn panels_whose_seam_rows_have_other_knots_are_refused_naming_the_seam() {
    // the seam's cubic [0, 0.5, -0.5, 0] at x = 0..3 with u = 1/2 inserted: each new point halfway
    // between two old ones
    let halved = Curve3::Nurbs {
        degree: 3,
        points: vec![
            [0.0, 1.0, 0.0, 1.0],
            [0.5, 1.0, 0.25, 1.0],
            [1.5, 1.0, 0.0, 1.0],
            [2.5, 1.0, -0.25, 1.0],
            [3.0, 1.0, 0.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0],
    };
    let (before, open, seam) = sewn_panels(halved);
    assert!(!open.contains(&seam), "the panels sew along the seam");
    let tied = tied_points(&before).unwrap();
    assert_eq!(tied.len(), 1);
    assert!(
        matches!(tied[0].ties, Err(SeamMismatch::KnotCount { .. })),
        "{tied:?}"
    );
    let f = tied[0].faces[0];
    let net = face_net(&before, f).unwrap();
    let on_seam = (0..net.points.len())
        .find(|&n| net.points[n][1] == 1.0)
        .map(|n| (n / net.cols, n % net.cols))
        .expect("a seam point");
    let mut to = at(&net, on_seam);
    to[2] += 0.5;
    let refused = move_face_cvs(&before, f, &[(on_seam, to)]);
    assert!(
        matches!(refused, Err(Error::SeamMismatch { edge, .. }) if edge == seam),
        "{refused:?}"
    );
}

/// A soft move of panel `a`'s point next to the seam, its falloff reaching the seam row: the
/// seam row moves by its weight, the other panel's twins move with it so the seam stays shut,
/// and the other panel's points off the seam stay where they were (the falloff does not cross
/// the seam yet, so the seam is not kept tangent).
#[test]
fn a_falloff_edit_by_a_seam_keeps_it_shut_and_stops_there() {
    let (before, open, seam) = sewn_panels(seam_curve());
    let tied = tied_points(&before).unwrap();
    let pairs = tied[0].ties.as_ref().unwrap();
    let [fa, fb] = tied[0].faces;
    let (net_a, net_b) = (
        face_net(&before, fa).unwrap(),
        face_net(&before, fb).unwrap(),
    );
    // a's seam row: one row index or one column index; the pick its inner neighbour of the
    // second seam point, one index step from it
    let [p, _] = pairs[1];
    let along_rows = pairs.iter().all(|[a, _]| a.row == p.row);
    let inward = |i: usize| if i == 0 { 1 } else { i - 1 };
    let pick = if along_rows {
        (inward(p.row), p.column)
    } else {
        (p.row, inward(p.column))
    };
    let falloff = Some(Falloff {
        radius: 1,
        shape: Shape::Linear,
    });
    let delta = [0.0, 0.0, 0.5];
    let after = move_face_net(&before, fa, &Picks::Cvs(vec![pick]), delta, falloff).unwrap();
    let (moved_a, moved_b) = (face_net(&after, fa).unwrap(), face_net(&after, fb).unwrap());
    // the seam point one step from the pick moved by that step's weight, and its twin with it
    let w = falloff_weight(falloff, 1);
    assert!(w > 0.0 && w < 1.0, "{w}");
    let was = at(&net_a, (p.row, p.column));
    let want: [f64; 3] = std::array::from_fn(|k| was[k] + w * delta[k]);
    assert!(near(
        at(&moved_a, (p.row, p.column)),
        want,
        before.tolerance
    ));
    // every seam point and its twin are still one
    for [x, y] in pairs {
        let (q, t) = (
            at(&moved_a, (x.row, x.column)),
            at(&moved_b, (y.row, y.column)),
        );
        assert!(near(q, t, before.tolerance), "{q:?} {t:?}");
    }
    let (body, _) = Body::from_record(&after, false).unwrap();
    assert_eq!(open_edges(&body).unwrap(), open);
    assert!(!open.contains(&seam));
    // b's points off the seam (its inner row and its far row) did not move
    let on_seam: Vec<(usize, usize)> = pairs.iter().map(|[_, y]| (y.row, y.column)).collect();
    for i in 0..net_b.rows {
        for j in 0..net_b.cols {
            if !on_seam.contains(&(i, j)) {
                assert_eq!(at(&moved_b, (i, j)), at(&net_b, (i, j)), "({i}, {j})");
            }
        }
    }
}

/// The continuity a rebuild keeps in these tests: 0.001 mm, 1° (in radians, as a literal: ops
/// computes no trigonometry), and loose higher orders.
fn keep() -> ContinuityTolerances {
    ContinuityTolerances {
        gap_mm: 1e-3,
        angle_rad: 0.017_453_292_519_943_295,
        curvature_per_mm: 1e-2,
        curvature_change_per_mm2: 1e-1,
        curvature_change_rate_per_mm3: 1.0,
    }
}

/// A rebuild of face `face` of `r` to the degrees and spans `with` gives from the face's own net.
fn rebuild_as(
    r: &Brep,
    face: usize,
    with: impl Fn(&Net) -> ([usize; 2], [usize; 2]),
) -> FaceRebuild {
    let (degree, spans) = with(&face_net(r, face).unwrap());
    FaceRebuild {
        face,
        degree,
        spans,
    }
}

/// The face's own degrees and spans (a refit into its own space).
fn own(net: &Net) -> ([usize; 2], [usize; 2]) {
    (
        net.degree,
        [net.rows - net.degree[0], net.cols - net.degree[1]],
    )
}

/// The kind each edge of a report took, by edge.
fn kinds(report: &EditReport) -> Vec<(usize, EdgeKind)> {
    report.edges.iter().map(|e| (e.edge, e.kind)).collect()
}

/// A lofted panel refitted into its own space comes back itself: its bound is rounding, its net
/// the same shape, its four edges free, and its record valid with every index in place.
#[test]
fn a_lone_panel_rebuilt_into_its_own_space_is_itself() {
    let a = record(
        &loft(
            &[
                vec![cubic(0.0, [0.0; 4])],
                vec![cubic(0.5, [0.2, 0.0, 0.0, 0.2])],
                vec![seam_curve()],
            ],
            2,
            false,
        )
        .unwrap(),
    );
    let asked = rebuild_as(&a, 0, own);
    let limits = EditLimits {
        tolerance: 1e-9,
        keep: Some(keep()),
    };
    let (after, report) = edit_faces(&a, &[asked], &limits).unwrap();
    assert_eq!(report.faces.len(), 1);
    let f = report.faces[0];
    assert!(f.bound < 1e-12, "{f:?}");
    assert_eq!(f.before, f.after);
    assert_eq!(report.edges.len(), 4, "{report:?}");
    assert!(report
        .edges
        .iter()
        .all(|e| e.kind == EdgeKind::Free && e.moved_at_most == f.bound));
    assert_eq!(after.faces.len(), a.faces.len());
    assert_eq!(after.edges.len(), a.edges.len());
    Body::from_record(&after, false).unwrap();
}

/// solidcraft#32569's review: a cancelled rebuild is a cancel, not a refusal of the faces. The
/// lone panel rebuilt under a cancelled token stops with `Cancelled`, passed on as the edit's
/// failure (which the application reads as stopped work), and the same rebuild with no token is
/// made; its free edges measure no angle (an edge of one face).
#[test]
fn a_cancelled_rebuild_is_a_cancel() {
    use solidcore_ops::cancel::{within, CancelToken};
    let a = record(
        &loft(
            &[
                vec![cubic(0.0, [0.0; 4])],
                vec![cubic(0.5, [0.2, 0.0, 0.0, 0.2])],
                vec![seam_curve()],
            ],
            2,
            false,
        )
        .unwrap(),
    );
    let asked = rebuild_as(&a, 0, own);
    let limits = EditLimits {
        tolerance: 1e-9,
        keep: None,
    };
    let token = CancelToken::new();
    token.cancel();
    let stopped = within(&token, || edit_faces(&a, &[asked], &limits));
    assert_eq!(
        stopped.map(|_| ()),
        Err(EditRefusal::Failed(Error::Cancelled))
    );
    let (_, report) = edit_faces(&a, &[asked], &limits).unwrap();
    assert!(report.edges.iter().all(|e| e.angle_after_deg.is_none()));
}

/// A panel's bilinear refit is no closer than its bend: refused with the certified bound it
/// reached; a looser tolerance takes the same refit, its corners where they were.
#[test]
fn a_rebuild_past_its_tolerance_is_refused_with_its_bound() {
    let a = record(
        &loft(
            &[
                vec![cubic(0.0, [0.0; 4])],
                vec![cubic(0.5, [0.2, 0.0, 0.0, 0.2])],
                vec![seam_curve()],
            ],
            2,
            false,
        )
        .unwrap(),
    );
    let bilinear = FaceRebuild {
        face: 0,
        degree: [1, 1],
        spans: [1, 1],
    };
    let tight = EditLimits {
        tolerance: 1e-6,
        keep: None,
    };
    let refused = edit_faces(&a, &[bilinear], &tight);
    assert!(
        matches!(refused, Err(EditRefusal::PastTolerance { face: 0, bound }) if bound > 1e-6),
        "{refused:?}"
    );
    let loose = EditLimits {
        tolerance: 10.0,
        keep: None,
    };
    let (after, report) = edit_faces(&a, &[bilinear], &loose).unwrap();
    assert_eq!(report.faces[0].after.count, [2, 2]);
    let (was, now) = (face_net(&a, 0).unwrap(), face_net(&after, 0).unwrap());
    for corner in [
        (0, 0),
        (was.rows - 1, 0),
        (0, was.cols - 1),
        (was.rows - 1, was.cols - 1),
    ] {
        let p = at(&was, corner);
        assert!(
            now.points.iter().any(|q| near(p, *q, 1e-12)),
            "{p:?} in {now:?}"
        );
    }
}

/// Bad arguments and budgets are refused before anything is read, each by name; a box's face
/// is refused by its kind.
#[test]
fn a_rebuild_s_arguments_are_refused_before_it_runs() {
    let (r, _, _) = sewn_panels(seam_curve());
    let ok = FaceRebuild {
        face: 0,
        degree: [3, 2],
        spans: [1, 1],
    };
    let limits = EditLimits {
        tolerance: 1.0,
        keep: None,
    };
    let argument = |got: Result<(Brep, EditReport), EditRefusal>| {
        assert!(matches!(got, Err(EditRefusal::Argument(_))), "{got:?}");
    };
    argument(edit_faces(&r, &[], &limits));
    argument(edit_faces(&r, &[ok, ok], &limits));
    for degree in [[0, 2], [3, 17]] {
        argument(edit_faces(&r, &[FaceRebuild { degree, ..ok }], &limits));
    }
    argument(edit_faces(
        &r,
        &[FaceRebuild {
            spans: [0, 1],
            ..ok
        }],
        &limits,
    ));
    argument(edit_faces(
        &r,
        &[FaceRebuild {
            spans: [4094, 1],
            ..ok
        }],
        &limits,
    ));
    for tolerance in [f64::NAN, -1.0, 0.0, -0.0, f64::INFINITY] {
        argument(edit_faces(
            &r,
            &[ok],
            &EditLimits {
                tolerance,
                keep: None,
            },
        ));
    }
    let many = FaceRebuild {
        spans: [1000, 1000],
        ..ok
    };
    assert!(matches!(
        edit_faces(&r, &[many], &limits),
        Err(EditRefusal::TooManySamples { max, .. }) if max == 1 << 20
    ));
    // each face within its budget, the call past its own (decided before any face is read)
    let wide = FaceRebuild {
        spans: [250, 250],
        ..ok
    };
    let five: Vec<FaceRebuild> = (0..5).map(|face| FaceRebuild { face, ..wide }).collect();
    assert!(matches!(
        edit_faces(&r, &five, &limits),
        Err(EditRefusal::TooManySamples { max, .. }) if max == EDIT_MAX_SAMPLES
    ));
    let boxed = record(&make_box([0.0; 3], [1.0, 2.0, 3.0]).unwrap());
    assert_eq!(
        edit_faces(&boxed, &[ok], &limits),
        Err(EditRefusal::Net {
            face: 0,
            why: NetRefusal::NotSpline { kind: "plane" }
        })
    );
}

/// Two sewn panels rebuilt together share their seam: one degree and span count along it on
/// both, its rows one curve's (tied again), each panel within its bound; the open edges free.
#[test]
fn sewn_panels_rebuilt_together_share_their_seam() {
    let (r, open, seam) = sewn_panels(seam_curve());
    let limits = EditLimits {
        tolerance: 1e-9,
        keep: Some(keep()),
    };
    let both = [rebuild_as(&r, 0, own), rebuild_as(&r, 1, own)];
    let (after, report) = edit_faces(&r, &both, &limits).unwrap();
    assert!(
        kinds(&report).contains(&(seam, EdgeKind::Inner)),
        "{report:?}"
    );
    for e in &open {
        assert!(
            kinds(&report).contains(&(*e, EdgeKind::Free)),
            "{e}: {report:?}"
        );
    }
    let tied = tied_points(&after).unwrap();
    assert!(
        tied.iter().any(|t| t.edge == seam && t.ties.is_ok()),
        "{tied:?}"
    );
    Body::from_record(&after, false).unwrap();
}

/// solidcraft#32569's review: an edge follows a neighbour no edit gave only where the kernel
/// proves it on that neighbour's surface within the body's tolerance, not within the edge's own
/// stored tolerance. The seam of two sewn panels given a loose tolerance of 1 mm, one panel
/// rebuilt as a quadratic along it (which cannot hold the cubic seam, so the seam moves off the
/// other panel by more than the body's tolerance), is still refused naming the seam.
#[test]
fn a_loose_edge_tolerance_does_not_let_an_edge_leave_its_neighbour() {
    let (mut r, _, seam) = sewn_panels(seam_curve());
    r.edges[seam].tolerance = 1.0;
    let net = face_net(&r, 0).unwrap();
    let k = usize::from(net.degree[0] != 3);
    let mut degree = net.degree;
    degree[k] = 2;
    let limits = EditLimits {
        tolerance: 1.0,
        keep: None,
    };
    let quadratic = FaceRebuild {
        face: 0,
        degree,
        spans: [2, 2],
    };
    assert_eq!(
        edit_faces(&r, &[quadratic], &limits).map(|_| ()),
        Err(EditRefusal::HeldEdge {
            edge: seam,
            neighbour: 1
        })
    );
}

/// One sewn panel rebuilt alone: a target that refines its seam's cubic holds the seam exactly
/// (the edge untouched, its neighbour's surface too); a quadratic target, which cannot, is
/// refused naming the seam and the panel it would leave; two panels with other span counts along
/// their seam are refused naming the seam.
#[test]
fn a_panel_rebuilt_alone_holds_its_seam_or_names_it() {
    let (r, _, seam) = sewn_panels(seam_curve());
    let net = face_net(&r, 0).unwrap();
    // the direction along the seam: the cubic sections'
    let k = usize::from(net.degree[0] != 3);
    let other = 1 - k;
    let limits = EditLimits {
        tolerance: 1.0,
        keep: None,
    };
    let mut degree = net.degree;
    let mut spans = [1, 1];
    spans[other] = 2;
    spans[k] = 2;
    let refining = FaceRebuild {
        face: 0,
        degree,
        spans,
    };
    let (after, report) = edit_faces(&r, &[refining], &limits).unwrap();
    let held = report.edges.iter().find(|e| e.edge == seam).unwrap();
    assert_eq!((held.kind, held.moved_at_most), (EdgeKind::Held, 0.0));
    assert_eq!(after.edges[seam].curve, r.edges[seam].curve);
    assert_eq!(after.faces[1].surface, r.faces[1].surface);
    Body::from_record(&after, false).unwrap();
    // a quadratic along the seam cannot hold the cubic, and the panel beside is no plane
    degree[k] = 2;
    let refused = edit_faces(
        &r,
        &[FaceRebuild {
            face: 0,
            degree,
            spans,
        }],
        &limits,
    );
    assert_eq!(
        refused.map(|_| ()),
        Err(EditRefusal::HeldEdge {
            edge: seam,
            neighbour: 1
        })
    );
    // both panels, other span counts along the seam
    let first = FaceRebuild {
        face: 0,
        degree: net.degree,
        spans,
    };
    let mut wider = spans;
    wider[k] = 3;
    let second = rebuild_as(&r, 1, |n| {
        let mut s = [n.rows - n.degree[0], n.cols - n.degree[1]];
        let along = usize::from(n.degree[0] != 3);
        s[along] = wider[k];
        (n.degree, s)
    });
    assert_eq!(
        edit_faces(&r, &[first, second], &limits).map(|_| ()),
        Err(EditRefusal::SpansDiffer {
            edge: seam,
            faces: [0, 1]
        })
    );
}

/// A wavy wall: a cubic arch in z = 0 closed by a line, extruded 2 up and capped.
fn wavy_wall() -> Brep {
    let wave = Curve3::Nurbs {
        degree: 3,
        points: vec![
            [0.0, 0.0, 0.0, 1.0],
            [1.0, 2.0, 0.0, 1.0],
            [3.0, 2.0, 0.0, 1.0],
            [4.0, 0.0, 0.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    };
    let back = Curve3::Line {
        start: [4.0, 0.0, 0.0],
        end: [0.0, 0.0, 0.0],
    };
    record(
        &extrude(
            &[wave, back],
            [0.0, 0.0, 1.0],
            2.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap(),
    )
}

/// The wall's spline face, by its record index.
fn wall_face(r: &Brep) -> usize {
    r.faces
        .iter()
        .position(|f| matches!(f.surface, Surface::Spline { .. }))
        .expect("a spline wall")
}

/// Two cubic waves from (0, 0) to (4, 0), one arching to y = 1.5 and one to y = -1.5, extruded 2
/// up and capped: two spline walls meeting at two vertical edges, each wall's bottom and top on
/// a cap's plane.
fn two_waves() -> Brep {
    let wave = |y: f64, from: f64, to: f64| Curve3::Nurbs {
        degree: 3,
        points: vec![
            [from, 0.0, 0.0, 1.0],
            [from + (to - from) / 4.0, 2.0 * y, 0.0, 1.0],
            [to - (to - from) / 4.0, 2.0 * y, 0.0, 1.0],
            [to, 0.0, 0.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    };
    record(
        &extrude(
            &[wave(1.5, 0.0, 4.0), wave(-1.5, 4.0, 0.0)],
            [0.0, 0.0, 1.0],
            2.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap(),
    )
}

/// solidcraft#32569's review: two walls rebuilt together into their own spaces hold every cap
/// edge exactly and share each vertical edge, whose ends are the held rows' corners: the two
/// walls' rows there are one curve's, every point the same. With one wall's corner at (4, 0, 0)
/// moved a nanometre (within the body's tolerance), the held rows of the two walls put that
/// vertical edge's end at two points, and the edit is refused naming the edge and the walls
/// rather than giving the walls two rows there.
#[test]
fn walls_rebuilt_together_share_their_held_corners_or_name_the_edge() {
    let r = two_waves();
    let walls: Vec<usize> = (0..r.faces.len())
        .filter(|&f| matches!(r.faces[f].surface, Surface::Spline { .. }))
        .collect();
    assert_eq!(walls.len(), 2);
    let both =
        |r: &Brep| -> Vec<FaceRebuild> { walls.iter().map(|&f| rebuild_as(r, f, own)).collect() };
    let limits = EditLimits {
        tolerance: 1e-9,
        keep: None,
    };
    let (after, report) = edit_faces(&r, &both(&r), &limits).unwrap();
    let k = kinds(&report);
    let inner: Vec<usize> = k
        .iter()
        .filter(|(_, kind)| *kind == EdgeKind::Inner)
        .map(|&(e, _)| e)
        .collect();
    assert_eq!(inner.len(), 2, "{report:?}");
    assert_eq!(
        k.iter().filter(|(_, kind)| *kind == EdgeKind::Held).count(),
        4,
        "{report:?}"
    );
    let tied = tied_points(&after).unwrap();
    for e in &inner {
        assert!(
            tied.iter().any(|t| t.edge == *e && t.ties.is_ok()),
            "{e}: {tied:?}"
        );
    }
    Body::from_record(&after, false).unwrap();
    // one wall's corner at (4, 0, 0) a nanometre along x
    let mut moved = r.clone();
    let Surface::Spline { points, .. } = &mut moved.faces[walls[1]].surface else {
        panic!("a spline wall")
    };
    let corner = points
        .iter_mut()
        .flatten()
        .find(|p| near(**p, [4.0, 0.0, 0.0], 1e-12))
        .expect("a corner at (4, 0, 0)");
    corner[0] += 1e-9;
    match edit_faces(&moved, &both(&moved), &limits) {
        Err(EditRefusal::CornerHeld { edge, faces }) => {
            assert!(inner.contains(&edge), "{edge}");
            assert_eq!(faces, [walls[0], walls[1]]);
        }
        other => panic!("{:?}", other.map(|_| ())),
    }
}

/// A quadratic Bezier from `a` to `b`, its middle point halfway moved by `bow` (straight for
/// none).
fn bowed(a: [f64; 3], b: [f64; 3], bow: [f64; 3]) -> Curve3 {
    let mid = [0, 1, 2].map(|k| (a[k] + b[k]) / 2.0 + bow[k]);
    Curve3::Nurbs {
        degree: 2,
        points: vec![
            [a[0], a[1], a[2], 1.0],
            [mid[0], mid[1], mid[2], 1.0],
            [b[0], b[1], b[2], 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
    }
}

/// A panel with a corner at the origin, lofted at degree 2 through three quadratics: from the
/// straight one from the origin to `along`, across to `across` (its side from the origin there
/// straight too), each bowed by `bow` times its place across (so a spline, not a plane).
fn corner_panel(along: [f64; 3], across: [f64; 3], bow: [f64; 3]) -> Body {
    let at = |t: f64| {
        let from = across.map(|x| x * t);
        let to = [0, 1, 2].map(|i| along[i] + from[i]);
        vec![bowed(from, to, bow.map(|x| x * t))]
    };
    loft(&[at(0.0), at(0.5), at(1.0)], 2, false).unwrap()
}

/// The panels whose sides `along` and `across` are given, sewn at 1e-6 in the order `order`
/// (which sets the record's face and edge indices); with the sewn record and each panel's face
/// in it, in the order given.
fn sewn_at_origin(
    panels: &[([f64; 3], [f64; 3], [f64; 3])],
    order: &[usize],
) -> (Brep, Vec<usize>) {
    let bodies: Vec<Body> = panels
        .iter()
        .map(|&(along, across, bow)| corner_panel(along, across, bow))
        .collect();
    let given: Vec<&Body> = order.iter().map(|&k| &bodies[k]).collect();
    let r = record(&sew(&given, 1e-6).unwrap().body);
    assert_eq!(r.faces.len(), panels.len());
    // each panel's face: the one whose net's middle is its own
    let middle = |n: &Net| -> [f64; 3] {
        let sum = n
            .points
            .iter()
            .fold([0.0; 3], |s, p| [s[0] + p[0], s[1] + p[1], s[2] + p[2]]);
        sum.map(|x| x / n.points.len() as f64)
    };
    let faces = bodies
        .iter()
        .map(|b| {
            let own = middle(&face_net(&record(b), 0).unwrap());
            (0..r.faces.len())
                .find(|&f| near(middle(&face_net(&r, f).unwrap()), own, 1e-6))
                .expect("the panel's face")
        })
        .collect();
    (r, faces)
}

/// The panels of `panels` sewn in the order `order`, the first two's own corner points at the
/// origin then moved a nanometre or two (within the body's tolerance, so the input is shut), all
/// rebuilt together into their own spaces: every edge between them is inner, every refit's
/// corner point at the origin is the same point exactly, and each inner edge's two rows are one
/// curve's.
fn corner_agreed(panels: &[([f64; 3], [f64; 3], [f64; 3])], order: &[usize]) {
    let (mut r, faces) = sewn_at_origin(panels, order);
    for (f, by) in [(faces[0], [1e-9, 0.0, 0.0]), (faces[1], [0.0, 0.0, -2e-9])] {
        let Surface::Spline { points, .. } = &mut r.faces[f].surface else {
            panic!("a spline panel")
        };
        let corner = points
            .iter_mut()
            .flatten()
            .find(|p| near(**p, [0.0; 3], 1e-12))
            .expect("a corner at the origin");
        for k in 0..3 {
            corner[k] += by[k];
        }
    }
    let corner = |r: &Brep, f: usize| {
        let n = face_net(r, f).unwrap();
        n.points
            .iter()
            .copied()
            .filter(|p| p.iter().all(|x| x.abs() < 1e-6))
            .collect::<Vec<_>>()
    };
    let before: Vec<_> = faces.iter().map(|&f| corner(&r, f)).collect();
    assert!(before.iter().all(|c| c.len() == 1), "{order:?}: {before:?}");
    assert!(
        before[0] != before[1] && before[1] != before[2] && before[0] != before[2],
        "the corners differ to begin with: {before:?}"
    );
    let limits = EditLimits {
        tolerance: 1e-6,
        keep: None,
    };
    let all: Vec<FaceRebuild> = faces.iter().map(|&f| rebuild_as(&r, f, own)).collect();
    let (after, report) = edit_faces(&r, &all, &limits).unwrap();
    let inner: Vec<usize> = kinds(&report)
        .iter()
        .filter(|(_, kind)| *kind == EdgeKind::Inner)
        .map(|&(e, _)| e)
        .collect();
    assert_eq!(inner.len(), panels.len(), "{report:?}");
    let at: Vec<_> = faces.iter().map(|&f| corner(&after, f)).collect();
    assert!(
        at.iter().all(|c| c.len() == 1 && c[0] == at[0][0]),
        "{order:?}, one corner: {at:?}"
    );
    let tied = tied_points(&after).unwrap();
    for e in &inner {
        assert!(
            tied.iter().any(|t| t.edge == *e && t.ties.is_ok()),
            "{order:?}, {e}: {tied:?}"
        );
    }
    Body::from_record(&after, false).unwrap();
}

/// Every order of `0..n`.
fn orders(n: usize) -> Vec<Vec<usize>> {
    if n == 0 {
        return vec![Vec::new()];
    }
    let mut all = Vec::new();
    for shorter in orders(n - 1) {
        for at in 0..n {
            let mut o = shorter.clone();
            o.insert(at, n - 1);
            all.push(o);
        }
    }
    all
}

/// solidcraft#32569's review: where three rebuilt faces meet at one vertex (three panels at a
/// box's corner, on `z = 0`, `y = 0` and `x = 0`), the rows copied across their shared edges end
/// at one agreed corner, whichever order the panels are indexed in.
#[test]
fn three_faces_rebuilt_at_one_corner_agree_on_it() {
    let panels = [
        ([3.0, 0.0, 0.0], [0.0, 3.0, 0.0], [0.0, 0.0, 0.5]),
        ([3.0, 0.0, 0.0], [0.0, 0.0, 3.0], [0.0, 0.5, 0.0]),
        ([0.0, 3.0, 0.0], [0.0, 0.0, 3.0], [0.5, 0.0, 0.0]),
    ];
    for order in orders(3) {
        corner_agreed(&panels, &order);
    }
}

/// solidcraft#32569's review: four rebuilt faces round one vertex (four panels, one in each
/// quadrant round the origin, bowed up) agree on it too, whichever order they are indexed in:
/// with two faces that do not meet both lower than the two between them, a copy across one edge
/// used to overwrite a corner an earlier copy across another had set.
#[test]
fn four_faces_rebuilt_round_one_corner_agree_on_it() {
    let bow = [0.0, 0.0, 0.5];
    let panels = [
        ([3.0, 0.0, 0.0], [0.0, 3.0, 0.0], bow),
        ([0.0, 3.0, 0.0], [-3.0, 0.0, 0.0], bow),
        ([-3.0, 0.0, 0.0], [0.0, -3.0, 0.0], bow),
        ([0.0, -3.0, 0.0], [3.0, 0.0, 0.0], bow),
    ];
    for order in orders(4) {
        corner_agreed(&panels, &order);
    }
}

/// A cubic from `a` to `b` on the clamped knots `knots`: five control points evenly along the
/// segment, the middle three raised by `bow` (a quarter, a half and a quarter of it) in z, so a
/// curve, not a line.
fn bowed_on(a: [f64; 3], b: [f64; 3], bow: f64, knots: &[f64]) -> Curve3 {
    // a cubic's control points, as many as its knots take, lifted most at the middle
    let n = knots.len() - 4;
    Curve3::Nurbs {
        degree: 3,
        points: (0..n)
            .map(|i| {
                let t = i as f64 / (n - 1) as f64;
                let lift = 1.0 - (2.0 * t - 1.0).abs();
                [
                    a[0] + (b[0] - a[0]) * t,
                    a[1] + (b[1] - a[1]) * t,
                    a[2] + (b[2] - a[2]) * t + bow * lift,
                    1.0,
                ]
            })
            .collect(),
        knots: knots.to_vec(),
    }
}

/// The one-face record `r` of a panel lofted between two sections, on the knots `knots` along
/// its sections (v) in place of the ones the loft gave it: the same net, its face's v domain and
/// every pcurve's v carried by the one affine map from the loft's v domain onto `knots`'s, ends
/// onto ends exactly. The loft puts every section on `[0, 1]` (#30641), and these tests are
/// about the knots a face carries along an edge (an ulp apart, on a domain far from the origin, a
/// span past the kernel's zero), which a face from elsewhere (a file, another operation) may
/// have: the net between the two sections on `knots` is the panel lofted between them on those
/// knots, the sections' own.
fn on_knots(mut r: Brep, knots: &[f64]) -> Brep {
    let [face] = &mut r.faces[..] else {
        panic!("one panel")
    };
    let Surface::Spline { v_knots, .. } = &mut face.surface else {
        panic!("a spline panel")
    };
    assert_eq!(v_knots.len(), knots.len(), "the sections' knot count");
    let (from, to) = (v_knots[0], v_knots[v_knots.len() - 1]);
    let (a, b) = (knots[0], knots[knots.len() - 1]);
    let onto = |v: f64| {
        let t = (v - from) / (to - from);
        a * (1.0 - t) + b * t
    };
    *v_knots = knots.to_vec();
    face.domain[1] = face.domain[1].map(onto);
    for l in &mut face.loops {
        let Loop::Edges { edges } = l else { continue };
        for u in edges {
            let Curve2::Spline { points, .. } = &mut *u.pcurve else {
                panic!("a polynomial pcurve")
            };
            for p in points {
                p[1] = onto(p[1]);
            }
        }
    }
    r
}

/// Panels in a strip across y, panel `k` from `y = k` to `y = k + 1`, each lofted at degree 1
/// between two curved cubics along x ([`bowed_on`]) on the knots `knots[k]` and kept on those
/// knots along its sections ([`on_knots`]), sewn at 1e-6. With the sewn record and its panels'
/// faces in order.
fn knot_strip(knots: &[&[f64]]) -> (Brep, Vec<usize>) {
    let line = |y: usize, k: &[f64]| {
        let z = [[0.5, 0.0], [0.0, 0.0], [0.0, 1.0], [0.0, 0.0], [0.5, 0.0]][y];
        let y = y as f64;
        bowed_on([0.0, y, z[0]], [4.0, y, z[1]], 0.3, k)
    };
    let panels: Vec<Body> = knots
        .iter()
        .enumerate()
        .map(|(k, kn)| {
            let lofted = loft(&[vec![line(k, kn)], vec![line(k + 1, kn)]], 1, false).unwrap();
            Body::from_record(&on_knots(record(&lofted), kn), true)
                .unwrap()
                .0
        })
        .collect();
    let r = record(&sew(&panels.iter().collect::<Vec<_>>(), 1e-6).unwrap().body);
    assert_eq!(r.faces.len(), knots.len());
    // each panel's face: the one whose net's middle is at its middle y
    let mut faces = vec![usize::MAX; knots.len()];
    for f in 0..knots.len() {
        let n = face_net(&r, f).unwrap();
        let y = n.points.iter().map(|p| p[1]).sum::<f64>() / n.points.len() as f64;
        faces[y.floor() as usize] = f;
    }
    // the strip runs across the sections in u, so the sections' knots are along v
    for (k, &f) in faces.iter().enumerate() {
        assert_eq!(face_net(&r, f).unwrap().knots[1], knots[k].to_vec());
    }
    (r, faces)
}

/// Two cubic knot vectors along x: on `[0, 1]` with its middle knot at a half, and the same with
/// that knot `ulps` units in the last place up, on a domain starting at `from`.
fn two_knot_vectors(from: f64, ulps: usize) -> ([f64; 9], [f64; 9]) {
    let first = [0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
    let middle = (0..ulps).fold(from + 0.5, |k, _| f64::next_up(k));
    let to = from + 1.0;
    (first, [from, from, from, from, middle, to, to, to, to])
}

/// solidcraft#32569's review: a held boundary is kept bit for bit, knots and all. Two rebuilt
/// faces sharing an edge, each holding its curved outer row on a face not picked, whose held
/// knots along the shared edge differ, cannot share one knot vector without moving one held
/// boundary: the edit is refused naming the two faces. Whether the knots are one unit in the last
/// place apart on `[0, 1]`, or eight on a domain at 1e7 (1.5e-8 of the span: within the rounding
/// `held_row` allows for placing a knot there, 1.8e-8, so each row is held on its own knot).
#[test]
fn held_knots_that_differ_are_refused_naming_the_faces() {
    for (from, ulps) in [(0.0, 1), (1e7, 8)] {
        let (first, second) = two_knot_vectors(from, ulps);
        let (r, faces) = knot_strip(&[&first, &first, &second, &second]);
        let (a, b) = (faces[1], faces[2]);
        let limits = EditLimits {
            tolerance: 1e-3,
            keep: None,
        };
        let both = [rebuild_as(&r, a, own), rebuild_as(&r, b, own)];
        match edit_faces(&r, &both, &limits) {
            Err(EditRefusal::SpansDiffer { faces, .. }) => {
                let mut faces = faces;
                faces.sort_unstable();
                let mut want = [a, b];
                want.sort_unstable();
                assert_eq!(faces, want, "{from} {ulps}");
            }
            other => panic!("{from} {ulps}: {:?}", other.map(|_| ())),
        }
    }
}

/// solidcraft#32569's review: with one held boundary on the shared edge's knots and the other
/// face refitted, the refitted face takes the held face's knots (an ulp from its own) and the
/// edit is made. The held boundary comes out bit for bit as it was: its face's knots, its row's
/// points and its edge's curve, so the report's movement of 0 for it is exact. The two faces'
/// shared rows are the same bit for bit, and every edge ties.
#[test]
fn a_held_boundary_is_kept_bit_for_bit_and_gives_its_knots() {
    let (first, second) = two_knot_vectors(0.0, 1);
    let (r, faces) = knot_strip(&[&first, &first, &second]);
    let (a, b) = (faces[1], faces[2]);
    let limits = EditLimits {
        tolerance: 1e-6,
        keep: None,
    };
    let both = [rebuild_as(&r, a, own), rebuild_as(&r, b, own)];
    let (after, report) = edit_faces(&r, &both, &limits).unwrap();
    let held: Vec<_> = report
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Held)
        .collect();
    let [held] = held[..] else {
        panic!("one held edge: {report:?}")
    };
    assert_eq!(held.moved_at_most, 0.0);
    assert_eq!(after.edges[held.edge].curve, r.edges[held.edge].curve);
    let (was, na, nb) = (
        face_net(&r, a).unwrap(),
        face_net(&after, a).unwrap(),
        face_net(&after, b).unwrap(),
    );
    assert_eq!(na.knots, was.knots);
    // the held row: `a`'s first across the strip (at y = 1)
    let row = |n: &Net, i: usize| (0..n.cols).map(|j| at(n, (i, j))).collect::<Vec<_>>();
    assert_eq!(row(&was, 0)[0][1], 1.0);
    assert_eq!(row(&na, 0), row(&was, 0));
    // `b` takes `a`'s knots along the shared edge, and the rows there are one
    assert_eq!(nb.knots[1], na.knots[1]);
    assert_eq!(row(&na, na.rows - 1), row(&nb, 0));
    let tied = tied_points(&after).unwrap();
    assert_eq!(tied.len(), 2, "{tied:?}");
    assert!(tied.iter().all(|t| t.ties.is_ok()), "{tied:?}");
    Body::from_record(&after, false).unwrap();
}

/// A strip of two panels ([`knot_strip`]), each a cubic of `spans` uniform spans along the
/// shared edge on its own domain, `domains[k]` for panel `k`, both rebuilt to cubics of `spans`
/// spans each way, so every edge but the shared one is free. With the strip, its faces, the
/// rebuilds, and the knots the faces' refits will have along the shared edge (the first face's
/// own uniform knots carried onto the second's domain), for the face of each panel.
fn carried_strip(
    domains: [[f64; 2]; 2],
    spans: usize,
) -> (Brep, Vec<usize>, [FaceRebuild; 2], [Vec<f64>; 2]) {
    let own: Vec<Vec<f64>> = domains
        .iter()
        .map(|&d| uniform_on(spans + 3, 3, d).unwrap())
        .collect();
    let (r, faces) = knot_strip(&[&own[0], &own[1]]);
    // the knots go from the face of least index (the shared group's first) to the other
    let lead = usize::from(faces[1] < faces[0]);
    let carried = knots_onto(&own[lead], &own[1 - lead], false)
        .unwrap()
        .unwrap();
    let mut planned = [own[0].clone(), own[1].clone()];
    planned[1 - lead] = carried;
    let rebuild = |face| FaceRebuild {
        face,
        degree: [3, 3],
        spans: [spans, spans],
    };
    let rebuilds = [rebuild(faces[0]), rebuild(faces[1])];
    (r, faces, rebuilds, planned)
}

/// solidcraft#32946's review: the certificates are sized on the knots the refits will have, which
/// an inner edge carries from one face onto the other's domain an ulp or so off the other's own
/// uniform knots. Two panels on `[0, 3]` and `[0, 1]`, five spans each: knots carried from `[0, 3]`
/// onto `[0, 1]` are an ulp off at 0.2, 0.4 and 0.6. The edit is made, either face first, and each
/// face comes out on exactly the knots planned (and counted) for it, the shared rows one.
#[test]
fn knots_carried_an_ulp_off_are_the_knots_counted_and_kept() {
    let mut off = false;
    for domains in [[[0.0, 3.0], [0.0, 1.0]], [[0.0, 1.0], [0.0, 3.0]]] {
        let (r, faces, rebuilds, planned) = carried_strip(domains, 5);
        let was = [
            face_net(&r, faces[0]).unwrap(),
            face_net(&r, faces[1]).unwrap(),
        ];
        off |= (0..2).any(|k| planned[k] != was[k].knots[1]);
        let limits = EditLimits {
            tolerance: 1e-6,
            keep: None,
        };
        let (after, _) = edit_faces(&r, &rebuilds, &limits).unwrap();
        for k in 0..2 {
            let n = face_net(&after, faces[k]).unwrap();
            assert_eq!(n.knots[1], planned[k], "{domains:?} panel {k}");
        }
        let tied = tied_points(&after).unwrap();
        assert!(tied.iter().all(|t| t.ties.is_ok()), "{tied:?}");
    }
    assert!(off, "a knot carried an ulp off its face's own");
}

/// solidcraft#32946's review: a face whose certificate passes its budget only on the knots carried
/// onto it is refused before any fit. Two panels of 250 spans each way: on its own uniform knots a
/// face's certificate is 250 x 250 patches of 16 points (1,000,000, within 2^20), but knots
/// carried from `[1e7, 1e7 + 1]` onto `[0, 3]` fall beside nearly every knot of its own (the
/// first domain's coarser rounding), so the face's bound would cut nearly twice as many patches.
/// The edit is refused as too many samples for one face, before it fits anything.
#[test]
fn a_certificate_past_its_budget_on_the_carried_knots_is_refused() {
    let mut refused = false;
    for domains in [
        [[1e7, 1e7 + 1.0], [0.0, 3.0]],
        [[0.0, 3.0], [1e7, 1e7 + 1.0]],
    ] {
        let (r, faces, rebuilds, planned) = carried_strip(domains, 250);
        let was = [
            face_net(&r, faces[0]).unwrap(),
            face_net(&r, faces[1]).unwrap(),
        ];
        let target = uniform_on(253, 3, [0.0, 1.0]).unwrap();
        let points = |k: usize, along: &[f64]| {
            patch_points(
                [&was[k].knots[0], &target],
                [&was[k].knots[1], along],
                (3, 3),
            )
            .unwrap()
        };
        // on its own knots each face is within the budget; on the carried ones one is not
        let over: Vec<usize> = (0..2)
            .filter(|&k| {
                assert!(points(k, &was[k].knots[1]) <= REBUILD_MAX_SAMPLES);
                points(k, &planned[k]) > REBUILD_MAX_SAMPLES
            })
            .collect();
        let [k] = over[..] else {
            continue;
        };
        refused = true;
        let limits = EditLimits {
            tolerance: 1e-3,
            keep: None,
        };
        match edit_faces(&r, &rebuilds, &limits) {
            Err(EditRefusal::TooManySamples { samples, max }) => {
                assert_eq!(max, REBUILD_MAX_SAMPLES);
                assert_eq!(samples, points(k, &planned[k]));
            }
            other => panic!("{domains:?}: {:?}", other.map(|_| ())),
        }
    }
    assert!(
        refused,
        "one order carries the coarse knots onto the fine domain"
    );
}

/// solidcraft#32946's review: the sheet a refit is stored as keeps its knots only where they are
/// at least the kernel's zero for parameters apart (its constructor's fix-up spreads closer ones),
/// so knots closer than that are refused before any fit, not certified and then moved. A cubic
/// panel on a domain 2e-8 long along its sections: one span there is itself (its knots its own),
/// four spans would put knots 5e-9 apart.
#[test]
fn knots_the_sheet_would_fix_up_are_refused_before_any_fit() {
    let short = [0.0, 0.0, 0.0, 0.0, 2e-8, 2e-8, 2e-8, 2e-8];
    let (r, faces) = knot_strip(&[&short]);
    let limits = EditLimits {
        tolerance: 1e-6,
        keep: None,
    };
    let rebuild = |spans| FaceRebuild {
        face: faces[0],
        degree: [3, 3],
        spans,
    };
    assert!(edit_faces(&r, &[rebuild([1, 1])], &limits).is_ok());
    match edit_faces(&r, &[rebuild([1, 4])], &limits) {
        Err(EditRefusal::Argument(why)) => assert!(why.contains("zero for parameters"), "{why}"),
        other => panic!("{:?}", other.map(|_| ())),
    }
}

/// The wavy wall rebuilt as a quadratic: its edges on the caps cannot be held (a cubic is no
/// quadratic) but stay in the caps' planes exactly (every refitted point an affine combination of
/// samples in the plane), so the caps follow; its straight edges are held. The solid stays closed
/// and valid, no edge loses continuity, and its volume moves by no more than the bound allows.
#[test]
fn a_wall_rebuilt_as_a_quadratic_keeps_its_caps_by_following() {
    let r = wavy_wall();
    let f = wall_face(&r);
    let asked = rebuild_as(&r, f, |n| {
        let k = usize::from(n.degree[0] != 3);
        let mut degree = n.degree;
        degree[k] = 2;
        let mut spans = [1, 1];
        spans[k] = 4;
        (degree, spans)
    });
    let limits = EditLimits {
        tolerance: 0.1,
        keep: Some(keep()),
    };
    let (after, report) = edit_faces(&r, &[asked], &limits).unwrap();
    let bound = report.faces[0].bound;
    assert!(bound > 0.0 && bound <= 0.1, "{bound}");
    let followed = report
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Followed)
        .count();
    let held = report
        .edges
        .iter()
        .filter(|e| e.kind == EdgeKind::Held)
        .count();
    assert_eq!((followed, held), (2, 2), "{report:?}");
    // the rebuilt rows lie in the caps' planes: z = 0 exactly (sums of zeros), z = 2 to rounding
    let net = face_net(&after, f).unwrap();
    assert!(
        net.points
            .iter()
            .all(|p| p[2] == 0.0 || (p[2] - 2.0).abs() <= 1e-12),
        "{net:?}"
    );
    let (before, made) = (
        Body::from_record(&r, false).unwrap().0,
        Body::from_record(&after, false).unwrap().0,
    );
    assert!(made.is_manifold_solid().unwrap());
    let (v0, v1) = (before.volume(1e-9).unwrap(), made.volume(1e-9).unwrap());
    // the wall is at most 4 + 2 * 2 long around and 2 high: an area under 20
    assert!((v1 - v0).abs() <= bound * 20.0, "{v0} {v1} {bound}");
}

/// A lofted wave sheet: two cubic sections of `along` control points at y = 0 and y = 20, each
/// point at its Greville abscissa (x runs evenly with the parameter, ends included, so a section
/// is the wave parametrised by length along x), ruled across.
fn wave_sheet(along: [usize; 2]) -> Brep {
    // an even wave without trigonometry: 3 T8(s), the Chebyshev polynomial, over x in [0, 100]
    let wave = |x: f64| {
        let s = x / 50.0 - 1.0;
        let (mut a, mut b) = (1.0, s);
        for _ in 1..8 {
            (a, b) = (b, 2.0 * s * b - a);
        }
        3.0 * b
    };
    let section = |n: usize, y: f64| {
        let inner = n - 3;
        let mut knots = vec![0.0; 4];
        knots.extend((1..inner).map(|i| i as f64 / inner as f64));
        knots.extend([1.0; 4]);
        let points = (0..n)
            .map(|i| {
                let x = 100.0 * (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0;
                [x, y, wave(x), 1.0]
            })
            .collect();
        Curve3::Nurbs {
            degree: 3,
            points,
            knots,
        }
    };
    record(
        &loft(
            &[vec![section(along[0], 0.0)], vec![section(along[1], 20.0)]],
            1,
            false,
        )
        .unwrap(),
    )
}

/// A dense lofted sheet (sections of 201 and 151 control points, as a hull panel's: 288 spans
/// along once the loft has made them compatible) rebuilt to fewer cubic spans along its sections
/// and one straight span across. The certified bound falls as the spans grow, and each rebuild is
/// kept or refused by it: 147 spans are refused at 0.001 mm with the bound they reach (measured
/// 3.8e-3 mm: the source's knots are not among the target's, and the bound counts the parametric
/// slip that leaves) and kept at 0.01 mm, their net 150 by 2; 20 spans are refused at 0.01 mm
/// with the larger bound they reach.
#[test]
fn a_dense_sheet_rebuilds_within_its_tolerance() {
    let sheet = wave_sheet([201, 151]);
    let net = face_net(&sheet, 0).unwrap();
    let k = usize::from(net.degree[0] != 3);
    let asked = |spans_along: usize| {
        let mut degree = [1, 1];
        degree[k] = 3;
        let mut spans = [1, 1];
        spans[k] = spans_along;
        FaceRebuild {
            face: 0,
            degree,
            spans,
        }
    };
    let at = |tolerance: f64| EditLimits {
        tolerance,
        keep: None,
    };
    let fine = edit_faces(&sheet, &[asked(147)], &at(1e-3));
    assert!(
        matches!(fine, Err(EditRefusal::PastTolerance { bound, .. }) if bound > 1e-3 && bound < 1e-2),
        "{fine:?}"
    );
    let started = std::time::Instant::now();
    let (_, report) = edit_faces(&sheet, &[asked(147)], &at(1e-2)).unwrap();
    let took = started.elapsed();
    let f = report.faces[0];
    eprintln!(
        "dense rebuild: {:?} -> {:?} in {took:?}, bound {:.3e} mm",
        f.before.count, f.after.count, f.bound
    );
    let mut count = [2, 2];
    count[k] = 150;
    assert_eq!(f.after.count, count);
    assert!(f.before.count[k] > 280, "a dense net: {f:?}");
    let coarse = edit_faces(&sheet, &[asked(20)], &at(1e-2));
    assert!(
        matches!(coarse, Err(EditRefusal::PastTolerance { bound, .. }) if bound > 1e-2),
        "{coarse:?}"
    );
}

/// solidcraft#32569's review: the certified bound cuts both surfaces into Bézier patches over
/// the union of their breakpoints, all at once, so a crossed request (a sheet of many spans
/// along refitted to many spans across) is sized from the knots and refused before any fit:
/// 1000 cubic spans along by 500 cubic spans across is 8,000,000 patch points, though the fit
/// itself would take 18,117 samples.
#[test]
fn a_rebuild_whose_certificate_is_past_its_budget_is_refused_before_it_fits() {
    let sheet = wave_sheet([1003, 1003]);
    let net = face_net(&sheet, 0).unwrap();
    let k = usize::from(net.degree[0] != 3);
    assert_eq!([net.rows, net.cols][k], 1003, "{:?}", (net.rows, net.cols));
    let mut degree = [1, 1];
    degree[1 - k] = 3;
    let mut spans = [1, 1];
    spans[1 - k] = 500;
    let crossed = FaceRebuild {
        face: 0,
        degree,
        spans,
    };
    let limits = EditLimits {
        tolerance: 100.0,
        keep: None,
    };
    let refused = edit_faces(&sheet, &[crossed], &limits);
    assert!(
        matches!(
            refused,
            Err(EditRefusal::TooManySamples {
                samples: 8_000_000,
                max: 1_048_576
            })
        ),
        "{refused:?}"
    );
}

/// A crescent: a cubic arch over (0, 0) to (4, 0) rising 1.5 and a lower one back rising 0.75,
/// extruded 2 up and capped; with its outer wall's record index.
fn crescent() -> (Brep, usize) {
    let arch = |from: f64, to: f64, rise: f64| Curve3::Nurbs {
        degree: 3,
        points: vec![
            [from, 0.0, 0.0, 1.0],
            [from + (to - from) / 4.0, rise, 0.0, 1.0],
            [to - (to - from) / 4.0, rise, 0.0, 1.0],
            [to, 0.0, 0.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    };
    let r = record(
        &extrude(
            &[arch(0.0, 4.0, 2.0), arch(4.0, 0.0, 1.0)],
            [0.0, 0.0, 1.0],
            2.0,
            0.0,
            DraftCorner::Curvature,
            true,
        )
        .unwrap(),
    );
    let highest = |f: usize| {
        face_net(&r, f).map_or(f64::NEG_INFINITY, |n| {
            n.points
                .iter()
                .map(|p| p[1])
                .fold(f64::NEG_INFINITY, f64::max)
        })
    };
    let outer = (0..r.faces.len())
        .filter(|&f| matches!(r.faces[f].surface, Surface::Spline { .. }))
        .max_by(|&a, &b| highest(a).total_cmp(&highest(b)))
        .expect("a spline wall");
    (r, outer)
}

/// solidcraft#32569's review: a solid must stay one. The crescent's outer wall rebuilt straight
/// across (one linear span) is its chord, within a tolerance of 3 mm of it (the wall rises 1.5;
/// the certified bound of the hull reads 2.03), but the chord runs
/// beyond the inner wall: every edge still closes (the caps follow the chord in their planes),
/// and the result is refused naming the solid test it fails, not returned. Rebuilt as a
/// quadratic it stays a solid and is kept.
#[test]
fn a_rebuild_that_turns_a_solid_inside_out_is_refused() {
    let (r, outer) = crescent();
    assert!(Body::from_record(&r, false)
        .unwrap()
        .0
        .check_solid()
        .is_ok());
    let along = |n: &Net| usize::from(n.degree[0] != 3);
    let flat = rebuild_as(&r, outer, |n| {
        let k = along(n);
        let mut degree = n.degree;
        degree[k] = 1;
        (degree, [1, 1])
    });
    let limits = EditLimits {
        tolerance: 3.0,
        keep: None,
    };
    let refused = edit_faces(&r, &[flat], &limits);
    assert!(
        matches!(
            &refused,
            Err(EditRefusal::Failed(e)) if e.not_solid_test().is_some()
        ),
        "{refused:?}"
    );
    let quadratic = rebuild_as(&r, outer, |n| {
        let k = along(n);
        let mut degree = n.degree;
        degree[k] = 2;
        let mut spans = [1, 1];
        spans[k] = 4;
        (degree, spans)
    });
    let (after, _) = edit_faces(&r, &[quadratic], &limits).unwrap();
    assert!(Body::from_record(&after, false)
        .unwrap()
        .0
        .check_solid()
        .is_ok());
}

/// A quadratic panel and a straight one sewn along their seam, the straight one going on along
/// the quadratic's own cross tangent there, so the two meet tangent (G1); with the seam edge.
fn tangent_panels() -> (Brep, usize) {
    let a = loft(
        &[
            vec![cubic(0.0, [0.0; 4])],
            vec![cubic(0.5, [0.2, 0.6, 0.6, 0.2])],
            vec![seam_curve()],
        ],
        2,
        false,
    )
    .unwrap();
    let ra = record(&a);
    let na = face_net(&ra, 0).unwrap();
    // the net's lines across (the quadratic direction) and along (the cubic one)
    let across_u = na.degree[0] == 2;
    let (n_across, n_along) = if across_u {
        (na.rows, na.cols)
    } else {
        (na.cols, na.rows)
    };
    let p = |r: usize, c: usize| {
        if across_u {
            at(&na, (r, c))
        } else {
            at(&na, (c, r))
        }
    };
    let last = if p(n_across - 1, 0)[1] == 1.0 {
        n_across - 1
    } else {
        0
    };
    let prev = if last == 0 { 1 } else { last - 1 };
    let mut on: Vec<[f64; 4]> = (0..n_along)
        .map(|c| {
            let (s, q) = (p(last, c), p(prev, c));
            [2.0 * s[0] - q[0], 2.0 * s[1] - q[1], 2.0 * s[2] - q[2], 1.0]
        })
        .collect();
    if on.first().unwrap()[0] > on.last().unwrap()[0] {
        on.reverse();
    }
    let b = loft(
        &[
            vec![seam_curve()],
            vec![Curve3::Nurbs {
                degree: 3,
                points: on,
                knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            }],
        ],
        1,
        false,
    )
    .unwrap();
    let sewn = sew(&[&a, &b], 1e-6).unwrap();
    let r = record(&sewn.body);
    let shared: Vec<usize> = (0..r.edges.len())
        .filter(|&e| r.edges[e].uses.len() == 2)
        .collect();
    let [seam] = shared[..] else {
        panic!("one shared edge: {shared:?}")
    };
    (r, seam)
}

/// The quadratic panel rebuilt straight across keeps its seam (held: the cubic is in the new
/// space along it) but no longer meets its neighbour tangent: refused with `keep`, naming the
/// seam and the angle it opened; made when only G0 is asked.
#[test]
fn a_rebuild_that_breaks_a_tangent_seam_is_refused_under_keep() {
    let (r, seam) = tangent_panels();
    let quadratic = (0..2)
        .find(|&f| face_net(&r, f).unwrap().degree.contains(&2))
        .unwrap();
    let asked = rebuild_as(&r, quadratic, |n| {
        let across = usize::from(n.degree[0] != 2);
        let mut degree = n.degree;
        degree[across] = 1;
        (degree, [1, 1])
    });
    // the straight refit leaves the quadratic panel by up to half its middle row's offset from
    // the chord (0.85 mm), the certified hull bound up to twice that: 2.5 mm takes it
    let kept = EditLimits {
        tolerance: 2.5,
        keep: Some(keep()),
    };
    let refused = edit_faces(&r, &[asked], &kept);
    assert!(
        matches!(
            refused,
            Err(EditRefusal::ContinuityLost { edge, before, after, angle_after_deg, .. })
                if edge == seam && before >= 1 && after < Some(before) && angle_after_deg > 1.0
        ),
        "{refused:?}"
    );
    let g0 = EditLimits {
        tolerance: 2.5,
        keep: None,
    };
    let (after, report) = edit_faces(&r, &[asked], &g0).unwrap();
    assert!(
        kinds(&report).contains(&(seam, EdgeKind::Held)),
        "{report:?}"
    );
    Body::from_record(&after, false).unwrap();
}

/// The displacement of an offset field at `(s, t)` on its normalised box: the sum of its
/// vectors weighted by the products of their B-spline basis functions (NURBS Book eq. 3.1),
/// worked out here apart from the kernel's knot insertion and degree raising.
fn field_at(field: &solidcore::nurbs::offset_field::OffsetField, s: f64, t: f64) -> [f64; 3] {
    let (p, q) = field.degrees;
    let (n, m) = (field.vectors.len(), field.vectors[0].len());
    let (ku, kv) = (&field.u_knots, &field.v_knots);
    let (su, sv) = (
        solidcore_nurbs::span_of(ku, p, n, s),
        solidcore_nurbs::span_of(kv, q, m, t),
    );
    let (mut nu, mut nv) = ([0.0; solidcore_nurbs::W], [0.0; solidcore_nurbs::W]);
    solidcore_nurbs::basis_funs(ku, su, p, s, &mut nu).unwrap();
    solidcore_nurbs::basis_funs(kv, sv, q, t, &mut nv).unwrap();
    let mut d = [0.0; 3];
    for (a, wu) in nu.iter().take(p + 1).enumerate() {
        for (b, wv) in nv.iter().take(q + 1).enumerate() {
            let v = field.vectors[su - p + a][sv - q + b];
            let w = wu * wv;
            d[0] += w * v.x;
            d[1] += w * v.y;
            d[2] += w * v.z;
        }
    }
    d
}

/// The point of spline face `face` of `r` at `(s, t)`, fractions of its parameter box.
fn face_point_at(r: &Brep, face: usize, s: f64, t: f64) -> [f64; 3] {
    let surface = &r.faces[face].surface;
    let Surface::Spline {
        u_knots,
        v_knots,
        points,
    } = surface
    else {
        panic!("a spline face")
    };
    let span = |k: &[f64], count: usize| {
        let degree = k.len() - count - 1;
        [k[degree], k[count]]
    };
    let ([u0, u1], [v0, v1]) = (span(u_knots, points.len()), span(v_knots, points[0].len()));
    let uv = [u0 + (u1 - u0) * s, v0 + (v1 - v0) * t];
    solidcore_ops::pcurve::surface_points(surface, &[uv]).unwrap()[0]
}

/// Fractions of a box to sample at: the corners, the middle, and points off every knot.
const SAMPLES: [f64; 7] = [0.0, 0.1, 0.3, 0.5, 0.62, 0.9, 1.0];

/// Edit Face (`field_face`): a wavy wall's spline face bulged by an offset field made on its own,
/// finer net, every side locked (the field's boundary rows zero). The wall moves by exactly the
/// field at every point sampled, its edges and every other face stay exactly as they were, and
/// the body is still a closed solid. (Analytic faces, taken on their exact NURBS form when Edit
/// Face is asked for, are the cylinder and round tests at the end.)
#[test]
fn an_offset_field_bulges_a_spline_wall_in_place_and_leaves_its_edges() {
    use solidcore::nurbs::offset_field::OffsetField;
    use solidcore::Vec3;
    let r = wavy_wall();
    let wall = wall_face(&r);
    // A bicubic field over the wall's box on its own knots, zero on its two outer rows and
    // columns (a G1 lock all round), pushing the middle out along -y (away from the wave's arch
    // is +y, so this flattens it) and up.
    let knots = vec![0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0, 1.0];
    let vectors: Vec<Vec<Vec3>> = (0..7)
        .map(|i| {
            (0..7)
                .map(|j| {
                    if (2..=4).contains(&i) && (2..=4).contains(&j) {
                        Vec3::new(0.0, -0.4, 0.1)
                    } else {
                        Vec3::new(0.0, 0.0, 0.0)
                    }
                })
                .collect()
        })
        .collect();
    let field = OffsetField {
        degrees: (3, 3),
        u_knots: knots.clone(),
        v_knots: knots,
        vectors,
    };
    let out = solidcore_ops::surface_cvs::field_face(&r, wall, &field).unwrap();
    assert_eq!(out.faces.len(), r.faces.len());
    assert_eq!(
        out.edges, r.edges,
        "no edge moved: every side of the field is still"
    );
    for (i, (a, b)) in r.faces.iter().zip(&out.faces).enumerate() {
        if i != wall {
            assert_eq!(a, b, "face {i} is not touched");
        }
    }
    // The wall moved by the field and nothing else: at each sample, the new point less the old
    // is the field's basis sum there, worked out apart from the kernel ([`field_at`]).
    let mut largest = 0.0_f64;
    for &s in &SAMPLES {
        for &t in &SAMPLES {
            let (a, b) = (
                face_point_at(&r, wall, s, t),
                face_point_at(&out, wall, s, t),
            );
            let d = field_at(&field, s, t);
            for k in 0..3 {
                assert!(
                    (b[k] - a[k] - d[k]).abs() <= 1e-12,
                    "({s}, {t}) axis {k}: moved {}, the field {}",
                    b[k] - a[k],
                    d[k]
                );
            }
            largest = largest.max(d[1].abs());
        }
    }
    assert!(largest > 0.1, "the samples see the bulge: {largest}");
    let (body, _) = Body::from_record(&out, true).unwrap();
    let report = body.check(CheckLevel::Geometry).unwrap();
    assert!(report.is_valid(), "{}", report.text);
}

/// Edit Face with a side moved: a field on the wavy wall's own net that pushes the inner points
/// of its top row along +y (in the top cap's plane), its corners still. The wall's top edge
/// moves by exactly the field, the top cap follows it in its own plane, the back wall and the
/// bottom cap stay exactly as they were, and the body is still a closed solid.
#[test]
fn an_offset_field_that_moves_a_side_takes_the_face_across_it_along() {
    use solidcore::nurbs::offset_field::OffsetField;
    use solidcore::Vec3;
    let r = wavy_wall();
    let wall = wall_face(&r);
    let Surface::Spline {
        u_knots,
        v_knots,
        points,
    } = &r.faces[wall].surface
    else {
        panic!("a spline wall")
    };
    let (rows, cols) = (points.len(), points[0].len());
    let unit = |k: &[f64], count: usize| {
        let degree = k.len() - count - 1;
        let (a, b) = (k[degree], k[count]);
        (
            degree,
            k.iter().map(|x| (x - a) / (b - a)).collect::<Vec<f64>>(),
        )
    };
    let ((p, ku), (q, kv)) = (unit(u_knots, rows), unit(v_knots, cols));
    // the top side: the row or column of the net all at z = 2
    let top_row = points[rows - 1].iter().all(|c| (c[2] - 2.0).abs() < 1e-9);
    let top_col = points
        .iter()
        .all(|row| (row[cols - 1][2] - 2.0).abs() < 1e-9);
    assert!(top_row != top_col, "one side of the wall is its top");
    let push = Vec3::new(0.0, 0.5, 0.0);
    let vectors: Vec<Vec<Vec3>> = (0..rows)
        .map(|i| {
            (0..cols)
                .map(|j| {
                    let on_top = if top_row {
                        i == rows - 1 && j > 0 && j < cols - 1
                    } else {
                        j == cols - 1 && i > 0 && i < rows - 1
                    };
                    if on_top {
                        push
                    } else {
                        Vec3::new(0.0, 0.0, 0.0)
                    }
                })
                .collect()
        })
        .collect();
    let field = OffsetField {
        degrees: (p, q),
        u_knots: ku,
        v_knots: kv,
        vectors,
    };
    let out = solidcore_ops::surface_cvs::field_face(&r, wall, &field).unwrap();
    assert_eq!(out.faces.len(), r.faces.len());
    assert_eq!(out.edges.len(), r.edges.len());
    let top = face_at_height(&r, 2.0);
    let bottom = face_at_height(&r, 0.0);
    let back = (0..r.faces.len())
        .find(|&i| i != wall && i != top && i != bottom)
        .unwrap();
    assert_eq!(out.faces[bottom], r.faces[bottom], "the bottom cap stays");
    // The back wall stays: its plane, and each of its trims on the same points (the trim along
    // the top edge is made again with the cap's, so its parameter may be another).
    assert_eq!(
        out.faces[back].surface, r.faces[back].surface,
        "the back wall stays"
    );
    let trims = |f: &solidcore_record::brep::Face| -> Vec<(u32, Vec<[f64; 2]>)> {
        let Some(Loop::Edges { edges }) = f.loops.first() else {
            panic!("an edge loop")
        };
        edges
            .iter()
            .map(|u| match &*u.pcurve {
                Curve2::Spline { points, .. } => (u.edge, points.clone()),
                Curve2::RationalSpline { .. } => panic!("a plain spline trim"),
            })
            .collect()
    };
    assert_eq!(
        trims(&out.faces[back]),
        trims(&r.faces[back]),
        "the back wall's trims stay"
    );
    assert_eq!(
        out.faces[top].surface, r.faces[top].surface,
        "the top cap stays on its plane"
    );
    assert_ne!(out.faces[top], r.faces[top], "the top cap's trim follows");
    // The wall moved by the field: its top edge out along +y, its bottom not at all.
    let mut largest = 0.0_f64;
    for &s in &SAMPLES {
        for &t in &SAMPLES {
            let (a, b) = (
                face_point_at(&r, wall, s, t),
                face_point_at(&out, wall, s, t),
            );
            let d = field_at(&field, s, t);
            for k in 0..3 {
                assert!(
                    (b[k] - a[k] - d[k]).abs() <= 1e-12,
                    "({s}, {t}) axis {k}: moved {}, the field {}",
                    b[k] - a[k],
                    d[k]
                );
            }
            largest = largest.max(d[1]);
        }
    }
    assert!(largest > 0.2, "the top edge moved out: {largest}");
    let (body, _) = Body::from_record(&out, true).unwrap();
    let report = body.check(CheckLevel::Geometry).unwrap();
    assert!(report.is_valid(), "{}", report.text);
}

/// Edit Face on an analytic face, asked for: a cylinder's side (radius 2, height 5) on its exact
/// rational form, its top row moved out from the axis by half the radius. Each point moves, its
/// weight kept, so the top rim is a circle of radius 3 and the side a cone's frustum; the top
/// cap follows the rim in its own plane, the bottom stays, and the volume is the frustum's,
/// pi h (r^2 + r R + R^2) / 3.
#[test]
fn an_edit_face_widens_a_cylinder_s_top_and_the_cap_follows() {
    use solidcore::nurbs::offset_field::Locks;
    use solidcore_ops::surface_cvs::{field_face, field_of_moves};
    let (r, h, k) = (2.0, 5.0, 1.5);
    let cylinder = make_cylinder([0.0, 0.0, 0.0], r, h).unwrap();
    let before = record(&cylinder);
    let f = side(&before);
    let net = face_net(&before, f).unwrap();
    let moves: Vec<((usize, usize), [f64; 3])> = (0..net.points.len())
        .filter(|&n| (net.points[n][2] - h).abs() < 1e-9)
        .map(|n| {
            let p = net.points[n];
            (
                (n / net.cols, n % net.cols),
                [(k - 1.0) * p[0], (k - 1.0) * p[1], 0.0],
            )
        })
        .collect();
    assert!(moves.len() >= 3, "the top row: {}", moves.len());
    let field = field_of_moves(&before, f, &moves, Locks::default()).unwrap();
    let after = field_face(&before, f, &field).unwrap();
    let body = holds_its_record(&before, &after, f);
    // the top rim on radius k r at its height, every vertex of it
    for v in &after.vertices {
        let [x, y, z] = v.point;
        // squared radii: ops computes no roots
        let r2 = x * x + y * y;
        if (z - h).abs() < 1e-9 {
            assert!((r2 - k * k * r * r).abs() < 1e-8, "{:?}", v.point);
        } else {
            assert!(z.abs() < 1e-9 && (r2 - r * r).abs() < 1e-8, "{:?}", v.point);
        }
    }
    let big = k * r;
    let frustum = std::f64::consts::PI * h * (r * r + r * big + big * big) / 3.0;
    let v = body.volume(1e-9).unwrap();
    assert!((v - frustum).abs() <= 1e-6 * frustum, "{v} {frustum}");
}

/// The same edit lifting the top row instead: the flat top cap cannot follow an edge out of its
/// plane, and the edit is refused saying so.
#[test]
fn an_edit_face_that_lifts_a_rim_off_its_flat_cap_is_refused_in_words() {
    use solidcore::nurbs::offset_field::Locks;
    use solidcore_ops::surface_cvs::{field_face, field_of_moves};
    let cylinder = make_cylinder([0.0, 0.0, 0.0], 2.0, 5.0).unwrap();
    let before = record(&cylinder);
    let f = side(&before);
    let net = face_net(&before, f).unwrap();
    let moves: Vec<((usize, usize), [f64; 3])> = (0..net.points.len())
        .filter(|&n| (net.points[n][2] - 5.0).abs() < 1e-9 && net.points[n][1] > 1.0)
        .map(|n| ((n / net.cols, n % net.cols), [0.0, 0.0, 1.0]))
        .collect();
    let field = field_of_moves(&before, f, &moves, Locks::default()).unwrap();
    let refused = field_face(&before, f, &field);
    assert!(
        matches!(&refused, Err(Error::Unsupported(why)) if why.contains("plane")),
        "{refused:?}"
    );
}

/// Edit Face on a round: a box's top front edge rounded (radius 0.5, a quarter cylinder on its
/// exact rational form), its inner points moved onto the chord between its two tangent sides,
/// which are held (G0). The round becomes the flat chamfer across those sides: its end arcs
/// straighten in the box's end walls, which follow in their planes, and the volume is the
/// chamfered box's, 24 - L r^2 / 2, where the round's was 24 - L r^2 (1 - pi / 4).
#[test]
fn an_edit_face_flattens_a_round_into_its_chamfer_and_the_ends_follow() {
    use solidcore::nurbs::offset_field::{Lock, Locks};
    use solidcore_ops::surface_cvs::{field_face, field_of_moves};
    let (length, r) = (2.0, 0.5);
    let b = make_box([0.0, 0.0, 0.0], [length, 3.0, 4.0]).unwrap();
    let (before, order) = b.to_record().unwrap();
    let front = before
        .edges
        .iter()
        .position(|e| {
            e.vertices.iter().all(|&v| {
                let p = before.vertices[v as usize].point;
                p[1] == 0.0 && p[2] == 4.0
            })
        })
        .expect("the top front edge");
    blend_ordered(
        &b,
        &order,
        Blend::Round,
        &[front],
        &[r],
        &[],
        Corners::Filled,
        BlendOptions::default(),
    )
    .unwrap();
    let before = record(&b);
    let round = side(&before);
    let rounded = Body::from_record(&before, false)
        .unwrap()
        .0
        .volume(1e-9)
        .unwrap();
    let full = length * 3.0 * 4.0;
    let quarter = r * r * (1.0 - std::f64::consts::PI / 4.0) * length;
    assert!((rounded - (full - quarter)).abs() < 1e-6, "{rounded}");
    let net = face_net(&before, round).unwrap();
    let at = |i: usize, j: usize| net.points[i * net.cols + j];
    // The cross-sections run along the index whose lines keep one x.
    let across_v =
        (0..net.rows).all(|i| (0..net.cols).all(|j| (at(i, j)[0] - at(i, 0)[0]).abs() < 1e-9));
    let (sections, points) = if across_v {
        (net.rows, net.cols)
    } else {
        (net.cols, net.rows)
    };
    assert!(points >= 3, "an arc across the round");
    let point = |s: usize, p: usize| if across_v { (s, p) } else { (p, s) };
    let mut moves = Vec::new();
    for s in 0..sections {
        let (a, z) = (point(s, 0), point(s, points - 1));
        let (pa, pz) = (at(a.0, a.1), at(z.0, z.1));
        for p in 1..points - 1 {
            let t = p as f64 / (points - 1) as f64;
            let (i, j) = point(s, p);
            let q = at(i, j);
            let to = [0, 1, 2].map(|c| pa[c] + t * (pz[c] - pa[c]) - q[c]);
            moves.push(((i, j), to));
        }
    }
    let held = if across_v {
        Locks {
            v_min: Lock::G0,
            v_max: Lock::G0,
            ..Locks::default()
        }
    } else {
        Locks {
            u_min: Lock::G0,
            u_max: Lock::G0,
            ..Locks::default()
        }
    };
    let field = field_of_moves(&before, round, &moves, held).unwrap();
    let after = field_face(&before, round, &field).unwrap();
    let body = holds_its_record(&before, &after, round);
    let chamfered = full - r * r / 2.0 * length;
    let v = body.volume(1e-9).unwrap();
    assert!((v - chamfered).abs() <= 1e-6 * chamfered, "{v} {chamfered}");
    // the round's sides stay on the top and the front wall
    for (a, b) in before
        .faces
        .iter()
        .zip(&after.faces)
        .enumerate()
        .filter(|(n, _)| *n != round)
        .map(|(_, p)| p)
    {
        assert_eq!(a.surface, b.surface);
    }
}

/// The wavy wall's top row pushed 0.5 along +y, corners still, as a field on the wall's net with
/// a knot put in at the middle of each way: another net than the wall's, its corner rows and
/// columns still zero.
fn top_pushed_on_another_net(r: &Brep) -> solidcore::nurbs::offset_field::OffsetField {
    use solidcore::nurbs::offset_field::OffsetField;
    use solidcore::Vec3;
    let Surface::Spline {
        u_knots,
        v_knots,
        points,
    } = &r.faces[wall_face(r)].surface
    else {
        panic!("a spline wall")
    };
    // the knots on [0, 1] with one more at 0.5, and the count and degree with it
    let finer = |k: &[f64], count: usize| {
        let degree = k.len() - count - 1;
        let (a, b) = (k[degree], k[count]);
        let mut out: Vec<f64> = k.iter().map(|x| (x - a) / (b - a)).collect();
        out.push(0.5);
        out.sort_by(f64::total_cmp);
        (degree, out)
    };
    let (rows, cols) = (points.len(), points[0].len());
    let top_row = points[rows - 1].iter().all(|c| (c[2] - 2.0).abs() < 1e-9);
    let ((p, ku), (q, kv)) = (finer(u_knots, rows), finer(v_knots, cols));
    let (rows, cols) = (rows + 1, cols + 1);
    let vectors = (0..rows)
        .map(|i| {
            (0..cols)
                .map(|j| {
                    let on_top = if top_row {
                        i == rows - 1 && j > 0 && j < cols - 1
                    } else {
                        j == cols - 1 && i > 0 && i < rows - 1
                    };
                    Vec3::new(0.0, if on_top { 0.5 } else { 0.0 }, 0.0)
                })
                .collect()
        })
        .collect();
    OffsetField {
        degrees: (p, q),
        u_knots: ku,
        v_knots: kv,
        vectors,
    }
}

/// A field on another net than the face's that moves an edge the top cap shares is still
/// refused: the cap's points along it are named by the net.
#[test]
fn an_edit_face_on_a_changed_net_that_moves_a_shared_edge_is_refused() {
    use solidcore_ops::surface_cvs::field_face;
    let r = wavy_wall();
    let refused = field_face(&r, wall_face(&r), &top_pushed_on_another_net(&r));
    assert!(
        matches!(&refused, Err(Error::Unsupported(why)) if why.contains("net changed")),
        "{refused:?}"
    );
}

/// [`wavy_wall`] with its spline wall split along the curve over the wave whose control points
/// stand at the heights `z`: on the wall exactly, as the wall is the wave carried along z. The
/// body, and its two spline faces.
fn split_wall(z: [f64; 4]) -> (Brep, Vec<usize>) {
    let whole = wavy_wall();
    split_along(&whole, wall_face(&whole), z)
}

/// `whole` with its face `face`, the wave's wall, split as [`split_wall`] says.
fn split_along(whole: &Brep, face: usize, z: [f64; 4]) -> (Brep, Vec<usize>) {
    let (body, order) = Body::from_record(whole, true).unwrap();
    let wave = [[0.0, 0.0], [1.0, 2.0], [3.0, 2.0], [4.0, 0.0]];
    let cut = Curve3::Nurbs {
        degree: 3,
        points: wave
            .iter()
            .zip(z)
            .map(|(&[x, y], z)| [x, y, z, 1.0])
            .collect(),
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    };
    let (split, regions) = split_face_by_curves(&body, &order, face, &[cut], 1e-6)
        .expect("the curve cuts the wall in two");
    assert_eq!(regions.len(), 2);
    (record(&split), regions.iter().map(|r| r.face).collect())
}

/// The heights of a net's points, each once.
fn heights(net: &Net) -> Vec<f64> {
    let mut z: Vec<f64> = net.points.iter().map(|p| p[2]).collect();
    z.sort_by(f64::total_cmp);
    z.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    z
}

/// A wall split level at z = 1/2 of its 2: both pieces are trims of the whole wall, which no net
/// edit takes, and each gets the net over its own box, 4 points by 2, its rows at z = 0 and 1/2
/// and at 1/2 and 2. The body is the same but for the two faces' surfaces: its edges with their
/// curves, its vertices and its volume.
#[test]
fn both_pieces_of_a_split_wall_get_nets_that_can_be_edited() {
    let (split, pieces) = split_wall([0.5; 4]);
    for &f in &pieces {
        assert!(face_net(&split, f).is_err(), "a trim of the whole wall");
    }
    let whole = wavy_wall();
    let (own, done) = own_surfaces(&split, &pieces).unwrap();
    assert_eq!(done.made, pieces);
    assert_eq!(done.left, Vec::<usize>::new());
    assert_eq!(own.edges, split.edges);
    assert_eq!(own.vertices, split.vertices);
    let mut rows: Vec<Vec<f64>> = pieces
        .iter()
        .map(|&f| {
            let net = face_net(&own, f).unwrap();
            assert_eq!(net.points.len(), 8);
            heights(&net)
        })
        .collect();
    rows.sort_by(|a, b| a[0].total_cmp(&b[0]));
    for (row, expected) in rows.iter().flatten().zip([0.0, 0.5, 0.5, 2.0]) {
        assert!((row - expected).abs() < 1e-6, "{rows:?}");
    }
    let volume = |r: &Brep| {
        let (body, _) = Body::from_record(r, true).unwrap();
        body.check_solid_allowing_kinks().unwrap();
        body.volume(1e-8).unwrap()
    };
    assert!((volume(&own) - volume(&whole)).abs() < 1e-6);
    // done once: nothing is left to do
    let (again, done) = own_surfaces(&own, &pieces).unwrap();
    assert_eq!(done, OwnSurfaces::default());
    assert_eq!(again, own);
}

/// A slanted cut follows no parameter line: both pieces stay trims of the whole wall, the record
/// as it was, and both are said.
#[test]
fn the_pieces_of_a_slanted_split_stay_trims() {
    let (split, pieces) = split_wall([0.5, 0.8, 1.1, 1.4]);
    let (own, done) = own_surfaces(&split, &pieces).unwrap();
    assert_eq!(done.made, Vec::<usize>::new());
    assert_eq!(done.left, pieces);
    assert_eq!(own, split);
}

/// A cut that leaves a piece reaching as far each way as the wall did cuts it all the same: a
/// corner cut off (the slanted edge from z = 1 to the wall's corner at z = 2), and the wall cut
/// corner to corner. Every piece stays a trim, and each is said.
#[test]
fn a_cut_piece_that_reaches_as_far_as_the_wall_is_said() {
    let third = 1.0 / 3.0;
    for z in [
        [1.0, 1.0 + third, 2.0 - third, 2.0],
        [0.0, 2.0 * third, 4.0 * third, 2.0],
    ] {
        let (split, pieces) = split_wall(z);
        let (own, done) = own_surfaces(&split, &pieces).unwrap();
        assert_eq!(done.made, Vec::<usize>::new());
        assert_eq!(done.left, pieces);
        assert_eq!(own, split);
    }
}

/// `r` with every face of its open shells used backward, as Reverse Normal leaves a sheet.
fn used_backward(r: &Brep) -> Brep {
    let mut loose = r.clone();
    for shell in &mut loose.shells {
        if let Shell::Faces { faces, .. } = shell {
            for f in faces {
                f.forward = false;
            }
        }
    }
    for e in &mut loose.edges {
        e.uses.clear();
    }
    loose.canonical().unwrap().brep
}

/// A sheet its body uses backward comes back from the kernel with every face turned over, u and v
/// exchanged. A wall's two pieces turned over are put on surfaces of their own all the same, where
/// they are boxes of the wall.
#[test]
fn a_piece_that_comes_back_turned_over_gets_its_own_surface() {
    let wave = Curve3::Nurbs {
        degree: 3,
        points: vec![
            [0.0, 0.0, 0.0, 1.0],
            [1.0, 2.0, 0.0, 1.0],
            [3.0, 2.0, 0.0, 1.0],
            [4.0, 0.0, 0.0, 1.0],
        ],
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
    };
    let up = [0.0, 0.0, 1.0];
    let sheet = extrude(&[wave], up, 2.0, 0.0, DraftCorner::Curvature, false).unwrap();
    let sheet = record(&sheet);
    for (z, boxes) in [([0.5; 4], 2), ([0.5, 0.8, 1.1, 1.4], 0)] {
        let (split, pieces) = split_along(&sheet, 0, z);
        assert_eq!(pieces.len(), 2);
        let before = used_backward(&split);
        let after = record(&Body::from_record(&before, true).unwrap().0);
        for (was, is) in before.faces.iter().zip(&after.faces) {
            assert_eq!(is.domain, [was.domain[1], was.domain[0]], "turned over");
        }
        let (_, done) = own_surfaces(&after, &[0, 1]).unwrap();
        assert_eq!((done.made.len(), done.left.len()), (boxes, 2 - boxes));
    }
}

/// Only the faces named are put on surfaces of their own, however alike the others are: the two
/// pieces of a wall split level, one named. A face named twice is one, and one the body has not is
/// refused.
#[test]
fn only_the_faces_named_change() {
    let (split, pieces) = split_wall([0.5; 4]);
    let (own, done) = own_surfaces(&split, &[]).unwrap();
    assert_eq!((own, done), (split.clone(), OwnSurfaces::default()));
    let (own, done) = own_surfaces(&split, &[pieces[1], pieces[1]]).unwrap();
    assert_eq!((done.made, done.left), (vec![pieces[1]], vec![]));
    for (n, (was, is)) in split.faces.iter().zip(&own.faces).enumerate() {
        assert_eq!(was == is, n != pieces[1], "face {n}");
    }
    let past = own_surfaces(&split, &[split.faces.len()]);
    assert!(matches!(past, Err(Error::Argument)), "{past:?}");
}

/// A cancelled call has no answer, also where nothing it does would ask: a slanted split, whose
/// pieces no net is cut for, and no face named at all.
#[test]
fn own_surfaces_stops_when_cancelled() {
    use solidcore_ops::cancel::{within, CancelToken};
    let token = CancelToken::new();
    token.cancel();
    for z in [[0.5; 4], [0.5, 0.8, 1.1, 1.4]] {
        let (split, pieces) = split_wall(z);
        for named in [pieces.as_slice(), &[]] {
            let stopped = within(&token, || own_surfaces(&split, named));
            assert!(matches!(stopped, Err(Error::Cancelled)), "{stopped:?}");
            assert!(own_surfaces(&split, named).is_ok());
        }
    }
}

/// An edge for [`one_face`]: its curve, the interval of it, and its two vertices.
type EdgeOf = (Curve, [f64; 2], [u32; 2]);

/// A use for [`one_face`]: its edge, whether the loop runs along it, and the ends of its straight
/// pcurve in the edge's own direction.
type UseOf = (u32, bool, [[f64; 2]; 2]);

/// The sheet of one face on `surface` over `domain`, its one loop the `uses` of `edges`.
fn one_face(
    surface: Surface,
    domain: [[f64; 2]; 2],
    vertices: &[[f64; 3]],
    edges: &[EdgeOf],
    uses: &[UseOf],
    tolerance: f64,
) -> Brep {
    use solidcore_record::brep::{Face, OrientedEdge, OrientedFace, Region, Vertex};
    let loose = Brep {
        version: solidcore_record::brep::VERSION,
        tolerance: 1e-6,
        regions: vec![Region {
            shells: vec![0],
            void: false,
        }],
        shells: vec![Shell::Faces {
            faces: vec![OrientedFace {
                face: 0,
                forward: true,
            }],
            wires: vec![],
        }],
        faces: vec![Face {
            surface,
            nurbs: None,
            domain,
            loops: vec![Loop::Edges {
                edges: uses
                    .iter()
                    .map(|&(edge, forward, ends)| {
                        let [a, b] = edges[edge as usize].1;
                        OrientedEdge {
                            edge,
                            forward,
                            pcurve: Curve2::Spline {
                                knots: vec![a, a, b, b],
                                points: ends.to_vec(),
                            }
                            .into(),
                        }
                    })
                    .collect(),
            }],
        }],
        edges: edges
            .iter()
            .map(|(curve, interval, vertices)| Edge {
                curve: curve.clone(),
                nurbs: None,
                interval: *interval,
                vertices: *vertices,
                tolerance,
                uses: vec![],
            })
            .collect(),
        vertices: vertices
            .iter()
            .map(|&point| Vertex { point, tolerance })
            .collect(),
    };
    loose.canonical().unwrap().brep
}

/// The straight edge from `start` to `end`, between the vertices `ends`.
fn straight(start: [f64; 3], end: [f64; 3], ends: [u32; 2]) -> EdgeOf {
    (Curve::Line { start, end }, [0.0, 1.0], ends)
}

/// A flat sheet on S(u, v) = (1000 u, v, 0) with a knot at u = 1/4, trimmed at u = `trim`. Its edge
/// there stands at x = `edge`, with a tolerance of 4e-6 mm.
fn trimmed_flat_sheet(trim: f64, edge: f64) -> Brep {
    let surface = Surface::Spline {
        u_knots: vec![0.0, 0.0, 0.25, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 1.0, 1.0],
        points: [0.0, 250.0, 1000.0]
            .iter()
            .map(|&x| vec![[x, 0.0, 0.0], [x, 1.0, 0.0]])
            .collect(),
    };
    let [a, b, c, d] = [
        [0.0, 0.0, 0.0],
        [edge, 0.0, 0.0],
        [edge, 1.0, 0.0],
        [0.0, 1.0, 0.0],
    ];
    one_face(
        surface,
        [[0.0, trim], [0.0, 1.0]],
        &[a, b, c, d],
        &[
            straight(a, b, [0, 1]),
            straight(b, c, [1, 2]),
            straight(c, d, [2, 3]),
            straight(d, a, [3, 0]),
        ],
        &[
            (0, true, [[0.0, 0.0], [trim, 0.0]]),
            (1, true, [[trim, 0.0], [trim, 1.0]]),
            (2, true, [[trim, 1.0], [0.0, 1.0]]),
            (3, true, [[0.0, 1.0], [0.0, 0.0]]),
        ],
        4e-6,
    )
}

/// [`trimmed_flat_sheet`] trimmed at u = 0.250000001, 1e-6 mm past the knot.
fn trimmed_beside_a_knot(edge: f64) -> Brep {
    trimmed_flat_sheet(0.250_000_001, edge)
}

/// Putting the side on the knot moves the surface under it by 1e-6 mm, which half its edge's 4e-6
/// allows. An edge that was 2.6e-6 off already, the other way, is then 3.6e-6 off and the face gets
/// its own surface; one that was 3.6e-6 off would be 4.6e-6 off, past its tolerance, and its face
/// stays the trim it was.
#[test]
fn a_side_is_moved_only_as_far_as_its_edge_still_lies_on_it() {
    let trim = 250.000_001;
    let near = trimmed_beside_a_knot(trim + 2.6e-6);
    let (own, done) = own_surfaces(&near, &[0]).unwrap();
    assert_eq!((done.made, done.left), (vec![0], vec![]));
    assert_eq!(own.faces[0].domain, [[0.0, 0.25], [0.0, 1.0]]);
    assert_eq!(own.edges, near.edges);
    let far = trimmed_beside_a_knot(trim + 3.6e-6);
    let (own, done) = own_surfaces(&far, &[0]).unwrap();
    assert_eq!((done.made, done.left), (vec![], vec![0]));
    assert_eq!(own, far);
}

/// [`wavy_wall`]'s spline wall split along its own parameter line a quarter of the way up its 2:
/// the line is the wave at z = 1/2, the lower piece lies before it and the upper one past it, and
/// each gets the net over its own box. The volume stays.
#[test]
fn a_wall_is_split_along_a_line_of_its_own_net() {
    let whole = wavy_wall();
    let wall = wall_face(&whole);
    let net = face_net(&whole, wall).unwrap();
    // the way the rulings run: degree 1
    let (along, knots) = if net.degree[1] == 1 {
        (Direction::V, &net.knots[1])
    } else {
        (Direction::U, &net.knots[0])
    };
    let (low, high) = (knots[0], knots[knots.len() - 1]);
    let rising = net.points[0][2] < 1.0;
    let share = if rising { 0.25 } else { 0.75 };
    let value = low + share * (high - low);
    let line = parameter_line(&whole, wall, along, value).unwrap().unwrap();
    let Curve3::Nurbs { degree, points, .. } = &line.curve else {
        panic!("a row of a net is a spline");
    };
    assert_eq!((*degree, points.len()), (3, 4));
    assert!(points.iter().all(|p| (p[2] - 0.5).abs() < 1e-12));

    let (body, order) = Body::from_record(&whole, true).unwrap();
    let (split, regions) = split_face_along_line(&body, &order, wall, &line, 1e-6).unwrap();
    let split = record(&split);
    let pieces: Vec<usize> = regions.iter().map(|r| r.face).collect();
    let past = past_parameter_line(&split, &pieces, &line).unwrap();
    for (region, past) in regions.iter().zip(past) {
        assert_eq!(past, Some((region.inside[2] > 0.5) == rising));
    }
    let (own, done) = own_surfaces(&split, &pieces).unwrap();
    assert_eq!(done.made, pieces);
    for &f in &pieces {
        assert_eq!(face_net(&own, f).unwrap().points.len(), 8);
    }
    let volume = |r: &Brep| Body::from_record(r, true).unwrap().0.volume(1e-8).unwrap();
    assert!((volume(&own) - volume(&whole)).abs() < 1e-6);
}

/// A panel on a square net, cubic both ways over [0, 1] by [0, 1], in a sheet its body uses backward:
/// the pieces come back turned over, u and v exchanged, which the nets' degrees, counts and knots
/// do not show. Split at 0.37 along u and along v, one piece is past the line and one is not, the one
/// past it that with the whole net's last row there.
#[test]
fn the_pieces_of_a_sheet_used_backward_are_told_apart() {
    let panel = loft(
        &[
            vec![cubic(0.0, [0.0, 0.4, -0.2, 0.1])],
            vec![cubic(1.0, [0.3, -0.1, 0.5, 0.0])],
            vec![cubic(2.0, [-0.2, 0.6, 0.0, 0.4])],
            vec![cubic(3.0, [0.1, 0.0, -0.3, 0.2])],
        ],
        3,
        false,
    )
    .unwrap();
    let front = record(&panel);
    for (whole, turned) in [(front.clone(), false), (used_backward(&front), true)] {
        let net = face_net(&whole, 0).unwrap();
        assert_eq!((net.degree, net.points.len()), ([3, 3], 16));
        let last = net.points.len() - 1;
        let (body, order) = Body::from_record(&whole, true).unwrap();
        for (axis, along) in [Direction::U, Direction::V].into_iter().enumerate() {
            let line = parameter_line(&whole, 0, along, 0.37).unwrap().unwrap();
            let (split, regions) = split_face_along_line(&body, &order, 0, &line, 1e-6).unwrap();
            let split = record(&split);
            let pieces: Vec<usize> = regions.iter().map(|r| r.face).collect();
            assert_eq!(pieces.len(), 2);
            // turned over or not as the body used it
            for &f in &pieces {
                let same = split.faces[f].surface == whole.faces[0].surface;
                assert_eq!(same, !turned);
            }
            let past = past_parameter_line(&split, &pieces, &line).unwrap();
            let (own, done) = own_surfaces(&split, &pieces).unwrap();
            assert_eq!(done.made, pieces);
            // the whole net's corners along the line's far side, and along its near side
            let far = [net.points[last], net.points[[12, 3][axis]]];
            let near = [net.points[0], net.points[[3, 12][axis]]];
            for (&f, past) in pieces.iter().zip(past) {
                let points = face_net(&own, f).unwrap().points;
                let has = |corners: [[f64; 3]; 2]| {
                    corners.iter().all(|c| {
                        points
                            .iter()
                            .any(|p| (0..3).all(|k| (p[k] - c[k]).abs() < 1e-9))
                    })
                };
                assert_eq!(past, Some(has(far)), "{along:?}");
                assert_eq!(past, Some(!has(near)), "{along:?}");
            }
        }
    }
}

/// The four sides of a net, each as its row or column of points.
fn sides(net: &Net) -> [Vec<[f64; 3]>; 4] {
    let at = |i: usize, j: usize| net.points[i * net.cols + j];
    let row = |i: usize| (0..net.cols).map(|j| at(i, j)).collect();
    let col = |j: usize| (0..net.rows).map(|i| at(i, j)).collect();
    [row(0), row(net.rows - 1), col(0), col(net.cols - 1)]
}

/// A panel cubic both ways, whose lines across its sections lie in no plane, split at 0.37, between
/// its knots, along u and along v. The new edge's pcurves on both pieces hold 0.37 to the last
/// digit, and a side of each piece's own net is the line [`parameter_line`] gives, point for point.
#[test]
fn both_pieces_of_a_panel_cubic_both_ways_end_on_the_line() {
    let panel = loft(
        &[
            vec![cubic(0.0, [0.0, 0.4, -0.2, 0.1])],
            vec![cubic(1.0, [0.3, -0.1, 0.5, 0.0])],
            vec![cubic(2.0, [-0.2, 0.6, 0.0, 0.4])],
            vec![cubic(3.0, [0.1, 0.0, -0.3, 0.2])],
        ],
        3,
        false,
    )
    .unwrap();
    let whole = record(&panel);
    let net = face_net(&whole, 0).unwrap();
    assert_eq!((net.degree, net.points.len()), ([3, 3], 16));
    assert_eq!(net.domain, [[0.0, 1.0], [0.0, 1.0]]);
    let (body, order) = Body::from_record(&whole, true).unwrap();
    for (axis, along) in [Direction::U, Direction::V].into_iter().enumerate() {
        let line = parameter_line(&whole, 0, along, 0.37).unwrap().unwrap();
        let ends = [[[0.37, 0.0], [0.37, 1.0]], [[0.0, 0.37], [1.0, 0.37]]];
        assert_eq!(line.uv, ends[axis]);
        let Curve3::Nurbs { points, .. } = &line.curve else {
            panic!("a row of a net is a spline");
        };
        let (split, regions) = split_face_along_line(&body, &order, 0, &line, 1e-6).unwrap();
        let split = record(&split);
        let pieces: Vec<usize> = regions.iter().map(|r| r.face).collect();
        assert_eq!(pieces.len(), 2);
        for &f in &pieces {
            let Loop::Edges { edges } = &split.faces[f].loops[0] else {
                panic!("a run of edges");
            };
            // the use whose pcurve holds 0.37 one way or the other
            let held = edges.iter().filter(|used| {
                let Curve2::Spline { points, .. } = &*used.pcurve else {
                    return false;
                };
                (0..2).any(|k| points.iter().all(|p| (p[k] - 0.37).abs() < 1e-15))
            });
            assert_eq!(held.count(), 1, "{edges:?}");
        }
        let (own, done) = own_surfaces(&split, &pieces).unwrap();
        assert_eq!((done.made, done.left), (pieces.clone(), vec![]));
        for &f in &pieces {
            let net = face_net(&own, f).unwrap();
            let on_line = |side: &Vec<[f64; 3]>| {
                let near =
                    |(p, q): (&[f64; 3], &[f64; 4])| (0..3).all(|k| (p[k] - q[k]).abs() < 1e-12);
                side.len() == points.len()
                    && (side.iter().zip(points).all(near)
                        || side.iter().rev().zip(points).all(near))
            };
            assert_eq!(
                sides(&net).iter().filter(|s| on_line(s)).count(),
                1,
                "{net:?}"
            );
        }
    }
}

/// A line that is not where its `uv` says is refused: the face's surface is not there.
#[test]
fn a_line_off_its_parameters_is_refused() {
    let whole = wavy_wall();
    let wall = wall_face(&whole);
    let net = face_net(&whole, wall).unwrap();
    let middle = net.domain[0][0].midpoint(net.domain[0][1]);
    let mut line = parameter_line(&whole, wall, Direction::U, middle)
        .unwrap()
        .unwrap();
    for end in &mut line.uv {
        end[0] = middle.midpoint(net.domain[0][1]);
    }
    let (body, order) = Body::from_record(&whole, true).unwrap();
    assert!(matches!(
        split_face_along_line(&body, &order, wall, &line, 1e-6),
        Err(Error::Argument)
    ));
}

/// No line at the ends of a face, past them, or on a flat face; a face the body has not is an
/// argument.
#[test]
fn a_face_has_no_parameter_line_at_its_ends() {
    let whole = wavy_wall();
    let wall = wall_face(&whole);
    let net = face_net(&whole, wall).unwrap();
    let ends = [net.knots[0][0], net.knots[0][net.knots[0].len() - 1]];
    for value in [ends[0], ends[1], ends[1] + 1.0] {
        assert_eq!(
            parameter_line(&whole, wall, Direction::U, value).unwrap(),
            Err(LineRefusal::Outside(ends))
        );
    }
    let flat = (0..whole.faces.len()).find(|&f| f != wall).unwrap();
    assert_eq!(
        parameter_line(&whole, flat, Direction::U, 0.5).unwrap(),
        Err(LineRefusal::NotSpline)
    );
    assert!(parameter_line(&whole, whole.faces.len(), Direction::U, 0.5).is_err());
}

/// The same sheet trimmed at u = 0.3, clear of the knot: every pcurve is exactly on its side of the
/// box already, so none moves. The edge at the trim is proved on the new surface all the same: one
/// 2.6e-6 mm off it is within its tolerance of 4e-6 mm, and one 4.4e-6 mm off it is not and its
/// face stays the trim it was.
#[test]
fn an_edge_whose_pcurve_stays_is_proved_on_the_new_surface() {
    let near = trimmed_flat_sheet(0.3, 300.0 + 2.6e-6);
    let (own, done) = own_surfaces(&near, &[0]).unwrap();
    assert_eq!((done.made, done.left), (vec![0], vec![]));
    assert_eq!(own.faces[0].domain, near.faces[0].domain);
    assert_eq!(own.faces[0].loops, near.faces[0].loops, "no pcurve moved");
    let far = trimmed_flat_sheet(0.3, 300.0 + 4.4e-6);
    let (own, done) = own_surfaces(&far, &[0]).unwrap();
    assert_eq!((done.made, done.left), (vec![], vec![0]));
    assert_eq!(own, far);
}

/// A closed wall 8 mm high on periodic knots: the uniform cubic through six points and round again
/// (knots -3 to 9, period [0, 6]). Cut across at z = 3 it keeps a whole turn, and with it the
/// periodic knots, which no net edit takes: it stays a trim and is said. The piece from u = 1.5 to
/// u = 4 below the same cut is clamped where it is cut, gets its own surface, and its net can be
/// edited.
///
/// The cubic at a knot is (P0 + 4 P1 + P2) / 6 and halfway between two (P0 + 23 P1 + 23 P2 + P3) /
/// 48: (25/6, 7.5) at u = 0, (-7.1875, 4.3125) at u = 1.5 and (25/6, -7.5) at u = 4.
#[test]
fn a_whole_turn_on_periodic_knots_stays_a_trim() {
    use solidcore_ops::surface_cvs::face_surface_net;
    let ring = [
        [10.0, 0.0],
        [5.0, 9.0],
        [-5.0, 9.0],
        [-10.0, 0.0],
        [-5.0, -9.0],
        [5.0, -9.0],
    ];
    let round: Vec<[f64; 2]> = ring.iter().copied().cycle().take(9).collect();
    let knots: Vec<f64> = (-3..=9).map(f64::from).collect();
    let wall = Surface::Spline {
        u_knots: knots.clone(),
        v_knots: vec![0.0, 0.0, 8.0, 8.0],
        points: round
            .iter()
            .map(|&[x, y]| vec![[x, y, 0.0], [x, y, 8.0]])
            .collect(),
    };
    let level = |z: f64| Curve::Spline {
        knots: knots.clone(),
        points: round.iter().map(|&[x, y]| [x, y, z]).collect(),
    };
    let at = |[x, y]: [f64; 2], z: f64| [x, y, z];

    let seam = [25.0 / 6.0, 7.5];
    let (low, high) = (at(seam, 0.0), at(seam, 3.0));
    let turn = one_face(
        wall.clone(),
        [[0.0, 6.0], [0.0, 3.0]],
        &[low, high],
        &[
            (level(0.0), [0.0, 6.0], [0, 0]),
            straight(low, high, [0, 1]),
            (level(3.0), [0.0, 6.0], [1, 1]),
        ],
        &[
            (0, true, [[0.0, 0.0], [6.0, 0.0]]),
            (1, true, [[6.0, 0.0], [6.0, 3.0]]),
            (2, false, [[0.0, 3.0], [6.0, 3.0]]),
            (1, false, [[0.0, 0.0], [0.0, 3.0]]),
        ],
        1e-6,
    );
    let (own, done) = own_surfaces(&turn, &[0]).unwrap();
    assert_eq!((done.made, done.left), (vec![], vec![0]));
    assert_eq!(own, turn);

    let (from, to) = ([-7.1875, 4.3125], [25.0 / 6.0, -7.5]);
    let corners = [at(from, 0.0), at(to, 0.0), at(to, 3.0), at(from, 3.0)];
    let piece = one_face(
        wall,
        [[1.5, 4.0], [0.0, 3.0]],
        &corners,
        &[
            (level(0.0), [1.5, 4.0], [0, 1]),
            straight(corners[1], corners[2], [1, 2]),
            (level(3.0), [1.5, 4.0], [3, 2]),
            straight(corners[0], corners[3], [0, 3]),
        ],
        &[
            (0, true, [[1.5, 0.0], [4.0, 0.0]]),
            (1, true, [[4.0, 0.0], [4.0, 3.0]]),
            (2, false, [[1.5, 3.0], [4.0, 3.0]]),
            (3, false, [[1.5, 0.0], [1.5, 3.0]]),
        ],
        1e-6,
    );
    let (own, done) = own_surfaces(&piece, &[0]).unwrap();
    assert_eq!((done.made, done.left), (vec![0], vec![]));
    assert_eq!(face_surface_net(&own, 0, 100).unwrap().edit_refusal(), None);
}
