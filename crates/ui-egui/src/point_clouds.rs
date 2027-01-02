//! Point clouds (#5151): with the GPU viewport their points, segments and triangles are drawn in
//! the 3D pass (depth-tested with the model), coloured and filtered by the shaders; the CPU
//! viewport draws some of their points over its image.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use egui::{Painter, Shape};
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::point_cloud::{ColorBy, Keep, On, PLAIN, PointCloud, Source, VIEW_FILTERS, ViewKeep, byte};
use solidcraft_engine::doc::point_cloud_distribution::color_range_by;
use solidcraft_viewport_gpu::view::{Cell, CloudFilter, CloudStyle, ColorMode, FILTERS, GpuCloud, cloud_cell};

use crate::SolveApp;
use crate::browser::point_cloud_tracks::{Ask, Paint, Tracks};
use crate::viewport::Proj;

// The shaders apply as many filters as the rule for the points shown reads.
const _: () = assert!(FILTERS == VIEW_FILTERS);

/// Most points the CPU viewport draws of all clouds together.
const MAX_CPU_POINTS: usize = 100_000;

/// What a cloud's records are made from: they are made again only when one of these changes.
/// Its colour range, filter ranges and dot size are its style, read by the shaders.
#[derive(Clone, PartialEq)]
struct Key {
    data: Vec<usize>,
    len: usize,
    origin: [u64; 3],
    render_origin: [u64; 3],
    transform: [u64; 16],
    color_by: ColorBy,
    color: Option<[u32; 3]>,
    value: Option<String>,
    filtered: [Option<String>; FILTERS],
}

impl Key {
    fn of(c: &PointCloud, render_origin: cad_values::Vec3) -> Key {
        let mut data = vec![
            Arc::as_ptr(c.points.values()).cast::<f32>() as usize,
            Arc::as_ptr(&c.colors.0).cast::<u8>() as usize,
            Arc::as_ptr(&c.complex.segments.0).cast::<u32>() as usize,
            Arc::as_ptr(&c.complex.triangles.0).cast::<u32>() as usize,
        ];
        data.extend(c.complex.columns.iter().map(|k| Arc::as_ptr(&k.values.0).cast::<f32>() as usize));
        Key {
            data,
            len: c.len(),
            origin: [c.origin.x, c.origin.y, c.origin.z].map(f64::to_bits),
            render_origin: solidcraft_viewport_gpu::view::origin_bits(render_origin),
            transform: std::array::from_fn(|i| c.transform[i / 4][i % 4].to_bits()),
            color_by: c.color_by,
            color: c.color.map(|k| k.map(f32::to_bits)),
            value: c.colored_property().map(str::to_string),
            filtered: std::array::from_fn(|k| c.filters.get(k).map(|f| f.property.clone())),
        }
    }
}

/// Records of a cloud's dots, segments and triangles.
type Records = [Arc<Vec<u8>>; 3];

thread_local! {
    /// Records by cloud id: what they were made from, their version and bytes.
    static RECORDS: RefCell<HashMap<ObjectId, (Key, u64, Records)>> = RefCell::new(HashMap::new());
    static VERSION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// By cloud id, the values its coloured property takes over what is kept, worked out off the
    /// frame (one worker a cloud, so that each keeps its own geometry).
    static EXTENTS: RefCell<HashMap<ObjectId, Tracks>> = RefCell::new(HashMap::new());
}

/// The ramp's range of `c` as drawn ([`as_drawn`]): the one set, else, by a property, exactly
/// the values it takes over what the drawn filters keep. Worked out off the frame: until then,
/// the last answer, or the cloud's own bound.
pub(crate) fn color_range(ctx: &egui::Context, c: &PointCloud) -> Option<[f64; 2]> {
    color_range_by(c, |property, axis| {
        let ask = Ask {
            property: property.to_string(),
            span: axis,
            loupe: axis,
            bins: 1,
            paint: Paint::One,
            filters: c.filters.iter().take(FILTERS).cloned().collect(),
            changes_of: None,
        };
        EXTENTS.with(|e| e.borrow_mut().entry(c.id).or_default().answer(ctx, c, "extent", ask)).and_then(|a| a.extent)
    })
}

fn records(c: &PointCloud, render_origin: cad_values::Vec3) -> Records {
    let raw_world: Vec<cad_values::Vec3> = (0..c.len())
        .map(|i| {
            // Placed in double precision: the cloud's origin may be far from the design's.
            c.world_point(i).unwrap_or_default()
        })
        .collect();
    let world: Vec<[f32; 3]> = raw_world.iter().map(|w| solidcraft_viewport_gpu::view::at_origin(render_origin, *w)).collect();
    let plain = PLAIN.map(byte);
    let single = c.color.unwrap_or(PLAIN).map(byte);
    let own = |i: u32| match c.color_by {
        ColorBy::Single => single,
        ColorBy::File => c.colors.get(i as usize).unwrap_or(plain),
        ColorBy::Height | ColorBy::Property => plain,
    };
    // The coloured property, then the filtered ones.
    let names: [Option<&str>; 1 + FILTERS] =
        std::array::from_fn(|k| if k == 0 { c.colored_property() } else { c.filters.get(k - 1).map(|f| f.property.as_str()) });
    let complex = &c.complex;
    let width = complex.column("width", On::Segment).map(|k| &k.values.0[..]);
    let height = complex.column("height", On::Segment).map(|k| &k.values.0[..]);
    let mut out: [Vec<u8>; 3] = Default::default();
    let mut used = vec![false; c.len()];
    // Each point's one segment in and one segment out, when it has exactly one of each: a bead
    // runs through it, and its two segments meet there mitred.
    let (mut into, mut out_of) = (vec![None; c.len()], vec![None; c.len()]);
    for ends in complex.segments.0.as_chunks::<2>().0 {
        let [a, b] = ends.map(|i| i as usize);
        if let Some(slot) = out_of.get_mut(a) {
            *slot = if slot.is_none() { Some(Some(b)) } else { Some(None) };
        }
        if let Some(slot) = into.get_mut(b) {
            *slot = if slot.is_none() { Some(Some(a)) } else { Some(None) };
        }
    }
    let through = |links: &[Option<Option<usize>>], at: u32| links.get(at as usize).copied().flatten().flatten().and_then(|k| world.get(k).copied());
    for (kind, on, n) in [(1usize, On::Segment, 2usize), (2, On::Triangle, 3)] {
        let indices = if n == 2 { &complex.segments.0 } else { &complex.triangles.0 };
        let sources = names.map(|name| name.and_then(|n| c.source(n, on)));
        for (e, ids) in indices.chunks_exact(n).enumerate() {
            let at = |k: usize| ids.get(k.min(n - 1)).copied().unwrap_or(0);
            let corners = [at(0), at(1), at(2)];
            for i in corners {
                if let Some(u) = used.get_mut(i as usize) {
                    *u = true;
                }
            }
            let mut cell =
                Cell { corners: corners.map(|i| world.get(i as usize).copied().unwrap_or_default()), rgb: own(corners[0]), ..Default::default() };
            let values = sources.map(|s| {
                s.map(|s| match s {
                    Source::Coordinate(k) => corners.map(|i| {
                        let w = raw_world.get(i as usize).copied().unwrap_or_default();
                        [w.x, w.y, w.z].get(k).copied().unwrap_or(0.0) as f32
                    }),
                    Source::Corners(v) => corners.map(|i| v.get(i as usize).copied().unwrap_or(0.0)),
                    Source::Element(v) => [v.get(e).copied().unwrap_or(0.0); 3],
                })
            });
            if on == On::Segment {
                let [a, b] = [corners[0], corners[1]];
                // The point before `a` only when `a` is passed through, not where beads branch.
                let joined = |at: u32| matches!((into.get(at as usize), out_of.get(at as usize)), (Some(Some(Some(_))), Some(Some(Some(_)))));
                let before = through(&into, a).filter(|_| joined(a));
                let after = through(&out_of, b).filter(|_| joined(b));
                cell.neighbours = [before.unwrap_or(cell.corners[0]), after.unwrap_or(cell.corners[1])];
                cell.size = [width.and_then(|w| w.get(e)).copied().unwrap_or(0.0), height.and_then(|h| h.get(e)).copied().unwrap_or(0.0)];
            }
            fill(&mut cell, values);
            cloud_cell(&mut out[kind], &cell);
        }
    }
    // The points drawn as dots: those no segment or triangle ends on.
    let sources = names.map(|name| name.and_then(|n| c.source(n, On::Point)));
    for (i, p) in world.iter().enumerate() {
        if used.get(i).copied().unwrap_or(false) {
            continue;
        }
        let mut cell = Cell { corners: [*p; 3], rgb: own(i as u32), ..Default::default() };
        let values = sources.map(|s| {
            s.map(|s| match s {
                Source::Coordinate(k) => {
                    let w = raw_world.get(i).copied().unwrap_or_default();
                    [[w.x, w.y, w.z].get(k).copied().unwrap_or(0.0) as f32; 3]
                }
                Source::Corners(v) | Source::Element(v) => [v.get(i).copied().unwrap_or(0.0); 3],
            })
        });
        fill(&mut cell, values);
        cloud_cell(&mut out[0], &cell);
    }
    out.map(Arc::new)
}

/// The coloured value and the filtered values of a cell, where it has them.
fn fill(cell: &mut Cell, values: [Option<[f32; 3]>; 1 + FILTERS]) {
    let [value, filtered @ ..] = values;
    if let Some(v) = value {
        cell.value = v;
        cell.has |= 1 << FILTERS;
    }
    for (k, f) in filtered.into_iter().enumerate() {
        if let Some(f) = f {
            cell.filtered[k] = f;
            cell.has |= 1 << k;
        }
    }
}

/// The cloud as it is drawn now: a filter `playing` in the Edit Point Cloud card at its range
/// now, so that what follows from the filters (the ramp's automatic range) follows it too.
pub(crate) fn as_drawn(c: &PointCloud, playing: impl Fn(usize) -> Option<[f64; 2]>) -> std::borrow::Cow<'_, PointCloud> {
    let mut c = std::borrow::Cow::Borrowed(c);
    for k in 0..c.filters.len() {
        if let Some(range) = playing(k)
            && let Some(f) = c.to_mut().filters.get_mut(k)
        {
            f.keep = Keep::Range { range };
        }
    }
    c
}

/// How a cloud is coloured and which of its elements are shown, as the shaders read it; a filter
/// playing in the Edit Point Cloud card shows its range now.
fn style(ctx: &egui::Context, c: &PointCloud, playing: impl Fn(usize) -> Option<[f64; 2]>) -> CloudStyle {
    let c = as_drawn(c, playing);
    let property = c.colored_property();
    let mode = match (c.color_by, property) {
        (ColorBy::File | ColorBy::Single, _) | (_, None) => ColorMode::Own,
        (_, Some(name)) if c.complex.integer(name) => ColorMode::Palette,
        _ => ColorMode::Ramp,
    };
    let mut filters = [CloudFilter::Off; FILTERS];
    for (f, slot) in c.filters.iter().zip(filters.iter_mut()) {
        *slot = match c.view_keep(f) {
            ViewKeep::Range(range) => CloudFilter::Range(range),
            ViewKeep::Values { offset, mask } => CloudFilter::Values { offset, mask },
        };
    }
    let range = color_range(ctx, &c).unwrap_or([0.0, 1.0]).map(|v| v as f32);
    CloudStyle { mode, range, filters, point_size: c.point_size as f32 }
}

/// Let go of every cloud's records and extents: the design they are of is not shown any more.
pub(crate) fn forget() {
    EXTENTS.with_borrow_mut(HashMap::clear);
    RECORDS.with_borrow_mut(HashMap::clear);
}

/// The cloud's placement in the viewport, including the temporary Align Scan preview.
pub(crate) fn previewed<'a>(app: &SolveApp, cloud: &'a PointCloud) -> std::borrow::Cow<'a, PointCloud> {
    let Some(transform) = crate::dialogs_scan_align::preview_cloud_transform(app, cloud.id) else {
        return std::borrow::Cow::Borrowed(cloud);
    };
    let mut cloud = cloud.clone();
    cloud.transform = transform;
    std::borrow::Cow::Owned(cloud)
}

/// The shown point clouds as the GPU draws them.
pub fn gpu_clouds(app: &SolveApp, ctx: &egui::Context) -> Vec<GpuCloud> {
    let doc = &app.session.doc;
    let render_origin = crate::viewport::render_origin(app);
    EXTENTS.with(|e| e.borrow_mut().retain(|id, _| doc.point_clouds.iter().any(|c| c.id == *id)));
    RECORDS.with(|m| {
        let mut m = m.borrow_mut();
        m.retain(|id, _| doc.point_clouds.iter().any(|c| c.id == *id));
        solidcraft_engine::view::shown_point_clouds(&app.session)
            .map(|raw_c| {
                let c = previewed(app, raw_c);
                let key = Key::of(&c, render_origin);
                let (version, [dots, segments, triangles]) = match m.get(&c.id) {
                    Some((k, version, records)) if *k == key => (*version, records.clone()),
                    _ => {
                        let version = VERSION.with(|v| {
                            v.set(v.get() + 1);
                            v.get()
                        });
                        let records = records(&c, render_origin);
                        m.insert(c.id, (key, version, records.clone()));
                        (version, records)
                    }
                };
                let playing = |k: usize| app.tree.cloud_panel.as_ref().and_then(|p| p.playing(c.id, k));
                GpuCloud { id: c.id.bits(), version, dots, segments, triangles, style: style(ctx, &c, playing) }
            })
            .collect()
    })
}

/// CPU viewport only: some of each shown cloud's points over the rendered model.
pub fn show(app: &SolveApp, painter: &Painter, proj: &Proj) {
    if app.viewport.gpu.is_some() {
        return;
    }
    let clouds: Vec<&PointCloud> = solidcraft_engine::view::shown_point_clouds(&app.session).collect();
    let total: usize = clouds.iter().map(|c| c.len()).sum();
    if total == 0 {
        return;
    }
    let stride = total.div_ceil(MAX_CPU_POINTS).max(1);
    let mut shapes = Vec::new();
    for raw_c in clouds {
        let c = previewed(app, raw_c);
        let r = (c.point_size as f32 / painter.ctx().pixels_per_point() * 0.5).max(0.5);
        let shade = c.shade(color_range(painter.ctx(), &c));
        for i in (0..c.len()).step_by(stride) {
            let Some(p) = c.world_point(i) else { continue };
            let Some(q) = proj.to_screen(p) else { continue };
            shapes.push(Shape::rect_filled(egui::Rect::from_center_size(q, egui::vec2(r * 2.0, r * 2.0)), 0.0, crate::theme::model_color(shade(i))));
        }
    }
    painter.extend(shapes);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_are_made_again_only_when_the_cloud_changes_and_its_style_follows_it() {
        let mut h = crate::scenario::Harness::new();
        let dir = std::env::temp_dir().join(format!("solidcraft-ui-cloud-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("two.xyz");
        std::fs::write(&path, "0 0 0 255 0 0\n10 0 0 0 255 0\n").unwrap();
        let r = h.app.run("pointcloud.insert", serde_json::json!({"path": path.to_string_lossy(), "point_size": 3})).unwrap();
        let id = r["cloud"].as_u64().unwrap();
        h.app.run("browser.collapse_all", serde_json::json!({})).unwrap();
        assert!(!crate::browser::is_open(&h.app, "point_clouds", true));
        h.app.run("browser.expand_all", serde_json::json!({})).unwrap();
        assert!(crate::browser::is_open(&h.app, "point_clouds", true));
        let first = gpu_clouds(&h.app, &h.ctx);
        assert_eq!(first.len(), 1);
        let size = solidcraft_viewport_gpu::view::CELL_SIZE;
        assert_eq!((first[0].dots.len(), first[0].segments.len()), (2 * size, 0));
        // The second point: at x = 10, green.
        assert_eq!(&first[0].dots[size..size + 4], &10f32.to_le_bytes());
        assert_eq!(&first[0].dots[2 * size - 4..2 * size - 1], &[0, 255, 0]);
        assert_eq!(first[0].style.point_size, 3.0);
        assert_eq!(gpu_clouds(&h.app, &h.ctx)[0].version, first[0].version, "unchanged: the same records");
        h.app.run("pointcloud.edit", serde_json::json!({"cloud": id, "color": [0, 0, 1]})).unwrap();
        let blue = gpu_clouds(&h.app, &h.ctx);
        assert_ne!(blue[0].version, first[0].version);
        assert_eq!(&blue[0].dots[size - 4..size - 1], &[0, 0, 255]);
        // By height: a ramp over the range, the range a style alone.
        h.app.run("pointcloud.edit", serde_json::json!({"cloud": id, "color_by": "height", "height_range": [0, 1]})).unwrap();
        let ramp = gpu_clouds(&h.app, &h.ctx);
        assert_eq!((ramp[0].style.mode, ramp[0].style.range), (ColorMode::Ramp, [0.0, 1.0]));
        h.app.run("pointcloud.edit", serde_json::json!({"cloud": id, "height_range": [0, 2]})).unwrap();
        let wider = gpu_clouds(&h.app, &h.ctx);
        assert_eq!((wider[0].version, wider[0].style.range), (ramp[0].version, [0.0, 2.0]), "a new range uploads nothing");
        // Hidden, alone or with its folder: nothing drawn; the view frames it while shown.
        assert!(!solidcraft_engine::view::bounds(&h.app.session).unwrap().is_empty());
        let first_bounds = crate::viewport::model_bounds(&h.app);
        assert!(!first_bounds.is_empty());
        assert_eq!(crate::viewport::model_bounds(&h.app), first_bounds, "cached sketch bounds keep the point cloud extent");
        h.app.run("pointcloud.edit", serde_json::json!({"cloud": id, "visible": false})).unwrap();
        assert!(gpu_clouds(&h.app, &h.ctx).is_empty());
        assert!(solidcraft_engine::view::bounds(&h.app.session).unwrap().is_empty());
        assert!(crate::viewport::model_bounds(&h.app).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_view_draws_what_the_rule_for_shown_points_keeps() {
        let mut h = crate::scenario::Harness::new();
        let dir = std::env::temp_dir().join(format!("solidcraft-ui-cloud-shown-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.ply");
        let ply = "ply\nformat ascii 1.0\ncomment role: -1 none, 0 wall, 30 roof, 31 door\nelement vertex 2\nproperty float x\nproperty float y\n\
                   property float z\nproperty int role\nend_header\n0 0 0 30\n0.1 0 0 31\n";
        std::fs::write(&path, ply).unwrap();
        let id = h.app.run("pointcloud.insert", serde_json::json!({"path": path.to_string_lossy()})).unwrap()["cloud"].as_u64().unwrap();
        let filters = serde_json::json!([{"property": "x", "range": [0, 0.1]}, {"property": "role", "values": [0, 30, 31]}]);
        h.app.run("pointcloud.edit", serde_json::json!({"cloud": id, "filters": filters})).unwrap();
        let drawn = gpu_clouds(&h.app, &h.ctx)[0].style.filters;
        let labels = CloudFilter::Values { offset: -1, mask: 1 << 1 | 1 << 31 };
        assert_eq!(drawn, [CloudFilter::Range([0.0, 0.1]), labels, CloudFilter::Off, CloudFilter::Off]);
        // Both points lie within the limits as drawn; 31 is one past the values the view can show.
        let c = &h.app.session.doc.point_clouds[0];
        let shown = c.view_filter();
        assert_eq!([0, 1].map(|i| shown.keeps(i, c.world_point(i).unwrap())), [true, false]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_automatic_range_is_what_is_kept_and_follows_a_playing_filter() {
        let mut h = crate::scenario::Harness::new();
        let dir = std::env::temp_dir().join(format!("solidcraft-ui-cloud-play-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.ply");
        // One segment, x and t both running 0 to 10 along it.
        let ply = "ply\nformat ascii 1.0\nelement vertex 2\nproperty float x\nproperty float y\nproperty float z\nproperty float t\n\
                   element edge 1\nproperty int vertex1\nproperty int vertex2\nend_header\n0 0 0 0\n10 0 0 10\n0 1\n";
        std::fs::write(&path, ply).unwrap();
        let id = h.app.run("pointcloud.insert", serde_json::json!({"path": path.to_string_lossy()})).unwrap()["cloud"].as_u64().unwrap();
        // Filtered by x, not by t: the range is what is kept of t, 2 to 4, once worked out.
        h.app.run("pointcloud.edit", serde_json::json!({"cloud": id, "color_by": "t", "filters": [{"property": "x", "range": [2, 4]}]})).unwrap();
        let range = |h: &crate::scenario::Harness, playing: Option<[f64; 2]>| style(&h.ctx, &h.app.session.doc.point_clouds[0], |_| playing).range;
        let settle = |h: &crate::scenario::Harness, playing: Option<[f64; 2]>, want: [f32; 2]| {
            (0..500).any(|_| {
                let ok = range(h, playing) == want;
                if !ok {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                ok
            })
        };
        assert!(settle(&h, None, [2.0, 4.0]), "{:?}", range(&h, None));
        // Played on to 8, the filter is drawn there, and the range follows it.
        assert!(settle(&h, Some([2.0, 8.0]), [2.0, 8.0]), "{:?}", range(&h, Some([2.0, 8.0])));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn coordinate_attributes_stay_in_world_space_when_rebased() {
        let mut h = crate::scenario::Harness::new();
        let dir = std::env::temp_dir().join(format!("solidcraft-ui-cloud-far-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("far.ply");
        let ply = "ply\nformat ascii 1.0\nelement vertex 2\nproperty float x\nproperty float y\nproperty float z\n\
                   element edge 1\nproperty int vertex1\nproperty int vertex2\nend_header\n0 0 50000.125\n0.5 0 50000.25\n0 1\n";
        std::fs::write(&path, ply).unwrap();
        let id = h.app.run("pointcloud.insert", serde_json::json!({"path": path.to_string_lossy()})).unwrap()["cloud"].as_u64().unwrap();
        h.app
            .run("pointcloud.edit", serde_json::json!({"cloud": id, "color_by": "z", "filters": [{"property": "z", "range": [50000, 50000.5]}]}))
            .unwrap();
        let origin = cad_values::Vec3::new(0.0, 0.0, 50_000.0);
        let recs = records(&h.app.session.doc.point_clouds[0], origin);
        let read_f32 = |buf: &[u8], off: usize| f32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]);
        // Segment record: corner 0 position z is rebased to 0.125, while colored value (at offset 60)
        // and filter 0 value (at offset 72) stay in world space (50000.125).
        let seg = &recs[1];
        assert!((read_f32(seg, 8) - 0.125).abs() < 1e-6, "position z should be rebased");
        let mut filtered = [[0.0; 3]; FILTERS];
        filtered[0] = [50000.125, 50000.25, 50000.25];
        let cell = Cell { value: [50000.125, 50000.25, 50000.25], filtered, has: (1 << FILTERS) | 1, ..Cell::default() };
        let mut probe = Vec::new();
        cloud_cell(&mut probe, &cell);
        assert_eq!(&seg[60..84], &probe[60..84], "colored and filtered z coordinates must remain in world space");
        let _ = std::fs::remove_dir_all(dir);
    }
}
