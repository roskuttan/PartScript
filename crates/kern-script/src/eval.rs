//! Walks the syntax tree. Numbers are computed at once; modelling only adds nodes to the
//! graph, which run when a script needs one of their numbers, or at the end.
//!
//! After an error in a statement its variables hold `Poison`, which passes through later
//! statements without more errors. So a run reports independent mistakes together.
use crate::ast::*;
use crate::build::Bound;
use crate::check;
use crate::diag::{Diag, closest, num, point};
use crate::engine::Engine;
use crate::exec::{Fail, Val};
use crate::graph::{Op, Site};
use crate::kernel::Kernel;
use crate::sig::{self, Need, Sig, Slot, Ty, Words};
use crate::talk::Whole;
use crate::value::*;
use crate::world::{Call, Datum, World};
use kern_math::{Frame, Vec3};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

pub enum Halt {
    /// To be reported once, at the statement.
    Diag(Diag),
    /// The cause is already reported, or will be when the graph has run.
    Poison,
    /// A limit or a cancel: nothing more runs.
    Fatal(Diag),
}
pub type Ev<T> = Result<T, Halt>;

pub fn err<T>(line: u32, msg: impl Into<String>, fix: impl Into<String>) -> Ev<T> { Err(Halt::Diag(Diag::new(line, msg).fix(fix))) }

enum Flow { Next, Break, Continue, Return(Value) }

/// Bounds on what a script may use, so that none can hang or exhaust its host.
#[derive(Clone, Debug)]
pub struct Limits {
    pub source_bytes: usize,
    /// Expressions evaluated, plus feature lookups.
    pub steps: u64,
    /// Nesting of expressions, blocks and function calls together.
    pub depth: u32,
    /// List items and text bytes created over the whole run.
    pub items: u64,
    /// Modelling operations and queries.
    pub ops: usize,
    pub output_lines: usize,
    /// Size of all bodies made or reused in one run, as the kernel reports it.
    pub body_bytes: usize,
    pub time: Option<std::time::Duration>,
}

impl Default for Limits {
    fn default() -> Self { Self { source_bytes: 1 << 20, steps: 5_000_000, depth: 400, items: 5_000_000, ops: 20_000, output_lines: 1000, body_bytes: 4 << 30, time: None } }
}

/// One piece of an output line.
pub enum Piece {
    Text(String),
    Node(NodeId),
}

pub struct ExportJob {
    pub line: u32,
    pub file: String,
    pub parts: Vec<(String, NodeId)>,
    /// The variables they come from.
    pub vars: Vec<Name>,
    /// The part of the script that asks for it.
    part: usize,
}

/// Lists inside lists; deeper ones could overflow the stack when dropped.
const MAX_LIST_DEPTH: u8 = 16;

/// The world that a script runs in.
pub type Around<'a> = &'a mut (dyn World + 'a);

pub struct Eval<'a, K: Kernel> {
    pub eng: Engine<'a, K>,
    world: Option<Around<'a>>,
    words: &'static Words,
    /// Whether the outermost call of the last expression went to the host, and if so, whether it did
    /// something.
    asked: Option<bool>,
    whole: &'a Whole,
    /// So many parts of the script ran before.
    known: usize,
    pub limits: &'a Limits,
    pub inputs: &'a BTreeMap<String, Arc<[u8]>>,
    steps: u64,
    items: u64,
    depth: u32,
    pub globals: HashMap<Name, Value>,
    frames: Vec<HashMap<Name, Value>>,
    /// Lines that called the functions being run.
    callers: Vec<u32>,
    /// The part that the running statement of the script belongs to.
    part: usize,
    /// It ran before, so it prints and exports nothing.
    quiet: bool,
    /// Its value is shown even if nothing keeps it.
    shown: bool,
    pub errors: Vec<Diag>,
    pub out: Vec<(u32, Vec<Piece>)>,
    pub exports: Vec<ExportJob>,
    /// Warnings about what the script says rather than what comes out.
    pub hints: Vec<Diag>,
    /// Bodies whose size the script shows, with the lines that do it.
    pub sized: Vec<(u32, NodeId)>,
}

impl<'a, K: Kernel> Eval<'a, K> {
    pub fn new(eng: Engine<'a, K>, world: Option<Around<'a>>, whole: &'a Whole, known: usize, limits: &'a Limits, inputs: &'a BTreeMap<String, Arc<[u8]>>) -> Self {
        let words = world.as_ref().map_or(Words::core(), |w| w.words());
        Self { eng, world, words, asked: None, whole, known, limits, inputs, steps: 0, items: 0, depth: 0, globals: HashMap::new(), frames: vec![], callers: vec![], part: 0, quiet: false, shown: false, errors: vec![], out: vec![], exports: vec![], hints: vec![], sized: vec![] }
    }

    pub fn hint(&mut self, line: u32, msg: String, fix: String) {
        let d = Diag { caller: self.site(line).caller, ..Diag::new(line, msg).fix(fix) };
        if self.hints.last() != Some(&d) { self.hints.push(d); }
    }

    pub fn script(&mut self, body: &[Stmt]) {
        for (i, s) in body.iter().enumerate() {
            self.part = self.whole.part(s.line);
            self.quiet = self.part < self.known;
            self.shown = check::shown(body, i, |l| self.whole.part(l));
            if let Err(Halt::Fatal(d) | Halt::Diag(d)) = self.block(std::slice::from_ref(s)) { self.errors.push(d); return; }
        }
    }

    fn fatal<T>(&self, line: u32, what: &str, fix: &str) -> Ev<T> { Err(Halt::Fatal(Diag::new(line, format!("stopped: {what}")).fix(fix))) }

    fn tick(&mut self, line: u32) -> Ev<()> {
        self.steps += 1 + std::mem::take(&mut self.eng.graph.work);
        if self.steps > self.limits.steps { return self.fatal(line, &format!("the script needs more than {} steps", self.limits.steps), "check that loops end, or use fewer repeats"); }
        if self.steps & 0xff == 0 { self.check_stop(line)?; }
        Ok(())
    }

    fn check_stop(&self, line: u32) -> Ev<()> {
        if self.eng.out_of_memory() { return self.fatal(line, "the bodies need too much memory", "use fewer or simpler bodies"); }
        if self.eng.cancel.timed_out() { return self.fatal(line, "the time limit was reached", "simplify the model"); }
        if self.eng.cancel.is_cancelled() { return Err(Halt::Fatal(Diag::new(line, "cancelled"))); }
        Ok(())
    }

    /// A file that the host offers.
    pub fn input(&self, line: u32, name: &str) -> Ev<Arc<[u8]>> {
        if let Some(b) = self.inputs.get(name) { return Ok(b.clone()); }
        let known: Vec<&str> = self.inputs.keys().map(|k| &**k).take(8).collect();
        err(line, format!("there is no input \"{name}\""), if known.is_empty() { "the host provides no input files".into() } else { format!("available: {}", known.join(", ")) })
    }

    /// Accounts for list items or text about to be created.
    pub fn charge(&mut self, line: u32, n: usize) -> Ev<()> {
        self.items = self.items.saturating_add(n as u64);
        if self.items > self.limits.items { return self.fatal(line, "lists and text use too much memory", "use smaller lists"); }
        Ok(())
    }

    /// What to call a value in a message.
    pub fn what(&self, v: &Value) -> String { self.words.text(v.ty()) }

    pub fn list(&mut self, line: u32, items: Vec<Value>) -> Ev<Value> {
        self.charge(line, items.len() + 1)?;
        let depth = 1 + items.iter().map(|v| if let Value::List(l) = v { l.depth } else { 0 }).max().unwrap_or(0);
        if depth > MAX_LIST_DEPTH { return err(line, "lists are nested too deep", "use a flat list"); }
        Ok(Value::List(Arc::new(List { items, depth })))
    }

    /// The caller is the innermost one in what was sent last, because that is what can be wrong.
    pub fn site(&self, line: u32) -> Site {
        let old = self.whole.before(self.whole.starts.len() - 1);
        Site { line, caller: self.callers.iter().rev().find(|l| **l > old).or(self.callers.last()).copied() }
    }

    pub fn push(&mut self, line: u32, op: Op, inputs: Vec<NodeId>) -> Ev<NodeId> { self.push_text(line, op, inputs, Arc::from("")) }

    pub fn push_text(&mut self, line: u32, op: Op, inputs: Vec<NodeId>, text: Arc<str>) -> Ev<NodeId> {
        self.tick(line)?;
        if self.eng.graph.nodes.len() >= self.limits.ops { return self.fatal(line, &format!("the script needs more than {} operations", self.limits.ops), "cut a list of tools at once, or use fewer copies"); }
        let site = self.site(line);
        Ok(self.eng.graph.push(op, inputs, site, text))
    }

    /// Runs what a node needs and returns its result.
    pub fn force(&mut self, line: u32, n: NodeId) -> Ev<Val<K::Body>> {
        self.eng.run(&[n], &BTreeSet::from([n]));
        self.check_stop(line)?;
        match self.eng.get(n).map(|d| &d.val) {
            Some(Ok(v)) => Ok(v.clone()),
            // Reported with all other failed operations at the end.
            Some(Err(Fail::Op { .. } | Fail::Input)) => Err(Halt::Poison),
            Some(Err(Fail::Cancelled)) | None => Err(Halt::Fatal(Diag::new(line, "cancelled"))),
        }
    }

    /// Turns a pending query into its value.
    pub fn settle(&mut self, line: u32, v: Value) -> Ev<Value> {
        let Value::Lazy(n, _) = v else { return if matches!(v, Value::Poison) { Err(Halt::Poison) } else { Ok(v) } };
        Ok(match self.force(line, n)? {
            Val::Num(x) => Value::Num(x),
            Val::Bool(b) => Value::Bool(b),
            Val::Vec(v) => Value::vec3(v),
            Val::Bounds(b) => { let v = vec![Value::vec3(b.min), Value::vec3(b.max)]; self.list(line, v)? }
            Val::Text(s) => Value::Str(s.into()),
            Val::Mass(m) => Value::Num(m.volume),
            Val::Body(_) | Val::Topo(_) => return err(line, "internal error: a query returned a body", "report this script as a bug"),
        })
    }

    pub fn number(&mut self, line: u32, v: Value, what: &str) -> Ev<f64> {
        match self.settle(line, v)? {
            Value::Num(x) => Ok(x),
            v => err(line, format!("{what} must be a number, not {}", self.what(&v)), "give one number"),
        }
    }

    pub fn whole(&mut self, line: u32, v: Value, what: &str) -> Ev<i64> {
        let x = self.number(line, v, what)?;
        if (x - x.round()).abs() > 1e-9 || x.abs() > 1e9 { return err(line, format!("{what} is {}, but must be a whole number", num(x)), "round it with round(x)"); }
        Ok(x.round() as i64)
    }

    /// Coordinates of a point or direction.
    pub fn numbers(&mut self, line: u32, v: Value, what: &str) -> Ev<Vec<f64>> {
        match self.settle(line, v)? {
            Value::List(l) => l.items.iter().map(|x| self.number(line, x.clone(), what)).collect(),
            v => err(line, format!("{what} must be a list of coordinates, not {}", self.what(&v)), "write [x,y,z]"),
        }
    }

    /// `[x,y,z]`, or `[x,y]` with z = 0.
    pub fn point(&mut self, line: u32, v: Value, what: &str) -> Ev<Vec3> {
        match self.numbers(line, v, what)?[..] {
            [x, y] => Ok(Vec3::new(x, y, 0.0)),
            [x, y, z] => Ok(Vec3::new(x, y, z)),
            ref l => err(line, format!("{what} has {} coordinates", l.len()), "write [x,y] or [x,y,z]"),
        }
    }

    fn truth(&mut self, line: u32, v: Value) -> Ev<bool> {
        match self.settle(line, v)? {
            Value::Bool(b) => Ok(b),
            Value::Num(x) => Ok(x != 0.0),
            Value::None => Ok(false),
            Value::List(l) => Ok(!l.items.is_empty()),
            Value::Str(s) => Ok(!s.is_empty()),
            v @ (Value::Body(_) | Value::Shape(_)) => err(line, format!("{} is neither true nor false", self.what(&v)), "compare something, such as b.volume > 0 or b is not None"),
            v => err(line, format!("{} is neither true nor false", self.what(&v)), "compare something, such as b.volume > 0"),
        }
    }

    // Statements

    fn block(&mut self, body: &[Stmt]) -> Ev<Flow> {
        self.depth += 1;
        let r = self.block_inner(body);
        self.depth -= 1;
        r
    }

    fn block_inner(&mut self, body: &[Stmt]) -> Ev<Flow> {
        for s in body {
            self.tick(s.line)?;
            match self.stmt(s) {
                Ok(Flow::Next) => {}
                Ok(f) => return Ok(f),
                Err(Halt::Fatal(d)) => return Err(Halt::Fatal(d)),
                Err(h) => {
                    if let Halt::Diag(d) = h { self.report(d); }
                    let mut names = BTreeSet::new();
                    assigned(std::slice::from_ref(s), &mut names);
                    rebound(self.words, std::slice::from_ref(s), &mut names);
                    for n in names { self.set(&n, Value::Poison); }
                    if let StmtKind::Return(_) = s.kind { return Ok(Flow::Return(Value::Poison)); }
                }
            }
        }
        Ok(Flow::Next)
    }

    /// One error per line is enough, however often a loop runs it.
    fn report(&mut self, mut d: Diag) {
        if self.errors.len() >= 100 || self.errors.iter().any(|e| e.line == d.line) { return; }
        d.caller = self.site(d.line).caller;
        self.errors.push(d);
    }

    fn scope(&mut self) -> &mut HashMap<Name, Value> { self.frames.last_mut().unwrap_or(&mut self.globals) }
    fn set(&mut self, n: &Name, v: Value) { self.scope().insert(n.clone(), v); }
    fn get(&self, n: &str) -> Option<&Value> { self.frames.last().and_then(|f| f.get(n)).or_else(|| self.globals.get(n)) }

    fn unpack(&mut self, line: u32, vars: &[Name], v: Value) -> Ev<()> {
        if let [one] = vars { self.set(one, v); return Ok(()); }
        match self.settle(line, v)? {
            Value::List(l) if l.items.len() == vars.len() => { for (n, v) in vars.iter().zip(&l.items) { self.set(n, v.clone()); } Ok(()) }
            Value::List(l) => err(line, format!("{} names for {} values", vars.len(), l.items.len()), "use as many names as the list has items"),
            v => err(line, format!("{} cannot be split into {} names", self.what(&v), vars.len()), "give a list"),
        }
    }

    fn stmt(&mut self, s: &Stmt) -> Ev<Flow> {
        let line = s.line;
        match &s.kind {
            StmtKind::Assign { vars, value } => {
                let v = self.eval(value)?;
                self.unpack(line, vars, v)?;
            }
            StmtKind::Same { vars, value } => {
                let v = self.eval(value)?;
                for n in vars { self.unpack(line, std::slice::from_ref(n), v.clone())?; }
            }
            StmtKind::Aug { var, op, value } => {
                let v = self.eval(value)?;
                let Some(old) = self.own(line, var)? else { return err(line, format!("`{var}` has no value yet"), format!("start with {var} = ...")) };
                let v = self.binary(line, *op, old, v)?;
                self.set(var, v);
            }
            StmtKind::SetIndex { var, index, value } => {
                let i = self.eval(index)?;
                let i = self.whole(line, i, "the index")?;
                let v = self.eval(value)?;
                let Some(Value::List(mut l)) = self.own(line, var)? else { return err(line, format!("`{var}` is not a list"), "only list items can be replaced") };
                let k = index_of(line, i, l.items.len())?;
                let depth = if let Value::List(v) = &v { v.depth + 1 } else { 1 };
                if depth > MAX_LIST_DEPTH { return err(line, "lists are nested too deep", "use a flat list"); }
                self.scope().insert(var.clone(), Value::None);
                if Arc::get_mut(&mut l).is_none() { self.charge(line, l.items.len())?; }
                let m = Arc::make_mut(&mut l);
                m.items[k] = v;
                m.depth = m.depth.max(depth);
                self.set(var, Value::List(l));
            }
            StmtKind::Expr(e) => self.expr_stmt(e)?,
            StmtKind::If { arms, other } => {
                for (cond, body) in arms {
                    let c = self.eval(cond)?;
                    if self.truth(cond.line, c)? { return self.block(body); }
                }
                return self.block(other);
            }
            StmtKind::For { vars, iter, body } => {
                let v = self.eval(iter)?;
                let Value::List(l) = self.settle(line, v)? else { return err(line, "`for` needs a list", "write `for i in range(n):` or loop over a list") };
                for v in &l.items {
                    self.tick(line)?;
                    self.unpack(line, vars, v.clone())?;
                    match self.block(body)? { Flow::Break => break, Flow::Return(v) => return Ok(Flow::Return(v)), Flow::Next | Flow::Continue => {} }
                }
            }
            StmtKind::While { cond, body } => loop {
                let c = self.eval(cond)?;
                if !self.truth(cond.line, c)? { break; }
                match self.block(body)? { Flow::Break => break, Flow::Return(v) => return Ok(Flow::Return(v)), Flow::Next | Flow::Continue => {} }
            },
            StmtKind::Def(d) => self.set(&d.name, Value::Def(d.clone())),
            StmtKind::Return(e) => return Ok(Flow::Return(match e { Some(e) => self.eval(e)?, None => Value::None })),
            StmtKind::Assert(e) => self.assert(e)?,
            StmtKind::Break => return Ok(Flow::Break),
            StmtKind::Continue => return Ok(Flow::Continue),
            StmtKind::Pass => {}
        }
        Ok(Flow::Next)
    }

    /// A variable about to be changed: it must belong to the running function.
    fn own(&mut self, line: u32, n: &Name) -> Ev<Option<Value>> {
        if let Some(f) = self.frames.last() && !f.contains_key(n) && self.globals.contains_key(n) {
            return err(line, format!("`{n}` is defined outside this function, so it cannot be changed here"), format!("pass {n} in as a parameter and return the result"));
        }
        match self.scope().get(n) { Some(Value::Poison) => Err(Halt::Poison), v => Ok(v.cloned()) }
    }

    fn assert(&mut self, e: &Expr) -> Ev<()> {
        let v = self.eval(e)?;
        if self.truth(e.line, v)? { return Ok(()); }
        let mut msg = format!("assert failed: {}", self.text(e));
        if let Kind::Cmp(a, rest) = &e.kind {
            for x in std::iter::once(&**a).chain(rest.iter().map(|r| &r.1)) {
                if matches!(x.kind, Kind::Num(_) | Kind::Str(_)) { continue; }
                let v = self.eval(x)?;
                msg += &format!("; {} = {}", self.text(x), self.show(e.line, v)?);
            }
        }
        Err(Halt::Diag(Diag::new(e.line, msg)))
    }

    /// An expression by itself: a query is printed, a change is stored in its variable.
    fn expr_stmt(&mut self, e: &Expr) -> Ev<()> {
        let line = e.line;
        if let Kind::Method { recv, name, args: Some(args) } = &e.kind && &**name == "append" && let Kind::Name(var) = &recv.kind && let [Arg { name: None, value }] = &args[..] {
            // In place: a copy for every item would make a loop quadratic.
            let v = self.eval(value)?;
            if let Some(Value::List(mut l)) = self.own(line, var)? {
                self.scope().insert(var.clone(), Value::None);
                let depth = if let Value::List(v) = &v { v.depth + 1 } else { 1 };
                if depth > MAX_LIST_DEPTH { return err(line, "lists are nested too deep", "use a flat list"); }
                let copied = if Arc::get_mut(&mut l).is_none() { l.items.len() } else { 0 };
                self.charge(line, copied + 1)?;
                let m = Arc::make_mut(&mut l);
                m.items.push(v);
                m.depth = m.depth.max(depth);
                self.set(var, Value::List(l));
                return Ok(());
            }
        }
        let shown = self.shown && self.frames.is_empty();
        let v = self.eval(e)?;
        let asked = self.asked.filter(|_| matches!(e.kind, Kind::Call { .. } | Kind::Method { .. }));
        match v {
            Value::None => return Ok(()),
            // The host has done it, or it is an answer to print.
            _ if asked == Some(true) => return Ok(()),
            _ if asked.is_some() => {}
            Value::Body(_) | Value::Shape(_) | Value::Path(_) | Value::List(_) if matches!(e.kind, Kind::Method { .. }) && (e.root_var().is_some() || !shown) => {
                let Some(var) = e.root_var() else { return err(line, "the result of this line is not kept", "write `name = ...`") };
                self.own(line, var)?;
                self.set(var, v);
                return Ok(());
            }
            Value::Body(_) | Value::Shape(_) | Value::Path(_) if !shown && !matches!(e.kind, Kind::Name(_)) => return err(line, "the result of this line is not kept", "write `name = ...`"),
            _ => {}
        }
        if self.quiet { return Ok(()); }
        if let Value::Body(b) = &v { self.sized.push((line, *b)); }
        let sep = match &v { Value::Body(_) | Value::Pick(_) | Value::Thing(_) => ": ", _ => " = " };
        let mut line_out = vec![];
        if !matches!(v, Value::Str(_)) { line_out.push(Piece::Text(format!("{}{sep}", self.text(e)))); }
        line_out.push(match v { Value::Thing(t) => Piece::Text(self.world.as_mut().map_or(String::new(), |w| w.show(t, true))), v => self.piece(line, v)? });
        self.print(line, line_out)
    }

    pub fn print(&mut self, line: u32, p: Vec<Piece>) -> Ev<()> {
        if self.quiet { return Ok(()); }
        if self.out.len() >= self.limits.output_lines { return self.fatal(line, "the script prints too much", "print less"); }
        for x in &p { if let Piece::Text(s) = x { self.charge(line, s.len())?; } }
        self.out.push((line, p));
        Ok(())
    }

    /// Queries stay pending, so printing between operations does not hold up the rest.
    pub fn piece(&mut self, line: u32, v: Value) -> Ev<Piece> {
        Ok(match v {
            Value::Lazy(n, _) => Piece::Node(n),
            Value::Body(b) => Piece::Node(self.info(line, b)?),
            Value::Pick(p) => {
                let (topo, sel) = self.resolve(line, &p.sel, p.body, p.what, &p.text)?;
                Piece::Node(self.push_text(line, Op::Describe(p.what, sel), vec![topo], p.text.clone())?)
            }
            Value::Poison => return Err(Halt::Poison),
            v => Piece::Text(self.show(line, v)?),
        })
    }

    pub fn info(&mut self, line: u32, b: NodeId) -> Ev<NodeId> {
        let parts = [Op::Mass, Op::Bounds, Op::Topo, Op::Check].map(|op| self.push(line, op, vec![b]));
        let parts = parts.into_iter().collect::<Ev<Vec<_>>>()?;
        self.push(line, Op::Info, parts)
    }

    fn text(&self, e: &Expr) -> String {
        let s = self.whole.src.get(e.span.0..e.span.1).unwrap_or("");
        let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
        if s.chars().count() > 80 { s.chars().take(77).chain("...".chars()).collect() } else { s }
    }

    /// A value as text.
    pub fn show(&mut self, line: u32, v: Value) -> Ev<String> {
        Ok(match self.settle(line, v)? {
            Value::None => "None".into(),
            Value::Num(x) => num(x),
            Value::Bool(b) => if b { "True".into() } else { "False".into() },
            Value::Str(s) => { self.charge(line, s.len())?; s.to_string() }
            Value::List(l) => {
                self.charge(line, l.items.len())?;
                let v = l.items.iter().map(|v| self.show(line, v.clone())).collect::<Ev<Vec<_>>>()?;
                format!("[{}]", v.join(","))
            }
            Value::Body(b) => { let n = self.info(line, b)?; self.show(line, Value::Lazy(n, Ty::STR))? }
            v @ Value::Pick(_) => match self.piece(line, v)? { Piece::Node(n) => self.show(line, Value::Lazy(n, Ty::STR))?, Piece::Text(s) => s },
            Value::Shape(p) => {
                let e = crate::flat::extent(&p);
                let about = if e.exact { "" } else { "about " };
                format!("2D shape, area {about}{}, box {about}{}..{}", num(e.area), point(e.min), point(e.max))
            }
            Value::Thing(t) => { let s = self.world.as_mut().map_or(String::new(), |w| w.show(t, false)); self.charge(line, s.len())?; s }
            v @ (Value::Path(_) | Value::Elem(_) | Value::Sel(_) | Value::Plane(_) | Value::Def(_) | Value::Lazy(..) | Value::Poison) => self.what(&v),
        })
    }

    // Expressions

    pub fn eval(&mut self, e: &Expr) -> Ev<Value> {
        self.tick(e.line)?;
        self.depth += 1;
        if self.depth > self.limits.depth {
            self.depth -= 1;
            return self.fatal(e.line, "functions call each other too deep", "check that the recursion ends");
        }
        let r = self.eval_inner(e);
        self.depth -= 1;
        r
    }

    fn eval_inner(&mut self, e: &Expr) -> Ev<Value> {
        let line = e.line;
        match &e.kind {
            Kind::Num(x) => Ok(Value::Num(*x)),
            Kind::Str(s) => Ok(Value::Str(s.clone())),
            Kind::Bool(b) => Ok(Value::Bool(*b)),
            Kind::None => Ok(Value::None),
            Kind::Name(n) => self.name(line, n),
            Kind::FStr(p) => self.fstring(line, p),
            Kind::List(v) => { let v = v.iter().map(|e| self.eval(e)).collect::<Ev<Vec<_>>>()?; self.list(line, v) }
            Kind::Comp { elt, clauses } => {
                let mut out = vec![];
                // The loop variables of a comprehension do not outlive it.
                let saved: Vec<(Name, Option<Value>)> = clauses.iter().filter_map(|c| if let Clause::For { vars, .. } = c { Some(vars) } else { None }).flatten().map(|n| (n.clone(), self.scope().get(n).cloned())).collect();
                let r = self.comp(elt, clauses, &mut out);
                for (n, v) in saved.into_iter().rev() { match v { Some(v) => { self.scope().insert(n, v); } None => { self.scope().remove(&n); } } }
                r?;
                self.list(line, out)
            }
            Kind::Neg(a) => { let v = self.eval(a)?; self.negate(line, v) }
            Kind::Filter(name, v) => { let v = self.eval(v)?; Ok(Value::Sel(Arc::new(self.filter(line, name, v)?))) }
            Kind::Not(a) => {
                let v = self.eval(a)?;
                if self.is_selector(&v) { return self.not_selector(line, v); }
                Ok(Value::Bool(!self.truth(line, v)?))
            }
            Kind::And(v) | Kind::Or(v) => self.and_or(line, v, matches!(e.kind, Kind::And(_))),
            Kind::Bin(op, a, b) => { let a = self.eval(a)?; let b = self.eval(b)?; self.binary(line, *op, a, b) }
            Kind::Cmp(a, rest) => self.compare(line, a, rest),
            Kind::If { cond, yes, no } => { let c = self.eval(cond)?; if self.truth(line, c)? { self.eval(yes) } else { self.eval(no) } }
            Kind::Call { name, args } => self.call(line, name, args),
            Kind::Method { recv, name, args } => self.method(line, recv, name, args.as_deref(), e),
            Kind::Index(a, i) => {
                let a = self.eval(a)?;
                let i = self.eval(i)?;
                let i = self.whole(line, i, "the index")?;
                match self.settle(line, a)? {
                    Value::List(l) => Ok(l.items[index_of(line, i, l.items.len())?].clone()),
                    Value::Pick(_) => err(line, "faces and edges have no index", "select by meaning: top, Z, r=3, near(x,y,z)"),
                    v => err(line, format!("{} has no items", self.what(&v)), "only lists have an index"),
                }
            }
            Kind::Slice(a, from, to) => {
                let v = self.eval(a)?;
                let Value::List(l) = self.settle(line, v)? else { return err(line, "only lists can be sliced", "write list[a:b]") };
                let n = l.items.len() as i64;
                let end = |s: &mut Self, e: &Option<Box<Expr>>, d: i64| -> Ev<i64> {
                    let Some(e) = e else { return Ok(d) };
                    let v = s.eval(e)?;
                    let i = s.whole(line, v, "the index")?;
                    Ok(if i < 0 { (i + n).max(0) } else { i.min(n) })
                };
                let (a, b) = (end(self, from, 0)?, end(self, to, n)?);
                self.list(line, if a < b { l.items[a as usize..b as usize].to_vec() } else { vec![] })
            }
        }
    }

    fn name(&mut self, line: u32, n: &Name) -> Ev<Value> {
        if let Some(v) = self.get(n) { return if matches!(v, Value::Poison) { Err(Halt::Poison) } else { Ok(v.clone()) }; }
        if let Some(v) = constant(n) { return Ok(v); }
        if let Some(sig) = self.words.constant(n) { return self.ask(line, sig, None, bind(self.words, line, sig, vec![])?); }
        if let Some(s) = crate::build::word(n) { return Ok(Value::Sel(Arc::new(s))); }
        let known = self.frames.last().into_iter().flat_map(|f| f.keys()).chain(self.globals.keys()).map(|k| &**k);
        let fix = unknown_name(self.words, n, known);
        err(line, format!("`{n}` is not defined"), fix)
    }

    fn fstring(&mut self, line: u32, parts: &[FPart]) -> Ev<Value> {
        let mut s = String::new();
        for p in parts {
            match p {
                FPart::Text(t) => s += t,
                FPart::Value(e, places) => {
                    let v = self.eval(e)?;
                    match places { Some(n) => { let x = self.number(line, v, "a value with :.f")?; s += &format!("{x:.n$}"); } None => s += &self.show(line, v)? }
                }
            }
        }
        self.charge(line, s.len())?;
        Ok(Value::Str(s.into()))
    }

    fn comp(&mut self, elt: &Expr, clauses: &[Clause], out: &mut Vec<Value>) -> Ev<()> {
        let Some((c, rest)) = clauses.split_first() else {
            let v = self.eval(elt)?;
            self.charge(elt.line, 1)?;
            out.push(v);
            return Ok(());
        };
        self.depth += 1;
        let r = match c {
            Clause::If(cond) => self.eval(cond).and_then(|v| self.truth(cond.line, v)).and_then(|y| if y { self.comp(elt, rest, out) } else { Ok(()) }),
            Clause::For { vars, iter } => self.eval(iter).and_then(|v| self.settle(iter.line, v)).and_then(|v| {
                let Value::List(l) = v else { return err(iter.line, "`for` needs a list", "write `for i in range(n)` or loop over a list") };
                for v in &l.items {
                    self.tick(iter.line)?;
                    self.unpack(iter.line, vars, v.clone())?;
                    self.comp(elt, rest, out)?;
                }
                Ok(())
            }),
        };
        self.depth -= 1;
        r
    }

    fn negate(&mut self, line: u32, v: Value) -> Ev<Value> {
        match self.settle(line, v)? {
            Value::Num(x) => Ok(Value::Num(-x)),
            v @ Value::List(_) => { let n = self.numbers(line, v, "a direction")?; self.list(line, n.into_iter().map(|x| Value::Num(-x)).collect()) }
            v => err(line, format!("{} has no negative", self.what(&v)), "use - with numbers and directions"),
        }
    }

    fn and_or(&mut self, line: u32, v: &[Expr], and: bool) -> Ev<Value> {
        let first = self.eval(&v[0])?;
        if self.is_selector(&first) {
            let mut all = vec![first];
            for e in &v[1..] { all.push(self.eval(e)?); }
            return self.join_selectors(line, all, and);
        }
        let mut now = self.settle(line, first)?;
        for e in &v[1..] {
            if self.truth(line, now.clone())? != and { return Ok(now); }
            now = self.eval(e)?;
        }
        Ok(now)
    }

    fn compare(&mut self, line: u32, a: &Expr, rest: &[(CmpOp, Expr)]) -> Ev<Value> {
        let a = self.eval(a)?;
        let mut a = self.settle(line, a)?;
        for (op, b) in rest {
            let b = self.eval(b)?;
            let b = self.settle(line, b)?;
            let yes = match op {
                CmpOp::Eq => self.equal(line, &a, &b)?,
                CmpOp::Ne => !self.equal(line, &a, &b)?,
                CmpOp::In | CmpOp::NotIn => {
                    let Value::List(l) = &b else { return err(line, "`in` needs a list on its right", "write x in [1,2,3]") };
                    let mut hit = false;
                    for v in &l.items { let v = self.settle(line, v.clone())?; if self.equal(line, &a, &v)? { hit = true; break; } }
                    hit == (*op == CmpOp::In)
                }
                CmpOp::Lt | CmpOp::Le | CmpOp::Gt | CmpOp::Ge => {
                    let x = self.number(line, a.clone(), "the left side")?;
                    let y = self.number(line, b.clone(), "the right side")?;
                    match op { CmpOp::Lt => x < y && !close(x, y), CmpOp::Gt => x > y && !close(x, y), CmpOp::Le => x < y || close(x, y), _ => x > y || close(x, y) }
                }
            };
            if !yes { return Ok(Value::Bool(false)); }
            a = b;
        }
        Ok(Value::Bool(true))
    }

    fn equal(&mut self, line: u32, a: &Value, b: &Value) -> Ev<bool> {
        self.tick(line)?;
        Ok(match (a, b) {
            (Value::Num(x), Value::Num(y)) => close(*x, *y),
            (Value::Bool(x), Value::Bool(y)) => x == y,
            (Value::Str(x), Value::Str(y)) => x == y,
            (Value::None, Value::None) => true,
            (Value::Body(x), Value::Body(y)) => x == y,
            (Value::Thing(x), Value::Thing(y)) => x == y,
            (Value::List(x), Value::List(y)) => {
                if x.items.len() != y.items.len() { return Ok(false); }
                for (p, q) in x.items.iter().zip(&y.items) {
                    let (p, q) = (self.settle(line, p.clone())?, self.settle(line, q.clone())?);
                    if !self.equal(line, &p, &q)? { return Ok(false); }
                }
                true
            }
            _ => false,
        })
    }

    // Calls

    fn args(&mut self, args: &[Arg]) -> Ev<Vec<(Option<Name>, Value)>> {
        args.iter().map(|a| { let v = self.eval(&a.value)?; if v.is_poison() { Err(Halt::Poison) } else { Ok((a.name.clone(), v)) } }).collect()
    }

    fn call(&mut self, line: u32, name: &Name, args: &[Arg]) -> Ev<Value> {
        match self.get(name) {
            Some(Value::Def(d)) => { let d = d.clone(); let v = self.call_def(line, &d, args); self.asked = None; return v; }
            Some(Value::Poison) => return Err(Halt::Poison),
            _ => {}
        }
        let Some(sig) = self.words.function(name) else {
            let fix = unknown_function(self.words, name, self.globals.iter().filter(|(_, v)| matches!(v, Value::Def(_))).map(|(k, _)| &**k));
            return err(line, format!("there is no function `{name}`"), fix);
        };
        let vals = self.args(args)?;
        if sig.name == "export" { return self.export(line, sig, args, vals); }
        let b = bind(self.words, line, sig, vals)?;
        if sig.host { return self.ask(line, sig, None, b); }
        let label = b.label.clone();
        let v = self.function(line, sig.name, b)?;
        self.label(label, &v);
        self.asked = None;
        Ok(v)
    }

    fn label(&mut self, label: Option<Name>, v: &Value) { if let (Some(l), Value::Body(b)) = (label, v) { self.eng.graph.label(&l, *b); } }

    fn export(&mut self, line: u32, sig: &'static Sig, args: &[Arg], vals: Vec<(Option<Name>, Value)>) -> Ev<Value> {
        // Parts are named after the script's variables.
        let what = args.iter().find(|a| a.name.as_deref() == Some("b")).or_else(|| args.iter().find(|a| a.name.is_none())).map(|a| &a.value);
        let mut b = bind(self.words, line, sig, vals)?;
        let Some(file) = b.take("file") else { return err(line, "export needs a file name", "export(b, \"part.step\")") };
        let Value::Str(given) = self.settle(line, file)? else { return err(line, "the file name must be text", "export(b, \"part.step\")") };
        // Only the host says where files go.
        let file = given.rsplit(['/', '\\']).next().unwrap_or(&given);
        let plain = file.len() <= 100 && !file.starts_with(['.', ' ', '-']) && file.chars().all(|c| c.is_ascii_alphanumeric() || " ._-".contains(c)) && !file.contains("..");
        if !plain || file.is_empty() { return err(line, format!("`{}` is not a plain file name", given.chars().take(60).collect::<String>()), "use only letters, digits, - and _; the host picks the folder"); }
        if crate::run::format_of(file).is_none() { return err(line, format!("`{file}` has no known file type"), "end it with .step, .stl, .3mf or .png"); }
        if self.exports.iter().any(|e| e.part == self.part && e.file.eq_ignore_ascii_case(file)) { return err(line, format!("`{file}` is exported twice"), "use another name, or export([a, b], ...) for several bodies"); }
        if file.len() < given.len() { self.hints.push(Diag::new(line, format!("the host picks the folder, so {file} is there and not where the script says"))); }
        let value = b.take("b").unwrap_or(Value::None);
        let nodes = self.bodies(line, value, "what to export")?;
        if nodes.is_empty() { return err(line, "there is nothing to export", "give a body"); }
        let var = |e: &Expr| e.root_var().cloned();
        let base = |e: &Expr| var(e).map(|n| n.to_string());
        let vars = match what.map(|e| &e.kind) { Some(Kind::List(v)) => v.iter().filter_map(var).collect(), _ => what.and_then(var).into_iter().collect() };
        let names: Vec<String> = match what.map(|e| &e.kind) {
            Some(Kind::List(v)) if v.len() == nodes.len() => v.iter().enumerate().map(|(i, e)| base(e).unwrap_or(format!("part_{}", i + 1))).collect(),
            _ => {
                let n = what.and_then(&base).unwrap_or("part".into());
                if nodes.len() == 1 { vec![n] } else { (1..=nodes.len()).map(|i| format!("{n}_{i}")).collect() }
            }
        };
        if self.quiet { return Ok(Value::None); }
        // What was sent later replaces the file of an earlier part.
        self.exports.retain(|e| !e.file.eq_ignore_ascii_case(file));
        self.exports.push(ExportJob { line, file: file.to_string(), parts: names.into_iter().zip(nodes).collect(), vars, part: self.part });
        Ok(Value::None)
    }

    fn call_def(&mut self, line: u32, d: &Arc<Def>, args: &[Arg]) -> Ev<Value> {
        let vals = self.args(args)?;
        let names: Vec<Option<&str>> = vals.iter().map(|v| v.0.as_deref()).collect();
        let slots = sig::assign_def(d, &names).map_err(|(m, f)| Halt::Diag(Diag::new(line, m).fix(f)))?;
        let mut frame: HashMap<Name, Value> = slots.into_iter().zip(vals).map(|(i, (_, v))| (d.params[i].0.clone(), v)).collect();
        for (n, default) in &d.params {
            if frame.contains_key(n) { continue; }
            let Some(e) = default else { return Err(Halt::Poison) };
            let v = self.eval(e)?;
            frame.insert(n.clone(), v);
        }
        self.frames.push(frame);
        self.callers.push(line);
        self.depth += 1;
        let r = if self.depth > self.limits.depth { self.fatal(line, "functions call each other too deep", "check that the recursion ends") } else { self.block(&d.body) };
        self.depth -= 1;
        self.callers.pop();
        self.frames.pop();
        match r? { Flow::Return(Value::Poison) => Err(Halt::Poison), Flow::Return(v) => Ok(v), _ => Ok(Value::None) }
    }

    fn method(&mut self, line: u32, recv: &Expr, name: &Name, args: Option<&[Arg]>, e: &Expr) -> Ev<Value> {
        if let Kind::Name(m) = &recv.kind && &**m == "math" && self.get("math").is_none() {
            return err(line, "there is no `math` module", format!("write {name} without `math.` (angles in degrees)"));
        }
        let r = match &recv.kind {
            Kind::Bin(BinOp::And, a, b) if &**name == "volume" && args.is_none_or(|a| a.is_empty()) => {
                let (a, b) = (self.eval(a)?, self.eval(b)?);
                if matches!(a, Value::Body(_)) && matches!(b, Value::Body(_) | Value::List(_)) { return self.shared(line, a, b); }
                self.binary(line, BinOp::And, a, b)?
            }
            _ => self.eval(recv)?,
        };
        let ty = r.ty();
        let Some(sig) = self.words.methods(name, ty).first().copied() else {
            let name = sig::method_alias(name);
            let fix = unknown_method(self.words, name, ty);
            return err(line, format!("{} has no `.{name}`", self.words.text(ty)), fix);
        };
        let Some(args) = args else {
            // Queries read like properties; anything that takes arguments needs brackets.
            if sig.params.iter().any(|p| p.need == Need::Required) { return err(line, format!("`.{name}` needs arguments"), format!("write .{}", sig.usage())); }
            return self.run_method(line, sig, r, bind(self.words, line, sig, vec![])?, e);
        };
        let vals = self.args(args)?;
        let b = bind(self.words, line, sig, vals)?;
        self.run_method(line, sig, r, b, e)
    }

    /// Has the host answer one of its words.
    fn ask(&mut self, line: u32, sig: &'static Sig, on: Option<Value>, b: Bound) -> Ev<Value> {
        let on = match on { Some(v) => Some(self.datum(line, v)?), None => None };
        let vals = b.vals.into_iter().map(|v| v.map(|v| self.datum(line, v)).transpose()).collect::<Ev<Vec<_>>>()?;
        let rest = b.rest.into_iter().map(|v| self.datum(line, v)).collect::<Ev<Vec<_>>>()?;
        self.check_stop(line)?;
        let call = Call { sig, on, vals, rest };
        let does = sig.does(call.is_bare());
        let Some(w) = self.world.as_mut() else { return Err(Halt::Poison) };
        let v = w.call(call).map_err(|(m, f)| Halt::Diag(Diag::new(line, m).fix(f)))?;
        let v = self.value(line, v)?;
        self.asked = Some(does);
        Ok(v)
    }

    fn datum(&mut self, line: u32, v: Value) -> Ev<Datum> {
        Ok(match self.settle(line, v)? {
            Value::None => Datum::None,
            Value::Num(x) => Datum::Num(x),
            Value::Bool(b) => Datum::Bool(b),
            Value::Str(s) => Datum::Text(s),
            Value::List(l) => { self.charge(line, l.items.len())?; Datum::List(l.items.iter().map(|v| self.datum(line, v.clone())).collect::<Ev<_>>()?) }
            Value::Shape(p) => Datum::Shape(p),
            Value::Path(p) => Datum::Path(p),
            Value::Thing(t) => Datum::Thing(t),
            v => return err(line, format!("{} cannot be used here", self.what(&v)), "give a number, text, a 2D shape or a list of them"),
        })
    }

    fn value(&mut self, line: u32, d: Datum) -> Ev<Value> {
        Ok(match d {
            Datum::None => Value::None,
            Datum::Num(x) => Value::Num(x),
            Datum::Bool(b) => Value::Bool(b),
            Datum::Text(s) => { self.charge(line, s.len())?; Value::Str(s) }
            Datum::List(l) => { let l = l.into_iter().map(|d| self.value(line, d)).collect::<Ev<Vec<_>>>()?; self.list(line, l)? }
            Datum::Shape(p) => Value::Shape(p),
            Datum::Path(p) => Value::Path(p),
            Datum::Thing(t) => Value::Thing(t),
        })
    }

    fn run_method(&mut self, line: u32, sig: &'static Sig, recv: Value, mut b: Bound, e: &Expr) -> Ev<Value> {
        if sig.host { return self.ask(line, sig, Some(recv), b); }
        let label = b.label.clone();
        // The selectors as written, for messages.
        let given = if let Kind::Method { args: Some(a), .. } = &e.kind { a.as_slice() } else { &[] };
        let words: Vec<String> = given.iter().zip(&b.slots).filter(|(_, s)| matches!(s, Slot::Rest | Slot::Filter(_))).map(|(a, _)| match &a.name { Some(n) => format!("{n}={}", self.text(&a.value)), None => self.text(&a.value) }).collect();
        let text = if words.is_empty() { "all".to_string() } else { words.join(",") };
        if let Some(a) = given.iter().find(|a| a.name.as_deref() == Some("on")) { b.on_text = self.text(&a.value).into(); }
        let v = self.apply(line, sig.name, recv, b, text.into())?;
        self.label(label, &v);
        self.asked = None;
        Ok(v)
    }
}

/// Variables that a method statement such as `b.fillet(2)` changes.
pub fn rebound(w: &Words, body: &[Stmt], out: &mut BTreeSet<Name>) {
    for s in body {
        match &s.kind {
            StmtKind::Expr(e @ Expr { kind: Kind::Method { name, .. }, .. }) => {
                // What only a host has changes things, not variables.
                let query = w.core_method(name).map_or(!w.methods(name, Ty::ANY).is_empty(), |s| !s.ret.meets(Ty::BODY.or(Ty::SHAPE)) && !matches!(s.name, "around" | "append"));
                if !query { out.extend(e.root_var().cloned()); }
            }
            StmtKind::If { arms, other } => { arms.iter().for_each(|(_, b)| rebound(w, b, out)); rebound(w, other, out); }
            StmtKind::For { body, .. } | StmtKind::While { body, .. } => rebound(w, body, out),
            _ => {}
        }
    }
}

/// Equal to nine digits, because measured values carry rounding errors.
pub fn close(a: f64, b: f64) -> bool { (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0) }

fn index_of(line: u32, i: i64, n: usize) -> Ev<usize> {
    let k = if i < 0 { i + n as i64 } else { i };
    if k < 0 || k >= n as i64 { return err(line, format!("index {i} is outside a list of {n}"), if n == 0 { "the list is empty".into() } else { format!("use 0 to {}", n - 1) }); }
    Ok(k as usize)
}

pub fn constant(n: &str) -> Option<Value> {
    Some(match n {
        "pi" => Value::Num(std::f64::consts::PI),
        "X" => Value::vec3(Vec3::X),
        "Y" => Value::vec3(Vec3::Y),
        "Z" => Value::vec3(Vec3::Z),
        "XY" => Value::Plane(Frame::WORLD),
        "XZ" => Value::Plane(crate::shape::face_frame(Vec3::ZERO, -Vec3::Y)?),
        "YZ" => Value::Plane(crate::shape::face_frame(Vec3::ZERO, Vec3::X)?),
        _ => return None,
    })
}

pub fn unknown_name<'n>(w: &Words, n: &str, known: impl Iterator<Item = &'n str>) -> String {
    let mut all: Vec<&str> = known.chain(sig::WORDS).chain(sig::CONSTANTS).chain(w.sigs.iter().filter(|s| w.constant(s.name).is_some()).map(|s| s.name)).collect();
    all.sort_unstable();
    if let Some(c) = closest(n, all) { return format!("did you mean `{c}`?"); }
    if let Some(f) = sig::foreign(n) { return format!("write {f}"); }
    if let Some(s) = w.function(n) { return format!("call it: {}", s.usage()); }
    format!("assign it first: {n} = ...")
}

pub fn unknown_function<'n>(w: &Words, n: &str, defs: impl Iterator<Item = &'n str>) -> String {
    if let Some(f) = sig::foreign(n) { return format!("write {f}"); }
    if let Some(s) = w.methods(n, Ty::ANY).first() { return format!("it is a method: write {}.{}", if s.host { "x" } else { "b" }, s.usage()); }
    let mut all: Vec<&str> = defs.chain(w.sigs.iter().filter(|s| s.recv == Ty::NEVER).map(|s| s.name)).collect();
    all.sort_unstable();
    closest(n, all).map_or("define it with `def`, or combine box, cylinder, extrude and revolve".into(), |c| format!("did you mean `{c}`?"))
}

pub fn unknown_method(w: &Words, name: &str, ty: Ty) -> String {
    let fits: Vec<&str> = w.sigs.iter().filter(|s| s.recv.meets(ty)).map(|s| s.name).collect();
    if name == "workplane" { return "use .hole(d, on=top), or shape.on(b, top)".into(); }
    if ty == Ty::PICK && matches!(name, "edges" | "faces") { return "give all selectors at once: b.edges(top, circle)".into(); }
    if ty == Ty::LIST && w.core_method(name).is_some_and(|s| s.recv.meets(Ty::BODY)) { return "join the bodies first: union(list)".into(); }
    if ty == Ty::SHAPE && name == "shell" { return "for a wall of 2 write s-s.offset(-2)".into(); }
    if ty == Ty::SHAPE && w.core_method(name).is_some_and(|s| s.recv.meets(Ty::BODY)) { return "extrude or revolve the shape first".into(); }
    if let Some(c) = closest(name, fits.iter().copied()) { return format!("did you mean .{c}?"); }
    if let Some(s) = w.function(name) { return format!("it is a function: write {}", s.usage()); }
    if fits.is_empty() { return "it has no methods".into(); }
    format!("it has {}", fits.iter().take(14).copied().collect::<Vec<_>>().join(", "))
}

pub fn bind(w: &Words, line: u32, sig: &'static Sig, vals: Vec<(Option<Name>, Value)>) -> Ev<Bound> {
    let types: Vec<(Option<&str>, Ty)> = vals.iter().map(|(n, v)| (n.as_deref(), v.ty())).collect();
    let slots = sig::assign(w, sig, &types).map_err(|(m, f)| Halt::Diag(Diag::new(line, m).fix(f)))?;
    let mut b = Bound { sig, vals: vec![None; sig.params.len()], rest: vec![], filters: vec![], label: None, slots, on_text: "on=".into() };
    for (i, (_, v)) in vals.into_iter().enumerate() {
        match b.slots[i] {
            Slot::Param(i) => b.vals[i] = Some(v),
            Slot::Rest => b.rest.push(v),
            Slot::Filter(f) => b.filters.push((f, v)),
            Slot::Label => if let Value::Str(s) = v { b.label = Some(s) },
        }
    }
    Ok(b)
}
