//! Holes by profiles, the older of the schema's two forms: a `ROUND_HOLE` whose own shape
//! (`PRODUCT_DEFINITION_SHAPE`) has an aspect for its diameter, its depth, its bottom and its
//! taper, each tied by a relationship to the record that holds the values
//! (`CIRCULAR_CLOSED_PROFILE`, `PATH_FEATURE_COMPONENT`, `HOLE_BOTTOM`, `TAPER`), and a
//! `COMPOSITE_HOLE` of two of them. The values are named items of a
//! `SHAPE_REPRESENTATION_WITH_PARAMETERS`. This form has no place for a tolerance.

use super::*;

/// The sizes, bottom and taper of `ROUND_HOLE` `#id`.
pub(super) fn round(book: &Book, id: u64, hole: &mut StatedHole) {
    if let Some(profile) = component(book, id, "diameter occurrence", "CIRCULAR_CLOSED_PROFILE", "diameter", hole) {
        hole.diameter = size(book, profile, &["diameter"], "diameter", UnitKind::Length, hole);
    }
    if let Some(path) = component(book, id, "hole depth occurrence", "PATH_FEATURE_COMPONENT", "depth", hole) {
        match description(book.ex, path) {
            "linear" => hole.depth = size(book, path, &["distance"], "depth", UnitKind::Length, hole),
            other => {
                let detail = format!("its depth is along a path that is {other:?}, not straight");
                hole.find(HoleFindingKind::NotRead, detail);
            }
        }
    }
    if let Some(id) = component(book, id, "bottom condition occurrence", "HOLE_BOTTOM", "bottom", hole) {
        bottom(book, id, hole);
    }
    if let Some(id) = component(book, id, "change in diameter occurrence", "TAPER", "change in diameter", hole) {
        // A "directed taper" names its angle otherwise; its direction is not read.
        let angle = size(book, id, &["taper angle", "angle"], "taper angle", UnitKind::Angle, hole).map(|s| s.value);
        let final_diameter = size(book, id, &["final diameter"], "final diameter", UnitKind::Length, hole).map(|s| s.value);
        hole.taper = Some(HoleTaper { angle, final_diameter });
    }
}

/// The hole `COMPOSITE_HOLE` `#id` makes of two round ones, and those two, the one at the entry
/// first.
pub(super) fn compound(book: &Book, id: u64, hole: &mut StatedHole) -> Result<[u64; 2], String> {
    let members = book.members(id);
    let [a, b] = members[..] else { return Err(format!("it is made of {} round holes, not of two", members.len())) };
    let read = |id: u64| {
        let mut member = blank(id, String::new(), String::new(), HoleKind::Simple);
        round(book, id, &mut member);
        member
    };
    let (mut entry, mut main) = (read(a), read(b));
    let kind = match description(book.ex, id) {
        "counterbore" => HoleKind::Counterbore,
        "countersunk" => HoleKind::Countersink,
        other => return Err(format!("a compound hole of the kind {other:?} is none the standard names")),
    };
    // The entry of a countersunk hole is the one that narrows; else it is the wider one.
    let across = |h: &StatedHole| h.diameter.as_ref().map(|d| d.value);
    let swap = match (kind, entry.taper.is_some(), main.taper.is_some()) {
        (HoleKind::Countersink, true, false) => false,
        (HoleKind::Countersink, false, true) => true,
        _ => across(&entry).zip(across(&main)).is_some_and(|(e, m)| e < m),
    };
    if swap {
        std::mem::swap(&mut entry, &mut main);
    }
    let which = if kind == HoleKind::Countersink { "countersink" } else { "counterbore" };
    hole.findings.extend(main.findings);
    hole.findings.extend(entry.findings.into_iter().map(|f| finding(f.kind, format!("the {which}: {}", f.detail))));
    hole.kind = kind;
    (hole.diameter, hole.depth, hole.through, hole.bottom) = (main.diameter, main.depth, main.through, main.bottom);
    if kind == HoleKind::Countersink {
        hole.cone = Some(HoleCone { diameter: entry.diameter, angle: None, depth: entry.depth, taper: entry.taper });
    } else {
        hole.steps.push(HoleStep { diameter: entry.diameter, depth: entry.depth, spotface_radius: None });
    }
    Ok([entry.id, main.id])
}

fn bottom(book: &Book, id: u64, hole: &mut StatedHole) {
    let kind = match description(book.ex, id) {
        "through" => {
            hole.through = Some(true);
            return;
        }
        "flat" => BottomKind::Flat,
        "flat with radius" => BottomKind::FlatWithRadius,
        "flat with taper" => BottomKind::FlatWithTaper,
        "spherical" => BottomKind::Spherical,
        "conical" => BottomKind::Conical,
        other => {
            let detail = format!("the shape of its bottom, {other:?}, is none the standard names");
            return hole.find(HoleFindingKind::NotRead, detail);
        }
    };
    hole.through = Some(false);
    let mut value = |names: &[&str], what: &str, unit| size(book, id, names, what, unit, hole).map(|s| s.value);
    let bottom = HoleBottom {
        kind,
        radius: value(&["corner radius", "radius"], "bottom radius", UnitKind::Length),
        final_diameter: value(&["final diameter"], "final diameter of the bottom", UnitKind::Length),
        // The schema's name for this angle is "taper diameter".
        taper_angle: value(&["taper diameter", "taper angle"], "taper angle of the bottom", UnitKind::Angle),
        tip_angle: value(&["tip angle"], "tip angle", UnitKind::Angle),
        tip_radius: value(&["tip radius"], "tip radius", UnitKind::Length),
    };
    hole.bottom = Some(bottom);
}

/// The record named `record` that the aspect described as `occurrence` of hole `#id`'s own shape
/// is related to. The schema's rules give the relationship in both directions, so both are read.
fn component(book: &Book, id: u64, occurrence: &str, record: &str, what: &str, hole: &mut StatedHole) -> Option<u64> {
    let shapes = Index::of(&book.index.properties, id).iter();
    let aspects = shapes.flat_map(|shape| Index::of(&book.index.aspects, *shape)).filter(|a| description(book.ex, **a) == occurrence);
    let mut found: Vec<u64> = aspects
        .flat_map(|a| Index::of(&book.index.related_by, *a).iter().chain(Index::of(&book.index.relates, *a)))
        .filter(|c| book.ex.get(**c).is_some_and(|e| e.has(record)))
        .take(MAX_STEPS)
        .copied()
        .collect();
    found.sort_unstable();
    found.dedup();
    if found.len() > 1 {
        let detail = format!("the file gives its {what} {} times: the first is read", found.len());
        hole.find(HoleFindingKind::Contradiction, detail);
    }
    found.first().copied()
}

/// The size the parameters of component `#id` hold under the first of `names` they have.
fn size(book: &Book, id: u64, names: &[&str], what: &str, unit: UnitKind, hole: &mut StatedHole) -> Option<HoleSize> {
    let ex = book.ex;
    let item = book.index.shapes(id).flat_map(|shape| ex.get(shape).and_then(representation).map_or(&[][..], |(items, _)| items)).find(|item| {
        let e = item.as_ref_id().and_then(|i| ex.get(i));
        e.is_some_and(|e| names.contains(&text(own_attributes(e, "REPRESENTATION_ITEM", 0).first())))
    });
    book.size(item, None, what, unit, &mut hole.findings)
}

/// The description of a shape aspect or a hole definition.
fn description(ex: &Exchange, id: u64) -> &str {
    let Some(e) = ex.get(id) else { return "" };
    // A hole that is a shape aspect too has two; the definition's says what it is.
    let p = e.record("CHARACTERIZED_OBJECT").filter(|_| e.is_complex()).unwrap_or_else(|| shape_aspect(e));
    text(p.get(1))
}
