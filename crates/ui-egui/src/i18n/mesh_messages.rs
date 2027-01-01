//! What Convert Mesh and Reduce Mesh refuse or warn of, and what a cut or an intersect says of a
//! mesh body, in the interface language (#22114). The engine words these in English, which scripts
//! and logs keep. The English catalog text of each message is the engine's own wording, with the
//! values it fills in as placeholders, so the catalog is also what finds the message in a text.

use solidcraft_ui_text::Locale;

use super::{ENGLISH, LocaleNames};

/// Messages that could be part of another sentence: translated only where they are the whole text.
const ALONE: &[&str] = &["diagnostic.mesh_select_body", "diagnostic.mesh_select_one_body", "diagnostic.mesh_activate_component"];

/// Messages found wherever they stand in a text. One that starts before another and ends with it
/// comes first.
const WITHIN: &[&str] = &[
    "diagnostic.mesh_repair_first",
    "diagnostic.mesh_already_solid",
    "diagnostic.mesh_already_surface",
    "diagnostic.mesh_activate_to_convert",
    "diagnostic.mesh_activate_to_reduce",
    "diagnostic.mesh_edges_refused",
    "diagnostic.mesh_not_closed",
    "diagnostic.mesh_edge_used_twice",
    "diagnostic.mesh_edge_unpaired",
    "diagnostic.mesh_facets_overlap",
    "diagnostic.mesh_no_outside",
    "diagnostic.mesh_without_repair_may_overlap",
    "diagnostic.mesh_without_repair_kept_apart",
    "diagnostic.mesh_without_repair",
    "diagnostic.mesh_parts_may_overlap",
    "diagnostic.mesh_parts_kept_apart",
    "diagnostic.mesh_is_solid",
    "diagnostic.mesh_is_surface",
    "diagnostic.mesh_reduce_count",
    "diagnostic.mesh_reduce_percentage",
    "diagnostic.mesh_reduce_target",
    "diagnostic.mesh_reduce_nothing",
    "diagnostic.mesh_reduce_cleaned_stopped",
    "diagnostic.mesh_reduce_cleaned",
    "diagnostic.mesh_reduce_stopped",
    "diagnostic.mesh_cut_leaves_mesh",
    "diagnostic.mesh_cut_needs_solid",
    "diagnostic.mesh_intersect_needs_solid",
    "diagnostic.mesh_groups_pieces",
    "diagnostic.mesh_groups_between",
    "diagnostic.mesh_groups_across",
    "diagnostic.mesh_groups_off",
    "diagnostic.mesh_groups_changed",
];

/// The engine's words before some of these messages. The translations read without them.
const LEAD_INS: &[&str] = &["mesh conversion: ", "invalid input: "];

/// `text` with the mesh message in it in the interface language; `None` when it holds none, or none
/// this language has.
pub(super) fn translate(locale: Locale, text: &str) -> Option<String> {
    known(locale, text).or_else(|| bad_edges(locale, text))
}

fn known(locale: Locale, text: &str) -> Option<String> {
    let matches = |ids: &'static [&'static str]| ids.iter().filter_map(move |id| Some((*id, find(own_words(locale, id)?, text)?)));
    // A body's name, or the refusal a hint follows, can be another message. The one around it ends last.
    let (id, found) =
        matches(ALONE).find(|(_, m)| m.before.is_empty() && m.after.is_empty()).or_else(|| matches(WITHIN).min_by_key(|(_, m)| m.after.len()))?;
    let mut values = Vec::new();
    for &(name, value) in &found.values {
        let shown = match name {
            "body" | "component" => locale.given_name(value),
            // The hint carries on from the refusal, so a full stop of its own would stand twice.
            "message" => known(locale, value)?.trim_end_matches('.').to_string(),
            "kind" | "kinds" => kinds(locale, value),
            _ => value.to_string(),
        };
        values.push((name, shown));
    }
    let values: Vec<_> = values.iter().map(|(name, shown)| (*name, shown.as_str())).collect();
    Some(format!("{}{}{}", without_lead_in(found.before), locale.format(id, &values), found.after))
}

/// The kinds of surface the engine names.
const KINDS: &[(&str, &str)] = &[
    ("plane", "ui.kernel_kind_plane"),
    ("cylinder", "ui.kernel_kind_cylinder"),
    ("cone", "ui.kernel_kind_cone"),
    ("sphere", "ui.kernel_kind_sphere"),
    ("torus", "ui.kernel_kind_torus"),
    ("plane, cylinder, cone, sphere or torus", "diagnostic.mesh_groups_kinds"),
];

fn kinds(locale: Locale, words: &str) -> String {
    KINDS.iter().find(|(engine, _)| *engine == words).map_or(words, |(_, id)| locale.text(id)).to_string()
}

/// Reduce Mesh's refusal that counts the edges at fault (`BadEdges`). The engine writes one edge and
/// several differently, so the count is read here and the catalog has one message per kind.
fn bad_edges(locale: Locale, text: &str) -> Option<String> {
    let (before, detail) = text.split_once("the mesh can't be reduced: ")?;
    let (edges, place) = detail.split_once("; ")?;
    let (mut crowded, mut flipped) = (None, None);
    for kind in edges.split(" and ") {
        let (count, fault) = kind.split_once(' ').filter(|(count, _)| is_count(count))?;
        match fault {
            "edge belongs to more than two triangles" | "edges belong to more than two triangles" => crowded = Some(count),
            "edge joins two triangles that face opposite ways" | "edges join two triangles that face opposite ways" => flipped = Some(count),
            _ => return None,
        }
    }
    let (start, rest) = point(place.strip_prefix("it runs from ").or_else(|| place.strip_prefix("the first runs from "))?)?;
    let (end, rest) = point(rest.strip_prefix(" to ")?)?;
    let after = rest.strip_prefix(" mm")?;
    let id = match (crowded, flipped) {
        (Some(_), None) => "diagnostic.mesh_reduce_crowded",
        (None, Some(_)) => "diagnostic.mesh_reduce_flipped",
        _ => "diagnostic.mesh_reduce_crowded_flipped",
    };
    own_words(locale, id)?;
    let values = [("crowded", crowded.unwrap_or_default()), ("flipped", flipped.unwrap_or_default()), ("start", start), ("end", end)];
    Some(format!("{}{}{after}", without_lead_in(before), locale.format(id, &values)))
}

/// The English text of the message `id`, where this language has words of its own for it.
fn own_words(locale: Locale, id: &'static str) -> Option<&'static str> {
    let english = Locale::new(&ENGLISH).text(id);
    (locale.text(id) != english).then_some(english)
}

fn without_lead_in(before: &str) -> &str {
    LEAD_INS.iter().find_map(|words| before.strip_suffix(words)).unwrap_or(before)
}

/// Where a message stands in a text, and the values the engine filled in.
struct Found<'a> {
    before: &'a str,
    values: Vec<(&'a str, &'a str)>,
    after: &'a str,
}

/// The message `template` in `text`. A name can hold any words, the message's own too, so it runs to
/// the last place the template goes on; a count and a point must read as one.
fn find<'a>(template: &'a str, text: &'a str) -> Option<Found<'a>> {
    let mut pieces = template.split('{');
    let (before, mut after) = text.split_once(pieces.next()?)?;
    let mut values = Vec::new();
    for piece in pieces {
        let (name, words) = piece.split_once('}')?;
        let (value, rest) = match name {
            "body" | "component" | "message" => after.rsplit_once(words).filter(|(value, _)| !value.is_empty())?,
            "start" | "end" => {
                let (value, rest) = point(after)?;
                (value, rest.strip_prefix(words)?)
            }
            "kind" | "kinds" => after.split_once(words).filter(|(value, _)| KINDS.iter().any(|(engine, _)| engine == value))?,
            "tolerance" | "distance" | "angle" => after.split_once(words).filter(|(value, _)| value.parse::<f64>().is_ok())?,
            _ => after.split_once(words).filter(|(value, _)| is_count(value))?,
        };
        values.push((name, value));
        after = rest;
    }
    Some(Found { before, values, after })
}

fn is_count(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|c| c.is_ascii_digit())
}

/// The point `text` starts with, `[x, y, z]` or `(x, y, z)`, and what comes after it.
fn point(text: &str) -> Option<(&str, &str)> {
    let close = match text.chars().next()? {
        '[' => ']',
        '(' => ')',
        _ => return None,
    };
    let (point, after) = text.split_at(text.find(close)? + 1);
    let numbers = point.trim_start_matches(['[', '(']).trim_end_matches([']', ')']);
    let mut coordinates = numbers.split(", ").map(|n| n.parse::<f64>().is_ok());
    (coordinates.by_ref().take(3).filter(|ok| *ok).count() == 3 && coordinates.next().is_none()).then_some((point, after))
}

#[cfg(test)]
#[path = "mesh_messages_tests.rs"]
mod tests;
