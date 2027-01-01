//! What the sheets under a spot are made of, and what AWS C1.1M/C1.1:2012 asks of spots on stainless steel and
//! aluminium. The draft ISO/DIS 14373:2013 is for low-carbon steel alone (its clause 1), and C1.1 has no edge
//! distance for stainless steel.

use super::ROUNDING;

/// What a spot's sheets are made of, as far as the rules differ.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Metal {
    /// Steel, and sheets nobody gave a material: the notices name it.
    #[default]
    Steel,
    Stainless,
    Aluminium,
    /// Another material, one whose name does not tell its metal, or sheets of two.
    Other,
}

/// The types of stainless steel C1.1 Table 15 is for (its note a).
const TYPES: [&str; 12] = ["301", "302", "303", "304", "308", "309", "310", "316", "317", "321", "347", "349"];

/// The aluminium alloys C1.1 names (Table 11, note a), then two of EN 573 often written without "EN AW". Its 1100 is
/// left out, for it is a strength of steel sheet too (S1100): it needs one of [`BEFORE_ALLOY`].
const ALLOYS: [&str; 9] = ["3003", "3004", "5052", "5050", "5356", "6061", "6063", "5754", "6082"];

/// What stands before the number of a wrought aluminium alloy: EN AW-6082, AW5083, AA 1100.
const BEFORE_ALLOY: [&str; 4] = ["aw", "enaw", "aa", "al"];

/// What an alloy written by its elements goes on with after "Al": AlMg3, AlSi1MgMn, Al99.5.
const AFTER_AL: [&str; 7] = ["mg", "si", "cu", "zn", "mn", "fe", "99"];

/// What may stand before one of [`TYPES`] that is a grade: "batch 304" is none, nor is ASTM A302.
const BEFORE_TYPE: [&str; 8] = ["aisi", "sae", "type", "ss", "sus", "steel", "stainless", "inox"];

/// Metals whose names may hold another's (aluminium bronze is a copper alloy, C1.1 Table 33).
const NEITHER: [&str; 4] = ["bronze", "brass", "copper", "titanium"];

/// The letters before the first digits of `word`, those digits, and the rest: "s", "355", "j2".
fn split(word: &str) -> (&str, &str, &str) {
    let (letters, more) = word.split_at(word.find(|c: char| c.is_ascii_digit()).unwrap_or(word.len()));
    let (digits, rest) = more.split_at(more.find(|c: char| !c.is_ascii_digit()).unwrap_or(more.len()));
    (letters, digits, rest)
}

/// The four digits after the point of an EN steel number, 1.4301.
fn steel_number(word: &str) -> Option<&str> {
    word.strip_prefix("1.").filter(|number| number.len() == 4 && number.chars().all(|c| c.is_ascii_digit()))
}

/// Whether `word`, after the word `before`, is a stainless steel: 1.4301, X5CrNi18-10, 304L as a grade of its own.
fn stainless_grade(before: &str, word: &str) -> bool {
    let (letters, digits, rest) = split(word);
    let own = match letters {
        "" => before.is_empty() || BEFORE_TYPE.contains(&before),
        "aisi" | "ss" | "sus" => true,
        _ => false,
    };
    steel_number(word).is_some_and(|number| number.starts_with('4'))
        || (letters == "x" && !digits.is_empty() && rest.starts_with("cr") && rest.contains("ni"))
        || (own && TYPES.contains(&digits) && rest.len() <= 2 && rest != "mm")
}

/// Whether `word`, after the word `before`, is another steel: 1.0038, S355J2, DC01, HX340LAD, 22MnB5, AISI 1008.
fn steel_grade(before: &str, word: &str) -> bool {
    let (letters, digits, rest) = split(word);
    steel_number(word).is_some_and(|number| !number.starts_with('4'))
        || match letters {
            // (S304 is no strength class)
            "s" | "hc" | "hx" | "dp" => matches!(digits.len(), 3 | 4) && !TYPES.contains(&digits),
            "dc" | "dd" | "dx" | "st" => digits.len() == 2,
            "" if digits.len() == 2 => rest.starts_with("mn") || rest.starts_with("cr"),
            "" => digits.len() == 4 && rest.is_empty() && matches!(before, "aisi" | "sae"),
            _ => false,
        }
}

/// Whether `word`, after the word `before`, is an aluminium alloy: 6082, AW 5083, AlMg3.
fn aluminium_grade(before: &str, word: &str) -> bool {
    let (letters, digits, _) = split(word);
    let told = BEFORE_ALLOY.contains(&before);
    let by_elements = word.strip_prefix("al").is_some_and(|rest| AFTER_AL.iter().any(|element| rest.starts_with(*element)));
    (digits.len() == 4 && (BEFORE_ALLOY.contains(&letters) || (letters.is_empty() && told)))
        || (letters.is_empty() && before.is_empty() && ALLOYS.contains(&digits))
        // (AlSi alone is a coat on steel: 22MnB5 AlSi)
        || (by_elements && (told || !digits.is_empty()))
}

/// C1.1 Table 15 (page 25), stainless steels: sheet thickness, minimum weld spacing, minimum contacting overlap, mm.
const TABLE_15: &[[f64; 3]] = &[
    [0.15, 7.9, 7.9],
    [0.20, 7.9, 7.9],
    [0.25, 7.9, 7.9],
    [0.30, 6.4, 6.4],
    [0.36, 6.4, 6.4],
    [0.41, 7.9, 6.4],
    [0.46, 7.9, 6.4],
    [0.53, 7.9, 7.9],
    [0.64, 11.1, 9.5],
    [0.78, 12.7, 9.5],
    [0.86, 14.3, 11.1],
    [1.02, 15.9, 11.1],
    [1.14, 17.5, 11.1],
    [1.27, 19.0, 12.7],
    [1.42, 22.2, 14.3],
    [1.57, 25.4, 15.9],
    [1.78, 28.6, 15.9],
    [1.98, 31.8, 17.5],
    [2.39, 34.9, 19.0],
    [2.77, 38.1, 20.6],
    [3.18, 50.8, 22.2],
];

/// C1.1 Table 10 (page 19), aluminium, its rows for commercial work: sheet thickness, minimum weld spacing, minimum
/// contacting overlap, minimum edge distance, mm. (At 3.18 the page gives a spacing of 38.1 mm beside 1.25 in, which
/// is 31.8 mm: the millimetres, as the row before asks 34.9.)
const TABLE_10: &[[f64; 4]] = &[
    [0.41, 12.7, 9.5, 4.8],
    [0.51, 12.7, 9.5, 4.8],
    [0.64, 15.9, 11.1, 5.6],
    [0.81, 15.9, 12.7, 6.4],
    [1.02, 19.0, 12.7, 6.4],
    [1.27, 19.0, 15.9, 7.9],
    [1.60, 25.4, 15.9, 7.9],
    [1.80, 28.6, 19.0, 9.5],
    [2.03, 28.6, 19.0, 9.5],
    [2.29, 31.8, 19.0, 11.1],
    [2.54, 34.9, 22.2, 11.1],
    [3.18, 38.1, 25.4, 12.7],
];

impl Metal {
    /// The metal a material's name says it is, by a word for it or a grade of its own; `Other`, which is not checked,
    /// where it tells none ("Q7") or two.
    pub fn named(material: &str) -> Self {
        let name = material.to_ascii_lowercase();
        // (a number keeps its point: 1.4301)
        let words: Vec<&str> =
            name.split(|c: char| !c.is_ascii_alphanumeric() && c != '.').map(|word| word.trim_matches('.')).filter(|word| !word.is_empty()).collect();
        let before = std::iter::once("").chain(words.iter().copied());
        let grades: Vec<(&str, &str)> = before.zip(words.iter().copied()).collect();
        let graded = |is: fn(&str, &str) -> bool| grades.iter().any(|(before, word)| is(before, word));
        let says = |of: &[&str]| of.iter().any(|one| name.contains(*one));

        // (310 MPa is a strength, not a grade)
        let stainless = says(&["stainless", "inox", "edelstahl"]) || (!says(&["mpa"]) && graded(stainless_grade));
        let steel = says(&["steel", "stahl"]);
        // (a steel sheet with a coat of another metal: DX53D aluminised)
        let coated = says(&["aluminis", "aluminiz"]) || (steel && name.contains("coated"));
        let found = [
            (Self::Stainless, stainless),
            // ("steel" is said of stainless steel too)
            (Self::Steel, graded(steel_grade) || (!stainless && (steel || coated))),
            (Self::Aluminium, (!coated && name.contains("alumin")) || graded(aluminium_grade)),
            (Self::Other, !coated && says(&NEITHER)),
        ];
        let mut told = found.into_iter().filter_map(|(metal, said)| said.then_some(metal));
        told.next().filter(|_| told.next().is_none()).unwrap_or(Self::Other)
    }

    /// What sheets of `metals` go by: the metal of all that have a material, steel where none has.
    pub(super) fn of_sheets(mut metals: impl Iterator<Item = Self>) -> Self {
        let Some(first) = metals.next() else { return Self::default() };
        if metals.all(|metal| metal == first) { first } else { Self::Other }
    }

    /// Whether the standard of an AWS document (`aws`) or an ISO one has no rule for it here.
    pub(super) fn has_no_rule(self, aws: bool) -> bool {
        match self {
            Self::Steel => false,
            Self::Stainless | Self::Aluminium => !aws,
            Self::Other => true,
        }
    }

    /// Its name in a notice.
    pub(super) fn word(self) -> &'static str {
        match self {
            Self::Steel => "steel",
            Self::Stainless => "stainless steel",
            Self::Aluminium => "aluminium",
            Self::Other => "other",
        }
    }

    /// The table of C1.1 for it.
    pub(super) fn table(self) -> &'static str {
        match self {
            Self::Steel | Self::Other => "AWS C1.1M/C1.1:2012 Table 1",
            Self::Stainless => "AWS C1.1M/C1.1:2012 Table 15",
            Self::Aluminium => "AWS C1.1M/C1.1:2012 Table 10, commercial",
        }
    }
}

/// The row of `table` at sheet thickness `t`, the first of each row, `None` outside it. Between two rows it is
/// interpolated, which C1.1 allows under Table 1 alone (note c): the others are read by [`larger_row`].
pub(super) fn row<const N: usize>(table: &[[f64; N]], t: f64) -> Option<[f64; N]> {
    table.windows(2).find_map(|rows| {
        let [low, high] = rows else { return None };
        let share = (t - low[0]) / (high[0] - low[0]);
        (t >= low[0] - ROUNDING && t <= high[0] + ROUNDING).then(|| std::array::from_fn(|i| low[i] + share * (high[i] - low[i])))
    })
}

/// The same with the larger of the two values between two rows: Tables 10 and 15 say nothing of the thicknesses
/// between their rows, and what they give are least values. (Not the thicker row: Table 15 asks 7.9 mm at 0.25 and 6.4
/// at 0.30.)
fn larger_row<const N: usize>(table: &[[f64; N]], t: f64) -> Option<[f64; N]> {
    table.iter().find(|at| (at[0] - t).abs() <= ROUNDING).copied().or_else(|| {
        table.windows(2).find_map(|rows| {
            let [low, high] = rows else { return None };
            (t > low[0] && t < high[0]).then(|| std::array::from_fn(|i| low[i].max(high[i])))
        })
    })
}

/// The least pitch, width of the flat and edge distance C1.1 asks at sheet thickness `t`, for each metal but steel it
/// has a table for. Of two sheets `t` is the thinner for aluminium too: "one lower than the heaviest" (Table 10,
/// note a). The 30 % more for three sheets stands under the tables for carbon steel, so it is not asked here.
pub(super) fn least(t: f64) -> Vec<(Metal, [Option<f64>; 3])> {
    let stainless = larger_row(TABLE_15, t).map(|[_, pitch, wide]| (Metal::Stainless, [Some(pitch), Some(wide), None]));
    let aluminium = larger_row(TABLE_10, t).map(|[_, pitch, wide, edge]| (Metal::Aluminium, [Some(pitch), Some(wide), Some(edge)]));
    stainless.into_iter().chain(aluminium).collect()
}

#[cfg(test)]
mod tests {
    use super::{Metal, least};

    /// C1.1 at 1.02 mm: Table 15 asks 15.9 and 11.1, Table 10 19.0, 12.7 and 6.4. Between two rows the larger value:
    /// stainless steel at 1.0 asks 15.9 (14.3 at 0.86, 15.9 at 1.02) and at 0.27 7.9 (7.9 at 0.25, 6.4 at 0.30),
    /// aluminium at 1.3 25.4 (19.0 at 1.27, 25.4 at 1.60). Neither table goes to 3.2 mm; at 0.3 there is no aluminium.
    #[test]
    fn stainless_steel_and_aluminium_have_their_own_tables_w47() {
        let near = |got: Option<f64>, want: f64| assert!(got.is_some_and(|got| (got - want).abs() < 1e-9), "{got:?}, not {want}");
        let of = least(1.02);
        let [(Metal::Stainless, [pitch, wide, None]), (Metal::Aluminium, [own_pitch, own_wide, own_edge])] = of[..] else { panic!("{of:?}") };
        for (got, want) in [(pitch, 15.9), (wide, 11.1), (own_pitch, 19.0), (own_wide, 12.7), (own_edge, 6.4)] {
            near(got, want);
        }
        near(least(1.0)[0].1[0], 15.9);
        near(least(0.27)[0].1[0], 7.9);
        near(least(1.3)[1].1[0], 25.4);
        assert!(least(3.2).is_empty());
        assert!(matches!(least(0.3)[..], [(Metal::Stainless, _)]));
    }

    #[test]
    fn a_material_s_name_tells_its_metal_w47() {
        use Metal::{Aluminium, Other, Stainless, Steel};
        for (name, metal) in [
            ("Steel", Steel),
            ("Stainless Steel", Stainless),
            ("Aluminum", Aluminium),
            ("Copper", Other),
            ("Nylon", Other),
            ("AISI 304L", Stainless),
            ("304 stainless", Stainless),
            ("SS316L", Stainless),
            ("1.4301", Stainless),
            ("X5CrNi18-10", Stainless),
            ("X2CrNiMo17-12-2 (1.4404)", Stainless),
            ("6061-T6", Aluminium),
            ("EN AW-6082", Aluminium),
            ("AW 5083-H111", Aluminium),
            ("AW5083", Aluminium),
            ("5754", Aluminium),
            ("AA 1100-H14", Aluminium),
            ("AlMg3", Aluminium),
            ("EN AW-AlMgSi", Aluminium),
            ("AlSi1MgMn", Aluminium),
            ("Aluminium coated steel", Steel),
            ("DX53D aluminised", Steel),
            ("22MnB5 AlSi", Steel),
            ("S235", Steel),
            ("S355 batch 304", Steel),
            ("S1100QL", Steel),
            ("DC01", Steel),
            ("HX340LAD", Steel),
            ("1.5754", Steel),
            ("1.0038 raw 1018", Steel),
            ("Aluminium bronze", Other),
            ("ASTM A302", Other),
            ("batch 304", Other),
            ("310 MPa", Other),
            ("S304", Other),
            ("Stainless clad S355", Other),
            ("X40CrMoV5-1", Other),
            ("1100", Other),
            ("Q7", Other),
        ] {
            assert_eq!(Metal::named(name), metal, "{name}");
        }
        let of = |metals: &[Metal]| Metal::of_sheets(metals.iter().copied());
        assert_eq!((of(&[]), of(&[Stainless; 2]), of(&[Stainless, Steel])), (Steel, Stainless, Other));
    }
}
