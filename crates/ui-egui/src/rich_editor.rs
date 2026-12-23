//! Editing rich text with fields in one text box (#19012, #27221): the model a text box edits a
//! [`Rich<Part>`] through, shared by the Title Block window's cells and the notes' text.
//!
//! - **The box's text** ([`shown`]) is each paragraph's runs one after another, the paragraphs a line
//!   apart, each field shown by the name the caller gives it (such as "(Mass)"). Positions in the box
//!   count characters.
//! - **A field is one piece.** An edit that takes any letter of a field's name takes the whole field,
//!   and text typed inside a name goes after the field ([`typed`]).
//! - **Typed text takes the style before it**: the letter's or field's before it in its paragraph,
//!   else the one after it, unless a style was chosen for the next letter (bold toggled with nothing
//!   selected). A line break starts a paragraph with its paragraph's own settings; taking a break
//!   away joins two paragraphs with the first one's.
//! - **What it makes keeps the rich text's rules**: runs of one style joined, a field a run of its
//!   own, an empty paragraph with no runs, and always one paragraph at least.

use std::ops::Range;

use solidcraft_engine::geom::cell::Part;
use solidcraft_engine::sketch::{List, Paragraph, Rich, Run, RunStyle};

/// How the caller shows a field in the box.
pub type Names<'a> = dyn Fn(&Part) -> String + 'a;

/// A text edited, and where the caret stands in the box's text after it.
#[derive(Clone, Debug, PartialEq)]
pub struct Edited {
    pub text: Rich<Part>,
    pub caret: usize,
}

/// A stretch of the box's text in one style: which characters, the style, and whether it is a field.
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub chars: Range<usize>,
    pub style: RunStyle,
    pub field: bool,
}

/// One piece of the text as the model edits it.
#[derive(Clone, Debug, PartialEq)]
enum Atom {
    Char(char, RunStyle),
    Field(Part, RunStyle),
    Break,
}

/// A paragraph's own settings, without its runs.
#[derive(Clone, Debug, PartialEq)]
struct Settings {
    align: Option<solidcraft_engine::sketch::TextAlign>,
    list: List,
    indent: u8,
    line_spacing: f64,
}

impl Settings {
    fn of(p: &Paragraph<Part>) -> Settings {
        Settings { align: p.align, list: p.list, indent: p.indent, line_spacing: p.line_spacing }
    }

    fn plain() -> Settings {
        Settings { align: None, list: List::None, indent: 0, line_spacing: 1.0 }
    }
}

/// The text flat: its pieces in order, the paragraphs a [`Atom::Break`] apart, with each
/// paragraph's settings (one more than the breaks).
struct Flat {
    atoms: Vec<Atom>,
    settings: Vec<Settings>,
}

impl Flat {
    fn of(text: &Rich<Part>) -> Flat {
        let mut atoms = Vec::new();
        for (at, p) in text.paragraphs.iter().enumerate() {
            if at > 0 {
                atoms.push(Atom::Break);
            }
            for run in &p.runs {
                match &run.content {
                    Part::Text(t) => atoms.extend(t.chars().map(|c| Atom::Char(c, run.style))),
                    field => atoms.push(Atom::Field(field.clone(), run.style)),
                }
            }
        }
        let mut settings: Vec<Settings> = text.paragraphs.iter().map(Settings::of).collect();
        if settings.is_empty() {
            settings.push(Settings::plain());
        }
        Flat { atoms, settings }
    }

    /// The rich text again: runs of one style joined, each field a run of its own.
    fn rich(&self) -> Rich<Part> {
        let mut paragraphs: Vec<Paragraph<Part>> = Vec::with_capacity(self.settings.len());
        let mut runs: Vec<Run<Part>> = Vec::new();
        let mut at = 0;
        let mut close = |runs: &mut Vec<Run<Part>>, at: usize| {
            let s = self.settings.get(at).cloned().unwrap_or_else(Settings::plain);
            paragraphs.push(Paragraph { runs: std::mem::take(runs), align: s.align, list: s.list, indent: s.indent, line_spacing: s.line_spacing });
        };
        for atom in &self.atoms {
            match atom {
                Atom::Break => {
                    close(&mut runs, at);
                    at += 1;
                }
                Atom::Field(part, style) => runs.push(Run { content: part.clone(), style: *style }),
                Atom::Char(c, style) => match runs.last_mut() {
                    Some(Run { content: Part::Text(t), style: last }) if last == style => t.push(*c),
                    _ => runs.push(Run { content: Part::Text(c.to_string()), style: *style }),
                },
            }
        }
        close(&mut runs, at);
        Rich { paragraphs }
    }

    /// The pieces that the box's characters `chars` touch, a field's whole name with any of its
    /// letters. An empty range stands before the piece it is at, or after a field it is inside.
    fn touched(&self, name: &Names, chars: Range<usize>) -> Range<usize> {
        let (mut start, mut end, mut pos) = (None, None, 0);
        for (i, atom) in self.atoms.iter().enumerate() {
            let piece = pos..pos + width(atom, name);
            if chars.is_empty() {
                if start.is_none() && chars.start <= piece.start {
                    start = Some(i);
                } else if start.is_none() && chars.start < piece.end {
                    start = Some(i + 1);
                }
            } else if piece.end > chars.start && piece.start < chars.end {
                start.get_or_insert(i);
                end = Some(i + 1);
            }
            pos = piece.end;
        }
        let start = start.unwrap_or(self.atoms.len());
        start..end.unwrap_or(start)
    }

    /// The box character where piece `i` starts.
    fn char_of(&self, name: &Names, i: usize) -> usize {
        self.atoms.iter().take(i).map(|atom| width(atom, name)).sum()
    }

    /// The paragraph piece `i` is in.
    fn paragraph_of(&self, i: usize) -> usize {
        self.atoms.iter().take(i).filter(|atom| **atom == Atom::Break).count()
    }

    /// The style a letter typed before piece `i` takes: the piece's before it in its paragraph, else
    /// the one's after it, else plain.
    fn style_at(&self, i: usize) -> RunStyle {
        let before = self.atoms[..i].iter().rev().take_while(|atom| **atom != Atom::Break).find_map(style);
        let after = || self.atoms[i..].iter().take_while(|atom| **atom != Atom::Break).find_map(style);
        before.or_else(after).unwrap_or_default()
    }

    /// Pieces `gone` taken away and `new` put in their place: a break taken joins two paragraphs
    /// (the first one's settings kept), a break put in starts one with its paragraph's settings.
    fn replace(&mut self, gone: Range<usize>, new: Vec<Atom>) {
        let first = self.paragraph_of(gone.start);
        let joined = self.atoms[gone.clone()].iter().filter(|atom| **atom == Atom::Break).count();
        self.settings.drain(first + 1..(first + 1 + joined).min(self.settings.len()));
        let added = new.iter().filter(|atom| **atom == Atom::Break).count();
        let own = self.settings.get(first).cloned().unwrap_or_else(Settings::plain);
        for _ in 0..added {
            self.settings.insert(first + 1, own.clone());
        }
        self.atoms.splice(gone, new);
    }
}

fn width(atom: &Atom, name: &Names) -> usize {
    match atom {
        Atom::Char(..) | Atom::Break => 1,
        Atom::Field(part, _) => name(part).chars().count().max(1),
    }
}

fn style(atom: &Atom) -> Option<RunStyle> {
    match atom {
        Atom::Char(_, s) | Atom::Field(_, s) => Some(*s),
        Atom::Break => None,
    }
}

/// The text the box shows (the module's notes).
pub fn shown(text: &Rich<Part>, name: &Names) -> String {
    let flat = Flat::of(text);
    let mut out = String::new();
    for atom in &flat.atoms {
        match atom {
            Atom::Char(c, _) => out.push(*c),
            Atom::Break => out.push('\n'),
            Atom::Field(part, _) => {
                let shown = name(part);
                out.push_str(if shown.is_empty() { "?" } else { &shown });
            }
        }
    }
    out
}

/// `text` after the box was edited to read `now`, its caret then at `caret`: what changed is found
/// against [`shown`], the typed text placed at the caret, and a field any of whose letters went is
/// taken whole. `typing` is the style chosen for the next letters, if any (the module's notes).
pub fn typed(text: &Rich<Part>, name: &Names, now: &str, caret: usize, typing: Option<RunStyle>) -> Edited {
    let was: Vec<char> = shown(text, name).chars().collect();
    let now: Vec<char> = now.chars().collect();
    let caret = caret.min(now.len());
    // Typing ends at the caret, so the same at the end is at most what follows the caret; the same
    // at the start is then at most what is left before it. (Taking the start first puts a letter
    // typed before the same letter after it, in the wrong run.)
    let s = was.iter().rev().zip(now.iter().rev()).take_while(|(a, b)| a == b).count().min(now.len() - caret).min(was.len());
    let p = was.iter().zip(&now).take_while(|(a, b)| a == b).count().min(caret).min(was.len() - s).min(now.len() - s);
    let inserted: String = now[p..now.len() - s].iter().collect();
    replace_chars(text, name, p..was.len() - s, &inserted, None, typing)
}

/// `field` put in place of the box's characters `chars` (at the caret when empty), styled as the
/// text before it, the caret after it.
pub fn insert_field(text: &Rich<Part>, name: &Names, chars: Range<usize>, field: Part) -> Edited {
    replace_chars(text, name, chars, "", Some(field), None)
}

fn replace_chars(text: &Rich<Part>, name: &Names, chars: Range<usize>, inserted: &str, field: Option<Part>, typing: Option<RunStyle>) -> Edited {
    let mut flat = Flat::of(text);
    let gone = flat.touched(name, chars);
    let style = typing.unwrap_or_else(|| flat.style_at(gone.start));
    let mut new: Vec<Atom> = inserted.chars().map(|c| if c == '\n' { Atom::Break } else { Atom::Char(c, style) }).collect();
    new.extend(field.map(|part| Atom::Field(part, style)));
    let after = gone.start + new.len();
    flat.replace(gone, new);
    let caret = flat.char_of(name, after);
    Edited { text: flat.rich(), caret }
}

/// The styles of what the box's characters `chars` touch; nothing selected: the style the next
/// letter typed takes there.
pub fn styles_in(text: &Rich<Part>, name: &Names, chars: Range<usize>) -> Vec<RunStyle> {
    let flat = Flat::of(text);
    let touched = flat.touched(name, chars.clone());
    if chars.is_empty() || touched.is_empty() {
        return vec![flat.style_at(touched.start)];
    }
    flat.atoms[touched].iter().filter_map(style).collect()
}

/// `text` with `change` made to the style of everything the box's characters `chars` touch.
pub fn restyle(text: &Rich<Part>, name: &Names, chars: Range<usize>, change: impl Fn(&mut RunStyle)) -> Rich<Part> {
    let mut flat = Flat::of(text);
    let touched = flat.touched(name, chars);
    for atom in &mut flat.atoms[touched] {
        if let Atom::Char(_, s) | Atom::Field(_, s) = atom {
            change(s);
        }
    }
    flat.rich()
}

/// The paragraphs the box's characters `chars` touch, by their place in the text (one at least). A
/// line break belongs to the paragraph it ends.
pub fn paragraphs_in(text: &Rich<Part>, name: &Names, chars: Range<usize>) -> Range<usize> {
    let flat = Flat::of(text);
    let mut breaks = Vec::new();
    let mut pos = 0;
    for atom in &flat.atoms {
        if *atom == Atom::Break {
            breaks.push(pos);
        }
        pos += width(atom, name);
    }
    // The paragraph character `c` is in: the breaks before it.
    let of = |c: usize| breaks.iter().filter(|b| **b < c).count();
    let first = of(chars.start);
    let last = if chars.is_empty() { first } else { of(chars.end - 1).max(first) };
    first..last + 1
}

/// `text` with `change` made to the settings of each paragraph the box's characters `chars` touch
/// (its runs are its own: `change` sets align, list, indent and line spacing).
pub fn set_paragraphs(text: &Rich<Part>, name: &Names, chars: Range<usize>, change: impl Fn(&mut Paragraph<Part>)) -> Rich<Part> {
    let mut out = text.clone();
    let range = paragraphs_in(text, name, chars);
    for p in out.paragraphs.iter_mut().skip(range.start).take(range.len()) {
        let runs = std::mem::take(&mut p.runs);
        change(p);
        p.runs = runs;
    }
    out
}

/// The box's text in stretches of one style, each field and each line break one of its own.
pub fn spans(text: &Rich<Part>, name: &Names) -> Vec<Span> {
    let flat = Flat::of(text);
    let mut out: Vec<Span> = Vec::new();
    let (mut pos, mut after_letter) = (0, false);
    for atom in &flat.atoms {
        let w = width(atom, name);
        match (atom, out.last_mut()) {
            (Atom::Char(_, style), Some(last)) if after_letter && last.style == *style => last.chars.end += w,
            (Atom::Char(_, style), _) => out.push(Span { chars: pos..pos + w, style: *style, field: false }),
            (Atom::Field(_, style), _) => out.push(Span { chars: pos..pos + w, style: *style, field: true }),
            (Atom::Break, _) => out.push(Span { chars: pos..pos + w, style: RunStyle::default(), field: false }),
        }
        after_letter = matches!(atom, Atom::Char(..));
        pos += w;
    }
    out
}

#[cfg(test)]
#[path = "rich_editor_tests.rs"]
mod tests;
