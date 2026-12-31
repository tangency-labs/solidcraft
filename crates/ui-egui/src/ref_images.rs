//! Canvases and decals: the design's reference images. With the GPU viewport they are textured
//! quads in the 3D pass (the model hides them); the CPU viewport draws them over its image.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, mpsc};

use cad_values::Vec3;
use egui::{Color32, Mesh, Shape, TextureHandle, TextureId, pos2};
use solidcraft_engine::cmd::straightened_view;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::doc::{
    blob::Blob,
    canvas::{Canvas, CanvasPerspective},
};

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
    /// How the photo is laid flat (#39296).
    perspective: Option<CanvasPerspective>,
    picture: Picture,
    /// Decode error waiting to be reported once to the user via [`report_decode_errors`].
    error: Option<String>,
    reported: bool,
}

impl Cached {
    /// Whether it holds the picture `c` shows.
    fn shows(&self, c: &Canvas) -> bool {
        std::ptr::eq(self.data.as_bytes(), c.bytes()) && self.orientation == c.orientation && self.perspective == c.perspective
    }

    /// The pixels of `c`, which this holds the picture of, or why there are none.
    fn shown(&mut self, c: &Canvas) -> Option<Decoded> {
        let shown = self.picture.shown();
        if matches!(self.picture, Picture::Ready(None)) && self.error.is_none() {
            self.error = Some(cant_be_shown(c, "its photo can't be read"));
        }
        shown
    }
}

/// A canvas's picture for the view.
enum Picture {
    Ready(Option<Decoded>),
    /// Being laid flat on a thread of its own: nothing shows until it is there.
    Working(mpsc::Receiver<Option<image::RgbaImage>>),
}

thread_local! {
    /// The pictures by canvas id: canvases of several open designs can have the same one.
    static PIXELS: RefCell<HashMap<ObjectId, Vec<Cached>>> = RefCell::new(HashMap::new());
    /// egui textures for the CPU path, by canvas id, with the version they hold.
    static TEX: RefCell<HashMap<ObjectId, (u64, TextureHandle)>> = RefCell::new(HashMap::new());
    /// The trace mask has its own texture namespace and lifetime, independent of saved canvases.
    static TRACE_TEX: RefCell<Option<(u64, u64, TextureHandle, egui::Context)>> = const { RefCell::new(None) };
    static VERSION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// The part of each canvas its face shows ([`cover`]), by canvas id.
    static COVER: RefCell<HashMap<ObjectId, CachedCover>> = RefCell::new(HashMap::new());
}

/// The key the GPU viewport keeps canvas `id`'s texture under ([`GpuImage::id`], 64 bits): the
/// id's two halves folded together, which is a numbered id's own number (#1017).
pub(crate) fn gpu_key(id: ObjectId) -> u64 {
    let bits = id.bits();
    (bits >> 64) as u64 ^ bits as u64
}

/// The part of a canvas on a face that the face shows, in image coordinates (`None`: all of it).
type Cover = Option<Arc<Vec<[[f32; 2]; 3]>>>;

/// A canvas's [`Cover`] with what it was worked out from: the model (held weakly: its allocation is
/// not reused for another, and a closed design's is freed) and the canvas's placement.
struct CachedCover {
    state: std::sync::Weak<solidcraft_engine::doc::ModelState>,
    placed: Canvas,
    cover: Cover,
}

/// Matches `image::Limits::default()` so every canvas, review picture, shader texture, and
/// background accepted on `main` keeps opening while oversized images fail before decoding.
pub(crate) const MAX_IMAGE_ALLOC: u64 = 512 << 20;

fn bounded_decoder<'a>(bytes: &'a [u8], allowed: &[image::ImageFormat]) -> Result<impl image::ImageDecoder + 'a, String> {
    use image::ImageDecoder as _;
    let format = image::guess_format(bytes).map_err(|e| e.to_string())?;
    if !allowed.contains(&format) {
        return Err(format!("unsupported image format: {format:?}"));
    }
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_IMAGE_ALLOC);
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 {
        return Err(format!("the picture has no pixels ({w} x {h})"));
    }
    if decoder.total_bytes() > MAX_IMAGE_ALLOC {
        return Err(format!("the picture is too large ({w} x {h} pixels)"));
    }
    Ok(decoder)
}

/// Decode an image only after verifying its format allowlist, header dimensions, and
/// `image::Limits` allocation cap.
pub(crate) fn decode_bounded(bytes: &[u8], allowed: &[image::ImageFormat]) -> Result<image::DynamicImage, String> {
    image::DynamicImage::from_decoder(bounded_decoder(bytes, allowed)?).map_err(|e| e.to_string())
}

/// [`decode_bounded`] followed by EXIF upright orientation.
pub(crate) fn decode_bounded_upright(bytes: &[u8], allowed: &[image::ImageFormat]) -> Result<image::DynamicImage, String> {
    solidcraft_engine::render::image_orientation::upright(bounded_decoder(bytes, allowed)?).map(|(img, _)| img).map_err(|e| e.to_string())
}

// Codec features are unified across crates. Enabling bounded HDR preparation must
// not route HDR through this synchronous whole-image canvas decoder.
pub(crate) fn decode_reference_checked(bytes: &[u8]) -> Result<image::DynamicImage, String> {
    decode_bounded(bytes, &[image::ImageFormat::Png, image::ImageFormat::Jpeg])
}

#[cfg(test)]
fn decode_reference(bytes: &[u8]) -> Option<image::DynamicImage> {
    decode_reference_checked(bytes).ok()
}

/// `c`'s picture as it shows, at most `MAX_SIDE` on a side: decoded and turned by its orientation
/// (#19112). One taken at an angle is laid flat on a thread of its own, and is `None` until that
/// is done ([`preparing`]).
fn pixels(c: &Canvas) -> Option<Decoded> {
    PIXELS.with(|m| {
        let mut m = m.borrow_mut();
        let known = m.entry(c.id).or_default();
        if let Some(cached) = known.iter_mut().find(|cached| cached.shows(c)) {
            return cached.shown(c);
        }
        let (picture, error) = if c.straightened().is_some() {
            (laid_flat(c), None)
        } else {
            match decode_reference_checked(c.bytes()) {
                Ok(mut i) => {
                    solidcraft_engine::render::image_orientation::turn(&mut i, c.orientation);
                    let i = if i.width() > MAX_SIDE || i.height() > MAX_SIDE { i.thumbnail(MAX_SIDE, MAX_SIDE) } else { i };
                    (Picture::Ready(Some(decoded(i.to_rgba8()))), None)
                }
                Err(e) => (Picture::Ready(None), Some(cant_be_shown(c, &e))),
            }
        };
        let (data, perspective) = (c.data.clone(), c.perspective.clone());
        let mut cached = Cached { data, orientation: c.orientation, perspective, picture, error, reported: false };
        let shown = cached.shown(c);
        known.push(cached);
        shown
    })
}

/// What the user is told of a canvas that shows nothing.
fn cant_be_shown(c: &Canvas, why: &str) -> String {
    let label = if c.name.trim().is_empty() { format!("Canvas {}", c.id) } else { format!("Canvas '{}'", c.name) };
    format!("{label} can't be shown: {why}")
}

impl Picture {
    /// The pixels, taken over from the thread that made them once it is done.
    fn shown(&mut self) -> Option<Decoded> {
        if let Picture::Working(done) = self {
            match done.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(mpsc::TryRecvError::Disconnected) => *self = Picture::Ready(None),
                Ok(picture) => *self = Picture::Ready(picture.map(decoded)),
            }
        }
        match self {
            Picture::Ready(decoded) => decoded.clone(),
            Picture::Working(_) => None,
        }
    }
}

/// `c`'s photo being laid flat beside the window (#39296). Without a thread for it, as in the
/// browser, it is done here.
fn laid_flat(c: &Canvas) -> Picture {
    let (tx, rx) = mpsc::channel();
    let photo = c.clone();
    let work = move || {
        let _ = tx.send(straightened_view(&photo, MAX_SIDE));
    };
    match crate::worker::spawn("canvas-straighten", work) {
        Ok(()) => Picture::Working(rx),
        Err(_) => Picture::Ready(straightened_view(c, MAX_SIDE).map(decoded)),
    }
}

/// `rgba` as a new version of a canvas's pixels.
fn decoded(rgba: image::RgbaImage) -> Decoded {
    let version = VERSION.with(|v| {
        v.set(v.get() + 1);
        v.get()
    });
    (version, [rgba.width(), rgba.height()], Arc::new(rgba.into_raw()))
}

/// Whether a visible canvas's photo is still being laid flat, started now if it wasn't: a
/// screenshot waits for it.
pub(crate) fn preparing(app: &SolveApp) -> bool {
    // Each is started, not only the first.
    straightened(app).filter(|c| pixels(c).is_none() && working(c)).count() > 0
}

/// Whether the view needs another frame for a photo being laid flat: it is not there yet, or came
/// in only now, after this frame's pictures were taken.
fn awaited(app: &SolveApp) -> bool {
    let missing = straightened(app).any(working);
    preparing(app) || missing
}

/// The visible canvases that show their photo laid flat.
fn straightened(app: &SolveApp) -> impl Iterator<Item = &Canvas> {
    app.session.doc.canvases.iter().filter(|c| c.perspective.is_some() && c.visible && c.opacity > 0.0)
}

/// Whether `c`'s photo is being laid flat, as far as the view knows ([`pixels`] asks again).
fn working(c: &Canvas) -> bool {
    PIXELS.with(|m| m.borrow().get(&c.id).is_some_and(|known| known.iter().any(|p| p.shows(c) && matches!(p.picture, Picture::Working(_)))))
}

/// Push any newly cached canvas decode failures to the user-visible message log once each.
pub(crate) fn report_decode_errors(app: &mut SolveApp) {
    let errors: Vec<String> = PIXELS.with(|m| {
        let mut m = m.borrow_mut();
        m.values_mut()
            .flatten()
            .filter_map(|cached| {
                if cached.reported {
                    return None;
                }
                let err = cached.error.clone()?;
                cached.reported = true;
                Some(err)
            })
            .collect()
    });
    let now = crate::now_ms();
    for err in errors {
        app.messages.push(&err, true, now);
    }
}

fn forget_removed(app: &SolveApp) {
    let doc = &app.session.doc;
    // Laying a photo flat takes a while, so the designs in the other tabs keep theirs, done or not;
    // the rest is read again quickly.
    let elsewhere = app.docs.background().flat_map(|s| s.doc.canvases.iter()).filter(|c| c.perspective.is_some());
    let kept: Vec<&Canvas> = doc.canvases.iter().chain(elsewhere).collect();
    PIXELS.with(|m| {
        m.borrow_mut().retain(|id, known| {
            known.retain(|cached| kept.iter().any(|c| c.id == *id && cached.shows(c)));
            !known.is_empty()
        });
    });
    TEX.with(|t| t.borrow_mut().retain(|id, _| doc.canvases.iter().any(|c| c.id == *id)));
    COVER.with(|t| t.borrow_mut().retain(|id, _| doc.canvases.iter().any(|c| c.id == *id)));
    let tracing = app.tree.canvas_panel.as_ref().is_some_and(|p| {
        p.trace
            && !app.session.folder_hidden(crate::browser::CANVASES)
            && doc.canvases.iter().any(|c| c.id == p.canvas && c.visible && c.opacity > 0.0)
    });
    if !tracing {
        TRACE_TEX.with(|t| *t.borrow_mut() = None);
    }
}

/// The part of canvas `c` its face shows, a hole cut after it left out (#25562): the face's
/// region in image coordinates ([`solidcraft_engine::doc::Document::canvas_face_cover`]),
/// worked out again only when the model or the canvas's placement changes. `None` for a canvas
/// on any other plane: all of it shows.
fn cover(app: &SolveApp, c: &Canvas, state: &Arc<solidcraft_engine::doc::ModelState>) -> Cover {
    // The placement without the picture, which the cover does not depend on.
    let placed = Canvas { data: Default::default(), ..c.clone() };
    COVER.with(|m| {
        if let Some(cached) = m.borrow().get(&c.id)
            && std::ptr::eq(cached.state.as_ptr(), Arc::as_ptr(state))
            && cached.placed == placed
        {
            return cached.cover.clone();
        }
        let doc = &app.session.doc;
        let (vals, _) = doc.param_values();
        let cover =
            doc.canvas_face_cover(&vals, c, state).map(|tris| Arc::new(tris.into_iter().map(|t| t.map(|p| p.map(|x| x as f32))).collect::<Vec<_>>()));
        m.borrow_mut().insert(c.id, CachedCover { state: Arc::downgrade(state), placed, cover: cover.clone() });
        cover
    })
}

/// Whether `body` is drawn without faces (Wireframe, its own style or the view's), so no picture
/// on a face of it either (#25562).
fn faces_hidden(app: &SolveApp, body: &str) -> bool {
    crate::viewport::body_style(app, body) == solidcraft_engine::schema::view_navigation::VisualStyle::Wireframe.index()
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
    edited
        || match face_body(app, c) {
            Some(body) if c.on_face() => !faces_hidden(app, &body) && app.session.body_visible(&body),
            // A picture on a plane offset from a face is a reference: only an Isolate hides it.
            Some(body) => !isolated || app.session.body_visible(&body),
            None => !isolated,
        }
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
            PlaneRef::Offset { base, .. }
            | PlaneRef::Flipped { base, .. }
            | PlaneRef::AtAngle { base, .. }
            | PlaneRef::Attached { base, .. }
            | PlaneRef::ThroughPoint { base, .. } => plane = base,
            PlaneRef::Face { at, name: Some(name), anchor: None, .. } => {
                let hit = solidcraft_engine::doc::naming::locate_face(&state, name, *at)?;
                return state.bodies.get(hit.body).map(|b| b.name.clone());
            }
            _ => return None,
        }
    }
}

/// Every visible placement of every drawn canvas or decal: `(canvas, world_corners, cover)`.
///
/// A canvas or decal belonging to a component is drawn at every active visible occurrence of that
/// component (including copies, patterns, nested subassemblies, pending moves and exploded views),
/// not only its first occurrence (#25030). Hidden occurrences hide their decals; under an Isolate
/// that hides other parts (#24879), a decal stays on placements whose body is still shown.
///
/// A picture on a face is part of its body's look (#25562): it shows only the part of the face
/// there is (`cover`), hides with its body, and is not drawn where its body is in Wireframe, which draws no faces.
/// A picture on any other plane is a reference and stays. The one being edited stays in sight.
fn placed_canvases(app: &SolveApp) -> Vec<(&Canvas, solidcraft_engine::doc::canvas::CanvasCorners, Cover)> {
    placed_canvases_filtered(app, false)
}

fn placed_canvases_filtered(app: &SolveApp, decals_only: bool) -> Vec<(&Canvas, solidcraft_engine::doc::canvas::CanvasCorners, Cover)> {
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
    let isolated = !decals_only && app.session.visibility.before_isolate.is_some() && app.preferences.isolate_others == IsolateShow::Hidden;
    let world_names = std::cell::OnceCell::new();
    let names = || world_names.get_or_init(|| WorldNames::new(&placed, &state));
    let owned: Option<Vec<(u64, String)>> =
        isolated.then(|| placed.model_body_components(&state).into_iter().zip(state.bodies.iter().map(|b| b.name.clone())).collect());

    let mut out = Vec::new();
    for c in &doc.canvases {
        if !c.visible || doc.canvas_rolled_back(c) {
            continue;
        }
        // An anchored canvas follows its sketch's points in the sketch's component frame.
        let Ok((owner, local)) = doc.canvas_local_corners(&vals, c, &state) else { continue };
        let edited = !decals_only && app.tree.canvas_panel.as_ref().is_some_and(|p| p.canvas == c.id);
        let face_own = face_body(app, c);
        // On the face itself, not on a plane offset from it, the picture is part of the body's look.
        let decal = face_own.is_some() && c.on_face();
        if decals_only && !decal {
            continue;
        }
        if decal && !decals_only && !edited && face_own.as_deref().is_some_and(|body| faces_hidden(app, body)) {
            continue;
        }
        // Moved off its face in the Canvas panel, the picture being edited shows whole, so the
        // edit stays in sight. So does one whose points are being picked (Calibrate and
        // Straighten): they can lie outside the face (#30270).
        let picking = edited && app.tree.canvas_panel.as_ref().is_some_and(|p| p.picks_points());
        let shown = if decal && !picking { cover(app, c, &state).filter(|region| !(edited && region.is_empty())) } else { None };
        if decals_only && shown.as_ref().is_some_and(|region| region.is_empty()) {
            continue;
        }
        // A picture on a plane derived from a face hides with the body only under an Isolate (#24879).
        let face_own = face_own.filter(|_| decal || isolated);

        for (comp, path, m) in &placements {
            if *comp != owner {
                continue;
            }
            if !path.is_empty() && !app.session.occurrence_visible(path) {
                continue;
            }
            let kept = edited
                || match (&face_own, &owned) {
                    (Some(own_body), _) => app.session.body_visible(&names().name(own_body, owner, path)),
                    // A linked part's decal sits on a fixed plane in the part's own frame rather
                    // than a face anchor; under an Isolate, keep it on placements that still have
                    // a visible body.
                    (None, Some(owned)) => {
                        owner != 0
                            && placements.iter().any(|(bc, bpath, _)| {
                                bpath.starts_with(path)
                                    && owned
                                        .iter()
                                        .any(|(body_comp, name)| *body_comp == *bc && app.session.body_visible(&names().name(name, *bc, bpath)))
                            })
                    }
                    (None, None) => true,
                };
            if !kept {
                continue;
            }
            let corners = if is_identity(m) { local } else { local.map(|p| apply_point(m, p)) };
            out.push((c, corners, shown.clone()));
        }
    }
    out
}

/// The visible face-attached decals as GPU quads, for the Render workspace live preview.
/// Reference canvases (not directly on a face) and trace overlays are left out.
pub fn decal_gpu_images(app: &SolveApp) -> Vec<GpuImage> {
    forget_removed(app);
    placed_canvases_filtered(app, true)
        .into_iter()
        .filter(|(c, _, _)| c.opacity > 0.0)
        .filter_map(|(c, corners, region)| {
            let (version, size, rgba) = pixels(c)?;
            let region = placed_cover(corners, &region);
            let corners = corners.map(|p| [p.x as f32, p.y as f32, p.z as f32]);
            Some(GpuImage {
                id: gpu_key(c.id),
                version,
                size,
                rgba,
                corners,
                opacity: c.opacity.clamp(0.0, 1.0) as f32,
                region,
                moved_by: Vec::new(),
                tiled: false,
            })
        })
        .collect()
}

/// The visible canvases as GPU quads.
pub fn gpu_images(app: &SolveApp) -> Vec<GpuImage> {
    forget_removed(app);
    placed_canvases(app)
        .into_iter()
        .filter(|(c, _, _)| c.opacity > 0.0)
        .flat_map(|(c, corners, region)| {
            let Some((version, size, rgba)) = pixels(c) else { return Vec::new() };
            let region = placed_cover(corners, &region);
            let corners = corners.map(|p| [p.x as f32, p.y as f32, p.z as f32]);
            let image = GpuImage {
                id: gpu_key(c.id),
                version,
                size,
                rgba,
                corners,
                opacity: c.opacity.clamp(0.0, 1.0) as f32,
                region: region.clone(),
                moved_by: Vec::new(),
                tiled: false,
            };
            // Keep the mask next to its reference image so later images retain their draw order;
            // it covers the same part of the picture.
            let overlay = crate::browser_canvas::trace_overlay(app, c.id).map(|mut overlay| {
                overlay.corners = corners;
                overlay.region = region;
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

/// The point at image coordinates `(s, t)` of a picture whose bottom-left, bottom-right and
/// top-left corners are these.
fn picture_point(bl: Vec3, br: Vec3, tl: Vec3) -> impl Fn(f64, f64) -> [f64; 3] {
    let arr = |p: Vec3| [p.x, p.y, p.z];
    let (corner, u, v) = (arr(bl), arr(br - bl), arr(tl - bl));
    move |s, t| solidcraft_kernel::affine::parallelogram_point(corner, u, v, s, t)
}

/// A cover's triangles placed on a picture with these corners, each corner `[x, y, z, s, t]`.
fn placed_cover(corners: [Vec3; 4], cover: &Cover) -> Option<Arc<Vec<[[f32; 5]; 3]>>> {
    let [bl, br, _, tl] = corners;
    let at = picture_point(bl, br, tl);
    let tris = cover.as_deref()?;
    Some(Arc::new(
        tris.iter()
            .map(|tri| {
                tri.map(|[s, t]| {
                    let [x, y, z] = at(f64::from(s), f64::from(t));
                    [x as f32, y as f32, z as f32, s, t]
                })
            })
            .collect(),
    ))
}

/// Both the picture and its mask use the same subdivided mesh and UV orientation: the whole
/// quad, or the part of it its face shows (`region`, in image coordinates, #25562).
fn paint_quad(painter: &egui::Painter, proj: &Proj, corners: [Vec3; 4], region: Option<&[[[f32; 2]; 3]]>, texture: TextureId, opacity: f32) {
    let [bl, br, _, tl] = corners;
    let at = picture_point(bl, br, tl);
    let tint = Color32::from_white_alpha((opacity.clamp(0.0, 1.0) * 255.0) as u8);
    // The point of the picture at image coordinates (s, t), on the screen.
    let vertex = |s: f64, t: f64| {
        let [x, y, z] = at(s, t);
        proj.to_screen(Vec3::new(x, y, z)).map(|q| egui::epaint::Vertex { pos: q, uv: pos2(s as f32, 1.0 - t as f32), color: tint })
    };
    let mut mesh = Mesh::with_texture(texture);
    // Behind the camera: skip rather than draw a torn image.
    let ok = match region {
        None => grid(&mut mesh, vertex),
        Some(tris) => cover_mesh(&mut mesh, tris, vertex),
    };
    if ok {
        painter.add(Shape::mesh(mesh));
    }
}

/// CPU viewport only: the images over the rendered model. Either viewport is drawn again until a
/// photo being laid flat shows.
pub fn show(app: &SolveApp, ui: &egui::Ui, painter: &egui::Painter, proj: &Proj) {
    if awaited(app) {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
    }
    if app.viewport.gpu.is_some() {
        return;
    }
    forget_removed(app);
    for (c, corners, region) in placed_canvases(app) {
        let Some(tex) = texture(ui.ctx(), c) else { continue };
        paint_quad(painter, proj, corners, region.as_deref().map(Vec::as_slice), tex, c.opacity as f32);
        if let Some(image) = crate::browser_canvas::trace_overlay(app, c.id) {
            let tex = trace_texture(ui.ctx(), &image);
            paint_quad(painter, proj, corners, region.as_deref().map(Vec::as_slice), tex, image.opacity);
        }
    }
}

/// The whole picture as a grid of `CELLS` by `CELLS` cells, so perspective bends it only
/// slightly. False when a point is behind the camera.
fn grid(mesh: &mut Mesh, vertex: impl Fn(f64, f64) -> Option<egui::epaint::Vertex>) -> bool {
    for j in 0..=CELLS {
        for i in 0..=CELLS {
            let Some(q) = vertex(i as f64 / CELLS as f64, j as f64 / CELLS as f64) else { return false };
            mesh.vertices.push(q);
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
    true
}

/// The part of the picture its face shows (`tris`, in image coordinates), each triangle cut
/// into `SPLIT` by `SPLIT` smaller ones along its sides, so perspective bends it only slightly,
/// as [`grid`] does for the whole picture. False when a point is behind the camera.
fn cover_mesh(mesh: &mut Mesh, tris: &[[[f32; 2]; 3]], vertex: impl Fn(f64, f64) -> Option<egui::epaint::Vertex>) -> bool {
    const SPLIT: u32 = 4;
    // Where row j of a triangle's grid starts: rows 0 to j - 1 hold SPLIT + 1, SPLIT, … points.
    let row = |j: u32| j * (SPLIT + 1) - j * j.saturating_sub(1) / 2;
    for [a, b, c] in tris.iter().map(|t| t.map(|[s, t]| Vec3::new(f64::from(s), f64::from(t), 0.0))) {
        let first = mesh.vertices.len() as u32;
        // The triangle's points a + (b - a) i / SPLIT + (c - a) j / SPLIT, in image coordinates.
        let at = picture_point(a, b, c);
        for j in 0..=SPLIT {
            for i in 0..=SPLIT - j {
                let [s, t, _] = at(f64::from(i) / f64::from(SPLIT), f64::from(j) / f64::from(SPLIT));
                let Some(q) = vertex(s, t) else { return false };
                mesh.vertices.push(q);
            }
        }
        for j in 0..SPLIT {
            let (here, next) = (first + row(j), first + row(j + 1));
            for i in 0..SPLIT - j {
                mesh.add_triangle(here + i, here + i + 1, next + i);
                if i + 1 < SPLIT - j {
                    mesh.add_triangle(here + i + 1, next + i + 1, next + i);
                }
            }
        }
    }
    true
}

#[cfg(test)]
mod codec_tests {
    use super::decode_reference;

    #[test]
    fn trace_texture_updates_in_place_and_is_released_after_closing_the_tool() {
        use std::sync::Arc;

        let h = crate::scenario::Harness::new();
        let mut image = crate::gpu::GpuImage {
            id: u64::MAX,
            version: 1,
            size: [2, 2],
            rgba: Arc::new(vec![0; 16]),
            corners: [[0.0; 3]; 4],
            opacity: 1.0,
            region: None,
            moved_by: Vec::new(),
            tiled: false,
        };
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
        let image = images.iter().find(|i| i.id == super::gpu_key(canvas.id)).unwrap();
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
        let id =
            super::ObjectId::from_json(&h.app.run("canvas.insert", json!({"path": data, "plane": "XY", "width": 40})).unwrap()["canvas"]).unwrap();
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

    /// A hole cut after a decal shows through it (#25562, the issue's own steps): the decal is
    /// drawn only on the part of its face there is. The 400 × 200 picture is 20 mm wide, so
    /// 20 × 10 mm, centred on the hole of 6 mm: in image coordinates the hole is the ellipse about
    /// (0.5, 0.5) with radii 3/20 across and 3/10 up, a share π · 3² / (20 · 10) of the picture.
    #[test]
    fn a_hole_cut_after_a_decal_is_left_out_of_it() {
        use serde_json::json;

        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(400, 200).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let data = crate::scenario::image_file(png.get_ref());
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10, "name": "Box"})).unwrap();
        h.app.run("canvas.decal", json!({"path": data, "face": [20, 15, 10], "width": 20, "name": "Decal"})).unwrap();

        // A region's triangles in image coordinates, their area, and whether one of them holds a
        // point, as the kernel reads them.
        use cad_values::{Loop2, Vec2};
        use solidcraft_kernel::affine::{loop_holds, loop_signed_area};
        let loops = |r: &[[[f32; 5]; 3]]| -> Vec<Loop2> {
            r.iter().map(|tri| Loop2::polygon(&tri.map(|[_, _, _, s, t]| Vec2::new(f64::from(s), f64::from(t))))).collect()
        };
        let area = |tris: &[Loop2]| -> f64 { tris.iter().map(|l| loop_signed_area(l).unwrap().value.abs()).sum() };
        let holds = |tris: &[Loop2], [x, y]: [f64; 2]| tris.iter().any(|l| loop_holds(l, Vec2::new(x, y)) == Some(true));

        let images = super::gpu_images(&h.app);
        assert_eq!(images.len(), 1);
        let whole = loops(&images[0].region.clone().expect("a decal on a face is drawn on its face"));
        assert!((area(&whole) - 1.0).abs() < 1e-6, "the face holds the whole picture: {}", area(&whole));

        h.app.run("solid.hole", json!({"position": [20, 15, 10], "diameter": 6, "body": "Body1"})).unwrap();
        let images = super::gpu_images(&h.app);
        assert_eq!(images.len(), 1, "the decal is still drawn");
        let placed = images[0].region.clone().expect("a decal on a face is drawn on its face");
        assert!(placed.iter().flatten().all(|p| (p[2] - 10.0).abs() < 1e-4), "every corner is on the top face");
        let cut = loops(&placed);
        for inside in [[0.5, 0.5], [0.6, 0.5], [0.5, 0.25], [0.4, 0.7]] {
            assert!(!holds(&cut, inside), "the hole shows at {inside:?}");
        }
        for outside in [[0.05, 0.05], [0.95, 0.5], [0.5, 0.9], [0.3, 0.3]] {
            assert!(holds(&cut, outside), "the face shows the picture at {outside:?}");
        }
        // The hole's outline is read as points on it, so the hole left out is a little smaller
        // than the circle; never larger.
        let hole = std::f64::consts::PI * 9.0 / 200.0;
        let missing = 1.0 - area(&cut);
        assert!(missing <= hole + 1e-6 && missing > 0.98 * hole, "left out {missing}, the hole is {hole}");
    }

    /// A decal moved off its face draws nothing, unless it is the one being edited in the Canvas
    /// panel: that one shows whole, so the edit stays in sight (#25562).
    #[test]
    fn a_decal_moved_off_its_face_shows_whole_while_it_is_edited() {
        use serde_json::json;

        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(4, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let data = crate::scenario::image_file(png.get_ref());
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
        h.app.run("canvas.decal", json!({"path": data, "face": [20, 15, 10], "width": 20, "name": "Decal"})).unwrap();
        let id = h.app.session.doc.canvases[0].id;
        h.app.run("canvas.edit", json!({"canvas": id, "center": [500, 500]})).unwrap();

        let images = super::gpu_images(&h.app);
        assert_eq!(images.len(), 1);
        assert!(images[0].region.as_deref().is_some_and(Vec::is_empty), "off its face, none of the decal is drawn");

        h.app.tree.canvas_panel = Some(crate::browser::CanvasPanel::new(&h.app, id, false));
        let images = super::gpu_images(&h.app);
        assert_eq!(images.len(), 1);
        assert!(images[0].region.is_none(), "the decal being edited shows whole");
    }

    /// A decal reaching past its face shows whole while Calibrate picks its points, and is cut
    /// to the face again afterwards (#30270).
    #[test]
    fn a_decal_shows_whole_while_it_is_calibrated() {
        use serde_json::json;

        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(4, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let data = crate::scenario::image_file(png.get_ref());
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
        h.app.run("canvas.decal", json!({"path": data, "face": [20, 15, 10], "width": 100, "name": "Decal"})).unwrap();
        let id = h.app.session.doc.canvases[0].id;
        assert!(super::gpu_images(&h.app)[0].region.is_some(), "cut to the face");

        h.app.tree.canvas_panel = Some(crate::browser::CanvasPanel::new(&h.app, id, true));
        assert!(super::gpu_images(&h.app)[0].region.is_none(), "whole while its points are picked");

        h.app.tree.canvas_panel = None;
        assert!(super::gpu_images(&h.app)[0].region.is_some(), "cut to the face again");
    }

    /// A decal is part of its body's look (#25562): it hides with the body and in Wireframe,
    /// which draws no faces. A canvas on an origin plane, or on a plane offset from a face, is a
    /// reference and stays in both.
    #[test]
    fn a_decal_hides_with_its_body_and_in_wireframe_but_a_canvas_stays() {
        use serde_json::json;
        use solidcraft_engine::schema::view_navigation::VisualStyle;

        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(4, 2).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let data = crate::scenario::image_file(png.get_ref());
        let mut h = crate::scenario::Harness::new();
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
        h.app.run("canvas.decal", json!({"path": data, "face": [20, 15, 10], "width": 20, "name": "Decal"})).unwrap();
        h.app.run("canvas.insert", json!({"path": data, "plane": "XY", "width": 60, "name": "Reference"})).unwrap();
        // On a plane 2 mm above the face, not on the face: a reference too.
        h.app.run("canvas.insert", json!({"path": data, "plane": {"face": [20, 15, 10]}, "offset": 2, "width": 20, "name": "Offset"})).unwrap();
        let body = h.app.session.model.state().bodies[0].name.clone();
        let drawn = |app: &crate::SolveApp| -> Vec<String> {
            let mut names: Vec<String> = app.session.doc.canvases.iter().filter(|c| super::drawn(app, c)).map(|c| c.name.clone()).collect();
            names.sort();
            let images = super::gpu_images(app);
            assert_eq!(images.len(), names.len(), "{names:?}");
            let clipped = images.iter().filter(|i| i.region.is_some()).count();
            assert_eq!(clipped, usize::from(names.iter().any(|n| n == "Decal")), "only the decal is clipped to its face");
            names
        };
        assert_eq!(drawn(&h.app), ["Decal", "Offset", "Reference"]);

        h.app.run("browser.visibility", json!({"visible": false, "items": [body]})).unwrap();
        assert_eq!(drawn(&h.app), ["Offset", "Reference"], "the hidden body's decal goes with it");
        h.app.run("browser.visibility", json!({"visible": true, "items": [body]})).unwrap();
        assert_eq!(drawn(&h.app), ["Decal", "Offset", "Reference"]);

        h.app.ui.visual_style = VisualStyle::Wireframe.index();
        assert_eq!(drawn(&h.app), ["Offset", "Reference"], "Wireframe draws no faces, so no decal");
        h.app.ui.visual_style = VisualStyle::ShadedWithEdges.index();
        assert_eq!(drawn(&h.app), ["Decal", "Offset", "Reference"]);

        // The body's own style counts as the view's does, and only while the view uses it.
        h.app.run("body.visual_style", json!({"body": body, "style": "wireframe"})).unwrap();
        assert_eq!(drawn(&h.app), ["Offset", "Reference"], "the body alone in Wireframe draws no faces either");
        h.app.ui.use_body_styles = false;
        assert_eq!(drawn(&h.app), ["Decal", "Offset", "Reference"]);
        h.app.ui.use_body_styles = true;
        h.app.run("body.visual_style", json!({"body": body, "style": "shaded"})).unwrap();
        h.app.ui.visual_style = VisualStyle::Wireframe.index();
        assert_eq!(drawn(&h.app), ["Decal", "Offset", "Reference"], "a shaded body keeps its decal in a Wireframe view");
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

    /// A straightened photo (#39296) is laid flat beside the window: no picture shows until it is
    /// there, a screenshot waits for it, and the photo is back at once when it is taken back.
    /// Without a thread, as in the browser, it is there at once.
    #[test]
    fn a_straightened_photo_is_laid_flat_off_the_window_thread() {
        use serde_json::json;

        // Black above the middle, white below.
        let photo = image::RgbaImage::from_fn(300, 200, |_, y| image::Rgba(if y < 100 { [0, 0, 0, 255] } else { [255; 4] }));
        let mut png = std::io::Cursor::new(Vec::new());
        photo.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let mut h = crate::scenario::Harness::new();
        h.app.run("canvas.insert", json!({"path": crate::scenario::image_file(png.get_ref()), "plane": "XY", "width": 60})).unwrap();
        let straighten = |corners: serde_json::Value| json!({"canvas": "Canvas1", "corners": corners, "width": 40, "height": 24});
        assert!(!super::preparing(&h.app), "a photo as taken needs no preparing");

        h.app.run("canvas.straighten_perspective", straighten(json!([[50, 180], [250, 180], [220, 40], [80, 40]]))).unwrap();
        // Held back here for as long as it takes to look.
        let c = h.app.session.doc.canvases[0].clone();
        let (done, working) = super::mpsc::channel();
        let picture = super::Picture::Working(working);
        let cached = super::Cached {
            data: c.data.clone(),
            orientation: c.orientation,
            perspective: c.perspective.clone(),
            picture,
            error: None,
            reported: false,
        };
        super::PIXELS.with(|m| m.borrow_mut().insert(c.id, vec![cached]));
        let (shot, _reply) = crate::control::ControlRequest::new("ui.screenshot", json!({}));
        assert!(super::preparing(&h.app));
        assert!(super::gpu_images(&h.app).is_empty(), "nothing shows until it is laid flat");
        assert!(h.app.request_must_hold(&shot, false, false), "the screenshot waits");
        done.send(super::straightened_view(&c, super::MAX_SIDE)).unwrap();
        assert!(!super::preparing(&h.app));
        assert!(!h.app.request_must_hold(&shot, false, false), "the screenshot goes on");
        let images = super::gpu_images(&h.app);
        let [flat] = images.as_slice() else { panic!("one canvas: {}", images.len()) };
        assert_eq!(flat.size, c.shown_pixels());
        assert_ne!(flat.size, [300, 200]);

        // Again, on its own thread.
        super::PIXELS.with(|m| m.borrow_mut().clear());
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while super::preparing(&h.app) {
            assert!(std::time::Instant::now() < end, "the photo is laid flat");
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let again = super::gpu_images(&h.app);
        assert!(again.len() == 1 && again[0].rgba == flat.rgba, "the same picture");

        let mut other = c.clone();
        other.perspective.as_mut().unwrap().width = 50.0;
        let shown = crate::worker::refused(|| super::pixels(&other)).expect("laid flat here");
        assert_eq!(shown.1, other.shown_pixels());

        h.app.run("canvas.straighten_perspective", straighten(json!(null))).unwrap();
        let images = super::gpu_images(&h.app);
        assert_eq!(images.iter().map(|i| i.size).collect::<Vec<_>>(), [[300, 200]]);
    }

    /// A new canvas's photo, laid flat, whose picture is held back until the test sends it.
    fn held_back(h: &mut crate::scenario::Harness, file: &str) -> (super::Canvas, super::mpsc::Sender<Option<image::RgbaImage>>) {
        use serde_json::json;

        h.app.run("canvas.insert", json!({"path": file, "plane": "XY", "width": 60})).unwrap();
        let corners = json!([[50, 180], [250, 180], [220, 40], [80, 40]]);
        h.app.run("canvas.straighten_perspective", json!({"canvas": "Canvas1", "corners": corners, "width": 40, "height": 24})).unwrap();
        let c = h.app.session.doc.canvases[0].clone();
        let (done, working) = super::mpsc::channel();
        let picture = super::Picture::Working(working);
        let cached = super::Cached {
            data: c.data.clone(),
            orientation: c.orientation,
            perspective: c.perspective.clone(),
            picture,
            error: None,
            reported: false,
        };
        super::PIXELS.with(|m| m.borrow_mut().entry(c.id).or_default().push(cached));
        (c, done)
    }

    /// A photo that can't be laid flat because it can't be read is said once, as any other canvas is
    /// that can't be shown.
    #[test]
    fn a_photo_that_cannot_be_laid_flat_is_said_once() {
        let mut h = crate::scenario::Harness::new();
        let (c, done) = held_back(&mut h, &photo_file());
        h.app.messages.clear();
        let said = |h: &mut crate::scenario::Harness| -> Vec<String> {
            super::report_decode_errors(&mut h.app);
            h.app.messages.iter().filter(|m| m.error).map(|m| m.text.clone()).collect()
        };
        assert!(super::pixels(&c).is_none() && said(&mut h).is_empty(), "nothing is wrong while it is worked on");
        done.send(None).unwrap();
        assert!(super::pixels(&c).is_none());
        said(&mut h);
        assert_eq!(said(&mut h), ["Canvas 'Canvas1' can't be shown: its photo can't be read"]);
    }

    fn photo_file() -> String {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(300, 200, image::Rgba([255; 4])).write_to(&mut png, image::ImageFormat::Png).unwrap();
        crate::scenario::image_file(png.get_ref())
    }

    /// Two open designs whose canvases have the same id: neither's photo being laid flat (#39296)
    /// is given up while the other tab is shown, and each gets its own picture. The work of a
    /// closed one is.
    #[test]
    fn each_open_design_keeps_its_photo_being_laid_flat() {
        use serde_json::json;

        let one_pixel = |v: u8| Some(image::RgbaImage::from_pixel(1, 1, image::Rgba([v, v, v, 255])));
        let file = photo_file();
        let mut h = crate::scenario::Harness::new();
        let (a, done_a) = held_back(&mut h, &file);
        assert!(super::gpu_images(&h.app).is_empty());
        crate::documents::open_tab(&mut h.app, solidcraft_engine::Session::default()).unwrap();
        let (b, done_b) = held_back(&mut h, &file);
        assert_eq!(a.id, b.id, "each design numbers its canvases from the start");
        assert!(super::gpu_images(&h.app).is_empty());

        done_a.send(one_pixel(10)).expect("the first tab's photo is still awaited");
        assert!(super::preparing(&h.app), "the shown tab's own photo is not there yet");
        assert!(super::gpu_images(&h.app).is_empty());
        h.app.run("view.previous_tab", json!({})).unwrap();
        let first = super::gpu_images(&h.app).remove(0);
        assert_eq!(first.rgba[..], [10, 10, 10, 255]);

        done_b.send(one_pixel(20)).expect("so is the second tab's, behind the first");
        h.app.run("view.next_tab", json!({})).unwrap();
        let second = super::gpu_images(&h.app).remove(0);
        assert_eq!(second.rgba[..], [20, 20, 20, 255]);
        h.app.run("view.previous_tab", json!({})).unwrap();
        assert_eq!(super::gpu_images(&h.app).remove(0).version, first.version, "not laid flat again");

        crate::documents::open_tab(&mut h.app, solidcraft_engine::Session::default()).unwrap();
        let (_, never) = held_back(&mut h, &file);
        super::gpu_images(&h.app);
        let tab = h.app.docs.active;
        crate::documents::close(&mut h.app, tab, true);
        super::gpu_images(&h.app);
        assert!(never.send(None).is_err(), "nobody waits for a closed design's");
    }

    /// A photo that is laid flat just after a frame took its pictures (#39296) shows in the next
    /// one, which is asked for; then no more are.
    #[test]
    fn a_photo_laid_flat_after_the_frames_pictures_gets_another_frame() {
        let mut h = crate::scenario::Harness::new();
        let (c, done) = held_back(&mut h, &photo_file());
        assert!(super::awaited(&h.app));
        assert!(super::gpu_images(&h.app).is_empty());
        done.send(super::straightened_view(&c, super::MAX_SIDE)).unwrap();
        assert!(super::awaited(&h.app), "this frame was drawn without it");
        assert_eq!(super::gpu_images(&h.app).len(), 1);
        assert!(!super::awaited(&h.app));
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

    #[test]
    fn bounded_ui_decoders_enforce_header_pixel_caps_and_format_allowlists() {
        let encode = |fmt: image::ImageFormat| -> Vec<u8> {
            let mut buf = std::io::Cursor::new(Vec::new());
            image::DynamicImage::new_rgba8(2, 2).write_to(&mut buf, fmt).unwrap();
            buf.into_inner()
        };
        let png = encode(image::ImageFormat::Png);
        let webp = encode(image::ImageFormat::WebP);
        let bmp = encode(image::ImageFormat::Bmp);
        let tiff = encode(image::ImageFormat::Tiff);
        let hdr = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 1\n\x00\x00\x00\x00";

        let crc32 = |data: &[u8]| -> u32 {
            let mut crc = 0xFFFF_FFFFu32;
            for &b in data {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
                }
            }
            !crc
        };
        let png_with_header = |w: u32, h: u32, bit_depth: u8, color_type: u8| -> Vec<u8> {
            let mut out = png.clone();
            out[16..20].copy_from_slice(&w.to_be_bytes());
            out[20..24].copy_from_slice(&h.to_be_bytes());
            out[24] = bit_depth;
            out[25] = color_type;
            let crc = crc32(&out[12..29]);
            out[29..33].copy_from_slice(&crc.to_be_bytes());
            out
        };
        let bomb_dim = png_with_header(20_000, 20_000, 8, 6);

        // 20,000 x 20,000 RGBA (~1.6 GB) hits the 512 MiB allocation limit (not CRC errors), and HDR hits format allowlist.
        for (bad, must_contain) in [(&bomb_dim[..], "the picture is too large (20000 x 20000 pixels)"), (&hdr[..], "unsupported image format")] {
            let ref_err = super::decode_reference_checked(bad).unwrap_err();
            let thumb_err = crate::review_pins::decode_review_thumb_checked(bad).unwrap_err();
            let mips_err = crate::plugin_shaders::mips(bad, 64).unwrap_err();
            let bg_err = crate::gpu::decode_background(bad, 64).unwrap_err();
            for err in [ref_err, thumb_err, mips_err, bg_err] {
                assert!(err.to_ascii_lowercase().contains(must_contain) && !err.contains("CRC"), "{err}");
            }
        }

        // A solid-colour A0 300 dpi grey scan (9933 x 14043, ~139 MB L8) stays within 512 MiB and decodes.
        let mut scan = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageLuma8(image::GrayImage::new(9_933, 14_043)).write_to(&mut scan, image::ImageFormat::Png).unwrap();
        let decoded_scan = super::decode_reference_checked(scan.get_ref()).unwrap();
        assert_eq!((decoded_scan.width(), decoded_scan.height()), (9_933, 14_043));

        // Canvas decode failures are reported once to app.messages instead of being hidden silently.
        let mut h = crate::scenario::Harness::new();
        h.app.run("canvas.insert", serde_json::json!({"path": crate::scenario::image_file(&png)})).unwrap();
        let mut oversized = h.app.session.doc.canvases[0].clone();
        oversized.name = "Front".into();
        oversized.data = bomb_dim.clone().into();
        h.app.messages.clear();
        assert!(super::pixels(&oversized).is_none());
        super::report_decode_errors(&mut h.app);
        super::report_decode_errors(&mut h.app);
        let reported: Vec<_> = h.app.messages.iter().filter(|m| m.error && m.text.contains("Front")).collect();
        assert_eq!(reported.len(), 1, "decode error must be surfaced once: {reported:?}");
        assert_eq!(reported[0].text, "Canvas 'Front' can't be shown: the picture is too large (20000 x 20000 pixels)");

        // Valid 2x2 PNG succeeds on all 4 decoders.
        assert_eq!(super::decode_reference(&png).unwrap().width(), 2);
        assert_eq!(crate::review_pins::decode_review_thumb(&png).unwrap().width(), 2);
        assert_eq!(crate::plugin_shaders::mips(&png, 64).unwrap()[0].0, [2, 2]);
        assert_eq!(crate::gpu::decode_background(&png, 64).unwrap().resolution(), [2, 2]);

        // WebP allowed in plugin_shaders and background, rejected in ref_images and review_pins.
        assert!(super::decode_reference(&webp).is_none());
        assert!(crate::review_pins::decode_review_thumb(&webp).is_none());
        assert_eq!(crate::plugin_shaders::mips(&webp, 64).unwrap()[0].0, [2, 2]);
        assert_eq!(crate::gpu::decode_background(&webp, 64).unwrap().resolution(), [2, 2]);

        // BMP and TIFF allowed in background (matching Preferences picker), rejected elsewhere.
        for img in [&bmp[..], &tiff[..]] {
            assert!(super::decode_reference(img).is_none());
            assert!(crate::review_pins::decode_review_thumb(img).is_none());
            assert!(crate::plugin_shaders::mips(img, 64).is_err());
            assert_eq!(crate::gpu::decode_background(img, 64).unwrap().resolution(), [2, 2]);
        }
    }
}
