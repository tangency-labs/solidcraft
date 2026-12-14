//! Layer 3, the session (docs/docking-protocol.md, Session): the handshake that agrees the
//! features, liveness, and the ways a session ends. The desktop has no token: the channel is
//! inherited by the guest process alone.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::envelope::Failure;
use crate::protocol::{AdapterId, Part, Size, ToolSet};

/// The protocol this crate speaks. A host refuses a guest of another (`session.protocol`).
pub const PROTOCOL: u32 = 2;

/// The guest's first message, a request; the host's answer starts the session.
pub const HELLO: &str = "session.hello";
/// The host asks the guest to end; it answers, then exits.
pub const CLOSE: &str = "session.close";
/// Either side asks the other to answer at once.
pub const PING: &str = "session.ping";
/// The guest closes by itself.
pub const GOODBYE: &str = "session.goodbye";
/// What was wrong, for the log; the sender then closes the channel.
pub const ERROR: &str = "session.error";

/// The host refuses a guest of another protocol.
pub const REFUSED_PROTOCOL: &str = "session.protocol";
/// The host refuses a guest whose `core` is missing or of another version.
pub const REFUSED_CORE: &str = "session.core";

/// Features by name, each at the highest version a side speaks (or, agreed, the lower of the two).
pub type Features = BTreeMap<String, u32>;

/// Feature `core`: the envelope and the session. Required on both sides, at the same version.
pub const CORE: (&str, u32) = ("core", 2);

/// Who an app is: `id` its lowercase identifier (which prefixes its tools), `name` what a person
/// reads, `version` its release.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppInfo {
    pub id: String,
    pub name: String,
    pub version: String,
}

impl AppInfo {
    /// The app called `name` at release `version`; its id is the name's letters and digits in
    /// lower case (`"FieldCraft"`: `"fieldcraft"`).
    pub fn new(name: &str, version: &str) -> Self {
        let id = name.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect();
        Self { id, name: name.to_owned(), version: version.to_owned() }
    }
}

impl std::fmt::Display for AppInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.name, self.version)
    }
}

/// `session.hello`'s params. `tool_sets` and `parts` come with features `tool_sets` and
/// `surfaces`, and are present only when the guest lists them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: u32,
    pub app: AppInfo,
    pub features: Features,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_sets: Option<Vec<ToolSet>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parts: Option<Vec<Part>>,
}

/// `session.hello`'s answer: the host, the agreed features, and what the guest needs before its
/// first frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Welcome {
    pub app: AppInfo,
    pub features: Features,
    pub display: Display,
}

/// The panel as the guest first draws it. `adapter` is the GPU the host draws on, on the desktop.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Display {
    pub size: Size,
    pub scale: f32,
    pub dark: bool,
    pub shown: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter: Option<AdapterId>,
}

/// Why a guest closed by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reason {
    /// The user closed it from inside.
    Closed,
    /// It is about to stop on an error it caught.
    Crashed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Goodbye {
    pub reason: Reason,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionError {
    pub message: String,
}

/// The params or result `{}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Empty {}

/// The features both sides list, each at the lower of the two versions.
pub fn agree(ours: &Features, theirs: &Features) -> Features {
    ours.iter().filter_map(|(name, version)| theirs.get(name).map(|their| (name.clone(), (*version).min(*their)))).collect()
}

/// The host's check of a guest's hello against the features it speaks itself: the agreed features,
/// or why it refuses the guest.
pub fn accept(hello: &Hello, ours: &Features) -> Result<Features, Failure> {
    if hello.protocol != PROTOCOL {
        return Err(Failure::refused(REFUSED_PROTOCOL, format!("the guest speaks protocol {}, this host {PROTOCOL}", hello.protocol)));
    }
    let core = |features: &Features| features.get(CORE.0).copied();
    if core(&hello.features).is_none() || core(&hello.features) != core(ours) {
        return Err(Failure::refused(REFUSED_CORE, format!("the guest speaks core {:?}, this host {:?}", core(&hello.features), core(ours))));
    }
    Ok(agree(ours, &hello.features))
}

/// Whether `features` holds `feature` at its version or a later one.
pub fn speaks(features: &Features, feature: (&str, u32)) -> bool {
    features.get(feature.0).is_some_and(|version| *version >= feature.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn features(list: &[(&str, u32)]) -> Features {
        list.iter().map(|(name, version)| ((*name).to_owned(), *version)).collect()
    }

    fn hello(protocol: u32, list: &[(&str, u32)]) -> Hello {
        let app = AppInfo { id: "fieldcraft".into(), name: "FieldCraft".into(), version: "0.10.1".into() };
        Hello { protocol, app, features: features(list), tool_sets: None, parts: None }
    }

    /// Each feature both list, at the lower version; one only one side lists is off.
    #[test]
    fn the_agreed_features_are_the_common_ones_at_the_lower_version() {
        let ours = features(&[("core", 2), ("document", 2), ("view", 1), ("look", 1)]);
        let agreed = accept(&hello(2, &[("core", 2), ("document", 1), ("view", 3), ("undock", 1)]), &ours).expect("accepted");
        assert_eq!(agreed, features(&[("core", 2), ("document", 1), ("view", 1)]));
    }

    /// Another protocol, or a `core` missing or of another version, is refused with its code.
    #[test]
    fn another_protocol_or_core_is_refused() {
        let ours = features(&[("core", 2)]);
        assert_eq!(accept(&hello(1, &[("core", 2)]), &ours).map_err(|f| f.code), Err(REFUSED_PROTOCOL.to_owned()));
        assert_eq!(accept(&hello(2, &[]), &ours).map_err(|f| f.code), Err(REFUSED_CORE.to_owned()));
        assert_eq!(accept(&hello(2, &[("core", 3)]), &ours).map_err(|f| f.code), Err(REFUSED_CORE.to_owned()));
    }
}
