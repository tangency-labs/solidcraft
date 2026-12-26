//! What changed between two states of a sheet: every object that came, went, moved or reads or
//! looks different, each named once ([`compare`]).
//!
//! 1. **Objects are paired** by kind and id, as two states of one drawing keep them. Two sheets that
//!    share no id are paired by kind, then by equal text or an equal look, then by place.
//! 2. **A pair is compared** by what it says first, then where it stands, then its lines. A dimension
//!    that moved with the same value is moved; one with another value in the same place is changed.
//! 3. A view that moved as a whole is one move. Its lines are compared after the move is taken out
//!    ([`best_aligned`]), and what is drawn for it and moved with it hasn't moved. How a line is cut
//!    up is no change, and neither is the gap a centre line leaves for a text.
//! 4. What one of the sheets couldn't draw, or neither, is never a change: it is left out with its
//!    reason ([`Uncompared`]), and so is all that is drawn for it.
//!
//! Lengths are millimetres on paper, as in the scene. The measuring is [`cad_geom::line_changes`]'.

use std::collections::{HashMap, HashSet};

use cad_geom::line_changes::{Baseline, DrawnLine, LineChanges, best_aligned, line_changes, nearest_pairs, shifted, without_gaps};
pub use cad_geom::line_changes::{TooDetailed, Work};
use cad_values::{Loop2, Seg2, Vec2};

use super::text::TextRun;
use super::{Clip, Group, Item, ObjectKind, Picture};
use crate::Aabb2;
use crate::prelude::*;

/// How near an object with another text or look must stand to be the same object changed, between
/// two sheets that share no id, in millimetres.
const NEAR_MM: f64 = 10.0;
/// And how near a view.
const NEAR_VIEW_MM: f64 = 50.0;
/// How near a text must stand to be the one that was there, changed: about a line of text.
const SAME_CELL_MM: f64 = 4.0;
/// The widest gap between two runs of one line of text, in millimetres, and the least that reads as
/// a space.
const RUN_GAP_MM: f64 = 5.0;
const SPACE_MM: f64 = 0.5;

/// One of the two sheets.
pub struct Sheet<'a> {
    pub size_mm: Vec2,
    /// What is on it, cut to its clips ([`super::Prepared::groups`]).
    pub groups: &'a [Group],
    /// What is known of its objects beside their marks. One it doesn't name is known by its marks.
    pub known: Vec<Known>,
}

/// What an object is beside the marks it draws.
#[derive(Clone, Debug, PartialEq)]
pub struct Known {
    pub object: u64,
    pub kind: ObjectKind,
    /// The view it is drawn for and moves with.
    pub view: Option<u64>,
    /// What it says, when its marks don't spell it: a feature control frame's symbols are lines.
    pub words: Option<String>,
    /// Why it isn't on the sheet as it should be: then it is never compared, not even with one the
    /// other sheet misses for the same reason. Given for a view's own centre marks, by the view's id,
    /// only the marks that are drawn are, when both sheets miss some for one reason.
    pub missing: Option<String>,
    /// Where it would stand.
    pub place: Option<Aabb2>,
}

impl Known {
    pub fn new(object: u64, kind: ObjectKind, view: Option<u64>) -> Known {
        Known { object, kind, view, words: None, missing: None, place: None }
    }
}

/// What became of an object. In the order the changes are listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum State {
    /// On both sheets, saying or looking otherwise.
    Changed,
    /// Only on the newer sheet.
    Added,
    /// Only on the older sheet.
    Removed,
    /// The same on both sheets, in another place.
    Moved,
}

/// One object that is not as it was.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub kind: ObjectKind,
    pub state: State,
    /// Its id on the older sheet and on the newer.
    pub old: Option<u64>,
    pub new: Option<u64>,
    /// The view it is drawn for, on the newer sheet, or on the older for one that is gone.
    pub view: Option<u64>,
    /// What it said and says: both for a text that changed, one for an object that came or went, and
    /// what it says for one that says the same.
    pub was: Option<String>,
    pub is: Option<String>,
    /// Where to look for it: the middle of its text, or of the lines that differ.
    pub at: Option<Vec2>,
    /// How it moved, apart from its view.
    pub moved: Option<Vec2>,
    /// Its lines that went, came and are drawn in another style.
    pub lines: Option<Lines>,
    /// The centre marks and centre lines a view draws by itself that went and came. One that only
    /// grew with its circle isn't counted.
    pub marks: Option<(usize, usize)>,
    /// The texts of a table, a title block or a sketch that differ.
    pub texts: Vec<TextChange>,
    /// Whether its picture shows something else.
    pub picture: bool,
}

/// Whole lines that differ, however they are cut up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lines {
    pub removed: usize,
    pub added: usize,
    pub restyled: usize,
}

/// One text of an object that holds several: what it was, what it is, and where. Both are the same
/// for one that is lettered otherwise, or stands a little off.
#[derive(Clone, Debug, PartialEq)]
pub struct TextChange {
    pub was: Option<String>,
    pub is: Option<String>,
    pub at: Vec2,
}

/// An object left out of the comparison.
#[derive(Clone, Debug, PartialEq)]
pub struct Uncompared {
    pub kind: ObjectKind,
    pub old: Option<u64>,
    pub new: Option<u64>,
    pub view: Option<u64>,
    pub why: Why,
}

/// Why an object is left out.
#[derive(Clone, Debug, PartialEq)]
pub enum Why {
    /// The older sheet, the newer one or both don't show it as it is, each with its reason.
    Missing { older: Option<String>, newer: Option<String> },
    /// Its shaded picture can't be told from the other sheet's. The rest of it is compared.
    Picture,
}

/// What differs between two sheets.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Differences {
    /// By state, then in the order the newer sheet paints them; what is gone in the older's.
    pub changes: Vec<Change>,
    pub uncompared: Vec<Uncompared>,
}

/// Compares `older` with `newer`: lines and texts within `tol` of each other are in the same place.
/// `same_picture` tells whether a picture of the older sheet shows what one of the newer does, by
/// their sources, or that it can't tell.
pub fn compare(
    older: &Sheet<'_>,
    newer: &Sheet<'_>,
    tol: f64,
    same_picture: &dyn Fn(&Picture, &Picture) -> Option<bool>,
    work: &mut Work,
) -> Result<Differences, TooDetailed> {
    let mut styles = Styles::default();
    let old = Object::all(older, &mut styles);
    let new = Object::all(newer, &mut styles);
    let pairs = pair(&old, &new, tol, work)?;
    let mut out = Differences::default();
    // How each view of the newer sheet moved, and the views that aren't compared.
    let mut moves: HashMap<u64, Vec2> = HashMap::new();
    let mut blank = (HashSet::new(), HashSet::new());
    let pairs = pairs.into_iter().map(|(a, b)| (a.and_then(|i| old.get(i)), b.and_then(|i| new.get(i))));
    // The views first: what is drawn for them follows from what became of them.
    let (views, rest): (Vec<_>, Vec<_>) = pairs.partition(|(a, b)| a.or(*b).is_some_and(|object| object.kind == ObjectKind::View));
    for (a, b) in views.into_iter().chain(rest) {
        // All that is drawn for a view that isn't compared goes with it.
        let of_blank = |object: Option<&Object<'_>>, blank: &HashSet<u64>| object.and_then(|o| o.view).is_some_and(|view| blank.contains(&view));
        if of_blank(a, &blank.0) || of_blank(b, &blank.1) {
            continue;
        }
        let missing = |object: Option<&Object<'_>>| object.and_then(|o| o.missing.clone());
        let Some(kind) = a.or(b).map(|o| o.kind) else { continue };
        let left_out = |why| Uncompared { kind, old: a.map(|o| o.object), new: b.map(|o| o.object), view: b.or(a).and_then(|o| o.view), why };
        let (older, newer) = (missing(a), missing(b));
        if older.is_some() || newer.is_some() {
            if kind == ObjectKind::View {
                blank.0.extend(a.map(|o| o.object));
                blank.1.extend(b.map(|o| o.object));
            }
            out.uncompared.push(left_out(Why::Missing { older, newer }));
            continue;
        }
        match (a, b) {
            (Some(a), Some(b)) => {
                let with_view = b.view.and_then(|view| moves.get(&view)).copied().unwrap_or(Vec2::ZERO);
                let met = Met { a, b, with_view, tol, same_picture };
                let (change, by) = met.compare(work)?;
                if kind == ObjectKind::View {
                    moves.insert(b.object, by);
                }
                out.changes.extend(change);
                if a.pictures.len() == b.pictures.len() && met.pictures(by).is_none() {
                    out.uncompared.push(left_out(Why::Picture));
                }
                if a.marks_missing.is_some() || b.marks_missing.is_some() {
                    let why = Why::Missing { older: a.marks_missing.clone(), newer: b.marks_missing.clone() };
                    out.uncompared.push(Uncompared { kind: ObjectKind::CentreMark, view: Some(b.object), ..left_out(why) });
                }
            }
            (Some(gone), None) => out.changes.push(gone.alone(State::Removed)),
            (None, Some(come)) => out.changes.push(come.alone(State::Added)),
            (None, None) => {}
        }
    }
    size_change(older.size_mm, newer.size_mm, tol, &mut out.changes);
    out.changes.sort_by_key(|change| change.state);
    Ok(out)
}

/// Says in the sheet border's change, or in one of its own, that the paper has another size.
fn size_change(old: Vec2, new: Vec2, tol: f64, changes: &mut Vec<Change>) {
    let same = |a: f64, b: f64| (a - b).abs() <= tol;
    if same(old.x, new.x) && same(old.y, new.y) {
        return;
    }
    let said = |size: Vec2| Some(format!("{} × {} mm", size.x, size.y));
    let at = changes.iter().position(|change| change.kind == ObjectKind::SheetBorder).unwrap_or(changes.len());
    if at == changes.len() {
        changes.push(Change::new(ObjectKind::SheetBorder, State::Changed));
    }
    if let Some(change) = changes.get_mut(at) {
        (change.state, change.was, change.is) = (State::Changed, said(old), said(new));
    }
}

impl Change {
    /// How far it moved, apart from its view.
    pub fn moved_mm(&self) -> Option<f64> {
        self.moved.map(|by| by.len())
    }

    fn new(kind: ObjectKind, state: State) -> Change {
        Change {
            kind,
            state,
            old: None,
            new: None,
            view: None,
            was: None,
            is: None,
            at: None,
            moved: None,
            lines: None,
            marks: None,
            texts: Vec::new(),
            picture: false,
        }
    }
}

/// The line styles both sheets use, by number: a width and a dash pattern in micrometres, or none
/// for the outline of a fill.
#[derive(Default)]
struct Styles(HashMap<Option<(i64, Vec<i64>)>, u32>);

impl Styles {
    fn number(&mut self, style: Option<(f64, &[f64])>) -> u32 {
        let whole = |mm: f64| (mm * 1000.0).round() as i64;
        let next = u32::try_from(self.0.len()).unwrap_or(u32::MAX);
        *self.0.entry(style.map(|(width, dashes)| (whole(width), dashes.iter().map(|mm| whole(*mm)).collect()))).or_insert(next)
    }
}

/// One line of text: what it says, where it stands and how it is lettered.
#[derive(Clone, Debug, PartialEq)]
struct Words {
    text: String,
    at: Baseline,
    /// Its stretches in one font, size and lean, in order.
    lettering: Vec<Lettering>,
}

/// So many characters in a row in one font, size and lean, blanks not counted.
#[derive(Clone, Debug, PartialEq)]
struct Lettering {
    font: [u8; 32],
    /// Millimetres per font unit: its size.
    scale: f64,
    slant: f64,
    chars: usize,
}

impl Words {
    fn new(run: &TextRun, at: Baseline) -> Words {
        let mut words = Words { text: String::new(), at, lettering: Vec::new() };
        words.push(&run.text, run);
        words
    }

    /// Adds `text`, lettered as `run` is.
    fn push(&mut self, text: &str, run: &TextRun) {
        self.text.push_str(text);
        let chars = text.chars().filter(|c| !c.is_whitespace()).count();
        match self.lettering.last_mut() {
            Some(last) if (last.font, last.scale, last.slant) == (run.font, run.scale, run.slant) => last.chars += chars,
            _ if chars == 0 => {}
            _ => self.lettering.push(Lettering { font: run.font, scale: run.scale, slant: run.slant, chars }),
        }
    }
}

/// An object of a sheet with all its marks.
struct Object<'a> {
    kind: ObjectKind,
    object: u64,
    /// Whether it is the mark a detail or a section view draws on the view it is taken from. That
    /// has its view's id, and so has the view's label.
    on_parent: bool,
    view: Option<u64>,
    missing: Option<String>,
    said: Option<String>,
    lines: Vec<DrawnLine>,
    texts: Vec<Words>,
    pictures: Vec<&'a Picture>,
    /// The centre marks a view draws by itself, each with its gaps closed.
    marks: Vec<Vec<DrawnLine>>,
    /// Why it doesn't draw them all.
    marks_missing: Option<String>,
    bounds: Aabb2,
}

impl<'a> Object<'a> {
    /// The objects of `sheet` in the order it paints them, then those it doesn't show.
    fn all(sheet: &Sheet<'a>, styles: &mut Styles) -> Vec<Object<'a>> {
        let known: HashMap<(ObjectKind, u64), &Known> = sheet.known.iter().map(|known| ((known.kind, known.object), known)).collect();
        let views: HashSet<u64> = sheet
            .groups
            .iter()
            .map(|group| (group.kind, group.object))
            .chain(sheet.known.iter().map(|known| (known.kind, known.object)))
            .filter_map(|(kind, object)| (kind == ObjectKind::View).then_some(object))
            .collect();
        let mut out: Vec<Object<'a>> = Vec::new();
        let mut at: HashMap<(ObjectKind, u64, bool), usize> = HashMap::new();
        let mut place = |out: &mut Vec<Object<'a>>, kind: ObjectKind, object: u64, on_parent: bool| {
            *at.entry((kind, object, on_parent)).or_insert_with(|| {
                let known = known.get(&(kind, object));
                let own = matches!(kind, ObjectKind::ViewLabel).then_some(object);
                out.push(Object {
                    kind,
                    object,
                    on_parent,
                    view: if on_parent { None } else { known.and_then(|known| known.view).or(own) },
                    missing: known.and_then(|known| known.missing.clone()),
                    said: known.and_then(|known| known.words.clone()),
                    lines: Vec::new(),
                    texts: Vec::new(),
                    pictures: Vec::new(),
                    marks: Vec::new(),
                    marks_missing: None,
                    bounds: Aabb2::EMPTY,
                });
                out.len() - 1
            })
        };
        // A view's own centre marks have its id.
        let own_mark = |kind: ObjectKind, object: u64| matches!(kind, ObjectKind::CentreMark | ObjectKind::CentreLine) && views.contains(&object);
        for group in sheet.groups {
            let own_mark = own_mark(group.kind, group.object);
            let strokes = group.items.iter().any(|item| matches!(item, Item::Stroke { .. }));
            let kind = if own_mark { ObjectKind::View } else { group.kind };
            let index = place(&mut out, kind, group.object, kind == ObjectKind::ViewLabel && strokes);
            let Some(object) = out.get_mut(index) else { continue };
            if own_mark {
                let mut mark = Vec::new();
                group.items.iter().for_each(|item| add_lines(item, styles, &mut mark));
                object.marks.push(mark);
            } else {
                group.items.iter().for_each(|item| object.add(item, styles));
            }
        }
        for known in &sheet.known {
            if own_mark(known.kind, known.object) {
                let index = place(&mut out, ObjectKind::View, known.object, false);
                if let Some(view) = out.get_mut(index) {
                    view.marks_missing = known.missing.clone();
                }
                continue;
            }
            let index = place(&mut out, known.kind, known.object, false);
            if let (Some(object), Some(place)) = (out.get_mut(index), known.place)
                && object.bounds.is_empty()
            {
                object.bounds = place;
            }
        }
        out
    }

    fn add(&mut self, item: &'a Item, styles: &mut Styles) {
        let from = self.lines.len();
        add_lines(item, styles, &mut self.lines);
        for line in self.lines.iter().skip(from) {
            self.bounds = self.bounds.union(&line.seg.bounds());
        }
        match item {
            Item::Text(run) => {
                let at = Baseline::new(run.origin, run.angle, run.reach());
                self.bounds.add(at.start);
                self.bounds.add(at.end);
                let goes_on = self.texts.last_mut().and_then(|last| last.at.gap_to(&at, RUN_GAP_MM).map(|gap| (last, gap)));
                match goes_on {
                    Some((last, gap)) => {
                        if gap >= SPACE_MM && !last.text.ends_with(' ') && !run.text.starts_with(' ') {
                            last.push(" ", run);
                        }
                        last.push(&run.text, run);
                        last.at.end = at.end;
                    }
                    None => self.texts.push(Words::new(run, at)),
                }
            }
            Item::Picture(picture) => {
                self.bounds = self.bounds.union(&picture.rect);
                self.pictures.push(picture);
            }
            Item::Stroke { .. } | Item::Fill { .. } => {}
        }
    }

    /// Whether it is read as one text, with lines that serve it. The others are drawings, with texts
    /// in them.
    fn is_text(&self) -> bool {
        match self.kind {
            ObjectKind::Dimension
            | ObjectKind::Note
            | ObjectKind::Balloon
            | ObjectKind::RevisionTag
            | ObjectKind::FeatureFrame
            | ObjectKind::DatumFeature
            | ObjectKind::WeldAnnotation
            | ObjectKind::Provenance => true,
            ObjectKind::ViewLabel => !self.on_parent,
            ObjectKind::SheetBorder
            | ObjectKind::DrawingBorder
            | ObjectKind::TitleBlock
            | ObjectKind::PartsList
            | ObjectKind::RevisionTable
            | ObjectKind::SheetImage
            | ObjectKind::View
            | ObjectKind::CentreMark
            | ObjectKind::CentreLine
            | ObjectKind::Sketch
            | ObjectKind::Fill
            | ObjectKind::PlacedSymbol => false,
        }
    }

    /// What it says: its words where they are known, else its texts, line by line.
    fn says(&self) -> Option<String> {
        if self.said.is_some() {
            return self.said.clone();
        }
        let text = self.texts.iter().map(|words| words.text.as_str()).collect::<Vec<_>>().join("\n");
        (self.is_text() && !text.is_empty()).then_some(text)
    }

    /// Where to look for it: the middle of its first text for one that is read, else of all of it.
    fn middle(&self) -> Option<Vec2> {
        let text = self.texts.first().filter(|_| self.is_text()).map(|words| words.at.middle());
        text.or_else(|| (!self.bounds.is_empty()).then(|| self.bounds.center()))
    }

    /// The change of one that is on one sheet only.
    fn alone(&self, state: State) -> Change {
        let gone = state == State::Removed;
        let says = self.says();
        Change {
            old: gone.then_some(self.object),
            new: (!gone).then_some(self.object),
            view: self.view,
            was: says.clone().filter(|_| gone),
            is: says.filter(|_| !gone),
            at: self.middle(),
            ..Change::new(self.kind, state)
        }
    }

    /// Its lines, with the gaps closed that texts cut into a centre mark.
    fn whole_lines(&self, tol: f64, work: &mut Work) -> Result<Vec<DrawnLine>, TooDetailed> {
        match self.kind {
            ObjectKind::CentreMark | ObjectKind::CentreLine => without_gaps(&self.lines, tol, work),
            // The outline of what a picture is cut to stands for it where only its place matters.
            ObjectKind::SheetImage => Ok(self.pictures.iter().flat_map(|picture| outline(picture)).collect()),
            _ => Ok(self.lines.clone()),
        }
    }
}

/// The lines of `item`, each with its style.
fn add_lines(item: &Item, styles: &mut Styles, out: &mut Vec<DrawnLine>) {
    match item {
        Item::Stroke { path, width_mm, pattern, .. } => {
            let style = styles.number(Some((*width_mm, pattern.as_ref().map_or(&[], |dashes| &dashes.lengths_mm))));
            out.extend(path.iter().map(|seg| DrawnLine { seg: *seg, style }));
        }
        Item::Fill { region } => {
            let style = styles.number(None);
            out.extend(region.loops().flat_map(|ring| &ring.segs).map(|seg| DrawnLine { seg: *seg, style }));
        }
        Item::Text(_) | Item::Picture(_) => {}
    }
}

/// The edge of what `picture` shows of itself.
fn outline(picture: &Picture) -> Vec<DrawnLine> {
    let rectangle = |min: Vec2, max: Vec2| Loop2::polygon(&[min, Vec2::new(max.x, min.y), max, Vec2::new(min.x, max.y)]).segs;
    let segs = match picture.clip {
        Some(Clip::Circle { center, radius }) => vec![Seg2::Arc { center, radius, start: 0.0, sweep: std::f64::consts::TAU }],
        Some(Clip::Rect { min, max }) => rectangle(min, max),
        None => rectangle(picture.rect.min, picture.rect.max),
    };
    segs.into_iter().map(|seg| DrawnLine { seg, style: 0 }).collect()
}

/// An object as both sheets have it.
struct Met<'a, 'b> {
    a: &'b Object<'a>,
    b: &'b Object<'a>,
    /// How the view it is drawn for moved.
    with_view: Vec2,
    tol: f64,
    same_picture: &'b dyn Fn(&Picture, &Picture) -> Option<bool>,
}

impl Met<'_, '_> {
    /// What differs, and how all of it moved on paper.
    fn compare(&self, work: &mut Work) -> Result<(Option<Change>, Vec2), TooDetailed> {
        let (a, b) = (self.a, self.b);
        let mut change = Change { old: Some(a.object), new: Some(b.object), view: b.view, ..Change::new(b.kind, State::Changed) };
        let (was, is) = (a.says(), b.says());
        let reworded = was != is;
        // Its view's move is taken out first: it is where it was when it went along.
        let old_lines: Vec<DrawnLine> = a.whole_lines(self.tol, work)?.iter().map(|line| shifted(line, self.with_view)).collect();
        let new_lines = b.whole_lines(self.tol, work)?;
        let mut differs = reworded;
        let own = match self.text_move().filter(|_| a.is_text()) {
            Some(own) => {
                // Lines serve the text: they follow it where it goes, and aren't asked then.
                if !reworded && own.len() <= self.tol {
                    differs |= self.set_lines(&mut change, &line_changes(&old_lines, &new_lines, self.tol, work)?);
                }
                differs |= !reworded && self.relettered(own);
                own
            }
            None => {
                let (own, lines) = best_aligned(&old_lines, &new_lines, self.tol, work)?;
                if !a.is_text() || (!reworded && own.len() <= self.tol) {
                    differs |= self.set_lines(&mut change, &lines);
                }
                if !a.is_text() {
                    self.set_texts(&mut change, own + self.with_view, work)?;
                    differs |= !change.texts.is_empty();
                }
                differs |= a.marks_missing == b.marks_missing && self.set_marks(&mut change, own + self.with_view, work)?;
                own
            }
        };
        let by = own + self.with_view;
        // A sheet's image has no lines of its own: only its outline was compared, for its size.
        change.picture = self.pictures(by) == Some(false) || (b.kind == ObjectKind::SheetImage && change.lines.take().is_some());
        differs |= change.picture;
        // It moved on its own unless it went with its view or stayed where it was on paper.
        let moved = by.len() > self.tol && own.len() > self.tol;
        change.moved = moved.then_some(own);
        change.at = change.at.or_else(|| b.middle());
        change.was = was.filter(|_| reworded);
        change.is = is;
        if !differs {
            change.state = State::Moved;
        }
        Ok(((differs || moved).then_some(change), by))
    }

    /// How its first or its last line of text moved apart from its view, whichever moved less; none
    /// when either sheet has no text for it.
    fn text_move(&self) -> Option<Vec2> {
        let along = |a: Option<&Words>, b: Option<&Words>| Some(a?.at.shifted(self.with_view).move_to(&b?.at));
        let ends = [along(self.a.texts.first(), self.b.texts.first()), along(self.a.texts.last(), self.b.texts.last())];
        ends.into_iter().flatten().min_by(|a, b| a.len2().total_cmp(&b.len2()))
    }

    /// Whether a text that reads the same is set otherwise once it moved by `own` apart from its view:
    /// its lines broken elsewhere, turned, in another size, font or lean.
    fn relettered(&self, own: Vec2) -> bool {
        let by = own + self.with_view;
        let (a, b) = (&self.a.texts, &self.b.texts);
        let alike = |(a, b): (&Words, &Words)| a.lettering == b.lettering && a.text == b.text && a.at.shifted(by).is_at(&b.at, self.tol);
        a.len() != b.len() || !a.iter().zip(b).all(alike)
    }

    /// Puts the lines that differ in `change`, and says whether any do.
    fn set_lines(&self, change: &mut Change, lines: &LineChanges) -> bool {
        if lines.is_none() {
            return false;
        }
        let all = lines.removed_box.union(&lines.added_box);
        change.at = (!all.is_empty()).then(|| all.center());
        change.lines = Some(Lines { removed: lines.removed, added: lines.added, restyled: lines.restyled });
        true
    }

    /// Puts the texts in it that differ once the older ones moved by `by` in `change`: one that reads
    /// the same in another font or size, and one near a text that is gone, which is that one changed.
    /// One that only stands elsewhere is listed when nothing else of the object differs: where a row
    /// came or went, the others make room for it.
    fn set_texts(&self, change: &mut Change, by: Vec2, work: &mut Work) -> Result<(), TooDetailed> {
        let here = |words: &Words| words.at.middle();
        let old: Vec<Words> = self.a.texts.iter().map(|words| Words { at: words.at.shifted(by), ..words.clone() }).collect();
        let new = &self.b.texts;
        let (mut gone, mut come) = (vec![true; old.len()], vec![true; new.len()]);
        // The same text, nearest first, wherever it stands.
        let mut by_text: HashMap<&str, (Vec<usize>, Vec<usize>)> = HashMap::new();
        for (at, words) in old.iter().enumerate() {
            by_text.entry(&words.text).or_default().0.push(at);
        }
        for (at, words) in new.iter().enumerate() {
            by_text.entry(&words.text).or_default().1.push(at);
        }
        let mut texts: Vec<_> = by_text.into_values().collect();
        texts.sort();
        let points = |of: &[Words], which: &[usize]| which.iter().filter_map(|i| of.get(*i)).map(here).collect::<Vec<_>>();
        let (mut twins, mut elsewhere): (Vec<(usize, usize)>, Vec<(usize, usize)>) = Default::default();
        for (from, to) in &texts {
            for (i, j) in nearest_anywhere(&points(&old, from), &points(new, to), work)? {
                let (Some(&i), Some(&j)) = (from.get(i), to.get(j)) else { continue };
                let (Some(a), Some(b)) = (old.get(i), new.get(j)) else { continue };
                set(&mut gone, i, false);
                set(&mut come, j, false);
                if a.lettering != b.lettering {
                    twins.push((i, j));
                } else if !a.at.is_at(&b.at, self.tol) {
                    elsewhere.push((i, j));
                }
            }
        }
        if change.lines.is_none() && twins.is_empty() && !gone.iter().chain(&come).any(|left| *left) {
            for (i, j) in elsewhere {
                set(&mut gone, i, true);
                set(&mut come, j, true);
            }
        }
        let left = |flags: &[bool]| flags.iter().enumerate().filter_map(|(at, left)| left.then_some(at)).collect::<Vec<_>>();
        let (from, to) = (left(&gone), left(&come));
        // What stands where another text stood is that one changed, by the end that stayed.
        let starts = |of: &[Words], which: &[usize]| which.iter().filter_map(|i| of.get(*i)).map(|words| words.at.start).collect::<Vec<_>>();
        let ends = |of: &[Words], which: &[usize]| which.iter().filter_map(|i| of.get(*i)).map(|words| words.at.end).collect::<Vec<_>>();
        for (a, b) in [(points(&old, &from), points(new, &to)), (starts(&old, &from), starts(new, &to)), (ends(&old, &from), ends(new, &to))] {
            for (i, j) in nearest_pairs(&a, &b, SAME_CELL_MM, work)? {
                if let (Some(i), Some(j)) = (from.get(i), to.get(j))
                    && gone.get(*i) == Some(&true)
                    && come.get(*j) == Some(&true)
                {
                    set(&mut gone, *i, false);
                    set(&mut come, *j, false);
                    twins.push((*i, *j));
                }
            }
        }
        twins.sort_by_key(|(_, j)| *j);
        for (i, j) in twins {
            if let (Some(was), Some(is)) = (old.get(i), new.get(j)) {
                change.texts.push(TextChange { was: Some(was.text.clone()), is: Some(is.text.clone()), at: here(is) });
            }
        }
        for is in left(&come).into_iter().filter_map(|j| new.get(j)) {
            change.texts.push(TextChange { was: None, is: Some(is.text.clone()), at: here(is) });
        }
        for was in left(&gone).into_iter().filter_map(|i| old.get(i)) {
            change.texts.push(TextChange { was: Some(was.text.clone()), is: None, at: here(was) });
        }
        change.at = change.at.or_else(|| change.texts.first().map(|text| text.at));
        Ok(())
    }

    /// Counts the centre marks a view draws by itself that differ once it moved by `by`, and says
    /// whether any do. One on the same centre whose circle has another size now only follows it.
    fn set_marks(&self, change: &mut Change, by: Vec2, work: &mut Work) -> Result<bool, TooDetailed> {
        let whole = |marks: &[Vec<DrawnLine>], by: Vec2, work: &mut Work| -> Result<Vec<Vec<DrawnLine>>, TooDetailed> {
            let moved = |mark: &Vec<DrawnLine>| mark.iter().map(|line| shifted(line, by)).collect::<Vec<_>>();
            marks.iter().map(|mark| without_gaps(&moved(mark), self.tol, work)).collect()
        };
        let (old, new) = (whole(&self.a.marks, by, work)?, whole(&self.b.marks, Vec2::ZERO, work)?);
        let centres = |marks: &[Vec<DrawnLine>]| marks.iter().map(|mark| bounds(mark).center()).collect::<Vec<_>>();
        let (from, to) = (centres(&old), centres(&new));
        let pairs = nearest_pairs(&from, &to, self.tol, work)?;
        let (mut removed, mut added) = (old.len() - pairs.len(), new.len() - pairs.len());
        for (i, j) in pairs {
            let (Some(a), Some(b), Some(centre)) = (old.get(i), new.get(j), to.get(j)) else { continue };
            if line_changes(a, b, self.tol, work)?.is_none() {
                continue;
            }
            work.spend((self.a.lines.len() + self.b.lines.len()) as u64)?;
            let (was, is) = (radii(&self.a.lines, *centre - by, self.tol), radii(&self.b.lines, *centre, self.tol));
            if was.len() == is.len() && was.iter().zip(&is).all(|(was, is)| (was - is).abs() <= self.tol) {
                (removed, added) = (removed + 1, added + 1);
            }
        }
        if (removed, added) == (0, 0) {
            return Ok(false);
        }
        change.marks = Some((removed, added));
        Ok(true)
    }

    /// Whether its pictures show the same once the older ones moved by `by`: none when that can't be
    /// told.
    fn pictures(&self, by: Vec2) -> Option<bool> {
        let (a, b) = (&self.a.pictures, &self.b.pictures);
        if a.len() != b.len() {
            return Some(false);
        }
        let mut told = Some(true);
        for (a, b) in a.iter().zip(b) {
            let same = |a: Vec2, b: Vec2| (a + by).dist(b) <= self.tol;
            // An image's place was compared by its outline.
            let there = self.b.kind == ObjectKind::SheetImage || (same(a.rect.min, b.rect.min) && same(a.rect.max, b.rect.max));
            if !there || a.opacity != b.opacity {
                return Some(false);
            }
            match (self.same_picture)(a, b) {
                Some(true) => {}
                Some(false) => return Some(false),
                None => told = None,
            }
        }
        told
    }
}

/// Which object of `old` is which of `new`, by place in each, in `new`'s order, then those only `old`
/// has.
fn pair(old: &[Object<'_>], new: &[Object<'_>], tol: f64, work: &mut Work) -> Result<Vec<(Option<usize>, Option<usize>)>, TooDetailed> {
    let mut pairs = Pairs { old: Placed::of(old), new: Placed::of(new), to: vec![None; old.len()], from: vec![None; new.len()] };
    let by_id: HashMap<_, usize> = old.iter().enumerate().map(|(i, o)| ((o.kind, o.object, o.on_parent), i)).collect();
    for (j, object) in new.iter().enumerate() {
        if let Some(i) = by_id.get(&(object.kind, object.object, object.on_parent)) {
            pairs.set(*i, j);
        }
    }
    // Two states of one drawing: an id only one of them has is an object the other doesn't have,
    // unless it was made again just as it was.
    let one_drawing = pairs.from.iter().any(Option::is_some);
    // A sheet has one of each of these.
    for kind in [ObjectKind::SheetBorder, ObjectKind::DrawingBorder, ObjectKind::TitleBlock] {
        let only = |objects: &[Object<'_>]| objects.iter().position(|object| object.kind == kind);
        if let (Some(i), Some(j)) = (only(old), only(new)) {
            pairs.set(i, j);
        }
    }
    let view = |object: &Object<'_>| object.kind == ObjectKind::View;
    for views in [true, false] {
        // Those of one kind, and of one view, among themselves.
        let mut groups: HashMap<(ObjectKind, bool, Option<u64>), (Vec<usize>, Vec<usize>)> = HashMap::new();
        for (i, object) in old.iter().enumerate().filter(|(i, o)| view(o) == views && pairs.to.get(*i) == Some(&None)) {
            let on = match object.view {
                Some(on) => match pairs.view_on_new(on) {
                    Some(on) => Some(on),
                    // Its view is gone, so it is.
                    None => continue,
                },
                None => None,
            };
            groups.entry((object.kind, object.on_parent, on)).or_default().0.push(i);
        }
        for (j, object) in new.iter().enumerate().filter(|(j, o)| view(o) == views && pairs.from.get(*j) == Some(&None)) {
            groups.entry((object.kind, object.on_parent, object.view)).or_default().1.push(j);
        }
        let mut groups: Vec<_> = groups.into_values().filter(|(from, to)| !from.is_empty() && !to.is_empty()).collect();
        groups.sort();
        for (from, to) in groups {
            // Those that look alike or read alike, the nearest first.
            let mut looks: HashMap<Look, (Vec<usize>, Vec<usize>)> = HashMap::new();
            for (which, objects, new) in [(&from, old, false), (&to, new, true)] {
                let known = |object: &Object<'_>| object.missing.is_none() || object.says().is_some();
                for (at, object) in which.iter().filter_map(|at| Some((*at, objects.get(*at)?))).filter(|(_, o)| known(o)) {
                    let alike = looks.entry(object.look()).or_default();
                    if new { &mut alike.1 } else { &mut alike.0 }.push(at);
                }
            }
            let mut looks: Vec<_> = looks.into_values().collect();
            looks.sort();
            for (from, to) in &looks {
                pairs.near(from, to, if one_drawing { Some(tol) } else { None }, work)?;
            }
            if one_drawing {
                continue;
            }
            let those = |which: &[usize], objects: &[Object<'_>], are: fn(&Object<'_>) -> bool| {
                which.iter().copied().filter(|at| objects.get(*at).is_some_and(are)).collect::<Vec<_>>()
            };
            let placed = |object: &Object<'_>| object.middle().is_some();
            pairs.near(&those(&from, old, placed), &those(&to, new, placed), Some(if views { NEAR_VIEW_MM } else { NEAR_MM }), work)?;
            // What one of them couldn't draw may be any of those left over: that one neither came nor
            // went for certain.
            let missing = |object: &Object<'_>| object.missing.is_some();
            pairs.near(&those(&from, old, missing), &to, None, work)?;
            pairs.near(&from, &those(&to, new, missing), None, work)?;
        }
    }
    let of_new = pairs.from.iter().enumerate().map(|(j, i)| (*i, Some(j)));
    let gone = pairs.to.iter().enumerate().filter(|(_, to)| to.is_none()).map(|(i, _)| (Some(i), None));
    Ok(of_new.chain(gone).collect())
}

/// What makes two objects of a kind look or read alike, wherever they stand: the text of one that is
/// read, else the sizes of the lines and the texts.
type Look = (Option<String>, Vec<(u32, i64)>, Vec<String>);

impl Object<'_> {
    fn look(&self) -> Look {
        if self.is_text() && self.says().is_some() {
            return (self.says(), Vec::new(), Vec::new());
        }
        // Tenths of a millimetre: near enough to find it again, and its lines are measured then.
        let mut sizes: Vec<(u32, i64)> = self.lines.iter().map(|line| (line.style, (line.seg.length() * 10.0).round() as i64)).collect();
        sizes.sort_unstable();
        (None, sizes, self.texts.iter().map(|words| words.text.clone()).collect())
    }
}

/// Where the objects of one sheet stand, each counted from the middle of its view, in which one with
/// no place of its own is taken to stand, and which of them are its views.
struct Placed {
    places: Vec<Vec2>,
    views: HashMap<u64, usize>,
    ids: Vec<u64>,
}

impl Placed {
    fn of(objects: &[Object<'_>]) -> Placed {
        let views: HashMap<u64, usize> =
            objects.iter().enumerate().filter(|(_, o)| o.kind == ObjectKind::View).map(|(at, o)| (o.object, at)).collect();
        let middle = |object: &Object<'_>| object.middle().unwrap_or(Vec2::ZERO);
        let view = |object: &Object<'_>| object.view.and_then(|view| objects.get(*views.get(&view)?)).map_or(Vec2::ZERO, middle);
        let places = objects.iter().map(|object| object.middle().map_or(Vec2::ZERO, |at| at - view(object))).collect();
        Placed { places, ids: objects.iter().map(|object| object.object).collect(), views }
    }
}

/// The pairs found so far: each object's place on the other sheet.
struct Pairs {
    old: Placed,
    new: Placed,
    to: Vec<Option<usize>>,
    from: Vec<Option<usize>>,
}

impl Pairs {
    /// Pairs `i` of the older with `j` of the newer, when neither has a pair yet.
    fn set(&mut self, i: usize, j: usize) {
        if let (Some(to @ None), Some(from @ None)) = (self.to.get_mut(i), self.from.get_mut(j)) {
            (*to, *from) = (Some(j), Some(i));
        }
    }

    /// The id on the newer sheet of the older's view `view`.
    fn view_on_new(&self, view: u64) -> Option<u64> {
        let at = self.to.get(*self.old.views.get(&view)?).copied().flatten()?;
        self.new.ids.get(at).copied()
    }

    /// Pairs those of `from` and `to` that have no pair yet with the nearest, within `reach` or
    /// however far.
    fn near(&mut self, from: &[usize], to: &[usize], reach: Option<f64>, work: &mut Work) -> Result<(), TooDetailed> {
        let open = |which: &[usize], taken: &[Option<usize>], on: &Placed| -> (Vec<usize>, Vec<Vec2>) {
            let left = which.iter().copied().filter(|at| taken.get(*at) == Some(&None));
            left.filter_map(|at| Some((at, *on.places.get(at)?))).unzip()
        };
        let ((from, a), (to, b)) = (open(from, &self.to, &self.old), open(to, &self.from, &self.new));
        let found = match reach {
            Some(reach) => nearest_pairs(&a, &b, reach, work)?,
            None => nearest_anywhere(&a, &b, work)?,
        };
        for (i, j) in found {
            if let (Some(i), Some(j)) = (from.get(i), to.get(j)) {
                self.set(*i, *j);
            }
        }
        Ok(())
    }
}

fn set(flags: &mut [bool], at: usize, to: bool) {
    if let Some(flag) = flags.get_mut(at) {
        *flag = to;
    }
}

fn bounds(lines: &[DrawnLine]) -> Aabb2 {
    lines.iter().fold(Aabb2::EMPTY, |all, line| all.union(&line.seg.bounds()))
}

/// The radii of the arcs of `lines` round `centre`, from the least, those within `tol` as one.
fn radii(lines: &[DrawnLine], centre: Vec2, tol: f64) -> Vec<f64> {
    let round = |line: &DrawnLine| match line.seg {
        Seg2::Arc { center, radius, .. } if center.dist(centre) <= tol => Some(radius),
        _ => None,
    };
    let mut out: Vec<f64> = lines.iter().filter_map(round).collect();
    out.sort_by(f64::total_cmp);
    out.dedup_by(|a, b| *a - *b <= tol);
    out
}

/// Pairs of the nearest points however far apart: those close by first, so that a sheet full of one
/// text isn't measured each against each.
fn nearest_anywhere(old: &[Vec2], new: &[Vec2], work: &mut Work) -> Result<Vec<(usize, usize)>, TooDetailed> {
    let (mut from, mut to): (Vec<usize>, Vec<usize>) = ((0..old.len()).collect(), (0..new.len()).collect());
    let mut out = Vec::new();
    for reach in [0.1, 1.0, 10.0, 100.0, 2.0 * super::MAX_COORDINATE_MM] {
        if from.is_empty() || to.is_empty() {
            break;
        }
        let points = |of: &[Vec2], which: &[usize]| which.iter().filter_map(|i| of.get(*i)).copied().collect::<Vec<_>>();
        let pairs = nearest_pairs(&points(old, &from), &points(new, &to), reach, work)?;
        let named: Vec<(usize, usize)> = pairs.iter().filter_map(|(i, j)| Some((*from.get(*i)?, *to.get(*j)?))).collect();
        let (used, taken): (HashSet<usize>, HashSet<usize>) = named.iter().copied().unzip();
        from.retain(|i| !used.contains(i));
        to.retain(|j| !taken.contains(j));
        out.extend(named);
    }
    Ok(out)
}
