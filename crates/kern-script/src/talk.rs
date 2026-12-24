//! Scripts that are sent one after another while somebody works on a part. Each can use the
//! variables of those before it, as the cells of a notebook do, and pieces of it can be replaced.
use crate::ast::Name;
use crate::check::{self, Names};
use crate::deep::{SOURCE_LEVELS, deep};
use crate::parse::{Parsed, parse_part};
use std::collections::{BTreeSet, HashSet};

/// So many scripts are remembered, and what they go on from.
const KEPT: usize = 100;

/// What was sent so far, and what of it the last script needs.
#[derive(Clone, Debug, Default)]
pub struct Talk {
    /// Every script, in the order in which they came.
    sent: Vec<Sent>,
    /// The places of those that run now: what the last one goes on from, and itself.
    now: Vec<usize>,
}

#[derive(Clone, Debug)]
struct Sent {
    text: String,
    names: Names,
    /// It ran without errors.
    ok: bool,
}

/// Where a script gets its variables.
#[derive(Default)]
struct Found {
    parts: BTreeSet<usize>,
    /// Set by a script that had an error.
    lost: BTreeSet<Name>,
    seen: HashSet<(Name, usize)>,
}

impl Found {
    fn all_there(&self) -> Result<(), String> {
        let (is, it) = match self.lost.len() { 0 => return Ok(()), 1 => ("is", "it"), _ => ("are", "them") };
        Err(format!("{} {is} not there, because the script that set {it} had an error\n  fix: correct that script first, with edit or by sending it again", quoted(self.lost.iter())))
    }
}

impl Talk {
    /// Only to be run: see [`Self::parts`] and [`Self::known`].
    pub fn restore(parts: Vec<String>, known: usize) -> Self {
        Self { now: (0..parts.len()).collect(), sent: parts.into_iter().enumerate().map(|(i, text)| Sent { text, names: Names::default(), ok: i < known }).collect() }
    }

    /// What runs, in this order.
    pub fn parts(&self) -> Vec<&str> { self.now.iter().map(|i| &*self.sent[*i].text).collect() }
    /// So many parts, from the first, ran before; what they print and export was told then.
    pub fn known(&self) -> usize { self.now.iter().take_while(|i| self.sent[**i].ok).count() }

    /// A new script. Variables that it uses but does not set come from the scripts before it, each
    /// from the latest that sets it. If there are any, this is said in a few words, because the
    /// sender may not have meant it.
    ///
    /// An error, and no change, if the latest one did not run: an older value would surely be
    /// the wrong one.
    pub fn send(&mut self, next: &str) -> Result<Option<String>, String> {
        let names = names(next);
        let mut found = Found::default();
        for n in &names.needs { self.find(n, self.sent.len(), &mut found); }
        found.all_there()?;
        let older = names.needs.iter().filter(|n| self.setter(n, self.sent.len()).is_some_and(|i| !self.now.contains(&i)));
        let from = match older.clone().count() {
            _ if found.parts.is_empty() => None,
            0 if self.known() < self.now.len() => Some("goes on from what ran before the error".into()),
            0 => Some("goes on from the script before".into()),
            _ => Some(format!("uses {} from an earlier script", quoted(older))),
        };
        // Nothing is left to use of one that only asked something.
        if self.sent.last().is_some_and(|s| s.names.sets.is_empty()) { self.sent.pop(); }
        self.now = found.parts.into_iter().chain([self.sent.len()]).collect();
        self.sent.push(Sent { text: next.into(), names, ok: false });
        self.forget();
        Ok(from)
    }

    /// The latest script before the one at `end` that gives `name` a value. One that had an error
    /// while it only changed the value left it as it was.
    fn setter(&self, name: &Name, end: usize) -> Option<usize> {
        self.sent[..end].iter().rposition(|s| s.names.sets.contains(name) && (s.ok || !s.names.needs.contains(name)))
    }

    /// Adds what it takes to give `name` the value that it has at `end`.
    fn find(&self, name: &Name, end: usize, to: &mut Found) {
        if !to.seen.insert((name.clone(), end)) { return; }
        let Some(i) = self.setter(name, end) else { return };
        let s = &self.sent[i];
        if !s.ok { to.lost.insert(name.clone()); return; }
        if to.parts.insert(i) { for n in &s.names.needs { self.find(n, i, to); } }
        // A function uses the values at the time of its call.
        for n in s.names.inside.get(name).into_iter().flatten() { self.find(n, end, to); }
    }

    /// Drops the oldest script that no other goes on from, if there are too many.
    fn forget(&mut self) {
        while self.sent.len() > KEPT && let Some(i) = self.unused() {
            self.sent.remove(i);
            for k in &mut self.now { *k -= usize::from(*k > i); }
        }
    }

    fn unused(&self) -> Option<usize> {
        let mut used: BTreeSet<usize> = self.now.iter().copied().collect();
        for (k, s) in self.sent.iter().enumerate() { used.extend(s.names.outside().filter_map(|n| self.setter(n, k))); }
        (0..self.sent.len()).find(|i| !used.contains(i))
    }

    /// Replaces pieces of the text. Each must occur exactly once in the last script that has it,
    /// where those that ran last come first. Then these run again, with what they need now.
    /// After an error nothing is changed.
    pub fn edit(&mut self, edits: &[(&str, &str)]) -> Result<(), String> {
        let Some(last) = self.now.last().copied() else { return Err("there is no script yet; send it with run".into()) };
        let mut to = self.clone();
        let mut hit = BTreeSet::new();
        for (i, (old, new)) in edits.iter().enumerate() {
            let has = |k: &usize| !old.is_empty() && to.sent[*k].text.contains(old);
            let of = self.now.iter().copied().rfind(has).or_else(|| (0..to.sent.len()).rfind(has));
            let n = of.map_or(0, |k| to.sent[k].text.matches(old).count());
            let (Some(k), 1) = (of, n) else { return Err(format!("edit {}: `{old}` occurs {n} times in the script, nothing was changed", i + 1)) };
            to.sent[k].text = to.sent[k].text.replacen(old, new, 1);
            hit.insert(k);
        }
        for k in &hit { let s = &mut to.sent[*k]; s.names = names(&s.text); }
        // What runs again now can set something, also after an error before.
        for k in hit.iter().chain(&self.now) { to.sent[*k].ok = true; }
        let mut run = hit.clone();
        if hit.iter().any(|k| self.now.contains(k)) { run.insert(last); }
        let mut found = Found::default();
        for k in &run { for n in &to.sent[*k].names.needs { to.find(n, *k, &mut found); } }
        found.all_there()?;
        run.extend(found.parts);
        // From the first change on everything is told again.
        let first = hit.first().copied().unwrap_or(usize::MAX);
        for (k, s) in to.sent.iter_mut().enumerate() { s.ok = self.sent[k].ok && !(k >= first && run.contains(&k)); }
        if !hit.is_empty() { to.now = run.into_iter().collect(); }
        *self = to;
        Ok(())
    }

    /// To be told after each run: whether it had no errors.
    pub fn ran(&mut self, ok: bool) { if ok { for i in &self.now { self.sent[*i].ok = true; } } }
}

fn names(src: &str) -> Names { deep(SOURCE_LEVELS, || check::names(&parse_part(src, 0, 1))).unwrap_or_default() }

/// A few names, for a message.
fn quoted<'n>(names: impl Iterator<Item = &'n Name>) -> String {
    let names: Vec<&Name> = names.collect();
    let v: Vec<String> = names.iter().take(3).map(|n| format!("`{n}`")).collect();
    match (&v[..], names.len()) { ([one], _) => one.clone(), ([a, b], _) => format!("{a} and {b}"), (_, 3) => format!("{}, {} and {}", v[0], v[1], v[2]), (_, n) => format!("{} and {} more", v.join(", "), n - 3) }
}

/// The parts as one text, and where each starts: its first byte and its first line.
pub(crate) struct Whole { pub src: String, pub starts: Vec<(usize, u32)> }

impl Whole {
    pub fn new<S: AsRef<str>>(parts: &[S]) -> Self {
        let mut w = Self { src: String::with_capacity(parts.iter().map(|p| p.as_ref().len() + 1).sum()), starts: vec![] };
        if parts.is_empty() { w.starts.push((0, 1)); }
        let mut line = 1;
        for p in parts {
            if !w.starts.is_empty() { w.src.push('\n'); }
            w.starts.push((w.src.len(), line));
            w.src.push_str(p.as_ref());
            line += 1 + p.as_ref().bytes().filter(|b| *b == b'\n').count() as u32;
        }
        w
    }

    /// Each part by itself, so that a bracket left open in one does not swallow the next.
    pub fn parse(&self) -> Parsed {
        let mut all = Parsed::default();
        for i in 0..self.starts.len() {
            let (text, from, line) = self.text(i);
            let p = parse_part(text, from, line);
            all.stmts.extend(p.stmts);
            all.errors.extend(p.errors);
            all.lost.extend(p.lost);
        }
        all
    }

    /// Everything up to the end of the part with this number, and its first byte and line.
    pub fn text(&self, part: usize) -> (&str, usize, u32) {
        let (from, line) = self.starts[part];
        (&self.src[..self.starts.get(part + 1).map_or(self.src.len(), |n| n.0 - 1)], from, line)
    }

    /// The part that a line belongs to.
    pub fn part(&self, line: u32) -> usize { self.starts.partition_point(|s| s.1 <= line).max(1) - 1 }

    /// Lines before the part with this number.
    pub fn before(&self, part: usize) -> u32 { self.starts.get(part).map_or(u32::MAX, |s| s.1 - 1) }

    /// The text of a line, short enough for a message.
    pub fn line(&self, n: u32) -> String {
        let l = self.src.lines().nth(n.max(1) as usize - 1).unwrap_or("").trim();
        if l.chars().count() > 60 { l.chars().take(57).chain("...".chars()).collect() } else { l.into() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BEFORE: &str = "goes on from the script before";
    const EARLIER: &str = "from an earlier script";
    const NONE: &str = "";

    /// Sends a script and runs it: what is said about it, and everything that runs.
    fn go(t: &mut Talk, next: &str, ok: bool) -> (String, String) {
        let said = t.send(next).expect(next).unwrap_or_default();
        assert_eq!((t.known() + 1, t.parts().last()), (t.parts().len(), Some(&next)));
        t.ran(ok);
        (said, t.parts().join("|"))
    }

    #[test]
    fn a_script_goes_on_from_what_it_needs() {
        let mut t = Talk::default();
        assert_eq!(go(&mut t, "b=box(1,1,1)\nr=2", true).0, NONE);
        for next in ["b.volume", "b-=c", "print(r+1)", "def f(x): return x*r", "b=b.at(1)", "b"] { assert_eq!(go(&mut t.clone(), next, true), (BEFORE.into(), format!("b=box(1,1,1)\nr=2|{next}"))); }
        for next in ["b=box(2,2,2)\nb.volume", "print(x)", "c=sphere(1)", "def f(b): return b", "print([b for b in [1,2]])"] { assert_eq!(go(&mut t.clone(), next, true), (NONE.into(), next.into())); }
        // Questions are not carried along, and an error takes back only the script that has it.
        go(&mut t, "b.volume", true);
        go(&mut t, "b.fillet(9)\nc=3", false);
        assert_eq!(go(&mut t, "b.fillet(.1)", true), ("goes on from what ran before the error".into(), "b=box(1,1,1)\nr=2|b.fillet(.1)".into()));
    }

    #[test]
    fn the_latest_value_counts() {
        let mut t = Talk::default();
        go(&mut t, "h=10\nb=box(h,h,h)", true);
        assert_eq!(go(&mut t, "h=20\nc=sphere(5)", true).0, NONE);
        assert_eq!(go(&mut t, "b.fillet(1,Z)", true), (format!("uses `b` {EARLIER}"), "h=10\nb=box(h,h,h)|b.fillet(1,Z)".into()));
        // Not the one that the script before went on from.
        assert_eq!(go(&mut t.clone(), "c.at(z=h)", true), (format!("uses `c` and `h` {EARLIER}"), "h=20\nc=sphere(5)|c.at(z=h)".into()));
        assert_eq!(go(&mut t.clone(), "b.at(z=h)", true), (format!("uses `h` {EARLIER}"), "h=10\nb=box(h,h,h)|h=20\nc=sphere(5)|b.fillet(1,Z)|b.at(z=h)".into()));
        // A function takes the values of the time at which it is called.
        go(&mut t, "w=2\ndef post(): return cylinder(w,9)\ndef two(): return post()+post().at(w)\np=post()", true);
        go(&mut t, "w=3", true);
        assert!(!go(&mut t.clone(), "p.volume", true).1.contains("w=3"));
        assert!(go(&mut t.clone(), "two()", true).1.ends_with("|w=3|two()"));
        go(&mut t, "q=two()", true);
        go(&mut t, "w=4", true);
        assert!(go(&mut t.clone(), "q", true).1.ends_with("|w=3|q=two()|q"));
        go(&mut t, "def f(n): return 1 if n<2 else n*f(n-1)", true);
        assert_eq!(go(&mut t, "f(3)", true).1, "def f(n): return 1 if n<2 else n*f(n-1)|f(3)");
    }

    /// Bodies are often called `outer` and `inner`, which also mean selectors.
    #[test]
    fn a_name_of_a_selector_can_be_a_variable() {
        let mut t = Talk::default();
        go(&mut t, "outer=box(4,4,4)\ntop=box(2,2,4)", true);
        for next in ["b=outer-top", "outer.volume", "top", "c=box(1,1,1)&outer", "export([outer,top],\"a.step\")", "print(outer)", "c=box(1,1,1).cut(outer)", "c=box(1,1,1).on(outer,top)", "outer.fillet(1,top)", "p=[top]", "p=outer", "def f(): return outer.volume", "print(outer if 1 else 2)"] {
            assert_eq!(go(&mut t.clone(), next, true).0, BEFORE, "{next}");
        }
        for change in ["fillet(.1,outer)", "fillet(.1,[top,inner])", "hole(.2,on=top)", "edges(top and not outer).count", "edges(top&outer)", "shell(.1,top if 1 else bottom)", "chamfer(.1,z=1,outer|line)", "faces=top"] {
            assert_eq!(go(&mut t.clone(), &format!("b=box(1,1,1)\nb.{change}"), true).0, NONE, "{change}");
        }
    }

    #[test]
    fn what_a_script_with_an_error_set_is_not_there() {
        let mut t = Talk::default();
        let why = |n: &str, it: &str| Err(format!("{n} not there, because the script that set {it} had an error\n  fix: correct that script first, with edit or by sending it again"));
        go(&mut t, "a=1\nb=box(a,a,a)", true);
        go(&mut t, "b=box(1,1)\nc=2\ntop=3\nd=4", false);
        // The older value would be the wrong one, whatever else is needed or sent.
        assert_eq!(t.send("b.volume"), why("`b` is", "it"));
        assert_eq!(t.send("print(d,b,a,top,c)"), why("`b`, `c`, `d` and 1 more are", "them"));
        assert_eq!(t.parts(), ["b=box(1,1)\nc=2\ntop=3\nd=4"]);
        assert_eq!(go(&mut t, "e=a", true), (format!("uses `a` {EARLIER}"), "a=1\nb=box(a,a,a)|e=a".into()));
        assert_eq!(t.send("print(b,e)"), why("`b` is", "it"));
        go(&mut t, "b=box(3,3,3)", true);
        assert_eq!(go(&mut t, "print(b,a)", true).1, "a=1\nb=box(a,a,a)|b=box(3,3,3)|print(b,a)");
        // The same after a change further up.
        t.edit(&[("a=1", "a=(")]).unwrap();
        t.ran(false);
        assert_eq!(t.send("e.volume"), why("`a` is", "it"));
        t.edit(&[("a=(", "a=2")]).unwrap();
        t.ran(true);
        assert_eq!(go(&mut t, "e", true).1, "a=2\nb=box(a,a,a)|e=a|e");
        // Also on lines that are no script. What they only change or use stays.
        for (bad, gone) in [("a=(e", "a"), ("a,x=2 3", "a"), ("def a(x: return 1", "a"), ("if 1 2:\n a=2", "a"), ("x=box(1,\na=2", "a"), ("if 1:\n x=box(1,\n a=2", "a"), ("x=box(1,\n a=2", ""), ("a+=(", ""), ("print(a", ""), ("x=(a", "")] {
            let mut t = t.clone();
            go(&mut t, bad, false);
            assert_eq!(t.send("print(a)").is_err(), gone == "a", "{bad}");
        }
    }

    #[test]
    fn old_scripts_are_forgotten() {
        let mut t = Talk::default();
        go(&mut t, "a=1", true);
        go(&mut t, "b=a", true);
        for i in 0..2 * KEPT { assert_eq!(go(&mut t, &format!("v{i}={i}\nv{i}"), true).0, NONE); }
        assert_eq!((t.sent.len(), t.now[0]), (KEPT, KEPT - 1));
        for old in ["a", "b", "v0"] { assert_eq!(go(&mut t.clone(), &format!("print({old})"), false).0, NONE); }
        assert_eq!(go(&mut t, &format!("print(v{},v{})", KEPT + 5, KEPT + 6), true).0, format!("uses `v{}` and `v{}` {EARLIER}", KEPT + 5, KEPT + 6));
        // Not one that others go on from.
        let mut t = Talk::default();
        go(&mut t, "v=0", true);
        for i in 1..=2 * KEPT { assert_eq!(go(&mut t, &format!("v+={i}"), true).1.split('|').count(), i + 1); }
    }

    #[test]
    fn edits_find_the_last_part_that_has_the_text() {
        let mut t = Talk::default();
        assert_eq!(t.edit(&[("a", "b")]), Err("there is no script yet; send it with run".into()));
        go(&mut t, "a=1\nb=box(a,a,a)", true);
        go(&mut t, "b.at(1)\nb", true);
        let mut u = t.clone();
        u.edit(&[("at(1)", "at(2)")]).unwrap();
        assert_eq!((u.parts()[1], u.known()), ("b.at(2)\nb", 1));
        u.edit(&[("a=1", "a=3"), ("at(2)", "at(4)")]).unwrap();
        assert_eq!((u.parts(), u.known()), (vec!["a=3\nb=box(a,a,a)", "b.at(4)\nb"], 0));
        for (old, n) in [("", 0), ("zz", 0), ("b", 2)] { assert_eq!(u.edit(&[("a=3", "a=9"), (old, "x")]), Err(format!("edit 2: `{old}` occurs {n} times in the script, nothing was changed"))); }
        assert_eq!(u.parts()[0], "a=3\nb=box(a,a,a)");
    }

    #[test]
    fn edits_reach_scripts_before_the_last_one() {
        let mut t = Talk::default();
        go(&mut t, "a=1\nb=box(a,a,a)", true);
        go(&mut t, "c=b\nc.fillet(9)", false);
        go(&mut t, "x=1", true);
        assert!(t.send("c.volume").is_err());
        // The one with the error runs, and what it needs, but nothing that came later.
        t.edit(&[("fillet(9)", "fillet(.1)")]).unwrap();
        assert_eq!((t.parts(), t.known()), (vec!["a=1\nb=box(a,a,a)", "c=b\nc.fillet(.1)"], 1));
        assert!(t.clone().send("c.volume").is_err());
        t.ran(true);
        assert_eq!(go(&mut t, "c.volume", true), ("goes on from the script before".into(), "a=1\nb=box(a,a,a)|c=b\nc.fillet(.1)|c.volume".into()));
        // The values after a change are the new ones, whatever was sent since.
        go(&mut t, "x", true);
        t.edit(&[("a=1", "a=5")]).unwrap();
        assert_eq!((t.parts(), t.known()), (vec!["a=5\nb=box(a,a,a)"], 0));
        t.ran(true);
        assert!(go(&mut t, "c.volume", true).1.starts_with("a=5"));
        // An edit can change what a script needs.
        go(&mut t, "z=1/0", false);
        go(&mut t, "d=box(a,1,1)", true);
        t.edit(&[("a,1,1", "x,1,1")]).unwrap();
        assert_eq!((t.parts(), t.known()), (vec!["x=1", "d=box(x,1,1)"], 1));
        t.ran(true);
        go(&mut t, "d.volume", true);
        assert!(t.edit(&[("x,1,1", "z,1,1")]).unwrap_err().starts_with("`z` is not there"));
        assert_eq!(t.parts(), ["x=1", "d=box(x,1,1)", "d.volume"]);
        // Both at once.
        t.edit(&[("1/0", "7"), ("x,1,1", "z,1,1")]).unwrap();
        assert_eq!((t.parts(), t.known()), (vec!["z=7", "d=box(z,1,1)", "d.volume"], 0));
    }

    #[test]
    fn lines_and_parts() {
        let w = Whole::new(&["a=1\n", "b=(2\nc=3", "d=4"]);
        assert_eq!(w.src, "a=1\n\nb=(2\nc=3\nd=4");
        assert_eq!(w.starts, [(0, 1), (5, 3), (14, 5)]);
        assert_eq!([1, 2, 3, 4, 5, 9].map(|l| w.part(l)), [0, 0, 1, 1, 2, 2]);
        let p = w.parse();
        // The open bracket is an error of its own line only.
        assert_eq!(p.errors.iter().map(|e| e.line).collect::<Vec<_>>(), [3]);
        assert_eq!(p.stmts.iter().map(|s| s.line).collect::<Vec<_>>().last(), Some(&5));
    }
}
