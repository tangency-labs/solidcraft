//! Contracts for the UI-owned `ui.prefs` control method.
//! Other preferences remain owned and validated by the UI preference table.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
#[serde(untagged)]
pub enum ThemeOptionValue {
    Bool(bool),
    Choice(String),
    Num(f32),
    /// A Custom accent: a hue in degrees (0 to 360) and a vividness in percent (0 to 100).
    Accent {
        hue: f32,
        vividness: f32,
    },
}

/// Null resets one option; an empty inner map resets that theme.
pub type ThemeOptionsUpdate = BTreeMap<String, BTreeMap<String, Option<ThemeOptionValue>>>;

/// How browser scroll events without modifiers are classified: `automatic` (small vertical steps
/// pan like a two-finger swipe, and a one-time notice offers Always zoom when the first scrolls
/// look like a steady smooth-scroll mouse wheel), `always_zoom` (unmodified vertical scrolling is
/// wheel zoom), or `always_pan` (as automatic, but never offers Always zoom). (No doc on the
/// variants: they would make the schema a `oneOf` of constants instead of a plain `enum`.)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BrowserScrollWheel {
    #[default]
    Automatic,
    AlwaysZoom,
    AlwaysPan,
}

#[derive(Debug, Default, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct PrefsParams {
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "super::types::present")]
    #[schemars(with = "BrowserScrollWheel")]
    pub browser_scroll_wheel: Option<BrowserScrollWheel>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub theme_options: ThemeOptionsUpdate,
    #[serde(flatten)]
    pub settings: BTreeMap<String, Value>,
}

#[derive(Clone, Debug, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct ThemeChoice {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ThemeOptionKind {
    Bool {
        default: bool,
    },
    Choice {
        default: String,
        values: Vec<ThemeChoice>,
    },
    Range {
        default: f32,
        min: f32,
        max: f32,
        step: f32,
        unit: Option<String>,
    },
    /// The theme's accent: a swatch position (a number) or a Custom hue and vividness. `swatches`
    /// are the resolved `#rrggbb` of each swatch on this theme; `custom` is absent when the theme
    /// offers none, else its hue span (it may wrap past 360) and vividness range.
    Accent {
        default: ThemeOptionValue,
        swatches: Vec<String>,
        custom: Option<ThemeAccentLimits>,
    },
}

/// What the Custom accent accepts on one theme.
#[derive(Clone, Debug, PartialEq, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct ThemeAccentLimits {
    pub hue: [f32; 2],
    pub vividness: [f32; 2],
}

#[derive(Clone, Debug, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct ThemeOptionDef {
    pub id: String,
    #[serde(flatten)]
    pub kind: ThemeOptionKind,
    pub label: String,
    pub help: String,
    pub parent: Option<String>,
    pub advanced: bool,
    pub section: Option<String>,
    pub standard: bool,
    pub available: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ThemeOptionNoticeKind {
    UnknownOption,
    WrongType,
    UnknownChoice,
    NonFinite,
    OutOfRange,
}

#[derive(Clone, Debug, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct ThemeOptionNotice {
    pub id: String,
    pub kind: ThemeOptionNoticeKind,
}

#[derive(Debug, Default, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct ThemeOptionsReply {
    pub theme_option_defs: Vec<ThemeOptionDef>,
    pub theme_option_values: BTreeMap<String, ThemeOptionValue>,
    pub theme_option_notices: Vec<ThemeOptionNotice>,
    /// The accent colour in force as `#rrggbb`: the theme's own, a swatch's or the Custom hue as solved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme_accent: Option<String>,
}

/// Complete control reply: other preferences and dialog state share the outer object.
#[derive(Debug, Deserialize, solidcraft_derive::SerializeJson, JsonSchema)]
pub struct PrefsReply {
    #[serde(flatten)]
    pub options: ThemeOptionsReply,
    #[serde(flatten)]
    pub settings: BTreeMap<String, Value>,
}
