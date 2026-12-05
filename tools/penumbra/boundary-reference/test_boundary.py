from fractions import Fraction as Q
import random,unittest
from boundary import *

def plane(x,id=1,owner=1,kind='dielectric',entry=True,bond=None):
    p=((x,0,0),(x,0,2),(x,2,0))
    return Triangle(id,owner,kind,p if entry else p[::-1],bond)

class BoundaryTests(unittest.TestCase):
    def setUp(self):
        self.ray=Ray((-10000,Q(1,4),Q(1,2)),(1,0,0))

    def test_distance_order_never_depends_on_a_float_travel_tie(self):
        x=f32(1)
        p,q=plane(x,id=8,owner=4,kind='opaque'),plane(f32(x+2**-23),id=7,owner=4,kind='opaque',entry=False)
        hs=[intersection(self.ray,t) for t in (p,q)]
        self.assertEqual(f32(float(hs[0].t)),f32(float(hs[1].t)))
        for seq in (hs,hs[::-1]):
            ev=classify(self.ray,seq)
            self.assertEqual(ev.hits[0].triangle.primitive,8)
            self.assertEqual(ev.kind,'opaque-reflection')

    def test_carry_origin_matches_exact_boundary_through_large_placement(self):
        # The dyadic low word puts the start just inside when the hi word alone
        # rounds onto the plane. No epsilon is spent through the medium.
        a=Q(32768)
        r=Ray.from_words((a,Q(1,4),Q(1,2)),(Q(1,2**28),0,0),(1,0,0))
        h=intersection(r,plane(a+Q(1,2**26),entry=False))
        self.assertEqual(h.t,Q(3,2**28))
        event=classify(r,[h],occupied=1)
        self.assertEqual(event.kind,'glass-exit')
        self.assertEqual(event.next_ray((-1,0,0)).origin[0],a+Q(1,2**26))

    def test_glass_entry_exit_media_both_directions(self):
        a,b=plane(0),plane(3,id=2,entry=False)
        entry=classify(self.ray,[intersection(self.ray,a),intersection(self.ray,b)])
        self.assertEqual((entry.kind,entry.medium_if_transmitted),('glass-entry',1))
        inside=entry.next_ray((1,0,0))
        out=classify(inside,[intersection(inside,b,t_min=0)],occupied=1)
        self.assertEqual((out.kind,out.medium_if_transmitted),('glass-exit',0))
        with self.assertRaisesRegex(Unresolved,'medium'):
            classify(inside,[intersection(inside,b)],occupied=2)

    def test_bond_is_one_event_only_when_topology_says_so(self):
        a,b=plane(3,owner=1,entry=False,bond=12),plane(3,id=2,owner=2,kind='opaque',bond=12)
        hs=[intersection(self.ray,t) for t in (a,b)]
        with self.assertRaisesRegex(Unresolved,'coincident'):
            classify(self.ray,hs,occupied=1)
        authority=frozenset({(12,frozenset({(1,'dielectric'),(2,'opaque')}))})
        ev=classify(self.ray,hs,occupied=1,certified_bonds=authority)
        self.assertEqual((ev.kind,ev.medium_if_transmitted),('bonded-reflection',1))
        with self.assertRaisesRegex(Unresolved,'coincident'):
            classify(self.ray,hs,occupied=0,certified_bonds=authority)

    def test_closer_third_object_is_never_reclassified_as_the_bond(self):
        p=plane(0,id=11,owner=7,kind='opaque')
        a,b=plane(3,owner=1,entry=False,bond=12),plane(3,id=2,owner=2,kind='opaque',bond=12)
        ev=classify(self.ray,[intersection(self.ray,t) for t in (b,p,a)])
        self.assertEqual(ev.hits[0].triangle.primitive,11)

    def test_coplanar_same_owner_seam_is_one_event(self):
        a=plane(0)
        b=Triangle(2,1,'dielectric',((0,2,2),(0,2,0),(0,0,2)))
        r=Ray((-5,1,1),(1,0,0))
        self.assertEqual(len(classify(r,[intersection(r,t) for t in (b,a)]).hits),2)

    def test_continue_without_suppressing_a_real_close_exit(self):
        a,b=plane(0),plane(Q(1,2**36),id=2,entry=False)
        event=classify(self.ray,[intersection(self.ray,a),intersection(self.ray,b)])
        continuation=event.next_ray((1,0,0))
        result=classify(continuation,[intersection(continuation,t) for t in (a,b)],
                        occupied=event.medium_if_transmitted,previous=event)
        self.assertEqual(result.hits[0].t,Q(1,2**36))
        self.assertEqual(result.kind,'glass-exit')
        with self.assertRaisesRegex(Unresolved,'origin'):
            classify(self.ray,[],previous=event)

    def test_exact_coplanar_trajectory_and_degeneracy_refuse(self):
        with self.assertRaisesRegex(Unresolved,'coplanar'):
            intersection(Ray((0,0,0),(0,1,0)),plane(0))
        with self.assertRaisesRegex(Unresolved,'degenerate'):
            Triangle(1,1,'dielectric',((0,0,0),(1,1,1),(2,2,2)))

    def test_contact_edge_is_not_silently_counted_twice(self):
        r=Ray((-1,0,0),(1,0,0))
        a,b=plane(3,owner=1,entry=False,bond=12),plane(3,id=2,owner=2,kind='opaque',bond=12)
        authority=frozenset({(12,frozenset({(1,'dielectric'),(2,'opaque')}))})
        with self.assertRaisesRegex(Unresolved,'coincident'):
            classify(r,[intersection(r,t) for t in (a,b)],occupied=1,certified_bonds=authority)

    def test_deterministic_near_parallel_intersections_against_constructed_truth(self):
        rng=random.Random(243)
        for k in range(500):
            shift=Q(rng.randrange(-40000,40000))
            x=shift+Q(rng.randrange(-1000,1000),2**20)
            t=Q(rng.randrange(1,100000),2**5)
            direction=(Q(1,2**rng.randrange(10,38)),Q(rng.randrange(-4,5),16),Q(rng.randrange(-4,5),32))
            point=(x,Q(rng.randrange(1,64),64),Q(rng.randrange(1,64),64))
            ray=Ray(sub(point,scale(direction,t)),direction)
            hit=intersection(ray,plane(x))
            self.assertEqual(hit.t,t)
            self.assertEqual(ray.at(hit.t),point)

if __name__=='__main__': unittest.main()
