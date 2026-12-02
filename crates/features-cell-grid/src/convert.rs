//! The cell grid's record data and the kernel's, both ways, field for field: the spec goes to
//! the kernel, the plan comes back (`crate`).

use crate as k;
use solidcraft_kernel_api::record::cell_grid::{CellGridPlan, CellGridSpec, CellKind, CellShape, Clip, DotGrid, GridCell, SketchCell};

use crate::profile::{Loop2, Seg2};
use crate::vec::Vec2;
use solidcraft_kernel_api::{Loop2 as RecordLoop2, Seg2 as RecordSeg2, Vec2 as RecordVec2};

/// The record's point as the planner's.
pub(crate) fn vec2(v: RecordVec2) -> Vec2 {
    Vec2::new(v.x, v.y)
}

/// The planner's point as the record's.
pub(crate) fn record_vec2(v: Vec2) -> RecordVec2 {
    RecordVec2::new(v.x, v.y)
}

/// The record's segment as the planner's, field for field.
fn seg2(s: &RecordSeg2) -> Seg2 {
    match *s {
        RecordSeg2::Line { a, b } => Seg2::Line { a: vec2(a), b: vec2(b) },
        RecordSeg2::Arc { center, radius, start, sweep } => Seg2::Arc { center: vec2(center), radius, start, sweep },
        RecordSeg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic { p0: vec2(p0), p1: vec2(p1), p2: vec2(p2), p3: vec2(p3) },
        RecordSeg2::Conic { a, apex, b, w } => Seg2::Conic { a: vec2(a), apex: vec2(apex), b: vec2(b), w },
        RecordSeg2::Bezier { n, p } => Seg2::Bezier { n, p: p.map(vec2) },
    }
}

/// The planner's segment as the record's, field for field.
pub(crate) fn record_seg2(s: &Seg2) -> RecordSeg2 {
    match *s {
        Seg2::Line { a, b } => RecordSeg2::Line { a: record_vec2(a), b: record_vec2(b) },
        Seg2::Arc { center, radius, start, sweep } => RecordSeg2::Arc { center: record_vec2(center), radius, start, sweep },
        Seg2::Cubic { p0, p1, p2, p3 } => RecordSeg2::Cubic { p0: record_vec2(p0), p1: record_vec2(p1), p2: record_vec2(p2), p3: record_vec2(p3) },
        Seg2::Conic { a, apex, b, w } => RecordSeg2::Conic { a: record_vec2(a), apex: record_vec2(apex), b: record_vec2(b), w },
        Seg2::Bezier { n, p } => RecordSeg2::Bezier { n, p: p.map(record_vec2) },
    }
}

/// The planner's region as the record's.
pub(crate) fn record_region2(r: &crate::profile::Region2) -> solidcraft_kernel_api::Region2 {
    solidcraft_kernel_api::Region2 { outer: record_loop2(&r.outer), holes: r.holes.iter().map(record_loop2).collect() }
}

/// The record's loop as the planner's.
fn loop2(l: &RecordLoop2) -> Loop2 {
    Loop2 { segs: l.segs.iter().map(seg2).collect() }
}

/// The planner's loop as the record's.
pub(crate) fn record_loop2(l: &Loop2) -> RecordLoop2 {
    RecordLoop2 { segs: l.segs.iter().map(record_seg2).collect() }
}

/// A record cell shape as the kernel's.
#[must_use]
pub fn shape(s: CellShape) -> k::CellShape {
    match s {
        CellShape::Hexagon => k::CellShape::Hexagon,
        CellShape::Square => k::CellShape::Square,
        CellShape::Triangle => k::CellShape::Triangle,
        CellShape::Circle => k::CellShape::Circle,
        CellShape::Polygon => k::CellShape::Polygon,
        CellShape::Voronoi => k::CellShape::Voronoi,
    }
}

/// A kernel cell shape as the record's.
#[must_use]
pub fn record_shape(s: k::CellShape) -> CellShape {
    match s {
        k::CellShape::Hexagon => CellShape::Hexagon,
        k::CellShape::Square => CellShape::Square,
        k::CellShape::Triangle => CellShape::Triangle,
        k::CellShape::Circle => CellShape::Circle,
        k::CellShape::Polygon => CellShape::Polygon,
        k::CellShape::Voronoi => CellShape::Voronoi,
    }
}

/// A record dot grid as the kernel's.
#[must_use]
pub fn dot_grid(g: DotGrid) -> k::DotGrid {
    match g {
        DotGrid::Hexagonal => k::DotGrid::Hexagonal,
        DotGrid::Square => k::DotGrid::Square,
    }
}

/// A kernel dot grid as the record's.
#[must_use]
pub fn record_dot_grid(g: k::DotGrid) -> DotGrid {
    match g {
        k::DotGrid::Hexagonal => DotGrid::Hexagonal,
        k::DotGrid::Square => DotGrid::Square,
    }
}

/// A record clip mode as the kernel's.
#[must_use]
pub fn clip(c: Clip) -> k::Clip {
    match c {
        Clip::Whole => k::Clip::Whole,
        Clip::Snap => k::Clip::Snap,
        Clip::Free => k::Clip::Free,
    }
}

/// A kernel clip mode as the record's.
#[must_use]
pub fn record_clip(c: k::Clip) -> Clip {
    match c {
        k::Clip::Whole => Clip::Whole,
        k::Clip::Snap => Clip::Snap,
        k::Clip::Free => Clip::Free,
    }
}

/// A kernel cell kind as the record's.
#[must_use]
pub fn record_kind(c: k::CellKind) -> CellKind {
    match c {
        k::CellKind::Whole => CellKind::Whole,
        k::CellKind::Exact => CellKind::Exact,
        k::CellKind::Fallback => CellKind::Fallback,
        k::CellKind::Free => CellKind::Free,
    }
}

/// A record cell kind as the kernel's.
#[must_use]
pub fn kind(c: CellKind) -> k::CellKind {
    match c {
        CellKind::Whole => k::CellKind::Whole,
        CellKind::Exact => k::CellKind::Exact,
        CellKind::Fallback => k::CellKind::Fallback,
        CellKind::Free => k::CellKind::Free,
    }
}

/// A record cell as the kernel's.
#[must_use]
pub fn cell(c: &GridCell) -> k::GridCell {
    k::GridCell { i: c.i, j: c.j, kind: kind(c.kind), center: vec2(c.center), loops: field(&c.loops), area: c.area }
}

/// A record cell grid spec as the kernel's.
#[must_use]
pub fn spec(s: &CellGridSpec) -> k::CellGridSpec {
    k::CellGridSpec {
        shape: shape(s.shape),
        sides: s.sides,
        dot_grid: dot_grid(s.dot_grid),
        size: s.size,
        web: s.web,
        angle: s.angle,
        anchor: vec2(s.anchor),
        clip: clip(s.clip),
        keepout_clip: s.keepout_clip.map(clip),
        snap_inset: s.snap_inset,
        seed: s.seed,
        irregularity: s.irregularity,
        corner_radius: s.corner_radius,
        margin: s.margin,
    }
}

/// A kernel cell grid spec as the record's.
#[must_use]
pub fn record_spec(s: &k::CellGridSpec) -> CellGridSpec {
    CellGridSpec {
        shape: record_shape(s.shape),
        sides: s.sides,
        dot_grid: record_dot_grid(s.dot_grid),
        size: s.size,
        web: s.web,
        angle: s.angle,
        anchor: record_vec2(s.anchor),
        clip: record_clip(s.clip),
        keepout_clip: s.keepout_clip.map(record_clip),
        snap_inset: s.snap_inset,
        seed: s.seed,
        irregularity: s.irregularity,
        corner_radius: s.corner_radius,
        margin: s.margin,
    }
}

/// A kernel cell as the record's.
#[must_use]
pub fn record_cell(c: &k::GridCell) -> GridCell {
    GridCell {
        i: c.i,
        j: c.j,
        kind: record_kind(c.kind),
        center: record_vec2(c.center),
        loops: c.loops.iter().map(record_loop2).collect(),
        area: c.area,
    }
}

/// A kernel cell grid plan as the record's.
#[must_use]
pub fn record_plan(p: &k::CellGridPlan) -> CellGridPlan {
    CellGridPlan {
        cells: p.cells.iter().map(record_cell).collect(),
        whole: p.whole,
        partial: p.partial,
        fallback: p.fallback,
        open_area: p.open_area,
        warnings: p.warnings.clone(),
    }
}

/// The record's field loops as the kernel's.
#[must_use]
pub fn field(loops: &[RecordLoop2]) -> Vec<Loop2> {
    loops.iter().map(loop2).collect()
}

/// A record sketched cell as the kernel's.
#[must_use]
pub fn sketch_cell(c: &SketchCell) -> k::SketchCell {
    k::SketchCell {
        profile: loop2(&c.profile),
        origin: c.origin.map(vec2),
        pitch_x: c.pitch_x,
        pitch_y: c.pitch_y,
        stagger: c.stagger,
        cell_angle: c.cell_angle,
        flip: c.flip,
    }
}
