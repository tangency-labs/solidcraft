//! The 2D pages of plugin workspaces (capability `page@0.1`): view state of the open design
//! session, kept beside a plugin's panel data and never saved, never an undo step.
//!
//! A page is a set of named layers. A layer is stored once, validated, behind an `Arc`, so the
//! copies of a session that every plugin run makes share the layers instead of copying up to four
//! million points; its items and their grid sit behind `Arc`s of their own, so showing or hiding a
//! layer copies neither. Equality of a stored layer compares generations, not points, because two
//! session copies are compared by their panel packages.
//!
//! Only the running plugin changes its pages ([`set_layer`], [`remove_layer`], [`show_layer`]):
//! the run's scratch session holds the change, and the live session takes it with the run's result,
//! as it takes panel data. Every request is checked whole before anything changes, so a refusal
//! leaves the page as it was.
//!
//! Each item becomes items of the paper scene ([`paper_items`]), which the sheet page of Drawings
//! draws and the paper writers write: the window draws a layer from [`layer_scenes`], and
//! [`picture`] writes the page as SVG or PNG. A hit test ([`hit`]) decides on those exact items,
//! never on what the window drew.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use craft_plugin::page::{self as contract, Item, LineStyle, PageSpec, TextAlign, TextBaseline, TextItem};
use craft_plugin::ui::ColorRole;
use craft_plugin::{HostError, valid_id};
use solidcraft_geom::paper::text::{Font, FontGlyph, TextRun, font_in};
use solidcraft_geom::paper::{self, Dashes, Group, ObjectKind, Scene};
use solidcraft_geom::{Loop2Geom, Seg2Geom};
use solidcraft_io::paper::{PngColour, PngOptions};

use crate::schema::plugin_page::{
    BoundsMm, ItemInfo, LayerInfo, PageInfo, PageLayerRemoved, PageLayerSet, PageLayerShown, PageLayersParams, PageList, PagePicture,
    PagePictureParams, PageRemoveLayerParams, PageSetLayerParams, PageShowLayerParams, PictureFormat,
};
use crate::{EngineError, Result, Session};

fn denied(permission: impl Into<String>) -> EngineError {
    HostError::PermissionDenied { permission: permission.into() }.into()
}

fn invalid(field: impl Into<String>, reason: impl Into<String>) -> EngineError {
    HostError::InvalidInput { field: field.into(), reason: reason.into() }.into()
}

/// A name from a caller, quoted and cut short for a refusal: ids come from an untrusted plugin.
fn quoted(value: &str) -> String {
    match value.chars().count() {
        0..=64 => format!("{value:?}"),
        length => format!("{:?}… ({length} characters)", value.chars().take(64).collect::<String>()),
    }
}

/// One laid out text item: its glyph runs in the built-in font, and that font, holding only the
/// glyphs the runs place.
#[derive(Clone, Debug, PartialEq)]
pub struct PageText {
    pub runs: Vec<TextRun>,
    pub fonts: Vec<Font>,
}

/// One validated item of a layer, with its box in page millimetres.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredItem {
    pub item: Item,
    /// The item's own box: its points, its arc or circle, or its text's runs.
    pub bounds: BoundsMm,
    /// The box grown by half the item's line width, for a stroked item: what a hit test reaches.
    pub reach: BoundsMm,
    /// A text item's runs, laid out once when its layer was set.
    pub text: Option<PageText>,
}

/// One layer of a page, as it was last set.
#[derive(Clone, Debug)]
pub struct StoredLayer {
    pub name: String,
    /// The layer's own role; `None` is the page's ink.
    pub role: Option<ColorRole>,
    pub z: i32,
    pub visible: bool,
    pub pickable: bool,
    /// The items in the order sent.
    pub items: Arc<[StoredItem]>,
    /// The points the items hold.
    pub points: u64,
    /// The box of the items; `None` for an empty layer.
    pub bounds: Option<BoundsMm>,
    /// The items' reach boxes in a uniform grid, for hit tests.
    pub grid: Arc<Grid>,
    /// Counts up each time the layer's items are set or added to, across the page. Showing or
    /// hiding the layer keeps it.
    pub generation: u64,
}

impl PartialEq for StoredLayer {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.generation == other.generation && self.visible == other.visible
    }
}

impl StoredLayer {
    /// The items whose reach box, grown by `band_mm`, holds `point`, in the order sent.
    pub fn near(&self, point: [f64; 2], band_mm: f64) -> Vec<usize> {
        self.grid
            .near(point, band_mm)
            .into_iter()
            .filter(|index| self.items.get(*index).is_some_and(|item| holds(&item.reach, point, band_mm)))
            .collect()
    }
}

/// Whether `bounds` grown by `band` holds `point`.
fn holds(bounds: &BoundsMm, [x, y]: [f64; 2], band: f64) -> bool {
    let [min_x, min_y, max_x, max_y] = *bounds;
    x >= min_x - band && x <= max_x + band && y >= min_y - band && y <= max_y + band
}

/// One page of one plugin.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// The id of the workspace that shows the page.
    pub workspace: String,
    /// The entry that runs when the user picks an item, from the manifest.
    pub on_select: Option<String>,
    /// The layers by name.
    pub layers: BTreeMap<String, Arc<StoredLayer>>,
    /// The generation the next change of any layer takes.
    pub next_generation: u64,
}

impl Page {
    /// An empty page for a declaration.
    pub fn new(spec: &PageSpec) -> Self {
        Self { workspace: spec.workspace.clone(), on_select: spec.on_select.clone(), layers: BTreeMap::new(), next_generation: 1 }
    }
    /// The points the page holds, all layers together.
    pub fn points(&self) -> u64 {
        self.layers.values().map(|layer| layer.points).fold(0u64, u64::saturating_add)
    }
    /// The layers in paint order: by `z`, then by name.
    pub fn painted(&self) -> Vec<&Arc<StoredLayer>> {
        let mut layers: Vec<_> = self.layers.values().collect();
        layers.sort_by(|a, b| a.z.cmp(&b.z).then_with(|| a.name.cmp(&b.name)));
        layers
    }
    /// The box of the visible layers' items; `None` when they draw nothing.
    pub fn bounds(&self) -> Option<BoundsMm> {
        self.layers.values().filter(|layer| layer.visible).filter_map(|layer| layer.bounds).reduce(union)
    }
    /// Forget every layer: the design the page drew for has closed. Generations keep counting, so
    /// a layer set later never takes one an earlier layer had.
    pub fn clear(&mut self) {
        self.layers.clear();
    }
    /// Take the page a workspace hook left on its copy of the session. The layers the hook set or
    /// showed take generations this page has not used, so none of them passes for a layer set here
    /// meanwhile; the layers it left alone keep theirs.
    pub fn adopt(&mut self, update: PageUpdate) {
        let PageUpdate { page, changed } = update;
        let mut next = self.next_generation.max(page.next_generation);
        let mut layers = page.layers;
        for name in &changed {
            if let Some(layer) = layers.get_mut(name) {
                Arc::make_mut(layer).generation = next;
                next = next.saturating_add(1);
            }
        }
        self.layers = layers;
        self.next_generation = next;
    }
    /// The generation for a change; the page's next one counts on from it.
    fn take_generation(&mut self) -> Result<u64> {
        let generation = self.next_generation;
        self.next_generation =
            generation.checked_add(1).ok_or_else(|| EngineError::from(HostError::LimitExceeded { limit: "page layer generations".into() }))?;
        Ok(generation)
    }
}

/// A page as a workspace hook left it, and the layers the hook set or showed on it.
#[derive(Clone, Debug, PartialEq)]
pub struct PageUpdate {
    pub page: Page,
    pub changed: BTreeSet<String>,
}

impl PageUpdate {
    /// What a hook did to a page, which was `before` when the hook started (`None`: not there
    /// yet); `None` when it left the page as it was.
    pub fn of(before: Option<&Page>, after: &Page) -> Option<PageUpdate> {
        if before == Some(after) {
            return None;
        }
        let was = |name: &String| before.and_then(|page| page.layers.get(name));
        let changed = after.layers.iter().filter(|(name, layer)| was(name) != Some(*layer)).map(|(name, _)| name.clone()).collect();
        Some(PageUpdate { page: after.clone(), changed })
    }
}

/// The topmost item at a point: the highest `z`, then the item sent last, of a visible, pickable
/// layer.
#[derive(Clone, Debug, PartialEq)]
pub struct PageHit {
    pub layer: String,
    pub item: String,
}

/// The items whose reach box spans more grid cells than this are kept apart and looked at for
/// every point, so one long item never fills the grid.
const WIDE_CELLS: usize = 4;
/// The most cells along each side of a layer's grid.
const MAX_GRID_SIDE: usize = 256;
/// The smallest cell side, in millimetres, so a layer of one point still divides.
const MIN_CELL_MM: f64 = 1e-6;

/// A layer's item boxes in a uniform grid: about one item a cell, at most 256 cells a side. Each
/// cell lists the items whose box meets it, in the order sent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grid {
    min: [f64; 2],
    cell: [f64; 2],
    side: usize,
    /// Where each cell's items start in `items`, row by row; one more than the cells.
    starts: Vec<u32>,
    items: Vec<u32>,
    /// The items whose box spans more than [`WIDE_CELLS`] cells.
    wide: Vec<u32>,
}

impl Grid {
    /// The grid of `boxes`, by their place in the list.
    pub fn new(boxes: &[BoundsMm]) -> Grid {
        let Some([min_x, min_y, max_x, max_y]) = boxes.iter().copied().reduce(union) else { return Grid::default() };
        let side = ((boxes.len() as f64).sqrt().ceil() as usize).clamp(1, MAX_GRID_SIDE);
        let cell = [((max_x - min_x) / side as f64).max(MIN_CELL_MM), ((max_y - min_y) / side as f64).max(MIN_CELL_MM)];
        let mut grid = Grid { min: [min_x, min_y], cell, side, ..Grid::default() };
        let mut counts = vec![0u32; side * side];
        let mut placed = Vec::with_capacity(boxes.len());
        for (index, bounds) in boxes.iter().enumerate() {
            let Ok(index) = u32::try_from(index) else { break };
            let (columns, rows) = grid.span(bounds, 0.0);
            if columns.len() * rows.len() > WIDE_CELLS {
                grid.wide.push(index);
                continue;
            }
            for row in rows.clone() {
                for column in columns.clone() {
                    if let Some(count) = counts.get_mut(row * side + column) {
                        *count = count.saturating_add(1);
                    }
                }
            }
            placed.push((index, columns, rows));
        }
        let mut start = 0u32;
        grid.starts = Vec::with_capacity(counts.len() + 1);
        for count in &counts {
            grid.starts.push(start);
            start = start.saturating_add(*count);
        }
        grid.starts.push(start);
        grid.items = vec![0; start as usize];
        let mut next = grid.starts.clone();
        for (index, columns, rows) in placed {
            for row in rows {
                for column in columns.clone() {
                    if let Some(at) = next.get_mut(row * side + column)
                        && let Some(slot) = grid.items.get_mut(*at as usize)
                    {
                        *slot = index;
                        *at = at.saturating_add(1);
                    }
                }
            }
        }
        grid
    }

    /// The cell along `axis` (0 for x, 1 for y) that holds `value`, clamped to the grid.
    fn cell_of(&self, value: f64, axis: usize) -> usize {
        let (min, cell) = (self.min.get(axis).copied().unwrap_or(0.0), self.cell.get(axis).copied().unwrap_or(1.0));
        (((value - min) / cell).floor().max(0.0) as usize).min(self.side.saturating_sub(1))
    }

    /// The columns and rows a box grown by `band` meets, clamped to the grid.
    fn span(&self, bounds: &BoundsMm, band: f64) -> (std::ops::Range<usize>, std::ops::Range<usize>) {
        let [min_x, min_y, max_x, max_y] = *bounds;
        let columns = self.cell_of(min_x - band, 0)..self.cell_of(max_x + band, 0) + 1;
        let rows = self.cell_of(min_y - band, 1)..self.cell_of(max_y + band, 1) + 1;
        (columns, rows)
    }

    /// The items whose box may hold `point` within `band`: each once, in the order sent.
    pub fn near(&self, point: [f64; 2], band: f64) -> Vec<usize> {
        if self.side == 0 || !point.iter().all(|value| value.is_finite()) || !(band.is_finite() && band >= 0.0) {
            return Vec::new();
        }
        let mut found: BTreeSet<u32> = self.wide.iter().copied().collect();
        let ([x, y], [min_x, min_y], [cell_x, cell_y]) = (point, self.min, self.cell);
        let side = self.side as f64;
        let outside = x + band < min_x || y + band < min_y || x - band > min_x + cell_x * side || y - band > min_y + cell_y * side;
        if !outside {
            let (columns, rows) = self.span(&[x, y, x, y], band);
            for row in rows {
                for column in columns.clone() {
                    let cell = row * self.side + column;
                    let (Some(start), Some(end)) = (self.starts.get(cell), self.starts.get(cell + 1)) else { continue };
                    found.extend(self.items.get(*start as usize..*end as usize).unwrap_or_default());
                }
            }
        }
        found.into_iter().map(|index| index as usize).collect()
    }

    /// The items whose box may meet `bounds`: each once, in the order sent.
    pub fn meeting(&self, bounds: &BoundsMm) -> Vec<usize> {
        if self.side == 0 || !bounds.iter().all(|value| value.is_finite()) {
            return Vec::new();
        }
        let mut found: BTreeSet<u32> = self.wide.iter().copied().collect();
        let (columns, rows) = self.span(bounds, 0.0);
        for row in rows {
            for column in columns.clone() {
                let cell = row * self.side + column;
                let (Some(start), Some(end)) = (self.starts.get(cell), self.starts.get(cell + 1)) else { continue };
                found.extend(self.items.get(*start as usize..*end as usize).unwrap_or_default());
            }
        }
        found.into_iter().map(|index| index as usize).collect()
    }
}

/// Whether two boxes share a point.
fn meets(a: &BoundsMm, b: &BoundsMm) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

/// A fill as its outline: each loop of the region as a closed line `width_mm` wide. Other items are
/// left as they are.
fn outlined(item: paper::Item, width_mm: f64) -> Vec<paper::Item> {
    match item {
        paper::Item::Fill { region } => region
            .loops()
            .filter(|ring| !ring.segs.is_empty())
            .map(|ring| paper::Item::Stroke { path: ring.segs.clone(), closed: true, width_mm, pattern: None })
            .collect(),
        other => vec![other],
    }
}

fn union(a: BoundsMm, b: BoundsMm) -> BoundsMm {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

fn grown([min_x, min_y, max_x, max_y]: BoundsMm, by: f64) -> BoundsMm {
    [min_x - by, min_y - by, max_x + by, max_y + by]
}

/// The box of some points; `None` for none.
fn boxed(points: impl IntoIterator<Item = [f64; 2]>) -> Option<BoundsMm> {
    points.into_iter().map(|[x, y]| [x, y, x, y]).reduce(union)
}

/// The points of flat `[x0, y0, x1, y1, ...]` lists.
fn pairs<'a>(lists: impl IntoIterator<Item = &'a [f64]>) -> impl Iterator<Item = [f64; 2]> {
    lists.into_iter().flat_map(|numbers| numbers.as_chunks::<2>().0.iter().copied())
}

/// The box of an arc: its two ends and each quarter turn it passes, where it reaches furthest
/// along an axis.
fn arc_box([cx, cy]: [f64; 2], radius: f64, start_deg: f64, sweep_deg: f64) -> Option<BoundsMm> {
    let start = start_deg.rem_euclid(360.0);
    let (from, to) = if sweep_deg < 0.0 { (start + sweep_deg, start) } else { (start, start + sweep_deg) };
    let at = |degrees: f64| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        [cx + radius * cos, cy + radius * sin]
    };
    // `from` and `to` lie within -360 and 720 degrees, so at most five quarter turns fall between.
    let quarters = ((from / 90.0).ceil() as i64..=(to / 90.0).floor() as i64).take(5).map(|quarter| match quarter.rem_euclid(4) {
        0 => [cx + radius, cy],
        1 => [cx, cy + radius],
        2 => [cx - radius, cy],
        _ => [cx, cy - radius],
    });
    boxed([at(from), at(to)].into_iter().chain(quarters))
}

/// The box of a laid out text: each run from its start to its reach along its baseline, from the
/// font's descent to its ascent across it, turned with the run.
fn text_box(text: &PageText) -> Option<BoundsMm> {
    let corners = text.runs.iter().flat_map(|run| {
        let (ascent, descent) = font_in(&text.fonts, &run.font).map_or((0, 0), |font| (font.metrics.ascent, font.metrics.descent));
        let across = [f64::from(ascent) * run.scale, f64::from(descent) * run.scale];
        let along = [run.glyphs.iter().map(|glyph| glyph.x).fold(0.0, f64::min), run.reach()];
        let (sin, cos) = run.angle.sin_cos();
        let (x, y) = (run.origin.x, run.origin.y);
        along.into_iter().flat_map(move |a| across.into_iter().map(move |c| [x + a * cos - c * sin, y + a * sin + c * cos]))
    });
    boxed(corners)
}

/// Lay out a text item in the built-in font, as sketch's paper text sets text, with no installed
/// font searched: the result is the same on every machine and in the browser. A character the
/// built-in font has no glyph for refuses the item by name.
fn lay_text(index: usize, text: &TextItem) -> Result<PageText> {
    let field = format!("items.{index}.text");
    let refuse = |reason: String| invalid(&field, format!("item {}: {reason}", quoted(&text.id)));
    let characters = text.text.chars().count();
    if characters > solidcraft_sketch::MAX_TEXT_CHARS {
        let most = solidcraft_sketch::MAX_TEXT_CHARS;
        return Err(HostError::LimitExceeded {
            limit: format!("text: item {} asks for {characters} characters, at most {most} characters", quoted(&text.id)),
        }
        .into());
    }
    let font = solidcraft_sketch::font_data(None).map_err(|error| refuse(error.to_string()))?;
    let align = match text.align.unwrap_or_default() {
        TextAlign::Left => solidcraft_sketch::TextAlign::Left,
        TextAlign::Center => solidcraft_sketch::TextAlign::Center,
        TextAlign::Right => solidcraft_sketch::TextAlign::Right,
    };
    let style = solidcraft_sketch::TextStyle { align, ..solidcraft_sketch::TextStyle::default() };
    let metrics = solidcraft_sketch::TextMetrics::new(&font, &style).map_err(|error| refuse(error.to_string()))?;
    let mut missing = metrics.missing(&text.text);
    missing.sort_unstable();
    missing.dedup();
    if !missing.is_empty() {
        let named: Vec<String> = missing.iter().take(16).map(|ch| format!("{ch:?} (U+{:04X})", u32::from(*ch))).collect();
        let more = match missing.len().saturating_sub(16) {
            0 => String::new(),
            more => format!(" and {more} more"),
        };
        return Err(refuse(format!("the built-in font has no glyph for {}{more}", named.join(", "))));
    }
    let height = text.height_mm;
    // How far up the baseline sits from the anchor: at it, under the capitals' tops, under their
    // middle, or over the descenders' bottom.
    let lift = match text.baseline.unwrap_or_default() {
        TextBaseline::Baseline => 0.0,
        TextBaseline::Top => -height,
        TextBaseline::Middle => -height / 2.0,
        TextBaseline::Bottom => metrics.descent(height).map_err(|error| refuse(error.to_string()))?,
    };
    let angle = text.angle_deg.unwrap_or(0.0).to_radians();
    let (sin, cos) = angle.sin_cos();
    let [x, y] = text.at;
    let at = [x - lift * sin, y + lift * cos];
    let set =
        solidcraft_sketch::paper_text_in(&[], &text.text, None, "en", at.into(), height, angle, &style).map_err(|error| refuse(error.to_string()))?;
    let (runs, fonts) = set.ok_or_else(|| refuse("sets no glyph".into()))?;
    // What the window draws and `page.picture` writes is a paper scene: a text it would refuse
    // (a glyph further along its line than paper reaches) is refused here, by name.
    let mut scene =
        Scene::new([1.0, 1.0].into(), vec![Group { object: 0, kind: ITEM_KIND, items: runs.iter().cloned().map(paper::Item::Text).collect() }]);
    scene.add_fonts(fonts.iter().cloned());
    scene.validate().map_err(|error| refuse(format!("can't be drawn: {error}")))?;
    Ok(PageText { runs, fonts })
}

/// One item stored with its boxes and, for a text, its runs.
fn stored(index: usize, item: &Item) -> Result<StoredItem> {
    let width = |width_mm: Option<f64>| width_mm.unwrap_or(contract::DEFAULT_WIDTH_MM);
    let (bounds, line, text) = match item {
        Item::Polyline(polyline) => (boxed(pairs([polyline.points.as_slice()])), Some(width(polyline.width_mm)), None),
        Item::Arc(arc) => (arc_box(arc.center, arc.radius, arc.start_deg, arc.sweep_deg), Some(width(arc.width_mm)), None),
        Item::Circle(circle) => {
            let [cx, cy] = circle.center;
            let line = (!circle.fill.unwrap_or(false)).then(|| width(circle.width_mm));
            (Some([cx - circle.radius, cy - circle.radius, cx + circle.radius, cy + circle.radius]), line, None)
        }
        Item::Polygon(polygon) => {
            let loops = std::iter::once(polygon.outline.as_slice()).chain(polygon.holes.iter().map(Vec::as_slice));
            (boxed(pairs(loops)), (!polygon.fill.unwrap_or(true)).then(|| width(polygon.width_mm)), None)
        }
        Item::Text(item) => {
            let text = lay_text(index, item)?;
            (text_box(&text), None, Some(text))
        }
    };
    let bounds = bounds.ok_or_else(|| invalid(format!("items.{index}"), format!("item {} has no extent", quoted(item.id()))))?;
    Ok(StoredItem { item: item.clone(), bounds, reach: grown(bounds, line.map_or(0.0, |width| width / 2.0)), text })
}

/// What a layer is set with, besides its items: its role, `z`, and whether it is visible and
/// pickable.
type Settings = (Option<ColorRole>, i32, bool, bool);

/// A layer of `items`, with its count of points, its box and its grid.
fn layer(name: &str, (role, z, visible, pickable): Settings, items: Vec<StoredItem>, generation: u64) -> StoredLayer {
    let points = items.iter().map(|item| item.item.points()).fold(0u64, u64::saturating_add);
    let bounds = items.iter().map(|item| item.bounds).reduce(union);
    let reach: Vec<BoundsMm> = items.iter().map(|item| item.reach).collect();
    StoredLayer {
        name: name.to_string(),
        role,
        z,
        visible,
        pickable,
        items: items.into(),
        points,
        bounds,
        grid: Arc::new(Grid::new(&reach)),
        generation,
    }
}

/// The plugin whose run is under way: the only one that changes pages, and only its own.
fn writer(s: &Session) -> Result<String> {
    s.plugin_state.ui_caller.clone().ok_or_else(|| denied("page: only from a plugin's own run (plugin.run), which changes that plugin's pages"))
}

/// The page `page` of `plugin`, which must declare it.
fn own_page<'a>(s: &'a mut Session, plugin: &str, page: &str) -> Result<&'a mut Page> {
    s.plugin_state
        .panels
        .get_mut(plugin)
        .and_then(|package| package.pages.get_mut(page))
        .ok_or_else(|| denied(format!("page: not a page of this plugin: {}", quoted(page))))
}

/// The plugin a read is for: the caller's own inside a plugin's run, else the one named.
pub(crate) fn reader(s: &Session, cmd: &str, named: Option<&str>) -> Result<String> {
    match (&s.plugin_state.ui_caller, named) {
        (Some(caller), Some(id)) if id != caller => Err(denied(format!("page: a plugin reads only its own pages, not those of {}", quoted(id)))),
        (Some(caller), _) => Ok(caller.clone()),
        (None, Some(id)) if valid_id(id) => Ok(id.to_string()),
        (None, Some(_)) => Err(crate::params::bad(cmd, "`plugin` must be a plugin id")),
        (None, None) => Err(crate::params::bad(cmd, "`plugin` is required outside a plugin's run: the id of the plugin whose pages to read")),
    }
}

/// Check a page or layer id a writer is given.
fn check_id(field: &str, what: &str, id: &str) -> Result<()> {
    match valid_id(id) {
        true => Ok(()),
        false => Err(invalid(
            field,
            format!("{what} {} is not a valid id: use 1 to 64 lowercase letters, digits and dashes, not starting or ending with a dash", quoted(id)),
        )),
    }
}

/// `page.set_layer`: replace one layer of a page of the calling plugin, or add items to it.
pub fn set_layer(s: &mut Session, request: &PageSetLayerParams) -> Result<PageLayerSet> {
    let plugin = writer(s)?;
    request.validate()?;
    let page = own_page(s, &plugin, &request.page)?;
    let old = page.layers.get(&request.name);
    let (kept, settings): (&[StoredItem], Settings) = match (request.append == Some(true), old) {
        (true, Some(old)) => (old.items.as_ref(), (old.role, old.z, old.visible, old.pickable)),
        (true, None) => {
            return Err(invalid(
                "append",
                format!("page {} has no layer {} to add items to: set it first, without append", quoted(&request.page), quoted(&request.name)),
            ));
        }
        (false, _) => (&[], (request.role, request.z.unwrap_or(0), request.visible.unwrap_or(true), request.pickable.unwrap_or(true))),
    };
    contract::check_layer_count(&request.page, page.layers.len() + usize::from(old.is_none()))?;
    contract::check_layer_items(&request.name, kept.len().saturating_add(request.items.len()))?;
    let kept_points = kept.iter().map(|item| item.item.points()).fold(0u64, u64::saturating_add);
    let others = page.points().saturating_sub(old.map_or(0, |layer| layer.points));
    contract::check_page_points(&request.page, others.saturating_add(kept_points).saturating_add(request.points()))?;
    let held: BTreeSet<&str> = kept.iter().map(|item| item.item.id()).collect();
    if let Some((index, item)) = request.items.iter().enumerate().find(|(_, item)| held.contains(item.id())) {
        return Err(invalid(
            format!("items.{index}.id"),
            format!("item {} is already in layer {}: an added item needs an id of its own", quoted(item.id()), quoted(&request.name)),
        ));
    }
    let mut items = Vec::new();
    items
        .try_reserve_exact(kept.len().saturating_add(request.items.len()))
        .map_err(|_| HostError::LimitExceeded { limit: format!("memory: layer {} does not fit in memory", quoted(&request.name)) })?;
    items.extend_from_slice(kept);
    for (index, item) in request.items.iter().enumerate() {
        items.push(stored(index, item)?);
    }
    let generation = page.take_generation()?;
    let stored = layer(&request.name, settings, items, generation);
    let reply =
        PageLayerSet { page: request.page.clone(), name: request.name.clone(), items: stored.items.len() as u64, points: stored.points, generation };
    page.layers.insert(request.name.clone(), Arc::new(stored));
    Ok(reply)
}

/// `page.remove_layer`.
pub fn remove_layer(s: &mut Session, request: &PageRemoveLayerParams) -> Result<PageLayerRemoved> {
    let plugin = writer(s)?;
    check_id("page", "page", &request.page)?;
    check_id("name", "layer", &request.name)?;
    let removed = own_page(s, &plugin, &request.page)?.layers.remove(&request.name).is_some();
    Ok(PageLayerRemoved { page: request.page.clone(), name: request.name.clone(), removed })
}

/// `page.show_layer`.
pub fn show_layer(s: &mut Session, request: &PageShowLayerParams) -> Result<PageLayerShown> {
    let plugin = writer(s)?;
    check_id("page", "page", &request.page)?;
    check_id("name", "layer", &request.name)?;
    let page = own_page(s, &plugin, &request.page)?;
    let layer = page
        .layers
        .get_mut(&request.name)
        .ok_or_else(|| invalid("name", format!("page {} has no layer {}", quoted(&request.page), quoted(&request.name))))?;
    if layer.visible != request.visible {
        Arc::make_mut(layer).visible = request.visible;
    }
    Ok(PageLayerShown { page: request.page.clone(), name: request.name.clone(), visible: request.visible })
}

fn layer_info(layer: &StoredLayer) -> LayerInfo {
    LayerInfo {
        name: layer.name.clone(),
        role: layer.role,
        z: layer.z,
        visible: layer.visible,
        pickable: layer.pickable,
        items: layer.items.len() as u64,
        points: layer.points,
        bounds_mm: layer.bounds,
        generation: layer.generation,
    }
}

fn item_info(item: &StoredItem) -> ItemInfo {
    ItemInfo { id: item.item.id().to_string(), kind: item.item.kind(), label: item.item.label().map(str::to_string), bounds_mm: item.bounds }
}

/// `page.layers`: pages and layers, and with `items` the items of one layer.
pub fn list(s: &Session, request: &PageLayersParams) -> Result<PageList> {
    const CMD: &str = "page.layers";
    let plugin = reader(s, CMD, request.plugin.as_deref())?;
    let limit = match request.limit.map(|limit| limit as usize) {
        None => contract::DEFAULT_LISTED_ITEMS,
        Some(limit @ 1..=contract::MAX_LISTED_ITEMS) => limit,
        Some(limit) => return Err(crate::params::bad(CMD, format!("`limit` must be 1 to {}, not {limit}", contract::MAX_LISTED_ITEMS))),
    };
    let items = request.items == Some(true);
    if items && request.layer.is_none() {
        return Err(crate::params::bad(CMD, "`items` lists the items of one layer: name it in `layer`"));
    }
    if request.after.is_some() && !items {
        return Err(crate::params::bad(CMD, "`after` continues a list of items: ask with `items: true`"));
    }
    let package = s.plugin_state.panels.get(&plugin).filter(|_| !s.disabled_plugins.contains(&plugin));
    let mut pages: Vec<(&String, &Page)> = package.map(|package| package.pages.iter().collect()).unwrap_or_default();
    if let Some(wanted) = &request.page {
        pages.retain(|(id, _)| *id == wanted);
        if pages.is_empty() {
            return Err(crate::params::bad(CMD, format!("plugin {} has no page {} in this session", quoted(&plugin), quoted(wanted))));
        }
    }
    if let Some(wanted) = &request.layer
        && !pages.iter().any(|(_, page)| page.layers.contains_key(wanted))
    {
        return Err(crate::params::bad(CMD, format!("no page of plugin {} has a layer {}", quoted(&plugin), quoted(wanted))));
    }
    let shown = s.plugin_state.shown_page.as_ref();
    let mut listed = Vec::new();
    for (id, page) in pages {
        let layers: Vec<&Arc<StoredLayer>> =
            page.painted().into_iter().filter(|layer| request.layer.as_ref().is_none_or(|wanted| *wanted == layer.name)).collect();
        if request.layer.is_some() && layers.is_empty() {
            continue;
        }
        let (mut list, mut more) = (None, false);
        if let (true, Some(layer)) = (items, layers.first()) {
            let start = match &request.after {
                None => 0,
                Some(after) => layer
                    .items
                    .iter()
                    .position(|item| item.item.id() == after)
                    .map(|at| at + 1)
                    .ok_or_else(|| crate::params::bad(CMD, format!("layer {} has no item {}", quoted(&layer.name), quoted(after))))?,
            };
            let rest = layer.items.get(start..).unwrap_or_default();
            more = rest.len() > limit;
            list = Some(rest.iter().take(limit).map(item_info).collect());
        }
        listed.push(PageInfo {
            plugin: plugin.clone(),
            page: id.clone(),
            workspace: page.workspace.clone(),
            shown: shown.is_some_and(|(shown_plugin, shown_page)| *shown_plugin == plugin && shown_page == id),
            bounds_mm: page.bounds(),
            points: page.points(),
            layers: layers.into_iter().map(|layer| layer_info(layer)).collect(),
            list,
            more,
        });
    }
    Ok(PageList { pages: listed })
}

/// What kind of object a page item's group is in a paper scene: a page item is drawn as a sheet's
/// own sketch curves are, and DXF and PDF writers would put it on that layer.
const ITEM_KIND: ObjectKind = ObjectKind::Sketch;
/// The thinnest line a page item is drawn with, in millimetres on paper: a line is above 0 wide,
/// and one this thin is drawn a pixel wide anyway.
const THINNEST_LINE_MM: f64 = 1e-6;
/// The smallest radius and sweep a piece is drawn with; below it the paper scene would refuse the
/// piece, and the item is drawn as a dot.
const SMALLEST_PIECE: f64 = 1e-9;
/// The margin round a page's picture, in millimetres on paper.
const PICTURE_MARGIN_MM: f64 = 5.0;
/// The longest path `page.picture` writes to, in bytes.
const MAX_PATH_BYTES: usize = 4096;

/// Where page millimetres land in a paper scene: moved so `origin` is at the scene's lower-left
/// corner, then scaled by `scale`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub origin: [f64; 2],
    pub scale: f64,
}

impl Placement {
    /// Page millimetres as they are: what the window draws and hit tests.
    pub const PAGE: Placement = Placement { origin: [0.0, 0.0], scale: 1.0 };

    fn at(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        let [left, bottom] = self.origin;
        [(x - left) * self.scale, (y - bottom) * self.scale]
    }
}

/// A line's dash pattern by its style, fixed and scaled with the line: a dash of 6 widths and a gap
/// of 3, or a dot every 2 widths. A line that would need more dashes than a paper scene takes is
/// drawn solid; at that width the dashes would not show.
fn styled(stroke: Option<paper::Item>, style: Option<LineStyle>, width_mm: f64) -> Option<paper::Item> {
    let mut stroke = stroke?;
    let lengths_mm = match style.unwrap_or_default() {
        LineStyle::Solid => return Some(stroke),
        LineStyle::Dashed => vec![6.0 * width_mm, 3.0 * width_mm],
        LineStyle::Dotted => vec![width_mm, width_mm],
    };
    if let paper::Item::Stroke { path, pattern, .. } = &mut stroke {
        let length: f64 = path.iter().map(Seg2Geom::length).sum();
        let period: f64 = lengths_mm.iter().sum();
        if length / period <= paper::MAX_DASHES {
            *pattern = Some(Dashes { lengths_mm, phase_mm: 0.0 });
        }
    }
    Some(stroke)
}

/// One item of a layer as items of a paper scene, placed by `at`: a polyline, an arc or an
/// outlined circle or polygon as strokes, a filled circle or polygon as an even-odd fill, a text as
/// its runs. A stroke with no length is a dot as wide as the line, as a round capped line of no
/// length is; a filled polygon whose loops enclose nothing draws nothing.
pub fn paper_items(stored: &StoredItem, at: Placement) -> Vec<paper::Item> {
    let wide = |width_mm: Option<f64>| (width_mm.unwrap_or(contract::DEFAULT_WIDTH_MM) * at.scale).clamp(THINNEST_LINE_MM, paper::MAX_LINE_MM);
    let dot = |point: [f64; 2], width_mm: f64| paper::Item::disc(at.at(point).into(), width_mm / 2.0);
    let first = |numbers: &[f64]| pairs([numbers]).next();
    match &stored.item {
        Item::Polyline(line) => {
            let width = wide(line.width_mm);
            let points = pairs([line.points.as_slice()]).map(|point| at.at(point).into());
            let stroke = styled(paper::Item::polyline(points, line.closed.unwrap_or(false), width, None), line.style, width);
            stroke.or_else(|| first(&line.points).map(|point| dot(point, width))).into_iter().collect()
        }
        Item::Arc(arc) => {
            let width = wide(arc.width_mm);
            let (start, sweep) = (arc.start_deg.rem_euclid(360.0).to_radians(), arc.sweep_deg.to_radians());
            if arc.radius * at.scale < SMALLEST_PIECE || sweep.abs() < SMALLEST_PIECE {
                let (sin, cos) = start.sin_cos();
                let [x, y] = arc.center;
                return vec![dot([x + arc.radius * cos, y + arc.radius * sin], width)];
            }
            let stroke = paper::Item::arc(at.at(arc.center).into(), arc.radius * at.scale, start, sweep, width, None);
            styled(Some(stroke), arc.style, width).into_iter().collect()
        }
        Item::Circle(circle) => {
            let radius = circle.radius * at.scale;
            if circle.fill.unwrap_or(false) {
                return vec![paper::Item::disc(at.at(circle.center).into(), radius.max(SMALLEST_PIECE))];
            }
            let width = wide(circle.width_mm);
            if radius < SMALLEST_PIECE {
                return vec![dot(circle.center, width)];
            }
            let stroke = paper::Item::arc(at.at(circle.center).into(), radius, 0.0, std::f64::consts::TAU, width, None);
            styled(Some(stroke), circle.style, width).into_iter().collect()
        }
        Item::Polygon(polygon) => {
            let loops = std::iter::once(polygon.outline.as_slice()).chain(polygon.holes.iter().map(Vec::as_slice));
            if polygon.fill.unwrap_or(true) {
                let rings = loops.map(|numbers| pairs([numbers]).map(|point| at.at(point).into()));
                return paper::Item::polygons(rings).into_iter().collect();
            }
            let width = wide(polygon.width_mm);
            loops
                .filter_map(|numbers| {
                    let points = pairs([numbers]).map(|point| at.at(point).into());
                    let stroke = styled(paper::Item::polyline(points, true, width, None), polygon.style, width);
                    stroke.or_else(|| first(numbers).map(|point| dot(point, width)))
                })
                .collect()
        }
        Item::Text(_) => {
            let runs = stored.text.as_ref().map(|text| text.runs.as_slice()).unwrap_or_default();
            runs.iter()
                .map(|run| {
                    let mut run = run.clone();
                    if at != Placement::PAGE {
                        run.origin = at.at([run.origin.x, run.origin.y]).into();
                        run.scale *= at.scale;
                        for glyph in &mut run.glyphs {
                            glyph.x *= at.scale;
                            glyph.rise *= at.scale;
                            glyph.advance *= at.scale;
                        }
                    }
                    paper::Item::Text(run)
                })
                .collect()
        }
    }
}

/// The fonts a stored item's text uses; none for other kinds.
fn fonts_of(stored: &StoredItem) -> &[Font] {
    stored.text.as_ref().map(|text| text.fonts.as_slice()).unwrap_or_default()
}

/// The records a glyph of a font counts toward a paper scene's: itself, and each loop with its
/// pieces.
fn glyph_records(glyph: &FontGlyph) -> usize {
    glyph.outline.iter().fold(1usize, |n, ring| n.saturating_add(1).saturating_add(ring.segs.len()))
}

/// The fonts a paper scene's table holds so far, by id, and the glyphs of each: what counts toward
/// the scene's records once, however many runs use it.
#[derive(Default)]
struct Tally {
    records: usize,
    glyphs: BTreeMap<[u8; 32], BTreeSet<u16>>,
}

impl Tally {
    /// The records `group` adds, with the fonts and glyphs of `fonts` the table does not hold yet.
    fn adds(&self, group: &Group, fonts: &[Font]) -> usize {
        let font = |font: &Font| {
            let held = self.glyphs.get(&font.id);
            let glyphs = font.glyphs.iter().filter(|(id, _)| held.is_none_or(|held| !held.contains(id)));
            glyphs.map(|(_, glyph)| glyph_records(glyph)).fold(usize::from(held.is_none()), usize::saturating_add)
        };
        fonts.iter().map(font).fold(group.records(), usize::saturating_add)
    }
    fn take(&mut self, records: usize, fonts: &[Font]) {
        self.records = self.records.saturating_add(records);
        for font in fonts {
            self.glyphs.entry(font.id).or_default().extend(font.glyphs.keys().copied());
        }
    }
}

/// A run of a layer's items drawn in one colour role, as one paper scene for the window: one group
/// per item, the item's place in its layer as the group's object, in the order sent.
#[derive(Clone, Debug, PartialEq)]
pub struct LayerScene {
    /// The role of these items: their own, else the layer's; `None` is the page's ink.
    pub role: Option<ColorRole>,
    /// A page has no sheet: the scene's size only satisfies the scene's check, and its items lie
    /// where the page has them.
    pub scene: Scene,
}

/// A layer as paper scenes, in paint order: a new scene starts where the items' colour role changes
/// and where the next item would take a scene past [`paper::MAX_RECORDS`].
pub fn layer_scenes(layer: &StoredLayer) -> Vec<LayerScene> {
    let mut scenes: Vec<LayerScene> = Vec::new();
    let mut tally = Tally::default();
    for (index, stored) in layer.items.iter().enumerate() {
        let role = stored.item.role().or(layer.role);
        let group = Group { object: index as u64, kind: ITEM_KIND, items: paper_items(stored, Placement::PAGE) };
        let fonts = fonts_of(stored);
        let fits =
            |last: &LayerScene, tally: &Tally| last.role == role && tally.records.saturating_add(tally.adds(&group, fonts)) <= paper::MAX_RECORDS;
        if !scenes.last().is_some_and(|last| fits(last, &tally)) {
            scenes.push(LayerScene { role, scene: Scene::new([1.0, 1.0].into(), Vec::new()) });
            tally = Tally::default();
        }
        let records = tally.adds(&group, fonts);
        tally.take(records, fonts);
        if let Some(last) = scenes.last_mut() {
            last.scene.groups.push(group);
            last.scene.add_fonts(fonts.iter().cloned());
        }
    }
    scenes
}

/// The page `page` of `plugin` as the session holds it, unless the plugin is turned off.
fn page_of<'a>(s: &'a Session, plugin: &str, page: &str) -> Option<&'a Page> {
    s.plugin_state.panels.get(plugin).filter(|_| !s.disabled_plugins.contains(plugin)).and_then(|package| package.pages.get(page))
}

fn no_page(plugin: &str, page: &str) -> String {
    format!("plugin {} has no page {} in this session", quoted(plugin), quoted(page))
}

/// `page.picture`: the visible layers of a page, or the named ones, in paint order, as one SVG or
/// greyscale PNG framed to their boxes with a 5 mm margin. A page larger than a paper scene's
/// longest side is drawn smaller to fit, by the reply's `scale`. A fill that something painted
/// later reaches into is pictured as its outline, so the one ink does not hide what lies on it.
pub fn picture(s: &Session, request: &PagePictureParams) -> Result<PagePicture> {
    const CMD: &str = "page.picture";
    let bad = |reason: String| crate::params::bad(CMD, reason);
    let plugin = reader(s, CMD, request.plugin.as_deref())?;
    let page = page_of(s, &plugin, &request.page).ok_or_else(|| bad(no_page(&plugin, &request.page)))?;
    let format = request.format.unwrap_or_default();
    let png = match (format, request.dpi) {
        (PictureFormat::Svg, Some(_)) => return Err(bad("`dpi` is for png only".into())),
        (PictureFormat::Svg, None) => None,
        (PictureFormat::Png, None) => Some(PngOptions { colour: PngColour::Grey, ..PngOptions::default() }),
        (PictureFormat::Png, Some(dpi @ contract::MIN_PICTURE_DPI..=contract::MAX_PICTURE_DPI)) => {
            Some(PngOptions { dpi: f64::from(dpi), colour: PngColour::Grey })
        }
        (PictureFormat::Png, Some(dpi)) => {
            return Err(bad(format!("`dpi` must be {} to {}, not {dpi}", contract::MIN_PICTURE_DPI, contract::MAX_PICTURE_DPI)));
        }
    };
    let extension = match format {
        PictureFormat::Svg => "svg",
        PictureFormat::Png => "png",
    };
    match &request.path {
        None if png.is_some() => return Err(bad("a PNG is written to a file: give `path`".into())),
        None => {}
        Some(path) => {
            let named = Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case(extension));
            if path.len() > MAX_PATH_BYTES || !named {
                return Err(bad(format!("`path` must be a .{extension} file")));
            }
            solidcraft_io::vfs::check(path).map_err(|e| EngineError::Other(e.to_string()))?;
        }
    }
    let painted = page.painted();
    let layers: Vec<&Arc<StoredLayer>> = match &request.layers {
        None => painted.into_iter().filter(|layer| layer.visible).collect(),
        Some(names) => {
            if let Some(missing) = names.iter().find(|name| !page.layers.contains_key(*name)) {
                return Err(bad(format!("page {} has no layer {}", quoted(&request.page), quoted(missing))));
            }
            painted.into_iter().filter(|layer| names.contains(&layer.name)).collect()
        }
    };
    let Some([min_x, min_y, max_x, max_y]) = layers.iter().flat_map(|layer| layer.items.iter().map(|item| item.reach)).reduce(union) else {
        return Err(bad(format!("page {} has nothing to picture: no item on the layers asked for", quoted(&request.page))));
    };
    let side = (max_x - min_x).max(max_y - min_y);
    let room = paper::MAX_SIDE_MM - 2.0 * PICTURE_MARGIN_MM;
    let scale = if side > room { room / side } else { 1.0 };
    let at = Placement { origin: [min_x - PICTURE_MARGIN_MM / scale, min_y - PICTURE_MARGIN_MM / scale], scale };
    let size = [max_x - min_x, max_y - min_y].map(|length| (length * scale + 2.0 * PICTURE_MARGIN_MM).min(paper::MAX_SIDE_MM));

    let mut groups = Vec::new();
    let mut fonts: Vec<Font> = Vec::new();
    let mut tally = Tally::default();
    let mut counts = Vec::with_capacity(layers.len());
    for layer in &layers {
        let mut count = 0usize;
        for stored in layer.items.iter() {
            let group = Group { object: groups.len() as u64, kind: ITEM_KIND, items: paper_items(stored, at) };
            let records = tally.adds(&group, fonts_of(stored));
            tally.take(records, fonts_of(stored));
            count = count.saturating_add(records);
            if tally.records <= paper::MAX_RECORDS {
                groups.push(group);
                fonts.extend(fonts_of(stored).iter().cloned());
            }
        }
        counts.push(format!("{} {count}", quoted(&layer.name)));
    }
    if tally.records > paper::MAX_RECORDS {
        let (records, most, layers) = (tally.records, paper::MAX_RECORDS, counts.join(", "));
        return Err(HostError::LimitExceeded {
            limit: format!("paper records: page {} asks for {records}, at most {most}; picture fewer layers ({layers})", quoted(&request.page)),
        }
        .into());
    }
    // A picture has one ink, so a fill would hide whatever is painted over it: a fill that an item
    // painted after it reaches into is pictured as its outline, a line as wide as the default.
    let boxes: Vec<BoundsMm> = layers.iter().flat_map(|layer| layer.items.iter().map(|item| item.reach)).collect();
    let grid = Grid::new(&boxes);
    let hair = (contract::DEFAULT_WIDTH_MM * scale).clamp(THINNEST_LINE_MM, paper::MAX_LINE_MM);
    for (index, group) in groups.iter_mut().enumerate() {
        let Some(own) = boxes.get(index) else { continue };
        if !group.items.iter().any(|item| matches!(item, paper::Item::Fill { .. })) {
            continue;
        }
        if grid.meeting(own).into_iter().any(|later| later > index && boxes.get(later).is_some_and(|other| meets(own, other))) {
            group.items = std::mem::take(&mut group.items).into_iter().flat_map(|item| outlined(item, hair)).collect();
        }
    }
    let mut scene = Scene::new(size.into(), groups);
    scene.add_fonts(fonts);
    let prepared = scene.prepare().map_err(|e| bad(e.to_string()))?;
    let (document, pixels) = match png {
        None => (
            solidcraft_io::paper::paper_svg(&prepared, &paper::NoPictures, solidcraft_doc::drawing::DEFAULT_DPI).map_err(|e| bad(e.to_string()))?.0,
            None,
        ),
        Some(options) => {
            let mut bytes = Vec::new();
            let written = solidcraft_io::paper::paper_png(&prepared, options, &paper::NoPictures, &mut bytes).map_err(|e| bad(e.to_string()))?;
            (bytes, Some(written.pixels))
        }
    };
    let bytes = document.len() as u64;
    let (path, svg) = match &request.path {
        Some(path) => {
            // Checked again just before writing, as `drawing.export` does.
            solidcraft_io::vfs::check(path).map_err(|e| EngineError::Other(e.to_string()))?;
            solidcraft_io::write_atomic(Path::new(path), &document, false).map_err(|e| EngineError::Other(e.to_string()))?;
            (Some(path.clone()), None)
        }
        None if document.len() > solidcraft_io::MAX_DRAWING_BYTES => {
            return Err(bad(format!("over {} MiB for the reply: give a path", solidcraft_io::MAX_DRAWING_BYTES >> 20)));
        }
        None => (None, Some(String::from_utf8(document).map_err(|e| EngineError::Other(e.to_string()))?)),
    };
    Ok(PagePicture {
        plugin,
        page: request.page.clone(),
        format,
        bytes,
        size_mm: size,
        scale,
        layers: layers.iter().map(|layer| layer.name.clone()).collect(),
        path,
        svg,
        pixels,
    })
}

/// Whether `point` lies on a stored item within `band` millimetres: on a stroke's line (its half
/// width included), inside a fill by the even-odd rule or within the band of its edge, or in a
/// text's box.
fn touches(stored: &StoredItem, point: [f64; 2], band: f64) -> bool {
    if stored.text.is_some() {
        return holds(&stored.bounds, point, band);
    }
    let near = |item: &paper::Item, band: f64| crate::drawing_scene::nearest_stroke(std::slice::from_ref(item), point.into(), band).is_some();
    paper_items(stored, Placement::PAGE).iter().any(|item| match item {
        paper::Item::Stroke { width_mm, .. } => near(item, band + width_mm / 2.0),
        paper::Item::Fill { region } => {
            let inside = region.loops().filter(|ring| ring.contains(point.into())).count() % 2 == 1;
            inside
                || region.loops().any(|ring| near(&paper::Item::Stroke { path: ring.segs.clone(), closed: true, width_mm: 1.0, pattern: None }, band))
        }
        paper::Item::Text(_) | paper::Item::Picture(_) => false,
    })
}

/// The topmost item of a page at `point_mm`, within `band_mm` of it: of the visible, pickable
/// layers the one painted last (the highest `z`, then the last by name), and in it the item sent
/// last. The layer's grid finds the items whose box holds the point; the exact item decides,
/// never the drawn marks. A point or band that isn't a finite number, or a band below 0, hits
/// nothing.
pub fn hit(s: &Session, plugin: &str, page: &str, point_mm: [f64; 2], band_mm: f64) -> Result<Option<PageHit>> {
    let page = page_of(s, plugin, page).ok_or_else(|| invalid("page", no_page(plugin, page)))?;
    if !point_mm.iter().all(|value| value.is_finite()) || !band_mm.is_finite() || band_mm < 0.0 {
        return Ok(None);
    }
    for layer in page.painted().into_iter().rev().filter(|layer| layer.visible && layer.pickable) {
        for index in layer.near(point_mm, band_mm).into_iter().rev() {
            if let Some(stored) = layer.items.get(index)
                && touches(stored, point_mm, band_mm)
            {
                return Ok(Some(PageHit { layer: layer.name.clone(), item: stored.item.id().to_string() }));
            }
        }
    }
    Ok(None)
}
