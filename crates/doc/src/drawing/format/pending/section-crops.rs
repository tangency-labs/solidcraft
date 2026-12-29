//! The drawing lists its cropped section views (`section_crops`), each by its id with the region of its
//! own plane it shows, a circle or a rectangle in model millimetres, and whether it draws that region's
//! outline round itself. Without the list each section shows all of itself, as before. The last release
//! warns about the newer drawing format, draws those sections whole and keeps the list when saving.
