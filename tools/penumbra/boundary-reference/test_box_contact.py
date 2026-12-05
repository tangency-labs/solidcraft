import random, unittest
from dataclasses import replace
from fractions import Fraction as Q
from boundary import Triangle, Unresolved, f32
from box_contact import certify_box, classify_pair, certify_bond

def mesh(lo,hi,owner=1,material='dielectric'):
    out=[]
    for i in range(3):
        j,k=(i+1)%3,(i+2)%3
        for side in (0,1):
            v=[]
            for e,f in ((0,0),(1,0),(1,1),(0,1)):
                p=list(lo)
                p[i]=(lo,hi)[side][i];p[j]=(lo,hi)[e][j];p[k]=(lo,hi)[f][k]
                v.append(tuple(p))
            if not side: v=v[::-1]
            for a,b,c in ((0,1,2),(0,2,3)):
                out.append(Triangle(len(out),owner,material,(v[a],v[b],v[c])))
    return out

def box(lo,hi,owner,material='dielectric',rev='r1'):
    return certify_box(mesh(lo,hi,owner,material),rev)

class ContactTests(unittest.TestCase):
    def setUp(self):
        self.a=box((0,0,0),(1,1,1),1)
        self.auth=frozenset({(1,'r1'),(2,'r1')})

    def test_partial_exact_face_requires_authority_and_strict_footprint(self):
        b=box((1,Q(1,3),0),(2,2,1),2,'opaque')
        c=classify_pair(self.a,b)
        self.assertEqual((c.kind,c.axis,c.a_positive),('face-touch',0,True))
        self.assertFalse(classify_pair(b,self.a).a_positive)
        cert=certify_bond(self.a,b,self.auth)
        self.assertTrue(cert.interior((1,Q(1,2),Q(1,3))))
        for p in ((1,Q(1,3),Q(1,3)),(1,1,Q(1,3)),(1+Q(1,2**90),Q(1,2),Q(1,3))):
            self.assertFalse(cert.interior(p))
        with self.assertRaisesRegex(Unresolved,'stale'):
            certify_bond(self.a,replace(b,revision='r2'),self.auth)

    def test_volume_even_subulp_is_not_contact(self):
        for thickness in (Q(1,2),Q(1,2**80)):
            b=box((1-thickness,0,0),(2,1,1),2,'opaque')
            self.assertEqual(classify_pair(self.a,b).kind,'volume-overlap')
            with self.assertRaisesRegex(Unresolved,'volume-overlap'):
                certify_bond(self.a,b,self.auth)
        self.assertEqual(f32(1-Q(1,2**80)),1.)

    def test_large_placement_separation_never_welds_two_distinct_solids(self):
        a=box((32768,0,0),(32769,1,1),1)
        b=box((32769+Q(1,2**75),0,0),(32770,1,1),2,'opaque')
        self.assertEqual(classify_pair(a,b).kind,'disjoint')
        with self.assertRaisesRegex(Unresolved,'disjoint'):
            certify_bond(a,b,self.auth)

    def test_line_and_point_are_not_face_contacts(self):
        for bounds,want in (((1,1,0),'edge-touch'),((1,1,1),'point-touch')):
            b=box(bounds,(2,2,2),2,'opaque')
            self.assertEqual(classify_pair(self.a,b).kind,want)
            with self.assertRaisesRegex(Unresolved,want):
                certify_bond(self.a,b,self.auth)

    def test_containment_and_straddling_opaque_are_both_volume_conflicts(self):
        for bounds in (((Q(1,3),)*3,(Q(2,3),)*3),((-1,-1,Q(1,2)),(2,2,2))):
            b=box(*bounds,2,'opaque')
            self.assertEqual(classify_pair(self.a,b).kind,'volume-overlap')
            self.assertTrue(b.inside((Q(1,2),Q(1,2),Q(3,5))))

    def test_mesh_certificate_is_not_aabb_occupancy_heuristic(self):
        m=mesh((0,0,0),(1,1,1))
        invalid=[
            m[:-1],
            [replace(m[1],primitive=m[0].primitive),*m[1:]],
            [replace(m[0],vertices=m[0].vertices[::-1]),*m[1:]],
            [replace(m[0],vertices=m[1].vertices),*m[1:]],
            [replace(m[0],owner=9),*m[1:]],
        ]
        for ts in invalid:
            with self.assertRaises(Unresolved): certify_box(ts,'r1')

    def test_480_exact_pairs_against_interval_overlap_dimensions(self):
        r=random.Random(49726)
        values=(-Q(1,2**70),0,Q(1,2**70),-1,1,2,3)
        for _ in range(480):
            lo=tuple(r.choice(values) for _ in range(3))
            hi=tuple(x+Q(r.randrange(1,18),13) for x in lo)
            c=box(lo,hi,2,'opaque')
            lengths=tuple(min(b,1)-max(a,0) for a,b in zip(lo,hi))
            exact='disjoint' if min(lengths)<0 else ('volume-overlap','face-touch','edge-touch','point-touch')[lengths.count(0)]
            ans,rev=classify_pair(self.a,c),classify_pair(c,self.a)
            self.assertEqual((ans.kind,rev.kind),(exact,exact))
            if exact=='face-touch': self.assertNotEqual(ans.a_positive,rev.a_positive)

if __name__=='__main__': unittest.main()
