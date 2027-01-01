//! The limits of an ISO 286 fit class: how far the largest and the smallest permitted size lie from
//! the nominal size (`H7` at 60 mm is +0.03 / 0).
//!
//! The numbers come from public pages, each compared with at least one other page:
//! the grades from en.wikipedia.org/wiki/IT_Grade, the deviations to 500 mm from the textbook
//! tables at sciencedirect.com/topics/engineering/hole-basis, and those over 500 mm, `j` and `J`
//! from amesweb.info/fits-tolerances. The tests hold a second table, from calculatix.fr and
//! mikipulley.co.jp. Where a page has a misprint, the table has the value that the others agree on:
//! `n` over 80 to 120 mm and `k` over 180 to 250 mm are positive, `u` over 180 to 200 mm is 236,
//! `zc` over 315 to 355 mm is 1900, and `j5` and `j6` are -5 over 30 to 50 mm and -7 over 50 to 80 mm.

use crate::tolerance::fit_code;

/// How far the largest and the smallest permitted size lie from the nominal size, in mm, each with
/// its own sign: both are below zero for `g6`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Deviations {
    pub upper: f64,
    pub lower: f64,
}

/// Why a fit class has no limits here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NoLimits {
    #[error("this is not an ISO 286 fit class")]
    NotAClass,
    #[error("fit limits need a size over 0 and up to 3150 mm")]
    SizeOutside,
    #[error("this fit class has no limits at this size")]
    NotForThisSize,
    #[error("the limits of this fit class at this size are not in the table")]
    NotInTable,
}

/// The upper and lower deviation of the fit class `class` (`H7`, `g6`) at the nominal size `size_mm`.
pub fn fit_deviations(class: &str, size_mm: f64) -> Result<Deviations, NoLimits> {
    let code = fit_code(class).ok_or(NoLimits::NotAClass)?;
    if !size_mm.is_finite() || size_mm <= 0.0 {
        return Err(NoLimits::SizeOutside);
    }
    let step = step_of(size_mm, &MAIN_STEPS).ok_or(NoLimits::SizeOutside)?;
    let (letters, grade) = (code.letters.as_str(), code.grade);
    if up_to(size_mm, 1.0) && (grade >= 14 || matches!(letters, "a" | "b") || (code.hole && letters == "n" && grade >= 9)) {
        return Err(NoLimits::NotForThisSize);
    }
    // Everything below is in twentieths of a micrometre: half of the finest grade is a whole number.
    let half = tolerance(grade, step).ok_or(NoLimits::NotForThisSize)?;
    let whole = 2 * half;
    let (upper, lower) = if letters == "js" {
        (half, -half)
    } else {
        let nearest = if code.hole { hole(letters, grade, size_mm, step)? } else { shaft(letters, grade, size_mm)? };
        // `a` to `h` lie on the clearance side of the nominal size: the deviation nearest to it is a
        // hole's lower one and a shaft's upper one. From `j` on it is the other way round.
        if code.hole == clears(letters) { (nearest + whole, nearest) } else { (nearest, nearest - whole) }
    };
    let mm = |twentieths: i32| f64::from(twentieths) / 20_000.0;
    Ok(Deviations { upper: mm(upper), lower: mm(lower) })
}

/// Whether `letters` lie on the clearance side of the nominal size: `a` to `h`.
fn clears(letters: &str) -> bool {
    letters <= "h"
}

/// A hole's deviation nearest to the nominal size: the shaft's, mirrored, with the corrections that
/// give a hole and a shaft of neighbouring grades the same fit.
fn hole(letters: &str, grade: i32, size_mm: f64, step: usize) -> Result<i32, NoLimits> {
    // Over 3 and up to 500 mm.
    let corrected = (1..STEPS_TO_500).contains(&step);
    match (letters, grade) {
        ("j", _) => {
            let deviations = J_HOLES.iter().find(|(of, _)| *of == grade).map_or(&[][..], |(_, deviations)| *deviations);
            return read(size_mm, (&MAIN_STEPS, 0, deviations));
        }
        (_, ..3) if !clears(letters) => return Err(NoLimits::NotInTable),
        ("k", 9..) if step > 0 => return Err(NoLimits::NotForThisSize),
        ("n", 9..) if corrected => return Ok(0),
        // Printed as -9 beside the tables; the rule below would give -11.
        ("m", 6) if step == STEP_TO_315 => return Ok(-9 * MICROMETRE),
        _ => {}
    }
    let mirrored = -read(size_mm, row(letters, grade))?;
    let to_grade = if matches!(letters, "k" | "m" | "n") { 8 } else { 7 };
    if clears(letters) || !corrected || grade > to_grade {
        return Ok(mirrored);
    }
    let of = |grade| tolerance(grade, step).ok_or(NoLimits::NotForThisSize);
    Ok(mirrored + 2 * (of(grade)? - of(grade - 1)?))
}

/// A shaft's deviation nearest to the nominal size.
fn shaft(letters: &str, grade: i32, size_mm: f64) -> Result<i32, NoLimits> {
    if letters == "k" && !(4..=7).contains(&grade) {
        return Ok(0);
    }
    read(size_mm, row(letters, grade))
}

/// The size steps a row of deviations goes by, the step its first number is for, and its numbers in
/// whole micrometres.
type Row = (&'static [f64], usize, &'static [i32]);

/// A row's deviation at `size_mm`, in twentieths of a micrometre.
fn read(size_mm: f64, (steps, first, deviations): Row) -> Result<i32, NoLimits> {
    step_of(size_mm, steps)
        .and_then(|step| step.checked_sub(first))
        .and_then(|at| deviations.get(at))
        .map(|deviation| deviation * MICROMETRE)
        .ok_or(if up_to(size_mm, 500.0) { NoLimits::NotForThisSize } else { NoLimits::NotInTable })
}

/// Half of the tolerance of `grade`, in twentieths of a micrometre. Grades 01 and 0 end at 500 mm.
fn tolerance(grade: i32, step: usize) -> Option<i32> {
    let grade = usize::try_from(grade + 1).ok()?;
    GRADES.get(grade)?.get(step).copied()
}

/// The first of `steps` that `size_mm` isn't over.
fn step_of(size_mm: f64, steps: &[f64]) -> Option<usize> {
    steps.iter().position(|end| up_to(size_mm, *end))
}

/// Whether `size_mm` is at most `end`. A size within a millionth of a millimetre of a step's end is
/// that end: 30.000000000000004 is a rounded 30.
fn up_to(size_mm: f64, end: f64) -> bool {
    size_mm <= end + 1e-6
}

/// One micrometre in twentieths.
const MICROMETRE: i32 = 20;

/// The upper ends of the size steps, in mm. A step includes its upper end.
const MAIN_STEPS: [f64; 21] =
    [3.0, 6.0, 10.0, 18.0, 30.0, 50.0, 80.0, 120.0, 180.0, 250.0, 315.0, 400.0, 500.0, 630.0, 800.0, 1000.0, 1250.0, 1600.0, 2000.0, 2500.0, 3150.0];
/// How many of the main steps end at 500 mm or below.
const STEPS_TO_500: usize = 13;
/// The main step over 250 and up to 315 mm.
const STEP_TO_315: usize = 10;
/// The finer steps that some letters go by.
const FINE_STEPS: [f64; 41] = [
    3.0, 6.0, 10.0, 14.0, 18.0, 24.0, 30.0, 40.0, 50.0, 65.0, 80.0, 100.0, 120.0, 140.0, 160.0, 180.0, 200.0, 225.0, 250.0, 280.0, 315.0, 355.0,
    400.0, 450.0, 500.0, 560.0, 630.0, 710.0, 800.0, 900.0, 1000.0, 1120.0, 1250.0, 1400.0, 1600.0, 1800.0, 2000.0, 2240.0, 2500.0, 2800.0, 3150.0,
];

/// The tolerance of grades 01, 0 and 1 to 18 in each main step, in tenths of a micrometre: read as
/// twentieths, half of it.
const GRADES: &[&[i32]] = &[
    &[3, 4, 4, 5, 6, 6, 8, 10, 12, 20, 25, 30, 40],
    &[5, 6, 6, 8, 10, 10, 12, 15, 20, 30, 40, 50, 60],
    &[8, 10, 10, 12, 15, 15, 20, 25, 35, 45, 60, 70, 80, 90, 100, 110, 130, 150, 180, 220, 260],
    &[12, 15, 15, 20, 25, 25, 30, 40, 50, 70, 80, 90, 100, 110, 130, 150, 180, 210, 250, 300, 360],
    &[20, 25, 25, 30, 40, 40, 50, 60, 80, 100, 120, 130, 150, 160, 180, 210, 240, 290, 350, 410, 500],
    &[30, 40, 40, 50, 60, 70, 80, 100, 120, 140, 160, 180, 200, 220, 250, 280, 330, 390, 460, 550, 680],
    &[40, 50, 60, 80, 90, 110, 130, 150, 180, 200, 230, 250, 270, 320, 360, 400, 470, 550, 650, 780, 960],
    &[60, 80, 90, 110, 130, 160, 190, 220, 250, 290, 320, 360, 400, 440, 500, 560, 660, 780, 920, 1100, 1350],
    &[100, 120, 150, 180, 210, 250, 300, 350, 400, 460, 520, 570, 630, 700, 800, 900, 1050, 1250, 1500, 1750, 2100],
    &[140, 180, 220, 270, 330, 390, 460, 540, 630, 720, 810, 890, 970, 1100, 1250, 1400, 1650, 1950, 2300, 2800, 3300],
    &[250, 300, 360, 430, 520, 620, 740, 870, 1000, 1150, 1300, 1400, 1550, 1750, 2000, 2300, 2600, 3100, 3700, 4400, 5400],
    &[400, 480, 580, 700, 840, 1000, 1200, 1400, 1600, 1850, 2100, 2300, 2500, 2800, 3200, 3600, 4200, 5000, 6000, 7000, 8600],
    &[600, 750, 900, 1100, 1300, 1600, 1900, 2200, 2500, 2900, 3200, 3600, 4000, 4400, 5000, 5600, 6600, 7800, 9200, 11000, 13500],
    &[1000, 1200, 1500, 1800, 2100, 2500, 3000, 3500, 4000, 4600, 5200, 5700, 6300, 7000, 8000, 9000, 10500, 12500, 15000, 17500, 21000],
    &[1400, 1800, 2200, 2700, 3300, 3900, 4600, 5400, 6300, 7200, 8100, 8900, 9700, 11000, 12500, 14000, 16500, 19500, 23000, 28000, 33000],
    &[2500, 3000, 3600, 4300, 5200, 6200, 7400, 8700, 10000, 11500, 13000, 14000, 15500, 17500, 20000, 23000, 26000, 31000, 37000, 44000, 54000],
    &[4000, 4800, 5800, 7000, 8400, 10000, 12000, 14000, 16000, 18500, 21000, 23000, 25000, 28000, 32000, 36000, 42000, 50000, 60000, 70000, 86000],
    &[
        6000, 7500, 9000, 11000, 13000, 16000, 19000, 22000, 25000, 29000, 32000, 36000, 40000, 44000, 50000, 56000, 66000, 78000, 92000, 110000,
        135000,
    ],
    &[
        10000, 12000, 15000, 18000, 21000, 25000, 30000, 35000, 40000, 46000, 52000, 57000, 63000, 70000, 80000, 90000, 105000, 125000, 150000,
        175000, 210000,
    ],
    &[
        14000, 18000, 22000, 27000, 33000, 39000, 46000, 54000, 63000, 72000, 81000, 89000, 97000, 110000, 125000, 140000, 165000, 195000, 230000,
        280000, 330000,
    ],
];

/// The deviation nearest to the nominal size of `J6`, `J7` and `J8` to 500 mm, in micrometres.
const J_HOLES: &[(i32, &[i32])] = &[
    (6, &[2, 5, 5, 6, 8, 10, 13, 16, 18, 22, 25, 29, 33]),
    (7, &[4, 6, 8, 10, 12, 14, 18, 22, 26, 30, 36, 39, 43]),
    (8, &[6, 10, 12, 15, 20, 24, 28, 34, 41, 47, 55, 60, 66]),
];

/// The deviation nearest to the nominal size of a shaft: its upper one from `a` to `h`, else its
/// lower one.
fn row(letters: &str, grade: i32) -> Row {
    match letters {
        "a" => (
            &FINE_STEPS,
            0,
            &[
                -270, -270, -280, -290, -290, -300, -300, -310, -320, -340, -360, -380, -410, -460, -520, -580, -660, -740, -820, -920, -1050, -1200,
                -1350, -1500, -1650,
            ],
        ),
        "b" => (
            &FINE_STEPS,
            0,
            &[
                -140, -140, -150, -150, -150, -160, -160, -170, -180, -190, -200, -220, -240, -260, -280, -310, -340, -380, -420, -480, -540, -600,
                -680, -760, -840,
            ],
        ),
        "c" => (
            &FINE_STEPS,
            0,
            &[
                -60, -70, -80, -95, -95, -110, -110, -120, -130, -140, -150, -170, -180, -200, -210, -230, -240, -260, -280, -300, -330, -360, -400,
                -440, -480,
            ],
        ),
        "cd" => (&MAIN_STEPS, 0, &[-34, -46, -56]),
        "d" => (
            &MAIN_STEPS,
            0,
            &[-20, -30, -40, -50, -65, -80, -100, -120, -145, -170, -190, -210, -230, -260, -290, -320, -350, -390, -430, -480, -520],
        ),
        "e" => {
            (&MAIN_STEPS, 0, &[-14, -20, -25, -32, -40, -50, -60, -72, -85, -100, -110, -125, -135, -145, -160, -170, -195, -220, -240, -260, -290])
        }
        "ef" => (&MAIN_STEPS, 0, &[-10, -14, -18]),
        "f" => (&MAIN_STEPS, 0, &[-6, -10, -13, -16, -20, -25, -30, -36, -43, -50, -56, -62, -68, -76, -80, -86, -98, -110, -120, -130, -145]),
        "fg" => (&MAIN_STEPS, 0, &[-4, -6, -8]),
        "g" => (&MAIN_STEPS, 0, &[-2, -4, -5, -6, -7, -9, -10, -12, -14, -15, -17, -18, -20, -22, -24, -26, -28, -30, -32, -34, -38]),
        "h" => (&MAIN_STEPS, 0, &[0; 21]),
        "j" => match grade {
            5 | 6 => (&MAIN_STEPS, 0, &[-2, -2, -2, -3, -4, -5, -7, -9, -11, -13, -16, -18, -20]),
            7 => (&MAIN_STEPS, 0, &[-4, -4, -5, -6, -8, -10, -12, -15, -18, -21, -26, -28, -32]),
            8 => (&MAIN_STEPS, 0, &[-6]),
            _ => (&MAIN_STEPS, 0, &[]),
        },
        "k" => (&MAIN_STEPS, 0, &[0, 1, 1, 1, 2, 2, 2, 3, 3, 4, 4, 4, 5, 0, 0, 0, 0, 0, 0, 0, 0]),
        "m" => (&MAIN_STEPS, 0, &[2, 4, 6, 7, 8, 9, 11, 13, 15, 17, 20, 21, 23, 26, 30, 34, 40, 48, 58, 68, 76]),
        "n" => (&MAIN_STEPS, 0, &[4, 8, 10, 12, 15, 17, 20, 23, 27, 31, 34, 37, 40, 44, 50, 56, 66, 78, 92, 110, 135]),
        "p" => (&MAIN_STEPS, 0, &[6, 12, 15, 18, 22, 26, 32, 37, 43, 50, 56, 62, 68, 78, 88, 100, 120, 140, 170, 195, 240]),
        "r" => (
            &FINE_STEPS,
            0,
            &[
                10, 15, 19, 23, 23, 28, 28, 34, 34, 41, 43, 51, 54, 63, 65, 68, 77, 80, 84, 94, 98, 108, 114, 126, 132, 150, 155, 175, 185, 210, 220,
                250, 260, 300, 330, 370, 400, 440, 460, 550, 580,
            ],
        ),
        "s" => (
            &FINE_STEPS,
            0,
            &[
                14, 19, 23, 28, 28, 35, 35, 43, 43, 53, 59, 71, 79, 92, 100, 108, 122, 130, 140, 158, 170, 190, 208, 232, 252, 280, 310, 340, 380,
                430, 470, 520, 580, 640, 720, 820, 920, 1000, 1100, 1250, 1400,
            ],
        ),
        "t" => (
            &FINE_STEPS,
            6,
            &[
                41, 48, 54, 66, 75, 91, 104, 122, 134, 146, 166, 180, 196, 218, 240, 268, 294, 330, 360, 400, 450, 500, 560, 620, 680, 780, 840, 960,
                1050, 1200, 1350, 1500, 1650, 1900, 2100,
            ],
        ),
        "u" => (
            &FINE_STEPS,
            0,
            &[
                18, 23, 28, 33, 33, 41, 48, 60, 70, 87, 102, 124, 144, 170, 190, 210, 236, 258, 284, 315, 350, 390, 435, 490, 540, 600, 660, 740,
                840, 940, 1050, 1150, 1300, 1450, 1600, 1850, 2000, 2300, 2500, 2900, 3200,
            ],
        ),
        "v" => (&FINE_STEPS, 4, &[39, 47, 55, 68, 81, 102, 120, 146, 172, 202, 228, 252, 284, 310, 340, 385, 425, 475, 530, 595, 660]),
        "x" => {
            (&FINE_STEPS, 0, &[20, 28, 34, 40, 45, 54, 64, 80, 97, 122, 146, 178, 210, 248, 280, 310, 350, 385, 425, 475, 525, 590, 660, 740, 820])
        }
        "y" => (&FINE_STEPS, 5, &[63, 75, 94, 114, 144, 174, 214, 254, 300, 340, 380, 425, 470, 520, 580, 650, 730, 820, 920, 1000]),
        "z" => (
            &FINE_STEPS,
            0,
            &[26, 35, 42, 50, 60, 73, 88, 112, 136, 172, 210, 258, 310, 365, 415, 465, 520, 575, 640, 710, 790, 900, 1000, 1100, 1250],
        ),
        "za" => (
            &FINE_STEPS,
            0,
            &[32, 42, 52, 64, 77, 98, 118, 148, 180, 226, 274, 335, 400, 470, 535, 600, 670, 740, 820, 920, 1000, 1150, 1300, 1450, 1600],
        ),
        "zb" => (
            &FINE_STEPS,
            0,
            &[40, 50, 67, 90, 108, 136, 160, 200, 242, 300, 360, 445, 525, 620, 700, 780, 880, 960, 1050, 1200, 1300, 1500, 1650, 1850, 2100],
        ),
        "zc" => (
            &FINE_STEPS,
            0,
            &[60, 80, 97, 130, 150, 188, 218, 274, 325, 405, 480, 585, 690, 800, 900, 1000, 1150, 1250, 1350, 1550, 1700, 1900, 2100, 2400, 2600],
        ),
        _ => (&MAIN_STEPS, 0, &[]),
    }
}
