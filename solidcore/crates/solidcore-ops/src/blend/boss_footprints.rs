//! The bosses standing on a face, by their footprints: what an application closes in a face's
//! outline before it keeps a concave round's material over that outline ([`super::carry_on`]).
//! A round that covers a boss runs on above it, over the inner loop the boss leaves in the face.

use solidcore::blend::fillet_solver::p5::is_concave_edge;
use solidcore::topology::{edge, face, loopuse, FaceId};

use crate::body::Body;
use crate::session::with_body;
use crate::{Error, Order, Result};

/// The most faces of a boss followed from its foot: one of more is not taken for a boss.
const MOST_FACES: usize = 64;

impl Body {
    /// A point on the rim of each boss standing on record face `face`, the loop holding record
    /// edge `but` left out. A boss here is an inner loop of the face whose edges are all concave,
    /// where every face reached from them without crossing `face` has one loop. So a hole or a
    /// pocket, whose rim is convex, is none, and neither is a tube or a boss with a hole in it,
    /// which a face of two loops tells.
    ///
    /// # Errors
    /// [`Error::Argument`] for an index past the faces or edges; the kernel's error.
    pub fn boss_footprints(&self, order: &Order, face: usize, but: usize) -> Result<Vec<[f64; 3]>> {
        let support = *order.faces.get(face).ok_or(Error::Argument)?;
        let but = *order.edges.get(but).ok_or(Error::Argument)?;
        with_body("boss_footprints", self, |k, b| {
            let mut found = Vec::new();
            for l in face::p2::loops(b, support, false, None)?
                .into_iter()
                .skip(1)
            {
                let rim: Vec<_> = loopuse::loop_edges(b, l)?.into_iter().flatten().collect();
                if rim.contains(&but) {
                    continue;
                }
                let mut concave = !rim.is_empty();
                for &e in &rim {
                    concave = concave && is_concave_edge(k, b, e)?;
                }
                if !concave {
                    continue;
                }
                let mut faces: Vec<FaceId> = Vec::new();
                for &e in &rim {
                    for f in edge::faces(b, e, None)? {
                        if f != support && !faces.contains(&f) {
                            faces.push(f);
                        }
                    }
                }
                let mut next = 0;
                let mut plain = true;
                while let Some(&f) = faces.get(next) {
                    next += 1;
                    if faces.len() > MOST_FACES || face::p2::loops(b, f, false, None)?.len() != 1 {
                        plain = false;
                        break;
                    }
                    for e in face::p4::edges(b, f, None, false, None)? {
                        for other in edge::faces(b, e, None)? {
                            if other != support && !faces.contains(&other) {
                                faces.push(other);
                            }
                        }
                    }
                }
                let Some(&e) = rim.first() else {
                    continue;
                };
                if !plain {
                    continue;
                }
                let t = b.edge(e)?.interval.evaluate(0.5);
                let Some(curve) = b.edge(e)?.curve.as_ref() else {
                    continue;
                };
                let p = curve.evaluate_point(k, t)?;
                found.push([p.x, p.y, p.z]);
            }
            Ok(Ok(found))
        })?
    }
}
