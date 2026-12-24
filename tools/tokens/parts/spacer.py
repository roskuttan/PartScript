import cadquery as cq

b = cq.Workplane("XY").circle(8).circle(3.25).extrude(20).faces("<Z or >Z").chamfer(0.5)
cq.exporters.export(b, "spacer.step")
