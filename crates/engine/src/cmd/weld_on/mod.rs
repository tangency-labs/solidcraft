//! Weld-on parts: studs, weld nuts and screws, earth tabs and pins, each placed together with its weld.
//!
//! The part is a standard part, its weld one ordinary weld record round the feet of all its placements.
//! Part frame: z = 0 on the plate, +z away from it.

use std::collections::BTreeMap;

use cad_values::Vec3;

use super::CommandSpec;
use crate::schema::weld_on::{WeldPartEditParams, WeldPartLibrary, WeldPartLibraryParams, WeldPartPlaceParams, WeldPartPlaced};
use crate::schema::{TypedContract, output_schema_for};

pub(crate) mod build;
pub(crate) mod detail;
pub(crate) mod keep;
pub(crate) mod library;
pub(crate) mod outline;
pub(crate) mod place;
pub(crate) mod place_sketch;
pub(crate) mod seat;
pub(crate) mod small;
pub(crate) mod studs;
pub(crate) mod weld;
#[cfg(test)]
#[path = "../weld_on_tests.rs"]
mod weld_on_tests;

const PLACE: TypedContract<WeldPartPlaceParams> = TypedContract::new();
const EDIT: TypedContract<WeldPartEditParams> = TypedContract::new();
const LIBRARY: TypedContract<WeldPartLibraryParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("weld.part.place", "Weld-on Parts", crate::checked!("weld.part.place", place::place))
        .begins_edit()
        .at("WELDMENTS", "CREATE")
        .icon("weld_part")
        .contract(&PLACE)
        .output(output_schema_for::<WeldPartPlaced>)
        .params("kind: as weld.part.library lists it; size? or typed?: {key: mm} (both: the size with these dimensions changed); length?: mm; thread?: cosmetic (default) | modeled (cut into the part, which takes seconds); at: [[x,y,z], ...] on a flat face, for a stud or pin on a round one too (tube, bar), a sketch point on a face, a hole's rim or wall; layout?: \"single\" | {row: {count, pitch, along?}} | {grid: {count: [a,b], pitch: [p,q], along?}} | {circle: {count, diameter, start_deg?}} (along: [x,y,z], default: the face's longest straight edge; on a round face along it, or across for a row round it, its pitch measured on the face), with exactly one at: the first part of a row or grid, the middle of a circle; thread_name?: an inch or other thread's name, with typed and no size; process?: ISO 4063 number; material?: one of the kind's materials (default the first), a metal of the design, or a new name, made like material_like? (one of the kind's); symbol?: bool (default true; false: built without its weld symbol); sketch?: true (each bare place on a flat face gets a point, with dimensions to the plate's edges, in one sketch on that face that all weld-on parts share, and the part follows it; a hole's rim, a round face and a sketch point need none) | the id or name of the sketch to put the points in (default false: no sketch); name? → component, occurrences, joints, weld, number, left_out: [{place, why}], notes; one component and one weld, one undo step"),
    CommandSpec::new("weld.part.edit", "Edit Weld-on Part", crate::checked!("weld.part.edit", place::edit))
        .begins_edit()
        .icon("weld_part")
        .contract(&EDIT)
        .output(output_schema_for::<WeldPartPlaced>)
        .params("component: id|name of a weld-on part; occurrences?: [id, ...], some of its placements: they become a part of their own with its own weld, and the change is made to it (component in the reply); any of size, typed, thread_name, length, thread, process, material, material_like, symbol, layout, as weld.part.place takes them (layout \"single\": back to one part) → the same reply; its weld keeps its id and number, and a deleted weld is made again"),
    CommandSpec::new("weld.part.library", "Weld-on Parts Library", crate::checked!("weld.part.library", library::library))
        .icon("library")
        .noundo()
        .read_only()
        .contract(&LIBRARY)
        .output(output_schema_for::<WeldPartLibrary>)
        .params("kind? → groups, kinds: [{id, group, what, name, label, standard, source, one_maker, processes, materials, keys, proposed, sizes: [{size, dims, lengths, default_length?}]}], all in mm"),
];

/// Dimensions by key, mm.
pub(crate) type Dims = BTreeMap<String, f64>;

/// The buttons a kind is found under.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Group {
    Stud,
    Nut,
    Earthing,
    Pin,
}

/// What the part is to its weld and symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum What {
    Stud,
    Nut,
    Screw,
    Tab,
    Pin,
}

/// One listed size.
#[derive(Debug)]
pub(crate) struct Row {
    /// The size's name, `M8`.
    pub size: &'static str,
    /// Its dimensions by key, mm.
    pub dims: &'static [(&'static str, f64)],
    /// The lengths it is listed in, mm; none for a part without a length of its own.
    pub lengths: &'static [f64],
}

/// Steel with a coat of copper. The design makes it a material of its own at its first use.
pub(crate) const COPPER_PLATED: &str = "Copper-plated Steel";
/// ISO 13918:2017 Table 2: every type comes in steel and in austenitic stainless steel.
pub(crate) const STEELS: &[&str] = &["Steel", "Stainless Steel"];
/// Its short-cycle types: in steel they are supplied copper plated unless said otherwise (5.3.2).
pub(crate) const SHORT_CYCLE: &[&str] = &[COPPER_PLATED, "Steel", "Stainless Steel"];
/// Its tip ignition types: the same, and aluminium and brass.
pub(crate) const TIP_IGNITION: &[&str] = &[COPPER_PLATED, "Steel", "Stainless Steel", "Aluminum", "Brass"];
/// Makers' parts sold with one coat or another: copper plated on request.
pub(crate) const STEELS_OR_PLATED: &[&str] = &["Steel", COPPER_PLATED, "Stainless Steel"];

/// One kind of weld-on part with its table.
#[derive(Debug)]
pub(crate) struct WeldKind {
    /// Its id in commands and in the design.
    pub id: &'static str,
    /// Its short name, as the tree shows it.
    pub name: &'static str,
    /// Its name in full.
    pub label: &'static str,
    /// The standard, or the maker's series.
    pub standard: &'static str,
    /// Where the sizes were read.
    pub source: &'static str,
    /// The sizes are one maker's.
    pub one_maker: bool,
    /// The group it is listed under.
    pub group: Group,
    /// What it is to its weld.
    pub what: What,
    /// The welding processes it allows (ISO 4063), the usual one first.
    pub processes: &'static [&'static str],
    /// The metals it comes in, the usual one first.
    pub materials: &'static [&'static str],
    /// The dimensions that can be typed.
    pub keys: &'static [&'static str],
    /// The dimensions no source gives; `len`: its listed lengths.
    pub proposed: &'static [&'static str],
    /// The listed sizes.
    pub rows: &'static [Row],
}

/// The solid of a part, in the part's frame.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Solid {
    /// Turned about z: the outline as [radius, z], and a bore [diameter, depth].
    Turned { outline: Vec<[f64; 2]>, bore: Option<[f64; 2]> },
    /// A prism of `sides` sides, `af` across flats; flange and pilot as [diameter, height].
    Prism { sides: u32, af: f64, h: f64, bore: f64, flange: Option<[f64; 2]>, pilot: Option<[f64; 2]> },
    /// A round nut on a flange with two straight sides and two round ends about its middle: the flange as [length, width, height],
    /// its length along y; the nut's outside, the whole height and the bore.
    Oval { flange: [f64; 3], od: f64, h: f64, bore: f64 },
    /// A bent earth tab.
    Tab(build::Tab),
    /// A flat plate threaded right through.
    Slab(build::Slab),
}

/// A part worked out from its dimensions, ready to be built.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Made {
    /// Its solid.
    pub solid: Solid,
    /// Its metric thread: diameter and pitch.
    pub thread: Option<(f64, f64)>,
    /// Where the thread begins and ends on z.
    pub thread_from_to: [f64; 2],
    /// The thread is in the bore.
    pub inside: bool,
    /// The weld collar the source gives: outer diameter and height.
    pub collar: Option<[f64; 2]>,
    /// The diameter of the foot, or of the circle round it.
    pub foot: f64,
    /// Its length, where it has one.
    pub len: Option<f64>,
    /// Its chamfers, rounded rims and countersinks.
    pub detail: detail::Detail,
}

/// One place a part is put.
#[derive(Clone, Debug)]
pub(crate) struct Seat {
    /// The rim or point `parts.insert` takes.
    pub at: Vec3,
    /// The body it stands on.
    pub body: String,
    /// The face it stands on.
    pub face: usize,
    /// A point of that face beside the foot.
    pub beside: Vec3,
}

/// A place left out, counted from 1, with why.
pub(crate) use crate::schema::weld_on::WeldPartLeftOut as LeftOut;

/// The longest dimension taken, mm: as `parts.insert`'s length.
const MAX_MM: f64 = 2000.0;
/// Dimensions a part cannot be without: for any other, 0 means it has none.
const NEVER_ZERO: [&str; 12] = ["d", "foot", "head_d", "head_h", "af", "height", "t", "foot_w", "foot_l", "tab_w", "tab_l", "len"];

/// Every kind, in the order it is listed.
pub(crate) fn kinds() -> impl Iterator<Item = &'static WeldKind> {
    studs::KINDS.iter().chain(small::KINDS.iter())
}

/// Every dimension some kind has, by its key: what `typed` may name.
pub fn weld_part_dimension_keys() -> std::collections::BTreeSet<&'static str> {
    kinds().flat_map(|kind| kind.keys).copied().collect()
}

/// The kind `id` names.
pub(crate) fn kind(id: &str) -> Option<&'static WeldKind> {
    kinds().find(|k| k.id.eq_ignore_ascii_case(id.trim()))
}

/// The length a size opens with: its own, else the listed one nearest 2.5 d, as for the standard screws.
pub(crate) fn default_length(row: &Row) -> Option<f64> {
    let dim = |key: &str| row.dims.iter().find(|(k, _)| *k == key).map(|(_, v)| *v);
    let near = dim("d").unwrap_or(0.0) * 2.5;
    dim("len").or_else(|| row.lengths.iter().copied().min_by(|a: &f64, b: &f64| (a - near).abs().total_cmp(&(b - near).abs())))
}

/// The listed size `size` names, in any case and spacing.
pub(crate) fn listed(rows: &'static [Row], size: &str) -> Option<&'static Row> {
    let plain = |text: &str| text.split_whitespace().collect::<String>().to_lowercase();
    rows.iter().find(|row| plain(row.size) == plain(size))
}

/// All dimensions of a part of kind `k`: those of the listed `size`, with the `typed` ones in their place, and the
/// length under `len`. Without a size every dimension is typed; the only size of a kind needs no name.
///
/// # Errors
/// An unknown size or key, a dimension missing or out of range, a length for a part that has none.
pub(crate) fn dims(k: &WeldKind, size: Option<&str>, typed: &Dims, length: Option<f64>) -> Result<Dims, String> {
    let has = |row: &Row, key: &str| row.dims.iter().any(|(name, _)| *name == key);
    let long = k.keys.contains(&"len") || k.rows.iter().any(|row| !row.lengths.is_empty() || has(row, "len"));
    let check = |key: &str, v: f64| {
        let least = if NEVER_ZERO.contains(&key) { f64::MIN_POSITIVE } else { 0.0 };
        if (least..=MAX_MM).contains(&v) {
            Ok(())
        } else {
            Err(format!("`{key}` must be {} {MAX_MM} mm", if least > 0.0 { "above 0 and at most" } else { "0 to" }))
        }
    };
    for (key, v) in typed {
        if !k.keys.contains(&key.as_str()) && !(long && key == "len") {
            return Err(format!("`{key}` is not a dimension of {}: it has {}", k.id, k.keys.join(", ")));
        }
        check(key, *v)?;
    }
    let sizes = || k.rows.iter().map(|row| row.size).collect::<Vec<_>>().join(", ");
    let row = match (size, k.rows) {
        (Some(size), rows) => Some(listed(rows, size).ok_or_else(|| format!("{} has no size `{size}`: {}", k.id, sizes()))?),
        (None, [only]) => Some(only),
        (None, _) if typed.is_empty() => {
            return Err(if k.rows.is_empty() {
                format!("give `typed`: {}", k.keys.join(", "))
            } else {
                format!("give `size` ({}) or `typed`", sizes())
            });
        }
        (None, _) => None,
    };
    let mut out: Dims = row.into_iter().flat_map(|row| row.dims).map(|(key, v)| ((*key).to_owned(), *v)).collect();
    out.extend(typed.iter().map(|(key, v)| (key.clone(), *v)));
    if let Some(l) = length {
        if !long {
            return Err(format!("{} has no length to choose", k.id));
        }
        if typed.get("len").is_some_and(|t| (t - l).abs() > 1e-9) {
            return Err("`length` and the typed `len` differ: give one".into());
        }
        check("len", l)?;
        out.insert("len".into(), l);
    } else if long && !out.contains_key("len") {
        out.insert("len".into(), row.and_then(default_length).ok_or("give `length`")?);
    }
    if row.is_none() {
        // A key only some sizes have may be left out, and without listed sizes one that may be 0: the part is then without it.
        let needed = |key: &&&str| if k.rows.is_empty() { NEVER_ZERO.contains(*key) } else { k.rows.iter().all(|row| has(row, key)) };
        let missing: Vec<&str> = k.keys.iter().filter(needed).copied().filter(|key| !out.contains_key(*key)).collect();
        if !missing.is_empty() {
            return Err(format!("`typed` lacks {}", missing.join(", ")));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    static TWO: WeldKind = WeldKind {
        id: "two",
        name: "Two",
        label: "Two",
        standard: "",
        source: "",
        one_maker: false,
        group: Group::Stud,
        what: What::Stud,
        processes: &["783"],
        materials: STEELS,
        keys: &["d", "plain"],
        proposed: &[],
        rows: &[
            Row { size: "M8", dims: &[("d", 8.0), ("plain", 4.0)], lengths: &[15.0, 20.0, 25.0] },
            Row { size: "M8 on 12", dims: &[("d", 8.0)], lengths: &[30.0] },
        ],
    };

    #[test]
    fn dims_of_a_size_typed_over_and_typed_alone() {
        let typed = |list: &[(&str, f64)]| -> Dims { list.iter().map(|(k, v)| ((*k).to_owned(), *v)).collect() };
        // 2.5 x 8 = 20, a listed length
        assert_eq!(dims(&TWO, Some("m8"), &Dims::new(), None).unwrap(), typed(&[("d", 8.0), ("plain", 4.0), ("len", 20.0)]));
        assert_eq!(dims(&TWO, Some("M8on12"), &Dims::new(), Some(33.0)).unwrap(), typed(&[("d", 8.0), ("len", 33.0)]));
        assert_eq!(dims(&TWO, Some("M8"), &typed(&[("plain", 0.0)]), None).unwrap()["plain"], 0.0);
        // `plain` is not in every size, so it may be left out; `d` and the length may not
        assert_eq!(dims(&TWO, None, &typed(&[("d", 9.0)]), Some(40.0)).unwrap(), typed(&[("d", 9.0), ("len", 40.0)]));
        assert!(dims(&TWO, None, &typed(&[("plain", 1.0)]), Some(40.0)).unwrap_err().contains("lacks d"));
        assert!(dims(&TWO, None, &typed(&[("d", 9.0)]), None).is_err());
        assert!(dims(&TWO, None, &Dims::new(), None).is_err());
        assert!(dims(&TWO, Some("M9"), &Dims::new(), None).is_err());
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY, 2000.1] {
            assert!(dims(&TWO, Some("M8"), &typed(&[("d", bad)]), None).is_err(), "{bad}");
        }
    }

    /// A weld screw of no listed size: its thread and head and its length are typed, `under` only where wanted.
    #[test]
    fn a_weld_screw_may_be_all_typed() {
        let screw = kind("screw_weld").unwrap();
        let mut typed: Dims = [("d", 6.0), ("pitch", 1.0), ("head_d", 12.0), ("head_h", 3.0)].into_iter().map(|(k, v)| (k.to_owned(), v)).collect();
        assert_eq!(dims(screw, None, &typed, Some(16.0)).unwrap()["len"], 16.0);
        assert!(dims(screw, None, &typed, None).is_err(), "no length");
        typed.insert("under".into(), 0.0);
        assert_eq!(dims(screw, None, &typed, Some(16.0)).unwrap()["under"], 0.0);
        typed.remove("head_h");
        assert!(dims(screw, None, &typed, Some(16.0)).unwrap_err().contains("lacks head_h"));
    }

    #[test]
    fn every_kind_has_one_id_and_opens_at_each_size() {
        let mut seen = std::collections::BTreeSet::new();
        for k in kinds() {
            assert!(seen.insert(k.id), "{} twice", k.id);
            assert!(!k.processes.is_empty() && !k.materials.is_empty(), "{}", k.id);
            for row in k.rows {
                dims(k, Some(row.size), &Dims::new(), None).unwrap_or_else(|why| panic!("{} {}: {why}", k.id, row.size));
            }
        }
    }
}
