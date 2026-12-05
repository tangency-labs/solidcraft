import unittest

from optical_sobol_primary import DENOMINATOR, MASK, advance_primary_rng, sobol_primary

# Fixed scalar translation vectors checked against the exact production
# bit formulas. Not GPU capture receipts.
VECTORS = (
    ((0,0,0),(11599737,9091289,1192405134)),
    ((0,0,1),(2599989,2854179,1501063807)),
    ((9,0,2**31),(14067723,749551,2498666063)),
    ((MASK,MASK,MASK),(14381383,3857541,883746461)),
    ((13,106,7),(2297319,11843,3624192438)),
    ((37,0,5),(2787549,16691529,212030342)),
    ((37,1,5),(3837993,15566811,118561151)),
)


class IndependentSobolTests(unittest.TestCase):
    def test_exact_vectors_cover_low_high_and_wrapped_inputs(self):
        for args,want in VECTORS:
            with self.subTest(args=args):
                r = sobol_primary(*args)
                self.assertEqual((r.numerator_x,r.numerator_y,r.post_primary_rng),want)
                self.assertEqual(tuple(x*DENOMINATOR for x in r.offsets),want[:2])

    def test_each_axis_stratifies_initial_power_of_two(self):
        n = 128
        points = [sobol_primary(785,9354,k) for k in range(n)]
        for axis in (0,1):
            self.assertEqual({int(p.offsets[axis]*n) for p in points},set(range(n)))

    def test_subwindow_seed_address_matches_full_film(self):
        fw = 31
        window = (5,7,3,2)
        x,y,w,h = window
        full = {(a,b):sobol_primary(902,b*fw+a,51) for b in range(19) for a in range(fw)}
        for slot in range(w*h):
            px,py = slot%w+x,slot//w+y
            self.assertEqual(sobol_primary(902,py*fw+px,51),full[px,py])
            self.assertNotEqual(sobol_primary(902,slot,51),full[px,py])

    def test_transport_rng_matches_sequential_PCG_for_both_camera_modes(self):
        for pix in range(1,326,17):
            for seed in (0,9,MASK):
                for n in (0,1,MASK):
                    state = pix ^ seed ^ ((n*0x9e3779b9)&MASK)
                    for _ in range(2):
                        state = (state*747796405+2891336453)&MASK
                    self.assertEqual(advance_primary_rng(seed,pix,n),state)
                    self.assertEqual(sobol_primary(seed,pix,n).post_primary_rng,state)

    def test_malformed_unsigned_address_refuses(self):
        for args in ((True,0,0),(0,0,-1),(0,MASK+1,0),(0,0,0.)):
            with self.subTest(args=args), self.assertRaises(ValueError):
                sobol_primary(*args)
