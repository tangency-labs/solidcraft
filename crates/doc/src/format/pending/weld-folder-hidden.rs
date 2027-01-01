//! Save that every weld's beads are hidden in the 3D view (#24180): the key `c0/welds` in
//! `visibility.hidden_folders`, the Welds folder's own eye. Older designs have none, so every bead
//! shows as before. The last release warns about the newer format, draws the beads and keeps the
//! key when saving.
