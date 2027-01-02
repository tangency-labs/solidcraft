//! How much of a weld is tested beside looking at it, as BS EN 1090-2:2008+A1:2011 12.4.2.2 asks for the design's
//! execution class (#24180 W71). A suggestion: which row of its Table 24 a weld is in goes by its load and by where it
//! lies in the component, which the design does not hold, so the user picks the row.
use crate::weld::ExecutionClass;

/// Where every value here is read, with its edition.
pub const SOURCE: &str = "BS EN 1090-2:2008+A1:2011 12.4.2.2, Table 24";

/// The least total length of an inspection lot, and the least length inspected of the first 5 joints of a new WPS, mm.
pub const LEAST_LENGTH: f64 = 900.0;

/// A row of Table 24.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtentRow {
    /// Transverse butt or partial penetration weld in a butt joint in tension, utilisation U at least 0.5.
    ButtTensionHigh,
    /// The same, U under 0.5.
    ButtTensionLow,
    /// Transverse butt or partial penetration weld in a cruciform joint.
    ButtCruciform,
    /// The same in a T joint.
    ButtTee,
    /// Transverse fillet in tension or shear, throat a over 12 mm or thickest part t over 20 mm.
    FilletLarge,
    /// The same, a at most 12 mm and t at most 20 mm.
    FilletSmall,
    /// Full penetration longitudinal weld between the web and the top flange of a crane girder.
    CraneGirder,
    /// Another longitudinal weld, or one to a stiffener.
    Longitudinal,
}

impl ExtentRow {
    /// The rows a fillet weld can be in.
    pub const FILLET: &'static [Self] = &[Self::FilletLarge, Self::FilletSmall, Self::Longitudinal];

    /// The rows a butt weld can be in, `partial` one of partial penetration.
    pub const fn of_butt(partial: bool) -> &'static [Self] {
        if partial {
            &[Self::ButtTensionHigh, Self::ButtTensionLow, Self::ButtCruciform, Self::ButtTee, Self::Longitudinal]
        } else {
            &[Self::ButtTensionHigh, Self::ButtTensionLow, Self::ButtCruciform, Self::ButtTee, Self::CraneGirder, Self::Longitudinal]
        }
    }

    /// The extent in per cent of the length of the welds of one WPS together; none at EXC1, which has no column: no test
    /// is asked for there unless specified.
    pub fn percent(self, class: ExecutionClass) -> Option<f64> {
        let [exc2, exc3, exc4] = match self {
            Self::ButtTensionHigh | Self::ButtCruciform | Self::CraneGirder => [10.0, 20.0, 100.0],
            Self::ButtTensionLow => [0.0, 10.0, 50.0],
            Self::ButtTee => [5.0, 10.0, 50.0],
            Self::FilletLarge => [5.0, 10.0, 20.0],
            Self::FilletSmall | Self::Longitudinal => [0.0, 5.0, 10.0],
        };
        match class {
            ExecutionClass::Exc1 => None,
            ExecutionClass::Exc2 => Some(exc2),
            ExecutionClass::Exc3 => Some(exc3),
            ExecutionClass::Exc4 => Some(exc4),
        }
    }
}

/// The extent of the first 5 joints of a new WPS where the table says `percent`: double, 5 % at least and 100 % at most.
pub fn first_joints(percent: f64) -> f64 {
    (2.0 * percent).clamp(5.0, 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every cell of Table 24 as printed on page 91, and what 12.4.2.2 b) makes of them for a new WPS: 2 x 0 is raised
    /// to 5, 2 x 10 is 20, 2 x 100 is held at 100.
    #[test]
    fn the_extent_is_the_table_s_for_the_row_and_the_class_w71() {
        let table = [
            (ExtentRow::ButtTensionHigh, [10.0, 20.0, 100.0]),
            (ExtentRow::ButtTensionLow, [0.0, 10.0, 50.0]),
            (ExtentRow::ButtCruciform, [10.0, 20.0, 100.0]),
            (ExtentRow::ButtTee, [5.0, 10.0, 50.0]),
            (ExtentRow::FilletLarge, [5.0, 10.0, 20.0]),
            (ExtentRow::FilletSmall, [0.0, 5.0, 10.0]),
            (ExtentRow::CraneGirder, [10.0, 20.0, 100.0]),
            (ExtentRow::Longitudinal, [0.0, 5.0, 10.0]),
        ];
        for (row, [exc2, exc3, exc4]) in table {
            assert_eq!(ExecutionClass::ALL.map(|class| row.percent(class)), [None, Some(exc2), Some(exc3), Some(exc4)], "{row:?}");
        }
        assert_eq!([0.0, 10.0, 100.0].map(first_joints), [5.0, 20.0, 100.0]);
        assert!(!ExtentRow::of_butt(true).contains(&ExtentRow::CraneGirder), "that row is for full penetration");
    }
}
