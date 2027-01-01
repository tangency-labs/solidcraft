use super::*;

/// #31840: `ball-split-by-touching-sheet-0.69.0.sc`, saved by SolidCraft 0.69.0, is a ball of radius 1 about 100 m
/// from the origin, split by a cylinder sheet of radius 0.4 that touches it from inside. Where the two touch, the
/// curve they meet in crosses itself. That far out the coordinates' rounding makes it turn a small corner there
/// instead. Kept in one edge, the corner fails the kernel's check and Split1 is refused.
///
/// The design opens with both parts, as it was saved, and nothing is said.
///
/// The part inside the sheet, for a radius `b` in a ball of radius 1, is
/// `8/3 asin(sqrt b) - 8/9 sqrt(b (1 - b)) (3 + 2 b - 8 b^2)`: `2 pi / 3 - 8 / 9` at `b = 1/2` (Viviani's window)
/// and the whole ball at `b = 1`. At `b = 0.4` it is 0.728546469905891, and the other part is the rest of `4 pi / 3`.
#[test]
fn a_far_ball_split_by_a_sheet_touching_it_saved_by_0_69_0_opens_the_same() {
    let inside = 0.728546469905891;
    let want = [("A", inside, 3), ("A (1)", 4.0 * std::f64::consts::PI / 3.0 - inside, 2)];
    let holds = |s: &mut Session, when: &str| {
        let m = run(s, "inspect.measure", json!({}));
        let bodies = m["bodies"].as_array().unwrap();
        assert_eq!(bodies.len(), 3, "{when}: the two parts and the sheet: {m}");
        for (name, volume, faces) in want {
            let b = bodies.iter().find(|b| b["name"] == name).unwrap_or_else(|| panic!("{when}: no {name}: {m}"));
            assert_eq!(b["faces"], faces, "{when}: {b}");
            assert!(rel(b["volume_mm3"].as_f64().unwrap(), volume) < 1e-9, "{when}: {b} against {volume}");
        }
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/ball-split-by-touching-sheet-0.69.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    holds(&mut s, "shown as saved");
    let said = s.settle_recheck(true);
    assert!(said.is_empty(), "{said:?}");
    assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
    holds(&mut s, "rebuilt");
}
