//! A Thread can set its face to the chosen thread's size however far off it the face is: its
//! `fit_face` is saved, and with it a 10 mm shaft threaded M8 is turned down to 8 mm and a 14 mm
//! shaft threaded 1/2-14 NPT grows to the pipe's 21.336 mm, instead of being refused as a face its
//! series gives another size; and a thread picked between two alike ends of its face starts from
//! the nearer one instead of being refused. Older designs have no `fit_face`, so their threads keep
//! both refusals and rebuild as before. The last release warns that the design is newer, opens it,
//! and refuses such a thread, as it did before.
