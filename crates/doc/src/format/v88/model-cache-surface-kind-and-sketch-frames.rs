//! A design's model cache keeps two more things about each body: that a surface operation made it
//! a surface body even though its shells close (`sheet`, #21969), and the frame a sketch on each of
//! its faces is drawn in where what built it gives one (`sketch_frames`: a sheet panel's is the flat
//! pattern's, #7990). A cache saved before this has neither: opened with it, a closed surface reads
//! as a solid and a sketch on a panel face is drawn in the model's frame, until the design is
//! evaluated again; the next save writes them. The last release ignores the records it does not
//! know.
