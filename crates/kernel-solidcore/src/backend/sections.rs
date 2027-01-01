//! solidcore's blend sections ([`Sections`]): the solidcore-ops calls this crate's callers made
//! before the interface existed, their refusals' words kept whole.

use solidcore_ops::sweep::railed;
use solidcraft_kernel_api::sections::{BlendFrame, FramesRefused, Sections, TurnRefusal};

use super::Solidcore;

impl Sections for Solidcore {
    fn point_frames(&self, points: &[[f64; 3]], leave: [f64; 3], stations: usize, between: [f64; 2]) -> Result<Vec<BlendFrame>, FramesRefused> {
        let frames = railed::point_frames_between(points, leave, stations, between).map_err(|e| FramesRefused(e.to_string()))?;
        Ok(frames.into_iter().map(|f| BlendFrame { p: f.p, leave: f.leave, bend: f.bend, bend_change: f.bend_change }).collect())
    }

    fn open_section_turns(&self, ends: &[[[f64; 3]; 2]]) -> Result<Vec<bool>, TurnRefusal> {
        railed::open_section_turns(ends).map_err(|e| match e {
            solidcore_ops::Error::Unsupported(_) => TurnRefusal::Closed(e.to_string()),
            e => TurnRefusal::Refused(e.to_string()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_ops::sweep::railed;

    #[test]
    fn the_adapters_sections_carry_solidcores_words() {
        let pts = [[0.0, 0.0, 0.0], [5.0, 0.0, 0.0], [10.0, 2.0, 0.0]];
        let routed = Solidcore.point_frames(&pts, [0.0, 0.0, 1.0], 5, [0.0, 1.0]).unwrap();
        let direct = railed::point_frames(&pts, [0.0, 0.0, 1.0], 5).unwrap();
        assert_eq!(routed.len(), direct.len());
        for (r, d) in routed.iter().zip(&direct) {
            assert_eq!((r.p, r.leave, r.bend, r.bend_change), (d.p, d.leave, d.bend, d.bend_change));
        }
        let ends = [[[0.0, 0.0, 0.0], [10.0, 0.0, 0.0]], [[10.0, 0.0, 5.0], [0.0, 0.0, 5.0]]];
        assert_eq!(Solidcore.open_section_turns(&ends).unwrap(), railed::open_section_turns(&ends).unwrap());
        // a closed section is told apart, in solidcore's words
        let closed = [[[0.0, 0.0, 0.0], [0.0, 0.0, 0.0]], [[0.0, 0.0, 5.0], [10.0, 0.0, 5.0]]];
        let words = railed::open_section_turns(&closed).unwrap_err().to_string();
        assert_eq!(Solidcore.open_section_turns(&closed), Err(TurnRefusal::Closed(words)));
        // a refusal carries solidcore's words whole
        let words = railed::point_frames(&pts, [0.0, 0.0, 1.0], 0).unwrap_err().to_string();
        assert_eq!(Solidcore.point_frames(&pts, [0.0, 0.0, 1.0], 0, [0.0, 1.0]), Err(FramesRefused(words)));
    }
}
