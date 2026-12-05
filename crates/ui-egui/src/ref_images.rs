//! Canvases and decals: the design's reference images. With the GPU viewport they are textured
//! quads in the 3D pass (the model hides them); the CPU viewport draws them over its image.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use egui::{Color32, Mesh, Shape, TextureHandle, TextureId, pos2};
use solidcore_record::Vec3;
use solidcraft_engine::doc::{blob::Blob, canvas::Canvas};

use crate::SolveApp;
use crate::gpu::GpuImage;
use crate::viewport::Proj;

/// Largest texture side; bigger images are scaled down for display.
const MAX_SIDE: u32 = 2048;
/// Grid cells per side, so perspective views bend the image only slightly (CPU path).
const CELLS: usize = 8;

/// Decoded pixels: (version, size, RGBA).
type Decoded = (u64, [u32; 2], Arc<Vec<u8>>);

struct Cached {
    /// Retain the immutable source so its allocation cannot be reused for a different picture.
    data: Blob,
    /// The orientation the pixels were turned by (#19112): a canvas can share its data with one turned
    /// otherwise (another open document's, or one saved before orientations were).
    orientation: u8,
    decoded: Option<Decoded>,
}

thread_local! {
    static PIXELS: RefCell<HashMap<u64, Cached>> = RefCell::new(HashMap::new());
    /// egui textures for the CPU path, by canvas id, with the version they hold.
    static TEX: RefCell<HashMap<u64, (u64, TextureHandle)>> = RefCell::new(HashMap::new());
    /// The trace mask has its own texture namespace and lifetime, independent of saved canvases.
    static TRACE_TEX: RefCell<Option<(u64, u64, TextureHandle, egui::Context)>> = const { RefCell::new(None) };
    static VERSION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

// Codec features are unified across crates. Enabling bounded HDR preparation must
// not route HDR through this synchronous whole-image canvas decoder.
fn decode_reference(bytes: &[u8]) -> Option<image::DynamicImage> {
    match image::guess_format(bytes).ok()? {
        image::ImageFormat::Png | image::ImageFormat::Jpeg => image::load_from_memory(bytes).ok(),
        _ => None,
    }
}

/// `c`'s picture decoded and turned by its orientation (#19112), at most `MAX_SIDE` on a side.
fn pixels(c: &Canvas) -> Option<Decoded> {
    PIXELS.with(|m| {
        let mut m = m.borrow_mut();
        if let Some(cached) = m.get(&c.id)
            && std::ptr::eq(cached.data.as_bytes(), c.bytes())
            && cached.orientation == c.orientation
        {
            return cached.decoded.clone();
        }
        let d = decode_reference(c.bytes()).map(|mut i| {
            solidcraft_engine::render::image_orientation::turn(&mut i, c.orientation);
            let i = if i.width() > MAX_SIDE || i.height() > MAX_SIDE { i.thumbnail(MAX_SIDE, MAX_SIDE) } else { i };
            let rgba = i.to_rgba8();
            let v = VERSION.with(|v| {
                v.set(v.get() + 1);
                v.get()
            });
            (v, [rgba.width(), rgba.height()], Arc::new(rgba.into_raw()))
        });
        m.insert(c.id, Cached { data: c.data.clone(), orientation: c.orientation, decoded: d.clone() });
        d
    })
}

fn forget_removed(app: &SolveApp) {
    let doc = &app.session.doc;
    PIXELS.with(|m| m.borrow_mut().retain(|id, _| doc.canvases.iter().any(|c| c.id == *id)));
    TEX.with(|t| t.borrow_mut().retain(|id, _| doc.canvases.iter().any(|c| c.id == *id)));
    let tracing = app.tree.canvas_panel.as_ref().is_some_and(|p| {
        p.trace
            && !app.session.folder_hidden(crate::browser::CANVASES)
            && doc.canvases.iter().any(|c| c.id == p.canvas && c.visible && c.opacity > 0.0)
    });
    if !tracing {
        TRACE_TEX.with(|t| *t.borrow_mut() = None);
    }
}

/// Canvas `c` is drawn at its first placement (used by unit tests for root bodies/canvases).
#[cfg(test)]
fn drawn(app: &SolveApp, c: &Canvas) -> bool {
    use solidcraft_engine::schema::view_navigation::IsolateShow;
    if !c.visible || app.session.doc.canvas_rolled_back(c) {
        return false;
    }
    let isolated = app.session.visibility.before_isolate.is_some() && app.preferences.isolate_others == IsolateShow::Hidden;
    let edited = app.tree.canvas_panel.as_ref().is_some_and(|p| p.canvas == c.id);
    !isolated || edited || face_body(app, c).is_some_and(|body| app.session.body_visible(&body))
}

/// The body whose face canvas `c` lies on, found the way its plane is: by the face's anchor, or
/// for an older design by the face's name at the picked point. `None` for a canvas on any other
/// plane, or when the face is gone.
fn face_body(app: &SolveApp, c: &Canvas) -> Option<String> {
    use solidcraft_engine::doc::PlaneRef;
    let state = app.session.model.state();
    if let Some(anchor) = solidcraft_engine::doc::face_anchor::plane_face_anchor(&c.plane) {
        return app.session.doc.anchored_body(&state, &anchor.target).map(|b| b.name.clone());
    }
    let mut plane = &c.plane;
    loop {
        match plane {
            PlaneRef::Offset { base, .. } | PlaneRef::Flipped { base, .. } | PlaneRef::AtAngle { base, .. } | PlaneRef::ThroughPoint { base, .. } => {
                plane = base
            }
            PlaneRef::Face { at, name: Some(name), anchor: None, .. } => {
                let hit = solidcraft_engine::doc::naming::locate_face(&state, name, *at)?;
                return state.bodies.get(hit.body).map(|b| b.name.clone());
            }
            _ => return None,
        }
    }
}

/// Every visible placement of every drawn canvas or decal: `(canvas, world_corners)`.
///
/// A canvas or decal belonging to a component is drawn at every active visible occurrence of that
/// component (including copies, patterns, nested subassemblies, pending moves and exploded views),
/// not only its first occurrence (#25030). Hidden occurrences hide their decals; under an Isolate
/// that hides other parts (#24879), a decal stays on placements whose body is still shown.
fn placed_canvases(app: &SolveApp) -> Vec<(&Canvas, solidcraft_engine::doc::canvas::CanvasCorners)> {
    use solidcraft_engine::doc::{WorldNames, apply_point, is_identity};
    use solidcraft_engine::schema::view_navigation::IsolateShow;

    let doc = &app.session.doc;
    if doc.canvases.is_empty() || app.session.folder_hidden(crate::browser::CANVASES) {
        return Vec::new();
    }
    let (vals, _) = doc.param_values();
    let state = app.session.model.state();
    let placed = app.session.placed_document();
    let placements = placed.placements();
    let isolated = app.session.visibility.before_isolate.is_some() && app.preferences.isolate_others == IsolateShow::Hidden;
    let isolate_ctx = isolated.then(|| {
        let names = WorldNames::new(&placed, &state);
        let owned: Vec<(u64, String)> = placed.model_body_components(&state).into_iter().zip(state.bodies.iter().map(|b| b.name.clone())).collect();
        (names, owned)
    });

    let mut out = Vec::new();
    for c in &doc.canvases {
        if !c.visible || doc.canvas_rolled_back(c) {
            continue;
        }
        // An anchored canvas follows its sketch's points in the sketch's component frame.
        let Ok((owner, local)) = doc.canvas_local_corners(&vals, c, &state) else { continue };
        let edited = app.tree.canvas_panel.as_ref().is_some_and(|p| p.canvas == c.id);
        let face_own = isolated.then(|| face_body(app, c)).flatten();

        for (comp, path, m) in &placements {
            if *comp != owner {
                continue;
            }
            if !path.is_empty() && !app.session.occurrence_visible(path) {
                continue;
            }
            if let Some((names, owned)) = &isolate_ctx
                && !edited
            {
                let kept = if let Some(own_body) = &face_own {
                    app.session.body_visible(&names.name(own_body, owner, path))
                } else if owner != 0 {
                    // A linked part's decal sits on a fixed plane in the part's own frame rather
                    // than a face anchor; keep it on placements that still have a visible body.
                    placements.iter().any(|(bc, bpath, _)| {
                        bpath.starts_with(path)
                            && owned.iter().any(|(body_comp, name)| *body_comp == *bc && app.session.body_visible(&names.name(name, *bc, bpath)))
                    })
                } else {
                    false
                };
                if !kept {
                    continue;
                }
            }
            let corners = if is_identity(m) { local } else { local.map(|p| apply_point(m, p)) };
            out.push((c, corners));
        }
    }
    out
}

/// The visible canvases as GPU quads.
pub fn gpu_images(app: &SolveApp) -> Vec<GpuImage> {
    forget_removed(app);
    placed_canvases(app)
        .into_iter()
        .filter(|(c, _)| c.opacity > 0.0)
        .flat_map(|(c, corners)| {
            let Some((version, size, rgba)) = pixels(c) else { return Vec::new() };
            let corners = corners.map(|p| [p.x as f32, p.y as f32, p.z as f32]);
            let image = GpuImage { id: c.id, version, size, rgba, corners, opacity: c.opacity.clamp(0.0, 1.0) as f32 };
            // Keep the mask next to its reference image so later images retain their draw order.
            let overlay = crate::browser_canvas::trace_overlay(app, c.id).map(|mut overlay| {
                overlay.corners = corners;
                overlay
            });
            std::iter::once(image).chain(overlay).collect::<Vec<_>>()
        })
        .collect()
}

fn texture(ctx: &egui::Context, c: &Canvas) -> Option<TextureId> {
    let (version, [w, h], rgba) = pixels(c)?;
    TEX.with(|t| {
        let mut t = t.borrow_mut();
        if let Some((v, h)) = t.get(&c.id)
            && *v == version
        {
            return Some(h.id());
        }
        let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
        let handle = ctx.load_texture(format!("sc_canvas_{}", c.id), img, egui::TextureOptions::LINEAR);
        let id = handle.id();
        t.insert(c.id, (version, handle));
        Some(id)
    })
}

fn trace_texture(ctx: &egui::Context, image: &GpuImage) -> TextureId {
    TRACE_TEX.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((id, version, texture, owner)) = cache.as_mut()
            && *id == image.id
            && *owner == *ctx
        {
            if *version != image.version {
                texture.set(
                    egui::ColorImage::from_rgba_unmultiplied([image.size[0] as usize, image.size[1] as usize], &image.rgba),
                    egui::TextureOptions::LINEAR,
                );
                *version = image.version;
            }
            return texture.id();
        }
        let texture = ctx.load_texture(
            "sc_canvas_trace",
            egui::ColorImage::from_rgba_unmultiplied([image.size[0] as usize, image.size[1] as usize], &image.rgba),
            egui::TextureOptions::LINEAR,
        );
        let id = texture.id();
        *cache = Some((image.id, image.version, texture, ctx.clone()));
        id
    })
}

/// Both the picture and its mask use the same subdivided quad and UV orientation.
fn paint_quad(painter: &egui::Painter, proj: &Proj, corners: [Vec3; 4], texture: TextureId, opacity: f32) {
    let [bl, br, _, tl] = corners;
    let arr = |p: Vec3| [p.x, p.y, p.z];
    let (corner, u, v) = (arr(bl), arr(br - bl), arr(tl - bl));
    let tint = Color32::from_white_alpha((opacity.clamp(0.0, 1.0) * 255.0) as u8);
    let mut mesh = Mesh::with_texture(texture);
    for j in 0..=CELLS {
        for i in 0..=CELLS {
            let (s, t) = (i as f64 / CELLS as f64, j as f64 / CELLS as f64);
            let [x, y, z] = solidcraft_kernel::affine::parallelogram_point(corner, u, v, s, t);
            // Behind the camera: skip rather than draw a torn image.
            let Some(q) = proj.to_screen(solidcore_record::Vec3::new(x, y, z)) else { return };
            mesh.vertices.push(egui::epaint::Vertex { pos: q, uv: pos2(s as f32, 1.0 - t as f32), color: tint });
        }
    }
    let w = (CELLS + 1) as u32;
    for j in 0..CELLS as u32 {
        for i in 0..CELLS as u32 {
            let a = j * w + i;
            mesh.add_triangle(a, a + 1, a + w + 1);
            mesh.add_triangle(a, a + w + 1, a + w);
        }
    }
    painter.add(Shape::mesh(mesh));
}

/// CPU viewport only: the images over the rendered model.
pub fn show(app: &SolveApp, ui: &egui::Ui, painter: &egui::Painter, proj: &Proj) {
    if app.viewport.gpu.is_some() {
        return;
    }
    forget_removed(app);
    for (c, corners) in placed_canvases(app) {
        let Some(tex) = texture(ui.ctx(), c) else { continue };
        paint_quad(painter, proj, corners, tex, c.opacity as f32);
        if let Some(image) = crate::browser_canvas::trace_overlay(app, c.id) {
            let tex = trace_texture(ui.ctx(), &image);
            paint_quad(painter, proj, corners, tex, image.opacity);
        }
    }
}

#[cfg(test)]
mod codec_tests {
    use super::decode_reference;

    #[test]
    fn trace_texture_updates_in_place_and_is_released_after_closing_the_tool() {
        use std::sync::Arc;

        let h = crate::scenario::Harness::new();
        let mut image =
            crate::gpu::GpuImage { id: u64::MAX, version: 1, size: [2, 2], rgba: Arc::new(vec![0; 16]), corners: [[0.0; 3]; 4], opacity: 1.0 };
        let first = super::trace_texture(&h.ctx, &image);
        image.version += 1;
        image.rgba = Arc::new(vec![128; 16]);
        let updated = super::trace_texture(&h.ctx, &image);
        assert_eq!(first, updated, "dragging the tolerance must update the existing texture");
        super::TRACE_TEX.with(|cache| assert_eq!(cache.borrow().as_ref().unwrap().1, image.version));
        let another = egui::Context::default();
        super::trace_texture(&another, &image);
        super::TRACE_TEX.with(|cache| {
            let cache = cache.borrow();
            let owner = &cache.as_ref().unwrap().3;
            assert_eq!(owner, &another, "a new context needs its own uploaded texture");
            assert_ne!(owner, &h.ctx, "texture handles cannot move between egui contexts");
        });
        super::forget_removed(&h.app);
        super::TRACE_TEX.with(|cache| assert!(cache.borrow().is_none(), "a closed tool must release the mask texture"));
    }

    #[test]
    fn design_tabs_keep_their_own_canvas_pixels() {
        use serde_json::json;

        let picture = |color| {
            let mut png = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_pixel(2, 2, image::Rgba(color)).write_to(&mut png, image::ImageFormat::Png).unwrap();
            png.into_inner()
        };
        let red = picture([255, 0, 0, 255]);
        let blue = picture([0, 0, 255, 255]);
        assert_eq!(red.len(), blue.len(), "different pictures of equal byte length reproduce the cache collision");
        let mut h = crate::scenario::Harness::new();
        h.app.run("canvas.insert", json!({"path": crate::scenario::image_file(&red), "plane": "XY"})).unwrap();
        let first = super::gpu_images(&h.app).remove(0);
        assert_eq!(&first.rgba[..4], &[255, 0, 0, 255]);
        let first_texture = super::texture(&h.ctx, &h.app.session.doc.canvases[0]).unwrap();

        crate::documents::open_tab(&mut h.app, solidcraft_engine::Session::default()).unwrap();
        h.app.run("canvas.insert", json!({"path": crate::scenario::image_file(&blue), "plane": "XY"})).unwrap();
        let second = super::gpu_images(&h.app).remove(0);
        assert_eq!(first.id, second.id, "each design starts with the same canvas id");
        assert_eq!(&second.rgba[..4], &[0, 0, 255, 255], "the second tab must show its blue picture");
        let second_texture = super::texture(&h.ctx, &h.app.session.doc.canvases[0]).unwrap();
        assert_ne!(first.version, second.version);
        assert_ne!(first_texture, second_texture);

        h.app.run("view.previous_tab", json!({})).unwrap();
        let restored = super::gpu_images(&h.app).remove(0);
        assert_eq!(&restored.rgba[..4], &[255, 0, 0, 255], "returning to the first tab must restore its red picture");
        assert_ne!(second.version, restored.version);
        assert_ne!(second_texture, super::texture(&h.ctx, &h.app.session.doc.canvases[0]).unwrap());
    }

    #[test]
    fn replaced_canvas_data_retries_a_failed_decode_and_clones_reuse_pixels() {
        use serde_json::json;

        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 255, 255])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let mut h = crate::scenario::Harness::new();
        h.app.run("canvas.insert", json!({"path": crate::scenario::image_file(png.get_ref())})).unwrap();
        let valid = h.app.session.doc.canvases[0].clone();
        let mut invalid = valid.clone();
        invalid.data = vec![0; valid.data.len()].into();
        assert!(super::pixels(&invalid).is_none());
        assert!(super::pixels(&invalid.clone()).is_none());

        let (version, size, rgba) = super::pixels(&valid).expect("different data must be decoded after a failure");
        assert_eq!(size, [2, 2]);
        assert_eq!(&rgba[..4], &[0, 0, 255, 255]);
        let (reused_version, _, reused_rgba) = super::pixels(&valid.clone()).unwrap();
        assert_eq!(version, reused_version, "document clones share the immutable image data");
        assert!(std::sync::Arc::ptr_eq(&rgba, &reused_rgba));
    }

    #[test]
    fn gpu_images_include_canvases_on_model_planes() {
        use serde_json::json;

        let mut h = crate::scenario::Harness::new();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(2, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let data = crate::scenario::image_file(png.get_ref());
        h.app
            .run(
                "construct.plane.three_points",
                json!({"a": {"point": [0, 0, 5]}, "b": {"point": [1, 0, 5]}, "c": {"point": [0, 1, 5]}, "name": "Three"}),
            )
            .unwrap();
        for plane in ["XY", "Three"] {
            h.app.run("canvas.insert", json!({"path": data, "plane": plane, "name": plane, "width": 40})).unwrap();
        }
        let images = super::gpu_images(&h.app);
        assert_eq!(images.len(), 2, "both visible canvases must reach the renderer");
        let canvas = h.app.session.doc.canvases.iter().find(|c| c.name == "Three").unwrap();
        let image = images.iter().find(|i| i.id == canvas.id).unwrap();
        assert_eq!(image.corners, [[-20.0, -20.0, 5.0], [20.0, -20.0, 5.0], [20.0, 20.0, 5.0], [-20.0, 20.0, 5.0]]);
    }

    /// A canvas whose corners follow a sketch is not drawn while the timeline is rolled back to
    /// before that sketch (#24326); the CPU viewport asks the same question.
    #[test]
    fn a_canvas_is_hidden_while_its_frame_sketch_is_rolled_back() {
        use serde_json::json;

        let mut h = crate::scenario::Harness::new();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(4, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let data = crate::scenario::image_file(png.get_ref());
        let id = h.app.run("canvas.insert", json!({"path": data, "plane": "XY", "width": 40})).unwrap()["canvas"].as_u64().unwrap();
        h.app.run("canvas.frame_sketch", json!({ "canvas": id })).unwrap();
        h.app.run("sketch.finish", json!({})).ok();
        let doc = &h.app.session.doc;
        let sketch = doc.canvases[0].anchor.as_ref().expect("the canvas follows its frame sketch").sketch;
        let at = doc.feature_index(sketch).expect("the frame sketch is in the timeline");
        assert_eq!(super::gpu_images(&h.app).len(), 1, "an image on a frame sketch in play is drawn");

        h.app.run("timeline.rollback", json!({ "position": at })).unwrap();
        assert!(h.app.session.doc.canvas_rolled_back(&h.app.session.doc.canvases[0]));
        assert!(super::gpu_images(&h.app).is_empty(), "rolled back before its frame sketch, the image must not be drawn");

        h.app.run("timeline.rollback", json!({ "position": "end" })).unwrap();
        assert!(!h.app.session.doc.canvas_rolled_back(&h.app.session.doc.canvases[0]));
        assert_eq!(super::gpu_images(&h.app).len(), 1, "rolled forward again, the image is back");
    }

    /// An Isolate with the other parts hidden hides the reference images too (#24736).
    #[test]
    fn a_canvas_is_hidden_while_an_isolate_hides_the_other_parts() {
        use serde_json::json;
        use solidcraft_engine::schema::view_navigation::IsolateShow;

        let mut h = crate::scenario::Harness::new();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(4, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let data = crate::scenario::image_file(png.get_ref());
        let id = h.app.run("canvas.insert", json!({"path": data, "plane": "XY", "width": 40})).unwrap()["canvas"].as_u64().unwrap();
        let body = h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let name = h.app.session.model.state().bodies[0].name.clone();
        assert_eq!(super::gpu_images(&h.app).len(), 1, "{body}");

        h.app.run("browser.visibility", json!({"visible": true, "items": [name], "isolate": true})).unwrap();
        assert!(super::gpu_images(&h.app).is_empty(), "Isolate hides the image with the other parts");
        h.app.preferences.isolate_others = IsolateShow::Transparent;
        assert_eq!(super::gpu_images(&h.app).len(), 1, "with the others see-through the image stays");
        h.app.preferences.isolate_others = IsolateShow::Hidden;
        // The image being edited stays in sight.
        h.app.tree.canvas_panel = Some(crate::browser::CanvasPanel::new(&h.app, id, false));
        assert_eq!(super::gpu_images(&h.app).len(), 1);
        h.app.tree.canvas_panel = None;

        h.app.run("browser.unisolate", json!({})).unwrap();
        assert_eq!(super::gpu_images(&h.app).len(), 1, "Unisolate brings the image back");
    }

    /// A decal on a face of an isolated body stays; one on a body the Isolate hid goes (#24879).
    #[test]
    fn an_isolate_keeps_the_decal_on_the_isolated_body() {
        use serde_json::json;

        let mut h = crate::scenario::Harness::new();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(4, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let data = crate::scenario::image_file(png.get_ref());
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0]})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0], "operation": "new"})).unwrap();
        h.app.run("canvas.decal", json!({"path": data, "face": [5, 5, 10], "width": 6, "name": "OnFirst"})).unwrap();
        h.app.run("canvas.decal", json!({"path": data, "face": [35, 5, 10], "width": 6, "name": "OnSecond"})).unwrap();
        let names: Vec<String> = h.app.session.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(super::gpu_images(&h.app).len(), 2);

        h.app.run("browser.visibility", json!({"visible": true, "items": [names[0]], "isolate": true})).unwrap();
        let drawn: Vec<String> = h.app.session.doc.canvases.iter().filter(|c| super::drawn(&h.app, c)).map(|c| c.name.clone()).collect();
        assert_eq!(drawn, ["OnFirst"], "the isolated body keeps its decal, the hidden one's goes");

        h.app.run("browser.unisolate", json!({})).unwrap();
        assert_eq!(super::gpu_images(&h.app).len(), 2, "Unisolate brings both back");
    }

    #[test]
    fn hdr_feature_does_not_enable_synchronous_canvas_hdr_decoding() {
        let mut hdr = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 1\n".to_vec();
        hdr.extend_from_slice(&[128, 64, 32, 129]);
        assert!(image::load_from_memory(&hdr).is_ok());
        assert!(decode_reference(&hdr).is_none());
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(1, 1).write_to(&mut png, image::ImageFormat::Png).unwrap();
        assert!(decode_reference(png.get_ref()).is_some());
    }

    /// A canvas of a photo stored on its side with an EXIF orientation is drawn upright (#19112): its
    /// texture is the size the photo shows at, on a quad of that shape.
    #[test]
    fn a_turned_photo_canvas_is_drawn_upright() {
        use image::ImageEncoder;
        use serde_json::json;

        let mut out = Vec::new();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new(&mut out);
        // A big-endian TIFF block whose IFD0 has one entry: Orientation (0x0112) = 6.
        encoder.set_exif_metadata([b"MM\0\x2a\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06".as_slice(), &[0; 6]].concat()).unwrap();
        encoder.write_image(&[128; 32 * 16 * 3], 32, 16, image::ExtendedColorType::Rgb8).unwrap();
        let mut h = crate::scenario::Harness::new();
        h.app.run("canvas.insert", json!({"path": crate::scenario::image_file(&out), "plane": "XY", "width": 60})).unwrap();
        let images = super::gpu_images(&h.app);
        let [image] = images.as_slice() else { panic!("one canvas: {}", images.len()) };
        assert_eq!(image.size, [16, 32], "the texture is upright");
        assert_eq!(image.corners, [[-30.0, -60.0, 0.0], [30.0, -60.0, 0.0], [30.0, 60.0, 0.0], [-30.0, 60.0, 0.0]], "60 mm wide, 120 high");

        // Another open document's canvas with this id and these bytes, saved before orientations were
        // (#19112): its pixels are as stored, not the cached turned ones.
        std::sync::Arc::make_mut(&mut h.app.session.doc).canvases[0].orientation = 1;
        let images = super::gpu_images(&h.app);
        let [image] = images.as_slice() else { panic!("one canvas: {}", images.len()) };
        assert_eq!(image.size, [32, 16], "the texture as stored");
    }

    /// A decal on an inserted part draws on every copied and patterned occurrence, hides with a
    /// hidden occurrence, stays on an isolated occurrence and follows an uncaptured move (#25030).
    #[test]
    fn a_decal_on_an_inserted_part_draws_on_every_copied_and_patterned_occurrence() {
        use serde_json::json;

        let dir = std::env::temp_dir().join(format!("sc_ref_images_25030_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let part_path = dir.join("Battery.sc");

        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(4, 8).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let data = crate::scenario::image_file(png.get_ref());

        // Build and save the source part with a decal centred at (10, 22, 12).
        let mut source = crate::scenario::Harness::new();
        source.app.run("solid.box", json!({"length": 20, "width": 44, "height": 12, "corner": [0, 0, 0], "body_name": "Cell"})).unwrap();
        source.app.run("canvas.decal", json!({"path": data, "face": [10, 22, 12], "width": 16, "opacity": 1.0, "name": "Label"})).unwrap();
        source.app.run("file.save_as", json!({"path": part_path.to_string_lossy()})).unwrap();

        // Insert into an assembly (Battery:1), copy it (Battery:2) and pattern it (Battery:3).
        let mut h = crate::scenario::Harness::new();
        h.app.run("component.insert_design", json!({"path": part_path.to_string_lossy()})).unwrap();
        let copy = h.app.run("occurrence.copy", json!({"component": "Battery", "translate": [28, 0, 0]})).unwrap();
        let occ2 = copy["occurrence"].as_u64().unwrap();
        h.app.run("solid.pattern.rectangular", json!({"components": ["Battery"], "dir1": [1, 0, 0], "count1": 2, "spacing1": 56})).unwrap();

        let centers_x = |app: &crate::SolveApp| -> Vec<f32> {
            let mut xs: Vec<f32> = super::gpu_images(app).into_iter().map(|img| img.corners.iter().map(|c| c[0]).sum::<f32>() / 4.0).collect();
            xs.sort_by(|a, b| a.total_cmp(b));
            xs
        };
        let near = |got: &[f32], want: &[f32]| got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3);

        let all = super::gpu_images(&h.app);
        assert_eq!(all.len(), 3, "inserted, copied and patterned occurrences must each get a decal quad");
        assert!(all.iter().all(|q| q.id == all[0].id), "all quads share one texture id");
        assert!(near(&centers_x(&h.app), &[10.0, 38.0, 66.0]), "got {:?}", centers_x(&h.app));

        // Hiding Battery:2 hides only Battery:2's decal.
        h.app.run("browser.visibility", json!({"visible": false, "paths": [[occ2]]})).unwrap();
        assert!(near(&centers_x(&h.app), &[10.0, 66.0]), "hidden occurrence must hide its decal: {:?}", centers_x(&h.app));
        h.app.run("browser.visibility", json!({"visible": true, "paths": [[occ2]]})).unwrap();
        assert!(near(&centers_x(&h.app), &[10.0, 38.0, 66.0]));

        // Isolating Battery:2 keeps only Battery:2's decal.
        h.app.run("browser.visibility", json!({"visible": true, "paths": [[occ2]], "isolate": true})).unwrap();
        assert!(near(&centers_x(&h.app), &[38.0]), "isolated occurrence must keep its own decal: {:?}", centers_x(&h.app));
        h.app.run("browser.unisolate", json!({})).unwrap();
        assert!(near(&centers_x(&h.app), &[10.0, 38.0, 66.0]));

        // An uncaptured move shifts Battery:2's decal live with the occurrence.
        h.app.run("occurrence.move", json!({"occurrence": occ2, "translate": [12, 0, 0], "capture": false})).unwrap();
        assert!(near(&centers_x(&h.app), &[10.0, 50.0, 66.0]), "pending move must move the decal: {:?}", centers_x(&h.app));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A face-attached decal in a local component draws on every occurrence and follows body
    /// isolation per occurrence (#25030).
    #[test]
    fn a_decal_on_a_local_component_face_draws_on_every_occurrence_and_respects_isolate() {
        use serde_json::json;

        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(4, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let data = crate::scenario::image_file(png.get_ref());

        let mut h = crate::scenario::Harness::new();
        h.app.run("component.create", json!({"name": "Pod"})).unwrap();
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "body_name": "Shell"})).unwrap();
        h.app.run("canvas.decal", json!({"path": data, "face": [5, 5, 10], "width": 6, "opacity": 1.0, "name": "Badge"})).unwrap();
        h.app.run("component.activate", json!({"component": 0})).unwrap();
        h.app.run("occurrence.copy", json!({"component": "Pod", "translate": [30, 0, 0]})).unwrap();

        let centers_x = |app: &crate::SolveApp| -> Vec<f32> {
            let mut xs: Vec<f32> = super::gpu_images(app).into_iter().map(|img| img.corners.iter().map(|c| c[0]).sum::<f32>() / 4.0).collect();
            xs.sort_by(|a, b| a.total_cmp(b));
            xs
        };
        let near = |got: &[f32], want: &[f32]| got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3);

        assert!(near(&centers_x(&h.app), &[5.0, 35.0]), "both local occurrences must show the face decal: {:?}", centers_x(&h.app));

        // Isolating only the second occurrence's body keeps only the second occurrence's decal.
        h.app.run("browser.visibility", json!({"visible": true, "items": ["Shell (Pod:2)"], "isolate": true})).unwrap();
        assert!(near(&centers_x(&h.app), &[35.0]), "isolated body keeps only its occurrence's decal: {:?}", centers_x(&h.app));

        h.app.run("browser.unisolate", json!({})).unwrap();
        assert!(near(&centers_x(&h.app), &[5.0, 35.0]));
    }
}
