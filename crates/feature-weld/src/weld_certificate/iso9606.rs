//! The range of qualification ISO 9606-1:2012 (BS EN ISO 9606-1:2017) gives a welder for one test piece
//! (#24180 W72): fusion welding of steels. It is a proposal for the user to hold against the certificate,
//! which counts; nothing says a welder is qualified.
//!
//! Not worked out: branches under 60° (5.4 d). A test of several processes (Table 1) is a range for each and one for
//! welds in them all (`141+135`).
use crate::weld::{BACKING_ROOTS, WeldSettings};
use crate::weld_procedure::{Cover, Limits};

/// The processes it covers (4.2).
const PROCESSES: [&str; 14] = ["111", "114", "121", "125", "131", "135", "136", "138", "141", "142", "143", "145", "15", "311"];
/// The filler material groups (Table 2).
pub const FILLER_GROUPS: &[&str] = &["FM1", "FM2", "FM3", "FM4", "FM5", "FM6"];

/// What a test piece was tested in, or on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum On {
    Any,
    Plate,
    Pipe,
}

/// The positions a butt weld tested in the first one covers (Table 9). That a position on the slope is one
/// of a pipe: 5.8. Two pipes of one diameter, or one from 150 mm welded in both, cover what the slope does (5.8).
const BUTT: &[(&str, On, &[&str])] = &[
    ("PA", On::Any, &["PA"]),
    ("PC", On::Any, &["PA", "PC"]),
    ("PE", On::Plate, &["PA", "PC", "PE"]),
    ("PF", On::Plate, &["PA", "PF"]),
    ("PH", On::Pipe, &["PA", "PE", "PF"]),
    ("PG", On::Plate, &["PG"]),
    ("PJ", On::Pipe, &["PA", "PE", "PG"]),
    ("H-L045", On::Pipe, &["PA", "PC", "PE", "PF"]),
    ("J-L045", On::Pipe, &["PA", "PC", "PE", "PG"]),
    ("PH + PC", On::Pipe, &["PA", "PC", "PE", "PF"]),
    ("PJ + PC", On::Pipe, &["PA", "PC", "PE", "PG"]),
];
/// The same for fillet welds (Table 10).
const FILLET: [(&str, On, &[&str]); 9] = [
    ("PA", On::Any, &["PA"]),
    ("PB", On::Any, &["PA", "PB"]),
    ("PC", On::Any, &["PA", "PB", "PC"]),
    ("PD", On::Any, &["PA", "PB", "PC", "PD", "PE"]),
    ("PE", On::Plate, &["PA", "PB", "PC", "PD", "PE"]),
    ("PF", On::Plate, &["PA", "PB", "PF"]),
    ("PH", On::Pipe, &["PA", "PB", "PC", "PD", "PE", "PF"]),
    ("PG", On::Plate, &["PG"]),
    ("PJ", On::Pipe, &["PA", "PB", "PD", "PE", "PG"]),
];

/// One test piece, as the certificate gives it.
#[derive(Clone, Copy, Debug)]
pub struct Tested<'a> {
    /// A fillet weld; else a butt weld.
    pub fillet: bool,
    /// Its ISO 4063 process, as a weld saves it.
    pub process: &'a str,
    /// The deposited thickness of a butt weld, which is the plate's or wall's with one process and one type
    /// of filler (Table 6, a); the material thickness of a fillet weld. mm.
    pub thickness_mm: f64,
    /// A pipe's outside diameter, the smaller side of a hollow section (Table 7, a), mm; none: a plate.
    pub pipe_mm: Option<f64>,
    /// The position, one of [`positions`].
    pub position: &'a str,
    /// One of [`FILLER_GROUPS`], where the certificate gives it.
    pub filler_group: Option<&'a str>,
}

/// What a test piece covers.
#[derive(Clone, Debug, PartialEq)]
pub struct Range {
    /// The ranges; no material, for with filler a welder is covered for all of groups 1 to 11 (5.5.2), and
    /// without it see `own_material`.
    pub cover: Cover,
    /// The filler groups, where one was given (Table 3).
    pub filler_groups: Option<String>,
    /// Where each stands: the field, and the clause or table.
    pub from: Vec<(&'static str, &'static str)>,
    /// A pipe of at most 25 mm: it covers no plates (5.3 a).
    pub no_plates: bool,
    /// Welded without filler (142, or 311 with no filler group given): only the parent material group of the
    /// test is covered (5.6, NOTE), and the test piece here does not say which that is.
    pub own_material: bool,
    /// The thickness range holds only if the test piece was welded in at least 3 layers (Table 6, e).
    pub layers: bool,
}

/// Why there is no range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Missing {
    /// The process is none of 4.2.
    Process,
    /// The table has no such position for this weld on a plate, or on a pipe.
    Position,
    /// The thickness or the diameter is no size.
    Size,
    /// The filler group is none of Table 2.
    FillerGroup,
}

/// The positions a fillet or a butt weld is tested in, on a pipe or on a plate.
pub fn positions(fillet: bool, pipe: bool) -> Vec<&'static str> {
    let other = if pipe { On::Plate } else { On::Pipe };
    let table: &[(&str, On, &[&str])] = if fillet { &FILLET } else { BUTT };
    table.iter().filter(|(_, on, _)| *on != other).map(|(position, ..)| *position).collect()
}

/// The processes a test in `process` covers (5.2). Dip transfer covers the other modes and not the other
/// way round: a test in a process with no mode given says nothing of dip transfer, `D` (ISO 4063:2023).
fn processes(process: &str) -> Option<Vec<String>> {
    // several in one test piece: welds in them all (Table 1)
    if let Some((first, rest)) = process.split_once('+') {
        let (first, rest) = (processes(first)?, processes(rest)?);
        return Some(first.iter().flat_map(|a| rest.iter().map(move |b| format!("{a}+{b}"))).collect());
    }
    let (number, mode) = process.split_once('-').map_or((process, None), |(number, mode)| (number, Some(mode)));
    let number = PROCESSES.into_iter().find(|own| *own == number)?;
    let covered: &[&str] = match number {
        "135" | "138" => &["135", "138"],
        "121" | "125" => &["121", "125"],
        "141" | "143" | "145" => &["141", "142", "143", "145"],
        _ => std::slice::from_ref(&number),
    };
    let plain = covered.iter().map(|own| (*own).to_owned());
    match mode {
        None => Some(plain.collect()),
        Some("D") if matches!(number, "131" | "135" | "138") => Some(plain.chain(covered.iter().map(|own| format!("{own}-D"))).collect()),
        // (any other mode: the one tested alone, the rest is for the user to add)
        Some(_) => Some(vec![process.to_owned()]),
    }
}

/// Whether a test in `process` leaves it open if dip transfer is covered (5.2).
pub fn dip_open(process: &str) -> bool {
    process.split('+').any(|own| matches!(own, "131" | "135" | "138"))
}

/// The groups a filler to the ISO standard `number` can be of: ISO 9606-1:2012 Table 2. The creep-resisting ones share
/// their standards, and only their chromium tells FM3 from FM4.
fn groups_of_standard(number: &str) -> Option<&'static [&'static str]> {
    Some(match number {
        "2560" | "14341" | "636" | "14171" | "17632" => &["FM1"],
        "18275" | "16834" | "26304" | "18276" => &["FM2"],
        "3580" | "21952" | "24598" | "17634" => &["FM3", "FM4"],
        "3581" | "14343" | "17633" => &["FM5"],
        "14172" | "18274" => &["FM6"],
        _ => return None,
    })
}

/// Whether a certificate that says `groups` (`FM1, FM2`) covers the filler `designation` (`ISO 14341-A G 3Si1`), by the
/// standard that names it (Table 2) and Table 3, or by its group where the user wrote that behind it (`ER70S-6 FM1`), which
/// also tells FM3 from FM4. `None` where one of the two does not tell: a filler with neither, a group in other words, or
/// one its standard has not.
pub(super) fn covers_filler(groups: &str, designation: &str) -> Option<bool> {
    let words = |text: &str| -> Vec<String> {
        text.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).map(str::to_ascii_uppercase).collect()
    };
    let mut covered: Vec<&str> = Vec::new();
    for group in words(groups) {
        covered.extend(filler_groups(&group)?);
    }
    let named = words(designation);
    let written: Vec<&str> = named.iter().map(String::as_str).filter(|word| filler_groups(word).is_some()).collect();
    let mut standards = named.windows(2).filter(|pair| pair[0] == "ISO").map(|pair| pair[1].as_str()).peekable();
    if covered.is_empty() || (standards.peek().is_none() && written.is_empty()) {
        return None;
    }
    if !written.is_empty() {
        let of_standard = |standard: &str| groups_of_standard(standard).is_none_or(|own| written.iter().all(|group| own.contains(group)));
        return standards.all(of_standard).then(|| written.iter().all(|group| covered.contains(group)));
    }
    let mut all = true;
    for standard in standards {
        let own = groups_of_standard(standard)?;
        match own.iter().filter(|group| covered.contains(*group)).count() {
            0 => all = false,
            n if n == own.len() => {}
            _ => return None,
        }
    }
    Some(all)
}

/// The filler groups a test with `group` covers (Table 3).
fn filler_groups(group: &str) -> Option<&'static [&'static str]> {
    let covered: &[&str] = match group {
        "FM1" | "FM2" => &["FM1", "FM2"],
        "FM3" => &["FM1", "FM2", "FM3"],
        "FM4" => &["FM1", "FM2", "FM3", "FM4"],
        "FM5" => &["FM5"],
        "FM6" => &["FM5", "FM6"],
        _ => return None,
    };
    Some(covered)
}

/// The coverings of electrodes Table 4 tells apart, and the wires and rods of Table 5, by their letters (4.3.2).
const COVERINGS: [&str; 3] = ["A, RA, RB, RC, RR, R", "B", "C"];
const CORES: [&str; 4] = ["S", "M", "B", "R, P, V, W, Y, Z"];

/// The kinds of filler a test in `process` can have been welded with: coverings for 111 (Table 4), else wires and rods
/// (Table 5), none for 142, nor for several processes at once, each with its own.
pub fn filler_types(process: &str) -> &'static [&'static str] {
    match process.split_once('-').map_or(process, |(number, _)| number) {
        "111" => &COVERINGS,
        "142" => &[],
        _ if process.contains('+') => &[],
        _ => &CORES,
    }
}

/// The kind of covering or core ([`COVERINGS`], [`CORES`]) that a filler's `designation` tells: its letters in the parts A
/// of the ISO standards (`ISO 2560-A E 42 0 RR 12`, `ISO 17632-A T 46 3 P M 1`), an electrode's third and fourth figure in
/// the parts B (`ISO 2560-B E4918`), and solid by the standards that have solid wires and rods alone.
fn type_of_filler(designation: &str) -> Option<&'static str> {
    let parts = designation.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '(' | ')')).filter(|word| !word.is_empty());
    let words: Vec<String> = parts.map(str::to_ascii_uppercase).collect();
    let at = words.iter().position(|word| word == "ISO")?;
    let (standard, rest) = words.get(at + 1..)?.split_first()?;
    let (number, part) = standard.split_once('-').unwrap_or((standard.as_str(), ""));
    // (`Z` stands for a toughness or an alloy as well as for a core: another letter tells, or none does)
    let lettered = |kinds: &[&'static str]| -> Option<&'static str> {
        let own = |word: &String| kinds.iter().find(|kind| kind.split(", ").any(|letter| letter == word.as_str())).copied();
        rest.iter().filter(|word| *word != "Z").find_map(own)
    };
    match (number, part.chars().next()) {
        ("636" | "14341" | "14343" | "16834" | "18274" | "21952", _) => Some("S"),
        ("2560" | "3580" | "3581" | "18275", Some('A')) => lettered(&COVERINGS),
        ("17632" | "17633" | "17634" | "18276", Some('A')) => lettered(&CORES),
        ("2560" | "3580" | "18275", Some('B')) => {
            let figures = |word: &String| {
                let own = word.trim_start_matches('E').get(..4)?.to_owned();
                own.bytes().all(|b| b.is_ascii_digit()).then_some(own)
            };
            match rest.iter().find_map(figures)?.get(2..)? {
                "03" | "13" | "14" | "19" | "20" | "24" | "27" => Some(COVERINGS[0]),
                "15" | "16" | "18" | "28" | "45" | "48" => Some(COVERINGS[1]),
                "10" | "11" => Some(COVERINGS[2]),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Whether a certificate that says `text` of coverings or cores (`S, M`) covers the filler of `weld`, and what that is. `None`
/// where one of the two does not tell, and for a butt weld's root with no backing where several are covered: there only the
/// one tested counts (Tables 4 and 5, b).
pub(super) fn covers_type(text: &str, weld: &WeldSettings) -> Option<(bool, &'static str)> {
    let (process, own) = (weld.process.as_deref()?, type_of_filler(weld.filler.as_deref()?)?);
    let has = |kinds: &str, word: &str| kinds.split(", ").any(|letter| letter.eq_ignore_ascii_case(word));
    let words: Vec<&str> = text.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty()).collect();
    let types = filler_types(process);
    if words.is_empty() || !words.iter().all(|word| types.iter().any(|kinds| has(kinds, word))) {
        return None;
    }
    let said: Vec<&str> = types.iter().filter(|kinds| words.iter().any(|word| has(kinds, word))).copied().collect();
    let fits = said.iter().filter_map(|kinds| covered_types(process, kinds)).any(|(covered, _)| own.split(", ").any(|letter| has(&covered, letter)));
    let open = fits && said.len() > 1 && weld.weld_type == "butt" && root_of(weld).0.contains(&"ss nb");
    (!open).then_some((fits, own))
}

/// Whether a certificate that says `text` of its layers (`sl, ml`) covers the fillet weld `weld`, and how many layers that
/// has (Table 12). `None` for a certificate in other words, and where one layer is covered and the weld does not say.
pub(super) fn covers_layers(text: &str, weld: &WeldSettings) -> Option<(bool, String)> {
    let has = |own: &str| text.split(|c: char| !c.is_ascii_alphanumeric()).any(|word| word.eq_ignore_ascii_case(own));
    let count = weld.passes.len();
    let found = if count == 0 { String::new() } else { count.to_string() };
    match (has("ml"), has("sl"), count) {
        (true, ..) => Some((true, found)),
        (_, true, 1..) => Some((count == 1, found)),
        _ => None,
    }
}

/// What a test in `process` with the filler type `tested`, one of [`filler_types`], covers, and the table.
pub fn covered_types(process: &str, tested: &str) -> Option<(String, &'static str)> {
    let own = filler_types(process);
    let at = own.iter().position(|kind| *kind == tested)?;
    let (covered, table): (&[usize], _) = match (own.len(), at) {
        // Table 4: B covers the rutile and acid ones too, C stands alone
        (3, 1) => (&[0, 1], "Table 4"),
        (3, _) => (std::slice::from_ref(&at), "Table 4"),
        // Table 5: solid and metal cored cover each other, a basic flux core the others
        (_, 0 | 1) => (&[0, 1], "Table 5"),
        (_, 2) => (&[2, 3], "Table 5"),
        _ => (std::slice::from_ref(&at), "Table 5"),
    };
    let kinds: Vec<&str> = covered.iter().filter_map(|at| own.get(*at)).copied().collect();
    Some((kinds.join(", "), table))
}

/// How a butt weld's root is held in the test, as a certificate writes it (Table 11): no backing, material backing, both
/// sides, gas backing, consumable insert, flux backing.
pub const BACKINGS: &[&str] = &["ss nb", "ss mb", "bs", "ss gb", "ci", "ss fb"];

/// What a test with the backing `tested` covers (Table 11).
pub fn backings(tested: &str) -> Option<&'static [&'static str]> {
    Some(match tested {
        "ss nb" => &["ss nb", "ss mb", "bs", "ss gb", "ss fb"],
        "ss mb" | "bs" => &["ss mb", "bs"],
        "ss gb" => &["ss mb", "bs", "ss gb"],
        "ci" => &["ss mb", "bs", "ci"],
        "ss fb" => &["ss mb", "bs", "ss fb"],
        _ => return None,
    })
}

/// Whether a certificate that says `text` of its backing (`ss nb`) covers the butt weld `weld`, and what the weld has. A
/// weld with no backing and nothing on its other side does not say whether gas or flux backs it: `None` where that decides,
/// and for a certificate in other words than Table 11's.
pub(super) fn covers_backing(text: &str, weld: &WeldSettings) -> Option<(bool, &'static str)> {
    let mut covered: Vec<&str> = Vec::new();
    for word in text.split(|c: char| !c.is_ascii_alphanumeric()).filter(|word| !word.is_empty() && !word.eq_ignore_ascii_case("ss")) {
        let own = BACKINGS.iter().find(|own| own.trim_start_matches("ss ").eq_ignore_ascii_case(word))?;
        covered.extend(backings(own)?);
    }
    if covered.is_empty() {
        return None;
    }
    let has = root_of(weld);
    match has.0.iter().filter(|own| covered.contains(*own)).count() {
        0 => Some((false, has.1)),
        n if n == has.0.len() => Some((true, has.1)),
        _ => None,
    }
}

/// How the root of the butt weld `weld` is held: what of Table 11 it can be, and that in words.
fn root_of(weld: &WeldSettings) -> (&'static [&'static str], &'static str) {
    if weld.root_insert.as_deref().is_some_and(|insert| insert != "spacer") {
        (&["ci"], "ci")
    } else if BACKING_ROOTS.contains(&weld.root.as_str()) {
        (&["ss mb"], "ss mb")
    } else if weld.both_sides || weld.far_welded || weld.root == "backing_run" {
        (&["bs"], "bs")
    } else {
        (&["ss nb", "ss gb", "ss fb"], "ss nb, gb, fb")
    }
}

/// The layer techniques a fillet weld tested in several layers, or in one, covers (Table 12).
pub fn layers(several: bool) -> &'static str {
    if several { "sl, ml" } else { "sl" }
}

/// The thicknesses a test piece of `size` covers, mm.
fn thickness(fillet: bool, process: &str, size: f64) -> Limits {
    let (min, max) = match (fillet, process.split('+').any(|own| own == "311")) {
        // Table 8
        (true, _) if size < 3.0 => (size, Some((2.0 * size).max(3.0))),
        (true, _) => (3.0, None),
        // Table 6, c and d: oxyacetylene
        (false, true) if size < 12.0 => (size.min(3.0), Some(1.5 * size)),
        // Table 6
        (false, _) if size < 3.0 => (size, Some((2.0 * size).max(3.0))),
        (false, _) if size < 12.0 => (3.0, Some(2.0 * size)),
        (false, _) => (3.0, None),
    };
    Limits { min: Some(min), max }
}

/// The fillet welds that the butt weld test `butt` covers where a supplementary fillet weld test piece, one layer in PB, was
/// welded with it (5.4 e): by the butt weld's own thickness, pipe and position (Tables 7, 8 and 10), and PA and PB.
pub fn supplementary(butt: &Tested<'_>) -> Result<Range, Missing> {
    // (Table 10 has none on the slope: it takes in what a pipe up or down and one in PC do, 5.8)
    let places: &[&str] = match butt.position {
        "H-L045" | "PH + PC" => &["PH", "PC"],
        "J-L045" | "PJ + PC" => &["PJ", "PC"],
        _ => std::slice::from_ref(&butt.position),
    };
    let mut made: Option<Range> = None;
    for &position in places {
        let one = range(&Tested { fillet: true, position, ..*butt })?;
        match &mut made {
            Some(all) => all.cover.positions.extend(one.cover.positions),
            None => made = Some(one),
        }
    }
    let mut made = made.ok_or(Missing::Position)?;
    made.cover.positions.extend(["PA", "PB"].map(str::to_owned));
    made.cover.positions.sort_unstable();
    made.cover.positions.dedup();
    Ok(made)
}

/// What `tested` covers.
pub fn range(tested: &Tested<'_>) -> Result<Range, Missing> {
    let covered = processes(tested.process).ok_or(Missing::Process)?;
    let number = tested.process.split_once('-').map_or(tested.process, |(number, _)| number);
    let pipe = tested.pipe_mm.is_some();
    let table: &[(&str, On, &[&str])] = if tested.fillet { &FILLET } else { BUTT };
    let row = table.iter().find(|(position, on, _)| *position == tested.position && *on != if pipe { On::Plate } else { On::Pipe });
    let (_, _, over) = row.ok_or(Missing::Position)?;
    if [Some(tested.thickness_mm), tested.pipe_mm].into_iter().flatten().any(|size| !size.is_finite() || size <= 0.0) {
        return Err(Missing::Size);
    }
    let mut positions: Vec<String> = over.iter().map(|position| (*position).to_owned()).collect();
    // the tables name the positions a pipe's seam runs through; a weld may be given the pipe's own. On the
    // slope they cover all that PH or PJ does, and more (Table 9)
    let own = match tested.position {
        "PH" | "H-L045" | "PH + PC" => Some("PH"),
        "PJ" | "J-L045" | "PJ + PC" => Some("PJ"),
        _ => None,
    };
    positions.extend(own.map(str::to_owned));
    // (142 has no filler)
    let groups = tested.filler_group.filter(|_| number != "142").map(|group| filler_groups(group).ok_or(Missing::FillerGroup)).transpose()?;
    let (diameter, diameter_from) = match tested.pipe_mm {
        // Table 7
        Some(size) if size <= 25.0 => (Limits { min: Some(size), max: Some(2.0 * size) }, "Table 7"),
        Some(size) => (Limits { min: Some((0.5 * size).max(25.0)), max: None }, "Table 7"),
        // (fixed pipes; turning ones from 75 mm in PA to PD: 5.3 c)
        None => (Limits { min: Some(500.0), max: None }, "5.3 b)"),
    };
    let mut from = vec![
        ("processes", "5.2"),
        ("weld_kinds", "5.4"),
        (
            "positions",
            if tested.fillet {
                "Table 10"
            } else if tested.position.contains('+') {
                "5.8, Table 9"
            } else {
                "Table 9"
            },
        ),
        ("thickness_mm", if tested.fillet { "Table 8" } else { "Table 6" }),
        ("outside_diameter_mm", diameter_from),
    ];
    if groups.is_some() {
        from.push(("filler_group", "Table 3"));
    }
    Ok(Range {
        cover: Cover {
            processes: covered,
            weld_kinds: vec![if tested.fillet { "fillet" } else { "butt" }.to_owned()],
            positions,
            thickness_mm: Some(thickness(tested.fillet, number, tested.thickness_mm)),
            outside_diameter_mm: Some(diameter),
            ..Default::default()
        },
        filler_groups: groups.map(|groups| groups.join(", ")),
        from,
        no_plates: tested.pipe_mm.is_some_and(|size| size <= 25.0),
        own_material: number == "142" || (number == "311" && groups.is_none()),
        layers: !tested.fillet && tested.thickness_mm >= 12.0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plate(fillet: bool, process: &'static str, thickness_mm: f64, position: &'static str) -> Tested<'static> {
        Tested { fillet, process, thickness_mm, pipe_mm: None, position, filler_group: None }
    }

    /// The least and the most of a range, mm.
    fn ends(range: Option<Limits>) -> (Option<f64>, Option<f64>) {
        range.map_or((None, None), |range| (range.min, range.max))
    }

    #[test]
    fn thicknesses_are_those_of_tables_6_and_8() {
        let covers = |fillet, process, size| ends(range(&plate(fillet, process, size, "PA")).unwrap().cover.thickness_mm);
        // Table 6: 1 to 3 (2 x 1 = 2 is less), 2 to 4, 3 to 6, 3 to 20, from 3 up
        assert_eq!(covers(false, "135", 1.0), (Some(1.0), Some(3.0)));
        assert_eq!(covers(false, "135", 2.0), (Some(2.0), Some(4.0)));
        assert_eq!(covers(false, "135", 3.0), (Some(3.0), Some(6.0)));
        assert_eq!(covers(false, "135", 10.0), (Some(3.0), Some(20.0)));
        assert_eq!(covers(false, "135", 12.0), (Some(3.0), None));
        // oxyacetylene: 2 to 1.5 x 2 = 3, 3 to 1.5 x 10 = 15
        assert_eq!(covers(false, "311", 2.0), (Some(2.0), Some(3.0)));
        assert_eq!(covers(false, "311", 10.0), (Some(3.0), Some(15.0)));
        // Table 8: 1 to 3, 2 to 4, from 3 up
        assert_eq!(covers(true, "135", 1.0), (Some(1.0), Some(3.0)));
        assert_eq!(covers(true, "135", 2.0), (Some(2.0), Some(4.0)));
        assert_eq!(covers(true, "135", 10.0), (Some(3.0), None));
        // Table 6, e: a butt weld from 12 mm, in 3 layers or more
        let layers = |fillet, size| range(&plate(fillet, "121", size, "PA")).unwrap().layers;
        assert_eq!([layers(false, 12.0), layers(false, 11.9), layers(true, 12.0)], [true, false, false]);
    }

    /// Read off Tables 4, 5, 11 and 12, row by row.
    #[test]
    fn fillers_backings_and_layers_are_those_of_tables_4_5_11_and_12_w72() {
        let covers = |process, tested| covered_types(process, tested).map(|(kinds, table)| format!("{kinds}: {table}"));
        assert_eq!(covers("111", "A, RA, RB, RC, RR, R").as_deref(), Some("A, RA, RB, RC, RR, R: Table 4"));
        assert_eq!(covers("111", "B").as_deref(), Some("A, RA, RB, RC, RR, R, B: Table 4"));
        assert_eq!(covers("111", "C").as_deref(), Some("C: Table 4"));
        assert_eq!(covers("135-D", "S").as_deref(), Some("S, M: Table 5"));
        assert_eq!(covers("138", "M").as_deref(), Some("S, M: Table 5"));
        assert_eq!(covers("136", "B").as_deref(), Some("B, R, P, V, W, Y, Z: Table 5"));
        assert_eq!(covers("136", "R, P, V, W, Y, Z").as_deref(), Some("R, P, V, W, Y, Z: Table 5"));
        assert_eq!((covers("111", "S"), covers("142", "S")), (None, None));
        assert_eq!(BACKINGS.iter().map(|own| backings(own).map_or(0, <[&str]>::len)).collect::<Vec<_>>(), [5, 2, 2, 3, 3, 3]);
        assert_eq!((layers(false), layers(true)), ("sl", "sl, ml"));
    }

    /// 5.4 e: Table 10's row of the butt weld's position with PA and PB; on the slope those of PH (or PJ) and PC. Table 8: from
    /// 3 mm. Table 1: 141 covers four processes and 135 two, so 4 x 2 = 8 pairs; 3 + 9 = 12 mm together cover from 3 up,
    /// with 311 among them 3 + 7 = 10 cover to 1.5 x 10 = 15.
    #[test]
    fn a_supplementary_fillet_weld_and_several_processes_h104() {
        let fillets = |butt: Tested<'_>| supplementary(&butt).map(|range| range.cover.positions.join(" "));
        assert_eq!(fillets(plate(false, "135", 10.0, "PF")).as_deref(), Ok("PA PB PF"));
        assert_eq!(fillets(plate(false, "135", 10.0, "PC")).as_deref(), Ok("PA PB PC"));
        assert_eq!(fillets(plate(false, "135", 10.0, "PG")).as_deref(), Ok("PA PB PG"));
        let pipe = |position| Tested { pipe_mm: Some(100.0), ..plate(false, "135", 10.0, position) };
        assert_eq!(fillets(pipe("H-L045")).as_deref(), Ok("PA PB PC PD PE PF PH"));
        assert_eq!(fillets(pipe("PJ + PC")).as_deref(), Ok("PA PB PC PD PE PG PJ"));
        let range_of = supplementary(&plate(false, "135", 10.0, "PF")).unwrap();
        assert_eq!((ends(range_of.cover.thickness_mm), range_of.cover.weld_kinds), ((Some(3.0), None), vec!["fillet".to_owned()]));

        let both = range(&plate(false, "141+135", 12.0, "PA")).unwrap();
        assert_eq!((both.cover.processes.len(), ends(both.cover.thickness_mm)), (8, (Some(3.0), None)));
        assert!(both.cover.processes.contains(&"141+135".to_owned()) && dip_open("141+135"));
        assert_eq!(ends(range(&plate(false, "311+111", 10.0, "PA")).unwrap().cover.thickness_mm), (Some(3.0), Some(15.0)));
        assert_eq!(range(&plate(false, "141+21", 10.0, "PA")), Err(Missing::Process));
    }

    #[test]
    fn a_pipe_covers_the_diameters_of_table_7_and_a_plate_those_of_5_3() {
        let covers = |size| {
            let range = range(&Tested { pipe_mm: Some(size), ..plate(false, "141", 3.0, "PH") }).unwrap();
            (ends(range.cover.outside_diameter_mm), range.no_plates)
        };
        assert_eq!(covers(20.0), ((Some(20.0), Some(40.0)), true));
        // half of 40 is 20, less than 25
        assert_eq!(covers(40.0), ((Some(25.0), None), false));
        assert_eq!(covers(168.3), ((Some(84.15), None), false));
        assert_eq!(ends(range(&plate(true, "135", 10.0, "PB")).unwrap().cover.outside_diameter_mm), (Some(500.0), None));
    }

    #[test]
    fn positions_processes_and_filler_groups_are_those_of_the_tables() {
        let covers = |tested: Tested<'_>| range(&tested).map(|range| range.cover.positions.join(" "));
        assert_eq!(covers(plate(false, "135", 10.0, "PC")).as_deref(), Ok("PA PC"));
        assert_eq!(covers(plate(true, "135", 10.0, "PF")).as_deref(), Ok("PA PB PF"));
        assert_eq!(covers(plate(true, "135", 10.0, "PG")).as_deref(), Ok("PG"));
        let pipe = |fillet, position| Tested { pipe_mm: Some(100.0), ..plate(fillet, "135", 10.0, position) };
        assert_eq!(covers(pipe(false, "PH")).as_deref(), Ok("PA PE PF PH"));
        assert_eq!(covers(pipe(true, "PJ")).as_deref(), Ok("PA PB PD PE PG PJ"));
        assert_eq!(covers(pipe(false, "H-L045")).as_deref(), Ok("PA PC PE PF PH"));
        assert_eq!(covers(pipe(false, "J-L045")).as_deref(), Ok("PA PC PE PG PJ"));
        // 5.8: two pipes in PH and PC cover what one in H-L045 does; not in Table 10
        assert_eq!(covers(pipe(false, "PH + PC")).as_deref(), Ok("PA PC PE PF PH"));
        assert_eq!(covers(pipe(false, "PJ + PC")).as_deref(), Ok("PA PC PE PG PJ"));
        assert_eq!(covers(pipe(true, "PH + PC")), Err(Missing::Position));
        // Table 9 has no PB, and PH is on a pipe
        assert_eq!(covers(plate(false, "135", 10.0, "PB")), Err(Missing::Position));
        assert_eq!(covers(plate(false, "135", 10.0, "PH")), Err(Missing::Position));
        assert_eq!(positions(false, false), ["PA", "PC", "PE", "PF", "PG"]);
        assert_eq!(positions(true, true), ["PA", "PB", "PC", "PD", "PH", "PJ"]);

        let covers = |process| range(&plate(false, process, 10.0, "PA")).map(|range| range.cover.processes.join(" "));
        assert_eq!(covers("138").as_deref(), Ok("135 138"));
        assert_eq!(covers("141").as_deref(), Ok("141 142 143 145"));
        assert_eq!(covers("142").as_deref(), Ok("142"));
        assert_eq!(covers("135-D").as_deref(), Ok("135 138 135-D 138-D"));
        assert_eq!(covers("21"), Err(Missing::Process), "spot welding is not in 4.2");

        let covers = |group| range(&Tested { filler_group: Some(group), ..plate(false, "135", 10.0, "PA") }).map(|range| range.filler_groups);
        assert_eq!(covers("FM3"), Ok(Some("FM1, FM2, FM3".to_owned())));
        assert_eq!(covers("FM6"), Ok(Some("FM5, FM6".to_owned())));
        assert_eq!(covers("FM7"), Err(Missing::FillerGroup));
        // 5.6, NOTE: without filler the tested material group alone; 142 has no filler group
        let without = |process, filler_group| {
            let range = range(&Tested { filler_group, ..plate(false, process, 5.0, "PA") }).unwrap();
            (range.own_material, range.filler_groups)
        };
        assert_eq!(without("142", Some("FM1")), (true, None));
        assert_eq!(without("311", None), (true, None));
        assert_eq!(without("311", Some("FM1")), (false, Some("FM1, FM2".to_owned())));
        assert_eq!(without("141", None), (false, None));
        assert_eq!(range(&plate(false, "135", 0.0, "PA")), Err(Missing::Size));
    }
}
