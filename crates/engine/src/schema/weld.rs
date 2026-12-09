//! Contracts and replies for saved weld graphics.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Session,
        schema::{
            ParamCheck, input_schema_for, output_schema_for,
            tests::{assert_keys, conforms},
        },
    };
    use serde_json::json;
    #[test]
    fn weld_named_settings_spans_and_type_sizes() {
        let mut s = Session::default();
        for typ in solidcraft_doc::weld::TYPES {
            let result = s.execute("weld.create", &json!({"weld_type":typ})).unwrap();
            assert!(result["id"].is_u64());
            s.doc.welds.last().unwrap().settings.validate().unwrap();
        }
        assert_eq!(s.doc.welds.len(), 9);
        for invalid in [
            json!({"weld_type":"groove"}),
            json!({"weld_type":"fillet","process":"MAG"}),
            json!({"weld_type":"fillet","process":"1234"}),
            json!({"weld_type":"fillet","process":"１２"}),
            json!({"weld_type":"fillet","side":"left"}),
            json!({"weld_type":"fillet","ends":"round"}),
            json!({"weld_type":"spot","spot_look":"unknown"}),
            json!({"weld_type":"fillet","reference_plane":"0"}),
            json!({"weld_type":"butt","size":{"a":3}}),
            json!({"weld_type":"fillet","size":{"d":5}}),
            json!({"weld_type":"fillet","spans":{"count":1.5,"length_mm":10,"pitch_mm":40}}),
            json!({"weld_type":"fillet","spans":{"count":0,"length_mm":10,"pitch_mm":40}}),
            json!({"weld_type":"fillet","spans":{"count":10001,"length_mm":10,"pitch_mm":40}}),
            json!({"weld_type":"fillet","spans":{"count":2,"length_mm":0,"pitch_mm":40}}),
            json!({"weld_type":"fillet","spans":{"count":2,"length_mm":10,"pitch_mm":-1}}),
        ] {
            let before = s.doc.clone();
            assert!(matches!(s.execute("weld.create", &invalid), Err(crate::EngineError::BadParams { .. })), "{invalid}");
            assert_eq!(s.doc, before);
        }
        s.execute("weld.create", &json!({"weld_type":"butt","size":{"h":"1 mm"},"process":"135","side":"other","ends":"rounded"})).unwrap();
        let record = s.doc.welds.last().unwrap();
        assert!(record.settings.density.is_none());
        assert_eq!(record.settings.size.len(), 1);
        assert_eq!(record.settings.side, "other");
        s.execute("weld.create", &json!({"weld_type":"fillet","process":"522+15","position":"PB","quality":"ISO 13919-1-C","wps":"WPS-017","ndt":{"methods":{"VT":100,"UT":10},"note":"to ISO 17640"},"tail_text":"see note 4","filler":"ISO 14341-A G 3Si1"})).unwrap();
        let data = &s.doc.welds.last().unwrap().settings;
        assert_eq!(
            (data.position.as_deref(), data.quality.as_deref(), data.ndt.as_ref().map(|n| n.methods["UT"])),
            (Some("PB"), Some("ISO 13919-1-C"), Some(10.))
        );
        for invalid in [
            json!({"weld_type":"fillet","position":"PL"}),
            json!({"weld_type":"fillet","quality":"ISO 5817-A"}),
            json!({"weld_type":"fillet","ndt":{"methods":{"XR":10}}}),
            json!({"weld_type":"fillet","ndt":{"methods":{"UT":0}}}),
            json!({"weld_type":"fillet","wps":"two\nlines"}),
        ] {
            assert!(s.execute("weld.create", &invalid).is_err(), "{invalid}");
        }
        s.execute("weld.create", &json!({"weld_type":"fillet","spans":{"count":2,"length_mm":"1 cm","pitch_mm":"40 mm"}})).unwrap();
        let spans = s.doc.welds.last().unwrap().settings.spans.as_ref().unwrap();
        assert_eq!((spans.count, spans.length_mm, spans.pitch_mm), (2, 10., 40.));
        s.execute("weld.create", &json!({"weld_type":"fillet","extent":["5 mm","2 cm"]})).unwrap();
        assert_eq!(s.doc.welds.last().unwrap().settings.extent, Some([5., 20.]));
        assert!(s.execute("weld.create", &json!({"weld_type":"fillet","extent":["0 mm","0 mm"]})).is_err());
        let row = json!({"count":4,"length_mm":"30 mm","pitch_mm":"50 mm"});
        s.execute("weld.create", &json!({"weld_type":"fillet","spans":row,"sections":[{"number":2,"start":"6.5 cm","length":"35 mm","ends":"tapered"},{"number":3,"skip":true}]}))
            .unwrap();
        let sections = &s.doc.welds.last().unwrap().settings.sections;
        assert_eq!(
            (sections[0].start, sections[0].length, sections[0].ends.as_deref(), sections[1].skip),
            (Some(65.), Some(35.), Some("tapered"), true)
        );
        // a section belongs to a row, is named once, and has a usable shape
        for sections in [json!([{"number":2,"skip":true},{"number":2}]), json!([{"number":0}]), json!([{"number":1,"ends":"pointy"}])] {
            assert!(s.execute("weld.create", &json!({"weld_type":"fillet","spans":row,"sections":sections})).is_err(), "{sections}");
        }
        assert!(s.execute("weld.create", &json!({"weld_type":"fillet","sections":[{"number":1,"skip":true}]})).is_err());
    }
    #[test]
    fn weld_schemas_match_keys_and_replies() {
        crate::schema::tests::assert_strict_keeps_todays_errors(&[
            ("weld.create", json!({"weld_type":"unknown"})),
            ("weld.create", json!({"weld_type":"fillet","size":{"a":-1}})),
            ("weld.create", json!({"weld_type":"fillet","face":"unknown"})),
        ]);
        assert_keys(
            input_schema_for::<WeldCreateParams>(),
            &[
                "add_fillet",
                "all_around",
                "blend_toes",
                "both_sides",
                "density",
                "different_halves",
                "ends",
                "extent",
                "face",
                "field_weld",
                "filler",
                "groove",
                "last_end",
                "merge_crossing",
                "ndt",
                "overlap",
                "passes",
                "passes_shown",
                "penetration",
                "penetration_shown",
                "picks",
                "position",
                "process",
                "quality",
                "reference_plane",
                "replace",
                "root",
                "root_gap",
                "sections",
                "sharp_mitre",
                "sheet_picked",
                "side",
                "size",
                "size_by_leg",
                "spans",
                "spot_look",
                "staggered",
                "symbol",
                "symbol_standard",
                "tack_mode",
                "tail_text",
                "tangent_chain",
                "weld_type",
                "wps",
            ],
        );
        let mut s = Session { param_check: ParamCheck::Warn, ..Default::default() };
        let schema = serde_json::to_value(output_schema_for::<WeldCreated>()).unwrap();
        for p in [json!({"weld_type":"fillet"}), json!({"weld_type":"spot","size":{"d":"5 mm"},"picks":{"point":[{"point":{"x":0,"y":0,"z":0}}]}})] {
            let r = s.execute("weld.create", &p).unwrap();
            assert!(r.get("param_warnings").is_none(), "{r}");
            assert!(conforms(&schema, &schema, &r), "{r}");
        }
        let warned = s.execute("weld.create", &json!({"weld_type":"fillet","typo":true}));
        // The handler rejects unknown saved settings even when schema checking only warns.
        assert!(warned.is_err());
        s.param_check = ParamCheck::Strict;
        assert!(s.execute("weld.create", &json!({"weld_type":"fillet","typo":true})).is_err());
        let id = s.doc.welds[0].id;
        let reply = s.execute("weld.delete", &json!({"id":id})).unwrap();
        let schema = serde_json::to_value(output_schema_for::<WeldDeleted>()).unwrap();
        assert!(conforms(&schema, &schema, &reply));
    }
}
use super::types::{LengthExpr, NumberExpr, Point3};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Save one weld graphic, without adding timeline features or bodies.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldCreateParams {
    /// Type id: fillet, butt, edge, plug, spot, seam, stud, surfacing or tack.
    pub weld_type: String,
    /// The weld this one replaces (Edit Weld), keeping its identity and number.
    pub replace: Option<u64>,
    /// Symbol convention: iso2553_2019_a (default), iso2553_2019_b or aws_a2_4_2020.
    pub symbol_standard: Option<String>,
    /// Butt groove: square, v (default), bevel, u, j, y, hy, x or k.
    pub groove: Option<String>,
    /// Butt penetration: full (default, no s) or partial (requires s).
    pub penetration: Option<String>,
    /// Butt root: as_welded (default), melt_through, backing_run, backing_permanent (backing strip
    /// left in place, ISO 2553 M) or backing_removable (taken off after welding, MR).
    pub root: Option<String>,
    /// Tack placement: pitch (default), count or points. Size n is a positive integer.
    pub tack_mode: Option<String>,
    /// Optional root gap in mm (zero is allowed).
    pub root_gap: Option<LengthExpr>,
    /// Add a fillet to the butt weld. Default: false.
    pub add_fillet: Option<bool>,
    /// Pick groups: line, groove, point, hole, ring, area or backing (the face of a butt weld's
    /// backing strip, with a backing root). Default: empty.
    #[serde(default)]
    pub picks: Option<BTreeMap<String, Vec<WeldPickParams>>>,
    /// Type-specific positive sizes: a,z,z1,z2,h,s,d,w,t,l,e (length expressions), n (unitless positive integer).
    #[serde(default)]
    pub size: Option<BTreeMap<String, LengthExpr>>,
    /// Face: standard (no surface finish given), flat, convex or concave. Default: flat for
    /// butt/plug, convex otherwise.
    #[serde(default)]
    pub face: Option<String>,
    /// size by leg. Default: false.
    #[serde(default)]
    pub size_by_leg: Option<bool>,
    /// blend toes. Default: false.
    #[serde(default)]
    pub blend_toes: Option<bool>,
    /// sheet picked. Default: false.
    #[serde(default)]
    pub sheet_picked: Option<bool>,
    /// tangent chain. Default: false.
    #[serde(default)]
    pub tangent_chain: Option<bool>,
    /// Optional intermittent elements: count, length_mm and pitch_mm.
    #[serde(default)]
    pub spans: Option<WeldSpansParams>,
    /// From/To: [start, length] (mm), the start from the path's start. Fillet, butt, edge and seam
    /// welds along one run. Omitted: the whole path.
    #[serde(default)]
    pub extent: Option<[LengthExpr; 2]>,
    /// Lengths of the intermittent row (spans) set on their own or left out, each by its number
    /// in the row (1 the first from the weld's start). Omitted: the row as laid.
    #[serde(default)]
    pub sections: Option<Vec<WeldSectionParams>>,
    /// both sides. Default: false.
    #[serde(default)]
    pub both_sides: Option<bool>,
    /// staggered. Default: false.
    #[serde(default)]
    pub staggered: Option<bool>,
    /// sharp mitre. Default: false.
    #[serde(default)]
    pub sharp_mitre: Option<bool>,
    /// merge crossing. Default: true.
    #[serde(default)]
    pub merge_crossing: Option<bool>,
    /// different halves. Default: false.
    #[serde(default)]
    pub different_halves: Option<bool>,
    /// field weld. Default: false.
    #[serde(default)]
    pub field_weld: Option<bool>,
    /// all around. Default: false.
    #[serde(default)]
    pub all_around: Option<bool>,
    /// passes shown. Default: false.
    #[serde(default)]
    pub passes_shown: Option<bool>,
    /// Passes per layer, root first, shown with passes_shown. Default: one pass.
    #[serde(default)]
    pub passes: Option<Vec<u32>>,
    /// penetration shown. Default: false.
    #[serde(default)]
    pub penetration_shown: Option<bool>,
    /// Semantic side: arrow (default) or other.
    #[serde(default)]
    pub side: Option<String>,
    /// End treatment: square (default), tapered or rounded; the start's, and the last end's too
    /// unless last_end is given.
    #[serde(default)]
    pub ends: Option<String>,
    /// The last end's treatment where it differs from the start's: square, tapered or rounded.
    #[serde(default)]
    pub last_end: Option<String>,
    /// Optional ISO 4063 process: 1-3 digits ("135", group "13"), an optional variant ("131-D"), several joined by + for a hybrid ("522+15").
    #[serde(default)]
    pub process: Option<String>,
    /// ISO 6947 main welding position: PA, PB, PC, PD, PE, PF, PG, PH, PJ or PK.
    #[serde(default)]
    pub position: Option<String>,
    /// Quality level: ISO 5817, ISO 10042, ISO 13919-1 or ISO 13919-2, then -B, -C or -D, e.g. "ISO 5817-C".
    #[serde(default)]
    pub quality: Option<String>,
    /// Welding procedure specification reference, one line of at most 64 bytes.
    #[serde(default)]
    pub wps: Option<String>,
    /// Non-destructive testing: methods VT, PT, MT, UT, RT with their extent in per cent, and a note.
    #[serde(default)]
    pub ndt: Option<WeldNdtParams>,
    /// Free text for the symbol's tail, one line of at most 256 bytes.
    #[serde(default)]
    pub tail_text: Option<String>,
    /// Filler metal designation, one line of at most 128 bytes.
    #[serde(default)]
    pub filler: Option<String>,
    /// Spot appearance: marks, ball, marks_ball, marks_pin, pin or dent.
    #[serde(default)]
    pub spot_look: Option<String>,
    /// Reference plane: sketch.
    #[serde(default)]
    pub reference_plane: Option<String>,
    /// Material density in kg/m³, as a number or unitless expression. Omitted: no mass.
    #[serde(default)]
    pub density: Option<NumberExpr>,
    /// Optional overlap (mm); omitted follows h.
    #[serde(default)]
    pub overlap: Option<LengthExpr>,
    /// Welding symbol built from the settings; validated using the geometry record's rules.
    #[serde(default)]
    #[schemars(with = "Option<SymbolSchema>")]
    pub symbol: Option<solidcraft_feature_weld::symbol_drawing::Weld>,
}

/// Non-destructive testing of one weld.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldNdtParams {
    /// Method (VT, PT, MT, UT, RT) -> extent in per cent of the weld, above 0 and at most 100.
    #[serde(default)]
    pub methods: BTreeMap<String, f64>,
    /// One plain line of at most 256 bytes.
    #[serde(default)]
    pub note: Option<String>,
}

/// Intermittent elements; dimensions accept length expressions in mm.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldSpansParams {
    pub count: u32,
    pub length_mm: LengthExpr,
    pub pitch_mm: LengthExpr,
}

/// One length of an intermittent row set on its own; start and length accept length expressions
/// in mm, the start from the path's start.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldSectionParams {
    pub number: u32,
    /// A length of the other side's row (a fillet on both sides). Default: false.
    #[serde(default)]
    pub other_side: Option<bool>,
    #[serde(default)]
    pub start: Option<LengthExpr>,
    #[serde(default)]
    pub length: Option<LengthExpr>,
    /// Start end and last end: square, tapered or rounded. Omitted: the weld's.
    #[serde(default)]
    pub ends: Option<String>,
    #[serde(default)]
    pub last_end: Option<String>,
    /// Left out. Default: false.
    #[serde(default)]
    pub skip: Option<bool>,
}

/// A fixed point, or an edge/face with a body name and exact topology index.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldPickParams {
    /// Fixed point in mm; cannot have body/index or edge/face.
    #[serde(default)]
    pub point: Option<Point3>,
    /// Point on the edge in mm; requires body and index.
    #[serde(default)]
    pub edge: Option<Point3>,
    /// Point on the face in mm; requires body and index.
    #[serde(default)]
    pub face: Option<Point3>,
    /// Model body name for an edge or face. A body/index pair alone means a face in groove/area/backing groups, otherwise an edge.
    #[serde(default)]
    pub body: Option<String>,
    /// Zero-based exact edge/face index.
    #[serde(default)]
    pub index: Option<usize>,
}

/// Optional manufacturing symbol, independent of bead geometry.
#[derive(JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SymbolSchema {
    pub arrow_side: Option<SymbolSide>,
    pub other_side: Option<SymbolSide>,
    pub all_round: bool,
    pub field: bool,
    pub tail: Option<String>,
}
#[derive(JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct SymbolSide {
    pub kind: SymbolKind,
    pub size: Option<SymbolSize>,
    pub length_mm: Option<f64>,
    pub intermittent: Option<Intermittent>,
    pub contour: Option<Contour>,
}
#[derive(JsonSchema)]
#[schemars(rename_all = "snake_case")]
pub enum SymbolKind {
    Fillet,
    SquareButt,
    SingleVButt,
}
#[derive(JsonSchema)]
#[schemars(tag = "kind", content = "mm", rename_all = "snake_case", deny_unknown_fields)]
pub enum SymbolSize {
    Leg(f64),
    Throat(f64),
    DeepPenetrationThroat { total_mm: f64, nominal_mm: f64 },
    ButtPenetration(f64),
}
#[derive(JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct Intermittent {
    pub count: Option<u16>,
    pub pitch_mm: f64,
}
#[derive(JsonSchema)]
#[schemars(rename_all = "snake_case")]
pub enum Contour {
    Flush,
    Convex,
    Concave,
}

/// Identity assigned to the new weld graphic.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldCreated {
    /// Shared document identity.
    pub id: u64,
    /// Visible weld number, W1, W2, etc.
    pub number: String,
    /// Parameter diagnostics in warn mode.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// Remove one saved weld graphic.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct WeldDeleteParams {
    /// Weld identity returned by weld.create.
    pub id: u64,
}
/// Identity of the removed graphic.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldDeleted {
    pub deleted: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
