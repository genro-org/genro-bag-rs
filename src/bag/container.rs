//! Python `BagNodeContainer` (bagnode.py): the nodes of one Bag in order,
//! with an index from a label to its position.
//!
//! Python keeps a list and a `_dict` from label to node. The Rust index holds
//! positions only. The labels and the values stay in the list, without a copy.
use super::BagNode;
use hashbrown::HashTable;
use std::fmt;
use std::hash::{BuildHasher, RandomState};
use std::ops::Deref;

/// A container with at most this number of nodes has no index until it grows.
/// A scan of so few labels needs no hash, no allocation and no index upkeep.
const SCAN_LIMIT: usize = 8;

/// Reads go through the slice of nodes. Writes go through the methods, because
/// each one keeps the index valid. There is no `DerefMut` for that reason.
#[derive(Clone, Default)]
pub(crate) struct BagNodeContainer {
    list: Vec<BagNode>,
    index: Option<Box<LabelIndex>>,
}

#[derive(Clone)]
struct LabelIndex {
    hasher: RandomState,
    /// One position for each node, found by the hash of the node label.
    positions: HashTable<usize>,
    /// The node that `expose` gave out last, with the hash of its label at that
    /// time. The caller can change this label, and no code runs when it does.
    /// All the other positions agree with the labels in the list.
    exposed: Option<(usize, u64)>,
}

impl LabelIndex {
    fn new(nodes: &[BagNode], capacity: usize) -> Self {
        let mut index = Self {
            hasher: RandomState::new(),
            positions: HashTable::with_capacity(capacity),
            exposed: None,
        };
        for i in 0..nodes.len() {
            index.add(nodes, i);
        }
        index
    }

    fn hash(&self, label: &str) -> u64 {
        self.hasher.hash_one(label)
    }

    /// The first position with this label. A label edit can make duplicates,
    /// so all the positions with the same hash are compared.
    ///
    /// The live label decides, not the hash. An exposed node with a new label
    /// is therefore not found by its old label, and it is compared directly to
    /// find it by its new label.
    fn position(&self, nodes: &[BagNode], label: &str) -> Option<usize> {
        let has_label = |&i: &usize| nodes[i].label == label;
        self.positions
            .iter_hash(self.hash(label))
            .copied()
            .chain(self.exposed.map(|(i, _)| i))
            .filter(has_label)
            .min()
    }

    fn add(&mut self, nodes: &[BagNode], i: usize) {
        let hasher = &self.hasher;
        let hash = |&i: &usize| hasher.hash_one(nodes[i].label.as_str());
        self.positions.insert_unique(hash(&i), i, hash);
    }

    fn forget(&mut self, hash: u64, i: usize) {
        match self.positions.find_entry(hash, |&p| p == i) {
            Ok(entry) => {
                entry.remove();
            }
            Err(_) => unreachable!("the label index has every position"),
        }
    }
}

impl BagNodeContainer {
    pub(crate) fn with_capacity(capacity: usize) -> Self {
        Self {
            list: Vec::with_capacity(capacity),
            index: None,
        }
    }

    /// The position of the first node with this literal label.
    pub(crate) fn label_position(&self, label: &str) -> Option<usize> {
        match &self.index {
            Some(index) => index.position(&self.list, label),
            None => self.list.iter().position(|n| n.label == label),
        }
    }

    /// Put the exposed node under its present label. Every method that changes
    /// the index calls this first.
    fn settle(&mut self) {
        let Some(index) = self.index.as_deref_mut() else {
            return;
        };
        let Some((i, old)) = index.exposed.take() else {
            return;
        };
        if index.hash(&self.list[i].label) != old {
            index.forget(old, i);
            index.add(&self.list, i);
        }
    }

    /// Give a node to a caller that can change its label.
    pub(crate) fn expose(&mut self, i: usize) -> &mut BagNode {
        self.settle();
        if let Some(index) = self.index.as_deref_mut() {
            index.exposed = Some((i, index.hash(&self.list[i].label)));
        }
        &mut self.list[i]
    }

    /// Give a node to code of this crate that does not change its label.
    pub(crate) fn content_mut(&mut self, i: usize) -> &mut BagNode {
        &mut self.list[i]
    }

    /// Give all nodes to code of this crate that does not change their labels.
    pub(crate) fn iter_mut(&mut self) -> std::slice::IterMut<'_, BagNode> {
        self.list.iter_mut()
    }

    pub(crate) fn push(&mut self, node: BagNode) {
        self.insert(self.list.len(), node);
    }

    /// Insert a node. An insertion before the end also moves the next positions.
    pub(crate) fn insert(&mut self, i: usize, node: BagNode) {
        self.settle();
        let at_end = i == self.list.len();
        self.list.insert(i, node);
        if let Some(index) = self.index.as_deref_mut() {
            if !at_end {
                for p in index.positions.iter_mut().filter(|p| **p >= i) {
                    *p += 1;
                }
            }
            index.add(&self.list, i);
        } else {
            self.build_index();
        }
    }

    /// Remove a node. A removal before the end also moves the next positions.
    pub(crate) fn remove(&mut self, i: usize) -> BagNode {
        self.settle();
        let node = self.list.remove(i);
        if let Some(index) = self.index.as_deref_mut() {
            index.forget(index.hash(&node.label), i);
            if i < self.list.len() {
                for p in index.positions.iter_mut().filter(|p| **p > i) {
                    *p -= 1;
                }
            }
        }
        node
    }

    pub(crate) fn into_list(self) -> Vec<BagNode> {
        self.list
    }

    fn build_index(&mut self) {
        if self.list.len() > SCAN_LIMIT {
            let index = LabelIndex::new(&self.list, self.list.capacity());
            self.index = Some(Box::new(index));
        }
    }
}

impl Deref for BagNodeContainer {
    type Target = [BagNode];
    fn deref(&self) -> &[BagNode] {
        &self.list
    }
}

/// Take the nodes as they are. Duplicate labels stay, as in the source list.
impl From<Vec<BagNode>> for BagNodeContainer {
    fn from(list: Vec<BagNode>) -> Self {
        let mut container = Self { list, index: None };
        container.build_index();
        container
    }
}

/// Python `BagNodeContainer.__eq__`: the same nodes in the same order.
impl PartialEq for BagNodeContainer {
    fn eq(&self, other: &Self) -> bool {
        self.list == other.list
    }
}

impl fmt::Debug for BagNodeContainer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.list, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nodes(count: usize) -> Vec<BagNode> {
        (0..count)
            .map(|i| BagNode::new(format!("n{i}"), i))
            .collect()
    }

    /// Compare each label with a scan. With no exposed node, also check that
    /// the index has each position exactly once, under the hash of its label.
    fn check(container: &BagNodeContainer) {
        for label in container
            .iter()
            .map(|n| n.label.as_str())
            .chain(["missing"])
        {
            let scan = container.iter().position(|n| n.label == label);
            assert_eq!(container.label_position(label), scan, "{label}");
        }
        let Some(index) = &container.index else {
            assert!(container.len() <= SCAN_LIMIT);
            return;
        };
        let mut positions: Vec<_> = index.positions.iter().copied().collect();
        positions.sort_unstable();
        assert_eq!(positions, (0..container.len()).collect::<Vec<_>>());
        if index.exposed.is_none() {
            for (i, node) in container.iter().enumerate() {
                let hash = index.hash(&node.label);
                assert!(index.positions.find(hash, |&p| p == i).is_some());
            }
        }
    }

    #[test]
    fn index_starts_above_the_scan_limit() {
        let mut container = BagNodeContainer::default();
        for (i, node) in nodes(SCAN_LIMIT + 1).into_iter().enumerate() {
            assert!(container.index.is_none());
            container.push(node);
            assert_eq!(container.len(), i + 1);
            check(&container);
        }
        assert!(container.index.is_some());
        assert!(BagNodeContainer::from(nodes(SCAN_LIMIT)).index.is_none());
        check(&BagNodeContainer::from(nodes(SCAN_LIMIT + 1)));
    }

    #[test]
    fn insertion_and_removal_move_the_positions() {
        let mut container = BagNodeContainer::from(nodes(40));
        for (i, label) in [(0, "first"), (20, "middle"), (42, "last")] {
            container.insert(i, BagNode::new(label, i));
            check(&container);
            assert_eq!(container.label_position(label), Some(i));
        }
        for i in [42, 20, 0] {
            container.remove(i);
            check(&container);
        }
        while !container.is_empty() {
            container.remove(container.len() / 2);
            check(&container);
        }
        for node in nodes(40) {
            container.push(node);
        }
        check(&container);
    }

    #[test]
    fn exposed_label_is_live_before_and_after_the_index_settles() {
        let mut container = BagNodeContainer::from(nodes(20));
        container.expose(5).label = "renamed".into();
        check(&container);
        assert_eq!(container.label_position("n5"), None);
        assert_eq!(container.label_position("renamed"), Some(5));
        check(&container.clone());

        // A duplicate: the first node in the order answers.
        container.expose(3).label = "n9".into();
        check(&container);
        assert_eq!(container.label_position("n9"), Some(3));
        assert_eq!(container.remove(3).label, "n9");
        check(&container);
        assert_eq!(container.label_position("n9"), Some(8));

        // The same node again, back to its first label.
        container.expose(4).label = "n5".into();
        container.expose(4).value = 1.into();
        container.insert(0, BagNode::new("zero", 0));
        check(&container);
        assert!(container.index.as_ref().unwrap().exposed.is_none());
        assert_eq!(container.label_position("n5"), Some(5));
    }

    #[test]
    fn many_duplicates_give_the_first_position() {
        let mut container = BagNodeContainer::from(nodes(30));
        for i in (0..30).rev() {
            container.expose(i).label = "same".into();
            check(&container);
            assert_eq!(container.label_position("same"), Some(i));
        }
        for _ in 0..30 {
            assert_eq!(container.label_position("same"), Some(0));
            container.remove(0);
            check(&container);
        }
    }
}
