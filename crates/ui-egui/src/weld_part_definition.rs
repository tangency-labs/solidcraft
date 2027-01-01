//! What the Weld-on Parts panel takes from the user, for the registry test of the commands that open a tool
//! ([`crate::tools::REGISTRATIONS`]): every input of `weld.part.place` and `weld.part.library`, by the row it is set in.

use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Mode, Route, Visit};
use solidcraft_ui_intent::form::{Accessory, Content, Field, GeometryPick, PickOutcome};

use crate::dialogs_weld_part::{DIRECTION, PLACES};

const REVIEWER: &str = "app review, #43099";
const PANEL: &str = "weld_part";
/// What a direction may be written as.
const ROW_ALONG: [&str; 4] = ["layout.row.along[]", "layout.row.along.x", "layout.row.along.y", "layout.row.along.z"];
const GRID_ALONG: [&str; 4] = ["layout.grid.along[]", "layout.grid.along.x", "layout.grid.along.y", "layout.grid.along.z"];
const AT: [&str; 4] = ["at[][]", "at[].x", "at[].y", "at[].z"];

const PITCH: &str = "typed, as the spacing of a Rectangular Pattern is: the parts follow in the preview. A mark on the second part, as Pattern on \
                     Path has, is still to come";
const SIZE: &str = "a dimension of the maker's part, a few millimetres and read from its table: the dimensioned sketch in the panel shows it";
const ACROSS: &str = "the circle is no curve of the model, only the parts on it are there: they follow in the preview";
const TURN: &str = "typed for now: all the parts turn with it in the preview. A grip on the first part, as Circular Pattern has at the end of its \
                    arc, is still to come";
/// The key under which a table lists a length.
const LENGTH: &str = "len";
const COUNT: &str = "how many parts there are";

/// How the parts are set out: a mode of the panel each.
#[derive(Clone, Copy, PartialEq)]
enum Layout {
    Single,
    Row,
    Grid,
    Circle,
}

/// The four, in the order of the panel's row Arrange.
const LAYOUTS: [(&str, Layout); 4] = [("single", Layout::Single), ("row", Layout::Row), ("grid", Layout::Grid), ("circle", Layout::Circle)];

/// The names of the rows that take a value with the layout at `arrange` of that row.
#[cfg(test)]
pub(crate) fn rows(arrange: usize) -> std::collections::BTreeSet<String> {
    let (name, layout) = LAYOUTS[arrange];
    chosen(name, layout).unwrap().1.into_iter().collect()
}

fn id(path: &str) -> Result<NodeId, String> {
    NodeId::new(path).map_err(|e| format!("{path}: {e}"))
}

fn at(field: &str) -> Result<NodeId, String> {
    id(&format!("{PANEL}/{field}"))
}

/// A box that takes picks from the view.
fn picks(label: &'static str) -> GeometryPick<'static> {
    GeometryPick {
        label,
        prompt: "",
        help: "",
        active: false,
        filled: false,
        available: true,
        clearable: true,
        expanded: None,
        chain: None,
        listed: None,
        colour: None,
    }
}

fn system<'a>(parameter: &'a str, reason: &'a str) -> Input<'a> {
    Input { parameter: Some(parameter), route: Route::System { reason } }
}

fn panel<'a>(parameter: Option<&'a str>, field: &str) -> Result<Input<'a>, String> {
    Ok(Input { parameter, route: Route::Panel(at(field)?) })
}

fn typed<'a>(parameter: &'a str, field: &str, reason: &'a str) -> Result<Input<'a>, String> {
    Ok(Input { parameter: Some(parameter), route: Route::PanelOnly { field: at(field)?, reason, reviewer: REVIEWER } })
}

/// The panel while the part is still to be found.
fn finding(library: bool) -> Result<Mode, String> {
    let mut search = String::new();
    let search = Content::Filter { label: "Search", query: &mut search, placeholder: "ui.weld_part.search_hint" };
    let fields = [Field::content("weld_part_search", search)];
    let mut inputs = vec![panel(None, "weld_part_search")?, system("kind", "the tile clicked in the list of parts")];
    let dims = solidcraft_engine::cmd::weld_part_dimension_keys();
    let sizes: Vec<String> = dims.iter().map(|key| format!("typed.{key}")).collect();
    if !library {
        let later = ["size", "thread_name", "length", "thread", "layout", "process", "material", "material_like", "symbol", "sketch", "name"];
        let set_out = ["layout.row.count", "layout.row.pitch", "layout.grid.count[]", "layout.grid.pitch[]"];
        let circle = ["layout.circle.count", "layout.circle.diameter", "layout.circle.start_deg"];
        let all = later.into_iter().chain(set_out).chain(circle).chain(ROW_ALONG).chain(GRID_ALONG).chain(AT).chain(sizes.iter().map(String::as_str));
        inputs.extend(all.map(|key| system(key, "set once a part is chosen")));
    }
    Mode::bind(id("find")?, &id(PANEL)?, &fields, &inputs, None)
}

/// The panel with a part chosen, its rows for every kind of part at once, and the names of those rows.
fn chosen(name: &str, layout: Layout) -> Result<(Mode, Vec<String>), String> {
    let dims = solidcraft_engine::cmd::weld_part_dimension_keys();
    // (the length has a row of its own, whatever its key)
    let mut sizes: Vec<(String, String, String)> =
        dims.iter().filter(|key| **key != LENGTH).map(|key| (format!("typed.{key}"), format!("weld_part_{key}"), String::new())).collect();
    let (mut thread_form, mut size, mut length, mut head, mut material, mut arrange, mut process) = (0, 0, 0, 0, 0, 0, 0);
    let [mut thread_name, mut length_text, mut metal, mut count, mut pitch, mut count2, mut pitch2, mut diameter, mut start] =
        <[String; 9]>::default();
    let (mut modeled, mut no_symbol, mut longest) = (false, false, false);

    let mut inputs = vec![
        system("kind", "the tile clicked before"),
        system("material_like", "the listed metal that stood in the row when another name was typed"),
        system("sketch", "always: a part in the view follows the sketch on its face"),
        system("name", "the part's own; renamed in the Browser"),
        panel(None, "weld_part_thread_form")?,
        panel(Some("size"), "weld_part_size")?,
        panel(Some("thread_name"), "weld_part_thread")?,
        panel(Some("length"), "weld_part_length")?,
        // (a screw welded on its head has nothing under it: the row stands in place of that box)
        panel(None, "weld_part_head")?,
        panel(Some("material"), "weld_part_material")?,
        panel(Some("layout"), "weld_part_arrange")?,
        panel(Some("thread"), "weld_part_modeled")?,
        panel(Some("process"), "weld_part_welding")?,
        panel(Some("symbol"), "weld_part_no_symbol")?,
        Input { parameter: None, route: Route::PickGroup { field: at(PLACES)?, role: id("places")?, parameters: &AT } },
    ];
    let mut rows = vec![
        Field::segments("weld_part_thread_form", "ui.weld_part.thread", &mut thread_form, &[], &[]),
        Field::choice("weld_part_size", "Size", &mut size, &[]),
        Field::text("weld_part_thread", "ui.weld_part.thread_name", &mut thread_name, ""),
        Field::typed_choice("weld_part_length", "Length", &mut length, &[], &mut length_text, true),
        Field::segments("weld_part_head", "ui.weld_part.welded", &mut head, &[], &[]),
        Field::typed_choice("weld_part_material", "Material", &mut material, &[], &mut metal, false),
        Field::choice("weld_part_arrange", "ui.weld_part.arrange", &mut arrange, &[]),
        Field::toggle("weld_part_modeled", "parts.thread.modeled", &mut modeled),
        Field::choice("weld_part_welding", "ui.weld_part.welding", &mut process, &[]),
        Field::toggle("weld_part_no_symbol", "ui.weld_part.no_symbol", &mut no_symbol),
    ];
    let own_row = format!("typed.{LENGTH}");
    if dims.contains(LENGTH) {
        inputs.push(system(&own_row, "the length has its own input"));
    }
    for (parameter, field, text) in &mut sizes {
        inputs.push(typed(parameter, field, SIZE)?);
        rows.push(Field::expr(field, "", text, ""));
    }

    let counted = |parameter: Option<&'static str>, field: &str| -> Result<Input<'static>, String> {
        Ok(Input { parameter, route: Route::NonSpatial { field: at(field)?, reason: COUNT } })
    };
    let directed = |parameters: &'static [&'static str]| -> Result<Input<'static>, String> {
        Ok(Input { parameter: None, route: Route::PickGroup { field: at(DIRECTION)?, role: id("direction")?, parameters } })
    };
    if layout != Layout::Single {
        rows.push(Field::expr("weld_part_count", "ui.weld_part.count", &mut count, ""));
    }
    if matches!(layout, Layout::Row | Layout::Grid) {
        rows.push(Field::expr("weld_part_spacing", "ui.weld_part.pitch", &mut pitch, ""));
        rows.push(Field::toggle("weld_part_longest", "ui.weld_part.along_longest", &mut longest));
        inputs.push(panel(None, "weld_part_longest")?);
    }
    if layout == Layout::Row {
        inputs.extend([counted(Some("layout.row.count"), "weld_part_count")?, typed("layout.row.pitch", "weld_part_spacing", PITCH)?]);
        inputs.push(directed(&ROW_ALONG)?);
    } else {
        inputs.extend(["layout.row.count", "layout.row.pitch"].into_iter().chain(ROW_ALONG).map(|key| system(key, "only in a row")));
    }
    if layout == Layout::Grid {
        rows.push(Field::expr("weld_part_count2", "ui.weld_part.count2", &mut count2, ""));
        rows.push(Field::expr("weld_part_spacing2", "ui.weld_part.pitch2", &mut pitch2, ""));
        inputs.extend([counted(Some("layout.grid.count[]"), "weld_part_count")?, counted(None, "weld_part_count2")?]);
        inputs.push(typed("layout.grid.pitch[]", "weld_part_spacing", PITCH)?);
        inputs.push(Input { parameter: None, route: Route::PanelOnly { field: at("weld_part_spacing2")?, reason: PITCH, reviewer: REVIEWER } });
        inputs.push(directed(&GRID_ALONG)?);
    } else {
        inputs.extend(["layout.grid.count[]", "layout.grid.pitch[]"].into_iter().chain(GRID_ALONG).map(|key| system(key, "only in a grid")));
    }
    if layout == Layout::Circle {
        rows.push(Field::expr("weld_part_diameter", "Diameter", &mut diameter, ""));
        rows.push(Field::expr("weld_part_start", "Start angle", &mut start, ""));
        inputs.push(counted(Some("layout.circle.count"), "weld_part_count")?);
        inputs.push(typed("layout.circle.diameter", "weld_part_diameter", ACROSS)?);
        inputs.push(typed("layout.circle.start_deg", "weld_part_start", TURN)?);
    } else {
        let circle = ["layout.circle.count", "layout.circle.diameter", "layout.circle.start_deg"];
        inputs.extend(circle.map(|key| system(key, "only on a circle")));
    }

    let named = rows.iter().map(|row| row.id.to_owned()).collect();
    let (place, way) = (picks(PLACES), picks(DIRECTION));
    let (mut placed, mut turned) = (PickOutcome::default(), PickOutcome::default());
    let mut visit = Visit::new(id(PANEL)?).batch(&rows)?;
    visit = visit.resolved_pick(at(PLACES)?, &Field::accessory("places", Accessory::GeometryPick(&place, &mut placed)))?;
    if matches!(layout, Layout::Row | Layout::Grid) {
        visit = visit.resolved_pick(at(DIRECTION)?, &Field::accessory("direction", Accessory::GeometryPick(&way, &mut turned)))?;
    }
    Ok((visit.finish(id(name)?, &inputs, None)?, named))
}

/// `weld.part.place`: the part is found first, then set out.
pub(crate) fn place() -> Result<(NodeId, Vec<Mode>), String> {
    let modes =
        std::iter::once(finding(false)).chain(LAYOUTS.map(|(name, layout)| chosen(name, layout).map(|(mode, _)| mode))).collect::<Result<_, _>>()?;
    Ok((id(PANEL)?, modes))
}

/// `weld.part.library`: started from the app it opens the same panel, with the list of parts.
pub(crate) fn library() -> Result<(NodeId, Vec<Mode>), String> {
    Ok((id(PANEL)?, vec![finding(true)?]))
}
