//! What the check takes for granted and what it says nothing about, by what was worked out.

use crate::schema::shaft_and_bushing::LeftOpen;

/// What a call asked for and what came of it.
#[derive(Debug, Default)]
pub(super) struct Scope {
    pub shaft: bool,
    /// The shaft has sections.
    pub stepped: bool,
    /// Its deflection was worked out.
    pub deflected: bool,
    /// Some of it is pushed together along its axis.
    pub pushed_together: bool,
    pub bushing: bool,
    pub clearance: bool,
    /// The oil film was worked out.
    pub film: bool,
    pub bearings: bool,
}

impl Scope {
    /// What the formulas take for granted.
    pub(super) fn assumptions(&self) -> Vec<String> {
        let one = "The shaft is straight and elastic and has the same round section all along.";
        let stepped = "The shaft is straight and elastic and round; each section is as stiff as it would be alone, right up to the shoulders.";
        let lines = [
            (self.shaft, if self.stepped { stepped } else { one }),
            (self.shaft, "Each support holds at one point and lets the shaft tilt; each load acts at one point. Weight is not counted."),
            (self.shaft, "All loads act in one plane through the axis, and there are no others than those given."),
            (self.shaft, "The whole shaft carries the torque, wherever it goes in and out."),
            (self.shaft, "All loads are steady."),
            (
                self.deflected,
                "The deflection is that of a slender shaft: what shear adds on a short, thick one is left out, and so is the give of the supports.",
            ),
            (self.bushing, "The load spreads evenly over the bushing's diameter times its length."),
            (
                self.clearance,
                "The bushing and the shaft each have one temperature and grow freely; a housing that holds a pressed-in bushing makes the bore grow less, or shrink.",
            ),
            (
                self.film,
                "The film is that of a bushing no longer than half its diameter, full of oil of one viscosity, with a steady load, no tilt and smooth flow; the shaft turns and the bushing stands still. Beside a solution of the whole flow equation it comes out up to a fifth too thick, so a sixth is taken off.",
            ),
            (self.bearings, "A bearing's load and speed are steady, and it is mounted and lubricated as its supplier's rating supposes."),
        ];
        lines.iter().filter(|(on, _)| *on).map(|(_, line)| (*line).to_string()).collect()
    }

    /// What the check says nothing about.
    pub(super) fn open_questions(&self) -> Vec<LeftOpen> {
        let sliding = self.shaft || self.bushing;
        let film = if self.film {
            "the film is worked out for the viscosity and clearance given; the heat it makes, the supply of oil, its grooves and starting and stopping are not looked at"
        } else {
            "whether a film carries the load, and the friction and heat without one, are not looked at"
        };
        let life = if self.bearings {
            "the wear of a bushing and the life of the shaft are not worked out; a rolling bearing's rating life is what most of many bearings reach, not a promise for one"
        } else {
            "neither wear nor the life of a bearing is worked out; running hours only convert a number of revolutions"
        };
        let rows = [
            (sliding, "notch_effect", "shoulders, grooves, keyways, cross holes and press fits raise the stress; the plain section is counted"),
            (sliding, "fatigue", "a turning shaft bends to and fro with every turn; only the steady stress is worked out"),
            (sliding && !self.deflected, "deflection", "how far the shaft bends and tilts in its bearings is not worked out"),
            (sliding, "lubrication", film),
            (true, "life", life),
            (self.shaft, "transverse_shear", "the shear stress of the load across the shaft is left out; it matters on a short, thick one"),
            (self.shaft, "critical_speed", "whether the shaft swings at its speed is not looked at"),
            (
                self.pushed_together,
                "buckling",
                "a slender shaft that is pushed together along its axis can buckle, and bends more than worked out here",
            ),
            (self.bushing, "edge_pressure", "a bent or tilted shaft presses harder on the bushing's ends than the mean pressure"),
            (self.bushing, "pressure_times_speed", "pressure and sliding speed are each compared alone, not their product"),
            (
                self.bearings,
                "bearing_pairs",
                "angular contact and tapered roller bearings push each other along the shaft under a radial load alone; `axial` has to have that in it",
            ),
            (
                self.bearings,
                "bearing_limits",
                "the static rating, the least load a bearing needs, its speed limit and the life of its grease are not looked at",
            ),
        ];
        rows.iter().filter(|(on, ..)| *on).map(|(_, what, why)| LeftOpen { what: (*what).into(), why: (*why).into() }).collect()
    }
}
