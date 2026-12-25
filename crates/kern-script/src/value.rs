use crate::ast::{Def, Name};
use crate::kernel::{Path, Profile};
use crate::select::{Sel, What};
use crate::shape::Elem;
use crate::sig::Ty;
use crate::world::Thing;
use kern_math::{Frame, Vec3};
use std::sync::Arc;

pub type NodeId = u32;

/// How a script names a feature in a selection.
#[derive(Clone, Debug, PartialEq)]
pub enum Feat {
    /// Everything that these bodies are made of.
    Of(Vec<NodeId>),
    /// Given with `name=`.
    Label(Name),
    /// The last operation on the selected body.
    New,
}

#[derive(Clone, Debug)]
pub struct Pick {
    pub body: NodeId,
    pub what: What,
    pub sel: Arc<Sel<Feat>>,
    /// The script's own words.
    pub text: Arc<str>,
}

#[derive(Clone, Debug)]
pub struct List {
    pub items: Vec<Value>,
    /// 1 + the depth of the deepest list inside.
    pub depth: u8,
}

#[derive(Clone, Debug)]
pub enum Value {
    None,
    Num(f64),
    Bool(bool),
    Str(Name),
    List(Arc<List>),
    Body(NodeId),
    Shape(Arc<Profile>),
    Path(Arc<Path>),
    Elem(Arc<Elem>),
    Sel(Arc<Sel<Feat>>),
    Pick(Arc<Pick>),
    Plane(Frame),
    /// The result of a query that has not run yet.
    Lazy(NodeId, Ty),
    Def(Arc<Def>),
    /// Something of the host's.
    Thing(Thing),
    /// Stands for a result that an earlier, reported error made impossible.
    Poison,
}

impl Value {
    pub fn ty(&self) -> Ty {
        match self {
            Value::None => Ty::NONE,
            Value::Num(_) => Ty::NUM,
            Value::Bool(_) => Ty::BOOL,
            Value::Str(_) => Ty::STR,
            Value::List(_) => Ty::LIST,
            Value::Body(_) => Ty::BODY,
            Value::Shape(_) => Ty::SHAPE,
            Value::Path(_) => Ty::PATH,
            Value::Elem(_) => Ty::ELEM,
            Value::Sel(_) => Ty::SEL,
            Value::Pick(_) => Ty::PICK,
            Value::Plane(_) => Ty::PLANE,
            Value::Lazy(_, t) => *t,
            Value::Def(_) => Ty::NEVER,
            Value::Thing(t) => Ty::thing(t.kind),
            Value::Poison => Ty::ANY,
        }
    }

    pub fn vec3(v: Vec3) -> Value { Value::List(Arc::new(List { items: vec![Value::Num(v.x), Value::Num(v.y), Value::Num(v.z)], depth: 1 })) }

    pub fn is_poison(&self) -> bool {
        match self { Value::Poison => true, Value::List(l) => l.items.iter().any(Value::is_poison), _ => false }
    }
}

pub fn is_number(v: &Value) -> bool { matches!(v, Value::Num(_)) || matches!(v, Value::Lazy(_, t) if *t == Ty::NUM) }

/// An answer that will be a list, such as `b.center`.
pub fn lazy_list(v: &Value) -> bool { matches!(v, Value::Lazy(_, t) if *t == Ty::LIST) }

/// Two or three numbers.
pub fn is_point(l: &List) -> bool { (2..=3).contains(&l.items.len()) && l.items.iter().all(is_number) }

/// What to call a point or a list of them.
pub fn points(v: &Value) -> Option<&'static str> {
    let Value::List(l) = v else { return None };
    if is_point(l) { return Some("a point"); }
    (!l.items.is_empty() && l.items.iter().all(|v| matches!(v, Value::List(l) if is_point(l)))).then_some("a list of points")
}
