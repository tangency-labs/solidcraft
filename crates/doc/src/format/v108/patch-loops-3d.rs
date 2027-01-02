//! A surface patch saves a closed 3D sketch loop that lies in no plane by its curves (#34059):
//! `spatial_loops` on `FeatureKind::Patch`, a list of loops, each the sorted ids of its curves, which
//! find the loop again however the sketch's 3D loops come to be numbered. `profiles_3d` still holds
//! the planar loops, by index. Older designs need no transformation: without the field the patch
//! reads as it always did, and an index in `profiles_3d` is still only ever a planar loop's. The
//! last release opens a design with this change with a warning about the newer format, finds no
//! region, 3D loop or edge in a patch of such loops alone and refuses that patch ("a patch needs a
//! sketch region, a 3D sketch loop, or a loop of edges"; one that also has planar loops builds
//! those only), and keeps the field it cannot read when saving.
