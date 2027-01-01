//! The first five sources are office agents. Primary sources remain selectable
//! even when not installed. Optional sources appear when their directory exists.
//! Relative paths are resolved under the selected user's home directory.
//! Doubao Work supports profile directories up to two levels below its macOS
//! and Windows data locations, as well as manually associated skill folders.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Source {
    pub name: String,
    pub dir: PathBuf,
    pub count: usize,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    /// (source index, path as installed), retaining aliases through symlinks.
    pub refs: Vec<(usize, PathBuf)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokenLink {
    pub source: usize,
    /// The link itself, either an installation directory or SKILL.md.
    pub path: PathBuf,
    /// Kept verbatim so a relative link can be checked again before changing it.
    pub target: PathBuf,
}

#[derive(Debug, Clone, Default)]
pub struct Catalog {
    pub sources: Vec<Source>,
    pub entries: Vec<Entry>,
    pub warnings: Vec<String>,
    pub broken: Vec<BrokenLink>,
    // Real manifests only. Bundled sources can be repair candidates without
    // becoming installations owned by the Agent that stores the bundle.
    candidates: HashMap<OsString, Vec<PathBuf>>,
}

impl Catalog {
    pub fn repair_candidates(&self, broken: &BrokenLink) -> Vec<PathBuf> {
        let link = &broken.path;
        if self
            .sources
            .get(broken.source)
            .is_some_and(|source| source.dir == *link)
        {
            return vec![]; // A skills root must never be replaced with one skill.
        }
        self.candidates_for_path(link)
    }

    /// Also supports a project selected outside the default workspaces.
    pub fn candidates_for_path(&self, link: &Path) -> Vec<PathBuf> {
        let file_only = link.file_name().is_some_and(|n| n == "SKILL.md");
        let dir = if file_only { link.parent() } else { Some(link) };
        let Some(name) = dir.and_then(Path::file_name) else {
            return vec![];
        };
        let mut paths = Vec::new();
        if let Some(files) = self.candidates.get(name) {
            for file in files {
                if let Ok(path) = file.canonicalize()
                    && path == *file
                    && path.is_file()
                    && path.file_name().is_some_and(|n| n == "SKILL.md")
                    && let Some(parent) = path.parent()
                    && parent.file_name() == Some(name)
                {
                    paths.push(if file_only { path } else { parent.to_owned() });
                }
            }
        }
        paths.sort();
        paths.dedup();
        paths
    }
}

const DOUBAO: &str = "豆包工作";
const PRIMARY: &[(&str, &str)] = &[
    ("千问办公", ".qwenworkcn/skills"),
    ("WorkBuddy", ".workbuddy/skills"),
    (DOUBAO, ".doubaowork/agent_mode/workspace/.user_skills"),
    ("QoderWork", ".qoderwork/skills"),
    ("QClaw", ".qclaw/skills"),
    ("Codex", ".codex/skills"),
    ("Qoder", ".qoder/skills"),
    ("Qoder CN", ".qoder-cn/skills"),
    ("Claude Code", ".claude/skills"),
    ("Cursor", ".cursor/skills"),
    ("TRAE", ".trae/skills"),
    ("CodeBuddy", ".codebuddy/skills"),
    ("Gemini CLI", ".gemini/skills"),
    ("GitHub Copilot", ".copilot/skills"),
    ("Windsurf", ".codeium/windsurf/skills"),
];
const OPTIONAL: &[(&str, &str)] = &[
    ("OpenCode", ".config/opencode/skills"),
    ("Kiro", ".kiro/skills"),
    ("共享目录", ".agents/skills"),
    ("共享目录 (XDG)", ".config/agents/skills"),
    ("Claude Code CLI", ".claude-code/skills"),
    ("AiderDesk", ".aider-desk/skills"),
    ("AionUi", ".aionui-config/skills"),
    ("CC Switch", ".cc-switch/skills"),
    ("Clawdbot", ".clawdbot/skills"),
    ("Cline", ".cline/skills"),
    ("Command Code", ".commandcode/skills"),
    ("Continue", ".continue/skills"),
    ("DWS", ".dws/skills"),
    ("Droid", ".factory/skills"),
    ("Hermes Agent", ".hermes/skills"),
    ("iFlow", ".iflow/skills"),
    ("Junie", ".junie/skills"),
    ("Kilo Code", ".kilocode/skills"),
    ("Kode", ".kode/skills"),
    ("MCPJam", ".mcpjam/skills"),
    ("Mux", ".mux/skills"),
    ("Neovate", ".neovate/skills"),
    ("OpenClaw", ".openclaw/skills"),
    ("AutoClaw", ".openclaw-autoclaw/skills"),
    ("OpenHands", ".openhands/skills"),
    ("Pochi", ".pochi/skills"),
    ("Qwen Code", ".qwen/skills"),
    ("Roo Code", ".roo/skills"),
    ("Skills Manager", ".skills-manager/skills"),
    ("Zencoder", ".zencoder/skills"),
    ("Crush", ".config/crush/skills"),
    ("Goose", ".config/goose/skills"),
    ("Antigravity", ".gemini/antigravity/skills"),
    ("Antigravity Config", ".gemini/config/skills"),
    ("Pi", ".pi/agent/skills"),
    ("Qwen CLI", ".qwen-code/skills"),
    ("Augment", ".augment/skills"),
    ("TRAE CN", ".trae-cn/skills"),
    ("Amp", ".config/amp/skills"),
    ("Lingma", ".lingma/skills"),
    ("Kimi CLI", ".kimi/skills"),
    ("Zed", ".config/zed/skills"),
    ("Warp", ".warp/skills"),
    ("Mistral Vibe", ".vibe/skills"),
    ("Tabnine", ".tabnine/skills"),
    ("OpenCode (legacy)", ".opencode/skills"),
];

fn doubao_dirs(home: &Path, suffix: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for root in [
        "Library/Application Support/DoubaoWork",
        "AppData/Local/DoubaoWork/User Data",
        "AppData/Roaming/DoubaoWork",
    ] {
        let mut profiles = vec![home.join(root)];
        for depth in 0..=2 {
            let mut next = Vec::new();
            for profile in profiles {
                let dir = profile.join(suffix);
                if dir.is_dir() {
                    found.push(dir);
                }
                if depth < 2
                    && let Ok(children) = fs::read_dir(profile)
                {
                    next.extend(
                        children
                            .flatten()
                            .filter(|d| d.file_type().is_ok_and(|t| t.is_dir()))
                            .map(|d| d.path()),
                    );
                }
            }
            profiles = next;
        }
    }
    found.sort();
    found
}

pub fn excluded(name: &str) -> bool {
    name.starts_with('.')
        || matches!(
            name,
            "cache"
                | "backup"
                | "backups"
                | "node_modules"
                | "target"
                | "dist"
                | "build"
                | "vendor"
                | "venv"
                | "__pycache__"
                | "Pods"
                | "Library"
        )
}

pub const WORKSPACES: &[&str] = &[
    "code",
    "Projects",
    "Developer",
    "workspace",
    "repos",
    "Documents/GitHub",
    "Documents/Projects",
    "src",
    "dev",
];

pub fn agent_paths() -> impl Iterator<Item = (&'static str, &'static str)> {
    PRIMARY
        .iter()
        .chain(OPTIONAL)
        .chain(&[
            ("GitHub Copilot", ".github/skills"),
            ("Windsurf", ".windsurf/skills"),
        ])
        .copied()
}

fn project_sources(parent: &Path, hidden: &str, roots: &mut Vec<(String, PathBuf)>) {
    for (agent, suffix) in agent_paths() {
        if suffix.split('/').next() == Some(hidden) {
            let skills = parent.join(suffix);
            if skills.is_dir() || skills.is_symlink() {
                roots.push((format!("项目 · {agent}"), skills))
            }
        }
    }
}

// Find roots in workspaces without following arbitrary project symlinks.
fn discover(
    dir: &Path,
    depth: usize,
    plugin: Option<&str>,
    roots: &mut Vec<(String, PathBuf)>,
    budget: &mut usize,
) {
    if depth == 0 || *budget == 0 {
        return;
    }
    *budget -= 1;
    let Ok(list) = fs::read_dir(dir) else { return };
    for item in list.flatten() {
        if *budget == 0 {
            break;
        }
        let name = item.file_name();
        let label = name.to_string_lossy();
        if label == "SKILL.md" && plugin.is_none() && item.path().is_file() {
            if let Some(parent) = dir.parent() {
                let label = parent.file_name().unwrap_or_default().to_string_lossy();
                roots.push((format!("本地仓库 · {label}"), parent.to_path_buf()));
            }
            continue;
        }
        let Ok(kind) = item.file_type() else { continue };
        if !kind.is_dir() && !kind.is_symlink() {
            continue;
        }
        let path = item.path();
        if label.starts_with('.') {
            if plugin.is_none() {
                project_sources(dir, &label, roots);
            }
            continue;
        }
        if label == "skills" {
            if let Some(name) = plugin {
                roots.push((name.to_owned(), path));
                continue;
            }
            if path.read_dir().is_ok_and(|mut items| {
                items.any(|e| e.is_ok_and(|x| x.path().join("SKILL.md").is_file()))
            }) {
                roots.push((
                    format!(
                        "本地仓库 · {}",
                        dir.file_name().unwrap_or_default().to_string_lossy()
                    ),
                    path.clone(),
                ));
            }
        }
        if kind.is_dir() && !excluded(&label) {
            discover(&path, depth - 1, plugin, roots, budget)
        }
    }
}

// Explicit trees may have several aliases to one folder. Only links that
// re-enter a current ancestor are cycles. Sibling aliases remain distinct.
fn links_to_ancestor(path: &Path, root: &Path) -> bool {
    let Ok(target) = path.canonicalize() else {
        return true;
    };
    path.ancestors()
        .skip(1)
        .take_while(|dir| dir.starts_with(root))
        .any(|dir| dir.canonicalize().is_ok_and(|p| p == target))
}

struct Installations<'a> {
    catalog: &'a mut Catalog,
    seen_broken: &'a mut HashSet<PathBuf>,
    root: &'a Path,
    paths: Vec<PathBuf>,
    budget: usize,
}

impl Installations<'_> {
    // Do not infer a dangling target from !exists(): that also covers EACCES
    // and symbolic-link loops. Never offer to mutate a link through an alias.
    fn link_target(&mut self, path: &Path, direct: bool) -> Option<fs::Metadata> {
        match fs::metadata(path) {
            Ok(meta) => return Some(meta),
            Err(e) if direct && e.kind() == ErrorKind::NotFound => match fs::read_link(path) {
                Ok(target) => {
                    if self.seen_broken.insert(path.to_owned()) {
                        self.catalog.broken.push(BrokenLink {
                            source: self.catalog.sources.len(),
                            path: path.to_owned(),
                            target,
                        });
                    }
                }
                Err(e) => self
                    .catalog
                    .warnings
                    .push(format!("{}：{e}", path.display())),
            },
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => self
                .catalog
                .warnings
                .push(format!("{}：{e}", path.display())),
        }
        None
    }

    fn manifest(&mut self, file: PathBuf, direct: bool, bundle: bool) -> bool {
        let meta = match file.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == ErrorKind::NotFound => return false,
            Err(e) => {
                self.catalog
                    .warnings
                    .push(format!("{}：{e}", file.display()));
                return true;
            }
        };
        if meta.is_symlink() {
            if !self.link_target(&file, direct).is_some_and(|m| m.is_file()) {
                return true;
            }
        } else if !meta.is_file() {
            return false;
        } else if direct
            && let Ok(canonical) = file.canonicalize()
            && let Some(name) = canonical.parent().and_then(Path::file_name)
        {
            self.catalog
                .candidates
                .entry(name.to_owned())
                .or_default()
                .push(canonical);
        }
        if !bundle {
            self.paths.push(file);
        }
        true
    }

    fn visit(&mut self, dir: &Path, depth: usize, direct: bool, bundle: bool) {
        if self.budget == 0 {
            return;
        }
        self.budget -= 1;
        let children = match fs::read_dir(dir) {
            Ok(children) => children,
            Err(e) if e.kind() == ErrorKind::NotFound && !dir.is_symlink() => return,
            Err(e) => {
                self.catalog
                    .warnings
                    .push(format!("{}：{e}", dir.display()));
                return;
            }
        };
        for child in children {
            let item = match child {
                Ok(it) => it,
                Err(e) => {
                    self.catalog
                        .warnings
                        .push(format!("{}：{e}", dir.display()));
                    continue;
                }
            };
            let name = item.file_name();
            let label = name.to_string_lossy();
            if label.starts_with('.') {
                continue;
            }
            let path = item.path();
            let Ok(kind) = item.file_type() else { continue };
            if kind.is_symlink() {
                if !self.link_target(&path, direct).is_some_and(|m| m.is_dir()) || bundle {
                    continue;
                }
            } else if !kind.is_dir() {
                continue;
            }
            let real = direct && kind.is_dir();
            if self.manifest(path.join("SKILL.md"), real, bundle) || excluded(&label) {
                continue;
            }
            if depth > 1 {
                if kind.is_symlink() && links_to_ancestor(&path, self.root) {
                    self.catalog
                        .warnings
                        .push(format!("循环链接 · {}", path.display()));
                    continue;
                }
                self.visit(&path, depth - 1, real, false);
            } else if real && dir == self.root && !bundle && self.budget > 0 {
                // One extra, fixed layout: <package>/skills/<name>/SKILL.md.
                // Never recursively walk a package or follow a linked skills tree.
                self.budget -= 1;
                let nested = path.join("skills");
                if nested.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                    self.visit(&nested, 1, true, true);
                }
            }
        }
    }
}

pub fn scan(home: &Path, extra: &[(String, PathBuf)]) -> Catalog {
    let mut catalog = Catalog::default();
    let home = match std::path::absolute(home) {
        Ok(p) => p,
        Err(e) => {
            catalog.warnings.push(format!("无法确定用户目录：{e}"));
            return catalog;
        }
    };
    let mut roots = Vec::new();
    for &(name, path) in PRIMARY {
        if name == DOUBAO {
            let profiles = doubao_dirs(&home, path);
            if !profiles.is_empty() {
                roots.extend(profiles.into_iter().map(|dir| (name, dir)));
                continue;
            }
        }
        let default_dir = home.join(path);
        if !default_dir.is_dir()
            && !default_dir.is_symlink()
            && let Some((_, dir)) = extra
                .iter()
                .find(|(n, dir)| n == name && home.join(dir).is_dir())
        {
            roots.push((name, home.join(dir)));
            continue;
        }
        roots.push((name, default_dir));
    }
    for &(name, path) in OPTIONAL {
        let dir = home.join(path);
        if dir.is_dir() || dir.is_symlink() {
            roots.push((name, dir));
        }
    }
    let mut discovered = vec![];
    let system = home.join(".codex/skills/.system");
    if system.is_dir() {
        discovered.push(("Codex 内置".into(), system));
    }
    for (name, folder) in [
        ("Codex 插件", ".codex/plugins/cache"),
        ("Claude 插件", ".claude/plugins/cache"),
    ] {
        let mut budget = 3000;
        discover(
            &home.join(folder),
            8,
            Some(name),
            &mut discovered,
            &mut budget,
        );
        if budget == 0 {
            catalog.warnings.push(format!("{name}目录数量达到上限"));
        }
    }
    let mut repositories = vec![];
    for folder in [
        "skills",
        ".skills",
        "agent-skills",
        "AgentSkills",
        ".config/skills",
    ] {
        let dir = home.join(folder);
        if dir.is_dir() {
            repositories.push((format!("本地仓库 · {folder}"), dir));
        }
    }
    let mut budget = 8000;
    for folder in WORKSPACES {
        discover(&home.join(folder), 7, None, &mut discovered, &mut budget);
    }
    if budget == 0 {
        catalog
            .warnings
            .push("项目目录数量达到上限，其他仓库可手动添加".into())
    }
    discovered.sort();
    discovered.dedup();
    // A known Agent owns its installation even when an overlapping custom
    // directory also finds it. Never deduplicate by resolved path here.
    let standard = roots.into_iter().map(|(name, dir)| (name, dir, false));
    let named = discovered
        .iter()
        .filter(|(n, _)| !n.starts_with("本地仓库 ·"))
        .map(|(name, dir)| (name.as_str(), dir.clone(), true));
    let manual = extra
        .iter()
        .map(|(name, dir)| (name.as_str(), home.join(dir), true));
    let repos = repositories
        .iter()
        .map(|(name, dir)| (name.as_str(), dir.clone(), true));
    let local = discovered
        .iter()
        .filter(|(n, _)| n.starts_with("本地仓库 ·"))
        .map(|(name, dir)| (name.as_str(), dir.clone(), false));
    let mut files = HashMap::new();
    let mut seen_roots = HashSet::new();
    let mut seen_installations = HashSet::new();
    let mut seen_broken = HashSet::new();
    for (name, dir, recursive) in standard
        .chain(named)
        .chain(manual)
        .chain(repos)
        .chain(local)
    {
        if !seen_roots.insert(dir.clone()) {
            continue;
        }
        let index = catalog.sources.len();
        let previous_broken = catalog.broken.len();
        let mut scan = Installations {
            root: &dir,
            catalog: &mut catalog,
            seen_broken: &mut seen_broken,
            paths: Vec::new(),
            budget: 12000,
        };
        let alias = dir
            .ancestors()
            .skip(1)
            .take_while(|p| p.starts_with(&home))
            .any(Path::is_symlink);
        let link = dir.is_symlink();
        let direct = !link && !alias;
        if (!link
            || scan
                .link_target(&dir, !alias)
                .is_some_and(|meta| meta.is_dir()))
            && (!recursive || !scan.manifest(dir.join("SKILL.md"), direct, false))
        {
            scan.visit(&dir, if recursive { 16 } else { 1 }, direct, false);
        }
        let mut paths = scan.paths;
        if scan.budget == 0 {
            catalog
                .warnings
                .push(format!("目录数量达到上限 · {}", dir.display()));
        }
        if name.starts_with("本地仓库 ·")
            && previous_broken == catalog.broken.len()
            && paths.iter().all(|p| seen_installations.contains(p))
        {
            continue;
        }
        catalog.sources.push(Source {
            name: name.to_owned(),
            dir,
            count: 0,
        });
        paths.sort();
        for installed in paths {
            if !seen_installations.insert(installed.clone()) {
                continue;
            }
            let path = match installed.canonicalize() {
                Ok(path) => path,
                Err(e) => {
                    catalog
                        .warnings
                        .push(format!("{}：{e}", installed.display()));
                    continue;
                }
            };
            let id = *files.entry(path.clone()).or_insert_with(|| {
                let name = path.parent().and_then(Path::file_name).unwrap_or_default();
                catalog.entries.push(Entry {
                    name: name.to_string_lossy().into_owned(),
                    path,
                    refs: Vec::new(),
                });
                catalog.entries.len() - 1
            });
            catalog.entries[id].refs.push((index, installed));
            catalog.sources[index].count += 1;
        }
    }
    catalog
        .broken
        .sort_by(|a, b| (a.source, &a.path).cmp(&(b.source, &b.path)));
    catalog
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(dir: &Path, name: &str) -> PathBuf {
        let folder = dir.join(name);
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("SKILL.md");
        fs::write(&file, "fixture").unwrap();
        file
    }

    #[test]
    fn scans_only_installations_and_preserves_independent_copies() {
        let home = tempfile::tempdir().unwrap();
        let codex = home.path().join(".codex/skills");
        skill(&codex, "repeat");
        skill(&codex, ".hidden");
        skill(&codex, "unrelated/subdir");
        skill(&home.path().join(".qwenworkcn/skills"), "repeat");
        let catalog = scan(home.path(), &[("alias".into(), codex)]);
        assert_eq!(catalog.entries.len(), 2);
        assert!(
            catalog
                .entries
                .iter()
                .all(|s| s.name == "repeat" && s.refs.len() == 1)
        );
        assert_ne!(catalog.entries[0].path, catalog.entries[1].path);
        assert!(
            catalog
                .sources
                .iter()
                .any(|s| s.name == "WorkBuddy" && s.count == 0)
        );
        assert!(catalog.warnings.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn deduplicates_a_shared_skill_but_retains_both_installation_paths() {
        let home = tempfile::tempdir().unwrap();
        let original = skill(&home.path().join(".agents/skills"), "shared");
        let alias = home.path().join(".workbuddy/skills/shortcut");
        fs::create_dir_all(alias.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(original.parent().unwrap(), &alias).unwrap();
        let catalog = scan(home.path(), &[]);
        assert_eq!(catalog.entries.len(), 1);
        let entry = &catalog.entries[0];
        assert_eq!(entry.name, "shared");
        assert_eq!(entry.path, original.canonicalize().unwrap());
        assert_eq!(entry.refs.len(), 2);
        let (i, path) = &entry.refs[0];
        assert_eq!(catalog.sources[*i].name, "WorkBuddy");
        assert_eq!(catalog.sources[*i].count, 1);
        assert_eq!(path, &alias.join("SKILL.md"));
        assert_eq!(entry.refs[1].1, original);
    }

    #[cfg(unix)]
    #[test]
    fn reports_actual_links_and_matches_only_real_same_named_manifests() -> std::io::Result<()> {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir()?;
        let home = temp.path();
        let root = home.join(".qoderwork/skills");
        let nested = skill(&root, "ljg-skills/skills/ljg-writes");
        let dir_link = root.join("ljg-writes");
        let target = Path::new("../old/ljg-writes");
        symlink(target, &dir_link)?;

        let file_link = home.join(".qoder-cn/skills/ljg-writes/SKILL.md");
        fs::create_dir_all(file_link.parent().unwrap())?;
        symlink("old.md", &file_link)?;
        skill(&root, "ljg-writes-v2");
        for folder in [
            ".skilldeck-backup-1-3",
            "node_modules",
            "cache",
            "dist",
            "backup",
        ] {
            skill(&root.join(folder), "skills/ljg-writes");
        }
        let outside = home.join("unrelated");
        skill(&outside, "skills/ljg-writes");
        symlink(&outside, root.join("link-to-package"))?;
        fs::create_dir(root.join("package"))?;
        symlink(outside.join("skills"), root.join("package/skills"))?;
        symlink("gone", root.join(".skilldeck-backup-1-4"))?;

        let c = scan(home, &[]);
        assert!(c.warnings.is_empty());
        assert_eq!(c.broken.len(), 2);
        assert_eq!(c.entries.len(), 1);
        assert_eq!(c.entries[0].name, "ljg-writes-v2");
        let dir = &c.broken[0];
        assert_eq!(dir.path, dir_link);
        assert_eq!(dir.target, target);
        assert_eq!(c.sources[dir.source].name, "QoderWork");
        assert_eq!(
            c.repair_candidates(dir),
            [nested.parent().unwrap().canonicalize()?]
        );
        let file = &c.broken[1];
        assert_eq!(file.path, file_link);
        assert_eq!(file.target, Path::new("old.md"));
        assert_eq!(c.sources[file.source].name, "Qoder CN");
        assert_eq!(c.repair_candidates(file), [nested.canonicalize()?]);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn preserves_ambiguous_repairs_and_deduplicates_overlapping_sources() -> std::io::Result<()> {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir()?;
        let home = temp.path();
        let root = home.join("skills");
        let nested = root.join("a/skills");
        fs::create_dir_all(&nested)?;
        symlink("missing", nested.join("demo"))?;
        let first = skill(&root, "b/skills/demo");
        let second = skill(&root, "c/skills/demo");
        symlink(first.parent().unwrap(), root.join("alias"))?;
        let c = scan(
            home,
            &[
                ("extra".into(), nested),
                ("single".into(), first.parent().unwrap().into()),
            ],
        );
        assert!(c.warnings.is_empty());
        assert_eq!(c.broken.len(), 1);
        assert_eq!(c.sources[c.broken[0].source].name, "extra");
        assert_eq!(
            c.repair_candidates(&c.broken[0]),
            [
                first.parent().unwrap().canonicalize()?,
                second.parent().unwrap().canonicalize()?,
            ]
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn loops_valid_links_and_links_through_aliases_are_not_cleanup_targets() -> std::io::Result<()>
    {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir()?;
        let root = temp.path().join(".codex/skills");
        fs::create_dir_all(&root)?;
        let outside = temp.path().join("outside");
        fs::create_dir(&outside)?;
        symlink("gone", outside.join("SKILL.md"))?;
        symlink(&outside, root.join("alias"))?;
        symlink("loop", root.join("loop"))?;
        fs::write(root.join("notes.txt"), "")?;
        symlink("notes.txt", root.join("shortcut"))?;
        fs::create_dir(root.join("group"))?;
        symlink(&outside, root.join("group/SKILL.md"))?;
        let c = scan(temp.path(), &[]);
        assert!(c.broken.is_empty());
        assert_eq!(c.warnings.len(), 1);
        assert!(c.warnings[0].contains("loop"));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn dangling_agent_root_is_reported_but_never_matched_to_a_single_skill() -> std::io::Result<()>
    {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir()?;
        let home = temp.path();
        skill(&home.join(".codex/skills"), "skills");
        for agent in [".qoder", ".kiro", "code/project/.github"] {
            let dir = home.join(agent);
            fs::create_dir_all(&dir)?;
            symlink("old-skills", dir.join("skills"))?;
        }
        let c = scan(home, &[]);
        assert!(c.warnings.is_empty());
        assert_eq!(c.broken.len(), 3);
        for link in &c.broken {
            assert_eq!(link.path, c.sources[link.source].dir);
            assert!(c.repair_candidates(link).is_empty());
        }
        Ok(())
    }

    #[test]
    fn manual_doubao_folder_replaces_the_pending_source() {
        let home = tempfile::tempdir().unwrap();
        let custom = home.path().join("技能");
        skill(&custom, "slides");
        let catalog = scan(home.path(), &[(DOUBAO.to_owned(), custom.clone())]);
        let mut found = catalog.sources.iter().filter(|s| s.name == DOUBAO);
        let source = found.next().unwrap();
        assert_eq!(source.dir, custom);
        assert_eq!(source.count, 1);
        assert!(found.next().is_none());
    }

    #[test]
    fn finds_doubao_profiles_on_both_platforms() {
        for profile in [
            "Library/Application Support/DoubaoWork/profiles/p1",
            "AppData/Local/DoubaoWork/User Data/p2",
            "AppData/Roaming/DoubaoWork",
        ] {
            let home = tempfile::tempdir().unwrap();
            let dir = home
                .path()
                .join(profile)
                .join(".doubaowork/agent_mode/workspace/.user_skills");
            skill(&dir, "slides");
            let catalog = scan(home.path(), &[]);
            assert_eq!(catalog.entries.len(), 1);
            assert_eq!(catalog.sources[catalog.entries[0].refs[0].0].name, DOUBAO);
        }
    }
}

#[cfg(all(test, unix))]
mod coverage {
    use super::*;
    use std::os::unix::fs::symlink;
    #[test]
    fn deep_tree_alias_cycle_and_overlaps() -> std::io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let home = tmp.path();
        let tree = home.join("collection");
        let group = tree.join("one/two/three/four/five/six");
        let skill = group.join("paper");
        fs::create_dir_all(&skill)?;
        fs::write(skill.join("SKILL.md"), "demo")?;
        symlink(&group, tree.join("other"))?;
        symlink(&tree, tree.join("cycle"))?;
        let single = scan(home, &[("single".into(), skill.clone())]);
        assert_eq!(single.entries.len(), 1);
        let c = scan(home, &[("extra".into(), tree), ("overlap".into(), skill)]);
        assert_eq!(c.entries.len(), 1);
        assert_eq!(c.entries[0].refs.len(), 2);
        assert_eq!(c.warnings.len(), 1);
        assert!(c.warnings[0].contains("cycle"));
        Ok(())
    }
    #[test]
    fn plugin_and_project_root_share_a_skill() -> std::io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let home = tmp.path();
        let plugins = home.join(".claude/plugins/cache/maker/pkg/v3/skills");
        fs::create_dir_all(plugins.join("demo"))?;
        fs::write(plugins.join("demo/SKILL.md"), "")?;
        let project = home.join("Projects/library/.github");
        fs::create_dir_all(&project)?;
        symlink(&plugins, project.join("skills"))?;
        let c = scan(home, &[]);
        assert_eq!(c.entries.len(), 1);
        assert_eq!(c.entries[0].refs.len(), 2);
        assert!(
            c.sources
                .iter()
                .any(|s| s.name == "项目 · GitHub Copilot" && s.count == 1)
        );
        Ok(())
    }
}
