//! Passes of a bead on walls that drift along the joint (W25): its section is another one from end to end.

use cad_geom::cell_pairs::paired_cells;
use cad_values::{Loop2, Plane, Region2};
use solidcraft_geom::PlaneGeom;
use solidcraft_kernel::{Body, KernelError, union_all};

use super::{Pass, PassRefusal, Result, Run, Section, turned_axes};
use crate::weld_contact::corner_to_corner;

/// How far apart the planar booleans' loop ends may lie and still close a loop (mm).
const LOOP_GAP: f64 = 1e-6;

/// A place along the frame's normal (mm from its origin) and the bead's section there.
pub(super) type Place = (f64, Vec<Region2>);

impl Section {
    /// The section of a bead that goes straight from each of `places` to the next: where it lies along
    /// `from`'s normal and its region there, in `from`'s coordinates. Laid out in `frame`, the same plane with
    /// its axes turned in it. `flat`: whether the walls it lies on are, so that its passes can follow them
    /// (one that twists or is round stands off a straight line between two of its points). `None` for no places.
    #[must_use]
    pub(crate) fn drifting(frame: &Plane, from: &Plane, places: &[(f64, Region2)], flat: bool) -> Option<Self> {
        let places: Vec<Place> = places.iter().map(|(at, region)| (*at, vec![turned_axes(region, from, frame)])).collect();
        let regions = places.first()?.1.clone();
        Some(Self { plane: *frame, regions, run: Run::Drifting { places, flat }, down: false })
    }

    /// The section at each of this drifting one's `places`, a flat one of its own there.
    pub(super) fn at_places(&self, places: &[Place]) -> Vec<(f64, Self)> {
        let flat = |(at, regions): &Place| Self {
            plane: self.plane.offset(*at),
            regions: regions.clone(),
            run: Run::Straight { from: 0.0, to: 0.0, trim: None },
            down: self.down,
        };
        places.iter().map(|place| (place.0, flat(place))).collect()
    }

    /// [`Section::size`] at the place where each is largest: a pass is no wider or thicker than allowed anywhere.
    pub(super) fn largest(&self, places: &[Place]) -> Result<(f64, f64, f64)> {
        let mut most = (0.0_f64, 0.0_f64, 0.0_f64);
        for (_, there) in self.at_places(places) {
            let (height, width, area) = there.size()?;
            most = (most.0.max(height), most.1.max(width), most.2.max(area));
        }
        Ok(most)
    }

    /// [`Section::half`] at each of the `places`.
    pub(super) fn halves(&self, places: &[Place], flat: bool, root: f64, up: bool) -> Result<Self> {
        let halved = |(at, there): (f64, Self)| -> Result<Place> { Ok((at, there.half(root, up)?.regions)) };
        let places = self.at_places(places).into_iter().map(halved).collect::<Result<Vec<Place>>>()?;
        let regions = places.first().map_or_else(Vec::new, |(_, regions)| regions.clone());
        Ok(Self { regions, run: Run::Drifting { places, flat }, down: !up, ..self.clone() })
    }

    /// The passes of this drifting section, laid out as `layout` at each of its `places`, each pass straight from
    /// its section at one place to its section at the next. A pass's side goes from the same curve to the same
    /// curve as the side of the pass or the wall beside it, so they fill the groove; the seam of two passes side by
    /// side to about 0.001 mm (0.008 where a gap opens from 1 to 8), as [`corner_to_corner`] says.
    ///
    /// # Errors
    /// [`not_followed`]'s where the walls are not `flat` or there is one place only, and where the passes have not
    /// the same corners at two places; else as [`Section::passes`]'s.
    pub(super) fn passes_along(&self, places: &[Place], flat: bool, parts: &[&Body], layout: &[u32]) -> Result<Vec<Pass>> {
        if !flat {
            return Err(not_followed());
        }
        let mut layers: Vec<usize> = Vec::new();
        let mut laid: Vec<Laid> = Vec::with_capacity(places.len());
        for (_, there) in self.at_places(places) {
            let cells = there.cells(parts, layout)?;
            layers = cells.iter().map(|(layer, _)| *layer).collect();
            laid.push((there.plane, cells.into_iter().map(|(_, regions)| regions).collect()));
        }
        let bodies = lofted(&laid)?.into_iter().zip(layers).enumerate();
        Ok(bodies.map(|(k, (body, layer))| Pass { layer, number: k + 1, body }).collect())
    }

    /// [`Section::body`] of this drifting section, whose `places` are in one piece each.
    pub(super) fn body_along(&self, places: &[Place]) -> Result<Body> {
        let laid: Vec<Laid> = self.at_places(places).into_iter().map(|(_, there)| (there.plane, vec![there.regions])).collect();
        lofted(&laid)?.pop().ok_or_else(not_followed)
    }
}

/// The plane of a place, and there the section of each pass.
type Laid = (Plane, Vec<Vec<Region2>>);

/// Why a drifting bead is drawn whole. (No [`super::PassRefusal::Invalid`], which refuses the weld where the user
/// gave the layout.)
fn not_followed() -> PassRefusal {
    KernelError::Failed("passes that do not lie on the groove's walls from end to end".to_owned()).into()
}

/// The body of each pass, from its section at one of the places `laid` to that at the next, every corner to the
/// same corner.
///
/// # Errors
/// [`not_followed`]'s for one place, a pass in pieces and passes that do not have the same corners at two places;
/// the kernel's.
fn lofted(laid: &[Laid]) -> Result<Vec<Body>> {
    let outlines = |passes: &[Vec<Region2>]| -> Option<Vec<Loop2>> {
        let whole = |pass: &Vec<Region2>| match pass.as_slice() {
            [one] if one.holes.is_empty() => Some(one.outer.clone()),
            _ => None,
        };
        passes.iter().map(whole).collect()
    };
    let passes = laid.first().filter(|_| laid.len() > 1).ok_or_else(not_followed)?.1.len();
    // each pass's two sections in every stretch from a place to the next
    let mut stretches: Vec<Vec<[(Plane, Region2); 2]>> = vec![Vec::new(); passes];
    for pair in laid.windows(2) {
        let [(here, one), (there, other)] = pair else { continue };
        let (one, other) = (outlines(one).ok_or_else(not_followed)?, outlines(other).ok_or_else(not_followed)?);
        for (pass, [a, b]) in stretches.iter_mut().zip(paired_cells(&one, &other, LOOP_GAP).ok_or_else(not_followed)?) {
            let region = |outer: Loop2| Region2 { outer, holes: Vec::new() };
            pass.push([(*here, region(a)), (*there, region(b))]);
        }
    }
    let body = |pass: &Vec<[(Plane, Region2); 2]>| -> Result<Body> {
        let pieces = pass.iter().map(|ends| corner_to_corner(ends)).collect::<solidcraft_kernel::Result<Vec<Body>>>()?;
        match pieces.as_slice() {
            [one] => Ok(one.clone()),
            _ => Ok(union_all(&pieces.iter().collect::<Vec<_>>())?),
        }
    };
    solidcraft_kernel::map_on_threads(&stretches, 16, body).into_iter().map(|made| -> Result<Body> { made.ok_or_else(not_followed)? }).collect()
}
