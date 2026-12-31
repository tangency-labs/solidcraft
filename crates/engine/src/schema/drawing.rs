//! Contracts and result types for the commands in `cmd/drawing.rs` (#3875): making a drawing,
//! its own settings, and the templates a drawing starts from.

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use solidcraft_doc::display_units::AlternateUnit;
use solidcraft_doc::drawing::dimension::SecondUnit;
use solidcraft_doc::drawing::gdt::StandardSource;
use solidcraft_doc::drawing::{Units, Updates};
use solidcraft_geom::cell::Projection;
use solidcraft_geom::date::DateFormat;
use solidcraft_geom::revision::Numbering;

use super::check::whole;
use super::drawing_view::{LineGroupParam, SheetParam, TangentEdgesParam};
use super::types::present;

/// Make a drawing of the design from a template, with ids of its own, and open it.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DrawingCreateParams {
    /// The drawing's name (the design's when not given).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub name: Option<String>,
    /// A built-in's name (`drawing.template.list`) or a .scdwgt template file (`drawing.template.save`;
    /// a .scdwg drawing file or a .json template file is read too): the design's kind's built-in when
    /// not given.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub template: Option<String>,
    /// The first sheet's name, overriding the template's name when supplied.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub first_sheet_name: Option<String>,
    /// The first sheet's paper size, orientation and DPI when supplied.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "SheetParam")]
    pub first_sheet_paper: Option<SheetParam>,
    /// Starts the first sheet without a title block when true.
    #[serde(default)]
    pub omit_first_sheet_title_block: bool,
    /// Place front, top, right and isometric views on the first sheet at a fitted scale.
    #[serde(default)]
    pub standard_views: bool,
    /// Its content language, a BCP 47 tag (the template's when not given).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub language: Option<String>,
    #[serde(default, deserialize_with = "units", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "units_schema")]
    pub units: Option<Units>,
    #[serde(default, deserialize_with = "projection", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "projection_schema")]
    pub projection: Option<Projection>,
    /// The ISO 128 line group its lines are drawn in (the template's when not given).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "LineGroupParam")]
    pub line_group: Option<LineGroupParam>,
    /// Line weights by layer (`visible`, `hidden`, `tangent`, `centre`, `dimension`,
    /// `section_line`, `hatching`, `section_outline`, `sketch`): each a width in millimetres from 0.05 to 2.11, or text
    /// with `mm`, `in` or `"`; `null` for a layer follows the line group.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Value")]
    pub line_weights: Option<Value>,
    /// Whether its views draw tangent edges unless a view chooses: hide or show (the template's when
    /// not given; hide for the built-ins).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "TangentEdgesParam")]
    pub tangent_edges: Option<TangentEdgesParam>,
    /// The font family its text is set in, by name, never a file ("": the built-in font).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub font: Option<String>,
    /// The height its dimension texts are set at, in millimetres (the template's when not given).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub text_height: Option<f64>,
    /// The standard its dimensions and GD&T start in: iso, asme or follow_model. Default: follow_model
    /// without a `template`; with one, the template's.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "NewStandardParam")]
    pub standard: Option<NewStandardParam>,
    /// Another design file to draw instead of this design, which may then be empty: a design
    /// file's path, at most 4096 bytes. A template with a parts list requires the current design.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub source: Option<String>,
    /// What to return: `full`, as `drawing.inspect`, or `short`, the drawing's id and name and
    /// each sheet's id, name and view count. Default: full.
    #[serde(default)]
    pub reply: DrawingReplyKind,
}

/// Open one of the design's drawings.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DrawingOpenParams {
    /// Its id (`drawing.list`), or a name only one drawing has.
    pub drawing: String,
    /// What to return: `full`, as `drawing.inspect`, or `short`, the drawing's id and name and
    /// each sheet's id, name and view count. Default: full.
    #[serde(default)]
    pub reply: DrawingReplyKind,
}

/// The standard a new drawing starts in.
#[derive(Clone, Copy, Debug, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum NewStandardParam {
    /// ISO 1101:2017 with ISO 5459:2024.
    Iso,
    /// ASME Y14.5-2018.
    Asme,
    /// The template's own standard or drafting profile when it has one, else the standard chosen on
    /// the design's model, else ASME for a design in inches or feet and the paper's for any other.
    FollowModel,
}

/// What a `drawing.create` reply says of the standard the drawing starts in, beside the drawing.
#[derive(Debug, Serialize, JsonSchema)]
pub struct NewDrawingStandard {
    /// iso or asme.
    pub standard: String,
    /// What decided it: given (`standard`), template (its own standard or profile), model (the one
    /// chosen on the design's model), units (the design's) or paper (the first sheet's).
    pub source: String,
    /// The components whose model has another standard chosen, by id.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub other_standards: Vec<u64>,
}

/// The word a reply gives what decided a new drawing's standard.
pub fn standard_source_word(source: StandardSource) -> &'static str {
    match source {
        StandardSource::Given => "given",
        StandardSource::Template => "template",
        StandardSource::Model => "model",
        StandardSource::Units => "units",
        StandardSource::Paper => "paper",
    }
}

/// How creating or opening a drawing replies.
#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DrawingReplyKind {
    /// The whole drawing inspection.
    #[default]
    Full,
    /// The drawing and sheet identities, with view counts.
    Short,
}

/// A short reply when a drawing is created or opened (`reply: short`).
#[derive(Debug, Serialize, JsonSchema)]
pub struct DrawingShortReply {
    /// The drawing's id, as `drawing.list` gives it.
    pub id: String,
    pub name: String,
    /// The sheets, in their saved order.
    pub sheets: Vec<DrawingSheetShortReply>,
}

/// One sheet in a drawing's short reply.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DrawingSheetShortReply {
    pub id: String,
    pub name: String,
    /// The number of views on this sheet.
    pub views: usize,
}

/// Change the open drawing's own settings: one undo step.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(deny_unknown_fields)]
pub struct DrawingSetParams {
    /// A built-in id or complete profile record, copied into this drawing to format its dimensions.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "ProfileParam")]
    pub profile: Option<ProfileParam>,
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub name: Option<String>,
    /// Its content language, a BCP 47 tag.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub language: Option<String>,
    #[serde(default, deserialize_with = "units", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "units_schema")]
    pub units: Option<Units>,
    /// Which every projected view follows.
    #[serde(default, deserialize_with = "projection", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "projection_schema")]
    pub projection: Option<Projection>,
    #[serde(default, deserialize_with = "updates", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "updates_schema")]
    pub updates: Option<Updates>,
    /// The ISO 128 line group its lines are drawn in; a sheet or a view may choose another.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "LineGroupParam")]
    pub line_group: Option<LineGroupParam>,
    /// Line weights by layer (`visible`, `hidden`, `tangent`, `centre`, `dimension`,
    /// `section_line`, `hatching`, `section_outline`, `sketch`): each a width in millimetres from 0.05 to 2.11, or text
    /// with `mm`, `in` or `"`; `null` for a layer follows the line group.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Value")]
    pub line_weights: Option<Value>,
    /// Whether its views draw tangent edges unless a view chooses: hide or show.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "TangentEdgesParam")]
    pub tangent_edges: Option<TangentEdgesParam>,
    /// The font family its text is set in, by name, never a file ("": the built-in font).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub font: Option<String>,
    /// The height its dimension texts are set at, in millimetres; a dimension may still set its own.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "f64")]
    pub text_height: Option<f64>,
    #[serde(default, deserialize_with = "revision_numbering", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "revision_numbering_schema")]
    pub revision_numbering: Option<Numbering>,
    /// Whether a deleted view's letter is given again (true) or never (false).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub view_letters_reuse: Option<bool>,
    /// How a dimension writes its length: `decimal`, or `fractional_inch` (where the unit is the inch).
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "String")]
    pub length_format: Option<String>,
    /// For `fractional_inch`: 2, 4, 8, 16, 32 or 64, the fraction a length is rounded to.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "u8")]
    pub fraction_denominator: Option<u8>,
    /// Whether a dimension writes the unit after its length, as `80 mm`.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub show_units: Option<bool>,
    /// The second unit its dimensions' lengths show (#22084), or `null` for none.
    #[serde(default, deserialize_with = "present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<SecondUnitParam>")]
    pub alternate_unit: Option<Option<SecondUnitParam>>,
    /// How its revision dates show (#22084).
    #[serde(default, deserialize_with = "dates", skip_serializing_if = "Option::is_none")]
    #[schemars(schema_with = "dates_schema")]
    pub dates: Option<DateFormat>,
}

/// The JSON schema of a second unit (#22084), as a drawing saves it.
fn second_unit_schema() -> Schema {
    json_schema!({"type":"object","additionalProperties":false,"required":["unit","decimals","place"],"properties":{
        "unit":{"type":"string","description":"a length unit, such as in or mm"},
        "decimals":{"type":"integer","minimum":0,"maximum":solidcraft_doc::display_units::MAX_DECIMALS},
        "place":{"type":"string","enum":["brackets","below"],"description":"after the first value, in brackets, or on a line under it"}}})
}

/// A second unit (#22084), `{unit, decimals, place}` as a drawing saves it, checked as it does.
#[derive(Clone, Debug)]
pub struct SecondUnitParam(pub AlternateUnit);

impl<'de> Deserialize<'de> for SecondUnitParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let unit = AlternateUnit::deserialize(d)?;
        unit.validate().map_err(D::Error::custom)?;
        Ok(SecondUnitParam(unit))
    }
}

impl JsonSchema for SecondUnitParam {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "SecondUnitParam".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        second_unit_schema()
    }
}

/// A dimension's second unit (#22084): `drawing` (the drawing's), `none`, or a unit of its own.
#[derive(Clone, Debug)]
pub struct SecondUnitChoice(pub Option<SecondUnit>);

impl<'de> Deserialize<'de> for SecondUnitChoice {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(d)?;
        match value.as_str() {
            Some("drawing") => Ok(SecondUnitChoice(None)),
            Some("none") => Ok(SecondUnitChoice(Some(SecondUnit::None))),
            Some(_) => Err(D::Error::custom("a second unit is drawing, none or {unit, decimals, place}")),
            None => SecondUnitParam::deserialize(value).map(|unit| SecondUnitChoice(Some(SecondUnit::Unit(unit.0)))).map_err(D::Error::custom),
        }
    }
}

impl JsonSchema for SecondUnitChoice {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "SecondUnitChoice".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({"oneOf":[{"type":"string","enum":["drawing","none"]}, second_unit_schema()]})
    }
}

/// A checked full profile, including when the caller supplied a library id.
#[derive(Debug)]
pub struct ProfileParam(pub solidcraft_doc::drafting_profile::DraftingProfile);

impl<'de> Deserialize<'de> for ProfileParam {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use solidcraft_doc::drafting_profile::DraftingProfile;
        let value = Value::deserialize(d)?;
        let profile = if let Some(id) = value.as_str() {
            DraftingProfile::library().into_iter().find(|p| p.id == id).ok_or_else(|| D::Error::custom("unknown drafting profile id"))?
        } else {
            DraftingProfile::from_record(value).map_err(D::Error::custom)?
        };
        Ok(ProfileParam(profile))
    }
}

impl JsonSchema for ProfileParam {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "DraftingProfileParam".into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        let ids: Vec<String> = solidcraft_doc::drafting_profile::DraftingProfile::library().into_iter().map(|p| p.id).collect();
        let decimals = json!({"type":"integer", "minimum":0, "maximum":solidcraft_doc::display_units::MAX_DECIMALS});
        let general = json!({"oneOf":[{"const":"none"},
            {"type":"object","required":["by_decimals"],"additionalProperties":false,"properties":{"by_decimals":{
                "type":"object","required":["unit","linear"],"additionalProperties":false,"properties":{
                    "unit":{"type":"string"},"angle":{"type":["number","null"]},"linear":{"type":"array","items":{
                        "type":"object","required":["decimals","deviation"],"additionalProperties":false,
                        "properties":{"decimals":decimals,"deviation":{"type":"number"}}}}}}}},
            {"type":"object","required":["by_range"],"additionalProperties":false,"properties":{"by_range":{
                "type":"object","required":["unit","ranges"],"additionalProperties":false,"properties":{
                    "unit":{"type":"string"},"angle":{"type":["number","null"]},"ranges":{"type":"array","items":{
                        "type":"object","required":["deviation"],"additionalProperties":false,
                        "properties":{"up_to":{"type":["number","null"]},"deviation":{"type":"number"}}}}}}}}]});
        let border_zones = json!({"type":["object","null"],"additionalProperties":false,
            "required":["cap_mm","min_cap_mm","strip_mm","tight_strip_mm"],"properties":{
                "cap_mm":{"type":"number","minimum":2,"maximum":5000},"min_cap_mm":{"type":"number","minimum":2,"maximum":5000},
                "strip_mm":{"type":"number","minimum":1,"maximum":5000},"tight_strip_mm":{"type":"number","minimum":1,"maximum":5000}}});
        json_schema!({"oneOf":[{"type":"string","enum":ids},{
        "type":"object","additionalProperties":false,
        "required":["id","version","name","edition","number","length_decimals","angle_decimals","tolerance_decimals","repeat"],
        "properties":{
            "id":{"type":"string","pattern":"^[a-z][a-z0-9_]{0,63}$"},"version":{"type":"integer","minimum":1,"maximum":u32::MAX},
            "name":{"type":"string","minLength":1,"maxLength":128},"edition":{"type":"string","maxLength":128},
            "number":{"type":"object","additionalProperties":false,"properties":{
                "marker":{"enum":["point","comma"]},"groups":{"type":"boolean"},"leading_zero":{"type":"boolean"},
                "trailing_zeros":{"type":"boolean"},"ties":{"enum":["half_even","half_away_from_zero"]}}},
            "length_decimals":decimals,"angle_decimals":decimals,"tolerance_decimals":decimals,
            "repeat":{"enum":["times","x"]},"general_tolerance":general,"trailing_zeros_outside_mm":{"type":"boolean"},
            "border_zones":border_zones
        }}]})
    }
}

/// `units` as given: `follow_model`, or a length unit the drawing's rules check.
fn units<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Units>, D::Error> {
    match Value::deserialize(d)? {
        Value::String(u) if u == "follow_model" => Ok(Some(Units::FollowModel)),
        Value::String(unit) => Ok(Some(Units::Fixed { unit })),
        _ => Err(D::Error::custom(whole("`units` is \"follow_model\" or a length unit such as \"mm\""))),
    }
}

fn units_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"description": "\"follow_model\" (the model's unit), or one length unit such as \"mm\".", "type": "string"})
}

/// `projection` as given: first or third angle.
fn projection<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Projection>, D::Error> {
    serde_json::from_value(Value::deserialize(d)?).map(Some).map_err(|_| D::Error::custom(whole("`projection` is first or third (angle)")))
}

fn projection_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"description": "First or third angle projection.", "type": "string", "enum": ["first", "third"]})
}

/// `dates` as given: a format of a day, or the computer's own.
fn dates<'de, D: Deserializer<'de>>(d: D) -> Result<Option<DateFormat>, D::Error> {
    serde_json::from_value(Value::deserialize(d)?)
        .map(Some)
        .map_err(|_| D::Error::custom(whole("`dates` is iso, day_month_year_slash, month_day_year_slash, day_month_year_dot or computer")))
}

fn dates_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "How its revision dates show: iso (2026-12-21), day_month_year_slash (21/12/2026), month_day_year_slash (12/21/2026), day_month_year_dot (21.12.2026), or computer: as typed, those the app fills in as the computer's region writes dates.",
        "type": "string",
        "enum": ["iso", "day_month_year_slash", "month_day_year_slash", "day_month_year_dot", "computer"]
    })
}

/// `updates` as given: when the views follow a changed model.
fn updates<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Updates>, D::Error> {
    serde_json::from_value(Value::deserialize(d)?).map(Some).map_err(|_| D::Error::custom(whole("`updates` is automatic or deferred")))
}

fn updates_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "When its views follow a changed model: automatic, or deferred (only on drawing.update).",
        "type": "string",
        "enum": ["automatic", "deferred"]
    })
}

/// How new revisions are to be numbered. A start the record's rules refuse is refused with them.
fn revision_numbering<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Numbering>, D::Error> {
    serde_json::from_value(Value::deserialize(d)?).map(Some).map_err(|_| D::Error::custom(whole("`revision_numbering` is {start: 0 or 1}")))
}

fn revision_numbering_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "The number new revisions count from: rows already there stay as typed.",
        "type": "object",
        "properties": {"start": {"type": "integer", "enum": [0, 1]}},
        "required": ["start"],
        "additionalProperties": false
    })
}

/// Give each sheet of the drawing open the paper, drawing border and title block of a template's
/// sheet, moving nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct TemplateApplyParams {
    /// A built-in's name, as `drawing.template.list` lists it, or a .scdwgt template file
    /// (`drawing.template.save`; a .scdwg drawing file or a .json template file is read too). Its sheet in each sheet's place is applied, its last for the
    /// sheets past its own.
    pub template: String,
    /// True to answer what would change without changing anything. Default: false.
    #[serde(default, deserialize_with = "super::present", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "bool")]
    pub dry_run: Option<bool>,
}

/// A sheet a template changes, and what of it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct SheetTemplateChange {
    pub sheet: String,
    /// It takes the template sheet's paper.
    pub paper: bool,
    /// It takes the template sheet's drawing border.
    pub border: bool,
    /// It takes the template sheet's title block.
    pub title_block: bool,
    /// It takes the sketches and notes of the template sheet's format, in place of its own. Not given when it doesn't.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub format: bool,
    /// The cells whose typed text is dropped: the new block has no text cell of their name.
    pub lost: Vec<String>,
}

/// What `drawing.template.apply` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TemplateApplyResult {
    /// Each sheet that changes, in order.
    pub changed: Vec<SheetTemplateChange>,
    /// The views on a restyled sheet that fall outside its drawing space or over its title block.
    /// None is moved.
    pub outside: Vec<super::drawing_view::OutsideResult>,
    /// Whether the call only answered, changing nothing.
    pub dry_run: bool,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// Write the drawing open as a template file: its sheets, borders, title blocks and the text typed
/// over their cells, its projection, units, language and properties, and nothing it draws or
/// documents.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct TemplateSaveParams {
    /// The file to write: a .scdwgt path, at most 4096 bytes long. A .json or .scdwg path gets the
    /// .scdwgt file beside it with the same stem.
    pub path: String,
}

/// What `drawing.template.save` returns.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TemplateSaveResult {
    /// The file written: always a .scdwgt container.
    pub path: String,
    /// How many bytes it holds.
    pub bytes: usize,
    /// The .json or .scdwg path asked for, when the template went beside it as .scdwgt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub renamed_from: Option<String>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}

/// List the templates a new drawing can start from.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct TemplateListParams {}

/// One template a drawing can start from.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TemplateEntry {
    /// Its name, as `drawing.create`'s `template` takes it.
    pub name: String,
    /// What the app calls it.
    pub title: String,
    /// Whether it is an assembly's: the general tolerances it carries are an assembly's.
    pub assembly: bool,
    /// Whether `drawing.create` starts from it for this design when no template is named.
    pub default: bool,
}

/// What `drawing.template.list` returns: the built-in templates, ISO A4 to A0 for a part and for
/// an assembly.
#[derive(Debug, Serialize, JsonSchema)]
pub struct TemplateListResult {
    pub templates: Vec<TemplateEntry>,
    /// In the warn parameter-check mode: what the call's parameters got wrong.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
