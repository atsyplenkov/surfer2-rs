//! Shamos–Hoey intersection decision sweep. Before the first proper
//! crossing, only insertion and removal can change the active order.

use super::{InputEdge, InputError, Point2};
use crate::geometry::{orientation_sign, segments_properly_intersect};
use std::cmp::Ordering;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;

#[derive(Clone, Copy)]
struct Segment {
    start: Point2,
    end: Point2,
    index: usize,
}

impl Segment {
    fn check(self, other: Self) -> Result<(), InputError> {
        if segments_properly_intersect(self.start, self.end, other.start, other.end) {
            return Err(InputError::CrossingConstraints {
                e0: self.index.min(other.index),
                e1: self.index.max(other.index),
            });
        }
        Ok(())
    }
}

// Lexicographic order is an infinitesimal shear in x. Vertical segments
// run bottom to top, and all orientation signs are unchanged.
fn compare(a: Point2, b: Point2) -> Ordering {
    (a.x, a.y).partial_cmp(&(b.x, b.y)).expect("finite input")
}

#[derive(Clone, Copy)]
struct Event {
    point: Point2,
    other: Point2,
    index: usize,
    starts: bool,
}

impl Event {
    fn above(self, edge: Segment) -> bool {
        // At a contact, order by the side occupied just before removal
        // or just after insertion. Collinear overlaps keep input order.
        let side = |p| orientation_sign(edge.start, edge.end, p).cmp(&0);
        side(self.point)
            .then_with(|| side(self.other))
            .then(self.index.cmp(&edge.index))
            .is_gt()
    }
}

pub(super) fn check_crossings(vertices: &[Point2], edges: &[InputEdge]) -> Result<(), InputError> {
    let mut events = Vec::with_capacity(edges.len() * 2);
    for (index, edge) in edges.iter().enumerate() {
        let [a, b] = edge.vertices.map(|i| vertices[i]);
        let starts = compare(a, b).is_lt();
        events.push(Event {
            point: a,
            other: b,
            index,
            starts,
        });
        events.push(Event {
            point: b,
            other: a,
            index,
            starts: !starts,
        });
    }
    // Remove every ending segment before inserting any starting there.
    // Otherwise a shared endpoint can hide two crossing through-segments.
    events.sort_unstable_by(|a, b| {
        compare(a.point, b.point)
            .then(a.starts.cmp(&b.starts))
            .then(a.index.cmp(&b.index))
    });

    let priorities = RandomState::new();
    let mut active = None;
    for event in events {
        let (below, above) = split(active, event);
        let lower = extreme(below.as_deref(), 1);
        let upper = extreme(above.as_deref(), 0);
        if event.starts {
            let edge = Segment {
                start: event.point,
                end: event.other,
                index: event.index,
            };
            for other in lower.into_iter().chain(upper) {
                edge.check(other)?;
            }
            let node = Box::new(Node {
                edge,
                priority: priorities.hash_one(event.index),
                children: [None, None],
            });
            active = merge(merge(below, Some(node)), above);
        } else {
            if let (Some(a), Some(b)) = (lower, upper) {
                a.check(b)?;
            }
            active = merge(below, above);
        }
    }
    Ok(())
}

// A treap stores the active sequence without requiring a global Ord on
// segments. Random priorities balance the tree independently of geometry.
type Tree = Option<Box<Node>>;

struct Node {
    edge: Segment,
    priority: u64,
    children: [Tree; 2],
}

fn extreme(tree: Option<&Node>, side: usize) -> Option<Segment> {
    let mut node = tree?;
    while let Some(next) = &node.children[side] {
        node = next;
    }
    Some(node.edge)
}

fn split(tree: Tree, event: Event) -> (Tree, Tree) {
    let Some(mut node) = tree else {
        debug_assert!(event.starts, "missing active edge {}", event.index);
        return (None, None);
    };
    if node.edge.index == event.index {
        let [left, right] = node.children;
        return (left, right);
    }
    if event.above(node.edge) {
        let (left, right) = split(node.children[1].take(), event);
        node.children[1] = left;
        (Some(node), right)
    } else {
        let (left, right) = split(node.children[0].take(), event);
        node.children[0] = right;
        (left, Some(node))
    }
}

fn merge(left: Tree, right: Tree) -> Tree {
    match (left, right) {
        (Some(mut a), Some(b)) if a.priority > b.priority => {
            a.children[1] = merge(a.children[1].take(), Some(b));
            Some(a)
        }
        (Some(a), Some(mut b)) => {
            b.children[0] = merge(Some(a), b.children[0].take());
            Some(b)
        }
        (tree, None) | (None, tree) => tree,
    }
}
