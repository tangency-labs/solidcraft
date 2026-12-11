//! Declarations and consent records for installed programs. These are not shell commands.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Program {
    pub name: String,
    /// OS keys: linux, windows, macos, freebsd. Values are executable basenames on PATH.
    pub path_names: BTreeMap<String, Vec<String>>,
    /// Absolute candidate executable paths by OS. No directory recursion.
    pub install_paths: BTreeMap<String, Vec<String>>,
    pub environment: Option<String>,
    /// After explicit approval only. Output must be JSON with a string `version`.
    pub version_args: Option<Vec<String>>,
}
impl Program {
    pub fn validate(&self) -> bool {
        (!self.path_names.is_empty() || !self.install_paths.is_empty() || self.environment.is_some())
            && super::valid_id(&self.name)
            && self.path_names.len() <= 4
            && self.install_paths.len() <= 4
            && self.path_names.iter().chain(&self.install_paths).all(|(os, names)| {
                ["linux", "windows", "macos", "freebsd"].contains(&os.as_str())
                    && names.len() <= 16
                    && names.iter().all(|s| !s.contains('\0') && s.len() <= 4096)
            })
            && self.path_names.values().flatten().all(|s| !s.is_empty() && !s.contains(['/', '\\']))
            && self.install_paths.iter().all(|(os, paths)| {
                paths.iter().all(|s| {
                    if os == "windows" {
                        s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                            && s.as_bytes().get(1) == Some(&b':')
                            && s.as_bytes().get(2).is_some_and(|c| matches!(c, b'/' | b'\\'))
                    } else {
                        s.starts_with('/')
                    }
                })
            })
            && self
                .environment
                .as_ref()
                .is_none_or(|s| !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_'))
            && self.version_args.as_ref().is_none_or(|args| valid_args(args))
    }
}
pub fn valid_args(args: &[String]) -> bool {
    args.len() <= 64 && args.iter().all(|a| a.len() <= 4096 && !a.contains('\0')) && args.iter().map(String::len).sum::<usize>() <= 65536
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub identity: Option<Identity>,
}
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
pub struct Identity {
    pub size: u64,
    pub modified_ns: u128,
    pub sha256: String,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Output {
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub folder: String,
}
#[derive(Clone, Debug, Deserialize, Serialize, thiserror::Error)]
#[error("{code}: {reason}")]
pub struct Error {
    pub code: String,
    pub reason: String,
}
impl Error {
    pub fn new(code: &str, reason: impl ToString) -> Self {
        Self { code: code.into(), reason: reason.to_string() }
    }
}
