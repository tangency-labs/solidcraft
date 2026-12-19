//! Cached display model, classification badges, and multi-qualifier/tag search matching.
//!
//! Pre-lowers row haystacks once per `(document_id, model_revision)` and caches filtered indices,
//! tab counts, per-chip counts, and document tag frequency counts so steady frames perform zero
//! per-row allocations or repeated string lowercasing even on 1,000–5,000 parameter collections.

use std::collections::{BTreeMap, BTreeSet};

use solidcraft_engine::doc::expr;
use solidcraft_theme::Tokens;

use super::super::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(in crate::params_dialog) enum Scope {
    #[default]
    All,
    Group(u64),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(in crate::params_dialog) enum FilterChip {
    #[default]
    All,
    Formulas,
    Literals,
    Text,
    Unused,
    Errors,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::params_dialog) enum RowKind {
    Error,
    Driven,
    TextFormula,
    TextLiteral,
    Formula,
    Literal,
}

#[derive(Clone, Debug)]
struct RowHaystack {
    name_lower: String,
    leaf: String,
    expr_lower: String,
    comment_lower: String,
    group_lower: String,
    group_path_lower: String,
    measures_lower: String,
    text_lower: String,
    unit_lower: String,
    unit_label_lower: String,
    tags_lower: Vec<String>,
    kind: RowKind,
    is_named: bool,
    is_text: bool,
    favorite: bool,
    unused: bool,
    has_error: bool,
}

impl RowHaystack {
    fn from_row(r: &Row, group_paths: &BTreeMap<u64, String>) -> Self {
        let leaf = r.name.rsplit_once('.').map_or(r.name.as_str(), |(_, leaf)| leaf).to_owned();
        let group_path = r.user_group.and_then(|id| group_paths.get(&id).map(String::as_str)).unwrap_or("");
        Self {
            name_lower: r.name.to_ascii_lowercase(),
            leaf,
            expr_lower: r.expression.to_ascii_lowercase(),
            comment_lower: r.comment.to_ascii_lowercase(),
            group_lower: r.group.to_ascii_lowercase(),
            group_path_lower: group_path.to_ascii_lowercase(),
            measures_lower: r.measures.to_ascii_lowercase(),
            text_lower: r.text.as_deref().unwrap_or("").to_ascii_lowercase(),
            unit_lower: r.unit.to_ascii_lowercase(),
            unit_label_lower: unit_label(&r.unit).to_ascii_lowercase(),
            tags_lower: r.tags.iter().map(|t| t.to_lowercase()).collect(),
            kind: row_kind(r),
            is_named: redesign::named(r),
            is_text: is_text_param(r),
            favorite: r.favorite,
            unused: r.readers.is_empty(),
            has_error: r.error.is_some(),
        }
    }

    fn matches_plain(&self, default_label_lower: &str, lower: &str) -> bool {
        self.name_lower.contains(lower)
            || self.expr_lower.contains(lower)
            || self.comment_lower.contains(lower)
            || self.group_lower.contains(lower)
            || self.measures_lower.contains(lower)
            || (!self.text_lower.is_empty() && self.text_lower.contains(lower))
            || self.group_path_lower.contains(lower)
            || (!default_label_lower.is_empty() && default_label_lower.contains(lower))
            || self.tags_lower.iter().any(|tag| tag.contains(lower))
            || solidcraft_engine::doc::name_words_match(&self.name_lower, lower)
            || solidcraft_engine::doc::name_words_match(&self.leaf, lower)
    }

    fn matches_tokens(&self, tokens: &[QueryToken], default_label_lower: &str) -> bool {
        for token in tokens {
            let ok = match token {
                QueryToken::Plain(t) => self.matches_plain(default_label_lower, t),
                QueryToken::Formula(rest) => {
                    matches!(self.kind, RowKind::Formula | RowKind::TextFormula) && (rest.is_empty() || self.matches_plain(default_label_lower, rest))
                }
                QueryToken::Literal(rest) => self.kind == RowKind::Literal && (rest.is_empty() || self.matches_plain(default_label_lower, rest)),
                QueryToken::Text(rest) => self.is_text && (rest.is_empty() || self.matches_plain(default_label_lower, rest)),
                QueryToken::Fav(rest) => self.favorite && (rest.is_empty() || self.matches_plain(default_label_lower, rest)),
                QueryToken::Unused(rest) => self.unused && (rest.is_empty() || self.matches_plain(default_label_lower, rest)),
                QueryToken::Err(rest) => self.has_error && (rest.is_empty() || self.matches_plain(default_label_lower, rest)),
                QueryToken::Group(rest) => {
                    rest.is_empty()
                        || self.group_path_lower.contains(rest)
                        || (!default_label_lower.is_empty() && default_label_lower.contains(rest))
                        || self.group_lower.contains(rest)
                }
                QueryToken::Unit(rest) => rest.is_empty() || self.unit_lower.contains(rest) || self.unit_label_lower.contains(rest),
                QueryToken::Tag(rest) => {
                    if rest.is_empty() {
                        !self.tags_lower.is_empty()
                    } else {
                        self.tags_lower.iter().any(|tag| tag.contains(rest))
                    }
                }
            };
            if !ok {
                return false;
            }
        }
        true
    }

    fn matches_chip(&self, chip: FilterChip) -> bool {
        match chip {
            FilterChip::All => true,
            FilterChip::Formulas => matches!(self.kind, RowKind::Formula | RowKind::TextFormula),
            FilterChip::Literals => self.kind == RowKind::Literal,
            FilterChip::Text => self.is_text,
            FilterChip::Unused => self.unused,
            FilterChip::Errors => self.has_error,
        }
    }

    fn matches_tag_filters(&self, tag_filters: &BTreeSet<String>, match_all: bool) -> bool {
        if tag_filters.is_empty() {
            return true;
        }
        if match_all {
            tag_filters.iter().all(|wanted| self.tags_lower.iter().any(|t| t == wanted))
        } else {
            tag_filters.iter().any(|wanted| self.tags_lower.iter().any(|t| t == wanted))
        }
    }
}

#[derive(Clone, Debug)]
enum QueryToken {
    Plain(String),
    Formula(String),
    Literal(String),
    Text(String),
    Fav(String),
    Unused(String),
    Err(String),
    Group(String),
    Unit(String),
    Tag(String),
}

fn parse_query(raw: &str) -> Vec<QueryToken> {
    raw.split_whitespace()
        .map(|tok| {
            let lower = tok.to_lowercase();
            if let Some(rest) = lower.strip_prefix("fx:").or_else(|| lower.strip_prefix("formula:")) {
                QueryToken::Formula(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("lit:").or_else(|| lower.strip_prefix("val:")) {
                QueryToken::Literal(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("text:") {
                QueryToken::Text(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("fav:") {
                QueryToken::Fav(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("unused:") {
                QueryToken::Unused(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("err:") {
                QueryToken::Err(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("g:").or_else(|| lower.strip_prefix("group:")) {
                QueryToken::Group(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("u:").or_else(|| lower.strip_prefix("unit:")) {
                QueryToken::Unit(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("t:").or_else(|| lower.strip_prefix("tag:")) {
                QueryToken::Tag(rest.to_owned())
            } else {
                QueryToken::Plain(lower)
            }
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct FilterKey {
    base: (String, u64),
    query: String,
    chip: FilterChip,
    tag_filters: BTreeSet<String>,
    tag_match_all: bool,
}

#[derive(Default)]
pub(in crate::params_dialog) struct DisplayIndex {
    base_key: Option<(String, u64)>,
    haystacks: Vec<RowHaystack>,
    /// Unique document tags as `(display_name, param_count)`, sorted by usage desc then alpha.
    doc_tags: Vec<(String, usize)>,
    filter_key: Option<FilterKey>,
    visible_indices: Vec<usize>,
    /// Tab counts `[favorites, groups, dimensions]` under active query + chip + tag filters.
    tab_counts: [usize; 3],
    /// Per-page chip counts `[page][chip_index]` under active query + tag filters (ignoring active chip).
    chip_counts: [[usize; 6]; 3],
    /// Telemetry counters for performance tests.
    pub base_rebuilds: u32,
    pub filter_rebuilds: u32,
}

impl DisplayIndex {
    pub fn ensure(
        &mut self,
        key: &(String, u64),
        all: &[Row],
        group_paths: &BTreeMap<u64, String>,
        query: &str,
        chip: FilterChip,
        tag_filters: &BTreeSet<String>,
        tag_match_all: bool,
    ) {
        let base_stale = self.base_key.as_ref() != Some(key) || self.haystacks.len() != all.len();
        if base_stale {
            self.haystacks = all.iter().map(|r| RowHaystack::from_row(r, group_paths)).collect();
            let mut counts: BTreeMap<String, (String, usize)> = BTreeMap::new();
            for row in all {
                for tag in &row.tags {
                    let lower = tag.to_lowercase();
                    counts.entry(lower).and_modify(|(_, c)| *c += 1).or_insert_with(|| (tag.clone(), 1));
                }
            }
            let mut doc_tags: Vec<(String, usize)> = counts.into_values().collect();
            doc_tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())).then_with(|| a.0.cmp(&b.0)));
            self.doc_tags = doc_tags;
            self.base_key = Some(key.clone());
            self.filter_key = None;
            self.base_rebuilds = self.base_rebuilds.saturating_add(1);
        }

        let fk = FilterKey { base: key.clone(), query: query.trim().to_owned(), chip, tag_filters: tag_filters.clone(), tag_match_all };
        if self.filter_key.as_ref() == Some(&fk) {
            return;
        }

        let tokens = parse_query(&fk.query);
        let ungrouped_lower = tr!("parameters.sheet.ungrouped").to_lowercase();
        self.visible_indices.clear();
        self.tab_counts = [0; 3];
        self.chip_counts = [[0; 6]; 3];
        let chips = [FilterChip::All, FilterChip::Formulas, FilterChip::Literals, FilterChip::Text, FilterChip::Unused, FilterChip::Errors];
        for (idx, (row, hay)) in all.iter().zip(&self.haystacks).enumerate() {
            let default_label = if row.source == "user" && row.user_group.is_none() { ungrouped_lower.as_str() } else { "" };
            if !hay.matches_tokens(&tokens, default_label) || !hay.matches_tag_filters(&fk.tag_filters, fk.tag_match_all) {
                continue;
            }
            let on_page = [hay.is_named && hay.favorite, hay.is_named, !hay.is_named];
            for (ci, c) in chips.iter().enumerate() {
                if hay.matches_chip(*c) {
                    for (pi, active) in on_page.iter().enumerate() {
                        if *active {
                            self.chip_counts[pi][ci] += 1;
                        }
                    }
                }
            }
            if hay.matches_chip(fk.chip) {
                self.visible_indices.push(idx);
                for (pi, active) in on_page.iter().enumerate() {
                    if *active {
                        self.tab_counts[pi] += 1;
                    }
                }
            }
        }
        self.filter_key = Some(fk);
        self.filter_rebuilds = self.filter_rebuilds.saturating_add(1);
    }

    pub fn visible_rows<'a>(&self, all: &'a [Row]) -> Vec<&'a Row> {
        self.visible_indices.iter().filter_map(|&i| all.get(i)).collect()
    }

    pub fn tab_counts(&self) -> [usize; 3] {
        self.tab_counts
    }

    pub fn chip_count(&self, page: usize, chip_index: usize) -> usize {
        self.chip_counts.get(page).and_then(|p| p.get(chip_index)).copied().unwrap_or(0)
    }

    pub fn doc_tags(&self) -> &[(String, usize)] {
        &self.doc_tags
    }

    /// Resolve a lowercase canonical tag key to its display casing in the document.
    pub fn display_tag<'a>(&'a self, lower_key: &'a str) -> &'a str {
        self.doc_tags.iter().find(|(name, _)| name.to_lowercase() == lower_key).map_or(lower_key, |(name, _)| name.as_str())
    }
}

/// Classify a parameter row so formulas, direct literals, text, driven dimensions, and errors
/// are visually distinguishable at a glance (#11978).
pub(in crate::params_dialog) fn row_kind(r: &Row) -> RowKind {
    if r.error.is_some() {
        return RowKind::Error;
    }
    if r.read_only {
        return RowKind::Driven;
    }
    if is_text_param(r) {
        return if r.built_text { RowKind::TextFormula } else { RowKind::TextLiteral };
    }
    if expr::is_literal(&r.expression) { RowKind::Literal } else { RowKind::Formula }
}

pub(in crate::params_dialog) fn kind_column() -> ui_kit::GridColumn {
    let t = Tokens::get();
    ui_kit::GridColumn::new("kind", "", 0.0, ui_kit::CellKind::Custom).icon_only().min_content_width(t.control_height)
}

pub(in crate::params_dialog) fn kind_text(r: &Row) -> &'static str {
    match row_kind(r) {
        RowKind::Error => "!",
        RowKind::Driven => "ref",
        RowKind::TextFormula => "fxT",
        RowKind::TextLiteral => "T",
        RowKind::Formula => "fx",
        RowKind::Literal => "#",
    }
}

pub(in crate::params_dialog) fn kind_label(r: &Row) -> &'static str {
    match row_kind(r) {
        RowKind::Error => tr!("parameters.sheet.errors"),
        RowKind::Driven => tr!("parameters.sheet.driven"),
        RowKind::TextFormula => tr!("parameters.sheet.built"),
        RowKind::TextLiteral => tr!("ui.text"),
        RowKind::Formula => tr!("parameters.sheet.formulas"),
        RowKind::Literal => tr!("parameters.sheet.values"),
    }
}

pub(in crate::params_dialog) fn draw_kind(ui: &mut egui::Ui, r: &Row) -> egui::Response {
    let t = Tokens::get();
    let kind = row_kind(r);
    let badge = kind_text(r);
    let size = egui::vec2(ui.available_width().max(t.control_height), ui.available_height().max(t.space_16 + t.space_4));
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let is_formula = matches!(kind, RowKind::Formula | RowKind::TextFormula);
        let is_error = kind == RowKind::Error;
        if is_formula || is_error {
            let pill_w = (rect.width() - t.space_2).clamp(22.0, 30.0);
            let pill_h = t.font_small + t.space_6;
            let pill = egui::Rect::from_center_size(rect.center(), egui::vec2(pill_w, pill_h));
            let (fill, stroke_col, ink) = if is_error {
                (t.form_error_fill, t.form_error.gamma_multiply(0.5), t.form_error)
            } else {
                (t.form_primary.gamma_multiply(0.24), t.form_primary.gamma_multiply(0.55), t.form_primary)
            };
            ui.painter().rect_filled(pill, t.radius_sm, fill);
            ui.painter().rect_stroke(pill, t.radius_sm, egui::Stroke::new(1.0, stroke_col), egui::StrokeKind::Inside);
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, badge, egui::FontId::monospace(t.font_small), ink);
        } else {
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, badge, egui::FontId::monospace(t.font_small), t.form_dim);
        }
    }
    crate::scenario::publish_target(&format!("params:inspect:{}", r.name), rect);
    response.backing_on_hover_text(kind_label(r))
}

/// Direct per-row matcher used by unit tests and Shift-selection snapshot.
pub(in crate::params_dialog) fn matches_row(d: &ParamsDialog, r: &Row) -> bool {
    let hay = RowHaystack::from_row(r, &d.group_paths);
    let tokens = parse_query(d.filter.trim());
    let ungrouped_lower = tr!("parameters.sheet.ungrouped").to_lowercase();
    let default_label = if r.source == "user" && r.user_group.is_none() { ungrouped_lower.as_str() } else { "" };
    hay.matches_tokens(&tokens, default_label)
        && hay.matches_chip(d.workbench.chip)
        && hay.matches_tag_filters(&d.workbench.tag_filters, d.workbench.tag_match_all)
}

pub(in crate::params_dialog) fn reads(doc: &solidcraft_engine::doc::Document, row: &Row, expression: &str) -> Vec<String> {
    if !is_text_param(row) {
        return expr::references(expression);
    }
    // A namespace created later must not turn saved literal words into dependencies.
    let built = if expression == row.expression { row.built_text } else { doc.builds_text(expression) };
    if built { solidcraft_engine::doc::text_params::references(expression) } else { Vec::new() }
}

pub(in crate::params_dialog) fn filtered_sections<'a>(visible: &[&'a Row], d: &ParamsDialog) -> Sections<'a> {
    let mut s = sections(visible, d.sort);
    s.users = visible.iter().copied().filter(|r| redesign::named(r)).collect();
    d.sort.apply(&mut s.users, |r| r.name.as_str());
    s
}

pub(in crate::params_dialog) fn tab(d: &ParamsDialog) -> usize {
    if d.redesign.view == redesign::View::Dimensions {
        2
    } else if d.workbench.favorites {
        0
    } else {
        1
    }
}
