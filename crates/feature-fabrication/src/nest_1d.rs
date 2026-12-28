//! Pure-Rust 1D profile / linear cutting-stock nesting engine.
//!
//! Groups cut pieces by profile type, places them onto one or more stock bar lengths (supporting
//! reusable remnants, trim margins, saw kerf, optional miter-angle sharing, set/kit multipliers,
//! and per-stock quantity caps), runs BFD + FFD + empty-bar local improvement, and groups identical
//! bar layouts into shop-ready cutting patterns (`P1 (×4): [2450 | 2450 | 1050]`).

use std::collections::BTreeMap;

use crate::{Refused, Result};

const OP: &str = "nest_1d";
const EPS: f64 = 1e-6;

/// One raw stock bar or reusable remnant length available for cutting (millimetres).
#[derive(Clone, Debug, PartialEq)]
pub struct BarStockSpec {
    pub id: String,
    pub length_mm: f64,
    /// Leading end trim / clamp margin removed before the first piece (mm).
    pub trim_left_mm: f64,
    /// Trailing end trim / clamp margin removed after the last piece (mm).
    pub trim_right_mm: f64,
    /// Available bar count. `0` means unlimited stock.
    pub quantity: usize,
    /// Optional price per stock bar (used for cost estimates when > 0).
    pub cost_per_bar: f64,
    /// True when this row represents leftover workshop stock to consume first.
    pub is_remnant: bool,
}

impl BarStockSpec {
    /// Usable cutting length after removing left and right end trims (mm).
    pub fn usable_length_mm(&self) -> f64 {
        (self.length_mm - self.trim_left_mm - self.trim_right_mm).max(0.0)
    }

    /// Validates stock dimensions and margins.
    pub fn validate(&self) -> Result<()> {
        if !self.length_mm.is_finite() || self.length_mm <= 0.0 {
            return Err(Refused::invalid(OP, "stock bar length must be a positive finite number"));
        }
        if !self.trim_left_mm.is_finite() || self.trim_left_mm < 0.0 || !self.trim_right_mm.is_finite() || self.trim_right_mm < 0.0 {
            return Err(Refused::invalid(OP, "stock bar trim margins must be non-negative finite numbers"));
        }
        if self.usable_length_mm() <= EPS {
            return Err(Refused::invalid(OP, "stock bar trim margins leave no usable length"));
        }
        if !self.cost_per_bar.is_finite() || self.cost_per_bar < 0.0 {
            return Err(Refused::invalid(OP, "stock bar cost must be a non-negative finite number"));
        }
        Ok(())
    }
}

/// One profile cut piece demand row (millimetres).
#[derive(Clone, Debug, PartialEq)]
pub struct CutPiece {
    pub id: String,
    /// Profile section label (e.g. `"40x40x2"`, `"IPE 100"`). Pieces are grouped by profile.
    pub profile: String,
    pub length_mm: f64,
    pub quantity: usize,
    /// Left cut angle in degrees (`90.0` = square cut, `45.0` = miter cut).
    pub angle_left_deg: f64,
    /// Right cut angle in degrees (`90.0` = square cut, `45.0` = miter cut).
    pub angle_right_deg: f64,
    /// Whether the piece may be flipped end-for-end to nest complementary miter angles.
    pub reversible: bool,
    /// Linear mass in kg/m for weight reporting (`0.0` if unknown).
    pub weight_kg_per_m: f64,
}

/// Options controlling the 1D cutting-stock solver.
#[derive(Clone, Debug, PartialEq)]
pub struct Nest1DOptions {
    /// Saw blade thickness removed between adjacent pieces (mm).
    pub kerf_mm: f64,
    /// Leftover length at or above this threshold is classified as reusable remnant instead of scrap.
    pub remnant_min_mm: f64,
    /// When true, complementary adjacent miter angles (e.g. `45°` meeting `45°`) save up to
    /// `profile_width_mm` of length where the saw cuts are shared.
    pub miter_nesting: bool,
    /// Nominal profile face width (mm) used only when `miter_nesting` is enabled.
    pub profile_width_mm: f64,
    /// Multiplier applied to every piece quantity (`>= 1`).
    pub set_multiplier: usize,
    /// Prefer consuming remnant stock rows before opening full standard bars.
    pub prefer_remnants: bool,
    /// When true, a piece whose length matches a raw stock bar's full length (`±0.5 mm`, square
    /// ends) bypasses end trims and uses the bar directly with **0 saw cuts**.
    pub allow_full_bar_use: bool,
}

impl Default for Nest1DOptions {
    fn default() -> Self {
        Self {
            kerf_mm: 3.0,
            remnant_min_mm: 500.0,
            miter_nesting: false,
            profile_width_mm: 40.0,
            set_multiplier: 1,
            prefer_remnants: true,
            allow_full_bar_use: true,
        }
    }
}

impl Nest1DOptions {
    pub fn validate(&self) -> Result<()> {
        if !self.kerf_mm.is_finite() || self.kerf_mm < 0.0 {
            return Err(Refused::invalid(OP, "saw kerf must be a non-negative finite number"));
        }
        if !self.remnant_min_mm.is_finite() || self.remnant_min_mm < 0.0 {
            return Err(Refused::invalid(OP, "remnant threshold must be a non-negative finite number"));
        }
        if !self.profile_width_mm.is_finite() || self.profile_width_mm < 0.0 {
            return Err(Refused::invalid(OP, "profile width must be a non-negative finite number"));
        }
        if self.set_multiplier == 0 {
            return Err(Refused::invalid(OP, "set multiplier must be at least 1"));
        }
        Ok(())
    }
}

/// A single placed cut on a stock bar.
#[derive(Clone, Debug, PartialEq)]
pub struct BarCut {
    pub piece_id: String,
    /// Start position along the raw bar from the left end (mm, includes `trim_left_mm`).
    pub start_mm: f64,
    pub length_mm: f64,
    pub angle_left_deg: f64,
    pub angle_right_deg: f64,
    pub copy_index: usize,
    /// Length saved via shared complementary miter cut with the previous piece (mm).
    pub miter_saving_mm: f64,
}

/// A single stock bar with its assigned cuts and leftover calculation.
#[derive(Clone, Debug, PartialEq)]
pub struct NestedBar {
    pub stock_id: String,
    pub stock_length_mm: f64,
    pub usable_length_mm: f64,
    pub trim_left_mm: f64,
    pub trim_right_mm: f64,
    pub cost_per_bar: f64,
    pub is_remnant: bool,
    pub cuts: Vec<BarCut>,
    /// Sum of placed piece nominal lengths (mm).
    pub used_mm: f64,
    /// Total saw kerf consumed between cuts (mm).
    pub kerf_mm_total: f64,
    /// Total length saved via complementary miter cuts (mm).
    pub miter_saving_mm_total: f64,
    /// Remaining unused length inside the usable span (mm).
    pub waste_mm: f64,
    /// True if `waste_mm >= options.remnant_min_mm`.
    pub is_reusable_remnant: bool,
    /// `used_mm / stock_length_mm * 100.0`.
    pub utilization_pct: f64,
    /// True when the bar matches a single piece's full raw length and is used directly with 0 cuts.
    pub used_as_full_bar: bool,
    /// Estimated number of saw cuts on this bar (trim cuts + separating cuts).
    pub saw_cuts: usize,
}

/// Identical bar layouts grouped into one shop-friendly cutting pattern.
#[derive(Clone, Debug, PartialEq)]
pub struct CutPattern {
    pub pattern_id: usize,
    pub stock_id: String,
    pub stock_length_mm: f64,
    pub is_remnant: bool,
    pub count: usize,
    /// Human-readable cut summary, e.g. `2450 | 2450 | 1050`.
    pub summary: String,
    pub sample_bar: NestedBar,
}

/// A single piece copy that could not fit onto any available stock bar.
#[derive(Clone, Debug, PartialEq)]
pub struct UnplacedPiece {
    pub id: String,
    pub profile: String,
    pub length_mm: f64,
    pub reason: String,
}

/// Nesting result for one profile section group.
#[derive(Clone, Debug, PartialEq)]
pub struct ProfileGroupResult {
    pub profile: String,
    pub bars: Vec<NestedBar>,
    pub patterns: Vec<CutPattern>,
    pub unplaced: Vec<UnplacedPiece>,
    pub total_stock_mm: f64,
    pub total_used_mm: f64,
    pub total_waste_mm: f64,
    pub total_remnant_mm: f64,
    pub total_scrap_mm: f64,
    pub total_saw_cuts: usize,
    pub utilization_pct: f64,
    pub scrap_pct: f64,
    pub total_weight_kg: f64,
    pub material_cost: f64,
}

/// Aggregate result across all profile groups.
#[derive(Clone, Debug, PartialEq)]
pub struct Nest1DResult {
    pub groups: Vec<ProfileGroupResult>,
    pub total_bars: usize,
    pub total_stock_mm: f64,
    pub total_used_mm: f64,
    pub total_remnant_mm: f64,
    pub total_scrap_mm: f64,
    pub total_saw_cuts: usize,
    pub total_utilization_pct: f64,
    pub total_weight_kg: f64,
    pub total_material_cost: f64,
    pub unplaced_count: usize,
}

#[derive(Clone, Debug)]
struct ExpandedPiece {
    id: String,
    profile: String,
    length_mm: f64,
    angle_left_deg: f64,
    angle_right_deg: f64,
    reversible: bool,
    copy_index: usize,
}

#[derive(Clone, Debug)]
struct OpenBar {
    stock_idx: usize,
    cuts: Vec<ExpandedPiece>,
    /// Exact occupied span inside `usable_length_mm` (includes kerf and miter savings).
    consumed_mm: f64,
    /// True when this bar is used directly as-is for a single full-length piece (no trims, 0 cuts).
    full_bar_direct: bool,
}

/// Checks whether two adjacent angles complement each other for a shared miter cut.
fn miter_saving(prev: &ExpandedPiece, next: &ExpandedPiece, opts: &Nest1DOptions) -> f64 {
    if !opts.miter_nesting || opts.profile_width_mm <= EPS {
        return 0.0;
    }
    let a = prev.angle_right_deg.clamp(1.0, 179.0);
    let b = next.angle_left_deg.clamp(1.0, 179.0);
    let square_a = (a - 90.0).abs() <= 0.5;
    let square_b = (b - 90.0).abs() <= 0.5;
    if square_a || square_b {
        return 0.0;
    }
    // Complementary acute miter angles (e.g. 45° + 45° = 90° or equal angled cuts on opposite faces).
    let same_miter = (a - b).abs() <= 1.0 && a < 89.0;
    let comp_miter = ((a + b) - 90.0).abs() <= 1.0 || ((a + b) - 180.0).abs() <= 1.0;
    if same_miter || comp_miter {
        // Approximate overlap saved without invoking trig ops: full face width for 45° cuts,
        // scaled linearly toward 0 at 90°.
        let avg_dev = (((90.0 - a).abs() + (90.0 - b).abs()) * 0.5).clamp(0.0, 60.0);
        let factor = (avg_dev / 45.0).clamp(0.0, 1.0);
        (opts.profile_width_mm * factor * 0.5).min(prev.length_mm.min(next.length_mm) * 0.25)
    } else {
        0.0
    }
}

fn additional_span(bar: &OpenBar, piece: &ExpandedPiece, opts: &Nest1DOptions) -> (f64, bool, f64) {
    if bar.cuts.is_empty() {
        return (piece.length_mm, false, 0.0);
    }
    let Some(prev) = bar.cuts.last() else {
        return (piece.length_mm, false, 0.0);
    };
    let save_normal = miter_saving(prev, piece, opts);
    let mut best = (piece.length_mm + opts.kerf_mm - save_normal, false, save_normal);
    if piece.reversible && (piece.angle_left_deg - piece.angle_right_deg).abs() > 0.5 {
        let mut flipped = piece.clone();
        std::mem::swap(&mut flipped.angle_left_deg, &mut flipped.angle_right_deg);
        let save_flip = miter_saving(prev, &flipped, opts);
        let span_flip = piece.length_mm + opts.kerf_mm - save_flip;
        if span_flip + EPS < best.0 {
            best = (span_flip, true, save_flip);
        }
    }
    best
}

fn recompute_bar_consumed(bar: &mut OpenBar, opts: &Nest1DOptions) {
    let mut total = 0.0;
    for (i, p) in bar.cuts.iter().enumerate() {
        if i == 0 {
            total += p.length_mm;
        } else if let Some(prev) = bar.cuts.get(i - 1) {
            let save = miter_saving(prev, p, opts);
            total += opts.kerf_mm + p.length_mm - save;
        }
    }
    bar.consumed_mm = total.max(0.0);
}

fn is_full_bar_match(piece: &ExpandedPiece, st: &BarStockSpec, opts: &Nest1DOptions) -> bool {
    if !opts.allow_full_bar_use {
        return false;
    }
    let square_ends = (piece.angle_left_deg - 90.0).abs() <= 0.5 && (piece.angle_right_deg - 90.0).abs() <= 0.5;
    square_ends && (piece.length_mm - st.length_mm).abs() <= 0.5
}

fn pick_stock_for(piece: &ExpandedPiece, stocks: &[BarStockSpec], used_counts: &[usize], opts: &Nest1DOptions) -> Option<(usize, bool)> {
    let mut best_idx: Option<(usize, bool)> = None;
    let mut best_key: (u8, i64, i64) = (3, i64::MAX, i64::MAX);

    for (idx, st) in stocks.iter().enumerate() {
        if st.quantity > 0 && used_counts.get(idx).copied().unwrap_or(0) >= st.quantity {
            continue;
        }
        let full_match = is_full_bar_match(piece, st, opts);
        let usable = st.usable_length_mm();
        if !full_match && piece.length_mm > usable + EPS {
            continue;
        }
        let rem = if full_match { 0.0 } else { (usable - piece.length_mm).max(0.0) };
        let rem_priority = if full_match {
            0
        } else if opts.prefer_remnants && st.is_remnant {
            1
        } else {
            2
        };
        // Prefer exact full-bar direct use first, then remnants, then smallest leftover.
        let key = (rem_priority, (rem * 100.0) as i64, (st.length_mm * 100.0) as i64);
        if key < best_key {
            best_key = key;
            best_idx = Some((idx, full_match));
        }
    }
    best_idx
}

fn pack_strategy(pieces: &[ExpandedPiece], stocks: &[BarStockSpec], opts: &Nest1DOptions, best_fit: bool) -> (Vec<OpenBar>, Vec<UnplacedPiece>) {
    let mut bars: Vec<OpenBar> = Vec::new();
    let mut used_counts = vec![0usize; stocks.len()];
    let mut unplaced: Vec<UnplacedPiece> = Vec::new();

    for piece in pieces {
        // 1. Try existing open bars (skip full-bar direct bars which already use 100% with 0 cuts).
        let mut chosen: Option<(usize, f64, bool, f64)> = None;
        for (bi, bar) in bars.iter().enumerate() {
            if bar.full_bar_direct {
                continue;
            }
            let Some(st) = stocks.get(bar.stock_idx) else { continue };
            let (delta, flip, _save) = additional_span(bar, piece, opts);
            let new_consumed = bar.consumed_mm + delta;
            if new_consumed <= st.usable_length_mm() + EPS {
                let rem = (st.usable_length_mm() - new_consumed).max(0.0);
                if !best_fit {
                    chosen = Some((bi, delta, flip, rem));
                    break;
                }
                if chosen.is_none_or(|(_, _, _, best_rem)| rem + EPS < best_rem) {
                    chosen = Some((bi, delta, flip, rem));
                }
            }
        }

        if let Some((bi, delta, flip, _)) = chosen {
            if let Some(bar) = bars.get_mut(bi) {
                let mut placed = piece.clone();
                if flip {
                    std::mem::swap(&mut placed.angle_left_deg, &mut placed.angle_right_deg);
                }
                bar.cuts.push(placed);
                bar.consumed_mm += delta;
            }
            continue;
        }

        // 2. Open a new stock bar if any eligible stock remains.
        if let Some((si, full_bar_direct)) = pick_stock_for(piece, stocks, &used_counts, opts) {
            if let Some(cnt) = used_counts.get_mut(si) {
                *cnt += 1;
            }
            bars.push(OpenBar { stock_idx: si, cuts: vec![piece.clone()], consumed_mm: piece.length_mm, full_bar_direct });
        } else {
            let max_usable = stocks.iter().map(BarStockSpec::usable_length_mm).fold(0.0_f64, f64::max);
            let reason = if piece.length_mm > max_usable + EPS {
                format!("Piece ({:.1} mm) exceeds max usable stock ({:.1} mm)", piece.length_mm, max_usable)
            } else {
                "Stock bar quantity exhausted".to_string()
            };
            unplaced.push(UnplacedPiece { id: piece.id.clone(), profile: piece.profile.clone(), length_mm: piece.length_mm, reason });
        }
    }

    (bars, unplaced)
}

/// Attempts to dissolve the least-utilized bars by redistributing all of their pieces into other
/// open bars. Returns when no further bar can be eliminated.
fn improve_empty_bars(bars: &mut Vec<OpenBar>, stocks: &[BarStockSpec], opts: &Nest1DOptions) {
    loop {
        if bars.len() <= 1 {
            break;
        }
        let mut order: Vec<usize> = (0..bars.len()).collect();
        order.sort_by(|&a, &b| {
            let ua = bars.get(a).map_or(0.0, |x| x.consumed_mm);
            let ub = bars.get(b).map_or(0.0, |x| x.consumed_mm);
            ua.partial_cmp(&ub).unwrap_or(std::cmp::Ordering::Equal)
        });

        let mut eliminated = false;
        for donor_idx in order {
            let Some(donor) = bars.get(donor_idx).cloned() else { continue };
            if donor.full_bar_direct {
                continue;
            }
            let mut trial = bars.clone();
            trial.remove(donor_idx);
            let mut all_fit = true;
            for p in &donor.cuts {
                let mut placed = false;
                let mut best: Option<(usize, f64, bool, f64)> = None;
                for (bi, bar) in trial.iter().enumerate() {
                    if bar.full_bar_direct {
                        continue;
                    }
                    let Some(st) = stocks.get(bar.stock_idx) else { continue };
                    let (delta, flip, _) = additional_span(bar, p, opts);
                    let nc = bar.consumed_mm + delta;
                    if nc <= st.usable_length_mm() + EPS {
                        let rem = st.usable_length_mm() - nc;
                        if best.is_none_or(|(_, _, _, br)| rem + EPS < br) {
                            best = Some((bi, delta, flip, rem));
                        }
                    }
                }
                if let Some((bi, delta, flip, _)) = best
                    && let Some(bar) = trial.get_mut(bi)
                {
                    let mut copy = p.clone();
                    if flip {
                        std::mem::swap(&mut copy.angle_left_deg, &mut copy.angle_right_deg);
                    }
                    bar.cuts.push(copy);
                    bar.consumed_mm += delta;
                    placed = true;
                }
                if !placed {
                    all_fit = false;
                    break;
                }
            }
            if all_fit {
                for b in &mut trial {
                    recompute_bar_consumed(b, opts);
                }
                *bars = trial;
                eliminated = true;
                break;
            }
        }
        if !eliminated {
            break;
        }
    }
}

fn score_solution(bars: &[OpenBar], unplaced: &[UnplacedPiece], stocks: &[BarStockSpec]) -> (usize, usize, i64, i64) {
    let total_stock: f64 = bars.iter().map(|b| stocks.get(b.stock_idx).map_or(0.0, |s| s.length_mm)).sum();
    let total_cost: f64 = bars.iter().map(|b| stocks.get(b.stock_idx).map_or(0.0, |s| s.cost_per_bar)).sum();
    (unplaced.len(), bars.len(), (total_stock * 100.0) as i64, (total_cost * 100.0) as i64)
}

fn finalize_bar(bar: &OpenBar, st: &BarStockSpec, opts: &Nest1DOptions) -> NestedBar {
    if bar.full_bar_direct
        && let Some(p) = bar.cuts.first()
    {
        return NestedBar {
            stock_id: st.id.clone(),
            stock_length_mm: st.length_mm,
            usable_length_mm: st.length_mm,
            trim_left_mm: 0.0,
            trim_right_mm: 0.0,
            cost_per_bar: st.cost_per_bar,
            is_remnant: st.is_remnant,
            cuts: vec![BarCut {
                piece_id: p.id.clone(),
                start_mm: 0.0,
                length_mm: p.length_mm,
                angle_left_deg: p.angle_left_deg,
                angle_right_deg: p.angle_right_deg,
                copy_index: p.copy_index,
                miter_saving_mm: 0.0,
            }],
            used_mm: p.length_mm,
            kerf_mm_total: 0.0,
            miter_saving_mm_total: 0.0,
            waste_mm: 0.0,
            is_reusable_remnant: false,
            utilization_pct: 100.0,
            used_as_full_bar: true,
            saw_cuts: 0,
        };
    }

    let mut cursor = st.trim_left_mm;
    let mut cuts = Vec::with_capacity(bar.cuts.len());
    let mut used_mm = 0.0;
    let mut kerf_mm_total = 0.0;
    let mut miter_saving_mm_total = 0.0;

    for (i, p) in bar.cuts.iter().enumerate() {
        let mut save = 0.0;
        if i > 0 {
            if let Some(prev) = bar.cuts.get(i - 1) {
                save = miter_saving(prev, p, opts);
            }
            cursor += opts.kerf_mm - save;
            kerf_mm_total += opts.kerf_mm;
            miter_saving_mm_total += save;
        }
        cuts.push(BarCut {
            piece_id: p.id.clone(),
            start_mm: cursor,
            length_mm: p.length_mm,
            angle_left_deg: p.angle_left_deg,
            angle_right_deg: p.angle_right_deg,
            copy_index: p.copy_index,
            miter_saving_mm: save,
        });
        cursor += p.length_mm;
        used_mm += p.length_mm;
    }

    let usable = st.usable_length_mm();
    let consumed = (cursor - st.trim_left_mm).max(0.0);
    let waste_mm = (usable - consumed).max(0.0);
    let is_reusable_remnant = waste_mm >= opts.remnant_min_mm - EPS && waste_mm > EPS;
    let utilization_pct = if st.length_mm > EPS { (used_mm / st.length_mm * 100.0).clamp(0.0, 100.0) } else { 0.0 };

    // Trim cuts count when trim > 0, plus one cut separating each adjacent pair, plus trailing cut if waste remains.
    let saw_cuts = usize::from(st.trim_left_mm > EPS) + bar.cuts.len().saturating_sub(1) + usize::from(waste_mm > EPS || st.trim_right_mm > EPS);

    NestedBar {
        stock_id: st.id.clone(),
        stock_length_mm: st.length_mm,
        usable_length_mm: usable,
        trim_left_mm: st.trim_left_mm,
        trim_right_mm: st.trim_right_mm,
        cost_per_bar: st.cost_per_bar,
        is_remnant: st.is_remnant,
        cuts,
        used_mm,
        kerf_mm_total,
        miter_saving_mm_total,
        waste_mm,
        is_reusable_remnant,
        utilization_pct,
        used_as_full_bar: false,
        saw_cuts,
    }
}

fn build_patterns(bars: &[NestedBar]) -> Vec<CutPattern> {
    let mut map: BTreeMap<String, (usize, NestedBar)> = BTreeMap::new();
    for bar in bars {
        let mut sig_parts: Vec<String> = bar.cuts.iter().map(|c| format!("{:.1}", c.length_mm)).collect();
        sig_parts.sort();
        let summary = sig_parts.join(" | ");
        let key = format!("{}:{}|{}", bar.stock_id, bar.is_remnant, summary);
        let entry = map.entry(key).or_insert_with(|| (0, bar.clone()));
        entry.0 += 1;
    }
    let mut out: Vec<CutPattern> = map
        .into_values()
        .enumerate()
        .map(|(i, (count, sample_bar))| {
            let summary = sample_bar.cuts.iter().map(|c| format!("{:.0}", c.length_mm)).collect::<Vec<_>>().join(" | ");
            CutPattern {
                pattern_id: i + 1,
                stock_id: sample_bar.stock_id.clone(),
                stock_length_mm: sample_bar.stock_length_mm,
                is_remnant: sample_bar.is_remnant,
                count,
                summary,
                sample_bar,
            }
        })
        .collect();
    out.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| b.stock_length_mm.partial_cmp(&a.stock_length_mm).unwrap_or(std::cmp::Ordering::Equal)));
    for (idx, p) in out.iter_mut().enumerate() {
        p.pattern_id = idx + 1;
    }
    out
}

/// Runs 1D cutting-stock nesting grouped by profile type.
pub fn nest_profiles_1d(pieces: &[CutPiece], stocks: &[BarStockSpec], options: &Nest1DOptions) -> Result<Nest1DResult> {
    options.validate()?;
    if stocks.is_empty() {
        return Err(Refused::invalid(OP, "at least one stock bar length is required"));
    }
    for st in stocks {
        st.validate()?;
    }

    // Group active pieces by normalized profile name while preserving first-seen display casing.
    let mut groups_map: BTreeMap<String, (String, Vec<CutPiece>)> = BTreeMap::new();
    for p in pieces {
        if p.quantity == 0 || !p.length_mm.is_finite() || p.length_mm <= 0.0 {
            continue;
        }
        let disp = if p.profile.trim().is_empty() { "Default Profile".to_string() } else { p.profile.trim().to_string() };
        let key = disp.to_ascii_uppercase();
        let entry = groups_map.entry(key).or_insert_with(|| (disp, Vec::new()));
        entry.1.push(p.clone());
    }

    let mut groups = Vec::with_capacity(groups_map.len());
    for (_, (profile, grp_pieces)) in groups_map {
        let mut expanded: Vec<ExpandedPiece> = Vec::new();
        let mut weight_by_id: BTreeMap<String, f64> = BTreeMap::new();
        for p in &grp_pieces {
            weight_by_id.insert(p.id.clone(), p.weight_kg_per_m.max(0.0));
            let total_qty = p.quantity.saturating_mul(options.set_multiplier);
            for copy_index in 0..total_qty {
                expanded.push(ExpandedPiece {
                    id: p.id.clone(),
                    profile: profile.clone(),
                    length_mm: p.length_mm,
                    angle_left_deg: p.angle_left_deg,
                    angle_right_deg: p.angle_right_deg,
                    reversible: p.reversible,
                    copy_index,
                });
            }
        }
        expanded.sort_by(|a, b| {
            b.length_mm
                .partial_cmp(&a.length_mm)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.id.cmp(&b.id))
                .then_with(|| a.copy_index.cmp(&b.copy_index))
        });

        let (mut bfd_bars, bfd_unplaced) = pack_strategy(&expanded, stocks, options, true);
        improve_empty_bars(&mut bfd_bars, stocks, options);

        let (mut ffd_bars, ffd_unplaced) = pack_strategy(&expanded, stocks, options, false);
        improve_empty_bars(&mut ffd_bars, stocks, options);

        let (best_bars, unplaced) = if score_solution(&ffd_bars, &ffd_unplaced, stocks) < score_solution(&bfd_bars, &bfd_unplaced, stocks) {
            (ffd_bars, ffd_unplaced)
        } else {
            (bfd_bars, bfd_unplaced)
        };

        let mut bars: Vec<NestedBar> = best_bars.iter().filter_map(|b| stocks.get(b.stock_idx).map(|st| finalize_bar(b, st, options))).collect();
        bars.sort_by(|a, b| {
            b.utilization_pct
                .partial_cmp(&a.utilization_pct)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| b.stock_length_mm.partial_cmp(&a.stock_length_mm).unwrap_or(std::cmp::Ordering::Equal))
        });

        let patterns = build_patterns(&bars);
        let total_stock_mm: f64 = bars.iter().map(|b| b.stock_length_mm).sum();
        let total_used_mm: f64 = bars.iter().map(|b| b.used_mm).sum();
        let total_waste_mm: f64 = bars.iter().map(|b| b.waste_mm).sum();
        let total_remnant_mm: f64 = bars.iter().filter(|b| b.is_reusable_remnant).map(|b| b.waste_mm).sum();
        let total_scrap_mm: f64 = bars.iter().filter(|b| !b.is_reusable_remnant).map(|b| b.waste_mm).sum();
        let total_saw_cuts: usize = bars.iter().map(|b| b.saw_cuts).sum();
        let utilization_pct = if total_stock_mm > EPS { (total_used_mm / total_stock_mm * 100.0).clamp(0.0, 100.0) } else { 0.0 };
        let scrap_pct = if total_stock_mm > EPS { (total_scrap_mm / total_stock_mm * 100.0).clamp(0.0, 100.0) } else { 0.0 };
        let material_cost: f64 = bars.iter().map(|b| b.cost_per_bar).sum();

        // Approximate total stock weight using the group's average kg/m (when provided).
        let group_kg_per_m = {
            let mut sum_len = 0.0;
            let mut sum_kg = 0.0;
            for p in &grp_pieces {
                if p.weight_kg_per_m > 0.0 {
                    let l_m = (p.length_mm / 1000.0) * (p.quantity as f64);
                    sum_len += l_m;
                    sum_kg += l_m * p.weight_kg_per_m;
                }
            }
            if sum_len > EPS { sum_kg / sum_len } else { weight_by_id.values().copied().fold(0.0_f64, f64::max) }
        };
        let total_weight_kg = (total_stock_mm / 1000.0) * group_kg_per_m;

        groups.push(ProfileGroupResult {
            profile,
            bars,
            patterns,
            unplaced,
            total_stock_mm,
            total_used_mm,
            total_waste_mm,
            total_remnant_mm,
            total_scrap_mm,
            total_saw_cuts,
            utilization_pct,
            scrap_pct,
            total_weight_kg,
            material_cost,
        });
    }

    let total_bars: usize = groups.iter().map(|g| g.bars.len()).sum();
    let total_stock_mm: f64 = groups.iter().map(|g| g.total_stock_mm).sum();
    let total_used_mm: f64 = groups.iter().map(|g| g.total_used_mm).sum();
    let total_remnant_mm: f64 = groups.iter().map(|g| g.total_remnant_mm).sum();
    let total_scrap_mm: f64 = groups.iter().map(|g| g.total_scrap_mm).sum();
    let total_saw_cuts: usize = groups.iter().map(|g| g.total_saw_cuts).sum();
    let total_utilization_pct = if total_stock_mm > EPS { (total_used_mm / total_stock_mm * 100.0).clamp(0.0, 100.0) } else { 0.0 };
    let total_weight_kg: f64 = groups.iter().map(|g| g.total_weight_kg).sum();
    let total_material_cost: f64 = groups.iter().map(|g| g.material_cost).sum();
    let unplaced_count: usize = groups.iter().map(|g| g.unplaced.len()).sum();

    Ok(Nest1DResult {
        groups,
        total_bars,
        total_stock_mm,
        total_used_mm,
        total_remnant_mm,
        total_scrap_mm,
        total_saw_cuts,
        total_utilization_pct,
        total_weight_kg,
        total_material_cost,
        unplaced_count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stock(id: &str, len: f64, qty: usize, is_remnant: bool) -> BarStockSpec {
        BarStockSpec { id: id.to_string(), length_mm: len, trim_left_mm: 0.0, trim_right_mm: 0.0, quantity: qty, cost_per_bar: 0.0, is_remnant }
    }

    fn piece(id: &str, profile: &str, len: f64, qty: usize) -> CutPiece {
        CutPiece {
            id: id.to_string(),
            profile: profile.to_string(),
            length_mm: len,
            quantity: qty,
            angle_left_deg: 90.0,
            angle_right_deg: 90.0,
            reversible: true,
            weight_kg_per_m: 0.0,
        }
    }

    #[test]
    fn packs_classic_6m_bars_with_kerf() {
        let stocks = vec![stock("6m", 6000.0, 0, false)];
        let pieces = vec![piece("A", "40x40x2", 2500.0, 2), piece("B", "40x40x2", 990.0, 1)];
        let opts = Nest1DOptions { kerf_mm: 3.0, remnant_min_mm: 500.0, ..Nest1DOptions::default() };
        let res = nest_profiles_1d(&pieces, &stocks, &opts).unwrap_or_else(|e| panic!("nest failed: {e}"));
        assert_eq!(res.total_bars, 1);
        assert_eq!(res.unplaced_count, 0);
        let bar = &res.groups[0].bars[0];
        assert_eq!(bar.cuts.len(), 3);
        // 2500 + 3 + 2500 + 3 + 990 = 5996 -> 4 mm waste
        assert!((bar.waste_mm - 4.0).abs() < 1e-4);
    }

    #[test]
    fn respects_remnant_priority_and_quantity_cap() {
        let stocks = vec![stock("REM-3200", 3200.0, 1, true), stock("STD-6000", 6000.0, 0, false)];
        let pieces = vec![piece("P", "IPE100", 1500.0, 4)];
        let opts = Nest1DOptions { kerf_mm: 3.0, prefer_remnants: true, ..Nest1DOptions::default() };
        let res = nest_profiles_1d(&pieces, &stocks, &opts).unwrap_or_else(|e| panic!("nest failed: {e}"));
        assert_eq!(res.unplaced_count, 0);
        assert!(res.groups[0].bars.iter().any(|b| b.is_remnant));
        assert_eq!(res.groups[0].bars.iter().filter(|b| b.is_remnant).count(), 1);
    }

    #[test]
    fn reports_oversized_piece_as_unplaced() {
        let stocks = vec![stock("6m", 6000.0, 0, false)];
        let pieces = vec![piece("LONG", "40x40x2", 6500.0, 1)];
        let res = nest_profiles_1d(&pieces, &stocks, &Nest1DOptions::default()).unwrap_or_else(|e| panic!("nest failed: {e}"));
        assert_eq!(res.total_bars, 0);
        assert_eq!(res.unplaced_count, 1);
        assert!(res.groups[0].unplaced[0].reason.contains("exceeds max usable stock"));
    }

    #[test]
    fn groups_identical_bars_into_patterns_and_multiplies_sets() {
        let stocks = vec![stock("6m", 6000.0, 0, false)];
        let pieces = vec![piece("P", "50x30x3", 2000.0, 2)];
        let opts = Nest1DOptions { kerf_mm: 3.0, set_multiplier: 3, ..Nest1DOptions::default() };
        let res = nest_profiles_1d(&pieces, &stocks, &opts).unwrap_or_else(|e| panic!("nest failed: {e}"));
        assert_eq!(res.total_bars, 3);
        let g = &res.groups[0];
        assert_eq!(g.patterns.len(), 1);
        assert_eq!(g.patterns[0].count, 3);
    }

    #[test]
    fn separates_profiles_into_distinct_groups() {
        let stocks = vec![stock("6m", 6000.0, 0, false)];
        let pieces = vec![piece("A", "40x40x2", 2000.0, 1), piece("B", "IPE 120", 2000.0, 1)];
        let res = nest_profiles_1d(&pieces, &stocks, &Nest1DOptions::default()).unwrap_or_else(|e| panic!("nest failed: {e}"));
        assert_eq!(res.groups.len(), 2);
        assert_eq!(res.total_bars, 2);
    }

    #[test]
    fn classifies_reusable_remnant_vs_scrap() {
        let stocks = vec![stock("6m", 6000.0, 0, false)];
        let pieces = vec![piece("A", "40x40x2", 4200.0, 1)];
        let opts = Nest1DOptions { kerf_mm: 3.0, remnant_min_mm: 500.0, ..Nest1DOptions::default() };
        let res = nest_profiles_1d(&pieces, &stocks, &opts).unwrap_or_else(|e| panic!("nest failed: {e}"));
        let bar = &res.groups[0].bars[0];
        assert!(bar.is_reusable_remnant);
        assert!((bar.waste_mm - 1800.0).abs() < 1e-4);
        assert!((res.total_remnant_mm - 1800.0).abs() < 1e-4);
        assert!(res.total_scrap_mm < 1e-4);
    }

    #[test]
    fn miter_nesting_saves_length_for_complementary_angles() {
        let stocks = vec![stock("6m", 6000.0, 0, false)];
        let p = CutPiece {
            id: "M".to_string(),
            profile: "60x40x3".to_string(),
            length_mm: 2000.0,
            quantity: 3,
            angle_left_deg: 45.0,
            angle_right_deg: 45.0,
            reversible: true,
            weight_kg_per_m: 0.0,
        };
        let off = Nest1DOptions { kerf_mm: 3.0, miter_nesting: false, profile_width_mm: 60.0, ..Nest1DOptions::default() };
        let on = Nest1DOptions { kerf_mm: 3.0, miter_nesting: true, profile_width_mm: 60.0, ..Nest1DOptions::default() };
        let r_off = nest_profiles_1d(&[p.clone()], &stocks, &off).unwrap_or_else(|e| panic!("off failed: {e}"));
        let r_on = nest_profiles_1d(&[p], &stocks, &on).unwrap_or_else(|e| panic!("on failed: {e}"));
        // Without miter nesting: 3 * 2000 + 2 * 3 = 6006 -> 2 bars.
        assert_eq!(r_off.total_bars, 2);
        // With miter nesting: complementary 45° cuts save length -> fits on 1 bar!
        assert_eq!(r_on.total_bars, 1);
    }

    #[test]
    fn uses_exact_full_stock_bar_directly_with_zero_cuts() {
        let stocks = vec![BarStockSpec {
            id: "12000 mm".to_string(),
            length_mm: 12000.0,
            trim_left_mm: 10.0,
            trim_right_mm: 10.0,
            quantity: 0,
            cost_per_bar: 0.0,
            is_remnant: false,
        }];
        let pieces = vec![piece("Truss_RHS250", "RHS 250x150x6.3", 12000.0, 4)];
        let res = nest_profiles_1d(&pieces, &stocks, &Nest1DOptions::default()).unwrap_or_else(|e| panic!("nest failed: {e}"));
        assert_eq!(res.unplaced_count, 0);
        assert_eq!(res.total_bars, 4);
        assert_eq!(res.total_saw_cuts, 0);
        assert!(res.groups[0].bars.iter().all(|b| b.used_as_full_bar && b.saw_cuts == 0 && b.waste_mm.abs() < 1e-6));
    }
}
