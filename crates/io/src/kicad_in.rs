//! Bounded reader for the KiCad PCB s-expression format.
//!
//! Board coordinates are read as KiCad stores them (X right, Y down) and the board itself is
//! placed in SolidCraft's Z-up frame with Y negated: a board point `(x, y)` becomes `(x, -y)`.
//! The board keeps the coordinates the file was drawn with; [`KicadImport::corner`] reports its
//! lower-left outline corner so the caller can place the import with that corner at the origin
//! (a board is usually drawn far from it).
//! Footprint children (pads, silkscreen shapes) are stored in the board file already flipped
//! when the footprint is on the back, so they are placed with the footprint's position and
//! rotation alone. 3D models are authored for the front and get a half turn about X on a back
//! footprint, which also puts them below the board.

use cad_geom::aabb2::Aabb2;
use cad_geom::annotation;
use cad_geom::det;
use cad_geom::det::DetMath;
use cad_geom::rigid::Rigid2;
use cad_geom::wide_ring::wide_ring;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_doc::Mat;
use solidcraft_geom::prelude::*;

use crate::{IoError, Result};

/// Largest KiCad board file read.
pub const MAX_KICAD_BYTES: usize = 128 << 20;
/// Token cap for a small file; a larger file may hold as many tokens as `token_cap` allows.
const MIN_TOKEN_CAP: usize = 2_000_000;
const MAX_DEPTH: usize = 128;
const MAX_FOOTPRINTS: usize = 100_000;
/// Fields kept per footprint for its text variables.
const MAX_FOOTPRINT_FIELDS: usize = 256;
/// Characters a text may grow to as its variables are expanded; the rest stays as written.
const MAX_EXPANDED_TEXT: usize = 4096;
/// How deep variables inside a variable's name are expanded (`${${REFERENCE}}`).
const MAX_VARIABLE_DEPTH: usize = 8;
const MAX_MODELS: usize = 500_000;
/// Files listed in a board's `embedded_files` blocks, over the board and its footprints.
const MAX_EMBEDDED_ENTRIES: usize = 50_000;
/// The largest embedded file, unpacked. A real STEP model is a few hundred kilobytes; the limit
/// stops a small compressed file from growing into memory.
const MAX_EMBEDDED_FILE_BYTES: usize = 64 << 20;
/// All embedded files together, unpacked.
const MAX_EMBEDDED_TOTAL_BYTES: usize = 256 << 20;
/// The prefix of a footprint model path that names a file stored inside the board.
const EMBED_SCHEME: &str = "kicad-embed://";
const MAX_OUTLINE_SEGMENTS: usize = 500_000;
const MAX_OUTLINE_POINTS: usize = 500_000;
// Bound the containment pass independently of tessellation density. Panels with mouse-bite holes put thousands of
// small circles on Edge.Cuts, so the cap is generous; a bounding-box test keeps the pairwise pass cheap.
const MAX_OUTLINE_LOOPS: usize = 20_000;
const MAX_MODEL_VERTICES: usize = 5_000_000;
const MAX_MODEL_TRIANGLES: usize = 5_000_000;
const MAX_NUMBER: f64 = 1.0e9;
const MAX_TRACKS: usize = 200_000;
const MAX_VIAS: usize = 100_000;
const MAX_ZONES: usize = 50_000;
const MAX_ZONE_POINTS: usize = 500_000;
const MAX_GRAPHICS: usize = 200_000;
const MAX_TEXTS: usize = 20_000;
/// Points one text's glyph outlines may have.
const MAX_TEXT_POINTS: usize = 50_000;
const MAX_PADS: usize = 500_000;
const MAX_COPPER_ITEMS: usize = 50_000;
const MAX_SILK_ITEMS: usize = 50_000;
/// How finely arcs and circles are drawn (mm).
const CURVE_TOLERANCE: f64 = 0.02;
const MAX_CURVE_SEGMENTS: usize = 4_096;
/// The most points the arcs of a board's polygons are drawn with, all together. Past it an arc is
/// drawn through its three points only.
const MAX_POLYGON_ARC_POINTS: usize = 5_000_000;
/// Copper foil thickness (1 oz) in millimetres.
const COPPER_THICKNESS: f64 = 0.035;
/// The copper plated on the wall of a via's or a pad's hole (mm), for its barrel. KiCad's board file states
/// no plating thickness (its stackup has none), so this is the usual 25 µm of a finished board.
const PLATING_THICKNESS: f64 = 0.025;
/// How far (mm) the flat copper overlay floats above (or below) the board's own surface: far
/// enough not to fight the substrate for the pixel, with no volume of its own.
const OVERLAY_THICKNESS: f64 = 0.001;
/// Silkscreen ink thickness in millimetres.
const SILK_THICKNESS: f64 = 0.01;

/// The board substrate's default colour (a solder-mask green).
pub const DEFAULT_BOARD_COLOR: [f32; 3] = [0.05, 0.33, 0.18];

/// How a KiCad board comes in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KicadRepresentation {
    /// Mesh bodies.
    Mesh,
    /// A solid board: an Import of the substrate as exact solids (default).
    #[default]
    Brep,
}

impl KicadRepresentation {
    /// `mesh` or `brep` (any case); `None` for anything else.
    pub fn parse(s: &str) -> Option<KicadRepresentation> {
        match s.trim().to_ascii_lowercase().as_str() {
            "mesh" => Some(KicadRepresentation::Mesh),
            "brep" | "b-rep" => Some(KicadRepresentation::Brep),
            _ => None,
        }
    }
}

/// How the board's copper (tracks, vias, zones, pads and copper text) comes in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KicadCopper {
    /// Leave the copper out.
    None,
    /// A flat copper surface on the board, without thickness: an overlay for the board's look.
    #[default]
    Overlay,
    /// Copper with its real thickness, as mesh bodies.
    Mesh,
}

impl KicadCopper {
    /// `none`, `overlay`, or `mesh`/`modelled`/`modeled` (any case).
    pub fn parse(s: &str) -> Option<KicadCopper> {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" | "off" => Some(KicadCopper::None),
            "overlay" => Some(KicadCopper::Overlay),
            "mesh" | "modelled" | "modeled" => Some(KicadCopper::Mesh),
            _ => None,
        }
    }

    /// The option's parameter value.
    pub fn as_str(self) -> &'static str {
        match self {
            KicadCopper::None => "none",
            KicadCopper::Overlay => "overlay",
            KicadCopper::Mesh => "mesh",
        }
    }
}

/// Whether solder mask is imported as closed mesh coats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KicadSolderMask {
    /// Leave solder mask out (the existing appearance).
    #[default]
    None,
    /// A mesh coat on each side, with mask openings.
    Mesh,
}

impl KicadSolderMask {
    /// Parse the option like the copper mode, without a flat overlay mode.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" | "off" => Some(Self::None),
            "mesh" | "modelled" | "modeled" => Some(Self::Mesh),
            _ => None,
        }
    }

    /// The option's parameter value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Mesh => "mesh",
        }
    }
}

/// Which drilled holes come in. Each choice keeps the ones before it: mounting holes, then the
/// holes of through-hole pads, then vias.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KicadHoles {
    /// No holes, except those that reach the board's edge or a cutout (a castellated pad).
    None,
    /// Mounting holes: every unplated hole, and every hole of a `MountingHole…` footprint.
    #[default]
    Mounting,
    /// Mounting holes and the plated holes of through-hole pads.
    Pads,
    /// Every hole, vias as well.
    All,
}

impl KicadHoles {
    /// `none`, `mounting`, `pads` or `all` (any case).
    pub fn parse(s: &str) -> Option<KicadHoles> {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" => Some(KicadHoles::None),
            "mounting" => Some(KicadHoles::Mounting),
            "pads" => Some(KicadHoles::Pads),
            "all" => Some(KicadHoles::All),
            _ => None,
        }
    }

    /// The option's parameter value.
    pub fn as_str(self) -> &'static str {
        match self {
            KicadHoles::None => "none",
            KicadHoles::Mounting => "mounting",
            KicadHoles::Pads => "pads",
            KicadHoles::All => "all",
        }
    }
}

/// Representation of referenced STEP component models. VRML always stays a mesh.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KicadComponentBodies {
    #[default]
    Mesh,
    Solid,
}

impl KicadComponentBodies {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "mesh" => Some(Self::Mesh),
            "solid" => Some(Self::Solid),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mesh => "mesh",
            Self::Solid => "solid",
        }
    }
}

/// What the importer brings in besides the board substrate.
#[derive(Clone, Debug, PartialEq)]
pub struct KicadOptions {
    /// How STEP component models come in (mesh by default).
    pub component_bodies: KicadComponentBodies,
    /// Board thickness override in millimetres (`None`: the board's own).
    pub thickness: Option<f64>,
    /// Use complete stackup dielectric dimensions instead of general thickness.
    pub stackup_exact: bool,
    /// Load the referenced 3D models (STEP and VRML).
    pub components: bool,
    /// The front and back copper: left out, an overlay, or modelled with thickness.
    pub copper: KicadCopper,
    /// Optional front and back solder-mask coats.
    pub solder_mask: KicadSolderMask,
    /// Build the front and back silkscreen.
    pub silkscreen: bool,
    /// Which drilled holes come in; a hole left out is left out of every layer.
    pub holes: KicadHoles,
    /// Board substrate colour (`None`: [`DEFAULT_BOARD_COLOR`]).
    pub color: Option<[u8; 3]>,
    /// Mesh or B-rep (B-rep is refused).
    pub representation: KicadRepresentation,
}

impl Default for KicadOptions {
    fn default() -> Self {
        KicadOptions {
            component_bodies: KicadComponentBodies::default(),
            thickness: None,
            stackup_exact: false,
            components: true,
            copper: KicadCopper::Overlay,
            solder_mask: KicadSolderMask::None,
            silkscreen: true,
            holes: KicadHoles::default(),
            color: None,
            representation: KicadRepresentation::default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Expr<'a> {
    List(Vec<Expr<'a>>),
    Atom(Cow<'a, str>),
}

#[derive(Clone, Debug, PartialEq)]
enum Token<'a> {
    Open,
    Close,
    Atom(&'a str),
    String(Cow<'a, str>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct KicadBoard {
    pub name: String,
    pub thickness: f64,
    /// Closed Edge.Cuts contours in the board frame (X right, Y up; KiCad's Y is negated).
    pub outlines: Vec<Vec<[f64; 2]>>,
    /// Exact Edge.Cuts profiles used to build the substrate.
    pub outline_profiles: Vec<Loop2>,
    pub footprints: Vec<KicadFootprint>,
    /// Copper tracks and arcs on any copper layer. Their points are in the board frame.
    pub tracks: Vec<KicadStroke>,
    pub vias: Vec<KicadVia>,
    /// Filled copper zone polygons per layer.
    pub zones: Vec<KicadZone>,
    /// Board-level graphics on silk or copper layers.
    pub graphics: Vec<KicadStroke>,
    /// Board-level text on silk or copper layers, in the board frame.
    pub texts: Vec<KicadText>,
    /// Drilled holes (pads and vias) in the board frame.
    pub drills: Vec<KicadDrill>,
    /// The files stored inside the board (KiCad 8 and later), by name: what a footprint's
    /// `kicad-embed://<name>` model path refers to.
    pub embedded_files: Vec<KicadEmbeddedFile>,
    /// The inner copper layers the board has (`In<n>.Cu`, by `n`, In1 nearest the front), each
    /// with how deep its copper sits as a fraction of the board's thickness: 0 is the front face,
    /// 1 the back face. From the board's stackup when it gives a simple one, else spaced evenly.
    pub inner_layers: Vec<(u32, f64)>,
    /// Setup clearance, used only when a pad and footprint omit their margin.
    pub mask_margin: f64,
    /// Front and back mask layer thicknesses (mm).
    pub mask_thickness: [f64; 2],
    /// A non-zero minimum mask width is not applied without measured evidence.
    pub mask_min_width: bool,
    /// The copper layers whose foil thickness (mm) the board's stackup gives, by layer name
    /// (`F.Cu`, `In1.Cu`, …, `B.Cu`). A copper layer it does not give is 0.035 mm (1 oz).
    pub copper_thicknesses: Vec<(String, f64)>,
    /// The copper layers whose stackup row gives a thickness that cannot be used (unreadable, or
    /// outside 0.001 to 1 mm), so they keep the default: modelled copper says so in a warning.
    pub unread_copper_thicknesses: Vec<String>,
    /// Absolute inner foil bottom and top faces for an exact stackup.
    pub inner_bottoms: Vec<(u32, (f64, f64))>,
    /// The board's surface finish, as its stackup names it (`copper_finish`, such as `ENIG`).
    pub copper_finish: Option<String>,
    pub color: [f32; 3],
    pub warnings: Vec<String>,
}

/// A file stored in the board's `embedded_files` block (board level or inside a footprint).
/// A footprint lists the files it uses with their checksums; the board-level block also carries
/// the data. One name can therefore appear several times.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KicadEmbeddedFile {
    pub name: String,
    /// KiCad's file type: `model`, `font`, `datasheet` or `worksheet`.
    pub kind: String,
    /// The compressed file as base64 text, when this entry carries it.
    pub data: Option<String>,
    /// The checksum KiCad recorded for the file, when this entry has one.
    pub checksum: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KicadFootprint {
    pub reference: String,
    pub value: String,
    /// The footprint's library name, `Library:Footprint` (or just `Footprint`).
    pub name: String,
    /// Every field (property) by its name, hidden ones too: what `${NAME}` in its text reads.
    pub fields: Vec<(String, String)>,
    /// The footprint's id (`uuid`, `tstamp` before KiCad 8): KiCad saves a cross reference such
    /// as `${R7:VALUE}` with it in place of the reference.
    pub uuid: String,
    pub layer: String,
    /// Board X/Y in millimetres and footprint rotation in degrees.
    pub at: [f64; 3],
    pub models: Vec<KicadModel>,
    /// Pads in the footprint frame, as the board file stores them.
    pub pads: Vec<KicadPad>,
    /// Graphics on silk, copper or Edge.Cuts in the footprint frame, as the board file stores them.
    pub graphics: Vec<KicadStroke>,
    /// Text on silk or copper in the footprint frame, as the board file stores it.
    pub texts: Vec<KicadText>,
}

/// Text on a copper or silkscreen layer, in its containing frame.
#[derive(Clone, Debug, PartialEq)]
pub struct KicadText {
    pub text: String,
    /// X/Y in millimetres in the containing frame, and the rotation in degrees. A footprint's
    /// text stores its rotation on the board, not relative to the footprint (KiCad 5 files as well).
    pub at: [f64; 3],
    /// A footprint text KiCad may draw upside down: `(unlocked yes)`, or `unlocked` in its `at`.
    /// Other footprint text is turned to read upright (see [`footprint_text_angle`]).
    pub unlocked: bool,
    pub layer: String,
    /// Cap height and glyph width in millimetres.
    pub height: f64,
    pub width: f64,
    /// Stroke width in millimetres (the outlines are filled, so it only records the file's value).
    pub thickness: f64,
    /// Bold, as the file says. The built-in font has no bold face, so bold text is drawn in its regular one.
    pub bold: bool,
    pub italic: bool,
    /// The text reads from the other side of the board.
    pub mirror: bool,
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
    /// A text box's width in millimetres: its text is wrapped between words to fit it when it is
    /// drawn (after its variables are expanded), and each line is set by the justification.
    pub wrap: Option<f64>,
    /// A footprint's dimension text, which is kept with the board's (it is in board coordinates):
    /// the index of its footprint in the board's, whose variables (`${REFERENCE}`) it reads.
    pub footprint: Option<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KicadModel {
    pub path: String,
    /// Model-local translation in millimetres (KiCad's legacy `at` token is in inches and is
    /// converted when read).
    pub at: [f64; 3],
    pub scale: [f64; 3],
    /// Model-local Euler rotation in degrees, applied about X, then Y, then Z. KiCad measures it
    /// in the board's Y-down frame, so it turns the other way in SolidCraft's Y-up world.
    pub rotate: [f64; 3],
}

/// A pad in the footprint frame. `at[2]` is its rotation in degrees.
#[derive(Clone, Debug, PartialEq)]
pub struct KicadPad {
    pub at: [f64; 3],
    pub size: [f64; 2],
    /// `thru_hole`, `np_thru_hole`, `smd` or `connect`.
    pub kind: String,
    /// `circle`, `rect`, `oval`, `roundrect`, `trapezoid` or `custom`.
    pub shape: String,
    pub layers: Vec<String>,
    /// `(width, height)` of the drill, if any.
    pub drill: Option<[f64; 2]>,
    /// How far the pad's copper sits from its position (and its hole), in the pad's own frame:
    /// `(drill … (offset dx dy))`. The hole stays at `at`.
    pub offset: [f64; 2],
    pub roundrect_ratio: f64,
    /// A trapezoid pad's `(rect_delta dx dy)`: how much each pair of opposite sides is skewed.
    pub rect_delta: [f64; 2],
    /// Pad margin, inherited from its footprint when absent; explicit zero is retained.
    pub solder_mask_margin: Option<f64>,
}

/// A polyline of a schematic or copper object in its containing frame.
#[derive(Clone, Debug, PartialEq)]
pub struct KicadStroke {
    /// Circular geometry before display tessellation: center/end or start/mid/end.
    pub circular: Option<Vec<[f64; 2]>>,
    /// The exact outline of a rectangle with round corners or a polygon with arcs, in the stroke's
    /// own frame. `points` is how it is drawn.
    pub outline: Option<Loop2>,
    pub layer: String,
    pub points: Vec<[f64; 2]>,
    pub closed: bool,
    pub filled: bool,
    pub width: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct KicadVia {
    /// Board frame.
    pub at: [f64; 2],
    pub size: f64,
    /// 0: no hole (the holes option left it out).
    pub drill: f64,
    /// The copper layers it spans, from one end to the other (KiCad writes the two ends).
    pub layers: Vec<String>,
    /// Whether the solder mask covers it on the front and on the back: its own setting, or the
    /// board's (`(setup (tenting …))`) where it has none.
    pub tented: [bool; 2],
}

impl KicadVia {
    /// The outer faces its layers reach: front, back. A via the file names no layers for runs
    /// through the board, as KiCad's own default is.
    pub fn faces(&self) -> [bool; 2] {
        let all = self.layers.is_empty() || self.layers.iter().any(|l| l == "*.Cu" || l == "F&B.Cu");
        [all || self.layers.iter().any(|l| l == "F.Cu"), all || self.layers.iter().any(|l| l == "B.Cu")]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct KicadZone {
    pub layer: String,
    /// Each filled polygon is a closed contour in the board frame; later ones may be holes.
    pub contours: Vec<Vec<[f64; 2]>>,
}

/// A hole through the board, in the board frame.
#[derive(Clone, Debug, PartialEq)]
pub struct KicadDrill {
    pub center: [f64; 2],
    /// Round holes have equal sides; a slot is a stadium of this width and height.
    pub size: [f64; 2],
    /// The direction of a slot's width in the board frame, in radians anticlockwise from +X (its
    /// pad's rotation on the board).
    pub angle: f64,
    /// A plated hole, with copper on its wall: a via's, or a `thru_hole` pad's. KiCad's drill files
    /// put these in the plated (PTH) file and an `np_thru_hole` pad's in the unplated (NPTH) one.
    pub plated: bool,
}

/// A KiCad board and the reusable component placements it references.
pub struct KicadImport {
    pub feature: crate::MeshFeature,
    pub plan: crate::MeshPlan,
    /// Exact STEP payload by model slot; placements use the same plan as mesh models.
    pub component_steps: BTreeMap<usize, String>,
    /// The board substrate as a solid (STEP), when it could be built: the engine adds it as an
    /// Import feature in the board's component. `None`: the mesh feature holds the board.
    pub board_step: Option<String>,
    /// The board outline's lower-left corner in the import's own frame (the smallest X and Y):
    /// moving the import by `-corner` puts that corner at the origin. `None`: the board has no
    /// closed outline to measure.
    pub corner: Option<[f64; 2]>,
}

/// A model file a loader found for a footprint's reference (`(model "…")`): the reference can
/// name a file this machine does not have — KiCad 10's 3D library ships STEP only, while a board
/// drawn with older footprints names `….wrl` — so the loader reports the file it read and the
/// format follows that path, not the reference.
pub struct KicadModelFile {
    /// The file the bytes came from.
    pub path: String,
    pub bytes: Vec<u8>,
}

/// Load a KiCad model reference. The engine resolves project and environment paths.
pub type KicadLoader<'a> = &'a mut dyn FnMut(&str) -> std::result::Result<KicadModelFile, String>;

/// Is this a KiCad project (`.kicad_pro`) or PCB (`.kicad_pcb`) path, any case?
pub fn is_kicad_path(path: &str) -> bool {
    Path::new(path).extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("kicad_pro") || e.eq_ignore_ascii_case("kicad_pcb"))
}

/// The smallest board thickness, in millimetres, the import believes.
///
/// The import options window's "Board thickness" row offers the same range (see
/// [`crate::formats`]), so the thickness the window shows for a file and the thickness the import
/// uses for that file are the same number.
pub(crate) const BOARD_THICKNESS_MIN_MM: f64 = 0.01;

/// The largest board thickness, in millimetres, the import believes (see
/// [`BOARD_THICKNESS_MIN_MM`]).
pub(crate) const BOARD_THICKNESS_MAX_MM: f64 = 1000.0;

/// The board's own thickness (mm), from its `(general (thickness …))`: the import options window
/// shows it before the board is built. `None` when the file cannot be read or names no valid
/// thickness.
pub fn kicad_board_thickness(bytes: &[u8]) -> Option<f64> {
    if bytes.len() > MAX_KICAD_BYTES {
        return None;
    }
    let source = std::str::from_utf8(bytes).ok()?;
    let tokens = tokenize(source).ok()?;
    for (index, token) in tokens.iter().enumerate() {
        if !matches!(token, Token::Atom("general")) {
            continue;
        }
        let mut depth = 0usize;
        for (offset, token) in tokens.iter().enumerate().skip(index + 1) {
            match token {
                Token::Open => depth += 1,
                Token::Close if depth == 0 => break,
                Token::Close => depth -= 1,
                Token::Atom("thickness") => {
                    let value = tokens.get(offset + 1).and_then(|token| match token {
                        Token::Atom(value) => value.parse::<f64>().ok(),
                        _ => None,
                    })?;
                    return (value.is_finite() && (BOARD_THICKNESS_MIN_MM..=BOARD_THICKNESS_MAX_MM).contains(&value)).then_some(value);
                }
                _ => {}
            }
        }
    }
    None
}

/// The thickness of the board a KiCad project or PCB path names, read from its file without
/// building it (the import options start at it; `doc.open` uses it when given no `thickness`).
pub fn kicad_file_thickness(path: &str) -> Option<f64> {
    let board = kicad_board_path(Path::new(path)).ok()?;
    let bytes = crate::vfs::read(&board.to_string_lossy(), MAX_KICAD_BYTES).ok()?;
    kicad_board_thickness(&bytes)
}

/// The most files [`kicad_board_path`] reads from a project's folder to learn how its board's name
/// is written; a larger folder falls back to opening the board under each name.
const MAX_LISTED_FILES: usize = 10_000;

/// Resolve a selected KiCad project to its same-stem board, or keep a directly selected board.
///
/// The board keeps the case the project's own extension has (`DEMO.KICAD_PRO` stands for
/// `DEMO.KICAD_PCB`): a case-sensitive filesystem has no other one.
pub fn kicad_board_path(path: &Path) -> Result<PathBuf> {
    let extension = path.extension().and_then(|e| e.to_str());
    match extension.map(str::to_ascii_lowercase).as_deref() {
        Some("kicad_pro") => {
            // The underscore is not a letter, so the case is read from the extension as written.
            let upper = extension == Some("KICAD_PRO");
            let names = if upper { ["KICAD_PCB", "kicad_pcb"] } else { ["kicad_pcb", "KICAD_PCB"] };
            let candidates: Vec<PathBuf> = names.iter().map(|board| path.with_extension(board)).collect();
            // The board beside the project in its own case, else the one in the other case: a
            // case-sensitive filesystem has one of them. With neither there, the first stands, so
            // the failure names the board the project is expected to have.
            // A case-insensitive filesystem (Windows, macOS) finds a board under either name, so
            // a name the folder lists as written comes first: the board is then named as it is
            // on disk. A listing holds regular files only, so a board that is a link (or a
            // folder that cannot be listed) is found as before, by opening each name.
            let listed = path.parent().and_then(|dir| {
                let dir = dir.to_string_lossy();
                crate::vfs::files_in(if dir.is_empty() { "." } else { &dir }, MAX_LISTED_FILES).ok()
            });
            let as_listed = listed
                .as_ref()
                .and_then(|files| candidates.iter().find(|board| files.iter().any(|file| Path::new(file).file_name() == board.file_name())));
            let found = as_listed.or_else(|| candidates.iter().find(|board| crate::vfs::is_file(&board.to_string_lossy())));
            Ok(found.unwrap_or(&candidates[0]).clone())
        }
        Some("kicad_pcb") => Ok(path.to_path_buf()),
        _ => Err(IoError::Format(extension.unwrap_or("unknown").to_string())),
    }
}

/// Parse a KiCad PCB board. A project file is not board content; callers resolve it to its
/// same-stem `.kicad_pcb` before calling this function.
pub fn parse_kicad_board(bytes: &[u8], file: &str) -> Result<KicadBoard> {
    parse_kicad_board_with(bytes, file, KicadOptions::default())
}

/// Parse a KiCad PCB board with the importer's options (the colour, the opt-in stackup dimensions, and
/// whether a thickness is given to replace the board's, affect parsing).
pub fn parse_kicad_board_with(bytes: &[u8], file: &str, options: KicadOptions) -> Result<KicadBoard> {
    if bytes.len() > MAX_KICAD_BYTES {
        return Err(IoError::Invalid(format!("KiCad PCB file too large (limit {} MB)", MAX_KICAD_BYTES >> 20)));
    }
    let source = std::str::from_utf8(bytes).map_err(|_| IoError::Invalid("KiCad PCB file is not UTF-8".into()))?;
    let tokens = tokenize(source)?;
    let mut parser = Parser { tokens, next: 0, nodes: 0 };
    let root = parser.expression(0)?;
    if parser.next != parser.tokens.len() {
        return Err(IoError::Invalid("KiCad PCB has trailing s-expression data".into()));
    }
    if head(&root) != Some("kicad_pcb") {
        return Err(IoError::Invalid("not a KiCad PCB board file".into()));
    }

    let general = field(&root, "general");
    // Vias are tented on both sides unless the board says otherwise (KiCad's default).
    let tented = field(&root, "setup").map_or([true, true], |setup| tenting(setup, [true, true]));
    let stated_thickness = general.and_then(|g| field(g, "thickness"));
    let read_thickness = stated_thickness.and_then(|e| numbers(e, 1).ok()).and_then(|n| n.first().copied());
    let thickness = read_thickness.filter(|v| (BOARD_THICKNESS_MIN_MM..=BOARD_THICKNESS_MAX_MM).contains(v)).unwrap_or(1.6);
    // A thickness the board states but the import does not believe is replaced by 1.6 mm, and says
    // so; a caller who gives a thickness replaces it anyway, so there is nothing to say then.
    let mut thickness_note = match (stated_thickness, read_thickness, options.thickness) {
        (_, _, Some(_)) => None,
        (Some(_), Some(v), None) if thickness != v => {
            Some(format!("the board's thickness {v} mm is outside {BOARD_THICKNESS_MIN_MM} to {BOARD_THICKNESS_MAX_MM} mm, so 1.6 mm is used"))
        }
        (Some(_), None, None) => Some("the board's thickness could not be read, so 1.6 mm is used".to_string()),
        _ => None,
    };

    let color = options.color.map(|c| [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0]).unwrap_or(DEFAULT_BOARD_COLOR);
    let mut board = KicadBoard {
        name: Path::new(file).file_stem().and_then(|n| n.to_str()).filter(|n| !n.trim().is_empty()).unwrap_or("PCB").to_string(),
        thickness,
        outlines: Vec::new(),
        outline_profiles: Vec::new(),
        footprints: Vec::new(),
        tracks: Vec::new(),
        vias: Vec::new(),
        zones: Vec::new(),
        graphics: Vec::new(),
        texts: Vec::new(),
        drills: Vec::new(),
        embedded_files: Vec::new(),
        inner_layers: Vec::new(),
        mask_margin: field(&root, "setup").and_then(|e| scalar(e, "pad_to_mask_clearance")).unwrap_or(0.0),
        mask_thickness: ["F.Mask", "B.Mask"].map(|name| {
            field(&root, "setup")
                .and_then(|e| field(e, "stackup"))
                .and_then(|stack| children(stack).iter().find(|e| head(e) == Some("layer") && children(e).get(1).and_then(atom) == Some(name)))
                .and_then(|e| scalar(e, "thickness"))
                .filter(|v| *v > 0.0 && *v <= BOARD_THICKNESS_MAX_MM)
                .unwrap_or(MASK_DEPTH_DEFAULT)
        }),
        mask_min_width: field(&root, "setup").and_then(|e| scalar(e, "solder_mask_min_width")).is_some_and(|v| v != 0.0),
        copper_thicknesses: Vec::new(),
        unread_copper_thicknesses: Vec::new(),
        inner_bottoms: Vec::new(),
        copper_finish: None,
        color,
        warnings: Vec::new(),
    };
    let mut segments = Vec::new();
    let mut arc_points = MAX_POLYGON_ARC_POINTS;
    let mut model_count = 0usize;
    let mut pad_count = 0usize;
    let mut text_count = 0usize;
    let mut unmodelled = UnmodelledText::default();
    for item in children(&root) {
        match head(item) {
            Some("footprint" | "module") => {
                if board.footprints.len() >= MAX_FOOTPRINTS {
                    return Err(IoError::Invalid(format!("KiCad PCB has more than {MAX_FOOTPRINTS} footprints")));
                }
                match parse_footprint(
                    item,
                    &mut model_count,
                    &mut pad_count,
                    &mut text_count,
                    &mut board.warnings,
                    &mut unmodelled.dimension_lines,
                    &mut arc_points,
                ) {
                    Ok((footprint, dimensions)) => {
                        // Footprint graphics on Edge.Cuts are board edges, in board coordinates.
                        let transform = footprint_world(&footprint);
                        for stroke in &footprint.graphics {
                            if stroke.layer == "Edge.Cuts" {
                                push_stroke_segments(stroke, &transform, &mut segments)?;
                            }
                        }
                        let owner = board.footprints.len();
                        board.footprints.push(footprint);
                        for (text, lines) in dimensions {
                            if board.graphics.len().saturating_add(lines.len()) > MAX_GRAPHICS {
                                board.warnings.push("additional board graphics were skipped".into());
                            } else {
                                board.graphics.extend(lines);
                            }
                            if let Some(text) = text {
                                if board.texts.len() >= MAX_TEXTS {
                                    board.warnings.push("additional board text was skipped".into());
                                } else {
                                    board.texts.push(KicadText { footprint: Some(owner), ..text });
                                }
                            }
                        }
                    }
                    Err(reason) => board.warnings.push(format!("skipped a footprint: {reason}")),
                }
            }
            Some(kind @ ("gr_line" | "gr_rect" | "gr_arc" | "gr_circle" | "gr_poly" | "gr_curve" | "bezier")) => {
                let Some(layer) = layer_of(item) else { continue };
                let stroke = match parse_graphic(kind, item, &mut board.warnings, &mut arc_points) {
                    Some(stroke) => stroke,
                    None => continue,
                };
                if layer == "Edge.Cuts" {
                    push_stroke_segments(&stroke, &board_to_world(), &mut segments)?;
                } else if is_silk(&layer) || is_copper_layer(&layer) || (options.solder_mask == KicadSolderMask::Mesh && is_mask(&layer)) {
                    if board.graphics.len() >= MAX_GRAPHICS {
                        board.warnings.push("additional board graphics were skipped".into());
                    } else {
                        board.graphics.push(KicadStroke { layer, ..stroke });
                    }
                }
            }
            Some("gr_text") => {
                if let Some(text) = parse_text(item, 1) {
                    if board.texts.len() >= MAX_TEXTS {
                        board.warnings.push("additional board text was skipped".into());
                    } else {
                        board.texts.push(text);
                    }
                }
            }
            Some("gr_text_box") => match parse_text_box(item, 0.0) {
                Some((text, border)) => {
                    if let Some(border) = border {
                        if board.graphics.len() >= MAX_GRAPHICS {
                            board.warnings.push("additional board graphics were skipped".into());
                        } else {
                            board.graphics.push(border);
                        }
                    }
                    if let Some(text) = text {
                        if board.texts.len() >= MAX_TEXTS {
                            board.warnings.push("additional board text was skipped".into());
                        } else {
                            board.texts.push(text);
                        }
                    }
                }
                None => board.warnings.push("skipped an invalid gr_text_box".into()),
            },
            Some("dimension") => {
                let (text, lines, missing) = parse_dimension(item);
                if missing {
                    unmodelled.dimension_lines = unmodelled.dimension_lines.saturating_add(1);
                }
                if board.graphics.len().saturating_add(lines.len()) > MAX_GRAPHICS {
                    board.warnings.push("additional board graphics were skipped".into());
                } else {
                    board.graphics.extend(lines);
                }
                if let Some(text) = text {
                    if board.texts.len() >= MAX_TEXTS {
                        board.warnings.push("additional board text was skipped".into());
                    } else {
                        board.texts.push(text);
                    }
                }
            }
            Some("table") => {
                let (texts, lines) = parse_table(item, 0.0);
                if board.graphics.len().saturating_add(lines.len()) > MAX_GRAPHICS {
                    board.warnings.push("additional board graphics were skipped".into());
                } else {
                    board.graphics.extend(lines);
                }
                if board.texts.len().saturating_add(texts.len()) > MAX_TEXTS {
                    board.warnings.push("additional board text was skipped".into());
                } else {
                    board.texts.extend(texts);
                }
            }
            Some("segment") => {
                if let Some(track) = parse_track(item, &mut board.warnings) {
                    if board.tracks.len() >= MAX_TRACKS {
                        board.warnings.push("additional tracks were skipped".into());
                    } else {
                        board.tracks.push(track);
                    }
                }
            }
            Some("arc") => {
                if let Some(track) = parse_track_arc(item, &mut board.warnings) {
                    if board.tracks.len() >= MAX_TRACKS {
                        board.warnings.push("additional tracks were skipped".into());
                    } else {
                        board.tracks.push(track);
                    }
                }
            }
            Some("via") => {
                if let Some(via) = parse_via(item, tented, &mut board.warnings) {
                    if board.vias.len() >= MAX_VIAS {
                        board.warnings.push("additional vias were skipped".into());
                    } else {
                        board.vias.push(via);
                    }
                }
            }
            Some("zone") => {
                for zone in parse_zone(item, &mut board.warnings, &mut arc_points) {
                    if board.zones.len() >= MAX_ZONES {
                        board.warnings.push("additional zones were skipped".into());
                        break;
                    }
                    board.zones.push(zone);
                }
            }
            _ => {}
        }
    }
    let mut outline_points = 0usize;
    for segment in &segments {
        outline_points = outline_points.saturating_add(segment.polyline(CURVE_TOLERANCE.min(1e-3)).len());
        if outline_points > MAX_OUTLINE_SEGMENTS {
            return Err(IoError::Invalid(format!("KiCad board exceeds {MAX_OUTLINE_SEGMENTS} Edge.Cuts polyline points")));
        }
    }
    board.outline_profiles = join_outline_segments(segments, &mut board.warnings);
    if board.outline_profiles.len() > MAX_OUTLINE_LOOPS {
        return Err(IoError::Invalid(format!("KiCad board exceeds {MAX_OUTLINE_LOOPS} Edge.Cuts loops")));
    }
    board.outlines = board.outline_profiles.iter().map(|l| l.polyline(CURVE_TOLERANCE).iter().map(|p| [p.x, p.y]).collect()).collect();
    // Drilled holes are cut from the substrate.
    board.drills = board_drills(&board);
    if let Some(warning) = unmodelled.warning() {
        board.warnings.push(warning);
    }
    board.warnings.extend(approximated_pad_warnings(&board));
    collect_embedded_files(&root, &mut board.embedded_files, &mut board.warnings);
    board.inner_layers = inner_layer_depths(&root, &board);
    (board.copper_thicknesses, board.unread_copper_thicknesses, board.copper_finish) = stackup_copper(&root);
    if options.stackup_exact {
        match exact_stackup(&root, &board) {
            Ok((span, bottoms)) => {
                board.thickness = options.thickness.unwrap_or(span);
                board.inner_bottoms = bottoms;
                // The stackup gives the thickness, so the 1.6 mm is not used.
                thickness_note = None;
            }
            Err(reason) => board.warnings.push(format!("KiCad exact stackup ignored: {reason}")),
        }
    }
    board.warnings.extend(thickness_note);
    expand_text_variables(&mut board, &root);
    Ok(board)
}

/// The inner copper layers of a board and how deep each sits (see [`KicadBoard::inner_layers`]).
/// A layer counts when the board's layer table lists it or anything is drawn on it. Their depths
/// follow the board's stackup when it is simple to read, else the layers are spaced evenly
/// through the board: In1 at 1/(n+1) of the way from the front face, In2 at 2/(n+1), and so on.
fn inner_layer_depths(root: &Expr<'_>, board: &KicadBoard) -> Vec<(u32, f64)> {
    let mut found: std::collections::BTreeSet<u32> = std::collections::BTreeSet::new();
    let mut note = |name: &str| {
        if let Some(CopperLayer::Inner(n)) = copper_layer(name) {
            found.insert(n);
        }
    };
    for entry in field(root, "layers").map(children).unwrap_or_default() {
        if let Some(name) = children(entry).get(1).and_then(atom) {
            note(name);
        }
    }
    board.tracks.iter().for_each(|track| note(&track.layer));
    board.zones.iter().for_each(|zone| note(&zone.layer));
    board.graphics.iter().for_each(|graphic| note(&graphic.layer));
    board.texts.iter().for_each(|text| note(&text.layer));
    for footprint in &board.footprints {
        footprint.texts.iter().for_each(|text| note(&text.layer));
        footprint.pads.iter().flat_map(|pad| pad.layers.iter()).for_each(|layer| note(layer));
    }
    let Some(last) = found.iter().next_back().copied() else { return Vec::new() };
    if let Some(depths) = stackup_depths(root, &found) {
        return depths;
    }
    found.iter().map(|n| (*n, f64::from(*n) / f64::from(last + 1))).collect()
}

/// Where the board's stackup puts each inner copper layer, as a fraction of the way from the
/// front copper's inner face to the back copper's: the layers between the two, each with its own
/// `(thickness …)`. `None` when the board has no stackup, a layer in it lacks a thickness, a layer
/// is made of sublayers, or it does not name every inner layer the board uses.
fn stackup_depths(root: &Expr<'_>, inner: &std::collections::BTreeSet<u32>) -> Option<Vec<(u32, f64)>> {
    let stackup = field(field(root, "setup")?, "stackup")?;
    let mut rows: Vec<(&str, f64)> = Vec::new();
    for layer in children(stackup).iter().filter(|e| head(e) == Some("layer")) {
        // KiCad 9 writes it as a bare word, older files as a field.
        if field(layer, "addsublayer").is_some() || children(layer).iter().any(|c| atom(c) == Some("addsublayer")) {
            return None;
        }
        let name = children(layer).get(1).and_then(atom)?;
        let thickness = field(layer, "thickness").and_then(|e| numbers_but(e, 1, "locked").ok()).and_then(|n| n.first().copied());
        rows.push((name, thickness.unwrap_or(f64::NAN)));
    }
    let front = rows.iter().position(|(name, _)| *name == "F.Cu")?;
    let back = rows.iter().position(|(name, _)| *name == "B.Cu")?;
    let between = rows.get(front + 1..back)?;
    if between.iter().any(|(_, thickness)| !(thickness.is_finite() && *thickness > 0.0)) {
        return None;
    }
    let span: f64 = between.iter().map(|(_, thickness)| thickness).sum();
    if !(span.is_finite() && span > 0.0) {
        return None;
    }
    let mut depths = Vec::new();
    for n in inner {
        let name = format!("In{n}.Cu");
        let at = between.iter().position(|(row, _)| *row == name)?;
        let before: f64 = between.iter().take(at).map(|(_, thickness)| thickness).sum();
        let centre = before + between.get(at)?.1 / 2.0;
        depths.push((*n, (centre / span).clamp(0.0, 1.0)));
    }
    Some(depths)
}

type StackupBands = Vec<(u32, (f64, f64))>;

/// Read bounded stackup dimensions; no partial result changes the legacy placement.
fn exact_stackup(root: &Expr<'_>, board: &KicadBoard) -> std::result::Result<(f64, StackupBands), &'static str> {
    let stackup = field(root, "setup").and_then(|e| field(e, "stackup")).ok_or("no setup stackup")?;
    let rows: Vec<_> = children(stackup).iter().filter(|e| head(e) == Some("layer")).collect();
    if rows.iter().any(|row| field(row, "addsublayer").is_some() || children(row).iter().any(|e| atom(e) == Some("addsublayer"))) {
        return Err("sublayers are unsupported");
    }
    let name = |row: &Expr<'_>| children(row).get(1).and_then(atom).map(str::to_string);
    let front = rows.iter().position(|r| name(r).as_deref() == Some("F.Cu")).ok_or("missing F.Cu")?;
    let back = rows.iter().position(|r| name(r).as_deref() == Some("B.Cu")).ok_or("missing B.Cu")?;
    let between = rows.get(front + 1..back).ok_or("invalid copper order")?;
    let mut dimensions = Vec::new();
    let mut ids = Vec::new();
    for row in between.iter().rev() {
        let name = name(row).ok_or("unnamed layer")?;
        let t = field(row, "thickness").ok_or("layer missing thickness")?;
        let values = numbers_but(t, 1, "locked").map_err(|_| "unreadable layer thickness")?;
        let [t] = values.as_slice() else {
            return Err("unreadable layer thickness");
        };
        let t = *t;
        let copper = copper_layer(&name);
        if !t.is_finite() || t < 0.0 || t > BOARD_THICKNESS_MAX_MM || (copper.is_some() && !COPPER_THICKNESS_RANGE.contains(&t)) {
            return Err("layer thickness out of range");
        }
        if let Some(CopperLayer::Inner(n)) = copper {
            if ids.contains(&Some(n)) {
                return Err("duplicate inner copper");
            }
            ids.push(Some(n));
        } else if copper.is_some() || !name.starts_with("dielectric") {
            return Err("unsupported layer between outer copper");
        } else {
            ids.push(None);
        }
        dimensions.push(t);
    }
    let bands = cad_geom::vec_geom::stacked_bands(&dimensions, BOARD_THICKNESS_MAX_MM).ok_or("stackup sum out of range")?;
    let span = bands.last().map_or(0.0, |band| band.1);
    let bottoms: Vec<_> = ids.into_iter().zip(bands).filter_map(|(id, band)| id.map(|id| (id, band))).collect();
    if span <= 0.0 {
        return Err("stackup sum is zero");
    }
    if span < BOARD_THICKNESS_MIN_MM {
        return Err("stackup sum out of range");
    }
    if board.inner_layers.iter().any(|(n, _)| !bottoms.iter().any(|(id, _)| id == n)) {
        return Err("missing inner copper");
    }
    Ok((span, bottoms))
}

/// The thinnest and thickest copper foil the import believes (mm): KiCad's stackup offers foils of
/// a few micrometres to a few ounces; a value outside this is not read and the layer keeps 1 oz.
const COPPER_THICKNESS_RANGE: std::ops::RangeInclusive<f64> = 0.001..=1.0;

/// The copper layers' thicknesses and the surface finish the board's stackup gives (see
/// [`KicadBoard::copper_thicknesses`] and [`KicadBoard::copper_finish`]). A copper row whose
/// thickness is missing, unreadable or out of range is left out, so its layer keeps the default.
fn stackup_copper(root: &Expr<'_>) -> (Vec<(String, f64)>, Vec<String>, Option<String>) {
    let Some(stackup) = field(root, "setup").and_then(|setup| field(setup, "stackup")) else { return (Vec::new(), Vec::new(), None) };
    // By the layer each row names (`In1.Cu` and `In01.Cu` are one layer), so the table holds at
    // most one row per copper layer; the first usable row for a layer wins.
    let mut copper: BTreeMap<CopperLayer, (String, f64)> = BTreeMap::new();
    // A layer whose only rows give a thickness that cannot be used; a row the file leaves without
    // one is the default and not reported.
    let mut unread: BTreeMap<CopperLayer, String> = BTreeMap::new();
    for layer in children(stackup).iter().filter(|e| head(e) == Some("layer")) {
        let Some((name, id)) = children(layer).get(1).and_then(atom).and_then(|name| Some((name, copper_layer(name)?))) else { continue };
        if copper.contains_key(&id) {
            continue;
        }
        let Some(given) = field(layer, "thickness") else { continue };
        let thickness = numbers_but(given, 1, "locked").ok().and_then(|n| n.first().copied());
        match thickness.filter(|t| COPPER_THICKNESS_RANGE.contains(t)) {
            Some(thickness) => {
                unread.remove(&id);
                copper.insert(id, (name.to_string(), thickness));
            }
            None => {
                unread.entry(id).or_insert_with(|| name.to_string());
            }
        }
    }
    let finish = field(stackup, "copper_finish").and_then(|e| children(e).get(1)).and_then(atom).map(str::to_string);
    (copper.into_values().collect(), unread.into_values().collect(), finish)
}

/// The foil thickness (mm) of one copper layer of `board`: its stackup's, else 1 oz.
fn foil_thickness(board: &KicadBoard, layer: CopperLayer) -> f64 {
    board.copper_thicknesses.iter().find(|(name, _)| copper_layer(name) == Some(layer)).map_or(COPPER_THICKNESS, |(_, t)| *t)
}

/// Put each text's variables in, as KiCad draws them: `${REVISION}` and the title block's other
/// names, `${LAYER}`, and in a footprint's text its fields (`${REFERENCE}`, `${VALUE}`, any field by
/// its exact name, hidden ones too), `${FOOTPRINT_NAME}` and `${FOOTPRINT_LIBRARY}`; `${R7:VALUE}`
/// reads another footprint's. Names are case-sensitive; an unknown one stays as written. A text
/// that comes out empty (a revision the board never set) is dropped.
fn expand_text_variables(board: &mut KicadBoard, root: &Expr<'_>) {
    let title = title_block_variables(root);
    let layers = layer_names(root);
    // Each reference and id to its footprint, the first one when two share it.
    let mut by_reference: std::collections::HashMap<&str, &KicadFootprint> = std::collections::HashMap::new();
    for footprint in &board.footprints {
        by_reference.entry(footprint.reference.as_str()).or_insert(footprint);
    }
    for footprint in board.footprints.iter().filter(|f| !f.uuid.is_empty()) {
        by_reference.entry(footprint.uuid.as_str()).or_insert(footprint);
    }
    let vars = TextVariables { title: &title, layers: &layers, footprints: &by_reference };
    let stopped = std::cell::RefCell::new(Vec::<String>::new());
    let expand_all = |texts: &[KicadText], footprint: Option<&KicadFootprint>| -> Vec<KicadText> {
        texts
            .iter()
            .filter_map(|text| {
                let budget = Budget::new();
                let footprint = footprint.or_else(|| text.footprint.and_then(|i| board.footprints.get(i)));
                let resolve = |name: &str, depth: usize| vars.resolve(name, &text.layer, footprint, depth, &budget);
                let expanded = expand_variables(&text.text, 0, &budget, &resolve);
                if budget.spent() {
                    stopped.borrow_mut().push(footprint.map_or_else(|| "a board text".to_string(), |f| f.reference.clone()));
                }
                (!expanded.trim().is_empty()).then(|| KicadText { text: expanded, ..text.clone() })
            })
            .collect()
    };
    let board_texts = expand_all(&board.texts, None);
    let footprint_texts: Vec<Vec<KicadText>> = board.footprints.iter().map(|footprint| expand_all(&footprint.texts, Some(footprint))).collect();
    let mut stopped = stopped.into_inner();
    board.texts = board_texts;
    for (footprint, texts) in board.footprints.iter_mut().zip(footprint_texts) {
        footprint.texts = texts;
    }
    if !stopped.is_empty() {
        let count = stopped.len();
        stopped.dedup();
        stopped.truncate(5);
        board.warnings.push(format!("text variables nested too deeply in {count} text(s) were left partly as written ({})", stopped.join(", ")));
    }
}

/// The work one text's variables may take: each name looked up and each character a value
/// holds, values that are then left out included. A text whose budget runs out keeps the rest of
/// its variables as written.
const MAX_VARIABLE_WORK: usize = 100_000;

/// What is left of one text's [`MAX_VARIABLE_WORK`].
struct Budget(std::cell::Cell<usize>);

impl Budget {
    fn new() -> Budget {
        Budget(std::cell::Cell::new(MAX_VARIABLE_WORK))
    }

    /// Take `work` from the budget; `false`, and nothing left, when it does not hold that much.
    fn spend(&self, work: usize) -> bool {
        let left = self.0.get();
        self.0.set(left.saturating_sub(work));
        work <= left && left > 0
    }

    fn spent(&self) -> bool {
        self.0.get() == 0
    }
}

/// What a board's text variables read: its title block, its layers' names, its footprints by
/// reference and by id.
struct TextVariables<'a> {
    title: &'a [(String, String)],
    layers: &'a std::collections::HashMap<String, String>,
    footprints: &'a std::collections::HashMap<&'a str, &'a KicadFootprint>,
}

impl TextVariables<'_> {
    /// The value of the variable `name` in a text on `layer` (in `footprint`'s text, or the
    /// board's for `None`), `depth` names deep; `None` when there is no such variable or `budget`
    /// is spent. A cross reference (`R7:VALUE`, or the footprint's id in place of `R7`) reads that
    /// footprint's; qualifiers are followed one after another, at most [`MAX_VARIABLE_DEPTH`] of
    /// them.
    fn resolve(&self, name: &str, layer: &str, footprint: Option<&KicadFootprint>, depth: usize, budget: &Budget) -> Option<String> {
        if !budget.spend(1) {
            return None;
        }
        let (mut name, mut layer, mut footprint) = (name, layer, footprint);
        let mut hops = 0usize;
        while let Some((reference, rest)) = name.split_once(':') {
            hops += 1;
            if hops > MAX_VARIABLE_DEPTH {
                return None;
            }
            let Some(other) = self.footprints.get(reference).copied() else {
                return Some(format!("<Unknown reference: {reference}>"));
            };
            (name, layer, footprint) = (rest, other.layer.as_str(), Some(other));
        }
        if let Some(footprint) = footprint {
            let (library, part) = footprint.name.split_once(':').unwrap_or(("", footprint.name.as_str()));
            match name {
                "REFERENCE" => return Some(footprint.reference.clone()),
                "VALUE" => return Some(footprint.value.clone()),
                "FOOTPRINT_NAME" => return Some(part.to_string()),
                "FOOTPRINT_LIBRARY" => return Some(library.to_string()),
                _ => {}
            }
            if let Some((_, value)) = footprint.fields.iter().find(|(key, _)| key == name) {
                // A field is read as KiCad shows it: its own variables put in, in its footprint.
                if depth >= MAX_VARIABLE_DEPTH {
                    return None;
                }
                let value =
                    expand_variables(value, depth + 1, budget, &|inner: &str, d: usize| self.resolve(inner, layer, Some(footprint), d, budget));
                // One field's value is no longer than a whole text may be.
                return (value.len() <= MAX_EXPANDED_TEXT).then_some(value);
            }
        }
        if name == "LAYER" {
            return Some(self.layers.get(layer).cloned().unwrap_or_else(|| default_layer_name(layer).to_string()));
        }
        self.title.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone())
    }
}

/// `text` with each `${NAME}` that `resolve` knows replaced by its value; a name is expanded
/// first (`${${REFERENCE}}` reads the variable named by the reference), and a `${` that is never
/// closed runs to the end of the text, as KiCad reads it. Once `budget` is spent the rest of the
/// text stays as written.
fn expand_variables(text: &str, depth: usize, budget: &Budget, resolve: &dyn Fn(&str, usize) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len().min(MAX_EXPANDED_TEXT));
    let mut rest = text;
    while let Some(at) = rest.find("${") {
        if out.len() > MAX_EXPANDED_TEXT || budget.spent() {
            break;
        }
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let mut open = 1usize;
        let mut end = None;
        for (index, ch) in after.char_indices() {
            if after[index..].starts_with("${") {
                open += 1;
            } else if ch == '}' {
                open -= 1;
                if open == 0 {
                    end = Some(index);
                    break;
                }
            }
        }
        let (inner, next) = match end {
            Some(index) => (&after[..index], &after[index + 1..]),
            None => (after, ""),
        };
        let name = if depth < MAX_VARIABLE_DEPTH { expand_variables(inner, depth + 1, budget, resolve) } else { inner.to_string() };
        // A value that would take the text past the limit is left out, its name kept; its
        // characters count against the budget either way.
        match resolve(&name, depth).filter(|value| budget.spend(value.len()) && out.len() + value.len() <= MAX_EXPANDED_TEXT) {
            Some(value) => out.push_str(&value),
            None => {
                out.push_str("${");
                out.push_str(&name);
                if end.is_some() {
                    out.push('}');
                }
            }
        }
        rest = next;
    }
    out.push_str(rest);
    out
}

/// The title block's text variables; each is defined (empty when the board does not set it).
fn title_block_variables(root: &Expr<'_>) -> Vec<(String, String)> {
    let block = field(root, "title_block");
    let entry = |key: &str| block.and_then(|b| field(b, key)).and_then(|e| children(e).get(1)).and_then(atom).unwrap_or_default().to_string();
    let mut vars = vec![
        ("TITLE".to_string(), entry("title")),
        ("ISSUE_DATE".to_string(), entry("date")),
        ("REVISION".to_string(), entry("rev")),
        ("COMPANY".to_string(), entry("company")),
    ];
    for n in 1..=9 {
        let comment = block
            .map(children)
            .unwrap_or_default()
            .iter()
            .filter(|e| head(e) == Some("comment"))
            .find(|e| children(e).get(1).and_then(atom) == Some(n.to_string().as_str()))
            .and_then(|e| children(e).get(2))
            .and_then(atom)
            .unwrap_or_default()
            .to_string();
        vars.push((format!("COMMENT{n}"), comment));
    }
    vars
}

/// The names the board gives its layers (`(5 "F.SilkS" user "Top silk")`), by their canonical name.
fn layer_names(root: &Expr<'_>) -> std::collections::HashMap<String, String> {
    let mut names = std::collections::HashMap::new();
    for entry in field(root, "layers").map(children).unwrap_or_default() {
        let parts = children(entry);
        if let (Some(canonical), Some(user)) = (parts.get(1).and_then(atom), parts.get(3).and_then(atom)) {
            names.insert(canonical.to_string(), user.to_string());
        }
    }
    names
}

/// The name KiCad shows for a layer the board's layer table does not name.
fn default_layer_name(layer: &str) -> &str {
    match layer {
        "F.SilkS" => "F.Silkscreen",
        "B.SilkS" => "B.Silkscreen",
        other => other,
    }
}

/// Every drilled hole of the board's pads and vias, in the board frame, and last the openings where
/// the board between two of them breaks out (see [`broken_walls`]).
fn board_drills(board: &KicadBoard) -> Vec<KicadDrill> {
    let mut drills = Vec::new();
    for footprint in &board.footprints {
        let transform = footprint_world(footprint);
        drills.extend(footprint.pads.iter().filter_map(|pad| pad_drill(&transform, pad)));
    }
    drills.extend(board.vias.iter().filter_map(via_drill));
    let regions = outline_loops(board).map(|loops| regions_from_loops(loops, None)).unwrap_or_default();
    let broken = broken_walls(&regions, &drills);
    drills.extend(broken);
    drills
}

/// The thinnest wall of board that stands, in millimetres. Two holes that only touch have none at
/// one point, which no solid can have, and no board either: a drill breaks a wall that thin out.
const THIN_WALL: f64 = 0.01;

/// The openings that break the board out where less than [`THIN_WALL`] of it stands between two
/// drills, or between a drill and the board's edge or a cutout: slots as long as the wall is that
/// thin, and wide enough to open the holes' plating too.
fn broken_walls(regions: &[Region2], drills: &[KicadDrill]) -> Vec<KicadDrill> {
    let grown = |drill: &KicadDrill| {
        let (lo, hi) = drill_box(drill);
        (Vec2::new(lo.x - THIN_WALL, lo.y - THIN_WALL), Vec2::new(hi.x + THIN_WALL, hi.y + THIN_WALL))
    };
    // Is there a region that both drills are cut from and the opening between them stands on?
    let stands = |opening: &KicadDrill, drills: [&KicadDrill; 2]| {
        let at = Vec2::new(opening.center[0], opening.center[1]);
        regions.iter().any(|region| region_takes_drill(region, region.holes.len(), at) && drills.iter().all(|drill| is_cut_from(region, drill)))
    };
    let mut broken = Vec::new();
    let mut holes: Vec<(&KicadDrill, Box2, Loop2)> =
        drills.iter().filter_map(|drill| Some((drill, grown(drill), drill_region(drill, 0.0)?.outer))).collect();
    holes.sort_by(|(_, a, _), (_, b, _)| a.0.x.total_cmp(&b.0.x));
    for (n, (drill, at, _)) in holes.iter().enumerate() {
        // In order of X, those that start before this one ends are all that can be near it.
        for (other, _, outline) in holes.iter().skip(n + 1).take_while(|(_, b, _)| b.0.x <= at.1.x).filter(|(_, b, _)| boxes_meet(*at, *b)) {
            if !is_same_hole(drill, other) {
                broken.extend(broken_wall(drill, outline, false).into_iter().filter(|opening| stands(opening, [*drill, *other])));
            }
        }
    }
    let edges: Vec<(&Region2, Vec<Option<Box2>>)> =
        regions.iter().map(|region| (region, std::iter::once(&region.outer).chain(&region.holes).map(loop_frame).collect())).collect();
    for (drill, at, _) in &holes {
        let center = Vec2::new(drill.center[0], drill.center[1]);
        for (region, frames) in &edges {
            let near = |edge: &Loop2, frame: &Option<Box2>| {
                frame.is_none_or(|frame| boxes_meet(*at, frame)) && distance_to_loop(edge, center).is_some_and(|d| d < drill_reach(drill) + THIN_WALL)
            };
            // Centred in a cutout, a drill is open to it, and can still reach what is beyond its edge.
            let close: Vec<(usize, &Loop2)> = std::iter::once(&region.outer)
                .chain(&region.holes)
                .zip(frames)
                .enumerate()
                .filter(|(i, (edge, frame))| near(edge, frame) && (*i == 0 || !edge.contains(center)))
                .map(|(i, (edge, _))| (i, edge))
                .collect();
            if !close.is_empty() && is_cut_from(region, drill) {
                let openings = close.into_iter().flat_map(|(i, edge)| broken_wall(drill, edge, i == 0));
                broken.extend(
                    openings.filter(|opening| region_takes_drill(region, region.holes.len(), Vec2::new(opening.center[0], opening.center[1]))),
                );
            }
        }
    }
    broken
}

/// Is the drill cut from this drawn region: centred on it, or in a cutout and past its edge?
fn is_cut_from(region: &Region2, drill: &KicadDrill) -> bool {
    let (center, cutouts) = (Vec2::new(drill.center[0], drill.center[1]), region.holes.len());
    region_takes_drill(region, cutouts, center) || reaches_from_cutout(region, cutouts, center, drill_reach(drill))
}

/// The slots that break the wall between `drill` and the outline of another opening where it is
/// thinner than [`THIN_WALL`]; with `inside` the drill is inside the outline and the opening is all
/// that is outside it. None at a place where the two run into each other deeper than that: they are
/// one opening there already.
fn broken_wall(drill: &KicadDrill, outline: &Loop2, inside: bool) -> Vec<KicadDrill> {
    let center = Vec2::new(drill.center[0], drill.center[1]);
    // Moved out by the thinnest wall, the drill's own wall reaches the other's where what is
    // between the two is thinner.
    let Some(grown) = drill_region(drill, -THIN_WALL) else { return Vec::new() };
    // Plainly deep, and past the outline in one place only, as most half-holes are: no cut needed
    // to tell.
    let radius = drill.size[0].abs().min(drill.size[1].abs()) * 0.5;
    if distance_to_loop(outline, center).is_some_and(|away| away + THIN_WALL + CURVE_TOLERANCE < radius) {
        let edge = outline.polyline(1e-3);
        let past: Vec<bool> = grown.outer.polyline(1e-4).iter().map(|p| edge.contains(*p) != inside).collect();
        if past.iter().zip(past.iter().cycle().skip(1)).filter(|(here, next)| here != next).count() <= 2 {
            return Vec::new();
        }
    }
    let op = if inside { solidcraft_kernel::BoolOp::Cut } else { solidcraft_kernel::BoolOp::Intersect };
    let other = [solid(outline)];
    let Some(thin) = planar_cut(std::slice::from_ref(&grown), &other, op) else { return Vec::new() };
    let Some(deep) = drill_region(drill, THIN_WALL).map_or(Some(Vec::new()), |drill| planar_cut(&[drill], &other, op)) else { return Vec::new() };
    let deep: Vec<Vec2> = deep.iter().map(|piece| loop_sample_cached(&piece.outer, &piece.outer.polyline(1e-3))).collect();
    thin.iter().filter(|piece| !deep.iter().any(|p| piece.contains(*p))).filter_map(|piece| wall_opening(piece, &grown, center)).collect()
}

/// The slot that breaks a wall out, given the `piece` that the drill, `grown` by [`THIN_WALL`] about
/// its `center`, takes of the opening on the wall's other side.
fn wall_opening(piece: &Region2, grown: &Region2, center: Vec2) -> Option<KicadDrill> {
    // The wall is just thick enough where the grown drill's outline crosses the other opening's.
    let on_grown = |p: &Vec2| grown.outer.segs.iter().any(|side| side.distance_to(*p) < 1e-6);
    let tips: Vec<Vec2> = piece.outer.segs.iter().map(|side| side.start()).filter(on_grown).collect();
    let (a, b) = tips
        .iter()
        .flat_map(|a| tips.iter().map(move |b| (*a, *b)))
        .max_by(|(a, b), (c, d)| a.dist(*b).total_cmp(&c.dist(*d)))
        .filter(|(a, b)| a.dist(*b) > 1e-6)?;
    // From tip to tip along X, with the drill on the side of +Y or of -Y.
    let frame = Rigid2::onto(Vec2::ZERO, Vec2::new(1.0, 0.0), (a + b) * 0.5, b - a)?;
    let local = frame.inverse();
    let across: Aabb2 = piece.outer.polyline(1e-4).iter().map(|p| local.point(*p)).collect();
    // Over all of the other wall between the tips, the thin wall itself and both holes' plating;
    // further into the drill, so that the slot is centred on the board, clear of the other wall.
    let margin = THIN_WALL + PLATING_THICKNESS;
    let (from, to) = if local.point(center).y < 0.0 {
        (across.min.y - 3.0 * THIN_WALL - margin, across.max.y + margin)
    } else {
        (across.min.y - margin, across.max.y + 3.0 * THIN_WALL + margin)
    };
    // A corner of the other wall can lean over the thin wall past a tip: the slot, with its round
    // ends, reaches a little past it.
    let (middle, round) = ((from + to) * 0.5, (to - from) * 0.5);
    let half = a.dist(b).max(THIN_WALL) * 0.5;
    let (mut left, mut right) = (-half, half);
    for corner in piece.outer.segs.iter().map(|side| side.start()).filter(|p| !on_grown(p)).map(|p| local.point(p)) {
        let off = (corner.y - middle).abs().min(round);
        let past = round - (round * round - off * off).max(0.0).sqrt() + THIN_WALL;
        (left, right) = (left.min(corner.x - past), right.max(corner.x + past));
    }
    let at = frame.point(Vec2::new((left + right) * 0.5, middle));
    Some(KicadDrill { center: [at.x, at.y], size: [right - left, to - from], angle: frame.angle(), plated: false })
}

/// A pad's drilled hole on the board, if it has one; `transform` places its footprint.
fn pad_drill(transform: &Mat, pad: &KicadPad) -> Option<KicadDrill> {
    let drill = pad.drill?;
    let center = apply2(transform, pad.at[0], pad.at[1]);
    // The pad's own X axis, turned by its rotation in the footprint frame, on the board.
    let [ux, uy] = pad_axis(pad);
    let ahead = apply2(transform, pad.at[0] + ux, pad.at[1] + uy);
    let angle = solidcraft_feature_holes::ops::board_drill::direction_angle(center, ahead);
    Some(KicadDrill { center, size: [drill[0].abs(), drill[1].abs()], angle, plated: pad.kind == "thru_hole" })
}

/// A via's drilled hole on the board, unless it has none.
fn via_drill(via: &KicadVia) -> Option<KicadDrill> {
    // One that ends inside the board (blind, micro or buried) is not a hole through it: it does
    // not come out on the other side, and a face it reaches sees its copper, not a hole.
    (via.drill > 0.0 && via.faces() == [true, true]).then(|| KicadDrill {
        center: [via.at[0], -via.at[1]],
        size: [via.drill, via.drill],
        angle: 0.0,
        plated: true,
    })
}

/// Leave out the drilled holes `holes` does not keep. The substrate stays whole there and the copper
/// closes over the spot; an unplated pad, which is only its hole, goes with it. A hole that reaches
/// the board's edge or a cutout (a castellated pad) is always kept: it shapes the board.
fn keep_holes(board: &mut KicadBoard, holes: KicadHoles) {
    if holes == KicadHoles::All {
        return;
    }
    let outlines = &board.outlines;
    for footprint in &mut board.footprints {
        let transform = footprint_world(footprint);
        let mounting = footprint.name.rsplit(':').next().is_some_and(|name| name.to_ascii_lowercase().starts_with("mountinghole"));
        footprint.pads.retain_mut(|pad| {
            let Some(drill) = pad_drill(&transform, pad) else { return true };
            let unplated = pad.kind == "np_thru_hole";
            let kept = match holes {
                KicadHoles::None => false,
                KicadHoles::Mounting => mounting || unplated,
                KicadHoles::Pads | KicadHoles::All => true,
            };
            if kept || reaches_an_outline(outlines, &drill) {
                return true;
            }
            pad.drill = None;
            !unplated
        });
    }
    for via in &mut board.vias {
        if via_drill(via).is_some_and(|drill| !reaches_an_outline(outlines, &drill)) {
            via.drill = 0.0;
        }
    }
    board.drills = board_drills(board);
}

/// Does a drill reach an outline, the board's edge or a cutout's? Measured to the drill's own
/// shape, so a slot counts when its end comes to an edge and not when it only lies beside one.
fn reaches_an_outline(outlines: &[Vec<[f64; 2]>], drill: &KicadDrill) -> bool {
    solidcraft_feature_holes::ops::board_drill::hole_reaches_loops(drill.center, drill.size, drill.angle, outlines)
}

/// [`reaches_an_outline`] for a barrel, which is cut exactly: an outline is drawn with chords, so a
/// drill can cross its arc without reaching them. One that is only near an edge loses nothing to
/// the cut.
fn barrel_reaches_an_outline(outlines: &[Vec<[f64; 2]>], drill: &KicadDrill) -> bool {
    let size = drill.size.map(|side| side.abs() + 2.0 * CURVE_TOLERANCE);
    reaches_an_outline(outlines, &KicadDrill { size, ..drill.clone() })
}

/// The matrix that maps a board point (KiCad's Y down) to SolidCraft's Y up.
fn board_to_world() -> Mat {
    let mut m = solidcraft_doc::IDENTITY;
    m[1][1] = -1.0;
    m
}

/// The world transform of a footprint's own frame: KiCad's board position (Y negated), its
/// rotation, and the Y-down to Y-up map for footprint-local points.
fn footprint_world(footprint: &KicadFootprint) -> Mat {
    let position = solidcraft_doc::rigid(Vec3::new(footprint.at[0], -footprint.at[1], 0.0), Vec3::ZERO, Vec3::Z, footprint.at[2].to_radians());
    solidcraft_doc::mat_mul(&position, &board_to_world())
}

/// The matrix that puts a footprint-local point (board file convention) into the world.
fn apply2(m: &Mat, x: f64, y: f64) -> [f64; 2] {
    let p = solidcraft_doc::apply_point(m, Vec3::new(x, y, 0.0));
    [p.x, p.y]
}

fn layer_of(expr: &Expr<'_>) -> Option<String> {
    field(expr, "layer").and_then(|e| children(e).get(1)).and_then(atom).map(str::to_string)
}

fn scalar(expr: &Expr<'_>, name: &str) -> Option<f64> {
    field(expr, name).and_then(|e| numbers(e, 1).ok()).and_then(|n| n.first().copied())
}

fn is_mask(layer: &str) -> bool {
    matches!(layer, "F.Mask" | "B.Mask" | "*.Mask")
}

fn is_silk(layer: &str) -> bool {
    layer == "F.SilkS" || layer == "B.SilkS"
}

fn is_copper_layer(layer: &str) -> bool {
    copper_layer(layer).is_some()
}

/// The most inner copper layers (`In1.Cu` …) the import reads; KiCad itself stops at 30.
const MAX_INNER_LAYERS: u32 = 30;

/// A copper layer of the board, in stacking order: front, `In1.Cu` to `In<n>.Cu`, back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum CopperLayer {
    Front,
    Inner(u32),
    Back,
}

/// The copper layer a KiCad layer name means, `None` for any other layer.
fn copper_layer(name: &str) -> Option<CopperLayer> {
    match name {
        "F.Cu" => Some(CopperLayer::Front),
        "B.Cu" => Some(CopperLayer::Back),
        _ => {
            let digits = name.strip_prefix("In")?.strip_suffix(".Cu")?;
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let n: u32 = digits.parse().ok()?;
            (1..=MAX_INNER_LAYERS).contains(&n).then_some(CopperLayer::Inner(n))
        }
    }
}

/// Check the aggregate outline segment budget before expanding each stroke.
fn reserve_outline_segments(out: &mut Vec<Seg2>, count: usize) -> Result<()> {
    if out.len().checked_add(count).is_none_or(|total| total > MAX_OUTLINE_SEGMENTS) {
        return Err(IoError::Invalid(format!("KiCad board exceeds {MAX_OUTLINE_SEGMENTS} Edge.Cuts segments")));
    }
    out.try_reserve(count).map_err(|_| IoError::Invalid("KiCad outline segment allocation failed".into()))?;
    Ok(())
}

/// A loop moved by `transform`, which keeps lengths: its arcs stay arcs.
fn placed_loop(loop_: &Loop2, transform: &Mat) -> Loop2 {
    let world = |p: Vec2| {
        let [x, y] = apply2(transform, p.x, p.y);
        Vec2::new(x, y)
    };
    let arc = cad_geom::profile::ArcMap::rigid(world);
    Loop2 { segs: loop_.segs.iter().map(|s| s.mapped(world, arc)).collect() }
}

/// Turn a stroke into segments in its containing frame, applying `transform`.
fn push_stroke_segments(stroke: &KicadStroke, transform: &Mat, out: &mut Vec<Seg2>) -> Result<()> {
    if let Some(outline) = &stroke.outline {
        reserve_outline_segments(out, outline.segs.len())?;
        out.extend(placed_loop(outline, transform).segs);
        return Ok(());
    }
    if let Some(circular) = &stroke.circular {
        match circular.as_slice() {
            [c, e] => {
                let c = apply2(transform, c[0], c[1]);
                let e = apply2(transform, e[0], e[1]);
                let segs = Loop2::circle(Vec2::new(c[0], c[1]), distance2(c, e)).segs;
                reserve_outline_segments(out, segs.len())?;
                out.extend(segs);
                return Ok(());
            }
            [a, m, b] => {
                reserve_outline_segments(out, 1)?;
                out.push(arc_segment(apply2(transform, a[0], a[1]), apply2(transform, m[0], m[1]), apply2(transform, b[0], b[1])));
                return Ok(());
            }
            _ => {}
        }
    }
    let len = stroke.points.len();
    let count = len.saturating_sub(1) + usize::from(stroke.closed && len > 0);
    reserve_outline_segments(out, count)?;
    let mut points = stroke.points.iter().map(|p| {
        let p = apply2(transform, p[0], p[1]);
        Vec2::new(p[0], p[1])
    });
    let Some(first) = points.next() else { return Ok(()) };
    let mut previous = first;
    for point in points {
        out.push(Seg2::Line { a: previous, b: point });
        previous = point;
    }
    if stroke.closed {
        out.push(Seg2::Line { a: previous, b: first });
    }
    Ok(())
}

/// A graphical item as a stroke. Points are in the object's frame (no mapping applied).
fn parse_graphic(kind: &str, expr: &Expr<'_>, warnings: &mut Vec<String>, arc_points: &mut usize) -> Option<KicadStroke> {
    let layer = layer_of(expr).unwrap_or_default();
    // KiCad 7 and later write the width inside `(stroke (width 0.2) (type solid))`, earlier ones as
    // `(width 0.2)`. A filled shape is `(fill yes)` in KiCad 9 and `(fill solid)` before it.
    let width = field(expr, "stroke").and_then(|e| scalar(e, "width")).or_else(|| scalar(expr, "width"));
    let width = width.filter(|w| w.is_finite() && *w >= 0.0).unwrap_or(0.15);
    let fill = field(expr, "fill").and_then(|e| children(e).get(1)).and_then(atom);
    let filled = matches!(fill, Some("yes" | "solid"));
    let mut outline = None;
    let points = match kind {
        "gr_line" => match (point_of(expr, "start"), point_of(expr, "end")) {
            (Some(a), Some(b)) => vec![a, b],
            _ => return None,
        },
        "gr_rect" => match (point_of(expr, "start"), point_of(expr, "end")) {
            (Some(a), Some(b)) => {
                outline = scalar(expr, "radius").and_then(|radius| rounded_rect_outline(a, b, radius));
                match &outline {
                    Some(rounded) => rounded.polyline(PLATE_CHORD).iter().map(|p| [p.x, p.y]).collect(),
                    None => vec![a, [b[0], a[1]], b, [a[0], b[1]]],
                }
            }
            _ => return None,
        },
        "gr_arc" => match arc_through(expr, warnings) {
            Some([a, m, b]) => arc_points(a, m, b),
            None => return None,
        },
        "gr_circle" => match (point_of(expr, "center"), point_of(expr, "end")) {
            (Some(c), Some(e)) => circle_points(c, distance2(c, e)),
            _ => return None,
        },
        "gr_poly" => {
            let (points, exact) = poly_outline(expr, arc_points)?;
            outline = exact;
            points
        }
        "gr_curve" | "bezier" => match poly_points(expr) {
            Some(points) if points.len() == 4 => bezier_points(points[0], points[1], points[2], points[3]),
            _ => return None,
        },
        _ => return None,
    };
    if points.len() < 2 {
        warnings.push("skipped a degenerate graphic item".into());
        return None;
    }
    let closed = matches!(kind, "gr_circle" | "gr_poly" | "gr_rect" | "bezier") || filled;
    let circular = match kind {
        "gr_circle" => Some(vec![point_of(expr, "center")?, point_of(expr, "end")?]),
        "gr_arc" => arc_through(expr, warnings).map(|three| three.to_vec()),
        _ => None,
    };
    Some(KicadStroke { circular, outline, layer, points, closed, filled, width })
}

/// An arc's start, middle and end points. KiCad 6 and later write `(start) (mid) (end)`. KiCad 5
/// wrote `(start centre) (end first-point) (angle degrees)`: the arc runs from the point `end`
/// names, round the centre `start` names, through `angle` degrees, which are clockwise as the
/// board is drawn (so, in the file's Y-down numbers, the usual rotation by `angle`).
fn arc_through(expr: &Expr<'_>, warnings: &mut Vec<String>) -> Option<[[f64; 2]; 3]> {
    if let (Some(a), Some(m), Some(b)) = (point_of(expr, "start"), point_of(expr, "mid"), point_of(expr, "end")) {
        return Some([a, m, b]);
    }
    let (centre, first) = (point_of(expr, "start")?, point_of(expr, "end")?);
    let angle = field(expr, "angle").and_then(|e| numbers(e, 1).ok()).and_then(|n| n.first().copied())?;
    if !(angle.is_finite() && angle.abs() > 1e-9 && angle.abs() < 360.0) {
        warnings.push("skipped an arc whose angle is not between 0 and 360 degrees".into());
        return None;
    }
    let (centre_at, first_at) = (Vec2::new(centre[0], centre[1]), Vec2::new(first[0], first[1]));
    let turned = |degrees: f64| {
        let at = centre_at + Rigid2::turn(degrees.to_radians()).vector(first_at - centre_at);
        [at.x, at.y]
    };
    Some([first, turned(angle / 2.0), turned(angle)])
}

fn point_of(expr: &Expr<'_>, name: &str) -> Option<[f64; 2]> {
    let values = numbers(field(expr, name)?, 2).ok()?;
    Some([*values.first()?, *values.get(1)?])
}

fn poly_points(expr: &Expr<'_>) -> Option<Vec<[f64; 2]>> {
    let pts = field(expr, "pts")?;
    let mut out = Vec::new();
    for item in children(pts).iter().filter(|e| head(e) == Some("xy")) {
        let n = numbers(item, 2).ok()?;
        out.push([*n.first()?, *n.get(1)?]);
    }
    (!out.is_empty()).then_some(out)
}

/// The outline of a rectangle between two opposite corners whose own corners are round: KiCad 10
/// writes `(radius 5)`. `None` for square corners. As KiCad does, a radius over half the shorter
/// side is taken as that half, and a negative one as none.
fn rounded_rect_outline(a: [f64; 2], b: [f64; 2], radius: f64) -> Option<Loop2> {
    let mut frame = Aabb2::default();
    frame.add(Vec2::from(a));
    frame.add(Vec2::from(b));
    let size = frame.size();
    let radius = radius.min(size.x.min(size.y) * 0.5);
    if radius <= 0.0 {
        return None;
    }
    let mut centred = cad_geom::buffer::rounded_rectangle(size.x, size.y, radius).ok()?;
    // Half a side can come out a rounding error over the radius: that leaves a straight piece of no length.
    centred.segs.retain(|s| s.length() > 1e-9);
    Some(Rigid2::shifted(frame.center()).loop2(&centred))
}

/// A polygon's points as it is drawn and, when it has arcs, its exact closed outline. KiCad writes
/// an arc among the points, `(pts (xy 0 0) (arc (start ...) (mid ...) (end ...)) (xy 9 9))`, and
/// leaves its two ends out of the points beside it. `arc_points` is how many points the board's
/// arcs may still be drawn with ([`MAX_POLYGON_ARC_POINTS`]).
fn poly_outline(expr: &Expr<'_>, arc_points: &mut usize) -> Option<(Vec<[f64; 2]>, Option<Loop2>)> {
    let items = children(field(expr, "pts")?);
    if !items.iter().any(|e| head(e) == Some("arc")) {
        return Some((poly_points(expr)?, None));
    }
    let mut points: Vec<[f64; 2]> = Vec::new();
    let mut segs = Vec::new();
    // On to `p` in a straight line, unless the outline is there already.
    let line_to = |points: &mut Vec<[f64; 2]>, segs: &mut Vec<Seg2>, p: [f64; 2]| {
        match points.last() {
            Some(last) if *last == p => return,
            Some(last) => segs.push(Seg2::Line { a: Vec2::from(*last), b: Vec2::from(p) }),
            None => {}
        }
        points.push(p);
    };
    for item in items {
        match head(item) {
            Some("xy") => {
                let n = numbers(item, 2).ok()?;
                line_to(&mut points, &mut segs, [*n.first()?, *n.get(1)?]);
            }
            Some("arc") => {
                let (start, mid, end) = (point_of(item, "start")?, point_of(item, "mid")?, point_of(item, "end")?);
                line_to(&mut points, &mut segs, start);
                let arc = arc_segment(start, mid, end);
                if !matches!(arc, Seg2::Arc { .. }) {
                    line_to(&mut points, &mut segs, end);
                    continue;
                }
                segs.push(arc);
                // The ends as the file has them, not as the arc's angles give them back.
                if *arc_points > 0 {
                    let drawn = arc.polyline(PLATE_CHORD);
                    *arc_points = arc_points.saturating_sub(drawn.len());
                    points.extend(drawn.iter().take(drawn.len().saturating_sub(1)).skip(1).map(|p| [p.x, p.y]));
                } else {
                    points.push(mid);
                }
                points.push(end);
            }
            _ => {}
        }
    }
    let (first, last) = (*points.first()?, *points.last()?);
    if last != first {
        segs.push(Seg2::Line { a: Vec2::from(last), b: Vec2::from(first) });
    } else if points.len() > 1 {
        points.pop();
    }
    Some((points, Some(Loop2 { segs })))
}

fn distance2(a: [f64; 2], b: [f64; 2]) -> f64 {
    ((a[0] - b[0]).det_powi(2) + (a[1] - b[1]).det_powi(2)).sqrt()
}

fn circle_points(center: [f64; 2], radius: f64) -> Vec<[f64; 2]> {
    if !(radius.is_finite() && radius > 1e-6) {
        return Vec::new();
    }
    let n = ((std::f64::consts::TAU * radius / CURVE_TOLERANCE).ceil() as usize).clamp(8, MAX_CURVE_SEGMENTS);
    (0..n)
        .map(|i| {
            let a = std::f64::consts::TAU * i as f64 / n as f64;
            [center[0] + radius * a.det_cos(), center[1] + radius * a.det_sin()]
        })
        .collect()
}

/// A circular arc through `start`, `mid` and `end`.
fn arc_segment(start: [f64; 2], mid: [f64; 2], end: [f64; 2]) -> Seg2 {
    use solidcraft_kernel::planar;
    let line = || Seg2::Line { a: Vec2::new(start[0], start[1]), b: Vec2::new(end[0], end[1]) };
    // The kernel's circle through the three points: its centre, radius and the arc's unsigned sweep.
    let Some((center, radius, sweep)) = planar::three_point_circle(start, end, mid) else { return line() };
    if !(radius.is_finite() && radius > 1e-9 && sweep.is_finite()) {
        return line();
    }
    // The arc runs anticlockwise when the middle point comes before the end, going anticlockwise from the start.
    let from = solidcraft_feature_holes::ops::board_drill::direction_angle(center, start);
    let turn = |to: [f64; 2]| (solidcraft_feature_holes::ops::board_drill::direction_angle(center, to) - from).rem_euclid(std::f64::consts::TAU);
    let anticlockwise = turn(mid) <= turn(end);
    Seg2::Arc { center: Vec2::new(center[0], center[1]), radius, start: from, sweep: if anticlockwise { sweep.abs() } else { -sweep.abs() } }
}

fn arc_points(start: [f64; 2], mid: [f64; 2], end: [f64; 2]) -> Vec<[f64; 2]> {
    match arc_segment(start, mid, end) {
        Seg2::Arc { center, radius, start, sweep } => {
            let n = ((sweep.abs() * radius / CURVE_TOLERANCE).ceil() as usize).clamp(2, MAX_CURVE_SEGMENTS);
            (0..=n)
                .map(|i| {
                    let t = start + sweep * i as f64 / n as f64;
                    [center.x + radius * t.det_cos(), center.y + radius * t.det_sin()]
                })
                .collect()
        }
        _ => vec![start, end],
    }
}

fn bezier_points(p0: [f64; 2], p1: [f64; 2], p2: [f64; 2], p3: [f64; 2]) -> Vec<[f64; 2]> {
    let rough = distance2(p0, p1) + distance2(p1, p2) + distance2(p2, p3);
    let n = ((rough / CURVE_TOLERANCE).ceil() as usize).clamp(4, MAX_CURVE_SEGMENTS);
    (0..=n)
        .map(|i| {
            let t = i as f64 / n as f64;
            let u = 1.0 - t;
            [
                u * u * u * p0[0] + 3.0 * u * u * t * p1[0] + 3.0 * u * t * t * p2[0] + t * t * t * p3[0],
                u * u * u * p0[1] + 3.0 * u * u * t * p1[1] + 3.0 * u * t * t * p2[1] + t * t * t * p3[1],
            ]
        })
        .collect()
}

fn parse_track(expr: &Expr<'_>, warnings: &mut Vec<String>) -> Option<KicadStroke> {
    let layer = layer_of(expr)?;
    if !is_copper_layer(&layer) {
        return None;
    }
    let a = point_of(expr, "start")?;
    let b = point_of(expr, "end")?;
    let width = field(expr, "width").and_then(|e| numbers(e, 1).ok()).and_then(|n| n.first().copied()).unwrap_or(0.25);
    if !(width.is_finite() && width > 0.0) {
        warnings.push("skipped a track with an invalid width".into());
        return None;
    }
    Some(KicadStroke { circular: None, outline: None, layer, points: vec![a, b], closed: false, filled: true, width })
}

fn parse_track_arc(expr: &Expr<'_>, warnings: &mut Vec<String>) -> Option<KicadStroke> {
    let layer = layer_of(expr)?;
    if !is_copper_layer(&layer) {
        return None;
    }
    let a = point_of(expr, "start")?;
    let m = point_of(expr, "mid")?;
    let b = point_of(expr, "end")?;
    let width = field(expr, "width").and_then(|e| numbers(e, 1).ok()).and_then(|n| n.first().copied()).unwrap_or(0.25);
    if !(width.is_finite() && width > 0.0) {
        warnings.push("skipped a track arc with an invalid width".into());
        return None;
    }
    Some(KicadStroke { circular: None, outline: None, layer, points: arc_points(a, m, b), closed: false, filled: true, width })
}

/// Which sides of a via the solder mask covers: `(tenting (front yes) (back no))`, where `none`
/// (or a side left out) takes `default`, the board's setting. An older list of the tented sides,
/// `(tenting front back)`, is read too.
fn tenting(expr: &Expr<'_>, default: [bool; 2]) -> [bool; 2] {
    let Some(tenting) = field(expr, "tenting") else { return default };
    let listed: Vec<&str> = children(tenting).iter().skip(1).filter_map(atom).collect();
    let mut out = default;
    for (side, name) in out.iter_mut().zip(["front", "back"]) {
        match field(tenting, name).and_then(|e| children(e).get(1)).and_then(atom) {
            Some("yes") => *side = true,
            Some("no") => *side = false,
            Some(_) => {}
            None if !listed.is_empty() => *side = listed.contains(&name),
            None => {}
        }
    }
    out
}

fn parse_via(expr: &Expr<'_>, tented: [bool; 2], warnings: &mut Vec<String>) -> Option<KicadVia> {
    let at = point_of(expr, "at")?;
    let size = field(expr, "size").and_then(|e| numbers(e, 1).ok()).and_then(|n| n.first().copied()).unwrap_or(0.6);
    let drill = field(expr, "drill").and_then(|e| numbers(e, 1).ok()).and_then(|n| n.first().copied()).unwrap_or(0.3);
    if !(size.is_finite() && size > 0.0 && drill.is_finite() && drill > 0.0) {
        warnings.push("skipped a via with an invalid size".into());
        return None;
    }
    let layers = field(expr, "layers").map(|e| children(e).iter().skip(1).filter_map(atom).map(str::to_string).collect()).unwrap_or_default();
    Some(KicadVia { at, size, drill, layers, tented: tenting(expr, tented) })
}

/// The details a contour can lose before it is extruded (mm): KiCad's fills leave repeated
/// points, needles and straight runs whose faces are degenerate — the mesh path smooths them
/// away, but an extrusion turns each into a sliver standing out of the copper.
const CONTOUR_DETAIL: f64 = 0.02;

/// A filled contour without its degenerate details, or `None` when what is left is no polygon.
fn clean_contour(points: &[[f64; 2]]) -> Option<Vec<[f64; 2]>> {
    let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).det_hypot(a[1] - b[1]) <= CONTOUR_DETAIL;
    let mut pts: Vec<[f64; 2]> = Vec::with_capacity(points.len());
    for &p in points {
        if !(p[0].is_finite() && p[1].is_finite()) {
            return None;
        }
        if pts.last().is_none_or(|q: &[f64; 2]| !near(*q, p)) {
            pts.push(p);
        }
    }
    if pts.len() > 2 && pts.first().zip(pts.last()).is_some_and(|(first, last)| near(*first, *last)) {
        pts.pop();
    }
    // Needles: a tip whose two neighbours nearly meet adds nothing but a sliver.
    while pts.len() > 3 {
        let n = pts.len();
        let mut kept = Vec::with_capacity(n);
        for i in 0..n {
            let (prev, next) = (pts[(i + n - 1) % n], pts[(i + 1) % n]);
            if near(prev, next) {
                continue;
            }
            if let Some(point) = pts.get(i) {
                kept.push(*point);
            }
        }
        if kept.len() >= 3 {
            if kept.len() == pts.len() {
                break;
            }
            pts = kept;
        } else {
            break;
        }
    }
    // Straight runs: only their ends are corners.
    if pts.len() > 3 {
        let n = pts.len();
        let mut kept = Vec::with_capacity(n);
        for i in 0..n {
            let (prev, cur, next) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
            let (ax, ay) = (cur[0] - prev[0], cur[1] - prev[1]);
            let (bx, by) = (next[0] - cur[0], next[1] - cur[1]);
            let cross = ax * by - ay * bx;
            let dot = ax * bx + ay * by;
            let scale = (ax.det_hypot(ay) * bx.det_hypot(by)).max(1.0);
            if cross.abs() <= 1e-9 * scale && dot > 0.0 {
                continue;
            }
            kept.push(cur);
        }
        if kept.len() >= 3 {
            pts = kept;
        }
    }
    (pts.len() >= 3).then_some(pts)
}

/// Take a fill outline apart at its bridges. KiCad saves a filled polygon with holes as one
/// outline that runs in to each hole along a zero-width bridge, round the hole and back out along
/// the same line (and from one hole on to the next the same way). Kept, a bridge is an edge with
/// nothing beside it, drawn as a line across the pour. So the bridges go, and the pieces they held
/// together are loops of their own: the pour's outline and its holes, which nesting sorts out (see
/// [`regions_from_loops`]).
///
/// One walk round the outline, with the points it has not closed yet on a stack, the way brackets
/// are matched: a step back along the edge just walked is a bridge going back out and takes that
/// edge off; a step back onto a point still on the stack closes the loop since it. Each point goes
/// on and off the stack once, so a hatched fill with thousands of holes costs one pass.
fn split_bridges(points: &[[f64; 2]]) -> Vec<Vec<[f64; 2]>> {
    let key = |p: [f64; 2]| (p[0].to_bits(), p[1].to_bits());
    let mut loops = Vec::new();
    let mut path: Vec<[f64; 2]> = Vec::with_capacity(points.len());
    let mut on_path: HashMap<(u64, u64), usize> = HashMap::with_capacity(points.len());
    // Round once and back to the first point, so the outline's last edge closes it.
    for &point in points.iter().chain(points.first()) {
        if path.last() == Some(&point) {
            continue;
        }
        if path.len() >= 2 && path.get(path.len() - 2) == Some(&point) {
            if let Some(top) = path.pop() {
                on_path.remove(&key(top));
            }
            continue;
        }
        if let Some(&at) = on_path.get(&key(point)) {
            let span = path.split_off((at + 1).min(path.len()));
            for q in &span {
                on_path.remove(&key(*q));
            }
            if span.len() >= 2 {
                loops.push(std::iter::once(point).chain(span).collect());
            }
            continue;
        }
        on_path.insert(key(point), path.len());
        path.push(point);
    }
    loops
}

/// A copper zone's filled polygons, one zone per layer they lie on. KiCad 9 writes a zone that
/// spans layers as `(layers "F.Cu" "B.Cu")` with a `filled_polygon` per layer, so the fill's own
/// layer decides (the zone's `(layer …)` is the fallback).
fn parse_zone(expr: &Expr<'_>, warnings: &mut Vec<String>, arc_points: &mut usize) -> Vec<KicadZone> {
    let zone_layer = layer_of(expr).filter(|layer| is_copper_layer(layer));
    let mut contours: Vec<(String, Vec<Vec<[f64; 2]>>)> = Vec::new();
    let mut total = 0usize;
    for fill in children(expr).iter().filter(|e| head(e) == Some("filled_polygon")) {
        let layer = layer_of(fill).or_else(|| zone_layer.clone());
        let Some(layer) = layer.filter(|layer| is_copper_layer(layer)) else { continue };
        let Some((points, _)) = poly_outline(fill, arc_points) else { continue };
        total = total.saturating_add(points.len());
        if total > MAX_ZONE_POINTS {
            warnings.push("a copper zone was too large and was skipped".into());
            return Vec::new();
        }
        for points in split_bridges(&points).iter().filter_map(|piece| clean_contour(piece)) {
            match contours.iter_mut().find(|(l, _)| *l == layer) {
                Some((_, list)) => list.push(points),
                None => contours.push((layer.clone(), vec![points])),
            }
        }
    }
    contours.into_iter().map(|(layer, contours)| KicadZone { layer, contours }).collect()
}

/// How far apart two Edge.Cuts ends may be and still be one corner of the outline, in millimetres.
/// A board drawn in KiCad can leave a few nanometres between the end of one line and the start of
/// the next, and KiCad reads such an outline as closed: its own STEP export joins points up to
/// 0.01 mm apart (the default of `kicad-cli pcb export step --min-distance`).
const OUTLINE_JOIN_DISTANCE: f64 = 0.01;

/// The shortest piece of an outline the kernel extrudes, in millimetres. SMLib refuses a profile
/// with a shorter edge ("the operation failed: SMLib extrude: SMLib's result is not a closed
/// solid"): on current main it refuses 0.00001 mm and builds 0.00002 mm. A board KiCad itself
/// opens can still hold one, because KiCad stores nanometres: its drawing tools leave sliver
/// lines a nanometre long, and two arcs can end a nanometre apart. A micrometre is far above the
/// kernel's limit and far below any feature a real board has.
const OUTLINE_MIN_EDGE: f64 = 0.001;

/// The weld's whole work budget, in segments looked at and shifted. Finding the next short
/// piece walks the outline once, and each removal or put-back shifts the pieces behind it; a
/// real board spends a handful of each, and a crafted pile must not cost its square. When the
/// budget runs out the short pieces stay, and the kernel refuses the profile as before.
const MAX_OUTLINE_WELD_WORK: usize = 50_000_000;

/// How many segment ends the outline join may look at in all. A real board has a few ends near each
/// corner, so it stays far below this; a file that piles its ends into one place would otherwise
/// cost the square of its segment count.
const MAX_OUTLINE_JOIN_WORK: usize = 50_000_000;

/// The cell of the outline-joining grid a point is in.
fn outline_cell(point: [f64; 2]) -> (i64, i64) {
    ((point[0] / OUTLINE_JOIN_DISTANCE).floor() as i64, (point[1] / OUTLINE_JOIN_DISTANCE).floor() as i64)
}

/// Take a joined segment's ends out of the grid: it holds only the segments not joined yet.
/// Returns how many entries it looked through, which counts toward the join's work limit.
fn forget_outline_segment(cells: &mut std::collections::HashMap<(i64, i64), Vec<usize>>, segment: ([f64; 2], [f64; 2]), index: usize) -> usize {
    let mut looked = 0usize;
    for end in [segment.0, segment.1] {
        if let Some(cell) = cells.get_mut(&outline_cell(end)) {
            looked = looked.saturating_add(cell.len());
            cell.retain(|other| *other != index);
        }
    }
    looked
}

/// What the outline join gives when it passes its work limit: no outline at all (not the
/// contours closed before it), and the warning that says why.
fn outline_join_given_up(warnings: &mut Vec<String>) -> Vec<Loop2> {
    warnings.push("the Edge.Cuts outline has too many ends in one place to join".into());
    Vec::new()
}

fn join_outline_segments(curves: Vec<Seg2>, warnings: &mut Vec<String>) -> Vec<Loop2> {
    let segments: Vec<_> = curves
        .iter()
        .map(|s| {
            let a = s.start();
            let b = s.end();
            ([a.x, a.y], [b.x, b.y])
        })
        .collect();
    // Every segment end, in the cells of a grid as wide as the joining distance: the ends within
    // that distance of a point are in its cell or one of the eight around it.
    let mut cells = std::collections::HashMap::<(i64, i64), Vec<usize>>::new();
    for (index, (a, b)) in segments.iter().enumerate() {
        cells.entry(outline_cell(*a)).or_default().push(index);
        cells.entry(outline_cell(*b)).or_default().push(index);
    }
    let mut contours = Vec::new();
    let mut used = vec![false; segments.len()];
    let mut work = 0usize;
    for index in 0..segments.len() {
        if used[index] {
            continue;
        }
        if work > MAX_OUTLINE_JOIN_WORK {
            return outline_join_given_up(warnings);
        }
        used[index] = true;
        work = work.saturating_add(forget_outline_segment(&mut cells, segments[index], index));
        let (start, end) = segments[index];
        let mut contour = vec![start, end];
        let mut profile = vec![curves[index]];
        let mut closed = near2(start, end);
        while !closed {
            let last = contour.last().copied().unwrap_or(start);
            // The unused segment whose end is nearest: an exact continuation before one across a
            // gap, and the earliest in the file when two are equally near. `true` means its
            // second point is the far end.
            let mut best: Option<(f64, usize, bool)> = None;
            let (cx, cy) = outline_cell(last);
            for cell in (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (cx.saturating_add(dx), cy.saturating_add(dy)))) {
                let candidates = cells.get(&cell).map(Vec::as_slice).unwrap_or_default();
                work = work.saturating_add(candidates.len());
                for &candidate in candidates {
                    let Some((a, b)) = segments.get(candidate) else { continue };
                    for (gap, forward) in [(distance2(*a, last), true), (distance2(*b, last), false)] {
                        let nearer = best.is_none_or(|(least, index, _)| gap < least || (gap == least && candidate < index));
                        if gap <= OUTLINE_JOIN_DISTANCE && nearer {
                            best = Some((gap, candidate, forward));
                        }
                    }
                }
            }
            // The contour is closed when it is back at its start and no segment goes on from
            // nearer than that: a piece shorter than the joining distance beside the start is
            // still walked, not cut off. A contour has at least three corners.
            let home = distance2(last, start);
            if (contour.len() >= 4 || profile.iter().any(|s| matches!(s, Seg2::Arc { .. })))
                && home <= OUTLINE_JOIN_DISTANCE
                && best.is_none_or(|(gap, _, _)| home <= gap)
            {
                closed = true;
                break;
            }
            let Some((_, next_index, forward)) = best else { break };
            if work > MAX_OUTLINE_JOIN_WORK {
                return outline_join_given_up(warnings);
            }
            let (Some(taken), Some(segment)) = (used.get_mut(next_index), segments.get(next_index).copied()) else { break };
            *taken = true;
            work = work.saturating_add(forget_outline_segment(&mut cells, segment, next_index));
            contour.push(if forward { segment.1 } else { segment.0 });
            profile.push(if forward { curves[next_index] } else { curves[next_index].reversed() });
            if contour.len() > MAX_OUTLINE_POINTS {
                contour.clear();
                break;
            }
        }
        if closed {
            // Two semicircles describe one complete circular boundary, without a wall seam.
            if let [Seg2::Arc { center: c, radius: r, start, sweep: a }, Seg2::Arc { center: d, radius: t, sweep: b, .. }] = profile.as_slice()
                && (*c - *d).len() < 1e-9
                && (r - t).abs() < 1e-9
                && ((a + b).abs() - std::f64::consts::TAU).abs() < 1e-9
            {
                // Exactly one turn, stored as a canonical signed TAU; pairs that overshoot or fall short keep their
                // two arcs, and the gap bridging below closes them.
                profile = vec![Seg2::Arc { center: *c, radius: *r, start: *start, sweep: std::f64::consts::TAU.copysign(a + b) }];
            }
            // Preserve the established joining tolerance by moving line ends to their
            // neighbor's exact endpoint. Circular geometry itself is never distorted.
            for i in 0..profile.len() {
                let previous = if i == 0 { profile.len() - 1 } else { i - 1 };
                let next = (i + 1) % profile.len();
                if let Seg2::Line { a, .. } = profile[i] {
                    let a = if matches!(profile[previous], Seg2::Arc { .. }) { profile[previous].end() } else { a };
                    profile[i] = Seg2::Line { a, b: profile[next].start() };
                }
            }
            // Arc endpoints stay on their original circles. Bridge even sub-tolerance
            // arc-to-arc gaps explicitly, including the final joint.
            let mut joined = Vec::with_capacity(profile.len() * 2);
            for (i, segment) in profile.iter().enumerate() {
                joined.push(*segment);
                let end = segment.end();
                let start = profile[(i + 1) % profile.len()].start();
                // A full circle is intrinsically closed; its trigonometric seam
                // differs only by roundoff and must remain a single cylinder.
                let circle = matches!(profile.as_slice(), [Seg2::Arc { sweep, .. }] if (sweep.abs() - std::f64::consts::TAU).abs() < 1e-9);
                // Pieces that meet up to rounding (arc ends come from trigonometry) need no bridge.
                if end.dist(start) > 1e-9 && !circle {
                    joined.push(Seg2::Line { a: end, b: start });
                }
            }
            // A piece this short the kernel refuses to extrude (an outline sliver walked in with
            // the board, or a bridge over a nanometre gap) is welded away here, so the board keeps
            // its solid. What cannot be welded keeps its short piece, and the board arrives as
            // the mesh it used to.
            let Some(joined) = weld_micro_edges(joined) else {
                warnings.push("skipped a degenerate Edge.Cuts contour".into());
                continue;
            };
            let supported = profile.len() >= 3
                || (profile.len() == 2 && profile.iter().any(|s| matches!(s, Seg2::Arc { .. })))
                || matches!(profile.as_slice(), [Seg2::Arc { sweep, .. }] if (sweep.abs() - std::f64::consts::TAU).abs() < 1e-9);
            let outline = Loop2 { segs: joined };
            // A millionth of the joining-distance square rejects zero-area debris
            // without discarding ordinary small features.
            let area = outline.signed_area().abs();
            if supported && area.is_finite() && area > OUTLINE_JOIN_DISTANCE.det_powi(2) * 1e-6 {
                contours.push(outline);
            } else {
                warnings.push("skipped a degenerate Edge.Cuts contour".into());
            }
        } else if !contour.is_empty() {
            warnings.push("skipped an open Edge.Cuts contour".into());
        }
    }
    contours
}

/// Take every piece too short for the kernel out of a closed outline ([`OUTLINE_MIN_EDGE`] says
/// how short is too short): the piece is removed and its neighbours welded shut. A neighbouring
/// line takes up the move, as the joining above already moves line ends to their neighbours; two
/// arcs meet where their circles intersect, so both stay exactly on their own circle. Circles
/// that share no point keep their short piece: the kernel then refuses the profile, and the
/// board arrives as the mesh it used to. A piece that cannot be welded now is reconsidered once
/// a weld has changed its neighbours; the whole weld gives up at [`MAX_OUTLINE_WELD_WORK`],
/// leaving the short pieces in place. `None` when what is left cannot close a loop.
fn weld_micro_edges(mut segs: Vec<Seg2>) -> Option<Vec<Seg2>> {
    // Each piece's identity, kept beside it, so that a piece stays excluded across the shifts
    // of the removals around it (and never excludes a piece that moved into its place).
    let mut ids: Vec<_> = (0..segs.len()).collect();
    let mut unweldable = HashSet::new();
    let mut work = 0usize;
    loop {
        work = work.saturating_add(segs.len());
        if work > MAX_OUTLINE_WELD_WORK {
            break;
        }
        let Some(micro) = (0..segs.len()).find(|&i| !unweldable.contains(&ids[i]) && segs[i].length() <= OUTLINE_MIN_EDGE) else {
            break;
        };
        work = work.saturating_add(segs.len());
        let piece = segs.remove(micro);
        let id = ids.remove(micro);
        if segs.is_empty() {
            // The sliver was the whole outline.
            return None;
        }
        let following = if micro < segs.len() { micro } else { 0 };
        let previous = if micro == 0 { segs.len() - 1 } else { micro - 1 };
        if previous == following {
            // One piece closed by the sliver: an arc that is the whole outline but for it takes
            // the full turn; a line, or an arc as short as the sliver, closes nothing.
            let whole = segs[0].length() > OUTLINE_MIN_EDGE;
            return match (&mut segs[0], whole) {
                (Seg2::Arc { sweep, .. }, true) => {
                    *sweep = std::f64::consts::TAU.copysign(*sweep);
                    Some(segs)
                }
                _ => None,
            };
        }
        let start = piece.start();
        let end = piece.end();
        if let Seg2::Line { a, .. } = segs[previous] {
            segs[previous] = Seg2::Line { a, b: end };
        } else if let Seg2::Line { b, .. } = segs[following] {
            segs[following] = Seg2::Line { a: start, b };
        } else if let (Seg2::Arc { center: c1, radius: r1, start: s1, sweep: w1 }, Seg2::Arc { center: c2, radius: r2, start: s2, sweep: w2 }) =
            (segs[previous], segs[following])
        {
            let Some(meet) = arc_weld_point((c1, r1), (c2, r2), start, end) else {
                // Two concentric circles of different radii, for instance, share no point; two
                // circles that cross only far from the gap are not welded at their far crossing.
                work = work.saturating_add(segs.len());
                segs.insert(micro, piece);
                ids.insert(micro, id);
                unweldable.insert(id);
                continue;
            };
            // Each arc keeps its circle and its far end; the end that met the sliver moves to
            // the meeting point, a fraction of the sliver's length around its own circle.
            let towards = det::atan2(meet.y - c1.y, meet.x - c1.x);
            let turn = shortest_angle(towards - (s1 + w1));
            segs[previous] = Seg2::Arc { center: c1, radius: r1, start: s1, sweep: w1 + turn };
            let towards = det::atan2(meet.y - c2.y, meet.x - c2.x);
            let turn = shortest_angle(towards - s2);
            segs[following] = Seg2::Arc { center: c2, radius: r2, start: s2 + turn, sweep: w2 - turn };
        } else {
            work = work.saturating_add(segs.len());
            segs.insert(micro, piece);
            ids.insert(micro, id);
            unweldable.insert(id);
            continue;
        }
        // The weld changed the neighbours of the pieces around it: what was unweldable before
        // may weld now, so every exclusion is reconsidered.
        unweldable.clear();
    }
    Some(segs)
}

/// The signed distance of `turn` to the nearest whole turn, in (-π, π].
fn shortest_angle(turn: f64) -> f64 {
    let mut d = turn.rem_euclid(std::f64::consts::TAU);
    if d > std::f64::consts::PI {
        d -= std::f64::consts::TAU;
    }
    d
}

/// Where the circles of two arcs meet, the crossing nearest `near`: the point at which the
/// neighbours of a piece too short for the kernel are welded. Only a crossing local to both
/// ends of the short piece is accepted: two arcs a hair apart can sit on circles that also
/// cross far away, and welding there would drag the outline across the board. Circles that
/// share no point (two concentric circles of different radii, or two circles apart altogether),
/// or whose crossings are all remote, have none.
fn arc_weld_point((c1, r1): (Vec2, f64), (c2, r2): (Vec2, f64), near: Vec2, far: Vec2) -> Option<Vec2> {
    let apart = (c2 - c1).len();
    if apart < 1e-9 {
        // One circle: every point of it is shared. Two radii of one centre share none.
        return if (r1 - r2).abs() < 1e-9 { Some(near) } else { None };
    }
    if apart > r1 + r2 + 1e-9 || apart < (r1 - r2).abs() - 1e-9 {
        return None;
    }
    // The two crossings; tangent circles meet in one point, twice.
    let along = (r1 * r1 - r2 * r2 + apart * apart) / (2.0 * apart);
    let out = (r1 * r1 - along * along).max(0.0).sqrt();
    let unit = (c2 - c1) / apart;
    let base = c1 + unit * along;
    let across = Vec2::new(-unit.y, unit.x);
    [base + across * out, base - across * out]
        .into_iter()
        .filter(|meet| meet.dist(near) <= OUTLINE_MIN_EDGE && meet.dist(far) <= OUTLINE_MIN_EDGE)
        .min_by(|a, b| a.dist(near).total_cmp(&b.dist(near)))
}

fn near2(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() <= 1e-6 && (a[1] - b[1]).abs() <= 1e-6
}

/// Make a mesh body for the board: its largest (or several) closed outlines, with board cutouts
/// and drilled holes removed. `thickness` is in millimetres.
pub fn kicad_board_mesh(board: &KicadBoard, thickness: f64) -> Result<crate::MeshObject> {
    kicad_board_mesh_noted(board, thickness, &mut Vec::new()).map(|(mesh, _)| mesh)
}

/// [`kicad_board_mesh`], also saying in `notes` which drills could not be cut as a notch (kept as
/// holes); returned with whether the drilled holes were lost altogether, which `notes` says too.
fn kicad_board_mesh_noted(board: &KicadBoard, thickness: f64, notes: &mut Vec<String>) -> Result<(crate::MeshObject, bool)> {
    if !thickness.is_finite() || thickness <= 0.0 || thickness > 1000.0 {
        return Err(IoError::Invalid("KiCad board thickness must be finite and between 0 and 1000 mm".into()));
    }
    let loops = outline_loops(board)?;
    let mut cut_notes = Vec::new();
    let mut holes_lost = false;
    let regions = regions_from_loops_noted(loops.clone(), Some(&board.drills), &mut cut_notes);
    let parts = match extrude_regions(&regions, 0.0, thickness) {
        Ok(parts) => {
            notes.append(&mut cut_notes);
            parts
        }
        Err(_) => {
            // A drill that touches a cutout can defeat the profile: keep the board and lose the holes.
            holes_lost = !board.drills.is_empty();
            if holes_lost {
                notes.push("the board's drilled holes could not be cut: the board is built without them".into());
            }
            extrude_regions(&regions_from_loops(loops, None), 0.0, thickness)?
        }
    };
    // One body: the board's areas, at the height it stands at.
    let mut mesh = solidcraft_geom::Mesh::default();
    for part in &parts {
        mesh.append(part, 0);
    }
    let mesh = crate::MeshObject {
        name: board.name.clone(),
        positions: mesh.positions,
        triangles: mesh.triangles,
        color: Some(board.color),
        ..Default::default()
    };
    Ok((mesh, holes_lost))
}

/// The board substrate as exact solids, its outline with cutouts and drilled holes extruded to
/// `thickness`, with whether the drilled holes were lost and the notes on the half-holes. With
/// `plating`, the wall of every plated hole takes the colour of the pads' plating, as a face colour:
/// the board's own faces, so it costs no geometry.
fn board_bodies(board: &KicadBoard, thickness: f64, plating: bool) -> Result<(Vec<solidcraft_kernel::Body>, bool, Vec<String>)> {
    let loops = outline_loops(board)?;
    let mut notes = Vec::new();
    // SMLib's check of each extrusion runs here: a board with drills it refuses is built without them.
    let checked = |regions: &[Region2]| {
        solidcraft_kernel::validating(solidcraft_kernel::Validation::EachStep, || extrude_regions_bodies(regions, 0.0, thickness)).0
    };
    let regions = regions_from_loops_noted(loops.clone(), Some(&board.drills), &mut notes);
    let mut holes_lost = false;
    let bodies = checked(&regions).or_else(|_| {
        holes_lost = !board.drills.is_empty();
        checked(&regions_from_loops(loops, None))
    })?;
    if bodies.is_empty() {
        return Err(IoError::Invalid("the board has no closed outline to build".into()));
    }
    let plated: Vec<&KicadDrill> = board.drills.iter().filter(|drill| drill.plated).collect();
    if !plating || plated.is_empty() {
        return Ok((bodies, holes_lost, notes));
    }
    let bodies = bodies
        .into_iter()
        .map(|body| {
            let faces: Vec<solidcraft_kernel::FacePaint> = body
                .face_sources()
                .unwrap_or_default()
                .iter()
                .enumerate()
                .filter(|(_, source)| match source {
                    Some(solidcraft_kernel::FaceSource::ExtrudeSide { segment, .. }) => plated.iter().any(|drill| on_drill_wall(drill, segment)),
                    _ => false,
                })
                .map(|(face, _)| solidcraft_kernel::FacePaint { face, color: finish_color(board.copper_finish.as_deref()), opacity: 1.0, name: None })
                .collect();
            if faces.is_empty() { body } else { body.with_paint(Some(solidcraft_kernel::Paint { opacity: 1.0, faces, name: None, layer: None })) }
        })
        .collect();
    Ok((bodies, holes_lost, notes))
}

/// Does the side `segment` lie on a drill's wall? A drill is a stadium, a round one with no straight
/// part. Its ends and its middle must all be on the wall: a side that only passes near a drill is
/// not. A half-hole is cut as chords of [`CURVE_TOLERANCE`] (see [`notch_loop`]) and a slot's ends
/// are drawn as chords (see [`slot_loop`]), whose middles fall a little inside the wall; the
/// kernel's test allows for that.
fn on_drill_wall(drill: &KicadDrill, segment: &Seg2) -> bool {
    let points = [segment.start(), segment.mid(), segment.end()].map(|p| [p.x, p.y]);
    solidcraft_feature_holes::ops::board_drill::side_on_hole_wall(drill.center, drill.size, drill.angle, &points, CURVE_TOLERANCE)
}

/// The board substrate as exact solids, exported as a STEP file: the engine adds it as an Import
/// feature, so its faces and edges can be picked and used like any other body.
fn board_solid(board: &KicadBoard, thickness: f64, plating: bool) -> Result<(String, bool, Vec<String>)> {
    let (bodies, holes_lost, notes) = board_bodies(board, thickness, plating)?;
    let exports: Vec<solidcraft_kernel::ExportBody<'_>> = bodies
        .iter()
        .enumerate()
        .map(|(n, body)| solidcraft_kernel::ExportBody {
            name: if n == 0 { board.name.clone() } else { format!("{} {}", board.name, n + 1) },
            body,
            color: Some(board.color),
        })
        .collect();
    let header = solidcraft_kernel::StepHeader { file_name: "board.step".into(), organization: "SolidCraft".into(), ..Default::default() };
    let step = solidcraft_kernel::step_export_bodies(&exports, &header)
        .map_err(|e| IoError::Invalid(format!("the board could not be written as a solid: {e}")))?;
    if step.len() > crate::MAX_STEP_BYTES {
        return Err(IoError::Invalid(format!(
            "the board's solid exceeds the STEP size limit ({} MB); open it with the mesh representation",
            crate::MAX_STEP_BYTES >> 20
        )));
    }
    Ok((step, holes_lost, notes))
}

/// The import's steps on one scale of a thousand units: starting, the board parsed, its
/// substrate, where the copper begins, the silkscreen, the end. The copper reports the middle.
const IMPORT_STEP_UNITS: [usize; 6] = [0, 100, 250, 400, 900, 1000];

/// Tell the watcher how far the import is; the window shows it as part of its one bar.
fn report_import(step: usize) {
    if let Some(watch) = solidcraft_kernel::watch::current() {
        let units = IMPORT_STEP_UNITS.get(step).copied().unwrap_or(1000);
        watch.progress("reading", units, 1000);
    }
}

/// Read a board and its referenced STEP/VRML models into one mesh feature and placement plan.
pub fn read_kicad(bytes: &[u8], file: &str, options: &KicadOptions, load: KicadLoader<'_>) -> Result<KicadImport> {
    report_import(0);
    let mut board = parse_kicad_board_with(bytes, file, options.clone())?;
    keep_holes(&mut board, options.holes);
    report_import(1);
    let corner = board_corner(&board);
    let thickness = options.thickness.unwrap_or(board.thickness);
    let mut warnings = board.warnings.clone();
    let mut meshes = Vec::new();
    let mut plan = crate::MeshPlan::default();
    let mut board_step = None;
    // Was the board built without its drilled holes? No barrel lines a hole that is not there.
    let holes_lost;
    let mut component_steps = BTreeMap::new();
    let mut solid_files = HashMap::new();
    let mut fallback_warned = HashSet::new();
    if options.representation == KicadRepresentation::Brep {
        match board_solid(&board, thickness, options.copper != KicadCopper::None) {
            Ok((step, lost, notes)) => {
                warnings.extend(notes);
                holes_lost = lost;
                if holes_lost {
                    warnings.push("the board's drilled holes could not be cut: the board is built without them".into());
                }
                board_step = Some(step);
            }
            Err(error) => {
                // A profile the kernel cannot build (or a drill touching a cutout) must not lose
                // the board: it comes in as the mesh it used to be.
                warnings.push(format!("the board is a mesh: {error}"));
                let (board_mesh, lost) = kicad_board_mesh_noted(&board, thickness, &mut warnings)?;
                holes_lost = lost;
                meshes.push(mesh_data(board_mesh.name, board_mesh.positions, board_mesh.triangles, board_mesh.color));
                plan.bodies.push(None);
            }
        }
    } else {
        let (board_mesh, lost) = kicad_board_mesh_noted(&board, thickness, &mut warnings)?;
        holes_lost = lost;
        meshes.push(mesh_data(board_mesh.name, board_mesh.positions, board_mesh.triangles, board_mesh.color));
        plan.bodies.push(None);
    }
    report_import(2);
    let mut slots = std::collections::HashMap::<(String, [u64; 10]), usize>::new();
    // The file a reference lands on, once a missing `….wrl` has been answered by the `….step`
    // beside it: a footprint that names both forms of one model has one model, built once.
    let mut files = std::collections::HashMap::<(std::path::PathBuf, [u64; 10]), usize>::new();
    let mut totals = (0usize, 0usize);
    let mut embedded_cache = EmbeddedCache::new(&board);
    if options.components {
        for footprint in &board.footprints {
            let back = footprint.layer.starts_with("B.");
            // A model is placed once per footprint, however many of its references name it.
            let mut placed_here = std::collections::HashSet::new();
            for model in &footprint.models {
                let ext = Path::new(&model.path).extension().and_then(|e| e.to_str()).unwrap_or("");
                if !ext.eq_ignore_ascii_case("step")
                    && !ext.eq_ignore_ascii_case("stp")
                    && !ext.eq_ignore_ascii_case("stpz")
                    && !ext.eq_ignore_ascii_case("wrl")
                {
                    warnings.push(format!("{}: unsupported 3D model format", model_label(&model.path)));
                    continue;
                }
                if model.scale.iter().any(|v| !v.is_finite() || *v <= 0.0) {
                    warnings.push(format!("{}: mirrored 3D model scale is unsupported", model_label(&model.path)));
                    continue;
                }
                let key = (model.path.clone(), model_transform_key(model, back));
                if let Some(slot) = slots.get(&key).copied() {
                    let local =
                        component_steps.contains_key(&slot).then(|| model_local_matrix(&KicadModel { scale: [1.0; 3], ..model.clone() }, back));
                    place_model(&mut plan, &mut placed_here, slot, footprint, back, thickness, local);
                    continue;
                }
                let loaded = match model.path.strip_prefix(EMBED_SCHEME) {
                    Some(name) => embedded_model(&board, name, &mut embedded_cache),
                    None => load(&model.path),
                };
                let file = match loaded {
                    Ok(file) => file,
                    Err(reason) => {
                        warnings.push(load_failure(&model.path, &reason, Path::new(file).parent()));
                        continue;
                    }
                };
                let KicadModelFile { path: model_path, bytes: model_bytes } = file;
                // The format follows the file that was read, not the reference: a board can name a
                // `….wrl` that the library installed here only has as a `….step` — and such a
                // footprint usually names the `….step` as well, which is still one model.
                let file_key = (file_id(&model_path), key.1);
                if let Some(slot) = files.get(&file_key).copied() {
                    slots.insert(key, slot);
                    let local =
                        component_steps.contains_key(&slot).then(|| model_local_matrix(&KicadModel { scale: [1.0; 3], ..model.clone() }, back));
                    place_model(&mut plan, &mut placed_here, slot, footprint, back, thickness, local);
                    continue;
                }
                let solid_key = (file_id(&model_path), model.scale.map(f64::to_bits));
                if let Some(&slot) = solid_files.get(&solid_key) {
                    slots.insert(key, slot);
                    let local = Some(model_local_matrix(&KicadModel { scale: [1.0; 3], ..model.clone() }, back));
                    place_model(&mut plan, &mut placed_here, slot, footprint, back, thickness, local);
                    continue;
                }
                let mut exact_step = None;
                let format = Path::new(&model_path).extension().and_then(|e| e.to_str()).unwrap_or("");
                let (imported_meshes, reason, notes) = if format.eq_ignore_ascii_case("wrl") {
                    if model_bytes.len() > crate::MAX_VRML_BYTES {
                        (Vec::new(), Some("the model file is too large".to_string()), Vec::new())
                    } else {
                        match crate::vrml_in::read_vrml(&model_bytes, &model_path) {
                            Ok(m) => {
                                let mut notes: Vec<String> = m.warnings.iter().map(|w| format!("{}: {w}", model_label(&model_path))).collect();
                                // KiCad's VRML unit is 0.1 inch; the model's own vertices are scaled to
                                // millimetres here, before the footprint's offset, rotation and scale.
                                let positions: Vec<Vec3> = m
                                    .positions
                                    .iter()
                                    .map(|p| Vec3::new(p.x * KICAD_VRML_UNIT_MM, p.y * KICAD_VRML_UNIT_MM, p.z * KICAD_VRML_UNIT_MM))
                                    .collect();
                                match solidcraft_kernel::mesh_body(&positions, &m.triangles) {
                                    Ok(_) => (vec![mesh_data(component_name(&model.path), positions, m.triangles, m.color)], None, notes),
                                    Err(e) => (Vec::new(), Some(short_reason(&e.to_string())), std::mem::take(&mut notes)),
                                }
                            }
                            Err(e) => (Vec::new(), Some(short_reason(&e.to_string())), Vec::new()),
                        }
                    }
                } else if model_bytes.len() > crate::MAX_STEP_BYTES {
                    (Vec::new(), Some("the model file is too large".to_string()), Vec::new())
                } else {
                    // KiCad 10's library ships `….stpZ`: one STEP file inside a zip archive.
                    let model_bytes = match unpacked_model(&model_bytes) {
                        Ok(bytes) => bytes,
                        Err(reason) => {
                            warnings.push(format!("{}: not imported ({reason})", model_label(&model_path)));
                            continue;
                        }
                    };
                    let text = String::from_utf8_lossy(&model_bytes);
                    match step_model_meshes(&text, model_label(&model_path), &mut totals) {
                        Ok((meshes, notes)) => {
                            if options.component_bodies == KicadComponentBodies::Solid && !meshes.is_empty() {
                                match component_solid_step(&text, model.scale) {
                                    Ok(step) => exact_step = Some(step),
                                    Err(reason) => {
                                        if fallback_warned.insert(file_id(&model_path)) {
                                            warnings.push(format!("{}: using mesh ({reason})", model_label(&model_path)));
                                        }
                                    }
                                }
                            }
                            (meshes, None, notes)
                        }
                        Err(reason) => (Vec::new(), Some(reason), Vec::new()),
                    }
                };
                warnings.extend(notes);
                if let Some(reason) = reason {
                    warnings.push(format!("{}: not imported ({reason})", model_label(&model_path)));
                    continue;
                }
                if imported_meshes.is_empty() {
                    warnings.push(format!("{}: no solid bodies found", model_label(&model_path)));
                    continue;
                }
                let slot = plan.slots.len();
                plan.slots.push(component_name(&model.path));
                if let Some(step) = exact_step {
                    component_steps.insert(slot, step);
                    solid_files.insert(solid_key, slot);
                    slots.insert(key, slot);
                    files.insert(file_key, slot);
                    let local = Some(model_local_matrix(&KicadModel { scale: [1.0; 3], ..model.clone() }, back));
                    place_model(&mut plan, &mut placed_here, slot, footprint, back, thickness, local);
                    continue;
                }
                let transform = model_local_matrix(model, back);
                let mut failed = None;
                let mut placed = Vec::with_capacity(imported_meshes.len());
                for mesh in imported_meshes {
                    let positions: Vec<Vec3> = mesh
                        .positions
                        .as_chunks::<3>()
                        .0
                        .iter()
                        .map(|p| solidcraft_doc::apply_point(&transform, Vec3::new(p[0], p[1], p[2])))
                        .collect();
                    let triangles: Vec<[u32; 3]> = mesh.triangles.as_chunks::<3>().0.to_vec();
                    if let Err(error) = solidcraft_kernel::mesh_body(&positions, &triangles) {
                        failed = Some(error.to_string());
                        break;
                    }
                    placed.push(mesh_data(mesh.name, positions, triangles, mesh.color));
                }
                if let Some(reason) = failed {
                    warnings.push(format!("{model_path}: {reason}"));
                    continue;
                }
                for mesh in placed {
                    meshes.push(mesh);
                    plan.bodies.push(Some(slot));
                }
                slots.insert(key, slot);
                files.insert(file_key, slot);
                place_model(&mut plan, &mut placed_here, slot, footprint, back, thickness, None);
            }
        }
    }
    report_import(3);
    if options.copper != KicadCopper::None {
        for (plate, name, color) in copper_meshes(&board, thickness, options.copper, !holes_lost, MAX_COPPER_ITEMS, &mut warnings) {
            for (index, (positions, triangles)) in plate.into_meshes().into_iter().enumerate() {
                // A layer whose copper touches itself only at points is several pieces; the first
                // keeps the layer's name.
                let name = if index == 0 { name.clone() } else { format!("{name} ({})", index + 1) };
                meshes.push(mesh_data(name, positions, triangles, Some(color)));
                plan.bodies.push(None);
            }
        }
    }
    if options.solder_mask == KicadSolderMask::Mesh {
        for (plate, layer) in solder_mask_meshes(&board, thickness, &mut warnings) {
            let mut merged = Plate::default();
            for piece in plate.pieces {
                match extrude_regions(&piece.regions, piece.z0, piece.z1) {
                    Ok(parts) => {
                        for solidcraft_geom::Mesh { positions, triangles, .. } in parts {
                            merged.add_mesh(positions, triangles);
                        }
                    }
                    Err(error) => warnings.push(format!("solder mask {layer} could not be meshed: {error}")),
                }
            }
            if !merged.is_empty() {
                let Plate { positions, triangles, .. } = merged;
                meshes.push(mesh_data(format!("Solder mask {layer}"), positions, triangles, Some(board.color)));
                plan.bodies.push(None);
            }
        }
    }
    report_import(4);
    if options.silkscreen {
        for (plate, layer) in silkscreen_meshes(&board, thickness, options.solder_mask == KicadSolderMask::Mesh, &mut warnings) {
            for (index, (positions, triangles)) in plate.into_meshes().into_iter().enumerate() {
                let name = if index == 0 { format!("Silkscreen {layer}") } else { format!("Silkscreen {layer} ({})", index + 1) };
                meshes.push(mesh_data(name, positions, triangles, Some([0.92, 0.92, 0.90])));
                plan.bodies.push(None);
            }
        }
    }
    report_import(5);
    let warnings = collapse_repeats(warnings);
    let body_names: Vec<String> = meshes.iter().map(|mesh| mesh.name.clone()).collect();
    let file_name = Path::new(file).file_name().map(|name| name.to_string_lossy().to_string()).unwrap_or_else(|| file.to_string());
    let feature = crate::MeshFeature {
        name: board.name.clone(),
        kind: solidcraft_doc::FeatureKind::MeshImport { file: file_name, meshes },
        body_names,
        warnings,
    };
    Ok(KicadImport { feature, plan, component_steps, board_step, corner })
}

/// The lower-left corner of the board's outline: the smallest X and Y over the closed Edge.Cuts
/// contours the substrate is built from (cutouts included — they lie inside the outline). `None`
/// when the contours cannot be measured, which no board that is built has.
fn board_corner(board: &KicadBoard) -> Option<[f64; 2]> {
    let loops = outline_loops(board).ok()?;
    let mut corner = [f64::INFINITY, f64::INFINITY];
    for point in loops.iter().flat_map(|outline| outline.polyline(CURVE_TOLERANCE)) {
        corner[0] = corner[0].min(point.x);
        corner[1] = corner[1].min(point.y);
    }
    corner.iter().all(|value| value.is_finite()).then_some(corner)
}

/// Millimetres in one unit of a KiCad VRML model (0.1 inch).
const KICAD_VRML_UNIT_MM: f64 = 2.54;

/// The component a model becomes: named after the model's file (`R_0603_1608Metric`), since every
/// footprint that places the model shares it. Each placement carries its footprint's reference.
fn component_name(path: &str) -> String {
    let stem = Path::new(path).file_stem().and_then(|stem| stem.to_str()).map(str::trim).unwrap_or("");
    if stem.is_empty() { path.to_string() } else { stem.to_string() }
}

/// The STEP text of a board's STEP model, packed (`….stpZ`) or not, as File > Open reads one.
/// A model has always been the first file of its archive, whatever that is called and whatever is
/// beside it. A board that names such an archive keeps its model: where Open refuses the archive
/// (it holds several STEP files, or a name no folder could take), the first file is still read, and
/// so is an archive with other bytes in front of it, which its first bytes do not give away.
/// Nothing is written to the disk under that name.
fn unpacked_model(bytes: &[u8]) -> std::result::Result<Cow<'_, [u8]>, String> {
    use crate::step_package::{is_packed, starts_step, unpack};
    let limit = crate::MAX_STEP_BYTES as u64;
    let first = || first_file(bytes, limit).map(Cow::Owned);
    match unpack(bytes, limit) {
        Ok(text) if is_packed(bytes) || starts_step(bytes) => Ok(text),
        Ok(text) => Ok(first().unwrap_or(text)),
        Err(refused) => first().ok_or_else(|| refused_model(&refused).to_string()),
    }
}

/// Why a packed model was refused, in a few words for the status line. The error itself names the
/// entry and says what to do, which is too long for it, and [`short_reason`] would cut it at a dot
/// in a file's name.
fn refused_model(error: &crate::step_package::Error) -> &'static str {
    use crate::{safe_zip::Error as Zip, step_package::Error};
    match error {
        Error::Zip(Zip::NotAZip(_)) => "the ZIP archive is damaged",
        Error::Zip(Zip::UnsafeEntry { .. }) => "the archive has an entry with an unsafe path or type",
        Error::Zip(Zip::Encrypted { .. }) => "the archive is encrypted",
        Error::Zip(Zip::TooManyEntries(_)) => "the archive has too many entries",
        Error::Zip(Zip::EntryTooLarge { .. } | Zip::TooLarge { .. }) | Error::TooLarge { .. } => "the model file is too large",
        Error::GZip(_) => "the GZip data is damaged or cut short",
        Error::Empty => "the archive is empty",
        Error::NoStepFile(_) => "the archive holds no STEP file",
        Error::SeveralStepFiles { .. } => "the archive holds several STEP files",
        Error::Nested => "the packed file holds another packed file",
    }
}

/// The first file of a zip archive, when it unpacks to at most `limit` bytes.
fn first_file(bytes: &[u8], limit: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    let mut out = Vec::new();
    archive.by_index(0).ok()?.take(limit.saturating_add(1)).read_to_end(&mut out).ok()?;
    (!out.is_empty() && out.len() as u64 <= limit).then_some(out)
}

/// Collect the `embedded_files` blocks of a board: the board's own and each footprint's.
fn collect_embedded_files(root: &Expr<'_>, out: &mut Vec<KicadEmbeddedFile>, warnings: &mut Vec<String>) {
    let mut blocks: Vec<&Expr<'_>> = Vec::new();
    for item in children(root) {
        match head(item) {
            Some("embedded_files") => blocks.push(item),
            Some("footprint" | "module") => blocks.extend(children(item).iter().filter(|e| head(e) == Some("embedded_files"))),
            _ => {}
        }
    }
    for block in blocks {
        for file in children(block).iter().filter(|e| head(e) == Some("file")) {
            if out.len() >= MAX_EMBEDDED_ENTRIES {
                warnings.push("additional embedded files were skipped".into());
                return;
            }
            let text = |name: &str| field(file, name).and_then(|e| children(e).get(1)).and_then(atom).map(str::to_string);
            let Some(name) = text("name").filter(|n| !n.is_empty()) else { continue };
            let data = text("data").map(|d| d.chars().filter(|c| !c.is_whitespace()).collect::<String>());
            out.push(KicadEmbeddedFile { name, kind: text("type").unwrap_or_default(), data, checksum: text("checksum") });
        }
    }
}

/// Embedded files already unpacked (or already found unusable), by name, and the bytes unpacked
/// so far: one file used by many footprints is unpacked once, and the total is bounded.
struct EmbeddedCache {
    files: HashMap<String, std::result::Result<Vec<u8>, String>>,
    total: usize,
    /// The board's embedded entries by name (positions in `KicadBoard::embedded_files`, every
    /// entry of a name), so a lookup is one hash probe, not a scan of all entries.
    by_name: HashMap<String, Vec<usize>>,
}

impl EmbeddedCache {
    fn new(board: &KicadBoard) -> Self {
        let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, file) in board.embedded_files.iter().enumerate() {
            by_name.entry(file.name.clone()).or_default().push(index);
        }
        Self { files: HashMap::new(), total: 0, by_name }
    }
}

/// The model file a `kicad-embed://<name>` path stands for. `Err` says in a few words why the
/// board's own copy cannot be used: missing, not a model, not stored with data, disagreeing
/// checksums, or damaged data.
/// Each reason is under 60 characters: `load_failure` cuts a reason there, so it reads whole.
fn embedded_model(board: &KicadBoard, name: &str, cache: &mut EmbeddedCache) -> std::result::Result<KicadModelFile, String> {
    let path = format!("{EMBED_SCHEME}{name}");
    if let Some(done) = cache.files.get(name) {
        return done.clone().map(|bytes| KicadModelFile { path, bytes });
    }
    let result = unpack_embedded(board, name, cache);
    cache.files.insert(name.to_string(), result.clone());
    result.map(|bytes| KicadModelFile { path, bytes })
}

fn unpack_embedded(board: &KicadBoard, name: &str, cache: &mut EmbeddedCache) -> std::result::Result<Vec<u8>, String> {
    let entries: Vec<&KicadEmbeddedFile> =
        cache.by_name.get(name).into_iter().flatten().filter_map(|index| board.embedded_files.get(*index)).collect();
    if entries.is_empty() {
        return Err("the embedded file is not in the board file".into());
    }
    if entries.iter().any(|f| !f.kind.is_empty() && f.kind != "model") {
        return Err("the embedded file is not a 3D model".into());
    }
    let Some(data) = entries.iter().find_map(|f| f.data.as_deref()) else {
        return Err("the board holds no data for the embedded file".into());
    };
    // KiCad's checksum algorithm is not part of its published file format, so it cannot be
    // recomputed here; the checksums the board records for one file (each footprint's and the
    // data's own) must at least agree.
    let mut sums = entries.iter().filter_map(|f| f.checksum.as_deref());
    if let Some(first) = sums.next()
        && sums.any(|other| !other.eq_ignore_ascii_case(first))
    {
        return Err("the embedded file's checksums disagree".into());
    }
    let packed = decode_base64(data).ok_or_else(|| "the embedded file is corrupt (its data is not base64)".to_string())?;
    let room = MAX_EMBEDDED_FILE_BYTES.min(MAX_EMBEDDED_TOTAL_BYTES.saturating_sub(cache.total));
    let bytes = unpack_zstd(&packed, room)?;
    cache.total = cache.total.saturating_add(bytes.len());
    Ok(bytes)
}

/// Unpack one zstd frame into at most `limit` bytes.
fn unpack_zstd(packed: &[u8], limit: usize) -> std::result::Result<Vec<u8>, String> {
    use std::io::Read;
    let decoder = ruzstd::decoding::StreamingDecoder::new(packed).map_err(|_| "the embedded file is corrupt (not compressed data)".to_string())?;
    let mut out = Vec::new();
    decoder.take(limit as u64 + 1).read_to_end(&mut out).map_err(|_| "the embedded file is corrupt (damaged data)".to_string())?;
    if out.len() > limit {
        return Err(format!("the embedded file is too large (limit {} MB unpacked)", MAX_EMBEDDED_FILE_BYTES >> 20));
    }
    if out.is_empty() {
        return Err("the embedded file is empty".into());
    }
    Ok(out)
}

/// Standard base64 (RFC 4648) with or without padding; `None` for any other character or a
/// length no base64 text has.
fn decode_base64(text: &str) -> Option<Vec<u8>> {
    let body = text.trim_end_matches('=');
    if text.len() - body.len() > 2 || body.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(body.len() / 4 * 3 + 2);
    let (mut acc, mut bits) = (0u32, 0u32);
    for byte in body.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        acc = (acc << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// How many characters of a searched folder a warning shows: more than an ordinary path has, as
/// every missing model has such a warning.
const MAX_SHOWN_FOLDER: usize = 300;

/// The warning for a model that could not be read. The loader's reason starts with the path it
/// tried (`<path>: no such file or directory (os error 2)`): a missing file says which folder was
/// searched, in words rather than the operating system's, so the reader knows where to look.
fn load_failure(reference: &str, reason: &str, board_folder: Option<&Path>) -> String {
    let label = model_label(reference);
    // One variable that is not set leaves out every model that names it: one line for all of them.
    if reason.starts_with("unresolved environment variable") {
        return format!("{reason}: the models that name it are left out (set it in the environment or in KiCad's Configure Paths)");
    }
    if let Some((head, tail)) = reason.split_once(": ")
        && (head.contains('\\') || head.contains('/'))
        && is_missing_file(tail)
    {
        let searched = Path::new(head).parent();
        // A folder under the board's own is named from the board, so a long personal path is not repeated.
        let folder = match (searched, board_folder.filter(|dir| !dir.as_os_str().is_empty())) {
            (Some(dir), Some(board)) => match dir.strip_prefix(board) {
                Ok(rest) if rest.as_os_str().is_empty() => "the board's folder".to_string(),
                Ok(rest) => format!("the board's folder, {}", rest.to_string_lossy()),
                Err(_) => dir.to_string_lossy().into_owned(),
            },
            (Some(dir), None) => dir.to_string_lossy().into_owned(),
            (None, _) => String::new(),
        };
        if !folder.is_empty() {
            // A very long folder is told by its end, which tells folders apart.
            let folder = match folder.char_indices().rev().nth(MAX_SHOWN_FOLDER - 1) {
                Some((start, _)) if start > 0 => format!("…{}", &folder[start..]),
                _ => folder,
            };
            return format!("{label}: not found in {folder}");
        }
    }
    format!("{label}: {}", short_reason(reason))
}

/// Whether an operating system's or the browser's error says the file is not there, whatever the
/// platform's words: Linux and macOS say "no such file or directory", Windows "cannot find the file
/// specified" (or "cannot find the path"), the browser "no such file in this browser", and all of
/// them carry the code `os error 2` or `3` where the system gives one.
fn is_missing_file(tail: &str) -> bool {
    let tail = tail.to_ascii_lowercase();
    tail.starts_with("no such file")
        || tail.contains("cannot find the file")
        || tail.contains("cannot find the path")
        || tail.contains("(os error 2)")
        || tail.contains("(os error 3)")
}

/// Identical warnings said once, with how many there were: a board with fifty footprints of one
/// missing model gives one line, not fifty. The first occurrence keeps its place.
fn collapse_repeats(warnings: Vec<String>) -> Vec<String> {
    let mut order: Vec<String> = Vec::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    for warning in warnings {
        let count = counts.entry(warning.clone()).or_insert(0);
        if *count == 0 {
            order.push(warning);
        }
        *count += 1;
    }
    order
        .into_iter()
        .map(|warning| match counts.get(&warning).copied().unwrap_or(1) {
            1 => warning,
            n => format!("{warning} (x{n})"),
        })
        .collect()
}

/// A model's name as a warning shows it: its file name, not the whole resolved path.
fn model_label(path: &str) -> &str {
    Path::new(path).file_name().and_then(|name| name.to_str()).unwrap_or(path)
}

/// Why a model or one of its solids did not come in, in a few words: the status line shows one
/// line, and "this wire is not simple" tells a user more than "failed to import".
fn short_reason(reason: &str) -> String {
    let mut text = reason.trim();
    // The kernel wraps its cause in layers of context.
    for prefix in ["kernel internal error: ", "the operation failed: ", "STEP body preparation: ", "step brep: ", "KiCad model: ", "STEP import: "] {
        while let Some(rest) = text.strip_prefix(prefix) {
            text = rest.trim();
        }
    }
    // A resolved path in front of the reason (the file is already named in the message).
    if let Some((head, tail)) = text.split_once(": ")
        && (head.contains('\\') || head.contains('/'))
    {
        text = tail.trim();
    }
    let clause = text.split(['.', ';', '\n']).next().unwrap_or(text).trim();
    let mut out = String::with_capacity(clause.len());
    for (index, ch) in clause.chars().enumerate() {
        if index == 60 {
            out.push('…');
            break;
        }
        out.push(if index == 0 { ch.to_ascii_lowercase() } else { ch });
    }
    if out.is_empty() { "unsupported".to_string() } else { out }
}

/// The model as exact solids, whole bodies with their face paint; only scale is baked into the
/// definition. `Err` says why the model has to stay a mesh: one body that is not an exact closed
/// solid is enough, so that no body is lost.
fn component_solid_step(text: &str, scale: [f64; 3]) -> std::result::Result<String, String> {
    let [x, y, z] = scale;
    if x != y || x != z {
        return Err("non-uniform scale cannot be applied exactly".into());
    }
    let imported = solidcraft_kernel::step_import_shared(text).map_err(|e| short_reason(&e.to_string()))?;
    let exact: Vec<_> = imported.bodies.iter().filter(|b| b.closed && !b.body.is_mesh()).collect();
    let missing = imported.bodies.len().saturating_sub(exact.len());
    if exact.is_empty() {
        return Err("no exact solids".into());
    }
    if missing > 0 {
        return Err(format!("{missing} of {} bodies are not exact closed solids", imported.bodies.len()));
    }
    if x == 1.0 {
        return Ok(text.to_string());
    }
    let matrix = solidcraft_kernel::affine::scaling([0.0; 3], x).map_err(|e| e.to_string())?;
    let bodies = exact
        .iter()
        .map(|b| solidcraft_kernel::transform_matrix(&b.body, matrix).map_err(|e| short_reason(&e.to_string())))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let exports: Vec<_> = exact
        .iter()
        .zip(&bodies)
        .map(|(source, body)| solidcraft_kernel::ExportBody { name: source.name.clone(), body, color: source.color })
        .collect();
    let step = solidcraft_kernel::step_export_bodies(&exports, &Default::default()).map_err(|e| short_reason(&e.to_string()))?;
    if step.len() > crate::MAX_STEP_BYTES {
        return Err("scaled STEP exceeds the size limit".into());
    }
    Ok(step)
}

/// A STEP model as meshes: the solids that built, and a warning saying how many solids stayed
/// out and why (the others still come in — one unusable face costs that solid, not the model).
/// `Err` says why the model gave nothing at all, in a few words.
fn step_model_meshes(
    text: &str,
    label: &str,
    totals: &mut (usize, usize),
) -> std::result::Result<(Vec<solidcraft_doc::MeshData>, Vec<String>), String> {
    let imported = solidcraft_kernel::step_import_shared(text).map_err(|error| short_reason(&error.to_string()))?;
    let mut missing: Vec<String> = imported
        .report
        .issues
        .iter()
        .filter(|issue| matches!(issue.kind, solidcraft_kernel::IssueKind::NotImported | solidcraft_kernel::IssueKind::Refused))
        .map(|issue| short_reason(&issue.detail))
        .collect();
    let total = imported.bodies.len().saturating_add(missing.len());
    let mut meshes = Vec::new();
    for body in &imported.bodies {
        let parts = match model_body_meshes(&body.name, &body.body, body.color) {
            Ok(parts) => parts,
            Err(error) => {
                missing.push(short_reason(&error.to_string()));
                continue;
            }
        };
        for mesh in parts {
            totals.0 = totals.0.saturating_add(mesh.positions.len());
            totals.1 = totals.1.saturating_add(mesh.triangles.len());
            if totals.0 > MAX_MODEL_VERTICES || totals.1 > MAX_MODEL_TRIANGLES {
                return Err("the models are too large to import".into());
            }
            meshes.push(mesh);
        }
    }
    let mut warnings = Vec::new();
    if !missing.is_empty() {
        let why = missing.first().map(String::as_str).unwrap_or("unsupported");
        warnings.push(model_loss_warning(label, missing.len(), total, why));
    }
    Ok((meshes, warnings))
}

/// The one line a model that only partly came in is reported with: how much of it is missing and
/// the first reason, in a few words (`label` is the model's file name).
fn model_loss_warning(label: &str, missing: usize, total: usize, why: &str) -> String {
    if missing >= total { format!("{label}: not imported ({why})") } else { format!("{label}: {missing} of {total} solids not imported ({why})") }
}

/// A model file's identity for the `files` cache. One file can arrive spelled two ways — the
/// reference's own separators against the ones a fallback candidate is joined with — so a file is
/// named by its path components.
fn file_id(path: &str) -> std::path::PathBuf {
    Path::new(path).components().collect()
}

/// Place a built model in a footprint, once per footprint: a footprint that names one model more
/// than once (both formats of the same file, say) shows it once. The placement is named after the
/// footprint's reference (none when it has none).
fn place_model(
    plan: &mut crate::MeshPlan,
    placed_here: &mut std::collections::HashSet<(usize, Vec<u64>)>,
    slot: usize,
    footprint: &KicadFootprint,
    back: bool,
    thickness: f64,
    local: Option<Mat>,
) {
    // Mesh slots already distinguish local transforms. Exact slots share the definition,
    // so two different uses in one footprint must distinguish their local placements here.
    let local_key = local.as_ref().map(|m| m.iter().flatten().map(|v| v.to_bits()).collect()).unwrap_or_default();
    if placed_here.insert((slot, local_key)) {
        let reference = footprint.reference.trim();
        let name = (!reference.is_empty()).then(|| reference.to_string());
        let frame = footprint_place(footprint, back, thickness);
        let transform = local.map_or(frame, |local| solidcraft_doc::mat_mul(&frame, &local));
        plan.places.push(crate::PlanPlace { slot, parent: None, transform, name });
    }
}

/// Where a footprint's models sit in the world: the board position (KiCad's Y down to SolidCraft's
/// Y up), the footprint's rotation, and the board face the model stands on — the top, or the bottom
/// for a back-side footprint, whose model is then turned over by [`model_local_matrix`].
fn footprint_place(footprint: &KicadFootprint, back: bool, thickness: f64) -> Mat {
    let z = if back { 0.0 } else { thickness };
    solidcraft_doc::rigid(Vec3::new(footprint.at[0], -footprint.at[1], z), Vec3::ZERO, Vec3::Z, footprint.at[2].to_radians())
}

/// A model's transform in the footprint's 3D frame: a half turn about X on the back, the
/// translation, the Euler rotation (X, then Y, then Z) and the scale. KiCad measures the rotation
/// in the board's Y-down frame, so each angle turns the other way in SolidCraft's Y-up frame. The
/// offset is the model's own, so the back's half turn carries it too: a back-side model's offset
/// points the other way in Y and Z (a positive Z offset moves it away from the board, which is
/// down).
fn model_local_matrix(model: &KicadModel, back: bool) -> Mat {
    let mut m = solidcraft_doc::rigid(Vec3::new(model.at[0], model.at[1], model.at[2]), Vec3::ZERO, Vec3::Z, 0.0);
    if back {
        m = solidcraft_doc::mat_mul(&solidcraft_doc::rigid(Vec3::ZERO, Vec3::ZERO, Vec3::X, std::f64::consts::PI), &m);
    }
    let rx = solidcraft_doc::rigid(Vec3::ZERO, Vec3::ZERO, Vec3::X, -model.rotate[0].to_radians());
    let ry = solidcraft_doc::rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Y, -model.rotate[1].to_radians());
    let rz = solidcraft_doc::rigid(Vec3::ZERO, Vec3::ZERO, Vec3::Z, -model.rotate[2].to_radians());
    m = solidcraft_doc::mat_mul(&m, &solidcraft_doc::mat_mul(&rz, &solidcraft_doc::mat_mul(&ry, &rx)));
    let mut scale = solidcraft_doc::IDENTITY;
    scale[0][0] = model.scale[0];
    scale[1][1] = model.scale[1];
    scale[2][2] = model.scale[2];
    solidcraft_doc::mat_mul(&m, &scale)
}

fn mesh_data(name: String, positions: Vec<Vec3>, triangles: Vec<[u32; 3]>, color: Option<[f32; 3]>) -> solidcraft_doc::MeshData {
    solidcraft_doc::MeshData {
        name,
        positions: positions.into_iter().flat_map(|p| [p.x, p.y, p.z]).collect(),
        triangles: triangles.into_iter().flatten().collect(),
        corner_normals: Default::default(),
        fan_diagonals: Default::default(),
        color,
    }
}

/// A STEP model body as meshes, one per colour it carries: a package's plastic, pins and pads
/// have colours of their own (`body.color` is the body-wide style, often absent), and a mesh body
/// shows only one colour. A body without per-face colours stays a single mesh.
fn model_body_meshes(name: &str, body: &solidcraft_kernel::Body, color: Option<[f32; 3]>) -> Result<Vec<solidcraft_doc::MeshData>> {
    let mesh = body.mesh(&solidcraft_kernel::MeshTolerance::chord(0.1)).map_err(|e| IoError::Invalid(format!("KiCad model: {e}")))?;
    let painted: HashMap<usize, [f32; 3]> = body.paint().map(|p| p.faces.iter().map(|f| (f.face, f.color)).collect()).unwrap_or_default();
    let same = |a: Option<[f32; 3]>, b: Option<[f32; 3]>| match (a, b) {
        (Some(a), Some(b)) => a.iter().zip(b.iter()).all(|(x, y)| x.to_bits() == y.to_bits()),
        (None, None) => true,
        _ => false,
    };
    // The colours in the order they first appear, each with its triangles.
    let mut colors: Vec<(Option<[f32; 3]>, Vec<usize>)> = Vec::new();
    for i in 0..mesh.triangles.len() {
        let color = mesh.tri_face.get(i).copied().and_then(|face| painted.get(&(face as usize)).copied()).or(color);
        match colors.iter_mut().find(|(c, _)| same(*c, color)) {
            Some((_, tris)) => tris.push(i),
            None => colors.push((color, vec![i])),
        }
    }
    let mut out = Vec::with_capacity(colors.len());
    for (n, (color, tris)) in colors.iter().enumerate() {
        let mut remap: HashMap<u32, u32> = HashMap::new();
        let mut positions: Vec<Vec3> = Vec::new();
        let mut triangles: Vec<u32> = Vec::with_capacity(tris.len() * 3);
        for &t in tris {
            let Some(triangle) = mesh.triangles.get(t) else { continue };
            let mut indices = [0u32; 3];
            let mut complete = true;
            for (slot, &v) in indices.iter_mut().zip(triangle.iter()) {
                if let Some(index) = remap.get(&v).copied() {
                    *slot = index;
                    continue;
                }
                let Some(point) = mesh.positions.get(v as usize) else {
                    complete = false;
                    break;
                };
                let index = u32::try_from(positions.len()).map_err(|_| IoError::Invalid("KiCad model mesh too large".into()))?;
                positions.push(*point);
                remap.insert(v, index);
                *slot = index;
            }
            if complete {
                triangles.extend_from_slice(&indices);
            }
        }
        if triangles.is_empty() {
            continue;
        }
        let name = if colors.len() == 1 { name.to_string() } else { format!("{name} {}", n + 1) };
        out.push(solidcraft_doc::MeshData {
            name,
            positions: positions.into_iter().flat_map(|p| [p.x, p.y, p.z]).collect(),
            triangles: triangles.into(),
            corner_normals: Default::default(),
            fan_diagonals: Default::default(),
            color: *color,
        });
    }
    Ok(out)
}

fn model_transform_key(model: &KicadModel, back: bool) -> [u64; 10] {
    [
        model.at[0].to_bits(),
        model.at[1].to_bits(),
        model.at[2].to_bits(),
        model.scale[0].to_bits(),
        model.scale[1].to_bits(),
        model.scale[2].to_bits(),
        model.rotate[0].to_bits(),
        model.rotate[1].to_bits(),
        model.rotate[2].to_bits(),
        u64::from(back),
    ]
}

/// The closed contours of the board's Edge.Cuts, in the world frame.
fn outline_loops(board: &KicadBoard) -> Result<Vec<Loop2>> {
    let mut loops = board.outline_profiles.clone();
    for outline in board.outlines.iter().filter(|_| board.outline_profiles.is_empty()) {
        if let Some(l) = clean_loop(outline) {
            loops.push(l);
        }
    }
    if loops.is_empty() {
        return Err(IoError::Invalid("KiCad board has no closed Edge.Cuts outline".into()));
    }
    Ok(loops)
}

fn clean_loop(points: &[[f64; 2]]) -> Option<Loop2> {
    let mut pts = Vec::with_capacity(points.len());
    for p in points {
        if !(p[0].is_finite() && p[1].is_finite()) || p[0].abs() > MAX_NUMBER || p[1].abs() > MAX_NUMBER {
            return None;
        }
        if pts.last().is_none_or(|q: &Vec2| (q.x - p[0]).det_hypot(q.y - p[1]) > 1e-9) {
            pts.push(Vec2::new(p[0], p[1]));
        }
    }
    if pts.len() > 3 && (pts[0] - *pts.last()?).len() < 1e-9 {
        pts.pop();
    }
    (pts.len() >= 3).then(|| Loop2::polygon(&pts))
}

/// Classify closed contours by containment (even depth is solid, odd is a cutout) and cut the
/// given drills from the region that holds them.
fn regions_from_loops(loops: Vec<Loop2>, drills: Option<&[KicadDrill]>) -> Vec<Region2> {
    regions_from_loops_noted(loops, drills, &mut Vec::new())
}

/// [`regions_from_loops`], also noting in `notes` each drill at the board's edge that could not be
/// cut as a notch (it is then kept as a hole).
fn regions_from_loops_noted(loops: Vec<Loop2>, drills: Option<&[KicadDrill]>, notes: &mut Vec<String>) -> Vec<Region2> {
    let areas: Vec<f64> = loops.iter().map(|l| l.signed_area().abs()).collect();
    let polylines: Vec<_> = loops.iter().map(|l| l.polyline(1e-3)).collect();
    let samples: Vec<Vec2> = loops.iter().zip(&polylines).map(|(l, poly)| loop_sample_cached(l, poly)).collect();
    // Each loop's box: a sample outside it can't be inside the loop, so most pairs skip the polygon test.
    let boxes: Vec<(Vec2, Vec2)> = polylines
        .iter()
        .map(|poly| {
            poly.iter().fold((Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY)), |(lo, hi), p| {
                (Vec2::new(lo.x.min(p.x), lo.y.min(p.y)), Vec2::new(hi.x.max(p.x), hi.y.max(p.y)))
            })
        })
        .collect();
    let in_box = |j: usize, p: Vec2| boxes.get(j).is_some_and(|(lo, hi)| p.x >= lo.x && p.x <= hi.x && p.y >= lo.y && p.y <= hi.y);
    let mut parents: Vec<Option<usize>> = vec![None; loops.len()];
    for i in 0..loops.len() {
        let mut best: Option<usize> = None;
        for j in 0..loops.len() {
            if i == j || areas[j] <= areas[i] + 1e-9 {
                continue;
            }
            if in_box(j, samples[i]) && polylines[j].contains(samples[i]) && best.is_none_or(|b| areas[j] < areas[b]) {
                best = Some(j);
            }
        }
        parents[i] = best;
    }
    let depth = |mut i: usize| {
        let mut d = 0;
        while let Some(p) = parents[i] {
            d += 1;
            i = p;
        }
        d
    };
    let mut regions: Vec<(Vec2, Region2)> = Vec::new();
    let mut region_of: HashMap<usize, usize> = HashMap::new();
    for i in 0..loops.len() {
        if depth(i) % 2 != 0 {
            continue;
        }
        let holes: Vec<Loop2> = (0..loops.len()).filter(|j| parents[*j] == Some(i)).filter_map(|j| loops.get(j).cloned()).collect();
        let region = Region2 { outer: loops[i].ccw(), holes: holes.into_iter().map(|h| h.ccw().reversed()).collect() };
        region_of.insert(i, regions.len());
        regions.push((samples[i], region));
    }
    if let Some(drills) = drills {
        // Per region: the box its outline's predicates can answer inside, and its area once known.
        let mut frames: Vec<Option<(Vec2, Vec2)>> = regions.iter().map(|(_, r)| loop_frame(&r.outer)).collect();
        let mut areas: Vec<Option<f64>> = vec![None; regions.len()];
        // Per region: the boxes of its cutouts, which come first in its holes; the drills follow.
        let mut cutouts: Vec<Vec<Option<Box2>>> = regions.iter().map(|(_, r)| r.holes.iter().map(loop_frame).collect()).collect();
        // Per region: is it an island in a cutout, or a piece cut off one?
        let mut inner: Vec<bool> = vec![false; regions.len()];
        for (i, at) in &region_of {
            if let Some(inner) = inner.get_mut(*at) {
                *inner = depth(*i) > 0;
            }
        }
        // The drills at the edge of a cutout or an island first: a later one that runs into the
        // opening they leave then opens into it too, in whatever order the file has them.
        let at_opening = |drill: &KicadDrill| {
            let (center, reach) = (Vec2::new(drill.center[0], drill.center[1]), drill_reach(drill));
            let at = (Vec2::new(center.x - reach, center.y - reach), Vec2::new(center.x + reach, center.y + reach));
            let near = |edge: &Loop2, frame: Option<Box2>| {
                frame.is_none_or(|frame| boxes_meet(at, frame)) && distance_to_loop(edge, center).is_some_and(|d| d < reach)
            };
            regions.iter().zip(&frames).zip(cutouts.iter().zip(&inner)).any(|(((_, region), frame), (boxes, inner))| {
                (*inner && near(&region.outer, *frame)) || region.holes.iter().zip(boxes).any(|(cutout, frame)| near(cutout, *frame))
            })
        };
        let (first, rest): (Vec<&KicadDrill>, Vec<&KicadDrill>) = drills.iter().partition(|drill| at_opening(drill));
        // The outlines before any drill cut them: a drill centred in a half-hole cut before it is
        // on the board all the same.
        let drawn: Vec<(Loop2, Option<Box2>)> = regions.iter().zip(&frames).map(|((_, region), frame)| (region.outer.clone(), *frame)).collect();
        // On the outline counts as on the board, as in `region_takes_drill`.
        let on_drawn = |of: usize, center: Vec2| {
            drawn.get(of).is_some_and(|(outline, frame)| {
                let near = frame.is_none_or(|(lo, hi)| center.x >= lo.x && center.x <= hi.x && center.y >= lo.y && center.y <= hi.y);
                near && (outline.contains(center) || distance_to_loop(outline, center).is_some_and(|d| d < 1e-6))
            })
        };
        // Per region: the drawn one it is, or that it is a piece of.
        let mut origin: Vec<usize> = (0..regions.len()).collect();
        // Per drawn region: how many pieces it is in.
        let mut parts: Vec<usize> = vec![1; regions.len()];
        // The regions a drill took away whole.
        let mut gone: HashSet<usize> = HashSet::new();
        let mut done: HashSet<[i64; 5]> = HashSet::new();
        for drill in first.into_iter().chain(rest) {
            // A second drill just like one already cut has nothing left to cut.
            if drill_key(drill).is_some_and(|key| !done.insert(key)) {
                continue;
            }
            let center = Vec2::new(drill.center[0], drill.center[1]);
            let reach = drill_reach(drill);
            let at = (Vec2::new(center.x - reach, center.y - reach), Vec2::new(center.x + reach, center.y + reach));
            // The region the drill's centre stands on, before one it reaches from a cutout (the
            // cutout's edge, or an island's); the smallest of them.
            let mut best: Option<(usize, (bool, f64))> = None;
            for (i, (_, region)) in regions.iter().enumerate() {
                if gone.contains(&i) {
                    continue;
                }
                // A piece can be reached from the opening that cut it off, as an island can.
                let split = |of: usize| parts.get(of).is_some_and(|parts| *parts > 1);
                let island = inner.get(i).is_some_and(|inner| *inner)
                    || (origin.len() > drawn.len() && origin.get(i).is_some_and(|of| split(*of) && on_drawn(*of, center)));
                // A centre outside the box is neither inside nor within 1e-6 of the outline.
                let outside = frames[i].is_some_and(|(lo, hi)| {
                    center.x.is_finite() && center.y.is_finite() && (center.x < lo.x || center.x > hi.x || center.y < lo.y || center.y > hi.y)
                });
                if outside && !(island && frames[i].is_none_or(|frame| boxes_meet(at, frame))) {
                    continue;
                }
                #[cfg(test)]
                REGION_TESTS.with(|c| c.set(c.get() + 1));
                let in_cutout = !region_takes_drill(region, cutouts.get(i).map_or(0, Vec::len), center);
                if !in_cutout
                    || reaches_from_cutout(region, cutouts.get(i).map_or(0, Vec::len), center, reach)
                    || (island && distance_to_loop(&region.outer, center).is_some_and(|d| d < reach))
                {
                    let area = *areas[i].get_or_insert_with(|| region.outer.signed_area().abs());
                    if best.is_none_or(|(_, (other_in_cutout, other_area))| (in_cutout, area) < (other_in_cutout, other_area)) {
                        best = Some((i, (in_cutout, area)));
                    }
                }
            }
            let in_half_hole = || {
                let on = |i: usize| {
                    let (_, region) = regions.get(i).filter(|_| !gone.contains(&i) && on_drawn(i, center))?;
                    let in_cutout = region.holes.iter().take(cutouts.get(i).map_or(0, Vec::len)).any(|cutout| cutout.contains(center));
                    (!in_cutout && distance_to_loop(&region.outer, center).is_some_and(|d| d < reach)).then_some((i, (false, 0.0)))
                };
                (0..drawn.len()).find_map(on)
            };
            // Centred in a half-hole, it is cut from the edge or not at all: a hole there would cross
            // the edge.
            let off_edge = best.is_none();
            let Some((i, (in_cutout, _))) = best.or_else(in_half_hole) else { continue };
            let size = [drill.size[0].abs(), drill.size[1].abs()];
            let r = (size[0].min(size[1]) * 0.5).max(1e-4);
            let hole =
                if (size[0] - size[1]).abs() <= 1e-6 { Loop2::circle_from(center, r, 0.0) } else { slot_loop(center, size[0], size[1], drill.angle) };
            // The other regions it reaches over a cutout: it cuts their edges too. A drill wholly on
            // its own region cuts no other, and boards side by side keep to their own drills.
            let others = (0..regions.len())
                .filter(|j| *j != i && !gone.contains(j) && frames.get(*j).copied().flatten().is_some_and(|frame| boxes_meet(at, frame)));
            let mut targets: Vec<usize> = std::iter::once(i).chain(others).collect();
            let leaves = |region: &Region2| {
                let cutouts = region.holes.iter().take(cutouts.get(i).map_or(0, Vec::len));
                std::iter::once(&region.outer).chain(cutouts).any(|edge| distance_to_loop(edge, center).is_some_and(|d| d < reach))
            };
            if targets.len() > 1 && !regions.get(i).is_some_and(|(_, region)| leaves(region)) {
                targets.truncate(1);
            }
            for target in targets {
                let other = target != i;
                let is_inner = |at: usize| inner.get(at).is_some_and(|inner| *inner);
                // The pieces of one board share the opening that cut them apart.
                let of = origin.get(target).copied();
                let split = of.and_then(|of| parts.get(of)).is_some_and(|parts| *parts > 1);
                let edge = is_inner(target) || (split && (!other || origin.get(i).copied() == of)) || (other && is_inner(i));
                // A drill that reaches a cutout's edge opens into the cutout: together they are one
                // hole, since two that cross are no profile.
                let boxes = cutouts.get(target).map_or(&[][..], Vec::as_slice);
                let mut cut = regions.get(target).map_or(CutoutCut::Away, |(_, region)| cut_at_cutouts(region, boxes, &hole, center, reach, edge));
                // A drill that crosses the board's edge (a castellated hole) is a notch in the
                // outline, not a hole inside it.
                if let (CutoutCut::Away, false, Some((_, region))) = (&cut, other || in_cutout, regions.get_mut(target))
                    && distance_to_loop(&region.outer, center).is_some_and(|d| d < reach)
                    && drill_crosses(&region.outer, &hole)
                {
                    if notch_region(region, boxes.len(), &hole, center, at) {
                        (frames[target], areas[target]) = (loop_frame(&region.outer), None);
                        continue;
                    }
                    // One that lies wholly in the half-hole has nothing left to cut.
                    if off_edge && !any_on_board(&region.outer, &hole) {
                        continue;
                    }
                    // The notch would leave more than one piece: the exact cut keeps them all.
                    cut = match cut_at_cutouts(region, boxes, &hole, center, reach, true) {
                        CutoutCut::Failed => {
                            notes.push(format!(
                                "the drill at ({:.3}, {:.3}) mm reaches the board's edge but could not be cut as a half-hole: it is {}",
                                center.x,
                                -center.y,
                                if off_edge { "left out" } else { "kept as a hole" }
                            ));
                            CutoutCut::Away
                        }
                        cut => cut,
                    };
                }
                match cut {
                    CutoutCut::Away if other || in_cutout => continue,
                    CutoutCut::Away => {}
                    // Nothing is left of the region: the drill took it away.
                    CutoutCut::Gone => {
                        gone.insert(target);
                        continue;
                    }
                    CutoutCut::Cut { board, cutouts: count, pieces } => {
                        frames[target] = loop_frame(&board.outer);
                        areas[target] = None;
                        if let (Some((_, region)), Some(boxes)) = (regions.get_mut(target), cutouts.get_mut(target)) {
                            *boxes = board.holes.iter().take(count).map(loop_frame).collect();
                            *region = board;
                        }
                        let is_inner_target = is_inner(target);
                        for (piece, count) in pieces {
                            frames.push(loop_frame(&piece.outer));
                            areas.push(None);
                            inner.push(is_inner_target);
                            origin.push(of.unwrap_or(target));
                            if let Some(parts) = of.and_then(|of| parts.get_mut(of)) {
                                *parts += 1;
                            }
                            cutouts.push(piece.holes.iter().take(count).map(loop_frame).collect());
                            regions.push((center, piece));
                        }
                        continue;
                    }
                    CutoutCut::Failed => {
                        // An island's own edge can still be notched as the board's is.
                        if let Some((_, region)) = regions.get_mut(target) {
                            let count = cutouts.get(target).map_or(0, Vec::len);
                            let at_cutout = region.holes.iter().take(count).any(|edge| distance_to_loop(edge, center).is_some_and(|d| d < reach));
                            if !at_cutout && drill_crosses(&region.outer, &hole) && notch_region(region, count, &hole, center, at) {
                                (frames[target], areas[target]) = (loop_frame(&region.outer), None);
                                continue;
                            }
                        }
                        let keep = !other && !in_cutout && !off_edge;
                        notes.push(format!(
                            "the drill at ({:.3}, {:.3}) mm reaches the edge of a cutout or an island but could not be cut there: it is {}",
                            center.x,
                            -center.y,
                            if keep { "kept as a hole" } else { "left out" }
                        ));
                        if let (true, Some((_, region))) = (keep, regions.get_mut(target)) {
                            region.holes.push(hole.clone().reversed());
                        }
                        continue;
                    }
                }
                // Centred in a half-hole, it would cross the edge.
                if let (false, Some((_, region))) = (off_edge, regions.get_mut(target)) {
                    region.holes.push(hole.clone().reversed());
                }
            }
        }
        for i in (0..regions.len()).filter(|i| !gone.contains(i)).collect::<Vec<_>>() {
            if let Some((sample, region)) = regions.get_mut(i) {
                let sample = *sample;
                let pieces = join_drills(region, cutouts.get(i).map_or(0, Vec::len), notes);
                regions.extend(pieces.into_iter().map(|piece| (sample, piece)));
            }
        }
        let mut at = 0..regions.len();
        regions.retain(|_| at.next().is_none_or(|at| !gone.contains(&at)));
    }
    regions.into_iter().map(|(_, r)| r).collect()
}

/// How near a drill's centre an edge can be for the drill to reach it. Distances are taken to an
/// edge drawn with chords, so an arc may be that much nearer; the exact cut then decides.
fn drill_reach(drill: &KicadDrill) -> f64 {
    drill.size[0].abs().max(drill.size[1].abs()) * 0.5 + CURVE_TOLERANCE
}

/// What a drill cuts, to the nanometre: two drills with one key are the same hole. None for a
/// drill that cannot be read.
fn drill_key(drill: &KicadDrill) -> Option<[i64; 5]> {
    let [width, height] = drill.size.map(f64::abs);
    // A round drill is the same whichever way it is turned.
    let angle = if (width - height).abs() <= 1e-6 { 0.0 } else { drill.angle };
    let values = [drill.center[0], drill.center[1], width, height, angle];
    values.iter().all(|value| value.is_finite()).then(|| values.map(|value| (value * 1e6).round() as i64))
}

/// Is a drill centred at `center` cut from this region? A centre exactly on the outline counts as
/// on the board: `contains` answers for one side of an edge only, which dropped the drills on the
/// other two edges. A drill centred off the board or in a cutout, one of the region's first
/// `cutouts` holes, is not cut.
fn region_takes_drill(region: &Region2, cutouts: usize, center: Vec2) -> bool {
    let on_board = region.outer.contains(center) || distance_to_loop(&region.outer, center).is_some_and(|d| d < 1e-6);
    on_board && !region.holes.iter().take(cutouts).any(|h| h.contains(center))
}

/// Is `center` in one of the region's first `cutouts` holes, within `reach` of its edge? A drill
/// there is centred off the board and still cuts into it.
fn reaches_from_cutout(region: &Region2, cutouts: usize, center: Vec2, reach: f64) -> bool {
    region.holes.iter().take(cutouts).any(|cutout| cutout.contains(center) && distance_to_loop(cutout, center).is_some_and(|d| d < reach))
}

/// What a drill did to the cutouts of a board (see [`cut_at_cutouts`]).
enum CutoutCut {
    /// It reaches none.
    Away,
    /// The board with the drill cut out, how many of its first holes are cutouts, and the pieces
    /// the drill cut off it, each with how many of its first holes are.
    Cut { board: Region2, cutouts: usize, pieces: Vec<(Region2, usize)> },
    /// Nothing of the region is left.
    Gone,
    /// The kernel refused the cut.
    Failed,
}

/// Cut `drill` out of the board where it reaches the edge of a cutout: the first holes of `region`,
/// one for each of `boxes` (a box that cannot be told is always near). The cut is the kernel's
/// exact planar boolean and sees only the cutouts and earlier drills the drill reaches, with the
/// board's outline when it reaches that too. With `edge` it is cut at that outline even when it
/// reaches no cutout.
fn cut_at_cutouts(region: &Region2, boxes: &[Option<Box2>], drill: &Loop2, center: Vec2, reach: f64, edge: bool) -> CutoutCut {
    let at = (Vec2::new(center.x - reach, center.y - reach), Vec2::new(center.x + reach, center.y + reach));
    let reached = |loop_: &Loop2| distance_to_loop(loop_, center).is_some_and(|d| d < reach);
    let (mut near, mut far, mut around) = (Vec::new(), Vec::new(), at);
    for (cutout, frame) in region.holes.iter().zip(boxes) {
        if frame.is_none_or(|frame| boxes_meet(at, frame)) && reached(cutout) {
            let Some((lo, hi)) = loop_frame(cutout) else { return CutoutCut::Failed };
            around = box_around(around, (lo, hi));
            near.push(cutout.clone());
        } else {
            far.push(cutout.clone());
        }
    }
    if near.is_empty() && !edge {
        return CutoutCut::Away;
    }
    let at_edge = reached(&region.outer);
    if near.is_empty() && !at_edge {
        return CutoutCut::Away;
    }
    // The drills cut before that run into this one open up with it: a hole left as it was would
    // cross the opening.
    let (chain, mut rest) = holes_met(region, boxes.len(), drill, at);
    around = chain.iter().filter_map(|(_, frame)| *frame).fold(around, box_around);
    let outer = if at_edge {
        region.outer.clone()
    } else {
        // The outline is not cut: a frame around the cutouts stands in for it.
        let (lo, hi) = (Vec2::new(around.0.x - 1.0, around.0.y - 1.0), Vec2::new(around.1.x + 1.0, around.1.y + 1.0));
        Loop2::polygon(&[lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)])
    };
    // A drill that lies in a cutout, along its edge or just like it, has nothing to cut.
    let within = |cutout: &Loop2| {
        let on = |p: &Vec2| cutout.contains(*p) || distance_to_loop(cutout, *p).is_some_and(|d| d < CURVE_TOLERANCE);
        cutout.contains(center) && drill.polyline(CURVE_TOLERANCE).iter().all(on)
    };
    let refused = if near.iter().any(within) { CutoutCut::Away } else { CutoutCut::Failed };
    let Some(mut pieces) = planar_cut(&[Region2 { outer, holes: near }], &[solid(drill)], solidcraft_kernel::BoolOp::Cut) else { return refused };
    for (hole, _) in chain {
        match planar_cut(&pieces, &[solid(hole)], solidcraft_kernel::BoolOp::Cut) {
            Some(left) => pieces = left,
            // An earlier hole the kernel cannot join to the opening stays as it was: the drill's
            // own cut stands.
            None => rest.push(hole),
        }
    }
    pieces.sort_by(|a, b| b.outer.signed_area().abs().total_cmp(&a.outer.signed_area().abs()));
    for piece in &mut pieces {
        *piece = Region2 { outer: piece.outer.ccw(), holes: piece.holes.iter().map(|hole| hole.ccw().reversed()).collect() };
    }
    if pieces.is_empty() {
        return CutoutCut::Gone;
    }
    let mut board = pieces.remove(0);
    if !at_edge {
        board.outer = region.outer.clone();
    }
    // Every other hole goes with the piece it is in: the smallest, where one lies round another.
    let place = |hole: &Loop2, board: &mut Region2, pieces: &mut [Region2]| {
        let inside = |piece: &&mut Region2| hole.polyline(CURVE_TOLERANCE).first().is_some_and(|p| piece.outer.contains(*p));
        pieces.iter_mut().rev().find(inside).unwrap_or(board).holes.push(hole.clone());
    };
    far.iter().for_each(|hole| place(hole, &mut board, &mut pieces));
    let cutouts = board.holes.len();
    let counts: Vec<usize> = pieces.iter().map(|piece| piece.holes.len()).collect();
    rest.iter().for_each(|hole| place(hole, &mut board, &mut pieces));
    CutoutCut::Cut { board, cutouts, pieces: pieces.into_iter().zip(counts).collect() }
}

/// The inside of an outline, whichever way it runs.
fn solid(outline: &Loop2) -> Region2 {
    Region2 { outer: outline.ccw(), holes: Vec::new() }
}

/// Do two holes run into each other? Two that only touch do not; two the kernel cannot compare are
/// taken to.
fn holes_meet((a, a_frame): (&Loop2, Option<Box2>), (b, b_frame): (&Loop2, Option<Box2>)) -> bool {
    let apart = a_frame.zip(b_frame).is_some_and(|(a, b)| !boxes_meet(a, b));
    !apart && planar_cut(&[solid(a)], &[solid(b)], solidcraft_kernel::BoolOp::Intersect).is_none_or(|common| !common.is_empty())
}

/// The region's holes after its first `cutouts`, the drills cut before `drill` (which lies in the
/// box `at`): those that run into it, or into one that does, each after one it runs into and with
/// its box, and the others.
fn holes_met<'a>(region: &'a Region2, cutouts: usize, drill: &Loop2, at: Box2) -> (Vec<(&'a Loop2, Option<Box2>)>, Vec<&'a Loop2>) {
    let mut rest: Vec<(&Loop2, Option<Box2>)> = region.holes.iter().skip(cutouts).map(|hole| (hole, loop_frame(hole))).collect();
    let (met, others) = rest.into_iter().partition(|hole| holes_meet((drill, Some(at)), *hole));
    let mut met: Vec<(&Loop2, Option<Box2>)> = met;
    rest = others;
    let mut next = 0;
    while let Some(hole) = met.get(next).copied() {
        next += 1;
        let (more, others) = rest.into_iter().partition::<Vec<_>, _>(|other| holes_meet(hole, *other));
        met.extend(more);
        rest = others;
    }
    (met, rest.into_iter().map(|(hole, _)| hole).collect())
}

/// Cut `drill` out of the region's edge (see [`notch_loop`]), with the drills cut before that run
/// into it. False, with the region as it was, when one of them cannot be cut there.
fn notch_region(region: &mut Region2, cutouts: usize, drill: &Loop2, center: Vec2, at: Box2) -> bool {
    let Some(mut outer) = notch_loop(&region.outer, drill, center) else { return false };
    let (met, rest) = holes_met(region, cutouts, drill, at);
    let holes: Vec<Loop2> = region.holes.iter().take(cutouts).chain(rest).cloned().collect();
    for (hole, _) in met {
        match notch_loop(&outer, hole, hole.centroid()) {
            Some(notched) => outer = notched,
            // One that lies wholly in the notch has nothing left to cut.
            None if !any_on_board(&outer, hole) => {}
            None => return false,
        }
    }
    *region = Region2 { outer, holes };
    true
}

/// Make one hole of the region's drills, its holes after the first `cutouts`, that run into each
/// other: two outlines that cross are no profile. Returns the pieces of board they cut off. A drill
/// the kernel cannot join to the others stays as it was, or is left out when it is centred in them.
fn join_drills(region: &mut Region2, cutouts: usize, notes: &mut Vec<String>) -> Vec<Region2> {
    let drills = region.holes.split_off(cutouts.min(region.holes.len()));
    let mut order: Vec<(usize, Box2)> = drills.iter().enumerate().filter_map(|(i, hole)| Some((i, loop_frame(hole)?))).collect();
    order.sort_by(|(_, a), (_, b)| a.0.x.total_cmp(&b.0.x));
    // Each drill's group, by the number of one of them.
    let mut group: Vec<usize> = (0..drills.len()).collect();
    for (n, (i, a)) in order.iter().enumerate() {
        // In order of X, those that start before this one ends are all that can meet it.
        for (j, b) in order.iter().skip(n + 1).take_while(|(_, b)| b.0.x <= a.1.x) {
            let (Some(first), Some(second)) = (drills.get(*i), drills.get(*j)) else { continue };
            let (Some(from), Some(to)) = (group.get(*j).copied(), group.get(*i).copied()) else { continue };
            if from != to && boxes_meet(*a, *b) && holes_meet((first, Some(*a)), (second, Some(*b))) {
                group.iter_mut().filter(|g| **g == from).for_each(|g| *g = to);
            }
        }
    }
    let mut groups: BTreeMap<usize, Vec<Loop2>> = BTreeMap::new();
    for (hole, group) in drills.into_iter().zip(group) {
        groups.entry(group).or_default().push(hole);
    }
    let mut cut_off = Vec::new();
    for holes in groups.into_values() {
        if holes.len() < 2 {
            region.holes.extend(holes);
            continue;
        }
        let mut openings: Vec<Region2> = Vec::new();
        let mut left: Vec<&Loop2> = holes.iter().collect();
        while !left.is_empty() {
            let (joined, refused) = joined_holes(&left);
            openings.extend(joined);
            left = refused;
            left.retain(|hole| {
                let center = hole.centroid();
                let within = openings.iter().any(|open| open.outer.contains(center) && !open.holes.iter().any(|piece| piece.contains(center)));
                notes.push(format!(
                    "the drill at ({:.3}, {:.3}) mm runs into another but could not be joined to it: it is {}",
                    center.x,
                    -center.y,
                    if within { "left out" } else { "kept as a hole of its own" }
                ));
                !within
            });
        }
        region.holes.extend(openings.iter().map(|open| open.outer.ccw().reversed()));
        cut_off.extend(openings.iter().flat_map(|open| &open.holes).map(solid));
    }
    // A hole in a piece goes with it: the smallest, where one lies round another.
    cut_off.sort_by(|a, b| a.outer.signed_area().abs().total_cmp(&b.outer.signed_area().abs()));
    for piece in &mut cut_off {
        let inside = |hole: &Loop2| hole.polyline(CURVE_TOLERANCE).first().is_some_and(|p| piece.outer.contains(*p));
        let (own, others) = std::mem::take(&mut region.holes).into_iter().partition(inside);
        region.holes = others;
        piece.holes.extend::<Vec<Loop2>>(own);
    }
    cut_off
}

/// Holes that run into each other as the opening they make together, whose own holes are the pieces
/// of board they go all the way round, and the holes the kernel cannot join to it.
fn joined_holes<'a>(holes: &[&'a Loop2]) -> (Vec<Region2>, Vec<&'a Loop2>) {
    let union = |a: &[Region2], b: &[Region2]| planar_cut(a, b, solidcraft_kernel::BoolOp::Union);
    // Two halves at a time: added one by one to an outline that grows, a long row takes far longer.
    let mut parts: Vec<(Vec<Region2>, Vec<&'a Loop2>)> = holes.iter().map(|hole| (vec![solid(hole)], vec![*hole])).collect();
    let mut left = Vec::new();
    while parts.len() > 1 {
        let mut halves = std::mem::take(&mut parts).into_iter();
        while let Some((a, mut a_holes)) = halves.next() {
            let Some((b, b_holes)) = halves.next() else {
                parts.push((a, a_holes));
                break;
            };
            if let Some(both) = union(&a, &b) {
                a_holes.extend(b_holes);
                parts.push((both, a_holes));
            } else if a_holes.len() >= b_holes.len() {
                left.extend(b_holes);
                parts.push((a, a_holes));
            } else {
                left.extend(a_holes);
                parts.push((b, b_holes));
            }
        }
    }
    let mut joined = parts.pop().map(|(joined, _)| joined).unwrap_or_default();
    // Those of a half that was refused, each on its own.
    left.retain(|hole| match union(&joined, &[solid(hole)]) {
        Some(both) => {
            joined = both;
            false
        }
        None => true,
    });
    (joined, left)
}

/// A box around everything `contains` and `distance_to_loop` can answer for within 1e-6 of the
/// loop; `None` (no filtering) when a point of either polyline is not finite (`min` and `max`
/// would skip a NaN, which `contains` still counts), or when the box is empty or huge.
fn loop_frame(loop_: &Loop2) -> Option<(Vec2, Vec2)> {
    let (mut lo, mut hi) = (Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
    for p in loop_.polyline(1e-3).iter().chain(loop_.polyline(CURVE_TOLERANCE).iter()) {
        if !(p.x.is_finite() && p.y.is_finite()) {
            return None;
        }
        (lo, hi) = (Vec2::new(lo.x.min(p.x), lo.y.min(p.y)), Vec2::new(hi.x.max(p.x), hi.y.max(p.y)));
    }
    let tame = [lo.x, lo.y, hi.x, hi.y].iter().all(|v| v.is_finite() && v.abs() < 1e9);
    tame.then(|| (Vec2::new(lo.x - 1e-4, lo.y - 1e-4), Vec2::new(hi.x + 1e-4, hi.y + 1e-4)))
}

/// How far `p` is from the loop's boundary (the loop drawn as a polyline).
fn distance_to_loop(loop_: &Loop2, p: Vec2) -> Option<f64> {
    let points = loop_.polyline(CURVE_TOLERANCE);
    let n = points.len();
    if n < 2 {
        return None;
    }
    let mut best = f64::INFINITY;
    for i in 0..n {
        let (a, b) = (points[i], points[(i + 1) % n]);
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let len2 = dx * dx + dy * dy;
        let t = if len2 > 0.0 { (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
        let (ex, ey) = (p.x - (a.x + t * dx), p.y - (a.y + t * dy));
        best = best.min((ex * ex + ey * ey).sqrt());
    }
    best.is_finite().then_some(best)
}

/// A closed polyline through the loop's points (curves drawn as lines).
fn loop_to_pline(loop_: &Loop2) -> Option<cavalier_contours::polyline::Polyline<f64>> {
    use cavalier_contours::polyline::{PlineSource, PlineSourceMut, Polyline};
    let mut pl = Polyline::<f64>::new_closed();
    for point in loop_.polyline(CURVE_TOLERANCE) {
        pl.add(point.x, point.y, 0.0);
    }
    (pl.vertex_count() >= 3).then_some(pl)
}

fn pline_to_loop(pl: &cavalier_contours::polyline::Polyline<f64>) -> Option<Loop2> {
    use cavalier_contours::polyline::PlineSource;
    let points: Vec<Vec2> = (0..pl.vertex_count()).map(|i| pl.at(i)).map(|v| Vec2::new(v.x, v.y)).collect();
    (points.len() >= 3).then(|| Loop2::polygon(&points).ccw())
}

/// Whether the drill, in its own pose, reaches past the outline (or onto it): a half-hole rather
/// than a hole that merely lies near the edge.
fn drill_crosses(outer: &Loop2, drill: &Loop2) -> bool {
    // An arc can cross the edge between two corners of its chords: the exact cut tells.
    let past = || planar_cut(&[solid(drill)], &[solid(outer)], solidcraft_kernel::BoolOp::Cut).is_some_and(|past| !past.is_empty());
    drill.polyline(CURVE_TOLERANCE).iter().any(|p| !outer.contains(*p)) || past()
}

/// Is there still something of the drill inside the outline to cut? What is thinner than the chords
/// an earlier notch is drawn with is not.
fn any_on_board(outer: &Loop2, drill: &Loop2) -> bool {
    let thick = |piece: &Region2| piece.area() > CURVE_TOLERANCE * piece.bounds().diagonal();
    // A slot has no corner along its sides, so its corners alone do not tell.
    drill.polyline(CURVE_TOLERANCE).iter().any(|p| outer.contains(*p))
        || planar_cut(&[solid(drill)], &[solid(outer)], solidcraft_kernel::BoolOp::Intersect).is_some_and(|common| common.iter().any(thick))
}

/// The outline with `drill` cut out of its edge: one outline when the cut leaves one piece.
///
/// A drill centred on an edge can put polygon vertices exactly on that edge, which the boolean
/// refuses as touching input. So when a cut fails, the drill polygon is turned a very small angle
/// (at most 0.006 rad, about a hundredth of a millimetre at the end of a 4 mm slot) about its
/// centre, which moves every vertex off the edge, and tried again. Only a drill that crosses the
/// outline in its specified pose gets here (see [`drill_crosses`]).
fn notch_loop(outer: &Loop2, drill: &Loop2, center: Vec2) -> Option<Loop2> {
    use cavalier_contours::polyline::{BooleanOp, PlineSource, PlineSourceMut};
    let mut a = loop_to_pline(outer)?;
    if a.area() < 0.0 {
        a.invert_direction_mut();
    }
    let points = drill.polyline(CURVE_TOLERANCE);
    for turn in [0.0_f64, 0.001, -0.0023, 0.0057] {
        let (sin, cos) = turn.det_sin_cos();
        let mut b = cavalier_contours::polyline::Polyline::<f64>::new_closed();
        for p in &points {
            let (dx, dy) = (p.x - center.x, p.y - center.y);
            b.add(center.x + dx * cos - dy * sin, center.y + dx * sin + dy * cos, 0.0);
        }
        if b.vertex_count() < 3 {
            return None;
        }
        if b.area() < 0.0 {
            b.invert_direction_mut();
        }
        let result = a.boolean(&b, BooleanOp::Not);
        if result.pos_plines.len() == 1
            && result.neg_plines.is_empty()
            && let Some(notched) = result.pos_plines.first().and_then(|r| pline_to_loop(&r.pline))
        {
            return Some(notched);
        }
    }
    None
}

/// A slot (stadium) of `width` × `height` about `center`, its width turned to point along `angle`
/// (radians from +X towards +Y in the frame it is drawn in).
fn slot_loop(center: Vec2, width: f64, height: f64, angle: f64) -> Loop2 {
    let (long, short, vertical) = if width >= height { (width, height, false) } else { (height, width, true) };
    let r = short * 0.5;
    let half = (long * 0.5 - r).max(0.0);
    let n = 16;
    let mut pts = Vec::new();
    for i in 0..=n {
        let a = -std::f64::consts::FRAC_PI_2 + std::f64::consts::PI * i as f64 / n as f64;
        let (dx, dy) = (r * a.det_cos(), r * a.det_sin());
        pts.push(if vertical { Vec2::new(center.x + dy, center.y + half + dx) } else { Vec2::new(center.x + half + dx, center.y + dy) });
    }
    for i in 0..=n {
        let a = std::f64::consts::FRAC_PI_2 + std::f64::consts::PI * i as f64 / n as f64;
        let (dx, dy) = (r * a.det_cos(), r * a.det_sin());
        pts.push(if vertical { Vec2::new(center.x + dy, center.y - half + dx) } else { Vec2::new(center.x - half + dx, center.y + dy) });
    }
    let (s, c) = angle.det_sin_cos();
    for p in &mut pts {
        let (x, y) = (p.x - center.x, p.y - center.y);
        *p = Vec2::new(center.x + c * x - s * y, center.y + s * x + c * y);
    }
    Loop2::polygon(&pts)
}

/// A point inside `loop_`: its centroid when that is inside, else a point just in from a side of
/// `poly`, the loop's polyline (computed once by the caller).
fn loop_sample_cached(loop_: &Loop2, poly: &solidcraft_geom::Ring<Vec2>) -> Vec2 {
    let c = loop_.centroid();
    if poly.contains(c) {
        return c;
    }
    for i in 0..poly.len() {
        let (Some(a), Some(b)) = (poly.get(i), poly.get((i + 1) % poly.len())) else { continue };
        let m = (*a + *b) * 0.5;
        let p = m + (c - m) * 1e-3;
        if poly.contains(p) {
            return p;
        }
    }
    poly.first().copied().unwrap_or_default()
}

/// Extrude regions between `z0` and `z1` into B-rep bodies (one per region).
fn extrude_regions_bodies(regions: &[Region2], z0: f64, z1: f64) -> Result<Vec<solidcraft_kernel::Body>> {
    if regions.is_empty() {
        return Err(IoError::Invalid("nothing to extrude".into()));
    }
    if !(z0.is_finite() && z1.is_finite() && (z1 - z0).abs() >= 1e-6) {
        return Err(IoError::Invalid("KiCad copper has a zero or invalid thickness".into()));
    }
    let plane = Plane { origin: Vec3::new(0.0, 0.0, z0), ..Plane::XY };
    solidcraft_kernel::guard("KiCad profile", || solidcraft_kernel::extrude(&plane, regions, 0.0, (z1 - z0).abs()))
        .map_err(|e| IoError::Invalid(format!("KiCad profile: {e}")))
}

/// How finely a copper outline is sampled into points for a plate or a meshed prism (mm): fine
/// enough that a small via's ring is round to the eye and its area within a thousandth.
const PLATE_CHORD: f64 = 0.001;

/// A region's boundaries as point loops: the outer loop first, then its holes. Only a point that
/// repeats the one before it is dropped: a fill's outline passes the same place twice wherever its
/// clearance gaps meet, and both visits are part of the shape, so collapsing them would cut a piece
/// out of the fill. A loop left with no area is refused.
fn region_loops(region: &Region2) -> Result<Vec<Vec<[f64; 2]>>> {
    let mut loops = Vec::with_capacity(1 + region.holes.len());
    for boundary in std::iter::once(&region.outer).chain(&region.holes) {
        let mut points: Vec<[f64; 2]> = Vec::with_capacity(boundary.segs.len() + 4);
        for point in boundary.polyline(PLATE_CHORD).iter() {
            let p = [point.x, point.y];
            if !(p[0].is_finite() && p[1].is_finite()) {
                return Err(IoError::Invalid("a KiCad copper outline has a non-finite point".into()));
            }
            if points.last().is_some_and(|last: &[f64; 2]| (last[0] - p[0]).det_hypot(last[1] - p[1]) <= 1e-9) {
                continue;
            }
            points.push(p);
        }
        while points.len() > 1
            && points.first().zip(points.last()).is_some_and(|(first, last)| (first[0] - last[0]).det_hypot(first[1] - last[1]) <= 1e-9)
        {
            points.pop();
        }
        if points.len() < 3 {
            return Err(IoError::Invalid("a KiCad copper outline is too small to fill".into()));
        }
        loops.push(points);
    }
    Ok(loops)
}

/// Extrude regions between `z0` and `z1` into closed triangle meshes: the caps of their union and
/// a wall for every edge of it. No B-rep is built, so nothing is stitched or validated: this is
/// the mesh the copper is drawn and exported from, and every point of it is the exact profile
/// extruded straight up. Every face of the result is planar, so flat shading is exact.
///
/// The union is what keeps it manifold: copper items that overlap or abut (a via's ring in a
/// pour, a trace running into its pad) share one surface instead of meeting along an edge with
/// four faces. Two areas that meet at a single vertex share no edge, so they come back as
/// separate meshes — one surface each, since a body whose surfaces touch at a point is not a
/// manifold either.
fn extrude_regions(regions: &[Region2], z0: f64, z1: f64) -> Result<Vec<solidcraft_geom::Mesh>> {
    if regions.is_empty() {
        return Err(IoError::Invalid("nothing to extrude".into()));
    }
    if !(z0.is_finite() && z1.is_finite() && (z1 - z0).abs() >= 1e-6) {
        return Err(IoError::Invalid("KiCad copper has a zero or invalid thickness".into()));
    }
    let too_many = || IoError::Invalid("the copper has too many points to mesh".into());
    let mut items: Vec<Vec<Vec<[f64; 2]>>> = Vec::with_capacity(regions.len());
    for region in regions {
        items.push(region_loops(region)?);
    }
    let (mut points, triangles) =
        solidcraft_kernel::tessellate::triangulate_union(&items).map_err(|error| IoError::Invalid(format!("KiCad copper: {error}")))?;
    // One face of each triangle, without the ones that could not be on a surface: a corner twice
    // has an edge of its own, and the same triangle twice would put two faces on one edge.
    let mut seen: HashSet<[u32; 3]> = HashSet::with_capacity(triangles.len());
    let mut faces: Vec<[u32; 3]> = Vec::with_capacity(triangles.len());
    for [a, b, c] in &triangles {
        if a == b || b == c || a == c {
            return Err(IoError::Invalid("a KiCad copper outline filled a triangle with no area".into()));
        }
        let mut key = [*a, *b, *c];
        key.sort_unstable();
        if seen.insert(key) {
            faces.push([*a, *b, *c]);
        }
    }
    // Since every cap's material is on its left, parts joined by a shared edge are the same
    // surface: they are grouped by that, so parts joined only at a point fall apart.
    let mut owner: HashMap<(u32, u32), usize> = HashMap::with_capacity(faces.len().saturating_mul(3));
    for (index, [a, b, c]) in faces.iter().enumerate() {
        owner.insert((*a, *b), index);
        owner.insert((*b, *c), index);
        owner.insert((*c, *a), index);
    }
    let mut root: Vec<usize> = (0..faces.len()).collect();
    for (&(a, b), &index) in &owner {
        let Some(&other) = owner.get(&(b, a)) else { continue };
        let (x, y) = (find_root(&mut root, index), find_root(&mut root, other));
        if x != y
            && let Some(slot) = root.get_mut(x)
        {
            *slot = y;
        }
    }
    let mut pieces: Vec<(usize, Vec<[u32; 3]>)> = Vec::new();
    let mut by_root: HashMap<usize, Vec<[u32; 3]>> = HashMap::new();
    for (index, face) in faces.iter().enumerate() {
        by_root.entry(find_root(&mut root, index)).or_default().push(*face);
    }
    for (root, group) in by_root {
        pieces.push((root, group));
    }
    // Sorted by the places each piece covers, so the bodies come out the same way every run (the
    // grouping above ends wherever the hash map's order puts it).
    let span = |group: &Vec<[u32; 3]>| {
        let mut ids: Vec<u32> = group.iter().flatten().copied().collect();
        ids.sort_unstable();
        (ids.first().copied().unwrap_or(0), ids.last().copied().unwrap_or(0))
    };
    pieces.sort_by_key(|(_, group)| span(group));
    // Pieces that share no point go in one body, as before. Pieces that share one are surfaces
    // that touch at that point; a body welds its points together, which would leave four faces on
    // the edge there, so they are kept apart.
    let mut bodies: Vec<(Vec<[u32; 3]>, HashSet<u32>)> = Vec::new();
    for (_, group) in pieces {
        let points_used: HashSet<u32> = group.iter().flatten().copied().collect();
        let fits = bodies.iter().position(|(_, used)| !points_used.iter().any(|point| used.contains(point)));
        match fits.and_then(|at| bodies.get_mut(at)) {
            Some((faces, used)) => {
                faces.extend(group);
                used.extend(points_used);
            }
            None => bodies.push((group, points_used)),
        }
    }
    let mut out: Vec<solidcraft_geom::Mesh> = Vec::with_capacity(bodies.len());
    for (mut group, _) in bodies {
        // A body's own pinches, before its walls are built from the outline.
        split_pinches(&mut points, &mut group);
        // Only the points this piece uses, at the bottom and again at the top, so a cap and its
        // wall share their points exactly.
        let mut used: Vec<u32> = group.iter().flatten().copied().collect();
        used.sort_unstable();
        used.dedup();
        let local = |id: u32| used.binary_search(&id).map(|at| at as u32).unwrap_or(u32::MAX);
        let count = u32::try_from(used.len()).map_err(|_| too_many())?;
        count.checked_add(count).ok_or_else(too_many)?;
        let mut mesh = solidcraft_geom::Mesh::default();
        for z in [z0, z1] {
            for &id in &used {
                let Some(point) = points.get(id as usize) else { return Err(too_many()) };
                mesh.positions.push(Vec3::new(point[0], point[1], z));
            }
        }
        // The caps: the triangulation is counter-clockwise in the plane, so the top faces up and
        // the bottom, with two of its corners swapped, faces down.
        let mut directed: HashSet<(u32, u32)> = HashSet::with_capacity(group.len().saturating_mul(3));
        for [a, b, c] in &group {
            let (a, b, c) = (local(*a), local(*b), local(*c));
            mesh.triangles.push([c, b, a]);
            mesh.triangles.push([count + a, count + b, count + c]);
            directed.insert((a, b));
            directed.insert((b, c));
            directed.insert((c, a));
        }
        // The walls go on the caps' boundary edges: the directed edges that have no opposite. The
        // cap keeps the material on its left, so an outer boundary runs counter-clockwise and a
        // hole's runs clockwise, and one rule faces every wall the right way. Taking them from
        // the caps rather than from the loops means a boundary the triangulation had to split (a
        // drill crossing a zone's outline) still gets its wall.
        let mut boundary: Vec<(u32, u32)> = directed.iter().copied().filter(|(u, v)| !directed.contains(&(*v, *u))).collect();
        boundary.sort_unstable();
        for (u, v) in boundary {
            mesh.triangles.push([u, v, count + v]);
            mesh.triangles.push([u, count + v, count + u]);
        }
        out.push(mesh);
    }
    Ok(out)
}

/// The representative of a set in a union-find whose parents are `root`. Each entry on the way is
/// pointed at the one after its next, so a chain of joins stays short however the joins are ordered.
fn find_root(root: &mut [usize], mut index: usize) -> usize {
    while let Some(&up) = root.get(index) {
        if up == index {
            break;
        }
        #[cfg(test)]
        ROOT_STEPS.with(|steps| steps.set(steps.get() + 1));
        let next = root.get(up).copied().unwrap_or(up);
        if let Some(slot) = root.get_mut(index) {
            *slot = next;
        }
        index = next;
    }
    index
}

/// How far a pinched point is moved to separate the two surfaces that meet there (mm): one unit of
/// a KiCad board file, so the copper moves by less than the file can describe.
const PINCH_GAP: f64 = 1e-6;

/// Split a surface's pinches: where the outline passes one place twice, its material is two pieces
/// that touch only there, and one point for both would put four faces on the edge rising from it.
/// Each piece gets its own point, [`PINCH_GAP`] away in its own direction, so every edge of the
/// result is shared by exactly two faces.
fn split_pinches(points: &mut Vec<[f64; 2]>, faces: &mut [[u32; 3]]) {
    let mut around: HashMap<u32, Vec<usize>> = HashMap::new();
    for (index, face) in faces.iter().enumerate() {
        for id in face {
            around.entry(*id).or_default().push(index);
        }
    }
    let mut places: Vec<u32> = around.keys().copied().collect();
    places.sort_unstable();
    for place in places {
        let Some(at) = around.get(&place).cloned() else { continue };
        if at.len() < 2 {
            continue;
        }
        // Faces around the place that share an edge through it are one piece of material.
        let mut parent: Vec<usize> = (0..at.len()).collect();
        let mut outgoing: HashMap<u32, usize> = HashMap::new();
        let mut incoming: HashMap<u32, usize> = HashMap::new();
        for (slot, &index) in at.iter().enumerate() {
            let Some(face) = faces.get(index) else { continue };
            let Some(k) = face.iter().position(|id| *id == place) else { continue };
            outgoing.insert(*face.get((k + 1) % 3).unwrap_or(&place), slot);
            incoming.insert(*face.get((k + 2) % 3).unwrap_or(&place), slot);
        }
        for (next, &slot) in &outgoing {
            let Some(&other) = incoming.get(next) else { continue };
            let (x, y) = (find_root(&mut parent, slot), find_root(&mut parent, other));
            if x != y
                && let Some(slot) = parent.get_mut(x)
            {
                *slot = y;
            }
        }
        let mut fans: HashMap<usize, Vec<usize>> = HashMap::new();
        for slot in 0..at.len() {
            fans.entry(find_root(&mut parent, slot)).or_default().push(slot);
        }
        if fans.len() < 2 {
            continue;
        }
        // The first piece keeps the place; each other piece moves a hair into its own material.
        let mut roots: Vec<usize> = fans.keys().copied().collect();
        roots.sort_unstable();
        let home = points.get(place as usize).copied().unwrap_or([0.0, 0.0]);
        for root in roots.into_iter().skip(1) {
            let Some(slots) = fans.get(&root).cloned() else { continue };
            let mut sum = [0.0f64; 2];
            let mut count = 0.0f64;
            for &slot in &slots {
                let Some(&index) = at.get(slot) else { continue };
                let Some(face) = faces.get(index) else { continue };
                for id in face {
                    if let Some(p) = points.get(*id as usize) {
                        sum = [sum[0] + p[0], sum[1] + p[1]];
                        count += 1.0;
                    }
                }
            }
            let mean = if count > 0.0 { [sum[0] / count, sum[1] / count] } else { [home[0] + 1.0, home[1]] };
            let (dx, dy) = (mean[0] - home[0], mean[1] - home[1]);
            let length = dx.det_hypot(dy);
            let step = if length > 1e-12 { [dx / length * PINCH_GAP, dy / length * PINCH_GAP] } else { [PINCH_GAP, 0.0] };
            let Ok(copy) = u32::try_from(points.len()) else { continue };
            points.push([home[0] + step[0], home[1] + step[1]]);
            for &slot in &slots {
                let Some(&index) = at.get(slot) else { continue };
                if let Some(face) = faces.get_mut(index) {
                    for value in face.iter_mut() {
                        if *value == place {
                            *value = copy;
                        }
                    }
                }
            }
        }
    }
}

/// What a stroke of `width` along `points` fills: its outline as one region, with mitered corners
/// (bevelled where a corner is too sharp for a miter). A `closed` stroke is a ring — the region
/// inside its outer edge with the region inside its inner edge as a hole. `round`: the outline a
/// track has, round the outside of each corner, and with a half circle of its width round its
/// start and its end where they are `true`, so it is every point within half its width of its
/// centre line (#26652). An end cut off at a pad or a hole is left square. `None` when the points
/// do not make a stroke.
fn stroke_region(points: &[[f64; 2]], width: f64, closed: bool, round: Option<[bool; 2]>) -> Option<Region2> {
    let ([start_cap, end_cap], round) = (round.unwrap_or_default(), round.is_some());
    if !(width.is_finite() && width > 0.0) {
        return None;
    }
    let mut pts: Vec<[f64; 2]> = Vec::with_capacity(points.len());
    for &p in points {
        if !(p[0].is_finite() && p[1].is_finite()) || p[0].abs() > MAX_NUMBER || p[1].abs() > MAX_NUMBER {
            return None;
        }
        if pts.last().is_none_or(|q: &[f64; 2]| (q[0] - p[0]).det_hypot(q[1] - p[1]) > 1e-9) {
            pts.push(p);
        }
    }
    if pts.len() < 2 {
        return None;
    }
    let half = width * 0.5;
    // A stroke that comes back to its start is one closed ring: its seam is a corner too.
    let repeats = pts.len() > 2 && pts.first().zip(pts.last()).is_some_and(|(f, l)| (l[0] - f[0]).det_hypot(l[1] - f[1]) <= 1e-9);
    let closed = closed || repeats;
    if repeats {
        pts.pop();
    }
    if pts.len() < 2 || (closed && pts.len() < 3) {
        return None;
    }
    let mut dirs: Vec<[f64; 2]> = Vec::with_capacity(pts.len());
    let segments = if closed { pts.len() } else { pts.len() - 1 };
    for i in 0..segments {
        let (Some(a), Some(b)) = (pts.get(i), pts.get((i + 1) % pts.len())) else { return None };
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = (dx * dx + dy * dy).sqrt();
        if !(len.is_finite() && len > 0.0) {
            return None;
        }
        dirs.push([dx / len, dy / len]);
    }
    // A closed stroke may be so wide that its edges cross themselves (a dot drawn as a small circle
    // with a thick line, say), so what it covers is traced.
    if closed && !round {
        let ring: Vec<Vec2> = pts.iter().map(|p| Vec2::new(p[0], p[1])).collect();
        if let Some(region) = wide_ring(&ring, width) {
            return Some(region);
        }
    }
    let normal = |d: [f64; 2]| [-d[1], d[0]];
    // Round ends and corners: the points of the arc of radius `half` round `p` from angle `from`,
    // turning by `sweep`, its ends included, with chords no longer than the board's curves have.
    let full = ((std::f64::consts::TAU * half / CURVE_TOLERANCE).ceil() as usize).clamp(8, MAX_CURVE_SEGMENTS);
    let arc = |p: [f64; 2], from: f64, sweep: f64, out: &mut Vec<Vec2>| {
        let steps = ((sweep.abs() / std::f64::consts::TAU * full as f64).ceil() as usize).max(1);
        for i in 0..=steps {
            let a = from + sweep * i as f64 / steps as f64;
            out.push(Vec2::new(p[0] + half * a.det_cos(), p[1] + half * a.det_sin()));
        }
    };
    let angle = |v: [f64; 2]| v[1].det_atan2(v[0]);
    let mut left: Vec<Vec2> = Vec::with_capacity(pts.len() + 4);
    let mut right: Vec<Vec2> = Vec::with_capacity(pts.len() + 4);
    for (k, &p) in pts.iter().enumerate() {
        let incoming = if k == 0 { if closed { dirs.last().copied() } else { None } } else { dirs.get(k - 1).copied() };
        let outgoing = dirs.get(k).copied();
        match (incoming, outgoing) {
            (Some(d), None) | (None, Some(d)) => {
                let n = normal(d);
                left.push(Vec2::new(p[0] + n[0] * half, p[1] + n[1] * half));
                right.push(Vec2::new(p[0] - n[0] * half, p[1] - n[1] * half));
            }
            (Some(d0), Some(d1)) if round && (d0[0] * d1[1] - d0[1] * d1[0]).abs() > 1e-12 => {
                // The outside of the corner is an arc from one leg's edge to the next; the inside
                // is where the legs' edges cross, or both edges' ends where they would cross far
                // off, as for a miter.
                let (n0, n1) = (normal(d0), normal(d1));
                let turn = (d0[0] * d1[1] - d0[1] * d1[0]).det_atan2(d0[0] * d1[0] + d0[1] * d1[1]);
                let (mx, my) = (n0[0] + n1[0], n0[1] + n1[1]);
                let miter = (mx * mx + my * my).sqrt();
                let cos = if miter > 1e-9 { (mx / miter) * n0[0] + (my / miter) * n0[1] } else { 0.0 };
                // A left turn has its outside on the right.
                let sign = if turn > 0.0 { -1.0 } else { 1.0 };
                let (outside, inside) = if turn > 0.0 { (&mut right, &mut left) } else { (&mut left, &mut right) };
                arc(p, angle([sign * n0[0], sign * n0[1]]), turn, outside);
                if miter > 1e-9 && cos > 0.2 {
                    let scale = half / cos;
                    inside.push(Vec2::new(p[0] - sign * mx / miter * scale, p[1] - sign * my / miter * scale));
                } else {
                    inside.push(Vec2::new(p[0] - sign * n0[0] * half, p[1] - sign * n0[1] * half));
                    inside.push(Vec2::new(p[0] - sign * n1[0] * half, p[1] - sign * n1[1] * half));
                }
            }
            (Some(d0), Some(d1)) => {
                let (n0, n1) = (normal(d0), normal(d1));
                let (mx, my) = (n0[0] + n1[0], n0[1] + n1[1]);
                let miter = (mx * mx + my * my).sqrt();
                // The miter reaches half/cos(turn/2); past a 157° turn it runs away, so bevel.
                let cos = if miter > 1e-9 { (mx / miter) * n0[0] + (my / miter) * n0[1] } else { 0.0 };
                if miter > 1e-9 && cos > 0.2 {
                    let scale = half / cos;
                    left.push(Vec2::new(p[0] + mx / miter * scale, p[1] + my / miter * scale));
                    right.push(Vec2::new(p[0] - mx / miter * scale, p[1] - my / miter * scale));
                } else {
                    left.push(Vec2::new(p[0] + n0[0] * half, p[1] + n0[1] * half));
                    left.push(Vec2::new(p[0] + n1[0] * half, p[1] + n1[1] * half));
                    right.push(Vec2::new(p[0] - n0[0] * half, p[1] - n0[1] * half));
                    right.push(Vec2::new(p[0] - n1[0] * half, p[1] - n1[1] * half));
                }
            }
            (None, None) => return None,
        }
    }
    if closed {
        // The outer edge with the inner edge as its hole: no seam to leave a gap at.
        let inner = Loop2::polygon(&left);
        if inner.signed_area().abs() < 1e-9 {
            return None;
        }
        return Some(Region2 { outer: Loop2::polygon(&right), holes: vec![inner] });
    }
    right.reverse();
    let (Some(&first), Some(&last), Some(&p0), Some(&p1)) = (dirs.first(), dirs.last(), pts.first(), pts.last()) else { return None };
    let half_turn = std::f64::consts::PI;
    let mut outline: Vec<Vec2> = Vec::with_capacity(left.len() + right.len() + 2 * full);
    if start_cap {
        // The start's half circle, from its right edge round behind it to its left edge; its
        // ends are the edges' own first points.
        arc(p0, angle(first) - half_turn / 2.0, -half_turn, &mut outline);
        outline.pop();
        outline.remove(0);
    }
    outline.extend(left);
    if end_cap {
        let at = outline.len();
        arc(p1, angle(last) + half_turn / 2.0, -half_turn, &mut outline);
        outline.pop();
        outline.remove(at);
    }
    outline.extend(right);
    (outline.len() >= 3).then(|| Region2 { outer: Loop2::polygon(&outline), holes: Vec::new() })
}

/// Points closer than this (mm) are the same point when tracks are joined.
const TRACK_JOIN_TOLERANCE: f64 = 1e-6;

/// A track end, rounded to [`TRACK_JOIN_TOLERANCE`] so tracks that meet are found.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct TrackEnd(i64, i64);

fn track_end(p: [f64; 2]) -> TrackEnd {
    TrackEnd((p[0] / TRACK_JOIN_TOLERANCE).round() as i64, (p[1] / TRACK_JOIN_TOLERANCE).round() as i64)
}

/// The layer and width a trace is on: only tracks that share them join.
type TraceKey = (CopperLayer, u64, TrackEnd);

/// The board's tracks and track arcs as continuous traces: KiCad stores a routed trace as one
/// `segment` (or `arc`) per leg, so legs that meet end to end on the same layer and width are
/// joined into one polyline. Points are in the board frame.
fn track_polylines(tracks: &[KicadStroke]) -> Vec<(CopperLayer, f64, Vec<[f64; 2]>)> {
    let mut ends: HashMap<TraceKey, Vec<usize>> = HashMap::new();
    for (i, track) in tracks.iter().enumerate() {
        let (Some(first), Some(last)) = (track.points.first(), track.points.last()) else { continue };
        let Some(layer) = copper_layer(&track.layer) else { continue };
        let key = (layer, track.width.to_bits());
        ends.entry((key.0, key.1, track_end(*first))).or_default().push(i);
        if track_end(*first) != track_end(*last) {
            ends.entry((key.0, key.1, track_end(*last))).or_default().push(i);
        }
    }
    let mut used = vec![false; tracks.len()];
    let mut out = Vec::new();
    for start in 0..tracks.len() {
        let track = &tracks[start];
        if used[start] || track.points.len() < 2 {
            used[start] = true;
            continue;
        }
        used[start] = true;
        let Some(layer) = copper_layer(&track.layer) else { continue };
        let width = track.width.to_bits();
        let mut chain = track.points.clone();
        extend_trace(&mut chain, tracks, &ends, &mut used, layer, width, true);
        extend_trace(&mut chain, tracks, &ends, &mut used, layer, width, false);
        if chain.len() >= 2 {
            out.push((layer, track.width, chain.iter().map(|p| [p[0], -p[1]]).collect()));
        }
    }
    out
}

/// Follow the tracks that continue `chain` at one of its ends (exactly one unused leg of the
/// same layer and width, else a junction or a loose end stops the trace).
fn extend_trace(
    chain: &mut Vec<[f64; 2]>,
    tracks: &[KicadStroke],
    ends: &HashMap<TraceKey, Vec<usize>>,
    used: &mut [bool],
    layer: CopperLayer,
    width: u64,
    at_end: bool,
) {
    loop {
        let Some(anchor) = (if at_end { chain.last() } else { chain.first() }).copied() else { return };
        let Some(candidates) = ends.get(&(layer, width, track_end(anchor))) else { return };
        let mut free = candidates.iter().copied().filter(|i| !used.get(*i).copied().unwrap_or(true));
        let (Some(next), None) = (free.next(), free.next()) else { return };
        let Some(points) = tracks.get(next).map(|t| t.points.as_slice()) else { return };
        let (Some(first), Some(last)) = (points.first().copied(), points.last().copied()) else { return };
        let mut grow: Vec<[f64; 2]> = Vec::with_capacity(points.len());
        if track_end(first) == track_end(anchor) {
            grow.extend(points.iter().skip(1).copied());
        } else if track_end(last) == track_end(anchor) {
            grow.extend(points.iter().rev().skip(1).copied());
        } else {
            return;
        }
        used[next] = true;
        if at_end {
            chain.extend(grow);
        } else {
            // The leg runs away from the chain's front: its points go in reversed.
            grow.reverse();
            let tail = std::mem::take(chain);
            chain.extend(grow);
            chain.extend(tail);
        }
    }
}

/// How finely a text outline curve is drawn (mm).
const TEXT_CURVE_STEP: f64 = 0.05;

/// Segments for a control polygon, so short glyph curves stay cheap.
fn glyph_segments(points: &[Vec2]) -> usize {
    let mut length = 0.0;
    for pair in points.windows(2) {
        if let [a, b] = pair {
            length += a.dist(*b);
        }
    }
    ((length / TEXT_CURVE_STEP).ceil() as usize).clamp(4, 64)
}

/// A point on an open Bézier curve (de Casteljau).
fn glyph_bezier(points: &[Vec2], t: f64) -> Vec2 {
    let mut tmp = points.to_vec();
    for r in 1..tmp.len() {
        for i in 0..tmp.len() - r {
            let a = tmp[i];
            let b = tmp.get(i + 1).copied().unwrap_or(a);
            tmp[i] = Vec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
        }
    }
    tmp.first().copied().unwrap_or_default()
}

/// A glyph outline element as a polyline (the text engine emits lines, conics and control
/// splines; circles and arcs are handled for completeness).
fn glyph_polyline(link: &solidcraft_sketch::LinkGeom) -> Vec<Vec2> {
    use solidcraft_sketch::LinkGeom;
    match link {
        LinkGeom::Line(a, b) => vec![*a, *b],
        LinkGeom::Circle(c, r) => {
            let r = r.abs();
            let n = ((std::f64::consts::TAU * r / TEXT_CURVE_STEP).ceil() as usize).clamp(8, 256);
            (0..=n)
                .map(|i| {
                    let a = std::f64::consts::TAU * i as f64 / n as f64;
                    Vec2::new(c.x + r * a.det_cos(), c.y + r * a.det_sin())
                })
                .collect()
        }
        LinkGeom::Arc { c, a, b } => {
            let r = c.dist(*a);
            if !(r.is_finite() && r > 1e-9) {
                return Vec::new();
            }
            let start = (a.y - c.y).det_atan2(a.x - c.x);
            let mut end = (b.y - c.y).det_atan2(b.x - c.x);
            while end <= start {
                end += std::f64::consts::TAU;
            }
            let n = ((r * (end - start) / TEXT_CURVE_STEP).ceil() as usize).clamp(4, 256);
            (0..=n)
                .map(|i| {
                    let t = start + (end - start) * i as f64 / n as f64;
                    Vec2::new(c.x + r * t.det_cos(), c.y + r * t.det_sin())
                })
                .collect()
        }
        LinkGeom::Conic { a, apex, b, rho } => {
            // A rational quadratic; rho 0.5 is a plain quadratic Bézier.
            let w = (rho / (1.0 - rho)).max(1e-9);
            let n = glyph_segments(&[*a, *apex, *b]);
            (0..=n)
                .map(|i| {
                    let t = i as f64 / n as f64;
                    let (u, v) = (1.0 - t, t);
                    let (aa, bb, cc) = (u * u, 2.0 * u * v * w, v * v);
                    let d = aa + bb + cc;
                    Vec2::new((aa * a.x + bb * apex.x + cc * b.x) / d, (aa * a.y + bb * apex.y + cc * b.y) / d)
                })
                .collect()
        }
        LinkGeom::Spline { pts, control, periodic, degree: _, nurbs: _ } => {
            if !*control || *periodic || pts.len() < 2 {
                return Vec::new();
            }
            let n = glyph_segments(pts);
            (0..=n).map(|i| glyph_bezier(pts, i as f64 / n as f64)).collect()
        }
        LinkGeom::Ellipse { .. } | LinkGeom::Point(_) => Vec::new(),
    }
}

/// The closed contours of a text's glyph outlines, in glyph coordinates.
fn glyph_loops(geometry: &[solidcraft_sketch::LinkGeom]) -> Vec<Vec<Vec2>> {
    let mut loops = Vec::new();
    let mut current: Vec<Vec2> = Vec::new();
    let mut points = 0usize;
    for link in geometry {
        let polyline = glyph_polyline(link);
        let Some(first) = polyline.first() else { continue };
        points = points.saturating_add(polyline.len());
        if points > MAX_TEXT_POINTS {
            return Vec::new();
        }
        if current.is_empty() {
            current = polyline;
            continue;
        }
        if current.last().is_some_and(|end| end.dist(*first) <= 1e-6) {
            current.extend_from_slice(polyline.get(1..).unwrap_or_default());
        } else {
            if current.len() >= 3 {
                loops.push(std::mem::take(&mut current));
            } else {
                current.clear();
            }
            current = polyline;
        }
    }
    if current.len() >= 3 {
        loops.push(current);
    }
    loops
        .into_iter()
        .filter_map(|mut contour| {
            if contour.len() >= 2 && contour.first().is_some_and(|first| contour.last().is_some_and(|last| first.dist(*last) <= 1e-6)) {
                contour.pop();
            }
            (contour.len() >= 3).then_some(contour)
        })
        .collect()
}

/// The filled glyph outlines of a text item, in world coordinates.
fn text_regions(text: &KicadText, origin: Vec2, angle: f64) -> Vec<Region2> {
    // The built-in font has no bold face, and the board's own stroke width says how heavy its text is: bold text is
    // set in the regular face.
    let mut style = solidcraft_sketch::TextStyle { italic: text.italic, ..Default::default() };
    // `size` gives the height and the (possibly different) glyph width.
    let wider = (text.width / text.height).max(1e-9);
    // A text box's lines are wrapped to its width and each set by its justification.
    // Text the sketch layer refuses as too long is not measured word by word first.
    let wrapped = text.wrap.filter(|_| text.text.chars().nth(solidcraft_sketch::MAX_TEXT_CHARS).is_none()).map(|limit| {
        style.align = if text.left {
            solidcraft_sketch::TextAlign::Left
        } else if text.right {
            solidcraft_sketch::TextAlign::Right
        } else {
            solidcraft_sketch::TextAlign::Center
        };
        wrap_lines(&text.text, limit / wider, text.height, &style)
    });
    let body = wrapped.as_deref().unwrap_or(&text.text);
    let Ok(geometry) = solidcraft_sketch::text_geometry_styled(None, body, Vec2::new(0.0, 0.0), text.height, 0.0, &style, None) else {
        return Vec::new();
    };
    let contours = glyph_loops(&geometry);
    if contours.is_empty() {
        return Vec::new();
    }
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for point in contours.iter().flatten() {
        min_x = min_x.min(point.x);
        min_y = min_y.min(point.y);
        max_x = max_x.max(point.x);
        max_y = max_y.max(point.y);
    }
    // KiCad's position is the text's centre unless it says how it is justified.
    let offset_x = if text.left {
        -min_x
    } else if text.right {
        -max_x
    } else {
        -(min_x + max_x) * 0.5
    };
    let offset_y = if text.top {
        -max_y
    } else if text.bottom {
        -min_y
    } else {
        -(min_y + max_y) * 0.5
    };
    let mirror = if text.mirror { -1.0 } else { 1.0 };
    let (sin, cos) = angle.det_sin_cos();
    let mut loops = Vec::with_capacity(contours.len());
    for contour in &contours {
        let mut points = Vec::with_capacity(contour.len());
        for point in contour {
            let x = (point.x + offset_x) * wider * mirror;
            let y = point.y + offset_y;
            points.push(Vec2::new(origin.x + cos * x - sin * y, origin.y + sin * x + cos * y));
        }
        loops.push(Loop2::polygon(&points));
    }
    regions_from_loops(loops, None)
}

/// Add a text's filled glyphs to a plate; false when its outlines could not be built.
fn add_text_plate(plate: &mut Plate, text: &KicadText, origin: Vec2, angle: f64, z0: f64, z1: f64) -> bool {
    let regions = text_regions(text, origin, angle);
    if regions.is_empty() {
        return false;
    }
    if plate.surface.is_some() {
        // Every glyph is drawn, even after one fails (a short-circuit would drop the rest).
        return surface_regions(plate, &regions, z0, z1);
    }
    // Held with the plate's other copper, so the text is united with what it sits on.
    for region in &regions {
        plate.add_region(region, z0, z1);
    }
    true
}

/// Accumulate simple polygonal plates into one mesh.
#[derive(Default)]
struct Plate {
    positions: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    surface: Option<bool>,
    /// The regions of a meshed plate, with the height each is extruded between. Every region at
    /// one height is united into one surface when the plate is sealed, so a layer's overlapping
    /// copper (a via's ring in a pour, a trace running into its pad) comes out as one manifold
    /// body instead of separate shells that share edges.
    pieces: Vec<Piece>,
}

/// The regions of a plate between one pair of heights.
struct Piece {
    z0: f64,
    z1: f64,
    regions: Vec<Region2>,
}

impl Plate {
    /// The plate as finished meshes, one per connected piece: each height's regions are united and
    /// extruded, and a layer whose copper touches itself at a point comes back as several
    /// surfaces. A body is welded by position when it is built, so pieces that share a point must
    /// be separate bodies to stay manifold.
    fn into_meshes(mut self) -> Vec<(Vec<Vec3>, Vec<[u32; 3]>)> {
        let mut out: Vec<(Vec<Vec3>, Vec<[u32; 3]>)> = Vec::new();
        for piece in std::mem::take(&mut self.pieces) {
            match extrude_regions(&piece.regions, piece.z0, piece.z1) {
                Ok(meshes) => out.extend(meshes.into_iter().map(|mesh| (mesh.positions, mesh.triangles))),
                Err(_) => {
                    // A profile the triangulator cannot fill should not cost the whole layer: the
                    // other items still come in, each on its own.
                    for region in &piece.regions {
                        if let Ok(meshes) = extrude_regions(std::slice::from_ref(region), piece.z0, piece.z1) {
                            out.extend(meshes.into_iter().map(|mesh| (mesh.positions, mesh.triangles)));
                        }
                    }
                }
            }
        }
        // A flat plate (the overlay) has its faces already.
        if !self.triangles.is_empty() {
            out.push((self.positions, self.triangles));
        }
        out
    }

    /// Append a mesh whose triangle indices start from zero.
    fn add_mesh(&mut self, positions: Vec<Vec3>, triangles: Vec<[u32; 3]>) {
        let Ok(base) = u32::try_from(self.positions.len()) else { return };
        self.positions.extend(positions);
        for [a, b, c] in triangles {
            let (Some(a), Some(b), Some(c)) = (a.checked_add(base), b.checked_add(base), c.checked_add(base)) else { continue };
            self.triangles.push([a, b, c]);
        }
    }

    /// A plate's region without holes: one flat face (a surface) or one closed prism.
    fn add_loop(&mut self, points: &[[f64; 2]], z0: f64, z1: f64) {
        let Some(outer) = clean_loop(points) else { return };
        self.add_region(&Region2 { outer, holes: Vec::new() }, z0, z1);
    }

    /// A stroke's copper; `round` for a track's round corners and the ends it rounds.
    fn add_track(&mut self, points: &[[f64; 2]], width: f64, closed: bool, round: Option<[bool; 2]>, z0: f64, z1: f64) {
        if let Some(region) = stroke_region(points, width, closed, round) {
            self.add_shape(&region, z0, z1);
        }
    }

    /// A stroke's shape: a filled outline, or a ring with its hole.
    fn add_shape(&mut self, region: &Region2, z0: f64, z1: f64) {
        if !region.holes.is_empty() {
            self.add_region(region, z0, z1);
            return;
        }
        let points: Vec<[f64; 2]> = region.outer.polyline(1e-3).to_vec().into_iter().map(|p| [p.x, p.y]).collect();
        self.add_loop(&points, z0, z1);
    }

    fn add_circle(&mut self, center: [f64; 2], radius: f64, z0: f64, z1: f64) {
        if !(radius.is_finite() && radius > 1e-9) {
            return;
        }
        let points = circle_points(center, radius);
        self.add_loop(&points, z0, z1);
    }

    /// A disc of copper with a drilled hole through it (a via's ring).
    fn add_ring(&mut self, center: [f64; 2], radius: f64, hole: f64, z0: f64, z1: f64) {
        if !(hole.is_finite() && hole > 1e-9 && hole < radius) {
            self.add_circle(center, radius, z0, z1);
            return;
        }
        let Some(region) = via_region(center, radius, hole) else { return };
        self.add_region(&region, z0, z1);
    }

    /// A pad's copper: its outline, with the holes its drills make.
    fn add_pad(&mut self, points: &[[f64; 2]], holes: &[Loop2], z0: f64, z1: f64) {
        if holes.is_empty() {
            self.add_loop(points, z0, z1);
            return;
        }
        let Some(outer) = clean_loop(points) else { return };
        self.add_region(&Region2 { outer, holes: holes.to_vec() }, z0, z1);
    }

    /// A region (a filled loop, maybe with holes) as a closed mesh.
    fn add_region(&mut self, region: &Region2, z0: f64, z1: f64) {
        if self.surface.is_some() {
            self.add_surface_region(region, z0, z1);
            return;
        }
        // Held until the plate is sealed, so every region at one height is united at once.
        match self.pieces.iter_mut().find(|piece| piece.z0.to_bits() == z0.to_bits() && piece.z1.to_bits() == z1.to_bits()) {
            Some(piece) => piece.regions.push(region.clone()),
            None => self.pieces.push(Piece { z0, z1, regions: vec![region.clone()] }),
        }
    }

    fn add_surface_region(&mut self, region: &Region2, z0: f64, z1: f64) -> bool {
        let Some(front) = self.surface else { return false };
        let Ok(loops) = region_loops(region) else { return false };
        let Ok((points, mut triangles)) = solidcraft_kernel::tessellate::triangulate_planar(&loops) else { return false };
        if triangles.is_empty() {
            return false;
        }
        if !front {
            for triangle in &mut triangles {
                triangle.swap(1, 2);
            }
        }
        let height = if front { z1 } else { z0 };
        self.add_mesh(points.into_iter().map(|point| Vec3::new(point[0], point[1], height)).collect(), triangles);
        true
    }

    fn is_empty(&self) -> bool {
        self.triangles.is_empty() && self.pieces.is_empty()
    }
}

/// Add every region of a surface plate, and say whether all of them went in. Each region is
/// tried whatever the others did: stopping at the first failure would silently drop the copper
/// that follows it.
fn surface_regions(plate: &mut Plate, regions: &[Region2], z0: f64, z1: f64) -> bool {
    let mut built = true;
    for region in regions {
        if !plate.add_surface_region(region, z0, z1) {
            built = false;
        }
    }
    built
}

/// Whether a point is inside a closed polygon (even-odd rule).
fn point_in_polygon(point: Vec2, polygon: &[[f64; 2]]) -> bool {
    let mut inside = false;
    for (a, b) in polygon.iter().zip(polygon.iter().cycle().skip(1)).take(polygon.len()) {
        if (a[1] > point.y) != (b[1] > point.y) && point.x < a[0] + (point.y - a[1]) * (b[0] - a[0]) / (b[1] - a[1]) {
            inside = !inside;
        }
    }
    inside
}

/// Whether a trace's own end at `end` may be round: it touches no pad or via copper (`copper`),
/// and its half circle of radius `half` stays clear of every drilled hole (#26652).
fn end_is_clear(end: [f64; 2], half: f64, copper: &[Vec<[f64; 2]>], drills: &[Vec<[f64; 2]>]) -> bool {
    let point = Vec2::new(end[0], end[1]);
    let within = |outline: &Vec<[f64; 2]>, reach: f64| {
        if outline.len() < 3 {
            return false;
        }
        let outline = Loop2::polygon(&outline.iter().map(|p| Vec2::new(p[0], p[1])).collect::<Vec<_>>());
        outline.contains(point) || distance_to_loop(&outline, point).is_some_and(|d| d < reach)
    };
    !copper.iter().any(|outline| within(outline, 1e-9)) && !drills.iter().any(|outline| within(outline, half))
}

/// The middle of a drill outline: the average of its points, which is the centre of a round drill
/// and of a slot alike.
fn outline_centre(outline: &[[f64; 2]]) -> Vec2 {
    let count = outline.len().max(1) as f64;
    let sum = outline.iter().fold([0.0, 0.0], |sum, p| [sum[0] + p[0], sum[1] + p[1]]);
    Vec2::new(sum[0] / count, sum[1] / count)
}

/// The board's vias as the copper ring each side has: front, then back.
fn via_outlines(board: &KicadBoard) -> (Vec<Vec<[f64; 2]>>, Vec<Vec<[f64; 2]>>) {
    let mut front = Vec::new();
    let mut back = Vec::new();
    for via in &board.vias {
        let center = [via.at[0], -via.at[1]];
        let points = circle_points(center, (via.size * 0.5).abs());
        if points.len() < 3 {
            continue;
        }
        let [on_front, on_back] = via.faces();
        if on_front {
            front.push(points.clone());
        }
        if on_back {
            back.push(points);
        }
    }
    (front, back)
}

/// The board's holes that have no copper round them on one side: a trace must keep clear of these,
/// while one inside a pad or a via's ring stops at that copper instead.
fn bare_drills(drills: &[Vec<[f64; 2]>], copper: &[Vec<[f64; 2]>]) -> Vec<Vec<[f64; 2]>> {
    drills
        .iter()
        .filter(|drill| {
            let centre = outline_centre(drill);
            !copper.iter().any(|outline| point_in_polygon(centre, outline))
        })
        .cloned()
        .collect()
}

/// How far a trace reaches into a via's ring (mm): the same copper, so it joins the ring instead
/// of ending on its edge — a trace that stopped exactly on the edge would share a point with it
/// and the two would have to be separate bodies to stay manifold.
const TRACE_OVERLAP: f64 = 1e-3;

/// Where a trace on one side stops: the copper it runs into (pads as they are, vias a shaving
/// inside their ring), and the holes with no copper round them that it must keep clear of.
fn cut_lists(pads: &[Vec<[f64; 2]>], vias: &[Vec<[f64; 2]>], drills: &[Vec<[f64; 2]>]) -> (Vec<Vec<[f64; 2]>>, Vec<Vec<[f64; 2]>>) {
    let mut copper: Vec<Vec<[f64; 2]>> = Vec::with_capacity(pads.len() + vias.len());
    copper.extend(pads.iter().cloned());
    copper.extend(vias.iter().map(|ring| grow_outline(ring, -TRACE_OVERLAP)));
    let bare = bare_drills(drills, &copper);
    (copper, bare)
}

/// Every drilled hole of the board as a convex outline in the board frame: no copper may cover
/// one, whichever side it is on (a drill goes through the board).
fn drill_outlines(board: &KicadBoard) -> Vec<Vec<[f64; 2]>> {
    let mut out = Vec::new();
    for via in board.vias.iter().filter(|via| via_drill(via).is_some()) {
        let center = [via.at[0], -via.at[1]];
        let points = circle_points(center, (via.drill * 0.5).abs());
        if points.len() >= 3 {
            out.push(points);
        }
    }
    for footprint in &board.footprints {
        let transform = footprint_world(footprint);
        for pad in &footprint.pads {
            let Some(points) = pad_drill_points(pad) else { continue };
            let moved: Vec<[f64; 2]> = points.iter().map(|p| apply2(&transform, p[0], p[1])).collect();
            if moved.len() >= 3 {
                out.push(moved);
            }
        }
    }
    out
}

/// The part of a segment `a`→`b` inside a convex outline, as a range of `t` along it.
fn inside_span(a: [f64; 2], b: [f64; 2], outline: &[[f64; 2]]) -> Option<(f64, f64)> {
    if outline.len() < 3 {
        return None;
    }
    let mut twice_area = 0.0;
    for i in 0..outline.len() {
        let p = outline[i];
        let q = outline[(i + 1) % outline.len()];
        twice_area += p[0] * q[1] - q[0] * p[1];
    }
    if !twice_area.is_finite() || twice_area.abs() < 1e-12 {
        return None;
    }
    let sign = if twice_area > 0.0 { 1.0 } else { -1.0 };
    let d = [b[0] - a[0], b[1] - a[1]];
    let (mut t0, mut t1) = (0.0, 1.0);
    for i in 0..outline.len() {
        let p = outline[i];
        let q = outline[(i + 1) % outline.len()];
        let e = [q[0] - p[0], q[1] - p[1]];
        let rel = [a[0] - p[0], a[1] - p[1]];
        // Inside is sign·(e × (a + t·d − p)) ≥ 0.
        let num = sign * (e[0] * rel[1] - e[1] * rel[0]);
        let denom = sign * (e[0] * d[1] - e[1] * d[0]);
        if denom.abs() < 1e-12 {
            if num < 0.0 {
                return None;
            }
            continue;
        }
        let t = -num / denom;
        if denom > 0.0 {
            if t > t0 {
                t0 = t;
            }
        } else if t < t1 {
            t1 = t;
        }
        if t0 > t1 {
            return None;
        }
    }
    (t1 - t0 > 1e-9).then_some((t0, t1))
}

/// A convex drill outline grown by `margin` all round (or shrunk by a negative one): radially from
/// its own centre, which is exact for a round drill and close enough for a slot.
fn grow_outline(outline: &[[f64; 2]], margin: f64) -> Vec<[f64; 2]> {
    if !margin.is_finite() || margin == 0.0 || outline.len() < 3 {
        return outline.to_vec();
    }
    let count = outline.len() as f64;
    let cx = outline.iter().map(|p| p[0]).sum::<f64>() / count;
    let cy = outline.iter().map(|p| p[1]).sum::<f64>() / count;
    outline
        .iter()
        .map(|p| {
            let (dx, dy) = (p[0] - cx, p[1] - cy);
            let d = (dx * dx + dy * dy).sqrt();
            if d < 1e-12 { *p } else { [p[0] + dx / d * margin, p[1] + dy / d * margin] }
        })
        .collect()
}

/// The copper of every pad, per side, in the board frame: a trace stops where a pad's copper
/// begins, so the two never share a face (they are drawn in different colours: under the mask,
/// and bare metal).
fn pad_outlines(board: &KicadBoard) -> (Vec<Vec<[f64; 2]>>, Vec<Vec<[f64; 2]>>) {
    let mut front = Vec::new();
    let mut back = Vec::new();
    for footprint in &board.footprints {
        let transform = footprint_world(footprint);
        for pad in &footprint.pads {
            let on_front = pad.layers.iter().any(|l| l == "F.Cu" || l == "*.Cu" || l == "F&B.Cu");
            let on_back = pad.layers.iter().any(|l| l == "B.Cu" || l == "*.Cu" || l == "F&B.Cu");
            if !on_front && !on_back {
                continue;
            }
            for loop_ in pad_loops(pad) {
                let moved: Vec<[f64; 2]> = loop_.iter().map(|p| apply2(&transform, p[0], p[1])).collect();
                if moved.len() < 3 {
                    continue;
                }
                if on_front {
                    front.push(moved.clone());
                }
                if on_back {
                    back.push(moved);
                }
            }
        }
    }
    (front, back)
}

/// The runs of a polyline that no drilled hole (or copper) covers: copper stops at a hole, and a
/// trace that runs into one comes back as the pieces on either side of it. A hole with no copper
/// round it on this side is grown by half the stroke's width, so the stroke's own corners never
/// reach into it; a pad's or a via's copper is not, since the trace stops at its edge and the
/// copper carries on from there.
fn trim_around_drills(points: &[[f64; 2]], width: f64, bare: &[Vec<[f64; 2]>], copper: &[Vec<[f64; 2]>]) -> Vec<Vec<[f64; 2]>> {
    let half = if width.is_finite() && width > 0.0 { width * 0.5 } else { 0.0 };
    let at = |a: [f64; 2], b: [f64; 2], t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
    let mut pieces: Vec<([f64; 2], [f64; 2])> = Vec::new();
    for pair in points.windows(2) {
        let (Some(a), Some(b)) = (pair.first().copied(), pair.get(1).copied()) else { continue };
        let mut spans: Vec<(f64, f64)> = bare
            .iter()
            .map(|outline| grow_outline(outline, half))
            .chain(copper.iter().cloned())
            .filter_map(|outline| inside_span(a, b, &outline))
            .collect();
        spans.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut t = 0.0;
        for (s0, s1) in spans {
            let (s0, s1) = (s0.max(0.0), s1.min(1.0));
            if s1 <= t {
                continue;
            }
            if s0 > t {
                pieces.push((at(a, b, t), at(a, b, s0)));
            }
            t = t.max(s1);
            if t >= 1.0 {
                break;
            }
        }
        if t < 1.0 {
            pieces.push((at(a, b, t), b));
        }
    }
    let mut runs: Vec<Vec<[f64; 2]>> = Vec::new();
    for (p, q) in pieces {
        if (q[0] - p[0]).det_hypot(q[1] - p[1]) <= 1e-12 {
            continue;
        }
        if let Some(run) = runs.last_mut()
            && run.last().is_some_and(|last| (last[0] - p[0]).det_hypot(last[1] - p[1]) <= 1e-9)
        {
            run.push(q);
            continue;
        }
        runs.push(vec![p, q]);
    }
    runs
}

/// Copper plates: the front and back (tracks, vias, pads and zones), modelled with their thickness
/// or as a thin film overlaid on the board's surfaces, and, when modelled, one plate for each
/// inner layer at its own depth inside the board.
///
/// `drilled` is whether the board has its drilled holes: one that had to be built without them is
/// solid there, so no barrel is made. At most `limit` items are built; the pads' barrels come
/// last, so they never take the place of the copper on the board's layers.
fn copper_meshes(
    board: &KicadBoard,
    thickness: f64,
    mode: KicadCopper,
    drilled: bool,
    limit: usize,
    warnings: &mut Vec<String>,
) -> Vec<(Plate, String, [f32; 3])> {
    let surface = mode == KicadCopper::Overlay;
    let mut front = Plate { surface: surface.then_some(true), ..Default::default() };
    let mut back = Plate { surface: surface.then_some(false), ..Default::default() };
    // Pads whose mask is open: bare copper, a plate of their own so it can keep its colour.
    let mut front_pads = Plate { surface: surface.then_some(true), ..Default::default() };
    let mut back_pads = Plate { surface: surface.then_some(false), ..Default::default() };
    // Modelled copper has its real thickness; an overlay is a flat face just off the board's
    // surfaces (below the silkscreen), with no thickness to stitch or validate.
    let (top, bottom, under, under_top) = if mode == KicadCopper::Overlay {
        (thickness, thickness + OVERLAY_THICKNESS, -OVERLAY_THICKNESS, 0.0)
    } else {
        (thickness, thickness + foil_thickness(board, CopperLayer::Front), -foil_thickness(board, CopperLayer::Back), 0.0)
    }; // Inner layers sit inside the board, where an overlay (a look for the faces) would not show:
    // they come in only as modelled copper, each at the depth the board's stackup gives it.
    let inner_depth: HashMap<u32, f64> = board.inner_layers.iter().copied().collect();
    // Where an inner layer's foil sits: centred at its depth, kept inside the board.
    let inner_heights = |n: u32| -> (f64, f64) {
        if let Some((_, (z0, z1))) = board.inner_bottoms.iter().find(|(id, _)| *id == n) {
            // A typed thickness can end the board below this foil: it moves down to stay inside.
            let above = (z1 - thickness).max(0.0);
            return (z0 - above, z1 - above);
        }
        let half = foil_thickness(board, CopperLayer::Inner(n)) / 2.0;
        let centre = thickness * (1.0 - inner_depth.get(&n).copied().unwrap_or(0.5));
        let centre = centre.min(thickness - half).max(half);
        (centre - half, centre + half)
    };
    // A board with no room inside it for its inner foils, one beside the next, leaves them out:
    // a foil that does not fit in the board, or two that would sit in each other.
    let thin = {
        let mut spans: Vec<(f64, f64)> = board.inner_layers.iter().map(|(n, _)| inner_heights(*n)).collect();
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        spans.iter().any(|(z0, z1)| *z0 < -1e-9 || *z1 > thickness + 1e-9) || spans.windows(2).any(|w| matches!(w, [a, b] if b.0 < a.1 - 1e-9))
    };
    let modelled = mode == KicadCopper::Mesh && !thin;
    let mut inner: BTreeMap<u32, Plate> = BTreeMap::new();
    // The barrels of the vias through the board, apart from the faces' copper: a barrel meets its
    // rings only along a circle, which one body cannot do and stay manifold.
    let mut barrels = Plate::default();
    // The barrels of the plated pad holes, a body of their own for the same reason, and because
    // no mask covers them: they take the pads' finish, where the vias' keep the foil's colour.
    let mut pad_barrels = Plate::default();
    let inner_skipped = std::cell::Cell::new(false);
    let heights = |layer: CopperLayer| -> (f64, f64) {
        match layer {
            CopperLayer::Front => (top, bottom),
            CopperLayer::Back => (under, under_top),
            CopperLayer::Inner(n) => inner_heights(n),
        }
    };
    // Is this layer built? An inner layer is not when the copper is an overlay.
    let wanted = |layer: CopperLayer| -> bool {
        let skip = matches!(layer, CopperLayer::Inner(_)) && !modelled;
        if skip {
            inner_skipped.set(true);
        }
        !skip
    };
    // Pads are never counted by `wanted`: a board whose only inner copper is its through-hole
    // pads (on `*.Cu`) still has inner copper to report as left out.
    if !modelled
        && board
            .footprints
            .iter()
            .flat_map(|footprint| footprint.pads.iter())
            .any(|pad| board.inner_layers.iter().any(|(n, _)| pad_on_inner(pad, *n)))
    {
        inner_skipped.set(true);
    }
    let mut items = 0usize;
    let mut too_many = false;
    let mut add = |plate: &mut Plate, f: &dyn Fn(&mut Plate)| {
        if items >= limit {
            too_many = true;
            return;
        }
        items += 1;
        f(plate);
    };
    // A routed trace is one item, however many legs KiCad stores it in; it stops at every pad and
    // via, whose own copper takes over from its edge, and keeps clear of a hole that has no copper
    // round it on that side.
    let drills = drill_outlines(board);
    let (pad_front, pad_back) = pad_outlines(board);
    let (via_front, via_back) = via_outlines(board);
    let (cut_front, bare_front) = cut_lists(&pad_front, &via_front, &drills);
    let (cut_back, bare_back) = cut_lists(&pad_back, &via_back, &drills);
    // A trace on an inner layer stops at that layer's pads and keeps clear of every drilled hole.
    let cut_inner: HashMap<u32, (Vec<Vec<[f64; 2]>>, Vec<Vec<[f64; 2]>>)> = if modelled {
        board.inner_layers.iter().map(|(n, _)| (*n, cut_lists(&inner_pad_outlines(board, *n), &[], &drills))).collect()
    } else {
        HashMap::new()
    };
    let no_cut: (Vec<Vec<[f64; 2]>>, Vec<Vec<[f64; 2]>>) = (Vec::new(), Vec::new());
    for (layer, width, points) in track_polylines(&board.tracks) {
        if !wanted(layer) {
            continue;
        }
        let (z0, z1) = heights(layer);
        let plate = plate_of(layer, &mut front, &mut back, &mut inner);
        let (copper, bare) = match layer {
            CopperLayer::Front => (&cut_front, &bare_front),
            CopperLayer::Back => (&cut_back, &bare_back),
            CopperLayer::Inner(n) => {
                let cut = cut_inner.get(&n).unwrap_or(&no_cut);
                (&cut.0, &cut.1)
            }
        };
        for run in trim_around_drills(&points, width, bare, copper) {
            // The trace's own ends are round; where a pad or a hole cut it, it stops square at
            // the cut (#26652).
            // An end that only touches a pad's or a via's edge isn't cut, so it is checked here: a
            // round end there would cover the pad's own plate and could reach its drill.
            let half = width * 0.5;
            let own_end = |end: Option<&[f64; 2]>, of_points: Option<&[f64; 2]>| {
                end.is_some_and(|end| end_is_clear(*end, half, copper, &drills)) && end == of_points
            };
            let caps = [own_end(run.first(), points.first()), own_end(run.last(), points.last())];
            add(plate, &|p| p.add_track(&run, width, false, Some(caps), z0, z1));
        }
    }
    // The board and its drills, for the pads and barrels cut along its edge.
    let cutter = BoardCutter::new(board);
    for via in &board.vias {
        let center = [via.at[0], -via.at[1]];
        let radius = via.size * 0.5;
        // A ring round a hole through the board; a disc where the via ends inside it. Where the
        // mask leaves it open, it is bare plating, as a pad is.
        let hole = if via_drill(via).is_some() { via.drill * 0.5 } else { 0.0 };
        let [on_front, on_back] = via.faces();
        // Modelled copper through a hole also lines it, from one face of the board to the other.
        if mode == KicadCopper::Mesh && drilled && hole > 0.0 {
            // At the board's edge or a cutout's, only the part on the board, and where another hole
            // runs into it, open to that one, as a pad's.
            match via_drill(via)
                .filter(|drill| barrel_reaches_an_outline(&board.outlines, drill) || cutter.has_neighbour(drill))
                .map(|drill| cutter.barrel_at(&drill, &board.outlines))
            {
                Some(Some(pieces)) => pieces.iter().for_each(|piece| add(&mut barrels, &|p| p.add_region(piece, 0.0, thickness))),
                Some(None) => warnings
                    .push(format!("the barrel of the via at ({:.3}, {:.3}) mm could not be cut to the board: it is left out", center[0], -center[1])),
                None => add(&mut barrels, &|p| p.add_ring(center, hole, hole - PLATING_THICKNESS, 0.0, thickness)),
            }
        }
        // Where another hole runs into its own, the ring is open there too.
        let open = via_drill(via)
            .filter(|drill| cutter.has_neighbour(drill))
            .and_then(|_| cutter.pad(Loop2::circle(Vec2::new(center[0], center[1]), radius)));
        let ring = |p: &mut Plate, z0: f64, z1: f64| match &open {
            Some(pieces) => pieces.iter().for_each(|piece| p.add_region(piece, z0, z1)),
            None => p.add_ring(center, radius, hole, z0, z1),
        };
        if on_front {
            let (plate, z1) = if via.tented[0] { (&mut front, bottom) } else { (&mut front_pads, bottom + PAD_PROUD) };
            add(plate, &|p| ring(p, top, z1));
        }
        if on_back {
            let (plate, z0) = if via.tented[1] { (&mut back, under) } else { (&mut back_pads, under - PAD_PROUD) };
            add(plate, &|p| ring(p, z0, under_top));
        }
    }
    for zone in &board.zones {
        let contours: Vec<Loop2> = zone
            .contours
            .iter()
            .filter_map(|c| {
                let points: Vec<Vec2> = c.iter().map(|p| Vec2::new(p[0], -p[1])).collect();
                (points.len() >= 3).then(|| Loop2::polygon(&points))
            })
            .collect();
        if contours.is_empty() {
            continue;
        }
        let Some(layer) = copper_layer(&zone.layer).filter(|layer| wanted(*layer)) else { continue };
        let regions = regions_from_loops(contours, Some(&board.drills));
        let (z0, z1) = heights(layer);
        let plate = plate_of(layer, &mut front, &mut back, &mut inner);
        if surface {
            if !surface_regions(plate, &regions, z0, z1) {
                warnings.push(format!("a copper zone on {} could not be built", zone.layer));
            }
        } else {
            // Held with the layer's other copper, so the pour and what sits in it are united into
            // one surface when the plate is sealed.
            for region in &regions {
                plate.add_region(region, z0, z1);
            }
        }
    }
    for footprint in &board.footprints {
        let transform = footprint_world(footprint);
        for pad in &footprint.pads {
            let on_front = pad.layers.iter().any(|l| l == "F.Cu" || l == "*.Cu" || l == "F&B.Cu");
            let on_back = pad.layers.iter().any(|l| l == "B.Cu" || l == "*.Cu" || l == "F&B.Cu");
            let on_inner: Vec<u32> =
                if modelled { board.inner_layers.iter().map(|(n, _)| *n).filter(|n| pad_on_inner(pad, *n)).collect() } else { Vec::new() };
            if !on_front && !on_back && on_inner.is_empty() {
                continue;
            }
            // A pad whose hole reaches the board's edge or a cutout (a castellated pad) is cut
            // where the board is: the router that cuts the half-hole cuts its copper too. So is one
            // whose hole another runs into, which opens its copper as well.
            let cut_to_board =
                pad_drill(&transform, pad).is_some_and(|drill| reaches_an_outline(&board.outlines, &drill) || cutter.has_neighbour(&drill));
            let loops = pad_loops(pad);
            for loop_ in loops {
                let points: Vec<[f64; 2]> = loop_.iter().map(|p| apply2(&transform, p[0], p[1])).collect();
                // Its arcs stay arcs for the cut: a round pad is a few segments, not 128.
                let on_board = if cut_to_board {
                    mask_pad_loop(pad, &transform).or_else(|| clean_loop(&points)).and_then(|outer| cutter.pad(outer))
                } else {
                    None
                };
                let Some(pieces) = on_board else {
                    let holes = clean_loop(&points).map(|outer| pad_holes(&outer, &points, &board.drills)).unwrap_or_default();
                    if on_front {
                        let exposed = mask_open(pad, "F.Mask");
                        let plate = if exposed { &mut front_pads } else { &mut front };
                        let (z0, z1) = if exposed { (top, bottom + PAD_PROUD) } else { (top, bottom) };
                        add(plate, &|p| p.add_pad(&points, &holes, z0, z1));
                    }
                    if on_back {
                        let exposed = mask_open(pad, "B.Mask");
                        let plate = if exposed { &mut back_pads } else { &mut back };
                        let (z0, z1) = if exposed { (under - PAD_PROUD, under_top) } else { (under, under_top) };
                        add(plate, &|p| p.add_pad(&points, &holes, z0, z1));
                    }
                    for n in &on_inner {
                        let (z0, z1) = heights(CopperLayer::Inner(*n));
                        add(inner.entry(*n).or_default(), &|p| p.add_pad(&points, &holes, z0, z1));
                    }
                    continue;
                };
                for piece in &pieces {
                    if on_front {
                        let exposed = mask_open(pad, "F.Mask");
                        let plate = if exposed { &mut front_pads } else { &mut front };
                        let (z0, z1) = if exposed { (top, bottom + PAD_PROUD) } else { (top, bottom) };
                        add(plate, &|p| p.add_region(piece, z0, z1));
                    }
                    if on_back {
                        let exposed = mask_open(pad, "B.Mask");
                        let plate = if exposed { &mut back_pads } else { &mut back };
                        let (z0, z1) = if exposed { (under - PAD_PROUD, under_top) } else { (under, under_top) };
                        add(plate, &|p| p.add_region(piece, z0, z1));
                    }
                    for n in &on_inner {
                        let (z0, z1) = heights(CopperLayer::Inner(*n));
                        add(inner.entry(*n).or_default(), &|p| p.add_region(piece, z0, z1));
                    }
                }
            }
        }
    }
    // Board graphics and the graphics of footprints (in their footprint's frame) on copper layers.
    let board_frame = board_to_world();
    let graphics = board
        .graphics
        .iter()
        .map(|graphic| (graphic, board_frame))
        .chain(board.footprints.iter().flat_map(|footprint| footprint.graphics.iter().map(move |graphic| (graphic, footprint_world(footprint)))));
    for (graphic, frame) in graphics {
        let Some(layer) = copper_layer(&graphic.layer).filter(|layer| wanted(*layer)) else { continue };
        let points: Vec<[f64; 2]> = graphic.points.iter().map(|p| apply2(&frame, p[0], p[1])).collect();
        let (z0, z1) = heights(layer);
        let plate = plate_of(layer, &mut front, &mut back, &mut inner);
        if graphic.filled && points.len() >= 3 {
            add(plate, &|p| p.add_loop(&points, z0, z1));
        } else {
            // A width of 0 is KiCad's default line, as on the silkscreen.
            let width = if graphic.width > 0.0 { graphic.width } else { 0.15 };
            add(plate, &|p| p.add_track(&points, width, graphic.closed, None, z0, z1));
        }
    }
    let mut text_failed = false;
    {
        let mut one = |text: &KicadText, origin: Vec2, angle: f64| {
            let Some(layer) = copper_layer(&text.layer).filter(|layer| wanted(*layer)) else { return };
            let plate = plate_of(layer, &mut front, &mut back, &mut inner);
            let failed = std::cell::Cell::new(false);
            let (z0, z1) = heights(layer);
            add(plate, &|p| failed.set(failed.get() || !add_text_plate(p, text, origin, angle, z0, z1)));
            if failed.get() {
                text_failed = true;
            }
        };
        let board_frame = board_to_world();
        for text in &board.texts {
            let origin = apply2(&board_frame, text.at[0], text.at[1]);
            one(text, Vec2::new(origin[0], origin[1]), text.at[2].to_radians());
        }
        for footprint in &board.footprints {
            let frame = footprint_world(footprint);
            for text in &footprint.texts {
                let origin = apply2(&frame, text.at[0], text.at[1]);
                one(text, Vec2::new(origin[0], origin[1]), footprint_text_angle(text).to_radians());
            }
        }
    }
    // Modelled copper also lines every plated pad hole that is drilled, as it does a via's: a hole
    // the import leaves out has no drill by now (see `keep_holes`), and an unplated one has no
    // copper on its wall. A hole that reaches the board's edge or a cutout (a castellated pad) is
    // open on one side: its barrel is the part of the tube on the board, the half-barrel that
    // lines the notch.
    if mode == KicadCopper::Mesh && drilled {
        for footprint in &board.footprints {
            let transform = footprint_world(footprint);
            for drill in footprint.pads.iter().filter_map(|pad| pad_drill(&transform, pad)).filter(|drill| drill.plated) {
                match cutter.barrel_at(&drill, &board.outlines) {
                    Some(pieces) => {
                        for piece in &pieces {
                            add(&mut pad_barrels, &|p| p.add_region(piece, 0.0, thickness));
                        }
                    }
                    None => warnings.push(format!(
                        "the barrel of the plated hole at ({:.3}, {:.3}) mm could not be cut to the board: it is left out",
                        drill.center[0], -drill.center[1]
                    )),
                }
            }
        }
    }
    if text_failed {
        warnings.push("some copper text could not be built".into());
    }
    if too_many {
        warnings.push("additional copper items were skipped".into());
    }
    let masked = masked_copper_color(board.color);
    let mut out: Vec<(Plate, String, [f32; 3])> = Vec::new();
    if !front.is_empty() {
        out.push((front, "Copper F.Cu".to_string(), masked));
    }
    if !back.is_empty() {
        out.push((back, "Copper B.Cu".to_string(), masked));
    }
    if !front_pads.is_empty() {
        out.push((front_pads, "Copper F.Cu pads".to_string(), finish_color(board.copper_finish.as_deref())));
    }
    if !back_pads.is_empty() {
        out.push((back_pads, "Copper B.Cu pads".to_string(), finish_color(board.copper_finish.as_deref())));
    }
    // Inner copper and the barrels have no solder mask over them: they keep the foil's own colour.
    if !barrels.is_empty() {
        out.push((barrels, "Copper vias".to_string(), COPPER_COLOR));
    }
    if !pad_barrels.is_empty() {
        out.push((pad_barrels, "Copper pad barrels".to_string(), finish_color(board.copper_finish.as_deref())));
    }
    for (n, plate) in inner {
        if !plate.is_empty() {
            out.push((plate, format!("Copper In{n}.Cu"), COPPER_COLOR));
        }
    }
    if mode == KicadCopper::Mesh && !board.unread_copper_thicknesses.is_empty() {
        warnings.push(format!(
            "the stackup gives {} a copper thickness that cannot be used, so it is 0.035 mm",
            board.unread_copper_thicknesses.join(", ")
        ));
    }
    if inner_skipped.get() {
        warnings.push(if thin {
            "the inner copper layers are left out: they do not fit in the board's thickness, one beside the next".into()
        } else {
            "the inner copper layers are left out: they come in only with copper modelled".into()
        });
    }
    out
}

/// The plate a copper layer is drawn on.
fn plate_of<'a>(layer: CopperLayer, front: &'a mut Plate, back: &'a mut Plate, inner: &'a mut BTreeMap<u32, Plate>) -> &'a mut Plate {
    match layer {
        CopperLayer::Front => front,
        CopperLayer::Back => back,
        CopperLayer::Inner(n) => inner.entry(n).or_default(),
    }
}

/// Is this pad's copper on inner layer `n`: named on it, or on every copper layer (`*.Cu`)?
fn pad_on_inner(pad: &KicadPad, n: u32) -> bool {
    let name = format!("In{n}.Cu");
    pad.layers.iter().any(|l| *l == name || l == "*.Cu")
}

/// The copper of every pad on inner layer `n`, in the board frame.
fn inner_pad_outlines(board: &KicadBoard, n: u32) -> Vec<Vec<[f64; 2]>> {
    let mut outlines = Vec::new();
    for footprint in &board.footprints {
        let transform = footprint_world(footprint);
        for pad in footprint.pads.iter().filter(|pad| pad_on_inner(pad, n)) {
            for loop_ in pad_loops(pad) {
                let moved: Vec<[f64; 2]> = loop_.iter().map(|p| apply2(&transform, p[0], p[1])).collect();
                if moved.len() >= 3 {
                    outlines.push(moved);
                }
            }
        }
    }
    outlines
}

/// How far copper in a mask opening stands above the masked copper (mm). They are the same foil
/// in reality, but two coplanar faces in different colours (the masked trace and the bare pad it
/// runs into) fight for the pixel; this keeps the bare pad on top.
const PAD_PROUD: f64 = 0.005;
/// How far (mm) the outer face of the solder mask sits beyond the outer copper, measured on our
/// CC0 board exports from KiCad 10.0.8, whatever the mask thickness.
const MASK_GAP: f64 = 0.015;
/// The mask thickness (mm) used when the stackup does not give one.
const MASK_DEPTH_DEFAULT: f64 = 0.01;
/// A 1 nm nudge (mm) that keeps two coplanar faces of different colors apart, so they do not
/// fight for the same pixel.
const COPLANAR_NUDGE: f64 = 1e-6;

/// Copper where the solder mask is opened (a pad) with a gold finish (see [`finish_color`]).
const PAD_COLOR: [f32; 3] = [0.84, 0.69, 0.24];

/// The copper foil's own colour, seen through the solder mask.
const COPPER_COLOR: [f32; 3] = [0.72, 0.45, 0.20];

/// A tin, silver or nickel finish (solder levelling, immersion tin, silver or nickel): a silver grey.
const TIN_COLOR: [f32; 3] = [0.75, 0.75, 0.73];

/// The colour of copper in a mask opening, by the board's surface finish as KiCad names it
/// (`copper_finish`): gold for the gold finishes (ENIG, ENEPIG, hard or immersion gold), a silver
/// grey for solder levelling (`HAL SnPb`, `HAL lead-free`) and immersion tin, silver or nickel, and
/// the copper's own colour under OSP, a clear coat. A board that names none (`None`, KiCad's
/// default) or a finish not listed here keeps gold, the colour such pads have always had.
fn finish_color(finish: Option<&str>) -> [f32; 3] {
    match finish {
        Some("HAL SnPb" | "HAL lead-free" | "Immersion tin" | "Immersion silver" | "Immersion nickel") => TIN_COLOR,
        Some("OSP" | "HT_OSP") => COPPER_COLOR,
        _ => PAD_COLOR,
    }
}

/// Copper seen through the solder mask: the board's own colour, warmed a little by the copper's,
/// as mask-covered traces look on a real board. The mask itself is not modelled (it is thin and
/// covers everything but its openings): its look comes from this colour.
fn masked_copper_color(board_color: [f32; 3]) -> [f32; 3] {
    let mix = |board: f32, copper: f32| (board * 0.8 + copper * 0.2).clamp(0.0, 1.0);
    [mix(board_color[0], COPPER_COLOR[0]), mix(board_color[1], COPPER_COLOR[1]), mix(board_color[2], COPPER_COLOR[2])]
}

/// Is this side's solder mask opened over `pad` (its copper is bare metal)?
fn mask_open(pad: &KicadPad, layer: &str) -> bool {
    pad.layers.iter().any(|l| l == layer || l == "*.Mask")
}

/// Front and back mask coats. The outer surface follows our measured KiCad STEP face;
/// the file's mask thickness sets the depth of the closed coat toward the board.
fn solder_mask_meshes(board: &KicadBoard, thickness: f64, warnings: &mut Vec<String>) -> Vec<(Plate, &'static str)> {
    let mut out = Vec::new();
    let mut skipped_groups = 0usize;
    if board.mask_min_width {
        warnings.push("solder_mask_min_width is not applied: its effect has not been established by our measurements".into());
    }
    let base = match outline_loops(board) {
        Ok(loops) => regions_from_loops_noted(loops, Some(&board.drills), warnings),
        Err(error) => {
            warnings.push(format!("solder mask could not be built: {error}"));
            return out;
        }
    };
    for (side, layer) in ["F.Mask", "B.Mask"].into_iter().enumerate() {
        match solder_mask_regions(board, &base, side, layer) {
            Ok((regions, skipped)) => {
                skipped_groups = skipped_groups.saturating_add(skipped);
                // KiCad's measured face is 0.015 mm beyond the copper. A depth equal to
                // that gap must not leave a differently coloured face on the copper face.
                let depth = board.mask_thickness.get(side).copied().unwrap_or(MASK_DEPTH_DEFAULT);
                let separation = if (depth - MASK_GAP).abs() < 1e-9 || (depth - (MASK_GAP - PAD_PROUD)).abs() < 1e-9 { COPLANAR_NUDGE } else { 0.0 };
                let outer = if side == 0 {
                    thickness + foil_thickness(board, CopperLayer::Front) + MASK_GAP + separation
                } else {
                    -foil_thickness(board, CopperLayer::Back) - MASK_GAP - separation
                };
                let (z0, z1) = if side == 0 { (outer - depth, outer) } else { (outer, outer + depth) };
                let mut plate = Plate::default();
                for mut region in regions {
                    // Boolean operands stay analytic. Only the final display mesh uses the
                    // same curve tolerance as the copper outline path.
                    region.outer = Loop2::polygon(&region.outer.polyline(CURVE_TOLERANCE));
                    for hole in &mut region.holes {
                        *hole = Loop2::polygon(&hole.polyline(CURVE_TOLERANCE));
                    }
                    plate.add_region(&region, z0, z1);
                }
                out.push((plate, layer));
            }
            Err(error) => warnings.push(format!("solder mask {layer} could not be built: {error}")),
        }
    }
    if skipped_groups > 0 {
        warnings.push(format!("solder mask: {skipped_groups} opening groups could not be built and were omitted"));
    }
    out
}

fn solder_mask_regions(board: &KicadBoard, base: &[Region2], side: usize, layer: &str) -> Result<(Vec<Region2>, usize)> {
    let mut openings = Vec::new();
    for footprint in &board.footprints {
        let transform = footprint_world(footprint);
        for pad in &footprint.pads {
            if openings.len() >= MAX_COPPER_ITEMS {
                return Err(IoError::Invalid("too many solder-mask openings".into()));
            }
            if !mask_open(pad, layer) {
                continue;
            }
            if let Some(outer) = mask_pad_loop(pad, &transform) {
                let region = Region2 { outer, holes: Vec::new() };
                openings.extend(
                    solidcraft_kernel::offset_planar_regions(&[region], pad.solder_mask_margin.unwrap_or(board.mask_margin))
                        .map_err(|e| IoError::Invalid(e.to_string()))?,
                );
            }
        }
    }
    for via in &board.vias {
        if via.faces().get(side).copied().unwrap_or(false)
            && !via.tented.get(side).copied().unwrap_or(true)
            && let Some(region) = via_region(apply2(&board_to_world(), via.at[0], via.at[1]), via.size * 0.5, 0.0)
        {
            openings.extend(solidcraft_kernel::offset_planar_regions(&[region], board.mask_margin).map_err(|e| IoError::Invalid(e.to_string()))?);
        }
    }
    let mut graphics = |strokes: &[KicadStroke], transform: &Mat| -> Result<()> {
        for stroke in strokes.iter().filter(|s| s.layer == layer || s.layer == "*.Mask") {
            if openings.len() >= MAX_COPPER_ITEMS {
                return Err(IoError::Invalid("too many solder-mask openings".into()));
            }
            let mut segments = Vec::new();
            push_stroke_segments(stroke, transform, &mut segments)?;
            let mut regions = if stroke.filled && stroke.closed {
                solidcraft_kernel::offset_planar_regions(&[Region2 { outer: Loop2 { segs: segments }.ccw(), holes: Vec::new() }], stroke.width * 0.5)
                    .map_err(|e| IoError::Invalid(e.to_string()))?
            } else if stroke.width > 0.0 {
                solidcraft_kernel::buffer_planar_path(&segments, stroke.width * 0.5).map_err(|e| IoError::Invalid(e.to_string()))?
            } else {
                Vec::new()
            };
            // These are mesh bodies. The reference export uses 64 sides for drawn rings
            // and 35 steps per semicircle for stroked arcs; preserve that display sampling.
            let sides = match stroke.circular.as_deref() {
                Some([_, _]) if !stroke.filled => Some(64),
                Some([_, _, _]) if !stroke.filled => Some(70),
                _ => None,
            };
            if let Some(sides) = sides {
                for region in &mut regions {
                    region.outer = cad_geom::buffer::faceted_loop(&region.outer, sides)
                        .map_err(|_| IoError::Invalid("solder-mask curve could not be sampled".into()))?;
                    for hole in &mut region.holes {
                        *hole = cad_geom::buffer::faceted_loop(hole, sides)
                            .map_err(|_| IoError::Invalid("solder-mask curve could not be sampled".into()))?;
                    }
                }
            }
            openings.extend(regions);
        }
        Ok(())
    };
    graphics(&board.graphics, &board_to_world())?;
    for footprint in &board.footprints {
        graphics(&footprint.graphics, &footprint_world(footprint))?;
    }
    if openings.len() > MAX_COPPER_ITEMS {
        return Err(IoError::Invalid("too many solder-mask openings".into()));
    }
    solidcraft_kernel::subtract_planar_openings(base, &openings).map_err(|e| IoError::Invalid(e.to_string()))
}

/// Front and back silkscreen plates.
fn silkscreen_meshes(board: &KicadBoard, thickness: f64, mask: bool, warnings: &mut Vec<String>) -> Vec<(Plate, &'static str)> {
    let mut front = Plate::default();
    let mut back = Plate::default();
    let surface = |layer| if mask { foil_thickness(board, layer) + MASK_GAP + COPLANAR_NUDGE } else { 0.0 };
    let (front_surface, back_surface) = (surface(CopperLayer::Front), surface(CopperLayer::Back));
    let (top, top_end) = (thickness + front_surface + 0.001, thickness + front_surface + 0.001 + SILK_THICKNESS);
    let (bottom, bottom_end) = (-back_surface - 0.001 - SILK_THICKNESS, -back_surface - 0.001);
    let mut items = 0usize;
    let mut too_many = false;
    let mut add = |plate: &mut Plate, f: &dyn Fn(&mut Plate)| {
        if items >= MAX_SILK_ITEMS {
            too_many = true;
            return;
        }
        items += 1;
        f(plate);
    };
    let mut one = |stroke: &KicadStroke, transform: &Mat| {
        let points: Vec<[f64; 2]> = stroke.points.iter().map(|p| apply2(transform, p[0], p[1])).collect();
        let front_side = stroke.layer == "F.SilkS";
        let (z0, z1) = if front_side { (top, top_end) } else { (bottom, bottom_end) };
        let plate = if front_side { &mut front } else { &mut back };
        if stroke.filled && points.len() >= 3 {
            add(plate, &|p| p.add_loop(&points, z0, z1));
        } else {
            let width = if stroke.width > 0.0 { stroke.width } else { 0.15 };
            add(plate, &|p| p.add_track(&points, width, stroke.closed, None, z0, z1));
        }
    };
    for graphic in &board.graphics {
        if is_silk(&graphic.layer) {
            one(graphic, &board_to_world());
        }
    }
    for footprint in &board.footprints {
        let transform = footprint_world(footprint);
        for graphic in &footprint.graphics {
            if is_silk(&graphic.layer) {
                one(graphic, &transform);
            }
        }
    }
    let mut text_failed = false;
    {
        let mut text_one = |text: &KicadText, origin: Vec2, angle: f64| {
            if !is_silk(&text.layer) {
                return;
            }
            let front_side = text.layer == "F.SilkS";
            let (z0, z1) = if front_side { (top, top_end) } else { (bottom, bottom_end) };
            let plate = if front_side { &mut front } else { &mut back };
            let failed = std::cell::Cell::new(false);
            add(plate, &|p| failed.set(failed.get() || !add_text_plate(p, text, origin, angle, z0, z1)));
            if failed.get() {
                text_failed = true;
            }
        };
        let board_frame = board_to_world();
        for text in &board.texts {
            let origin = apply2(&board_frame, text.at[0], text.at[1]);
            text_one(text, Vec2::new(origin[0], origin[1]), text.at[2].to_radians());
        }
        for footprint in &board.footprints {
            let frame = footprint_world(footprint);
            for text in &footprint.texts {
                let origin = apply2(&frame, text.at[0], text.at[1]);
                text_one(text, Vec2::new(origin[0], origin[1]), footprint_text_angle(text).to_radians());
            }
        }
    }
    if text_failed {
        warnings.push("some silkscreen text could not be built".into());
    }
    if too_many {
        warnings.push("additional silkscreen items were skipped".into());
    }
    let mut out = Vec::new();
    if !front.is_empty() {
        out.push((front, "F.SilkS"));
    }
    if !back.is_empty() {
        out.push((back, "B.SilkS"));
    }
    out
}

/// Mask outlines, and the outlines of pads cut along the board's edge, retain circular arcs
/// through placement, margins and booleans. Other copper keeps its existing outline path; the
/// plate samples these curves only when making the final mesh.
fn mask_pad_loop(pad: &KicadPad, transform: &Mat) -> Option<Loop2> {
    let shape = pad.shape.to_ascii_lowercase();
    let height = if shape == "circle" { pad.size[0] } else { pad.size[1] };
    let ratio = match shape.as_str() {
        "circle" | "oval" => 0.5,
        "roundrect" => pad.roundrect_ratio,
        _ => 0.0,
    };
    let local = cad_geom::buffer::rounded_rectangle_relative(pad.size[0], height, ratio).ok()?;
    let placement = Rigid2::shifted(Vec2::new(pad.offset[0], pad.offset[1]))
        .then(&Rigid2::turn(-pad.at[2].to_radians()))
        .then_shift(Vec2::new(pad.at[0], pad.at[1]));
    Some(placed_loop(&placement.loop2(&local), transform).ccw())
}

/// The outline(s) of a pad, in its footprint frame.
fn pad_loops(pad: &KicadPad) -> Vec<Vec<[f64; 2]>> {
    let sx = pad.size[0].abs();
    let sy = pad.size[1].abs();
    if !(sx.is_finite() && sy.is_finite() && sx > 0.0 && sy > 0.0) {
        return Vec::new();
    }
    let shape = pad.shape.to_ascii_lowercase();
    let mut points: Vec<[f64; 2]> = match shape.as_str() {
        "circle" => {
            let r = sx * 0.5;
            let n = ((std::f64::consts::TAU * r / CURVE_TOLERANCE).ceil() as usize).clamp(8, 128);
            (0..n)
                .map(|i| {
                    let a = std::f64::consts::TAU * i as f64 / n as f64;
                    [r * a.det_cos(), r * a.det_sin()]
                })
                .collect()
        }
        "oval" => oval_points(sx, sy),
        "roundrect" => rounded_rect_points(sx, sy, (pad.roundrect_ratio.clamp(0.0, 0.5)) * sx.min(sy)),
        _ => vec![[-sx * 0.5, -sy * 0.5], [sx * 0.5, -sy * 0.5], [sx * 0.5, sy * 0.5], [-sx * 0.5, sy * 0.5]],
    };
    for p in &mut points {
        // The copper's offset from the hole is in the pad's frame, so it turns with the pad.
        let [x, y] = turn_in_pad(pad, p[0] + pad.offset[0], p[1] + pad.offset[1]);
        p[0] = x + pad.at[0];
        p[1] = y + pad.at[1];
    }
    vec![points]
}

/// A vector in the pad's own frame turned by the pad's rotation, into the footprint frame (KiCad's
/// Y down, where a positive rotation turns anticlockwise as the board is seen).
fn turn_in_pad(pad: &KicadPad, x: f64, y: f64) -> [f64; 2] {
    let (s, c) = pad.at[2].to_radians().det_sin_cos();
    [c * x + s * y, -s * x + c * y]
}

/// The pad's own X axis in the footprint frame.
fn pad_axis(pad: &KicadPad) -> [f64; 2] {
    turn_in_pad(pad, 1.0, 0.0)
}

/// A via's copper in the board frame: a disc, or a ring when the via is drilled.
fn via_region(center: [f64; 2], radius: f64, hole: f64) -> Option<Region2> {
    if !(center.iter().all(|coordinate| coordinate.is_finite()) && radius.is_finite() && radius > 1e-9) {
        return None;
    }
    let center = Vec2::new(center[0], center[1]);
    let outer = Loop2::circle(center, radius);
    let holes = if hole.is_finite() && hole > 1e-9 && hole < radius { vec![Loop2::circle(center, hole).reversed()] } else { Vec::new() };
    Some(Region2 { outer, holes })
}

/// A drill's outline in the board frame, `inset` in from its wall: a circle, or a stadium for a
/// slot. None for a drill that cannot be read, or that has nothing left inside the inset.
fn drill_region(drill: &KicadDrill, inset: f64) -> Option<Region2> {
    let size = drill.size.map(|side| side.abs() - 2.0 * inset);
    let readable = drill.center.iter().chain(&size).all(|value| value.is_finite()) && drill.angle.is_finite();
    if !readable || size[0].min(size[1]) <= 1e-6 || size[0].max(size[1]) > MAX_NUMBER {
        return None;
    }
    let center = Vec2::new(drill.center[0], drill.center[1]);
    let outer = if (size[0] - size[1]).abs() <= 1e-6 {
        Loop2::circle_from(center, size[0] * 0.5, 0.0)
    } else {
        slot_loop(center, size[0], size[1], drill.angle)
    };
    Some(Region2 { outer, holes: Vec::new() })
}

/// A box, its lower and upper corners.
type Box2 = (Vec2, Vec2);

fn boxes_meet(a: Box2, b: Box2) -> bool {
    a.0.x <= b.1.x && b.0.x <= a.1.x && a.0.y <= b.1.y && b.0.y <= a.1.y
}

/// The box round two boxes.
fn box_around(a: Box2, b: Box2) -> Box2 {
    let both = Aabb2 { min: a.0, max: a.1 }.union(&Aabb2 { min: b.0, max: b.1 });
    (both.min, both.max)
}

/// The board as copper is cut to it: its regions with their cutouts, without the drills (but for
/// an island the drills take away whole, which is not there), and the drills by themselves, each
/// with a box so that a cut only sees what is near it. The cuts are the kernel's exact planar
/// booleans.
struct BoardCutter {
    /// A region, its outline's box and its cutouts' (None: a box that cannot be told, always near).
    regions: Vec<(Region2, Option<Box2>, Vec<Option<Box2>>)>,
    /// The drills in order of X, and the longest reach of any from its centre.
    drills: Vec<KicadDrill>,
    reach: f64,
}

impl BoardCutter {
    fn new(board: &KicadBoard) -> Self {
        let regions = outline_loops(board).map(|loops| regions_from_loops(loops, None)).unwrap_or_default();
        Self::from_regions(regions, &board.drills)
    }

    fn from_regions(regions: Vec<Region2>, drills: &[KicadDrill]) -> Self {
        let regions = regions
            .into_iter()
            .map(|region| {
                let holes = region.holes.iter().map(loop_frame).collect();
                (region.clone(), loop_frame(&region.outer), holes)
            })
            .collect();
        let mut drills: Vec<KicadDrill> = drills.iter().filter(|drill| drill_region(drill, 0.0).is_some()).cloned().collect();
        drills.sort_by(|a, b| a.center[0].total_cmp(&b.center[0]));
        let reach = drills.iter().map(|drill| drill.size[0].abs().max(drill.size[1].abs()) * 0.5).fold(0.0, f64::max);
        let mut cutter = Self { regions, drills, reach };
        let gone: Vec<bool> = cutter.regions.iter().map(|(region, frame, _)| cutter.is_drilled_away(region, *frame)).collect();
        let mut at = gone.into_iter();
        cutter.regions.retain(|_| !at.next().unwrap_or(false));
        cutter
    }

    /// Is `region` an island in a cutout that its drills leave nothing of? No copper stands where
    /// it was.
    fn is_drilled_away(&self, region: &Region2, frame: Option<Box2>) -> bool {
        let Some(frame) = frame else { return false };
        // Drills that together are smaller than the island cannot cover it, which settles every
        // real board without a cut.
        let covered: f64 = self.drills_near(frame).map(|drill| (drill.size[0] * drill.size[1]).abs()).sum();
        let area = region.area();
        if covered < area {
            return false;
        }
        let Some(corner) = region.outer.polyline(CURVE_TOLERANCE).first().copied() else { return false };
        if !self.regions.iter().any(|(other, _, _)| other.holes.iter().any(|cutout| cutout.contains(corner))) {
            return false;
        }
        let mut left = vec![region.clone()];
        for drill in self.drills_near(frame) {
            let cut = drill_region(drill, 0.0).and_then(|drill| planar_cut(&left, &[drill], solidcraft_kernel::BoolOp::Cut));
            let Some(cut) = cut else { return false };
            left = cut;
            if left.is_empty() {
                return true;
            }
        }
        false
    }

    /// The drills whose own box meets `near`.
    fn drills_near(&self, near: Box2) -> impl Iterator<Item = &KicadDrill> {
        let from = self.drills.partition_point(|drill| drill.center[0] < near.0.x - self.reach);
        let last = near.1.x + self.reach;
        self.drills.iter().skip(from).take_while(move |drill| drill.center[0] <= last).filter(move |drill| boxes_meet(near, drill_box(drill)))
    }

    /// The part of `shape`, which lies in the box `near`, on the board. None when the cut fails.
    fn on_board(&self, shape: &[Region2], near: Box2) -> Option<Vec<Region2>> {
        let meets = |frame: &Option<Box2>| frame.is_none_or(|frame| boxes_meet(near, frame));
        let mut out = Vec::new();
        for (region, frame, holes) in &self.regions {
            if shape.is_empty() || !meets(frame) {
                continue;
            }
            let holes = region.holes.iter().zip(holes).filter(|(_, frame)| meets(frame)).map(|(hole, _)| hole.clone()).collect();
            let region = Region2 { outer: region.outer.clone(), holes };
            out.extend(planar_cut(shape, &[region], solidcraft_kernel::BoolOp::Intersect)?);
        }
        Some(out)
    }

    /// The copper of a pad on the board: its outline without the drills it covers, inside the
    /// board's edge and outside its cutouts. None when a cut fails, so the caller keeps the whole
    /// pad.
    fn pad(&self, outer: Loop2) -> Option<Vec<Region2>> {
        let outer = outer.ccw();
        let near = loop_frame(&outer)?;
        let mut copper = vec![Region2 { outer, holes: Vec::new() }];
        for drill in self.drills_near(near) {
            copper = planar_cut(&copper, &[drill_region(drill, 0.0)?], solidcraft_kernel::BoolOp::Cut)?;
        }
        self.on_board(&copper, near)
    }

    /// Could another hole run into this drill's: do their boxes meet?
    fn has_neighbour(&self, drill: &KicadDrill) -> bool {
        self.drills_near(drill_box(drill)).any(|other| !is_same_hole(drill, other) || other.plated != drill.plated)
    }

    /// The barrel of a plated hole (see [`Self::barrel`]), cut to the board where the drill comes to
    /// one of its `outlines`. One that is only near an edge stays whole when the kernel refuses the
    /// cut.
    fn barrel_at(&self, drill: &KicadDrill, outlines: &[Vec<[f64; 2]>]) -> Option<Vec<Region2>> {
        let cut = self.barrel(drill, barrel_reaches_an_outline(outlines, drill));
        if cut.is_none() && !reaches_an_outline(outlines, drill) { self.barrel(drill, false) } else { cut }
    }

    /// The barrel of a plated hole: the drill's outline around the opening its plating leaves, one
    /// wall in on every side. Where other holes run into it, their openings are open there too.
    /// At the board's `edge` or a cutout's (a castellated pad) it is the part of the tube on the
    /// board, which lines the notch the hole leaves. Empty for a drill that is not cut from the
    /// board (see [`region_takes_drill`]), that cannot be read, or that its plating would fill;
    /// None when a cut fails.
    fn barrel(&self, drill: &KicadDrill, edge: bool) -> Option<Vec<Region2>> {
        let center = Vec2::new(drill.center[0], drill.center[1]);
        let (Some(outer), Some(opening)) = (drill_region(drill, 0.0), drill_region(drill, PLATING_THICKNESS)) else { return Some(Vec::new()) };
        let on_board = self.regions.iter().any(|(region, _, _)| region_takes_drill(region, region.holes.len(), center));
        if !on_board {
            if !self.regions.iter().any(|(region, _, _)| region.holes.iter().any(|cutout| cutout.contains(center))) {
                return Some(Vec::new());
            }
            // Centred in a cutout, it is cut from what it reaches of the board and of an island in
            // the cutout. Where the kernel refuses that cut, its barrel cannot be told.
            let reach = drill_reach(drill);
            let refused = |(region, _, boxes): &(Region2, Option<Box2>, Vec<Option<Box2>>)| {
                matches!(cut_at_cutouts(region, boxes, &outer.outer, center, reach, true), CutoutCut::Failed)
            };
            if self.regions.iter().any(refused) {
                return None;
            }
        }
        let near = drill_box(drill);
        let mut tube = vec![Region2 { outer: outer.outer, holes: vec![opening.outer.reversed()] }];
        for other in self.drills_near(near) {
            if is_same_hole(drill, other) && other.plated {
                continue;
            }
            let inset = if other.plated { PLATING_THICKNESS } else { 0.0 };
            let Some(open) = drill_region(other, inset) else { continue };
            tube = planar_cut(&tube, &[open], solidcraft_kernel::BoolOp::Cut)?;
        }
        // Around a centre in a cutout there is no board to begin with, whatever `edge` says.
        if edge || !on_board { self.on_board(&tube, near) } else { Some(tube) }
    }
}

/// Is `other` the drill itself, or another one just like it (see [`drill_key`])?
fn is_same_hole(drill: &KicadDrill, other: &KicadDrill) -> bool {
    drill_key(drill).is_some_and(|key| drill_key(other) == Some(key))
}

/// The box a drill lies in, whichever way it is turned.
fn drill_box(drill: &KicadDrill) -> Box2 {
    let reach = drill.size[0].abs().max(drill.size[1].abs()) * 0.5;
    let [x, y] = drill.center;
    (Vec2::new(x - reach, y - reach), Vec2::new(x + reach, y + reach))
}

/// The kernel's planar boolean on outlines that close within the import's own weld; None when it
/// refuses them.
fn planar_cut(a: &[Region2], b: &[Region2], op: solidcraft_kernel::BoolOp) -> Option<Vec<Region2>> {
    if a.is_empty() {
        return Some(Vec::new());
    }
    solidcraft_kernel::planar_regions_boolean(a, b, op, 1e-6).ok()
}

/// The outline of a pad's drill in the footprint frame (a circle, or a slot for an oblong drill).
fn pad_drill_points(pad: &KicadPad) -> Option<Vec<[f64; 2]>> {
    let drill = pad.drill?;
    let size = [drill[0].abs(), drill[1].abs()];
    if !(size[0].is_finite() && size[1].is_finite()) || size[0].min(size[1]) <= 1e-6 || size[0].max(size[1]) > MAX_NUMBER {
        return None;
    }
    let center = Vec2::new(pad.at[0], pad.at[1]);
    // A slot lies along the pad's own axis.
    let [ux, uy] = pad_axis(pad);
    let hole = if (size[0] - size[1]).abs() <= 1e-6 {
        Loop2::circle_from(center, size[0] * 0.5, 0.0)
    } else {
        slot_loop(center, size[0], size[1], uy.det_atan2(ux))
    };
    Some(hole.polyline(1e-3).to_vec().into_iter().map(|p| [p.x, p.y]).collect())
}

/// The holes a pad's copper opens up for: every drill of the board whose centre the pad covers.
/// A drill goes through the board, so copper over one opens up for it whether or not the pad's own
/// data names a drill there (a mounting hole whose pad carries none, say); two drills at one spot
/// leave one hole, the wider one. A drill as wide as the pad leaves it no copper (the hole wins),
/// which the region builder settles by refusing the ring.
fn pad_holes(outer: &Loop2, points: &[[f64; 2]], drills: &[KicadDrill]) -> Vec<Loop2> {
    let (mut min_x, mut min_y, mut max_x, mut max_y) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in points {
        min_x = min_x.min(p[0]);
        min_y = min_y.min(p[1]);
        max_x = max_x.max(p[0]);
        max_y = max_y.max(p[1]);
    }
    let mut widest: std::collections::BTreeMap<(i64, i64), (f64, Loop2)> = std::collections::BTreeMap::new();
    for drill in drills {
        let size = [drill.size[0].abs(), drill.size[1].abs()];
        if !(size[0].is_finite() && size[1].is_finite()) || size[0].min(size[1]) <= 1e-6 || size[0].max(size[1]) > MAX_NUMBER {
            continue;
        }
        let center = Vec2::new(drill.center[0], drill.center[1]);
        if center.x < min_x || center.x > max_x || center.y < min_y || center.y > max_y || !outer.contains(center) {
            continue;
        }
        let reach = size[0].max(size[1]) * 0.5;
        let key = ((center.x * 1000.0).round() as i64, (center.y * 1000.0).round() as i64);
        let hole = if (size[0] - size[1]).abs() <= 1e-6 {
            Loop2::circle_from(center, size[0] * 0.5, 0.0)
        } else {
            slot_loop(center, size[0], size[1], drill.angle)
        };
        match widest.get(&key) {
            Some((wider, _)) if *wider >= reach => {}
            _ => {
                widest.insert(key, (reach, hole));
            }
        }
    }
    widest.into_values().map(|(_, hole)| hole.reversed()).collect()
}

fn oval_points(sx: f64, sy: f64) -> Vec<[f64; 2]> {
    let n = 16;
    let (long, short, vertical) = if sx >= sy { (sx, sy, false) } else { (sy, sx, true) };
    let r = short * 0.5;
    let half = (long * 0.5 - r).max(0.0);
    let mut points = Vec::new();
    for i in 0..=n {
        let a = -std::f64::consts::FRAC_PI_2 + std::f64::consts::PI * i as f64 / n as f64;
        let (dx, dy) = (r * a.det_cos(), r * a.det_sin());
        points.push(if vertical { [dy, half + dx] } else { [half + dx, dy] });
    }
    for i in 0..=n {
        let a = std::f64::consts::FRAC_PI_2 + std::f64::consts::PI * i as f64 / n as f64;
        let (dx, dy) = (r * a.det_cos(), r * a.det_sin());
        points.push(if vertical { [dy, -half + dx] } else { [-half + dx, dy] });
    }
    points
}

fn rounded_rect_points(sx: f64, sy: f64, radius: f64) -> Vec<[f64; 2]> {
    let r = radius.clamp(0.0, sx.min(sy) * 0.5);
    if r <= 1e-9 {
        return vec![[-sx * 0.5, -sy * 0.5], [sx * 0.5, -sy * 0.5], [sx * 0.5, sy * 0.5], [-sx * 0.5, sy * 0.5]];
    }
    let n = 6;
    let mut points = Vec::new();
    for (cx, cy, start) in [
        (sx * 0.5 - r, -sy * 0.5 + r, -std::f64::consts::FRAC_PI_2),
        (sx * 0.5 - r, sy * 0.5 - r, 0.0),
        (-sx * 0.5 + r, sy * 0.5 - r, std::f64::consts::FRAC_PI_2),
        (-sx * 0.5 + r, -sy * 0.5 + r, std::f64::consts::PI),
    ] {
        for i in 0..=n {
            let a = start + std::f64::consts::FRAC_PI_2 * i as f64 / n as f64;
            points.push([cx + r * a.det_cos(), cy + r * a.det_sin()]);
        }
    }
    points
}

/// The board's items the import draws only in part, counted so the warning says how many.
#[derive(Default)]
struct UnmodelledText {
    /// Dimensions on a drawn layer whose lines are not drawn (their text is).
    dimension_lines: usize,
}

impl UnmodelledText {
    /// One warning counting the dimensions whose lines are not drawn, or none.
    fn warning(&self) -> Option<String> {
        let n = self.dimension_lines;
        (n > 0).then(|| {
            let (what, whose) = if n == 1 { ("dimension is", "its") } else { ("dimensions are", "their") };
            format!("{n} {what} in a form the import cannot lay out, so only {whose} text is drawn")
        })
    }
}

/// One warning for each kind of pad the import draws as a plain rectangle of its size, with how
/// many there are: a trapezoid with skewed sides, a custom pad (its own shapes are not read), or a
/// shape this import does not know.
fn approximated_pad_warnings(board: &KicadBoard) -> Vec<String> {
    let (mut trapezoid, mut custom, mut other) = (0usize, 0usize, 0usize);
    for pad in board.footprints.iter().flat_map(|f| &f.pads) {
        match pad.shape.to_ascii_lowercase().as_str() {
            "circle" | "rect" | "oval" | "roundrect" => {}
            "trapezoid" if pad.rect_delta.iter().all(|d| d.abs() < 1e-9) => {}
            "trapezoid" => trapezoid += 1,
            "custom" => custom += 1,
            _ => other += 1,
        }
    }
    let line = |n: usize, kind: &str| {
        (n > 0).then(|| {
            format!(
                "{n} {kind} pad{} drawn as a plain rectangle of {} size",
                if n == 1 { " is" } else { "s are" },
                if n == 1 { "its" } else { "their" }
            )
        })
    };
    [line(trapezoid, "trapezoid"), line(custom, "custom"), line(other, "other-shaped")].into_iter().flatten().collect()
}

fn parse_footprint(
    expr: &Expr<'_>,
    model_count: &mut usize,
    pad_count: &mut usize,
    text_count: &mut usize,
    warnings: &mut Vec<String>,
    dimension_lines: &mut usize,
    arc_points: &mut usize,
) -> std::result::Result<(KicadFootprint, Vec<(Option<KicadText>, Vec<KicadStroke>)>), String> {
    let at = field(expr, "at").ok_or_else(|| "no placement".to_string()).and_then(|e| numbers(e, 2))?;
    let mut position = [
        at.first().copied().ok_or_else(|| "no X position".to_string())?,
        at.get(1).copied().ok_or_else(|| "no Y position".to_string())?,
        at.get(2).copied().unwrap_or(0.0),
    ];
    if position.iter().any(|v| !v.is_finite() || v.abs() > MAX_NUMBER) {
        return Err("invalid placement".into());
    }
    let layer = layer_of(expr).unwrap_or_default();
    let reference = property(expr, "Reference").or_else(|| fp_text(expr, "reference")).unwrap_or_default();
    let value = property(expr, "Value").or_else(|| fp_text(expr, "value")).unwrap_or_default();
    let name = children(expr).get(1).and_then(atom).unwrap_or_default().to_string();
    let uuid = field(expr, "uuid").or_else(|| field(expr, "tstamp")).and_then(|e| children(e).get(1)).and_then(atom).unwrap_or_default().to_string();
    let mut fields: Vec<(String, String)> = Vec::new();
    for child in children(expr).iter().filter(|e| head(e) == Some("property")) {
        if let (Some(key), Some(text)) = (children(child).get(1).and_then(atom), children(child).get(2).and_then(atom))
            && fields.len() < MAX_FOOTPRINT_FIELDS
            && !fields.iter().any(|(k, _)| k == key)
        {
            fields.push((key.to_string(), text.to_string()));
        }
    }
    // Older files keep the reference and value as `fp_text`, not properties.
    for (key, text) in [("Reference", &reference), ("Value", &value)] {
        if !fields.iter().any(|(k, _)| k == key) {
            fields.push((key.to_string(), text.clone()));
        }
    }
    let mut models = Vec::new();
    let mut pads = Vec::new();
    let mut graphics = Vec::new();
    let mut dimensions = Vec::new();
    let mut texts = Vec::new();
    for child in children(expr) {
        match head(child) {
            Some("model") => {
                *model_count = model_count.saturating_add(1);
                if *model_count > MAX_MODELS {
                    return Err(format!("board has more than {MAX_MODELS} 3D models"));
                }
                match parse_model(child) {
                    Ok(model) => models.push(model),
                    Err(reason) => warnings.push(format!("skipped a 3D model: {reason}")),
                }
            }
            Some("pad") => {
                *pad_count = pad_count.saturating_add(1);
                if *pad_count > MAX_PADS {
                    return Err(format!("board has more than {MAX_PADS} pads"));
                }
                match parse_pad(child) {
                    Ok(pad) => pads.push(pad),
                    Err(reason) => warnings.push(format!("skipped a pad: {reason}")),
                }
            }
            Some(kind @ ("fp_line" | "fp_rect" | "fp_arc" | "fp_circle" | "fp_poly" | "fp_curve")) => {
                let base = kind.trim_start_matches("fp_");
                let gr = match base {
                    "line" => "gr_line",
                    "rect" => "gr_rect",
                    "arc" => "gr_arc",
                    "circle" => "gr_circle",
                    "poly" => "gr_poly",
                    "curve" => "gr_curve",
                    _ => continue,
                };
                match parse_graphic(gr, child, warnings, arc_points) {
                    Some(mut stroke) => {
                        stroke.layer = layer_of(child).unwrap_or_else(|| layer.clone());
                        graphics.push(stroke);
                    }
                    None => warnings.push(format!("skipped an invalid {kind}")),
                }
            }
            Some("fp_text") => {
                *text_count = text_count.saturating_add(1);
                if *text_count > MAX_TEXTS {
                    return Err(format!("board has more than {MAX_TEXTS} text items"));
                }
                if let Some(text) = parse_text(child, 2) {
                    texts.push(text);
                }
            }
            Some("property") => {
                // KiCad 8 and later write visible footprint fields as properties with a
                // placement and effects (older files use `fp_text`).
                if let Some(text) = parse_text(child, 2)
                    && !texts.iter().any(|t: &KicadText| t.text == text.text && t.layer == text.layer && t.at == text.at)
                {
                    *text_count = text_count.saturating_add(1);
                    if *text_count > MAX_TEXTS {
                        return Err(format!("board has more than {MAX_TEXTS} text items"));
                    }
                    texts.push(text);
                }
            }
            Some("fp_text_box") => match parse_text_box(child, position[2]) {
                Some((text, border)) => {
                    graphics.extend(border);
                    if let Some(text) = text {
                        *text_count = text_count.saturating_add(1);
                        if *text_count > MAX_TEXTS {
                            return Err(format!("board has more than {MAX_TEXTS} text items"));
                        }
                        texts.push(text);
                    }
                }
                None => warnings.push("skipped an invalid fp_text_box".into()),
            },
            // In the footprint's frame, as its text boxes are.
            Some("table") => {
                let (table_texts, lines) = parse_table(child, position[2]);
                graphics.extend(lines);
                *text_count = text_count.saturating_add(table_texts.len());
                if *text_count > MAX_TEXTS {
                    return Err(format!("board has more than {MAX_TEXTS} text items"));
                }
                texts.extend(table_texts);
            }
            // KiCad writes a footprint's dimension in board coordinates (its demo boards do, in
            // turned footprints too), so it is drawn as the board's are, not moved with the footprint.
            Some("dimension") => {
                let (text, lines, missing) = parse_dimension(child);
                if missing {
                    *dimension_lines = dimension_lines.saturating_add(1);
                }
                dimensions.push((text, lines));
            }
            _ => {}
        }
    }
    // A pad's rotation is stored on the board (KiCad adds the footprint's); kept here in the
    // footprint frame, where the pad is placed, so that the footprint's rotation turns it once.
    for pad in &mut pads {
        pad.at[2] -= position[2];
        pad.solder_mask_margin = pad.solder_mask_margin.or_else(|| scalar(expr, "solder_mask_margin"));
    }
    position[2] = position[2].rem_euclid(360.0);
    Ok((KicadFootprint { reference, value, name, fields, uuid, layer, at: position, models, pads, graphics, texts }, dimensions))
}

fn parse_pad(expr: &Expr<'_>) -> std::result::Result<KicadPad, String> {
    let at = field(expr, "at").ok_or_else(|| "no position".to_string()).and_then(|e| numbers(e, 2))?;
    let x = at.first().copied().ok_or_else(|| "no X position".to_string())?;
    let y = at.get(1).copied().ok_or_else(|| "no Y position".to_string())?;
    let angle = at.get(2).copied().unwrap_or(0.0);
    if [x, y, angle].iter().any(|v| !v.is_finite() || v.abs() > MAX_NUMBER) {
        return Err("invalid position".into());
    }
    let size = field(expr, "size").ok_or_else(|| "no size".to_string()).and_then(|e| numbers(e, 2))?;
    let sx = *size.first().ok_or_else(|| "no size".to_string())?;
    let sy = *size.get(1).ok_or_else(|| "no size".to_string())?;
    if !(sx.is_finite() && sy.is_finite() && sx > 0.0 && sy > 0.0 && sx <= MAX_NUMBER && sy <= MAX_NUMBER) {
        return Err("invalid size".into());
    }
    let kind = children(expr).get(2).and_then(atom).unwrap_or_default().to_string();
    let shape = children(expr).get(3).and_then(atom).unwrap_or("rect").to_string();
    let layers = field(expr, "layers").map(|e| children(e).iter().skip(1).filter_map(atom).map(str::to_string).collect()).unwrap_or_default();
    let drill = field(expr, "drill").and_then(numeric_atoms).and_then(|n| {
        let first = *n.first()?;
        if !(first.is_finite() && first > 0.0) {
            return None;
        }
        let second = n.get(1).copied().unwrap_or(first);
        Some([first, if second.is_finite() && second > 0.0 { second } else { first }])
    });
    // An SMD pad writes `(drill (offset dx dy))` with no drill size: the offset still applies.
    let offset = field(expr, "drill")
        .and_then(|drill| field(drill, "offset"))
        .and_then(numeric_atoms)
        .and_then(|n| Some([*n.first()?, *n.get(1)?]))
        .unwrap_or([0.0, 0.0]);
    let roundrect_ratio = field(expr, "roundrect_rratio")
        .and_then(|e| numbers(e, 1).ok())
        .and_then(|n| n.first().copied())
        .filter(|v| v.is_finite() && *v >= 0.0 && *v <= 0.5)
        .unwrap_or(0.0);
    let rect_delta = field(expr, "rect_delta").and_then(|e| numbers(e, 2).ok()).and_then(|n| Some([*n.first()?, *n.get(1)?])).unwrap_or([0.0, 0.0]);
    Ok(KicadPad {
        at: [x, y, angle],
        size: [sx, sy],
        kind,
        shape,
        layers,
        drill,
        offset,
        roundrect_ratio,
        rect_delta,
        solder_mask_margin: scalar(expr, "solder_mask_margin"),
    })
}

fn numeric_atoms(expr: &Expr<'_>) -> Option<Vec<f64>> {
    let values: Vec<f64> = children(expr)
        .iter()
        .skip(1)
        .filter_map(atom)
        .filter_map(|a| a.parse::<f64>().ok())
        .filter(|v| v.is_finite() && v.abs() <= MAX_NUMBER)
        .collect();
    (!values.is_empty()).then_some(values)
}

/// Is this text or effects container hidden (`hide`, or `(hide yes)`)? `(hide no)` is not.
fn is_hidden(expr: &Expr<'_>) -> bool {
    children(expr).iter().any(|child| match child {
        Expr::Atom(value) => value == "hide",
        Expr::List(_) => head(child) == Some("hide") && children(child).get(1).and_then(atom) != Some("no"),
    })
}

/// Text on a copper or silkscreen layer: `gr_text`'s string is the first attribute, `fp_text`'s
/// the second (after its type).
fn parse_text(expr: &Expr<'_>, text_index: usize) -> Option<KicadText> {
    let text = children(expr).get(text_index).and_then(atom)?.to_string();
    if text.trim().is_empty() {
        return None;
    }
    let layer = layer_of(expr)?;
    if !is_silk(&layer) && !is_copper_layer(&layer) {
        return None;
    }
    let effects = field(expr, "effects");
    if is_hidden(expr) || effects.is_some_and(is_hidden) {
        return None;
    }
    // Older files write `(at x y angle unlocked)`; the word is not a number.
    let at_field = field(expr, "at");
    let at = at_field.and_then(|e| numbers_but(e, 2, "unlocked").ok()).unwrap_or_default();
    let unlocked = at_field.is_some_and(|e| children(e).iter().any(|c| atom(c) == Some("unlocked")))
        || field(expr, "unlocked").is_some_and(|e| children(e).get(1).and_then(atom) != Some("no"));
    let x = at.first().copied().unwrap_or(0.0);
    let y = at.get(1).copied().unwrap_or(0.0);
    let angle = at.get(2).copied().unwrap_or(0.0);
    if [x, y, angle].iter().any(|v| !v.is_finite() || v.abs() > MAX_NUMBER) {
        return None;
    }
    let (mut height, mut width, mut thickness) = (1.0, 1.0, 0.15);
    let (mut bold, mut italic) = (false, false);
    if let Some(font) = effects.and_then(|e| field(e, "font")) {
        if let Some(size) = field(font, "size").and_then(|e| numbers(e, 2).ok()) {
            height = size.first().copied().unwrap_or(1.0);
            width = size.get(1).copied().unwrap_or(height);
        }
        if let Some(t) = field(font, "thickness").and_then(|e| numbers(e, 1).ok()).and_then(|v| v.first().copied()) {
            thickness = t;
        }
        // KiCad 6 writes a bare `bold`; KiCad 7 and later write `(bold yes)`.
        let flag = |name: &str| {
            children(font).iter().any(|e| atom(e) == Some(name)) || field(font, name).is_some_and(|e| children(e).get(1).and_then(atom) != Some("no"))
        };
        bold = flag("bold");
        italic = flag("italic");
    }
    if !(height.is_finite() && height > 1e-6 && height < 1e6 && width.is_finite() && width > 1e-6 && width < 1e6) {
        return None;
    }
    let (mut left, mut right, mut top, mut bottom, mut mirror) = (false, false, false, false, false);
    if let Some(justify) = effects.and_then(|e| field(e, "justify")) {
        for word in children(justify).iter().filter_map(atom) {
            match word {
                "left" => left = true,
                "right" => right = true,
                "top" => top = true,
                "bottom" => bottom = true,
                "mirror" => mirror = true,
                _ => {}
            }
        }
    }
    Some(KicadText {
        text,
        at: [x, y, angle],
        unlocked,
        layer,
        height,
        width,
        thickness,
        bold,
        italic,
        mirror,
        left,
        right,
        top,
        bottom,
        wrap: None,
        footprint: None,
    })
}

/// A text box (`gr_text_box`, `fp_text_box`): its text, anchored inside the box at the corner,
/// edge middle or centre its justification names (the centre when it names none, as for any
/// KiCad text) and wrapped between its margins when drawn (see [`box_text`]), and its border when
/// it has a stroke of some width (the documented format's "optional border") and no `(border no)`.
/// The box and its angle are in its containing frame: see [`BoxFrame::of`].
/// `None` when the box has no valid corners; the text is `None` when it is empty or hidden.
fn parse_text_box(expr: &Expr<'_>, turn: f64) -> Option<(Option<KicadText>, Option<KicadStroke>)> {
    let frame = BoxFrame::of(expr, turn)?;
    let layer = layer_of(expr).unwrap_or_default();
    let stroke = field(expr, "stroke").and_then(|e| field(e, "width")).and_then(|e| numbers(e, 1).ok()).and_then(|v| v.first().copied());
    // KiCad 8 and later write `(border yes|no)`; an older box has a border when its stroke has a width.
    let bordered = field(expr, "border").and_then(|e| children(e).get(1)).and_then(atom) != Some("no");
    let border =
        stroke.filter(|w| bordered && w.is_finite() && *w > 0.0 && *w < MAX_NUMBER && (is_silk(&layer) || is_copper_layer(&layer))).map(|width| {
            KicadStroke {
                circular: None,
                outline: None,
                layer: layer.clone(),
                points: frame.layout.corners().map(<[f64; 2]>::from).to_vec(),
                closed: true,
                filled: false,
                width,
            }
        });
    // The text follows a `locked` word when the box has one.
    let items = children(expr);
    let index = if items.get(1).and_then(atom) == Some("locked") && items.get(2).and_then(atom).is_some() { 2 } else { 1 };
    Some((box_text(expr, index, &frame, stroke.unwrap_or(0.0)), border))
}

/// A text box's or table cell's frame: where it lies in its containing frame (see
/// [`annotation::TextFrame`]) and its text's rotation on the board.
#[derive(Clone, Copy)]
struct BoxFrame {
    angle: f64,
    layout: annotation::TextFrame,
}

impl BoxFrame {
    /// The box is `(start)`/`(end)` or four `(pts)` corners in its containing frame, its text turned
    /// by its `(angle)` in that frame. Unlike a footprint text's, a footprint text box's or table
    /// cell's angle is not stored on the board (KiCad draws one at 90° in a footprint turned 90° at
    /// 180°): `turn` is the containing footprint's rotation (0 on the board), added to give the
    /// text's rotation on the board. `None` when the box has no valid corners or angle.
    fn of(expr: &Expr<'_>, turn: f64) -> Option<Self> {
        let point = |e: &Expr<'_>| numbers(e, 2).ok().and_then(|v| Some(Vec2::new(*v.first()?, *v.get(1)?)));
        let corners: Vec<Vec2> = match field(expr, "pts") {
            Some(pts) => children(pts).iter().filter(|e| head(e) == Some("xy")).filter_map(point).collect(),
            None => [field(expr, "start"), field(expr, "end")].into_iter().flatten().filter_map(point).collect(),
        };
        if corners.len() < 2 || corners.iter().flat_map(|p| [p.x, p.y]).any(|v| !v.is_finite() || v.abs() > MAX_NUMBER) {
            return None;
        }
        let angle = field(expr, "angle").and_then(|e| numbers(e, 1).ok()).and_then(|v| v.first().copied()).unwrap_or(0.0);
        if !angle.is_finite() || angle.abs() > MAX_NUMBER {
            return None;
        }
        let mut layout = annotation::TextFrame::turned(angle);
        corners.into_iter().for_each(|p| layout.include(p));
        Some(Self { angle: angle + turn, layout })
    }
}

/// A text box's or table cell's text (the `text_index`th item of `expr`), anchored inside the box
/// at the corner, edge middle or centre its justification names (the centre when it names none, as
/// for any KiCad text) and wrapped to the width between its margins when drawn. Its
/// `(margins left top right bottom)`, along the box's own sides (which mirroring does not swap),
/// keep the text that far inside; a box without them (before KiCad 8) has KiCad's default, three
/// quarters of the text height and half the `stroke` width, as KiCad writes when it saves one.
/// Margins wider than the box leave the text on its middle. `None` when the text is empty or hidden.
fn box_text(expr: &Expr<'_>, text_index: usize, frame: &BoxFrame, stroke: f64) -> Option<KicadText> {
    let text = parse_text(expr, text_index)?;
    let margins = field(expr, "margins")
        .and_then(|e| numbers(e, 4).ok())
        .and_then(|v| Some([*v.first()?, *v.get(1)?, *v.get(2)?, *v.get(3)?]))
        .unwrap_or([0.75 * text.height + stroke.clamp(0.0, MAX_NUMBER) * 0.5; 4]);
    let pick = |start: bool, end: bool| {
        if start {
            annotation::Align::Start
        } else if end {
            annotation::Align::End
        } else {
            annotation::Align::Middle
        }
    };
    let (at, wrap) = frame.layout.anchor(margins, pick(text.left, text.right), pick(text.top, text.bottom), text.mirror);
    Some(KicadText { at: [at.x, at.y, frame.angle], unlocked: true, wrap: Some(wrap), ..text })
}

/// A table (`table`): its cells' text and its lines. KiCad's documented format does not describe
/// tables, so this is SolidCraft's reading of the files KiCad writes: each `table_cell` is a box
/// like a text box's, `(start)`/`(end)` turned by its `(angle)`, whose text sits inside its
/// `(margins left top right bottom)`; a cell a merged one covers has `(span 0 0)` and is skipped.
/// A footprint's table is in the footprint's frame, as its text boxes are (`turn` is the
/// footprint's rotation, 0 on the board).
/// `(border (external yes))` draws the table's outline and `(header yes)` the line under its first
/// row, both as wide as the border's stroke; `(separators (rows yes) (cols yes))` draws the lines
/// between the other cells, as wide as the separators' stroke. A stroke without a positive width
/// (KiCad writes `-0.000001` for one left unset) draws nothing, as KiCad shows it. The lines are on
/// the table's layer when it is a silk or copper one.
fn parse_table(expr: &Expr<'_>, turn: f64) -> (Vec<KicadText>, Vec<KicadStroke>) {
    let cells: Vec<&Expr<'_>> = field(expr, "cells")
        .map(children)
        .unwrap_or_default()
        .iter()
        .filter(|c| head(c) == Some("table_cell"))
        .filter(|c| field(c, "span").and_then(|e| numbers(e, 2).ok()).is_none_or(|v| v.iter().any(|n| *n != 0.0)))
        .collect();
    // All cells share the table's axes; the first readable cell's angle gives them.
    let Some(table) = cells.iter().find_map(|c| BoxFrame::of(c, turn)) else { return (Vec::new(), Vec::new()) };
    let mut texts = Vec::new();
    let mut boxes = Vec::new();
    // The box round every cell, on the table's axes.
    let mut outline = table.layout;
    for cell in cells {
        let Some(mut frame) = BoxFrame::of(cell, turn) else { continue };
        // A cell at another angle is laid out on the table's axes.
        if frame.angle != table.angle {
            frame = BoxFrame { layout: frame.layout.on_axes_of(&table.layout), ..table };
        }
        texts.extend(box_text(cell, 1, &frame, 0.0));
        frame.layout.corners().into_iter().for_each(|p| outline.include(p));
        boxes.push(frame.layout.extent());
    }
    let layer = layer_of(expr).unwrap_or_default();
    if !is_silk(&layer) && !is_copper_layer(&layer) {
        return (texts, Vec::new());
    }
    let yes =
        |group: Option<&Expr<'_>>, name: &str| group.and_then(|g| field(g, name)).and_then(|e| children(e).get(1)).and_then(atom) == Some("yes");
    let width = |group: Option<&Expr<'_>>| {
        group
            .and_then(|g| field(g, "stroke"))
            .and_then(|e| field(e, "width"))
            .and_then(|e| numbers(e, 1).ok())
            .and_then(|v| v.first().copied())
            .filter(|w| w.is_finite() && *w > 0.0 && *w < MAX_NUMBER)
    };
    let (border, separators) = (field(expr, "border"), field(expr, "separators"));
    let edge = width(border);
    let outer = edge.filter(|_| yes(border, "external"));
    let header = edge.filter(|_| yes(border, "header"));
    let inner = width(separators);
    let (rows, cols) = (inner.filter(|_| yes(separators, "rows")), inner.filter(|_| yes(separators, "cols")));
    let widths = annotation::TableLines { outline: outer, header, rows, cols };
    let lines = annotation::table_lines(&outline, &boxes, widths)
        .into_iter()
        .map(|l| KicadStroke {
            circular: None,
            outline: None,
            layer: layer.clone(),
            points: l.points.into_iter().map(<[f64; 2]>::from).collect(),
            closed: l.closed,
            filled: false,
            width: l.width,
        })
        .collect();
    (texts, lines)
}

/// A dimension (`dimension`): its text and its lines. The text is the `gr_text` the file keeps in
/// it, already written out and placed, and is drawn as board text. The documented format names
/// the lines' sizes but not how they are laid out, so the lines are SolidCraft's own reading of
/// them, in the board frame: see [`dimension_lines`]. A dimension of a kind the format does not
/// name (KiCad 5's, which has no `type`) brings its text only.
/// The last value is true when the dimension is on a layer that is drawn but its lines are not
/// (KiCad 5's form, a kind or sizes the import cannot read), so the caller can say so.
fn parse_dimension(expr: &Expr<'_>) -> (Option<KicadText>, Vec<KicadStroke>, bool) {
    // Its text keeps the angle the file gives it, in a footprint as well.
    let text = field(expr, "gr_text").and_then(|gr| parse_text(gr, 1)).map(|text| KicadText { unlocked: true, ..text });
    let drawn = layer_of(expr).is_some_and(|l| is_silk(&l) || is_copper_layer(&l));
    match dimension_lines(expr, text.as_ref().map(|t| [t.at[0], t.at[1]])) {
        Some(lines) => (text, lines, false),
        None => (text, Vec::new(), drawn),
    }
}

/// The lines of a dimension, read from its documented sizes, in its containing frame; `None` when
/// it has no lines to draw (a layer that is neither silk nor copper, no `type`, or sizes out of
/// range). Lines that would reach past the import's coordinate range are left out. `text` is where its
/// text sits: the documented format does not say which side of its points the dimension line
/// lies on, so it lies on the text's side.
/// - `aligned`: the dimension line runs beside the two points, `height` away, along them.
/// - `orthogonal`: the same, level when `orientation` is 0 and upright otherwise.
///
/// With no text to go by, a positive `height` lies to the left of the way from the first point to
/// the second (in the file's Y-down frame), for both.
/// - `leader`: a line from the first point, which the arrow marks, to the second.
/// - `radial`: from the second point (on the circle, which the arrow marks) out along the radius by
///   `leader_length`.
/// - `center`: a cross on the first point, its arms as long as the second point is far from it.
///
/// Extension lines start `extension_offset` from each point and run `extension_height` past the
/// dimension line; arrows are `arrow_length` long, their barbs 30° each side, facing out unless
/// `arrow_direction` says `inward`. Every line is `thickness` wide.
fn dimension_lines(expr: &Expr<'_>, text: Option<[f64; 2]>) -> Option<Vec<KicadStroke>> {
    let layer = layer_of(expr).filter(|l| is_silk(l) || is_copper_layer(l))?;
    let kind = field(expr, "type").and_then(|e| children(e).get(1)).and_then(atom)?;
    let number = |e: Option<&Expr<'_>>, name: &str| -> Option<f64> {
        let value = e.and_then(|e| field(e, name)).and_then(|e| numbers(e, 1).ok()).and_then(|v| v.first().copied());
        value.filter(|v| v.is_finite() && v.abs() <= MAX_NUMBER)
    };
    let point = |e: &Expr<'_>| numbers(e, 2).ok().and_then(|v| Some(Vec2::new(*v.first()?, *v.get(1)?)));
    let pts: Vec<Vec2> = children(field(expr, "pts")?).iter().filter(|e| head(e) == Some("xy")).filter_map(point).collect();
    let (&p0, &p1) = (pts.first()?, pts.get(1)?);
    if [p0.x, p0.y, p1.x, p1.y].iter().any(|v| !v.is_finite() || v.abs() > MAX_NUMBER) {
        return None;
    }
    // A size the file leaves out is 0; one it gives that cannot be read leaves the lines out.
    let size = |e: Option<&Expr<'_>>, name: &str| -> Option<f64> {
        match e.and_then(|e| field(e, name)) {
            None => Some(0.0),
            Some(_) => number(e, name),
        }
    };
    let style = field(expr, "style");
    let width = number(style, "thickness").filter(|w| *w > 0.0)?;
    let sizes = annotation::DimensionStyle {
        arrow_length: size(style, "arrow_length")?,
        extension_offset: size(style, "extension_offset")?,
        extension_height: size(style, "extension_height")?,
        inward: style.and_then(|e| field(e, "arrow_direction")).and_then(|e| children(e).get(1)).and_then(atom) == Some("inward"),
    };
    let height = size(Some(expr), "height")?;
    let dimension = match kind {
        "aligned" => annotation::Dimension::Aligned { height },
        "orthogonal" => annotation::Dimension::Orthogonal { height, level: size(Some(expr), "orientation")? == 0.0 },
        "leader" => annotation::Dimension::Leader,
        "radial" => annotation::Dimension::Radial { leader_length: size(Some(expr), "leader_length")? },
        "center" => annotation::Dimension::Center,
        _ => return None,
    };
    let lines = annotation::dimension_lines(dimension, p0, p1, sizes, text.map(Vec2::from))?;
    let strokes = lines
        .into_iter()
        .filter(|l| l.iter().all(|p| p.x.abs() <= MAX_NUMBER && p.y.abs() <= MAX_NUMBER))
        .map(|l| KicadStroke {
            circular: None,
            outline: None,
            layer: layer.clone(),
            points: l.into_iter().map(<[f64; 2]>::from).collect(),
            closed: false,
            filled: false,
            width,
        })
        .collect();
    Some(strokes)
}

/// A text box's text with its lines broken between words so that each fits `limit` millimetres
/// at a cap height of `height` (the box's width before the glyph width stretches it). A word wider
/// than the box keeps a line of its own; a tab is a break between words like a space. A line is measured as its words and the spaces between
/// them, each measured once. The text stays as it is when the font cannot measure it.
fn wrap_lines(text: &str, limit: f64, height: f64, style: &solidcraft_sketch::TextStyle) -> String {
    let Ok((font, _)) = solidcraft_sketch::font_data_styled(None, style.bold, style.italic) else { return text.to_string() };
    let Ok(metrics) = solidcraft_sketch::TextMetrics::new(&font, style) else { return text.to_string() };
    let width = |s: &str| metrics.line_width(s, height).unwrap_or(0.0);
    let space = width(" ");
    let mut lines: Vec<String> = Vec::new();
    for paragraph in text.split('\n').map(|p| p.trim_end_matches('\r')) {
        let (mut line, mut used) = (String::new(), 0.0);
        for word in paragraph.split([' ', '\t']) {
            let w = width(word);
            if !line.is_empty() && used + space + w > limit + 1e-9 {
                lines.push(std::mem::take(&mut line));
                used = 0.0;
            } else if !line.is_empty() {
                line.push(' ');
                used += space;
            }
            line.push_str(word);
            used += w;
        }
        lines.push(line);
    }
    lines.join("\n")
}

/// The rotation a footprint's text is drawn at, in degrees on the board. The file stores it on the
/// board already (the footprint's own rotation is not added). Unless the text is unlocked, KiCad
/// keeps it readable: a rotation past a quarter turn either way is drawn half a turn round, in
/// (-90, 90], about the same anchor and with the same justification. Board text is never turned.
fn footprint_text_angle(text: &KicadText) -> f64 {
    if text.unlocked {
        return text.at[2];
    }
    let mut angle = text.at[2].rem_euclid(360.0);
    if angle > 180.0 {
        angle -= 360.0;
    }
    if angle > 90.0 {
        angle -= 180.0;
    } else if angle <= -90.0 {
        angle += 180.0;
    }
    angle
}

/// A 3D model offset: KiCad writes `(offset (xyz ...))` in millimetres; the legacy
/// `(at (xyz ...))` token it still reads is in inches.
const LEGACY_MODEL_OFFSET_INCHES: f64 = 25.4;

fn parse_model(expr: &Expr<'_>) -> std::result::Result<KicadModel, String> {
    let path = children(expr).get(1).and_then(atom).filter(|p| !p.trim().is_empty()).ok_or_else(|| "empty model path".to_string())?.to_string();
    let at = match model_xyz(expr, "offset")? {
        Some(offset) => offset,
        None => match model_xyz(expr, "at")? {
            Some(inches) => {
                let mm = inches.map(|v| v * LEGACY_MODEL_OFFSET_INCHES);
                if mm.iter().any(|v| !v.is_finite()) {
                    return Err("invalid `at` vector".into());
                }
                mm
            }
            None => [0.0; 3],
        },
    };
    let scale = model_xyz(expr, "scale")?.unwrap_or([1.0; 3]);
    let rotate = model_xyz(expr, "rotate")?.unwrap_or([0.0; 3]);
    if scale.iter().any(|v| !v.is_finite() || *v <= 0.0) {
        return Err("invalid or mirrored model scale".into());
    }
    Ok(KicadModel { path, at, scale, rotate })
}

/// The vector of a model's `offset`, `scale` or `rotate` token, if it has one.
fn model_xyz(expr: &Expr<'_>, name: &str) -> std::result::Result<Option<[f64; 3]>, String> {
    let Some(vector) = field(expr, name) else { return Ok(None) };
    let xyz = children(vector).get(1).filter(|e| head(e) == Some("xyz")).ok_or_else(|| format!("`{name}` must contain an xyz vector"))?;
    let values = numbers(xyz, 3)?;
    let result = [
        values.first().copied().ok_or_else(|| format!("missing X in `{name}`"))?,
        values.get(1).copied().ok_or_else(|| format!("missing Y in `{name}`"))?,
        values.get(2).copied().ok_or_else(|| format!("missing Z in `{name}`"))?,
    ];
    if result.iter().any(|v| !v.is_finite() || v.abs() > MAX_NUMBER) {
        return Err(format!("invalid `{name}` vector"));
    }
    Ok(Some(result))
}

fn property(expr: &Expr<'_>, key: &str) -> Option<String> {
    children(expr)
        .iter()
        .filter(|e| head(e) == Some("property"))
        .find(|e| children(e).get(1).and_then(atom) == Some(key))
        .and_then(|e| children(e).get(2))
        .and_then(atom)
        .map(str::to_string)
}

fn fp_text(expr: &Expr<'_>, kind: &str) -> Option<String> {
    children(expr)
        .iter()
        .filter(|e| head(e) == Some("fp_text"))
        .find(|e| children(e).get(1).and_then(atom) == Some(kind))
        .and_then(|e| children(e).get(2))
        .and_then(atom)
        .map(str::to_string)
}

fn field<'e, 'a>(expr: &'e Expr<'a>, name: &str) -> Option<&'e Expr<'a>> {
    children(expr).iter().find(|e| head(e) == Some(name))
}

fn head<'e, 'a>(expr: &'e Expr<'a>) -> Option<&'e str> {
    match expr {
        Expr::List(items) => items.first().and_then(atom),
        Expr::Atom(_) => None,
    }
}

fn children<'e, 'a>(expr: &'e Expr<'a>) -> &'e [Expr<'a>] {
    match expr {
        Expr::List(items) => items,
        Expr::Atom(_) => &[],
    }
}

fn atom<'e, 'a>(expr: &'e Expr<'a>) -> Option<&'e str> {
    match expr {
        Expr::Atom(value) => Some(value),
        Expr::List(_) => None,
    }
}

fn numbers(expr: &Expr<'_>, minimum: usize) -> std::result::Result<Vec<f64>, String> {
    numbers_but(expr, minimum, "")
}

/// [`numbers`], passing over the one word `skip` among them (a text's `(at x y angle unlocked)`).
fn numbers_but(expr: &Expr<'_>, minimum: usize, skip: &str) -> std::result::Result<Vec<f64>, String> {
    let mut values = Vec::new();
    for item in children(expr).iter().skip(1) {
        if let Some(value) = atom(item).filter(|value| skip.is_empty() || *value != skip) {
            let number = value.parse::<f64>().map_err(|_| format!("invalid number `{value}`"))?;
            if !number.is_finite() || number.abs() > MAX_NUMBER {
                return Err(format!("number `{value}` is outside the supported range"));
            }
            values.push(number);
        }
    }
    if values.len() < minimum {
        return Err("not enough numeric values".into());
    }
    Ok(values)
}

/// The most tokens a board of `len` bytes may hold: one per two bytes, with `MIN_TOKEN_CAP` as the
/// floor. KiCad indents every line, so a real board has well over two bytes per token (about 2.5 at
/// the densest); a board under `MAX_KICAD_BYTES` is therefore not refused for its token count, and
/// only denser input (a run of bare parentheses is one token per byte) is. The size cap bounds the
/// memory: at most `MAX_KICAD_BYTES / 2` tokens.
fn token_cap(len: usize) -> usize {
    MIN_TOKEN_CAP.max(len / 2)
}

/// Push one token, refusing the board first when the vector already holds `cap` tokens, so it never
/// grows (and reallocates) past the cap.
fn push_token<'a>(tokens: &mut Vec<Token<'a>>, cap: usize, token: Token<'a>) -> Result<()> {
    if tokens.len() >= cap {
        return Err(IoError::Invalid(format!("KiCad PCB has more than {cap} s-expression tokens")));
    }
    tokens.push(token);
    Ok(())
}

fn tokenize(source: &str) -> Result<Vec<Token<'_>>> {
    let cap = token_cap(source.len());
    let mut tokens = Vec::new();
    let mut index = 0usize;
    while index < source.len() {
        let byte = source.as_bytes().get(index).copied().unwrap_or_default();
        match byte {
            b'(' => {
                push_token(&mut tokens, cap, Token::Open)?;
                index += 1;
            }
            b')' => {
                push_token(&mut tokens, cap, Token::Close)?;
                index += 1;
            }
            b'"' => {
                let (value, next) = quoted(source, index + 1)?;
                push_token(&mut tokens, cap, Token::String(value))?;
                index = next;
            }
            b'|' => {
                // `|…|`: the text between the bars is one atom, whitespace and all. KiCad stores an
                // embedded file's base64 data this way, wrapped over many lines.
                let start = index + 1;
                let end = source
                    .get(start..)
                    .and_then(|rest| rest.find('|'))
                    .map(|n| start + n)
                    .ok_or_else(|| IoError::Invalid("unterminated |…| text in KiCad PCB".into()))?;
                let text = source.get(start..end).ok_or_else(|| IoError::Invalid("invalid UTF-8 boundary in KiCad PCB".into()))?;
                push_token(&mut tokens, cap, Token::Atom(text))?;
                index = end + 1;
            }
            b';' => {
                while index < source.len() && source.as_bytes().get(index) != Some(&b'\n') {
                    index += 1;
                }
            }
            b if b.is_ascii_whitespace() => index += 1,
            _ => {
                let start = index;
                while index < source.len()
                    && !source.as_bytes().get(index).is_some_and(|b| b.is_ascii_whitespace() || matches!(b, b'(' | b')' | b';'))
                {
                    index += 1;
                }
                let word = source.get(start..index).ok_or_else(|| IoError::Invalid("invalid UTF-8 boundary in KiCad PCB".into()))?;
                push_token(&mut tokens, cap, Token::Atom(word))?;
            }
        }
    }
    Ok(tokens)
}

fn quoted(source: &str, start: usize) -> Result<(Cow<'_, str>, usize)> {
    let mut index = start;
    let mut segment = start;
    let mut decoded = None::<String>;
    while index < source.len() {
        match source.as_bytes().get(index).copied() {
            Some(b'"') => {
                let value = if let Some(mut out) = decoded {
                    out.push_str(source.get(segment..index).ok_or_else(|| IoError::Invalid("invalid quoted string".into()))?);
                    Cow::Owned(out)
                } else {
                    Cow::Borrowed(source.get(start..index).ok_or_else(|| IoError::Invalid("invalid quoted string".into()))?)
                };
                return Ok((value, index + 1));
            }
            Some(b'\\') => {
                let out = decoded.get_or_insert_with(String::new);
                out.push_str(source.get(segment..index).ok_or_else(|| IoError::Invalid("invalid quoted string".into()))?);
                index += 1;
                let rest = source.get(index..).ok_or_else(|| IoError::Invalid("invalid escape in KiCad PCB".into()))?;
                let mut chars = rest.chars();
                let escaped = chars.next().ok_or_else(|| IoError::Invalid("trailing escape in KiCad PCB string".into()))?;
                out.push(match escaped {
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    other => other,
                });
                index += escaped.len_utf8();
                segment = index;
            }
            Some(_) => index += 1,
            None => break,
        }
    }
    Err(IoError::Invalid("unterminated string in KiCad PCB".into()))
}

struct Parser<'a> {
    tokens: Vec<Token<'a>>,
    next: usize,
    nodes: usize,
}

impl<'a> Parser<'a> {
    fn expression(&mut self, depth: usize) -> Result<Expr<'a>> {
        if depth > MAX_DEPTH {
            return Err(IoError::Invalid(format!("KiCad PCB nesting exceeds {MAX_DEPTH}")));
        }
        self.nodes = self.nodes.saturating_add(1);
        if self.nodes > self.tokens.len() {
            return Err(IoError::Invalid("KiCad PCB has too many s-expression nodes".into()));
        }
        match self.tokens.get(self.next).cloned() {
            Some(Token::Open) => {
                self.next += 1;
                let mut items = Vec::new();
                loop {
                    match self.tokens.get(self.next) {
                        Some(Token::Close) => {
                            self.next += 1;
                            return Ok(Expr::List(items));
                        }
                        None => return Err(IoError::Invalid("unterminated list in KiCad PCB".into())),
                        _ => items.push(self.expression(depth + 1)?),
                    }
                }
            }
            Some(Token::Close) => Err(IoError::Invalid("unexpected close parenthesis in KiCad PCB".into())),
            Some(Token::Atom(value)) => {
                self.next += 1;
                Ok(Expr::Atom(Cow::Borrowed(value)))
            }
            Some(Token::String(value)) => {
                self.next += 1;
                Ok(Expr::Atom(value))
            }
            None => Err(IoError::Invalid("empty KiCad PCB file".into())),
        }
    }
}

#[cfg(test)]
#[path = "kicad_in_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
thread_local! {
    /// Regions whose outline was tested for a drill (test counter).
    static REGION_TESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Steps [`find_root`] took from one entry to the next (test counter).
    static ROOT_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
#[path = "kicad_in_drill_regions_tests.rs"]
mod drill_regions_tests;
