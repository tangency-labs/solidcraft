//! Insert Airfoil: once the coordinate file is picked, or the file dialog is closed without one to
//! draw a NACA section from its number (#15529), the section is placed on the sketch (its chord
//! in millimetres, which share of the chord the position places and the angle turns about, the
//! position, the angle, and whether it is mirrored) with a live preview, and OK adds it (#14202).

use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::{Field, Numeric};
use serde_json::{Value, json};

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};

/// Largest chord the dialog takes, in mm.
const MAX_CHORD: f64 = 1e6;

/// The number the window starts with when no file was picked: a common general-purpose section.
const FIRST_NACA: &str = "2412";

/// The section being placed: its file or its NACA number, and how it goes into the sketch. `x` and `y` are where
/// the pivot lands; the section turns about it.
#[derive(Clone, Debug, PartialEq)]
pub struct Airfoil {
    /// Empty when no file was picked.
    pub path: String,
    /// The number of a NACA 4- or 5-digit section. It is drawn in place of the file unless blank.
    pub naca: String,
    /// The NACA section's trailing edge comes to a point.
    pub sharp: bool,
    /// Millimetres, above 0.
    pub chord: f64,
    /// A share of the chord: 0 the leading edge, 0.25 the quarter chord, 1 the trailing edge.
    pub pivot: f64,
    pub x: f64,
    pub y: f64,
    /// Degrees, counter-clockwise.
    pub angle: f64,
    /// Mirrored across the chord line.
    pub flip: bool,
}

/// Open the placement for the picked `path`, or for a NACA section when there is none. The chord
/// starts at 100 mm and the pivot at the
/// quarter chord, where wing sections are stacked and turned; the position, angle and mirror
/// start at the command's own defaults.
pub fn open(app: &mut SolveApp, path: Option<String>) {
    let naca = if path.is_none() { FIRST_NACA } else { "" }.to_string();
    let path = path.unwrap_or_default();
    let airfoil = Airfoil { path, naca, sharp: false, chord: 100.0, pivot: 0.25, x: 0.0, y: 0.0, angle: 0.0, flip: false };
    app.dialog = Some(Dialog::new(Kind::InsertAirfoil(airfoil), Vec::new()));
}

pub fn title() -> &'static str {
    "INSERT AIRFOIL"
}

pub fn rows(host: &mut impl ToolBody, a: &mut Airfoil) {
    if !a.path.is_empty() {
        let name = std::path::Path::new(&a.path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| a.path.clone());
        host.show([Field::value("file", tr!("ui.file"), &name).with_help(&a.path)]);
    }
    let hint = if a.path.is_empty() { FIRST_NACA } else { tr!("insert_airfoil.from_file") };
    host.show([Field::text("naca", tr!("insert_airfoil.naca"), &mut a.naca, hint)
        .with_help(tr!("insert_airfoil.naca_help"))
        .target("dialog:insert_airfoil:naca")]);
    if let Some(why) = number_refusal(a) {
        host.show([Field::error_status("naca_refused", &crate::i18n::tr_diagnostic(&why)).target("dialog:insert_airfoil:refused")]);
    }
    if !a.naca.trim().is_empty() {
        host.show([Field::toggle("sharp", tr!("insert_airfoil.sharp"), &mut a.sharp)
            .with_help(tr!("insert_airfoil.sharp_help"))
            .target("dialog:insert_airfoil:sharp")]);
    }
    host.show([
        Field::numeric("chord", Numeric::Number(tr!("insert_airfoil.chord"), &mut a.chord, 0.001..=MAX_CHORD, 1.0, " mm"))
            .target("dialog:insert_airfoil:chord"),
        Field::numeric("pivot", Numeric::Number(tr!("insert_airfoil.pivot"), &mut a.pivot, -10.0..=10.0, 0.01, ""))
            .with_help(tr!("insert_airfoil.pivot_help"))
            .target("dialog:insert_airfoil:pivot"),
        Field::numeric("x", Numeric::Number("X", &mut a.x, -1e9..=1e9, 0.5, " mm")).target("dialog:insert_airfoil:x"),
        Field::numeric("y", Numeric::Number("Y", &mut a.y, -1e9..=1e9, 0.5, " mm")).target("dialog:insert_airfoil:y"),
        Field::numeric("angle", Numeric::Number(tr!("ui.angle"), &mut a.angle, -360.0..=360.0, 1.0, "°")).target("dialog:insert_airfoil:angle"),
        Field::toggle("flip", tr!("ui.flip"), &mut a.flip).target("dialog:insert_airfoil:flip"),
    ]);
}

/// Why the NACA number names no section. It shows under the number, where a small window has it in
/// sight, and it is a number to correct, so the window offers nothing to report.
pub fn number_refusal(a: &Airfoil) -> Option<String> {
    let naca = a.naca.trim();
    match (naca.is_empty(), a.path.is_empty()) {
        (true, true) => Some(tr!("insert_airfoil.no_number").to_string()),
        (true, false) => None,
        _ => solidcraft_engine::io::naca_airfoil(naca, a.sharp).err().map(|e| e.to_string()),
    }
}

/// The command OK runs (and the preview shows).
pub fn commands(a: &Airfoil) -> Result<Vec<(String, Value)>, String> {
    if !(a.chord.is_finite() && a.chord > 0.0 && a.chord <= MAX_CHORD) {
        return Err("the chord must be above 0".into());
    }
    if !a.pivot.is_finite() {
        return Err("the pivot must be a number".into());
    }
    if !(a.x.is_finite() && a.y.is_finite()) {
        return Err("the position must be a number".into());
    }
    if !a.angle.is_finite() {
        return Err("the angle must be a number".into());
    }
    if let Some(why) = number_refusal(a) {
        return Err(why);
    }
    let mut params = json!({"chord": a.chord, "pivot": a.pivot, "at": [a.x, a.y], "angle": a.angle, "flip": a.flip});
    let naca = a.naca.trim();
    if !naca.is_empty() {
        params["naca"] = json!(naca);
        params["sharp"] = json!(a.sharp);
    } else {
        params["path"] = json!(a.path);
    }
    Ok(vec![("sketch.insert_airfoil".to_string(), params)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::{Harness, handle_at};

    /// A six-point section with an open trailing edge, as a Selig file.
    fn dat_file(name: &str) -> String {
        let dir = std::env::temp_dir().join(format!("solidcraft-insert-airfoil-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(name);
        std::fs::write(&path, "Six\n1 0.002\n0.5 0.06\n0.1 0.04\n0 0\n0.1 -0.03\n0.5 -0.04\n1 -0.002\n").unwrap();
        path.to_string_lossy().to_string()
    }

    fn points(h: &Harness) -> Vec<cad_values::Vec2> {
        let st = h.app.session.world_state().unwrap();
        let sk = &st.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        sk.points.iter().map(|p| p.pos).collect()
    }

    /// How many curves the active sketch holds (a new sketch has points of its own, no curves).
    fn curves(h: &Harness) -> usize {
        let st = h.app.session.world_state().unwrap();
        st.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch.curves.len()
    }

    fn has(pts: &[cad_values::Vec2], x: f64, y: f64) -> bool {
        pts.iter().any(|p| (p.x - x).abs() < 1e-9 && (p.y - y).abs() < 1e-9)
    }

    /// Insert Airfoil asks for the file, then places it: the chord, pivot, position and angle
    /// set where the section goes before OK adds it, in one undo step.
    #[test]
    fn a_picked_airfoil_is_placed_before_it_is_added() {
        let mut h = Harness::new();
        let path = dat_file("six.dat");
        let picked = path.clone();
        h.app.services.pick_open = Some(Box::new(move |_| Box::pin(std::future::ready(Some(picked.clone())))));
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        h.app.start("sketch.insert_airfoil");
        h.frames(3);
        let Some(Kind::InsertAirfoil(a)) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("no placement: {:?}", h.app.status) };
        assert_eq!((a.path.as_str(), a.chord, a.pivot, a.x, a.y, a.angle, a.flip), (path.as_str(), 100.0, 0.25, 0.0, 0.0, 0.0, false));
        assert!(handle_at("dialog:insert_airfoil:chord").is_some() && handle_at("dialog:insert_airfoil:flip").is_some(), "the fields are drawn");
        assert_eq!(curves(&h), 0, "nothing is added before OK");
        // The section is previewed where it would go: the spline and the trailing-edge line.
        h.step(&json!({"until": {"count": {"name": "sketch_preview_curves", "value": 2}}})).unwrap();
        if let Some(Kind::InsertAirfoil(a)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            (a.chord, a.pivot, a.x, a.y) = (200.0, 0.5, 10.0, 5.0);
        }
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let pts = points(&h);
        // The pivot (half the chord) sits at (10, 5): the nose 100 mm before it, the tail 100 mm
        // after it, 0.4 mm apart; the spline and the line across the open trailing edge.
        assert!(has(&pts, -90.0, 5.0) && has(&pts, 110.0, 5.4) && has(&pts, 110.0, 4.6), "{pts:?}");
        assert_eq!(curves(&h), 2);
        h.app.run("edit.undo", json!({})).unwrap();
        h.settle();
        assert_eq!(curves(&h), 0, "one undo removes the section");
    }

    /// The angle turns the section about the pivot, and Flip mirrors it across the chord line.
    #[test]
    fn the_angle_turns_about_the_pivot_and_flip_mirrors() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        open(&mut h.app, Some(dat_file("turned.dat")));
        h.frames(2);
        assert!(handle_at("dialog:insert_airfoil:pivot").is_some() && handle_at("dialog:insert_airfoil:angle").is_some());
        if let Some(Kind::InsertAirfoil(a)) = h.app.dialog.as_mut().map(|d| &mut d.kind) {
            (a.chord, a.pivot, a.x, a.y, a.angle, a.flip) = (100.0, 0.25, 10.0, 5.0, 90.0, true);
        }
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none());
        let pts = points(&h);
        // Turned a quarter: the chord runs up y, the nose 25 mm below the pivot, the tail 75 mm
        // above it; mirrored, the upper side (the file's +y) lies at +x.
        assert!(has(&pts, 10.0, -20.0) && has(&pts, 16.0, 30.0) && has(&pts, 6.0, 30.0), "{pts:?}");
    }

    /// Cancel adds nothing; a chord of 0 or below is refused, as is one that is not a number.
    #[test]
    fn cancelling_the_placement_adds_nothing_and_a_bad_chord_is_refused() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        open(&mut h.app, Some(dat_file("cancel.dat")));
        h.frames(2);
        let good =
            Airfoil { path: "x.dat".into(), naca: String::new(), sharp: false, chord: 100.0, pivot: 0.25, x: 0.0, y: 0.0, angle: 0.0, flip: false };
        assert!(commands(&good).is_ok());
        for chord in [0.0, -5.0, f64::NAN, f64::INFINITY] {
            assert_eq!(commands(&Airfoil { chord, ..good.clone() }).unwrap_err(), "the chord must be above 0");
        }
        assert!(commands(&Airfoil { pivot: f64::NAN, ..good.clone() }).is_err());
        assert!(commands(&Airfoil { angle: f64::INFINITY, ..good.clone() }).is_err());
        h.step(&json!({"key": "Escape"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none());
        assert_eq!(curves(&h), 0, "nothing added");
    }

    /// #15529: with the file dialog closed and no file picked, the window draws a NACA section from
    /// its number. The number is previewed, a wrong one is refused with the reason and adds nothing,
    /// and OK adds the section in one undo step.
    #[test]
    fn a_naca_number_draws_a_section_without_a_file() {
        let mut h = Harness::new();
        h.app.services.pick_open = Some(Box::new(move |_| Box::pin(std::future::ready(None))));
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.settle();
        h.app.start("sketch.insert_airfoil");
        h.frames(3);
        assert!(handle_at("dialog:insert_airfoil:naca").is_some() && handle_at("dialog:insert_airfoil:sharp").is_some(), "the fields are drawn");
        h.step(&json!({"until": {"count": {"name": "sketch_preview_curves", "value": 2}}})).unwrap();
        let set = |h: &mut Harness, number: &str, sharp: bool| {
            let Some(Kind::InsertAirfoil(a)) = h.app.dialog.as_mut().map(|d| &mut d.kind) else { panic!("no window") };
            (a.naca, a.sharp, a.pivot) = (number.into(), sharp, 0.0);
        };
        set(&mut h, "26012", false);
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        let error = h.app.dialog.as_ref().and_then(|d| d.error.clone()).unwrap_or_default();
        assert!(error.contains("the second digit of a 5-digit number is 1 to 5"), "{error}");
        assert_eq!(curves(&h), 0, "nothing is added");
        assert!(handle_at("dialog:insert_airfoil:refused").is_some(), "the reason shows under the number");
        assert!(handle_at("dialog:create_issue").is_none(), "a mistyped number is nothing to report");
        set(&mut h, "0012", true);
        h.frames(2);
        assert!(handle_at("dialog:insert_airfoil:refused").is_none(), "a good number has no reason under it");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.settle();
        assert!(h.app.dialog.is_none(), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let pts = points(&h);
        assert!(has(&pts, 0.0, 0.0) && has(&pts, 100.0, 0.0), "{pts:?}");
        assert_eq!(curves(&h), 1, "a sharp trailing edge needs no line across it");
        h.app.run("edit.undo", json!({})).unwrap();
        h.settle();
        assert_eq!(curves(&h), 0, "one undo removes the section");
    }

    /// A number typed over a picked file draws the NACA section, a blank one the file.
    #[test]
    fn a_number_is_drawn_in_place_of_the_picked_file() {
        let mut h = Harness::new();
        open(&mut h.app, Some("x.dat".into()));
        let Some(Kind::InsertAirfoil(mut a)) = h.app.dialog.as_ref().map(|d| d.kind.clone()) else { panic!("no window") };
        assert_eq!((a.path.as_str(), a.naca.as_str()), ("x.dat", ""));
        let params = commands(&a).unwrap().remove(0).1;
        assert!(params["path"] == "x.dat" && params.get("naca").is_none(), "{params}");
        a.naca = " 23012 ".into();
        let params = commands(&a).unwrap().remove(0).1;
        assert!(params["naca"] == "23012" && params.get("path").is_none(), "{params}");
        (a.path, a.naca) = (String::new(), " ".into());
        assert_eq!(commands(&a).unwrap_err(), "Type the number of a NACA section");
    }
}
