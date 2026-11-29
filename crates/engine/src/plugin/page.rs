//! The 2D pages of plugin workspaces (capability `page@0.1`): view state of the open design
//! session, kept beside a plugin's panel data and never saved, never an undo step.
//!
//! A page is a set of named layers. A layer is stored once, validated, behind an `Arc`, so the
//! copies of a session that every plugin run makes share the layers instead of copying up to four
//! million points. Equality of a stored layer compares generations, not points, because two
//! session copies are compared by their panel packages.
use std::collections::BTreeMap;
use std::sync::Arc;

use craft_plugin::HostError;
use craft_plugin::page::{Item, PageSpec};
use craft_plugin::ui::ColorRole;

use crate::schema::plugin_page::{
    BoundsMm, PageLayerRemoved, PageLayerSet, PageLayerShown, PageLayersParams, PageList, PagePicture, PagePictureParams, PageRemoveLayerParams,
    PageSetLayerParams, PageShowLayerParams,
};
use crate::{Result, Session};

/// The refusal of a function a later step of the page work fills.
fn not_yet(what: &str) -> crate::EngineError {
    HostError::Unsupported { reason: format!("{what} is not supported yet") }.into()
}

/// One validated item of a layer, with its box in page millimetres.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredItem {
    pub item: Item,
    pub bounds: BoundsMm,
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
    pub items: Vec<StoredItem>,
    /// The points the items hold.
    pub points: u64,
    /// The box of the items; `None` for an empty layer.
    pub bounds: Option<BoundsMm>,
    /// Counts up each time the layer changes, across the page.
    pub generation: u64,
}

impl PartialEq for StoredLayer {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name && self.generation == other.generation && self.visible == other.visible
    }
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
}

/// The topmost item at a point: the highest `z`, then the item sent last, of a visible, pickable
/// layer.
#[derive(Clone, Debug, PartialEq)]
pub struct PageHit {
    pub layer: String,
    pub item: String,
}

/// `page.set_layer`: replace one layer of a page of the calling plugin, or add items to it.
pub fn set_layer(s: &mut Session, request: &PageSetLayerParams) -> Result<PageLayerSet> {
    let _ = (s, request);
    Err(not_yet("page.set_layer"))
}

/// `page.remove_layer`.
pub fn remove_layer(s: &mut Session, request: &PageRemoveLayerParams) -> Result<PageLayerRemoved> {
    let _ = (s, request);
    Err(not_yet("page.remove_layer"))
}

/// `page.show_layer`.
pub fn show_layer(s: &mut Session, request: &PageShowLayerParams) -> Result<PageLayerShown> {
    let _ = (s, request);
    Err(not_yet("page.show_layer"))
}

/// `page.layers`: pages and layers, and with `items` the items of one layer.
pub fn list(s: &Session, request: &PageLayersParams) -> Result<PageList> {
    let _ = (s, request);
    Err(not_yet("page.layers"))
}

/// `page.picture`: the visible layers of a page as one SVG or PNG.
pub fn picture(s: &Session, request: &PagePictureParams) -> Result<PagePicture> {
    let _ = (s, request);
    Err(not_yet("page.picture"))
}

/// The topmost item of a page at `point_mm`, within `band_mm` of its line. Exact geometry decides,
/// never the drawn marks.
pub fn hit(s: &Session, plugin: &str, page: &str, point_mm: [f64; 2], band_mm: f64) -> Result<Option<PageHit>> {
    let _ = (s, plugin, page, point_mm, band_mm);
    Err(not_yet("a page hit test"))
}
