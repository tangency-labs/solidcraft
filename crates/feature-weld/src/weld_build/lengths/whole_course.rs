//! Where a weld symbol's arrow slides on a joint that turns (W625): round a bar's foot or a bend, and on over every
//! joint picked that meets the first.

use solidcraft_kernel::Body;

use super::super::Asking;
use super::{BuiltWeld, Path, WeldEdit, paths};
use crate::weld::WeldSettings;

/// The course of a joint that turns, from end to end ([`symbol_course`]).
#[derive(Clone, Debug)]
pub struct SymbolCourse(Path);

impl SymbolCourse {
    /// Whether it ends where it starts.
    pub fn closes(&self) -> bool {
        self.0.closed
    }

    /// The point `t` (0 to 1) along it.
    pub fn at(&self, t: f64) -> [f64; 3] {
        self.0.at(t * self.0.length())
    }

    /// How far along it (0 to 1) its place nearest `p` is.
    pub fn nearest(&self, p: [f64; 3]) -> f64 {
        self.0.place(p).1 / self.0.length()
    }
}

/// The course the weld `s` runs along on its arrow side, whatever From/To or lengths are laid on it, as its lengths are
/// counted along it, the joint picked first in it. None where it is straight, and where none is read (round two
/// crossing bars).
pub fn symbol_course(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<SymbolCourse> {
    if !matches!(s.weld_type.as_str(), "fillet" | "tack" | "butt" | "edge" | "seam") {
        return None;
    }
    let _asking = Asking::start(parts);
    // (tacks lie where a fillet would)
    let weld_type = if s.weld_type == "tack" { "fillet".to_owned() } else { s.weld_type.clone() };
    let whole = WeldSettings { weld_type, side: "arrow".into(), both_sides: false, other_side: None, spans: None, extent: None, ..s.clone() };
    // no bead is built for it: the edges the picks name are read by the parts they are on, where it is by its bead
    let named = |name: &str| s.picks.values().flatten().any(|p| p.body.as_deref() == Some(name));
    let bodies = parts.iter().filter(|(name, _)| named(name)).map(|(_, body)| (*body).clone()).collect();
    let built = BuiltWeld { bodies, notices: Vec::new() };
    let path = paths(&whole, parts, &WeldEdit::default().next_task(), false, &built).into_iter().next()?;
    (!path.straight()).then_some(SymbolCourse(path))
}
