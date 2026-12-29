// Written for solidcorex. Apache-2.0.
//! A body's metadata and runtime records, as plain data: what the body carries (colour, paint,
//! boundaries, face sources, history) and what it measured about itself. Kept as data: nothing
//! here is built into geometry, and the counts that tie it to the body (one face source per
//! face, one history entry per face and edge) are checked when the body is opened (`IS3`).

use super::error::{RecordCause, RecordError, Step};
use super::geom::Frame;
use super::read::{
    Fields, R, array, boolean, fixed, float, float32, floats, floats32, list, nest, tagged, text,
    u8_of, u32_of, unknown_kind, unknown_variant, unsigned,
};
use crate::Value;

/// The metadata schema this reader reads.
pub const METADATA_VERSION: u64 = 1;

/// What a body carries.
#[derive(Debug, Clone, PartialEq)]
pub struct Metadata {
    /// The body's colour (red, green, blue).
    pub color: Option<[f32; 3]>,
    /// Per-face paint.
    pub paint: Option<Paint>,
    /// Boundary polylines.
    pub boundaries: Option<Vec<Vec<[f64; 3]>>>,
    /// Where each face came from, one entry per face (null for none).
    pub face_sources: Option<Vec<Option<FaceSource>>>,
    /// Which operand faces and edges each result face and edge came from.
    pub history: Option<History>,
    /// Whether boundaries survive operations.
    pub preserve_boundaries: bool,
}

/// What a body measured about itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Runtime {
    /// The body's size as stored (0: not measured).
    pub size: f64,
    /// Saved by earlier versions (an orientation mesh's missing-face count); kept, never used.
    pub coarse_missing: Option<(f64, u64)>,
}

/// A body's paint.
#[derive(Debug, Clone, PartialEq)]
pub struct Paint {
    /// The body's opacity.
    pub opacity: f32,
    /// The faces painted apart from it.
    pub faces: Vec<FacePaint>,
}

/// One face's paint.
#[derive(Debug, Clone, PartialEq)]
pub struct FacePaint {
    /// The face, by index.
    pub face: u32,
    /// Its colour.
    pub color: [f32; 3],
    /// Its opacity.
    pub opacity: f32,
}

/// A sketch segment, in the sketch plane's (x, y).
#[derive(Debug, Clone, PartialEq)]
pub enum Segment {
    /// A line.
    Line {
        /// Its start.
        start: [f64; 2],
        /// Its end.
        end: [f64; 2],
    },
    /// An arc.
    Arc {
        /// Its centre.
        center: [f64; 2],
        /// Its radius.
        radius: f64,
        /// The start angle.
        start: f64,
        /// The sweep.
        sweep: f64,
    },
    /// A cubic Bezier.
    Cubic {
        /// Its four control points.
        points: [[f64; 2]; 4],
    },
    /// A rational quadratic.
    Conic {
        /// Its three control points.
        points: [[f64; 2]; 3],
        /// The middle point's weight.
        middle_weight: f64,
    },
    /// A Bezier of any degree.
    Bezier {
        /// Its control points.
        points: Vec<[f64; 2]>,
    },
}

/// A sketch region: an outer boundary and holes.
#[derive(Debug, Clone, PartialEq)]
pub struct SketchRegion {
    /// The outer boundary.
    pub outer: Vec<Segment>,
    /// The holes.
    pub holes: Vec<Vec<Segment>>,
}

/// Where a face came from.
#[derive(Debug, Clone, PartialEq)]
pub enum FaceSource {
    /// A side of an extrusion.
    ExtrusionSide {
        /// The profile segment.
        segment: Segment,
        /// The sketch plane.
        plane: Option<Frame>,
        /// Whether the side merged equal neighbours.
        coalesced: bool,
    },
    /// A side of a certified extrusion.
    CertifiedExtrusionSide {
        /// The producing feature.
        producer: u64,
        /// The sketch.
        sketch: u64,
        /// The curve's name.
        curve: String,
        /// The sketch plane.
        plane: Option<Frame>,
    },
    /// A cap of an extrusion.
    ExtrusionCap {
        /// Whether it is the high cap.
        high: bool,
        /// The profile region.
        region: SketchRegion,
        /// The sketch plane.
        plane: Frame,
    },
    /// A cap of a certified extrusion.
    CertifiedExtrusionCap {
        /// The producing feature.
        producer: u64,
        /// The sketch.
        sketch: u64,
        /// Whether it is the high cap.
        high: bool,
        /// The outer boundary's curve names.
        outer: Vec<String>,
        /// The holes' curve names.
        holes: Vec<Vec<String>>,
        /// The sketch plane.
        plane: Frame,
    },
    /// A cap of a cylinder.
    CylinderCap {
        /// The producing feature.
        producer: u64,
        /// Whether it is the high cap.
        high: bool,
        /// The cap's plane.
        plane: Frame,
    },
    /// A face of a box.
    BoxFace {
        /// The producing feature.
        producer: Option<u64>,
        /// The axis, 0 to 2 as written (a range is checked when the body is opened).
        axis: u8,
        /// Whether it is the high face.
        high: bool,
        /// The face's plane.
        plane: Frame,
    },
    /// A face of a planar shell.
    PlanarShell {
        /// The producing feature.
        producer: Option<u64>,
        /// The face it was shelled from.
        source: Box<FaceSource>,
        /// Whether it is the inner face.
        inner: bool,
        /// The face's plane.
        plane: Frame,
    },
    /// A face of an imported item.
    Imported {
        /// The item.
        item: u64,
        /// The face in the item.
        face: u64,
        /// The payload's SHA-256, as text.
        payload_sha256: Option<String>,
        /// The producing feature.
        producer: Option<u64>,
    },
}

/// Which faces and edges of a body's operands each of its faces and edges came from.
#[derive(Debug, Clone, PartialEq)]
pub struct History {
    /// How many operands.
    pub operands: u32,
    /// One entry per face.
    pub faces: Vec<FaceHistory>,
    /// One entry per edge.
    pub edges: Vec<EdgeHistory>,
}

/// One face's history.
#[derive(Debug, Clone, PartialEq)]
pub struct FaceHistory {
    /// Where it came from.
    pub origins: Vec<FaceOrigin>,
    /// What happened to it.
    pub change: Change,
}

/// One edge's history.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgeHistory {
    /// The faces on its sides, by index.
    pub faces: Vec<u32>,
    /// Where it came from.
    pub origins: Vec<EdgeOrigin>,
}

/// Where a face came from.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum FaceOrigin {
    /// A face of an operand.
    Face {
        /// The operand.
        operand: u32,
        /// Its face.
        face: u32,
    },
    /// A segment of a profile.
    Profile {
        /// The segment.
        segment: u32,
    },
    /// A cap of a sweep.
    Cap {
        /// Whether it is the end cap.
        end: bool,
    },
    /// An edge of an operand.
    Edge {
        /// The operand.
        operand: u32,
        /// Its edge.
        edge: u32,
    },
    /// An offset of an operand's face.
    Offset {
        /// The operand.
        operand: u32,
        /// Its face.
        face: u32,
    },
}

/// Where an edge came from.
#[derive(Debug, Clone, PartialEq)]
pub enum EdgeOrigin {
    /// An edge of an operand.
    Edge {
        /// The operand.
        operand: u32,
        /// Its edge.
        edge: u32,
    },
    /// The meeting of two sides' faces.
    Meeting {
        /// The origins of the faces on each side.
        sides: [Vec<FaceOrigin>; 2],
    },
}

/// What happened to a face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// Kept as it was.
    Kept,
    /// Reshaped.
    Modified,
    /// Split into several.
    Split,
    /// Merged from several.
    Merged,
    /// Made new.
    Generated,
}

impl Metadata {
    /// The metadata a tree holds.
    ///
    /// # Errors
    ///
    /// [`RecordError`] with the path of the field that failed.
    pub fn from_value(v: &Value) -> R<Self> {
        let f = Fields::new(
            v,
            &[
                "boundaries",
                "color",
                "face_sources",
                "history",
                "paint",
                "preserve_boundaries",
                "version",
            ],
        )?;
        let version = f.req("version", unsigned)?;
        if version != METADATA_VERSION {
            return Err(RecordError::new(RecordCause::Version {
                what: "metadata",
                found: version,
                oldest: METADATA_VERSION,
                newest: METADATA_VERSION,
            })
            .within(Step::Field("version")));
        }
        Ok(Self {
            color: f.opt("color", floats32)?,
            paint: f.opt("paint", Paint::from_value)?,
            boundaries: f.opt("boundaries", |v| list(v, |b| list(b, floats)))?,
            face_sources: f.opt("face_sources", |v| {
                list(v, |s| {
                    if s.is_null() {
                        Ok(None)
                    } else {
                        FaceSource::from_value(s).map(Some)
                    }
                })
            })?,
            history: f.opt("history", History::from_value)?,
            preserve_boundaries: f.req("preserve_boundaries", boolean)?,
        })
    }
}

impl Runtime {
    /// The runtime record a tree holds.
    ///
    /// # Errors
    ///
    /// [`RecordError`] with the path of the field that failed.
    pub fn from_value(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["coarse_missing", "size"])?;
        Ok(Self {
            size: f.req("size", float)?,
            coarse_missing: f.opt("coarse_missing", |v| match array(v)? {
                [a, b] => Ok((
                    float(a).map_err(|e| e.within(Step::Item(0)))?,
                    unsigned(b).map_err(|e| e.within(Step::Item(1)))?,
                )),
                items => Err(RecordError::new(RecordCause::Length {
                    expected: 2,
                    found: items.len(),
                })),
            })?,
        })
    }
}

impl Paint {
    fn from_value(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["faces", "opacity"])?;
        Ok(Self {
            opacity: f.req("opacity", float32)?,
            faces: f.req("faces", |v| list(v, FacePaint::from_value))?,
        })
    }
}

impl FacePaint {
    fn from_value(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["color", "face", "opacity"])?;
        Ok(Self {
            face: f.req("face", u32_of)?,
            color: f.req("color", floats32)?,
            opacity: f.req("opacity", float32)?,
        })
    }
}

impl Segment {
    /// The segment a tagged object holds.
    ///
    /// # Errors
    ///
    /// [`RecordError`] with the path of the field that failed.
    pub fn from_value(v: &Value) -> R<Self> {
        let (kind, obj) = tagged(v)?;
        match kind {
            "line" => {
                let f = Fields::of(obj, &["end", "kind", "start"])?;
                Ok(Self::Line {
                    start: f.req("start", floats)?,
                    end: f.req("end", floats)?,
                })
            }
            "arc" => {
                let f = Fields::of(obj, &["center", "kind", "radius", "start", "sweep"])?;
                Ok(Self::Arc {
                    center: f.req("center", floats)?,
                    radius: f.req("radius", float)?,
                    start: f.req("start", float)?,
                    sweep: f.req("sweep", float)?,
                })
            }
            "cubic" => {
                let f = Fields::of(obj, &["kind", "points"])?;
                Ok(Self::Cubic {
                    points: f.req("points", |v| fixed(v, floats))?,
                })
            }
            "conic" => {
                let f = Fields::of(obj, &["kind", "middle_weight", "points"])?;
                Ok(Self::Conic {
                    points: f.req("points", |v| fixed(v, floats))?,
                    middle_weight: f.req("middle_weight", float)?,
                })
            }
            "bezier" => {
                let f = Fields::of(obj, &["kind", "points"])?;
                Ok(Self::Bezier {
                    points: f.req("points", |v| list(v, floats))?,
                })
            }
            other => unknown_kind(other),
        }
    }
}

impl SketchRegion {
    fn from_value(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["holes", "outer"])?;
        Ok(Self {
            outer: f.req("outer", |v| list(v, Segment::from_value))?,
            holes: f.req("holes", |v| list(v, |h| list(h, Segment::from_value)))?,
        })
    }
}

fn names(v: &Value) -> R<Vec<String>> {
    list(v, |s| text(s).map(str::to_owned))
}

impl FaceSource {
    /// The face source a tagged object holds.
    ///
    /// # Errors
    ///
    /// [`RecordError`] with the path of the field that failed.
    pub fn from_value(v: &Value) -> R<Self> {
        Self::read(v, 0)
    }

    fn read(v: &Value, depth: usize) -> R<Self> {
        nest(depth)?;
        let (kind, obj) = tagged(v)?;
        let plane = |f: &Fields<'_>| f.opt("plane", Frame::from_value);
        match kind {
            "extrusion_side" => {
                let f = Fields::of(obj, &["coalesced", "kind", "plane", "segment"])?;
                Ok(Self::ExtrusionSide {
                    segment: f.req("segment", Segment::from_value)?,
                    plane: plane(&f)?,
                    coalesced: f.req("coalesced", boolean)?,
                })
            }
            "certified_extrusion_side" => {
                let f = Fields::of(obj, &["curve", "kind", "plane", "producer", "sketch"])?;
                Ok(Self::CertifiedExtrusionSide {
                    producer: f.req("producer", unsigned)?,
                    sketch: f.req("sketch", unsigned)?,
                    curve: f.req("curve", |v| text(v).map(str::to_owned))?,
                    plane: plane(&f)?,
                })
            }
            "extrusion_cap" => {
                let f = Fields::of(obj, &["high", "kind", "plane", "region"])?;
                Ok(Self::ExtrusionCap {
                    high: f.req("high", boolean)?,
                    region: f.req("region", SketchRegion::from_value)?,
                    plane: f.req("plane", Frame::from_value)?,
                })
            }
            "certified_extrusion_cap" => {
                let f = Fields::of(
                    obj,
                    &[
                        "high", "holes", "kind", "outer", "plane", "producer", "sketch",
                    ],
                )?;
                Ok(Self::CertifiedExtrusionCap {
                    producer: f.req("producer", unsigned)?,
                    sketch: f.req("sketch", unsigned)?,
                    high: f.req("high", boolean)?,
                    outer: f.req("outer", names)?,
                    holes: f.req("holes", |v| list(v, names))?,
                    plane: f.req("plane", Frame::from_value)?,
                })
            }
            "cylinder_cap" => {
                let f = Fields::of(obj, &["high", "kind", "plane", "producer"])?;
                Ok(Self::CylinderCap {
                    producer: f.req("producer", unsigned)?,
                    high: f.req("high", boolean)?,
                    plane: f.req("plane", Frame::from_value)?,
                })
            }
            "box_face" => {
                let f = Fields::of(obj, &["axis", "high", "kind", "plane", "producer"])?;
                Ok(Self::BoxFace {
                    producer: f.opt("producer", unsigned)?,
                    axis: f.req("axis", u8_of)?,
                    high: f.req("high", boolean)?,
                    plane: f.req("plane", Frame::from_value)?,
                })
            }
            "planar_shell" => {
                let f = Fields::of(obj, &["inner", "kind", "plane", "producer", "source"])?;
                Ok(Self::PlanarShell {
                    producer: f.opt("producer", unsigned)?,
                    source: Box::new(f.req("source", |v| Self::read(v, depth + 1))?),
                    inner: f.req("inner", boolean)?,
                    plane: f.req("plane", Frame::from_value)?,
                })
            }
            "imported" => {
                let f = Fields::of(obj, &["face", "item", "kind", "payload_sha256", "producer"])?;
                Ok(Self::Imported {
                    item: f.req("item", unsigned)?,
                    face: f.req("face", unsigned)?,
                    payload_sha256: f.opt("payload_sha256", |v| text(v).map(str::to_owned))?,
                    producer: f.opt("producer", unsigned)?,
                })
            }
            other => unknown_kind(other),
        }
    }
}

impl History {
    /// The history a tree holds.
    ///
    /// # Errors
    ///
    /// [`RecordError`] with the path of the field that failed.
    pub fn from_value(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["edges", "faces", "operands"])?;
        Ok(Self {
            operands: f.req("operands", u32_of)?,
            faces: f.req("faces", |v| list(v, FaceHistory::from_value))?,
            edges: f.req("edges", |v| list(v, EdgeHistory::from_value))?,
        })
    }
}

impl FaceHistory {
    fn from_value(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["change", "origins"])?;
        Ok(Self {
            origins: f.req("origins", |v| list(v, FaceOrigin::from_value))?,
            change: f.req("change", Change::from_value)?,
        })
    }
}

impl EdgeHistory {
    fn from_value(v: &Value) -> R<Self> {
        let f = Fields::new(v, &["faces", "origins"])?;
        Ok(Self {
            faces: f.req("faces", |v| list(v, u32_of))?,
            origins: f.req("origins", |v| list(v, EdgeOrigin::from_value))?,
        })
    }
}

impl Change {
    fn from_value(v: &Value) -> R<Self> {
        match text(v)? {
            "kept" => Ok(Self::Kept),
            "modified" => Ok(Self::Modified),
            "split" => Ok(Self::Split),
            "merged" => Ok(Self::Merged),
            "generated" => Ok(Self::Generated),
            other => unknown_variant(other),
        }
    }
}

impl FaceOrigin {
    fn from_value(v: &Value) -> R<Self> {
        let (kind, obj) = tagged(v)?;
        match kind {
            "face" | "offset" => {
                let f = Fields::of(obj, &["face", "kind", "operand"])?;
                let (operand, face) = (f.req("operand", u32_of)?, f.req("face", u32_of)?);
                Ok(if kind == "face" {
                    Self::Face { operand, face }
                } else {
                    Self::Offset { operand, face }
                })
            }
            "profile" => {
                let f = Fields::of(obj, &["kind", "segment"])?;
                Ok(Self::Profile {
                    segment: f.req("segment", u32_of)?,
                })
            }
            "cap" => {
                let f = Fields::of(obj, &["end", "kind"])?;
                Ok(Self::Cap {
                    end: f.req("end", boolean)?,
                })
            }
            "edge" => {
                let f = Fields::of(obj, &["edge", "kind", "operand"])?;
                Ok(Self::Edge {
                    operand: f.req("operand", u32_of)?,
                    edge: f.req("edge", u32_of)?,
                })
            }
            other => unknown_kind(other),
        }
    }
}

impl EdgeOrigin {
    fn from_value(v: &Value) -> R<Self> {
        let (kind, obj) = tagged(v)?;
        match kind {
            "edge" => {
                let f = Fields::of(obj, &["edge", "kind", "operand"])?;
                Ok(Self::Edge {
                    operand: f.req("operand", u32_of)?,
                    edge: f.req("edge", u32_of)?,
                })
            }
            "meeting" => {
                let f = Fields::of(obj, &["kind", "sides"])?;
                Ok(Self::Meeting {
                    sides: f.req("sides", |v| fixed(v, |s| list(s, FaceOrigin::from_value)))?,
                })
            }
            other => unknown_kind(other),
        }
    }
}
