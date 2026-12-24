# The kernel and our changes to it

All geometry comes from [OCCT-Rust](https://github.com/Thrivima-Labs/OCCT-Rust), Thrivima's port of
Open CASCADE Technology 8.0.2 to Rust. PartScript uses the public revision named in `Cargo.toml`
and adds the changes in `patches/`. They are meant for OCCT-Rust itself. The first two are in it since
[pull request 1](https://github.com/Thrivima-Labs/OCCT-Rust/pull/1) was merged, so the numbers here
start at 3. Once all are in, this folder goes away.

| Patches | What they do |
|---|---|
| `0003`, `0004` | volumes of swept surfaces at least as exact as in OCCT |
| `0005` to `0008` | sines and cosines computed in Rust in nearly all places, so that results depend less on the computer |
| `0009` | the same shape on every run |
| `0010` | draft every wall by its own angle |
| `0011` to `0013` | rounds of whole rings, round solids with one face |
| `0014`, `0015` | rounds and chamfers at the rim of blocks and cylinders |
| `0016` | read faces of bent tubes from STEP files |
| `0017` | rounds and chamfers at bosses and balls |
| `0018`, `0021` | draw edges and faces of moved shapes where they are |
| `0019` | volumes on every processor core |
| `0020` | rounds and chamfers in almost half the time |
| `0022` | mark the outline of a face, not a hole in it, as its outer bound in STEP files |

`setup.sh` fetches the public revision into `.kernel` (about 30 MB), applies the patches in order and
compares the result with `expected-tree`, the git tree that was tested. `[patch]` in `Cargo.toml`
makes cargo use it. Run it once after cloning, and again after a patch or the revision changed.

**Licence.** The patches change OCCT-Rust, so they have its licence: LGPL-2.1-only
([text](LICENSE-LGPL-2.1.txt)) with the Open CASCADE exception 1.0
([text](OCCT_LGPL_EXCEPTION.txt)). One of them adds `occt-libm`, translated from glibc, under
LGPL-2.1-or-later.
