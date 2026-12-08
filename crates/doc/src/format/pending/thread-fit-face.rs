//! A modelled Thread can set its face to the chosen thread's size however far off it the face is:
//! its `fit_face` is saved, and with it a 10 mm shaft threaded M8 is turned down to 8 mm and a
//! 14 mm shaft threaded 1/2-14 NPT grows to the pipe's 21.336 mm, instead of being refused as a
//! face its series gives another size. Older designs have no `fit_face`, so their threads keep
//! that refusal and rebuild as before. The last release warns that the design is newer, opens it,
//! and refuses such a thread on a face off its size, as it did before.
