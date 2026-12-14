//! A drawing text's content with styles (#27221): the paragraphs of styled runs of
//! [`solidcraft_sketch::Rich`], each run's content a title block [`Part`] (text, or a field read
//! where the text is drawn).
//!
//! - **Saved as before when unstyled.** A content with no style of its own saves as the plain
//!   [`Content`] every note saved before styles (`[{"text": …}, {"field": …}]`), so a drawing with
//!   no styles is the same bytes as before. A styled one saves its paragraphs
//!   (`[{"runs": [{"content": …, "style": …}], …}]`). Reading takes either. The two can't be
//!   confused: a part holds `text` or `field`, a paragraph `runs`, and each refuses another key.
//! - **One form when unstyled.** Plain content becomes paragraphs by its line breaks (a paragraph a
//!   line, each text part's pieces runs of their own, an empty piece kept), and turns back by the
//!   same breaks ([`RichContent::parts`]), so the plain content read is the plain content saved,
//!   part for part. Unstyled content is always kept in that form ([`RichContent::new`]), so two
//!   contents that say the same thing with no style are equal.
//! - **The rules**, beside a plain content's ([`Content::validate`], on [`RichContent::parts`]):
//!   the rich text's shape ([`solidcraft_sketch::Rich::check_shape`]), and no line break inside a
//!   run's text (a break starts the next paragraph).

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use solidcraft_geom::cell::{Content, Part};
use solidcraft_sketch::{List, Paragraph, Rich, Run, RunStyle, SketchError};

/// A drawing text's content with its styles (the module's notes).
#[derive(Clone, Debug, PartialEq)]
pub struct RichContent(Rich<Part>);

impl RichContent {
    /// `rich`, kept in the one form of plain content when it has no style.
    pub fn new(rich: Rich<Part>) -> RichContent {
        if rich.is_unstyled() { RichContent::plain(&parts_of(&rich)) } else { RichContent(rich) }
    }

    /// Plain `content`, with no style: a paragraph a line (the module's notes).
    pub fn plain(content: &Content) -> RichContent {
        let mut paragraphs = vec![paragraph()];
        for part in &content.0 {
            match part {
                Part::Text(text) => {
                    let mut pieces = text.split('\n');
                    if let Some(first) = pieces.next() {
                        push(&mut paragraphs, Part::Text(first.into()));
                    }
                    for piece in pieces {
                        paragraphs.push(paragraph());
                        push(&mut paragraphs, Part::Text(piece.into()));
                    }
                }
                other => push(&mut paragraphs, other.clone()),
            }
        }
        RichContent(Rich { paragraphs })
    }

    /// Its paragraphs and runs.
    pub fn rich(&self) -> &Rich<Part> {
        &self.0
    }

    /// What it says without its styles: its parts, the paragraphs a line break apart.
    pub fn parts(&self) -> Content {
        parts_of(&self.0)
    }

    /// What it says, as few parts as say it: [`Self::parts`] with each run of text parts joined
    /// into one, as a plain content's rules count its parts (a style change is no new part).
    pub fn joined(&self) -> Content {
        let mut out: Vec<Part> = Vec::new();
        for part in self.parts().0 {
            match (out.last_mut(), part) {
                (Some(Part::Text(before)), Part::Text(after)) => before.push_str(&after),
                (_, part) => out.push(part),
            }
        }
        Content(out)
    }

    /// No paragraph and no run carries a style of its own.
    pub fn is_unstyled(&self) -> bool {
        self.0.is_unstyled()
    }

    /// The rich text's own rules (the module's notes), in a sentence when one is broken.
    pub fn check(&self) -> Result<(), String> {
        self.0.check_shape().map_err(|e| match e {
            SketchError::Invalid(why) => why,
            other => other.to_string(),
        })?;
        let broken = self.0.paragraphs.iter().flat_map(|p| &p.runs).any(|r| matches!(&r.content, Part::Text(t) if t.contains('\n')));
        if broken {
            return Err("a run holds no line break: a break starts the next paragraph".into());
        }
        Ok(())
    }
}

impl From<Content> for RichContent {
    fn from(content: Content) -> RichContent {
        RichContent::plain(&content)
    }
}

/// An unstyled paragraph with no runs yet.
fn paragraph() -> Paragraph<Part> {
    Paragraph { runs: Vec::new(), align: None, list: List::None, indent: 0, line_spacing: 1.0 }
}

/// `part` as an unstyled run at the end of the last of `paragraphs`.
fn push(paragraphs: &mut [Paragraph<Part>], part: Part) {
    if let Some(last) = paragraphs.last_mut() {
        last.runs.push(Run { content: part, style: RunStyle::default() });
    }
}

/// `rich`'s parts, the paragraphs a line break apart: the break joins the text before it and the
/// text after it into one part, as plain content held them.
fn parts_of(rich: &Rich<Part>) -> Content {
    let mut out: Vec<Part> = Vec::new();
    for (at, paragraph) in rich.paragraphs.iter().enumerate() {
        let mut runs = paragraph.runs.iter().map(|r| r.content.clone());
        if at > 0 {
            match (out.last_mut(), runs.next()) {
                (Some(Part::Text(before)), Some(Part::Text(after))) => {
                    before.push('\n');
                    before.push_str(&after);
                }
                (Some(Part::Text(before)), other) => {
                    before.push('\n');
                    out.extend(other);
                }
                (_, Some(Part::Text(after))) => out.push(Part::Text(format!("\n{after}"))),
                (_, other) => {
                    out.push(Part::Text("\n".into()));
                    out.extend(other);
                }
            }
        }
        out.extend(runs);
    }
    Content(out)
}

impl Serialize for RichContent {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.is_unstyled() { self.parts().serialize(serializer) } else { self.0.serialize(serializer) }
    }
}

impl<'de> Deserialize<'de> for RichContent {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<RichContent, D::Error> {
        /// The two saved forms: plain parts, or paragraphs of styled runs.
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Saved {
            Plain(Content),
            Rich(Rich<Part>),
        }
        match Saved::deserialize(deserializer) {
            Ok(Saved::Plain(content)) => Ok(RichContent::plain(&content)),
            Ok(Saved::Rich(rich)) => Ok(RichContent::new(rich)),
            Err(_) => Err(serde::de::Error::custom("its content is its text and fields, or paragraphs of styled runs of them")),
        }
    }
}

#[cfg(test)]
#[path = "rich_content_tests.rs"]
mod tests;
