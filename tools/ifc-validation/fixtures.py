"""Generate synthetic round-trip inputs locally with IfcOpenShell, not SolidCraft."""

import struct
import numpy as np
from ifcopenshell.api import (
    aggregate,
    context,
    feature,
    geometry,
    georeference,
    material,
    owner,
    project,
    pset,
    root,
    spatial,
    unit,
)

CLASSES = (
    "Wall Column Beam Member Plate Slab Roof Footing Covering Fastener Railing Stair Window Door "
    "CurtainWall Furniture ReinforcingBar DuctSegment ElementAssembly BuildingElementPart BuildingElementProxy"
).split()


def new_model(version, title):
    f = project.create_file(version=version)
    org = owner.add_organisation(f, identification="QA", name="Synthetic QA")
    person = owner.add_person(f, identification="QA", family_name="Fixture", given_name="Synthetic")
    owner.add_person_and_organisation(f, person=person, organisation=org)
    owner.add_application(
        f, application_developer=org, application_full_name="Synthetic QA", application_identifier="QA", version="1"
    )
    proj = root.create_entity(f, ifc_class="IfcProject", name=title)
    unit.assign_unit(f)
    ctx = context.add_context(f, context_type="Model")
    body = context.add_context(f, context_type="Model", context_identifier="Body", target_view="MODEL_VIEW", parent=ctx)
    parent = proj
    for kind, name in [("Site", "Synthetic site"), ("Building", "Synthetic building"), ("BuildingStorey", "Level A")]:
        child = root.create_entity(f, ifc_class="Ifc" + kind, name=name)
        aggregate.assign_object(f, products=[child], relating_object=parent)
        parent = child
    return f, body, parent


def place(f, obj, x, y, z):
    transform = np.eye(4)
    transform[:3, 3] = [x, y, z]
    geometry.edit_object_placement(f, product=obj, matrix=transform)


def catalog(folder, version):
    title = "catalog-" + version.lower()
    f, body, level = new_model(version, title)
    mat = material.add_material(f, name="Synthetic metal")
    for i, original in enumerate(CLASSES):
        kind = (
            {"Furniture": "FurnishingElement", "DuctSegment": "FlowSegment"}.get(original, original)
            if version == "IFC2X3"
            else original
        )
        obj = root.create_entity(f, ifc_class="Ifc" + kind, name="QA-" + original)
        if version == "IFC2X3" and kind in ("Footing", "ElementAssembly"):
            obj.PredefinedType = "NOTDEFINED"
        if version == "IFC2X3" and kind == "Stair":
            obj.ShapeType = "NOTDEFINED"
        if version == "IFC2X3" and kind == "ReinforcingBar":
            obj.NominalDiameter, obj.CrossSectionArea, obj.BarRole = 16.0, 201.0, "MAIN"
        spatial.assign_container(f, products=[obj], relating_structure=level)
        place(f, obj, 11 + i * 2.5, -4.25, 1)
        rep = geometry.add_wall_representation(f, context=body, length=1.2 + i * 0.02, height=0.8, thickness=0.15)
        geometry.assign_representation(f, product=obj, representation=rep)
        props = pset.add_pset(f, product=obj, name="QA_Fixture")
        pset.edit_pset(f, pset=props, properties={"Index": i + 1, "Label": original})
        material.assign_material(f, products=[obj], material=mat)
    f.write(folder / (title + ".ifc"))


def mixed(folder):
    f, body, level = new_model("IFC4", "Mixed geometry")

    def product(kind, name, rep, xyz):
        obj = root.create_entity(f, ifc_class="Ifc" + kind, name=name)
        spatial.assign_container(f, products=[obj], relating_structure=level)
        place(f, obj, *xyz)
        geometry.assign_representation(f, product=obj, representation=rep)
        return obj

    panel = geometry.add_wall_representation(f, context=body, length=4, height=3, thickness=0.25)
    wall = product("Wall", "Perforated wall", panel, (12, -8, 2))
    slot = root.create_entity(f, ifc_class="IfcOpeningElement", name="Window void")
    feature.add_feature(f, feature=slot, element=wall)
    place(f, slot, 13, -8.125, 3)
    rep = geometry.add_wall_representation(f, context=body, length=1.5, thickness=0.5, height=1.2)
    geometry.assign_representation(f, product=slot, representation=rep)
    qto = pset.add_qto(f, product=wall, name="Qto_WallBaseQuantities")
    pset.edit_qto(f, qto=qto, properties={"NetVolume": 2.55})
    tetra = [(0.0, 0.0, 0.0), (1.0, 0.0, 0.0), (0.0, 0.6, 0.0), (0.0, 0.0, 1.4)]
    solid = geometry.add_mesh_representation(
        f, context=body, vertices=[tetra], faces=[[(0, 2, 1), (0, 1, 3), (1, 2, 3), (0, 3, 2)]]
    )
    product("Footing", "Mapped tetrahedron A", geometry.map_representation(f, representation=solid), (20, 2, 1))
    product("Footing", "Mapped tetrahedron B", geometry.map_representation(f, representation=solid), (22, 2, 1))
    sheet = geometry.add_mesh_representation(
        f,
        context=body,
        vertices=[[(0.0, 0.0, 0.0), (2.0, 0.0, 0.0), (2.0, 1.0, 0.0), (0.0, 1.0, 0.0)]],
        faces=[[(0, 1, 2, 3)]],
    )
    product("Plate", "Open sheet", sheet, (30, 2, 1))

    def block(pos, size):
        ax = f.createIfcAxis2Placement3D(f.createIfcCartesianPoint(pos), None, None)
        return f.createIfcBlock(ax, *size)

    outer, inner = block((0.0, 0.0, 0.0), (1000.0, 1000.0, 1000.0)), block((200.0, 200.0, 200.0), (600.0, 600.0, 600.0))
    diff = f.createIfcCsgSolid(f.createIfcBooleanResult("DIFFERENCE", outer, inner))
    product(
        "BuildingElementProxy",
        "Internal cavity",
        f.createIfcShapeRepresentation(body, "Body", "CSG", [diff]),
        (40, 2, 1),
    )
    shells = []
    for lo, hi in [(0.0, 1.0), (0.2, 0.8)]:
        vertices = [
            (lo, lo, lo),
            (hi, lo, lo),
            (hi, hi, lo),
            (lo, hi, lo),
            (lo, lo, hi),
            (hi, lo, hi),
            (hi, hi, hi),
            (lo, hi, hi),
        ]
        faces = [(3, 2, 1, 0), (4, 5, 6, 7), (0, 1, 5, 4), (1, 2, 6, 5), (2, 3, 7, 6), (3, 0, 4, 7)]
        brep = geometry.add_mesh_representation(
            f, context=body, vertices=[vertices], faces=[faces], force_faceted_brep=True
        )
        shells.append(brep.Items[0])
        f.remove(brep)
    diff2 = f.createIfcCsgSolid(f.createIfcBooleanResult("DIFFERENCE", *shells))
    product(
        "BuildingElementProxy",
        "Faceted cavity",
        f.createIfcShapeRepresentation(body, "Body", "CSG", [diff2]),
        (44, 2, 1),
    )
    georeference.add_georeferencing(f, name="EPSG:32633")
    metre = unit.add_si_unit(f, unit_type="LENGTHUNIT")
    georeference.edit_georeferencing(
        f,
        projected_crs={"MapUnit": metre},
        coordinate_operation={"Eastings": 500000.0, "Northings": 5500000.0, "OrthogonalHeight": 120.0, "Scale": 0.001},
    )
    f.write(folder / "mixed.ifc")


def stl(folder, name, points, faces):
    with (folder / (name + ".stl")).open("wb") as stream:
        stream.write(bytes(80) + struct.pack("<I", len(faces)))
        for face in faces:
            a, b, c = np.array([points[i] for i in face], dtype=float)
            n = np.cross(b - a, c - a)
            stream.write(struct.pack("<12fH", *(n / np.linalg.norm(n)), *a, *b, *c, 0))


def generate(folder):
    folder.mkdir()
    for schema in ("IFC2X3", "IFC4", "IFC4X3"):
        catalog(folder, schema)
    mixed(folder)
    stl(folder, "tetra", [(0, 0, 0), (20, 0, 0), (0, 30, 0), (0, 0, 40)], [(0, 2, 1), (0, 1, 3), (1, 2, 3), (0, 3, 2)])
    stl(folder, "open-sheet", [(10, 20, 30), (30, 20, 30), (30, 55, 30), (10, 55, 30)], [(0, 1, 2), (0, 2, 3)])
