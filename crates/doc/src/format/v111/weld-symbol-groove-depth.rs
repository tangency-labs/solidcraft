//! A weld symbol's side can save `groove_depth_mm`, how deep its groove is cut into the plates, in mm
//! (the depth of bevel), which AWS writes left of the groove weld size: 10(16). An older design has
//! none and needs no step: its symbols are drawn as before and save the same bytes. The last release
//! does not know the field: it opens such a design with the newer-file warning, leaves all its welds
//! out, and writes them back when it saves, unless welds were added there, which replace them and it
//! says so. Their places in the Browser's groups and order are not written back.
