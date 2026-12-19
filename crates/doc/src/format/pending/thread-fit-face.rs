//! A modelled Thread sets its face to the chosen thread's size however far off it is: its
//! `fit_face` is saved, and with it a 10 mm shaft threaded M8 is turned down to 8 mm and a 14 mm
//! shaft threaded 1/2-14 NPT grows to the pipe's 21.336 mm, instead of being refused as a face its
//! series gives another size. With no `from`, it starts at the end nearer its pick where the face
//! doesn't settle the end. Every modelled thread made or redefined now has it; a design saved before
//! has none and rebuilds as before. The last release warns that the design is newer, opens it, and
//! refuses such a thread, as it did before.
