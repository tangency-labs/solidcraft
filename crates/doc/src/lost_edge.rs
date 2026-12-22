//! How a [`crate::DocError::Reselect`] message describes a blend edge that is gone, and how that
//! description is read back to be translated.
//!
//! The features' names are the user's text and may hold anything, the words of the description
//! included, so each is written in quotes, with `"` and `\` escaped by a `\`.

/// The roles a face of a lost edge is described by.
const ROLES: [&str; 6] = ["top", "bottom", "start", "end", "base", "side"];

const BETWEEN: &str = "edge where ";
const FACE_OF: &str = " face of ";
const MEETS: &str = " meets ";
const MADE_BY: &str = "edge made by ";
const AND: &str = ", ";
const DELETED: &str = "edge from a deleted feature";
const PICKED: &str = "a picked edge";

/// One of the two faces a lost edge lay between.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LostFace {
    /// `top`, `bottom`, `start`, `end`, `base` or `side`.
    pub role: &'static str,
    /// The name of the feature that made the face.
    pub feature: String,
}

/// What can be said of a blend edge that is gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LostEdge {
    /// The edge between two faces that features of the design made.
    Between(LostFace, LostFace),
    /// The features that made its faces, where the faces cannot be told more closely.
    MadeBy(Vec<String>),
    /// Its name gives the features that made it, and none of them is in the design any more.
    DeletedSource,
    /// Its name gives no feature that made it (a face known only by its body and number).
    Picked,
}

impl std::fmt::Display for LostEdge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LostEdge::Between(first, second) => {
                write!(f, "{BETWEEN}{}{FACE_OF}{}", first.role, quote(&first.feature))?;
                write!(f, "{MEETS}{}{FACE_OF}{}", second.role, quote(&second.feature))
            }
            LostEdge::MadeBy(features) => {
                let names: Vec<String> = features.iter().map(|name| quote(name)).collect();
                write!(f, "{MADE_BY}{}", names.join(AND))
            }
            LostEdge::DeletedSource => f.write_str(DELETED),
            LostEdge::Picked => f.write_str(PICKED),
        }
    }
}

impl LostEdge {
    /// The description read back from the reference of a reselect message
    /// ([`crate::reselect_parts`]); `None` for any other reference.
    pub fn read(reference: &str) -> Option<Self> {
        match reference {
            DELETED => return Some(LostEdge::DeletedSource),
            PICKED => return Some(LostEdge::Picked),
            _ => {}
        }
        if let Some(rest) = reference.strip_prefix(BETWEEN) {
            let (first, rest) = face(rest)?;
            let (second, rest) = face(rest.strip_prefix(MEETS)?)?;
            return rest.is_empty().then_some(LostEdge::Between(first, second));
        }
        let mut rest = reference.strip_prefix(MADE_BY)?;
        let mut features = Vec::new();
        loop {
            let (name, after) = unquote(rest)?;
            features.push(name);
            if after.is_empty() {
                return Some(LostEdge::MadeBy(features));
            }
            rest = after.strip_prefix(AND)?;
        }
    }
}

fn quote(name: &str) -> String {
    let mut out = String::from("\"");
    for c in name.chars() {
        if c == '"' || c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// The quoted name `text` starts with, and what follows it.
fn unquote(text: &str) -> Option<(String, &str)> {
    let body = text.strip_prefix('"')?;
    let mut name = String::new();
    let mut chars = body.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '"' => return Some((name, body.get(at + 1..)?)),
            '\\' => name.push(chars.next()?.1),
            c => name.push(c),
        }
    }
    None
}

/// The face description `text` starts with, and what follows it.
fn face(text: &str) -> Option<(LostFace, &str)> {
    let (role, rest) = text.split_once(FACE_OF)?;
    let role = ROLES.into_iter().find(|known| *known == role)?;
    let (feature, rest) = unquote(rest)?;
    Some((LostFace { role, feature }, rest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_holding_the_words_of_a_description_read_back_whole() {
        let face = |role, feature: &str| LostFace { role, feature: feature.to_string() };
        for name in ["Stock meets Fixture", "Plate, left", "a face of \"B\" meets side face of \"C", "back\\slash\\", ""] {
            for edge in [LostEdge::Between(face("top", name), face("side", name)), LostEdge::MadeBy(vec![name.to_string(), "Cut2".to_string()])] {
                assert_eq!(LostEdge::read(&edge.to_string()), Some(edge.clone()), "{edge}");
            }
        }
        for edge in [LostEdge::DeletedSource, LostEdge::Picked] {
            assert_eq!(LostEdge::read(&edge.to_string()), Some(edge));
        }
        assert_eq!(LostEdge::read("F4:side:c1#1|F4:top"), None);
    }
}
