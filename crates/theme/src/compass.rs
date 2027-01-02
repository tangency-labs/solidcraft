//! The colours a view navigator's axes are drawn in: the model space's, or those that read on a sheet.
use super::{Color32, Tokens, composite, readable_ink_at};

/// The axis colours of one navigator, X, Y and Z in order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompassInks {
    /// The shafts and lettered ends of the positive axes.
    pub axes: [Color32; 3],
    /// Dimmed: the negative axes, and a shaft that points away from the viewer.
    pub dimmed: [Color32; 3],
    /// An end's letter, and the whole end under the pointer.
    pub tip: Color32,
    /// The end under the pointer keeps a ring in its axis colour, because `tip` is close to the ground.
    pub ringed: bool,
    /// The dot where the axes meet, and the ring round it.
    pub origin: [Color32; 2],
}

impl CompassInks {
    /// The model space's, on the navigator's own circle.
    pub fn of(t: &Tokens) -> CompassInks {
        CompassInks {
            axes: t.axes(),
            dimmed: t.axes().map(dimmed),
            tip: t.on_accent,
            ringed: t.panel.r() > 128,
            origin: [t.text.gamma_multiply(0.9), t.panel],
        }
    }

    /// On a sheet of `paper` with `ink`, whatever the theme is: each axis moves toward the ink until it
    /// reads. A lettered end needs 4.5:1, a dimmed axis has no text and needs 3:1.
    pub fn on_sheet(t: &Tokens, (paper, ink): (Color32, Color32)) -> CompassInks {
        let read = |colour: Color32, least: f64| readable_ink_at(composite(colour, paper), ink, &[paper], least);
        CompassInks {
            axes: t.axes().map(|axis| read(axis, 4.5)),
            dimmed: t.axes().map(|axis| read(dimmed(axis), 3.0)),
            tip: paper,
            ringed: true,
            origin: [ink, paper],
        }
    }
}

fn dimmed(axis: Color32) -> Color32 {
    axis.gamma_multiply(0.55)
}
