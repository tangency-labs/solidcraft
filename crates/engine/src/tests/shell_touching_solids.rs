//! #41481: a shell to the inside of a body whose solids touch left one of them filled in, or filled all
//! of them, by their order in the file. (Walls to the outside of such a body: #41893, in `tests.rs`.)

use super::*;

/// `touching-blocks.step`, a block of 100 x 50 x 50 against the middle of the side of a cube of 100 at
/// x = 100, with a second such block against the side at x = 0: the file around its list of solids, and
/// the numbers of the block, the cube and the second block.
fn blocks_and_cube() -> ([String; 2], [String; 3]) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/touching-blocks.step");
    let text = std::fs::read_to_string(path).unwrap();
    let (before, rest) = text.split_once("SHELL_BASED_SURFACE_MODEL('',(").unwrap();
    let (shells, after) = rest.split_once(')').unwrap();
    let (block, cube) = shells.split_once(',').unwrap();
    // the block's lines once more, 200 mm lower in x and with numbers 1000 higher
    let (_, lines) = before.split_once("#15=").unwrap();
    let (lines, _) = lines.split_once(&format!("\n{block}=")).unwrap();
    let last = before.lines().find(|line| line.starts_with(&format!("{block}="))).unwrap();
    let renumbered = |line: &str| {
        let mut parts = line.split('#');
        let mut out = parts.next().unwrap().to_string();
        for part in parts {
            let end = part.find(|c: char| !c.is_ascii_digit()).unwrap();
            let number: usize = part[..end].parse().unwrap();
            out += &format!("#{}{}", number + 1000, &part[end..]);
        }
        out.replace("(100.0,", "(-100.0,").replace("(200.0,", "(0.0,") + "\n"
    };
    let second: String = format!("#15={lines}\n{last}").lines().map(renumbered).collect();
    let before = before.replacen("DATA;\n", &format!("DATA;\n{second}"), 1);
    let far = format!("#{}", block.trim_start_matches('#').parse::<usize>().unwrap() + 1000);
    ([format!("{before}SHELL_BASED_SURFACE_MODEL('',("), after.to_string()], [block.to_string(), cube.to_string(), far])
}

/// Shelled 6 mm inward, closed and with the top of each solid open in turn, in every order of two and of
/// three solids: each keeps its volume less that of itself 6 mm further in, up to its top where that is
/// open.
#[test]
fn a_shell_to_the_inside_hollows_every_solid_that_touches_another() {
    let ([before, after], solids) = blocks_and_cube();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("touching.step");
    // what is left of each, closed and open, and a point on its top
    let block = [250_000.0 - 88.0 * 38.0 * 38.0, 250_000.0 - 88.0 * 38.0 * 44.0];
    let cube = [1_000_000.0 - 88.0 * 88.0 * 88.0, 1_000_000.0 - 88.0 * 88.0 * 94.0];
    let left = [block, cube, block];
    let top = [[150.0, 50.0, 75.0], [50.0, 50.0, 100.0], [-50.0, 50.0, 75.0]];
    let orders: [&[usize]; 8] = [&[0, 1], &[1, 0], &[0, 1, 2], &[0, 2, 1], &[1, 0, 2], &[1, 2, 0], &[2, 0, 1], &[2, 1, 0]];
    for order in orders {
        let listed: Vec<&str> = order.iter().map(|&i| solids[i].as_str()).collect();
        std::fs::write(&file, format!("{before}{}){after}", listed.join(","))).unwrap();
        for open in std::iter::once(None).chain(order.iter().copied().map(Some)) {
            let mut s = Session::default();
            run(&mut s, "file.insert_step", json!({"path": file}));
            let faces: Vec<_> = open.iter().map(|&i| top[i]).collect();
            run(&mut s, "solid.shell", json!({"body": "Import", "faces": faces, "thickness": 6}));
            let m = run(&mut s, "inspect.measure", json!({}));
            let bodies = m["bodies"].as_array().unwrap();
            assert!(bodies.len() == 1 && bodies[0]["closed"] == json!(true), "{order:?} open at {open:?}: {m}");
            let want: f64 = order.iter().map(|&i| left[i][usize::from(open == Some(i))]).sum();
            let got = m["total"]["volume_mm3"].as_f64().unwrap();
            assert!(rel(got, want) < 1e-9, "{order:?} open at {open:?}: {got}, want {want}");
        }
    }
}

/// The volume of each body, in order.
fn volumes(s: &mut Session) -> Vec<f64> {
    let measured = run(s, "inspect.measure", json!({}));
    measured["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).collect()
}

#[track_caller]
fn near(got: &[f64], want: [f64; 2], what: &str) {
    assert!(got.len() == 2 && got.iter().zip(want).all(|(got, want)| (got - want).abs() < 1e-6), "{what}: {got:?} for {want:?}");
}

/// #41481: `shells-of-touching-boxes-0.73.0.sc`, saved by SolidCraft 0.73.0 (`solidcraft-cli run
/// --save`): two STEP files, each of one body of two boxes with a wall on one another, shelled by 1
/// with no face open. The first is 10 x 10 x 10 beside 20 x 10 x 20, its walls inside: 488 and 1408
/// by hand, but 0.73.0 filled the first box, 512 more. The second is 10 x 10 x 10 with another of
/// that size beside it, 3 to the side and 3 up, its walls outside: 12 x 12 x 12 twice, less the
/// 2 x 9 x 9 they share and the two boxes, is 1294, and 0.73.0 left 63 of it out (#41893). Opened, both are
/// shown as saved. Once rebuilt, each is said to come out differently, with both volumes, and shown
/// as rebuilt: an inserted STEP file is a linked component, whose body is never kept as saved
/// (`open_saved_model::linked_component`), so that it follows its file.
#[test]
fn shells_of_touching_boxes_0_73_0_got_wrong_say_so_when_opened() {
    let (saved, by_hand) = ([2408.0, 1231.0], [1896.0, 1294.0]);
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/shells-of-touching-boxes-0.73.0.sc");
    let mut s = Session { open_stale: Some(Box::new(|_| panic!("nothing view-only is shown"))), ..Session::default() };
    run(&mut s, "doc.open", json!({"path": path}));
    near(&volumes(&mut s), saved, "as saved");
    let said = s.settle_recheck(true);
    assert_eq!(said.len(), 2, "{said:?}");
    let two = [("Import", "one", "2408.000 mm³ saved, 1896.000"), ("Import (2)", "two", "1231.000 mm³ saved, 1294.000")];
    for (line, (body, component, both)) in said.iter().zip(two) {
        let start = format!("{body} came out differently when this version of SolidCraft rebuilt the design (");
        let end = format!(
            "; volume {both} mm³ rebuilt): it is shown as rebuilt, not kept as saved, so the linked component {component} still follows its file"
        );
        assert!(line.starts_with(&start) && line.ends_with(&end), "{line}");
    }
    near(&volumes(&mut s), by_hand, "rebuilt");

    // the second one's walls half inside: 11 x 11 x 11 twice less the 1 x 8 x 8 they share, less
    // 9 x 9 x 9 twice; all inside: 1000 - 8 x 8 x 8 twice
    for (direction, second) in [("both", 1140.0), ("inside", 976.0)] {
        run(&mut s, "timeline.edit", json!({"feature": "Shell2", "set": {"direction": direction}}));
        near(&volumes(&mut s), [1896.0, second], direction);
    }
}
