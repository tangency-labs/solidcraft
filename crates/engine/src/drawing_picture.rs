//! A drawing view's shaded pictures (W17b S4, #5624): which pictures a view draws and how each body
//! takes part in each, from its two visual styles and whether reference parts hide the model.
//!
//! - The model is drawn when its style is shaded, reference parts
//!   ([`crate::drawing_view::Shown::reference`]) when theirs is.
//! - The model always hides reference parts behind it; reference parts hide the model only when
//!   `reference_hides_model` is on.
//! - Shaded reference parts that don't hide the model get a picture of their own, drawn first,
//!   under the model's, which leaves them out: so they never cover it.
//!
//! A view's group holds its pictures under its lines ([`picture_items`]), and [`ViewPictures`] has
//! their pixels for a writer: of the parts the view shows, placed by the
//! [`solidcraft_geom::drawing_view::ViewFrame`] that placed the lines. Nothing is kept between exports:
//! each renders again. The sheet page's pictures are drawn a band at a time by the sheet scene's
//! provider ([`crate::drawing_scene::step`]) and kept with their view's lines. The files and the page
//! find a view's pictures by one rule ([`view_pictures`]) and draw each the one way ([`PictureRows`]).

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use cad_values::{Seg2, Vec2};
use solidcraft_doc::drawing::{Drawing, Updates};
use solidcraft_doc::{ModelState, ids};
use solidcraft_geom::drawing_view::ViewFrame;
use solidcraft_geom::paper::{Clip, Group, Item, ObjectKind, Picture, Pictures, Scene};
use solidcraft_geom::pixel_grid::{GridWindow, PixelGrid};
use solidcraft_geom::{Aabb2, Seg2Geom as _, Vec2Geom as _};
use solidcraft_render::job::{
    BodyRole, CancelToken, MAX_PICTURE_PIXEL_TESTS, OrthoFrame, Phase, PicturePoll, PictureRequest, PictureTask, PixelWindow, Projection, Supersample,
};
use solidcraft_render::{ProductScene, VisualStyle};

use crate::drawing_scene::SheetScene;
use crate::drawing_view::{Shown, ShownSet, Styles};
use crate::params::bad;
use crate::{Result, Session};

const CMD: &str = "drawing.export";
/// Marks the picture under a view's top one: the top one has the view's own id as its source.
const UNDER: u64 = 0x5555_5555_5555_5555;

/// How a body takes part in one picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Drawn in its own colours.
    Painted,
    /// Hides what lies behind it and draws nothing.
    DepthOnly,
    /// Not in the picture.
    Left,
}

/// The widest and tallest window a picture task is given to draw at once.
const TILE: u32 = 1024;

/// The pictures a view draws, bottom first, each as one [`Part`] for every body, where
/// `is_reference[i]` says whether body `i` is a reference part. Empty when nothing shaded is there.
pub fn pictures(display: VisualStyle, reference: VisualStyle, hides_model: bool, is_reference: &[bool]) -> Vec<Vec<Part>> {
    let (model, references) = (display.is_shaded(), reference.is_shaded());
    let picture = |part: fn(bool, bool) -> Part| is_reference.iter().map(|r| part(*r, hides_model)).collect::<Vec<_>>();
    let pictures = match (model, references) {
        (false, false) => vec![],
        // Each hides the other: one picture. Otherwise the references' own, under the model's.
        (true, true) if hides_model => vec![picture(|_, _| Part::Painted)],
        (true, true) => vec![picture(|r, _| if r { Part::Painted } else { Part::Left }), picture(|r, _| if r { Part::Left } else { Part::Painted })],
        // Lines-only reference parts hide the model's picture only when they hide the model.
        (true, false) => vec![picture(|r, hides| match (r, hides) {
            (false, _) => Part::Painted,
            (true, true) => Part::DepthOnly,
            (true, false) => Part::Left,
        })],
        // A lines-only model still hides the reference parts behind it.
        (false, true) => vec![picture(|r, _| if r { Part::Painted } else { Part::DepthOnly })],
    };
    pictures.into_iter().filter(|p| p.contains(&Part::Painted)).collect()
}

/// [`pictures`] for the bodies `set` holds, in its order.
pub fn view_parts(set: &ShownSet, styles: Styles) -> Vec<Vec<Part>> {
    body_parts(&set.bodies, styles)
}

fn body_parts(bodies: &[Shown], styles: Styles) -> Vec<Vec<Part>> {
    let flags: Vec<bool> = bodies.iter().map(|b| b.reference).collect();
    pictures(styles.display, styles.reference, styles.reference_hides_model, &flags)
}

/// The source of a view's picture `index` of `count`, bottom first.
fn source(view: u64, index: usize, count: usize) -> u64 {
    if index + 1 == count { view } else { view ^ UNDER }
}

/// Every source the pictures of the views on sheet `sheet` of `d` can have ([`source`]): a sheet's
/// image takes none of them, as the page and the writers tell pictures apart by source.
pub(crate) fn sources_on(d: &Drawing, sheet: u64) -> BTreeSet<u64> {
    d.views.iter().filter(|view| view.sheet == sheet).flat_map(|view| [view.id, view.id ^ UNDER]).collect()
}

/// View `view`'s pictures as scene items over `rect`, its boundary, bottom first, each cut to `clip`.
pub fn picture_items(view: u64, parts: &[Vec<Part>], rect: Aabb2, clip: Option<Clip>) -> Vec<Item> {
    (0..parts.len()).map(|i| Item::Picture(Picture { source: source(view, i, parts.len()), rect, opacity: 1.0, clip })).collect()
}

/// The bodies one picture draws, of those `chosen` holds with their `parts`: each by its place among
/// the bodies the design places ([`crate::drawing_view::Shown::index`]), with its role.
fn drawn_bodies(chosen: &[Shown], parts: Vec<Part>, styles: Styles) -> Vec<(usize, BodyRole)> {
    chosen
        .iter()
        .zip(parts)
        .filter_map(|(body, part)| {
            let style = if body.reference { styles.reference } else { styles.display };
            let role = match part {
                Part::Painted if style == VisualStyle::UnlitVisible => BodyRole::Unlit,
                Part::Painted => BodyRole::Painted,
                Part::DepthOnly => BodyRole::DepthOnly,
                Part::Left => return None,
            };
            Some((body.index, role))
        })
        .collect()
}

/// What placed a view's lines, as the renderer takes it.
fn ortho(frame: &ViewFrame) -> OrthoFrame {
    let basis = frame.basis();
    OrthoFrame { basis, scale: frame.scale().factor(), shift: frame.to_paper(basis.origin) }
}

/// The view-local frame and styles that drew the lines, together with a
/// section's actual cut. A held drawing can differ from the live model.
#[derive(Clone, Debug)]
pub(crate) struct PictureSource {
    pub(crate) view: u64,
    pub(crate) frame: ViewFrame,
    pub(crate) styles: Styles,
    pub(crate) section: Option<Arc<ModelState>>,
}

/// One picture of a view: how it is placed, and the bodies it draws.
#[derive(Clone, Debug)]
pub(crate) struct ViewPicture {
    pub(crate) view: u64,
    pub(crate) frame: OrthoFrame,
    /// The bodies it draws ([`drawn_bodies`]).
    pub(crate) bodies: Vec<(usize, BodyRole)>,
}

/// The pictures of one view, bottom first. The page draws them centred
/// on the view. The writer adds the same translation as the sheet's lines.
pub(crate) fn view_pictures(from: &PictureSource, bodies: &[Shown], centre: Vec2) -> Vec<(u64, ViewPicture)> {
    let mut frame = ortho(&from.frame);
    frame.shift += centre;
    let pictures = body_parts(bodies, from.styles);
    let count = pictures.len();
    let picture = |(i, parts): (usize, Vec<Part>)| {
        let bodies = drawn_bodies(bodies, parts, from.styles);
        (source(from.view, i, count), ViewPicture { view: from.view, frame, bodies })
    };
    pictures.into_iter().enumerate().map(picture).collect()
}

/// What is said of a view whose shaded pictures cost more than `max_pixel_tests` pixel tests in all.
pub(crate) fn over_budget(max_pixel_tests: u64) -> String {
    format!("its shaded pictures exceed {max_pixel_tests} pixel tests; reduce its scale or what it shows")
}

/// One picture being drawn into the rows of a window of its grid, a band at a time: what the files
/// and the sheet page draw a picture with, so they draw the same pixels.
pub(crate) struct PictureRows {
    task: PictureTask,
    window: GridWindow,
    /// The window's rows so far: straight alpha sRGB RGBA, top row first. Made at the first band, so
    /// a picture refused for its cost is never given them.
    pixels: Vec<u8>,
}

impl PictureRows {
    /// `picture` of the bodies `whole` holds (every body of the world state, each at its place) on
    /// `grid`, for the columns and rows of `window`.
    pub(crate) fn new(whole: &ProductScene, picture: &ViewPicture, grid: &PixelGrid, window: GridWindow) -> std::result::Result<PictureRows, String> {
        // Choose by world index before skipping missing triangles. Each role stays with its body.
        let mut meshes = Vec::new();
        let mut roles = Vec::new();
        for &(index, role) in &picture.bodies {
            let body = whole.meshes.get(index).ok_or("the model changed while it was drawn")?;
            if body.mesh.triangle_count() != 0 {
                meshes.push(body.clone());
                roles.push(role);
            }
        }
        let request = PictureRequest {
            projection: Projection::Ortho { frame: picture.frame, grid: *grid },
            tiles: tiles(window),
            supersample: Supersample::default(),
            roles,
            background: None,
        };
        let scene = ProductScene { meshes, bounds: whole.bounds };
        let task = PictureTask::new(scene, request, CancelToken::default()).map_err(|e| e.to_string())?;
        Ok(PictureRows { task, window, pixels: Vec::new() })
    }

    /// The pixel tests drawing it costs, counted before it starts.
    pub(crate) fn pixel_tests(&self) -> u64 {
        self.task.projected_pixel_tests()
    }

    /// Places every triangle before the first band, a unit at a time so it stops where drawing starts.
    /// The renderer counts a triangle's placing as one unit, as it does a pixel test, but placing one
    /// counts its pixel tests row by row: a band of them takes as long as the whole picture's setup.
    pub(crate) fn prepare(&mut self) -> std::result::Result<(), String> {
        while self.preparing() {
            self.task.step(1).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Whether its triangles are still being placed.
    pub(crate) fn preparing(&self) -> bool {
        self.task.progress().phase == Phase::Preparing
    }

    /// Draws one band, the renderer's own bound of work, and gives the rows once every band is drawn.
    pub(crate) fn band(&mut self) -> std::result::Result<Option<Vec<u8>>, String> {
        let (window, width) = (self.window, (self.window.x1 - self.window.x0) as usize);
        if self.pixels.is_empty() {
            self.pixels = vec![0; width * (window.y1 - window.y0) as usize * 4];
        }
        match self.task.step(16_384).map_err(|e| e.to_string())? {
            PicturePoll::Pending(_) => {}
            PicturePoll::Tile(tile, rows) => {
                let stride = (tile.x1 - tile.x0) as usize * 4;
                for (row, line) in rows.chunks_exact(stride).enumerate() {
                    let at = (((tile.y0 - window.y0) as usize + row) * width + (tile.x0 - window.x0) as usize) * 4;
                    let into = self.pixels.get_mut(at..at + stride).ok_or("a tile outside its window")?;
                    into.copy_from_slice(line);
                }
            }
            PicturePoll::Complete => return Ok(Some(std::mem::take(&mut self.pixels))),
        }
        Ok(None)
    }
}

/// A writer extracts a product once per model state, on the first request
/// for pixels, sharing it across bands and views of the same state.
struct PictureScene {
    world: Arc<ModelState>,
    original: Option<Arc<ModelState>>,
    scene: OnceLock<std::result::Result<ProductScene, String>>,
}

/// The pixels of the shaded views' pictures on one sheet, for the writers.
pub struct ViewPictures<'a> {
    session: &'a Session,
    /// Each picture, by its source.
    pictures: BTreeMap<u64, ViewPicture>,
    /// The product that drew each view's lines, by view id.
    scenes: BTreeMap<u64, Arc<PictureScene>>,
    /// The pixel tests each view's requests have counted: a writer asks for a picture a band at a
    /// time, and this is what bounds the whole view.
    spent: BTreeMap<u64, Cell<u64>>,
    max_pixel_tests: u64,
}

impl<'a> ViewPictures<'a> {
    /// The pictures of a sheet read on its own. Export already has its sheet
    /// and passes it directly to [`Self::for_scene`].
    pub fn new(s: &'a Session, d: &Drawing, sheet: u64) -> Result<ViewPictures<'a>> {
        let built = if d.updates == Updates::Deferred {
            crate::drawing_scene::as_shown(&mut s.scratch_as_shown(), d, sheet)?
        } else {
            crate::drawing_scene::build(s, d, sheet)?
        };
        Self::for_scene(s, d, sheet, &built)
    }

    /// Only use the accepted view's frame, styles, body choices and cut.
    /// Measuring again can replace a held or cancelled cut with a different one.
    ///
    /// A closed drawing keeps no model. Opened again while its updates are deferred, a whole view is
    /// held without the one it was drawn from: it is drawn again from the design as it is now, and
    /// where its lines come out the same, so does its picture, and that drawing gives it. Only a view
    /// that comes out another way is out of date.
    pub(crate) fn for_scene(s: &'a Session, d: &Drawing, sheet: u64, built: &SheetScene) -> Result<ViewPictures<'a>> {
        let (mut pictures, mut spent, mut scenes) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
        let mut whole: Option<Arc<PictureScene>> = None;
        // The sheet as the design draws it now, for the views whose model has gone.
        let released = built.picture_sources().any(|(from, state, _)| from.section.is_none() && state.bodies.is_empty());
        let now = if released { crate::drawing_scene::build(s, d, sheet).ok() } else { None };
        for (from, state, bodies) in built.picture_sources() {
            let id = from.view;
            let again = now.as_ref().filter(|_| from.section.is_none() && state.bodies.is_empty()).and_then(|now| {
                let same = same_lines(view_lines(&built.scene, id)?, view_lines(&now.scene, id)?);
                now.picture_sources().find(|(from, ..)| same && from.view == id)
            });
            let (from, state, bodies) = again.unwrap_or((from, state, bodies));
            let centre = d.view_centre(id).map_err(|e| bad(CMD, e.to_string()))?;
            let make = |world: &Arc<ModelState>, original| Arc::new(PictureScene { world: world.clone(), original, scene: OnceLock::new() });
            let scene = if let Some(cut) = &from.section {
                make(cut, Some(state.clone()))
            } else {
                if whole.as_ref().is_some_and(|last| !Arc::ptr_eq(&last.world, state)) {
                    whole = None;
                }
                whole.get_or_insert_with(|| make(state, None)).clone()
            };
            if scene.world.bodies.is_empty() {
                return Err(bad(
                    CMD,
                    format!("view {}: its shaded model was released on close. Run drawing.update before exporting", ids::encode(id)),
                ));
            }
            scenes.insert(id, scene);
            for (source, picture) in view_pictures(from, bodies, centre) {
                spent.entry(id).or_default();
                if pictures.insert(source, picture).is_some() {
                    return Err(bad(CMD, format!("view {}: its picture's number is another's", ids::encode(id))));
                }
            }
        }
        Ok(ViewPictures { session: s, pictures, scenes, spent, max_pixel_tests: MAX_PICTURE_PIXEL_TESTS })
    }

    /// Whether `source` is one of these pictures.
    pub fn has(&self, source: u64) -> bool {
        self.pictures.contains_key(&source)
    }
}

/// How far apart, in millimetres of paper, two drawings of one view may have a line and still have the
/// same: rounding, far below what a page or a file shows.
const SAME_MM: f64 = 1e-6;

/// What view `id` drew on `scene`.
fn view_lines(scene: &Scene, id: u64) -> Option<&Group> {
    scene.groups.iter().find(|group| group.object == id && group.kind == ObjectKind::View)
}

/// Whether two drawings of a view have the same lines, hatching and picture rectangles, in one order.
fn same_lines(a: &Group, b: &Group) -> bool {
    let at = |a: Vec2, b: Vec2| a.dist(b) <= SAME_MM;
    let seg = |(a, b): (&Seg2, &Seg2)| [0.0, 0.25, 0.5, 0.75, 1.0].into_iter().all(|t| at(a.point_at(t), b.point_at(t)));
    let item = |(a, b): (&Item, &Item)| match (a, b) {
        (
            Item::Stroke { path, closed, width_mm, pattern, layer },
            Item::Stroke { path: other, closed: other_closed, width_mm: other_width, pattern: other_pattern, layer: other_layer },
        ) => {
            (closed, width_mm, pattern, layer) == (other_closed, other_width, other_pattern, other_layer)
                && path.len() == other.len()
                && path.iter().zip(other).all(seg)
        }
        (Item::Picture(a), Item::Picture(b)) => a.source == b.source && at(a.rect.min, b.rect.min) && at(a.rect.max, b.rect.max),
        _ => a == b,
    };
    a.items.len() == b.items.len() && a.items.iter().zip(&b.items).all(item)
}

/// `window` in tiles a picture task takes: a sheet at a high dpi is far wider than one may be.
fn tiles(window: GridWindow) -> Vec<PixelWindow> {
    let along = |from: u32, to: u32| (from..to).step_by(TILE as usize).map(move |start| (start, (start + TILE).min(to)));
    along(window.y0, window.y1).flat_map(|(y0, y1)| along(window.x0, window.x1).map(move |(x0, x1)| PixelWindow { x0, y0, x1, y1 })).collect()
}

impl Pictures for ViewPictures<'_> {
    fn rows(&self, source: u64, grid: &PixelGrid, window: GridWindow) -> std::result::Result<Vec<u8>, String> {
        let picture = self.pictures.get(&source).ok_or_else(|| format!("no pixels for picture {source}"))?;
        let named = |why: String| format!("view {}: {why}", ids::encode(picture.view));
        let scene = self.scenes.get(&picture.view).ok_or_else(|| named("no model for its picture".into()))?;
        let extract = || crate::product_scene::extract_state(self.session, &scene.world, scene.original.as_deref()).map_err(|e| e.to_string());
        let whole = scene.scene.get_or_init(extract).as_ref().map_err(|why| named(why.clone()))?;
        let mut rows = PictureRows::new(whole, picture, grid, window).map_err(named)?;
        let spent = self.spent.get(&picture.view).ok_or_else(|| named("no count for its view".into()))?;
        spent.set(spent.get().saturating_add(rows.pixel_tests()));
        if spent.get() > self.max_pixel_tests {
            return Err(named(over_budget(self.max_pixel_tests)));
        }
        loop {
            if let Some(pixels) = rows.band().map_err(named)? {
                return Ok(pixels);
            }
        }
    }
}

#[cfg(test)]
#[path = "drawing_picture_tests.rs"]
mod tests;
