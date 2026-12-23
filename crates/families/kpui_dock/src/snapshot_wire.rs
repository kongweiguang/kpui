// @author kongweiguang

//! Deterministic escaped text encoding for scope-free dock snapshots.

use core::fmt::Write as _;

use crate::snapshot::{
    CollapsedEdgeMemory, DockSnapshot, PanelDescriptor, SnapshotNode, SnapshotNodeKind,
    validate_snapshot,
};
use crate::{DockEdge, DockError, DockNodeId, SplitAxis};
use kpui_types::Px;

/// Encodes a valid snapshot into canonical UTF-8 text without a serialization dependency.
pub fn encode_snapshot(snapshot: &DockSnapshot) -> String {
    let mut output = String::new();
    let _ = writeln!(&mut output, "DOCKTREE|1");
    let _ = writeln!(&mut output, "ROOT|{}", snapshot.root.index());
    for node in &snapshot.nodes {
        encode_node(&mut output, node);
    }
    for memory in &snapshot.collapsed {
        let edge = match memory.edge {
            DockEdge::Left => "L",
            DockEdge::Right => "R",
            DockEdge::Bottom => "B",
        };
        let _ = writeln!(
            &mut output,
            "EDGE|{}|{}|{}",
            edge,
            memory.node.index(),
            memory.last_extent_px.0
        );
    }
    for panel in &snapshot.panels {
        output.push_str("PANEL|");
        output.push_str(&panel.panel_id.value().to_string());
        output.push('|');
        escape_field(&mut output, panel.kind());
        output.push('|');
        escape_field(&mut output, panel.title());
        output.push('|');
        escape_field(&mut output, panel.state());
        output.push('\n');
    }
    output
}

/// Encodes one node using stable field tags and arena indices.
fn encode_node(output: &mut String, node: &SnapshotNode) {
    match &node.kind {
        SnapshotNodeKind::Empty => {
            let _ = writeln!(output, "NODE|{}|E", node.id.index());
        }
        SnapshotNodeKind::Tabs { panels, active } => {
            let panel_ids = panels
                .iter()
                .map(|panel| panel.value().to_string())
                .collect::<Vec<_>>()
                .join(",");
            let _ = writeln!(
                output,
                "NODE|{}|T|{}|{}",
                node.id.index(),
                active,
                panel_ids
            );
        }
        SnapshotNodeKind::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let axis = match axis {
                SplitAxis::Horizontal => "H",
                SplitAxis::Vertical => "V",
            };
            let _ = writeln!(
                output,
                "NODE|{}|S|{}|{}|{}|{}",
                node.id.index(),
                axis,
                ratio,
                first.index(),
                second.index()
            );
        }
    }
}

/// Parses a strict text snapshot and rejects malformed fields or invalid graph structure.
pub fn decode_snapshot(text: &str) -> Result<DockSnapshot, DockError> {
    let mut lines = text.split('\n').collect::<Vec<_>>();
    if lines.last() == Some(&"") {
        let _ = lines.pop();
    }
    if lines.len() < 2 || lines.iter().any(|line| line.is_empty()) {
        return Err(DockError::InvalidSnapshot);
    }
    let header = parse_fields(lines[0])?;
    if header.len() != 2 || header[0] != "DOCKTREE" || header[1] != "1" {
        return Err(DockError::InvalidSnapshot);
    }
    let root_fields = parse_fields(lines[1])?;
    if root_fields.len() != 2 || root_fields[0] != "ROOT" {
        return Err(DockError::InvalidSnapshot);
    }
    let root = DockNodeId::from_index(parse_u32(&root_fields[1])?);
    let mut nodes = Vec::new();
    let mut collapsed = Vec::new();
    let mut panels = Vec::new();
    for line in lines.iter().skip(2) {
        let fields = parse_fields(line)?;
        match fields.first().map(String::as_str) {
            Some("NODE") => nodes.push(parse_node(&fields)?),
            Some("EDGE") => collapsed.push(parse_edge(&fields)?),
            Some("PANEL") => panels.push(parse_panel(&fields)?),
            _ => return Err(DockError::InvalidSnapshot),
        }
    }
    nodes.sort_by_key(|node| node.id.index());
    collapsed.sort_by_key(|memory| edge_slot(memory.edge));
    panels.sort_by_key(|panel| panel.panel_id().value());
    let snapshot = DockSnapshot {
        root,
        nodes,
        collapsed,
        panels,
    };
    validate_snapshot(&snapshot)?;
    Ok(snapshot)
}

/// Parses one node record and validates its primitive field shapes.
fn parse_node(fields: &[String]) -> Result<SnapshotNode, DockError> {
    let id = DockNodeId::from_index(parse_u32(fields.get(1).ok_or(DockError::InvalidSnapshot)?)?);
    let kind = match fields.get(2).map(String::as_str) {
        Some("E") if fields.len() == 3 => SnapshotNodeKind::Empty,
        Some("T") if fields.len() == 5 => SnapshotNodeKind::Tabs {
            active: parse_usize(&fields[3])?,
            panels: parse_panel_ids(&fields[4])?,
        },
        Some("S") if fields.len() == 7 => {
            let axis = match fields[3].as_str() {
                "H" => SplitAxis::Horizontal,
                "V" => SplitAxis::Vertical,
                _ => return Err(DockError::InvalidSnapshot),
            };
            SnapshotNodeKind::Split {
                axis,
                ratio: fields[4]
                    .parse::<f32>()
                    .map_err(|_| DockError::InvalidSnapshot)?,
                first: DockNodeId::from_index(parse_u32(&fields[5])?),
                second: DockNodeId::from_index(parse_u32(&fields[6])?),
            }
        }
        _ => return Err(DockError::InvalidSnapshot),
    };
    Ok(SnapshotNode { id, kind })
}

/// Parses one collapsed-edge record.
fn parse_edge(fields: &[String]) -> Result<CollapsedEdgeMemory, DockError> {
    if fields.len() != 4 {
        return Err(DockError::InvalidSnapshot);
    }
    let edge = match fields[1].as_str() {
        "L" => DockEdge::Left,
        "R" => DockEdge::Right,
        "B" => DockEdge::Bottom,
        _ => return Err(DockError::InvalidSnapshot),
    };
    Ok(CollapsedEdgeMemory {
        edge,
        node: DockNodeId::from_index(parse_u32(&fields[2])?),
        last_extent_px: Px(fields[3].parse().map_err(|_| DockError::InvalidSnapshot)?),
    })
}

/// Parses one panel descriptor record with escaped text fields.
fn parse_panel(fields: &[String]) -> Result<PanelDescriptor, DockError> {
    if fields.len() != 5 {
        return Err(DockError::InvalidSnapshot);
    }
    let panel_id = crate::PanelId::new(parse_u64(&fields[1])?).ok_or(DockError::InvalidSnapshot)?;
    Ok(PanelDescriptor {
        panel_id,
        kind: fields[2].clone(),
        title: fields[3].clone(),
        state: fields[4].clone(),
    })
}

/// Parses comma-separated, nonzero persistent panel identifiers.
fn parse_panel_ids(text: &str) -> Result<Vec<crate::PanelId>, DockError> {
    if text.is_empty() {
        return Ok(Vec::new());
    }
    text.split(',')
        .map(|value| crate::PanelId::new(parse_u64(value)?).ok_or(DockError::InvalidSnapshot))
        .collect()
}

/// Parses record fields while unescaping the format's reserved characters.
fn parse_fields(line: &str) -> Result<Vec<String>, DockError> {
    let mut fields = Vec::new();
    let mut current = String::new();
    let mut chars = line.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '|' => fields.push(core::mem::take(&mut current)),
            '\\' => current.push(parse_escape(&mut chars)?),
            value if value.is_control() => return Err(DockError::InvalidSnapshot),
            value => current.push(value),
        }
    }
    fields.push(current);
    Ok(fields)
}

/// Decodes one escaped character and rejects incomplete or unknown escapes.
fn parse_escape(chars: &mut core::iter::Peekable<core::str::Chars<'_>>) -> Result<char, DockError> {
    match chars.next().ok_or(DockError::InvalidSnapshot)? {
        'n' => Ok('\n'),
        'r' => Ok('\r'),
        't' => Ok('\t'),
        '|' => Ok('|'),
        '\\' => Ok('\\'),
        'u' => parse_unicode_escape(chars),
        _ => Err(DockError::InvalidSnapshot),
    }
}

/// Decodes a scalar encoded as `\\u{hex}`.
fn parse_unicode_escape(
    chars: &mut core::iter::Peekable<core::str::Chars<'_>>,
) -> Result<char, DockError> {
    if chars.next() != Some('{') {
        return Err(DockError::InvalidSnapshot);
    }
    let mut digits = String::new();
    loop {
        match chars.next().ok_or(DockError::InvalidSnapshot)? {
            '}' if !digits.is_empty() && digits.len() <= 6 => break,
            value if value.is_ascii_hexdigit() && digits.len() < 6 => digits.push(value),
            _ => return Err(DockError::InvalidSnapshot),
        }
    }
    let value = u32::from_str_radix(&digits, 16).map_err(|_| DockError::InvalidSnapshot)?;
    char::from_u32(value).ok_or(DockError::InvalidSnapshot)
}

/// Escapes reserved separators and control characters in one text field.
fn escape_field(output: &mut String, value: &str) {
    for character in value.chars() {
        match character {
            '\\' => output.push_str("\\\\"),
            '|' => output.push_str("\\|"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            value if value.is_control() => {
                let _ = write!(output, "\\u{{{:x}}}", value as u32);
            }
            value => output.push(value),
        }
    }
}

/// Parses an unsigned 32-bit integer without accepting signed or empty fields.
fn parse_u32(value: &str) -> Result<u32, DockError> {
    value.parse().map_err(|_| DockError::InvalidSnapshot)
}

/// Parses an unsigned 64-bit integer without accepting signed or empty fields.
fn parse_u64(value: &str) -> Result<u64, DockError> {
    value.parse().map_err(|_| DockError::InvalidSnapshot)
}

/// Parses a non-negative integer index used for active tabs.
fn parse_usize(value: &str) -> Result<usize, DockError> {
    value.parse().map_err(|_| DockError::InvalidSnapshot)
}

/// Maps a named edge to its fixed transient-state slot.
const fn edge_slot(edge: DockEdge) -> usize {
    match edge {
        DockEdge::Left => 0,
        DockEdge::Right => 1,
        DockEdge::Bottom => 2,
    }
}
