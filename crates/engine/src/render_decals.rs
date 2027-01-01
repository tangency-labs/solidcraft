//! Face-attached canvas decals in ray-traced renders: each visible decal on a visible body face is
//! laid on its face as a thin textured sheet (clipped to the face's cover when available), so CPU
//! raytrace and GPU path Render Image jobs show the same decals as the live viewport.
//!
//! Reference canvases on origin or offset planes are left out. Decal sheets are appended after the
//! design's own bodies so existing body ordinals and saved surface/optics bindings stay unchanged.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::sync::Arc;

use cad_values::Vec3;
use image::{ImageFormat, ImageReader, Limits};
use solidcraft_doc::{WorldNames, apply_point, apply_vector, canvas::Canvas, ids::ObjectId, is_identity};
use solidcraft_geom::prelude::*;
use solidcraft_render::{
    ProductMesh, ProductScene,
    job::{
        CancelToken,
        textures::{
            BaseColorMode, MAX_TEXTURE_BINDINGS, MAX_TEXTURE_PIXELS_BYTES, MAX_TEXTURE_SOURCE_BYTES, PlanarFrame, RuntimeTextures, TextureBinding,
            TextureMap,
        },
    },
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

#[derive(Clone)]
struct DecodedDecal {
    width: u32,
    height: u32,
    rgba: Arc<Vec<u8>>,
    has_alpha: bool,
}

struct PlacedDecal {
    frame: PlanarFrame,
    cover: Option<Vec<[[f64; 2]; 3]>>,
    width: u32,
    height: u32,
    rgba: Arc<Vec<u8>>,
    opacity: f64,
}

struct DecodedHostMap {
    binding: TextureBinding,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

/// Whether `s` currently has at least one visible face-attached decal placed on a visible body.
pub(crate) fn has_visible_decals(s: &Session) -> bool {
    if s.doc.canvases.is_empty() || s.folder_hidden(CANVASES_FOLDER) {
        return false;
    }
    let (vals, _) = s.doc.param_values();
    let state = s.model.state();
    let placed = s.placed_document();
    let placements = placed.placements();
    let names = WorldNames::new(&placed, &state);
    for c in &s.doc.canvases {
        if !c.visible || c.opacity <= 0.0 || s.doc.canvas_rolled_back(c) || !c.on_face() || c.bytes().is_empty() {
            continue;
        }
        let Some((body, _, _)) = s.doc.canvas_face(c, &state) else { continue };
        let Ok((owner, _)) = s.doc.canvas_local_corners(&vals, c, &state) else { continue };
        let cover = s.doc.canvas_face_cover(&vals, c, &state);
        if cover.as_ref().is_some_and(Vec::is_empty) {
            continue;
        }
        for (comp, path, _) in &placements {
            if *comp != owner || (!path.is_empty() && !s.occurrence_visible(path)) {
                continue;
            }
            if s.body_visible(&names.name(&body.name, owner, path)) {
                return true;
            }
        }
    }
    false
}

/// Add visible face-attached decals to `scene` after the design's own bodies and bind each decal's
/// image as its sheet's colour in `textures`. Reference canvases (not directly on a face), hidden
/// or rolled-back decals, and decals whose host body or occurrence is hidden are skipped.
pub(crate) fn apply(
    s: &Session,
    scene: &mut ProductScene,
    textures: Option<Arc<RuntimeTextures>>,
    filtering: bool,
    command: &str,
) -> Result<Option<Arc<RuntimeTextures>>> {
    apply_with_budget(s, scene, textures, filtering, MAX_TEXTURE_SOURCE_BYTES, MAX_TEXTURE_PIXELS_BYTES, command)
}

fn apply_with_budget(
    s: &Session,
    scene: &mut ProductScene,
    textures: Option<Arc<RuntimeTextures>>,
    filtering: bool,
    max_source_bytes: u64,
    max_pixel_bytes: u64,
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
    let filtering = filtering || textures.as_ref().is_some_and(|t| t.filtering());
    let (mut used_source_bytes, mut used_pixel_bytes, mut seen_maps) = existing_budget(textures.as_deref());
    let host_bindings: BTreeMap<String, TextureBinding> = textures
        .as_ref()
        .map(|t| t.bindings().iter().filter(|b| b.base_color.is_some()).map(|b| (b.body_name.clone(), b.clone())).collect())
        .unwrap_or_default();
    let mut host_decoded: BTreeMap<String, Option<DecodedHostMap>> = BTreeMap::new();
    let mut decoded_cache: BTreeMap<(usize, u8), Option<DecodedDecal>> = BTreeMap::new();
    let mut encoded_cache: BTreeMap<(usize, u8, u64, [u8; 3]), Option<TextureMap>> = BTreeMap::new();
    let mut placed_on_face: BTreeMap<(String, Option<u32>), Vec<PlacedDecal>> = BTreeMap::new();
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
            let lifted_cover = cover
                .as_deref()
                .map(|tris| place_cover(lifted_corners, tris).into_iter().map(|tri| outward_triangle(tri, world_normal)).collect::<Vec<_>>());

            let Some((mesh, frame)) = decal_sheet(lifted_corners, world_normal, flip_winding, lifted_cover.as_deref()) else {
                continue;
            };
            let decode_key = (c.bytes().as_ptr() as usize, c.orientation);
            let Some(decoded) = decoded_cache.entry(decode_key).or_insert_with(|| decode_decal(c)).clone() else {
                continue;
            };
            let opacity = c.opacity.clamp(0.0, 1.0);
            let face_key = (world_body_name.clone(), face_index);
            let earlier = placed_on_face.get(&face_key).map(Vec::as_slice).unwrap_or(&[]);
            let host_map = if host_bindings.contains_key(&world_body_name) {
                host_decoded.entry(world_body_name.clone()).or_insert_with(|| decode_host_map(host_bindings.get(&world_body_name)?)).as_ref()
            } else {
                None
            };
            let needs_surface_composite = (decoded.has_alpha || opacity < 1.0) && (!earlier.is_empty() || host_map.is_some());
            let map = if needs_surface_composite {
                encode_composited_map(&decoded, opacity, frame, face_color, host_map, earlier)
            } else {
                let cache_key = (decode_key.0, decode_key.1, opacity.to_bits(), face_color);
                encoded_cache.entry(cache_key).or_insert_with(|| encode_flat_map(&decoded, opacity, face_color)).clone()
            };
            let Some(map) = map else { continue };
            if !reserve_texture_budget(&map, &mut seen_maps, &mut used_source_bytes, &mut used_pixel_bytes, max_source_bytes, max_pixel_bytes) {
                continue;
            }

            let name = unique_decal_name(&scene.meshes, c.id);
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
            placed_on_face.entry(face_key).or_default().push(PlacedDecal {
                frame,
                cover: cover.clone(),
                width: decoded.width,
                height: decoded.height,
                rgba: decoded.rgba,
                opacity,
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

fn existing_budget(textures: Option<&RuntimeTextures>) -> (u64, u64, BTreeSet<([u8; 32], u8)>) {
    let Some(textures) = textures else {
        return (0, 0, BTreeSet::new());
    };
    let summary = textures.summary();
    let mut seen = BTreeSet::new();
    for binding in textures.bindings() {
        for map in [&binding.base_color, &binding.normal, &binding.roughness, &binding.metallic].into_iter().flatten() {
            seen.insert(map.identity());
        }
    }
    (summary.encoded_bytes, summary.linear_pixel_bytes, seen)
}

fn reserve_texture_budget(
    map: &TextureMap,
    seen: &mut BTreeSet<([u8; 32], u8)>,
    used_source_bytes: &mut u64,
    used_pixel_bytes: &mut u64,
    max_source_bytes: u64,
    max_pixel_bytes: u64,
) -> bool {
    let identity = map.identity();
    if seen.contains(&identity) {
        return true;
    }
    let [w, h] = map.dimensions();
    let Some(add_pixels) = u64::from(w).checked_mul(u64::from(h)).and_then(|n| n.checked_mul(16)) else {
        return false;
    };
    let Some(next_source) = used_source_bytes.checked_add(map.retained_bytes() as u64) else {
        return false;
    };
    let Some(next_pixels) = used_pixel_bytes.checked_add(add_pixels) else {
        return false;
    };
    if next_source > max_source_bytes || next_pixels > max_pixel_bytes {
        return false;
    }
    seen.insert(identity);
    *used_source_bytes = next_source;
    *used_pixel_bytes = next_pixels;
    true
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

/// `tri` with its vertex order chosen so its winding faces `normal`. `offset_quad` on the
/// degenerate quad `[p0, p1, p1, p2]` returns the triangle's own unit normal.
fn outward_triangle(tri: [[f64; 3]; 3], normal: [f64; 3]) -> [[f64; 3]; 3] {
    let [p0, p1, p2] = tri;
    let against = solidcraft_kernel::affine::offset_quad([p0, p1, p1, p2], 0.0)
        .is_some_and(|(tri_normal, _, _)| solidcraft_kernel::affine::distance_along([0.0; 3], normal, tri_normal) < 0.0);
    if against { [p0, p2, p1] } else { tri }
}

/// Bounded, control-free render body name independent of the user-facing canvas label.
fn unique_decal_name(meshes: &[ProductMesh], canvas_id: ObjectId) -> String {
    let candidate = format!("Decal #{canvas_id}");
    if !meshes.iter().any(|m| m.name == candidate) {
        return candidate;
    }
    let mut n = 2usize;
    loop {
        let next = format!("Decal #{canvas_id} ({n})");
        if !meshes.iter().any(|m| m.name == next) {
            return next;
        }
        n = n.saturating_add(1);
    }
}

/// Decode `c`'s PNG/JPEG bytes, apply EXIF orientation, and cap dimensions to `MAX_SIDE`.
fn decode_decal(c: &Canvas) -> Option<DecodedDecal> {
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
    let (width, height) = (rgba.width(), rgba.height());
    if width == 0 || height == 0 {
        return None;
    }
    let raw = rgba.into_raw();
    let has_alpha = raw.as_chunks::<4>().0.iter().any(|p| p[3] < 255);
    Some(DecodedDecal { width, height, rgba: Arc::new(raw), has_alpha })
}

/// The capture API uploads only solid colours. Reuse the product renderer’s
/// clipped, placed sheets and encoded images in the depth-tested CPU snapshot.
pub(crate) fn animation_picture(
    s: &Session,
    mut scene: solidcraft_viewport::Scene,
    cam: &solidcraft_viewport::Camera,
    width: u32,
    height: u32,
    cmd: &str,
) -> Result<crate::capture::Picture> {
    let mut product = crate::product_scene::extract(s)?;
    let textures = apply(s, &mut product, None, true, cmd)?;
    let first = scene.meshes.len();
    let mut sheets = Vec::new();
    if let Some(textures) = textures {
        for b in textures.bindings() {
            let sheet = product.meshes.get(b.body_index).ok_or_else(|| bad(cmd, "Missing display sheet."))?;
            sheets.push(decode_host_map(b).ok_or_else(|| bad(cmd, format!("Check the image for {}.", b.body_name)))?);
            scene.meshes.push(solidcraft_viewport::SceneMesh::sheet(sheet.mesh.clone(), solidcraft_viewport::Rgb(255, 255, 255)));
        }
    }
    let picture = solidcraft_viewport::render_with_sheets(&scene, cam, width as usize, height as usize, &|index, point| {
        let image = sheets.get(index.checked_sub(first)?)?;
        let [u, v] = image.binding.uv(point).ok()?;
        let [r, g, b, _] = sample_rgba_bilinear(&image.rgba, image.width, image.height, u, v, false);
        Some([r / 255., g / 255., b / 255.])
    });
    Ok(crate::capture::Picture { rgba: picture.rgba, renderer: "cpu" })
}

fn decode_host_map(binding: &TextureBinding) -> Option<DecodedHostMap> {
    let map = binding.base_color.as_ref()?;
    let decoded = map.decode_encoded(&CancelToken::default()).ok()?;
    let [width, height] = map.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    Some(DecodedHostMap { binding: binding.clone(), width, height, rgba: decoded.rgba().to_vec() })
}

fn encode_rgb_png(width: u32, height: u32, rgb: &[u8]) -> Option<TextureMap> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(rgb).ok()?;
    }
    TextureMap::new(out, MapRole::BaseColor).ok()
}

fn encode_flat_map(decoded: &DecodedDecal, opacity: f64, background: [u8; 3]) -> Option<TextureMap> {
    let mut rgb = Vec::with_capacity(decoded.width as usize * decoded.height as usize * 3);
    for p in decoded.rgba.as_chunks::<4>().0 {
        let alpha = (f64::from(p[3]) / 255.0) * opacity;
        let inv = 1.0 - alpha;
        for ch in 0..3 {
            let mixed = (f64::from(p[ch]) * alpha + f64::from(background[ch]) * inv).round().clamp(0.0, 255.0) as u8;
            rgb.push(mixed);
        }
    }
    encode_rgb_png(decoded.width, decoded.height, &rgb)
}

fn encode_composited_map(
    decoded: &DecodedDecal,
    opacity: f64,
    frame: PlanarFrame,
    face_color: [u8; 3],
    host_map: Option<&DecodedHostMap>,
    earlier: &[PlacedDecal],
) -> Option<TextureMap> {
    let (w, h) = (decoded.width as usize, decoded.height as usize);
    let mut rgb = Vec::with_capacity(w * h * 3);
    let pixels = decoded.rgba.as_chunks::<4>().0;
    for py in 0..h {
        let v = (py as f64 + 0.5) / h as f64;
        for px in 0..w {
            let u = (px as f64 + 0.5) / w as f64;
            let p = pixels[py * w + px];
            let alpha = (f64::from(p[3]) / 255.0) * opacity;
            if alpha >= 1.0 {
                rgb.extend_from_slice(&p[..3]);
                continue;
            }
            let world = solidcraft_kernel::affine::parallelogram_point(frame.origin, frame.u, frame.v, u, v);
            let mut bg = [f64::from(face_color[0]), f64::from(face_color[1]), f64::from(face_color[2])];
            if let Some(host) = host_map
                && let Ok([hu, hv]) = host.binding.uv(world.into())
            {
                let sample = sample_rgba_bilinear(&host.rgba, host.width, host.height, hu.rem_euclid(1.0), hv.rem_euclid(1.0), true);
                match host.binding.base_color_mode {
                    BaseColorMode::Replace => bg = [sample[0], sample[1], sample[2]],
                    BaseColorMode::Modulate => {
                        for ch in 0..3 {
                            bg[ch] *= sample[ch] / 255.0;
                        }
                    }
                }
            }
            for under in earlier {
                let Ok([eu, ev]) = under.frame.uv(world.into()) else { continue };
                if !(0.0..=1.0).contains(&eu) || !(0.0..=1.0).contains(&ev) {
                    continue;
                }
                if under.cover.as_deref().is_some_and(|tris| !point_in_cover([eu, 1.0 - ev], tris)) {
                    continue;
                }
                let sample = sample_rgba_bilinear(&under.rgba, under.width, under.height, eu, ev, false);
                let ea = (sample[3] / 255.0) * under.opacity;
                let einv = 1.0 - ea;
                for ch in 0..3 {
                    bg[ch] = sample[ch] * ea + bg[ch] * einv;
                }
            }
            let inv = 1.0 - alpha;
            for ch in 0..3 {
                let mixed = (f64::from(p[ch]) * alpha + bg[ch] * inv).round().clamp(0.0, 255.0) as u8;
                rgb.push(mixed);
            }
        }
    }
    encode_rgb_png(decoded.width, decoded.height, &rgb)
}

fn sample_rgba_bilinear(rgba: &[u8], width: u32, height: u32, u: f64, v: f64, wrap: bool) -> [f64; 4] {
    let (w, h) = (width as usize, height as usize);
    let fx = u * w as f64 - 0.5;
    let fy = v * h as f64 - 0.5;
    let x0 = fx.floor() as isize;
    let y0 = fy.floor() as isize;
    let tx = fx - x0 as f64;
    let ty = fy - y0 as f64;
    let idx = |coord: isize, len: usize| -> usize {
        if wrap { coord.rem_euclid(len as isize) as usize } else { coord.clamp(0, (len - 1) as isize) as usize }
    };
    let ix0 = idx(x0, w);
    let ix1 = idx(x0 + 1, w);
    let iy0 = idx(y0, h);
    let iy1 = idx(y0 + 1, h);
    let at = |x: usize, y: usize| -> [f64; 4] {
        let base = (y * w + x) * 4;
        [f64::from(rgba[base]), f64::from(rgba[base + 1]), f64::from(rgba[base + 2]), f64::from(rgba[base + 3])]
    };
    let c00 = at(ix0, iy0);
    let c10 = at(ix1, iy0);
    let c01 = at(ix0, iy1);
    let c11 = at(ix1, iy1);
    let mut out = [0.0; 4];
    for ch in 0..4 {
        let top = c00[ch] * (1.0 - tx) + c10[ch] * tx;
        let bot = c01[ch] * (1.0 - tx) + c11[ch] * tx;
        out[ch] = top * (1.0 - ty) + bot * ty;
    }
    out
}

fn point_in_cover(pt: [f64; 2], tris: &[[[f64; 2]; 3]]) -> bool {
    const EPS: f64 = 1e-9;
    let edge = |a: [f64; 2], b: [f64; 2], p: [f64; 2]| (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]);
    tris.iter().any(|&[a, b, c]| {
        let e0 = edge(a, b, pt);
        let e1 = edge(b, c, pt);
        let e2 = edge(c, a, pt);
        (e0 >= -EPS && e1 >= -EPS && e2 >= -EPS) || (e0 <= EPS && e1 <= EPS && e2 <= EPS)
    })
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
        assert!(apply(&s, &mut scene, None, false, "test").unwrap().is_none());
        assert_eq!(scene.meshes.len(), bodies);

        // Face-attached decal enters as a textured sheet after the design's own bodies.
        s.execute("canvas.decal", &json!({"path": red_path, "face": [20, 10, 10], "width": 10, "name": "Logo"})).unwrap();
        let mut scene = crate::product_scene::extract(&s).unwrap();
        let textures = apply(&s, &mut scene, None, true, "test").unwrap().unwrap();
        assert_eq!(scene.meshes.len(), bodies + 1);
        assert!(scene.meshes[bodies].name.starts_with("Decal #"), "unexpected name: {}", scene.meshes[bodies].name);
        assert_eq!(textures.bindings().len(), 1);
        assert_eq!(textures.bindings()[0].body_index, bodies);
        assert_eq!(textures.bindings()[0].base_color_mode, BaseColorMode::Replace);
        assert!(textures.filtering(), "requested texture filtering policy must be preserved on decal-only renders");

        // Hiding the decal removes it from the rendered scene again.
        s.execute("canvas.edit", &json!({"canvas": "Logo", "visible": false})).unwrap();
        let mut hidden_scene = crate::product_scene::extract(&s).unwrap();
        assert!(apply(&s, &mut hidden_scene, None, true, "test").unwrap().is_none());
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
        let textures = apply(&s, &mut scene, None, false, "test").unwrap().unwrap();
        let map = textures.bindings()[0].base_color.as_ref().unwrap();
        let decoded = map.decode_encoded(&CancelToken::default()).unwrap();
        assert_eq!(&decoded.rgba()[..4], &[0x20, 0xa0, 0x40, 255]);

        // Cutting a hole through the decal's face clips the sheet triangles via canvas_face_cover.
        s.execute("sketch.create", &json!({"plane": {"face": [20, 20, 10]}})).unwrap();
        s.execute("sketch.circle.center", &json!({"center": [20, 20], "radius": 4})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"distance": 10, "operation": "cut", "direction": "negative"})).unwrap();

        let mut cut_scene = crate::product_scene::extract(&s).unwrap();
        let bodies = cut_scene.meshes.len();
        let cut_textures = apply(&s, &mut cut_scene, None, false, "test").unwrap().unwrap();
        assert_eq!(cut_textures.bindings().len(), 1);
        assert!(cut_scene.meshes[bodies].mesh.triangles.len() > 2, "hole cutout produces clipped cover triangulation");
    }

    #[test]
    fn transparent_upper_decal_composites_over_earlier_decal_on_same_face() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0], "body_name": "Plate"})).unwrap();
        s.execute("appearance.assign", &json!({"bodies": ["Plate"], "color": "#20a040"})).unwrap();
        let red_path = write_temp_png("overlap-red", &solid_rgba_png(4, 4, [220, 20, 30, 255]));
        let clear_path = write_temp_png("overlap-clear", &solid_rgba_png(4, 4, [0, 0, 255, 0]));
        // Lower opaque red decal covers [15..25, 15..25]; upper transparent decal covers [10..30, 10..30].
        s.execute("canvas.decal", &json!({"path": red_path, "face": [20, 20, 10], "width": 10, "name": "Lower"})).unwrap();
        s.execute("canvas.decal", &json!({"path": clear_path, "face": [20, 20, 10], "width": 20, "name": "Upper"})).unwrap();

        let mut scene = crate::product_scene::extract(&s).unwrap();
        let textures = apply(&s, &mut scene, None, false, "test").unwrap().unwrap();
        assert_eq!(textures.bindings().len(), 2);
        let upper_map = textures.bindings()[1].base_color.as_ref().unwrap();
        let decoded = upper_map.decode_encoded(&CancelToken::default()).unwrap();
        let rgba = decoded.rgba();
        // Corner pixel (0, 0) lies outside the 10x10 red decal and shows the green plate.
        assert_eq!(&rgba[..4], &[0x20, 0xa0, 0x40, 255]);
        // Center pixel (1, 1) lies inside the 10x10 red decal and shows red, not green.
        let center = (4 + 1) * 4;
        assert_eq!(&rgba[center..center + 4], &[220, 20, 30, 255]);
    }

    #[test]
    fn mirrored_clipped_and_large_decals_stay_outward_and_within_texture_limits() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 30, "width": 30, "height": 10, "corner": [0, 0, 0]})).unwrap();
        let big_path = write_temp_png("big", &solid_rgba_png(1200, 600, [40, 80, 200, 255]));
        s.execute("canvas.decal", &json!({"path": big_path, "face": [15, 15, 10], "width": 12, "flip": true, "name": "Mirrored"})).unwrap();

        let mut scene = crate::product_scene::extract(&s).unwrap();
        let bodies = scene.meshes.len();
        let textures = apply(&s, &mut scene, None, false, "test").unwrap().unwrap();
        let map = textures.bindings()[0].base_color.as_ref().unwrap();
        assert_eq!(map.dimensions(), [1024, 512], "oversized decal image scales down to TextureMap cap");
        let normal = scene.meshes[bodies].mesh.normals[0];
        assert!(normal.z > 0.99, "mirrored decal on top face still points outward (+Z): {normal:?}");

        // Cut a hole through the mirrored decal's face so it uses a clipped cover, and verify
        // every cover triangle's geometric winding faces outward (+Z).
        s.execute("sketch.create", &json!({"plane": {"face": [15, 15, 10]}})).unwrap();
        s.execute("sketch.circle.center", &json!({"center": [15, 15], "radius": 2})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("solid.extrude", &json!({"distance": 10, "operation": "cut", "direction": "negative"})).unwrap();

        let mut cut_scene = crate::product_scene::extract(&s).unwrap();
        let cut_bodies = cut_scene.meshes.len();
        let cut_textures = apply(&s, &mut cut_scene, None, false, "test").unwrap().unwrap();
        assert_eq!(cut_textures.bindings().len(), 1);
        let mesh = &cut_scene.meshes[cut_bodies].mesh;
        assert!(mesh.triangles.len() > 2, "mirrored cutout produces clipped cover triangulation");
        for &[i0, i1, i2] in &mesh.triangles {
            let p0 = mesh.positions[i0 as usize];
            let p1 = mesh.positions[i1 as usize];
            let p2 = mesh.positions[i2 as usize];
            let tri_normal = (p1 - p0).cross(p2 - p0);
            assert!(tri_normal.z > 0.0, "mirrored cover triangle must wind outward (+Z), got {tri_normal:?}");
        }
    }

    #[test]
    fn control_chars_and_long_canvas_names_still_render_with_bounded_identity() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 30, "width": 30, "height": 10, "corner": [0, 0, 0]})).unwrap();
        let png_path = write_temp_png("weird-name", &solid_rgba_png(4, 4, [180, 50, 90, 255]));
        let long_name = format!("line1\nline2\t{}", "x".repeat(1200));
        s.execute("canvas.decal", &json!({"path": png_path, "face": [15, 15, 10], "width": 10, "name": long_name})).unwrap();

        let mut scene = crate::product_scene::extract(&s).unwrap();
        let textures = apply(&s, &mut scene, None, false, "test").unwrap().unwrap();
        let name = &textures.bindings()[0].body_name;
        assert!(!name.is_empty() && name.len() <= 1024, "render identity must be bounded: len={}", name.len());
        assert!(!name.chars().any(char::is_control), "render identity must not contain control chars: {name:?}");
    }

    #[test]
    fn decals_beyond_shared_texture_budget_are_omitted_without_failing_render() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 40, "height": 10, "corner": [0, 0, 0]})).unwrap();
        let p1 = write_temp_png("budget-1", &solid_rgba_png(4, 4, [200, 30, 30, 255]));
        let p2 = write_temp_png("budget-2", &solid_rgba_png(4, 4, [30, 200, 30, 255]));
        s.execute("canvas.decal", &json!({"path": p1, "face": [10, 20, 10], "width": 8, "name": "First"})).unwrap();
        s.execute("canvas.decal", &json!({"path": p2, "face": [30, 20, 10], "width": 8, "name": "Second"})).unwrap();

        // Each 4x4 map uses 4 * 4 * 16 = 256 linear pixel bytes; cap at 300 so only the first fits.
        let mut scene = crate::product_scene::extract(&s).unwrap();
        let bodies = scene.meshes.len();
        let textures = apply_with_budget(&s, &mut scene, None, false, MAX_TEXTURE_SOURCE_BYTES, 300, "test").unwrap().unwrap();
        assert_eq!(textures.bindings().len(), 1);
        assert_eq!(scene.meshes.len(), bodies + 1);
    }
}
