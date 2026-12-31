//! The parser: the grammar in the module's doc, by recursive descent.

use super::lexer::*;
use super::*;

#[cfg(test)]
thread_local! {
    /// How many times [`FaceName::parse`] has run on this thread.
    pub(crate) static FACE_PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl FaceName {
    pub fn parse(s: &str) -> Result<FaceName, NameError> {
        #[cfg(test)]
        FACE_PARSES.with(|c| c.set(c.get() + 1));
        Self::parse_at(s, 0, 1)
    }

    /// The name in `s`, its nesting `depth` deep, in a text of `sides` names.
    fn parse_at(s: &str, depth: usize, sides: usize) -> Result<FaceName, NameError> {
        let mut p = Parser::new(s, sides)?;
        let f = p.face(depth)?;
        p.end()?;
        Ok(f)
    }
}

impl EdgeName {
    pub fn parse(s: &str) -> Result<EdgeName, NameError> {
        Self::parse_at(s, 0, 1)
    }

    /// The edge in `s`, its nesting `depth` deep, in a text of `sides` names.
    fn parse_at(s: &str, depth: usize, sides: usize) -> Result<EdgeName, NameError> {
        let mut p = Parser::new(s, sides)?;
        // A `~k` ending the text numbers this edge, not a blend's edge inside it: the text
        // before it is read without it, and it goes back on the edge being read.
        let tie = match p.toks.last() {
            Some(Tok { kind: Kind::Tie(k), .. }) => {
                let k = *k;
                p.toks.pop();
                Some(k)
            }
            _ => None,
        };
        let e = p.edge(depth, usize::MAX)?;
        p.end()?;
        Ok(EdgeName { tie, ..e })
    }

    /// Each `|` of `s` that has the name of a face before it and one after it, by its byte. That is the
    /// one between an edge's two faces. A blend in the older form doesn't say where its own edge ends:
    /// `F5:blend:A|B` is the blend of the edge `A|B`, and an edge between `F5:blend:A` and `B` too, so
    /// there it is each `|` that such a blend may end at.
    ///
    /// One reading of the name gives the places, no more than names nest, and each side is then read by
    /// itself, so it is as long and nests as deep as a name may, whatever the other one is.
    pub(crate) fn splits(s: &str) -> Vec<usize> {
        let reads = |side: Option<&str>| side.is_some_and(|side| FaceName::parse(side).is_ok());
        Self::may_split(s).into_iter().filter(|at| reads(s.get(..*at)) && reads(s.get(at + 1..))).collect()
    }

    /// Each `|` of `s` between two faces of [`EdgeName::splits`], and those where a side is too long or
    /// nests too deep. The second face reads here as one of the first one's blends, up to [`MAX_DEPTH`]
    /// deep already, so the two together are twice as long and nest twice as deep as a name may.
    fn may_split(s: &str) -> Vec<usize> {
        let Ok(mut p) = Parser::new(s, 2) else { return Vec::new() };
        if p.face(0).is_err() {
            return Vec::new();
        }
        let between = p.peek(0).filter(|t| t.kind == Kind::Pipe).map(|t| t.start);
        let Some(between) = between else {
            // One face to the end: what it splits at is in its own edges, read from the innermost out.
            return if p.end().is_ok() { p.last_pipes.into_iter().rev().collect() } else { Vec::new() };
        };
        p.at += 1;
        if p.face(0).is_ok() && p.end().is_ok() { vec![between] } else { Vec::new() }
    }
}

/// The byte of the `)` closing the `(` before `from`.
fn matching_close(s: &str, from: usize) -> Option<usize> {
    let mut depth = 1usize;
    for (i, b) in s.as_bytes().iter().enumerate().skip(from) {
        match b {
            b'(' => depth += 1,
            b')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

impl Role {
    fn from_text(t: &str) -> Role {
        match t {
            "top" => return Role::Top,
            "bottom" => return Role::Bottom,
            "start" => return Role::Start,
            "end" => return Role::End,
            "base" => return Role::Base,
            "section" => return Role::Section,
            "side" => return Role::Wall,
            _ => {}
        }
        if let Some(rest) = t.strip_prefix("side:").filter(|r| !r.is_empty()) {
            let profiled =
                rest.strip_prefix('s').and_then(|r| r.split_once('.')).and_then(|(k, c)| Some((number(k)?, c))).filter(|(_, c)| !c.is_empty());
            return match profiled {
                Some((k, c)) => Role::Side { profile: Some(k), curve: c.to_string() },
                None => Role::Side { profile: None, curve: rest.to_string() },
            };
        }
        if let Some(k) = t.strip_prefix("face:").and_then(number) {
            return Role::Index(k);
        }
        let mut c = t.chars();
        let box_face = match (c.next(), c.next(), c.next()) {
            (Some(sign @ ('+' | '-')), Some(a), None) => match a {
                'x' => Some(Axis::X),
                'y' => Some(Axis::Y),
                'z' => Some(Axis::Z),
                _ => None,
            }
            .map(|axis| Role::BoxFace { axis, high: sign == '+' }),
            _ => None,
        };
        box_face.unwrap_or_else(|| Role::Other(t.to_string()))
    }
}

/// The trailing suffixes of `inner`, the last name nested in a face of `feature`, that name a
/// later feature, taken off it: they are the outer face's (a later cut split it, a later pattern
/// copied it).
fn later_suffixes(feature: FeatureId, inner: &mut FaceName) -> Vec<Suffix> {
    let later = |s: &Suffix| match s {
        Suffix::Copy { feature: f, .. } => *f > feature,
        Suffix::Piece(q) => q.around.iter().filter_map(FaceName::feature).max().is_some_and(|f| f > feature),
        Suffix::Numbered(_) => false,
    };
    let keep = inner.suffixes.iter().rposition(|s| !later(s)).map_or(0, |i| i + 1);
    inner.suffixes.split_off(keep)
}

struct Parser<'a> {
    s: &'a str,
    toks: Vec<Tok>,
    at: usize,
    /// How many names the text read holds, each as long and as deep as one may be: two when the name of an
    /// edge is read for its sides ([`EdgeName::splits`]), else one.
    sides: usize,
    /// The `|` before each face that an edge read at the end of the text ([`EdgeName::splits`]).
    last_pipes: Vec<usize>,
}

impl<'a> Parser<'a> {
    fn new(s: &'a str, sides: usize) -> Result<Parser<'a>, NameError> {
        // With the `|` between them.
        if s.len() >= sides * (MAX_NAME_LEN + 1) {
            return Err(NameError::TooLong);
        }
        Ok(Parser { s, toks: lex(s), at: 0, sides, last_pipes: Vec::new() })
    }

    fn peek(&self, ahead: usize) -> Option<Tok> {
        self.toks.get(self.at + ahead).copied()
    }

    fn byte(&self) -> usize {
        self.peek(0).map_or(self.s.len(), |t| t.start)
    }

    fn expected<T>(&self, what: &'static str) -> Result<T, NameError> {
        Err(NameError::Expected { at: self.byte(), what })
    }

    fn end(&self) -> Result<(), NameError> {
        if self.peek(0).is_some() { self.expected("the end of the name") } else { Ok(()) }
    }

    fn word(&self, ahead: usize) -> Option<&'a str> {
        self.peek(ahead).filter(|t| t.kind == Kind::Word).and_then(|t| self.s.get(t.start..t.end))
    }

    /// `<word>:` at the cursor.
    fn keyword(&self, w: &str) -> bool {
        self.word(0) == Some(w) && self.peek(1).is_some_and(|t| t.kind == Kind::Colon)
    }

    /// An edge: its faces joined by `|`, at most `max` of them.
    fn edge(&mut self, depth: usize, max: usize) -> Result<EdgeName, NameError> {
        let mut faces = vec![self.face(depth + 1)?];
        while faces.len() < max
            && let Some(pipe) = self.peek(0).filter(|t| t.kind == Kind::Pipe)
        {
            self.at += 1;
            faces.push(self.face(depth + 1)?);
            if self.peek(0).is_none() {
                self.last_pipes.push(pipe.start);
            }
        }
        let tie = match self.peek(0).map(|t| t.kind) {
            Some(Kind::Tie(k)) => {
                self.at += 1;
                Some(k)
            }
            _ => None,
        };
        Ok(EdgeName { faces, tie })
    }

    fn face(&mut self, depth: usize) -> Result<FaceName, NameError> {
        if depth > self.sides * MAX_DEPTH {
            return Err(NameError::TooDeep);
        }
        let mut face = match (self.peek(0).map(|t| t.kind), self.peek(1).map(|t| t.kind)) {
            (Some(Kind::Feature(n)), Some(Kind::Colon)) => {
                self.at += 2;
                let feature = FeatureId(n);
                let at = self.byte();
                let rest = self.s.get(at..).unwrap_or_default();
                if rest.starts_with("blend(") {
                    let (inner, close) = self.nested_text(at + "blend(".len())?;
                    let rounds = match number::<u32>(inner) {
                        Some(k) => Rounds::Index(k),
                        None => Rounds::Edge(Box::new(EdgeName::parse_at(inner, depth + 1, self.sides)?)),
                    };
                    self.skip_past(close)?;
                    FaceName { base: Base::Blend { feature, rounds }, suffixes: Vec::new() }
                } else if rest.starts_with("inner(") {
                    let (inner, close) = self.nested_text(at + "inner(".len())?;
                    let offsets = FaceName::parse_at(inner, depth + 1, self.sides)?;
                    self.skip_past(close)?;
                    FaceName { base: Base::Inner { feature, offsets: Box::new(offsets) }, suffixes: Vec::new() }
                } else if let Some((opening, _)) = super::nested_edge_role(rest) {
                    // A sheet's corner relief wall, after the edge between where its two bends
                    // stand, or a converted rim, after the edge of the body it was: the edge must
                    // read, and the role is kept as written.
                    let (inner, close) = self.nested_text(at + opening.len())?;
                    EdgeName::parse_at(inner, depth + 1, self.sides)?;
                    self.skip_past(close)?;
                    let role = self.s.get(at..=close).ok_or(NameError::Expected { at, what: "a name" })?;
                    FaceName { base: Base::Made { feature, role: Role::Other(role.to_string()) }, suffixes: Vec::new() }
                } else if self.keyword("edge") && matches!(self.peek(2).map(|t| t.kind), Some(Kind::Feature(_))) {
                    // The rim a sheet's panel was bent up from, kept as written too.
                    self.at += 2;
                    self.face(depth + 1)?;
                    let end = self.toks.get(self.at.saturating_sub(1)).map_or(at, |t| t.end);
                    let role = self.s.get(at..end).ok_or(NameError::Expected { at, what: "a name" })?;
                    FaceName { base: Base::Made { feature, role: Role::Other(role.to_string()) }, suffixes: Vec::new() }
                } else if self.keyword("blend") {
                    self.at += 2;
                    self.blend(feature, depth)?
                } else if self.keyword("inner") {
                    self.at += 2;
                    let mut offsets = self.face(depth + 1)?;
                    let moved = later_suffixes(feature, &mut offsets);
                    FaceName { base: Base::Inner { feature, offsets: Box::new(offsets) }, suffixes: moved }
                } else {
                    let role = Role::from_text(self.text()?);
                    FaceName { base: Base::Made { feature, role }, suffixes: Vec::new() }
                }
            }
            _ => {
                let t = self.text()?;
                let body_face = t.rsplit_once(":face:").and_then(|(b, k)| Some((b, number(k)?))).filter(|(b, _)| !b.is_empty());
                let base = match body_face {
                    Some((body, index)) => Base::BodyFace { body: body.to_string(), index },
                    None => Base::Other(t.to_string()),
                };
                FaceName { base, suffixes: Vec::new() }
            }
        };
        self.suffixes(&mut face, depth)?;
        Ok(face)
    }

    /// The text of a name nested in parentheses, from `from` to the `)` closing it, and the byte
    /// of that `)`.
    fn nested_text(&self, from: usize) -> Result<(&'a str, usize), NameError> {
        let close = matching_close(self.s, from).ok_or(NameError::Expected { at: self.s.len(), what: "`)`" })?;
        let text = self.s.get(from..close).ok_or(NameError::Expected { at: from, what: "a name" })?;
        Ok((text, close))
    }

    /// The cursor after the `)` at byte `close`.
    fn skip_past(&mut self, close: usize) -> Result<(), NameError> {
        while self.at < self.toks.len() && self.toks[self.at].start <= close {
            if self.toks[self.at].end > close + 1 {
                return Err(NameError::Expected { at: close + 1, what: "the end of a nested name" });
            }
            self.at += 1;
        }
        Ok(())
    }

    /// A blend face of `feature`, the cursor after `blend:`.
    fn blend(&mut self, feature: FeatureId, depth: usize) -> Result<FaceName, NameError> {
        let ends_face = |k: Option<Kind>| !matches!(k, Some(Kind::Word | Kind::Colon | Kind::Feature(_)));
        if let Some(k) = self.word(0).and_then(number::<u32>)
            && ends_face(self.peek(1).map(|t| t.kind))
        {
            self.at += 1;
            return Ok(FaceName { base: Base::Blend { feature, rounds: Rounds::Index(k) }, suffixes: Vec::new() });
        }
        // A blend names the edge it rounds by its faces, two at most: the rest is the outer edge's.
        let mut edge = self.edge(depth + 1, 2)?;
        let moved = edge.faces.last_mut().map(|b| later_suffixes(feature, b)).unwrap_or_default();
        Ok(FaceName { base: Base::Blend { feature, rounds: Rounds::Edge(Box::new(edge)) }, suffixes: moved })
    }

    /// Words and colons up to the next other token, as written.
    fn text(&mut self) -> Result<&'a str, NameError> {
        let start = self.byte();
        let mut end = start;
        while let Some(t) = self.peek(0).filter(|t| matches!(t.kind, Kind::Word | Kind::Colon | Kind::Feature(_))) {
            end = t.end;
            self.at += 1;
        }
        match self.s.get(start..end).filter(|t| !t.is_empty()) {
            Some(t) => Ok(t),
            None => self.expected("a face"),
        }
    }

    fn suffixes(&mut self, face: &mut FaceName, depth: usize) -> Result<(), NameError> {
        while let Some(t) = self.peek(0) {
            match t.kind {
                Kind::Copy(feature, instance) => {
                    self.at += 1;
                    face.suffixes.push(Suffix::Copy { feature: FeatureId(feature), instance });
                }
                Kind::Open => {
                    self.at += 1;
                    let mut around = vec![self.face(depth + 1)?];
                    loop {
                        match self.peek(0).map(|t| t.kind) {
                            Some(Kind::Comma) => {
                                self.at += 1;
                                around.push(self.face(depth + 1)?);
                            }
                            Some(Kind::Close) => {
                                self.at += 1;
                                break;
                            }
                            _ => return self.expected("`,` or `]` in a piece's faces"),
                        }
                    }
                    let tie = match self.peek(0).map(|t| t.kind) {
                        Some(Kind::Hash(k)) => {
                            self.at += 1;
                            Some(k)
                        }
                        _ => None,
                    };
                    face.suffixes.push(Suffix::Piece(Qualifier { around, tie }));
                }
                Kind::Hash(k) => {
                    self.at += 1;
                    face.suffixes.push(Suffix::Numbered(k));
                }
                _ => return Ok(()),
            }
        }
        Ok(())
    }
}
