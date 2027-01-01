//! Not upstream: an inside edge whose two faces' insets part, closed with a round
//! (solidcraft#39735).
//!
//! Upstream: none (solidcore-native).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`OffsetExecutive::find_parted_edges`] | none |
//!
//! **The event.** Two faces F and G meet along an inside edge E (the material fills more than half
//! a turn round it). Inset by the wall `d`, their surfaces move apart from E into the material, and
//! the mitre runs both on past E's image until they cross. From some wall on they cross no more: a
//! pipe that reaches a depth `h` into the side of a disc has the inside of its near wall clear of
//! the inside of the disc's rim from `d = h / 2`, where the two touch. The cavity is one through
//! the opening between the two edges there, but its boundary has no sharp corner.
//!
//! **The edge's offset.** Every point of the cavity is `d` or more from E. So the cavity ends there
//! on the tube of radius `d` about E, between the images of E on the two insets, `E + d n_F` and
//! `E + d n_G`, where the tube is tangent to them: the round the offset without extended edges
//! builds at every such edge (`edgeuse_offset`). F's and G's insets end on those rails, which run
//! on to the neighbours' offsets as a tangent edge's offset does.

use super::edgeuse::{insets_part, CapNotifications};
use super::p1::OffsetExecutive;
use super::p2::OffsetNotifications;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::topology::edgeuse::p1 as eu;
use crate::topology::{edge, Brep};

impl OffsetExecutive {
    /// Fills `parted_edges` with the edges of `original` whose two faces' insets part
    /// (`OffsetGeometryCreation::insets_part`), where the kernel is told to close those with a
    /// round ([`solidcore_kernel::kernel::PartedEdges`]).
    ///
    /// # Errors
    ///
    /// Those of the topology queries and of the test.
    pub(super) fn find_parted_edges(
        &mut self,
        kernel: &Kernel,
        original: &mut Brep,
        notifications: &mut OffsetNotifications<'_>,
    ) -> Result<()> {
        if !kernel.parted_edges.rounded() || !self.inset() || !self.extend_convex_edges() {
            return Ok(());
        }
        for e in original.edge_list().to_vec() {
            let uses = edge::edgeuses(original, e, None, None)?;
            for u in uses {
                let Some(radial) = eu::radial(original, u)? else {
                    continue;
                };
                let (Some(off), Some(other)) =
                    (self.offset_edgeuse(u), self.offset_edgeuse(radial))
                else {
                    continue;
                };
                if radial == u {
                    continue;
                }
                let Some(mut offset) = self.take_offset_brep() else {
                    return Ok(());
                };
                let parts = insets_part(
                    kernel,
                    self,
                    original,
                    &mut offset,
                    [u, radial],
                    [off, other],
                    CapNotifications {
                        records: &mut *notifications.records,
                        attributes: &mut *notifications.attributes,
                        context: None,
                        original_key_of: notifications.original_key_of,
                        offset_key_of: notifications.result_key_of,
                    },
                );
                self.set_offset_brep(offset);
                if parts? {
                    self.parted_edges.insert(e);
                }
                break;
            }
        }
        Ok(())
    }
}
