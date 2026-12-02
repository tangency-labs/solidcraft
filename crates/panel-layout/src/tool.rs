//! The identity and completion actions of an open tool, independent of its presentation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolHeader<'a> {
    pub icon: &'a str,
    pub title: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolActions<'a> {
    /// Accept the current draft and finish. Some tools can only be dismissed.
    pub accept: Option<&'a str>,
    pub cancel: &'a str,
    /// Accept the draft and keep the tool open for another operation.
    pub apply: Option<&'a str>,
    pub valid: bool,
    pub applying: bool,
}

impl ToolActions<'_> {
    pub fn confirm(valid: bool) -> Self {
        Self { accept: Some("OK"), cancel: "Cancel", apply: None, valid, applying: false }
    }

    pub fn can_accept(self) -> bool {
        self.accept.is_some_and(|label| !label.trim().is_empty()) && self.valid && !self.applying
    }
}
