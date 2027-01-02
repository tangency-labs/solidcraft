//! Welds: saved and undoable, with no timeline feature. Each weld that builds has its beads drawn,
//! display only ([`crate::weld_beads`]): they are not bodies.
use super::CommandSpec;
use super::remove_history::{FrozenPayload, try_freeze_native};
use crate::params::{bad, req_expr};
use crate::schema::weld::{TestedWeld, WeldReviewParams, WeldReviewed, WeldTestEntry, WeldTestsParams, WeldTestsReply};
use crate::schema::weld::{
    WeldBodyMade, WeldCopied, WeldCopyParams, WeldCreateParams, WeldCreated, WeldDeleteParams, WeldDeleted, WeldDesignStandard,
    WeldDesignStandardParams, WeldEditParams, WeldEdited, WeldExecutionClass, WeldExecutionClassParams, WeldLikeParams, WeldNotConverted,
    WeldSequence, WeldSequenceParams, WeldSequenceStep, WeldSizeMeasured, WeldSizeUpToParams, WeldStatusEntry, WeldStatusKind, WeldStatusNote,
    WeldStatusParams, WeldStatuses, WeldStepParams, WeldStepped, WeldSuppressParams, WeldSuppressed, WeldSymbolDeleteParams, WeldSymbolDeleted,
    WeldSymbolLookParams, WeldSymbolLooked, WeldSymbolPlaceParams, WeldSymbolPlaced, WeldSymbolVisibility, WeldSymbolVisibilityParams,
    WeldToBodiesParams, WeldsToBodies, grouped, ungrouped,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};
use serde_json::Value;
use solidcraft_doc::expr::Kind;
use solidcraft_doc::weld::{MAX_WELDS, WeldPick, WeldRecord, WeldSettings};
use solidcraft_doc::weld_build::{BuiltWeld, CornerMeet, WeldNotice};
use solidcraft_doc::weld_symbol_place::Placement;
/// The AWS weld symbol standard, as `symbol_standard` names it: it calls a fillet out by its leg.
const AWS: &str = "aws_a2_4_2020";
const COPY: TypedContract<WeldCopyParams> = TypedContract::new();
use solidcraft_feature_weld::weld_symbol_by_hand::SymbolByHand;

mod each_joint;

const CREATE: TypedContract<WeldCreateParams> = TypedContract::new();
const LIKE: TypedContract<WeldLikeParams> = TypedContract::new();
const DELETE: TypedContract<WeldDeleteParams> = TypedContract::new();
const EDIT: TypedContract<WeldEditParams> = TypedContract::new();
const STANDARD: TypedContract<WeldDesignStandardParams> = TypedContract::new();
const EXECUTION_CLASS: TypedContract<WeldExecutionClassParams> = TypedContract::new();
const SEQUENCE: TypedContract<WeldSequenceParams> = TypedContract::new();
const RENAME: TypedContract<crate::schema::weld::WeldRenameParams> = TypedContract::new();
const RENUMBER: TypedContract<crate::schema::weld::WeldRenumberParams> = TypedContract::new();
const SIZE_UP_TO: TypedContract<WeldSizeUpToParams> = TypedContract::new();
const STATUS: TypedContract<WeldStatusParams> = TypedContract::new();
const STEP: TypedContract<WeldStepParams> = TypedContract::new();
const SYMBOL_PLACE: TypedContract<WeldSymbolPlaceParams> = TypedContract::new();
const SUPPRESS: TypedContract<WeldSuppressParams> = TypedContract::new();
const REVIEW: TypedContract<WeldReviewParams> = TypedContract::new();
const TESTS: TypedContract<WeldTestsParams> = TypedContract::new();
const TO_BODIES: TypedContract<WeldToBodiesParams> = TypedContract::new();
const SYMBOL_DELETE: TypedContract<WeldSymbolDeleteParams> = TypedContract::new();
const SYMBOL_LOOK: TypedContract<WeldSymbolLookParams> = TypedContract::new();
const SYMBOL_VISIBILITY: TypedContract<WeldSymbolVisibilityParams> = TypedContract::new();
pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("weld.create", "Weld", crate::checked!("weld.create", create)).begins_edit()
        .at("WELDMENTS", "CREATE").icon("weld").contract(&CREATE).output(output_schema_for::<WeldCreated>)
        .params("weld_type: fillet|butt|edge|plug|spot|seam|stud|surfacing|tack|interface (over the whole area where two parts touch: picks.area one face of each, any face); replace?: weld id an edit replaces; size?: type-specific {a,z,z1,z2,h,h2,s,d,w,t,l,e: length expr, a bare number in the design's unit; n: positive integer}; face2?: a fillet's second half's face (flat|convex|concave) with different_halves; picks?: grouped exact references; side?: arrow|other; process?: ISO 4063 text (135, 131-D, 522+15); position?: PA..PK; quality?: e.g. ISO 5817-C; wps?, tail_text?, filler?: text; treatment?: {preheat?, pwht?: text, low_hydrogen?: bool}; ndt?: {methods: {VT|PT|MT|UT|RT: extent %}, note?}; density?, overlap?: optional expressions; spans?: {count,length_mm,pitch_mm}; symbol_standard?: iso2553_2019_a|iso2553_2019_b|aws_a2_4_2020|jis_z_3021_2016|gb_t_324_2008|gost_2_312_72; groove?, penetration?, root?, tack_mode?: names; root_gap?: length; pass_height?: length, each layer no taller; passes_vertical?: bool, layers side by side; add_fillet?: bool; ends?, last_end?, spot_look?, reference_plane?: names; nugget_depth?: seam nugget depth, fraction of each sheet (0..1, default 0.5); symbol?: {by_hand: {arrow_side?, other_side?: {sign?, size?: {kind, mm}, length_mm?, count?, pitch_mm?, contour?, gap_mm?, angle_deg?}, all_round?, field?, staggered?, tail?}}: values set on the symbol alone, the bead stays as it is, null leaves one off, what is not given follows the weld as built, {} or null clears them all; or a whole symbol, kept where it differs from the weld's; symbol_look?: the 3D symbol's look, as weld.symbol.look's look; joint?: {fuse?: with replace, ids of the other welds it takes in, their picks among picks, removed in the same undo step; tolerances?: the weld's own values in place of its standard's, {gap?, overlap?, drift?, toe?, misalignment?, convexity?, concavity?: length, tilt?: degrees}; back_run_after?: bool, with root backing_run: the run is welded after the groove (default before it); root_height?: length, a melt_through root's; root_insert?: spacer|consumable, in a butt weld's root, on its symbol only; root_insert_note?: its material and dimensions; depths?: [{at, depth}], a partial butt weld's depth at places along the joint; angle_from?: {plane | direction}, a floating fillet's or groove's angle read from it once, in place of angle; corner_sides?: [inside|outside], a butt weld's side in a bent corner's cutout, for each pick or one for all (default: as clicked)}; details?: {joint_standard?, weld_code?: text, for gost_2_312_72: the joint standard's number and the weld's code in it, no symbol without both; projection?: a projection weld's (process 23) projections, {shape: round|long|ring; length?, angle?: a long one's length and its degrees off the sheet's nearest edge; inner?: a ring's inner diameter}, d its width or outer diameter; smooth_edges?: square|run_out|rounded, a smooth surfacing layer's; fusion_depth?: how deep a fusion spot or seam goes into the last sheet, fraction of it (default 0.5, 1 melts through); fusion_shape?: straight|tapered, its melted zone (default by process); seam_pitch?: a resistance seam laid as single spots, one every so far along it (default one band); three_sides?: bool, a mark on the symbol in gb_t_324_2008 and gost_2_312_72; finishing?: chipping|grinding|machining|polishing, a letter by the contour sign in JIS} → id, number, all?: every weld's id where the picks lie on several joints that do not connect, or a plate steps back at an end of a fillet's joint and the size asked does not fit there: each joint, and each part of that joint, is a weld of its own, such a part in the size asked or the largest that fits, all in one undo step, all or none (an edit stays one weld, but for such a step)"),
    CommandSpec::new("weld.like", "Weld Like This", crate::checked!("weld.like", like)).begins_edit()
        .icon("weld").contract(&LIKE).output(output_schema_for::<WeldCreated>)
        .params("id: the weld whose settings a new one takes; picks?: as weld.create's; path?: as weld.create's, for a floating weld → id, number, all? as weld.create's. Its picks, From/To, the lengths and corners set one by one, and what is set on its symbol alone stay behind"),
    CommandSpec::new("weld.copy", "Copy Weld", crate::checked!("weld.copy", copy))
        .icon("weld").contract(&COPY).output(output_schema_for::<WeldCopied>)
        .params("id: the weld to copy; parts?: {old part name: new part name}, a part not named stays; offset?: [x,y,z] mm, the copy moved; mirror?: {point: [x,y,z], normal: [x,y,z]}, the copy mirrored about that plane (offset or mirror, or neither with parts: in place on other parts) → id, number. Each pick is found again where its point lands on its part; one undo step"),
    CommandSpec::new("weld.delete", "Delete Weld", crate::checked!("weld.delete", delete))
        .icon("delete").contract(&DELETE).output(output_schema_for::<WeldDeleted>)
        .params("id?: weld graphic identity; ids?: several, removed in one undo step → deleted (the first), all? (when several)"),
    CommandSpec::new("weld.suppress", "Suppress Weld", crate::checked!("weld.suppress", suppress))
        .icon("suppress").contract(&SUPPRESS).output(output_schema_for::<WeldSuppressed>)
        .params("ids: weld graphic identities; suppressed: bool (true: no bead built or drawn, no symbol; false: back) → ids, suppressed"),
    CommandSpec::new("weld.review", "Review Mark", crate::checked!("weld.review", review))
        .icon("weld").contract(&REVIEW).output(output_schema_for::<WeldReviewed>)
        .params("ids: weld graphic identities; review: none|draft|checked|approved, the user's own mark of how far their review is, kept until it is set again → ids, review"),
    CommandSpec::new("weld.inspection", "Test Results", crate::checked!("weld.inspection", test_results))
        .icon("weld").contract(&TESTS).output(output_schema_for::<WeldTestsReply>)
        .params("ids: weld graphic identities; test?: {method: VT|PT|MT|UT|RT, result: accepted|rejected|repaired, date?: YYYY-MM-DD, report?, remark?}, added to each weld's test results, or put in place of the one at `at`; at?: the place of a result of one weld, from 0, taken away where `test` is not given; ids alone only reads. Who tested is not kept in the design: name nobody → welds: [{id, tests}]"),
    CommandSpec::new("weld.to_bodies", "Convert Welds to Bodies", crate::checked!("weld.to_bodies", to_bodies)).begins_edit()
        .icon("body").contract(&TO_BODIES).output(output_schema_for::<WeldsToBodies>)
        .params("ids?: weld identities (else every weld) → converted: [{weld, feature, body, material?}], a base feature per bead holding a copy of it, an ordinary body that does not follow the weld or its parts; material: a design material of the weld's density now, left out for a weld with no density, whose bodies are given no material; skipped: [{id, name, why}]. The welds stay, their own beads not drawn while the bodies are there. One undo step; refused when none can be converted"),
    CommandSpec::new("weld.symbol.delete", "Delete Weld Symbol", crate::checked!("weld.symbol.delete", symbol_delete))
        .icon("delete").contract(&SYMBOL_DELETE).output(output_schema_for::<WeldSymbolDeleted>)
        .params("ids: weld graphic identities; restore?: bool, the symbols come back → ids, deleted; the beads stay"),
    CommandSpec::new("weld.edit", "Edit Welds", crate::checked!("weld.edit", edit))
        .icon("weld").contract(&EDIT).output(output_schema_for::<WeldEdited>)
        .params("ids: weld identities (1..1000); set?: {process?, position?, quality?, wps?, filler?, tail_text?, ndt?, treatment?, density?} as weld.create takes them; clear?: names of those fields to remove. set also takes size?: {a: 5} (only the sizes a weld has, its others stay; a or z sizes a fillet by that one), face?, spans?: {count?, length_mm?, pitch_mm?} (what is left out stays; null: continuous) → edited: ids. All welds or none, one undo step; a symbol built from a weld's settings follows them, one given its own stays"),
    CommandSpec::new("weld.rename", "Rename Weld", crate::checked!("weld.rename", rename))
        .icon("rename").contract(&RENAME).output(output_schema_for::<crate::schema::weld::WeldRenamed>)
        .params("id: weld identity; name: text: W12 (or 12) is its number, refused where another weld has it, and a label it had goes; anything else is a label of at most 16 bytes shown in place of the number, which stays; empty: the number is shown again → id, number, label?. One undo step, none when nothing changes"),
    CommandSpec::new("weld.renumber", "Renumber Welds", crate::checked!("weld.renumber", renumber))
        .icon("weld").contract(&RENUMBER).output(output_schema_for::<crate::schema::weld::WeldsRenumbered>)
        .params("no parameters: every weld of the design is numbered W1 to Wn, in the order they were made; labels stay → renumbered: [{id, was, number}], the welds whose number changed. One undo step, none when nothing changes"),
    CommandSpec::new("weld.execution_class", "Execution Class", crate::checked!("weld.execution_class", execution_class))
        .icon("weld").contract(&EXECUTION_CLASS).output(output_schema_for::<WeldExecutionClass>)
        .params("class?: EXC1|EXC2|EXC3|EXC4, sets the design's execution class to EN 1090-2; clear?: true removes it; neither: reads it → execution_class (null when none). The class is saved as given and changes no weld; weld.status and inspect.weld_check tell a weld whose ISO 5817 level is lower than it asks for"),
    CommandSpec::new("weld.standard", "Weld Standard", crate::checked!("weld.standard", standard))
        .icon("weld").contract(&STANDARD).output(output_schema_for::<WeldDesignStandard>)
        .params("standard?: iso2553_2019_a|iso2553_2019_b|aws_a2_4_2020|jis_z_3021_2016|gb_t_324_2008|gost_2_312_72, sets the design's weld symbol standard: every weld's symbol_standard is rewritten to it in one undo step, under AWS a fillet sized by its throat a taking the equal leg that keeps that throat (refused, naming the weld, when one has no symbol under ISO or AWS; under JIS, GB/T or GOST the switch succeeds and `notes` names each weld the standard cannot draw), a new weld takes it when it names none and is refused when it names another; clear?: true removes it, only in a design with no welds; neither: reads it → standard (null when none), notes?"),
    CommandSpec::new("weld.sequence", "Weld Sequence", crate::checked!("weld.sequence", sequence))
        .icon("weld").contract(&SEQUENCE).output(output_schema_for::<WeldSequence>)
        .params("order?: weld identities, each once, first made first: the design's weld sequence (welds left out have no place in it; [] or clear: true removes it); neither: reads it → sequence: [{step, id, weld}] in order"),
    CommandSpec::new("weld.size_up_to", "Size Up To", crate::checked!("weld.size_up_to", size_up_to))
        .icon("weld").noundo().read_only().contract(&SIZE_UP_TO).output(output_schema_for::<WeldSizeMeasured>)
        .params("weld: weld.create's parameters (its line picks name the joint; of its sizes only a concave face's depth h is read); size: z|a|z1|z2 (fillet); target: an edge, face or fixed point (a vertex) pick → value_mm, measured once, nothing saved"),
    CommandSpec::new("weld.status", "Weld Status", crate::checked!("weld.status", status))
        .icon("weld").noundo().read_only().contract(&STATUS).output(output_schema_for::<WeldStatuses>)
        .params("id?: one weld's identity (else every weld) → welds: [{id, number, label?, status: built|no_longer_fits|lost|ambiguous|failed|suppressed, grade?: ok|notice|fault, why?, members?: [{part, found}], notices?, size?, fits_mm?, part?, faces?, last_good_shape?: true when its bead on show is its last good shape, drawn in the error colour}], each weld found again by its picks' names on the parts as they are now; members: the parts a built weld joins, found: not picked, its bead lies on it; notices: a built weld's builder's words about it (a gap bridged, a leg cut short); nothing saved"),
    CommandSpec::new("weld.next", "Next Weld", crate::checked!("weld.next", next))
        .icon("chevron_right").noundo().doc_only().read_only().contract(&STEP).output(output_schema_for::<WeldStepped>)
        .params("id?: weld graphic identity to step from (left out: the first weld) → id, number, label?, place, count: the weld after it in the design's order, after the last the first; reads only. Started in the app it steps from the selected weld, selects the one it finds and frames its bead"),
    CommandSpec::new("weld.previous", "Previous Weld", crate::checked!("weld.previous", previous))
        .icon("chevron_right").noundo().doc_only().read_only().contract(&STEP).output(output_schema_for::<WeldStepped>)
        .params("id?: weld graphic identity to step from (left out: the last weld) → id, number, label?, place, count: the weld before it in the design's order, before the first the last; reads only. Started in the app it steps from the selected weld, selects the one it finds and frames its bead"),
    CommandSpec::new("weld.symbol.place", "Move Weld Symbol", crate::checked!("weld.symbol.place", symbol_place))
        .icon("move").contract(&SYMBOL_PLACE).output(output_schema_for::<WeldSymbolPlaced>)
        .params("id: weld graphic identity; offset?: [x,y,z] mm, the symbol's elbow from its arrow in the weld's frame (along the run, toward the leader's side, across both), moving with the parts; along?: 0..1, where the arrow lands along the run; reset?: bool, back to the default place first; with?: [weld graphic identities] of welds with the same symbol, whose arrows then start from this weld's symbol (its own identity among them: one symbol with an arrow to each of its spots), []: each its own symbol again → id, offset?, along?, with?"),
    CommandSpec::new("weld.symbol.look", "Weld Symbol Look", crate::checked!("weld.symbol.look", symbol_look))
        .icon("weld").contract(&SYMBOL_LOOK).output(output_schema_for::<WeldSymbolLooked>)
        .params("id?: weld graphic identity (left out: the design's default look, which every symbol takes where its own leaves a part unset); look?: {colour?: [r,g,b] 0..255, line_width?: screen points 0.1..10, font?: proportional|monospace|{named: an installed font's family name}, font_size?: screen points 4..72, scales the whole symbol, tail_lines?: true: the tail's items below one another, jogged?: true: a bend in the arrow line, on a groove only where one plate of a butt joint is cut, which it then points at}, replacing the look there; left out or {}: back to the default → id?, look?"),
    CommandSpec::new("weld.symbol.visibility", "Show or Hide Weld Symbols", crate::checked!("weld.symbol.visibility", symbol_visibility))
        .icon("eye").contract(&SYMBOL_VISIBILITY).output(output_schema_for::<WeldSymbolVisibility>)
        .params("ids: [weld graphic identity], 1..10000, each once; visible: bool → changed: [ids whose symbol changed], visible; each weld's symbol in the 3D view on its own, beside the Weld Symbols kind's eye that shows or hides them all; one undo step, none when nothing changes"),
];
/// What a symbol drawing saves with a weld.
type Symbol = solidcraft_feature_weld::symbol_drawing::Weld;

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    let p = &*ungrouped(p).map_err(|e| bad("weld.create", e))?;
    // (which joints the picks lie on, the type and the bead read the same faces and parts: each once, on the world held here)
    let world = s.world_state();
    // (before any joint is read: on curved tubes that took 20 s, for a weld then refused)
    if let Ok(world) = &world {
        clicks_on_parts(s, p, world)?;
    }
    let mut make = || {
        let joints = each_joint::of_create(s, p);
        if joints.is_empty() { create_one(s, p) } else { each_joint::each(s, "weld.create", p, joints, create_one) }
    };
    match world {
        Ok(world) => crate::weld_beads::asked_once(&world, make),
        Err(_) => make(),
    }
}

/// Refuses weld.create's `p` where a click of a new weld is not on its part, in [`pick_on_part`]'s words. `Ok` too where
/// `p` cannot be read, and for an edit, whose lost joints are set aside first: [`create_parsed`] asks those.
fn clicks_on_parts(s: &Session, p: &Value, world: &solidcraft_doc::ModelState) -> Result<()> {
    if p.get("replace").is_some_and(|old| !old.is_null()) || !fuse_of(p).is_empty() {
        return Ok(());
    }
    let mut p = p.clone();
    if let Some(raw) = p.as_object_mut() {
        raw.remove("replace");
        raw.remove("fuse");
    }
    let Ok((mut settings, _)) = settings_from(s, "weld.create", &p, None) else { return Ok(()) };
    solidcraft_doc::weld_follow::snap_picks(&mut settings, world);
    for (group, picks) in &settings.picks {
        // (a pick with no point is an edge or a face by the group it ends up in)
        for (n, pick) in picks.iter().enumerate().filter(|(_, pick)| pick.edge.is_some() || pick.face.is_some()) {
            pick_on_part(world, group, n, pick)?;
        }
    }
    Ok(())
}

/// Refuses `pick`, number `n` of `group`, where its part, its face or edge, or its point there does not exist on `state`.
fn pick_on_part(state: &solidcraft_doc::ModelState, group: &str, n: usize, pick: &WeldPick) -> Result<()> {
    const CMD: &str = "weld.create";
    let Some(name) = &pick.body else { return Ok(()) };
    let body = state.body(name).ok_or_else(|| bad(CMD, "picked body does not exist"))?;
    if body.body.is_mesh() {
        return Err(bad(CMD, "a weld topology pick requires an exact body"));
    }
    let exact = &body.body;
    let face = pick.face.is_some() || (pick.edge.is_none() && ["groove", "area", "backing"].contains(&group));
    let count = if face { exact.face_count() } else { exact.edge_count() };
    let Some(index) = pick.index.filter(|index| *index < count) else {
        return Err(bad(CMD, "picked topology index does not exist"));
    };
    // every point must lie on what its index names, as the weld's first follow
    // checks it: one off it (a long list running past an edge's end, part 35) is
    // refused here, never saved to go "lost" at once
    let what = if pick.edge.is_some() { "edge" } else { "face" };
    if (pick.edge.is_some() || pick.face.is_some()) && !solidcraft_doc::weld_follow::saved_point_on(body, pick, index) {
        return Err(bad(CMD, format!("pick {} in `{group}` is not on {what} {index} of part `{name}`: pick on the {what} itself", n + 1)));
    }
    Ok(())
}

/// One weld of weld.create's `p`, whatever its picks lie on.
fn create_one(s: &mut Session, p: &Value) -> Result<Value> {
    let (mut settings, mut symbol, replace) = parse(s, p)?;
    let was_fillet = settings.weld_type == "fillet";
    let flare = rods_as_flare(s, &mut settings);
    if flare {
        symbol = settings.symbol().ok();
    }
    // a butt weld with no groove named takes the one its plates are cut to, as the Weld panel
    // reads it (BF03: square plates 6 apart were held to a V's 4 mm gap)
    if p.get("groove").is_none_or(Value::is_null) {
        groove_of_plates(s, &mut settings);
        // (a round beside a flat read as a flare: its own symbol, unless one was given)
        if solidcraft_doc::weld::FLARE_GROOVES.contains(&settings.groove.as_str()) && p.get("symbol").is_none_or(Value::is_null) {
            symbol = settings.symbol().ok();
        }
    }
    // (first, so that a whole symbol given with no circle keeps it off by hand)
    if p.get("all_around").is_none_or(Value::is_null) {
        closed_all_around(s, &mut settings);
    }
    let whole = p.get("symbol").is_some_and(|given| !given.is_null() && given.get("by_hand").is_none());
    if let (true, Some(given), Ok(own)) = (whole && !flare, &symbol, settings.symbol()) {
        // a whole symbol: what it says other than the weld's own is set by hand, the rest follows
        settings.symbol_by_hand = Some(SymbolByHand::between(&own, given)).filter(|set| !set.is_empty());
    }
    symbol = built_again(&settings, symbol.as_ref()).ok().or(symbol);
    if let Some(why) = settings.by_hand_refused() {
        return Err(bad("weld.create", why));
    }
    let fuse = fuse_of(p);
    if !fuse.is_empty() {
        may_fuse(s, &settings, replace, &fuse).map_err(|why| bad("weld.create", why))?;
        if let Some(name) = s.weld_not_covered(p, &fuse) {
            let why = format!("`fuse`: the From/To does not cover all of {name}, which would be lost: make it longer, or leave {name} out");
            return Err(bad("weld.create", why));
        }
    }
    let bare = no_number(&settings);
    let not_fillet = if settings.groove == "flare_v" { FLARE_NOT_FILLET } else { THROUGH_NOT_FILLET };
    let mut made = create_at_steps(s, settings, symbol, whole, replace, &fuse)?;
    let told = made["id"].as_u64().and_then(|id| s.weld_symbol_told(id)).map(|what| symbol_only(&what));
    let unknown = made["id"].as_u64().and_then(|id| s.weld_standard_unknown(id)).map(|name| standard_unknown(&name));
    let told: Vec<String> = told.into_iter().chain(unknown).collect();
    let standard = made["id"].as_u64().map_or_else(Vec::new, |id| s.weld_standard_told(id));
    let told: Vec<String> = told.into_iter().chain(standard.iter().map(|what| of_standard(what))).collect();
    let told = told.into_iter().chain(bare.then(|| WIDTH_NOT_ON_SYMBOL.to_owned()));
    for note in (flare && was_fillet).then(|| not_fillet.to_owned()).into_iter().chain(told) {
        match made.get_mut("notes").and_then(Value::as_array_mut) {
            Some(notes) => notes.push(note.into()),
            None => made["notes"] = Value::Array(vec![note.into()]),
        }
    }
    if !fuse.is_empty() {
        remove(s, &fuse);
    }
    Ok(made)
}

/// What the user is told of a symbol that says something else than its weld
/// ([`Session::weld_symbol_told`]).
pub(crate) fn symbol_only(what: &str) -> String {
    format!("On the symbol only: {what}.")
}

/// What the user is told of an edge weld given by its width alone ([`no_number`]).
const WIDTH_NOT_ON_SYMBOL: &str =
    "The symbol has no number: an edge weld's is the thickness of its weld metal, size s (ISO 2553:2019 5.10, AWS A2.4:2012 13.2), not its width w.";

/// Whether `settings` have an edge weld, on either side, whose width is given and not its thickness `s`, the one number
/// its symbol has. Not where the symbol is set by hand.
fn no_number(settings: &WeldSettings) -> bool {
    let wide = |kind: &str, size: &std::collections::BTreeMap<String, f64>| kind == "edge" && size.contains_key("w") && !size.contains_key("s");
    let other = settings.other_side.as_ref().filter(|_| settings.both_sides);
    settings.symbol_by_hand.is_none() && (wide(&settings.weld_type, &settings.size) || other.is_some_and(|o| wide(&o.weld_type, &o.size)))
}

/// What the user is told where a symbol's standard has no sign for something of its weld
/// ([`Session::weld_standard_told`]).
fn of_standard(what: &str) -> String {
    format!("Symbol standard: {what}.")
}

/// What the user is told of a weld whose symbol standard this version does not know
/// ([`Session::weld_standard_unknown`]).
fn standard_unknown(name: &str) -> String {
    format!(
        "Symbol standard: this version does not know \"{name}\". The weld is built without its symbol and held to ISO limits; saving keeps the name."
    )
}

/// What the user is told of a fillet made as a flare weld ([`rods_as_flare`]).
const FLARE_NOT_FILLET: &str = "two round bars side by side: made as a butt weld with a flare-V groove, not a fillet; the bars give its size, so a fillet's legs, throat, end shapes and blended toes do not apply";

/// What the user is told of a fillet picked on the rounded edges of two plates, made as the weld through the gap between them
/// ([`rods_as_flare`]).
const THROUGH_NOT_FILLET: &str = "two plates with rounded edges: made as a butt weld through the gap between them, not a fillet; the plates give its size, so a fillet's legs, throat, end shapes and blended toes do not apply";

/// A weld picked on two round bars side by side as the flare-V it is made as, or on two plates' rounded edges as the butt weld between them
/// ([`solidcraft_doc::weld_build::rods_as_flare`]); whether it was changed.
fn rods_as_flare(s: &Session, settings: &mut WeldSettings) -> bool {
    let Ok(state) = s.world_state() else { return false };
    let parts: Vec<(&str, _)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let Some(flare) = solidcraft_doc::weld_build::rods_as_flare(settings, &parts) else { return false };
    *settings = flare;
    true
}

/// A butt weld's groove as its picked plates are cut; one they do not tell stays as it is.
fn groove_of_plates(s: &Session, settings: &mut WeldSettings) {
    if settings.weld_type == "butt"
        && settings.picks.values().any(|group| !group.is_empty())
        && let Ok(state) = s.world_state()
        && let Some(groove) = crate::weld_beads::weld_groove_shape(settings, &state)
    {
        settings.groove = groove.into();
    }
}

/// The symbol `settings` make, with the groove depths given with `old`, which no setting holds.
fn built_again(settings: &WeldSettings, old: Option<&Symbol>) -> solidcraft_feature_weld::symbol_drawing::Result<Symbol> {
    let mut symbol = settings.symbol()?;
    symbol.keep_groove_depths(old.map(Symbol::groove_depths).unwrap_or_default());
    Ok(symbol)
}

/// The symbol a weld edited to `settings` by `cmd` takes where none is given: built again from
/// them, `None` where they have none. Refused where a groove depth given with `old` has no place in
/// it, whatever the reason: it is in no setting, so it would be gone without a word.
fn built_with_depths(cmd: &str, settings: &WeldSettings, old: &Symbol) -> Result<Option<Symbol>> {
    let symbol = built_again(settings, Some(old));
    if old.groove_depths() != symbol.as_ref().map(Symbol::groove_depths).unwrap_or_default() {
        let why = symbol.err().map_or_else(String::new, |why| format!(" ({why})"));
        return Err(bad(
            cmd,
            format!(
                "the groove depth given with this weld's symbol would be lost with these settings{why}: keep the groove, its sides and its partial depth as they were, or replace the weld with its `symbol` given too"
            ),
        ));
    }
    Ok(symbol.ok())
}

/// Whether `symbol` is the one `settings` make, a groove depth given with it aside: it follows them.
pub(super) fn is_built(settings: &WeldSettings, symbol: Option<&Symbol>) -> bool {
    symbol.is_some() && symbol == built_again(settings, symbol).ok().as_ref()
}

/// A weld whose picks run closed round their joint is all around, as the Weld panel ticks it by itself (W127), and so is
/// one along a sketch path that ends where it starts; any other stays as it is.
fn closed_all_around(s: &Session, settings: &mut WeldSettings) {
    if !settings.all_around {
        settings.all_around = runs_closed(s, settings);
    }
}

/// Whether the weld `settings` runs closed, on its parts or along its sketch path.
fn runs_closed(s: &Session, settings: &WeldSettings) -> bool {
    let Ok(state) = s.world_state() else { return false };
    if settings.path.is_some() {
        return matches!(settings.weld_type.as_str(), "fillet" | "butt" | "edge") && solidcraft_doc::weld_path::float_closes(settings, &state);
    }
    let closed = |told: &[WeldNotice]| crate::weld_beads::weld_runs_closed(settings, &state, told);
    if !settings.picks.values().any(|group| !group.is_empty()) || !closed(&[]) {
        return false;
    }
    // (edges picked all the way round are not all around where one of them gets no bead: its build tells)
    let parts: Vec<(&str, &solidcraft_doc::kernel::Body)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    if !solidcraft_doc::weld_build::fillet_picks_closed(settings, &parts) {
        return true;
    }
    solidcraft_doc::weld_build::build_weld(settings, &parts).map_or(true, |built| closed(&built.notices))
}

/// Weld Like This (#24180 W61): a new weld at `picks` or along `path` with the settings of weld
/// `id` ([`WeldSettings::on_another_joint`]).
fn like(s: &mut Session, p: &Value) -> Result<Value> {
    let mut on = liked(s, p)?;
    // (two round bars side by side are one joint)
    let joints = match s.world_state() {
        Ok(world) if !rods_as_flare(s, &mut on) => each_joint::runs(&on, &world),
        _ => Vec::new(),
    };
    if joints.is_empty() { like_one(s, p) } else { each_joint::each(s, "weld.like", p, joints, like_one) }
}

/// One weld of weld.like's `p`, whatever its picks lie on.
fn like_one(s: &mut Session, p: &Value) -> Result<Value> {
    let mut settings = liked(s, p)?;
    rods_as_flare(s, &mut settings);
    groove_of_plates(s, &mut settings);
    // (closed here where the weld copied is not: all around, unless that one runs closed too and its mark was taken off)
    let from = p.get("id").and_then(Value::as_u64).and_then(|id| s.doc.welds.iter().find(|w| w.id == id)).map(|w| &w.settings);
    if !from.is_some_and(|from| from.all_around_kept_off || (!from.all_around && runs_closed(s, from))) {
        closed_all_around(s, &mut settings);
    }
    let symbol = settings.symbol().ok();
    create_at_steps(s, settings, symbol, false, None, &[])
}

/// The settings of the weld that weld.like's `p` names, on the joint `p` gives.
fn liked(s: &Session, p: &Value) -> Result<WeldSettings> {
    const CMD: &str = "weld.like";
    let params: WeldLikeParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let from = s.doc.welds.iter().find(|w| w.id == params.id).map(|w| w.settings.clone());
    let from = from.ok_or_else(|| bad(CMD, "weld graphic does not exist"))?;
    // the new joint, read as weld.create reads it
    let mut place = p.clone();
    if let Some(raw) = place.as_object_mut() {
        raw.remove("id");
        raw.insert("weld_type".into(), from.weld_type.clone().into());
        // (tacks at points take a path of a sketch alone)
        raw.insert("tack_mode".into(), from.tack_mode.clone().into());
    }
    let (place, ..) = parse(s, &place)?;
    let mut settings = from.on_another_joint(place.picks, place.path);
    settings.spots_apart = false;
    // a floating groove sized by its plates' thickness alone has no size left on parts: the basic one
    if settings.size.is_empty() {
        settings.size = place.size;
    }
    settings.as_known().validate().map_err(|e| bad(CMD, e))?;
    Ok(settings)
}

/// The weld settings `weld.create` with `p` saves (sizes evaluated, checked), without building
/// its bead: the Weld panel's preview builds them as it is filled in. Without the joints an edited
/// weld keeps though their part is gone ([`lost_aside`]).
pub(crate) fn settings_of(s: &Session, p: &Value) -> Result<WeldSettings> {
    let (mut settings, _, replace) = parse(s, p)?;
    rods_as_flare(s, &mut settings);
    let saved: Vec<u64> = replace.into_iter().chain(fuse_of(p)).collect();
    lost_aside(s, &mut settings, &saved);
    Ok(settings)
}

/// `p` as weld.create's settings, its symbol and the weld it replaces.
fn parse(s: &Session, p: &Value) -> Result<(WeldSettings, Option<Symbol>, Option<u64>)> {
    const CMD: &str = "weld.create";
    // Deserialize the contract even in schema-off mode: wrong types must never turn into defaults.
    let p = &*ungrouped(p).map_err(|e| bad(CMD, e))?;
    let _: WeldCreateParams = serde_json::from_value(grouped(p.clone())).map_err(|e| bad(CMD, e.to_string()))?;
    // the weld an edit replaces is not a setting: taken out before main's settings_from reads them
    let replace = p.get("replace").and_then(Value::as_u64);
    let replaced: Vec<u64> = replace.into_iter().chain(fuse_of(p)).collect();
    let mut p = p.clone();
    if let Some(raw) = p.as_object_mut() {
        raw.remove("replace");
        raw.remove("fuse");
    }
    // an edited weld keeps a symbol standard this version does not know, named again or left out: the rest is
    // read without it
    let edited = replace.and_then(|id| s.doc.welds.iter().find(|w| w.id == id)).map(|w| &w.settings);
    let unknown = edited.filter(|saved| saved.unknown_standard().is_some()).map(|saved| saved.symbol_standard.clone());
    let unknown = unknown.filter(|name| p.get("symbol_standard").is_none_or(|given| given.is_null() || given == name.as_str()));
    if let (Some(_), Some(raw)) = (&unknown, p.as_object_mut()) {
        raw.remove("symbol_standard");
    }
    let (mut settings, mut symbol) = settings_from(s, CMD, &p, edited)?;
    if replace.is_none() && fillet_at_sheet(s, &p, &mut settings) && p.get("symbol").is_none_or(Value::is_null) {
        symbol = settings.symbol().ok();
    }
    // the old key sharp_mitre: corners mitred, unless corners are named (ruling of 18 Dec)
    if settings.sharp_mitre && settings.corners.is_empty() && matches!(settings.weld_type.as_str(), "fillet" | "edge") {
        settings.corners = "mitred".into();
    }
    if let Some(saved) = replace.and_then(|id| s.doc.welds.iter().find(|w| w.id == id)) {
        keep_unsaid(&mut settings, &saved.settings, |key| p.get(key).is_none());
        // (its picks come as the panel opened them: where its parts have moved them)
        if saved.settings.spots_apart && !settings.spots_apart {
            settings.spots_apart = s.weld_to_edit(saved.id).is_some_and(|(now, _)| spots_stand(&settings, &now));
        }
        // (the symbol was made before: its tail names what lies in the root, and a weld-on part)
        if (settings.root_insert.is_some() || settings.on_part.is_some()) && p.get("symbol").is_none_or(Value::is_null) {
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
    // what it runs from and to, found and named alike for the preview and for weld.create (W32)
    if settings.limits.is_some() {
        let state = s.world_state().map_err(|e| bad(CMD, e.to_string()))?;
        let saved = replace.and_then(|id| s.doc.welds.iter().find(|w| w.id == id));
        let limits = saved.and_then(|w| w.settings.limits.as_ref());
        solidcraft_doc::weld_follow::take_limits(&mut settings, limits, &state).map_err(|why| bad(CMD, why))?;
        if let Some(saved) = limits.and(saved) {
            settings.keep_measured(s.last_measured(saved));
            // (a number typed anew counts, also where a limit is gone)
            let typed = |of: &WeldSettings| of.extent_typed().unwrap_or_default();
            if typed(&settings).iter().zip(typed(&saved.settings)).any(|(now, was)| (now - was).abs() > 1e-4)
                && let Some(limits) = &mut settings.limits
            {
                limits.last = None;
            }
        }
        settings.validate().map_err(|e| bad(CMD, e))?;
    }
    // (no side for any pick: as none given)
    if settings.corner_sides.iter().all(String::is_empty) {
        settings.corner_sides.clear();
    }
    if settings.corner_sides.len() > 1 {
        let picks: usize = settings.picks.iter().filter(|(k, _)| k.as_str() != "start").map(|(_, picks)| picks.len()).sum();
        let given = settings.corner_sides.len();
        if given != picks {
            return Err(bad(CMD, format!("`corner_sides` gives {given} sides for {picks} picks: give one for each pick, or one for all")));
        }
    }
    // a corner between bends stays on the side saved for it, not where the pick's point is since the part moved,
    // until it is clicked anew (w611)
    if settings.corner_sides.is_empty()
        && s.doc.welds.iter().any(|w| replaced.contains(&w.id) && !w.settings.corner_sides.is_empty())
        && let Ok(state) = s.world_state()
    {
        let was: Vec<WeldSettings> = replaced.iter().filter_map(|&id| Some(s.weld_to_edit(id)?.0)).collect();
        let parts: Vec<(&str, _)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
        settings.corner_sides = solidcraft_doc::weld_build::corner_sides_kept(&settings, &was, &parts);
    }
    // both sides of a T cut from one face: the groove, and behind the stem a fillet of its own, at its
    // basic size unless `other_side` gives it (W62, AlexanderMech 21 Dec)
    if settings.both_sides
        && settings.other_side.is_none()
        && settings.weld_type == "butt"
        && let Ok(state) = s.world_state()
        && crate::weld_beads::weld_t_cut_one_face(&settings, &state)
    {
        if p.get("groove").is_none_or(Value::is_null)
            && let Some(groove) = crate::weld_beads::weld_groove_shape(&settings, &state)
        {
            settings.groove = groove.into();
        }
        // (a flare's other side is its far channel, not a fillet)
        if !solidcraft_doc::weld::FLARE_GROOVES.contains(&settings.groove.as_str()) {
            settings.other_side = Some(solidcraft_doc::weld::WeldOtherSide::default());
        }
        // (a symbol given with the weld stays the caller's)
        if p.get("symbol").is_none_or(Value::is_null) {
            symbol = settings.symbol().ok();
        }
    }
    if let Some(name) = unknown {
        settings.symbol_standard = name;
    }
    Ok((settings, symbol, replace))
}

/// A fillet given no size is as large as the thinnest sheet it is picked on is thick, by its leg, as the Weld panel opens
/// it (W111, AlexanderMech 19 Dec), and so is the other side's; on no sheet each keeps its basic size. Whether one was changed.
fn fillet_at_sheet(s: &Session, p: &Value, settings: &mut WeldSettings) -> bool {
    let open = |p: &Value, kind: &str| kind == "fillet" && p.get("size").is_none();
    let own = open(p, &settings.weld_type);
    let other = settings.other_side.as_ref().is_some_and(|o| p.get("other_side").is_some_and(|p| open(p, &o.weld_type)));
    if !own && !other {
        return false;
    }
    let Some(thick) = s.picked_sheet(settings) else { return false };
    let size = std::collections::BTreeMap::from([("z".to_owned(), thick)]);
    if let Some(side) = settings.other_side.as_mut().filter(|_| other) {
        (side.size, side.size_by_leg) = (size.clone(), true);
    }
    if own {
        (settings.size, settings.size_by_leg) = (size, true);
    }
    true
}

/// Whether the spots of `new` are those of `saved`: the same clicks on the same parts, as large and by the same process.
fn spots_stand(new: &WeldSettings, saved: &WeldSettings) -> bool {
    let sized = |(key, v): (&String, &f64)| saved.size.get(key).is_some_and(|was| (v - was).abs() < 1e-6);
    if new.process != saved.process || new.size.len() != saved.size.len() || !new.size.iter().all(sized) {
        return false;
    }
    let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3);
    let at = |p: &WeldPick| p.point.or(p.edge).or(p.face);
    let same = |a: &WeldPick, b: &WeldPick| a.body == b.body && at(a).zip(at(b)).is_some_and(|(a, b)| near(a, b));
    let picks = |a: &[WeldPick], b: &[WeldPick]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b));
    new.picks.len() == saved.picks.len() && new.picks.iter().all(|(group, a)| saved.picks.get(group).is_some_and(|b| picks(a, b)))
}

/// What an edit (`replace`) keeps of the weld `saved` it replaces, where its parameters leave it
/// `unsaid`: the settings the Weld panel has no box for, and those weld.create has no parameter
/// for. A setting of one weld type stays only with that type, and the stretch and the run of its
/// joint only with the picks they were read from.
pub(super) fn keep_unsaid(new: &mut WeldSettings, saved: &WeldSettings, unsaid: impl Fn(&str) -> bool) {
    new.all_around_kept_off = saved.all_around_kept_off;
    let picked = |s: &WeldSettings| -> Vec<(String, Option<String>, Option<usize>)> {
        let groups = s.picks.iter().filter(|(group, _)| group.as_str() != "start");
        groups.flat_map(|(group, picks)| picks.iter().map(move |p| (group.clone(), p.body.clone(), p.index))).collect()
    };
    if picked(new) == picked(saved) {
        (new.stretch, new.contact) = (saved.stretch, saved.contact);
    }
    if unsaid("tolerances") {
        new.tolerances = saved.tolerances.clone();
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
    // what is set on its symbol alone stays, until `symbol` says otherwise (null: as built)
    if unsaid("symbol") {
        new.symbol_by_hand = saved.symbol_by_hand.clone();
    }
    // the weld-on part a stud weld holds: weld.create has no parameter for it (W207)
    new.on_part = saved.on_part.clone();
    // the shape of its projections, while it is a projection weld
    if unsaid("projection") && new.process.as_deref().is_some_and(|p| p.starts_with("23")) {
        new.projection = saved.projection;
    }
    if unsaid("nugget_depth") {
        new.nugget_depth = saved.nugget_depth;
    }
    // an older design's spots across a wide gap, until they are edited
    new.spots_apart = saved.spots_apart && spots_stand(new, saved);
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
    if unsaid("root_height") && new.root == "melt_through" {
        new.root_height = saved.root_height;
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
        "consumable" if settings.root_height.is_some() || !matches!(settings.root.as_str(), "as_welded" | "melt_through") => {
            Some("`root_insert` consumable: it makes the root bead itself; leave out the backing and `root_height`".into())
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
    if settings.root_height.is_some() && settings.root != "melt_through" {
        return Some("`root_height`: how high a root bead is asked goes with `root` melt_through (ISO 2553:2019 4.5.5)".into());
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
    if settings.back_run_after && settings.root != "backing_run" {
        return Some("`back_run_after`: the order of a groove and its backing run belongs to the root backing_run".into());
    }
    if settings.root_gap.is_some() && kind != "butt" {
        return Some("`root_gap`: a root gap belongs to a butt weld's groove".into());
    }
    // (an edge weld's on a mitre, the butt's bead there; on another joint the builder tells it has none)
    let blends = |kind: &str| matches!(kind, "fillet" | "butt") || (kind == "edge" && settings.path.is_none());
    let other_blended = settings.other_side.as_ref().is_some_and(|o| o.blend_toes && !blends(&o.weld_type));
    if other_blended || (settings.blend_toes && !blends(kind)) {
        return Some("`blend_toes`: toes are blended on fillet and butt welds, and on an edge weld on a mitre (ISO 2553:2019 Table 3 No. 4)".into());
    }
    // (blended toes on the other side's own weld alone take it too)
    let blended = (settings.blend_toes && blends(kind)) || settings.other_side.as_ref().is_some_and(|o| o.blend_toes);
    if settings.overlap.is_some() && !(kind == "surfacing" || blended) {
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
    // a fillet given by its leg or its throat alone is sized by that one, as it is built: the panel
    // opened a z saved without `size_by_leg` as its empty throat's 3 mm, and the symbol had no size
    let fillet = raw.get("weld_type").and_then(Value::as_str).is_none_or(|t| t == "fillet");
    let given = |key: &str| raw.get("size").is_some_and(|size| size.get(key).is_some());
    let (throat, leg) = (given("a"), given("z"));
    if fillet && throat != leg {
        raw.insert("size_by_leg".into(), leg.into());
    }
    Ok(())
}

/// The joints of the welds `saved` that `settings`, their edit, leaves as they are though their part is
/// gone, taken out of `settings` ([`solidcraft_doc::weld_follow::set_lost_aside`]).
fn lost_aside(s: &Session, settings: &mut WeldSettings, saved: &[u64]) -> Vec<(String, WeldPick)> {
    if saved.is_empty() {
        return Vec::new();
    }
    let Ok(state) = s.world_state() else { return Vec::new() };
    let parts: Vec<&solidcraft_doc::ModelBody> = state.bodies.iter().collect();
    let welds = s.doc.welds.iter().filter(|w| saved.contains(&w.id));
    welds.flat_map(|w| solidcraft_doc::weld_follow::set_lost_aside(settings, &w.settings, &parts)).collect()
}

/// Why a weld with nothing picked and no path is refused (weld.create and the Weld panel).
pub(crate) const NO_PLACE: &str = "pick the joint first: a weld needs the faces or edges it joins, or a sketch path";

/// Whether `settings` places the weld anywhere: picks or a sketch path.
pub(crate) fn has_place(settings: &WeldSettings) -> bool {
    settings.picks.values().any(|group| !group.is_empty()) || settings.path.is_some()
}

/// The weld that already lies where `settings` would on `state` ([`solidcraft_doc::weld::place_taken`]). In a corner between
/// bends that is told by the skin of the sheet each lies level with, not by the faces picked, and how they lie there.
pub(super) fn place_taken<'a>(
    s: &'a Session,
    settings: &WeldSettings,
    state: &solidcraft_doc::ModelState,
) -> Option<(&'a WeldRecord, Option<CornerMeet>)> {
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
        let whole = |s: &WeldSettings| s.all_around || s.extent.is_some() || s.limits.is_some() || s.spans.is_some();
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

/// [`create_parsed`], where a plate steps back at an end of the joint a weld for each part of it
/// ([`crate::weld_beads::weld_at_steps`]), the first in the place of `replace`: the first one's reply, with the ids of all and a
/// note. A refusal ends the command, which leaves the design as it was.
fn create_at_steps(
    s: &mut Session,
    settings: WeldSettings,
    symbol: Option<Symbol>,
    given: bool,
    replace: Option<u64>,
    fuse: &[u64],
) -> Result<Value> {
    let welds = match s.world_state() {
        // (not one whose look alone was changed, nor one that takes others in)
        Ok(world) if fuse.is_empty() && !replace.is_some_and(|old| s.weld_stands(old, &settings, &world)) => {
            crate::weld_beads::weld_at_steps(&settings, &world)
        }
        _ => Vec::new(),
    };
    if welds.is_empty() {
        return create_parsed_with(s, settings, symbol, given, replace, fuse);
    }
    let mut notes = vec![s.weld_text(&solidcraft_doc::weld_build::steps_told(&welds))];
    let (mut first, mut all) = (None, Vec::new());
    for one in welds {
        let symbol = one.symbol().ok();
        let made = create_parsed_with(s, one, symbol, false, replace.filter(|_| first.is_none()), &[])?;
        let number = made["number"].as_str().unwrap_or_default();
        notes.extend(made["notes"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|note| format!("{number}: {note}")));
        all.push(made["id"].clone());
        first = first.or(Some(made));
    }
    let mut first = first.ok_or_else(|| bad("weld.create", NO_PLACE))?;
    (first["all"], first["notes"]) = (serde_json::json!(all), serde_json::json!(notes));
    Ok(first)
}

pub(super) fn create_parsed(s: &mut Session, settings: WeldSettings, symbol: Option<Symbol>, replace: Option<u64>, fuse: &[u64]) -> Result<Value> {
    create_parsed_with(s, settings, symbol, false, replace, fuse)
}

/// `given`: a whole `symbol` was given with the weld, not built from its settings.
pub(super) fn create_parsed_with(
    s: &mut Session,
    mut settings: WeldSettings,
    mut symbol: Option<Symbol>,
    given: bool,
    replace: Option<u64>,
    fuse: &[u64],
) -> Result<Value> {
    const CMD: &str = "weld.create";
    let own_symbol = settings.limits.is_some() && is_built(&settings, symbol.as_ref());
    let saved: Vec<u64> = replace.into_iter().chain(fuse.iter().copied()).collect();
    let lost = lost_aside(s, &mut settings, &saved);
    // Validate saved references against exact topology, never the display mesh.
    if settings.picks.values().flatten().any(|pick| pick.body.is_some()) {
        let state = s.world_state().map_err(|e| bad(CMD, e.to_string()))?;
        if replace.is_some()
            && let Some(why) = s.edited_in_flat(&settings, &state)
        {
            return Err(bad(CMD, why));
        }
        for (group, picks) in &settings.picks {
            for (n, pick) in picks.iter().enumerate() {
                pick_on_part(&state, group, n, pick)?;
            }
        }
    }
    let (mut built, mut notes) = built_to_place(s, CMD, &mut settings, replace, &saved)?;
    // a throat still here in an AWS design has no leg that keeps it, so no callout either (W42)
    if s.doc.weld_standard.as_deref() == Some(AWS) {
        by_leg(s, &mut settings)
            .map_err(|why| bad(CMD, format!("the design's weld standard {AWS} sizes a fillet by its leg, and {why}: give its leg z")))?;
    }
    // what its limits measured is saved with it, and its own symbol says that length (W32)
    solidcraft_doc::weld_build::keep_laid(&mut settings, built.notices());
    if own_symbol {
        symbol = built_again(&settings, symbol.as_ref()).ok();
    }
    // with no symbol given (the panel has none for a size it cannot work out, as 7 mm + 7 mm) the
    // groove depths given with the old one stay, on the weld as it is saved
    if !given
        && let Some(old) = s.doc.welds.iter().find(|w| Some(w.id) == replace).and_then(|w| w.symbol.as_ref())
        && old.groove_depths().iter().any(Option::is_some)
    {
        symbol = built_with_depths(CMD, &settings, old)?;
    }
    // the joints set aside stay saved, and the weld tells of them, as when it is followed (WW1)
    if let Some((_, first)) = lost.first() {
        let why = format!("part `{}` is gone", first.body.as_deref().unwrap_or_default());
        built.tell([WeldNotice::JointsLost { count: lost.len(), why }]);
    }
    for (group, pick) in lost {
        settings.picks.entry(group).or_default().push(pick);
    }
    // nor a weld its standard has no callout for, as weld.standard refuses to switch to it (#37634).
    // JIS, GB/T and GOST accept the weld and tell of it in `notes` instead (`weld_standard_told`).
    // Lengths laid in a row are left out of the question: AWS has no callout with their number
    // here, and such a weld is taken all the same.
    if let Some(name) = s.doc.weld_standard.as_deref()
        && !solidcraft_feature_weld::symbol_drawing::Convention::named(name).is_ok_and(tells_not_refuses)
    {
        let check = WeldSettings { symbol_standard: name.to_owned(), ..settings.clone() };
        if let Some(why) = symbol.clone().or_else(|| check.symbol().ok()).and_then(|mut symbol| {
            for side in [&mut symbol.arrow_side, &mut symbol.other_side].into_iter().flatten() {
                side.intermittent = None;
            }
            no_callout(&symbol, &check)
        }) {
            return Err(bad(
                CMD,
                format!(
                    "the design's weld standard {name} has no symbol for this weld ({why}): give it a size, or a symbol with a shorter tail, that the standard can draw"
                ),
            ));
        }
    }
    if let Some(old) = replace {
        let at = s.doc.welds.iter().position(|w| w.id == old).ok_or_else(|| bad(CMD, "the weld to replace does not exist"))?;
        let state = s.world_state().map_err(|e| bad(CMD, e.to_string()))?;
        // (a new weld's stud over another weld's is left out below; an edited one stays, and is told of)
        let over = built.laid().map_or_else(Vec::new, |laid| s.studs_over_others(old, &settings, laid, &state));
        built.tell(over.iter().cloned().map(WeldNotice::Curved));
        notes.extend(over.iter().map(|n| s.weld_text(n)));
        let weld = &mut s.doc_mut().welds[at];
        (weld.settings, weld.symbol) = (settings, symbol);
        let (id, number) = (weld.id, weld.number);
        built.keep(s, id);
        notes.extend(s.tell_hidden_weld(id, &state));
        return serde_json::to_value(WeldCreated { id, number: format!("W{number}"), all: Vec::new(), notes, param_warnings: Vec::new() })
            .map_err(|e| bad(CMD, e.to_string()));
    }
    let (id, number) = add(s, CMD, settings, symbol, built, &mut notes)?;
    serde_json::to_value(WeldCreated { id, number: format!("W{number}"), all: Vec::new(), notes, param_warnings: Vec::new() })
        .map_err(|e| bad(CMD, e.to_string()))
}
/// The beads a weld about to be saved was built with.
enum BuiltToPlace {
    /// Built, or previewed, on this model, with the builder's notices.
    Placed(std::sync::Arc<solidcraft_doc::ModelState>, Vec<solidcraft_doc::kernel::Body>, std::sync::Arc<[WeldNotice]>),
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

    /// What the builder tells of them.
    fn notices(&self) -> &[WeldNotice] {
        match self {
            Self::Placed(.., notices) => notices,
            Self::Early(_) | Self::Stands => &[],
        }
    }

    /// Tell `more` with them.
    fn tell(&mut self, more: impl IntoIterator<Item = WeldNotice>) {
        if let Self::Placed(.., notices) = self {
            *notices = notices.iter().cloned().chain(more).collect();
        }
    }

    /// The weld as laid, to compare with the others. `None` where it stands as it was.
    fn laid(&self) -> Option<BuiltWeld> {
        match self {
            Self::Placed(_, beads, notices) => Some(BuiltWeld { bodies: beads.clone(), notices: notices.to_vec() }),
            Self::Early(beads) => Some(BuiltWeld { bodies: beads.clone(), notices: Vec::new() }),
            Self::Stands => None,
        }
    }
}
/// The checks a weld passes before weld.create or weld.copy (`cmd`) saves it: it has a place and
/// its bead builds. Its picks get their names. Gives the beads and what the builder tells of them.
/// `replace` is the weld an edit replaces, `saved` that one and those the edit takes in.
fn built_to_place(
    s: &mut Session,
    cmd: &str,
    settings: &mut WeldSettings,
    replace: Option<u64>,
    saved: &[u64],
) -> Result<(BuiltToPlace, Vec<String>)> {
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
    settings.inches = crate::weld_beads::in_inches(&s.doc);
    settings.halves = s.halves_kept(settings, replace, &state);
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
        let (beads, mut told, notices) = crate::weld_beads::build_saving_start(settings, &state).map_err(|why| bad(cmd, s.weld_text(&why)))?;
        s.spot_notes_by_metal(&mut told, &notices, &state);
        let told = solidcraft_feature_weld::weld_grade::words_that_count(told, &notices, s.doc.weld_execution_class);
        notes = told.iter().map(|n| s.weld_text(n)).collect();
        BuiltToPlace::Placed(state.clone(), beads, notices)
    };
    // the picks an edit left alone keep their saved names: a piece of a cut edge has the name of
    // the whole, so the one joint is back when the cut is gone. (Not where a piece was taken out:
    // the whole's name would weld it again, so the ones left are named as the pieces they are)
    for (now, _) in saved.iter().filter_map(|&id| s.weld_to_edit(id)) {
        for (group, picks) in &mut settings.picks {
            let Some(now) = now.picks.get(group) else { continue };
            let place = |p: &WeldPick| (p.body.clone(), p.index, p.edge, p.face, p.point);
            let sent: Vec<_> = picks.iter().map(place).collect();
            for pick in picks.iter_mut() {
                let Some(kept) = now.iter().find(|p| place(p) == place(pick)) else { continue };
                // (a place beside each length of a foot cut since, all on the one face, are pieces too: W785)
                let length = |p: &WeldPick| p.face != kept.face && p.from_edges.as_ref().is_some_and(|from| from.on.is_some());
                let piece = |p: &&WeldPick| p.name == kept.name && ((&p.body, p.index) != (&kept.body, kept.index) || length(p));
                if !now.iter().filter(piece).all(|p| sent.contains(&place(p))) {
                    // (sent with the whole's name, as saved: a script's, w566)
                    pick.name = pick.name.take().filter(|name| kept.name.as_ref() != Some(name));
                } else if pick.name.is_none() {
                    (pick.name, pick.from_edges) = (kept.name.clone(), kept.from_edges.clone());
                }
            }
        }
    }
    // saved with their names, so a later move or edit of the parts finds them (SY20: a moved
    // web left its unnamed edge pick "not where it was picked", lost)
    let parts: Vec<&solidcraft_doc::ModelBody> = state.bodies.iter().collect();
    solidcraft_doc::weld_follow::name_new_picks(settings, &parts);
    // a corner or a sketch point clicked now goes with its part (w660); one the weld has as saved stays as it is
    let loose = |p: &WeldPick| p.point.is_some() && p.from_edges.is_none();
    if settings.path.is_none() && (!settings.corners_at.is_empty() || settings.picks.values().flatten().any(loose)) {
        let was = saved.iter().filter_map(|&id| s.weld_to_edit(id)).flat_map(|(now, _)| now.picks.into_values().flatten());
        let had: Vec<[f64; 3]> = was.filter_map(|p| p.point).collect();
        solidcraft_doc::weld_follow::tie_points(settings, &had, &parts);
    }
    // (and with the sketch point it is, W89)
    solidcraft_doc::weld_follow::tie_sketch_points(settings, &state);
    settings.over.clear();
    settings.inches = false;
    settings.halves.clear();
    Ok((built, notes))
}
/// A new weld with `settings` and `symbol` added to the design with the beads it was `built` with, its id and number:
/// weld.create's and weld.copy's checks on the design's limits, on spot ids and on the welds there are. What is told of
/// it is put to `notes`.
fn add(
    s: &mut Session,
    cmd: &str,
    mut settings: WeldSettings,
    mut symbol: Option<Symbol>,
    mut built: BuiltToPlace,
    notes: &mut Vec<String>,
) -> Result<(u64, u32)> {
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
    // a stud over one of another weld is left out and told, and the others are laid, as within one weld (w831)
    if settings.weld_type == "stud"
        && let Some(laid) = built.laid()
        && let Some(again) = built.laid()
        && let Some((mut left, told)) = s.studs_left(&settings, again, &state)
    {
        let (beads, _, notices) = crate::weld_beads::build_saving_start(&mut left, &state).map_err(|why| bad(cmd, s.weld_text(&why)))?;
        // (a click that stands for another stud too: that one is the user's to take out)
        if beads.len() + told.len() != laid.bodies.len() {
            let words: Vec<String> = told.iter().filter_map(WeldNotice::text).map(|n| s.weld_text(&n)).collect();
            return Err(bad(cmd, format!("take these out of the picks: {}", words.join(" "))));
        }
        // (one that does not fit is told by its number among the clicks as they came, not among those left)
        let gone = |n: &&WeldNotice| matches!(n, WeldNotice::StudLeftOut { .. });
        let kept = notices.iter().filter(|n| !gone(n)).chain(laid.notices.iter().filter(gone));
        let notices: std::sync::Arc<[_]> = kept.cloned().chain(told).collect();
        *notes = left.notices_in_words(&notices).iter().map(|n| s.weld_text(n)).collect();
        symbol = left.symbol().ok().or(symbol);
        (settings, built) = (left, BuiltToPlace::Placed(state.clone(), beads, notices));
    }
    // nor on the same joint and side picked another way (B18-6: by the foot's edge, then by its faces)
    if let Some(laid) = built.laid()
        && let Some(name) = s.weld_on_same_joint(&settings, laid, &state)
    {
        return Err(bad(cmd, format!("weld {name} is already here, on the same side: edit it instead")));
    }
    let number = solidcraft_doc::weld::next_number(&s.doc.welds).ok_or_else(|| bad(cmd, "too many weld numbers"))?;
    if s.doc.next_item_id()? > solidcraft_doc::MAX_FEATURE_ID {
        return Err(bad(cmd, "too many document identities"));
    }
    let id = s.doc_mut().allocate_id()?;
    s.doc_mut().welds.push(WeldRecord {
        id,
        number,
        label: None,
        settings,
        symbol,
        symbol_place: None,
        suppressed: false,
        symbol_deleted: false,
        review: None,
        tests: Vec::new(),
    });
    built.keep(s, id);
    notes.extend(s.tell_hidden_weld(id, &state));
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
    // (a copy is a new weld: across no wider gap than one)
    let (settings, symbol) = (WeldSettings { spots_apart: false, ..record.settings.clone() }, record.symbol.clone());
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
    let (built, mut notes) = built_to_place(s, CMD, &mut settings, None, &[])?;
    let (id, number) = add(s, CMD, settings, symbol, built, &mut notes)?;
    serde_json::to_value(WeldCopied { id, number: format!("W{number}"), notes, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// The welds weld.create's `p` takes in ([`may_fuse`]); [`parse`] refuses what is no list of ids.
fn fuse_of(p: &Value) -> Vec<u64> {
    p.get("fuse").and_then(|ids| serde_json::from_value(ids.clone()).ok()).unwrap_or_default()
}
/// Whether the weld `settings`, which replaces `replace`, may take the welds `fuse` in (W125): other
/// welds of its type, each with every pick of its own among its picks, so that no joint is lost.
fn may_fuse(s: &Session, settings: &WeldSettings, replace: Option<u64>, fuse: &[u64]) -> std::result::Result<(), String> {
    if replace.is_none_or(|old| fuse.contains(&old)) {
        return Err("`fuse` names the other welds that the weld in `replace` takes in".into());
    }
    for id in fuse {
        let weld = s.doc.welds.iter().find(|w| w.id == *id).ok_or_else(|| format!("`fuse`: there is no weld {id}"))?;
        if weld.settings.weld_type != settings.weld_type || weld.settings.path.is_some() || !has_picks_of(s, settings, weld) {
            return Err(format!("`fuse`: {} goes into a weld of its type that has all its picks", weld.name()));
        }
    }
    Ok(())
}
/// Whether every pick of the saved weld `weld` is among those of `settings`.
pub(crate) fn has_picks_of(s: &Session, settings: &WeldSettings, weld: &WeldRecord) -> bool {
    let named = |p: &WeldPick| (p.body.clone(), p.index, p.edge.is_some(), p.point.map(|at| at.map(f64::to_bits)));
    let picked: Vec<_> = settings.picks.values().flatten().map(named).collect();
    // (where they are now, as the Weld panel opens it: each piece of an edge cut since)
    let now = s.weld_to_edit(weld.id).map_or_else(|| weld.settings.clone(), |(now, _)| now);
    let mut own = now.picks.iter().filter(|(group, _)| group.as_str() != "start").flat_map(|(_, picks)| picks);
    own.all(|p| picked.contains(&named(p)))
}
/// A fillet weld's size measured up to a picked edge, face or vertex (T355, the Size tab's "Up to"
/// button): once, as a number the panel writes into the size field. Nothing is saved; a refusal
/// comes back in the builder's words.
fn size_up_to(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.size_up_to";
    let _: WeldSizeUpToParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let mut weld = p.get("weld").and_then(Value::as_object).cloned().ok_or_else(|| bad(CMD, "weld must be an object"))?;
    // the weld's own sizes and symbol are not read: a size half typed never stops the measure
    // (but a concave face's depth, which its throat is measured under)
    let dip = |size: Value| length(s, CMD, &req_expr(CMD, &size, "h").ok()?).ok().filter(|h| *h > 0.0);
    let depth = weld.remove("size").and_then(dip);
    // (the other side's own weld's alike, W477)
    let other_depth = weld.get_mut("other_side").and_then(Value::as_object_mut).and_then(|other| other.remove("size")).and_then(dip);
    weld.remove("symbol");
    let (mut settings, _) = settings_from(s, CMD, &Value::Object(weld), None)?;
    settings.size.extend(depth.map(|h| ("h".to_owned(), h)));
    if let Some(other) = settings.other_side.as_mut() {
        other.size.extend(other_depth.map(|h| ("h".to_owned(), h)));
    }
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
fn next(s: &mut Session, p: &Value) -> Result<Value> {
    step(s, p, "weld.next", false)
}
fn previous(s: &mut Session, p: &Value) -> Result<Value> {
    step(s, p, "weld.previous", true)
}
/// The weld after the one named, or before it (`back`), in the design's order and round its ends
/// (W66); none named: the first, or the last.
fn step(s: &Session, p: &Value, cmd: &str, back: bool) -> Result<Value> {
    let params: WeldStepParams = serde_json::from_value(p.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    let welds = &s.doc.welds;
    let count = welds.len();
    let at = match params.id {
        Some(id) => {
            let from = welds.iter().position(|w| w.id == id).ok_or_else(|| bad(cmd, "weld graphic does not exist"))?;
            (from + if back { count - 1 } else { 1 }) % count
        }
        None if back => count.saturating_sub(1),
        None => 0,
    };
    let weld = welds.get(at).ok_or_else(|| bad(cmd, "the design has no welds"))?;
    let (number, label) = (format!("W{}", weld.number), weld.label.clone());
    serde_json::to_value(WeldStepped { id: weld.id, number, label, place: at + 1, count, param_warnings: Vec::new() })
        .map_err(|e| bad(cmd, e.to_string()))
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
    use solidcraft_feature_weld::weld_grade::{Grade, below_class, counts, of_built};
    let state = s.world_state().map_err(|e| bad(cmd, e.to_string()))?;
    let state = s.assembled(state);
    s.settle_saved_beads(&state);
    let numbers: Vec<(u32, bool, Option<String>)> = doc.welds.iter().map(|w| (w.number, w.suppressed, w.label.clone())).collect();
    // the welds converted to bodies (weld.to_bodies): told as such, and not built, which would be
    // over their own body (SY17, WW8: "failed" or "built"; a curved one for over a minute)
    let converted = s.converted_welds();
    // a weld whose beads this session holds, built from its settings on this world, is read from
    // them; only the others are followed and built (item 20: 156 welds, 44 s every status)
    let held: Vec<Option<std::sync::Arc<[solidcraft_doc::weld_build::WeldNotice]>>> =
        doc.welds.iter().map(|w| if converted.contains(&w.id) { Some(std::sync::Arc::from([])) } else { s.weld_built_on(w.id, &state) }).collect();
    let saved: Vec<(u64, solidcraft_doc::weld::WeldSettings)> =
        doc.welds.iter().zip(&held).filter(|(_, h)| h.is_none()).map(|(w, _)| (w.id, w.settings.clone())).collect();
    let mut rest = doc.clone();
    rest.welds.retain(|w| saved.iter().any(|(id, _)| *id == w.id));
    for w in &mut rest.welds {
        w.settings.over = s.seams_beside(&w.settings, None, &state);
        let last = s.last_measured(w);
        w.settings.keep_measured(last);
        w.settings.inches = crate::weld_beads::in_inches(&s.doc);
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
    // a weld on a sheet unfolded flat is hidden (WS1), also one whose beads this session holds
    // (B39-6) and one that finds the sheet by contact (B39-5)
    let flat = s.flat_sheets();
    let mut in_flat = Vec::new();
    for f in &mut all {
        let Some(w) = doc.welds.iter().find(|w| w.id == f.id).filter(|_| !flat.is_empty()) else { continue };
        let laid = f.built.as_ref().map_or(&[][..], |b| b.bodies.as_slice());
        if let Some(why) = s.weld_in_flat(w, laid, &flat, &state) {
            f.status = WeldStatus::Suppressed(why);
            in_flat.push(f.id);
        }
    }
    // a weld refused because a part it finds by contact is left out of the design says so, not the
    // builder's refusal (W99): no pick names that part, so no pick was lost. The design with its
    // left out features back is evaluated once, and only where a weld does not build
    let mut whole = None;
    let mut spots_aside = std::collections::BTreeMap::new();
    let mut on_another = std::collections::BTreeMap::new();
    for f in &mut all {
        let Some(w) = doc.welds.iter().find(|w| w.id == f.id && !w.suppressed && !converted.contains(&w.id)) else { continue };
        let refused = match &f.status {
            WeldStatus::Failed(_) | WeldStatus::NoLongerFits { .. } => true,
            // (a spot with no sheet under it is drawn as its mark, and told as failed below where no other one joins)
            WeldStatus::Built => {
                f.built.iter().flat_map(|b| &b.notices).any(|n| matches!(n, solidcraft_doc::weld_build::WeldNotice::SpotJoinsNothing { .. }))
            }
            _ => false,
        };
        // (one that builds may have found another part nearby in its place, W932)
        if !refused && !(matches!(f.status, WeldStatus::Built) && crate::weld_beads::names_one_part(&w.settings)) {
            continue;
        }
        // (looked at already as its beads were built: the design is not evaluated again for it)
        if !refused && let Some(known) = s.on_another_known(w.id, &state) {
            on_another.extend(known.map(|told| (w.id, told)));
            continue;
        }
        let Some(whole) = whole.get_or_insert_with(|| s.world_with_left_out()) else { break };
        if !refused {
            let laid = f.built.as_ref().map_or(&[][..], |b| b.bodies.as_slice());
            if let Some(told) = s.weld_on_another(w.id, &w.settings, laid, &state, whole) {
                on_another.insert(w.id, told);
            }
            continue;
        }
        let Some(why) = s.weld_left_out(&w.settings, &state, whole) else { continue };
        match f.built.as_mut().map(|built| (s.weld_spots_alone(w.id, built), built)) {
            // some of its spots only: hidden alone, the others stand
            Some((alone, built)) if alone > 0 => {
                built.notices.retain(|n| !matches!(n, solidcraft_doc::weld_build::WeldNotice::SpotJoinsNothing { .. }));
                spots_aside.insert(w.id, crate::weld_beads::spots_hidden(alone, &why));
            }
            _ => f.status = WeldStatus::Suppressed(why),
        }
    }
    let welds = all
        .into_iter()
        .zip(numbers)
        .map(|(w, (number, suppressed, label))| {
            let name = label.clone().unwrap_or_else(|| format!("W{number}"));
            let mut entry = WeldStatusEntry {
                id: w.id,
                number: format!("W{number}"),
                label,
                status: WeldStatusKind::Built,
                grade: None,
                why: None,
                members: Vec::new(),
                notices: Vec::new(),
                size: None,
                fits_mm: None,
                part: None,
                faces: Vec::new(),
                notes: Vec::new(),
                last_good_shape: false,
            };
            let mut grade = Grade::Fault;
            entry.last_good_shape = !matches!(w.status, WeldStatus::Built)
                && !matches!(w.status, WeldStatus::Suppressed(_))
                && !in_flat.contains(&w.id)
                && s.weld_shows_last_good(w.id);
            let some_joined = w.built.as_ref().is_some_and(|b| s.weld_spots_alone(w.id, b) > 0);
            if !suppressed
                && !converted.contains(&w.id)
                && let (WeldStatus::Built, Some(built), Some(weld)) = (&w.status, &w.built, doc.welds.iter().find(|of| of.id == w.id))
            {
                let joined = s.weld_members(weld, &built.bodies, &state);
                entry.members = joined.into_iter().map(|(part, found)| crate::schema::weld::WeldMember { part, found }).collect();
            }
            match w.status {
                WeldStatus::Built => {
                    let mut notices = w.built.map(|b| b.notices).unwrap_or_default();
                    notices.retain(|n| counts(n, doc.weld_execution_class));
                    // a spot with no sheet under it is drawn as its mark and joins nothing: not
                    // built (WW3, 18 Dec), where no other spot of the weld joins; a notice of it otherwise
                    let alone = notices.iter().find(|n| matches!(n, solidcraft_doc::weld_build::WeldNotice::SpotJoinsNothing { .. }));
                    if let Some(alone) = alone.filter(|_| !some_joined) {
                        (entry.status, entry.why) = (WeldStatusKind::Failed, alone.text());
                        entry.members.clear();
                    }
                    // (what the sheets are made of may have changed since they were welded, W47)
                    let notices = s.spots_by_metal(&notices, &state).unwrap_or(notices);
                    entry.notices = solidcraft_doc::weld_build::in_words(&notices);
                    entry.notices.extend(spots_aside.remove(&w.id));
                    entry.notices.extend(on_another.remove(&w.id));
                    entry.notices.extend(s.bead_as_saved(w.id).filter(|_| !suppressed).map(|how| as_saved(&how)));
                    let settings = doc.welds.iter().find(|d| d.id == w.id).map(|d| &d.settings);
                    let inches = crate::weld_beads::in_inches(&doc);
                    grade = settings.map(|s| of_built(&notices, &solidcraft_doc::weld::WeldSettings { inches, ..s.clone() })).unwrap_or_default();
                    // (what else is told of it is a notice too, but not a value the user set on the symbol alone: he asked for it)
                    let by_hand = s.weld_symbol_told(w.id).map(|what| symbol_only(&what));
                    let by_builder = entry.notices.len() + usize::from(by_hand.is_some());
                    let laid = doc.welds.iter().find(|x| x.id == w.id && !suppressed);
                    entry.notices.extend(laid.and_then(|x| s.spots_beside_told(Some(w.id), &x.settings, &notices, &state)));
                    entry.notices.extend(by_hand);
                    if entry.notices.len() > by_builder {
                        grade = grade.max(Grade::Notice);
                    }
                    if let Some(below) = settings.zip(doc.weld_execution_class).and_then(|(s, class)| below_class(s, class)) {
                        entry.notices.push(below.text());
                        grade = grade.max(Grade::Notice);
                    }
                    // (T253: the gaps between the lengths it is laid in, and how long each is)
                    let sized = settings.map(|s| solidcraft_doc::weld::WeldSettings { inches, ..s.clone() });
                    for row in sized.map(|s| crate::weld_beads::rows::length_findings(&s, &state, &notices)).unwrap_or_default() {
                        entry.notices.push(row.text);
                        grade = grade.max(row.grade);
                    }
                    entry.notices.extend(s.weld_standard_unknown(w.id).map(|name| standard_unknown(&name)));
                    entry.notices.extend(s.weld_standard_told(w.id).iter().map(|what| of_standard(what)));
                    // (the builder tells of the smallest of several sizes)
                    let record = doc.welds.iter().find(|record| record.id == w.id);
                    entry.notices.extend(record.and_then(|record| record.settings.runs_in_words(&notices)));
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
                (entry.status, entry.why) = (WeldStatusKind::Suppressed, Some(format!("{name} is suppressed")));
                entry.notes.clear();
            }
            if converted.contains(&w.id) {
                let why = format!("{name} is a body now (weld.to_bodies): delete that body to lay the weld again");
                (entry.status, entry.why) = (WeldStatusKind::Converted, Some(why));
                entry.notes.clear();
                entry.notices.clear();
            }
            // (a weld with no bead now, or whose bead is an ordinary body, is not graded: W69)
            entry.grade = (!matches!(entry.status, WeldStatusKind::Suppressed | WeldStatusKind::Converted)).then(|| grade.into());
            // the builder's words in the design's unit (item 18); the notes' values stay mm
            entry.why = entry.why.map(|why| s.weld_text(&why));
            entry
        })
        .collect();
    Ok(welds)
}
/// What is told of a weld whose bead is shown as another version saved it: `how` this one's differs.
fn as_saved(how: &str) -> String {
    format!(
        "its bead came out differently when this version of SolidCraft rebuilt the design ({how}): it is kept as it was saved, and Use Rebuilt Body (timeline.use_rebuilt) shows the rebuilt one"
    )
}
/// A pick's point, edge and face coordinates, given as weld.create takes them, as `[x, y, z]`.
pub(super) fn exact_coordinates(cmd: &str, item: &mut Value) -> Result<()> {
    for key in ["point", "edge", "face"] {
        if let Some(value) = item.get_mut(key).filter(|v| !v.is_null()) {
            let p = crate::params::vec3(value).ok_or_else(|| bad(cmd, "invalid pick coordinates"))?;
            *value = serde_json::json!([p.x, p.y, p.z]);
        }
    }
    Ok(())
}
/// A fillet's clicks, and those of tacks laid in a row, belong in `line`, as the Weld panel puts them: a face or an edge given in
/// another group alone was no place for the weld (SY26, TA16).
fn clicks_on_the_line(settings: &mut WeldSettings) {
    let (own, others): (&[&str], &[&str]) = match settings.weld_type.as_str() {
        "fillet" => (&["line"], &["groove", "area", "ring", "hole", "point"]),
        "tack" if settings.tack_mode != "points" => (&["line", "groove", "area"], &["point"]),
        _ => return,
    };
    let of = |groups: &[&str]| -> Vec<WeldPick> { groups.iter().filter_map(|group| settings.picks.get(*group)).flatten().cloned().collect() };
    let clicks = of(others);
    if settings.path.is_some() || !of(own).is_empty() || clicks.is_empty() || clicks.iter().any(|p| p.edge.is_none() && p.face.is_none()) {
        return;
    }
    settings.picks.retain(|group, _| !others.contains(&group.as_str()));
    settings.picks.insert("line".to_owned(), clicks);
}

/// The weld settings `p` describes (weld.create's parameters), its expressions evaluated and
/// validated, and the symbol it gives or its settings build.
/// `expr` as a length in millimetres, every bare number in it in the design's unit (an inch
/// design's in inches: `1/16`, `leg + 0.05`), as a feature reads its own (item 18, ruling of 18 Dec).
pub(super) fn length(s: &Session, cmd: &str, expr: &str) -> Result<f64> {
    super::features::typed(expr).map_err(|e| bad(cmd, e.to_string()))?;
    let expr = s.doc.with_design_unit(expr, Kind::Length);
    let value = if solidcraft_doc::expr::is_literal(&expr) {
        s.doc.eval(&expr, Kind::Length)
    } else {
        solidcraft_doc::Document::eval_as_features(&s.doc.evaluation_values(), &expr, Kind::Length)
    };
    value.map_err(|e| bad(cmd, e.to_string()))
}

/// `saved`: the settings of the weld an edit replaces, whose expressions sent back unchanged keep the unit they are read in.
pub(crate) fn settings_from(
    s: &Session,
    cmd: &str,
    p: &Value,
    saved: Option<&WeldSettings>,
) -> Result<(WeldSettings, Option<solidcraft_feature_weld::symbol_drawing::Weld>)> {
    let p = &*ungrouped(p).map_err(|e| bad(cmd, e))?;
    let mut raw = p.as_object().cloned().ok_or_else(|| bad(cmd, "parameters must be an object"))?;
    // (what only a weld of an older design has)
    if raw.remove("spots_apart").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "`spots_apart` is no setting: only a spot weld of an older design keeps its spots across a wide gap"));
    }
    // (the settings' own name for it, taken here for nothing: it was dropped without a word)
    if raw.remove("symbol_by_hand").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "`symbol_by_hand`: values set on the symbol alone are given as `symbol: {\"by_hand\": {...}}`"));
    }
    let mut given = raw.remove("symbol").filter(|v| !v.is_null());
    // `{"by_hand": {...}}`: values set on the symbol alone, the rest as built
    let by_hand = given.as_mut().and_then(Value::as_object_mut).and_then(|symbol| symbol.remove("by_hand"));
    if by_hand.is_some() && given.take().is_some_and(|rest| rest != serde_json::json!({})) {
        return Err(bad(cmd, "`symbol`: give `by_hand` alone, or a whole symbol"));
    }
    let by_hand: Option<SymbolByHand> =
        by_hand.filter(|v| !v.is_null()).map(serde_json::from_value).transpose().map_err(|e| bad(cmd, format!("`symbol.by_hand`: {e}")))?;
    let symbol =
        given.map(serde_json::from_value::<solidcraft_feature_weld::symbol_drawing::Weld>).transpose().map_err(|e| bad(cmd, e.to_string()))?;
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
    // what the caller sends as `expressions` is not read, but one that is no expression is refused.
    for key in ["expressions", "expression_units"] {
        if let Some(sent) = raw.remove(key) {
            serde_json::from_value::<std::collections::BTreeMap<String, String>>(sent)
                .map_err(|e| bad(cmd, format!("`{key}` must name fields and give each a text: {e}")))?;
        }
    }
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
    for (key, expr) in spans_in_mm(s, cmd, &mut raw)? {
        keep(&mut expressions, format!("spans.{key}"), &expr);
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
    for key in ["root_gap", "root_height", "root_face", "root_radius", "pass_height", "seam_pitch"] {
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

    if let Some(own) = raw.get_mut("tolerances") {
        let given = own.clone();
        for (key, value) in own.as_object_mut().ok_or_else(|| bad(cmd, "tolerances must be an object"))? {
            let expr = req_expr(cmd, &given, key)?;
            // (a tilt is an angle, in degrees)
            let read = if key == "tilt" { s.doc.eval(&expr, Kind::Unitless).map_err(|e| bad(cmd, e.to_string()))? } else { length(s, cmd, &expr)? };
            *value = serde_json::json!(read);
        }
    }
    if let Some(path) = raw.get_mut("path").and_then(Value::as_object_mut) {
        contours_by_curves(s, cmd, path)?;
    }
    let angle_from = raw.remove("angle_from");
    let limits = super::weld_limits::read(s, cmd, &mut raw)?;
    let mut settings: WeldSettings = serde_json::from_value(Value::Object(raw)).map_err(|e| bad(cmd, e.to_string()))?;
    if settings.read_expressions_in(&s.doc.rule_units(), saved)
        && let Some(as_saved) = settings.followed(|text, kind, unit| expressed(&s.doc, text, kind, unit)).map_err(|e| bad(cmd, e))?
    {
        settings = as_saved;
    }
    settings.validate().and_then(|()| settings.validate_new()).map_err(|e| bad(cmd, e))?;
    clicks_on_the_line(&mut settings);
    // (checked and named on the model by `parse`)
    settings.limits = limits;
    if let Some(from) = angle_from {
        settings.angle = Some(picked_angle(s, cmd, &settings, &from)?);
        settings.validate().map_err(|e| bad(cmd, e))?;
    }
    // the default look saves nothing
    settings.symbol_look = settings.symbol_look.filter(|look| !look.is_default());
    settings.symbol_by_hand = by_hand.filter(|set| !set.is_empty());
    // The form may contain expressions it cannot evaluate locally. Build the same supported
    // symbol after evaluation, retaining null for unsupported types and groove shapes.
    let mut symbol = symbol.or_else(|| settings.symbol().ok());
    // AWS A2.4 calls a fillet out by its leg: in an AWS design a throat given (or the default one)
    // is saved as the leg that keeps it, and a symbol built from the settings follows (W42). One
    // that cannot be is refused as it is placed ([`create_parsed`]), with its picks complete.
    if s.doc.weld_standard.as_deref() == Some(AWS) {
        let built = symbol.is_none() || is_built(&settings, symbol.as_ref());
        if by_leg(s, &mut settings).is_ok() && built {
            symbol = built_again(&settings, symbol.as_ref()).ok();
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

/// The lengths of `raw`'s `spans`, the weld's or its other side's, evaluated in place, and as they were given. Their keys say
/// millimetres: a bare number there is mm in any design (a unit may be typed), but beside a
/// parameter it is in the design's unit, as in every other expression.
fn spans_in_mm(s: &Session, cmd: &str, raw: &mut serde_json::Map<String, Value>) -> Result<Vec<(&'static str, solidcraft_doc::Expr)>> {
    let mut given = Vec::new();
    let Some(spans) = raw.get_mut("spans").filter(|v| !v.is_null()) else { return Ok(given) };
    for key in ["length_mm", "pitch_mm"] {
        let expr = req_expr(cmd, spans, key)?;
        let value = super::sketch::rebuilt_value(&s.doc, &expr, Kind::Length, false).map_err(|e| bad(cmd, e.to_string()))?;
        spans[key] = serde_json::json!(value);
        given.push((key, expr));
    }
    Ok(given)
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
    remove(s, &ids);
    let all = if ids.len() > 1 { ids.clone() } else { Vec::new() };
    serde_json::to_value(WeldDeleted { deleted: ids[0], all, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// Takes the welds `ids` out of the design. A weld-on part keeps standing without its weld.
pub(super) fn remove(s: &mut Session, ids: &[u64]) {
    s.doc_mut().remove_welds(ids);
    forget_hidden(s, ids);
}
/// The deleted welds' ids leave the hidden lists, as a deleted joint's does.
pub(super) fn forget_hidden(s: &mut Session, ids: &[u64]) {
    s.visibility.hidden_weld_symbols.retain(|h| !ids.contains(h));
    let beads: Vec<String> = ids.iter().map(|id| Session::weld_bead_key(*id)).collect();
    s.visibility.hidden_folders.retain(|k| !beads.contains(k));
    // Nor does the Welds folder stay hidden once it is empty: it has no row to show it again by.
    if s.doc.welds.is_empty() {
        s.set_welds_folder_hidden(false);
    }
}
/// `ids` without repeats, each an existing weld's, and at least one: else a refusal, so a command
/// over several welds changes all of them or none.
pub(super) fn named_welds(s: &Session, cmd: &str, mut ids: Vec<u64>) -> Result<Vec<u64>> {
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
/// W71: add a test's result to welds, change or take away one of a weld, one undo step, or read them.
fn test_results(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.inspection";
    let params: WeldTestsParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let ids = named_welds(s, CMD, params.ids)?;
    let test = params.test.map(solidcraft_doc::weld::WeldTest::from);
    if let Some(test) = &test {
        test.validate().map_err(|why| bad(CMD, why))?;
    }
    let mut made: Vec<(u64, Vec<solidcraft_doc::weld::WeldTest>)> = Vec::new();
    for weld in s.doc.welds.iter().filter(|w| ids.contains(&w.id)) {
        let mut own = weld.tests.clone();
        match (params.at, &test) {
            (Some(_), _) if ids.len() != 1 => return Err(bad(CMD, "`at` is a place in the results of one weld")),
            (Some(at), _) if at >= own.len() => return Err(bad(CMD, format!("the weld has {} test results", own.len()))),
            // (a result put right is still of the weld as it was tested, H65)
            (Some(at), Some(test)) => own[at] = solidcraft_doc::weld::WeldTest { of: own[at].of.clone(), ..test.clone() },
            (Some(at), None) => {
                own.remove(at);
            }
            (None, Some(_)) if own.len() >= solidcraft_doc::weld::MAX_TESTS => return Err(bad(CMD, "the weld has too many test results")),
            (None, Some(test)) => {
                let of = Some(solidcraft_feature_weld::weld_grade::as_tested(&weld.settings));
                own.push(solidcraft_doc::weld::WeldTest { of, ..test.clone() });
            }
            (None, None) => {}
        }
        made.push((weld.id, own));
    }
    // (nothing changed: no undo step)
    if made.iter().any(|(id, own)| s.doc.welds.iter().any(|w| w.id == *id && w.tests != *own)) {
        for w in &mut s.doc_mut().welds {
            if let Some((_, own)) = made.iter().find(|(id, _)| *id == w.id) {
                w.tests.clone_from(own);
            }
        }
    }
    let welds = made.into_iter().map(|(id, own)| TestedWeld { id, tests: own.into_iter().map(WeldTestEntry::from).collect() }).collect();
    serde_json::to_value(WeldTestsReply { welds, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}

/// T283: mark how far the review of welds is, or take the mark away, one undo step.
fn review(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.review";
    let params: WeldReviewParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let ids = named_welds(s, CMD, params.ids)?;
    let mark = params.review.mark();
    // Asking for what they already are changes nothing (no undo step).
    if s.doc.welds.iter().any(|w| ids.contains(&w.id) && w.review != mark) {
        for w in s.doc_mut().welds.iter_mut().filter(|w| ids.contains(&w.id)) {
            w.review = mark;
        }
    }
    serde_json::to_value(WeldReviewed { ids, review: params.review, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// Whether `read`, the closed bead `bead` read back from a file, is open: a face of it was left out.
pub(crate) fn lies_open(bead: &solidcraft_kernel::Body, read: &solidcraft_kernel::Body) -> bool {
    !bead.is_surface() && read.is_surface()
}
/// The base feature that holds bead `bead` as it is, in its colour: its native records, else (a
/// body the native check does not pass) its STEP text.
fn bead_base(bead: &solidcraft_doc::ModelBody) -> Result<solidcraft_doc::FeatureKind> {
    let (step, records): (std::sync::Arc<str>, _) = match try_freeze_native(bead) {
        Some(FrozenPayload::Records(records)) => ("".into(), Some(records)),
        _ => {
            let list = [solidcraft_kernel::ExportBody { name: bead.name.clone(), body: &bead.body, color: bead.body.color() }];
            let header = solidcraft_kernel::StepHeader { organization: "SolidCraft".into(), ..Default::default() };
            let step: std::sync::Arc<str> = solidcraft_kernel::step_export_bodies(&list, &header)?.into();
            // the reader leaves out a face it cannot take, and only notes it: the body would lie open there
            // (this read is the one the feature takes: it is kept by the text)
            if solidcraft_kernel::step_import_shared(&step)?.bodies.iter().any(|read| lies_open(&bead.body, &read.body)) {
                let why =
                    format!("a face of \"{}\" fails the kernel's check and would be missing from the body: the weld is left as it is", bead.name);
                return Err(bad("weld.to_bodies", why));
            }
            (step, None)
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

/// The component the bodies of the weld `name` go in so that they move with `parts`, the parts it
/// ties, whose placements are `placed`: the one all of them are in, else a component of their own
/// in the innermost one that holds them all, which the weld holds to the parts as it holds them to
/// each other. With it, the path of that innermost one. A component placed more than once is passed
/// over (each of its copies would show the bead), a linked one too (its own design says what is in
/// it). None for parts in no component: the root. The last says whether it is one of their own, which
/// goes in the `folder` of its parent's components.
fn bodies_home(
    doc: &mut solidcraft_doc::Document,
    name: &str,
    parts: &std::collections::BTreeSet<String>,
    placed: &std::collections::BTreeMap<String, Vec<u64>>,
    folder: &[&str],
) -> Result<Option<(u64, Vec<u64>, bool)>> {
    let paths: std::collections::BTreeSet<&[u64]> = parts.iter().filter_map(|p| placed.get(p)).map(Vec::as_slice).collect();
    let Some(first) = paths.first().copied().filter(|_| paths.iter().any(|p| !p.is_empty())) else { return Ok(None) };
    let component = |path: &[u64]| path.last().and_then(|id| doc.occurrences.iter().find(|o| o.id == *id)).map_or(0, |o| o.component);
    let shared = first.iter().enumerate().take_while(|(k, o)| paths.iter().all(|p| p.get(*k) == Some(*o))).count();
    let mut at = first.get(..shared).unwrap_or_default();
    while let Some((_, up)) = at.split_last() {
        let c = component(at);
        let once = doc.component_placement_paths(c).is_some_and(|paths| paths.len() == 1);
        if once && !doc.links.contains_key(&c) && doc.link_keeping_component(c).is_none() {
            break;
        }
        at = up;
    }
    let parent = component(at);
    if paths.iter().all(|p| *p == at) {
        return Ok(Some((parent, at.to_vec(), false)));
    }
    let own = doc.add_component(Some(name), parent)?;
    if let Some(occurrence) = doc.occurrence_of(own).map(|o| o.id) {
        super::browser::file_in(doc, parent, "components", folder, &occurrence.to_string())?;
    }
    Ok(Some((own, at.to_vec(), true)))
}
/// The browser group of converted welds of this type.
fn type_folder(weld_type: &str) -> String {
    let mut kind = weld_type.to_owned();
    if let Some(first) = kind.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    kind
}

/// The bodies of converted welds in the root whose welded parts are all in components now, each with the component it
/// goes in to move with them ([`bodies_home`]), its folder made there and left in the root. `s` is the session a command
/// is changing, evaluated.
pub(super) fn bodies_to_follow(s: &mut Session) -> Result<Vec<(String, u64)>> {
    let mut found = Vec::new();
    if s.doc.weld_bodies.is_empty() {
        return Ok(found);
    }
    let state = s.model.state();
    let placed: std::collections::BTreeMap<String, Vec<u64>> =
        s.placed_document().body_frames(&state).into_iter().map(|(world, _, path, _)| (world, path)).collect();
    let welds = s.doc.welds.clone();
    for weld in &welds {
        let copies: Vec<_> = s.doc.weld_bodies.iter().filter(|b| b.weld == weld.id).cloned().collect();
        let beads: Vec<String> = state
            .bodies
            .iter()
            .filter(|b| copies.iter().any(|c| c.feature == b.feature) && placed.get(&b.name).is_some_and(Vec::is_empty))
            .map(|b| b.name.clone())
            .collect();
        let mut parts: std::collections::BTreeSet<String> = copies.into_iter().flat_map(|c| c.touched).collect();
        parts.extend(weld.settings.picks.values().flatten().filter_map(|p| p.body.clone()));
        // (a part still in the root holds the bead there)
        if beads.is_empty() || parts.iter().filter_map(|p| placed.get(p)).any(Vec::is_empty) {
            continue;
        }
        let kind = type_folder(&weld.settings.weld_type);
        let folder = ["Welds", kind.as_str()];
        let Some((home, _, own)) = bodies_home(s.doc_mut(), &weld.name(), &parts, &placed, &folder)? else { continue };
        for bead in beads {
            super::browser::take_out(s.doc_mut(), 0, "bodies", &[solidcraft_doc::BrowserEntry::item(&bead)]);
            if !own {
                super::browser::file_in(s.doc_mut(), home, "bodies", &folder, &bead)?;
            }
            found.push((bead, home));
        }
    }
    Ok(found)
}

/// W78: the beads of welds as ordinary bodies, a base feature each holding a copy; one undo step.
/// They are in a browser group "Welds", in one for their weld type (Q66, Q213), which a STEP file keeps.
/// The welds stay, their own beads not drawn while the bodies are there
/// ([`Session::converted_welds`]). The bodies stay fixed copies, where the beads are drawn, and
/// move with the welded parts ([`bodies_home`]).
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
    // where each part is placed, and how each placement lies; nothing in a design with no component
    let (mut placed, mut frames) = (std::collections::BTreeMap::new(), std::collections::BTreeMap::new());
    if !s.doc.occurrences.is_empty() {
        let doc = s.placed_document();
        placed.extend(doc.body_frames(&s.model.state()).into_iter().map(|(world, _, path, _)| (world, path)));
        frames.extend(doc.placements().into_iter().map(|(_, path, m)| (path, m)));
    }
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
        } else if let Some(why) = s.weld_in_flat(weld, &[], &flat, &world) {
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
        let touched = s.doc.weld_touches.lock().ok().and_then(|ties| ties.get(&id).cloned()).unwrap_or_default();
        let mut parts = touched.clone();
        parts.extend(weld.settings.picks.values().flatten().filter_map(|p| p.body.clone()));
        let kind = type_folder(&weld.settings.weld_type);
        let folder = ["Welds", kind.as_str()];
        let home = bodies_home(scratch.doc_mut(), &weld.name(), &parts, &placed, &folder)?;
        // the bead is where the world shows it: from its component's frame back to the root's
        let back = match home.as_ref().and_then(|(_, at, _)| frames.get(at)).filter(|m| !solidcraft_doc::is_identity(m)) {
            Some(m) => Some(solidcraft_doc::mat_inverse(m).ok_or_else(|| bad(CMD, "a component's frame is singular"))?),
            None => None,
        };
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
            if home.as_ref().is_none_or(|(_, _, own)| !own) {
                super::browser::file_in(scratch.doc_mut(), home.as_ref().map_or(0, |(c, _, _)| *c), "bodies", &folder, &name)?;
            }
            if let Some((component, _, _)) = &home {
                scratch.doc_mut().body_components.insert(name.clone(), *component);
                match back {
                    Some(m) => scratch.doc_mut().body_offsets.insert(name.clone(), m),
                    None => scratch.doc_mut().body_offsets.remove(&name),
                };
            }
            scratch.doc_mut().weld_bodies.push(solidcraft_doc::weld::WeldBody { weld: id, feature, touched: touched.clone() });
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
/// drawing that mixes them misreads. Under ISO or AWS every weld switches or none does: one whose
/// symbol has no callout under the new standard refuses the switch, named. Under JIS, GB/T or GOST
/// the switch succeeds and `notes` names each weld the standard cannot draw, as `weld.create` does.
/// Clearing is allowed only in a design with no welds, so standards never mix. Setting the standard
/// it already has, or reading it, changes nothing (no undo step).
fn standard(s: &mut Session, p: &Value) -> Result<Value> {
    use solidcraft_doc::weld::SYMBOL_STANDARDS;
    const CMD: &str = "weld.standard";
    let params: WeldDesignStandardParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let standard = match (params.standard, params.clear.unwrap_or(false)) {
        (Some(_), true) => return Err(bad(CMD, "give standard or clear, not both")),
        (Some(name), false) if SYMBOL_STANDARDS.contains(&name.as_str()) => Some(name),
        (Some(_), false) => {
            let (last, rest) = SYMBOL_STANDARDS.split_last().unwrap_or((&"", &[]));
            return Err(bad(CMD, format!("standard must be {} or {last}", rest.join(", "))));
        }
        (None, true) => None,
        (None, false) => s.doc.weld_standard.clone(),
    };
    let mut notes = Vec::new();
    if s.doc.weld_standard != standard {
        // Cleared with welds in it, new welds would take the preference while the old ones keep
        // theirs: the standards would mix.
        if standard.is_none() && !s.doc.welds.is_empty() {
            return Err(bad(CMD, "the weld standard is cleared only in a design with no welds: every weld follows it"));
        }
        // Every weld updates or none does, in this one undo step: under AWS a fillet sized by its
        // throat takes the equal leg of that throat (AWS calls a fillet out by its leg), and under
        // ISO or AWS one whose symbol still has no form under the new standard refuses the switch,
        // named. Under JIS, GB/T or GOST the switch succeeds and `notes` names each weld the
        // standard cannot draw.
        if let Some(name) = &standard {
            let mut welds = s.doc.welds.clone();
            // (the legs are worked out on each weld's own joint, with its own face)
            for weld in &mut welds {
                // a symbol built from the settings follows them, as weld.edit's does; one the
                // weld was given stays
                let built = is_built(&weld.settings.as_known(), weld.symbol.as_ref());
                weld.settings.symbol_standard = name.clone();
                if name == AWS {
                    by_leg(s, &mut weld.settings).map_err(|why| {
                        bad(CMD, format!("{} cannot be sized by its leg for {AWS}: {why}. Give it a leg z, then switch", weld.name()))
                    })?;
                    if built {
                        let symbol = built_again(&weld.settings, weld.symbol.as_ref());
                        weld.symbol = Some(symbol.map_err(|why| bad(CMD, format!("{} has no symbol under {AWS}: {why}", weld.name())))?);
                    }
                } else if built && let Ok(symbol) = built_again(&weld.settings, weld.symbol.as_ref()) {
                    weld.symbol = Some(symbol);
                }
            }
            let convention = solidcraft_feature_weld::symbol_drawing::Convention::named(name).map_err(|e| bad(CMD, e.to_string()))?;
            if tells_not_refuses(convention) {
                // refresh out-of-date beads on the assembled model once (e.g. after an earlier
                // standard switch, part edit, or while an exploded view is shown) so
                // `undrawn_under` sees current builder notices before `s.doc` is updated and reuses
                // the assembled world across every weld
                let assembled = (!welds.is_empty()).then(|| s.world_state().ok()).flatten().map(|world| s.refresh_assembled_weld_beads(world));
                notes = undrawn_under(s, &welds, name, assembled.as_deref());
            } else if let Some(why) = no_form_under(&welds, name) {
                return Err(bad(CMD, why));
            }
            s.doc_mut().welds = welds;
        }
        s.doc_mut().weld_standard = standard.clone();
    }
    serde_json::to_value(WeldDesignStandard { standard, notes, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// A fillet sized by its throat `a` sized instead by the equal leg that keeps that throat on the
/// model as it is now ([`solidcraft_doc::weld_build::size_by_leg`]), so its bead stays the same.
/// Why it cannot be, in words; the settings are then left as they were.
fn by_leg(s: &Session, settings: &mut WeldSettings) -> std::result::Result<(), String> {
    let state = s.world_state().map_err(|e| e.to_string())?;
    let parts: Vec<(&str, &solidcraft_kernel::Body)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
    let throat = settings.size.get("a").copied();
    let other_throat = settings.other_side.as_ref().and_then(|o| o.size.get("a").copied());
    let mut sized = settings.clone();
    solidcraft_doc::weld_build::size_by_leg(&mut sized, &parts).map_err(|why| s.weld_text(&why))?;
    leg_expression([&mut sized.expressions, &mut sized.expression_units], &sized.size, "", throat);
    if let Some(other) = &sized.other_side {
        leg_expression([&mut sized.expressions, &mut sized.expression_units], &other.size, "other_side.", other_throat);
    }
    // the leg can be past the largest size its throat was within, which no design file may hold
    sized.validate()?;
    *settings = sized;
    Ok(())
}
/// The expression of a throat that became a leg is the leg's now (#24180 W35 and W42): the throat's
/// times what the leg is to it, so the weld goes on following its parameters. (Only a concave face
/// of a set depth changes that ratio with the size.) One too long to keep is left out: the weld then
/// stays at its leg. `size` and `prefix` are the side's; the unit the throat's is read in goes along.
fn leg_expression(
    [expressions, units]: [&mut std::collections::BTreeMap<String, String>; 2],
    size: &std::collections::BTreeMap<String, f64>,
    prefix: &str,
    throat: Option<f64>,
) {
    if size.contains_key("a") {
        return;
    }
    let unit = units.remove(&format!("{prefix}size.a"));
    let Some(text) = expressions.remove(&format!("{prefix}size.a")) else { return };
    let (Some(leg), Some(throat)) = (size.get("z"), throat) else { return };
    let text = format!("({text}) * {}", leg / throat);
    if throat > 0.0 && text.len() <= solidcraft_doc::weld::MAX_EXPRESSION_LEN {
        expressions.insert(format!("{prefix}size.z"), text);
        units.extend(unit.map(|unit| (format!("{prefix}size.z"), unit)));
    }
}
/// Whether `convention` accepts welds whose symbol it cannot draw, naming them in `notes`
/// instead of refusing the command (JIS, GB/T and GOST). ISO and AWS refuse them.
fn tells_not_refuses(convention: solidcraft_feature_weld::symbol_drawing::Convention) -> bool {
    use solidcraft_feature_weld::symbol_drawing::Convention;
    matches!(convention, Convention::JisZ3021_2016 | Convention::GbT324_2008 { .. } | Convention::Gost2_312_72 { .. })
}
/// The welds of `welds` whose symbol the standard `name` cannot draw (JIS, GB/T and GOST), each
/// named with the drawing's reason. Checked against the symbol as the view builds it (including
/// stake seams, shut holes and cut intermittent rows), before `s.doc` is updated so cached bead
/// notices still match. Suppressed welds and welds with deleted symbols are skipped, matching
/// `weld.create` and `weld.status`. Empty when every shown weld can be drawn under `name`.
fn undrawn_under(s: &Session, welds: &[solidcraft_doc::weld::WeldRecord], name: &str, state: Option<&solidcraft_doc::ModelState>) -> Vec<String> {
    welds
        .iter()
        .filter_map(|w| {
            let (settings, built, notices, unit) = s.weld_symbol_as_drawn(w, true, state)?;
            let symbol = settings.symbol_set_by_hand(built);
            let why = no_drawn_callout(&settings, &symbol, notices.as_deref().unwrap_or_default(), unit)?;
            Some(format!("{} has no symbol under {name}: {why}.", w.name()))
        })
        .collect()
}
/// Why `settings`'s standard cannot draw `symbol`, after applying the standard's display
/// conversion (`shown`) and text designation (`written`); `None` when it can be drawn.
fn no_drawn_callout(settings: &WeldSettings, symbol: &Symbol, notices: &[WeldNotice], unit: f64) -> Option<&'static str> {
    use solidcraft_feature_weld::symbol_drawing::Style;
    let check = || -> solidcraft_feature_weld::symbol_drawing::Result<()> {
        let convention = settings.convention()?;
        let shown = symbol.shown(convention, unit);
        let written = settings.written(shown, notices, unit)?;
        written.draw(convention, Style::default(), |v| Ok((format!("{v}"), v)), |text, h| text.chars().count() as f64 * h * 0.6)?;
        Ok(())
    };
    check().err().map(|why| why.0)
}
/// The first weld of `welds` whose symbol has no callout under the standard `name`, in words:
/// its number and the drawing's reason. `None` when every weld can be drawn under it.
fn no_form_under(welds: &[solidcraft_doc::weld::WeldRecord], name: &str) -> Option<String> {
    welds.iter().find_map(|w| {
        let symbol = w.symbol.clone().or_else(|| w.settings.symbol().ok())?;
        no_callout(&symbol, &w.settings).map(|why| {
            let label = w.name();
            format!("{label} has no symbol under {name} ({why}): give it a size that standard draws, then switch")
        })
    })
}
/// Why `settings`'s standard has no callout for `symbol`, in the drawing's words; `None` when it
/// can be drawn. Used for ISO and AWS (raw record check, preserving AWS's refusal of deep
/// penetration throats before `shown` would turn them into nominal legs).
fn no_callout(symbol: &Symbol, settings: &WeldSettings) -> Option<String> {
    use solidcraft_feature_weld::symbol_drawing::Style;
    let convention = match settings.convention() {
        Ok(convention) => convention,
        Err(why) => return Some(why.to_string()),
    };
    symbol
        .draw(convention, Style::default(), |v| Ok((format!("{v}"), v)), |text, h| text.chars().count() as f64 * h * 0.6)
        .err()
        .map(|why| why.to_string())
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
const EDITABLE: &[&str] = &["process", "position", "quality", "wps", "filler", "tail_text", "ndt", "treatment", "density"];
/// The fields of a weld's shape [`edit`] sets besides, `size` and `spans` part by part: each weld keeps its others.
const SHAPE: &[&str] = &["size", "face", "spans"];

/// The lengths in the [`SHAPE`] fields of `set`, and its density, evaluated as weld.create takes them.
fn shape_evaluated(s: &Session, cmd: &str, set: &mut serde_json::Map<String, Value>) -> Result<()> {
    if let Some(size) = set.get_mut("size") {
        let letters: Vec<String> = size.as_object().map(|values| values.keys().cloned().collect()).unwrap_or_default();
        if letters.is_empty() {
            return Err(bad(cmd, "size must be an object with a size to set"));
        }
        for letter in letters {
            let expr = req_expr(cmd, size, &letter)?;
            let value = if letter == "n" { s.doc.eval(&expr, Kind::Unitless).map_err(|e| bad(cmd, e.to_string()))? } else { length(s, cmd, &expr)? };
            size[letter.as_str()] = serde_json::json!(value);
        }
    }
    if let Some(density) = set.get_mut("density").filter(|v| !v.is_null()) {
        let expr = req_expr(cmd, &serde_json::json!({ "density": density }), "density")?;
        *density = serde_json::json!(s.doc.eval(&expr, Kind::Unitless).map_err(|e| bad(cmd, e.to_string()))?);
    }
    let Some(spans) = set.get_mut("spans").filter(|v| !v.is_null()) else { return Ok(()) };
    if !spans.is_object() {
        return Err(bad(cmd, "spans must be an object or null"));
    }
    for key in ["length_mm", "pitch_mm"] {
        if spans.get(key).is_some() {
            let expr = req_expr(cmd, spans, key)?;
            let value = super::sketch::rebuilt_value(&s.doc, &expr, Kind::Length, false).map_err(|e| bad(cmd, e.to_string()))?;
            spans[key] = serde_json::json!(value);
        }
    }
    Ok(())
}

/// Sets the [`SHAPE`] field `key` of a weld's settings `fields` to `value`, or says why this weld has it not.
fn reshape(fields: &mut serde_json::Map<String, Value>, key: &str, value: &Value) -> std::result::Result<(), String> {
    match (key, value.as_object()) {
        ("size", Some(asked)) => {
            let fillet = fields.get("weld_type").and_then(Value::as_str) == Some("fillet");
            let mut by_leg = None;
            let size = fields.get_mut("size").and_then(Value::as_object_mut).ok_or("it has no sizes")?;
            for (letter, mm) in asked {
                if fillet && matches!(letter.as_str(), "a" | "z") {
                    // (sized by that one from now on, whatever it was sized by)
                    if by_leg.replace(letter == "z").is_some() {
                        return Err("give `a` or `z`, not both".into());
                    }
                    size.retain(|own, _| !matches!(own.as_str(), "a" | "z" | "z1" | "z2"));
                } else if !size.contains_key(letter) {
                    return Err(format!("it has no size `{letter}`"));
                }
                size.insert(letter.clone(), mm.clone());
            }
            if let Some(by_leg) = by_leg {
                fields.insert("size_by_leg".into(), by_leg.into());
            }
        }
        ("spans", Some(asked)) => {
            if let Some(own) = fields.get_mut("spans").and_then(Value::as_object_mut) {
                own.extend(asked.clone());
            } else {
                fields.insert(key.to_owned(), value.clone());
            }
        }
        ("spans", None) => drop(fields.remove(key)),
        _ if value.is_null() => return Err(format!("`{key}` cannot be removed")),
        _ => drop(fields.insert(key.to_owned(), value.clone())),
    }
    Ok(())
}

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
/// What the expression `text` of a weld comes to in `doc` now, its bare numbers in `unit` (mm where empty).
fn expressed(doc: &solidcraft_doc::Document, text: &str, kind: solidcraft_doc::weld::ExpressedKind, unit: &str) -> std::result::Result<f64, String> {
    let value = match kind {
        solidcraft_doc::weld::ExpressedKind::Length => doc.eval_typed_in(unit, text, Kind::Length),
        solidcraft_doc::weld::ExpressedKind::Number => doc.eval(text, Kind::Unitless),
    };
    value.map_err(|e| e.to_string())
}
/// The settings of the weld `record` with its parameters' values in `doc` now, and its symbol with
/// them; none where they change nothing. Why the weld cannot take them otherwise.
fn followed_weld(
    doc: &solidcraft_doc::Document,
    record: &solidcraft_doc::weld::WeldRecord,
) -> std::result::Result<Option<(WeldSettings, Option<Symbol>)>, String> {
    let settings = record.settings.followed(|text, kind, unit| expressed(doc, text, kind, unit))?;
    let Some(settings) = settings else { return Ok(None) };
    let built = is_built(&record.settings, record.symbol.as_ref());
    let symbol = match built_again(&settings, record.symbol.as_ref()) {
        Ok(symbol) if built => Some(symbol),
        // Sizes no symbol can be made from are not taken either: the weld would lose its symbol
        // for good.
        Err(why) if built => return Err(format!("no symbol shows them: {why}")),
        _ => record.symbol.clone(),
    };
    Ok(Some((settings, symbol)))
}
/// Edit the manufacturing data and the shape of several welds at once (#24180 W65): every weld or none, in one
/// undo step. Each weld's settings are checked as weld.create checks them. A symbol that was built
/// from the weld's settings is built again from the new ones; one the weld was given stays.
fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.edit";
    let params: WeldEditParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    if params.ids.is_empty() || params.ids.len() > MAX_WELDS {
        return Err(bad(CMD, "ids must name 1 to 1000 welds"));
    }
    let mut set = params.set.unwrap_or_default();
    shape_evaluated(s, CMD, &mut set)?;
    let data = set.keys().filter(|k| !SHAPE.contains(&k.as_str()));
    let unknown = data.chain(params.clear.iter()).find(|k| !EDITABLE.contains(&k.as_str()));
    if let Some(key) = unknown {
        let editable = format!("{}; to set, not to clear: {}", EDITABLE.join(", "), SHAPE.join(", "));
        return Err(bad(CMD, format!("`{key}` cannot be edited here; editable: {editable}")));
    }
    if let Some(key) = params.clear.iter().find(|k| set.contains_key(k.as_str())) {
        return Err(bad(CMD, format!("`{key}` is both set and cleared")));
    }
    // each field once: keeps clear within its schema's 8 (part 35)
    if let Some((n, key)) = params.clear.iter().enumerate().find(|(n, k)| params.clear[..*n].contains(*k)) {
        return Err(bad(CMD, format!("`{key}` is cleared twice (entry {})", n + 1)));
    }
    if set.is_empty() && params.clear.is_empty() && !params.fit {
        return Err(bad(CMD, "give set, clear or fit"));
    }
    // (the sizes that fit are read from what the beads' builder told: beads out of date are built first)
    if params.fit {
        let world = s.world_state().map_err(|e| bad(CMD, e.to_string()))?;
        let _ = s.with_weld_beads(world);
    }
    let mut edited: Vec<(usize, WeldSettings, Option<solidcraft_feature_weld::symbol_drawing::Weld>)> = Vec::new();
    for (n, id) in params.ids.iter().enumerate() {
        if params.ids[..n].contains(id) {
            return Err(bad(CMD, format!("weld {id} is given twice")));
        }
        let index = s.doc.welds.iter().position(|w| w.id == *id).ok_or_else(|| bad(CMD, format!("weld {id} does not exist")))?;
        let record = &s.doc.welds[index];
        let at_fits = params.fit.then(|| s.weld_at_fits(record.id)).flatten();
        let mut raw = serde_json::to_value(at_fits.as_ref().unwrap_or(&record.settings)).map_err(|e| bad(CMD, e.to_string()))?;
        let fields = raw.as_object_mut().ok_or_else(|| bad(CMD, "weld settings are not an object"))?;
        for key in &params.clear {
            fields.remove(key);
        }
        for (key, value) in &set {
            if SHAPE.contains(&key.as_str()) {
                reshape(fields, key, value).map_err(|why| bad(CMD, format!("{}: {why}", record.name())))?;
            } else if value.is_null() {
                fields.remove(key);
            } else {
                fields.insert(key.clone(), value.clone());
            }
        }
        let name = record.name();
        let mut settings: WeldSettings = serde_json::from_value(raw).map_err(|e| bad(CMD, format!("{name}: {e}")))?;
        settings.drop_expressions_changed_since(&record.settings);
        settings.as_known().validate().map_err(|e| bad(CMD, format!("{name}: {e}")))?;
        // (a weld saved before a check was added keeps its other settings open to change)
        if record.settings.validate_new().is_ok() {
            settings.validate_new().map_err(|e| bad(CMD, format!("{name}: {e}")))?;
        }
        let built = is_built(&record.settings.as_known(), record.symbol.as_ref());
        let symbol = match &record.symbol {
            Some(old) if built => built_with_depths(CMD, &settings.as_known(), old)?,
            given => given.clone(),
        };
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
/// A weld's name as the user types it (Q35, Q210): its number, or a label shown in place of it.
/// Asking for the name it has changes nothing (no undo step).
fn rename(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.rename";
    let params: crate::schema::weld::WeldRenameParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let mut welds = s.doc.welds.clone();
    solidcraft_doc::weld::rename(&mut welds, params.id, &params.name).map_err(|e| bad(CMD, e))?;
    let weld = welds.iter().find(|w| w.id == params.id).ok_or_else(|| bad(CMD, "weld does not exist"))?;
    let (number, label) = (format!("W{}", weld.number), weld.label.clone());
    if s.doc.welds != welds {
        s.doc_mut().welds = welds;
    }
    serde_json::to_value(crate::schema::weld::WeldRenamed { id: params.id, number, label, param_warnings: Vec::new() })
        .map_err(|e| bad(CMD, e.to_string()))
}
/// Every weld numbered W1 to Wn in the order they were made (Q210), one undo step; labels stay.
fn renumber(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.renumber";
    let _: crate::schema::weld::WeldRenumberParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let mut welds = s.doc.welds.clone();
    solidcraft_doc::weld::renumber(&mut welds);
    let pairs = s.doc.welds.iter().zip(&welds).filter(|(was, now)| was.number != now.number);
    let renumbered: Vec<_> = pairs
        .map(|(was, now)| crate::schema::weld::WeldRenumbered { id: now.id, was: format!("W{}", was.number), number: format!("W{}", now.number) })
        .collect();
    if !renumbered.is_empty() {
        s.doc_mut().welds = welds;
    }
    serde_json::to_value(crate::schema::weld::WeldsRenumbered { renumbered, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// The symbol `record` has once it takes `settings`: one that was built from its settings is built
/// again from the new ones, one the weld was given stays.
pub(super) fn symbol_after(record: &WeldRecord, settings: &WeldSettings) -> Option<Symbol> {
    // (one in a symbol standard not known here has its symbol as ISO writes it)
    let built = is_built(&record.settings.as_known(), record.symbol.as_ref());
    if built { built_again(&settings.as_known(), record.symbol.as_ref()).ok() } else { record.symbol.clone() }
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
    let mut places: Vec<Option<Placement>> = s.doc.welds.iter().map(|w| w.symbol_place).collect();
    places[index] = Some(place);
    if let Some(with) = &params.with {
        one_symbol(&s.doc.welds, &mut places, index, with).map_err(|e| bad(CMD, e))?;
    }
    for place in &mut places {
        *place = place.filter(|p| !p.is_default());
    }
    let with = s.doc.welds.iter().zip(&places).filter(|(_, p)| p.is_some_and(|p| p.with == Some(params.id))).map(|(w, _)| w.id).collect();
    // Asking for the places they already have changes nothing (no undo step).
    if s.doc.welds.iter().zip(&places).any(|(w, place)| w.symbol_place != *place) {
        for (w, place) in s.doc_mut().welds.iter_mut().zip(places) {
            w.symbol_place = place;
        }
    }
    serde_json::to_value(WeldSymbolPlaced { id: params.id, offset: place.offset, along: place.along, with, param_warnings: Vec::new() })
        .map_err(|e| bad(CMD, e.to_string()))
}
/// Has the arrows of the welds `with` start from the symbol of the weld at `index` (W51), in the welds' `places`: the
/// ones that start from theirs come along. None named: that weld's symbol keeps no arrow but its own weld's.
fn one_symbol(welds: &[WeldRecord], places: &mut [Option<Placement>], index: usize, with: &[u64]) -> std::result::Result<(), String> {
    let host = &welds[index];
    let mut set = |at: usize, with: Option<u64>| places[at] = Some(Placement { with, ..places[at].unwrap_or_default() });
    // (one that was itself an arrow of another's symbol has its own from now on)
    set(index, None);
    if with.is_empty() {
        for (at, w) in welds.iter().enumerate() {
            if w.symbol_place.is_some_and(|p| p.with == Some(host.id)) {
                set(at, None);
            }
        }
    }
    for id in with {
        let at = welds.iter().position(|w| w.id == *id).ok_or_else(|| format!("weld {id} does not exist"))?;
        if !welds[at].same_symbol(host) {
            return Err(format!("the symbols of {} and {} are not the same: one symbol is for identical welds", host.name(), welds[at].name()));
        }
        set(at, Some(host.id));
        for (its, w) in welds.iter().enumerate() {
            if its != index && w.symbol_place.is_some_and(|p| p.with == Some(*id)) {
                set(its, Some(host.id));
            }
        }
    }
    Ok(())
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

#[cfg(test)]
#[path = "weld_tests.rs"]
mod tests;
