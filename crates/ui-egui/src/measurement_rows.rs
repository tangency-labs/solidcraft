//! What a selection measures ([`measure`]) and what that says: the names of its rows, their order and
//! what each measures ([`groups`]). The Measure panel shows all of them and quick measurement picks a
//! few out of the same list ([`quick`]), so that it says nothing the panel leaves out and one number
//! never goes by two names.

use serde_json::{Value, json};
use solidcraft_engine::doc::progress;
use solidcraft_engine::{Sel, Session};
use solidcraft_kernel::api::Vec3;

use crate::dialogs::{Shown, between_points, measured_circle, shown_distance, vec3_of};
use crate::measured::Quantity;

/// The names of a pair's X, Y and Z offsets.
pub(crate) const AXIS_OFFSETS: [&str; 3] = ["ΔX", "ΔY", "ΔZ"];

pub(crate) struct Row {
    /// Which row it is, whatever the language.
    pub(crate) key: &'static str,
    pub(crate) name: String,
    pub(crate) value: Quantity,
    /// What the view draws when this row is chosen, for the rows there is a choice of: one of a pair's
    /// distances, or a single circle's diameter or radius.
    pub(crate) shows: Option<Shown>,
    /// The `value` of `measurement.add` that keeps this row with the design; none for what no kept
    /// measurement measures, such as an offset, a perimeter or a position.
    pub(crate) keeps: Option<&'static str>,
}

impl Row {
    fn new(key: &'static str, name: &str, value: Quantity) -> Row {
        let keeps = match key {
            "distance" | "distance_mm" => Some("distance"),
            "max" => Some("max_distance"),
            "center_distance" | "angle" | "diameter" | "radius" | "length" | "area" | "volume" => Some(key),
            _ => None,
        };
        Row { key, name: name.to_owned(), value, shows: None, keeps }
    }

    /// Is it how far apart a pair's ends are along an axis?
    pub(crate) fn is_offset(&self) -> bool {
        AXIS_OFFSETS.contains(&self.key)
    }
}

/// Picks added up into a total, at most.
const MAX_SUMMED: usize = 200;

/// Measures `picks`: [`Session::measure_items`], and for several edges or sketch curves, or several
/// faces or sketch regions, their `count` and `total_length_mm` or `total_area_mm2`. Picks the session doesn't measure together (three edges
/// that make no loop, say) keep its reason in `error`, beside the total and what each measures alone.
/// A whole circle picked as the pieces of its rim is one edge: alone it measures as that circle, among
/// others it counts once. Told to stop, as quick measurement is when the selection changes, it measures
/// no further pick and gives nothing worth showing.
pub(crate) fn measure(session: &Session, picks: &[Sel]) -> Value {
    let mut r = session.measure_items(picks);
    let lengths = crate::quick_measure::length_selection(picks);
    let areas = picks.iter().all(|s| matches!(s, Sel::Face { .. } | Sel::CutFace { .. } | Sel::Profile { .. }));
    if !(lengths || areas) || !(2..=MAX_SUMMED).contains(&picks.len()) {
        return r;
    }
    let alone = |pick: &Sel| session.measure_items(std::slice::from_ref(pick));
    let measured: Option<Vec<Value>> = match r["items"].as_array() {
        Some(items) if items.len() == picks.len() => Some(items.clone()),
        _ => picks.iter().map(|pick| if progress::cancelled() { None } else { alone(pick)["items"].get(0).cloned() }).collect(),
    };
    let mut each: Vec<(&Sel, Value)> = Vec::new();
    for pick in picks.iter().zip(measured.unwrap_or_default()) {
        if !each.iter().any(|other| same_rim(other, &pick)) {
            each.push(pick);
        }
    }
    if let [(only, _)] = each.as_slice() {
        return alone(only);
    }
    let size = |item: &Value| {
        let keys: &[&str] = if lengths { &["length_mm", "circumference", "arc_length"] } else { &["area_mm2"] };
        keys.iter().find_map(|key| item[*key].as_f64())
    };
    let Some(sum) = each.iter().map(|(_, item)| size(item)).sum::<Option<f64>>().filter(|_| !each.is_empty()) else { return r };
    r["count"] = json!(each.len());
    r[if lengths { "total_length_mm" } else { "total_area_mm2" }] = json!(sum);
    if r["items"].is_null() {
        r["items"] = each.into_iter().map(|(_, item)| item).collect();
    }
    r
}

/// Are two measured picks pieces of one circle's rim? The kernel can have a rim in several edges, and
/// each measures as the whole circle; a sketch's circle is one curve already.
fn same_rim((a, x): &(&Sel, Value), (b, y): &(&Sel, Value)) -> bool {
    let body = |pick: &Sel| match pick {
        Sel::Edge { body, .. } | Sel::CutEdge { body, .. } => Some(body.clone()),
        _ => None,
    };
    let circle = |item: &Value| {
        item.get("circumference")?;
        Some((vec3_of(&item["center"])?.into(), vec3_of(&item["axis"])?.into(), item["radius"].as_f64()?))
    };
    let (Some(x), Some(y)) = (circle(x), circle(y)) else { return false };
    body(a).is_some() && body(a) == body(b) && cad_geom::cylinder::circles_coincide(x, y, 1e-6 * (1.0 + x.2.abs()))
}

/// What a group of rows is about.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum About {
    /// How three or more round items are spaced.
    Spacing,
    /// The inside of the loop that the picked edges close.
    Loop,
    /// How two items stand to each other.
    Pair,
    /// Several items added up.
    Together,
    /// One item, by its place among one or two.
    Item(usize),
}

pub(crate) struct Group {
    pub(crate) about: About,
    pub(crate) rows: Vec<Row>,
}

/// Everything the measurement `r` ([`measure`]) says, in the order the panel lists it: what the picks
/// give together, then each of one or two on its own. `show` is the distance chosen and `part_axes`
/// asks for its offsets along the part's own axes, as in [`pair`]. The panel adds what quick measurement never shows: a list of more than two items and a face's
/// second moments of area.
pub(crate) fn groups(r: &Value, show: Option<Shown>, part_axes: bool) -> Vec<Group> {
    let together =
        [(About::Spacing, spacing(&r["spacing"])), (About::Loop, enclosed(r)), (About::Pair, pair(r, show, part_axes)), (About::Together, total(r))];
    let mut groups: Vec<Group> = together.into_iter().filter(|(_, rows)| !rows.is_empty()).map(|(about, rows)| Group { about, rows }).collect();
    if let Some(items @ ([_] | [_, _])) = r["items"].as_array().map(Vec::as_slice) {
        let circle = measured_circle(r).is_some();
        let shows = |row: Row| match row.key {
            "diameter" if circle => Row { shows: Some(Shown::Diameter), ..row },
            "radius" if circle => Row { shows: Some(Shown::Radius), ..row },
            _ => row,
        };
        groups.extend(items.iter().enumerate().map(|(i, it)| Group { about: About::Item(i), rows: item(it).into_iter().map(shows).collect() }));
    }
    groups
}

/// The few of [`groups`]' rows that quick measurement shows: the answer to what the selection asks,
/// without what follows from another row. One item is asked for its size, two for how they stand to
/// each other, holes for how they are spaced, more of anything else for what they come to. The rest is
/// left to the panel. The X, Y and Z offsets come with a click (`offsets`).
pub(crate) fn quick(r: &Value, offsets: bool) -> Vec<Row> {
    let items = r["items"].as_array().map(Vec::as_slice).unwrap_or_default();
    let groups = groups(r, None, false);
    let has = |about: About| groups.iter().any(|group| group.about == about);
    // Whole circles and round walls: where they are matters, not the length of their rims added up. Arcs
    // can be a path instead, or go round an opening.
    let circles = items.iter().all(|it| it.get("circumference").is_some());
    let spaced = circles && !has(About::Loop) && matches!(r["spacing"]["pattern"].as_str(), Some("line" | "circle"));
    let placed = spaced || circles && has(About::Pair);
    let answers = |about: About, row: &Row| match about {
        About::Spacing => spaced && !matches!(row.key, "spacing_gap" | "spacing_gap_angle"),
        About::Loop => true,
        About::Pair => row.key != "max" && (offsets || !row.is_offset()),
        // Two edges' total length was asked for (#6560), two faces' total area was not.
        About::Together => !placed && (items.len() > 2 || row.key != "total_area"),
        About::Item(_) => items.len() == 1 && !matches!(row.key, "outer_perimeter_mm" | "inner_perimeter_mm"),
    };
    let rows = groups.into_iter().flat_map(|group| group.rows.into_iter().map(move |row| (group.about, row)));
    rows.filter(|(about, row)| answers(*about, row)).map(|(_, row)| row).collect()
}

/// The spacing of three or more round items (#10170): each neighbouring pair's gap in order (the items
/// numbered as the panel lists them), the span or the pitch circle, and whether the gaps are even.
fn spacing(sp: &Value) -> Vec<Row> {
    if !sp.is_object() {
        return Vec::new();
    }
    let format = solidcraft_ui_text::format;
    let order: Vec<u64> = sp["order"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
    let odd = |g: usize| sp["odd_gaps"].as_array().is_some_and(|o| o.iter().any(|v| v.as_u64() == Some(g as u64)));
    let mut rows = Vec::new();
    for (g, gap) in sp["gaps"].as_array().into_iter().flatten().filter_map(Value::as_f64).enumerate() {
        // The panel numbers the items from 1, in the order they were picked.
        let number = |k: usize| order.get(k % order.len().max(1)).map(|i| (i + 1).to_string()).unwrap_or_default();
        let (from, to) = (number(g), number(g + 1));
        let between = [("from", from.as_str()), ("to", to.as_str())];
        let name = if odd(g) { "measure.spacing_gap_odd" } else { "measure.spacing_gap" };
        rows.push(Row::new("spacing_gap", &format(name, &between), Quantity::Mm(gap, 1)));
        if let Some(angle) = sp["angle_deg"].get(g).and_then(Value::as_f64) {
            rows.push(Row::new("spacing_gap_angle", &format("measure.spacing_gap_angle", &between), Quantity::Degrees(angle)));
        }
    }
    if let (Some("circle"), Some(d)) = (sp["pattern"].as_str(), sp["pcd"].as_f64()) {
        rows.push(Row::new("spacing_pcd", tr!("measure.spacing_pcd"), Quantity::Mm(d, 1)));
    } else if let Some(span) = sp["span"].as_f64() {
        rows.push(Row::new("spacing_span", tr!("measure.spacing_span"), Quantity::Mm(span, 1)));
    }
    let (even, pitch) = match (sp["even"].as_bool() == Some(true), sp["pitch"].as_f64()) {
        (true, Some(pitch)) => (tr!("measure.spacing_even"), Quantity::Mm(pitch, 1)),
        (_, Some(pitch)) => (tr!("measure.spacing_uneven_most"), Quantity::Mm(pitch, 1)),
        _ => (tr!("measure.spacing_uneven"), Quantity::Nothing),
    };
    rows.push(Row::new("spacing_even", even, pitch));
    rows.extend(sp["angle_pitch_deg"].as_f64().map(|angle| Row::new("spacing_angle", tr!("measure.spacing_angle"), Quantity::Degrees(angle))));
    rows
}

/// One measured item: the diameter, radius and length of a round one (its circumference, or an arc's
/// length and angle), a slot's sizes, a straight edge's length, a face's area and perimeter, a
/// point's position, a closed body's volume.
pub(crate) fn item(it: &Value) -> Vec<Row> {
    let mm = |v: &Value| Quantity::Mm(v.as_f64().unwrap_or(0.0), 1);
    let place = |v: &Value| vec3_of(v).map(|v| [v.x, v.y, v.z]);
    let position = |v: &Value| place(v).map(|at| Row::new("position", tr!("Position"), Quantity::Position(at)));
    let round = it.get("diameter").is_some();
    // A round edge's length is its circumference or its arc length; a round face has no length.
    let around = |key, name: &str, value| Row { keeps: it.get("length_mm").map(|_| "length"), ..Row::new(key, name, value) };
    let mut rows = Vec::new();
    if round {
        rows.push(Row::new("diameter", tr!("Diameter"), mm(&it["diameter"])));
        rows.push(Row::new("radius", tr!("Radius"), mm(&it["radius"])));
        if it.get("circumference").is_some() {
            rows.push(around("circumference", tr!("Circumference"), mm(&it["circumference"])));
        } else if let Some(angle) = it["angle_deg"].as_f64() {
            rows.push(around("arc_length", tr!("Arc length"), mm(&it["arc_length"])));
            rows.push(Row::new("angle", solidcraft_ui_text::tr_label("Angle"), Quantity::Degrees(angle)));
        }
    }
    if let Some(slot) = it.get("slot") {
        rows.push(Row::new("slot_width", tr!("Slot width"), mm(&slot["width"])));
        rows.push(Row::new("slot_centers", tr!("Centre to centre"), mm(&slot["center_distance"])));
        rows.push(Row::new("slot_length", tr!("Overall length"), mm(&slot["overall_length"])));
    }
    match it["type"].as_str() {
        Some("edge" | "sketch_curve") if !round => rows.push(Row::new("length", tr!("Length"), mm(&it["length_mm"]))),
        Some("face" | "profile") => {
            rows.push(Row::new("area", tr!("Area"), Quantity::Mm(it["area_mm2"].as_f64().unwrap_or(0.0), 2)));
            for (key, name) in [
                ("perimeter_mm", tr!("measure.perimeter")),
                ("outer_perimeter_mm", tr!("measure.perimeter_outer")),
                ("inner_perimeter_mm", tr!("measure.perimeter_inner")),
            ] {
                if it.get(key).is_some() {
                    rows.push(Row::new(key, name, mm(&it[key])));
                }
            }
        }
        Some("vertex" | "sketch_point" | "point") => rows.extend(position(&it["position"])),
        Some("plane") => {
            rows.extend(position(&it["point"]));
            rows.extend(place(&it["normal"]).map(|normal| Row::new("normal", "Normal", Quantity::Direction(normal))));
        }
        Some("axis") => {
            rows.extend(position(&it["origin"]));
            rows.extend(place(&it["direction"]).map(|along| Row::new("direction", "Direction", Quantity::Direction(along))));
        }
        // An open surface has none.
        Some("body") => {
            rows.extend(it["volume_mm3"].as_f64().map(|v| Row::new("volume", solidcraft_ui_text::tr_by_id("Volume"), Quantity::Mm(v, 3))))
        }
        _ => {}
    }
    rows
}

/// Two items together: the distance between them, its X, Y and Z offsets where it runs between two
/// points, and the angle. Where one has a centre there are three distances to choose from, to the
/// centre and the least and the greatest; `show` is the one chosen, as in [`shown_distance`]. With
/// `part_axes`, two faces of one part give the offsets along the world's axes and, with their sign from
/// the first to the second, along the part's own ([`part_offsets`]).
fn pair(r: &Value, show: Option<Shown>, part_axes: bool) -> Vec<Row> {
    let Some([a, b]) = r["items"].as_array().map(Vec::as_slice) else { return Vec::new() };
    let mm = |key: &str| r.get(key).and_then(Value::as_f64).map(|v| Quantity::Mm(v, 1));
    let mut rows = Vec::new();
    if let Some(centre) = mm("center_distance") {
        let choice = |key, name, value, which| Row { shows: Some(which), ..Row::new(key, name, value) };
        rows.push(choice("center_distance", centre_distance_name(a, b), centre, Shown::Centre));
        rows.extend(mm("distance_mm").map(|least| choice("distance_mm", tr!("Min"), least, Shown::Min)));
        rows.extend(mm("max").map(|greatest| choice("max", tr!("Max"), greatest, Shown::Max)));
    } else {
        rows.extend(mm("distance_mm").map(|distance| Row::new("distance", tr!("Distance"), distance)));
    }
    let part = part_offsets(r, show).filter(|_| part_axes);
    if let Some((_, _, from, to)) = shown_distance(r, show).filter(|(which, ..)| part.is_some() || between_points(r, *which)) {
        let name = |axis: &str| if part.is_some() { tr!("measure.world_offset", axis = axis) } else { axis.to_owned() };
        rows.extend(AXIS_OFFSETS.into_iter().zip(axis_offsets(from, to)).map(|(axis, v)| Row::new(axis, &name(axis), Quantity::Mm(v, 1))));
    }
    if let Some((name, offsets)) = part {
        rows.push(Row::new("part_frame", &tr!("measure.part_frame", name = name), Quantity::Nothing));
        let along = ["part_x", "part_y", "part_z"].into_iter().zip(AXIS_OFFSETS).zip(offsets);
        rows.extend(along.map(|((key, axis), v)| Row::new(key, &tr!("measure.part_offset", axis = axis), Quantity::Mm(v, 1))));
    }
    rows.extend(r["angle_deg"].as_f64().map(|angle| Row::new("angle", solidcraft_ui_text::tr_label("Angle"), Quantity::Degrees(angle))));
    rows
}

/// The name of the part whose two faces are measured, and how far the second is from the first along
/// the part's own X, Y and Z: of the distance shown, even when the one chosen (`show`) is unavailable.
pub(crate) fn part_offsets(r: &Value, show: Option<Shown>) -> Option<(&str, [f64; 3])> {
    let part = r.get("part_offsets")?;
    let key = match shown_distance(r, show)?.0 {
        Shown::Min => "delta",
        Shown::Max => "max_delta",
        Shown::Centre => "center_delta",
        Shown::Diameter | Shown::Radius => return None,
    };
    Some((part.get("name")?.as_str()?, vec3_of(part.get(key)?)?.into()))
}

/// Does the pair's distance have X, Y and Z offsets in the panel, and so in the view?
pub(crate) fn shows_offsets(r: &Value, show: Option<Shown>, part_axes: bool) -> bool {
    pair(r, show, part_axes).iter().any(Row::is_offset)
}

/// The area inside edges that make a closed flat loop, and the length round it.
fn enclosed(r: &Value) -> Vec<Row> {
    let value = |key: &str, power| r["enclosed"][key].as_f64().map(|v| Quantity::Mm(v, power));
    let area = value("area_mm2", 2).map(|v| Row::new("enclosed_area_mm2", tr!("measure.enclosed_area"), v));
    let perimeter = value("perimeter_mm", 1).map(|v| Row::new("enclosed_perimeter_mm", tr!("measure.perimeter"), v));
    area.into_iter().chain(perimeter).collect()
}

/// The length of several edges or the area of several faces, added up. The length of a loop's edges is
/// its perimeter ([`enclosed`]) and not given again.
fn total(r: &Value) -> Vec<Row> {
    let count = r["count"].as_u64().unwrap_or_default().to_string();
    let row = |key, name: &str, count: String, value| Row::new(key, &format!("{name} ({count})"), value);
    let length = r["total_length_mm"].as_f64().filter(|_| !r["enclosed"].is_object());
    let length = length.map(|mm| row("total_length", tr!("measure.total_length"), tr!("measure.quick_edges", count = &count), Quantity::Mm(mm, 1)));
    let area = r["total_area_mm2"].as_f64();
    let area = area.map(|mm2| row("total_area", tr!("measure.total_area"), tr!("measure.quick_faces", count = &count), Quantity::Mm(mm2, 2)));
    length.into_iter().chain(area).collect()
}

/// How far apart a measured distance's two ends `a` and `b` are along X, Y and Z, each without its sign.
fn axis_offsets(a: Vec3, b: Vec3) -> [f64; 3] {
    let delta = b - a;
    [delta.x.abs(), delta.y.abs(), delta.z.abs()]
}

/// The name of a pair's distance to a centre: between two, or from what the other item is, which has
/// no centre of its own.
fn centre_distance_name(a: &Value, b: &Value) -> &'static str {
    let other = if a.get("round").is_none() { a } else { b };
    match other["type"].as_str() {
        _ if other.get("round").is_some() => tr!("Centre to centre"),
        Some("vertex" | "sketch_point" | "point") => tr!("measure.point_to_centre"),
        Some("edge" | "sketch_curve" | "axis") => tr!("measure.line_to_centre"),
        _ => tr!("measure.plane_to_centre"),
    }
}

/// Says that a pair's least distance is approximate, and why, as the measurement gives it
/// (`closest_exact`, `closest_note`); none for an exact one.
pub(crate) fn approximate_note(r: &Value) -> Option<String> {
    if r["closest_exact"].as_bool() != Some(false) {
        return None;
    }
    let note = r["closest_note"].as_str().unwrap_or_default();
    // The note starts with "approximate" itself.
    let reason = note.strip_prefix("approximate").unwrap_or(note).trim_start_matches([',', ':', ' ']);
    Some(if reason.is_empty() { tr!("measure.closest_approximate").to_string() } else { tr!("measure.closest_approximate_why", reason = reason) })
}

#[cfg(test)]
mod tests {
    use super::{Row, pair};
    use crate::dialogs::Shown;
    use serde_json::{Value, json};

    /// The names of a pair's rows.
    fn names(a: &Value, b: &Value, show: Option<Shown>) -> Vec<String> {
        let r = json!({"items": [a, b], "measure": "center", "center_distance": 5, "center_from": [0, 0, 0], "center_to": [3, 4, 0],
            "distance_mm": 3, "from": [0, 0, 0], "to": [3, 0, 0], "max": 7, "max_from": [0, 0, 0], "max_to": [7, 0, 0]});
        pair(&r, show, false).into_iter().map(|row: Row| row.name).collect()
    }

    /// A distance to a centre is named after what it runs from, whichever is picked first: only two
    /// round items go from centre to centre.
    #[test]
    fn a_centre_distance_is_named_after_both_of_its_ends() {
        let circle = json!({"type": "sketch_curve", "round": "circle"});
        for (other, name) in [
            (json!({"type": "edge", "round": "arc"}), tr!("Centre to centre")),
            (json!({"type": "face", "round": "cylinder"}), tr!("Centre to centre")),
            (json!({"type": "edge"}), tr!("measure.line_to_centre")),
            (json!({"type": "axis"}), tr!("measure.line_to_centre")),
            (json!({"type": "vertex"}), tr!("measure.point_to_centre")),
            (json!({"type": "face"}), tr!("measure.plane_to_centre")),
            (json!({"type": "plane"}), tr!("measure.plane_to_centre")),
        ] {
            assert_eq!(names(&circle, &other, None)[..3], [name, tr!("Min"), tr!("Max")], "{other}");
            assert_eq!(names(&other, &circle, None)[0], name, "{other} picked first");
        }
        // A hole's wall is as round as its rim.
        let wall = json!({"type": "face", "round": "cylinder"});
        assert_eq!(names(&wall, &json!({"type": "edge"}), None)[0], tr!("measure.line_to_centre"));
    }

    /// The offsets go with a distance between two points or centres, not with one whose ends are
    /// wherever it falls.
    #[test]
    fn offsets_are_only_between_definite_points() {
        let (circle, line, point) = (json!({"type": "edge", "round": "circle"}), json!({"type": "edge"}), json!({"type": "vertex"}));
        let offsets = |a: &Value, b: &Value, show| names(a, b, show).iter().filter(|name| name.starts_with('Δ')).count();
        assert_eq!(offsets(&circle, &circle, None), 3);
        assert_eq!(offsets(&circle, &point, Some(Shown::Centre)), 3);
        assert_eq!(offsets(&circle, &circle, Some(Shown::Min)), 0);
        assert_eq!(offsets(&circle, &line, None), 0);
    }
}
