//! Welds follow their parts (T216): every weld type built on its parts, then built again on the
//! same parts turned 37° about (1, 2, 3) and moved by (10, -20, 5), with the picks moved the same
//! way, is the first weld moved: as many bodies, each of the same volume, and the first weld's
//! bodies moved lie where the second's do (tight boxes within 1e-6 mm). Groove, spot, resistance
//! seam, projection, fusion seam and stake welds; floating welds have their own in
//! `weld_float_tests.rs`.

use solidcore_record::Vec3;
use solidcraft_kernel::{Body, Contour, FillOptions, affine, box_solid, transform};

use crate::weld_fusion::{FusionShape, FusionWeld, fusion_seam_site, fusion_weld};
use crate::weld_groove::{GroovePick, groove_weld};
use crate::weld_projection::{Projection, ProjectionShape, ProjectionWeld, projection_site, projection_weld};
use crate::weld_seam::{SeamLook, SeamPiece, SeamWeld, Turn, seam_site, seam_weld};
use crate::weld_spot::{SpotLook, SpotSide, SpotWeld, spot_site, spot_weld};
use crate::weld_stake::{StakeTolerances, StakeWeld, stake_site, stake_weld};

const AXIS: [f64; 3] = [1.0, 2.0, 3.0];
const SHIFT: [f64; 3] = [10.0, -20.0, 5.0];
const UP: [f64; 3] = [0.0, 0.0, 1.0];

fn angle() -> f64 {
    37f64.to_radians()
}

/// `v` turned about the line through the origin along [`AXIS`].
fn turned(v: [f64; 3]) -> [f64; 3] {
    affine::apply_point(&affine::rotation([0.0; 3], AXIS, angle()).unwrap(), v)
}

/// `p` turned, then moved by [`SHIFT`].
fn moved(p: [f64; 3]) -> [f64; 3] {
    let t = turned(p);
    [t[0] + SHIFT[0], t[1] + SHIFT[1], t[2] + SHIFT[2]]
}

/// `b` turned and moved as [`moved`] moves a point.
fn moved_body(b: &Body) -> Body {
    transform(b, SHIFT.into(), Vec3::ZERO, AXIS.into(), angle()).unwrap()
}

fn block(lo: [f64; 3], hi: [f64; 3]) -> Body {
    box_solid(Vec3::from(lo), Vec3::from(hi)).unwrap()
}

/// A 40 × 40 sheet from `z` up `t`, centred on the z axis.
fn sheet(z: f64, t: f64) -> Body {
    block([-20.0, -20.0, z], [20.0, 20.0, z + t])
}

/// The record face of `b` that is a plane square to `n` through `p`.
fn face_at(b: &Body, n: [f64; 3], p: [f64; 3]) -> usize {
    (0..b.face_count())
        .find(|&f| b.face_square_level(f, n.into(), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9))
        .unwrap_or_else(|| panic!("no face square to {n:?} through {p:?}"))
}

/// The lower (1.5) and upper (1.0) sheet, here or moved.
fn sheets(there: bool) -> [Body; 2] {
    let [lower, upper] = [sheet(0.0, 1.5), sheet(1.5, 1.0)];
    if there { [moved_body(&lower), moved_body(&upper)] } else { [lower, upper] }
}

/// A point here, or moved.
fn at(p: [f64; 3], there: bool) -> [f64; 3] {
    if there { moved(p) } else { p }
}

/// A direction here, or turned.
fn dir(v: [f64; 3], there: bool) -> [f64; 3] {
    if there { turned(v) } else { v }
}

/// The weld built here, moved, against the weld built there.
fn same_moved(here: &[Body], there: &[Body], what: &str) {
    assert_eq!(here.len(), there.len(), "{what}: body count");
    assert!(!here.is_empty(), "{what}: no body");
    for (i, (h, t)) in here.iter().zip(there).enumerate() {
        let (vh, vt) = (h.volume_at(1e-9).unwrap(), t.volume_at(1e-9).unwrap());
        assert!((vh - vt).abs() <= 1e-6 * vh.abs(), "{what} body {i}: volume {vh} here, {vt} there");
        let (a, b) = (moved_body(h).exact_bounds().unwrap(), t.exact_bounds().unwrap());
        for (p, q) in [(a.min, b.min), (a.max, b.max)] {
            assert!((p.x - q.x).abs() < 1e-6 && (p.y - q.y).abs() < 1e-6 && (p.z - q.z).abs() < 1e-6, "{what} body {i}: {a:?} against {b:?}");
        }
    }
}

#[test]
fn a_spot_follows_its_sheets() {
    let build = |there: bool| -> Vec<Body> {
        let [lower, upper] = sheets(there);
        let p = at([2.0, 3.0, 2.5], there);
        let s = spot_site(&[&lower, &upper], 1, face_at(&upper, dir(UP, there), p), p, 5.0).unwrap();
        let weld = SpotWeld {
            at: s.at,
            normal: s.normal,
            thicknesses: s.sheets.iter().map(|x| x.thickness).collect(),
            diameter: 5.0,
            style: SpotLook::MarksThinPin.style(),
        };
        spot_weld(&weld).unwrap().into_iter().map(|p| p.body).collect()
    };
    same_moved(&build(false), &build(true), "spot");
}

/// A line and a quarter arc drawn on the upper sheet's top.
fn seam_path(there: bool) -> ([f64; 3], Vec<SeamPiece>) {
    let start = at([-10.0, 0.0, 2.5], there);
    let path = vec![
        SeamPiece::Line { to: at([0.0, 0.0, 2.5], there) },
        SeamPiece::Arc { center: at([0.0, 5.0, 2.5], there), to: at([5.0, 5.0, 2.5], there), turn: Turn::Left },
    ];
    (start, path)
}

#[test]
fn a_resistance_seam_follows_its_sheets() {
    let build = |there: bool| -> Vec<Body> {
        let [lower, upper] = sheets(there);
        let (start, path) = seam_path(there);
        let s = seam_site(&[&lower, &upper], 1, face_at(&upper, dir(UP, there), start), start, &path, 5.0).unwrap();
        let weld = SeamWeld {
            start: s.start,
            path: s.path,
            normal: s.normal,
            thicknesses: s.sheets.iter().map(|x| x.thickness).collect(),
            width: 5.0,
            look: SeamLook::Band,
            room: s.room,
        };
        seam_weld(&weld).unwrap().pieces.into_iter().map(|p| p.body).collect()
    };
    same_moved(&build(false), &build(true), "seam");
}

#[test]
fn projections_follow_their_sheets() {
    let build = |there: bool| -> Vec<Body> {
        let [lower, upper] = sheets(there);
        let picked = [
            Projection { at: at([-10.0, 0.0, 2.5], there), shape: ProjectionShape::Round { d1: 4.0 } },
            Projection {
                at: at([10.0, 0.0, 2.5], there),
                shape: ProjectionShape::Elongated { b1: 4.0, l1: 10.0, along: dir([1.0, 0.0, 0.0], there) },
            },
            Projection { at: at([0.0, 10.0, 2.5], there), shape: ProjectionShape::Ring { d1: 4.0, di: 2.0 } },
        ];
        let s = projection_site(&[&lower, &upper], 1, face_at(&upper, dir(UP, there), picked[0].at), &picked).unwrap();
        let weld = ProjectionWeld {
            projections: s.projections,
            normal: s.normal,
            thicknesses: s.sheets.iter().map(|x| x.thickness).collect(),
            dimple: Some(SpotSide::Lower),
        };
        projection_weld(&weld).unwrap().into_iter().flatten().map(|p| p.body).collect()
    };
    same_moved(&build(false), &build(true), "projection");
}

#[test]
fn a_fusion_seam_follows_its_sheets() {
    let build = |there: bool| -> Vec<Body> {
        let [lower, upper] = sheets(there);
        let (start, path) = seam_path(there);
        let s = fusion_seam_site(&[&lower, &upper], 1, face_at(&upper, dir(UP, there), start), start, &path, 3.0).unwrap();
        let weld = FusionWeld {
            start: s.start,
            path: s.path,
            normal: s.normal,
            thicknesses: s.sheets.iter().map(|x| x.thickness).collect(),
            width: 3.0,
            shape: FusionShape::Tapered,
            depth: 0.5,
        };
        fusion_weld(&weld).unwrap().pieces.into_iter().map(|p| p.body).collect()
    };
    same_moved(&build(false), &build(true), "fusion seam");
}

#[test]
fn a_stake_weld_follows_its_skin_and_web() {
    let build = |there: bool| -> Vec<Body> {
        let (skin, web) = (sheet(0.0, 1.0), block([-0.6, -15.0, -10.0], [0.6, 15.0, 0.0]));
        let (skin, web) = if there { (moved_body(&skin), moved_body(&web)) } else { (skin, web) };
        let start = at([0.0, -10.0, 1.0], there);
        let path = [SeamPiece::Line { to: at([0.0, 10.0, 1.0], there) }];
        let s = stake_site(&skin, face_at(&skin, dir(UP, there), start), &web, start, &path, 2.4, StakeTolerances::DEFAULT).unwrap();
        let weld = StakeWeld { start: s.start, path: s.path, normal: s.normal, skin: s.skin, depth: s.skin, width: 2.4, shape: FusionShape::Tapered };
        stake_weld(&weld, &skin, &web).unwrap().pieces.into_iter().map(|p| p.body).collect()
    };
    same_moved(&build(false), &build(true), "stake");
}

#[test]
fn a_groove_weld_follows_its_plates() {
    // an I groove: two 8 mm plates 1 apart, 120 long along z, their tops at y = 0
    let build = |there: bool| -> Vec<Body> {
        let (left, right) = (block([-40.0, -8.0, 0.0], [-0.5, 0.0, 120.0]), block([0.5, -8.0, 0.0], [40.0, 0.0, 120.0]));
        let (left, right) = if there { (moved_body(&left), moved_body(&right)) } else { (left, right) };
        let (x, y) = (dir([1.0, 0.0, 0.0], there), dir([0.0, 1.0, 0.0], there));
        let left_wall = [face_at(&left, x, at([-0.5, -4.0, 60.0], there))];
        let right_wall = [face_at(&right, x, at([0.5, -4.0, 60.0], there))];
        let l = GroovePick { part: &left, faces: &left_wall, outer: face_at(&left, y, at([-20.0, 0.0, 60.0], there)) };
        let r = GroovePick { part: &right, faces: &right_wall, outer: face_at(&right, y, at([20.0, 0.0, 60.0], there)) };
        let flat = FillOptions { face: Contour::Flat, second_face: None, depth: None };
        vec![groove_weld([&l, &r], &flat).unwrap().body]
    };
    same_moved(&build(false), &build(true), "groove");
}
