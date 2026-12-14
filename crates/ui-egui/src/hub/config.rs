//! The hub's settings as the preferences keep them: the projects the user added, each with the
//! data source it reads and that source's settings, and how often projects are synchronised.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// One project of the hub: a name, the kind of data source it reads ([`super::source::TYPES`]),
/// and that source's settings (a folder, an address). Secrets (tokens, passwords) are never here:
/// a source keeps them in the system keychain under the project's id.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectConfig {
    /// Stable for the project's life, unique in the hub.
    pub id: String,
    pub name: String,
    /// The data source's type id (`folder`).
    pub source: String,
    pub settings: BTreeMap<String, String>,
    /// This project's own synchronisation; `None` follows the hub's.
    pub sync: Option<SyncMode>,
}

impl ProjectConfig {
    /// The setting `key`, empty when it is not set.
    pub fn setting(&self, key: &str) -> &str {
        self.settings.get(key).map_or("", String::as_str)
    }

    /// The synchronisation this project uses, its own or the hub's.
    pub fn sync_mode(&self, hub: SyncMode) -> SyncMode {
        self.sync.unwrap_or(hub)
    }
}

/// How a project is synchronised: when the user asks, or on its own every so often. For a folder,
/// synchronising reads the folder again; for the Workshop, it fetches its listing again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncMode {
    #[default]
    Manual,
    Auto(Every),
}

impl<'de> Deserialize<'de> for SyncMode {
    /// A value this version does not know reads as Manual, so a newer setting never stops the
    /// preferences from loading.
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = serde_json::Value::deserialize(d)?;
        let auto = v.get("auto").and_then(serde_json::Value::as_str).and_then(Every::from_id);
        Ok(auto.map_or(SyncMode::Manual, SyncMode::Auto))
    }
}

impl SyncMode {
    /// The mode as commands spell it: `manual`, or the frequency's id for an automatic one.
    pub fn id(self) -> &'static str {
        match self {
            SyncMode::Manual => "manual",
            SyncMode::Auto(every) => every.id(),
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        if id == "manual" { Some(SyncMode::Manual) } else { Every::from_id(id).map(SyncMode::Auto) }
    }

    /// Seconds between two automatic synchronisations; `None` for a manual one.
    pub fn seconds(self) -> Option<f64> {
        match self {
            SyncMode::Manual => None,
            SyncMode::Auto(every) => Some(every.seconds()),
        }
    }
}

/// How often an automatic synchronisation runs: a few choices, not any number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Every {
    #[serde(rename = "15s")]
    Seconds15,
    #[serde(rename = "30s")]
    Seconds30,
    #[default]
    #[serde(rename = "1m")]
    Minute1,
    #[serde(rename = "5m")]
    Minutes5,
    #[serde(rename = "15m")]
    Minutes15,
    #[serde(rename = "1h")]
    Hour1,
}

impl Every {
    pub const ALL: [Every; 6] = [Every::Seconds15, Every::Seconds30, Every::Minute1, Every::Minutes5, Every::Minutes15, Every::Hour1];

    pub fn id(self) -> &'static str {
        match self {
            Every::Seconds15 => "15s",
            Every::Seconds30 => "30s",
            Every::Minute1 => "1m",
            Every::Minutes5 => "5m",
            Every::Minutes15 => "15m",
            Every::Hour1 => "1h",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|e| e.id() == id)
    }

    pub fn seconds(self) -> f64 {
        match self {
            Every::Seconds15 => 15.0,
            Every::Seconds30 => 30.0,
            Every::Minute1 => 60.0,
            Every::Minutes5 => 300.0,
            Every::Minutes15 => 900.0,
            Every::Hour1 => 3600.0,
        }
    }

    /// The frequency in words.
    pub fn label(self) -> &'static str {
        match self {
            Every::Seconds15 => tr!("hub.every_15s"),
            Every::Seconds30 => tr!("hub.every_30s"),
            Every::Minute1 => tr!("hub.every_1m"),
            Every::Minutes5 => tr!("hub.every_5m"),
            Every::Minutes15 => tr!("hub.every_15m"),
            Every::Hour1 => tr!("hub.every_1h"),
        }
    }
}

/// A project id no project of `taken` has.
pub fn fresh_id(taken: &[ProjectConfig]) -> String {
    fresh_id_beside(taken, &[])
}

/// A project id no project of `taken` has, nor any the hub still shows (`live`): a project removed
/// and another added before the hub reloads must not be taken for the one removed.
pub fn fresh_id_beside(taken: &[ProjectConfig], live: &[&str]) -> String {
    let mut n = taken.len() + 1;
    loop {
        let id = format!("p{n}");
        if taken.iter().all(|p| p.id != id) && !live.contains(&id.as_str()) {
            return id;
        }
        n += 1;
    }
}

/// Give every project an id of its own: one saved without an id, or with another's, gets a fresh
/// one; ids already unique are kept.
pub fn repair_ids(projects: &mut [ProjectConfig]) {
    let mut seen = std::collections::BTreeSet::new();
    for i in 0..projects.len() {
        if projects[i].id.trim().is_empty() || !seen.insert(projects[i].id.clone()) {
            let id = fresh_id(projects);
            seen.insert(id.clone());
            projects[i].id = id;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sync_mode_round_trips_and_an_unknown_one_reads_as_manual() {
        for mode in [SyncMode::Manual, SyncMode::Auto(Every::Seconds15), SyncMode::Auto(Every::Hour1)] {
            let text = serde_json::to_string(&mode).unwrap();
            assert_eq!(serde_json::from_str::<SyncMode>(&text).unwrap(), mode, "{text}");
            assert_eq!(SyncMode::from_id(mode.id()), Some(mode));
        }
        assert_eq!(serde_json::from_str::<SyncMode>(r#"{"auto":"2d"}"#).unwrap(), SyncMode::Manual);
        assert_eq!(serde_json::from_str::<SyncMode>(r#"42"#).unwrap(), SyncMode::Manual);
        assert_eq!(SyncMode::Auto(Every::Minutes5).seconds(), Some(300.0));
    }

    #[test]
    fn a_project_follows_the_hub_unless_it_has_its_own_mode() {
        let mut project = ProjectConfig { id: "p1".into(), source: "folder".into(), ..Default::default() };
        let hub = SyncMode::Auto(Every::Minute1);
        assert_eq!(project.sync_mode(hub), hub);
        project.sync = Some(SyncMode::Manual);
        assert_eq!(project.sync_mode(hub), SyncMode::Manual);
        assert_eq!(fresh_id(&[project]), "p2");
    }
}
