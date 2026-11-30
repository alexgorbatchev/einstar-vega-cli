use crate::workflow::{DownloadEvent, Summary};
use cli_command_kit::{Mode, display_message};
use einstar_vega::{DeviceInfo, ProjectInfo, Value};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
};

/// Escapes terminal controls without changing identities used for requests.
pub fn safe(text: &str) -> String {
    display_message(text)
        .chars()
        .flat_map(|c| {
            if c.is_control() {
                c.escape_default().collect::<Vec<_>>()
            } else {
                vec![c]
            }
        })
        .collect()
}

/// Prints one returned error with the selected output mode and safe text.
pub fn report_error(
    output: &mut impl Write,
    mode: Mode,
    error: &impl std::fmt::Display,
) -> io::Result<()> {
    let prefix = if mode == Mode::Agent {
        "ERR:"
    } else {
        "[ERROR]"
    };
    writeln!(output, "{prefix} {}", safe(&error.to_string()))
}

/// Formats CBOR metadata for display without changing the decoded value.
pub fn value(value: &Value) -> String {
    match value {
        Value::Text(text) => text.clone(),
        Value::Integer(number) => number.to_string(),
        Value::Float(number) => float(*number),
        Value::Bool(value) => value.to_string(),
        Value::Null => "<nil>".into(),
        Value::Bytes(bytes) => format!(
            "[{}]",
            bytes
                .iter()
                .map(u8::to_string)
                .collect::<Vec<_>>()
                .join(" ")
        ),
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(self::value).collect::<Vec<_>>().join(" ")
        ),
        Value::Map(entries) => {
            let mut entries = entries
                .iter()
                .map(|(key, item)| (self::value(key), self::value(item)))
                .collect::<Vec<_>>();
            entries.sort();
            let entries = entries
                .into_iter()
                .map(|(key, item)| format!("{key}:{item}"))
                .collect::<Vec<_>>();
            format!("map[{}]", entries.join(" "))
        }
        Value::Tag(0 | 1, content) => self::value(content),
        Value::Tag(number, content) => format!("{{{number} {}}}", self::value(content)),
        value => format!("{value:?}"),
    }
}

/// Shortest decimal form, switching to an exponent for extreme magnitudes.
fn float(number: f64) -> String {
    let magnitude = number.abs();
    if number.is_infinite() {
        return if number > 0.0 { "+Inf" } else { "-Inf" }.into();
    }
    if magnitude == 0.0 || number.is_nan() || (1e-4..1e21).contains(&magnitude) {
        return number.to_string();
    }
    let text = format!("{number:e}");
    let (mantissa, exponent) = text.split_once('e').expect("exponent form contains e");
    let (sign, digits) = match exponent.strip_prefix('-') {
        Some(digits) => ('-', digits),
        None => ('+', exponent),
    };
    format!("{mantissa}e{sign}{digits:0>2}")
}

/// Writes space-aligned columns three spaces apart; the last is not padded.
fn aligned(output: &mut impl Write, rows: &[Vec<String>]) -> io::Result<()> {
    let columns = rows.iter().map(Vec::len).max().unwrap_or_default();
    let widths = (0..columns)
        .map(|column| {
            rows.iter()
                .filter_map(|row| row.get(column))
                .map(|cell| cell.chars().count() + 3)
                .max()
                .unwrap_or_default()
        })
        .collect::<Vec<_>>();
    for row in rows {
        let last = row.len().saturating_sub(1);
        for (cell, width) in row.iter().zip(&widths).take(last) {
            write!(output, "{cell:<width$}")?;
        }
        writeln!(output, "{}", row.last().map_or("", String::as_str))?;
    }
    Ok(())
}

pub fn table(
    output: &mut impl Write,
    mode: Mode,
    headings: &[&str],
    rows: Vec<Vec<String>>,
) -> io::Result<()> {
    let rows = rows
        .into_iter()
        .map(|row| row.into_iter().map(|cell| safe(&cell)).collect::<Vec<_>>());
    if mode == Mode::Agent {
        writeln!(output, "{}", headings.join("\t"))?;
        for row in rows {
            writeln!(output, "{}", row.join("\t"))?;
        }
    } else {
        let mut all = vec![headings.iter().map(|text| (*text).to_owned()).collect()];
        all.extend(rows);
        aligned(output, &all)?;
    }
    Ok(())
}

pub fn projects(
    output: &mut impl Write,
    mode: Mode,
    projects: std::collections::BTreeMap<String, ProjectInfo>,
) -> io::Result<()> {
    if projects.is_empty() && mode == Mode::Human {
        return writeln!(output, "No projects found on the device.");
    }
    table(
        output,
        mode,
        &["NAME", "PATH", "DATE TIME"],
        projects
            .into_iter()
            .map(|(name, info)| vec![name, info.path.to_string(), info.date_time])
            .collect(),
    )
}

pub fn device(output: &mut impl Write, mode: Mode, info: &DeviceInfo) -> io::Result<()> {
    if mode == Mode::Human {
        writeln!(output, "\n--- Device Information ---")?;
        let rows = info
            .iter()
            .map(|(key, v)| vec![format!("{}:", safe(key)), safe(&value(v))])
            .collect::<Vec<_>>();
        return aligned(output, &rows);
    }
    table(
        output,
        mode,
        &["KEY", "VALUE"],
        info.iter()
            .map(|(key, v)| vec![key.clone(), value(v)])
            .collect(),
    )
}

/// Formats binary-unit sizes; unknown sizes stay distinct from zero bytes.
pub fn size(bytes: Option<u64>) -> String {
    let Some(bytes) = bytes else {
        return "unknown".into();
    };
    let mut scaled = bytes as f64;
    let mut unit = None;
    for next in ["KB", "MB", "GB", "TB", "PB", "EB"] {
        if scaled < 1024.0 {
            break;
        }
        scaled /= 1024.0;
        unit = Some(next);
    }
    match unit {
        None => format!("{bytes} B"),
        Some(unit) => format!("{scaled:.1} {unit}"),
    }
}

/// Writes headless download events. Byte progress is reported once per tenth
/// of a file rather than once per received chunk.
pub struct DownloadReport {
    mode: Mode,
    root: PathBuf,
    tenth: Option<u128>,
}

impl DownloadReport {
    pub fn new(mode: Mode, root: &Path) -> Self {
        Self {
            mode,
            root: root.to_owned(),
            tenth: None,
        }
    }

    pub fn write(&mut self, output: &mut impl Write, event: DownloadEvent) -> io::Result<()> {
        let agent = self.mode == Mode::Agent;
        let shown = |path: &Path| safe(&cli_command_kit::display_path(path));
        match event {
            DownloadEvent::Scanning { .. } | DownloadEvent::Found { .. } if agent => Ok(()),
            DownloadEvent::Scanning { name, remote } => writeln!(
                output,
                "\nScanning project \"{}\" ({})...",
                safe(&name),
                safe(remote.as_str())
            ),
            DownloadEvent::Found { name, files } => writeln!(
                output,
                "Found {files} files in project \"{}\". Starting download...",
                safe(&name)
            ),
            DownloadEvent::ListFailed { name, error } => {
                let (name, error) = (safe(&name), safe(&error));
                if agent {
                    writeln!(output, "failed:{name}:{error}")
                } else {
                    writeln!(output, "Error listing files for {name}: {error}")
                }
            }
            DownloadEvent::Started {
                path,
                index,
                total,
                size,
            } => {
                self.tenth = None;
                if agent {
                    return Ok(());
                }
                // Paths are shown relative to their project directory.
                let path = path.strip_prefix(&self.root).unwrap_or(&path);
                let path = path.components().skip(1).collect::<PathBuf>();
                writeln!(
                    output,
                    "[{index}/{total}] {} ({:.2} MB)...",
                    shown(&path),
                    size as f64 / 1_048_576.0
                )
            }
            DownloadEvent::Progress { path, progress } => {
                let (downloaded, total) = (progress.downloaded, progress.total);
                let percent = (u128::from(downloaded) * 100)
                    .checked_div(u128::from(total))
                    .unwrap_or(100);
                if self.tenth == Some(percent / 10) {
                    return Ok(());
                }
                self.tenth = Some(percent / 10);
                if agent {
                    writeln!(output, "progress:{}:{downloaded}/{total}", shown(&path))
                } else if total > 0 {
                    writeln!(output, "  {percent}% ({downloaded}/{total} bytes)")
                } else {
                    Ok(())
                }
            }
            DownloadEvent::Published(path) if agent => {
                writeln!(output, "published:{}", shown(&path))
            }
            DownloadEvent::Published(_) => writeln!(output, "  Done."),
            DownloadEvent::Failed { path, error } if agent => {
                writeln!(output, "failed:{}:{}", shown(&path), safe(&error))
            }
            DownloadEvent::Failed { path, error } => writeln!(
                output,
                "  Error downloading {}: {}",
                shown(&path),
                safe(&error)
            ),
        }
    }

    pub fn finish(&self, output: &mut impl Write, summary: &Summary) -> io::Result<()> {
        if self.mode == Mode::Agent {
            writeln!(output, "{summary}")
        } else if summary.failures.is_empty() {
            writeln!(output, "\nAll downloads complete.")
        } else {
            writeln!(
                output,
                "\nDownloaded {} files; {} failed.",
                summary.completed,
                summary.failures.len()
            )
        }
    }
}
