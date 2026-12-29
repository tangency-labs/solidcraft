//! A surfacing layer beside the other parts: it stops round one standing on its face, or lying over
//! it (B27-8).

use solidcraft_kernel::{Body, BoolOp, PointClass};
use solidcraft_weld_curved::Cover;

use super::{BuiltWeld, LengthRow, WeldNotice, boxes_cross, clear, row_of};
use crate::weld::WeldSettings;
use crate::weld_fillet::FilletNotice;
use crate::weld_surfacing::RowRead;

/// The lengths the bead rows of the surfacing weld `s` are laid in (W89); none: whole rows. (From/To
/// is not a layer's: it is left out, and told as before.)
pub(super) fn lengths(s: &WeldSettings) -> Option<LengthRow> {
    s.spans.as_ref()?;
    row_of(&WeldSettings { extent: None, ..s.clone() }, 0.0, false)
}

/// What the Weld panel is told of the bead rows `rows` of the surfacing weld `s`: the longest one, which
/// its lengths are counted along. A smooth layer has none: lengths asked of it are not laid.
pub(super) fn rows_told(s: &WeldSettings, rows: Vec<RowRead>) -> Vec<WeldNotice> {
    let Some(longest) = rows.into_iter().reduce(|a, b| if b.length > a.length { b } else { a }) else {
        return s.spans.iter().map(|_| WeldNotice::SpansNotShown).collect();
    };
    let mut told = vec![WeldNotice::PathLength { length: longest.length }];
    told.extend(longest.closed.then_some(WeldNotice::PathCloses));
    told.extend(longest.told.into_iter().map(|n| match n {
        FilletNotice::RowPastJoint { length, built, saved, .. } => WeldNotice::Curved(format!(
            "The bead rows are {length:.2} mm long: {built} of the {saved} lengths are laid, the last one cut where it runs past the row's end."
        )),
        n => WeldNotice::Fillet(n),
    }));
    told
}

/// The layers of `built` on part `own` (its place in `parts`) without what lies in another part, or in
/// the hollow of a tube standing there: a bead stops at a covering tube's outer skin. `clicks`: the
/// points picked, one in such a hollow asks for the layer in it.
// shortcut: a part up to 0.01 mm off the face leaves the film of layer under it; close the gap first
// when an imported assembly shows one
pub(super) fn stop_at_parts(built: &mut BuiltWeld, own: usize, clicks: &[[f64; 3]], parts: &[(&str, &Body)]) {
    let mut uncut = Vec::new();
    for (i, (name, part)) in parts.iter().enumerate() {
        if i == own {
            continue;
        }
        let mut tool: Option<Body> = None;
        let mut left = Vec::with_capacity(built.bodies.len());
        for layer in std::mem::take(&mut built.bodies) {
            if !boxes_cross(&layer, part) || clear::clear(&layer, part) {
                left.push(layer);
                continue;
            }
            match solidcraft_kernel::boolean(&layer, tool.get_or_insert_with(|| skin(part, clicks)), BoolOp::Cut) {
                Ok(rest) => left.extend(rest),
                Err(_) => {
                    left.push(layer);
                    if !uncut.contains(name) {
                        uncut.push(*name);
                    }
                }
            }
        }
        built.bodies = left;
    }
    if !uncut.is_empty() {
        built.notices.push(WeldNotice::Curved(format!("The layer could not be cut off at {}: it runs into it.", uncut.join(", "))));
    }
}

/// `part` with its hollow closed; as it is where a click lies in that hollow or it does not close.
fn skin(part: &Body, clicks: &[[f64; 3]]) -> Body {
    if part.is_mesh() {
        return part.clone();
    }
    let cover = Cover::new(part);
    match cover.skin() {
        Ok(skin) if clicks.iter().all(|p| skin.classify_point((*p).into()).is_ok_and(|class| class == PointClass::Outside)) => skin.clone(),
        _ => part.clone(),
    }
}
