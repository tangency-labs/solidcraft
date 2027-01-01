//! A reference to an edge (a dimension's, a note's, a balloon's or a centre mark's edge, a corner's
//! edges, a view's centre mark exclusions) can save an edge name longer than 512 bytes, up to the
//! longest name the model's names are read in (#24361). An edge is named after the faces on its
//! sides, and a split face's piece after the faces around it, up to 512 bytes, so the edges of such
//! a piece had names a drawing refused. Body and face names keep their 512 bytes. Older drawings
//! read as they are, with no upgrade step. The last release warns about the newer drawing format
//! and refuses a drawing with such a name as damaged; a design container keeps the unread drawing
//! when saved.
