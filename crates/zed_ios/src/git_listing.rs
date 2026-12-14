use crate::source_control::Change;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    #[default]
    Staging,
    Status,
    None,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sort {
    #[default]
    Path,
    Name,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub group_by: Group,
    pub sort_by: Sort,
    pub tree_view: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Section {
    Conflicts,
    Index,
    Working,
    Tracked,
    New,
    All,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key {
    pub section: Section,
    pub path: String,
    pub directory: bool,
}

#[derive(Debug)]
pub enum Row {
    Heading(Section, usize),
    Directory(Key),
    File {
        key: Key,
        index: usize,
        partial: bool,
    },
}

impl Row {
    pub fn key(&self) -> Option<&Key> {
        match self {
            Self::Heading(..) => None,
            Self::Directory(key) | Self::File { key, .. } => Some(key),
        }
    }
}

#[derive(Default)]
pub struct Selection {
    pub collapsed: HashSet<Key>,
    pub current: Option<Key>,
}

#[derive(Clone, Copy)]
pub enum Move {
    First,
    Last,
    Next,
    Previous,
    Expand,
    Collapse,
}

impl Selection {
    pub fn toggle(&mut self, key: Key) {
        if !self.collapsed.remove(&key) {
            self.collapsed.insert(key.clone());
        }
        self.current = Some(key);
    }

    pub fn navigate(&mut self, rows: &[Row], direction: Move) -> Option<usize> {
        let entries = rows
            .iter()
            .enumerate()
            .filter_map(|(i, row)| Some((i, row.key()?)))
            .collect::<Vec<_>>();
        let current = entries
            .iter()
            .position(|(_, key)| Some(*key) == self.current.as_ref());
        let last = entries.len().checked_sub(1)?;
        let next = match (direction, current) {
            (Move::First, _) => 0,
            (Move::Last, _) => last,
            (_, None) => 0,
            (Move::Previous, Some(i)) => i.saturating_sub(1),
            (Move::Next, Some(i)) => (i + 1).min(last),
            (Move::Expand, Some(i)) => {
                if self.collapsed.remove(entries[i].1) {
                    i
                } else {
                    (i + 1).min(last)
                }
            }
            (Move::Collapse, Some(i)) => {
                let key = entries[i].1;
                let parent = entries[..=i].iter().rposition(|(_, candidate)| {
                    candidate.directory
                        && candidate.section == key.section
                        && !self.collapsed.contains(*candidate)
                        && (key == *candidate
                            || key
                                .path
                                .strip_prefix(&candidate.path)
                                .is_some_and(|tail| tail.starts_with('/')))
                });
                if let Some(parent) = parent {
                    self.collapsed.insert(entries[parent].1.clone());
                    parent
                } else {
                    i.saturating_sub(1)
                }
            }
        };
        let (row, key) = entries.get(next)?;
        self.current = Some((*key).clone());
        Some(*row)
    }
}

pub fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

impl Preferences {
    pub fn rows(&self, files: &[Change], selection: &Selection) -> Vec<Row> {
        // For a partially staged path the working copy opens first. Preserve both
        // report indices in staging mode and never reorder the Git report itself.
        let mut paths = BTreeMap::<&str, [Option<usize>; 2]>::new();
        for (index, file) in files.iter().enumerate() {
            paths.entry(&file.path).or_default()[usize::from(file.staged)] = Some(index);
        }
        let mut groups = BTreeMap::<Section, Vec<(usize, bool)>>::new();
        for [working, staged] in paths.into_values() {
            let Some(index) = working.or(staged) else {
                continue;
            };
            let conflict = files[index].kind == "!";
            let group = match self.group_by {
                Group::None => Section::All,
                _ if conflict => Section::Conflicts,
                Group::Staging => {
                    if let Some(index) = staged {
                        groups
                            .entry(Section::Index)
                            .or_default()
                            .push((index, false));
                    }
                    if let Some(index) = working {
                        groups
                            .entry(Section::Working)
                            .or_default()
                            .push((index, false));
                    }
                    continue;
                }
                Group::Status if files[staged.unwrap_or(index)].kind == "A" => Section::New,
                Group::Status => Section::Tracked,
            };
            groups
                .entry(group)
                .or_default()
                .push((index, !conflict && working.is_some() && staged.is_some()));
        }
        let mut rows = Vec::new();
        for (section, mut group) in groups {
            if section != Section::All {
                rows.push(Row::Heading(section, group.len()));
            }
            if self.tree_view {
                group.sort_by_cached_key(|&(index, _)| {
                    let path = &files[index].path;
                    path.split('/')
                        .scan(0, |offset, part| {
                            *offset += part.len() + 1;
                            Some((*offset > path.len(), part))
                        })
                        .collect::<Vec<_>>()
                });
            } else if self.sort_by == Sort::Name {
                group.sort_by_key(|&(index, _)| basename(&files[index].path));
            }
            let mut shown = HashSet::new();
            'files: for (index, partial) in group {
                let path = &files[index].path;
                if self.tree_view {
                    for (end, _) in path.match_indices('/') {
                        let parent = &path[..end];
                        let key = Key {
                            section,
                            path: parent.into(),
                            directory: true,
                        };
                        let collapsed = selection.collapsed.contains(&key);
                        if shown.insert(parent) {
                            rows.push(Row::Directory(key));
                        }
                        if collapsed {
                            continue 'files;
                        }
                    }
                }
                rows.push(Row::File {
                    key: Key {
                        section,
                        path: path.clone(),
                        directory: false,
                    },
                    index,
                    partial,
                });
            }
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn changes() -> Vec<Change> {
        [
            ("z/a.rs", true, "A"),
            ("z/a.rs", false, "M"),
            ("a/z.rs", false, "D"),
            ("aa/sub/a.rs", true, "M"),
            ("root", false, "!"),
            ("aa/é.rs", false, "A"),
        ]
        .into_iter()
        .map(|(path, staged, kind)| Change {
            path: path.into(),
            staged,
            kind: kind.into(),
        })
        .collect()
    }
    fn indices(rows: &[Row]) -> Vec<usize> {
        rows.iter()
            .filter_map(|row| match row {
                Row::File { index, .. } => Some(*index),
                _ => None,
            })
            .collect()
    }
    #[test]
    fn grouping_tracks_both_sides_without_duplicate_paths() {
        let files = changes();
        let selection = Selection::default();
        let mut prefs = Preferences::default();
        assert_eq!(indices(&prefs.rows(&files, &selection)), [4, 3, 0, 2, 5, 1]);
        prefs.group_by = Group::Status;
        let rows = prefs.rows(&files, &selection);
        assert!(matches!(
            rows.as_slice(),
            [
                Row::Heading(Section::Conflicts, 1),
                _,
                Row::Heading(Section::Tracked, 2),
                _,
                _,
                Row::Heading(Section::New, 2),
                _,
                Row::File {
                    index: 1,
                    partial: true,
                    ..
                }
            ]
        ));
        prefs.group_by = Group::None;
        assert_eq!(indices(&prefs.rows(&files, &selection)), [2, 3, 5, 4, 1]);
        prefs.sort_by = Sort::Name;
        assert_eq!(indices(&prefs.rows(&files, &selection)), [3, 1, 4, 2, 5]);
    }
    #[test]
    fn collapse_is_scoped_to_its_section_and_real_ancestor() {
        let files = changes();
        let mut selection = Selection::default();
        let prefs = Preferences {
            tree_view: true,
            ..Default::default()
        };
        let rows = prefs.rows(&files, &selection);
        assert_eq!(selection.navigate(&rows, Move::Last), Some(rows.len() - 1));
        selection.navigate(&rows, Move::Collapse);
        let reduced = prefs.rows(&files, &selection);
        assert_eq!(indices(&reduced), [4, 3, 0, 2, 5]);
        selection.navigate(&reduced, Move::Expand);
        assert_eq!(indices(&prefs.rows(&files, &selection)), indices(&rows));
        selection.navigate(&rows, Move::Previous);
        selection.navigate(&rows, Move::Collapse);
        assert_eq!(indices(&prefs.rows(&files, &selection)), [4, 3, 0, 2, 1]);
        selection.navigate(&rows, Move::First);
        selection.navigate(&rows, Move::Next);
        let Some(key) = selection.current.clone() else {
            panic!("no directory")
        };
        assert_eq!(key.path, "aa");
        selection.toggle(key);
        assert_eq!(indices(&prefs.rows(&files, &selection)), [4, 0, 2, 1]);
        assert_eq!(selection.navigate(&[], Move::First), None);
    }
}
