//! The format-neutral layout model: cells, geometry invariants, and pane removal.

use anyhow::{Context, Result, ensure};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Cell {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) node: Node,
    pub(super) state: Option<PaneState>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct PaneState {
    pub(super) index: u32,
    pub(super) active: Option<bool>,
    pub(super) last: Option<u32>,
    pub(super) z: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Node {
    /// The pane id's number: `%12` is 12.
    Pane(u32),
    /// Side by side: `{...}`.
    Row(Vec<Cell>),
    /// One above the other: `[...]`.
    Column(Vec<Cell>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Axis {
    Horizontal,
    Vertical,
}

pub(super) fn pane_id(pane: &str) -> Result<u32> {
    pane.strip_prefix('%')
        .and_then(|n| n.parse().ok())
        .with_context(|| format!("invalid pane id {pane:?}"))
}

impl Cell {
    pub(super) fn tiled(&self) -> bool {
        match &self.node {
            Node::Pane(_) => self.state.as_ref().is_none_or(|s| s.z.is_none()),
            Node::Row(children) | Node::Column(children) => children.iter().any(Self::tiled),
        }
    }
}

/// Check the geometry every format must satisfy, and that pane ids are unique.
pub(super) fn validate(cell: &Cell) -> Result<()> {
    Validation::default().cell(cell)
}

#[derive(Default)]
struct Validation {
    ids: HashSet<u32>,
}

impl Validation {
    fn cell(&mut self, cell: &Cell) -> Result<()> {
        ensure!(
            (1..=10_000).contains(&cell.width) && (1..=10_000).contains(&cell.height),
            "invalid layout size"
        );
        ensure!(
            (-10_000..=10_000).contains(&cell.x) && (-10_000..=10_000).contains(&cell.y),
            "invalid layout offset"
        );
        if cell.tiled() {
            ensure!(cell.x >= 0 && cell.y >= 0, "negative tiled layout offset");
        }
        match &cell.node {
            Node::Pane(id) => {
                ensure!(self.ids.insert(*id), "duplicate layout pane id %{id}");
            }
            Node::Row(children) | Node::Column(children) => {
                ensure!(
                    children.len() >= 2,
                    "layout split needs at least two children"
                );
                let horizontal = matches!(cell.node, Node::Row(_));
                let mut offset = if horizontal { cell.x } else { cell.y };
                for child in children {
                    self.cell(child)?;
                    if !child.tiled() {
                        continue;
                    }
                    ensure!(
                        child.x == if horizontal { offset } else { cell.x }
                            && child.y == if horizontal { cell.y } else { offset }
                            && if horizontal {
                                child.height == cell.height
                            } else {
                                child.width == cell.width
                            },
                        "layout child geometry mismatch"
                    );
                    offset += (if horizontal {
                        child.width
                    } else {
                        child.height
                    }) as i32
                        + 1;
                }
                if cell.tiled() {
                    ensure!(
                        offset - 1
                            == if horizontal {
                                cell.x + cell.width as i32
                            } else {
                                cell.y + cell.height as i32
                            },
                        "layout split size mismatch"
                    );
                }
            }
        }
        Ok(())
    }
}

/// Remove a pane below this cell. A split left with one child becomes that child.
pub(super) fn remove(cell: &mut Cell, id: u32) -> bool {
    let (axis, children) = match &mut cell.node {
        Node::Pane(_) => return false,
        Node::Row(children) => (Axis::Horizontal, children),
        Node::Column(children) => (Axis::Vertical, children),
    };
    let Some(i) = children
        .iter()
        .position(|child| child.node == Node::Pane(id))
    else {
        for i in 0..children.len() {
            let tiled = children[i].tiled();
            let space = match axis {
                Axis::Horizontal => children[i].width,
                Axis::Vertical => children[i].height,
            } + 1;
            if remove(&mut children[i], id) {
                // A nested split can lose its last tile while keeping floating panes.
                if tiled && !children[i].tiled() {
                    give_space(children, i + 1, axis, space);
                }
                return true;
            }
        }
        return false;
    };
    let gone = children.remove(i);
    if gone.tiled() {
        // Floating panes neither take space nor receive the sidebar's space.
        let space = match axis {
            Axis::Horizontal => gone.width,
            Axis::Vertical => gone.height,
        } + 1;
        give_space(children, i, axis, space);
    }
    if children.len() == 1 {
        *cell = children.pop().expect("one child");
    }
    true
}

fn give_space(children: &mut [Cell], after: usize, axis: Axis, space: u32) {
    if let Some(next) = children[after..].iter_mut().find(|child| child.tiled()) {
        grow(next, axis, space, true);
    } else if let Some(previous) = children[..after]
        .iter_mut()
        .rev()
        .find(|child| child.tiled())
    {
        grow(previous, axis, space, false);
    }
}

/// Widen or heighten a cell by its leading (left or top) or trailing edge.
fn grow(cell: &mut Cell, axis: Axis, by: u32, leading: bool) {
    if !cell.tiled() {
        return;
    }
    match axis {
        Axis::Horizontal => {
            cell.width += by;
            if leading {
                cell.x -= by as i32;
            }
        }
        Axis::Vertical => {
            cell.height += by;
            if leading {
                cell.y -= by as i32;
            }
        }
    }
    match (&mut cell.node, axis) {
        (Node::Pane(_), _) => {}
        // Along the split only the child on that edge grows; across it, all of them do.
        (Node::Row(children), Axis::Horizontal) | (Node::Column(children), Axis::Vertical) => {
            let edge = if leading {
                children.iter_mut().find(|child| child.tiled())
            } else {
                children.iter_mut().rev().find(|child| child.tiled())
            };
            grow(edge.expect("a split has children"), axis, by, leading);
        }
        (Node::Row(children) | Node::Column(children), _) => {
            for child in children {
                grow(child, axis, by, leading);
            }
        }
    }
}
