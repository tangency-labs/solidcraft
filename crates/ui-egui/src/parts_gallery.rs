//! Insert Part gallery: the standard parts library as a grid of cards, each with a picture of the
//! part, a search box over the families, sizes and standards, and the unit system filter. A person
//! picks a part by looking at it or by typing what they want ("M2 ISO 4762" finds the socket head
//! cap screw at M2) instead of scrolling the dialog's Type list, which grows with the library.
//!
//! The gallery is a way into the Insert Part dialog, nothing more: a card hands the dialog the
//! family it names and the size the search named, and the dialog opens on them with its own size,
//! length, thread, flip and hole picks. The commands, their parameters and the engine are
//! unchanged; the search only chooses where the dialog starts.
//!
//! It is the same side card the Insert Part dialog itself is (`ui_kit::Panel`), at the right of the
//! view: the search and the unit system filter stay fixed at the top and only the cards scroll,
//! in a body no taller than [`BODY_SHARE`] of the free viewport. The unit system opens on the
//! design's own (an inch or foot design lists the inch families), and is the user's to change
//! until the design's units change.
//!
//! The pictures are drawn once per family, from the same recipe the dialog's own picture uses
//! (the family's default size at its default length), off the window thread on the desktop.

use std::collections::HashMap;

use serde_json::Value;

use crate::dialogs_parts::{self, Family};
use crate::{SolveApp, ui_kit};

/// The part a card hands to the Insert Part dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    /// The family's id in the library.
    pub family: String,
    /// The size the search named, if it named one: the dialog opens on it.
    pub size: Option<String>,
    /// The material the search named, if it named one (`m2 a2`): the dialog opens on it.
    pub grade: Option<String>,
}

/// How much of the free viewport the card's scrolling body may take: the bound `docs/ui-kit.md`
/// gives a popup that keeps its caption and actions around a scrolling body (Details, 60%).
const BODY_SHARE: f32 = 0.6;

/// The card's title-band drag, remembered with the other cards' offsets.
const DRAG_KEY: &str = "PARTS_GALLERY";

/// The gallery, kept with the app so its pictures stay drawn once they are there.
#[derive(Default)]
pub struct Gallery {
    /// Whether it is on screen.
    pub open: bool,
    /// What the search box holds.
    pub search: String,
    /// Which families the grid lists: 0 all of them, 1 the metric ones, 2 the inch ones.
    pub system: usize,
    /// The design's units the filter was last set from, so it opens on the design's own system
    /// until the design changes or the user picks another.
    units: String,
    /// The library, read once.
    lib: Option<Vec<Family>>,
    /// Each family's picture, once drawn (a family with no picture is not queued again), shared
    /// with the dialog the card opens so that part is drawn once.
    pictures: HashMap<String, Option<std::sync::Arc<ui_kit::PreviewTextures>>>,
    /// Families still to draw, with the recipe their picture is drawn from.
    queued: Vec<(String, Value)>,
    /// The pictures the drawing thread sends as it finishes them.
    #[cfg(not(target_arch = "wasm32"))]
    drawing: Option<std::sync::mpsc::Receiver<(String, Option<ui_kit::PreviewImage>)>>,
    #[cfg(not(target_arch = "wasm32"))]
    starter: crate::worker::Starter,
    /// The resource a card's picture was handed to the dialog under, while that dialog is open:
    /// freed again once it closes (`show`), so a closed dialog holds no picture of its own.
    handed: Option<String>,
}

/// Open the gallery, reading the library the first time it is asked for and starting the unit
/// system filter on the design's own.
pub fn open(app: &mut SolveApp) {
    // An empty reading is not a library: the engine may not have been ready for it, so it is read
    // again rather than kept for the rest of the session.
    if app.parts_gallery.lib.as_ref().is_none_or(Vec::is_empty) {
        app.parts_gallery.lib = Some(dialogs_parts::library_read(app));
    }
    let units = app.session.doc.units.clone();
    if app.parts_gallery.units != units {
        app.parts_gallery.units = units.clone();
        app.parts_gallery.system = system_of(&units);
    }
    app.parts_gallery.queue();
    app.parts_gallery.open = true;
}

/// The filter position a design's units ask for: metric, or inch for an inch or foot design.
fn system_of(units: &str) -> usize {
    if matches!(crate::prefs::unit_scale(units).1, "in" | "ft") { 2 } else { 1 }
}

impl Gallery {
    /// The library the gallery read, for the dialog a card opens: it need not read it again.
    pub fn library(&self) -> Option<&[Family]> {
        self.lib.as_deref()
    }

    /// Queue the picture of every family that has none yet.
    fn queue(&mut self) {
        let Some(lib) = &self.lib else { return };
        for family in lib {
            if self.pictures.contains_key(&family.id) || self.queued.iter().any(|(id, _)| *id == family.id) {
                continue;
            }
            match dialogs_parts::picture_recipe(family) {
                Some(recipe) => self.queued.push((family.id.clone(), recipe)),
                // A family the library has no shape for: nothing to draw, and nothing to retry.
                None => {
                    self.pictures.insert(family.id.clone(), None);
                }
            }
        }
    }

    /// Hand the queued pictures to the drawing thread, leaving them blank until they come back.
    #[cfg(not(target_arch = "wasm32"))]
    fn start_drawing(&mut self) {
        if self.drawing.is_some() || self.queued.is_empty() {
            return;
        }
        let queued = std::mem::take(&mut self.queued);
        let keys: Vec<String> = queued.iter().map(|(key, _)| key.clone()).collect();
        let (tx, rx) = std::sync::mpsc::channel();
        let started = self.starter.start("part pictures", queued, move |queued| {
            for (key, recipe) in queued {
                let image = std::panic::catch_unwind(|| picture(&recipe)).ok().flatten();
                if tx.send((key, image)).is_err() {
                    return;
                }
            }
        });
        match started {
            Ok(()) => {
                self.pictures.extend(keys.into_iter().map(|key| (key, None)));
                self.drawing = Some(rx);
            }
            // Asked for again once the starter has waited.
            Err(queued) => self.queued = queued,
        }
    }

    /// The web has no threads: it draws one picture a frame instead.
    #[cfg(target_arch = "wasm32")]
    fn start_drawing(&mut self) {}

    /// Whether pictures are still on their way.
    fn drawing(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.drawing.is_some()
        }
        #[cfg(target_arch = "wasm32")]
        {
            false
        }
    }
}

/// A family's picture: an insert of it with nothing chosen, head up at the origin, drawn as the
/// dialog's model view draws it.
fn picture(recipe: &Value) -> Option<ui_kit::PreviewImage> {
    let mut session = solidcraft_engine::Session::default();
    session.execute("parts.insert", recipe).ok()?;
    crate::home::thumbnail(&session)
}

/// The text `text` folded for matching: lower case, with the spaces, dashes and punctuation the
/// catalogues spell the same standard with left out, so "iso4762" finds "ISO 4762".
fn folded(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// Whether `family` is of the unit system the filter shows (0 shows every system).
fn in_system(family: &Family, system: usize) -> bool {
    match system {
        1 => family.system == "metric",
        2 => family.system == "inch",
        _ => true,
    }
}

/// The size `query` asks for, when `family` answers the rest of it: `Some(None)` for a family the
/// query matches without naming a size, `None` for a family it does not match. A word that is one
/// of the family's sizes picks that size; every other word must be in its name, its standard or
/// its id. Nothing in the query matches every family.
fn match_family(family: &Family, query: &str) -> Option<Option<String>> {
    // An inch size is named in several words (`1/2-13 UNC`), so the longest run of the query's
    // words that names one of the family's sizes is the size, and the words it used are done with.
    let words: Vec<String> = query.split_whitespace().map(folded).filter(|word| !word.is_empty()).collect();
    let sizes: Vec<_> =
        if words.is_empty() { Vec::new() } else { dialogs_parts::pitched_sizes(family).map(|(.., name)| (folded(&name), name)).collect() };
    let mut size = None;
    let mut used = vec![false; words.len()];
    let mut run = words.len();
    while run > 1 && size.is_none() {
        for start in 0..=words.len() - run {
            let joined = words[start..start + run].concat();
            if let Some((_, name)) = sizes.iter().find(|(folded, _)| *folded == joined) {
                size = Some(name.clone());
                used[start..start + run].iter_mut().for_each(|word| *word = true);
                break;
            }
        }
        run -= 1;
    }
    for (index, word) in words.iter().enumerate() {
        if used[index] {
            continue;
        }
        if let Some((_, name)) = sizes.iter().find(|(folded, _)| folded == word) {
            size = Some(name.clone());
            continue;
        }
        // A material the family comes in says what to make the part of, not whether the card is
        // the one asked for (`m2 a2` lists the M2 screws and opens on A2).
        if family.materials.iter().any(|material| folded(material) == *word) {
            continue;
        }
        let shown = dialogs_parts::family_name(family);
        let fine = dialogs_parts::fine_standards(&family.id);
        let text = [family.id.as_str(), &family.name, &shown, &family.standard, fine].map(folded).join(" ");
        if !text.contains(word.as_str()) {
            return None;
        }
    }
    Some(size)
}

/// The material the search named, out of the family's own list: the dialog opens on it.
fn match_material(family: &Family, query: &str) -> Option<String> {
    query
        .split_whitespace()
        .map(folded)
        .filter(|word| !word.is_empty())
        .find_map(|word| family.materials.iter().find(|material| folded(material) == word).cloned())
}

/// The standard as a card's pill shows it: its first one, without the notes in brackets, so it
/// fits the card and tells apart families whose names are the same ("ISO 4014" from "GOST 7798-70").
fn pill_standard(standard: &str) -> &str {
    let first = standard.split(" / ").next().unwrap_or(standard);
    first.split(" (").next().unwrap_or(first).trim()
}

/// Draw the search row and the unit system filter, which stay where they are, then the cards
/// under them, which scroll; the card clicked is handed back as the dialog's starting point.
/// `body` is the room the card's body may take, so the rows it keeps leave the cards the rest.
fn grid(
    ui: &mut egui::Ui,
    gallery: &mut Gallery,
    words: &GridWords<'_>,
    systems: &[&str; 3],
    accent: solidcraft_theme::TabAccent,
    body: f32,
    chosen: &mut Option<Pick>,
) {
    let t = solidcraft_theme::Tokens::get();
    let top = ui.cursor().top();
    let (_, search) = ui_kit::text_field_reserving(ui, &mut gallery.search, words.hint, 0.0);
    crate::scenario::publish_handle("parts_gallery:search", search.rect.center());
    ui_kit::segmented(ui, &mut gallery.system, systems, ui_kit::Segments::default());
    ui.add_space(t.space_4);
    // The rows above keep their place: the cards scroll in the room the body leaves them.
    let kept = ui.cursor().top() - top;
    let cards = (body - kept).max(t.control_height * 2.0);
    egui::ScrollArea::vertical()
        .id_salt("parts_gallery_cards")
        .max_height(cards)
        .auto_shrink([false, true])
        .show(ui, |ui| cards_list(ui, gallery, words, accent, chosen));
}

/// The cards themselves, in a grid as wide as the card, three across where they fit.
fn cards_list(ui: &mut egui::Ui, gallery: &mut Gallery, words: &GridWords<'_>, accent: solidcraft_theme::TabAccent, chosen: &mut Option<Pick>) {
    let shown: Vec<&Family> =
        gallery.lib.iter().flatten().filter(|family| in_system(family, gallery.system) && match_family(family, &gallery.search).is_some()).collect();
    if shown.is_empty() {
        ui_kit::text(ui, words.no_match, ui_kit::Text::Note(words.no_match));
        return;
    }
    let pictures: Vec<Option<ui_kit::PreviewArt>> =
        shown.iter().map(|family| gallery.pictures.get(&family.id).and_then(Option::as_ref).map(|textures| textures.art())).collect();
    let size = ui_kit::PartCardSize::Medium;
    let room = ui.available_width();
    let gap = ui_kit::PartCardSize::gap();
    let columns = size.columns_in(room);
    let width = ((room - gap * (columns - 1) as f32) / columns as f32).min(size.width() * 1.3).max(1.0);
    let span = width * columns as f32 + gap * (columns - 1) as f32;
    let left = ((room - span) / 2.0).max(0.0);
    for (row, families) in shown.chunks(columns).enumerate() {
        if row > 0 {
            ui.add_space(gap);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.add_space(left);
            for (column, family) in families.iter().enumerate() {
                let name = dialogs_parts::family_name(family);
                let standard = pill_standard(&family.standard);
                let sizes = size_range(family);
                let face = ui_kit::PartFace::Part {
                    picture: pictures.get(row * columns + column).copied().flatten(),
                    badge: (!standard.is_empty()).then_some(standard),
                    sizes: (!sizes.is_empty()).then_some(sizes.as_str()),
                };
                let card = ui_kit::PartCard { name: &name, face, size, width, selected: false, dragging: false, accent };
                let response = crate::ui_kit::part_card(ui, card);
                crate::scenario::publish_handle(&format!("parts_gallery:{}", family.id), response.rect.center());
                if response.clicked() {
                    *chosen = Some(Pick {
                        family: family.id.clone(),
                        size: match_family(family, &gallery.search).flatten(),
                        grade: match_material(family, &gallery.search),
                    });
                }
            }
        });
    }
}

/// The sizes a family comes in, as one line for its card: the first and the last, or the one it
/// has.
fn size_range(family: &Family) -> String {
    match (family.sizes.first(), family.sizes.last()) {
        (Some((first, _)), Some((last, _))) if first != last => format!("{first} – {last}"),
        (Some((only, _)), _) => only.clone(),
        _ => String::new(),
    }
}

/// The gallery's own words, translated by the caller so this module reads no language state.
struct GridWords<'a> {
    hint: &'a str,
    no_match: &'a str,
}

/// Per frame: draw the gallery while it is open, and start the dialog on the card that was clicked.
pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    // The card a dialog was started from closed itself before the dialog opened, so a card and a
    // dialog together mean another command was picked: two cards would sit on one anchor.
    if app.parts_gallery.open && app.dialog.is_some() {
        app.parts_gallery.open = false;
    }
    // The picture a card handed over is the dialog's only while it is open.
    if app.dialog.is_none()
        && let Some(resource) = app.parts_gallery.handed.take()
    {
        ctx.data_mut(|d| d.remove::<std::sync::Arc<ui_kit::PreviewTextures>>(egui::Id::unique(resource.as_str())));
    }
    if !app.parts_gallery.open {
        return;
    }
    install(app, ctx);
    let mut gallery = std::mem::take(&mut app.parts_gallery);
    gallery.start_drawing();
    let title = tr!(app, "cmd.parts_insert");
    let cancel = tr!(app, "ui.cancel");
    let icon = solidcraft_engine::find_command("parts.fastener").map_or("fastener", |c| c.icon);
    let words = GridWords { hint: tr!(app, "parts.gallery.search"), no_match: tr!(app, "parts.gallery.no_match") };
    let systems = [tr!(app, "ui.all"), tr!(app, "parts.system.metric"), tr!(app, "parts.system.inch")];
    let t = solidcraft_theme::Tokens::get();
    let accent = crate::workspace::tab_accent(&t, "MODEL");
    // The card sits where the Insert Part dialog sits, so a pick hands the view straight to it.
    let vp = crate::agent_chat::tool_space(app, crate::shell::content_rect(app, app.viewport.rect.unwrap_or_else(|| ctx.content_rect())));
    if !vp.is_finite() || !vp.is_positive() {
        app.parts_gallery = gallery;
        return;
    }
    let placement = crate::shell::editor_space(app, vp);
    let side = crate::frame::Side::Right;
    let top = crate::shell::panel_top(app, placement, placement.bottom(), side);
    let moved = crate::frame::dock_offset(ctx, DRAG_KEY);
    let docked = egui::pos2(side.anchor_x(placement), top);
    let drag_bounds = crate::shell::tool_drag_rect(app, vp);
    let anchor = crate::frame::offset_anchor(docked, moved, drag_bounds, side);
    // Two form cards wide, three Medium cards across.
    let width = (t.form_card_width * 2.0).min((docked.x - drag_bounds.left()).max(crate::frame::DIALOG_MIN_W));
    // The body is bounded, so the card keeps its size while the search narrows the list; the rows
    // it keeps and the card's own insets come off the cards' room.
    let body = (vp.height() * BODY_SHARE).max(t.control_height * 4.0);
    let panel = ui_kit::Panel::new(
        title,
        egui::Id::unique("sc_parts_gallery"),
        anchor,
        drag_bounds,
        side,
        ui_kit::Panel::feature_frame(ctx, app.ui.layout, side),
    )
    .actions("", cancel)
    .width(width)
    .body_height(Some(body));
    let mut chosen = None;
    let mut closed = false;
    panel.window(ctx).show(ctx, |ui| {
        let heading = ui_kit::FeatureOptions { icon, title, drag_key: DRAG_KEY, moved, docked, apply_label: None };
        let (shut, action) = panel.feature(ui, heading, false, true, |ui| {
            grid(ui, &mut gallery, &words, &systems, accent, body - 2.0 * t.space_12, &mut chosen);
            ui_kit::ComputeStatus { text: None, busy: false, applying: false }
        });
        closed = shut || matches!(action, ui_kit::Action::Cancel);
    });
    // A card picked closes the gallery: the dialog that opens on it is the only card left.
    if closed || chosen.is_some() {
        gallery.open = false;
    }
    let drawing = gallery.drawing();
    app.parts_gallery = gallery;
    // The pictures come in at their own pace: keep drawing until they are all here.
    if drawing || !app.parts_gallery.queued.is_empty() {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }
    if let Some(pick) = chosen {
        app.parts_pick = Some(pick);
        app.start("parts.fastener");
        hand_over(app, ctx);
    }
}

/// Keep a drawn picture, shared: the dialog a card opens can show the very same textures, so the
/// part it starts on is not drawn a second time.
fn keep(
    pictures: &mut HashMap<String, Option<std::sync::Arc<ui_kit::PreviewTextures>>>,
    ctx: &egui::Context,
    family: &str,
    image: Option<ui_kit::PreviewImage>,
) {
    let textures = image.map(|image| std::sync::Arc::new(ui_kit::PreviewTextures::load(ctx, &format!("parts_gallery:{family}"), image)));
    pictures.insert(family.to_string(), textures);
}

/// Put the picture the card drew where the dialog's model view reads it, when the dialog opens on
/// exactly that part: the card and the dialog then show one drawing, and only one is made.
fn hand_over(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(dialog) = &app.dialog else { return };
    let crate::dialogs::Kind::Part(k) = &dialog.kind else { return };
    let Some(family) = app.parts_gallery.lib.as_ref().and_then(|lib| lib.get(k.family)) else { return };
    if dialogs_parts::preview_resource_of(family, k, crate::prefs::unit_scale(&app.session.doc.units).0)
        != dialogs_parts::family_picture_resource(family)
    {
        return;
    }
    let Some(Some(picture)) = app.parts_gallery.pictures.get(&family.id) else { return };
    let picture = std::sync::Arc::clone(picture);
    let resource = dialogs_parts::family_picture_resource(family);
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(resource.as_str()), picture));
    app.parts_gallery.handed = Some(resource);
}

/// Take the pictures that are drawn: from the thread on the desktop, one a frame on the web.
fn install(app: &mut SolveApp, ctx: &egui::Context) {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(rx) = app.parts_gallery.drawing.take() {
        let mut live = true;
        loop {
            match rx.try_recv() {
                Ok((family, image)) => keep(&mut app.parts_gallery.pictures, ctx, &family, image),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    live = false;
                    break;
                }
            }
        }
        if live {
            app.parts_gallery.drawing = Some(rx);
        }
    }
    #[cfg(target_arch = "wasm32")]
    if let Some((family, recipe)) = app.parts_gallery.queued.pop() {
        let image = picture(&recipe);
        keep(&mut app.parts_gallery.pictures, ctx, &family, image);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn lib() -> Vec<Family> {
        dialogs_parts::families(&json!({"families": [
            {"family": "socket_head_cap_screw", "name": "Socket head cap screw", "standard": "ISO 4762", "system": "metric",
             "sizes": [{"size": "M2"}, {"size": "M6", "default_size": true}], "lengths": [10, 16],
             "materials": ["8.8", "10.9", "12.9", "A2", "A4", "Aluminium"]},
            {"family": "hex_nut_gost", "name": "Hex nut", "standard": "GOST 5915-70", "system": "metric",
             "sizes": [{"size": "M2"}, {"size": "M6"}], "lengths": null},
            {"family": "hex_nut_inch", "name": "Hex nut (inch)", "standard": "ASME B18.2.2", "system": "inch",
             "sizes": [{"size": "1/4-20"}], "lengths": null},
            {"family": "bearing", "name": "Deep groove ball bearing (envelope)", "standard": "ISO 15 (6000/6200/600 series)",
             "sizes": [{"size": "608"}], "lengths": null}
        ]}))
    }

    /// Pictures whose thread did not start stay queued and are drawn at a later try (#44490).
    #[test]
    fn pictures_whose_thread_did_not_start_are_asked_for_again() {
        let mut gallery = Gallery { queued: vec![("nut".into(), json!({})), ("bolt".into(), json!({}))], ..Gallery::default() };
        crate::worker::refused(|| gallery.start_drawing());
        assert!(!gallery.drawing() && gallery.pictures.is_empty());
        gallery.start_drawing();
        assert!(!gallery.drawing(), "it waits before it tries again");
        assert_eq!(gallery.queued.iter().map(|(key, _)| key.as_str()).collect::<Vec<_>>(), ["nut", "bolt"]);
        gallery.starter.waited();
        gallery.start_drawing();
        assert!(gallery.drawing() && gallery.queued.is_empty());
        let answered: Vec<String> = gallery.drawing.take().unwrap().into_iter().map(|(key, _)| key).collect();
        assert_eq!(answered, ["nut", "bolt"]);
    }

    /// A material the search names opens the dialog on it and does not hide the card (#24215).
    #[test]
    fn the_search_names_the_material() {
        let lib = lib();
        let (screw, bearing) = (&lib[0], &lib[3]);
        assert_eq!(match_material(screw, "m2 a2"), Some("A2".into()));
        assert_eq!(match_family(screw, "m2 a2"), Some(Some("M2".into())), "the card is still listed");
        assert_eq!(match_material(screw, "M2 ISO 4762"), None, "no material named");
        assert_eq!(match_material(bearing, "a2"), None, "a bearing has none");
        assert_eq!(match_family(bearing, "608 a2"), None, "and A2 does not make a bearing match");
    }

    /// An inch size is named in two words (`1/2-13 UNC`), so the whole run of them is the size,
    /// and the words it used are not then looked for in the family's text.
    #[test]
    fn the_search_names_a_multi_word_size() {
        let lib = dialogs_parts::families(&json!({"families": [
            {"family": "hex_nut_inch", "name": "Hex nut (inch)", "standard": "ASME B18.2.2", "system": "inch",
             "sizes": [{"size": "1/4-20 UNC"}, {"size": "1/2-13 UNC"}], "lengths": null},
            {"family": "hex_cap_screw_inch", "name": "Hex cap screw (inch)", "standard": "ASME B18.2.1", "system": "inch",
             "sizes": [{"size": "1/2-13 UNC"}], "lengths": [25.4]}
        ]}));
        let (nut, screw) = (&lib[0], &lib[1]);
        assert_eq!(match_family(nut, "1/2-13 UNC"), Some(Some("1/2-13 UNC".into())));
        assert_eq!(match_family(screw, "1/2-13 UNC asme"), Some(Some("1/2-13 UNC".into())), "with the standard");
        assert_eq!(match_family(nut, "1/2-13 UNC m2"), None, "a metric size is not in an inch nut");
        assert_eq!(size_range(nut), "1/4-20 UNC – 1/2-13 UNC");
        assert_eq!(size_range(&lib[1]), "1/2-13 UNC");
    }

    /// #42212: a fine size is found as the parts list writes it, alone or with its series' standard, and the dialog
    /// opens on its size and pitch. A pitch the family lacks is no match.
    #[test]
    fn the_search_names_a_fine_pitch() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let lib = dialogs_parts::library_read(&h.app);
        let of = |id: &str| lib.iter().find(|f| f.id == id).unwrap();
        for (family, query, size) in [
            ("hex_bolt", "M10x1", Some("M10x1")),
            ("hex_bolt", "m10x1.25 iso 8676", Some("M10x1.25")),
            ("hex_bolt", "ISO 8765", None),
            ("hex_bolt", "M10 iso4017", Some("M10")),
            ("hex_nut", "iso8673 M8x1", Some("M8x1")),
            ("socket_head_cap_screw", "ISO 12474 M20x1.5", Some("M20x1.5")),
        ] {
            assert_eq!(match_family(of(family), query), Some(size.map(str::to_string)), "{family}: {query}");
        }
        for (family, query) in [("socket_head_cap_screw", "M20x2"), ("hex_nut", "M10x0.75"), ("washer", "M10x1"), ("hex_nut", "ISO 12474")] {
            assert_eq!(match_family(of(family), query), None, "{family}: {query}");
        }
        h.app.parts_pick = Some(Pick { family: "hex_bolt".into(), size: Some("M10x1".into()), grade: None });
        h.app.start("parts.insert");
        h.frames(2);
        let crate::dialogs::Kind::Part(k) = &h.app.dialog.as_ref().unwrap().kind else { panic!("not Insert Part") };
        let f = &k.lib.as_ref().unwrap()[k.family];
        assert_eq!(dialogs_parts::pitched_size(f, k.size, k.pitch).as_deref(), Some("M10x1"));
    }

    /// A search names the size to open on, and every word of it must be in the part it finds:
    /// "M2 ISO 4762" is the M2 socket head cap screw, and neither the nut nor the bearing.
    #[test]
    fn the_search_names_the_size_and_the_standard_it_asks_for() {
        let lib = lib();
        let (screw, nut, inch, bearing) = (&lib[0], &lib[1], &lib[2], &lib[3]);
        assert_eq!(match_family(screw, "M2 iso4762"), Some(Some("M2".into())));
        assert_eq!(match_family(screw, "ISO 4762"), Some(None), "no size named: the dialog's own default");
        assert_eq!(match_family(nut, "M2 iso4762"), None, "the nut is no socket head cap screw");
        assert_eq!(match_family(bearing, "M2"), None, "a bearing has no M2");
        assert_eq!(match_family(inch, "1/4-20 asme"), Some(Some("1/4-20".into())));
        assert_eq!(match_family(screw, ""), Some(None), "an empty search lists every family");
        assert_eq!(match_family(bearing, "608"), Some(Some("608".into())));
    }

    /// The pill carries the standard, so two families whose names are the same are told apart.
    #[test]
    fn the_pill_carries_the_first_standard_and_no_notes() {
        assert_eq!(pill_standard("ISO 4014 / ISO 4017"), "ISO 4014");
        assert_eq!(pill_standard("ISO 15 (6000/6200/600 series)"), "ISO 15");
        assert_eq!(pill_standard("GOST 7798-70"), "GOST 7798-70");
        assert_eq!(pill_standard(""), "");
    }

    /// One unit system at a time, and both without the filter.
    #[test]
    fn the_filter_shows_one_unit_system_at_a_time() {
        let lib = lib();
        let ids = |system: usize| -> Vec<String> { lib.iter().filter(|f| in_system(f, system)).map(|f| f.id.clone()).collect() };
        assert_eq!(ids(0).len(), lib.len(), "All shows every family");
        assert!(ids(1).iter().all(|id| id != "hex_nut_inch") && ids(1).len() == lib.len() - 1);
        assert_eq!(ids(2), ["hex_nut_inch"]);
    }

    /// ISO 4035 thin hex nuts and ISO 2338 unhardened parallel pins appear in the gallery from
    /// `parts.library` with their name, pin/nut materials, search matching, and preview recipe
    /// (#32135).
    #[test]
    fn iso_thin_nuts_and_unhardened_parallel_pins_appear_in_gallery() {
        let mut s = solidcraft_engine_app::session();
        let lib = dialogs_parts::families(&s.execute("parts.library", &json!({})).unwrap());

        let thin = lib.iter().find(|f| f.id == "hex_nut_thin").expect("hex_nut_thin in gallery");
        assert!(in_system(thin, 0) && in_system(thin, 1) && !in_system(thin, 2));
        assert_eq!(dialogs_parts::family_name(thin), "Thin hex nut");
        assert_eq!(pill_standard(&thin.standard), "ISO 4035");
        assert_eq!(size_range(thin), "M3 – M36");
        assert_eq!(thin.materials, vec!["8.8", "10.9", "12.9", "A2", "A4", "Aluminium"]);
        assert_eq!(match_family(thin, "M6 iso4035"), Some(Some("M6".into())));
        assert_eq!(match_family(thin, "thin hex nut"), Some(None));
        assert_eq!(match_family(thin, "M6 iso4035 a2"), Some(Some("M6".into())));
        assert_eq!(match_material(thin, "M6 iso4035 a2"), Some("A2".into()));
        let thin_recipe = dialogs_parts::picture_recipe(thin).expect("hex_nut_thin picture recipe");
        assert!(s.scratch().execute("parts.insert", &thin_recipe).is_ok());

        let flange = lib.iter().find(|f| f.id == "hex_nut_flange").expect("hex_nut_flange in gallery");
        assert!(in_system(flange, 1) && !in_system(flange, 2));
        assert_eq!((dialogs_parts::family_name(flange), pill_standard(&flange.standard)), ("Hex flange nut".into(), "ISO 4161"));
        assert_eq!(size_range(flange), "M5 – M20");
        assert_eq!(flange.materials, thin.materials);
        assert_eq!(match_family(flange, "flange nut m8"), Some(Some("M8".into())));
        let flange_recipe = dialogs_parts::picture_recipe(flange).expect("hex_nut_flange picture recipe");
        assert!(s.scratch().execute("parts.insert", &flange_recipe).is_ok());

        let pin = lib.iter().find(|f| f.id == "parallel_pin_unhardened").expect("parallel_pin_unhardened in gallery");
        assert!(in_system(pin, 0) && in_system(pin, 1) && !in_system(pin, 2));
        assert_eq!(dialogs_parts::family_name(pin), "Parallel pin, unhardened");
        assert_eq!(pill_standard(&pin.standard), "ISO 2338");
        assert_eq!(size_range(pin), "0.6 – 50");
        assert_eq!(pin.materials, vec!["Steel", "A1", "A4"]);
        assert_eq!(match_family(pin, "2 iso2338 a1"), Some(Some("2".into())));
        assert_eq!(match_material(pin, "2 iso2338 a1"), Some("A1".into()));
        assert_eq!(match_family(pin, "unhardened pin"), Some(None));
        let pin_recipe = dialogs_parts::picture_recipe(pin).expect("parallel_pin_unhardened picture recipe");
        assert!(s.scratch().execute("parts.insert", &pin_recipe).is_ok());
    }

    /// The Torx screws appear in the gallery with their name, standard and sizes, are found by
    /// "torx", their standard and their driver's other name, and have a picture.
    #[test]
    fn hexalobular_screws_appear_in_gallery() {
        let mut s = solidcraft_engine_app::session();
        let lib = dialogs_parts::families(&s.execute("parts.library", &json!({})).unwrap());
        for (id, name, standard, range, searches) in [
            (
                "socket_head_cap_screw_hexalobular",
                "Socket head cap screw, hexalobular (Torx)",
                "ISO 14579",
                "M2 – M20",
                &["M6 iso14579", "torx M6", "M6 hexalobular cap"][..],
            ),
            ("pan_head_screw_hexalobular", "Pan head screw, hexalobular (Torx)", "ISO 14583", "M2 – M10", &["M6 iso14583", "M6 torx pan head"][..]),
            (
                "countersunk_screw_hexalobular",
                "Countersunk screw, hexalobular (Torx)",
                "ISO 14581",
                "M2 – M10",
                &["M6 iso14581", "M6 torx countersunk"][..],
            ),
        ] {
            let f = lib.iter().find(|f| f.id == id).unwrap_or_else(|| panic!("{id} in gallery"));
            assert!(in_system(f, 0) && in_system(f, 1) && !in_system(f, 2), "{id}");
            assert_eq!((dialogs_parts::family_name(f).as_str(), pill_standard(&f.standard), size_range(f).as_str()), (name, standard, range), "{id}");
            for search in searches {
                assert_eq!(match_family(f, search), Some(Some("M6".into())), "{id}: {search}");
            }
            let recipe = dialogs_parts::picture_recipe(f).unwrap_or_else(|| panic!("{id} picture recipe"));
            assert!(s.scratch().execute("parts.insert", &recipe).is_ok(), "{id}");
        }
    }

    /// The inch socket screws, set screws, small nuts and lock washers appear in the gallery with
    /// their name, standard and sizes, are found by size and by standard, and have a picture.
    #[test]
    fn inch_socket_screws_and_their_nuts_and_washers_appear_in_gallery() {
        let mut s = solidcraft_engine_app::session();
        let lib = dialogs_parts::families(&s.execute("parts.library", &json!({})).unwrap());
        for (id, name, standard, range, search) in [
            ("socket_head_cap_screw_inch", "Socket head cap screw (inch)", "ASME B18.3", "#0-80 UNF – 1-12 UNF", "#10-32 UNF socket"),
            ("button_head_cap_screw_inch", "Button head cap screw (inch)", "ASME B18.3", "#0-80 UNF – 5/8-18 UNF", "#10-32 UNF button"),
            ("countersunk_socket_screw_inch", "Countersunk socket screw, 82° (inch)", "ASME B18.3", "#0-80 UNF – 1-12 UNF", "#10-32 UNF 82"),
            ("set_screw_cup_inch", "Hex socket set screw, cup point (inch)", "ASME B18.3", "#0-80 UNF – 1-12 UNF", "#10-32 UNF cup"),
            ("machine_screw_nut_inch", "Machine screw nut, hex (inch)", "ASME B18.2.2", "#0-80 UNF – #10-32 UNF", "#10-32 UNF B18.2.2"),
            ("lock_washer_inch", "Spring lock washer, regular (inch)", "ASME B18.21.1", "#2 – 1", "#10 lock washer"),
        ] {
            let f = lib.iter().find(|f| f.id == id).unwrap_or_else(|| panic!("{id} in gallery"));
            assert!(in_system(f, 0) && !in_system(f, 1) && in_system(f, 2), "{id}");
            assert_eq!((dialogs_parts::family_name(f).as_str(), pill_standard(&f.standard), size_range(f).as_str()), (name, standard, range), "{id}");
            let size = if id == "lock_washer_inch" { "#10" } else { "#10-32 UNF" };
            assert_eq!(match_family(f, search), Some(Some(size.into())), "{id}: {search}");
            assert!(f.materials.is_empty(), "{id}: the metric classes are not an inch part's");
            let recipe = dialogs_parts::picture_recipe(f).unwrap_or_else(|| panic!("{id} picture recipe"));
            assert!(s.scratch().execute("parts.insert", &recipe).is_ok(), "{id}");
        }
    }

    /// The large and extra large washers and the coupling nut appear in the gallery with their name,
    /// standard and sizes, are found by both standards' names, and have a picture.
    #[test]
    fn large_washers_and_coupling_nuts_appear_in_gallery() {
        let mut s = solidcraft_engine_app::session();
        let lib = dialogs_parts::families(&s.execute("parts.library", &json!({})).unwrap());
        for (id, name, standard, range, searches) in [
            ("washer_large", "Plain washer, large series", "ISO 7093-1", "M3 – M36", &["M6 iso7093-1", "M6 din9021", "M6 large washer"][..]),
            ("washer_extra_large", "Plain washer, extra large series", "ISO 7094", "M5 – M36", &["M6 iso7094", "M6 extra large washer"][..]),
            ("coupling_nut", "Coupling nut", "DIN 6334", "M6 – M36", &["M6 din6334", "M6 coupling nut"][..]),
        ] {
            let f = lib.iter().find(|f| f.id == id).unwrap_or_else(|| panic!("{id} in gallery"));
            assert!(in_system(f, 0) && in_system(f, 1) && !in_system(f, 2), "{id}");
            assert_eq!((dialogs_parts::family_name(f).as_str(), pill_standard(&f.standard), size_range(f).as_str()), (name, standard, range), "{id}");
            for search in searches {
                assert_eq!(match_family(f, search), Some(Some("M6".into())), "{id}: {search}");
            }
            let recipe = dialogs_parts::picture_recipe(f).unwrap_or_else(|| panic!("{id} picture recipe"));
            assert!(s.scratch().execute("parts.insert", &recipe).is_ok(), "{id}");
        }
    }
}
