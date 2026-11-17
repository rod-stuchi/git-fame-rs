//! Turn per-author stats into a report (port of git-fame's `tabulate()`).

mod data;
mod svg;
mod table;

use anyhow::{Result, bail};
use unicode_width::UnicodeWidthChar;

use crate::cost;
use crate::num::{Num, py_g};
use crate::stats::{AuthStats, COMMITS, Cell, LOC, Totals};

pub use table::TABLE_FORMATS;

/// Data (non-table) formats
pub const DATA_FORMATS: &[&str] = &["yaml", "yml", "json", "csv", "tsv"];
/// Aliases of the markdown `pipe` table
pub const MD_FORMATS: &[&str] = &["md", "markdown", "tabulate"];

/// Every accepted `--format`
pub fn formats() -> Vec<String> {
    let mut res: Vec<String> =
        DATA_FORMATS.iter().chain(MD_FORMATS).chain(["svg"].iter()).map(|s| s.to_string()).collect();
    res.extend(TABLE_FORMATS.iter().map(|s| s.to_string()));
    res.extend(TABLE_FORMATS.iter().map(|s| format!("svg-{s}")));
    res
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Cost {
    pub hours: bool,
    pub months: bool,
}

impl Cost {
    pub fn any(self) -> bool {
        self.hours || self.months
    }
}

#[derive(Clone, Debug)]
pub struct Options {
    pub sort: String,
    pub backend: String,
    pub cost: Cost,
    pub row_nums: bool,
    pub min_sort_val: f64,
    pub width: usize,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            sort: "loc".into(),
            backend: "md".into(),
            cost: Cost::default(),
            row_nums: false,
            min_sort_val: 0.0,
            width: 256,
        }
    }
}

fn total_f64(stats_tot: &Totals, key: &str) -> f64 {
    stats_tot.get(key).and_then(Cell::num).map_or(0.0, Num::as_f64)
}

/// Display width of Python's `'%g' % i` if numeric, else of `str(i)`
fn str_width(cell: &Cell) -> usize {
    match cell {
        Cell::Num(n) => py_g(n.as_f64()).len(),
        Cell::Str(s) => table::width(s),
    }
}

/// Python's `s[:n]` for a possibly negative `n`, counting display columns
fn truncate_width(s: &str, n: i64) -> String {
    let total = table::width(s) as i64;
    let keep = if n < 0 { (total + n).max(0) } else { n.min(total) } as usize;
    let mut used = 0;
    s.chars()
        .take_while(|c| {
            used += UnicodeWidthChar::width(*c).unwrap_or(0);
            used <= keep
        })
        .collect()
}

/// Render `auth_stats` (with precomputed `stats_tot`) according to `opts`
pub fn tabulate(auth_stats: &AuthStats, stats_tot: &Totals, opts: &Options) -> Result<String> {
    let mut col_names: Vec<String> = ["Author", "loc", "coms", "fils", " distribution"].map(String::from).to_vec();
    let (tot_loc, tot_commits, tot_files) =
        (total_f64(stats_tot, LOC), total_f64(stats_tot, COMMITS), total_f64(stats_tot, "files"));
    let mut tab: Vec<Vec<Cell>> = auth_stats
        .iter()
        .map(|(auth, s)| {
            let (loc, commits, files) = (s.get(LOC), s.get(COMMITS), s.files.len() as i64);
            let dist = [
                100.0 * loc.as_f64() / tot_loc.max(1.0),
                100.0 * commits.as_f64() / tot_commits.max(1.0),
                100.0 * files as f64 / tot_files.max(1.0),
            ]
            .map(|pc| format!("{pc:4.1}"))
            .join("/")
            .replace("/100.0/", "/ 100/");
            vec![Cell::Str(auth.clone()), loc.into(), commits.into(), Num::Int(files).into(), Cell::Str(dist)]
        })
        .collect();

    let mut stats_tot = stats_tot.clone();
    if opts.cost.months {
        col_names.insert(1, "mths".into());
        let mut sum = 0.0;
        for row in &mut tab {
            let months = cost::cocomo_months(row[1].num().unwrap_or_default().as_f64());
            sum += months;
            row.insert(1, Num::Float(months).into());
        }
        stats_tot.entry("months".into()).or_insert(Cell::Str(format!("{sum:.1}")));
    }
    if opts.cost.hours {
        col_names.insert(1, "hrs".into());
        let mut sum = 0.0;
        for row in &mut tab {
            let Cell::Str(auth) = &row[0] else { unreachable!() };
            let hours = cost::hours(&auth_stats[auth.as_str()].atimes);
            sum += hours;
            row.insert(1, Num::Float(hours).into());
        }
        stats_tot.entry("hours".into()).or_insert(Cell::Str(format!("{sum:.1}")));
    }

    let mut sort = opts.sort.clone();
    for (long, short) in [("commits", "coms"), ("files", "fils"), ("hours", "hrs"), ("months", "mths")] {
        sort = sort.replace(long, short);
    }
    let Some(sort_idx) = col_names.iter().position(|c| *c == sort) else {
        bail!("cannot sort by '{}': column not shown (try `--cost`)", opts.sort);
    };
    let key = |row: &Vec<Cell>| row[sort_idx].num().unwrap_or_default();
    if opts.min_sort_val != 0.0 {
        tab.retain(|row| key(row).as_f64() >= opts.min_sort_val);
    }
    tab.sort_by(|a, b| key(b).total_cmp(key(a)));
    if opts.row_nums {
        for (i, row) in tab.iter_mut().enumerate() {
            row.insert(0, Cell::Str((i + 1).to_string()));
        }
        col_names.insert(0, "#".into());
    }

    // round fractional loc (from `--auth=share`)
    let mut sorted_tot: Vec<_> = stats_tot.iter().collect();
    sorted_tot.sort_by(|a, b| a.0.cmp(b.0));
    let totals: String = sorted_tot
        .iter()
        .map(|(k, v)| match v {
            Cell::Num(Num::Float(f)) => format!("Total {k}: {f:.0}\n"),
            Cell::Num(n) => format!("Total {k}: {n}\n"),
            Cell::Str(s) => format!("Total {k}: {s}\n"),
        })
        .collect();
    let totals = if totals.is_empty() { "Total \n".to_owned() } else { totals };

    let mut backend = opts.backend.to_lowercase();
    if MD_FORMATS.contains(&backend.as_str()) {
        backend = "pipe".into();
    }
    let svg = backend.starts_with("svg");
    if svg {
        backend = backend[3..].trim_start_matches('-').to_owned();
        if backend.is_empty() {
            backend = "fame".into();
        }
    }

    if DATA_FORMATS.contains(&backend.as_str()) {
        let ncols = col_names.len();
        let data: Vec<Vec<Cell>> = tab
            .into_iter()
            .map(|mut row| {
                let Some(Cell::Str(dist)) = row.pop() else { unreachable!() };
                row.extend(dist.split('/').map(|pc| Num::Float(pc.trim().parse().unwrap_or(f64::NAN)).into()));
                row
            })
            .collect();
        let mut columns = col_names[..ncols - 1].to_vec();
        columns.extend(col_names[ncols - 4..ncols - 1].iter().map(|c| format!("%{c}")));
        let d = data::Data { total: &stats_tot, data: &data, columns: &columns };
        return Ok(match backend.as_str() {
            "yaml" | "yml" => data::yaml(&d),
            "json" => data::json(&d),
            "csv" => data::csv(&d, ','),
            _ => data::csv(&d, '\t'),
        });
    }

    let Some(fmt) = table::table_format(&backend) else {
        bail!("Unknown backend:{backend}");
    };
    log::debug!("backend:tabulate:{backend}");
    for row in &mut tab {
        if let Cell::Str(s) = &row[0] {
            row[0] = Cell::Str(table::printable(s));
        }
    }
    let mut col_lens: Vec<i64> = (0..col_names.len())
        .map(|j| tab.iter().map(|r| str_width(&r[j])).fold(table::width(&col_names[j]), usize::max) as i64)
        .collect();
    let ncols = col_lens.len() as i64;
    col_lens[0] = (opts.width as i64 - col_lens[1..].iter().sum::<i64>() - ncols * 3 - 4).min(col_lens[0]);
    for row in &mut tab {
        let text = match &row[0] {
            Cell::Str(s) => s.clone(),
            Cell::Num(n) => n.to_string(),
        };
        row[0] = Cell::Str(truncate_width(&text, col_lens[0]));
    }
    let table = table::render(&col_names, &tab, &fmt);
    if svg {
        return Ok(svg::table2svg(&table, &fmt));
    }
    Ok(totals + &table)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncation_is_pythonic() {
        assert_eq!(truncate_width("abcdef", 3), "abc");
        assert_eq!(truncate_width("abcdef", -2), "abcd");
        assert_eq!(truncate_width("ab", -5), "");
        assert_eq!(truncate_width("ab", 10), "ab");
    }

    #[test]
    fn truncation_counts_columns() {
        // wide characters are never split, combining marks stay with their base
        assert_eq!(truncate_width("李小龙", 3), "李");
        assert_eq!(truncate_width("李小龙", 4), "李小");
        assert_eq!(truncate_width("Jose\u{301} Silva", 4), "Jose\u{301}");
    }
}
