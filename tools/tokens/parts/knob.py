import cadquery as cq

b = cq.Workplane("XY").circle(20).extrude(15).faces(">Z").fillet(3)
b = b.cut(cq.Workplane("XY").polarArray(22, 0, 360, 8).circle(4).extrude(15))
bore = cq.Workplane("XY").circle(3).extrude(12)
b = b.cut(bore.cut(cq.Workplane("XY").box(3, 10, 12, centered=(False, True, False)).translate((2, 0, 0))))
cq.exporters.export(b, "knob.step")
