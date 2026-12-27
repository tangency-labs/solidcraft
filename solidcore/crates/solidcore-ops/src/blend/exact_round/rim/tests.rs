//! Rims in closed form against Pappus's theorem, and against what the fillet sessions make of
//! the same body: the same faces, edges, vertices and volume.
use crate::blend::{
    blend_ordered, chamfer_sides_ordered, edge_faces_along_ordered, Blend, BlendOptions,
    ChamferSecond, Corners,
};
use crate::boolean::{boolean, BooleanOp};
use crate::provenance::{Carrier, Provenance, FIRST_ID};
use crate::{make_box, make_cone, make_cylinder, Body, Error, Order, RoomReason};
use solidcore::blend::exact_round::rim::RimSize;
use solidcore::surface::procedural_blend::{chamfer::ChamferSize, BlendRef};
use solidcore::surface::surface::{Surface, SurfaceKind};
use solidcore_record::brep as r;
use std::cell::Cell;

const PI: f64 = std::f64::consts::PI;

thread_local! {
    /// Refuses every rim, so that the sessions build the blend.
    pub(super) static LEFT_TO_THE_SESSIONS: Cell<bool> = const { Cell::new(false) };
}

/// Every fix on, as the application has them: without them the sessions trace a rim's chamfer,
/// with them it is the cone a design holds. For this thread, as the other tests set the process's.
fn all_fixes() {
    crate::session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied())
        .unwrap();
}

/// The body's faces, edges and vertices, and its surfaces' kinds, sorted.
fn counts(b: &Body) -> ([usize; 3], Vec<&'static str>) {
    let (rec, _) = b.to_record().unwrap();
    let mut kinds: Vec<&str> = rec
        .faces
        .iter()
        .map(|f| match f.surface {
            r::Surface::Plane { .. } | r::Surface::PlaneThrough { .. } => "plane",
            // (the sessions hold a straight edge's round as a cone of two equal radii)
            r::Surface::Cylinder { .. }
            | r::Surface::Cone {
                half_angle: 0.0, ..
            } => "cylinder",
            r::Surface::Cone { .. } => "cone",
            r::Surface::Torus { .. } => "torus",
            r::Surface::Blend { .. } => "blend",
            _ => "other",
        })
        .collect();
    kinds.sort_unstable();
    (
        [rec.faces.len(), rec.edges.len(), rec.vertices.len()],
        kinds,
    )
}

/// `body` with the edges `pick` takes (all of them where it takes none away) blended at `size`:
/// built in closed form (`expected`) or not, and as the sessions build it. Gives what it took
/// off (negative: put on).
fn blended(
    body: &Body,
    kind: Blend,
    size: f64,
    expected: bool,
    pick: impl Fn(&r::Brep, &r::Edge) -> bool,
) -> f64 {
    let (rec, _) = body.to_record().unwrap();
    let edges: Vec<usize> = rec
        .edges
        .iter()
        .enumerate()
        .filter(|(_, e)| pick(&rec, e))
        .map(|(i, _)| i)
        .collect();
    assert!(!edges.is_empty());
    let at: Vec<u32> = edges.iter().map(|&e| e as u32).collect();
    let direct = direct(&rec, &at, kind, &vec![size; at.len()]);
    assert_eq!(direct, expected, "{kind:?}: in closed form");
    let ours = both_ways(&rec, &format!("{kind:?}"), |b, order| {
        blend_ordered(
            b,
            order,
            kind,
            &edges,
            &[size],
            &[],
            Corners::Filled,
            BlendOptions::default(),
        )
        .unwrap();
    });
    body.volume(1e-10).unwrap() - ours.volume(1e-10).unwrap()
}

/// A rim blended past the far end of its cylinder's seam is told from the body, and only such a one
/// (the closed form declines each); two rims on one flat face are left to be read whole.
#[test]
fn a_rim_past_its_seams_end_is_told_before_the_body_is_copied() {
    let past = |b: &Body, r: f64, on_flat: usize| {
        let (rec, order) = b.to_record().unwrap();
        let picked: Vec<usize> = (0..rec.edges.len())
            .filter(|&e| rec.edges[e].vertices[0] == rec.edges[e].vertices[1])
            .take(on_flat)
            .collect();
        assert_eq!(picked.len(), on_flat);
        let at: Vec<u32> = picked.iter().map(|&e| e as u32).collect();
        let ids: Vec<_> = picked.iter().map(|&e| order.edges[e]).collect();
        let sizes = super::sizes(Blend::Round, &vec![r; on_flat]).unwrap();
        let told = crate::session::read_locked(b, |b| super::past_a_seam(b, &ids, &sizes)).unwrap();
        assert!(!told || !direct(&rec, &at, Blend::Round, &vec![r; on_flat]));
        told
    };
    let disc = make_cylinder([0.0; 3], 10.0, 1.0).unwrap();
    assert!(past(&disc, 1.5, 1));
    assert!(!past(&disc, 0.9, 1));
    assert!(past(&disc, 1.5, 2));
    // a washer's two rims on its top face
    let bore = make_cylinder([0.0, 0.0, -1.0], 6.0, 3.0).unwrap();
    let washer = boolean(disc, bore, BooleanOp::Subtract).unwrap().unwrap();
    assert!(!past(&washer, 1.5, 4));
}

/// The rim at the bottom of a V groove between two others, chamfered wider than its flanks are long,
/// is refused at the flanks' length: read at one place of the rim, as at every other. The kernel's
/// own size, less its fit margin: not whether a chamfer of it builds. With the fixes the
/// application has: without `fillet_trace_reaches_rails` the rim's corner is sought no further
/// than the flanks reach, and fails before any size is asked for.
#[test]
fn a_chamfer_wider_than_a_grooves_flanks_names_their_length() {
    all_fixes();
    let mut body = make_cone([0.0; 3], 10.0, 9.5, 0.5).unwrap();
    for (z, [low, high]) in [
        (0.5, [9.5, 10.0]),
        (1.0, [10.0, 9.5]),
        (1.5, [9.5, 10.0]),
        (2.0, [10.0, 9.5]),
        (2.5, [9.5, 10.0]),
    ] {
        let next = make_cone([0.0, 0.0, z], low, high, 0.5).unwrap();
        body = boolean(body, next, BooleanOp::Union).unwrap().unwrap();
    }
    let (rec, _) = body.to_record().unwrap();
    let (b, order) = Body::from_record(&rec, true).unwrap();
    let bottom = (0..rec.edges.len())
        .find(|&e| {
            let [s, t] = rec.edges[e].vertices;
            s == t && (rec.vertices[s as usize].point[2] - 1.5).abs() < 1e-6
        })
        .unwrap();
    let refused = crate::blend::with_estimated_sizes(|| {
        blend_ordered(
            &b,
            &order,
            Blend::Chamfer,
            &[bottom],
            &[1.5],
            &[],
            Corners::Filled,
            BlendOptions::default(),
        )
    });
    let Err(Error::TooLarge { size, why, .. }) = refused else {
        panic!("{:?}", refused.err());
    };
    assert_eq!(why, Some(RoomReason::RailLeavesFace));
    assert!((size - 0.5_f64.sqrt()).abs() < 1e-2, "{size}");
}

/// What `build` gives, `times` of its blends having come out in closed form on the kernel's body too,
/// definitions and check included: past [`direct`], a fall-back to the sessions gives the same body.
fn in_closed_form<T>(times: usize, build: impl FnOnce() -> T) -> T {
    let before = super::TAKEN.with(Cell::get);
    let out = build();
    let taken = super::TAKEN.with(Cell::get) - before;
    assert!(taken >= times, "{taken} of {times} in closed form");
    out
}

/// Whether the edges `at` of `rec` are blended at `sizes` in closed form.
fn direct(rec: &r::Brep, at: &[u32], kind: Blend, sizes: &[f64]) -> bool {
    let sizes = super::sizes(kind, sizes).unwrap();
    super::blend(&solidcore::Kernel::default(), rec, at, &sizes, &[]).is_some()
}

/// The body of `rec` after `build`, held to what the sessions alone make of it: its faces, edges,
/// vertices, volume and its chamfers' sizes on the faces they run along.
fn both_ways(rec: &r::Brep, what: &str, build: impl Fn(&Body, &Order)) -> Body {
    let run = |sessions: bool| {
        // (the picks are the record's edges, so each run takes a body made from it)
        let (b, order) = Body::from_record(rec, true).unwrap();
        LEFT_TO_THE_SESSIONS.with(|s| s.set(sessions));
        build(&b, &order);
        LEFT_TO_THE_SESSIONS.with(|s| s.set(false));
        assert!(b.check(crate::CheckLevel::All).unwrap().is_valid());
        b
    };
    let (ours, theirs) = (run(false), run(true));
    assert_eq!(counts(&ours), counts(&theirs), "{what}");
    assert_eq!(kept_sizes(&ours), kept_sizes(&theirs), "{what}");
    let v = |b: &Body| b.volume(1e-10).unwrap();
    assert!((v(&ours) - v(&theirs)).abs() < 1e-7 * v(&ours), "{what}");
    ours
}

/// Every chamfer's setback on each of its two faces, in 1e-6 mm, and whether that face is a plane,
/// as its kept definition has them, sorted.
fn kept_sizes(b: &Body) -> Vec<[(bool, i64); 2]> {
    let kept = crate::session::with_body("test", b, |_, b| {
        let mut out = Vec::new();
        for f in b.face_list().to_vec() {
            let Some(BlendRef::Exact { round, .. }) = b
                .face(f)?
                .surface
                .as_ref()
                .and_then(Surface::procedural_blend)
            else {
                continue;
            };
            let Some(chamfer) = round.chamfer() else {
                continue;
            };
            let [s0, s1] = chamfer.setbacks();
            let mut two = [(0, s0), (1, s1)].map(|(i, s)| {
                let plane = round
                    .support(i)
                    .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
                (plane, (s * 1e6).round() as i64)
            });
            two.sort_unstable();
            out.push(two);
        }
        out.sort_unstable();
        Ok(Some(out))
    });
    kept.unwrap().unwrap()
}

/// `body` with the edges `pick` takes chamfered `first` along the face of each that looks most
/// along (0, 0, `up`) and by `second` on the other, in closed form and as the sessions build it.
/// Gives what it took off (negative: put on).
fn chamfered(
    body: &Body,
    (first, second): (f64, ChamferSecond),
    up: f64,
    pick: impl Fn(&r::Brep, &r::Edge) -> bool,
) -> f64 {
    let (rec, order) = body.to_record().unwrap();
    let edges: Vec<usize> = (0..rec.edges.len())
        .filter(|&i| pick(&rec, &rec.edges[i]))
        .collect();
    let along: Vec<usize> = edges
        .iter()
        .map(|&e| {
            let [(f, l), (g, m)] =
                edge_faces_along_ordered(body, &order, e, [0.0, 0.0, up]).unwrap();
            if m > l {
                g
            } else {
                f
            }
        })
        .collect();
    let size = match second {
        ChamferSecond::Distance(d) => ChamferSize::Distances([first, d]),
        ChamferSecond::Angle(angle) => ChamferSize::DistanceAngle {
            distance: first,
            angle,
        },
    };
    let record = |list: &[usize]| list.iter().map(|&i| i as u32).collect::<Vec<u32>>();
    let direct = super::blend(
        &solidcore::Kernel::default(),
        &rec,
        &record(&edges),
        &vec![RimSize::Chamfer(size); edges.len()],
        &record(&along),
    );
    let what = format!("{size:?}, up {up}");
    assert!(direct.is_some(), "{what}: in closed form");
    let ours = both_ways(&rec, &what, |b, order| {
        chamfer_sides_ordered(b, order, &edges, &along, first, second).unwrap();
    });
    body.volume(1e-10).unwrap() - ours.volume(1e-10).unwrap()
}

/// The sizes the tests below ask, each with its second setback at a square edge.
fn two_sizes() -> [((f64, ChamferSecond), f64); 4] {
    let angle = |degrees: f64| ChamferSecond::Angle(degrees.to_radians());
    [
        ((1.0, ChamferSecond::Distance(2.0)), 2.0),
        ((2.0, ChamferSecond::Distance(1.0)), 1.0),
        ((1.0, angle(30.0)), 1.0 / 3.0f64.sqrt()),
        ((1.0, angle(60.0)), 3.0f64.sqrt()),
    ]
}

/// What a chamfer `flat` along the plane and `wall` along the cylinder takes at a square rim of
/// `radius` (Pappus), `out` of the rim or into it.
fn triangle_turned(flat: f64, wall: f64, radius: f64, out: f64) -> f64 {
    2.0 * PI * (radius + out * flat / 3.0) * (flat * wall / 2.0)
}

fn whole(_: &r::Brep, e: &r::Edge) -> bool {
    e.vertices[0] == e.vertices[1]
}

/// The area a curvature-continuous round of `size` takes off a square corner, and how far its
/// centroid is from either side: of the polygon of the corner and points of the section
/// `f a_0 + (1 - f) a_1` of the kernel's G^2 section, written out here from its definition
/// (`p_1 = t / (1 - w + w t)`, `p_2 = t (1 - w) / (1 - w t)`), not from its control points.
fn curvature_corner(size: f64) -> (f64, f64) {
    let w = solidcore::blend::fillet_section::section::GnSectionFsg::equal_area_thumbweight(
        2,
        PI / 2.0,
    )
    .unwrap();
    let at = |i: u32| {
        let t = f64::from(i) / 4000.0;
        let s = 1.0 - t;
        let f = s * s * s / (s * s * s + t * t * t);
        [
            size * f * (1.0 - t / (1.0 - w + w * t)),
            size * (1.0 - f) * t * (1.0 - w) / (1.0 - w * t),
        ]
    };
    let (mut area, mut moment) = (0.0, 0.0);
    for i in 0..4000 {
        let ([a, b], [c, d]) = (at(i), at(i + 1));
        let twice = a * d - b * c;
        area += twice / 2.0;
        moment += twice * (a + c) / 6.0;
    }
    (area, moment / area)
}

/// What a chamfer or a round of `size` takes at a square rim of `radius`: its section's area
/// turned about the axis at its centroid, `out` of the rim or into it.
fn at_square_rim(kind: Blend, size: f64, radius: f64, out: f64) -> f64 {
    let round = (1.0 - PI / 4.0) * size * size;
    let (area, centroid) = match kind {
        Blend::Chamfer => (size * size / 2.0, size / 3.0),
        Blend::Curvature => {
            let (area, centroid) = curvature_corner(size);
            // (the thumbweight is the one that takes what the round takes)
            close(area, round);
            (area, centroid)
        }
        _ => (round, size * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI))),
    };
    2.0 * PI * (radius + out * centroid) * area
}

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-6 * b.abs().max(1.0), "{a} vs {b}");
}

#[test]
fn a_cylinder_s_rims_are_blended_in_closed_form() {
    all_fixes();
    for kind in [Blend::Chamfer, Blend::Round, Blend::Curvature] {
        let body = make_cylinder([3.0, -2.0, 5.0], 10.0, 20.0).unwrap();
        let taken = blended(&body, kind, 1.5, true, whole);
        close(taken, 2.0 * at_square_rim(kind, 1.5, 10.0, -1.0));
    }
}

/// The curvature-continuous rounds of a tube's four rims, inside and outside: each one face on the
/// rim's own few control points, by its definition, which its record proves again when read.
#[test]
fn a_curvature_round_of_a_rim_is_one_turned_face_by_its_definition() {
    all_fixes();
    let tube = boolean(
        make_cylinder([0.0; 3], 10.0, 20.0).unwrap(),
        make_cylinder([0.0, 0.0, -1.0], 6.0, 22.0).unwrap(),
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let kind = Blend::Curvature;
    let taken = blended(&tube, kind, 1.0, true, whole);
    let want = at_square_rim(kind, 1.0, 10.0, -1.0) + at_square_rim(kind, 1.0, 6.0, 1.0);
    close(taken, 2.0 * want);

    let (rec, order) = tube.to_record().unwrap();
    let rims: Vec<usize> = (0..rec.edges.len())
        .filter(|&i| whole(&rec, &rec.edges[i]))
        .collect();
    blend_ordered(
        &tube,
        &order,
        kind,
        &rims,
        &[1.0],
        &[],
        Corners::Filled,
        BlendOptions::default(),
    )
    .unwrap();
    let (rec, _) = tube.to_record().unwrap();
    let nets: Vec<usize> = rec
        .faces
        .iter()
        .filter(|f| matches!(f.surface, r::Surface::Blend { .. }))
        .map(|f| match &f.nurbs {
            Some(r::Surface::RationalSpline { homogeneous, .. }) => homogeneous.len(),
            other => panic!("a turned net is rational: {other:?}"),
        })
        .collect();
    assert_eq!(nets.len(), 4);
    assert!(nets.iter().all(|n| *n < 20), "{nets:?}");
    let (again, _) = Body::from_record(&rec, true).unwrap();
    assert!(again.check(crate::CheckLevel::All).unwrap().is_valid());
    let volume = |b: &Body| b.volume(1e-10).unwrap();
    close(volume(&again), volume(&tube));
}

/// A rim of radius 1800 on a body as fine as a file can ask for keeps its closed form too: the
/// room the bound leaves for rounding grows with the radius, past a tenth of that tolerance.
#[test]
fn a_curvature_round_of_a_large_rim_is_one_turned_face() {
    all_fixes();
    let disc = make_cylinder([0.0; 3], 1800.0, 19.0).unwrap();
    let (mut rec, _) = disc.to_record().unwrap();
    rec.tolerance = 1e-7;
    let (disc, order) = Body::from_record(&rec, true).unwrap();
    let (rec, _) = disc.to_record().unwrap();
    let rim = (0..rec.edges.len())
        .find(|&i| whole(&rec, &rec.edges[i]))
        .unwrap();
    blend_ordered(
        &disc,
        &order,
        Blend::Curvature,
        &[rim],
        &[0.38],
        &[],
        Corners::Filled,
        BlendOptions::default(),
    )
    .unwrap();
    assert!(disc.check(crate::CheckLevel::All).unwrap().is_valid());
    let (rec, _) = disc.to_record().unwrap();
    let nets: Vec<usize> = rec
        .faces
        .iter()
        .filter(|f| matches!(f.surface, r::Surface::Blend { .. }))
        .map(|f| match &f.nurbs {
            Some(r::Surface::RationalSpline { homogeneous, .. }) => homogeneous.len(),
            other => panic!("a turned net is rational: {other:?}"),
        })
        .collect();
    assert!(matches!(nets.as_slice(), [n] if *n < 20), "{nets:?}");
}

/// Two chamfers that meet on the wall, and a round past the middle of the cap, have no room.
#[test]
fn rims_without_room_are_not_built_here() {
    all_fixes();
    let body = make_cylinder([0.0; 3], 10.0, 2.0).unwrap();
    let (rec, _) = body.to_record().unwrap();
    let rims: Vec<u32> = (0..rec.edges.len())
        .filter(|&i| whole(&rec, &rec.edges[i]))
        .map(|i| i as u32)
        .collect();
    let k = solidcore::Kernel::default();
    assert!(!direct(&rec, &rims, Blend::Chamfer, &[1.0, 1.0]));
    assert!(direct(&rec, &rims, Blend::Chamfer, &[0.9, 0.9]));
    assert!(!direct(&rec, &rims[..1], Blend::Round, &[5.5]));
    assert!(!direct(&rec, &rims, Blend::Curvature, &[1.0, 1.0]));
    assert!(direct(&rec, &rims, Blend::Curvature, &[0.9, 0.9]));
    // 0.9 and 1.2 fit the wall of 2 only with the smaller of them on it at both rims; and a face
    // that is not the rim's takes no size
    let sizes = [RimSize::Chamfer(ChamferSize::Distances([0.9, 1.2])); 2];
    let faces = |e: u32, plane: bool| {
        (0..rec.faces.len())
            .find(|&f| {
                let r::Loop::Edges { edges } = &rec.faces[f].loops[0] else {
                    return false;
                };
                edges.iter().any(|u| u.edge == e)
                    && plane
                        == matches!(
                            rec.faces[f].surface,
                            r::Surface::Plane { .. } | r::Surface::PlaneThrough { .. }
                        )
            })
            .unwrap() as u32
    };
    let first = [faces(rims[0], true), faces(rims[1], true)];
    assert!(super::blend(&k, &rec, &rims, &sizes, &first).is_none());
    let first = [faces(rims[0], true), faces(rims[1], false)];
    assert!(super::blend(&k, &rec, &rims, &sizes, &first).is_none());
    let first = [faces(rims[0], false), faces(rims[1], false)];
    assert!(super::blend(&k, &rec, &rims, &sizes, &first).is_some());
    let first = [faces(rims[1], true), faces(rims[1], false)];
    assert!(super::blend(&k, &rec, &rims, &sizes, &first).is_none());
}

/// A plate 40 x 40 x 10, its uprights rounded by 4, with holes of radius 3 at `holes`.
fn plate_with(holes: &[[f64; 2]]) -> Body {
    let mut plate = make_box([0.0; 3], [40.0, 40.0, 10.0]).unwrap();
    let (rec, order) = plate.to_record().unwrap();
    let uprights: Vec<usize> = (0..rec.edges.len())
        .filter(|&i| {
            let [a, b] = rec.edges[i]
                .vertices
                .map(|v| rec.vertices[v as usize].point);
            a[2] != b[2]
        })
        .collect();
    blend_ordered(
        &plate,
        &order,
        Blend::Round,
        &uprights,
        &[4.0],
        &[],
        Corners::Filled,
        BlendOptions::default(),
    )
    .unwrap();
    for [x, y] in holes {
        plate = boolean(
            plate,
            make_cylinder([*x, *y, -1.0], 3.0, 12.0).unwrap(),
            BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap();
    }
    plate
}

/// Every edge of a plate's top and bottom: `(record index, the face of it that looks up most)`.
fn level_edges(body: &Body) -> (r::Brep, Vec<usize>, Vec<usize>) {
    let (rec, order) = body.to_record().unwrap();
    let edges: Vec<usize> = (0..rec.edges.len())
        .filter(|&i| {
            let [a, b] = rec.edges[i]
                .vertices
                .map(|v| rec.vertices[v as usize].point[2]);
            a == b
        })
        .collect();
    let along = edges
        .iter()
        .map(|&e| {
            let [(f, l), (g, m)] =
                edge_faces_along_ordered(body, &order, e, [0.0, 0.0, 1.0]).unwrap();
            if m > l {
                g
            } else {
                f
            }
        })
        .collect();
    (rec, edges, along)
}

/// What the call makes in closed form and as the sessions do: both build the same body (or `None`:
/// both refuse, with the same error and, where they name one, the same size).
fn same_either_way(
    rec: &r::Brep,
    what: &str,
    build: impl Fn(&Body, &Order) -> crate::Result<()>,
) -> Option<([usize; 3], f64)> {
    let run = |sessions: bool| {
        let (b, order) = Body::from_record(rec, true).unwrap();
        LEFT_TO_THE_SESSIONS.with(|s| s.set(sessions));
        let made = build(&b, &order);
        LEFT_TO_THE_SESSIONS.with(|s| s.set(false));
        made.map(|()| b)
    };
    match (run(false), run(true)) {
        (Ok(ours), Ok(theirs)) => {
            assert_eq!(counts(&ours), counts(&theirs), "{what}");
            let v = |b: &Body| b.volume(1e-10).unwrap();
            assert!((v(&ours) - v(&theirs)).abs() < 1e-7 * v(&ours), "{what}");
            Some((counts(&ours).0, v(&ours)))
        }
        (
            Err(Error::TooLarge {
                size, kind, why, ..
            }),
            Err(Error::TooLarge {
                size: s,
                kind: k,
                why: w,
                ..
            }),
        ) => {
            assert_eq!((kind, why), (k, w), "{what}");
            assert_eq!(why, Some(RoomReason::BandsOverlap), "{what}");
            close(size, s);
            None
        }
        (Err(ours), Err(theirs)) => {
            assert_eq!(ours, theirs, "{what}");
            None
        }
        (ours, theirs) => panic!("{what}: {:?} and {:?}", ours.err(), theirs.err()),
    }
}

/// Whether the sessions are told not to try the edges `at` of `rec` at `size`.
fn told_no_room(rec: &r::Brep, at: &[usize], size: RimSize, along: &[usize]) -> bool {
    let record = |list: &[usize]| list.iter().map(|&i| i as u32).collect::<Vec<u32>>();
    super::refused(rec, &record(at), &vec![size; at.len()], &record(along)).is_some()
}

/// Two holes 2 apart, and a hole 2 from the plate's side: blends of a hair under half of that
/// are built in closed form; of half of it they touch at a point, which the sessions make a vertex
/// of both contacts; of a hair more their strips overlap, and they are refused: before the
/// sessions, in the sessions' words, where those name no size. The rims alone, and with both
/// outlines.
#[test]
fn strips_that_overlap_are_refused_as_the_sessions_refuse_them() {
    all_fixes();
    let [apart, by_the_side] =
        [[[16.0, 20.0], [24.0, 20.0]], [[20.0, 5.0], [20.0, 25.0]]].map(|holes| plate_with(&holes));
    for (body, outlines) in [(&apart, false), (&by_the_side, true)] {
        let (rec, edges, along) = level_edges(body);
        let (edges, along): (Vec<usize>, Vec<usize>) = edges
            .into_iter()
            .zip(along)
            .filter(|(e, _)| outlines || whole(&rec, &rec.edges[*e]))
            .unzip();
        let faces = rec.faces.len();
        for size in [0.99, 1.0, 1.01] {
            for kind in [Blend::Chamfer, Blend::Round] {
                let what = format!("{kind:?} {size}, outlines {outlines}");
                let made = same_either_way(&rec, &what, |b, order| {
                    blend_ordered(
                        b,
                        order,
                        kind,
                        &edges,
                        &[size],
                        &[],
                        Corners::Filled,
                        BlendOptions::default(),
                    )
                    .map(|_| ())
                });
                assert_eq!(made.is_some(), size <= 1.0, "{what}");
                // a point where two contacts touch splits no face here
                if let Some(([made, ..], _)) = made {
                    assert_eq!(made, faces + edges.len(), "{what}");
                }
                let asked = match kind {
                    Blend::Chamfer => RimSize::Chamfer(ChamferSize::Distances([size; 2])),
                    _ => RimSize::Round(size),
                };
                // the sessions look for the size to name at 32 places along each edge: 5.6 degrees
                // off the holes' nearest points, where strips of 1.01 do not overlap yet, so they
                // name none, and at larger sizes one. Theirs to say
                assert!(!told_no_room(&rec, &edges, asked, &[]), "{what}");
            }
        }
        // 1 along the top and 2 along the bottom: 2 + 2 on 2
        let what = format!("1 x 2, outlines {outlines}");
        let made = same_either_way(&rec, &what, |b, order| {
            let second = ChamferSecond::Distance(2.0);
            chamfer_sides_ordered(b, order, &edges, &along, 1.0, second)
        });
        assert!(made.is_none(), "{what}");
        let asked = RimSize::Chamfer(ChamferSize::Distances([1.0, 2.0]));
        assert!(told_no_room(&rec, &edges, asked, &along), "{what}");
    }
    // the holes 8 from each other: 2 has room on both faces
    let far = plate_with(&[[13.0, 20.0], [27.0, 20.0]]);
    let (rec, edges, along) = level_edges(&far);
    let asked = RimSize::Chamfer(ChamferSize::Distances([1.0, 2.0]));
    assert!(!told_no_room(&rec, &edges, asked, &along));
    // an outline with sharp corners: the sessions name the scale at which its opposite sides would
    // meet, though it is the hole's strip that overlaps
    let sharp = boolean(
        make_box([0.0; 3], [40.0, 40.0, 10.0]).unwrap(),
        make_cylinder([20.0, 5.0, -1.0], 3.0, 12.0).unwrap(),
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let (rec, edges, along) = level_edges(&sharp);
    assert!(!told_no_room(&rec, &edges, asked, &along));
}

/// A shaft with a boss on it and a hole through both: the boss's foot (concave), and the rims at
/// the top of the shaft, the boss and the hole, by two distances and by an angle. The first runs
/// along the plane faces with the direction up, and along the walls with it down.
#[test]
fn a_chamfer_of_two_sizes_keeps_each_on_its_face_at_every_rim() {
    all_fixes();
    let body = boolean(
        make_cylinder([0.0; 3], 20.0, 20.0).unwrap(),
        make_cylinder([0.0, 0.0, 20.0], 12.0, 15.0).unwrap(),
        BooleanOp::Union,
    )
    .unwrap()
    .unwrap();
    let body = boolean(
        body,
        make_cylinder([0.0, 0.0, -1.0], 5.0, 40.0).unwrap(),
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let over_the_bottom = |rec: &r::Brep, e: &r::Edge| {
        whole(rec, e) && rec.vertices[e.vertices[0] as usize].point[2] > 1.0
    };
    for (size, second) in two_sizes() {
        for (up, flat, wall) in [(1.0, size.0, second), (-1.0, second, size.0)] {
            let taken = chamfered(&body, size, up, over_the_bottom);
            let want = triangle_turned(flat, wall, 20.0, -1.0)
                + triangle_turned(flat, wall, 12.0, -1.0)
                + triangle_turned(flat, wall, 5.0, 1.0)
                - triangle_turned(flat, wall, 12.0, 1.0);
            close(taken, want);
        }
    }
}

/// The rim between a cylinder and a cone that leans in by 45 degrees, a wedge of 135: the triangle
/// of its feet turned about the axis. The cone faces up more. An angle of 60 degrees does not
/// meet the other wall there.
#[test]
fn a_chamfer_of_two_sizes_beside_a_cone_is_its_feet_s_triangle_turned() {
    all_fixes();
    let body = boolean(
        make_cylinder([0.0; 3], 10.0, 20.0).unwrap(),
        make_cone([0.0, 0.0, 20.0], 10.0, 5.0, 5.0).unwrap(),
        BooleanOp::Union,
    )
    .unwrap()
    .unwrap();
    let at_20 = |rec: &r::Brep, e: &r::Edge| {
        whole(rec, e) && (rec.vertices[e.vertices[0] as usize].point[2] - 20.0).abs() < 1e-9
    };
    let angle = 30.0f64.to_radians();
    let by_angle = angle.sin() / (0.75 * PI + angle).sin();
    for (size, second) in [
        ((1.0, ChamferSecond::Distance(2.0)), 2.0),
        ((2.0, ChamferSecond::Distance(1.0)), 1.0),
        ((1.0, ChamferSecond::Angle(angle)), by_angle),
    ] {
        for (up, cone, wall) in [(1.0, size.0, second), (-1.0, second, size.0)] {
            let taken = chamfered(&body, size, up, at_20);
            let out = cone * std::f64::consts::FRAC_1_SQRT_2;
            close(taken, 2.0 * PI * (10.0 - out / 3.0) * (out * wall / 2.0));
        }
    }
    let (rec, _) = body.to_record().unwrap();
    let rim = (0..rec.edges.len())
        .find(|&i| at_20(&rec, &rec.edges[i]))
        .unwrap() as u32;
    let sixty = RimSize::Chamfer(ChamferSize::DistanceAngle {
        distance: 1.0,
        angle: 2.0 * angle,
    });
    let k = solidcore::Kernel::default();
    assert!(super::blend(&k, &rec, &[rim], &[sixty], &[]).is_none());
}

/// A plate with four rounded uprights and four holes: the holes' rims and the outlines of the top
/// and of the bottom in one call, by one distance, by two and by an angle, and the top's outline
/// alone. Top and bottom take their first distance on the same or on the other kind of face, as
/// the direction says. By Pappus: a strip along the lines, a turned triangle at each corner.
#[test]
fn a_rounded_plate_s_holes_and_outlines_are_chamfered_at_once() {
    all_fixes();
    let mut plate = make_box([0.0; 3], [40.0, 40.0, 10.0]).unwrap();
    let (rec, order) = plate.to_record().unwrap();
    let uprights: Vec<usize> = (0..rec.edges.len())
        .filter(|&i| {
            let [a, b] = rec.edges[i]
                .vertices
                .map(|v| rec.vertices[v as usize].point);
            a[2] != b[2]
        })
        .collect();
    blend_ordered(
        &plate,
        &order,
        Blend::Round,
        &uprights,
        &[5.0],
        &[],
        Corners::Filled,
        BlendOptions::default(),
    )
    .unwrap();
    for (x, y) in [(12.0, 12.0), (28.0, 12.0), (12.0, 28.0), (28.0, 28.0)] {
        plate = boolean(
            plate,
            make_cylinder([x, y, -1.0], 4.0, 12.0).unwrap(),
            BooleanOp::Subtract,
        )
        .unwrap()
        .unwrap();
    }
    let level = |rec: &r::Brep, e: &r::Edge| {
        let [a, b] = e.vertices.map(|v| rec.vertices[v as usize].point[2]);
        a == b
    };
    let top = |rec: &r::Brep, e: &r::Edge| {
        level(rec, e) && !whole(rec, e) && rec.vertices[e.vertices[0] as usize].point[2] > 5.0
    };
    // four lines of 30, four quarters of radius 5
    let outline =
        |flat: f64, wall: f64| 60.0 * flat * wall + triangle_turned(flat, wall, 5.0, -1.0);
    let holes = |flat: f64, wall: f64| 4.0 * triangle_turned(flat, wall, 4.0, 1.0);
    let both = |flat: f64, wall: f64| outline(flat, wall) + holes(flat, wall);
    // (the two outlines are chains that run opposite ways about their faces' normals)
    close(
        in_closed_form(1, || blended(&plate, Blend::Chamfer, 1.0, true, level)),
        2.0 * both(1.0, 1.0),
    );
    for (size, second) in two_sizes() {
        let taken = in_closed_form(1, || chamfered(&plate, size, 1.0, level));
        close(taken, both(size.0, second) + both(second, size.0));
        for (up, flat, wall) in [(1.0, size.0, second), (-1.0, second, size.0)] {
            close(chamfered(&plate, size, up, top), outline(flat, wall));
        }
    }
}

/// Every edge of a plate with a hole, by two distances: the box's corners are where the three
/// chamfers' planes meet, as the sessions' are, whichever of an upright's two faces, which look up
/// alike, takes the first.
#[test]
fn a_plate_s_edges_and_hole_are_chamfered_by_two_sizes_at_once() {
    all_fixes();
    let plate = boolean(
        make_box([0.0; 3], [30.0, 30.0, 12.0]).unwrap(),
        make_cylinder([15.0, 15.0, -1.0], 5.0, 14.0).unwrap(),
        BooleanOp::Subtract,
    )
    .unwrap()
    .unwrap();
    let sharp = |rec: &r::Brep, e: &r::Edge| {
        whole(rec, e)
            || e.vertices.iter().all(|&v| {
                let p = rec.vertices[v as usize].point;
                [0.0, 30.0].contains(&p[0]) && [0.0, 30.0].contains(&p[1])
            })
    };
    let hole = triangle_turned(1.0, 2.0, 5.0, 1.0) + triangle_turned(2.0, 1.0, 5.0, 1.0);
    // each of the box's edges takes 1 x 2 / 2 a millimetre, less what they share at the corners
    let edges = 8.0 * 30.0 + 4.0 * 12.0;
    let taken = chamfered(&plate, (1.0, ChamferSecond::Distance(2.0)), 1.0, sharp);
    assert!(
        taken < hole + edges && taken > hole + edges - 8.0 * 8.0,
        "{taken}"
    );
}

/// Which of the input's faces each face stands for: both sides of a split keep it.
#[derive(Clone, Debug, PartialEq)]
struct FromFace(usize);

impl Provenance for FromFace {
    const ID: u64 = FIRST_ID + 105;

    fn split(&self, _: Option<&Self>) -> Option<Self> {
        Some(self.clone())
    }

    fn merge(&self, _: Option<&Self>) -> Option<Self> {
        None
    }

    fn coincident(&self, _: Option<&Self>) -> Option<Self> {
        None
    }
}

/// Per face: what it came from, its loops, its uses, and what the faces across its edges came from.
type Origins = Vec<(Option<usize>, usize, usize, Vec<Option<usize>>)>;

/// `body` with the edges `pick` takes blended at `size` in closed form and by the sessions: the
/// same counts and volume ([`blended`]), and the same faces with the same origin, each with as many
/// loops and edges and, across those edges, neighbours of the same origins. Gives what it took
/// off and how many faces the input's face most split stands for.
fn blended_with_origins(
    body: &Body,
    kind: Blend,
    size: f64,
    pick: impl Fn(&r::Brep, &r::Edge) -> bool,
) -> (f64, usize) {
    let taken = blended(body, kind, size, true, &pick);
    let (rec, _) = body.to_record().unwrap();
    let edges: Vec<usize> = (0..rec.edges.len())
        .filter(|&i| pick(&rec, &rec.edges[i]))
        .collect();
    let run = |sessions: bool| -> Origins {
        let (b, order) = Body::from_record(&rec, true).unwrap();
        let tags = (0..rec.faces.len())
            .map(|i| (Carrier::Face(i), FromFace(i)))
            .collect();
        b.attach(&order, tags).unwrap();
        LEFT_TO_THE_SESSIONS.with(|s| s.set(sessions));
        blend_ordered(
            &b,
            &order,
            kind,
            &edges,
            &[size],
            &[],
            Corners::Filled,
            BlendOptions::default(),
        )
        .unwrap();
        LEFT_TO_THE_SESSIONS.with(|s| s.set(false));
        let (made, order) = b.to_record().unwrap();
        let from: Vec<Option<usize>> = b
            .carried::<FromFace>(&order)
            .unwrap()
            .faces
            .into_iter()
            .map(|f| f.map(|f| f.0))
            .collect();
        let mut out: Origins = made
            .faces
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let uses: Vec<u32> = f
                    .loops
                    .iter()
                    .flat_map(|l| match l {
                        r::Loop::Edges { edges } => edges.iter().map(|u| u.edge).collect(),
                        r::Loop::Vertex { .. } => Vec::new(),
                    })
                    .collect();
                let mut across: Vec<Option<usize>> = uses
                    .iter()
                    .flat_map(|e| &made.edges[*e as usize].uses)
                    .filter(|u| u.face as usize != i)
                    .map(|u| from[u.face as usize])
                    .collect();
                across.sort_unstable();
                (from[i], f.loops.len(), uses.len(), across)
            })
            .collect();
        out.sort_unstable();
        out
    };
    let (ours, theirs) = (run(false), run(true));
    assert_eq!(ours, theirs, "{kind:?}");
    let most = (0..rec.faces.len())
        .map(|i| ours.iter().filter(|f| f.0 == Some(i)).count())
        .max()
        .unwrap();
    (taken, most)
}

/// A plate of 30 x 30 x 10 with uprights rounded to 4 and nine holes of 3, 2 from its sides and 4
/// from each other: at 1 the holes' strips and the outline's just touch, on their own circles or
/// at their seams. The corner holes touch two sides each and cut the corners of both flat faces
/// off, so each becomes five faces, every one the input's face; the middle hole stays a loop.
#[test]
fn strips_that_touch_the_outline_s_split_the_face_as_the_sessions_do() {
    all_fixes();
    let mut plate = make_box([0.0; 3], [30.0, 30.0, 10.0]).unwrap();
    let (rec, order) = plate.to_record().unwrap();
    let height = |rec: &r::Brep, e: &r::Edge| e.vertices.map(|v| rec.vertices[v as usize].point[2]);
    let uprights: Vec<usize> = (0..rec.edges.len())
        .filter(|&i| {
            let [a, b] = height(&rec, &rec.edges[i]);
            a != b
        })
        .collect();
    blend_ordered(
        &plate,
        &order,
        Blend::Round,
        &uprights,
        &[4.0],
        &[],
        Corners::Filled,
        BlendOptions::default(),
    )
    .unwrap();
    for x in [5.0, 15.0, 25.0] {
        for y in [5.0, 15.0, 25.0] {
            let hole = make_cylinder([x, y, -1.0], 3.0, 12.0).unwrap();
            plate = boolean(plate, hole, BooleanOp::Subtract).unwrap().unwrap();
        }
    }
    let level = |rec: &r::Brep, e: &r::Edge| {
        let [a, b] = height(rec, e);
        a == b
    };
    for kind in [Blend::Chamfer, Blend::Round] {
        let (taken, most) = in_closed_form(2, || blended_with_origins(&plate, kind, 1.0, level));
        assert_eq!(most, 5, "{kind:?}");
        let section = if kind == Blend::Chamfer {
            0.5
        } else {
            1.0 - PI / 4.0
        };
        // four lines of 22 and four quarters of radius 4, and nine holes, on both faces
        let outline = 88.0 * section + at_square_rim(kind, 1.0, 4.0, -1.0);
        let holes = 9.0 * at_square_rim(kind, 1.0, 3.0, 1.0);
        close(taken, 2.0 * (outline + holes));
        // short of touching, the holes and the outline are blended at once too
        in_closed_form(1, || blended(&plate, kind, 0.9, true, level));
    }
}

/// Four holes of 3 in a ring, 2 from each other: at 1 their strips touch each other alone, and the
/// piece of each flat face between them comes off as a face inside the ring.
#[test]
fn a_ring_of_holes_whose_strips_touch_cuts_out_the_face_between_them() {
    all_fixes();
    let mut plate = make_box([0.0; 3], [40.0, 40.0, 10.0]).unwrap();
    for (x, y) in [(16.0, 16.0), (24.0, 16.0), (16.0, 24.0), (24.0, 24.0)] {
        let hole = make_cylinder([x, y, -1.0], 3.0, 12.0).unwrap();
        plate = boolean(plate, hole, BooleanOp::Subtract).unwrap().unwrap();
    }
    for kind in [Blend::Chamfer, Blend::Round] {
        let (taken, most) = blended_with_origins(&plate, kind, 1.0, whole);
        assert_eq!(most, 2, "{kind:?}");
        close(taken, 8.0 * at_square_rim(kind, 1.0, 3.0, 1.0));
    }
}

/// Two holes of 3 set askew, 6 apart each way: at 1 the boxes round their blends overlap, the
/// blends do not (8.49 between the centres, 4 to each contact).
#[test]
fn holes_set_askew_are_blended_at_once() {
    all_fixes();
    let plate = plate_with(&[[16.0, 16.0], [22.0, 22.0]]);
    for kind in [Blend::Chamfer, Blend::Round] {
        let taken = blended(&plate, kind, 1.0, true, whole);
        close(taken, 4.0 * at_square_rim(kind, 1.0, 3.0, 1.0));
    }
}

/// A shaft of two diameters with a cone on its end: square rims convex and concave and rims
/// beside the cone, all at once. The square ones by Pappus; the cone's by the triangle of its
/// feet.
#[test]
fn a_stepped_shaft_s_rims_are_blended_at_once() {
    all_fixes();
    for kind in [Blend::Chamfer, Blend::Round, Blend::Curvature] {
        let shaft = boolean(
            make_cylinder([0.0; 3], 10.0, 20.0).unwrap(),
            make_cylinder([0.0, 0.0, 20.0], 6.0, 15.0).unwrap(),
            BooleanOp::Union,
        )
        .unwrap()
        .unwrap();
        let taken = blended(&shaft, kind, 0.5, true, whole);
        let want = at_square_rim(kind, 0.5, 10.0, -1.0) * 2.0 - at_square_rim(kind, 0.5, 6.0, 1.0)
            + at_square_rim(kind, 0.5, 6.0, -1.0);
        close(taken, want);
    }
    let body = boolean(
        make_cylinder([0.0; 3], 10.0, 20.0).unwrap(),
        make_cone([0.0, 0.0, 20.0], 10.0, 5.0, 5.0).unwrap(),
        BooleanOp::Union,
    )
    .unwrap()
    .unwrap();
    // the rim at z = 20, r 10: the cone leans in by 45 degrees, the wedge is 135
    let at_20 = |rec: &r::Brep, e: &r::Edge| {
        whole(rec, e) && (rec.vertices[e.vertices[0] as usize].point[2] - 20.0).abs() < 1e-9
    };
    assert!(blended(&body, Blend::Curvature, 0.5, true, at_20) > 0.0);
    let d = 0.5f64;
    let half = d * std::f64::consts::FRAC_1_SQRT_2;
    let taken = blended(&body, Blend::Chamfer, d, true, at_20);
    close(taken, 2.0 * PI * (10.0 - half / 3.0) * (d * half / 2.0));
}

/// A plate with four holes: every hole's two rims and the plate's twelve edges in one call. The
/// plate's own chamfers and rounds are measured on the plate without holes.
#[test]
fn a_plate_s_holes_and_edges_are_blended_at_once() {
    all_fixes();
    let size = [40.0, 40.0, 10.0];
    for kind in [Blend::Chamfer, Blend::Round] {
        let bare = make_box([0.0; 3], size).unwrap();
        let (_, order) = bare.to_record().unwrap();
        let all: Vec<usize> = (0..12).collect();
        let before = bare.volume(1e-10).unwrap();
        blend_ordered(
            &bare,
            &order,
            kind,
            &all,
            &[1.0],
            &[],
            Corners::Filled,
            BlendOptions::default(),
        )
        .unwrap();
        let edges = before - bare.volume(1e-10).unwrap();
        let mut plate = make_box([0.0; 3], size).unwrap();
        for (x, y) in [(10.0, 10.0), (30.0, 10.0), (10.0, 30.0), (30.0, 30.0)] {
            plate = boolean(
                plate,
                make_cylinder([x, y, -1.0], 5.0, 12.0).unwrap(),
                BooleanOp::Subtract,
            )
            .unwrap()
            .unwrap();
        }
        let sharp = |rec: &r::Brep, e: &r::Edge| {
            // every edge but the holes' seams
            whole(rec, e) || {
                let [a, b] = e.vertices.map(|v| rec.vertices[v as usize].point);
                [a, b]
                    .iter()
                    .all(|p| [0.0, 40.0].contains(&p[0]) && [0.0, 40.0].contains(&p[1]))
            }
        };
        let taken = blended(&plate, kind, 1.0, true, sharp);
        close(taken, edges + 8.0 * at_square_rim(kind, 1.0, 5.0, 1.0));
    }
}

/// A rim given as two arcs, both picked: the pieces are joined first as the sessions join them,
/// so the result is theirs.
#[test]
fn a_rim_in_two_arcs_is_the_sessions_result() {
    all_fixes();
    for kind in [Blend::Chamfer, Blend::Round, Blend::Curvature] {
        let body = make_cylinder([0.0; 3], 10.0, 20.0).unwrap();
        let (rec, order) = body.to_record().unwrap();
        let top = |rec: &r::Brep, e: &r::Edge| {
            e.vertices
                .iter()
                .all(|&v| (rec.vertices[v as usize].point[2] - 20.0).abs() < 1e-9)
        };
        let rim = rec.edges.iter().position(|e| top(&rec, e)).unwrap();
        let start = rec.vertices[rec.edges[rim].vertices[0] as usize].point;
        let (split, _) =
            crate::trim::split_edges_at(&body, &order, &[(rim, [-start[0], -start[1], 20.0])])
                .unwrap()
                .unwrap();
        // (the pieces themselves are no whole rim)
        let taken = blended(&split, kind, 1.0, false, top);
        close(taken, at_square_rim(kind, 1.0, 10.0, -1.0));
    }
}
