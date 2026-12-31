//! An assembly saves `published`: the frames, planes, axes and bore diameters that components
//! offer to the assemblies they are placed in, and a joint's side saves in `published` the id of
//! the one it follows (#44937). An older design has neither, and its joints stay on the geometry
//! they were made on. The last release warns about the newer format number, opens what it can read
//! and keeps the rest: it reads a side that follows a reference as the fixed frame that the
//! reference had when the design was saved, so the parts stay where they were, and saving there
//! keeps both fields.
