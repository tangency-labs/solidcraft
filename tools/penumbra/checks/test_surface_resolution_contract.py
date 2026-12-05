"""CPU oracle for ordering authored PBR inputs before transport selection.

Projection samples and weathering masks are already evaluated. This deliberately
does not qualify UVs, procedural masks, shader precision, or glossy HDRI MIS.
"""
from dataclasses import dataclass, replace
from math import isfinite
import unittest


def bounded(value, lo=0.0, hi=1.0):
    if not isfinite(value) or not lo <= value <= hi:
        raise ValueError(f"value outside [{lo}, {hi}]: {value}")
    return value


def rgb(color):
    if len(color) != 3:
        raise ValueError("RGB requires three linear channels")
    return tuple(bounded(x) for x in color)


def blend(a, b, weight):
    return (1.0 - weight)*a + weight*b


@dataclass(frozen=True)
class Surface:
    color: tuple[float, float, float]
    metallic: float
    roughness: float
    dielectric_f0: float
    coat_weight: float


@dataclass(frozen=True)
class Projection:
    color: tuple[float, float, float] | None = None
    metallic: float | None = None
    roughness: float | None = None


@dataclass(frozen=True)
class Layer:
    mask: float
    color: tuple[float, float, float]
    metallic: float
    roughness: float
    substrate: str = "all"


def resolve_surface(authored, projected, layers):
    """Weather the projected surface; classify on the immutable substrate."""
    rgb(authored.color)
    bounded(authored.metallic)
    bounded(authored.roughness, .02)
    bounded(authored.dielectric_f0, 0, 1/9)
    bounded(authored.coat_weight)
    if 0 < authored.metallic < 1 and not authored.dielectric_f0:
        raise ValueError("authored mixture requires a retained dielectric endpoint")
    result = replace(
        authored,
        color=authored.color if projected.color is None else rgb(projected.color),
        metallic=authored.metallic if projected.metallic is None else bounded(projected.metallic),
        roughness=authored.roughness if projected.roughness is None else bounded(projected.roughness, .02),
    )
    substrate = "metal" if result.metallic >= .5 else "dielectric"
    for layer in layers:
        weight = bounded(layer.mask)
        tint = rgb(layer.color)
        metal = bounded(layer.metallic)
        roughness = bounded(layer.roughness, .02)
        if layer.substrate not in ("all", "metal", "dielectric"):
            raise ValueError("unknown substrate selector")
        if layer.substrate not in ("all", substrate):
            continue
        result = replace(
            result,
            color=tuple(blend(a, b, weight) for a, b in zip(result.color, tint, strict=True)),
            metallic=blend(result.metallic, metal, weight),
            roughness=blend(result.roughness, roughness, weight),
            coat_weight=result.coat_weight * (1.0 - weight),
        )
    if 0 < result.metallic < 1 and not result.dielectric_f0:
        raise ValueError("resolved mixture requires a retained dielectric endpoint")
    return result


def hdr_policy(finish):
    """Explicit estimator ownership until glossy next-event MIS is qualified."""
    if finish.metallic == finish.dielectric_f0 == finish.coat_weight == 0:
        return ("lambert-nee", "suppress-immediate-escape")
    return ("no-nee", "count-bsdf-escape")


class SurfaceTests(unittest.TestCase):
    def setUp(self):
        self.base = Surface((.72, .35, .10), .2, .4, .04, .6)
        self.map = Projection((.8, .2, .1), .8, .6)
        self.wear = Layer(.5, (.2, .6, .3), 0., .8, "metal")
        self.finish = Layer(.5, (.6, .4, .3), 1., .4, "metal")

    def test_projection_then_weathering_and_single_coat_attenuation(self):
        r = resolve_surface(self.base, self.map, [self.wear, self.finish])
        for x, y in zip(r.color, (.55, .4, .25), strict=True):
            self.assertAlmostEqual(x, y)
        self.assertAlmostEqual(r.metallic, .7)
        self.assertAlmostEqual(r.roughness, .55)
        self.assertAlmostEqual(r.coat_weight, .15)
        self.assertEqual(r.dielectric_f0, .04)

    def test_layer_masks_do_not_reclassify_mid_stack(self):
        # First wear crosses metallic=.5. The second still targets the same
        # originally projected substrate and follows user-visible stack order.
        r = resolve_surface(self.base, self.map, [self.wear, self.finish])
        swapped = resolve_surface(self.base, self.map, [self.finish, self.wear])
        self.assertAlmostEqual(r.metallic, .7)
        self.assertAlmostEqual(swapped.metallic, .45)
        self.assertEqual(r.coat_weight, swapped.coat_weight)

    def test_identity_zero_mask_and_unset_map(self):
        zero = replace(self.wear, mask=0.)
        self.assertEqual(resolve_surface(self.base, Projection(), [zero]), self.base)
        pure_metal = replace(self.base, metallic=1., dielectric_f0=0.)
        self.assertEqual(resolve_surface(pure_metal, Projection(), []), pure_metal)

    def test_invalid_values_cannot_silently_change_lobes(self):
        for projection in (Projection(metallic=float("nan")), Projection(roughness=-1)):
            with self.assertRaises(ValueError):
                resolve_surface(self.base, projection, [])
        with self.assertRaisesRegex(ValueError, "retained dielectric"):
            resolve_surface(replace(self.base, metallic=0, dielectric_f0=0), self.map, [])

    def test_hdr_resolves_from_final_lobes_not_original_class(self):
        matte = Surface((.8,.7,.5), 0., .5, 0., 0.)
        self.assertEqual(hdr_policy(matte), ("lambert-nee", "suppress-immediate-escape"))
        for finish in (
            self.base,
            replace(matte, dielectric_f0=.04),
            replace(matte, metallic=1.),
            replace(matte, coat_weight=.5),
        ):
            self.assertEqual(hdr_policy(finish), ("no-nee", "count-bsdf-escape"))


if __name__ == "__main__":
    unittest.main()
