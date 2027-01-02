//! Offset Face on the top of a bent sheet: the round of each bend that rolls on the top follows it.

use super::*;

/// The volume of the only body and its number of faces.
fn sheet(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    assert_eq!(m["body_count"], 1, "{m}");
    let b = &m["bodies"][0];
    (b["volume_mm3"].as_f64().unwrap(), b["faces"].as_u64().unwrap())
}

/// A sheet `t` thick and 50 wide, flat for 30, bent up at one end and down at the other with `r`
/// inside, each leg 18 long; the flat's top is moved in by `d`. The up bend's inside round and the
/// down bend's outside round go with the top, so the section loses `d` over the 30, over `r` at the
/// up bend and over `r + t` at the down bend. From some depth on it was refused ("its offset's
/// loops cross"): each bend's inside corner, sharp until its round is back, reaches past the round
/// outside it, and the two bends have that round on opposite sides of the sheet.
#[test]
fn the_top_of_a_sheet_bent_up_and_down_moves_in_by_most_of_its_thickness() {
    let half = 0.5_f64.sqrt();
    for (t, r) in [(2.5, 2.5), (3.0, 3.0), (1.0, 1.0), (2.0, 3.0)] {
        for share in [0.3, 0.6, 0.8, 0.9] {
            let (d, big) = (share * t, r + t);
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"plane": "XZ", "name": "S"}));
            let mut line = |points: Value| run(&mut s, "sketch.line", json!({"points": points}));
            line(json!([[0, 0], [30, 0]]));
            line(json!([[30.0 + big, big], [30.0 + big, big + 18.0], [30.0 + r, big + 18.0], [30.0 + r, big]]));
            line(json!([[30, t], [0, t]]));
            line(json!([[-big, -r], [-big, -r - 18.0], [-r, -r - 18.0], [-r, -r]]));
            let mut arc = |start: [f64; 2], end: [f64; 2], through: [f64; 2]| {
                run(&mut s, "sketch.arc.three_point", json!({"start": start, "end": end, "through": through}));
            };
            arc([30.0, 0.0], [30.0 + big, big], [30.0 + big * half, big - big * half]);
            arc([30.0 + r, big], [30.0, t], [30.0 + r * half, big - r * half]);
            arc([0.0, t], [-big, -r], [-big * half, big * half - r]);
            arc([-r, -r], [0.0, 0.0], [-r * half, r * half - r]);
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 50, "body_name": "B"}));
            let (whole, faces) = sheet(&mut s);
            run(&mut s, "solid.offset_face", json!({"faces": [[15, 25, -t]], "distance": -d}));
            let (volume, now) = sheet(&mut s);
            let want = whole - 50.0 * (30.0 + r + big) * d;
            assert!(rel(volume, want) < 1e-6 && now == faces, "{t} {r} {d}: {volume} with {now} faces, against {want} with {faces}");
        }
    }
}

/// #37278: the volume of a plate 80 long and `wide`, `t` thick, with a flange `high` on its short
/// edge, bent with `r` inside, less what its top moved in by `d` takes off: the top and the inside round go
/// down together over the `80 - t` from the far edge to the flange's inside.
fn flanged(wide: f64, t: f64, r: f64, high: f64, d: f64) -> f64 {
    let bend = std::f64::consts::PI / 4.0 * ((r + t) * (r + t) - r * r);
    wide * (t * (80.0 - r - t) + bend + t * (high - r - t) - (80.0 - t) * d)
}

/// #37278: at these thicknesses and radii the bend's cylinder runs on past the bend, so the bend
/// was not taken for a round: the top moved without it and left a step `d` high where the bend
/// begins, as wide as the plate, with nothing said. The bend follows now, in and out, and however
/// long it is: a surface that runs on by a small angle runs on, beside 5 m of bend too.
#[test]
fn a_flange_s_bend_follows_the_top_at_every_radius() {
    let short = [(1.0, 1.0), (2.0, 1.2), (2.0, 4.0), (2.5, 2.5), (3.0, 3.0), (5.0, 5.0)].map(|(t, r)| (50.0, t, r));
    let long = [(300.0, 3.0, 3.0), (2000.0, 1.0, 1.0), (2000.0, 3.0, 3.0), (5000.0, 5.0, 5.0)];
    for (wide, t, r) in short.into_iter().chain(long) {
        for share in [0.9, 0.5, -0.4] {
            let (d, high): (f64, f64) = (share * t, 15.0 + r + t);
            let mut s = Session::default();
            let rule = json!({"name": "R", "thickness": format!("{t} mm"), "k_factor": 0.44, "bend_radius": format!("{r} mm"), "active": true});
            run(&mut s, "sheet.manage_rules", rule);
            run(&mut s, "sketch.create", json!({"name": "Base", "plane": "XY"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"sketch": "Base", "p0": [0, 0], "p1": [80, wide]}));
            run(&mut s, "sheet.flange", json!({"sketch": "Base"}));
            run(&mut s, "sheet.flange", json!({"type": "edge", "edges": [[80, wide / 2.0, t]], "height": high}));
            run(&mut s, "solid.offset_face", json!({"faces": [[30, 20, t]], "distance": -d}));
            let (volume, faces) = sheet(&mut s);
            let want = flanged(wide, t, r, high, d);
            assert!(rel(volume, want) < 1e-6 && faces == 10, "{wide} {t} {r} {d}: {volume} with {faces} faces, against {want}");
        }
    }
}

/// #37278: `offset-flanged-plate-step-0.69.0.sc` and `offset-flanged-plate-step-0.70.0.sc`, saved
/// by those releases: a 3 mm plate bent with 3 mm inside, its top moved in by 2 mm and the step of
/// 300 mm³ left at the bend. Each opens as saved and says that it now comes out differently. Undo
/// shows the rebuild, whose bend moved with the top, and so does another distance.
#[test]
fn a_plate_saved_with_a_step_opens_as_saved_and_says_so() {
    for release in ["0.69.0", "0.70.0"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/offset-flanged-plate-step-{release}.sc"));
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("differently"), "{release}: {said}");
        let (volume, faces) = sheet(&mut s);
        let saved = flanged(50.0, 3.0, 3.0, 15.0, 2.0) + 300.0;
        assert!(rel(volume, saved) < 1e-6 && faces == 11, "{release}: {volume} with {faces} faces, against {saved}");
        run(&mut s, "edit.undo", json!({}));
        let (volume, faces) = sheet(&mut s);
        let want = flanged(50.0, 3.0, 3.0, 15.0, 2.0);
        assert!(rel(volume, want) < 1e-6 && faces == 10, "{release} rebuilt: {volume} with {faces} faces, against {want}");
        for d in [1.0, 2.0] {
            run(&mut s, "timeline.edit", json!({"feature": "OffsetFace1", "set": {"distance": -d}}));
            let (volume, faces) = sheet(&mut s);
            let want = flanged(50.0, 3.0, 3.0, 15.0, d);
            assert!(rel(volume, want) < 1e-6 && faces == 10, "{release} {d}: {volume} with {faces} faces, against {want}");
        }
    }
}

/// #37278: a 40 x 30 box `H` high with one long edge rounded `R`, the corner cut away and a whole
/// cylinder joined there. A round made so was no round to the move, and stayed behind. All four
/// edges follow now, the one that the cylinder's seam splits too: the end section is the box's, `d`
/// higher, less the corner's `(1 - pi / 4) R^2`.
#[test]
fn a_round_made_by_joining_a_cylinder_follows_the_face_at_every_edge() {
    let (high, r) = (19.47, 8.33);
    for (right, top) in [(false, false), (true, false), (false, true), (true, true)] {
        for d in [-0.684, 1.2] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": 30, "height": high, "body_name": "Part"}));
            let corner = json!([if right { 40.0 - r } else { 0.0 }, 0, if top { high - r } else { 0.0 }]);
            let cut = json!({"corner": corner, "length": r, "width": 30, "height": r, "operation": "cut", "targets": ["Part"]});
            run(&mut s, "solid.box", cut);
            let base = json!([if right { 40.0 - r } else { r }, 0, if top { high - r } else { r }]);
            run(&mut s, "solid.cylinder", json!({"base": base, "axis": [0, 1, 0], "radius": r, "height": 30, "operation": "join"}));
            let on = json!([20, 15, if top { high } else { 0.0 }]);
            run(&mut s, "solid.offset_face", json!({"faces": [on], "distance": d}));
            let (volume, faces) = sheet(&mut s);
            let want = 30.0 * (40.0 * (high + d) - (1.0 - std::f64::consts::PI / 4.0) * r * r);
            assert!(rel(volume, want) < 1e-6 && faces == 7, "{right} {top} {d}: {volume} with {faces} faces, against {want}");
        }
    }
}

/// The sides of a link: from the round `a` about the origin to the round `b` about `(l, 0)`, the
/// upper tangent points of both.
fn link_side(a: f64, b: f64, l: f64) -> [[f64; 2]; 2] {
    let s = (a - b) / l;
    let c = (1.0 - s * s).sqrt();
    [[a * s, a * c], [l + b * s, b * c]]
}

/// #37278: one side of a link 8 thick, a plate with a cylinder joined at each end, moved in. Its
/// large end turns more than half a circle, so the sides meet behind it and it rounds no corner
/// between them; the small end goes with it. Both stay, as they always did, and so they do where
/// the link is drawn with arcs, which was refused. The move takes off the strip `d` deep along the
/// side, `l cos` long, and beyond each tangent point the half of the round's segment `d` deep.
#[test]
fn a_link_s_side_moves_between_its_round_ends() {
    let half = |r: f64, d: f64| (r * r * ((r - d) / r).det_acos() - (r - d) * (r * r - (r - d) * (r - d)).sqrt()) / 2.0;
    for (a, b, l, d) in [(10.01, 2.83, 49.5, 0.766), (12.0, 5.0, 30.0, 1.5), (6.0, 6.0, 40.0, 1.0)] {
        let [p, q] = link_side(a, b, l);
        let on = json!([[(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0, 4]]);
        for arcs in [false, true] {
            let mut s = Session::default();
            run(&mut s, "sketch.create", json!({"name": "S", "plane": "XY"}));
            let (below_p, below_q) = ([p[0], -p[1]], [q[0], -q[1]]);
            if arcs {
                run(&mut s, "sketch.line", json!({"sketch": "S", "points": [p, q]}));
                run(&mut s, "sketch.arc.three_point", json!({"sketch": "S", "start": q, "end": below_q, "through": [l + b, 0]}));
                run(&mut s, "sketch.line", json!({"sketch": "S", "points": [below_q, below_p]}));
                run(&mut s, "sketch.arc.three_point", json!({"sketch": "S", "start": below_p, "end": p, "through": [-a, 0]}));
            } else {
                run(&mut s, "sketch.line", json!({"sketch": "S", "points": [p, q, below_q, below_p, p]}));
            }
            run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 8, "body_name": "Link"}));
            if !arcs {
                for (x, r) in [(0.0, a), (l, b)] {
                    run(&mut s, "solid.cylinder", json!({"base": [x, 0, 0], "axis": [0, 0, 1], "radius": r, "height": 8, "operation": "join"}));
                }
            }
            let whole = sheet(&mut s).0;
            run(&mut s, "solid.offset_face", json!({"faces": on, "distance": -d}));
            let (volume, faces) = sheet(&mut s);
            let side = (l * l - (a - b) * (a - b)).sqrt();
            let want = whole - 8.0 * (side * d + half(a, d) + half(b, d));
            assert!(rel(volume, want) < 1e-6 && faces == 6, "{a} {b} {arcs}: {volume} with {faces} faces, against {want}");
        }
    }
}

/// #37278: the tip of a lug, a round between two sides that meet beyond it, follows a side that
/// moves whether it was drawn with an arc, as it always did, or made by joining a cylinder, and
/// wherever the cylinder's seam lies on it. The sharp outline is a triangle on the line `x = 0`
/// with its sides at `h` to the x axis; its tip loses `r^2 (cot h - (pi / 2 - h))` to the round.
#[test]
fn a_lug_s_tip_follows_its_side_however_it_was_made() {
    let (r, l, d) = (4.0, 30.0, -0.7);
    for degrees in [45.0_f64, 30.0, 10.0] {
        let h = degrees.to_radians();
        let (n, c) = ([h.det_sin(), h.det_cos()], h.det_sin() * l + r);
        // the base's half, and the moved side's end on it; the corner the two sides meet at
        let (base, moved) = (c / n[1], (c + d) / n[1]);
        let corner = (2.0 * c + d) / (2.0 * n[0]);
        let round = r * r * (1.0 / h.det_tan() - (std::f64::consts::FRAC_PI_2 - h));
        let want = 8.0 * ((base + moved) * corner / 2.0 - round);
        for turn in 0..4 {
            let at = |x: f64, y: f64| match turn {
                0 => [x, y],
                1 => [-y, x],
                2 => [-x, -y],
                _ => [y, -x],
            };
            let t = [l + r * n[0], r * n[1]];
            let (foot, head, above, below) = (at(0.0, -base), at(0.0, base), at(t[0], t[1]), at(t[0], -t[1]));
            for arc in [false, true] {
                let mut s = Session::default();
                run(&mut s, "sketch.create", json!({"name": "S", "plane": "XY"}));
                if arc {
                    run(&mut s, "sketch.line", json!({"sketch": "S", "points": [below, foot, head, above]}));
                    run(&mut s, "sketch.arc.three_point", json!({"sketch": "S", "start": above, "end": below, "through": at(l + r, 0.0)}));
                } else {
                    run(&mut s, "sketch.line", json!({"sketch": "S", "points": [foot, head, above, below, foot]}));
                }
                run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 8, "body_name": "Lug"}));
                if !arc {
                    let [x, y] = at(l, 0.0);
                    run(&mut s, "solid.cylinder", json!({"base": [x, y, 0], "axis": [0, 0, 1], "radius": r, "height": 8, "operation": "join"}));
                }
                let [x, y] = at(t[0] / 2.0, (base + t[1]) / 2.0);
                run(&mut s, "solid.offset_face", json!({"faces": [[x, y, 4]], "distance": d}));
                let (volume, _) = sheet(&mut s);
                assert!(rel(volume, want) < 1e-6, "{degrees} {turn} {arc}: {volume} against {want}");
            }
        }
    }
}

/// `offset-flanged-plate-hole-0.70.0.sc`, saved by SolidCraft 0.70.0: a 3 mm sheet drawn bent with
/// 3 mm inside, a 3 mm hole drilled down through the bend where the flat top meets it, and the top
/// moved in by 2 mm, which was refused ("its contact line in pieces"). It opens as saved, without
/// the move, then with it, the note naming the step that builds now, and Undo shows it as saved. In
/// the rebuild the hole lies within the 57 mm from the far edge to the flange's inside, so the move takes off
/// `(50 * 57 - pi 1.5^2) d`. Another distance builds too, and so does a hole drilled sideways
/// through the bend, as if it were drilled after the move. A fillet on the hole's rim finds it
/// there, also once the distance is edited.
#[test]
fn the_top_of_a_flanged_plate_with_a_hole_through_its_bend_moves() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-flanged-plate-hole-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let (saved, faces) = sheet(&mut s);
    assert_eq!(faces, 11);
    let said = s.settle_recheck(true).join(" ");
    super::rebuilt_then_undone(&mut s, &said, "B");
    assert!(rel(sheet(&mut s).0, saved) < 1e-9, "kept as saved");
    run(&mut s, "edit.redo", json!({}));
    let at = |s: &mut Session, d: f64| {
        let (volume, faces) = sheet(s);
        let want = saved - (50.0 * 57.0 - std::f64::consts::PI * 2.25) * d;
        assert!(rel(volume, want) < 1e-6 && faces == 11, "{d}: {volume} with {faces} faces, against {want}");
    };
    at(&mut s, 2.0);
    for d in [0.5, 2.6] {
        run(&mut s, "timeline.edit", json!({"feature": "OffsetFace1", "set": {"distance": -d}}));
        at(&mut s, d);
    }

    let sideways = |moved_first: bool| {
        let mut s = Session::default();
        let half = 0.5_f64.sqrt();
        run(&mut s, "sketch.create", json!({"name": "S", "plane": "XZ"}));
        let through = [54.0 + 6.0 * half, 6.0 - 6.0 * half];
        run(&mut s, "sketch.arc.three_point", json!({"sketch": "S", "start": [54, 0], "end": [60, 6], "through": through}));
        run(&mut s, "sketch.line", json!({"sketch": "S", "points": [[60, 6], [60, 21], [57, 21], [57, 6]]}));
        let through = [54.0 + 3.0 * half, 6.0 - 3.0 * half];
        run(&mut s, "sketch.arc.three_point", json!({"sketch": "S", "start": [57, 6], "end": [54, 3], "through": through}));
        run(&mut s, "sketch.line", json!({"sketch": "S", "points": [[54, 3], [0, 3], [0, 0], [54, 0]]}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 50, "body_name": "Sheet"}));
        let hole = json!({"radius": 1.5, "height": 20, "base": [54, 25, -5.4], "axis": [1, 0, 0], "operation": "cut"});
        let offset = json!({"faces": [[20, 25, -3]], "distance": -1.5});
        for (command, params) in if moved_first {
            [("solid.offset_face", offset), ("solid.cylinder", hole)]
        } else {
            [("solid.cylinder", hole), ("solid.offset_face", offset)]
        } {
            run(&mut s, command, params);
        }
        let drilled = sheet(&mut s);
        run(&mut s, "solid.fillet", json!({"edges": [[60, 25, -6.9]], "radius": 0.3}));
        let rounded = sheet(&mut s);
        run(&mut s, "timeline.edit", json!({"feature": "OffsetFace1", "set": {"distance": -0.8}}));
        let errors: Vec<_> = s.model.results.iter().filter_map(|r| r.error.clone()).collect();
        assert!(errors.is_empty(), "{errors:?}");
        [drilled, rounded, sheet(&mut s)]
    };
    let (drilled_first, moved_first) = (sideways(false), sideways(true));
    for ((volume, faces), (want, same)) in drilled_first.into_iter().zip(moved_first) {
        assert!(rel(volume, want) < 1e-6 && faces == same, "{drilled_first:?} {moved_first:?}");
    }
    let [(drilled, _), (rounded, _), (edited, _)] = drilled_first;
    assert!(drilled - rounded > 0.1 && edited - rounded > 1000.0, "{drilled_first:?}");
}

/// #37278: a lug 8 thick, its sides at `h` to its axis, its round tip `r` about a point `l` from the
/// flat base: its volume whole, with one side moved in by `d` and the tip left behind (less the
/// strip along the side, cut slanting at the base, and half the round's segment `d` deep), and with
/// the tip following (as in [`a_lug_s_tip_follows_its_side_however_it_was_made`]).
fn lug_volumes(r: f64, l: f64, h: f64, d: f64) -> (f64, f64, f64) {
    let (n, c) = ([h.det_sin(), h.det_cos()], h.det_sin() * l + r);
    let round = r * r * (1.0 / h.det_tan() - (std::f64::consts::FRAC_PI_2 - h));
    let lug = |d: f64| 8.0 * ((2.0 * c - d) / n[1] * (2.0 * c - d) / (2.0 * n[0]) / 2.0 - round);
    let strip = d * (l + r * n[0]) / n[1] - d * d * h.det_tan() / 2.0;
    let half = (r * r * ((r - d) / r).det_acos() - (r - d) * (r * r - (r - d) * (r - d)).sqrt()) / 2.0;
    (lug(0.0), lug(0.0) - 8.0 * (strip + half), lug(d))
}

/// #37278: `offset-lug-tip-0.70.0.sc`, saved by SolidCraft 0.70.0: a lug 8 thick with its sides at
/// 30 degrees to its axis and a round tip of 4 made by joining a cylinder, one side moved in by
/// 0.7. The tip stayed there. The design keeps that shape when it is opened, when a later feature
/// is added and when it is saved and opened again, and it says that the move now comes out
/// differently. Only Undo of that, which asks for the rebuild, lets the tip follow.
///
/// Both volumes are [`lug_volumes`].
#[test]
fn a_lug_saved_with_its_tip_left_behind_keeps_its_shape() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/offset-lug-tip-0.70.0.sc");
    let open = |path: &std::path::Path| {
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        s
    };
    let (r, l, d, h) = (4.0_f64, 30.0, 0.7, 30.0_f64.to_radians());
    let (_, saved, rebuilt) = lug_volumes(r, l, h, d);
    assert!(saved - rebuilt > 29.0);

    let mut s = open(&path);
    let is = |s: &mut Session, want: f64, when: &str| {
        let (volume, _) = sheet(s);
        assert!(rel(volume, want) < 1e-6, "{when}: {volume} against {want}");
    };
    is(&mut s, saved, "opened");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("differently"), "{said}");
    is(&mut s, saved, "checked");
    run(&mut s, "edit.undo", json!({}));
    is(&mut s, rebuilt, "rebuilt");

    let mut s = open(&path);
    s.settle_recheck(true);
    let hole = std::f64::consts::PI * 8.0;
    run(&mut s, "solid.cylinder", json!({"base": [-10, 0, 0], "axis": [0, 0, 1], "radius": 1, "height": 8, "operation": "cut"}));
    is(&mut s, saved - hole, "drilled");
    let again = std::env::temp_dir().join(format!("offset-lug-tip-{}.sc", std::process::id()));
    run(&mut s, "file.save_as", json!({"path": again}));
    let mut s = open(&again);
    is(&mut s, saved - hole, "saved and opened again");
    s.settle_recheck(true);
    is(&mut s, saved - hole, "checked again");
    std::fs::remove_file(&again).unwrap();
}

/// A lug's round tip made by joining a cylinder can't always be taken off to follow a side: with
/// sides nearly parallel they meet far away. The side moved in cuts the tip then, as up to 0.70.0,
/// and isn't refused. Moved out it would leave a step there: refused. With sides at 5 degrees the
/// tip follows, 8.6 mm for a move of 1.5: past the lug's own bore, which would be gone, so the side
/// cuts the tip there too, and a move of 0.3 keeps the bore and takes the tip along. The last lug,
/// its numbers rounded, gives 5032.6115 mm³ in 0.69.0 and 0.70.0.
#[test]
fn a_side_whose_round_tip_cannot_follow_cuts_the_tip() {
    let lug = |base: f64, x: f64, y: f64, l: f64, r: f64| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"name": "S", "plane": "XY"}));
        run(&mut s, "sketch.line", json!({"sketch": "S", "points": [[0, -base], [x, -y], [x, y], [0, base], [0, -base]]}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 8, "body_name": "Lug"}));
        run(&mut s, "solid.cylinder", json!({"base": [l, 0, 0], "axis": [0, 0, 1], "radius": r, "height": 8, "operation": "join"}));
        s
    };
    for (degrees, d) in [(1.0_f64, 1.5), (2.0, 1.5), (5.0, 1.5), (5.0, 0.3)] {
        let (r, l, h) = (5.0, 56.0, degrees.to_radians());
        let (base, x, y) = ((h.det_sin() * l + r) / h.det_cos(), l + r * h.det_sin(), r * h.det_cos());
        let (_, stays, follows) = lug_volumes(r, l, h, d);
        let on = json!([[x / 2.0, (base + y) / 2.0, 4]]);
        for bore in [0.0, 2.0] {
            let mut s = lug(base, x, y, l, r);
            if bore > 0.0 {
                run(&mut s, "solid.cylinder", json!({"base": [l, 0, 0], "axis": [0, 0, 1], "radius": bore, "height": 8, "operation": "cut"}));
            }
            let (whole, faces) = sheet(&mut s);
            if degrees == 2.0 {
                let out = s.execute("solid.offset_face", &json!({"faces": on, "distance": d}));
                assert!(out.is_err() && rel(sheet(&mut s).0, whole) < 1e-9, "{degrees} {bore}: moved out");
            }
            run(&mut s, "solid.offset_face", json!({"faces": on, "distance": -d}));
            let ((volume, now), can_follow) = (sheet(&mut s), degrees == 5.0 && (bore == 0.0 || d < 1.0));
            let want = if can_follow { follows } else { stays } - std::f64::consts::PI * bore * bore * 8.0;
            assert!(rel(volume, want) < 1e-6 && now == faces, "{degrees} {d} {bore}: {volume} with {now} faces, against {want}");
        }
    }
    let mut s = lug(6.932, 56.765663, 5.0813, 56.6, 5.084);
    run(&mut s, "solid.offset_face", json!({"faces": [[28.382831, 6.00665, 4.7]], "distance": -1.548}));
    let (volume, _) = sheet(&mut s);
    assert!((volume - 5032.6115).abs() < 1e-3, "{volume}");
}

/// #46649: moving one side of a parallel or nearly parallel lug (`0°`, `0.8°`, `1.0°`) outwards
/// leaves the tip unable to follow and must be refused with a reason instead of leaving a step,
/// whether the tip was joined as a cylinder or drawn with an arc, and with or without a bore.
/// `2.0°` remains refused and `4.0°`/`5.0°` still take the tip along.
#[test]
fn a_nearly_parallel_lug_side_moved_out_is_refused() {
    let lug = |l: f64, r: f64, height: f64, degrees: f64, arc: bool, bore: f64| {
        let h = degrees.to_radians();
        let (base, x, y) = ((h.det_sin() * l + r) / h.det_cos(), l + r * h.det_sin(), r * h.det_cos());
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"name": "S", "plane": "XY"}));
        if arc {
            run(&mut s, "sketch.line", json!({"sketch": "S", "points": [[x, -y], [0, -base], [0, base], [x, y]]}));
            run(&mut s, "sketch.arc.three_point", json!({"sketch": "S", "start": [x, y], "end": [x, -y], "through": [l + r, 0]}));
        } else {
            run(&mut s, "sketch.line", json!({"sketch": "S", "points": [[0, -base], [x, -y], [x, y], [0, base], [0, -base]]}));
        }
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": height, "body_name": "Lug"}));
        if !arc {
            run(&mut s, "solid.cylinder", json!({"base": [l, 0, 0], "axis": [0, 0, 1], "radius": r, "height": height, "operation": "join"}));
        }
        if bore > 0.0 {
            run(&mut s, "solid.cylinder", json!({"base": [l, 0, 0], "axis": [0, 0, 1], "radius": bore, "height": height, "operation": "cut"}));
        }
        (s, json!([[x / 2.0, (base + y) / 2.0, height / 2.0]]))
    };
    for (l, r, height, degrees, d) in [
        (56.0, 5.0, 8.0, 0.0, 1.5),
        (56.0, 5.0, 8.0, 0.8, 1.5),
        (56.0, 5.0, 8.0, 1.0, 1.5),
        (56.0, 5.0, 8.0, 2.0, 1.5),
        (78.0, 7.0, 11.0, 0.8, 2.0),
        (78.0, 7.0, 11.0, 1.0, 2.0),
    ] {
        for (arc, bore) in [(false, 0.0), (false, 2.0), (true, 0.0)] {
            let (mut s, on) = lug(l, r, height, degrees, arc, bore);
            let (whole, faces) = sheet(&mut s);
            let out = s.execute("solid.offset_face", &json!({"faces": on, "distance": d}));
            let err = out.expect_err(&format!("{degrees}° arc={arc} bore={bore}: moved out"));
            assert!(!err.to_string().trim().is_empty(), "{degrees}° arc={arc} bore={bore}: empty error");
            let (after, after_faces) = sheet(&mut s);
            assert!(
                rel(after, whole) < 1e-9 && after_faces == faces,
                "{degrees}° arc={arc} bore={bore}: {after} ({after_faces}) vs {whole} ({faces})"
            );
        }
    }
    // 5° outward still follows the tip (8423.680491 mm³).
    let (mut s, on) = lug(56.0, 5.0, 8.0, 5.0, false, 0.0);
    run(&mut s, "solid.offset_face", json!({"faces": on, "distance": 1.5}));
    let (volume, _) = sheet(&mut s);
    assert!(rel(volume, 8_423.680_491) < 1e-6, "5° follow: {volume}");
}

/// A lug cut from `outline` (its first point again last), `height` high, with a round tip and a round
/// corner of the radii `rounds` at the outline's joints `[tip, corner]`, a `bore` (its radius, and its
/// upper rim's rounding, 0 for none) in the tip, and a `hole` (its radius, a point 120 mm from its
/// end, and its direction) through the corner round.
fn drilled_lug(
    outline: &[[f64; 2]],
    height: f64,
    joints: [[f64; 2]; 2],
    rounds: [f64; 2],
    bore: (f64, f64),
    hole: (f64, [f64; 2], [f64; 2]),
) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"name": "P", "plane": "XY"}));
    run(&mut s, "sketch.line", json!({"sketch": "P", "points": outline}));
    run(&mut s, "solid.extrude", json!({"sketch": "P", "distance": height, "body_name": "Lug"}));
    for ([x, y], radius) in joints.into_iter().zip(rounds) {
        run(&mut s, "solid.cylinder", json!({"base": [x, y, 0], "axis": [0, 0, 1], "radius": radius, "height": height, "operation": "join"}));
    }
    let [[x, y], _] = joints;
    run(&mut s, "solid.cylinder", json!({"base": [x, y, -1], "axis": [0, 0, 1], "radius": bore.0, "height": height + 2.0, "operation": "cut"}));
    if bore.1 > 0.0 {
        run(&mut s, "solid.fillet", json!({"edges": [[x - bore.0, y, height]], "radius": bore.1}));
    }
    let (radius, [x, y], [ax, ay]) = hole;
    run(&mut s, "solid.cylinder", json!({"base": [x, y, height / 2.0], "axis": [ax, ay, 0], "radius": radius, "height": 120, "operation": "cut"}));
    s
}

/// #39074: a lug with a bore in its round tip, and on the side that moves a round corner with a hole
/// through it. The tip would follow past the bore, and with the tip left where it is the move is
/// refused, as in 0.70.0: so it is refused, and the part stays as it was. It was made without the
/// bore, 15402.879 mm³ where the side cutting the tip leaves 18103.865.
#[test]
fn a_side_that_would_take_the_tip_past_its_bore_is_refused_where_it_cannot_cut_the_tip() {
    let (tip, corner) = ([-27.267230546, -46.395607156], [1.487627107, -7.316468134]);
    let outline = [
        [-9.436553184, 5.545970556],
        [-33.68259908, -43.204953371],
        [-21.358349119, -50.44805645],
        [6.067937986, -10.457752625],
        corner,
        [4.301753252, -2.528189733],
        [-9.436553184, 5.545970556],
    ];
    let hole = (1.99, [-86.632028277, 10.984524599], [0.979107282, -0.203344364]);
    let mut s = drilled_lug(&outline, 19.58, [tip, corner], [7.165, 5.554], (2.276, 0.0), hole);
    let (whole, faces) = sheet(&mut s);
    let moved = s.execute("solid.offset_face", &json!({"faces": [[-4.293634166, -25.56597405, 1.3706]], "distance": -1.65}));
    let (volume, now) = sheet(&mut s);
    assert!(moved.is_err(), "{moved:?}: {volume}");
    assert!(rel(volume, whole) < 1e-9 && now == faces, "{volume} with {now} faces, {whole} with {faces} before");
}

/// A lug like the one above that the side can cut, with a hole through the corner round that lies
/// inside a face after the move and not before: its new outline makes up for the bore's, so the
/// count of them did not tell that the bore was gone (18619.516 mm³). The bore stays, as in 0.70.0.
#[test]
fn a_lost_bore_is_seen_where_another_holes_outline_makes_up_for_it() {
    let (tip, corner) = ([-54.652761696, -25.152777341], [-0.586147135, -7.791712527]);
    let outline = [
        [-4.555914125, 9.899236399],
        [-57.859127143, -19.299445245],
        [-52.292226756, -31.395385033],
        [0.754342439, -11.336735475],
        corner,
        [2.856732489, -6.207200017],
        [-4.555914125, 9.899236399],
    ];
    let hole = (1.202, [-88.976188028, -24.738708456], [0.982111565, 0.188299955]);
    let mut s = drilled_lug(&outline, 20.68, [tip, corner], [6.674, 3.79], (2.212, 0.0), hole);
    run(&mut s, "solid.offset_face", json!({"faces": [[-20.829312727, -19.498224177, 1.4476]], "distance": -1.402}));
    let (volume, _) = sheet(&mut s);
    assert!((volume - 20876.989907).abs() < 1e-3, "{volume}");
}

/// The same lug, saved by the SolidCraft 0.70.0 release: it rebuilds as saved, bore and all.
#[test]
fn a_lug_saved_with_its_bore_keeps_it() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/tests/fixtures/lug-side-in-keeps-its-bore-0.70.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    assert!(s.recheck.is_some(), "the saved body is shown and its rebuild waits");
    let said = s.settle_recheck(true).join(" ");
    assert!(s.recheck.is_none() && !said.contains("differently"), "{said}");
    assert!(s.kept_as_saved().is_empty(), "the body shown is the rebuilt one");
    let (volume, _) = sheet(&mut s);
    assert!((volume - 20876.989907).abs() < 1e-3, "{volume}");
}

/// A lug like these whose tip is cut at the first try, with the bore and the hole there: the
/// hole now opens over the corner round's edge, so there is one outline fewer, and no hole is gone.
/// The same lug drawn with the side at its new place has 8120.044625 mm³.
#[test]
fn a_hole_that_comes_to_open_over_an_edge_is_not_taken_for_a_lost_one() {
    let (tip, corner) = ([-33.361388288, -33.61528479], [-0.466218154, -4.782574241]);
    let outline = [
        [-4.845388981, 4.808791721],
        [-37.692473946, -29.464417648],
        [-29.177804185, -37.914776044],
        [2.130128507, -7.450853278],
        corner,
        [2.156341994, -2.140055126],
        [-4.845388981, 4.808791721],
    ];
    let hole = (1.333, [-87.241402454, 19.09350981], [0.964168714, -0.265289823]);
    let mut s = drilled_lug(&outline, 14.547, [tip, corner], [5.999, 3.723], (2.532, 0.0), hole);
    run(&mut s, "solid.offset_face", json!({"faces": [[-10.431276389, -19.673623537, 1.01829]], "distance": -1.542}));
    let (volume, _) = sheet(&mut s);
    assert!((volume - 8120.044625).abs() < 1e-3, "{volume}");
}

/// The same with the bore's rim rounded: the bore is behind the round, so it is seen to be there. The
/// move was refused. Without the round, the lug drawn with its side at the new place has
/// 12665.996 mm³; the round takes 0.812 off.
#[test]
fn a_bore_with_a_rounded_rim_is_not_taken_for_a_lost_one() {
    let (tip, corner) = ([-9.799750495, 42.051849112], [6.062179121, 6.51888722]);
    let outline = [
        [-11.55927396, 1.312020163],
        [-15.179429524, 41.568063993],
        [-4.760419606, 43.996106987],
        [9.227712681, 7.740202844],
        corner,
        [7.283494745, 3.35335366],
        [-11.55927396, 1.312020163],
    ];
    let hole = (1.1450802674310485, [88.672875659, -29.19487508], [-0.917896628, 0.396819581]);
    for (rim, want) in [(0.0, 12665.996), (0.5, 12665.184)] {
        let mut s = drilled_lug(&outline, 19.140526358074176, [tip, corner], [5.401388200787373, 3.392965453888398], (2.2970079459720627, rim), hole);
        run(&mut s, "solid.offset_face", json!({"faces": [[1.114595955, 28.768627247, 1.3398368450651925]], "distance": -0.4239578202716383}));
        let (volume, _) = sheet(&mut s);
        assert!((volume - want).abs() < 1e-3, "{rim}: {volume}");
    }
}

/// A blind hole that ends just short of the side comes to open through it when the side moves in:
/// that is a hole more, not one lost, so the tip follows. The side cut the tip instead, 14023.946 mm³,
/// where the lug drawn with its tip moved along has 13859.312.
#[test]
fn a_blind_hole_that_opens_through_the_moved_side_is_not_taken_for_a_lost_one() {
    let (tip, corner) = ([-44.667855797, -39.187518162], [-7.552765471, -0.681538297]);
    let outline = [
        [1.292631909, -12.026435106],
        [-41.089124852, -43.940116371],
        [-48.914243944, -35.020661718],
        [-11.457972861, 3.150527453],
        corner,
        [-3.720699722, 3.223669094],
        [1.292631909, -12.026435106],
    ];
    let hole = (1.4372897440463437, [63.509938272, 54.546100949], [-0.789585597, -0.613640436]);
    let mut s = drilled_lug(&outline, 15.3315000230169, [tip, corner], [5.949328106094724, 5.471322753181436], (2.780977453728218, 0.0), hole);
    run(&mut s, "solid.offset_face", json!({"faces": [[-33.182610089, -18.988762266, 1.0732050016111832]], "distance": -0.13736455797943006}));
    let (volume, _) = sheet(&mut s);
    assert!((volume - 13859.312).abs() < 1e-3, "{volume}");
}

/// A side moved in by more than the wall beside the bore opens the bore, whose wall is still there:
/// that is a hole right through less, and none lost. The move was refused. The lug drawn with
/// its side at the new place has 6686.854749 mm³.
#[test]
fn a_bore_that_opens_through_the_moved_side_is_not_taken_for_a_lost_one() {
    let (tip, corner) = ([-29.337384601, -41.668206882], [-0.663343072, -3.639775755]);
    let outline = [
        [-4.063902513, 2.861276736],
        [-32.713942367, -39.377954134],
        [-26.04281241, -44.074904637],
        [2.048219039, -5.620582387],
        corner,
        [1.26983859, -0.894056785],
        [-4.063902513, 2.861276736],
    ];
    let hole = (0.786, [-90.551595204, 0.843763998], [0.998758357, -0.049817108]);
    let mut s = drilled_lug(&outline, 18.841, [tip, corner], [4.08, 3.358], (1.937, 0.0), hole);
    run(&mut s, "solid.offset_face", json!({"faces": [[-9.465215123, -21.381531154, 1.31887]], "distance": -2.188}));
    let (volume, _) = sheet(&mut s);
    assert!((volume - 6686.854749).abs() < 1e-3, "{volume}");
}

/// A link's small round end stays when a side moves, and stays too when a hole through the edge
/// between that side and the large end parts the two: the link moved and then drilled, 4734.703 mm³
/// in 0.70.0. The small end followed the side, as no edge told of the large one any more.
#[test]
fn a_hole_at_a_link_s_large_end_does_not_move_its_small_end() {
    let (a, b, l, d) = (8.584, 2.458, 43.118, 0.272);
    let [p, q] = link_side(a, b, l);
    let made = |moved_first: bool| {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"name": "S", "plane": "XY"}));
        run(&mut s, "sketch.line", json!({"sketch": "S", "points": [p, q, [q[0], -q[1]], [p[0], -p[1]], p]}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 8, "body_name": "Link"}));
        for (x, r) in [(0.0, a), (l, b)] {
            run(&mut s, "solid.cylinder", json!({"base": [x, 0, 0], "axis": [0, 0, 1], "radius": r, "height": 8, "operation": "join"}));
        }
        let hole = ("solid.cylinder", json!({"base": [0, a, -1], "axis": [0, 0, 1], "radius": 0.15 * a, "height": 10, "operation": "cut"}));
        let side = ("solid.offset_face", json!({"faces": [[(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0, 4]], "distance": -d}));
        for (command, params) in if moved_first { [side, hole] } else { [hole, side] } {
            run(&mut s, command, params);
        }
        sheet(&mut s)
    };
    let (drilled_first, moved_first) = (made(false), made(true));
    assert!(rel(drilled_first.0, moved_first.0) < 1e-6 && drilled_first.1 == moved_first.1, "{drilled_first:?} {moved_first:?}");
    assert!((drilled_first.0 - 4734.703).abs() < 2e-3, "{drilled_first:?}");
}

/// A block with one upright edge rounded and a hole through that round: the side beside the round
/// moved in takes the round along, or is refused, the block as it was. With the hole filled the
/// round once stayed where it was and the side cut into it, with no message: 15195.910 mm³ for the first
/// block moved by 1.382, where the block drawn at its new width, rounded and drilled the same way,
/// has 15171.559.
#[test]
fn a_rounded_edge_with_a_hole_through_it_is_not_left_behind() {
    let diagonal = std::f64::consts::FRAC_1_SQRT_2;
    let blocks = [
        ([28.898, 28.839, 19.519], 2.667, 1.553, [-184.015199, -184.074199, 9.7595], [diagonal, diagonal, 0.0], [-0.276, -0.553, -1.382]),
        ([29.261, 31.954, 10.952], 2.905, 2.192, [-100.0, 29.7066, 5.476], [1.0, 0.0, 0.0], [-0.03, -0.06, -0.8]),
    ];
    let mut made = 0;
    for ([x, y, z], round, bore, at, axis, moves) in blocks {
        let block = |y: f64| {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": x, "width": y, "height": z, "body_name": "A"}));
            run(&mut s, "solid.fillet", json!({"edges": [[x, y, z / 2.0]], "radius": round}));
            run(&mut s, "solid.cylinder", json!({"base": at, "axis": axis, "radius": bore, "height": 600, "operation": "cut", "targets": ["A"]}));
            s
        };
        for d in moves {
            let mut s = block(y);
            let before = sheet(&mut s).0;
            let out = s.execute("solid.offset_face", &json!({"faces": [[5, y, 0.9 * z]], "distance": d}));
            let (now, want) = (sheet(&mut s).0, sheet(&mut block(y + d)).0);
            let kept = if out.is_ok() { want } else { before };
            assert!(rel(now, kept) < 1e-6, "{y} {d}: {now} against {kept}, {out:?}");
            made += usize::from(out.is_ok());
        }
    }
    assert!(made > 0, "no move is made");
}

/// A block's corner rounded with a joined cylinder, whose seam splits the round, and a hole through
/// the round: a side moved out takes the round along or is refused, and never leaves a step beside it.
/// The side moved is the one at the seam. Against the block drawn at its new length.
#[test]
fn a_corner_rounded_with_a_joined_cylinder_and_a_hole_through_it_leaves_no_step() {
    let [y, z] = [38.738_907, 15.350_736];
    let block = |x: f64, round: f64, bore: f64, along: [f64; 2]| {
        let [cx, cy] = [28.010_78 - round, y - round];
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": x, "width": y, "height": z, "body_name": "A"}));
        run(
            &mut s,
            "solid.box",
            json!({"corner": [x - round, cy, -1], "length": round + 1.0, "width": round + 1.0, "height": z + 2.0, "operation": "cut", "targets": ["A"]}),
        );
        run(&mut s, "solid.cylinder", json!({"base": [x - round, cy, 0], "radius": round, "height": z, "operation": "join", "targets": ["A"]}));
        let on = [cx + round * along[0], cy + round * along[1]];
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [on[0] - 60.0 * along[0], on[1] - 60.0 * along[1], 6.2], "axis": [along[0], along[1], 0], "radius": bore, "height": 120, "operation": "cut", "targets": ["A"]}),
        );
        s
    };
    let mut made = 0;
    for (round, bore, degrees, d) in
        [(5.915_241, 0.324_373, 54.05_f64, 3.526), (3.429_735, 0.451_084, 19.2, 0.996), (4.332_576, 0.7, 40.0, 1.461), (4.332_576, 0.7, 40.0, -1.1)]
    {
        let turn = degrees * std::f64::consts::PI / 180.0;
        let along = [cad_geom::det::cos(turn), cad_geom::det::sin(turn)];
        let x = 28.010_78;
        let mut s = block(x, round, bore, along);
        let before = sheet(&mut s).0;
        let out = s.execute("solid.offset_face", &json!({"faces": [[x, 4.6, 1.5]], "distance": d}));
        let (now, want) = (sheet(&mut s).0, sheet(&mut block(x + d, round, bore, along)).0);
        let kept = if out.is_ok() { want } else { before };
        assert!(rel(now, kept) < 1e-6, "{round} {d}: {now} against {kept}, {out:?}");
        made += usize::from(out.is_ok());
    }
    assert!(made >= 2, "only {made} moves are made");
}

/// The inside corner of an L rounded with a cylinder cut or with Fillet, and a hole through the round: a
/// side moved in takes the round along. Against the L drawn with the side in its new place.
#[test]
fn an_inside_corner_with_a_hole_through_its_round_follows() {
    let part = |y: f64, cut: bool| {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 40, "width": y, "height": 12, "body_name": "A"}));
        run(&mut s, "solid.box", json!({"corner": [0, y, 0], "length": 20, "width": 30.0 - y, "height": 12, "operation": "join", "targets": ["A"]}));
        if cut {
            run(&mut s, "solid.box", json!({"corner": [20, y, 0], "length": 2, "width": 2, "height": 12, "operation": "join", "targets": ["A"]}));
            run(&mut s, "solid.cylinder", json!({"base": [22, y + 2.0, -1], "radius": 2, "height": 14, "operation": "cut", "targets": ["A"]}));
        } else {
            run(&mut s, "solid.fillet", json!({"edges": [[20, y, 6]], "radius": 2}));
        }
        run(
            &mut s,
            "solid.cylinder",
            json!({"base": [0.5858, -4.4142, 6], "axis": [1, 1, 0], "radius": 0.4, "height": 60, "operation": "cut", "targets": ["A"]}),
        );
        s
    };
    for cut in [true, false] {
        let mut s = part(15.0, cut);
        run(&mut s, "solid.offset_face", json!({"faces": [[39, 15, 2]], "distance": -1.2}));
        let (now, want) = (sheet(&mut s), sheet(&mut part(13.8, cut)));
        assert!(rel(now.0, want.0) < 1e-6, "cut {cut}: {} against {}", now.0, want.0);
    }
}

/// #43491: exact CLI command sequence for a stepped pocket whose lower round rolls directly into
/// the upper round. Moving the step's lower wall on the rolled side (`d = 0.25`) succeeds with the
/// exact two-round volume; moving it past where the rounds meet (`d = 1.4874`) is refused instead
/// of silently undercutting the upper round (`9365.8204 mm³`).
#[test]
fn pocket_wall_moved_past_touching_rounds_is_refused() {
    let build = || {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [40, 0], [40, 20], [12.652, 20], [12.652, 13.534], [0, 13.534]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.box", json!({"corner": [-4, -4, 0], "length": 48, "width": 28, "height": 14.475, "operation": "new", "body_name": "P"}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 14.475, "operation": "cut", "targets": ["P"]}));
        run(&mut s, "solid.fillet", json!({"edges": [[12.652, 20, 7.2375]], "radius": 4.074, "body": "P"}));
        run(&mut s, "solid.fillet", json!({"edges": [[12.652, 13.534, 7.2375]], "radius": 2.657, "body": "P"}));
        s
    };

    // Rolled-side move succeeds cleanly.
    let mut rolled = build();
    let (before, faces) = sheet(&mut rolled);
    run(&mut rolled, "solid.offset_face", json!({"faces": [[0.8, 13.534, 7.2375]], "distance": 0.25, "body": "P"}));
    let (after_rolled, faces_rolled) = sheet(&mut rolled);
    assert!(rel(after_rolled, 9_133.981_4) < 1e-6 && faces_rolled == faces, "{after_rolled} ({faces_rolled} faces)");

    // Past-touching move is refused instead of undercutting to 9365.8204 mm³.
    let mut past = build();
    let err = past.execute("solid.offset_face", &json!({"faces": [[0.8, 13.534, 7.2375]], "distance": 1.4874, "body": "P"}));
    assert!(err.is_err(), "expected refusal past touching rounds, got {err:?}");
    let (after_refused, _) = sheet(&mut past);
    assert!(rel(after_refused, before) < 1e-9, "body changed on refusal: {after_refused} vs {before}");
}
