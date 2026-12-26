//! A feature lists the names it still has from before format 52 of the caps of two-sided extrudes
//! (`old_cap_names`, #37119). Where both ends of such an extrude lie on one side of its sketch, builds
//! before format 52 gave both caps one name, `F2:top` or `F2:bottom`, and told them apart by a number
//! or by the faces around them. The list is made when a design from then is read, and each name is
//! given as today once the design is evaluated, so a design saves it only for a name that could not
//! be: one on a feature that fails, is suppressed or lies after the history marker. Those are read the
//! old way until they can be given as today. Later designs have no such names, so no step is needed;
//! one of them that still holds a name from before format 52 is read as the builds since then read it.
//! The last release opens a design with the list with a warning about the newer format, reads the
//! names in it as today's, as it did before, and saves the list back as it came.
