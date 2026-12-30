//! Welds: saved and undoable, with no timeline feature. Each weld that builds has its beads drawn,
//! display only ([`crate::weld_beads`]): they are not bodies.
use super::CommandSpec;
use super::remove_history::{FrozenPayload, try_freeze_native};
use crate::params::{bad, req_expr};
use crate::schema::weld::{
    WeldBodyMade, WeldCopied, WeldCopyParams, WeldCreateParams, WeldCreated, WeldDeleteParams, WeldDeleted, WeldDesignStandard,
    WeldDesignStandardParams, WeldEditParams, WeldEdited, WeldExecutionClass, WeldExecutionClassParams, WeldNotConverted, WeldSequence,
    WeldSequenceParams, WeldSequenceStep, WeldSizeMeasured, WeldSizeUpToParams, WeldStatusEntry, WeldStatusKind, WeldStatusNote, WeldStatusParams,
    WeldStatuses, WeldSuppressParams, WeldSuppressed, WeldSymbolDeleteParams, WeldSymbolDeleted, WeldSymbolLookParams, WeldSymbolLooked,
    WeldSymbolPlaceParams, WeldSymbolPlaced, WeldSymbolVisibility, WeldSymbolVisibilityParams, WeldToBodiesParams, WeldsToBodies,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};
use serde_json::Value;
use solidcraft_doc::expr::Kind;
use solidcraft_doc::weld::{MAX_WELDS, WeldPick, WeldRecord, WeldSettings};
use solidcraft_doc::weld_build::CornerMeet;
use solidcraft_doc::weld_symbol_place::Placement;
/// The AWS weld symbol standard, as `symbol_standard` names it: it calls a fillet out by its leg.
const AWS: &str = "aws_a2_4_2020";
const COPY: TypedContract<WeldCopyParams> = TypedContract::new();
const CREATE: TypedContract<WeldCreateParams> = TypedContract::new();
const DELETE: TypedContract<WeldDeleteParams> = TypedContract::new();
const EDIT: TypedContract<WeldEditParams> = TypedContract::new();
const STANDARD: TypedContract<WeldDesignStandardParams> = TypedContract::new();
const EXECUTION_CLASS: TypedContract<WeldExecutionClassParams> = TypedContract::new();
const SEQUENCE: TypedContract<WeldSequenceParams> = TypedContract::new();
const SIZE_UP_TO: TypedContract<WeldSizeUpToParams> = TypedContract::new();
const STATUS: TypedContract<WeldStatusParams> = TypedContract::new();
const SYMBOL_PLACE: TypedContract<WeldSymbolPlaceParams> = TypedContract::new();
const SUPPRESS: TypedContract<WeldSuppressParams> = TypedContract::new();
const TO_BODIES: TypedContract<WeldToBodiesParams> = TypedContract::new();
const SYMBOL_DELETE: TypedContract<WeldSymbolDeleteParams> = TypedContract::new();
const SYMBOL_LOOK: TypedContract<WeldSymbolLookParams> = TypedContract::new();
const SYMBOL_VISIBILITY: TypedContract<WeldSymbolVisibilityParams> = TypedContract::new();
pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("weld.create", "Weld", crate::checked!("weld.create", create)).begins_edit()
        .at("WELDMENTS", "CREATE").icon("weld").contract(&CREATE).output(output_schema_for::<WeldCreated>)
        .params("weld_type: fillet|butt|edge|plug|spot|seam|stud|surfacing|tack; replace?: weld id an edit replaces; size?: type-specific {a,z,z1,z2,h,h2,s,d,w,t,l,e: length expr, a bare number in the design's unit; n: positive integer}; face2?: a fillet's second half's face (flat|convex|concave) with different_halves; picks?: grouped exact references; side?: arrow|other; process?: ISO 4063 text (135, 131-D, 522+15); position?: PA..PK; quality?: e.g. ISO 5817-C; wps?, tail_text?, filler?: text; treatment?: {preheat?, pwht?: text, low_hydrogen?: bool}; ndt?: {methods: {VT|PT|MT|UT|RT: extent %}, note?}; density?, overlap?: optional expressions; spans?: {count,length_mm,pitch_mm}; symbol_standard?: iso2553_2019_a|iso2553_2019_b|aws_a2_4_2020; groove?, penetration?, root?, tack_mode?: names; root_gap?: length; pass_height?: length, each layer no taller; passes_vertical?: bool, layers side by side; add_fillet?: bool; ends?, last_end?, spot_look?, reference_plane?: names; nugget_depth?: seam nugget depth, fraction of each sheet (0..1, default 0.5); symbol?: settings symbol; symbol_look?: the 3D symbol's look, as weld.symbol.look's look → id, number"),
    CommandSpec::new("weld.copy", "Copy Weld", crate::checked!("weld.copy", copy))
        .icon("weld").contract(&COPY).output(output_schema_for::<WeldCopied>)
        .params("id: the weld to copy; parts?: {old part name: new part name}, a part not named stays; offset?: [x,y,z] mm, the copy moved; mirror?: {point: [x,y,z], normal: [x,y,z]}, the copy mirrored about that plane (offset or mirror, or neither with parts: in place on other parts) → id, number. Each pick is found again where its point lands on its part; one undo step"),
    CommandSpec::new("weld.delete", "Delete Weld", crate::checked!("weld.delete", delete))
        .icon("delete").contract(&DELETE).output(output_schema_for::<WeldDeleted>)
        .params("id?: weld graphic identity; ids?: several, removed in one undo step → deleted (the first), all? (when several)"),
    CommandSpec::new("weld.suppress", "Suppress Weld", crate::checked!("weld.suppress", suppress))
        .icon("suppress").contract(&SUPPRESS).output(output_schema_for::<WeldSuppressed>)
        .params("ids: weld graphic identities; suppressed: bool (true: no bead built or drawn, no symbol; false: back) → ids, suppressed"),
    CommandSpec::new("weld.to_bodies", "Convert Welds to Bodies", crate::checked!("weld.to_bodies", to_bodies)).begins_edit()
        .icon("body").contract(&TO_BODIES).output(output_schema_for::<WeldsToBodies>)
        .params("ids?: weld identities (else every weld) → converted: [{weld, feature, body, material?}], a base feature per bead holding a copy of it, an ordinary body that does not follow the weld or its parts; material: a design material of the weld's density now, left out for a weld with no density, whose bodies are given no material; skipped: [{id, name, why}]. The welds stay, their own beads not drawn while the bodies are there. One undo step; refused when none can be converted"),
    CommandSpec::new("weld.symbol.delete", "Delete Weld Symbol", crate::checked!("weld.symbol.delete", symbol_delete))
        .icon("delete").contract(&SYMBOL_DELETE).output(output_schema_for::<WeldSymbolDeleted>)
        .params("ids: weld graphic identities; restore?: bool, the symbols come back → ids, deleted; the beads stay"),
    CommandSpec::new("weld.edit", "Edit Welds", crate::checked!("weld.edit", edit))
        .icon("weld").contract(&EDIT).output(output_schema_for::<WeldEdited>)
        .params("ids: weld identities (1..1000); set?: {process?, position?, quality?, wps?, filler?, tail_text?, ndt?} as weld.create takes them; clear?: names of those fields to remove → edited: ids. All welds or none, one undo step; a symbol built from a weld's settings follows them, one given its own stays"),
    CommandSpec::new("weld.execution_class", "Execution Class", crate::checked!("weld.execution_class", execution_class))
        .icon("weld").contract(&EXECUTION_CLASS).output(output_schema_for::<WeldExecutionClass>)
        .params("class?: EXC1|EXC2|EXC3|EXC4, sets the design's execution class to EN 1090-2; clear?: true removes it; neither: reads it → execution_class (null when none). The class is saved as given; nothing is derived from it"),
    CommandSpec::new("weld.standard", "Weld Standard", crate::checked!("weld.standard", standard))
        .icon("weld").contract(&STANDARD).output(output_schema_for::<WeldDesignStandard>)
        .params("standard?: iso2553_2019_a|iso2553_2019_b|aws_a2_4_2020, sets the design's weld symbol standard: every weld's symbol_standard is rewritten to it in one undo step, under AWS a fillet sized by its throat a taking the equal leg z = a·√2 (refused, naming the weld, when one has no symbol under it), a new weld takes it when it names none and is refused when it names another; clear?: true removes it, only in a design with no welds; neither: reads it → standard (null when none)"),
    CommandSpec::new("weld.sequence", "Weld Sequence", crate::checked!("weld.sequence", sequence))
        .icon("weld").contract(&SEQUENCE).output(output_schema_for::<WeldSequence>)
        .params("order?: weld identities, each once, first made first: the design's weld sequence (welds left out have no place in it; [] or clear: true removes it); neither: reads it → sequence: [{step, id, weld}] in order"),
    CommandSpec::new("weld.size_up_to", "Size Up To", crate::checked!("weld.size_up_to", size_up_to))
        .icon("weld").noundo().read_only().contract(&SIZE_UP_TO).output(output_schema_for::<WeldSizeMeasured>)
        .params("weld: weld.create's parameters (its line picks name the joint; its sizes are not read); size: z|a|z1|z2 (fillet); target: an edge, face or fixed point (a vertex) pick → value_mm, measured once, nothing saved"),
    CommandSpec::new("weld.status", "Weld Status", crate::checked!("weld.status", status))
        .icon("weld").noundo().read_only().contract(&STATUS).output(output_schema_for::<WeldStatuses>)
        .params("id?: one weld's identity (else every weld) → welds: [{id, number, status: built|no_longer_fits|lost|ambiguous|failed|suppressed, why?, notices?, size?, fits_mm?, part?, faces?, last_good_shape?: true when its bead on show is its last good shape, drawn in the error colour}], each weld found again by its picks' names on the parts as they are now; notices: a built weld's builder's words about it (a gap bridged, a leg cut short); nothing saved"),
    CommandSpec::new("weld.symbol.place", "Move Weld Symbol", crate::checked!("weld.symbol.place", symbol_place))
        .icon("move").contract(&SYMBOL_PLACE).output(output_schema_for::<WeldSymbolPlaced>)
        .params("id: weld graphic identity; offset?: [x,y,z] mm, the symbol's elbow from its arrow in the weld's frame (along the run, toward the leader's side, across both), moving with the parts; along?: 0..1, where the arrow lands along the run; reset?: bool, back to the default place first → id, offset?, along?"),
    CommandSpec::new("weld.symbol.look", "Weld Symbol Look", crate::checked!("weld.symbol.look", symbol_look))
        .icon("weld").contract(&SYMBOL_LOOK).output(output_schema_for::<WeldSymbolLooked>)
        .params("id?: weld graphic identity (left out: the design's default look, which every symbol takes where its own leaves a part unset); look?: {colour?: [r,g,b] 0..255, line_width?: screen points 0.1..10, font?: proportional|monospace|{named: an installed font's family name}, font_size?: screen points 4..72, scales the whole symbol}, replacing the look there; left out or {}: back to the default → id?, look?"),
    CommandSpec::new("weld.symbol.visibility", "Show or Hide Weld Symbols", crate::checked!("weld.symbol.visibility", symbol_visibility))
        .icon("eye").contract(&SYMBOL_VISIBILITY).output(output_schema_for::<WeldSymbolVisibility>)
        .params("ids: [weld graphic identity], 1..10000, each once; visible: bool → changed: [ids whose symbol changed], visible; each weld's symbol in the 3D view on its own, beside the Weld Symbols kind's eye that shows or hides them all; one undo step, none when nothing changes"),
];
/// What a symbol drawing saves with a weld.
type Symbol = solidcraft_feature_weld::symbol_drawing::Weld;

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let (mut settings, symbol, replace) = parse(s, p)?;
    // a butt weld with no groove named takes the one its plates are cut to, as the Weld panel
    // reads it (BF03: square plates 6 apart were held to a V's 4 mm gap)
    if p.get("groove").is_none_or(Value::is_null)
        && settings.weld_type == "butt"
        && settings.picks.values().any(|group| !group.is_empty())
        && let Ok(state) = s.world_state()
        && let Some(groove) = crate::weld_beads::weld_groove_shape(&settings, &state)
    {
        settings.groove = groove.into();
    }
    create_parsed(s, settings, symbol, replace)
}

/// The weld settings `weld.create` with `p` saves (sizes evaluated, checked), without building
/// its bead: the Weld panel's preview builds them as it is filled in.
pub(crate) fn settings_of(s: &Session, p: &Value) -> Result<WeldSettings> {
    parse(s, p).map(|(settings, ..)| settings)
}

/// `p` as weld.create's settings, its symbol and the weld it replaces.
fn parse(s: &Session, p: &Value) -> Result<(WeldSettings, Option<Symbol>, Option<u64>)> {
    const CMD: &str = "weld.create";
    // Deserialize the contract even in schema-off mode: wrong types must never turn into defaults.
    let _: WeldCreateParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    // the weld an edit replaces is not a setting: taken out before main's settings_from reads them
    let replace = p.get("replace").and_then(Value::as_u64);
    let mut p = p.clone();
    if let Some(raw) = p.as_object_mut() {
        raw.remove("replace");
    }
    let (mut settings, mut symbol) = settings_from(s, CMD, &p)?;
    // the old key sharp_mitre: corners mitred, unless corners are named (ruling of 18 Dec)
    if settings.sharp_mitre && settings.corners.is_empty() && matches!(settings.weld_type.as_str(), "fillet" | "edge") {
        settings.corners = "mitred".into();
    }
    if let Some(saved) = replace.and_then(|id| s.doc.welds.iter().find(|w| w.id == id)) {
        keep_unsaid(&mut settings, &saved.settings, |key| p.get(key).is_none());
        // (the symbol was made before: its tail names what lies in the root)
        if settings.root_insert.is_some() && p.get("symbol").is_none_or(Value::is_null) {
            symbol = settings.symbol().ok();
        }
    }
    // a pick's point lies on the drawn edge or faces, up to their chord off a curved one: put on
    // the exact edge or face here, so preview and weld.create read the same settings (F11)
    if settings.picks.values().flatten().any(|p| p.body.is_some())
        && let Ok(state) = s.world_state()
    {
        solidcraft_doc::weld_follow::snap_picks(&mut settings, &state);
    }
    Ok((settings, symbol, replace))
}

/// What an edit (`replace`) keeps of the weld `saved` it replaces, where its parameters leave it
/// `unsaid`: the settings the Weld panel has no box for, and those weld.create has no parameter
/// for. A setting of one weld type stays only with that type, and the stretch and the run of its
/// joint only with the picks they were read from.
fn keep_unsaid(new: &mut WeldSettings, saved: &WeldSettings, unsaid: impl Fn(&str) -> bool) {
    new.tolerances = saved.tolerances.clone();
    new.all_around_kept_off = saved.all_around_kept_off;
    let picked = |s: &WeldSettings| -> Vec<(String, Option<String>, Option<usize>)> {
        let groups = s.picks.iter().filter(|(group, _)| group.as_str() != "start");
        groups.flat_map(|(group, picks)| picks.iter().map(move |p| (group.clone(), p.body.clone(), p.index))).collect()
    };
    if picked(new) == picked(saved) {
        (new.stretch, new.contact) = (saved.stretch, saved.contact);
    }
    if unsaid("treatment") {
        new.treatment = saved.treatment.clone();
    }
    if unsaid("merge_crossing") {
        new.merge_crossing = saved.merge_crossing;
    }
    if new.weld_type != saved.weld_type {
        return;
    }
    // the shape of its projections, while it is a projection weld
    if unsaid("projection") && new.process.as_deref().is_some_and(|p| p.starts_with("23")) {
        new.projection = saved.projection;
    }
    if unsaid("nugget_depth") {
        new.nugget_depth = saved.nugget_depth;
    }
    // (another process may press the sheets, where neither is anything: refused, [`not_built`])
    if solidcraft_doc::weld_build::melts_sheets(new) {
        if unsaid("fusion_depth") {
            new.fusion_depth = saved.fusion_depth;
        }
        if unsaid("fusion_shape") {
            new.fusion_shape = saved.fusion_shape.clone();
        }
    }
    if solidcraft_doc::weld_build::presses_seam(new) && unsaid("seam_pitch") {
        new.seam_pitch = saved.seam_pitch;
    }
    // (drawn only where the weld has a depth: refused on another, [`not_built`])
    if unsaid("penetration_shown") && (new.weld_type == "butt" || new.size.contains_key("s")) {
        new.penetration_shown = saved.penetration_shown;
    }
    // (a smooth layer's: refused beside a row width, [`not_built`])
    if unsaid("smooth_edges") && !new.size.contains_key("w") {
        new.smooth_edges = saved.smooth_edges.clone();
    }
    // (where its joint can still have it: refused on another, [`not_built`])
    if unsaid("root_insert") && saved.root_insert.is_some() {
        let kept = WeldSettings { root_insert: saved.root_insert.clone(), ..new.clone() };
        if insert_misplaced(&kept).is_none() {
            new.root_insert = kept.root_insert;
        }
    }
    if unsaid("root_insert_note") && new.root_insert.is_some() && new.root_insert == saved.root_insert {
        new.root_insert_note = saved.root_insert_note.clone();
    }
    if new.path.is_none() && saved.path.is_none() {
        if unsaid("root_gap") {
            new.root_gap = saved.root_gap;
        }
        if unsaid("add_fillet") {
            new.add_fillet = saved.add_fillet;
        }
    }
    // the added fillet's size, and an edge weld's bulge `c`
    let sizes: &[&str] = match new.weld_type.as_str() {
        // (sized by the other of the two now: the saved one goes)
        "butt" if new.add_fillet && !["a", "z"].iter().any(|key| new.size.contains_key(*key)) => &["a", "z"],
        "edge" => &["c"],
        _ => &[],
    };
    for key in sizes {
        if let Some(&value) = saved.size.get(*key) {
            new.size.entry((*key).to_owned()).or_insert(value);
        }
    }
    // a spot's id in the system it came from is kept for good, with its point
    let old: Vec<_> = saved.picks.values().flatten().filter(|p| p.source.is_some()).collect();
    for pick in new.picks.values_mut().flatten().filter(|p| p.point.is_some() && p.source.is_none()) {
        pick.source = old.iter().find(|p| p.point == pick.point).and_then(|p| p.source.clone());
    }
}

/// Why the root of `settings` cannot have the spacer or the insert it names. A spacer lies between the edges of a groove
/// welded from both sides, an insert melts into the root bead of one welded from one side, whose far side then has no
/// other sign (ISO 2553:2019 Table 3 No. 8 and 9).
fn insert_misplaced(settings: &WeldSettings) -> Option<String> {
    let insert = settings.root_insert.as_deref()?;
    // (on a sketch a double groove is welded on both faces)
    let both = settings.both_sides || (settings.path.is_some() && matches!(settings.groove.as_str(), "x" | "k" | "uu" | "jj"));
    if settings.weld_type != "butt" {
        return Some("`root_insert`: a spacer or a consumable insert lies in a butt weld's root (ISO 2553:2019 Table 3 No. 8 and 9)".into());
    }
    match insert {
        "spacer" if !both => {
            Some("`root_insert` spacer: a spacer lies between the edges of a butt weld on both sides (ISO 2553:2019 Table 3 No. 8)".into())
        }
        "consumable" if both || settings.penetration == "partial" => Some(
            "`root_insert` consumable: it melts into the root bead of a full penetration butt weld on one side (ISO 2553:2019 Table 3 No. 9)".into(),
        ),
        "consumable" if !matches!(settings.root.as_str(), "as_welded" | "melt_through") => {
            Some("`root_insert` consumable: it makes the root bead itself; leave out the backing".into())
        }
        _ => None,
    }
}

/// Why a setting `settings` names cannot be built as asked, naming its key: a setting is built or
/// refused, never taken and dropped (item 12, rulings of 18 Dec). Only weld.create asks: saved
/// designs open as they are.
pub(crate) fn not_built(settings: &WeldSettings) -> Option<String> {
    let kind = settings.weld_type.as_str();
    let shaped = |end: &str| end != "square";
    if let Some(key) = [("ends", Some(settings.ends.as_str())), ("last_end", settings.last_end.as_deref())]
        .into_iter()
        .find_map(|(key, end)| end.filter(|e| shaped(e)).map(|_| key))
        && !matches!(kind, "fillet" | "edge")
    {
        return Some(match kind {
            "butt" => format!("`{key}`: a butt weld keeps its full throat out to its ends (BS EN 1090-2:2008 7.5.9.1), so its ends are square"),
            "surfacing" => format!(
                "`{key}`: a surfacing layer is given by its thickness over the area it covers (AWS A2.4:2012 clause 15), so its ends are square"
            ),
            _ => format!("`{key}`: only fillet and edge welds have tapered or rounded ends"),
        });
    }
    if solidcraft_doc::weld::BACKING_ROOTS.contains(&settings.root.as_str()) {
        return Some(format!("`root` {}: backing strips are not modelled; the root is as welded, melt-through or a backing run", settings.root));
    }
    if settings.root != "as_welded" && kind != "butt" {
        return Some(if matches!(kind, "spot" | "seam") {
            format!(
                "`root` {}: a spot or seam weld is sized where the sheets meet (ISO 2553:2019 5.8, 5.9); melt-through is for a weld made from one side through the joint (AWS A2.4:2012 6.13)",
                settings.root
            )
        } else {
            format!("`root` {}: a root finish belongs to a butt weld", settings.root)
        });
    }
    if settings.smooth_edges.is_some() && (kind != "surfacing" || settings.size.contains_key("w")) {
        return Some("`smooth_edges`: edges are chosen for a surfacing weld's smooth layer; leave the row width `w` out for one".into());
    }
    if settings.projection.is_some() && !settings.process.as_deref().is_some_and(|p| p.starts_with("23")) {
        return Some("`projection`: long and ring projections belong to a projection weld, process 23".into());
    }
    if settings.seam_pitch.is_some() && !solidcraft_doc::weld_build::presses_seam(settings) {
        return Some(
            "`seam_pitch`: only a resistance seam (`process` 22) is laid as single spots; for spots of another process use a spot weld".into(),
        );
    }
    if let Some(why) = insert_misplaced(settings) {
        return Some(why);
    }
    if (settings.fusion_depth.is_some() || settings.fusion_shape.is_some()) && !solidcraft_doc::weld_build::melts_sheets(settings) {
        return Some(
            "`fusion_depth`, `fusion_shape`: they belong to a spot or seam weld that melts through its sheets: an arc (1x), friction stir (43), electron beam (51) or laser (52) `process`".into(),
        );
    }
    if settings.root_gap.is_some() && kind != "butt" {
        return Some("`root_gap`: a root gap belongs to a butt weld's groove".into());
    }
    let other_blended = settings.other_side.as_ref().is_some_and(|o| o.blend_toes && !matches!(o.weld_type.as_str(), "fillet" | "butt"));
    if other_blended || (settings.blend_toes && !matches!(kind, "fillet" | "butt")) {
        return Some("`blend_toes`: toes are blended on fillet and butt welds (ISO 2553:2019 Table 3 No. 4)".into());
    }
    if settings.overlap.is_some() && !(kind == "surfacing" || (settings.blend_toes && matches!(kind, "fillet" | "butt"))) {
        return Some(if kind == "seam" {
            "`overlap`: a seam weld is given by its width c (ISO 2553:2019 5.9); how far the sheets overlap comes from the parts".into()
        } else {
            "`overlap`: an overlap is a surfacing layer's between its rows, or blended toes' over the parts".into()
        });
    }
    // drawn as part of the bead where the weld has a depth: a butt's, or the s of a fillet or an
    // edge weld (ruling 3 of 18 Dec)
    let deep = kind == "butt" || (matches!(kind, "fillet" | "edge") && settings.size.contains_key("s"));
    if settings.penetration_shown && !deep {
        return Some(format!(
            "`penetration_shown`: a {kind} weld's penetration is drawn with its bead where its depth s is given (fillet, edge) or on a butt weld"
        ));
    }
    if settings.staggered && settings.both_sides && settings.other_side.is_some() {
        return Some(
            "`staggered`: lengths are staggered where both sides are the same weld; give each side its own `spans`, or leave `other_side` out".into(),
        );
    }
    if settings.sharp_mitre && !matches!(kind, "fillet" | "edge") {
        return Some("`sharp_mitre`: corners are turned by fillet and edge welds".into());
    }
    None
}

/// The other side `settings` ask for that the builder would drop, in words ([`not_built`]). Asked
/// once a seam's clicks gave it its path.
fn other_side_dropped(settings: &WeldSettings) -> Option<String> {
    let kind = settings.weld_type.as_str();
    // a seam guided by a sketch is one weld that joins its sheets, with no other side to weld
    let own = settings.other_side.is_some();
    if settings.path.is_some() && kind == "seam" && own {
        return Some("`other_side`: a seam weld along a sketch is one weld that joins its sheets: leave `other_side` out".into());
    }
    // along a sketch the types that float are laid on one side; a double groove is prepared, and
    // built, from both faces as it is
    let floats = settings.path.is_some() && matches!(kind, "fillet" | "butt" | "edge" | "tack" | "surfacing");
    let double = kind == "butt" && matches!(settings.groove.as_str(), "x" | "k" | "uu" | "jj");
    if floats && double && own {
        return Some(format!(
            "`other_side`: a groove {} along a sketch is built with the same shape on both faces: leave `other_side` out, or add each side's weld as a weld of its own",
            settings.groove
        ));
    }
    if floats && !double && (own || settings.both_sides) {
        let key = if own { "other_side" } else { "both_sides" };
        let same = match kind {
            "butt" if own => ", or take groove x, k, uu or jj, without `other_side`, for the same shape on both sides",
            "butt" => ", or take groove x, k, uu or jj for the same shape on both sides",
            _ => "",
        };
        return Some(format!("`{key}`: a weld along a sketch is built on one side only: add the other side's weld as a weld of its own{same}"));
    }
    if own && !settings.both_sides {
        return Some("`other_side`: the other side's own weld is built only on a weld with `both_sides` on: this one has it off".into());
    }
    None
}

/// Keeps `expr` under `field` when it names a parameter, so the weld follows it (#24180 W35).
fn keep(expressions: &mut serde_json::Map<String, Value>, field: String, expr: &solidcraft_doc::Expr) {
    if !solidcraft_doc::expr::references(expr.as_str()).is_empty() {
        expressions.insert(field, Value::String(expr.as_str().trim().to_owned()));
    }
}

/// The sizes of the weld `raw` (weld.create's parameters, or its `other_side`) evaluated, and its
/// face: omitted sizes are just its type's basic fields, never the fillet default.
/// `expressions` keeps those that name a parameter, each under `prefix` and `size.<key>`.
fn sized(
    s: &Session,
    cmd: &str,
    raw: &mut serde_json::Map<String, Value>,
    tack_mode: Option<&str>,
    expressions: &mut serde_json::Map<String, Value>,
    prefix: &str,
) -> Result<()> {
    // the defaults in millimetres whatever the design's unit (a bare size is in the design's)
    if !raw.contains_key("size") {
        let sizes = match raw.get("weld_type").and_then(Value::as_str) {
            Some("butt") => serde_json::json!({"h":"1 mm"}),
            // an edge weld's width only when asked: without it the cap spans the stack
            // (nor a weld over a contact area any size)
            Some("edge" | "interface") => serde_json::json!({}),
            Some("seam") => serde_json::json!({"w":"6 mm"}),
            // a plug's h is its face's crown or dip, 1 mm as the panel and the builder take it (h 20 was
            // saved for a 6 mm deep hole)
            // (a flat one has neither: its hole gives its size)
            Some("plug") if !matches!(raw.get("face").and_then(Value::as_str), Some("convex" | "concave")) => serde_json::json!({}),
            Some("plug") => serde_json::json!({"h":"1 mm"}),
            Some("spot" | "stud") => serde_json::json!({"d":"5 mm"}),
            Some("surfacing") => serde_json::json!({"t":"3 mm"}),
            Some("tack") => match tack_mode {
                Some("count") => serde_json::json!({"l":"5 mm","n":4}),
                Some("points") => serde_json::json!({"l":"5 mm"}),
                _ => serde_json::json!({"l":"5 mm","e":"40 mm"}),
            },
            _ => serde_json::json!({"a":"3 mm"}),
        };
        raw.insert("size".into(), sizes);
    }
    if !raw.contains_key("face") && raw.get("weld_type").and_then(Value::as_str).is_some_and(|t| matches!(t, "butt" | "plug")) {
        raw.insert("face".into(), serde_json::json!("flat"));
    }
    if let Some(size) = raw.get("size") {
        let values = size.as_object().ok_or_else(|| bad(cmd, "size must be an object"))?;
        if values.len() > solidcraft_doc::weld::SIZE_KEYS.len() {
            return Err(bad(cmd, "too many size fields"));
        }
        let mut evaluated = serde_json::Map::new();
        for key in values.keys() {
            let expr = req_expr(cmd, size, key)?;
            let value = if key == "n" {
                super::features::typed_value(&s.doc, &expr, Kind::Unitless).map_err(|e| bad(cmd, e.to_string()))?
            } else {
                length(s, cmd, &expr)?
            };
            evaluated.insert(key.clone(), serde_json::json!(value));
            keep(expressions, format!("{prefix}size.{key}"), &expr);
        }
        raw.insert("size".into(), Value::Object(evaluated));
    }
    Ok(())
}

/// Why a weld with nothing picked and no path is refused (weld.create and the Weld panel).
pub(crate) const NO_PLACE: &str = "pick the joint first: a weld needs the faces or edges it joins, or a sketch path";

/// Whether `settings` places the weld anywhere: picks or a sketch path.
pub(crate) fn has_place(settings: &WeldSettings) -> bool {
    settings.picks.values().any(|group| !group.is_empty()) || settings.path.is_some()
}

/// The weld that already lies where `settings` would on `state` ([`solidcraft_doc::weld::place_taken`]). In a corner between
/// bends that is told by the skin of the sheet each lies level with, not by the faces picked, and how they lie there.
fn place_taken<'a>(s: &'a Session, settings: &WeldSettings, state: &solidcraft_doc::ModelState) -> Option<(&'a WeldRecord, Option<CornerMeet>)> {
    let picked = solidcraft_doc::weld::places_taken(&s.doc.welds, settings);
    let bodies: Vec<&solidcraft_doc::ModelBody> = state.bodies.iter().collect();
    let parts: Vec<(&str, _)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let meet = |weld: &WeldRecord| {
        // (only a weld in such a corner has a side saved)
        if settings.corner_sides.is_empty() || weld.settings.corner_sides.is_empty() {
            return None;
        }
        let there = solidcraft_doc::weld_follow::follow_picks(&weld.settings, &bodies).ok()?;
        solidcraft_doc::weld_build::corners_meet(settings, &there, &parts)
    };
    // (one face clicked at two feet of a fillet's joint: a weld each, W512)
    let other_foot = |weld: &WeldRecord| {
        let whole = |s: &WeldSettings| s.all_around || s.extent.is_some() || s.spans.is_some();
        if settings.weld_type != "fillet" || whole(settings) || whole(&weld.settings) {
            return false;
        }
        let Ok(there) = solidcraft_doc::weld_follow::follow_picks(&weld.settings, &bodies) else { return false };
        settings.picks.get("line").into_iter().flatten().any(|p| {
            let (Some(body), Some(index), Some(at)) = (&p.body, p.index, p.face) else { return false };
            let on = |q: &&WeldPick| q.face.is_some() && (&q.body, q.index) == (&p.body, p.index);
            let alone = [settings, &there].iter().all(|s| s.picks.values().flatten().all(|q| on(&q)));
            let theirs: Vec<[f64; 3]> = there.picks.get("line").into_iter().flatten().filter(on).filter_map(|q| q.face).collect();
            !theirs.is_empty() && theirs.iter().all(|&q| !solidcraft_doc::weld_build::one_foot_clicked(&parts, body, index, [q, at], alone))
        })
    };
    s.doc.welds.iter().find_map(|weld| match meet(weld) {
        Some(CornerMeet::Apart) => None,
        None => (picked.iter().any(|w| w.id == weld.id) && !other_foot(weld)).then_some((weld, None)),
        how => Some((weld, how)),
    })
}

fn create_parsed(s: &mut Session, mut settings: WeldSettings, symbol: Option<Symbol>, replace: Option<u64>) -> Result<Value> {
    const CMD: &str = "weld.create";
    // Validate saved references against exact topology, never the display mesh.
    if settings.picks.values().flatten().any(|pick| pick.body.is_some()) {
        let state = s.world_state().map_err(|e| bad(CMD, e.to_string()))?;
        for (group, picks) in &settings.picks {
            for (n, pick) in picks.iter().enumerate() {
                if let Some(name) = &pick.body {
                    let body = state.body(name).ok_or_else(|| bad(CMD, "picked body does not exist"))?;
                    if body.body.is_mesh() {
                        return Err(bad(CMD, "a weld topology pick requires an exact body"));
                    }
                    let exact = &body.body;
                    let face = pick.face.is_some() || (pick.edge.is_none() && ["groove", "area", "backing"].contains(&group.as_str()));
                    let count = if face { exact.face_count() } else { exact.edge_count() };
                    let Some(index) = pick.index.filter(|index| *index < count) else {
                        return Err(bad(CMD, "picked topology index does not exist"));
                    };
                    // every point must lie on what its index names, as the weld's first follow
                    // checks it: one off it (a long list running past an edge's end, part 35) is
                    // refused here, never saved to go "lost" at once
                    let what = if pick.edge.is_some() { "edge" } else { "face" };
                    if (pick.edge.is_some() || pick.face.is_some()) && !solidcraft_doc::weld_follow::saved_point_on(body, pick, index) {
                        return Err(bad(
                            CMD,
                            format!("pick {} in `{group}` is not on {what} {index} of part `{name}`: pick on the {what} itself", n + 1),
                        ));
                    }
                }
            }
        }
    }
    let (built, notes) = built_to_place(s, CMD, &mut settings, replace)?;
    // a throat still here in an AWS design has no leg that keeps it, so no callout either (W42)
    if s.doc.weld_standard.as_deref() == Some(AWS) {
        by_leg(s, &mut settings)
            .map_err(|why| bad(CMD, format!("the design's weld standard {AWS} sizes a fillet by its leg, and {why}: give its leg z")))?;
    }
    if let Some(old) = replace {
        let at = s.doc.welds.iter().position(|w| w.id == old).ok_or_else(|| bad(CMD, "the weld to replace does not exist"))?;
        let weld = &mut s.doc_mut().welds[at];
        (weld.settings, weld.symbol) = (settings, symbol);
        let (id, number) = (weld.id, weld.number);
        built.keep(s, id);
        return serde_json::to_value(WeldCreated { id, number: format!("W{number}"), notes, param_warnings: Vec::new() })
            .map_err(|e| bad(CMD, e.to_string()));
    }
    let (id, number) = add(s, CMD, settings, symbol)?;
    built.keep(s, id);
    serde_json::to_value(WeldCreated { id, number: format!("W{number}"), notes, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// The beads a weld about to be saved was built with.
enum BuiltToPlace {
    /// Built, or previewed, on this model, with the builder's notices.
    Placed(std::sync::Arc<solidcraft_doc::ModelState>, Vec<solidcraft_doc::kernel::Body>, std::sync::Arc<[solidcraft_doc::weld_build::WeldNotice]>),
    /// Still being worked out by the weld tool.
    Early(Vec<solidcraft_doc::kernel::Body>),
    /// None built: the weld edited keeps the beads it has, as its look alone changed.
    Stands,
}
impl BuiltToPlace {
    /// Kept for weld `id`, now saved, so they are not built a second time.
    fn keep(self, s: &mut Session, id: u64) {
        match self {
            Self::Placed(world, beads, notices) => s.keep_weld_beads(id, &world, beads, notices),
            Self::Early(beads) => s.keep_early_weld(id, beads),
            Self::Stands => s.restyle_weld(id),
        }
    }
}
/// The checks a weld passes before weld.create or weld.copy (`cmd`) saves it: it has a place and
/// its bead builds. Its picks get their names. Gives the beads and what the builder tells of them.
/// `replace` is the weld an edit replaces.
fn built_to_place(s: &mut Session, cmd: &str, settings: &mut WeldSettings, replace: Option<u64>) -> Result<(BuiltToPlace, Vec<String>)> {
    // A weld with neither picks nor a path (a floating weld's, T79) would only be an annotation:
    // refused, never saved as a symbol only (ruling of 18 Dec).
    if !has_place(settings) {
        return Err(bad(cmd, NO_PLACE));
    }
    if let Some(why) = not_built(settings) {
        return Err(bad(cmd, why));
    }
    // A weld placed on the model must build: one whose bead cannot is refused, never saved. (The
    // weld tool may place one it is still working out: its beads are then built in the
    // background, and the user told if they cannot be.)
    let mut notes = Vec::new();
    let state = s.world_state().map_err(|e| bad(cmd, e.to_string()))?;
    // Tangent Chain on a pick by command, as the Weld panel's picks bring it (FO44)
    solidcraft_doc::weld_path::chain_edge_picks(settings, &state);
    // a seam clicked at the ends of a guide sketch's curves follows them (SE16)
    solidcraft_doc::weld_path::seam_clicks_on_sketch(settings, &state);
    // an edited weld whose look alone changed keeps its beads and all else as saved: nothing is
    // built or measured (W120). Asked with every edge its chain brings: with the chain just turned
    // on it is another weld.
    let stands = replace.filter(|&old| s.weld_stands(old, settings, &state));
    if let Some(saved) = stands.and_then(|old| s.doc.welds.iter().find(|w| w.id == old)) {
        *settings = crate::weld_beads::look_of(&saved.settings, settings);
        return Ok((BuiltToPlace::Stands, notes));
    }
    if let Some(why) = other_side_dropped(settings) {
        return Err(bad(cmd, why));
    }
    // (built or refused, never taken and dropped)
    if replace.is_none() && !settings.corner_sides.is_empty() {
        let parts: Vec<(&str, _)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
        let clicked = WeldSettings { corner_sides: Vec::new(), ..settings.clone() };
        if solidcraft_doc::weld_build::corner_sides(&clicked, &parts).is_empty() {
            return Err(bad(cmd, "`corner_sides`: the picks name no corner between bends that this weld fills from one side"));
        }
    }
    // the welds beside it that a fillet runs on over (B42-1), for the build alone
    settings.over = s.seams_beside(settings, replace, &state);
    // the bead the weld tool previewed for exactly this weld on this model is placed as it
    // is: building it again here would hold the window for as long as the preview took
    // (either way the weld keeps the start its From/To or intermittent lengths chose, T345)
    let built = if let Some((beads, start, notices)) = s.previewed_weld_beads(settings, &state) {
        if let Some(start) = start {
            settings.picks.entry("start".into()).or_insert(start);
        }
        BuiltToPlace::Placed(state.clone(), beads, notices)
    } else if let Some(beads) = s.drafted_weld_beads(settings, &state) {
        BuiltToPlace::Early(beads)
    } else if let Some(why) = s.refused_weld(settings, &state) {
        // the preview of exactly this weld on this model was refused: said again, not built
        // again to find it out (F9)
        return Err(bad(cmd, s.weld_text(&why)));
    } else {
        // the builder's words in the design's unit (item 18)
        let (beads, told, notices) = crate::weld_beads::build_saving_start(settings, &state).map_err(|why| bad(cmd, s.weld_text(&why)))?;
        notes = told.iter().map(|n| s.weld_text(n)).collect();
        BuiltToPlace::Placed(state.clone(), beads, notices)
    };
    // saved with their names, so a later move or edit of the parts finds them (SY20: a moved
    // web left its unnamed edge pick "not where it was picked", lost)
    let parts: Vec<&solidcraft_doc::ModelBody> = state.bodies.iter().collect();
    solidcraft_doc::weld_follow::name_new_picks(settings, &parts);
    // (and with the sketch point it is, W89)
    solidcraft_doc::weld_follow::tie_sketch_points(settings, &state);
    settings.over.clear();
    Ok((built, notes))
}
/// A new weld with `settings` and `symbol` added to the design, its id and number: weld.create's
/// and weld.copy's checks on the design's limits and on spot ids.
fn add(s: &mut Session, cmd: &str, settings: WeldSettings, symbol: Option<Symbol>) -> Result<(u64, u32)> {
    if s.doc.welds.len() >= MAX_WELDS {
        return Err(bad(cmd, "too many weld graphics"));
    }
    // A source id names one spot in the design: existing welds stay as they are.
    if let Some((weld, source)) = solidcraft_doc::weld::source_taken(&s.doc.welds, &settings) {
        return Err(bad(cmd, format!("the source id {source} is already on a point of weld {}", weld.name())));
    }
    // two welds in exactly the same place (pg2-1 #4): the one there is edited instead
    let state = s.world_state().map_err(|e| bad(cmd, e.to_string()))?;
    if let Some((weld, how)) = place_taken(s, &settings, &state) {
        if how == Some(CornerMeet::TooDeep) {
            let name = weld.name();
            return Err(bad(cmd, format!("weld {name} lies here from the other side: both together are deeper than the sheet is thick")));
        }
        return Err(bad(cmd, format!("weld {} is already here, on the same side: edit it instead", weld.name())));
    }
    let number = solidcraft_doc::weld::next_number(&s.doc.welds).ok_or_else(|| bad(cmd, "too many weld numbers"))?;
    if s.doc.next_item_id()? > solidcraft_doc::MAX_FEATURE_ID {
        return Err(bad(cmd, "too many document identities"));
    }
    let id = s.doc_mut().allocate_id()?;
    s.doc_mut().welds.push(WeldRecord { id, number, label: None, settings, symbol, symbol_place: None, suppressed: false, symbol_deleted: false });
    Ok((id, number))
}
/// Copy a weld moved by an offset or mirrored about a plane, onto the same or other parts
/// (#24180 W59): its settings and symbol, each pick found again where its point lands
/// ([`solidcraft_doc::weld_copy`]). It is held to weld.create's checks: a copy whose bead does not
/// build there is refused. The copy gets the next number; one undo step.
fn copy(s: &mut Session, p: &Value) -> Result<Value> {
    use solidcraft_doc::weld_copy::{Placing, copied};
    const CMD: &str = "weld.copy";
    let params: WeldCopyParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let record = s.doc.welds.iter().find(|w| w.id == params.id).ok_or_else(|| bad(CMD, "weld graphic does not exist"))?;
    let (settings, symbol) = (record.settings.clone(), record.symbol.clone());
    let xyz = |p: &crate::schema::types::Point3| [p.0.x, p.0.y, p.0.z];
    let placing = match (&params.offset, &params.mirror) {
        (Some(d), None) => Placing::Offset(xyz(d)),
        (None, Some(m)) => Placing::Mirror { point: xyz(&m.point), normal: [m.normal.0.x, m.normal.0.y, m.normal.0.z] },
        (None, None) if !params.parts.is_empty() => Placing::Offset([0.0; 3]),
        (None, None) => {
            return Err(bad(CMD, "give an offset, a mirror plane or other parts: a copy in place on its own parts welds the joint twice"));
        }
        (Some(_), Some(_)) => return Err(bad(CMD, "give an offset or a mirror plane, not both")),
    };
    let state = s.world_state().map_err(|e| bad(CMD, e.to_string()))?;
    let mut settings = copied(&settings, &params.parts, placing, &state).map_err(|e| bad(CMD, e))?;
    let (built, notes) = built_to_place(s, CMD, &mut settings, None)?;
    let (id, number) = add(s, CMD, settings, symbol)?;
    built.keep(s, id);
    serde_json::to_value(WeldCopied { id, number: format!("W{number}"), notes, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// A fillet weld's size measured up to a picked edge, face or vertex (T355, the Size tab's "Up to"
/// button): once, as a number the panel writes into the size field. Nothing is saved; a refusal
/// comes back in the builder's words.
fn size_up_to(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.size_up_to";
    let _: WeldSizeUpToParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let mut weld = p.get("weld").and_then(Value::as_object).cloned().ok_or_else(|| bad(CMD, "weld must be an object"))?;
    // the weld's own sizes and symbol are not read: a size half typed never stops the measure
    weld.remove("size");
    weld.remove("symbol");
    let (mut settings, _) = settings_from(s, CMD, &Value::Object(weld))?;
    let key = p.get("size").and_then(Value::as_str).ok_or_else(|| bad(CMD, "size must be a size name"))?;
    let mut target = p.get("target").cloned().ok_or_else(|| bad(CMD, "target is required"))?;
    exact_coordinates(CMD, &mut target)?;
    let target: WeldPick = serde_json::from_value(target).map_err(|e| bad(CMD, e.to_string()))?;
    let state = s.world_state().map_err(|e| bad(CMD, e.to_string()))?;
    let mut names: Vec<&str> = settings.picks.values().flatten().chain([&target]).filter_map(|pick| pick.body.as_deref()).collect();
    names.sort_unstable();
    names.dedup();
    if names.iter().any(|name| state.body(name).is_none()) {
        return Err(bad(CMD, "picked body does not exist"));
    }
    // every part, as the bead is built: an edge's joint is with the part beside it, which no pick names
    let parts: Vec<_> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    if p.get("other_side").and_then(Value::as_bool) == Some(true) {
        settings = solidcraft_doc::weld_build::other_side_alone(&settings, &parts)
            .ok_or_else(|| bad(CMD, "other_side: the weld has no weld of its own on the other side"))?;
    }
    let value_mm = solidcraft_doc::weld_build::size_up_to(&settings, &parts, key, &target).map_err(|e| bad(CMD, e.to_string()))?;
    serde_json::to_value(WeldSizeMeasured { value_mm, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// Where the design's welds stand with their parts as they are now (T80): each found again by its
/// picks' names on the final model and built there ([`solidcraft_doc::weld_follow::follow_document`]),
/// on a copy of the design: nothing is saved, the bodies built are dropped.
fn status(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.status";
    let params: WeldStatusParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let mut doc = (*s.doc).clone();
    if let Some(id) = params.id {
        let record = doc.welds.iter().find(|w| w.id == id).cloned().ok_or_else(|| bad(CMD, "weld graphic does not exist"))?;
        doc.welds = vec![record];
    }
    let welds = statuses_of(s, doc, CMD)?;
    serde_json::to_value(WeldStatuses { welds, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}

/// Where each weld of `doc` (the session's design, or a copy holding some of its welds) stands
/// with its parts as they are now, in `doc`'s order: weld.status's entries, read by `weld.export`
/// too. Built on `doc`, which is dropped.
pub(crate) fn statuses_of(s: &Session, doc: solidcraft_doc::Document, cmd: &str) -> Result<Vec<WeldStatusEntry>> {
    use solidcraft_doc::weld_follow::{WeldStatus, follow_document};
    let state = s.world_state().map_err(|e| bad(cmd, e.to_string()))?;
    let numbers: Vec<(u32, bool)> = doc.welds.iter().map(|w| (w.number, w.suppressed)).collect();
    // the welds converted to bodies (weld.to_bodies): told as such, not built again over their
    // own body (SY17, WW8: "failed" or "built")
    let converted = s.converted_welds();
    // a weld whose beads this session holds, built from its settings on this world, is read from
    // them; only the others are followed and built (item 20: 156 welds, 44 s every status)
    let held: Vec<Option<std::sync::Arc<[solidcraft_doc::weld_build::WeldNotice]>>> =
        doc.welds.iter().map(|w| s.weld_built_on(w.id, &state)).collect();
    let saved: Vec<(u64, solidcraft_doc::weld::WeldSettings)> =
        doc.welds.iter().zip(&held).filter(|(_, h)| h.is_none()).map(|(w, _)| (w.id, w.settings.clone())).collect();
    let mut rest = doc.clone();
    rest.welds.retain(|w| saved.iter().any(|(id, _)| *id == w.id));
    for w in &mut rest.welds {
        w.settings.over = s.seams_beside(&w.settings, None, &state);
    }
    let mut followed = follow_document(&mut rest, &state).into_iter();
    let mut all = Vec::with_capacity(doc.welds.len());
    for (w, held) in doc.welds.iter().zip(held) {
        all.push(match held {
            Some(notices) => solidcraft_doc::weld_follow::DocumentWeld {
                id: w.id,
                status: WeldStatus::Built,
                built: Some(solidcraft_doc::weld_build::BuiltWeld { bodies: Vec::new(), notices: notices.to_vec() }),
                saved: false,
            },
            None => followed.next().ok_or_else(|| bad(cmd, "a weld was not followed"))?,
        });
    }
    // what was built here is kept for the next status and for the view, where it is the session's
    // own weld as it stands (also where following named or moved its picks: on this copy only,
    // which is dropped, so a weld saved with unnamed picks is followed afresh every time)
    for f in &all {
        let unchanged =
            saved.iter().any(|(id, settings)| *id == f.id && s.doc.welds.iter().any(|w| w.id == f.id && !w.suppressed && w.settings == *settings));
        if let (WeldStatus::Built, Some(built), true) = (&f.status, &f.built, unchanged)
            && !built.bodies.is_empty()
        {
            s.keep_weld_beads(f.id, &state, built.bodies.clone(), built.notices.clone().into());
        }
    }
    let welds = all
        .into_iter()
        .zip(numbers)
        .map(|(w, (number, suppressed))| {
            let mut entry = WeldStatusEntry {
                id: w.id,
                number: format!("W{number}"),
                status: WeldStatusKind::Built,
                why: None,
                notices: Vec::new(),
                size: None,
                fits_mm: None,
                part: None,
                faces: Vec::new(),
                notes: Vec::new(),
                last_good_shape: false,
            };
            entry.last_good_shape = !matches!(w.status, WeldStatus::Built) && s.weld_shows_last_good(w.id);
            match w.status {
                WeldStatus::Built => {
                    let notices = w.built.map(|b| b.notices).unwrap_or_default();
                    // a spot with no sheet under it is drawn as its mark and joins nothing: not
                    // built (WW3, 18 Dec)
                    if let Some(alone) = notices.iter().find(|n| matches!(n, solidcraft_doc::weld_build::WeldNotice::SpotJoinsNothing { .. })) {
                        (entry.status, entry.why) = (WeldStatusKind::Failed, alone.text());
                    }
                    entry.notices = solidcraft_doc::weld_build::in_words(&notices);
                    entry.notes = notices
                        .iter()
                        .filter_map(solidcraft_doc::weld_build::WeldNotice::told)
                        .map(|t| WeldStatusNote {
                            code: t.code.to_owned(),
                            values: t.values.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
                            words: t.words.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
                        })
                        .collect();
                }
                WeldStatus::NoLongerFits { why, size, fits } => {
                    (entry.status, entry.why, entry.size, entry.fits_mm) =
                        (WeldStatusKind::NoLongerFits, Some(why), Some(size.to_owned()), Some(fits));
                }
                WeldStatus::Lost(why) => (entry.status, entry.why) = (WeldStatusKind::Lost, Some(why)),
                WeldStatus::Ambiguous { why, part, faces } => {
                    (entry.status, entry.why, entry.part, entry.faces) = (WeldStatusKind::Ambiguous, Some(why), Some(part), faces);
                }
                WeldStatus::Failed(why) => (entry.status, entry.why) = (WeldStatusKind::Failed, Some(why)),
                WeldStatus::Suppressed(why) => (entry.status, entry.why) = (WeldStatusKind::Suppressed, Some(why)),
            }
            // sized by parameters whose values it cannot take (#24180 W35): it stands at its last
            // numbers, so it is not built as asked
            if let (WeldStatusKind::Built, Some(why)) = (entry.status, s.weld_not_following(w.id)) {
                (entry.status, entry.why) = (WeldStatusKind::Failed, Some(why));
                entry.notices.clear();
                entry.notes.clear();
            }
            // suppressed itself (weld.suppress, W87): found as it would build, but not built
            if suppressed {
                (entry.status, entry.why) = (WeldStatusKind::Suppressed, Some(format!("W{number} is suppressed")));
                entry.notes.clear();
            }
            if converted.contains(&w.id) {
                let why = format!("W{number} is a body now (weld.to_bodies): delete that body to lay the weld again");
                (entry.status, entry.why) = (WeldStatusKind::Converted, Some(why));
                entry.notes.clear();
            }
            // the builder's words in the design's unit (item 18); the notes' values stay mm
            entry.why = entry.why.map(|why| s.weld_text(&why));
            entry
        })
        .collect();
    Ok(welds)
}
/// A pick's point, edge and face coordinates, given as weld.create takes them, as `[x, y, z]`.
fn exact_coordinates(cmd: &str, item: &mut Value) -> Result<()> {
    for key in ["point", "edge", "face"] {
        if let Some(value) = item.get_mut(key).filter(|v| !v.is_null()) {
            let p = crate::params::vec3(value).ok_or_else(|| bad(cmd, "invalid pick coordinates"))?;
            *value = serde_json::json!([p.x, p.y, p.z]);
        }
    }
    Ok(())
}
/// The weld settings `p` describes (weld.create's parameters), its expressions evaluated and
/// validated, and the symbol it gives or its settings build.
/// `expr` as a length in millimetres, a bare number in the design's unit (an inch design's in
/// inches), as the rest of the app reads it (item 18, ruling of 18 Dec).
fn length(s: &Session, cmd: &str, expr: &str) -> Result<f64> {
    super::features::typed_value(&s.doc, &s.doc.with_design_unit(expr, Kind::Length), Kind::Length).map_err(|e| bad(cmd, e.to_string()))
}

fn settings_from(s: &Session, cmd: &str, p: &Value) -> Result<(WeldSettings, Option<solidcraft_feature_weld::symbol_drawing::Weld>)> {
    let mut raw = p.as_object().cloned().ok_or_else(|| bad(cmd, "parameters must be an object"))?;
    let symbol = raw
        .remove("symbol")
        .filter(|v| !v.is_null())
        .map(serde_json::from_value::<solidcraft_feature_weld::symbol_drawing::Weld>)
        .transpose()
        .map_err(|e| bad(cmd, e.to_string()))?;
    if let Some(symbol) = &symbol {
        symbol.validate().map_err(|e| bad(cmd, e.to_string()))?;
    }
    // Optional null has the same meaning as omission in the contract.
    raw.retain(|_, v| !v.is_null());
    if let Some(picks) = raw.get_mut("picks") {
        let groups = picks.as_object_mut().ok_or_else(|| bad(cmd, "picks must be grouped lists"))?;
        let mut total = 0usize;
        for group in groups.values_mut() {
            let items = group.as_array_mut().ok_or_else(|| bad(cmd, "a pick group must be a list"))?;
            total = total.saturating_add(items.len());
            if total > solidcraft_doc::weld::MAX_PICKS {
                return Err(bad(cmd, "too many weld picks"));
            }
            for item in items {
                exact_coordinates(cmd, item)?;
            }
        }
    }
    // An expression that names a parameter is kept with the weld, which follows it (#24180 W35);
    // what the caller sends as `expressions` is not read.
    raw.remove("expressions");
    let mut expressions = serde_json::Map::new();
    // A weld that names no standard takes the design's; one that names another is refused: a
    // design has one weld standard and every weld follows it (W42, AlexanderMech's review).
    if let Some(standard) = &s.doc.weld_standard {
        match raw.get("symbol_standard").and_then(Value::as_str) {
            None => {
                raw.insert("symbol_standard".into(), Value::String(standard.clone()));
            }
            Some(given) if given != standard => {
                return Err(bad(
                    cmd,
                    format!("the design's weld standard is {standard}: every weld follows it (weld.standard changes it for all welds)"),
                ));
            }
            Some(_) => {}
        }
    }
    let tack_mode = raw.get("tack_mode").and_then(Value::as_str).map(str::to_owned);
    sized(s, cmd, &mut raw, tack_mode.as_deref(), &mut expressions, "")?;
    // the other side's own weld: its sizes and face the same way (the tack mode is the weld's)
    if let Some(other) = raw.get_mut("other_side") {
        let other = other.as_object_mut().ok_or_else(|| bad(cmd, "other_side must be an object"))?;
        // (but its spans: null is a continuous side)
        other.retain(|key, v| key == "spans" || !v.is_null());
        sized(s, cmd, other, tack_mode.as_deref(), &mut expressions, "other_side.")?;
        spans_in_mm(s, cmd, other)?;
    }
    // spans' keys say millimetres: a bare number there is mm in any design (a unit may be typed)
    if let Some(spans) = raw.get_mut("spans") {
        for key in ["length_mm", "pitch_mm"] {
            let expr = req_expr(cmd, spans, key)?;
            let value = super::features::typed_value(&s.doc, &expr, Kind::Length).map_err(|e| bad(cmd, e.to_string()))?;
            spans[key] = serde_json::json!(value);
            keep(&mut expressions, format!("spans.{key}"), &expr);
        }
    }
    projection_in_mm(s, cmd, &mut raw)?;
    if let Some(extent) = raw.get_mut("extent") {
        let pair = extent.as_array().filter(|a| a.len() == 2).ok_or_else(|| bad(cmd, "extent must be [start, length]"))?;
        let mut mm = Vec::new();
        for (key, value) in ["extent start", "extent length"].into_iter().zip(pair) {
            let expr = req_expr(cmd, &serde_json::json!({ key: value }), key)?;
            mm.push(length(s, cmd, &expr)?);
        }
        *extent = serde_json::json!(mm);
    }
    if let Some(sections) = raw.get_mut("sections").and_then(Value::as_array_mut) {
        for section in sections {
            for key in ["start", "length"] {
                if section.get(key).is_some() {
                    let value = length(s, cmd, &req_expr(cmd, section, key)?)?;
                    section[key] = serde_json::json!(value);
                }
            }
        }
    }
    if let Some(depths) = raw.get_mut("depths").and_then(Value::as_array_mut) {
        for place in depths {
            for key in ["at", "depth"] {
                let value = length(s, cmd, &req_expr(cmd, place, key)?)?;
                place[key] = serde_json::json!(value);
            }
        }
    }
    if raw.contains_key("density") {
        let expr = req_expr(cmd, p, "density")?;
        let value = super::features::typed_value(&s.doc, &expr, Kind::Unitless).map_err(|e| bad(cmd, e.to_string()))?;
        raw.insert("density".into(), serde_json::json!(value));
        keep(&mut expressions, "density".into(), &expr);
    }
    if raw.contains_key("overlap") {
        let expr = req_expr(cmd, p, "overlap")?;
        let value = length(s, cmd, &expr)?;
        raw.insert("overlap".into(), serde_json::json!(value));
        keep(&mut expressions, "overlap".into(), &expr);
    }
    for key in ["root_gap", "root_face", "root_radius", "pass_height"] {
        if raw.contains_key(key) {
            let expr = req_expr(cmd, p, key)?;
            let value = length(s, cmd, &expr)?;
            raw.insert(key.into(), serde_json::json!(value));
            keep(&mut expressions, key.into(), &expr);
        }
    }
    if !expressions.is_empty() {
        raw.insert("expressions".into(), Value::Object(expressions));
    }
    if let Some(path) = raw.get_mut("path").and_then(Value::as_object_mut) {
        contours_by_curves(s, cmd, path)?;
    }
    let angle_from = raw.remove("angle_from");
    let mut settings: WeldSettings = serde_json::from_value(Value::Object(raw)).map_err(|e| bad(cmd, e.to_string()))?;
    settings.validate().and_then(|()| settings.validate_new()).map_err(|e| bad(cmd, e))?;
    if let Some(from) = angle_from {
        settings.angle = Some(picked_angle(s, cmd, &settings, &from)?);
        settings.validate().map_err(|e| bad(cmd, e))?;
    }
    // the default look saves nothing
    settings.symbol_look = settings.symbol_look.filter(|look| !look.is_default());
    // The form may contain expressions it cannot evaluate locally. Build the same supported
    // symbol after evaluation, retaining null for unsupported types and groove shapes.
    let mut symbol = symbol.or_else(|| settings.symbol().ok());
    // AWS A2.4 calls a fillet out by its leg: in an AWS design a throat given (or the default one)
    // is saved as the leg that keeps it, and a symbol built from the settings follows (W42). One
    // that cannot be is refused as it is placed ([`create_parsed`]), with its picks complete.
    if s.doc.weld_standard.as_deref() == Some(AWS) {
        let built = symbol.is_none() || symbol == settings.symbol().ok();
        if by_leg(s, &mut settings).is_ok() && built {
            symbol = settings.symbol().ok();
        }
    }
    Ok((settings, symbol))
}

/// A floating weld's angle (degrees) read from `from`, `angle_from`'s plane or direction, where the
/// model has them now (Q183): the weld saves the angle, not the pick.
fn picked_angle(s: &Session, cmd: &str, settings: &WeldSettings, from: &Value) -> Result<f64> {
    use super::scan_align::{ResolvedPlane, resolve_direction, resolve_plane};
    use solidcraft_doc::weld_float::{AnglePick, angle_along};
    use solidcraft_feature_mesh_fit::ops::scan_align::DirectionInput;
    if settings.angle.is_some() {
        return Err(bad(cmd, "give `angle` or `angle_from`, not both"));
    }
    let given = |key: &str| from.get(key).filter(|v| !v.is_null());
    let pick = match (given("plane"), given("direction")) {
        (Some(plane), None) => match resolve_plane(s, plane, cmd)? {
            ResolvedPlane::Explicit { normal, .. } => AnglePick::Plane(normal),
            ResolvedPlane::Points(_) => {
                return Err(bad(cmd, "`angle_from.plane` is a plane's name, {face: [x, y, z]} or {origin, normal}, not points"));
            }
        },
        (None, Some(direction)) => AnglePick::Direction(match resolve_direction(s, direction, cmd)? {
            DirectionInput::Vector(way) => way,
            DirectionInput::Points { from, to } => {
                cad_geom::vector::direction_between(from, to).ok_or_else(|| bad(cmd, "`angle_from.direction`: its two points are one"))?
            }
        }),
        _ => return Err(bad(cmd, "`angle_from` takes a `plane` or a `direction`, one of them")),
    };
    let path = solidcraft_doc::weld_path::float_path(settings, &*s.world_state()?)
        .ok_or_else(|| bad(cmd, "`angle_from` belongs to a floating weld (with a path): a weld on parts has their angle"))?
        .map_err(|e| bad(cmd, e.to_string()))?;
    angle_along(settings, &path, pick).map_err(|e| bad(cmd, format!("`angle_from`: {e}")))
}

/// The projections of `raw` with their sizes evaluated. A long one's length and a ring's inner diameter left out are
/// the ones ISO 8167:2021 gives the size `d` (Tables 3 and 2), where it lists it; round ones save nothing.
fn projection_in_mm(s: &Session, cmd: &str, raw: &mut serde_json::Map<String, Value>) -> Result<()> {
    use solidcraft_doc::weld_projected::{listed_inner, listed_length};
    let Some(given) = raw.remove("projection") else { return Ok(()) };
    let shape = given.get("shape").and_then(Value::as_str).unwrap_or_default();
    let has = |key: &str| given.get(key).is_some_and(|v| !v.is_null());
    if let Some((key, of)) = [("length", "long"), ("angle", "long"), ("inner", "ring")].into_iter().find(|&(key, of)| has(key) && shape != of) {
        return Err(bad(cmd, format!("`projection.{key}` belongs to the shape {of}")));
    }
    let d = raw.get("size").and_then(|size| size.get("d")).and_then(Value::as_f64).unwrap_or_default();
    let size = |key: &str, listed: Option<f64>| -> Result<f64> {
        if has(key) {
            return length(s, cmd, &req_expr(cmd, &given, key)?);
        }
        listed.ok_or_else(|| bad(cmd, format!("`projection.{key}`: ISO 8167:2021 lists none for a projection {d:.2} mm across: give it")))
    };
    let form = match shape {
        "round" => return Ok(()),
        "long" => {
            let length = size("length", listed_length(d).map(|[least, _]| least))?;
            serde_json::json!({"shape": "long", "length": length, "angle": given.get("angle").and_then(Value::as_f64).unwrap_or(0.0)})
        }
        "ring" => serde_json::json!({"shape": "ring", "inner": size("inner", listed_inner(d))?}),
        _ => return Err(bad(cmd, "`projection.shape`: give round, long or ring")),
    };
    raw.insert("projection".into(), form);
    Ok(())
}

/// The lengths of `raw`'s `spans`, the weld's or its other side's, evaluated. Their keys say
/// millimetres: a bare number there is mm in any design (a unit may be typed), but beside a
/// parameter it is in the design's unit, as in every other expression.
fn spans_in_mm(s: &Session, cmd: &str, raw: &mut serde_json::Map<String, Value>) -> Result<()> {
    let Some(spans) = raw.get_mut("spans").filter(|v| !v.is_null()) else { return Ok(()) };
    for key in ["length_mm", "pitch_mm"] {
        let expr = req_expr(cmd, spans, key)?;
        let value = super::sketch::rebuilt_value(&s.doc, &expr, Kind::Length, false).map_err(|e| bad(cmd, e.to_string()))?;
        spans[key] = serde_json::json!(value);
    }
    Ok(())
}

/// A floating weld's contours given as profile indices (`path.profiles`, as the view picks them)
/// named by their outer loop's curves (`path.contours`), which find them again after an edit.
fn contours_by_curves(s: &Session, cmd: &str, path: &mut serde_json::Map<String, Value>) -> Result<()> {
    let Some(profiles) = path.remove("profiles").filter(|v| !v.is_null()) else { return Ok(()) };
    let indices: Vec<usize> = serde_json::from_value(profiles).map_err(|e| bad(cmd, format!("path.profiles: {e}")))?;
    let sketch = path.get("sketch").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "path needs its sketch"))?;
    let state = s.model.state();
    let solved = state.sketch(sketch).ok_or_else(|| bad(cmd, format!("there is no sketch {sketch}")))?;
    let contours = path.entry("contours").or_insert_with(|| serde_json::json!([]));
    let list = contours.as_array_mut().ok_or_else(|| bad(cmd, "path.contours must be a list of curve id lists"))?;
    for index in indices {
        let profile = solved.profiles.get(index).ok_or_else(|| bad(cmd, format!("there is no profile {index} in {}", solved.name)))?;
        list.push(serde_json::json!(profile.outer_curves));
    }
    Ok(())
}
fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.delete";
    let params: WeldDeleteParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let ids = named_welds(s, CMD, params.id.into_iter().chain(params.ids).collect())?;
    let doc = s.doc_mut();
    doc.welds.retain(|w| !ids.contains(&w.id));
    // A deleted weld's configuration column goes with it (#24180 W36).
    doc.remove_configuration_welds(&ids);
    // Deleted welds leave the sequence; the welds after them move up.
    if s.doc.weld_sequence.iter().any(|id| ids.contains(id)) {
        s.doc_mut().weld_sequence.retain(|id| !ids.contains(id));
    }
    // The deleted welds' ids leave the hidden list, as a deleted joint's does.
    s.visibility.hidden_weld_symbols.retain(|h| !ids.contains(h));
    let all = if ids.len() > 1 { ids.clone() } else { Vec::new() };
    serde_json::to_value(WeldDeleted { deleted: ids[0], all, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// `ids` without repeats, each an existing weld's, and at least one: else a refusal, so a command
/// over several welds changes all of them or none.
fn named_welds(s: &Session, cmd: &str, mut ids: Vec<u64>) -> Result<Vec<u64>> {
    let mut seen = std::collections::BTreeSet::new();
    ids.retain(|id| seen.insert(*id));
    if ids.is_empty() {
        return Err(bad(cmd, "no weld named"));
    }
    if ids.len() > MAX_WELDS {
        return Err(bad(cmd, "too many welds named"));
    }
    if ids.iter().any(|id| !s.doc.welds.iter().any(|w| w.id == *id)) {
        return Err(bad(cmd, "weld graphic does not exist"));
    }
    Ok(ids)
}
/// W87: suppress welds (no bead built or drawn, no symbol) or bring them back, one undo step.
fn suppress(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.suppress";
    let params: WeldSuppressParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let ids = named_welds(s, CMD, params.ids)?;
    // Asking for what they already are changes nothing (no undo step).
    if s.doc.welds.iter().any(|w| ids.contains(&w.id) && w.suppressed != params.suppressed) {
        for w in s.doc_mut().welds.iter_mut().filter(|w| ids.contains(&w.id)) {
            w.suppressed = params.suppressed;
        }
    }
    serde_json::to_value(WeldSuppressed { ids, suppressed: params.suppressed, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// The base feature that holds bead `bead` as it is, in its colour: its native records, else (a
/// body the native check does not pass) its STEP text.
fn bead_base(bead: &solidcraft_doc::ModelBody) -> Result<solidcraft_doc::FeatureKind> {
    let (step, records): (std::sync::Arc<str>, _) = match try_freeze_native(bead) {
        Some(FrozenPayload::Records(records)) => ("".into(), Some(records)),
        _ => {
            let list = [solidcraft_kernel::ExportBody { name: bead.name.clone(), body: &bead.body, color: bead.body.color() }];
            let header = solidcraft_kernel::StepHeader { organization: "SolidCraft".into(), ..Default::default() };
            (solidcraft_kernel::step_export_bodies(&list, &header)?.into(), None)
        }
    };
    Ok(solidcraft_doc::FeatureKind::Import { file: bead.name.clone(), step, components: Vec::new(), skip: Vec::new(), records, body_index: None })
}
/// The name of the `k`-th design material made for the density of converted welds.
fn weld_metal_name(k: usize) -> String {
    if k < 2 { "Weld metal".to_string() } else { format!("Weld metal ({k})") }
}
/// Whether `name` is one [`weld_metal_name`] gives.
fn is_weld_metal(name: &str) -> bool {
    let k = name.strip_prefix("Weld metal (").and_then(|rest| rest.strip_suffix(')'));
    let counts = |k: &str| k != "1" && !k.starts_with('0') && !k.is_empty() && k.bytes().all(|b| b.is_ascii_digit());
    name.len() <= super::materials::NAME_BYTES && (name == "Weld metal" || k.is_some_and(counts))
}
/// The design materials converted welds are made of, looked up once for a conversion.
struct WeldMetals {
    /// Those an earlier conversion made that still have a density and nothing else, by its bits.
    bare: std::collections::HashMap<u64, String>,
    /// The material names of the design, in lower case: those it defines and those something still
    /// goes by without a definition (a body's or a configuration's material that is gone, or its
    /// contact properties). A definition under one of these would change what that means.
    held: std::collections::HashSet<String>,
    /// The next number worth trying for a name: smaller ones are all held.
    next: usize,
}
impl WeldMetals {
    fn new(doc: &solidcraft_doc::Document) -> Self {
        let key = |name: &String| name.trim().to_ascii_lowercase();
        let columns = &doc.configs.columns;
        let material = |column: &solidcraft_doc::config::Column| matches!(column, solidcraft_doc::config::Column::Material(_));
        let cells = doc.configs.rows.iter().flat_map(|row| row.cells.iter().zip(columns).filter(|(_, c)| material(c)).map(|(cell, _)| cell));
        let contacts: std::collections::HashSet<String> = doc.material_contacts.keys().map(key).collect();
        let (mut bare, mut held) = (std::collections::HashMap::new(), std::collections::HashSet::new());
        for m in &doc.user_materials {
            // (a damaged file can define one name twice: the first is what a body reads)
            let first = held.insert(key(&m.name));
            let plain = m.appearance.is_none() && m.physical_card.is_none() && m.origin.is_none() && !contacts.contains(&key(&m.name));
            if first && plain && is_weld_metal(&m.name) {
                bare.entry(m.density.to_bits()).or_insert_with(|| m.name.clone());
            }
        }
        held.extend(contacts);
        held.extend(doc.materials.values().chain(cells).map(key));
        Self { bare, held, next: 1 }
    }
    /// The material of a weld's own `density` (kg/m³), defined in `doc` when there is none yet.
    fn of(&mut self, doc: &mut solidcraft_doc::Document, density: f64) -> std::result::Result<String, String> {
        use solidcraft_doc::{MAX_USER_MATERIALS, UserMaterial};
        let density = density / 1000.0;
        if !solidcraft_doc::valid_density(density) {
            return Err("its density is not one a material can have".into());
        }
        if let Some(made) = self.bare.get(&density.to_bits()) {
            return Ok(made.clone());
        }
        if doc.user_materials.len() >= MAX_USER_MATERIALS {
            return Err(format!("its density needs a material of its own, and a design defines at most {MAX_USER_MATERIALS}"));
        }
        let name = loop {
            let name = weld_metal_name(self.next);
            self.next += 1;
            if self.held.insert(name.to_ascii_lowercase()) {
                break name;
            }
        };
        self.bare.insert(density.to_bits(), name.clone());
        doc.user_materials.push(UserMaterial { name: name.clone(), density, appearance: None, physical_card: None, origin: None });
        Ok(name)
    }
}
/// The names a converted bead does not take: every text saved in the design `s` is of, read without
/// the spaces around it, what the view hides, locks or fades included. A design keeps body names
/// in many places (a feature not built now, a material, a look, a weld's picks, an intended
/// contact, a Browser group), and a body that takes a name kept in one of them gets what was meant
/// for another body. Reading them all needs no list of those places; a text that is no body's name
/// only costs a number.
fn names_in_design(s: &Session) -> serde_json::Result<std::collections::HashSet<String>> {
    let mut texts = SavedTexts::default();
    // the design without its imported files and meshes, of which only the meshes' names name a body
    let mut doc = (*s.doc).clone();
    for f in &mut doc.features {
        match &mut f.kind {
            solidcraft_doc::FeatureKind::Import { step, records, .. } => (*step, *records) = ("".into(), None),
            solidcraft_doc::FeatureKind::MeshImport { meshes, .. } => {
                texts.held.extend(std::mem::take(meshes).iter().map(|mesh| mesh.name.trim().to_string()));
            }
            _ => {}
        }
    }
    if let Some(file) = &doc.newer_file {
        // with what a newer version saved in it that this one does not read (a drawing's is written
        // with the drawing)
        file.texts(&mut |text| {
            texts.held.insert(text.trim().to_string());
        });
    }
    serde_json::to_writer(&mut texts, &doc)?;
    // (a session holds its design's visibility itself)
    serde_json::to_writer(&mut texts, &s.visibility)?;
    // (the identification colours are saved by feature, not under the names they are kept by here)
    texts.held.extend(s.doc.identification.bodies.keys().cloned());
    // (nor are the names copies were made of, and what Unisolate hides again, saved)
    texts.held.extend(s.doc.copied_bodies.values().flatten().cloned());
    texts.held.extend(s.visibility.before_isolate.iter().flat_map(|before| &before.hidden_bodies).cloned());
    Ok(texts.held)
}
/// Takes JSON as it is written and keeps its texts alone.
#[derive(Default)]
struct SavedTexts {
    held: std::collections::HashSet<String>,
    /// The text being written, with its quotes; empty between texts.
    text: Vec<u8>,
    escaped: bool,
}
impl std::io::Write for SavedTexts {
    fn write(&mut self, json: &[u8]) -> std::io::Result<usize> {
        for &byte in json {
            if self.text.is_empty() && byte != b'"' {
                continue;
            }
            let ends = byte == b'"' && !self.escaped && !self.text.is_empty();
            self.escaped = byte == b'\\' && !self.escaped;
            self.text.push(byte);
            if ends {
                let text: String = serde_json::from_slice(&self.text)?;
                self.held.insert(text.trim().to_string());
                self.text.clear();
            }
        }
        Ok(json.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
/// The density of `weld` now: a design just opened may hold one its expression gave before its last
/// change. A weld that cannot take its parameters' values keeps the one it has.
fn density_now(doc: &solidcraft_doc::Document, weld: &solidcraft_doc::weld::WeldRecord) -> Option<f64> {
    weld.settings.density?;
    followed_weld(doc, weld).ok().flatten().map_or(weld.settings.density, |(settings, _)| settings.density)
}
/// Whether materials `made` beside those of `doc` would take the place of ones a newer SolidCraft
/// saved there that this version cannot read: they are kept beside the design, and only as long as
/// it has none of its own there.
fn replaces_newer_materials(doc: &solidcraft_doc::Document, made: &solidcraft_doc::Document, bodies: &[WeldBodyMade]) -> bool {
    if doc.newer_file.is_none() || bodies.iter().all(|b| b.material.is_none()) {
        return false;
    }
    // (asked of a design with nothing else in it, so nothing else is written out for it)
    let mut only = solidcraft_doc::Document::default();
    (only.newer_file, only.materials, only.user_materials) = (doc.newer_file.clone(), doc.materials.clone(), doc.user_materials.clone());
    let before = solidcraft_doc::newer_file::not_kept(&only);
    only.user_materials = made.user_materials.clone();
    only.materials.extend(bodies.iter().filter_map(|b| Some((b.body.clone(), b.material.clone()?))));
    solidcraft_doc::newer_file::not_kept(&only) != before
}
/// W78: the beads of welds as ordinary bodies, a base feature each holding a copy; one undo step.
/// The welds stay, their own beads not drawn while the bodies are there
/// ([`Session::converted_welds`]). The bodies are in the root component, where the beads are drawn.
/// Those of a weld with a density are made of a material of that density ([`WeldMetals`]), so they
/// weigh volume × density; a weld with none gives its bodies no material.
fn to_bodies(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.to_bodies";
    let params: WeldToBodiesParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let asked = if params.ids.is_empty() { s.doc.welds.iter().map(|w| w.id).collect() } else { params.ids };
    let ids = named_welds(s, CMD, asked)?;
    let world = s.world_state()?;
    // builds what is still shown by a stand-in, so the bodies are the beads themselves
    let _ = s.with_weld_beads(world.clone());
    let already = s.converted_welds();
    let flat = s.flat_sheets();
    let mut scratch = s.scratch();
    let (mut made, mut skipped) = (Vec::new(), Vec::new());
    let (mut held, mut metals) = (names_in_design(s).map_err(|e| bad(CMD, e.to_string()))?, WeldMetals::new(&s.doc));
    if s.doc.newer_file.is_some() {
        // what a newer version saved of a material may not be read here (its contact properties, for
        // example): none there is known to be just a density, and none of its names is free
        metals.bare.clear();
        metals.held.extend(held.iter().map(|name| name.to_ascii_lowercase()));
    }
    held.extend(world.bodies.iter().chain(&s.model.state().bodies).map(|b| b.name.clone()));
    for id in ids {
        let Some(weld) = s.doc.welds.iter().find(|w| w.id == id) else { continue };
        let bases = if weld.suppressed {
            Err("it is suppressed".to_string())
        } else if already.contains(&id) {
            Err("it is converted already".to_string())
        } else if let Some(why) = solidcraft_doc::weld_follow::hidden_in_flat(&weld.settings, &flat, &world) {
            Err(why)
        } else {
            s.built_weld_beads(id).and_then(|beads| {
                let base = |b: &solidcraft_doc::ModelBody| bead_base(b).map(|kind| (b.name.clone(), kind)).map_err(|e| e.to_string());
                beads.iter().map(base).collect::<std::result::Result<Vec<_>, String>>()
            })
        };
        let mut metal = || density_now(&s.doc, weld).map(|density| metals.of(scratch.doc_mut(), density)).transpose();
        let (bases, metal) = match bases.and_then(|bases| Ok((bases, metal()?))) {
            Ok(made) => made,
            Err(why) => {
                skipped.push(WeldNotConverted { id, name: weld.name(), why });
                continue;
            }
        };
        // a weld converted before whose bodies are gone: those entries say nothing more
        scratch.doc_mut().weld_bodies.retain(|b| b.weld != id);
        for (name, kind) in bases {
            let taken = |n: &str| held.contains(n) || scratch.doc.features.iter().any(|f| f.name == n);
            let name = if taken(&name) { solidcraft_doc::copy_name(&name, taken) } else { name };
            if taken(&name) {
                return Err(bad(CMD, format!("no name is free for the body `{name}`")));
            }
            let feature = scratch.doc_mut().add_feature(kind, Some(&name))?;
            if let Some(f) = scratch.doc_mut().feature_mut(feature) {
                f.body_names = vec![name.clone()];
            }
            scratch.doc_mut().weld_bodies.push(solidcraft_doc::weld::WeldBody { weld: id, feature });
            made.push(WeldBodyMade { weld: id, feature, body: name, material: metal.clone() });
        }
    }
    if made.is_empty() {
        let why: Vec<String> = skipped.iter().map(|w| format!("{}: {}", w.name, w.why)).collect();
        return Err(bad(CMD, why.join("; ")));
    }
    if replaces_newer_materials(&s.doc, &scratch.doc, &made) {
        let why = "a newer SolidCraft saved this design with materials this version cannot read, and the weld's density would replace them: update SolidCraft first";
        return Err(bad(CMD, why));
    }
    scratch.refresh();
    for body in &mut made {
        let result = scratch.model.result(body.feature);
        if let Some(error) = result.and_then(|r| r.error.as_ref()) {
            return Err(bad(CMD, format!("{} did not come out as a body: {error}", body.body)));
        }
        // by the name it was built under, which is what the design's materials go by
        if let Some(built) = result.and_then(|r| r.state.bodies.iter().find(|b| b.feature == body.feature)) {
            body.body = built.name.clone();
        }
        if let Some(metal) = &body.material {
            scratch.doc_mut().materials.insert(body.body.clone(), metal.clone());
        }
    }
    s.accept_computed(scratch)?;
    serde_json::to_value(WeldsToBodies { converted: made, skipped, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// W87: delete welds' symbols from the model (the beads stay), or bring them back, one undo step.
fn symbol_delete(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.symbol.delete";
    let params: WeldSymbolDeleteParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let ids = named_welds(s, CMD, params.ids)?;
    let deleted = !params.restore.unwrap_or(false);
    if s.doc.welds.iter().any(|w| ids.contains(&w.id) && w.symbol_deleted != deleted) {
        for w in s.doc_mut().welds.iter_mut().filter(|w| ids.contains(&w.id)) {
            w.symbol_deleted = deleted;
        }
    }
    serde_json::to_value(WeldSymbolDeleted { ids, deleted, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// The design's weld symbol standard (#24180 W42): set, cleared or read. One standard per design:
/// setting or changing it rewrites every weld's `symbol_standard` to it, in the same undo step,
/// because ISO 2553:2019 (4.7.2.1, Table 5) marks the side differently in system A and B, so a
/// drawing that mixes them misreads. Every weld switches or none does: one whose symbol has no
/// callout under the new standard refuses the switch, named. Clearing is allowed only in a
/// design with no welds, so standards never mix. Setting the standard it already has, or reading
/// it, changes nothing (no undo step).
fn standard(s: &mut Session, p: &Value) -> Result<Value> {
    use solidcraft_doc::weld::SYMBOL_STANDARDS;
    const CMD: &str = "weld.standard";
    let params: WeldDesignStandardParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let standard = match (params.standard, params.clear.unwrap_or(false)) {
        (Some(_), true) => return Err(bad(CMD, "give standard or clear, not both")),
        (Some(name), false) if SYMBOL_STANDARDS.contains(&name.as_str()) => Some(name),
        (Some(_), false) => return Err(bad(CMD, "standard must be iso2553_2019_a, iso2553_2019_b or aws_a2_4_2020")),
        (None, true) => None,
        (None, false) => s.doc.weld_standard.clone(),
    };
    if s.doc.weld_standard != standard {
        // Cleared with welds in it, new welds would take the preference while the old ones keep
        // theirs: the standards would mix.
        if standard.is_none() && !s.doc.welds.is_empty() {
            return Err(bad(CMD, "the weld standard is cleared only in a design with no welds: every weld follows it"));
        }
        // Every weld updates or none does, in this one undo step: under AWS a fillet sized by its
        // throat takes the equal leg of that throat (AWS calls a fillet out by its leg), and one
        // whose symbol still has no form under the new standard refuses the switch, named.
        if let Some(name) = &standard {
            let mut welds = s.doc.welds.clone();
            // (the legs are worked out on each weld's own joint, with its own face)
            for weld in &mut welds {
                weld.settings.symbol_standard = name.clone();
                if name == AWS {
                    // a symbol built from the settings follows them, as weld.edit's does; one the
                    // weld was given stays
                    let built = weld.symbol.is_some() && weld.symbol == weld.settings.symbol().ok();
                    by_leg(s, &mut weld.settings).map_err(|why| {
                        bad(CMD, format!("{} cannot be sized by its leg for {AWS}: {why}. Give it a leg z, then switch", weld.name()))
                    })?;
                    if built {
                        weld.symbol = weld.settings.symbol().ok();
                    }
                }
            }
            if let Some(why) = no_form_under(&welds, name) {
                return Err(bad(CMD, why));
            }
            s.doc_mut().welds = welds;
        }
        s.doc_mut().weld_standard = standard.clone();
    }
    serde_json::to_value(WeldDesignStandard { standard, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// A fillet sized by its throat `a` sized instead by the equal leg that keeps that throat on the
/// model as it is now ([`solidcraft_doc::weld_build::size_by_leg`]), so its bead stays the same.
/// Why it cannot be, in words; the settings are then left as they were.
fn by_leg(s: &Session, settings: &mut WeldSettings) -> std::result::Result<(), String> {
    let state = s.world_state().map_err(|e| e.to_string())?;
    let parts: Vec<(&str, &solidcraft_kernel::Body)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let throat = settings.size.get("a").copied();
    let other_throat = settings.other_side.as_ref().and_then(|o| o.size.get("a").copied());
    solidcraft_doc::weld_build::size_by_leg(settings, &parts).map_err(|why| s.weld_text(&why))?;
    leg_expression(&mut settings.expressions, &settings.size, "", throat);
    if let Some(other) = &settings.other_side {
        leg_expression(&mut settings.expressions, &other.size, "other_side.", other_throat);
    }
    Ok(())
}
/// The expression of a throat that became a leg is the leg's now (#24180 W35 and W42): the throat's
/// times what the leg is to it, so the weld goes on following its parameters. (Only a concave face
/// of a set depth changes that ratio with the size.) One too long to keep is left out: the weld then
/// stays at its leg. `size` and `prefix` are the side's.
fn leg_expression(
    expressions: &mut std::collections::BTreeMap<String, String>,
    size: &std::collections::BTreeMap<String, f64>,
    prefix: &str,
    throat: Option<f64>,
) {
    if size.contains_key("a") {
        return;
    }
    let Some(text) = expressions.remove(&format!("{prefix}size.a")) else { return };
    let (Some(leg), Some(throat)) = (size.get("z"), throat) else { return };
    let text = format!("({text}) * {}", leg / throat);
    if throat > 0.0 && text.len() <= solidcraft_doc::weld::MAX_EXPRESSION_LEN {
        expressions.insert(format!("{prefix}size.z"), text);
    }
}
/// The first weld of `welds` whose symbol has no callout under the standard `name`, in words:
/// its number and the drawing's reason. `None` when every weld can be drawn under it.
fn no_form_under(welds: &[solidcraft_doc::weld::WeldRecord], name: &str) -> Option<String> {
    use solidcraft_feature_weld::symbol_drawing::{Convention, IdentificationLine, Style};
    let convention = match name {
        "aws_a2_4_2020" => Convention::AwsA2_4_2020,
        "iso2553_2019_b" => Convention::Iso2553_2019B,
        _ => Convention::Iso2553_2019A { identification: IdentificationLine::Above },
    };
    welds.iter().find_map(|w| {
        let symbol = w.symbol.clone().or_else(|| w.settings.symbol().ok())?;
        let drawn = symbol.draw(convention, Style::default(), |v| Ok((format!("{v}"), v)), |text, h| text.chars().count() as f64 * h * 0.6);
        drawn.err().map(|why| {
            let label = w.label.clone().unwrap_or_else(|| format!("W{}", w.number));
            format!("{label} has no symbol under {name} ({why}): give it a size that standard draws, then switch")
        })
    })
}
/// The design's weld sequence (#24180 W55): set, cleared or read. Setting the order it already has
/// changes nothing (no undo step).
fn sequence(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.sequence";
    let params: WeldSequenceParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let order = match (params.order, params.clear.unwrap_or(false)) {
        (Some(_), true) => return Err(bad(CMD, "give order or clear, not both")),
        (Some(order), false) => {
            let mut seen = std::collections::BTreeSet::new();
            for id in &order {
                if !s.doc.welds.iter().any(|w| w.id == *id) {
                    return Err(bad(CMD, format!("weld {id} does not exist")));
                }
                if !seen.insert(*id) {
                    return Err(bad(CMD, format!("weld {id} is in the order twice")));
                }
            }
            order
        }
        (None, true) => Vec::new(),
        (None, false) => s.doc.weld_sequence.clone(),
    };
    if s.doc.weld_sequence != order {
        s.doc_mut().weld_sequence.clone_from(&order);
    }
    // A saved id whose weld is gone (an older file) is skipped, not shown.
    let sequence = order
        .iter()
        .filter_map(|id| s.doc.welds.iter().find(|w| w.id == *id))
        .zip(1u32..)
        .map(|(w, step)| WeldSequenceStep { step, id: w.id, weld: w.name() })
        .collect();
    serde_json::to_value(WeldSequence { sequence, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// The manufacturing data fields [`edit`] sets or clears on several welds at once.
const EDITABLE: &[&str] = &["process", "position", "quality", "wps", "filler", "tail_text", "ndt"];
impl Session {
    /// Welds whose fields keep expressions follow the parameters they name (#24180 W35): each
    /// expressed field is evaluated again and the weld takes the new numbers when they make valid
    /// settings; a symbol built from the weld's settings is built again. A weld that cannot take
    /// them keeps the numbers it had and says why ([`Session::weld_not_following`]). The document
    /// is touched only when a weld changes, so a design without such welds stays the same document.
    pub(crate) fn follow_weld_expressions(&mut self) {
        if self.doc.welds.iter().all(|w| w.settings.expressions.is_empty()) {
            self.keep_welds_not_following(std::collections::BTreeMap::new());
            return;
        }
        let mut refused = std::collections::BTreeMap::new();
        let doc = &self.doc;
        let followed: Vec<(usize, WeldSettings, Option<solidcraft_feature_weld::symbol_drawing::Weld>)> = doc
            .welds
            .iter()
            .enumerate()
            .filter_map(|(index, record)| match followed_weld(doc, record) {
                Ok(followed) => followed.map(|(settings, symbol)| (index, settings, symbol)),
                Err(why) => {
                    refused.insert(record.id, format!("it cannot take its parameters' values and keeps its last ones: {why}"));
                    None
                }
            })
            .collect();
        self.keep_welds_not_following(refused);
        if followed.is_empty() {
            return;
        }
        let doc = self.doc_mut();
        for (index, settings, symbol) in followed {
            doc.welds[index].settings = settings;
            doc.welds[index].symbol = symbol;
        }
    }
}
/// The settings of the weld `record` with its parameters' values in `doc` now, and its symbol with
/// them; none where they change nothing. Why the weld cannot take them otherwise.
fn followed_weld(
    doc: &solidcraft_doc::Document,
    record: &solidcraft_doc::weld::WeldRecord,
) -> std::result::Result<Option<(WeldSettings, Option<Symbol>)>, String> {
    let settings = record.settings.followed(|text, kind| {
        let kind = match kind {
            solidcraft_doc::weld::ExpressedKind::Length => Kind::Length,
            solidcraft_doc::weld::ExpressedKind::Number => Kind::Unitless,
        };
        doc.eval(text, kind).map_err(|e| e.to_string())
    })?;
    let Some(settings) = settings else { return Ok(None) };
    let built = record.symbol.is_some() && record.symbol == record.settings.symbol().ok();
    let symbol = match settings.symbol() {
        Ok(symbol) if built => Some(symbol),
        // Sizes no symbol can be made from are not taken either: the weld would lose its symbol
        // for good.
        Err(why) if built => return Err(format!("no symbol shows them: {why}")),
        _ => record.symbol.clone(),
    };
    Ok(Some((settings, symbol)))
}
/// Edit the manufacturing data of several welds at once (#24180 W65): every weld or none, in one
/// undo step. Each weld's settings are checked as weld.create checks them. A symbol that was built
/// from the weld's settings is built again from the new ones; one the weld was given stays.
fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.edit";
    let params: WeldEditParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    if params.ids.is_empty() || params.ids.len() > MAX_WELDS {
        return Err(bad(CMD, "ids must name 1 to 1000 welds"));
    }
    let set = params.set.unwrap_or_default();
    let unknown = set.keys().chain(params.clear.iter()).find(|k| !EDITABLE.contains(&k.as_str()));
    if let Some(key) = unknown {
        return Err(bad(CMD, format!("`{key}` cannot be edited here; editable: {}", EDITABLE.join(", "))));
    }
    if let Some(key) = params.clear.iter().find(|k| set.contains_key(k.as_str())) {
        return Err(bad(CMD, format!("`{key}` is both set and cleared")));
    }
    // each field once: keeps clear within its schema's 7 (part 35)
    if let Some((n, key)) = params.clear.iter().enumerate().find(|(n, k)| params.clear[..*n].contains(*k)) {
        return Err(bad(CMD, format!("`{key}` is cleared twice (entry {})", n + 1)));
    }
    if set.is_empty() && params.clear.is_empty() {
        return Err(bad(CMD, "give set or clear"));
    }
    let mut edited: Vec<(usize, WeldSettings, Option<solidcraft_feature_weld::symbol_drawing::Weld>)> = Vec::new();
    for (n, id) in params.ids.iter().enumerate() {
        if params.ids[..n].contains(id) {
            return Err(bad(CMD, format!("weld {id} is given twice")));
        }
        let index = s.doc.welds.iter().position(|w| w.id == *id).ok_or_else(|| bad(CMD, format!("weld {id} does not exist")))?;
        let record = &s.doc.welds[index];
        let mut raw = serde_json::to_value(&record.settings).map_err(|e| bad(CMD, e.to_string()))?;
        let fields = raw.as_object_mut().ok_or_else(|| bad(CMD, "weld settings are not an object"))?;
        for key in &params.clear {
            fields.remove(key);
        }
        for (key, value) in &set {
            if value.is_null() {
                fields.remove(key);
            } else {
                fields.insert(key.clone(), value.clone());
            }
        }
        let name = record.name();
        let settings: WeldSettings = serde_json::from_value(raw).map_err(|e| bad(CMD, format!("{name}: {e}")))?;
        settings.validate().map_err(|e| bad(CMD, format!("{name}: {e}")))?;
        // (a weld saved before a check was added keeps its other settings open to change)
        if record.settings.validate_new().is_ok() {
            settings.validate_new().map_err(|e| bad(CMD, format!("{name}: {e}")))?;
        }
        let built = record.symbol.is_some() && record.symbol == record.settings.symbol().ok();
        let symbol = if built { settings.symbol().ok() } else { record.symbol.clone() };
        edited.push((index, settings, symbol));
    }
    let changed: Vec<_> = edited.into_iter().filter(|(i, settings, _)| s.doc.welds[*i].settings != *settings).collect();
    if !changed.is_empty() {
        let doc = s.doc_mut();
        for (index, settings, symbol) in changed {
            doc.welds[index].settings = settings;
            doc.welds[index].symbol = symbol;
        }
    }
    serde_json::to_value(WeldEdited { edited: params.ids, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// The design's execution class to EN 1090-2 (#24180 W43): set, cleared or read. Setting the class
/// it already has changes nothing (no undo step).
fn execution_class(s: &mut Session, p: &Value) -> Result<Value> {
    use solidcraft_doc::weld::ExecutionClass;
    const CMD: &str = "weld.execution_class";
    let params: WeldExecutionClassParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let class = match (params.class.as_deref(), params.clear.unwrap_or(false)) {
        (Some(_), true) => return Err(bad(CMD, "give class or clear, not both")),
        (Some(name), false) => Some(ExecutionClass::named(name).ok_or_else(|| bad(CMD, "class must be EXC1, EXC2, EXC3 or EXC4"))?),
        (None, true) => None,
        (None, false) => s.doc.weld_execution_class,
    };
    if s.doc.weld_execution_class != class {
        s.doc_mut().weld_execution_class = class;
    }
    serde_json::to_value(WeldExecutionClass { execution_class: class.map(|c| c.name().to_owned()), param_warnings: Vec::new() })
        .map_err(|e| bad(CMD, e.to_string()))
}
fn symbol_place(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.symbol.place";
    let params: WeldSymbolPlaceParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let index = s.doc.welds.iter().position(|w| w.id == params.id).ok_or_else(|| bad(CMD, "weld graphic does not exist"))?;
    let mut place = if params.reset.unwrap_or(false) { Placement::default() } else { s.doc.welds[index].symbol_place.unwrap_or_default() };
    if params.offset.is_some() {
        place.offset = params.offset;
    }
    if params.along.is_some() {
        place.along = params.along;
    }
    place.validate().map_err(|e| bad(CMD, e))?;
    // Asking for the place it already has changes nothing (no undo step).
    let saved = (!place.is_default()).then_some(place);
    if s.doc.welds[index].symbol_place != saved {
        s.doc_mut().welds[index].symbol_place = saved;
    }
    serde_json::to_value(WeldSymbolPlaced { id: params.id, offset: place.offset, along: place.along, param_warnings: Vec::new() })
        .map_err(|e| bad(CMD, e.to_string()))
}
/// W79: one weld's symbol look, or with no id the design's default.
// shortcut: a weld's own look changes its settings, so its bead is built again off the window
// thread (and on undo); skip that if it shows as slow, by leaving `symbol_look` out of the bead
// cache's settings comparison in weld_beads.rs.
fn symbol_look(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.symbol.look";
    let params: WeldSymbolLookParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let look = params.look.filter(|look| !look.is_default());
    if let Some(look) = &look {
        look.validate().map_err(|e| bad(CMD, e))?;
    }
    // asking for the look it already has changes nothing (no undo step)
    match params.id {
        Some(id) => {
            let index = s.doc.welds.iter().position(|w| w.id == id).ok_or_else(|| bad(CMD, "weld graphic does not exist"))?;
            if s.doc.welds[index].settings.symbol_look != look {
                s.doc_mut().welds[index].settings.symbol_look = look.clone();
            }
        }
        None if s.doc.weld_symbol_look != look => s.doc_mut().weld_symbol_look = look.clone(),
        None => {}
    }
    serde_json::to_value(WeldSymbolLooked { id: params.id, look, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}

/// Most welds one call shows or hides.
const MAX_VISIBILITY_IDS: usize = 10_000;
fn symbol_visibility(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.symbol.visibility";
    let params: WeldSymbolVisibilityParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    if params.ids.is_empty() || params.ids.len() > MAX_VISIBILITY_IDS {
        return Err(bad(CMD, format!("`ids` must list 1..{MAX_VISIBILITY_IDS} welds")));
    }
    let mut ids: Vec<u64> = Vec::with_capacity(params.ids.len());
    // The ids and the hidden list go into sets once, so the checks stay flat for many ids (#29397).
    let mut seen: std::collections::HashSet<u64> = std::collections::HashSet::with_capacity(params.ids.len());
    for id in &params.ids {
        if !s.doc.welds.iter().any(|w| w.id == *id) {
            return Err(bad(CMD, format!("weld graphic {id} does not exist")));
        }
        if !seen.insert(*id) {
            return Err(bad(CMD, format!("weld graphic {id} is listed twice")));
        }
        ids.push(*id);
    }
    // Hidden symbols live in the design's visibility list, as hidden joints do (`browser.visibility`):
    // saved with the design, undone as a step of its own, and the welds themselves are untouched.
    let list = &mut s.visibility.hidden_weld_symbols;
    let mut changed = Vec::new();
    if params.visible {
        // Asking for the state it already has leaves the list exactly as it was: no reordering,
        // so a redundant show is no change at all (no undo step, no unsaved changes).
        let asked: std::collections::HashSet<u64> = seen.iter().copied().collect();
        list.retain(|id| {
            if asked.contains(id) {
                changed.push(*id);
                false
            } else {
                true
            }
        });
    } else {
        let mut hidden: std::collections::HashSet<u64> = list.iter().copied().collect();
        for id in &ids {
            if hidden.insert(*id) {
                list.push(*id);
                changed.push(*id);
            }
        }
    }
    serde_json::to_value(WeldSymbolVisibility { changed, visible: params.visible, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
