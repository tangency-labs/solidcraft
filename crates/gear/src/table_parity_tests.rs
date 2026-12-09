//! The plain-number functions give what the preset tables gave.
//!
//! The tables of standards left solidcore for the application (belts, chains, keys, splines,
//! basic racks, bearings): every gear is now made from plain numbers. Each fixture here copies a
//! preset's plain numbers and what the old table path made of them, and checks that the function
//! taking the numbers makes the same outline points within 1e-9, or the same values.
//!
//! Where the expected literals come from: printed, before the tables were moved, by the old table
//! path of solidcore at gearport-teeth e13bdea85b (`pulley::belt_by_id` and `Pulley::outline`,
//! `sprocket::chain_by_id` and `Sprocket::outline`, `tooth_width` and `chamfer_profile`,
//! `hub::din6885` and the keyway of `Bore::outline`, `plan::extras::Spline` by its
//! `SplineStandard`), run verbatim on those presets. The rack and bearing literals are the
//! entries of `involute::BasicRack::STANDARDS` and `hub::BEARINGS` themselves.
//!
//! Not upstream: SolidCraft's gear library.

use crate::geom::{Seg, V2};
use crate::hub::{Bore, BoreKind, Hardware, key_seat};
use crate::involute::BasicRack;
use crate::plan::extras::{Spline, SplineForm, SplineStandard};
use crate::pulley::{Belt, Groove, Pulley};
use crate::sprocket::{Chain, Sprocket, chamfer_profile, tooth_width};
use solidcraft_feature_shaft_spline::TeethFailure;

/// How far a value may stray from the old one.
const TOL: f64 = 1e-9;

/// A segment of an outline as the fixtures write it.
enum F {
    /// A straight line.
    Line([f64; 2], [f64; 2]),
    /// An arc: centre, start, end, counter-clockwise.
    Arc([f64; 2], [f64; 2], [f64; 2], bool),
    /// A fit point spline.
    Spline(&'static [[f64; 2]]),
}

fn near(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() <= TOL, "{what}: {got} against {want}");
}

fn near_point(got: V2, want: [f64; 2], what: &str) {
    near(got.x, want[0], what);
    near(got.y, want[1], what);
}

fn near_points(got: &[V2], want: &[[f64; 2]], what: &str) {
    assert_eq!(got.len(), want.len(), "{what}: count");
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        near_point(*g, *w, &format!("{what} point {i}"));
    }
}

fn near_segs(got: &[Seg], want: &[F], what: &str) {
    assert!(got.len() >= want.len(), "{what}: {} segments", got.len());
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        near_seg(g, w, 0.0, &format!("{what} segment {i}"));
    }
}

/// `got` the same as `want` turned `turn` radians about the origin.
fn near_seg(got: &Seg, want: &F, turn: f64, what: &str) {
    let r = |p: &[f64; 2]| {
        let q = V2::new(p[0], p[1]).rot(turn);
        [q.x, q.y]
    };
    match (got, want) {
        (Seg::Line(a, b), F::Line(wa, wb)) => {
            near_point(*a, r(wa), what);
            near_point(*b, r(wb), what);
        }
        (Seg::Arc { c, a, b, ccw }, F::Arc(wc, wa, wb, wccw)) => {
            near_point(*c, r(wc), what);
            near_point(*a, r(wa), what);
            near_point(*b, r(wb), what);
            assert_eq!(ccw, wccw, "{what}: direction");
        }
        (Seg::Spline(p), F::Spline(wp)) => {
            assert_eq!(p.len(), wp.len(), "{what}: count");
            for (i, (g, w)) in p.iter().zip(wp.iter()).enumerate() {
                near_point(*g, r(w), &format!("{what} point {i}"));
            }
        }
        _ => panic!("{what}: another kind of segment"),
    }
}

/// The whole outline of `teeth` repeats, segment by segment (arc directions and fit points
/// too): each repeat is the first one, `first`, turned by its share of the turn.
fn near_repeats(got: &[Seg], first: &[F], teeth: u32, what: &str) {
    assert_eq!(got.len(), first.len() * teeth as usize, "{what}: segments");
    for (i, g) in got.iter().enumerate() {
        let k = i / first.len();
        near_seg(g, &first[i % first.len()], std::f64::consts::TAU * k as f64 / f64::from(teeth), &format!("{what} segment {i}"));
    }
}

/// The count of points of every segment and their sums, the fixtures' digest of a whole outline.
fn digest(segs: &[Seg]) -> (usize, [f64; 2]) {
    let mut n = 0;
    let mut sum = [0.0, 0.0];
    for s in segs {
        let pts: Vec<V2> = match s {
            Seg::Line(a, b) => vec![*a, *b],
            Seg::Arc { c, a, b, .. } => vec![*c, *a, *b],
            Seg::Spline(p) => p.clone(),
            Seg::Circle(c, _) => vec![*c],
        };
        for q in pts {
            n += 1;
            sum[0] += q.x;
            sum[1] += q.y;
        }
    }
    (n, sum)
}

struct PulleyCase {
    pitch: f64,
    pld: f64,
    groove: Groove,
    teeth: u32,
    pitch_diameter: f64,
    outside_diameter: f64,
    land: f64,
    profile: &'static [[f64; 2]],
    segs: usize,
    points: usize,
    sum: [f64; 2],
    first: &'static [F],
}

struct SprocketCase {
    /// Pitch, roller diameter, inner width, transverse pitch.
    chain: [f64; 4],
    teeth: u32,
    /// Pitch diameter, seating radius, seating angle, flank radius, the tip diameter's range
    /// (low, high), tip diameter, root diameter, caliper diameter, shroud diameter.
    values: [f64; 10],
    ra: f64,
    pointed: bool,
    r_min: f64,
    segs: usize,
    points: usize,
    sum: [f64; 2],
    first: &'static [F],
    /// Tooth width for one and for two strands.
    widths: [f64; 2],
    /// The duplex chamfer profile.
    chamfer: &'static [[f64; 2]],
}

struct KeyCase {
    diameter: f64,
    width: f64,
    depth: f64,
    segs: &'static [F],
}

struct SplineCase {
    /// Reference offset, shaft addendum and dedendum, hub addendum and dedendum, root radius.
    form: [f64; 6],
    module: f64,
    teeth: u32,
    reference_diameter: f64,
    /// Reference diameter, shift, shaft tip and root diameters, hub tip and root diameters,
    /// rack addendum, dedendum and root radius.
    values: [f64; 9],
}

#[test]
fn pulleys_from_numbers_match_the_belt_table() -> crate::Result<()> {
    for c in PULLEYS {
        let what = format!("pulley of pitch {} and {} teeth", c.pitch, c.teeth);
        let pulley = Pulley::new(Belt::new(c.pitch, c.pld, c.groove)?, c.teeth)?;
        near(pulley.pitch_diameter(), c.pitch_diameter, &what);
        near(pulley.outside_diameter(), c.outside_diameter, &what);
        near(pulley.land(), c.land, &what);
        near_points(&pulley.belt.groove.profile(), c.profile, &what);
        let o = pulley.outline(0.0);
        assert_eq!(o.segs.len(), c.segs, "{what}: segments");
        let (n, sum) = digest(&o.segs);
        assert_eq!(n, c.points, "{what}: points");
        near(sum[0], c.sum[0], &what);
        near(sum[1], c.sum[1], &what);
        near_repeats(&o.segs, c.first, c.teeth, &what);
    }
    Ok(())
}

#[test]
fn sprockets_from_numbers_match_the_chain_table() -> crate::Result<()> {
    for c in SPROCKETS {
        let [pitch, roller, inner_width, strand_pitch] = c.chain;
        let what = format!("sprocket of pitch {pitch} and {} teeth", c.teeth);
        let chain = Chain::new(pitch, roller, inner_width, strand_pitch)?;
        let s = Sprocket::new(c.teeth, chain.pitch, chain.roller)?;
        let (lo, hi) = s.tip_diameter_range();
        let got = [
            s.pitch_diameter(),
            s.seating_radius(),
            s.seating_angle(),
            s.flank_radius(),
            lo,
            hi,
            s.tip_diameter(),
            s.root_diameter(),
            s.caliper_diameter(),
            s.shroud_diameter(),
        ];
        for (g, w) in got.iter().zip(c.values) {
            near(*g, w, &what);
        }
        let t = s.outline(0.0, s.tip_diameter() / 2.0);
        near(t.ra, c.ra, &what);
        assert_eq!(t.pointed, c.pointed, "{what}: pointed");
        near(t.r_min, c.r_min, &what);
        assert_eq!(t.outline.segs.len(), c.segs, "{what}: segments");
        let (n, sum) = digest(&t.outline.segs);
        assert_eq!(n, c.points, "{what}: points");
        near(sum[0], c.sum[0], &what);
        near(sum[1], c.sum[1], &what);
        near_repeats(&t.outline.segs, c.first, c.teeth, &what);
        let w1 = tooth_width(chain.pitch, chain.inner_width, 1);
        let w2 = tooth_width(chain.pitch, chain.inner_width, 2);
        near(w1, c.widths[0], &what);
        near(w2, c.widths[1], &what);
        let profile = chamfer_profile(chain.pitch, t.ra, w2, 2, chain.strand_pitch, 0.35 * t.r_min);
        near_points(&profile, c.chamfer, &what);
    }
    Ok(())
}

#[test]
fn key_seats_from_numbers_match_the_key_table() -> crate::Result<()> {
    for c in KEYS {
        let what = format!("key seat in a bore of {}", c.diameter);
        let seat = key_seat(c.diameter, c.width, c.depth)?;
        assert_eq!(seat.segs.len(), c.segs.len(), "{what}");
        near_segs(&seat.segs, c.segs, &what);
        // A bore with no key size still takes the table's (kept for the app PR).
        let bore = Bore { kind: BoreKind::Keyway, diameter: c.diameter, ..Bore::default() };
        let Some(outline) = bore.outline() else { panic!("{what}: no keyway") };
        near_segs(&outline.segs, c.segs, &what);
        assert_eq!(outline.segs.len(), c.segs.len(), "{what}");
    }
    Ok(())
}

#[test]
fn splines_from_numbers_match_the_standards() -> crate::Result<()> {
    for c in SPLINES {
        let what = format!("spline of module {} and {} teeth", c.module, c.teeth);
        let [offset, shaft_addendum, shaft_dedendum, hub_addendum, hub_dedendum, root_radius] = c.form;
        let form = SplineForm::new(offset, shaft_addendum, shaft_dedendum, hub_addendum, hub_dedendum, root_radius)?;
        let (m, z, db) = (c.module, c.teeth, c.reference_diameter);
        let (da, df) = form.shaft_diameters(m, z, db);
        let (di, de) = form.hub_diameters(m, z, db);
        let rack = form.rack();
        let got = [form.reference_diameter(m, z, db), form.shift(m, z, db), da, df, di, de, rack.addendum, rack.dedendum, rack.root_radius];
        for (g, w) in got.iter().zip(c.values) {
            near(*g, w, &what);
        }
        // The standard's name still gives these numbers (kept for the app PR).
        let standard = if offset == 1.1 { SplineStandard::Din5480 } else { SplineStandard::AnsiB92 };
        let fillet_root = root_radius > 0.16;
        assert_eq!(standard.form(fillet_root), form, "{what}");
        let spline =
            Spline { standard, module: m, teeth: z, pressure_angle: 30f64.to_radians(), reference_diameter: db, fillet_root, clearance: 0.0 };
        near(spline.reference_diameter(), c.values[0], &what);
        near(spline.shift(), c.values[1], &what);
    }
    Ok(())
}

#[test]
fn racks_from_numbers_match_the_rack_table() -> crate::Result<()> {
    // (name, addendum, dedendum, root radius) as `BasicRack::STANDARDS` held them.
    for (name, addendum, dedendum, root_radius) in
        [("iso53_a", 1.0, 1.25, 0.38), ("iso53_d", 1.0, 1.4, 0.39), ("stub", 0.8, 1.0, 0.3), ("print_fdm", 1.0, 1.3, 0.38)]
    {
        let rack = BasicRack::new(addendum, dedendum, root_radius)?;
        assert_eq!(Some(rack), BasicRack::standard(name), "{name}");
    }
    Ok(())
}

#[test]
fn bearing_pockets_from_numbers_match_the_bearing_table() -> crate::Result<()> {
    // (name, outside diameter, width) as `hub::BEARINGS` held them.
    for (name, od, width) in [("608", 22.0, 7.0), ("6001", 28.0, 8.0), ("MR105", 10.0, 4.0)] {
        let mut by_numbers = Hardware::default();
        by_numbers.set_bearing_size(od, width)?;
        let mut by_name = Hardware::default();
        assert!(by_name.set_bearing(name), "{name}");
        assert_eq!(by_numbers, by_name, "{name}");
    }
    Ok(())
}

/// The `what` of an out-of-range refusal.
fn refused<T>(r: &crate::Result<T>) -> Option<&'static str> {
    match r.as_ref().err().and_then(crate::Error::teeth_failure) {
        Some(TeethFailure::OutOfRange { what, .. }) => Some(*what),
        _ => None,
    }
}

#[test]
fn numbers_that_make_no_gear_are_refused_up_front() {
    let groove = Groove::Curvilinear { depth: 0.75, tip_r: 0.555, flank_r: 1.0, fillet_r: 0.15 };
    assert_eq!(refused(&Belt::new(-2.0, 0.254, groove)), Some("belt pitch"));
    assert_eq!(refused(&Belt::new(2.0, f64::NAN, groove)), Some("pitch line differential"));
    let shallow_flank = Groove::Curvilinear { depth: 0.75, tip_r: 0.555, flank_r: 0.7, fillet_r: 0.15 };
    assert_eq!(refused(&Belt::new(2.0, 0.254, shallow_flank)), Some("groove flank radius"));
    let rounds = Groove::Trapezoid { bottom_width: 1.0, depth: 0.5, half_angle: 20.0, root_r: 0.3, tip_r: 0.3 };
    assert_eq!(refused(&rounds.checked()), Some("groove tip radius"));
    // Root fillets that would cross the groove's middle (a 0.2 mm bottom, vertical flanks),
    // and the same groove with fillets that stay on their own side.
    let crossing = Groove::Trapezoid { bottom_width: 0.2, depth: 1.0, half_angle: 0.0, root_r: 0.5, tip_r: 0.0 };
    assert_eq!(refused(&crossing.checked()), Some("groove root radius"));
    assert!(Groove::Trapezoid { bottom_width: 0.2, depth: 1.0, half_angle: 0.0, root_r: 0.1, tip_r: 0.0 }.checked().is_ok());
    // Grooves 12 mm wide at a 10 mm pitch overlap; 8 mm wide leave a land.
    let wide =
        |w: f64| Belt { pitch: 10.0, pld: 0.0, groove: Groove::Trapezoid { bottom_width: w, depth: 2.0, half_angle: 0.0, root_r: 0.0, tip_r: 0.0 } };
    assert_eq!(refused(&Pulley::new(wide(12.0), 20)), Some("groove width at the outside circle"));
    assert!(Pulley::new(wide(8.0), 20).is_ok_and(|p| p.land() > 0.0));
    let belt = Belt { pitch: 2.0, pld: 0.254, groove };
    assert_eq!(refused(&Pulley::new(belt, 2)), Some("teeth"));
    assert_eq!(refused(&Sprocket::new(17, 12.7, 12.7)), Some("roller diameter"));
    // Six teeth at 12.7 mm: a 12.5 mm roller's seats reach past the half pitch, no tooth left
    // between them; an 8.51 mm roller's leave one (its tip is lowered where it would point).
    let thin = Sprocket::new(6, 12.7, 12.5);
    assert!(
        matches!(
            thin.as_ref().err().and_then(crate::Error::teeth_failure),
            Some(TeethFailure::Invalid(solidcraft_feature_shaft_spline::Why::ToothThickness))
        ),
        "{thin:?}"
    );
    let six = Sprocket::new(6, 12.7, 8.51).unwrap_or_else(|e| panic!("{e}"));
    let t = six.outline(0.0, six.tip_diameter() / 2.0);
    assert!(t.ra > t.r_min && t.ra.is_finite());
    assert_eq!(refused(&Chain::new(12.7, 8.51, 7.75, 7.0)), Some("strand pitch"));
    assert_eq!(refused(&key_seat(20.0, 20.0, 2.8)), Some("key width"));
    assert_eq!(refused(&key_seat(20.0, 6.0, 0.0)), Some("key depth"));
    assert_eq!(refused(&BasicRack::new(1.0, -1.25, 0.38)), Some("dedendum"));
    assert_eq!(refused(&SplineForm::new(1.1, 0.45, 0.6, 0.45, 0.55, -0.1)), Some("root radius"));
    assert_eq!(refused(&Hardware::default().set_bearing_size(22.0, f64::INFINITY)), Some("bearing width"));
}

/// Pulleys: `pulley::BELTS` by name, then `Pulley { belt, teeth }.outline(0.0)`.
const PULLEYS: &[PulleyCase] = &[
    // "gt2_2" (GT2 2 mm), 20 teeth.
    PulleyCase {
        pitch: 2.0,
        pld: 0.254,
        groove: Groove::Curvilinear { depth: 0.75, tip_r: 0.555, flank_r: 1.0, fillet_r: 0.15 },
        teeth: 20,
        pitch_diameter: 12.732395447351628,
        outside_diameter: 12.224395447351629,
        land: 0.4398526964005438,
        profile: &[
            [-0.7401754250991379, 0.0],
            [-0.6709090441232528, -0.01695050369691911],
            [-0.6172973304380869, -0.06397108711328625],
            [-0.5914568913905547, -0.1304347826086957],
            [-0.5809767753486681, -0.19412513033229034],
            [-0.5664096224133679, -0.2570066958405009],
            [-0.5478161236152417, -0.31881749609294785],
            [-0.525273744922369, -0.3793000091712825],
            [-0.49887640449438214, -0.4382022471910112],
            [-0.43258484431982525, -0.5427000898256896],
            [-0.3447860545674162, -0.6299109984535165],
            [-0.23984521065339448, -0.6954990258997802],
            [-0.1229797557031685, -0.7362032702111001],
            [3.3983948676339056e-17, -0.75],
            [0.1229797557031685, -0.7362032702111001],
            [0.23984521065339448, -0.6954990258997802],
            [0.3447860545674162, -0.6299109984535165],
            [0.43258484431982525, -0.5427000898256896],
            [0.49887640449438214, -0.4382022471910112],
            [0.525273744922369, -0.3793000091712825],
            [0.5478161236152417, -0.31881749609294785],
            [0.5664096224133679, -0.2570066958405009],
            [0.5809767753486681, -0.19412513033229034],
            [0.5914568913905547, -0.1304347826086957],
            [0.6172973304380869, -0.06397108711328625],
            [0.6709090441232528, -0.01695050369691911],
            [0.7401754250991379, 0.0],
        ],
        segs: 60,
        points: 460,
        sum: [-1.3500311979441904e-13, -5.129230373768223e-14],
        first: &[
            F::Spline(&[
                [6.06743555356088, -0.7383676704008557],
                [6.017407327899485, -0.6097987351299299],
                [5.891358155592371, -0.5616781129962221],
                [5.770126845534406, -0.5185466688652693],
                [5.6551064743719905, -0.4625964015056885],
                [5.555554751907573, -0.39384678749396085],
                [5.473566630968957, -0.3090891034827652],
                [5.41252888777587, -0.21249899171594808],
                [5.37490630882416, -0.10815976629790774],
                [5.3621977236758145, 2.9813932806511127e-17],
            ]),
            F::Spline(&[
                [5.3621977236758145, 2.9813932806511127e-17],
                [5.37490630882416, 0.10815976629790774],
                [5.41252888777587, 0.21249899171594808],
                [5.473566630968957, 0.3090891034827652],
                [5.555554751907573, 0.39384678749396085],
                [5.6551064743719905, 0.4625964015056885],
                [5.770126845534406, 0.5185466688652693],
                [5.891358155592371, 0.5616781129962221],
                [6.017407327899485, 0.6097987351299299],
                [6.06743555356088, 0.7383676704008532],
            ]),
            F::Arc([0.0, 0.0], [6.06743555356088, 0.7383676704008532], [5.998642278665871, 1.172711313968675], true),
        ],
    },
    // "htd_5m" (HTD 5M), 30 teeth.
    PulleyCase {
        pitch: 5.0,
        pld: 0.5715,
        groove: Groove::Curvilinear { depth: 2.06, tip_r: 1.49, flank_r: 3.0, fillet_r: 0.43 },
        teeth: 30,
        pitch_diameter: 47.7464829275686,
        outside_diameter: 46.6034829275686,
        land: 0.8709948359005715,
        profile: &[
            [-2.0046552419988286, 0.0],
            [-1.8054419412512184, -0.04893037275946255],
            [-1.6515662268488336, -0.1845857636965479],
            [-1.578047615369987, -0.37609329446064144],
            [-1.5543297965134346, -0.5311006033683274],
            [-1.522544844184632, -0.6846568391634613],
            [-1.482779601232967, -0.8363424554858737],
            [-1.4351427142585285, -0.9857430168820733],
            [-1.3797643367678578, -1.1324503311258278],
            [-1.2093620525695672, -1.4403697063919008],
            [-0.9714938711844723, -1.6997343308278314],
            [-0.6794295907141771, -1.8960751981927595],
            [-0.3494624119220753, -2.0184391677435425],
            [9.123618653647781e-17, -2.06],
            [0.3494624119220753, -2.0184391677435425],
            [0.6794295907141771, -1.8960751981927595],
            [0.9714938711844723, -1.6997343308278314],
            [1.2093620525695672, -1.4403697063919008],
            [1.3797643367678578, -1.1324503311258278],
            [1.4351427142585285, -0.9857430168820733],
            [1.482779601232967, -0.8363424554858737],
            [1.522544844184632, -0.6846568391634613],
            [1.5543297965134346, -0.5311006033683274],
            [1.578047615369987, -0.37609329446064144],
            [1.6515662268488336, -0.1845857636965479],
            [1.8054419412512184, -0.04893037275946255],
            [2.0046552419988286, 0.0],
        ],
        segs: 90,
        points: 750,
        sum: [-1.4814816040598089e-12, -1.7079671010833408e-12],
        first: &[
            F::Spline(&[
                [23.21556411327815, -2.0021833450801036],
                [23.183049161285055, -1.7998486659517126],
                [23.059114309027606, -1.637111769335871],
                [22.87309618916612, -1.551391215898687],
                [22.568821488869478, -1.476757773232842],
                [22.27368655329737, -1.373562524096613],
                [21.83193527969886, -1.1340974640454209],
                [21.58323539115681, -0.9003678260679792],
                [21.39656754892737, -0.6240556049519623],
                [21.280908842184644, -0.31917937790719403],
                [21.2417414637843, 8.317041408950205e-17],
            ]),
            F::Spline(&[
                [21.2417414637843, 8.317041408950205e-17],
                [21.280908842184644, 0.31917937790719403],
                [21.39656754892737, 0.6240556049519623],
                [21.58323539115681, 0.9003678260679792],
                [21.83193527969886, 1.1340974640454209],
                [22.130437825918687, 1.3119416746627581],
                [22.41993015153283, 1.4285953249415977],
                [22.720000847697694, 1.5177768856658815],
                [23.059114309027606, 1.637111769335871],
                [23.183049161285055, 1.7998486659517126],
                [23.215564113278152, 2.0021833450800877],
            ]),
            F::Arc([0.0, 0.0], [23.215564113278152, 2.0021833450800877], [23.124525661687624, 2.868356352860483], true),
        ],
    },
    // "t5" (T5), 15 teeth.
    PulleyCase {
        pitch: 5.0,
        pld: 0.43,
        groove: Groove::Trapezoid { bottom_width: 1.78, depth: 1.25, half_angle: 20.0, root_r: 0.4, tip_r: 0.6 },
        teeth: 15,
        pitch_diameter: 23.8732414637843,
        outside_diameter: 23.0132414637843,
        land: 1.2897073896770284,
        profile: &[
            [-1.7650873157585787, 0.0],
            [-1.5274394561350848, -0.04907033587183551],
            [-1.3286631308147494, -0.18825501727875987],
            [-1.2012717432870337, -0.3947879140045987],
            [-1.1474023157228952, -0.542792949836016],
            [-1.0935328881587565, -0.6907979856674331],
            [-1.039663460594618, -0.8388030214988502],
            [-0.9857940330304795, -0.9868080573302674],
            [-0.9008664413453357, -1.1244966551474933],
            [-0.7683488911317788, -1.2172864427521097],
            [-0.6099169847161161, -1.25],
            [0.0, -1.25],
            [0.6099169847161161, -1.25],
            [0.7683488911317788, -1.2172864427521097],
            [0.9008664413453357, -1.1244966551474933],
            [0.9857940330304795, -0.9868080573302674],
            [1.039663460594618, -0.8388030214988502],
            [1.0935328881587565, -0.6907979856674331],
            [1.1474023157228952, -0.542792949836016],
            [1.2012717432870337, -0.3947879140045987],
            [1.3286631308147494, -0.18825501727875987],
            [1.5274394561350848, -0.04907033587183551],
            [1.7650873157585787, 0.0],
        ],
        segs: 45,
        points: 285,
        sum: [-8.881784197001252e-14, -6.45039577307216e-13],
        first: &[
            F::Spline(&[
                [11.371505964314222, -1.7581731345849667],
                [11.35675136170824, -1.5164628533806246],
                [11.242994537227538, -1.3040231154422193],
                [11.051333825035435, -1.157950456759898],
                [10.767017020519518, -1.026336279001656],
                [10.481230283753625, -0.900150235682224],
                [10.26640359268442, -0.6865547216278151],
                [10.25662073189215, 0.0],
            ]),
            F::Spline(&[
                [10.25662073189215, 0.0],
                [10.242215559059902, 0.543405262792999],
                [10.350321698786153, 0.8119981998487465],
                [10.624302601127544, 0.9625637339186852],
                [10.90936395411488, 1.0914658726890494],
                [11.242994537227538, 1.3040231154422193],
                [11.35675136170824, 1.5164628533806246],
                [11.371505964314224, 1.7581731345849558],
            ]),
            F::Arc([0.0, 0.0], [11.371505964314224, 1.7581731345849558], [11.103501058962145, 3.0190370817922676], true),
        ],
    },
    // "xl" (XL (1/5 in)), 12 teeth.
    PulleyCase {
        pitch: 5.08,
        pld: 0.254,
        groove: Groove::Trapezoid { bottom_width: 1.32, depth: 1.65, half_angle: 25.0, root_r: 0.41, tip_r: 0.64 },
        teeth: 12,
        pitch_diameter: 19.40417066176388,
        outside_diameter: 18.896170661763882,
        land: 1.2727407052529456,
        profile: &[
            [-1.8371326028725434, 0.0],
            [-1.6008406685924252, -0.045217584494833596],
            [-1.397937954636554, -0.17448086939324875],
            [-1.2570956191690874, -0.36952431248595236],
            [-1.135418560815304, -0.630461606192886],
            [-1.0137415024615208, -0.8913988998998196],
            [-0.8920644441077376, -1.152336193606753],
            [-0.7703873857539543, -1.4132734873136867],
            [-0.6801602645951086, -1.53822319304495],
            [-0.5501757134671285, -1.6210324849329971],
            [-0.39880119306892786, -1.65],
            [0.0, -1.65],
            [0.39880119306892786, -1.65],
            [0.5501757134671285, -1.6210324849329971],
            [0.6801602645951086, -1.53822319304495],
            [0.7703873857539543, -1.4132734873136867],
            [0.8920644441077376, -1.152336193606753],
            [1.0137415024615208, -0.8913988998998196],
            [1.135418560815304, -0.630461606192886],
            [1.2570956191690874, -0.36952431248595236],
            [1.397937954636554, -0.17448086939324875],
            [1.6008406685924252, -0.045217584494833596],
            [1.8371326028725434, 0.0],
        ],
        segs: 36,
        points: 276,
        sum: [-3.5349501104064984e-13, -1.800781745942004e-13],
        first: &[
            F::Spline(&[
                [9.270036786590461, -1.8255778249327317],
                [9.268219811706196, -1.585567210162885],
                [9.17228000007355, -1.3671208097288812],
                [8.998320219776023, -1.2043684598615156],
                [8.754028691450069, -1.0571044505952474],
                [8.507479557391342, -0.9163374153236149],
                [8.258799702111467, -0.7821005235937082],
                [8.008116482878242, -0.6544247536566078],
                [7.813786211497143, -0.45552309962786536],
                [7.798085330881941, 0.0],
            ]),
            F::Spline(&[
                [7.798085330881941, 0.0],
                [7.7911395866028625, 0.3290573958838869],
                [7.889374765961599, 0.5689330732129494],
                [8.258799702111467, 0.7821005235937082],
                [8.507479557391342, 0.9163374153236149],
                [8.754028691450069, 1.0571044505952474],
                [8.998320219776023, 1.2043684598615156],
                [9.17228000007355, 1.3671208097288812],
                [9.268219811706196, 1.585567210162885],
                [9.270036786590463, 1.825577824932724],
            ]),
            F::Arc([0.0, 0.0], [9.270036786590463, 1.825577824932724], [8.940876263669967, 3.0540216203179518], true),
        ],
    },
    // "mxl" (MXL (0.08 in)), 18 teeth.
    PulleyCase {
        pitch: 2.032,
        pld: 0.254,
        groove: Groove::Trapezoid { bottom_width: 0.84, depth: 0.69, half_angle: 20.0, root_r: 0.25, tip_r: 0.13 },
        teeth: 18,
        pitch_diameter: 11.642502397058328,
        outside_diameter: 11.134502397058327,
        land: 0.41900439077680396,
        profile: &[
            [-0.7621664416109418, 0.0],
            [-0.7106760720258515, -0.010631906105564373],
            [-0.6676078682064455, -0.04078858707706465],
            [-0.6400064009087737, -0.08553738136766305],
            [-0.5999726183425926, -0.1955292949836016],
            [-0.5599388357764117, -0.30552120859954013],
            [-0.5199050532102307, -0.41551312221547865],
            [-0.4798712706440496, -0.5255050358314172],
            [-0.4267915258408347, -0.6115604094671834],
            [-0.34396805695736177, -0.6695540267200685],
            [-0.24494811544757256, -0.69],
            [0.0, -0.69],
            [0.24494811544757256, -0.69],
            [0.34396805695736177, -0.6695540267200685],
            [0.4267915258408347, -0.6115604094671834],
            [0.4798712706440496, -0.5255050358314172],
            [0.5199050532102307, -0.41551312221547865],
            [0.5599388357764117, -0.30552120859954013],
            [0.5999726183425926, -0.1955292949836016],
            [0.6400064009087737, -0.08553738136766305],
            [0.6676078682064455, -0.04078858707706465],
            [0.7106760720258515, -0.010631906105564373],
            [0.7621664416109418, 0.0],
        ],
        segs: 54,
        points: 414,
        sum: [-7.283063041541027e-14, -3.0142555118573e-13],
        first: &[
            F::Spline(&[
                [5.515161669878166, -0.7597879063469438],
                [5.486774722042757, -0.6611294467277797],
                [5.340558535667379, -0.577780872079945],
                [5.235139154985874, -0.5283185732667163],
                [5.12929023546464, -0.48040283857126015],
                [5.02302857220313, -0.43403724714411074],
                [4.941135814785509, -0.37953663411809285],
                [4.888352191986023, -0.30240772783156444],
                [4.872531202454116, -0.21452024301966072],
                [4.877251198529164, 0.0],
            ]),
            F::Spline(&[
                [4.877251198529164, 0.0],
                [4.872531202454116, 0.21452024301966072],
                [4.888352191986023, 0.30240772783156444],
                [4.941135814785509, 0.37953663411809285],
                [5.02302857220313, 0.43403724714411074],
                [5.12929023546464, 0.48040283857126015],
                [5.235139154985874, 0.5283185732667163],
                [5.340558535667379, 0.577780872079945],
                [5.445531612834058, 0.6287859945038633],
                [5.515161669878168, 0.7597879063469402],
            ]),
            F::Arc([0.0, 0.0], [5.515161669878168, 0.7597879063469402], [5.442419492251693, 1.172329295839371], true),
        ],
    },
];

/// Sprockets: `sprocket::CHAINS` by name, then `Sprocket { teeth, pitch, roller }`, its
/// outline at the middle tip diameter, `tooth_width` and a duplex `chamfer_profile`.
const SPROCKETS: &[SprocketCase] = &[
    // "08b" (08B), 17 teeth.
    SprocketCase {
        chain: [12.7, 8.51, 7.75, 13.92],
        teeth: 17,
        values: [
            69.11582762724794,
            4.367986150883503,
            2.1765282436635167,
            25.666159999999998,
            72.11053350960087,
            76.48082762724793,
            74.2956805684244,
            60.60582762724794,
            60.31099169136731,
            55.29179931997416,
        ],
        ra: 37.1478402842122,
        pointed: false,
        r_min: 30.189927662740466,
        segs: 68,
        points: 204,
        sum: [3.197442310920451e-13, 4.4497738826976274e-13],
        first: &[
            F::Arc([20.62135682051196, -26.604930260956728], [36.57487342973696, -6.499282374236412], [32.53106451912118, -3.8692615512115003], true),
            F::Arc([34.55791381362397, 0.0], [32.53106451912118, -3.8692615512115003], [32.53106451912118, 3.8692615512115003], false),
            F::Arc([20.62135682051196, 26.604930260956728], [32.53106451912118, 3.8692615512115003], [36.57487342973696, 6.499282374236403], true),
            F::Arc([0.0, 0.0], [36.57487342973696, 6.499282374236403], [36.452865361098915, 7.151967893309755], true),
        ],
        widths: [7.2075000000000005, 7.0525],
        chamfer: &[
            [0.0, -1.0],
            [30.88608342211671, -1.0],
            [30.88608342211671, 0.0],
            [37.4018402842122, 1.7988572840249653],
            [37.4018402842122, 5.253642715975035],
            [30.88608342211671, 7.0525],
            [30.88608342211671, 13.92],
            [37.4018402842122, 15.718857284024965],
            [37.4018402842122, 19.173642715975035],
            [30.88608342211671, 20.9725],
            [30.88608342211671, 21.9725],
            [0.0, 21.9725],
        ],
    },
    // "ansi40" (ANSI 40 (08A)), 18 teeth.
    SprocketCase {
        chain: [12.7, 7.92, 7.85, 14.38],
        teeth: 18,
        values: [
            73.13638513592414,
            4.068369229045469,
            2.181661564992912,
            25.47072,
            76.78749624703525,
            81.09138513592414,
            78.93944069147969,
            65.21638513592414,
            65.21638513592414,
            59.378079109144906,
        ],
        ra: 39.469720345739844,
        pointed: false,
        r_min: 32.4998233389166,
        segs: 72,
        points: 216,
        sum: [-7.105427357601002e-14, -1.6342482922482304e-13],
        first: &[
            F::Arc([22.928559080224403, -26.20149214838146], [38.94758927429074, -6.398758777455398], [34.68962871832224, -3.6086875795322615], true),
            F::Arc([36.56819256796207, 0.0], [34.68962871832224, -3.6086875795322615], [34.68962871832224, 3.6086875795322615], false),
            F::Arc([22.928559080224403, 26.20149214838146], [34.68962871832224, 3.6086875795322615], [38.94758927429075, 6.398758777455353], true),
            F::Arc([0.0, 0.0], [38.94758927429075, 6.398758777455353], [38.78726663262307, 7.307993660418343], true),
        ],
        widths: [7.3005, 7.1434999999999995],
        chamfer: &[
            [0.0, -1.0],
            [33.20796348364435, -1.0],
            [33.20796348364435, 0.0],
            [39.72372034573984, 1.7988572840249688],
            [39.72372034573984, 5.344642715975031],
            [33.20796348364435, 7.1434999999999995],
            [33.20796348364435, 14.38],
            [39.72372034573984, 16.17885728402497],
            [39.72372034573984, 19.72464271597503],
            [33.20796348364435, 21.5235],
            [33.20796348364435, 22.5235],
            [0.0, 22.5235],
        ],
    },
    // "ansi25" (ANSI 25 (04C)), 11 teeth.
    SprocketCase {
        chain: [6.35, 3.3, 3.18, 6.4],
        teeth: 11,
        values: [
            22.53910613381482,
            1.7178637915769068,
            2.1261283615203648,
            6.5472,
            24.665469770178454,
            27.17660613381482,
            25.921037951996638,
            19.23910613381482,
            19.009690532079958,
            14.922513966946736,
        ],
        ra: 12.960518975998319,
        pointed: false,
        r_min: 9.551689275330503,
        segs: 44,
        points: 132,
        sum: [-1.1901590823981678e-13, 1.554312234475219e-14],
        first: &[
            F::Arc(
                [7.251106027780552, -7.222420845711514],
                [12.522816079708015, -3.3397798671497636],
                [10.434333298377542, -1.5011542041602186],
                true,
            ),
            F::Arc([11.26955306690741, 0.0], [10.434333298377542, -1.5011542041602186], [10.434333298377542, 1.5011542041602186], false),
            F::Arc([7.251106027780552, 7.222420845711514], [10.434333298377542, 1.5011542041602186], [12.522816079708015, 3.3397798671497605], true),
            F::Arc([0.0, 0.0], [12.522816079708015, 3.3397798671497605], [12.340484585547083, 3.9607439100612534], true),
        ],
        widths: [2.9574000000000003, 2.8938],
        chamfer: &[
            [0.0, -1.0],
            [9.829640544950573, -1.0],
            [9.829640544950573, 0.0],
            [13.08751897599832, 0.8994286420124844],
            [13.08751897599832, 1.9943713579875157],
            [9.829640544950573, 2.8938],
            [9.829640544950573, 6.4],
            [13.08751897599832, 7.299428642012485],
            [13.08751897599832, 8.394371357987517],
            [9.829640544950573, 9.293800000000001],
            [9.829640544950573, 10.293800000000001],
            [0.0, 10.293800000000001],
        ],
    },
    // "16b" (16B), 9 teeth.
    SprocketCase {
        chain: [25.4, 15.88, 17.02, 31.88],
        teeth: 9,
        values: [
            74.26463176414242,
            8.106116670445385,
            2.0943951023931953,
            27.05952,
            79.26907620858687,
            90.13463176414243,
            84.70185398636465,
            58.38463176414242,
            57.25638513592414,
            45.2515264541474,
        ],
        ra: 42.35092699318233,
        pointed: false,
        r_min: 29.026199211625826,
        segs: 36,
        points: 108,
        sum: [7.815970093361102e-14, 1.3322676295501878e-13],
        first: &[
            F::Arc([19.549497546848517, -30.45433469685932], [40.28433834850652, -13.06801825086369], [33.07925754684852, -7.0201029626462335], true),
            F::Arc([37.13231588207121, 0.0], [33.07925754684852, -7.0201029626462335], [33.07925754684852, 7.0201029626462335], false),
            F::Arc([19.549497546848517, 30.45433469685932], [33.07925754684852, 7.0201029626462335], [40.28433834850652, 13.068018250863679], true),
            F::Arc([0.0, 0.0], [40.28433834850652, 13.068018250863679], [39.259553751410905, 15.883590791188789], true),
        ],
        widths: [16.169, 15.8286],
        chamfer: &[
            [0.0, -1.0],
            [29.827413268991343, -1.0],
            [29.827413268991343, 0.0],
            [42.85892699318233, 3.5977145680499376],
            [42.85892699318233, 12.230885431950062],
            [29.827413268991343, 15.8286],
            [29.827413268991343, 31.88],
            [42.85892699318233, 35.47771456804993],
            [42.85892699318233, 44.11088543195006],
            [29.827413268991343, 47.7086],
            [29.827413268991343, 48.7086],
            [0.0, 48.7086],
        ],
    },
];

/// Key seats: `hub::din6885(d)` by bore, then the keyway of `Bore { kind: Keyway, .. }`.
const KEYS: &[KeyCase] = &[
    KeyCase {
        diameter: 20.0,
        width: 6.0,
        depth: 2.8,
        segs: &[
            F::Line([3.0, 9.539392014169456], [3.0, 12.8]),
            F::Line([3.0, 12.8], [-3.0, 12.8]),
            F::Line([-3.0, 12.8], [-3.0, 9.539392014169456]),
            F::Arc([0.0, 0.0], [-3.0, 9.539392014169456], [3.0, 9.539392014169456], true),
        ],
    },
    KeyCase {
        diameter: 5.0,
        width: 1.6666666666666667,
        depth: 0.8333333333333334,
        segs: &[
            F::Line([0.8333333333333334, 2.3570226039551585], [0.8333333333333334, 3.3333333333333335]),
            F::Line([0.8333333333333334, 3.3333333333333335], [-0.8333333333333334, 3.3333333333333335]),
            F::Line([-0.8333333333333334, 3.3333333333333335], [-0.8333333333333334, 2.3570226039551585]),
            F::Arc([0.0, 0.0], [-0.8333333333333334, 2.3570226039551585], [0.8333333333333334, 2.3570226039551585], true),
        ],
    },
    KeyCase {
        diameter: 40.0,
        width: 12.0,
        depth: 3.3,
        segs: &[
            F::Line([6.0, 19.078784028338912], [6.0, 23.3]),
            F::Line([6.0, 23.3], [-6.0, 23.3]),
            F::Line([-6.0, 23.3], [-6.0, 19.078784028338912]),
            F::Arc([0.0, 0.0], [-6.0, 19.078784028338912], [6.0, 19.078784028338912], true),
        ],
    },
    KeyCase {
        diameter: 9.0,
        width: 3.0,
        depth: 1.4,
        segs: &[
            F::Line([1.5, 4.242640687119285], [1.5, 5.9]),
            F::Line([1.5, 5.9], [-1.5, 5.9]),
            F::Line([-1.5, 5.9], [-1.5, 4.242640687119285]),
            F::Arc([0.0, 0.0], [-1.5, 4.242640687119285], [1.5, 4.242640687119285], true),
        ],
    },
];

/// Splines: `plan::extras::Spline { standard, .. }`'s diameters, shift and rack.
const SPLINES: &[SplineCase] = &[
    // DIN 5480 flat root, module 1.25, 18 teeth, reference diameter 25.0.
    SplineCase {
        form: [1.1, 0.45, 0.6, 0.45, 0.55, 0.16],
        module: 1.25,
        teeth: 18,
        reference_diameter: 25.0,
        values: [25.0, 0.45, 24.75, 22.125, 22.5, 25.0, 0.45, 0.6, 0.16],
    },
    // DIN 5480 fillet root, module 2.0, 21 teeth, reference diameter 45.0.
    SplineCase {
        form: [1.1, 0.45, 0.84, 0.45, 0.65, 0.54],
        module: 2.0,
        teeth: 21,
        reference_diameter: 45.0,
        values: [45.0, 0.19999999999999996, 44.6, 39.44, 41.0, 45.4, 0.4500000000000004, 0.8400000000000005, 0.54],
    },
    // DIN 5480 flat root, module 1.0, 10 teeth, reference diameter 0.0.
    SplineCase {
        form: [1.1, 0.45, 0.6, 0.45, 0.55, 0.16],
        module: 1.0,
        teeth: 10,
        reference_diameter: 0.0,
        values: [11.1, -2.220446049250313e-16, 10.9, 8.8, 9.1, 11.1, 0.4500000000000004, 0.5999999999999994, 0.16],
    },
    // ANSI B92.1 flat root, module 1.5875, 24 teeth, reference diameter 0.0.
    SplineCase {
        form: [1.0, 0.5, 0.675, 0.5, 0.675, 0.16],
        module: 1.5875,
        teeth: 24,
        reference_diameter: 0.0,
        values: [39.6875, 0.0, 39.68749999999999, 35.956875, 36.512499999999996, 40.24312499999999, 0.49999999999999956, 0.6749999999999993, 0.16],
    },
    // ANSI B92.1 fillet root, module 1.5875, 24 teeth, reference diameter 0.0.
    SplineCase {
        form: [1.0, 0.5, 0.9, 0.5, 0.9, 10.0],
        module: 1.5875,
        teeth: 24,
        reference_diameter: 0.0,
        values: [
            39.6875,
            0.0,
            39.68749999999999,
            35.24249999999999,
            36.512499999999996,
            40.957499999999996,
            0.49999999999999956,
            0.9000000000000006,
            10.0,
        ],
    },
];
