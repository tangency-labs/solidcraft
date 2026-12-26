//! Settings an organization's administrator sets for the people who use this computer (#10260).
//!
//! On Windows the administrator writes values under `Software\Policies\SolidCraft`, with Group
//! Policy or Intune (the templates are in `packaging/windows/policies/`). On macOS they are a
//! managed preference of the app's domain ([`MACOS_DOMAIN`]), from a configuration profile or MDM.
//! On Linux and FreeBSD they are the JSON file [`SYSTEM_FILE`]. A value there is mandatory: it
//! replaces the person's own preference and the control shows as set by the organization. The
//! same value names under `Recommended` are defaults the person may change; they are read here
//! and applied only until the person chooses a value.
//!
//! The machine's value wins over the user's (`HKEY_LOCAL_MACHINE` over `HKEY_CURRENT_USER`, the
//! computer's managed preferences over the user's), value by value. A value of the wrong type or
//! outside its range counts as not set. Nothing is written,
//! nothing is sent anywhere, and a computer without these values behaves as it always has.
//! Policy is read once, when SolidCraft starts.
//!
//! This is not the launcher of `update::managed_by`, which installs and updates a copy.

use crate::SolveApp;
use std::collections::BTreeMap;

/// The registry key of the mandatory values, under either hive.
pub const KEY: &str = r"Software\Policies\SolidCraft";

/// The subkey of [`KEY`] with the recommended values.
pub const RECOMMENDED: &str = "Recommended";

/// 0: no update checks. 1: checks at start and once a day. Locks `check_updates`.
pub const CHECK_FOR_UPDATES: &str = "CheckForUpdates";

/// Hours between automatic update checks, 1 to 168. The check at start stays. Unset, or a value
/// outside the range: a check at start, then every 24 hours.
pub const UPDATE_CHECK_INTERVAL: &str = "UpdateCheckInterval";
/// The fewest and most hours [`UPDATE_CHECK_INTERVAL`] takes (an hour to a week).
pub const MIN_CHECK_HOURS: u32 = 1;
pub const MAX_CHECK_HOURS: u32 = 168;

/// 0: no anonymous usage statistics, and the person cannot turn them on. 1: allowed, the person
/// chooses. Locks `usage_statistics` when 0.
pub const USAGE_STATISTICS: &str = "UsageStatistics";
/// The full path of an exported settings profile (`solidcraft-profile/1`) applied once, at the
/// first start of a person who has no saved settings yet. It locks nothing: the person may change
/// every setting afterwards, and a mandatory value above still wins over the profile's.
pub const SETTINGS_PROFILE: &str = "SettingsProfile";

/// The highest `AgentTurnLimit`: the most Preferences offers (0 is no limit).
pub const MAX_TURN_LIMIT: u32 = 200;

/// The longest text value read for a setting; anything longer is not a valid choice.
const MAX_CHOICE: usize = 64;

/// What a setting's policy value may be.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// A `REG_DWORD`: 0 or 1.
    Switch,
    /// A `REG_SZ`: one of [`crate::prefs::UNITS`].
    Units,
    /// A `REG_SZ`: `system` or the id of a language SolidCraft has.
    Language,
    /// A `REG_DWORD` from 0 to `max`.
    Number { max: u32 },
    /// A `REG_SZ`: one of the agent permission modes (`ask`, `edits`, `all`).
    Permission,
    /// A `REG_SZ`: one of these ids, in any case.
    Choice(&'static [&'static str]),
    /// A `REG_SZ`: `dark`, `light` or the id of a built-in theme, in any case.
    Theme,
    /// A `REG_SZ`: the name of a font family. One the computer does not have leaves the
    /// built-in font showing.
    Font,
    /// A `REG_SZ`: a length in millimetres from `min` to `max`, with a point or a comma.
    Millimetres { min: f64, max: f64 },
    /// A `REG_SZ`: the path of a theme file to follow, as `theme_follow` takes it (at most
    /// [`crate::theme_files::MAX_FOLLOW_PATH`] bytes, no control characters, never empty).
    ThemeFile,
}

/// `MeshExportFormat`: the formats the Save Mesh dialog offers.
const MESH_FORMATS: &[&str] = &["stl", "3mf", "3mf-tagged"];
/// `MeshExportQuality`: how closely an exported mesh follows curved faces.
const MESH_QUALITIES: &[&str] = &["standard", "fine", "finest"];
/// `SavedModelCompression`: how hard a save compresses the saved model (the ids of
/// [`crate::prefs::SavedModelCompression`]).
const SAVED_MODEL_COMPRESSIONS: &[&str] = &["fastest", "balanced", "smallest"];
/// `DxfOrigin`: the zero point of Export Current View as DXF.
const DXF_ORIGINS: &[&str] = &["target", "origin"];
/// `Layout`: the workspace layouts (Preferences › Interface › Panel style).
const LAYOUTS: &[&str] = &["floating", "compact"];
/// `Slicer`: the slicer Send to Slicer uses, a known slicer or EasyPrint (in the engine's order).
const SLICERS: &[&str] = &[
    "prusa",
    "bambu",
    "orca",
    "cura",
    "superslicer",
    "creality",
    "elegoo",
    "anycubic",
    "ideamaker",
    "lychee",
    "qidi",
    "chitubox",
    "creatware",
    "slic3r",
    "easyprint",
];

/// A preference an organization can set: the policy's value name, the preference's `ui.prefs`
/// name, and what the value may be.
pub struct Lock {
    pub policy: &'static str,
    pub pref: &'static str,
    kind: Kind,
}

/// Mandatory override for the title-bar indicator.
pub const SHOW_MANAGED_INDICATOR: &str = "ShowManagedIndicator";

/// Every preference a policy can set. Keep `packaging/windows/policies/` in step.
pub const LOCKS: &[Lock] = &[
    Lock { policy: "AgentControl", pref: "agent_control", kind: Kind::Switch },
    Lock { policy: "AgentTurnLimit", pref: "agent_chat_turn_limit", kind: Kind::Number { max: MAX_TURN_LIMIT } },
    Lock { policy: "AiFeatures", pref: "ai_features", kind: Kind::Switch },
    Lock { policy: "AiPermissions", pref: "ai_permissions", kind: Kind::Permission },
    Lock { policy: "AiToolbarButton", pref: "ai_toolbar_button", kind: Kind::Switch },
    Lock { policy: CHECK_FOR_UPDATES, pref: "check_updates", kind: Kind::Switch },
    Lock { policy: "ConnectAiApps", pref: "connect_ai_apps", kind: Kind::Switch },
    Lock { policy: "DefaultUnits", pref: "default_units", kind: Kind::Units },
    Lock { policy: "DxfDashedHiddenLines", pref: "view_dxf_dashed", kind: Kind::Switch },
    Lock { policy: "DxfOrigin", pref: "view_dxf_zero", kind: Kind::Choice(DXF_ORIGINS) },
    Lock { policy: "DxfTolerance", pref: "view_dxf_tolerance", kind: Kind::Millimetres { min: 0.001, max: 1.0 } },
    Lock { policy: "InterfaceFont", pref: "ui_font", kind: Kind::Font },
    Lock { policy: "Language", pref: "language", kind: Kind::Language },
    Lock { policy: "Layout", pref: "layout", kind: Kind::Choice(LAYOUTS) },
    Lock { policy: "MeshExportFormat", pref: "save_mesh_format", kind: Kind::Choice(MESH_FORMATS) },
    Lock { policy: "MeshExportQuality", pref: "save_mesh_quality", kind: Kind::Choice(MESH_QUALITIES) },
    Lock { policy: "ReopenDesigns", pref: "reopen_designs", kind: Kind::Switch },
    Lock { policy: "RibbonLabels", pref: "ribbon_labels", kind: Kind::Switch },
    Lock { policy: "SavedModelCompression", pref: "saved_model_compression", kind: Kind::Choice(SAVED_MODEL_COMPRESSIONS) },
    Lock { policy: "ShowDiscordButton", pref: "show_discord_button", kind: Kind::Switch },
    Lock { policy: "ShowDonateButton", pref: "show_donate_button", kind: Kind::Switch },
    Lock { policy: "Slicer", pref: "send_slicer", kind: Kind::Choice(SLICERS) },
    Lock { policy: "StatusBar", pref: "status_bar", kind: Kind::Switch },
    Lock { policy: "Theme", pref: "theme", kind: Kind::Theme },
    Lock { policy: THEME_FILE, pref: "theme_follow", kind: Kind::ThemeFile },
];

/// Security and sender controls are mandatory only.
fn recommendable(pref: &str) -> bool {
    !matches!(
        pref,
        "agent_control" | "agent_chat_turn_limit" | "ai_features" | "ai_permissions" | "ai_toolbar_button" | "connect_ai_apps" | "check_updates"
    )
}

/// Remember explicit keys on load. Missing keys remain defaults, including after a restart.
pub fn load_choices(app: &mut SolveApp, saved: &serde_json::Value) {
    app.policy.untouched.clear();
    app.policy.chosen.clear();
    for lock in LOCKS.iter().filter(|lock| recommendable(lock.pref)) {
        if saved.get("preferences").and_then(|p| p.get(lock.pref)).is_some() {
            app.policy.chosen.insert(lock.pref);
        }
    }
}

fn apply_recommended(app: &mut SolveApp) {
    let defaults = crate::prefs::Prefs::default();
    for lock in LOCKS.iter().filter(|lock| recommendable(lock.pref)) {
        let pref = lock.pref;
        if !app.policy.recommended.settings.contains_key(pref) && !app.policy.untouched.contains_key(pref) {
            continue;
        }
        if app.policy.chosen.contains(pref) || app.policy.own.contains_key(pref) {
            continue;
        }
        let Some(current) = get(&app.preferences, pref) else { continue };
        let baseline = app.policy.untouched.get(pref).cloned().or_else(|| get(&defaults, pref));
        // A changed live value is the person's choice, even if it equals the built-in default.
        if baseline.as_ref() != Some(&current) {
            app.policy.chosen.insert(pref);
            app.policy.untouched.remove(pref);
            continue;
        }
        let value = app.policy.recommended.settings.get(pref).cloned().or(baseline);
        if let Some(value) = value {
            if !app.policy.locks(pref) {
                set(&mut app.preferences, pref, &value);
            }
            app.policy.untouched.insert(pref, value);
        }
    }
}

/// The theme file everyone on this computer follows: its colours replace the chosen theme, and a
/// change to the file shows within a second. Locks `theme_follow` and the theme picker.
pub const THEME_FILE: &str = "ThemeFile";

/// Features that send data outside the organization, or keep a copy of a design on the
/// computer, and that its policy can turn off: the policy's value name (`REG_DWORD`, 0 turns the
/// feature off, 1 leaves it on) and the feature. The host reads `crash_reports` before it installs
/// crash capture (`solidcraft_engine::crash`).
pub const ALLOWS: &[(&str, &str)] =
    &[("AllowCrashReports", "crash_reports"), ("AllowEasyPrint", "easyprint"), ("AllowProblemReports", "problem_reports")];

/// A preference's value, as a policy sets it.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(untagged)]
pub enum Setting {
    Switch(bool),
    Number(u32),
    Decimal(f64),
    Text(String),
}

/// The organization's name, shown as "Managed by {name}". Mandatory only; it locks nothing.
pub const ORGANIZATION_NAME: &str = "OrganizationName";

/// The newest version an organization approves for updates.
pub const UPDATE_MAX_VERSION: &str = "UpdateMaxVersion";

/// The organization's https update feed; mandatory only.
pub const UPDATE_FEED_URL: &str = "UpdateFeedUrl";

/// The longest update feed URL, in characters.
pub const MAX_FEED_URL: usize = 2048;

/// The longest organization name shown, in characters; a longer one is cut.
pub const MAX_NAME: usize = 64;

/// The folder SolidCraft writes its log in (`crate::log_file`), in place of
/// `<data folder>/logs`: a `REG_SZ` or `REG_EXPAND_SZ` full path, in which each `%NAME%` is
/// the environment variable `NAME` of the person running SolidCraft (`%LOCALAPPDATA%`,
/// `%USERNAME%`). Mandatory only; it locks nothing.
pub const LOG_FOLDER: &str = "LogFolder";

/// The longest [`LOG_FOLDER`] read, in bytes; a longer one is not set.
pub const MAX_LOG_FOLDER: usize = 4096;

/// The macOS preference domain of the managed values: the app's bundle identifier.
pub const MACOS_DOMAIN: &str = "io.tangencylabs.solidcraft";

/// Where macOS keeps the managed preferences a profile installs: the computer's in this folder,
/// a user's in its subfolder named after the user.
pub const MACOS_MANAGED: &str = "/Library/Managed Preferences";

/// The policy file of Linux and FreeBSD: a JSON object like [`FILE_ENV`]'s. A file that anyone
/// may write is not the administrator's and counts as no policy.
pub const SYSTEM_FILE: &str = "/etc/solidcraft/policy.json";

/// A policy file for tests and screenshots: a JSON object of the same value names, with the
/// recommended ones in a `Recommended` object. A value the registry sets wins, so the variable
/// cannot loosen an administrator's policy.
pub const FILE_ENV: &str = "SOLIDCRAFT_POLICY_FILE";

/// A policy file is a few lines.
#[cfg(not(target_arch = "wasm32"))]
const MAX_FILE: u64 = 64 << 10;

/// A value as the administrator stored it.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Number(u32),
    Text(String),
    /// Set, but to neither: no policy takes it.
    Other,
}

/// One level of policy: each field is `None` until the administrator sets it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layer {
    pub show_managed_indicator: Option<bool>,
    pub config_url: Option<String>,
    pub config_signing_key: Option<String>,
    /// The valid values of [`LOCKS`], by the preference they set.
    pub settings: BTreeMap<&'static str, Setting>,
    /// The valid values of [`ALLOWS`], by feature: false turns it off.
    pub allowed: BTreeMap<&'static str, bool>,
    /// [`USAGE_STATISTICS`]: 0 turns them off and locks the preference; 1 leaves the choice.
    pub usage_statistics: Option<bool>,
    /// [`UPDATE_CHECK_INTERVAL`]: hours between automatic update checks, only when in range.
    pub update_check_hours: Option<u32>,
    /// [`ORGANIZATION_NAME`], cleaned: one line, no control or direction characters, at most
    /// [`MAX_NAME`] characters, never empty.
    pub organization: Option<String>,
    /// [`LOG_FOLDER`] with its variables filled in: a full path on one line, at most
    /// [`MAX_LOG_FOLDER`] bytes.
    pub log_folder: Option<std::path::PathBuf>,
    /// [`SETTINGS_PROFILE`] paths, highest priority first (a lower layer's follows the higher
    /// one's, so [`apply_settings_profile`] can fall back when a file is unusable): each one
    /// line, no control characters, at most [`crate::theme_files::MAX_FOLLOW_PATH`] characters,
    /// absolute, never empty.
    pub settings_profiles: Vec<String>,
    /// [`UPDATE_FEED_URL`], when it is a valid https URL (see [`clean_feed_url`]).
    pub update_feed_url: Option<String>,
    pub update_max_version: Option<semver::Version>,
}

impl Layer {
    /// The values `get` knows, by name. The value is untrusted: anything unexpected is not set.
    pub fn read(get: &dyn Fn(&str) -> Option<Value>) -> Layer {
        let text = |name: &str| match get(name)? {
            Value::Text(text) => clean_name(&text),
            other => {
                log::warn!("policy: {name} is {other:?}, expected text; ignored");
                None
            }
        };
        let settings = LOCKS
            .iter()
            .filter_map(|lock| {
                let value = get(lock.policy)?;
                let setting = parse(lock.kind, &value);
                if setting.is_none() {
                    log::warn!("policy: {} is {value:?}, not a value it takes; ignored", lock.policy);
                }
                Some((lock.pref, setting?))
            })
            .collect();
        let allowed = ALLOWS
            .iter()
            .filter_map(|(policy, feature)| {
                let value = get(policy)?;
                match parse(Kind::Switch, &value) {
                    Some(Setting::Switch(on)) => Some((*feature, on)),
                    _ => {
                        log::warn!("policy: {policy} is {value:?}, expected 0 or 1; ignored");
                        None
                    }
                }
            })
            .collect();
        let usage_statistics = match get(USAGE_STATISTICS) {
            None => None,
            Some(value) => {
                let on = match parse(Kind::Switch, &value) {
                    Some(Setting::Switch(on)) => Some(on),
                    _ => None,
                };
                if on.is_none() {
                    log::warn!("policy: {USAGE_STATISTICS} is {value:?}, not a value it takes; ignored");
                }
                on
            }
        };
        let log_folder = get(LOG_FOLDER).and_then(|value| {
            let folder = log_folder(&value);
            if folder.is_none() {
                log::warn!("policy: {LOG_FOLDER} is {value:?}, not a full path on one line with only variables that are set; ignored");
            }
            folder
        });
        let update_check_hours = match get(UPDATE_CHECK_INTERVAL) {
            None => None,
            Some(Value::Number(hours)) if (MIN_CHECK_HOURS..=MAX_CHECK_HOURS).contains(&hours) => Some(hours),
            Some(value) => {
                log::warn!("policy: {UPDATE_CHECK_INTERVAL} is {value:?}, not {MIN_CHECK_HOURS} to {MAX_CHECK_HOURS}; ignored");
                None
            }
        };
        let settings_profile = match get(SETTINGS_PROFILE) {
            None => None,
            Some(Value::Text(path)) => profile_path(&path),
            Some(other) => {
                log::warn!("policy: {SETTINGS_PROFILE} is {other:?}, expected text; ignored");
                None
            }
        };
        let settings_profiles = settings_profile.into_iter().collect();
        let update_feed_url = match get(UPDATE_FEED_URL) {
            Some(Value::Text(text)) => {
                let url = clean_feed_url(&text);
                if url.is_none() {
                    log::warn!(
                        "policy: {UPDATE_FEED_URL} is not an https URL without credentials, up to {MAX_FEED_URL} characters on one line; ignored"
                    );
                }
                url
            }
            Some(other) => {
                log::warn!("policy: {UPDATE_FEED_URL} is {other:?}, expected text; ignored");
                None
            }
            None => None,
        };
        Layer {
            show_managed_indicator: match get(SHOW_MANAGED_INDICATOR).and_then(|v| parse(Kind::Switch, &v)) {
                Some(Setting::Switch(on)) => Some(on),
                _ => None,
            },
            config_url: match get(document::CONFIG_URL) {
                Some(Value::Text(s)) => clean_feed_url(&s),
                _ => None,
            },
            // A key that is set but isn't text stays set, as one no signature fits: dropped, it
            // would let an unsigned document through.
            config_signing_key: get(document::CONFIG_SIGNING_KEY).map(|value| match value {
                Value::Text(key) => key,
                other => {
                    log::warn!(
                        "policy: {} is {other:?}, expected text; the configuration document is refused until it is corrected",
                        document::CONFIG_SIGNING_KEY
                    );
                    String::new()
                }
            }),
            settings,
            allowed,
            usage_statistics,
            update_check_hours,
            organization: text(ORGANIZATION_NAME),
            log_folder,
            update_max_version: match get(UPDATE_MAX_VERSION) {
                Some(Value::Text(text)) => match semver::Version::parse(text.trim()) {
                    Ok(version) => Some(version),
                    Err(error) => {
                        log::warn!("policy: {UPDATE_MAX_VERSION} is not a version ({error}); ignored");
                        None
                    }
                },
                Some(other) => {
                    log::warn!("policy: {UPDATE_MAX_VERSION} is {other:?}, expected text; ignored");
                    None
                }
                None => None,
            },
            update_feed_url,
            settings_profiles,
        }
    }

    /// [`CHECK_FOR_UPDATES`]: whether update checks run.
    pub fn check_for_updates(&self) -> Option<bool> {
        match self.settings.get("check_updates") {
            Some(Setting::Switch(on)) => Some(*on),
            _ => None,
        }
    }

    /// [`UPDATE_CHECK_INTERVAL`]: the hours between automatic update checks.
    pub fn update_check_hours(&self) -> Option<u32> {
        self.update_check_hours
    }

    /// Whether any value is set.
    fn any(&self) -> bool {
        self.show_managed_indicator.is_some()
            || self.config_url.is_some()
            || self.config_signing_key.is_some()
            || !self.settings.is_empty()
            || !self.allowed.is_empty()
            || self.usage_statistics.is_some()
            || self.update_check_hours.is_some()
            || self.organization.is_some()
            || !self.settings_profiles.is_empty()
            || self.update_feed_url.is_some()
            || self.update_max_version.is_some()
            || self.log_folder.is_some()
    }

    /// `self`, with `under` for the values `self` leaves unset.
    fn or(mut self, under: Layer) -> Layer {
        for (pref, setting) in under.settings {
            self.settings.entry(pref).or_insert(setting);
        }
        for (feature, on) in under.allowed {
            self.allowed.entry(feature).or_insert(on);
        }
        let mut settings_profiles = self.settings_profiles;
        for path in under.settings_profiles {
            if !settings_profiles.contains(&path) {
                settings_profiles.push(path);
            }
        }
        Layer {
            show_managed_indicator: self.show_managed_indicator.or(under.show_managed_indicator),
            config_url: self.config_url.or(under.config_url),
            config_signing_key: self.config_signing_key.or(under.config_signing_key),
            settings: self.settings,
            allowed: self.allowed,
            usage_statistics: self.usage_statistics.or(under.usage_statistics),
            update_check_hours: self.update_check_hours.or(under.update_check_hours),
            organization: self.organization.or(under.organization),
            log_folder: self.log_folder.or(under.log_folder),
            settings_profiles,
            update_feed_url: self.update_feed_url.or(under.update_feed_url),
            update_max_version: self.update_max_version.or(under.update_max_version),
        }
    }
}

/// `path` as the settings profile's path: trimmed, absolute, one line, at most
/// [`crate::theme_files::MAX_FOLLOW_PATH`] characters (the limit the template and the guide state,
/// not bytes). None (with one log line) for anything else.
fn profile_path(path: &str) -> Option<String> {
    // Control characters (a newline included) are refused before trimming, as for `ThemeFile`.
    let one_line = !path.chars().any(char::is_control);
    let path = path.trim();
    let valid =
        one_line && !path.is_empty() && path.chars().count() <= crate::theme_files::MAX_FOLLOW_PATH && std::path::Path::new(path).is_absolute();
    if !valid {
        log::warn!("policy: {SETTINGS_PROFILE} is not an absolute path on one line; ignored");
        return None;
    }
    Some(path.to_string())
}

/// `value` as `kind` takes it; None when it is not one of the values `kind` takes.
fn parse(kind: Kind, value: &Value) -> Option<Setting> {
    match (kind, value) {
        (Kind::Switch, Value::Number(0)) => Some(Setting::Switch(false)),
        (Kind::Switch, Value::Number(1)) => Some(Setting::Switch(true)),
        (Kind::Units, Value::Text(text)) if text.len() <= MAX_CHOICE => {
            crate::prefs::UNITS.iter().find(|unit| unit.eq_ignore_ascii_case(text.trim())).map(|unit| Setting::Text((*unit).into()))
        }
        (Kind::Language, Value::Text(text)) if text.len() <= MAX_CHOICE => {
            let text = text.trim();
            if text.eq_ignore_ascii_case(solidcraft_ui_text::SYSTEM) {
                return Some(Setting::Text(solidcraft_ui_text::SYSTEM.into()));
            }
            crate::i18n::LOCALES.iter().find(|locale| locale.id.eq_ignore_ascii_case(text)).map(|locale| Setting::Text(locale.id.into()))
        }
        (Kind::Number { max }, Value::Number(n)) if *n <= max => Some(Setting::Number(*n)),
        (Kind::Permission, Value::Text(text)) if text.len() <= MAX_CHOICE => {
            crate::agent_chat::agents::Mode::parse(&text.trim().to_ascii_lowercase()).map(|mode| Setting::Text(mode.id().into()))
        }
        (Kind::Choice(ids), Value::Text(text)) if text.len() <= MAX_CHOICE => {
            ids.iter().find(|id| id.eq_ignore_ascii_case(text.trim())).map(|id| Setting::Text((*id).into()))
        }
        (Kind::Theme, Value::Text(text)) if text.len() <= MAX_CHOICE => {
            let text = text.trim();
            let builtin = crate::theme_files::builtin().iter().map(|t| t.id.as_str());
            ["dark", "light"].into_iter().chain(builtin).find(|id| id.eq_ignore_ascii_case(text)).map(|id| Setting::Text(id.into()))
        }
        (Kind::Font, Value::Text(text)) if text.len() <= MAX_CHOICE => {
            let text = text.trim();
            let family = !text.is_empty() && !text.chars().any(|c| c.is_control() || c == '/' || c == '\\');
            family.then(|| Setting::Text(text.into()))
        }
        (Kind::Millimetres { min, max }, Value::Number(n)) => {
            let mm = f64::from(*n);
            (min..=max).contains(&mm).then_some(Setting::Decimal(mm))
        }
        (Kind::Millimetres { min, max }, Value::Text(text)) if text.len() <= MAX_CHOICE => {
            let mm = text.trim().replace(',', ".").parse::<f64>().ok()?;
            (mm.is_finite() && (min..=max).contains(&mm)).then_some(Setting::Decimal(mm))
        }
        // Checked before `follow_path` trims, so a newline or tab at either end is refused too.
        (Kind::ThemeFile, Value::Text(text)) if text.chars().any(char::is_control) => None,
        (Kind::ThemeFile, Value::Text(text)) => crate::theme_files::follow_path(text).ok().filter(|path| !path.is_empty()).map(Setting::Text),
        _ => None,
    }
}

/// `value` as a [`LOG_FOLDER`], its variables taken from this process's environment.
fn log_folder(value: &Value) -> Option<std::path::PathBuf> {
    log_folder_in(value, &|name| std::env::var(name).ok())
}

/// `value` as a [`LOG_FOLDER`]: trimmed, each `%NAME%` replaced by `var(NAME)`, then a full
/// path (a relative one would depend on where SolidCraft was started) without control
/// characters, at most [`MAX_LOG_FOLDER`] bytes; None for anything else. A variable that is
/// not set or is empty, a lone `%`, or a name with a separator in it is None, not a folder
/// with `%` in its name: two people would share it.
fn log_folder_in(value: &Value, var: &dyn Fn(&str) -> Option<String>) -> Option<std::path::PathBuf> {
    let Value::Text(text) = value else { return None };
    let text = text.trim();
    if text.len() > MAX_LOG_FOLDER {
        return None;
    }
    let mut parts = text.split('%');
    let mut folder = parts.next().map(str::to_owned)?;
    while let Some(name) = parts.next() {
        // A name needs its closing `%`: the part after it is the text that follows.
        let after = parts.next()?;
        if name.is_empty() || name.contains(['/', '\\']) || name.chars().any(char::is_control) {
            return None;
        }
        let set = var(name).filter(|value| !value.trim().is_empty())?;
        folder.push_str(&set);
        folder.push_str(after);
    }
    let path = std::path::Path::new(&folder);
    (folder.len() <= MAX_LOG_FOLDER && !folder.chars().any(char::is_control) && path.is_absolute()).then(|| path.to_path_buf())
}

/// The preference `pref` of `p` (None: not one of [`LOCKS`]).
fn get(p: &crate::prefs::Prefs, pref: &str) -> Option<Setting> {
    Some(match pref {
        "agent_chat_turn_limit" => Setting::Number(p.agent_chat_turn_limit),
        "agent_control" => Setting::Switch(p.agent_control),
        "ai_features" => Setting::Switch(p.ai_features),
        "ai_permissions" => Setting::Text(p.ai_permissions.id().into()),
        "ai_toolbar_button" => Setting::Switch(p.ai_toolbar_button),
        "check_updates" => Setting::Switch(p.check_updates),
        "connect_ai_apps" => Setting::Switch(p.connect_ai_apps),
        "default_units" => Setting::Text(p.default_units.clone()),
        "language" => Setting::Text(p.language.clone()),
        "layout" => Setting::Text(layout_id(p.layout).into()),
        "reopen_designs" => Setting::Switch(p.reopen_designs),
        "ribbon_labels" => Setting::Switch(p.ribbon_labels),
        "save_mesh_format" => Setting::Text(p.save_mesh_format.clone()),
        "save_mesh_quality" => Setting::Text(p.save_mesh_quality.clone()),
        "saved_model_compression" => Setting::Text(p.saved_model_compression.id().into()),
        "send_slicer" => Setting::Text(p.send_slicer.clone()),
        "show_discord_button" => Setting::Switch(p.show_discord_button),
        "show_donate_button" => Setting::Switch(p.show_donate_button),
        "status_bar" => Setting::Switch(p.status_bar),
        "theme" => Setting::Text(p.theme.clone()),
        "theme_follow" => Setting::Text(p.theme_follow.clone()),
        "ui_font" => Setting::Text(p.ui_font.clone()),
        "view_dxf_dashed" => Setting::Switch(p.view_dxf_dashed),
        "view_dxf_tolerance" => Setting::Decimal(p.view_dxf_tolerance),
        "view_dxf_zero" => Setting::Text(p.view_dxf_zero.clone()),
        _ => return None,
    })
}

/// Set the preference `pref` of `p` to `setting`; a setting of the other kind changes nothing.
fn set(p: &mut crate::prefs::Prefs, pref: &str, setting: &Setting) {
    match (pref, setting) {
        ("agent_chat_turn_limit", Setting::Number(n)) => p.agent_chat_turn_limit = *n,
        ("agent_control", Setting::Switch(on)) => p.agent_control = *on,
        ("ai_features", Setting::Switch(on)) => p.ai_features = *on,
        ("ai_permissions", Setting::Text(id)) => {
            if let Some(mode) = crate::agent_chat::agents::Mode::parse(id) {
                p.ai_permissions = mode;
            }
        }
        ("ai_toolbar_button", Setting::Switch(on)) => p.ai_toolbar_button = *on,
        ("check_updates", Setting::Switch(on)) => p.check_updates = *on,
        ("connect_ai_apps", Setting::Switch(on)) => p.connect_ai_apps = *on,
        ("default_units", Setting::Text(text)) => p.default_units.clone_from(text),
        ("language", Setting::Text(text)) => p.language.clone_from(text),
        ("layout", Setting::Text(text)) => {
            p.layout = if text == "compact" { crate::ui_kit::LayoutMode::Docked } else { crate::ui_kit::LayoutMode::Floating };
        }
        ("reopen_designs", Setting::Switch(on)) => p.reopen_designs = *on,
        ("ribbon_labels", Setting::Switch(on)) => p.ribbon_labels = *on,
        ("save_mesh_format", Setting::Text(text)) => p.save_mesh_format.clone_from(text),
        ("save_mesh_quality", Setting::Text(text)) => p.save_mesh_quality.clone_from(text),
        ("saved_model_compression", Setting::Text(id)) => {
            if let Some(choice) = crate::prefs::SavedModelCompression::ALL.into_iter().find(|c| c.id() == id) {
                p.saved_model_compression = choice;
            }
        }
        ("send_slicer", Setting::Text(text)) => p.send_slicer.clone_from(text),
        ("show_discord_button", Setting::Switch(on)) => p.show_discord_button = *on,
        ("show_donate_button", Setting::Switch(on)) => p.show_donate_button = *on,
        ("status_bar", Setting::Switch(on)) => p.status_bar = *on,
        ("theme", Setting::Text(text)) => p.theme.clone_from(text),
        ("theme_follow", Setting::Text(path)) => p.theme_follow.clone_from(path),
        ("ui_font", Setting::Text(text)) => p.ui_font.clone_from(text),
        ("view_dxf_dashed", Setting::Switch(on)) => p.view_dxf_dashed = *on,
        ("view_dxf_tolerance", Setting::Decimal(mm)) => p.view_dxf_tolerance = *mm,
        ("view_dxf_zero", Setting::Text(text)) => p.view_dxf_zero.clone_from(text),
        _ => {}
    }
}

/// The id of `layout`, as `ui.prefs` and the `Layout` policy name it.
fn layout_id(layout: crate::ui_kit::LayoutMode) -> &'static str {
    match layout {
        crate::ui_kit::LayoutMode::Floating => "floating",
        crate::ui_kit::LayoutMode::Docked => "compact",
    }
}

/// What the administrator set. The default is an unmanaged computer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Policy {
    /// Last default shown for each preference the person has not changed.
    pub untouched: BTreeMap<&'static str, Setting>,
    /// Preferences explicitly present in a saved file or set through the control channel.
    pub chosen: std::collections::BTreeSet<&'static str>,
    /// Enforced: the person cannot change these.
    pub mandatory: Layer,
    /// Defaults the person may change.
    pub recommended: Layer,
    /// The person's own value of each preference a mandatory value replaces, kept for when the
    /// policy goes: it is what is saved.
    pub own: BTreeMap<&'static str, Setting>,
}

impl Policy {
    /// Whether the feature (one of [`ALLOWS`]) may run: false only when a mandatory value turns
    /// it off.
    pub fn allows(&self, feature: &str) -> bool {
        self.mandatory.allowed.get(feature) != Some(&false)
    }

    /// The features a mandatory value turns off.
    pub fn turned_off(&self) -> Vec<&'static str> {
        self.mandatory.allowed.iter().filter(|(_, on)| !**on).map(|(feature, _)| *feature).collect()
    }

    /// The preferences (by their `ui.prefs` names) a mandatory value replaces.
    pub fn locked(&self) -> Vec<&'static str> {
        // UsageStatistics allowed (1) leaves the choice to the person; only off locks it.
        let statistics = (self.mandatory.usage_statistics == Some(false)).then_some("usage_statistics");
        let mut locked: Vec<&'static str> = self.mandatory.settings.keys().copied().chain(statistics).collect();
        locked.sort_unstable();
        locked
    }

    /// The administrator set a mandatory value: SolidCraft says it is managed.
    pub fn managed(&self) -> bool {
        self.mandatory.any()
    }

    /// Visibility of the title-bar indicator; update rules do not count as preference locks.
    pub fn show_managed_indicator(&self) -> bool {
        match self.mandatory.show_managed_indicator {
            Some(false) => false,
            Some(true) => self.mandatory.any() || self.recommended.any(),
            None => {
                self.mandatory.settings.keys().any(|pref| *pref != "check_updates")
                    || !self.mandatory.allowed.is_empty()
                    || self.mandatory.usage_statistics == Some(false)
            }
        }
    }

    /// The folder the administrator gave for SolidCraft's log, if any.
    pub fn log_folder(&self) -> Option<&std::path::Path> {
        self.mandatory.log_folder.as_deref()
    }

    /// The organization's name, when the administrator gave one.
    pub fn organization(&self) -> Option<&str> {
        self.mandatory.organization.as_deref()
    }

    /// The mandatory approval limit; invalid and recommended values do not apply.
    pub fn update_max_version(&self) -> Option<&semver::Version> {
        self.mandatory.update_max_version.as_ref()
    }

    /// The administrator's update feed; None: update checks ask GitHub.
    pub fn update_feed_url(&self) -> Option<&str> {
        self.mandatory.update_feed_url.as_deref()
    }

    /// "Managed by {name}", or "Managed by your organization" without a name; None when unmanaged.
    pub fn managed_by(&self) -> Option<String> {
        self.managed().then(|| match self.organization() {
            Some(name) => tr!("policy.managed_by", name = name),
            None => tr!("policy.managed").to_string(),
        })
    }

    /// A mandatory value replaces the preference `name`.
    pub fn locks(&self, name: &str) -> bool {
        self.locked().contains(&name)
    }

    /// The policy in a JSON object (see [`FILE_ENV`]); anything else is no policy.
    pub fn from_json(text: &str) -> Policy {
        let json = serde_json::from_str::<serde_json::Value>(text).unwrap_or_default();
        let layer = |object: Option<&serde_json::Value>| {
            Layer::read(&|name| match object?.get(name)? {
                // A number with a fraction (a macOS real, say) is read as its text.
                serde_json::Value::Number(n) => match n.as_u64() {
                    Some(n) => Some(u32::try_from(n).map_or(Value::Other, Value::Number)),
                    None => Some(Value::Text(n.to_string())),
                },
                serde_json::Value::String(s) => Some(Value::Text(s.clone())),
                _ => Some(Value::Other),
            })
        };
        Policy {
            mandatory: layer(Some(&json)),
            recommended: layer(json.get(RECOMMENDED).or_else(|| json.get("recommended"))),
            own: BTreeMap::new(),
            ..Policy::default()
        }
    }

    /// `self`, with `under` for the values `self` leaves unset.
    pub(crate) fn or(self, under: Policy) -> Policy {
        Policy {
            mandatory: self.mandatory.or(under.mandatory),
            recommended: self.recommended.or(under.recommended),
            own: self.own,
            untouched: self.untouched,
            chosen: self.chosen,
        }
    }
}

/// `text` as one short line for the app bar: control and direction characters become spaces,
/// spaces collapse, and it is cut to [`MAX_NAME`] characters. None when nothing is left.
fn clean_name(text: &str) -> Option<String> {
    let invisible = |c: char| c.is_control() || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}');
    let spaced: String = text.chars().take(4 * MAX_NAME).map(|c| if invisible(c) { ' ' } else { c }).collect();
    let name: String = spaced.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_NAME).collect();
    let name = name.trim_end().to_string();
    (!name.is_empty()).then_some(name)
}

/// `text` as an update feed URL: `https://`, a host, no user name or password, no spaces or
/// control characters, at most [`MAX_FEED_URL`] characters. Anything else is None (not set).
pub fn clean_feed_url(text: &str) -> Option<String> {
    let url = text.trim();
    if url.is_empty() || url.chars().count() > MAX_FEED_URL || url.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\') {
        return None;
    }
    let scheme = url.get(..8)?;
    if !scheme.eq_ignore_ascii_case("https://") {
        return None;
    }
    let rest = &url[8..];
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // A user name or password in the URL would be kept in the policy and sent with each check.
    if authority.is_empty() || authority.contains('@') || !valid_host_port(authority) {
        return None;
    }
    Some(url.to_string())
}

/// `host`, `host:port`, `[v6]` or `[v6]:port`: a host of letters, digits, `.`, `-`, `_` (or an IPv6
/// address in brackets) and, when there is a port, up to 5 digits that fit 0..=65535 (an empty
/// port is allowed, as in RFC 3986).
fn valid_host_port(authority: &str) -> bool {
    let (host, port) = if let Some(rest) = authority.strip_prefix('[') {
        let Some((v6, after)) = rest.split_once(']') else { return false };
        if v6.is_empty() || !v6.chars().all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.') || !v6.contains(':') {
            return false;
        }
        match after {
            "" => ("x", None),
            _ => match after.strip_prefix(':') {
                Some(port) => ("x", Some(port)),
                None => return false,
            },
        }
    } else {
        match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        }
    };
    let host_ok = !host.is_empty() && host.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_'));
    let port_ok =
        port.is_none_or(|p| p.is_empty() || (p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u32>().is_ok_and(|n| n <= 65535)));
    host_ok && port_ok
}

/// Update checks run at start and once a day: the administrator's answer, else the person's.
pub fn check_updates(app: &SolveApp) -> bool {
    app.policy.mandatory.check_for_updates().unwrap_or(app.preferences.check_updates)
}

/// Replace a remote layer while restoring personal choices for locks it removed.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn replace_managed(app: &mut SolveApp, mut policy: Policy) {
    policy.own = std::mem::take(&mut app.policy.own);
    let removed: Vec<_> = policy.own.keys().copied().filter(|key| !policy.locks(key)).collect();
    for key in removed {
        if let Some(value) = policy.own.remove(key) {
            set(&mut app.preferences, key, &value);
        }
    }
    app.policy = policy;
}

/// Give each preference a mandatory value sets that value. A preference that differs is the
/// person's own choice (from the saved file, a reload or a shortcut such as the Donate pill's
/// Hide): it is kept in [`Policy::own`] for when the policy goes. Cheap; runs every frame.
pub fn enforce(app: &mut SolveApp) {
    crate::easyprint_ui::block(app, !app.policy.allows("easyprint"));
    enforce_keeping(app, false);
}

/// [`enforce`] after the person's preferences were loaded: every loaded value of a preference the
/// policy sets is the person's choice, the policy's own value included, so it replaces the kept one.
pub fn enforce_loaded(app: &mut SolveApp) {
    let prefs: Vec<_> = app.policy.mandatory.settings.keys().copied().collect();
    for pref in prefs {
        if let Some(loaded) = get(&app.preferences, pref) {
            app.policy.own.insert(pref, loaded);
        }
    }
    enforce_keeping(app, true);
}

/// [`enforce`] after Restore defaults: the person's kept value stays, the default is not a choice.
pub fn enforce_after_reset(app: &mut SolveApp) {
    enforce_keeping(app, true);
}

fn enforce_keeping(app: &mut SolveApp, keep_own: bool) {
    let previous_units = app.preferences.default_units.clone();
    apply_recommended(app);
    // The organization's theme file wins over the `--theme-file` launch flag too.
    if app.policy.locks("theme_follow") {
        app.prefs_window.follow.launch = None;
    }
    let (mut units, mut theme) = (app.preferences.default_units != previous_units, keep_own);
    for (pref, setting) in app.policy.mandatory.settings.clone() {
        let Some(current) = get(&app.preferences, pref) else { continue };
        if current == setting {
            continue;
        }
        if !keep_own {
            app.policy.own.insert(pref, current);
        }
        set(&mut app.preferences, pref, &setting);
        units |= pref == "default_units";
        theme |= pref == "theme";
    }
    if units {
        crate::prefs::default_units_changed(app);
    }
    // Dark or light follows the theme in force (a theme file's palette follows it in the frame).
    if (theme && app.policy.locks("theme")) || app.policy.untouched.contains_key("theme") {
        let id = app.preferences.theme.clone();
        app.ui.dark = crate::theme_files::find(&id, &app.preferences.custom_themes).map_or(id == "dark", |f| f.base.is_dark());
    }
    // The workspace shows the layout in force (an embedded window still docks its panels).
    if app.policy.locks("layout") || app.policy.untouched.contains_key("layout") {
        app.ui.layout = app.preferences.layout;
    }
}

/// The first start of a person with no saved settings: apply the [`SETTINGS_PROFILE`] file, then
/// let the mandatory values win over it. Applied once, because the start that follows has saved
/// settings; a changed file is not applied again, so nothing the person changed is overwritten.
/// Nothing locks: the profile's values are the person's own and stay changeable. A path that is
/// missing, unreadable or not a profile counts as not set, with one log line: the next layer's
/// profile (user after machine) is tried instead, and the first usable one applies.
pub fn apply_settings_profile(app: &mut SolveApp) {
    let paths = app.policy.mandatory.settings_profiles.clone();
    if paths.is_empty() {
        app.managed_config.profile_pending = app.policy.mandatory.config_url.is_some();
        return;
    }
    for path in paths {
        match crate::settings_profiles::apply_file(app, &path) {
            Ok(skipped) => {
                if !skipped.is_empty() {
                    log::warn!("policy: {SETTINGS_PROFILE}: {} setting(s) kept their value: {}", skipped.len(), skipped.join(", "));
                }
                break;
            }
            Err(e) => log::warn!("policy: {SETTINGS_PROFILE} ignored: {e}"),
        }
    }
    enforce_keeping(app, false);
}

/// The saved preferences hold the person's own values, not the policy's (`saved` is the object
/// [`SolveApp::prefs`] writes): removing the policy brings the person's choices back.
pub fn keep_own(app: &SolveApp, saved: &mut serde_json::Value) {
    let snapshot = app.prefs_window.shell.snapshot();
    let chosen = snapshot.map_or(&app.policy.chosen, |s| &s.policy_chosen);
    let untouched = snapshot.map_or(&app.policy.untouched, |s| &s.policy_untouched);
    let preferences = snapshot.map_or(&app.preferences, |s| &s.prefs);
    let mut omitted_theme = false;
    if let Some(prefs) = saved.get_mut("preferences").and_then(serde_json::Value::as_object_mut) {
        own_values(app, prefs);
        // Omit untouched defaults: their presence on reload would claim a user choice.
        let defaults = crate::prefs::Prefs::default();
        for lock in LOCKS.iter().filter(|lock| recommendable(lock.pref)) {
            if chosen.contains(lock.pref) || app.policy.own.contains_key(lock.pref) || !app.policy.recommended.settings.contains_key(lock.pref) {
                continue;
            }
            let baseline = untouched.get(lock.pref).cloned().or_else(|| get(&defaults, lock.pref));
            let current = app.policy.own.get(lock.pref).cloned().or_else(|| get(preferences, lock.pref));
            if current == baseline {
                prefs.remove(lock.pref);
                omitted_theme |= lock.pref == "theme";
            }
        }
    }
    if omitted_theme {
        // Distinguish a recommended default from pre-theme legacy Dark/Light saves.
        saved["theme_default"] = serde_json::Value::Bool(true);
    }
}

/// Put the person's own value of each preference the policy sets into `prefs` (the stored form,
/// as `ui.prefs` reports it).
pub fn own_values(app: &SolveApp, prefs: &mut serde_json::Map<String, serde_json::Value>) {
    for (pref, own) in &app.policy.own {
        if let Ok(value) = serde_json::to_value(own) {
            prefs.insert((*pref).into(), value);
        }
    }
}

/// The values in force of the preferences a mandatory value sets, by `ui.prefs` name.
pub fn in_force(app: &SolveApp) -> serde_json::Map<String, serde_json::Value> {
    app.policy.mandatory.settings.iter().filter_map(|(pref, setting)| Some(((*pref).to_string(), serde_json::to_value(setting).ok()?))).collect()
}

/// `value` for the preference `pref`, which the policy sets, is what `ui.prefs` reports for it:
/// the person's stored choice (the value in force when the two agree). Sending it back is no change.
pub fn unchanged(app: &SolveApp, pref: &str, value: &serde_json::Value) -> bool {
    let stored = app.policy.own.get(pref).cloned().or_else(|| get(&app.preferences, pref));
    stored.and_then(|stored| serde_json::to_value(stored).ok()).as_ref() == Some(value)
}

/// `add`, disabled and followed by "Set by your organization" while a mandatory value sets the
/// preference (`locked`): the kit's [`crate::ui_kit::settings_locked_row`], which the kit's own
/// pages use too.
/// The note keeps its room on the control's line: a full-width control or a fixed-height row
/// would otherwise push it onto a second line that nobody sees.
pub fn row<R>(ui: &mut egui::Ui, locked: bool, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    crate::ui_kit::settings_locked_row(ui, locked, add)
}

/// [`row`] for a tool dialog's narrow panel: the note goes on its own line under the control, so
/// the control keeps its width and the panel does not grow past the window.
pub fn row_below<R>(ui: &mut egui::Ui, locked: bool, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    crate::ui_kit::settings_locked_below(ui, locked, add)
}

/// The width "Set by your organization" takes beside a locked control, with the gap before it.
pub fn note_width(ui: &egui::Ui) -> f32 {
    crate::ui_kit::settings_locked_note_width(ui)
}

// ---- user interface ---------------------------------------------------------------------------

/// Room the badge's full label leaves for the document tabs (about one tab and its +); with less,
/// the badge says just "Managed".
const TAB_ROOM: f32 = 140.0;

/// The application bar's "Managed by {name}" badge at the right of `span`, while a policy is set:
/// it opens Preferences › General. Its rect (None: not shown).
pub fn badge(app: &mut SolveApp, ui: &mut egui::Ui, span: egui::Rect, labeled: bool) -> Option<egui::Rect> {
    use crate::ui_kit::BackingTooltipExt as _;
    if !app.policy.show_managed_indicator() {
        return None;
    }
    let full = app.policy.managed_by()?;
    let labels = [full.as_str(), tr!("policy.managed_short")];
    let (rect, response) = crate::toolbar::offer_pill(ui, span, labeled, &labels, TAB_ROOM, "briefcase", "titlebar:managed", true)?;
    let tip = format!("{full}\n{}", tr!("policy.managed_tip"));
    if response.backing_on_hover_text(tip).clicked() {
        crate::prefs::open_at(app, 0);
    }
    Some(rect)
}

/// A briefcase and "Managed by {name}" on one line, in the note colour, while a policy is set
/// (Preferences and About). `handle` names it for scenarios.
pub fn note(app: &SolveApp, ui: &mut egui::Ui, handle: &str) {
    let Some(text) = app.policy.managed_by() else { return };
    let t = solidcraft_theme::Tokens::get();
    let line = ui.horizontal(|ui| {
        let (icon, _) = ui.allocate_exact_size(egui::vec2(t.space_16, t.space_16), egui::Sense::hover());
        crate::icons::paint_ink(ui.painter(), icon, "briefcase", t.text_dim);
        ui.label(egui::RichText::new(text).size(t.font_label).color(t.text_dim));
    });
    crate::scenario::publish_target(handle, line.response.rect);
}

/// Anonymous usage statistics are allowed: the organization did not turn them off. The person's
/// choice still decides.
pub fn usage_statistics_allowed(app: &SolveApp) -> bool {
    app.policy.mandatory.usage_statistics != Some(false)
}

/// This computer's policy. The host reads it once at start; tests and the web app keep the default.
#[cfg(not(target_arch = "wasm32"))]
pub fn load() -> Policy {
    crate::managed_config::with_cached(load_local())
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn load_local() -> Policy {
    let file = std::env::var_os(FILE_ENV).and_then(|path| json_file(std::path::Path::new(&path)));
    system().or(file.unwrap_or_default())
}

/// The policy in the JSON file at `path`, at most [`MAX_FILE`] of it; None when it can't be read.
#[cfg(not(target_arch = "wasm32"))]
fn json_file(path: &std::path::Path) -> Option<Policy> {
    use std::io::Read;
    let mut text = String::new();
    std::fs::File::open(path).ok()?.take(MAX_FILE).read_to_string(&mut text).ok()?;
    Some(Policy::from_json(&text))
}

#[cfg(target_arch = "wasm32")]
pub fn load() -> Policy {
    Policy::default()
}

#[cfg(windows)]
fn system() -> Policy {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    let layer = |path: &str| {
        // Each hive's values are checked on their own, so an invalid machine value leaves the
        // user's; among valid values the machine's wins.
        [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER]
            .into_iter()
            .filter_map(|hive| RegKey::predef(hive).open_subkey(path).ok())
            .map(|key| {
                Layer::read(&|name| {
                    let number = key.get_value::<u32, _>(name).ok().map(Value::Number);
                    let text = || key.get_value::<String, _>(name).ok().map(Value::Text);
                    number.or_else(text).or_else(|| key.get_raw_value(name).ok().map(|_| Value::Other))
                })
            })
            .fold(Layer::default(), Layer::or)
    };
    Policy { mandatory: layer(KEY), recommended: layer(&format!(r"{KEY}\{RECOMMENDED}")), own: BTreeMap::new(), ..Policy::default() }
}

/// The managed preferences of [`MACOS_DOMAIN`]: the computer's, then the user's for the values
/// it leaves unset. A profile writes them as a property list; `plutil` (part of macOS) turns one
/// into JSON, so the app reads them without a parser of its own.
#[cfg(target_os = "macos")]
fn system() -> Policy {
    let computer = std::path::PathBuf::from(MACOS_MANAGED).join(format!("{MACOS_DOMAIN}.plist"));
    // The login name from the account database, not $USER: the environment is the person's to
    // change and must not pick another user's (looser) policy.
    let user = nix::unistd::User::from_uid(nix::unistd::getuid())
        .ok()
        .flatten()
        .map(|user| std::path::PathBuf::from(MACOS_MANAGED).join(user.name).join(format!("{MACOS_DOMAIN}.plist")));
    [Some(computer), user].into_iter().flatten().filter_map(|path| managed_plist(&path)).fold(Policy::default(), Policy::or)
}

/// One managed preferences file as a policy; None when there is none or it can't be read.
#[cfg(target_os = "macos")]
fn managed_plist(path: &std::path::Path) -> Option<Policy> {
    if !path.is_file() {
        return None;
    }
    let out = std::process::Command::new("/usr/bin/plutil")
        .args(["-convert", "json", "-o", "-", "--"])
        .arg(path)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.len() as u64 > MAX_FILE {
        log::warn!("policy: {} is not a readable property list; ignored", path.display());
        return None;
    }
    Some(Policy::from_json(&String::from_utf8_lossy(&out.stdout)))
}

/// [`SYSTEM_FILE`], unless anyone may write it.
#[cfg(all(unix, not(target_os = "macos")))]
fn system() -> Policy {
    system_file(std::path::Path::new(SYSTEM_FILE))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn system_file(path: &std::path::Path) -> Policy {
    use std::os::unix::fs::PermissionsExt as _;
    let Ok(meta) = std::fs::metadata(path) else { return Policy::default() };
    if meta.permissions().mode() & 0o002 != 0 {
        log::warn!("policy: {} may be written by anyone; ignored", path.display());
        return Policy::default();
    }
    json_file(path).unwrap_or_default()
}

#[cfg(not(any(windows, unix, target_arch = "wasm32")))]
fn system() -> Policy {
    Policy::default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(values: &[(&str, Value)]) -> Layer {
        Layer::read(&|name| values.iter().find(|(n, _)| *n == name).map(|(_, v)| v.clone()))
    }

    fn switch(on: bool) -> Option<Setting> {
        Some(Setting::Switch(on))
    }

    fn text(text: &str) -> Option<Setting> {
        Some(Setting::Text(text.into()))
    }

    /// The value `policy` gives `pref` in a layer with only that value.
    fn one(policy: &str, value: Value) -> Option<Setting> {
        let pref = LOCKS.iter().find(|lock| lock.policy == policy).map(|lock| lock.pref)?;
        layer(&[(policy, value)]).settings.get(pref).cloned()
    }

    #[test]
    fn managed_indicator_follows_locks_and_mandatory_override() {
        use serde_json::json;
        for values in [
            json!({"Recommended": {"Theme": "dark"}}),
            json!({"ConfigUrl": "https://example.org/config.json"}),
            json!({"ConfigSigningKey": "key"}),
            json!({"OrganizationName": "Example"}),
            json!({"CheckForUpdates": 0, "UpdateCheckInterval": 24,
                "UpdateFeedUrl": "https://example.org/latest.json", "UpdateMaxVersion": "1.0"}),
        ] {
            assert!(!Policy::from_json(&values.to_string()).show_managed_indicator(), "{values}");
        }
        for (key, value) in [
            ("Theme", json!("dark")),
            ("ThemeFile", json!("/etc/solidcraft/theme.json")),
            ("AllowCrashReports", json!(0)),
            ("AllowCrashReports", json!(1)),
            ("UsageStatistics", json!(0)),
        ] {
            let mut values = json!({key: value});
            assert!(Policy::from_json(&values.to_string()).show_managed_indicator(), "{values}");
            values[SHOW_MANAGED_INDICATOR] = json!(0);
            assert!(!Policy::from_json(&values.to_string()).show_managed_indicator(), "{values}");
        }
        assert!(Policy::from_json(r#"{"OrganizationName":"Example","ShowManagedIndicator":1}"#).show_managed_indicator());
        let local = Policy::from_json(r#"{"ShowManagedIndicator":0}"#);
        let remote = Policy::from_json(r#"{"ShowManagedIndicator":1,"Theme":"dark"}"#);
        assert!(!local.or(remote).show_managed_indicator());
        assert!(Policy::from_json(r#"{"Theme":"dark","Recommended":{"ShowManagedIndicator":0}}"#).show_managed_indicator());
        let document = crate::managed_config::resolve(br#"{"Policies":{"Theme":"dark","ShowManagedIndicator":0}}"#, false).unwrap();
        assert!(document.locks("theme"));
        assert!(!document.show_managed_indicator());
    }

    #[test]
    fn managed_indicator_hidden_keeps_locked_control_notice() {
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.policy = Policy::from_json(r#"{"SavedModelCompression":"smallest","ShowManagedIndicator":0}"#);
        h.frame();
        h.call("ui.prefs", serde_json::json!({"language":"en","open":"General"}));
        h.app.prefs_window.shell.filter = "Saved model compression".into();
        h.frames(5);
        assert!(h.app.policy.locks("saved_model_compression"));
        assert!(h.widget("Set by your organization").is_some());
        assert!(crate::scenario::rect_of("titlebar:managed").is_none());
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn managed_config_document_priority_and_failures() {
        use crate::managed_config::{refresh_with, resolve, validate};
        let local = Policy::from_json(r#"{"ConfigUrl":"https://example.org/solidcraft.json","DefaultUnits":"mm"}"#);
        let bytes = br#"{"Policies":{"DefaultUnits":"cm","CheckForUpdates":0,"ConfigUrl":"https://evil.example"},"Recommended":{"Theme":"light"},"Unknown":true}"#;
        validate(bytes, "", &local).unwrap();
        let document = resolve(bytes, false).unwrap();
        assert!(document.mandatory.config_url.is_none());
        let merged = local.clone().or(document);
        assert_eq!(merged.mandatory.settings.get("default_units"), Some(&Setting::Text("mm".into())));
        assert_eq!(merged.mandatory.check_for_updates(), Some(false));
        assert_eq!(merged.recommended.settings.get("theme"), Some(&Setting::Text("light".into())));
        assert!(refresh_with(local.clone(), &|_, _| Err("unreachable".into())).is_err());
        assert!(validate(&vec![b' '; document::MAX_DOCUMENT_BYTES + 1], "", &local).is_err());
        assert!(validate(b"{", "", &local).is_err());
        assert!(validate(br#"{"Policies":3}"#, "", &local).is_err());

        let (private, public) = solidcraft_engine::config_signing::keypair().unwrap();
        let signature = solidcraft_engine::config_signing::sign(bytes, &private).unwrap();
        let mut signed_local = local;
        signed_local.mandatory.config_signing_key = Some(public);
        validate(bytes, &signature, &signed_local).unwrap();
        let cache = crate::managed_config::identity(&signed_local).unwrap();
        let envelope = serde_json::to_vec(&(bytes.to_vec(), signature.clone())).unwrap();
        crate::managed_config::save(&cache, &envelope).unwrap();
        let cached = crate::managed_config::with_cached(signed_local.clone());
        assert_eq!(cached.mandatory.check_for_updates(), Some(false));
        let invalid_signature = refresh_with(signed_local.clone(), &|url, _| {
            Ok(if url.ends_with(document::SIGNATURE_SUFFIX) { vec![b'0'; 128] } else { bytes.to_vec() })
        });
        assert!(invalid_signature.is_err());
        assert_eq!(crate::managed_config::with_cached(signed_local.clone()), cached);
        assert!(refresh_with(signed_local.clone(), &|_, _| Err("unreachable".into())).is_err());
        assert_eq!(crate::managed_config::with_cached(signed_local.clone()), cached);
        std::fs::remove_file(cache).unwrap();

        assert!(validate(br#"{"Policies":{}}"#, &signature, &signed_local).is_err());
        // A key that is set but can't be used refuses the document, signed or not.
        for key in ["3", "4294967296", "1.5", "true", "null", "[]", "{}", r#""""#, r#""abc""#] {
            let set = Policy::from_json(&format!(r#"{{"ConfigUrl":"https://example.org/solidcraft.json","ConfigSigningKey":{key}}}"#));
            assert!(set.mandatory.config_signing_key.is_some(), "{key}");
            for signature in ["", signature.as_str()] {
                assert!(validate(bytes, signature, &set).is_err(), "{key}");
            }
            assert!(refresh_with(set, &|_, _| Ok(bytes.to_vec())).is_err(), "{key}");
        }
        // A failed refresh never produces a replacement for the last applied policy.
        let last_good = merged.clone();
        let result = refresh_with(signed_local, &|_, _| Err("unreachable".into()));
        let retained = result.unwrap_or(merged);
        assert_eq!(retained, last_good);
    }

    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn managed_config_theme_cached_file_requires_its_pin() {
        use sha2::{Digest, Sha256};
        let bytes = br##"{"format":"solidcraft-theme/1","name":"Managed","base":"dark","colors":{"panel":"#010203"}}"##;
        let hash = format!("{:x}", Sha256::digest(bytes));
        let path = crate::managed_fetch::cache_path("theme", &hash).unwrap();
        crate::managed_config::save(&path, bytes).unwrap();
        let doc = serde_json::json!({document::THEME_FILE: {document::URL: "https://example.org/theme.json", document::SHA256: hash}});
        let applied = crate::managed_config::resolve(&serde_json::to_vec(&doc).unwrap(), false).unwrap();
        assert_eq!(applied.mandatory.settings.get("theme_follow"), Some(&Setting::Text(path.to_string_lossy().into_owned())));
        let entry = doc.get(document::THEME_FILE).unwrap();
        assert!(crate::managed_config::asset_with(entry, "theme", true, &|_, _, _| Err("unreachable".into())).is_err());
        assert!(crate::managed_config::resolve(&serde_json::to_vec(&doc).unwrap(), false).is_ok(), "last good theme survives failed download");
        crate::managed_config::save(&path, b"tampered").unwrap();
        assert!(crate::managed_config::resolve(&serde_json::to_vec(&doc).unwrap(), false).is_err());
        std::fs::remove_file(&path).unwrap();
        assert!(crate::managed_config::resolve(&serde_json::to_vec(&doc).unwrap(), false).is_err());
    }

    #[test]
    fn recommendations_leave_unrelated_runtime_state_and_saved_preferences_alone() {
        let mut h = crate::scenario::Harness::new();
        h.app.policy = Policy::from_json(r#"{"Recommended":{"DefaultUnits":"in"}}"#);
        h.app.ui.layout = crate::ui_kit::LayoutMode::Docked;
        h.app.ui.dark = !h.app.ui.dark;
        let dark = h.app.ui.dark;
        let original = serde_json::to_value(&h.app.preferences).unwrap();
        enforce(&mut h.app);
        assert_eq!(h.app.preferences.default_units, "in");
        assert_eq!(h.app.ui.layout, crate::ui_kit::LayoutMode::Docked);
        assert_eq!(h.app.ui.dark, dark);
        let mut expected = original;
        expected.as_object_mut().unwrap().remove("default_units");
        assert_eq!(saved(&h.app), expected);
    }

    #[test]
    fn mandatory_policy_keeps_the_persons_default_valued_choice_when_saving() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.default_units = "mm".into();
        h.app.policy = Policy::from_json(r#"{"DefaultUnits":"ft","Recommended":{"DefaultUnits":"in"}}"#);
        enforce(&mut h.app);
        assert_eq!(h.app.preferences.default_units, "ft");
        assert_eq!(saved(&h.app)["default_units"], "mm");
    }

    #[test]
    fn recommended_defaults_respect_choices_mandatory_types_and_restart() {
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.policy = Policy::from_json(r#"{"recommended":{"DefaultUnits":"in","Language":17,"AiFeatures":0,"CheckForUpdates":0}}"#);
        let ai = h.app.preferences.ai_features;
        let updates = h.app.preferences.check_updates;
        enforce(&mut h.app);
        assert_eq!(h.app.preferences.default_units, "in");
        assert_eq!(h.app.preferences.language, crate::prefs::Prefs::default().language);
        assert_eq!(h.app.preferences.ai_features, ai);
        assert_eq!(h.app.preferences.check_updates, updates);
        assert!(!h.app.policy.locks("default_units"));
        let file = h.app.prefs();
        assert!(saved(&h.app).get("default_units").is_none());
        let mut other = crate::scenario::Harness::new();
        other.app.policy = Policy::from_json(r#"{"Recommended":{"DefaultUnits":"cm"}}"#);
        other.app.load_prefs(&file);
        assert_eq!(other.app.preferences.default_units, "cm");
        // An explicit choice equal to the built-in default still wins on restart.
        crate::prefs::set(&mut other.app, &serde_json::json!({"default_units":"mm"})).unwrap();
        let file = other.app.prefs();
        h.app.load_prefs(&file);
        assert_eq!(h.app.preferences.default_units, "mm");
        h.app.policy.mandatory = layer(&[("DefaultUnits", Value::Text("ft".into()))]);
        enforce(&mut h.app);
        assert_eq!(h.app.preferences.default_units, "ft");
        assert_eq!(saved(&h.app)["default_units"], "mm");
    }

    #[test]
    fn recommended_choices_follow_cancel_apply_and_held_saves() {
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.policy = Policy::from_json(r#"{"Recommended":{"DefaultUnits":"in"}}"#);
        enforce(&mut h.app);
        h.call("ui.prefs", serde_json::json!({"open":"Layout"}));
        h.call("ui.prefs", serde_json::json!({"default_units":"cm"}));
        enforce(&mut h.app);
        assert!(saved(&h.app).get("default_units").is_none());
        h.call("ui.prefs", serde_json::json!({"button":"cancel"}));
        assert_eq!(h.app.preferences.default_units, "in");
        assert!(!h.app.policy.chosen.contains("default_units"));
        assert!(saved(&h.app).get("default_units").is_none());
        h.app.policy.recommended = layer(&[("DefaultUnits", Value::Text("ft".into()))]);
        enforce(&mut h.app);
        assert_eq!(h.app.preferences.default_units, "ft");
        h.call("ui.prefs", serde_json::json!({"open":"Layout"}));
        h.call("ui.prefs", serde_json::json!({"default_units":"ft"}));
        h.call("ui.prefs", serde_json::json!({"button":"apply"}));
        h.call("ui.prefs", serde_json::json!({"default_units":"cm"}));
        h.call("ui.prefs", serde_json::json!({"button":"cancel"}));
        assert_eq!(saved(&h.app)["default_units"], "ft");
    }

    #[test]
    fn recommended_control_records_only_successful_explicit_choices() {
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.policy = Policy::from_json(r#"{"Recommended":{"DefaultUnits":"in"}}"#);
        enforce(&mut h.app);
        crate::prefs::control(&mut h.app, &serde_json::json!({})).unwrap();
        assert!(!h.app.policy.chosen.contains("default_units"));
        assert!(crate::prefs::control(&mut h.app, &serde_json::json!({"default_units":"invalid"})).is_err());
        assert!(!h.app.policy.chosen.contains("default_units"));
        crate::prefs::control(&mut h.app, &serde_json::json!({"default_units":"in"})).unwrap();
        assert_eq!(saved(&h.app)["default_units"], "in");
    }

    #[test]
    fn recommended_theme_omission_is_distinct_from_legacy_light() {
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.policy = Policy::from_json(r#"{"Recommended":{"Theme":"light"}}"#);
        enforce(&mut h.app);
        let file = h.app.prefs();
        assert!(saved(&h.app).get("theme").is_none());
        let mut other = crate::scenario::Harness::new();
        other.app.policy = Policy::from_json(r#"{"Recommended":{"Theme":"dark"}}"#);
        other.app.load_prefs(&file);
        assert_eq!(other.app.preferences.theme, "dark");
        other.app.load_prefs(r#"{"dark":false,"preferences":{}}"#);
        assert_eq!(other.app.preferences.theme, "light");
    }

    #[test]
    fn a_computer_without_policy_is_unmanaged() {
        assert_eq!(layer(&[]), Layer::default());
        assert_eq!(Policy::default().locked(), Vec::<&str>::new());
        for lock in LOCKS {
            assert!(!Policy::default().locks(lock.pref));
        }
        assert_eq!(Policy::from_json(""), Policy::default());
    }

    #[test]
    fn every_lock_names_a_preference_the_app_stores_and_can_set() {
        let mut p = crate::prefs::Prefs::default();
        let stored = serde_json::to_value(&p).unwrap_or_default();
        for lock in LOCKS {
            assert!(stored.get(lock.pref).is_some(), "{} is not a stored preference", lock.pref);
            let value = get(&p, lock.pref).unwrap_or_else(|| panic!("{} cannot be read", lock.pref));
            set(&mut p, lock.pref, &value);
            assert_eq!(get(&p, lock.pref), Some(value));
        }
        let names: Vec<_> = LOCKS.iter().map(|lock| lock.policy).collect();
        assert!(names.windows(2).all(|w| w[0] < w[1]), "LOCKS stay sorted by policy name");
    }

    #[test]
    fn each_switch_is_zero_or_one_and_anything_else_is_not_set() {
        for policy in [
            "AgentControl",
            "AiFeatures",
            "AiToolbarButton",
            CHECK_FOR_UPDATES,
            "ConnectAiApps",
            "ReopenDesigns",
            "ShowDiscordButton",
            "ShowDonateButton",
        ] {
            assert_eq!(one(policy, Value::Number(0)), switch(false), "{policy}");
            assert_eq!(one(policy, Value::Number(1)), switch(true), "{policy}");
            for hostile in [Value::Number(2), Value::Number(u32::MAX), Value::Text("0".into()), Value::Text("x".repeat(10_000))] {
                assert_eq!(one(policy, hostile), None, "{policy}");
            }
        }
        assert_eq!(layer(&[("SomethingElse", Value::Number(0))]), Layer::default());
    }

    #[test]
    fn default_units_take_one_of_the_apps_units_and_anything_else_is_not_set() {
        for unit in crate::prefs::UNITS {
            assert_eq!(one("DefaultUnits", Value::Text((*unit).into())), text(unit));
        }
        assert_eq!(one("DefaultUnits", Value::Text(" IN ".into())), text("in"), "case and spaces do not matter");
        for hostile in
            [Value::Text("inch".into()), Value::Text(String::new()), Value::Text("mm\0".into()), Value::Text("m".repeat(100_000)), Value::Number(1)]
        {
            assert_eq!(one("DefaultUnits", hostile), None);
        }
    }

    #[test]
    fn language_takes_system_or_a_language_the_app_has_and_anything_else_is_not_set() {
        assert_eq!(one("Language", Value::Text("System".into())), text(solidcraft_ui_text::SYSTEM));
        for locale in crate::i18n::LOCALES {
            assert_eq!(one("Language", Value::Text(locale.id.to_ascii_uppercase())), text(locale.id), "{}", locale.id);
        }
        for hostile in [
            Value::Text("xx".into()),
            Value::Text("de\u{202E}".into()),
            Value::Text(String::new()),
            Value::Text("d".repeat(100_000)),
            Value::Number(0),
        ] {
            assert_eq!(one("Language", hostile), None);
        }
    }

    #[test]
    fn the_turn_limit_is_zero_to_two_hundred_and_permissions_a_mode_and_anything_else_is_not_set() {
        for n in [0, 1, 24, MAX_TURN_LIMIT] {
            assert_eq!(one("AgentTurnLimit", Value::Number(n)), Some(Setting::Number(n)));
        }
        for hostile in [Value::Number(MAX_TURN_LIMIT + 1), Value::Number(u32::MAX), Value::Text("24".into())] {
            assert_eq!(one("AgentTurnLimit", hostile), None);
        }
        for (text, mode) in [("ask", "ask"), ("EDITS", "edits"), (" All ", "all")] {
            assert_eq!(one("AiPermissions", Value::Text(text.into())), self::text(mode), "{text}");
        }
        for hostile in [Value::Text("everything".into()), Value::Text(String::new()), Value::Text("a".repeat(100_000)), Value::Number(0)] {
            assert_eq!(one("AiPermissions", hostile), None);
        }
    }

    #[test]
    fn the_organizations_permissions_hold_for_every_agent_and_its_always_allowed_answers_wait() {
        use crate::agent_chat::agents::{Mode, always_allowed_in_force, mode_in_force, mode_shown};
        let mut app = SolveApp::new(Default::default(), Default::default());
        app.preferences.ai_permissions = Mode::Edits;
        app.preferences.agent_permissions.insert("codex".into(), Mode::All);
        app.preferences.agent_always_allow.insert("claude".into(), vec!["file.save".into()]);
        assert_eq!(mode_in_force(&app, "codex"), Mode::All, "without a policy an agent's own mode holds");
        assert!(always_allowed_in_force(&app, "claude", "file.save"));
        assert_eq!((mode_shown(&app, "codex"), mode_shown(&app, "claude")), (Some(Mode::All), None), "each agent's row shows its own choice");
        app.policy = Policy::from_json(r#"{"AiPermissions": "ask"}"#);
        enforce(&mut app);
        for agent in ["codex", "claude", "other"] {
            assert_eq!(mode_in_force(&app, agent), Mode::Ask, "{agent}");
            assert_eq!(mode_shown(&app, agent), Some(Mode::Ask), "{agent}'s locked row shows the organization's mode");
        }
        assert!(!always_allowed_in_force(&app, "claude", "file.save"), "an Always allowed answer doesn't apply");
        // Kept for when the policy goes.
        assert_eq!(app.preferences.agent_permissions.get("codex"), Some(&Mode::All));
        assert_eq!(app.preferences.agent_always_allow["claude"], ["file.save"]);
        assert_eq!(saved(&app)["ai_permissions"], serde_json::json!("edits"));
        assert_eq!(app.preferences.agent_chat_turn_limit, crate::agent_chat::gate::DEFAULT_TURN_LIMIT);
        app.policy = Policy::from_json(r#"{"AgentTurnLimit": 12, "AiFeatures": 0, "AgentControl": 0, "ConnectAiApps": 0, "AiToolbarButton": 0}"#);
        enforce(&mut app);
        let p = &app.preferences;
        assert_eq!(
            (p.agent_chat_turn_limit, p.ai_features, p.agent_control, p.connect_ai_apps, p.ai_toolbar_button),
            (12, false, false, false, false)
        );
        assert_eq!(saved(&app)["agent_chat_turn_limit"], serde_json::json!(0), "the person's own limit is saved");
    }

    #[test]
    fn a_feature_is_turned_off_only_by_a_mandatory_zero() {
        for (policy, feature) in ALLOWS {
            let off = Policy::from_json(&format!(r#"{{"{policy}": 0}}"#));
            assert!(!off.allows(feature) && off.managed(), "{policy}");
            assert_eq!(off.turned_off(), [*feature]);
            assert!(off.locked().is_empty(), "{policy} locks no preference");
            assert!(Policy::from_json(&format!(r#"{{"{policy}": 1}}"#)).allows(feature), "{policy}");
            for hostile in [r#"2"#, r#""0""#, r#"-1"#, r#"null"#] {
                let policy = Policy::from_json(&format!(r#"{{"{policy}": {hostile}}}"#));
                assert!(policy.allows(feature) && !policy.managed(), "{hostile}");
            }
            let recommended = Policy::from_json(&format!(r#"{{"Recommended": {{"{policy}": 0}}}}"#));
            assert!(recommended.allows(feature), "a recommended value turns nothing off");
            assert!(Policy::default().allows(feature));
        }
    }

    #[test]
    fn a_mandatory_value_locks_its_preference_and_a_recommended_one_does_not() {
        let policy = Policy::from_json(r#"{"CheckForUpdates": 0, "ShowDonateButton": 0, "Recommended": {"CheckForUpdates": 1}}"#);
        assert_eq!(policy.mandatory.check_for_updates(), Some(false));
        assert_eq!(policy.recommended.check_for_updates(), Some(true));
        assert_eq!(policy.locked(), ["check_updates", "show_donate_button"]);
        let recommended = Policy::from_json(r#"{"Recommended": {"CheckForUpdates": 0, "Language": "de"}}"#);
        assert_eq!(recommended.recommended.check_for_updates(), Some(false));
        assert!(!recommended.locks("check_updates"));
        assert!(!recommended.locks("language"));
    }

    #[test]
    fn a_hostile_policy_file_is_no_policy() {
        for text in [
            "[]",
            "null",
            "{",
            r#"{"CheckForUpdates": -1}"#,
            r#"{"CheckForUpdates": 1.5}"#,
            r#"{"CheckForUpdates": true}"#,
            r#"{"Recommended": 7}"#,
            r#"{"DefaultUnits": ["mm"]}"#,
            r#"{"Language": {"id": "de"}}"#,
        ] {
            assert_eq!(Policy::from_json(text), Policy::default(), "{text}");
        }
    }

    #[test]
    fn the_organization_name_is_one_clean_short_line_and_anything_else_is_not_set() {
        let name = |v: Value| layer(&[(ORGANIZATION_NAME, v)]).organization;
        assert_eq!(name(Value::Text("  ACME   Corp ".into())).as_deref(), Some("ACME Corp"));
        assert_eq!(name(Value::Text("Acme\r\nCorp\t\u{202E}Ltd\u{200B}".into())).as_deref(), Some("Acme Corp Ltd"));
        assert_eq!(name(Value::Text("x".repeat(100_000))).map(|n| n.chars().count()), Some(MAX_NAME));
        assert_eq!(name(Value::Text("é".repeat(70))).map(|n| n.chars().count()), Some(MAX_NAME), "cut by characters, not bytes");
        for nothing in [Value::Text(String::new()), Value::Text(" \n\u{200B} ".into()), Value::Number(1)] {
            assert_eq!(name(nothing), None);
        }
    }

    #[test]
    fn the_log_folder_is_a_full_path_on_one_line_and_anything_else_is_not_set() {
        let folder = |v: Value| layer(&[(LOG_FOLDER, v)]).log_folder;
        let full = if cfg!(windows) { r"C:\ProgramData\ACME\SolidCraft logs" } else { "/var/log/acme/solidcraft" };
        assert_eq!(folder(Value::Text(format!("  {full} "))).as_deref(), Some(std::path::Path::new(full)));
        for hostile in [
            Value::Text(String::new()),
            Value::Text("  ".into()),
            Value::Text("logs".into()),
            Value::Text("../logs".into()),
            Value::Text(format!("{full}\nother")),
            Value::Text(format!("{full}\u{0}")),
            Value::Text(format!("{full}{}", "x".repeat(MAX_LOG_FOLDER))),
            Value::Number(1),
        ] {
            assert_eq!(folder(hostile.clone()), None, "{hostile:?}");
        }
        let json = serde_json::json!({ LOG_FOLDER: full }).to_string();
        let set = Policy::from_json(&json);
        assert_eq!(set.log_folder(), Some(std::path::Path::new(full)));
        assert!(set.managed(), "a log folder alone makes the computer managed");
        assert_eq!(set.locked(), Vec::<&str>::new(), "it locks no preference");
        let recommended = serde_json::json!({ RECOMMENDED: { LOG_FOLDER: full } }).to_string();
        assert_eq!(Policy::from_json(&recommended).log_folder(), None, "only a mandatory value moves the log");
        let under = Policy::from_json(&json);
        assert_eq!(Policy::default().or(under).log_folder(), Some(std::path::Path::new(full)), "the user's value when the machine sets none");
    }

    #[test]
    fn a_log_folder_fills_in_each_variable_and_one_not_set_leaves_it_unset() {
        let (local, data) =
            if cfg!(windows) { (r"C:\Users\alice\AppData\Local", r"C:\ProgramData") } else { ("/home/alice/.local/share", "/var/lib") };
        let var = |name: &str| match name {
            "LOCALAPPDATA" => Some(local.to_owned()),
            "PROGRAMDATA" => Some(data.to_owned()),
            "USERNAME" => Some("alice".to_owned()),
            "BLANK" => Some("  ".to_owned()),
            _ => None,
        };
        let folder = |text: &str| log_folder_in(&Value::Text(text.into()), &var);
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(folder(&format!("%LOCALAPPDATA%{sep}ACME{sep}logs")), Some(std::path::PathBuf::from(format!("{local}{sep}ACME{sep}logs"))));
        assert_eq!(folder(&format!(" %PROGRAMDATA%{sep}logs{sep}%USERNAME% ")), Some(std::path::PathBuf::from(format!("{data}{sep}logs{sep}alice"))));
        for refused in [
            "%NOT_SET%/logs".to_owned(),
            format!("{data}{sep}%BLANK%"),
            format!("{data}{sep}100%"),
            format!("{data}{sep}%%"),
            format!("{data}{sep}%USERNAME%{sep}%"),
            format!("{data}{sep}a%b{sep}c%"),
            "%USERNAME%/logs".to_owned(),
            format!("%PROGRAMDATA%{sep}{}", "x".repeat(MAX_LOG_FOLDER)),
            "%".repeat(MAX_LOG_FOLDER),
        ] {
            assert_eq!(folder(&refused), None, "{refused}");
        }
        let long = format!("{data}{sep}%USERNAME%");
        let huge = |_: &str| Some("x".repeat(MAX_LOG_FOLDER));
        assert_eq!(log_folder_in(&Value::Text(long), &huge), None, "the filled-in path is held to the same length");
        let newline = |_: &str| Some("a\nb".to_owned());
        assert_eq!(log_folder_in(&Value::Text(format!("{data}{sep}%USERNAME%")), &newline), None, "a variable can't add a second line");
    }

    #[test]
    fn the_update_feed_is_one_https_url_without_credentials_and_anything_else_is_not_set() {
        let url = |v: Value| layer(&[(UPDATE_FEED_URL, v)]).update_feed_url;
        let good = "https://updates.example.org/solidcraft/latest.json";
        assert_eq!(url(Value::Text(good.into())).as_deref(), Some(good));
        assert_eq!(url(Value::Text(format!("  {good}\n"))).as_deref(), Some(good), "spaces around it do not matter");
        assert_eq!(url(Value::Text("HTTPS://updates.example.org:8443/a?b=c".into())).as_deref(), Some("HTTPS://updates.example.org:8443/a?b=c"));
        for valid in ["https://updates.example.org:65535/a", "https://[::1]:8443/a", "https://10.0.0.1/a", "https://updates.example.org:/a"] {
            assert_eq!(url(Value::Text(valid.into())).as_deref(), Some(valid), "{valid}");
        }
        assert_eq!(layer(&[]).update_feed_url, None, "unset stays unset");
        let long = format!("https://example.org/{}", "a".repeat(MAX_FEED_URL));
        for hostile in [
            Value::Text(String::new()),
            Value::Text("http://updates.example.org/latest.json".into()),
            Value::Text("ftp://updates.example.org/latest.json".into()),
            Value::Text("file:///etc/solidcraft/latest.json".into()),
            Value::Text("/updates/latest.json".into()),
            Value::Text("updates.example.org/latest.json".into()),
            Value::Text("//updates.example.org/latest.json".into()),
            Value::Text("https://".into()),
            Value::Text("https:///latest.json".into()),
            Value::Text("https://user:secret@updates.example.org/latest.json".into()),
            Value::Text("https://user@updates.example.org/latest.json".into()),
            Value::Text("https://updates.example.org/a b".into()),
            Value::Text("https://updates.example.org/a\nb".into()),
            Value::Text("https://updates.example.org\\a".into()),
            Value::Text("https://updates.example.org:abc/latest.json".into()),
            Value::Text("https://updates.example.org:99999/latest.json".into()),
            Value::Text("https://updates.example.org:80:90/latest.json".into()),
            Value::Text("https://[::1/latest.json".into()),
            Value::Text("https://[updates]/latest.json".into()),
            Value::Text("https://é".repeat(3000)),
            Value::Text(long),
            Value::Number(1),
        ] {
            assert_eq!(url(hostile.clone()), None, "{hostile:?}");
        }
        let exact = format!("https://example.org/{}", "a".repeat(MAX_FEED_URL - "https://example.org/".len()));
        assert_eq!(url(Value::Text(exact.clone())).as_deref(), Some(exact.as_str()), "2048 characters are allowed");
    }

    #[test]
    fn the_update_feed_is_read_from_the_policy_file_mandatory_only_and_marks_the_computer_managed() {
        let policy = Policy::from_json(r#"{"UpdateFeedUrl": "https://updates.example.org/latest.json"}"#);
        assert_eq!(policy.update_feed_url(), Some("https://updates.example.org/latest.json"));
        assert!(policy.managed());
        assert_eq!(policy.locked(), Vec::<&str>::new(), "it locks no preference");
        let recommended = Policy::from_json(r#"{"Recommended": {"UpdateFeedUrl": "https://updates.example.org/latest.json"}}"#);
        assert_eq!(recommended.update_feed_url(), None);
        for text in [r#"{"UpdateFeedUrl": "http://x.example/a"}"#, r#"{"UpdateFeedUrl": 1}"#, r#"{"UpdateFeedUrl": null}"#, "{}"] {
            assert_eq!(Policy::from_json(text).update_feed_url(), None, "{text}");
        }
        let machine = layer(&[(UPDATE_FEED_URL, Value::Text("https://machine.example.org/f".into()))]);
        let user = layer(&[(UPDATE_FEED_URL, Value::Text("https://user.example.org/f".into()))]);
        assert_eq!(machine.clone().or(user.clone()).update_feed_url.as_deref(), Some("https://machine.example.org/f"));
        let bad_machine = layer(&[(UPDATE_FEED_URL, Value::Text("http://machine.example.org/f".into()))]);
        assert_eq!(bad_machine.or(user).update_feed_url.as_deref(), Some("https://user.example.org/f"), "an invalid computer value is not set");
    }

    #[test]
    fn the_theme_file_is_one_line_path_and_anything_else_is_not_set() {
        assert_eq!(one(THEME_FILE, Value::Text(r"  C:\ProgramData\ACME\theme.json ".into())), text(r"C:\ProgramData\ACME\theme.json"));
        assert_eq!(one(THEME_FILE, Value::Text("/etc/solidcraft/acme-theme.json".into())), text("/etc/solidcraft/acme-theme.json"));
        for hostile in [
            Value::Text(String::new()),
            Value::Text("  ".into()),
            Value::Text("a\nb".into()),
            Value::Text("a\u{0}b".into()),
            Value::Text("\n/etc/solidcraft/theme.json\t".into()),
            Value::Text("/etc/solidcraft/theme.json\r\n".into()),
            Value::Text("x".repeat(5000)),
            Value::Number(1),
        ] {
            assert_eq!(one(THEME_FILE, hostile), None);
        }
    }

    #[test]
    fn the_settings_profile_is_one_line_absolute_path_and_anything_else_is_not_set() {
        let set = |value: Value| layer(&[(SETTINGS_PROFILE, value)]).settings_profiles.into_iter().next();
        let absolute = if cfg!(windows) { r"C:\ProgramData\ACME\profile.json" } else { "/etc/solidcraft/profile.json" };
        assert!(layer(&[]).settings_profiles.is_empty());
        assert_eq!(set(Value::Text(format!("  {absolute} "))).as_deref(), Some(absolute));
        let wide = format!("{}{}", if cfg!(windows) { r"C:\" } else { "/" }, "é".repeat(crate::theme_files::MAX_FOLLOW_PATH - 3));
        assert_eq!(set(Value::Text(wide.clone())).as_deref(), Some(wide.as_str()), "the limit counts characters, not bytes");
        for hostile in [
            Value::Text(String::new()),
            Value::Text("  ".into()),
            Value::Text("profile.json".into()),
            Value::Text("a\nb".into()),
            Value::Text("\n/etc/profile.json".into()),
            Value::Text(format!("/{}", "x".repeat(5000))),
            Value::Number(1),
        ] {
            assert_eq!(set(hostile), None);
        }
        assert!(Policy::from_json(&serde_json::json!({ "SettingsProfile": absolute }).to_string()).managed());
    }

    fn profile_file(dir: &std::path::Path, preferences: serde_json::Value) -> String {
        let path = dir.join("profile.json");
        let doc = serde_json::json!({"format": crate::settings_profiles::FORMAT, "name": "ACME", "preferences": preferences});
        std::fs::write(&path, doc.to_string()).unwrap();
        path.to_string_lossy().to_string()
    }

    /// A fresh directory of its own, removed when dropped (even when the test fails).
    struct Scratch(std::path::PathBuf);

    impl std::ops::Deref for Scratch {
        type Target = std::path::Path;
        fn deref(&self) -> &std::path::Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(name: &str) -> Scratch {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!("solidcraft-policy-{name}-{}-{unique}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    #[test]
    fn a_settings_profile_applies_at_first_start_and_the_person_may_change_it_after() {
        use serde_json::json;
        crate::i18n::install();
        let dir = scratch("profile-first");
        let path = profile_file(&dir, json!({"show_donate_button": false, "show_discord_button": false}));
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        assert!(h.app.preferences.show_donate_button && h.app.preferences.show_discord_button);
        h.app.policy = Policy::from_json(&json!({ "SettingsProfile": path }).to_string());
        apply_settings_profile(&mut h.app);
        assert!(!h.app.preferences.show_donate_button && !h.app.preferences.show_discord_button, "the profile's buttons are applied");
        assert!(h.app.policy.locked().is_empty(), "the profile locks nothing");
        assert!(h.app.policy.own.is_empty());
        // The person changes one; the next start has saved settings, so no profile applies again.
        h.app.preferences.show_donate_button = true;
        h.frames(2);
        assert!(h.app.preferences.show_donate_button, "a later change is the person's");
        let saved = h.app.prefs();
        let mut next = crate::scenario::Harness::new();
        next.app.policy = h.app.policy.clone();
        next.app.load_prefs(&saved);
        assert!(next.app.preferences.show_donate_button, "what the person changed is kept");
        assert!(!next.app.preferences.show_discord_button);
    }

    #[test]
    fn a_missing_or_invalid_settings_profile_changes_nothing() {
        use serde_json::json;
        crate::i18n::install();
        let dir = scratch("profile-invalid");
        let not_a_profile = dir.join("other.json");
        std::fs::write(&not_a_profile, r#"{"format":"solidcraft-theme/1","name":"x"}"#).unwrap();
        let garbage = dir.join("garbage.json");
        std::fs::write(&garbage, "not json {").unwrap();
        for path in [
            dir.join("missing.json").to_string_lossy().to_string(),
            not_a_profile.to_string_lossy().to_string(),
            garbage.to_string_lossy().to_string(),
            "relative/profile.json".to_string(),
        ] {
            let mut h = crate::scenario::Harness::new();
            let before = h.app.prefs();
            h.app.policy = Policy::from_json(&json!({ "SettingsProfile": path }).to_string());
            apply_settings_profile(&mut h.app);
            assert!(h.app.preferences.show_donate_button, "{path}");
            assert_eq!(h.app.prefs(), before, "{path}");
        }
        let mut h = crate::scenario::Harness::new();
        let before = h.app.prefs();
        apply_settings_profile(&mut h.app);
        assert_eq!(h.app.prefs(), before, "no policy, no change");
    }

    #[test]
    fn an_unusable_machine_profile_falls_back_to_the_users_valid_one() {
        use serde_json::json;
        crate::i18n::install();
        let dir = scratch("profile-fallback");
        let user = profile_file(&dir, json!({"show_donate_button": false}));
        let missing = dir.join("missing.json").to_string_lossy().to_string();
        let machine = layer(&[(SETTINGS_PROFILE, Value::Text(missing))]);
        let both = machine.or(layer(&[(SETTINGS_PROFILE, Value::Text(user.clone()))]));
        assert_eq!(both.settings_profiles.len(), 2, "the lower priority path stays a candidate");
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.policy.mandatory = both;
        assert!(h.app.preferences.show_donate_button);
        apply_settings_profile(&mut h.app);
        assert!(!h.app.preferences.show_donate_button, "the user's profile applied");
    }

    #[test]
    fn a_mandatory_policy_beats_the_settings_profile() {
        use serde_json::json;
        crate::i18n::install();
        let dir = scratch("profile-mandatory");
        let path = profile_file(&dir, json!({"show_donate_button": false, "show_discord_button": false}));
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.policy = Policy::from_json(&json!({ "SettingsProfile": path, "ShowDonateButton": 1 }).to_string());
        apply_settings_profile(&mut h.app);
        assert!(h.app.preferences.show_donate_button, "the policy's value wins");
        assert!(!h.app.preferences.show_discord_button, "the profile sets what no policy sets");
        assert!(h.app.policy.locks("show_donate_button") && !h.app.policy.locks("show_discord_button"));
    }

    #[test]
    fn any_mandatory_value_makes_the_computer_managed_and_a_recommended_one_does_not() {
        crate::i18n::install();
        let _language = solidcraft_ui_text::scope("en");
        assert!(!Policy::default().managed());
        assert_eq!(Policy::default().managed_by(), None);
        let named = Policy::from_json(r#"{"OrganizationName": "ACME"}"#);
        assert!(named.managed());
        assert_eq!(named.organization(), Some("ACME"));
        assert_eq!(named.managed_by().as_deref(), Some("Managed by ACME"));
        assert!(named.locked().is_empty(), "a name locks no setting");
        let unnamed = Policy::from_json(r#"{"ReopenDesigns": 0}"#);
        assert_eq!(unnamed.managed_by().as_deref(), Some("Managed by your organization"));
        let recommended = Policy::from_json(r#"{"Recommended": {"OrganizationName": "ACME", "CheckForUpdates": 0}}"#);
        assert!(!recommended.managed());
        assert_eq!(recommended.organization(), None);
    }

    #[test]
    fn an_invalid_machine_value_leaves_the_users_valid_one() {
        let machine = layer(&[(CHECK_FOR_UPDATES, Value::Number(2)), ("DefaultUnits", Value::Text("parsec".into()))]);
        let user = layer(&[(CHECK_FOR_UPDATES, Value::Number(0)), ("DefaultUnits", Value::Text("cm".into()))]);
        let both = machine.or(user);
        assert_eq!(both.check_for_updates(), Some(false));
        assert_eq!(both.settings.get("default_units").cloned(), text("cm"));
        let machine = layer(&[(CHECK_FOR_UPDATES, Value::Number(1))]);
        assert_eq!(machine.or(layer(&[(CHECK_FOR_UPDATES, Value::Number(0))])).check_for_updates(), Some(true), "a valid machine value wins");
    }

    #[test]
    fn the_registry_wins_over_the_policy_file_value_by_value() {
        let registry = Policy::from_json(r#"{"CheckForUpdates": 0}"#);
        let file = Policy::from_json(r#"{"CheckForUpdates": 1, "Language": "de", "Recommended": {"CheckForUpdates": 1}}"#);
        let both = registry.or(file);
        assert_eq!(both.mandatory.check_for_updates(), Some(false));
        assert_eq!(both.mandatory.settings.get("language").cloned(), text("de"), "the file still sets what the registry leaves");
        assert_eq!(both.recommended.check_for_updates(), Some(true));
    }

    /// The preferences file `app` would save, as JSON.
    fn saved(app: &SolveApp) -> serde_json::Value {
        serde_json::from_str::<serde_json::Value>(&app.prefs()).unwrap_or_default()["preferences"].clone()
    }

    #[test]
    fn a_policy_sets_its_settings_keeps_each_persons_choice_and_refuses_changes() {
        use egui::accesskit::{Role, Toggled};
        use serde_json::json;
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let p = &mut h.app.preferences;
        (p.language, p.default_units, p.reopen_designs, p.show_donate_button, p.show_discord_button) = ("de".into(), "mm".into(), true, true, false);
        h.app.policy =
            Policy::from_json(r#"{"Language": "en", "DefaultUnits": "IN", "ReopenDesigns": 0, "ShowDonateButton": 0, "ShowDiscordButton": 1}"#);
        h.frame();
        // In force: the organization's values, whatever the person chose.
        let p = &h.app.preferences;
        assert_eq!(
            (p.language.as_str(), p.default_units.as_str(), p.reopen_designs, p.show_donate_button, p.show_discord_button),
            ("en", "in", false, false, true)
        );
        assert_eq!(crate::links::title_bar(&h.app).map(|l| l.id).collect::<Vec<_>>(), ["discord"], "the policy hides Donate and shows Discord");
        // Saved: the person's own choices, back when the policy goes.
        let own = json!({"language": "de", "default_units": "mm", "reopen_designs": true, "show_donate_button": true, "show_discord_button": false});
        for (pref, value) in own.as_object().into_iter().flatten() {
            assert_eq!(&saved(&h.app)[pref], value, "{pref} is saved as the person chose it");
        }
        let mut after = crate::scenario::Harness::new();
        after.app.load_prefs(&h.app.prefs());
        assert_eq!(after.app.preferences.default_units, "mm", "without the policy the person's choice is back");
        assert_eq!(after.app.preferences.language, "de");
        // Loaded preferences are the person's choice, even one equal to the policy's value.
        let file = |units: &str, app: &SolveApp| {
            let mut file = serde_json::from_str::<serde_json::Value>(&app.prefs()).unwrap_or_default();
            file["preferences"]["default_units"] = json!(units);
            file.to_string()
        };
        let reload = file("in", &h.app);
        h.app.load_prefs(&reload);
        assert_eq!(saved(&h.app)["default_units"], json!("in"), "the reloaded choice replaces the kept one");
        assert_eq!(saved(&h.app)["language"], json!("de"));
        let reload = file("cm", &h.app);
        h.app.load_prefs(&reload);
        assert_eq!(h.app.preferences.default_units, "in", "the policy's value stays in force");
        assert_eq!(saved(&h.app)["default_units"], json!("cm"));
        // A load without preferences (another part of the file) keeps the person's choice.
        h.app.load_prefs(r#"{"dark":false}"#);
        assert_eq!(saved(&h.app)["default_units"], json!("cm"), "a load without preferences changes no kept choice");
        assert_eq!(h.app.preferences.default_units, "in");
        let reload = file("mm", &h.app);
        h.app.load_prefs(&reload);
        // The control channel reports the stored choices, the values in force, and refuses a change.
        let reply = h.call("ui.prefs", json!({"open": "General"}));
        assert_eq!(reply["result"]["default_units"], json!("mm"), "{reply}");
        assert_eq!(reply["result"]["policy"]["settings"]["default_units"], json!("in"), "{reply}");
        assert_eq!(
            reply["result"]["policy"]["locked"],
            json!(["default_units", "language", "reopen_designs", "show_discord_button", "show_donate_button"])
        );
        // Another value, the value in force included, is refused: only the stored choice goes back.
        for (pref, value) in
            [("default_units", json!("cm")), ("default_units", json!("in")), ("language", json!("fr")), ("show_donate_button", json!(false))]
        {
            let refused = h.call("ui.prefs", json!({ pref: value }));
            assert_eq!(refused["ok"], json!(false), "{pref}: {refused}");
            assert!(refused["error"].as_str().unwrap_or_default().contains("set by your organization's policy"), "{refused}");
        }
        assert_eq!(h.call("ui.prefs", json!({"default_units": "mm"}))["ok"], json!(true), "sending back what was read is no change");
        assert_eq!(h.app.preferences.default_units, "in");
        // Restore defaults on General keeps the organization's values and the person's choices.
        assert_eq!(h.call("ui.prefs", json!({"button": "defaults"}))["ok"], json!(true));
        assert_eq!((h.app.preferences.language.as_str(), h.app.preferences.show_donate_button), ("en", false));
        assert_eq!(saved(&h.app)["language"], json!("de"));
        assert_eq!(saved(&h.app)["show_donate_button"], json!(true));
        // Something else that changes a set preference (here the Discord pill's ×) is undone, and is
        // the person's new choice.
        h.app.preferences.show_discord_button = false;
        h.frame();
        assert!(h.app.preferences.show_discord_button);
        // Preferences shows each row greyed out with who set it.
        let _language = solidcraft_ui_text::scope("en");
        crate::prefs::reveal_preference(&mut h, "prefs:show_donate_button");
        let tree = h.output.accesskit_update.as_ref().expect("an accessibility tree");
        for (label, on) in [("Show Donate button", false), ("Show Discord button", true)] {
            let boxes: Vec<_> = tree.nodes.iter().filter(|(_, n)| n.role() == Role::CheckBox && n.label() == Some(label)).collect();
            assert_eq!(boxes.len(), 1, "{label}");
            assert!(boxes[0].1.is_disabled(), "{label} is locked");
            assert_eq!(boxes[0].1.toggled(), Some(if on { Toggled::True } else { Toggled::False }), "{label} shows the organization's value");
        }
        assert!(h.widget("Set by your organization").is_some(), "the rows say who set them");
    }

    #[test]
    fn interface_and_export_switches_are_set_by_the_policy_and_keep_each_persons_choice() {
        use egui::accesskit::{Role, Toggled};
        use serde_json::json;
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let p = &mut h.app.preferences;
        (p.ribbon_labels, p.status_bar, p.view_dxf_dashed) = (true, false, false);
        h.app.policy = Policy::from_json(r#"{"RibbonLabels": 0, "StatusBar": 1, "DxfDashedHiddenLines": 1}"#);
        h.frame();
        let p = &h.app.preferences;
        assert_eq!((p.ribbon_labels, p.status_bar, p.view_dxf_dashed), (false, true, true), "the organization's values are in force");
        for (pref, own) in [("ribbon_labels", true), ("status_bar", false), ("view_dxf_dashed", false)] {
            assert_eq!(saved(&h.app)[pref], json!(own), "{pref} is saved as the person chose it");
            let refused = h.call("ui.prefs", json!({ pref: !own }));
            assert_eq!(refused["ok"], json!(false), "{pref}: {refused}");
        }
        // The View-to-DXF dialog starts with the organization's choice and keeps it when another is clicked.
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
        h.app.start("file.export_view_dxf");
        h.frames(3);
        h.step(&json!({"click": {"handle": "dialog:dxf:omit"}})).unwrap();
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::ViewDxf { dashed: true, .. })));
        assert!(h.widget("Set by your organization").is_some(), "the export dialog says who set the choice");
        h.app.dialog = None;
        // Preferences shows the status bar row greyed out with who set it.
        let _language = solidcraft_ui_text::scope("en");
        h.call("ui.prefs", json!({"open": "Layout"}));
        h.frames(3);
        crate::prefs::reveal_preference(&mut h, "prefs:status_bar");
        let tree = h.output.accesskit_update.as_ref().expect("an accessibility tree");
        let boxes: Vec<_> = tree.nodes.iter().filter(|(_, n)| n.role() == Role::CheckBox && n.label() == Some("Status bar")).collect();
        assert_eq!(boxes.len(), 1);
        assert!(boxes[0].1.is_disabled(), "the status bar row is locked");
        assert_eq!(boxes[0].1.toggled(), Some(Toggled::True));
        assert!(h.widget("Set by your organization").is_some());
    }

    #[test]
    fn export_choices_are_set_by_the_policy_and_an_unknown_one_is_no_policy() {
        use serde_json::json;
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        let p = &mut h.app.preferences;
        (p.save_mesh_format, p.save_mesh_quality, p.view_dxf_zero) = ("stl".into(), "standard".into(), "target".into());
        h.app.policy = Policy::from_json(r#"{"MeshExportFormat": "3MF", "MeshExportQuality": " finest ", "DxfOrigin": "origin"}"#);
        h.frame();
        let p = &h.app.preferences;
        assert_eq!((p.save_mesh_format.as_str(), p.save_mesh_quality.as_str(), p.view_dxf_zero.as_str()), ("3mf", "finest", "origin"));
        for (pref, own, other) in
            [("save_mesh_format", "stl", "3mf-tagged"), ("save_mesh_quality", "standard", "fine"), ("view_dxf_zero", "target", "origin")]
        {
            assert_eq!(saved(&h.app)[pref], json!(own), "{pref} is saved as the person chose it");
            let refused = h.call("ui.prefs", json!({ pref: other }));
            assert_eq!(refused["ok"], json!(false), "{pref}: {refused}");
        }
        // Export STL… opens Save As Mesh with the organization's format, greyed out and noted.
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
        crate::dialogs_save_mesh::start_with_format(&mut h.app, "stl");
        h.frames(3);
        let Some(crate::dialogs::Kind::SaveMesh(k)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the Save As Mesh dialog is open") };
        assert_eq!((k.format, k.quality), (1, 2), "3MF at Finest");
        assert!(h.widget("Set by your organization").is_some(), "the dialog says who set the format");
        h.app.dialog = None;
        // The View-to-DXF dialog keeps the model origin when the camera target is clicked.
        h.app.start("file.export_view_dxf");
        h.frames(3);
        h.step(&json!({"click": {"handle": "dialog:dxf:zero_target"}})).unwrap();
        assert!(matches!(h.app.dialog.as_ref().map(|d| &d.kind), Some(crate::dialogs::Kind::ViewDxf { zero_origin: true, .. })));
        // A value none of the choices is no policy: nothing is locked.
        let policy = Policy::from_json(r#"{"MeshExportFormat": "obj", "MeshExportQuality": "", "DxfOrigin": "corner"}"#);
        assert!(policy.locked().is_empty() && !policy.managed(), "{:?}", policy.locked());
    }

    /// #19988: `SavedModelCompression` sets "Saved model compression" and locks it: the row says
    /// who set it, `ui.prefs` cannot change it, and the person's own choice stays saved.
    #[test]
    fn saved_model_compression_is_set_by_the_policy_and_keeps_the_persons_choice() {
        use crate::prefs::SavedModelCompression as Compression;
        use serde_json::json;
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.saved_model_compression = Compression::Fastest;
        h.app.policy = Policy::from_json(r#"{"SavedModelCompression": " Smallest "}"#);
        h.frame();
        assert!(h.app.policy.locks("saved_model_compression"));
        assert_eq!(h.app.preferences.saved_model_compression, Compression::Smallest);
        assert_eq!(saved(&h.app)["saved_model_compression"], json!("fastest"), "saved as the person chose it");
        let refused = h.call("ui.prefs", json!({"saved_model_compression": "balanced"}));
        assert_eq!(refused["ok"], json!(false), "{refused}");
        h.call("ui.prefs", json!({"language":"en","open":"General"}));
        h.app.prefs_window.shell.filter = "Saved model compression".into();
        h.frames(5);
        assert!(h.widget("Set by your organization").is_some(), "the row says who set it");
        // A word that is none of the three is no policy: nothing is locked.
        let policy = Policy::from_json(r#"{"SavedModelCompression": "9"}"#);
        assert!(policy.locked().is_empty() && !policy.managed(), "{:?}", policy.locked());
    }

    #[test]
    fn the_dxf_tolerance_is_set_by_the_policy_and_a_value_out_of_range_is_no_policy() {
        use serde_json::json;
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.view_dxf_tolerance = 0.1;
        h.app.policy = Policy::from_json(r#"{"DxfTolerance": " 0,005 "}"#);
        h.frame();
        assert_eq!(h.app.preferences.view_dxf_tolerance, 0.005);
        assert_eq!(saved(&h.app)["view_dxf_tolerance"], json!(0.1), "the tolerance is saved as the person chose it");
        let refused = h.call("ui.prefs", json!({"view_dxf_tolerance": 0.5}));
        assert_eq!(refused["ok"], json!(false), "{refused}");
        // The export dialog starts with the organization's tolerance, greyed out and noted.
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
        h.app.start("file.export_view_dxf");
        h.frames(3);
        let Some(crate::dialogs::Kind::ViewDxf { tolerance, .. }) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("the DXF dialog is open") };
        assert_eq!(*tolerance, 0.005);
        assert!(h.widget("Set by your organization").is_some(), "the dialog says who set the tolerance");
        // Another tolerance reaching the export is replaced by the organization's and not saved.
        h.app.services.pick_save = Some(Box::new(|_, _| Box::pin(std::future::ready(None))));
        crate::dialogs_view_dxf::run(&mut h.app, false, 0.5, false).unwrap();
        h.frame();
        assert_eq!(h.app.preferences.view_dxf_tolerance, 0.005);
        assert_eq!(saved(&h.app)["view_dxf_tolerance"], json!(0.1));
        // A number works as well as text: a macOS real, or a whole millimetre.
        for (json, mm) in [(r#"{"DxfTolerance": 0.02}"#, 0.02), (r#"{"DxfTolerance": 1}"#, 1.0), (r#"{"DxfTolerance": "0.001"}"#, 0.001)] {
            assert_eq!(Policy::from_json(json).mandatory.settings.get("view_dxf_tolerance"), Some(&Setting::Decimal(mm)), "{json}");
        }
        // Out of range, not a number or too long is no policy: nothing is locked.
        let long = format!("0.{}", "1".repeat(MAX_CHOICE));
        for hostile in [
            json!(0),
            json!(2),
            json!(0.0001),
            json!(-0.01),
            json!("0"),
            json!("1.5"),
            json!("abc"),
            json!("NaN"),
            json!("inf"),
            json!(""),
            json!(long),
        ] {
            let policy = Policy::from_json(&json!({"DxfTolerance": hostile}).to_string());
            assert!(policy.locked().is_empty() && !policy.managed(), "{hostile}: {:?}", policy.locked());
        }
    }

    #[test]
    fn the_workspace_layout_is_set_by_the_policy_and_the_layout_command_keeps_it() {
        use crate::ui_kit::LayoutMode;
        use egui::accesskit::Role;
        use serde_json::json;
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        (h.app.preferences.layout, h.app.ui.layout) = (LayoutMode::Floating, LayoutMode::Floating);
        h.app.policy = Policy::from_json(r#"{"Layout": " Compact "}"#);
        h.frame();
        assert_eq!((h.app.preferences.layout, h.app.ui.layout), (LayoutMode::Docked, LayoutMode::Docked), "the workspace is docked");
        assert_eq!(saved(&h.app)["layout"], json!("floating"), "the layout is saved as the person chose it");
        let refused = h.call("ui.prefs", json!({"layout": "compact"}));
        assert_eq!(refused["ok"], json!(false), "{refused}");
        // The toolbar's layout switch and an agent's view.layout leave the organization's layout.
        drop(h.app.run("view.layout", json!({"mode": "floating"})));
        h.frame();
        assert_eq!((h.app.preferences.layout, h.app.ui.layout), (LayoutMode::Docked, LayoutMode::Docked));
        // Preferences shows the Panel style greyed out with who set it.
        let _language = solidcraft_ui_text::scope("en");
        h.call("ui.prefs", json!({"open": "Layout"}));
        h.frames(3);
        let tree = h.output.accesskit_update.as_ref().expect("an accessibility tree");
        let compact: Vec<_> = tree.nodes.iter().filter(|(_, n)| n.role() == Role::Button && n.label() == Some("Compact")).collect();
        assert!(compact.iter().any(|(_, n)| n.is_disabled() && n.toggled() == Some(egui::accesskit::Toggled::True)), "{compact:?}");
        assert!(h.widget("Set by your organization").is_some());
        // A layout none of the choices is no policy.
        assert!(Policy::from_json(r#"{"Layout": "docked"}"#).locked().is_empty());
    }

    #[test]
    fn the_slicer_is_set_by_the_policy_from_send_to_slicer_and_open_in_easyprint() {
        use serde_json::json;
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.services.pick_program = Some(Box::new(|_| Box::pin(async { None })));
        h.app.preferences.send_slicer = "prusa".into();
        h.app.policy = Policy::from_json(r#"{"Slicer": " Orca "}"#);
        h.frame();
        assert_eq!(h.app.preferences.send_slicer, "orca");
        assert_eq!(saved(&h.app)["send_slicer"], json!("prusa"), "the slicer is saved as the person chose it");
        let refused = h.call("ui.prefs", json!({"send_slicer": "cura"}));
        assert_eq!(refused["ok"], json!(false), "{refused}");
        // Send to Slicer and Open in EasyPrint both start on the organization's slicer, greyed out and
        // noted; it stays when it is not installed, and sending keeps the person's own choice. On a
        // machine with installs of it, the dialog starts on one of them (`orca#<install>`).
        let installed: Vec<String> = solidcraft_engine::slicers::detect().into_iter().filter(|s| s.base_id() == "orca").map(|s| s.id).collect();
        let _language = solidcraft_ui_text::scope("en");
        h.app.run("solid.box", json!({"length": 40, "width": 30, "height": 10})).unwrap();
        for id in ["file.send_to_slicer", "file.open_in_easyprint"] {
            h.app.dialog = None;
            h.app.start(id);
            h.frames(3);
            let Some(crate::dialogs::Kind::SaveMesh(k)) = h.app.dialog.as_ref().map(|d| &d.kind) else { panic!("{id}: no dialog") };
            if installed.is_empty() {
                assert_eq!(k.slicer, "orca", "{id}");
            } else {
                assert!(installed.contains(&k.slicer), "{id}: {} is not one of {installed:?}", k.slicer);
            }
            assert!(h.widget("Set by your organization").is_some(), "{id}: the dialog says who set the slicer");
        }
        assert_eq!(saved(&h.app)["send_slicer"], json!("prusa"));
        // A slicer none of the choices is no policy, and the choices are the engine's slicers and EasyPrint.
        assert!(Policy::from_json(r#"{"Slicer": "custom"}"#).locked().is_empty());
        let known: Vec<_> = solidcraft_engine::slicers::ids().chain(["easyprint"]).collect();
        assert_eq!(SLICERS, known.as_slice());
    }

    #[test]
    fn the_theme_is_set_by_the_policy_and_cannot_be_imported_or_followed_over() {
        use serde_json::json;
        crate::i18n::install();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.preferences.theme = "light".into();
        h.app.ui.dark = false;
        h.app.policy = Policy::from_json(r#"{"Theme": " Nord "}"#);
        h.frame();
        assert_eq!(h.app.preferences.theme, "nord");
        assert!(h.app.ui.dark, "Nord is a dark theme");
        assert_eq!(saved(&h.app)["theme"], json!("light"), "the theme is saved as the person chose it");
        for refused in [
            h.call("ui.prefs", json!({"theme": "dark"})),
            h.call("ui.prefs", json!({"theme_import": {"format": crate::theme_files::FORMAT, "name": "ACME", "base": "light"}})),
            h.call("ui.prefs", json!({"theme_follow": "acme.json"})),
        ] {
            assert_eq!(refused["ok"], json!(false), "{refused}");
        }
        assert!(crate::prefs::import_theme(&mut h.app, &json!({"format": crate::theme_files::FORMAT, "name": "ACME", "base": "light"})).is_err());
        assert!(h.app.preferences.custom_themes.is_empty(), "nothing was imported");
        // The person's followed file, written back unchanged, is kept for when the policy goes.
        h.app.preferences.theme_follow = "acme.json".into();
        for echo in [json!({"theme": "light"}), json!({"theme": "light", "theme_follow": "acme.json"})] {
            let out = h.call("ui.prefs", echo);
            assert_eq!(out["ok"], json!(true), "{out}");
            assert_eq!(h.app.preferences.theme_follow, "acme.json", "{out}");
        }
        assert_eq!(h.call("ui.prefs", json!({"theme_follow": "other.json"}))["ok"], json!(false));
        assert_eq!(h.app.preferences.theme, "nord");
        // Preferences shows the theme greyed out with who set it.
        let _language = solidcraft_ui_text::scope("en");
        h.call("ui.prefs", json!({"open": "Appearance"}));
        h.frames(3);
        assert!(h.widget("Set by your organization").is_some());
        // Dark and Light are themes too; following the system or a theme that is not built in is no policy.
        let dark = Policy::from_json(r#"{"Theme": "DARK"}"#);
        assert_eq!(dark.mandatory.settings.get("theme"), Some(&Setting::Text("dark".into())));
        for hostile in ["system", "acme", ""] {
            assert!(Policy::from_json(&format!(r#"{{"Theme": "{hostile}"}}"#)).locked().is_empty(), "{hostile}");
        }
    }

    #[test]
    fn the_interface_font_is_set_by_the_policy_and_an_unknown_one_leaves_the_built_in_font() {
        use serde_json::json;
        crate::i18n::install();
        let family = solidcraft_engine::sketch::DEFAULT_FONT_FAMILY;
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.policy = Policy::from_json(&json!({ "InterfaceFont": format!(" {family} ") }).to_string());
        h.frames(2);
        assert_eq!(h.app.preferences.ui_font, family);
        assert_eq!(h.app.applied_ui_font, family, "the interface is drawn in the organization's font");
        assert_eq!(saved(&h.app)["ui_font"], json!(""), "the font is saved as the person chose it");
        let refused = h.call("ui.prefs", json!({"ui_font": "ACME Sans"}));
        assert_eq!(refused["ok"], json!(false), "{refused}");
        assert_eq!(h.app.preferences.ui_font, family);
        // Preferences shows the font greyed out with who set it.
        let _language = solidcraft_ui_text::scope("en");
        h.call("ui.prefs", json!({"open": "Appearance"}));
        h.frames(3);
        assert!(h.widget("Set by your organization").is_some());
        // A family the computer does not have still locks the choice; the built-in font shows.
        let unknown = Policy::from_json(r#"{"InterfaceFont": "ACME Sans 1290"}"#);
        assert!(unknown.locks("ui_font"));
        assert!(crate::fonts::ui_font("ACME Sans 1290").is_none());
        // Only a family name: no font file, nothing empty, nothing too long.
        let long = "x".repeat(MAX_CHOICE + 1);
        for hostile in ["", "  ", r"C:\Fonts\acme.ttf", "/usr/share/fonts/acme.ttf", "ACME\u{7}Sans", long.as_str()] {
            assert!(Policy::from_json(&json!({ "InterfaceFont": hostile }).to_string()).locked().is_empty(), "{hostile:?}");
        }
    }

    #[test]
    fn a_theme_file_policy_is_followed_and_cannot_be_stopped_or_changed() {
        use egui::Color32;
        use serde_json::json;
        use solidcraft_theme::Tokens;
        crate::i18n::install();
        let dir = std::env::temp_dir().join(format!("solidcraft-policy-theme-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("acme-theme.json");
        let path = file.to_string_lossy().to_string();
        let write = |panel: &str| {
            let text = format!(r##"{{"format":"solidcraft-theme/1","name":"ACME","base":"light","colors":{{"panel":"{panel}"}}}}"##);
            std::fs::write(&file, text).unwrap();
        };
        write("#203040");
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        // A file followed with --theme-file gives way to the organization's.
        let other = dir.join("own.json").to_string_lossy().to_string();
        std::fs::write(&other, r##"{"format":"solidcraft-theme/1","name":"Own","base":"dark","colors":{"panel":"#010203"}}"##).unwrap();
        crate::prefs::follow_theme_file_for_run(&mut h.app, &other).unwrap();
        h.app.policy = Policy::from_json(&json!({ "ThemeFile": path }).to_string());
        h.frames(2);
        assert!(h.app.prefs_window.follow.launch.is_none(), "the launch flag no longer applies");
        assert_eq!(h.app.preferences.theme_follow, path);
        assert_eq!(Tokens::get().panel, Color32::from_rgb(0x20, 0x30, 0x40), "the organization's colours are on");
        assert_eq!(saved(&h.app)["theme_follow"], json!(""), "the person's own choice is kept");

        // The control channel refuses another file, the organization's included: only the stored
        // choice goes back, and sending it back doesn't stop following.
        for value in [json!(other), json!(path)] {
            let refused = h.call("ui.prefs", json!({ "theme_follow": value }));
            assert_eq!(refused["ok"], json!(false), "{refused}");
            assert!(refused["error"].as_str().unwrap_or_default().contains("set by your organization's policy"), "{refused}");
        }
        let back = h.call("ui.prefs", json!({ "theme_follow": "" }));
        assert_eq!(back["ok"], json!(true), "sending back what was read is no change: {back}");
        assert_eq!(back["result"]["theme_followed"].as_str(), Some(path.as_str()), "{back}");
        // Picking a theme records the person's choice and keeps following the file.
        let picked = h.call("ui.prefs", json!({"theme": "dark"}));
        assert_eq!(picked["result"]["theme_followed"].as_str(), Some(path.as_str()), "{picked}");
        h.frames(2);
        assert_eq!(Tokens::get().panel, Color32::from_rgb(0x20, 0x30, 0x40));

        // The organization replaces the file: shown without a restart.
        write("#506070");
        h.frames(70);
        assert_eq!(Tokens::get().panel, Color32::from_rgb(0x50, 0x60, 0x70));
        // A missing file keeps the last good theme and says why.
        std::fs::remove_file(&file).unwrap();
        h.frames(70);
        assert_eq!(Tokens::get().panel, Color32::from_rgb(0x50, 0x60, 0x70));
        let out = h.call("ui.prefs", json!({}));
        assert!(out["result"]["theme_follow_error"].is_string(), "{out}");
        assert!(out["result"]["policy"]["locked"].as_array().is_some_and(|l| l.contains(&json!("theme_follow"))), "{out}");

        // Preferences shows the row greyed out with who set it.
        let _language = solidcraft_ui_text::scope("en");
        h.call("ui.prefs", json!({"open": "Appearance"}));
        h.frames(4);
        crate::prefs::reveal_preference(&mut h, "prefs:theme_follow_toggle");
        assert!(h.widget("Set by your organization").is_some(), "the row says who set it");
        let tree = h.output.accesskit_update.as_ref().expect("an accessibility tree");
        let boxes: Vec<_> =
            tree.nodes.iter().filter(|(_, n)| n.role() == egui::accesskit::Role::CheckBox && n.label() == Some("Follow a theme file")).collect();
        assert_eq!(boxes.len(), 1);
        assert!(boxes[0].1.is_disabled(), "the follow row is locked");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn without_a_policy_nothing_is_enforced_or_kept() {
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.default_units = "ft".into();
        h.app.preferences.show_donate_button = false;
        h.frame();
        assert_eq!(h.app.preferences.default_units, "ft");
        assert!(h.app.policy.own.is_empty());
        assert_eq!(saved(&h.app)["show_donate_button"], serde_json::json!(false));
        assert!(h.call("ui.prefs", serde_json::json!({"default_units": "cm"}))["ok"].as_bool().unwrap_or_default());
    }

    #[test]
    fn the_templates_offer_every_policy_the_app_reads() {
        let admx = include_str!(concat!(env!("OUT_DIR"), "/package-inputs/packaging/windows/policies/solidcraft.admx"));
        let adml = include_str!(concat!(env!("OUT_DIR"), "/package-inputs/packaging/windows/policies/en-US/solidcraft.adml"));
        for name in LOCKS.iter().map(|lock| lock.policy).chain(ALLOWS.iter().map(|(policy, _)| *policy)).chain([
            LOG_FOLDER,
            SHOW_MANAGED_INDICATOR,
            ORGANIZATION_NAME,
            USAGE_STATISTICS,
            UPDATE_CHECK_INTERVAL,
            UPDATE_FEED_URL,
            UPDATE_MAX_VERSION,
        ]) {
            assert!(admx.contains(&format!(r#"valueName="{name}""#)), "{name} is missing from solidcraft.admx");
            assert!(adml.contains(&format!(r#"<string id="{name}">"#)), "{name} is missing from solidcraft.adml");
        }
        for lock in LOCKS {
            if let Kind::Choice(ids) = lock.kind {
                for id in ids {
                    assert!(admx.contains(&format!("<string>{id}</string>")), "{} offers no {id}", lock.policy);
                }
            }
        }
        for unit in crate::prefs::UNITS {
            assert!(admx.contains(&format!("<string>{unit}</string>")), "DefaultUnits offers no {unit}");
        }
        solidcraft_look::install_tables();
        assert!(crate::theme_files::builtin().len() > 2, "the built-in themes are installed");
        for id in ["dark", "light"].into_iter().chain(crate::theme_files::builtin().iter().map(|t| t.id.as_str())) {
            assert!(admx.contains(&format!("<string>{id}</string>")), "Theme offers no {id}");
        }
    }

    #[test]
    fn the_update_check_interval_is_one_to_168_hours_and_anything_else_is_not_set() {
        let hours = |value: Value| layer(&[(UPDATE_CHECK_INTERVAL, value)]).update_check_hours();
        for n in [1, 6, 24, 167, 168] {
            assert_eq!(hours(Value::Number(n)), Some(n));
        }
        for hostile in [Value::Number(0), Value::Number(169), Value::Number(u32::MAX), Value::Text("6".into()), Value::Text(String::new())] {
            assert_eq!(hours(hostile), None);
        }
        // A negative number cannot be a REG_DWORD or a plain unsigned: the file reader drops it.
        assert_eq!(Policy::from_json(r#"{"UpdateCheckInterval": -5}"#).mandatory.update_check_hours(), None);
        assert_eq!(Policy::from_json(r#"{"UpdateCheckInterval": "6"}"#).mandatory.update_check_hours(), None);
        assert_eq!(Policy::from_json(r#"{"UpdateCheckInterval": 1.5}"#).mandatory.update_check_hours(), None);
        assert_eq!(Policy::from_json(r#"{"UpdateCheckInterval": 12}"#).mandatory.update_check_hours(), Some(12));
        assert_eq!(Policy::default().mandatory.update_check_hours(), None);
        assert!(Policy::from_json(r#"{"UpdateCheckInterval": 12}"#).managed());
        assert!(Policy::from_json(r#"{"UpdateCheckInterval": 12}"#).locked().is_empty(), "it locks no preference");
        let machine = layer(&[(UPDATE_CHECK_INTERVAL, Value::Number(500))]);
        let user = layer(&[(UPDATE_CHECK_INTERVAL, Value::Number(12))]);
        assert_eq!(machine.or(user).update_check_hours(), Some(12), "an invalid machine value leaves the user's");
    }

    #[test]
    fn usage_statistics_off_locks_the_preference_and_allowed_leaves_the_choice() {
        assert_eq!(layer(&[(USAGE_STATISTICS, Value::Number(0))]).usage_statistics, Some(false));
        assert_eq!(layer(&[(USAGE_STATISTICS, Value::Number(1))]).usage_statistics, Some(true));
        for hostile in [Value::Number(2), Value::Text("0".into())] {
            assert_eq!(layer(&[(USAGE_STATISTICS, hostile)]).usage_statistics, None);
        }
        let off = Policy::from_json(r#"{"UsageStatistics": 0}"#);
        assert!(off.locks("usage_statistics"));
        assert!(off.managed());
        let allowed = Policy::from_json(r#"{"UsageStatistics": 1}"#);
        assert!(!allowed.locks("usage_statistics"), "allowed leaves the person's choice");
        assert!(allowed.managed());
        let both = Policy::from_json(r#"{"UsageStatistics": 0, "CheckForUpdates": 1}"#);
        assert_eq!(both.locked(), ["check_updates", "usage_statistics"]);
        assert!(!Policy::from_json(r#"{"Recommended": {"UsageStatistics": 0}}"#).locks("usage_statistics"));
    }

    #[test]
    fn a_policy_file_anyone_may_write_is_no_policy() {
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let dir = std::env::temp_dir().join(format!("solidcraft-policy-file-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let path = dir.join("policy.json");
            std::fs::write(&path, r#"{"UsageStatistics": 0}"#).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert!(system_file(&path).locks("usage_statistics"));
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666)).unwrap();
            assert_eq!(system_file(&path), Policy::default());
            assert_eq!(system_file(&dir.join("missing.json")), Policy::default());
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn the_shipped_templates_name_the_values_the_app_reads() {
        let linux = Policy::from_json(include_str!(concat!(env!("OUT_DIR"), "/package-inputs/packaging/linux/policies/policy.json")));
        assert_eq!(linux.locked(), ["check_updates", "usage_statistics"]);
        assert_eq!(linux.organization(), Some("Example Corp"));
        assert_eq!(linux.update_feed_url(), Some("https://updates.example.org/solidcraft/latest.json"));
        let admx = include_str!(concat!(env!("OUT_DIR"), "/package-inputs/packaging/windows/policies/solidcraft.admx"));
        let mobileconfig = include_str!(concat!(env!("OUT_DIR"), "/package-inputs/packaging/macos/policies/solidcraft.mobileconfig"));
        for name in [CHECK_FOR_UPDATES, USAGE_STATISTICS, UPDATE_CHECK_INTERVAL, ORGANIZATION_NAME, UPDATE_FEED_URL] {
            assert!(admx.contains(&format!("valueName=\"{name}\"")), "{name} in the ADMX");
            assert!(mobileconfig.contains(&format!("<key>{name}</key>")), "{name} in the profile");
        }
        assert!(mobileconfig.contains(&format!("<string>{MACOS_DOMAIN}</string>")));
    }
}

/// The names in the managed configuration document (#32279): one https document an administrator
/// names with the local policy [`document::CONFIG_URL`]. The document's keys are the policy value
/// names above, so a value means the same thing in the registry, a configuration profile,
/// `policy.json` and the document; this module adds only the names the document needs beyond them.
pub mod document {
    /// Local policy only: the https URL of the configuration document. Never read from the
    /// document itself or from preferences.
    pub const CONFIG_URL: &str = "ConfigUrl";
    /// Local policy only: the public key the document must be signed with. Without it a document is
    /// read unsigned; with it a document without a valid signature is refused.
    pub const CONFIG_SIGNING_KEY: &str = "ConfigSigningKey";
    /// The signature is a separate file at the document's URL with this suffix, over the
    /// document's exact bytes, so no re-encoding of the document can change what was signed.
    pub const SIGNATURE_SUFFIX: &str = ".sig";
    /// The document's object of mandatory values: policy value names to values, as under
    /// [`super::KEY`]. Update rules are ordinary values here (`UpdateCheckInterval`,
    /// `UpdateFeedUrl`, `UpdateMaxVersion`).
    pub const POLICIES: &str = "Policies";
    /// The document's object of recommended values, with the names used under
    /// [`super::RECOMMENDED`].
    pub const RECOMMENDED: &str = super::RECOMMENDED;
    /// The settings profile: an object inline, or a [`URL`] and [`SHA256`].
    pub const SETTINGS_PROFILE: &str = super::SETTINGS_PROFILE;
    /// A theme file by [`URL`] and [`SHA256`]; a built-in theme is the `Theme` value in
    /// [`POLICIES`] or [`RECOMMENDED`].
    pub const THEME_FILE: &str = super::THEME_FILE;
    /// The custom view navigator (#32280): [`URL`], [`SHA256`], [`BODY`] and [`TEXTURE`].
    pub const VIEW_NAVIGATOR: &str = "ViewNavigator";
    /// The plugins to install (#32281): a list of [`ID`], [`VERSION`], [`URL`] and [`SHA256`].
    pub const PLUGINS: &str = "Plugins";
    /// An https URL, in an entry above.
    pub const URL: &str = "Url";
    /// The lowercase hex SHA-256 of the file at [`URL`]; a file that does not match is refused.
    pub const SHA256: &str = "Sha256";
    /// The body of the view navigator's design to show.
    pub const BODY: &str = "Body";
    /// The texture of the view navigator's body.
    pub const TEXTURE: &str = "Texture";
    /// A plugin's id.
    pub const ID: &str = "Id";
    /// A plugin's exact version.
    pub const VERSION: &str = "Version";
    /// The largest document, theme, navigator design or plugin read from a URL, in bytes, unless a
    /// kind of file sets its own smaller limit.
    pub const MAX_DOCUMENT_BYTES: usize = 256 * 1024;
}

#[cfg(test)]
mod update_max_version_tests {
    #[test]
    fn update_max_version_windows_support_starts_at_0_70() {
        let admx = include_str!("../../../packaging/windows/policies/solidcraft.admx");
        let policy = admx.split("<policy name=\"UpdateMaxVersion\"").nth(1).unwrap().split("</policy>").next().unwrap();
        assert!(policy.contains("SUPPORTED_SolidCraft_0_70"));
        let adml = include_str!("../../../packaging/windows/policies/en-US/solidcraft.adml");
        assert!(adml.contains("id=\"SUPPORTED_SolidCraft_0_70\">SolidCraft 0.70 or later"));
    }

    #[test]
    fn update_max_version_is_mandatory_and_invalid_values_are_unset() {
        use super::Policy;
        let policy = Policy::from_json(r#"{"UpdateMaxVersion":"2.0.0"}"#);
        assert_eq!(policy.update_max_version().unwrap().to_string(), "2.0.0");
        let padded = Policy::from_json(r#"{"UpdateMaxVersion":" 2.0.0 "}"#);
        assert_eq!(padded.update_max_version().unwrap().to_string(), "2.0.0");
        assert!(policy.managed_by().is_some());
        for text in [r#"{"UpdateMaxVersion":"bad"}"#, r#"{"UpdateMaxVersion":2}"#, r#"{"Recommended":{"UpdateMaxVersion":"2.0.0"}}"#, "{}"] {
            assert!(Policy::from_json(text).update_max_version().is_none());
        }
    }
}
