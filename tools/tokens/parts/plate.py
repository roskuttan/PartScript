import cadquery as cq

b = (
    cq.Workplane("XY")
    .box(80, 60, 10, centered=(True, True, False))
    .edges("|Z").fillet(5)
    .faces(">Z").chamfer(1)
    .faces(">Z").workplane()
    .rarray(60, 40, 2, 2)
    .cboreHole(6.6, 11, 6)
)
cq.exporters.export(b, "plate.step")
