//! The SolidCraft fork's tangency-labs/smlib@eb883ad (WR-703, #2273): a boss or a hole inside a
//! round's band stays, the round trimmed round it in place; the cases are the fork's ddbb782.
//!
//! The 40 x 30 x 20 block's top front edge (y = 0, z = 20) is rounded; the feature, a cylinder of
//! radius 2 about the upright x = 20, y = 4, stands 2 to 6 in from the front on the top. A round
//! of radius r takes the band y < r off the top and z > 20 - r off the front, so at r 8 the
//! footprint lies inside the band, at r 1.9 the band stops short of it. Mirrored in z = 10 the
//! boss hangs under the block and the bottom front edge is rounded.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test helpers
use solidcore::math::det;

#[path = "support/volume_leak.rs"]
mod volume_leak;

use solidcore::blend::definition_check::surface_kind_name;
use solidcore::blend::fillet_executive::api::fillet_edges;
use solidcore::boolean::api_brep::{boolean_difference, boolean_union};
use solidcore::geom::attribute::{AttributeStore, ObjectKey};
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::kernel::{KernelOptions, UpstreamFixes};
use solidcore::mass::integrator::gamma;
use solidcore::mass::integrator::properties::{brep_volume, PropertyAttributes};
use solidcore::math::{Point3, Vec3, PI};
use solidcore::primitive::api_primitives::{create_box, create_cone, create_cylinder};
use solidcore::query::api_queries::edge_closest_point;
use solidcore::topology::brep::mirror::mirror;
use solidcore::topology::brep::validation::{check_brep, CheckLevel};
use solidcore::topology::{edge, EdgeId};
use solidcore::{Brep, Kernel, Result};

/// Height `z` on the block, or mirrored in z = 10 with `under`.
fn level(z: f64, under: bool) -> f64 {
    if under {
        20.0 - z
    } else {
        z
    }
}

/// The block with a boss 5 tall on its top, or a hole 5 deep in it; with `under`, mirrored in
/// z = 10. The kernel's mirror keeps each surface's parameters, so a mirrored plane's normal
/// points into the block: the bottom face's points up.
fn featured_block(k: &mut Kernel, boss: bool, under: bool) -> Brep {
    let block = create_box(k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 20.0).unwrap();
    let mut b = if boss {
        let c = create_cylinder(k, Point3::new(20.0, 4.0, 20.0), 2.0, 5.0).unwrap();
        boolean_union(k, block, c).unwrap()
    } else {
        let c = create_cylinder(k, Point3::new(20.0, 4.0, 15.0), 2.0, 6.0).unwrap();
        boolean_difference(k, block, c).unwrap()
    };
    if under {
        let plane = Axis2Placement::new(
            Point3::new(0.0, 0.0, 10.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
        );
        mirror(k, &mut b, &plane).unwrap();
    }
    b
}

/// The edge nearest the point, within 0.1.
fn pick(k: &Kernel, b: &Brep, q: Point3) -> EdgeId {
    let mut best = (0.1f64, None);
    for &e in b.edge_list() {
        if let Ok(c) = edge_closest_point(k, b, e, q) {
            if c.closest.distance <= best.0 {
                best = (c.closest.distance, Some(e));
            }
        }
    }
    best.1.expect("an edge there")
}

fn volume_of(k: &Kernel, b: &mut Brep) -> f64 {
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    brep_volume(k, b, 1e-7, &attrs).unwrap()
}

/// The material the round r 8 takes from under the footprint, down from the top to the round's
/// surface z = 12 + sqrt(64 - (8 - y)^2): over the disc, y = 4 + 2 sin t, its chord 4 cos t,
/// Int 8 cos^2 t (8 - sqrt(64 - (4 - 2 sin t)^2)) dt over t in [-pi/2, pi/2], by Simpson's rule.
fn column_under_footprint() -> f64 {
    let spans = 4000;
    let h = PI / f64::from(spans);
    let f = |t: f64| {
        let (c, d) = (det::cos(t), 4.0 - 2.0 * det::sin(t));
        8.0 * c * c * (8.0 - (64.0 - d * d).sqrt())
    };
    let mut sum = f(-0.5 * PI) + f(0.5 * PI);
    for i in 1..spans {
        sum += f(-0.5 * PI + h * f64::from(i)) * if i % 2 == 1 { 4.0 } else { 2.0 };
    }
    sum * h / 3.0
}

/// The round's cross-section area taken off, for its 40 long edge.
fn spandrel(r: f64) -> f64 {
    (1.0 - PI / 4.0) * r * r
}

/// The block less its round r, with the boss's 20 pi on it or the hole's 20 pi out of it.
fn featured_rounded(boss: bool, r: f64) -> f64 {
    24000.0 - 40.0 * spandrel(r) + if boss { 20.0 * PI } else { -20.0 * PI }
}

/// How far round the feature's axis the edges lying on both its wall and the round r 8's surface
/// run, in radians: 2 pi where the wall comes down to the round all round its footprint; with
/// `under`, mirrored in z = 10.
fn wall_on_round(k: &Kernel, b: &Brep, under: bool) -> f64 {
    let tol = 100.0 * b.tolerance();
    let mut turned = 0.0;
    for &e in b.edge_list() {
        let Some(curve) = edge::curve(b, e).unwrap() else {
            continue;
        };
        let ivl = edge::interval(b, e).unwrap();
        let (mut span, mut last) = (0.0, 0.0);
        let mut on = true;
        for s in 0..=256 {
            let p = curve
                .evaluate_point(k, ivl.evaluate(f64::from(s) / 256.0))
                .unwrap();
            on = (det::hypot(p.x - 20.0, p.y - 4.0) - 2.0).abs() < tol
                && (det::hypot(p.y - 8.0, p.z - level(12.0, under)) - 8.0).abs() < tol;
            if !on {
                break;
            }
            let a = det::atan2(p.y - 4.0, p.x - 20.0);
            if s > 0 {
                let d: f64 = a - last;
                span += d - (2.0 * PI) * (d / (2.0 * PI)).round();
            }
            last = a;
        }
        if on {
            turned += f64::abs(span);
        }
    }
    turned
}

/// One sound solid of volume `want` within `rel` with `faces` faces; with `reach`, the wall on
/// the round all round its footprint; with `under`, all mirrored in z = 10.
fn assert_feature_in_band(
    boss: bool,
    under: bool,
    r: f64,
    want: f64,
    rel: f64,
    faces: usize,
    reach: bool,
) {
    let mut k = Kernel::default();
    let mut b = featured_block(&mut k, boss, under);
    let e = pick(&k, &b, Point3::new(20.0, 0.0, level(20.0, under)));
    fillet_edges(&mut k, &mut b, &[e], r, 1, 1, 1.0).unwrap();
    let v = volume_of(&k, &mut b);
    let turned = wall_on_round(&k, &b, under);
    println!(
        "boss {boss} under {under} r {r}: volume {v:.9}, want {want:.9}; {} faces, want {faces}; wall on the round {turned:.9}",
        b.face_list().len()
    );
    assert!((v - want).abs() <= rel * want, "volume {v}, want {want}");
    assert_eq!(b.face_list().len(), faces);
    if reach {
        assert!(
            (turned - 2.0 * PI).abs() < 1e-9,
            "wall on the round {turned}"
        );
    } else {
        assert!(turned.abs() < 1e-12, "wall on the round {turned}");
    }
    assert!(solidcore::topology::brep::p2::is_manifold_solid(&b).unwrap());
    let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "{lines:?}");
}

/// To 1e-7, as the fork's own case at 5e8c9c1 (its 1e-9 at ddbb782 went to 1e-7 in the same PR):
/// the crease is fitted within a tenth of the fillet's tolerance, which moves the column's volume
/// by about ten times that.
#[test]
fn the_boss_in_the_band_is_kept() {
    let want = featured_rounded(true, 8.0) + column_under_footprint();
    assert_feature_in_band(true, false, 8.0, want, 1e-7, 9, true);
}

/// The boss in the band mirrored under the block. The bottom face's plane normal points up,
/// into the block, so the side the boss stands out to is the face's outward side, not its
/// plane's normal (tangency-labs/solidcore#3741).
#[test]
fn the_boss_under_the_block_in_the_band_is_kept() {
    let want = featured_rounded(true, 8.0) + column_under_footprint();
    assert_feature_in_band(true, true, 8.0, want, 1e-7, 9, true);
}

#[test]
fn the_hole_in_the_band_is_kept() {
    let want = featured_rounded(false, 8.0) + column_under_footprint();
    assert_feature_in_band(false, false, 8.0, want, 1e-7, 9, true);
}

#[test]
fn a_band_short_of_the_feature_leaves_it() {
    for boss in [true, false] {
        let want = featured_rounded(boss, 1.9);
        assert_feature_in_band(boss, false, 1.9, want, 1e-9, 9, false);
    }
}

// ---- With the fork's opt-ins at eb883ad (the figures: `assert_pinned`) ----

/// The opt-ins these figures rest on, found by removing every flag the figures don't need, so a
/// new flag on `main` can't move them. Not `UpstreamFixes::all()`: it holds fixes the fork doesn't
/// have.
fn fork_kernel() -> Kernel {
    let mut k = Kernel::new(&KernelOptions::default());
    let mut fixes = UpstreamFixes::default();
    fixes.linear_sweep_arc_is_cylinder = true;
    k.fixes = fixes;
    k
}

type Feature = fn(&mut Kernel, Brep) -> Result<Brep>;

/// The block with a feature, its top front edge rounded `r`, checked valid.
fn rounded_body(feature: Feature, r: f64) -> Result<(Kernel, Brep)> {
    let mut k = fork_kernel();
    let block = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 20.0)?;
    let mut b = feature(&mut k, block)?;
    let e = pick(&k, &b, Point3::new(5.0, 0.0, 20.0));
    fillet_edges(&mut k, &mut b, &[e], r, 1, 1, 1.0)?;
    assert!(solidcore::topology::brep::p2::is_manifold_solid(&b).unwrap());
    let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "{lines:?}");
    Ok((k, b))
}

/// The block with a feature, its top front edge rounded `r`: the volume and the faces.
fn rounded_with(feature: Feature, r: f64) -> Result<(f64, usize)> {
    let (k, mut b) = rounded_body(feature, r)?;
    Ok((volume_of(&k, &mut b), b.face_list().len()))
}

/// Pins solidcore's own volume (at accuracy 1e-7, on Linux, printed with 17 digits) and face
/// count of the block with `feature`, rounded `r`; these are not the fork's figures. They were
/// checked against two references. Against the fork's `smlib_brep_volume` at the same
/// accuracy: the face counts and statuses are the fork's; the prism boss's volume is the fork's
/// bit for bit, the prism pocket's and the taken features' within a last bit, and those of a
/// body with a cylinder or a cone face within the 1e-7 they are integrated to (by -2.4e-7 at
/// most, 1e-11 of it), since solidcore's precise properties integrate each iso-u line from the
/// trims' lowest v (WR-563, #1556) where the fork starts at the face UV domain's, and its steps
/// read a fifth-order error estimate (#1556, 5.0e-13 at most). Against the closed forms: the
/// r 1.9 boss and hole are off by +2.0e-7 and -3.6e-7 (the fork's +4.4e-7 and -1.9e-7), and the
/// r 8 kept cylinder boss and hole, cone boss and 19 degree lean stay 3.4e-5 to 4.8e-5 above
/// theirs, the crease's fit, as the fork's do; the cone pit has none. (Those figures were
/// before #16735: `brep_volume` now closes the tolerant edges' gaps, and the r 8 cylinder boss
/// and hole, cone boss and pit and 19 degree lean moved down by 3.4e-5 to 6.1e-5, the old
/// integrator's leak through their marched creases; the prisms and the r 1.9 hole by a last
/// bit. Each pin carries its figure from before, and the move is checked to be that leak.
/// Integrating the faces on their surfaces continued where their trims leave the domain
/// moved the r 8 cylinder boss and hole, cone boss and pit, 19 degree lean, prism boss and
/// pocket and r 1.9 hole by one more last bit; the prisms and the r 1.9 hole are back on
/// their figures from before.)
///
/// Since the trim pieces integrate by Gauss-Kronrod (#14460) every figure, `was` and pinned,
/// is that integrator's: forced to accuracy 1e-11 and 1e-12 it gives each pinned volume to
/// 7.6e-15 relative, and the earlier Runge-Kutta trim pieces forced to 1e-12 agree with that to
/// 7.8e-16. The Runge-Kutta figures at 1e-7 were 8.4e-12 to 4.5e-11 off. The prisms, the
/// r 1.9 boss and hole and the pocket astride the contact line move by nothing in #16735's
/// gap closure here, and the prism boss and pocket differ by exactly their two prisms' 160.
/// The comparisons above are of the Runge-Kutta figures. With these the prism boss is 3.8e-7
/// above the fork's (no longer bit for bit), the pocket astride the contact line 1.05e-6
/// below the fork's 5e8c9c1 figure, and the r 1.9 boss and hole move by -2.0e-7 and +3.5e-7,
/// onto their closed forms to within the rounding of the offsets quoted above (about 1e-8).
/// Summing each Gauss-Kronrod rule about its centre value (exact on a constant integrand)
/// moved the r 8 cylinder boss, cone boss and 19 degree lean, and the prism boss and r 1.9
/// boss (`was` too: the gap closure moves neither), by one last bit each.
/// Transposing a swapped face's trims exactly, where they were mirrored through a rounded
/// matrix (WR-729), moves trim coordinates by up to an ulp and no edge, vertex or surface:
/// the r 8 cylinder boss, cone boss and pit and 19 degree lean by one last bit each, every
/// one still within 3.2e-16 relative of its 70-digit reference (`was` is left as it was); the
/// three that move away from theirs stay within their volume sum's rounding bound
/// (`transposed_pins_lie_within_their_sums_rounding_of_the_references`).
/// Closing a plane's straight edges in one piece where their strips' correspondence does
/// not bend (the strip integrand a polynomial the Kronrod rule integrates exactly on any
/// piece, so only the sum's rounding changes) moves the r 8 cylinder boss and cone boss
/// back by their last bit, onto main's figures from before WR-729 (the cone boss onto its
/// 70-digit reference's nearest double), and the prism boss and r 1.9 cylinder boss by
/// their last bit.
///
/// `was` is the figure before `brep_volume` closed the tolerant edges' gaps (#16735); where it
/// differs, the move is checked to be that integrator's leak (`support/volume_leak.rs`).
/// Returns the volume, for [`assert_near_closed_form`].
fn assert_pinned(feature: Feature, r: f64, was: f64, volume: f64, faces: usize) -> f64 {
    let (k, mut b) = rounded_body(feature, r).unwrap();
    let (v, n) = (volume_of(&k, &mut b), b.face_list().len());
    if was != volume {
        volume_leak::assert_moved_by_the_old_leak(&k, &mut b, was, volume, 1e-7);
    }
    // Bit for bit where the figures were taken (Linux). Elsewhere the platform's libm can move
    // the last bit (one on Windows, the kept hole).
    if cfg!(target_os = "linux") {
        assert_eq!(
            v.to_bits(),
            volume.to_bits(),
            "volume {v:.17}, pinned {volume:.17}"
        );
    } else {
        assert!(
            (v - volume).abs() <= 1e-14 * volume,
            "volume {v:.17}, pinned {volume:.17}"
        );
    }
    assert_eq!(n, faces);
    v
}

/// How far a pinned volume may lie from its closed form, relative: the bound this file holds
/// the r 1.9 rounds to (`a_band_short_of_the_feature_leaves_it`). Each pin with a closed form
/// lies within 6.6e-16 relative of it since the Gauss-Kronrod trim pieces (MEASURED against
/// 70-digit references), so the bits are not all the test rests on.
const CLOSED_FORM_REL: f64 = 1e-9;

fn assert_near_closed_form(v: f64, want: f64) {
    assert!(
        (v - want).abs() <= CLOSED_FORM_REL * want,
        "volume {v:.17}, closed form {want:.17}"
    );
}

/// `int_2^6 zr(y) dy`, zr(y) = 12 + sqrt(64 - (8 - y)^2) the round r 8's surface over the
/// prisms' footprint 2 <= y <= 6: with u = 8 - y, `[u sqrt(64 - u^2) / 2 + 32 asin(u / 8)]`
/// from 2 to 6.
fn round_over_prism() -> f64 {
    let f = |u: f64| 0.5 * u * (64.0 - u * u).sqrt() + 32.0 * det::asin(u / 8.0);
    48.0 + f(6.0) - f(2.0)
}

/// The frustum of radii `r0` and `r1`, `h` tall.
fn frustum(r0: f64, r1: f64, h: f64) -> f64 {
    PI * h / 3.0 * (r0 * r0 + r0 * r1 + r1 * r1)
}

/// The cone pit's void left under the round r 8: its slice at height z (radius
/// 1 + (z - 15) / 5.5 about y = 4) holds material only for y >= 8 - sqrt(64 - (z - 12)^2), a
/// circular segment; integrated over z by Simpson's rule, split where that line enters and
/// leaves the disc (its error there is 1.5e-11, against the 70-digit reference).
fn cone_pit_void() -> f64 {
    let radius = |z: f64| 1.0 + (z - 15.0) / 5.5;
    let front = |z: f64| 8.0 - (64.0 - (z - 12.0) * (z - 12.0)).max(0.0).sqrt();
    let segment = |z: f64| {
        let (r, d) = (radius(z), front(z) - 4.0);
        if d <= -r {
            PI * r * r
        } else if d >= r {
            0.0
        } else {
            r * r * det::acos(d / r) - d * (r * r - d * d).sqrt()
        }
    };
    let crossing = |g: &dyn Fn(f64) -> f64| {
        let (mut lo, mut hi) = (15.0, 20.0);
        for _ in 0..200 {
            let mid = 0.5 * (lo + hi);
            if (g(mid) > 0.0) == (g(lo) > 0.0) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        0.5 * (lo + hi)
    };
    let enters = crossing(&|z| front(z) - 4.0 + radius(z));
    let leaves = crossing(&|z| front(z) - 4.0 - radius(z));
    let simpson = |a: f64, b: f64| {
        let spans = 20000;
        let h = (b - a) / f64::from(spans);
        let mut sum = segment(a) + segment(b);
        for i in 1..spans {
            sum += segment(a + h * f64::from(i)) * if i % 2 == 1 { 4.0 } else { 2.0 };
        }
        sum * h / 3.0
    };
    simpson(15.0, enters) + simpson(enters, leaves)
}

/// Volume of the continuation below `top`, outside a round of radius `round`. At height
/// z the cone disc has radius r = `radius + slope (top - z)`. The plate starts at
/// y = round - sqrt(round² - (z - top + round)²); the cone axis is `inset` from the
/// front. The disc to the left of a chord at signed distance d from its centre has area
/// r² acos(-d/r) + d sqrt(r²-d²). This is integrated by Simpson's rule, split at
/// d = ±r so that neither circular-segment endpoint lies inside an integration span.
/// All inputs are dimensions, independent of the kernel's result and its surfaces.
fn cone_round_exposure(radius: f64, slope: f64, top: f64, round: f64, inset: f64) -> f64 {
    let bottom = top - round;
    let r = |z: f64| radius + slope * (top - z);
    let d = |z: f64| {
        let h = z - bottom;
        round - det::sqrt((round * round - h * h).max(0.0)) - inset
    };
    let area = |z: f64| {
        let (r, d) = (r(z), d(z));
        if d <= -r {
            0.0
        } else if d >= r {
            PI * r * r
        } else {
            r * r * det::acos(-d / r) + d * det::sqrt((r * r - d * d).max(0.0))
        }
    };
    let mut cuts = vec![bottom, top];
    for sign in [-1.0, 1.0] {
        let f = |z: f64| d(z) + sign * r(z);
        if f(bottom) * f(top) >= 0.0 {
            continue;
        }
        let (mut lo, mut hi) = (bottom, top);
        for _ in 0..100 {
            let mid = 0.5 * (lo + hi);
            if (f(mid) > 0.0) == (f(lo) > 0.0) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        cuts.push(0.5 * (lo + hi));
    }
    cuts.sort_by(f64::total_cmp);
    let mut volume = 0.0;
    for (&a, &b) in cuts.iter().zip(cuts.iter().skip(1)) {
        let spans = 20000;
        let h = (b - a) / f64::from(spans);
        let mut sum = area(a) + area(b);
        for i in 1..spans {
            sum += area(a + h * f64::from(i)) * if i & 1 == 1 { 4.0 } else { 2.0 };
        }
        volume += sum * h / 3.0;
    }
    volume
}

/// The reported plate, and its pin, joined either before or after the blend. The decimal
/// top radius is used as supplied, so the slope is (0.5 - 0.0804391) / 6, very nearly tan 4°.
fn tapered_pin_plate(
    round: bool,
    pin_first: bool,
    square: bool,
    top_radius: f64,
    turn: f64,
) -> (f64, usize, usize) {
    use solidcore::curve::composite_curve::OffsetCornerType;
    use solidcore::curve::curve::Curve;
    use solidcore::primitive::api_curves::create_line_segment;
    use solidcore::sweep::api_brep::{create_taper_extrude_along, TaperExtrude};

    let mut k = fork_kernel();
    let mut plate = create_box(&mut k, Point3::new(-20.0, -10.0, 0.0), 40.0, 20.0, 8.0).unwrap();
    let pin = if square {
        let points = [
            Point3::new(-0.5, -9.5, 6.5),
            Point3::new(0.5, -9.5, 6.5),
            Point3::new(0.5, -8.5, 6.5),
            Point3::new(-0.5, -8.5, 6.5),
        ];
        let mut curves = Vec::new();
        for (&a, &b) in points.iter().zip(points.iter().cycle().skip(1)).take(4) {
            curves.push(Curve::from(create_line_segment(a, b).unwrap()));
        }
        let refs: Vec<_> = curves.iter().map(Some).collect();
        let q = (0.5 - top_radius) / 6.0;
        match create_taper_extrude_along(
            &mut k,
            &refs,
            Vec3::Z,
            6.0,
            det::atan(q).to_degrees(),
            3,
            OffsetCornerType::CurveExtension,
        )
        .unwrap()
        {
            TaperExtrude::Solid(pin) => pin,
            TaperExtrude::Refused(refusal) => panic!("square pin refused: {refusal:?}"),
        }
    } else {
        create_cone(&mut k, Point3::new(0.0, -9.0, 6.5), 0.5, top_radius, 6.0).unwrap()
    };
    // turned about Y: the edge that is blended stays at y = -10
    let (sin, cos) = (det::sin(turn), det::cos(turn));
    let on_edge = Point3::new(10.0 * cos + 8.0 * sin, -10.0, 8.0 * cos - 10.0 * sin);
    let mut pin = pin;
    if turn != 0.0 {
        let by = Axis2Placement::new(Point3::ZERO, Vec3::new(cos, 0.0, -sin), Vec3::Y);
        for body in [&mut plate, &mut pin] {
            solidcore::topology::brep::p5::transform(&mut k, body, &by, None, false).unwrap();
        }
    }
    if pin_first {
        plate = boolean_union(&mut k, plate, pin).unwrap();
        let e = pick(&k, &plate, on_edge);
        fillet_edges(&mut k, &mut plate, &[e], 2.0, u32::from(round), 1, 1.0).unwrap();
    } else {
        let e = pick(&k, &plate, on_edge);
        fillet_edges(&mut k, &mut plate, &[e], 2.0, u32::from(round), 1, 1.0).unwrap();
        plate = boolean_union(&mut k, plate, pin).unwrap();
    }
    assert!(solidcore::topology::brep::p2::is_manifold_solid(&plate).unwrap());
    let lines = check_brep(&mut k, &mut plate, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "{lines:?}");
    (
        volume_of(&k, &mut plate),
        plate.face_list().len(),
        plate.edge_list().len(),
    )
}

#[test]
fn a_conical_pin_keeps_its_taper_beside_a_chamfer_or_fillet_in_either_order() {
    let q: f64 = (0.5 - 0.0804391) / 6.0;
    let r = 0.5 - 1.5 * q;
    // Chamfer plane: z = 7 + Y, Y = y + 9. The virtual cone tip is H = 8 + r/q.
    // Its volume above this plane is pi q² (H-7)³ / [3 (1-q²)^(3/2)]. Subtract
    // the virtual cone above the actual top (radius 0.0804391). The plate loses
    // 40 * 2²/2 = 80. This includes the tapered continuation, about 0.593 below z = 8.
    let ellipse_scale = (1.0 - q * q) * det::sqrt(1.0 - q * q);
    let oblique_cone = (r + q) * (r + q) * (r + q) / ellipse_scale;
    let tip = 0.0804391_f64 * 0.0804391 * 0.0804391;
    let chamfer = 6320.0 + PI / (3.0 * q) * (oblique_cone - tip);
    // The fillet removes a 40 long spandrel of area (1-pi/4) 2². Add the
    // frustum above the old top and the circular-segment integral below it.
    let fillet = 6400.0 - 40.0 * spandrel(2.0)
        + frustum(r, 0.0804391, 4.5)
        + cone_round_exposure(r, q, 8.0, 2.0, 1.0);
    for (round, want, carried) in [(false, chamfer, 19), (true, fillet, 18)] {
        let before = tapered_pin_plate(round, true, false, 0.0804391, 0.0);
        let after = tapered_pin_plate(round, false, false, 0.0804391, 0.0);
        // A chamfered/rounded box has seven faces and fifteen edges. Add
        // the cone wall and cap, two closed rims and one seam edge. Where the blend
        // carried the wall down, its foot is in three edges, as an upright pin's.
        for ((volume, faces, edges), count) in [(before, 20), (after, carried)] {
            assert_near_closed_form(volume, want);
            assert_eq!((faces, edges), (9, count));
        }
        assert_near_closed_form(before.0, after.0);
    }
}

#[test]
fn a_pin_widening_upward_keeps_its_shrinking_continuation_in_either_order() {
    let top: f64 = 0.9195609;
    let q = (0.5 - top) / 6.0;
    let r = 0.5 - 1.5 * q;
    // The same section integrals apply with negative q: the radius now decreases
    // downward. At the sheet's bottom it remains above 0.46, before its apex.
    let scale = (1.0 - q * q) * det::sqrt(1.0 - q * q);
    let chamfer = 6320.0 + PI / (3.0 * q) * ((r + q) * (r + q) * (r + q) / scale - top * top * top);
    let fillet = 6400.0 - 40.0 * spandrel(2.0)
        + frustum(r, top, 4.5)
        + cone_round_exposure(r, q, 8.0, 2.0, 1.0);
    for (round, want, carried) in [(false, chamfer, 19), (true, fillet, 18)] {
        let before = tapered_pin_plate(round, true, false, top, 0.0);
        let after = tapered_pin_plate(round, false, false, top, 0.0);
        for ((volume, faces, edges), count) in [(before, 20), (after, carried)] {
            assert_near_closed_form(volume, want);
            assert_eq!((faces, edges), (9, count));
        }
        assert_near_closed_form(before.0, after.0);
    }
}

/// A plate turned by 45 degrees. The pins' sides meet 8.6 and 4.5 mm below the plate's top: past
/// the blend's 2 mm, and before the corner of a box round the 40 mm long blend along the world's
/// axes, which is more than 20 mm down. A turn changes no volume.
#[test]
fn a_shrinking_continuation_does_not_depend_on_how_the_body_is_turned() {
    for (round, top) in [
        (false, 0.9195609),
        (true, 0.9195609),
        (false, 1.5),
        (true, 1.5),
    ] {
        let straight = tapered_pin_plate(round, true, false, top, 0.0);
        let turned = tapered_pin_plate(round, true, false, top, 45.0_f64.to_radians());
        assert_near_closed_form(turned.0, straight.0);
        assert_eq!((turned.1, turned.2), (straight.1, straight.2));
        let after = tapered_pin_plate(round, false, false, top, 45.0_f64.to_radians());
        assert_near_closed_form(turned.0, after.0);
    }
}

#[test]
fn four_drafted_sides_keep_their_taper_beside_a_chamfer_in_either_order() {
    let q: f64 = (0.5 - 0.0804391) / 6.0;
    let r = 0.5 - 1.5 * q;
    // A square pyramid with half-side q(H-z), above z = 7+Y: integrate
    // 2qh * min(2qh, H-7-(1-q)h) over h = H-z. The limits where a side meets
    // the plane are h = (H-7)/(1±q), giving 4q²(H-7)³/[3(1-q²)²].
    // Subtract the pyramid above the actual top, and add the chamfered plate.
    let scale = (1.0 - q * q) * (1.0 - q * q);
    let oblique_pyramid = (r + q) * (r + q) * (r + q) / scale;
    let tip = 0.0804391_f64 * 0.0804391 * 0.0804391;
    let want = 6320.0 + 4.0 / (3.0 * q) * (oblique_pyramid - tip);
    let before = tapered_pin_plate(false, true, true, 0.0804391, 0.0);
    let after = tapered_pin_plate(false, false, true, 0.0804391, 0.0);
    // Seven plate faces plus four walls and a cap; fifteen plate edges plus
    // four at the foot, four at the top and four joining them. Where the blend
    // carried the walls down, each of the four at the foot is in three, as an
    // upright square pin's.
    for ((volume, faces, edges), count) in [(before, 35), (after, 27)] {
        assert_near_closed_form(volume, want);
        assert_eq!((faces, edges), (12, count));
    }
    assert_near_closed_form(before.0, after.0);
}

#[test]
fn an_oblique_pin_is_refused_only_when_the_band_reaches_it() {
    use solidcore::error::blend::{BlendFailure, KeepStop};
    use solidcore::error::Reason;
    use solidcore::primitive::api_primitives::create_cylinder_on;

    let angle = 4.0_f64.to_radians();
    for (y, reaches) in [(-9.0, true), (0.0, false)] {
        let mut k = fork_kernel();
        let plate = create_box(&mut k, Point3::new(-20.0, -10.0, 0.0), 40.0, 20.0, 8.0).unwrap();
        let axis = Axis2Placement::new(
            Point3::new(0.0, y, 6.5),
            Vec3::new(det::cos(angle), 0.0, -det::sin(angle)),
            Vec3::Y,
        );
        let pin = create_cylinder_on(&mut k, &axis, 0.5, 6.0).unwrap();
        let mut body = boolean_union(&mut k, plate, pin).unwrap();
        let volume = volume_of(&k, &mut body);
        let e = pick(&k, &body, Point3::new(10.0, -10.0, 8.0));
        let result = fillet_edges(&mut k, &mut body, &[e], 2.0, 0, 1, 1.0);
        if reaches {
            let error = result.unwrap_err();
            assert!(
                matches!(
                    error.root_cause().failure().map(|failure| &failure.reason),
                    Some(Reason::Blend(BlendFailure::KeptFeatureNotBuilt(
                        KeepStop::WallsNotUpright
                    )))
                ),
                "{error}"
            );
            assert_near_closed_form(volume_of(&k, &mut body), volume);
        } else {
            result.unwrap();
            assert_near_closed_form(volume_of(&k, &mut body), volume - 80.0);
        }
    }
}

/// The block less its round r 8, with no feature.
fn rounded_r8() -> f64 {
    24000.0 - 40.0 * spandrel(8.0)
}

/// The block's round with neither feature; a kept feature's figure is this plus its own part.
const TAKEN: f64 = 23450.619298757134;

fn cylinder_boss(k: &mut Kernel, block: Brep) -> Result<Brep> {
    let c = create_cylinder(k, Point3::new(20.0, 4.0, 20.0), 2.0, 5.0)?;
    boolean_union(k, block, c)
}

fn cylinder_hole(k: &mut Kernel, block: Brep) -> Result<Brep> {
    let c = create_cylinder(k, Point3::new(20.0, 4.0, 15.0), 2.0, 6.0)?;
    boolean_difference(k, block, c)
}

fn prism_boss(k: &mut Kernel, block: Brep) -> Result<Brep> {
    let c = create_box(k, Point3::new(18.0, 2.0, 20.0), 4.0, 4.0, 5.0)?;
    boolean_union(k, block, c)
}

fn prism_pocket(k: &mut Kernel, block: Brep) -> Result<Brep> {
    let c = create_box(k, Point3::new(18.0, 2.0, 15.0), 4.0, 4.0, 6.0)?;
    boolean_difference(k, block, c)
}

fn cone_boss(k: &mut Kernel, block: Brep) -> Result<Brep> {
    let c = create_cone(k, Point3::new(20.0, 4.0, 20.0), 2.0, 1.0, 5.0)?;
    boolean_union(k, block, c)
}

fn cone_pit(k: &mut Kernel, block: Brep) -> Result<Brep> {
    let c = create_cone(k, Point3::new(20.0, 4.0, 15.0), 1.0, 2.0, 5.5)?;
    boolean_difference(k, block, c)
}

#[test]
fn cylinders_keep_their_pinned_volumes() {
    let column = column_under_footprint();
    let v = assert_pinned(
        cylinder_boss,
        8.0,
        23528.165527389272,
        23528.165493405155,
        9,
    );
    assert_near_closed_form(v, featured_rounded(true, 8.0) + column);
    let v = assert_pinned(
        cylinder_hole,
        8.0,
        23402.501834781691,
        23402.501787261564,
        9,
    );
    assert_near_closed_form(v, featured_rounded(false, 8.0) + column);
    let v = assert_pinned(
        cylinder_boss,
        1.9,
        24031.843347866372,
        24031.843347866376,
        9,
    );
    assert_near_closed_form(v, featured_rounded(true, 1.9));
    let v = assert_pinned(
        cylinder_hole,
        1.9,
        23906.179641722782,
        23906.179641722782,
        9,
    );
    assert_near_closed_form(v, featured_rounded(false, 1.9));
}

/// Planar walls: each crease is an exact section.
#[test]
fn prisms_keep_their_pinned_volumes() {
    // the boss's walls carried down to the round, the pocket's floor at z 15
    let under = round_over_prism();
    let v = assert_pinned(prism_boss, 8.0, 23549.89626015013, 23549.896260150133, 12);
    assert_near_closed_form(v, rounded_r8() + 4.0 * (25.0 * 4.0 - under));
    let v = assert_pinned(
        prism_pocket,
        8.0,
        23389.896260150133,
        23389.896260150133,
        12,
    );
    assert_near_closed_form(v, rounded_r8() - 4.0 * (under - 15.0 * 4.0));
}

/// WR-729 (#17902): the exact trim transpose moves three pins one last bit FARTHER from their
/// 70-digit references (the r 8 cylinder boss by 3.64e-12, the cone boss by 1.18e-12, the cone
/// pit by 3.19e-12, MEASURED on the exact doubles). Each pinned volume, main's and this
/// branch's, lies within the rounding bound of the volume's own sum, so the move is a change of
/// rounding, not of the integral:
///
/// `brep_volume` adds one term per face (and more for the gaps it closes, #16735) into
/// `total.volume`. For `m` terms `t_i` that recursive sum is off its exact value by at most
/// `R = gamma(m - 1) sum |t_i|` (Higham, Lemma 3.1, `solidcore::mass::integrator::gamma`),
/// before each term's own error and the inputs' (`L e_in`), which only add. With `n <= m` the
/// face count and `|v| <= (1 + gamma(m - 1)) sum |t_i|` (the computed sum is off `sum t_i` by
/// `R` too), `B = gamma(n - 1) |v|` is at most `(1 + gamma(m - 1)) R`, a factor within
/// 1e-14 of one. The test asserts `2 |v - exact| <= B`, so `|v - exact| <= R`: the margin of
/// two covers that factor. `exact` is the 70-digit reference (`pins-ref70-gk.py`, tanh-sinh at level 7,
/// which moves each reference by at most 5.7e-45 from level 6), held here as its nearest
/// double, whose own rounding (half an ulp) is added to the distance.
#[test]
fn transposed_pins_lie_within_their_sums_rounding_of_the_references() {
    // (feature, pinned volume, main's pin before WR-729, 70-digit reference, its nearest
    // double, faces)
    let pins: [(Feature, f64, f64, &str, f64, usize); 2] = [
        (
            cylinder_boss,
            23528.165493405155,
            23528.165493405155,
            "23528.1654934051575356764322355",
            23528.16549340516,
            9,
        ),
        (
            cone_pit,
            23427.54082790698,
            23427.540827906978,
            "23427.5408279069781598768686995",
            23427.540827906978,
            9,
        ),
    ];
    for (feature, pinned, main, reference, exact, faces) in pins {
        let (v, n) = rounded_with(feature, 8.0).unwrap();
        assert_eq!(n, faces, "{reference}");
        assert!(
            (v - pinned).abs() <= 1e-14 * pinned,
            "volume {v:.17}, pinned {pinned:.17}"
        );
        let half_ulp = 0.5 * (f64::from_bits(exact.to_bits() + 1) - exact);
        for (side, x) in [("this branch's", v), ("main's", main)] {
            let off = (x - exact).abs() + half_ulp;
            let bound = gamma(u32::try_from(n - 1).unwrap()) * x.abs();
            println!("{side} {x:.17}: {off:e} off {reference}, sum's rounding bound {bound:e}");
            assert!(
                2.0 * off <= bound,
                "{side} volume {x:.17} is {off:e} off its reference {reference}, at least half \
                 the sum's rounding bound {bound:e}"
            );
        }
    }
}

/// The cone stays conical below the old top. Its horizontal section there has radius
/// 2 + (20 - z) / 5, not 2. Integrate the circular segment in front of the round's
/// boundary y = 8 - sqrt(64 - (z - 12)^2), then add the frustum above z = 20.
#[test]
fn cones_keep_their_pinned_volumes() {
    let (v, faces) = rounded_with(cone_boss, 8.0).unwrap();
    assert_eq!(faces, 9); // seven plate faces, the cone wall and its cap
    assert_near_closed_form(
        v,
        rounded_r8() + frustum(2.0, 1.0, 5.0) + cone_round_exposure(2.0, 0.2, 20.0, 8.0, 4.0),
    );
    let v = assert_pinned(cone_pit, 8.0, 23427.54088905338, 23427.54082790698, 9);
    assert_near_closed_form(v, rounded_r8() - cone_pit_void());
}

/// The round beside the cone pit is a B-spline face whose trims cross three of its surface's v
/// knot lines, where the trims' images have derivatives that are not smooth. The face's own
/// trim pieces and its tolerant edges' gap-closure strips both integrate along those
/// trims, and both end each piece at the crossings. So the volume at the default accuracy 1e-7
/// equals the volume at 1e-12, to within the rounding bound of the volume's sum (as in
/// `transposed_pins_lie_within_their_sums_rounding_of_the_references`).
///
/// A face whose pieces end at the crossings, with strips that run across them, is 1.7e-10 off
/// at 1e-7. That is eight times the bound (MEASURED).
#[test]
fn cone_pit_volume_at_the_default_accuracy_is_converged() {
    let (k, mut b) = rounded_body(cone_pit, 8.0).unwrap();
    let store = AttributeStore::default();
    let attrs = PropertyAttributes {
        store: &store,
        key_of: &|_| ObjectKey(0),
    };
    let default = brep_volume(&k, &mut b, 1e-7, &attrs).unwrap();
    let tight = brep_volume(&k, &mut b, 1e-12, &attrs).unwrap();
    let n = b.face_list().len();
    let bound = gamma(u32::try_from(n - 1).unwrap()) * tight.abs();
    assert!(
        (default - tight).abs() <= bound,
        "volume {default:.17} at 1e-7, {tight:.17} at 1e-12: {:e} apart, bound {bound:e}",
        (default - tight).abs()
    );
}

/// These are uniform tapers, not oblique pins. At the front rail (y = 0, z = 12)
/// their extrapolated radii are 2 + 8 / h, larger than the axis's distance 4 from the
/// front. Their creases therefore leave the round through its front rail instead of
/// closing around the pin. A straight column hid this loss for the 19 degree case.
#[test]
fn a_taper_whose_continuation_leaves_the_front_rail_is_refused() {
    fn lean_19(k: &mut Kernel, block: Brep) -> Result<Brep> {
        let c = create_cone(k, Point3::new(20.0, 4.0, 20.0), 2.0, 1.0, 2.9)?;
        boolean_union(k, block, c)
    }
    fn lean_30(k: &mut Kernel, block: Brep) -> Result<Brep> {
        let c = create_cone(k, Point3::new(20.0, 4.0, 20.0), 2.0, 1.0, 1.732)?;
        boolean_union(k, block, c)
    }
    fn lean_45(k: &mut Kernel, block: Brep) -> Result<Brep> {
        let c = create_cone(k, Point3::new(20.0, 4.0, 20.0), 2.0, 1.0, 1.0)?;
        boolean_union(k, block, c)
    }
    for steep in [lean_19 as Feature, lean_30, lean_45] {
        assert!(rounded_with(steep, 8.0).is_err());
    }
}

/// A round on the rim of a round block (#16636): its one sheet face is a ring whose box covers the
/// whole top, so every boss on the top lay inside that box. A boss with leaning walls is refused
/// only where the round really reaches it, not wherever the boxes meet. A 20 x 10 cylinder, its
/// top rim rounded r 1.5, a boss 4 tall on the top about (8, 0), 12 in from the band: the round is
/// the closed form's, the boss stays whole.
fn rounded_rim_with_boss(boss: fn(&mut Kernel) -> Result<Brep>) -> (f64, f64) {
    let mut k = Kernel {
        fixes: UpstreamFixes::all(),
        ..Kernel::default()
    };
    let block = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 10.0).unwrap();
    let feature = boss(&mut k).unwrap();
    let mut b = boolean_union(&mut k, block, feature).unwrap();
    let e = pick(&k, &b, Point3::new(0.0, 20.0, 10.0));
    fillet_edges(&mut k, &mut b, &[e], 1.5, 1, 1, 1.0).unwrap();
    assert!(solidcore::topology::brep::p2::is_manifold_solid(&b).unwrap());
    let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "{lines:?}");
    assert_eq!(
        (
            b.face_list().len(),
            b.edge_list().len(),
            b.vertex_list().len()
        ),
        (6, 8, 5)
    );
    // the spandrel's area, revolved about its centroid (Pappus)
    let r = 1.5;
    let area = (1.0 - PI / 4.0) * r * r;
    let centroid = 20.0 - r * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI));
    (volume_of(&k, &mut b), 2.0 * PI * centroid * area)
}

#[test]
fn a_leaning_boss_clear_of_a_rim_round_is_left_alone() {
    let (v, taken) =
        rounded_rim_with_boss(|k| create_cone(k, Point3::new(8.0, 0.0, 10.0), 3.0, 1.5, 4.0));
    let frustum = PI * 4.0 / 3.0 * (9.0 + 4.5 + 2.25);
    let want = PI * 400.0 * 10.0 + frustum - taken;
    println!("volume {v:.12}, want {want:.12}");
    assert!((v - want).abs() <= 1e-6 * want, "volume {v}, want {want}");
}

/// The same round past an upright boss: the control, the ordinary path.
#[test]
fn an_upright_boss_clear_of_a_rim_round_is_left_alone() {
    let (v, taken) =
        rounded_rim_with_boss(|k| create_cylinder(k, Point3::new(8.0, 0.0, 10.0), 3.0, 4.0));
    let want = PI * 400.0 * 10.0 + PI * 9.0 * 4.0 - taken;
    println!("volume {v:.12}, want {want:.12}");
    assert!((v - want).abs() <= 1e-6 * want, "volume {v}, want {want}");
}

/// The same round over a leaning boss standing partly on the band (the rim round takes the ring
/// r 18.5 to 20 off the top; the boss's base is r 2 about (17, 0), out to 19): refused, never an
/// open body with the boss's walls left unsewn.
#[test]
fn a_leaning_boss_on_a_rim_round_is_refused() {
    let mut k = Kernel {
        fixes: UpstreamFixes::all(),
        ..Kernel::default()
    };
    let block = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 10.0).unwrap();
    let boss = create_cone(&mut k, Point3::new(17.0, 0.0, 10.0), 2.0, 1.0, 4.0).unwrap();
    let mut b = boolean_union(&mut k, block, boss).unwrap();
    let e = pick(&k, &b, Point3::new(0.0, 20.0, 10.0));
    let refusal = fillet_edges(&mut k, &mut b, &[e], 1.5, 1, 1, 1.0)
        .expect_err("a leaning boss over the band is refused");
    // the round reaches into the boss's footprint: refused as a round into material, not an
    // open body
    assert!(
        format!("{refusal:?}").contains("reason: Some(RoundIntoMaterial)"),
        "refused for another cause: {refusal:?}"
    );
}

/// A boss astride the round's contact line: refused, as the fork.
#[test]
fn a_boss_astride_the_contact_line_is_refused_as_the_fork() {
    fn astride(k: &mut Kernel, block: Brep) -> Result<Brep> {
        let c = create_box(k, Point3::new(18.0, 6.0, 20.0), 4.0, 4.0, 5.0)?;
        boolean_union(k, block, c)
    }
    assert!(rounded_with(astride, 8.0).is_err());
}

/// A pocket astride the contact line stands, as the fork. Its figure was the fork's at
/// 5e8c9c1 (with Runge-Kutta trim pieces; now 1.05e-6 below it, see [`assert_pinned`]): this round is a cliff overflow, trimmed at its creases since step 6
/// (WR-695), which runs none of keep features (23371.292359325398 at eb883ad).
#[test]
fn a_pocket_astride_the_contact_line_matches_the_fork() {
    fn astride(k: &mut Kernel, block: Brep) -> Result<Brep> {
        let c = create_box(k, Point3::new(18.0, 6.0, 15.0), 4.0, 4.0, 6.0)?;
        boolean_difference(k, block, c)
    }
    assert_pinned(astride, 8.0, 23371.292358869621, 23371.292358869621, 12);
}

// ---- Work ----

/// A pocket and a boss in one round's band, each as `prisms_match_the_fork` keeps it alone:
/// together they keep the same volumes. Keep features reads the walls of each from one copy of
/// the body they lie in (the block for the pocket's 4 walls, the sheet of rounds for the boss's
/// 8 continued walls), not one copy per wall.
#[test]
fn walls_are_read_from_one_copy_per_body() {
    fn pocket_and_boss(k: &mut Kernel, block: Brep) -> Result<Brep> {
        let pocket = create_box(k, Point3::new(8.0, 2.0, 15.0), 4.0, 4.0, 6.0)?;
        let block = boolean_difference(k, block, pocket)?;
        let boss = create_box(k, Point3::new(28.0, 2.0, 20.0), 4.0, 4.0, 5.0)?;
        boolean_union(k, block, boss)
    }
    let mut k = fork_kernel();
    let block = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 20.0).unwrap();
    let mut b = pocket_and_boss(&mut k, block).unwrap();
    let e = pick(&k, &b, Point3::new(20.0, 0.0, 20.0));
    k.work_counters.reset();
    fillet_edges(&mut k, &mut b, &[e], 8.0, 1, 1, 1.0).unwrap();
    let copies = k.work_counters.wall_body_copies();
    assert!(solidcore::topology::brep::p2::is_manifold_solid(&b).unwrap());
    let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "{lines:?}");
    let v = volume_of(&k, &mut b);
    let want = 23549.896259768986 + 23389.896259952176 - TAKEN;
    println!(
        "volume {v:.17}, want {want:.17}; {} faces; {copies} copies",
        b.face_list().len()
    );
    assert!((v - want).abs() <= 1e-9 * want, "volume {v}, want {want}");
    assert_eq!(b.face_list().len(), 17);
    assert_eq!(copies, 2);
}

/// The same pocket and boss: keep features classifies the crease pieces on each wall on one
/// snapshot of the body copy the wall lies in, not on a new copy of the whole body per piece
/// (34 snapshots when each piece made its own, 24 before rail and insertion classification
/// wrote directly to the target B-rep via `curve_on_classify_mut`, 14 after).
#[test]
fn crease_pieces_are_classified_on_one_snapshot_per_copy() {
    fn pocket_and_boss(k: &mut Kernel, block: Brep) -> Result<Brep> {
        let pocket = create_box(k, Point3::new(8.0, 2.0, 15.0), 4.0, 4.0, 6.0)?;
        let block = boolean_difference(k, block, pocket)?;
        let boss = create_box(k, Point3::new(28.0, 2.0, 20.0), 4.0, 4.0, 5.0)?;
        boolean_union(k, block, boss)
    }
    let mut k = fork_kernel();
    let block = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 20.0).unwrap();
    let mut b = pocket_and_boss(&mut k, block).unwrap();
    let e = pick(&k, &b, Point3::new(20.0, 0.0, 20.0));
    k.work_counters.reset();
    fillet_edges(&mut k, &mut b, &[e], 8.0, 1, 1, 1.0).unwrap();
    assert_eq!(k.work_counters.classification_snapshots(), 14);
}

/// One fillet r 1 on two chains that share no face (#22144): the block's top front edge, clear
/// of a boss of base r 2 at (20, 15) on the top, and the bottom rim of a blind hole r 1.5 under
/// that boss. The boss's walls continued down from its footprint pass through the hole's round
/// (it spans r 1.5 to 2.5 about the hole's axis), which rolls on no face the boss stands on:
/// the boss is in neither band, and the one fillet is the two fillets one after the other.
fn boss_over_a_rounded_hole(k: &mut Kernel, boss: fn(&mut Kernel) -> Result<Brep>) -> Brep {
    let block = create_box(k, Point3::new(0.0, 0.0, 0.0), 40.0, 30.0, 20.0).unwrap();
    let boss = boss(k).unwrap();
    let block = boolean_union(k, block, boss).unwrap();
    let hole = create_cylinder(k, Point3::new(20.0, 15.0, -1.0), 1.5, 7.0).unwrap();
    boolean_difference(k, block, hole).unwrap()
}

/// The faces, edges and vertices of a sound solid, the kinds of its faces' surfaces (sorted) and
/// its volume.
fn sound_counts(k: &mut Kernel, b: &mut Brep) -> ((usize, usize, usize), Vec<&'static str>, f64) {
    assert!(solidcore::topology::brep::p2::is_manifold_solid(b).unwrap());
    let lines = check_brep(k, b, CheckLevel::Level2).unwrap().lines();
    assert!(lines.is_empty(), "{lines:?}");
    let mut kinds: Vec<&'static str> = b
        .face_list()
        .iter()
        .map(|&f| surface_kind_name(b.face(f).unwrap().surface.as_ref().unwrap()))
        .collect();
    kinds.sort_unstable();
    let counts = (
        b.face_list().len(),
        b.edge_list().len(),
        b.vertex_list().len(),
    );
    (counts, kinds, volume_of(k, b))
}

/// [`boss_over_a_rounded_hole`] with `boss`, of volume `boss_volume`: one fillet on both chains
/// against the two fillets one after the other.
fn assert_two_chains_as_one_after_the_other(
    boss: fn(&mut Kernel) -> Result<Brep>,
    boss_volume: f64,
) {
    let (front, rim) = (Point3::new(20.0, 0.0, 20.0), Point3::new(20.0, 16.5, 0.0));
    // the two rounds one after the other
    let mut k = Kernel::default();
    let mut apart = boss_over_a_rounded_hole(&mut k, boss);
    let e = pick(&k, &apart, front);
    fillet_edges(&mut k, &mut apart, &[e], 1.0, 1, 1, 1.0).unwrap();
    let e = pick(&k, &apart, rim);
    fillet_edges(&mut k, &mut apart, &[e], 1.0, 1, 1, 1.0).unwrap();
    let (want_counts, want_kinds, want) = sound_counts(&mut k, &mut apart);
    // the block's 6 faces, the boss's side and top, the hole's wall and floor and the two rounds
    assert_eq!(want_counts.0, 12, "{want_kinds:?}");
    // the closed forms: the front round's spandrel along its 40, and the rim round's revolved
    // about the hole's axis at its centroid (Pappus)
    let (a, r) = (1.5, 1.0);
    let centroid = a + r * (10.0 - 3.0 * PI) / (3.0 * (4.0 - PI));
    let closed =
        24000.0 + boss_volume - 13.5 * PI - 40.0 * spandrel(r) - 2.0 * PI * centroid * spandrel(r);
    assert!(
        (want - closed).abs() <= 1e-9 * closed,
        "one after the other {want:.12}, closed form {closed:.12}"
    );
    // the two rounds in one fillet
    let mut k = Kernel::default();
    let mut b = boss_over_a_rounded_hole(&mut k, boss);
    let edges = [pick(&k, &b, front), pick(&k, &b, rim)];
    fillet_edges(&mut k, &mut b, &edges, r, 1, 1, 1.0)
        .expect("two chains clear of each other and of the boss");
    let (counts, kinds, v) = sound_counts(&mut k, &mut b);
    println!(
        "one fillet {counts:?} {kinds:?} {v:.12}; one after the other {want_counts:?} {want:.12}"
    );
    assert_eq!(counts, want_counts);
    assert_eq!(kinds, want_kinds);
    assert!((v - want).abs() <= 1e-9 * want, "volume {v}, want {want}");
}

#[test]
fn a_boss_beside_one_chain_is_not_reached_by_another_chain_s_round() {
    assert_two_chains_as_one_after_the_other(
        |k| create_cylinder(k, Point3::new(20.0, 15.0, 20.0), 2.0, 5.0),
        20.0 * PI,
    );
}

/// The same with a boss leaning 45 degrees, past the angular tolerance (a frustum r 2 to 1, 1
/// tall, as `lean_45`): its footprint is swept down all the same, to find whether a band takes
/// the ground under it, and is refused where one does; the hole's round is not one.
#[test]
fn a_leaning_boss_beside_one_chain_is_not_reached_by_another_chain_s_round() {
    assert_two_chains_as_one_after_the_other(
        |k| create_cone(k, Point3::new(20.0, 15.0, 20.0), 2.0, 1.0, 1.0),
        frustum(2.0, 1.0, 1.0),
    );
}

/// A hole of radius 5 drilled across (along y, clear of the seam) a 20-radius, 60-tall cylinder at mid-height, one of its
/// two rims rounded 2. The other rim is an inner loop of the outer face the round rolls on,
/// so keep features takes it for a cut; its wall is the hole, which the round rolls on too:
/// tangent to it along the rail, crossing it nowhere. Keep features computes no crease
/// there (it was a tangent surface intersection whose only result was the rail, most of the
/// fillet's work), and the body is as before: valid, 5 faces, its volume unchanged.
#[test]
fn a_cut_whose_wall_the_round_rolls_on_gets_no_crease() {
    use solidcore::math::Vec3;
    use solidcore::topology::proto_topology::p1::api_transform::{api_rotate, TransformObject};
    let mut k = fork_kernel();
    let body = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 20.0, 60.0).unwrap();
    let mut drill = create_cylinder(&mut k, Point3::new(0.0, 0.0, 5.0), 5.0, 50.0).unwrap();
    let mid = Point3::new(0.0, 0.0, 30.0);
    api_rotate(
        &mut k,
        Some(TransformObject::Brep(&mut drill)),
        mid,
        Vec3::new(1.0, 0.0, 0.0),
        90.0,
    )
    .unwrap();
    let mut b = boolean_difference(&mut k, body, drill).unwrap();
    // the near rim, 45 degrees round from the drill's seam
    let c = 5.0 * 0.5f64.sqrt();
    let e = pick(&k, &b, Point3::new(c, (400.0 - c * c).sqrt(), 30.0 + c));
    k.work_counters.reset();
    fillet_edges(&mut k, &mut b, &[e], 2.0, 1, 1, 1.0).unwrap();
    let creases = k.work_counters.keep_feature_creases();
    assert!(solidcore::topology::brep::p2::is_manifold_solid(&b).unwrap());
    let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "{lines:?}");
    let v = volume_of(&k, &mut b);
    // SolidCraft's measured volume of the same part before the change, at its accuracy
    let want = 72235.52478404697;
    println!(
        "volume {v:.17}; {} faces; {creases} creases",
        b.face_list().len()
    );
    assert!((v - want).abs() <= 1e-6 * want, "volume {v}, want {want}");
    assert_eq!(b.face_list().len(), 5);
    assert_eq!(creases, 0);
}

// ---- A boss on a curved face: the island of a groove cut into a cylinder (#26006) ----

/// tangency-labs/solidcraft#26006: a cylinder r 10, 40 long about x, with a thin racetrack
/// groove 1 wide cut down to r 9.8 into its top, its walls upright (along z). The racetrack's
/// straights run x 10 to 30 at y = +-2, its ends are half circles r 2 about (10, 0) and (30, 0);
/// the groove takes 0.5 either side of it, so its outer walls are at y = +-2.5 (ends r 2.5) and
/// the island it leaves in the middle at y = +-1.5 (ends r 1.5).
fn grooved_cylinder(k: &mut Kernel) -> Brep {
    use solidcore::math::Vec3;
    use solidcore::topology::proto_topology::p1::api_transform::{api_rotate, TransformObject};
    let along_x = |k: &mut Kernel, r: f64| {
        let mut c = create_cylinder(k, Point3::new(0.0, 0.0, 0.0), r, 40.0).unwrap();
        api_rotate(
            k,
            Some(TransformObject::Brep(&mut c)),
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            90.0,
        )
        .unwrap();
        c
    };
    // a racetrack prism of half width w, from z 0 to 12, above the axis
    let racetrack = |k: &mut Kernel, w: f64| {
        let middle = create_box(k, Point3::new(10.0, -w, 0.0), 20.0, 2.0 * w, 12.0).unwrap();
        let near = create_cylinder(k, Point3::new(10.0, 0.0, 0.0), w, 12.0).unwrap();
        let far = create_cylinder(k, Point3::new(30.0, 0.0, 0.0), w, 12.0).unwrap();
        let joined = boolean_union(k, middle, near).unwrap();
        boolean_union(k, joined, far).unwrap()
    };
    let body = along_x(k, 10.0);
    let floor = along_x(k, 9.8);
    let outer = racetrack(k, 2.5);
    let inner = racetrack(k, 1.5);
    let ring = boolean_difference(k, outer, inner).unwrap();
    let groove = boolean_difference(k, ring, floor).unwrap();
    boolean_difference(k, body, groove).unwrap()
}

/// The groove's outer floor loop chamfered 0.1, or only its straight edges; the volume before
/// and after, the body checked valid.
fn chamfered_groove(all_round: bool) -> (f64, f64) {
    // SolidCraft's kernel: every fix on
    let mut k = Kernel {
        fixes: UpstreamFixes::all(),
        ..Kernel::default()
    };
    let mut b = grooved_cylinder(&mut k);
    let before = volume_of(&k, &mut b);
    // the outer floor edges, on r 9.8: the straights at y = +-2.5; the near end's arc through
    // its tip at x 7.5, the far end's in two halves (the end cylinder's seam is at its tip),
    // picked 45 degrees round
    let on_floor = |y: f64| (9.8f64 * 9.8 - y * y).sqrt();
    let mut edges = vec![
        pick(&k, &b, Point3::new(20.0, 2.5, on_floor(2.5))),
        pick(&k, &b, Point3::new(20.0, -2.5, on_floor(2.5))),
    ];
    if all_round {
        let c = 2.5 * 0.5f64.sqrt();
        edges.push(pick(&k, &b, Point3::new(7.5, 0.0, 9.8)));
        edges.push(pick(&k, &b, Point3::new(30.0 + c, c, on_floor(c))));
        edges.push(pick(&k, &b, Point3::new(30.0 + c, -c, on_floor(c))));
    }
    fillet_edges(&mut k, &mut b, &edges, 0.1, 0, 1, 1.0).unwrap();
    assert!(solidcore::topology::brep::p2::is_manifold_solid(&b).unwrap());
    let lines = check_brep(&mut k, &mut b, CheckLevel::Level2)
        .unwrap()
        .lines();
    assert!(lines.is_empty(), "{lines:?}");
    (before, volume_of(&k, &mut b))
}

/// The island is a boss on the groove's floor, a cylinder, so its walls can't be continued down
/// along a plane's normal. The band of a chamfer 0.1 on the outer loop stops about 0.87 short of
/// it, which the boxes of the end arcs' chamfers don't show (they span the island's ends), so the
/// loop was refused as "a kept boss's walls are not upright". It chamfers, as its straights do
/// alone, into one valid solid.
///
/// The chamfer is the chord between the contacts of a round r 0.1, and it fills the concave
/// corner between the floor and the wall. On a straight (y = 2.5) the round's centre is 0.1 off
/// both, at y = 2.4 on r 9.9: it touches the wall at that height and the floor on the radius
/// through it. The section filled is the triangle of the edge and the two contacts less the
/// floor's circular segment, which bulges into it; the same along all 20 of each straight.
/// Round each end the section turns a half turn about the end's axis (Pappus): its angle
/// between floor and wall opens from the straights' 75.2 degrees to 90 at the tip, where the
/// floor runs straight along x and the legs are 0.1, so its area lies between that tip's
/// ½ 0.1² and the straights', its centroid r 2.5 less a third of a leg (0.1 to the straights').
#[test]
fn a_groove_floor_loop_on_a_cylinder_chamfers_clear_of_its_island() {
    let (before, straights) = chamfered_groove(false);
    let (again, loop_) = chamfered_groove(true);
    assert!((before - again).abs() <= 1e-9 * before, "{before} {again}");
    let (r, floor, wall) = (0.1f64, 9.8f64, 2.5f64);
    let edge = (wall, (floor * floor - wall * wall).sqrt());
    let centre_z = ((floor + r) * (floor + r) - (wall - r) * (wall - r)).sqrt();
    let on_wall = (wall, centre_z);
    let on_floor = (
        (wall - r) * floor / (floor + r),
        centre_z * floor / (floor + r),
    );
    let triangle = 0.5
        * ((on_wall.0 - edge.0) * (on_floor.1 - edge.1)
            - (on_wall.1 - edge.1) * (on_floor.0 - edge.0))
            .abs();
    let chord = det::hypot(on_floor.0 - edge.0, on_floor.1 - edge.1);
    let phi = 2.0 * det::asin(chord / (2.0 * floor));
    let straight = triangle - 0.5 * floor * floor * (phi - det::sin(phi));
    let leg = on_wall.1 - edge.1;
    let (lo, hi) = (
        2.0 * PI * 0.5 * r * r * (wall - leg / 3.0),
        2.0 * PI * straight * (wall - r / 3.0),
    );
    let want = 2.0 * 20.0 * straight;
    println!(
        "before {before:.12}; straights add {:.12}, the loop {:.12}; the straight runs {want:.12}, \
         the ends {:.12} in [{lo:.12}, {hi:.12}]",
        straights - before,
        loop_ - before,
        loop_ - before - want
    );
    // the straights alone run out past their ends, round the end walls a little
    assert!(
        straights - before > want,
        "the straights add {}",
        straights - before
    );
    let ends = loop_ - before - want;
    assert!(
        (lo..=hi).contains(&ends),
        "the ends add {ends}, not in [{lo}, {hi}]"
    );
}

// ---- A row of kept bosses (#28666) ----

/// Four cylinder bosses as `cylinder_boss`'s, at x 8, 16, 24 and 32: each in the round r 8's band.
fn four_cylinder_bosses(k: &mut Kernel, mut block: Brep) -> Result<Brep> {
    for x in [8.0, 16.0, 24.0, 32.0] {
        let c = create_cylinder(k, Point3::new(x, 4.0, 20.0), 2.0, 5.0)?;
        block = boolean_union(k, block, c)?;
    }
    Ok(block)
}

/// Keep features imprints the kept sheet's lamina edges on the target faces they lie on, leaving
/// out those along a kept boss's creases or rim: whether an edge lies along them is decided once
/// per sheet edge, not again for each target face (4868 drops when it was). The part is
/// unchanged: its volume as before, bit for bit, and its four columns' closed form.
#[test]
fn kept_bosses_test_each_sheet_edge_along_their_creases_once() {
    let (k, mut b) = rounded_body(four_cylinder_bosses, 8.0).unwrap();
    let drops = k.work_counters.keep_feature_edge_drops();
    println!(
        "volume {:.17}; {} faces; {drops} edge drops",
        volume_of(&k, &mut b),
        b.face_list().len()
    );
    let v = assert_pinned(
        four_cylinder_bosses,
        8.0,
        23760.804078728223,
        23760.804078728223,
        15,
    );
    let want = featured_rounded(true, 8.0) + 60.0 * PI + 4.0 * column_under_footprint();
    assert_near_closed_form(v, want);
    assert_eq!(drops, 864);
}

// ---- A boss on a curved face that the band only touches ----

/// A tube of bore 35, outer radius 45, 40 tall about z, with a lug in its bore from z 30 to
/// `top`, its inner face on radius 32 and its sides at x = +-6: about +y, clear of the seams, so
/// its footprint is an inner loop of the bore. Its bore's top rim blended by 2.5 (a chamfer, or a
/// round), whose foot is the bore's circle at z = 37.5; the volume, checked valid.
fn mouth_over_a_lug(top: f64, round: bool) -> Result<f64> {
    use solidcore::boolean::api_brep::boolean_intersection;
    let mut k = Kernel {
        fixes: UpstreamFixes::all(),
        ..Kernel::default()
    };
    let k = &mut k;
    let outer = create_cylinder(k, Point3::new(0.0, 0.0, 0.0), 45.0, 40.0)?;
    let bore = create_cylinder(k, Point3::new(0.0, 0.0, -1.0), 35.0, 42.0)?;
    let tube = boolean_difference(k, outer, bore)?;
    let within = create_cylinder(k, Point3::new(0.0, 0.0, 30.0), 40.0, top - 30.0)?;
    let inner = create_cylinder(k, Point3::new(0.0, 0.0, 29.0), 32.0, 12.0)?;
    let ring = boolean_difference(k, within, inner)?;
    let sector = create_box(k, Point3::new(-6.0, 20.0, 25.0), 12.0, 25.0, 20.0)?;
    let lug = boolean_intersection(k, ring, sector)?;
    let mut b = boolean_union(k, tube, lug)?;
    let c = 35.0 * 0.5f64.sqrt();
    let rim = pick(k, &b, Point3::new(-c, -c, 40.0));
    fillet_edges(k, &mut b, &[rim], 2.5, u32::from(round), 1, 1.0)?;
    assert!(solidcore::topology::brep::p2::is_manifold_solid(&b)?);
    let lines = check_brep(k, &mut b, CheckLevel::Level2)?.lines();
    assert!(lines.is_empty(), "{lines:?}");
    Ok(volume_of(k, &mut b))
}

/// The lug's top at z = 37.5 meets the bore on the blend's foot along its whole width: the band
/// ends there and takes nothing under the lug. It was refused as a kept boss on a curved face, though
/// the same lug across the bore's seam, its footprint then in the bore's outer loop, built.
///
/// The tube is 40 pi (45^2 - 35^2). The chamfer takes a triangle of area 2.5^2 / 2 whose centroid is
/// 2.5 / 3 outside the bore, once round (Pappus). The round takes the 2.5 square, centroid 1.25
/// outside, less the quarter disc about (37.5, 37.5), centroid 4 (2.5) / (3 pi) inside that. The lug adds
/// 7.5 times the area between the circles of radius 35 and 32 for |x| < 6, where the area under a
/// circle of radius R is 6 sqrt(R^2 - 36) + R^2 asin(6 / R).
#[test]
fn a_lug_on_the_foot_of_its_bores_blend_is_no_boss_in_the_band() {
    let under = |r: f64| 6.0 * (r * r - 36.0).sqrt() + r * r * det::asin(6.0 / r);
    let plain = 40.0 * PI * (45.0 * 45.0 - 35.0 * 35.0);
    let chamfer = 2.0 * PI * (35.0 + 2.5 / 3.0) * 3.125;
    let disc = PI * 6.25 / 4.0;
    let round = 2.0 * PI * (6.25 * 36.25 - disc * (37.5 - 10.0 / (3.0 * PI)));
    // 37.4 stands clear of the band, 37.5 touches its foot
    for top in [37.4, 37.5] {
        let lug = (top - 30.0) * (under(35.0) - under(32.0));
        for (is_round, takes) in [(false, chamfer), (true, round)] {
            let v = mouth_over_a_lug(top, is_round).unwrap();
            let want = plain + lug - takes;
            assert!(
                (v - want).abs() <= 1e-6 * want,
                "top {top}, round {is_round}: {v}, want {want}"
            );
        }
    }
    // a lug that rises 0.1 into the band is still refused
    for is_round in [false, true] {
        let e = mouth_over_a_lug(37.6, is_round);
        assert!(e.is_err(), "round {is_round}: {e:?}");
    }
}
