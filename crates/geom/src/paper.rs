//! The paper scene: what a sheet shows, as strokes, fills and text in sheet millimetres, for the
//! writers that put it in a file (DXF, SVG, PNG, PDF). Plain data with one check,
//! [`Scene::validate`]. Text is runs of placed glyphs with the table of the fonts they use
//! ([`text`]). Clips cut an object's groups before any writer reads them ([`clip`]). Styles are a later
//! addition.
//!
//! A picture (a shaded view, a logo) is a rectangle and the name of its pixels, never the pixels:
//! a writer asks a [`Pictures`] provider for them on the pixel grid it draws on
//! ([`crate::pixel_grid`]), so a PNG at 1200 dpi gets a picture drawn at 1200 dpi rather than one
//! stretched.
//!
//! - Coordinates are millimetres from the sheet's lower-left corner, x to the right and y up;
//!   angles are radians, anticlockwise. A line's width is its width on paper, centred on its path.
//! - Paint goes on in order: the groups in turn, then the items of each group in turn, each over
//!   what is already there.
//! - A stroke has round caps and round joins, so lines that meet at a corner close it whatever
//!   their angle, and a sharp turn has no spike. A closed stroke joins at its start instead of
//!   having two caps. A fill is painted even-odd, so a hole is a hole whichever way its loop runs.
//! - A dashed stroke's pattern ([`Dashes`]) runs along its whole path, round a closed one, in
//!   paper millimetres: a dashed line looks the same at any view scale. Each dash has the
//!   stroke's caps and joins, and its length includes its caps: a writer strokes the pattern
//!   [`Dashes::under_round_caps`] gives.
//! - Each group says which object on the sheet drew it, by an id, and what kind of object that is.
//!   The id is opaque here: it names one object within the sheet, and several groups may come from
//!   the same object. DXF and PDF put a group on the layer its kind names ([`ObjectKind::layer`]).
//!
//! [`Scene::validate`] checks a scene before any writer reads it:
//! - at most [`MAX_RECORDS`] groups, items, loops and curve pieces in all, counted before any
//!   geometry is read;
//! - each side of the sheet above 0 and at most [`MAX_SIDE_MM`];
//! - each piece's numbers through the checks section geometry uses, with every stored coordinate
//!   and radius finite and at most 1e5 mm in size, so every point drawn has both coordinates
//!   within ±2e5 mm;
//! - a stroke's pieces meeting end to start within [`EPS`], and its ends too when it is closed;
//!   every loop of a fill closed the same way;
//! - a line width above 0 and at most [`MAX_LINE_MM`], a rule's too, and a rule's two ends apart;
//! - the text and its fonts by [`text`]'s rules.
//! - a picture's rectangle within the coordinate bound and above 0 on each side, and its opacity
//!   above 0 and at most 1.
//! - a dash pattern of 2 to 12 lengths, an even count, each above 0 and at most [`MAX_DASH_MM`],
//!   its phase from 0 up to (not including) the pattern's length, and at most [`MAX_DASHES`]
//!   dashes along the stroke, counted from its pieces' lengths ([`Seg2::length`]).
//!
//! It does not certify simple loops, holes inside their outer loop or a path that never doubles
//! back. Validation after parsing cannot bound parsing allocations: an encoded-input boundary must
//! also limit bytes and nesting.
//!
//! Writers read a [`Prepared`] scene, which only [`Scene::prepare`] makes, so none reads one that
//! wasn't checked, and format it on their number grid ([`Prepared::on_grid`], [`grid`]'s rules),
//! so every format draws the same joints, closures and merges.
//!
//! Clips: [`Scene::prepare`] also cuts each group of an object to that object's [`Clip`], a
//! rectangle or a circle (a detail view's), once, before any writer ([`clip`]'s rules), and checks
//! what that made again, so every writer draws the same clip-free groups. A clip is checked there:
//! one an object, from its lower-left to its upper-right corner or with a radius above 0, every
//! number finite and at most 1e5 mm in size. A fill is kept or dropped whole: one crossing its
//! clip's edge isn't supported yet.

use crate::prelude::*;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::f64::consts::FRAC_PI_2;

use crate::pixel_grid::{GridWindow, PixelGrid, PixelGridError};
use crate::{Aabb2, EPS};
use cad_values::{Region2, Seg2, Vec2};

pub mod annotate;
pub mod clip;
pub mod cubic_pieces;
pub mod grid;
pub mod line;
pub mod text;

pub use grid::{FillRule, Grid, GridDashes, GridGroup, GridItem, GridPath, GridPoint, GridReport, OnGrid, Piece};
use text::{Font, TextRun};

/// The widest line a scene may draw, in millimetres.
pub const MAX_LINE_MM: f64 = 10.0;
/// The longest dash or gap a pattern may have, in millimetres.
pub const MAX_DASH_MM: f64 = 1000.0;
/// The most dashes one stroke may need: what a writer cuts it into stays bounded.
pub const MAX_DASHES: f64 = 1e6;
/// The longest side a sheet may have, in millimetres.
pub const MAX_SIDE_MM: f64 = 5000.0;
/// The most pixels an image on paper may have: 8,000 by 8,000, 256 MB once decoded.
pub const MAX_IMAGE_PIXELS: u64 = 64_000_000;
/// Groups, items, loops and curve pieces a scene may hold in all.
pub const MAX_RECORDS: usize = 100_000;
/// The largest coordinate and radius either way, in millimetres: twenty times the longest side.
pub const MAX_COORDINATE_MM: f64 = 1e5;

/// One sheet's marks, in paint order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    /// The sheet's width and height.
    pub size_mm: Vec2,
    pub groups: Vec<Group>,
    /// The fonts the text uses, by id ([`text`]): none, and not written, without text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fonts: Vec<Font>,
    /// What objects' groups are cut to, by object: at most one each, and none when nothing is cut.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<(u64, Clip)>,
}

/// Items one object on the sheet drew, painted in order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    /// The id of the object that drew these items, opaque here.
    pub object: u64,
    /// What kind of object it is.
    pub kind: ObjectKind,
    pub items: Vec<Item>,
}

impl Group {
    /// The records the group counts toward [`MAX_RECORDS`]: itself, each item, each stroke's pieces,
    /// and each loop of a fill with its pieces. Saturates rather than overflows.
    pub fn records(&self) -> usize {
        self.items.iter().fold(1usize, |n, item| n.saturating_add(item.records()))
    }
}

/// What kind of object drew a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectKind {
    /// The physical edge of the sheet's paper.
    SheetBorder,
    /// The outline inside the sheet border that bounds the views and annotations, with the grid
    /// and the centring and trimming marks of its profile.
    DrawingBorder,
    /// The block of fields that identifies the drawing and what its sheet documents.
    TitleBlock,
    /// The sheet table that presents an assembly's bill of materials.
    PartsList,
    /// The sheet table that lists the drawing's revisions.
    RevisionTable,
    /// An image placed on the sheet, such as a logo or a photo.
    SheetImage,
    /// A drawing view's lines.
    View,
    /// A dimension's lines and arrowheads.
    Dimension,
    /// A note's text, with its leader when it points at the model.
    Note,
    /// A centre mark attached to a circular feature.
    CentreMark,
    /// A centre line joining two named model points.
    CentreLine,
    /// A view's label: its letter, name and scale, above the view unless moved (#13044).
    ViewLabel,
    /// A balloon's circle and number, with its leader to the part it numbers.
    Balloon,
    /// A revision tag's triangle and the revision in it, on the sheet.
    RevisionTag,
    /// A sheet-owned sketch's printable curves.
    Sketch,
    /// A drawing-owned sketch fill, solid or expanded hatch marks.
    Fill,
    /// A placed symbol's strokes and fills.
    PlacedSymbol,
    /// A GD&T feature control frame, with its leader to what it controls.
    FeatureFrame,
    /// A GD&T datum feature: its boxed letters, with the leader to its filled triangle.
    DatumFeature,
    /// An export's provenance stamp: the line naming the design version it was made from, drawn
    /// only into an exported file, never on the sheet page.
    Provenance,
}

impl ObjectKind {
    /// Whether it is a table on the sheet (a parts list, a revision table, and any table kind added
    /// later): what snaps to the drawing border, the title block and the other tables when placed or
    /// dragged. Every kind is named, with no catch-all, so a new kind can't build until it says
    /// whether it is a table.
    pub fn is_table(self) -> bool {
        match self {
            ObjectKind::PartsList | ObjectKind::RevisionTable => true,
            ObjectKind::SheetBorder
            | ObjectKind::DrawingBorder
            | ObjectKind::TitleBlock
            | ObjectKind::View
            | ObjectKind::Sketch
            | ObjectKind::Fill
            | ObjectKind::PlacedSymbol
            | ObjectKind::Dimension
            | ObjectKind::Note
            | ObjectKind::CentreMark
            | ObjectKind::CentreLine
            | ObjectKind::ViewLabel
            | ObjectKind::Balloon
            | ObjectKind::RevisionTag
            | ObjectKind::SheetImage
            | ObjectKind::FeatureFrame
            | ObjectKind::DatumFeature
            | ObjectKind::Provenance => false,
        }
    }

    /// The layer DXF and PDF put this kind's groups on: its name in capitals, as DXF layers are
    /// named.
    pub fn layer(self) -> &'static str {
        match self {
            ObjectKind::SheetBorder => "SHEET_BORDER",
            ObjectKind::DrawingBorder => "DRAWING_BORDER",
            ObjectKind::TitleBlock => "TITLE_BLOCK",
            ObjectKind::PartsList => "PARTS_LIST",
            ObjectKind::RevisionTable => "REVISION_TABLE",
            ObjectKind::SheetImage => "SHEET_IMAGE",
            ObjectKind::View => "VIEW",
            ObjectKind::Dimension => "DIMENSION",
            ObjectKind::Note => "NOTE",
            ObjectKind::CentreMark => "CENTRE_MARK",
            ObjectKind::CentreLine => "CENTRE_LINE",
            ObjectKind::ViewLabel => "VIEW_LABEL",
            ObjectKind::Balloon => "BALLOON",
            ObjectKind::RevisionTag => "REVISION_TAG",
            ObjectKind::Sketch => "SKETCH",
            ObjectKind::Fill => "FILL",
            ObjectKind::PlacedSymbol => "PLACED_SYMBOL",
            ObjectKind::FeatureFrame => "FEATURE_FRAME",
            ObjectKind::DatumFeature => "DATUM_FEATURE",
            ObjectKind::Provenance => "PROVENANCE",
        }
    }

    /// The band this kind's groups paint in on a sheet, drawn `of` a view or the sheet itself: the
    /// sheet paints its groups band by band from 0, each band over the ones below it. Borders,
    /// images, views, the views' annotations, tables, the sheet's own annotations, then the title
    /// block over them all, so a note on the sheet stays readable over a table. Only a note is drawn
    /// for either.
    pub fn band(self, of: DrawnFor) -> u8 {
        match self {
            ObjectKind::SheetBorder | ObjectKind::DrawingBorder => 0,
            ObjectKind::SheetImage => 1,
            ObjectKind::View => 2,
            ObjectKind::Dimension
            | ObjectKind::CentreMark
            | ObjectKind::CentreLine
            | ObjectKind::ViewLabel
            | ObjectKind::Balloon
            | ObjectKind::FeatureFrame
            | ObjectKind::DatumFeature => 3,
            ObjectKind::Note => match of {
                DrawnFor::View => 3,
                DrawnFor::Sheet => 5,
            },
            ObjectKind::PartsList | ObjectKind::RevisionTable => 4,
            ObjectKind::Fill => 4,
            ObjectKind::Sketch | ObjectKind::PlacedSymbol | ObjectKind::RevisionTag => 5,
            ObjectKind::TitleBlock | ObjectKind::Provenance => 6,
        }
    }
}

/// What a group on a sheet is drawn for: one of its views (the view's lines and their annotations)
/// or the sheet itself. It picks a note's paint band ([`ObjectKind::band`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawnFor {
    View,
    Sheet,
}

/// A colour, saved as `"#rrggbb"`: one a person gave some words, beside the sheet's own inks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb(pub [u8; 3]);

impl Serialize for Rgb {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let [r, g, b] = self.0;
        serializer.serialize_str(&format!("#{r:02x}{g:02x}{b:02x}"))
    }
}

impl<'de> Deserialize<'de> for Rgb {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Rgb::parse(&text).ok_or_else(|| serde::de::Error::custom(format!("a colour is \"#rrggbb\", not {text:?}")))
    }
}

impl Rgb {
    /// `"#rrggbb"`, six hex digits.
    pub fn parse(text: &str) -> Option<Rgb> {
        let hex = text.strip_prefix('#')?;
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let byte = |at: usize| hex.get(at..at + 2).and_then(|pair| u8::from_str_radix(pair, 16).ok());
        Some(Rgb([byte(0)?, byte(2)?, byte(4)?]))
    }
}

/// One mark on the paper.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Item {
    /// A line `width_mm` wide along `path`, each piece starting where the one before ends. A
    /// closed stroke also ends where it starts. With a `pattern` it is dashed; without, solid.
    Stroke {
        path: Vec<Seg2>,
        closed: bool,
        width_mm: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pattern: Option<Dashes>,
    },
    /// A region painted solid.
    Fill { region: Region2 },
    /// A run of text, filled with its glyphs' outlines.
    Text(TextRun),
    /// A straight line that belongs to words, under or through them: `width_mm` wide from `a` to
    /// `b`, in its words' `ink` (none: the text's own). It is text wherever a mark's kind picks its
    /// colour or layer, where a stroke beside words is a leader.
    Rule {
        a: Vec2,
        b: Vec2,
        width_mm: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ink: Option<Rgb>,
    },
    /// Pixels drawn into a rectangle.
    Picture(Picture),
}

impl Item {
    fn records(&self) -> usize {
        let content = match self {
            Self::Stroke { path, .. } => path.len(),
            Self::Fill { region } => region.loops().fold(0usize, |n, l| n.saturating_add(1).saturating_add(l.segs.len())),
            Self::Text(run) => run.records(),
            Self::Rule { .. } => 1,
            Self::Picture(_) => 0,
        };
        content.saturating_add(1)
    }

    /// The colour a person gave the words this is part of; none for every other mark.
    pub fn ink(&self) -> Option<Rgb> {
        match self {
            Self::Text(run) => run.ink,
            Self::Rule { ink, .. } => *ink,
            Self::Stroke { .. } | Self::Fill { .. } | Self::Picture(_) => None,
        }
    }
}

/// A picture on the sheet: its pixels, named by `source`, drawn into `rect` over what is already
/// there, `opacity` times as strongly as their own alpha says.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Picture {
    /// Which pixels, opaque here: a writer asks [`Pictures`] for them.
    pub source: u64,
    /// Where it sits, millimetres.
    pub rect: Aabb2,
    /// Above 0, up to 1 (as its pixels are).
    pub opacity: f64,
    /// What its pixels are cut to in place of its object's clip, as a detail view's window cuts them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip: Option<Clip>,
}

impl Picture {
    /// Its own pixel grid at `dpi`, anchored at its rectangle's lower-left corner: what SVG and PDF
    /// embed.
    pub fn grid(&self, dpi: f64) -> std::result::Result<PixelGrid, PixelGridError> {
        let size = self.rect.size();
        PixelGrid::new(self.rect.min.x, self.rect.min.y, size.x, size.y, dpi)
    }
}

/// Where a writer gets a picture's pixels.
pub trait Pictures {
    /// The pixels of picture `source` on `grid`, for the columns and rows of `window`: straight
    /// (not premultiplied) alpha, sRGB, 8 bits a channel, RGBA, top row first, exactly `window`'s
    /// size.
    fn rows(&self, source: u64, grid: &PixelGrid, window: GridWindow) -> std::result::Result<Vec<u8>, String>;
}

/// No pictures: a writer given it refuses any picture it meets.
pub struct NoPictures;

impl Pictures for NoPictures {
    fn rows(&self, source: u64, _: &PixelGrid, _: GridWindow) -> std::result::Result<Vec<u8>, String> {
        Err(format!("no pixels for picture {source}"))
    }
}

/// What one object's groups are cut to: only what lies inside is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Clip {
    /// The rectangle from its lower-left corner `min` to its upper-right corner `max`.
    Rect { min: Vec2, max: Vec2 },
    /// The disc of `radius` round `center`.
    Circle { center: Vec2, radius: f64 },
}

impl Clip {
    /// Checks the clip against the module's notes.
    fn check(&self) -> Result<()> {
        let within = |v: f64| v.is_finite() && v.abs() <= MAX_COORDINATE_MM;
        let fine = match *self {
            Clip::Rect { min, max } => [min.x, min.y, max.x, max.y].into_iter().all(within) && min.x < max.x && min.y < max.y,
            Clip::Circle { center, radius } => within(center.x) && within(center.y) && radius > 0.0 && radius <= MAX_COORDINATE_MM,
        };
        require(fine, "a clip is a rectangle from its lower-left to its upper-right corner, or a circle with a radius above 0, within 1e5 mm")
    }
}

/// A dashed line's pattern: dash and gap lengths in turn, starting with a dash, and how far into
/// the pattern the stroke starts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dashes {
    pub lengths_mm: Vec<f64>,
    pub phase_mm: f64,
}

impl Dashes {
    /// Checks the pattern, and the dashes it needs along `path`, against the module's notes.
    fn check(&self, path: &[Seg2]) -> Result<()> {
        let n = self.lengths_mm.len();
        require((2..=12).contains(&n) && n.is_multiple_of(2), "a dash pattern has an even count of 2 to 12 lengths")?;
        require(self.lengths_mm.iter().all(|l| *l > 0.0 && *l <= MAX_DASH_MM), "each dash and gap is above 0 and at most 1000 mm")?;
        let period: f64 = self.lengths_mm.iter().sum();
        require(self.phase_mm >= 0.0 && self.phase_mm < period, "a dash pattern's phase is from 0 up to its length")?;
        // Counted as writers that cut a line into its dashes count them: pairs along the length.
        let length: f64 = path.iter().map(Seg2::length).sum();
        require(length / period * (n / 2) as f64 <= MAX_DASHES, "a dashed line needs at most 1,000,000 dashes")
    }

    /// The pattern to stroke with round caps `width_mm` wide so that each dash, caps included,
    /// covers the length this pattern gives it. Each dash is a width shorter and keeps its middle;
    /// a dash no longer than the width becomes 0 long, a dot one width across. The gaps grow by
    /// what their dashes lose, so the pattern's length stays the same.
    pub fn under_round_caps(&self, width_mm: f64) -> Dashes {
        let n = self.lengths_mm.len();
        if n < 2 || !n.is_multiple_of(2) {
            return self.clone();
        }
        let width = if width_mm.is_finite() { width_mm.max(0.0) } else { 0.0 };
        // What each dash (an even index) loses; a gap loses nothing.
        let cut = |i: usize| if i.is_multiple_of(2) { self.lengths_mm.get(i).map_or(0.0, |l| l.min(width).max(0.0)) } else { 0.0 };
        let lengths_mm: Vec<f64> = (0..n)
            .zip(&self.lengths_mm)
            .map(|(i, l)| if i.is_multiple_of(2) { l - cut(i) } else { l + (cut(i - 1) + cut((i + 1) % n)) / 2.0 })
            .collect();
        let period: f64 = lengths_mm.iter().sum();
        // The first dash now starts half its cut later along the line.
        let phase_mm = if period > 0.0 { (self.phase_mm - cut(0) / 2.0).rem_euclid(period) } else { 0.0 };
        // rem_euclid can round up to the period itself, which a pattern's phase never reaches.
        Dashes { lengths_mm, phase_mm: if phase_mm < period { phase_mm } else { 0.0 } }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("paper scene: {0}")]
pub struct Invalid(pub &'static str);

type Result<T> = std::result::Result<T, Invalid>;

fn require(condition: bool, message: &'static str) -> Result<()> {
    if condition { Ok(()) } else { Err(Invalid(message)) }
}

const RECORD_LIMIT: Invalid = Invalid("more than 100,000 groups, items, loops and pieces");

struct Budget(usize);
impl Budget {
    fn add(&mut self, n: usize) -> Result<()> {
        self.0 = self.0.checked_add(n).filter(|&total| total <= MAX_RECORDS).ok_or(RECORD_LIMIT)?;
        Ok(())
    }

    fn remaining(&self) -> usize {
        MAX_RECORDS - self.0
    }
}

/// A stroke's path by the module's notes: at least one piece, each piece's numbers checked, each
/// starting where the one before ends, and the last ending where the first starts when `closed`.
/// A record that keeps a path to draw later checks it here, so the scene it makes then is valid.
pub fn check_path(path: &[Seg2], closed: bool) -> Result<()> {
    require(!path.is_empty(), "a stroke has at least one piece")?;
    pieces(path)?;
    require(path.iter().zip(path.iter().skip(1)).all(|(a, b)| meet(a, b)), "a stroke's pieces meet end to start")?;
    require(!closed || path.last().zip(path.first()).is_some_and(|(a, b)| meet(a, b)), "a closed stroke ends where it starts")
}

fn pieces(segs: &[Seg2]) -> Result<()> {
    segs.iter().try_for_each(|s| s.check(MAX_COORDINATE_MM).map_err(Invalid))
}

/// Whether `b` starts where `a` ends.
fn meet(a: &Seg2, b: &Seg2) -> bool {
    a.end().dist(b.start()) <= EPS
}

/// A scene that passed [`Scene::validate`], its strokes and fills cut to its clips: what every
/// writer reads. Without clips the scene is borrowed as it is; with them it is the scene cut to them.
#[derive(Clone, Debug)]
pub struct Prepared<'a> {
    scene: Cow<'a, Scene>,
    /// Each clipped object's clip: pixels aren't cut until a writer draws them.
    clips: BTreeMap<u64, Clip>,
}

impl Prepared<'_> {
    pub fn size_mm(&self) -> Vec2 {
        self.scene.size_mm
    }

    /// The groups, in paint order.
    pub fn groups(&self) -> &[Group] {
        &self.scene.groups
    }

    /// The font a run names: there, as the scene was checked.
    pub fn font(&self, run: &TextRun) -> Option<&Font> {
        text::font_in(&self.scene.fonts, &run.font)
    }
}

/// The ends of the pieces of at most a quarter turn the arc of `sweep` radians from `start`
/// round `center` is drawn in, in order, the last its own end. For writers that draw an arc from
/// its ends (SVG's `A`): there a half turn's centre is ill-conditioned, and moves by up to 1e-2 mm
/// once its ends are rounded to the nanometre (six decimals of a millimetre), where a quarter
/// turn's stays under 1e-6 mm.
pub fn arc_pieces(center: Vec2, radius: f64, start: f64, sweep: f64) -> impl Iterator<Item = Vec2> {
    // A scene's sweeps are at most a whole turn and a little: one to four pieces.
    let n = ((sweep.abs() / FRAC_PI_2) - 1e-9).ceil().clamp(1.0, 4.0) as usize;
    (1..=n).map(move |k| {
        let angle = if k == n { start + sweep } else { start + sweep * (k as f64 / n as f64) };
        center + Vec2::from_angle(angle) * radius
    })
}

impl Scene {
    /// A scene of `groups` on a sheet `size_mm`, with no text yet.
    pub fn new(size_mm: Vec2, groups: Vec<Group>) -> Scene {
        Scene { size_mm, groups, fonts: Vec::new(), clips: Vec::new() }
    }

    /// The scene, checked ([`Scene::validate`]), for the writers, with each group of a clipped object
    /// cut to its clip. What the cuts made is checked again: a cut adds pieces, and the scene may then
    /// hold too many.
    pub fn prepare(&self) -> Result<Prepared<'_>> {
        self.validate()?;
        if self.clips.is_empty() {
            return Ok(Prepared { scene: Cow::Borrowed(self), clips: BTreeMap::new() });
        }
        let clips: BTreeMap<u64, Clip> = self.clips.iter().copied().collect();
        let mut budget = Budget(0);
        for font in &self.fonts {
            budget.add(font.records())?;
        }
        let mut groups = Vec::with_capacity(self.groups.len());
        for group in &self.groups {
            let group = match clips.get(&group.object) {
                Some(clip) => clip::clipped_in(group, clip, Some(&mut budget))?,
                None => {
                    budget.add(group.records())?;
                    group.clone()
                }
            };
            groups.push(group);
        }
        let cut = Scene { size_mm: self.size_mm, groups, fonts: self.fonts.clone(), clips: Vec::new() };
        cut.validate()?;
        Ok(Prepared { scene: Cow::Owned(cut), clips })
    }

    /// Checks the clips against the module's notes: few enough, one for each object, each well made.
    fn check_clips(&self) -> Result<()> {
        require(self.clips.len() <= MAX_RECORDS, "more than 100,000 clips")?;
        let mut objects: Vec<u64> = self.clips.iter().map(|(object, _)| *object).collect();
        objects.sort_unstable();
        require(objects.windows(2).all(|w| w[0] != w[1]), "an object has one clip")?;
        self.clips.iter().try_for_each(|(_, clip)| clip.check())
    }

    /// Checks the scene against the limits in the module's notes, counting its records first.
    pub fn validate(&self) -> Result<()> {
        self.check_clips()?;
        let mut budget = Budget(0);
        for group in &self.groups {
            budget.add(group.records())?;
        }
        let Vec2 { x, y } = self.size_mm;
        require([x, y].into_iter().all(|side| side > 0.0 && side <= MAX_SIDE_MM), "each side of the sheet is above 0 and at most 5000 mm")?;
        for item in self.groups.iter().flat_map(|g| &g.items) {
            match item {
                Item::Stroke { path, closed, width_mm, pattern } => {
                    require(*width_mm > 0.0 && *width_mm <= MAX_LINE_MM, "a line is above 0 and at most 10 mm wide")?;
                    check_path(path, *closed)?;
                    if let Some(dashes) = pattern {
                        dashes.check(path)?;
                    }
                }
                Item::Fill { region } => {
                    for l in region.loops() {
                        pieces(&l.segs)?;
                        require(l.is_closed(EPS), "each loop of a fill is closed")?;
                    }
                }
                Item::Text(_) => {}
                Item::Rule { a, b, width_mm, .. } => {
                    require(*width_mm > 0.0 && *width_mm <= MAX_LINE_MM, "a line is above 0 and at most 10 mm wide")?;
                    check_path(&[Seg2::Line { a: *a, b: *b }], false)?;
                }
                Item::Picture(Picture { rect, opacity, clip, .. }) => {
                    let within = |v: f64| v.abs() <= MAX_COORDINATE_MM;
                    let corners = [rect.min.x, rect.min.y, rect.max.x, rect.max.y];
                    require(
                        corners.into_iter().all(within) && rect.min.x < rect.max.x && rect.min.y < rect.max.y,
                        "a picture's rectangle is within 1e5 mm and above 0 on each side",
                    )?;
                    require(*opacity > 0.0 && *opacity <= 1.0, "a picture's opacity is above 0 and at most 1")?;
                    clip.iter().try_for_each(Clip::check)?;
                }
            }
        }
        let runs = self.groups.iter().flat_map(|g| &g.items).filter_map(|item| match item {
            Item::Text(run) => Some(run),
            _ => None,
        });
        text::check(&self.fonts, runs, &mut budget)
    }
}

#[cfg(test)]
#[path = "paper_tests.rs"]
mod tests;
