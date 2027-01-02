//! The operations against analytic volumes and topology counts. `SMLIB_OPS_SHOTS=<dir>` also
//! writes every result there as a native `.smb`, to render.

use super::*;
use crate::CheckLevel;
use cad_geom::det::DetMath;

/// Relative accuracy of SMLib's volume integration in these tests.
const ACC: f64 = 1e-7;

fn cube(a: f64) -> Brep {
    Brep::make_box([0.0; 3], [a; 3]).unwrap()
}

fn volume(b: &Brep) -> f64 {
    b.volume(ACC).unwrap()
}

fn assert_close(got: f64, want: f64, rel: f64, what: &str) {
    assert!((got - want).abs() <= rel * want.abs(), "{what}: {got} vs analytic {want} (rel {:.3e})", (got - want).abs() / want.abs());
}

/// SMLib's own check, every test, finds nothing wrong with `b`; then, when `SMLIB_OPS_SHOTS` is
/// set, `b` is written there as `<name>.smb`.
fn shot(b: &Brep, name: &str) {
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{name}: {} failed validity tests:\n{}", report.failures, report.text);
    if let Some(dir) = std::env::var_os("SMLIB_OPS_SHOTS") {
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        b.write(&dir.join(format!("{name}.smb")), false).unwrap();
    }
}

/// The midpoints of the 12 edges of the cube [0, a]³.
fn cube_edge_midpoints(a: f64) -> Vec<[f64; 3]> {
    let h = a / 2.0;
    let mut v = Vec::new();
    for (p, q) in [(0.0, 0.0), (a, 0.0), (0.0, a), (a, a)] {
        v.push([h, p, q]);
        v.push([p, h, q]);
        v.push([p, q, h]);
    }
    v
}

/// The inputs of an operation are left as they were.
fn assert_untouched(b: &Brep, vol: f64, counts: [usize; 3]) {
    assert_close(volume(b), vol, 1e-9, "input volume");
    assert_eq!(b.counts().unwrap(), counts, "input counts");
}

#[test]
fn union_of_overlapping_boxes() {
    let a = cube(20.0);
    let b = Brep::make_box([10.0, 5.0, 5.0], [20.0, 10.0, 10.0]).unwrap();
    let u = a.boolean(&b, BooleanOp::Union).unwrap().unwrap();
    shot(&u, "union");
    // 20³ + 20·10·10 − the 10·10·10 overlap.
    assert_close(volume(&u), 9000.0, 1e-9, "union volume");
    // A's 6 faces (+x now with a hole) and B's 5 outside it; A's 12 edges, B's 8 outside and the
    // 4 where B passes through +x; A's 8 vertices and B's 8 outside.
    assert_eq!(u.counts().unwrap(), [11, 24, 16]);
    assert_eq!(u.solid_count().unwrap(), 1);
    assert_untouched(&a, 8000.0, [6, 12, 8]);
    assert_untouched(&b, 2000.0, [6, 12, 8]);
}

#[test]
fn subtract_cuts_a_slot() {
    let a = cube(20.0);
    // A 10 mm wide, 10 mm deep slot across the top, from y = −1 to 21.
    let tool = Brep::make_box([5.0, -1.0, 10.0], [10.0, 22.0, 15.0]).unwrap();
    let s = a.boolean(&tool, BooleanOp::Subtract).unwrap().unwrap();
    shot(&s, "subtract_slot");
    assert_close(volume(&s), 8000.0 - 10.0 * 20.0 * 10.0, 1e-9, "slot volume");
    // A prism over a U of 8 corners: 8 sides + 2 ends, 24 edges, 16 vertices.
    assert_eq!(s.counts().unwrap(), [10, 24, 16]);
    assert_eq!(s.solid_count().unwrap(), 1);
    assert_untouched(&a, 8000.0, [6, 12, 8]);
}

#[test]
fn intersect_keeps_the_overlap() {
    let a = cube(20.0);
    let b = Brep::make_box([10.0, 5.0, 5.0], [20.0, 10.0, 10.0]).unwrap();
    let i = a.boolean(&b, BooleanOp::Intersect).unwrap().unwrap();
    shot(&i, "intersect");
    assert_close(volume(&i), 1000.0, 1e-9, "intersection volume");
    assert_eq!(i.counts().unwrap(), [6, 12, 8]);
}

#[test]
fn empty_and_split_boolean_results() {
    let a = cube(10.0);
    let far = Brep::make_box([50.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
    assert!(a.boolean(&far, BooleanOp::Intersect).unwrap().is_none(), "disjoint intersection");
    let big = Brep::make_box([-5.0; 3], [20.0; 3]).unwrap();
    assert!(a.boolean(&big, BooleanOp::Subtract).unwrap().is_none(), "subtracting an enclosing body");
    let two = a.boolean(&far, BooleanOp::Union).unwrap().unwrap();
    shot(&two, "union_disjoint");
    assert_eq!(two.solid_count().unwrap(), 2, "a union of disjoint boxes is two solids in one body");
    assert_close(volume(&two), 2000.0, 1e-9, "disjoint union volume");
    // A body through a slot splits in two.
    let bar = cube(20.0);
    let cut = Brep::make_box([8.0, -1.0, -1.0], [4.0, 22.0, 22.0]).unwrap();
    let halves = bar.boolean(&cut, BooleanOp::Subtract).unwrap().unwrap();
    shot(&halves, "subtract_split");
    assert_eq!(halves.solid_count().unwrap(), 2);
    assert_close(volume(&halves), 8000.0 - 4.0 * 400.0, 1e-9, "split volume");
}

#[test]
fn fillet_every_edge_of_a_cube() {
    let (a, r) = (20.0, 2.0);
    let c = cube(a);
    let f = c.fillet(&cube_edge_midpoints(a), 0.1, r).unwrap();
    shot(&f, "fillet_all_edges");
    // The rounded cube is the Minkowski sum of the inner cube b = a − 2r with a ball of radius r:
    // b³ (core) + 6·b²·r (face slabs) + 12·(π r²/4)·b (quarter cylinders on the edges)
    // + 8·(π r³/6) (sphere octants at the corners) = 7804.6961… for a = 20, r = 2.
    let b = a - 2.0 * r;
    let pi = std::f64::consts::PI;
    let want = b.det_powi(3) + 6.0 * b * b * r + 3.0 * pi * r * r * b + 4.0 / 3.0 * pi * r.det_powi(3);
    let got = volume(&f);
    eprintln!("filleted cube: volume {got} (analytic {want}), counts {:?}", f.counts().unwrap());
    assert_close(got, want, 1e-6, "rounded cube volume");
    // 6 planar faces, 12 edge rounds, 8 corner patches.
    assert_eq!(f.counts().unwrap()[0], 26);
    assert_untouched(&c, 8000.0, [6, 12, 8]);
}

#[test]
fn chamfer_one_edge() {
    let c = cube(20.0);
    // The edge y = 20, z = 20, set back 3 mm along both faces: a prism of 3·3/2 × 20 goes.
    let ch = c.chamfer(&[[10.0, 20.0, 20.0]], 0.1, 3.0).unwrap();
    shot(&ch, "chamfer_one_edge");
    assert_close(volume(&ch), 8000.0 - 4.5 * 20.0, 1e-9, "chamfered volume");
    // One face more; the edge becomes two edges joined by two new ones; 2 vertices more.
    assert_eq!(ch.counts().unwrap(), [7, 15, 10]);
    assert_untouched(&c, 8000.0, [6, 12, 8]);
}

#[test]
fn shell_a_box_open_at_the_top() {
    let c = cube(20.0);
    let top = [[10.0, 10.0, 20.0]];
    let inward = c.shell(&top, 0.1, -2.0).unwrap();
    shot(&inward, "shell_inward");
    // The cavity is 16 × 16 × 18 (the floor is 2 thick, the top open).
    assert_close(volume(&inward), 8000.0 - 16.0 * 16.0 * 18.0, 1e-9, "inward shell volume");
    // Outside 5, inside 5, the rim 1.
    assert_eq!(inward.counts().unwrap()[0], 11);
    let outward = c.shell(&top, 0.1, 2.0).unwrap();
    shot(&outward, "shell_outward");
    // The outside grows to [−2, 22]² × [−2, 20] around the original box, which becomes the cavity.
    assert_close(volume(&outward), 24.0 * 24.0 * 22.0 - 8000.0, 1e-9, "outward shell volume");
    let closed = c.shell(&[], 0.1, -2.0).unwrap();
    shot(&closed, "shell_closed");
    assert_close(volume(&closed), 8000.0 - 16.0f64.det_powi(3), 1e-9, "closed hollow volume");
    assert_untouched(&c, 8000.0, [6, 12, 8]);
}

/// The top of an extruded closed spline outline, its top edge rounded r1.6 all round, moved up 10
/// and down 2 (#18575): the round follows, taken off and put back. Taking it off intersects the
/// top's plane with the spline's extrusion, a solve that needed the faces' trimmed caches, which
/// are not ported for a surface's face. Each moved body is the extrusion's section times its new
/// height, less the round's material, measured on the body before the move.
#[test]
fn offset_face_beside_a_round_all_round_a_spline_outline_moves_the_round() {
    let pts: [[f64; 2]; 10] = [
        [30.0, 0.0],
        [30.0, 14.0],
        [12.0, 22.0],
        [-12.0, 22.0],
        [-30.0, 14.0],
        [-30.0, -14.0],
        [-12.0, -22.0],
        [12.0, -22.0],
        [30.0, -14.0],
        [30.0, 0.0],
    ];
    let mut knots = vec![0.0; 4];
    knots.extend((1..7).map(|i| f64::from(i) / 7.0));
    knots.extend([1.0; 4]);
    // a closed clamped cubic, smooth where it closes (its end tangents both along +y)
    let outline = crate::sweeps::Curve::Nurbs { degree: 3, points: pts.iter().map(|&[x, y]| [x, y, 0.0, 1.0]).collect(), knots };
    let plain = Brep::extrude(&[outline], [0.0, 0.0, 1.0], 25.0, 0.0, crate::sweeps::DraftCorner::default(), true).unwrap();
    let section = volume(&plain) / 25.0;
    let rounded_rec = plain.fillet(&[[-28.0, 0.0, 25.0]], 3.0, 1.6).unwrap().to_native().unwrap();
    let rounded = Brep::from_record(&rounded_rec, true).unwrap();
    let round = volume(&plain) - volume(&rounded);
    let rounded_faces = rounded.counts().unwrap()[0];
    // the round's section (1 - pi/4) 1.6^2 along the outline, some 158 mm round
    assert!((round / ((1.0 - std::f64::consts::FRAC_PI_4) * 1.6 * 1.6) - 158.0).abs() < 10.0, "round {round}");
    std::thread::scope(|sc| {
        let h = sc.spawn(|| {
            let r2 = Brep::from_record(&rounded_rec, true).unwrap();
            let moved = r2.offset_faces(&[[0.0, 0.0, 25.0]], 0.1, -2.0).unwrap();
            shot(&moved, "offset_face_spline_round_-2");
            assert_close(volume(&moved), section * 23.0 - round, 1e-7, "moved top");
            assert_eq!(moved.counts().unwrap()[0], rounded_faces, "the same faces");
        });
        let moved = rounded.offset_faces(&[[0.0, 0.0, 25.0]], 0.1, 10.0).unwrap();
        shot(&moved, "offset_face_spline_round_10");
        assert_close(volume(&moved), section * 35.0 - round, 1e-7, "moved top");
        assert_eq!(moved.counts().unwrap()[0], rounded_faces, "the same faces");
        h.join().unwrap();
    });
}

/// Moving the top of a closed hollow out keeps the hollow (#18570): the faces moved are rebuilt
/// with the cavity's walls, which were taken for walls between two pieces of material and
/// deleted, filling the cavity in (a solid 20 × 20 × 25 block).
#[test]
fn offset_face_of_a_closed_hollow_keeps_the_hollow() {
    let c = cube(20.0);
    let hollow = c.shell(&[], 0.1, -2.0).unwrap();
    let raised = hollow.offset_faces(&[[10.0, 10.0, 20.0]], 0.1, 5.0).unwrap();
    shot(&raised, "offset_face_closed_hollow");
    assert_close(volume(&raised), 20.0 * 20.0 * 25.0 - 16.0f64.det_powi(3), 1e-9, "raised hollow volume");
    // The outside's 6 faces and the cavity's 6.
    assert_eq!(raised.counts().unwrap()[0], 12);
}

#[test]
fn fillet_takes_exactly_the_picked_edges() {
    // Round the vertical edge x = y = 20 first (r = 5): the top rim is then line, arc, line,
    // meeting tangentially.
    let c = cube(20.0);
    let round = c.fillet(&[[20.0, 20.0, 10.0]], 0.1, 5.0).unwrap();
    shot(&round, "fillet_one_edge");
    let pi = std::f64::consts::PI;
    assert_close(volume(&round), 8000.0 - (1.0 - pi / 4.0) * 25.0 * 20.0, 1e-6, "one rounded edge");
    // One point on the straight part of the rim rounds that edge only; the chain is rounded when
    // all of its edges are picked.
    let one = round.fillet(&[[7.5, 20.0, 20.0]], 0.1, 1.0).unwrap();
    shot(&one, "fillet_one_of_a_chain");
    let arc = [15.0 + 5.0 * (pi / 4.0).det_cos(), 15.0 + 5.0 * (pi / 4.0).det_sin(), 20.0];
    let all = round.fillet(&[[7.5, 20.0, 20.0], arc, [20.0, 7.5, 20.0]], 0.1, 1.0).unwrap();
    shot(&all, "fillet_chain_picked");
    assert_eq!(one.counts().unwrap()[0], round.counts().unwrap()[0] + 1, "one round on the picked edge");
    assert_eq!(all.counts().unwrap()[0], round.counts().unwrap()[0] + 3, "three rounds on the chain");
    assert!(volume(&all) < volume(&one), "the chain takes more than its one edge");
}

#[test]
fn hostile_inputs_are_errors() {
    let c = cube(20.0);
    let mid = [[10.0, 20.0, 20.0]];
    for r in [f64::NAN, f64::INFINITY, -1.0, 0.0, 1e7] {
        assert_eq!(c.fillet(&mid, 0.1, r).unwrap_err(), Error::Argument, "radius {r}");
        assert_eq!(c.chamfer(&mid, 0.1, r).unwrap_err(), Error::Argument, "distance {r}");
    }
    for t in [f64::NAN, 0.0, -1.0, f64::INFINITY] {
        assert_eq!(c.fillet(&mid, t, 1.0).unwrap_err(), Error::Argument, "tolerance {t}");
    }
    assert_eq!(c.fillet(&[[f64::NAN, 0.0, 0.0]], 0.1, 1.0).unwrap_err(), Error::Argument);
    assert_eq!(c.fillet(&[], 0.1, 1.0).unwrap_err(), Error::Argument);
    assert_eq!(c.fillet(&vec![[10.0, 20.0, 20.0]; MAX_POINTS + 1], 0.1, 1.0).unwrap_err(), Error::Argument);
    // A second point far from every edge.
    assert_eq!(c.fillet(&[mid[0], [100.0, 100.0, 100.0]], 0.1, 1.0).unwrap_err(), Error::NoMatch { point: 1 });
    assert_eq!(c.shell(&[[10.0, 10.0, 25.0]], 0.1, -1.0).unwrap_err(), Error::NoMatch { point: 0 });
    // A corner is equally near three edges, an edge equally near two faces.
    assert_eq!(c.fillet(&[[20.0, 20.0, 20.0]], 0.1, 1.0).unwrap_err(), Error::Ambiguous { point: 0 });
    assert_eq!(c.shell(&mid, 0.1, -1.0).unwrap_err(), Error::Ambiguous { point: 0 });
    for t in [0.0, f64::NAN, -1e7] {
        assert_eq!(c.shell(&[[10.0, 10.0, 20.0]], 0.1, t).unwrap_err(), Error::Argument, "thickness {t}");
    }
    // A round larger than the cube overflows its faces' far edges, convex, so it is cut as if the
    // faces went on: the r50 cylinder about y = z = -30 uses up both faces of the edge and leaves
    // the part of the cube's 20 x 20 section inside it, from (0, 10) to (10, 0), along x: 20 x
    // that area, 20 (F(40) - F(30) - 300) with F(u) = (u sqrt(2500 - u^2) + 2500 asin(u / 50)) / 2.
    let over = c.fillet(&mid, 0.1, 50.0).unwrap();
    let f = |u: f64| 0.5 * (u * (2500.0 - u * u).sqrt() + 2500.0 * (u / 50.0).det_asin());
    let want = 20.0 * (f(40.0) - f(30.0) - 300.0);
    assert!((volume(&over) - want).abs() < 1e-6 * want, "radius larger than the cube: {} vs {want}", volume(&over));
    assert_eq!(over.counts().unwrap(), [5, 9, 6], "the two ends, the two far faces and the round");
    // A chamfer past the faces runs over their far edges, cliffs: it is cut as if the faces went
    // on (the plane y + z = 10 through the setbacks 30 back from the edge y = z = 20), leaving the
    // triangle y + z <= 10 of the cube's section along x: 50 x 20.
    let past = c.chamfer(&mid, 0.1, 30.0).unwrap();
    assert!((volume(&past) - 1000.0).abs() < 1e-6 * 1000.0, "{}", volume(&past));
    // A wall with no room inside it never reaches SMLib's offset.
    let e = c.shell(&[[10.0, 10.0, 20.0]], 0.1, -15.0).unwrap_err();
    assert!(matches!(e, Error::WallLeavesNoRoom { wall: 15.0, deepest: Some(d), .. } if d <= 10.0), "{e:?}");
    assert_eq!(c.offset_faces(&[[10.0, 10.0, 20.0]], 0.1, -20.0).unwrap_err(), Error::NoRoom);
    assert_eq!(c.thicken(1.0, false).unwrap_err(), Error::Argument, "a solid is no sheet");
    assert_untouched(&c, 8000.0, [6, 12, 8]);
}

/// A cone (Ø6 to Ø1, 10 tall) with a 0.12 mm square pad on its top, turned 45°, whose corner
/// is `inset` inside the top's rim on the cone's seam, shelled 0.05 inward open at the top
/// (#18568, #22791). 0.00002 in, the join merges the corner with the rim's seam vertex, so the
/// top's outline touches itself there; 0.0001 in, the corner is its own vertex. Both shell to
/// the same hollow: the cone and the pad, (π 10 / 3)(3² + 3 · 0.5 + 0.5²) + 0.12³, less the
/// cone's inset, a frustum from z = 0.05 to the open top, its radii 3 - 0.25 · 0.05 - δ and
/// 0.5 - δ (δ = 0.05 √(1 + 0.25²), the side's slope 0.25), and the pad's, a 0.02 square column
/// from the open top to 0.05 under the pad's top. The merge moves the corner by its 0.00002
/// tolerance, a few 1e-8 of the volume.
#[test]
fn a_shell_of_a_face_whose_outline_touches_itself_builds_its_hollow() {
    let padded = |inset: f64| {
        let cone = Brep::make_cone([0.0; 3], 3.0, 0.5, 10.0).unwrap();
        let (x, h) = (0.5 - inset, 0.12 / 2f64.sqrt());
        let diamond = [[x, 0.0, 10.0], [x - h, h, 10.0], [x - 2.0 * h, 0.0, 10.0], [x - h, -h, 10.0]];
        let sides: Vec<crate::sweeps::Curve> = (0..4).map(|i| crate::sweeps::Curve::Line { start: diamond[i], end: diamond[(i + 1) % 4] }).collect();
        let pad = Brep::extrude(&sides, [0.0, 0.0, 1.0], 0.12, 0.0, crate::sweeps::DraftCorner::default(), true).unwrap();
        cone.boolean(&pad, BooleanOp::Union).unwrap().unwrap()
    };
    let top = [[0.15, -0.25, 10.0]];
    let d = 0.05 * (1.0f64 + 0.0625).sqrt();
    let (a, b, h) = (3.0 - 0.25 * 0.05 - d, 0.5 - d, 9.95);
    let want = std::f64::consts::PI * 10.0 / 3.0 * (9.0 + 1.5 + 0.25) + 0.12f64.det_powi(3)
        - std::f64::consts::PI * h / 3.0 * (a * a + a * b + b * b)
        - 0.02f64.det_powi(2) * 0.07;
    for (inset, rel) in [(2e-5, 1e-6), (1e-4, 1e-7)] {
        let hollow = padded(inset).shell(&top, 0.01, -0.05).unwrap();
        assert_eq!(hollow.solid_count().unwrap(), 1, "inset {inset}");
        assert_close(volume(&hollow), want, rel, &format!("inset {inset}"));
        shot(&hollow, &format!("shell-pad-{inset}-inside-the-rim"));
    }
}

/// Rig case shell/4711: a 60 x 40 x 10 block with an r3 through hole at (22.5, 7), 4 from the
/// front face, and a 10 x 10 notch on that edge, shelled 2 inward open at the bottom: the hole's
/// offset (r5) is tangent to the front's (y = 2), so the walls meet along a line and the offset
/// bounds no solid there. Refused as such; 1.5 (the walls apart) and 2.5 (crossing, merged)
/// build.
#[test]
fn a_shell_whose_walls_would_meet_is_refused_as_such() {
    let block = Brep::make_box([0.0; 3], [60.0, 40.0, 10.0]).unwrap();
    let pin = Brep::make_cylinder([22.5, 7.0, -5.0], 3.0, 20.0).unwrap();
    let notch = Brep::make_box([25.0, -5.0, -5.0], [10.0, 10.0, 20.0]).unwrap();
    let part = block.boolean(&pin, BooleanOp::Subtract).unwrap().unwrap().boolean(&notch, BooleanOp::Subtract).unwrap().unwrap();
    let bottom = [[50.0, 30.0, 0.0]];
    let p1 = part.try_clone().unwrap();
    let p2 = part.try_clone().unwrap();
    std::thread::scope(|sc| {
        let h1 = sc.spawn(move || shot(&p1.shell(&bottom, 0.1, -1.5).unwrap(), "shell-4711-1.5"));
        let h2 = sc.spawn(move || shot(&p2.shell(&bottom, 0.1, -2.5).unwrap(), "shell-4711-2.5"));
        assert_eq!(part.shell(&bottom, 0.1, -2.0).unwrap_err(), Error::WallsTouch);
        h1.join().unwrap();
        h2.join().unwrap();
    });
}

#[test]
fn boolean_history_through_tagged_operands() {
    // A slot across the top of the cube: the cube's 6 faces give 7 result faces (the top is cut
    // in two), the tool gives the slot's 2 walls and floor; no face is new.
    let a = cube(20.0).tagged(0).unwrap();
    let tool = Brep::make_box([5.0, -1.0, 10.0], [10.0, 22.0, 15.0]).unwrap().tagged(1).unwrap();
    let s = a.boolean(&tool, BooleanOp::Subtract).unwrap().unwrap();
    shot(&s, "subtract_slot_tagged");
    let h = s.history().unwrap();
    assert_eq!(h.faces.len(), 10);
    let mut from = [0usize; 2];
    for f in &h.faces {
        assert!(!f.origins.is_empty(), "{f:?}");
        for &(operand, _) in &f.origins {
            from[operand.min(1)] += 1;
        }
    }
    assert_eq!(from, [7, 3], "{h:?}");
    // The 8 edges where the slot's walls and floor meet the top, front and back are new.
    assert_eq!(h.edges.iter().filter(|e| e.origins.is_empty()).count(), 8, "{h:?}");
}

/// `blend` gives each picked edge its own size: two parallel top edges of a 20 mm cube rounded at
/// 2 and 3 lose (1 - pi/4) r^2 L each, chamfered r^2 L / 2 each; a chord of 2 sqrt 2 on a right
/// angle is the round of radius 2.
#[test]
fn blends_take_a_size_per_edge() {
    let c = cube(20.0);
    let tops = [[10.0, 20.0, 20.0], [10.0, 0.0, 20.0]];
    let q = 1.0 - std::f64::consts::FRAC_PI_4;
    let r = c.blend(Blend::Round, &tops, &[2.0, 3.0], 0.1).unwrap();
    shot(&r, "blend-round-2-3");
    assert_close(volume(&r), 8000.0 - q * 13.0 * 20.0, 1e-6, "rounds 2 and 3");
    let ch = c.blend(Blend::Chamfer, &tops, &[2.0, 3.0], 0.1).unwrap();
    shot(&ch, "blend-chamfer-2-3");
    assert_close(volume(&ch), 8000.0 - 0.5 * 13.0 * 20.0, 1e-6, "chamfers 2 and 3");
    let chord = c.blend(Blend::Chord, &tops[..1], &[2.0 * 2f64.sqrt()], 0.1).unwrap();
    assert_close(volume(&chord), 8000.0 - q * 4.0 * 20.0, 2e-6, "chord");
    assert!(c.blend(Blend::Round, &tops, &[2.0], 0.1).is_err());
}

/// A chain of one edge takes the whole law along that edge: the round of [`Brep::fillet_variable`],
/// from either end. Edges that are not one chain (two of the cube's parallel top edges) are refused.
#[test]
fn a_variable_round_along_a_chain_of_one_edge_is_the_edge_round() {
    let c = cube(20.0);
    let knots = [0.0, 0.0, 1.0, 1.0];
    for start in [[0.0, 20.0, 20.0], [20.0, 20.0, 20.0]] {
        let one = c.fillet_variable([10.0, 20.0, 20.0], 0.1, start, 1, &knots, &[3.0, 1.0]).unwrap();
        let chain = c.fillet_variable_chain(&[[10.0, 20.0, 20.0]], 0.1, start, 1, &knots, &[3.0, 1.0]).unwrap();
        assert_close(volume(&chain), volume(&one), 1e-9, "a chain of one edge");
        // At 0.5 mm inward from both faces, R3 removes the point and R1
        // retains it: (R - 0.5) sqrt(2) exceeds R only for R > 1.707.
        // Sample well away from the ends; the law still clearly separates them.
        for x in [2.0, 18.0] {
            let expected = if (x - start[0]).abs() < 10.0 { crate::PointClass::Outside } else { crate::PointClass::Inside };
            let point = [x, 19.5, 19.5];
            assert_eq!(one.classify_point(point).unwrap(), expected);
            assert_eq!(chain.classify_point(point).unwrap(), expected);
        }
    }
    let apart = c.fillet_variable_chain(&[[10.0, 20.0, 20.0], [10.0, 0.0, 20.0]], 0.1, [0.0, 20.0, 20.0], 1, &knots, &[3.0, 1.0]);
    assert!(matches!(apart, Err(Error::Unported(_))), "{:?}", apart.err());
}

/// A variable round is the union of its balls: in each plane square to the edge, the corner cut off
/// by rays from it, each meeting the union first at the least entry over the balls, integrated
/// along the edge (a linear law's balls envelop a cone). The balls' great circles, (1 - pi/4) r²
/// per unit length, take more: 18.5988 for 3 -> 1, 39.0796 for 4, 1, 4 and 22.8945 for 4 -> 0.
/// On the 20 cube's edge y = z = 20, 3 -> 1 takes 18.5377834 whichever end is the start.
#[test]
fn a_variable_round_follows_its_law() {
    let knots = [0.0, 0.0, 1.0, 1.0];
    std::thread::scope(|sc| {
        let h_lin = sc.spawn(|| {
            let c = cube(20.0);
            let r = c.fillet_variable([10.0, 20.0, 20.0], 0.1, [0.0, 20.0, 20.0], 1, &knots, &[3.0, 1.0]).unwrap();
            shot(&r, "variable-3-1");
            let vr = volume(&r);
            assert_close(vr, 8000.0 - 18.5377834, 1e-5, "linear law");
            assert!(c.fillet_variable([10.0, 20.0, 20.0], 0.1, [0.0, 20.0, 20.0], 1, &[0.0, 0.5, 1.0, 1.0], &[3.0, 1.0]).is_err());
            assert!(matches!(c.fillet_variable([90.0, 90.0, 90.0], 0.1, [0.0; 3], 1, &knots, &[3.0, 1.0]), Err(Error::NoMatch { .. })));
            vr
        });
        let h_back = sc.spawn(|| {
            let c = cube(20.0);
            let back = c.fillet_variable([10.0, 20.0, 20.0], 0.1, [20.0, 20.0, 20.0], 1, &knots, &[1.0, 3.0]).unwrap();
            volume(&back)
        });
        let h_quad = sc.spawn(|| {
            let c = cube(20.0);
            // A quadratic law with control radii 4, 1, 4, r(t) = 4(1 − t)² + 2t(1 − t) + 4t²: 39.019820.
            let quad = c.fillet_variable([10.0, 20.0, 20.0], 0.1, [0.0, 20.0, 20.0], 2, &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0], &[4.0, 1.0, 4.0]).unwrap();
            shot(&quad, "variable-quadratic");
            assert_close(volume(&quad), 8000.0 - 39.019820, 1e-5, "quadratic law");
        });
        let h_zero = sc.spawn(|| {
            let c = cube(20.0);
            // Down to zero at the far end: the round closes to the edge's end point, 22.594877.
            let zero = c.fillet_variable([10.0, 20.0, 20.0], 0.1, [0.0, 20.0, 20.0], 1, &knots, &[4.0, 0.0]).unwrap();
            shot(&zero, "variable-to-zero");
            assert_close(volume(&zero), 8000.0 - 22.594877, 1e-5, "down to zero");
            // A law down to zero inside the edge would pinch the round to a point: refused.
            let pinch = c.fillet_variable([10.0, 20.0, 20.0], 0.1, [0.0, 20.0, 20.0], 1, &[0.0, 0.0, 0.5, 1.0, 1.0], &[4.0, 0.0, 4.0]);
            assert!(pinch.is_err(), "a law pinching to zero inside the edge");
        });
        let c = cube(20.0);
        let smooth_knots = [0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0];
        let smooth =
            c.fillet_variable([10.0, 20.0, 20.0], 0.1, [0.0, 20.0, 20.0], 3, &smooth_knots, &[4.0, 10.0 / 3.0, 2.0, 2.0, 2.0, 10.0 / 3.0, 4.0]);
        shot(&smooth.unwrap(), "variable-smooth-4-2-4");
        let vr = h_lin.join().unwrap();
        let vb = h_back.join().unwrap();
        assert_close(vb, vr, 1e-7, "reversed");
        h_quad.join().unwrap();
        h_zero.join().unwrap();
    });
}

/// A law with a corner (4 → 2 → 4, straight on both halves) on the 20 cube's edge y = z = 20: the
/// union of the balls, with the corner ball's sphere between the halves' touch circles, takes
/// 39.542073 (the halves' great circles would take 40.0590).
#[test]
fn a_variable_round_with_a_corner_in_its_law_is_its_balls_union() {
    let c = cube(20.0);
    let corner = c.fillet_variable([10.0, 20.0, 20.0], 0.1, [0.0, 20.0, 20.0], 1, &[0.0, 0.0, 0.5, 1.0, 1.0], &[4.0, 2.0, 4.0]).unwrap();
    shot(&corner, "variable-corner-4-2-4");
    assert_close(volume(&corner), 8000.0 - 39.542073, 1e-5, "corner law");
}

/// Unequal chamfers of a cube's top edge y = 20: 5 back along the face facing `first` most and 2
/// along the other take away a triangle 5 × 2 / 2 along the 20 mm edge, either way round; 5 at
/// 30° to the first face is 5 and 5 tan 30°.
#[test]
fn chamfers_with_two_setbacks() {
    let c = cube(20.0);
    let top = [[10.0, 20.0, 20.0]];
    let up = c.chamfer_sides(&top, 0.1, 5.0, ChamferSecond::Distance(2.0), [0.0, 0.0, 1.0]).unwrap();
    shot(&up, "chamfer-5-2");
    assert_close(volume(&up), 8000.0 - 5.0 * 20.0, 1e-9, "5 and 2");
    let flipped = c.chamfer_sides(&top, 0.1, 5.0, ChamferSecond::Distance(2.0), [0.0, 0.0, -1.0]).unwrap();
    assert_close(volume(&flipped), volume(&up), 1e-9, "flipped");
    // Which face took the 5: the removed prism's centroid lies a third of each setback in from
    // the edge, so the result's centroid moves away from it.
    let centroid = |b: &Brep| b.mass_properties(ACC).unwrap().centroid;
    let left = |dy: f64, dz: f64| [10.0, (8000.0 * 10.0 - 100.0 * (20.0 - dy / 3.0)) / 7900.0, (8000.0 * 10.0 - 100.0 * (20.0 - dz / 3.0)) / 7900.0];
    for (b, want, what) in [(&up, left(5.0, 2.0), "5 along the top"), (&flipped, left(2.0, 5.0), "5 down the side")] {
        let got = centroid(b);
        assert!((0..3).all(|i| (got[i] - want[i]).abs() < 1e-6), "{what}: centroid {got:?}, want {want:?}");
    }
    let angle = c.chamfer_sides(&top, 0.1, 5.0, ChamferSecond::Angle(30f64.to_radians()), [0.0, 0.0, 1.0]).unwrap();
    shot(&angle, "chamfer-5-at-30");
    assert_close(volume(&angle), 8000.0 - 5.0 * 5.0 * 30f64.to_radians().det_tan() / 2.0 * 20.0, 1e-9, "5 at 30 degrees");
    assert_eq!(c.chamfer_sides(&top, 0.1, 5.0, ChamferSecond::Angle(4.0), [0.0, 0.0, 1.0]).unwrap_err(), Error::Argument);
    assert_eq!(c.chamfer_sides(&top, 0.1, 5.0, ChamferSecond::Distance(2.0), [0.0; 3]).unwrap_err(), Error::Argument);
    assert_eq!(c.chamfer_sides(&top, 0.1, 5.0, ChamferSecond::Distance(-2.0), [0.0, 0.0, 1.0]).unwrap_err(), Error::Argument);
}

/// A hollow cylinder (Ø3 × 4, walls 0.18) with a Ø0.36 notch centred on its rim, whose wall
/// touches the void's along a line, keeps its void through an unequal chamfer of the rim
/// (#18851): the stitch joins the void's walls to the rest at the line's two end vertices
/// only, and the closed shell's split gave both sides of them to the material, which no
/// record allows. The chamfered body's record has the regions and shells the notched one's
/// has (the void with the outside, through the line).
#[test]
fn chamfer_of_a_hollow_whose_notch_touches_the_void_keeps_the_void() {
    let hollow = Brep::make_cylinder([0.0; 3], 1.5, 4.0).unwrap().shell(&[], 0.01, -0.18).unwrap();
    let notch = Brep::make_cylinder([1.4892009792507173, 0.1796675913978502, 2.5], 0.18, 1.5).unwrap();
    let before = hollow.boolean(&notch, BooleanOp::Subtract).unwrap().unwrap();
    let rim = [[0.0, -1.5, 4.0], [1.3104968617406312, 0.1581074804301082, 4.0]];
    let touching = before.chamfer_sides(&rim, 0.01, 0.3, ChamferSecond::Distance(0.15), [0.0, 0.0, 1.0]).unwrap();
    shot(&touching, "chamfer_hollow_notch_touching_void");
    let record = touching.to_native().unwrap();
    solidcore_ops::record_check::validate(&record).unwrap();
    let record_before = before.to_native().unwrap();
    assert_eq!((record.regions.len(), record.shells.len()), (record_before.regions.len(), record_before.shells.len()));
    // The notched body: the hollow less the notch's lens (Ø0.36 about a point on the Ø3 rim)
    // over its 1.5 mm.
    let (big, small, d) = (1.5f64, 0.18f64, 1.5f64);
    let kite = ((-d + small + big) * (d + small - big) * (d - small + big) * (d + small + big)).sqrt() / 2.0;
    let lens = small * small * ((d * d + small * small - big * big) / (2.0 * d * small)).det_acos()
        + big * big * ((d * d + big * big - small * small) / (2.0 * d * big)).det_acos()
        - kite;
    let solid = std::f64::consts::PI * (big * big * 4.0 - 1.32 * 1.32 * 3.64);
    assert_close(volume(&before), solid - 1.5 * lens, 1e-9, "notched hollow");
    // The chamfer takes a 0.3 × 0.15 triangle round the rim: round a plain Ø3 rim that is
    // 2π · 1.4 · 0.0225 (its centroid a third of 0.3 in); the notch swaps 0.36 mm of the rim
    // for its own longer arc, within a few percent of that.
    let ring = 2.0 * std::f64::consts::PI * 1.4 * 0.3 * 0.15 / 2.0;
    let taken = volume(&before) - volume(&touching);
    assert!((taken - ring).abs() < 0.05 * ring, "the chamfer took {taken}, a plain rim's {ring}");
}

#[test]
fn imprint_cuts_faces_where_a_tool_meets_them() {
    // A box half sunk into the cube cuts the four side faces it crosses and the top it lies in.
    let cube = cube(20.0);
    let tool = Brep::make_box([5.0, -1.0, 10.0], [10.0, 22.0, 15.0]).unwrap();
    let cut = cube.imprint(&tool).unwrap().unwrap();
    assert!(cut.counts().unwrap()[0] > 6);
    assert!((cut.volume(1e-7).unwrap() - 8000.0).abs() < 1e-6);
    assert_eq!(cube.counts().unwrap()[0], 6);
    // A tool that misses cuts nothing.
    let far = Brep::make_box([50.0, 0.0, 0.0], [10.0, 10.0, 10.0]).unwrap();
    assert!(cube.imprint(&far).unwrap().is_none());
}

#[test]
fn draft_tilts_a_side_about_its_line_on_the_neutral_plane() {
    let c = cube(20.0);
    let deg = std::f64::consts::PI / 180.0;
    let wedge = 0.5 * 20.0 * 20.0 * (5.0 * deg).det_tan() * 20.0;
    let side = [[20.0, 10.0, 10.0]];
    let up = [0.0, 0.0, 1.0];
    let leaned = c.draft(&side, 0.1, [0.0; 3], up, up, 5.0 * deg).unwrap();
    assert!((leaned.volume(ACC).unwrap() - (8000.0 - wedge)).abs() < 1e-6);
    let out = c.draft(&side, 0.1, [0.0; 3], up, up, -5.0 * deg).unwrap();
    assert!((out.volume(ACC).unwrap() - (8000.0 + wedge)).abs() < 1e-6);
    // The top is square to the pull: no side to lean.
    let across = Error::Refused(solidcore_ops::Error::Unsupported("a drafted plane is square to the pull: a top or floor has no side to lean"));
    assert_eq!(c.draft(&[[10.0, 10.0, 20.0]], 0.1, [0.0; 3], up, up, 5.0 * deg).unwrap_err(), across);
    assert_eq!(c.draft(&side, 0.1, [0.0; 3], up, up, 0.0).unwrap_err(), Error::Argument);
    assert_eq!(c.draft(&[], 0.1, [0.0; 3], up, up, 5.0 * deg).unwrap_err(), Error::Argument);
    assert_untouched(&c, 8000.0, [6, 12, 8]);
}

/// Draft adds its angle to a side that already leans, as it does to a cone. The +x side of
/// the 20 cube drafted 5° about z = 0 is x = 20 - z tan 5°. Drafted 3° more about z = 0 it
/// is x = 20 - z tan 8°, the 8° draft in one step: 8000 - 4000 tan 8°. Drafted 3° more
/// about z = 5 it turns about its line there, x = 20 - 5 tan 5° - (z - 5) tan 8°, whose
/// mean over z in [0, 20] is 20 - 5 tan 5° - 5 tan 8°: 8000 - 2000 tan 5° - 2000 tan 8°.
/// Drafted -5° it stands upright again: the cube. Each is still a box's 6 faces.
#[test]
fn draft_adds_its_angle_to_a_side_that_already_leans() {
    let c = cube(20.0);
    let deg = std::f64::consts::PI / 180.0;
    let (t5, t8) = ((5.0 * deg).det_tan(), (8.0 * deg).det_tan());
    let up = [0.0, 0.0, 1.0];
    let leaned = c.draft(&[[20.0, 10.0, 10.0]], 0.1, [0.0; 3], up, up, 5.0 * deg).unwrap();
    let side = [[20.0 - 10.0 * t5, 10.0, 10.0]];

    let more = leaned.draft(&side, 0.1, [0.0; 3], up, up, 3.0 * deg).unwrap();
    assert!((more.volume(ACC).unwrap() - (8000.0 - 4000.0 * t8)).abs() < 1e-6);
    let at_once = c.draft(&[[20.0, 10.0, 10.0]], 0.1, [0.0; 3], up, up, 8.0 * deg).unwrap();
    assert!((more.volume(ACC).unwrap() - at_once.volume(ACC).unwrap()).abs() < 1e-6);
    assert_eq!(more.counts().unwrap(), at_once.counts().unwrap());

    let higher = leaned.draft(&side, 0.1, [0.0, 0.0, 5.0], up, up, 3.0 * deg).unwrap();
    assert!((higher.volume(ACC).unwrap() - (8000.0 - 2000.0 * t5 - 2000.0 * t8)).abs() < 1e-6);
    assert_eq!(higher.counts().unwrap(), at_once.counts().unwrap());

    let upright = leaned.draft(&side, 0.1, [0.0; 3], up, up, -5.0 * deg).unwrap();
    assert!((upright.volume(ACC).unwrap() - 8000.0).abs() < 1e-6);

    // 86° more would lean the 5° side past square to the pull: refused naming the largest
    // draft that keeps it below, just under 85°.
    let Err(Error::Refused(solidcore_ops::Error::OffsetRefused { why: solidcore_ops::OffsetRefusal::DraftLeansPastSquare { largest }, .. })) =
        leaned.draft(&side, 0.1, [0.0; 3], up, up, 86.0 * deg)
    else {
        panic!("a 5° side drafted 86° more is past square")
    };
    assert!(largest < 85.0 * deg && 85.0 * deg - largest < 1e-12, "{largest}");
}

/// The part from #29743: the profile (y, z) (0, 0), (30, 0), (45, 20), (0, 20) extruded 40
/// along x, its slanted wall y = 30 + 0.75 z leaning atan 0.75 = 36.87° against the pull -z.
/// Drafted 45° - atan 0.75 about z = 0.4, the angle adds to that lean, so the wall ends at 45°
/// through its line on z = 0.4 (y = 30.3): y = 29.9 at the bottom, 49.9 at the top, and the
/// part is 40 × 20 × (29.9 + 49.9) / 2 = 31920.
#[test]
fn draft_turns_the_slanted_wall_of_29743_to_45_degrees() {
    let profile: Vec<crate::sweeps::Curve> = {
        let pts = [[-20.0, 0.0, 0.0], [-20.0, 30.0, 0.0], [-20.0, 45.0, 20.0], [-20.0, 0.0, 20.0]];
        (0..4).map(|i| crate::sweeps::Curve::Line { start: pts[i], end: pts[(i + 1) % 4] }).collect()
    };
    let part = Brep::extrude(&profile, [1.0, 0.0, 0.0], 40.0, 0.0, crate::sweeps::DraftCorner::default(), true).unwrap();
    assert!((part.volume(ACC).unwrap() - 40.0 * 20.0 * (30.0 + 45.0) / 2.0).abs() < 1e-6);
    let angle = std::f64::consts::FRAC_PI_4 - 0.75f64.det_atan();
    let drafted = part.draft(&[[0.0, 37.5, 10.0]], 0.1, [0.0, 0.0, 0.4], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0], angle).unwrap();
    assert!((drafted.volume(ACC).unwrap() - 31920.0).abs() < 1e-6);
    assert_eq!(drafted.counts().unwrap(), part.counts().unwrap());
}

/// Draft and Offset Faces of a face given by its index give the body its point pick gives: the
/// +x side leaned in 5° at the top, the top moved up 3 (8000 + 20 × 20 × 3). An index past the
/// last face is an argument error.
#[test]
fn face_index_drafts_and_offsets_match_point_picks() {
    use crate::PointClass::{Inside, Outside};
    let c = cube(20.0);
    let deg = std::f64::consts::PI / 180.0;
    let up = [0.0, 0.0, 1.0];
    let inside = c.face_points().unwrap();
    let far = |axis: usize| inside.iter().position(|p| (p[axis] - 20.0).abs() < 1e-9).expect("a face at 20");
    let (side, top) = (far(0), far(2));

    let by_pt = c.draft(&[[20.0, 10.0, 10.0]], 0.1, [0.0; 3], up, up, 5.0 * deg).unwrap();
    let by_idx = c.draft_faces(&[side], [0.0; 3], up, up, 5.0 * deg).unwrap();
    assert_close(volume(&by_idx), volume(&by_pt), 1e-9, "draft_faces");
    assert_eq!(by_idx.counts().unwrap(), by_pt.counts().unwrap());
    assert_eq!(by_idx.classify_point([19.5, 10.0, 19.5]).unwrap(), Outside);
    assert_eq!(by_idx.classify_point([0.5, 10.0, 19.5]).unwrap(), Inside);

    let by_pt = c.offset_faces(&[[10.0, 10.0, 20.0]], 0.1, 3.0).unwrap();
    let (by_idx, extended_rounds) = c.offset_faces_by_index(&[top], 3.0).unwrap();
    assert!(extended_rounds.is_empty(), "a cube has no round");
    assert_close(volume(&by_pt), 9200.0, 1e-9, "offset_faces");
    assert_close(volume(&by_idx), 9200.0, 1e-9, "offset_faces_by_index");
    assert_eq!(by_idx.classify_point([10.0, 10.0, 22.5]).unwrap(), Inside);

    assert_eq!(c.draft_faces(&[6], [0.0; 3], up, up, 5.0 * deg).unwrap_err(), Error::Argument);
    assert_eq!(c.offset_faces_by_index(&[6], 3.0).unwrap_err(), Error::Argument);
    assert_untouched(&c, 8000.0, [6, 12, 8]);
}

/// The corner of r5 rounds at (60, 40, 20) on a 60 x 40 x 20 box, set back 8 and left open: the
/// box's six faces and the three rounds (9 faces, 27 edges, 19 vertices), a sheet SMLib's check
/// passes, and one hole of nine edges, chained end to start, each bounding a different face than
/// the patch's neighbours across it. The marked corner is the blend corner's Setback
/// (tangency-labs/solidcore#2988), whose sections and face curves are one edge each; the N x N
/// patch it replaced split each in two (12 edges, 30 and 22).
#[test]
fn a_setback_corner_left_open_returns_its_hole() {
    let b = Brep::make_box([0.0; 3], [60.0, 40.0, 20.0]).unwrap();
    let edges = [[30.0, 40.0, 20.0], [60.0, 20.0, 20.0], [60.0, 40.0, 10.0]];
    let (open, holes) = b.blend_setback_open(Blend::Round, &edges, &[5.0; 3], &[[60.0, 40.0, 20.0]], &[8.0], 0.1).unwrap();
    shot(&open, "setback_open");
    assert_eq!(open.counts().unwrap(), [9, 27, 19]);
    assert!(!open.is_manifold_solid().unwrap());
    let [hole] = holes.as_slice() else { panic!("one corner: {holes:?}") };
    assert_eq!(hole.edges.len(), 9);
    let arrays = open.arrays().unwrap();
    let ends = &arrays.ints[&crate::flat::EDGE_VERTICES];
    let end = |h: &HoleEdge, last: bool| ends[2 * h.edge + usize::from(h.forward == last)];
    for (k, h) in hole.edges.iter().enumerate() {
        let next = &hole.edges[(k + 1) % 9];
        assert_eq!(end(h, true), end(next, false), "edge {k} ends where the next starts");
        assert!(h.face < 9);
    }
    // A corner where an edge is not rounded builds no setback, and the refusal names it.
    let refused = b.blend_setback_open(Blend::Round, &edges[..2], &[5.0; 2], &[[60.0, 40.0, 20.0]], &[8.0], 0.1);
    assert!(matches!(refused, Err(Error::CornerRefused { corner: 0 })), "{refused:?}");
    let refused = b.blend_setback(Blend::Round, &edges[..2], &[5.0; 2], &[[60.0, 40.0, 20.0]], &[8.0], 0.1);
    assert!(matches!(refused, Err(Error::CornerRefused { corner: 0 })), "{refused:?}");
}

#[test]
fn edge_index_blends_match_point_picks_and_reject_bad_indices() {
    let c = cube(20.0);
    let edge_mid = [10.0, 20.0, 20.0];
    let (by_pt, d_pt) = c.blend_dropping(Blend::Round, Turn::Mitre, &[edge_mid], &[2.0], 0.1).unwrap();
    let edge_idx = (0..12)
        .find(|&i| {
            let Ok((b, _)) = c.blend_dropping_edges(Blend::Round, Turn::Mitre, &[i], &[2.0]) else { return false };
            (volume(&b) - volume(&by_pt)).abs() < 1e-6 && b.classify_point([10.0, 19.5, 19.5]).ok() == Some(crate::PointClass::Outside)
        })
        .expect("an edge matching the top-front round");
    let (by_idx, d_idx) = c.blend_dropping_edges(Blend::Round, Turn::Mitre, &[edge_idx], &[2.0]).unwrap();
    assert_eq!(d_pt, d_idx);
    assert_close(volume(&by_idx), volume(&by_pt), 1e-9, "blend_dropping_edges");

    // Repeated index takes first size and propagates dropped flags per input slot.
    let (dup, d_dup) = c.blend_dropping_edges(Blend::Round, Turn::Mitre, &[edge_idx, edge_idx], &[2.0, 3.0]).unwrap();
    assert_eq!(d_dup.len(), 2);
    assert_close(volume(&dup), volume(&by_pt), 1e-9, "duplicate index takes first size");

    let knots = [0.0, 0.0, 1.0, 1.0];
    let var_pt = c.fillet_variable(edge_mid, 0.1, [0.0, 20.0, 20.0], 1, &knots, &[3.0, 1.0]).unwrap();
    let var_idx = c.fillet_variable_edge(edge_idx, [0.0, 20.0, 20.0], 1, &knots, &[3.0, 1.0]).unwrap();
    assert_close(volume(&var_idx), volume(&var_pt), 1e-9, "fillet_variable_edge");
    let chain_idx = c.fillet_variable_chain_edges(&[edge_idx], [0.0, 20.0, 20.0], 1, &knots, &[3.0, 1.0]).unwrap();
    assert_close(volume(&chain_idx), volume(&var_pt), 1e-9, "fillet_variable_chain_edges");

    let sides_pt = c.chamfer_sides(&[edge_mid], 0.1, 5.0, ChamferSecond::Distance(2.0), [0.0, 0.0, 1.0]).unwrap();
    let sides_idx = c.chamfer_sides_edges(&[edge_idx], 5.0, ChamferSecond::Distance(2.0), [0.0, 0.0, 1.0]).unwrap();
    assert_close(volume(&sides_idx), volume(&sides_pt), 1e-9, "chamfer_sides_edges");

    assert_eq!(c.blend_dropping_edges(Blend::Round, Turn::Mitre, &[], &[]).err(), Some(Error::Argument));
    assert_eq!(c.blend_dropping_edges(Blend::Round, Turn::Mitre, &[999], &[2.0]).err(), Some(Error::Argument));
    assert_eq!(c.chamfer_sides_edges(&[], 1.0, ChamferSecond::Distance(1.0), [0.0, 0.0, 1.0]).err(), Some(Error::Argument));
    assert_eq!(c.chamfer_sides_edges(&[999], 1.0, ChamferSecond::Distance(1.0), [0.0, 0.0, 1.0]).err(), Some(Error::Argument));
    assert_eq!(c.fillet_variable_edge(999, [0.0; 3], 1, &knots, &[3.0, 1.0]).err(), Some(Error::Argument));
    assert_eq!(c.fillet_variable_chain_edges(&[999], [0.0; 3], 1, &knots, &[3.0, 1.0]).err(), Some(Error::Argument));
}

/// #29854: a box taken out of a 10 m sphere, its near face 2e-5 short of the sphere's axis,
/// survives the record a design keeps. The meridian ends on the sphere's pole and the circle
/// starts 2e-5 beside it, half a turn round: the loop was written clockwise, and the body read
/// back failed "Test #3 Loop Orientation". The volume is three quarters of the sphere less half
/// the slab of thickness 2e-5.
#[test]
fn a_box_cut_beside_a_spheres_poles_survives_its_record() {
    let (r, h) = (10_000.0, 2e-5);
    let l = 2.0 * r;
    let sphere = Brep::make_sphere([0.0; 3], r).unwrap();
    let tool = Brep::make_box([0.0, -h, -l], [l, l + h, 2.0 * l]).unwrap();
    let cut = sphere.boolean(&tool, BooleanOp::Subtract).unwrap().unwrap();
    let pi = std::f64::consts::PI;
    let want = pi * r * r * r - pi / 2.0 * (r * r * h - h * h * h / 3.0);
    let record = cut.to_native().unwrap();
    for trusted in [true, false] {
        let back = Brep::from_record(&record, trusted).unwrap();
        let report = back.check(CheckLevel::All).unwrap();
        assert_eq!(report.failures, 0, "trusted {trusted}: {}", report.text);
        assert_close(volume(&back), want, 1e-10, "volume read back");
        assert_eq!(back.counts().unwrap(), cut.counts().unwrap());
    }
}

/// #29854, the box turned a quarter and 2e-5 past the axis, as the app builds it (an extruded
/// outline, both bodies kept as records): the slit of the seam left beside each pole is written
/// with its two uses on the two sides of the seam. This built before the junctions beside a
/// pole were read as free, and must go on building.
#[test]
fn a_slit_beside_a_spheres_pole_survives_its_record() {
    let (r, h) = (10_000.0, 2e-5);
    let l = 2.0 * r;
    let kept = |b: Brep| Brep::from_record(&b.to_native().unwrap(), true).unwrap();
    let corners = [[h, 0.0, -l], [l, 0.0, -l], [l, l, -l], [h, l, -l]];
    let sides: Vec<_> = (0..4).map(|i| crate::sweeps::Curve::Line { start: corners[i], end: corners[(i + 1) % 4] }).collect();
    let tool = Brep::extrude(&sides, [0.0, 0.0, 1.0], 2.0 * l, 0.0, crate::sweeps::DraftCorner::default(), true).unwrap();
    let sphere = kept(Brep::make_sphere([0.0; 3], r).unwrap());
    let cut = sphere.boolean(&kept(tool), BooleanOp::Subtract).unwrap().unwrap();
    let back = kept(cut);
    let report = back.check(CheckLevel::All).unwrap();
    assert_eq!(report.failures, 0, "{}", report.text);
    let pi = std::f64::consts::PI;
    let want = pi * r * r * r + pi / 2.0 * (r * r * h - h * h * h / 3.0);
    assert_close(volume(&back), want, 1e-10, "volume read back");
}

/// Two closed 5 x 10 x 6 cavities in a 30 x 20 x 20 block that share the edge along y at
/// x = 10, z = 8: the material keeps one boundary round both, and the record gives each cavity
/// its own shell and void, with its own copy of the edge. 12000 - 2 * 300 = 11400. A boolean on
/// the reloaded body takes the copies shared again, and a 3 mm cube cut clear of the cavities
/// leaves 11400 - 27.
#[test]
fn cavities_sharing_an_edge_are_cut_saved_and_cut_again() {
    let block = Brep::make_box([0.0; 3], [30.0, 20.0, 20.0]).unwrap();
    let first = Brep::make_box([5.0, 5.0, 2.0], [5.0, 10.0, 6.0]).unwrap();
    let second = Brep::make_box([10.0, 5.0, 8.0], [5.0, 10.0, 6.0]).unwrap();
    let one = block.boolean(&first, BooleanOp::Subtract).unwrap().unwrap();
    let two = one.boolean(&second, BooleanOp::Subtract).unwrap().unwrap();
    shot(&two, "cavities_sharing_an_edge");
    assert_close(volume(&two), 11_400.0, 1e-9, "two cavities");

    let record = two.to_native().unwrap();
    assert_eq!((record.regions.len(), record.shells.len(), record.faces.len()), (4, 3, 18));
    assert_eq!(record.regions.iter().filter(|r| r.void).count(), 2);
    assert_close(volume(&Brep::from_record(&record, true).unwrap()), 11_400.0, 1e-9, "reloaded");

    let shared = Brep::from_record_touching(&record, true).unwrap().expect("the cavities' edge copies are shared again");
    assert_close(volume(&shared), 11_400.0, 1e-9, "shared");
    let clear = Brep::make_box([22.0, 5.0, 2.0], [3.0; 3]).unwrap();
    let three = shared.boolean(&clear, BooleanOp::Subtract).unwrap().unwrap();
    assert_close(volume(&three), 11_373.0, 1e-9, "a third cavity");
    let record = three.to_native().unwrap();
    assert_eq!((record.regions.len(), record.shells.len(), record.faces.len()), (5, 4, 24));
}

/// tangency-labs/solidcraft#40674: a cylinder of radius 5 and height 20 in two halves through
/// its axis, the half without the seam slid `d` along the cut and the half with the seam joined
/// into it, each handed over through its record as the app hands SMLib a body. The wall that
/// takes the seam in was itself made by a merge, so its seam edge lay between two faces until
/// then and was not looked at again: it stayed `d` beside the merged wall's seam, and the join
/// was refused by the seam test (#36) from 2e-9 to 5e-7. It is the whole cylinder: two caps
/// and one wall, `pi 25 20`.
#[test]
fn split_halves_of_a_cylinder_a_hair_along_the_cut_join_into_one_cylinder() {
    let tau = std::f64::consts::TAU;
    // the seam at 0.6131 rad, on the side x > 0, as Cylinder makes it
    let circle = crate::sweeps::Curve::Arc {
        center: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        reference: [1.0, 0.0, 0.0],
        radius: 5.0,
        start: 0.6131,
        end: 0.6131 + tau,
    };
    let rod = Brep::extrude(&[circle], [0.0, 0.0, 1.0], 20.0, 0.0, crate::sweeps::DraftCorner::default(), true).unwrap();
    let handed_over = |b: &Brep| Brep::from_record(&b.to_native().unwrap(), true).unwrap();
    let half = |x: f64| rod.boolean(&Brep::make_box([x, -10.0, -5.0], [10.0, 20.0, 30.0]).unwrap(), BooleanOp::Intersect).unwrap().unwrap();
    let (seamless, with_seam) = (handed_over(&half(-10.0)), handed_over(&half(0.0)));
    for d in [0.0, 2e-9, 1e-8, 1e-7, 5e-7] {
        let slide = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, d, 0.0, 1.0]];
        let slid = handed_over(&seamless.transformed(&slide).unwrap());
        let joined = slid.boolean_tagged(&with_seam, BooleanOp::Union).unwrap_or_else(|e| panic!("{d:e}: {e}")).unwrap();
        let kept = handed_over(&joined);
        let report = kept.check(CheckLevel::All).unwrap();
        assert!(report.is_valid(), "{d:e}: {}", report.text);
        assert_eq!(kept.counts().unwrap(), [3, 5, 4], "{d:e}");
        assert_close(volume(&kept), std::f64::consts::PI * 25.0 * 20.0, 1e-9, "the cylinder");
    }
}
