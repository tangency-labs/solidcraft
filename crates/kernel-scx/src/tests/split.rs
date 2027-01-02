//! Solids split into the parts on either side of a tool.

use std::collections::BTreeSet;

use scx_brep::FaceId;
use scx_surface::Surface;
use solidcraft_kernel_api::{HeldSplitTool, Plane, Seg2, Vec2};

use super::*;

fn level(z: f64) -> HeldSplitTool<'static> {
    HeldSplitTool::Plane(Plane { origin: v(0.0, 0.0, z), ..Plane::XY })
}

fn split(body: &dyn HeldBody, tool: &HeldSplitTool<'_>) -> Result<Vec<Arc<dyn HeldBody>>, BackendError> {
    ScxKernel.split_body(body, tool).expect("scx takes it")
}

/// The box around the corners of `body`.
fn around(body: &dyn HeldBody) -> [[f64; 3]; 2] {
    let all = corners(body);
    let most = |pick: fn(f64, f64) -> f64| [0, 1, 2].map(|k| all.iter().map(|p| p[k]).reduce(pick).unwrap());
    [most(f64::min), most(f64::max)]
}

fn fills(what: &str, body: &dyn HeldBody, low: [f64; 3], high: [f64; 3]) {
    let [l, h] = around(body);
    near(what, l, low);
    near(what, h, high);
    assert_eq!((corners(body).len(), body.topology().unwrap().unwrap().faces.len()), (8, 6), "{what}");
}

/// The face of `body` whose corners all have `at` as their coordinate `axis`.
fn face_at(body: &dyn HeldBody, axis: usize, at: f64) -> u64 {
    let body = ours(body);
    let flat = |f: FaceId| {
        body.brep().face(f).unwrap().uses().all(|u| {
            let p = [u.edge().start(), u.edge().end()].map(|v| v.point());
            p.iter().all(|p| ([p.x, p.y, p.z][axis] - at).abs() <= ROUNDING)
        })
    };
    let found: Vec<u64> = (0..).zip(&body.ids().faces).filter(|(_, f)| flat(**f)).map(|(place, _)| place).collect();
    assert_eq!(found.len(), 1);
    found[0]
}

/// The box from z = 3 to 33 cut at z = 13: the part under the plane first. Its bottom is the box's,
/// its sides are less of theirs, and the cut comes from no face.
#[test]
fn a_box_is_cut_in_two_by_a_plane() {
    let parts = split(&*made(BOX), &level(13.0)).unwrap();
    assert_eq!(parts.len(), 2);
    fills("under", &*parts[0], [1.0, 2.0, 3.0], [11.0, 22.0, 13.0]);
    fills("over", &*parts[1], [1.0, 2.0, 13.0], [11.0, 22.0, 33.0]);
    let mut from = Vec::new();
    for part in &parts {
        assert_eq!(part.notes(), []);
        let history = part.history().unwrap().unwrap();
        assert_eq!((history.operands, history.edges.len()), (1, 12));
        let count = |change: Change| history.faces.iter().filter(|(_, prov)| prov.change == change).count();
        assert_eq!((count(Change::Kept), count(Change::Generated)), (1, 1), "{:?}", history.faces);
        assert!(history.faces.iter().all(|(_, prov)| prov.origins.is_empty() == (prov.change == Change::Generated)), "{:?}", history.faces);
        from.extend(history.faces.iter().flat_map(|(_, prov)| prov.origins.clone()));
    }
    // Each side twice, the bottom and the top once.
    from.sort_unstable();
    let each = from.chunk_by(|a, b| a == b).map(<[_]>::len);
    assert_eq!(each.collect::<Vec<_>>().iter().fold([0; 3], |mut n, &times| (n[times] += 1, n).1), [0, 2, 4]);
}

/// Two posts on a plate cut off at one height are two parts, after the plate.
#[test]
fn each_piece_of_a_side_is_a_part_of_its_own() {
    let plate = made(Primitive::Box { a: Vec3::ZERO, b: v(30.0, 10.0, 5.0) });
    let post = |x: f64| made(Primitive::Box { a: v(x, 2.0, 4.0), b: v(x + 5.0, 8.0, 20.0) });
    let one = ScxKernel.boolean(&*plate, &*post(2.0), BoolOp::Union).unwrap().unwrap().unwrap();
    let both = ScxKernel.boolean(&*one, &*post(20.0), BoolOp::Union).unwrap().unwrap().unwrap();
    let parts = split(&*both, &level(10.0)).unwrap();
    assert_eq!(parts.len(), 3);
    near("the plate's part", around(&*parts[0])[1], [30.0, 10.0, 10.0]);
    let mut posts: Vec<_> = parts[1..].iter().map(|p| around(&**p)[0][0]).collect();
    posts.sort_by(f64::total_cmp);
    assert_eq!(posts, [2.0, 20.0]);
    for part in &parts[1..] {
        let x = around(&**part)[0][0];
        fills("a post", &**part, [x, 2.0, 10.0], [x + 5.0, 8.0, 20.0]);
    }
}

/// A body of two blocks apart, of which the tool cuts one: the other is a part too, whole and once.
/// A plane and a round wall have every block on a side. Faces that end before the second block may
/// be refused for it, by name, but the block is never left out without a word.
#[test]
fn a_part_the_tool_passes_by_is_not_lost() {
    let blocks = [Primitive::Box { a: Vec3::ZERO, b: v(20.0, 10.0, 10.0) }, Primitive::Box { a: v(0.0, 20.0, 0.0), b: v(20.0, 30.0, 10.0) }];
    let [one, other] = blocks;
    let body = combined(one, other, BoolOp::Union).unwrap().unwrap();
    let check = |what: &str, parts: &[Arc<dyn HeldBody>]| {
        assert_eq!(parts.len(), 3, "{what}");
        let passed: Vec<_> = parts.iter().filter(|p| around(&***p)[0][1] > 15.0).collect();
        let [passed] = passed.as_slice() else { panic!("{what}: the second block {} times", passed.len()) };
        fills(what, &***passed, [0.0, 20.0, 0.0], [20.0, 30.0, 10.0]);
        assert!(passed.history().unwrap().unwrap().faces.iter().all(|(_, prov)| prov.change == Change::Kept), "{what}");
    };
    let across = HeldSplitTool::Plane(Plane { origin: v(0.0, 5.0, 0.0), x: Vec3::Z, y: Vec3::X });
    check("a plane", &split(&*body, &across).unwrap());

    let pin = made(Primitive::Cylinder { base: v(15.0, 5.0, -5.0), axis: Vec3::Z, radius: 2.0, height: 20.0 });
    let round = (0..).zip(&ours(&*pin).ids().faces).find(|(_, f)| matches!(ours(&*pin).brep().face(**f).unwrap().surface(), Surface::Cylinder(_)));
    check("a round wall", &split(&*body, &HeldSplitTool::Face { body: &*pin, face: round.unwrap().0 }).unwrap());

    // Two sides of a box, which cut the corner 10 by 5 out of the first block.
    let tool = made(Primitive::Box { a: v(-10.0, -5.0, -5.0), b: v(10.0, 5.0, 15.0) });
    let (x, y) = (face_at(&*tool, 0, 10.0), face_at(&*tool, 1, 5.0));
    match ScxKernel.split_body_by_faces(&*body, &*tool, x, &[x, y]).unwrap() {
        Ok(parts) => check("two faces", &parts),
        Err(e) => assert!(matches!(&e, BackendError::Unsupported(why) if why.contains("stands apart")), "{e:?}"),
    }
    // Faces that pass by both blocks cut nothing, and are not said to cut one.
    let far = made(Primitive::Box { a: v(-10.0, 12.0, -5.0), b: v(10.0, 18.0, 15.0) });
    let (x, y) = (face_at(&*far, 0, 10.0), face_at(&*far, 1, 18.0));
    let none = ScxKernel.split_body_by_faces(&*body, &*far, x, &[x, y]).unwrap().unwrap_err();
    assert!(matches!(&none, BackendError::Invalid(why) if why.contains("do not cut the body through")), "{none:?}");
}

/// A plane beside the box, and one along its top, leave it whole, every face kept.
#[test]
fn a_tool_that_misses_leaves_the_body_whole() {
    for z in [33.0, 40.0] {
        let parts = split(&*made(BOX), &level(z)).unwrap();
        let [whole] = parts.as_slice() else { panic!("{} parts at {z}", parts.len()) };
        fills("whole", &**whole, [1.0, 2.0, 3.0], [11.0, 22.0, 33.0]);
        assert!(whole.history().unwrap().unwrap().faces.iter().all(|(_, prov)| prov.change == Change::Kept));
    }
}

/// A sketch line's plane is square to the sketch, or leans with the direction given, and the part
/// behind it is on the line's right.
#[test]
fn a_sketch_line_cuts_past_its_ends() {
    let body = made(Primitive::Box { a: Vec3::ZERO, b: v(20.0, 10.0, 10.0) });
    let line = |a: (f64, f64), b: (f64, f64)| vec![Seg2::Line { a: Vec2::new(a.0, a.1), b: Vec2::new(b.0, b.1) }];
    let cut = |curves: &[Vec<Seg2>], along: Option<Vec3>| split(&*body, &HeldSplitTool::Curves { plane: Plane::XY, curves, along, one_curve: &[] });
    let up = cut(&[line((5.0, 4.0), (5.0, 6.0))], None).unwrap();
    assert_eq!(up.len(), 2);
    fills("the right", &*up[0], [5.0, 0.0, 0.0], [20.0, 10.0, 10.0]);
    fills("the left", &*up[1], [0.0; 3], [5.0, 10.0, 10.0]);
    // One across for each one up: from x = 5 at the bottom to 15 at the top, whichever way along.
    for along in [v(1.0, 0.0, 1.0), v(-1.0, 0.0, -1.0)] {
        let leaning = cut(&[line((5.0, 4.0), (5.0, 6.0))], Some(along)).unwrap();
        near("the left of a leaning line", around(&*leaning[1])[1], [15.0, 10.0, 10.0]);
        near("the right of a leaning line", around(&*leaning[0])[0], [5.0, 0.0, 0.0]);
    }
    for (curves, along) in [
        (vec![line((5.0, 4.0), (5.0, 6.0))], Some(Vec3::X)),
        (vec![line((5.0, 4.0), (5.0, 4.0))], None),
        (vec![line((5.0, 4.0), (5.0, 6.0)), line((7.0, 4.0), (7.0, 6.0))], None),
    ] {
        assert!(matches!(cut(&curves, along), Err(BackendError::Invalid(_))), "{curves:?}");
    }
}

/// A face of a solid cuts by its plane run on, the part inside that solid's side of it first.
#[test]
fn a_face_of_a_solid_cuts_by_its_surface() {
    let tool = made(Primitive::Box { a: Vec3::ZERO, b: v(10.0, 10.0, 10.0) });
    let body = made(Primitive::Box { a: v(-5.0, 20.0, 0.0), b: v(15.0, 30.0, 10.0) });
    for (at, cut) in [(10.0, [[-5.0, 10.0], [10.0, 15.0]]), (0.0, [[0.0, 15.0], [-5.0, 0.0]])] {
        let parts = split(&*body, &HeldSplitTool::Face { body: &*tool, face: face_at(&*tool, 0, at) }).unwrap();
        assert_eq!(parts.len(), 2);
        for (part, [low, high]) in parts.iter().zip(cut) {
            fills("a part", &**part, [low, 20.0, 0.0], [high, 30.0, 10.0]);
        }
    }
}

/// Two sides of a box that meet at a corner cut the corner out of a block, where the faces picked
/// are the tool as they are; one of them alone ends inside it and is refused.
#[test]
fn picked_faces_cut_as_they_are() {
    let tool = made(Primitive::Box { a: Vec3::ZERO, b: v(10.0, 10.0, 10.0) });
    let body = made(Primitive::Box { a: v(5.0, 5.0, 2.0), b: v(15.0, 15.0, 8.0) });
    let (x, y) = (face_at(&*tool, 0, 10.0), face_at(&*tool, 1, 10.0));
    let parts = ScxKernel.split_body_by_faces(&*body, &*tool, x, &[x, y]).unwrap().unwrap();
    assert_eq!(parts.len(), 2);
    fills("the corner", &*parts[0], [5.0, 5.0, 2.0], [10.0, 10.0, 8.0]);
    assert_eq!((corners(&*parts[1]).len(), around(&*parts[1])), (12, [[5.0, 5.0, 2.0], [15.0, 15.0, 8.0]]));
    let alone = ScxKernel.split_body_by_faces(&*body, &*tool, x, &[x]).unwrap().unwrap_err();
    assert!(matches!(&alone, BackendError::Invalid(why) if why.contains("do not cut the body through")), "{alone:?}");

    // The same two faces as a surface body: whole, they cut as picked; by one face, its plane does.
    let only: BTreeSet<_> = [x, y].into_iter().collect();
    let gone: Vec<FaceId> = (0..).zip(&ours(&*tool).ids().faces).filter(|(place, _)| !only.contains(place)).map(|(_, f)| *f).collect();
    let sheet = ScxBody::hold(ours(&*tool).brep().without_faces(&gone, &Document::default()).unwrap());
    let x = face_at(&sheet, 0, 10.0);
    let parts = ScxKernel.split_body_by_sheet_where_it_cuts(&*body, &sheet, x).unwrap().unwrap().unwrap();
    fills("the corner by the sheet", &*parts[0], [5.0, 5.0, 2.0], [10.0, 10.0, 8.0]);
    let parts = split(&*body, &HeldSplitTool::Face { body: &sheet, face: x }).unwrap();
    fills("by the plane", &*parts[0], [5.0, 5.0, 2.0], [10.0, 15.0, 8.0]);
    let far = made(Primitive::Box { a: v(5.0, 5.0, 20.0), b: v(15.0, 15.0, 30.0) });
    assert!(ScxKernel.split_body_by_sheet_where_it_cuts(&*far, &sheet, x).unwrap().unwrap().is_none());
}

/// A block whose top corner a second one stands on by its own, with a post beside that a plane at
/// that height cuts: the touch is between two of the parts, and none of them touches itself. A plane
/// that only passes between two pieces cuts nothing.
#[test]
fn parts_that_only_touched_each_other_have_no_note() {
    let one = Primitive::Box { a: Vec3::ZERO, b: v(10.0, 10.0, 10.0) };
    let next = Primitive::Box { a: v(10.0, 10.0, 10.0), b: v(20.0, 20.0, 20.0) };
    let joined = combined(one, next, BoolOp::Union).unwrap().unwrap();
    assert_eq!(joined.notes().len(), 1);
    assert_eq!(split(&*joined, &level(10.0)).unwrap().len(), 1);
    let post = made(Primitive::Box { a: v(-10.0, 0.0, 0.0), b: v(0.0, 10.0, 20.0) });
    let beside = ScxKernel.boolean(&*joined, &*post, BoolOp::Union).unwrap().unwrap().unwrap();
    let parts = split(&*beside, &level(10.0)).unwrap();
    assert_eq!(parts.len(), 3);
    assert_eq!(around(&*parts[0]), [[-10.0, 0.0, 0.0], [10.0, 10.0, 10.0]]);
    let mut over: Vec<_> = parts[1..].iter().map(|p| around(&**p)).collect();
    over.sort_by(|a, b| a[0][0].total_cmp(&b[0][0]));
    assert_eq!(over, [[[-10.0, 0.0, 10.0], [0.0, 10.0, 20.0]], [[10.0; 3], [20.0; 3]]]);
    assert!(parts.iter().all(|p| p.notes().is_empty()));
}

#[test]
fn a_sheet_is_not_split_as_a_solid() {
    let sheet = read(&open_box()).unwrap().body;
    let e = split(&*sheet, &level(13.0)).unwrap_err();
    assert!(matches!(&e, BackendError::Failed(why) if why.contains("SolidCraft doesn't") && why.contains("sheet")), "{e}");
}
