//! The identity and completion actions of an open tool, independent of its presentation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolHeader<'a> {
    pub icon: &'a str,
    pub title: &'a str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecondaryAction<'a> {
    ApplyAndContinue(&'a str),
    AlternateAccept(&'a str),
}

impl<'a> SecondaryAction<'a> {
    pub fn label(self) -> &'a str {
        match self {
            Self::ApplyAndContinue(label) | Self::AlternateAccept(label) => label,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolActions<'a> {
    /// Accept the current draft and finish. Some tools can only be dismissed.
    pub accept: Option<&'a str>,
    pub cancel: &'a str,
    pub secondary: Option<SecondaryAction<'a>>,
    pub valid: bool,
    pub applying: bool,
}

impl ToolActions<'_> {
    pub fn confirm(valid: bool) -> Self {
        Self { accept: Some("OK"), cancel: "Cancel", secondary: None, valid, applying: false }
    }

    pub fn can_accept(self) -> bool {
        self.accept.is_some_and(|label| !label.trim().is_empty()) && self.valid && !self.applying
    }
}
