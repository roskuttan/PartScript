# kern-script reference

A small language for writing CAD models, meant for LLMs and easy for people. It looks like
Python: names, `=`, `def`, `for`, `if`, lists, f-strings, blocks by indentation. Lengths are
in mm and angles in degrees. For the shortest text that teaches the language to an LLM, see
`LANGUAGE-LLM.md`. How it compares with other languages and how well a model writes it at first
sight is in `LANGUAGE-MEASURED.md`.

```kern
b=box(80,60,10)
b.fillet(5,Z)
b.hole(6.6,at=grid(2,2,60,40),cbore=[11,6])
b.volume
export(b,"plate.step")
```

Every code block marked `kern` in this file is run by the tests, and output shown below a
block is compared.

## Lines and names

- `name=value` stores a value. Values never change behind your back: after `a=b`, changing
  `a` leaves `b` as it was.
- A line that calls a modelling method changes the variable it starts with. `b.fillet(2,Z)`
  alone on a line means `b=b.fillet(2,Z)`. Inside an expression, `c=b.fillet(2,Z)` leaves
  `b` alone.
- A line with only a name or a question prints the answer: `b.volume`, `b`, `b.edges(top)`.
  So does the last line of a script, whatever it is: `b&c`.
- Anywhere else a result that is neither stored nor printed is an error, because it was surely
  meant to be kept.
- `#` starts a comment. Lines may break inside brackets. `;` separates statements on a line.
- Arguments go by position or by name: `cylinder(5,20)`, `cylinder(r=5,h=20)`,
  `cylinder(d=10,h=20)`. Plain arguments fill what the names before them left over, and may be
  mixed with selectors in any order.
- `print(a,b,...)` prints values with spaces between them.

```kern
a=box(10,10,10)
b=a
a.at(5,0,0)
print(a.center,b.center)
w=30;h=w/2
b.volume
```
```text
[5,0,5] [0,0,5]
b.volume = 1000
```

## Values

| Kind | Examples |
|---|---|
| number | `5`, `2.5`, `1e-3`, `1_000`; with a unit: `5mm`, `2cm`, `1in`, `90deg` |
| text | `"a"`, `'a'`, f-strings `f"{x} and {y:.2f}"` |
| logic | `True`, `False`, `None` |
| list | `[1,2]`; `(1,2)` is the same thing |
| direction, plane | `X`, `Y`, `Z` are `[1,0,0]`, `[0,1,0]`, `[0,0,1]`; `-Z` works; planes `XY`, `XZ`, `YZ` |
| body, 2D shape, path | made by the functions below |

Arithmetic is `+ - * / // % **`, comparison `== != < <= > >=`, also chained (`0<x<5`), and
`in`, `not in`, `and`, `or`, `not`, `a if test else b`. `//` rounds down, `%` has the sign of
the divisor. `==` treats numbers as equal when they agree to about 9 digits, so
`0.1+0.2==0.3` is `True`; `is` and `is not` mean the same as `==` and `!=`. A number must stay
finite; dividing by zero is an error.

Lists: `l[0]`, `l[-1]`, `l[1:3]`, `l+m`, `l.append(x)`, `l[0]=x`, `[f(x) for x in l if x>0]`.

## Flow

```kern
def post(r,h=20):
 p=cylinder(r,h)
 p.chamfer(1,top)
 return p

parts=[]
for x in range(0,60,20):
 if x==20: continue
 parts.append(post(4).at(x,0,0))
n=0
while n<2: n+=1
assert len(parts)==2 and n==2,"count"
b=box(80,20,5).at(20,0,-5)+parts
b.solids
```
```text
b.solids = 1
```

- `for a,b in list:`, `while`, `if`/`elif`/`else`, `break`, `continue`, `pass`.
- `def` takes defaults and named arguments. A function can read the variables outside it but
  cannot change them; return the result instead.
- `assert test,"note"` stops with an error if the test is false and shows the values.
- There are no imports, classes, dictionaries or files.

## Bodies

| Call | Result |
|---|---|
| `box(w,d,h)` | centred in x and y, bottom at z=0, or its middle with `center=True` |
| `box([x,y,z],[x,y,z])` | between two corners |
| `cylinder(r,h)` or `cylinder(d=,h=)` | about z, bottom at z=0, or its middle with `center=True`; `axis=X`, `axis=-Y` or `axis=[x,y,z]` lays it along another direction |
| `cone(r1,r2,h)` | bottom radius, top radius; either may be 0; `center=` and `axis=` as above |
| `sphere(r)` or `sphere(d=)` | centred at the origin |
| `torus(r1,r2)` | ring radius, tube radius; centred at the origin, around z or `axis=` |
| `loft(shape,shape,...)` | skin through 2D shapes, each where it lies, as in `s.at(0,0,30)`; `ruled=True` for straight sides |
| `load("name.step")` | the bodies of a file that the host offers |

Combining: `a+b` joins, `a-b` cuts, `a&b` keeps the common part. The right side may be a list
of bodies, `b-=[c,d]`. `union(a,b,...)`, `union(list)` and `sum(list)` join many. The methods
`a.cut(b)`, `a.union(b)`, `a.intersect(b)` do the same. Bodies that were joined and do not touch
give a warning, unless a later line joins them or cuts with them; so does a cut that misses, and
one that leaves a skin of less than 0.05 mm. A cut that leaves nothing and an empty intersection
are errors.

Faces that should touch must do so exactly: write `20*sin(45)`, not `14.142`. Where they miss each
other by up to 0.05 mm, a warning or the error says by how much. A number that looks like a rounded
result gets a warning as well, and so does a body that is shown or exported and almost, but not
quite, a round number of half millimetres long. A number that was given is right as it is.

Bodies may touch, and a cut may end in the plane of a face. Tiny steps such as `.at(z=-0.01)`, which
some other programs need, only shift faces: a pocket 5 deep is 4.99 deep then. A warning says so.

```kern
c=cone(10,5,20)+sphere(5).at(z=20)-torus(12,3).at(z=10)
s=load("motor.step")&box([0,0,0],[5,5,5])
u=union(box(5,5,5),cylinder(d=3,h=9))
v=box(9,9,9).cut(sphere(d=5)).union(box(2,2,20)).intersect(box(50,50,15))
axle=cylinder(4,60,center=True,axis=X)+cone(9,6,10,axis=X).at(30)
```

## 2D shapes

A shape is drawn in the xy plane, centred at the origin, and turned into a body.

| Call | Result |
|---|---|
| `rect(w,h,r=)` | `r` rounds the corners |
| `rect([x,y],[x,y],r=)` | between two corners |
| `circle(r)` or `circle(d=)` | |
| `ellipse(rx,ry)` | |
| `slot(w,h)` | total width and height; the short sides are round |
| `ngon(n,r=)` or `ngon(n,across=)` | corner radius, or width across flats |
| `poly([x,y],[x,y],...,r=)` | closed outline through points; `r` rounds every corner |
| `hull(shape,[x,y],...)` | the outline that a tight string around shapes and points takes; exact, for straight and round sides |
| `path([x,y,z],...,r=)` | open line for `sweep` |
| `helix(r,pitch,turns)` | path for `sweep`, starting at `[r,0,0]` |

Inside `poly` and `path`, an item may also be `arc([mid],[end])`, an arc through a middle
point, `arc([end])`, the arc that goes on from the item before without a corner,
`arc([end],r=5)`, an arc of that radius that turns left (`r=-5` turns right), or
`spline([x,y],...)`, a smooth curve through the points. Each starts where the last item ended.
In a `path` an arc given by its end and `r=` must go on without a corner, and a spline leaves and
meets the items next to it without one. A list of points may be given as one argument.

Shapes in one plane combine like bodies: `a+b` joins, `a-b` cuts, `a&b` keeps the common part,
and either side may be a list. This is exact for straight and round sides. An ellipse or a
spline may lie inside or outside the other shape, but not meet it. A shape that falls apart
becomes a list of shapes, and `.extrude`, `.revolve` and `.sweep` of a list give a list of
bodies.

| Method | Result |
|---|---|
| `.extrude(h)` | straight up; `-h` goes the other way, `center=True` half each way, `[x,y,z]` slanted |
| `.revolve(deg=,axis=,at=)` | about z: draw x as the radius and y as the height. With `axis=Y` it turns about an axis in its plane |
| `.sweep(path)` | the shape, drawn flat around the origin or where the path starts, is put square to that start; `path.sweep(shape)` is the same |
| `.fillet(r,sel...)` | rounds corners; all of them if no selector is given |
| `.chamfer(d,sel...)` | cuts corners, `d` from the corner on both sides |
| `.offset(d)` | grows by `d`, shrinks if negative |

Corners are selected like the upright edges that they become in a body: `near(x,y)`, `convex`,
`concave`, `outer`, `inner` (in a hole), `left`, `right`, `front`, `back`, `x=`, `y=`, `n=`.
Rounding them here is exact and faster than rounding the edges of the body. These three methods
need straight and round sides, and work on a list of shapes as a whole. With `offset` a sharp
corner stays sharp, or becomes round if the moved sides would meet only far out or not at all.
`s-s.offset(-2)` is a wall of 2.

```kern
p=rect(40,20,r=3)-circle(4)-[circle(1.5).at(x,0) for x in [-15,15]]
plate=p.extrude(5)
shaft=(circle(6)&rect(12,9)).extrude(30)
cross=(rect(30,8)+rect(8,30)-circle(2)).extrude(4)
cup=poly([0,0],[20,0],[25,30],[23,30],[18,2],[0,2]).revolve()
pipe=(circle(5)-circle(4)).sweep(path([0,0,0],[0,0,40],[50,0,40],r=10))
spring=circle(1).sweep(helix(10,5,4))
horn=loft(rect(20,20),circle(5).at(0,0,30),ruled=True)
tab=poly([0,0],[10,0],arc([12,5],[10,10]),spline([5,12],[0,10])).extrude(2)
lever=(hull(circle(12),circle(6).at(50,0))-circle(7)-circle(3).at(50,0)).extrude(8)
bend=circle(3).sweep(path([0,0,0],[0,0,20],arc([30,0,50]),[60,0,50]))
nut=ngon(6,across=10).extrude(5)
key=slot(20,6).on(YZ).on(XY).on(XZ).extrude(4,center=True)
tray=rect(40,20).fillet(4,left).chamfer(2,near(20,10))-circle(3)
rim=(tray-tray.offset(-2)).extrude(6)
oval=ellipse(10,5).extrude([0,2,5])
half=rect(4,4).at(10,0).revolve(180,axis=Y)
```

## Moving

These work on bodies, 2D shapes, paths, points and lists of them.

| Method | Result |
|---|---|
| `.at(x,y,z)`, `.at([x,y,z])` or `.at([x,y],z=)` | moves by that much; missing values are 0 |
| `.at([[x,y],...],z=)` | a list of copies, one for each point |
| `.rotate(axis,deg,at=)` | about an axis through the origin, or through `at` |
| `.mirror(normal,at=)` | `b.mirror(X)` swaps left and right |
| `.scale(k,at=)` | |
| `.around(n,axis=,deg=,at=)` | a list of `n` copies about Z; `deg=` for part of a circle, first to last copy |
| `.on(body,selectors...)` | puts z=0 on the middle of a face, pointing outwards; the top if no selector is given |
| `.on(XZ)` | into a plane: XZ faces front (-y), YZ faces right (+x) |

`grid(nx,ny,dx,dy)` gives points centred at the origin with spacing `dx`, `dy` (`dy=dx` if left
out), and `ring(n,r,start=)` gives points on a circle, the first at angle `start`.

```kern
b=box(40,40,10)
b+=cylinder(3,8).at(grid(2,2,20),z=10)
b+=cylinder(4,6).on(b,right)
b-=box(2,10,20).at(16,0).around(6)
b-=[cylinder(1,50).at(p) for p in ring(3,8,start=90)]
b+=cylinder(2,9).at(b.center)
m=b.mirror(X,at=[30,0,0])
r=b.rotate(Z,45,at=[20,20,0]).scale(2)
```

`table("holes.csv")` gives the rows of a text file that the host offers, each a list of numbers, so
measured places need no typing. It reads `.csv`, `.tsv` and `.txt`; columns are separated by commas,
semicolons, tabs or blanks. A first line of titles, empty lines and lines with `#` are left out, and
cells that are no numbers stay text. A file with two columns can be used as it is.

```kern
rows=table("holes.csv")
b=box(60,40,5)
for r in rows:
 b.hole(r[2],at=[r[0],r[1]])
b-=cylinder(1,9).at([[r[0],r[1]+8] for r in rows])
b
```

## Selecting faces and edges

Faces and edges are chosen by what they are, never by number. Selectors go into `fillet`,
`chamfer`, `shell`, `draft`, `faces`, `edges`, `on` and the `on=` of `hole`.

| Selector | Meaning |
|---|---|
| `top` `bottom` `left` `right` `front` `back` | faces that face that way at the outermost level; edges that lie there |
| `X` `Y` `Z` or `along(dir)` | straight edges in that direction |
| `facing(dir)` | flat faces that face that way, at any level |
| `line` `circle` `curve` | kinds of edges; `curve` is any other |
| `flat` `round` `cone` `sphere` `torus` `curve` | kinds of faces; `round` is a cylinder |
| `convex` `concave` `smooth` | outside corner, inside corner, no corner; faces: bulging or hollow |
| `outer` `inner` | edges on the outline of a face, or around a hole in it |
| `near(x,y,z)` | the closest one |
| `r=` `d=` `len=` `area=` | size: a number or a range `[lo,hi]` |
| `x=` `y=` `z=` | position: everything within that value or range |
| `n=` | how many there must be, else an error |
| a body, or a list of bodies | what came from that body; for edges also where it was joined or cut |
| `"name"` | what was made by the step with `name="name"` |
| `new` | what the last step made |
| `all` | everything |

With commas, selectors of the same kind are alternatives and different kinds narrow:
`top,bottom,circle` means circles at the top or the bottom. `top,right` gives both sides; for
the edge where they meet write `top and right`. `and`, `or`, `not` work as you expect, also
with sizes and positions: `circle and z=12`. `&` and `|` mean the same as `and` and `or`.

Together with a body, a side means the outermost level of that body's faces, whichever way
they face: the floor of a cut `pocket` is `pocket,bottom`.

A body keeps its meaning after moves, copies and joins, so `b.fillet(2,boss)` works after
`b+=boss`.

If nothing matches, or a single place is needed and several match, that is an error that lists
what exists. `b.edges(...)` and `b.faces(...)` on a line of their own print what they match,
which is the way to look before changing anything. A selection can also be used directly:
`b.edges(Z).fillet(2)`, `b.faces(top).hole(3)`. `.count` is the number of matches, 0 allowed.

```kern
b=box(60,40,10)
boss=cylinder(8,15).at(-15,0,10)
pocket=box(20,20,5).at(15,0,5)
b=b+boss-pocket
b.edges(boss,concave)
b.fillet(2,boss,concave,name="root")
b.fillet(2,pocket,Z)
b.chamfer(1,boss,top)
b.faces(pocket,bottom)
b.faces(flat,facing(Z),area=[100,5000]).count
b.edges(top and circle)
b.edges(line,len=60,near(0,-20,0),n=1)
b.faces("root")
b.edges(new)
b.edges(along(X),back,convex)
b.edges(inner or curve or smooth).count
b.faces(all).count>5
```
```text
b.edges(boss,concave): 1 edge: 1 circle r 8
b.faces(pocket,bottom): 1 face: 1 flat Z
b.faces(flat,facing(Z),area=[100,5000]).count = 3
b.edges(top and circle): 1 edge: 1 circle r 7
b.edges(line,len=60,near(0,-20,0),n=1): 1 edge: 1 line X len 60
b.faces("root"): 1 face: 1 torus r 2 concave
b.edges(new): 2 edges: 1 circle r 7, 1 circle r 8
b.edges(along(X),back,convex): 2 edges: 2 line X len 60
b.edges(inner or curve or smooth).count = 18
b.faces(all).count>5 = True
```

## Features

| Method | Result |
|---|---|
| `.fillet(r,sel...)` | rounds edges; all of them if no selector is given |
| `.chamfer(d,sel...,d2=,on=)` | cuts edges; with two sizes, `d` is measured on the face `on=` |
| `.hole(d,at=,depth=,on=,cbore=,csink=)` | `d` is the diameter |
| `.shell(t,sel...)` | hollows with wall `t` inwards; the selected faces are open |
| `.draft(deg,sel...,pull=,at=)` | tilts faces, without `sel` all flat and round ones that stand along `pull`, z by default; the size stays at the level `at`, z=0 by default, and gets smaller above |
| `.offset(d)` | grows by `d`, shrinks if negative |
| `.section(normal,pos)` | the flat cut at that position along the normal |

All of them take `name="..."` for later selection. `fillet`, `chamfer` and `offset` also work on
2D shapes, see above.

- Rounds and chamfers go on along edges that continue a chosen one smoothly, where that is
  possible: one edge of a rounded rim is enough for the whole rim. A later step for edges that
  were done in this way changes nothing and gives a warning.
- Where three chamfers meet, a small flat triangle closes the corner.
- `draft` makes walls thinner and holes wider above the level `at`. Faces that go on smoothly from
  a chosen one tilt too, so round other edges afterwards. A tilted face still counts as part of the
  body it came from, and `new` and the name of the step find it as well.
- `shell` and `offset` keep sharp edges sharp. Rounds that they use up become sharp edges,
  and pins and ribs thinner than two walls stay solid. If the wall does not fit, the error
  says how thick it may be.

Holes: without `depth` they go through everything. `at=` is a point or a list of points in
model coordinates: the two that vary over the face, `[x,y]` on top, `[y,z]` on the right,
`[x,z]` in front; or all three. Without `at=` the hole is in the middle of the face, or of
several faces with the same middle. `on=` names the side to drill from, by default the top, or a
face; `on=X` means from the right and `on=-X` from the left. From a side, a hole starts where the
drill first meets the body at that point: in the low rim of a flange beside its hub, on the floor
of a pocket, or across a round shaft. `cbore=[wide,depth]` and `csink=[wide,angle]` widen its start;
`wide` is the diameter at the surface, above that of the hole.

```kern
b=box(60,40,20)
b.draft(3,left,right)
b.shell(2,top)
b.hole(5,on=front,at=[[-15,10],[15,10]],name="screw")
b.chamfer(0.5,"screw",front)
c=box(30,30,10)
c.chamfer(1,top,d2=2,on=top)
c.hole(4,depth=6,csink=[8,90])
c.hole(3,at=[10,10],cbore=[6,3])
d=c.offset(-0.2)
f=c.section(Z,5)
f.area
```

## Questions

| Expression | Answer |
|---|---|
| `b` or `b.info` | volume, area, box, counts and validity in one line |
| `b.volume` `b.area` `b.center` | |
| `b.box` `b.size` | `[[x,y,z],[x,y,z]]`, `[w,d,h]` |
| `s.area` `s.box` `s.size` | the same for a 2D shape without splines |
| `b.solids` `b.valid` | number of separate solids; whether the kernel's checks pass |
| `b.inside(x,y,z)` | whether the point is in the body |
| `dist(a,b)` `overlap(a,b)` | gap between bodies; volume they share, which is also `(a&b).volume`, 0 if they only touch. Also `a.dist(b)`, `a.overlap(b)`; `dist` of two points |
| `b.edges(...)` `b.faces(...)` | what matches |

The answers are numbers, lists and logic values that can be used in the script; `b.center` is a
point, as in `c.at(b.center)`. Asking costs time: the part of the model that the answer needs is
computed at that point.

```kern
a=box(10,10,10)
b=cylinder(2,30).at(20,0,0)
a
print(dist(a,b),overlap(a,b),a.box[1][2],a.size,a.valid,a.inside(0,0,5))
if a.volume>500: a.hole(3)
a.solids
print(a.dist(b),a.overlap(b))
```
```text
a: volume 1000, area 600, box [-5,-5,0]..[5,5,10], 6 faces, 12 edges, valid
13 0 10 [10,10,10] True True
a.solids = 1
13 0
```

## Functions on numbers and lists

`sqrt` `sin` `cos` `tan` `asin` `acos` `atan` `atan2(y,x)` (degrees) `hypot` `abs` `floor`
`ceil` `round(x,places)` `int` `str` `min` `max` `sum` `len` `range(a,b,step)` `zip`
`enumerate(list,start=)` `sorted` `list` and the constant `pi`. `range` accepts fractions:
`range(0,1,0.25)`.

```kern
print(sqrt(2),sin(30),cos(60),tan(45),asin(1),acos(0),atan(1),atan2(1,-1),hypot(3,4))
print(abs(-2),floor(2.7),ceil(2.1),round(7/3,2),int(2.9),str(5)+"x",min(3,1),max([1,4]),sum([1,2]))
print(len([1,2]),range(0,1,0.25),zip([1,2],[3,4]),enumerate([7,8],start=1),sorted([3,1,2]),list(range(2)),pi)
```
```text
1.41421 0.5 0.5 1 90 90 45 135 5
2 2 3 2.33 2 5x 1 4 3
2 [0,0.25,0.5,0.75] [[1,3],[2,4]] [[1,7],[2,8]] [1,2,3] [0,1] 3.14159
```

## Export

`export(b,"part.step")`, or `.stl` for one part to print, `.3mf` for several parts to print at their
places, or `.png` for a picture. A list of bodies becomes one file with several parts, named like the
variables (an `.stl` has no names), or one picture with a colour for each. A picture shows the part
from above, from below and behind, from the front and from the top, all in one scale.

Triangles are compared with the exact body before an `.stl`, `.3mf` or `.png` is written: if a wall is
missing or the surface is not closed, that is an error. The host decides where files go; a folder in
the name is left out, with a warning. Nothing is written if the script has an error. This is the only
way a script can touch the outside.

If a later script in the same session changes the part and exports nothing, the answer says that
the file `still holds the earlier` one.

```kern
base=box(20,20,5)
lid=box(20,20,2).at(z=10)
export([base,lid],"set.step")
export(base,"base.stl")
export([base,lid.at(30)],"print.3mf")
export([base,lid],"look.png")
```

## Errors

A run reports all independent mistakes, each with its line, the cause and a suggestion. What
follows from an earlier mistake is not reported.

```kern-error
b=box(20,20,5)
b.filet(1,Z)
c=cylinder(5)
d=b.volume+q
```
```text
line 2: a body has no `.filet`
  fix: did you mean .fillet?
line 3: cylinder needs `h`
  fix: usage: cylinder(r=, h, d=, center=, axis=)
line 4: `q` is not defined
  fix: assign it first: q = ...
```

```kern-error
b=box(20,20,5)
b.fillet(1,circle)
c=box(9,9,9)
c.fillet(6,Z)
```
```text
line 2: fillet: no edges match `circle`
  fix: choose from: the body has 4 line X len 20, 4 line Y len 20, 4 line Z len 5
line 4: fillet: a radius of 6 does not fit these 4 edges
  fix: use r of at most 4.4
```

First the whole script is checked without running it: spelling, names, arguments, unused
results. Then it runs, and errors of the modelling steps are collected.

## Limits

The host can change these; the values are the defaults: script size 1 MB, 5 million
evaluation steps, nesting and recursion 400 levels, 5 million list items and characters,
20 000 modelling operations, 1000 output lines, 4 GB of bodies, no time limit. Coordinates and
lengths are limited to 1e6 mm. Reaching a limit stops the script with an error that names it.

## Style

The formatter writes no spaces around operators and commas and one space per block level,
because that costs the fewest tokens. Any other spacing is accepted.

## The `kern` tool

| Command | Does |
|---|---|
| `kern run part.kern` | runs a script; exported files go beside it, or into `--out DIR` |
| `kern check part.kern` | finds mistakes without running |
| `kern fmt part.kern` | writes the script in the canonical style |
| `kern guide` | prints the short guide to give to an LLM |
| `kern serve` | serves an LLM directly, over MCP on standard input and output |

`-` as the file is standard input. `--in DIR` is the folder for `load`, `--threads N` and
`--limit SECONDS` bound the work, `--time` shows how long it took. The exit code is 0 if the
script ran without errors, 1 if not and 2 if the command itself is wrong.

`kern serve` offers three tools: `guide`, `run` with a script, and `edit` with pieces of text to
replace in the last script, or in the latest that has them, so that a small change costs few tokens
and only what it affects is computed again.

A script can use what earlier scripts have set, as in a notebook: the latest value of each name
counts. The answer then starts with a note such as `(goes on from the script before)`. It has only
what the new lines print, and counts lines from the first of them. Names such as `outer` and `top`
keep their meaning as selectors, but anywhere else they are what an earlier script has set. Nothing
is left of a script with an error: what it would have set cannot be used until it is corrected.

Scripts run in a process of their own: one that crashes or takes longer than the limit, 60 seconds
by default, costs an answer and not the server.

## For hosts in Rust

`Runner::run(source,options)` returns a `Report`; its `Display` text is what an LLM should
see. A `Runner` keeps results between runs, keyed by the content of each operation and
everything it depends on, so a small edit costs only the operations it affects, and gives the
same result as a fresh run. `Runner::go_on` runs a `Talk`, a script that was sent in parts.
`check` finds mistakes without running, `format` gives the canonical style. `Options` holds the
limits, the cancel flag, the export folder, the input files for `load` and the threads to use. A
kernel is connected by implementing the `Kernel` trait; `Recorder` is a stand-in for tests.

### Words of your own

A program that uses the language can add words for its own things, such as the parts of a circuit
board. It lists them in a `Words` table, answers them as a `World`, and runs scripts with
`Runner::run_in(world,source,options)`. The checker, the messages and the hints then know them like
the built-in words, and 2D shapes, paths and lists go in and out. `check_in` finds mistakes without
running.

```text
item(name:str) item                    a function; its result has to be used
put(name:str,x:num|item,side:str=) +item    + it does something, so the result need not be used
shelf shelf                            without brackets: a constant
items(name:str=) list
item.at(x:num|list=,y:num=) list/same  a method: `i.at` reads a list, `i.at(3,4)` sets and gives the item
item.drop() +none
```

Each call reaches the host once, in the order of the script. If the report has errors, some calls
may have been made: a host that wants all or nothing takes them back. `tests/world.rs` is a small
host.
