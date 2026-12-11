//! A sketch's display options can carry `color`: red, green and blue from 0 to 255, the colour
//! the sketch was given (#18115). While the sketch is not being edited, its finished curves take
//! it in the view and its icon in the Timeline and Browser is drawn in it. It is saved only when
//! set. An older design has none, and its sketches keep the theme's colours, as they did. The
//! last release opens a design that has it with a warning about the newer format and keeps the
//! key, which it doesn't read, when it saves.
