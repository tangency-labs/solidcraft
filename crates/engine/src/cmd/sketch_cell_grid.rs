//! `sketch.cell_grid`: fill the closed loops of a sketch's construction curves with whole cells,
//! added to the sketch as plain closed profiles (#33160). The layout is the solid Cell Grid's own
//! planner; this command only turns its cell outlines into sketch curves.

use cad_values::Loop2;
use serde_json::Value;
use solidcraft_feature_cell_grid::{CellGridSpec, CellShape, Clip, DotGrid};
use solidcraft_io::Geom2;
use solidcraft_sketch::{LinkGeom, Sketch};

use super::sketch::{edit, ids_of};
use super::sketch_import::add_geometry;
use super::{CommandSpec, in_sketch};
use crate::params::bad;
use crate::schema::cell_grid::{CellShapeParam, DotGridParam};
use crate::schema::sketch_cell_grid::{SketchCellGridParams, SketchCellGridResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "sketch.cell_grid";
const CONTRACT: TypedContract<SketchCellGridParams> = TypedContract::new();

/// How near two cell corners must be to become one point (mm). Cells lie a web apart, which is
/// far more, so only a cell's own corners join.
const WELD: f64 = 1e-6;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Cell Grid in Sketch", crate::checked!("sketch.cell_grid", cell_grid))
    .icon("sketch_perforate")
    .in_sketch_part()
    .contract(&CONTRACT)
    .output(output_schema_for::<SketchCellGridResult>)
    .enabled(in_sketch)
    .params(concat!(
        "size: mm (a cell's inscribed diameter); web: mm (the wall between cells); shape?: hexagon|square|triangle|circle|polygon (default hexagon; voronoi and sketch are refused); ",
        "sides?: 3 to 64 (polygon cells, default 8); dot_grid?: hexagonal|square (circle and polygon cells, default hexagonal); angle?: degrees (the grid's turn about the anchor, default 0); ",
        "anchor?: [x,y] (a cell's centre in the sketch, default the origin); margin?: mm (least clearance to the outline and keep-outs, default 0). ",
        "The field is the closed loops of the sketch's construction curves: the outer loop is the area to fill and a loop inside it a keep-out, as in solid.cell_grid. ",
        "Only whole cells are added, each a closed profile of plain lines, arcs or circles, not linked to the settings or the outline. ",
        "Returns cells, curves: [ids], segments: the cells' boundary segments in total (Emboss takes at most 4096), warnings",
        sketch_target_doc!(),
        created_doc!()
    ))];

fn shape(p: Option<CellShapeParam>) -> Result<CellShape> {
    Ok(match p.unwrap_or(CellShapeParam::Hexagon) {
        CellShapeParam::Hexagon => CellShape::Hexagon,
        CellShapeParam::Square => CellShape::Square,
        CellShapeParam::Triangle => CellShape::Triangle,
        CellShapeParam::Circle => CellShape::Circle,
        CellShapeParam::Polygon => CellShape::Polygon,
        CellShapeParam::Voronoi | CellShapeParam::Sketch => {
            return Err(bad(
                CMD,
                "not supported yet: a sketch cell grid makes hexagon, square, triangle, circle or polygon cells; use solid.cell_grid for voronoi or sketched cells",
            ));
        }
    })
}

/// The closed loops of the sketch's construction curves: each profile they bound, by its outer
/// loop, so a keep-out inside the outline is one loop, not also the outline's hole.
fn construction_loops(sk: &Sketch) -> Vec<Loop2> {
    let mut only = sk.clone();
    for c in &mut only.curves {
        c.construction = !c.construction;
    }
    solidcraft_sketch::find_profiles(&only).into_iter().map(|p| p.region.outer).collect()
}

/// A cell's boundary as the curves the sketch draws: lines, arcs and circles, exactly.
fn cell_geometry(lp: &Loop2, out: &mut Vec<Geom2>) -> Result<()> {
    for seg in &lp.segs {
        out.push(match LinkGeom::from_seg(seg) {
            Some(LinkGeom::Line(a, b)) => Geom2::Line(a, b),
            Some(LinkGeom::Circle(c, r)) => Geom2::Circle(c, r),
            Some(LinkGeom::Arc { c, a, b }) => Geom2::Arc { c, a, b },
            _ => return Err(EngineError::Other(format!("{CMD}: a cell has an edge that is not a line or an arc"))),
        });
    }
    Ok(())
}

fn cell_grid(s: &mut Session, p: &Value) -> Result<Value> {
    // Partial cells are deferred: a call that asks for them is refused, not given whole cells.
    if let Some(key) = ["clip", "keepout_clip", "snap_inset"].into_iter().find(|k| p.get(*k).is_some()) {
        return Err(bad(CMD, format!("not supported yet: `{key}`; a sketch cell grid adds whole cells only, use solid.cell_grid for partial cells")));
    }
    let params: SketchCellGridParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let defaults = CellGridSpec::default();
    let spec = CellGridSpec {
        shape: shape(params.shape)?,
        sides: params.sides.unwrap_or(defaults.sides),
        dot_grid: match params.dot_grid {
            None => defaults.dot_grid,
            Some(DotGridParam::Hexagonal) => DotGrid::Hexagonal,
            Some(DotGridParam::Square) => DotGrid::Square,
        },
        size: params.size,
        web: params.web,
        angle: params.angle.unwrap_or(0.0).to_radians(),
        anchor: params.anchor.map_or(cad_values::Vec2::ZERO, |[x, y]| cad_values::Vec2::new(x, y)),
        clip: Clip::Whole,
        keepout_clip: None,
        margin: params.margin.unwrap_or(0.0),
        ..defaults
    };
    let ((curves, cells, segments, warnings), info) = edit(s, p, CMD, false, |sk, _| {
        let field = construction_loops(sk);
        if field.is_empty() {
            return Err(bad(CMD, "draw the outline to fill, and any keep-outs, as closed loops of construction curves"));
        }
        let plan = solidcraft_feature_cell_grid::route::plan_cell_grid(&field, &spec).map_err(|e| bad(CMD, e.to_string()))?;
        if plan.cells.is_empty() {
            return Err(bad(CMD, "no whole cell fits inside the outline: use smaller cells, a thinner web or a smaller margin"));
        }
        let mut geom = Vec::new();
        for cell in &plan.cells {
            for lp in &cell.loops {
                cell_geometry(lp, &mut geom)?;
            }
        }
        // Each segment adds a curve and at most two points: refuse before adding anything.
        let (points, most_curves) = (solidcraft_sketch::limits::max_points(), solidcraft_sketch::limits::max_curves());
        if sk.curves.len() + geom.len() > most_curves || sk.points.len() + 2 * geom.len() > points {
            return Err(EngineError::Other(format!(
                "{CMD}: the grid has {} cells of {} curves in all, more than the sketch takes ({most_curves} curves, {points} points): use larger cells or a smaller outline",
                plan.cells.len(),
                geom.len()
            )));
        }
        let (added, _) = add_geometry(sk, &geom, &|v| v, 1.0, WELD)?;
        if added.len() != geom.len() {
            return Err(EngineError::Other(format!("{CMD}: {} of the cells' {} curves could not be added", geom.len() - added.len(), geom.len())));
        }
        Ok((ids_of(sk, &added), plan.cells.len(), geom.len(), plan.warnings))
    })?;
    let reply = SketchCellGridResult { cells, curves, segments, warnings, sketch: info, created: None, param_warnings: Vec::new() };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}
