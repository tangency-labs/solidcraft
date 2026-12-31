//! The sketch of an annotation plane can save `pinned_places` (`{"items": [12], "dimensions": ["k3"]}`): the feature
//! control frames and datum features by id, and the dimensions by constraint id, that Arrange Annotations leaves
//! where they are (#44981). It says where a text may move and nothing about a tolerance, so it is no part of the
//! frame's or datum's record. Older designs have none and are written as before. The last release warns about the
//! newer format number, opens the design with its annotations, says that it doesn't read the field and keeps it
//! when it saves. (On the plane itself, where unknown fields are refused, the field would have hidden every
//! annotation of the design in that release.)
