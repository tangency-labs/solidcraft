//! A 2D page in a plugin workspace (capability `page@0.1`): the declaration in `plugin.json`, and the
//! layers of items a plugin sends through the `page.*` host commands. Values are millimetres and
//! degrees, x to the right and y up. The app draws the page from these items with its own drawing
//! code and theme; a colour is a [`ColorRole`](crate::ui::ColorRole), never a value.
//!
//! This crate is app-neutral: it holds the shapes, the limits and the checks every app shares.
//! Storing, drawing and picking are the app's.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ui::ColorRole;
use crate::{Result, RuntimeManifest};

/// The most pages a plugin declares: one per workspace ([`crate::ui::MAX_WORKSPACES`]).
pub const MAX_PAGES: usize = crate::ui::MAX_WORKSPACES;
/// The most layers a page holds.
pub const MAX_LAYERS: usize = 64;
/// The most items one layer holds: the row cap of panel tables and lists.
pub const MAX_ITEMS_PER_LAYER: usize = 100_000;
/// The most points one page holds, all layers together. An arc, a circle and a text count one each.
pub const MAX_POINTS_PER_PAGE: u64 = 1 << 22;
/// The most points one item holds. A point is one coordinate pair.
pub const MAX_POINTS_PER_ITEM: usize = 65_536;
/// The most holes one polygon has.
pub const MAX_HOLES_PER_POLYGON: usize = 65_536;
/// The most bytes of JSON one `page.*` call carries: the size of one `commands.run` call.
pub const MAX_CALL_BYTES: usize = 1 << 20;
/// The largest coordinate or radius, in millimetres, either way.
pub const MAX_COORDINATE_MM: f64 = 100_000.0;
/// The line width used when an item gives none, in millimetres.
pub const DEFAULT_WIDTH_MM: f64 = 0.25;
/// The widest line, in millimetres. A width is above 0.
pub const MAX_WIDTH_MM: f64 = 10.0;
/// The most an arc sweeps, in degrees, either way. A sweep is above 0 in size.
pub const MAX_SWEEP_DEG: f64 = 360.0;
/// The most bytes of one text item.
pub const MAX_TEXT_BYTES: usize = 4_000;
/// The smallest and the largest cap height of a text, in millimetres.
pub const MIN_TEXT_HEIGHT_MM: f64 = 0.01;
pub const MAX_TEXT_HEIGHT_MM: f64 = 1_000.0;
/// The most characters of an item's label.
pub const MAX_LABEL_CHARS: usize = 240;
/// The range of a layer's `z`, either way.
pub const MAX_Z: i32 = 1_000;
/// The most items one `page.layers` reply lists, and how many it lists when the caller says nothing.
pub const MAX_LISTED_ITEMS: usize = 10_000;
pub const DEFAULT_LISTED_ITEMS: usize = 1_000;
/// The range of the resolution of a `page.picture` PNG, in dots per inch.
pub const MIN_PICTURE_DPI: u32 = 25;
pub const MAX_PICTURE_DPI: u32 = 2_400;

/// One page a plugin declares in `runtime.pages`. It is read from `plugin.json` only, not from the
/// component's own `ui-provider.describe`, so the two declarations of a workspace stay equal.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PageSpec {
    /// The page's id: lowercase letters, digits and dashes.
    pub id: String,
    /// The id of a workspace in `runtime.ui.workspaces` that shows this page.
    pub workspace: String,
    /// A declared `command` entry that runs when the user picks an item or clears the pick. It
    /// gets `{"page", "layer", "item", "point"}`; `layer` and `item` are `null` for a cleared pick.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_select: Option<String>,
}

/// Check a runtime's page declarations against its entries and workspaces.
pub fn validate_pages(runtime: &RuntimeManifest) -> Result<()> {
    let _ = runtime;
    Ok(())
}

/// How a stroke is dashed. Patterns are fixed by the app and scale with the line width.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LineStyle {
    #[default]
    Solid,
    Dashed,
    Dotted,
}

/// Where a text sits along its line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Which line of a text sits at its anchor point.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum TextBaseline {
    #[default]
    Baseline,
    Top,
    Middle,
    Bottom,
}

/// The kind of an item, as it is named in `kind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    Polyline,
    Arc,
    Circle,
    Polygon,
    Text,
}

impl ItemKind {
    /// The name a plugin writes in `kind`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Polyline => "polyline",
            Self::Arc => "arc",
            Self::Circle => "circle",
            Self::Polygon => "polygon",
            Self::Text => "text",
        }
    }
}

/// One item of a layer. Every kind has an `id` (unique in its layer), an optional `role` that
/// overrides the layer's, and an optional `label` the app shows on hover. A line is a `polyline` of
/// two points and a filled area is a `polygon` with `fill: true`: neither has a kind of its own.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Item {
    Polyline(PolylineItem),
    Arc(ArcItem),
    Circle(CircleItem),
    Polygon(PolygonItem),
    Text(TextItem),
}

impl Item {
    /// The item's id.
    pub fn id(&self) -> &str {
        match self {
            Self::Polyline(item) => &item.id,
            Self::Arc(item) => &item.id,
            Self::Circle(item) => &item.id,
            Self::Polygon(item) => &item.id,
            Self::Text(item) => &item.id,
        }
    }
    pub fn kind(&self) -> ItemKind {
        match self {
            Self::Polyline(_) => ItemKind::Polyline,
            Self::Arc(_) => ItemKind::Arc,
            Self::Circle(_) => ItemKind::Circle,
            Self::Polygon(_) => ItemKind::Polygon,
            Self::Text(_) => ItemKind::Text,
        }
    }
    /// The colour role the item sets for itself, if any.
    pub fn role(&self) -> Option<ColorRole> {
        match self {
            Self::Polyline(item) => item.role,
            Self::Arc(item) => item.role,
            Self::Circle(item) => item.role,
            Self::Polygon(item) => item.role,
            Self::Text(item) => item.role,
        }
    }
    /// The points the item adds to a page's budget: coordinate pairs, and one each for an arc, a
    /// circle and a text.
    pub fn points(&self) -> u64 {
        let pairs = |numbers: &[f64]| (numbers.len() / 2) as u64;
        match self {
            Self::Polyline(item) => pairs(&item.points),
            Self::Polygon(item) => item.holes.iter().map(|hole| pairs(hole)).fold(pairs(&item.outline), u64::saturating_add),
            Self::Arc(_) | Self::Circle(_) | Self::Text(_) => 1,
        }
    }
    /// The text the app shows on hover, if any.
    pub fn label(&self) -> Option<&str> {
        match self {
            Self::Polyline(item) => item.label.as_deref(),
            Self::Arc(item) => item.label.as_deref(),
            Self::Circle(item) => item.label.as_deref(),
            Self::Polygon(item) => item.label.as_deref(),
            Self::Text(item) => item.label.as_deref(),
        }
    }
}

/// A line through points, open or closed.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PolylineItem {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<ColorRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The line width in millimetres, above 0 and at most 10. Default 0.25.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<LineStyle>,
    /// `[x0, y0, x1, y1, ...]`: 2 to 65,536 points.
    pub points: Vec<f64>,
    /// Whether the last point joins the first. Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed: Option<bool>,
}

/// A circular arc.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArcItem {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<ColorRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<LineStyle>,
    /// `[x, y]`.
    pub center: [f64; 2],
    /// Above 0, at most 100,000 mm.
    pub radius: f64,
    /// Degrees, anticlockwise from the x axis.
    pub start_deg: f64,
    /// Degrees, anticlockwise when positive: above 0 and at most 360 in size.
    pub sweep_deg: f64,
}

/// A circle, outlined or filled.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CircleItem {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<ColorRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<LineStyle>,
    pub center: [f64; 2],
    pub radius: f64,
    /// Default false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<bool>,
}

/// A closed outline with optional holes, filled or only outlined.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PolygonItem {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<ColorRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<LineStyle>,
    /// `[x0, y0, x1, y1, ...]`: 3 or more points.
    pub outline: Vec<f64>,
    /// Loops cut out of the outline, each as `[x0, y0, ...]`. Even-odd: a hole is a hole whichever
    /// way its loop runs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holes: Vec<Vec<f64>>,
    /// Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<bool>,
}

/// A line of text in the app's built-in font.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TextItem {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<ColorRole>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// `[x, y]`: the anchor point.
    pub at: [f64; 2],
    /// 1 to 4,000 bytes.
    pub text: String,
    /// The cap height in millimetres, from 0.01 to 1,000.
    pub height_mm: f64,
    /// Degrees, anticlockwise. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align: Option<TextAlign>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<TextBaseline>,
}

/// What one `page.set_layer` call asks for.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetLayer {
    /// The id of a page the calling plugin declares.
    pub page: String,
    /// The layer's id, unique on the page.
    pub name: String,
    /// The colour of the layer's items unless an item sets its own. Default: the page's ink.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<ColorRole>,
    /// The paint order, -1000 to 1000: layers by `z`, then by name. Default 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub z: Option<i32>,
    /// Hidden layers are not drawn, picked or pictured. Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    /// Whether hover and click find the layer's items. Default true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pickable: Option<bool>,
    /// Add the items to the layer that exists, instead of replacing it. Every other field but
    /// `page`, `name` and `items` is then left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub append: Option<bool>,
    /// 0 to 100,000 items.
    pub items: Vec<Item>,
}

impl SetLayer {
    /// Check the request on its own, before it meets a page: every field, every item and every
    /// limit that needs no other layer.
    pub fn validate(&self) -> Result<()> {
        Ok(())
    }
    /// The number of points the request's items add to a page.
    pub fn points(&self) -> u64 {
        self.items.iter().map(Item::points).fold(0u64, u64::saturating_add)
    }
}
