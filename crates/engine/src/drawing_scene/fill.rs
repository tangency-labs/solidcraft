//! Pure paper emission of resolved drawing-owned fills (W38d).
//! D6 clips hatch centre-lines and dot centres; explicit physical pen width
//! paints lines and filled circular dots. No zero becomes a degenerate stroke.

use cad_values::{Seg2, Vec2};
use solidcraft_doc::drawing::{Drawing, FillPaint, ResolvedSketchFill};
use solidcraft_doc::ids;
use solidcraft_geom::paper::{GridItem, Group, Item, MAX_RECORDS, ObjectKind, Piece, Scene};
use solidcraft_kernel::hatch::Mark;

use crate::Result;

fn dot_item(at: Vec2, width: f64) -> std::result::Result<Item, String> {
    let region = solidcraft_kernel::hatch::dot_region(at, width)
        .ok_or_else(|| "pen width cannot represent a finite positive filled disk at the dot centre".to_string())?;
    let item = Item::Fill { region };
    let scene = Scene::new(Vec2::new(1.0, 1.0), vec![Group { object: 1, kind: ObjectKind::Fill, items: vec![item.clone()] }]);
    let prepared = scene.prepare().map_err(|error| format!("dot disk: {error}"))?;
    // Every paper writer's grid, as io lists them. Refuse precision loss here
    // while the item is still known to be a hatch dot.
    let grids = solidcraft_io::paper::writer_grids().map_err(|error| format!("dot disk: {error}"))?;
    for grid in grids {
        let on = prepared.on_grid(grid).map_err(|error| format!("dot disk on {} steps/mm: {error}", grid.per_mm()))?;
        let survives = on.report.pieces_merged == 0
            && on.groups.first().is_some_and(|group| match group.items.as_slice() {
                [GridItem::Fill { loops }] => match loops.as_slice() {
                    [path] => {
                        path.closed
                            && path.pieces.len() == 4
                            && path.pieces.iter().all(|piece| matches!(piece, Piece::Arc { radius, .. } if *radius > 0))
                            && path.pieces.last().is_some_and(|piece| piece.to() == path.start)
                    }
                    _ => false,
                },
                _ => false,
            });
        if !survives {
            return Err(format!("dot disk cannot survive the {} steps/mm grid without merged or empty geometry", grid.per_mm()));
        }
    }
    Ok(item)
}
use crate::params::bad;

pub fn paper_group(drawing: &Drawing, resolved: &ResolvedSketchFill) -> Result<Group> {
    let error = |message: String| {
        bad(
            super::CMD,
            format!(
                "drawing {} sheet {} sketch {} fill {}: {message}",
                ids::encode(resolved.drawing),
                ids::encode(resolved.sheet),
                ids::encode(resolved.sketch),
                ids::encode(resolved.id)
            ),
        )
    };
    drawing.validate().map_err(|e| error(e.to_string()))?;
    if drawing.id != resolved.drawing
        || !drawing.sheet_fill(resolved.id).is_some_and(|fill| fill.sketch == resolved.sketch && fill.paint == resolved.paint)
        || !drawing.sheet_sketch(resolved.sketch).is_some_and(|sketch| drawing.sketch_sheet(sketch) == Some(resolved.sheet))
    {
        return Err(error("resolved fill owner or paint differs from its drawing record".into()));
    }
    let mut group = Group { object: resolved.id, kind: ObjectKind::Fill, items: Vec::new() };
    match &resolved.paint {
        FillPaint::Solid => group.items.push(Item::Fill { region: resolved.region.clone() }),
        FillPaint::Hatch { pattern, pen_width_mm } => {
            let pattern = drawing.hatch_pattern(*pattern).ok_or_else(|| error("pattern snapshot does not exist".into()))?;
            // Try exact arc/line clipping first; if it refuses an uncertain contact, fall back to
            // the flattened outline so a doubtful corner never prevents a sheet fill from drawing.
            let mut segs = resolved.region.loops().flat_map(|ring| &ring.segs);
            let first_is_line = segs.next().is_some_and(|seg| matches!(seg, Seg2::Line { .. }));
            let mixed = segs.any(|seg| matches!(seg, Seg2::Line { .. }) != first_is_line);
            let followed = mixed.then(|| crate::drawing_view::polygonal(&resolved.region));
            let marks = pattern
                .pattern
                .marks(followed.as_ref().unwrap_or(&resolved.region))
                .or_else(|_| pattern.pattern.marks(&crate::drawing_view::flattened(&resolved.region)))
                .map_err(|e| error(e.to_string()))?;
            // Count the complete result before growing paper item storage. D6's
            // 40,000-mark cap does not by itself bound four-record filled dots.
            let records = marks.iter().try_fold(1usize, |count, mark| {
                let more = match mark {
                    Mark::Line { .. } => 2,
                    Mark::Dot { .. } => 4,
                };
                count
                    .checked_add(more)
                    .filter(|n| *n <= MAX_RECORDS)
                    .ok_or_else(|| error(format!("expanded hatch exceeds {MAX_RECORDS} paper records")))
            })?;
            if records > MAX_RECORDS {
                return Err(error(format!("expanded hatch exceeds {MAX_RECORDS} paper records")));
            }
            group.items.try_reserve_exact(marks.len()).map_err(|_| error("cannot allocate bounded hatch items".into()))?;
            for mark in marks {
                group.items.push(match mark {
                    Mark::Line { a, b } => Item::Stroke { path: vec![Seg2::Line { a, b }], closed: false, width_mm: *pen_width_mm, pattern: None },
                    Mark::Dot { at } => dot_item(at, *pen_width_mm).map_err(error)?,
                });
            }
        }
    }
    if group.records() > MAX_RECORDS {
        return Err(error(format!("fill exceeds {MAX_RECORDS} paper records")));
    }
    Scene::new(Vec2::new(1.0, 1.0), vec![group.clone()]).validate().map_err(|e| error(e.to_string()))?;
    Ok(group)
}

#[cfg(test)]
mod tests {
    use cad_values::{Seg2, Vec2};
    use serde_json::json;
    use solidcraft_doc::ids;
    use solidcraft_geom::Vec2Geom;
    use solidcraft_geom::paper::Item;

    fn run_sketch_fill(draw: impl FnOnce(&mut crate::Session), pat_source: &str) -> Vec<(Vec2, Vec2)> {
        let mut s = crate::Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let created = s.execute("drawing.create", &json!({"name": "FillTest", "standard_views": false})).unwrap();
        let sheet = created["sheets"][0]["id"].clone();
        let sk = s.execute("drawing.sketch.create", &json!({"owner": sheet})).unwrap();
        let sketch = sk["sketch"].clone();
        draw(&mut s);
        s.execute("sketch.finish", &json!({})).unwrap();
        let profiles = s.execute("drawing.fill.profiles", &json!({"sketch": sketch})).unwrap();
        let boundary = profiles["fill_profiles"]["boundaries"][0].clone();
        let imported = s.execute("drawing.pattern.import", &json!({"kind": "pat", "source": pat_source})).unwrap();
        let pattern = imported["patterns"][0]["id"].clone();
        let filled = s
            .execute(
                "drawing.sketch.fill",
                &json!({"sketch": sketch, "boundary": boundary, "paint": {"kind": "hatch", "pattern": pattern, "pen_width_mm": 0.25}}),
            )
            .unwrap();
        let fill_id = ids::decode(filled["fills"][0]["fill"].as_str().unwrap()).unwrap();
        let owner = s.drawing("FillTest").unwrap().clone();
        let built = crate::drawing_scene::build(&s, &owner, owner.sheets[0].id).unwrap();
        let group = built.scene.groups.iter().find(|g| g.object == fill_id).expect("fill group present");
        group
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Stroke { path, .. } => match path.as_slice() {
                    [Seg2::Line { a, b }] => Some((*a, *b)),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    #[test]
    fn rounded_rectangle_with_circle_hole_and_half_circle_sheet_fills_verify_strokes() {
        // Shape 1: Rounded rectangle (20,20)..(100,80) with corner radius 5 and a circular
        // hole of radius 8 about (60,50); level lines 5 mm apart (0,0,0,0,5).
        let s1 = run_sketch_fill(
            |s| {
                s.execute("sketch.line", &json!({"points": [[25, 20], [95, 20]], "connect": false})).unwrap();
                s.execute("sketch.arc.center_point", &json!({"center": [95, 25], "start": [95, 20], "sweep": 90, "connect": false})).unwrap();
                s.execute("sketch.line", &json!({"points": [[100, 25], [100, 75]], "connect": false})).unwrap();
                s.execute("sketch.arc.center_point", &json!({"center": [95, 75], "start": [100, 75], "sweep": 90, "connect": false})).unwrap();
                s.execute("sketch.line", &json!({"points": [[95, 80], [25, 80]], "connect": false})).unwrap();
                s.execute("sketch.arc.center_point", &json!({"center": [25, 75], "start": [25, 80], "sweep": 90, "connect": false})).unwrap();
                s.execute("sketch.line", &json!({"points": [[20, 75], [20, 25]], "connect": false})).unwrap();
                s.execute("sketch.arc.center_point", &json!({"center": [25, 25], "start": [20, 25], "sweep": 90, "connect": false})).unwrap();
                s.execute("sketch.circle.center", &json!({"center": [60, 50], "radius": 8, "connect": false})).unwrap();
            },
            "*LEVEL,Level lines\n0,0,0,0,5\n\n",
        );
        // 11 interior level lines (y = 25..75 step 5); y = 45, 50, 55 split around the r=8 hole -> 14 strokes.
        assert_eq!(s1.len(), 14, "expected 14 level strokes on rounded rectangle with circle hole, got {}", s1.len());
        let hole_c = Vec2::new(60.0, 50.0);
        for &(a, b) in &s1 {
            assert!((a.y - b.y).abs() < 1e-9, "level stroke must be horizontal: {a:?}->{b:?}");
            let mid = (a + b) * 0.5;
            assert!(mid.x > 20.0 && mid.x < 100.0 && mid.y > 20.0 && mid.y < 80.0);
            assert!(mid.dist(hole_c) > 8.0, "stroke midpoint {mid:?} entered circle hole");
        }
        let y50_hits_hole = s1.iter().any(|&(a, b)| (a.y - 50.0).abs() < 1e-9 && (a.x - 20.0).abs() < 1e-6 && (b.x - 52.0).abs() < 1e-6)
            && s1.iter().any(|&(a, b)| (a.y - 50.0).abs() < 1e-9 && (a.x - 68.0).abs() < 1e-6 && (b.x - 100.0).abs() < 1e-6);
        assert!(y50_hits_hole, "expected y=50 strokes [20,52] and [68,100], got {s1:?}");

        // Shape 2: Half circle r=10 about (60,50) from (50,50) through (60,40) to (70,50),
        // closed by straight line; 45 deg lines 2 mm and 3.175 mm apart.
        let hc_center = Vec2::new(60.0, 50.0);
        for (pat, expected_min) in [("*DIAG2,Diag 2mm\n45,0,0,0,2\n\n", 8usize), ("*DIAG3175,Diag 3.175mm\n45,0,0,0,3.175\n\n", 5usize)] {
            let s2 = run_sketch_fill(
                |s| {
                    s.execute("sketch.arc.three_point", &json!({"start": [50, 50], "through": [60, 40], "end": [70, 50], "connect": false})).unwrap();
                    s.execute("sketch.line", &json!({"points": [[70, 50], [50, 50]], "connect": false})).unwrap();
                },
                pat,
            );
            assert!(s2.len() >= expected_min, "expected >={expected_min} strokes on half circle, got {}", s2.len());
            for &(a, b) in &s2 {
                let mid = (a + b) * 0.5;
                assert!(mid.y <= 50.0 + 1e-9 && mid.dist(hc_center) <= 10.0 + 1e-9, "stroke midpoint {mid:?} outside half circle");
                for pt in [a, b] {
                    let on_flat = (pt.y - 50.0).abs() <= 1e-6 && pt.x >= 50.0 - 1e-6 && pt.x <= 70.0 + 1e-6;
                    let on_arc = pt.y <= 50.0 + 1e-6 && (pt.dist(hc_center) - 10.0).abs() <= 1e-6;
                    assert!(on_flat || on_arc, "stroke endpoint {pt:?} not on exact half-circle boundary");
                }
            }
        }
    }
}
