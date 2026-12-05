from dataclasses import replace
from fractions import Fraction as Q
from math import prod
import random,unittest
from boundary import Ray, Unresolved, classify, cross, dot, intersection
from box_partition import partition
from test_box_contact import box

def authority(g,m): return ((g.owner,g.revision),(m.owner,m.revision),'opaque-priority')
def volume(s): return prod(y-x for x,y in zip(s.lo,s.hi))

class PartitionTests(unittest.TestCase):
    def setUp(self):
        self.g=box((0,0,0),(2,2,2),1)
        self.m=box((1,Q(1,2),Q(1,2)),(3,Q(3,2),Q(3,2)),2,'opaque')

    def test_material_ownership_volume_and_cut_provenance(self):
        out=partition(self.g,self.m,authority(self.g,self.m))
        self.assertEqual(dict(out.volumes),{1:7,2:2})
        cut=[p for p in out.patches if p.provenance=='partition-interface']
        self.assertEqual(len(cut),5)
        self.assertTrue(all(p.owner==1 and p.neighbor==2 for p in cut))
        self.assertEqual(out,partition(self.g,self.m,authority(self.g,self.m)))

    def test_native_contact_oracle_accepts_conforming_face_not_unclipped_original(self):
        r=Ray((Q(1,4),Q(2,3),Q(4,5)),(1,0,0))
        out=partition(self.g,self.m,authority(self.g,self.m))
        hits=[h for t in out.triangles() if (h:=intersection(r,t))]
        equal=[h for h in hits if h.t==Q(3,4)]
        self.assertEqual({h.triangle.owner for h in equal},{1,2})
        ids={h.triangle.bonded_support for h in equal}
        self.assertEqual(len(ids),1)
        grant=frozenset({(next(iter(ids)),frozenset({(1,'dielectric'),(2,'opaque')}))})
        ev=classify(r,hits,occupied=1,certified_bonds=grant)
        self.assertEqual(ev.kind,'bonded-reflection')
        self.assertEqual(ev.medium_if_transmitted,1)
        with self.assertRaisesRegex(Unresolved,'contact certificate'):
            classify(r,hits,occupied=1)

    def test_reject_stale_priority_and_deleting_visible_occurrence(self):
        with self.assertRaisesRegex(Unresolved,'stale'):
            partition(self.g,replace(self.m,revision='updated'),authority(self.g,self.m))
        cover=box((-1,-1,-1),(4,4,4),2,'opaque')
        with self.assertRaisesRegex(Unresolved,'remove an authored'):
            partition(self.g,cover,authority(self.g,cover))

    def test_cavity_and_separate_fragments_have_closed_windings(self):
        for s,e,want in (((Q(1,2),)*3,(Q(3,2),)*3,7),
                         ((Q(1,2),-1,-1),(Q(3,2),3,3),4)):
            m=box(s,e,2,'opaque')
            p=partition(self.g,m,authority(self.g,m))
            self.assertEqual(dict(p.volumes)[1],want)

    def test_270_partition_mesh_volumes_and_contact_pairing(self):
        rng=random.Random(784512)
        for i in range(270):
            lo=tuple(Q(rng.randrange(-7,7),7) for _ in range(3))
            hi=tuple(x+Q(rng.randrange(1,20),9) for x in lo)
            g=box((0,0,0),(1,1,1),1)
            m=box(lo,hi,2,'opaque')
            overlap=prod(max(Q(0),min(h,1)-max(l,0)) for l,h in zip(lo,hi))
            if overlap==1: continue
            p=partition(g,m,authority(g,m))
            signed={1:Q(0),2:Q(0)}
            for t in p.triangles():
                a,b,c=t.vertices
                signed[t.owner]+=dot(a,cross(b,c))/6
            self.assertEqual(signed,{1:volume(g)-overlap,2:volume(m)},i)
            self.assertEqual(signed,dict(p.volumes))
            self.assertTrue(all(p0.neighbor is not None for p0 in p.patches if p0.provenance!='authored-plane'))

if __name__=='__main__': unittest.main()
