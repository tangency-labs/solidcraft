import unittest

from optical_medium_chain import CLAIM, LEG, PENDING, RECEIPT, chain
from test_optical_transverse_gate import Pending, fixture_buffers


class OpticalChain(unittest.TestCase):
    def setUp(self):
        p, _, self.g = fixture_buffers()
        self.p = b"".join(PENDING.pack(*(*row[:2], index, *row[3:]))
                          for index, row in enumerate(PENDING.iter_unpack(p), 1))
        self.dist = [(row[:4], (0x41200000,) * 3 if index < 2 else None)
                     for index, row in enumerate(PENDING.iter_unpack(self.p))]
        self.s = (.012, .009, .006)

    def test_exact_crossing_and_exit_bind_next_medium_separately(self):
        a,b = chain(self.p,self.g,self.g,self.dist,self.s)
        self.assertEqual(len(a), 2 * LEG.size)
        hits = list(RECEIPT.iter_unpack(b))
        self.assertEqual((hits[0][-1],hits[1][-1]), (3,0))
        self.assertEqual((hits[0][6:8],hits[1][6:8]), ((4,20),(3,12)))

    def test_unmatched_gpu_readback_cannot_authorize(self):
        changed = bytearray(self.g)
        changed[0] = 2
        with self.assertRaisesRegex(ValueError, "unmatched"):
            chain(self.p,self.g,changed,self.dist,self.s)

    def test_even_matching_expected_does_not_override_retained_source(self):
        changed = CLAIM.pack(1,3,7,20) + self.g[CLAIM.size:]
        with self.assertRaisesRegex(ValueError, "retained medium or facet"):
            chain(self.p,changed,changed,self.dist,self.s)

    def test_unrepresentable_distance_skips_accept_and_refused_cannot_claim(self):
        missing = [(self.dist[0][0],None),*self.dist[1:]]
        self.assertEqual(len(chain(self.p,self.g,self.g,missing,self.s)[0]), LEG.size)
        missing[2] = (self.dist[2][0],self.dist[0][1])
        with self.assertRaisesRegex(ValueError, "refused route"):
            chain(self.p,self.g,self.g,missing,self.s)

    def test_duplicate_valid_identity_refuses(self):
        raw = PENDING.pack(*Pending.key,*Pending.source,*Pending.targets,*Pending.intervals)
        with self.assertRaisesRegex(ValueError, "duplicate"):
            chain(raw*2,self.g[:CLAIM.size]*2,self.g[:CLAIM.size]*2,[(Pending.key,self.dist[0][1])]*2,self.s)


    def test_distance_cannot_be_relabelled_between_valid_rays(self):
        swapped = [self.dist[1], self.dist[0], *self.dist[2:]]
        with self.assertRaisesRegex(ValueError, "different ray"):
            chain(self.p,self.g,self.g,swapped,self.s)
