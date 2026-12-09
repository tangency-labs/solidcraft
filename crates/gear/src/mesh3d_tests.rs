//! The 3D sets mesh, proved with the checker in `mesh3d`: through two tooth pitches no surface
//! point of one member is inside the other and the flanks stay in contact (or a backlash
//! apart); half a pitch out of phase they collide. Run with `--nocapture` for every case's
//! numbers.

use crate::det;
use crate::mesh3d::{Pair, Run, Stat, expected_gap as want_gap, motion};
use crate::plan::{Kind, Spec, plan};

/// Driver angles per run (two tooth pitches).
const STEPS: usize = 16;

pub struct Row {
    pub label: String,
    pub m: f64,
    pub backlash: f64,
    /// The gap the backlash asks for ([`want_gap`]).
    pub want_lo: f64,
    pub want_hi: f64,
    pub run: Run,
    /// Member 2 turned half a pitch out of phase.
    pub off: Stat,
    pub warnings: Vec<String>,
}

pub fn measure(label: &str, s: &Spec) -> Row {
    let p = plan(s).unwrap_or_else(|e| panic!("{label}: {e}"));
    assert_eq!(p.bodies.len(), 2, "{label}");
    let m = s.module;
    let (ratio, half, pitch) = motion(s);
    let mut pair = Pair::for_run(&p.bodies[0], &p.bodies[1], 0.03 * m, 0.1 * m, ratio, -pitch, 2.0 * pitch);
    let run = pair.run(ratio, 0.0, 0.0, 2.0 * pitch, STEPS);
    let off = pair.at(0.0, half);
    if std::env::var("MESH3D_WHERE").is_ok() {
        for (what, place, at) in [("deepest", run.place, run.at), ("nearest", run.gap_place, run.gap_at)] {
            pair.a.spin = at;
            pair.b.spin = ratio * at;
            let (la, lb) = (pair.a.local(place), pair.b.local(place));
            for e in [0.005, 0.02, 0.05] {
                let around: Vec<[f64; 3]> = (0..6)
                    .map(|i| {
                        let mut q = place;
                        q[i / 2] += if i % 2 == 0 { e } else { -e };
                        q
                    })
                    .collect();
                eprintln!(
                    "    +-{e}: in body 1 {:?} in body 2 {:?}",
                    around.iter().map(|q| u8::from(pair.a.contains(*q))).collect::<Vec<_>>(),
                    around.iter().map(|q| u8::from(pair.b.contains(*q))).collect::<Vec<_>>()
                );
            }
            eprintln!(
                "  {label}: {what} at driver {at:.4}: body 1 r {:.3} z {:.3}, body 2 r {:.3} z {:.3} (z ranges {:?} {:?})",
                det::hypot(la[0], la[1]),
                la[2],
                det::hypot(lb[0], lb[1]),
                lb[2],
                pair.a.z,
                pair.b.z
            );
        }
    }
    let (want_lo, want_hi) = want_gap(s);
    Row { label: label.to_string(), m, backlash: s.backlash, want_lo, want_hi, run, off, warnings: p.warnings }
}

/// A flank is a spline within `PROFILE_TOLERANCE` of its curve and the checker's surfaces are
/// facets of about a thirtieth of a module, so two flanks in contact may read as crossing by
/// this much (× m).
const DEPTH: f64 = 2.0e-3;
/// How far beyond the backlash the flanks may be from touching at any step (× m).
const GAP: f64 = 2.5e-3;

impl Row {
    pub fn show(&self) {
        let r = &self.run;
        eprintln!(
            "{:<44} pen {:>8.5} m  gap {:>8.5}..{:>8.5} m (backlash {:.3} mm, wants {:.4}..{:.4} mm)  vol {:>7.4} mm3 | half pitch off: pen {:>6.3} mm vol {:>8.2} mm3{}",
            self.label,
            r.penetration / self.m,
            r.gap_min / self.m,
            r.gap_max / self.m,
            self.backlash,
            self.want_lo,
            self.want_hi,
            r.volume,
            self.off.penetration,
            self.off.volume,
            if self.warnings.is_empty() { String::new() } else { format!("  ! {}", self.warnings.join(" | ")) }
        );
    }
    /// No penetration at any step, contact (a backlash apart at most) at every step, and a
    /// collision half a pitch out of phase.
    pub fn check(&self) {
        self.show();
        let (r, m) = (&self.run, self.m);
        assert!(r.penetration <= DEPTH * m, "{}: flanks cross by {} mm at driver angle {}", self.label, r.penetration, r.at);
        assert!(r.gap_max <= self.want_hi + GAP * m, "{}: flanks {} mm apart (the backlash asks for {})", self.label, r.gap_max, self.want_hi);
        assert!(r.gap_min >= self.want_lo - GAP * m, "{}: flanks only {} mm apart (the backlash asks for {})", self.label, r.gap_min, self.want_lo);
        assert!(
            self.off.penetration > 0.1 * m && self.off.volume > 0.02 * m * m * m,
            "{}: half a pitch out of phase should collide: {:?}",
            self.label,
            self.off
        );
    }
}

fn d(k: Kind) -> Spec {
    Spec::defaults_for(k)
}

fn bevels() -> Vec<(&'static str, Spec)> {
    vec![
        ("bevel default 20:30", d(Kind::Bevel)),
        ("bevel mitre 24:24", Spec { teeth: 24, teeth2: 24, ..d(Kind::Bevel) }),
        ("bevel 60deg 16:40", Spec { teeth: 16, teeth2: 40, shaft_angle: 60.0, ..d(Kind::Bevel) }),
        ("bevel 120deg 18:27 backlash", Spec { teeth: 18, teeth2: 27, shaft_angle: 120.0, backlash: 0.1, ..d(Kind::Bevel) }),
        ("bevel 13:31 m3 backlash", Spec { teeth: 13, teeth2: 31, module: 3.0, backlash: 0.1, face_width: 15.0, ..d(Kind::Bevel) }),
    ]
}

fn spirals() -> Vec<(&'static str, Spec)> {
    vec![
        ("spiral default 17:34 35deg", d(Kind::SpiralBevel)),
        ("spiral left 20deg 15:31", Spec { spiral_angle: -20.0, teeth: 15, teeth2: 31, ..d(Kind::SpiralBevel) }),
        ("spiral 60deg shaft 19:28", Spec { shaft_angle: 60.0, teeth: 19, teeth2: 28, ..d(Kind::SpiralBevel) }),
        (
            "spiral 120deg shaft 20:29 backlash",
            Spec { shaft_angle: 120.0, backlash: 0.1, spiral_angle: 30.0, teeth: 20, teeth2: 29, ..d(Kind::SpiralBevel) },
        ),
        ("spiral mitre 45deg 21:21 backlash", Spec { teeth: 21, teeth2: 21, spiral_angle: 45.0, backlash: 0.1, ..d(Kind::SpiralBevel) }),
    ]
}

fn crossed() -> Vec<(&'static str, Spec)> {
    vec![
        ("crossed default 15:25 45/45", d(Kind::CrossedHelical)),
        ("crossed 30/60 18:23", Spec { helix: 30.0, teeth: 18, teeth2: 23, ..d(Kind::CrossedHelical) }),
        ("crossed 60deg shaft 17:29", Spec { shaft_angle: 60.0, helix: 20.0, teeth: 17, teeth2: 29, ..d(Kind::CrossedHelical) }),
        (
            "crossed 120deg shaft 16:24 backlash",
            Spec { shaft_angle: 120.0, helix: 50.0, backlash: 0.1, teeth: 16, teeth2: 24, ..d(Kind::CrossedHelical) },
        ),
        (
            "crossed opposite hands 20:20 backlash",
            Spec { shaft_angle: 30.0, helix: 50.0, teeth: 20, teeth2: 20, backlash: 0.1, ..d(Kind::CrossedHelical) },
        ),
    ]
}

fn worms() -> Vec<(&'static str, Spec)> {
    vec![
        ("worm default 1:30", d(Kind::Worm)),
        ("worm 2-start z41", Spec { starts: 2, teeth: 41, ..d(Kind::Worm) }),
        ("worm 4-start q8 left", Spec { starts: 4, teeth: 36, worm_diameter: 16.0, helix: -1.0, ..d(Kind::Worm) }),
        ("worm left m3 z25 backlash", Spec { helix: -1.0, backlash: 0.1, teeth: 25, module: 3.0, ..d(Kind::Worm) }),
        ("worm 3-start 25deg shift backlash", Spec { starts: 3, backlash: 0.1, shift: 0.3, pressure_angle: 25.0, ..d(Kind::Worm) }),
    ]
}

fn all(sets: &[(&'static str, Spec)]) {
    let rows: Vec<Row> = sets.iter().map(|(n, s)| measure(n, s)).collect();
    for r in &rows {
        r.show();
    }
    for r in &rows {
        r.check();
    }
}

#[test]
fn straight_bevels_mesh() {
    all(&bevels());
}

#[test]
fn spiral_bevels_mesh() {
    all(&spirals());
}

#[test]
fn crossed_helicals_mesh() {
    all(&crossed());
}

#[test]
fn worms_mesh() {
    all(&worms());
}

#[test]
#[ignore = "probe: prints the crossed helical cases' numbers"]
fn probe() {
    for (label, s) in [
        ("x 120 j0", Spec { shaft_angle: 120.0, helix: 50.0, teeth: 16, teeth2: 24, ..d(Kind::CrossedHelical) }),
        ("x 120 j.1", Spec { shaft_angle: 120.0, helix: 50.0, backlash: 0.1, teeth: 16, teeth2: 24, ..d(Kind::CrossedHelical) }),
        ("x 120 60/60 j.1", Spec { shaft_angle: 120.0, helix: 60.0, backlash: 0.1, teeth: 16, teeth2: 24, ..d(Kind::CrossedHelical) }),
        ("x 90 45 j.1", Spec { backlash: 0.1, ..d(Kind::CrossedHelical) }),
        ("x 90 30/60 j.1", Spec { helix: 30.0, backlash: 0.1, teeth: 18, teeth2: 23, ..d(Kind::CrossedHelical) }),
        (
            "x 90 30/60 j.1 stub",
            Spec {
                helix: 30.0,
                backlash: 0.1,
                teeth: 18,
                teeth2: 23,
                rack: crate::involute::BasicRack { addendum: 0.8, dedendum: 1.0, root_radius: 0.3 },
                ..d(Kind::CrossedHelical)
            },
        ),
    ] {
        measure(label, &s).show();
    }
}

/// The window's verdict (`check_mesh`) on the 3D sets: quick, Ok for sound sets (also when one
/// member is built), and interference for a member turned half a pitch.
#[test]
fn window_check_covers_3d_sets() {
    use crate::mesh2d::{Verdict, check_mesh};
    for (label, s) in [
        ("bevel", d(Kind::Bevel)),
        ("spiral bevel", d(Kind::SpiralBevel)),
        ("crossed helical", d(Kind::CrossedHelical)),
        ("hypoid", d(Kind::Hypoid)),
        ("worm", d(Kind::Worm)),
        ("worm backlash", Spec { backlash: 0.1, ..d(Kind::Worm) }),
        ("spiral bevel backlash, gear 2 only", Spec { backlash: 0.1, only: 2, ..d(Kind::SpiralBevel) }),
    ] {
        let mut p = plan(&s).unwrap();
        let t = std::time::Instant::now();
        let r = check_mesh(&p);
        let ms = t.elapsed().as_secs_f64() * 1e3;
        eprintln!("{label:<36} {ms:6.1} ms  {}", r.iter().map(|x| x.message.clone()).collect::<Vec<_>>().join(" | "));
        assert_eq!(r.len(), 1, "{label}");
        assert_eq!(r[0].verdict, Verdict::Ok, "{label}: {}", r[0].message);
        // (The hypoid's bodies are the largest: a 41-tooth ring gear lofted on a flat cone and
        // a pinion through 41 sections.)
        let most = if label == "hypoid" { 1600.0 } else { 1000.0 };
        crate::test_util::assert_quick(label, ms, most);
        // Member 2 turned half its pitch about its own axis.
        let (_, half, _) = motion(&s);
        let f = match &mut p.meshes3d[0].bodies {
            Some(b) => &mut b[1].frame,
            None => &mut p.bodies[1].frame,
        };
        let y = f.y();
        f.x = [0, 1, 2].map(|i| f.x[i] * det::cos(half) + y[i] * det::sin(half));
        let r = check_mesh(&p);
        assert_eq!(r[0].verdict, Verdict::Interferes, "{label} half a pitch out: {}", r[0].message);
    }
}

/// A big worm wheel's sections (its flanks nearly straight) still loft within the tolerance in
/// a few sections, and the plan stays quick.
#[test]
fn big_worm_wheels_loft_in_few_sections() {
    for z in [30, 120, 400] {
        let p = plan(&Spec { teeth: z, ..d(Kind::Worm) }).unwrap();
        let n = p.facts.iter().find(|f| f.label == "wheel loft sections").unwrap_or_else(|| panic!("z{z}: no wheel loft sections fact")).value;
        assert!(n <= 11.0, "z{z}: {n} sections");
    }
}

/// Every kind at its defaults reads as meshing in the window's check (a red "Interferes" on a
/// default set is a false alarm or a real fault, either way a bug).
#[test]
fn window_check_passes_every_default_set() {
    use crate::mesh2d::{Verdict, check_mesh};
    let mut bad = Vec::new();
    for k in Kind::ALL.iter().copied() {
        let p = plan(&d(k)).unwrap_or_else(|e| panic!("{k:?} defaults don't plan: {e}"));
        // The meshes each default has: none for a gear alone (or a spline's shaft and hub, an
        // elliptical pair the check doesn't take).
        let want = match k {
            Kind::Pair | Kind::Bevel | Kind::SpiralBevel | Kind::Hypoid | Kind::CrossedHelical | Kind::Worm => 1,
            Kind::Cycloidal | Kind::CycloidalDrive | Kind::FaceGear => 1,
            Kind::Planetary => 6,
            Kind::BevelPlanetary => 8,
            Kind::Differential => 5,
            _ => 0,
        };
        let results = check_mesh(&p);
        assert_eq!(results.len(), want, "{k:?}: verdicts");
        for r in results {
            eprintln!("{k:?}: {:?} {}", r.verdict, r.message);
            if r.verdict != Verdict::Ok {
                bad.push(format!("{k:?}: {}", r.message));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The face gear's window verdict (its pinion against the face gear's teeth unrolled as a rack
/// at mid length, as the preview draws them): sound sets mesh, and the rack slid half a pitch
/// interferes. (The check once met the rack without the preview's half-pitch start and read
/// every face gear as interfering by 0.5 mm.)
#[test]
fn face_gear_window_check_meets_the_rack_as_drawn() {
    use crate::mesh2d::{Verdict, check_mesh};
    for (label, s) in [
        ("face gear default", d(Kind::FaceGear)),
        ("face gear 20:60 m1.5", Spec { teeth: 20, teeth2: 60, module: 1.5, ..d(Kind::FaceGear) }),
        ("face gear backlash", Spec { backlash: 0.1, ..d(Kind::FaceGear) }),
    ] {
        let mut p = plan(&s).unwrap_or_else(|e| panic!("{label}: {e}"));
        let r = check_mesh(&p);
        assert_eq!(r.len(), 1, "{label}");
        assert_eq!(r[0].verdict, Verdict::Ok, "{label}: {}", r[0].message);
        // The rack half a period further on: a tooth where the pinion has one.
        let g = &mut p.preview[1];
        let half = 0.5 * g.period;
        g.center.x += half;
        let r = check_mesh(&p);
        assert_eq!(r[0].verdict, Verdict::Interferes, "{label} half a pitch out: {}", r[0].message);
    }
}

/// Each row's farthest point found without making every row is the one of all the material
/// points: bodies with prisms, tapers, a ring's taper and wall, trims and revolves.
#[test]
fn the_farthest_point_per_row_is_that_of_every_material_point() {
    use crate::mesh3d::Solid;
    let ring = Spec {
        bevel_planet_mode: crate::plan::BevelPlanetMode::Ring,
        shaft_angle: 45.0,
        teeth: 20,
        teeth2: 10,
        planets: 3,
        ..Spec::defaults_for(Kind::BevelPlanetary)
    };
    for s in [d(Kind::Pair), d(Kind::Helical), d(Kind::Bevel), d(Kind::Planetary), ring] {
        let p = plan(&s).unwrap();
        for b in &p.bodies {
            let solid = Solid::new(b, 0.3);
            let mut all: std::collections::BTreeMap<u64, f64> = std::collections::BTreeMap::new();
            for q in solid.material_points(0.2) {
                let r = all.entry(q[2].to_bits()).or_insert(0.0);
                *r = r.max(det::hypot(q[0], q[1]));
            }
            let rows = solid.farthest_per_row(0.2);
            // Every row of the material points, with the same farthest point; a trimmed body
            // also has the finer rows taken again round its widest point and its ends.
            let trimmed = b.steps.iter().any(|st| matches!(st, crate::plan::Step::Revolve { op: crate::plan::Op::Intersect, .. }));
            let mut matched = std::collections::BTreeSet::new();
            for q in rows {
                let Some(&want) = all.get(&q[2].to_bits()) else {
                    assert!(trimmed, "{}: a row at z {} the material points don't have", b.name, q[2]);
                    continue;
                };
                assert!(matched.insert(q[2].to_bits()), "{}: two rows at z {}", b.name, q[2]);
                assert!(
                    (det::hypot(q[0], q[1]) - want).abs() <= 1e-12 * want.max(1.0),
                    "{} at z {}: {} against {want}",
                    b.name,
                    q[2],
                    det::hypot(q[0], q[1])
                );
            }
            assert_eq!(matched.len(), all.len(), "{}: one point per z", b.name);
        }
    }
}

/// A loft whose sections are not made of the same segments is no material (it used to panic).
#[test]
fn loft_of_unlike_sections_is_empty() {
    use crate::geom::{Outline, Seg, V2};
    use crate::mesh3d::Solid;
    use crate::plan::{Body, Frame, Op, Step};
    let square = Outline {
        segs: vec![
            Seg::Line(V2::new(-1.0, -1.0), V2::new(1.0, -1.0)),
            Seg::Line(V2::new(1.0, -1.0), V2::new(1.0, 1.0)),
            Seg::Line(V2::new(1.0, 1.0), V2::new(-1.0, 1.0)),
            Seg::Line(V2::new(-1.0, 1.0), V2::new(-1.0, -1.0)),
        ],
    };
    let body = Body {
        name: "loft".into(),
        frame: Frame::at([0.0; 3]),
        steps: vec![Step::Loft { sections: vec![(square, 0.0), (Outline::circle(V2::ZERO, 1.0), 1.0)], op: Op::New }],
    };
    let solid = Solid::new(&body, 0.1);
    assert!(!solid.contains([0.0, 0.0, 0.5]));
    assert!(solid.material_points(0.1).is_empty());
}

/// A group's trim takes away only from what the group made before it: a cylinder joined after
/// the group's intersect keeps its whole surface, and the prism made before the intersect is
/// still trimmed.
#[test]
fn a_groups_trim_keeps_what_is_joined_after_it() {
    use crate::geom::V2;
    use crate::mesh3d::Solid;
    use crate::plan::{Body, Frame, Op, Step};
    let cyl = |r: f64, op: Op| Step::Revolve { profile: vec![V2::new(0.0, 0.0), V2::new(r, 0.0), V2::new(r, 10.0), V2::new(0.0, 10.0)], op };
    let body = Body {
        name: "group".into(),
        frame: Frame::at([0.0; 3]),
        steps: vec![Step::Group { steps: vec![cyl(5.0, Op::New), cyl(3.0, Op::Intersect), cyl(6.0, Op::Join)], op: Op::New }],
    };
    let solid = Solid::new(&body, 0.3);
    assert!(solid.contains([5.5, 0.0, 5.0]));
    let reach = |p: &[f64; 3]| det::hypot(p[0], p[1]);
    let pts = solid.material_points(0.5);
    assert!(pts.iter().any(|p| (reach(p) - 6.0).abs() < 1e-9), "the joined cylinder's surface is kept");
    assert!(!pts.iter().any(|p| (reach(p) - 5.0).abs() < 1e-9), "the first cylinder's surface is trimmed");
    // (A row only the profiles' edges on the axis reach reads 0: those are inside, not trimmed.)
    for p in solid.farthest_per_row(0.5).into_iter().filter(|p| reach(p) > 1e-9) {
        assert!((reach(&p) - 6.0).abs() < 1e-9, "at z {}: {}", p[2], reach(&p));
    }
}

/// A 3D mesh check of a plan with no two bodies says nothing meets (it used to panic).
#[test]
fn check_without_bodies_is_no_contact() {
    use crate::mesh2d::Verdict;
    use crate::mesh3d::{MeshPair3, check};
    use crate::plan::Plan;
    let m = MeshPair3 { a: 0, b: 1, bodies: None, ratio: -1.0, period: 0.5, gap: (0.0, 0.1), scale: 1.0, labels: None };
    let r = check(&Plan::default(), &m);
    assert_eq!(r.verdict, Verdict::NoContact);
    assert_eq!(r.penetration_mm, 0.0);
}

#[test]
fn a_skewed_patchs_nearest_point_is_on_its_border_not_at_the_clamped_parameters() {
    use crate::mesh3d::patch_offset;
    // The patch ± (1, 0, 0) ± (1, 1, 0) has corners (2, 1), (0, −1), (−2, −1), (0, 1). From
    // (2.5, −1) the clamped parameters (a = 1, b = −1) give the corner (0, −1), 2.5 away; the
    // nearest point is on the side a = 1 (from (0, −1) to (2, 1)), 2.5 / √2 away.
    let (r, within) = patch_offset([2.5, -1.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]);
    assert!(!within);
    let d = (r[0] * r[0] + r[1] * r[1] + r[2] * r[2]).sqrt();
    assert!((d - 2.5 / 2f64.sqrt()).abs() < 1e-12, "{d}");
    // Inside the patch: its plane's distance, and within.
    let (r, within) = patch_offset([0.5, 0.2, 0.3], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]);
    assert!(within && r[0].abs() < 1e-12 && r[1].abs() < 1e-12 && (r[2] - 0.3).abs() < 1e-12, "{r:?}");
}

#[test]
fn nothing_within_reach_is_lost_contact_whatever_the_backlash_allows() {
    use crate::mesh3d::out_of_reach;
    // Stat::FAR is what a run reports where no flank was in reach: never a measured gap.
    assert!(out_of_reach(Stat::FAR));
    assert!(out_of_reach(f64::NAN));
    assert!(!out_of_reach(0.0) && !out_of_reach(0.99 * Stat::FAR));
}

#[test]
fn samples_spread_far_apart_make_a_bounded_grid() {
    use crate::mesh3d::{Sample, Solid, one_way};
    // Two target samples 1e5 mm apart on every axis at a 0.3 mm cell: a grid of (1e5 / 0.3)³
    // ≈ 4e16 cells, which could not be allocated. The cell widens instead, and a query far from
    // both finds nothing.
    let p = plan(&Spec::default()).unwrap();
    let target = Solid::new(&p.bodies[0], 0.5);
    let at = |p: [f64; 3]| Sample { p, n: [0.0, 0.0, 1.0], hu: [0.1, 0.0, 0.0], hv: [0.0, 0.1, 0.0], area: 0.04 };
    let ts = [at([0.0; 3]), at([1e5; 3])];
    let (deep, near, volume, _) = one_way(&[at([1e9, 0.0, 0.0])], &target, &ts, 0.3);
    assert_eq!((deep, near, volume), (0.0, Stat::FAR, 0.0));
}
