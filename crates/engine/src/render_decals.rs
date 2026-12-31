//! Face-attached canvas decals in ray-traced renders: each visible decal on a visible body face is
//! laid on its face as a thin textured sheet (clipped to the face's cover when available), so CPU
//! raytrace and GPU path Render Image jobs show the same decals as the live viewport.
//!
//! Reference canvases on origin or offset planes are left out. Decal sheets are appended after the
//! design's own bodies so existing body ordinals and saved surface/optics bindings stay unchanged.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::sync::Arc;

use cad_values::Vec3;
use image::{ImageFormat, ImageReader, Limits};
use solidcraft_doc::{WorldNames, apply_point, apply_vector, canvas::Canvas, is_identity};
use solidcraft_geom::prelude::*;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::textures::{BaseColorMode, MAX_TEXTURE_BINDINGS, RuntimeTextures, TextureBinding, TextureMap},
    screen_sheet::decal_sheet,
    texture_input::MapRole,
};

use crate::{Result, Session, params::bad};

/// Browser folder key matching `crates/ui-egui/src/browser.rs::CANVASES`.
const CANVASES_FOLDER: &str = "c0/canvases";
/// Largest texture edge admitted by `TextureMap` (`crates/render/src/job/textures.rs`).
const MAX_SIDE: u32 = 1024;
/// Default body colour fallback when a body is absent from the captured scene.
const DEFAULT_FACE_COLOR: [u8; 3] = [176, 186, 198];
/// Maximum image dimensions accepted before downsampling for a decal render texture.
const MAX_DECODE_SIDE: u32 = 16_384;
/// Maximum allocation accepted while decoding a decal image.
const MAX_DECODE_ALLOC: u64 = 64 * 1024 * 1024;

/// Add visible face-attached decals to `scene` after the design's own bodies and bind each decal's
/// image as its sheet's colour in `textures`. Reference canvases (not directly on a face), hidden
/// or rolled-back decals, and decals whose host body or occurrence is hidden are skipped.
pub(crate) fn apply(
    s: &Session,
    scene: &mut ProductScene,
    textures: Option<Arc<RuntimeTextures>>,
    command: &str,
) -> Result<Option<Arc<RuntimeTextures>>> {
    if s.doc.canvases.is_empty() || s.folder_hidden(CANVASES_FOLDER) {
        return Ok(textures);
    }
    let (vals, _) = s.doc.param_values();
    let state = s.model.state();
    let placed = s.placed_document();
    let placements = placed.placements();
    let names = WorldNames::new(&placed, &state);
    let initial_bodies = scene.meshes.len();

    let mut bindings: Vec<TextureBinding> = textures.as_ref().map(|t| t.bindings().to_vec()).unwrap_or_default();
    let filtering = textures.as_ref().is_some_and(|t| t.filtering());
    let mut encoded_cache: BTreeMap<(usize, u8, u64, [u8; 3]), Option<TextureMap>> = BTreeMap::new();
    let mut added = false;
    let mut decal_seq = 0usize;

    for c in &s.doc.canvases {
        if !c.visible || c.opacity <= 0.0 || s.doc.canvas_rolled_back(c) || !c.on_face() || c.bytes().is_empty() {
            continue;
        }
        let Some((body, faces, to_canvas)) = s.doc.canvas_face(c, &state) else { continue };
        let Ok((owner, local)) = s.doc.canvas_local_corners(&vals, c, &state) else { continue };
        let cover = s.doc.canvas_face_cover(&vals, c, &state);
        if cover.as_ref().is_some_and(Vec::is_empty) {
            continue;
        }
        let Some(local_normal) = face_normal_in_component(s, &vals, c, &state, body, &faces, &to_canvas) else { continue };
        let face_index = faces.first().copied().and_then(|f| u32::try_from(f).ok());

        for (comp, path, m) in &placements {
            if *comp != owner {
                continue;
            }
            if !path.is_empty() && !s.occurrence_visible(path) {
                continue;
            }
            let world_body_name = names.name(&body.name, owner, path);
            if !s.body_visible(&world_body_name) {
                continue;
            }
            if bindings.len() >= MAX_TEXTURE_BINDINGS || scene.meshes.len() >= solidcraft_render::job::MAX_GPU_PATH_BODIES {
                break;
            }
            let (face_color, face_surface) = host_face_look(&scene.meshes[..initial_bodies], &world_body_name, face_index);
            let world_corners = if is_identity(m) { local } else { local.map(|p| apply_point(m, p)) };
            let raw_normal = if is_identity(m) { local_normal } else { apply_vector(m, local_normal) };
            let Some(world_normal) = solidcraft_kernel::affine::directed_unit(xyz(raw_normal)) else { continue };
            let raw_corners = world_corners.map(xyz);
            let flip_winding = solidcraft_kernel::affine::offset_quad(raw_corners, 1.0)
                .is_some_and(|(quad_normal, _, _)| solidcraft_kernel::affine::distance_along([0.0; 3], world_normal, quad_normal) < 0.0);
            let lift = (c.width.max(c.height()) * 1e-4).clamp(1e-3, 0.05) + (decal_seq as f64) * 2e-4;
            let offset = world_normal.map(|v| v * lift);
            let lifted_corners = raw_corners.map(|p| solidcraft_kernel::affine::translated_point(p, offset));
            let lifted_cover = cover.as_deref().map(|tris| place_cover(lifted_corners, tris));

            let Some((mesh, frame)) = decal_sheet(lifted_corners, world_normal, flip_winding, lifted_cover.as_deref()) else {
                continue;
            };
            let cache_key = (c.bytes().as_ptr() as usize, c.orientation, c.opacity.clamp(0.0, 1.0).to_bits(), face_color);
            let map = encoded_cache.entry(cache_key).or_insert_with(|| encode_map(c, face_color)).clone();
            let Some(map) = map else { continue };

            let name = unique_decal_name(&scene.meshes, &c.name);
            scene.bounds = scene.bounds.union(&mesh.bounds());
            bindings.push(TextureBinding {
                body_index: scene.meshes.len(),
                body_name: name.clone(),
                frame,
                normal_strength: 1.0,
                base_color: Some(map),
                normal: None,
                roughness: None,
                metallic: None,
                base_color_mode: BaseColorMode::Replace,
                flip_v: false,
            });
            scene.meshes.push(ProductMesh {
                name,
                mesh: Arc::new(mesh),
                color: [255; 3],
                opacity: 1.0,
                surface: face_surface,
                transmission: None,
                faces: Vec::new(),
            });
            decal_seq = decal_seq.saturating_add(1);
            added = true;
        }
    }
    if !added {
        return Ok(textures);
    }
    let resources = RuntimeTextures::new(bindings).map_err(|e| bad(command, e.to_string()))?.with_filtering(filtering);
    resources.validate_scene(scene).map_err(|e| bad(command, e.to_string()))?;
    Ok(Some(Arc::new(resources)))
}

fn xyz(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

fn face_normal_in_component(
    s: &Session,
    vals: &BTreeMap<String, solidcraft_doc::expr::Value>,
    c: &Canvas,
    state: &solidcraft_doc::ModelState,
    body: &solidcraft_doc::ModelBody,
    faces: &[usize],
    to_canvas: &solidcraft_doc::Mat,
) -> Option<Vec3> {
    if let Some(&face) = faces.first()
        && let Some(plane) = body.body.planar_face(face)
    {
        let n = plane.normal();
        let in_component = if is_identity(to_canvas) { n } else { apply_vector(to_canvas, n) };
        if let Some(unit) = solidcraft_kernel::affine::directed_unit(xyz(in_component)) {
            return Some(unit.into());
        }
    }
    let plane = s.doc.canvas_plane_local(vals, c, state).ok()?;
    solidcraft_kernel::affine::directed_unit(xyz(plane.normal())).map(Into::into)
}

fn host_face_look(
    meshes: &[ProductMesh],
    body_name: &str,
    face_index: Option<u32>,
) -> ([u8; 3], Option<solidcraft_viewport::surface::OpaqueSurface>) {
    let Some(body) = meshes.iter().find(|m| m.name == body_name) else {
        return (DEFAULT_FACE_COLOR, None);
    };
    if let Some(face) = face_index
        && let Some(override_look) = body.faces.iter().find(|f| f.face == face)
    {
        let surface = override_look.surface.filter(|_| override_look.transmission.is_none() && override_look.opacity == 1.0);
        return (override_look.color, surface);
    }
    let surface = body.surface.filter(|_| body.transmission.is_none() && body.opacity == 1.0);
    (body.color, surface)
}

fn place_cover(corners: [[f64; 3]; 4], cover: &[[[f64; 2]; 3]]) -> Vec<[[f64; 3]; 3]> {
    let [bl, br, _, tl] = corners;
    let u = [br[0] - bl[0], br[1] - bl[1], br[2] - bl[2]];
    let v = [tl[0] - bl[0], tl[1] - bl[1], tl[2] - bl[2]];
    cover.iter().map(|tri| tri.map(|[s, t]| solidcraft_kernel::affine::parallelogram_point(bl, u, v, s, t))).collect()
}

fn unique_decal_name(meshes: &[ProductMesh], base: &str) -> String {
    let candidate = format!("Decal ({base})");
    if !meshes.iter().any(|m| m.name == candidate) {
        return candidate;
    }
    let mut n = 2usize;
    loop {
        let next = format!("Decal ({base}) #{n}");
        if !meshes.iter().any(|m| m.name == next) {
            return next;
        }
        n = n.saturating_add(1);
    }
}

/// Decode `c`'s PNG/JPEG bytes, apply EXIF orientation, cap dimensions to `MAX_SIDE`, composite
/// pixel alpha and `c.opacity` over `background`, and admit as an opaque 8-bit RGB PNG map.
fn encode_map(c: &Canvas, background: [u8; 3]) -> Option<TextureMap> {
    let bytes = c.bytes();
    let format = match image::guess_format(bytes).ok()? {
        f @ (ImageFormat::Png | ImageFormat::Jpeg) => f,
        _ => return None,
    };
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DECODE_SIDE);
    limits.max_image_height = Some(MAX_DECODE_SIDE);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(limits);
    let mut img = reader.decode().ok()?;
    solidcraft_render::image_orientation::turn(&mut img, c.orientation);
    if img.width() > MAX_SIDE || img.height() > MAX_SIDE {
        img = img.thumbnail(MAX_SIDE, MAX_SIDE);
    }
    let rgba = img.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    if w == 0 || h == 0 {
        return None;
    }
    let opacity = c.opacity.clamp(0.0, 1.0);
    let mut rgb = Vec::with_capacity(w as usize * h as usize * 3);
    for p in rgba.as_raw().as_chunks::<4>().0 {
        let alpha = (f64::from(p[3]) / 255.0) * opacity;
        let inv = 1.0 - alpha;
        for ch in 0..3 {
            let mixed = (f64::from(p[ch]) * alpha + f64::from(background[ch]) * inv).round().clamp(0.0, 255.0) as u8;
            rgb.push(mixed);
        }
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, w, h);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&rgb).ok()?;
    }
    TextureMap::new(out, MapRole::BaseColor).ok()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;
    use serde_json::json;

    fn solid_rgba_png(w: u32, h: u32, rgba: [u8; 4]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, w, h);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().unwrap();
            let mut data = Vec::with_capacity(w as usize * h as usize * 4);
            for _ in 0..(w * h) {
                data.extend_from_slice(&rgba);
            }
            writer.write_image_data(&data).unwrap();
        }
        out
    }

    fn write_temp_png(name: &str, bytes: &[u8]) -> String {
        let path = std::env::temp_dir().join(format!("solidcraft-render-decal-{}-{name}.png", std::process::id()));
        std::fs::write(&path, bytes).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn face_decals_add_textured_sheets_while_reference_canvases_stay_out() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 20, "height": 10, "corner": [0, 0, 0]})).unwrap();
        let red_path = write_temp_png("red", &solid_rgba_png(4, 2, [220, 20, 30, 255]));
        let blue_path = write_temp_png("blue", &solid_rgba_png(4, 2, [20, 30, 220, 255]));

        // Reference canvas on origin XY plane must not enter ray-traced product renders.
        s.execute("canvas.insert", &json!({"path": blue_path, "plane": "XY", "width": 10, "name": "Ref"})).unwrap();
        let mut scene = crate::product_scene::extract(&s).unwrap();
        let bodies = scene.meshes.len();
        assert!(apply(&s, &mut scene, None, "test").unwrap().is_none());
        assert_eq!(scene.meshes.len(), bodies);

        // Face-attached decal enters as a textured sheet after the design's own bodies.
        s.execute("canvas.decal", &json!({"path": red_path, "face": [20, 10, 10], "width": 10, "name": "Logo"})).unwrap();
        let mut scene = crate::product_scene::extract(&s).unwrap();
        let textures = apply(&s, &mut scene, None, "test").unwrap().unwrap();
        assert_eq!(scene.meshes.len(), bodies + 1);
        assert_eq!(scene.meshes[bodies].name, "Decal (Logo)");
        assert_eq!(textures.bindings().len(), 1);
        assert_eq!(textures.bindings()[0].body_index, bodies);
        assert_eq!(textures.bindings()[0].base_color_mode, BaseColorMode::Replace);

        // Hiding the decal removes it from the rendered scene again.
        s.execute("canvas.edit", &json!({"canvas": "Logo", "visible": false})).unwrap();
        let mut hidden_scene = crate::product_scene::extract(&s).unwrap();
        assert!(apply(&s, &mut hidden_scene, None, "test").unwrap().is_none());
        assert_eq!(hidden_scene.meshes.len(), bodies);
    }

    #[test]
    fn transparent_decal_composites_over_face_color_and_clips_holes() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"})).unwrap();
        s.execute("appearance.assign", &json!({"bodies": ["Plate"], "color": "#20a040"})).unwrap();
        // Fully transparent PNG over a green plate must bake to the green plate colour, not black.
        let clear_path = write_temp_png("clear", &solid_rgba_png(2, 2, [255, 0, 0, 0]));
        s.execute("canvas.decal", &json!({"path": clear_path, "face": [20, 20, 10], "width": 20, "name": "Sticker"})).unwrap();

        let mut scene = crate::product_scene::extract(&s).unwrap();
        let textures = apply(&s, &mut scene, None, "test").unwrap().unwrap();
        let map = textures.bindings()[0].base_color.as_ref().unwrap();
        let decoded = map.decode_encoded(&solidcraft_render::job::CancelToken::default()).unwrap();
        assert_eq!(&decoded.rgba()[..4], &[0x20, 0xa0, 0x40, 255]);

        // Cutting a hole through the decal's face clips the sheet triangles via canvas_face_cover.
        s.execute("sketch.create", &json!({"plane": {"face": [20, 20, 10]}})).unwrap();
        s.execute("sketch.circle.center", &json!({"center": [20, 20], "radius": 4})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"distance": 10, "operation": "cut", "direction": "negative"})).unwrap();

        let mut cut_scene = crate::product_scene::extract(&s).unwrap();
        let bodies = cut_scene.meshes.len();
        let cut_textures = apply(&s, &mut cut_scene, None, "test").unwrap().unwrap();
        assert_eq!(cut_textures.bindings().len(), 1);
        assert!(cut_scene.meshes[bodies].mesh.triangles.len() > 2, "hole cutout produces clipped cover triangulation");
    }

    #[test]
    fn mirrored_and_large_decals_stay_outward_and_within_texture_limits() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 30, "width": 30, "height": 10, "corner": [0, 0, 0]})).unwrap();
        let big_path = write_temp_png("big", &solid_rgba_png(1200, 600, [40, 80, 200, 255]));
        s.execute("canvas.decal", &json!({"path": big_path, "face": [15, 15, 10], "width": 12, "flip": true, "name": "Mirrored"})).unwrap();

        let mut scene = crate::product_scene::extract(&s).unwrap();
        let bodies = scene.meshes.len();
        let textures = apply(&s, &mut scene, None, "test").unwrap().unwrap();
        let map = textures.bindings()[0].base_color.as_ref().unwrap();
        assert_eq!(map.dimensions(), [1024, 512], "oversized decal image scales down to TextureMap cap");
        let normal = scene.meshes[bodies].mesh.normals[0];
        assert!(normal.z > 0.99, "mirrored decal on top face still points outward (+Z): {normal:?}");
    }
}
