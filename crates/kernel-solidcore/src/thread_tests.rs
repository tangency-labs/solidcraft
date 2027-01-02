//! Booleans with helical tools: faceted (modelled threads), and B-rep cuts by screw sweeps.

use cad_geom::det::DetMath;
use cad_geom::helix_mesh::sweep_helix_mesh;
use std::f64::consts::PI;

use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_geom::MeshGeom;

use crate::{Body, BoolOp, cylinder, faceted_boolean};

/// A trapezoid groove screwed into a shaft: the result is closed, and the volume removed is
/// the section's 2π∫r dA per turn over the turns inside the shaft.
#[test]
fn faceted_cut_of_a_helical_groove() {
    let shaft = cylinder(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 1.5, 4.0).unwrap();
    let (p, k) = (0.5, Vec3::new(0.0, 0.0, 1.0));
    // From a turn under the shaft to its middle: 4.5 turns, the first half-turn in the air.
    let base = Vec3::new(0.0, 0.0, -p);
    let plane = Plane { origin: base, x: Vec3::new(1.0, 0.0, 0.0), y: k };
    let section = [Vec2::new(1.2, -0.06), Vec2::new(1.6, -0.06), Vec2::new(1.6, 0.06), Vec2::new(1.2, 0.06)];
    let groove = sweep_helix_mesh(&plane, &section, base, k, p, 5.0, 48).unwrap();
    let cut = faceted_boolean(&shaft, &groove, BoolOp::Cut, 1e-3).unwrap().unwrap();
    // The cut's own volume (SMLib's, of its exact faces): a mesh's at 0.01 mm sags inside the
    // shaft's round wall by 0.18 mm³, five times the 3 % the groove is held to.
    let m = crate::measure(&cut).unwrap();
    // In the shaft from z = 0: the section (r 1.2…1.5, 0.12 tall) for 4 turns, plus the part of
    // the first turn's section above z = 0 (its z range is ±0.06 about the turn's height).
    let per_turn = 2.0 * PI * 0.12 * (1.5f64.det_powi(2) - 1.2f64.det_powi(2)) / 2.0;
    let removed = PI * 2.25 * 4.0 - m.volume;
    assert!((removed - 4.0 * per_turn).abs() < 0.03 * per_turn * 4.0, "{removed} vs {}", 4.0 * per_turn);
}

/// A groove cut into the wall of a bore through a block (a nut): it runs out of both ends.
#[test]
fn faceted_cut_into_a_bore() {
    let nut = crate::box_solid(Vec3::new(-3.0, -3.0, 0.0), Vec3::new(3.0, 3.0, 2.0)).unwrap();
    let bore = cylinder(Vec3::new(0.0, 0.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 1.23, 4.0).unwrap();
    let nut = crate::boolean(&nut, &bore, BoolOp::Cut).unwrap().unwrap();
    let v0 = nut.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap().measure().volume;
    let (p, k) = (0.5, Vec3::new(0.0, 0.0, 1.0));
    let base = Vec3::new(0.0, 0.0, -p);
    let plane = Plane { origin: base, x: Vec3::new(1.0, 0.0, 0.0), y: k };
    let section = [Vec2::new(1.1, -0.1), Vec2::new(1.5, -0.1), Vec2::new(1.5, 0.1), Vec2::new(1.1, 0.1)];
    let groove = sweep_helix_mesh(&plane, &section, base, k, p, 6.0, 48).unwrap();
    let cut = faceted_boolean(&nut, &groove, BoolOp::Cut, 2.5e-3).unwrap().unwrap();
    let removed = v0 - cut.mesh(&crate::MeshTolerance::chord(1e-3)).unwrap().measure().volume;
    // Four turns of the section's part outside the bore (r 1.23…1.5, 0.2 tall).
    let want = 4.0 * PI * 0.2 * (1.5f64.det_powi(2) - 1.23f64.det_powi(2));
    assert!((removed - want).abs() < 0.03 * want, "{removed} vs {want}");
}

/// #8916: an M10 thread's crest or its root moved by the 0.15 mm a 3D printed part needs, in and
/// out. It was refused at most distances: where the thread runs out through the rod's ends a
/// corner's tolerance was up to twice too small for the edges ending there.
///
/// The rod is four whole turns long, so moving a land from r to r + d adds four turns of the
/// strip between them, 2π∫r w(r) dr with w the width of the material (the crest) or of the
/// groove (the root) at r.
#[test]
fn a_modelled_threads_faces_move_for_a_printed_fit() {
    let (crest, root, p, turns) = (5.0, 4.08, 1.5, 4.0);
    let k = Vec3::new(0.0, 0.0, 1.0);
    // The groove: p/6 wide at the root, its walls 30 degrees to the plane across the axis.
    let slope = (PI / 6.0).det_tan();
    let half = |r: f64| p / 12.0 + (r - root) * slope;
    let shaft = cylinder(Vec3::ZERO, k, crest, turns * p).unwrap();
    let base = Vec3::new(0.0, 0.0, -p);
    let plane = Plane { origin: base, x: Vec3::new(1.0, 0.0, 0.0), y: k };
    let mouth = crest + 0.05 * p;
    let section = [Vec2::new(root, -half(root)), Vec2::new(mouth, -half(mouth)), Vec2::new(mouth, half(mouth)), Vec2::new(root, half(root))];
    let region = Region2 { outer: Loop2::polygon(&section), holes: Vec::new() };
    let groove = crate::sweep_helix_radial(&plane, &region, base, k, p, turns + 2.0, &[], true).unwrap();
    let thread = crate::boolean(&shaft, &groove, BoolOp::Cut).unwrap().unwrap();
    let volume = |b: &Body| crate::measure(b).unwrap().volume;
    let lands = |b: &Body, r: f64| -> Vec<usize> {
        (0..b.face_count()).filter(|&f| crate::cylinder_face(b, f).is_some_and(|c| (c.radius - r).abs() < 1e-6)).collect()
    };
    let moved = |b: &Body, faces: &[usize], d: f64| {
        let r = crate::offset_faces_numbered(b, faces, d).unwrap_or_else(|e| panic!("{d}: {e}")).unwrap();
        assert!(r.validity().is_empty(), "{d}: {:?}", r.validity());
        r
    };
    // turns * 2 pi * the integral of r (a + b r) from `r` to `r + d`
    let strip = |r: f64, d: f64, a: f64, b: f64| {
        let part = |x: f64| a * x * x / 2.0 + b * x * x * x / 3.0;
        turns * 2.0 * PI * (part(r + d) - part(r))
    };
    let (wide, widens) = (p / 6.0 - 2.0 * root * slope, 2.0 * slope);
    let was = volume(&thread);
    for d in [-0.15, 0.15] {
        let r = moved(&thread, &lands(&thread, crest), d);
        assert!(!lands(&r, crest + d).is_empty() && lands(&r, crest).is_empty());
        let want = strip(crest, d, p - wide, -widens);
        assert!((volume(&r) - was - want).abs() < 1e-4 * want.abs(), "crest {d}: {} vs {want}", volume(&r) - was);
        let r = moved(&thread, &lands(&thread, root), d);
        assert!(!lands(&r, root + d).is_empty() && lands(&r, root).is_empty());
        let want = strip(root, d, wide, widens);
        assert!((volume(&r) - was - want).abs() < 1e-4 * want.abs(), "root {d}: {} vs {want}", volume(&r) - was);
    }
}

/// A thread of many turns of an M8 groove: the groove's facets come in sweep order, thousands of
/// them, and the cut is one valid solid that has lost exactly the groove inside the shaft.
///
/// The groove runs a turn past each end of the shaft, so the shaft keeps whole turns of it: its
/// section's 2π∫r dA (r 3.3…4, inside the shaft) per turn. The groove is faceted at 48 steps a
/// turn: at a station it is the section itself, and between two it lies on the chords, no closer
/// in than the section scaled towards the axis by cos(π/48). So the volume removed
/// lies between that of the exact helix and of the scaled section's, each analytic. The two are
/// 1.8 % apart; the window this test held before (0.6…0.95 of the shaft's volume) was over a
/// hundred times as wide.
#[test]
fn a_long_thread_cuts_to_its_groove_volume() {
    long_thread(TURNS);
}

/// The test above at a real M8 × 60 bolt's length: 48 turns, about 19,000 groove triangles.
/// Ignored because the boolean's time grows about as the square of the turns (750 s of a 945 s
/// test on CI at this size, #14453); run it with `--ignored` when working on that.
#[test]
#[ignore = "48 turns: about 15 minutes, the boolean grows about as the square of the turns (#14453)"]
fn a_bolt_length_thread_cuts_to_its_groove_volume() {
    long_thread(48);
}

/// Turns of the shaft in `a_long_thread_cuts_to_its_groove_volume`.
const TURNS: u32 = 6;

fn long_thread(turns: u32) {
    let (r, p) = (4.0, 1.25);
    let len = p * f64::from(turns);
    let shaft = cylinder(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), r, len).unwrap();
    let k = Vec3::new(0.0, 0.0, 1.0);
    let base = Vec3::new(0.0, 0.0, -p);
    let plane = Plane { origin: base, x: Vec3::new(1.0, 0.0, 0.0), y: k };
    // The section: 0.16 tall at r 3.3, 1 tall at r 4.1 (past the shaft's wall).
    let section = [Vec2::new(3.3, -0.08), Vec2::new(4.1, -0.5), Vec2::new(4.1, 0.5), Vec2::new(3.3, 0.08)];
    let steps = 48u32;
    let groove = sweep_helix_mesh(&plane, &section, base, k, p, len / p + 2.0, steps as usize).unwrap();
    let cut = faceted_boolean(&shaft, &groove, BoolOp::Cut, p * 0.005).unwrap().unwrap();
    assert!(cut.validity().is_empty(), "{:?}", cut.validity());
    // The cut's own volume (SMLib's, of its exact faces).
    let removed = PI * r * r * len - crate::measure(&cut).unwrap().volume;
    // The section scaled by s towards the axis, inside the shaft: height h(ρ) = 0.16 + 1.05 (ρ/s − 3.3)
    // for ρ from 3.3 s to r; turns × 2π∫ρ h(ρ) dρ.
    let groove_volume = |s: f64| {
        let (a, b) = (3.3 * s, r);
        let (c0, c1) = (0.16 - 1.05 * 3.3, 1.05 / s);
        f64::from(turns) * 2.0 * PI * (c0 * (b * b - a * a) / 2.0 + c1 * (b.det_powi(3) - a.det_powi(3)) / 3.0)
    };
    let (exact, chords) = (groove_volume(1.0), groove_volume((PI / f64::from(steps)).det_cos()));
    // 1e-4 of slack for the facets' own triangulation (a side's quads are not quite flat).
    assert!(removed > exact * (1.0 - 1e-4) && removed < chords * (1.0 + 1e-4), "{removed} not in {exact}…{chords}");
}

/// What lies past each end of a shaft's face: the d16 collar under it, the air over its cap.
#[test]
fn material_past_the_ends_of_a_shaft_face() {
    let k = Vec3::new(0.0, 0.0, 1.0);
    let collar = cylinder(Vec3::ZERO, k, 8.0, 10.0).unwrap();
    let shaft = cylinder(Vec3::new(0.0, 0.0, 10.0), k, 5.0, 25.0).unwrap();
    let part = crate::boolean(&collar, &shaft, BoolOp::Union).unwrap().unwrap();
    let c = crate::cylinder_face_at(&part, Vec3::new(5.0, 0.0, 20.0)).unwrap();
    assert!((c.radius - 5.0).abs() < 1e-9 && c.start < c.end, "{c:?}");
    let at = |z: f64| (z - c.axis_point.z) / c.axis.z;
    let (lo, hi) = (at(10.0).min(at(35.0)), at(10.0).max(at(35.0)));
    assert!((lo - c.start).abs() < 1e-6 && (hi - c.end).abs() < 1e-6, "{c:?}");
    let below = if c.axis.z > 0.0 { (c.start - 2.25, c.start - 1.5) } else { (c.end + 1.5, c.end + 2.25) };
    let above = if c.axis.z > 0.0 { (c.end + 1.5, c.end + 2.25) } else { (c.start - 2.25, c.start - 1.5) };
    assert!(crate::material_in_ring(&part, &c, 4.19, 5.0, below).unwrap(), "the collar is past the shaft's bottom end");
    assert!(!crate::material_in_ring(&part, &c, 4.19, 5.0, above).unwrap(), "nothing is past its top end");
    let run = solidcraft_smlib::trace::Run::new();
    let probe = |along| run.within(|| crate::material_in_ring(&part, &c, 4.19, 5.0, along));
    let extruded = || run.take().iter().any(|e| matches!(e, solidcraft_smlib::trace::Event::Call { op: "extrude", .. }));
    assert!(!probe(above).unwrap(), "nothing is past its top end");
    assert!(!extruded(), "no probe solid needed beyond the bounding box");
    assert!(probe((above.0, above.0 + 1e-8)).is_err(), "still validate the probe distance");
    let stop = solidcraft_smlib::stop::Stop::new();
    stop.stop();
    assert!(stop.within(|| probe(above)).is_err(), "a cancelled clearance check cannot report a free end");
    assert!(probe(below).unwrap(), "the collar is past the shaft's bottom end");
    assert!(extruded(), "the shoulder needs an exact intersection");
    let cap = at(35.0);
    let touching = if c.axis.z > 0.0 { (cap, cap + 1.0) } else { (cap - 1.0, cap) };
    assert!(!probe(touching).unwrap());
    assert!(extruded(), "touching boxes need an exact intersection");
    // Along the face itself the ring is the shaft's own material.
    assert!(crate::material_in_ring(&part, &c, 4.19, 4.99, (lo + 5.0, lo + 6.0)).unwrap());
}

/// A stopped ring probe stops before it measures the body: a placed copy's first measure
/// imports its source, which no stop interrupts, so the stop is checked before the bounds.
#[test]
fn a_stopped_ring_probe_measures_nothing_of_the_body() {
    let k = Vec3::new(0.0, 0.0, 1.0);
    let shaft = cylinder(Vec3::new(0.0, 0.0, 10.0), k, 5.0, 25.0).unwrap();
    let c = crate::cylinder_face_at(&shaft, Vec3::new(5.0, 0.0, 20.0)).unwrap();
    let fresh = cylinder(Vec3::new(0.0, 0.0, 10.0), k, 5.0, 25.0).unwrap();
    assert!(!fresh.has_cached_exact_bounds(), "a body just made has measured nothing");
    let above = if c.axis.z > 0.0 { (c.end + 1.5, c.end + 2.25) } else { (c.start - 2.25, c.start - 1.5) };
    let stop = solidcraft_smlib::stop::Stop::new();
    stop.stop();
    assert!(stop.within(|| crate::material_in_ring(&fresh, &c, 4.19, 5.0, above)).is_err());
    assert!(!fresh.has_cached_exact_bounds(), "the stopped probe measured the body");
    // Not stopped, the probe measures the body and answers from its box.
    assert!(!crate::material_in_ring(&fresh, &c, 4.19, 5.0, above).unwrap());
    assert!(fresh.has_cached_exact_bounds());
}

/// A ring the sweep refuses (its radius past the sweep's largest coordinate) is refused alike
/// wherever it lies: past the shaft's free end, where the box would show it misses the shaft,
/// as along the shaft, where it meets it.
#[test]
fn a_ring_past_the_sweeps_limits_is_refused_past_a_free_end_too() {
    let k = Vec3::new(0.0, 0.0, 1.0);
    let shaft = cylinder(Vec3::new(0.0, 0.0, 10.0), k, 5.0, 25.0).unwrap();
    let c = crate::cylinder_face_at(&shaft, Vec3::new(5.0, 0.0, 20.0)).unwrap();
    let above = if c.axis.z > 0.0 { (c.end + 3.0, c.end + 4.0) } else { (c.start - 4.0, c.start - 3.0) };
    let along = (c.start + 5.0, c.start + 6.0);
    let huge = 2e9;
    assert!(huge > solidcore_ops::sweep::MAX_COORD);
    let past = crate::material_in_ring(&shaft, &c, 0.0, huge, above).map_err(|e| e.to_string());
    let over = crate::material_in_ring(&shaft, &c, 0.0, huge, along).map_err(|e| e.to_string());
    assert!(over.is_err(), "{over:?}");
    assert_eq!(past, over, "refused alike past the free end");
    // Within the limits the free end is still answered from the box.
    assert!(!crate::material_in_ring(&shaft, &c, 0.0, 1e3, above).unwrap());
}

/// Picking and measuring a thread face must not request any display tessellation.
#[test]
fn thread_face_query_does_not_tessellate() {
    let body = cylinder(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), 4.0, 12.0).unwrap().keeping_meshes();
    let before = body.cached_mesh_count();
    let face = crate::cylinder_face_at(&body, Vec3::new(4.0, 0.0, 2.0)).unwrap();
    assert_eq!(body.cached_mesh_count(), before);
    // The circular rims of this cylinder are the planes z=0 and z=12.
    assert_eq!(face.start, 0.0);
    assert_eq!(face.end, 12.0);
}

mod screwed_box_tunnel {
    //! A rod with a sealed helical tunnel: the cylinder of radius 500 about the z axis from z = 0 to
    //! z = 2000, less everything the box 250 <= x <= 350, -50 <= y <= 50, 200 <= z <= 300 passes
    //! through as the screw about the z axis rising 400 a turn carries it two whole turns. Built from
    //! the box at both ends and the screw sweeps of its faces z = 200 and z = 300, of its section by
    //! the plane y = 0 and of its sections through its outer upright edges: each crosses the screw's
    //! motion, so its sweep is what it passes through. It built at 0.64.0 and was refused on main
    //! after the cylinders the sweeps make took the knots of their forms, a unit in the last place
    //! off the canonical ones (`surface::implicit::exact_form_converter`).
    //!
    //! The tunnel's volume is an integral over the radius r. The box's section by the cylinder of
    //! radius r, unrolled to (angle, height), is one or two rectangles of height h between angles
    //! (`section`). The screw slides them along the segment s = (4 pi, 800) (two turns, in radians and
    //! height). Sheared by angle' = angle - k height, k = 4 pi / 800, the segment stands upright and
    //! the shear keeps area, so the swept area is the integral over angle' of the height the section
    //! spans there, plus 800 times the width of its shadow on the angle' axis (the gaps between the
    //! two rectangles are far shorter than 800). The height spanned is piecewise linear in angle',
    //! so the midpoint rule between its corners is exact; r times that area integrated over r is the
    //! tunnel. It gives 48.480107872487 at a hundredth of the size, the rod 500 pi less it
    //! 1522.316218922409.

    use cad_geom::det::DetMath;
    use std::f64::consts::PI;

    use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};

    use crate::{Body, BoolOp, boolean, box_solid, cylinder, sweep_helix};

    const S: f64 = 100.0;
    const LEAD: f64 = 4.0 * S;
    const TURNS: f64 = 2.0;
    const X0: f64 = 2.5 * S;
    const X1: f64 = 3.5 * S;
    const HALF: f64 = 0.5 * S;
    const H: f64 = 1.0 * S;

    fn v3(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Region2 {
        let pts = [Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)];
        Region2 { outer: Loop2::polygon(&pts), holes: vec![] }
    }

    /// `p` turned by `deg` degrees about the z axis, from +x toward +y.
    fn turned(p: Vec3, deg: f64) -> Vec3 {
        let (s, c) = deg.to_radians().det_sin_cos();
        v3(c * p.x - s * p.y, s * p.x + c * p.y, p.z)
    }

    fn xz() -> Plane {
        Plane { origin: Vec3::ZERO, x: Vec3::X, y: Vec3::Z }
    }

    fn screw(plane: &Plane, region: &Region2) -> Body {
        sweep_helix(plane, region, Vec3::ZERO, Vec3::Z, LEAD, TURNS).expect("the screw sweep builds")
    }

    fn tunnelled_rod() -> Body {
        let mut tunnel = vec![
            box_solid(v3(X0, -HALF, 2.0 * S), v3(X1, HALF, 2.0 * S + H)).expect("box"),
            box_solid(v3(X0, -HALF, 2.0 * S + TURNS * LEAD), v3(X1, HALF, 2.0 * S + H + TURNS * LEAD)).expect("box"),
        ];
        for z in [2.0 * S, 2.0 * S + H] {
            let level = Plane { origin: v3(0.0, 0.0, z), x: Vec3::X, y: Vec3::Y };
            tunnel.push(screw(&level, &rect(X0, -HALF, X1, HALF)));
        }
        tunnel.push(screw(&xz(), &rect(X0, 2.0 * S, X1, 2.0 * S + H)));
        let corner = X1.det_hypot(HALF);
        let angle = (HALF / X1).det_atan().to_degrees();
        for side in [-1.0, 1.0] {
            let p = xz();
            let half = Plane { origin: p.origin, x: turned(p.x, side * angle), y: turned(p.y, side * angle) };
            tunnel.push(screw(&half, &rect(X0 * corner / X1, 2.0 * S, corner, 2.0 * S + H)));
        }
        let mut rod = cylinder(Vec3::ZERO, Vec3::Z, 5.0 * S, 20.0 * S).expect("rod");
        for (i, piece) in tunnel.iter().enumerate() {
            rod = boolean(&rod, piece, BoolOp::Cut)
                .unwrap_or_else(|e| panic!("cut {i} of the tunnel is refused: {e}"))
                .unwrap_or_else(|| panic!("cut {i} of the tunnel leaves nothing"));
        }
        rod
    }

    /// The angles (radians) of the box's section by the cylinder of radius `r`.
    fn section(r: f64) -> Vec<(f64, f64)> {
        let (inner, outer) = (X0.det_hypot(HALF), X1.det_hypot(HALF));
        if r <= X0 || r >= outer {
            vec![]
        } else if r <= inner {
            let a = (X0 / r).min(1.0).det_acos();
            vec![(-a, a)]
        } else if r <= X1 {
            let b = (HALF / r).det_asin();
            vec![(-b, b)]
        } else {
            let (a, b) = ((X1 / r).det_acos(), (HALF / r).min(1.0).det_asin());
            vec![(-b, -a), (a, b)]
        }
    }

    /// The area the section at radius `r` sweeps, on the cylinder of that radius.
    fn swept_area(r: f64) -> f64 {
        let ivs = section(r);
        if ivs.is_empty() {
            return 0.0;
        }
        let (rise, sweep) = (TURNS * LEAD, TURNS * 2.0 * PI);
        let k = sweep / rise;
        let lo = ivs.iter().map(|v| v.0).fold(f64::INFINITY, f64::min);
        let hi = ivs.iter().map(|v| v.1).fold(f64::NEG_INFINITY, f64::max);
        // the height the section spans at sheared angle t
        let span = |t: f64| {
            let pieces: Vec<(f64, f64)> = ivs.iter().map(|&(a, b)| (((a - t) / k).max(0.0), ((b - t) / k).min(H))).filter(|(l, u)| l <= u).collect();
            if pieces.is_empty() {
                return 0.0;
            }
            pieces.iter().map(|p| p.1).fold(f64::NEG_INFINITY, f64::max) - pieces.iter().map(|p| p.0).fold(f64::INFINITY, f64::min)
        };
        let mut corners: Vec<f64> = ivs.iter().flat_map(|&(a, b)| [a, b, a - k * H, b - k * H]).collect();
        corners.sort_by(f64::total_cmp);
        // linear between corners but not continuous across them (a rectangle's piece ends), so
        // each piece is taken at its middle
        let spanned: f64 = corners.windows(2).map(|w| (w[1] - w[0]) * span(0.5 * (w[0] + w[1]))).sum();
        r * (spanned + rise * ((hi - lo) + k * H))
    }

    /// Tanh-sinh quadrature of `f` over [a, b] (the section's angles have square-root ends).
    fn tanh_sinh(f: impl Fn(f64) -> f64, a: f64, b: f64) -> f64 {
        let (c, d, step) = (0.5 * (a + b), 0.5 * (b - a), 1.0 / 64.0);
        let mut sum = 0.0;
        for i in -192..=192 {
            let t = f64::from(i) * step;
            let u = 0.5 * PI * t.det_sinh();
            let (x, w) = (u.det_tanh(), 0.5 * PI * t.det_cosh() / u.det_cosh().det_powi(2));
            if x.abs() < 1.0 {
                sum += w * f(c + d * x);
            }
        }
        sum * step * d
    }

    #[test]
    fn a_box_screwed_inside_a_rod_a_hundred_times_larger_leaves_its_tunnel() {
        let (inner, outer) = (X0.det_hypot(HALF), X1.det_hypot(HALF));
        let tunnel: f64 = [(X0, inner), (inner, X1), (X1, outer)].iter().map(|&(a, b)| tanh_sinh(swept_area, a, b)).sum();
        let expected = PI * (5.0 * S).det_powi(2) * 20.0 * S - tunnel;
        let at_a_hundredth = expected / S.det_powi(3);
        assert!((at_a_hundredth - 1_522.316_218_922_409).abs() < 1e-8, "the derivation gives {at_a_hundredth}");

        let rod = tunnelled_rod();
        assert_eq!(rod.shell_count(), 2, "the rod and the tunnel's wall");
        let volume = rod.volume_at(0.0).expect("volume");
        assert!((volume - expected).abs() <= 1e-8 * expected, "volume {volume}, expected {expected}");
    }
}
