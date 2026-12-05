import struct
import unittest

from run_native_inside_hop import exact_plane_ids,plane_key


def facet(vertices, material):
    words=[0.]*36
    for i,vector in enumerate(vertices):
        words[4*i:4*i+3]=vector
    words[3],words[16],words[35]=1.,1.,material
    return struct.pack("<36f",*words)


class InsideHopPacking(unittest.TestCase):
    def test_exact_plane_key_unifies_winding_and_disjoint_coplanar_facets(self):
        a,b,c=(0.,0.,1.),(1.,0.,1.),(0.,2.,1.)
        self.assertEqual(plane_key((a,b,c)),plane_key((c,b,a)))
        self.assertEqual(plane_key((a,b,c)),plane_key(((63,64,1),(65,66,1),(63,66,1))))
        self.assertNotEqual(plane_key((a,b,c)),plane_key((a,b,(0.,2.,1.+2.**-23))))
        with self.assertRaisesRegex(ValueError,"degenerate"):
            plane_key((a,b,b))

    def test_packing_changes_plane_token_only_and_not_opaque_brush(self):
        near=((0.,0.,1.),(1.,0.,1.),(0.,1.,1.))
        far=tuple((x,y,z-2.) for x,y,z in near)
        data=facet(near,1.52)+facet(far,0.)+facet(far,1.52)+facet(near[::-1],1.52)
        out=exact_plane_ids(data)
        self.assertEqual(tuple(struct.unpack_from("<f",out,64+i*144)[0] for i in range(4)),(1.,1.,2.,1.))
        self.assertEqual(out[:352],data[:352])
        self.assertEqual(out[356:],data[356:])
