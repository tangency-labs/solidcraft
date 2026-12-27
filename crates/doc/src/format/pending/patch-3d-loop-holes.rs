//! A Patch of planar 3D sketch loops also saves the curves of each loop's holes (`holes` in
//! `loops_3d`), and fails when a hole still drawn has left the loop instead of filling it
//! (#42298). Older designs have none saved and rebuild as before, until the patch is edited. The
//! last release warns about the newer format number, opens the design and fills a lost hole.
