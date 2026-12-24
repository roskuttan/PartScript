# PartScript

PartScript is a small scripting language for 3D parts. An AI can write it in few words, and people can
still read it. The program `kern` turns a script into exact solids and writes STEP, STL, 3MF and
pictures. It runs on your own computer and has no window.

![A planetary gearbox from a script of 95 lines, seen from four sides](docs/pictures/gearbox.png)

```kern
b=box(80,60,10)
b.fillet(5,Z)
b.hole(6.6,at=grid(2,2,60,40),cbore=[11,6])
boss=cylinder(12,20).at(z=10)
b+=boss
b.fillet(2,boss,concave)
b.hole(14)
b
export(b,"plate.step")
export(b,"plate.png")
```

```text
b: volume 49454, area 15615.3, box [-40,-30,0]..[40,30,30], 26 faces, 45 edges, valid
exported plate.step
exported plate.png
```

The script for the gearbox in the picture is [examples/gearbox.kern](examples/gearbox.kern).

## Install

You need [Rust](https://rustup.rs), git and bash (on Windows: Git Bash). The first build compiles the
whole kernel, so it takes a few minutes. GitHub's computers build everything, tests included, in 3
minutes on Linux and 6 on Windows.

```bash
git clone https://github.com/roskuttan/PartScript.git && cd PartScript
```
```bash
./kernel/setup.sh
```
```bash
cargo install --locked --path crates/kern-cli
```

Try it:

```bash
kern run --out . examples/plate.kern
```

## Let an AI use it

**Claude Code**: copy the [skill](skill/partscript/SKILL.md) to your own skills:

```bash
mkdir -p ~/.claude/skills && cp -r skill/partscript ~/.claude/skills/
```

Then ask in a new conversation for a part in plain words: "a wall holder for a 32 mm pipe with two M4
screws, for my 3D printer". The skill teaches Claude the language, and to look at its own part and
measure it before it says it is done.

**Any program that speaks MCP**: start `kern serve --out FOLDER` as a server. It has three tools:
`guide` (the language on one page), `run`, and `edit`, which sends only what changed and computes only
what depends on it. A picture that a script exports comes with the answer.

**Anything else**: `kern guide` prints that page, and you put it into the prompt.

## Length and accuracy

We wrote the same twelve small parts in three languages, each as short as good style allows:

| | Tokens | |
|---|---:|---|
| PartScript | 841 | |
| CadQuery | 1,584 | 1.9 times as many |
| OpenSCAD | 1,672 | 2.0 times as many |

Models already know the other two languages, but they have to read our guide first. That costs about
1,640 tokens once in each conversation, so PartScript starts to save tokens after about 27 parts of
this size, or fewer large ones.

Claude Haiku 5.5, a small model that had never seen the language, got 224 of 234 attempts right. An
attempt counts as right if the volume matches to a millionth, the outer sizes match to 0.001 mm and
the solid is valid. [docs/LANGUAGE-MEASURED.md](docs/LANGUAGE-MEASURED.md) says how we measured this
and what went wrong in the others.

## What it can do

You start with boxes, cylinders, cones, balls and rings, or with 2D outlines of lines, arcs and splines
that you extrude, turn, sweep or loft. You can join and cut them, add rounds, chamfers, shells and
drafts, repeat them in patterns, and drill holes with counterbore or countersink. You pick edges and
faces by words such as `top`, `outer` or `concave`. A script can also measure parts, check distance
and overlap, and load STEP files and tables of numbers. The whole language is in
[docs/LANGUAGE.md](docs/LANGUAGE.md).

Before `kern` writes a print file, it compares it with the exact body. If a wall is missing or the
surface isn't closed, you get an error and no file.

## What it cannot do yet

- There are no sketches with constraints, no ready-made command for threads and no assemblies with
  joints.
- `hull` works on 2D outlines, not on solids.
- STEP is the only CAD format it reads. It can't read DXF or SVG yet.
- Parts with hundreds of rounded edges take seconds, because rounds and chamfers are slow. `dist`
  between bodies with hundreds of curved faces, such as gears, takes seconds too.
- The language is new, and names may still change before version 1.

## What is where

| Folder | |
|---|---|
| `crates/kern-script` | the language: reads, checks and runs scripts, computes only what changed. Knows nothing about the kernel: it asks for solids through one trait |
| `crates/kern-occt` | connects the language to the kernel |
| `crates/kern-cli` | the program `kern` and its MCP server |
| `crates/kern-math` | vectors, frames and boxes |
| `kernel/` | [our changes to the kernel](kernel/README.md) and the script that applies them |
| `skill/` | the skill for Claude Code |
| `tools/tokens` | counts the tokens of the twelve parts in all three languages |

It's all written in Rust. Apart from the kernel, `rayon` is the only library.

To run all tests:

```bash
cargo test --workspace --locked
```

## Licence

PartScript is under [Apache 2.0](LICENSE): use it, change it, build it into your own software. The
kernel is [OCCT-Rust](https://github.com/Thrivima-Labs/OCCT-Rust) by Thrivima, a port of Open CASCADE,
under the LGPL 2.1 with the Open CASCADE exception. If you pass on a program with the kernel in it, its
licence asks you to offer the source of the kernel too. [NOTICE](NOTICE) says how.
