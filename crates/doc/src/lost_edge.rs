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
    /// ([`crate::reselect_lost`]); `None` for any other text.
    pub fn read(reference: &str) -> Option<Self> {
        Self::read_first(reference).filter(|(_, rest)| rest.is_empty()).map(|(edge, _)| edge)
    }

    /// The description `text` starts with, and what follows it.
    fn read_first(text: &str) -> Option<(Self, &str)> {
        if let Some(rest) = text.strip_prefix(DELETED) {
            return Some((LostEdge::DeletedSource, rest));
        }
        if let Some(rest) = text.strip_prefix(PICKED) {
            return Some((LostEdge::Picked, rest));
        }
        if let Some(rest) = text.strip_prefix(BETWEEN) {
            let (first, rest) = face(rest)?;
            let (second, rest) = face(rest.strip_prefix(MEETS)?)?;
            return Some((LostEdge::Between(first, second), rest));
        }
        let (name, mut rest) = unquote(text.strip_prefix(MADE_BY)?)?;
        let mut features = vec![name];
        while let Some(next) = rest.strip_prefix(AND) {
            let (name, after) = unquote(next)?;
            features.push(name);
            rest = after;
        }
        Some((LostEdge::MadeBy(features), rest))
    }
}

/// The edges a blend of several lost, as its [`crate::DocError::Reselect`] message lists them:
/// `2 of 3 edges: 2 x edge where …; a picked edge`. Edges described alike are listed once, with
/// how many they are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LostEdges {
    /// How many of the picked edges are gone.
    pub lost: usize,
    /// How many edges the blend was given.
    pub total: usize,
    /// The first few descriptions, each with the number of edges it stands for.
    pub listed: Vec<(LostEdge, usize)>,
}

const OF: &str = " of ";
const EDGES: &str = " edges: ";
const TIMES: &str = " x ";
const NEXT: &str = "; ";
const MORE: &str = " more";

impl LostEdges {
    /// How many descriptions are listed.
    const SHOWN: usize = 4;

    pub fn new(edges: impl IntoIterator<Item = LostEdge>, total: usize) -> Self {
        let (mut lost, mut listed) = (0, Vec::<(LostEdge, usize)>::new());
        for edge in edges {
            lost += 1;
            if let Some((_, n)) = listed.iter_mut().find(|(e, _)| *e == edge) {
                *n += 1;
            } else if listed.len() < Self::SHOWN {
                listed.push((edge, 1));
            }
        }
        Self { lost, total, listed }
    }

    /// How many of the edges that are gone no description stands for.
    pub fn more(&self) -> usize {
        self.lost.saturating_sub(self.listed.iter().fold(0, |sum, (_, n)| sum.saturating_add(*n)))
    }

    /// The list read back from what a reselect message says is gone ([`crate::reselect_lost`]);
    /// `None` for any other text, a single edge's description included.
    pub fn read(text: &str) -> Option<Self> {
        let (lost, rest) = text.split_once(OF)?;
        let (total, mut rest) = rest.split_once(EDGES)?;
        let (lost, total) = (lost.parse().ok()?, total.parse().ok()?);
        let mut read = Self { lost, total, listed: Vec::new() };
        loop {
            let (count, edge) = match rest.split_once(TIMES).and_then(|(n, edge)| Some((n.parse().ok()?, edge))) {
                Some(counted) => counted,
                None => (1, rest),
            };
            let (edge, after) = LostEdge::read_first(edge)?;
            // No message lists more: a longer text is not one.
            if read.listed.len() == Self::SHOWN {
                return None;
            }
            read.listed.push((edge, count));
            if after.is_empty() {
                return (read.more() == 0).then_some(read);
            }
            rest = after.strip_prefix(NEXT)?;
            if rest.strip_suffix(MORE).and_then(|n| n.parse().ok()) == Some(read.more()) {
                return Some(read);
            }
        }
    }
}

impl std::fmt::Display for LostEdges {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}{OF}{}{EDGES}", self.lost, self.total)?;
        for (i, (edge, count)) in self.listed.iter().enumerate() {
            if i > 0 {
                f.write_str(NEXT)?;
            }
            if *count > 1 {
                write!(f, "{count}{TIMES}")?;
            }
            write!(f, "{edge}")?;
        }
        match self.more() {
            0 => Ok(()),
            more => write!(f, "{NEXT}{more}{MORE}"),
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
