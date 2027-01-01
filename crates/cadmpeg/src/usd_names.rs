//! Names in OpenUSD. A prim's name is letters, digits and underscores; a name with anything else
//! in it is the prim's `displayName`, beside a prim name made from it.

use std::collections::HashMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::tessellation::Meshed;

/// The prim name cadmpeg writes for `name`: each character that has no place in one is an
/// underscore, and one goes before a leading digit.
pub(crate) fn prim_name(name: &str) -> String {
    let made: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect();
    if made.is_empty() || made.starts_with(|c: char| c.is_ascii_digit()) { format!("_{made}") } else { made }
}

/// Whether `prim` is the prim name made for `name`: as it is, or numbered to be the only one of
/// its name (`My_Part_2`).
pub(crate) fn made_for(prim: &str, name: &str) -> bool {
    prim.strip_prefix(prim_name(name).as_str())
        .is_some_and(|rest| rest.is_empty() || rest.strip_prefix('_').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())))
}

/// Give each body and mesh read from an OpenUSD file the name its prim displays. cadmpeg names it after
/// the prim and gives the display name to the prim's placement, so it takes that name from there
/// when its own is only the prim name made for that one. A part placed under other names
/// (`Needle:1`, `Needle:2`) keeps its own.
pub(crate) fn show_display_names(ir: &mut CadIr) {
    let mut placed: HashMap<&str, &str> = HashMap::new();
    for o in &ir.model.occurrences {
        if let Some(name) = o.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
            placed.entry(o.prototype.as_str()).or_insert(name);
        }
    }
    let mut held: HashMap<&str, &str> = HashMap::new();
    for d in &ir.model.product_definitions {
        if let ([body], Some(name)) = (d.bodies.as_slice(), placed.get(d.id.as_str())) {
            held.insert(body.as_str(), name);
        }
    }
    let shown = |prim: &str, name: Option<&&str>| name.filter(|name| **name != prim && made_for(prim, name)).map(|name| (*name).to_string());
    for body in &mut ir.geometry.bodies {
        if let Some(name) = body.name.as_deref().and_then(|prim| shown(prim, held.get(body.id.as_str()))) {
            body.name = Some(name);
        }
    }
    // A mesh prim is a part of its own: a mesh with no name goes by the part's.
    let parts: HashMap<&str, &str> =
        ir.model.product_definitions.iter().filter_map(|d| Some((d.id.as_str(), d.label.as_deref().or(d.source_name.as_deref())?))).collect();
    for t in &mut ir.model.tessellations {
        let Meshed::Definition { definition, name: own, .. } = &mut t.of else { continue };
        let Some(prim) = own.as_ref().map(NonBlankString::as_str).or_else(|| parts.get(definition.as_str()).copied()) else { continue };
        if let Some(name) = shown(prim, placed.get(definition.as_str())).and_then(NonBlankString::new) {
            *own = Some(name);
        }
    }
}
