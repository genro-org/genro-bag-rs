#![doc = include_str!("../README.md")]
mod bag;
pub mod events;
pub mod resolver;
pub mod wire;
pub use bag::{Attrs, Bag, BagError, BagNode, QueryCell, QueryOptions, Value, WriteOptions};
pub mod xml;
