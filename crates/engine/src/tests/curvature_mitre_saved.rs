use super::*;

/// The curvature-continuous section of radius 1 at a square corner, at `t` in `[0, 1]`: how far
/// it lies in from the wall and down from the top. It is the blend, by `(1 - t)^3` and `t^3`, of
/// the wall's and the top's lines, each run from its own rail towards the corner, with the
/// thumbweight `w` at which it takes off the circle's area, `1 - pi/4` (checked by
/// [`the_section_takes_off_the_circles_area`]).
fn section(t: f64) -> [f64; 2] {
    let w = -0.525_212_404_587_558_1;
    let (a, b) = ((1.0 - t).det_powi(3), t.det_powi(3));
    [b * (1.0 - (1.0 - t) / (1.0 - w * t)) / (a + b), a * (1.0 - t / (1.0 - w + w * t)) / (a + b)]
}

/// The integral over the section of `f(x)` by depth, and by the section's own length, `x` being
/// how far in from the wall it is (the midpoint rule, extrapolated once: right to 1e-10).
fn over_section(f: impl Fn(f64) -> f64) -> [f64; 2] {
    let sum = |n: usize| {
        let mut s = [0.0; 2];
        for i in 0..n {
            let at = |k: f64| section((i as f64 + k) / n as f64);
            let ([x0, y0], [x1, y1], x) = (at(0.0), at(1.0), at(0.5)[0]);
            s[0] += f(x) * (y0 - y1);
            s[1] += f(x) * (x1 - x0).det_hypot(y1 - y0);
        }
        s
    };
    let (rough, fine) = (sum(4000), sum(8000));
    [0, 1].map(|k| (4.0 * fine[k] - rough[k]) / 3.0)
}

/// The volume and area of a bar 20 long whose outline is an arc of radius 10 over `degrees` and
/// its chord, both of its top's edges rounded `r` curvature-continuously. Both walls stand square
/// to the top, so at each depth the bar's outline is the arc and chord moved in by the section's
/// `x`: an arc of radius `10 - x` and a chord `x` further from the centre.
fn rounded_bar(degrees: f64, r: f64) -> [f64; 2] {
    let chord = 10.0 * (degrees.to_radians() / 2.0).det_cos();
    let outline = |x: f64| {
        let (radius, off) = (10.0 - x, chord + x);
        let (angle, half) = ((off / radius).det_acos(), (radius * radius - off * off).sqrt());
        [radius * radius * angle - off * half, 2.0 * radius * angle + 2.0 * half]
    };
    let [area, around] = outline(0.0);
    let taken = over_section(|x| area - outline(r * x)[0])[0] * r;
    let round = over_section(|x| outline(r * x)[1])[1] * r;
    [20.0 * area - taken, area + outline(r)[0] + (20.0 - r) * around + round]
}

/// The one body's volume, area and face count.
fn bar(s: &mut Session) -> ([f64; 2], u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    let body = &m["bodies"][0];
    ([body["volume_mm3"].as_f64().unwrap(), body["area_mm2"].as_f64().unwrap()], body["faces"].as_u64().unwrap())
}

fn open(file: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
    let mut opened = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut opened, "doc.open", json!({"path": path}));
    opened
}

#[track_caller]
fn rounded_right(s: &mut Session, want: [f64; 2]) {
    let (got, faces) = bar(s);
    assert!((got[0] - want[0]).abs() < 1e-7 && (got[1] - want[1]).abs() < 5e-5 && faces == 6, "{got:?} against {want:?}, {faces} faces");
}

/// The section [`rounded_bar`] integrates, against two known values it is not made from: its
/// area `1 - pi/4`, and its first moment, 0.0474559669443.
#[test]
fn the_section_takes_off_the_circles_area() {
    let (area, moment) = (over_section(|x| x)[0], over_section(|x| x * x / 2.0)[0]);
    assert!((area - (1.0 - PI / 4.0)).abs() < 1e-9, "{area}");
    assert!((moment - 0.047_455_966_944_3).abs() < 1e-9, "{moment}");
}

/// Two curvature-continuous rounds that meet on one face are mitred section by section since
/// #35644 (the blend family's pending result version, `blend-g2-section-mitre.txt`); 0.69.0
/// traced the mitre. Where its trace closed, 0.69.0 saved the right solid with the rounds'
/// area a little short: by 0.0030 mm² on a quarter circle's bar rounded 0.5, and by 0.0013 mm² on
/// a 135° one rounded 1. Opened, each is shown as saved, and rebuilt once with the right area.
/// The two agree within the bodies' own tolerances, so nothing is said and nothing is unsaved.
#[test]
fn curvature_rounds_that_meet_saved_by_0_69_0_reopen_as_the_same_solid() {
    for (file, degrees, r, short) in
        [("curvature-rounds-arc-and-chord-90-0.69.0.sc", 90.0, 0.5, 0.0030), ("curvature-rounds-arc-and-chord-135-0.69.0.sc", 135.0, 1.0, 0.0013)]
    {
        let want = rounded_bar(degrees, r);
        let mut opened = open(file);
        let (saved, faces) = bar(&mut opened);
        assert!((saved[0] - want[0]).abs() < 1e-7 && faces == 6, "{file} as saved: {saved:?} against {want:?}, {faces} faces");
        assert!((want[1] - saved[1] - short).abs() < 1e-4, "{file}: the area 0.69.0 saved, {saved:?} against {want:?}");
        let said = opened.settle_recheck(true);
        assert!(said.is_empty() && !opened.is_dirty(), "{file}: {said:?}");
        rounded_right(&mut opened, want);
        assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{file}: {:?}", opened.model.results);
    }
}

/// Where its trace stopped short, 0.69.0 refused the rounds ("not a closed solid"): the 135° bar,
/// its rounds edited from 1 to 2, was saved with the bar's edges sharp. This build makes them, so
/// opened, the bar is shown as saved, the rebuild says it came out differently and keeps it, and
/// Undo shows it rounded.
#[test]
fn curvature_rounds_that_meet_refused_by_0_69_0_build_when_opened() {
    let turn = 135f64.to_radians();
    let sharp = 20.0 * 50.0 * (turn - turn.det_sin());
    let mut opened = open("curvature-rounds-arc-and-chord-refused-0.69.0.sc");
    let ([saved, _], _) = bar(&mut opened);
    assert!((saved - sharp).abs() < 1e-7, "as 0.69.0 saved it: {saved} against {sharp}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Bar came out differently") && said.contains("Undo"), "{said}");
    let ([kept, _], _) = bar(&mut opened);
    assert!((kept - sharp).abs() < 1e-7, "kept as saved: {kept} against {sharp}");
    run(&mut opened, "edit.undo", json!({}));
    rounded_right(&mut opened, rounded_bar(135.0, 2.0));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}

/// Two blocks 40 wide, each with a post on it whose front turns at x = 0 (by 1 and by 45 degrees)
/// and whose walls are drafted 5 degrees. 0.69.0 rounded the first post's foot 2
/// curvature-continuously and saved it; the second's it refused ("not a closed solid"). Since
/// #36224 drafted walls' rounds are mitred section by section too. Opened, the first rebuilds as
/// the same solid with nothing said, and the second's foot rounds: each part is its own mirror
/// image, so its two rounds have one area.
#[test]
fn curvature_rounds_of_drafted_walls_saved_by_0_69_0_reopen_and_the_refused_ones_build() {
    let volumes = |s: &mut Session| -> Vec<f64> {
        let m = run(s, "inspect.measure", json!({}));
        m["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect()
    };
    let rounds = |s: &mut Session, body: &str| -> Vec<f64> {
        let m = run(s, "model.faces", json!({"body": body}));
        let curved = m["faces"].as_array().unwrap().iter().filter(|f| f["surface_type"] != "plane");
        curved.map(|f| f["area"].as_f64().unwrap()).collect()
    };
    let mut opened = open("curvature-rounds-drafted-0.69.0.sc");
    let saved = volumes(&mut opened);
    let said = opened.settle_recheck(true);
    assert!(said.is_empty() && !opened.is_dirty(), "{said:?}");
    for (was, now) in saved.iter().zip(volumes(&mut opened)) {
        assert!((was - now).abs() < 1e-5, "{was} saved, {now} rebuilt");
    }
    let foot = 10.0 * 22.5f64.to_radians().det_tan();
    run(&mut opened, "solid.fillet", json!({"edges": [[50, -foot, 0], [70, -foot, 0]], "radius": 2, "type": "curvature", "body": "Sharp"}));
    for body in ["Wide", "Sharp"] {
        let areas = rounds(&mut opened, body);
        assert!(areas.len() == 2 && (areas[0] - areas[1]).abs() < 1e-5, "{body}: {areas:?}");
    }
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
}
