//! The first five sources are office agents. Primary sources remain selectable
//! even when not installed. Optional sources appear when their directory exists.
//! Relative paths are resolved under the selected user's home directory.
//! Doubao Work supports profile directories up to two levels below its macOS
//! and Windows data locations, as well as manually associated skill folders.

use std::collections::HashMap;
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

#[derive(Debug, Clone, Default)]
pub struct Catalog {
    pub sources: Vec<Source>,
    pub entries: Vec<Entry>,
    pub warnings: Vec<String>,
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

/// Only inspect immediate, visible skill folders. Neither prompts nor skill bodies are read.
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
        if !default_dir.is_dir() {
            if let Some((_, dir)) = extra
                .iter()
                .find(|(n, dir)| n == name && home.join(dir).is_dir())
            {
                roots.push((name, home.join(dir)));
                continue;
            }
        }
        roots.push((name, default_dir));
    }
    for &(name, path) in OPTIONAL {
        let dir = home.join(path);
        if dir.is_dir() {
            roots.push((name, dir));
        }
    }
    roots.extend(
        extra
            .iter()
            .map(|(name, dir)| (name.as_str(), home.join(dir))),
    );

    let mut files = HashMap::new();
    for (name, dir) in roots {
        if catalog.sources.iter().any(|s| s.dir == dir) {
            continue;
        }
        let index = catalog.sources.len();
        catalog.sources.push(Source {
            name: name.to_owned(),
            dir: dir.clone(),
            count: 0,
        });
        let children = match fs::read_dir(&dir) {
            Ok(children) => children,
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => {
                catalog.warnings.push(format!("{}：{e}", dir.display()));
                continue;
            }
        };
        let mut paths = Vec::new();
        for child in children {
            match child {
                Ok(item) if !item.file_name().to_string_lossy().starts_with('.') => {
                    let file = item.path().join("SKILL.md");
                    if file.is_file() {
                        paths.push(file);
                    }
                }
                Ok(_) => {}
                Err(e) => catalog.warnings.push(format!("{}：{e}", dir.display())),
            }
        }
        paths.sort();
        for installed in paths {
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
