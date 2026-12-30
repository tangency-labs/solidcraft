//! A Patch of planar 3D sketch loops saves the curves of each loop (`loops_3d`) beside its index
//! (`profiles_3d`), and finds the loop by them, so deleting another loop of the sketch no longer
//! moves the patch to a different one (#36913). It also saves how far the sketch's curves were
//! numbered then, to know a side drawn again from a neighbour's. Older designs have no curves saved: their patches
//! go by the index, as before, until the patch is edited. The last release warns about the newer
//! format number, opens the design, goes by the index and keeps the curves when it saves.
