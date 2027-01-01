//! The length units a STEP file can be written in.

/// The unit a written STEP file states its lengths in. The model is in millimetres; the writer
/// divides each length by [`LengthUnit::mm`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LengthUnit {
    /// The millimetre, what a file is written in unless asked otherwise.
    #[default]
    Millimetre,
    /// The centimetre.
    Centimetre,
    /// The metre.
    Metre,
    /// The inch, 25.4 mm exactly.
    Inch,
    /// The foot, 304.8 mm exactly.
    Foot,
}

impl LengthUnit {
    /// Every unit, in the order a list shows them.
    pub const ALL: [LengthUnit; 5] = [
        LengthUnit::Millimetre,
        LengthUnit::Centimetre,
        LengthUnit::Metre,
        LengthUnit::Inch,
        LengthUnit::Foot,
    ];

    /// The unit's length in millimetres.
    pub fn mm(self) -> f64 {
        match self {
            LengthUnit::Millimetre => 1.0,
            LengthUnit::Centimetre => 10.0,
            LengthUnit::Metre => 1000.0,
            LengthUnit::Inch => 25.4,
            LengthUnit::Foot => 304.8,
        }
    }

    /// The unit's symbol: `mm`, `cm`, `m`, `in` or `ft`.
    pub fn symbol(self) -> &'static str {
        match self {
            LengthUnit::Millimetre => "mm",
            LengthUnit::Centimetre => "cm",
            LengthUnit::Metre => "m",
            LengthUnit::Inch => "in",
            LengthUnit::Foot => "ft",
        }
    }

    /// The unit with this symbol, if it is one of these.
    pub fn from_symbol(symbol: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|unit| unit.symbol() == symbol)
    }
}
