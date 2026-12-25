//! Words that a host adds to the language for things of its own, such as the parts of a circuit
//! board. Scripts use them like the built-in ones: the checker knows them, mistakes get the same
//! help, and everything else of the language, 2D shapes and bodies too, works beside them.
//!
//! A host lists its words in [`Words`] and answers them as a [`World`]. Then
//! [`Runner::run_in`](crate::Runner::run_in) runs a script in that world.
use crate::ast::Name;
use crate::kernel::{Path, Profile};
use crate::sig::Sig;
pub use crate::sig::Words;
use std::sync::Arc;

/// Something of the host's, by its kind and a number that only the host understands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Thing {
    /// The place of its kind in the list given to [`Words::new`].
    pub kind: u8,
    pub id: u64,
}

/// A value on its way between a script and its host.
#[derive(Clone, Debug)]
pub enum Datum {
    None,
    Num(f64),
    Bool(bool),
    Text(Name),
    List(Vec<Datum>),
    /// Points are `frame.to_world([x, y, 0])`.
    Shape(Arc<Profile>),
    Path(Arc<Path>),
    Thing(Thing),
}

/// What went wrong, and how to fix it, each one short line without a period at its end.
pub type Refusal = (String, String);

/// One use of a word. The arguments fit the types in the word's line; everything beyond that is for
/// the host to check.
#[derive(Clone, Debug)]
pub struct Call {
    pub(crate) sig: &'static Sig,
    /// What a method was called on.
    pub on: Option<Datum>,
    pub(crate) vals: Vec<Option<Datum>>,
    /// What went to the `*` parameter.
    pub rest: Vec<Datum>,
}

impl Call {
    pub fn word(&self) -> &'static str { self.sig.name }

    /// Takes the argument for the parameter with this name. `None` if it was left out or is `None`.
    pub fn take(&mut self, name: &str) -> Option<Datum> {
        let i = self.sig.params.iter().position(|p| p.name == name)?;
        self.vals[i].take().filter(|v| !matches!(v, Datum::None))
    }

    /// Whether no argument was given, so that a word that reads and sets a value reads it.
    pub fn is_bare(&self) -> bool { self.rest.is_empty() && self.vals.iter().all(Option::is_none) }

    /// How the word is written, for messages.
    pub fn usage(&self) -> String { format!("usage: {}{}", if self.on.is_some() { "." } else { "" }, self.sig.usage()) }
}

/// Something that scripts can look at and change.
///
/// Calls come in the order of the script, each once. If the report has errors, some calls may have
/// been made: a host that wants all or nothing takes them back.
pub trait World: Send {
    /// Always the same.
    fn words(&self) -> &'static Words;
    fn call(&mut self, call: Call) -> Result<Datum, Refusal>;
    /// A thing as text: its name, or in `full` what a line with only that thing prints about it.
    fn show(&mut self, thing: Thing, full: bool) -> String;
}
