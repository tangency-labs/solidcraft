//! The start page as a component: a rail of entries beside a titled body (action tiles, the
//! recent files and the samples, or a section of the host's tiles or reviews). The host gives
//! every label, icon, thumbnail and what each entry stands for (`A`); [`show`] draws the page and
//! returns the entry chosen this frame, which the host runs. Nothing here knows the app.
//!
//! Tiles and samples take a host [`Icon`] (a kit icon name, a texture or the host's painter);
//! context menus use the shared Item definition. Thumbnails are textures the host made.

use std::borrow::Cow;

use egui::vec2;

pub use crate::Icon;
use crate::{FileView, RecoveryMessage};
use solidcraft_theme::Tokens;

/// Text the host gives: borrowed when it has it, owned when it formatted it this frame.
pub type Label<'a> = Cow<'a, str>;

/// The whole page. `id` names it (`{id}:page`, `{id}:back`, `{id}:recent:N`, `{id}:sample:N`…).
pub struct Page<'a, A> {
    pub id: &'a str,
    /// The narrow layout's menu title, standing for the rail.
    pub name: Label<'a>,
    /// Whether the page takes input (not while a file picker or a load is up).
    pub interactive: bool,
    /// Left out when there is no document to go back to (the page shown at launch).
    pub back: Option<Back<'a, A>>,
    pub rail: Vec<RailItem<'a, A>>,
    /// A header with the host's mark and name, drawn in place of the title and hint.
    pub hero: Option<Hero<'a>>,
    pub title: Label<'a>,
    pub hint: Label<'a>,
    /// An error shown under the hint.
    pub error: Option<Label<'a>>,
    pub body: Body<'a, A>,
}

/// The product's header (see [`FileView::hero`]).
pub struct Hero<'a> {
    pub name: Label<'a>,
    /// Draws the mark `height` high, centred on the point, on a surface of the given colour.
    pub mark: &'a dyn Fn(&egui::Painter, egui::Pos2, f32, egui::Color32),
}

/// The rail's first row, back to the open document.
pub struct Back<'a, A> {
    /// The label, with `{name}` for the document's name.
    pub template: Label<'a>,
    pub document: Label<'a>,
    pub shortcut: Label<'a>,
    pub chosen: A,
    /// Escape chooses the row too, while none of the page's own menus is open. Off for a host
    /// that handles Escape itself, for example to close its own windows over the page first.
    pub escape: bool,
}

pub enum RailItem<'a, A> {
    Entry(RailEntry<'a, A>),
    Separator,
}

pub struct RailEntry<'a, A> {
    pub id: Label<'a>,
    pub label: Label<'a>,
    /// The key hint drawn at the row's end (empty for none).
    pub shortcut: Label<'a>,
    pub selected: bool,
    pub enabled: bool,
    pub chosen: A,
}

pub enum Body<'a, A> {
    /// Boxed: the start section is far larger than the other bodies.
    Start(Box<Start<'a, A>>),
    Tiles(Tiles<'a, A>),
    Reviews(Reviews<'a, A>),
}

/// The start section: an optional recovery banner, the action tiles, the recent files and the
/// samples.
pub struct Start<'a, A> {
    pub banner: Option<Banner<'a, A>>,
    /// Empty for tiles with no heading.
    pub actions_title: Label<'a>,
    pub actions: Tiles<'a, A>,
    /// A second row of tiles under the first, opened and closed with a slide: the recent files
    /// move down to make room and the tiles fade in one after another, the last of the row first.
    pub more: Option<More<'a, A>>,
    pub recent_title: Label<'a>,
    /// Shown when there are no recent files.
    pub recent_empty: Label<'a>,
    pub recent: Vec<Recent<'a, A>>,
    pub samples_title: Label<'a>,
    /// Empty for a page with no samples section.
    pub samples: Vec<Sample<'a, A>>,
}

/// The second row of the start page's tiles.
pub struct More<'a, A> {
    pub tiles: Tiles<'a, A>,
    /// Whether the row is meant to be there; the page moves toward it over a short time.
    pub open: bool,
    /// Chosen when the faded page around the primary tile and the row is clicked. While the row
    /// is open the rest of the page is faded back, so the row stands out.
    pub dismiss: A,
}

/// A grid of action tiles; `grid` keeps its widgets' state apart from other grids.
pub struct Tiles<'a, A> {
    pub grid: &'a str,
    pub tiles: Vec<Tile<'a, A>>,
}

pub struct Tile<'a, A> {
    pub id: Label<'a>,
    pub icon: Icon<'a>,
    pub title: Label<'a>,
    pub hint: Label<'a>,
    /// Drawn as the page's main action.
    pub primary: bool,
    pub chosen: A,
    /// When not empty, a click opens these entries and the one picked is chosen instead.
    pub menu: Vec<(crate::Item, A)>,
}

pub struct Banner<'a, A> {
    pub title: Label<'a>,
    pub before_filename: Label<'a>,
    pub filename: Label<'a>,
    pub after_filename: Label<'a>,
    pub recover: (Label<'a>, A),
    pub discard: Option<(Label<'a>, A)>,
    /// A close (×) after the buttons, with its hover text: hides the banner, keeps the designs.
    pub close: Option<(Label<'a>, A)>,
}

pub struct Recent<'a, A> {
    pub title: Label<'a>,
    pub path: Label<'a>,
    pub when: Label<'a>,
    pub kind: Label<'a>,
    /// What hovering the row says about the file's signing provenance, when it has any.
    pub security: Option<Label<'a>>,
    pub thumbnail: Option<crate::PreviewArt>,
    /// No picture could be made: a dimmed placeholder rather than a loading one.
    pub thumbnail_failed: bool,
    pub chosen: A,
    /// The row's context menu.
    pub menu: Vec<(crate::Item, A)>,
}

pub struct Sample<'a, A> {
    pub title: Label<'a>,
    pub description: Label<'a>,
    pub icon: Icon<'a>,
    pub thumbnail: Option<crate::PreviewArt>,
    pub chosen: A,
}

/// A list of entries to review (the recoverable designs), each with a keep and a drop action.
pub struct Reviews<'a, A> {
    /// Shown when the list is empty.
    pub empty: Label<'a>,
    pub items: Vec<Review<'a, A>>,
}

pub struct Review<'a, A> {
    pub title: Label<'a>,
    pub detail: Label<'a>,
    pub recover: (Label<'a>, A),
    pub discard: (Label<'a>, A),
}

/// Draw the page; the entry chosen this frame, if any.
pub fn show<A>(ui: &mut egui::Ui, page: Page<'_, A>) -> Option<A> {
    let t = Tokens::get();
    let Page { id, name, interactive, back, rail, hero, title, hint, error, body } = page;
    let mut chosen = None;
    let escape = interactive
        && back.as_ref().is_some_and(|back| back.escape)
        && !egui::Popup::is_any_open(ui.ctx())
        && !crate::Menu::any_open(ui.ctx())
        && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    let mut rail = Some((back, rail));
    let mut body = Some(body);
    FileView::page(ui, |ui| {
        ui.add_enabled_ui(interactive, |ui| {
            let full = ui.available_rect_before_wrap();
            solidcraft_ui_registry::publish_rect(&format!("{id}:page"), full);
            ui.ctx().data_mut(|data| data.insert_temp(page_key(id), full));
            let narrow = full.width() < t.file_nav_width + FileView::tile_min_width() + t.file_content_inset_x * 2.0;
            let navigation_id = format!("{id}_navigation");
            if narrow {
                FileView::navigation(ui, |ui| {
                    crate::dropdown_menu(ui, navigation_id.as_str(), &name, |ui| {
                        ui.set_min_width(t.file_nav_width);
                        FileView::navigation(ui, |ui| {
                            if let Some((back, rail)) = rail.take() {
                                navigation(ui, id, back, rail, escape, &mut chosen);
                            }
                            if chosen.is_some() {
                                ui.close();
                            }
                        });
                    });
                });
                if let Some(body) = body.take() {
                    content(ui, id, (hero.as_ref(), title.as_ref(), hint.as_ref(), error.as_deref()), body, true, &mut chosen);
                }
            } else {
                let rail_rect = egui::Rect::from_min_size(full.min, vec2(t.file_nav_width, full.height()));
                FileView::rail(ui, rail_rect, |ui| {
                    egui::ScrollArea::vertical().id_salt(navigation_id.as_str()).auto_shrink([false, false]).show(ui, |ui| {
                        if let Some((back, rail)) = rail.take() {
                            navigation(ui, id, back, rail, escape, &mut chosen);
                        }
                    });
                });
                let body_rect = egui::Rect::from_min_max(egui::pos2(rail_rect.right(), full.top()), full.max);
                ui.scope_builder(egui::UiBuilder::new().max_rect(body_rect), |ui| {
                    if let Some(body) = body.take() {
                        content(ui, id, (hero.as_ref(), title.as_ref(), hint.as_ref(), error.as_deref()), body, false, &mut chosen);
                    }
                });
            }
        });
    });
    // The narrow layout draws the rail only while its menu is open.
    if escape
        && chosen.is_none()
        && let Some((Some(back), _)) = rail.take()
    {
        chosen = Some(back.chosen);
    }
    chosen
}

fn navigation<A>(ui: &mut egui::Ui, id: &str, back: Option<Back<'_, A>>, rail: Vec<RailItem<'_, A>>, escape: bool, chosen: &mut Option<A>) {
    if let Some(back) = back {
        let back_id = format!("{id}:back");
        let response = FileView::back_to(ui, &back_id, &back.template, &back.document, &back.shortcut);
        publish(&back_id, &response);
        if response.clicked() || escape {
            *chosen = Some(back.chosen);
        }
    }
    for item in rail {
        match item {
            RailItem::Separator => FileView::separator(ui),
            RailItem::Entry(entry) => {
                let response = FileView::nav_row(ui, &entry.id, &entry.label, &entry.shortcut, entry.selected, entry.enabled);
                publish(&entry.id, &response);
                if response.clicked() {
                    *chosen = Some(entry.chosen);
                }
            }
        }
    }
}

fn publish(id: &str, response: &egui::Response) {
    solidcraft_ui_registry::publish_handle(id, response.rect.center());
    solidcraft_ui_registry::publish_rect(id, response.rect);
}

/// The header or title and hint, and an error under them.
type Heading<'h, 'a> = (Option<&'h Hero<'a>>, &'h str, &'h str, Option<&'h str>);

fn content<A>(ui: &mut egui::Ui, id: &str, heading: Heading<'_, '_>, body: Body<'_, A>, narrow: bool, chosen: &mut Option<A>) {
    let t = Tokens::get();
    let (hero, title, hint, error) = heading;
    let mut body = Some(body);
    FileView::content(ui, narrow, |ui| {
        egui::ScrollArea::vertical().id_salt(format!("{id}_content")).auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let header = match &hero {
                Some(hero) => Some(FileView::hero(ui, &hero.name)),
                None => {
                    FileView::title(ui, title);
                    ui.add_space(t.space_6);
                    FileView::subtitle(ui, hint);
                    None
                }
            };
            // A page under a header has more room between its parts.
            let gap = if header.is_some() { t.file_section_gap * 3.0 } else { t.file_section_gap };
            ui.add_space(gap);
            if let Some(message) = error {
                crate::text(ui, message, crate::Text::Error(&format!("{id}_status")));
            }
            match body.take() {
                Some(Body::Start(start)) => start_content(ui, id, *start, gap, chosen),
                Some(Body::Tiles(tiles)) => drop(tile_grid(ui, tiles, None, chosen)),
                Some(Body::Reviews(reviews)) => review_list(ui, id, reviews, chosen),
                None => {}
            }
            // Drawn last, over the page when it has faded back.
            if let (Some(hero), Some(rect)) = (hero, header) {
                FileView::hero_art(ui, rect, &hero.name, hero.mark);
            }
        });
    });
}

/// How far each tile of a row of `count` has come in when the row as a whole has come in by
/// `reveal` (0 to 1): the tiles start one after another from the last toward the first, and all
/// have arrived when the row has.
fn tile_arrival(reveal: f32, index: usize, count: usize) -> f32 {
    const STAGGER: f32 = 0.55;
    let order = (count - 1 - index.min(count - 1)) as f32;
    let step = STAGGER / count.max(1) as f32;
    ((reveal - order * step) / (1.0 - STAGGER + step)).clamp(0.0, 1.0)
}

/// What stays lit while the second row is open: how far the page has faded, the row's area and
/// what to choose when the rest is clicked.
struct Fade<A> {
    reveal: f32,
    row: egui::Rect,
    dismiss: A,
}

/// The second row: its height and its tiles follow `more.open` over a short time.
fn more_row<A>(ui: &mut egui::Ui, id: &str, more: More<'_, A>, chosen: &mut Option<A>) -> Option<Fade<A>> {
    const SECONDS: f32 = 0.32;
    let ctx = ui.ctx().clone();
    let key = ui.scope_id().with((id, "more"));
    let reveal = ctx.animate_bool_with_time_and_easing(key, more.open, SECONDS, egui::emath::easing::cubic_out);
    if reveal <= 0.0 && !more.open {
        return None;
    }
    let dismiss = more.dismiss;
    let gap = Tokens::get().file_grid_gap;
    let height_key = key.with("height");
    let natural = ctx.data(|data| data.get_temp::<f32>(height_key));
    let top = ui.next_widget_position();
    let width = ui.available_width();
    // Until the row has been laid out once, its height is not known: it is drawn in full.
    let shown = natural.map_or(f32::INFINITY, |height| (height + gap) * reveal);
    let window = egui::Rect::from_min_size(top, egui::vec2(width, shown));
    let mut child =
        ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(top + egui::vec2(0.0, gap), egui::vec2(width, f32::INFINITY))));
    child.set_clip_rect(window.intersect(ui.clip_rect()));
    child.spacing_mut().item_spacing.y = 0.0;
    tile_grid(&mut child, more.tiles, Some(reveal), chosen);
    let height = child.min_rect().height();
    ctx.data_mut(|data| data.insert_temp(height_key, height));
    if natural.is_none() {
        ctx.request_repaint();
    }
    let used = natural.map_or(height + gap, |_| shown);
    ui.allocate_space(egui::vec2(width, used));
    let row = egui::Rect::from_min_size(top + egui::vec2(0.0, gap), egui::vec2(width, (used - gap).max(0.0)));
    Some(Fade { reveal, row, dismiss })
}

/// Where the page's whole area is remembered, for the fade to cover (the rail too).
fn page_key(id: &str) -> egui::Id {
    egui::Id::unique((id, "page_area"))
}

/// Fade the page back around the `lit` areas and the second row, so they stand out; a click on
/// the faded page chooses `fade.dismiss`. The faded page is drawn after everything on it.
fn fade_page<A>(ui: &mut egui::Ui, id: &str, mut lit: Vec<egui::Rect>, fade: Fade<A>, chosen: &mut Option<A>) {
    let t = Tokens::get();
    // The whole page, the rail too, to its top and bottom.
    let whole = ui.ctx().data(|data| data.get_temp::<egui::Rect>(page_key(id))).unwrap_or_else(|| ui.clip_rect());
    let page = whole;
    let colour = t.file_background.gamma_multiply(0.82 * fade.reveal);
    // The lit areas, from the top of the page down; the page is faded between and beside them.
    lit.push(fade.row);
    lit.sort_by(|a, b| a.top().total_cmp(&b.top()));
    let mut bands = Vec::new();
    let mut y = page.top();
    for area in &lit {
        let top = area.top().max(y);
        bands.push((page.left(), y, page.right(), top));
        bands.push((page.left(), top, area.left(), area.bottom()));
        bands.push((area.right(), top, page.right(), area.bottom()));
        y = y.max(area.bottom());
    }
    bands.push((page.left(), y, page.right(), page.bottom()));
    let mut dismiss = Some(fade.dismiss);
    for (index, (left, top, right, bottom)) in bands.into_iter().enumerate() {
        let rect = egui::Rect::from_min_max(egui::pos2(left, top), egui::pos2(right, bottom)).intersect(page);
        if rect.width() < 0.5 || rect.height() < 0.5 {
            continue;
        }
        // Not clipped to the page's own area, which stops short of the rail's top and bottom.
        egui::Painter::new(ui.ctx().clone(), ui.layer_id(), whole).rect_filled(rect, 0.0, colour);
        // Only a fully shown row takes clicks away from the page.
        if fade.reveal >= 1.0
            && ui.interact(rect, ui.scope_id().with((id, "fade", index)), egui::Sense::click()).clicked()
            && let Some(action) = dismiss.take()
        {
            *chosen = Some(action);
        }
    }
}

/// The primary tile's area, for the page to leave lit.
fn tile_grid<A>(ui: &mut egui::Ui, tiles: Tiles<'_, A>, reveal: Option<f32>, chosen: &mut Option<A>) -> Option<egui::Rect> {
    let mut primary = None;
    let Tiles { grid, tiles } = tiles;
    let mut tiles: Vec<Option<Tile<'_, A>>> = tiles.into_iter().map(Some).collect();
    let count = tiles.len();
    FileView::grid(ui, grid, FileView::tile_min_width(), count, |ui, index, width| {
        let Some(tile) = tiles.get_mut(index).and_then(Option::take) else { return };
        if let Some(reveal) = reveal {
            ui.set_opacity(tile_arrival(reveal, index, count));
        }
        let response = FileView::action_tile(ui, &tile.id, width, tile.icon, &tile.title, &tile.hint, tile.primary);
        publish(&tile.id, &response);
        if tile.primary {
            primary = Some(response.rect);
        }
        if tile.menu.is_empty() {
            if response.clicked() {
                *chosen = Some(tile.chosen);
            }
        } else if let Some(action) = picked(tile.menu, |items| crate::Menu::button_items(&response, items)) {
            *chosen = Some(action);
        }
    });
    primary
}

/// Show a menu's entries with `show` and give the action of the one picked.
fn picked<A>(menu: Vec<(crate::Item, A)>, show: impl FnOnce(&[crate::Item]) -> Option<crate::Item>) -> Option<A> {
    let (items, mut actions): (Vec<_>, Vec<_>) = menu.into_iter().map(|(item, action)| (item, Some(action))).unzip();
    let picked = show(&items)?;
    let index = items.iter().position(|item| item.id == picked.id)?;
    actions.get_mut(index).and_then(Option::take)
}

/// `gap` is the space between sections.
fn start_content<A>(ui: &mut egui::Ui, id: &str, start: Start<'_, A>, gap: f32, chosen: &mut Option<A>) {
    if let Some((tile, fade)) = start_sections(ui, id, start, gap, chosen) {
        fade_page(ui, id, tile.into_iter().collect(), fade, chosen);
    }
}

fn start_sections<A>(ui: &mut egui::Ui, id: &str, start: Start<'_, A>, gap: f32, chosen: &mut Option<A>) -> Option<(Option<egui::Rect>, Fade<A>)> {
    let t = Tokens::get();
    let Start { banner, actions_title, actions, more, recent_title, recent_empty, recent, samples_title, samples } = start;
    if let Some(banner) = banner {
        let banner_id = format!("{id}:recovery");
        let message = RecoveryMessage {
            title: &banner.title,
            before_filename: &banner.before_filename,
            filename: &banner.filename,
            after_filename: &banner.after_filename,
        };
        let (recover_label, recover_chosen) = banner.recover;
        let (discard_label, discard_chosen) = banner.discard.map_or((None, None), |(label, chosen)| (Some(label), Some(chosen)));
        let (close_label, close_chosen) = banner.close.map_or((None, None), |(label, chosen)| (Some(label), Some(chosen)));
        let (recover, discard, close) = match close_label.as_deref() {
            Some(close) => FileView::recovery_banner_closable(ui, &banner_id, message, &recover_label, discard_label.as_deref(), close),
            None => {
                let (recover, discard) = FileView::recovery_banner(ui, &banner_id, message, &recover_label, discard_label.as_deref());
                (recover, discard, None)
            }
        };
        publish(&format!("{banner_id}:recover"), &recover);
        if recover.clicked() {
            *chosen = Some(recover_chosen);
        }
        if let (Some(discard), Some(discard_chosen)) = (discard, discard_chosen) {
            publish(&format!("{banner_id}:discard"), &discard);
            if discard.clicked() {
                *chosen = Some(discard_chosen);
            }
        }
        if let (Some(close), Some(close_chosen)) = (close, close_chosen) {
            publish(&format!("{banner_id}:close"), &close);
            if close.clicked() {
                *chosen = Some(close_chosen);
            }
        }
        ui.add_space(t.file_section_gap);
    }
    let mut lit = None;
    if actions_title.is_empty() {
        lit = tile_grid(ui, actions, None, chosen);
    } else {
        FileView::section(ui, &actions_title, t.space_12, |ui| lit = tile_grid(ui, actions, None, chosen));
    }
    let fade = more.and_then(|more| more_row(ui, id, more, chosen));
    ui.add_space(gap);
    FileView::section(ui, &recent_title, t.space_10, |ui| {
        if recent.is_empty() {
            FileView::detail(ui, &recent_empty);
            return;
        }
        FileView::recent_list(ui, |ui| {
            for (index, row) in recent.into_iter().enumerate() {
                let row_id = format!("{id}:recent:{index}");
                let response = FileView::recent_row(
                    ui,
                    &row_id,
                    crate::RecentRow {
                        title: &row.title,
                        path: &row.path,
                        when: &row.when,
                        workspace: &row.kind,
                        thumbnail: row.thumbnail,
                        thumbnail_failed: row.thumbnail_failed,
                        security: row.security.as_deref(),
                    },
                );
                publish(&row_id, &response);
                if crate::Menu::context_active(&response)
                    && let Some(action) = picked(row.menu, |items| crate::Menu::context_items(&response, items))
                {
                    *chosen = Some(action);
                }
                if response.clicked() {
                    *chosen = Some(row.chosen);
                }
            }
        });
    });
    let fade = fade.map(|fade| (lit, fade));
    if samples.is_empty() {
        return fade;
    }
    ui.add_space(t.file_section_gap);
    FileView::section(ui, &samples_title, t.space_10, |ui| {
        let (shown, picks): (Vec<_>, Vec<_>) =
            samples.into_iter().map(|sample| ((sample.title, sample.description, sample.icon, sample.thumbnail), sample.chosen)).unzip();
        let cards: Vec<_> = shown
            .iter()
            .map(|(title, description, icon, thumbnail)| crate::SampleCard { title, description, icon: *icon, thumbnail: *thumbnail })
            .collect();
        let sample_id = format!("{id}:sample");
        let responses = FileView::sample_grid(ui, &sample_id, &cards);
        for ((index, response), pick) in responses.into_iter().enumerate().zip(picks) {
            publish(&format!("{sample_id}:{index}"), &response);
            if response.clicked() {
                *chosen = Some(pick);
            }
        }
    });
    fade
}

fn review_list<A>(ui: &mut egui::Ui, id: &str, reviews: Reviews<'_, A>, chosen: &mut Option<A>) {
    if reviews.items.is_empty() {
        crate::text(ui, &reviews.empty, crate::Text::Inline);
    }
    for (index, review) in reviews.items.into_iter().enumerate() {
        let review_id = format!("{id}:recovery:{index}");
        let (recover_label, recover_chosen) = review.recover;
        let (discard_label, discard_chosen) = review.discard;
        let (recover, discard) = FileView::recovery_review(ui, &review_id, &review.title, &review.detail, &recover_label, &discard_label);
        publish(&format!("{review_id}:recover"), &recover);
        if recover.clicked() {
            *chosen = Some(recover_chosen);
        }
        if let Some(discard) = discard {
            publish(&format!("{review_id}:discard"), &discard);
            if discard.clicked() {
                *chosen = Some(discard_chosen);
            }
        }
        ui.add_space(Tokens::get().space_12);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    enum Picked {
        Back,
        Rail(&'static str),
        Tile(&'static str),
        Recent(usize),
        Forget(usize),
        ShowInFolder(usize),
        Sample(usize),
    }

    /// The texture the second tile's icon is drawn from.
    const HOST_ICON: egui::TextureId = egui::TextureId::User(7);

    /// A start page of plain data: no app, no design, no engine.
    fn page(recent: usize, back: bool) -> Page<'static, Picked> {
        let tile = |id: &'static str, icon, primary| Tile {
            id: id.into(),
            icon,
            title: id.into(),
            hint: "a hint".into(),
            primary,
            chosen: Picked::Tile(id),
            menu: Vec::new(),
        };
        let entry = |id: &'static str, selected, enabled| RailEntry {
            id: id.into(),
            label: id.into(),
            shortcut: "".into(),
            selected,
            enabled,
            chosen: Picked::Rail(id),
        };
        Page {
            id: "start",
            name: "Start page".into(),
            interactive: true,
            back: back.then(|| Back {
                template: "Back to {name}".into(),
                document: "Plate".into(),
                shortcut: "Esc".into(),
                chosen: Picked::Back,
                escape: true,
            }),
            rail: vec![
                RailItem::Entry(entry("start:home", true, true)),
                RailItem::Entry(entry("start:save", false, false)),
                RailItem::Separator,
                RailItem::Entry(entry("start:about", false, true)),
            ],
            hero: None,
            title: "Start".into(),
            hint: "Pick something".into(),
            error: None,
            body: Body::Start(Box::new(Start {
                banner: None,
                actions_title: "New".into(),
                actions: Tiles {
                    grid: "start_new",
                    tiles: vec![tile("start:first", Icon::Kit("new"), true), tile("start:second", Icon::Texture(HOST_ICON), false)],
                },
                more: None,
                recent_title: "Recent".into(),
                recent_empty: "Nothing yet".into(),
                recent: (0..recent)
                    .map(|i| Recent {
                        title: format!("part {i}").into(),
                        path: "~/part".into(),
                        when: "Just now".into(),
                        kind: "Surface".into(),
                        security: None,
                        thumbnail: None,
                        thumbnail_failed: false,
                        chosen: Picked::Recent(i),
                        menu: vec![
                            (crate::Item::action("forget", "Remove from list", "delete"), Picked::Forget(i)),
                            (crate::Item::action("folder", "Show in folder", "folder"), Picked::ShowInFolder(i)),
                        ],
                    })
                    .collect(),
                samples_title: "Samples".into(),
                samples: (0..3)
                    .map(|i| Sample {
                        title: format!("sample {i}").into(),
                        description: "a sample".into(),
                        icon: Icon::Kit("box"),
                        thumbnail: None,
                        chosen: Picked::Sample(i),
                    })
                    .collect(),
            })),
        }
    }

    /// The page drawn frame by frame, with what it chose so far.
    struct Drive {
        ctx: egui::Context,
        screen: egui::Rect,
        recent: usize,
        back: bool,
        chosen: Vec<Picked>,
    }

    impl Drive {
        fn new(size: egui::Vec2, recent: usize) -> Drive {
            let mut drive = Drive {
                ctx: crate::test_support::context(),
                screen: egui::Rect::from_min_size(egui::Pos2::ZERO, size),
                recent,
                back: true,
                chosen: Vec::new(),
            };
            drive.frame(Vec::new());
            drive
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            solidcraft_ui_registry::clear_handles();
            let input = egui::RawInput { screen_rect: Some(self.screen), focused: true, events, ..Default::default() };
            let (recent, back) = (self.recent, self.back);
            let chosen = &mut self.chosen;
            crate::test_support::raw_frame(&self.ctx, input, |ui| chosen.extend(show(ui, page(recent, back))))
        }

        fn at(name: &str) -> egui::Pos2 {
            solidcraft_ui_registry::handle_at(name).unwrap_or_else(|| panic!("{name} was not drawn"))
        }

        /// Press and release at what `name` published last frame.
        fn click_with(&mut self, name: &str, button: egui::PointerButton) {
            let pos = Self::at(name);
            for pressed in [true, false] {
                self.frame(vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() }]);
            }
        }

        fn click(&mut self, name: &str) {
            self.click_with(name, egui::PointerButton::Primary);
        }

        fn escape(&mut self) {
            let key =
                |pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
            self.frame(vec![key(true), key(false)]);
        }
    }

    fn click(size: egui::Vec2, name: &str, recent: usize) -> Vec<Picked> {
        let mut drive = Drive::new(size, recent);
        drive.click(name);
        drive.chosen
    }

    #[test]
    fn start_page_from_plain_data_returns_the_tile_clicked() {
        let wide = egui::vec2(1400.0, 900.0);
        assert_eq!(click(wide, "start:second", 0), [Picked::Tile("start:second")]);
        assert_eq!(click(wide, "start:first", 0), [Picked::Tile("start:first")]);
    }

    #[test]
    fn start_page_returns_the_rail_entry_recent_and_sample_clicked() {
        let wide = egui::vec2(1400.0, 900.0);
        assert_eq!(click(wide, "start:back", 2), [Picked::Back]);
        assert_eq!(click(wide, "start:about", 2), [Picked::Rail("start:about")]);
        assert_eq!(click(wide, "start:recent:1", 2), [Picked::Recent(1)]);
        assert_eq!(click(wide, "start:sample:2", 2), [Picked::Sample(2)]);
    }

    #[test]
    fn start_page_tile_with_a_menu_returns_the_entry_picked_from_it() {
        let ctx = crate::test_support::context();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0));
        let mut chosen = Vec::new();
        let mut frame = |events: Vec<egui::Event>| {
            solidcraft_ui_registry::clear_handles();
            let input = egui::RawInput { screen_rect: Some(screen), focused: true, events, ..Default::default() };
            crate::test_support::raw_frame(&ctx, input, |ui| {
                let mut page = page(0, true);
                if let Body::Start(start) = &mut page.body
                    && let Some(tile) = start.actions.tiles.first_mut()
                {
                    tile.menu = vec![(crate::Item::action("part", "A part", "box"), Picked::Rail("part"))];
                }
                chosen.extend(show(ui, page));
            });
        };
        frame(Vec::new());
        for name in ["start:first", "menu:A part"] {
            let pos = Drive::at(name);
            for pressed in [true, false] {
                let button = egui::PointerButton::Primary;
                frame(vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() }]);
            }
            frame(Vec::new());
        }
        assert_eq!(chosen, [Picked::Rail("part")], "the tile opens its menu rather than being chosen");
    }

    #[test]
    fn start_page_disabled_rail_entry_returns_nothing() {
        assert_eq!(click(egui::vec2(1400.0, 900.0), "start:save", 0), []);
    }

    #[test]
    fn start_page_recent_context_menu_returns_the_entry_picked() {
        for (entry, picked) in [("menu:Remove from list", Picked::Forget(1)), ("menu:Show in folder", Picked::ShowInFolder(1))] {
            let mut drive = Drive::new(egui::vec2(1400.0, 900.0), 2);
            drive.click_with("start:recent:1", egui::PointerButton::Secondary);
            drive.frame(Vec::new());
            drive.click(entry);
            assert_eq!(drive.chosen, [picked], "{entry}");
        }
    }

    #[test]
    fn start_page_tile_draws_the_hosts_texture_icon() {
        let mut drive = Drive::new(egui::vec2(1400.0, 900.0), 0);
        let output = drive.frame(Vec::new());
        let tile = solidcraft_ui_registry::rect_of("start:second").unwrap();
        let mut drawn = false;
        for clipped in &output.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                if let egui::Shape::Mesh(mesh) = shape {
                    drawn |= mesh.texture_id == HOST_ICON && tile.contains_rect(mesh.calc_bounds());
                }
            });
        }
        assert!(drawn, "the second tile draws its icon from the host's texture");
    }

    #[test]
    fn start_page_lays_out_inside_a_narrow_window_and_keeps_its_tiles() {
        assert_eq!(click(egui::vec2(420.0, 800.0), "start:first", 0), [Picked::Tile("start:first")]);
        let page = solidcraft_ui_registry::rect_of("start:page").unwrap();
        assert!(page.contains_rect(solidcraft_ui_registry::rect_of("start:second").unwrap()));
        assert!(solidcraft_ui_registry::handle_at("start:back").is_none(), "the rail folds into the page's menu");
    }

    #[test]
    fn start_page_without_back_draws_no_back_row() {
        let mut drive = Drive::new(egui::vec2(1400.0, 900.0), 0);
        drive.back = false;
        drive.frame(Vec::new());
        assert!(solidcraft_ui_registry::handle_at("start:back").is_none(), "no Back row without a document");
        assert!(solidcraft_ui_registry::handle_at("start:home").is_some(), "the rest of the rail is still drawn");
        drive.escape();
        assert_eq!(drive.chosen, [], "Escape chooses nothing without a Back row");
    }

    #[test]
    fn start_page_escape_chooses_back_only_when_no_page_menu_is_open() {
        for size in [egui::vec2(1400.0, 900.0), egui::vec2(420.0, 800.0)] {
            let mut drive = Drive::new(size, 0);
            drive.escape();
            assert_eq!(drive.chosen, [Picked::Back], "{size:?}");
        }
        let mut drive = Drive::new(egui::vec2(1400.0, 900.0), 2);
        drive.click_with("start:recent:1", egui::PointerButton::Secondary);
        drive.frame(Vec::new());
        assert!(crate::Menu::any_open(&drive.ctx), "the recent row's menu is open");
        drive.escape();
        assert_eq!(drive.chosen, [], "Escape closes the menu, not the page");
    }

    #[test]
    fn start_page_escape_is_left_to_a_host_that_handles_it_itself() {
        let ctx = crate::test_support::context();
        let key = |pressed| egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        let mut chosen = Vec::new();
        for events in [Vec::new(), vec![key(true), key(false)]] {
            solidcraft_ui_registry::clear_handles();
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0));
            let input = egui::RawInput { screen_rect: Some(screen), focused: true, events, ..Default::default() };
            crate::test_support::raw_frame(&ctx, input, |ui| {
                let mut page = page(0, true);
                if let Some(back) = page.back.as_mut() {
                    back.escape = false;
                }
                chosen.extend(show(ui, page));
            });
        }
        assert!(solidcraft_ui_registry::handle_at("start:back").is_some(), "the Back row is still drawn");
        assert_eq!(chosen, [], "Escape is the host's when Back's escape is off");
    }
}
