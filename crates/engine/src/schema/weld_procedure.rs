//! Contracts and replies of `weld.procedure.*` (#24180 W38). The records mirror
//! `solidcraft_doc::weld_procedure`, which checks their values; here a key it does not know is refused.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use solidcraft_doc::weld_procedure::WeldProcedure;

/// A range as the document prints it, mm, both ends included; at least one end given.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldLimitsParams {
    /// The smallest, mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    /// The largest, mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

/// What a procedure covers, as its document prints it. What is left out says nothing.
#[derive(Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldCoverParams {
    /// ISO 4063 processes, as weld.create takes them (135, 131-D). A weld in none of them takes the
    /// first when the procedure is applied.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub processes: Vec<String>,
    /// Weld types: fillet, butt, edge, plug, spot, seam, stud, surfacing, tack.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weld_kinds: Vec<String>,
    /// ISO 6947 positions, PA to PK. A weld takes it when there is just one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub positions: Vec<String>,
    /// Material names, as the design's materials are named.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub materials: Vec<String>,
    /// The material group as printed, at most 128 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material_group: Option<String>,
    /// Material thickness, mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness_mm: Option<WeldLimitsParams>,
    /// Outside diameter of pipes, mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outside_diameter_mm: Option<WeldLimitsParams>,
}

/// The form a filler comes in.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WeldFillerForm {
    Rod,
    Wire,
    CoveredElectrode,
}

/// A filler. Each text is one plain line of at most 128 bytes.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldFillerParams {
    /// Its designation, which a weld takes as its `filler`: e.g. "ISO 14341-A G 3Si1". Its ISO 9606-1 filler group may stand
    /// behind it ("ER70S-6 FM1"), and is then compared with a welder's certificate.
    pub designation: String,
    /// rod, wire or covered_electrode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub form: Option<WeldFillerForm>,
    /// Maker and trade name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product: Option<String>,
    /// Its diameter, mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diameter_mm: Option<f64>,
    /// Drying, storage and handling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handling: Option<String>,
    /// Density of the deposited metal, kg/m³, which a weld takes as its `density`, for its mass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub density: Option<f64>,
}

/// One run, or several alike, as printed. Each text is one plain line of at most 64 bytes.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldRunParams {
    /// Which run: "1", "2 to n".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    /// Its ISO 4063 process.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<String>,
    /// Size of its filler.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filler_size: Option<String>,
    /// Current, e.g. "180 to 220 A".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    /// Voltage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voltage: Option<String>,
    /// Type of current and polarity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polarity: Option<String>,
    /// Wire feed speed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wire_feed: Option<String>,
    /// Travel speed, or the run-out length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub travel_speed: Option<String>,
    /// Heat input or arc energy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heat_input: Option<String>,
    /// Mode of metal transfer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transfer_mode: Option<String>,
    /// Tungsten electrode, type and size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tungsten: Option<String>,
}

/// A welding procedure as the user's own document gives it (the fields of ISO 15609-1:2019). Each
/// text is one plain line. The app derives nothing from it and never says it is qualified.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldProcedureParams {
    /// Its number, which its welds carry as `wps`: at most 64 bytes, e.g. "WPS-017".
    pub number: String,
    /// The manufacturer it belongs to, at most 128 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub manufacturer: Option<String>,
    /// The qualification record or other document it rests on, at most 128 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wpqr: Option<String>,
    /// A preliminary procedure (pWPS), not yet qualified. Default: false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub preliminary: bool,
    /// What it covers.
    #[serde(default)]
    pub cover: WeldCoverParams,
    /// Its filler.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filler: Option<WeldFillerParams>,
    /// Backing: method, material and size, at most 128 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backing: Option<String>,
    /// Back gouging, at most 128 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub back_gouging: Option<String>,
    /// Weld preparation and cleaning, at most 256 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preparation: Option<String>,
    /// Shielding gas, at most 128 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shielding_gas: Option<String>,
    /// Backing gas, at most 128 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backing_gas: Option<String>,
    /// Pre-heating temperature. A weld takes it with `interpass` as its treatment's pre-heat, "min
    /// 100 °C, interpass max 250 °C": at most 64 bytes together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preheat: Option<String>,
    /// Interpass temperature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interpass: Option<String>,
    /// Pre-heat maintenance temperature, at most 128 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preheat_maintenance: Option<String>,
    /// Post-heating for hydrogen release, at most 128 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub postheat: Option<String>,
    /// Post-weld heat treatment, at most 128 bytes, which a weld takes as its treatment's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pwht: Option<String>,
    /// Its runs, at most 256.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<WeldRunParams>,
    /// The quality level its welds take, as weld.create's quality: e.g. "ISO 5817-C".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    /// Anything else, at most 256 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Enter a welding procedure in the design, or replace the one of its number.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldProcedureSetParams {
    /// The whole procedure.
    pub procedure: WeldProcedureParams,
    /// Where it is a copy from a weld library: that library's mark of it, 32 hexadecimal digits.
    pub origin: Option<String>,
}
/// The procedure entered. No weld was changed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldProcedureSaved {
    pub number: String,
    /// Whether the design had one of this number.
    pub replaced: bool,
    /// The welds that name it, and in which settings each differs from it now.
    pub welds: Vec<WeldOfProcedure>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// A weld that names a procedure.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldOfProcedure {
    /// The weld, by the identity weld.create returned.
    pub id: u64,
    /// Its label, else W and its number.
    pub name: String,
    /// The settings that are not as the procedure gives them (process, position, quality, filler,
    /// density, treatment); empty when it is as the procedure says.
    pub differs: Vec<String>,
}
/// Remove the design's copy of a welding procedure.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldProcedureDeleteParams {
    /// The procedure's number.
    pub number: String,
}
/// The procedure removed. The welds that name it stay as they are.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldProcedureDeleted {
    pub deleted: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// List the design's welding procedures, each with the welds that name it. Read only.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldProcedureListParams {}
/// The design's welding procedures.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldProcedures {
    pub procedures: Vec<WeldProcedureEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
/// One procedure of the design.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldProcedureEntry {
    #[schemars(with = "WeldProcedureParams")]
    pub procedure: WeldProcedure,
    /// The welds that name it, and in which settings each differs from it.
    pub welds: Vec<WeldOfProcedure>,
}
/// Give welds what a procedure of the design says.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WeldProcedureApplyParams {
    /// The procedure's number.
    pub number: String,
    /// The welds, by the identities weld.create returned, at most 1000; left out: every weld that names the
    /// procedure.
    #[serde(default)]
    #[schemars(length(max = 1000))]
    pub ids: Option<Vec<u64>>,
}
/// The welds that are now as the procedure says.
#[derive(Debug, Serialize, JsonSchema)]
pub struct WeldProcedureApplied {
    pub number: String,
    pub applied: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_warnings: Vec<String>,
}
