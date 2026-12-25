//! The files of a folder as a tree, the lines of it that are out, and the search in their paths.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use talo_core::files::Listing;

/// The most files a search finds: nobody looks further.
pub(super) const MOST_FOUND: usize = 1000;

/// How many letters of a path one of a word may take up, for it to match letter by letter: further
/// apart, almost any path would.
const FARTHEST: usize = 4;

#[derive(Debug)]
pub(super) struct Node {
    /// From the folder of the tree.
    pub(super) path: String,
    /// Where its name starts in its path.
    name: usize,
    pub(super) is_folder: bool,
    pub(super) parent: Option<u32>,
    /// Folders first, then by name.
    children: Vec<u32>,
}

impl Node {
    fn new(path: &str, is_folder: bool, parent: Option<u32>) -> Self {
        let name = path.rfind('/').map_or(0, |slash| slash + 1);
        Self { path: path.to_owned(), name, is_folder, parent, children: Vec::new() }
    }

    pub(super) fn name(&self) -> &str {
        &self.path[self.name..]
    }

    /// The folder it is in, without the last `/`; empty at the top.
    pub(super) fn folder(&self) -> &str {
        self.path[..self.name].trim_end_matches('/')
    }
}

/// A line of the tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Row {
    pub(super) node: u32,
    pub(super) depth: u16,
    /// An open folder.
    pub(super) open: bool,
}

/// A file that the search found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub(super) node: u32,
    /// The letters of its path that match, by their place.
    pub(super) hits: Vec<usize>,
}

#[derive(Debug)]
pub struct Files {
    pub(super) listing: Listing,
    nodes: Vec<Node>,
    top: Vec<u32>,
    places: HashMap<String, u32>,
}

impl Files {
    pub(super) fn new(listing: Listing) -> Self {
        let mut files = Self {
            nodes: Vec::with_capacity(listing.files.len()),
            top: Vec::new(),
            places: HashMap::with_capacity(listing.files.len()),
            listing: Listing { files: Vec::new(), cut: listing.cut },
        };
        for path in &listing.files {
            let parent = path.rfind('/').and_then(|end| files.folder(&path[..end]));
            files.add(path, false, parent);
        }
        files.listing = listing;
        let mut order: Vec<u32> = (0..files.nodes.len() as u32).collect();
        order.sort_by(|a, b| {
            let [a, b] = [a, b].map(|it| &files.nodes[*it as usize]);
            b.is_folder.cmp(&a.is_folder).then_with(|| natural(a.name(), b.name()))
        });
        for index in order {
            match files.nodes[index as usize].parent {
                Some(parent) => files.nodes[parent as usize].children.push(index),
                None => files.top.push(index),
            }
        }
        files
    }

    fn add(&mut self, path: &str, is_folder: bool, parent: Option<u32>) -> u32 {
        let index = self.nodes.len() as u32;
        self.nodes.push(Node::new(path, is_folder, parent));
        self.places.insert(path.to_owned(), index);
        index
    }

    /// The folder `path`, made with those it is in if it is not there yet.
    fn folder(&mut self, path: &str) -> Option<u32> {
        if let Some(there) = self.place(path).filter(|there| self.node(*there).is_folder) {
            return Some(there);
        }
        let parent = path.rfind('/').and_then(|end| self.folder(&path[..end]));
        Some(self.add(path, true, parent))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub(super) fn node(&self, index: u32) -> &Node {
        &self.nodes[index as usize]
    }

    pub(super) fn place(&self, path: &str) -> Option<u32> {
        self.places.get(path).copied()
    }

    /// The lines that are out while these folders are open.
    pub(super) fn rows(&self, open: &HashSet<String>) -> Vec<Row> {
        let mut rows = Vec::new();
        let mut left: Vec<(u32, u16)> = self.top.iter().rev().map(|top| (*top, 0)).collect();
        while let Some((node, depth)) = left.pop() {
            let there = self.node(node);
            let open = there.is_folder && open.contains(&there.path);
            rows.push(Row { node, depth, open });
            if open {
                left.extend(there.children.iter().rev().map(|child| (*child, depth + 1)));
            }
        }
        rows
    }

    /// The files whose path has all the words of `query`, the best first: a word may also be only some
    /// letters of the path, in their order.
    pub(super) fn search(&self, query: &str) -> Vec<Found> {
        let words: Vec<Vec<char>> =
            query.split_whitespace().map(|word| word.chars().map(lower).collect()).collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut found = Vec::new();
        for (index, node) in self.nodes.iter().enumerate().filter(|(_, node)| !node.is_folder) {
            let path: Vec<char> = node.path.chars().map(lower).collect();
            let name = path.len() - node.name().chars().count();
            let mut hits = Vec::new();
            let mut score = -(path.len() as i32) / 8;
            let all = words.iter().all(|word| match rate(word, &path, name) {
                Some((rated, places)) => {
                    score += rated;
                    hits.extend(places);
                    true
                }
                None => false,
            });
            if all {
                hits.sort_unstable();
                hits.dedup();
                found.push((score, Found { node: index as u32, hits }));
            }
        }
        found.sort_by(|(a, one), (b, other)| {
            let [one, other] = [one, other].map(|it| &self.node(it.node).path);
            b.cmp(a).then_with(|| one.len().cmp(&other.len())).then_with(|| natural(one, other))
        });
        found.truncate(MOST_FOUND);
        found.into_iter().map(|(_, found)| found).collect()
    }
}

fn lower(letter: char) -> char {
    letter.to_lowercase().next().unwrap_or(letter)
}

/// Whether a word starts at `at`.
fn starts(path: &[char], at: usize) -> bool {
    at == 0 || !path[at - 1].is_alphanumeric()
}

/// How well `word` matches `path`, whose last name starts at `name`, and with which letters.
fn rate(word: &[char], path: &[char], name: usize) -> Option<(i32, Vec<usize>)> {
    let whole = (0..(path.len() + 1).saturating_sub(word.len()))
        .filter(|at| path[*at..].starts_with(word))
        .map(|at| {
            let end = at + word.len();
            let ends = end == path.len() || path[end] == '.';
            let rated = match at {
                _ if at == name && ends => 200,
                _ if at == name => 170,
                _ if at > name && starts(path, at) => 150,
                _ if at > name => 130,
                _ if starts(path, at) => 90,
                _ => 70,
            };
            (rated, at)
        })
        .max();
    if let Some((rated, at)) = whole {
        return Some((rated, (at..at + word.len()).collect()));
    }
    // The letters one by one, in the name if they are all there.
    let scattered = |from: usize| {
        let mut end = from;
        for letter in word {
            end += path[end..].iter().position(|there| there == letter)? + 1;
        }
        // Back from there they are nearer to each other.
        let mut places = Vec::with_capacity(word.len());
        for letter in word.iter().rev() {
            end = path[..end].iter().rposition(|there| there == letter)?;
            places.push(end);
        }
        places.reverse();
        let near = places[places.len() - 1] - places[0] < FARTHEST * word.len();
        near.then_some(places)
    };
    let (base, places) = match scattered(name) {
        Some(places) => (60, places),
        None => (20, scattered(0)?),
    };
    let first = places.first().copied().unwrap_or(0);
    let spread = places.last().copied().unwrap_or(0) + 1 - first - word.len();
    let begins = places.iter().filter(|at| starts(path, **at)).count() as i32;
    Some((base + 6 * begins - (spread as i32).min(50), places))
}

/// By their letters without case, and by the value of their numbers: `file2` before `file10`.
fn natural(a: &str, b: &str) -> Ordering {
    let (mut one, mut other) = (a.chars().peekable(), b.chars().peekable());
    loop {
        let order = match (one.peek().copied(), other.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => Ordering::Less,
            (_, None) => Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let number = |of: &mut std::iter::Peekable<std::str::Chars<'_>>| {
                    let digits: String =
                        std::iter::from_fn(|| of.next_if(char::is_ascii_digit)).collect();
                    let value = digits.trim_start_matches('0').to_owned();
                    (value.len(), value)
                };
                number(&mut one).cmp(&number(&mut other))
            }
            (Some(x), Some(y)) => {
                one.next();
                other.next();
                lower(x).cmp(&lower(y))
            }
        };
        if order != Ordering::Equal {
            return order;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(paths: &[&str]) -> Files {
        let files = paths.iter().map(|path| (*path).to_owned()).collect();
        Files::new(Listing { files, cut: false })
    }

    #[test]
    fn s5_folders_go_first_and_numbers_by_their_value() {
        let files = files(&["b.txt", "A.txt", "f10.rs", "f2.rs", "src/x.rs", "docs/a/b.md"]);
        let names = |open: &[&str]| {
            let open = open.iter().map(|it| (*it).to_owned()).collect();
            let rows = files.rows(&open).into_iter();
            rows.map(|row| (files.node(row.node).name().to_owned(), row.depth)).collect::<Vec<_>>()
        };
        let row = |name: &str, depth| (name.to_owned(), depth);
        let top = ["docs", "src", "A.txt", "b.txt", "f2.rs", "f10.rs"];
        assert_eq!(names(&[]), top.map(|name| row(name, 0)));
        assert_eq!(names(&["docs", "docs/a"])[..3], [row("docs", 0), row("a", 1), row("b.md", 2)]);
        assert_eq!(names(&["docs/a"]).len(), 6, "inside a closed one it is not out");
    }

    #[test]
    fn s5_the_search_has_the_best_first_with_its_letters() {
        let files = files(&[
            "crates/app/src/main.rs",
            "crates/app/src/main_view.rs",
            "docs/domain.md",
            "main/readme.md",
            "crates/app/tests/side_panel.rs",
        ]);
        let found = |query: &str| -> Vec<String> {
            files.search(query).iter().map(|it| files.node(it.node).path.clone()).collect()
        };
        assert_eq!(
            found("Main")[..4],
            [
                "crates/app/src/main.rs", "crates/app/src/main_view.rs", "docs/domain.md",
                "main/readme.md",
            ]
        );
        assert_eq!(found("panel app"), ["crates/app/tests/side_panel.rs"], "in any order");
        assert_eq!(found("sdpnl"), ["crates/app/tests/side_panel.rs"], "some of its letters");
        assert_eq!(found("app/src main_"), ["crates/app/src/main_view.rs"]);
        assert!(found("cw").is_empty(), "too far from each other");
        assert!(found("zzz").is_empty() && found("  ").is_empty());
        assert_eq!(files.search("readme")[0].hits, (5..11).collect::<Vec<_>>());
    }

    #[test]
    fn s5_a_huge_repository_is_searched_soon() {
        let paths: Vec<String> =
            (0..50_000).map(|it| format!("crates/part{}/src/file{it}.rs", it % 300)).collect();
        let files = Files::new(Listing { files: paths, cut: false });
        let start = std::time::Instant::now();
        assert_eq!(files.search("part7 file").len(), MOST_FOUND);
        assert!(start.elapsed().as_secs() < 10, "{:?}, not optimized", start.elapsed());
    }
}
