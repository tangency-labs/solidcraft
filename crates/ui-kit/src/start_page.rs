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
    pub title: Label<'a>,
    pub hint: Label<'a>,
    /// An error shown under the hint.
    pub error: Option<PageError<'a, A>>,
    pub body: Body<'a, A>,
}

/// A diagnostic under the page heading, optionally with a way to resolve it.
pub struct PageError<'a, A> {
    pub message: Label<'a>,
    pub action: Option<(Label<'a>, A)>,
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
    pub actions_title: Label<'a>,
    pub actions: Tiles<'a, A>,
    pub recent_title: Label<'a>,
    /// Shown when there are no recent files.
    pub recent_empty: Label<'a>,
    /// The recent files, over the samples.
    pub recent: Recents<'a, A>,
    pub samples_title: Label<'a>,
    pub samples: Vec<Sample<'a, A>>,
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

/// The recent files: how many there are, and each one made when the page draws it. They fill the
/// page down to the samples, which end at its bottom margin. Only those in sight are asked for, so
/// a host can also tell from the calls which pictures are wanted.
pub struct Recents<'a, A> {
    pub count: usize,
    pub entry: Box<dyn Fn(usize) -> Recent<'a, A> + 'a>,
    /// Cards with a picture and a file name instead of rows.
    pub grid: bool,
    /// How many files the list scrolls to by itself; it shows more where more fit. Left out, it shows
    /// what fits and doesn't scroll.
    pub scroll: Option<usize>,
    /// The switch between the two, over the list's right end: rows, then the grid.
    pub views: [RecentView<'a, A>; 2],
}

/// One side of the recent files' view switch. `label` is its hover text and accessible name.
pub struct RecentView<'a, A> {
    pub id: Label<'a>,
    pub icon: &'a str,
    pub label: Label<'a>,
    pub chosen: A,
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
    let Page { id, name, interactive, back, rail, title, hint, error, body } = page;
    let mut chosen = None;
    let escape = interactive
        && back.as_ref().is_some_and(|back| back.escape)
        && !egui::Popup::is_any_open(ui.ctx())
        && !crate::Menu::any_open(ui.ctx())
        && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    let mut error = error;
    let mut rail = Some((back, rail));
    let mut body = Some(body);
    FileView::page(ui, |ui| {
        ui.add_enabled_ui(interactive, |ui| {
            let full = ui.available_rect_before_wrap();
            solidcraft_ui_registry::publish_rect(&format!("{id}:page"), full);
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
                    content(ui, id, (title.as_ref(), hint.as_ref(), error.take()), body, true, &mut chosen);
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
                        content(ui, id, (title.as_ref(), hint.as_ref(), error.take()), body, false, &mut chosen);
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

fn content<A>(ui: &mut egui::Ui, id: &str, heading: (&str, &str, Option<PageError<'_, A>>), body: Body<'_, A>, narrow: bool, chosen: &mut Option<A>) {
    let t = Tokens::get();
    let (title, hint, mut error) = heading;
    let mut body = Some(body);
    FileView::content(ui, &format!("{id}_content"), narrow, |ui, page_bottom| {
        ui.spacing_mut().item_spacing.y = 0.0;
        FileView::title(ui, title);
        ui.add_space(t.space_6);
        FileView::subtitle(ui, hint);
        ui.add_space(t.file_section_gap);
        if let Some(error) = error.take() {
            crate::text(ui, &error.message, crate::Text::Error(&format!("{id}_status")));
            if let Some((label, action)) = error.action {
                ui.add_space(t.space_6);
                let response = crate::primary_button(ui, &label);
                publish(&format!("{id}:error_action"), &response);
                if response.clicked() {
                    *chosen = Some(action);
                }
                ui.add_space(t.file_section_gap);
            }
        }
        match body.take() {
            Some(Body::Start(start)) => start_content(ui, id, *start, page_bottom, chosen),
            Some(Body::Tiles(tiles)) => tile_grid(ui, tiles, chosen),
            Some(Body::Reviews(reviews)) => review_list(ui, id, reviews, chosen),
            None => {}
        }
    });
}

fn tile_grid<A>(ui: &mut egui::Ui, tiles: Tiles<'_, A>, chosen: &mut Option<A>) {
    let Tiles { grid, tiles } = tiles;
    let mut tiles: Vec<Option<Tile<'_, A>>> = tiles.into_iter().map(Some).collect();
    FileView::grid(ui, grid, FileView::tile_min_width(), tiles.len(), |ui, index, width| {
        let Some(tile) = tiles.get_mut(index).and_then(Option::take) else { return };
        let response = FileView::action_tile(ui, &tile.id, width, tile.icon, &tile.title, &tile.hint, tile.primary);
        publish(&tile.id, &response);
        if response.clicked() {
            *chosen = Some(tile.chosen);
        }
    });
}

fn start_content<A>(ui: &mut egui::Ui, id: &str, start: Start<'_, A>, page_bottom: f32, chosen: &mut Option<A>) {
    let t = Tokens::get();
    let Start { banner, actions_title, actions, recent_title, recent_empty, recent, samples_title, samples } = start;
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
    FileView::section(ui, &actions_title, t.space_12, |ui| tile_grid(ui, actions, chosen));
    ui.add_space(t.file_section_gap);
    let (shown, picks): (Vec<_>, Vec<_>) =
        samples.into_iter().map(|sample| ((sample.title, sample.description, sample.icon, sample.thumbnail), sample.chosen)).unzip();
    let cards: Vec<_> = shown
        .iter()
        .map(|(title, description, icon, thumbnail)| crate::SampleCard { title, description, icon: *icon, thumbnail: *thumbnail })
        .collect();
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        let title = FileView::section_title(ui, &recent_title);
        if recent.count > 0 {
            recent_views(ui, title, recent.grid, recent.views, chosen);
        }
        ui.add_space(t.space_10);
        if recent.count == 0 {
            FileView::detail(ui, &recent_empty);
            return;
        }
        // What the samples under the list take, so that they end at the page's bottom margin.
        let below = t.file_section_gap + FileView::section_title_height(ui, &samples_title) + t.space_10 + FileView::sample_grid_height(ui, &cards);
        // A whole point less than there is: a rounded-up height would give the page a scroll bar.
        let room = (page_bottom - ui.cursor().top() - below - 1.0).floor();
        let layout = crate::RecentLayout::new(ui, room, recent.count, recent.grid, recent.scroll);
        recent_files(ui, id, layout, recent.grid, &recent.entry, chosen);
    });
    ui.add_space(t.file_section_gap);
    FileView::section(ui, &samples_title, t.space_10, |ui| {
        let sample_id = format!("{id}:sample");
        let responses = FileView::sample_grid(ui, &sample_id, &cards);
        for ((index, response), pick) in responses.into_iter().enumerate().zip(picks) {
            publish(&format!("{sample_id}:{index}"), &response);
            if response.clicked() {
                *chosen = Some(pick);
            }
        }
    });
}

/// The switch between the recent files' rows and their grid, at the right end of the `title` row.
fn recent_views<A>(ui: &mut egui::Ui, title: egui::Rect, grid: bool, views: [RecentView<'_, A>; 2], chosen: &mut Option<A>) {
    let [rows, cards] = &views;
    let responses = FileView::section_toggles(ui, title, &[(rows.icon, &rows.label, !grid), (cards.icon, &cards.label, grid)]);
    for (response, view) in responses.into_iter().zip(views) {
        publish(&view.id, &response);
        if response.clicked() {
            *chosen = Some(view.chosen);
        }
    }
}

fn recent_files<'a, A>(
    ui: &mut egui::Ui,
    id: &str,
    layout: crate::RecentLayout,
    grid: bool,
    entry: &dyn Fn(usize) -> Recent<'a, A>,
    chosen: &mut Option<A>,
) {
    let list_id = format!("{id}:recent");
    let top = ui.cursor().min;
    let width = ui.available_width();
    FileView::recent_files(ui, &list_id, layout, |ui, index, size| {
        let row = entry(index);
        let row_id = format!("{list_id}:{index}");
        let shown = crate::RecentRow {
            title: &row.title,
            path: &row.path,
            when: &row.when,
            workspace: &row.kind,
            thumbnail: row.thumbnail,
            thumbnail_failed: row.thumbnail_failed,
            security: row.security.as_deref(),
        };
        let response = if grid { FileView::recent_card(ui, &row_id, size, shown) } else { FileView::recent_row_sized(ui, &row_id, size, shown) };
        publish(&row_id, &response);
        if crate::Menu::context_active(&response) {
            let mut menu = row.menu.into_iter().map(Some).collect::<Vec<_>>();
            let entries = menu.iter().filter_map(|entry| entry.as_ref().map(|(item, _)| item.clone())).collect::<Vec<_>>();
            if let Some(picked) = crate::Menu::context_items(&response, &entries)
                && let Some(index) = menu.iter().position(|entry| entry.as_ref().is_some_and(|(item, _)| item.id == picked.id))
                && let Some((_, action)) = menu.get_mut(index).and_then(Option::take)
            {
                *chosen = Some(action);
            }
        }
        if response.clicked() {
            *chosen = Some(row.chosen);
        }
    });
    solidcraft_ui_registry::publish_rect(&list_id, egui::Rect::from_min_size(top, vec2(width, ui.cursor().top() - top.y)));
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
        Grid(bool),
        Sample(usize),
    }

    /// The texture the second tile's icon is drawn from.
    const HOST_ICON: egui::TextureId = egui::TextureId::User(7);

    /// A start page of plain data: no app, no design, no engine.
    fn page(recent: usize, grid: bool, back: bool) -> Page<'static, Picked> {
        let tile = |id: &'static str, icon, primary| Tile {
            id: id.into(),
            icon,
            title: id.into(),
            hint: "a hint".into(),
            primary,
            chosen: Picked::Tile(id),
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
                recent_title: "Recent".into(),
                recent_empty: "Nothing yet".into(),
                recent: Recents {
                    count: recent,
                    entry: Box::new(|i| Recent {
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
                    }),
                    grid,
                    scroll: None,
                    views: [("list", false), ("grid", true)].map(|(icon, grid)| RecentView {
                        id: format!("start:recent_view:{icon}").into(),
                        icon,
                        label: icon.into(),
                        chosen: Picked::Grid(grid),
                    }),
                },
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
        grid: bool,
        scroll: Option<usize>,
        back: bool,
        chosen: Vec<Picked>,
    }

    impl Drive {
        fn new(size: egui::Vec2, recent: usize) -> Drive {
            let mut drive = Drive {
                ctx: crate::test_support::context(),
                screen: egui::Rect::from_min_size(egui::Pos2::ZERO, size),
                recent,
                grid: false,
                scroll: Some(200),
                back: true,
                chosen: Vec::new(),
            };
            drive.frame(Vec::new());
            drive
        }

        fn frame(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
            solidcraft_ui_registry::clear_handles();
            let input = egui::RawInput { screen_rect: Some(self.screen), focused: true, events, ..Default::default() };
            let (recent, grid, scroll, back) = (self.recent, self.grid, self.scroll, self.back);
            let chosen = &mut self.chosen;
            crate::test_support::raw_frame(&self.ctx, input, |ui| {
                let mut page = page(recent, grid, back);
                if let Body::Start(start) = &mut page.body {
                    start.recent.scroll = scroll;
                }
                chosen.extend(show(ui, page));
            })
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

    fn rect(name: &str) -> egui::Rect {
        solidcraft_ui_registry::rect_of(name).unwrap_or_else(|| panic!("{name} was not drawn"))
    }

    /// The recent files' box takes the height the window has over, and the samples under it end as
    /// far from the window's bottom edge as from its right one.
    #[test]
    fn start_page_recent_files_fill_the_window_down_to_the_samples() {
        let mut heights = Vec::new();
        for size in [egui::vec2(1400.0, 900.0), egui::vec2(1400.0, 1200.0), egui::vec2(2200.0, 1500.0)] {
            for (recent, grid) in [(3, false), (200, false), (3, true), (200, true)] {
                let mut drive = Drive::new(size, recent);
                drive.grid = grid;
                drive.frame(Vec::new());
                let (list, sample) = (rect("start:recent"), rect("start:sample:2"));
                let (right, bottom) = (size.x - sample.right(), size.y - sample.bottom());
                assert!((right - bottom).abs() <= 2.5, "{size:?}, {recent} files, grid {grid}: {right} right, {bottom} bottom");
                assert!((list.right() - sample.right()).abs() < 1.0, "the list and the samples share their right edge");
                assert!(list.bottom() < sample.top());
                if recent == 200 && !grid {
                    heights.push(list.height());
                }
            }
        }
        assert!((heights[1] - heights[0] - 300.0).abs() < 1.5, "300 points more window are 300 more of the list: {heights:?}");
    }

    /// Too short for the page: the list keeps a few rows and the page scrolls to the samples.
    #[test]
    fn start_page_recent_files_keep_some_rows_in_a_short_window() {
        let _drive = Drive::new(egui::vec2(1280.0, 500.0), 200);
        assert!(rect("start:recent").height() >= Tokens::get().file_recent_height * 3.0);
        assert!(rect("start:sample:0").top() >= rect("start:recent").bottom());
        let _drive = Drive::new(egui::vec2(1280.0, 500.0), 2);
        assert!(rect("start:recent").height() < Tokens::get().file_recent_height * 2.5, "two files need no more than two rows");
    }

    /// Only the files in sight are drawn, and the wheel over the list brings the others.
    #[test]
    fn start_page_recent_files_scroll_in_their_box() {
        for grid in [false, true] {
            let mut drive = Drive::new(egui::vec2(1400.0, 900.0), 200);
            drive.grid = grid;
            drive.frame(Vec::new());
            let sample = rect("start:sample:0");
            assert!(solidcraft_ui_registry::handle_at("start:recent:199").is_none(), "grid {grid}: a file out of sight is not drawn");
            let over = rect("start:recent").center();
            for _ in 0..60 {
                drive.frame(vec![
                    egui::Event::PointerMoved(over),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -1000.0),
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Unknown,
                        modifiers: Default::default(),
                    },
                ]);
            }
            assert!(solidcraft_ui_registry::handle_at("start:recent:0").is_none(), "grid {grid}: scrolled past the first file");
            assert_eq!(rect("start:sample:0"), sample, "grid {grid}: the page itself stays");
            drive.click("start:recent:199");
            assert_eq!(drive.chosen, [Picked::Recent(199)], "grid {grid}");
        }
    }

    fn wheel(at: egui::Pos2) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(at),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -40.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: Default::default(),
            },
        ]
    }

    /// A short window scrolls in two places: over the list the wheel moves the files, and beside
    /// it the page.
    #[test]
    fn start_page_wheel_moves_the_list_or_the_page_by_where_the_pointer_is() {
        let mut drive = Drive::new(egui::vec2(1400.0, 600.0), 200);
        let (list, row, title) = (rect("start:recent"), rect("start:recent:0"), rect("start:first"));
        for _ in 0..4 {
            drive.frame(wheel(list.left_top() + egui::vec2(60.0, 60.0)));
        }
        assert_eq!((rect("start:recent"), rect("start:first")), (list, title), "over the list the page stays");
        assert!(solidcraft_ui_registry::rect_of("start:recent:0").is_none_or(|now| now.top() < row.top()), "the files move");
        for _ in 0..4 {
            drive.frame(wheel(rect("start:first").center()));
        }
        assert!(rect("start:recent").top() < list.top(), "beside the list the page moves");
    }

    /// How many of the recent files are drawn.
    fn drawn() -> usize {
        (0..200).filter(|i| solidcraft_ui_registry::handle_at(&format!("start:recent:{i}")).is_some()).count()
    }

    /// Without its own scrolling the list still fills the window, with as many whole rows as fit.
    #[test]
    fn start_page_recent_files_that_do_not_scroll_fill_the_window_with_whole_rows() {
        for grid in [false, true] {
            let mut counts = Vec::new();
            for height in [1200.0, 1500.0, 2000.0] {
                let mut drive = Drive::new(egui::vec2(1400.0, height), 200);
                (drive.grid, drive.scroll) = (grid, None);
                drive.frame(Vec::new());
                let (list, sample) = (rect("start:recent"), rect("start:sample:2"));
                assert!((height - sample.bottom() - (1400.0 - sample.right())).abs() <= 2.5, "grid {grid}, {height}: the margins match");
                let last = rect(&format!("start:recent:{}", drawn() - 1));
                assert!((list.bottom() - last.bottom()).abs() <= 2.5, "grid {grid}, {height}: {last:?} ends the list {list:?}");
                counts.push(drawn());
                for _ in 0..4 {
                    drive.frame(wheel(list.center()));
                }
                assert!(solidcraft_ui_registry::handle_at("start:recent:0").is_some(), "grid {grid}, {height}: nothing scrolls");
                assert_eq!(rect("start:recent"), list);
            }
            assert!(counts[0] < counts[1] && counts[1] < counts[2], "grid {grid}: a taller window shows more: {counts:?}");
        }
    }

    /// A list that doesn't scroll shrinks to 12 files in a short window, or to all there are, and the
    /// wheel over it moves the page.
    #[test]
    fn start_page_recent_files_that_do_not_scroll_shrink_in_a_short_window() {
        for (width, grid) in [(900.0, false), (1400.0, false), (900.0, true), (1400.0, true), (2600.0, true)] {
            for files in [5, 200] {
                let mut drive = Drive::new(egui::vec2(width, 600.0), files);
                (drive.grid, drive.scroll) = (grid, None);
                drive.frame(Vec::new());
                let shown = drawn();
                assert!(shown >= files.min(12), "{width}, grid {grid}: {shown} of {files} files");
                assert!(grid || shown == files.min(12), "{width}: {shown} of {files} files");
            }
        }
        let mut drive = Drive::new(egui::vec2(1400.0, 600.0), 200);
        drive.scroll = None;
        drive.frame(Vec::new());
        let list = rect("start:recent");
        for _ in 0..4 {
            drive.frame(wheel(list.left_top() + egui::vec2(60.0, 60.0)));
        }
        assert!(rect("start:recent").top() < list.top(), "the page moves");
    }

    /// Turning scrolling on adds the bar and moves no file: they sit in the middle of the box either way.
    #[test]
    fn start_page_recent_files_lie_the_same_with_and_without_scrolling() {
        for grid in [false, true] {
            let spans = [None, Some(200)].map(|scroll| {
                let mut drive = Drive::new(egui::vec2(1400.0, 900.0), 200);
                (drive.grid, drive.scroll) = (grid, scroll);
                drive.frame(Vec::new());
                let list = rect("start:recent");
                let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
                for file in (0..12).filter_map(|i| solidcraft_ui_registry::rect_of(&format!("start:recent:{i}"))) {
                    (left, right) = (left.min(file.left()), right.max(file.right()));
                }
                assert!((left - list.left() - (list.right() - right)).abs() < 0.5, "grid {grid}, scroll {scroll:?}: in the middle");
                (left, right)
            });
            assert_eq!(spans[0], spans[1], "grid {grid}");
        }
    }

    /// The page's bar runs in the margin at the window's edge, and the list's inside its box: each
    /// is dragged by itself, and neither lies on a card.
    #[test]
    fn start_page_scroll_bars_of_the_page_and_the_list_lie_apart() {
        let size = egui::vec2(1400.0, 600.0);
        for of_page in [true, false] {
            let mut drive = Drive::new(size, 200);
            for _ in 0..30 {
                drive.frame(Vec::new());
            }
            let (list, first) = (rect("start:recent"), rect("start:recent:0"));
            let bar = if of_page { egui::pos2(size.x - 9.0, 12.0) } else { egui::pos2(list.right() - 10.0, list.top() + 10.0) };
            assert!(!of_page || bar.x - 5.0 > list.right(), "the page's bar is beside the boxes");
            assert!(first.right() <= list.right() - 14.0, "the list's own bar covers no file");
            assert!((first.left() - list.left() - (list.right() - first.right())).abs() < 0.5, "a row sits in the middle of its box");
            let button =
                |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            drive.frame(vec![egui::Event::PointerMoved(bar)]);
            drive.frame(vec![button(bar, true)]);
            let to = bar + egui::vec2(0.0, 40.0);
            drive.frame(vec![egui::Event::PointerMoved(to)]);
            drive.frame(vec![button(to, false)]);
            drive.frame(Vec::new());
            let page_moved = rect("start:recent").top() < list.top() - 1.0;
            assert_eq!(page_moved, of_page, "the page moves by its own bar only");
            let row = solidcraft_ui_registry::rect_of("start:recent:0").map(|row| row.top() - rect("start:recent").top());
            let list_moved = row.is_none_or(|top| top < first.top() - list.top() - 1.0);
            assert_eq!(list_moved, !of_page, "the list moves by its own bar only");
            assert!(drive.chosen.is_empty(), "a drag on a bar opens nothing");
        }
    }

    /// Shift+Tab goes back through the files that are scrolled out of sight, as Tab goes on.
    #[test]
    fn start_page_recent_files_take_the_focus_backwards_past_the_first_in_sight() {
        for grid in [false, true] {
            let mut drive = Drive::new(egui::vec2(1400.0, 900.0), 200);
            drive.grid = grid;
            drive.frame(Vec::new());
            let over = rect("start:recent").center();
            for _ in 0..30 {
                drive.frame(wheel(over));
            }
            for _ in 0..60 {
                drive.frame(Vec::new());
            }
            let list = rect("start:recent");
            let inside = |i: usize| solidcraft_ui_registry::rect_of(&format!("start:recent:{i}")).is_some_and(|row| row.top() >= list.top() - 1.0);
            let first = (0..200).find(|i| inside(*i)).unwrap();
            assert!(first > 0, "grid {grid}: scrolled");
            drive.click(&format!("start:recent:{first}"));
            let focus = |drive: &Drive| drive.ctx.memory(|memory| memory.focused());
            let before = focus(&drive);
            let tab =
                |pressed| egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::SHIFT };
            drive.frame(vec![tab(true), tab(false)]);
            for _ in 0..60 {
                drive.frame(Vec::new());
            }
            assert_ne!(focus(&drive), before);
            assert!(inside(first - 1), "grid {grid}: the file before {first} has come into sight");
        }
    }

    /// The number to scroll to never leaves the window half empty.
    #[test]
    fn start_page_recent_files_fill_a_window_with_more_room_than_the_number_to_scroll_to() {
        let mut drive = Drive::new(egui::vec2(1400.0, 2000.0), 200);
        drive.scroll = Some(5);
        drive.frame(Vec::new());
        assert!(drawn() > 20, "{}", drawn());
        drive.screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 600.0));
        drive.frame(Vec::new());
        for _ in 0..60 {
            drive.frame(wheel(rect("start:recent").left_top() + egui::vec2(60.0, 60.0)));
        }
        assert!(solidcraft_ui_registry::handle_at("start:recent:4").is_some());
        assert!(solidcraft_ui_registry::handle_at("start:recent:5").is_none(), "in a short one the number ends the list");
    }

    #[test]
    fn start_page_recent_view_switch_sits_over_the_right_end_of_the_list() {
        let mut drive = Drive::new(egui::vec2(1400.0, 900.0), 2);
        let (list, switch) = (rect("start:recent"), rect("start:recent_view:grid"));
        assert!((switch.right() - list.right()).abs() < 1.0 && switch.bottom() <= list.top(), "{switch:?} over {list:?}");
        drive.click("start:recent_view:grid");
        drive.grid = true;
        drive.frame(Vec::new());
        assert!((rect("start:recent:0").top() - rect("start:recent:1").top()).abs() < 0.5, "cards share a row");
        drive.click("start:recent_view:list");
        drive.click("start:recent:1");
        assert_eq!(drive.chosen, [Picked::Grid(true), Picked::Grid(false), Picked::Recent(1)]);
        drive.recent = 0;
        drive.frame(Vec::new());
        assert!(solidcraft_ui_registry::handle_at("start:recent_view:grid").is_none(), "nothing to switch without recent files");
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
                let mut page = page(0, false, true);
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
