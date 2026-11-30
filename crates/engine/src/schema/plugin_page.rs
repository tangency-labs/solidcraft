//! Typed contracts for the `page.*` commands: the 2D page a plugin workspace shows (capability
//! `page@0.1`). The items are [`craft_plugin::page`]'s; the replies are data for scripts, tests and
//! MCP clients.
use craft_plugin::page::{ItemKind, SetLayer};
use craft_plugin::ui::ColorRole;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Replace one layer of a page of the running plugin, or add items to it. Over a limit the call is
/// refused whole and the page is as it was.
pub type PageSetLayerParams = SetLayer;

/// What `page.set_layer` left.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PageLayerSet {
    pub page: String,
    pub name: String,
    /// The items the layer holds now.
    pub items: u64,
    /// The points the layer holds now.
    pub points: u64,
    /// Counts up each time the layer changes; the window makes its marks again when it moves.
    pub generation: u64,
}

/// Remove one layer of a page of the running plugin.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PageRemoveLayerParams {
    pub page: String,
    pub name: String,
}

/// What `page.remove_layer` did.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PageLayerRemoved {
    pub page: String,
    pub name: String,
    /// False when the page had no such layer.
    pub removed: bool,
}

/// Show or hide one layer of a page of the running plugin.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PageShowLayerParams {
    pub page: String,
    pub name: String,
    pub visible: bool,
}

/// What `page.show_layer` did.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PageLayerShown {
    pub page: String,
    pub name: String,
    pub visible: bool,
}

/// List pages and layers, and with `items` the items of one layer.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PageLayersParams {
    /// The plugin id. Required outside a plugin's run; inside one, only the plugin's own id.
    #[serde(default)]
    pub plugin: Option<String>,
    /// Only this page.
    #[serde(default)]
    pub page: Option<String>,
    /// Only this layer. With `items`, the layer whose items are listed.
    #[serde(default)]
    pub layer: Option<String>,
    /// List the items of `layer` (id, kind, label, box), in the order sent.
    #[serde(default)]
    pub items: Option<bool>,
    /// Continue after this item id: the `after` a reply with `more` gave.
    #[serde(default)]
    pub after: Option<String>,
    /// The most items listed: 1 to 10,000. Default 1,000.
    #[serde(default)]
    pub limit: Option<u32>,
}

/// A box in page millimetres: `[min_x, min_y, max_x, max_y]`.
pub type BoundsMm = [f64; 4];

/// One layer of a page.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LayerInfo {
    pub name: String,
    /// The layer's own role; `null` for the page's ink.
    pub role: Option<ColorRole>,
    pub z: i32,
    pub visible: bool,
    pub pickable: bool,
    pub items: u64,
    pub points: u64,
    /// The box of the layer's items; `null` for an empty layer.
    pub bounds_mm: Option<BoundsMm>,
    pub generation: u64,
}

/// One item of a layer, as `page.layers` lists it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ItemInfo {
    pub id: String,
    pub kind: ItemKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub bounds_mm: BoundsMm,
}

/// One page of one plugin.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PageInfo {
    pub plugin: String,
    pub page: String,
    pub workspace: String,
    /// Whether the window shows this page now.
    pub shown: bool,
    /// The box of the visible layers' items; `null` when nothing is drawn.
    pub bounds_mm: Option<BoundsMm>,
    pub points: u64,
    pub layers: Vec<LayerInfo>,
    /// The listed items of the asked layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<Vec<ItemInfo>>,
    /// Whether more items follow the listed ones; ask again with `after` the last listed id.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
}

/// The pages `page.layers` found.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PageList {
    pub pages: Vec<PageInfo>,
}

/// The file formats of `page.picture`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PictureFormat {
    #[default]
    Svg,
    Png,
}

/// Draw the visible layers of a page as one picture, in paint order, framed to their boxes with a
/// 5 mm margin.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PagePictureParams {
    /// The plugin id. Required outside a plugin's run.
    #[serde(default)]
    pub plugin: Option<String>,
    pub page: String,
    /// Only these layers. Default: every visible layer.
    #[serde(default)]
    pub layers: Option<Vec<String>>,
    /// Default `svg`. A PNG needs `path` and is greyscale: a paper scene has one ink.
    #[serde(default)]
    pub format: Option<PictureFormat>,
    /// Write the picture to this file.
    #[serde(default)]
    pub path: Option<String>,
    /// PNG resolution, 25 to 2,400 dots per inch.
    #[serde(default)]
    pub dpi: Option<u32>,
}

/// What `page.picture` made.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PagePicture {
    pub plugin: String,
    pub page: String,
    pub format: PictureFormat,
    /// The picture's size in bytes.
    pub bytes: u64,
    /// The picture's size in millimetres.
    pub size_mm: [f64; 2],
    /// Picture millimetres per page millimetre: 1, or less when the page with its margin is larger
    /// than 5,000 mm a side and is drawn smaller to fit.
    pub scale: f64,
    /// The layers drawn, in paint order.
    pub layers: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The SVG text, when no `path` was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub svg: Option<String>,
    /// A PNG's size in pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixels: Option<[u32; 2]>,
}
