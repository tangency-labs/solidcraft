use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::fmt;

pub const MAX_ID_BYTES: usize = 256;

/// A stable path used by hosts for automation, accessibility and intent routing.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(try_from = "String")]
#[schemars(!try_from)]
pub struct NodeId(#[schemars(length(min = 1, max = 256), regex(pattern = r"^[a-z0-9_.:-]+(/[a-z0-9_.:-]+)*$"))] String);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema, thiserror::Error)]
#[serde(rename_all = "snake_case")]
pub enum IdError {
    #[error("node path exceeds {MAX_ID_BYTES} bytes")]
    TooLong,
    #[error("expected a nonempty path segment containing only a-z, 0-9, underscore, dot, colon or hyphen")]
    InvalidSegment,
}

fn valid_segment(segment: &str) -> bool {
    !segment.is_empty() && segment.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.:-".contains(&b))
}

impl NodeId {
    pub fn new(path: impl Into<String>) -> Result<Self, IdError> {
        Self::try_from(path.into())
    }

    pub fn child(&self, segment: &str) -> Result<Self, IdError> {
        if self.0.len().saturating_add(1).saturating_add(segment.len()) > MAX_ID_BYTES {
            return Err(IdError::TooLong);
        }
        if !valid_segment(segment) {
            return Err(IdError::InvalidSegment);
        }
        Ok(Self(format!("{self}/{segment}")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub(crate) fn first_segment(&self) -> &str {
        self.0.split_once('/').map_or(self.as_str(), |(first, _)| first)
    }
}

impl TryFrom<String> for NodeId {
    type Error = IdError;

    fn try_from(path: String) -> Result<Self, Self::Error> {
        if path.len() > MAX_ID_BYTES {
            return Err(IdError::TooLong);
        }
        if !path.split('/').all(valid_segment) {
            return Err(IdError::InvalidSegment);
        }
        Ok(Self(path))
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_boundaries_apply_to_construction_children_and_json() -> Result<(), Box<dyn std::error::Error>> {
        let parent = NodeId::new("browser/row")?;
        assert_eq!(parent.child("feature:42.a_b-c")?.as_str(), "browser/row/feature:42.a_b-c");
        for bad in ["", "/", "/x", "x/", "x//y", "x y", "X", "é", "x\\y"] {
            assert_eq!(NodeId::new(bad), Err(IdError::InvalidSegment));
            assert!(serde_json::from_value::<NodeId>(serde_json::json!(bad)).is_err());
        }
        assert_eq!(parent.child("x/y"), Err(IdError::InvalidSegment));
        assert_eq!(parent.child(""), Err(IdError::InvalidSegment));
        let full = NodeId::new("a".repeat(MAX_ID_BYTES - 2))?.child("b")?;
        assert_eq!(full.as_str().len(), MAX_ID_BYTES);
        assert_eq!(full.child("c"), Err(IdError::TooLong));
        assert_eq!(NodeId::new("a".repeat(MAX_ID_BYTES + 1)), Err(IdError::TooLong));
        Ok(())
    }
}
