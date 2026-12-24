# kern: CAD in short scripts

Python syntax: `=`, `def`, `for`, `while`, `if`, lists, f-strings, `print`, `assert`; no imports,
classes or dicts. mm and degrees. Z is up, front is -y, right is +x. Write `20*sin(45)`, never a
rounded number.

A line that calls a method changes its variable: `b.fillet(2,Z)` is `b=b.fillet(2,Z)`; inside an
expression it returns a changed copy. A line with only a value prints it. Unused results are
errors.

```kern
b=box(80,60,10)
b.fillet(5,Z)
b.hole(6.6,at=grid(2,2,60,40),cbore=[11,6])
boss=cylinder(12,20).at(z=10)
b+=boss
b.fillet(2,boss,concave)
b.hole(14)
b.chamfer(1,top,outer)
b
export(b,"plate.step")
```
```text
b: volume 49417.3, area 15569.8, box [-40,-30,0]..[40,30,30], 27 faces, 46 edges, valid
```

**Bodies** `box(w,d,h)` `cylinder(r,h)` `cone(r1,r2,h)`: centred on the z axis, bottom at z=0, or
the middle with `center=True`. `axis=X` lays them along x (not boxes), from x=0 or centred.
`box([x,y,z],[x,y,z])` between corners. `sphere(r)` `torus(ring,tube,axis=)`: centred at the origin.
`d=` works for `r=`. `a+b` joins, `a-b` cuts, `a&b` keeps the common part; the right side may be a
list. Bodies may just touch: add no tiny overlaps. `load("x.step")`;
`table("x.csv")` gives rows of numbers for `at=` and loops.

**2D**, around the origin in xy: `rect(w,h,r=)` or between corners `rect([x,y],[x,y])`,
`circle(r)` `ellipse(rx,ry)` `slot(w,h)` `ngon(n,r=)` or `across=`,
`poly([x,y],...,r=)`; `r` rounds corners. `hull(circle(9),circle(4).at(30,0))` is the tight outline
around shapes or points. `+` `-` `&` as above. `.fillet` `.chamfer` `.offset` work
here too, exact and faster than on upright edges of a body; a wall is `s-s.offset(-2)`. Then
`.extrude(h)` (also `[x,y,z]`, `center=True`), `.revolve(deg)` about z with x as radius and y as
height, `.sweep(path)`, `loft(s,t.at(0,0,9),...,ruled=True)`. Paths: `path([x,y,z],...,r=)`
`helix(r,pitch,turns)`. Among the points of `poly` and `path`: `arc([mid],[end])`
`arc([end],r=5)` `spline([x,y],...)`, and `arc([end])`, which goes on smoothly.

**Moving** `.at(x,y,z)` by that much; `.at(points,z=)` copies, a list. `.rotate(axis,deg,at=)`
`.mirror(normal,at=)` `.scale(k)` `.around(n,deg=)` copies about z. `.on(b,top)` puts z=0 on
that face, outwards. For an upright shape draw `[x,z]` and use `.on(XZ)`, or `[y,z]` and
`.on(YZ)`; `.extrude` then goes towards -y or +x. Points: `grid(nx,ny,dx,dy)` `ring(n,r,start=)`.

**Features** `.fillet(r,sel)` `.chamfer(d,sel)`: without `sel` all edges; both follow edges that
go on smoothly.
`.hole(d,at=,depth=,on=,cbore=[wide,depth],csink=[wide,angle])` drills from above, or from
another side with `on=bottom`, starting where it meets the body, and right through without
`depth`; `wide` is the diameter at the surface; `at` is one point or a list in model coordinates.
`.shell(t,open faces)` `.offset(d)` `.section(normal,pos)`. `.draft(deg,faces)`, without faces all
upright ones, keeps the size at z=0 and narrows upwards; holes widen.

**Selectors** choose edges and faces; different kinds narrow, equal kinds add, and `and` `or`
`not` work: `top` `bottom` `left` `right` `front` `back`; edges along `X` `Y` `Z`; `line` `circle`
`flat` `round` `cone` `torus`; `convex` `concave` `smooth`; `outer` `inner` (rim of a hole);
`facing(dir)` `near(x,y,z)` `r=` `len=` `area=` `x=` `y=` `z=` (number or `[lo,hi]`) `n=` (must
match that many); a body: what came from it; `"name"`: made by the step with `name="name"`;
`new`: made by the last step. `b.edges(sel)` on a line shows what matches.

**Questions** `b` (all in one line, also for 2D) `b.volume` `b.area` `b.center` `b.box` `b.size` `b.valid`
`b.solids` `b.inside(x,y,z)` `dist(a,b)` `overlap(a,b)` `b.faces(sel).count`.

```kern
def post(r,h):
 p=cylinder(r,h)
 p.hole(3,depth=8)
 return p

case=box(100,60,30)
case.fillet(6,Z)
case.shell(2,top)
case+=post(4,20).at(grid(2,2,84,44),z=1)
slots=slot(20,3).on(case,front).extrude(-5).at([[0,0,z] for z in [-6,0,6]])
case-=slots
pipe=(circle(5)-circle(4)).sweep(path([0,0,0],[0,0,40],[50,0,40],r=10))
cup=poly([0,0],[20,0],[25,30],[23,30],[18,2],[0,2]).revolve()
wheel=cylinder(20,8)-cylinder(4,8).at(13,0,0).around(5)
print(case.solids,pipe.size,cup.valid,wheel.faces(round).count)
export([case,wheel],"set.step")
```
```text
1 [55,10,45] True 6
```

End with the body on a line of its own, which shows size and validity, and the export: `.step`,
`.stl` for printing, `.3mf` for several parts to print, or `.png`, a picture from four sides. After an
error only the named line needs a change. Later scripts can use the variables of earlier ones that
had no error.
