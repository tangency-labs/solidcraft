//! Point clouds (#5151): with the GPU viewport their points, segments and triangles are drawn in
//! the 3D pass (depth-tested with the model), coloured and filtered by the shaders; the CPU
//! viewport draws some of their points over its image.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use egui::{Painter, Shape};
use solidcraft_engine::doc::Mat;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::point_cloud::{ColorBy, Keep, On, PLAIN, PointCloud, Source, TrimBox, VIEW_FILTERS, ViewKeep, byte};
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
    transform: [u64; 16],
    color_by: ColorBy,
    color: Option<[u32; 3]>,
    value: Option<String>,
    filtered: [Option<String>; FILTERS],
}

impl Key {
    fn of(c: &PointCloud) -> Key {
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
            trim: c.trim,
            changes_of: None,
        };
        EXTENTS.with(|e| e.borrow_mut().entry(c.id).or_default().answer(ctx, c, "extent", ask)).and_then(|a| a.extent)
    })
}

/// The design point a cloud's records are given from: its origin, placed. Each record's points
/// are offsets from it ([`records`]), and the shaders add it back to draw them.
fn anchor(c: &PointCloud) -> cad_values::Vec3 {
    solidcraft_engine::doc::apply_point(&c.transform, c.origin)
}

fn records(c: &PointCloud) -> Records {
    let from = anchor(c);
    let world: Vec<[f32; 3]> = (0..c.len())
        .map(|i| {
            // Placed and taken from the anchor in double precision, then rounded: the cloud's
            // origin may be far from the design's, and the trim box is cut on these offsets, so
            // a point far out is kept or left out as exactly as one near the design's origin.
            let w = c.world_point(i).unwrap_or_default() - from;
            [w.x as f32, w.y as f32, w.z as f32]
        })
        .collect();
    // The values of x, y and z are the design's, not the offsets above: the colour range and the
    // filters' ranges are in design coordinates.
    let coordinate = |i: usize, k: usize| {
        let w = c.world_point(i).unwrap_or_default();
        [w.x as f32, w.y as f32, w.z as f32][k]
    };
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
                    Source::Coordinate(k) => corners.map(|i| coordinate(i as usize, k)),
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
                Source::Coordinate(k) => [coordinate(i, k); 3],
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
/// now, and its trim box where a drag in its design `doc` (the session's uid) has it, so that what
/// follows from them (the ramp's automatic range) follows them too.
pub(crate) fn as_drawn(c: &PointCloud, doc: u64, playing: impl Fn(usize) -> Option<[f64; 2]>) -> std::borrow::Cow<'_, PointCloud> {
    let mut c = std::borrow::Cow::Borrowed(c);
    if let Some(t) = crate::cloud_trim::live(doc, c.id)
        && c.trim != Some(t)
    {
        c.to_mut().trim = Some(t);
    }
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
fn style(ctx: &egui::Context, c: &PointCloud, doc: u64, playing: impl Fn(usize) -> Option<[f64; 2]>) -> CloudStyle {
    let c = as_drawn(c, doc, playing);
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
    let from = anchor(&c);
    let trim = c.trim.and_then(|t| trim_rows(&c.trim_room(t), &c.transform, from));
    CloudStyle { mode, range, filters, point_size: c.point_size as f32, trim, anchor: [from.x as f32, from.y as f32, from.z as f32], slab: None }
}

/// The rows of the map from a point as a cloud's records give it (its offset from `anchor`, the
/// cloud's origin placed, [`records`]) to the box `t`'s own coordinates, which run from -1 to 1
/// across it, for a cloud placed by the rigid move `m` (the box is in the cloud's placement).
/// Worked out from the anchor in double precision: a cloud placed far from the design's origin is
/// cut as exactly as one near it, and the box is not widened by how far it was moved. `None`, and
/// the whole cloud shown, when the box or the move is not finite.
fn trim_rows(t: &TrimBox, m: &Mat, anchor: cad_values::Vec3) -> Option<[[f32; 4]; 3]> {
    // The view maps each offset, rounded to single precision, in single precision: each side has
    // room for that rounding, so a point on a side is drawn as the CPU keeps it.
    let axes = std::array::from_fn(|k| [m[k][0], m[k][1], m[k][2]]);
    let origin = [m[3][0], m[3][1], m[3][2]];
    let from = [anchor.x, anchor.y, anchor.z];
    let rows = cad_geom::vector::box_rows(axes, origin, t.min, t.max, from, 4.0 * f64::from(f32::EPSILON))?;
    Some(rows.map(|row| row.map(|v| v as f32)))
}

/// Let go of every cloud's records and extents: the design they are of is not shown any more.
pub(crate) fn forget() {
    EXTENTS.with_borrow_mut(HashMap::clear);
    RECORDS.with_borrow_mut(HashMap::clear);
}

/// The slab every shown cloud is cut to while a plane sketch is edited with the Sketch
/// Palette's Point Cloud Slab on (#8809): the sketch plane and how far either side of it points
/// are kept, mm. `None` with no plane sketch open, the slab off or its distance not a positive
/// length.
pub(crate) fn sketch_slab(app: &SolveApp) -> Option<(cad_values::Plane, f64)> {
    let half = app.preferences.sketch_point_cloud_slab_mm;
    if !app.preferences.sketch_point_cloud_slab || !(half.is_finite() && half > 0.0) {
        return None;
    }
    let id = app.session.active_sketch?;
    let state = crate::open_meshing::session_world(&app.session);
    let ss = state.sketch(id)?;
    (!ss.sketch.view.three_d).then_some((ss.plane, half))
}

/// The row the shaders cut a cloud to the sketch slab with, for records given from `anchor`
/// ([`records`]).
fn slab_row(plane: &cad_values::Plane, half: f64, anchor: cad_values::Vec3) -> Option<[f32; 4]> {
    cad_geom::plane_geom::slab_row(plane, half, anchor).map(|row| row.map(|v| v as f32))
}

/// Whether the sketch slab `slab` ([`sketch_slab`]) leaves point `i` of `c` out.
pub(crate) fn outside_slab(c: &PointCloud, i: usize, slab: Option<&(cad_values::Plane, f64)>) -> bool {
    slab.is_some_and(|(plane, half)| solidcraft_engine::point_cloud_pick::project_cloud_point(c, i, plane).is_none_or(|p| p.off_plane.abs() > *half))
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
    let slab = sketch_slab(app);
    EXTENTS.with(|e| e.borrow_mut().retain(|id, _| doc.point_clouds.iter().any(|c| c.id == *id)));
    RECORDS.with(|m| {
        let mut m = m.borrow_mut();
        m.retain(|id, _| doc.point_clouds.iter().any(|c| c.id == *id));
        solidcraft_engine::view::shown_point_clouds(&app.session)
            .map(|raw_c| {
                let c = previewed(app, raw_c);
                let key = Key::of(&c);
                let (version, [dots, segments, triangles]) = match m.get(&c.id) {
                    Some((k, version, records)) if *k == key => (*version, records.clone()),
                    _ => {
                        let version = VERSION.with(|v| {
                            v.set(v.get() + 1);
                            v.get()
                        });
                        let records = records(&c);
                        m.insert(c.id, (key, version, records.clone()));
                        (version, records)
                    }
                };
                let playing = |k: usize| app.tree.cloud_panel.as_ref().and_then(|p| p.playing(c.id, k));
                // The slab's row maps the records' points, offsets from this cloud's anchor: worked
                // out from it in double precision, so the slab cuts a cloud far from the design's
                // origin as exactly as one near it, at the width asked.
                let slab = slab.as_ref().and_then(|(plane, half)| slab_row(plane, *half, anchor(&c)));
                let style = CloudStyle { slab, ..style(ctx, &c, app.session.uid, playing) };
                GpuCloud { id: c.id.bits(), version, dots, segments, triangles, style }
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
    let slab = sketch_slab(app);
    let mut shapes = Vec::new();
    for raw_c in clouds {
        let placed = previewed(app, raw_c);
        let drawn = as_drawn(&placed, app.session.uid, |_| None);
        let c: &PointCloud = &drawn;
        let r = (c.point_size as f32 / painter.ctx().pixels_per_point() * 0.5).max(0.5);
        let shade = c.shade(color_range(painter.ctx(), c));
        for i in (0..c.len()).step_by(stride) {
            if c.trimmed_away(i) || outside_slab(c, i, slab.as_ref()) {
                continue;
            }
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

    /// The trim box [-0.5, 0.5]³ about a cloud's origin, the cloud placed at the design's origin
    /// and moved 1e6 mm along X: either way the shaders keep what the CPU keeps, the points on a
    /// side (x = ±0.5) shown and the one at x = 0.75 left out. The move must not widen the box.
    #[test]
    fn the_trim_box_is_cut_as_exactly_far_from_the_design_origin_as_near_it() {
        let mut h = crate::scenario::Harness::new();
        let dir = std::env::temp_dir().join(format!("solidcraft-ui-cloud-trim-far-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("line.xyz");
        std::fs::write(&path, "0 0 0\n0.5 0 0\n0.75 0 0\n-0.5 0 0\n0.25 0.5 -0.5\n").unwrap();
        h.app.run("pointcloud.insert", serde_json::json!({"path": path.to_string_lossy()})).unwrap();
        let size = solidcraft_viewport_gpu::view::CELL_SIZE;
        for along in [0.0, 1e6] {
            let mut c = h.app.session.doc.point_clouds[0].clone();
            c.transform[3][0] = along;
            c.trim = Some(TrimBox { min: [-0.5; 3], max: [0.5; 3] });
            let [dots, _, _] = records(&c);
            let rows = style(&h.ctx, &c, h.app.session.uid, |_| None).trim.unwrap();
            for i in 0..c.len() {
                // As the shader reads the record: its point, then each row of the box in single precision.
                let cell = &dots[i * size..(i + 1) * size];
                let p: [f32; 3] = std::array::from_fn(|k| f32::from_le_bytes(cell[4 * k..4 * k + 4].try_into().unwrap()));
                let shown = rows.iter().all(|r| (r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3]).abs() <= 1.0);
                assert_eq!(shown, !c.trimmed_away(i), "point {i} moved {along}: {p:?} against {rows:?}");
            }
            assert!(c.trimmed_away(2) && !c.trimmed_away(1) && !c.trimmed_away(3) && !c.trimmed_away(4), "moved {along}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The sketch slab's row (#8809) as the shaders read it, against the CPU's slab, for a cloud
    /// far from the design's origin and the same cloud near it. A sample on a plane at
    /// z = 1e6 + 0.04 is shown by a slab 0.01 either side, and a sample 0.02 mm beside a plane at
    /// x = 1e6 + 0.02 is not, as at 0.04 and 0.02: the records' points and the row are taken from
    /// the cloud's anchor, so neither the sample nor the plane is rounded at 1e6 mm, and the slab
    /// keeps its width.
    #[test]
    fn the_sketch_slab_cuts_a_cloud_far_from_the_design_origin_as_near_it() {
        use cad_values::{Plane, Vec3};
        let mut h = crate::scenario::Harness::new();
        let dir = std::env::temp_dir().join(format!("solidcraft-ui-cloud-slab-far-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("one.xyz");
        std::fs::write(&path, "0 0 0\n").unwrap();
        h.app.run("pointcloud.insert", serde_json::json!({"path": path.to_string_lossy()})).unwrap();
        let half = 0.01;
        for far in [0.0, 1e6] {
            // (the sample, the plane through it or beside it, whether the slab shows the sample)
            let level = Plane { origin: Vec3::new(0.0, 0.0, far + 0.04), x: Vec3::X, y: Vec3::Y };
            let upright = Plane { origin: Vec3::new(far + 0.02, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
            for (sample, plane, shown) in [(Vec3::new(0.0, 0.0, far + 0.04), level, true), (Vec3::new(far, 0.0, 0.0), upright, false)] {
                let mut c = h.app.session.doc.point_clouds[0].clone();
                c.origin = sample;
                assert_eq!(!outside_slab(&c, 0, Some(&(plane, half))), shown, "the CPU's slab, {far} out: {sample:?}");
                let [dots, _, _] = records(&c);
                let row = slab_row(&plane, half, anchor(&c)).unwrap();
                let p: [f32; 3] = std::array::from_fn(|k| f32::from_le_bytes(dots[4 * k..4 * k + 4].try_into().unwrap()));
                let gpu = (row[0] * p[0] + row[1] * p[1] + row[2] * p[2] + row[3]).abs() <= 1.0;
                assert_eq!(gpu, shown, "the shaders' slab, {far} out: {sample:?}, {p:?} against {row:?}");
            }
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A cloud whose first point, its records' anchor, is at (7, 0, 100): by Height and filtered
    /// by z and x, the values in the records are the design's coordinates, as the ranges are, for
    /// the dot at z = 100 and for the segment from z = 104 to 110.
    #[test]
    fn coordinate_values_are_the_designs_for_a_cloud_that_starts_away_from_zero() {
        let mut h = crate::scenario::Harness::new();
        let dir = std::env::temp_dir().join(format!("solidcraft-ui-cloud-height-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("high.ply");
        let ply = "ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\n\
                   element edge 1\nproperty int vertex1\nproperty int vertex2\nend_header\n7 0 100\n17 0 104\n27 0 110\n1 2\n";
        std::fs::write(&path, ply).unwrap();
        let id = h.app.run("pointcloud.insert", serde_json::json!({"path": path.to_string_lossy()})).unwrap()["cloud"].as_u64().unwrap();
        let filters = serde_json::json!([{"property": "z", "range": [100, 110]}, {"property": "x", "range": [0, 30]}]);
        h.app.run("pointcloud.edit", serde_json::json!({"cloud": id, "color_by": "height", "height_range": [100, 110], "filters": filters})).unwrap();
        let c = &h.app.session.doc.point_clouds[0];
        assert_eq!(anchor(c), cad_values::Vec3::new(7.0, 0.0, 100.0));
        let style = style(&h.ctx, c, h.app.session.uid, |_| None);
        assert_eq!((style.mode, style.range), (ColorMode::Ramp, [100.0, 110.0]));
        assert!(matches!(style.filters[0], CloudFilter::Range([100.0, 110.0])));
        let [dots, segments, _] = records(c);
        let size = solidcraft_viewport_gpu::view::CELL_SIZE;
        assert_eq!((dots.len(), segments.len()), (size, size));
        // A record: three corners and two neighbours (15 floats), then three floats each of the
        // coloured value and of each filter's.
        let three = |cell: &[u8], at: usize| -> [f32; 3] {
            std::array::from_fn(|k| f32::from_le_bytes(cell[4 * (at + k)..4 * (at + k) + 4].try_into().unwrap()))
        };
        for (cell, z, x) in [(&dots, [100.0; 3], [7.0; 3]), (&segments, [104.0, 110.0, 110.0], [17.0, 27.0, 27.0])] {
            assert_eq!(three(cell, 15), z, "coloured by height");
            assert_eq!(three(cell, 18), z, "filtered by z");
            assert_eq!(three(cell, 21), x, "filtered by x");
        }
        // The points themselves stay offsets from the anchor.
        assert_eq!((three(&dots, 0), three(&segments, 0)), ([0.0; 3], [10.0, 0.0, 4.0]));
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
        let range = |h: &crate::scenario::Harness, playing: Option<[f64; 2]>| {
            style(&h.ctx, &h.app.session.doc.point_clouds[0], h.app.session.uid, |_| playing).range
        };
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
}
