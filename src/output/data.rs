//! Machine-readable output, byte-compatible with Python's `json`, `yaml.safe_dump` & `csv`.

use std::fmt::Write;
use std::sync::OnceLock;

use regex::Regex;

use crate::num::{Num, py_repr};
use crate::stats::{Cell, Totals};

/// `{"total": ..., "data": ..., "columns": ...}`
pub struct Data<'a> {
    pub total: &'a Totals,
    pub data: &'a [Vec<Cell>],
    pub columns: &'a [String],
}

// ---------------------------------------------------------------- JSON

fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => write!(out, "\\u{:04x}", c as u32).unwrap(),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn json_cell(cell: &Cell) -> String {
    match cell {
        Cell::Str(s) => json_str(s),
        Cell::Num(Num::Int(i)) => i.to_string(),
        Cell::Num(Num::Float(f)) if f.is_nan() => "NaN".into(),
        Cell::Num(Num::Float(f)) if f.is_infinite() => if *f > 0.0 { "Infinity" } else { "-Infinity" }.into(),
        Cell::Num(Num::Float(f)) => py_repr(*f),
    }
}

fn json_list<'a>(items: impl Iterator<Item = &'a Cell>) -> String {
    format!("[{}]", items.map(json_cell).collect::<Vec<_>>().join(", "))
}

/// `json.dumps(data, ensure_ascii=False)`
pub fn json(d: &Data) -> String {
    let total: Vec<String> = d.total.iter().map(|(k, v)| format!("{}: {}", json_str(k), json_cell(v))).collect();
    let data: Vec<String> = d.data.iter().map(|row| json_list(row.iter())).collect();
    let columns: Vec<String> = d.columns.iter().map(|c| json_str(c)).collect();
    format!(
        "{{\"total\": {{{}}}, \"data\": [{}], \"columns\": [{}]}}",
        total.join(", "),
        data.join(", "),
        columns.join(", ")
    )
}

// ---------------------------------------------------------------- YAML

/// Strings which PyYAML's resolver would read back as something other than `str`
fn yaml_implicit() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(concat!(
            // bool
            r"^(?:yes|Yes|YES|no|No|NO|true|True|TRUE|false|False|FALSE|on|On|ON|off|Off|OFF",
            // float
            r"|[-+]?(?:[0-9][0-9_]*)\.[0-9_]*(?:[eE][-+][0-9]+)?|\.[0-9][0-9_]*(?:[eE][-+][0-9]+)?",
            r"|[-+]?[0-9][0-9_]*(?::[0-5]?[0-9])+\.[0-9_]*|[-+]?\.(?:inf|Inf|INF)|\.(?:nan|NaN|NAN)",
            // int
            r"|[-+]?0b[0-1_]+|[-+]?0[0-7_]+|[-+]?(?:0|[1-9][0-9_]*)|[-+]?0x[0-9a-fA-F_]+",
            r"|[-+]?[1-9][0-9_]*(?::[0-5]?[0-9])+",
            // merge, null, value
            r"|<<|~|null|Null|NULL|=",
            // timestamp
            r"|[0-9]{4}-[0-9]{2}-[0-9]{2}",
            r"|[0-9]{4}-[0-9]{1,2}-[0-9]{1,2}(?:[Tt]|[ \t]+)[0-9]{1,2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]*)?",
            r"(?:[ \t]*(?:Z|[-+][0-9]{1,2}(?::[0-9]{2})?))?",
            r")$"
        ))
        .expect("valid regex")
    })
}

/// Whether PyYAML's `analyze_scalar` allows the plain style in block context
fn yaml_plain_allowed(s: &str) -> bool {
    if s.starts_with(' ') || s.ends_with(' ') || s.starts_with("---") || s.starts_with("...") {
        return false;
    }
    let chars: Vec<char> = s.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let followed_by_space = chars.get(i + 1).is_none_or(|&n| n == ' ');
        if i == 0 {
            if "#,[]{}&*!|>'\"%@`".contains(c) || ("?:-".contains(c) && followed_by_space) {
                return false;
            }
        } else if (c == ':' && followed_by_space) || (c == '#' && chars[i - 1] == ' ') {
            return false;
        }
    }
    true
}

fn yaml_double_quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        let esc = match c {
            '\0' => Some('0'),
            '\u{7}' => Some('a'),
            '\u{8}' => Some('b'),
            '\t' => Some('t'),
            '\n' => Some('n'),
            '\u{b}' => Some('v'),
            '\u{c}' => Some('f'),
            '\r' => Some('r'),
            '\u{1b}' => Some('e'),
            '"' => Some('"'),
            '\\' => Some('\\'),
            '\u{85}' => Some('N'),
            '\u{a0}' => Some('_'),
            '\u{2028}' => Some('L'),
            '\u{2029}' => Some('P'),
            _ => None,
        };
        match (esc, c as u32) {
            (Some(e), _) => {
                out.push('\\');
                out.push(e);
            }
            (None, 0x20..=0x7e) => out.push(c),
            (None, n @ ..=0xff) => write!(out, "\\x{n:02X}").unwrap(),
            (None, n @ ..=0xffff) => write!(out, "\\u{n:04X}").unwrap(),
            (None, n) => write!(out, "\\U{n:08X}").unwrap(),
        }
    }
    out.push('"');
    out
}

/// A string scalar as `yaml.safe_dump` (`allow_unicode=False`) would write it
fn yaml_str(s: &str) -> String {
    if s.chars().any(|c| !(' '..='~').contains(&c)) {
        yaml_double_quoted(s)
    } else if !s.is_empty() && !yaml_implicit().is_match(s) && yaml_plain_allowed(s) {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', "''"))
    }
}

fn yaml_cell(cell: &Cell) -> String {
    match cell {
        Cell::Str(s) => yaml_str(s),
        Cell::Num(Num::Int(i)) => i.to_string(),
        Cell::Num(Num::Float(f)) if f.is_nan() => ".nan".into(),
        Cell::Num(Num::Float(f)) if f.is_infinite() => if *f > 0.0 { ".inf" } else { "-.inf" }.into(),
        Cell::Num(Num::Float(f)) => {
            let r = py_repr(*f).to_lowercase();
            if !r.contains('.') && r.contains('e') { r.replacen('e', ".0e", 1) } else { r }
        }
    }
}

/// `yaml.safe_dump(data).rstrip()` (block style, sorted keys)
pub fn yaml(d: &Data) -> String {
    let mut out = String::new();
    if d.columns.is_empty() {
        out.push_str("columns: []\n");
    } else {
        out.push_str("columns:\n");
        for c in d.columns {
            writeln!(out, "- {}", yaml_str(c)).unwrap();
        }
    }
    if d.data.is_empty() {
        out.push_str("data: []\n");
    } else {
        out.push_str("data:\n");
        for row in d.data {
            for (i, cell) in row.iter().enumerate() {
                writeln!(out, "{} {}", if i == 0 { "- -" } else { "  -" }, yaml_cell(cell)).unwrap();
            }
        }
    }
    if d.total.is_empty() {
        out.push_str("total: {}\n");
    } else {
        out.push_str("total:\n");
        let mut total: Vec<_> = d.total.iter().collect();
        total.sort_by(|a, b| a.0.cmp(b.0));
        for (k, v) in total {
            writeln!(out, "  {}: {}", yaml_str(k), yaml_cell(v)).unwrap();
        }
    }
    out.trim_end().to_owned()
}

// ---------------------------------------------------------------- CSV

fn csv_field(cell: &Cell, delim: char) -> String {
    match cell {
        Cell::Str(s) if s.contains([delim, '"', '\r', '\n']) => format!("\"{}\"", s.replace('"', "\"\"")),
        Cell::Str(s) => s.clone(),
        Cell::Num(n) => n.to_string(),
    }
}

/// `csv.writer(delimiter=delim)` of columns, data, a blank row, total keys & total values
pub fn csv(d: &Data, delim: char) -> String {
    let sep = delim.to_string();
    let row = |cells: Vec<Cell>| -> String {
        if let [Cell::Str(s)] = cells.as_slice()
            && s.is_empty()
        {
            return "\"\"".into();
        }
        cells.iter().map(|c| csv_field(c, delim)).collect::<Vec<_>>().join(&sep)
    };
    let mut lines = vec![row(d.columns.iter().map(|c| Cell::Str(c.clone())).collect())];
    lines.extend(d.data.iter().map(|r| row(r.clone())));
    lines.push(String::new());
    lines.push(row(d.total.keys().map(|k| Cell::Str(k.clone())).collect()));
    lines.push(row(d.total.values().cloned().collect()));
    lines.join("\r\n").trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_scalars() {
        assert_eq!(yaml_str("Casper da Costa-Luis"), "Casper da Costa-Luis");
        assert_eq!(yaml_str("%loc"), "'%loc'");
        assert_eq!(yaml_str("5.5"), "'5.5'");
        assert_eq!(yaml_str("yes"), "'yes'");
        assert_eq!(yaml_str("123"), "'123'");
        assert_eq!(yaml_str("bot[x]"), "bot[x]");
        assert_eq!(yaml_str("- x"), "'- x'");
        assert_eq!(yaml_str("a: b"), "'a: b'");
        assert_eq!(yaml_str("O'Neil"), "O'Neil");
        assert_eq!(yaml_str("'q"), "'''q'");
        assert_eq!(yaml_str("Sébastien"), "\"S\\xE9bastien\"");
        assert_eq!(yaml_str("सौगात"), "\"\\u0938\\u094C\\u0917\\u093E\\u0924\"");
        assert_eq!(yaml_str(""), "''");
        assert_eq!(yaml_cell(&Cell::Num(Num::Float(1e16))), "1.0e+16");
    }

    #[test]
    fn json_escapes() {
        assert_eq!(json_str("a\"b\\c\nd\u{1}é"), "\"a\\\"b\\\\c\\nd\\u0001é\"");
    }
}
