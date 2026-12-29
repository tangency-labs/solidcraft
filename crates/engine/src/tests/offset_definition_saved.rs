//! Surface Offset's saved `keeps_definition` (#32919): an offset saved before it builds the net it
//! always had, so what was edited on that net still is; a new one keeps its offset as its
//! definition, and is read and edited on the net stored beside it.
//!
//! A net depends on the design's "Certify geometry": proved, an offset's net has other knots than
//! sampled, in every release (0.69.2 gives the loft's offset by 2 147 x 45 knots with it off; with
//! it on another count, and there refuses `Edit Side` below as `net_changed`). The fixtures were
//! saved with it off, a design's default, so they are opened as the application opens them: each
//! at its own setting ([`solidcraft_kernel::rigor::following_designs`]).

use solidcraft_kernel::rigor::following_designs;

use super::*;

/// `face`'s kernel info on `body`.
fn info(s: &mut Session, body: &str) -> Value {
    run(s, "inspect.face_kernel_info", json!({"body": body, "face": 0}))
}

/// The control net of `body`'s one face.
fn net(s: &mut Session, body: &str) -> Value {
    run(s, "model.control_net", json!({"body": body, "face": {"index": 0}}))
}

/// The area of `body`.
fn area(s: &mut Session, body: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    bodies.iter().find(|b| b["name"] == json!(body)).unwrap_or_else(|| panic!("{body}: {m}"))["area_mm2"].as_f64().unwrap()
}

/// The design `fixture` opened, shown as it was saved with nothing evaluated.
fn opened(fixture: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert_eq!(s.model.recomputed, 0, "shown as saved at once");
    s
}

/// `fixture`, a design saved without its shapes, opened: every body is built from its features.
fn opened_without_shapes(fixture: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut s = Session::default();
    run(&mut s, "doc.open", json!({"path": path}));
    s
}

/// The rebuild of an opened design taken: no feature fails, nothing differs, nothing to save.
fn rebuilt_the_same(s: &mut Session) {
    let said = s.settle_recheck(true);
    assert!(said.is_empty() && !s.is_dirty(), "the same shapes: {said:?}");
    builds(s);
}

/// The design was saved with Certify geometry off, and is evaluated so.
fn sampled(s: &Session) {
    use solidcraft_kernel::rigor::{Rigor, for_design};
    assert!(!s.doc.certify_geometry && for_design(s.doc.certify_geometry) == Rigor::Fast);
}

/// Every feature of the design builds.
fn builds(s: &Session) {
    let failed: Vec<_> = s.model.results.iter().filter_map(|r| r.error.as_ref()).collect();
    assert!(failed.is_empty(), "{failed:?}");
}

/// `body` is a plain spline face on a net with `knots` u and v knots, with no definition.
fn plain_on(s: &mut Session, body: &str, knots: [usize; 2]) {
    let face = info(s, body);
    assert_eq!(face["kind"].as_str(), Some("spline"), "{body}: {face}");
    assert!(face.get("offset").is_none_or(Value::is_null), "{body}: no definition: {face}");
    assert_eq!(face["net"]["knots"], json!(knots), "{body}: the release's net: {face}");
}

/// `body` keeps its offset, `distance` from the loft's own net (that of `skin`, u and v swapped, as
/// the loft's face runs against its surface), its net's bound within the face's tolerance.
fn keeps_offset(s: &mut Session, body: &str, skin: &Value, distance: f64) {
    let face = info(s, body);
    assert_eq!((face["kind"].as_str(), face["blend"].as_str()), (Some("blend"), Some("offset")), "{body}: {face}");
    let d = face["offset"]["distance"].as_f64().unwrap();
    assert!((d.abs() - distance).abs() < 1e-12, "{body}: distance {d} against {distance}");
    let base = &face["offset"]["base"];
    for k in ["degree", "points", "knots"] {
        let swapped: Vec<Value> = skin["net"][k].as_array().unwrap().iter().rev().cloned().collect();
        assert_eq!(base[k].as_array().unwrap(), &swapped, "{body} {k}: the loft's net, u and v swapped");
    }
    let bound = face["bound"].as_f64().unwrap();
    assert!(bound > 0.0 && bound <= face["tolerance"].as_f64().unwrap(), "{body}: {face}");
}

/// `offset-of-a-lofted-face-twice-0.69.0.sc`, saved by SolidCraft 0.69.0 (`solidcraft-cli run
/// --save`): the lofted spline face "Skin" of the surface.offset tests (two fit-point splines in
/// XY and 30 up), offset by 2 (`Offset`, "Off"), and Off offset by -1 (`Offset Again`, "Off2"),
/// back towards the skin. 0.69.0 fitted each offset to a net: Off's net with 147 x 45 knots, Off2's
/// a fit of that fit with 298 x 99, none with its offset as its definition.
///
/// Opened and rebuilt, both are the nets 0.69.0 saved. An offset made in the design now keeps its
/// definition: the skin moved 2 has the loft's own net as its base. That one moved -1 composes from
/// the first base: the offset of an offset along the same normals is the base moved by the sum,
/// S + 2n - 1n = S + 1n, so its base is the loft's net too and its distance 1. Each lies within the
/// bodies' tolerance of the face 0.69.0 fitted, so the areas agree.
#[test]
fn offsets_0_69_0_saved_keep_their_nets_and_new_ones_keep_their_definition() {
    following_designs(|| {
        let mut s = opened("offset-of-a-lofted-face-twice-0.69.0.sc");
        sampled(&s);
        let saved = [area(&mut s, "Off"), area(&mut s, "Off2")];
        for _ in 0..2 {
            plain_on(&mut s, "Off", [147, 45]);
            plain_on(&mut s, "Off2", [298, 99]);
            rebuilt_the_same(&mut s);
        }
        for (body, was) in ["Off", "Off2"].into_iter().zip(saved) {
            let now = area(&mut s, body);
            assert!(rel(now, was) < 1e-9, "{body}: {was} saved, {now} rebuilt");
        }

        run(&mut s, "surface.offset", json!({"body": "Skin", "faces": [[15, 1, 15]], "distance": 2, "body_name": "New"}));
        let on_new = [11.399493083101898, 2.3072633405031193, 0.37346494647922795];
        run(&mut s, "surface.offset", json!({"body": "New", "faces": [on_new], "distance": -1, "body_name": "New2"}));
        let skin = info(&mut s, "Skin");
        for (body, distance, was) in [("New", 2.0, saved[0]), ("New2", 1.0, saved[1])] {
            keeps_offset(&mut s, body, &skin, distance);
            let now = area(&mut s, body);
            assert!(rel(now, was) < 1e-5, "{body}: {was} fitted by 0.69.0, {now} kept");
        }
    });
}

/// `offset-edit-face-0.69.2.sc`, saved by SolidCraft 0.69.2 (`solidcraft-cli run --save`): the skin
/// offset by 2 twice, "Off" and "Off2", each a 143 x 41 net, and one Edit Face of each. `Edit
/// Inside` moves a block of Off's inner points by 1.5 with every side held to g1; `Edit Side`
/// moves the whole of Off2's first row by -2, which an Edit Face does only on the very net it was
/// made on (else `net_changed`).
///
/// Opened and rebuilt, both edits are made on the nets they were made on: no error, the shapes
/// 0.69.2 saved. `Offset Two` redefined as it was keeps its net, so `Edit Side` still builds.
/// `Offset` changed to 1.9 gives another net, and `Edit Inside` follows it: the area is 0.69.2's
/// for the same change (1063.8311716913802).
#[test]
fn an_edit_face_0_69_2_saved_on_an_offset_still_edits_its_net() {
    following_designs(|| {
        let mut s = opened("offset-edit-face-0.69.2.sc");
        sampled(&s);
        let saved = [area(&mut s, "Off"), area(&mut s, "Off2")];
        let same = |s: &mut Session| {
            for (body, was) in ["Off", "Off2"].into_iter().zip(saved) {
                plain_on(s, body, [147, 45]);
                let now = area(s, body);
                assert!(rel(now, was) < 1e-9, "{body}: {was} saved, {now} now");
            }
        };
        same(&mut s);
        rebuilt_the_same(&mut s);
        same(&mut s);

        let again = json!({"body": "Skin", "faces": [[15, 1, 15]], "distance": 2, "body_name": "Off2"});
        run(&mut s, "timeline.redefine", json!({"feature": "Offset Two", "command": "surface.offset", "params": again}));
        builds(&s);
        same(&mut s);
        assert!(!s.doc.to_json().contains("keeps_definition"), "a redefine keeps what the feature had");
        run(&mut s, "timeline.edit", json!({"feature": "Offset", "set": {"distance": "1.9"}}));
        builds(&s);
        plain_on(&mut s, "Off", [148, 45]);
        let now = area(&mut s, "Off");
        assert!(rel(now, 1063.8311716913802) < 1e-9, "0.69.2's shape at 1.9: {now}");
    });
}

/// `offset-rebuild-0.69.2.sc`, saved by SolidCraft 0.69.2 (`solidcraft-cli run --save`): the skin
/// offset by 2 ("Off") and refitted by a Rebuild Surface to degree 3 with 12 x 4 spans within 0.2:
/// 15 x 7 points. Opened and rebuilt, it is the shape 0.69.2 saved, on 19 x 11 knots.
#[test]
fn a_rebuild_surface_0_69_2_saved_on_an_offset_still_rebuilds_it() {
    following_designs(|| {
        let mut s = opened("offset-rebuild-0.69.2.sc");
        sampled(&s);
        let was = area(&mut s, "Off");
        plain_on(&mut s, "Off", [19, 11]);
        rebuilt_the_same(&mut s);
        plain_on(&mut s, "Off", [19, 11]);
        let now = area(&mut s, "Off");
        assert!(rel(now, was) < 1e-9, "{was} saved, {now} rebuilt");
    });
}

/// The skin offset now, by 2 ("Off"), and what edits its net. Its net reads, said to stand for an
/// offset, untrimmed and open to an edit, and given back as it prints makes a plain sheet, said to
/// be that net and no more. An Edit Face takes it without Convert to freeform, as every release
/// took an offset, and says the face is a spline of its own now; with that choice it makes the same
/// shape and says nothing. Form mode gets to the net either way, too large for its mesh budget, as
/// 0.69.2's fitted net of this offset is. A Rebuild Surface needs no such choice, and gives the 15 x 7 points it gives the
/// net 0.69.2 fitted. Saved, opened and rebuilt, the offset before the edit gives bit for bit the
/// same net, which the saved edit counts on, so the shape is the same. All of it with Certify
/// geometry off, a new design's default, as with it on.
#[test]
fn a_new_offset_is_read_and_edited_on_its_certified_net() {
    following_designs(|| new_offset_read_and_edited(false));
    new_offset_read_and_edited(true);
}

/// [`a_new_offset_is_read_and_edited_on_its_certified_net`] with the design's Certify geometry
/// `certify`.
fn new_offset_read_and_edited(certify: bool) {
    // the fixture's features, all built here: nothing of 0.69.0's saved model
    let design = opened("offset-of-a-lofted-face-twice-0.69.0.sc").doc.to_json();
    let mut s = Session::new(solidcraft_doc::Document::from_json(&design).unwrap());
    if certify {
        run(&mut s, "document.certify_geometry", json!({"on": true}));
    }
    let make = |s: &mut Session, body: &str| {
        run(s, "surface.offset", json!({"body": "Skin", "faces": [[15, 1, 15]], "distance": 2, "body_name": body}));
        let read = net(s, body);
        assert_eq!((read["surface"].as_str(), read["trimmed"].as_bool()), (Some("offset"), Some(false)), "{body}");
        assert_eq!(read["editable"]["ok"], json!(true), "{body}: {}", read["editable"]);
        read
    };
    let first = make(&mut s, "Edited");
    let second = make(&mut s, "Untouched");
    assert!(first["control_points"] == second["control_points"], "the same offset gives the same net");
    make(&mut s, "Chosen");
    make(&mut s, "Refitted");
    // the read as it prints makes a sheet on that very net, a plain spline (Surface from Net)
    let copied = run(&mut s, "surface.from_net", json!({"net": first, "body_name": "Copied"}));
    assert_eq!(copied["surface"].as_str(), Some("spline"), "{copied}");
    let said = copied["param_warnings"].to_string();
    assert!(said.contains("on the net as given") && !said.contains("bound"), "no bound is claimed for it: {said}");
    let (kept, copy) = (area(&mut s, "Untouched"), area(&mut s, "Copied"));
    assert!(rel(copy, kept) < 1e-6, "{kept} kept, {copy} on its net");

    // the whole first row moved: an edit that is made only on the very net it was made on
    let points = &first["control_points"];
    let (at, cols) = (&points[0][0], points[0].as_array().unwrap().len());
    let moves: Vec<Value> = (0..cols).map(|j| json!({"at": [0, j], "by": [-2, 0, 0]})).collect();
    let edit = json!({"face": at, "body": "Edited", "moves": moves, "name": "Edit Side"});
    let mut asked = json!({"face": at, "body": "Edited"});
    for freeform in [false, true] {
        asked["freeform"] = json!(freeform);
        let why = s.execute("form.edit_face", &asked).unwrap_err().to_string();
        assert!(why.contains("mesh budget"), "freeform {freeform}, past the choice, to the net's size: {why}");
    }
    let mut chosen = edit.clone();
    chosen["body"] = json!("Chosen");
    chosen["name"] = json!("Edit Chosen");
    chosen["freeform"] = json!(true);
    let before = area(&mut s, "Edited");
    let made = s.execute("surface.edit_face", &edit).unwrap_or_else(|e| panic!("taken without Convert to freeform: {e}"));
    let said = made["param_warnings"].to_string();
    assert!(said.contains("a spline of its own"), "{made}");
    let quiet = run(&mut s, "surface.edit_face", chosen);
    assert!(!quiet["param_warnings"].to_string().contains("a spline of its own"), "chosen, so not said: {quiet}");
    let edited = area(&mut s, "Edited");
    assert!(edited == area(&mut s, "Chosen"), "the same edit either way");
    assert!(edited > before + 1.0, "a side 30 long moved out by 2: {before} before, {edited} after");
    assert_eq!(net(&mut s, "Edited")["surface"].as_str(), Some("spline"), "no longer the offset");
    let picked = json!([at]);
    let refit = json!({"faces": picked, "body": "Refitted", "degree": {"u": 3, "v": 3}, "spans": {"u": 12, "v": 4}, "tolerance": 0.2});
    let counts = run(&mut s, "surface.rebuild", refit)["faces"][0]["after"]["count"].clone();
    assert!(counts == json!({"u": 15, "v": 7}) || counts == json!({"u": 7, "v": 15}), "{counts}");
    builds(&s);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("offsets.sc");
    let shapes = |s: &mut Session| ["Edited", "Untouched", "Refitted"].map(|b| (area(s, b), net(s, b)["control_points"].clone()));
    let was = shapes(&mut s);
    run(&mut s, "file.save_as", json!({"path": path.to_string_lossy()}));
    // every feature evaluated again from the saved design alone, no saved model read
    let mut fresh = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    builds(&fresh);
    assert!(shapes(&mut fresh) == was, "built again from its features");
    let mut back = Session::default();
    run(&mut back, "doc.open", json!({"path": path.to_string_lossy()}));
    back.settle_recheck(true);
    builds(&back);
    assert!(shapes(&mut back) == was, "saved and opened");
    assert!(back.doc.to_json().contains("keeps_definition"));
}

/// A cubic Bézier profile `p` in XY that turns only one way, moved by `d` to its right (into the
/// hollow of an arch drawn from left to right): the hand values of what its offset cuts.
struct Arch {
    p: [[f64; 2]; 4],
}

impl Arch {
    /// The profile's point and derivative at `t`.
    fn at(&self, t: f64) -> ([f64; 2], [f64; 2]) {
        let [a, b, c, d] = self.p;
        let s = 1.0 - t;
        let point = [0, 1].map(|k| s * s * s * a[k] + 3.0 * s * s * t * b[k] + 3.0 * s * t * t * c[k] + t * t * t * d[k]);
        let along = [0, 1].map(|k| 3.0 * (s * s * (b[k] - a[k]) + 2.0 * s * t * (c[k] - b[k]) + t * t * (d[k] - c[k])));
        (point, along)
    }

    /// The profile moved by `d`, S + d (y', -x') / |S'|: its point at `t`.
    fn moved(&self, t: f64, d: f64) -> [f64; 2] {
        let ([x, y], [u, v]) = self.at(t);
        let l = u.det_hypot(v);
        [x + d * v / l, y - d * u / l]
    }

    /// The length of the profile moved by `d` and the area between it and y = `floor`, summed over
    /// 20 000 chords: each within 1e-8 of the curve's own.
    fn measures(&self, d: f64, floor: f64) -> (f64, f64) {
        let n = 20_000;
        let points: Vec<[f64; 2]> = (0..=n).map(|i| self.moved(f64::from(i) / f64::from(n), d)).collect();
        points.windows(2).fold((0.0, 0.0), |(length, area), w| {
            let ([x0, y0], [x1, y1]) = (w[0], w[1]);
            (length + (x1 - x0).det_hypot(y1 - y0), area + (x1 - x0) * (0.5 * (y0 + y1) - floor))
        })
    }

    /// The area between y = `floor` and the profile moved by `d` and carried on straight from both
    /// ends, `steep` down for one along, out to x = ±`out` or down to the floor, and the length of
    /// each straight end. The profile is the same either side of x = 0.
    fn carried_on(&self, d: f64, floor: f64, out: f64) -> (f64, f64) {
        let [x, y] = self.moved(0.0, d);
        let (_, [u, v]) = self.at(0.0);
        let steep = v / u;
        let run = (x + out).min((y - floor) / steep);
        let ends = run * (2.0 * (y - floor) - steep * run);
        (self.measures(d, floor).1 + ends, run * steep.det_hypot(1.0))
    }
}

/// The world, or the world turned about the origin by the rotation whose columns are thirds of
/// (2, 2, -1), (-1, 2, 2) and (2, -1, 2): no axis is left along another.
#[derive(Clone, Copy)]
struct Placed(bool);

impl Placed {
    fn at(self, p: [f64; 3]) -> Value {
        if !self.0 {
            return json!(p);
        }
        let images = [[2.0, 2.0, -1.0], [-1.0, 2.0, 2.0], [2.0, -1.0, 2.0]];
        json!([0, 1, 2].map(|k| p.iter().zip(&images).map(|(x, i)| x * i[k] / 3.0).sum::<f64>()))
    }

    /// The sketch `name` on the plane through `origin` along `x` and Y, with `curves` drawn.
    fn sketch(self, s: &mut Session, name: &str, origin: [f64; 3], x: [f64; 3], curves: &[(&str, Value)]) {
        let plane = json!({"origin": self.at(origin), "x_dir": self.at(x), "y_dir": self.at([0.0, 1.0, 0.0])});
        run(s, "sketch.create", json!({"name": name, "plane": plane}));
        for (command, params) in curves {
            run(s, command, params.clone());
        }
        run(s, "sketch.finish", json!({}));
    }

    /// The flat sheet `name` through `origin` along `x` and Y, over `[x0, x1, y0, y1]` from it.
    fn flat(self, s: &mut Session, name: &str, origin: [f64; 3], x: [f64; 3], over: [f64; 4]) {
        let sketch = format!("{name} outline");
        self.sketch(s, &sketch, origin, x, &[("sketch.line", rectangle(over))]);
        run(s, "surface.patch", json!({"sketch": sketch, "body_name": name}));
    }

    /// The sheet `name` of the cubic control-point splines `profiles`, one face each, from 5 below
    /// `z` to 25 above it.
    fn wall(self, s: &mut Session, name: &str, z: f64, profiles: &[[[f64; 2]; 4]]) {
        let sketch = format!("{name} profile");
        let curves: Vec<_> = profiles.iter().map(|p| ("sketch.spline.control_point", json!({"points": p}))).collect();
        self.sketch(s, &sketch, [0.0, 0.0, z - 5.0], [1.0, 0.0, 0.0], &curves);
        let ids: Vec<String> = (1..=profiles.len()).map(|i| format!("s{i}")).collect();
        run(s, "surface.extrude", json!({"sketch": sketch, "distance": 30, "body_name": name, "curves": ids}));
    }

    /// `body`'s faces at `at` offset by 2 into `name`, every one kept as its offset.
    fn offset(self, s: &mut Session, body: &str, name: &str, at: &[[f64; 3]]) {
        let faces: Vec<Value> = at.iter().map(|p| self.at(*p)).collect();
        run(s, "surface.offset", json!({"body": body, "faces": faces, "distance": 2, "body_name": name}));
        for face in 0..at.len() {
            let info = run(s, "inspect.face_kernel_info", json!({"body": name, "face": face}));
            assert_eq!((info["kind"].as_str(), info["blend"].as_str()), (Some("blend"), Some("offset")), "{name}: {info}");
        }
    }
}

fn rectangle([x0, x1, y0, y1]: [f64; 4]) -> Value {
    json!({"points": [[x0, y0], [x1, y0], [x1, y1], [x0, y1]], "closed": true})
}

/// `field` of each face of `body`, as `model.faces` gives it.
fn of_faces(s: &mut Session, body: &str, field: &str) -> Vec<Value> {
    let faces = run(s, "model.faces", json!({"body": body}));
    faces["faces"].as_array().unwrap().iter().map(|f| f[field].clone()).collect()
}

/// The two pieces `body`'s faces are cut into have these areas, in either order.
fn cut_into(s: &mut Session, body: &str, mut want: [f64; 2]) {
    let mut now: Vec<f64> = of_faces(s, body, "area").iter().map(|a| a.as_f64().unwrap()).collect();
    now.sort_by(f64::total_cmp);
    want.sort_by(f64::total_cmp);
    assert!(now.len() == 2 && now.iter().zip(want).all(|(a, b)| rel(*a, b) < NEAR), "{body}: {now:?}, not {want:?}");
}

/// How near a cut by an offset's net comes to the hand value: the net lies within the body's
/// tolerance of the exact offset, a few hundred-thousandths of these areas.
const NEAR: f64 = 2e-5;

/// The arch that cuts: it turns down 3 for 2 along at both ends.
const CUTTER: Arch = Arch { p: [[-6.0, 0.0], [-2.0, 6.0], [2.0, 6.0], [6.0, 0.0]] };

/// The areas the arch [`CUTTER`] moved by 2 cuts [-10, 10] x [-5, 15] into. It ends at x = ∓4.336,
/// y = -1.109, and carried on straight it meets y = -5 before the sides: 64.036 is below it.
fn cutters_areas() -> [f64; 2] {
    let (below, _) = CUTTER.carried_on(2.0, -5.0, 10.0);
    assert!((below - 64.0360863).abs() < 1e-6, "{below}");
    [below, 400.0 - below]
}

/// A new Surface Offset keeps its offset as its definition and counts as the spline face its net
/// is (tangency-labs/solidcraft#32919): it cuts, holds a round and is crossed as the same offset
/// did when it was the net alone. 0.73.0's offsets give every one of these numbers; its faces kept
/// as an offset (Thicken's) were refused by the four that carry the tool on past its edges, and
/// gave half the crossing.
///
/// The cutter is [`CUTTER`] moved by 2, which ends inside the sheet and the block and goes on
/// straight. Split Face cuts the 20 x 20 sheet into [`cutters_areas`], Split Body the block 20 high
/// on it into 20 times those, and Trim keeps the piece below.
///
/// Surface Fillet, r = 2 with extend, runs between an arch moved by 2 (it turns down 3 for 5 at both
/// ends; L is its length moved) and the flat sheet x, y in ±20. The wall keeps 23 of its 25 above
/// the sheet: 23 L. The round is a quarter tube whose centre runs along the arch moved by 4, a
/// section at angle a from the wall lying 2 (1 - cos a) further in than L: π L - 4 (π/2 - 1) θ, θ
/// the angle the arch turns through, 2 atan 0.6. The sheet keeps what is below the arch moved by 4,
/// carried on straight to x = ±20, and where the round ends, at the wall's ends, the strip 2 wide
/// between that and the arch moved by 2, two trapezoids.
///
/// An intersection curve of a face with a sheet tilted by 1 in 20 takes the face joined smoothly
/// to it too. The pair's ends turn down 3 for 5, so they are at x = ±(15 - 6/√34), y = -10/√34.
#[test]
fn a_new_offset_cuts_and_is_crossed_as_its_net_does() {
    for placed in [Placed(false), Placed(true)] {
        following_designs(|| offset_cuts_and_is_crossed(placed));
        offset_cuts_and_is_crossed(placed);
    }
}

/// [`a_new_offset_cuts_and_is_crossed_as_its_net_does`], the model where `placed` puts it.
fn offset_cuts_and_is_crossed(placed: Placed) {
    let x = [1.0, 0.0, 0.0];
    let mut s = Session::default();
    let s = &mut s;

    placed.wall(s, "Wall", 0.0, &[CUTTER.p]);
    placed.offset(s, "Wall", "Cutter", &[[0.0, 4.5, 10.0]]);
    let square = [-10.0, 10.0, -5.0, 15.0];
    placed.flat(s, "Face", [0.0; 3], x, square);
    placed.flat(s, "Sheet", [0.0; 3], x, square);
    placed.sketch(s, "Block outline", [0.0; 3], x, &[("sketch.line", rectangle(square))]);
    run(s, "solid.extrude", json!({"sketch": "Block outline", "distance": 20, "body_name": "Block"}));
    let tool = json!({"body": "Cutter", "point": placed.at([0.0, 2.5, 10.0])});
    let below = placed.at([0.0, -4.0, 0.0]);
    run(s, "solid.split_face", json!({"body": "Face", "faces": [below], "tool": tool}));
    run(s, "solid.split_body", json!({"body": "Block", "tool": tool}));
    run(s, "surface.trim", json!({"body": "Sheet", "tool": tool, "keep": below}));
    let [small, large] = cutters_areas();
    cut_into(s, "Face", [small, large]);
    let left = area(s, "Sheet");
    assert!(rel(left, small) < NEAR, "Trim: {left}, not {small}");
    let measured = run(s, "inspect.measure", json!({}));
    let mut volumes: Vec<f64> = measured["bodies"].as_array().unwrap().iter().filter_map(|b| b["volume_mm3"].as_f64()).collect();
    volumes.sort_by(f64::total_cmp);
    assert_eq!(volumes.len(), 2, "Split Body: {measured}");
    assert!(rel(volumes[0], 20.0 * small) < NEAR && rel(volumes[1], 20.0 * large) < NEAR, "Split Body: {volumes:?}");

    let arch = Arch { p: [[-15.0, 0.0], [-5.0, 6.0], [5.0, 6.0], [15.0, 0.0]] };
    placed.wall(s, "Arch", 100.0, &[arch.p]);
    placed.offset(s, "Arch", "Side", &[[0.0, 4.5, 110.0]]);
    placed.flat(s, "Ground", [0.0, 0.0, 100.0], x, [-20.0, 20.0, -20.0, 20.0]);
    let (a, b) = (json!({"body": "Side", "point": placed.at([0.0, 2.5, 118.0])}), json!({"body": "Ground", "point": placed.at([0.0, -2.5, 100.0])}));
    run(s, "surface.fillet", json!({"a": a, "b": b, "radius": 2, "extend": true}));
    let pi = std::f64::consts::PI;
    let (length, _) = arch.measures(2.0, 0.0);
    let ((_, near), (ground, far)) = (arch.carried_on(2.0, -20.0, 20.0), arch.carried_on(4.0, -20.0, 20.0));
    let want = 23.0 * length + pi * length - 4.0 * (0.5 * pi - 1.0) * 2.0 * 0.6f64.det_atan() + ground + 2.0 * (near + far);
    assert!((want - 1501.1325).abs() < 1e-3, "{want}");
    let filleted = area(s, "Side");
    assert!(rel(filleted, want) < NEAR, "Surface Fillet: {filleted}, not {want}");

    let pair = [[[-15.0, 0.0], [-10.0, 3.0], [-5.0, 5.0], [0.0, 5.0]], [[0.0, 5.0], [5.0, 5.0], [10.0, 3.0], [15.0, 0.0]]];
    placed.wall(s, "Pair", 200.0, &pair);
    placed.offset(s, "Pair", "Both", &[[3.0, 4.7, 210.0], [-3.0, 4.7, 210.0]]);
    placed.flat(s, "Tilted", [0.0, 0.0, 210.0], [1.0, 0.0, 0.05], [-22.0, 22.0, -12.0, 12.0]);
    crossing(s, "Crossing", "Both", placed.at([3.0, 2.7317, 210.0]), "Tilted");
    let ends = PAIR_ENDS.map(|[x, y]| placed.at([x, y, 210.0 + 0.05 * x]));
    crossed_between(s, "Crossing", &ends);

    assert_eq!(of_faces(s, "Cutter", "surface_type"), ["spline"]);
    assert_eq!(of_faces(s, "Both", "surface_type"), ["spline", "spline"]);
}

/// Where the pair of profiles that end at (±15, 0) turning down 3 for 5 ends moved by 2 inward:
/// 15 - 2 · 3/√34 and -2 · 5/√34.
const PAIR_ENDS: [[f64; 2]; 2] = [[13.971008489, -1.714985851], [-13.971008489, -1.714985851]];

/// The sketch `name` of the intersection curve of the face of `body` at `at` with the sheet `with`.
fn crossing(s: &mut Session, name: &str, body: &str, at: Value, with: &str) {
    run(s, "sketch.create", json!({"name": name, "plane": "XY"}));
    run(s, "sketch.intersection_curve", json!({"a": {"body": body, "face": at}, "b": {"body": with}}));
    run(s, "sketch.finish", json!({}));
}

/// The sketch `name` is one curve between the points `ends`.
fn crossed_between(s: &mut Session, name: &str, ends: &[Value; 2]) {
    let read = run(s, "sketch.inspect", json!({"sketch": name}));
    let [wire] = read["wires"].as_array().unwrap().as_slice() else { panic!("{name}: one curve: {read}") };
    let near = |a: &Value, b: &Value| (0..3).all(|k| (a[k].as_f64().unwrap() - b[k].as_f64().unwrap()).abs() < 1e-3);
    let [a, b] = ends;
    let either = (near(&wire["start"], a) && near(&wire["end"], b)) || (near(&wire["start"], b) && near(&wire["end"], a));
    assert!(either, "{name}: from {a} to {b}: {wire}");
}

/// Whether the sketch `name` says that its intersection curve leaves faces out.
fn leaves_faces_out(s: &mut Session, name: &str) -> bool {
    let read = run(s, "timeline.inspect", json!({"feature": name}));
    assert!(read["error"].is_null(), "{name}: {read}");
    read["warning"].as_str().is_some_and(|said| said.contains("leaves out the faces joined smoothly to it"))
}

/// What `model.faces` says of a new offset is what it said of the net alone: the offset by 2 of a
/// flat net is a spline that is flat, facing as it did; that of a quarter of a torus's outer side,
/// ring 20 and tube 5, held as a rational net, is the torus of tube 7.
#[test]
fn a_new_offset_is_named_by_its_net() {
    let knots = |k: [i32; 2]| json!({"u": k.map(|v| vec![v; 4]).concat(), "v": k.map(|v| vec![v; 4]).concat()});
    let flat: Vec<Vec<[i32; 3]>> = (0..4).map(|i| (0..4).map(|j| [10 * i, 10 * j, 0]).collect()).collect();
    let w = 0.5f64.sqrt();
    let quarter = [[1.0, 0.0, 1.0], [1.0, 1.0, w], [0.0, 1.0, 1.0]];
    let tube = [[25.0, 0.0, 1.0], [25.0, 5.0, w], [20.0, 5.0, 1.0]];
    let points = quarter.map(|[a, b, _]| tube.map(|[r, z, _]| [a * r, b * r, z]));
    let weights = quarter.map(|[.., v]| tube.map(|[.., t]| v * t));
    let mut s = Session::default();
    let net = json!({"degree": {"u": 3, "v": 3}, "knots": knots([0, 1]), "control_points": flat});
    run(&mut s, "surface.from_net", json!({"net": net, "body_name": "Flat"}));
    let half = [0, 0, 0, 1, 1, 1];
    let net = json!({"degree": {"u": 2, "v": 2}, "knots": {"u": half, "v": half}, "control_points": points, "weights": weights});
    run(&mut s, "surface.from_net", json!({"net": net, "body_name": "Ring"}));
    let world = Placed(false);
    world.offset(&mut s, "Flat", "Flat moved", &[[15.0, 15.0, 0.0]]);
    world.offset(&mut s, "Ring", "Ring moved", &[[25.0 * w, 25.0 * w, 0.0]]);
    assert_eq!(of_faces(&mut s, "Flat moved", "surface_type"), ["spline"]);
    let (was, now) = (of_faces(&mut s, "Flat", "plane_normal"), of_faces(&mut s, "Flat moved", "plane_normal"));
    let z = |n: &[Value]| n[0][2].as_f64().unwrap_or_else(|| panic!("flat: {n:?}"));
    assert!((z(&now) - z(&was)).abs() < 1e-9 && z(&now).abs() > 1.0 - 1e-9, "{was:?} {now:?}");
    assert_eq!(of_faces(&mut s, "Ring moved", "surface_type"), ["torus"]);
    let torus = &of_faces(&mut s, "Ring moved", "torus")[0];
    let (major, minor) = (torus["major"].as_f64().unwrap(), torus["minor"].as_f64().unwrap());
    assert!((major - 20.0).abs() < 1e-3 && (minor - 7.0).abs() < 1e-3, "{torus}");
}

/// `offset-cut-and-crossed-0.73.0.sc`, saved by SolidCraft 0.73.0 (`solidcraft-cli run --save`):
/// the pair of profiles of [`a_new_offset_cuts_and_is_crossed_as_its_net_does`] offset by 2 ("Q",
/// the net alone) and thickened by 2 ("T", whose inner faces that release already kept as offsets),
/// each crossed by the tilted sheet "H" from the same point: "On Offset" is the whole curve, "On
/// Thicken" stops at the joint (0, 3, 10). [`CUTTER`]'s sheet is offset ("Moved") and thickened
/// ("Thick") too, and Moved has cut "Floor".
///
/// Opened and rebuilt, it is what was saved, the half curve too, which the design may be built on.
/// A crossing made in it now is whole on both, and Thick's inner face cuts a sheet as Moved cut
/// Floor, which 0.73.0 refused.
///
/// The half curve is not given without a word: "On Thicken" says that it leaves faces out. "On
/// Offset" does too once Q is deleted and made again, as it was, before it: Q keeps its offset then,
/// and the curve, still marked as saved, stops at the joint where 0.73.0 gives the whole one.
#[test]
fn cuts_and_crossings_0_73_0_saved_on_offsets_stay_as_they_were() {
    following_designs(|| {
        let mut s = opened("offset-cut-and-crossed-0.73.0.sc");
        sampled(&s);
        let whole = PAIR_ENDS.map(|[x, y]| json!([x, y, 10.0 + 0.05 * x]));
        let half = [whole[0].clone(), json!([0, 3, 10])];
        for _ in 0..2 {
            crossed_between(&mut s, "On Offset", &whole);
            crossed_between(&mut s, "On Thicken", &half);
            cut_into(&mut s, "Floor", cutters_areas());
            rebuilt_the_same(&mut s);
        }
        // every feature evaluated again from the design alone, no saved model read
        let mut fresh = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        builds(&fresh);
        crossed_between(&mut fresh, "On Offset", &whole);
        crossed_between(&mut fresh, "On Thicken", &half);
        assert_eq!(["On Offset", "On Thicken"].map(|name| leaves_faces_out(&mut fresh, name)), [false, true]);

        run(&mut fresh, "timeline.roll_to", json!({"feature": "OffsetSurface1"}));
        run(&mut fresh, "timeline.delete", json!({"feature": "OffsetSurface1"}));
        let faces = json!([[3, 4.7, 10], [-3, 4.7, 10]]);
        run(&mut fresh, "surface.offset", json!({"body": "P", "faces": faces, "distance": 2, "body_name": "Q"}));
        run(&mut fresh, "timeline.roll_to", json!({"position": "end"}));
        builds(&fresh);
        crossed_between(&mut fresh, "On Offset", &half);
        assert!(leaves_faces_out(&mut fresh, "On Offset"));

        for body in ["Q", "T"] {
            let name = format!("New on {body}");
            crossing(&mut s, &name, body, json!([3, 2.7317, 10]), "H");
            crossed_between(&mut s, &name, &whole);
            assert!(!leaves_faces_out(&mut s, &name));
        }
        Placed(false).flat(&mut s, "Second", [0.0, 0.0, -60.0], [1.0, 0.0, 0.0], [-10.0, 10.0, -5.0, 15.0]);
        let tool = json!({"body": "Thick", "point": [0, 2.5, -50]});
        run(&mut s, "solid.split_face", json!({"body": "Second", "faces": [[0, -4, -60]], "tool": tool}));
        cut_into(&mut s, "Second", cutters_areas());
        builds(&s);
    });
}

/// The same design with "H" cut short to x < -2 before it is built: the face of T that "On Thicken" was
/// made on, x > 0, no longer meets it, and the one joined smoothly to that face still does. The link is
/// lost, as one that meets nothing is, and its sketch says how to take the other face too. The link on
/// Q, a plain net that was never alone, ends where H does.
#[test]
fn a_saved_crossing_left_with_nothing_says_how_to_take_the_faces_beside_it() {
    following_designs(|| {
        let saved = opened("offset-cut-and-crossed-0.73.0.sc");
        let mut design: Value = serde_json::from_str(&saved.doc.to_json()).unwrap();
        let outline = design["features"].as_array_mut().unwrap().iter_mut().find(|f| f["name"] == "SH").unwrap();
        let mut moved = 0;
        for point in outline["sketch"]["points"].as_array_mut().unwrap() {
            if point["pos"][0].as_f64() == Some(22.0) {
                point["pos"][0] = json!(-2.0);
                moved += 1;
            }
        }
        assert_eq!(moved, 2, "the far side of H's outline: {outline}");
        let mut s = Session::new(solidcraft_doc::Document::from_json(&design.to_string()).unwrap());
        builds(&s);
        let said = |s: &mut Session, name: &str| {
            let read = run(s, "timeline.inspect", json!({"feature": name}));
            read["warning"].as_str().unwrap_or_default().to_string()
        };
        let lost = said(&mut s, "On Thicken");
        assert!(lost.contains("projected reference lost") && lost.contains("projects to nothing"), "{lost}");
        assert!(leaves_faces_out(&mut s, "On Thicken") && lost.contains("delete it and make it again"), "{lost}");
        let whole = said(&mut s, "On Offset");
        assert!(!whole.contains("lost") && !leaves_faces_out(&mut s, "On Offset"), "{whole}");
        crossing(&mut s, "Again", "T", json!([-3, 2.7317, 10]), "H");
        assert!(!leaves_faces_out(&mut s, "Again"));
    });
}

/// The areas of `body`'s faces, the smallest first.
fn areas(s: &mut Session, body: &str) -> Vec<f64> {
    let mut areas: Vec<f64> = of_faces(s, body, "area").iter().map(|a| a.as_f64().unwrap()).collect();
    areas.sort_by(f64::total_cmp);
    areas
}

/// Whether each of `now` is the area at its place in `want`.
fn are(now: &[f64], want: &[f64]) -> bool {
    now.len() == want.len() && now.iter().zip(want).all(|(a, b)| rel(*a, *b) < NEAR)
}

/// The sheet [-10, 10] x [-5, 15], split along y = -0.5, cut by [`CUTTER`]'s arch moved by 2, whose
/// ends are at y = -1.109: what is under the arch of the upper face, 15.1759, and of the lower face
/// where the arch is carried on straight past its ends.
fn two_faces_under_the_cutter() -> [f64; 2] {
    let points: Vec<[f64; 2]> = (0..=20_000).map(|i| CUTTER.moved(f64::from(i) / 20_000.0, 2.0)).collect();
    let upper: f64 = points.windows(2).map(|w| (w[1][0] - w[0][0]) * (0.5 * (w[0][1] + w[1][1]) + 0.5).max(0.0)).sum();
    assert!((upper - 15.1758969).abs() < 1e-6, "{upper}");
    [upper, cutters_areas()[0] - upper]
}

/// Whether the feature `name` says that it takes an offset face only as far as it reaches.
fn says_as_reached(s: &mut Session, name: &str) -> bool {
    let read = run(s, "timeline.inspect", json!({"feature": name}));
    assert!(read["error"].is_null(), "{name}: {read}");
    read["warning"].as_str().is_some_and(|said| said.contains("only as far as that face reaches"))
}

/// `offset-tools-as-reached-0.74.0.sc`, saved by SolidCraft 0.74.0 (`solidcraft-cli run --save`), its
/// `cache/` taken out, so it opens with nothing but its features: 0.74.0 opened it so and gave the
/// areas below. [`CUTTER`]'s sheet thickened by 2 ("Arch Thick", whose inner face that release kept as an
/// offset) cuts three sheets of [`two_faces_under_the_cutter`]: a Trim, a Split Face of both faces, and
/// a Mutual Trim with that face copied ("Inner"). 0.74.0 cut the upper face and left the lower one whole.
///
/// They stay so, though the same cuts made now go on through the lower face, and each says it is kept
/// as saved. "Trim Long" was made on a sheet that ended at y = -1, then the sheet was made longer, to
/// y = -5: 0.74.0 refused it. It has no result to keep, and cuts whole.
#[test]
fn cuts_0_74_0_saved_without_their_shapes_stay_as_they_were() {
    following_designs(|| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-tools-as-reached-0.74.0.sc");
        let mut s = Session::default();
        run(&mut s, "doc.open", json!({"path": path}));
        sampled(&s);
        let [upper, lower] = two_faces_under_the_cutter();
        let cuts = ["Trim Two Faces", "Split Two Faces", "Mutual Trim"];
        let as_saved = |s: &mut Session| {
            for (body, want) in [("Trimmed", vec![upper, 90.0]), ("Split", vec![upper, 90.0, 310.0 - upper]), ("Mutual", vec![upper, 90.0])] {
                let now = areas(s, body);
                assert!(are(&now, &want), "{body}: {now:?}, not {want:?}");
            }
            let long = areas(s, "Long");
            assert!(are(&long, &[upper + lower]), "{long:?}");
            assert_eq!(cuts.map(|name| says_as_reached(s, name)), [true; 3]);
            assert!(!says_as_reached(s, "Trim Long"));
            builds(s);
        };
        as_saved(&mut s);
        let mut again = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        as_saved(&mut again);

        run(&mut s, "timeline.delete", json!({"feature": "Trim Two Faces"}));
        let tool = json!({"body": "Arch Thick", "point": [0, 2.5, 10]});
        run(&mut s, "surface.trim", json!({"body": "Trimmed", "tool": tool, "keep": [0, -4, 0], "name": "Trim Again"}));
        let trimmed = areas(&mut s, "Trimmed");
        assert!(are(&trimmed, &[upper, lower]), "made again: {trimmed:?}");
        assert!(!says_as_reached(&mut s, "Trim Again") && says_as_reached(&mut s, "Split Two Faces"));
        builds(&s);
    });
}

/// The saved cuts of `offset-tools-as-reached-0.74.0.sc` given a Surface Offset made now, which keeps its
/// offset. 0.74.0 had a plain net there and carried it on past its edges, so each cuts both faces,
/// 15.1759 and 48.8597 (0.74.0's own answers, by the same steps), and none says it is kept as saved:
/// the offset the Mutual Trim cuts with deleted and made again under its name, from the arch by 2;
/// the Trim and the Split Face edited to a new offset.
///
/// The Trim edited with its tool left as it was still keeps its result. Its tool picked again, on the
/// same face at another point, it cuts as a new Trim does.
#[test]
fn cuts_0_74_0_saved_take_a_new_offset_as_a_new_cut_does() {
    following_designs(|| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-tools-as-reached-0.74.0.sc");
        let open = || {
            let mut s = Session::default();
            run(&mut s, "doc.open", json!({"path": path}));
            s
        };
        let [upper, lower] = two_faces_under_the_cutter();
        // after the feature `after`, `gone` deleted, the arch offset by 2 as `body`
        let new_offset = |s: &mut Session, after: &str, gone: Option<&str>, body: &str| {
            run(s, "timeline.rollback", json!({"feature": after}));
            if let Some(gone) = gone {
                run(s, "timeline.delete", json!({"feature": gone}));
            }
            run(s, "surface.offset", json!({"body": "Arch", "faces": [[0, 4.5, 10]], "distance": 2, "body_name": body}));
            run(s, "timeline.rollback", json!({"position": "end"}));
        };
        let trim = |s: &mut Session, body: &str, point: [f64; 3], keep: [f64; 3]| {
            let params = json!({"body": "Trimmed", "tool": {"body": body, "point": point}, "keep": keep});
            run(s, "timeline.redefine", json!({"feature": "Trim Two Faces", "command": "surface.trim", "params": params}));
            builds(s);
            areas(s, "Trimmed")
        };

        let mut s = open();
        new_offset(&mut s, "OffsetSurface1", Some("OffsetSurface1"), "Inner");
        builds(&s);
        let mutual = areas(&mut s, "Mutual");
        assert!(are(&mutual, &[upper, lower]), "the offset made again: {mutual:?}");
        assert!(!says_as_reached(&mut s, "Mutual Trim") && says_as_reached(&mut s, "Trim Two Faces"));

        let (at, keep) = ([0.0, 2.5, 10.0], [0.0, -4.0, 0.0]);
        let mut s = open();
        new_offset(&mut s, "SplitFace1", None, "New");
        let now = trim(&mut s, "New", at, keep);
        assert!(are(&now, &[upper, lower]), "a new offset as the tool: {now:?}");
        assert!(!says_as_reached(&mut s, "Trim Two Faces"));
        let params = json!({"body": "Split", "faces": [[0, -4, 0], [0, 10, 0]], "tool": {"body": "New", "point": at}});
        run(&mut s, "timeline.redefine", json!({"feature": "Split Two Faces", "command": "solid.split_face", "params": params}));
        builds(&s);
        let split: f64 = areas(&mut s, "Split").iter().filter(|a| !are(&[**a], &[310.0 - upper])).sum();
        assert!(rel(split, 90.0 + upper) < NEAR && areas(&mut s, "Split").len() == 5, "the lower face is cut too: {split}");
        assert!(!says_as_reached(&mut s, "Split Two Faces"));

        let mut s = open();
        let now = trim(&mut s, "Arch Thick", at, [1.0, -4.0, 0.0]);
        assert!(are(&now, &[upper, 90.0]) && says_as_reached(&mut s, "Trim Two Faces"), "the tool left as it was: {now:?}");
        let now = trim(&mut s, "Arch Thick", [0.0, 2.5, 12.0], keep);
        assert!(are(&now, &[upper, lower]) && !says_as_reached(&mut s, "Trim Two Faces"), "the tool picked again: {now:?}");
    });
}

/// `offset-tools-by-face-0.75.0.sc`, saved by SolidCraft 0.75.0 (`solidcraft-cli run --save`), its
/// `cache/` taken out. A Mutual Trim ("Three") cuts the sheet of [`two_faces_under_the_cutter`] by two others:
/// the inner face of [`CUTTER`]'s sheet thickened by 2, copied ("Inner"), which that release kept as an offset
/// and took only as far as it reaches; and "Side", the wall over the curve (0, -2), (1, 0), (1, 8), (0, 20)
/// moved by 1, which was a plain net there and was carried on past its end at y = -2.447.
///
/// So 0.75.0 left, of the lower face, all of it left of Side, 48.01787, and of the upper face what is
/// under the arch and left of Side, 11.99148: both by integrating the two moved curves, Side straight past
/// its end. It stays so with Side's offset deleted and made again, which now keeps its offset: that
/// face is carried on as its net was, and Inner's still is not.
#[test]
fn a_cut_0_75_0_saved_goes_by_each_offset_face_it_cuts_by() {
    following_designs(|| {
        let mut s = opened_without_shapes("offset-tools-by-face-0.75.0.sc");
        let as_saved = |s: &mut Session| {
            let now = areas(s, "Flat");
            assert!(are(&now, &[11.991_477, 48.017_874]), "{now:?}");
            assert!(says_as_reached(s, "Three"));
            builds(s);
        };
        as_saved(&mut s);

        run(&mut s, "timeline.rollback", json!({"feature": "Side Offset"}));
        run(&mut s, "timeline.delete", json!({"feature": "Side Offset"}));
        run(&mut s, "surface.offset", json!({"body": "Wall", "faces": [[0.75, 5.25, 10]], "distance": 1, "body_name": "Side"}));
        run(&mut s, "timeline.rollback", json!({"position": "end"}));
        as_saved(&mut s);
    });
}

/// The extrudes of `offset-tools-by-face-0.75.0.sc`, from y = -5 up to the inner face of the thickened arch: "Up
/// In", x in [-2, 2], lies wholly under that face, and "Up Past", x in [-6, 2], runs past its end at x = -4.336
/// and ends on the solid's wall there, so that it takes the face as it reaches. Each is 5 deep: 143.88969
/// and 243.79425 by integrating the moved curve, as 0.75.0 made them and their mirror images.
///
/// A mirror makes each of its sources again as that source is marked. One of the saved Up In and an
/// extrude made now past the face's end has nothing kept as saved, though Up In is marked; one of the
/// saved Up Past and an extrude made now has.
#[test]
fn a_mirror_of_saved_and_new_extrudes_takes_the_face_as_each_does() {
    following_designs(|| {
        let mut s = opened_without_shapes("offset-tools-by-face-0.75.0.sc");
        let (inside, past) = (143.889_69, 243.794_25);
        let volumes = |s: &mut Session, want: [(&str, f64); 2]| {
            let measured = run(s, "inspect.measure", json!({}));
            for (body, want) in want {
                let now = measured["bodies"].as_array().unwrap().iter().find(|b| b["name"] == json!(body)).unwrap()["volume_mm3"].as_f64().unwrap();
                assert!(rel(now, want) < NEAR, "{body}: {now}, not {want}");
            }
        };
        volumes(&mut s, [("In", inside), ("Past", past)]);
        volumes(&mut s, [("In M", inside), ("Past M", past)]);
        let said = ["Up In", "Mirror In", "Up Past", "Mirror Past"].map(|name| says_as_reached(&mut s, name));
        assert_eq!(said, [false, false, true, true]);

        run(&mut s, "timeline.rollback", json!({"feature": "Mirror Past"}));
        let mut up = |[x0, x1]: [f64; 2], z: f64, body: &str| {
            let plane = json!({"origin": [0, -5, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
            run(&mut s, "sketch.create", json!({"plane": plane, "name": body}));
            run(&mut s, "sketch.line", rectangle([x0, x1, z, z + 5.0]));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": body, "to": [0, 2.5, z + 2.5], "body_name": body, "name": format!("Up {body}")}));
        };
        up([-2.0, 2.0], -4.0, "New In");
        up([-6.0, 2.0], 18.0, "New Past");
        let plane = json!({"origin": [40, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]});
        for (name, features, bodies) in
            [("New Is Past", ["Up In", "Up New Past"], ["A", "B"]), ("Saved Is Past", ["Up Past", "Up New In"], ["C", "D"])]
        {
            run(&mut s, "solid.mirror", json!({"features": features, "plane": plane, "body_names": bodies, "name": name}));
        }
        builds(&s);
        volumes(&mut s, [("A", inside), ("B", past)]);
        volumes(&mut s, [("C", past), ("D", inside)]);
        let said = ["Up New Past", "New Is Past", "Saved Is Past"].map(|name| says_as_reached(&mut s, name));
        assert_eq!(said, [false, false, true]);
    });
}

/// `offset-cuts-two-faces-0.73.0.sc`, saved by SolidCraft 0.73.0 (`solidcraft-cli run --save`):
/// [`CUTTER`]'s sheet thickened by 2 ("Thick", whose inner face that release kept as an offset), and
/// two sheets of [`two_faces_under_the_cutter`]. A Trim by that face kept what is below it of
/// "Trimmed", and a Split Face cut both faces of "Split". 0.73.0 cut only as far as the face
/// reached: it left the lower faces whole (20 x 4.5 = 90), with 15.1759 of the upper ones under the
/// arch.
///
/// The open shows both as they were saved, and built again they are the same, with the saved shapes and
/// from the features alone.
///
/// "Half" is one half of the offset by 0.5 of a turned face made in two halves, "Turned", the other
/// deleted. It stays as it was. A new offset of Turned, which keeps its definition, is a face a half
/// too: 2 faces and 3 edges, and Delete Face takes one of them, as 0.75.0 gives by the same steps.
#[test]
fn cuts_through_two_faces_0_73_0_saved_on_an_offset_stay_as_they_were() {
    following_designs(|| {
        let mut s = opened("offset-cuts-two-faces-0.73.0.sc");
        sampled(&s);
        let [upper, _] = two_faces_under_the_cutter();
        let half = area(&mut s, "Half");
        assert!((half - 126.80613).abs() < 1e-4, "{half}");

        let saved = |s: &mut Session| {
            let (trimmed, split) = (areas(s, "Trimmed"), areas(s, "Split"));
            assert!(are(&trimmed, &[upper, 90.0]), "as saved: {trimmed:?}");
            assert!(are(&split, &[upper, 90.0, 310.0 - upper]), "as saved: {split:?}");
        };
        saved(&mut s);
        rebuilt_the_same(&mut s);
        saved(&mut s);
        let mut fresh = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        builds(&fresh);
        saved(&mut fresh);
        assert!(rel(area(&mut fresh, "Half"), half) < 1e-6);

        let q = 5.125 * std::f64::consts::FRAC_1_SQRT_2;
        let faces = json!([[0, q, 60.0 + q], [0, -q, 60.0 + q]]);
        run(&mut s, "surface.offset", json!({"body": "Turned", "faces": faces, "distance": 0.5, "body_name": "New"}));
        let measured = run(&mut s, "inspect.measure", json!({}));
        let new = measured["bodies"].as_array().unwrap().iter().find(|b| b["name"] == json!("New")).unwrap().clone();
        assert_eq!((new["faces"].as_u64(), new["edges"].as_u64()), (Some(2), Some(3)), "a face a half: {new}");
        assert!(rel(new["area_mm2"].as_f64().unwrap(), 2.0 * half) < NEAR, "{new}");

        // Converted to NURBS, a half gives up its offset, and is a face of its own as before.
        let f = 4.625 * std::f64::consts::FRAC_1_SQRT_2;
        for y in [f, -f] {
            let made = run(&mut s, "surface.convert_to_nurbs", json!({"body": "New", "faces": [[0, y, 60.0 + f]]}));
            assert_eq!((&made["faces"][0]["was"], &made["faces"][0]["already"]), (&json!("offset"), &json!(false)), "{made}");
            let measured = run(&mut s, "inspect.measure", json!({}));
            let new = measured["bodies"].as_array().unwrap().iter().find(|b| b["name"] == json!("New")).unwrap().clone();
            assert_eq!((new["faces"].as_u64(), new["edges"].as_u64()), (Some(2), Some(3)), "each half its own: {new}");
            assert!(rel(new["area_mm2"].as_f64().unwrap(), 253.61226002370438) < NEAR, "{new}");
        }

        // One half deleted leaves the other, whether the halves keep their offset or not.
        run(&mut s, "surface.offset", json!({"body": "Turned", "faces": faces, "distance": 0.5, "body_name": "Kept"}));
        for body in ["New", "Kept"] {
            run(&mut s, "face.delete", json!({"body": body, "faces": [[0, f, 60.0 + f]], "heal": false}));
            let left = areas(&mut s, body);
            assert!(are(&left, &[half]), "{body}: {left:?}");
        }
        builds(&s);
    });
}

/// Convert to NURBS takes a face that keeps its offset (#32919) and puts it on the net
/// `model.control_net` reads there: the same points, knots and weights, the area as it was, no
/// definition after, and the reply says it was an `offset` and not a spline already. Asked again it
/// is one already, and left. A new Surface Offset of [`CUTTER`]'s wall, whose area 0.74.0 gives as
/// 349.93595 on the net it fitted, and the inner face of the wall's Thicken (0.74.0: 349.93598),
/// whose solid keeps its volume and its other faces. Undo gives the offset back; built again from
/// the features, and saved and opened, the shapes are the same. All of it with Certify geometry off
/// and on.
#[test]
fn a_kept_offset_converts_to_the_net_it_is_read_on() {
    following_designs(|| offset_converted(false));
    offset_converted(true);
}

/// [`a_kept_offset_converts_to_the_net_it_is_read_on`] with the design's Certify geometry `certify`.
fn offset_converted(certify: bool) {
    let mut s = Session::default();
    if certify {
        run(&mut s, "document.certify_geometry", json!({"on": true}));
    }
    let placed = Placed(false);
    placed.wall(&mut s, "Wall", 0.0, &[CUTTER.p]);
    placed.offset(&mut s, "Wall", "Cutter", &[[0.0, 4.5, 10.0]]);
    run(&mut s, "surface.thicken", json!({"bodies": ["Wall"], "thickness": 2, "body_name": "Thick"}));
    let volume = |s: &mut Session| {
        let m = run(s, "inspect.measure", json!({}));
        m["bodies"].as_array().unwrap().iter().find(|b| b["name"] == json!("Thick")).unwrap()["volume_mm3"].as_f64().unwrap()
    };
    let (solid, faces) = (volume(&mut s), of_faces(&mut s, "Thick", "name"));
    let at = json!([0, 2.5, 10]);
    let read = |s: &mut Session, body: &str| run(s, "model.control_net", json!({"body": body, "face": at}));
    let unchecked = |s: &Session, body: &str| s.model.state().body(body).unwrap().body.unchecked_faces();
    for (body, area) in [("Cutter", 349.93594929998255), ("Thick", 349.93597896928156)] {
        let before = read(&mut s, body);
        assert_eq!((before["surface"].as_str(), before["trimmed"].as_bool()), (Some("offset"), Some(false)), "{body}");
        assert!(body == "Thick" || unchecked(&s, body).len() == usize::from(!certify), "{body}");
        let made = run(&mut s, "surface.convert_to_nurbs", json!({"body": body, "faces": [at]}));
        assert!(made["warning"].is_null(), "{body}: {made}");
        let face = made["faces"][0].clone();
        assert_eq!((&face["was"], &face["already"], &face["exact"]), (&json!("offset"), &json!(false), &json!(true)), "{body}: {face}");
        let areas = ["area_mm2_before", "area_mm2_after"].map(|k| face[k].as_f64().unwrap());
        assert!(rel(areas[0], areas[1]) < 1e-6 && rel(areas[1], area) < NEAR, "{body}: {areas:?}, not {area}");
        let after = read(&mut s, body);
        assert_eq!(after["surface"], face["now"], "{body}");
        assert!(matches!(after["surface"].as_str(), Some("spline" | "rational_spline")), "{body}: {}", after["surface"]);
        for k in ["degree", "count", "knots", "control_points", "weights", "trimmed", "editable"] {
            assert!(after[k] == before[k], "{body}: the net's {k} is as it was read");
        }
        let index = face["face"].clone();
        let kernel = run(&mut s, "inspect.face_kernel_info", json!({"body": body, "face": index}));
        assert!(kernel["blend"].is_null() && kernel["offset"].is_null() && kernel["bound"].is_null(), "{body}: {kernel}");
        assert!(!unchecked(&s, body).contains(&(face["face"].as_u64().unwrap() as usize)), "{body}: no bound is left to prove");
        let again = run(&mut s, "surface.convert_to_nurbs", json!({"body": body, "faces": [at]}));
        assert_eq!(again["faces"][0]["already"], json!(true), "{body}: {again}");
        assert!(again["warning"].to_string().contains("already on a B-spline surface"), "{body}: {again}");
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert!(read(&mut s, body)["surface"] == json!("offset"), "{body}: undone");
        run(&mut s, "edit.redo", json!({}));
    }
    assert!(rel(volume(&mut s), solid) < 1e-6);
    assert_eq!(of_faces(&mut s, "Thick", "name"), faces);
    builds(&s);

    let nets = |s: &mut Session| ["Cutter", "Thick"].map(|body| read(s, body));
    let was = nets(&mut s);
    let mut fresh = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
    builds(&fresh);
    assert!(nets(&mut fresh) == was, "built again from its features");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("converted.sc");
    run(&mut s, "file.save_as", json!({"path": path.to_string_lossy()}));
    let mut back = Session::default();
    run(&mut back, "doc.open", json!({"path": path.to_string_lossy()}));
    let said = back.settle_recheck(true);
    assert!(said.is_empty(), "nothing differs: {said:?}");
    builds(&back);
    assert!(nets(&mut back) == was, "saved and opened");
}

/// A saved model that marks a face as a net fitted to its offset while the face's record keeps the
/// offset: the record's word goes, and the mark is dropped. The mark on the plain spline sheet it
/// was offset from is kept.
#[test]
fn a_saved_fitted_mark_on_a_kept_offset_is_dropped() {
    let mut s = Session::default();
    let world = Placed(false);
    world.wall(&mut s, "Wall", 0.0, &[CUTTER.p]);
    world.offset(&mut s, "Wall", "Cutter", &[[0.0, 4.5, 10.0]]);
    let mut saved = s.model.saved(&s.doc).expect("the model saves");
    for body in saved.records["model_bodies"].as_array_mut().unwrap() {
        body["fitted_faces"] = json!([[0, 0.5]]);
    }
    let adopted = solidcraft_doc::Model::adopt(&s.doc, &saved).expect("adopted");
    let fitted = |body: &str| adopted.state().body(body).unwrap().body.fitted_faces();
    assert_eq!((fitted("Wall"), fitted("Cutter")), (vec![(0, 0.5)], Vec::new()));
}

/// The volume of `body`, a solid.
fn solid(s: &mut Session, body: &str) -> f64 {
    let m = run(s, "inspect.measure", json!({}));
    let bodies = m["bodies"].as_array().unwrap();
    bodies.iter().find(|b| b["name"] == json!(body)).unwrap_or_else(|| panic!("{body}: {m}"))["volume_mm3"].as_f64().unwrap()
}

/// The volume between [`CUTTER`]'s wall moved by `a` and by `b`, `height` tall, its ends square to
/// it: L (b - a) - θ (b² - a²) / 2 for each mm of height, L the arch's length and θ the angle it
/// turns through, 2 atan 1.5 (it leaves its ends 3 for 2).
fn between(a: f64, b: f64, height: f64) -> f64 {
    let (length, _) = CUTTER.measures(0.0, 0.0);
    let turned = 2.0 * 1.5_f64.det_atan();
    height * (length * (b - a) - 0.5 * turned * (b * b - a * a))
}

/// Offset Face and the other direct edits take a face that keeps its offset, and the faces beside
/// it, as 0.74.0 does (tangency-labs/solidcraft#32919). A face that keeps its offset by 2 and is
/// moved 0.5 is known again as moved by 0.5; stated as the wall's offset by 2.5, it was taken for
/// one that hadn't moved, and the edit was refused with "moved no face onto its new surface".
///
/// The wall's Thicken by 2, and the same solid with that face taken off and a new Surface Offset
/// stitched in: 30 tall, 817.807. The face moved out and in by 0.5, in two moves and by Press Pull,
/// slid along itself, and with the outer one; the top moved up 2 and put onto a plane there.
#[test]
fn a_face_that_keeps_its_offset_is_edited_as_0_74_0_does() {
    following_designs(|| kept_face_edited(false));
    kept_face_edited(true);
}

/// [`a_face_that_keeps_its_offset_is_edited_as_0_74_0_does`] with the design's Certify geometry
/// `certify`.
fn kept_face_edited(certify: bool) {
    let kept = [0.0, 2.5, 10.0];
    let offset = |at: &[[f64; 3]], distance: f64| ("solid.offset_face", json!({"faces": at, "distance": distance}));
    let edits = [
        (vec![offset(&[kept], 0.5)], between(0.0, 2.5, 30.0)),
        (vec![offset(&[kept], -0.5)], between(0.0, 1.5, 30.0)),
        (vec![offset(&[kept], 0.3), offset(&[[0.0, 2.2, 10.0]], 0.2)], between(0.0, 2.5, 30.0)),
        (vec![offset(&[kept, [0.0, 4.5, 10.0]], 0.25)], between(-0.25, 2.25, 30.0)),
        (vec![("solid.press_pull", json!({"face": kept, "distance": 0.5}))], between(0.0, 2.5, 30.0)),
        (vec![("solid.transform_face", json!({"face": kept, "translate": [0, 0, 1]}))], between(0.0, 2.0, 30.0)),
        (vec![offset(&[[0.0, 3.5, 25.0]], 2.0)], between(0.0, 2.0, 32.0)),
        (
            vec![("solid.replace_face", json!({"faces": [[0, 3.5, 25]], "target": {"origin": [0, 0, 27], "normal": [0, 0, 1]}}))],
            between(0.0, 2.0, 32.0),
        ),
    ];
    for stitched in [false, true] {
        for (edit, want) in &edits {
            let mut s = Session::default();
            if certify {
                run(&mut s, "document.certify_geometry", json!({"on": true}));
            }
            let world = Placed(false);
            world.wall(&mut s, "Wall", 0.0, &[CUTTER.p]);
            run(&mut s, "surface.thicken", json!({"bodies": ["Wall"], "thickness": 2, "body_name": "Thick"}));
            if stitched {
                run(&mut s, "face.delete", json!({"body": "Thick", "faces": [kept], "heal": false}));
                world.offset(&mut s, "Wall", "Lid", &[[0.0, 4.5, 10.0]]);
                run(&mut s, "surface.stitch", json!({"bodies": ["Thick", "Lid"]}));
            }
            let was = solid(&mut s, "Thick");
            assert!(rel(was, between(0.0, 2.0, 30.0)) < 1e-6, "stitched {stitched}: {was}");
            for (command, params) in edit {
                let mut params = params.clone();
                params[if *command == "solid.press_pull" { "face_body" } else { "body" }] = json!("Thick");
                run(&mut s, command, params);
            }
            builds(&s);
            let now = solid(&mut s, "Thick");
            assert!(rel(now, *want) < 1e-6, "stitched {stitched}, certified {certify}, {edit:?}: {now}, not {want}");
        }
    }
}

/// `thickened-wall-faces-moved-0.74.0.sc`, saved by SolidCraft 0.74.0 (`solidcraft-cli run --save`):
/// [`CUTTER`]'s wall, "Wall", and five Thickens of it by 2, whose far face keeps its offset. That
/// face is moved out 0.5 by Offset Face ("Offset"), out 0.3 and then 0.2 ("Twice"), in 0.5 by Press
/// Pull ("Pulled") and slid 1 along itself by Move Face ("Slid"); the last has its top moved up 2
/// ("Taller").
///
/// Opened and rebuilt, all are what 0.74.0 saved, with no edit refused, and so they are built again
/// from the design alone. The moved face moves again: 0.5 more is the wall 3 thick.
#[test]
fn faces_0_74_0_moved_on_a_thicken_still_move() {
    following_designs(|| {
        let mut s = opened("thickened-wall-faces-moved-0.74.0.sc");
        sampled(&s);
        let want = [
            ("Offset", between(0.0, 2.5, 30.0)),
            ("Twice", between(0.0, 2.5, 30.0)),
            ("Pulled", between(0.0, 1.5, 30.0)),
            ("Slid", between(0.0, 2.0, 30.0)),
            ("Taller", between(0.0, 2.0, 32.0)),
        ];
        let stands = |s: &mut Session| {
            for (body, volume) in want {
                let now = solid(s, body);
                assert!(rel(now, volume) < 1e-6, "{body}: {now}, not {volume}");
            }
        };
        stands(&mut s);
        rebuilt_the_same(&mut s);
        stands(&mut s);
        let mut fresh = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        builds(&fresh);
        stands(&mut fresh);
        run(&mut s, "solid.offset_face", json!({"body": "Offset", "faces": [[0, 2, 10]], "distance": 0.5}));
        builds(&s);
        let now = solid(&mut s, "Offset");
        assert!(rel(now, between(0.0, 3.0, 30.0)) < 1e-6, "{now}");
    });
}

/// The area of each sheet and the area and volume of each solid of the design, by name.
fn sizes(s: &mut Session) -> Vec<(String, f64, Option<f64>)> {
    let m = run(s, "inspect.measure", json!({}));
    let of = |b: &Value| (b["name"].as_str().unwrap().to_owned(), b["area_mm2"].as_f64().unwrap(), b["volume_mm3"].as_f64());
    m["bodies"].as_array().unwrap().iter().map(of).collect()
}

/// `offset-thicken-shell-0.75.0.sc`, saved by the SolidCraft 0.75.0 release (`solidcraft-cli run
/// --save`): a spline loft ("Skin") with its Surface Offset by 2 ("Off"), then trimmed round by a
/// tube, offset by 1.5 ("Round Off") and thickened by 1 ("Plate"); another such loft thickened by 2
/// and shelled 0.2 thick ("Block"); an arch wall thickened by 2, its far face moved out 0.5 by
/// Offset Face ("Moved").
///
/// Every command that makes an offset gives the saved areas and volumes again to 1e-9: rebuilt on
/// open, recomputed, built from the design alone, and with the first offset's distance changed and
/// changed back, by Undo and by hand.
#[test]
fn offsets_0_75_0_saved_are_built_again_to_the_last_digits() {
    following_designs(|| {
        let mut s = opened("offset-thicken-shell-0.75.0.sc");
        sampled(&s);
        // as 0.75.0 measures them
        let saved = [
            ("Skin", 274.640169947146, None),
            ("Off", 1022.9332871641659, None),
            ("Rod", 2261.946710584651, None),
            ("Round Off", 278.69086155052713, None),
            ("Plate", 613.5196848191449, Some(276.279227835856)),
            ("Thin Skin", 1032.6375973221147, None),
            ("Block", 4477.234569156263, Some(446.42798816311404)),
            ("Arch Wall", 467.87120086621223, None),
            ("Moved", 1004.0169642148536, Some(985.4041637591891)),
        ];
        let stand = |s: &mut Session, when: &str| {
            builds(s);
            let now = sizes(s);
            assert_eq!(now.len(), saved.len(), "{when}: {now:?}");
            for ((name, area, volume), (body, was, held)) in now.iter().zip(saved) {
                assert_eq!(name, body, "{when}");
                assert!(rel(*area, was) <= 1e-9, "{when}: {body}'s area is {area}, saved {was}");
                assert_eq!(volume.is_some(), held.is_some(), "{when}: {body}");
                if let (Some(v), Some(held)) = (volume, held) {
                    assert!(rel(*v, held) <= 1e-9, "{when}: {body}'s volume is {v}, saved {held}");
                }
            }
        };
        stand(&mut s, "opened");
        rebuilt_the_same(&mut s);
        run(&mut s, "timeline.compute_all", json!({}));
        stand(&mut s, "recomputed");
        let mut fresh = Session::new(solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap());
        stand(&mut fresh, "from the design alone");
        let distance = |s: &mut Session, to: &str| {
            run(s, "parameters.change", json!({"name": "d1", "expression": to}));
        };
        distance(&mut s, "2.25");
        builds(&s);
        let further = area(&mut s, "Off");
        assert!(rel(further, 1022.9332871641659) > 1e-3, "{further}");
        run(&mut s, "edit.undo", json!({}));
        stand(&mut s, "undone");
        distance(&mut s, "2.25");
        distance(&mut s, "2");
        stand(&mut s, "changed back");
    });
}
