//! A sketch link that projects a curve onto a face saves `wire_pieces` (`Link::wire_pieces`, #41363):
//! for each of its 3D curves, the numbers of the pieces of the projection it is made of. By them the
//! curves keep their ids when hidden pieces join two of them or a joined one comes apart. Older
//! designs need no step: a link without it gives its curves their ids by the places the curves in
//! sight had, so the curves after a joined one keep theirs. The last release warns about the newer
//! format number and ignores `wire_pieces`. It leaves the hidden pieces out and gives the ids in
//! order, so there a feature on a curve after a joined one can be on another of the link's curves
//! until the design is reopened here.
