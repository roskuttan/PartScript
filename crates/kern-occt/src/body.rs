//! A solid or flat sheet with the features its faces and edges came from.
use crate::fail::{Explain, Res};
use crate::measure::{Info, measure};
use kern_math::Aabb3;
use kern_script::kernel::{EdgeInfo, FaceInfo, KernelError, Mass};
use occt_topo::brep::tool as bt;
use occt_topo::{Builder, Edge, Explorer, Face, IndexedMapOfShape, Orientation, Shape, ShapeEnum};
use std::sync::{Arc, OnceLock};

/// Features that own a face or edge, the first one first; more than one where touching faces
/// in one plane or cylinder became one.
pub type Tags = Vec<u32>;

/// One pass of a face's boundary along an edge.
#[derive(Clone, Debug)]
pub struct Side {
    pub face: usize,
    /// Position of the wire in the face.
    pub wire: usize,
    /// Runs against the edge, as seen with the material on the left.
    pub reversed: bool,
}

pub struct RealEdge {
    pub edge: Edge,
    /// Two for a closed body, one at the rim of a sheet.
    pub sides: Vec<Side>,
}

/// The parts of a shape in a fixed order, without seams and points that pose as edges.
pub struct Parts {
    pub faces: Vec<Face>,
    pub edges: Vec<RealEdge>,
}

impl Parts {
    pub fn of(shape: &Shape) -> Self {
        let mut faces: Vec<Face> = vec![];
        let mut seen = IndexedMapOfShape::new();
        let mut ex = Explorer::find(shape, ShapeEnum::Face);
        while ex.more() {
            let f = ex.current();
            if !seen.contains(f) { seen.add(f); faces.push(Face::from_shape_unchecked(f.clone())); }
            ex.next();
        }
        let mut map = IndexedMapOfShape::new();
        let mut edges: Vec<RealEdge> = vec![];
        for (i, f) in faces.iter().enumerate() {
            let turned = f.as_shape().orientation() == Orientation::Reversed;
            for (w, wire) in children(&f.oriented(Orientation::Forward).into_shape()).iter().enumerate() {
                for e in children(wire) {
                    if e.shape_type() != ShapeEnum::Edge { continue; }
                    let n = map.extent();
                    let k = map.add(&e);
                    let o = e.orientation();
                    if k > n { edges.push(RealEdge { edge: Edge::from_shape_unchecked(e).oriented(Orientation::Forward), sides: vec![] }); }
                    if matches!(o, Orientation::Forward | Orientation::Reversed) {
                        edges[k - 1].sides.push(Side { face: i, wire: w, reversed: (o == Orientation::Reversed) != turned });
                    }
                }
            }
        }
        edges.retain(|e| !bt::degenerated(&e.edge) && !(e.sides.len() == 2 && e.sides[0].face == e.sides[1].face));
        Self { faces, edges }
    }

    /// Every edge has material on exactly one side of each of its two faces.
    pub fn open_edges(&self) -> usize { self.edges.iter().filter(|e| e.sides.len() != 2 || e.sides[0].reversed == e.sides[1].reversed).count() }

    pub fn face_index(&self) -> Index { Index::new(self.faces.iter().map(|f| f.as_shape())) }
    pub fn edge_index(&self) -> Index { Index::new(self.edges.iter().map(|e| e.edge.as_shape())) }
}

/// Finds a face or edge of the port in a list.
pub struct Index { map: IndexedMapOfShape }

impl Index {
    pub fn new<'a>(it: impl Iterator<Item = &'a Shape>) -> Self {
        let mut map = IndexedMapOfShape::new();
        it.for_each(|s| { map.add(s); });
        Self { map }
    }
    pub fn get(&self, s: &Shape) -> Option<usize> { self.map.find_index(s).checked_sub(1) }
}

pub fn children(s: &Shape) -> Vec<Shape> {
    let mut v = vec![];
    let mut it = occt_topo::topods::Iterator::of(s);
    while it.more() { v.push(it.value().clone()); it.next(); }
    v
}

pub fn all(s: &Shape, kind: ShapeEnum) -> Vec<Shape> {
    let mut m = IndexedMapOfShape::new();
    let mut ex = Explorer::find(s, kind);
    let mut v = vec![];
    while ex.more() {
        if !m.contains(ex.current()) { m.add(ex.current()); v.push(ex.current().clone()); }
        ex.next();
    }
    v
}

pub fn compound(v: impl IntoIterator<Item = Shape>) -> Res<Shape> {
    let c = Builder.make_compound();
    for s in v { Builder.add(c.as_shape(), &s).because("the solids cannot be put together")?; }
    Ok(c.into_shape())
}

pub struct Inner {
    pub shape: Shape,
    /// Faces without thickness, such as a section.
    pub sheet: bool,
    pub parts: Parts,
    pub face_tags: Vec<Tags>,
    pub edge_tags: Vec<Tags>,
    info: OnceLock<Res<Info>>,
}

/// One connected solid or sheet.
#[derive(Clone)]
pub struct Body(Arc<Inner>);

impl std::ops::Deref for Body {
    type Target = Inner;
    fn deref(&self) -> &Inner { &self.0 }
}

impl Body {
    pub fn new(shape: Shape, parts: Parts, face_tags: Vec<Tags>, edge_tags: Vec<Tags>) -> Self {
        debug_assert!(parts.faces.len() == face_tags.len() && parts.edges.len() == edge_tags.len());
        let sheet = shape.shape_type() != ShapeEnum::Solid;
        Self(Arc::new(Inner { shape, sheet, parts, face_tags, edge_tags, info: OnceLock::new() }))
    }

    /// Everything in it belongs to one feature.
    pub fn made(shape: Shape, feature: u32) -> Self {
        let parts = Parts::of(&shape);
        let (f, e) = (vec![vec![feature]; parts.faces.len()], vec![vec![feature]; parts.edges.len()]);
        Self::new(shape, parts, f, e)
    }

    pub fn info(&self) -> Res<&Info> { self.info.get_or_init(|| measure(self)).as_ref().map_err(KernelError::clone) }
    pub fn faces(&self) -> Res<&[FaceInfo]> { Ok(&self.info()?.faces) }
    pub fn edges(&self) -> Res<&[EdgeInfo]> { Ok(&self.info()?.edges) }
    pub fn mass(&self) -> Res<Mass> { Ok(self.info()?.mass) }
    pub fn bounds(&self) -> Res<Aabb3> { Ok(self.info()?.bounds) }

    pub fn face(&self, i: usize) -> Res<&Face> { self.parts.faces.get(i).because("internal error: no such face") }
    pub fn edge(&self, i: usize) -> Res<&Edge> { Ok(&self.parts.edges.get(i).because("internal error: no such edge")?.edge) }
}
