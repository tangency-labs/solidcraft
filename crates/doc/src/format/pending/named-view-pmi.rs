//! A named view can keep which PMI it shows (`named_views[].pmi`): references to datums and frames by
//! id, and to dimensions by annotation plane and constraint. A view without the field keeps its
//! camera only, as every view of an older design does. Single PMI items can be hidden too, by keys
//! in `visibility.hidden_folders` (`c0/annotations/datums/5`, `c0/annotations/frames/7`,
//! `c0/annotations/dimensions/3/c4`); older designs have none. The last release warns, restores such a
//! view's camera, draws the single hidden items and keeps both fields through its saves; a view it
//! renames itself keeps the camera only.
