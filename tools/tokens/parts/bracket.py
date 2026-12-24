import cadquery as cq

b = (
    cq.Workplane("XZ")
    .polyline([(0, 0), (50, 0), (50, 5), (5, 5), (5, 40), (0, 40)]).close()
    .extrude(15, both=True)
    .edges(cq.NearestToPointSelector((5, 0, 5))).fillet(4)
    .faces("<Z").workplane(origin=(0, 0, 0)).pushPoints([(20, 0), (40, 0)]).hole(5.5)
    .faces("<X").workplane(origin=(0, 0, 25)).hole(5.5)
)
cq.exporters.export(b, "bracket.step")
