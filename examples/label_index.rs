//! Measure lookup, writes, construction and memory of Bags with many labels.
//!
//! `cargo run --release --example label_index` writes tab-separated rows.
//! The program uses only the API of genro-bag 0.2.1, so the same file also
//! measures a revision without the label index.
use genro_bag::genro_tytx::{Registry, Transport};
use genro_bag::{Bag, BagNode, WriteOptions};
use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const WIDTHS: [usize; 8] = [4, 8, 9, 16, 32, 128, 1024, 16384];
const DEPTHS: [usize; 3] = [1, 4, 16];
/// A deep tree has at most this number of nodes.
const MAX_NODES: usize = 20_000;
const SAMPLES: usize = 7;

/// The system allocator, with a count of the bytes in use.
struct Counting;
static IN_USE: AtomicUsize = AtomicUsize::new(0);
// SAFETY: each call goes to the system allocator without a change.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        IN_USE.fetch_add(layout.size(), Ordering::Relaxed);
        System.alloc(layout)
    }
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        IN_USE.fetch_sub(layout.size(), Ordering::Relaxed);
        System.dealloc(pointer, layout)
    }
}
#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// The median time of one call, in nanoseconds.
fn measure(mut run: impl FnMut()) -> f64 {
    let mut sample = |calls: u32| {
        let start = Instant::now();
        for _ in 0..calls {
            run();
        }
        start.elapsed()
    };
    let mut calls = 1;
    while sample(calls) < Duration::from_millis(10) {
        calls *= 2;
    }
    let mut times: Vec<_> = (0..SAMPLES).map(|_| sample(calls)).collect();
    times.sort_unstable();
    times[SAMPLES / 2].as_nanos() as f64 / f64::from(calls)
}

fn row(operation: &str, width: usize, depth: usize, unit: &str, value: f64) {
    println!("{operation}\t{width}\t{depth}\t{unit}\t{value:.1}");
}

fn label(i: usize) -> String {
    format!("column_{i:05}")
}

fn nodes(width: usize) -> Vec<BagNode> {
    (0..width).map(|i| BagNode::new(label(i), i)).collect()
}

/// Each level has `width` nodes. The node in the middle holds the next level.
fn tree(width: usize, depth: usize) -> Bag {
    let mut bag = Bag::from_nodes(nodes(width));
    for _ in 1..depth {
        let mut parent = nodes(width);
        parent[width / 2].value = bag.into();
        bag = Bag::from_nodes(parent);
    }
    bag
}

fn main() {
    println!("operation\twidth\tdepth\tunit\tvalue");
    let node_size = std::mem::size_of::<BagNode>();
    row("node_size", 1, 1, "bytes", node_size as f64);
    for width in WIDTHS {
        for depth in DEPTHS {
            if depth > 1 && width * depth > MAX_NODES {
                continue;
            }
            lookups(width, depth);
        }
        writes(width);
        construction(width);
    }
}

fn lookups(width: usize, depth: usize) {
    let bag = tree(width, depth);
    let path = |last: String| {
        let mut path = vec![label(width / 2); depth - 1];
        path.push(last);
        path
    };
    // 97 is prime to each width: the hits have different positions in the Bag.
    let hits: Vec<_> = (0..width.min(1024))
        .map(|i| path(label(i * 97 % width)))
        .collect();
    let misses: Vec<_> = (0..64).map(|i| path(label(width + i))).collect();
    for (name, paths, found) in [("hit", &hits, true), ("miss", &misses, false)] {
        let mut next = paths.iter().cycle();
        let time = measure(|| {
            let node = bag.get_node_segments(next.next().unwrap());
            assert_eq!(black_box(node).is_some(), found);
        });
        row(name, width, depth, "ns", time);
    }
    let texts: Vec<_> = hits.iter().map(|path| path.join(".")).collect();
    let mut next = texts.iter().cycle();
    let time = measure(|| {
        black_box(bag.get_node(next.next().unwrap()));
    });
    row("hit_text_path", width, depth, "ns", time);
}

fn writes(width: usize) {
    let mut bag = tree(width, 1);
    let middle = label(width / 2);
    let time = measure(|| bag.set_item(&middle, 1).unwrap());
    row("set_existing", width, 1, "ns", time);

    let time = measure(|| {
        bag.set_item("new", 1).unwrap();
        black_box(bag.pop_node("new"));
    });
    row("append_and_remove_last", width, 1, "ns", time);

    let time = measure(|| {
        let first = WriteOptions {
            position: "<",
            ..Default::default()
        };
        bag.set_item_with("new", 1, first).unwrap();
        black_box(bag.pop_node("new"));
    });
    row("insert_and_remove_first", width, 1, "ns", time);

    let time = measure(|| {
        bag.get_node_mut(&middle).unwrap().label = "edited".into();
        bag.get_node_mut("edited").unwrap().label = middle.clone();
    });
    row("edit_label_twice", width, 1, "ns", time);
}

fn construction(width: usize) {
    let source = nodes(width);
    let time = measure(|| {
        black_box(source.clone());
    });
    row("clone_nodes", width, 1, "ns", time);
    // This time includes one clone of the nodes.
    let time = measure(|| {
        black_box(Bag::from_nodes(source.clone()));
    });
    row("clone_nodes_and_from_nodes", width, 1, "ns", time);

    let labels: Vec<_> = (0..width).map(label).collect();
    let append = || {
        let mut bag = Bag::new();
        for (i, label) in labels.iter().enumerate() {
            bag.set_item(label, i).unwrap();
        }
        bag
    };
    let time = measure(|| {
        black_box(append());
    });
    row("build_with_set_item", width, 1, "ns", time);

    let bag = Bag::from_nodes(source);
    let time = measure(|| {
        black_box(bag.clone());
    });
    row("clone_bag", width, 1, "ns", time);

    let mut registry = Registry::default();
    genro_bag::register_bag(&mut registry).unwrap();
    let text = bag.to_tytx(&registry, Transport::Json).unwrap();
    let time = measure(|| {
        black_box(Bag::from_tytx(&registry, &text, Transport::Json, true).unwrap());
    });
    row("from_tytx", width, 1, "ns", time);

    let before = IN_USE.load(Ordering::Relaxed);
    let built = Bag::from_nodes(nodes(width));
    let bytes = IN_USE.load(Ordering::Relaxed) - before;
    row("memory_from_nodes", width, 1, "bytes", bytes as f64);
    drop(built);
    let before = IN_USE.load(Ordering::Relaxed);
    let built = append();
    let bytes = IN_USE.load(Ordering::Relaxed) - before;
    row("memory_with_set_item", width, 1, "bytes", bytes as f64);
    drop(built);
}
