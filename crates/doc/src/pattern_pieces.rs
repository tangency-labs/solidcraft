//! Which copies each piece of a joined Pattern has, and the names of the pieces after an edit.
//!
//! A piece is named after its first copy. The names are stored by the copies' places
//! (`Feature::pattern_names_by_place`), and while copies touch, piece `k` reads the place of made
//! copy `k` (`Feature::touching_places`), which can be a copy of another piece: that copy's own name
//! waits in one of the places left.
//!
//! After an edit each piece takes the name of a piece it shares a copy with, and no other. A name
//! that has to make way is dropped: a later step can miss its body and say so, but never moves to
//! another one.
//!
//! A name can end up on a copy that was not in the piece when the steps on it were made: the piece
//! got another first copy. Which copies it was made on is kept (`Feature::pattern_name_origins`), and
//! when the copies come apart the name goes back to one of them (#36866). A name no later step asks
//! for yet has none: a step made on it from then on is made on the piece as it is.

use solidcraft_kernel as kernel;

use crate::{DocError, Document, Feature, FeatureKind, ModelBody, ModelState, PatternAddress, PatternNameOrigin};

/// The pieces a pattern's Join left, by the copies in them ([`pattern_pieces`]).
#[derive(Clone, Debug)]
pub struct PatternPieces {
    /// The address of the copy in each place.
    copies: Vec<PatternAddress>,
    /// The places of the copies made, in order.
    made: Vec<usize>,
    /// For each piece, the places of the copies in it; `None` when that isn't certain.
    pieces: Option<Vec<Vec<usize>>>,
    /// The pieces' names.
    names: Vec<String>,
    /// The body copied from, after which copies without a name are numbered.
    source: String,
    /// The highest number `n` of a body `source (n)` of another feature.
    others: u32,
}

impl PatternPieces {
    fn same_copies(&self, other: &Self) -> bool {
        self.copies == other.copies && self.made == other.made && self.pieces == other.pieces && self.names.len() == other.names.len()
    }
}

/// Whether `f` is a Pattern with Join of one source, whose pieces' names follow their copies.
pub fn names_follow_copies(f: &Feature) -> bool {
    matches!(&f.kind, FeatureKind::Pattern { join: true, bodies, .. } if bodies.len() < 2)
}

/// The pieces the Join of pattern `id` left in `after`, on the model `before` it. A copy is in the
/// piece that has its centre, as the markers show it. `None` when the copies can't be told.
pub fn pattern_pieces(doc: &Document, before: &ModelState, after: &ModelState, id: u64) -> Option<PatternPieces> {
    let f = doc.feature(id)?;
    let FeatureKind::Pattern { pattern, features, bodies, placements, join: true, .. } = &f.kind else { return None };
    let info = crate::pattern_marker_info_within(doc, before, f.component, pattern, features, bodies, placements, doc.feature_index(id)).ok()?;
    let copies: Vec<PatternAddress> = info.groups.iter().map(|group| group.address.clone()).collect();
    let made: Vec<usize> = match after.pattern_body_layout(id) {
        Some(layout) if layout.copies_per_source == copies.len() => layout.made_slots.clone(),
        Some(_) => return None,
        None => (0..copies.len()).collect(),
    };
    let named: Vec<&ModelBody> = after.bodies.iter().filter(|b| b.feature == id).collect();
    let sources: Vec<&ModelBody> =
        after.bodies.iter().filter(|b| features.iter().any(|g| g.0 == b.feature) || bodies.iter().any(|n| *n == b.name)).collect();
    // Copy 1 is the original, so the copy in place 0 is number 2.
    let centre = |place: usize| info.markers.iter().find(|m| m.slot == place.saturating_add(2)).map(|m| (m.positions[0] + m.positions[1]) * 0.5);
    let found = || -> Option<Vec<Vec<usize>>> {
        let bounded: Vec<_> = named.iter().chain(&sources).map(|b| Some((*b, b.body.exact_bounds().ok()?.inflated(1e-6)))).collect::<Option<_>>()?;
        let mut pieces = vec![Vec::new(); named.len()];
        for place in &made {
            let centre = centre(*place)?;
            let mut near: Vec<_> = bounded.iter().enumerate().filter(|(_, (_, bounds))| bounds.contains(centre)).collect();
            if near.len() > 1 {
                near.retain(|(_, (b, _))| b.body.classify_point(centre).is_ok_and(|class| class == kernel::PointClass::Inside));
            }
            let [(k, _)] = near.as_slice() else { return None };
            if let Some(piece) = pieces.get_mut(*k) {
                piece.push(*place);
            }
        }
        pieces.iter().all(|piece| !piece.is_empty()).then_some(pieces)
    };
    // With as many pieces as copies, each is a piece of its own, in order.
    let pieces = found().or_else(|| (named.len() == made.len()).then(|| made.iter().map(|place| vec![*place]).collect()));
    let names = named.iter().map(|b| b.name.clone()).collect();
    let source = sources.first().map(|b| b.name.clone())?;
    let others = after.bodies.iter().filter(|b| b.feature != id).filter_map(|b| numbered_after(&b.name, &source)).max().unwrap_or_default();
    Some(PatternPieces { copies, made, pieces, names, source, others })
}

/// The place of each piece's first copy, with the one the piece's name is stored in (that of made
/// copy `k`); then those of the copies in whose places these are, with the places left for their names.
fn stored_at(pieces: &[Vec<usize>], made: &[usize]) -> Vec<(usize, usize)> {
    let mut pairs: Vec<(usize, usize)> = pieces.iter().filter_map(|piece| piece.first().copied()).zip(made.iter().copied()).collect();
    let mut left: Vec<usize> = pairs.iter().map(|(_, read)| *read).filter(|read| !pairs.iter().any(|(first, _)| first == read)).collect();
    let mut free: Vec<usize> = pairs.iter().map(|(first, _)| *first).filter(|first| !pairs.iter().any(|(_, read)| first == read)).collect();
    left.sort_unstable();
    free.sort_unstable();
    pairs.extend(left.into_iter().zip(free));
    pairs
}

fn set(names: &mut Vec<String>, place: usize, name: String) {
    if names.len() <= place {
        names.resize(place.saturating_add(1), String::new());
    }
    if let Some(slot) = names.get_mut(place) {
        *slot = name;
    }
}

/// The names each copy has of its own, by its place, a piece's at its first copy, read from
/// `stored`: by place, or one after another (a pattern whose copies touch since it was made, or a
/// design saved before), where those after the pieces' are the made copies' at their number.
fn own_names(stored: &[String], by_place: bool, was: &PatternPieces, pieces: &[Vec<usize>]) -> Vec<String> {
    if by_place {
        let mut own = stored.to_vec();
        for (copy, place) in stored_at(pieces, &was.made) {
            set(&mut own, copy, stored.get(place).cloned().unwrap_or_default());
        }
        return own;
    }
    let mut own = Vec::new();
    for (place, name) in was.made.iter().zip(stored).skip(pieces.len()) {
        set(&mut own, *place, name.clone());
    }
    for (piece, name) in pieces.iter().zip(stored) {
        if let Some(first) = piece.first() {
            set(&mut own, *first, name.clone());
        }
    }
    own
}

/// The number in a copy's name `source (n)`.
fn numbered_after(name: &str, source: &str) -> Option<u32> {
    name.trim().strip_prefix(source.trim())?.strip_prefix(" (")?.strip_suffix(')')?.parse().ok()
}

/// Error `e` of feature `f`, with the reason where it is an unknown body that was a piece of an
/// earlier joined Pattern: none of the pieces has that name now. `left` gives the model an earlier
/// feature left. A piece that was there and that a feature in between used up keeps the plain error.
pub(crate) fn explain_lost_piece<'a>(doc: &Document, f: &Feature, left: &dyn Fn(u64) -> Option<&'a ModelState>, e: DocError) -> DocError {
    let DocError::Unknown(what) = &e else { return e };
    let Some(name) = what.strip_prefix("body `").and_then(|w| w.strip_suffix('`')) else { return e };
    let was_piece = |g: &&Feature| {
        let Some(after) = left(g.id).filter(|_| !g.suppressed && names_follow_copies(g)) else { return false };
        let FeatureKind::Pattern { features, bodies, .. } = &g.kind else { return false };
        let source = |b: &&ModelBody| features.iter().any(|h| h.0 == b.feature) || bodies.iter().any(|n| *n == b.name);
        after.body(name).is_none()
            && (g.body_names.iter().any(|n| n == name) || after.bodies.iter().filter(source).any(|b| numbered_after(name, &b.name).is_some()))
    };
    match doc.features.iter().take_while(|g| g.id != f.id).filter(was_piece).last() {
        Some(g) => DocError::Unknown(format!("{what}: none of the pieces of {} has this name now; pick the piece again", g.name)),
        None => e,
    }
}

/// The highest number `n` of a body `source (n)` that a feature after `id` names.
fn highest_number_asked(doc: &Document, id: u64, source: &str) -> u32 {
    fn within(value: &serde_json::Value, source: &str) -> u32 {
        match value {
            serde_json::Value::String(name) => numbered_after(name, source).unwrap_or_default(),
            serde_json::Value::Array(all) => all.iter().map(|v| within(v, source)).max().unwrap_or_default(),
            serde_json::Value::Object(all) => all.values().map(|v| within(v, source)).max().unwrap_or_default(),
            _ => 0,
        }
    }
    let later = doc.features.iter().skip_while(|f| f.id != id).skip(1);
    later.filter_map(|step| serde_json::to_value(&step.kind).ok()).map(|kind| within(&kind, source)).max().unwrap_or_default()
}

/// Whether a feature after `id` asks for the body `name`.
fn asked_for_later(doc: &Document, id: u64, name: &str) -> bool {
    fn within(value: &serde_json::Value, name: &str) -> bool {
        match value {
            serde_json::Value::String(asked) => asked.trim() == name,
            serde_json::Value::Array(all) => all.iter().any(|v| within(v, name)),
            serde_json::Value::Object(all) => all.values().any(|v| within(v, name)),
            _ => false,
        }
    }
    let name = name.trim();
    let mut later = doc.features.iter().skip_while(|f| f.id != id).skip(1);
    !name.is_empty()
        && later.any(|step| {
            step.participants.iter().any(|asked| asked.trim() == name) || serde_json::to_value(&step.kind).is_ok_and(|kind| within(&kind, name))
        })
}

/// Pattern `id` of `doc` with the names its pieces have after an edit: `old` is the pattern before
/// it, with the pieces `was`, and it makes the pieces `now`. `None` when the names stay as they are.
pub fn pattern_with_names_followed(doc: &Document, id: u64, old: &Feature, was: &PatternPieces, now: &PatternPieces) -> Option<Feature> {
    let f = doc.feature(id)?;
    if !names_follow_copies(old) || !names_follow_copies(f) || was.same_copies(now) {
        return None;
    }
    let mut new = f.clone();
    let asked = highest_number_asked(doc, id, &now.source);
    let highest = |names: &[String]| names.iter().filter_map(|name| numbered_after(name, &now.source)).max().unwrap_or(1);
    let mut highest_ever = asked.max(now.others).max(highest(&old.body_names));
    // The place each piece reads its name at.
    let read: Vec<usize> = now.made.iter().copied().take(now.names.len()).collect();
    if let (Some(was_pieces), Some(now_pieces)) = (&was.pieces, &now.pieces) {
        // The old place of the copy in each new one: the same while the copies before it are the
        // same, else that of the copy with its address, or one of its own past the old ones.
        let same = was.copies.iter().zip(&now.copies).all(|(a, b)| a == b);
        let past = was.copies.len().max(old.body_names.len()).max(old.requested_body_names.len());
        let from = |place: usize| {
            if same {
                return place;
            }
            let address = now.copies.get(place);
            was.copies.iter().position(|copy| Some(copy) == address).unwrap_or(past.saturating_add(place))
        };
        let now_from: Vec<Vec<usize>> = now_pieces.iter().map(|piece| piece.iter().map(|place| from(*place)).collect()).collect();
        let first = |pieces: &[Vec<usize>], copy: usize| pieces.iter().any(|piece| piece.first() == Some(&copy));
        // One after another, the pieces have the names they were built with.
        let stored: Vec<String> = if old.pattern_names_by_place {
            old.body_names.clone()
        } else {
            was.names.iter().chain(old.body_names.iter().skip(was.names.len())).cloned().collect()
        };
        let origins: &[PatternNameOrigin] = if old.pattern_names_by_place { &old.pattern_name_origins } else { &[] };
        // Each old piece by its first copy, with the copies its name was made on.
        let named: Vec<(usize, &[usize], &[usize])> = was_pieces
            .iter()
            .filter_map(|piece| {
                let copy = *piece.first()?;
                let made_on = origins.iter().find(|kept| kept.at == copy).map_or(piece.as_slice(), |kept| kept.made_on.as_slice());
                Some((copy, piece.as_slice(), made_on))
            })
            .collect();
        let shares = |a: &[usize], b: &[usize]| a.iter().any(|copy| b.contains(copy));
        let starting = |copy: usize| now_from.iter().find(|piece| piece.first() == Some(&copy));
        let own = own_names(&stored, old.pattern_names_by_place, was, was_pieces);
        let unnamed = |copy: usize| own.get(copy).is_none_or(|name| name.trim().is_empty());
        // Pieces that share a copy, but not their first: the first copies, before and after. The
        // copies a name was made on go before the others of its piece.
        let mut follow: Vec<(usize, usize)> = Vec::new();
        for by_made_on in [true, false] {
            if !by_made_on && origins.is_empty() {
                break;
            }
            for piece in &now_from {
                let Some(to) = piece.first().copied().filter(|to| !first(was_pieces, *to) && !follow.iter().any(|(_, y)| y == to)) else {
                    continue;
                };
                let name = named.iter().find(|&&(copy, all, made_on)| {
                    shares(if by_made_on { made_on } else { all }, piece)
                        && !follow.iter().any(|(x, _)| *x == copy)
                        // A name whose copy still starts a piece stays there, unless that piece has none of
                        // the copies it was made on; then it goes to one that has, if no name waits there.
                        && starting(copy).is_none_or(|left| by_made_on && !shares(made_on, left) && unnamed(to))
                });
                if let Some((copy, ..)) = name {
                    follow.push((*copy, to));
                }
            }
        }
        let moved = |stored: &[String]| {
            let mut own = own_names(stored, old.pattern_names_by_place, was, was_pieces);
            for (copy, to) in &follow {
                let name = own.get_mut(*copy).map(std::mem::take).unwrap_or_default();
                set(&mut own, *to, name);
            }
            if !same {
                own = (0..now.copies.len()).map(|place| own.get(from(place)).cloned().unwrap_or_default()).collect();
            }
            let mut names = own.clone();
            for (copy, place) in stored_at(now_pieces, &now.made) {
                set(&mut names, place, own.get(copy).cloned().unwrap_or_default());
            }
            Feature::requests(&names)
        };
        highest_ever = highest_ever.max(highest(&stored));
        new.body_names = moved(&stored);
        new.requested_body_names = moved(&old.requested_body_names);
        // Where each name on another copy than its own comes from, now.
        let place = |copy: usize| if same { Some(copy) } else { (0..now.copies.len()).find(|place| from(*place) == copy) };
        let origin = |at: usize, own: usize, made_on: &[usize]| -> Option<PatternNameOrigin> {
            // Back on its own copy it is a name like the others.
            if at == own {
                return None;
            }
            // While its copy starts no piece the name waits, and no step can be made on it.
            let left = made_on.iter().copied().filter(|copy| starting(at).is_none_or(|piece| piece.contains(copy)));
            let made_on: Vec<usize> = left.filter_map(place).collect();
            // On none of them any more, it stays where it is.
            (!made_on.is_empty()).then_some(PatternNameOrigin { at: place(at)?, own: place(own)?, made_on })
        };
        // Without a later step on it, a name was made on no copies it could go back to.
        let has_steps = |copy: usize| own.get(copy).is_some_and(|name| asked_for_later(doc, id, name));
        let of_pieces = named.iter().filter_map(|&(copy, _, made_on)| {
            let at = follow.iter().find(|(x, _)| *x == copy).map_or(copy, |(_, to)| *to);
            origin(at, origins.iter().find(|kept| kept.at == copy).map_or(copy, |kept| kept.own), made_on).filter(|_| has_steps(copy))
        });
        let waiting = origins
            .iter()
            .filter(|kept| !first(was_pieces, kept.at) && !follow.iter().any(|(_, to)| *to == kept.at))
            .filter_map(|kept| origin(kept.at, kept.own, &kept.made_on).filter(|_| has_steps(kept.at)));
        new.pattern_name_origins = of_pieces.chain(waiting).collect();
    } else {
        // Which piece is which isn't certain, so none keeps a name a later step could ask for.
        highest_ever = highest_ever.max(highest(&was.names));
        new.body_names = Vec::new();
        new.requested_body_names = Vec::new();
        new.pattern_name_origins = Vec::new();
    }
    // A piece without a name isn't given the number of one that had it, or that a step asks for.
    for place in read {
        if new.body_names.get(place).is_none_or(|name| name.trim().is_empty()) {
            highest_ever = highest_ever.saturating_add(1);
            set(&mut new.body_names, place, format!("{} ({highest_ever})", now.source.trim()));
        }
    }
    new.pattern_names_by_place = true;
    new.pattern_names_in_order = false;
    let same = new.body_names == f.body_names
        && new.requested_body_names == f.requested_body_names
        && new.pattern_names_by_place == f.pattern_names_by_place
        && new.pattern_name_origins == f.pattern_name_origins
        && new.pattern_names_in_order == f.pattern_names_in_order;
    (!same).then_some(new)
}
