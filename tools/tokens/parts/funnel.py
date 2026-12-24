import cadquery as cq

b = (
    cq.Workplane("XY").circle(40).workplane(offset=60).circle(10).loft()
    .faces(">Z").workplane().circle(10).extrude(30)
    .faces("<Z or >Z").shell(-2)
)
cq.exporters.export(b, "funnel.step")
