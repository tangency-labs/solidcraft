// Written for solidcorex. Apache-2.0.
//! Opening records (research 86 `IS3`): exact records open with no raise and their closed-form
//! measures; recorded tolerances become stated accuracies; a vertex off its edges is refused
//! exactly and healed by one measured raise; a face turned against its neighbours (with its own
//! copies of their edges) is refused exactly and stitched and oriented by a heal.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::expect_used
)]

mod common;

use common::fixtures::*;
use scx_brep::op::{Cx, NoTrace, Proofs, Scratch, Settings, WarningKind};
use scx_brep::{
    Brep, Document, Entity, FinishCause, GeometryCause, OrientationCause, PcurveWriteError,
};
use solidcraft_solidcore_compat::build::BuildCause;
use solidcraft_solidcore_compat::record::{self, Loop, Region, Site, StructureCause};
use solidcraft_solidcore_compat::{OpenCause, OpenError, Opened, Trust, open};
use scx_mass::{MassSpec, RelAccuracy, mass};
use scx_num::cert::{Basis, Owed};
use scx_num::error::ErrorKind;
use scx_num::vector3d::Point3;

fn run<R>(f: impl FnOnce(&mut Cx<'_>) -> R) -> R {
    let (doc, settings, stop) = (Document::default(), Settings::new(), Stop::new());
    let mut scratch = Scratch::default();
    let mut cx = Cx::new(&doc, &settings, &mut scratch, &stop, &NoTrace);
    f(&mut cx)
}

use scx_num::budget::Stop;

fn opened(r: &record::Brep, trust: Trust) -> Result<Opened, OpenError> {
    run(|cx| open(r, trust, cx))
}

/// (volume, area) of `b`.
fn measures(b: &Brep) -> (f64, f64) {
    run(|cx| {
        let spec = MassSpec::new(RelAccuracy::new(1e-10).unwrap()).with_about(Point3::ORIGIN);
        let m = mass(b, &spec, cx.scratch, &mut cx.budget(), cx.stop).unwrap();
        (m.volume, m.area)
    })
}

fn near(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: {a} against {b}");
}

/// `asinh 1 = ln(1 + sqrt 2)`.
const ASINH_1: f64 = 0.881_373_587_019_543;

const TETRA_AREA: f64 = 1.5 + 0.866_025_403_784_438_6;

#[test]
fn an_exact_record_opens_with_nothing_healed_at_either_trust() {
    for trust in [Trust::Exact, Trust::Heal] {
        let o = opened(&tetra(), trust).unwrap();
        assert!(o.report.raised.is_empty() && o.report.warnings.is_empty());
        assert!(o.changes.is_empty() && o.stitched.is_none());
        let (v, a) = measures(&o.body);
        near(v, 1.0 / 6.0, 1e-12, "volume");
        near(a, TETRA_AREA, 1e-12, "area");
        // The index reads back both ways.
        for (k, &f) in o.index.faces.iter().enumerate() {
            assert_eq!(o.index.face_of(f), Some(k as u32));
        }
        for (k, &v) in o.index.vertices.iter().enumerate() {
            assert_eq!(
                o.index.site_of(Entity::Vertex(v)),
                Some(Site::Vertex(k as u32))
            );
        }
    }
    let o = opened(&hollow(), Trust::Exact).unwrap();
    near(
        measures(&o.body).0,
        (1.0 - 1e-3) / 6.0,
        1e-12,
        "hollow volume",
    );
}

#[test]
fn a_tolerance_past_the_zone_is_a_stated_accuracy_of_half_of_it() {
    let mut r = tetra();
    r.vertices[1].tolerance = 1e-3;
    r.edges[0].tolerance = 4e-4;
    // The default zone's diameter, written with rounding: within the zone.
    r.vertices[2].tolerance = 2.000_000_000_1e-5;
    let o = opened(&r, Trust::Exact).unwrap();
    let v = o.body.vertex(o.index.vertices[1]).unwrap();
    let acc = v.accuracy().unwrap();
    assert_eq!(acc.basis, Basis::Stated);
    near(acc.acc.length().mm(), 5e-4, 0.0, "vertex accuracy");
    let e = o.body.edge(o.index.edges[0]).unwrap();
    near(
        e.accuracy().unwrap().acc.length().mm(),
        2e-4,
        0.0,
        "edge accuracy",
    );
    assert!(
        o.body
            .vertex(o.index.vertices[2])
            .unwrap()
            .accuracy()
            .is_none()
    );
    assert!(
        o.body
            .vertex(o.index.vertices[0])
            .unwrap()
            .accuracy()
            .is_none()
    );
    assert!(o.report.raised.is_empty());
}

/// The tetrahedron with vertex 3 (the apex) moved `by` along z, its edges left where they were.
fn apex_off(by: f64) -> record::Brep {
    let mut r = tetra();
    let apex = r
        .vertices
        .iter()
        .position(|v| v.point == [0., 0., 1.])
        .unwrap();
    r.vertices[apex].point[2] += by;
    r
}

#[test]
fn a_vertex_off_its_edges_is_refused_exactly_and_raised_once_by_a_heal() {
    let r = apex_off(3e-4);
    let e = opened(&r, Trust::Exact).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Refused, "{e}");
    assert!(
        matches!(
            e.cause,
            OpenCause::Finish(FinishCause::Geometry(
                GeometryCause::EdgeEndOffVertex { .. }
            ))
        ),
        "{e:?}"
    );
    assert!(matches!(e.site, Some(Site::Edge(_))), "{e:?}");

    let o = opened(&r, Trust::Heal).unwrap();
    assert_eq!(o.report.raised.len(), 1, "{:?}", o.report.raised);
    let raise = o.report.raised[0];
    let Entity::Vertex(v) = raise.entity else {
        panic!("{raise:?}")
    };
    let apex = o.index.vertex_of(v).unwrap();
    assert_eq!(r.vertices[apex as usize].point[2], 1.0 + 3e-4);
    near(raise.after.length().mm(), 3e-4, 1e-12, "raised to the gap");
    let rec = o.body.vertex(v).unwrap().accuracy().unwrap();
    assert_eq!(rec.basis, Basis::Measured);
    assert_eq!(
        o.report
            .warnings
            .iter()
            .map(|w| (w.entity, w.kind))
            .collect::<Vec<_>>(),
        vec![(raise.entity, WarningKind::AccuracyRaised)]
    );
    assert!(o.changes.is_empty() && o.stitched.is_none());
    near(measures(&o.body).0, 1.0 / 6.0, 1e-9, "volume");
}

#[test]
fn a_face_turned_against_its_neighbours_is_stitched_and_oriented_by_a_heal() {
    // The last face wound the other way: its normal points into the material and it has its
    // own copies of the edges its neighbours run the same way.
    let faces: [&[usize]; 4] = [&[0, 2, 1], &[0, 1, 3], &[1, 2, 3], &[2, 3, 0]];
    let r = faceted(
        &TETRA,
        &[&faces],
        vec![
            infinite(vec![0]),
            Region {
                shells: vec![0],
                void: false,
            },
        ],
    );
    // Its three edges used once each leave the shell open, though the record encloses a solid.
    let e = opened(&r, Trust::Exact).unwrap_err();
    assert!(
        matches!(
            e.cause,
            OpenCause::Build(BuildCause::Structure(StructureCause::ShellRegions {
                closed: false
            }))
        ),
        "{e:?}"
    );
    let o = opened(&r, Trust::Heal).unwrap();
    let s = o.stitched.as_ref().unwrap();
    assert!(!s.joined.is_empty(), "{s:?}");
    assert!(!o.changes.is_empty());
    let (v, a) = measures(&o.body);
    near(v, 1.0 / 6.0, 1e-12, "volume");
    near(a, TETRA_AREA, 1e-12, "area");
    // Every record face is still a face of the body.
    assert_eq!(o.body.faces().count(), 4);
}

#[test]
fn a_record_that_does_not_build_is_refused_with_its_site_at_either_trust() {
    let mut r = tetra();
    r.edges[0].vertices[1] = 99;
    for trust in [Trust::Exact, Trust::Heal] {
        let e = opened(&r, trust).unwrap_err();
        assert!(matches!(e.cause, OpenCause::Build(_)), "{e:?}");
        assert!(e.site.is_some());
    }
}

#[test]
fn opening_twice_gives_the_same_body() {
    let r = apex_off(3e-4);
    let a = opened(&r, Trust::Heal).unwrap();
    let b = opened(&r, Trust::Heal).unwrap();
    assert_eq!(a.report.raised, b.report.raised);
    assert_eq!(format!("{:?}", a.body), format!("{:?}", b.body));
}

/// The record of a solid cone of radius 1 at `z = 0` with its apex at `(0, 0, 1)`: the cylinder
/// record with its top circle and cap gone, its seam run to the apex and its wall a cone whose
/// form's top row is the apex. The wall's loop jumps from `(4, 1)` to `(0, 1)` along the apex
/// with no edge, as the pin writes a pole.
fn cone() -> record::Brep {
    let mut b = cylinder(1.0, 1.0);
    b.vertices[1].point = [0., 0., 1.];
    // Edge 0 is the bottom circle, 1 the seam, 2 the top circle.
    b.edges[1].curve = record::Curve::Line {
        start: [1., 0., 0.],
        end: [0., 0., 1.],
    };
    b.edges.truncate(2);
    b.faces.truncate(2);
    let wall = &mut b.faces[0];
    wall.surface = record::Surface::Cone {
        frame: frame([0., 0., 0.]),
        radius_at_origin: 1.0,
        half_angle: -std::f64::consts::FRAC_PI_4,
    };
    if let Some(record::Surface::RationalSpline { homogeneous, .. }) = &mut wall.nurbs {
        for row in homogeneous.iter_mut() {
            let w = row[1][3];
            row[1] = [0., 0., w, w];
        }
    }
    if let Loop::Edges { edges } = &mut wall.loops[0] {
        edges.remove(2);
    }
    if let record::Shell::Faces { faces, .. } = &mut b.shells[0] {
        faces.truncate(2);
    }
    list_uses(&mut b);
    b
}

/// Row `PF2537`: the cone's wall runs to its apex, where the cone has no normal; the side
/// of its form against the cone is proved over the rest, and the piece at the apex it could
/// not sign is recorded on the result, by face.
#[test]
fn a_walls_unread_piece_at_its_apex_is_recorded() {
    let o = opened(&cone(), Trust::Exact).unwrap();
    assert_eq!(o.owed, [(0, Owed::SingularPiece)]);
    // A wall clear of the cone's apex owes nothing.
    let o = opened(&cylinder(1.0, 1.0), Trust::Exact).unwrap();
    assert!(o.owed.is_empty(), "{:?}", o.owed);
}

#[test]
fn an_apex_the_record_passes_with_no_edge_is_a_collapsed_edge() {
    let o = opened(&cone(), Trust::Exact).unwrap();
    assert!(o.report.raised.is_empty());
    // The seam and the circle, and the edge the build adds at the apex.
    assert_eq!(o.body.edges().len(), 3);
    let (v, _) = measures(&o.body);
    near(v, std::f64::consts::PI / 3.0, 1e-9, "volume");
}

/// The unit square in plan as a sheet on a spline arched along x (`z = x - x^2`, uv = xy),
/// its two sides along x the arch's parabolas (spline edges, so the face is written by the
/// fitter, which keeps the record's own pcurves where no closed form writes them), and the
/// record's pcurve of the first, `v = 0`, bowed into the face by `by` at its middle (a
/// quadratic with its middle control point `2 by` in).
fn bowed_trim(by: f64) -> record::Brep {
    let mut r = sheet();
    r.faces[0].surface = record::Surface::Spline {
        u_knots: vec![0., 0., 0., 1., 1., 1.],
        v_knots: vec![0., 0., 1., 1.],
        points: vec![
            vec![[0., 0., 0.], [0., 1., 0.]],
            vec![[0.5, 0., 0.5], [0.5, 1., 0.5]],
            vec![[1., 0., 0.], [1., 1., 0.]],
        ],
    };
    r.faces[0].domain = [[0., 1.], [0., 1.]];
    for (e, y, x0, x1) in [(0, 0., 0., 1.), (2, 1., 1., 0.)] {
        r.edges[e].curve = record::Curve::Spline {
            knots: vec![0., 0., 0., 1., 1., 1.],
            points: vec![[x0, y, 0.], [0.5, y, 0.5], [x1, y, 0.]],
        };
    }
    let Loop::Edges { edges } = &mut r.faces[0].loops[0] else {
        panic!("the square's loop is a chain")
    };
    for (k, u) in edges.iter_mut().enumerate() {
        let [a, b] = [k, (k + 1) % 4].map(|i| [SQUARE[i][0], SQUARE[i][1]]);
        u.pcurve = segment2(a, b, 0., 1.);
    }
    edges[0].pcurve = record::Curve2::Spline {
        knots: vec![0., 0., 0., 1., 1., 1.],
        points: vec![[0., 0.], [0.5, 2. * by], [1., 0.]],
    };
    r
}

/// PF1201: a record's own trim of a spline face standing off its edge past the edge's reach
/// (the Platte record's face 13, edge 52, 2.69e-5 off) is refused as written, and a heal takes
/// it once, its use's bound the gap measured (`Basis::Measured`), reported on its face.
#[test]
fn a_trim_past_its_edges_reach_is_refused_exactly_and_raised_once_by_a_heal() {
    let by = 1e-4;
    let r = bowed_trim(by);
    let e = opened(&r, Trust::Exact).unwrap_err();
    assert!(
        matches!(
            e.cause,
            OpenCause::Build(BuildCause::Pcurve(PcurveWriteError::PastReach { .. }))
        ),
        "{e:?}"
    );
    assert_eq!(e.site, Some(Site::Face(0)), "{e:?}");

    let o = opened(&r, Trust::Heal).unwrap();
    assert_eq!(o.report.raised.len(), 1, "{:?}", o.report.raised);
    let raise = o.report.raised[0];
    let Entity::Face(f) = raise.entity else {
        panic!("{raise:?}")
    };
    assert_eq!(o.index.face_of(f), Some(0));
    // The bow's middle is `by` off the line; the bound is the certified bracket's upper end.
    let after = raise.after.length().mm();
    assert!(after >= by && after <= by * (1.0 + 1.0 / 64.0), "{after}");
    let bounds: Vec<_> = o
        .body
        .face(f)
        .unwrap()
        .record()
        .loops
        .iter()
        .flat_map(|l| &l.uses)
        .filter_map(|u| u.bound.as_ref().filter(|b| b.basis == Basis::Measured))
        .map(|b| b.acc)
        .collect();
    assert_eq!(bounds, vec![raise.after], "the bowed use alone, measured");
    assert_eq!(
        o.report
            .warnings
            .iter()
            .map(|w| (w.entity, w.kind))
            .collect::<Vec<_>>(),
        vec![(raise.entity, WarningKind::AccuracyRaised)]
    );
    assert!(o.changes.is_empty() && o.stitched.is_none());
    // The arch's area, `(sqrt 2 + asinh 1) / 2`: the face is measured up to its stored edges, not
    // to the bowed trim beside one of them (row PF7143).
    let arch = 0.5 * (core::f64::consts::SQRT_2 + ASINH_1);
    let area = measures(&o.body).1;
    assert!((area - arch).abs() <= 1e-9, "{area} against {arch}");
}

/// [`bowed_trim`] with every tolerance of the record (the body's, each edge's and vertex's) `t`
/// (a diameter, mm).
fn bowed_trim_within(by: f64, t: f64) -> record::Brep {
    let mut r = bowed_trim(by);
    r.tolerance = t;
    for e in &mut r.edges {
        e.tolerance = t;
    }
    for v in &mut r.vertices {
        v.tolerance = t;
    }
    r
}

/// PF2240: a record's own trim of a spline face is held, as the pin's Edge test 13 holds it, to
/// its edge's reach plus the face's own tolerance (the pin's: the least of the face's edges'
/// and the body's, half of it), not plus the zone. At tolerance 1.6e-4 (reach 8e-5), a trim
/// bowed 1e-4 off is past the edge's reach plus the zone (9e-5) but within its reach plus the
/// face's (1.6e-4): it opens as written, its use's bound the certified gap. Bowed 2e-4 it is
/// past that tube and refused, at the face named. One edge of the face at the zone takes the
/// face down to the zone, and the 1e-4 trim is refused again.
#[test]
fn a_trim_within_its_edges_reach_plus_the_faces_tolerance_opens_as_written() {
    let (by, t) = (1e-4, 1.6e-4);
    let o = opened(&bowed_trim_within(by, t), Trust::Exact).unwrap();
    assert!(o.report.raised.is_empty(), "{:?}", o.report.raised);
    let bounds: Vec<f64> = o
        .body
        .faces()
        .flat_map(|f| f.record().loops.iter().flat_map(|l| &l.uses))
        .filter_map(|u| u.bound.as_ref())
        .filter(|b| matches!(b.basis, Basis::Certified(_)))
        .map(|b| b.acc.length().mm())
        .collect();
    assert!(
        bounds.iter().any(|&g| g >= by && g <= 0.5 * t + 0.5 * t),
        "{bounds:?}"
    );

    let e = opened(&bowed_trim_within(2e-4, t), Trust::Exact).unwrap_err();
    assert!(
        matches!(
            e.cause,
            OpenCause::Build(BuildCause::Pcurve(PcurveWriteError::PastReach { .. }))
        ),
        "{e:?}"
    );
    assert_eq!(e.site, Some(Site::Face(0)), "{e:?}");
    assert!(
        e.to_string()
            .starts_with("body record did not open at face 0: "),
        "{e}"
    );

    let mut tight = bowed_trim_within(by, t);
    tight.edges[1].tolerance = 2.0000000001e-5;
    let e = opened(&tight, Trust::Exact).unwrap_err();
    assert!(
        matches!(
            e.cause,
            OpenCause::Build(BuildCause::Pcurve(PcurveWriteError::PastReach { .. }))
        ),
        "{e:?}"
    );
}

/// [`opened`] under `proofs` (the caller's `cx.settings.proofs`).
fn opened_under(r: &record::Brep, trust: Trust, proofs: Proofs) -> Result<Opened, OpenError> {
    let (doc, stop) = (Document::default(), Stop::new());
    let settings = Settings::new().with_proofs(proofs);
    let mut scratch = Scratch::default();
    let mut cx = Cx::new(&doc, &settings, &mut scratch, &stop, &NoTrace);
    open(r, trust, &mut cx)
}

/// The bounds (mm) of the uses of `o`'s body recorded `Deferred { PcurveEdgeGap }`, or certified.
fn use_bounds(o: &Opened, deferred: bool) -> Vec<f64> {
    o.body
        .faces()
        .flat_map(|f| f.record().loops.iter().flat_map(|l| &l.uses))
        .filter_map(|u| u.bound.as_ref())
        .filter(|b| {
            if deferred {
                b.basis
                    == (Basis::Deferred {
                        owed: Owed::PcurveEdgeGap,
                    })
            } else {
                matches!(b.basis, Basis::Certified(_))
            }
        })
        .map(|b| b.acc.length().mm())
        .collect()
}

/// PF2828: opening a record exactly takes the caller's proofs to its fitting writer, as the
/// Boolean's imprint does (PF2481). Under [`Proofs::Defer`] a kept trim of a spline face seen at
/// most `s` off its edge, `2 s` within its tube (the edge's reach plus the face's tolerance),
/// states `2 s` recorded `Deferred { PcurveEdgeGap }`; under Prove the same trim records its
/// certified gap. A trim seen nearer its tube is searched as under Prove, so the one past its
/// tube is refused `PastReach` alike. A heal repairs on the gap it finds, so it proves under
/// Defer too.
#[test]
fn an_exact_open_under_defer_states_a_kept_trims_gap_and_a_heal_proves_it() {
    let (by, t) = (5e-5, 1.6e-4);
    let r = bowed_trim_within(by, t);

    let proved = opened_under(&r, Trust::Exact, Proofs::Prove).unwrap();
    assert!(use_bounds(&proved, true).is_empty());
    let certified = use_bounds(&proved, false);
    assert!(
        certified
            .iter()
            .any(|&g| g >= by && g <= by * (1.0 + 1.0 / 64.0)),
        "{certified:?}"
    );

    let fast = opened_under(&r, Trust::Exact, Proofs::Defer).unwrap();
    // seen at 16 points a span, the nearest 1/32 of the span from the bow's middle; the
    // straight trim on its edge states the 0 it saw (a sample proves no exactness)
    let mut stated = use_bounds(&fast, true);
    stated.sort_by(f64::total_cmp);
    assert!(
        matches!(stated[..], [0.0, s] if s >= by && s <= 2.0 * by && s <= t),
        "{stated:?}"
    );
    assert!(use_bounds(&fast, false).iter().all(|&g| g < by), "{fast:?}");
    assert!(fast.report.raised.is_empty(), "{:?}", fast.report.raised);
    // the same body, only its bound stated
    let ((_, a), (_, b)) = (measures(&fast.body), measures(&proved.body));
    near(a, b, 1e-12, "area");

    let healed = opened_under(&r, Trust::Heal, Proofs::Defer).unwrap();
    assert!(use_bounds(&healed, true).is_empty());
    assert_eq!(use_bounds(&healed, false), certified);

    // 1e-4 off: `2 s` past the tube (1.6e-4), so searched, and taken with its certified gap
    let near = opened_under(&bowed_trim_within(1e-4, t), Trust::Exact, Proofs::Defer).unwrap();
    assert!(use_bounds(&near, true).iter().all(|&g| g == 0.0));
    assert!(
        use_bounds(&near, false)
            .iter()
            .any(|&g| g >= 1e-4 && g <= t),
        "{near:?}"
    );
    for (off, proofs) in [(2e-4, Proofs::Prove), (2e-4, Proofs::Defer)] {
        let e = opened_under(&bowed_trim_within(off, t), Trust::Exact, proofs).unwrap_err();
        assert!(
            matches!(
                e.cause,
                OpenCause::Build(BuildCause::Pcurve(PcurveWriteError::PastReach { .. }))
            ),
            "{proofs:?}: {e:?}"
        );
    }
}

/// PF2240 (the #17595 cube's edge e1, 3.3e-3 off its spline face, past its tolerance plus the
/// face's): [`bowed_trim_within`] with a straight trim and the first edge's curve lifted `lift`
/// off the arch at its middle, the trim's image on the arch. The record breaks its own
/// tolerance, so it is refused as written. A heal restates the edge's accuracy from the
/// curve's certified distance from the surface (the pin healer's `1.1 g - tau_0`), the one
/// bound the full check reads: the trim is then within its edge's reach plus the face's, kept
/// with its certified gap, and the opened sheet passes the full check. The heal used to raise
/// the use's bound only, so the check found the edge off its face against its old reach.
#[test]
fn a_heal_restates_a_kept_edges_accuracy_from_its_curves_gap_and_the_check_reads_it() {
    let (lift, t) = (2e-4, 1.6e-4);
    let mut r = bowed_trim_within(0.0, t);
    r.edges[0].curve = record::Curve::Spline {
        knots: vec![0., 0., 0., 1., 1., 1.],
        points: vec![[0., 0., 0.], [0.5, 0., 0.5 + 2. * lift], [1., 0., 0.]],
    };
    let e = opened(&r, Trust::Exact).unwrap_err();
    assert!(
        matches!(
            e.cause,
            OpenCause::Build(BuildCause::Pcurve(PcurveWriteError::PastReach { .. }))
        ),
        "{e:?}"
    );

    let o = opened(&r, Trust::Heal).unwrap();
    let edge = o.index.edges[0];
    let raises: Vec<_> = o.report.raised.iter().map(|r| r.entity).collect();
    assert_eq!(raises, vec![Entity::Edge(edge)], "{:?}", o.report.raised);
    let acc = o.body.edge(edge).unwrap().accuracy().unwrap();
    assert_eq!(acc.basis, Basis::Measured);
    // The lift is the curve's distance at its middle; the pin's gain on the bracket's upper
    // end, less the zone.
    let after = acc.acc.length().mm();
    assert!(
        after >= lift && after <= 1.1 * lift * (1.0 + 1.0 / 64.0),
        "{after}"
    );
    let measured: Vec<_> = o
        .body
        .faces()
        .flat_map(|f| f.record().loops.iter().flat_map(|l| &l.uses))
        .filter_map(|u| u.bound.as_ref().filter(|b| b.basis == Basis::Measured))
        .collect();
    assert!(measured.is_empty(), "no use bound of its own: {measured:?}");
    assert_eq!(findings(&o.body), Vec::<String>::new());
}

/// [`hollow`] with its void's tetrahedron turned inside out: the inner cycles as the outer
/// ones run, so the void's faces point into the material (the Platte record's four voids).
fn hollow_inside_out() -> record::Brep {
    let mut points = TETRA.to_vec();
    points.extend(TETRA.map(|p| p.map(|x| 0.2 + 0.1 * x)));
    let inner: Vec<Vec<usize>> = TETRA_FACES
        .iter()
        .map(|c| c.iter().map(|i| i + 4).collect())
        .collect();
    let inner: Vec<&[usize]> = inner.iter().map(Vec::as_slice).collect();
    let mut r = hollow();
    let turned = faceted(&points, &[&TETRA_FACES, &inner], r.regions.clone());
    r.faces = turned.faces;
    r.edges = turned.edges;
    r.vertices = turned.vertices;
    r.shells = turned.shells;
    r
}

/// PF1201: a closed shell turned inside out (a void whose faces point into the material) is
/// refused as written, and a heal reverses it in place, every id kept, with a
/// `ShellReversed` warning on the shell and nothing raised.
#[test]
fn a_void_turned_inside_out_is_refused_exactly_and_reversed_in_place_by_a_heal() {
    let r = hollow_inside_out();
    let e = opened(&r, Trust::Exact).unwrap_err();
    assert!(
        matches!(
            e.cause,
            OpenCause::Finish(FinishCause::Orientation(OrientationCause::Inward { .. }))
        ),
        "{e:?}"
    );
    let o = opened(&r, Trust::Heal).unwrap();
    assert!(o.report.raised.is_empty(), "{:?}", o.report.raised);
    assert!(o.changes.is_empty() && o.stitched.is_none());
    let reversed: Vec<_> = o
        .report
        .warnings
        .iter()
        .map(|w| (w.entity, w.kind))
        .collect();
    assert_eq!(reversed.len(), 1, "{reversed:?}");
    assert!(
        matches!(reversed[0], (Entity::Shell(_), WarningKind::ShellReversed)),
        "{reversed:?}"
    );
    // The same body as the hollow written the right way out, ids and all.
    let right = opened(&hollow(), Trust::Exact).unwrap();
    assert_eq!(o.index.faces, right.index.faces);
    near(measures(&o.body).0, (1.0 - 1e-3) / 6.0, 1e-12, "volume");
}

/// The eight corners of the box `lo` to `hi`, bottom then top, each counter-clockwise from `lo`.
fn corners(lo: [f64; 3], hi: [f64; 3]) -> [[f64; 3]; 8] {
    let [x0, y0, z0] = lo;
    let [x1, y1, z1] = hi;
    [
        [x0, y0, z0],
        [x1, y0, z0],
        [x1, y1, z0],
        [x0, y1, z0],
        [x0, y0, z1],
        [x1, y0, z1],
        [x1, y1, z1],
        [x0, y1, z1],
    ]
}

/// A box's six faces over the corners at `at..at + 8`, normals out of the material.
fn box_cycles(at: usize) -> Vec<Vec<usize>> {
    [
        [0, 3, 2, 1],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [3, 7, 6, 2],
        [0, 4, 7, 3],
        [1, 2, 6, 5],
    ]
    .iter()
    .map(|c| c.iter().map(|i| i + at).collect())
    .collect()
}

/// Boxes as one record, a shell and a solid region each, every box with vertices and edges of
/// its own: the form the pin's record round trip gives two solids touching (#26967).
fn boxes(each: &[([f64; 3], [f64; 3])]) -> record::Brep {
    let points: Vec<[f64; 3]> = each.iter().flat_map(|&(lo, hi)| corners(lo, hi)).collect();
    let cycles: Vec<Vec<Vec<usize>>> = (0..each.len()).map(|k| box_cycles(8 * k)).collect();
    let shells: Vec<Vec<&[usize]>> = cycles
        .iter()
        .map(|s| s.iter().map(Vec::as_slice).collect())
        .collect();
    let shells: Vec<&[&[usize]]> = shells.iter().map(Vec::as_slice).collect();
    let n = u32::try_from(each.len()).unwrap();
    let mut regions = vec![infinite((0..n).collect())];
    regions.extend((0..n).map(|s| Region {
        shells: vec![s],
        void: false,
    }));
    faceted(&points, &shells, regions)
}

/// The pin's `each_inside_out_cavity_of_a_record_is_turned_on_its_own` (solidcore#34366,
/// #33612): the 40 x 20 x 20 block less the 10 mm cube at (5, 5, 5) and the 8 mm cube at
/// (25, 6, 6), with either cavity's shell, or both, turned inside out. A heal turns each on its
/// own and says so: 18 faces, 36 edges and 24 vertices, volume `16000 - 1000 - 512`, area
/// `4000 + 600 + 384`, as the record written the right way round.
#[test]
fn each_inside_out_cavity_is_turned_on_its_own() {
    let block = ([0.0; 3], [40.0, 20.0, 20.0]);
    let cavities = [
        ([5.0; 3], [15.0; 3]),
        ([25.0, 6.0, 6.0], [33.0, 14.0, 14.0]),
    ];
    let points: Vec<[f64; 3]> = [block, cavities[0], cavities[1]]
        .iter()
        .flat_map(|&(lo, hi)| corners(lo, hi))
        .collect();
    let record = |turned: [bool; 2]| {
        let mut cycles = [box_cycles(0), box_cycles(8), box_cycles(16)];
        for (cavity, inward) in cycles.iter_mut().skip(1).zip(turned) {
            if !inward {
                // a cavity's normals point into it, out of the material
                for c in cavity {
                    c.reverse();
                }
            }
        }
        let shells: Vec<Vec<&[usize]>> = cycles
            .iter()
            .map(|s| s.iter().map(Vec::as_slice).collect())
            .collect();
        let shells: Vec<&[&[usize]]> = shells.iter().map(Vec::as_slice).collect();
        let region = |shells: &[u32], void| Region {
            shells: shells.to_vec(),
            void,
        };
        let regions = vec![
            infinite(vec![0]),
            region(&[0, 1, 2], false),
            region(&[1], true),
            region(&[2], true),
        ];
        faceted(&points, &shells, regions)
    };
    let right = opened(&record([false; 2]), Trust::Exact).unwrap();
    for turned in [[false, false], [true, false], [false, true], [true, true]] {
        let o = opened(&record(turned), Trust::Heal).unwrap();
        let warned: Vec<_> = o.report.warnings.iter().map(|w| w.kind).collect();
        let want = turned.iter().filter(|&&t| t).count();
        assert_eq!(warned.len(), want, "{turned:?}: {warned:?}");
        assert!(
            warned
                .iter()
                .all(|k| matches!(k, WarningKind::ShellReversed)),
            "{turned:?}: {warned:?}"
        );
        assert_eq!(counts(&o.body), [18, 36, 24], "{turned:?}");
        assert_eq!(o.index.faces, right.index.faces, "{turned:?}");
        assert_eq!(findings(&o.body), Vec::<String>::new(), "{turned:?}");
        let (volume, area) = measures(&o.body);
        near(volume, 14488.0, 1e-8, "volume");
        near(area, 4984.0, 1e-8, "area");
    }
}

/// The union of the opened `a` and `b`.
fn united(a: &record::Brep, b: &record::Brep) -> Brep {
    let a = opened(a, Trust::Exact).unwrap().body;
    let b = opened(b, Trust::Exact).unwrap().body;
    run(|cx| {
        scx_boolean::boolean(&a, &b, scx_boolean::BooleanOp::Union, cx)
            .unwrap()
            .body
    })
}

/// [faces, edges, vertices].
fn counts(b: &Brep) -> [usize; 3] {
    [b.faces().count(), b.edges().count(), b.vertices().count()]
}

/// #26967 (pin test `a_join_filling_a_notch_beside_a_self_touch_line_with_split_ends_is_one_solid`):
/// a wall [0, 1] x [0, 10] x [0, 10] and a floor plate [1, 11] x [0, 10] x [-1, 0] saved as the
/// pin saves their union, two shells touching along the line x = 1, z = 0 with a copy of it and
/// vertices at its ends each. A block [0, 1] x [0, 10] x [-5, 0] joined under the wall fills the
/// notch beside the line: one solid of 100 + 100 + 50 = 250, a prism along y over an 8-sided
/// section, 10 faces, 24 edges and 16 vertices, as the pin builds it.
#[test]
fn a_join_filling_a_notch_beside_a_self_touch_line_with_split_ends_is_one_solid() {
    let housing = boxes(&[
        ([0., 0., 0.], [1., 10., 10.]),
        ([1., 0., -1.], [11., 10., 0.]),
    ]);
    let at = |q: [f64; 3]| housing.vertices.iter().filter(|v| v.point == q).count();
    assert_eq!((at([1., 0., 0.]), at([1., 10., 0.])), (2, 2));
    // Opened, the copies are one edge of four fins and each end one vertex, warned.
    let o = opened(&housing, Trust::Exact).unwrap();
    assert_eq!(counts(&o.body), [12, 23, 14]);
    let line = o.body.edges().filter(|e| e.fins().len() == 4).count();
    assert_eq!(line, 1, "one edge of four fins");
    let coincident = |o: &Opened| {
        o.report
            .warnings
            .iter()
            .filter(|w| w.kind == WarningKind::Coincident)
            .count()
    };
    assert_eq!(coincident(&o), 3, "the edge and its two ends");
    let block = boxes(&[([0., 0., -5.], [1., 10., 0.])]);
    let r = united(&housing, &block);
    near(measures(&r).0, 250.0, 1e-9, "volume");
    assert_eq!(r.regions().count(), 2, "the outside and one solid");
    assert_eq!(counts(&r), [10, 24, 16]);
}

/// #26967 (pin test `coincident_vertices_of_bodies_touching_at_a_point_are_not_glued`): two unit
/// cubes saved touching at the corner (1, 1, 1), a vertex each there; a box under the first
/// keeps both, still touching through two vertices: 12 faces, 24 edges, 16 vertices, volume 3.
#[test]
fn coincident_vertices_of_bodies_touching_at_a_point_are_not_glued() {
    let o = opened(
        &boxes(&[([0.; 3], [1.; 3]), ([1.; 3], [2.; 3])]),
        Trust::Exact,
    )
    .unwrap();
    assert!(
        o.changes.is_empty() && o.report.warnings.is_empty(),
        "{o:?}"
    );
    let pair = boxes(&[([0.; 3], [1.; 3]), ([1.; 3], [2.; 3])]);
    let under = boxes(&[([0., 0., -1.], [1., 1., 0.])]);
    let r = united(&pair, &under);
    near(measures(&r).0, 3.0, 1e-9, "volume");
    assert_eq!(counts(&r), [12, 24, 16]);
}

/// The largest recorded accuracy among `b`'s edges along the line `y = 0, z = 10` (mm; 0 for
/// exact ones), and how many there are.
fn along_top_front(b: &Brep) -> (f64, usize) {
    let on = |p: Point3| p.y.abs() < 1e-9 && (p.z - 10.0).abs() < 1e-2;
    b.edges()
        .filter(|e| {
            let (s, t) = (e.start().point(), e.end().point());
            on(s) && on(t)
        })
        .fold((0.0_f64, 0), |(m, n), e| {
            let acc = e.accuracy().map_or(0.0, |r| r.acc.length().mm());
            (m.max(acc), n + 1)
        })
}

/// #26422 (pin test `rebuilding_a_trim_does_not_raise_its_edge_again`): an imported part's
/// loose edge, the cube [0, 10]^3's edge along x at y = 0, z = 10 lifted 3e-3 off the top
/// with its accuracy and its ends' at the gap (its uses projected onto the two faces, each
/// bound the certified gap), cut by one block after another that each
/// split it. The pin raised such an edge to twice its trim's distance on every rebuild of the
/// trim (7.6e-3, 1.5e-2, 2.8e-2) until the long edges of a rounding fell within tolerance of
/// each other. Here every piece keeps an accuracy within its certified gap (at most the lift
/// and the zone), however often it is cut.
#[test]
fn cutting_a_loose_edge_again_and_again_does_not_raise_it() {
    let gap = 3e-3;
    let cube = opened(&boxes(&[([0.; 3], [10.; 3])]), Trust::Exact)
        .unwrap()
        .body;
    let mut body = lifted_front(&cube, gap);
    let zone = Document::default().resolution().zone().mm();
    let mut rounds = Vec::new();
    for x in [4.0, 7.0, 1.0, 5.5] {
        let block = boxes(&[([x, -1., 9.], [x + 1., 1., 11.])]);
        let block = opened(&block, Trust::Exact).unwrap().body;
        body = run(|cx| {
            scx_boolean::boolean(&body, &block, scx_boolean::BooleanOp::Union, cx)
                .unwrap()
                .body
        });
        rounds.push(along_top_front(&body));
    }
    // each cut adds two pieces of the edge, outside the blocks' spans
    assert_eq!(
        rounds.iter().map(|r| r.1).collect::<Vec<_>>(),
        [2, 3, 4, 5],
        "{rounds:?}"
    );
    assert!(
        rounds.iter().all(|&(acc, _)| acc <= reach(gap) + zone),
        "an edge raised past its gap: {rounds:?}"
    );
    // 1000, and 3 more for each block's part outside the cube (to the lift's sliver)
    near(measures(&body).0, 1012.0, 0.1, "volume");
}

/// The largest coincidence of two vertices within the resolution, in a body as large as
/// `size`: the Boolean's rule the join reads.
fn coincidence(size: f64) -> f64 {
    let res = Document::default().resolution();
    let zero = scx_num::units::Accuracy::ZERO;
    scx_num::tol::coincidence_reach_3d(res, zero, zero, size).mm()
}

/// #26967's copies kept apart: the floor plate moved off the wall by twice the coincidence,
/// so neither end is one point. The body opens as written, nothing joined or warned.
#[test]
fn copies_twice_the_coincidence_apart_are_not_joined() {
    let d = 2.0 * coincidence(11.0 + 1.0);
    let housing = boxes(&[
        ([0., 0., 0.], [1., 10., 10.]),
        ([1. + d, 0., -1.], [11. + d, 10., 0.]),
    ]);
    let o = opened(&housing, Trust::Exact).unwrap();
    assert_eq!(counts(&o.body), [12, 24, 16]);
    assert!(
        o.changes.is_empty() && o.report.warnings.is_empty(),
        "{o:?}"
    );
}

/// #26967's line half shared: the floor plate runs only half the wall's length, so the two
/// edges along x = 1, z = 0 share one end and not the other. That is no pair of copies (the
/// pin's partial overlap, left alone): the body opens as written.
#[test]
fn a_line_shared_over_part_of_its_length_is_not_joined() {
    let housing = boxes(&[
        ([0., 0., 0.], [1., 10., 10.]),
        ([1., 0., -1.], [11., 5., 0.]),
    ]);
    let o = opened(&housing, Trust::Exact).unwrap();
    assert_eq!(counts(&o.body), [12, 24, 16]);
    assert!(
        o.changes.is_empty() && o.report.warnings.is_empty(),
        "{o:?}"
    );
}

/// `r` with every vertex standing exactly where an earlier one does merged into it (edges
/// renamed, the later vertex removed): two shells saved touching along a line with a copy of
/// it each but one vertex at each end, the spelling of the pin's pinched solids (PF2119).
fn shared_ends(mut r: record::Brep) -> record::Brep {
    let mut kept: Vec<record::Vertex> = Vec::new();
    let map: Vec<u32> = r
        .vertices
        .iter()
        .map(|v| {
            let at = kept
                .iter()
                .position(|k| k.point == v.point)
                .unwrap_or_else(|| {
                    kept.push(v.clone());
                    kept.len() - 1
                });
            u32::try_from(at).unwrap()
        })
        .collect();
    for e in &mut r.edges {
        e.vertices = e.vertices.map(|v| map[v as usize]);
    }
    r.vertices = kept;
    r
}

/// A prism along y from 0 to 10 over the section `xz` (x, z pairs, a convex polygon), as a
/// record of one shell and one solid region, faces' normals out of the material.
fn prism(xz: &[[f64; 2]]) -> Prism {
    let n = xz.len();
    let points: Vec<[f64; 3]> = [0.0, 10.0]
        .iter()
        .flat_map(|&y| xz.iter().map(move |&[x, z]| [x, y, z]))
        .collect();
    let sum = points
        .iter()
        .fold([0.0; 3], |m, p| [m[0] + p[0], m[1] + p[1], m[2] + p[2]]);
    let mid = sum.map(|c| c / points.len() as f64);
    let mut cycles: Vec<Vec<usize>> = vec![(0..n).collect(), (n..2 * n).collect()];
    cycles.extend((0..n).map(|k| vec![k, (k + 1) % n, n + (k + 1) % n, n + k]));
    for c in &mut cycles {
        let [o, p, q] = [0, 1, 2].map(|k| points[c[k]]);
        let (a, b) = (
            [p[0] - o[0], p[1] - o[1], p[2] - o[2]],
            [q[0] - o[0], q[1] - o[1], q[2] - o[2]],
        );
        let nrm = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        let out = [o[0] - mid[0], o[1] - mid[1], o[2] - mid[2]];
        if nrm[0] * out[0] + nrm[1] * out[1] + nrm[2] * out[2] < 0.0 {
            c.reverse();
        }
    }
    (points, cycles)
}

/// A prism's points and its faces' cycles of point indices.
type Prism = (Vec<[f64; 3]>, Vec<Vec<usize>>);

/// `bodies` as one record, a shell and a solid region each, vertices of their own.
fn solids(bodies: &[Prism]) -> record::Brep {
    let mut points = Vec::new();
    let mut cycles: Vec<Vec<Vec<usize>>> = Vec::new();
    for (p, c) in bodies {
        let at = points.len();
        points.extend_from_slice(p);
        cycles.push(
            c.iter()
                .map(|c| c.iter().map(|i| i + at).collect())
                .collect(),
        );
    }
    let shells: Vec<Vec<&[usize]>> = cycles
        .iter()
        .map(|s| s.iter().map(Vec::as_slice).collect())
        .collect();
    let shells: Vec<&[&[usize]]> = shells.iter().map(Vec::as_slice).collect();
    let n = u32::try_from(bodies.len()).unwrap();
    let mut regions = vec![infinite((0..n).collect())];
    regions.extend((0..n).map(|s| Region {
        shells: vec![s],
        void: false,
    }));
    faceted(&points, &shells, regions)
}

/// The kinds of the full check's findings on `b`, as the rig names them.
fn findings(b: &Brep) -> Vec<String> {
    run(|cx| {
        let found = scx_check::check(b, cx, scx_check::Scope::Full).unwrap();
        let mut k: Vec<String> = found
            .list
            .iter()
            .map(|f| {
                let t = format!("{f:?}");
                t[..t.find([' ', '{', '(']).unwrap_or(t.len())].to_owned()
            })
            .collect();
        k.sort();
        k.dedup();
        k
    })
}

/// PF2119 (the pin's `glue_copies_sharing_ends`): #26967's wall and floor plate saved with one
/// vertex at each end of the touch line and a copy of the line each, as the pin saves a solid
/// pinched along a line. No two vertices lie within coincidence, yet the copies are one edge:
/// opened, it is the edge of four fins #26967's split ends give, warned, its changes naming
/// the copy, and the full check finds no edge held twice (as written, it would).
#[test]
fn copies_of_a_touch_line_sharing_their_ends_are_one_edge_of_four_fins() {
    let housing = shared_ends(boxes(&[
        ([0., 0., 0.], [1., 10., 10.]),
        ([1., 0., -1.], [11., 10., 0.]),
    ]));
    assert_eq!(housing.vertices.len(), 14);
    assert_eq!(housing.edges.len(), 24);
    let o = opened(&housing, Trust::Exact).unwrap();
    assert_eq!(counts(&o.body), [12, 23, 14]);
    assert_eq!(o.body.edges().filter(|e| e.fins().len() == 4).count(), 1);
    let coincident: Vec<Entity> = o
        .report
        .warnings
        .iter()
        .filter(|w| w.kind == WarningKind::Coincident)
        .map(|w| w.entity)
        .collect();
    assert_eq!(coincident.len(), 1, "the edge alone: no vertex moved");
    assert!(matches!(coincident[0], Entity::Edge(_)));
    assert!(!o.changes.is_empty(), "the copy is absorbed");
    let f = findings(&o.body);
    assert!(!f.iter().any(|k| k == "EdgesWithinCoincidence"), "{f:?}");
    near(measures(&o.body).0, 200.0, 1e-9, "volume");
    let block = shared_ends(boxes(&[([0., 0., -5.], [1., 10., 0.])]));
    let r = united(&housing, &block);
    near(measures(&r).0, 250.0, 1e-9, "volume");
    assert_eq!(counts(&r), [10, 24, 16]);
}

/// PF2119's negative: a wedge whose sector overlaps the wall's (it leaves the touch line at
/// 45 and 135 degrees in the xz plane, the wall at 90 and 180), saved with the wall's two
/// vertices at the line's ends. The copies share their ends and lie on one line, but their
/// faces alternate round it, so no radial order puts a void between the two solids: the
/// body opens as written, nothing joined, and the full check still finds the edge held
/// twice.
#[test]
fn copies_whose_sectors_overlap_are_not_joined() {
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let wall = prism(&[[0., 0.], [1., 0.], [1., 10.], [0., 10.]]);
    let wedge = prism(&[[1., 0.], [1. + h, h], [1. - h, h]]);
    let r = shared_ends(solids(&[wall, wedge]));
    let o = opened(&r, Trust::Exact).unwrap();
    assert!(
        o.changes.is_empty() && o.report.warnings.is_empty(),
        "{o:?}"
    );
    assert_eq!(o.body.edges().filter(|e| e.fins().len() == 4).count(), 0);
    let f = findings(&o.body);
    assert!(f.iter().any(|k| k == "EdgesWithinCoincidence"), "{f:?}");
}

/// `a` and `b` as one record: `b`'s vertices, edges, faces and shells numbered after `a`'s,
/// the infinite region holding both's outer shells, then `a`'s other regions and `b`'s. Two
/// bodies saved side by side, each with its own vertices and edges.
fn merged(a: &record::Brep, b: &record::Brep) -> record::Brep {
    let n = |x: usize| u32::try_from(x).unwrap();
    let (nv, ne, nf, ns) = (
        n(a.vertices.len()),
        n(a.edges.len()),
        n(a.faces.len()),
        n(a.shells.len()),
    );
    let mut r = a.clone();
    r.vertices.extend(b.vertices.iter().cloned());
    r.edges.extend(b.edges.iter().map(|e| {
        let mut e = e.clone();
        e.vertices = e.vertices.map(|v| v + nv);
        for u in &mut e.uses {
            u.face += nf;
        }
        e
    }));
    r.faces.extend(b.faces.iter().map(|f| {
        let mut f = f.clone();
        for l in &mut f.loops {
            match l {
                Loop::Edges { edges } => edges.iter_mut().for_each(|o| o.edge += ne),
                Loop::Vertex { vertex } => *vertex += nv,
            }
        }
        f
    }));
    r.shells.extend(b.shells.iter().map(|s| {
        let mut s = s.clone();
        match &mut s {
            record::Shell::Faces { faces, wires } => {
                for o in faces {
                    o.face += nf;
                }
                for w in wires {
                    *w += ne;
                }
            }
            record::Shell::Wire { edges } => edges.iter_mut().for_each(|e| *e += ne),
            record::Shell::Vertex { vertex } => *vertex += nv,
        }
        s
    }));
    let moved = |g: &Region| Region {
        shells: g.shells.iter().map(|s| s + ns).collect(),
        void: g.void,
    };
    r.regions[0].shells.extend(moved(&b.regions[0]).shells);
    r.regions.extend(b.regions.iter().skip(1).map(moved));
    r
}

/// PF2259: faces tangent along a touch line. A unit cylinder about z (height 1, its seam the
/// line x = 1, y = 0) saved beside a box [1, 2] x `ys` x [0, 1] with an edge on that seam:
/// the box's face x = 1 leaves the line in the direction the cylinder's wall does on that side
/// (+y for `ys` = [0, 1], -y for [-1, 0]), so the two faces leave it in one direction and only
/// their bends (0 for the plane, 1 for the wall, bending away into -x) put them in radial order.
/// Each record order and both ends' spellings (split, shared) open as one edge of four fins:
/// the sectors are the wall's half turn and the box's quarter, a zero-angle cusp of void
/// between the tangent faces. The full check finds nothing, and the volume is pi + 1.
#[test]
fn copies_whose_faces_leave_tangent_along_the_line_join_in_order_of_their_bends() {
    use std::f64::consts::PI;
    for ys in [[0.0, 1.0], [-1.0, 0.0]] {
        let cyl = cylinder(1.0, 1.0);
        let block = boxes(&[([1.0, ys[0], 0.0], [2.0, ys[1], 1.0])]);
        for (first, second) in [(&cyl, &block), (&block, &cyl)] {
            let split = merged(first, second);
            for (spelling, r) in [("split", split.clone()), ("shared", shared_ends(split))] {
                let what = format!("ys {ys:?}, {spelling} ends");
                let o = opened(&r, Trust::Exact).unwrap();
                assert_eq!(counts(&o.body), [9, 14, 8], "{what}");
                assert_eq!(
                    o.body.edges().filter(|e| e.fins().len() == 4).count(),
                    1,
                    "{what}"
                );
                assert!(!o.changes.is_empty(), "{what}: the copy is absorbed");
                let f = findings(&o.body);
                assert!(f.is_empty(), "{what}: {f:?}");
                near(measures(&o.body).0, PI + 1.0, 1e-9, &what);
            }
        }
    }
}

/// `cube`'s edge along x at y = 0, z = 10 lifted `gap` up, its accuracy and its ends' at
/// [`reach`] of it (`Measured`), its uses on the top and the front projected within that.
fn lifted_front(cube: &Brep, gap: f64) -> Brep {
    use scx_brep::EdgeShape;
    use scx_curve::{Curve, Line};
    use scx_num::cert::Recorded;
    use scx_num::units::{Accuracy, Length};
    use std::sync::Arc;
    let on = |p: Point3| p.y == 0.0 && p.z == 10.0;
    let front = cube
        .edges()
        .find(|e| on(e.start().point()) && on(e.end().point()))
        .unwrap();
    let (id, ends) = (front.id(), front.ends());
    let faces: Vec<_> = front.fins().map(|f| f.face).collect();
    let EdgeShape::Curve {
        curve: Curve::Line(l),
        ..
    } = front.shape()
    else {
        panic!("a line");
    };
    let up = scx_num::vector3d::Vec3::new(0.0, 0.0, gap);
    let lifted = Line::new(l.origin() + up, l.direction()).unwrap();
    let rec = Arc::new(Recorded {
        acc: Accuracy::new(Length::from_mm(reach(gap))).unwrap(),
        basis: Basis::Measured,
    });
    let mut d = cube.edit();
    let g = d.edge_mut(id).unwrap();
    if let EdgeShape::Curve { curve, .. } = &mut g.shape {
        *curve = Curve::Line(lifted);
    }
    g.accuracy = Some(Arc::clone(&rec));
    for v in ends {
        d.vertex_mut(v).unwrap().accuracy = Some(Arc::clone(&rec));
    }
    run(|cx| {
        for f in faces {
            let mut budget = scx_num::budget::Budget::unlimited();
            d.write_pcurves_projecting(
                f,
                cx.doc,
                Length::from_mm(reach(gap)),
                &mut budget,
                cx.stop,
            )
            .unwrap();
        }
    });
    d.finish(&Document::default()).unwrap().0
}

/// A lift's reach: the lift and a hundredth more, so that the lift's rounding is within it.
fn reach(gap: f64) -> f64 {
    1.01 * gap
}

/// The pin's `repair_bad_gaps_rebuilds_stale_uv_trim_on_failing_loop` (#25631): one record
/// pcurve of the box's first face has its start moved 0.5 in u, which the pin's bad-gap
/// repair finds failing its loop and rebuilds. A plane face's pcurves are written exactly
/// from its edges as the record opens (the record's own are read only on a spline face), so
/// the body opens exactly, with nothing raised, and measures the box: the rebuilt trim, by
/// construction.
#[test]
fn a_stale_pcurve_on_a_plane_face_is_written_exactly_when_opened() {
    let mut rec = boxes(&[([0.0; 3], [10.0; 3])]);
    let Loop::Edges { edges } = &mut rec.faces[0].loops[0] else {
        panic!("an edge loop");
    };
    let record::Curve2::Spline { points, .. } = &mut edges[0].pcurve else {
        panic!("a spline pcurve");
    };
    points[0][0] += 0.5;
    for trust in [Trust::Exact, Trust::Heal] {
        let o = opened(&rec, trust).unwrap();
        assert!(o.report.raised.is_empty(), "{trust:?}");
        let (volume, area) = measures(&o.body);
        near(volume, 1000.0, 1e-9, "volume");
        near(area, 600.0, 1e-9, "area");
    }
}

/// The pin's `u_channel_record` (#25631): a 10 mm block with a slot `slot` wide from x = 5,
/// y = 2 to the back, every edge its own line, normals out of the material.
fn u_channel(slot: f64) -> record::Brep {
    let (xl, xr) = (5.0, 5.0 + slot);
    let mut points = Vec::new();
    for z in [0.0, 10.0] {
        points.extend([
            [0.0, 0.0, z],
            [10.0, 0.0, z],
            [10.0, 10.0, z],
            [xr, 10.0, z],
            [xr, 2.0, z],
            [xl, 2.0, z],
            [xl, 10.0, z],
            [0.0, 10.0, z],
        ]);
    }
    let cycles: [&[usize]; 10] = [
        &[7, 6, 5, 4, 3, 2, 1, 0],
        &[8, 9, 10, 11, 12, 13, 14, 15],
        &[0, 1, 9, 8],
        &[1, 2, 10, 9],
        &[2, 3, 11, 10],
        &[3, 4, 12, 11],
        &[4, 5, 13, 12],
        &[5, 6, 14, 13],
        &[6, 7, 15, 14],
        &[7, 0, 8, 15],
    ];
    faceted(
        &points,
        &[&cycles],
        vec![
            infinite(vec![0]),
            Region {
                shells: vec![0],
                void: false,
            },
        ],
    )
}

/// The ends at `at` of the line edges from `at` to each of `others`, each moved by its `by`:
/// the vertex stays, the curves end off it. How many moved.
fn pull_ends(r: &mut record::Brep, at: [f64; 3], moves: &[([f64; 3], [f64; 3])]) -> usize {
    let v = r.vertices.iter().position(|v| v.point == at).unwrap() as u32;
    let mut pulled = 0;
    for e in &mut r.edges {
        let record::Curve::Line { start, end } = &mut e.curve else {
            continue;
        };
        let (here, there) = if e.vertices[0] == v {
            (start, *end)
        } else if e.vertices[1] == v {
            (end, *start)
        } else {
            continue;
        };
        for &(other, by) in moves {
            if there == other {
                for k in 0..3 {
                    here[k] += by[k];
                }
                pulled += 1;
            }
        }
    }
    pulled
}

/// The pin's #25631 U channel: the slot's top back corner at (5, 10, 10), 0.004 mm from the
/// slot's far wall, with the two line ends there pulled 0.02 mm off it (the vertical edge
/// down, the slot's top edge toward the floor). The exact pcurves of those lines on the
/// corner's planes end 0.02 mm off the ones beside them, so the heal must raise the vertex
/// before the loops are written: then the record opens, the vertex raised once to the larger
/// end gap (0.02, `Measured`), with the block's volume less the slot to within the moved
/// ends' sliver. Exactly, it is refused.
#[test]
fn line_ends_off_a_corner_near_the_slot_wall_open_by_one_raise_of_the_corner() {
    let mut r = u_channel(0.004);
    let corner = [5.0, 10.0, 10.0];
    let moves = [
        ([5.0, 10.0, 0.0], [0.0, 0.0, -0.02]),
        ([5.0, 2.0, 10.0], [0.0, -0.02, 0.0]),
    ];
    assert_eq!(pull_ends(&mut r, corner, &moves), 2);
    let e = opened(&r, Trust::Exact).unwrap_err();
    assert_eq!(e.kind(), ErrorKind::Refused, "{e}");

    let o = opened(&r, Trust::Heal).unwrap();
    assert_eq!(o.report.raised.len(), 1, "{:?}", o.report.raised);
    let raise = o.report.raised[0];
    let Entity::Vertex(v) = raise.entity else {
        panic!("{raise:?}")
    };
    assert_eq!(
        o.body.vertex(v).unwrap().point(),
        Point3::new(corner[0], corner[1], corner[2])
    );
    assert_eq!(raise.before.length().mm(), 0.0);
    near(
        raise.after.length().mm(),
        0.02,
        1e-12,
        "raised to the end gap",
    );
    let rec = o.body.vertex(v).unwrap().accuracy().unwrap();
    assert_eq!(rec.basis, Basis::Measured);
    assert_eq!(
        o.report
            .warnings
            .iter()
            .map(|w| (w.entity, w.kind))
            .collect::<Vec<_>>(),
        vec![(raise.entity, WarningKind::AccuracyRaised)]
    );
    assert!(o.changes.is_empty() && o.stitched.is_none());
    // The pin's bar on its repaired body.
    near(
        measures(&o.body).0,
        1000.0 - 0.004 * 8.0 * 10.0,
        1e-3,
        "volume",
    );
}

/// A 10 mm box with edge 0 (from the origin to (0, 10, 0)) its start pulled `by` along x off
/// its vertex: the line also leaves the plane x = 0 of its face [3, 0, 4, 7] by up to `by`.
fn box_end_pulled_sideways(by: f64) -> (record::Brep, [f64; 3]) {
    let mut r = boxes(&[([0.0; 3], [10.0; 3])]);
    let record::Curve::Line {
        start: at,
        end: there,
    } = r.edges[0].curve
    else {
        panic!("a line")
    };
    assert_eq!((at, there), ([0.0; 3], [0.0, 10.0, 0.0]));
    assert_eq!(pull_ends(&mut r, at, &[(there, [by, 0.0, 0.0])]), 1);
    (r, at)
}

/// The pin's #25631 refusal record (`by` 0.35) and one its repair snaps (0.05): the pin opens
/// both. A heal opens both too: the corner raised to the end gap before the loops (PF2472),
/// and the edge, whose line stands off the plane x = 0 past its reach, raised to the miss
/// measured (PF2474), its use there projected within that. Exactly, both are refused.
#[test]
fn a_line_end_pulled_off_its_box_face_opens_by_raising_the_corner_and_the_edge() {
    for by in [0.35, 0.05] {
        let (r, at) = box_end_pulled_sideways(by);
        let e = opened(&r, Trust::Exact).unwrap_err();
        assert_eq!(e.kind(), ErrorKind::Refused, "{e}");

        let o = opened(&r, Trust::Heal).unwrap_or_else(|e| panic!("{by}: {e:?}"));
        assert_eq!(o.report.raised.len(), 2, "{by}: {:?}", o.report.raised);
        for raise in &o.report.raised {
            near(raise.after.length().mm(), by, 1e-12, "raised to the gap");
            match raise.entity {
                Entity::Vertex(v) => assert_eq!(
                    o.body.vertex(v).unwrap().point(),
                    Point3::new(at[0], at[1], at[2])
                ),
                Entity::Edge(e) => {
                    assert_eq!(o.index.edge_of(e), Some(0));
                    let rec = o.body.edge(e).unwrap().accuracy().unwrap();
                    assert_eq!(rec.basis, Basis::Measured);
                }
                other => panic!("{other:?}"),
            }
        }
        assert!(o.changes.is_empty() && o.stitched.is_none());
        // The cube less the sliver under the pulled line, within the raised reaches.
        let (v, _) = measures(&o.body);
        assert!((v - 1000.0).abs() <= 10.0 * by, "{by}: volume {v}");
    }
}

/// The pin's `repair_bad_gaps_reports_refusal_for_unrepairable_endpoint_and_trim_gaps` end to
/// end: the box record opened by a heal, then held within 0.1 mm (`scx_repair::hold_gaps`, the
/// pin's max gap): the line, 0.35 off its face and its corner, is too far and refused by name
/// (the pin: not kept, refused non-empty).
#[test]
fn the_pin_s_box_opened_by_a_heal_is_refused_past_the_gap() {
    use scx_num::units::Length;
    use scx_repair::{HoldCause, OnItemFailure, RepairCause, RepairError, hold_gaps};
    let hold = |b: &Brep| run(|cx| hold_gaps(b, Length::from_mm(0.1), OnItemFailure::Stop, cx));

    let o = opened(&box_end_pulled_sideways(0.35).0, Trust::Heal).unwrap();
    // The edge raised to 0.35 is the first item held, past the gap: refused by name.
    let e = hold(&o.body).unwrap_err();
    let RepairError::Cause(RepairCause::Hold(
        HoldCause::TooFar { gap, .. } | HoldCause::EndTooFar { gap, .. },
    )) = e
    else {
        panic!("{e:?}")
    };
    assert!(gap.lower() <= 0.35 && 0.35 <= gap.upper(), "{gap:?}");
}

/// The pin's #25631 box whose end its repair snaps (pulled 0.05 mm sideways) end to end
/// (PF2496): opened by a heal (the corner and the edge raised to 0.05), then held within
/// 0.1 mm. The end is snapped back onto the corner, which needs only the zone again, the
/// line is the box's own edge, and the body checks clean and measures the cube (the pin:
/// kept, one edge snapped, valid).
#[test]
fn the_pin_s_box_opened_by_a_heal_has_its_end_snapped_by_the_hold() {
    use scx_num::units::Length;
    use scx_repair::{OnItemFailure, hold_gaps};

    let (r, at) = box_end_pulled_sideways(0.05);
    let o = opened(&r, Trust::Heal).unwrap();
    let corner = Point3::new(at[0], at[1], at[2]);
    let v = o
        .body
        .vertices()
        .find(|v| v.point() == corner)
        .unwrap()
        .id();
    assert!(o.body.vertex(v).unwrap().accuracy().is_some());

    let done = run(|cx| hold_gaps(&o.body, Length::from_mm(0.1), OnItemFailure::Stop, cx)).unwrap();
    assert!(done.report.skipped.is_empty(), "{:?}", done.report.skipped);
    let healed = &done.body;
    assert!(healed.vertex(v).unwrap().accuracy().is_none());
    assert!(healed.edges().all(|e| e.accuracy().is_none()));
    let found = run(|cx| scx_check::check(healed, cx, scx_check::Scope::Full)).unwrap();
    assert!(
        found.list.is_empty() && found.undecided.is_empty(),
        "{found:#?}"
    );
    let (volume, area) = measures(healed);
    near(volume, 1000.0, 1e-9, "volume");
    near(area, 600.0, 1e-9, "area");
}

/// SolidCraft's `union_all_of_a_body_with_an_edge_off_its_vertex_passes_the_check_a_chain_of_unions_passes`
/// (issue 790, row PF6481): a 10 cube saved with one edge's line 4e-4 off its start vertex
/// along the face x = 0, past the 2.6e-4 the record states for it. Refused as written, healed
/// by one raise. A 3 x 2 x 2 box from (9, 2, 2) joined to it adds 12 less the 4 inside, one from
/// (9, 6, 2) as much again, one after the other or together.
#[test]
fn a_union_of_a_healed_cube_with_an_edge_off_its_vertex_checks_clean() {
    let mut r = boxes(&[([0.; 3], [10.; 3])]);
    let e = r
        .edges
        .iter()
        .position(|e| {
            e.vertices
                .iter()
                .all(|&v| r.vertices[v as usize].point[0] == 0.0)
        })
        .unwrap();
    let record::Curve::Line { start, end } = &mut r.edges[e].curve else {
        panic!("a line")
    };
    let across = if start[1] == end[1] { 1 } else { 2 };
    start[across] += 4e-4;
    r.edges[e].tolerance = 2.6e-4;
    for v in r.edges[e].vertices {
        r.vertices[v as usize].tolerance = 2.6e-4;
    }
    let refused = opened(&r, Trust::Exact).unwrap_err();
    assert_eq!(refused.kind(), ErrorKind::Refused, "{refused}");
    let cube = opened(&r, Trust::Heal).unwrap().body;
    let sound = |b: &Brep, volume: f64, what: &str| {
        let found = run(|cx| scx_check::check(b, cx, scx_check::Scope::Full)).unwrap();
        assert!(found.is_clean(), "{what}: {found:?}");
        near(measures(b).0, volume, 1e-6, what);
    };
    let tool = |y: f64| boxes(&[([9., y, 2.], [12., y + 2., 4.])]);
    let [a, b] = [2.0, 6.0].map(|y| opened(&tool(y), Trust::Exact).unwrap().body);
    let union = scx_boolean::BooleanOp::Union;
    let join = |x: &Brep, y: &Brep| run(|cx| scx_boolean::boolean(x, y, union, cx).unwrap().body);
    let once = join(&cube, &a);
    sound(&once, 1008.0, "one box");
    sound(&join(&once, &b), 1016.0, "one after the other");
    let all = run(|cx| {
        scx_boolean::boolean_all(&cube, &[&a, &b], union, cx)
            .unwrap()
            .body
    });
    sound(&all, 1016.0, "together");
}
