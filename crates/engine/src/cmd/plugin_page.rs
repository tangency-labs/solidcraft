//! The 2D page of a plugin workspace (`page.*`, capability `page@0.1`). The three writers work only
//! from the plugin's own run, on its own pages, and leave the design and its history unchanged.
//! The two readers work for anyone.
use serde_json::Value;

use super::CommandSpec;
use crate::plugin::page;
use crate::schema::plugin_page::{
    PageLayerRemoved, PageLayerSet, PageLayerShown, PageLayersParams, PageList, PagePicture, PagePictureParams, PageRemoveLayerParams,
    PageSetLayerParams, PageShowLayerParams,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session, params::bad};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("page.set_layer", "Set Page Layer", crate::checked!("page.set_layer", set_layer)).icon("edit").noundo().read_only().doc_only().any_part()
        .contract(&TypedContract::<PageSetLayerParams>::new()).output(output_schema_for::<PageLayerSet>)
        .params("page: id of a page this plugin declares; name: layer id; role?: colour role (default: the page's ink); z?: -1000 to 1000 (default 0); visible?, pickable?: bool (default true); append?: bool (adds items to an existing layer, every other field left out); items: [{id, kind: polyline|arc|circle|polygon|text, role?, label?, width_mm?, style?, ...}] → {page, name, items, points, generation}. Replaces one layer of the running plugin's page; only from a plugin's own run; view state, never saved, no undo step; refused whole over a limit, and nothing is drawn halfway"),
    CommandSpec::new("page.remove_layer", "Remove Page Layer", crate::checked!("page.remove_layer", remove_layer)).icon("delete").noundo().read_only().doc_only().any_part()
        .contract(&TypedContract::<PageRemoveLayerParams>::new()).output(output_schema_for::<PageLayerRemoved>)
        .params("page: id of a page this plugin declares; name: layer id → {page, name, removed}; only from a plugin's own run; view state, no undo step"),
    CommandSpec::new("page.show_layer", "Show Page Layer", crate::checked!("page.show_layer", show_layer)).icon("eye").noundo().read_only().doc_only().any_part()
        .contract(&TypedContract::<PageShowLayerParams>::new()).output(output_schema_for::<PageLayerShown>)
        .params("page: id of a page this plugin declares; name: layer id; visible: bool → {page, name, visible}; only from a plugin's own run; view state, no undo step"),
    CommandSpec::new("page.layers", "List Page Layers", crate::checked!("page.layers", layers)).icon("list").noundo().read_only().doc_only().any_part()
        .contract(&TypedContract::<PageLayersParams>::new()).output(output_schema_for::<PageList>)
        .params("plugin?: plugin id (required outside a plugin's run; a plugin reads only its own); page?, layer?: only these; items?: bool (list the items of `layer`); after?: item id to continue after; limit?: 1 to 10000 (default 1000) → pages: [{plugin, page, workspace, shown, bounds_mm, points, layers: [{name, role, z, visible, pickable, items, points, bounds_mm, generation}], list?: [{id, kind, label?, bounds_mm}], more?}]; reads the open design's view state, runs no plugin code"),
    CommandSpec::new("page.picture", "Save Page Picture", crate::checked!("page.picture", picture)).icon("export").noundo().read_only().doc_only().any_part()
        .contract(&TypedContract::<PagePictureParams>::new()).output(output_schema_for::<PagePicture>)
        .params("plugin?: plugin id (required outside a plugin's run); page: page id; layers?: [layer names] (default: every visible layer); format?: svg|png (default svg; a PNG needs path and is greyscale); path?: file to write; dpi?: 25 to 2400 → {plugin, page, format, bytes, size_mm, scale, layers, path?, svg?, pixels?}; draws the visible layers in paint order, framed to their boxes with a 5 mm margin, smaller by `scale` when over 5000 mm a side"),
];

fn parse<T: serde::de::DeserializeOwned>(cmd: &str, p: &Value) -> Result<T> {
    serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))
}
fn reply<T: serde::Serialize>(cmd: &str, value: T) -> Result<Value> {
    serde_json::to_value(value).map_err(|e| bad(cmd, e.to_string()))
}

fn set_layer(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "page.set_layer";
    let p: PageSetLayerParams = parse(CMD, p)?;
    reply(CMD, page::set_layer(s, &p)?)
}

fn remove_layer(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "page.remove_layer";
    let p: PageRemoveLayerParams = parse(CMD, p)?;
    reply(CMD, page::remove_layer(s, &p)?)
}

fn show_layer(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "page.show_layer";
    let p: PageShowLayerParams = parse(CMD, p)?;
    reply(CMD, page::show_layer(s, &p)?)
}

fn layers(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "page.layers";
    let p: PageLayersParams = parse(CMD, p)?;
    reply(CMD, page::list(s, &p)?)
}

fn picture(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "page.picture";
    let p: PagePictureParams = parse(CMD, p)?;
    reply(CMD, page::picture(s, &p)?)
}
