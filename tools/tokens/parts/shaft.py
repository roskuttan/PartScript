import cadquery as cq

b = (
    cq.Workplane("XY").circle(10).extrude(30)
    .faces(">Z").workplane().circle(15).extrude(50)
    .faces(">Z").workplane().circle(10).extrude(20)
    .faces("<Z or >Z").chamfer(1)
    .edges(cq.NearestToPointSelector((10, 0, 30))).fillet(1)
    .edges(cq.NearestToPointSelector((10, 0, 80))).fillet(1)
)
b = b.cut(cq.Workplane("YZ", origin=(12, 0, 55)).slot2D(30, 6, 90).extrude(5))
cq.exporters.export(b, "shaft.step")
