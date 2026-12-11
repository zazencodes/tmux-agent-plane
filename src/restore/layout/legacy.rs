//! The legacy tmux layout string: `checksum,WxH,X,Y` cells with pane ids and `{cells}` / `[cells]`
//! splits.

use super::tree::{Cell, Node};
use anyhow::{Context, Result, bail, ensure};

pub(super) fn checksum(body: &str) -> u16 {
    body.bytes().fold(0u16, |sum, byte| {
        ((sum >> 1) | ((sum & 1) << 15)).wrapping_add(u16::from(byte))
    })
}

pub(super) fn parse(layout: &str) -> Result<Cell> {
    let (sum, body) = layout
        .split_once(',')
        .with_context(|| format!("layout without checksum: {layout:?}"))?;
    let sum = u16::from_str_radix(sum, 16).with_context(|| format!("layout checksum {sum:?}"))?;
    ensure!(
        checksum(body) == sum,
        "layout checksum does not match: {layout:?}"
    );
    let mut parser = Parser {
        bytes: body.as_bytes(),
        at: 0,
    };
    let cell = parser
        .cell()
        .with_context(|| format!("parsing layout {layout:?}"))?;
    ensure!(
        parser.at == body.len(),
        "trailing text in layout {layout:?}"
    );
    Ok(cell)
}

pub(super) fn serialize(cell: &Cell) -> String {
    let body = cell.to_string();
    format!("{:04x},{body}", checksum(&body))
}

struct Parser<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Parser<'_> {
    fn number(&mut self) -> Result<u32> {
        let start = self.at;
        while self.bytes.get(self.at).is_some_and(u8::is_ascii_digit) {
            self.at += 1;
        }
        std::str::from_utf8(&self.bytes[start..self.at])?
            .parse()
            .with_context(|| format!("number expected at {start}"))
    }

    fn expect(&mut self, byte: u8) -> Result<()> {
        if self.bytes.get(self.at) != Some(&byte) {
            bail!("{:?} expected at {}", byte as char, self.at);
        }
        self.at += 1;
        Ok(())
    }

    fn cell(&mut self) -> Result<Cell> {
        let width = self.number()?;
        self.expect(b'x')?;
        let height = self.number()?;
        self.expect(b',')?;
        let x = self.number()?.try_into()?;
        self.expect(b',')?;
        let y = self.number()?.try_into()?;
        let node = match self.bytes.get(self.at) {
            Some(b',') => {
                self.at += 1;
                Node::Pane(self.number()?)
            }
            Some(&open @ (b'{' | b'[')) => {
                self.at += 1;
                let close = if open == b'{' { b'}' } else { b']' };
                let mut children = vec![self.cell()?];
                while self.bytes.get(self.at) == Some(&b',') {
                    self.at += 1;
                    children.push(self.cell()?);
                }
                self.expect(close)?;
                if open == b'{' {
                    Node::Row(children)
                } else {
                    Node::Column(children)
                }
            }
            _ => bail!("pane id or split expected at {}", self.at),
        };
        Ok(Cell {
            width,
            height,
            x,
            y,
            node,
            state: None,
        })
    }
}

impl std::fmt::Display for Cell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}x{},{},{}", self.width, self.height, self.x, self.y)?;
        let (open, close, children) = match &self.node {
            Node::Pane(id) => return write!(f, ",{id}"),
            Node::Row(children) => ('{', '}', children),
            Node::Column(children) => ('[', ']', children),
        };
        write!(f, "{open}")?;
        for (i, child) in children.iter().enumerate() {
            if i > 0 {
                write!(f, ",")?;
            }
            write!(f, "{child}")?;
        }
        write!(f, "{close}")
    }
}
