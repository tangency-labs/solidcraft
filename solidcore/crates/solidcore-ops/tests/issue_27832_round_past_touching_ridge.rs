//! tangency-labs/solidcraft#27832: a round along a wall's top edge, through the point where a
//! ridge joined in front of the wall just reaches the top face. The wall is left in two plane
//! faces that only touch at that point (it has no height there), and five edges meet at it,
//! two of them rounded: a vertex no corner kind builds, at any radius. The rounds either side
//! of the point are built in turns, each ending there on the ridge's face on its side, carried
//! on behind the wall.
#![allow(clippy::disallowed_methods)] // closed-form oracle, not ops geometry
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)] // test

mod common;

use std::f64::consts::FRAC_PI_4;

use solidcore::curve::curve::Curve;
use solidcore::primitive::api_curves::create_line_segment;
use solidcore::sweep::api_brep::create_taper_extrude;
use solidcore::Vec3;

use common::*;
use solidcore_ops::blend::{blend, Blend, Corners};
use solidcore_ops::boolean::boolean;
use solidcore_ops::{
    largest_that_fits, make_box, with_estimated_sizes, Body, BooleanOp, CheckLevel, Error,
    FitRefusal, RoomReason, FIT_CANDIDATES,
};

/// The prism of the polygon `pts` (in xy, counter-clockwise) from z = 0 to `h`.
fn prism(pts: &[(f64, f64)], h: f64) -> Body {
    let pts = pts.to_vec();
    built(move |k| {
        let mut curves = Vec::new();
        for (a, c) in pts.iter().zip(pts.iter().cycle().skip(1)) {
            curves.push(Curve::from(create_line_segment(
                Vec3::new(a.0, a.1, 0.0),
                Vec3::new(c.0, c.1, 0.0),
            )?));
        }
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        create_taper_extrude(k, &refs, h, 0.0, 3, false)
    })
}

/// The ridge's slopes either side of its top: it rises 2 per unit of x up to x = 25, and
/// falls 0.3 per unit past it.
const RISE: f64 = 2.0;
const FALL: f64 = 0.3;

/// A block 60 x 20 x 30 behind the plane z = 15 (its top y = 20, its front wall z = 15),
/// joined with a ridged prism in front of the wall (z 0 to 15): the ridge along z at x = 25,
/// its top at y = 20 + `dy`, its faces rising [`RISE`] per unit and falling [`FALL`] per unit
/// to x = 50, the prism's foot at y = `foot` + `dy`. With `dy` = 0 the ridge lies in the plane
/// of the block's top: the wall left and right of x = 25 only touches at (25, 20, 15). With
/// the foot 2 up the wall is one face, whose outline touches itself there; with the foot on
/// the block's bottom (0) the prism cuts the wall in two faces.
fn part_on(dy: f64, foot: f64) -> Body {
    let block = make_box([0.0, 0.0, 15.0], [60.0, 20.0, 30.0]).unwrap();
    let ridge = prism(
        &[
            (25.0 - (20.0 - foot) / RISE, foot + dy),
            (50.0, foot + dy),
            (50.0, 12.5 + dy),
            (25.0, 20.0 + dy),
        ],
        15.0,
    );
    boolean(block, ridge, BooleanOp::Union).unwrap().unwrap()
}

/// [`part_on`] with the prism's foot 2 above the block's bottom: the wall is one face.
fn part(dy: f64) -> Body {
    part_on(dy, 2.0)
}

/// The faces of `b` on the wall's plane z = 15, facing -z, that hold the vertex at the
/// ridge's top.
fn wall_faces_at_the_ridge(b: &Body) -> usize {
    let (k, brep) = kernel_copy(b);
    let v = *brep
        .vertex_list()
        .get(vertex_at(b, [25.0, 20.0, 15.0]))
        .unwrap();
    let mut walls = Vec::new();
    for e in solidcore::topology::vertex::edges(&brep, v, None).unwrap() {
        for f in solidcore::topology::edge::faces(&brep, e, None).unwrap() {
            let (_, n) = solidcore::blend::fillet_overflow::outward_plane(&k, &brep, f).unwrap();
            if n.z < -0.5 && !walls.contains(&f) {
                walls.push(f);
            }
        }
    }
    walls.len()
}

/// Points on the wall's top edge left and right of the ridge's top.
const LEFT: [f64; 3] = [10.0, 20.0, 15.0];
const RIGHT: [f64; 3] = [40.0, 20.0, 15.0];

/// What a round of `r` along the whole top edge (60 long, between the top and the wall, at
/// right angles) takes off with the ridge's top in the plane of the block's top: the round's
/// section (1 - pi/4) r^2 along the edge, less what the ridge's two faces, carried on behind
/// the wall, keep. In the section square to the edge, with h the depth below the top and d
/// the depth behind the wall, the round takes the square 0..r by 0..r less the quarter disc
/// about (r, r); a ridge face falling m per unit along the edge keeps, at depth h, the length
/// h / m of it. So it keeps (1 / m) times the section's first moment in h,
/// r^3 / 2 - (pi r^3 / 4 - r^3 / 3) = r^3 (5/6 - pi/4), for each of the two slopes.
fn removed(r: f64) -> f64 {
    (1.0 - FRAC_PI_4) * r * r * 60.0
        - r * r * r * (5.0 / 6.0 - FRAC_PI_4) * (1.0 / RISE + 1.0 / FALL)
}

/// The part has the vertex the issue names: five edges at the ridge's top, the wall's top
/// edge in two pieces there.
#[test]
fn the_wall_has_no_height_where_the_ridge_reaches_the_top() {
    all_fixes();
    let b = part(0.0);
    let (_, brep) = kernel_copy(&b);
    let v = vertex_at(&b, [25.0, 20.0, 15.0]);
    let v = *brep.vertex_list().get(v).unwrap();
    let edges = solidcore::topology::vertex::edges(&brep, v, None).unwrap();
    assert_eq!(edges.len(), 5);
    assert_ne!(edge_at(&b, LEFT), edge_at(&b, RIGHT));
    assert_eq!(brep.face_list().len(), 11);
    assert_eq!(wall_faces_at_the_ridge(&b), 1);
    assert_eq!(wall_faces_at_the_ridge(&part_on(0.0, 0.0)), 2);
}

/// The round through that vertex builds, at a radius the wall has room for elsewhere (0.5)
/// and at the issue's (2), with the wall in one face or in two: one solid the check accepts,
/// two faces more (the two rounds; the ridge's faces are carried on in place), less the closed
/// form's volume. The faces reported made are each turn's round and the ridge face it ends
/// on, as each side's round alone reports them.
#[test]
fn a_round_through_the_point_where_its_wall_has_no_height_builds() {
    all_fixes();
    for foot in [2.0, 0.0] {
        for r in [0.5, 2.0] {
            let at = format!("foot {foot} r {r}");
            let b = part_on(0.0, foot);
            let before = b.volume(1e-12).unwrap();
            let faces = kernel_copy(&b).1.face_list().len();
            let edges = [edge_at(&b, LEFT), edge_at(&b, RIGHT)];
            let made = blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled)
                .unwrap_or_else(|e| panic!("{at}: {e:?}"));
            assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{at}");
            assert_eq!(b.solid_count().unwrap(), 1, "{at}");
            let (k, after) = kernel_copy(&b);
            assert_eq!(after.face_list().len(), faces + 2, "{at}");
            assert_eq!(made.dropped, [false, false], "{at}");
            let flat = made
                .made
                .iter()
                .filter(|&&i| {
                    let f = *after.face_list().get(i).unwrap();
                    let s = solidcore::topology::face::p2::surface(&after, f)
                        .unwrap()
                        .unwrap();
                    solidcore::blend::fillet_overflow::plane_of(&k, s)
                        .unwrap()
                        .is_some()
                })
                .count();
            assert_eq!((made.made.len(), flat), (4, 2), "{at}");
            let v = b.volume(1e-12).unwrap();
            assert!(
                rel(v, before - removed(r)) < 1e-9,
                "{at}: removed {} for {}",
                before - v,
                removed(r)
            );
        }
    }
}

/// A round through that vertex too large for the wall elsewhere (it is 7.5 high over the
/// ridge's foot at x = 50) is refused as too large, as that side's round alone is, not as a
/// corner that cannot be built: the size named is one the round through the vertex builds
/// at. One too large for the block's top (15 deep) on both sides is refused as each side is,
/// with no size.
#[test]
fn a_round_too_large_through_that_point_is_refused_as_too_large() {
    all_fixes();
    let round = |r: f64| {
        let b = part(0.0);
        let edges = [edge_at(&b, LEFT), edge_at(&b, RIGHT)];
        blend(&b, Blend::Round, &edges, &[r], &[], Corners::Filled).map(|_| b)
    };
    let refused = round(10.0).map(|_| ()).unwrap_err();
    let Error::TooLarge {
        size,
        builds: true,
        why: Some(RoomReason::RunsIntoMaterial),
        ..
    } = refused
    else {
        panic!("{refused:?}")
    };
    assert!((size - 7.49).abs() < 1e-9, "{size}");
    let built = round(size).unwrap();
    assert!(built.check(CheckLevel::All).unwrap().is_valid(), "{size}");
    let refused = round(25.0).map(|_| ()).unwrap_err();
    assert!(matches!(refused, Error::NoRoom), "{refused:?}");
}

/// Each side's round alone already ends at the vertex on the ridge's face (the End of one
/// edge): the two turns are those, and together they take off what the sides take off apart.
#[test]
fn the_rounds_in_turns_are_the_rounds_of_each_side() {
    all_fixes();
    let r = 2.0;
    let mut apart = 0.0;
    for pick in [LEFT, RIGHT] {
        let b = part(0.0);
        let before = b.volume(1e-12).unwrap();
        let e = edge_at(&b, pick);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).unwrap();
        assert!(b.check(CheckLevel::All).unwrap().is_valid(), "{pick:?}");
        apart += before - b.volume(1e-12).unwrap();
    }
    assert!(
        (apart - removed(r)).abs() < 1e-6,
        "{apart} for {}",
        removed(r)
    );
}

/// Away from that case nothing changes: with the ridge's top 1 below the block's top the
/// wall is one face 1 high at its lowest, the edge is one edge, and a round of 2 is refused
/// as too large, as before; with the top 1 above, the ridge breaks the edge in two, and both
/// pieces round as before.
#[test]
fn a_ridge_below_or_above_the_top_is_rounded_or_refused_as_before() {
    all_fixes();
    let below = part(-1.0);
    let e = edge_at(&below, LEFT);
    assert_eq!(e, edge_at(&below, RIGHT));
    let refused = blend(&below, Blend::Round, &[e], &[2.0], &[], Corners::Filled).unwrap_err();
    assert!(
        matches!(
            refused,
            Error::TooLarge {
                why: Some(RoomReason::RunsIntoMaterial),
                ..
            }
        ),
        "{refused:?}"
    );
    let above = part(1.0);
    let edges = [edge_at(&above, LEFT), edge_at(&above, RIGHT)];
    blend(&above, Blend::Round, &edges, &[2.0], &[], Corners::Filled).unwrap();
    assert!(above.check(CheckLevel::All).unwrap().is_valid());
}

/// The issue's second part: with the ridge's top a little below the block's top, a round too
/// large for the wall was refused naming one size (the kernel's estimate: the bound, the
/// wall's least height, less its fit margin of 0.01), and a search for the largest size that
/// builds, as a fillet's reduce-to-fit runs it, then built a larger one (it steps by 0.001 for
/// a round asked at 2, and climbs past the estimate). The refusal names the size that search
/// builds: the search's own size next under the bound.
#[test]
fn a_refused_round_names_the_size_a_search_for_the_largest_builds() {
    all_fixes();
    // the wall is 1.0043 high under the ridge's top: the round's rail on it reaches the ridge
    // at that radius
    let low = 1.0043;
    let round = |r: f64| {
        let b = part(-low);
        let e = edge_at(&b, LEFT);
        blend(&b, Blend::Round, &[e], &[r], &[], Corners::Filled).map(|_| ())
    };
    let refused = round(2.0).unwrap_err();
    let Error::TooLarge {
        size,
        builds: true,
        below: Some(bound),
        why: Some(RoomReason::RunsIntoMaterial),
        ..
    } = refused
    else {
        panic!("{refused:?}")
    };
    assert!((bound - low).abs() < 1e-6, "{bound}");
    assert!((size - 1.004).abs() < 1e-12, "{size}");
    round(size).unwrap();
    round(size + 0.001).unwrap_err();
    // the kernel's estimate alone, as a search reads it: the bound less the margin
    let estimated = with_estimated_sizes(|| round(2.0)).unwrap_err();
    let Error::TooLarge {
        size: estimate,
        builds: false,
        ..
    } = estimated
    else {
        panic!("{estimated:?}")
    };
    assert!((estimate - (bound - 0.01)).abs() < 1e-9, "{estimate}");
    let search = largest_that_fits(
        2.0,
        Some(estimate),
        FIT_CANDIDATES,
        |r| with_estimated_sizes(|| round(r)),
        |e| match e {
            Error::TooLarge { size, .. } => FitRefusal::TooLarge {
                named: (*size > 0.0).then_some(*size),
            },
            _ => FitRefusal::Failed,
        },
    )
    .unwrap();
    let found = search.found.map(|(found, ())| found);
    assert_eq!(found, Some(size), "after {} blends", search.tried);
}
