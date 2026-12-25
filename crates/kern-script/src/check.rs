//! Finds mistakes without running anything: unknown names and methods, wrong arguments,
//! results that go nowhere. Types are tracked loosely: only what is wrong on every path is
//! an error, and the evaluator checks the rest.
use crate::ast::*;
use crate::deep::{SOURCE_LEVELS, deep, no_thread};
use crate::diag::Diag;
use crate::eval::{constant, rebound, unknown_function, unknown_method, unknown_name};
use crate::parse::{self, Parsed};
use crate::sig::{self, Need, Sig, Slot, Ty, Words};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

/// All mistakes that can be found without running the script, by line.
pub fn check(src: &str) -> Vec<Diag> { check_in(src, Words::core()) }

/// The same for a script that also uses the words of a host.
pub fn check_in(src: &str, words: &Words) -> Vec<Diag> { deep(SOURCE_LEVELS, || check_parsed(words, &parse::parse_here(src), |_| 0)).unwrap_or_else(|| vec![no_thread()]) }

/// `part` tells to which part of the script a line belongs.
pub(crate) fn check_parsed(words: &Words, p: &Parsed, part: impl Fn(u32) -> usize) -> Vec<Diag> {
    let mut errors = look(words, p, part).errors;
    errors.sort();
    errors.dedup();
    errors
}

/// What a script does with names.
#[derive(Clone, Debug, Default)]
pub(crate) struct Names {
    /// They hold something else after it.
    pub sets: BTreeSet<Name>,
    /// They need a value before it.
    pub needs: BTreeSet<Name>,
    /// What each of its functions uses from outside.
    pub inside: BTreeMap<Name, BTreeSet<Name>>,
}

impl Names {
    /// All that may come from other scripts.
    pub fn outside(&self) -> impl Iterator<Item = &Name> { self.needs.iter().chain(self.inside.values().flatten()) }
}

pub(crate) fn names(p: &Parsed) -> Names {
    let words = Words::core();
    let mut names = look(words, p, |_| 0).names;
    names.sets.clone_from(&p.unset);
    assigned(&p.stmts, &mut names.sets);
    rebound(words, &p.stmts, &mut names.sets);
    names
}

fn look<'a>(words: &'a Words, p: &'a Parsed, part: impl Fn(u32) -> usize) -> Checker<'a> {
    let mut later = BTreeSet::new();
    assigned(&p.stmts, &mut later);
    let mut c = Checker { words, hosted: false, env: HashMap::new(), defs: HashMap::new(), later, lost: &p.lost, def: None, shown: false, names: Names::default(), errors: p.errors.clone() };
    for i in 0..p.stmts.len() {
        c.shown = shown(&p.stmts, i, &part);
        c.stmt(&p.stmts[i]);
    }
    c
}

/// Whether the value of a statement is shown even if nothing keeps it: that of the last one of
/// each part.
pub(crate) fn shown(all: &[Stmt], i: usize, part: impl Fn(u32) -> usize) -> bool {
    matches!(all[i].kind, StmtKind::Expr(_)) && all.get(i + 1).is_none_or(|n| part(n.line) != part(all[i].line))
}

struct Checker<'a> {
    words: &'a Words,
    /// The outermost method of the last expression may be one of the host.
    hosted: bool,
    env: HashMap<Name, Ty>,
    defs: HashMap<Name, Arc<Def>>,
    /// Everything assigned at the top level, anywhere in the script.
    later: BTreeSet<Name>,
    lost: &'a BTreeSet<Name>,
    /// The function that the statement belongs to.
    def: Option<Name>,
    /// The value of this statement is shown, so it need not be kept.
    shown: bool,
    names: Names,
    errors: Vec<Diag>,
}

impl Checker<'_> {
    fn err(&mut self, line: u32, m: impl Into<String>, f: impl Into<String>) { self.errors.push(Diag::new(line, m).fix(f)); }

    /// Assigned on some path only, or in an earlier round of a loop: may be anything.
    fn blur(&mut self, body: &[Stmt], new_too: bool) {
        let mut names = BTreeSet::new();
        assigned(body, &mut names);
        rebound(self.words, body, &mut names);
        for n in names { if new_too || self.env.contains_key(&n) { self.env.insert(n, Ty::ANY); } }
    }

    fn block(&mut self, body: &[Stmt]) { for s in body { self.stmt(s); } }

    /// Changing a variable needs one that exists in this function.
    fn changes(&mut self, line: u32, n: &Name) {
        if self.env.contains_key(n) || self.lost.contains(n) { return; }
        if self.def.is_some() && self.later.contains(n) { self.err(line, format!("`{n}` is defined outside this function, so it cannot be changed here"), format!("pass {n} in as a parameter and return the result")); }
        else { self.names.needs.insert(n.clone()); self.err(line, format!("`{n}` has no value yet"), format!("start with {n} = ...")); }
        self.env.insert(n.clone(), Ty::ANY);
    }

    fn stmt(&mut self, s: &Stmt) {
        match &s.kind {
            StmtKind::Assign { vars, value } => {
                let t = self.expr(value);
                match &vars[..] { [v] => { self.env.insert(v.clone(), t); } _ => for v in vars { self.env.insert(v.clone(), Ty::ANY); } }
            }
            StmtKind::Same { vars, value } => { let t = self.expr(value); for v in vars { self.env.insert(v.clone(), t); } }
            StmtKind::Aug { var, op, value } => {
                let t = self.expr(value);
                self.changes(s.line, var);
                let old = self.env.get(var).copied().unwrap_or(Ty::ANY);
                self.env.insert(var.clone(), bin_type(*op, old, t));
            }
            StmtKind::SetIndex { var, index, value } => { self.expr(index); self.expr(value); self.changes(s.line, var); }
            StmtKind::Expr(e) => self.expr_stmt(e),
            StmtKind::If { arms, other } => {
                for (cond, _) in arms { self.expr(cond); }
                for (_, body) in arms { self.blur(body, false); }
                self.blur(other, false);
                for (_, body) in arms { self.block(body); }
                self.block(other);
                for (_, body) in arms { self.blur(body, true); }
                self.blur(other, true);
            }
            StmtKind::For { vars, iter, body } => {
                let t = self.expr(iter);
                if !t.meets(Ty::LIST) { self.err(iter.line, format!("`for` cannot loop over {}", self.words.text(t)), "write `for i in range(n):` or loop over a list"); }
                for v in vars { self.env.insert(v.clone(), Ty::ANY); }
                self.blur(body, true);
                self.block(body);
                self.blur(body, true);
            }
            StmtKind::While { cond, body } => { self.expr(cond); self.blur(body, true); self.block(body); self.blur(body, true); }
            StmtKind::Def(d) => {
                for (_, e) in &d.params { if let Some(e) = e { self.expr(e); } }
                self.env.insert(d.name.clone(), Ty::ANY);
                self.defs.insert(d.name.clone(), d.clone());
                let outer = std::mem::replace(&mut self.env, d.params.iter().map(|p| (p.0.clone(), Ty::ANY)).collect());
                self.def = Some(d.name.clone());
                self.block(&d.body);
                self.def = None;
                self.env = outer;
            }
            StmtKind::Return(e) => { if let Some(e) = e { self.expr(e); } }
            StmtKind::Assert(e) => { self.expr(e); }
            StmtKind::Break | StmtKind::Continue | StmtKind::Pass => {}
        }
    }

    fn expr_stmt(&mut self, e: &Expr) {
        let t = self.expr(e);
        let solid = Ty::BODY.or(Ty::SHAPE).or(Ty::PATH);
        match &e.kind {
            Kind::Method { name, .. } => {
                let changes = t.meets(solid) && t != Ty::ANY || matches!(&**name, "append" | "around");
                // The host's own things change by themselves, whatever holds them.
                if !changes || self.hosted { return; }
                match e.root_var() {
                    Some(v) => { self.changes(e.line, v); self.env.insert(v.clone(), t); }
                    None if self.shown => {}
                    None => self.err(e.line, "the result of this line is not kept", "write `name = ...`"),
                }
            }
            Kind::Name(_) => {}
            _ if !self.shown && solid.0 & t.0 == t.0 && t != Ty::NEVER => self.err(e.line, "the result of this line is not kept", "write `name = ...`"),
            _ => {}
        }
    }

    /// Whether a name can only mean a selector here, unless an earlier script sets it.
    fn word(&self, e: &Expr) -> Option<Name> {
        let Kind::Name(n) = &e.kind else { return None };
        let set = self.env.contains_key(n) || self.lost.contains(n) || self.def.is_some() && self.later.contains(n);
        (!set && sig::is_word(n)).then(|| n.clone())
    }

    /// An expression where a selector may stand. A word is one there, even if an earlier script has
    /// a variable of that name; anywhere else it would have to be that variable.
    fn choice(&mut self, e: &Expr) -> Ty {
        if self.word(e).is_some() { return Ty::SEL; }
        match &e.kind {
            Kind::List(v) => { for e in v { self.choice(e); } Ty::LIST }
            Kind::If { cond, yes, no } => { self.expr(cond); self.choice(yes).or(self.choice(no)) }
            Kind::Bin(BinOp::And, a, b) => { let (a, b) = (self.choice(a), self.choice(b)); bin_type(BinOp::And, a, b) }
            _ => self.expr(e),
        }
    }

    /// It turned out that no selector may stand there.
    fn value(&mut self, e: &Expr) {
        if let Some(n) = self.word(e) { self.need(&n); }
        match &e.kind { Kind::List(v) => v.iter().for_each(|e| self.value(e)), Kind::If { yes: a, no: b, .. } | Kind::Bin(BinOp::And, a, b) => { self.value(a); self.value(b); } _ => {} }
    }

    fn need(&mut self, n: &Name) {
        self.names.needs.insert(n.clone());
        self.inside(n);
    }

    fn inside(&mut self, n: &Name) { if let Some(d) = &self.def { self.names.inside.entry(d.clone()).or_default().insert(n.clone()); } }

    fn name(&mut self, line: u32, n: &Name) -> Ty {
        if let Some(t) = self.env.get(n) { return *t; }
        if self.lost.contains(n) || self.def.is_some() && self.later.contains(n) { self.inside(n); return Ty::ANY; }
        if let Some(v) = constant(n) { return v.ty(); }
        if let Some(s) = self.words.constant(n) { return s.ret; }
        self.need(n);
        if sig::is_word(n) { return Ty::SEL; }
        if self.later.contains(n) { self.err(line, format!("`{n}` is used before it is assigned"), "move the assignment up"); }
        else { let fix = unknown_name(self.words, n, self.env.keys().take(1000).map(|k| &**k)); self.err(line, format!("`{n}` is not defined"), fix); }
        // Once is enough.
        self.env.insert(n.clone(), Ty::ANY);
        Ty::ANY
    }

    fn args<'e>(&mut self, args: &'e [Arg]) -> Vec<(Option<&'e str>, Ty)> { args.iter().map(|a| (a.name.as_deref(), self.choice(&a.value))).collect() }

    /// Whether the arguments fit. Words count as selectors only where the function takes them.
    fn fits(&mut self, line: u32, s: &Sig, args: &[Arg], given: &[(Option<&str>, Ty)]) {
        let slots = sig::assign(self.words, s, given);
        let selects = |i: usize| slots.as_ref().is_ok_and(|v| match v[i] { Slot::Rest => s.selects, Slot::Param(k) => s.params[k].ty.meets(Ty::SEL) && s.params[k].ty != Ty::ANY, Slot::Filter(_) | Slot::Label => false });
        for (i, a) in args.iter().enumerate() { if !selects(i) { self.value(&a.value); } }
        if let Err((m, f)) = slots { self.err(line, m, f); }
    }

    fn expr(&mut self, e: &Expr) -> Ty {
        let line = e.line;
        match &e.kind {
            Kind::Num(_) => Ty::NUM,
            Kind::Str(_) => Ty::STR,
            Kind::Bool(_) => Ty::BOOL,
            Kind::None => Ty::NONE,
            Kind::Name(n) => self.name(line, n),
            Kind::FStr(_) => { e.for_each_child(&mut |c| { self.expr(c); }); Ty::STR }
            Kind::List(_) => { e.for_each_child(&mut |c| { self.expr(c); }); Ty::LIST }
            Kind::Comp { elt, clauses } => {
                let mut saved = vec![];
                for c in clauses {
                    match c {
                        Clause::For { vars, iter } => {
                            let t = self.expr(iter);
                            if !t.meets(Ty::LIST) { self.err(line, format!("`for` cannot loop over {}", self.words.text(t)), "write `for i in range(n)` or loop over a list"); }
                            for v in vars { saved.push((v.clone(), self.env.insert(v.clone(), Ty::ANY))); }
                        }
                        Clause::If(c) => { self.expr(c); }
                    }
                }
                self.expr(elt);
                for (n, t) in saved.into_iter().rev() { match t { Some(t) => { self.env.insert(n, t); } None => { self.env.remove(&n); } } }
                Ty::LIST
            }
            Kind::Neg(a) => self.expr(a),
            Kind::Filter(_, a) => { self.expr(a); Ty::SEL }
            Kind::Not(a) => { let t = self.choice(a); if selects(t) { Ty::SEL } else if t.meets(Ty::SEL) { Ty::ANY } else { Ty::BOOL } }
            Kind::And(v) | Kind::Or(v) => { let t: Vec<Ty> = v.iter().map(|e| self.choice(e)).collect(); if selects(t[0]) { Ty::SEL } else if t.iter().all(|t| *t == Ty::BOOL) { Ty::BOOL } else { Ty::ANY } }
            Kind::Bin(op, a, b) => { let (a, b) = (self.expr(a), self.expr(b)); bin_type(*op, a, b) }
            Kind::Cmp(..) => { e.for_each_child(&mut |c| { self.expr(c); }); Ty::BOOL }
            Kind::If { cond, yes, no } => { self.expr(cond); self.expr(yes).or(self.expr(no)) }
            Kind::Call { name, args } => self.call(line, name, args),
            Kind::Method { recv, name, args } => self.method(line, recv, name, args.as_deref()),
            Kind::Index(..) => { e.for_each_child(&mut |c| { self.expr(c); }); Ty::ANY }
            Kind::Slice(..) => { e.for_each_child(&mut |c| { self.expr(c); }); Ty::LIST }
        }
    }

    fn call(&mut self, line: u32, name: &Name, args: &[Arg]) -> Ty {
        let given = self.args(args);
        let built_in = self.words.function(name).filter(|_| !self.defs.contains_key(name) && !(self.def.is_some() && self.later.contains(name)));
        if let Some(s) = built_in { self.fits(line, s, args, &given); return s.ret; }
        for a in args { self.value(&a.value); }
        if self.later.contains(name) { self.inside(name); }
        if let Some(d) = self.defs.get(name) {
            if self.env.get(name).is_some_and(|t| *t != Ty::ANY) { return Ty::ANY; }
            let names: Vec<Option<&str>> = given.iter().map(|a| a.0).collect();
            if let Err((m, f)) = sig::assign_def(d, &names) { self.err(line, m, f); }
            return Ty::ANY;
        }
        if self.later.contains(name) || self.lost.contains(name) || self.env.contains_key(name) {
            if self.def.is_none() && self.later.contains(name) && !self.env.contains_key(name) { self.need(name); self.err(line, format!("`{name}` is called before its `def`"), "move the function up"); }
            return Ty::ANY;
        }
        self.need(name);
        let fix = unknown_function(self.words, name, self.defs.keys().map(|k| &**k));
        self.err(line, format!("there is no function `{name}`"), fix);
        Ty::ANY
    }

    fn method(&mut self, line: u32, recv: &Expr, name: &Name, args: Option<&[Arg]>) -> Ty {
        if let Kind::Name(m) = &recv.kind && &**m == "math" && !self.env.contains_key("math") {
            self.err(line, "there is no `math` module", format!("write {name} without `math.` (angles in degrees)"));
            return Ty::NUM;
        }
        let r = self.expr(recv);
        let args_of = args.unwrap_or(&[]);
        let given = self.args(args_of);
        let words = self.words;
        let all = words.methods(name, r);
        let bare = args_of.is_empty();
        // More than one only for something of unknown type. Then any that fits will do.
        let fit = |s: &&&Sig| if args.is_none() { s.params.iter().all(|p| p.need != Need::Required) } else { sig::assign(words, s, &given).is_ok() };
        let Some(s) = all.iter().find(fit).or(all.last()).copied() else {
            // On something of unknown type, only a name that no type has is surely wrong.
            let name = sig::method_alias(name);
            self.err(line, if r == Ty::ANY { format!("there is no method `.{name}`") } else { format!("{} has no `.{name}`", words.text(r)) }, unknown_method(words, name, r));
            return Ty::ANY;
        };
        if args.is_none() {
            if s.params.iter().any(|p| p.need == Need::Required) { self.err(line, format!("`.{name}` needs arguments"), format!("write .{}", s.usage())); }
        } else { self.fits(line, s, args_of, &given); }
        self.hosted = all.iter().any(|s| s.host);
        if all.len() > 1 { return Ty::ANY; }
        let out = s.result(r, bare);
        // `at` with a list of points gives a list of copies, and a shape that is pulled in may fall apart.
        let many = !s.host && (s.name == "at" && given.first().is_some_and(|a| a.1.meets(Ty::LIST)) || s.name == "offset" && r.meets(Ty::SHAPE));
        if many { out.or(Ty::LIST) } else { out }
    }
}

/// Certainly a selector when used with `and`, `or` and `not`.
fn selects(t: Ty) -> bool { t != Ty::NEVER && t.0 & !(Ty::SEL.0 | Ty::PICK.0 | Ty::BODY.0 | Ty::STR.0) == 0 }

fn bin_type(op: BinOp, a: Ty, b: Ty) -> Ty {
    if a == Ty::NUM && b == Ty::NUM { return Ty::NUM; }
    if a == Ty::BODY || b == Ty::BODY { return Ty::BODY; }
    // What falls apart is a list.
    if (a == Ty::SHAPE || b == Ty::SHAPE) && matches!(op, BinOp::Add | BinOp::Sub | BinOp::And) { return Ty::SHAPE.or(Ty::LIST); }
    Ty::ANY
}
