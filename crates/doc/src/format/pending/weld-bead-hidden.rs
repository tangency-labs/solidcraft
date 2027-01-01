//! Save that lists the welds whose beads are hidden in the 3D view (#24180, W124): keys
//! `c0/welds/<weld id>` in `visibility.hidden_folders`, left out of the file while the list is
//! empty. Older designs have none, so every bead shows as before. The last release warns about the
//! newer format, draws those beads and keeps the keys when saving.
