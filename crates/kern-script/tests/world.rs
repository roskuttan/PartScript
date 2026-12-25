//! Scripts in the world of a host: a shelf with boxes on it.
mod common;
use common::*;
use kern_script::world::{Call, Datum, Refusal, Thing};
use kern_script::{Options, Recorder, Report, Runner, Solid, Words, World, check_in};
use kern_math::{Frame, Vec2};
use kern_script::kernel::{Profile, Seg2};
use std::sync::{Arc, LazyLock};

static WORDS: LazyLock<Words> = LazyLock::new(|| Words::new(&[("item", "an item"), ("shelf", "a shelf")], "
item(name:str) item
items(name:str=) list
put(name:str,x:num|item,side:str=) +item
shelf shelf
shelf.items() list
shelf.front() shape
item.at(x:num|list=,y:num=) list/same
item.box() list
item.name(to:str=) str/same
item.beside(other:item,gap:num=) same
item.drop() +none
"));

#[derive(Default)]
struct Shelf { items: Vec<(String, f64, f64)>, calls: Vec<String> }

const ITEM: u8 = 0;
fn item(i: usize) -> Datum { Datum::Thing(Thing { kind: ITEM, id: i as u64 }) }
fn num(d: Option<Datum>) -> Option<f64> { if let Some(Datum::Num(x)) = d { Some(x) } else { None } }
fn text(d: Option<Datum>) -> Option<String> { if let Some(Datum::Text(s)) = d { Some(s.to_string()) } else { None } }
fn list(v: Vec<f64>) -> Datum { Datum::List(v.into_iter().map(Datum::Num).collect()) }

impl World for Shelf {
    fn words(&self) -> &'static Words { &WORDS }
    fn call(&mut self, mut c: Call) -> Result<Datum, Refusal> {
        self.calls.push(c.word().into());
        let bare = c.is_bare();
        let Some(Datum::Thing(Thing { kind: ITEM, id })) = c.on else {
            return Ok(match c.word() {
                "item" => {
                    let n = text(c.take("name")).unwrap();
                    item(self.items.iter().position(|i| i.0 == n).ok_or((format!("there is no item {n}"), "look at items()".to_string()))?)
                }
                "items" => Datum::List((0..self.items.len()).map(item).collect()),
                "put" => {
                    let x = match c.take("x") { Some(Datum::Thing(t)) => self.items[t.id as usize].1, d => num(d).unwrap() };
                    self.items.push((text(c.take("name")).unwrap(), x, 0.0));
                    item(self.items.len() - 1)
                }
                "front" => {
                    let p = [[0.0, 0.0], [4.0, 0.0], [4.0, 2.0], [0.0, 2.0]].map(|[x, y]| Vec2::new(x, y));
                    let outer = (0..4).map(|i| Seg2::Line { a: p[i], b: p[(i + 1) % 4] }).collect();
                    Datum::Shape(Arc::new(Profile { frame: Frame::WORLD, outer, holes: vec![] }))
                }
                _ => Datum::Thing(Thing { kind: 1, id: 0 }),
            });
        };
        let i = &mut self.items[id as usize];
        Ok(match c.word() {
            "at" if bare => list(vec![i.1, i.2]),
            "at" => {
                match c.take("x") { Some(Datum::List(l)) => { i.1 = num(l.first().cloned()).unwrap(); i.2 = num(l.get(1).cloned()).unwrap(); } d => { i.1 = num(d).unwrap_or(i.1); i.2 = num(c.take("y")).unwrap_or(i.2); } }
                item(id as usize)
            }
            "name" if bare => Datum::Text(i.0.as_str().into()),
            "name" => { i.0 = text(c.take("to")).unwrap(); item(id as usize) }
            "box" => list(vec![i.1, i.2, 1.0, 1.0]),
            _ => { i.0.clear(); Datum::None }
        })
    }
    fn show(&mut self, t: Thing, full: bool) -> String {
        if t.kind != ITEM { return "the shelf".into(); }
        let i = &self.items[t.id as usize];
        if full { format!("{} at {},{}", i.0, i.1, i.2) } else { i.0.clone() }
    }
}

fn go(src: &str) -> (Shelf, Report<Solid>) {
    let mut w = Shelf::default();
    w.items.push(("jar".into(), 1.0, 2.0));
    let r = Runner::new(Recorder::default()).run_in(&mut w, src, &Options::default());
    (w, r)
}

fn says(src: &str) -> String { go(src).1.to_string() }

#[test]
fn a_word_reads_and_sets() {
    let (w, r) = go("j=item(\"jar\")\nj.at\nj.at(5,6).name(\"pot\")\nprint(j,j.at[0],j.name)\nj");
    assert_eq!(r.to_string(), "j.at = [1,2]\npot 5 pot\nj: pot at 5,6\n");
    assert_eq!(w.items, [("pot".to_string(), 5.0, 6.0)]);
    // Each call is made once.
    assert_eq!(w.calls, ["item", "at", "at", "name", "at", "name"]);
}

#[test]
fn what_does_something_need_not_be_kept() {
    let (w, r) = go("put(\"a\",3)\nfor i in range(3):\n put(f\"b{i}\",i,side=\"left\").at(y=i)\nput(\"c\",item(\"jar\"))\nitem(\"a\").drop()\nput(\"last\",9)");
    assert_eq!(r.to_string(), "ok\n");
    assert_eq!(w.items.len(), 7);
    assert_eq!(w.items[3], ("b1".into(), 1.0, 1.0));
    // What only answers is printed, and the variable stays what it is.
    assert_eq!(says("s=shelf\ns.items\nitems()\nshelf\ns\nj=item(\"jar\")\nj.box\nj.name"), "s.items = [jar]\nitems() = [jar]\nshelf: the shelf\ns: the shelf\nj.box = [1,2,1,1]\njar\n");
}

#[test]
fn it_goes_with_the_rest_of_the_language() {
    let src = "def move(i,dx):\n i.at(i.at[0]+dx,0)\nj=item(\"jar\")\nmove(j,2)\nb=box(4,4,4).at(j.at[0],0,0)\nb.at(z=1)\nprint(j in items(),j==item(\"jar\"),j!=shelf,b.box[0])\nfor k in items(): k.at([7,8])\nj.at";
    assert_eq!(says(src), "True True True [1,-2,1]\nj.at = [7,8]\n");
    assert_eq!(says("shelf.front\nf=shelf.front\nf.extrude(3).volume"), "shelf.front = 2D shape, area 8, box [0,0,0]..[4,2,0]\nf.extrude(3).volume = 24\n");
}

#[test]
fn mistakes_get_the_usual_help() {
    for (src, want) in [
        ("item(\"cup\")", "line 1: there is no item cup\n  fix: look at items()\n"),
        ("itm(\"cup\")", "line 1: there is no function `itm`\n  fix: did you mean `item`?\n"),
        ("item(\"jar\").bix", "line 1: an item has no `.bix`\n  fix: did you mean .box?\n"),
        ("item(5)", "line 1: `name` of item must be text, not a number\n  fix: usage: item(name)\n"),
        ("put(\"a\",1,side=left)", "line 1: `side=` of put must be text, not a selector\n  fix: put the word in quotes\n"),
        ("shelf.at(1,2)", "line 1: a shelf has no `.at`\n  fix: it has items, front\n"),
        ("item(\"jar\").beside(shelf)", "line 1: `other` of beside must be an item, not a shelf\n  fix: usage: beside(other, gap=)\n"),
        ("item(\"jar\").beside", "line 1: `.beside` needs arguments\n  fix: write .beside(other, gap=)\n"),
        ("item(\"jar\").fillet(2)", "line 1: an item has no `.fillet`\n  fix: it has at, box, name, beside, drop\n"),
        ("shelv", "line 1: `shelv` is not defined\n  fix: did you mean `shelf`?\n"),
        ("x=item(\"jar\")+1", "line 1: `+` does not work on an item and a number\n  fix: check the two values\n"),
        ("put(\"a\",1).at(box(1,1,1).volume,box(1,1,1))", "line 1: `y` of at must be a number, not a body\n  fix: usage: at(x=, y=)\n"),
        ("s=item(\"none\")\ns.at(1,2)\nitem(\"no\")", "line 1: there is no item none\n  fix: look at items()\nline 3: there is no item no\n  fix: look at items()\n"),
    ] { assert_eq!(says(src), want, "{src}"); }
    // The checker alone finds what is wrong in any case, and nothing else.
    let checked = |src: &str| check_in(src, &WORDS).len();
    assert_eq!(checked("def f(a):\n a.at(1,2)\n a.box\n a.name(\"b\")\nitem(\"jar\").at(1,2)\nfor i in items():\n i.at(5,5)\n f(i)"), 0);
    assert_eq!(checked("j=item(\"jar\")\ndef f():\n j.at(1,2)\n j.name(\"x\")\nf()"), 0);
    assert_eq!(checked("item(\"jar\").at(1,2,3)\nitem()\nitems().at"), 2);
    assert_eq!(go("item()").0.calls.len(), 0);
}

#[test]
fn without_a_host_the_words_are_unknown() {
    assert_eq!(errors("item(\"jar\")").len(), 1);
    assert_eq!(WORDS.added(), ["item", "items", "put", "shelf", ".items", ".front", ".at", ".box", ".name", ".beside", ".drop"]);
}

#[test]
#[should_panic(expected = "`box` is there twice")]
fn a_word_of_the_language_cannot_be_replaced() { Words::new(&[], "box(w:num) num"); }
