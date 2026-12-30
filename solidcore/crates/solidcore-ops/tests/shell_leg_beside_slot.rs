//! Shelled blocks where a wall with a slot through it also has a leg or strip thinner than two
//! walls (tangency-labs/solidcraft#37404): that wall's inset crosses itself beside its hole, and
//! the hollow behind it is made as well. The rebuilt wall is held to its thickness, also where the
//! face opened beside it is nearer than that. Every volume is by hand: the bodies are boxes less
//! boxes, whose sharp inset is the box moved in by the wall, less each cut moved out by it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use solidcore_ops::boolean::boolean;
use solidcore_ops::sweep::{extrude, Curve, DraftCorner};
use solidcore_ops::{make_box, shell, Body, BooleanOp, CheckLevel};

/// A box: its lowest corner and its sizes.
type Block = ([f64; 3], [f64; 3]);

/// `block` with its axes reordered by `axes` and mirrored where `sign` is -1.
fn turned(block: Block, axes: [usize; 3], sign: [f64; 3]) -> Block {
    let (at, size) = block;
    let size_of = axes.map(|a| size[a]);
    let mut from = [0.0; 3];
    for i in 0..3 {
        let a = at[axes[i]];
        from[i] = if sign[i] < 0.0 { -a - size_of[i] } else { a };
    }
    (from, size_of)
}

/// The volume left of a 24 x 16 x 14 block less `cuts`, shelled by `wall` with the top open.
fn shelled(cuts: &[Block], wall: f64, axes: [usize; 3], sign: [f64; 3]) -> Result<f64, String> {
    let (at, size) = turned(([0.0; 3], [24.0, 16.0, 14.0]), axes, sign);
    let mut b = make_box(at, size).unwrap();
    for &cut in cuts {
        let (at, size) = turned(cut, axes, sign);
        let tool = make_box(at, size).unwrap();
        b = boolean(b, tool, BooleanOp::Subtract).unwrap().unwrap();
    }
    let order = b.to_record().unwrap().1;
    let top = turned(([12.0, 8.0, 14.0], [0.0; 3]), axes, sign).0;
    let open = b.face_at(&order, top, 1e-3).unwrap().expect("the top");
    shell(&b, &order, &[open], -wall).map_err(|e| e.to_string())?;
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{axes:?} {sign:?}: {}", report.text);
    Ok(b.volume(1e-10).unwrap())
}

/// A slot 8 x 12 x 2 on a floor at 8 from the front, and one 6 x 16 x 4 along the bottom that
/// leaves a leg 5 wide, shelled 2.7. The body is 5376 - 192 - 384 = 4800. The hollow is two:
/// 7.6 x 10.6 x 2.6 = 209.456 under the upper slot, and 5.6 x 10.6 x 7.3 + 13 x 10.6 x 1.3 =
/// 612.468 beside and over it, so 3978.076 is left. The upper one stayed solid (4590.544),
/// without a word. Turned and mirrored every way.
#[test]
fn a_block_with_a_slot_and_a_thin_leg_is_hollowed_beside_the_slot() {
    let cuts = [
        ([5.0, 0.0, 8.0], [8.0, 12.0, 2.0]),
        ([13.0, 0.0, 0.0], [6.0, 16.0, 4.0]),
    ];
    let mut failed = Vec::new();
    for axes in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        for bits in 0..8 {
            let sign = [1, 2, 4].map(|bit| if bits & bit == 0 { 1.0 } else { -1.0 });
            match shelled(&cuts, 2.7, axes, sign) {
                Ok(v) if (v - 3978.076).abs() < 1e-7 => {}
                got => failed.push(format!("{axes:?} {sign:?}: {got:?}")),
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Three slots that leave a strip 2 thick at the back of the block, shelled 1.3: 2109.892 is
/// left, where 5178.312 was, with the open hollow solid. By hand from the insets of the boxes
/// (21.4 x 13.4 x 12.7 less the three cuts grown by 1.3).
#[test]
fn a_block_with_three_slots_is_hollowed_through_its_open_top() {
    let cuts = [
        ([22.0, 2.0, 0.0], [2.0, 2.0, 9.0]),
        ([10.0, 13.0, 0.0], [2.0, 2.0, 10.0]),
        ([18.0, 0.0, 5.0], [2.0, 15.0, 3.0]),
    ];
    let same = ([0, 1, 2], [1.0; 3]);
    let got = shelled(&cuts, 1.3, same.0, same.1).unwrap();
    assert!((got - 2109.892).abs() < 1e-7, "{got}");
}

/// The four corners of the `size` rectangle about `mid`, turned `degrees`, counterclockwise.
#[allow(clippy::disallowed_methods)] // a test's part, not ops geometry
fn slot(mid: [f64; 2], size: [f64; 2], degrees: f64) -> [[f64; 2]; 4] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]].map(|[u, v]| {
        let (x, y) = (u * size[0], v * size[1]);
        [mid[0] + x * cos - y * sin, mid[1] + x * sin + y * cos]
    })
}

/// The prism of `corners`, counterclockwise, from `from` up to `to`.
fn prism(corners: [[f64; 2]; 4], [from, to]: [f64; 2]) -> Body {
    let sides: Vec<Curve> = (0..4)
        .map(|i| {
            let ([ax, ay], [bx, by]) = (corners[i], corners[(i + 1) % 4]);
            Curve::Line {
                start: [ax, ay, from],
                end: [bx, by, from],
            }
        })
        .collect();
    let up = [0.0, 0.0, 1.0];
    extrude(&sides, up, to - from, 0.0, DraftCorner::Curvature, true).unwrap()
}

/// Two blocks whose turned slots part the hollow, one piece of which does not close and is
/// dropped while another still opens the same face. They came out as sound solids with that
/// piece left solid and no word: 16750.876 where 12271.377 is right, and 8504.458 for 4001.159. The
/// right volumes are the block's less the hollow's, layer by layer from the outlines grown by the
/// wall. Refused is fine too; a body with any other volume is not.
#[test]
fn a_piece_of_the_hollow_lost_behind_far_corners_is_not_left_solid() {
    let through = [-1.0, 23.0];
    let first = [
        (slot([21.0, 7.0], [12.0, 9.0], 0.0), through),
        (slot([31.0, 10.0], [11.0, 3.0], 90.0), through),
        (slot([38.0, 11.0], [18.0, 5.0], 90.0), [12.5006, 23.0]),
        (slot([28.0, 14.0], [24.0, 6.0], -30.0), through),
    ];
    let second = [
        (slot([16.0, 14.0], [17.0, 2.0], 255.0), [11.5738, 23.0]),
        (slot([11.0, 17.0], [13.0, 2.0], -30.0), [11.5738, 23.0]),
        (slot([17.0, 8.0], [15.0, 6.0], 60.0), through),
        (slot([9.0, 16.0], [25.0, 3.0], 0.0), through),
    ];
    let blocks = [
        (
            [56.9914, 21.9373, 21.0925],
            first,
            [3.846, 18.902, 0.0],
            2.4218,
            12_271.4,
        ),
        (
            [30.0, 24.0, 20.0],
            second,
            [18.013, 2.449, 20.0],
            1.0,
            4_001.2,
        ),
    ];
    for (size, slots, open, wall, want) in blocks {
        let mut b = make_box([0.0; 3], size).unwrap();
        for (corners, height) in slots {
            let tool = prism(corners, height);
            b = boolean(b, tool, BooleanOp::Subtract).unwrap().unwrap();
        }
        let order = b.to_record().unwrap().1;
        let open = b
            .face_at(&order, open, 1e-3)
            .unwrap()
            .expect("the open face");
        if shell(&b, &order, &[open], -wall).is_ok() {
            let got = b.volume(1e-10).unwrap();
            assert!(
                (got - want).abs() < 1e-3 * want,
                "{size:?}: {got} not {want}"
            );
        }
    }
}

/// A lid, and a point on the inner side of its rim, which stands 0.8 behind the side of a window.
/// The lid is a plate 60 x 50 x 10, a rim 52 x 42 on it round a pocket
/// 38 x 34, 14 high, and a window 33.2 x 20 through the plate. `rib` puts a block 4.8 x 8 x 24 on
/// the plate, flush with the window's side and through the rim's: it parts the rim's side in two,
/// and only the further one is open. `slot` cuts 20 x 4 through the plate behind the window.
/// `size` scales it all, and `moved` turns and moves it.
fn lid(rib: bool, slot: bool, size: f64, moved: bool) -> (Body, [f64; 3]) {
    let block = |from: [f64; 3], to: [f64; 3]| {
        let lengths = [0, 1, 2].map(|i| (to[i] - from[i]) * size);
        make_box(from.map(|x| x * size), lengths).unwrap()
    };
    let mut b = block([0.0; 3], [60.0, 50.0, 10.0]);
    let mut change = |tool: Body, how: BooleanOp| {
        let old = std::mem::replace(&mut b, block([0.0; 3], [1.0; 3]));
        b = boolean(old, tool, how).unwrap().unwrap();
    };
    change(
        block([4.0, 4.0, 10.0], [56.0, 46.0, 24.0]),
        BooleanOp::Union,
    );
    let pocket = block([8.0, 8.0, 10.0], [46.0, 42.0, 24.0]);
    change(pocket, BooleanOp::Subtract);
    let window = block([12.0, 12.0, -5.0], [45.2, 32.0, 30.0]);
    change(window, BooleanOp::Subtract);
    if rib {
        change(
            block([45.2, 16.0, 10.0], [50.0, 24.0, 34.0]),
            BooleanOp::Union,
        );
    }
    if slot {
        let through = block([16.0, 35.0, -5.0], [36.0, 39.0, 30.0]);
        change(through, BooleanOp::Subtract);
    }
    let mut at = [46.0, 40.0, 20.0].map(|x| x * size);
    if moved {
        // the turn with a third of 2, 1, 2; -2, 2, 1; -1, -2, 2 as its columns, then a move
        let to = [500.0, -300.0, 150.0];
        let turn =
            [[2.0, 1.0, 2.0], [-2.0, 2.0, 1.0], [-1.0, -2.0, 2.0]].map(|c| c.map(|x| x / 3.0));
        at = [0, 1, 2].map(|i| to[i] + (0..3).map(|j| turn[j][i] * at[j]).sum::<f64>());
        b.transform(&[0, 1, 2, 3].map(|j| {
            [0, 1, 2, 3].map(|i| match (i, j) {
                (3, 3) => 1.0,
                (3, _) => 0.0,
                (_, 3) => to[i],
                _ => turn[j][i],
            })
        }))
        .unwrap();
    }
    (b, at)
}

/// The volume left of that lid shelled by `wall` through the rim's inner side, as at size 1.
fn lid_left(wall: f64, rib: bool, slot: bool, size: f64, moved: bool) -> Result<f64, String> {
    let (b, at) = lid(rib, slot, size, moved);
    let order = b.to_record().unwrap().1;
    let open = b.face_at(&order, at, 1e-3).unwrap().expect("the rim");
    shell(&b, &order, &[open], -wall * size).map_err(|e| e.to_string())?;
    let report = b.check(CheckLevel::All).unwrap();
    assert!(report.is_valid(), "{}", report.text);
    Ok(b.volume(1e-10).unwrap() / (size * size * size))
}

/// What is left of that lid by hand, for a wall `t` over 0.8. Less the lid itself, the hollow is
/// - the plate moved in by `t`, less the window and the slot moved out by it;
/// - 14 high, the rim moved in, from the pocket's side at 46 on;
/// - less the strip over the window's side: the hollow starts at 45.2 + `t`, up to the plate's top;
/// - with the rib, the rib moved in, over the rim's hollow, less the wall behind the rim's nearer
///   side (`t` thick, 8 + 2 `t` long), and less the window's side carried up behind the rib.
fn lid_by_hand(t: f64, rib: bool, slot: bool) -> f64 {
    let past = t - 0.8;
    let mut lid = 60.0 * 50.0 * 10.0 + (52.0 * 42.0 - 38.0 * 34.0) * 14.0 - 33.2 * 20.0 * 10.0;
    let thin = 10.0 - 2.0 * t;
    let mut hollow = (60.0 - 2.0 * t) * (50.0 - 2.0 * t) * thin
        - (33.2 + 2.0 * t) * (20.0 + 2.0 * t) * thin
        + ((52.0 - 2.0 * t) * (42.0 - 2.0 * t) - (38.0 + t) * (34.0 + 2.0 * t)) * 14.0
        - past * (20.0 + 2.0 * t) * t;
    if rib {
        lid += 0.8 * 8.0 * 14.0 + 4.8 * 8.0 * 10.0;
        hollow += (4.8 - 2.0 * t) * (8.0 - 2.0 * t) * 10.0
            - t * (8.0 + 2.0 * t) * 14.0
            - past * ((8.0 - t) * (14.0 - t) - (4.0 + 2.0 * t) * t);
    }
    if slot {
        lid -= 20.0 * 4.0 * 10.0;
        hollow -= (20.0 + 2.0 * t) * (4.0 + 2.0 * t) * thin;
    }
    lid - hollow
}

/// A lid whose rim is opened beside a window (tangency-labs/solidcraft#41714). From the rim's side
/// to the window's it is 0.8, less than the wall. With the rib and the slot it was refused. Without
/// one of them it came out with the wall over that ledge as thin as the ledge: 11427.2 for 11431.6
/// at a wall of 1.
#[test]
fn a_lid_opened_beside_a_window_keeps_its_wall_over_the_ledge_between_them() {
    let mut failed = Vec::new();
    for wall in [0.9, 1.0, 1.4] {
        for (rib, slot) in [(false, false), (true, false), (false, true), (true, true)] {
            let want = lid_by_hand(wall, rib, slot);
            for (size, moved) in [(1.0, false), (1.0, true), (20.0, false), (0.1, true)] {
                match lid_left(wall, rib, slot, size, moved) {
                    Ok(got) if (got - want).abs() < 1e-6 * want => {}
                    got => failed.push(format!(
                        "wall {wall} rib {rib} slot {slot} size {size} moved {moved}: {got:?} not {want}"
                    )),
                }
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The hollow's end over that ledge is new, and carries what the ledge does: the lid's faces, edges
/// and corners are each marked with an attribute, and the shell's faces beside the opening, the line
/// they meet in and its ends carry the marks of the pocket's floor, of the window's side, of their
/// edge and of its corners.
#[test]
fn the_hollows_end_over_the_ledge_carries_the_ledges_attributes() {
    use solidcore::geom::attribute::{ids, Attribute, Behavior};
    use solidcore::topology::{edge, vertex, Brep, EdgeId};
    use solidcore::EntityRef;
    const MARK: u64 = ids::USER_1 + 41;
    let marks = |b: &Brep, e: EntityRef| -> Vec<i64> {
        let of = b.entity_attributes(e).into_iter().map(|(_, a)| a);
        of.filter(|a| a.attribute_id() == MARK)
            .filter_map(Attribute::long_value)
            .collect()
    };
    // the marks of the edge between two points, and of its ends in that order
    let along = |b: &Brep, from: [f64; 3], to: [f64; 3]| {
        let ends = |e: EdgeId| {
            let ends = [edge::start_vertex(b, e), edge::end_vertex(b, e)];
            ends.map(|v| v.unwrap().unwrap())
        };
        let near = |v, p: [f64; 3]| {
            let at = vertex::point(b, v).unwrap();
            let gaps = [at.x - p[0], at.y - p[1], at.z - p[2]];
            gaps.iter().all(|gap| gap.abs() < 1e-6)
        };
        let mut found = Vec::new();
        for &e in b.edge_list() {
            let [a, z] = ends(e);
            for [a, z] in [[a, z], [z, a]] {
                if near(a, from) && near(z, to) {
                    let of = [
                        EntityRef::Edge(e),
                        EntityRef::Vertex(a),
                        EntityRef::Vertex(z),
                    ];
                    found.push(of.map(|e| marks(b, e)));
                }
            }
        }
        assert_eq!(found.len(), 1, "one edge from {from:?} to {to:?}");
        found.remove(0)
    };
    for (rib, slot) in [(false, false), (false, true)] {
        let (b, at) = lid(rib, slot, 1.0, false);
        let order = b.to_record().unwrap().1;
        let on = |b: &Body, order: &solidcore_ops::Order, p| {
            let f = b.face_at(order, p, 1e-6).unwrap().expect("a face there");
            order.faces[f]
        };
        let (floor, side) = (
            on(&b, &order, [10.0, 10.0, 10.0]),
            on(&b, &order, [45.2, 22.0, 5.0]),
        );
        let (floor, side, line) = {
            let mut g = b.lock();
            let faces = order.faces.iter().map(|&f| EntityRef::Face(f));
            let edges = order.edges.iter().map(|&e| EntityRef::Edge(e));
            let corners: Vec<_> = g.vertices().ids().map(EntityRef::Vertex).collect();
            for (mark, e) in (0..).zip(faces.chain(edges).chain(corners)) {
                g.add_attribute(e, Attribute::long(MARK, mark, Behavior::Copy))
                    .unwrap();
            }
            (
                marks(&g, EntityRef::Face(floor)),
                marks(&g, EntityRef::Face(side)),
                along(&g, [45.2, 12.0, 10.0], [45.2, 32.0, 10.0]),
            )
        };
        let open = b.face_at(&order, at, 1e-3).unwrap().expect("the rim");
        shell(&b, &order, &[open], -1.0).unwrap();
        let order = b.to_record().unwrap().1;
        let (end, inset) = (
            on(&b, &order, [46.1, 22.0, 10.0]),
            on(&b, &order, [46.2, 22.0, 9.5]),
        );
        let g = b.lock();
        assert_eq!(marks(&g, EntityRef::Face(end)), floor, "slot {slot}");
        assert_eq!(marks(&g, EntityRef::Face(inset)), side, "slot {slot}");
        let got = along(&g, [46.2, 11.0, 10.0], [46.2, 33.0, 10.0]);
        assert_eq!(got, line, "slot {slot}");
    }
}
