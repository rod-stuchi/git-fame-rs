//! Render a text table as an SVG image.

use crate::num::py_g;

use super::table::{TableFormat, width};

/// `xml.sax.saxutils.escape`
fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Split `row` into cells, keeping the separators as cells of their own
/// (like `filter(None, re.split(f'({row_separator})', row))`)
fn cells<'a>(row: &'a str, seps: &[&str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let (mut start, mut i) = (0, 0);
    while i < row.len() {
        if let Some(sep) = seps.iter().find(|s| row[i..].starts_with(*s)) {
            if start < i {
                out.push(&row[start..i]);
            }
            out.push(&row[i..i + sep.len()]);
            i += sep.len();
            start = i;
        } else {
            i += row[i..].chars().next().map_or(1, char::len_utf8);
        }
    }
    if start < row.len() {
        out.push(&row[start..]);
    }
    out
}

pub fn table2svg(table: &str, fmt: &TableFormat) -> String {
    let seps = fmt.separators();
    let rows: Vec<&str> = table.split('\n').collect();
    let font_size = 15;
    // typical monospace advance (`textLength` below makes it exact for any font)
    let char_width = 0.6 * font_size as f64;
    // `em` in the root `<svg>`'s size refers to the (inherited) font size of the `<svg>`
    // element itself rather than to `font-size` below, so use user units instead
    let svg_width = char_width * rows.iter().map(|r| width(r)).max().unwrap_or(0) as f64;
    // 0.2em of padding above the first & below the last row
    let svg_height = font_size as f64 * (rows.len() as f64 + 0.7);
    let (w, h) = (py_g(svg_width), py_g(svg_height));

    let mut out = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\">\
         <rect x=\"0\" y=\"0\" width=\"100%\" height=\"100%\" fill=\"white\" fill-opacity=\"0.5\" rx=\"5\"/>\
         <text x=\"0\" y=\"0.2em\" font-size=\"{font_size}\" font-family=\"monospace\" style=\"white-space: pre\">"
    );
    for row in rows {
        out.push_str("<tspan x=\"0\" dy=\"1em\">");
        // one `<tspan>` per cell, each pinned to & stretched over its own (display) columns
        let mut col = 0;
        for cell in cells(row, &seps) {
            let len = width(cell);
            out.push_str(&format!(
                "<tspan x=\"{}\" textLength=\"{}\" lengthAdjust=\"spacingAndGlyphs\">{}</tspan>",
                py_g(char_width * col as f64),
                py_g(char_width * len as f64),
                escape(cell)
            ));
            col += len;
        }
        out.push_str("</tspan>");
    }
    out.push_str("</text></svg>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_keeps_separators() {
        assert_eq!(cells("| a | bb |", &["|"]), ["|", " a ", "|", " bb ", "|"]);
        assert_eq!(cells("a  b", &["  "]), ["a", "  ", "b"]);
        assert_eq!(cells("─┼─", &["┼"]), ["─", "┼", "─"]);
    }
}
