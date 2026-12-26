//! An assistant's text as the panel shows it: Markdown (paragraphs, headings, lists, quotes,
//! fenced code, rules, and bold, italic, code, link and picture spans), parsed by [`super::markdown`].
//!
//! Parsing and laying out a long reply every frame would show in the frame time while it streams,
//! so the parsed blocks are kept per conversation item and parsed again only when its text
//! changes.

use crate::ui_kit::BackingTooltipExt as _;
use crate::ui_kit::type_face::RichTextExt as _;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use super::entity_links::{EntityIndex, EntityRef};
use super::markdown::{self, Block, Span};
use super::pictures::{AnswerPictures, Found};
use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId, Margin, RichText, Stroke, vec2};

use solidcraft_theme::Tokens;

/// Hover and click outcome from rendering an assistant Markdown message with entity links.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct LinkInteraction {
    pub hovered: Option<EntityRef>,
    pub clicked: Option<EntityRef>,
    /// The picture clicked, by its place in [`AnswerPictures`].
    pub picture: Option<usize>,
    pub focused: bool,
}

impl LinkInteraction {
    fn merge(&mut self, other: Self) {
        if self.hovered.is_none() {
            self.hovered = other.hovered;
        }
        if self.clicked.is_none() {
            self.clicked = other.clicked;
        }
        self.picture = self.picture.or(other.picture);
        self.focused |= other.focused;
    }
}

/// The pictures drawn for `spans`: each path with its caption.
fn images(spans: &[Span]) -> impl Iterator<Item = (&str, &str)> {
    spans.iter().filter_map(|s| if let Span::Image { alt, path } = s { Some((path.as_str(), alt.as_str())) } else { None })
}

/// Whether `spans` are pictures without captions: they have no line of text above them.
fn only_pictures(spans: &[Span]) -> bool {
    !spans.is_empty() && spans.iter().all(|s| matches!(s, Span::Image { alt, .. } if alt.is_empty()))
}

#[derive(Clone, Debug)]
struct MatchedSpan {
    /// Character range in the laid-out [`egui::Galley`] text.
    start: usize,
    end: usize,
    entity: EntityRef,
}

/// The parsed blocks of `src`, kept in the context's temporary memory under `slot` (the item's
/// index) and replaced when the text changes.
fn blocks(ctx: &egui::Context, slot: usize, src: &str) -> Arc<Vec<Block>> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    let key = h.finish();
    let id = egui::Id::unique(("agent_chat_markdown", slot));
    if let Some((k, b)) = ctx.data(|d| d.get_temp::<(u64, Arc<Vec<Block>>)>(id))
        && k == key
    {
        return b;
    }
    let parsed = Arc::new(markdown::parse(src));
    ctx.data_mut(|d| d.insert_temp(id, (key, parsed.clone())));
    parsed
}

/// Whether rendering `src` with [`show_with_entities`] produces any keyboard Tab stop
/// (fenced code Copy button, hyperlink, picture or its **Show picture**) when screen-reader label
/// focus is off.
pub(super) fn has_tab_stop(ctx: &egui::Context, slot: usize, src: &str, pictures: &AnswerPictures) -> bool {
    let has_picture = |spans: &[Span]| images(spans).any(|(path, _)| pictures.clickable(slot as u64, path));
    let has_link = |spans: &[Span]| spans.iter().any(|s| matches!(s, Span::Link { .. })) || has_picture(spans);
    blocks(ctx, slot, src).iter().any(|block| match block {
        Block::Code { .. } => true,
        Block::Paragraph(s) | Block::Quote(s) => has_link(s),
        Block::List { items, .. } => items.iter().any(|item| has_link(item)),
        Block::Table { header, rows, .. } => {
            header.iter().any(|cell| has_picture(cell)) || rows.iter().any(|row| row.iter().any(|cell| has_link(cell)))
        }
        Block::Heading { spans, .. } => has_picture(spans),
        Block::Pre(_) | Block::Rule => false,
    })
}

fn job(
    ui: &egui::Ui,
    spans: &[Span],
    size: f32,
    color: Color32,
    entities: Option<&EntityIndex>,
    hovered_range: Option<(usize, usize)>,
) -> (LayoutJob, Vec<MatchedSpan>) {
    let t = Tokens::get();
    let mut j = LayoutJob::default();
    j.wrap.max_width = ui.available_width();
    let base = FontId::proportional(size);
    let mut matches = Vec::new();
    let mut char_offset = 0usize;

    let append_slice = |j: &mut LayoutJob, char_offset: &mut usize, text: &str, fmt: TextFormat| {
        if text.is_empty() {
            return;
        }
        *char_offset += text.chars().count();
        j.append(text, 0.0, fmt);
    };

    let append_prose = |j: &mut LayoutJob, matches: &mut Vec<MatchedSpan>, char_offset: &mut usize, text: &str, normal: TextFormat| {
        let Some(index) = entities.filter(|idx| !idx.is_empty()) else {
            append_slice(j, char_offset, text, normal);
            return;
        };
        let found = index.find_in_prose(text);
        if found.is_empty() {
            append_slice(j, char_offset, text, normal);
            return;
        }
        let mut cursor = 0usize;
        for (start, end, entity) in found {
            if start > cursor {
                append_slice(j, char_offset, &text[cursor..start], normal.clone());
            }
            let slice = &text[start..end];
            let c_start = *char_offset;
            let c_end = c_start + slice.chars().count();
            let link_fmt = if hovered_range == Some((c_start, c_end)) {
                TextFormat { color: t.accent, underline: Stroke::new(1.0, t.accent), ..normal.clone() }
            } else {
                TextFormat { color: normal.color, underline: Stroke::new(1.0, t.text_dim.gamma_multiply(0.35)), ..normal.clone() }
            };
            append_slice(j, char_offset, slice, link_fmt);
            matches.push(MatchedSpan { start: c_start, end: c_end, entity: entity.clone() });
            cursor = end;
        }
        if cursor < text.len() {
            append_slice(j, char_offset, &text[cursor..], normal);
        }
    };

    for s in spans {
        let plain = TextFormat { font_id: base.clone(), color, ..Default::default() };
        match s {
            Span::Text(x) => append_prose(&mut j, &mut matches, &mut char_offset, x, plain),
            Span::Bold(x) => {
                let bold = TextFormat { font_id: crate::ui_kit::type_face::semibold(size), color: t.text, ..plain };
                append_prose(&mut j, &mut matches, &mut char_offset, x, bold);
            }
            Span::Italic(x) => append_slice(&mut j, &mut char_offset, x, TextFormat { italics: true, ..plain }),
            Span::Code(x) => {
                let mono = FontId::monospace(size - (t.font_button - t.font_body));
                if let Some(entity) = entities.and_then(|idx| idx.exact(x)) {
                    let c_start = char_offset;
                    let c_end = c_start + x.chars().count();
                    let fmt = if hovered_range == Some((c_start, c_end)) {
                        TextFormat { font_id: mono, color: t.accent, background: t.field, underline: Stroke::new(1.0, t.accent), ..plain }
                    } else {
                        TextFormat {
                            font_id: mono,
                            color,
                            background: t.field,
                            underline: Stroke::new(1.0, t.text_dim.gamma_multiply(0.35)),
                            ..plain
                        }
                    };
                    append_slice(&mut j, &mut char_offset, x, fmt);
                    matches.push(MatchedSpan { start: c_start, end: c_end, entity: entity.clone() });
                } else {
                    append_slice(&mut j, &mut char_offset, x, TextFormat { font_id: mono, background: t.field, ..plain });
                }
            }
            Span::Link { label, .. } => {
                append_slice(&mut j, &mut char_offset, label, TextFormat { color: t.accent, underline: Stroke::new(1.0, t.accent), ..plain });
            }
            Span::Image { alt, .. } => append_slice(&mut j, &mut char_offset, alt, TextFormat { color: t.text_dim, ..plain }),
        }
    }
    (j, matches)
}

/// The host of a web address: `example.com` for `https://example.com/a?b`.
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

fn selectable_galley(ui: &mut egui::Ui, label: egui::Label, selected: bool) -> (egui::Pos2, Arc<egui::Galley>, egui::Response) {
    use egui::text_selection::LabelSelectionState;
    let behind = ui.painter().add(egui::Shape::Noop);
    let (pos, galley, response) = label.selectable(true).layout_in_ui(ui);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), galley.text()));
    // As `egui::Label` draws a label that is not a button.
    let colour = ui.visuals().text_color();
    if ui.is_rect_visible(response.rect) {
        let underline = if response.has_focus() || response.highlighted() { Stroke::new(1.0, colour) } else { Stroke::NONE };
        LabelSelectionState::label_text_selection(ui, &response, pos, Arc::clone(&galley), colour, underline);
    } else if ui.ctx().plugin::<LabelSelectionState>().lock().has_selection() {
        let clip = ui.clip_rect();
        ui.set_clip_rect(egui::Rect::NOTHING);
        LabelSelectionState::label_text_selection(ui, &response, pos, Arc::clone(&galley), colour, Stroke::NONE);
        ui.set_clip_rect(clip);
    }
    if selected {
        let selection = ui.visuals().selection;
        let corner = egui::CornerRadius::same(Tokens::get().radius_sm / 2);
        let mark = egui::epaint::RectShape::new(response.rect, corner, selection.bg_fill, selection.stroke, egui::StrokeKind::Outside);
        ui.painter().set(behind, mark);
    }
    (pos, galley, response)
}

/// A selectable label of the conversation. egui leaves a label scrolled out of view out of the
/// text selection, so a selection whose start had scrolled away was dropped, and Copy missed the
/// hidden text (#11527). Out of view this one still takes part: it keeps its end of the selection
/// and gives its text to Copy, clipped to nothing so it is not drawn and never moves the selection.
/// `selected`: the whole transcript is selected (#10676), so its text is drawn over the selection
/// colour, as egui draws a label's own selection, and outlined with the selection stroke: a
/// prompt's bubble is filled with that same colour, so the fill alone would not show there.
pub(super) fn selectable(ui: &mut egui::Ui, label: egui::Label, selected: bool) -> egui::Response {
    selectable_galley(ui, label, selected).2
}

fn hit_at<'a>(pos: egui::Pos2, galley: &egui::Galley, matches: &'a [MatchedSpan], pointer: egui::Pos2) -> Option<&'a MatchedSpan> {
    let rel = pointer - pos;
    if rel.x < 0.0 || rel.y < 0.0 || rel.y > galley.size().y + 2.0 {
        return None;
    }
    let at = galley.cursor_from_pos(rel).index.0;
    if let Some(hit) = matches.iter().find(|m| m.start <= at && at < m.end) {
        return Some(hit);
    }
    // Cover the right half of the final character without matching trailing whitespace.
    matches.iter().find(|m| {
        if m.end == 0 || at != m.end {
            return false;
        }
        let last = galley.pos_from_cursor(egui::text::CCursor::new(m.end - 1));
        rel.y >= last.top() && rel.y <= last.bottom() && rel.x >= last.min.x && rel.x <= last.min.x + 10.0
    })
}

/// A paragraph's text, then its links as buttons (a laid-out text cannot be clicked in parts) and
/// its pictures.
#[allow(clippy::too_many_arguments)]
fn spans(
    ui: &mut egui::Ui,
    spans: &[Span],
    size: f32,
    color: Color32,
    selected: bool,
    entities: Option<&EntityIndex>,
    hover_key: egui::Id,
    pictures: (u64, &mut AnswerPictures),
) -> LinkInteraction {
    spans_in(ui, spans, size, color, selected, true, entities, hover_key, pictures)
}

/// The pictures of `spans` under their text, small ones where the text does not `wrap`.
#[cfg(not(target_arch = "wasm32"))]
fn show_pictures(ui: &mut egui::Ui, spans: &[Span], wrap: bool, (slot, pictures): (u64, &mut AnswerPictures)) -> LinkInteraction {
    let mut out = LinkInteraction::default();
    if images(spans).next().is_none() {
        return out;
    }
    let t = Tokens::get();
    let max = if wrap { super::panel::AGENT_PICTURE_MAX } else { super::panel::THUMB_MAX };
    let plain = |path: &str| RichText::new(path).color(t.text_dim).size(t.font_small);
    let mut more = Vec::new();
    ui.horizontal_wrapped(|ui| {
        for (path, alt) in images(spans) {
            match pictures.file(slot, path, alt) {
                Some((at, Some(Found::Picture(picture)))) => {
                    if let Some(thumb) = super::panel::picture_thumb(ui, &format!("agent_chat:answer_picture:{slot}:{at}"), &picture, max) {
                        out.focused |= thumb.has_focus();
                        out.picture = out.picture.or(thumb.clicked().then_some(at));
                    }
                }
                Some((at, Some(Found::Asks(real)))) => {
                    ui.label(plain(&super::pictures::shown(&real)));
                    let show = crate::ui_kit::button(ui, tr!("ui.agent_chat_show_picture"), crate::ui_kit::Button::Small);
                    solidcraft_ui_registry::publish_handle(&format!("agent_chat:show_picture:{slot}:{at}"), show.rect.center());
                    out.focused |= show.has_focus();
                    if show.clicked() {
                        pictures.show(real);
                    }
                }
                Some((_, None)) => {
                    ui.add(egui::Spinner::new().size(t.space_24));
                }
                None => more.push(path),
            }
        }
        if !more.is_empty() {
            ui.label(plain(&more.join("\n")));
        }
    });
    if pictures.waiting() {
        ui.request_repaint();
    }
    out
}

#[cfg(target_arch = "wasm32")]
fn show_pictures(_: &mut egui::Ui, _: &[Span], _: bool, _: (u64, &mut AnswerPictures)) -> LinkInteraction {
    LinkInteraction::default()
}

/// [`spans`]; `wrap` false keeps the text on one line however narrow the panel (a table cell: the
/// table scrolls sideways instead of breaking words).
#[allow(clippy::too_many_arguments)]
fn spans_in(
    ui: &mut egui::Ui,
    spans: &[Span],
    size: f32,
    color: Color32,
    selected: bool,
    wrap: bool,
    entities: Option<&EntityIndex>,
    hover_key: egui::Id,
    pictures: (u64, &mut AnswerPictures),
) -> LinkInteraction {
    let t = Tokens::get();
    if only_pictures(spans) {
        return show_pictures(ui, spans, wrap, pictures);
    }
    let prev_hovered = ui.data(|d| d.get_temp::<(usize, usize)>(hover_key));
    let (mut text, matches) = job(ui, spans, size, color, entities, prev_hovered);
    if !wrap {
        text.wrap.max_width = f32::INFINITY;
    }
    let (pos, galley, response) =
        selectable_galley(ui, egui::Label::new(text).wrap_mode(if wrap { egui::TextWrapMode::Wrap } else { egui::TextWrapMode::Extend }), selected);
    let mut out = LinkInteraction { focused: response.has_focus(), ..Default::default() };
    if !matches.is_empty() {
        let hovered = if response.hovered()
            && let Some(pointer) = ui.input(|i| i.pointer.hover_pos())
        {
            hit_at(pos, &galley, &matches, pointer)
        } else {
            None
        };
        let next_range = hovered.map(|m| (m.start, m.end));
        if next_range != prev_hovered {
            if let Some(range) = next_range {
                ui.data_mut(|d| d.insert_temp(hover_key, range));
            } else {
                ui.data_mut(|d| d.remove::<(usize, usize)>(hover_key));
            }
            ui.ctx().request_repaint();
        }
        if let Some(m) = hovered {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            response.clone().backing_on_hover_text_at_pointer(format!("{} · {}", m.entity.name, m.entity.kind.label()));
            out.hovered = Some(m.entity.clone());
        }
        let press_key = egui::Id::unique(("agent_chat_link_press", ui.ctx().viewport_id()));
        let pass = ui.ctx().cumulative_pass_nr();
        let (primary_pressed, primary_down, primary_released, decidedly_dragging, event_press_origin, release_pos) = ui.input(|i| {
            let event_press_origin = i.events.iter().rev().find_map(|e| match e {
                egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, .. } => Some(*pos),
                _ => None,
            });
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.primary_released(),
                i.pointer.is_decidedly_dragging(),
                i.pointer.press_origin().or(event_press_origin),
                response.interact_pointer_pos().or_else(|| i.pointer.latest_pos().or_else(|| i.pointer.hover_pos())),
            )
        });
        if primary_pressed && let Some(origin) = event_press_origin {
            ui.ctx().data_mut(|d| d.insert_temp(press_key, (pass, origin)));
        } else if !primary_down && !primary_released {
            ui.ctx().data_mut(|d| {
                if d.get_temp::<(u64, egui::Pos2)>(press_key).is_some_and(|(saved_pass, _)| saved_pass < pass) {
                    d.remove::<(u64, egui::Pos2)>(press_key);
                }
            });
        }
        let press_origin = event_press_origin.or_else(|| ui.ctx().data(|d| d.get_temp::<(u64, egui::Pos2)>(press_key).map(|(_, p)| p)));
        let small_move = !decidedly_dragging && press_origin.zip(release_pos).is_none_or(|(a, b)| (b - a).length() <= 6.0);
        let clicked_here = (response.clicked() || (primary_released && response.hovered())) && !response.double_clicked() && small_move;
        if clicked_here
            && let Some(click_pos) = release_pos
            && let Some(m) = hit_at(pos, &galley, &matches, click_pos)
            && press_origin.is_none_or(|origin| {
                (click_pos - origin).length() <= 6.0
                    || hit_at(pos, &galley, &matches, origin).is_some_and(|start| start.start == m.start && start.end == m.end)
            })
        {
            ui.ctx().plugin::<egui::text_selection::LabelSelectionState>().lock().clear_selection();
            out.clicked = Some(m.entity.clone());
        }
    }
    let links: Vec<(&str, &str)> =
        spans.iter().filter_map(|s| if let Span::Link { label, url } = s { Some((label.as_str(), url.as_str())) } else { None }).collect();
    if !links.is_empty() {
        ui.horizontal_wrapped(|ui| {
            for (label, url) in links {
                // The text above already shows the label; the button says where it goes.
                let to = format!("↗ {}", host(url));
                let link = ui
                    .hyperlink_to(RichText::new(to).size(size - (t.font_button - t.font_body)), url)
                    .backing_on_hover_text(format!("{label}: {url}"));
                out.focused |= link.has_focus();
            }
        });
    }
    out.merge(show_pictures(ui, spans, wrap, pictures));
    out
}

/// The blocks as plain text, as they read on screen: what Copy takes from a reply when the whole
/// transcript is selected (#10676).
pub(super) fn plain_text(blocks: &[Block]) -> String {
    let mut out: Vec<String> = Vec::new();
    for block in blocks {
        out.push(match block {
            Block::Paragraph(s) | Block::Heading { spans: s, .. } => markdown::plain(s),
            Block::Code { text, .. } | Block::Pre(text) | Block::Table { source: text, .. } => text.trim_end_matches('\n').to_owned(),
            Block::List { ordered, start, items } => items
                .iter()
                .enumerate()
                .map(|(i, item)| {
                    let mark = if *ordered { format!("{}.", start.saturating_add(i as u64)) } else { "•".to_string() };
                    format!("{mark} {}", markdown::plain(item))
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Block::Quote(s) => format!("> {}", markdown::plain(s)),
            Block::Rule => "---".to_string(),
        });
    }
    out.join("\n\n")
}

/// Draw `src` as Markdown, optionally making recognized part/entity names interactive links.
pub(super) fn show_with_entities(
    ui: &mut egui::Ui,
    slot: usize,
    src: &str,
    selected: bool,
    entities: Option<&EntityIndex>,
    pictures: &mut AnswerPictures,
) -> LinkInteraction {
    let of = slot as u64;
    let t = Tokens::get();
    let size = t.font_button;
    let parsed = blocks(ui.ctx(), slot, src);
    let mut out = LinkInteraction::default();
    for (n, block) in parsed.iter().enumerate() {
        match block {
            Block::Paragraph(s) => {
                out.merge(spans(
                    ui,
                    s,
                    size,
                    t.text,
                    selected,
                    entities,
                    egui::Id::unique(("agent_chat_link_hover", slot, n, 0usize)),
                    (of, &mut *pictures),
                ));
            }
            Block::Heading { level, spans: s } => {
                let size = match level {
                    1 => t.font_article_heading,
                    2 => t.font_subtitle,
                    _ => t.font_heading,
                };
                ui.add_space(4.0);
                if !only_pictures(s) {
                    selectable(ui, egui::Label::new(RichText::new(markdown::plain(s)).size(size).semibold().color(t.text)).wrap(), selected);
                }
                out.merge(show_pictures(ui, s, true, (of, &mut *pictures)));
            }
            Block::Code { lang, text } => {
                let bar_h = ui.spacing().interact_size.y.max(t.font_small + 8.0);
                let block_resp = crate::ui_kit::Container::show_backing(
                    ui,
                    egui::Frame::NONE.fill(t.field).corner_radius(t.radius_sm).inner_margin(Margin::same(6)),
                    |ui| {
                        ui.set_width(ui.available_width());
                        // Reserve a header strip for the language tag and top-right Copy button so
                        // the button never covers the first line of code when scrolled to the top.
                        ui.horizontal(|ui| {
                            ui.set_min_height(bar_h);
                            if !lang.is_empty() {
                                ui.label(RichText::new(lang).size(t.font_small).color(t.text_dim));
                            }
                        });
                        selectable(
                            ui,
                            egui::Label::new(RichText::new(text).monospace().size(size - (t.font_button - t.font_body)).color(t.text)).wrap(),
                            selected,
                        );
                    },
                );
                let inner = block_resp.response.rect.shrink(6.0);
                let clip = ui.clip_rect();
                let min_y = inner.min.y;
                let max_y = (inner.max.y - bar_h).max(min_y);
                let sticky_y = (clip.min.y + 4.0).max(min_y).min(max_y);
                let btn_bottom = (sticky_y + bar_h).min(inner.max.y);
                let btn_rect = egui::Rect::from_min_max(egui::pos2(inner.min.x, sticky_y), egui::pos2(inner.max.x, btn_bottom));
                let mut copy_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt(("agent_chat_code_copy", slot, n))
                        .max_rect(btn_rect)
                        .layout(egui::Layout::right_to_left(egui::Align::Center)),
                );
                copy_ui.set_clip_rect(clip.intersect(block_resp.response.rect));
                if crate::ui_kit::button(&mut copy_ui, tr!("ui.agent_chat_copy"), crate::ui_kit::Button::Small).clicked() {
                    ui.ctx().copy_text(text.clone());
                }
            }
            Block::List { ordered, start, items } => {
                for (i, item) in items.iter().enumerate() {
                    ui.horizontal_top(|ui| {
                        let mark = if *ordered { format!("{}.", start.saturating_add(i as u64)) } else { "•".to_string() };
                        ui.label(RichText::new(mark).size(size).color(t.text_dim));
                        let item_out = ui.vertical(|ui| {
                            spans(
                                ui,
                                item,
                                size,
                                t.text,
                                selected,
                                entities,
                                egui::Id::unique(("agent_chat_link_hover", slot, n, i)),
                                (of, &mut *pictures),
                            )
                        });
                        out.merge(item_out.inner);
                    });
                }
            }
            Block::Quote(s) => {
                ui.horizontal_top(|ui| {
                    let (bar, _) = ui.allocate_exact_size(vec2(3.0, 16.0), egui::Sense::hover());
                    ui.painter().rect_filled(bar, t.radius_sm / 4, t.border);
                    let quote_out = ui.vertical(|ui| {
                        spans(
                            ui,
                            s,
                            size,
                            t.text_dim,
                            selected,
                            entities,
                            egui::Id::unique(("agent_chat_link_hover", slot, n, 0usize)),
                            (of, &mut *pictures),
                        )
                    });
                    out.merge(quote_out.inner);
                });
            }
            Block::Table { header, rows, .. } => {
                egui::ScrollArea::horizontal().id_salt(("agent_chat_table", slot, n)).show(ui, |ui| {
                    egui::Grid::new(("agent_chat_table_grid", slot, n)).striped(true).spacing(vec2(14.0, 4.0)).show(ui, |ui| {
                        for cell in header {
                            let cell_out = ui.vertical(|ui| {
                                if !only_pictures(cell) {
                                    let head = RichText::new(markdown::plain(cell)).size(size).semibold().color(t.text);
                                    selectable(ui, egui::Label::new(head).extend(), selected);
                                }
                                show_pictures(ui, cell, false, (of, &mut *pictures))
                            });
                            out.merge(cell_out.inner);
                        }
                        ui.end_row();
                        for (row_idx, row) in rows.iter().enumerate() {
                            for (col_idx, cell) in row.iter().enumerate() {
                                // One grid item per cell: the text and its link buttons share it.
                                let cell_out = ui.vertical(|ui| {
                                    spans_in(
                                        ui,
                                        cell,
                                        size,
                                        t.text,
                                        selected,
                                        false,
                                        entities,
                                        egui::Id::unique(("agent_chat_link_hover", slot, n, row_idx * 32 + col_idx + 1)),
                                        (of, &mut *pictures),
                                    )
                                });
                                out.merge(cell_out.inner);
                            }
                            ui.end_row();
                        }
                    });
                });
            }
            Block::Pre(text) => {
                egui::ScrollArea::horizontal().id_salt(("agent_chat_pre", slot, text.len())).show(ui, |ui| {
                    selectable(ui, egui::Label::new(RichText::new(text).monospace().size(t.font_small).color(t.text)), selected);
                });
            }
            Block::Rule => {
                ui.separator();
            }
        }
        ui.add_space(3.0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::entity_links::{EntityIndex, EntityKind, EntityRef, EntityTarget};
    use super::super::markdown;

    #[test]
    fn a_link_button_names_the_host() {
        assert_eq!(super::host("https://example.com/a?b#c"), "example.com");
        assert_eq!(super::host("http://localhost:8080/x"), "localhost:8080");
        assert_eq!(super::host("https://a.b"), "a.b");
    }

    #[test]
    fn layout_job_and_plain_text_preserve_every_character_with_entity_links() {
        let md = "Inspect `Cartridge`, **Bracket Assembly**, and [external Bracket](https://example.com/Bracket).";
        let blocks = markdown::parse(md);
        let index = EntityIndex::from_entries(vec![
            EntityRef { name: "Cartridge".into(), kind: EntityKind::Occurrence, target: EntityTarget::Occurrence { path: vec![1], component: 2 } },
            EntityRef { name: "Bracket Assembly".into(), kind: EntityKind::Body, target: EntityTarget::Body { name: "Bracket Assembly".into() } },
            EntityRef { name: "Bracket".into(), kind: EntityKind::Body, target: EntityTarget::Body { name: "Bracket".into() } },
        ]);
        let super::markdown::Block::Paragraph(spans) = &blocks[0] else {
            panic!("expected paragraph");
        };
        let ctx = crate::fonts::test_context();
        let input = egui::RawInput::default();
        let mut plain_job_text = String::new();
        let mut linked_job_text = String::new();
        let mut match_ranges = Vec::new();
        let mut out = ctx.run_ui(input, |ui| {
            let t = solidcraft_theme::Tokens::get();
            plain_job_text = super::job(ui, spans, t.font_button, t.text, None, None).0.text;
            let (linked_job, matches) = super::job(ui, spans, t.font_button, t.text, Some(&index), None);
            linked_job_text = linked_job.text;
            match_ranges = matches.into_iter().map(|m| (m.start, m.end, m.entity.name)).collect();
        });
        out.textures_delta.clear();
        assert_eq!(linked_job_text, plain_job_text, "LayoutJob text must remain character-for-character identical");
        assert_eq!(
            match_ranges,
            vec![(8, 17, "Cartridge".to_string()), (19, 35, "Bracket Assembly".to_string())],
            "only backticked code and prose/bold outside external links should match"
        );
        assert_eq!(super::plain_text(&blocks), "Inspect Cartridge, Bracket Assembly, and external Bracket (https://example.com/Bracket).");
    }
}
