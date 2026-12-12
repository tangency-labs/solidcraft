use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The purpose of a module's surface, independent of how a host presents it.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    AppMenu,
    DocumentTabs,
    CommandCatalog,
    CommandSearch,
    SelectionFilter,
    ObjectTree,
    History,
    ToolPanel,
    Inspector,
    ViewNavigation,
    ViewportOverlay,
    Notices,
    StatusLine,
    Assistant,
    Library,
    Window,
}
