//! Per-author statistics, mirroring the Python `defaultdict(int, files=set(), atimes=[])`.

use std::collections::HashSet;

use indexmap::IndexMap;

use crate::num::Num;

pub const LOC: &str = "loc";
pub const COMMITS: &str = "commits";

#[derive(Clone, Debug, Default)]
pub struct AuthorStats {
    pub files: HashSet<String>,
    pub atimes: Vec<i64>,
    /// `loc`, `commits` and `-t` per-extension counters, in insertion order
    /// (which determines the key order of the totals)
    pub counters: IndexMap<String, Num>,
}

impl AuthorStats {
    pub fn add(&mut self, key: &str, val: Num) {
        match self.counters.get_mut(key) {
            Some(v) => *v += val,
            None => {
                self.counters.insert(key.to_owned(), val);
            }
        }
    }

    pub fn get(&self, key: &str) -> Num {
        self.counters.get(key).copied().unwrap_or_default()
    }

    pub fn merge(&mut self, other: AuthorStats) {
        self.files.extend(other.files);
        self.atimes.extend(other.atimes);
        for (k, v) in other.counters {
            self.add(&k, v);
        }
    }
}

/// `{"<author>": stats}` in first-seen order
pub type AuthStats = IndexMap<String, AuthorStats>;

/// A table/totals value: either a number or (e.g. formatted cost totals) text
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Num(Num),
    Str(String),
}

impl From<Num> for Cell {
    fn from(n: Num) -> Self {
        Cell::Num(n)
    }
}

impl From<&str> for Cell {
    fn from(s: &str) -> Self {
        Cell::Str(s.to_owned())
    }
}

impl Cell {
    pub fn num(&self) -> Option<Num> {
        match self {
            Cell::Num(n) => Some(*n),
            Cell::Str(_) => None,
        }
    }
}

pub type Totals = IndexMap<String, Cell>;

/// Sum of every key over all authors (`files`/`atimes` by length), in first-seen key order
pub fn totals(auth_stats: &AuthStats) -> Totals {
    let mut tot = Totals::new();
    if auth_stats.is_empty() {
        return tot;
    }
    let files = auth_stats.values().map(|s| s.files.len() as i64).sum();
    let atimes = auth_stats.values().map(|s| s.atimes.len() as i64).sum();
    tot.insert("files".into(), Num::Int(files).into());
    tot.insert("atimes".into(), Num::Int(atimes).into());
    let mut sums: IndexMap<&str, Num> = IndexMap::new();
    for stats in auth_stats.values() {
        for (k, v) in &stats.counters {
            *sums.entry(k).or_default() += *v;
        }
    }
    tot.extend(sums.into_iter().map(|(k, v)| (k.to_owned(), v.into())));
    tot
}

/// File extension, as `fn.rsplit('.', 1)[-1]`
pub fn fext(fname: &str) -> &str {
    fname.rsplit_once('.').map_or("", |(_, ext)| ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totals_key_order_and_promotion() {
        let mut a = AuthorStats::default();
        a.files.insert("x".into());
        a.atimes.push(1);
        a.add(LOC, Num::Int(2));
        a.add(COMMITS, Num::Int(1));
        let mut b = AuthorStats::default();
        b.add(COMMITS, Num::Float(0.5));
        let stats: AuthStats = [("a".to_owned(), a), ("b".to_owned(), b)].into_iter().collect();
        let tot = totals(&stats);
        assert_eq!(tot.keys().collect::<Vec<_>>(), ["files", "atimes", "loc", "commits"]);
        assert_eq!(tot["commits"], Cell::Num(Num::Float(1.5)));
        assert_eq!(tot["loc"], Cell::Num(Num::Int(2)));
    }

    #[test]
    fn file_extensions() {
        assert_eq!(fext("a/b.rs"), "rs");
        assert_eq!(fext(".gitignore"), "gitignore");
        assert_eq!(fext("Makefile"), "");
        assert_eq!(fext("repo.d/Makefile"), "d/Makefile");
    }
}
