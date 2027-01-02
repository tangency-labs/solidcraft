//! What the viewport shows, independent of the UI toolkit: body meshes, edges, sketches, the
//! grid and the origin. Used by the headless snapshot renderer; the GPU viewport draws the same
//! content.

use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::sync::Arc;

use cad_values::{Plane, Vec2, Vec3};
use solidcraft_color::{AnalysisColors, KernelKindColors};
use solidcraft_geom::Aabb3;
use solidcraft_sketch::{CurveKind, Sketch};
use solidcraft_viewport::surface::{OpaqueSurface, is_brushed};
use solidcraft_viewport::{AnalysisMode, Camera, Cone, Rgb, Scene, SceneAnalysis, SceneLine, SceneMesh, Turn};

/// The grid's spacing and reach for a view, shared with the other apps that draw a grid.
pub use solidcraft_viewport::grid::{GridLadder, grid_ext, grid_step};

/// Parameters for drawing and snapping the viewport grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridDrawContext {
    pub ladder: GridLadder,
    /// Viewport height in pixels; `0` skips minor screen-space fade.
    pub viewport_height_px: f64,
}

impl Default for GridDrawContext {
    fn default() -> Self {
        Self { ladder: GridLadder::DEFAULT, viewport_height_px: 0.0 }
    }
}

impl GridDrawContext {
    pub fn grid_step(&self, half_height: f64) -> (f64, f64) {
        self.ladder.grid_step(half_height)
    }
}

pub use solidcraft_viewport::MAX_SECTION_PLANES;

use crate::{EngineError, Result, SectionPlane, Sel, Session};

/// The automatic build plate for the visible model in one build direction.
pub(crate) struct OverhangPlate {
    world: std::sync::Weak<solidcraft_doc::ModelState>,
    direction: Vec3,
    hidden_bodies: Vec<String>,
    hidden_occurrences: Vec<Vec<u64>>,
    hidden_folders: Vec<String>,
    opacity: Arc<solidcraft_doc::display_opacity::DisplayOpacity>,
    active_sketch: Option<u64>,
    model_revision: u64,
    level: Option<f64>,
}

impl Session {
    /// The requested surface shading with the current geometry it needs.
    pub fn analysis_mode(&self) -> Option<AnalysisMode> {
        let mode = self.analysis?.mode();
        let AnalysisMode::Overhang { direction, angle, .. } = mode else { return Some(mode) };
        Some(AnalysisMode::Overhang { direction, angle, plate_level: self.overhang_plate_level(direction) })
    }

    pub(crate) fn overhang_body_visible(&self, b: &solidcraft_doc::ModelBody) -> bool {
        self.body_visible(&b.name) && self.display_opacity(&b.name) > 0.0 && (b.body.is_mesh() || b.body.face_count() > 0)
    }

    pub(crate) fn overhang_plate_level(&self, direction: Vec3) -> Option<f64> {
        let world = self.world_state().ok()?;
        let key = Arc::downgrade(&world);
        let model_revision = self.model_revision();
        let visibility = &self.visibility;
        if let Ok(slot) = self.overhang_plate.lock()
            && let Some(plate) = slot.as_ref()
            && plate.world.ptr_eq(&key)
            && plate.direction == direction
            && plate.hidden_bodies == visibility.hidden_bodies
            && plate.hidden_occurrences == visibility.hidden_occurrences
            && plate.hidden_folders == visibility.hidden_folders
            && Arc::ptr_eq(&plate.opacity, &visibility.opacity)
            && plate.active_sketch == self.active_sketch
            && plate.model_revision == model_revision
        {
            return plate.level;
        }

        let visible = world.bodies.iter().filter(|b| self.overhang_body_visible(b)).map(|b| &b.body);
        let level = overhang_plate_for_bodies(visible, direction);
        if let Ok(mut slot) = self.overhang_plate.lock() {
            *slot = Some(OverhangPlate {
                world: key,
                direction,
                hidden_bodies: visibility.hidden_bodies.clone(),
                hidden_occurrences: visibility.hidden_occurrences.clone(),
                hidden_folders: visibility.hidden_folders.clone(),
                opacity: visibility.opacity.clone(),
                active_sketch: self.active_sketch,
                model_revision,
                level,
            });
        }
        level
    }
}

/// The lowest point of the supplied bodies along a unit build direction.
pub(crate) fn overhang_plate_for_bodies<'a>(bodies: impl Iterator<Item = &'a solidcraft_kernel::Body>, direction: Vec3) -> Option<f64> {
    let axis = (direction.x, direction.y, direction.z);
    let onto_z = match axis {
        (1.0 | -1.0, 0.0, 0.0) | (0.0, 1.0 | -1.0, 0.0) | (0.0, 0.0, 1.0 | -1.0) => None,
        _ => {
            // Use the tight box in the build frame: projecting the corners of the world
            // box would place the plate too low for a curved body or an oblique direction.
            let Plane { x, y, .. } = Plane::from_normal(Vec3::ZERO, direction)?;
            Some([[x.x, y.x, direction.x, 0.0], [x.y, y.y, direction.y, 0.0], [x.z, y.z, direction.z, 0.0], [0.0, 0.0, 0.0, 1.0]])
        }
    };
    let mut level = f64::INFINITY;
    for body in bodies {
        let low = if let Some(onto_z) = onto_z {
            solidcraft_kernel::transform_matrix(body, onto_z).ok()?.exact_bounds().ok()?.min.z
        } else {
            let bounds = body.exact_bounds().ok()?;
            match axis {
                (1.0, 0.0, 0.0) => bounds.min.x,
                (-1.0, 0.0, 0.0) => -bounds.max.x,
                (0.0, 1.0, 0.0) => bounds.min.y,
                (0.0, -1.0, 0.0) => -bounds.max.y,
                (0.0, 0.0, -1.0) => -bounds.max.z,
                _ => bounds.min.z,
            }
        };
        level = level.min(low);
    }
    level.is_finite().then_some(level)
}

/// Colours (shared with the GPU viewport).
pub mod colors {
    use solidcraft_viewport::Rgb;
    pub const BODY: Rgb = Rgb(176, 186, 198);
    pub const BODY_SELECTED: Rgb = Rgb(110, 170, 235);
    pub const EDGE: Rgb = Rgb(40, 44, 52);
    pub const SKETCH: Rgb = Rgb(30, 90, 200);
    pub const SKETCH_DONE: Rgb = Rgb(20, 20, 20);
    pub const SKETCH_CONSTRUCTION: Rgb = Rgb(230, 130, 40);
    pub const SKETCH_FIXED: Rgb = Rgb(20, 20, 20);
    /// Fixed (locked) geometry.
    pub const SKETCH_LOCKED: Rgb = Rgb(0, 140, 60);
    pub const SKETCH_CENTERLINE: Rgb = Rgb(200, 110, 60);
    /// Isocurve Analysis curves: the light theme's accent.
    pub const ISOCURVE: Rgb = Rgb(38, 120, 218);
    /// Linked (projected) reference geometry.
    pub const SKETCH_PROJECTED: Rgb = Rgb(150, 60, 190);
    /// Linked geometry whose reference was lost.
    pub const SKETCH_LOST: Rgb = Rgb(200, 60, 90);
    /// The curves of a sketch group and its axis, while the group is not fully constrained.
    pub const SKETCH_GROUP: Rgb = Rgb(0, 80, 95);
    pub const PROFILE: Rgb = Rgb(255, 196, 120);
    pub const GRID: Rgb = Rgb(196, 202, 212);
    pub const GRID_MAJOR: Rgb = Rgb(170, 178, 190);
    /// The origin axes: the light theme's X, Y and Z, the one set every axis in the UI is drawn
    /// with (#976).
    pub const AXIS_X: Rgb = Rgb(220, 60, 60);
    pub const AXIS_Y: Rgb = Rgb(60, 170, 60);
    pub const AXIS_Z: Rgb = Rgb(60, 100, 230);
    pub const BG_TOP: Rgb = Rgb(240, 243, 247);
    pub const BG_BOTTOM: Rgb = Rgb(203, 210, 221);
    /// What the section cap is tinted toward.
    pub const SECTION_CAP: Rgb = solidcraft_viewport::SECTION_CAP;
}

/// The colours a headless scene is drawn in. [`Palette::DEFAULT`] is [`colors`], the light
/// theme's look, which `solidcraft-cli snapshot`, MCP screenshots and thumbnails keep; the app
/// passes its theme's for `ui.render` and its CPU viewport, so they match the window. Only these
/// defaults change: a body's appearance and a face's own look are the design's, drawn as they are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// The background gradient, top and bottom.
    pub background: (Rgb, Rgb),
    /// A colour halfway down the background gradient (the user's own, #9230), or `None`.
    pub background_middle: Option<Rgb>,
    pub grid: Rgb,
    pub grid_major: Rgb,
    /// Body edges, and the outline where the section cuts a body.
    pub edge: Rgb,
    /// A body without an appearance of its own.
    pub body: Rgb,
    pub body_selected: Rgb,
    /// Sketch curves: under-constrained, fully constrained (in the active sketch), in a finished
    /// sketch, fixed, projected, with a lost link, construction, centerline, a group's.
    pub sketch: Rgb,
    pub sketch_fixed: Rgb,
    pub sketch_done: Rgb,
    pub sketch_locked: Rgb,
    pub sketch_projected: Rgb,
    pub sketch_lost: Rgb,
    pub sketch_construction: Rgb,
    pub sketch_centerline: Rgb,
    pub sketch_group: Rgb,
    /// The origin axes: X, Y, Z.
    pub axes: [Rgb; 3],
    /// What the section cap is tinted toward.
    pub cap: Rgb,
    /// The section hatch's other colours, after the cap's (`Scene::part_hatch`).
    pub hatch: [Rgb; 2],
    /// Isocurve Analysis: the faces' isoparametric curves.
    pub isocurve: Rgb,
    /// The surface analysis colours.
    pub analysis: AnalysisColors,
    /// The Surface Types view's colour of each kind of face.
    pub kernel_kinds: KernelKindColors,
}

impl Palette {
    /// [`colors`].
    pub const DEFAULT: Palette = Palette {
        background: (colors::BG_TOP, colors::BG_BOTTOM),
        background_middle: None,
        grid: colors::GRID,
        grid_major: colors::GRID_MAJOR,
        edge: colors::EDGE,
        body: colors::BODY,
        body_selected: colors::BODY_SELECTED,
        sketch: colors::SKETCH,
        sketch_fixed: colors::SKETCH_FIXED,
        sketch_done: colors::SKETCH_DONE,
        sketch_locked: colors::SKETCH_LOCKED,
        sketch_projected: colors::SKETCH_PROJECTED,
        sketch_lost: colors::SKETCH_LOST,
        sketch_construction: colors::SKETCH_CONSTRUCTION,
        sketch_centerline: colors::SKETCH_CENTERLINE,
        sketch_group: colors::SKETCH_GROUP,
        axes: [colors::AXIS_X, colors::AXIS_Y, colors::AXIS_Z],
        cap: colors::SECTION_CAP,
        hatch: solidcraft_viewport::SECTION_HATCH,
        isocurve: colors::ISOCURVE,
        analysis: AnalysisColors::DEFAULT,
        kernel_kinds: KernelKindColors::DEFAULT,
    };

    /// Built-in dark theme viewport palette (matching `solidcraft_theme`'s dark viewport tokens).
    pub const DARK: Palette = Palette {
        background: (Rgb(46, 52, 64), Rgb(46, 52, 64)),
        background_middle: None,
        grid: Rgb(59, 65, 76),
        grid_major: Rgb(73, 79, 90),
        edge: Rgb(16, 16, 18),
        body: Rgb(152, 156, 162),
        sketch: Rgb(92, 150, 255),
        sketch_fixed: Rgb(232, 234, 238),
        sketch_locked: Rgb(96, 204, 116),
        ..Palette::DEFAULT
    };
}

impl Default for Palette {
    fn default() -> Self {
        Palette::DEFAULT
    }
}

/// Each face of `body` the Surface Types view colours, with its kind's colour: every face but the
/// kinds drawn in the body's own colour (a plane).
pub fn surface_types_face_colors(
    body: &solidcraft_kernel::Body,
    colors: &KernelKindColors,
) -> Vec<(u32, Rgb, Option<solidcraft_viewport::surface::OpaqueSurface>)> {
    solidcraft_kernel::face_kinds(body)
        .into_iter()
        .enumerate()
        .filter_map(|(f, kind)| {
            let at = solidcraft_kernel::FaceKind::ALL.iter().position(|k| *k == kind)?;
            let [r, g, b] = colors.of(at)?;
            Some((u32::try_from(f).ok()?, Rgb(r, g, b), None))
        })
        .collect()
}

/// Pre-warms the display meshes of unmeshed visible bodies in parallel so framing a large assembly
/// does not tessellate serially on one thread. Rigid placements of one definition share one lazy
/// source mesh, so each definition is warmed once.
fn warm_mesh_in_place(bodies: &[&solidcraft_doc::ModelBody]) {
    let mut seen = std::collections::HashSet::new();
    let cold: Vec<&solidcraft_doc::ModelBody> = bodies
        .iter()
        .copied()
        .filter(|b| {
            !b.mesh_bounds_made()
                && b.cached_mesh().is_none()
                && seen.insert(b.placed_definition().unwrap_or_else(|| Arc::as_ptr(&b.display_identity()) as *const () as usize))
        })
        .collect();
    if cold.len() > 1 {
        solidcraft_kernel::map_on_threads(&cold, 16, |&b| {
            let _ = b.mesh_in_place();
        });
    }
}

/// Pre-warms the placed display meshes of unmeshed visible bodies in parallel before building a
/// headless scene: unique definitions first (avoiding `OnceLock` contention across shared
/// placements), then each body's placed mesh.
fn warm_visible_meshes(bodies: &[&solidcraft_doc::ModelBody]) {
    let cold: Vec<&solidcraft_doc::ModelBody> = bodies.iter().copied().filter(|b| b.cached_mesh().is_none()).collect();
    if cold.len() <= 1 {
        return;
    }
    let mut seen = std::collections::HashSet::new();
    let defs: Vec<&solidcraft_doc::ModelBody> = cold
        .iter()
        .copied()
        .filter(|b| seen.insert(b.placed_definition().unwrap_or_else(|| Arc::as_ptr(&b.display_identity()) as *const () as usize)))
        .collect();
    if defs.len() > 1 {
        solidcraft_kernel::map_on_threads(&defs, 16, |&b| {
            let _ = b.mesh_in_place();
        });
    }
    solidcraft_kernel::map_on_threads(&cold, 16, |&b| {
        let _ = b.mesh();
    });
}

/// Bounds of everything visible now, in world space: shown bodies where their occurrences,
/// joints and moves place them (not one at 0% display opacity, which is not drawn), the sketches the view draws (not ones used by a feature,
/// hidden ones, or ones in hidden components), and healthy saved routes. What Home, Fit and
/// the orbit pivot frame. A model that cannot be placed is the error.
pub fn bounds(s: &Session) -> Result<Aabb3> {
    bounds_by(s, true, |body| body.mesh_bounds(), true)
}

/// [`bounds`] without the route lines: the visible product itself. Render lighting aims at
/// this and scales its controls by it, and Render draws no routes, so a route reaching past
/// the bodies must not move the lights' aim. Render draws a body at 0% display opacity as its
/// appearance says, so it counts here.
pub fn product_bounds(s: &Session) -> Result<Aabb3> {
    bounds_by(s, true, |body| body.mesh_bounds(), false)
}

/// The Point Clouds folder's tree key (`Visibility::hidden_folders`).
pub const POINT_CLOUDS_FOLDER: &str = "c0/point_clouds";

/// Is the point cloud drawn now: shown, in a shown folder?
pub fn point_cloud_shown(s: &Session, cloud: &solidcraft_doc::point_cloud::PointCloud) -> bool {
    cloud.visible && !s.folder_hidden(POINT_CLOUDS_FOLDER)
}

/// The point clouds drawn now ([`point_cloud_shown`]).
pub fn shown_point_clouds(s: &Session) -> impl Iterator<Item = &solidcraft_doc::point_cloud::PointCloud> {
    s.doc.point_clouds.iter().filter(move |c| point_cloud_shown(s, c))
}

/// [`bounds`] without meshing anything: a body not meshed yet counts with its outline
/// ([`solidcraft_kernel::Body::outline_bounds`]), which a face curving out past all of its edges
/// can exceed. Frames a design whose bodies are still being meshed.
pub fn unmeshed_bounds(s: &Session) -> Result<Aabb3> {
    bounds_by(s, false, |body| body.cached_mesh().map(|m| m.bounds()).unwrap_or_else(|| body.outline_bounds()), true)
}

/// `modelling`: the bounds of the modelling view's picture, which draws saved routes and leaves
/// out a body at 0% display opacity (`browser.opacity`); Render's picture does neither.
fn bounds_by(s: &Session, warm: bool, of: impl Fn(&solidcraft_doc::ModelBody) -> Aabb3, modelling: bool) -> Result<Aabb3> {
    let st = s.world_state()?;
    let visible: Vec<&solidcraft_doc::ModelBody> =
        st.bodies.iter().filter(|x| s.body_visible(&x.name) && (!modelling || s.display_opacity(&x.name) > 0.0)).collect();
    if warm {
        warm_mesh_in_place(&visible);
    }
    let mut b = Aabb3::EMPTY;
    for body in visible {
        b = b.union(&of(body));
    }
    for ss in st.sketches.iter().filter(|x| sketch_shown(s, x.feature)) {
        b = b.union(&sketch_bounds(ss));
    }
    for c in shown_point_clouds(s) {
        for p in c.world_corners().into_iter().flatten() {
            b.add(p);
        }
    }
    // Healthy routes are drawn in the scene, so Home and Fit frame them too. A route with a
    // broken anchor is not drawn, and stays out.
    if modelling {
        for (_, points) in s.shown_routes() {
            for p in points {
                b.add(p);
            }
        }
    }
    Ok(b)
}

/// World bounds of a sketch's visible geometry, shared by Home/Fit and scratch previews.
pub fn sketch_bounds(ss: &solidcraft_doc::SolvedSketch) -> Aabb3 {
    let mut b = Aabb3::EMPTY;
    // All four corners: on a tilted plane two opposite ones don't span the rectangle.
    if let Some((lo, hi)) = ss.sketch.bounds() {
        for p in [lo, hi, cad_values::Vec2::new(lo.x, hi.y), cad_values::Vec2::new(hi.x, lo.y)] {
            b.add(ss.plane.to_world(p));
        }
    }
    for w in ss.sketch.wires.iter().filter(|w| !w.fit.is_empty() || !ss.sketch.view.hide_projected) {
        for p in &w.pts {
            b.add(*p);
        }
    }
    b
}

/// The origin plane a grid lies on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GridPlane {
    /// The ground: the camera frame's XY.
    #[default]
    Ground,
    /// Upright, facing a view along ±Y (the Front or Back view): the frame's XZ.
    Xz,
    /// Upright, facing a view along ±X (the Left or Right view): the frame's YZ.
    Yz,
}

impl GridPlane {
    /// The plane's two axes, in the camera's Z-up frame.
    pub fn axes(self) -> (Vec3, Vec3) {
        match self {
            GridPlane::Ground => (Vec3::X, Vec3::Y),
            GridPlane::Xz => (Vec3::X, Vec3::Z),
            GridPlane::Yz => (Vec3::Y, Vec3::Z),
        }
    }
}

/// The plane to draw the grid on for a view whose direction toward the eye is `back` (in the
/// camera's Z-up frame), given the plane the last frame drew (`last`).
///
/// The ground (frame XY) unless it is seen nearly edge-on, as in the Front or Right view; then
/// the upright origin plane facing the view, so the grid stays visible (#1470). Both thresholds
/// are further for leaving than for entering, so a view hovering at one does not flicker the
/// grid, and the upright plane changes to the other only close to a side view, never at the 45°
/// crossing (#1993).
pub fn grid_plane(back: Vec3, last: GridPlane) -> GridPlane {
    // About 11.5° above or below the ground to leave it, and 15° to return.
    const EDGE_ON: f64 = 0.2;
    const EDGE_LEAVE: f64 = 0.26;
    // About 15° from the Front/Back or Left/Right view: only that close does the wall change.
    const SIDE_VIEW: f64 = 0.966;
    let horizontal = (back.x * back.x + back.y * back.y).sqrt();
    if !back.x.is_finite() || !back.y.is_finite() || !back.z.is_finite() || !horizontal.is_finite() {
        return GridPlane::Ground;
    }
    if last == GridPlane::Ground && back.z.abs() <= EDGE_ON && horizontal > 0.0 {
        return if back.y.abs() >= back.x.abs() { GridPlane::Xz } else { GridPlane::Yz };
    }
    if last != GridPlane::Ground && back.z.abs() <= EDGE_LEAVE && horizontal > 0.0 {
        if back.x.abs() / horizontal >= SIDE_VIEW {
            return GridPlane::Yz;
        }
        if back.y.abs() / horizontal >= SIDE_VIEW {
            return GridPlane::Xz;
        }
        return last;
    }
    GridPlane::Ground
}

/// How wide the cross-fade between two grid levels is, in powers of ten of the view's height
/// (#9570): about 19% of zoom either side of the switch. The switches are at least
/// `log10(2)` apart, so two cross-fades never overlap.
const GRID_LEVEL_BLEND: f64 = 0.15;

/// One level of the drawn grid: its spacing and how strongly it is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridLevel {
    pub minor: f64,
    pub major: f64,
    /// 0..1, the level's share of the cross-fade; the levels drawn at one zoom add up to 1. The
    /// lines only this level has may be drawn weaker than its share ([`grid_lines`]).
    pub weight: f32,
}

/// Where the view is in a cross-fade between two grid levels (#9570).
#[derive(Clone, Copy, Debug)]
struct GridBlend {
    /// The finer and the coarser level's minor steps.
    lo: f64,
    hi: f64,
    /// 0..1 through the cross-fade; the switch of [`grid_step`] is at 0.5.
    s: f64,
    /// Whether the coarser step is a whole multiple of the finer one (1 to 2, 5 to 10), so that
    /// every coarser line is also a finer one. From 2 to 5 it is not.
    nested: bool,
}

impl GridBlend {
    /// The coarser level's share of the cross-fade: a smoothstep through it.
    fn share_hi(&self) -> f32 {
        smoothstep(self.s) as f32
    }

    /// How strongly the lines only one of the two levels has are drawn (finer, coarser).
    ///
    /// Nested levels cross-fade as their shares do. Levels that do not nest (2 and 5: lines at
    /// 0, 2, 4, 5, 6, 8, 10 mm) look restless drawn together, so the finer level's own lines fade
    /// out over the first half of the cross-fade and the coarser level's own lines fade in over
    /// the second: the two are never seen at once. The lines both share (every 10 mm, the finer
    /// level's major lines) stay at full strength throughout, so the grid never goes blank.
    fn own(&self) -> (f32, f32) {
        if self.nested {
            let hi = self.share_hi();
            (1.0 - hi, hi)
        } else {
            (smoothstep(1.0 - 2.0 * self.s) as f32, smoothstep(2.0 * self.s - 1.0) as f32)
        }
    }
}

fn smoothstep(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The cross-fade the view of the given half height is in, if any (#9570).
fn grid_blend(half_height: f64, ctx: GridDrawContext) -> Option<GridBlend> {
    let (minor, _) = ctx.grid_step(half_height);
    let raw = half_height / 10.0;
    // grid_step's floor: no finer level is ever drawn, so there is nothing to fade to.
    if !raw.is_finite() || !minor.is_finite() || raw <= ctx.ladder.base_unit * 1e-6 || minor <= 0.0 {
        return None;
    }
    let n = f64::from(ctx.ladder.uniform_factor());
    let finer = minor / n;
    let coarser = minor * n;
    let half = GRID_LEVEL_BLEND * 0.5;
    let l = raw.det_log10();
    // Zooming out, the switch into the coarser level comes at `log10(coarser)`; zooming in,
    // the switch into this level was at `log10(minor)`, below which the finer level returns.
    let (lo, hi) = if coarser.det_log10() - l < half {
        (minor, coarser)
    } else if l - minor.det_log10() < half && finer >= ctx.ladder.base_unit * 1e-9 {
        (finer, minor)
    } else {
        return None;
    };
    let s = ((l - hi.det_log10()) / GRID_LEVEL_BLEND + 0.5).clamp(0.0, 1.0);
    Some(GridBlend { lo, hi, s, nested: true })
}

/// The grid levels drawn for a view of the given half height (#9570).
///
/// [`grid_step`] switches the spacing in a step (1, 2, 5 times a power of ten), so the whole grid
/// used to swap at once as the view zoomed through a switch, popping over and over while
/// scrolling. Near a switch the drawn grid now cross-fades: the outgoing and incoming levels are
/// both drawn, weighted by how far the zoom is through the switch (from 2 to 5 one after the
/// other, see [`grid_lines`]). Away from a switch only the level [`grid_step`] gives is drawn, at
/// full strength, so the grid looks as it did. The level with the larger weight is [`grid_step`]'s.
/// Sketch snapping uses the lines on screen ([`grid_drawn_step`]): that finer level through the
/// whole of a nested cross-fade, and [`grid_step`]'s minor away from one.
pub fn grid_levels(half_height: f64) -> Vec<GridLevel> {
    grid_levels_with(half_height, GridDrawContext::default())
}

pub fn grid_levels_with(half_height: f64, ctx: GridDrawContext) -> Vec<GridLevel> {
    let n = f64::from(ctx.ladder.uniform_factor());
    let Some(b) = grid_blend(half_height, ctx) else {
        let (minor, major) = ctx.grid_step(half_height);
        return vec![GridLevel { minor, major, weight: 1.0 }];
    };
    let w_hi = b.share_hi();
    [GridLevel { minor: b.lo, major: b.lo * n, weight: 1.0 - w_hi }, GridLevel { minor: b.hi, major: b.hi * n, weight: w_hi }]
        .into_iter()
        .filter(|g| g.weight > 0.0)
        .collect()
}

/// One line of the drawn grid (#9570), across one of the grid's axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridLineAt {
    /// Where the line crosses the axis, measured from the grid's centre.
    pub offset: f64,
    /// How strongly it is drawn (0..1), before the fade with the distance ([`GridFade`]).
    pub weight: f32,
    /// How much of that weight is a major line (0..1): the line's colour and width blend from
    /// the minor to the major ones by it.
    pub major: f32,
}

/// The lines of the grid across one axis, for a view of the given half height: every level of
/// [`grid_levels`], at the grid's own places on the plane (multiples of its step from the plane's
/// origin), so that a level fading in lies where it will stay once it is the only one. `at` is
/// the grid's centre on that axis, measured from the plane's origin; the lines reach `reach`
/// either side of it, at most `cap` steps of each level. A line two levels share is drawn once,
/// with their weights added; a line only one level has is drawn as strongly as that level's own
/// lines, which from 2 to 5 fade one after the other, never both at once.
pub fn grid_lines(half_height: f64, at: f64, reach: f64, cap: i64) -> Vec<GridLineAt> {
    grid_lines_with(half_height, at, reach, cap, GridDrawContext::default())
}

pub fn grid_lines_with(half_height: f64, at: f64, reach: f64, cap: i64, ctx: GridDrawContext) -> Vec<GridLineAt> {
    if !at.is_finite() {
        return Vec::new();
    }
    let radix = ctx.ladder.uniform_factor() as i64;
    // (minor step, share of the cross-fade, strength of its own lines) per level.
    let levels: Vec<(f64, f32, f32)> = match grid_blend(half_height, ctx) {
        Some(b) => {
            let (share_hi, (own_lo, own_hi)) = (b.share_hi(), b.own());
            vec![(b.lo, 1.0 - share_hi, own_lo), (b.hi, share_hi, own_hi)]
        }
        None => vec![(ctx.grid_step(half_height).0, 1.0, 1.0)],
    };
    // (line, own strength, shared by two levels)
    let mut out: Vec<(GridLineAt, f32, bool)> = Vec::new();
    for &(step, share, own) in &levels {
        let k0 = (at / step).round();
        if !k0.is_finite() {
            continue;
        }
        let n = ((reach / step) as i64).clamp(1, cap.max(1));
        for i in -n..=n {
            let k = (k0 as i64).saturating_add(i);
            let major = if radix > 0 && k.rem_euclid(radix) == 0 { 1.0 } else { 0.0 };
            let fade = if major > 0.0 { 1.0 } else { ctx.ladder.minor_screen_fade(step, half_height, ctx.viewport_height_px) };
            out.push((GridLineAt { offset: k as f64 * step - at, weight: share, major }, own * fade, false));
        }
    }
    out.sort_by(|a, b| a.0.offset.total_cmp(&b.0.offset));
    let tol = levels.iter().map(|l| l.0).fold(f64::INFINITY, f64::min) * 1e-6;
    let mut merged: Vec<(GridLineAt, f32, bool)> = Vec::with_capacity(out.len());
    for (line, own, _) in out {
        match merged.last_mut() {
            Some((last, _, shared)) if (line.offset - last.offset).abs() <= tol => {
                let weight = last.weight + line.weight;
                last.major = if weight > 0.0 { (last.major * last.weight + line.major * line.weight) / weight } else { last.major };
                last.weight = weight.min(1.0);
                *shared = true;
            }
            _ => merged.push((line, own, false)),
        }
    }
    merged.into_iter().map(|(line, own, shared)| if shared { line } else { GridLineAt { weight: own, ..line } }).filter(|l| l.weight > 0.0).collect()
}

/// The step of the grid's lines the viewport draws at this zoom (#9843).
///
/// Away from a cross-fade it is the step of the level the grid is drawn at. In a cross-fade that
/// level is the one with the bigger weight, and its lines are drawn as long as it has lines of
/// its own: the levels 2 and 5 do not nest, so each of them fades its own lines out over its
/// half of the cross-fade, and at the middle of it only the lines the two share (every 10 mm)
/// are drawn. The crossings the user can see are then those, and there is no crossing at 5 mm
/// to snap to.
fn grid_drawn_step(half_height: f64, ctx: GridDrawContext) -> f64 {
    let (minor, _) = ctx.grid_step(half_height);
    let Some(b) = grid_blend(half_height, ctx) else {
        return minor;
    };
    let (own_lo, own_hi) = b.own();
    // A nested level that still draws its own lines is drawn at its own step: the crossings the
    // user sees are the finer ones.
    if b.nested && own_lo > 0.0 {
        return b.lo;
    }
    // The level with the bigger weight is the one the grid is drawn at (`grid_step`).
    let (level, own) = if b.s >= 0.5 { (b.hi, own_hi) } else { (b.lo, own_lo) };
    if own > 0.0 { level } else { grid_shared_step(&b) }
}

/// The step of the lines two levels of a cross-fade share: the lines both of them draw.
///
/// The levels that nest (1 and 2, 5 and 10) share the lines of the coarser one. The levels that
/// do not nest (2 and 5) share only the lines every 10 mm, which is the finer level's major
/// step.
fn grid_shared_step(b: &GridBlend) -> f64 {
    if b.nested { b.hi } else { b.lo * (b.hi / b.lo) }
}

/// The grid a sketch's points snap to: the lines on screen, and the same step again.
///
/// Both values are the step of the lines the viewport draws ([`grid_drawn_step`]). Away from a
/// cross-fade that is [`GridDrawContext::grid_step`]'s minor. Inside a nested cross-fade it is the
/// finer level, for the whole fade, including the half where `grid_step` still names that finer
/// level. The snap sits on those lines. The lattice between them is [`sketch_grid_fine_step`].
pub fn sketch_grid_step(half_height: f64) -> (f64, f64) {
    sketch_grid_step_with(half_height, GridDrawContext::default())
}

pub fn sketch_grid_step_with(half_height: f64, ctx: GridDrawContext) -> (f64, f64) {
    let drawn = grid_drawn_step(half_height, ctx);
    (drawn, drawn)
}

/// The step of the finer lattice a sketch's points snap to when they do not snap to the visible
/// crossings (`Prefs.sketch_snap_to_visible_grid` off): a tenth of the `drawn` step (#41286).
pub fn sketch_grid_fine_step(drawn: f64) -> f64 {
    drawn / 10.0
}

/// Length snap step for 3D manipulator drags at this zoom, in model millimetres.
///
/// The step of the lines on screen (`sketch_grid_step_with`'s second value, the same as its
/// first): moves and offsets land on the grid the user can see.
pub fn manipulator_snap_step(half_height: f64, ctx: GridDrawContext) -> f64 {
    sketch_grid_step_with(half_height, ctx).1
}

/// The crossing of the drawn grid's lines nearest `p`, when the pointer means that crossing:
/// the point the user can see and means (#7114).
///
/// The crossing takes the pointer when the pointer means it, and the finer lattice holds it
/// otherwise: the rule is in `sketch_grid_takes_crossing`.
pub fn sketch_grid_crossing(p: Vec2, minor: f64, fine: f64) -> Option<Vec2> {
    let crossing = Vec2::new((p.x / minor).round() * minor, (p.y / minor).round() * minor);
    let taken = sketch_grid_takes_crossing(crossing.dist(p), sketch_grid_lattice(p, fine).dist(p), fine);
    taken.then_some(crossing)
}

/// How close the pointer has to be to a point of the finer lattice for it to count as being on
/// it exactly: a thousandth of a fine step.
///
/// The pointer comes from the screen, so it is never exactly on a lattice point: the harness
/// leaves the pointer of the scenario `s12_pattern_bodies` at `14.000001516401388`, a millionth
/// and a half off. The tolerance is a thousandth of a fine step, so it swallows that noise and
/// the noise of any other view (both grow with the view), and it is still two hundred times
/// smaller than the quarter of a fine step the last clause measures.
const SKETCH_GRID_EXACT: f64 = 1e-3;

/// How many fine steps the crossing of the drawn grid may take the pointer (#9843).
///
/// The crossing is a point of the finer lattice too, so the pointer may land on it from two fine
/// steps away at most: the point does not move farther than that from where the pointer was.
const SKETCH_GRID_CROSSING_STEPS: f64 = 2.0;

/// Whether the crossing of the drawn grid's lines takes the pointer that is `d` away from it,
/// when the lattice's point is `l` away from it.
///
/// `sketch_grid_step_with` passes the drawn step as both steps. The lattice points are then the
/// crossings, so rule 1 never keeps a point between them: the two distances are the same, and
/// the rule asks for a lattice hit that is not also a crossing. The nearest crossing is at most
/// half a step away, which is inside one step, so rule 2 takes every pointer onto that crossing.
/// A caller that still passes a finer step keeps the window below.
///
/// The rules, in order:
///
/// 1. **A pointer that is on a point of the finer lattice keeps that exact value.** The drawn
///    grid does not carry it off to the crossing beside it, so a value the user placed (`14`,
///    an exact radius) stays where it is.
/// 2. **The crossing takes the pointer when it is within a fine step of it.** That is the
///    crossing's own place on the finer lattice and the one right beside it, which is the case
///    the issue is about: the pointer is aimed at the crossing the user can see.
/// 3. **The crossing takes the pointer further out only when the finer lattice cannot hold
///    it, and only from two fine steps away.** A pointer that is more than a quarter of a fine
///    step away from any point of the lattice has no exact value to hold, so the crossing is
///    the better answer; but the crossing takes it only when it is no farther than two fine
///    steps, so that the point does not move more than two fine steps from where the pointer
///    was (#9843).
/// 4. Otherwise the finer lattice holds the pointer.
fn sketch_grid_takes_crossing(d: f64, l: f64, fine: f64) -> bool {
    // The exact value of a lattice point wins over the crossing beside it (rule 1).
    if l <= fine * SKETCH_GRID_EXACT && d > fine * SKETCH_GRID_EXACT {
        return false;
    }
    // The crossing takes the pointer within a fine step of it, or when the lattice cannot hold
    // it and the crossing is no farther than two fine steps (rules 2 and 3).
    d <= fine || (l > fine / 4.0 && d <= fine * SKETCH_GRID_CROSSING_STEPS)
}

/// The point of the finer lattice between the crossings nearest `p`.
pub fn sketch_grid_lattice(p: Vec2, fine: f64) -> Vec2 {
    Vec2::new(sketch_grid_lattice_axis(p.x, fine), sketch_grid_lattice_axis(p.y, fine))
}

/// The point of the finer lattice between the crossings nearest `v`.
pub fn sketch_grid_lattice_axis(v: f64, fine: f64) -> f64 {
    (v / fine).round() * fine
}

/// The point of the grid a sketch's point lands on: the crossing of the drawn grid's lines when
/// the pointer means one, and the finer lattice between the crossings otherwise (#7114).
pub fn sketch_grid_point(p: Vec2, minor: f64, fine: f64) -> Vec2 {
    match sketch_grid_crossing(p, minor, fine) {
        Some(crossing) => crossing,
        None => sketch_grid_lattice(p, fine),
    }
}

/// The free coordinate of a sketch's point that lines up with another point: a crossing of the
/// drawn grid when the lined-up coordinate is on one, and the drawn step otherwise.
///
/// `free` is the coordinate the pointer gives and `fixed` the one the point lines up with, on the
/// other axis. The crossing has to run through `fixed`. The lattice is the drawn step, so a
/// coordinate that is off a crossing still snaps to a drawn line.
pub fn sketch_grid_free(free: f64, fixed: f64, minor: f64, fine: f64) -> f64 {
    let on_line = (fixed / minor).round() * minor;
    if (on_line - fixed).abs() > minor * 1e-6 {
        return sketch_grid_lattice_axis(free, fine);
    }
    let crossing = (free / minor).round() * minor;
    let lattice = sketch_grid_lattice_axis(free, fine);
    let taken = sketch_grid_takes_crossing((crossing - free).abs(), (lattice - free).abs(), fine);
    if taken { crossing } else { lattice }
}

/// How the grid fades out with the distance from the middle of the view (#4214).
///
/// The grid used to stop at a fixed distance, so its edge showed as a cut across the picture. It
/// now fades: at full strength near the middle of the view, and gone before the grid's own edge
/// and before the picture's far plane cuts the ground, so that neither of them shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridFade {
    /// The distance from the middle of the view where the grid starts to dim.
    pub start: f64,
    /// The distance from the middle of the view where the grid is gone.
    pub end: f64,
}

impl GridFade {
    /// The fade for a view of the given half height, seen at the given slant (the cosine of the
    /// angle between the view and the grid's plane), over a grid of the given half size, that
    /// reaches no further than `far_reach` before the picture's far plane cuts the ground.
    pub fn new(half_height: f64, slant: f64, ext: f64, far_reach: f64) -> Self {
        // The distance from the middle of the view to its edge, measured on the grid's plane: the
        // ground stretches as it is seen at a slant, as the grid's own size does (#3087).
        let reach = half_height / slant.abs().max(0.25);
        // The grid is gone before its own edge, and before the far plane cuts the ground, so that
        // neither of them shows as a cut.
        let end = (2.2 * reach).min(ext).min(far_reach);
        GridFade { start: 0.6 * reach.min(end), end }
    }

    /// How much of the grid is left at a distance from the middle of the view.
    pub fn alpha(&self, d: f64) -> f32 {
        if !d.is_finite() {
            return 0.0;
        }
        if d <= self.start {
            return 1.0;
        }
        if d >= self.end || self.end <= self.start {
            return 0.0;
        }
        ((self.end - d) / (self.end - self.start)) as f32
    }

    /// Visit each piece the grid's line at the given offset from the middle is drawn in, without
    /// allocating a vector per line: `(s0, s1, alpha)` along the grid's other axis.
    pub fn for_each_piece(&self, offset: f64, mut f: impl FnMut(f64, f64, f32)) {
        let off = offset.abs();
        if !(self.end > 0.0) || off >= self.end {
            return;
        }
        // Where the grid is still at full strength.
        let solid = if off < self.start { (self.start * self.start - off * off).max(0.0).sqrt() } else { 0.0 };
        if solid > 0.0 {
            f(-solid, solid, 1.0);
        }
        // The fading ends, in pieces whose distance from the middle grows evenly, so that the
        // grid dims evenly too.
        let from = off.max(self.start);
        for k in 0..GRID_FADE_STEPS {
            let (d0, d1) =
                (from + (self.end - from) * k as f64 / GRID_FADE_STEPS as f64, from + (self.end - from) * (k + 1) as f64 / GRID_FADE_STEPS as f64);
            let (s0, s1) = ((d0 * d0 - off * off).max(0.0).sqrt(), (d1 * d1 - off * off).max(0.0).sqrt());
            let alpha = self.alpha((d0 + d1) * 0.5);
            if alpha > 0.0 {
                f(s0, s1, alpha);
                f(-s1, -s0, alpha);
            }
        }
    }

    /// The pieces the grid's line at the given offset from the middle is drawn in: each with the
    /// alpha the fade gives it at the distance where it lies. The line runs along the grid's other
    /// axis; it is drawn whole where the grid is at full strength, and in pieces that fade
    /// towards its ends.
    pub fn pieces(&self, offset: f64) -> Vec<(f64, f64, f32)> {
        let mut out = Vec::new();
        self.for_each_piece(offset, |s0, s1, alpha| out.push((s0, s1, alpha)));
        out
    }
}

/// How many pieces a grid line's fading end is drawn in: enough that the grid dims evenly, few
/// enough that the grid stays cheap to draw.
const GRID_FADE_STEPS: u32 = 12;

/// How far the grid reaches before the picture's far plane cuts the ground: the distance on the
/// grid's plane from the middle of the view to where the far plane ends it (#4214). Looking
/// straight down, the ground's depth does not grow and the far plane never cuts it.
///
/// `c` is the middle of the view and `n` the grid's normal, both in the world.
pub fn grid_far_reach(cam: &Camera, far: f64, c: Vec3, n: Vec3) -> f64 {
    let eye = cam.eye();
    // The direction the camera looks, and where it looks on the grid's plane: the ground's
    // forward direction, which the depth grows along.
    let view = -cam.back();
    let forward = view - n * view.dot(n);
    let len = forward.len();
    if len < 1e-9 {
        return f64::INFINITY;
    }
    let depth = (c - eye).dot(view);
    if far <= depth {
        return 0.0;
    }
    (far - depth) / len
}

/// Sketch curves as world polylines with their colour.
pub fn sketch_lines(sk: &Sketch, plane: &Plane, active: bool, determined: &[bool]) -> Vec<(Vec<Vec3>, Rgb, bool)> {
    sketch_lines_with_sampler(sk, plane, active, determined, world_curve_parts)
}

/// A sketch curve as world polylines: the sampler of [`scene`] and [`sketch_lines`].
pub fn world_curve_parts(sk: &Sketch, i: usize, plane: &Plane) -> Vec<Vec<Vec3>> {
    sk.segs(i).into_iter().map(|seg| seg.polyline(0.02).iter().map(|p| plane.to_world(*p)).collect()).collect()
}

/// Sketch display paths with the same visibility and styling as [`sketch_lines`].
///
/// The sampler receives each visible 2D curve once and returns world-coordinate
/// parts. Parts remain separate, so a view-dependent sampler can leave clipping
/// gaps without drawing a line across them. Already placed 3D wires retain their
/// existing paths. Sampling changes only display geometry, never the sketch.
pub fn sketch_lines_with_sampler(
    sk: &Sketch,
    plane: &Plane,
    active: bool,
    determined: &[bool],
    sampler: impl FnMut(&Sketch, usize, &Plane) -> Vec<Vec<Vec3>>,
) -> Vec<(Vec<Vec3>, Rgb, bool)> {
    sketch_lines_in(sk, plane, active, determined, None, &[], sampler, &Palette::DEFAULT)
}

/// [`sketch_lines_with_sampler`] for a sketch given a colour of its own (#18115), `own`, which
/// the caller reads from the design ([`solidcraft_doc::Document::sketch_color`]): the model's
/// solved copy may still hold an older one, as a colour rebuilds nothing.
pub fn sketch_lines_in_own_color(
    sk: &Sketch,
    plane: &Plane,
    active: bool,
    determined: &[bool],
    own: Option<[u8; 3]>,
    sampler: impl FnMut(&Sketch, usize, &Plane) -> Vec<Vec<Vec3>>,
) -> Vec<(Vec<Vec3>, Rgb, bool)> {
    sketch_lines_in(sk, plane, active, determined, own, &[], sampler, &Palette::DEFAULT)
}

/// The colour each curve of `drawn`, a solved copy of the design's sketch `id`, takes from its
/// text (#28108); `None` for a text without one and for every other curve. Read from the design by
/// the text's link: the solved copy may still hold an older colour, as a colour rebuilds nothing.
pub fn sketch_text_colors(doc: &solidcraft_doc::Document, id: u64, drawn: &Sketch) -> Vec<Option<[u8; 3]>> {
    let colors: std::collections::HashMap<&str, [u8; 3]> = doc
        .sketch(id)
        .into_iter()
        .flat_map(|sketch| &sketch.links)
        .filter_map(|link| match &link.source {
            solidcraft_sketch::LinkSource::Text { color, .. } => color.map(|color| (link.id.as_str(), color)),
            _ => None,
        })
        .collect();
    if colors.is_empty() {
        return Vec::new();
    }
    drawn.curves.iter().map(|curve| colors.get(curve.link.as_deref()?).copied()).collect()
}

/// [`sketch_lines_in_own_color`] with individual colours for text curves.
pub fn sketch_lines_in_own_color_and_text(
    sk: &Sketch,
    plane: &Plane,
    active: bool,
    determined: &[bool],
    own: Option<[u8; 3]>,
    text_colors: &[Option<[u8; 3]>],
    sampler: impl FnMut(&Sketch, usize, &Plane) -> Vec<Vec<Vec3>>,
) -> Vec<(Vec<Vec3>, Rgb, bool)> {
    sketch_lines_in(sk, plane, active, determined, own, text_colors, sampler, &Palette::DEFAULT)
}

/// [`sketch_lines_with_sampler`] in the colours of `p`. A sketch's own colour `own` (#18115)
/// takes the place of the finished-sketch colour while the sketch is not being edited: its
/// ordinary curves and drawn 3D curves. Projected, lost, locked, construction and centreline
/// curves keep the palette's colours, and an edited sketch keeps its state colours, which tell
/// what is still free.
fn sketch_lines_in(
    sk: &Sketch,
    plane: &Plane,
    active: bool,
    determined: &[bool],
    own: Option<[u8; 3]>,
    text_colors: &[Option<[u8; 3]>],
    mut sampler: impl FnMut(&Sketch, usize, &Plane) -> Vec<Vec<Vec3>>,
    p: &Palette,
) -> Vec<(Vec<Vec3>, Rgb, bool)> {
    let done = match own {
        Some([r, g, b]) if !active => Rgb(r, g, b),
        _ => p.sketch_done,
    };
    let mut out = Vec::new();
    let in_group: std::collections::HashSet<&str> =
        sk.groups.iter().flat_map(|b| b.curves.iter().chain(std::iter::once(&b.axis))).map(String::as_str).collect();
    // While a group is open for editing its contents, they take the group's colour and the rest
    // of the sketch the colour of a sketch not being edited.
    let open = if active { sk.open_contents().map(|(_, curves)| curves) } else { None };
    let shown = sketch_curves_visible(sk);
    for (i, c) in sk.curves.iter().enumerate() {
        if !shown.get(i).copied().unwrap_or(false) {
            continue;
        }
        let determined_now = determined.get(i).copied().unwrap_or(false);
        let opened = open.as_ref().map(|inside| inside.get(i).copied().unwrap_or(false));
        let col = if c.link.is_some() && !sk.is_text_curve(i) {
            if sk.is_lost_curve(i) { p.sketch_lost } else { p.sketch_projected }
        } else if c.fixed {
            p.sketch_locked
        } else if opened == Some(true) {
            p.sketch_group
        } else if opened == Some(false) {
            p.sketch_done
        } else if active && !determined_now && in_group.contains(c.id.as_str()) {
            p.sketch_group
        } else if c.centerline {
            p.sketch_centerline
        } else if c.construction {
            if active && determined.get(i).copied().unwrap_or(false) { p.sketch_fixed } else { p.sketch_construction }
        } else if !active {
            done
        } else if determined_now {
            p.sketch_fixed
        } else {
            p.sketch
        };
        // Custom text colours apply only to finished, ordinary text curves.
        // While editing, sketch state colours retain priority.
        let col = if !active && sk.is_text_curve(i) && !c.fixed && !c.centerline && !c.construction {
            text_colors.get(i).copied().flatten().map_or(col, |[r, g, b]| Rgb(r, g, b))
        } else {
            col
        };
        for part in sampler(sk, i, plane) {
            out.push((part, col, c.construction || c.centerline));
        }
    }
    // Virtual sharp corners (kept by fillets and chamfers): thin extension lines from the
    // curves to the corner, like construction geometry. An arc's extension comes as short pieces
    // end to end: they join into one polyline, so its dashes run on instead of restarting at each.
    for (_, ext) in sk.virtual_corners() {
        let mut run: Vec<Vec2> = Vec::new();
        for (a, b) in ext {
            if !run.is_empty() && run.last() != Some(&a) {
                out.push((run.iter().map(|q| plane.to_world(*q)).collect(), p.sketch_construction, true));
                run.clear();
            }
            if run.is_empty() {
                run.push(a);
            }
            run.push(b);
        }
        if !run.is_empty() {
            out.push((run.iter().map(|q| plane.to_world(*q)).collect(), p.sketch_construction, true));
        }
    }
    // 3D curves are in world coordinates already.
    let hidden_link = |w: &solidcraft_sketch::Wire| w.link.as_deref().and_then(|l| sk.link(l)).is_some_and(|l| l.hidden);
    for w in sk.wires.iter().filter(|w| w.ink_diameter.is_none() && (!w.fit.is_empty() || !sk.view.hide_projected) && !hidden_link(w)) {
        // Curves drawn in a 3D sketch look like the sketch's own; included ones are references.
        let col = if w.fit.is_empty() {
            p.sketch_projected
        } else if active {
            p.sketch
        } else {
            done
        };
        out.push((w.pts.clone(), col, false));
    }
    out
}

/// Should sketch curve `i` be drawn and picked? The Sketch Palette's two geometry toggles each
/// hide one category, and a curve belongs to the category its colour already names in
/// [`sketch_lines_with_sampler`]: a linked curve is projected reference geometry (Projected
/// Geometries), anything else carrying the `construction` line type is construction geometry
/// (Construction Geometries). Text outlines are linked curves that the Text feature draws, so
/// they are never reference geometry and always show. Centerlines are their own line type and
/// no toggle hides them.
///
/// Drawing and picking share this one answer so they cannot drift: geometry that is not on
/// screen is never clickable, and geometry on screen always is.
pub fn sketch_curve_visible(sk: &Sketch, i: usize) -> bool {
    curve_visible_with(sk, i, || sk.cut_source_of(i))
}

/// [`sketch_curve_visible`] for every curve at once (by index): the hidden cut sources are found
/// once for the whole sketch, for a loop over its curves.
pub fn sketch_curves_visible(sk: &Sketch) -> Vec<bool> {
    let sources = sk.cut_sources();
    (0..sk.curves.len()).map(|i| curve_visible_with(sk, i, || sources.get(i).copied().unwrap_or(false))).collect()
}

fn curve_visible_with(sk: &Sketch, i: usize, cut_source: impl FnOnce() -> bool) -> bool {
    let Some(c) = sk.curves.get(i) else { return false };
    if c.spline_handle_of.is_some() || (c.spline_control_polygon_of.is_some() && sk.view.hide_control_polygons) {
        return false;
    }
    // The linked source of a trimmed projection stays in its link, but its pieces stand for it.
    if c.link.is_some() && c.construction && cut_source() {
        return false;
    }
    if c.link.is_some() && !sk.is_text_curve(i) {
        // A hidden link is left out of the view only (it still bounds profiles).
        return !sk.view.hide_projected && !c.link.as_deref().and_then(|l| sk.link(l)).is_some_and(|l| l.hidden);
    }
    !(c.construction && sk.view.hide_construction)
}

/// One tangent guide of a selected fit spline: the guide runs from `mirror` through `fit` to
/// `handle`. `point` is the stored handle point, `None` while the spline only shows where its
/// handles start (they are stored by the first drag of one, #6502).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SplineGuide {
    pub fit: Vec2,
    pub handle: Vec2,
    pub mirror: Vec2,
    pub point: Option<usize>,
}

/// The tangent guides spline `curve` shows while it is selected: one per fit point, from its
/// stored handles, or else from where [`Sketch::spline_handle_preview`] would start them. Empty
/// for a curve that is not a fit spline or cannot take handles.
pub fn spline_tangent_guides(sk: &Sketch, curve: usize) -> Vec<SplineGuide> {
    let Some(CurveKind::Spline { pts, control: false, handles, .. }) = sk.curves.get(curve).map(|c| &c.kind) else {
        return Vec::new();
    };
    let guide = |fit: Vec2, handle: Vec2, point| SplineGuide { fit, handle, mirror: fit * 2.0 - handle, point };
    if !handles.is_empty() {
        return pts.iter().zip(handles).filter_map(|(fit, handle)| Some(guide(sk.point(*fit)?, sk.point(*handle)?, Some(*handle)))).collect();
    }
    let Some(preview) = sk.spline_handle_preview(curve) else { return Vec::new() };
    pts.iter().zip(preview).filter_map(|(fit, handle)| Some(guide(sk.point(*fit)?, handle, None))).collect()
}

/// The full, two-sided display segment for a spline's tangent construction line.
pub fn spline_handle_display_line(sk: &Sketch, i: usize) -> Option<(Vec2, Vec2)> {
    let helper = sk.curves.get(i)?;
    let parent = helper.spline_handle_of.as_deref()?;
    let (CurveKind::Line { a, b }, parent_index) = (&helper.kind, sk.curve_index(parent)?) else {
        return None;
    };
    let CurveKind::Spline { pts, handles, .. } = &sk.curves.get(parent_index)?.kind else {
        return None;
    };
    let (fit_point, handle_point) = pts
        .iter()
        .zip(handles)
        .find_map(|(fit, handle)| ((*fit == *a && *handle == *b) || (*fit == *b && *handle == *a)).then_some((*fit, *handle)))?;
    let origin = sk.point(fit_point)?;
    let handle = sk.point(handle_point)?;
    let direction = handle - origin;
    Some((origin - direction, handle))
}

/// Point roles shown and picked individually. Associated offsets keep their generated
/// fit nodes private until their association is broken, except an open offset's two ends,
/// which other curves snap and constrain to. A projected control point spline shows its two
/// ends only. Build once per sketch/frame.
pub struct SketchPointVisibility<'a> {
    hidden: std::collections::HashSet<&'a str>,
}

impl<'a> SketchPointVisibility<'a> {
    pub fn new(sk: &'a Sketch) -> Self {
        // A trimmed or chain offset's curves too (#4590 on the tracker): their control points
        // are the offset's, not the user's, and showed as hundreds of dots along a fillet's rim.
        let outputs: std::collections::HashSet<&str> = sk
            .freeform_offsets
            .iter()
            .map(|o| o.output.as_str())
            .chain(sk.freeform_chain_offsets.iter().flat_map(|o| o.outputs.iter().map(String::as_str)))
            .collect();
        // A repeated link ID names its first link, as Sketch::link does.
        let mut seen = std::collections::HashSet::new();
        let text: std::collections::HashSet<&str> = sk
            .links
            .iter()
            .filter(|l| seen.insert(l.id.as_str()))
            .filter(|l| l.kind == solidcraft_sketch::LinkKind::Text)
            .map(|l| l.id.as_str())
            .collect();
        // Points of hidden links are not shown or picked either.
        let concealed: std::collections::HashSet<&str> = sk.links.iter().filter(|l| l.hidden).map(|l| l.id.as_str()).collect();
        let mut hidden: std::collections::HashSet<&str> = sk
            .points
            .iter()
            .filter(|p| p.link.as_deref().is_some_and(|l| text.contains(l) || concealed.contains(l)))
            .map(|p| p.id.as_str())
            .collect();
        // A projected (linked) control point spline is fixed to its source and its control points
        // lie off the curve and cannot be moved, so they only cluttered it: it shows as the curve
        // and its two ends.
        let projected = |c: &&solidcraft_sketch::Curve| c.link.is_some() && matches!(c.kind, CurveKind::Spline { control: true, .. });
        for curve in sk.curves.iter().filter(|c| outputs.contains(c.id.as_str()) || projected(c)) {
            let ends = curve.kind.ends();
            let interior = curve.kind.point_ids().into_iter().filter(|i| ends.is_none_or(|(a, b)| *i != a && *i != b));
            hidden.extend(interior.filter_map(|i| sk.points.get(i).map(|p| p.id.as_str())));
        }
        // A lead-in round's helper points lie off it, beside and at the corner it rounds.
        hidden.extend(sk.lead_in_own_points().into_iter().filter_map(|i| sk.points.get(i).map(|p| p.id.as_str())));
        // The points of a projected curve that pieces were cut from (#8979), where no other curve
        // uses them: the trimmed-away end of a projected edge is not there to snap to.
        let sources = sk.cut_sources();
        if sources.contains(&true) {
            let mut shown = vec![false; sk.points.len()];
            let mut cut = vec![false; sk.points.len()];
            for (i, curve) in sk.curves.iter().enumerate() {
                let flags = if sources.get(i).copied().unwrap_or(false) { &mut cut } else { &mut shown };
                for p in curve.kind.point_ids() {
                    if let Some(f) = flags.get_mut(p) {
                        *f = true;
                    }
                }
            }
            hidden.extend(
                sk.points
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| cut.get(*i).copied().unwrap_or(false) && !shown.get(*i).copied().unwrap_or(true))
                    .map(|(_, p)| p.id.as_str()),
            );
        }
        for handle in sk.curves.iter().flat_map(|curve| match &curve.kind {
            CurveKind::Spline { handles, .. } => handles.as_slice(),
            _ => &[],
        }) {
            if let Some(point) = sk.points.get(*handle) {
                hidden.insert(point.id.as_str());
            }
        }
        Self { hidden }
    }

    pub fn takes(&self, point: &solidcraft_sketch::SPoint) -> bool {
        !self.hidden.contains(point.id.as_str())
    }
}

/// Should sketch point `i` be drawn or picked individually? Text outlines and derived
/// offset fit nodes (but an open offset's ends) are private. Batch callers use [`SketchPointVisibility`].
pub fn sketch_point_visible(sk: &Sketch, i: usize) -> bool {
    sk.points.get(i).is_some_and(|p| SketchPointVisibility::new(sk).takes(p))
}

/// Stable identification colour shared by every body of a component.
pub fn component_color(s: &Session, component: u64) -> Option<[u8; 3]> {
    s.colored_components?;
    Some(s.doc.component_identification_color(component))
}

/// The scene for a headless render, cut by the session's section. A model that cannot be placed
/// is the error.
pub fn scene(s: &Session, cam: &Camera) -> Result<Scene> {
    scene_with_section(s, cam, &s.section_cuts())
}

/// The scene for a headless render, cut by `section` (its cuts, a slice as its two walls:
/// [`crate::section_cuts`]) instead of the session's:
/// the app passes the cut its viewport shows (an open Section Analysis dialog's preview, a
/// sketch's Slice), so model renders match the window.
pub fn scene_with_section(s: &Session, cam: &Camera, section: &[SectionPlane]) -> Result<Scene> {
    scene_with_guides(s, cam, section, Guides::default())
}

/// The plane of the sketch that is open, if any: it always shows a grid, whatever the Grid switch
/// says (outside a sketch the grid is the user's choice).
pub fn open_sketch_plane(s: &Session) -> Result<Option<Plane>> {
    let Some(id) = s.active_sketch else { return Ok(None) };
    Ok(s.world_state()?.sketch(id).map(|ss| ss.plane))
}

/// The grid on a sketch plane: its centre (the view target's foot on the plane, snapped to the
/// major step in the plane's own axes) and the plane's x and y directions.
pub fn sketch_grid_frame(plane: &Plane, target: Vec3, major: f64) -> (Vec3, Vec3, Vec3) {
    let snap = |d: Vec3| d * (((target - plane.origin).dot(d) / major).round() * major);
    (plane.origin + snap(plane.x) + snap(plane.y), plane.x, plane.y)
}

/// What a headless render draws besides the model: the ground grid and the origin's axes.
/// Both are on by default; the grid lies on Z 0, so it cuts through a model that straddles it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Guides {
    /// The ground grid.
    pub grid: bool,
    /// The origin's axes. An axis hidden with `browser.visibility` (`X`, `Y`, `Z`, or the whole
    /// `origin` folder) stays hidden whatever this says, as in the viewport.
    pub axes: bool,
    /// Picture height in pixels. Minor grid lines fade by their spacing on a picture of this
    /// height, as they do in the window. `0` leaves them at full strength: the caller has no
    /// picture size.
    pub viewport_height_px: u32,
    /// Spacing ladder the grid is drawn with. [`GridLadder::DEFAULT`] is one millimetre
    /// subdivided by ten. A window picture and a motion export set the design's ladder.
    pub ladder: GridLadder,
}

impl Default for Guides {
    fn default() -> Self {
        Guides { grid: true, axes: true, viewport_height_px: 0, ladder: GridLadder::DEFAULT }
    }
}

/// What a model render (`ui.render`, the MCP `screenshot`) takes to show bodies differently in
/// that one picture: `isolate` and `hide` (body names, as `browser.visibility`'s `items`, or
/// occurrence paths, as its `paths`) and `opacity` (a list of `browser.opacity` parameters).
pub const PICTURE_SHOWN_KEYS: [&str; 3] = ["isolate", "hide", "opacity"];

/// Whether `p` asks a model render to show bodies differently ([`PICTURE_SHOWN_KEYS`]).
pub fn picture_shown_asked(p: &serde_json::Value) -> bool {
    PICTURE_SHOWN_KEYS.iter().any(|k| p.get(*k).is_some_and(|v| !v.is_null()))
}

/// `cam` framing what `s` shows, looking the same way: a model render's `fit`. `s` is what the
/// picture is drawn from ([`picture_shown`]), so bodies left out of it do not count.
pub fn picture_fit(s: &Session, mut cam: Camera) -> Result<Camera> {
    cam.fit(&solidcraft_render::view_bounds(&bounds(s)?));
    Ok(cam)
}

/// A copy of `s` to draw one picture from ([`Session::drawn_copy`]), showing what `p` asks
/// ([`PICTURE_SHOWN_KEYS`]): `isolate` first (as `browser.visibility` with `isolate: true`), then
/// `hide` (as `browser.visibility` with `visible: false`), then each `opacity` (as
/// `browser.opacity`). Only the copy changes: the design, what it shows and its undo history stay
/// as they are. `None` when `p` asks for none of them; a target that names nothing is the error.
pub fn picture_shown(s: &Session, p: &serde_json::Value) -> Result<Option<Session>> {
    use serde_json::{Value, json};
    const CMD: &str = "ui.render";
    if !picture_shown_asked(p) {
        return Ok(None);
    }
    let asked = |k: &str| p.get(k).filter(|v| !v.is_null());
    // Body names (or other Browser items) and occurrence paths, apart.
    let targets = |k: &str| -> Result<Option<(Vec<Value>, Vec<Value>)>> {
        let Some(v) = asked(k) else { return Ok(None) };
        let list = v
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 10_000)
            .ok_or_else(|| crate::params::bad(CMD, format!("`{k}` must list 1..10000 body names or occurrence paths ([ids])")))?;
        let (paths, items): (Vec<Value>, Vec<Value>) = list.iter().cloned().partition(Value::is_array);
        Ok(Some((items, paths)))
    };
    let mut copy = s.drawn_copy();
    let mut run =
        |k: &str, id: &str, q: Value| -> Result<()> { copy.execute(id, &q).map(|_| ()).map_err(|e| crate::params::bad(CMD, format!("`{k}`: {e}"))) };
    if let Some((items, paths)) = targets("isolate")? {
        let q = match (items.is_empty(), paths.is_empty()) {
            (false, true) => json!({"visible": true, "isolate": true, "items": items}),
            (true, false) => json!({"visible": true, "isolate": true, "paths": paths}),
            _ => return Err(crate::params::bad(CMD, "`isolate` takes body names or occurrence paths, not both")),
        };
        run("isolate", "browser.visibility", q)?;
    }
    if let Some((items, paths)) = targets("hide")? {
        if !items.is_empty() {
            run("hide", "browser.visibility", json!({"visible": false, "items": items}))?;
        }
        if !paths.is_empty() {
            run("hide", "browser.visibility", json!({"visible": false, "paths": paths}))?;
        }
    }
    if let Some(v) = asked("opacity") {
        let list = v
            .as_array()
            .filter(|a| !a.is_empty() && a.len() <= 1_000)
            .ok_or_else(|| crate::params::bad(CMD, "`opacity` must list 1..1000 browser.opacity parameter sets ({percent, bodies?, paths?})"))?;
        for q in list {
            if !q.is_object() {
                return Err(crate::params::bad(CMD, "each `opacity` entry is browser.opacity's parameters: {percent, bodies?, paths?}"));
            }
            run("opacity", "browser.opacity", q.clone())?;
        }
    }
    Ok(Some(copy))
}

/// [`scene_with_section`] with the grid and the axes shown or left out.
pub fn scene_with_guides(s: &Session, cam: &Camera, section: &[SectionPlane], guides: Guides) -> Result<Scene> {
    scene_with_palette_and_guides(s, cam, section, world_curve_parts, &Palette::DEFAULT, guides)
}

/// A headless scene using supplied display paths for its visible sketch curves.
/// Callers can use the same pixel sampler as a GPU viewport without changing the
/// body, grid, appearance, section or sketch styling policies of [`scene`].
pub fn scene_with_sketch_sampler(s: &Session, cam: &Camera, sampler: impl FnMut(&Sketch, usize, &Plane) -> Vec<Vec<Vec3>>) -> Result<Scene> {
    scene_with_section_and_sketch_sampler(s, cam, &s.section_cuts(), sampler)
}

/// A headless scene with an explicit section and supplied sketch display paths.
pub fn scene_with_section_and_sketch_sampler(
    s: &Session,
    cam: &Camera,
    section: &[SectionPlane],
    sampler: impl FnMut(&Sketch, usize, &Plane) -> Vec<Vec<Vec3>>,
) -> Result<Scene> {
    scene_with_palette(s, cam, section, sampler, &Palette::DEFAULT)
}

/// [`scene_with_section_and_sketch_sampler`] in the colours of `p` (the app's theme).
pub fn scene_with_palette(
    s: &Session,
    cam: &Camera,
    section: &[SectionPlane],
    sampler: impl FnMut(&Sketch, usize, &Plane) -> Vec<Vec<Vec3>>,
    p: &Palette,
) -> Result<Scene> {
    build_scene(s, cam, section, Guides::default(), sampler, p, false, SceneScope::Shown)
}

/// [`scene_with_palette`] with the ground grid and the origin's axes shown or left out.
pub fn scene_with_palette_and_guides(
    s: &Session,
    cam: &Camera,
    section: &[SectionPlane],
    sampler: impl FnMut(&Sketch, usize, &Plane) -> Vec<Vec<Vec3>>,
    p: &Palette,
    guides: Guides,
) -> Result<Scene> {
    build_scene(s, cam, section, guides, sampler, p, false, SceneScope::Shown)
}

/// A picture of the view with cosmetic thread markings explicitly enabled or disabled.
/// The ordinary scene helpers leave these optional markings off.
pub fn scene_with_thread_markings(
    s: &Session,
    cam: &Camera,
    section: &[SectionPlane],
    sampler: impl FnMut(&Sketch, usize, &Plane) -> Vec<Vec<Vec3>>,
    p: &Palette,
    guides: Guides,
    cosmetic_threads: bool,
) -> crate::Result<Scene> {
    build_scene(s, cam, section, guides, sampler, p, cosmetic_threads, SceneScope::Shown)
}

/// An occurrence path tracked by a GPU motion-table slot during animation export.
#[derive(Clone, Debug)]
pub struct TrackedOccurrence {
    pub slot: u32,
    pub path: Vec<u64>,
    pub inv_base: solidcraft_doc::Mat,
}

/// [`scene_with_palette_and_guides`] that also assigns a GPU motion-table slot (`1..`) to each
/// visible occurrence placement so rigid animations can move bodies on the GPU without rebuilding
/// the scene per frame. Returns `None` for the tracked list when the scene contains moving
/// non-body features (e.g., component sketches, point clouds, or isocurves) or exceeds the GPU
/// motion table capacity, signalling callers to fall back to per-frame scene rebuilds.
pub fn scene_with_motion_slots(
    s: &Session,
    cam: &Camera,
    section: &[SectionPlane],
    p: &Palette,
    guides: Guides,
) -> Result<(Scene, Option<Vec<TrackedOccurrence>>)> {
    let mut tracked = None;
    let scene = build_scene(s, cam, section, guides, world_curve_parts, p, false, SceneScope::Track(&mut tracked))?;
    Ok((scene, tracked))
}

/// The axis face `face` of `body` was turned about, for the grooves of brushed metal: its
/// cylinder's, cone's or torus's, or for a flat face bounded only by circles about one centre (a
/// lug's end, a boss's top) the normal through that centre, or for a sphere its centre and world Z
/// (rings of latitude, one groove direction all over). `None` for other faces.
pub fn face_turn(body: &solidcraft_kernel::Body, face: usize) -> Option<Turn> {
    use solidcraft_kernel::{FaceSurface, edge_circle, face_edge_indices, face_surface};
    let (at, along) = match face_surface(body, face)? {
        FaceSurface::Cylinder { origin, axis, .. } => (origin, axis),
        FaceSurface::Cone { apex, axis, .. } => (apex, axis),
        FaceSurface::Torus { center, axis, .. } => (center, axis),
        FaceSurface::Plane { normal, .. } => {
            let tol = (body.size() * 1e-6).max(1e-6);
            let mut centre = None;
            for edge in face_edge_indices(body, face) {
                let circle = edge_circle(body, edge)?;
                if !cad_geom::affine::directions_parallel((*circle.axis).into(), (*normal).into(), cad_geom::affine::PARALLEL_ANGLE) {
                    return None;
                }
                match centre {
                    None => centre = Some(circle.center),
                    Some(c) if circle.center.dist(c) <= tol => {}
                    Some(_) => return None,
                }
            }
            (centre?, normal)
        }
        FaceSurface::Sphere { center, .. } => return Some(Turn { at: center, along: Vec3::Z, sphere: true }),
    };
    Some(Turn { at, along: *along, sphere: false })
}

/// The cones faces of `body` lie on, by face, for their outlines: a cone seen from nearer its axis
/// than its side is nowhere turns away from the eye, so it has none there (#1468).
pub fn face_cones(body: &solidcraft_kernel::Body) -> Vec<(u32, Cone)> {
    let cones = solidcraft_kernel::face_cones(body).into_iter();
    cones.filter_map(|(f, axis, half_angle)| Some((u32::try_from(f).ok()?, Cone { along: *axis, half_angle }))).collect()
}

/// The turn axes of a body's brushed faces, for a body with finish `finish` and faces with looks
/// of their own `face_colors`.
fn brushed_turns(
    body: &solidcraft_kernel::Body,
    finish: Option<&OpaqueSurface>,
    face_colors: &[(u32, Rgb, Option<OpaqueSurface>)],
) -> Vec<(u32, Turn)> {
    let brushed = |s: Option<&OpaqueSurface>| s.is_some_and(|s| is_brushed(s.metallic(), s.roughness()));
    let own: std::collections::HashMap<u32, bool> = face_colors.iter().map(|(f, _, s)| (*f, brushed(s.as_ref()))).collect();
    let rest = brushed(finish);
    if !rest && !own.values().any(|b| *b) {
        return Vec::new();
    }
    (0..body.face_count())
        .filter_map(|f| {
            let at = u32::try_from(f).ok()?;
            own.get(&at).copied().unwrap_or(rest).then(|| face_turn(body, f)).flatten().map(|t| (at, t))
        })
        .collect()
}

/// The design's shown bodies in the order they become meshes in a model render.
pub(crate) fn visible_body_meshes<'a>(
    s: &'a Session,
    state: &'a solidcraft_doc::ModelState,
) -> impl Iterator<Item = (usize, &'a solidcraft_doc::ModelBody)> {
    state.bodies.iter().enumerate().filter(|(_, b)| s.body_visible(&b.name) && s.display_opacity(&b.name) > 0.0)
}

/// Keep the backend's reason and identify the occurrence the viewer could not draw.
pub fn tessellation_error(body: &solidcraft_doc::ModelBody, error: &solidcraft_kernel::KernelError) -> String {
    format!("{} {error}", tessellation_hint(body)).replace(char::is_control, " ")
}

pub(crate) fn tessellation_hint(body: &solidcraft_doc::ModelBody) -> String {
    format!("{} — Tessellation failed for this body.", body.name).replace(char::is_control, " ")
}

/// Pictures must account for every visible body before the renderer can write anything.
pub(crate) fn picture_mesh(body: &solidcraft_doc::ModelBody) -> Result<Arc<solidcraft_geom::Mesh>> {
    body.try_mesh().map_err(|e| EngineError::Other(tessellation_error(body, &e)))
}

/// The selected bodies in their placed positions, without highlights, sketches, guides or
/// other objects. A Browser pick may itself be hidden in the main view. The camera fits
/// exactly the same bodies that are drawn, independently of visibility and isolation.
pub fn selection_scene(s: &Session, cam: &mut Camera, bodies: &[String], palette: &Palette) -> Result<Scene> {
    let names: std::collections::HashSet<&str> = bodies.iter().map(String::as_str).collect();
    let world = s.world_state()?;
    let selected: Vec<_> = world.bodies.iter().filter(|body| names.contains(body.name.as_str())).collect();
    warm_visible_meshes(&selected);
    let bounds = selected.iter().fold(Aabb3::EMPTY, |bounds, body| bounds.union(&body.mesh_bounds()));
    if !cam.fit_aspect(&crate::render::view_bounds(&bounds), 1.0) {
        return Err(crate::params::bad("tab.view.preview_selection", "nothing to frame"));
    }
    let guides = Guides { grid: false, axes: false, ..Default::default() };
    build_scene(s, cam, &[], guides, world_curve_parts, palette, true, SceneScope::Preview { names, bounds })
}

enum SceneScope<'a> {
    Shown,
    Track(&'a mut Option<Vec<TrackedOccurrence>>),
    Preview { names: std::collections::HashSet<&'a str>, bounds: Aabb3 },
}

fn build_scene(
    s: &Session,
    cam: &Camera,
    section: &[SectionPlane],
    guides: Guides,
    mut sampler: impl FnMut(&Sketch, usize, &Plane) -> Vec<Vec<Vec3>>,
    p: &Palette,
    cosmetic_threads: bool,
    scope: SceneScope<'_>,
) -> Result<Scene> {
    let (preview, tracked_out) = match scope {
        SceneScope::Shown => (None, None),
        SceneScope::Track(out) => (None, Some(out)),
        SceneScope::Preview { names, bounds } => (Some((names, bounds)), None),
    };
    // A route can join independently moving occurrences and change shape between frames.
    // Do not freeze the line in the first scene of an animation that only updates motion slots.
    let track_motions = tracked_out.is_some() && s.doc.cable_routes.is_empty();
    // The welds' beads are drawn after the bodies, display only (`Session::drawn_world_state`).
    let st = if preview.is_some() { s.world_state()? } else { s.drawn_world_state()? };
    let section: Vec<SectionPlane> =
        section.iter().filter(|c| c.origin.is_finite() && c.normal.is_finite() && c.normal.len() > 1e-9).take(MAX_SECTION_PLANES).copied().collect();
    let mut sc = Scene {
        background: Some(p.background),
        background_middle: p.background_middle,
        clip: section.iter().map(|c| c.clip()).collect(),
        clip_hatch: section.iter().map(SectionPlane::hatch).collect(),
        cap: Some(p.cap),
        plain_cap: !s.section_hatch,
        part_hatch: Some([p.cap, p.hatch[0], p.hatch[1]]),
        analysis: if preview.is_some() { None } else { s.analysis_mode().map(|mode| SceneAnalysis { mode, colors: p.analysis }) },
        ..Default::default()
    };
    let b = match &preview {
        Some((_, b)) => *b,
        None => bounds(s)?,
    };
    sc.radius = (b.diagonal() * 0.5).max(cam.half_height()).max(10.0) + b.center().dist(cam.target);
    // Grid on the ground plane (XY with Z up, XZ with Y up), drawn under the model as in the viewport.
    if guides.grid {
        let major = grid_step(cam.half_height()).1;
        // Headless pictures keep the grid on the ground, the viewport's default; an open sketch
        // has its own plane's grid (world coordinates, no camera frame).
        let (c, u, v, slant, w): (Vec3, Vec3, Vec3, f64, Box<dyn Fn(Vec3) -> Vec3>) = if let Some(pl) = open_sketch_plane(s)? {
            let (c, u, v) = sketch_grid_frame(&pl, cam.target, major);
            let n = u.cross(v);
            (c, u, v, cam.back().dot(n), Box::new(|p| p))
        } else {
            let tf = cam.to_frame(cam.target);
            let (u, v) = (Vec3::X, Vec3::Y);
            let back = cam.to_frame(cam.back());
            let n = u.cross(v);
            let snap = |a: Vec3| a * ((tf.dot(a) / major).round() * major);
            (snap(u) + snap(v), u, v, back.dot(n), Box::new(|p| cam.from_frame(p)))
        };
        // The grid reaches as far on the ground as the view is wide (the ground stretches as it
        // is seen at a slant) and fades out with the distance, so that it dissolves into the
        // distance instead of ending in a cut (#4214).
        let ext = grid_ext(cam.half_height(), major, slant);
        let far_reach = grid_far_reach(cam, cam.clip(sc.radius).1, w(c), w(u.cross(v)));
        let fade = GridFade::new(cam.half_height(), slant, ext, far_reach);
        // The grid's centre on each axis, from the plane's origin (the world's, or the sketch
        // plane's): a level fading in near a switch of the spacing lies on its own places (#9570).
        let origin = open_sketch_plane(s)?.map_or(Vec3::ZERO, |pl| pl.origin);
        let (at_u, at_v) = ((c - origin).dot(u), (c - origin).dot(v));
        // Two lines through the point `c + u * t`: one along v, one along u.
        // Minor lines fade by their spacing on the picture, as they do in the window. With no
        // picture height they stay at full strength.
        let grid_ctx = GridDrawContext { ladder: guides.ladder, viewport_height_px: f64::from(guides.viewport_height_px) };
        for (along, across, at) in [(v, u, at_u), (u, v, at_v)] {
            for line in grid_lines_with(cam.half_height(), at, fade.end, 400, grid_ctx) {
                let t = line.offset;
                // The viewport's widths (pixels). The headless picture keeps the palette's two
                // grid colours: a line two levels share with different kinds is drawn as both,
                // each as strong as its share.
                let width = 0.7 + 0.3 * f64::from(line.major);
                for (col, share) in [(p.grid_major, line.major), (p.grid, 1.0 - line.major)] {
                    if share <= 0.0 {
                        continue;
                    }
                    for (s0, s1, alpha) in fade.pieces(t) {
                        sc.grid.push(SceneLine {
                            points: vec![w(c + across * t + along * s0), w(c + across * t + along * s1)],
                            color: col,
                            alpha: alpha * line.weight * share,
                            width,
                            on_top: false,
                            motion_slot: 0,
                            sides: None,
                        });
                    }
                }
            }
        }
    }
    // The origin's axes, each unless hidden one by one (`browser.visibility`), as in the viewport.
    let axis = cam.half_height() * 0.25;
    for ((name, d), col) in [("X", Vec3::X), ("Y", Vec3::Y), ("Z", Vec3::Z)].into_iter().zip(p.axes) {
        if guides.axes && !s.visibility.hidden_origin.iter().any(|h| h == name) {
            sc.lines.push(SceneLine {
                points: vec![Vec3::ZERO, d * axis],
                color: col,
                alpha: 1.0,
                width: 1.6,
                on_top: false,
                motion_slot: 0,
                sides: None,
            });
        }
    }
    let selection: &[Sel] = if preview.is_some() { &[] } else { &s.selection };
    let selected_occurrences: Vec<String> = selection
        .iter()
        .filter_map(|x| match x {
            Sel::Occurrence { path } => s.occurrence_bodies(path, true).ok(),
            _ => None,
        })
        .flatten()
        .collect();
    let mut thread_markings = cosmetic_threads.then(|| crate::cosmetic_threads::Markings::new(&st.threads));
    // Where the section cuts each closed solid body, by its mesh in `sc.meshes`: their hatches.
    let mut cuts: Vec<(usize, u64, Vec<(Vec3, Vec3)>)> = Vec::new();
    // A body at 0% display opacity (`browser.opacity`) is not drawn, so it is not meshed for it.
    let body_paths = track_motions.then(|| solidcraft_doc::world_body_paths(&s.doc, &s.model.state()));
    let mut tracked_ok = track_motions
        && section.is_empty()
        && s.analysis.is_none()
        && shown_point_clouds(s).next().is_none()
        && body_paths.as_ref().is_some_and(|bp| bp.len() == st.bodies.len());
    let mut slot_by_path: std::collections::HashMap<Vec<u64>, u32> = std::collections::HashMap::new();
    let mut tracked: Vec<TrackedOccurrence> = Vec::new();
    let visible_with_idx: Vec<_> = match &preview {
        Some((names, _)) => st.bodies.iter().enumerate().filter(|(_, body)| names.contains(body.name.as_str())).collect(),
        None => visible_body_meshes(s, &st).collect(),
    };
    let visible: Vec<&solidcraft_doc::ModelBody> = visible_with_idx.iter().map(|(_, b)| *b).collect();
    warm_visible_meshes(&visible);
    for (body_idx, body) in visible_with_idx {
        let motion_slot = if tracked_ok
            && let Some(path) = body_paths.as_ref().and_then(|bp| bp.get(body_idx))
            && !path.is_empty()
        {
            if let Some(&slot) = slot_by_path.get(path) {
                slot
            } else {
                // Motion table supports slots 1..65535 (`MAX_MOTIONS == 65536`).
                let next = u32::try_from(tracked.len() + 1).ok().filter(|&n| n < 65_536);
                let inv_base = s.occurrence_placement(path).ok().and_then(|o| solidcraft_doc::mat_inverse(&o.world));
                match (next, inv_base) {
                    (Some(slot), Some(inv_base)) => {
                        slot_by_path.insert(path.clone(), slot);
                        tracked.push(TrackedOccurrence { slot, path: path.clone(), inv_base });
                        slot
                    }
                    _ => {
                        tracked_ok = false;
                        0
                    }
                }
            }
        } else {
            0
        };
        // How much of its opacity the body is shown with.
        let shown = if preview.is_some() { 1.0 } else { s.display_opacity(&body.name) as f32 };
        let selected = selected_occurrences.contains(&body.name) || selection.iter().any(|x| matches!(x, Sel::Body { name } if *name == body.name));
        let mesh = picture_mesh(body)?;
        // A weld's bead (no feature makes one) is one skin, with lines across it and none along it.
        // shortcut: made again for each picture, keep it with the bead if long animations get slow
        let skin = s.weld_of_body(&body.name).is_some().then(|| Arc::new(solidcraft_doc::weld_contact::bead_mesh(&mesh, true)));
        let shown_mesh = skin.as_ref().unwrap_or(&mesh);
        // The body's appearance (or imported colour) and faces with looks of their own, as in
        // the viewport.
        let to8 = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
        let color = if selected {
            p.body_selected
        } else if s.surface_types {
            // Surface Types: a plane keeps the stock grey, whatever look the body has.
            p.body
        } else if s.colored_components.is_some() {
            let [r, g, b] = s.doc.identification_tint(body).color;
            Rgb(r, g, b)
        } else {
            s.doc.body_color(body).map_or(p.body, |[r, g, b]| Rgb(to8(r), to8(g), to8(b)))
        };
        // Weld Check: a weld's bead in its grade's colour, whatever else colours the view.
        let checked = if selected { None } else { s.weld_bead_grade(&body.name) };
        let color = checked.map_or(color, |grade| {
            let [r, g, b] = grade.colour(&p.analysis).map(to8);
            Rgb(r, g, b)
        });
        let mut all_faces_opaque: Option<bool> = None;
        let mut face_opacity = Vec::new();
        let face_colors = if selected || checked.is_some() {
            Vec::new()
        } else if s.surface_types {
            // Surface Types: each face in its kind's colour, whatever look the design gives it.
            all_faces_opaque = Some(true);
            surface_types_face_colors(&body.body, &p.kernel_kinds)
        } else if s.colored_components.is_some() {
            // Identification colours share the body's opacity and have no surface finish.
            all_faces_opaque = Some(true);
            s.doc.identification_faces(body).into_iter().filter_map(|(f, [r, g, b])| Some((u32::try_from(f).ok()?, Rgb(r, g, b), None))).collect()
        } else {
            let mut out = Vec::new();
            let mut opaque = true;
            for (f, l) in s.doc.face_colors(body) {
                opaque &= l.opacity >= 0.999;
                // A face with a look of its own takes that look's finish; a see-through one is
                // drawn as glass, without one.
                let surface = l.opaque_surface().map_err(|e| EngineError::Other(e.to_string()))?;
                let surface = if l.opacity * f64::from(shown) >= f64::from(solidcraft_viewport::SEE_THROUGH) { surface } else { None };
                out.push((f as u32, Rgb(l.color[0], l.color[1], l.color[2]), surface));
                face_opacity.push((f as u32, l.opacity as f32));
            }
            all_faces_opaque = Some(opaque);
            out
        };
        // A see-through appearance is drawn see-through, as the viewport draws it; a selected
        // body is drawn solid but for its display opacity, so the selection colour reads.
        let opacity = if selected { 1.0 } else { s.doc.model_body_opacity(body) as f32 };
        // The body's finish (metallic, roughness, IOR), if its appearance has one: the picture
        // shades the body with it, as the modelling viewport does. A body drawn in another
        // colour (a selection, a coloured component) or drawn see-through has none.
        let finish = if selected || s.surface_types || s.colored_components.is_some() {
            None
        } else {
            let look = s.doc.model_body_look(body).map(|l| l.opaque_surface()).transpose().map_err(|e| EngineError::Other(e.to_string()))?;
            if opacity * shown >= solidcraft_viewport::SEE_THROUGH { look.flatten() } else { None }
        };
        let cut_solid = !section.is_empty() && body.is_closed() && opacity * shown >= solidcraft_viewport::SEE_THROUGH;
        let thickness = matches!(s.analysis, Some(crate::SurfaceAnalysis::Thickness { .. }))
            .then(|| s.thickness_map(body))
            .flatten()
            .filter(|m| m.skipped.is_none() && std::ptr::eq(m.source_mesh.as_ptr(), Arc::as_ptr(&mesh)));
        let (drawn_mesh, values) = match thickness {
            Some(m) => (Arc::clone(&m.mesh), Some(m.values.clone())),
            None => (Arc::clone(shown_mesh), None),
        };
        let turns = brushed_turns(&body.body, finish.as_ref(), &face_colors);
        sc.meshes.push(SceneMesh {
            mesh: drawn_mesh,
            color,
            face_colors,
            face_opacity,
            finish,
            turns,
            cones: face_cones(&body.body),
            opacity,
            shown,
            closed: body.is_closed(),
            hatch: Default::default(),
            values,
            motion_slot,
        });
        let at = sc.meshes.len() - 1;
        if let Some(markings) = thread_markings.as_mut().filter(|m| m.marks(&body.name))
            && shown >= solidcraft_viewport::SEE_THROUGH
            && s.doc.model_body_opacity(body) >= 0.999
            && all_faces_opaque.unwrap_or_else(|| s.doc.face_colors(body).iter().all(|(_, l)| l.opacity >= 0.999))
        {
            for (a, b) in markings.segments(body, &mesh) {
                sc.lines.push(SceneLine { points: vec![a, b], color: p.edge, alpha: 1.0, width: 0.85, on_top: false, motion_slot, sides: None });
            }
        }
        // Drawn solid, the body hides the edges behind it, which the pictures leave out.
        let solid = body.is_closed() && opacity * shown >= solidcraft_viewport::SEE_THROUGH && (selected || all_faces_opaque != Some(false));
        let sides = if solid { cad_geom::edge_sides::edge_sides(shown_mesh) } else { Vec::new() };
        for (i, e) in shown_mesh.edges.iter().enumerate() {
            if !shown_mesh.shaded_edge_visible(i) {
                continue;
            }
            sc.lines.push(SceneLine {
                points: e.clone(),
                color: p.edge,
                alpha: shown,
                width: 1.2,
                on_top: false,
                motion_slot,
                sides: sides.get(i).copied().flatten(),
            });
        }
        // The outline of the body where each section plane cuts what the section keeps, and
        // where two planes' cuts meet.
        let mut segments = Vec::new();
        for (i, c) in section.iter().enumerate() {
            let cut = section_segments(&mesh, c.origin, c.normal);
            let creases = if section.len() > 1 { section_creases(&cut, &section, i, section_nudge(&mesh)) } else { Vec::new() };
            for (a, b) in cut.into_iter().filter_map(|(a, b)| outline_part(a, b, &section, i)).chain(creases) {
                sc.lines.push(SceneLine { points: vec![a, b], color: p.edge, alpha: shown, width: 1.6, on_top: false, motion_slot: 0, sides: None });
                segments.push((a, b));
            }
        }
        if cut_solid && !segments.is_empty() {
            cuts.push((at, solidcraft_viewport::hatch::seed(&body.name), segments));
        }
    }
    // Parts are told apart on the first plane: a cut by another plane is seen along it there.
    if let Some(n) = section.first().map(|c| c.normal) {
        let parts: Vec<solidcraft_viewport::hatch::CutPart> =
            cuts.iter().map(|(_, seed, segments)| solidcraft_viewport::hatch::CutPart { seed: *seed, segments }).collect();
        for ((at, _, _), hatch) in cuts.iter().zip(solidcraft_viewport::hatch::hatches(&parts, n)) {
            if let Some(m) = sc.meshes.get_mut(*at) {
                m.hatch = hatch;
            }
        }
    }
    if preview.is_some() {
        return Ok(sc);
    }
    // Isocurve Analysis: the isoparametric curves of each face it shows, on the faces.
    for line in s.isocurve_lines(solidcraft_doc::display_quality::current()).iter().flat_map(|lines| lines.iter()) {
        tracked_ok = false;
        sc.lines.push(SceneLine {
            points: line.points.clone(),
            color: p.isocurve,
            alpha: 1.0,
            width: 1.4,
            on_top: false,
            motion_slot: 0,
            sides: None,
        });
    }
    for ss in &st.sketches {
        let active = s.active_sketch == Some(ss.feature);
        if !sketch_shown(s, ss.feature) {
            continue;
        }
        if tracked_ok && s.doc.feature(ss.feature).is_some_and(|f| f.component != 0) {
            tracked_ok = false;
        }
        let own = s.doc.sketch_color(ss.feature);
        let text_colors = sketch_text_colors(&s.doc, ss.feature, &ss.sketch);
        for (pts, col, cons) in sketch_lines_in(&ss.sketch, &ss.plane, active, &ss.report.curve_determined, own, &text_colors, &mut sampler, p) {
            sc.lines.push(SceneLine {
                points: pts,
                color: col,
                alpha: 1.0,
                width: if cons { 1.0 } else { 1.6 },
                on_top: active,
                motion_slot: 0,
                sides: None,
            });
        }
        for wire in &ss.sketch.wires {
            if let Some(diameter) = wire.ink_diameter {
                let color = wire.ink_color.map_or(p.sketch, |[r, g, b]| Rgb(r, g, b));
                sc.lines.push(SceneLine {
                    points: wire.pts.clone(),
                    color,
                    alpha: 1.0,
                    width: (diameter * 8.0).clamp(0.5, 1024.0),
                    on_top: false,
                    motion_slot: 0,
                    sides: None,
                });
            }
        }
    }
    for (_, points) in s.shown_routes() {
        sc.lines.push(SceneLine { points, color: p.sketch_centerline, alpha: 1.0, width: 1.6, on_top: true, motion_slot: 0, sides: None });
    }
    if let Some(out) = tracked_out {
        *out = tracked_ok.then_some(tracked);
    }
    Ok(sc)
}

/// Where the plane through `o` with normal `n` cuts a mesh: one segment per crossed triangle,
/// nudged a hair to the kept side (so the clip leaves them drawn), and running so that
/// `(b - a) × n` points into the body. A vertex on the plane counts as kept, so a plane lying on
/// a face the body is behind cuts nothing.
pub fn section_segments(m: &solidcraft_geom::Mesh, o: Vec3, n: Vec3) -> Vec<(Vec3, Vec3)> {
    let (eps, tol) = (section_nudge(m), section_tol(m));
    let mut out = Vec::new();
    for t in &m.triangles {
        cut_triangle(m, t, o, n, eps, tol, &mut out);
    }
    out
}

/// The middle of what `plane` cuts, on the plane: of the box, in the plane's axes, around the
/// outlines of its cut through every body on show, whatever other planes hide. Where Look At
/// centres the view on a section; none when the plane cuts no body.
pub fn section_middle(s: &Session, plane: &SectionPlane) -> Option<Vec3> {
    let on = Plane::from_normal(plane.origin, plane.normal)?;
    let state = s.world_state().ok()?;
    let mut cut: Vec<[f64; 3]> = Vec::new();
    for (_, body) in visible_body_meshes(s, &state) {
        let lines = section_segments(&body.mesh(), plane.origin, plane.normal);
        cut.extend(lines.into_iter().flat_map(|(a, b)| [on.to_local(a), on.to_local(b)]).map(|p| [p.x, p.y, 0.0]));
    }
    let [x, y, _] = solidcraft_kernel::points::point_bounds_center(cut)?;
    Some(on.to_world(Vec2::new(x, y))).filter(|p| p.is_finite())
}

/// The part of a cut outline segment `a`–`b` of plane `own` (from [`section_segments`]) that
/// bounds what the section keeps: where every other plane keeps it too (the section hides what
/// lies on the positive side of any of its planes). On another plane, the side of the cut face
/// the body is on decides.
pub fn outline_part(a: Vec3, b: Vec3, planes: &[SectionPlane], own: usize) -> Option<(Vec3, Vec3)> {
    let c = planes.get(own)?;
    let onto = |p: Vec3| p - c.normal * c.normal.dot(p - c.origin);
    let inward = (b - a).cross(c.normal).normalized().unwrap_or(Vec3::ZERO) * (1e-6 * (1.0 + a.len().max(b.len())));
    let (pa, pb) = (onto(a) + inward, onto(b) + inward);
    let (mut lo, mut hi) = (0.0f64, 1.0f64);
    for (_, c) in planes.iter().enumerate().filter(|(i, _)| *i != own) {
        let (da, db) = (c.normal.dot(pa - c.origin), c.normal.dot(pb - c.origin));
        match (da > 0.0, db > 0.0) {
            (false, false) => {}
            (true, true) => return None,
            (true, false) => lo = lo.max(da / (da - db)),
            (false, true) => hi = hi.min(da / (da - db)),
        }
    }
    (lo < hi).then(|| (a + (b - a) * lo, a + (b - a) * hi))
}

/// Where plane `own`'s cut face meets a later plane's inside the body: on the line the two
/// planes cross on, where `segments` (plane `own`'s cut of a mesh, from [`section_segments`] or
/// [`SectionIndex::segments`]) enclose material on both sides of the later plane (one that only
/// touches the material cuts no face there) and every other plane keeps it. Nudged `eps` to the
/// kept side of both, as the cut outline is ([`section_nudge`]).
pub fn section_creases(segments: &[(Vec3, Vec3)], planes: &[SectionPlane], own: usize, eps: f64) -> Vec<(Vec3, Vec3)> {
    let Some(c) = planes.get(own) else { return Vec::new() };
    let mut out = Vec::new();
    for (j, d) in planes.iter().enumerate().skip(own + 1) {
        let Some(dir) = c.normal.cross(d.normal).normalized() else { continue };
        let k = c.normal.dot(d.normal);
        let det = 1.0 - k * k;
        if det < 1e-12 {
            continue;
        }
        let (h1, h2) = (c.normal.dot(c.origin), d.normal.dot(d.origin));
        let base = c.normal * ((h1 - h2 * k) / det) + d.normal * ((h2 - h1 * k) / det);
        let through = |off: f64| material_along(segments, c.normal, d, off, base, dir);
        for (mut lo, mut hi) in overlap(&through(2.0 * eps), &through(-2.0 * eps)) {
            for (_, e) in planes.iter().enumerate().filter(|(i, _)| *i != own && *i != j) {
                let (f, slope) = (e.normal.dot(base - e.origin), e.normal.dot(dir));
                if slope.abs() < 1e-12 {
                    if f > 0.0 {
                        hi = lo;
                    }
                } else if slope > 0.0 {
                    hi = hi.min(-f / slope);
                } else {
                    lo = lo.max(-f / slope);
                }
            }
            if lo < hi {
                let nudge = (c.normal + d.normal) * eps;
                out.push((base + dir * lo - nudge, base + dir * hi - nudge));
            }
        }
    }
    out
}

/// The stretches `t` of the line `base + dir * t` (on plane `d` moved `off` along its normal)
/// that the cut loops `segments` of the plane with `normal` enclose, in order.
fn material_along(segments: &[(Vec3, Vec3)], normal: Vec3, d: &SectionPlane, off: f64, base: Vec3, dir: Vec3) -> Vec<(f64, f64)> {
    // Where the loops cross the line: +1 going into the material.
    let mut crossings: Vec<(f64, i32)> = segments
        .iter()
        .filter_map(|&(a, b)| {
            let (da, db) = (d.normal.dot(a - d.origin) - off, d.normal.dot(b - d.origin) - off);
            if (da < 0.0) == (db < 0.0) {
                return None;
            }
            let at = a + (b - a) * (da / (da - db));
            let into = (b - a).cross(normal).dot(dir) > 0.0;
            Some((dir.dot(at - base), if into { 1 } else { -1 }))
        })
        .collect();
    crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut inside, mut start, mut out) = (0, 0.0, Vec::new());
    for (t, step) in crossings {
        let was = inside;
        inside += step;
        if was <= 0 && inside > 0 {
            start = t;
        } else if was > 0 && inside <= 0 {
            out.push((start, t));
        }
    }
    out
}

/// Where two lists of ordered, separate stretches overlap.
fn overlap(a: &[(f64, f64)], b: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let (mut i, mut j, mut out) = (0, 0, Vec::new());
    while let (Some(&(a0, a1)), Some(&(b0, b1))) = (a.get(i), b.get(j)) {
        let (lo, hi) = (a0.max(b0), a1.min(b1));
        if lo < hi {
            out.push((lo, hi));
        }
        if a1 < b1 {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

/// How far [`section_segments`] nudges the cut of `m` to the kept side.
pub fn section_nudge(m: &solidcraft_geom::Mesh) -> f64 {
    1e-4 * (1.0 + m.bounds().diagonal())
}

/// How far beyond the plane a vertex must lie for [`section_segments`] to count it hidden.
fn section_tol(m: &solidcraft_geom::Mesh) -> f64 {
    1e-9 * (1.0 + m.bounds().diagonal())
}

/// The segment where the plane through `o` with normal `n` crosses triangle `t`, if it does.
fn cut_triangle(m: &solidcraft_geom::Mesh, t: &[u32; 3], o: Vec3, n: Vec3, eps: f64, tol: f64, out: &mut Vec<(Vec3, Vec3)>) {
    let Some(p) = m.tri(t) else { return };
    let d = p.map(|q| n.dot(q - o) - tol);
    let mut pts = Vec::with_capacity(2);
    for (i, j) in [(0, 1), (1, 2), (2, 0)] {
        if (d[i] < 0.0) != (d[j] < 0.0) {
            let s = d[i] / (d[i] - d[j]);
            pts.push(p[i] + (p[j] - p[i]) * s - n * eps);
        }
    }
    if let [a, b] = pts[..] {
        let outward = (p[1] - p[0]).cross(p[2] - p[0]);
        out.push(if (b - a).cross(n).dot(outward) > 0.0 { (b, a) } else { (a, b) });
    }
}

/// A mesh's triangles sorted into the cells of a grid by where their boxes sit, each cell
/// keeping the box around its triangles, so a cut with any plane looks only at the triangles of
/// the cells the plane crosses: an imported part can have millions of triangles, and dragging a
/// Section Analysis moves the cut and, when tilted, turns its normal every frame (#10373). The
/// same segments, in the same order, as [`section_segments`].
pub struct SectionIndex {
    /// Per cell holding triangles, the centre and half size of the box around them, and where
    /// they are in `tris` (in mesh order).
    cells: Vec<(Vec3, Vec3, u32, u32)>,
    tris: Vec<u32>,
    /// Triangles with a corner that is not finite: cut on every plane, as `section_segments`
    /// does.
    always: Vec<u32>,
    /// The largest coordinate of the mesh, for the cell test's rounding margin.
    reach: f64,
    eps: f64,
    tol: f64,
}

/// How many mean triangle widths a [`SectionIndex`] cell is wide, and most cells of its grid.
const SECTION_CELL_WIDTHS: f64 = 4.0;
const SECTION_GRID: usize = 1 << 22;

impl SectionIndex {
    pub fn new(m: &solidcraft_geom::Mesh) -> SectionIndex {
        let finite_tri = |t: &[u32; 3]| m.tri(t).filter(|p| p.iter().all(|q| q.is_finite()));
        let mut always = Vec::new();
        let mut centres = Aabb3::EMPTY;
        let (mut widths, mut count) = (0.0, 0usize);
        for (i, t) in m.triangles.iter().enumerate() {
            match finite_tri(t) {
                Some([a, b, c]) => {
                    let (lo, hi) = (a.min(b).min(c), a.max(b).max(c));
                    centres.add((lo + hi) * 0.5);
                    widths += (hi - lo).len();
                    count += 1;
                }
                None if m.tri(t).is_some() => always.extend(u32::try_from(i)),
                None => {}
            }
        }
        // Cells as wide as a few triangles, on the axes the part spans: a part's triangles lie
        // on its surface, so cells sized from the part's volume would hold far more.
        let size = if centres.is_empty() { Vec3::ZERO } else { centres.size() };
        let ext = [size.x, size.y, size.z];
        let dims_for = |side: f64| ext.map(|e| if e > 0.0 && side > 0.0 { (e / side).ceil().clamp(1.0, SECTION_GRID as f64) as usize } else { 1 });
        let cells_of = |d: [usize; 3]| d.iter().fold(1usize, |p, k| p.saturating_mul(*k));
        let mut side = widths / count.max(1) as f64 * SECTION_CELL_WIDTHS;
        while cells_of(dims_for(side)) > SECTION_GRID && side.is_finite() {
            side *= 1.25;
        }
        let dims = dims_for(side);
        let cells = cells_of(dims).min(SECTION_GRID);
        let at = |v: f64, lo: f64, e: f64, d: usize| {
            let k = if e > 0.0 { ((v - lo) / e * d as f64).floor() } else { 0.0 };
            if k.is_finite() { (k.max(0.0) as usize).min(d.saturating_sub(1)) } else { 0 }
        };
        let of: Vec<Option<usize>> = m
            .triangles
            .iter()
            .map(|t| {
                let [a, b, c] = finite_tri(t)?;
                let p = (a.min(b).min(c) + a.max(b).max(c)) * 0.5;
                let [x, y, z] =
                    [at(p.x, centres.min.x, ext[0], dims[0]), at(p.y, centres.min.y, ext[1], dims[1]), at(p.z, centres.min.z, ext[2], dims[2])];
                Some(((z * dims[1] + y) * dims[0] + x).min(cells.saturating_sub(1)))
            })
            .collect();
        // Counted per cell, then each cell's first slot (the last entry: the total).
        let mut starts = vec![0u32; cells + 1];
        for c in of.iter().flatten() {
            if let Some(s) = starts.get_mut(*c) {
                *s += 1;
            }
        }
        let mut total = 0u32;
        for s in &mut starts {
            (*s, total) = (total, total.saturating_add(*s));
        }
        let mut fill = starts.clone();
        let mut tris = vec![0u32; total as usize];
        for (i, c) in of.iter().enumerate() {
            let (Some(c), Ok(i)) = (c, u32::try_from(i)) else { continue };
            if let Some(at) = fill.get_mut(*c) {
                if let Some(slot) = tris.get_mut(*at as usize) {
                    *slot = i;
                }
                *at += 1;
            }
        }
        let mut reach: f64 = 0.0;
        let cells = starts
            .windows(2)
            .filter_map(|w| match *w {
                [a, e] if e > a => {
                    let mut b = Aabb3::EMPTY;
                    for i in tris.get(a as usize..e as usize).unwrap_or(&[]) {
                        for p in m.triangles.get(*i as usize).and_then(|t| m.tri(t)).into_iter().flatten() {
                            b.add(p);
                        }
                    }
                    reach = reach.max(b.min.x.abs().max(b.min.y.abs()).max(b.min.z.abs()).max(b.max.x.abs()).max(b.max.y.abs()).max(b.max.z.abs()));
                    Some((b.center(), b.size() * 0.5, a, e))
                }
                _ => None,
            })
            .collect();
        SectionIndex { cells, tris, always, reach, eps: section_nudge(m), tol: section_tol(m) }
    }

    /// How far its segments are nudged to the kept side ([`section_nudge`]).
    pub fn nudge(&self) -> f64 {
        self.eps
    }

    /// [`section_segments`] of `m` (the mesh this index was made from) at the plane through
    /// `o` with normal `n`; nothing for a plane that is not finite.
    pub fn segments(&self, m: &solidcraft_geom::Mesh, o: Vec3, n: Vec3) -> Vec<(Vec3, Vec3)> {
        if !(o.is_finite() && n.is_finite()) {
            return Vec::new();
        }
        let an = Vec3::new(n.x.abs(), n.y.abs(), n.z.abs());
        // Rounding in `cut_triangle`'s heights is far below this margin, so a cell left out
        // holds no triangle it would cut.
        let margin = 1e-9 * (an.x + an.y + an.z) * (self.reach + o.x.abs().max(o.y.abs()).max(o.z.abs()) + 1.0);
        let at = n.dot(o) + self.tol;
        // The cut triangles' segments, by triangle, then in mesh order.
        let mut found: Vec<(u32, (Vec3, Vec3))> = Vec::new();
        let mut out = Vec::with_capacity(1);
        let mut cut = |i: u32| {
            if let Some(t) = m.triangles.get(i as usize) {
                cut_triangle(m, t, o, n, self.eps, self.tol, &mut out);
                found.extend(out.pop().map(|seg| (i, seg)));
            }
        };
        self.always.iter().for_each(|i| cut(*i));
        for (centre, half, first, end) in &self.cells {
            if (n.dot(*centre) - at).abs() <= an.dot(*half) + margin {
                self.tris.get(*first as usize..*end as usize).unwrap_or(&[]).iter().for_each(|i| cut(*i));
            }
        }
        found.sort_unstable_by_key(|(i, _)| *i);
        found.into_iter().map(|(_, seg)| seg).collect()
    }
}

/// Is a sketch drawn? The sketch being edited always is; otherwise not in a hidden component,
/// Sketches folder or group (even one shown on its own), and not when hidden with its own eye.
/// The sketch immediately before a rollback marker is shown even when a feature uses it, so a
/// step on the History bar shows what it adds (#5202); other sketches used by a feature are
/// shown only when shown on their own. The user's own hide wins over the marker (#12125): the
/// browser shows the eye off, and hiding the sketch again must take it away.
pub fn sketch_shown(s: &Session, id: u64) -> bool {
    sketch_shown_in(s, id, None)
}

/// Is a component sketch drawn at another placement of its component ([`solidcraft_doc::SketchCopy`])?
/// As [`sketch_shown`] says for the placement it is drawn at, with that placement's own eye and
/// Sketches folder in place of those of the drawn one.
pub fn sketch_shown_at(s: &Session, id: u64, path: &[u64]) -> bool {
    sketch_shown_in(s, id, Some(path))
}

/// Is this sketch open for editing?
fn sketch_open(s: &Session, id: u64) -> bool {
    s.active_sketch == Some(id) || s.feature_edit_sketch == Some(id)
}

/// Is this sketch open and drawn at the placement `path` whatever is hidden? The open sketch is
/// drawn where it is edited; its copies at other placements follow their own folders.
pub fn open_sketch_drawn_at(s: &Session, id: u64, path: &[u64]) -> bool {
    sketch_open(s, id) && s.feature_path(s.doc.feature(id).map_or(0, |f| f.component)) == path
}

fn sketch_shown_in(s: &Session, id: u64, path: Option<&[u64]>) -> bool {
    let open = sketch_open(s, id);
    // Asked first: it is known for the whole design, and settles nearly every sketch of a finished
    // one. Finding a sketch's placement searches the features, and the view asks in every frame.
    if !open && !sketch_drawn_unless_hidden(s, id) {
        return false;
    }
    let placement_hidden = match path {
        None => !s.feature_placement_visible(id) || s.feature_folder_hidden(id, "sketches"),
        Some(path) => !s.occurrence_visible(path) || s.feature_folder_hidden_at(id, path, "sketches"),
    };
    if open {
        // The open sketch is drawn where it is edited, its copies where their parts are shown.
        return path.is_none() || !placement_hidden;
    }
    !placement_hidden && !s.sketch_hidden(id, path)
}

/// Is a sketch drawn where nothing hides it: shown on its own, used by no feature, or just before
/// the history marker?
pub(crate) fn sketch_drawn_unless_hidden(s: &Session, id: u64) -> bool {
    if s.doc
        .marker
        .and_then(|position| position.checked_sub(1))
        .and_then(|index| s.doc.features.get(index))
        .is_some_and(|f| f.id == id && matches!(f.kind, solidcraft_doc::FeatureKind::Sketch { .. }))
    {
        return true;
    }
    s.visibility.shown_sketches.contains(&id) || !sketch_consumed(s, id)
}

/// Is a sketch used by a later feature? A sheet metal base or contour flange, or a perforation's
/// outline, uses its sketch as an Extrude does: shown, its lines lie on the sheet's edges and
/// faces and take the clicks meant for them (#6804). So does a Hole at sketch points: shown, its
/// points are drawn in the holes (#9082). A Single hole snapped to one point (#2110) does not: it
/// was placed on a face, not built from the sketch, and hiding the sketch would take its other
/// points from the next Single hole's snap.
pub fn sketch_consumed(s: &Session, id: u64) -> bool {
    if let Ok(mut cache) = s.consumed_sketches_cache.lock() {
        if cache.as_ref().is_none_or(|c| !std::ptr::eq(c.doc.as_ptr(), Arc::as_ptr(&s.doc))) {
            *cache = Some(ConsumedSketches { doc: Arc::downgrade(&s.doc), ids: consumed_sketches(&s.doc).collect() });
        }
        return cache.as_ref().is_some_and(|c| c.ids.contains(&id));
    }
    // The lock is poisoned: answer from the features themselves.
    consumed_sketches(&s.doc).any(|sketch| sketch == id)
}

/// The sketches [`sketch_consumed`] answers for, read from one design. The design is held
/// weakly: its allocation is not handed to another design while the set lives, and an edit in
/// place (`Arc::make_mut`) moves it to an allocation of its own, so a set is never asked about
/// a design it was not read from.
pub(crate) struct ConsumedSketches {
    doc: std::sync::Weak<solidcraft_doc::Document>,
    ids: std::collections::HashSet<u64>,
}

/// The sketches the features of a design use (see [`sketch_consumed`]), once per use.
fn consumed_sketches(doc: &solidcraft_doc::Document) -> impl Iterator<Item = u64> + '_ {
    use solidcraft_doc::{FeatureKind, SketchPoints};
    sketch_work::add(doc.features.len() as u64);
    doc.features.iter().flat_map(|f| {
        let mut ids: Vec<u64> = Vec::new();
        let mut push_id = |id: u64| {
            if id != 0 {
                ids.push(id);
            }
        };
        match &f.kind {
            FeatureKind::Extrude { sketch, .. }
            | FeatureKind::Revolve { sketch, .. }
            | FeatureKind::CellGrid { sketch, .. }
            | FeatureKind::LivingHinge { sketch, .. }
            | FeatureKind::SheetBase { sketch, .. }
            | FeatureKind::SheetContour { sketch, .. }
            | FeatureKind::SheetTab { sketch, .. }
            | FeatureKind::SheetBead { sketch, .. }
            | FeatureKind::Hole { points: Some(SketchPoints { sketch, single: false, .. }), .. }
            | FeatureKind::SheetPerforate { sketch: Some(sketch), .. }
            | FeatureKind::SheetFlange { profile: Some(sketch), .. }
            | FeatureKind::SolidSweep { path_sketch: Some(sketch), .. } => push_id(sketch.0),
            FeatureKind::Loft { sections, rails, centerline, .. } => {
                for sec in sections {
                    push_id(sec.sketch.0);
                }
                for rail in rails {
                    for sk in rail.sketches() {
                        push_id(sk.0);
                    }
                }
                if let Some(cl) = centerline {
                    for sk in cl.sketches() {
                        push_id(sk.0);
                    }
                }
            }
            FeatureKind::SurfaceLoft { sections, rails, centerline, .. } => {
                for sec in sections {
                    push_id(sec.sketch.0);
                }
                for rail in rails {
                    for sk in rail.sketches() {
                        push_id(sk.0);
                    }
                }
                if let Some(cl) = centerline {
                    for sk in cl.sketches() {
                        push_id(sk.0);
                    }
                }
            }
            FeatureKind::Sweep { sketch, path_sketch, path, rails, .. } => {
                push_id(sketch.0);
                push_id(path_sketch.0);
                for entry in path {
                    push_id(entry.split(*path_sketch).0.0);
                }
                for rail in rails {
                    for sk in rail.sketches() {
                        push_id(sk.0);
                    }
                }
            }
            FeatureKind::SurfaceSweep { sketch, path_sketch, rails, .. } => {
                push_id(sketch.0);
                push_id(path_sketch.0);
                for rail in rails {
                    for sk in rail.sketches() {
                        push_id(sk.0);
                    }
                }
            }
            _ => {}
        }
        ids
    })
}

/// How many features [`sketch_consumed`] walked, for the tests that hold it to one walk per
/// design rather than one per question.
pub(crate) mod sketch_work {
    #[cfg(test)]
    thread_local! {
        static WALKED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    }

    /// The features the answers of this thread walked since the last call.
    #[cfg(test)]
    pub(crate) fn take() -> u64 {
        WALKED.with(|walked| walked.replace(0))
    }

    pub(crate) fn add(walked: u64) {
        #[cfg(test)]
        WALKED.with(|count| count.set(count.get() + walked));
        #[cfg(not(test))]
        let _ = walked;
    }
}

/// The camera the design's own Home view goes to, when it keeps one (`view.set_home`, #19972).
/// Without one, Home frames the model from the iso view ([`home_camera`]).
pub fn home_view(s: &Session) -> Option<Camera> {
    // The Home as it was set, turned into the design's frame: every caller animates or sets to it.
    s.doc.home_view.as_ref().map(|v| crate::cmd::browser::camera_of(v).in_frame(s.doc.view_frame))
}

/// Camera framing the model (iso view).
pub fn home_camera(s: &Session) -> Result<Camera> {
    let mut c = Camera { frame: s.doc.view_frame, ..Camera::default() };
    let b = bounds(s)?;
    if !b.is_empty() {
        c.fit(&solidcraft_render::view_bounds(&b));
    } else {
        c.distance = 150.0;
    }
    Ok(c)
}

/// Construction planes of the timeline, as evaluated: (feature id, name, plane).
pub fn construction_planes(s: &Session) -> Vec<(u64, String, Plane)> {
    constructs(s)
        .into_iter()
        .filter_map(|(id, name, g)| match g {
            solidcraft_doc::construct::ConstructGeom::Plane(p) => Some((id, name, p)),
            _ => None,
        })
        .collect()
}

/// The planar body face each construction plane was made from, as it is now: (plane name, body
/// name, the face's indices on that body), for a plane of the design (not a component's) whose
/// definition reaches an attached face: an Offset Plane on a face, and planes offset, turned,
/// flipped or moved through a point from it. The viewport draws such a plane over its face, which
/// its origin, the plane's point nearest the world origin, can be far from (#4345). A plane on a
/// face found again only by its picked point or name, or whose face is gone, has none.
pub fn construction_plane_faces(s: &Session) -> Vec<(String, String, Vec<usize>)> {
    let st = s.model.state();
    s.doc
        .features
        .iter()
        .filter(|f| !f.suppressed && f.component == 0)
        .filter_map(|f| {
            let solidcraft_doc::FeatureKind::ConstructionPlane { plane } = &f.kind else { return None };
            let anchor = plane_face_anchor(&s.doc, plane, 0).filter(|a| a.path.is_empty())?;
            let body = st.body(&anchor.target.body)?;
            let (faces, _) = s.doc.anchored_face_indices(&st, body, &anchor.target).ok()?;
            (!faces.is_empty()).then(|| (f.name.clone(), anchor.target.body.clone(), faces))
        })
        .collect()
}

/// The face anchor a plane's definition reaches: its own, its base's (offset, turned, flipped,
/// moved through a point) or, through a construction plane it is built on, that plane's.
fn plane_face_anchor<'a>(
    doc: &'a solidcraft_doc::Document,
    plane: &'a solidcraft_doc::PlaneRef,
    depth: usize,
) -> Option<&'a solidcraft_doc::FaceAnchor> {
    use solidcraft_doc::PlaneRef;
    match plane {
        PlaneRef::Face { anchor, .. } => anchor.as_deref(),
        PlaneRef::Offset { base, .. }
        | PlaneRef::Attached { base, .. }
        | PlaneRef::ThroughPoint { base, .. }
        | PlaneRef::AtAngle { base, .. }
        | PlaneRef::Flipped { base, .. } => plane_face_anchor(doc, base, depth + 1),
        PlaneRef::Construction { feature, .. } if depth < 32 => match &doc.feature(feature.0)?.kind {
            solidcraft_doc::FeatureKind::ConstructionPlane { plane } => plane_face_anchor(doc, plane, depth + 1),
            _ => None,
        },
        _ => None,
    }
}

/// Parse a typed axis reference for the primitive Coil marker as the command reads it.
/// Numeric directions leave the marker at the Coil base.
pub fn coil_axis_reference(s: &Session, axis: &serde_json::Value) -> Option<solidcraft_doc::AxisRef> {
    if crate::cmd::axis_dir_form(axis).is_ok() {
        return None;
    }
    if let Some(geo) = crate::cmd::coil_placed_edge(s, Some(axis), "solid.coil").ok()? {
        return Some(solidcraft_doc::AxisRef::Model { geo });
    }
    crate::cmd::axis_param(s, 0, &serde_json::json!({ "axis": axis }), "solid.coil").ok()
}

/// Construction axes, as evaluated: (feature id, name, origin, unit direction).
pub fn construction_axes(s: &Session) -> Vec<(u64, String, Vec3, Vec3)> {
    constructs(s)
        .into_iter()
        .filter_map(|(id, name, g)| match g {
            solidcraft_doc::construct::ConstructGeom::Axis { origin, dir } => Some((id, name, origin, dir)),
            _ => None,
        })
        .collect()
}

/// Construction points, as evaluated: (feature id, name, position).
pub fn construction_points(s: &Session) -> Vec<(u64, String, Vec3)> {
    constructs(s)
        .into_iter()
        .filter_map(|(id, name, g)| match g {
            solidcraft_doc::construct::ConstructGeom::Point(p) => Some((id, name, p)),
            _ => None,
        })
        .collect()
}

/// Construction geometry of unsuppressed features, shown where its component is placed.
fn constructs(s: &Session) -> Vec<(u64, String, solidcraft_doc::construct::ConstructGeom)> {
    use solidcraft_doc::construct::ConstructGeom;
    let st = s.model.state();
    // Each component's frame once: finding it reads the whole design.
    let mut frames = std::collections::HashMap::new();
    st.construct
        .iter()
        .filter_map(|c| {
            let f = s.doc.feature(c.feature).filter(|f| !f.suppressed)?;
            // With a joint drag's shown frame, so it follows its part while that is dragged.
            let m = *frames.entry(f.component).or_insert_with(|| s.shown_component_transform(f.component));
            if solidcraft_doc::is_identity(&m) {
                return Some((c.feature, c.name.clone(), c.geom.clone()));
            }
            let (pt, v) = (|p: Vec3| solidcraft_doc::apply_point(&m, p), |d: Vec3| solidcraft_doc::apply_vector(&m, d));
            let g = match &c.geom {
                ConstructGeom::Plane(p) => ConstructGeom::Plane(Plane::new(pt(p.origin), v(p.x), v(p.y)).unwrap_or(*p)),
                ConstructGeom::Axis { origin, dir } => ConstructGeom::Axis { origin: pt(*origin), dir: v(*dir) },
                ConstructGeom::Point(p) => ConstructGeom::Point(pt(*p)),
            };
            Some((c.feature, c.name.clone(), g))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Headless pictures show appearances as the viewport does: a body's colour and faces with
    /// looks of their own (the picture itself: `solidcraft-gpu`'s capture tests).
    #[test]
    fn snapshot_scene_carries_appearances() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        s.execute("solid.cylinder", &json!({"diameter": 14, "height": 30, "base": [50, 15, 0], "operation": "new"})).unwrap();
        s.execute("appearance.assign", &json!({"bodies": ["Body2"], "color": [220, 60, 40]})).unwrap();
        s.execute("appearance.assign", &json!({"faces": [[20, 15, 20]], "body": "Body1", "color": [40, 170, 80]})).unwrap();
        let cam = home_camera(&s).unwrap();
        let sc = scene(&s, &cam).unwrap();
        assert!(sc.meshes.iter().any(|m| m.color == Rgb(220, 60, 40)));
        assert!(sc.meshes.iter().any(|m| m.face_colors.iter().any(|(_, c, _)| *c == Rgb(40, 170, 80))));
    }

    #[test]
    fn a_saved_route_does_not_freeze_in_a_reused_animation_scene() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let cam = home_camera(&s).unwrap();
        let capture = |s: &Session| scene_with_motion_slots(s, &cam, &[], &Palette::DEFAULT, Guides::default()).unwrap();
        assert!(capture(&s).1.is_some(), "the same assembly without a route can reuse its scene");
        s.execute("route.create", &json!({"anchors": [{"occurrence": [], "point": [0, 0, 24]}, {"occurrence": [], "point": [10, 0, 24]}]})).unwrap();
        let (scene, tracked) = capture(&s);
        assert!(tracked.is_none(), "a route may change shape, so it cannot be frozen in the animation's first scene");
        assert!(scene.lines.iter().any(|line| line.on_top && line.points == [Vec3::new(0.0, 0.0, 24.0), Vec3::new(10.0, 0.0, 24.0)]));
    }

    /// Home and Fit frame the healthy routes the view draws too: a route reaching past the
    /// bodies is inside the fitted view, and one whose anchor broke stays out, as it is
    /// not drawn.
    #[test]
    fn bounds_frame_the_healthy_routes_the_view_draws() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        s.execute("component.create", &json!({"name": "Guide"})).unwrap();
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5})).unwrap();
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        s.execute("route.create", &json!({"anchors": [{"occurrence": [], "point": [1000, 0, 24]}, {"occurrence": [], "point": [1010, 0, 24]}]}))
            .unwrap();
        s.execute(
            "route.create",
            &json!({"name": "Far", "anchors": [{"occurrence": "Guide:1", "point": [2000, 0, 3]}, {"occurrence": "Guide:1", "point": [2010, 0, 3]}]}),
        )
        .unwrap();
        let far = bounds(&s).unwrap();
        assert_eq!(far.max.x, 2010.0, "both healthy routes are framed: {far:?}");
        let guide = s.doc.occurrences.iter().find(|o| o.name == "Guide:1").unwrap().id;
        s.execute("selection.delete", &json!({"occurrences": [guide]})).unwrap();
        let broken = bounds(&s).unwrap();
        assert_eq!(broken.max.x, 1010.0, "the broken-anchor route is not drawn, so it does not stretch the frame: {broken:?}");
    }

    /// Render lights aim at the product and scale their controls by it, and Render draws no
    /// routes: the product's own bounds stay clear of the route lines Home and Fit frame.
    #[test]
    fn product_bounds_leave_the_route_lines_out() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        s.execute("route.create", &json!({"anchors": [{"occurrence": [], "point": [1000, 0, 24]}, {"occurrence": [], "point": [1010, 0, 24]}]}))
            .unwrap();
        let framed = bounds(&s).unwrap();
        let product = product_bounds(&s).unwrap();
        assert_eq!(framed.max.x, 1010.0, "Home and Fit frame the route: {framed:?}");
        assert_eq!(product.max.x, 40.0, "Render aims at the product alone: {product:?}");
    }

    /// A headless picture draws each body's own display mesh, the allocation the model holds:
    /// the renderer's mesh is the model's type, so nothing is copied or converted on the way.
    #[test]
    fn snapshot_scene_shares_the_bodies_meshes() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let sc = scene(&s, &home_camera(&s).unwrap()).unwrap();
        let state = s.model.state();
        let body = state.bodies.first().unwrap().mesh();
        assert!(sc.meshes.iter().any(|m| Arc::ptr_eq(&m.mesh, &body)));
    }

    #[test]
    fn snapshot_and_product_scenes_only_require_visible_meshes() {
        let mut s = Session::default();
        let cam = Camera::default();
        let empty = |s: &Session| {
            assert!(scene(s, &cam).unwrap().meshes.is_empty());
            assert!(crate::product_scene::extract(s).unwrap().meshes.is_empty());
        };
        empty(&s);
        s.execute("solid.box", &json!({"length": 4, "width": 3, "height": 2, "body_name": "Plate"})).unwrap();
        let body = s.model.state().bodies[0].clone();
        s.execute("browser.visibility", &json!({"items": ["Plate"], "visible": false})).unwrap();
        empty(&s);
        assert!(!body.reference_ready());
        s.execute("browser.visibility", &json!({"items": ["Plate"], "visible": true})).unwrap();
        let mesh = scene(&s, &cam).unwrap().meshes[0].mesh.clone();
        assert_eq!(mesh.triangles.len(), 12);
        assert!(Arc::ptr_eq(&mesh, &body.cached_mesh().unwrap()));
        assert!(Arc::ptr_eq(&mesh, &crate::product_scene::extract(&s).unwrap().meshes[0].mesh));
    }

    /// A picture shows a weld's bead as the view does: lines at its toes and across it, none along
    /// it between the strips its convex face is built of.
    #[test]
    fn a_convex_nozzle_bead_is_pictured_without_lines_along_its_face() {
        let mut s = Session::default();
        // a nozzle 40 across along X at Z 60, on a shell 200 across round Z
        for cylinder in [
            json!({"base": [0, 0, 0], "diameter": 200, "height": 120, "axis": [0, 0, 1], "operation": "new_body", "body_name": "Sh"}),
            json!({"base": [0, 0, -1], "diameter": 190, "height": 122, "axis": [0, 0, 1], "operation": "cut", "targets": ["Sh"]}),
            json!({"base": [50, 0, 60], "diameter": 40, "height": 80, "axis": [1, 0, 0], "operation": "cut", "targets": ["Sh"]}),
            json!({"base": [75, 0, 60], "diameter": 40, "height": 65, "axis": [1, 0, 0], "operation": "new_body", "body_name": "Noz"}),
            json!({"base": [74, 0, 60], "diameter": 32, "height": 67, "axis": [1, 0, 0], "operation": "cut", "targets": ["Noz"]}),
        ] {
            s.execute("solid.cylinder", &cylinder).unwrap();
        }
        let picks = json!({"line": [{"edge": [98.6531127, -16.3573639, 48.4918878], "body": "Sh", "index": 3}]});
        s.execute("weld.create", &json!({"weld_type": "fillet", "size": {"a": 3, "h": 1}, "face": "convex", "picks": picks})).unwrap();
        // Of a line in the bead's face, clear of both parts: whether it runs round the nozzle. The
        // first line beside a toe is 0.42 mm off its part, a toe and the root lie on theirs.
        let along = |line: &[Vec3]| {
            let (p, q) = (line[line.len() / 2 - 1], line[line.len() / 2]);
            let from_nozzle = Vec3::new(0.0, q.y, q.z - 60.0);
            if from_nozzle.len() < 20.1 || Vec3::new(q.x, q.y, 0.0).len() < 100.1 {
                return None;
            }
            Some(Vec3::X.cross(from_nozzle).normalized()?.dot((q - p).normalized()?).abs() > 0.5)
        };
        let drawn = s.drawn_world_state().unwrap();
        let bead = drawn.bodies.last().unwrap();
        assert!(s.weld_of_body(&bead.name).is_some(), "{} is no bead", bead.name);
        assert!(bead.mesh().edges.iter().any(|e| along(e) == Some(true)), "the bead has no strips: this test shows nothing");
        let bare = Guides { grid: false, axes: false, viewport_height_px: 0, ladder: GridLadder::DEFAULT };
        let lines = scene_with_guides(&s, &home_camera(&s).unwrap(), &[], bare).unwrap().lines;
        let pictured: Vec<bool> = lines.iter().filter_map(|l| along(&l.points)).collect();
        assert!(pictured.contains(&false), "the lines across the bead are drawn");
        assert_eq!(pictured.iter().filter(|along| **along).count(), 0, "lines along the bead's face");
    }

    /// A render can leave out the ground grid and the origin's axes (a box straddling Z 0 is cut
    /// through by the grid), each on its own; the body's own lines stay.
    #[test]
    fn guides_leave_the_grid_and_the_axes_out() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20, "corner": [10, -15, -10]})).unwrap();
        let cam = home_camera(&s).unwrap();
        let grid = [colors::GRID, colors::GRID_MAJOR];
        let axes = [colors::AXIS_X, colors::AXIS_Y, colors::AXIS_Z];
        let count = |sc: &Scene, colours: &[Rgb]| sc.grid.iter().chain(&sc.lines).filter(|l| colours.contains(&l.color)).count();
        let all = scene(&s, &cam).unwrap();
        let (grid_lines, edges) = (count(&all, &grid), count(&all, &[colors::EDGE]));
        assert!(grid_lines > 20 && edges >= 12, "{grid_lines} grid lines, {edges} edges");
        assert_eq!(count(&all, &axes), 3);
        assert_eq!(all.lines.len(), scene_with_guides(&s, &cam, &s.section, Guides::default()).unwrap().lines.len());
        let render = |g: Guides| scene_with_guides(&s, &cam, &s.section, g).unwrap();
        let no_grid = render(Guides { grid: false, axes: true, viewport_height_px: 0, ladder: GridLadder::DEFAULT });
        assert_eq!((count(&no_grid, &grid), count(&no_grid, &axes), count(&no_grid, &[colors::EDGE])), (0, 3, edges));
        let no_axes = render(Guides { grid: true, axes: false, viewport_height_px: 0, ladder: GridLadder::DEFAULT });
        assert_eq!((count(&no_axes, &grid), count(&no_axes, &axes), count(&no_axes, &[colors::EDGE])), (grid_lines, 0, edges));
        let bare = render(Guides { grid: false, axes: false, viewport_height_px: 0, ladder: GridLadder::DEFAULT });
        assert_eq!((bare.lines.len(), bare.grid.len()), (edges, 0));
    }

    /// A model render's own `isolate`, `hide` and `opacity` change what that one picture shows
    /// (hardware inside a printed part, without making its material see-through), and leave the
    /// design, what it shows and its undo history as they were.
    #[test]
    fn a_render_hides_isolates_and_fades_bodies_for_that_picture_only() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 40, "height": 20, "body_name": "Housing"})).unwrap();
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [60, 0, 0], "operation": "new", "body_name": "Screw"}))
            .unwrap();
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [80, 0, 0], "operation": "new", "body_name": "Nut"})).unwrap();
        let cam = home_camera(&s).unwrap();
        // The bodies a scene draws, and how opaque.
        let drawn = |s: &Session| -> Vec<f64> {
            let sc = scene(s, &cam).unwrap();
            sc.meshes.iter().map(|m| (m.alpha() * 100.0).round()).collect()
        };
        let shown = |p: serde_json::Value| picture_shown(&s, &p).unwrap().unwrap();
        let vis = |s: &Session| format!("{:?}", crate::schema::browser::VisibilityState::from(&s.visibility));
        let (undo, dirty, visibility) = (s.undo.len(), s.is_dirty(), vis(&s));
        assert_eq!(drawn(&s), [100.0, 100.0, 100.0]);
        assert!(picture_shown(&s, &json!({"grid": false, "hide": null})).unwrap().is_none(), "nothing asked: the design itself");

        let hidden = shown(json!({"hide": ["Housing"]}));
        assert_eq!(drawn(&hidden), [100.0, 100.0]);
        assert!(!hidden.body_visible("Housing") && hidden.body_visible("Screw"));
        let isolated = shown(json!({"isolate": ["Screw"]}));
        assert!(!isolated.body_visible("Housing") && isolated.body_visible("Screw") && !isolated.body_visible("Nut"));
        assert_eq!(drawn(&isolated), [100.0]);
        let both = shown(json!({"isolate": ["Screw", "Nut"], "hide": ["Nut"]}));
        assert!(both.body_visible("Screw") && !both.body_visible("Nut"), "hide applies after isolate");
        // Fitted, the picture frames what it shows, not the design; the direction stays.
        let framed = picture_fit(&isolated, cam).unwrap();
        let middle = framed.target;
        assert!((middle.x - 62.5).abs() < 1e-6 && (middle.y - 2.5).abs() < 1e-6 && (middle.z - 2.5).abs() < 1e-6, "on the screw: {middle:?}");
        assert!(framed.distance < cam.distance / 4.0, "{} of {}", framed.distance, cam.distance);
        assert_eq!((framed.yaw, framed.pitch), (cam.yaw, cam.pitch));
        assert_eq!(picture_fit(&s, cam).unwrap().distance, cam.distance, "the design itself: as Home frames it");
        let faded = shown(json!({"opacity": [{"percent": 25, "bodies": ["Housing"]}]}));
        assert_eq!(drawn(&faded), [25.0, 100.0, 100.0]);

        // The design is as it was: everything shown, opaque, no undo step, nothing to save.
        assert_eq!(drawn(&s), [100.0, 100.0, 100.0]);
        assert_eq!((s.undo.len(), s.is_dirty(), vis(&s)), (undo, dirty, visibility));

        for (bad, says) in [
            (json!({"hide": ["Nothing"]}), "`hide`"),
            (json!({"hide": []}), "`hide` must list"),
            (json!({"hide": "Housing"}), "`hide` must list"),
            (json!({"isolate": ["Screw", [1]]}), "not both"),
            (json!({"opacity": [{"percent": 25, "bodies": ["Nothing"]}]}), "`opacity`"),
            (json!({"opacity": [25]}), "browser.opacity's parameters"),
        ] {
            let e = picture_shown(&s, &bad).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(e.contains(says), "{bad}: {e}");
        }
        // A section's plain cut faces stay plain in the copy.
        s.section_hatch = false;
        let copy = picture_shown(&s, &json!({"hide": ["Nut"]})).unwrap().unwrap();
        assert!(!copy.section_hatch);
    }

    /// An origin axis hidden with `browser.visibility` stays out of headless renders, as it does
    /// out of the viewport, whatever the render's own switch says; the grid is not the origin.
    #[test]
    fn hidden_origin_axes_stay_out_of_renders() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let cam = home_camera(&s).unwrap();
        let axes = [colors::AXIS_X, colors::AXIS_Y, colors::AXIS_Z];
        let shown = |s: &Session| -> Vec<Rgb> {
            let sc = scene(s, &cam).unwrap();
            axes.into_iter().filter(|c| sc.lines.iter().any(|l| l.color == *c)).collect()
        };
        assert_eq!(shown(&s), axes);
        s.execute("browser.visibility", &json!({"items": ["Y"], "visible": false})).unwrap();
        assert_eq!(shown(&s), [colors::AXIS_X, colors::AXIS_Z]);
        s.execute("browser.visibility", &json!({"folder": "origin", "visible": false})).unwrap();
        assert!(shown(&s).is_empty());
        let sc = scene_with_guides(&s, &cam, &[], Guides { grid: true, axes: true, viewport_height_px: 0, ladder: GridLadder::DEFAULT }).unwrap();
        assert!(sc.grid.iter().any(|l| l.color == colors::GRID), "the grid is not part of the origin");
        s.execute("browser.visibility", &json!({"folder": "origin", "visible": true})).unwrap();
        assert_eq!(shown(&s), axes);
    }

    /// A section cuts the headless scene: the clip plane and the cap colour, and the outline
    /// where the plane cuts each body (the picture: `solidcraft-gpu`'s capture tests).
    #[test]
    fn the_section_cuts_the_scene() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let cam = home_camera(&s).unwrap();
        assert!(scene(&s, &cam).unwrap().clip.is_empty());
        s.execute("inspect.section", &json!({"plane": {"origin": [0, 15, 0], "normal": [0, -1, 0]}})).unwrap();
        let sc = scene(&s, &cam).unwrap();
        let [(n, d)] = sc.clip[..] else { panic!("one plane: {:?}", sc.clip) };
        assert!((n - Vec3::new(0.0, -1.0, 0.0)).len() < 1e-12 && (d + 15.0).abs() < 1e-12, "{n:?} {d}");
        assert_eq!(sc.cap, Some(colors::SECTION_CAP));
        assert!(!section_segments(&s.world_state().unwrap().bodies[0].mesh(), Vec3::new(0.0, 15.0, 0.0), -Vec3::Y).is_empty());
        // A second plane clips too. Each plane hides its own side (x > 20, y < 15), and each
        // plane's outline runs only along what is kept: the first's at y 15 where x < 20, the
        // second's at x 20 where y > 15.
        s.execute("inspect.section", &json!({"plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}, "add": true})).unwrap();
        let sc = scene(&s, &cam).unwrap();
        assert_eq!(sc.clip.len(), 2);
        assert!((sc.clip[1].0 - Vec3::X).len() < 1e-12 && (sc.clip[1].1 - 20.0).abs() < 1e-12, "{:?}", sc.clip);
        let outline: Vec<&SceneLine> = sc.lines.iter().filter(|l| l.width == 1.6 && l.color == colors::EDGE).collect();
        let on = |l: &SceneLine, f: fn(&Vec3) -> bool| l.points.iter().all(f);
        assert!(outline.iter().any(|l| on(l, |p| (p.y - 15.0).abs() < 1e-2)) && outline.iter().any(|l| on(l, |p| (p.x - 20.0).abs() < 1e-2)));
        for l in &outline {
            assert!(on(l, |p| p.x < 20.0 + 1e-2 && p.y > 15.0 - 1e-2), "outside what is kept: {:?}", l.points);
        }
        // A plane lying on the front face with the box behind it hides nothing of the box, so
        // the first plane's cut stays as it was: its outline all round, the front edge included.
        let outline = |s: &Session| -> Vec<SceneLine> {
            scene(s, &cam).unwrap().lines.into_iter().filter(|l| l.width == 1.6 && l.color == colors::EDGE).collect()
        };
        let sides: [fn(&Vec3) -> bool; 4] =
            [|p| p.x.abs() < 1e-2, |p| (p.x - 40.0).abs() < 1e-2, |p| p.y.abs() < 1e-2, |p| (p.y - 30.0).abs() < 1e-2];
        s.execute("inspect.section", &json!({"plane": {"origin": [0, 0, 10], "normal": [0, 0, 1]}})).unwrap();
        let top = outline(&s);
        s.execute("inspect.section", &json!({"plane": {"origin": [0, 0, 0], "normal": [0, -1, 0]}, "add": true})).unwrap();
        let kept = outline(&s);
        for (i, side) in sides.into_iter().enumerate() {
            assert!(kept.iter().any(|l| on(l, side) && on(l, |p| (p.z - 10.0).abs() < 1e-2)), "side {i} of the cut lost its outline");
        }
        assert_eq!(kept.len(), top.len(), "a plane that hides nothing changes the outline");
        // Facing into the box and moved 10 mm in, it cuts its own side away as well: both
        // outlines run only round what is left (y < 10, z < 10).
        s.execute("inspect.section", &json!({"plane": {"origin": [0, 0, 10], "normal": [0, 0, 1]}})).unwrap();
        s.execute("inspect.section", &json!({"plane": {"origin": [0, 10, 0], "normal": [0, 1, 0]}, "add": true})).unwrap();
        let both = outline(&s);
        assert!(both.iter().any(|l| on(l, |p| (p.z - 10.0).abs() < 1e-2)) && both.iter().any(|l| on(l, |p| (p.y - 10.0).abs() < 1e-2)));
        for l in &both {
            assert!(on(l, |p| p.y < 10.0 + 1e-2 && p.z < 10.0 + 1e-2), "outside what is kept: {:?}", l.points);
        }
    }

    /// The surface analysis shades the headless scene too, in the palette's colours.
    #[test]
    fn the_surface_analysis_shades_the_scene() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let cam = home_camera(&s).unwrap();
        assert!(scene(&s, &cam).unwrap().analysis.is_none());
        s.analysis = Some(crate::SurfaceAnalysis::Curvature { radius: 5.0 });
        let a = scene(&s, &cam).unwrap().analysis.unwrap();
        assert_eq!((a.mode, a.colors), (solidcraft_viewport::AnalysisMode::Curvature { radius: 5.0 }, Palette::DEFAULT.analysis));
        assert!(scene(&s, &cam).unwrap().meshes.iter().all(|m| m.values.is_none()));
        // A Thickness analysis gives each body the thicknesses measured at its mesh's positions,
        // negated, which the picture colours by.
        s.execute("inspect.thickness", &json!({"min": 25})).unwrap();
        let sc = scene(&s, &cam).unwrap();
        assert_eq!(
            sc.analysis.unwrap().mode,
            solidcraft_viewport::AnalysisMode::Thickness { low: -50.0, high: -25.0, clip_low: false, focus: false }
        );
        let m = &sc.meshes[0];
        let values = m.values.as_ref().expect("thickness values");
        assert_eq!(values.len(), m.mesh.positions.len());
        assert!(values.iter().all(|v| [-20.0, -30.0, -40.0].iter().any(|t| (v - t).abs() < 1e-4)), "{values:?}");
    }

    /// A picture's brushed faces carry the axis their grooves run around, as the window's do
    /// (#29067); a face with a polished look of its own, and a body without a finish, have none.
    #[test]
    fn a_pictures_brushed_faces_have_turn_axes() {
        let mut s = Session::default();
        s.execute("solid.sphere", &json!({"center": [1, 2, 3], "diameter": 40, "body_name": "Ball", "operation": "new"})).unwrap();
        s.execute("solid.cone", &json!({"base": [60, 0, -20], "axis": [0, 0, 1], "diameter": 30, "top_diameter": 0, "height": 40, "body_name": "Cone", "operation": "new"})).unwrap();
        s.execute("solid.box", &json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0], "body_name": "Box", "operation": "new"}))
            .unwrap();
        let turns = |s: &Session| {
            let cam = home_camera(s).unwrap();
            scene(s, &cam).unwrap().meshes.iter().map(|m| m.turns.clone()).collect::<Vec<_>>()
        };
        assert!(turns(&s).iter().all(Vec::is_empty), "no finish, no grooves");
        s.execute("appearance.assign", &json!({"bodies": ["Ball", "Cone", "Box"], "appearance": "Steel - Satin PBR"})).unwrap();
        let [ball, cone, cube] = turns(&s).try_into().unwrap();
        assert_eq!(ball, [(0, Turn { at: Vec3::new(1.0, 2.0, 3.0), along: Vec3::Z, sphere: true })]);
        assert_eq!(cone.len(), 2, "the cone's side and its base: {cone:?}");
        for (_, t) in &cone {
            assert!(!t.sphere && (t.at.x - 60.0).abs() < 1e-9 && t.at.y.abs() < 1e-9 && t.along.z.abs() > 1.0 - 1e-9, "{t:?}");
        }
        assert!(cube.is_empty(), "a box has no turned face: {cube:?}");
    }

    /// #1468: a picture's conical faces carry their cones, with a finish or without, moved with
    /// their body; no other face does.
    #[test]
    fn a_pictures_conical_faces_have_their_cones() {
        let mut s = Session::default();
        s.execute(
            "solid.cone",
            &json!({"base": [60, 0, 0], "axis": [1, 0, 0], "diameter": 60, "top_diameter": 0, "height": 30, "body_name": "Tip", "operation": "new"}),
        )
        .unwrap();
        s.execute("solid.cylinder", &json!({"diameter": 20, "height": 5, "body_name": "Disc", "operation": "new"})).unwrap();
        s.execute("solid.sphere", &json!({"diameter": 20, "center": [0, 60, 0], "body_name": "Ball", "operation": "new"})).unwrap();
        for finish in [false, true] {
            if finish {
                s.execute("appearance.assign", &json!({"bodies": ["Tip"], "appearance": "Steel - Satin PBR"})).unwrap();
            }
            let cam = home_camera(&s).unwrap();
            let cones: Vec<_> = scene(&s, &cam).unwrap().meshes.iter().map(|m| m.cones.clone()).collect();
            let [tip, disc, ball] = cones.try_into().unwrap();
            assert!(disc.is_empty() && ball.is_empty(), "{disc:?} {ball:?}");
            let [(_, cone)] = tip[..] else { panic!("one conical face: {tip:?}") };
            assert!(cone.along.x.abs() > 1.0 - 1e-9, "{cone:?}");
            assert!((cone.half_angle - std::f64::consts::FRAC_PI_4).abs() < 1e-9, "{cone:?}");
        }
    }

    /// #1468: the cones of a placed part are read from the part, its axes turned: asking moves no
    /// record of the placed body, with a cone or without. Here x goes to y, y to -x.
    #[test]
    fn a_placed_bodys_cones_are_read_without_moving_its_record() {
        use solidcraft_kernel as kernel;
        let turned = [[0.0, 1.0, 0.0, 0.0], [-1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [40.0, 5.0, 0.0, 1.0]];
        let cube = kernel::box_solid(Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let tip = kernel::revolve_about_axis(Vec3::ZERO, Vec3::X, &[[0.0, 0.0], [30.0, 0.0], [0.0, 30.0]]).pop().unwrap();
        for (body, cones) in [(cube, 0), (tip, 1)] {
            let placed = kernel::transform_matrix(&body, turned).unwrap();
            let found = face_cones(&placed);
            assert!(!placed.lazy_move_made(), "asking moved the record");
            assert_eq!(found.len(), cones);
            for (_, cone) in found {
                assert!(cone.along.y.abs() > 1.0 - 1e-12, "{cone:?}");
                assert!((cone.half_angle - std::f64::consts::FRAC_PI_4).abs() < 1e-12, "{cone:?}");
            }
        }
    }

    /// The CPU rasterizer (the last tier of headless pictures, `SOLIDCRAFT_GPU=cpu` or no adapter
    /// under `auto`): curved surfaces get a dark silhouette line where they turn away.
    #[test]
    fn cpu_pictures_draw_silhouettes_on_curved_surfaces() {
        let mut s = Session::default();
        s.execute("solid.sphere", &json!({"diameter": 20})).unwrap();
        let cam = home_camera(&s).unwrap();
        let img = solidcraft_viewport::render(&scene(&s, &cam).unwrap(), &cam, 400, 400);
        let dark = img.rgba.chunks(4).filter(|p| p[0] < 70 && p[1] < 70 && p[2] < 75).count();
        assert!(dark > 40, "silhouette pixels: {dark}");
    }

    /// The CPU rasterizer: a section shows; the cut part is gone and the cut face is drawn.
    #[test]
    fn cpu_pictures_show_the_section() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let cam = home_camera(&s).unwrap();
        let whole = solidcraft_viewport::render(&scene(&s, &cam).unwrap(), &cam, 200, 140).rgba;
        s.execute("inspect.section", &json!({"plane": {"origin": [0, 15, 0], "normal": [0, -1, 0]}})).unwrap();
        let sc = scene(&s, &cam).unwrap();
        assert_eq!(sc.clip.len(), 1);
        let cut = solidcraft_viewport::render(&sc, &cam, 200, 140).rgba;
        let changed = whole.chunks(4).zip(cut.chunks(4)).filter(|(a, b)| a != b).count();
        assert!(changed > 500, "{changed} pixels changed");
    }

    /// The CPU rasterizer: two planes each cut their own side away, and both cut faces show in
    /// the cap colour.
    #[test]
    fn cpu_pictures_cut_with_two_planes() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        let cam = home_camera(&s).unwrap();
        let warm = |s: &Session| {
            let mut sc = scene(s, &cam).unwrap();
            // The cap in the cap colour: a part's hatch colour is the one its name picks (#8529).
            sc.part_hatch = None;
            let img = solidcraft_viewport::render(&sc, &cam, 300, 220);
            img.rgba.chunks(4).filter(|p| p[0] as i32 - p[2] as i32 > 20).count()
        };
        s.execute("inspect.section", &json!({"plane": {"origin": [0, 15, 0], "normal": [0, -1, 0]}})).unwrap();
        let one = warm(&s);
        s.execute("inspect.section", &json!({"plane": {"origin": [20, 0, 0], "normal": [1, 0, 0]}, "add": true})).unwrap();
        let two = warm(&s);
        // One plane shows its whole cut face; two show what the second keeps of it and the
        // second's.
        assert!(one > 500 && two > 300 && two != one, "cap pixels: one plane {one}, two {two}");
    }

    /// The section's cut face hides what lies inside the body behind it (it is drawn at the
    /// plane's depth, not on the far wall like a pane of glass), shows in the cap colour, and
    /// the cut's outline is drawn.
    #[test]
    fn cpu_picture_section_caps_hide_the_inside() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        // Cut away the front half (y < 15), so the iso camera looks into the cut.
        s.execute("inspect.section", &json!({"plane": {"origin": [0, 15, 0], "normal": [0, -1, 0]}})).unwrap();
        for fov in [0.0, 0.6] {
            let mut cam = home_camera(&s).unwrap();
            cam.fov = fov;
            let mut sc = scene(&s, &cam).unwrap();
            // The cap in the cap colour: a part's hatch colour is the one its name picks.
            sc.part_hatch = None;
            assert!(!section_segments(&s.world_state().unwrap().bodies[0].mesh(), Vec3::new(0.0, 15.0, 0.0), -Vec3::Y).is_empty());
            // A marker inside the body, behind the cut face.
            let red = Rgb(255, 0, 0);
            sc.lines.push(SceneLine {
                points: vec![Vec3::new(5.0, 25.0, 10.0), Vec3::new(35.0, 25.0, 10.0)],
                color: red,
                alpha: 1.0,
                width: 3.0,
                on_top: false,
                motion_slot: 0,
                sides: None,
            });
            let img = solidcraft_viewport::render(&sc, &cam, 300, 220);
            let px = || img.rgba.chunks(4);
            let marker = px().filter(|p| p[0] > 200 && p[1] < 60 && p[2] < 60).count();
            assert_eq!(marker, 0, "fov {fov}: the inside shows through the cut face");
            // The cap: warm (red over blue), unlike the grey-blue body and background.
            let cap = px().filter(|p| p[0] as i32 - p[2] as i32 > 20).count();
            assert!(cap > 500, "fov {fov}: cap pixels {cap}");
        }
    }

    /// The cut faces are hatched (stripes over the body's colour tinted toward the cap colour)
    /// unless the section's `hatch` is off; then the cut is the body's own solid colour.
    #[test]
    fn cpu_picture_section_hatch_is_optional() {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20})).unwrap();
        s.execute("appearance.assign", &json!({"bodies": ["Body1"], "color": [40, 160, 90]})).unwrap();
        let cam = home_camera(&s).unwrap();
        let mut picture = |hatch: bool| {
            let plane = json!({"origin": [0, 15, 0], "normal": [0, -1, 0]});
            s.execute("inspect.section", &json!({"plane": plane, "hatch": hatch})).unwrap();
            solidcraft_viewport::render(&scene(&s, &cam).unwrap(), &cam, 300, 220).rgba
        };
        // Pixels in the body's exact colour: only a plain cut has them (lit faces are shaded).
        let solid = |img: &[u8]| img.chunks(4).filter(|p| p[..3] == [40, 160, 90]).count();
        let (hatched, plain) = (picture(true), picture(false));
        assert!(solid(&plain) > 500, "plain cut: {} pixels in the body's colour", solid(&plain));
        assert_eq!(solid(&hatched), 0, "the hatched cut is tinted");
        let shades = |img: &[u8]| img.chunks(4).map(|p| [p[0], p[1], p[2]]).collect::<std::collections::BTreeSet<_>>().len();
        assert!(shades(&hatched) > shades(&plain), "the hatch adds its stripes' shades");
    }

    /// A post standing on a plate, cut through: the post's cut is its own (blue) cap down to the
    /// plate, whichever body came first; the plate's top (the same plane as the post's bottom,
    /// seen through the cut) does not show through it (the viewport: `solidcraft-gpu`'s depth tests).
    #[test]
    fn cpu_picture_a_body_standing_on_another_keeps_its_own_cap() {
        let plate = ("solid.box", json!({"length": 80, "width": 50, "height": 10, "body_name": "Plate"}));
        let post = ("solid.cylinder", json!({"radius": 12, "height": 40, "base": [20, 25, 10], "body_name": "Post"}));
        for post_first in [false, true] {
            let mut s = Session::default();
            for (c, p) in if post_first { [&post, &plate] } else { [&plate, &post] } {
                s.execute(c, p).unwrap();
            }
            s.execute("appearance.assign", &json!({"bodies": ["Plate"], "appearance": "ABS - Red"})).unwrap();
            s.execute("appearance.assign", &json!({"bodies": ["Post"], "appearance": "ABS - Blue"})).unwrap();
            s.execute("inspect.section", &json!({"plane": {"origin": [0, 25, 0], "normal": [0, -1, 0]}})).unwrap();
            // The home view, and one looking into the cut at an angle (#4622 review).
            let oblique = |c: &mut Camera| (c.target, c.yaw, c.pitch, c.distance) = (Vec3::new(30.0, 25.0, 12.0), 0.25, 0.4, 90.0);
            for (fov, angled) in [(0.0, false), (0.6, false), (0.0, true), (0.6, true)] {
                let mut cam = home_camera(&s).unwrap();
                cam.fov = fov;
                if angled {
                    oblique(&mut cam);
                }
                let sc = scene(&s, &cam).unwrap();
                let img = solidcraft_viewport::render(&sc, &cam, 400, 400);
                let vp = cam.view_proj(1.0, sc.radius);
                let mut wrong = Vec::new();
                for x in (10..=30).map(f64::from) {
                    for z in [11.0, 12.0, 13.0, 14.0] {
                        let q = vp.apply(Vec3::new(x, 25.0, z));
                        let (px, py) = (((q[0] / q[3] + 1.0) * 200.0) as usize, ((1.0 - q[1] / q[3]) * 200.0) as usize);
                        let p = &img.rgba[(py * 400 + px) * 4..][..3];
                        if i16::from(p[2]) <= i16::from(p[0]) + 25 {
                            wrong.push(((x, z), p.to_vec()));
                        }
                    }
                }
                assert!(wrong.is_empty(), "fov {fov}, angled {angled}, post first {post_first}: not the post's cap at {wrong:?}");
            }
        }
    }

    #[test]
    fn preview_sketch_visibility_uses_the_state_after_the_commands() {
        let mut s = Session::default();
        let sketch = s.execute("sketch.create", &json!({"plane":"XY"})).unwrap()["sketch"].as_u64().unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0":[0,0],"p1":[10,10]})).unwrap();
        s.execute("sketch.line", &json!({"points":[[100,20],[120,30]],"construction":true})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        assert!(sketch_shown(&s, sketch));
        assert_eq!(sketch_bounds(s.world_state().unwrap().sketch(sketch).unwrap()).max.x, 120.0);
        for command in [
            ("browser.visibility".into(), json!({"items":[sketch],"visible":false})),
            ("solid.extrude".into(), json!({"sketch":sketch,"distance":10})),
        ] {
            let preview = s.preview_visible_world(std::slice::from_ref(&command)).unwrap();
            assert!(preview.after.sketch(sketch).is_some(), "{} retains geometry for the preview diff", command.0);
            assert!(!preview.shown_sketches.contains(&sketch), "{} leaves the sketch hidden after the run", command.0);
            assert!(sketch_shown(&s, sketch), "the live session is unchanged");
        }
    }

    /// A design with a free and a used sketch at the root, in `Outer`, and in `Inner` inside it.
    /// Returns the sketches, each free one before the used one, and the paths of the two parts.
    fn sketches_in_nested_parts() -> (Session, [u64; 6], [Vec<u64>; 2]) {
        let mut s = Session::default();
        let mut sketches = Vec::new();
        for part in [None, Some("Outer"), Some("Inner")] {
            if let Some(name) = part {
                s.execute("component.create", &json!({"name": name})).unwrap();
            }
            for used in [false, true] {
                let id = s.execute("sketch.create", &json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
                s.execute("sketch.rectangle.two_point", &json!({"p0": [0, 0], "p1": [10, 10]})).unwrap();
                s.execute("sketch.finish", &json!({})).unwrap();
                if used {
                    s.execute("solid.extrude", &json!({"sketch": id, "distance": 5, "operation": "new"})).unwrap();
                }
                sketches.push(id);
            }
        }
        s.execute("component.activate", &json!({"component": "root"})).unwrap();
        let component = |name: &str| s.doc.components.iter().find(|c| c.name == name).unwrap().id;
        let paths = ["Outer", "Inner"].map(|name| s.doc.first_path(component(name)));
        (s, sketches.try_into().unwrap(), paths)
    }

    #[test]
    fn a_sketch_shows_by_its_own_eye_its_parts_and_whether_a_feature_uses_it() {
        let (mut s, sketches, [outer, inner]) = sketches_in_nested_parts();
        assert_eq!((outer.len(), inner.len()), (1, 2), "Inner is placed in Outer");
        let [free, used, outer_free, _, inner_free, inner_used] = sketches;
        let shown = |s: &Session| sketches.into_iter().filter(|id| sketch_shown(s, *id)).collect::<Vec<_>>();
        let eye = |s: &mut Session, what: serde_json::Value, visible: bool| {
            let mut params = what;
            params["visible"] = json!(visible);
            s.execute("browser.visibility", &params).unwrap();
        };
        assert_eq!(shown(&s), [free, outer_free, inner_free], "nothing hidden");
        eye(&mut s, json!({"paths": [inner]}), false);
        assert_eq!(shown(&s), [free, outer_free], "the nested part hidden");
        eye(&mut s, json!({"paths": [inner]}), true);
        eye(&mut s, json!({"paths": [outer]}), false);
        assert_eq!(shown(&s), [free], "the part around it hidden");
        eye(&mut s, json!({"items": [used]}), true);
        eye(&mut s, json!({"items": [inner_used]}), true);
        assert_eq!(shown(&s), [free, used], "used sketches shown by their eyes, one in a hidden part");
        eye(&mut s, json!({"items": [free]}), false);
        assert_eq!(shown(&s), [used], "a sketch hidden itself");
        eye(&mut s, json!({"paths": [outer]}), true);
        assert_eq!(shown(&s), [used, outer_free, inner_free, inner_used], "the parts shown again");
        // An open sketch is drawn where it is edited, whatever is hidden and uses it.
        eye(&mut s, json!({"items": [used]}), false);
        s.execute("sketch.edit", &json!({"sketch": used})).unwrap();
        assert!(sketch_shown(&s, used), "the open sketch");
    }

    /// #45915: with a part hidden, only the sketches no feature uses have their placement looked up.
    #[test]
    fn a_used_sketch_is_ruled_out_without_finding_its_placement() {
        let (mut s, sketches, [outer, _]) = sketches_in_nested_parts();
        s.execute("browser.visibility", &json!({"paths": [outer], "visible": false})).unwrap();
        let asked = || crate::occurrences::PLACEMENTS_ASKED.with(std::cell::Cell::get);
        let before = asked();
        assert_eq!(sketches.iter().filter(|id| sketch_shown(&s, **id)).count(), 1);
        assert_eq!(asked() - before, 3, "the three free sketches of six");
    }

    /// The viewport asks whether each sketch is used several times a frame: the features are
    /// walked once per design, not once per sketch asked about, and the answers follow every
    /// change of the design, a direct edit of it included.
    #[test]
    fn consumed_sketches_are_worked_out_once_per_design() {
        let mut s = Session::default();
        let mut sketches = Vec::new();
        for i in 0..4 {
            let at = 20 * i;
            sketches.push(s.execute("sketch.create", &json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap());
            s.execute("sketch.rectangle.two_point", &json!({"p0": [at, 0], "p1": [at + 10, 10]})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
        }
        s.execute("solid.extrude", &json!({"sketch": sketches[0], "distance": 5})).unwrap();
        s.execute("solid.extrude", &json!({"sketch": sketches[2], "distance": 5, "operation": "new"})).unwrap();
        let shown = |s: &Session| sketches.iter().map(|id| sketch_shown(s, *id)).collect::<Vec<_>>();
        sketch_work::take();
        for _ in 0..10 {
            assert_eq!(shown(&s), [false, true, false, true]);
        }
        assert_eq!(sketch_work::take(), s.doc.features.len() as u64, "one walk of the features for 40 questions");
        s.execute("solid.extrude", &json!({"sketch": sketches[1], "distance": 5, "operation": "new"})).unwrap();
        assert_eq!(shown(&s), [false, false, false, true], "an Extrude added uses its sketch");
        let at = s.doc.features.iter().position(|f| matches!(f.kind, solidcraft_doc::FeatureKind::Extrude { .. })).unwrap();
        Arc::make_mut(&mut s.doc).features.remove(at);
        assert_eq!(shown(&s), [true, false, false, true], "a design edited in place is read again");
        // `doc_mut` edits in place (the crash journal follows the document's address, #7502):
        // the set held on the design does not move it.
        let address = Arc::as_ptr(&s.doc);
        s.doc_mut().features.retain(|f| !matches!(f.kind, solidcraft_doc::FeatureKind::Extrude { .. }));
        assert_eq!(Arc::as_ptr(&s.doc), address, "doc_mut still edits in place");
        assert_eq!(shown(&s), [true; 4], "an edit through doc_mut is read again");
    }

    /// The crossing helper, when a caller passes a finer step than the drawn step (#7114).
    ///
    /// Production passes the drawn step for both (`sketch_grid_step_with`). These calls pass a
    /// step ten times finer, which is the window the helper still has for that caller: a pointer
    /// on a finer point keeps it, and a pointer within one fine step of a crossing lands on it.
    ///
    /// The numbers below are that window, not the camera. A pointer at `20.3125` with a drawn
    /// step of 5 and a fine step of 0.5 is a sixteenth of a cell off the crossing 20. A pointer
    /// exactly on a finer point (`10.5`, `14`) stays there.
    #[test]
    fn the_crossing_of_the_drawn_grid_takes_the_pointer_that_means_it() {
        let point = |p: Vec2, minor: f64| sketch_grid_point(p, minor, minor / 10.0);
        let near = |a: Vec2, b: Vec2| (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9;
        // The drawn grid's step 5 and the finer lattice's step 0.5.
        // A pointer off a crossing but within a fine step of it lands on the crossing: the
        // pointer is at 20.3125, the crossing is at 20.0, and the distance is 0.3125.
        assert!(near(point(Vec2::new(20.3125, 20.0), 5.0), Vec2::new(20.0, 20.0)));
        // A pointer exactly on a point of the finer lattice keeps that exact value: the
        // pointer at 10.5 is 0.5 from the crossing 10.0, and it stays.
        assert!(near(point(Vec2::new(10.5, 20.0), 5.0), Vec2::new(10.5, 20.0)));
        assert!(near(point(Vec2::new(14.5, 20.0), 5.0), Vec2::new(14.5, 20.0)));
        assert!(near(point(Vec2::new(9.5, 20.0), 5.0), Vec2::new(9.5, 20.0)));
        // The radius of the circle of the scenario s12_pattern_bodies: the click at 14 is on
        // the lattice's own point and stays, a whole fine step from the crossing 15.
        assert!(near(point(Vec2::new(14.0, 10.0), 5.0), Vec2::new(14.0, 10.0)));
        // A pointer on a crossing is on the crossing and on the lattice at once.
        assert!(near(point(Vec2::new(10.0, 20.0), 5.0), Vec2::new(10.0, 20.0)));
        // With small cells the lattice holds more of the pointer: at a step of 1 the pointer
        // at 20.5 is 0.5 from the crossing 21.0, half a cell, and the lattice holds it.
        assert!(near(point(Vec2::new(20.5, 20.0), 1.0), Vec2::new(20.5, 20.0)));
        // But the pointer at 20.05 is 0.05 from the crossing 20.0, within a fine step of
        // 0.1, so the crossing takes it.
        assert!(near(point(Vec2::new(20.05, 20.0), 1.0), Vec2::new(20.0, 20.0)));
        assert!(near(point(Vec2::new(20.0, 20.0), 1.0), Vec2::new(20.0, 20.0)));
        // The free coordinate of a point that lines up with another one follows the same rule.
        let free = |v: f64, fixed: f64, minor: f64| sketch_grid_free(v, fixed, minor, minor / 10.0);
        assert!((free(20.3125, 20.0, 5.0) - 20.0).abs() < 1e-9);
        assert!((free(10.5, 20.0, 5.0) - 10.5).abs() < 1e-9);
        assert!((free(14.0, 10.0, 5.0) - 14.0).abs() < 1e-9);
    }

    /// A point snaps only to a crossing the grid draws (#7114).
    ///
    /// The lattice is the drawn step, so a pointer between the lines lands on a line the grid draws.
    #[test]
    fn a_point_snaps_only_to_a_crossing_the_grid_draws() {
        let ctx = GridDrawContext::default();
        let hh = fade_half(ctx, false);
        let (drawn, fine) = sketch_grid_step_with(hh, ctx);
        let offsets: Vec<f64> = grid_lines_with(hh, 0.0, drawn * 40.0, 80, ctx).iter().map(|l| l.offset).collect();
        assert!(offsets.iter().any(|o| (*o - drawn * 6.0).abs() < 1e-6 * drawn), "the grid draws the crossing at {drawn}: {offsets:?}");
        assert!((fine - drawn).abs() < 1e-9 * drawn.max(1e-12), "half height {hh}: lattice {fine}, drawn {drawn}");
        // 0.3 of a drawn step short of the crossing is between the lines, and the line takes it.
        let crossing = drawn * 6.0;
        let pointer = crossing - drawn * 0.3;
        let p = sketch_grid_point(Vec2::new(pointer, drawn * 10.0), drawn, fine);
        assert!(p.dist(Vec2::new(crossing, drawn * 10.0)) < 1e-6 * drawn.max(1.0), "half height {hh}: {pointer} landed at {p:?}, drawn {drawn}");
    }

    /// Away from a cross-fade the lattice is the drawn step, so a pointer between crossings
    /// lands on a crossing. Rule 1 does not keep the pointer: the lattice points are the crossings.
    #[test]
    fn a_point_between_drawn_lines_lands_on_a_drawn_line() {
        let ctx = GridDrawContext::default();
        let hh = outside_fade(ctx);
        let (minor, fine) = sketch_grid_step_with(hh, ctx);
        let (step, _) = ctx.grid_step(hh);
        assert!((fine - minor).abs() < 1e-9 * step.max(1e-12), "half height {hh}: lattice {fine}, drawn {minor}");
        assert!((minor - step).abs() < 1e-9 * step.max(1e-12), "half height {hh}: drawn {minor}, grid_step minor {step}");
        let pointer = step * 5.0 + step * 0.3125;
        let p = sketch_grid_point(Vec2::new(pointer, step * 10.0), minor, fine);
        let crossing = (pointer / step).round() * step;
        assert!(p.dist(Vec2::new(crossing, step * 10.0)) < 1e-6 * step.max(1.0), "half height {hh}: {pointer} landed at {p:?}");
        assert!((pointer - crossing).abs() > 1e-6, "the pointer was already on the line");
    }

    /// The crossing of the drawn grid does not take a pointer that is more than two fine steps
    /// away from it (#7114).
    ///
    /// With the drawn step 5 and the fine step 0.5, a pointer at 21.2 is 1.2 mm from the
    /// crossing 20 (two and a half fine steps) and 0.2 from the lattice's own point 21: the
    /// lattice holds the pointer, so the point does not move more than two fine steps away from
    /// where it was.
    #[test]
    fn the_crossing_of_the_grid_does_not_take_a_pointer_more_than_two_fine_steps_away() {
        let p = sketch_grid_point(Vec2::new(21.2, 20.0), 5.0, 0.5);
        assert!(p.dist(Vec2::new(21.0, 20.0)) < 1e-9, "the point lands at {p:?}");
    }

    /// Manipulator snaps use the lines on screen. A closer view takes a finer step, and a view
    /// clear of a cross-fade snaps to `grid_step`'s minor, not one radix below it.
    #[test]
    fn manipulator_snap_step_uses_the_sketch_fine_lattice() {
        let ctx = GridDrawContext::default();
        for hh in [outside_fade(ctx), 40.0, 400.0] {
            let (drawn, fine) = sketch_grid_step_with(hh, ctx);
            let snap = manipulator_snap_step(hh, ctx);
            let (step, _) = ctx.grid_step(hh);
            assert!((snap - drawn).abs() < 1e-12 && (fine - drawn).abs() < 1e-12, "half height {hh}: snap {snap}, drawn {drawn}, lattice {fine}");
            if grid_blend(hh, ctx).is_none() {
                assert!((snap - step).abs() < 1e-9 * step.max(1e-12), "half height {hh}: snap {snap}, grid_step minor {step}");
                let n = f64::from(ctx.ladder.uniform_factor());
                assert!((snap - step / n).abs() > 1e-6 * step, "half height {hh}: snap {snap} is one radix below the lines");
            }
        }
        assert!(manipulator_snap_step(400.0, ctx) > manipulator_snap_step(40.0, ctx));
    }

    /// A coarser radix draws a coarser step, and the snap is that drawn step.
    #[test]
    fn manipulator_snap_step_follows_grid_subdivision_factor() {
        let at = |n: u32, hh: f64| {
            let ctx = GridDrawContext { ladder: GridLadder::sanitized(1.0, n), viewport_height_px: 0.0 };
            let (drawn, fine) = sketch_grid_step_with(hh, ctx);
            let snap = manipulator_snap_step(hh, ctx);
            assert!((snap - drawn).abs() < 1e-12 && (fine - drawn).abs() < 1e-12, "radix {n}, half height {hh}: snap {snap}, drawn {drawn}");
            (ctx, snap)
        };
        let (ctx5, _) = at(5, outside_fade(GridDrawContext { ladder: GridLadder::sanitized(1.0, 5), viewport_height_px: 0.0 }));
        let hh = outside_fade(ctx5);
        let (step, _) = ctx5.grid_step(hh);
        let snap = manipulator_snap_step(hh, ctx5);
        assert!((snap - step).abs() < 1e-9 * step.max(1e-12), "half height {hh}: snap {snap}, grid_step minor {step}");
        assert!((snap - step / 5.0).abs() > 1e-6 * step, "half height {hh}: snap {snap} is minor/5");
        let late = fade_half(ctx5, false);
        let (late_step, _) = ctx5.grid_step(late);
        let late_snap = manipulator_snap_step(late, ctx5);
        assert!(
            (late_snap * 5.0 - late_step).abs() < 1e-6 * late_step,
            "half height {late}: snap {late_snap} is the finer level under grid_step minor {late_step}"
        );
    }

    /// Through both halves of a nested cross-fade the lattice is the finer level still drawn,
    /// and a pointer between those lines snaps to one of them (#9843).
    #[test]
    fn a_nested_cross_fade_snaps_to_the_visible_crossing() {
        let ctx = GridDrawContext::default();
        for (early, hh) in [(true, fade_half(ctx, true)), (false, fade_half(ctx, false))] {
            let (drawn, fine) = sketch_grid_step_with(hh, ctx);
            let (step, _) = ctx.grid_step(hh);
            let b = grid_blend(hh, ctx).expect("in a cross-fade");
            assert!((fine - drawn).abs() < 1e-12, "{early} half height {hh}: lattice {fine}, drawn {drawn}");
            assert!((drawn - b.lo).abs() < 1e-9 * drawn.max(1e-12), "{early} half height {hh}: drawn {drawn}, finer level {}", b.lo);
            if early {
                assert!((step - b.lo).abs() < 1e-9 * step.max(1e-12), "early half height {hh}: grid_step minor {step}, finer level {}", b.lo);
            } else {
                assert!((step - b.hi).abs() < 1e-9 * step.max(1e-12), "late half height {hh}: grid_step minor {step}, coarser level {}", b.hi);
            }
            let crossing = drawn * 6.0;
            let pointer = crossing - drawn * 0.3;
            let p = sketch_grid_point(Vec2::new(pointer, 0.0), drawn, fine);
            assert!(p.dist(Vec2::new(crossing, 0.0)) < 1e-6 * drawn.max(1.0), "{early} half height {hh}: {pointer} landed at {p:?}, drawn {drawn}");
        }
    }

    /// Sketch snap steps follow each ladder's base unit and uniform factor. The lattice is the
    /// drawn step outside a fade and on both halves of one, and it scales with the base unit.
    #[test]
    fn sketch_grid_step_scales_with_base_unit_and_radix() {
        let bases = [("mm", 1.0), ("cm", 10.0), ("in", 25.4), ("ft", 304.8)];
        let factors = [2u32, 4, 5, 8, 10, 12];
        for (_, base_mm) in bases {
            for factor in factors {
                let ladder = GridLadder::sanitized(base_mm, factor);
                let ctx = GridDrawContext { ladder, viewport_height_px: 1000.0 };
                let n = f64::from(factor);
                let outside = outside_fade(ctx);
                let (drawn, fine) = sketch_grid_step_with(outside, ctx);
                let (step, _) = ctx.grid_step(outside);
                assert!((fine - drawn).abs() < 1e-9 * drawn.max(1e-12), "base {base_mm} radix {factor}: lattice {fine}, drawn {drawn}");
                assert!((drawn - step).abs() < 1e-9 * step.max(1e-12), "base {base_mm} radix {factor}: drawn {drawn}, grid_step minor {step}");
                assert!((drawn - step / n).abs() > 1e-6 * step, "base {base_mm} radix {factor}: drawn {drawn} is one radix below the lines");
                let unit = GridDrawContext { ladder: GridLadder::sanitized(1.0, factor), viewport_height_px: 1000.0 };
                let (unit_drawn, _) = sketch_grid_step_with(outside_fade(unit), unit);
                assert!(
                    (drawn / base_mm - unit_drawn).abs() < 1e-6 * unit_drawn.max(1e-12),
                    "base {base_mm} radix {factor}: drawn {drawn} does not scale with the base unit"
                );
                for early in [true, false] {
                    let hh = fade_half(ctx, early);
                    let (drawn, fine) = sketch_grid_step_with(hh, ctx);
                    let b = grid_blend(hh, ctx).expect("in a cross-fade");
                    assert!(
                        (fine - drawn).abs() < 1e-9 * drawn.max(1e-12) && (drawn - b.lo).abs() < 1e-6 * drawn.max(1e-12),
                        "base {base_mm} radix {factor} early {early} half height {hh}: drawn {drawn}, lattice {fine}, finer {}",
                        b.lo
                    );
                    let crossing = drawn * 6.0;
                    let pointer = crossing - drawn * 0.4;
                    let snapped = sketch_grid_point(Vec2::new(pointer, 0.0), drawn, fine);
                    assert!(
                        snapped.dist(Vec2::new(crossing, 0.0)) < 1e-6 * drawn.max(1.0),
                        "base {base_mm} radix {factor}: {pointer} landed at {snapped:?}"
                    );
                    assert!((manipulator_snap_step(hh, ctx) - fine).abs() < 1e-12);
                }
            }
        }
    }

    /// A half height clear of a cross-fade, in this ladder's own scale.
    fn outside_fade(ctx: GridDrawContext) -> f64 {
        let mut hh = ctx.ladder.base_unit * 10.0;
        for _ in 0..80 {
            if grid_blend(hh, ctx).is_none() {
                return hh;
            }
            hh *= 1.05;
        }
        panic!("no view clear of a cross-fade from {}", ctx.ladder.base_unit);
    }

    /// A half height in a nested cross-fade. `early` is the half where `grid_step` still names
    /// the finer level; the other half is where it has switched to the coarser level.
    fn fade_half(ctx: GridDrawContext, early: bool) -> f64 {
        let mut hh = ctx.ladder.base_unit * 1e-2;
        let end = ctx.ladder.base_unit * 1e6;
        while hh < end {
            if let Some(b) = grid_blend(hh, ctx) {
                let (minor, _) = ctx.grid_step(hh);
                let (own_lo, _) = b.own();
                let on_side = if early { (minor - b.lo).abs() < 1e-6 * minor.max(1.0) } else { (minor - b.hi).abs() < 1e-6 * minor.max(1.0) };
                if b.nested && f64::from(own_lo) > 0.05 && (0.08..0.92).contains(&b.s) && on_side {
                    return hh;
                }
            }
            hh *= 1.02;
        }
        panic!("no {} cross-fade for base {}", if early { "early" } else { "late" }, ctx.ladder.base_unit);
    }

    /// Parallel display-mesh pre-warming in `bounds` and `scene` preserves exact bounds, mesh
    /// order and line output across multi-body models.
    #[test]
    fn bounds_and_scene_prewarm_unmeshed_bodies_deterministically() {
        let mut s = Session::default();
        for i in 0..12 {
            s.execute(
                "solid.box",
                &json!({"length": 10, "width": 12, "height": 8, "corner": [20 * i, 0, 0], "body_name": format!("B{i}"), "operation": "new"}),
            )
            .unwrap();
        }
        let b = bounds(&s).unwrap();
        assert!((b.min.x - 0.0).abs() < 1e-6 && (b.max.x - 230.0).abs() < 1e-6, "{b:?}");
        assert!((b.min.y - 0.0).abs() < 1e-6 && (b.max.y - 12.0).abs() < 1e-6, "{b:?}");
        assert!((b.min.z - 0.0).abs() < 1e-6 && (b.max.z - 8.0).abs() < 1e-6, "{b:?}");

        let cam = home_camera(&s).unwrap();
        let sc1 = scene(&s, &cam).unwrap();
        let sc2 = scene(&s, &cam).unwrap();
        assert_eq!(sc1.meshes.len(), 12);
        assert_eq!(sc1.meshes.len(), sc2.meshes.len());
        assert_eq!(sc1.lines.len(), sc2.lines.len());
        assert!(s.world_state().unwrap().bodies.iter().all(|body| body.cached_mesh().is_some()));
    }

    #[test]
    fn loft_and_sweep_sketches_are_hidden_once_consumed() {
        let mut s = Session::default();
        let sk1 = s.execute("sketch.create", &json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [-10, -10], "p1": [10, 10]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("construct.plane.offset", &json!({"base": "XY", "offset": 20, "name": "Top"})).unwrap();
        let sk2 = s.execute("sketch.create", &json!({"plane": "Top"})).unwrap()["sketch"].as_u64().unwrap();
        s.execute("sketch.rectangle.two_point", &json!({"p0": [-5, -5], "p1": [5, 5]})).unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        assert!(sketch_shown(&s, sk1) && sketch_shown(&s, sk2), "unconsumed sketches are shown");
        s.execute("solid.loft", &json!({"sections": [{"sketch": sk1}, {"sketch": sk2}]})).unwrap();
        assert!(!sketch_shown(&s, sk1) && !sketch_shown(&s, sk2), "loft hides its section sketches");

        let mut sw = Session::default();
        let prof = sw.execute("sketch.create", &json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
        sw.execute("sketch.circle.center", &json!({"center": [0, 0], "radius": 3})).unwrap();
        sw.execute("sketch.finish", &json!({})).unwrap();
        let path_sk = sw.execute("sketch.create", &json!({"plane": "XZ"})).unwrap()["sketch"].as_u64().unwrap();
        sw.execute("sketch.line", &json!({"points": [[0, 0], [0, 20]], "ids": ["p1"]})).unwrap();
        sw.execute("sketch.finish", &json!({})).unwrap();
        assert!(sketch_shown(&sw, prof) && sketch_shown(&sw, path_sk));
        sw.execute("solid.sweep", &json!({"sketch": prof, "path_sketch": path_sk, "path": ["p1"], "operation": "new"})).unwrap();
        assert!(!sketch_shown(&sw, prof) && !sketch_shown(&sw, path_sk), "sweep hides its profile and path sketches");
    }
}

#[cfg(test)]
#[path = "view_display_tests.rs"]
mod display_tests;

#[cfg(test)]
#[path = "view_palette_tests.rs"]
mod palette_tests;
