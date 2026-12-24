# Length, time and accuracy

We measured this on 23 and 24 December 2026 with OCCT-Rust 0225436 and the changes `0001` to `0017`
in `kernel/patches`, of which the first two are in OCCT-Rust itself now. Some of the parts fail
without `0014` to `0017`: two of these are for rounded and bevelled rims, one is for the STEP reader
and one for bosses and balls. The scripts and tasks are in `tools/`, so you can run all of it again.

## Tokens

The same twelve parts in three languages, each written as short as good style allows. All
scripts end by writing a file.

| Part | kern | CadQuery | OpenSCAD |
|---|---:|---:|---:|
| bracket | 96 | 168 | 157 |
| elbow | 91 | 169 | 198 |
| enclosure | 106 | 201 | 240 |
| flange | 64 | 131 | 115 |
| funnel | 38 | 76 | 104 |
| heatsink | 61 | 103 | 111 |
| knob | 63 | 137 | 141 |
| nut | 63 | 103 | 146 |
| plate | 59 | 111 | 134 |
| pulley | 76 | 157 | 110 |
| shaft | 88 | 173 | 133 |
| spacer | 36 | 55 | 83 |
| **together** | **841** | **1,584** | **1,672** |

That is 53 % of CadQuery and 50 % of OpenSCAD.

- Counted with OpenAI's `o200k_base`. Other models split text differently.
- This compares only the length. We ran the `kern` scripts but not the others, because neither
  program was installed.
- A model has to read the guide (`LANGUAGE-LLM.md`, 1,643 tokens) once per conversation, while
  it knows CadQuery and OpenSCAD from its training. With 62 tokens saved per part, the guide
  has paid for itself after 27 parts of this size. Longer parts save more.

## Time

With little else to do, an i5-10500H takes 6 to 66 ms for each of the twelve parts and 0.37 s
for all of them, from starting the program to the finished STEP file (best of eight runs).
Starting it takes 2 to 3 ms of that. While other work keeps all cores busy, all twelve take
1.3 s.

A larger part, a link with ribs (99 faces, test `a_link_with_ribs`), takes 1.4 to 2.4 s on the busy
machine. Nine tenths of that go into its rounds and chamfers, which are slow in the port.

## A model that has never seen it

We improved the language between the runs, so the table names five versions. Pictures and the check of
print files came after the fifth and were not part of any run.

Claude Haiku 5.5, a small and fast model, got the `kern` tools, a description of a part in
plain words, and nothing else. It had never seen the language. The parts come with volumes and
outer sizes worked out by hand. A part counts as right if the exported STEP file has that
volume to a millionth and those sizes to 0.001 mm, is valid, and has the right number of
solids. We also compared the 224 right attempts with the fifth version with each other: those at the
same part have the same surface area, and their centre of mass lies at the same place within the part.
Where the part itself lies differs, because some descriptions leave that open.

| Language | Group of parts | Right | With the first script | Output tokens | Seconds |
|---|---|---:|---:|---:|---:|
| First version | `develop`, used to improve it | 39 | 34 | 1,165 | 8.1 |
| | `final`, new | **39** | 33 | 1,343 | 8.5 |
| Second version | `develop` | 38 | 37 | 1,053 | 7.1 |
| | `final` | 35 | 33 | 1,174 | 7.6 |
| | `unseen`, new | **35** | 29 | 1,650 | 10.2 |
| Third version | `develop` | 38 | 28 | 1,220 | 8.0 |
| | `final` | 39 | 19 | 1,225 | 8.4 |
| | `unseen` | 39 | 31 | 1,542 | 9.6 |
| | `fresh`, new | **39** | 32 | 923 | 6.5 |
| Fourth version | `develop` | 38 | 36 | 1,105 | 7.4 |
| | `unseen` | 38 | 32 | 1,486 | 9.4 |
| | `fresh` | 39 | 39 | 832 | 6.1 |
| | `next`, new | **37** | 27 | 1,515 | 9.5 |
| Fifth version | `develop` | 39 | 36 | 1,138 | 7.7 |
| | `final` | 38 | 33 | 1,157 | 7.6 |
| | `unseen` | 38 | 33 | 1,411 | 9.1 |
| | `fresh` | 38 | 35 | 973 | 6.7 |
| | `next` | 34 | 31 | 1,599 | 9.7 |
| | `hard`, new | **37** | 32 | 2,020 | 11.4 |

Each group has 13 parts, and each part was tried three times, so 39 is the most. Tokens and
seconds are per attempt and include the model's thinking. How busy the computer was with other work
differed, so the seconds compare only roughly. The bold scores are the honest ones: that group was new
at the time, and we had not changed anything in the language because of it.

Nine attempts were wrong with the second version. In five of them the model had calculated a position or a
size by hand and rounded it, such as 18.33 for `sqrt(20**2-8**2)`. Faces then missed each other by
a hair, or a length was off by 0.0004 mm. The other four were a keyway 2 mm too deep, a depth read
in another way than meant, a bore along y instead of x, and a lid beside its box instead of above
it.

The third version warns about numbers that look rounded, and about sizes that are almost round. Faces
that miss each other by a hair are joined where that is possible, and the answer says by how much they
miss. Cylinders and cones can be laid along x or y directly (`axis=X`). One of its 156 attempts was
wrong: the model had put a drill 2 mm too high, so a hole was 13 deep instead of 15.

Chance moves these scores by several parts. A state between the third and the fourth version, with only
some of the changes, got 148 of the same 156 right. Three of its eight misses were the bushing of
`fresh`: the model read "30 in diameter" as 30 inches. In twelve more tries each, that happened four
times with the third version and five times with the later state, so the 39 of 39 for `fresh` were
partly luck. Since the fourth version the tool says that sizes are in mm, so its scores are not
strictly comparable with the older ones.

With the fourth version, one attempt each at a cover, a bowl, an elbow and a standoff was wrong. The model had
built a countersink itself, 5.9 wide at the surface instead of 9; put a solid foot under a bowl that
was hollow already; made a pipe 30 too long; and let two bodies overlap by 0.001, a habit from other
CAD languages. The guide now says that `wide` of `csink=` is the diameter at the surface, and that
bodies may just touch.

With the fifth version, ten of 234 attempts were wrong. All ten were slips in the model's own geometry
or in how it read the description. None came from misunderstanding the language:

- The wall of a cone was measured square to its surface and not square to the axis (twice).
- The foot of a bowl filled the bowl, or stood out inside it (twice).
- An arc went the long way round, because a sign in its middle point was wrong.
- A bore ended inside the part, because its cylinder was centred and too short.
- A keyway lay beside the bore, and a flange pointed into its bend.
- A pocket with sharp corners cut through the rounded corners of a tray.
- A recess was moved out by 0.01 and so only 4.99 deep. This is the habit from other CAD languages
  again. A warning now names such steps and the face that they shifted.

Three fewer right in `next` than before is within chance: five of these ten were in it, and nothing
that had changed is used in their scripts. In 27 attempts the model sent more than one script. Three
times the language had reported an error, and eight times a warning said that a cut had missed, that a
body had come apart or that a thin skin was left; nine of these eleven were right in the end. In the
other 16 it looked at the result, corrected itself or sent the export on its own.

With the third version the model sent a second script more often than before. In 26 attempts it looked at the
answer first and then sent one more line for the export, which the first two versions did not allow.
In 12 attempts a script had a mistake that the model corrected itself, against 5 in the 117 attempts
with the second version.

## Run it again

```bash
cargo build --release -p kern-cli
```
```bash
cd tools/tokens && cargo run --release -- parts/*.kern parts/*.py parts/*.scad
```
```bash
cd tools/trial && cargo run --release -- ../../target/release/kern final.txt out --times 3
```

The last one starts the `claude` command and uses tokens of your account. If the account reaches a
limit, it says so and measures nothing.
