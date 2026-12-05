"""Run: python3 optical_band_ownership_tests.py"""
from collections import Counter
import unittest

from optical_band_ownership import Window, audit_legacy_mapping, latch_path


class SpectralOwnership(unittest.TestCase):
    def test_one_hot_always_carries_same_matched_ior(self):
        # Distinct known test indices, no measured-material claim.
        indices=(1.48,1.52,1.56)
        tile=Window(7680,4320,256,128,256,128)
        for i in (0,1,255,256,4095,32767):
            counts=Counter()
            for ordinal in range(192,201):
                path=latch_path(tile,i,72,ordinal)
                counts[path.index]+=1
                self.assertEqual(path.incident_or_transmitted_ior(indices),indices[path.weight().index(3)])
            self.assertEqual(counts,{0:3,1:3,2:3})

    def test_tile_repacking_and_2x_sample_lattice_never_change_path(self):
        for scale in (1,2):
            w,h=7680*scale,4320*scale
            full=Window(w,h,0,0,w,h)
            for x,y,tw,th in ((0,0,256*scale,128*scale),(256*scale,128*scale,256*scale,128*scale),
                              (7424*scale,4224*scale,256*scale,96*scale)):
                tile=Window(w,h,x,y,tw,th)
                for local in (0,1,tw-1,tw,tw*th-1):
                    full_index=(y+local//tw)*w+x+local%tw
                    self.assertEqual(tile.global_index(local),full_index)
                    for ordinal in (0,1,2,63):
                        self.assertEqual(latch_path(tile,local,231,ordinal),latch_path(full,full_index,231,ordinal))

    def test_retained_local_vs_global_negative_control(self):
        # The first row at direct origin can look deceptively correct.
        one=Window(7680,4320,0,0,256,1)
        self.assertEqual(audit_legacy_mapping(one,231,0),0)
        tile=Window(7680,4320,256,128,256,128)
        bad=audit_legacy_mapping(tile,231,0)
        total=tile.tile_width*tile.tile_height
        self.assertGreater(bad,total*.62)
        self.assertLess(bad,total*.71)
        print(f"synthetic offset tile: {bad:,}/{total:,} wrong color/IOR pairings before ownership repair")

    def test_invalid_window_and_ior_fail_closed(self):
        with self.assertRaises(ValueError):
            latch_path(Window(64,48,32,40,32,10),0,1,0)
        with self.assertRaises(ValueError):
            latch_path(Window(1,1,0,0,1,1),1,1,0)
        with self.assertRaises(ValueError):
            latch_path(Window(1,1,0,0,1,1),0,1,0).incident_or_transmitted_ior([1,1,0])


if __name__=="__main__":
    unittest.main()
