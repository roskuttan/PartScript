//! Decides what has to be modelled, takes unchanged results from the cache, and runs the
//! rest at the same time where nothing depends on each other.
use crate::diag::Diag;
use crate::exec::{self, Fail, Job, Outcome, Val};
use crate::graph::{Graph, Op};
use crate::hash::Hasher;
use crate::kernel::{BoolOp, Cancel, Kernel};
use crate::value::NodeId;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Warning {
    /// Of the operation it is about.
    key: u128,
    /// The step in that operation.
    step: usize,
    text: Arc<str>,
    fix: Option<Arc<str>>,
    fate: Fate,
}

impl Warning {
    fn about(&self) -> (u128, usize, &str) { (self.key, self.step, &self.text) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Fate {
    /// About loose pieces that a later step joined, cut with or counted again: not worth telling.
    Settled,
    Loose,
    Stays,
}

/// More than this per result says nothing new.
const MAX_WARNINGS: usize = 50;

pub struct Done<B> {
    pub val: Result<Val<B>, Fail>,
    /// Of this operation and all it is made from. Kept together, because when this result
    /// comes from the cache its inputs are not looked at again.
    warnings: Arc<[Warning]>,
    bytes: usize,
}

struct Entry<B> {
    done: Arc<Done<B>>,
    used: u64,
}

/// Results of earlier runs by content hash. Bounded; the least recently used go first.
pub struct Cache<B> {
    map: HashMap<u128, Entry<B>>,
    max_bytes: usize,
    tick: u64,
}

impl<B> Cache<B> {
    pub fn new(max_bytes: usize) -> Self { Self { map: HashMap::new(), max_bytes, tick: 0 } }
    pub fn len(&self) -> usize { self.map.len() }
    pub fn bytes(&self) -> usize { self.map.values().map(|e| e.done.bytes).sum() }
    pub fn clear(&mut self) { self.map.clear(); }

    fn get(&mut self, key: u128) -> Option<Arc<Done<B>>> {
        self.tick += 1;
        let e = self.map.get_mut(&key)?;
        e.used = self.tick;
        Some(e.done.clone())
    }
    fn put(&mut self, key: u128, done: Arc<Done<B>>) {
        self.tick += 1;
        self.map.insert(key, Entry { done, used: self.tick });
    }
    pub fn trim(&mut self) {
        let mut total = self.bytes();
        if total <= self.max_bytes { return; }
        let mut old: Vec<(u64, u128, usize)> = self.map.iter().map(|(k, e)| (e.used, *k, e.done.bytes)).collect();
        old.sort_unstable();
        for (_, k, b) in old {
            if total <= self.max_bytes { break; }
            self.map.remove(&k);
            total -= b;
        }
    }
}

/// What a run did, for hosts and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Operations and queries in the script after merging identical ones.
    pub nodes: usize,
    /// Of those, how many ran.
    pub computed: usize,
    /// Results taken from the cache.
    pub reused: usize,
}

/// One unit of work: a node, or a run of booleans or moves combined into one.
struct Step {
    /// First to last; the result belongs to the last.
    chain: Vec<NodeId>,
    deps: Vec<NodeId>,
    key: u128,
}

pub struct Engine<'a, K: Kernel> {
    kernel: &'a K,
    cache: &'a mut Cache<K::Body>,
    pub graph: Graph,
    done: HashMap<NodeId, Arc<Done<K::Body>>>,
    steps: HashMap<NodeId, Step>,
    keys: HashMap<NodeId, u128>,
    chains: HashMap<u128, Vec<NodeId>>,
    pub cancel: Cancel,
    bytes: AtomicUsize,
    max_bytes: usize,
    pub stats: Stats,
    pool: Option<&'a rayon::ThreadPool>,
}

fn combinable(op: &Op, base: &Op) -> bool {
    match (op, base) {
        (Op::Move(_), Op::Move(_)) => true,
        (Op::Bool(a), Op::Bool(b)) => a == b && *a != BoolOp::Intersection,
        _ => false,
    }
}

impl<'a, K: Kernel> Engine<'a, K> {
    pub fn new(kernel: &'a K, cache: &'a mut Cache<K::Body>, cancel: Cancel, max_bytes: usize, pool: Option<&'a rayon::ThreadPool>) -> Self {
        Self { kernel, cache, graph: Graph::default(), done: HashMap::new(), steps: HashMap::new(), keys: HashMap::new(), chains: HashMap::new(), cancel, bytes: AtomicUsize::new(0), max_bytes, stats: Stats::default(), pool }
    }

    pub fn in_pool<T: Send>(&self, f: impl FnOnce() -> T + Send) -> T { match self.pool { Some(p) => p.install(f), None => f() } }

    pub fn kernel(&self) -> &K { self.kernel }
    pub fn get(&self, n: NodeId) -> Option<&Arc<Done<K::Body>>> { self.done.get(&n) }
    pub fn out_of_memory(&self) -> bool { self.bytes.load(Ordering::Relaxed) > self.max_bytes }

    /// Adds the steps that the targets need. `roots` are results the script still holds, which
    /// are therefore not absorbed into a later operation. A step stays as it was first
    /// planned, and the cache has no say in it, so an incremental run plans what a full one does.
    fn plan(&mut self, targets: &[NodeId], roots: &BTreeSet<NodeId>) {
        let mut steps: BTreeMap<NodeId, Step> = BTreeMap::new();
        let mut stack: Vec<NodeId> = targets.to_vec();
        while let Some(n) = stack.pop() {
            if self.steps.contains_key(&n) || steps.contains_key(&n) { continue; }
            let mut chain = vec![n];
            loop {
                let first = self.graph.node(chain[chain.len() - 1]);
                let Some(base) = first.inputs.first() else { break };
                let b = self.graph.node(*base);
                if !combinable(&first.op, &b.op) || b.uses != 1 || roots.contains(base) || self.steps.contains_key(base) || steps.contains_key(base) { break; }
                chain.push(*base);
            }
            chain.reverse();
            let mut deps = self.graph.node(chain[0]).inputs.clone();
            for c in &chain[1..] { deps.extend(&self.graph.node(*c).inputs[1..]); }
            stack.extend(&deps);
            steps.insert(n, Step { chain, deps, key: 0 });
        }
        // Inputs always have a smaller id than what uses them.
        for (n, s) in &mut steps {
            let mut h = Hasher::new("key");
            h.u64(s.chain.len() as u64);
            for c in &s.chain {
                let c = self.graph.node(*c);
                h.u128(c.op_hash).u64(u64::from(c.feature)).u64(c.inputs.len() as u64).u64(c.relabel.len() as u64);
                for (a, b) in c.relabel.iter() { h.u64(u64::from(*a) << 32 | u64::from(*b)); }
            }
            for d in &s.deps { h.u128(self.keys[d]); }
            s.key = h.finish();
            self.keys.insert(*n, s.key);
            self.chains.entry(s.key).or_insert_with(|| s.chain.clone());
        }
        self.steps.extend(steps);
    }

    fn job(&self, s: &Step, input: &dyn Fn(NodeId) -> Option<Val<K::Body>>) -> Option<Job<'_, K::Body>> {
        let nodes: Vec<_> = s.chain.iter().map(|c| self.graph.node(*c)).collect();
        let mut relabel = nodes[0].relabel.to_vec();
        for n in &nodes[1..] {
            for r in &mut relabel { if let Ok(i) = n.relabel.binary_search_by_key(&r.1, |p| p.0) { r.1 = n.relabel[i].1; } }
        }
        Some(Job {
            ops: nodes.iter().map(|n| &n.op).collect(),
            features: nodes.iter().map(|n| n.feature).collect(),
            relabel,
            inputs: s.deps.iter().map(|d| input(*d)).collect::<Option<_>>()?,
            tools: nodes.iter().map(|n| n.inputs.len().saturating_sub(1)).collect(),
        })
    }

    /// Makes every target available through [`Self::get`].
    pub fn run(&mut self, targets: &[NodeId], roots: &BTreeSet<NodeId>) {
        self.plan(targets, roots);
        // From the results back to the inputs: a cached result makes its inputs unnecessary.
        let mut todo: BTreeSet<NodeId> = BTreeSet::new();
        let mut stack: Vec<NodeId> = targets.to_vec();
        while let Some(n) = stack.pop() {
            if self.done.contains_key(&n) || todo.contains(&n) { continue; }
            let s = &self.steps[&n];
            if let Some(d) = self.cache.get(s.key) {
                self.stats.reused += 1;
                self.count(d.bytes);
                self.done.insert(n, d);
            } else {
                todo.insert(n);
                stack.extend(&self.steps[&n].deps);
            }
        }
        let order: Vec<NodeId> = todo.iter().copied().collect();
        let place: HashMap<NodeId, usize> = order.iter().enumerate().map(|(i, n)| (*n, i)).collect();
        let slots: Vec<OnceLock<Arc<Done<K::Body>>>> = order.iter().map(|_| OnceLock::new()).collect();
        let mut users: Vec<Vec<usize>> = vec![vec![]; order.len()];
        let waiting: Vec<AtomicUsize> = order.iter().enumerate().map(|(i, n)| {
            let mut deps: Vec<usize> = self.steps[n].deps.iter().filter_map(|d| place.get(d).copied()).collect();
            deps.sort_unstable();
            deps.dedup();
            for d in &deps { users[*d].push(i); }
            AtomicUsize::new(deps.len())
        }).collect();
        let ready: Vec<usize> = (0..order.len()).filter(|i| waiting[*i].load(Ordering::Relaxed) == 0).collect();
        let shared = Shared { engine: self, order: &order, place: &place, slots: &slots, users: &users, waiting: &waiting };
        self.in_pool(|| rayon::scope(|s| for i in ready { let shared = &shared; s.spawn(move |s| shared.work(s, i)); }));

        for (i, slot) in slots.into_iter().enumerate() {
            let Some(d) = slot.into_inner() else { continue };
            self.stats.computed += 1;
            if !matches!(d.val, Err(Fail::Input | Fail::Cancelled)) { self.cache.put(self.steps[&order[i]].key, d.clone()); }
            self.done.insert(order[i], d);
        }
    }

    fn count(&self, bytes: usize) {
        if self.bytes.fetch_add(bytes, Ordering::Relaxed).saturating_add(bytes) > self.max_bytes { self.cancel.abort(); }
    }

    /// The error of a failed node, unless it only passes on that of an input.
    pub fn error(&self, n: NodeId) -> Option<Diag> {
        let Err(Fail::Op { step, msg, fix }) = &self.done.get(&n)?.val else { return None };
        let node = self.graph.node(self.chains[&self.keys[&n]].get(*step).copied().unwrap_or(n));
        let fill = |s: &str| s.replace("{sel}", &format!("`{}`", node.text));
        Some(Diag { line: node.site.line, caller: node.site.caller, msg: format!("{}: {}", node.op.title(), fill(msg)), fix: fix.as_deref().map(fill) })
    }

    pub fn errors(&self) -> Vec<Diag> { self.done.keys().filter_map(|n| self.error(*n)).collect() }

    pub fn warnings(&self) -> Vec<Diag> {
        let all: BTreeSet<&Warning> = self.done.values().flat_map(|d| d.warnings.iter()).collect();
        let settled: BTreeSet<_> = all.iter().filter(|w| w.fate == Fate::Settled).map(|w| w.about()).collect();
        all.iter().filter(|w| !settled.contains(&w.about())).filter_map(|w| {
            let node = self.graph.node(*self.chains.get(&w.key)?.get(w.step)?);
            Some(Diag { line: node.site.line, caller: node.site.caller, msg: format!("{}: {}", node.op.title(), w.text), fix: w.fix.as_deref().map(String::from) })
        }).collect()
    }

    pub fn finish(self) -> Stats {
        self.cache.trim();
        Stats { nodes: self.graph.nodes.len(), ..self.stats }
    }
}

struct Shared<'e, 'a, K: Kernel> {
    engine: &'e Engine<'a, K>,
    order: &'e [NodeId],
    place: &'e HashMap<NodeId, usize>,
    slots: &'e [OnceLock<Arc<Done<K::Body>>>],
    users: &'e [Vec<usize>],
    waiting: &'e [AtomicUsize],
}

impl<K: Kernel> Shared<'_, '_, K> {
    fn lookup(&self, n: NodeId) -> Option<&Arc<Done<K::Body>>> {
        match self.place.get(&n) { Some(i) => self.slots[*i].get(), None => self.engine.done.get(&n) }
    }

    fn work<'s>(&'s self, scope: &rayon::Scope<'s>, i: usize) {
        let step = &self.engine.steps[&self.order[i]];
        let input = |n: NodeId| self.lookup(n).and_then(|d| d.val.as_ref().ok().cloned());
        let out = match self.engine.job(step, &input) {
            None => {
                let stopped = step.deps.iter().any(|d| matches!(self.lookup(*d).map(|d| &d.val), Some(Err(Fail::Cancelled))));
                Outcome { val: Err(if stopped { Fail::Cancelled } else { Fail::Input }), warnings: vec![] }
            }
            // A bug in the kernel must not take the host down with it.
            Some(job) => catch_unwind(AssertUnwindSafe(|| exec::run(self.engine.kernel, &job, &self.engine.cancel))).unwrap_or_else(|p| {
                let text = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
                let text: String = text.lines().next().unwrap_or("").chars().take(120).collect();
                Outcome { val: Err(Fail::Op { step: 0, msg: format!("the kernel crashed: {text}"), fix: Some("change the sizes slightly, and report this script as a bug".into()) }), warnings: vec![] }
            }),
        };
        let mut warnings: Vec<Warning> = vec![];
        let settles = matches!(&out.val, Ok(Val::Body(b)) if b.len() == 1) || out.warnings.iter().any(|w| w.loose);
        let cuts = matches!(self.engine.graph.node(step.chain[0]).op, Op::Bool(BoolOp::Difference | BoolOp::Intersection));
        for (i, d) in step.deps.iter().enumerate() {
            let Some(d) = self.lookup(*d) else { continue };
            warnings.extend(d.warnings.iter().cloned().map(|mut w| { if w.fate == Fate::Loose && (settles || cuts && i > 0) { w.fate = Fate::Settled; } w }));
        }
        warnings.extend(out.warnings.into_iter().map(|w| Warning { key: step.key, step: w.step, text: w.text.into(), fix: w.fix.map(Arc::from), fate: if w.loose { Fate::Loose } else { Fate::Stays } }));
        warnings.sort_unstable();
        warnings.dedup();
        warnings.truncate(MAX_WARNINGS);
        let size = 200 + warnings.len() * 80 + match &out.val {
            Ok(Val::Body(b)) => b.iter().map(|b| self.engine.kernel.size(b)).sum(),
            Ok(Val::Topo(t)) => t.faces.len() * 160 + t.edges.len() * 200,
            Ok(Val::Text(s)) => s.len(),
            Ok(Val::Mass(_) | Val::Bounds(_) | Val::Num(_) | Val::Bool(_) | Val::Vec(_)) => 0,
            Err(_) => 200,
        };
        self.engine.count(size);
        // The slot is empty: every node is worked on once.
        let _ = self.slots[i].set(Arc::new(Done { val: out.val, warnings: warnings.into(), bytes: size }));
        for u in &self.users[i] {
            if self.waiting[*u].fetch_sub(1, Ordering::AcqRel) == 1 { let u = *u; scope.spawn(move |s| self.work(s, u)); }
        }
    }
}
