//! The drawing lists the section views that show their cut faces alone, each by its id with where it
//! puts them: `revolved` into its parent view, or `removed` to a place of its own. Without the list
//! each section shows the whole part behind its cut, as before. SolidCraft 0.72.0 and 0.73.0 warn about
//! newer drawing data, draw those sections whole, and preserve the list when saving.
