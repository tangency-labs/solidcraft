"""Closed-form and finite-difference checks for finite delta optics."""
import math
import unittest
import numpy as np

from optical_delta_connection import UnresolvedConnection, connect, incident_point_weight


def face(z,slope=(0.,0.),reverse=False):
    a,b,c=tuple((x,y,z+slope[0]*x+slope[1]*y)
                for x,y in ((-10.,-9.),(10.,-9.),(0.,11.)))
    return (a,c,b) if reverse else (a,b,c)


def basis(normal):
    # Independent screen basis for centered finite differences.
    u=np.cross(normal,(0.,1.,0.))
    u/=np.linalg.norm(u)
    return u,np.cross(normal,u)


class DeltaConnectionTest(unittest.TestCase):
    def test_normal_incidence_closed_form_and_beer(self):
        a,b=(0.,0.,-7.),(0.,0.,9.)
        eta=1.54
        c=connect(a,b,face(-2.,reverse=True),face(2.),eta)
        self.assertAlmostEqual(c.chord_mm,4.)
        self.assertAlmostEqual(c.solid_angle_per_mm2,(12.+4./eta)**-2,places=13)
        self.assertAlmostEqual(c.transmission,(1.-((eta-1)/(eta+1))**2)**2)
        r,g,blue=incident_point_weight(c,(0,0,1),(0.,.04,.10),reference_mm=2.)
        self.assertAlmostEqual(r,4*c.transmission/(12.+4./eta)**2)
        self.assertAlmostEqual(g/r,math.exp(-.16))
        self.assertAlmostEqual(blue/r,math.exp(-.4))

    def test_index_matching_recovers_vacuum_inverse_square(self):
        a,b=np.array((0.2,0.3,-7.)),np.array((1.,1.4,8.))
        c=connect(a,b,face(-2.,reverse=True),face(2.,(.12,.16)),1.)
        np.testing.assert_allclose(c.to_entry,(b-a)/np.linalg.norm(b-a),atol=2e-11)
        self.assertAlmostEqual(c.solid_angle_per_mm2,1./np.dot(b-a,b-a),places=12)
        self.assertAlmostEqual(c.transmission,1.)

    def test_wedge_jacobian_matches_reciprocity_and_finite_differences(self):
        a,b=np.array((0.2,0.3,-7.)),np.array((1.3,1.9,8.))
        f,g=face(-2.,reverse=True),face(2.,(.12,.16))
        eta=1.54
        c=connect(a,b,f,g,eta)
        back=connect(b,a,g,f,eta)
        np.testing.assert_allclose(c.entry,back.exit,atol=1e-8)
        np.testing.assert_allclose(c.exit,back.entry,atol=1e-8)
        self.assertAlmostEqual(c.solid_angle_per_mm2,back.solid_angle_per_mm2,places=11)
        self.assertAlmostEqual(c.transmission,back.transmission,places=12)
        eps=2e-4
        changes=[]
        for direction in basis(c.to_source):
            p=np.array(connect(a,b+eps*direction,f,g,eta).to_entry)
            m=np.array(connect(a,b-eps*direction,f,g,eta).to_entry)
            changes.append((p-m)/(2*eps))
        numeric=abs(np.linalg.det(np.array(basis(c.to_entry))@np.stack(changes,axis=1)))
        self.assertAlmostEqual(c.solid_angle_per_mm2,numeric,places=9)

    def test_spot_cone_uses_exit_direction_not_receiver_vector(self):
        c=connect((0,0,-8),(1.2,1.8,8),face(-2.,reverse=True),
                  face(2.,(.20,.15)),1.54)
        toward_exit=-np.asarray(c.to_source)
        full=incident_point_weight(c,(0,0,1),[0]*3)
        hit=incident_point_weight(c,(0,0,1),[0]*3,spot_axis=toward_exit,inner_cos=.95,outer_cos=.8)
        self.assertEqual(full,hit)
        self.assertEqual(incident_point_weight(c,(0,0,1),[0]*3,spot_axis=-toward_exit,
                         inner_cos=.95,outer_cos=.8),(0.,0.,0.))
        axis=.875*toward_exit+math.sqrt(1.-.875**2)*basis(toward_exit)[0]
        half=incident_point_weight(c,(0,0,1),[0]*3,spot_axis=axis,inner_cos=.95,outer_cos=.8)
        self.assertAlmostEqual(half[0]/full[0],.5)

    def test_wrong_side_and_wrong_facet_fail_closed(self):
        f,g=face(-2.,reverse=True),face(2.)
        with self.assertRaisesRegex(UnresolvedConnection,"outside"):
            connect((0,0,-7),(0,0,9),g,f,1.54)
        g=tuple((x+30,y,z) for x,y,z in g)
        with self.assertRaisesRegex(UnresolvedConnection,"candidate triangle"):
            connect((0,0,-7),(0,0,9),f,g,1.54)
