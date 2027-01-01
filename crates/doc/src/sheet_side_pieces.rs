//! The side of a sheet an edge flange or hem stands on, once a Break or Trim cut the sketch line that
//! draws it (#43215). The feature keeps the one edge it was picked on, with all it says of it (its own
//! height, its segments, its corners), and lists the other pieces of the line in `runs_on`: while they
//! lie in one line it bends the whole side as one, as before the cut (`eval_more::on_whole_sides`).
//!
//! An edge of a sheet is named by the faces beside it, `F2:bottom|F2:side:r` for the one the line `r`
//! of the base flange `F2` draws, so a piece's edge has the same name with the piece's line.

use cad_values::Vec3;

use crate::{Document, Feature, FeatureKind, FlangeEdge, ModelState, Position};

/// The part of the edge name `name` that says which sketch line draws the side, as the text before the
/// line's id and the id: `F2:side:` and `r`.
pub(crate) fn side_line(name: &str) -> Option<(&str, &str)> {
    name.split('|').find_map(|face| {
        let (made, line) = face.split_once(":side:")?;
        let base = made.strip_prefix('F').is_some_and(|id| !id.is_empty() && id.bytes().all(|c| c.is_ascii_digit()));
        (base && !line.is_empty()).then(|| face.split_at(face.len() - line.len()))
    })
}

/// The sketch line that draws the side the edge `name` is on.
pub(crate) fn line_of(name: &str) -> Option<&str> {
    side_line(name).map(|(_, line)| line)
}

/// The edge name `name` with its side drawn by `line`.
pub(crate) fn on_line(name: &str, line: &str) -> Option<String> {
    let (side, own) = side_line(name)?;
    let whole = format!("{side}{own}");
    Some(name.split('|').map(|face| if face == whole { format!("{side}{line}") } else { face.to_string() }).collect::<Vec<_>>().join("|"))
}

/// The lines each edge of an edge flange or hem runs on along, by the edge's place. `None` for any other feature,
/// and for a flange with a profile of its own, which need not run along the whole side.
pub(crate) fn runs_on(kind: &FeatureKind) -> Option<&Vec<Vec<String>>> {
    match kind {
        FeatureKind::SheetFlange { profile: None, runs_on, .. } | FeatureKind::SheetHem { runs_on, .. } => Some(runs_on),
        _ => None,
    }
}

fn runs_on_mut(kind: &mut FeatureKind) -> Option<&mut Vec<Vec<String>>> {
    match kind {
        FeatureKind::SheetFlange { profile: None, runs_on, .. } | FeatureKind::SheetHem { runs_on, .. } => Some(runs_on),
        _ => None,
    }
}

/// The points an edge flange or hem was picked at.
pub(crate) fn picks(kind: &FeatureKind) -> Vec<Vec3> {
    match kind {
        FeatureKind::SheetFlange { edges, .. } => edges.iter().map(|e| e.point.0).collect(),
        FeatureKind::SheetHem { edges, .. } => edges.iter().map(|p| p.0).collect(),
        _ => Vec::new(),
    }
}

/// Add an edge picked at `at` to edge flange or hem `kind`, with the values of its edge `like`.
pub(crate) fn add_edge(kind: &mut FeatureKind, like: usize, at: Vec3) {
    match kind {
        FeatureKind::SheetFlange { edges, .. } => {
            let own = edges.get(like).map(|e| (e.angle.clone(), e.height.clone())).unwrap_or_default();
            edges.push(FlangeEdge { point: Position(at), angle: own.0, height: own.1, segments: Vec::new() });
        }
        FeatureKind::SheetHem { edges, .. } => edges.push(Position(at)),
        _ => {}
    }
}

/// Pick the edge of edge flange or hem `kind` at the place `k` at the point `at` instead.
pub(crate) fn move_pick(kind: &mut FeatureKind, k: usize, at: Vec3) {
    let point = match kind {
        FeatureKind::SheetFlange { edges, .. } => edges.get_mut(k).map(|edge| &mut edge.point),
        FeatureKind::SheetHem { edges, .. } => edges.get_mut(k),
        _ => None,
    };
    if let Some(point) = point {
        *point = Position(at);
    }
}

/// Each side of edge flange or hem `f` that runs on along further lines: the place of its edge, and the names of the
/// edges of all its pieces with their lines, the edge picked first.
fn whole_sides(f: &Feature) -> Vec<(usize, Vec<(String, String)>)> {
    let Some(runs_on) = runs_on(&f.kind) else { return Vec::new() };
    let side = |(k, more): (usize, &Vec<String>)| {
        let name = f.edge_names.get(k).filter(|_| !more.is_empty())?;
        let (_, own) = side_line(name)?;
        let lines = std::iter::once(own).chain(more.iter().map(String::as_str));
        Some((k, lines.filter_map(|line| Some((on_line(name, line)?, line.to_string()))).collect()))
    };
    runs_on.iter().enumerate().filter_map(side).collect()
}

impl Document {
    /// A Break or Trim cut lines of sketch `sketch`, each into the pieces that `cuts` gives it: an edge flange or hem
    /// on the side of a sheet that one draws runs on along all of them. `there`: whether the sketch still has a line.
    pub fn follow_cut_sides(&mut self, sketch: u64, cuts: &[(String, Vec<String>)], there: &dyn Fn(&str) -> bool) {
        self.change_side_lines(sketch, &|_, _, lines| {
            for (line, pieces) in cuts {
                if let Some(at) = lines.iter().position(|l| l == line) {
                    lines.splice(at..=at, pieces.iter().cloned());
                }
            }
            lines.retain(|l| there(l));
        });
    }

    /// The lines `gone` of sketch `sketch` became part of `kept`, which draws their side of a sheet from here on, whether
    /// the edge flange or hem there stood on `kept` before or not. Where another feature stands on `kept`, that one has
    /// the merged line, as its edge is bent once: this one stays on the pieces it has besides, if any.
    pub fn follow_merged_sides(&mut self, sketch: u64, kept: &str, gone: &[String]) {
        let bends = |f: &&Feature| matches!(f.kind, FeatureKind::SheetFlange { .. } | FeatureKind::SheetHem { .. } | FeatureKind::SheetPath { .. });
        let mut on_kept: Vec<(u64, String)> = Vec::new();
        for f in self.features.iter().filter(bends) {
            for (k, name) in f.edge_names.iter().enumerate() {
                let Some((side, own)) = side_line(name) else { continue };
                let more = runs_on(&f.kind).and_then(|sides| sides.get(k));
                if own == kept || more.is_some_and(|more| more.iter().any(|l| l == kept)) {
                    on_kept.push((f.id, side.to_string()));
                }
            }
        }
        self.change_side_lines(sketch, &|id, side, lines| {
            if on_kept.iter().any(|(other, at)| *other != id && at == side) {
                lines.retain(|l| !gone.contains(l));
            }
            for line in lines.iter_mut() {
                if gone.contains(line) {
                    *line = kept.to_string();
                }
            }
        });
    }

    /// Change the lines that draw each side an edge flange or hem stands on, where sketch `sketch` draws it. `change` gets
    /// the feature, the side as [`side_line`] gives it, and the lines. The first one names the edge. A side left without a
    /// line stays as it was.
    fn change_side_lines(&mut self, sketch: u64, change: &dyn Fn(u64, &str, &mut Vec<String>)) {
        let drawn = |f: &Feature| matches!(&f.kind, FeatureKind::SheetBase { sketch: s, .. } if s.0 == sketch);
        let sides: Vec<String> = self.features.iter().filter(|f| drawn(f)).map(|f| format!("F{}:side:", f.id)).collect();
        if sides.is_empty() {
            return;
        }
        let changed = |f: &Feature| -> Option<(Vec<String>, Vec<Vec<String>>)> {
            let was = runs_on(&f.kind)?;
            let (mut names, mut now) = (f.edge_names.clone(), was.clone());
            now.resize(names.len(), Vec::new());
            for (name, more) in names.iter_mut().zip(&mut now) {
                let Some((side, own)) = side_line(name).filter(|(side, _)| sides.iter().any(|s| s == side)) else { continue };
                let mut lines: Vec<String> = std::iter::once(own.to_string()).chain(more.iter().cloned()).collect();
                change(f.id, side, &mut lines);
                // The edge picked stays the one that names the side while its line is there.
                if let Some(at) = lines.iter().position(|l| l == own) {
                    let own = lines.remove(at);
                    lines.insert(0, own);
                }
                let mut seen = std::collections::BTreeSet::new();
                lines.retain(|l| seen.insert(l.clone()));
                let Some(renamed) = lines.first().and_then(|first| on_line(name, first)) else { continue };
                *more = lines.split_off(1);
                *name = renamed;
            }
            if now.iter().all(Vec::is_empty) {
                now.clear();
            }
            (names != f.edge_names || now != *was).then_some((names, now))
        };
        let changes: Vec<_> = self.features.iter().filter_map(|f| Some((f.id, changed(f)?))).collect();
        for (id, (names, now)) in changes {
            if let Some(f) = self.feature_mut(id) {
                f.edge_names = names;
                if let Some(runs_on) = runs_on_mut(&mut f.kind) {
                    *runs_on = now;
                }
            }
        }
    }
}

/// Edge flange or hem `f` of `doc` with an edge picked on each piece of its sides, at the middle of the piece in `st`,
/// the model before it: what its window shows as picked. Pieces that are one edge of the body there have one pick.
/// `None` where no side of it was cut.
pub fn picked_on_each_piece(doc: &Document, st: &ModelState, f: &Feature) -> Option<FeatureKind> {
    let sides = whole_sides(f);
    if sides.is_empty() {
        return None;
    }
    let mut kind = f.kind.clone();
    let near = picks(&kind);
    for (k, pieces) in sides {
        let Some(near) = near.get(k).copied() else { continue };
        let mut shown = std::collections::BTreeSet::new();
        for (n, (name, _)) in pieces.iter().enumerate() {
            let Some((at, edge)) = crate::eval::edge_on_body(doc, st, f, name, near) else { continue };
            if !shown.insert(edge) {
                continue;
            }
            // The first is the edge picked; the others have its angle and height, which they are bent at.
            if n > 0 {
                add_edge(&mut kind, k, at);
                continue;
            }
            let picked = match &mut kind {
                FeatureKind::SheetFlange { edges, .. } => edges.get_mut(k).map(|e| &mut e.point),
                FeatureKind::SheetHem { edges, .. } => edges.get_mut(k),
                _ => None,
            };
            if let Some(point) = picked {
                *point = Position(at);
            }
        }
    }
    if let Some(runs_on) = runs_on_mut(&mut kind) {
        runs_on.clear();
    }
    Some(kind)
}

/// An edit of edge flange or hem `old` of `doc` into `kind`, its edges named `names`: edges on several pieces of one side
/// of `old` are that one side again, and a piece without an edge is no part of it any more. Pieces that are one edge of
/// the body in `st`, the model before the feature, are all picked with it; without `st` each goes by its own name. An
/// edge with a height, an angle or segments of its own that are not the side's stays an edge of its own.
pub fn gather_side_pieces(doc: &Document, st: Option<&ModelState>, old: &Feature, kind: &mut FeatureKind, names: &mut Vec<String>) {
    let sides = whole_sides(old);
    let count = picks(kind).len();
    if runs_on(kind).is_none() || (sides.is_empty() && runs_on(kind).is_some_and(Vec::is_empty)) {
        return;
    }
    let near = picks(&old.kind);
    let mut now: Vec<Vec<String>> = vec![Vec::new(); count];
    let mut gone = std::collections::BTreeSet::new();
    for (k, pieces) in sides {
        let near = near.get(k).copied().unwrap_or(Vec3::ZERO);
        // What the body calls the edge that each piece is on.
        let on_body = |name: &String| {
            let edge = st.and_then(|st| crate::eval::edge_on_body(doc, st, old, name, near));
            edge.map_or_else(|| name.clone(), |(_, edge)| edge)
        };
        let edges: Vec<String> = pieces.iter().map(|(name, _)| on_body(name)).collect();
        // Each edge sent for pieces of the side, with those pieces: the one that the side is named after comes first.
        let mut sent: Vec<(usize, Vec<&(String, String)>)> = Vec::new();
        for (piece, edge) in pieces.iter().zip(&edges) {
            // A saved point is sent with the name of its piece.
            let means = |name: &String| name == edge || pieces.iter().zip(&edges).any(|((own, _), on)| own == name && on == edge);
            let Some(at) = names.iter().take(count).position(means) else { continue };
            match sent.iter_mut().find(|(other, _)| *other == at) {
                Some((_, there)) => there.push(piece),
                None => sent.push((at, vec![piece])),
            }
        }
        let Some(first) = sent.first().map(|(at, _)| *at) else { continue };
        for (at, there) in sent {
            let same = match &*kind {
                FeatureKind::SheetFlange { edges, .. } if at != first => edges.get(at).zip(edges.get(first)).is_some_and(|(e, side)| {
                    e.segments.is_empty() && (e.angle.is_none() || e.angle == side.angle) && (e.height.is_none() || e.height == side.height)
                }),
                _ => true,
            };
            let mut lines = there.iter().map(|(_, line)| line.clone());
            if at == first || !same {
                if let Some((name, (own, _))) = names.get_mut(at).zip(there.first()) {
                    *name = own.clone();
                }
                lines.next();
            } else if !gone.insert(at) {
                continue;
            }
            if let Some(more) = now.get_mut(if same { first } else { at }) {
                more.extend(lines);
            }
        }
    }
    for at in gone.into_iter().rev() {
        now.remove(at);
        names.remove(at);
        match kind {
            FeatureKind::SheetFlange { edges, open_picks, .. } => {
                edges.remove(at);
                if at < open_picks.len() {
                    open_picks.remove(at);
                }
            }
            FeatureKind::SheetHem { edges, .. } => {
                edges.remove(at);
            }
            _ => {}
        }
    }
    if now.iter().all(Vec::is_empty) {
        now.clear();
    }
    if let Some(runs_on) = runs_on_mut(kind) {
        *runs_on = now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pieces_edge_is_named_by_its_line() {
        assert_eq!(on_line("F2:bottom|F2:side:r", "l1").as_deref(), Some("F2:bottom|F2:side:l1"));
        assert_eq!(on_line("F12:side:r|F12:top", "r").as_deref(), Some("F12:side:r|F12:top"));
        for other in ["", "F2:top|F3:+x", "F3:bend.inner:F2:side:r|F3:end0", "F2:side:|F2:top"] {
            assert_eq!(on_line(other, "l1"), None, "{other}");
        }
    }
}
