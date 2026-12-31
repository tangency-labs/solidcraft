//! Personal Sheet Metal Rules: rules kept in the user's profile and offered by the Sheet Metal
//! Rules manager of every design (#9346). Picking one only fills the open manager; the manager's
//! OK adds it to the design, or updates the design's rule of that name, as for any rule. The
//! design keeps its own copy, so it builds the same where the profile has no such rule.

use serde::{Deserialize, Serialize, de};
use solidcraft_engine::doc::sheet::{AngleDisplay, BendReliefShape, ReliefShape, SheetRule, UnfoldMethod};
use solidcraft_engine::doc::{DocError, Document, expr};
use std::collections::BTreeMap;

use crate::dialogs::{Dialog, Kind};
use crate::dialogs_sheet::{ANGLE_DISPLAYS, BEND_RELIEF_SHAPES, RELIEF_SHAPES, RULE_FIELDS, Sm, UNFOLD_METHODS, design_rules, unfold_index};
use crate::ui_kit::{self, Text};
use solidcraft_ui_text::tr_by_id;

const MAX_RULES: usize = 64;
/// The longest rule name `sheet.manage_rules` takes.
const MAX_NAME: usize = 128;
const MAX_EXPRESSION: usize = 512;

const INVALID_NAME: &str = "sheet.personal_rules.invalid_name";
const INVALID_VALUES: &str = "sheet.personal_rules.invalid_values";
const NUMBER_WITHOUT_UNIT: &str = "sheet.personal_rules.number_without_unit";

/// A personal rule: a rule's name and values. Every length carries its unit, so the rule gives
/// the same sheet in a millimetre or an inch design; `Thickness` and other expressions are kept
/// as written.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Rule {
    name: String,
    thickness: String,
    k_factor: String,
    bend_radius: String,
    relief_width: String,
    relief_depth: String,
    corner_relief: String,
    corner_relief_shape: String,
    /// Rules saved before bend relief shapes existed read as rectangular, the shape they cut;
    /// a rectangular one is saved as they were, without the field.
    #[serde(default = "rectangular", skip_serializing_if = "is_rectangular")]
    bend_relief_shape: String,
    hem_gap: String,
    gap: String,
    angle_display: String,
    /// The material the rule is for (#18304); empty when none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    material: String,
    /// Where the rule's K-factor comes from (`k_factor`, `deduction` or `allowance`). Rules saved
    /// before it existed unfold from their K-factor, and a K-factor rule is saved without it, so
    /// an older version still recalls it.
    #[serde(default = "k_factor_unfold", skip_serializing_if = "is_k_factor_unfold")]
    unfold_method: String,
    /// The 90° bend deduction or allowance, with its unit; empty for a K-factor rule.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    unfold_value: String,
    /// Values a newer version saved. They survive renaming and are never dropped silently: a rule
    /// that has them can't be recalled or overwritten here.
    #[serde(flatten)]
    unknown: BTreeMap<String, serde_json::Value>,
}

fn k_factor_unfold() -> String {
    UnfoldMethod::KFactor.name().into()
}

fn is_k_factor_unfold(method: &str) -> bool {
    UnfoldMethod::parse(method) == Some(UnfoldMethod::KFactor)
}

fn rectangular() -> String {
    BendReliefShape::Rectangular.name().into()
}

fn is_rectangular(shape: &str) -> bool {
    BendReliefShape::parse(shape) == Some(BendReliefShape::Rectangular)
}

fn valid_text(text: &str, max: usize) -> bool {
    text.len() <= max && !text.chars().any(char::is_control)
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name == name.trim() && valid_text(name, MAX_NAME)
}

/// The manager's text for a value, by its parameter name (`dialogs_sheet::RULE_FIELDS`).
fn field<'a>(values: &'a [String], key: &str) -> &'a str {
    RULE_FIELDS.iter().position(|(k, _)| *k == key).and_then(|i| values.get(i)).map_or("", |v| v.trim())
}

/// A length as the rule keeps it, its numbers without a unit read in `unit`, as the manager's OK
/// would: a bare number takes the unit, an expression without a unit is read in it, and a number
/// added to a length gets it (`Thickness + 0.02 in`). Anything else is kept as written.
fn portable_length(text: &str, unit: &str, lookup: &dyn Fn(&str) -> Result<expr::Value, DocError>) -> Result<String, &'static str> {
    let text = text.trim();
    // A definition (`T = 2`) would name a parameter of this design only.
    if text.is_empty() || !valid_text(text, MAX_EXPRESSION) || expr::definition(text).is_some() {
        return Err(INVALID_VALUES);
    }
    if expr::is_bare_number(text) {
        return Ok(format!("{text} {unit}"));
    }
    let value = expr::eval_with(text, lookup).map_err(|_| INVALID_VALUES)?;
    let units_given = expr::eval_with_units_given(text, lookup).is_some();
    if value.unitless() {
        // (`(Thickness + 0.02) / Thickness`: the unit after it says nothing of the 0.02)
        return if units_given { Ok(format!("({text}) * 1 {unit}")) } else { Err(NUMBER_WITHOUT_UNIT) };
    }
    if !units_given {
        let scale = expr::unit_info(unit).map_or(1.0, |(_, scale)| scale);
        return expr::with_unit_on_added_numbers(text, unit, scale, lookup).ok_or(NUMBER_WITHOUT_UNIT);
    }
    Ok(text.into())
}

impl Rule {
    /// A value by its parameter name, as `dialogs_sheet::RULE_FIELDS` names them.
    fn value(&self, key: &str) -> Option<&String> {
        Some(match key {
            "thickness" => &self.thickness,
            "k_factor" => &self.k_factor,
            "bend_radius" => &self.bend_radius,
            "relief_width" => &self.relief_width,
            "relief_depth" => &self.relief_depth,
            "corner_relief" => &self.corner_relief,
            "hem_gap" => &self.hem_gap,
            "gap" => &self.gap,
            "unfold_value" => &self.unfold_value,
            _ => return None,
        })
    }

    fn expressions(&self) -> [&String; 8] {
        [&self.thickness, &self.k_factor, &self.bend_radius, &self.relief_width, &self.relief_depth, &self.corner_relief, &self.hem_gap, &self.gap]
    }

    fn sheet_rule(&self) -> SheetRule {
        SheetRule {
            name: self.name.clone(),
            thickness: self.thickness.clone(),
            k_factor: self.k_factor.clone(),
            bend_radius: self.bend_radius.clone(),
            relief_width: self.relief_width.clone(),
            relief_depth: self.relief_depth.clone(),
            corner_relief: self.corner_relief.clone(),
            corner_relief_shape: self.corner_relief_shape.clone(),
            bend_relief_shape: self.bend_relief_shape.clone(),
            hem_gap: self.hem_gap.clone(),
            gap: self.gap.clone(),
            angle_display: self.angle_display.clone(),
            material: self.material.clone(),
            unfold_method: self.unfold_method.clone(),
            unfold_value: self.unfold_value.clone(),
            // A personal rule's lengths carry their unit (`portable_length`); the manager's OK
            // gives the design's rule the design's unit.
            units: String::new(),
        }
    }

    /// A design's or a pack's rule as a personal rule, checked as a stored row is.
    fn from_sheet_rule(rule: &SheetRule) -> Result<Self, &'static str> {
        let row = Self {
            name: rule.name.trim().into(),
            thickness: rule.thickness.clone(),
            k_factor: rule.k_factor.clone(),
            bend_radius: rule.bend_radius.clone(),
            relief_width: rule.relief_width.clone(),
            relief_depth: rule.relief_depth.clone(),
            corner_relief: rule.corner_relief.clone(),
            corner_relief_shape: rule.corner_relief_shape.clone(),
            bend_relief_shape: rule.bend_relief_shape.clone(),
            hem_gap: rule.hem_gap.clone(),
            gap: rule.gap.clone(),
            angle_display: rule.angle_display.clone(),
            material: rule.material.clone(),
            unfold_method: rule.unfold_method.clone(),
            unfold_value: rule.unfold_value.clone(),
            unknown: BTreeMap::new(),
        };
        row.validate()?;
        Ok(row)
    }

    /// The shape of a stored row. Values are evaluated only in a design (capture and the manager's
    /// OK), never when the preferences load.
    fn validate(&self) -> Result<(), &'static str> {
        if !valid_name(&self.name) {
            return Err(INVALID_NAME);
        }
        if self.material.chars().count() > MAX_NAME || self.material.chars().any(char::is_control) {
            return Err(INVALID_VALUES);
        }
        if self.expressions().into_iter().any(|text| text.trim().is_empty() || !valid_text(text, MAX_EXPRESSION))
            || ReliefShape::parse(&self.corner_relief_shape).is_none()
            || BendReliefShape::parse(&self.bend_relief_shape).is_none()
            || AngleDisplay::parse(&self.angle_display).is_none()
            || UnfoldMethod::parse(&self.unfold_method).is_none()
            || !valid_text(&self.unfold_value, MAX_EXPRESSION)
            || self.unknown.len() > 8
            || self.unknown.iter().any(|(key, value)| {
                key.is_empty()
                    || !valid_text(key, 64)
                    || match value {
                        serde_json::Value::String(text) => !valid_text(text, MAX_EXPRESSION),
                        serde_json::Value::Bool(_) | serde_json::Value::Number(_) | serde_json::Value::Null => false,
                        _ => true,
                    }
            })
        {
            return Err(INVALID_VALUES);
        }
        Ok(())
    }

    /// The rule the manager shows, under `name`. The design must accept it as the manager's OK
    /// would: a positive thickness and a K factor from 0 to 1.
    fn capture(sm: &Sm, name: &str, doc: &Document) -> Result<Self, &'static str> {
        let Sm::Rules { pick, values, relief, bend_relief, angles, unfold, material, .. } = sm else {
            return Err(INVALID_VALUES);
        };
        let unfold_method = UNFOLD_METHODS.get(*unfold).copied().unwrap_or("k_factor");
        let (vals, _) = doc.param_values();
        // What a person types is in the design's unit. An expression the design's rule has already
        // is in the rule's own, which stays when the design's unit changes.
        let shown = design_rules(doc).into_iter().nth(*pick);
        let unit = |key: &str| {
            let text = field(values, key);
            let rule =
                shown.as_ref().filter(|rule| !expr::is_bare_number(text) && rule.fields().iter().any(|(k, e, _)| *k == key && e.trim() == text));
            expr::length_unit_or_mm(rule.map_or(&doc.units, |rule| &rule.units))
        };
        let lookup = |n: &str| vals.get(n).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{n}`")));
        let thickness = portable_length(field(values, "thickness"), unit("thickness"), &lookup)?;
        let t = expr::eval_with(&thickness, &lookup).and_then(|v| v.to_kind(expr::Kind::Length)).map_err(|_| INVALID_VALUES)?;
        // The other values may use the rule's own thickness, as `rule_values` reads them.
        let with_t = |n: &str| if n == "Thickness" && !vals.contains_key("Thickness") { Ok(expr::Value::length(t)) } else { lookup(n) };
        let length = |key: &str| portable_length(field(values, key), unit(key), &with_t);
        let k_factor = field(values, "k_factor");
        if k_factor.is_empty() || !valid_text(k_factor, MAX_EXPRESSION) || expr::definition(k_factor).is_some() {
            return Err(INVALID_VALUES);
        }
        let rule = Self {
            name: name.trim().into(),
            thickness,
            k_factor: k_factor.into(),
            bend_radius: length("bend_radius")?,
            relief_width: length("relief_width")?,
            relief_depth: length("relief_depth")?,
            corner_relief: length("corner_relief")?,
            corner_relief_shape: RELIEF_SHAPES.get(*relief).copied().unwrap_or("notch").into(),
            bend_relief_shape: BEND_RELIEF_SHAPES.get(*bend_relief).copied().unwrap_or("rectangular").into(),
            hem_gap: length("hem_gap")?,
            gap: length("gap")?,
            angle_display: ANGLE_DISPLAYS.get(*angles).copied().unwrap_or("bend").into(),
            material: material.trim().into(),
            unfold_method: unfold_method.into(),
            // Only a deduction or allowance rule keeps its 90° value, with its unit.
            unfold_value: if is_k_factor_unfold(unfold_method) { String::new() } else { length("unfold_value")? },
            unknown: BTreeMap::new(),
        };
        rule.validate()?;
        doc.rule_values(&vals, &rule.sheet_rule()).map_err(|_| INVALID_VALUES)?;
        Ok(rule)
    }

    fn same_values(&self, other: &Self) -> bool {
        let values = |rule: &Self| {
            let mut rule = rule.clone();
            rule.name.clear();
            rule.unknown.clear();
            rule
        };
        values(self) == values(other)
    }

    /// Fill the manager with this rule: the design's rule of the same name when it has one, else
    /// a new rule by this name. Nothing changes in the design until the manager's OK.
    fn recall(&self, sm: &mut Sm, doc: &Document) -> Result<(), &'static str> {
        self.validate()?;
        if !self.unknown.is_empty() {
            return Err("sheet.personal_rules.unsupported");
        }
        let Sm::Rules { pick, name, values, relief, bend_relief, angles, unfold, active, loaded, material } = sm else {
            return Err(INVALID_VALUES);
        };
        let rules = design_rules(doc);
        *pick = rules.iter().position(|r| r.name == self.name).unwrap_or(rules.len());
        name.clone_from(&self.name);
        *values = RULE_FIELDS.iter().map(|(key, _)| self.value(key).cloned().unwrap_or_default()).collect();
        *relief = RELIEF_SHAPES.iter().position(|s| s.eq_ignore_ascii_case(self.corner_relief_shape.trim())).unwrap_or(0);
        *bend_relief = BEND_RELIEF_SHAPES.iter().position(|b| b.eq_ignore_ascii_case(self.bend_relief_shape.trim())).unwrap_or(0);
        *angles = ANGLE_DISPLAYS.iter().position(|d| d.eq_ignore_ascii_case(self.angle_display.trim())).unwrap_or(0);
        material.clone_from(&self.material);
        *unfold = unfold_index(&self.unfold_method);
        *active = doc.sheet_rule(None).name == self.name || *pick >= rules.len();
        // The manager loads a rule's values only when its Rule box changes: these are now its own.
        *loaded = Some(*pick);
        Ok(())
    }
}

/// Stored as one preference array. A malformed row cannot discard unrelated preferences or valid
/// rows. The rows and every user-controlled string are bounded.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Library(Vec<Rule>);

impl<'de> Deserialize<'de> for Library {
    fn deserialize<D: de::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct LibraryVisitor;
        impl<'de> de::Visitor<'de> for LibraryVisitor {
            type Value = Library;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an array of personal sheet metal rules")
            }
            fn visit_seq<A: de::SeqAccess<'de>>(self, mut seq: A) -> Result<Library, A::Error> {
                let mut library = Library::default();
                for _ in 0..MAX_RULES {
                    let Some(row) = seq.next_element::<serde_json::Value>()? else { return Ok(library) };
                    if let Ok(rule) = serde_json::from_value::<Rule>(row)
                        && rule.validate().is_ok()
                        && library.find(&rule.name).is_none()
                    {
                        library.0.push(rule);
                    }
                }
                while seq.next_element::<de::IgnoredAny>()?.is_some() {}
                Ok(library)
            }
        }
        deserializer.deserialize_seq(LibraryVisitor)
    }
}

impl Library {
    /// Names are unique ignoring case.
    fn find(&self, name: &str) -> Option<usize> {
        if name.is_empty() {
            return None;
        }
        self.0.iter().position(|item| item.name == name).or_else(|| {
            let folded = name.to_lowercase();
            self.0.iter().position(|item| item.name.to_lowercase() == folded)
        })
    }

    fn save(&mut self, sm: &Sm, name: &str, doc: &Document) -> Result<(), &'static str> {
        if self.find(name.trim()).is_some() {
            return Err("sheet.personal_rules.name_exists");
        }
        if self.0.len() >= MAX_RULES {
            return Err("sheet.personal_rules.full");
        }
        self.0.push(Rule::capture(sm, name, doc)?);
        Ok(())
    }

    fn modified(&self, selected: &str, sm: &Sm, doc: &Document) -> bool {
        self.find(selected).and_then(|index| self.0.get(index)).is_some_and(|saved| match Rule::capture(sm, &saved.name, doc) {
            Ok(current) => !current.same_values(saved),
            Err(_) => true,
        })
    }

    fn overwrite(&mut self, selected: &str, sm: &Sm, doc: &Document) -> Result<(), &'static str> {
        let index = self.find(selected).ok_or("sheet.personal_rules.missing")?;
        let saved = self.0.get(index).ok_or("sheet.personal_rules.missing")?;
        if !saved.unknown.is_empty() {
            return Err("sheet.personal_rules.unsupported");
        }
        let candidate = Rule::capture(sm, &saved.name, doc)?;
        // Capture and its checks finish before the saved rule is replaced.
        *self.0.get_mut(index).ok_or("sheet.personal_rules.missing")? = candidate;
        Ok(())
    }

    /// Add a pack's rules (#18304). A rule whose name the library has already is left out, so
    /// imports never change a personal rule; so is every rule past the library's 64. Returns how
    /// many were added and the names left out.
    pub(crate) fn import(&mut self, rules: &[SheetRule]) -> (usize, Vec<String>) {
        let mut added = 0;
        let mut left_out = Vec::new();
        for rule in rules {
            match Rule::from_sheet_rule(rule) {
                Ok(row) if self.find(&row.name).is_none() && self.0.len() < MAX_RULES => {
                    self.0.push(row);
                    added += 1;
                }
                _ => left_out.push(rule.name.clone()),
            }
        }
        (added, left_out)
    }

    /// The rules as a design keeps them, for a pack (#18304), and the names of the rules left out:
    /// those with values a newer version saved, which this version can't write.
    pub(crate) fn sheet_rules(&self) -> (Vec<SheetRule>, Vec<String>) {
        let (known, newer): (Vec<&Rule>, Vec<&Rule>) = self.0.iter().partition(|rule| rule.unknown.is_empty());
        (known.into_iter().map(Rule::sheet_rule).collect(), newer.into_iter().map(|rule| rule.name.clone()).collect())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn rename_matching(&mut self, old: &str, new: &str, expected: Option<&serde_json::Value>) -> Result<(), &'static str> {
        let new = new.trim();
        if !valid_name(new) {
            return Err(INVALID_NAME);
        }
        let index = self.find(old).ok_or("sheet.personal_rules.missing")?;
        if let Some(expected) = expected
            && !self.0.get(index).is_some_and(|item| crate::tool_form::presets::same_record(item, expected))
        {
            return Err("sheet.personal_rules.missing");
        }
        if self.find(new).is_some_and(|other| other != index) {
            return Err("sheet.personal_rules.name_exists");
        }
        let rule = self.0.get_mut(index).ok_or("sheet.personal_rules.missing")?;
        rule.name = new.into();
        Ok(())
    }

    #[cfg(test)]
    fn rename(&mut self, old: &str, new: &str) -> Result<(), &'static str> {
        self.rename_matching(old, new, None)
    }
}

/// The name of the rule the manager shows: the design's rule picked, or the new rule's name.
fn shown_name(sm: &Sm, doc: &Document) -> String {
    let Sm::Rules { pick, name, .. } = sm else { return String::new() };
    design_rules(doc).get(*pick).map_or_else(|| name.trim().to_string(), |rule| rule.name.clone())
}

use crate::tool_form::presets::{NamePrompt, PersonalState};

/// One section above the Sheet Metal Rules manager's fields. Only the library is kept in the
/// preferences; the selection, errors and the naming prompt belong to this dialog.
pub(crate) fn rows(host: &mut impl crate::dialogs::tool_body::ToolBody, d: &mut Dialog, library: &mut Library, doc: &Document) {
    let Kind::Sheet(sm @ Sm::Rules { .. }) = &mut d.kind else { return };
    if !host.expanded("personal_sheet_rules", "sheet.personal_rules.title", false) {
        return;
    }
    let state = d.personal_presets.get_or_insert_with(Default::default);
    let intent = crate::tool_form::presets::personal(
        host,
        crate::tool_form::presets::Personal {
            prefix: "sheet.personal_rules",
            label: "rule",
            count: library.0.len(),
            name: &|index| library.0.get(index).map(|item| item.name.as_str()),
            active: library.find(&state.selected),
            selected: &state.selected,
            modified: library.modified(&state.selected, sm, doc),
            confirming: state.confirming_delete.is_some(),
            error: state.error.filter(|_| state.prompt.is_none()),
        },
    );
    if let Some(selected) = intent.select
        && selected != state.selected
    {
        state.selected = selected;
        state.error = library.find(&state.selected).and_then(|index| library.0.get(index)).and_then(|item| item.recall(sm, doc).err());
        state.prompt = None;
        state.confirming_delete = None;
    }
    if intent.overwrite {
        state.error = library.overwrite(&state.selected, sm, doc).err();
        state.confirming_delete = None;
    }
    if intent.save || intent.rename {
        let target = intent
            .rename
            .then(|| library.find(&state.selected).and_then(|i| library.0.get(i)).and_then(|item| serde_json::to_value(item).ok()))
            .flatten();
        state.prompt =
            Some(NamePrompt { name: if intent.rename { state.selected.clone() } else { shown_name(sm, doc) }, renaming: intent.rename, target });
        state.error = None;
        state.confirming_delete = None;
    }
    if intent.delete {
        state.confirming_delete = library.find(&state.selected).and_then(|i| library.0.get(i)).and_then(|item| serde_json::to_value(item).ok());
        state.error = None;
    }
    if intent.confirm {
        let matched = state.confirming_delete.as_ref().and_then(|expected| {
            let index = library.find(&state.selected)?;
            let item = library.0.get(index)?;
            crate::tool_form::presets::same_record(item, expected).then_some(index)
        });
        if let Some(index) = matched {
            library.0.remove(index);
            **state = PersonalState::default();
        } else {
            state.confirming_delete = None;
            state.error = Some("sheet.personal_rules.missing");
        }
    } else if intent.cancel {
        state.confirming_delete = None;
    }
}

/// Global shortcuts run before dialogs. A pending name prompt owns their keyboard even when
/// Escape has already left its text field. Stale state cannot block other tools.
pub(crate) fn name_prompt_open(dialog: Option<&Dialog>) -> bool {
    dialog
        .is_some_and(|d| matches!(&d.kind, Kind::Sheet(Sm::Rules { .. })) && d.personal_presets.as_ref().is_some_and(|state| state.prompt.is_some()))
}

/// Drawn after the manager's card, so the prompt owns input and its footer handles. `true` also
/// covers the prompt's frame: its Enter and Cancel never reach the manager.
pub(crate) fn name_prompt(ctx: &egui::Context, d: &mut Dialog, library: &mut Library, doc: &Document) -> bool {
    let Kind::Sheet(sm @ Sm::Rules { .. }) = &mut d.kind else { return false };
    let Some(mut prompt) = d.personal_presets.as_mut().and_then(|state| state.prompt.take()) else { return false };
    let state = d.personal_presets.get_or_insert_with(Default::default);
    let title = tr_by_id(if prompt.renaming { "sheet.personal_rules.rename" } else { "sheet.personal_rules.save" });
    let (closed, action) = ui_kit::Confirm::new(egui::Id::unique("personal_sheet_rule_name"), "save", title)
        .actions(if prompt.renaming { tr!("sheet.personal_rules.rename") } else { solidcraft_ui_text::tr_label("Save") }, "Cancel", None)
        .show(ctx, true, |ui| {
            ui_kit::row(ui, "sheet.personal_rules.name", |ui| {
                ui_kit::focused_text_field(ui, &mut prompt.name, tr!("sheet.personal_rules.name_hint"))
            });
            // Keep an over-long name for a clear error, but bound what the prompt holds.
            if prompt.name.len() > MAX_EXPRESSION {
                let end = prompt.name.char_indices().map(|(index, _)| index).take_while(|index| *index <= MAX_EXPRESSION).last().unwrap_or(0);
                prompt.name.truncate(end);
            }
            if let Some(error) = state.error {
                ui_kit::text(ui, tr_by_id(error), Text::Report("personal_sheet_rules_name_error", true));
            }
        });
    ctx.input_mut(|input| {
        input.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
        input.consume_key(egui::Modifiers::NONE, egui::Key::Escape);
    });
    if closed || action == ui_kit::Action::Cancel {
        state.error = None;
    } else if action == ui_kit::Action::Ok {
        state.error = if prompt.renaming {
            library.rename_matching(&state.selected, &prompt.name, prompt.target.as_ref()).err()
        } else {
            library.save(sm, &prompt.name, doc).err()
        };
        if state.error.is_none() {
            state.selected = prompt.name.trim().into();
        } else {
            state.prompt = Some(prompt);
        }
    } else {
        state.prompt = Some(prompt);
    }

    true
}

#[cfg(test)]
#[path = "personal_sheet_rules_tests.rs"]
mod tests;
