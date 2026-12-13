//! solidcore's 2D layout ([`Arrange`]): solidcore-ops' `arrange` calls, their values copied
//! field by field into kernel-api's and their errors kept in solidcore's words.

use solidcore_ops::arrange as ops;
use solidcore_record::brep::Brep;
use solidcraft_kernel_api::arrange::{
    ArrangeError, ArrangeItem, ArrangeMethod, ArrangeOptions, ArrangeResult, Bounds2, FlatFace, FlatSide, Footprint, Hurry, Placement2, Shape2,
};
use solidcraft_kernel_api::{Arrange, Vec2, Vec3};

use super::Solidcore;

// The limits kernel-api names are solidcore's.
const _: () = assert!(solidcraft_kernel_api::arrange::MAX_COPIES == ops::MAX_COPIES);
const _: () = assert!(solidcraft_kernel_api::arrange::MAX_CORNERS == ops::MAX_CORNERS);
const _: () = assert!(solidcraft_kernel_api::arrange::MAX_ROTATIONS == ops::MAX_ROTATIONS);
const _: () = assert!(solidcraft_kernel_api::arrange::MAX_IMPROVE == ops::MAX_IMPROVE);
const _: () = assert!(solidcraft_kernel_api::arrange::MAX_OBSTACLES == ops::MAX_OBSTACLES);
const _: () = assert!(solidcraft_kernel_api::arrange::COARSEN_BUDGET.to_bits() == ops::COARSEN_BUDGET.to_bits());

fn shape(s: &Shape2) -> ops::Shape2 {
    ops::Shape2 { outer: s.outer.clone(), holes: s.holes.clone() }
}

fn shape_of(s: ops::Shape2) -> Shape2 {
    Shape2 { outer: s.outer, holes: s.holes }
}

fn method(m: ArrangeMethod) -> ops::ArrangeMethod {
    match m {
        ArrangeMethod::TrueShape => ops::ArrangeMethod::TrueShape,
        ArrangeMethod::Rectangular => ops::ArrangeMethod::Rectangular,
    }
}

fn hurry(h: Hurry) -> ops::Hurry {
    match h {
        Hurry::No => ops::Hurry::No,
        Hurry::Quick => ops::Hurry::Quick,
        Hurry::Boxes => ops::Hurry::Boxes,
        Hurry::Stop => ops::Hurry::Stop,
    }
}

fn hurry_of(h: ops::Hurry) -> Hurry {
    match h {
        ops::Hurry::No => Hurry::No,
        ops::Hurry::Quick => Hurry::Quick,
        ops::Hurry::Boxes => Hurry::Boxes,
        ops::Hurry::Stop => Hurry::Stop,
    }
}

fn side_of(s: ops::FlatSide) -> FlatSide {
    FlatSide { normal: s.normal, offset: s.offset, area: s.area, edge: s.edge }
}

fn refused(e: impl std::fmt::Display) -> ArrangeError {
    ArrangeError::Refused(e.to_string().into())
}

impl Arrange for Solidcore {
    type Shadow = ops::Shadow;

    fn arrange_hurried(
        &self,
        items: &[ArrangeItem],
        sheet: &Shape2,
        obstacles: &[Shape2],
        options: &ArrangeOptions,
        cancel: &dyn Fn() -> bool,
        hurry_now: &dyn Fn() -> Hurry,
    ) -> Result<ArrangeResult, ArrangeError> {
        let items: Vec<ops::ArrangeItem> = items
            .iter()
            .map(|it| ops::ArrangeItem { shape: shape(&it.shape), quantity: it.quantity, rotations_deg: it.rotations_deg.clone() })
            .collect();
        let obstacles: Vec<ops::Shape2> = obstacles.iter().map(shape).collect();
        let opts = ops::ArrangeOptions {
            method: method(options.method),
            spacing: options.spacing,
            margin: options.margin,
            part_in_part: options.part_in_part,
            improve: options.improve,
            seed: options.seed,
        };
        let r = ops::arrange_hurried(&items, &shape(sheet), &obstacles, &opts, cancel, &|| hurry(hurry_now()))
            .map_err(|e| if matches!(e, ops::ArrangeError::Cancelled) { ArrangeError::Cancelled(e.to_string().into()) } else { refused(e) })?;
        Ok(ArrangeResult {
            placed: r.placed.iter().map(|p| Placement2 { item: p.item, copy: p.copy, angle: p.angle, shift: p.shift }).collect(),
            unplaced: r.unplaced,
            used: Bounds2 { min: r.used.min, max: r.used.max },
            fill: r.fill,
            hurried: hurry_of(r.hurried),
        })
    }

    fn apart(&self, a: &Shape2, b: &Shape2, clear: f64) -> bool {
        ops::apart(&shape(a), &shape(b), clear)
    }

    fn margin_line(&self, ring: &[Vec2], by: f64, hole: bool) -> Option<Vec<Vec2>> {
        ops::margin_line(ring, by, hole)
    }

    fn coarsen(&self, s: &Shape2, reach: f64, budget: f64) -> Shape2 {
        shape_of(ops::coarsen(&shape(s), reach, budget))
    }

    fn ready_for_footprints(&self, body: &Brep, cancel: &(dyn Fn() -> bool + Sync)) -> Result<Self::Shadow, ArrangeError> {
        ops::Shadow::new(body, cancel).map_err(refused)
    }

    fn footprint_of(&self, shadows: &[&Self::Shadow], rotation: [Vec3; 3], cancel: &(dyn Fn() -> bool + Sync)) -> Result<Footprint, ArrangeError> {
        let f = ops::footprint_of(shadows, rotation, cancel)
            .map_err(|e| if matches!(e, ops::FootprintError::Cancelled) { ArrangeError::Cancelled(e.to_string().into()) } else { refused(e) })?;
        Ok(Footprint { shape: shape_of(f.shape), error: f.error, hull: f.hull })
    }

    fn flat_sides(&self, body: &Brep) -> Vec<FlatSide> {
        ops::flat_sides(body).into_iter().map(side_of).collect()
    }

    fn side_at(&self, body: &Brep, at: Vec3, tol: f64) -> Option<FlatSide> {
        ops::side_at(body, at, tol).map(side_of)
    }

    fn flat_face_at(&self, body: &Brep, at: Vec3, tol: f64) -> Option<FlatFace> {
        let f = ops::flat_face_at(body, at, tol)?;
        Some(FlatFace { shape: shape_of(f.shape), e1: f.e1, e2: f.e2, normal: f.normal, height: f.height, error: f.error })
    }

    fn plane_frame(&self, x: Vec3, y: Vec3) -> Option<[Vec3; 3]> {
        ops::plane_frame(x, y)
    }

    fn in_frame(&self, rows: [Vec3; 3], v: Vec3) -> Vec3 {
        ops::in_frame(rows, v)
    }

    fn parallel(&self, a: Vec3, b: Vec3, tol: f64) -> bool {
        ops::parallel(a, b, tol)
    }

    fn turned_about(&self, axis: Vec3, angle: f64, v: Vec3) -> Vec3 {
        ops::turned_about(axis, angle, v)
    }

    fn pointing_down(&self, n: Vec3) -> [Vec3; 3] {
        ops::pointing_down(n)
    }

    fn squared_up(&self, rotation: [Vec3; 3], edge: Vec3) -> [Vec3; 3] {
        ops::squared_up(rotation, edge)
    }

    fn axis_angle(&self, r: [Vec3; 3]) -> (Vec3, f64) {
        ops::axis_angle(r)
    }

    fn out_of_frame(&self, rows: [Vec3; 3], v: Vec3) -> Vec3 {
        ops::out_of_frame(rows, v)
    }

    fn spun_about_z(&self, rotation: [Vec3; 3], angle: f64) -> [Vec3; 3] {
        ops::spun_about_z(rotation, angle)
    }

    fn turned_box(&self, lo: Vec3, hi: Vec3, r: [Vec3; 3]) -> Shape2 {
        shape_of(ops::turned_box(lo, hi, r))
    }

    fn placed(&self, s: &Shape2, angle: f64, shift: Vec2) -> Shape2 {
        shape_of(ops::placed(&shape(s), angle, shift))
    }

    fn area(&self, s: &Shape2) -> f64 {
        ops::area(&shape(s))
    }

    fn grown_bounds(&self, shapes: &[Shape2], by: f64) -> Bounds2 {
        let list: Vec<ops::Shape2> = shapes.iter().map(shape).collect();
        let b = ops::grown_bounds(&list, by);
        Bounds2 { min: b.min, max: b.max }
    }

    fn sheet_row(&self, corner: Vec2, offset: Vec2, width: f64, length: f64, gap: f64, count: usize) -> Vec<Shape2> {
        ops::sheet_row(corner, offset, width, length, gap, count).into_iter().map(shape_of).collect()
    }
}
