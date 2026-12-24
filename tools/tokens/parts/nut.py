import cadquery as cq

c = cq.Workplane("XY").circle(9.8).extrude(8).faces("<Z or >Z").chamfer(1)
b = cq.Workplane("XY").polygon(6, 17, circumscribed=True).extrude(8).intersect(c)
b = b.faces(">Z").workplane().cskHole(8.5, 10.5, 90)
cq.exporters.export(b, "nut.step")
