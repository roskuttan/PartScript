import cadquery as cq

b = (
    cq.Workplane("XY").rect(80, 60).extrude(5)
    .faces(">Z").workplane().rarray(7, 1, 9, 1).rect(2, 60).extrude(25)
    .faces("<Z").workplane().rarray(72, 50, 2, 2).hole(4)
)
cq.exporters.export(b, "heatsink.step")
