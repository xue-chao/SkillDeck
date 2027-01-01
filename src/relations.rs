//! Static references in skill manifests. Only resolve against the scanned catalog.
use crate::catalog::Catalog;
use std::{
    collections::HashMap,
    fs::File,
    io::Read,
    path::{Component, Path, PathBuf},
};

#[derive(Default)]
pub struct Relations {
    pub outgoing: Vec<Vec<usize>>,
    pub incoming: Vec<Vec<usize>>,
}

const MAX_BYTES: u64 = 256 * 1024;

fn normalized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

// A name may refer to multiple physical copies. Never choose one by scan order.
fn register(names: &mut HashMap<String, Option<usize>>, name: &str, id: usize) {
    names
        .entry(name.to_owned())
        .and_modify(|old| {
            if *old != Some(id) {
                *old = None;
            }
        })
        .or_insert(Some(id));
}

fn declared_name(text: &str) -> Option<&str> {
    let mut lines = text.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    lines
        .take_while(|l| l.trim() != "---")
        .find_map(|l| l.strip_prefix("name:"))
        .map(|s| s.trim().trim_matches(['"', '\'']))
        .filter(|s| !s.is_empty())
}

fn mentions(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices('$').filter_map(move |(at, _)| {
        if text[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || "_$\\".contains(c)) {
            return None;
        }
        let suffix = &text[at + 1..];
        let end = suffix
            .find(|c: char| !c.is_ascii_alphanumeric() && !"-_.".contains(c))
            .unwrap_or(suffix.len());
        let name = suffix[..end].trim_end_matches('.');
        if suffix[end..].starts_with(['/', '\\', '='])
            || !name.contains(|c: char| c.is_ascii_lowercase())
        {
            return None;
        }
        Some(name)
    })
}

fn manifest_paths(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices("/SKILL.md")
        .filter_map(move |(at, suffix)| {
            let end = at + suffix.len();
            if text[end..].starts_with(|c: char| c.is_ascii_alphanumeric() || "/_-".contains(c))
                || text[end..].starts_with('.')
                    && text[end + 1..].starts_with(|c: char| c.is_ascii_alphanumeric())
            {
                return None;
            }
            let head = &text[..at];
            let start = head
                .rfind(|c: char| c.is_whitespace() || "(\"'`<[{".contains(c))
                .map_or(0, |i| i + head[i..].chars().next().unwrap().len_utf8());
            let path = &text[start..end];
            (!path.contains("://") && !path.contains('$')).then_some(path)
        })
}

// Backtick-delimited /skill commands are distinct from arbitrary paths.
// A sibling resource reference is also an explicit link to its owning skill.
fn commands(text: &str) -> impl Iterator<Item = &str> {
    text.split('\n')
        .flat_map(|line| line.split('`').skip(1).step_by(2))
        .filter_map(|code| code.strip_prefix('/')?.split_whitespace().next())
        .filter(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_alphanumeric() || "-_.".contains(c))
        })
}
fn sibling_resources(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || "`(<>[]'\"".contains(c))
        .filter_map(|s| s.strip_prefix("../")?.split_once('/'))
        .filter(|(dir, rest)| {
            !dir.is_empty()
                && *dir != ".."
                && (rest.starts_with("references/")
                    || rest.starts_with("scripts/")
                    || rest.starts_with("assets/"))
        })
        .map(|(dir, _)| dir)
}

pub fn index(cat: &Catalog) -> Relations {
    let n = cat.entries.len();
    let mut graph = Relations {
        incoming: vec![Vec::new(); n],
        outgoing: vec![Vec::new(); n],
    };
    let mut names = HashMap::new();
    let mut paths = HashMap::new();
    for (id, entry) in cat.entries.iter().enumerate() {
        register(&mut names, &entry.name, id);
        paths.insert(normalized(&entry.path), id);
        for (_, alias) in &entry.refs {
            paths.insert(normalized(alias), id);
            if let Some(name) = alias
                .parent()
                .and_then(Path::file_name)
                .and_then(|s| s.to_str())
            {
                register(&mut names, name, id);
            }
        }
    }
    let home = std::env::var_os("SKILLDECK_HOME")
        .map(PathBuf::from)
        .or_else(dirs::home_dir);
    let mut pending = vec![Vec::new(); n];
    let mut bytes = Vec::new();
    for (id, entry) in cat.entries.iter().enumerate() {
        bytes.clear();
        let Ok(file) = File::open(&entry.path) else {
            continue;
        };
        if file.take(MAX_BYTES).read_to_end(&mut bytes).is_err() {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        if let Some(name) = declared_name(&text) {
            register(&mut names, name, id);
        }
        pending[id].extend(mentions(&text).chain(commands(&text)).map(str::to_owned));
        let Some(dir) = entry.path.parent() else {
            continue;
        };
        for sibling in sibling_resources(&text) {
            if let Some(parent) = dir.parent()
                && let Some(&target) = paths.get(&parent.join(sibling).join("SKILL.md"))
            {
                graph.outgoing[id].push(target);
            }
        }
        for path in manifest_paths(&text) {
            let resolved = if let Some(rel) = path.strip_prefix("~/") {
                let Some(home) = &home else { continue };
                home.join(rel)
            } else {
                dir.join(path)
            };
            if let Some(&target) = paths.get(&normalized(&resolved)) {
                graph.outgoing[id].push(target);
            }
        }
    }
    for (id, edges) in graph.outgoing.iter_mut().enumerate() {
        edges.extend(
            pending[id]
                .iter()
                .filter_map(|name| names.get(name).copied().flatten()),
        );
        edges.retain(|&target| target != id);
        edges.sort_unstable();
        edges.dedup();
        for &target in edges.iter() {
            graph.incoming[target].push(id);
        }
    }
    graph
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Entry;
    use std::fs;

    #[test]
    fn resolves_references_by_path_and_unique_names_only() -> std::io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let mut cat = Catalog::default();
        let absolute = tmp.path().join("b/copy/SKILL.md");
        for (dir, content) in [
            (
                "a/main",
                "[read](../copy/SKILL.md#more) $reader $reader. $copy $main plain [$alias]"
                    .to_owned(),
            ),
            ("a/copy", format!("$main and `{}`", absolute.display())),
            (
                "b/copy",
                "plain $plain/dir \\$plain $copy-other https://example.test/a/main/SKILL.md".into(),
            ),
            (
                "a/tool",
                "---\nname: reader\n---\n[again](../tool/SKILL.md)".into(),
            ),
            (
                "a/plain",
                "`/reader` `/copy` `../main/references/guide.md`".into(),
            ),
            ("b/real", "no edges".into()),
        ] {
            let folder = tmp.path().join(dir);
            fs::create_dir_all(&folder)?;
            let path = folder.join("SKILL.md");
            fs::write(&path, content)?;
            cat.entries.push(Entry {
                name: folder.file_name().unwrap().to_string_lossy().into_owned(),
                path,
                refs: vec![],
            });
        }
        cat.entries[5]
            .refs
            .push((0, tmp.path().join("a/alias/SKILL.md")));
        let g = index(&cat);
        assert_eq!(g.outgoing[0], [1, 3, 5]);
        assert_eq!(g.incoming[0], [1, 4]);
        assert_eq!(g.outgoing[1], [0, 2]);
        assert_eq!(g.incoming[2], [1]);
        assert_eq!(g.outgoing[4], [0, 3]);
        assert!(g.outgoing[2].is_empty());
        assert!(g.incoming[4].is_empty());
        Ok(())
    }
}
