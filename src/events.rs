//! Synchronous observation of mutations. Event snapshots own their data.
use crate::{Bag, BagNode, Value};
use indexmap::IndexMap;
use std::{cell::RefCell, fmt, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    Insert,
    Delete,
    UpdateValue,
    UpdateAttrs,
    UpdateValueAttrs,
}

impl EventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Insert => "ins",
            Self::Delete => "del",
            Self::UpdateValue => "upd_value",
            Self::UpdateAttrs => "upd_attrs",
            Self::UpdateValueAttrs => "upd_value_attr",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttrChange {
    pub old: Option<Value>,
    pub new: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub kind: EventKind,
    /// Actual labels, including the changed node, relative to the observer.
    pub path: Vec<String>,
    pub index: usize,
    pub before: Option<BagNode>,
    pub after: Option<BagNode>,
    pub attrs_diff: IndexMap<String, AttrChange>,
    pub reason: Option<String>,
    pub fired: bool,
}

impl Change {
    /// Upstream pathlist includes the node for updates and its parents for insert/delete.
    pub fn pathlist(&self) -> Option<&[String]> {
        match self.kind {
            EventKind::Delete if self.path.len() == 1 => None,
            EventKind::Insert | EventKind::Delete => Some(&self.path[..self.path.len() - 1]),
            _ => Some(&self.path),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum On {
    Any,
    Insert,
    Update,
    Delete,
}

/// Returning false from a subscriber stops dispatch at that scope.
pub trait Propagate {
    fn propagate(self) -> bool;
}
impl Propagate for () {
    fn propagate(self) -> bool {
        true
    }
}
impl Propagate for bool {
    fn propagate(self) -> bool {
        self
    }
}

type Callback = Arc<dyn Fn(&Change) -> bool + Send + Sync>;
type Callbacks = IndexMap<String, Callback>;

type BatchCallback = Arc<dyn Fn(&[Change]) + Send + Sync>;

thread_local! {
    static TRANSACTIONS: RefCell<Vec<Vec<Change>>> = const { RefCell::new(Vec::new()) };
}

struct BatchGuard;
impl BatchGuard {
    fn enter() -> Self {
        TRANSACTIONS.with_borrow_mut(|stack| stack.push(Vec::new()));
        Self
    }
    fn take(&self) -> Vec<Change> {
        TRANSACTIONS.with_borrow_mut(|stack| std::mem::take(stack.last_mut().unwrap()))
    }
}
impl Drop for BatchGuard {
    fn drop(&mut self) {
        TRANSACTIONS.with_borrow_mut(|stack| {
            stack.pop();
        });
    }
}

#[derive(Default)]
pub(crate) struct Listeners(Option<Box<Subscriptions>>);

#[derive(Default)]
struct Subscriptions {
    insert: Callbacks,
    update: Callbacks,
    delete: Callbacks,
    transactions: IndexMap<String, BatchCallback>,
}

// A clone is a new data tree. Subscriptions belong to the live instance.
impl Clone for Listeners {
    fn clone(&self) -> Self {
        Self::default()
    }
}
impl PartialEq for Listeners {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}
impl fmt::Debug for Listeners {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Listeners")
    }
}

impl Listeners {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_none() && TRANSACTIONS.with_borrow(Vec::is_empty)
    }
    fn subscribe(&mut self) -> &mut Subscriptions {
        self.0.get_or_insert_with(Default::default)
    }
    fn remove(&mut self, edit: impl FnOnce(&mut Subscriptions)) {
        if let Some(subs) = self.0.as_mut() {
            edit(subs);
            if subs.is_empty() {
                self.0 = None;
            }
        }
    }
}

impl Subscriptions {
    fn is_empty(&self) -> bool {
        self.insert.is_empty()
            && self.update.is_empty()
            && self.delete.is_empty()
            && self.transactions.is_empty()
    }
    fn for_each(&mut self, which: On, mut edit: impl FnMut(&mut Callbacks)) {
        if matches!(which, On::Insert | On::Any) {
            edit(&mut self.insert);
        }
        if matches!(which, On::Update | On::Any) {
            edit(&mut self.update);
        }
        if matches!(which, On::Delete | On::Any) {
            edit(&mut self.delete);
        }
    }
}

impl Bag {
    pub fn subscribe_transaction(
        &mut self,
        id: impl Into<String>,
        callback: impl Fn(&[Change]) + Send + Sync + 'static,
    ) {
        self.listeners
            .subscribe()
            .transactions
            .insert(id.into(), Arc::new(callback));
    }
    pub fn unsubscribe_transaction(&mut self, id: &str) {
        self.listeners.remove(|s| {
            s.transactions.shift_remove(id);
        });
    }
    /// Collect synchronous mutations until the closure returns. Errors and panics
    /// discard the notification batch; they do not roll back already applied data.
    pub fn transaction<R, E>(
        &mut self,
        work: impl FnOnce(&mut Self) -> Result<R, E>,
    ) -> Result<R, E> {
        let guard = BatchGuard::enter();
        let result = work(self);
        let events = guard.take();
        drop(guard);
        if result.is_ok() && !events.is_empty() {
            if let Some(s) = &self.listeners.0 {
                for cb in s.transactions.values() {
                    cb(&events);
                }
            }
        }
        result
    }
    pub fn subscribe<R: Propagate>(
        &mut self,
        id: impl Into<String>,
        which: On,
        callback: impl Fn(&Change) -> R + Send + Sync + 'static,
    ) {
        let id = id.into();
        let cb: Callback = Arc::new(move |e| callback(e).propagate());
        self.listeners.subscribe().for_each(which, |callbacks| {
            callbacks.insert(id.clone(), cb.clone());
        });
    }
    pub fn unsubscribe(&mut self, id: &str, which: On) {
        self.listeners.remove(|s| {
            s.for_each(which, |callbacks| {
                callbacks.shift_remove(id);
            })
        });
    }

    pub(crate) fn notify_change(
        &self,
        path: &[String],
        index: usize,
        before: Option<BagNode>,
        after: Option<BagNode>,
        reason: Option<&str>,
        fired: bool,
    ) -> bool {
        if self.listeners.is_empty() {
            return true;
        }
        let listeners = self.listeners.0.as_deref();
        let mut attrs_diff = IndexMap::new();
        let (kind, callbacks) = match (&before, &after) {
            (None, Some(_)) => (EventKind::Insert, listeners.map(|s| &s.insert)),
            (Some(_), None) => (EventKind::Delete, listeners.map(|s| &s.delete)),
            (Some(old), Some(new)) => {
                for name in old.attrs.keys().chain(new.attrs.keys()) {
                    let a = old.attrs.get(name);
                    let b = new.attrs.get(name);
                    if a != b {
                        attrs_diff.insert(
                            name.clone(),
                            AttrChange {
                                old: a.cloned(),
                                new: b.cloned(),
                            },
                        );
                    }
                }
                let kind = match (old.value != new.value, !attrs_diff.is_empty()) {
                    (true, true) => EventKind::UpdateValueAttrs,
                    (true, false) => EventKind::UpdateValue,
                    (false, true) => EventKind::UpdateAttrs,
                    (false, false) => return true,
                };
                (kind, listeners.map(|s| &s.update))
            }
            (None, None) => return true,
        };
        if callbacks.is_none_or(Callbacks::is_empty) && TRANSACTIONS.with_borrow(Vec::is_empty) {
            return true;
        }
        let event = Change {
            kind,
            path: path.to_vec(),
            index,
            before,
            after,
            attrs_diff,
            reason: reason.map(str::to_owned),
            fired,
        };
        if TRANSACTIONS.with_borrow_mut(|stack| {
            if let Some(batch) = stack.last_mut() {
                batch.push(event.clone());
                true
            } else {
                false
            }
        }) {
            return false;
        }
        callbacks
            .into_iter()
            .flat_map(Callbacks::values)
            .all(|callback| callback(&event))
    }
}

#[cfg(test)]
mod storage_tests {
    use super::*;
    #[test]
    fn only_active_subscriptions_occupy_storage() {
        let mut b = Bag::new();
        b.unsubscribe("unknown", On::Any);
        b.unsubscribe_transaction("unknown");
        assert!(b.listeners.0.is_none());
        b.subscribe("all", On::Any, |_| true);
        b.subscribe_transaction("batch", |_| {});
        assert!(b.clone().listeners.0.is_none());
        b.unsubscribe("all", On::Any);
        assert!(b.listeners.0.is_some());
        b.unsubscribe_transaction("batch");
        assert!(b.listeners.0.is_none());
        b.subscribe("again", On::Insert, |_| true);
        b.unsubscribe("again", On::Insert);
        assert!(b.listeners.0.is_none());
        assert_eq!(
            std::mem::size_of::<Listeners>(),
            std::mem::size_of::<usize>()
        );
        assert_eq!(
            std::mem::size_of::<crate::resolver::Resolver>(),
            std::mem::size_of::<usize>()
        );
    }
}
