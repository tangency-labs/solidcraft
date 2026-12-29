// Written for solidcorex. Apache-2.0.
//! Bodies from the model caches of designs older SolidCraft releases saved (PF5137, decision
//! D51 a): each `cache/bodies.bin` slice is an `SCBREP05` file solidcore's writer made. SolidCraft
//! on scx shows such a design as saved from these bodies while it rebuilds it, so every body is
//! read and opened as SolidCraft opens it (`Trust::Heal`, under Sample and under Prove) and
//! measures as the pin measures the same file (its reader, `to_kernel`, volume and area at 1e-9).
//! The first eight cover every curve and surface kind in the 131 bodies of SolidCraft's 40 such
//! designs (tests/data/README.md); all 131 match the pin to 1e-9 relative.

#![allow(clippy::unwrap_used, clippy::panic)]

use scx_brep::op::{Cx, NoTrace, Proofs, Scratch, Settings};
use scx_brep::{Brep, Document};
use solidcraft_solidcore_compat::{Limits, Trust, open, read};
use scx_mass::{MassSpec, RelAccuracy, mass};
use scx_num::budget::Stop;
use scx_num::vector3d::Point3;

/// A cached body: its name, its bytes, and the pin's (volume, area, faces) of it.
struct Cached {
    name: &'static str,
    bytes: &'static [u8],
    pin: (f64, f64, usize),
}

macro_rules! cached {
    ($name:literal, $v:expr, $a:expr, $f:expr) => {
        Cached {
            name: $name,
            bytes: include_bytes!(concat!("data/", $name, ".brep")),
            pin: ($v, $a, $f),
        }
    };
}

/// The pin's figures: `solidcore_record::native::decode`, `solidcore_convert::brep::to_kernel`
/// (trusted), `brep_volume_default` and `brep_area` at 1e-9, on pin 0c0da31e54.
const CACHED: [Cached; 9] = [
    // A sheet: one cylinder face, its circles and lines.
    cached!(
        "cache_surface_extend_grown_0_62_0_0",
        0.0,
        628.318_530_718,
        1
    ),
    // A bent plate: planes and a torus.
    cached!(
        "cache_mirrored_bend_0_64_0_0",
        28_424.460_675_137,
        5_642.188_796_757,
        3
    ),
    // The same plate mirrored: planes and a rational spline surface.
    cached!(
        "cache_mirrored_bend_0_64_0_1",
        28_424.460_675_137,
        5_642.188_796_757,
        3
    ),
    // A lofted sheet: a spline surface on spline edges.
    cached!("cache_sweep_loft_moved_part_0_63_0_2", 0.0, 300.0, 1),
    // A hole into a slanted cut face: ellipse edges.
    cached!(
        "cache_hole_to_split_cut_face_0_62_0_5",
        3_643.362_833_059,
        1_819.393_874_295,
        8
    ),
    // A pocket with rounded corners: rational spline edges.
    cached!(
        "cache_pocket_corner_rounds_0_64_0_3",
        102_871.552_339_868,
        24_763.429_083_096,
        16
    ),
    // A large trimmed patch.
    cached!(
        "cache_large_patch_trimmed_0_64_0_2",
        0.0,
        314_159_266.615_548_909,
        1
    ),
    // A surface blend's sheet.
    cached!("cache_surface_blend_moved_part_0_62_0_2", 0.0, 100.0, 1),
    // The two ends (radius 3) of a tube whose wall 0.69.0 could not read, one open shell in two
    // pieces (PF7470): 18 pi, the closed form and what 0.69.0 shows.
    cached!(
        "cache_imported_band_rims_wind_alike_0_69_0_0",
        0.0,
        18.0 * std::f64::consts::PI,
        2
    ),
];

/// `b`'s (volume, area) under `cx`.
fn measures(b: &Brep, cx: &mut Cx<'_>) -> (f64, f64) {
    let spec = MassSpec::new(RelAccuracy::new(1e-10).unwrap()).with_about(Point3::ORIGIN);
    let m = mass(b, &spec, cx.scratch, &mut cx.budget(), cx.stop).unwrap();
    (m.volume, m.area)
}

/// Within `1e-9` of `want`, relative to it (absolute below 1).
fn near(got: f64, want: f64, what: &str) {
    assert!(
        (got - want).abs() <= 1e-9 * want.abs().max(1.0),
        "{what}: {got} against the pin's {want}"
    );
}

fn opens_as_the_pins(proofs: Proofs) {
    for c in &CACHED {
        let saved = read(c.bytes, &Limits::FORMAT).unwrap_or_else(|e| panic!("{}: {e}", c.name));
        let (doc, stop) = (Document::default(), Stop::new());
        let settings = Settings::new().with_proofs(proofs);
        let mut scratch = Scratch::default();
        let mut cx = Cx::new(&doc, &settings, &mut scratch, &stop, &NoTrace);
        let opened =
            open(&saved.solid, Trust::Heal, &mut cx).unwrap_or_else(|e| panic!("{}: {e}", c.name));
        assert!(
            opened.stitched.is_none(),
            "{}: opened as written, not stitched",
            c.name
        );
        let (volume, area) = measures(&opened.body, &mut cx);
        let (v, a, faces) = c.pin;
        near(volume, v, &format!("{} volume", c.name));
        near(area, a, &format!("{} area", c.name));
        assert_eq!(opened.body.faces().count(), faces, "{}: faces", c.name);
    }
}

#[test]
fn cached_bodies_of_old_designs_open_as_the_pins_under_sample() {
    opens_as_the_pins(Proofs::Sample);
}

#[test]
fn cached_bodies_of_old_designs_open_as_the_pins_under_prove() {
    opens_as_the_pins(Proofs::Prove);
}
