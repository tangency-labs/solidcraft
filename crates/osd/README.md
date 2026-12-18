# SprutCAM OSD

This application crate interprets the OSD 2.00 draw stream. It owns the preamble,
opcodes, byte and element limits, placement of records, and how the recovered
geometry is described in a SolidCraft document. It also writes intermediate
STEP where the document importer needs a STEP representation of recovered faces.

The adjacent `solidcraft-io` crate opens and saves documents and writes the OSD
stream. Both use the kernel's format-independent faceted geometry operations
(mesh repair, analytic feature recognition and planar boundary extraction).
Those operations consume geometric values, not OSD records; they do not depend
on the document schema or generate STEP or JSON.
