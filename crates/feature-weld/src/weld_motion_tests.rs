//! Welds follow their parts (T216): every weld type built on its parts, then built again on the
//! same parts turned 37° about (1, 2, 3) and moved by (10, -20, 5), with the picks moved the same
//! way, is the first weld moved: as many bodies, each of the same volume, and the first weld's
//! bodies moved lie where the second's do (tight boxes within 1e-6 mm). Groove (straight, on a
//! backing strip, revolved), spot, resistance seam, projection, fusion seam, stake, plug, slot,
//! fillet, tack, edge and stud welds and a groove's passes, each between separate parts; the bent
//! groove's is in `weld_groove_bent_tests.rs`, floating welds have their own in
//! `weld_float_tests.rs`. The newer ones read the moved parts back from their records, as a saved
//! document holds them.

use std::f64::consts::TAU;

use cad_values::Vec3;
use solidcraft_kernel::profiles::{self, ProfileCurve as Curve};
use solidcraft_kernel::{Body, BoolOp, Contour, FillOptions, affine, box_solid, transform};

use crate::weld::WeldSettings;
use crate::weld_edge::{EdgePlate, edge_weld_on};
use crate::weld_fillet::{FilletFace, FilletPick, FilletSize, FilletWeld, fillet_weld};
use crate::weld_fusion::{FusionShape, FusionWeld, fusion_seam_site, fusion_weld};
use crate::weld_groove::{Backing, GroovePick, groove_weld, groove_weld_on_backing};
use crate::weld_groove_revolved::revolved_groove_weld;
use crate::weld_passes::weld_passes;
use crate::weld_plug::{PlugFace, PlugStyle, plug_weld};
use crate::weld_projection::{Projection, ProjectionShape, ProjectionWeld, projection_site, projection_weld};
use crate::weld_seam::{SeamLook, SeamPiece, SeamShows, SeamWeld, Turn, seam_site, seam_weld};
use crate::weld_spot::{SpotLook, SpotSide, SpotWeld, spot_site, spot_weld};
use crate::weld_stake::{StakeTolerances, StakeWeld, stake_site, stake_weld};
use crate::weld_stud::{StudProcess, stud_site_from_side};
use crate::weld_tack::{TackJoint, TackPlacement, tack_weld};
use crate::weld_tolerance::Level;

const AXIS: [f64; 3] = [1.0, 2.0, 3.0];
const SHIFT: [f64; 3] = [10.0, -20.0, 5.0];
pub(crate) const UP: [f64; 3] = [0.0, 0.0, 1.0];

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

pub(crate) fn block(lo: [f64; 3], hi: [f64; 3]) -> Body {
    box_solid(Vec3::from(lo), Vec3::from(hi)).unwrap()
}

/// A 40 × 40 sheet from `z` up `t`, centred on the z axis.
pub(crate) fn sheet(z: f64, t: f64) -> Body {
    block([-20.0, -20.0, z], [20.0, 20.0, z + t])
}

/// The record face of `b` that is a plane square to `n` through `p`: of several level with each other (the tops
/// of three tabs of one sheet) the one nearest `p`, the first where they are as near.
pub(crate) fn face_at(b: &Body, n: [f64; 3], p: [f64; 3]) -> usize {
    let level = |f: &usize| b.face_square_level(*f, n.into(), p.into()).unwrap().is_some_and(|l| l.level.abs() < 1e-9);
    let off = |f: &usize| b.closest_to_point(&[*f], &[], p).unwrap().map_or(f64::INFINITY, |c| c.distance);
    (0..b.face_count()).filter(level).min_by(|f, g| off(f).total_cmp(&off(g))).unwrap_or_else(|| panic!("no face square to {n:?} through {p:?}"))
}

/// Runs the cases of a table one after another and fails at its end with all that came out wrong, so that one does
/// not hide the next.
#[derive(Default)]
pub(crate) struct Cases {
    run: usize,
    wrong: Vec<String>,
}

impl Cases {
    pub(crate) fn case(&mut self, what: &str, check: impl FnOnce()) {
        self.run += 1;
        if let Err(why) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(check)) {
            let text = why.downcast_ref::<String>().cloned().or_else(|| why.downcast_ref::<&str>().map(|s| (*s).to_owned()));
            self.wrong.push(format!("{what}: {}", text.unwrap_or_default()));
        }
    }

    pub(crate) fn done(self) {
        assert!(self.wrong.is_empty(), "{} of {} cases came out wrong:\n{}", self.wrong.len(), self.run, self.wrong.join("\n"));
    }
}

/// The lower (1.5) and upper (1.0) sheet, here or moved.
pub(crate) fn sheets(there: bool) -> [Body; 2] {
    let [lower, upper] = [sheet(0.0, 1.5), sheet(1.5, 1.0)];
    if there { [moved_body(&lower), moved_body(&upper)] } else { [lower, upper] }
}

/// A point here, or moved.
pub(crate) fn at(p: [f64; 3], there: bool) -> [f64; 3] {
    if there { moved(p) } else { p }
}

/// A direction here, or turned.
pub(crate) fn dir(v: [f64; 3], there: bool) -> [f64; 3] {
    if there { turned(v) } else { v }
}

/// The weld built here, moved, against the weld built there.
pub(crate) fn same_moved(here: &[Body], there: &[Body], what: &str) {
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

/// [`same_moved`] to a relative volume `volume` and a box `mm`: for a bead whose section face is
/// fitted (a curved joint), whose fit on parts turned is not the same surface to the last digits.
pub(crate) fn same_moved_within(here: &[Body], there: &[Body], what: &str, volume: f64, mm: f64) {
    assert_eq!(here.len(), there.len(), "{what}: body count");
    assert!(!here.is_empty(), "{what}: no body");
    for (i, (h, t)) in here.iter().zip(there).enumerate() {
        let (vh, vt) = (h.volume_at(1e-9).unwrap(), t.volume_at(1e-9).unwrap());
        assert!((vh - vt).abs() <= volume * vh.abs(), "{what} body {i}: volume {vh} here, {vt} there");
        let (a, b) = (moved_body(h).exact_bounds().unwrap(), t.exact_bounds().unwrap());
        for (p, q) in [(a.min, b.min), (a.max, b.max)] {
            assert!((p.x - q.x).abs() < mm && (p.y - q.y).abs() < mm && (p.z - q.z).abs() < mm, "{what} body {i}: {a:?} against {b:?}");
        }
    }
}

/// Build `build(false)` and `build(true)` in parallel, then check [`same_moved`].
fn same_moved_pair(build: &(impl Fn(bool) -> Vec<Body> + Sync), what: &str) {
    let (here, there) = std::thread::scope(|s| {
        let t = s.spawn(|| build(true));
        let h = build(false);
        (h, t.join().unwrap())
    });
    same_moved(&here, &there, what);
}

/// Build `build(false)` and `build(true)` in parallel, then check [`same_moved_within`].
fn same_moved_within_pair(build: &(impl Fn(bool) -> Vec<Body> + Sync), what: &str, volume: f64, mm: f64) {
    let (here, there) = std::thread::scope(|s| {
        let t = s.spawn(|| build(true));
        let h = build(false);
        (h, t.join().unwrap())
    });
    same_moved_within(&here, &there, what, volume, mm);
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
            shows: SeamShows::Marks,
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
    same_moved_pair(&build, "projection");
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
    same_moved_pair(&build, "fusion seam");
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
    same_moved_pair(&build, "stake");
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
        let flat = FillOptions { run_out: None, face: Contour::Flat, second_face: None, depth: None };
        vec![groove_weld([&l, &r], &flat).unwrap().body]
    };
    same_moved(&build(false), &build(true), "groove");
}

/// An 8 mm top plate with `hole` cut through it over a 5 mm plate, here or moved.
fn plug_parts(hole: &Body, there: bool) -> (Body, Body) {
    let top = solidcraft_kernel::boolean(&block([-30.0, -30.0, 0.0], [30.0, 30.0, 8.0]), hole, BoolOp::Cut).unwrap().unwrap();
    let below = block([-30.0, -30.0, -5.0], [30.0, 30.0, 0.0]);
    if there { (moved_body(&top), moved_body(&below)) } else { (top, below) }
}

/// The plug weld in the hole whose wall a line from `from` along `toward` meets first.
fn plug(hole: &Body, from: [f64; 3], toward: [f64; 3], style: &PlugStyle, there: bool) -> Vec<Body> {
    let (top, below) = plug_parts(hole, there);
    let wall = top.face_hits_by_ray(at(from, there), dir(toward, there)).unwrap()[0].face;
    vec![plug_weld(&top, &below, wall, style).unwrap().body]
}

#[test]
fn a_convex_plug_follows_its_plates() {
    // a round hole of radius 6, filled to a 1 mm crown
    let l = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], 0.0, a[1]], end: [b[0], 0.0, b[1]] };
    let outline = [l([0.0, -1.0], [6.0, -1.0]), l([6.0, -1.0], [6.0, 9.0]), l([6.0, 9.0], [0.0, 9.0]), l([0.0, 9.0], [0.0, -1.0])];
    let hole = profiles::revolve_curves(&outline, [0.0; 3], UP, TAU, true, None).unwrap();
    let convex = PlugStyle { face: PlugFace::Convex { height: 1.0, shape: None }, ..PlugStyle::default() };
    let build = |there: bool| plug(&hole, [0.0, 0.0, 4.0], [1.0, 0.0, 0.0], &convex, there);
    same_moved(&build(false), &build(true), "plug");
}

#[test]
fn a_slot_weld_follows_its_plates() {
    // a 20 x 6 square-cornered slot, filled flush
    let hole = block([-10.0, -3.0, -1.0], [10.0, 3.0, 9.0]);
    let build = |there: bool| plug(&hole, [0.0, 0.0, 4.0], [0.0, 1.0, 0.0], &PlugStyle::default(), there);
    same_moved(&build(false), &build(true), "slot");
}

/// T289: a fillet weld between two separate parts, both turned and moved, then read back from
/// their records as a saved document holds them, is the weld here moved.
#[test]
fn a_fillet_weld_between_two_parts_follows_them_read_back() {
    let build = |there: bool| -> Vec<Body> {
        let [web, base] = [block([-4.0, -20.0, 8.0], [4.0, 20.0, 40.0]), block([-30.0, -20.0, 0.0], [30.0, 20.0, 8.0])];
        let [web, base] =
            if there { [&web, &base].map(|b| Body::from_record(moved_body(b).try_record().unwrap().clone()).unwrap()) } else { [web, base] };
        let weld = FilletWeld {
            part: &web,
            way: None,
            others: vec![&base],
            picks: vec![
                FilletPick::Faces([at([-4.0, 0.0, 20.0], there), at([-15.0, 0.0, 8.0], there)]),
                FilletPick::Faces([at([4.0, 0.0, 20.0], there), at([15.0, 0.0, 8.0], there)]),
            ],
            size: FilletSize::Legs([5.0, 5.0]),
            face: FilletFace::Convex { height: 1.0 },
            other_side: false,
            spans: Vec::new(),
            row: None,
            start: None,
            start_at: None,
            ends: [crate::weld_fillet::End::Square; 2],
            corner: crate::weld_fillet::OutsideCorner::Wrap.into(),
            family: crate::weld_tolerance::Family::Iso,
            level: crate::weld_tolerance::Level::C,
            concavity: None,
            convexity: None,
            second: None,
        };
        vec![fillet_weld(&weld).unwrap().body]
    };
    same_moved(&build(false), &build(true), "fillet between parts");
}

/// T289: a fillet weld round a rod standing on a plate (two parts, a curved joint found from the
/// parts), both turned and moved, then read back from their records, is the weld here moved.
#[test]
fn a_fillet_weld_round_a_rod_on_a_plate_follows_them_read_back() {
    let build = |there: bool| -> Vec<Body> {
        let rod = solidcraft_kernel::cylinder(Vec3::new(0.0, 0.0, 8.0), Vec3::new(0.0, 0.0, 1.0), 10.0, 30.0).unwrap();
        let plate = block([-30.0, -30.0, 0.0], [30.0, 30.0, 8.0]);
        let [rod, plate] =
            if there { [&rod, &plate].map(|b| Body::from_record(moved_body(b).try_record().unwrap().clone()).unwrap()) } else { [rod, plate] };
        let weld = FilletWeld {
            part: &rod,
            way: None,
            others: vec![&plate],
            picks: vec![FilletPick::Faces([at([10.0, 0.0, 20.0], there), at([20.0, 0.0, 8.0], there)])],
            size: FilletSize::Legs([4.0, 4.0]),
            face: FilletFace::Flat,
            other_side: false,
            spans: Vec::new(),
            row: None,
            start: None,
            start_at: None,
            ends: [crate::weld_fillet::End::Square; 2],
            corner: crate::weld_fillet::OutsideCorner::Wrap.into(),
            family: crate::weld_tolerance::Family::Iso,
            level: crate::weld_tolerance::Level::C,
            concavity: None,
            convexity: None,
            second: None,
        };
        vec![fillet_weld(&weld).unwrap().body]
    };
    // the fitted section face round the rod is the same to 5e-6 of the volume here and turned
    // (measured 4.9e-6 on Windows): held to 2e-5, the box to 1e-4 mm
    same_moved_within_pair(&build, "fillet round a rod", 2e-5, 1e-4);
}

#[test]
fn a_fillet_weld_follows_its_part() {
    let build = |there: bool| -> Vec<Body> {
        let tee =
            solidcraft_kernel::boolean(&block([-30.0, -20.0, 0.0], [30.0, 20.0, 8.0]), &block([-4.0, -20.0, 8.0], [4.0, 20.0, 40.0]), BoolOp::Union)
                .unwrap()
                .unwrap();
        let tee = if there { moved_body(&tee) } else { tee };
        let weld = FilletWeld {
            part: &tee,
            way: None,
            others: Vec::new(),
            picks: vec![FilletPick::Edge(at([-4.0, 0.0, 8.0], there)), FilletPick::Faces([at([4.0, 0.0, 20.0], there), at([15.0, 0.0, 8.0], there)])],
            size: FilletSize::Throat(4.0),
            face: FilletFace::Convex { height: 1.0 },
            other_side: false,
            spans: Vec::new(),
            row: None,
            start: None,
            start_at: None,
            ends: [crate::weld_fillet::End::Square; 2],
            corner: crate::weld_fillet::OutsideCorner::Wrap.into(),
            family: crate::weld_tolerance::Family::Iso,
            level: crate::weld_tolerance::Level::C,
            concavity: None,
            convexity: None,
            second: None,
        };
        vec![fillet_weld(&weld).unwrap().body]
    };
    same_moved(&build(false), &build(true), "fillet");
}

/// `b` moved as [`moved_body`] moves it, then read back from its record as a saved document holds
/// it.
pub(crate) fn moved_read_back(b: &Body) -> Body {
    Body::from_record(moved_body(b).try_record().unwrap().clone()).unwrap()
}

/// tacks along the joint of a stem standing on a plate (two parts), both moved and read back.
#[test]
fn tacks_follow_their_stem_and_plate_read_back() {
    let build = |there: bool| -> Vec<Body> {
        let (plate, stem) = (block([-50.0, -30.0, -8.0], [50.0, 30.0, 0.0]), block([-50.0, -4.0, 0.0], [50.0, 4.0, 40.0]));
        let (plate, stem) = if there { (moved_read_back(&plate), moved_read_back(&stem)) } else { (plate, stem) };
        let joint = TackJoint {
            path: vec![Curve::Line { start: at([-50.0, -4.0, 0.0], there), end: at([50.0, -4.0, 0.0], there) }],
            faces: [
                (&plate, face_at(&plate, dir(UP, there), at([0.0, -20.0, 0.0], there))),
                (&stem, face_at(&stem, dir([0.0, 1.0, 0.0], there), at([0.0, -4.0, 20.0], there))),
            ],
        };
        tack_weld(&joint, &TackPlacement::Count { count: 3, length: 10.0 }).unwrap().bodies
    };
    same_moved(&build(false), &build(true), "tack");
}

/// an edge weld over the ends of two plates side by side, both moved and read back.
#[test]
fn an_edge_weld_follows_its_plates_read_back() {
    let build = |there: bool| -> Vec<Body> {
        let (a, b) = (block([0.0, 0.0, -15.0], [3.0, 30.0, 0.0]), block([3.0, 0.0, -15.0], [6.0, 30.0, 0.0]));
        let (a, b) = if there { (moved_read_back(&a), moved_read_back(&b)) } else { (a, b) };
        let plates = [
            EdgePlate { body: &a, end: face_at(&a, dir(UP, there), at([1.5, 15.0, 0.0], there)) },
            EdgePlate { body: &b, end: face_at(&b, dir(UP, there), at([4.5, 15.0, 0.0], there)) },
        ];
        let path = [SeamPiece::Line { to: at([3.0, 30.0, 0.0], there) }];
        vec![edge_weld_on(&plates, at([3.0, 0.0, 0.0], there), &path, None, &WeldSettings::default(), Level::C).unwrap().body]
    };
    same_moved(&build(false), &build(true), "edge");
}

/// a stud weld round a stud (its own part) standing on a plate, both moved and read back.
#[test]
fn a_stud_weld_follows_its_stud_and_plate_read_back() {
    let build = |there: bool| -> Vec<Body> {
        let plate = block([-15.0, -15.0, -4.0], [15.0, 15.0, 0.0]);
        let stud = solidcraft_kernel::cylinder(Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0), 5.0, 14.0).unwrap();
        let (plate, stud) = if there { (moved_read_back(&plate), moved_read_back(&stud)) } else { (plate, stud) };
        let side = stud.face_hits_by_ray(at([20.0, 0.0, 7.0], there), dir([-1.0, 0.0, 0.0], there)).unwrap()[0].face;
        let top = face_at(&plate, dir(UP, there), at([10.0, 10.0, 0.0], there));
        let s = stud_site_from_side(&stud, side, &plate, top, StudProcess::DrawnArc, None, &WeldSettings::default(), Level::C).unwrap();
        vec![s.body]
    };
    same_moved(&build(false), &build(true), "stud");
}

/// The run of the V groove's 30° bevel across an 8 mm plate: 8 tan 30°, written out.
const BEVEL: f64 = 4.618_802_153_517_006;

/// The two 8 mm plates of a V groove 2 apart, 120 long along z, their tops at y = 0, with a 30°
/// bevel each and no land; here, or moved and read back.
pub(crate) fn vee_plates(there: bool) -> (Body, Body) {
    let o = BEVEL;
    let l = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], a[1], 0.0], end: [b[0], b[1], 0.0] };
    let plate = |s: f64| {
        let outline = [
            l([s * 40.0, -8.0], [s * 1.0, -8.0]),
            l([s * 1.0, -8.0], [s * (1.0 + o), 0.0]),
            l([s * (1.0 + o), 0.0], [s * 40.0, 0.0]),
            l([s * 40.0, 0.0], [s * 40.0, -8.0]),
        ];
        profiles::extrude_curves(&outline, [0.0, 0.0, 1.0], 120.0, true).unwrap()
    };
    let (left, right) = (plate(-1.0), plate(1.0));
    if there { (moved_read_back(&left), moved_read_back(&right)) } else { (left, right) }
}

/// a V groove's passes (one root pass, two over it) between two plates, both moved and read
/// back.
#[test]
fn a_groove_s_passes_follow_their_plates_read_back() {
    let build = |there: bool| -> Vec<Body> {
        let (left, right) = vee_plates(there);
        let o = BEVEL;
        let y = dir([0.0, 1.0, 0.0], there);
        let lf = [left.face_hits_by_ray(at([0.0, -4.0, 60.0], there), dir([-1.0, 0.0, 0.0], there)).unwrap()[0].face];
        let rf = [right.face_hits_by_ray(at([0.0, -4.0, 60.0], there), dir([1.0, 0.0, 0.0], there)).unwrap()[0].face];
        let l = GroovePick { part: &left, faces: &lf, outer: face_at(&left, y, at([-20.0 - o, 0.0, 60.0], there)) };
        let r = GroovePick { part: &right, faces: &rf, outer: face_at(&right, y, at([20.0 + o, 0.0, 60.0], there)) };
        let g = groove_weld([&l, &r], &FillOptions { run_out: None, face: Contour::Flat, second_face: None, depth: None }).unwrap();
        weld_passes(&g.body, &g.frame, &[&left, &right], &[1, 2]).unwrap().into_iter().map(|p| p.body).collect()
    };
    same_moved(&build(false), &build(true), "passes");
}

/// a groove weld round two tubes end to end with square ends 2 apart (a revolved groove),
/// both moved and read back.
#[test]
fn a_revolved_groove_follows_its_tubes_read_back() {
    let build = |there: bool| -> Vec<Body> {
        let l = |a: [f64; 2], b: [f64; 2]| Curve::Line { start: [a[0], a[1], 0.0], end: [b[0], b[1], 0.0] };
        let tube = |x0: f64, x1: f64| {
            let outline = [l([x0, 40.0], [x1, 40.0]), l([x1, 40.0], [x1, 48.0]), l([x1, 48.0], [x0, 48.0]), l([x0, 48.0], [x0, 40.0])];
            profiles::revolve_curves(&outline, [0.0; 3], [1.0, 0.0, 0.0], TAU, true, None).unwrap()
        };
        let (left, right) = (tube(-30.0, -1.0), tube(1.0, 30.0));
        let (left, right) = if there { (moved_read_back(&left), moved_read_back(&right)) } else { (left, right) };
        let x = dir([1.0, 0.0, 0.0], there);
        let lf = [face_at(&left, x, at([-1.0, 44.0, 0.0], there))];
        let rf = [face_at(&right, x, at([1.0, 44.0, 0.0], there))];
        let down = dir([0.0, 0.0, -1.0], there);
        let lo = left.face_hits_by_ray(at([-15.0, 0.0, 100.0], there), down).unwrap()[0].face;
        let ro = right.face_hits_by_ray(at([15.0, 0.0, 100.0], there), down).unwrap()[0].face;
        let (lp, rp) = (GroovePick { part: &left, faces: &lf, outer: lo }, GroovePick { part: &right, faces: &rf, outer: ro });
        vec![revolved_groove_weld([&lp, &rp], &FillOptions { run_out: None, face: Contour::Flat, second_face: None, depth: None }).unwrap().body]
    };
    same_moved(&build(false), &build(true), "revolved groove");
}

/// an I groove on a backing strip under its root (three parts), all moved and read back.
#[test]
fn a_groove_on_a_backing_strip_follows_its_three_parts_read_back() {
    let build = |there: bool| -> Vec<Body> {
        let (left, right) = (block([-40.0, -8.0, 0.0], [-0.5, 0.0, 120.0]), block([0.5, -8.0, 0.0], [40.0, 0.0, 120.0]));
        let strip = block([-12.0, -11.0, 0.0], [12.0, -8.0, 120.0]);
        let [left, right, strip] = if there { [&left, &right, &strip].map(moved_read_back) } else { [left, right, strip] };
        let (x, y) = (dir([1.0, 0.0, 0.0], there), dir([0.0, 1.0, 0.0], there));
        let left_wall = [face_at(&left, x, at([-0.5, -4.0, 60.0], there))];
        let right_wall = [face_at(&right, x, at([0.5, -4.0, 60.0], there))];
        let l = GroovePick { part: &left, faces: &left_wall, outer: face_at(&left, y, at([-20.0, 0.0, 60.0], there)) };
        let r = GroovePick { part: &right, faces: &right_wall, outer: face_at(&right, y, at([20.0, 0.0, 60.0], there)) };
        let backing = Backing { part: &strip, face: face_at(&strip, y, at([0.0, -8.0, 60.0], there)) };
        let flat = FillOptions { run_out: None, face: Contour::Flat, second_face: None, depth: None };
        vec![groove_weld_on_backing([&l, &r], &flat, backing).unwrap().body]
    };
    same_moved(&build(false), &build(true), "groove on a backing strip");
}
