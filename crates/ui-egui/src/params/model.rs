//! Cached display model, classification helpers, multi-mode / multi-chip search matching,
//! autocomplete catalogs, and UTF-8-safe match highlighting.
//!
//! Pre-lowers row haystacks and parses expression dependencies ONCE per `(document_id,
//! model_revision)` so steady frames perform zero per-row allocations, zero repeated string
//! lowercasing, and zero repeated dependency analysis even on 1,000–5,000 parameter collections.

use std::collections::{BTreeMap, BTreeSet};

use solidcraft_engine::doc::expr;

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

impl FilterChip {
    pub fn label(self) -> &'static str {
        match self {
            Self::All => tr!("ui.all"),
            Self::Formulas => tr!("parameters.sheet.formulas"),
            Self::Literals => tr!("parameters.sheet.values"),
            Self::Text => tr!("ui.text"),
            Self::Unused => tr!("parameters.sheet.unused"),
            Self::Errors => tr!("parameters.sheet.errors"),
        }
    }

    pub fn from_token(token: &str) -> Option<Self> {
        match token.trim().to_lowercase().as_str() {
            "all" => Some(Self::All),
            "fx" | "formula" | "formulas" => Some(Self::Formulas),
            "lit" | "literal" | "literals" | "value" | "values" | "number" | "numeric" => Some(Self::Literals),
            "text" | "str" | "string" => Some(Self::Text),
            "unused" | "orphan" => Some(Self::Unused),
            "err" | "error" | "errors" | "invalid" => Some(Self::Errors),
            _ => None,
        }
    }
}

/// Active mode selected on the unified search bar (`[ All ▾ | Search parameters… × ]`).
///
/// `SearchMode::All` is the default omni-search preserving cross-field search (`#9706`), while
/// `SearchMode::Name` scopes matching and highlighting strictly to parameter names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(in crate::params_dialog) enum SearchMode {
    #[default]
    All,
    Name,
    Group,
    Tags,
    Type,
    Expression,
    Value,
    Unit,
    Comment,
    Dependencies,
    UsedBy,
    Unused,
    Errors,
}

impl SearchMode {
    pub const CORE: [Self; 6] = [Self::All, Self::Name, Self::Group, Self::Tags, Self::Type, Self::Expression];
    pub const EXTRA: [Self; 7] = [Self::Value, Self::Unit, Self::Comment, Self::Dependencies, Self::UsedBy, Self::Unused, Self::Errors];

    pub fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Name => "name",
            Self::Group => "group",
            Self::Tags => "tags",
            Self::Type => "type",
            Self::Expression => "expression",
            Self::Value => "value",
            Self::Unit => "unit",
            Self::Comment => "comment",
            Self::Dependencies => "dependencies",
            Self::UsedBy => "used_by",
            Self::Unused => "unused",
            Self::Errors => "errors",
        }
    }

    /// Full localized mode label shown in the mode selector dropdown.
    pub fn label(self) -> &'static str {
        match self {
            Self::All => tr!("ui.all"),
            Self::Name => solidcraft_ui_text::tr_label("Name"),
            Self::Group => tr!("parameters.inspector.group"),
            Self::Tags => tr!("parameters.tags.filter"),
            Self::Type => solidcraft_ui_text::tr_label("Type"),
            Self::Expression => tr!("parameters.inspector.expression"),
            Self::Value => solidcraft_ui_text::tr_label("Value"),
            Self::Unit => solidcraft_ui_text::tr_label("Unit"),
            Self::Comment => solidcraft_ui_text::tr_label("Comment"),
            Self::Dependencies => tr!("parameters.inspector.dependencies"),
            Self::UsedBy => tr!("parameters.inspector.used_by"),
            Self::Unused => tr!("parameters.sheet.unused"),
            Self::Errors => tr!("parameters.sheet.errors"),
        }
    }

    /// Concise button label inside the search selector segment so the text input stays roomy.
    pub fn short_label(self) -> &'static str {
        match self {
            Self::Expression => tr!("parameters.search.mode_expr_short"),
            Self::Dependencies => tr!("parameters.search.mode_deps_short"),
            _ => self.label(),
        }
    }

    /// Contextual placeholder shown inside the search text box for each mode.
    pub fn placeholder(self) -> &'static str {
        match self {
            Self::All => tr!("parameters.sheet.search"),
            Self::Name => tr!("parameters.search.placeholder_name"),
            Self::Group => tr!("parameters.search.placeholder_group"),
            Self::Tags => tr!("parameters.search.placeholder_tags"),
            Self::Type => tr!("parameters.search.placeholder_type"),
            Self::Expression => tr!("parameters.search.placeholder_expression"),
            Self::Value => tr!("parameters.search.placeholder_value"),
            Self::Unit => tr!("parameters.search.placeholder_unit"),
            Self::Comment => tr!("parameters.search.placeholder_comment"),
            Self::Dependencies => tr!("parameters.search.placeholder_deps"),
            Self::UsedBy => tr!("parameters.search.placeholder_used_by"),
            Self::Unused => tr!("parameters.search.placeholder_unused"),
            Self::Errors => tr!("parameters.search.placeholder_errors"),
        }
    }
}

/// Collect `root` and every descendant user parameter group ID beneath `root` (order-independent).
pub(in crate::params_dialog) fn group_subtree_ids(groups: &[solidcraft_engine::doc::UserParameterGroup], root: u64) -> BTreeSet<u64> {
    let mut set = BTreeSet::from([root]);
    let mut added = true;
    while added {
        added = false;
        for g in groups {
            if g.parent.is_some_and(|p| set.contains(&p)) && set.insert(g.id) {
                added = true;
            }
        }
    }
    set
}

/// Removable structured filter chip combined with active tags, type filter, and live query text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(in crate::params_dialog) enum SearchFilter {
    /// Stable user parameter group ID filter (matches direct + descendant group memberships).
    GroupId(u64),
    /// Matches ungrouped user parameters (`user_group == None`).
    Ungrouped,
    /// Text-based group filter for model feature/sketch groups or typed group expressions.
    Group(String),
    Expression(String),
    Value(String),
    Unit(String),
    Comment(String),
    DependsOn(String),
    UsedBy(String),
}

impl SearchFilter {
    pub fn chip_text(&self, group_paths: &BTreeMap<u64, String>) -> String {
        match self {
            Self::GroupId(id) => {
                let path = group_paths.get(id).map_or("?", String::as_str);
                format!("{}: {path}", tr!("parameters.inspector.group"))
            }
            Self::Ungrouped => format!("{}: {}", tr!("parameters.inspector.group"), tr!("parameters.sheet.ungrouped")),
            Self::Group(v) => format!("{}: {v}", tr!("parameters.inspector.group")),
            Self::Expression(v) => format!("{}: {v}", tr!("parameters.search.mode_expr_short")),
            Self::Value(v) => format!("{}: {v}", solidcraft_ui_text::tr_label("Value")),
            Self::Unit(v) => format!("{}: {v}", solidcraft_ui_text::tr_label("Unit")),
            Self::Comment(v) => format!("{}: {v}", solidcraft_ui_text::tr_label("Comment")),
            Self::DependsOn(v) => format!("{}: {v}", tr!("parameters.search.mode_deps_short")),
            Self::UsedBy(v) => format!("{}: {v}", tr!("parameters.inspector.used_by")),
        }
    }

    pub fn handle_key(&self) -> String {
        match self {
            Self::GroupId(id) => format!("group_id:{id}"),
            Self::Ungrouped => "group:ungrouped".to_owned(),
            Self::Group(v) => format!("group:{}", v.to_lowercase()),
            Self::Expression(v) => format!("expr:{}", v.to_lowercase()),
            Self::Value(v) => format!("value:{}", v.to_lowercase()),
            Self::Unit(v) => format!("unit:{}", v.to_lowercase()),
            Self::Comment(v) => format!("comment:{}", v.to_lowercase()),
            Self::DependsOn(v) => format!("dep:{}", v.to_lowercase()),
            Self::UsedBy(v) => format!("used_by:{}", v.to_lowercase()),
        }
    }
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
    name: String,
    name_lower: String,
    leaf: String,
    expr_lower: String,
    value_lower: String,
    comment_lower: String,
    group_lower: String,
    group_path_lower: String,
    measures_lower: String,
    text_lower: String,
    unit_lower: String,
    unit_label_lower: String,
    tags_lower: Vec<String>,
    deps_lower: Vec<String>,
    readers_lower: Vec<String>,
    user_group: Option<u64>,
    is_user_source: bool,
    kind: RowKind,
    is_named: bool,
    is_text: bool,
    favorite: bool,
    unused: bool,
    has_error: bool,
}

impl RowHaystack {
    fn from_row(doc: Option<&solidcraft_engine::doc::Document>, r: &Row, group_paths: &BTreeMap<u64, String>) -> Self {
        let leaf = r.name.rsplit_once('.').map_or(r.name.as_str(), |(_, leaf)| leaf).to_owned();
        let group_path = r.user_group.and_then(|id| group_paths.get(&id).map(String::as_str)).unwrap_or("");
        let deps = match doc {
            Some(doc) => reads(doc, r, &r.expression),
            None => {
                if !is_text_param(r) {
                    expr::references(&r.expression)
                } else if r.built_text {
                    solidcraft_engine::doc::text_params::references(&r.expression)
                } else {
                    Vec::new()
                }
            }
        };
        Self {
            name: r.name.clone(),
            name_lower: r.name.to_lowercase(),
            leaf,
            expr_lower: r.expression.to_lowercase(),
            value_lower: show_value(r).to_lowercase(),
            comment_lower: r.comment.to_lowercase(),
            group_lower: r.group.to_lowercase(),
            group_path_lower: group_path.to_lowercase(),
            measures_lower: r.measures.to_lowercase(),
            text_lower: r.text.as_deref().unwrap_or("").to_lowercase(),
            unit_lower: r.unit.to_lowercase(),
            unit_label_lower: unit_label(&r.unit).to_lowercase(),
            tags_lower: r.tags.iter().map(|t| t.to_lowercase()).collect(),
            deps_lower: deps.into_iter().map(|d| d.to_lowercase()).collect(),
            readers_lower: r.readers.iter().map(|reader| reader.strip_prefix("Feature:").unwrap_or(reader).to_lowercase()).collect(),
            user_group: r.user_group,
            is_user_source: r.source == "user",
            kind: row_kind(r),
            is_named: redesign::named(r),
            is_text: is_text_param(r),
            favorite: r.favorite,
            unused: r.readers.is_empty(),
            has_error: r.error.is_some(),
        }
    }

    fn matches_name(&self, lower: &str) -> bool {
        self.name_lower.contains(lower)
            || solidcraft_engine::doc::name_words_match(&self.name, lower)
            || solidcraft_engine::doc::name_words_match(&self.leaf, lower)
    }

    fn matches_plain(&self, default_label_lower: &str, lower: &str) -> bool {
        self.matches_name(lower)
            || self.expr_lower.contains(lower)
            || self.comment_lower.contains(lower)
            || self.group_lower.contains(lower)
            || self.measures_lower.contains(lower)
            || (!self.text_lower.is_empty() && self.text_lower.contains(lower))
            || self.group_path_lower.contains(lower)
            || (!default_label_lower.is_empty() && default_label_lower.contains(lower))
            || self.tags_lower.iter().any(|tag| tag.contains(lower))
    }

    fn matches_group_live(&self, default_label_lower: &str, lower: &str) -> bool {
        lower.is_empty()
            || self.group_path_lower.contains(lower)
            || (!default_label_lower.is_empty() && default_label_lower.contains(lower))
            || self.group_lower.contains(lower)
    }

    /// Boundary-aware group path matcher for committed string group chips and `group:` tokens:
    /// matches exact full path, subtree prefix (`"lite."` or `"lite / "`), exact path segment,
    /// or model feature/sketch group (`self.group_lower`). Prevents `"lite"` from falsely matching
    /// unrelated folder `"Original (Legacy) / Lite PCB"`.
    fn matches_group_boundary(&self, default_label_lower: &str, lower: &str) -> bool {
        let lower = lower.trim().trim_end_matches('.');
        if lower.is_empty() {
            return true;
        }
        if !default_label_lower.is_empty() && default_label_lower == lower {
            return true;
        }
        if !self.group_path_lower.is_empty() {
            if self.group_path_lower == lower
                || self.group_path_lower.starts_with(&format!("{lower}."))
                || self.group_path_lower.starts_with(&format!("{lower} / "))
                || self.group_path_lower.split(" / ").flat_map(|part| part.split('.')).any(|seg| seg.trim() == lower)
            {
                return true;
            }
        }
        !self.group_lower.is_empty() && (self.group_lower == lower || self.group_lower.contains(lower))
    }

    fn matches_unit(&self, lower: &str) -> bool {
        lower.is_empty() || self.unit_lower.contains(lower) || self.unit_label_lower.contains(lower)
    }

    fn matches_unit_exact(&self, lower: &str) -> bool {
        let lower = lower.trim();
        lower.is_empty() || self.unit_lower == lower || self.unit_label_lower == lower || (lower == "none" && self.unit_lower.is_empty())
    }

    fn matches_tag(&self, lower: &str) -> bool {
        if lower.is_empty() { !self.tags_lower.is_empty() } else { self.tags_lower.iter().any(|tag| tag.contains(lower)) }
    }

    fn matches_type_text(&self, lower: &str) -> bool {
        if lower.is_empty() {
            return true;
        }
        if let Some(chip) = FilterChip::from_token(lower) {
            return self.matches_chip(chip);
        }
        let kind_name = match self.kind {
            RowKind::Error => "error",
            RowKind::Driven => "driven",
            RowKind::TextFormula => "text formula",
            RowKind::TextLiteral => "text",
            RowKind::Formula => "formula",
            RowKind::Literal => "literal value",
        };
        kind_name.contains(lower)
            || (self.unused && "unused".contains(lower))
            || (self.has_error && "errors".contains(lower))
            || (self.is_text && "text".contains(lower))
    }

    fn matches_filter(&self, filter: &SearchFilter, default_label_lower: &str, group_subtrees: &BTreeMap<u64, BTreeSet<u64>>) -> bool {
        match filter {
            SearchFilter::GroupId(gid) => {
                self.user_group.is_some_and(|ug| group_subtrees.get(gid).is_some_and(|set| set.contains(&ug)) || ug == *gid)
            }
            SearchFilter::Ungrouped => self.is_user_source && self.user_group.is_none(),
            SearchFilter::Group(v) => self.matches_group_boundary(default_label_lower, &v.to_lowercase()),
            SearchFilter::Expression(v) => {
                let lower = v.to_lowercase();
                self.expr_lower.contains(&lower) || (!self.text_lower.is_empty() && self.text_lower.contains(&lower))
            }
            SearchFilter::Value(v) => self.value_lower.contains(&v.to_lowercase()),
            SearchFilter::Unit(v) => self.matches_unit_exact(&v.to_lowercase()),
            SearchFilter::Comment(v) => self.comment_lower.contains(&v.to_lowercase()),
            SearchFilter::DependsOn(v) => {
                let lower = v.to_lowercase();
                self.deps_lower.iter().any(|dep| dep.contains(&lower))
            }
            SearchFilter::UsedBy(v) => {
                let lower = v.to_lowercase();
                self.readers_lower.iter().any(|reader| reader.contains(&lower))
            }
        }
    }

    fn matches_tokens(&self, tokens: &[QueryToken], mode: SearchMode, default_label_lower: &str) -> bool {
        if mode == SearchMode::Unused && !self.unused {
            return false;
        }
        if mode == SearchMode::Errors && !self.has_error {
            return false;
        }
        for token in tokens {
            let ok = match token {
                QueryToken::Plain(t) => match mode {
                    SearchMode::All | SearchMode::Unused | SearchMode::Errors => self.matches_plain(default_label_lower, t),
                    SearchMode::Name => self.matches_name(t),
                    SearchMode::Group => self.matches_group_live(default_label_lower, t),
                    SearchMode::Tags => self.matches_tag(t),
                    SearchMode::Type => self.matches_type_text(t),
                    SearchMode::Expression => self.expr_lower.contains(t) || (!self.text_lower.is_empty() && self.text_lower.contains(t)),
                    SearchMode::Value => self.value_lower.contains(t),
                    SearchMode::Unit => self.matches_unit(t),
                    SearchMode::Comment => self.comment_lower.contains(t),
                    SearchMode::Dependencies => self.deps_lower.iter().any(|dep| dep.contains(t)),
                    SearchMode::UsedBy => self.readers_lower.iter().any(|reader| reader.contains(t)),
                },
                QueryToken::Name(rest) => rest.is_empty() || self.matches_name(rest),
                QueryToken::Formula(rest) => {
                    matches!(self.kind, RowKind::Formula | RowKind::TextFormula) && (rest.is_empty() || self.matches_plain(default_label_lower, rest))
                }
                QueryToken::Literal(rest) => self.kind == RowKind::Literal && (rest.is_empty() || self.matches_plain(default_label_lower, rest)),
                QueryToken::Text(rest) => self.is_text && (rest.is_empty() || self.matches_plain(default_label_lower, rest)),
                QueryToken::Fav(rest) => self.favorite && (rest.is_empty() || self.matches_plain(default_label_lower, rest)),
                QueryToken::Unused(rest) => self.unused && (rest.is_empty() || self.matches_plain(default_label_lower, rest)),
                QueryToken::Err(rest) => self.has_error && (rest.is_empty() || self.matches_plain(default_label_lower, rest)),
                QueryToken::Group(rest) => self.matches_group_boundary(default_label_lower, rest),
                QueryToken::Unit(rest) => self.matches_unit(rest),
                QueryToken::Tag(rest) => self.matches_tag(rest),
                QueryToken::Type(rest) => self.matches_type_text(rest),
                QueryToken::Expr(rest) => rest.is_empty() || self.expr_lower.contains(rest),
                QueryToken::Value(rest) => rest.is_empty() || self.value_lower.contains(rest),
                QueryToken::Comment(rest) => rest.is_empty() || self.comment_lower.contains(rest),
                QueryToken::Dep(rest) => {
                    if rest.is_empty() {
                        !self.deps_lower.is_empty()
                    } else {
                        self.deps_lower.iter().any(|dep| dep.contains(rest))
                    }
                }
                QueryToken::UsedBy(rest) => {
                    if rest.is_empty() {
                        !self.readers_lower.is_empty()
                    } else {
                        self.readers_lower.iter().any(|reader| reader.contains(rest))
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
    Name(String),
    Formula(String),
    Literal(String),
    Text(String),
    Fav(String),
    Unused(String),
    Err(String),
    Group(String),
    Unit(String),
    Tag(String),
    Type(String),
    Expr(String),
    Value(String),
    Comment(String),
    Dep(String),
    UsedBy(String),
}

fn parse_query(raw: &str) -> Vec<QueryToken> {
    raw.split_whitespace()
        .map(|tok| {
            let lower = tok.to_lowercase();
            if let Some(rest) = lower.strip_prefix("n:").or_else(|| lower.strip_prefix("name:")) {
                QueryToken::Name(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("fx:").or_else(|| lower.strip_prefix("formula:")) {
                QueryToken::Formula(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("lit:") {
                QueryToken::Literal(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("val:").or_else(|| lower.strip_prefix("value:")) {
                QueryToken::Value(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("expr:").or_else(|| lower.strip_prefix("expression:")) {
                QueryToken::Expr(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("type:") {
                QueryToken::Type(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("text:") {
                QueryToken::Text(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("fav:") {
                QueryToken::Fav(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("unused:") {
                QueryToken::Unused(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("err:").or_else(|| lower.strip_prefix("error:")) {
                QueryToken::Err(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("g:").or_else(|| lower.strip_prefix("group:")) {
                QueryToken::Group(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("u:").or_else(|| lower.strip_prefix("unit:")) {
                QueryToken::Unit(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("t:").or_else(|| lower.strip_prefix("tag:")) {
                QueryToken::Tag(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("comment:").or_else(|| lower.strip_prefix("note:")) {
                QueryToken::Comment(rest.to_owned())
            } else if let Some(rest) = lower.strip_prefix("dep:").or_else(|| lower.strip_prefix("deps:")).or_else(|| lower.strip_prefix("reads:")) {
                QueryToken::Dep(rest.to_owned())
            } else if let Some(rest) =
                lower.strip_prefix("used_by:").or_else(|| lower.strip_prefix("usedby:")).or_else(|| lower.strip_prefix("used:"))
            {
                QueryToken::UsedBy(rest.to_owned())
            } else {
                QueryToken::Plain(lower)
            }
        })
        .collect()
}

fn collect_highlights(tokens: &[QueryToken], mode: SearchMode, extra: &[SearchFilter]) -> (Vec<String>, Vec<String>) {
    let mut name_terms = Vec::new();
    let mut expr_terms = Vec::new();
    for token in tokens {
        match token {
            QueryToken::Plain(t) if !t.is_empty() => match mode {
                SearchMode::All | SearchMode::Unused | SearchMode::Errors => {
                    name_terms.push(t.clone());
                    expr_terms.push(t.clone());
                }
                SearchMode::Name => name_terms.push(t.clone()),
                SearchMode::Expression => expr_terms.push(t.clone()),
                _ => {}
            },
            QueryToken::Name(t) if !t.is_empty() => name_terms.push(t.clone()),
            QueryToken::Expr(t) if !t.is_empty() => expr_terms.push(t.clone()),
            QueryToken::Formula(t)
            | QueryToken::Literal(t)
            | QueryToken::Text(t)
            | QueryToken::Fav(t)
            | QueryToken::Unused(t)
            | QueryToken::Err(t)
                if !t.is_empty() =>
            {
                name_terms.push(t.clone());
                expr_terms.push(t.clone());
            }
            _ => {}
        }
    }
    for f in extra {
        if let SearchFilter::Expression(t) = f {
            let l = t.trim().to_lowercase();
            if !l.is_empty() {
                expr_terms.push(l);
            }
        }
    }
    (name_terms, expr_terms)
}

/// Find non-overlapping byte ranges inside `text` matching any lowercase needle in `needles`,
/// preserving UTF-8 character boundaries even when Unicode case folding changes byte lengths.
pub(in crate::params_dialog) fn highlight_spans(text: &str, needles: &[String]) -> Vec<(usize, usize)> {
    if text.is_empty() || needles.is_empty() {
        return Vec::new();
    }
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    for needle in needles {
        if needle.is_empty() {
            continue;
        }
        let mut cursor = 0usize;
        while cursor < text.len() {
            let Some(tail) = text.get(cursor..) else { break };
            let mut found = None;
            for (rel_start, _) in tail.char_indices() {
                let abs_start = cursor + rel_start;
                let Some(slice) = text.get(abs_start..) else { break };
                let mut lowered = String::new();
                for (offset, ch) in slice.char_indices() {
                    lowered.extend(ch.to_lowercase());
                    if lowered == *needle {
                        found = Some((abs_start, abs_start + offset + ch.len_utf8()));
                        break;
                    }
                    if !needle.starts_with(&lowered) {
                        break;
                    }
                }
                if found.is_some() {
                    break;
                }
            }
            if let Some((start, end)) = found {
                ranges.push((start, end));
                cursor = end;
            } else {
                break;
            }
        }
    }
    if ranges.len() <= 1 {
        return ranges;
    }
    ranges.sort_unstable_by_key(|&(start, end)| (start, end));
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
    for (start, end) in ranges {
        if let Some(last) = merged.last_mut()
            && start <= last.1
        {
            last.1 = last.1.max(end);
        } else {
            merged.push((start, end));
        }
    }
    merged
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct FilterKey {
    base: (String, u64),
    query: String,
    mode: SearchMode,
    extra: Vec<SearchFilter>,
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
    /// Unique document units as `(label, param_count)` for `Unit` search autocomplete.
    doc_units: Vec<(String, usize)>,
    /// Unique parameter names for `Dependencies` autocomplete.
    doc_param_names: Vec<String>,
    /// Unique reader names (parameters & features) for `Used by` autocomplete.
    doc_readers: Vec<String>,
    /// Unique model feature/sketch group names for `Group` search on the `Dimensions` tab.
    doc_model_groups: Vec<(String, usize)>,
    filter_key: Option<FilterKey>,
    visible_indices: Vec<usize>,
    /// Lowercase highlight terms active for `Name` and `Expression` cells.
    name_highlights: Vec<String>,
    expr_highlights: Vec<String>,
    /// Tab counts `[favorites, groups, dimensions]` under active query + chip + tag filters.
    tab_counts: [usize; 3],
    /// Per-page chip counts `[page][chip_index]` under active query + tag filters (ignoring active chip).
    chip_counts: [[usize; 6]; 3],
    /// Telemetry counters for performance tests.
    pub base_rebuilds: u32,
    pub filter_rebuilds: u32,
}

impl DisplayIndex {
    #[allow(clippy::too_many_arguments)]
    pub fn ensure(
        &mut self,
        doc: Option<&solidcraft_engine::doc::Document>,
        key: &(String, u64),
        all: &[Row],
        group_paths: &BTreeMap<u64, String>,
        query: &str,
        mode: SearchMode,
        extra: &[SearchFilter],
        chip: FilterChip,
        tag_filters: &BTreeSet<String>,
        tag_match_all: bool,
    ) {
        let base_stale = self.base_key.as_ref() != Some(key) || self.haystacks.len() != all.len();
        if base_stale {
            self.haystacks = all.iter().map(|r| RowHaystack::from_row(doc, r, group_paths)).collect();
            let mut tag_counts: BTreeMap<String, (String, usize)> = BTreeMap::new();
            let mut unit_counts: BTreeMap<String, (String, usize)> = BTreeMap::new();
            let mut model_group_counts: BTreeMap<String, (String, usize)> = BTreeMap::new();
            let mut readers_set: BTreeSet<String> = BTreeSet::new();
            let mut names = Vec::with_capacity(all.len());
            for row in all {
                if row.unnamed.is_none() {
                    names.push(row.name.clone());
                }
                if !redesign::named(row) && !row.group.is_empty() {
                    model_group_counts.entry(row.group.to_lowercase()).and_modify(|(_, c)| *c += 1).or_insert_with(|| (row.group.clone(), 1));
                }
                let ulabel = unit_label(&row.unit);
                unit_counts.entry(ulabel.to_lowercase()).and_modify(|(_, c)| *c += 1).or_insert_with(|| (ulabel.to_owned(), 1));
                for tag in &row.tags {
                    let lower = tag.to_lowercase();
                    tag_counts.entry(lower).and_modify(|(_, c)| *c += 1).or_insert_with(|| (tag.clone(), 1));
                }
                for reader in &row.readers {
                    readers_set.insert(reader.strip_prefix("Feature:").unwrap_or(reader).to_owned());
                }
            }
            let mut doc_tags: Vec<(String, usize)> = tag_counts.into_values().collect();
            doc_tags.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.to_lowercase().cmp(&b.0.to_lowercase())).then_with(|| a.0.cmp(&b.0)));
            let mut doc_units: Vec<(String, usize)> = unit_counts.into_values().collect();
            doc_units.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let mut doc_model_groups: Vec<(String, usize)> = model_group_counts.into_values().collect();
            doc_model_groups.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()).then_with(|| a.0.cmp(&b.0)));
            self.doc_tags = doc_tags;
            self.doc_units = doc_units;
            self.doc_param_names = names;
            self.doc_readers = readers_set.into_iter().collect();
            self.doc_model_groups = doc_model_groups;
            self.base_key = Some(key.clone());
            self.filter_key = None;
            self.base_rebuilds = self.base_rebuilds.saturating_add(1);
        }

        let fk = FilterKey {
            base: key.clone(),
            query: query.trim().to_owned(),
            mode,
            extra: extra.to_vec(),
            chip,
            tag_filters: tag_filters.clone(),
            tag_match_all,
        };
        if self.filter_key.as_ref() == Some(&fk) {
            return;
        }

        let tokens = parse_query(&fk.query);
        let (name_hl, expr_hl) = collect_highlights(&tokens, fk.mode, &fk.extra);
        self.name_highlights = name_hl;
        self.expr_highlights = expr_hl;

        let ungrouped_lower = tr!("parameters.sheet.ungrouped").to_lowercase();
        let user_groups = doc.map(|d| d.user_parameter_groups.groups()).unwrap_or(&[]);
        let mut group_subtrees: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
        for f in &fk.extra {
            if let SearchFilter::GroupId(gid) = f {
                group_subtrees.entry(*gid).or_insert_with(|| group_subtree_ids(user_groups, *gid));
            }
        }
        self.visible_indices.clear();
        self.tab_counts = [0; 3];
        self.chip_counts = [[0; 6]; 3];
        let chips = [FilterChip::All, FilterChip::Formulas, FilterChip::Literals, FilterChip::Text, FilterChip::Unused, FilterChip::Errors];
        for (idx, (row, hay)) in all.iter().zip(&self.haystacks).enumerate() {
            let default_label = if row.source == "user" && row.user_group.is_none() { ungrouped_lower.as_str() } else { "" };
            if !hay.matches_tokens(&tokens, fk.mode, default_label)
                || !fk.extra.iter().all(|f| hay.matches_filter(f, default_label, &group_subtrees))
                || !hay.matches_tag_filters(&fk.tag_filters, fk.tag_match_all)
            {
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

    pub fn doc_units(&self) -> &[(String, usize)] {
        &self.doc_units
    }

    pub fn doc_param_names(&self) -> &[String] {
        &self.doc_param_names
    }

    pub fn doc_readers(&self) -> &[String] {
        &self.doc_readers
    }

    pub fn doc_model_groups(&self) -> &[(String, usize)] {
        &self.doc_model_groups
    }

    pub fn name_highlights(&self) -> &[String] {
        &self.name_highlights
    }

    pub fn expr_highlights(&self) -> &[String] {
        &self.expr_highlights
    }

    /// Resolve a lowercase canonical tag key to its display casing in the document.
    pub fn display_tag<'a>(&'a self, lower_key: &'a str) -> &'a str {
        self.doc_tags.iter().find(|(name, _)| name.to_lowercase() == lower_key).map_or(lower_key, |(name, _)| name.as_str())
    }
}

/// Classify a parameter row so formulas, direct literals, text, driven dimensions, and errors
/// are visually distinguishable where appropriate (#11978).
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

#[cfg(test)]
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

/// Subtle expression badge shown inline beside formula/error expressions (no persistent `#` clutter).
pub(in crate::params_dialog) fn expression_badge(r: &Row) -> Option<(&'static str, bool)> {
    match row_kind(r) {
        RowKind::Error => Some(("!", true)),
        RowKind::Formula => Some(("fx", false)),
        RowKind::TextFormula => Some(("fxT", false)),
        RowKind::Literal | RowKind::TextLiteral | RowKind::Driven => None,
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

/// Direct per-row matcher used by unit tests, navigation, and Shift-selection snapshot.
pub(in crate::params_dialog) fn matches_row(d: &ParamsDialog, r: &Row) -> bool {
    let hay = RowHaystack::from_row(None, r, &d.group_paths);
    let tokens = parse_query(d.filter.trim());
    let ungrouped_lower = tr!("parameters.sheet.ungrouped").to_lowercase();
    let default_label = if r.source == "user" && r.user_group.is_none() { ungrouped_lower.as_str() } else { "" };
    let mut group_subtrees: BTreeMap<u64, BTreeSet<u64>> = BTreeMap::new();
    for f in &d.workbench.search_filters {
        if let SearchFilter::GroupId(gid) = f {
            group_subtrees.entry(*gid).or_insert_with(|| group_subtree_ids(&d.user_groups, *gid));
        }
    }
    hay.matches_tokens(&tokens, d.workbench.search_mode, default_label)
        && d.workbench.search_filters.iter().all(|f| hay.matches_filter(f, default_label, &group_subtrees))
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
