use super::Model;
use crate::output;
use einstar_vega::{DeviceInfo, NodeKind, Value};
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout},
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph, Row, Table, Wrap},
};

pub fn render(model: &mut Model, frame: &mut Frame<'_>) {
    let areas = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(3),
            Constraint::Percentage(25),
            Constraint::Length(1),
        ])
        .split(frame.area());
    let top = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(areas[0]);
    let rows = model.visible_rows();
    let show_sizes = top[0].width >= 35;
    let items = rows
        .iter()
        .map(|row| {
            let mark = if model.selected.contains(&row.node.id) {
                "[x]"
            } else {
                "[ ]"
            };
            let branch = if row.node.kind == NodeKind::File {
                " "
            } else if model.expanded.contains(&row.node.id) {
                "-"
            } else {
                "+"
            };
            let mut cells = vec![format!(
                "{}{} {} {}",
                "  ".repeat(row.depth),
                mark,
                branch,
                output::safe(&row.node.name)
            )];
            if show_sizes {
                cells.push(output::size(row.node.size));
            }
            Row::new(cells).style(
                Style::default().fg(if model.selected.contains(&row.node.id) {
                    Color::Yellow
                } else if row.node.kind == NodeKind::Directory {
                    Color::Cyan
                } else {
                    Color::White
                }),
            )
        })
        .collect::<Vec<_>>();
    let count = items.len();
    let widths = if show_sizes {
        vec![Constraint::Min(1), Constraint::Length(10)]
    } else {
        vec![Constraint::Min(1)]
    };
    let table = Table::new(items, widths)
        .block(Block::default().borders(Borders::ALL).title(" Files "))
        .row_highlight_style(Style::default().bg(Color::DarkGray));
    model
        .table
        .select((count > 0).then_some(model.focus.min(count.saturating_sub(1))));
    frame.render_stateful_widget(table, top[0], &mut model.table);
    let info = device_lines(&model.info);
    frame.render_widget(
        Paragraph::new(info).wrap(Wrap { trim: false }).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Device Info "),
        ),
        top[1],
    );
    let available = areas[1].height.saturating_sub(2) as usize;
    let mut logs = model
        .logs
        .iter()
        .rev()
        .take(available)
        .cloned()
        .collect::<Vec<_>>();
    logs.reverse();
    if let Some(progress) = &model.progress {
        if logs.len() == available && !logs.is_empty() {
            logs.remove(0);
        }
        logs.push(progress.clone());
    }
    frame.render_widget(
        Paragraph::new(logs.into_iter().map(Line::from).collect::<Vec<_>>())
            .block(Block::default().borders(Borders::ALL).title(" Logs ")),
        areas[1],
    );
    frame.render_widget(
        Paragraph::new("Space Select | Enter Expand | d Download | r Rename | x Delete | q Quit"),
        areas[2],
    );
}

fn heading(text: &'static str) -> Line<'static> {
    Line::styled(text, Style::default().fg(Color::Yellow))
}

/// Pads keys to a shared width so that their values line up.
fn fields(lines: &mut Vec<Line<'static>>, indent: &'static str, entries: Vec<(String, String)>) {
    let width = entries
        .iter()
        .map(|(key, _)| key.chars().count() + 1)
        .max()
        .unwrap_or_default();
    for (key, value) in entries {
        let key = format!("{key}:");
        lines.push(Line::from(vec![
            Span::raw(indent),
            Span::styled(format!("{key:<width$}"), Style::default().fg(Color::Blue)),
            Span::raw(format!(" {value}")),
        ]));
    }
}

fn device_lines(info: &DeviceInfo) -> Vec<Line<'static>> {
    if info.is_empty() {
        return Vec::new();
    }
    let shown = |value: &Value| output::safe(&output::value(value));
    let mut lines = vec![heading("Einstar Vega"), Line::default()];
    let regular = info
        .iter()
        .filter(|(key, _)| !matches!(key.as_str(), "deviceParams" | "boardInfo"))
        .map(|(key, value)| {
            let value = match (key.as_str(), value) {
                ("batteryValue", Value::Float(level)) => format!("{:.0}%", level * 100.0),
                _ => shown(value),
            };
            (output::safe(key), value)
        })
        .collect();
    fields(&mut lines, "", regular);
    if let Some(params) = info.get("deviceParams") {
        lines.extend([Line::default(), heading("Device Params")]);
        if let Value::Text(params) = params {
            let mut entries = Vec::new();
            for part in params.split('_') {
                let (key, value) = part.split_once(':').unwrap_or((part, ""));
                entries.push((output::safe(key), output::safe(value)));
            }
            fields(&mut lines, "  ", entries);
        } else {
            lines.push(Line::raw(format!("  {}", shown(params))));
        }
    }
    if let Some(board) = info.get("boardInfo") {
        lines.extend([Line::default(), heading("Board Info")]);
        if let Value::Map(entries) = board {
            let mut entries = entries
                .iter()
                .map(|(key, value)| (shown(key), shown(value)))
                .collect::<Vec<_>>();
            entries.sort();
            fields(&mut lines, "  ", entries);
        } else {
            lines.push(Line::raw(format!("  {}", shown(board))));
        }
    }
    lines
}
