import cadquery as cq

b = (
    cq.Workplane("XY")
    .box(100, 60, 30, centered=(True, True, False))
    .edges("|Z").fillet(6)
    .faces("<Z").fillet(2)
    .faces(">Z").shell(-2)
)
boss = cq.Workplane("XY", origin=(0, 0, 2)).rarray(84, 44, 2, 2).circle(4).extrude(22)
pilot = cq.Workplane("XY", origin=(0, 0, 24)).rarray(84, 44, 2, 2).circle(1.25).extrude(-15)
b = b.union(boss).cut(pilot)
b = b.faces(">X").workplane(origin=(0, 0, 15)).hole(12, 5)
cq.exporters.export(b, "enclosure.step")
