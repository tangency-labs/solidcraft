use super::*;

/// The volume of Part, the only body, and its number of shells.
#[track_caller]
fn part(s: &mut Session) -> (f64, u64) {
    let m = run(s, "inspect.measure", json!({}));
    let b = &m["bodies"][0];
    assert!(m["body_count"] == 1 && b["name"] == "Part" && b["closed"] == true, "{m}");
    (b["volume_mm3"].as_f64().unwrap(), b["kernel"]["shells"].as_u64().unwrap())
}

/// #29672: `threaded-rod-shell-0.69.0.sc`, saved by SolidCraft 0.69.0, is a rod of radius 6 and height 14 with a
/// modelled M12x1.75 thread, a closed shell of 1.2, which 0.69.0 refused, and a hole of diameter 2 and depth 0.5
/// in the middle of its top (`pi / 2`), which stays within the wall.
///
/// The thread's profile (ISO 68-1) is `h = 5 sqrt(3) / 16 * 1.75` deep, so its root radius is `r = 6 - h`. The
/// groove is `1.75 / 4` wide there and `7 / 8 * 1.75` wide at radius 6: an area of `9 / 16 * 1.75 h` with its
/// middle at `r + 16 / 27 h`, which goes round `14 / 1.75` = 8 times (Pappus). A wall of 1.2 uses up the whole
/// thread, so the cavity is a cylinder of radius `r - 1.2` and height `14 - 2.4`.
///
/// The design opens as saved, solid, then rebuilt, the note naming the shell: the shell has made that
/// cavity and the hole is still in the top. Undo shows it as saved.
#[test]
fn a_shell_of_a_threaded_rod_0_69_0_refused_is_shown_solid_as_saved_and_hollow_with_undo() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/threaded-rod-shell-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    let h = 5.0 * 3.0_f64.sqrt() / 16.0 * 1.75;
    let r = 6.0 - h;
    let groove = 8.0 * 2.0 * PI * (r + 16.0 / 27.0 * h) * (9.0 / 16.0 * 1.75 * h);
    let solid = PI * 36.0 * 14.0 - groove - PI / 2.0;
    let (saved, shells) = part(&mut s);
    assert!(rel(saved, solid) < 1e-6 && shells == 1, "shown as saved: {saved} against {solid}, {shells} shells");
    let said = s.settle_recheck(true).join(" ");
    assert!(said.contains("1 shells saved, 2 rebuilt"), "{said}");
    crate::tests::rebuilt_then_undone(&mut s, &said, "Part");
    let (kept, shells) = part(&mut s);
    assert!(rel(kept, saved) < 1e-9 && shells == 1, "kept as saved: {kept}, {shells} shells");
    run(&mut s, "edit.redo", json!({}));
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    let bore = r - 1.2;
    let hollow = solid - PI * bore * bore * (14.0 - 2.4);
    let (rebuilt, shells) = part(&mut s);
    assert!(rel(rebuilt, hollow) < 1e-6 && shells == 2, "rebuilt: {rebuilt} against {hollow}, {shells} shells");
}
