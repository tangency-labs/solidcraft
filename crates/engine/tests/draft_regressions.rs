//! Drafts and drafted extrudes whose saved results change on open.
use serde_json::json;
use solidcraft_engine::Session;

fn run(s: &mut Session, id: &str, p: serde_json::Value) {
    if let Err(e) = s.execute(id, &p) {
        panic!("{id} {p}: {e}");
    }
}

fn volume(s: &Session) -> f64 {
    s.model.state().bodies.iter().map(|b| solidcraft_kernel::measure(&b.body).map(|m| m.volume).unwrap_or(f64::NAN)).sum()
}

/// `draft-notch-split-0.67.1.sc` was saved by the SolidCraft 0.67.1 release CLI: the 10 × 4
/// profile notched down to (5, 1), `(0,0) (10,0) (10,4) (6,4) (5,1) (4,4) (0,4)`, extruded 1 with
/// a 45° inward taper and `corner: preserve_curvature`. 0.67.1 built it at 21.651561819869034 mm³,
/// a body whose section crossed itself where the notch's tip reaches the base (#33619). Opened
/// now, the rebuild says the part came out differently and keeps it as saved; Undo shows it
/// rebuilt as the two parts the section pinches into, at the closed form 22.495725 mm³
/// (solidcore-ops `tests/sweep.rs`, `a_drafted_notch_that_splits_the_section_extrudes_to_both_parts`).
#[test]
fn a_drafted_notch_saved_by_0_67_1_says_it_came_out_differently() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/draft-notch-split-0.67.1.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let near = |got: f64, want: f64| (got - want).abs() < 1e-6 * want;
    let saved = volume(&opened);
    assert!(near(saved, 21.651561819869034), "shown as 0.67.1 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("Part came out differently"), "{said}");
    let kept = volume(&opened);
    assert!(near(kept, 21.651561819869034), "kept as saved: {kept}");
    run(&mut opened, "edit.undo", json!({}));
    let rebuilt = volume(&opened);
    assert!(near(rebuilt, 22.495725), "rebuilt: {rebuilt}");
}

/// `draft-rib-creases-rounded-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI from
/// bherbruck's review of tangency-labs/solidcraft#34515: a 60 × 40 × 10 plate and a rib 10 wide
/// with a half-round top (r 5 about z = 25), its sides drafted `a` = 2° about XY, then the two
/// creases where the drafted sides meet the round rounded by `w` = 0.5 mm. 0.69.0 kept the round
/// as it was, so a crease was left on each side, at 34551.94264414226 mm³. Its Draft has no mark
/// (`rounds_follow`): opened now, it drafts as 0.69.0 did, the Fillet finds its creases, nothing
/// came out differently, and a changed angle rebuilds without an error. A Draft made now has the
/// mark, so its round follows.
#[test]
fn a_rib_with_its_creases_rounded_saved_by_0_69_0_opens_and_takes_a_new_angle() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/draft-rib-creases-rounded-0.69.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let near = |got: f64, want: f64| (got - want).abs() < 1e-6 * want;
    let saved = volume(&opened);
    assert!(near(saved, 34551.94264414226), "as 0.69.0 saved it: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    let marked = |s: &Session| {
        s.doc
            .features
            .iter()
            .filter_map(|f| match f.kind {
                solidcraft_doc::FeatureKind::Draft { rounds_follow, .. } => Some(rounds_follow),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(marked(&opened), [false], "saved before the mark");
    let all_built = |s: &Session| s.doc.features.iter().all(|f| s.model.result(f.id).is_some_and(|r| r.error.is_none()));
    assert!(all_built(&opened));
    assert!(near(volume(&opened), 34551.94264414226), "rebuilt as saved");
    run(&mut opened, "parameters.change", json!({"name": "a", "expression": "3 deg"}));
    assert!(all_built(&opened), "the creases are still there to round at 3°");
    assert!(volume(&opened) < saved, "a steeper draft takes more off");
    // a Draft made now has the mark
    let mut fresh = crate::session();
    run(&mut fresh, "solid.box", json!({"corner": [-30, -20, -10], "length": 60, "width": 40, "height": 10, "operation": "new", "body_name": "A"}));
    run(&mut fresh, "solid.draft", json!({"faces": [[0, 20, -5]], "neutral": "XY", "angle": 2}));
    assert_eq!(marked(&fresh), [true]);
}

/// A Draft changed in its window keeps the mark it was saved with: the window sends
/// `timeline.redefine`, which runs `solid.draft` again (bherbruck's review of
/// tangency-labs/solidcraft#34515, 12-25).
///
/// - `draft-rib-fillet-redefined-0.72.0.sc`, saved by the SolidCraft 0.72.0 release CLI from that
///   review: a rib 17.8 wide and 40.4 long, its sides straight to z = 23.3 under an arc through
///   z = 32.2, drafted 5° about XY, then the two creases where the drafted sides meet the arc
///   rounded by 0.4. Redefined to 5.5°, its Fillet still finds the creases, and 0.72.0 rebuilds it
///   at 18,784.832 mm³.
/// - `draft-rib-creases-rounded-0.69.0.sc` (above), redefined to 3°: 0.69.0 and 0.72.0 rebuild it
///   at 33,992.190 mm³.
///
/// Both Drafts stay unmarked. Before the fix, each Fillet failed: "the edge at … is smooth: its
/// faces meet tangentially, so there is nothing to round".
#[test]
fn an_older_draft_redefined_in_its_window_keeps_its_rounds_as_they_were() {
    let near = |got: f64, want: f64| (got - want).abs() < 1e-6 * want;
    for (file, faces, angle, want) in [
        ("draft-rib-fillet-redefined-0.72.0.sc", json!([[12.12, 8.9, 9.32], [12.12, -8.9, 9.32]]), "5.5 deg", 18784.831880810383),
        ("draft-rib-creases-rounded-0.69.0.sc", json!([[1, 5, 12.8], [1, -5, 12.8]]), "3 deg", 33992.18961870045),
    ] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut opened = crate::session();
        opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        run(&mut opened, "doc.open", json!({"path": path}));
        let said = opened.settle_recheck(true).join(" ");
        assert!(!said.contains("came out differently"), "{file}: {said}");
        let params = json!({"faces": faces, "angle": angle, "neutral": "XY"});
        run(&mut opened, "timeline.redefine", json!({"feature": "Draft1", "command": "solid.draft", "params": params}));
        let marked: Vec<bool> = opened
            .doc
            .features
            .iter()
            .filter_map(|f| match f.kind {
                solidcraft_doc::FeatureKind::Draft { rounds_follow, .. } => Some(rounds_follow),
                _ => None,
            })
            .collect();
        assert_eq!(marked, [false], "{file}: still unmarked");
        let failed: Vec<String> = opened
            .doc
            .features
            .iter()
            .filter_map(|f| opened.model.result(f.id).and_then(|r| r.error.clone()).map(|e| format!("{}: {e}", f.name)))
            .collect();
        assert!(failed.is_empty(), "{file}: {failed:?}");
        let got = volume(&opened);
        assert!(near(got, want), "{file} at {angle}: {got} against {want}");
    }
}

/// A 26.1 × 55 × 55.7 block with a hole of radius 4.7 through it, its side at x = 26.1 drafted
/// by `angle` degrees about the XY plane, and the volume that leaves.
fn drafted_into_a_hole(angle: f64) -> f64 {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 26.1, "width": 55.0, "height": 55.7, "corner": [0, 0, 0], "body_name": "A"}));
    let hole = json!({"base": [14.06, 27.5, -1], "axis": "Z", "radius": 4.7, "height": 57.7, "operation": "cut", "targets": ["A"]});
    run(&mut s, "solid.cylinder", hole);
    run(&mut s, "solid.draft", json!({"faces": [[26.1, 27.5, 27.85]], "angle": angle, "neutral": "XY"}));
    volume(&s)
}

// Near the top the drafted face cuts into the hole (#37554). At height z the face stands at
// X(z) = 26.1 − z·tan a, which reaches the hole's side, x = 18.76, at z = 7.34/tan a. The part's
// volume is 55·(26.1·55.7 − tan a·55.7²/2) − π·4.7²·55.7, and with it the piece of the hole beyond
// the face, the integral from there to 55.7 of r²·acos(d/r) − d·√(r² − d²), d = X(z) − 14.06.

/// At 8° the face reaches the hole at z = 52.226814 and the piece beyond it is 1.915098.
#[test]
fn a_drafted_face_that_cuts_into_a_through_hole_builds() {
    let got = drafted_into_a_hole(8.0);
    assert!((got - 64103.078965).abs() < 1e-4, "{got}");
}

/// At 7.9° the face reaches the hole at z = 52.896529 and the piece beyond it is 1.102338.
#[test]
fn a_drafted_face_that_cuts_slightly_less_into_a_through_hole_builds() {
    let got = drafted_into_a_hole(7.9);
    assert!((got - 64254.079157).abs() < 1e-4, "{got}");
}

/// `draft-into-hole-refused-0.70.0.sc` was saved by the SolidCraft 0.70.0 release CLI: the block
/// and hole above, drafted by the parameter `taper`, built at 7.9° and then changed to 8°, where
/// 0.70.0 refused the draft. So the design holds the block with its hole and no draft. Opened
/// now, the rebuild says the part came out differently and keeps it as saved; Undo shows it
/// drafted.
///
/// As saved: 26.1·55·55.7 − π·4.7²·55.7 = 79957.35 − 3865.456442 = 76091.893558.
///
/// Drafted, with t = tan 8° = 0.1405408347: the block is 55·(26.1·55.7 − t·55.7²/2)
/// = 55·(1453.77 − 218.013267) = 67966.620308. The face stands d = 26.1 − 55.7·t − 14.06
/// = 4.2118755 from the hole's axis at the top. At each height the part of the hole beyond the
/// face has the area r²·acos(d/r) − d·√(r² − d²), with r = 4.7, and dz = −dd/t, so over the
/// heights it is (r²·s − r²·d·acos(d/r) − s³/3)/t with s = √(r² − d²) = 2.0856905 and
/// acos(d/r) = 0.4597945, which is 1.915098. That volume is missing from the hole, so the part is
/// 67966.620308 − 3865.456442 + 1.915098 = 64103.078964.
#[test]
fn a_draft_into_a_hole_refused_by_0_70_0_builds_on_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/draft-into-hole-refused-0.70.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    run(&mut opened, "doc.open", json!({"path": path}));
    let near = |got: f64, want: f64| (got - want).abs() < 1e-4;
    let saved = volume(&opened);
    assert!(near(saved, 76091.893558), "shown as 0.70.0 saved it at first: {saved}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently"), "{said}");
    let kept = volume(&opened);
    assert!(near(kept, 76091.893558), "kept as saved: {kept}");
    run(&mut opened, "edit.undo", json!({}));
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results);
    let rebuilt = volume(&opened);
    assert!(near(rebuilt, 64103.078965), "rebuilt: {rebuilt}");
}

/// A session with one tapered extrude of the closed polygon `pts`, or the refusal.
fn tapered(pts: serde_json::Value, extent: serde_json::Value) -> Result<Session, String> {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    run(&mut s, "sketch.line", json!({"points": pts, "closed": true}));
    run(&mut s, "sketch.finish", json!({}));
    let mut p = json!({"sketch": "S"});
    if let (Some(p), Some(extent)) = (p.as_object_mut(), extent.as_object()) {
        p.extend(extent.clone());
    }
    s.execute("solid.extrude", &p).map_err(|e| e.to_string())?;
    Ok(s)
}

fn warning(s: &Session) -> Option<String> {
    s.model.results.last().and_then(|r| r.warning.clone())
}

/// #36572: a 0.2 mm strip leaning in 3 degrees closes at 0.1 / tan 3 deg = 1.9081 mm, and the
/// extrude says so; one that runs its whole distance says nothing.
#[test]
fn a_taper_that_closes_the_profile_says_how_far_it_reached() {
    let strip = json!([[0, 0], [0.2, 0], [0.2, 20], [0, 20]]);
    let note = "the taper closes the profile 1.908 mm from the start, short of the 10 mm asked for";
    let one = tapered(strip.clone(), json!({"distance": 10, "taper": "-3 deg"})).unwrap();
    assert_eq!(warning(&one).as_deref(), Some(note));
    let both = tapered(strip.clone(), json!({"distance": 10, "distance2": 1, "taper": "-3 deg"})).unwrap();
    assert_eq!(warning(&both).as_deref(), Some(note), "only the first side is short");
    for extent in
        [json!({"distance": 1.9, "taper": "-3 deg"}), json!({"distance": 10, "taper": "-0.5 deg"}), json!({"distance": 10, "taper": "3 deg"})]
    {
        assert_eq!(warning(&tapered(strip.clone(), extent.clone()).unwrap()), None, "{extent}");
    }
}

/// #36572: a 0.2 mm strip beside a 2 mm one is refused with its width, the depth 0.1 / tan 3 deg
/// it closes at, and a distance and a taper (below atan(0.1 / 10) = 0.5729 deg) that build.
#[test]
fn a_refused_taper_names_the_narrow_part_and_what_builds() {
    let step = json!([[0, 0], [2, 0], [2, 20], [0.2, 20], [0.2, 40], [0, 40]]);
    let Err(e) = tapered(step.clone(), json!({"distance": 10, "taper": "-3 deg"})) else { panic!("built") };
    assert!(e.contains("the profile is 0.2 mm wide there, which closes 1.9081 mm from the start"), "{e}");
    assert!(e.contains("a distance of 1.9042 mm builds, and so does a taper within 0.5717° of straight"), "{e}");
    for extent in [json!({"distance": 1.9042, "taper": "-3 deg"}), json!({"distance": 10, "taper": "-0.5717 deg"})] {
        assert_eq!(warning(&tapered(step.clone(), extent.clone()).unwrap()), None, "{extent}");
    }
}

/// #36572: what a refusal says builds was tried on one side of a two-sided extrude, so it names
/// the side: with the first distance shortened as it says, the second side is the one refused.
#[test]
fn a_refused_taper_on_two_sides_names_the_side() {
    let step = json!([[0, 0], [2, 0], [2, 20], [0.2, 20], [0.2, 40], [0, 40]]);
    let refusal = |extent: serde_json::Value| tapered(step.clone(), extent).err().unwrap();
    let e = refusal(json!({"distance": 10, "distance2": 10, "taper": "-3 deg"}));
    assert!(e.contains("a distance of 1.9042 mm builds") && e.ends_with("(for the first side only)"), "{e}");
    let e = refusal(json!({"distance": 1.9042, "distance2": 10, "taper": "-3 deg"}));
    assert!(e.ends_with("(for the second side only)"), "{e}");
    let e = refusal(json!({"distance": 20, "direction": "symmetric", "taper": "-3 deg"}));
    assert!(e.ends_with("(for each side)"), "{e}");
}

/// #36572: Through All's tool runs past the bodies by a margin nobody asked for. A strip that
/// closes at 1.9081 mm goes through a 1.9 mm plate, and is short only in a thicker one.
#[test]
fn a_tapered_through_all_is_short_only_when_it_does_not_go_through() {
    let plate = json!([[-5, -5], [5, -5], [5, 25], [-5, 25]]);
    for (thick, note) in
        [(1.9, None), (5.0, Some("the taper closes the profile 1.908 mm from the start, short of the 5 mm to the far side of the bodies"))]
    {
        let mut s = tapered(plate.clone(), json!({"distance": thick})).unwrap();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Strip"}));
        run(&mut s, "sketch.line", json!({"points": [[0, 0], [0.2, 0], [0.2, 20], [0, 20]], "closed": true}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "Strip", "through_all": true, "operation": "cut", "taper": "-3 deg"}));
        assert_eq!(warning(&s).as_deref(), note, "{thick} mm");
    }
}

/// A session with sketch `S` of the closed polygons `loops`.
fn sketched(loops: &[serde_json::Value]) -> Session {
    let mut s = Session::default();
    run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
    for pts in loops {
        run(&mut s, "sketch.line", json!({"points": pts, "closed": true}));
    }
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// #36572: in the one sheet of a surface extrude a profile that runs the whole 10 mm must not hide
/// one that closes at 1.9081 mm, and a refusal says which profile its distance was tried on.
#[test]
fn a_tapered_surface_extrude_reports_each_profile() {
    let strip = json!([[0, 0], [0.2, 0], [0.2, 20], [0, 20]]);
    let wide = json!([[5, 0], [10, 0], [10, 20], [5, 20]]);
    let step = json!([[20, 0], [22, 0], [22, 20], [20.2, 20], [20.2, 40], [20, 40]]);
    let extrude =
        |s: &mut Session| s.execute("surface.extrude", &json!({"sketch": "S", "distance": 10, "taper": "-3 deg"})).map_err(|e| e.to_string());
    let mut s = sketched(&[strip, wide.clone()]);
    extrude(&mut s).unwrap();
    let note = "the taper closes 1 of 2 profiles 1.908 mm from the start, short of the 10 mm asked for";
    assert_eq!(warning(&s).as_deref(), Some(note));
    let e = extrude(&mut sketched(&[wide, step])).unwrap_err();
    assert!(e.contains("a distance of 1.9042 mm builds") && e.ends_with("(for profile 2 of 2 only)"), "{e}");
}

/// #36572: the distance a refusal names was tried on the outline that closes, not on the profile's
/// holes, so with a hole it says so.
#[test]
fn a_refused_taper_of_a_profile_with_a_hole_names_the_outline() {
    let step = json!([[0, 0], [10, 0], [10, 20], [0.2, 20], [0.2, 40], [0, 40]]);
    let mut s = sketched(&[step, json!([[4, 5], [6, 5], [6, 7], [4, 7]])]);
    let p = json!({"sketch": "S", "profiles": [{"point": [1, 1]}], "distance": 10, "taper": "-3 deg"});
    let e = s.execute("solid.extrude", &p).unwrap_err().to_string();
    assert!(e.contains("a distance of 1.9042 mm builds") && e.ends_with("(for one outline of the profile only)"), "{e}");
}

/// bherbruck's lost-hole rib (review of tangency-labs/solidcraft#34515, 12-25, his
/// lost-hole.json): a box 8 × 44 × 30 (x −4 to 4, y 0 to 44) with a cylinder r 4 along y joined
/// on its top (a full round about z = 30), a hole 5.62 along x through both walls about y = 22,
/// z = 28.839, then its walls drafted 5° about XY. The hole crosses the line where the walls met
/// the round (z = 30) and lies wholly below the line where the drafted walls meet the round that
/// follows them (z = 32.98). The draft built a closed body without the hole, at the drafted rib's
/// 7,498.741 mm³, and said nothing; 0.72.0 refuses it. Now the hole is kept, at the volume of the
/// rib drafted first and cut after (his lost-hole-drafted-first.json, 7,425.466), or the draft is
/// refused.
#[test]
fn a_hole_beside_a_round_that_follows_is_kept_or_the_draft_refused() {
    let rib = |s: &mut Session| {
        run(s, "solid.box", json!({"corner": [-4, 0, 0], "length": 8, "width": 44, "height": 30, "operation": "new"}));
        run(s, "solid.cylinder", json!({"base": [0, 0, 30], "radius": 4, "height": 44, "axis": [0, 1, 0], "operation": "join"}));
    };
    let hole = json!({"base": [-9, 22.0, 28.838700477890015], "radius": 2.81, "height": 18, "axis": [1, 0, 0], "operation": "cut"});
    let draft = json!({"faces": [[4, 5.5, 0.4], [-4, 5.5, 0.4]], "neutral": "XY", "angle": 5});
    let mut first = crate::session();
    rib(&mut first);
    run(&mut first, "solid.draft", draft.clone());
    run(&mut first, "solid.cylinder", hole.clone());
    let want = volume(&first);
    assert!((want - 7425.466).abs() < 1e-2, "drafted first, then cut: {want}");
    let mut s = crate::session();
    rib(&mut s);
    run(&mut s, "solid.cylinder", hole);
    if s.execute("solid.draft", &draft).is_ok() {
        let got = volume(&s);
        assert!((got - want).abs() < 1e-2, "the hole kept: {got} against {want} (7,498.741 is the rib without it)");
    }
}

/// bherbruck's first part (review of tangency-labs/solidcraft#34515, 12-25 21:38Z): a rib R 8.95
/// whose round begins 31.03 up, sketched and extruded 59.85 on a turned plane, with a pocket 3.37
/// square whose floor lies on the line where the round begins, then its two walls drafted −5°
/// (leaning out) about the rib's base. The draft built a valid body without a message, with the
/// wall running on across the pocket to the round's old line: a flat lug, 47,038.6939 mm³
/// against 47,036.6596 for the rib drafted first and cut after; 0.72.0 refuses it. And the same
/// rib with the pocket below the line (its ceiling on it) drafted +5° (leaning in): a flat dent,
/// 33,698.6748 against 33,702.9017. Now each is the rib drafted first and cut after, or the draft
/// is refused.
#[test]
fn a_pocket_on_the_line_where_a_following_round_began_leaves_no_lug_or_dent() {
    let turned = |origin: [f64; 3], x_dir: [f64; 3]| json!({"origin": origin, "x_dir": x_dir, "y_dir": [-0.41296605701249106, -0.33873067553807856, 0.8454114768590931]});
    let rib = |s: &mut Session| {
        let plane =
            turned([-17.575658733605344, 28.386485308765415, -8.597030281792254], [-0.4403965525856941, 0.886791321216508, 0.14018569501099626]);
        run(s, "sketch.create", json!({"plane": plane, "name": "K1"}));
        run(s, "sketch.line", json!({"points": [[-8.95, 31.03], [-8.95, 0], [8.95, 0], [8.95, 31.03]]}));
        run(s, "sketch.arc.three_point", json!({"start": [8.95, 31.03], "through": [0, 39.980000000000004], "end": [-8.95, 31.03]}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "K1", "distance": 59.85, "operation": "new", "body_name": "A"}));
    };
    let pocket = |s: &mut Session, low: f64, high: f64| {
        let plane =
            turned([-29.40030617053123, 52.196832283428655, -4.833044370747004], [0.7971887557073243, 0.3144243662068782, 0.5153905370776718]);
        run(s, "sketch.create", json!({"plane": plane, "name": "K2"}));
        let (a, b) = (13.226733670099485, 16.597724659959685);
        run(s, "sketch.line", json!({"points": [[a, low], [b, low], [b, high], [a, high]], "closed": true}));
        run(s, "sketch.finish", json!({}));
        run(s, "solid.extrude", json!({"sketch": "K2", "distance": 23.269999999999996, "operation": "cut", "targets": ["A"]}));
    };
    let draft = |angle: &str| {
        json!({
            "faces": [[-23.45303902281325, 33.92275570776845, 1.7614120724014057], [-15.569940731529325, 18.049191057992964, -0.747911868295426]],
            "angle": angle,
            "neutral": {"origin": [-17.575658733605344, 28.386485308765415, -8.597030281792254], "normal": [-0.41296605701249106, -0.33873067553807856, 0.8454114768590931]}
        })
    };
    // (pocket from, to; the draft's angle; the rib drafted first and cut after; the lug or dent)
    for (low, high, angle, right, wrong) in
        [(31.03, 34.400990989860205, "-5 deg", 47036.6596, 47038.6939), (31.03 - 2.05, 31.03, "5 deg", 33702.9017, 33698.6748)]
    {
        let mut first = crate::session();
        rib(&mut first);
        run(&mut first, "solid.draft", draft(angle));
        pocket(&mut first, low, high);
        let want = volume(&first);
        assert!((want - right).abs() < 1e-3, "{angle}: drafted first, then cut: {want}");
        let mut s = crate::session();
        rib(&mut s);
        pocket(&mut s, low, high);
        if s.execute("solid.draft", &draft(angle)).is_ok() {
            let got = volume(&s);
            assert!((got - want).abs() < 1e-3, "{angle}: {got} against {want} ({wrong} has the wall run on to the round's old line)");
        }
    }
}

/// bherbruck's two turned ribs of 12-26 (tangency-labs/solidcraft#34515, comment 8103044421),
/// whose lugs the check after the move let through at 57574b71a7: a rib R 8.57 with a pocket
/// 6.728 wide cut with its floor 0.00001 below the line where the round begins, drafted −3°, and
/// a rib R 3.86 with a pad 1.056 wide joined with its lower edge 0.00001 above that line, drafted
/// −2°. The move left each drafted wall stored as a surface that isn't a plane, though it lies on
/// the drafted plane, so the wall's corners standing 0.22 and 0.053 mm off the new round were
/// judged only as points that might lie on the round: 31,069.0131 against 31,067.9749 for the
/// rib drafted first and cut after, 3,006.26552 against 3,006.25281 for the pad. Now each is the
/// rib drafted first and cut or joined after, or the draft is refused.
#[test]
fn a_drafted_wall_not_stored_as_a_plane_still_ends_where_its_round_now_meets_it() {
    let pocket = (
        json!([
            {"command": "sketch.create", "params": {"plane": {"origin": [-13.87, 3.21, -15.88], "x_dir": [-0.21132986816823587, 0.44189816808226895, 0.8718174670569125], "y_dir": [-0.6406256853834795, 0.6110386977650513, -0.4650058505659227]}, "name": "S"}},
            {"command": "sketch.line", "params": {"points": [[-8.57, 31.94], [-8.57, 0], [8.57, 0], [8.57, 31.94]]}},
            {"command": "sketch.arc.three_point", "params": {"start": [8.57, 31.94], "through": [0, 40.510000000000005], "end": [-8.57, 31.94]}},
            {"command": "sketch.finish", "params": {}},
            {"command": "solid.extrude", "params": {"sketch": "S", "distance": 42.85, "operation": "new", "body_name": "A"}}
        ]),
        json!([
            {"command": "sketch.create", "params": {"plane": {"origin": [-19.303290910605345, 14.571201901395135, 6.53442707803322], "x_dir": [-0.7381994432718999, -0.6567782874601786, 0.15396058935302878], "y_dir": [-0.6406256853834795, 0.6110386977650513, -0.4650058505659227]}, "name": "F"}},
            {"command": "sketch.line", "params": {"points": [[18.061, 31.939989999999998], [24.789, 31.939989999999998], [24.789, 38.667989999999996], [18.061, 38.667989999999996]], "closed": true}},
            {"command": "sketch.finish", "params": {}},
            {"command": "solid.extrude", "params": {"sketch": "F", "distance": 22.282, "operation": "cut", "targets": ["A"]}}
        ]),
        json!({
            "faces": [[-23.08484613331432, 11.72632211774302, -12.60032191729384], [-19.462652192910756, 4.15218751681293, -27.54327330264932]],
            "angle": "-3 deg",
            "neutral": {"origin": [-13.87, 3.21, -15.88], "normal": [-0.6406256853834795, 0.6110386977650513, -0.4650058505659227]}
        }),
        31067.9749,
        31069.0131,
    );
    let pad = (
        json!([
            {"command": "sketch.create", "params": {"plane": {"origin": [39.4, 9.92, 19.52], "x_dir": [-0.8749623049795743, 0.18927485273588002, -0.4456635446013523], "y_dir": [-0.47411016455494925, -0.5217516222263867, 0.7092212606583455]}, "name": "S"}},
            {"command": "sketch.line", "params": {"points": [[-3.86, 15.73], [-3.86, 0], [3.86, 0], [3.86, 15.73]]}},
            {"command": "sketch.arc.three_point", "params": {"start": [3.86, 15.73], "through": [0, 19.59], "end": [-3.86, 15.73]}},
            {"command": "sketch.finish", "params": {}},
            {"command": "solid.extrude", "params": {"sketch": "S", "distance": 19.3, "operation": "new", "body_name": "A"}}
        ]),
        json!([
            {"command": "sketch.create", "params": {"plane": {"origin": [34.33396825416826, 11.015901397340745, 16.93960807675817], "x_dir": [-0.09828792769465373, 0.8318354854332344, 0.5462501335867532], "y_dir": [-0.47411016455494925, -0.5217516222263867, 0.7092212606583455]}, "name": "F"}},
            {"command": "sketch.line", "params": {"points": [[9.122, 15.730009999999998], [10.178, 15.730009999999998], [10.178, 16.786009999999997], [9.122, 16.786009999999997]], "closed": true}},
            {"command": "sketch.finish", "params": {}},
            {"command": "solid.extrude", "params": {"sketch": "F", "distance": 4.632, "operation": "join", "targets": ["A"]}}
        ]),
        json!({
            "faces": [[33.70944135606376, 8.830632021028634, 21.568258950014485], [40.464150350506074, 7.36943015790764, 25.008781514336924]],
            "angle": "-2 deg",
            "neutral": {"origin": [39.4, 9.92, 19.52], "normal": [-0.47411016455494925, -0.5217516222263867, 0.7092212606583455]}
        }),
        3006.25281,
        3006.26552,
    );
    let steps = |s: &mut Session, list: &serde_json::Value| {
        for step in list.as_array().into_iter().flatten() {
            run(s, step["command"].as_str().unwrap_or_default(), step["params"].clone());
        }
    };
    // (the rib, the pocket or pad, the draft, the rib drafted first and cut or joined after, the lug)
    for (name, (rib, feature, draft, right, wrong)) in [("pocket", pocket), ("pad", pad)] {
        let mut first = crate::session();
        steps(&mut first, &rib);
        run(&mut first, "solid.draft", draft.clone());
        steps(&mut first, &feature);
        let want = volume(&first);
        assert!((want - right).abs() < 1e-3, "{name}: drafted first, then cut or joined: {want}");
        let mut s = crate::session();
        steps(&mut s, &rib);
        steps(&mut s, &feature);
        if s.execute("solid.draft", &draft).is_ok() {
            let got = volume(&s);
            assert!((got - want).abs() < 1e-3, "{name}: {got} against {want} ({wrong} has the wall run on past the round's new line)");
        }
    }
}

/// Two tapered extrudes saved by the SolidCraft 0.71.0 release CLI, each a wrong body it gave
/// without a message (#38852):
///
/// - `taper-slots-crossing-0.71.0.sc`: a sharp comb outline leaning out, whose slots close on the
///   way up. 0.71.0 let their walls run through each other, 267,639.080 mm³ for 246,989.621.
/// - `taper-round-past-a-side-0.71.0.sc`: a comb outline with rounds leaning in, whose sections
///   part on the way up, 35,708.301 mm³ for 1,318.596.
///
/// Both right volumes were also worked out without the kernel, from the outline moved in or out
/// step by step. Opened now, each is shown and kept as saved with a message that it came out
/// differently; Undo shows the right body.
#[test]
fn tapered_extrudes_saved_wrong_by_0_71_0_open_as_saved_and_say_so() {
    let near = |got: f64, want: f64| (got - want).abs() < 1e-6 * want;
    for (file, was, right) in
        [("taper-slots-crossing-0.71.0.sc", 267_639.0797328142, 246_989.621), ("taper-round-past-a-side-0.71.0.sc", 35_708.30100975355, 1_318.596)]
    {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut opened = crate::session();
        opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        run(&mut opened, "doc.open", json!({"path": path}));
        let shown = volume(&opened);
        assert!(near(shown, was), "{file}: shown as saved at first: {shown}");
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains("B came out differently"), "{file}: {said}");
        let kept = volume(&opened);
        assert!(near(kept, was), "{file}: kept as saved: {kept}");
        run(&mut opened, "edit.undo", json!({}));
        let rebuilt = volume(&opened);
        assert!(near(rebuilt, right), "{file}: rebuilt: {rebuilt}");
    }
}

/// Two plates with a keyhole slot, extruded with a deep inward taper, each saved by a SolidCraft
/// release CLI as a wrong body it gave without a message (#39691). The slot's round is drawn as
/// two arcs, and it is where they join that the round reaches the plate's far side:
///
/// - `taper-keyhole-0.72.0.sc`: 5,254.555 mm³ for 5,286.638.
/// - `taper-keyhole-turned-0.71.0.sc`: 3,148.431 mm³ for 3,400.494.
///
/// Both right volumes were also worked out without the kernel, from the outline moved in step by
/// step. Opened now, each is shown and kept as saved with a message that it came out differently;
/// Undo shows the right body.
#[test]
fn tapered_keyhole_plates_saved_wrong_open_as_saved_and_say_so() {
    let near = |got: f64, want: f64| (got - want).abs() < 1e-6 * want;
    for (file, was, right) in [("taper-keyhole-0.72.0.sc", 5_254.554523, 5_286.637_7), ("taper-keyhole-turned-0.71.0.sc", 3_148.431345, 3_400.493_6)]
    {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut opened = crate::session();
        opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        run(&mut opened, "doc.open", json!({"path": path}));
        let shown = volume(&opened);
        assert!(near(shown, was), "{file}: shown as saved at first: {shown}");
        let said = opened.settle_recheck(true).join(" ");
        assert!(said.contains("B came out differently"), "{file}: {said}");
        let kept = volume(&opened);
        assert!(near(kept, was), "{file}: kept as saved: {kept}");
        run(&mut opened, "edit.undo", json!({}));
        let rebuilt = volume(&opened);
        assert!(near(rebuilt, right), "{file}: rebuilt: {rebuilt}");
    }
}
