import cadquery as cq

b = (
    cq.Workplane("XY").circle(50).extrude(12)
    .faces(">Z").workplane().circle(25).extrude(28)
    .edges(cq.NearestToPointSelector((25, 0, 12))).fillet(5)
    .faces(">Z").workplane().hole(30)
    .faces(">Z").chamfer(1)
    .faces("<Z").workplane().polarArray(38, 0, 360, 6).hole(9)
)
cq.exporters.export(b, "flange.step")
