//! The native JSON layout of tmux 3.8+: `{"V":2,"L":{...}}`.

use super::tree::{Cell, Node, PaneState, pane_id};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub(super) fn parse(layout: &str) -> Result<Cell> {
    let json: JsonLayout = serde_json::from_str(layout).context("parsing JSON layout")?;
    ensure!(
        json.version == 2,
        "unsupported layout version {}",
        json.version
    );
    json.root.into_cell()
}

pub(super) fn serialize(cell: &Cell) -> Result<String> {
    Ok(serde_json::to_string(&JsonLayout {
        version: 2,
        root: JsonCell::from_cell(cell),
    })?)
}

/// Check the pane context only JSON layouts carry: indexes, active and last panes, z-order.
pub(super) fn validate(cell: &Cell) -> Result<()> {
    Metadata::default().cell(cell)
}

#[derive(Default)]
struct Metadata {
    indexes: HashSet<u32>,
    last: HashSet<u32>,
    z: HashSet<u32>,
    active: bool,
}

impl Metadata {
    fn cell(&mut self, cell: &Cell) -> Result<()> {
        match &cell.node {
            Node::Pane(_) => {
                if let Some(state) = &cell.state {
                    ensure!(
                        state.index <= i32::MAX as u32 && self.indexes.insert(state.index),
                        "invalid or duplicate layout pane index"
                    );
                    if state.active == Some(true) {
                        ensure!(!self.active, "more than one active layout pane");
                        self.active = true;
                    }
                    if let Some(last) = state.last {
                        ensure!(
                            last <= i32::MAX as u32 && self.last.insert(last),
                            "invalid or duplicate layout last pane index"
                        );
                        ensure!(
                            state.active.is_none(),
                            "layout pane has both active and last context"
                        );
                    }
                    if let Some(z) = state.z {
                        ensure!(
                            z < i32::MAX as u32 && self.z.insert(z),
                            "invalid or duplicate layout z-index"
                        );
                    }
                }
            }
            Node::Row(children) | Node::Column(children) => {
                for child in children {
                    self.cell(child)?;
                }
            }
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct JsonLayout {
    #[serde(rename = "V")]
    version: u32,
    #[serde(rename = "L")]
    root: JsonCell,
}

/// The wire schema from tmux 3.8's layout-custom.c. Do not discard pane context: tmux
/// ignores I when applying layouts, but sorts cells by i to assign the new panes.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct JsonCell {
    t: String,
    w: u32,
    h: u32,
    x: i32,
    y: i32,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    c: Option<Vec<JsonCell>>,
    #[serde(
        rename = "I",
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    id: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    i: Option<u32>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    a: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    l: Option<u32>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    z: Option<u32>,
}

/// Optional native fields may be absent, but null is not a valid value for them.
fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> std::result::Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

impl JsonCell {
    fn into_cell(self) -> Result<Cell> {
        let (node, state) = match self.t.as_str() {
            "p" => {
                ensure!(self.c.is_none(), "layout pane cannot have children");
                let id = pane_id(self.id.as_deref().context("layout pane without I")?)?;
                (
                    Node::Pane(id),
                    Some(PaneState {
                        index: self.i.context("layout pane without i")?,
                        active: self.a,
                        last: self.l,
                        z: self.z,
                    }),
                )
            }
            "h" | "v" => {
                ensure!(
                    self.id.is_none()
                        && self.i.is_none()
                        && self.a.is_none()
                        && self.l.is_none()
                        && self.z.is_none(),
                    "pane context on layout split"
                );
                let children = self.c.context("layout split without children")?;
                ensure!(
                    children.len() >= 2,
                    "layout split needs at least two children"
                );
                let children = children
                    .into_iter()
                    .map(Self::into_cell)
                    .collect::<Result<_>>()?;
                (
                    if self.t == "h" {
                        Node::Row(children)
                    } else {
                        Node::Column(children)
                    },
                    None,
                )
            }
            _ => bail!("unknown layout cell type {:?}", self.t),
        };
        Ok(Cell {
            width: self.w,
            height: self.h,
            x: self.x,
            y: self.y,
            node,
            state,
        })
    }

    fn from_cell(cell: &Cell) -> Self {
        let (t, id, c) = match &cell.node {
            Node::Pane(id) => ("p", Some(format!("%{id}")), None),
            Node::Row(children) => (
                "h",
                None,
                Some(children.iter().map(Self::from_cell).collect()),
            ),
            Node::Column(children) => (
                "v",
                None,
                Some(children.iter().map(Self::from_cell).collect()),
            ),
        };
        Self {
            t: t.into(),
            w: cell.width,
            h: cell.height,
            x: cell.x,
            y: cell.y,
            c,
            id,
            i: cell.state.as_ref().map(|s| s.index),
            a: cell.state.as_ref().and_then(|s| s.active),
            l: cell.state.as_ref().and_then(|s| s.last),
            z: cell.state.as_ref().and_then(|s| s.z),
        }
    }
}
