use crate::Value;
use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::Rc;

/// A reference to a hashtable, custom object or class instance. Cloning the
/// handle keeps the object, as assigning it to another variable does in
/// PowerShell.
///
/// Readers take a snapshot, so no borrow is held while a script runs; a write
/// copies the entries only while a snapshot is still in use.
#[derive(Clone, Default)]
pub struct Object(Rc<RefCell<Entries>>);

/// A snapshot of an object's properties in order.
type Entries = Rc<Vec<(String, Value)>>;

thread_local! {
    static DEPTH: Cell<usize> = const { Cell::new(0) };
}

/// An object may contain itself, so anything that follows one object into
/// another has to stop somewhere. Returns `None` past `limit` levels.
pub fn nested<R>(limit: usize, visit: impl FnOnce() -> R) -> Option<R> {
    let depth = DEPTH.get();
    if depth >= limit {
        return None;
    }
    DEPTH.set(depth + 1);
    let result = visit();
    DEPTH.set(depth);
    Some(result)
}

impl Object {
    pub fn new(entries: Vec<(String, Value)>) -> Self {
        Self(Rc::new(RefCell::new(Rc::new(entries))))
    }

    /// The entries as they are now. Later writes do not change the snapshot.
    pub fn entries(&self) -> Entries {
        Rc::clone(&self.0.borrow())
    }

    /// Changes the entries for every holder of the object. `change` must not
    /// run script code, which could read this object again.
    pub fn update<R>(&self, change: impl FnOnce(&mut Vec<(String, Value)>) -> R) -> R {
        change(Rc::make_mut(&mut self.0.borrow_mut()))
    }

    /// Points this handle alone at a changed copy, leaving other holders as
    /// they were.
    pub fn detach(&mut self, change: impl FnOnce(&mut Vec<(String, Value)>)) {
        let mut entries = self.entries().as_ref().clone();
        change(&mut entries);
        *self = Self::new(entries);
    }

    /// Whether both handles name one object.
    pub fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl fmt::Debug for Object {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let entries = self.entries();
        f.debug_list()
            .entries(entries.iter().map(|(key, _)| key))
            .finish()
    }
}

/// Equal when they are one object or hold equal entries.
impl PartialEq for Object {
    fn eq(&self, other: &Self) -> bool {
        self.same(other) || nested(32, || *self.entries() == *other.entries()).unwrap_or(false)
    }
}
