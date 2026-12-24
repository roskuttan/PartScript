import cadquery as cq

b = (
    cq.Workplane("XZ")
    .polyline([(6, 0), (30, 0), (30, 3), (22, 8), (22, 12), (30, 17), (30, 20), (6, 20)]).close()
    .revolve(360, (0, 0, 0), (0, 1, 0))
    .edges(cq.selectors.RadiusNthSelector(1)).fillet(1)
)
b = b.cut(cq.Workplane("XZ", origin=(0, 0, 10)).circle(2).extrude(40))
cq.exporters.export(b, "pulley.step")
