//! Stable version-one body metadata records. Runtime model types never define this wire contract.
use cad_values::tagged::{TaggedError, TaggedReader};
use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;

macro_rules! impl_tagged_de {
    ($ty:ty, $fn_name:ident) => {
        impl<'de> Deserialize<'de> for $ty {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                match Self::$fn_name(TaggedReader::deserialize_from(deserializer)?) {
                    Ok(v) => Ok(v),
                    Err(e) => Err(TaggedReader::map_err(e)),
                }
            }
        }
    };
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Metadata {
    pub version: u32,
    pub color: Option<[f32; 3]>,
    pub paint: Option<Paint>,
    pub boundaries: Option<Vec<Vec<[f64; 3]>>>,
    pub face_sources: Option<Vec<Option<FaceSource>>>,
    pub history: Option<History>,
    pub preserve_boundaries: bool,
}

impl_tagged_de!(Metadata, deserialize_map);
impl Metadata {
    #[inline(never)]
    fn deserialize_map(mut r: TaggedReader) -> Result<Self, TaggedError> {
        let version = r.req("version")?;
        let color = r.def("color")?;
        let paint = r.def("paint")?;
        let boundaries = r.def("boundaries")?;
        let face_sources = r.def("face_sources")?;
        let history = r.def("history")?;
        let preserve_boundaries = r.req("preserve_boundaries")?;
        r.deny_unknown(&[
            "version",
            "color",
            "paint",
            "boundaries",
            "face_sources",
            "history",
            "preserve_boundaries",
        ])?;
        Ok(Self {
            version,
            color,
            paint,
            boundaries,
            face_sources,
            history,
            preserve_boundaries,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Plane {
    pub origin: [f64; 3],
    pub x_axis: [f64; 3],
    pub y_axis: [f64; 3],
}

impl_tagged_de!(Plane, deserialize_map);
impl Plane {
    #[inline(never)]
    fn deserialize_map(mut r: TaggedReader) -> Result<Self, TaggedError> {
        let origin = r.req("origin")?;
        let x_axis = r.req("x_axis")?;
        let y_axis = r.req("y_axis")?;
        r.deny_unknown(&["origin", "x_axis", "y_axis"])?;
        Ok(Self {
            origin,
            x_axis,
            y_axis,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Segment {
    Line {
        start: [f64; 2],
        end: [f64; 2],
    },
    Arc {
        center: [f64; 2],
        radius: f64,
        start: f64,
        sweep: f64,
    },
    Cubic {
        points: [[f64; 2]; 4],
    },
    Conic {
        points: [[f64; 2]; 3],
        middle_weight: f64,
    },
    Bezier {
        points: Vec<[f64; 2]>,
    },
}

impl_tagged_de!(Segment, deserialize_tagged);
impl Segment {
    #[inline(never)]
    fn deserialize_tagged(mut r: TaggedReader) -> Result<Self, TaggedError> {
        let tag = r.take_tag("kind")?;
        match tag.as_str() {
            "line" => {
                let start = r.req("start")?;
                let end = r.req("end")?;
                r.deny_unknown(&["start", "end"])?;
                Ok(Self::Line { start, end })
            }
            "arc" => {
                let center = r.req("center")?;
                let radius = r.req("radius")?;
                let start = r.req("start")?;
                let sweep = r.req("sweep")?;
                r.deny_unknown(&["center", "radius", "start", "sweep"])?;
                Ok(Self::Arc {
                    center,
                    radius,
                    start,
                    sweep,
                })
            }
            "cubic" => {
                let points = r.req("points")?;
                r.deny_unknown(&["points"])?;
                Ok(Self::Cubic { points })
            }
            "conic" => {
                let points = r.req("points")?;
                let middle_weight = r.req("middle_weight")?;
                r.deny_unknown(&["points", "middle_weight"])?;
                Ok(Self::Conic {
                    points,
                    middle_weight,
                })
            }
            "bezier" => {
                let points = r.req("points")?;
                r.deny_unknown(&["points"])?;
                Ok(Self::Bezier { points })
            }
            other => Err(TaggedReader::unknown_variant(
                other,
                &["line", "arc", "cubic", "conic", "bezier"],
            )),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Region {
    pub outer: Vec<Segment>,
    pub holes: Vec<Vec<Segment>>,
}

impl_tagged_de!(Region, deserialize_map);
impl Region {
    #[inline(never)]
    fn deserialize_map(mut r: TaggedReader) -> Result<Self, TaggedError> {
        let outer = r.req("outer")?;
        let holes = r.req("holes")?;
        r.deny_unknown(&["outer", "holes"])?;
        Ok(Self { outer, holes })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FaceSource {
    ExtrusionSide {
        segment: Segment,
        plane: Option<Plane>,
        coalesced: bool,
    },
    CertifiedExtrusionSide {
        producer: u64,
        sketch: u64,
        curve: String,
        plane: Option<Plane>,
    },
    ExtrusionCap {
        high: bool,
        region: Region,
        plane: Plane,
    },
    CertifiedExtrusionCap {
        producer: u64,
        sketch: u64,
        high: bool,
        outer: Vec<String>,
        holes: Vec<Vec<String>>,
        plane: Plane,
    },
    CylinderCap {
        producer: u64,
        high: bool,
        plane: Plane,
    },
    BoxFace {
        producer: Option<u64>,
        axis: u8,
        high: bool,
        plane: Plane,
    },
    PlanarShell {
        producer: Option<u64>,
        source: Box<FaceSource>,
        inner: bool,
        plane: Plane,
    },
    Imported {
        item: u64,
        face: u64,
        payload_sha256: Option<String>,
        producer: Option<u64>,
    },
}

impl_tagged_de!(FaceSource, deserialize_tagged);
impl FaceSource {
    #[inline(never)]
    fn deserialize_tagged(mut r: TaggedReader) -> Result<Self, TaggedError> {
        let tag = r.take_tag("kind")?;
        match tag.as_str() {
            "extrusion_side" => {
                let segment = r.req("segment")?;
                let plane = r.def("plane")?;
                let coalesced = r.req("coalesced")?;
                r.deny_unknown(&["segment", "plane", "coalesced"])?;
                Ok(Self::ExtrusionSide {
                    segment,
                    plane,
                    coalesced,
                })
            }
            "certified_extrusion_side" => {
                let producer = r.req("producer")?;
                let sketch = r.req("sketch")?;
                let curve = r.req("curve")?;
                let plane = r.def("plane")?;
                r.deny_unknown(&["producer", "sketch", "curve", "plane"])?;
                Ok(Self::CertifiedExtrusionSide {
                    producer,
                    sketch,
                    curve,
                    plane,
                })
            }
            "extrusion_cap" => {
                let high = r.req("high")?;
                let region = r.req("region")?;
                let plane = r.req("plane")?;
                r.deny_unknown(&["high", "region", "plane"])?;
                Ok(Self::ExtrusionCap {
                    high,
                    region,
                    plane,
                })
            }
            "certified_extrusion_cap" => {
                let producer = r.req("producer")?;
                let sketch = r.req("sketch")?;
                let high = r.req("high")?;
                let outer = r.req("outer")?;
                let holes = r.req("holes")?;
                let plane = r.req("plane")?;
                r.deny_unknown(&["producer", "sketch", "high", "outer", "holes", "plane"])?;
                Ok(Self::CertifiedExtrusionCap {
                    producer,
                    sketch,
                    high,
                    outer,
                    holes,
                    plane,
                })
            }
            "cylinder_cap" => {
                let producer = r.req("producer")?;
                let high = r.req("high")?;
                let plane = r.req("plane")?;
                r.deny_unknown(&["producer", "high", "plane"])?;
                Ok(Self::CylinderCap {
                    producer,
                    high,
                    plane,
                })
            }
            "box_face" => {
                let producer = r.def("producer")?;
                let axis = r.req("axis")?;
                let high = r.req("high")?;
                let plane = r.req("plane")?;
                r.deny_unknown(&["producer", "axis", "high", "plane"])?;
                Ok(Self::BoxFace {
                    producer,
                    axis,
                    high,
                    plane,
                })
            }
            "planar_shell" => {
                let producer = r.def("producer")?;
                let source = r.req("source")?;
                let inner = r.req("inner")?;
                let plane = r.req("plane")?;
                r.deny_unknown(&["producer", "source", "inner", "plane"])?;
                Ok(Self::PlanarShell {
                    producer,
                    source,
                    inner,
                    plane,
                })
            }
            "imported" => {
                let item = r.req("item")?;
                let face = r.req("face")?;
                let payload_sha256 = r.def("payload_sha256")?;
                let producer = r.def("producer")?;
                r.deny_unknown(&["item", "face", "payload_sha256", "producer"])?;
                Ok(Self::Imported {
                    item,
                    face,
                    payload_sha256,
                    producer,
                })
            }
            other => Err(TaggedReader::unknown_variant(
                other,
                &[
                    "extrusion_side",
                    "certified_extrusion_side",
                    "extrusion_cap",
                    "certified_extrusion_cap",
                    "cylinder_cap",
                    "box_face",
                    "planar_shell",
                    "imported",
                ],
            )),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Paint {
    pub opacity: f32,
    pub faces: Vec<FacePaint>,
}

impl_tagged_de!(Paint, deserialize_map);
impl Paint {
    #[inline(never)]
    fn deserialize_map(mut r: TaggedReader) -> Result<Self, TaggedError> {
        let opacity = r.req("opacity")?;
        let faces = r.req("faces")?;
        r.deny_unknown(&["opacity", "faces"])?;
        Ok(Self { opacity, faces })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FacePaint {
    pub face: u32,
    pub color: [f32; 3],
    pub opacity: f32,
}

impl_tagged_de!(FacePaint, deserialize_map);
impl FacePaint {
    #[inline(never)]
    fn deserialize_map(mut r: TaggedReader) -> Result<Self, TaggedError> {
        let face = r.req("face")?;
        let color = r.req("color")?;
        let opacity = r.req("opacity")?;
        r.deny_unknown(&["face", "color", "opacity"])?;
        Ok(Self {
            face,
            color,
            opacity,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct History {
    pub operands: u32,
    pub faces: Vec<FaceHistory>,
    pub edges: Vec<EdgeHistory>,
}

impl_tagged_de!(History, deserialize_map);
impl History {
    #[inline(never)]
    fn deserialize_map(mut r: TaggedReader) -> Result<Self, TaggedError> {
        let operands = r.req("operands")?;
        let faces = r.req("faces")?;
        let edges = r.req("edges")?;
        r.deny_unknown(&["operands", "faces", "edges"])?;
        Ok(Self {
            operands,
            faces,
            edges,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FaceHistory {
    pub origins: Vec<FaceOrigin>,
    pub change: Change,
}

impl_tagged_de!(FaceHistory, deserialize_map);
impl FaceHistory {
    #[inline(never)]
    fn deserialize_map(mut r: TaggedReader) -> Result<Self, TaggedError> {
        let origins = r.req("origins")?;
        let change = r.req("change")?;
        r.deny_unknown(&["origins", "change"])?;
        Ok(Self { origins, change })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EdgeHistory {
    pub faces: Vec<u32>,
    pub origins: Vec<EdgeOrigin>,
}

impl_tagged_de!(EdgeHistory, deserialize_map);
impl EdgeHistory {
    #[inline(never)]
    fn deserialize_map(mut r: TaggedReader) -> Result<Self, TaggedError> {
        let faces = r.req("faces")?;
        let origins = r.req("origins")?;
        r.deny_unknown(&["faces", "origins"])?;
        Ok(Self { faces, origins })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FaceOrigin {
    Face { operand: u32, face: u32 },
    Profile { segment: u32 },
    Cap { end: bool },
    Edge { operand: u32, edge: u32 },
    Offset { operand: u32, face: u32 },
}

impl_tagged_de!(FaceOrigin, deserialize_tagged);
impl FaceOrigin {
    #[inline(never)]
    fn deserialize_tagged(mut r: TaggedReader) -> Result<Self, TaggedError> {
        let tag = r.take_tag("kind")?;
        match tag.as_str() {
            "face" => {
                let operand = r.req("operand")?;
                let face = r.req("face")?;
                r.deny_unknown(&["operand", "face"])?;
                Ok(Self::Face { operand, face })
            }
            "profile" => {
                let segment = r.req("segment")?;
                r.deny_unknown(&["segment"])?;
                Ok(Self::Profile { segment })
            }
            "cap" => {
                let end = r.req("end")?;
                r.deny_unknown(&["end"])?;
                Ok(Self::Cap { end })
            }
            "edge" => {
                let operand = r.req("operand")?;
                let edge = r.req("edge")?;
                r.deny_unknown(&["operand", "edge"])?;
                Ok(Self::Edge { operand, edge })
            }
            "offset" => {
                let operand = r.req("operand")?;
                let face = r.req("face")?;
                r.deny_unknown(&["operand", "face"])?;
                Ok(Self::Offset { operand, face })
            }
            other => Err(TaggedReader::unknown_variant(
                other,
                &["face", "profile", "cap", "edge", "offset"],
            )),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EdgeOrigin {
    Edge { operand: u32, edge: u32 },
    Meeting { sides: [Vec<FaceOrigin>; 2] },
}

impl_tagged_de!(EdgeOrigin, deserialize_tagged);
impl EdgeOrigin {
    #[inline(never)]
    fn deserialize_tagged(mut r: TaggedReader) -> Result<Self, TaggedError> {
        let tag = r.take_tag("kind")?;
        match tag.as_str() {
            "edge" => {
                let operand = r.req("operand")?;
                let edge = r.req("edge")?;
                r.deny_unknown(&["operand", "edge"])?;
                Ok(Self::Edge { operand, edge })
            }
            "meeting" => {
                let sides = r.req("sides")?;
                r.deny_unknown(&["sides"])?;
                Ok(Self::Meeting { sides })
            }
            other => Err(TaggedReader::unknown_variant(other, &["edge", "meeting"])),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Kept,
    Modified,
    Split,
    Merged,
    Generated,
}
