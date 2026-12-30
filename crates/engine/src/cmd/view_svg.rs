//! The current view as an SVG drawing (#7659): the lines `file.export_view_dxf` draws, each edge,
//! outline and sketch curve as one path of lines and cubic Béziers, in groups by what drew it.
//!
//! The view's lines are short chords of the bodies' meshes. Each names the edge or the curved
//! face it came from, so the chords of one edge are joined again and [`smooth_run`] puts a curve
//! through them.
use std::collections::BTreeMap;

use cad_geom::smooth_run::smooth_run;
use serde_json::Value;
use solidcraft_io::ViewSvgGroup;
use solidcraft_kernel::api::record::{Seg2, Vec2};

use super::CommandSpec;
use super::view_dxf::{Asked, Shown, arcs, connect, refused_lines};
use crate::mesh_lines::{Origin, Owner, Path, Refused, Stage, drawn_once, run_length};
use crate::params::bad;
use crate::schema::silhouette::{DxfUnits, ExportViewSvgParams, SvgOutput, ViewSvgResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const CMD: &str = "file.export_view_svg";
const CONTRACT: TypedContract<ExportViewSvgParams> = TypedContract::new();
pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Export Current View as SVG", crate::checked!("file.export_view_svg", export))
    .icon("export")
    .noundo()
    .contract(&CONTRACT)
    .output(output_schema_for::<ViewSvgResult>)
    .params("camera: Camera (current view); hidden?: omit|dashed (default omit); tangent_edges?: bool (default true); stroke_width?: 0.01..10 mm (default 0.25); margin?: 0..1000 mm round the drawing (default 5); tolerance?: 0.0001..1 mm (how closely curves are followed, default 0.01); section?: [{origin, normal}] (up to 6 planes, as file.export_view_dxf's; default the session's Section Analysis); path?: .svg file (else returns svg text). Visible placed bodies and shown sketches' profile curves as paths of lines and cubic Béziers, mm at 1:1, no background, in groups with ids hidden, edges, outlines (of curved faces) and sketches; finished sketches are hidden behind bodies, the active sketch is drawn on top; perspective projected onto the camera target plane; no viewport crop or overlays.")];

/// A number in `range`, or `default` when it isn't given.
fn number(p: &Value, key: &str, range: std::ops::RangeInclusive<f64>, default: f64) -> Result<f64> {
    match p.get(key) {
        None => Ok(default),
        Some(v) => v.as_f64().filter(|v| range.contains(v)).ok_or_else(|| bad(CMD, format!("{key} must be {}..{} mm", range.start(), range.end()))),
    }
}

fn refused(e: Refused) -> String {
    match e {
        Refused::Cancelled => "SVG export cancelled".into(),
        e => refused_lines(e),
    }
}

fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let asked = Asked::read(CMD, s, p)?;
    let stroke_width = number(p, "stroke_width", 0.01..=10.0, 0.25)?;
    let margin = number(p, "margin", 0.0..=1000.0, 5.0)?;
    let Shown { drawing, stats, warnings, .. } = Shown::draw(CMD, s, &asked, true, refused)?;
    let writing = Stage::new("dxf_write", 1);
    let stop = || writing.check().map_err(|e| bad(CMD, refused(e)));
    stop()?;

    // The chords by what drew them, seen and hidden apart. The hidden ones are drawn first, so
    // that they lie under the others.
    let mut drawn: BTreeMap<(Layer, Option<Owner>), Vec<(Vec2, Vec2)>> = BTreeMap::new();
    let mut extent = 1.0_f64;
    for line in drawing.lines.into_iter().filter(|l| asked.dashed || !l.hidden) {
        extent = [line.a, line.b].iter().fold(extent, |e, p| e.max(p.x.abs()).max(p.y.abs()));
        let layer = match line.owner.map(|o| o.origin) {
            _ if line.hidden => Layer::Hidden,
            Some(Origin::Silhouette(_)) => Layer::Outlines,
            _ => Layer::Edges,
        };
        drawn.entry((layer, line.owner)).or_default().push((line.a, line.b));
    }
    let mut paths: BTreeMap<Layer, Vec<Vec<Seg2>>> = BTreeMap::new();
    let mut add = |layer: Layer, points: &[Vec2], closed: bool| {
        let curve = smooth_run(points, closed, asked.tolerance);
        if !curve.is_empty() {
            paths.entry(layer).or_default().push(curve);
        }
    };
    let reach = (asked.tolerance * 1e-2).max(extent * 1e-9);
    let mut runs = Vec::new();
    for ((layer, _), mut chords) in drawn {
        stop()?;
        arcs::snap(&mut chords, reach);
        chords.retain(|(a, b)| a != b);
        for mut run in connect(chords) {
            run.closed = run.points.len() > 3 && run.points.first() == run.points.last();
            runs.push((layer, run));
        }
    }
    // Two edges one behind the other draw one line. The whole curve stays, seen before hidden,
    // closed before open, long before short, and the other goes where it lies on that one.
    runs.sort_by_cached_key(|(layer, run)| (*layer == Layer::Hidden, !run.closed, std::cmp::Reverse((run_length(run) / reach) as u64)));
    let (layers, runs): (Vec<Layer>, Vec<Path>) = runs.into_iter().unzip();
    // Both follow the curve within the tolerance, each on its own.
    let once = drawn_once(&runs, asked.tolerance * 1.5, stop)?;
    for (layer, parts) in layers.into_iter().zip(once) {
        for part in parts {
            add(layer, &part.points, part.closed);
        }
    }
    for path in drawing.sketch.iter().filter(|path| asked.dashed || !path.hidden) {
        stop()?;
        add(if path.hidden { Layer::Hidden } else { Layer::Sketches }, &path.points, path.closed);
    }

    let count = |layer: Layer| paths.get(&layer).map_or(0, Vec::len);
    let [hidden, edges, outlines, sketches] = [Layer::Hidden, Layer::Edges, Layer::Outlines, Layer::Sketches].map(count);
    let groups: Vec<ViewSvgGroup> =
        paths.into_iter().map(|(layer, paths)| ViewSvgGroup { id: layer.id(), dashed: layer == Layer::Hidden, paths }).collect();
    let (svg, [width, height]) = solidcraft_io::write_view_svg(&groups, stroke_width, margin)?;
    stop()?;
    let projection = asked.projection();
    let output = match asked.write(&svg)? {
        Some(path) => SvgOutput::File { path },
        None => SvgOutput::Text { svg },
    };
    let reply = ViewSvgResult {
        edges,
        outlines,
        hidden,
        sketches,
        width,
        height,
        units: DxfUnits::Millimetres,
        tolerance: asked.tolerance,
        projection,
        stats,
        output,
        param_warnings: warnings,
    };
    serde_json::to_value(reply).map_err(|e| bad(CMD, e.to_string()))
}

/// The drawing's groups, the lowest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Layer {
    Hidden,
    Edges,
    Outlines,
    Sketches,
}

impl Layer {
    fn id(self) -> &'static str {
        match self {
            Layer::Hidden => "hidden",
            Layer::Edges => "edges",
            Layer::Outlines => "outlines",
            Layer::Sketches => "sketches",
        }
    }
}

#[cfg(test)]
#[path = "view_svg_tests.rs"]
mod tests;
