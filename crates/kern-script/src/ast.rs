//! Syntax tree. Its depth is limited by the parser, so recursive walks are safe.
use std::collections::BTreeSet;
use std::sync::Arc;

pub type Name = Arc<str>;

#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    pub kind: Kind,
    pub line: u32,
    /// Byte range in the source.
    pub span: (usize, usize),
    /// 1 + the depth of the deepest child.
    pub depth: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp { Add, Sub, Mul, Div, FloorDiv, Mod, Pow, And }

impl BinOp {
    pub fn text(self) -> &'static str {
        match self {
            BinOp::Add => "+", BinOp::Sub => "-", BinOp::Mul => "*", BinOp::Div => "/",
            BinOp::FloorDiv => "//", BinOp::Mod => "%", BinOp::Pow => "**", BinOp::And => "&",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmpOp { Eq, Ne, Lt, Le, Gt, Ge, In, NotIn }

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Num(f64),
    Str(Name),
    Bool(bool),
    None,
    Name(Name),
    /// `z=5` between other selectors, as in `circle and z=5`.
    Filter(&'static str, Box<Expr>),
    /// Text pieces and `{value:.places}` pieces.
    FStr(Vec<FPart>),
    List(Vec<Expr>),
    Comp { elt: Box<Expr>, clauses: Vec<Clause> },
    Neg(Box<Expr>),
    Not(Box<Expr>),
    And(Vec<Expr>),
    Or(Vec<Expr>),
    Bin(BinOp, Box<Expr>, Box<Expr>),
    /// `a < b < c`
    Cmp(Box<Expr>, Vec<(CmpOp, Expr)>),
    If { cond: Box<Expr>, yes: Box<Expr>, no: Box<Expr> },
    Call { name: Name, args: Vec<Arg> },
    /// `recv.name(args)`, or `recv.name` when `args` is `None`.
    Method { recv: Box<Expr>, name: Name, args: Option<Vec<Arg>> },
    Index(Box<Expr>, Box<Expr>),
    Slice(Box<Expr>, Option<Box<Expr>>, Option<Box<Expr>>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum FPart {
    Text(String),
    Value(Expr, Option<usize>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Clause {
    For { vars: Vec<Name>, iter: Expr },
    If(Expr),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arg {
    pub name: Option<Name>,
    pub value: Expr,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stmt {
    pub kind: StmtKind,
    pub line: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StmtKind {
    /// `a = v` or `a, b = v`
    Assign { vars: Vec<Name>, value: Expr },
    /// `a = b = v`: all get the same value.
    Same { vars: Vec<Name>, value: Expr },
    Aug { var: Name, op: BinOp, value: Expr },
    /// `list[i] = v`
    SetIndex { var: Name, index: Expr, value: Expr },
    Expr(Expr),
    If { arms: Vec<(Expr, Vec<Stmt>)>, other: Vec<Stmt> },
    For { vars: Vec<Name>, iter: Expr, body: Vec<Stmt> },
    While { cond: Expr, body: Vec<Stmt> },
    Def(Arc<Def>),
    Return(Option<Expr>),
    Assert(Expr),
    Break,
    Continue,
    Pass,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Def {
    pub name: Name,
    pub params: Vec<(Name, Option<Expr>)>,
    pub body: Vec<Stmt>,
    pub line: u32,
}

impl Expr {
    /// The variable at the left end of a method chain: `b` in `b.edges(Z).fillet(2)`.
    pub fn root_var(&self) -> Option<&Name> {
        match &self.kind {
            Kind::Name(n) => Some(n),
            Kind::Method { recv, .. } => recv.root_var(),
            _ => None,
        }
    }

    pub fn for_each_child<'a>(&'a self, f: &mut dyn FnMut(&'a Expr)) {
        match &self.kind {
            Kind::Num(_) | Kind::Str(_) | Kind::Bool(_) | Kind::None | Kind::Name(_) => {}
            Kind::FStr(p) => p.iter().for_each(|p| if let FPart::Value(e, _) = p { f(e) }),
            Kind::List(v) | Kind::And(v) | Kind::Or(v) => v.iter().for_each(f),
            Kind::Comp { elt, clauses } => {
                f(elt);
                for c in clauses { match c { Clause::For { iter, .. } => f(iter), Clause::If(e) => f(e) } }
            }
            Kind::Neg(a) | Kind::Not(a) | Kind::Filter(_, a) => f(a),
            Kind::Bin(_, a, b) | Kind::Index(a, b) => { f(a); f(b); }
            Kind::Cmp(a, rest) => { f(a); rest.iter().for_each(|(_, e)| f(e)); }
            Kind::If { cond, yes, no } => { f(cond); f(yes); f(no); }
            Kind::Call { args, .. } => args.iter().for_each(|a| f(&a.value)),
            Kind::Method { recv, args, .. } => { f(recv); args.iter().flatten().for_each(|a| f(&a.value)); }
            Kind::Slice(a, b, c) => { f(a); [b, c].into_iter().flatten().for_each(|e| f(e)); }
        }
    }
}

/// Every variable a block sets by assignment, `for` or `def`, in any nested block.
/// Method statements such as `b.fillet(2)` are not included: see [`Expr::root_var`].
pub fn assigned(body: &[Stmt], out: &mut BTreeSet<Name>) {
    for s in body {
        match &s.kind {
            StmtKind::Assign { vars, .. } | StmtKind::Same { vars, .. } => out.extend(vars.iter().cloned()),
            StmtKind::Aug { var, .. } | StmtKind::SetIndex { var, .. } => { out.insert(var.clone()); }
            StmtKind::Def(d) => { out.insert(d.name.clone()); }
            StmtKind::For { vars, body, .. } => { out.extend(vars.iter().cloned()); assigned(body, out); }
            StmtKind::While { body, .. } => assigned(body, out),
            StmtKind::If { arms, other } => { arms.iter().for_each(|(_, b)| assigned(b, out)); assigned(other, out); }
            StmtKind::Expr(_) | StmtKind::Return(_) | StmtKind::Assert(_) | StmtKind::Break | StmtKind::Continue | StmtKind::Pass => {}
        }
    }
}
