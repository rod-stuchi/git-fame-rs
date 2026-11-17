//! Text tables, rendered exactly like Python's `tabulate` (without `wcwidth`).
//!
//! Each format is a `TableFormat` description; adding another plain `tabulate`
//! style is a matter of adding one entry to `table_format()`.

use unicode_width::UnicodeWidthStr;

use crate::num::Num;
use crate::stats::Cell;

/// tabulate's `MIN_PADDING`: headers get this much extra room
const MIN_PADDING: usize = 2;

#[derive(Clone, Copy, Debug)]
pub enum LineFmt {
    /// `Line(begin, fill, sep, end)`
    Simple(&'static str, &'static str, &'static str, &'static str),
    /// `_pipe_line_with_colons`
    Pipe,
}

/// `DataRow(begin, sep, end)`
pub type RowFmt = (&'static str, &'static str, &'static str);

#[derive(Clone, Copy, Debug)]
pub struct TableFormat {
    pub lineabove: Option<LineFmt>,
    pub linebelowheader: Option<LineFmt>,
    pub linebetweenrows: Option<LineFmt>,
    pub linebelow: Option<LineFmt>,
    pub headerrow: RowFmt,
    pub datarow: RowFmt,
    pub padding: usize,
    /// `with_header_hide`: (lineabove, linebelow)
    pub header_hide: (bool, bool),
}

impl TableFormat {
    /// Every non-empty `begin`/`sep`/`end` (used to split rows into SVG cells)
    pub fn separators(&self) -> Vec<&'static str> {
        let mut seps = Vec::new();
        for line in [self.lineabove, self.linebelowheader, self.linebetweenrows, self.linebelow] {
            if let Some(LineFmt::Simple(begin, _, sep, end)) = line {
                seps.extend([begin, sep, end]);
            }
        }
        for (begin, sep, end) in [self.headerrow, self.datarow] {
            seps.extend([begin, sep, end]);
        }
        seps.retain(|s| !s.is_empty());
        seps.sort_unstable();
        seps.dedup();
        seps.sort_by_key(|s| std::cmp::Reverse(s.chars().count()));
        seps
    }
}

const fn line(begin: &'static str, fill: &'static str, sep: &'static str, end: &'static str) -> Option<LineFmt> {
    Some(LineFmt::Simple(begin, fill, sep, end))
}

const fn grid(
    above: [&'static str; 4],
    below_header: [&'static str; 4],
    between: Option<[&'static str; 4]>,
    below: [&'static str; 4],
    vert: &'static str,
) -> TableFormat {
    TableFormat {
        lineabove: line(above[0], above[1], above[2], above[3]),
        linebelowheader: line(below_header[0], below_header[1], below_header[2], below_header[3]),
        linebetweenrows: match between {
            Some(b) => line(b[0], b[1], b[2], b[3]),
            None => None,
        },
        linebelow: line(below[0], below[1], below[2], below[3]),
        headerrow: (vert, vert, vert),
        datarow: (vert, vert, vert),
        padding: 1,
        header_hide: (false, false),
    }
}

/// Supported text table formats (names as in `tabulate`, plus git-fame's own `fame`)
pub const TABLE_FORMATS: &[&str] = &[
    "fame",
    "pipe",
    "github",
    "simple",
    "plain",
    "grid",
    "simple_grid",
    "rounded_grid",
    "heavy_grid",
    "mixed_grid",
    "double_grid",
    "fancy_grid",
    "outline",
    "simple_outline",
    "rounded_outline",
    "heavy_outline",
    "mixed_outline",
    "double_outline",
    "fancy_outline",
    "orgtbl",
    "presto",
    "psql",
    "rst",
];

pub fn table_format(name: &str) -> Option<TableFormat> {
    const NONE: TableFormat = TableFormat {
        lineabove: None,
        linebelowheader: None,
        linebetweenrows: None,
        linebelow: None,
        headerrow: ("", "", ""),
        datarow: ("", "", ""),
        padding: 1,
        header_hide: (false, false),
    };
    let ascii = ["+", "-", "+", "+"];
    Some(match name {
        "fame" => TableFormat {
            linebelowheader: line("", "─", "┼", ""),
            linebelow: line("", "─", "┴", ""),
            headerrow: ("", "│", ""),
            datarow: ("", "│", ""),
            ..NONE
        },
        "pipe" => TableFormat {
            lineabove: Some(LineFmt::Pipe),
            linebelowheader: Some(LineFmt::Pipe),
            headerrow: ("|", "|", "|"),
            datarow: ("|", "|", "|"),
            header_hide: (true, false),
            ..NONE
        },
        "github" => TableFormat {
            lineabove: line("|", "-", "|", "|"),
            linebelowheader: line("|", "-", "|", "|"),
            headerrow: ("|", "|", "|"),
            datarow: ("|", "|", "|"),
            header_hide: (true, false),
            ..NONE
        },
        "simple" => TableFormat {
            lineabove: line("", "-", "  ", ""),
            linebelowheader: line("", "-", "  ", ""),
            linebelow: line("", "-", "  ", ""),
            headerrow: ("", "  ", ""),
            datarow: ("", "  ", ""),
            padding: 0,
            header_hide: (true, true),
            ..NONE
        },
        "plain" => TableFormat { headerrow: ("", "  ", ""), datarow: ("", "  ", ""), padding: 0, ..NONE },
        "grid" => grid(ascii, ["+", "=", "+", "+"], Some(ascii), ascii, "|"),
        "outline" => grid(ascii, ["+", "=", "+", "+"], None, ascii, "|"),
        "simple_grid" | "simple_outline" => grid(
            ["┌", "─", "┬", "┐"],
            ["├", "─", "┼", "┤"],
            (name == "simple_grid").then_some(["├", "─", "┼", "┤"]),
            ["└", "─", "┴", "┘"],
            "│",
        ),
        "rounded_grid" | "rounded_outline" => grid(
            ["╭", "─", "┬", "╮"],
            ["├", "─", "┼", "┤"],
            (name == "rounded_grid").then_some(["├", "─", "┼", "┤"]),
            ["╰", "─", "┴", "╯"],
            "│",
        ),
        "heavy_grid" | "heavy_outline" => grid(
            ["┏", "━", "┳", "┓"],
            ["┣", "━", "╋", "┫"],
            (name == "heavy_grid").then_some(["┣", "━", "╋", "┫"]),
            ["┗", "━", "┻", "┛"],
            "┃",
        ),
        "mixed_grid" | "mixed_outline" => grid(
            ["┍", "━", "┯", "┑"],
            ["┝", "━", "┿", "┥"],
            (name == "mixed_grid").then_some(["├", "─", "┼", "┤"]),
            ["┕", "━", "┷", "┙"],
            "│",
        ),
        "double_grid" | "double_outline" => grid(
            ["╔", "═", "╦", "╗"],
            ["╠", "═", "╬", "╣"],
            (name == "double_grid").then_some(["╠", "═", "╬", "╣"]),
            ["╚", "═", "╩", "╝"],
            "║",
        ),
        "fancy_grid" | "fancy_outline" => grid(
            ["╒", "═", "╤", "╕"],
            ["╞", "═", "╪", "╡"],
            (name == "fancy_grid").then_some(["├", "─", "┼", "┤"]),
            ["╘", "═", "╧", "╛"],
            "│",
        ),
        "orgtbl" => TableFormat {
            linebelowheader: line("|", "-", "+", "|"),
            headerrow: ("|", "|", "|"),
            datarow: ("|", "|", "|"),
            ..NONE
        },
        "presto" => TableFormat {
            linebelowheader: line("", "-", "+", ""),
            headerrow: ("", "|", ""),
            datarow: ("", "|", ""),
            ..NONE
        },
        "psql" => TableFormat {
            lineabove: line("+", "-", "+", "+"),
            linebelowheader: line("|", "-", "+", "|"),
            linebelow: line("+", "-", "+", "+"),
            headerrow: ("|", "|", "|"),
            datarow: ("|", "|", "|"),
            ..NONE
        },
        "rst" => TableFormat {
            lineabove: line("", "=", "  ", ""),
            linebelowheader: line("", "=", "  ", ""),
            linebelow: line("", "=", "  ", ""),
            headerrow: ("", "  ", ""),
            datarow: ("", "  ", ""),
            padding: 0,
            ..NONE
        },
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum ColType {
    Int,
    Float,
    Str,
}

fn cell_type(cell: &Cell) -> ColType {
    match cell {
        Cell::Num(Num::Int(_)) => ColType::Int,
        Cell::Num(Num::Float(_)) => ColType::Float,
        Cell::Str(s) => {
            let s = s.trim();
            if s.parse::<i64>().is_ok() {
                ColType::Int
            } else if s.parse::<f64>().is_ok() {
                ColType::Float
            } else {
                ColType::Str
            }
        }
    }
}

/// Format one cell like `tabulate(..., floatfmt='.0f')` (whitespace not preserved)
fn format_cell(cell: &Cell, coltype: ColType) -> String {
    match (cell, coltype) {
        (Cell::Num(n), ColType::Float) => format!("{:.0}", n.as_f64()),
        (Cell::Str(s), ColType::Float) => format!("{:.0}", s.trim().parse::<f64>().unwrap_or(f64::NAN)),
        (Cell::Num(n), _) => n.to_string(),
        (Cell::Str(s), _) => s.trim().to_owned(),
    }
}

/// Terminal columns taken by `s` (wide characters count 2, combining marks 0)
pub fn width(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

/// `s` without control characters (e.g. from mis-encoded names), which terminals don't
/// draw, may interpret as escape sequences, and which are invalid in SVG
pub fn printable(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

fn pad_left(s: &str, w: usize) -> String {
    format!("{}{s}", " ".repeat(w.saturating_sub(width(s))))
}

fn pad_right(s: &str, w: usize) -> String {
    format!("{s}{}", " ".repeat(w.saturating_sub(width(s))))
}

fn build_row(cells: &[String], (begin, sep, end): RowFmt) -> String {
    format!("{begin}{}{end}", cells.join(sep)).trim_end().to_owned()
}

#[derive(Clone, Copy, PartialEq)]
enum Align {
    Left,
    Right,
    /// columns without any data
    None,
}

fn build_line(padded_widths: &[usize], aligns: &[Align], fmt: LineFmt) -> String {
    match fmt {
        LineFmt::Simple(begin, fill, sep, end) => {
            let cells: Vec<String> = padded_widths.iter().map(|&w| fill.repeat(w)).collect();
            build_row(&cells, (begin, sep, end))
        }
        LineFmt::Pipe => {
            let segments: Vec<String> = padded_widths
                .iter()
                .zip(aligns)
                .map(|(&w, &align)| match align {
                    Align::Left => format!(":{}", "-".repeat(w.saturating_sub(1))),
                    Align::Right => format!("{}:", "-".repeat(w.saturating_sub(1))),
                    Align::None => "-".repeat(w),
                })
                .collect();
            format!("|{}|", segments.join("|"))
        }
    }
}

/// `tabulate.tabulate(rows, headers, tablefmt=fmt, floatfmt='.0f')`
pub fn render(headers: &[String], rows: &[Vec<Cell>], fmt: &TableFormat) -> String {
    let ncols = headers.len();
    let coltypes: Vec<ColType> = (0..ncols)
        .map(|j| rows.iter().map(|r| cell_type(&r[j])).reduce(|a, b| if b > a { b } else { a }).unwrap_or(ColType::Str))
        .collect();
    let aligns: Vec<Align> = coltypes
        .iter()
        .map(|&t| match t {
            _ if rows.is_empty() => Align::None,
            ColType::Str => Align::Left,
            _ => Align::Right,
        })
        .collect();
    let cells: Vec<Vec<String>> =
        rows.iter().map(|r| r.iter().zip(&coltypes).map(|(c, &t)| format_cell(c, t)).collect()).collect();
    let widths: Vec<usize> = (0..ncols)
        .map(|j| cells.iter().map(|r| width(&r[j])).fold(width(&headers[j]) + MIN_PADDING, usize::max))
        .collect();
    let pad = " ".repeat(fmt.padding);
    let align = |row: Vec<String>| -> Vec<String> {
        row.iter()
            .zip(&widths)
            .zip(&aligns)
            .map(|((c, &w), &align)| {
                format!("{pad}{}{pad}", if align == Align::Right { pad_left(c, w) } else { pad_right(c, w) })
            })
            .collect()
    };
    let padded_widths: Vec<usize> = widths.iter().map(|w| w + 2 * fmt.padding).collect();

    let mut lines = Vec::new();
    if let (Some(l), false) = (fmt.lineabove, fmt.header_hide.0) {
        lines.push(build_line(&padded_widths, &aligns, l));
    }
    lines.push(build_row(&align(headers.to_vec()), fmt.headerrow));
    if let Some(l) = fmt.linebelowheader {
        lines.push(build_line(&padded_widths, &aligns, l));
    }
    let nrows = cells.len();
    for (i, row) in cells.into_iter().enumerate() {
        lines.push(build_row(&align(row), fmt.datarow));
        if let (Some(l), true) = (fmt.linebetweenrows, i + 1 < nrows) {
            lines.push(build_line(&padded_widths, &aligns, l));
        }
    }
    if let (Some(l), false) = (fmt.linebelow, fmt.header_hide.1) {
        lines.push(build_line(&padded_widths, &aligns, l));
    }
    lines.join("\n")
}
