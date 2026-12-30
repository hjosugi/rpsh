use crate::Value;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

/// A reference to a hashtable, custom object or class instance. Cloning the
/// handle keeps the object, as assigning it to another variable does in
/// PowerShell.
///
/// Readers take a snapshot, so no borrow is held while a script runs; a write
/// copies the entries only while a snapshot is still in use.
#[derive(Clone, Default)]
pub struct Object(Rc<RefCell<Storage>>);

#[derive(Default)]
struct Storage {
    entries: Entries,
    // Ordinary small objects only pay for a pointer. Enumeration always
    // follows entries; this table accelerates repeated dictionary operations.
    #[expect(
        clippy::box_collection,
        reason = "keep the index header out of every small object"
    )]
    index: Option<Box<HashMap<String, usize>>>,
}

impl Storage {
    fn index_dictionary(&mut self) -> bool {
        if self.index.is_some() {
            return true;
        }
        if self.entries.len() < 32 {
            return false;
        }
        let mut dictionary = false;
        for (key, value) in self.entries.iter() {
            if key == "__TypeName" {
                dictionary = matches!(value,Value::String(ty) if matches!(ty.as_ascii(),Some("System.Collections.Hashtable" | "System.Collections.Specialized.OrderedDictionary")));
            } else if key.starts_with("__") {
                return false;
            }
        }
        if !dictionary {
            return false;
        }
        let mut index = HashMap::with_capacity(self.entries.len());
        for (i, (key, _)) in self.entries.iter().enumerate() {
            index.entry(key.to_ascii_lowercase()).or_insert(i);
        }
        self.index = Some(Box::new(index));
        true
    }
}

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
        Self(Rc::new(RefCell::new(Storage {
            entries: Rc::new(entries),
            index: None,
        })))
    }

    /// The entries as they are now. Later writes do not change the snapshot.
    pub fn entries(&self) -> Entries {
        Rc::clone(&self.0.borrow().entries)
    }

    /// Changes the entries for every holder of the object. `change` must not
    /// run script code, which could read this object again.
    pub fn update<R>(&self, change: impl FnOnce(&mut Vec<(String, Value)>) -> R) -> R {
        let mut storage = self.0.borrow_mut();
        storage.index = None;
        change(Rc::make_mut(&mut storage.entries))
    }

    /// None delegates to normal member resolution for small and special objects.
    pub fn indexed_lookup(&self, name: &str) -> Option<Value> {
        let mut storage = self.0.borrow_mut();
        if name.starts_with("__") || !storage.index_dictionary() {
            return None;
        }
        let index = storage.index.as_ref()?;
        Some(
            index
                .get(&name.to_ascii_lowercase())
                .map_or(Value::Null, |&i| storage.entries[i].1.clone()),
        )
    }

    /// Update the dictionary and its index together without disturbing snapshots.
    pub fn indexed_assign(&self, name: &str, value: &Value) -> bool {
        let mut storage = self.0.borrow_mut();
        if name.starts_with("__") || !storage.index_dictionary() {
            return false;
        }
        let Storage { entries, index } = &mut *storage;
        let entries = Rc::make_mut(entries);
        let pos = *index
            .as_mut()
            .expect("index initialized")
            .entry(name.to_ascii_lowercase())
            .or_insert(entries.len());
        if pos == entries.len() {
            entries.push((name.to_owned(), value.clone()));
        } else {
            entries[pos].1 = value.clone();
        }
        true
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
