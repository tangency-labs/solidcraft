//! Parity with SolidCraft's flat-array hop (#3137): every operand record of the rig corpus
//! (`crates/solidcore/tests/kernel_cases/`) is what SolidCraft's flat export wrote (record →
//! arrays → kernel → arrays → record), or, for a body SolidCraft made or read itself (not
//! `trusted`), what it handed the kernel. Each goes to the kernel ([`to_kernel`]) and back
//! ([`to_record`]); the record that comes back is compared with the one that went in, field by
//! field, bit for bit. A difference is classed by where it is (indices dropped) and, for a
//! kind, by what it became; a number within [`ROUNDING`] of its size (relative, no floor) is
//! counted as rounding, with its count and the largest.
//!
//! On the whole corpus (1,333 bodies, at #3199 with kernel case 11991 (#3231) in): 1,259 come
//! back bit for bit, 36 within rounding (the largest 4.9e-16 relative), and 38 differ, each in exactly the classes
//! [`pinned`] lists for it.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::print_stderr
)] // test

use super::solidcraft_fixes;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use serde_json::Value;
use solidcore::kernel::{Kernel, KernelOptions, UpstreamFixes};
use solidcore_convert::brep::{
    to_kernel, to_kernel_body, to_kernel_unchecked, to_record, Unsupported,
};
use solidcore_record::brep::Brep as Record;

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../solidcore/tests/kernel_cases")
}

fn entries(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            entries(&p, out);
        } else if p.extension().is_some_and(|x| x == "json")
            && !p.to_string_lossy().ends_with(".bodies.json")
            && p.parent() != Some(corpus().as_path())
        {
            out.push(p);
        }
    }
}

#[derive(Default)]
struct Class {
    bodies: usize,
    places: usize,
    examples: Vec<String>,
}

#[derive(Default)]
struct Tally {
    bodies: usize,
    identical: usize,
    rounding_only: usize,
    rounding_places: usize,
    rounding_largest: f64,
    refused_in: Vec<String>,
    /// Sheets with a face used on its reverse side (every difference follows from its turn).
    sheet_side: Vec<String>,
    refused_out: Vec<String>,
    classes: BTreeMap<String, Class>,
    /// Each differing body's classes (sheet-side bodies' too).
    per_body: BTreeMap<String, BTreeSet<String>>,
    /// Bodies whose `.tolerance` moved other than down to the least of the record's.
    tolerance_wrong: Vec<String>,
    /// Sheet-side bodies whose vertices or edges moved or were renumbered, or that came back with
    /// a face of an open shell used backward.
    sheet_geometry: Vec<String>,
    /// (body, face, the record's kind, the kind that came back, trusted)
    relabelled: Vec<(String, usize, String, String, bool)>,
}

/// The relative size of a difference counted as rounding, not a class: a few ulps.
const ROUNDING: f64 = 1e-15;

fn normal(path: &str) -> String {
    let mut out = String::new();
    let mut in_index = false;
    for c in path.chars() {
        match c {
            '[' => {
                in_index = true;
                out.push_str("[*]");
            }
            ']' => in_index = false,
            _ if in_index => {}
            _ => out.push(c),
        }
    }
    out
}

/// Every place `a` and `b` differ: (class, place); numbers within [`ROUNDING`] of their size
/// (relative, no floor) counted apart, with the largest relative difference.
fn walk(
    at: &str,
    a: &Value,
    b: &Value,
    diffs: &mut Vec<(String, String)>,
    rounding: &mut (usize, f64),
) {
    if a == b {
        return;
    }
    if let (Some(x), Some(y)) = (a.as_f64(), b.as_f64()) {
        let rel = (x - y).abs() / x.abs().max(y.abs());
        if rel <= ROUNDING {
            rounding.0 += 1;
            rounding.1 = rounding.1.max(rel);
            return;
        }
        diffs.push((normal(at), format!("{at}: {x} -> {y}")));
        return;
    }
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            for (k, v) in x {
                walk(
                    &format!("{at}.{k}"),
                    v,
                    y.get(k).unwrap_or(&Value::Null),
                    diffs,
                    rounding,
                );
            }
            for (k, w) in y {
                if !x.contains_key(k) {
                    walk(&format!("{at}.{k}"), &Value::Null, w, diffs, rounding);
                }
            }
        }
        (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
            for (i, (v, w)) in x.iter().zip(y).enumerate() {
                walk(&format!("{at}[{i}]"), v, w, diffs, rounding);
            }
        }
        (Value::Array(x), Value::Array(y)) => diffs.push((
            format!("{}: length", normal(at)),
            format!("{at}: {} -> {}", x.len(), y.len()),
        )),
        (Value::String(x), Value::String(y)) => {
            diffs.push((format!("{}: {x} -> {y}", normal(at)), at.to_owned()));
        }
        _ => {
            let short = |v: &Value| {
                let s = v.to_string();
                s.chars().take(60).collect::<String>()
            };
            diffs.push((normal(at), format!("{at}: {} -> {}", short(a), short(b))));
        }
    }
}

/// A record's geometry as multisets, its numbering dropped: the vertex points, each edge's
/// curve (a line's two ends unordered), each face's surface and NURBS form.
/// Each edge's curve, interval and ends, in the record's order.
fn edge_geometry(r: &Value) -> Vec<[Value; 3]> {
    r["edges"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|e| {
                    [
                        e["curve"].clone(),
                        e["interval"].clone(),
                        e["vertices"].clone(),
                    ]
                })
                .collect()
        })
        .unwrap_or_default()
}

fn kind(face: &Value) -> String {
    face["surface"]["kind"].as_str().unwrap_or("?").to_owned()
}

/// `unchecked`: the record faces (sorted indices) a kernel case built with "Certify geometry"
/// off, read as SolidCraft reads them ([`to_kernel_unchecked`]), as the kernel case runner does.
fn one(
    name: &str,
    record: &Record,
    trusted: bool,
    unchecked: &[usize],
    fixes: UpstreamFixes,
    t: &mut Tally,
) {
    t.bodies += 1;
    // a sheet face used on its reverse side: the kernel uses each face of a sheet forward and
    // turns that face's surface over instead (#13640), so the record comes back with the face
    // used forward on its turned surface (a sheet's shell is listed by one region; a closed
    // shell by the two it separates)
    let listed = |i: usize| {
        record
            .regions
            .iter()
            .filter(|r| r.shells.iter().any(|&s| s as usize == i))
            .count()
    };
    let sheet_side = record.shells.iter().enumerate().any(|(i, s)| match s {
        solidcore_record::brep::Shell::Faces { faces, .. } => {
            listed(i) == 1 && faces.iter().any(|f| !f.forward)
        }
        _ => false,
    });
    let mut k = Kernel::new(&KernelOptions::default());
    k.fixes = fixes;
    let read = if unchecked.is_empty() {
        to_kernel(&mut k, record, trusted)
    } else {
        to_kernel_unchecked(&mut k, record, trusted, unchecked)
    };
    let built = match read {
        Ok((b, _)) => Ok(b),
        Err(Unsupported::NotYet(w)) if w.contains("healer") => {
            to_kernel_body(&mut k, record, trusted)
        }
        Err(e) => Err(e),
    };
    let mut b = match built {
        Ok(b) => b,
        Err(e) => {
            t.refused_in.push(format!("{name}: {e}"));
            return;
        }
    };
    let back = match to_record(&mut k, &mut b) {
        Ok((r, _)) => r,
        Err(e) => {
            t.refused_out.push(format!("{name}: {e}"));
            return;
        }
    };
    let (mut a, mut z) = (
        serde_json::to_value(record).unwrap(),
        serde_json::to_value(&back).unwrap(),
    );
    // The version is the record's schema number, not its geometry: the stored corpus carries
    // the version it was written at, and the conversion writes the current one. The schema is
    // checked on its own, and the geometric classes compare without it.
    assert_eq!(
        z["version"],
        serde_json::json!(solidcore_record::brep::VERSION),
        "{name}: the conversion writes the record's version"
    );
    a.as_object_mut().unwrap().remove("version");
    z.as_object_mut().unwrap().remove("version");
    // `PARITY_DUMP=<dir>` and `PARITY_ONLY=<part of a name>`: both records written there
    if let (Ok(dir), Ok(only)) = (std::env::var("PARITY_DUMP"), std::env::var("PARITY_ONLY")) {
        if name.contains(&only.replace('\\', "/")) {
            let stem = name.replace(['/', ':'], "_");
            std::fs::write(format!("{dir}/{stem}.in.json"), a.to_string()).unwrap();
            std::fs::write(format!("{dir}/{stem}.out.json"), z.to_string()).unwrap();
        }
    }
    let mut diffs = Vec::new();
    let mut rounding = (0, 0.0_f64);
    walk("", &a, &z, &mut diffs, &mut rounding);
    t.rounding_places += rounding.0;
    t.rounding_largest = t.rounding_largest.max(rounding.1);
    if let (Some(fa), Some(fz)) = (a["faces"].as_array(), z["faces"].as_array()) {
        for (i, (x, y)) in fa.iter().zip(fz).enumerate() {
            if kind(x) != kind(y) {
                t.relabelled
                    .push((name.to_owned(), i, kind(x), kind(y), trusted));
            }
        }
    }
    if diffs.is_empty() {
        if rounding.0 == 0 {
            t.identical += 1;
        } else {
            t.rounding_only += 1;
        }
        return;
    }
    let classes: BTreeSet<String> = diffs.iter().map(|(c, _)| c.clone()).collect();
    if classes.contains(".tolerance") {
        // lowered, to the least of the record's own (the flat import's `own_tolerances`)
        let least = record
            .edges
            .iter()
            .map(|e| e.tolerance)
            .chain(record.vertices.iter().map(|v| v.tolerance))
            .fold(record.tolerance, f64::min);
        if !(back.tolerance < record.tolerance && back.tolerance == least) {
            t.tolerance_wrong.push(format!(
                "{name}: {} -> {} (least {least})",
                record.tolerance, back.tolerance
            ));
        }
    }
    t.per_body.insert(name.to_owned(), classes);
    // the turn keeps every vertex and edge where it was, numbered as before; every face of an
    // open shell comes back used forward
    let forward_back = back.shells.iter().all(|s| match s {
        solidcore_record::brep::Shell::Faces { faces, .. } => faces.iter().all(|f| f.forward),
        _ => true,
    });
    let unmoved = |r: &Value| (r["vertices"].clone(), edge_geometry(r));
    if sheet_side && (unmoved(&a) != unmoved(&z) || !forward_back) {
        t.sheet_geometry.push(name.to_owned());
    }
    if sheet_side {
        t.sheet_side.push(name.to_owned());
        return;
    }
    let mut seen = BTreeMap::new();
    for (class, place) in diffs {
        seen.entry(class).or_insert((0, place)).0 += 1;
    }
    for (class, (n, place)) in seen {
        let tag = if trusted { "" } else { "(untrusted) " };
        let c = t.classes.entry(format!("{tag}{class}")).or_default();
        c.bodies += 1;
        c.places += n;
        if c.examples.len() < 3 {
            c.examples.push(format!("{name} {place}"));
        }
    }
}

fn fixes() -> UpstreamFixes {
    solidcraft_fixes::solidcraft_fixes()
}

const LABEL: [&str; 6] = [
    ".faces[*].nurbs",
    ".faces[*].surface.frame",
    ".faces[*].surface.homogeneous",
    ".faces[*].surface.u_knots",
    ".faces[*].surface.v_knots",
    "",
];

/// A round's net recorded as a revolved arc and named a torus by the kernel.
const TORUS_NET: &str = ".faces[*].surface.definition.exact_round.net_kind: Revolution -> Torus";

/// Every body that does not come back bit for bit (or within [`ROUNDING`]), with exactly the
/// classes it differs in: a body that newly differs, one that no longer does, and one whose
/// classes change all fail (#3187 review). Each group says why its difference is intended.
fn pinned() -> BTreeMap<String, BTreeSet<String>> {
    let set = |classes: &[&str]| -> BTreeSet<String> {
        classes
            .iter()
            .filter(|c| !c.is_empty())
            .map(|c| (*c).to_owned())
            .collect()
    };
    let label = |kind: &str, radii: &[&str]| {
        let mut c = set(&LABEL);
        c.insert(format!(".faces[*].surface.kind: {kind}"));
        c.extend(radii.iter().map(|r| format!(".faces[*].surface.{r}")));
        c
    };
    let groups: Vec<(BTreeSet<String>, &[&str])> = vec![
        // a record whose body tolerance is above its least entity's: the import lowers it to
        // that least, as the flat import's `own_tolerances` does (checked: only lowered, and
        // only to the least of the record's own)
        (
            set(&[".tolerance"]),
            &[
                "continuity/cov-patch-g1-caps-an-opened-tube-end.json:b3",
                "continuity/cov-patch-g2-caps-an-opened-tube-end.json:b3",
                "continuity/g1-patch-g2-at-a-corner-whose-rounds-clash.json:b13",
                "continuity/g1-patch-g3-at-a-corner-whose-rounds-clash.json:b13",
                "continuity/g2-patch-g2-on-a-hole-in-one-sheet.json:b11",
                "continuity/g3-patch-g3-on-a-hole-in-one-sheet.json:b11",
                "fillets/41389-fillet-inside-a-shelled-curved-wall.json:b2",
                "fillets/9-fillet-corner-r5-curvature-default-setback.json:b8",
                "fillets/cov-fillet-g2-pocket-corner.json:b18",
                "fillets/every-box-corner-three-edges-r3-curvature-setback-3-5.json:b8",
                "fillets/report-fillet-curvature-three-edges-at-bar-corner-solver-residues.json:b18",
                "fillets/report-fillet-curvature-three-edges-at-bar-corner.json:b18",
                "fillets/report-fillet-g2-corner-of-bar-running-into-cylinder.json:b18",
                "ladder/07-fillets/015-corner-g2-patch.json:b8",
                "ladder/07-fillets/019-concave-corner-g2-patch.json:b18",
                "surfaces/cov-blend-step-between-offset-sheets-g1.json:b1",
                "surfaces/cov-blend-step-between-offset-sheets-g2.json:b1",
                "surfaces/cov-blend-step-between-offset-sheets-g3.json:b1",
                "surfaces/cov-patch-g0-fills-a-240-deg-window-in-a-cylinder.json:b13",
                "surfaces/cov-patch-g0-fills-a-saddle-window-in-a-torus.json:b13",
                "surfaces/cov-patch-g1-fills-a-240-deg-window-in-a-cylinder.json:b13",
                "surfaces/cov-patch-g1-fills-a-saddle-window-in-a-torus.json:b13",
                "surfaces/cov-patch-open-box-rim-and-stitch-closes-it.json:b3",
            ],
        ),
        // four side faces whose u axis is a rounding error (up to 5e-15) off the vertical: the
        // plane makes its v axis from the normal and u, so v's like component comes back changed
        (
            set(&[".faces[*].surface.v_axis[*]"]),
            &["shell/38858-offset-face-top-past-a-rounded-edge-of-a-boss-on-the-side.json:b22"],
        ),
        // a cylinder that solidcore wrote as a cone of no angle, before #13815: it comes back as
        // the cylinder it is, on the cone's frame (these four faces are the only such cones here)
        (
            set(&[
                ".faces[*].surface.half_angle",
                ".faces[*].surface.kind: cone -> cylinder",
                ".faces[*].surface.radius",
                ".faces[*].surface.radius_at_origin",
            ]),
            &[
                "fillets/11991-chamfer-cylinder-edge-ending-on-a-round-tangent-line.json:b1",
                "fillets/11991-round-cylinder-edge-ending-on-a-round-tangent-line.json:b1",
                "fillets/3650-round-plate-edge-past-a-foot-round-onto-a-curved-rib-r2.json:b1",
            ],
        ),
        // a plane through three points: the kernel's plane holds no record of which kind it
        // came from, and the flat export never writes this kind
        (
            set(&[
                ".faces[*].surface.kind: plane_through -> plane",
                ".faces[*].surface.u_axis",
                ".faces[*].surface.u_point",
                ".faces[*].surface.v_axis",
                ".faces[*].surface.v_point",
            ]),
            &[
                "surfaces/cov-ruled-box-edge-along-the-top-normal.json:b2",
                "surfaces/cov-ruled-closed-top-chain-tangent-mitred-frame.json:b2",
                "surfaces/cov-ruled-cylinder-rim-tangent-to-the-top-is-a-flat-ring.json:b2",
            ],
        ),
        // a label its form is not proved on goes as the form alone (#2540): cylinders whose
        // frames are off their forms past the rounding `evaluates_as` derives (margins 1.23 to
        // 2.03, tests/issue_3185_label_margins.rs)
        (
            label("cylinder -> rational_spline", &["radius"]),
            &[
                "booleans/3456-deep-cut-through-drilled-taper-leaves-base.json:b94",
                "crashes/2243-step-export-flanged-enclosure.json:b43",
                "fillets/2903-original-rim-chamfer.json:b0",
                "fillets/2903-original-rim-round.json:b0",
            ],
        ),
        // the same for a torus the flat hop found from its form (#23062): its frame 2.4e-10 off
        // the form, so the face goes as the form alone; its round's net is one of the tori below
        (
            {
                let mut c = label("torus -> rational_spline", &["major_radius", "minor_radius"]);
                c.insert(TORUS_NET.to_owned());
                c
            },
            &["booleans/23062-notch-through-thin-round-on-large-half-torus.json:b15"],
        ),
        // that torus, and the circle edge labelled on it (its centre and radius 1.9e-11 off the
        // form's exact circle), going as their forms alone
        (
            {
                let mut c = label("torus -> rational_spline", &["major_radius", "minor_radius"]);
                c.extend(set(&[
                    ".edges[*].curve.frame",
                    ".edges[*].curve.homogeneous",
                    ".edges[*].curve.kind: circle -> rational_spline",
                    ".edges[*].curve.knots",
                    ".edges[*].curve.radius",
                    ".edges[*].nurbs",
                ]));
                c
            },
            &["booleans/23062-notch-through-thin-round-on-large-half-torus.json:b8"],
        ),
        // a round about a circle, whose definition the recorded body calls a revolved arc: the
        // kernel names its net a torus where the net is proved one (Tickets #8049). Only the name
        // differs: the same net, knots and frame, or this group would hold their classes too.
        // Six of these (#29970) also differ within rounding, as they did before
        (
            set(&[TORUS_NET]),
            &[
                "booleans/3514-ring-shank-revolve-joined-to-filleted-head.json:b8499",
                "fillets/25836-round-tangent-chain-after-a-round-across-a-split-face.json:b42",
                "fillets/29970-cone-rim-bore-d24-39-foot-then-top.json:b18",
                "fillets/29970-cone-rim-bore-d24-39-top-then-foot.json:b18",
                "fillets/29970-cone-rim-bore-d24-4-foot-then-top.json:b18",
                "fillets/29970-cone-rim-bore-d24-4-top-then-foot.json:b18",
                "fillets/29970-cone-rim-bore-d24-41-foot-then-top.json:b18",
                "fillets/29970-cone-rim-bore-d24-41-top-then-foot.json:b18",
                "fillets/3662-round-mirror-set-r0-5.json:b95",
                "shell/25733-shell-pocket-rim-round-crossed-by-a-patterned-pocket.json:b12",
                "shell/25733-shell-pocket-rim-round-crossed-by-a-patterned-pocket.json:b17",
                "shell/31237-offset-tilted-rounded-thread-fixed-cap-inward.json:b1",
                "shell/31237-offset-tilted-rounded-thread-fixed-cap-outward.json:b1",
                "shell/31237-offset-tilted-rounded-thread-moved-cap.json:b1",
                "shell/3752-offset-slot-rim-r3-twice-pm.json:b19",
                "shell/3752-offset-slot-rim-r3-twice-pp.json:b19",
                // the rim's r 11.9 round turning on the r 12 corners: a torus of major radius 0.1
                "shell/3755-offset-block-top-rim-r11-9-on-r12-corners.json:b18",
                // the same round on the block whose side moves in by 5
                "shell/stretch-offset-block-side-in-5-r11-9-rim.json:b18",
            ],
        ),
        // an extruded circle the flat hop left a spline, proved a cylinder
        (
            label("rational_spline -> cylinder", &["radius"]),
            &[
                "tessellation/1615-crossed-lofted-tubes.json:b3",
                "tessellation/1615-crossed-lofted-tubes.json:b6",
            ],
        ),
        // a line end the export wrote as 3.1e-16 (a cos 90 deg residue) where the kernel's
        // line, point plus its vector, holds 0: an absolute 3e-16 on a coordinate of size 0
        (
            set(&[".edges[*].curve.end[*]"]),
            &["assemblies/cov-contact-check-touching-faces-do-not-overlap.json:b725"],
        ),
        // a line from -217.7 to -6.9 along z, whose end comes back 2.8e-14 mm off: one rounding
        // step of a number the size of its start, which the kernel's line, point plus its vector,
        // is worked out from. The edge's tolerance is 2e-5
        (
            set(&[".edges[*].curve.end[*]"]),
            &["fillets/38397-floor-round-a-hair-under-the-upright-ones.json:b8"],
        ),
        // six blend faces of a cut wall, each on a part of its net (face 10 on u 629.5 to 764.0 of
        // 299.2 to 767.6; the other corpus blends span their nets whole). Adopting the
        // definition (`procedural_blend::convert::adopt_definitions`) sets the face's surface
        // again, and `SetSurface` gives the face its surface's natural domain, the whole net's.
        // The trims are kept as they were, so the face is the same; only its box is wider
        (
            set(&[".faces[*].domain[*][*]"]),
            &["fillets/t7073-chamfer-holds-its-setback-along-a-cut-across-an-s-wall.json:b73"],
        ),
    ];
    let mut out = BTreeMap::new();
    for (classes, bodies) in groups {
        for b in bodies {
            out.insert((*b).to_owned(), classes.clone());
        }
    }
    // a sheet face used on its reverse side: the kernel uses it forward on its surface turned
    // over (`SmFace::SwapUV`, #13640), its vertices and edges as they were (checked: the same
    // points and curves, numbered alike). Every difference follows from the turn: the face used
    // forward; its surface's u and v swapped (a spline's net transposed, so its lengths swap; a
    // plane's axes swapped, and with them its domain); its loops walked the other way about the
    // turned normal (each use's edge, direction and mirrored pcurve), so each edge use's place
    // and side in its walk; and two of them also lower `.tolerance`, as before
    let turned = [
        ".edges[*].uses[*].position",
        ".edges[*].uses[*].upper",
        ".faces[*].loops[*].edges[*].edge",
        ".shells[*].faces[*].forward",
    ];
    let spline = [
        ".faces[*].surface.points: length",
        ".faces[*].surface.u_knots: length",
        ".faces[*].surface.v_knots: length",
    ];
    let plane = [
        ".faces[*].loops[*].edges[*].forward",
        ".faces[*].loops[*].edges[*].pcurve.points[*][*]",
        ".faces[*].surface.u_axis[*]",
        ".faces[*].surface.v_axis[*]",
    ];
    let with = |extra: &[&[&str]]| {
        let mut c = set(&turned);
        for e in extra {
            c.extend(set(e));
        }
        c
    };
    for (b, classes) in [
        (
            "surfaces/cov-match-coplanar-sheet-onto-the-near-edge.json:b1",
            with(&[&spline]),
        ),
        (
            "surfaces/cov-match-raised-sheet-down-onto-the-edge-g1.json:b1",
            with(&[&spline, &[".tolerance"]]),
        ),
        (
            "surfaces/cov-match-raised-sheet-down-onto-the-edge-g3.json:b1",
            with(&[&spline, &[".tolerance"]]),
        ),
        (
            "surfaces/cov-reverse-normal-l-sheet-swaps-the-thicken-side.json:b2",
            with(&[&plane, &[".faces[*].domain[*][*]"]]),
        ),
        (
            "surfaces/cov-reverse-normal-then-thicken-goes-down.json:b1",
            with(&[&plane]),
        ),
        // a rational sheet face used on its reverse side: the turn's classes, plus its
        // pcurves' points and its surface's net and knot lengths
        (
            "surfaces/stitch-half-turned-blunt-nose-to-its-mirror-image.json:b2",
            with(&[&[
                ".faces[*].loops[*].edges[*].pcurve.points[*][*]",
                ".faces[*].surface.homogeneous: length",
                ".faces[*].surface.u_knots: length",
                ".faces[*].surface.v_knots: length",
            ]]),
        ),
    ] {
        out.insert(b.to_owned(), classes);
    }
    out
}

/// Every `stride`th entry; the report is written to `$PARITY_OUT` when set. No body is refused
/// either way, and every difference is a named one.
fn parity(stride: usize) {
    let mut files = Vec::new();
    entries(&corpus(), &mut files);
    let fixes = fixes();
    let mut t = Tally::default();
    let with_bodies = files.iter().filter_map(|f| {
        let e: Value = serde_json::from_str(&std::fs::read_to_string(f).unwrap()).unwrap();
        let bodies = e["bodies"].as_object()?.clone();
        (!bodies.is_empty()).then_some((f.clone(), bodies))
    });
    for (f, bodies) in with_bodies.step_by(stride) {
        let gz = f.with_extension("bodies.json.gz");
        let mut text = String::new();
        flate2::read::GzDecoder::new(std::fs::File::open(&gz).unwrap())
            .read_to_string(&mut text)
            .unwrap();
        let records: Value = serde_json::from_str(&text).unwrap();
        // The pinned body names use forward slashes on every platform.
        let short = f
            .strip_prefix(corpus())
            .unwrap_or(&f)
            .to_string_lossy()
            .replace('\\', "/");
        for (id, how) in bodies {
            let record: Record = serde_json::from_value(records[&id].clone()).unwrap();
            let unchecked: Vec<usize> = how["unchecked"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|i| usize::try_from(i.as_u64().unwrap()).unwrap())
                        .collect()
                })
                .unwrap_or_default();
            one(
                &format!("{short}:{id}"),
                &record,
                how["trusted"].as_bool().unwrap_or(true),
                &unchecked,
                fixes,
                &mut t,
            );
        }
    }
    let mut report = String::new();
    let _ = writeln!(
        report,
        "bodies {} identical {} rounding-only {} (places {}, largest {:e}) differing {} refused in {} refused out {}",
        t.bodies,
        t.identical,
        t.rounding_only,
        t.rounding_places,
        t.rounding_largest,
        t.bodies - t.identical - t.rounding_only - t.refused_in.len() - t.refused_out.len(),
        t.refused_in.len(),
        t.refused_out.len()
    );
    for (class, c) in &t.classes {
        let _ = writeln!(
            report,
            "CLASS {class} | bodies {} places {}",
            c.bodies, c.places
        );
        for e in &c.examples {
            let _ = writeln!(report, "    {e}");
        }
    }
    for n in &t.sheet_side {
        let _ = writeln!(report, "SHEET-SIDE {n}");
    }
    for (n, classes) in &t.per_body {
        let list: Vec<&str> = classes.iter().map(String::as_str).collect();
        let _ = writeln!(report, "BODY {n} | {}", list.join(" ; "));
    }
    for w in &t.tolerance_wrong {
        let _ = writeln!(report, "TOLERANCE-WRONG {w}");
    }
    for (n, f, a, b, trusted) in &t.relabelled {
        let _ = writeln!(report, "RELABEL {n} face {f}: {a} -> {b} trusted {trusted}");
    }
    for r in &t.refused_in {
        let _ = writeln!(report, "REFUSED-IN {r}");
    }
    for r in &t.refused_out {
        let _ = writeln!(report, "REFUSED-OUT {r}");
    }
    if let Ok(p) = std::env::var("PARITY_OUT") {
        std::fs::write(p, &report).unwrap();
    }
    eprintln!("{}", report.lines().next().unwrap_or(""));
    assert!(t.bodies > 0);
    assert!(t.refused_in.is_empty(), "{:#?}", t.refused_in);
    assert!(t.refused_out.is_empty(), "{:#?}", t.refused_out);
    assert!(t.tolerance_wrong.is_empty(), "{:#?}", t.tolerance_wrong);
    assert!(t.sheet_geometry.is_empty(), "{:#?}", t.sheet_geometry);
    let pinned = pinned();
    let seen: BTreeMap<&String, &BTreeSet<String>> = t.per_body.iter().collect();
    for (b, classes) in &seen {
        assert_eq!(pinned.get(*b), Some(*classes), "{b}: classes not as pinned");
    }
    if stride == 1 {
        let missing: Vec<&String> = pinned.keys().filter(|b| !seen.contains_key(b)).collect();
        assert!(
            missing.is_empty(),
            "pinned bodies that no longer differ: {missing:#?}"
        );
        // The corpus grows as cases are added, so the totals aren't pinned: every body that
        // differs is pinned above, and the rest must be identical or within rounding.
        assert_eq!(
            (t.bodies - t.identical - t.rounding_only, t.rounding_only),
            (pinned.len(), 68), // 68 since six of #29970's are pinned for their torus nets (Tickets #8049). Before: 37 with fillets/15437's block; 38 with the drafted peg re-exported for #22151 (report-drafted-peg-front-and-concave-rounds-together-r2), both within rounding; 41 with the cabin block of #26766's last slice, whose 3, 5 and 8 mm cases each hold it (shell/26766-shell-cabin-block-with-two-rear-rounds-*); 44 with three of #32020's plates with a chamfered ball pocket (fillets/32020-*: y-minus, y-plus, beside-seam), each within 4.5e-16; 74 with #29970's twelve cone-rim cases (fillets/29970-cone-rim-bore-*), whose 30 bodies all come back within rounding
            "bodies that differ, bodies within rounding"
        );
        // the largest rounding difference, relative (#3137: 4.885e-16)
        assert!(t.rounding_largest <= 4.9e-16, "{:e}", t.rounding_largest);
    }
}

/// The whole corpus (`PARITY_STRIDE` takes every nth entry; the run takes seconds in release).
#[test]
fn every_corpus_body_comes_back_as_the_flat_export_wrote_it() {
    parity(
        std::env::var("PARITY_STRIDE")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(1),
    );
}
