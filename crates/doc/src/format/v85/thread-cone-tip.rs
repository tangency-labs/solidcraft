//! A Thread saves `cone_tip: true` when its chamfered ends (`tip`) are cut as a Chamfer of the
//! threaded rim cuts them, by the rim's cone, the same cut whichever of the two makes the chamfer.
//! Older designs need no transformation: their threads have no `cone_tip` and keep the ring they
//! cut their ends with, so their faces and the names saved on them stay as they were. The last
//! release warns about the newer format, opens the design and cuts every chamfered end with its
//! ring.
