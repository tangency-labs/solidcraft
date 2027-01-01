//! Projection welds: round, elongated and ring projections, flat and with the dimple on either
//! face, against their closed-form volumes; the kernel's check on every body; several projections
//! in one weld; the refusals, a direction along the normal and sizes past the model's limit among
//! them; the sizes ISO 8167 proposes, for measured thicknesses too; and the site of projections
//! picked on a stack of boxes, with an oval past the face's edge, a projection off the face, and
//! the sizes the weld refuses; the weld from the picks: as the site's weld on flat sheets, round
//! projections on lapped cylinder shells as spots at their own sites (following the shells turned,
//! moved and read back), and rings and ovals there following the faces, as much as the flat weld's
//! (also following the shells turned, moved and read back), with a dimple refused as not built yet,
//! and an edge zone held to a hair past the band left out. On sheets as found (W24): a round
//! projection across a gap, with and without its dimple, and a ring and an oval on a tilted sheet,
//! with their notices and the marks on the real faces; a round projection on curved shells as
//! found, touching and apart (built with the gap told).

use cad_geom::det::DetMath;
use std::f64::consts::PI;

use solidcraft_kernel::api::record::Vec3;
use solidcraft_kernel::{SmlibCheck, validity};

use super::*;
use crate::weld_spot::spot_site_curved;

const T_U: f64 = 1.0;
const T_L: f64 = 1.5;

fn volume(b: &Body) -> f64 {
    b.volume_at(1e-9).unwrap()
}

/// The record's check, and the kernel's own at its strictest level.
fn check(b: &Body, what: &str) {
    let v = validity(b);
    assert!(v.record.is_ok() && matches!(v.smlib, Some(SmlibCheck::Valid)), "{what}: {v:?}");
}

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() <= 1e-6 * want.abs(), "{what}: volume {got} != {want}");
}

/// The zones' radii for a width `d`: 0, core, band, edge.
fn radii(d: f64) -> [f64; 4] {
    [0.0, 0.55 * d / 2.0, d / 2.0, 1.05 * d / 2.0]
}

/// The dish of width `d` as spot look F draws it: the sphere's cap `0.04 d` off the face at the
/// edge zone's radius `ro`, `0.004 d` on the centre line; its height at `s` across it.
struct Dish {
    zc: f64,
    rs: f64,
}

impl Dish {
    fn of(d: f64) -> Self {
        let (rim, middle, ro) = (0.04 * d, 0.004 * d, radii(d)[3]);
        let c = rim - middle;
        let rs = (ro * ro + c * c) / (2.0 * c);
        Self { zc: middle + rs, rs }
    }

    /// The area under the dish from `a` to `b` across (`0 <= a < b <= ro`).
    fn area(&self, a: f64, b: f64) -> f64 {
        let f = |s: f64| s / 2.0 * (self.rs * self.rs - s * s).sqrt() + self.rs * self.rs / 2.0 * (s / self.rs).det_asin();
        self.zc * (b - a) - (f(b) - f(a))
    }

    /// The volume under the dish turned a whole turn about its centre, between radii `a` and `b`.
    fn turned(&self, a: f64, b: f64) -> f64 {
        let (rs, zc) = (self.rs, self.zc);
        PI * zc * (b * b - a * a) + 2.0 * PI / 3.0 * ((rs * rs - b * b).det_powf(1.5) - (rs * rs - a * a).det_powf(1.5))
    }
}

/// Zone `k`'s volume on one face: `flat` with its marks `0.006 d` high, or under the dish, from
/// the zone's area across the centre line, `strip` long (an oval's straight part, both sides),
/// `ring` (a ring's centre radius, turned a whole turn), and the zone turned about the ends.
fn zone(d: f64, k: usize, flat: bool, strip: f64, ring: f64, ends: bool) -> f64 {
    let r = radii(d);
    let (a, b) = (r[k], r[k + 1]);
    let dish = Dish::of(d);
    let (across, turned) = if flat {
        let h = 0.006 * d;
        (h * (b - a), PI * h * (b * b - a * a))
    } else {
        (dish.area(a, b), dish.turned(a, b))
    };
    2.0 * across * strip + 4.0 * PI * ring * across + if ends { turned } else { 0.0 }
}

fn weld(projections: Vec<Projection>, dimple: Option<SpotSide>) -> ProjectionWeld {
    ProjectionWeld { projections, normal: [0.0, 0.0, 1.0], thicknesses: vec![T_L, T_U], dimple }
}

fn one(shape: ProjectionShape, dimple: Option<SpotSide>) -> Vec<SpotPiece> {
    let mut all = projection_weld(&weld(vec![Projection { at: [0.0; 3], shape }], dimple)).unwrap();
    assert_eq!(all.len(), 1);
    all.remove(0)
}

fn run_parallel<T: Sync>(items: &[T], f: impl Fn(&T) + Sync) {
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(items.len().max(1));
    if workers <= 1 {
        for item in items {
            f(item);
        }
        return;
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let next = &next;
                let f = &f;
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, move || {
                        loop {
                            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(item) = items.get(i) else { break };
                            f(item);
                        }
                    })
                    .expect("spawn projection test worker")
            })
            .collect();
        for h in handles {
            h.join().expect("projection test worker panicked");
        }
    });
}

/// Every zone of one projection on both faces, its pieces added up (an oval's zone is its strips
/// and its two end halves): upper core, band, edge, then the lower; `want` gives a zone's volume
/// from its index and whether that face is flat. Every piece passes the check.
fn zones_are(got: &[SpotPiece], dimple: Option<SpotSide>, want: impl Fn(usize, bool) -> f64, what: &str) {
    for (i, side) in [SpotSide::Upper, SpotSide::Lower].into_iter().enumerate() {
        for (k, zone) in [SpotZone::Core, SpotZone::Band, SpotZone::Edge].into_iter().enumerate() {
            let of: Vec<&SpotPiece> = got.iter().filter(|p| (p.side, p.zone) == (side, zone)).collect();
            assert!(!of.is_empty(), "{what}: no {zone:?} {side:?} ({i})");
            close(of.iter().map(|p| volume(&p.body)).sum(), want(k, dimple != Some(side)), &format!("{what}: {zone:?} {side:?}"));
        }
    }
    assert!(got.iter().all(|p| p.side != SpotSide::Through), "{what}");
    run_parallel(got, |piece| check(&piece.body, what));
}

/// The box round all of `pieces`.
fn bounds(pieces: &[SpotPiece]) -> ([f64; 3], [f64; 3]) {
    pieces
        .iter()
        .map(|p| p.body.exact_bounds().unwrap())
        .map(|b| ([b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z]))
        .fold(([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]), |(lo, hi), (a, b)| {
            (std::array::from_fn(|i| lo[i].min(a[i])), std::array::from_fn(|i| hi[i].max(b[i])))
        })
}

/// A round projection is the spot of its diameter in look A; with the dimple, that face's marks
/// are dished as look F, the other face's flat.
#[test]
fn a_round_projection_is_the_spot_with_the_dimple_on_one_face() {
    let d1 = 4.0;
    run_parallel(&[None, Some(SpotSide::Upper), Some(SpotSide::Lower)], |&dimple| {
        let got = one(ProjectionShape::Round { d1 }, dimple);
        zones_are(&got, dimple, |k, flat| zone(d1, k, flat, 0.0, 0.0, true), &format!("round {dimple:?}"));
    });
}

/// An oval 4 wide and 10 long: each zone the strip along its 6 mm straight part and the half turns
/// round its ends, flat or dished; it reaches 3 + 2.1 either way along its direction.
#[test]
fn an_elongated_projection_is_an_oval_flat_or_dished() {
    let (b1, l1) = (4.0, 10.0);
    let c = (l1 - b1) / 2.0;
    run_parallel(&[None, Some(SpotSide::Upper), Some(SpotSide::Lower)], |&dimple| {
        let got = one(ProjectionShape::Elongated { b1, l1, along: [1.0, 0.0, 0.0] }, dimple);
        zones_are(&got, dimple, |k, flat| zone(b1, k, flat, 2.0 * c, 0.0, true), &format!("oval {dimple:?}"));
        let edge: Vec<SpotPiece> = got.into_iter().filter(|p| p.zone == SpotZone::Edge && p.side == SpotSide::Upper).collect();
        let (lo, hi) = bounds(&edge);
        let reach = c + radii(b1)[3];
        assert!((hi[0] - reach).abs() < 1e-6 && (lo[0] + reach).abs() < 1e-6, "{lo:?}..{hi:?}");
    });
}

/// A ring from 2 to 4 across (1 wide round a centre circle of radius 1.5): each zone its band
/// across the circle turned a whole turn, flat or dished.
#[test]
fn a_ring_projection_is_a_ring_flat_or_dished() {
    let (d1, di) = (4.0, 2.0);
    let (d, rc) = ((d1 - di) / 2.0, (d1 + di) / 4.0);
    run_parallel(&[None, Some(SpotSide::Upper), Some(SpotSide::Lower)], |&dimple| {
        let got = one(ProjectionShape::Ring { d1, di }, dimple);
        zones_are(&got, dimple, |k, flat| zone(d, k, flat, 0.0, rc, false), &format!("ring {dimple:?}"));
    });
}

/// Several projections in one weld: one group of bodies each, in order, each where its centre is.
#[test]
fn several_projections_give_one_group_each() {
    let shapes = [
        ProjectionShape::Round { d1: 4.0 },
        ProjectionShape::Elongated { b1: 4.0, l1: 10.0, along: [0.0, 1.0, 0.0] },
        ProjectionShape::Ring { d1: 4.0, di: 2.0 },
    ];
    let centres = [[-20.0, 0.0, 0.0], [0.0, 0.0, 0.0], [20.0, 0.0, 0.0]];
    let projections = shapes.iter().zip(centres).map(|(&shape, at)| Projection { at, shape }).collect();
    let got = projection_weld(&weld(projections, Some(SpotSide::Lower))).unwrap();
    assert_eq!(got.len(), 3);
    for (group, at) in got.iter().zip(centres) {
        assert!(group.len() >= 6);
        let (lo, hi) = bounds(group);
        assert!(lo[0] < at[0] && at[0] < hi[0], "{at:?} in {lo:?}..{hi:?}");
    }
}

/// No projections, a dimple through the sheets, an oval not longer than wide, a ring whose inner
/// diameter is not under its outer or leaves no room inside, no direction or one along the normal
/// (or off it by rounding only), an oval or a ring reaching past the model's size limit, a bad
/// normal or stack are bad input.
#[test]
fn bad_projections_are_refused_as_invalid_input() {
    let bad = |shape: ProjectionShape, dimple: Option<SpotSide>| {
        matches!(projection_weld(&weld(vec![Projection { at: [0.0; 3], shape }], dimple)), Err(ProjectionRefusal::Invalid(_)))
    };
    assert!(matches!(projection_weld(&weld(vec![], None)), Err(ProjectionRefusal::Invalid(_))));
    assert!(bad(ProjectionShape::Ring { d1: 4.0, di: 2.0 }, Some(SpotSide::Through)));
    assert!(bad(ProjectionShape::Elongated { b1: 4.0, l1: 4.0, along: [1.0, 0.0, 0.0] }, None));
    assert!(bad(ProjectionShape::Elongated { b1: 4.0, l1: 10.0, along: [0.0; 3] }, None));
    assert!(bad(ProjectionShape::Elongated { b1: f64::NAN, l1: 10.0, along: [1.0, 0.0, 0.0] }, None));
    assert!(bad(ProjectionShape::Ring { d1: 2.0, di: 2.0 }, None));
    assert!(bad(ProjectionShape::Ring { d1: 4.0, di: 0.05 }, None));
    assert!(bad(ProjectionShape::Elongated { b1: 4.0, l1: 10.0, along: [0.0, 0.0, 1.0] }, None));
    assert!(bad(ProjectionShape::Elongated { b1: 4.0, l1: 10.0, along: [1e-9, 0.0, 1.0] }, None));
    // centres 9e8 out: the oval's end and the ring's rim reach past 1e9
    let far = |shape: ProjectionShape| projection_weld(&weld(vec![Projection { at: [9e8, 0.0, 0.0], shape }], None));
    assert!(matches!(far(ProjectionShape::Elongated { b1: 4.0, l1: 4e8, along: [1.0, 0.0, 0.0] }), Err(ProjectionRefusal::Invalid(_))));
    assert!(matches!(far(ProjectionShape::Ring { d1: 4e8, di: 3.9e8 }), Err(ProjectionRefusal::Invalid(_))));
    let round = vec![Projection { at: [0.0; 3], shape: ProjectionShape::Round { d1: 4.0 } }];
    assert!(matches!(projection_weld(&ProjectionWeld { normal: [0.0; 3], ..weld(round.clone(), None) }), Err(ProjectionRefusal::Invalid(_))));
    assert!(matches!(projection_weld(&ProjectionWeld { thicknesses: vec![1.0], ..weld(round, None) }), Err(ProjectionRefusal::Invalid(_))));
}

/// ISO 8167:2021 Annex A group B by the thinner sheet, 6.3 past 3 mm, Table 3's lengths for an
/// elongated projection, Table A.2 and Table 2 for a ring, none for a ring outside its sheets.
#[test]
fn iso_8167_proposes_group_b_by_the_thinner_sheet() {
    let size = |t: [f64; 2], kind| proposed_projection(&t, kind).unwrap();
    for (t, want) in [(0.3, 1.6), (0.5, 2.0), (0.6, 2.5), (1.0, 3.2), (1.2, 4.0), (2.0, 5.0), (3.0, 6.3), (4.0, 6.3)] {
        assert_eq!(size([t, 5.0], ProjectionKind::Spherical).map(|p| p.size), Some(want), "t {t}");
    }
    let oval = size([1.2, 2.0], ProjectionKind::Elongated).unwrap();
    assert_eq!((oval.size, oval.length), (4.0, Some([8.0, 12.8])));
    for (t, want) in [(0.7, Some((3.0, 1.6))), (0.9, Some((4.0, 2.0))), (1.0, Some((4.5, 2.0))), (0.5, None), (1.2, None)] {
        let got = size([t, 2.0], ProjectionKind::Ring).map(|p| (p.size, p.inner.unwrap()));
        assert_eq!(got, want, "t {t}");
    }
    assert!(matches!(proposed_projection(&[1.0], ProjectionKind::Spherical), Err(ProjectionRefusal::Invalid(_))));
    // thicknesses as measured, a rounding off the boundary: 1 mm and 0.5 mm sheets
    let t_one = 2.3 - 1.3;
    let t_half = 2.2 - 1.7;
    assert_eq!(size([t_one, 2.0], ProjectionKind::Ring).map(|p| (p.size, p.inner.unwrap())), Some((4.5, 2.0)), "t {t_one}");
    assert_eq!(size([t_one, 2.0], ProjectionKind::Spherical).map(|p| p.size), Some(3.2), "t {t_one}");
    assert_eq!(size([t_half, 2.0], ProjectionKind::Ring), None, "t {t_half}");
    assert_eq!(size([t_half, 2.0], ProjectionKind::Spherical).map(|p| p.size), Some(2.0), "t {t_half}");
}

/// A direction in the face, however short, is the oval's: made unit, never replaced by the
/// kernel's own choice.
#[test]
fn a_short_direction_in_the_face_is_kept() {
    let got = one(ProjectionShape::Elongated { b1: 4.0, l1: 10.0, along: [0.0, 1e-13, 0.0] }, None);
    let (lo, hi) = bounds(&got);
    assert!(hi[1] - lo[1] > 10.0 && hi[0] - lo[0] < 5.0, "{lo:?}..{hi:?}");
}

// ---- where a projection weld sits ----

/// A 40 × 40 sheet from `z` up `t`, centred on the z axis.
fn sheet(z: f64, t: f64) -> Body {
    solidcraft_kernel::box_solid(Vec3::new(-20.0, -20.0, z), Vec3::new(20.0, 20.0, z + t)).unwrap()
}

/// The record face of a box whose plane holds `p`.
fn face_at(b: &Body, p: [f64; 3]) -> usize {
    (0..b.face_count()).find(|&f| b.face_square_level(f, Vec3::new(0.0, 0.0, 1.0), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9)).unwrap()
}

fn site(projections: &[Projection]) -> Result<ProjectionSite> {
    let lower = sheet(0.0, 1.5);
    let upper = sheet(1.5, 1.0);
    projection_site(&[&lower, &upper], 1, face_at(&upper, [0.0, 0.0, 2.5]), projections)
}

/// A round, an elongated and a ring projection picked on the upper sheet's top: the line runs
/// down, the upper sheet first, every centre moved onto the faying face; the site builds the weld.
#[test]
fn projections_picked_on_top_give_the_frame_the_sheets_and_the_moved_centres() {
    let picked = [
        Projection { at: [-10.0, 0.0, 2.5], shape: ProjectionShape::Round { d1: 4.0 } },
        Projection { at: [10.0, 0.0, 2.5], shape: ProjectionShape::Elongated { b1: 4.0, l1: 10.0, along: [1.0, 0.0, 0.0] } },
        Projection { at: [0.0, 10.0, 2.5], shape: ProjectionShape::Ring { d1: 4.0, di: 2.0 } },
    ];
    let s = site(&picked).unwrap();
    assert!(s.normal.iter().zip([0.0, 0.0, -1.0]).all(|(a, b)| (a - b).abs() < 1e-9), "{s:?}");
    assert_eq!(s.sheets.iter().map(|x| x.sheet).collect::<Vec<_>>(), [1, 0]);
    for (got, was) in s.projections.iter().zip(&picked) {
        assert!((got.at[2] - 1.5).abs() < 1e-9 && (got.at[0] - was.at[0]).abs() < 1e-9 && (got.at[1] - was.at[1]).abs() < 1e-9, "{got:?}");
        assert_eq!(got.shape, was.shape);
    }
    let weld = ProjectionWeld {
        projections: s.projections,
        normal: s.normal,
        thicknesses: s.sheets.iter().map(|x| x.thickness).collect(),
        dimple: Some(SpotSide::Lower),
    };
    assert_eq!(projection_weld(&weld).unwrap().len(), 3);
}

/// An oval whose far end comes within 1 of the sheet's edge (its width is 4) is refused at that
/// end with the seam's reason; a projection off the face is refused with the spot's.
#[test]
fn an_oval_past_the_edge_or_a_projection_off_the_face_is_refused() {
    let oval = Projection { at: [15.0, 0.0, 2.5], shape: ProjectionShape::Elongated { b1: 4.0, l1: 12.0, along: [1.0, 0.0, 0.0] } };
    let got = site(&[oval]);
    assert!(matches!(got, Err(ProjectionRefusal::AlongProjection { projection: 0, why: SeamRefusal::AtJoint { joint: 1, .. } })), "{got:?}");
    let off = Projection { at: [30.0, 0.0, 2.5], shape: ProjectionShape::Round { d1: 4.0 } };
    assert_eq!(site(&[off]), Err(ProjectionRefusal::AtProjection { projection: 0, why: SpotRefusal::PointOffFace }));
}

/// The site refuses what the weld refuses: a ring whose inner diameter is not under its outer, one
/// with no room inside for its marks, an oval along the normal.
#[test]
fn a_site_refuses_the_sizes_the_weld_refuses() {
    for shape in [
        ProjectionShape::Ring { d1: 4.0, di: 4.0 },
        ProjectionShape::Ring { d1: 4.0, di: 0.05 },
        ProjectionShape::Elongated { b1: 4.0, l1: 10.0, along: [0.0, 0.0, 1.0] },
    ] {
        let got = site(&[Projection { at: [0.0, 0.0, 2.5], shape }]);
        assert!(matches!(got, Err(ProjectionRefusal::Invalid(_))), "{shape:?}: {got:?}");
    }
}

/// A cylinder-shell sector about Z between radii `ri` and `ro`, `z` from -15 to 15, from angle 0
/// to 1 (radians).
fn shell(ri: f64, ro: f64) -> Body {
    let l = |a: [f64; 3], b: [f64; 3]| solidcraft_kernel::profiles::ProfileCurve::Line { start: a, end: b };
    let p = [
        l([ri, 0.0, -15.0], [ro, 0.0, -15.0]),
        l([ro, 0.0, -15.0], [ro, 0.0, 15.0]),
        l([ro, 0.0, 15.0], [ri, 0.0, 15.0]),
        l([ri, 0.0, 15.0], [ri, 0.0, -15.0]),
    ];
    solidcraft_kernel::profiles::revolve_curves(&p, [0.0; 3], [0.0, 0.0, 1.0], 1.0, true, None).unwrap()
}

/// cos 0.5 and sin 0.5: the direction at angle 0.5 (radians), the middle of the shells.
const HALF: [f64; 2] = [0.877_582_561_890_372_8, 0.479_425_538_604_203];

/// The point at radius `r`, angle 0.5 and height `z` on the shells.
fn on_shell(r: f64, z: f64) -> [f64; 3] {
    [r * HALF[0], r * HALF[1], z]
}

/// On flat, square sheets the weld built from the picks is the site's and weld's: round
/// projections (on the curved path), and a weld with an oval and a ring among them.
#[test]
fn on_flat_sheets_the_weld_from_the_picks_is_the_site_s_weld() {
    let (lower, upper) = (sheet(0.0, 1.5), sheet(1.5, 1.0));
    let face = face_at(&upper, [0.0, 0.0, 2.5]);
    let round = |x: f64| Projection { at: [x, 0.0, 2.5], shape: ProjectionShape::Round { d1: 4.0 } };
    let mixed = [
        round(-10.0),
        Projection { at: [10.0, 0.0, 2.5], shape: ProjectionShape::Elongated { b1: 4.0, l1: 10.0, along: [1.0, 0.0, 0.0] } },
        Projection { at: [0.0, 10.0, 2.5], shape: ProjectionShape::Ring { d1: 4.0, di: 2.0 } },
    ];
    let cases = [(vec![round(-10.0), round(10.0)], Some(SpotSide::Lower)), (vec![round(0.0)], None), (mixed.to_vec(), Some(SpotSide::Upper))];
    let jobs: Vec<(usize, bool)> = (0..cases.len()).flat_map(|i| [(i, false), (i, true)]).collect();
    let slots: Vec<std::sync::Mutex<Option<Vec<Vec<SpotPiece>>>>> = (0..jobs.len()).map(|_| std::sync::Mutex::new(None)).collect();
    let workers = std::thread::available_parallelism().map_or(1, usize::from).min(jobs.len()).max(1);
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            handles.push(
                std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&(case_idx, from_picks)) = jobs.get(idx) else { break };
                            let (picked, dimple) = &cases[case_idx];
                            let out = if from_picks {
                                projection_weld_on(&[&lower, &upper], 1, face, picked, *dimple).unwrap()
                            } else {
                                let s = site(picked).unwrap();
                                projection_weld(&ProjectionWeld {
                                    projections: s.projections,
                                    normal: s.normal,
                                    thicknesses: s.sheets.iter().map(|x| x.thickness).collect(),
                                    dimple: *dimple,
                                })
                                .unwrap()
                            };
                            *slots[idx].lock().unwrap() = Some(out);
                        }
                    })
                    .unwrap(),
            );
        }
        for h in handles {
            h.join().unwrap();
        }
    });
    let results: Vec<Vec<Vec<SpotPiece>>> = slots.into_iter().map(|s| s.into_inner().unwrap().unwrap()).collect();
    for [want, got] in results.as_chunks::<2>().0 {
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(want) {
            assert_eq!(g.len(), w.len());
            for (a, b) in g.iter().zip(w) {
                assert_eq!((a.zone, a.side), (b.zone, b.side));
                close(volume(&a.body), volume(&b.body), "from the picks against the site's weld");
            }
        }
    }
}

/// Whether `mark` lies on the outside of `sheet` against its face with unit outward normal `n`:
/// clear of the sheet, and into it once moved 0.01 against `n` (a mark on another face of the
/// sheet moves away from it, or was in it already).
fn on_face_outside(mark: &Body, sheet: &Body, n: [f64; 3]) -> bool {
    let into = |b: &Body| solidcraft_kernel::boolean(b, sheet, solidcraft_kernel::BoolOp::Intersect).unwrap().is_some();
    let moved = solidcraft_kernel::transform_matrix(mark, solidcraft_kernel::affine::translation(n.map(|v| -0.01 * v)).unwrap()).unwrap();
    !into(mark) && into(&moved)
}

/// The volume of every piece of `pieces` on `side` in `zone`.
fn zone_volume(pieces: &[SpotPiece], side: SpotSide, zone: SpotZone) -> f64 {
    pieces.iter().filter(|p| p.side == side && p.zone == zone).map(|p| volume(&p.body)).sum()
}

/// As found (W24, #23629 for projections), a round projection under a sheet 0.5 above the picked
/// one builds as the as-found spot and tells the gap: its far marks lie on the far sheet's real
/// face (z = 3), the dimple's too. On flush sheets nothing is told and the bodies are
/// [`projection_weld_on`]'s, for a round, a ring and an oval, and for an oval on a strip 6 wide,
/// whose length would not fit across it.
#[test]
fn a_round_projection_on_sheets_apart_builds_as_found_with_the_gap_named() {
    let lower = sheet(0.0, 1.5);
    let face = face_at(&lower, [0.0; 3]);
    let round = [Projection { at: [5.0, 0.0, 0.0], shape: ProjectionShape::Round { d1: 4.0 } }];
    let apart = sheet(2.0, 1.0);
    let upper = sheet(1.5, 1.0);
    let strip = solidcraft_kernel::box_solid(Vec3::new(-20.0, -3.0, 0.0), Vec3::new(20.0, 3.0, 1.5)).unwrap();
    let oval = |at| Projection { at, shape: ProjectionShape::Elongated { b1: 3.2, l1: 8.0, along: [1.0, 0.0, 0.0] } };
    let mixed = [round[0], oval([-10.0, 0.0, 0.0]), Projection { at: [0.0, 10.0, 0.0], shape: ProjectionShape::Ring { d1: 4.5, di: 2.0 } }];
    let strip_oval = [oval([0.0; 3])];
    let flush_cases: [(&Body, &[Projection]); 3] = [(&lower, &round[..]), (&lower, &mixed[..]), (&strip, &strip_oval[..])];
    let next = std::sync::atomic::AtomicUsize::new(0);
    let total = 2 + flush_cases.len();
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(total);
    std::thread::scope(|scope| {
        let lower = &lower;
        let apart = &apart;
        let upper = &upper;
        let round = &round;
        let flush_cases = &flush_cases;
        let next = &next;
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(16 * 1024 * 1024)
                    .spawn_scoped(scope, move || {
                        loop {
                            let idx = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            if idx >= total {
                                break;
                            }
                            if idx < 2 {
                                let dimple = if idx == 0 { None } else { Some(SpotSide::Upper) };
                                let got = projection_weld_as_found(&[lower, apart], 0, face, round, dimple).unwrap();
                                let [ProjectionNotice { projection: 0, notice: SpotNotice::Gap { sheet: 1, gap } }] = got.notices[..] else {
                                    panic!("{:?}", got.notices);
                                };
                                assert!((gap - 0.5).abs() < 1e-9, "gap {gap}");
                                let [pieces] = &got.pieces[..] else {
                                    panic!("one projection");
                                };
                                assert_eq!(pieces.len(), 6);
                                for piece in pieces {
                                    check(&piece.body, "a round projection across a gap");
                                    let bb = piece.body.exact_bounds().unwrap();
                                    match piece.side {
                                        SpotSide::Lower => assert!(bb.max.z <= 1e-9, "{bb:?}"),
                                        SpotSide::Upper => assert!(bb.min.z >= 3.0 - 1e-9, "{bb:?}"),
                                        SpotSide::Through => panic!("no ball or pin"),
                                    }
                                }
                            } else {
                                let (below, picked) = flush_cases[idx - 2];
                                let f = face_at(below, [0.0; 3]);
                                let (flush, want) = std::thread::scope(|s2| {
                                    let h1 = std::thread::Builder::new()
                                        .stack_size(16 * 1024 * 1024)
                                        .spawn_scoped(s2, move || projection_weld_as_found(&[below, upper], 0, f, picked, None).unwrap())
                                        .unwrap();
                                    let h2 = std::thread::Builder::new()
                                        .stack_size(16 * 1024 * 1024)
                                        .spawn_scoped(s2, move || projection_weld_on(&[below, upper], 0, f, picked, None).unwrap())
                                        .unwrap();
                                    (h1.join().unwrap(), h2.join().unwrap())
                                });
                                assert!(flush.notices.is_empty(), "{:?}", flush.notices);
                                assert_eq!(flush.pieces.len(), want.len());
                                for (g, w) in flush.pieces.iter().zip(&want) {
                                    assert_eq!(g.len(), w.len());
                                    for (a, b) in g.iter().zip(w) {
                                        assert_eq!((a.zone, a.side), (b.zone, b.side));
                                        close(volume(&a.body), volume(&b.body), "flush as found against the weld from the picks");
                                    }
                                }
                            }
                        }
                    })
                    .unwrap()
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    });
}

/// As found, a ring and an oval under a sheet 100 above the picked one build with the gap named:
/// the far marks reach that sheet's real face (z = 102.5), however far it is.
#[test]
fn a_ring_and_an_oval_on_sheets_far_apart_reach_the_far_sheet() {
    let lower = sheet(0.0, 1.5);
    let far = sheet(101.5, 1.0);
    let face = face_at(&lower, [0.0; 3]);
    let ring = Projection { at: [5.0, 0.0, 0.0], shape: ProjectionShape::Ring { d1: 4.5, di: 2.0 } };
    let oval = Projection { at: [-5.0, 5.0, 0.0], shape: ProjectionShape::Elongated { b1: 3.2, l1: 8.0, along: [1.0, 0.0, 0.0] } };
    let got = projection_weld_as_found(&[&lower, &far], 0, face, &[ring, oval], None).unwrap();
    assert_eq!(got.notices.len(), 2, "{:?}", got.notices);
    for n in &got.notices {
        let SpotNotice::Gap { sheet: 1, gap } = n.notice else {
            panic!("{n:?}");
        };
        assert!((gap - 100.0).abs() < 1e-9, "gap {gap}");
    }
    for piece in got.pieces.iter().flatten() {
        check(&piece.body, "a mark across a wide gap");
        let bb = piece.body.exact_bounds().unwrap();
        match piece.side {
            SpotSide::Lower => assert!(bb.max.z <= 1e-9, "{bb:?}"),
            SpotSide::Upper => assert!(bb.min.z >= 102.5 - 1e-9, "{bb:?}"),
            SpotSide::Through => panic!("no ball or pin"),
        }
    }
}

/// As found, a ring and an oval on a sheet tilted 5° about y through (0, 0, 1.5) build with their
/// marks on its tilted top face, outside the sheet: each zone the picked face's zone over cos 5°. Each projection is
/// told its overlap (5 tan 5° at x = 5) and both tilted faces; an oval's dimple there is as large as on the flat
/// sheet, its heights being measured along the line.
#[test]
fn a_ring_and_an_oval_on_a_tilted_sheet_build_as_found_on_its_face() {
    let lower = sheet(0.0, 1.5);
    let tilted = solidcraft_kernel::box_solid(Vec3::new(-20.0, -20.0, 1.5), Vec3::new(20.0, 20.0, 2.5)).unwrap();
    let turn = solidcraft_kernel::affine::rotation([0.0, 0.0, 1.5], [0.0, 1.0, 0.0], 5f64.to_radians()).unwrap();
    let tilted = solidcraft_kernel::transform_matrix(&tilted, turn).unwrap();
    let face = face_at(&lower, [0.0; 3]);
    let ring = Projection { at: [5.0, 0.0, 0.0], shape: ProjectionShape::Ring { d1: 4.5, di: 2.0 } };
    let oval = Projection { at: [-5.0, 5.0, 0.0], shape: ProjectionShape::Elongated { b1: 3.2, l1: 8.0, along: [1.0, 0.0, 0.0] } };
    let got = projection_weld_as_found(&[&lower, &tilted], 0, face, &[ring, oval], None).unwrap();
    for (i, x) in [(0, 5.0_f64), (1, -5.0)] {
        let told: Vec<SpotNotice> = got.notices.iter().filter(|n| n.projection == i).map(|n| n.notice).collect();
        let off = x.abs() * 5f64.to_radians().det_tan();
        assert_eq!(told.len(), 3, "{told:?}");
        for notice in told {
            match notice {
                SpotNotice::Overlap { sheet: 1, overlap } if x > 0.0 => assert!((overlap - off).abs() < 1e-9, "{overlap}"),
                SpotNotice::Gap { sheet: 1, gap } if x < 0.0 => assert!((gap - off).abs() < 1e-9, "{gap}"),
                SpotNotice::Tilted { sheet: 1, angle, .. } => assert!((angle - 5f64.to_radians()).abs() < 1e-9, "{angle}"),
                n => panic!("projection {i}: {n:?}"),
            }
        }
    }
    assert_eq!(got.pieces.len(), 2);
    for pieces in &got.pieces {
        let n = [5f64.to_radians().det_sin(), 0.0, 5f64.to_radians().det_cos()];
        for piece in pieces {
            check(&piece.body, "a ring or an oval on a tilted face");
            let (sheet, out) = if piece.side == SpotSide::Upper { (&tilted, n) } else { (&lower, [0.0, 0.0, -1.0]) };
            assert!(on_face_outside(&piece.body, sheet, out), "{:?} {:?} not on its face", piece.side, piece.zone);
        }
        for zone in [SpotZone::Core, SpotZone::Band, SpotZone::Edge] {
            let (up, down) = (zone_volume(pieces, SpotSide::Upper, zone), zone_volume(pieces, SpotSide::Lower, zone));
            close(up, down / 5f64.to_radians().det_cos(), "a zone on the tilted face");
        }
    }
    let dimpled = projection_weld_as_found(&[&lower, &tilted], 0, face, &[oval], Some(SpotSide::Upper)).unwrap();
    let flat = projection_weld_as_found(&[&lower, &sheet(1.5, 1.0)], 0, face, &[oval], Some(SpotSide::Upper)).unwrap();
    for zone in [SpotZone::Core, SpotZone::Band, SpotZone::Edge] {
        let [got, want] = [&dimpled, &flat].map(|found| zone_volume(&found.pieces[0], SpotSide::Upper, zone));
        assert!((got - want).abs() <= 3e-2 * want, "{zone:?} dished on a tilted face: {got} for {want}");
    }
    for piece in dimpled.pieces[0].iter().filter(|p| p.side == SpotSide::Upper) {
        check(&piece.body, "a dished mark on a tilted face");
    }
}

/// W24 (w976): a ring and an oval with their dimple on the picked sheet's flat underside, the sheet over it 0.5 off, or tilted
/// 5° about (0, 0, 1.5): the dished marks are those on flush sheets, the far marks those of the weld without a dimple.
#[test]
fn a_ring_s_and_an_oval_s_dimple_is_on_the_picked_face_of_sheets_as_found_w24() {
    let lower = sheet(0.0, 1.5);
    let turn = solidcraft_kernel::affine::rotation([0.0, 0.0, 1.5], [0.0, 1.0, 0.0], 5f64.to_radians()).unwrap();
    let tilted = solidcraft_kernel::transform_matrix(&sheet(1.5, 1.0), turn).unwrap();
    let face = face_at(&lower, [0.0; 3]);
    let ring = Projection { at: [5.0, 0.0, 0.0], shape: ProjectionShape::Ring { d1: 4.5, di: 2.0 } };
    let oval = Projection { at: [-5.0, 5.0, 0.0], shape: ProjectionShape::Elongated { b1: 3.2, l1: 8.0, along: [1.0, 0.0, 0.0] } };
    let build = |over: &Body, dimple: Option<SpotSide>| projection_weld_as_found(&[&lower, over], 0, face, &[ring, oval], dimple).unwrap();
    let on = |pieces: &[SpotPiece], side: SpotSide| pieces.iter().filter(|p| p.side == side).map(|p| (p.zone, p.body.clone())).collect::<Vec<_>>();
    let flush = build(&sheet(1.5, 1.0), Some(SpotSide::Lower));
    assert!(flush.notices.is_empty());
    for over in [sheet(2.0, 1.0), tilted] {
        let (dished, plain) = (build(&over, Some(SpotSide::Lower)), build(&over, None));
        assert!(!dished.notices.is_empty());
        for (i, pieces) in dished.pieces.iter().enumerate() {
            for (side, want) in [(SpotSide::Lower, &flush.pieces[i]), (SpotSide::Upper, &plain.pieces[i])] {
                let (got, want) = (on(pieces, side), on(want, side));
                assert_eq!(got.len(), want.len(), "projection {i}, {side:?}");
                for ((zone, a), (of, b)) in got.iter().zip(&want) {
                    assert_eq!(zone, of);
                    check(a, "a dished mark on sheets as found");
                    close(volume(a), volume(b), "a mark against its own");
                }
            }
            // (the dish is no flat mark: 0.004 to 0.04 of the width off the face, not 0.006)
            let zone = |all: &[SpotPiece]| zone_volume(all, SpotSide::Lower, SpotZone::Edge);
            assert!(zone(pieces) > 2.0 * zone(&plain.pieces[i]), "projection {i}: dished");
        }
    }
}

/// Two round projections picked on the outside of two lapped cylinder shells (R 50 to 51.5 inside,
/// 51.5 to 52.5 outside): each is the spot of its diameter at its own site, look A marks on both
/// outer faces, or the dimple dished on the inner face; every mark outside its sheet. An oval among
/// them is refused: its marks are drawn flat.
#[test]
fn round_projections_on_curved_sheets_are_spots_at_their_own_sites() {
    let (inner, outer) = (shell(50.0, 51.5), shell(51.5, 52.5));
    let both: &[&Body] = &[&inner, &outer];
    let in_dir = [-HALF[0], -HALF[1], 0.0];
    let face = outer.face_hits_by_ray(on_shell(60.0, 0.0), in_dir).unwrap()[0].face;
    let round = |z: f64| Projection { at: on_shell(52.5, z), shape: ProjectionShape::Round { d1: 4.0 } };
    let picked = [round(-6.0), round(6.0)];
    let (got, wants, dished) = std::thread::scope(|scope| {
        let h_got = std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn_scoped(scope, || projection_weld_on(both, 1, face, &picked, None).unwrap())
            .expect("spawn curved round projection");
        let h_w0 = std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn_scoped(scope, || {
                let s = spot_site_curved(both, 1, face, picked[0].at, 4.0).unwrap();
                spot_weld_on(both, &s, 4.0, SpotStyle { marks: Some(MARKS), ball: None, pin: None }.within(4.0, s.room)).unwrap()
            })
            .expect("spawn curved round want 0");
        let h_w1 = std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn_scoped(scope, || {
                let s = spot_site_curved(both, 1, face, picked[1].at, 4.0).unwrap();
                spot_weld_on(both, &s, 4.0, SpotStyle { marks: Some(MARKS), ball: None, pin: None }.within(4.0, s.room)).unwrap()
            })
            .expect("spawn curved round want 1");
        let dished = projection_weld_on(both, 1, face, &picked[..1], Some(SpotSide::Upper)).unwrap();
        (
            h_got.join().expect("curved round projection panicked"),
            [h_w0.join().expect("want 0 panicked"), h_w1.join().expect("want 1 panicked")],
            dished,
        )
    });
    assert_eq!(got.len(), 2);
    assert_eq!(dished[0].len(), 6);
    let mut pairs: Vec<(&SpotPiece, Option<&SpotPiece>)> = Vec::with_capacity(18);
    for (g, want) in got.iter().zip(&wants) {
        assert_eq!(g.len(), 6);
        for (a, b) in g.iter().zip(want) {
            assert_eq!((a.zone, a.side), (b.zone, b.side));
            pairs.push((a, Some(b)));
        }
    }
    for a in &dished[0] {
        pairs.push((a, None));
    }
    run_parallel(&pairs, |&(a, want)| {
        if let Some(b) = want {
            close(volume(&a.body), volume(&b.body), "a curved projection's mark");
            check(&a.body, "a curved projection's mark");
            for sheet in both {
                assert!(solidcraft_kernel::boolean(&a.body, sheet, solidcraft_kernel::BoolOp::Intersect).unwrap().is_none(), "a mark inside a sheet");
            }
        } else {
            check(&a.body, "a dished curved projection's mark");
        }
    });
}

/// The outer face of the outer shell, picked from outside along the shells' middle direction.
fn outer_face(outer: &Body) -> usize {
    outer.face_hits_by_ray(on_shell(60.0, 0.0), [-HALF[0], -HALF[1], 0.0]).unwrap()[0].face
}

/// A ring (4 across, 2 inside) and an oval (4 wide, 10 long, along the shells' axis) picked on the
/// outside of the lapped cylinder shells, among a round projection: each zone of their look A marks
/// follows both outer faces, as much as the flat weld's at the same site (to 1 %: the faces curve
/// 1 in 50), every mark outside its sheet. With a dimple on either face (W15) its zones there are the flat weld's dished
/// ones: heights measured along the line keep a zone's volume, to 3 % for the lofted dish.
#[test]
fn rings_and_ovals_on_curved_sheets_follow_the_faces() {
    let (inner, outer) = (shell(50.0, 51.5), shell(51.5, 52.5));
    let both: &[&Body] = &[&inner, &outer];
    let face = outer_face(&outer);
    let picked = [
        Projection { at: on_shell(52.5, -6.0), shape: ProjectionShape::Ring { d1: 4.0, di: 2.0 } },
        Projection { at: on_shell(52.5, 6.0), shape: ProjectionShape::Elongated { b1: 4.0, l1: 10.0, along: [0.0, 0.0, 1.0] } },
        Projection { at: on_shell(52.5, -12.0), shape: ProjectionShape::Round { d1: 4.0 } },
    ];
    let got = projection_weld_on(both, 1, face, &picked, None).unwrap();
    assert_eq!(got.iter().map(Vec::len).collect::<Vec<_>>(), [6, 22, 6]);
    let all_checks: Vec<&Body> = got.iter().flatten().map(|a| &a.body).collect();
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(all_checks.len().max(1));
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                std::thread::Builder::new()
                    .stack_size(8 << 20)
                    .spawn_scoped(scope, || {
                        loop {
                            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(&body) = all_checks.get(i) else { break };
                            check(body, "a curved ring's or oval's mark");
                            for sheet in both {
                                assert!(
                                    solidcraft_kernel::boolean(body, sheet, solidcraft_kernel::BoolOp::Intersect).unwrap().is_none(),
                                    "a mark inside a sheet"
                                );
                            }
                        }
                    })
                    .expect("spawn curved check worker")
            })
            .collect();
        for h in handles {
            h.join().expect("curved check worker panicked");
        }
    });
    for (g, (p, size)) in got.iter().zip(picked.iter().zip([4.0, 10.0, 4.0])) {
        let s = spot_site_curved(both, 1, face, p.at, size).unwrap();
        let flat = ProjectionWeld {
            projections: vec![Projection { at: s.at, ..*p }],
            normal: s.normal,
            thicknesses: s.sheets.iter().map(|x| x.thickness).collect(),
            dimple: None,
        };
        let want = projection_weld(&flat).unwrap().remove(0);
        assert_eq!(g.len(), want.len());
        for (a, b) in g.iter().zip(&want) {
            assert_eq!((a.zone, a.side), (b.zone, b.side));
            let (va, vb) = (volume(&a.body), volume(&b.body));
            assert!((va - vb).abs() <= 1e-2 * vb, "a curved mark against the flat one: {va} != {vb}");
        }
    }
    for dimple in [SpotSide::Lower, SpotSide::Upper] {
        let got = projection_weld_on(both, 1, face, &picked[..2], Some(dimple)).unwrap();
        for (i, (g, (p, size))) in got.iter().zip(picked.iter().zip([4.0, 10.0])).enumerate() {
            let s = spot_site_curved(both, 1, face, p.at, size).unwrap();
            let flat = ProjectionWeld {
                projections: vec![Projection { at: s.at, ..*p }],
                normal: s.normal,
                thicknesses: s.sheets.iter().map(|x| x.thickness).collect(),
                dimple: Some(dimple),
            };
            let want = projection_weld(&flat).unwrap().remove(0);
            assert_eq!(g.len(), want.len(), "projection {i}, {dimple:?}");
            for (a, b) in g.iter().zip(&want) {
                assert_eq!((a.zone, a.side), (b.zone, b.side));
                let (va, vb) = (volume(&a.body), volume(&b.body));
                assert!((va - vb).abs() <= 3e-2 * vb, "projection {i}, {dimple:?}, {:?} {:?}: {va} for {vb}", a.side, a.zone);
                check(&a.body, "a dished ring's or oval's mark on a curved face");
                for sheet in both {
                    assert!(
                        solidcraft_kernel::boolean(&a.body, sheet, solidcraft_kernel::BoolOp::Intersect).unwrap().is_none(),
                        "a dished mark inside a sheet"
                    );
                }
            }
        }
    }
}

/// W15, his "Time one dimple first" (21 Dec): what the dimple adds to a ring and to an oval on the curved shells, each built
/// three times, the best of them.
#[test]
#[ignore = "a timing probe: run by hand"]
fn one_dimple_on_a_curved_sheet_timing_w15() {
    let (inner, outer) = (shell(50.0, 51.5), shell(51.5, 52.5));
    let both: &[&Body] = &[&inner, &outer];
    let face = outer_face(&outer);
    let ring = Projection { at: on_shell(52.5, 0.0), shape: ProjectionShape::Ring { d1: 4.5, di: 2.0 } };
    let oval = Projection { at: on_shell(52.5, 0.0), shape: ProjectionShape::Elongated { b1: 4.0, l1: 10.0, along: [0.0, 0.0, 1.0] } };
    for (what, p) in [("ring", ring), ("oval", oval)] {
        let took = [None, Some(SpotSide::Lower)].map(|dimple| {
            let once = |_| {
                let from = std::time::Instant::now();
                projection_weld_on(both, 1, face, &[p], dimple).unwrap();
                from.elapsed().as_secs_f64()
            };
            (0..3).map(once).fold(f64::INFINITY, f64::min)
        });
        println!("W15 {what}: {:.0} ms without its dimple, {:.0} ms with it", 1e3 * took[0], 1e3 * took[1]);
    }
}

/// An oval (4 wide, 10 long, along the shells' axis) whose end lies a hair (1e-10) inside the
/// shells' edge at z = 15: the room past its centre line's end is half its width and that hair, so
/// its edge zone would be the hair wide. It is left out, the core and the band drawn on both faces.
#[test]
fn an_edge_zone_held_to_a_hair_past_the_band_on_curved_sheets_is_left_out() {
    let (inner, outer) = (shell(50.0, 51.5), shell(51.5, 52.5));
    let both: &[&Body] = &[&inner, &outer];
    let oval = Projection { at: on_shell(52.5, 10.0 - 1e-10), shape: ProjectionShape::Elongated { b1: 4.0, l1: 10.0, along: [0.0, 0.0, 1.0] } };
    let got = projection_weld_on(both, 1, outer_face(&outer), &[oval], None).unwrap().remove(0);
    // per face: the core's strip and two ends, the band's two strips and two ends
    assert_eq!(got.len(), 14);
    for a in &got {
        assert_ne!(a.zone, SpotZone::Edge);
        check(&a.body, "a mark beside the shells' edge");
    }
}

/// W14 (#24180): the edge zone of a ring and of an oval on the curved shells, held by the room to
/// the shells' edge at z = 15. A ring (4 across, 2 inside) whose outer edge lies a hair (1e-10)
/// inside it leaves its edge zone out, as the oval does: core and band on both faces. An oval whose
/// edge zone is half the zone tolerance wide leaves it out too; one twice the zone tolerance wide
/// draws it, a valid mark on each face.
#[test]
fn an_edge_zone_held_to_within_the_zone_tolerance_is_left_out_and_one_past_it_is_drawn() {
    let (inner, outer) = (shell(50.0, 51.5), shell(51.5, 52.5));
    let both: &[&Body] = &[&inner, &outer];
    let face = outer_face(&outer);
    let ring = Projection { at: on_shell(52.5, 13.0 - 1e-10), shape: ProjectionShape::Ring { d1: 4.0, di: 2.0 } };
    let tol = solidcraft_kernel::profiles::zone_tolerance().unwrap();
    // the oval's end, 5 past its centre, lies `room` inside the edge, its edge zone `room` wide
    let oval =
        |room: f64| Projection { at: on_shell(52.5, 10.0 - room), shape: ProjectionShape::Elongated { b1: 4.0, l1: 10.0, along: [0.0, 0.0, 1.0] } };
    let (ring_got, oval_in_got, oval_past_got) = std::thread::scope(|scope| {
        let h_ring = std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn_scoped(scope, || projection_weld_on(both, 1, face, &[ring], None).unwrap().remove(0))
            .expect("spawn ring edge zone");
        let h_in = std::thread::Builder::new()
            .stack_size(8 << 20)
            .spawn_scoped(scope, || projection_weld_on(both, 1, face, &[oval(0.5 * tol)], None).unwrap().remove(0))
            .expect("spawn oval within tol");
        let oval_past = projection_weld_on(both, 1, face, &[oval(2.0 * tol)], None).unwrap().remove(0);
        (h_ring.join().expect("ring edge zone panicked"), h_in.join().expect("oval within tol panicked"), oval_past)
    });
    let mut to_check: Vec<(&Body, &'static str)> = Vec::with_capacity(ring_got.len() + oval_in_got.len() + oval_past_got.len());
    for a in &ring_got {
        to_check.push((&a.body, "a ring's mark beside the shells' edge"));
    }
    for a in &oval_in_got {
        to_check.push((&a.body, "an oval's mark within the tolerance of the edge"));
    }
    for a in &oval_past_got {
        to_check.push((&a.body, "an oval's mark past the tolerance from the edge"));
    }
    run_parallel(&to_check, |&(body, what)| check(body, what));
    assert_eq!((ring_got.len(), ring_got.iter().filter(|a| a.zone == SpotZone::Edge).count()), (4, 0), "a ring's core and band on both faces");
    assert_eq!((oval_in_got.len(), oval_in_got.iter().filter(|a| a.zone == SpotZone::Edge).count()), (14, 0), "left out");
    assert_eq!((oval_past_got.len(), oval_past_got.iter().filter(|a| a.zone == SpotZone::Edge).count()), (22, 8), "drawn on both faces");
}

/// T216: a ring and an oval on the curved shells follow both shells turned 37° about (1, 2, 3),
/// moved by (10, -20, 5) and read back from their records.
#[test]
fn rings_and_ovals_on_curved_sheets_follow_them_turned_and_read_back() {
    let (inner, outer) = (shell(50.0, 51.5), shell(51.5, 52.5));
    let m = solidcraft_kernel::affine::rotation([0.0; 3], [1.0, 2.0, 3.0], 37f64.to_radians()).unwrap();
    let m = [m[0], m[1], m[2], [m[3][0] + 10.0, m[3][1] - 20.0, m[3][2] + 5.0, 1.0]];
    let moved = |b: &Body| Body::from_record(solidcraft_kernel::transform_matrix(b, m).unwrap().record().clone()).unwrap();
    let at = |p: [f64; 3]| solidcraft_kernel::affine::apply_point(&m, p);
    let turn = |v: [f64; 3]| {
        let (o, a) = (at([0.0; 3]), at(v));
        [a[0] - o[0], a[1] - o[1], a[2] - o[2]]
    };
    let build = |inner: &Body, outer: &Body, at: &dyn Fn([f64; 3]) -> [f64; 3], turn: &dyn Fn([f64; 3]) -> [f64; 3]| {
        let face = outer.face_hits_by_ray(at(on_shell(60.0, 0.0)), turn([-HALF[0], -HALF[1], 0.0])).unwrap()[0].face;
        let picked = [
            Projection { at: at(on_shell(52.5, -6.0)), shape: ProjectionShape::Ring { d1: 4.0, di: 2.0 } },
            Projection { at: at(on_shell(52.5, 6.0)), shape: ProjectionShape::Elongated { b1: 4.0, l1: 10.0, along: turn([0.0, 0.0, 1.0]) } },
        ];
        projection_weld_on(&[inner, outer], 1, face, &picked, None).unwrap().into_iter().flatten().collect::<Vec<_>>()
    };
    let (here, there) = std::thread::scope(|scope| {
        let h_here =
            std::thread::Builder::new().stack_size(8 << 20).spawn_scoped(scope, || build(&inner, &outer, &|p| p, &|v| v)).expect("spawn here build");
        let there = build(&moved(&inner), &moved(&outer), &at, &turn);
        (h_here.join().expect("here build panicked"), there)
    });
    assert_eq!(here.len(), there.len());
    for (h, t) in here.iter().zip(&there) {
        close(volume(&t.body), volume(&h.body), "a moved mark");
        // the marks are the faces thickened by the kernel, fitted surfaces: held to 1e-5 mm, as the
        // round projection's are
        let (a, b) = (moved(&h.body).exact_bounds().unwrap(), t.body.exact_bounds().unwrap());
        for (p, q) in [(a.min, b.min), (a.max, b.max)] {
            assert!((p.x - q.x).abs() < 1e-5 && (p.y - q.y).abs() < 1e-5 && (p.z - q.z).abs() < 1e-5, "{a:?} against {b:?}");
        }
    }
}

/// T216: round projections on the curved shells follow both shells turned 37° about (1, 2, 3),
/// moved by (10, -20, 5) and read back from their records.
#[test]
fn round_projections_on_curved_sheets_follow_them_turned_and_read_back() {
    let (inner, outer) = (shell(50.0, 51.5), shell(51.5, 52.5));
    let m = solidcraft_kernel::affine::rotation([0.0; 3], [1.0, 2.0, 3.0], 37f64.to_radians()).unwrap();
    let m = [m[0], m[1], m[2], [m[3][0] + 10.0, m[3][1] - 20.0, m[3][2] + 5.0, 1.0]];
    let moved = |b: &Body| Body::from_record(solidcraft_kernel::transform_matrix(b, m).unwrap().record().clone()).unwrap();
    let at = |p: [f64; 3]| solidcraft_kernel::affine::apply_point(&m, p);
    let build = |inner: &Body, outer: &Body, at: &dyn Fn([f64; 3]) -> [f64; 3]| {
        let (o, a) = (at([0.0; 3]), at([-HALF[0], -HALF[1], 0.0]));
        let face = outer.face_hits_by_ray(at(on_shell(60.0, 0.0)), [a[0] - o[0], a[1] - o[1], a[2] - o[2]]).unwrap()[0].face;
        let picked = [Projection { at: at(on_shell(52.5, 4.0)), shape: ProjectionShape::Round { d1: 4.0 } }];
        projection_weld_on(&[inner, outer], 1, face, &picked, Some(SpotSide::Lower)).unwrap().remove(0)
    };
    let here = build(&inner, &outer, &|p| p);
    let there = build(&moved(&inner), &moved(&outer), &at);
    assert_eq!(here.len(), there.len());
    for (h, t) in here.iter().zip(&there) {
        close(volume(&t.body), volume(&h.body), "a moved mark");
        // a mark on a curved face is the face thickened by the kernel, a fitted surface: its box
        // here moved and there is the same to 1.7e-6 mm (measured on Windows), held to 1e-5
        let (a, b) = (moved(&h.body).exact_bounds().unwrap(), t.body.exact_bounds().unwrap());
        for (p, q) in [(a.min, b.min), (a.max, b.max)] {
            assert!((p.x - q.x).abs() < 1e-5 && (p.y - q.y).abs() < 1e-5 && (p.z - q.z).abs() < 1e-5, "{a:?} against {b:?}");
        }
    }
}

/// W24 on curved sheets: a round projection as found on lapped shells touching is
/// [`projection_weld_on`]'s, with nothing to tell; on shells 0.5 apart (the outer from 52 to 53) a
/// round one, a ring and an oval build too (B25-6), the marks clear of both shells, and tell the gap.
#[test]
fn a_projection_as_found_on_curved_sheets_builds_where_they_touch_and_names_the_gap_where_not() {
    let inner = shell(50.0, 51.5);
    let round = |r: f64| [Projection { at: on_shell(r, 0.0), shape: ProjectionShape::Round { d1: 4.0 } }];
    let touching = shell(51.5, 52.5);
    let face = outer_face(&touching);
    let got = projection_weld_as_found(&[&inner, &touching], 1, face, &round(52.5), None).unwrap();
    assert!(got.notices.is_empty(), "{:?}", got.notices);
    let want = projection_weld_on(&[&inner, &touching], 1, face, &round(52.5), None).unwrap();
    assert_eq!(got.pieces.iter().map(Vec::len).collect::<Vec<_>>(), want.iter().map(Vec::len).collect::<Vec<_>>());

    let apart = shell(52.0, 53.0);
    let both: &[&Body] = &[&inner, &apart];
    let shapes = [
        ProjectionShape::Round { d1: 4.0 },
        ProjectionShape::Ring { d1: 4.0, di: 2.0 },
        ProjectionShape::Elongated { b1: 4.0, l1: 10.0, along: [0.0, 0.0, 1.0] },
    ];
    for (shape, count) in shapes.into_iter().zip([6, 6, 22]) {
        let got = projection_weld_as_found(both, 1, outer_face(&apart), &[Projection { at: on_shell(53.0, 0.0), shape }], None).unwrap();
        let [ProjectionNotice { projection: 0, notice: SpotNotice::Gap { sheet: 0, gap } }] = got.notices[..] else {
            panic!("{shape:?}: {:?}", got.notices);
        };
        assert!((gap - 0.5).abs() < 1e-6, "gap {gap}");
        assert_eq!(got.pieces[0].len(), count, "{shape:?}");
        for piece in &got.pieces[0] {
            check(&piece.body, "a mark on shells apart");
            for sheet in both {
                assert!(solidcraft_kernel::boolean(&piece.body, sheet, solidcraft_kernel::BoolOp::Intersect).unwrap().is_none(), "{shape:?}");
            }
        }
    }
}
