use super::*;

/// #42675: a block with a rounded end, shelled outward with that end opened, had metal standing over the opening: the
/// side walls ran on past the end's beginning, and the floor and the lid past its round, up to an arc of radius `r + t`.
/// They end flush with the opened round now, as on a box with a side opened.
///
/// `rounded-end-shell-0.73.0.sc`, `-0.75.0.sc` and `-0.76.0.sc` are one design saved by the CLI of each release: a
/// block 36 long, 2 `r` = 21.6 wide and 12 high, a cylinder of radius `r` joined at its end, and a Shell of 2 to the
/// outside. Each opens with the body it was saved with, says that it came out differently, and is rebuilt flush.
///
/// By hand, with `t` the wall: the block and its round hold (36 · 2r + π r² / 2) · 12. The outside is
/// (38 · 2(r + t) + π r² / 2) · 16 flush, and as saved the end's plan has the radius `r + t` and the hollow goes
/// through the walls within `|y| < r`: r · √((r + t)² - r²) + (r + t)² · asin(r / (r + t)) - π r² / 2 more.
#[test]
fn a_rounded_end_shelled_by_an_older_version_opens_as_saved_and_is_rebuilt_flush() {
    let (l, r, h, t) = (36.0, 10.8, 12.0, 2.0);
    let (half, b) = (PI / 2.0 * r * r, r + t);
    let part = (l * 2.0 * r + half) * h;
    let flush = ((l + t) * 2.0 * b + half) * (h + 2.0 * t) - part;
    let past = r * (b * b - r * r).sqrt() + b * b * cad_geom::det::asin(r / b) - half;
    let standing = ((l + t) * 2.0 * b + PI / 2.0 * b * b) * (h + 2.0 * t) - part - past * h;
    assert!((flush - 6966.4707).abs() < 1e-3 && (standing - 7486.5666).abs() < 1e-3, "{flush}, {standing}");
    for version in ["0.73.0", "0.75.0", "0.76.0"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("src/tests/fixtures/rounded-end-shell-{version}.sc"));
        let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
        run(&mut s, "doc.open", json!({"path": path}));
        let volume = |s: &mut Session| run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap();
        let shown = volume(&mut s);
        assert!(rel(shown, standing) < 1e-6, "{version}, shown as saved: {shown}, by hand {standing}");
        let said = s.settle_recheck(true).join(" ");
        assert!(said.contains("came out differently"), "{version}: {said}");
        if said.contains("Undo shows the rebuilt one") {
            run(&mut s, "edit.undo", json!({}));
        }
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{version}: {:?}", s.model.results);
        let rebuilt = volume(&mut s);
        assert!(rel(rebuilt, flush) < 1e-6, "{version}, rebuilt: {rebuilt}, by hand {flush}");
    }
}
