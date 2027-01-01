//! Read-only preview. Only explicit Agent paths can become cleanup candidates.
use skilldeck::catalog::{WORKSPACES, agent_paths, excluded};
use std::{
    fs,
    io::{self, ErrorKind},
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug, Eq, PartialEq, Default)]
pub struct Report {
    pub items: Vec<Trace>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Trace {
    pub path: PathBuf,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Link,
    Rule,
    Config,
    Protected,
}

#[derive(Clone, Copy)]
enum Pattern {
    File(Kind),
    Rules(&'static str),
    Skills,
}

fn artifacts(agent: &str) -> &'static [(&'static str, Pattern)] {
    use Kind::*;
    use Pattern::*;
    match agent {
        "Cursor" => &[
            (".cursorrules", File(Rule)),
            (".cursor/rules", Rules("mdc")),
            (".cursor/settings.json", File(Config)),
        ],
        "Claude Code" => &[
            ("CLAUDE.md", File(Rule)),
            ("CLAUDE.local.md", File(Rule)),
            (".claude/CLAUDE.md", File(Rule)),
            (".claude/rules", Rules("md")),
            (".claude/settings.json", File(Config)),
            (".claude/settings.local.json", File(Config)),
        ],
        "Codex" => &[
            ("AGENTS.md", File(Protected)),
            ("AGENTS.override.md", File(Protected)),
            (".codex/config.toml", File(Config)),
            (".codex/rules", Rules("rules")),
        ],
        "GitHub Copilot" => &[(".github/copilot-instructions.md", File(Rule))],
        "Gemini CLI" => &[
            ("GEMINI.md", File(Rule)),
            (".gemini/settings.json", File(Config)),
        ],
        "Windsurf" => &[
            (".windsurfrules", File(Rule)),
            (".windsurf/rules", Rules("md")),
        ],
        "Qoder" => &[(".qoder/rules", Rules("md"))],
        "Qoder CN" => &[(".qoder-cn/rules", Rules("md"))],
        "TRAE" => &[(".trae/rules", Rules("md"))],
        "TRAE CN" => &[(".trae-cn/rules", Rules("md"))],
        "Kiro" => &[(".kiro/steering", Rules("md"))],
        "Cline" => &[(".clinerules", Rules("md"))],
        "Roo Code" => &[(".roo/rules", Rules("md"))],
        "Continue" => &[(".continue/rules", Rules("md"))],
        "Qwen Code" => &[("QWEN.md", File(Rule))],
        _ => &[],
    }
}

fn real_dir(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Junctions can be directories without being symbolic links.
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    meta.is_dir()
}

fn check_root(home: &Path, root: &Path) -> io::Result<()> {
    if !root.is_absolute() || root.components().any(|c| c == Component::ParentDir) {
        return Err(io::Error::other("无效的项目路径"));
    }
    let mut path = PathBuf::new();
    for part in root.components() {
        path.push(part);
        if let Component::Normal(name) = part {
            let label = name.to_string_lossy();
            if (!home.starts_with(&path) && excluded(&label))
                || !real_dir(&fs::symlink_metadata(&path)?)
            {
                return Err(io::Error::other("跳过链接或受保护的目录"));
            }
        }
    }
    Ok(())
}

pub fn scan(home: &Path, agent: &str, selected: Option<&Path>) -> Report {
    let mut report = Report::default();
    let mut patterns: Vec<_> = agent_paths()
        .filter(|(name, _)| *name == agent)
        .map(|(_, dir)| (dir, Pattern::Skills))
        .collect();
    if patterns.is_empty() || agent.starts_with("共享目录") {
        report.warnings.push("请选择独立的 Agent".into());
        return report;
    }
    patterns.extend_from_slice(artifacts(agent));
    let mut budget = 8000;
    let roots = match selected {
        Some(dir) => vec![dir.to_owned()],
        None => WORKSPACES.iter().map(|dir| home.join(dir)).collect(),
    };
    for root in roots {
        if let Err(e) = check_root(home, &root) {
            if selected.is_some() || e.kind() != ErrorKind::NotFound {
                report.warnings.push(format!("{}：{e}", root.display()));
            }
            continue;
        }
        if selected.is_some() {
            let repo =
                fs::symlink_metadata(root.join(".git")).is_ok_and(|m| real_dir(&m) || m.is_file());
            if !repo
                || home.starts_with(&root)
                || root.parent().is_none()
                || root
                    .canonicalize()
                    .is_ok_and(|r| home.canonicalize().is_ok_and(|h| h.starts_with(r)))
            {
                report
                    .warnings
                    .push("请选择包含 .git 的项目根目录，不能选择主目录或其上级目录".into());
                continue;
            }
        }
        report.walk(&root, &patterns, 7, &mut budget);
    }
    if budget == 0 {
        report
            .warnings
            .push("项目目录数量达到上限，请单独选择项目查找".into());
    }
    report.items.sort_by(|a, b| a.path.cmp(&b.path));
    report.items.dedup();
    report
}

impl Report {
    fn walk(&mut self, dir: &Path, patterns: &[(&str, Pattern)], depth: usize, budget: &mut usize) {
        if *budget == 0 {
            return;
        }
        *budget -= 1;
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) => {
                self.warnings.push(format!("{}：{e}", dir.display()));
                return;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    self.warnings.push(format!("{}：{e}", dir.display()));
                    continue;
                }
            };
            let name = entry.file_name();
            let label = name.to_string_lossy();
            for &(relative, pattern) in patterns {
                if relative.split('/').next() == Some(&label)
                    && let Err(e) = self.inspect(dir, relative, pattern)
                    && e.kind() != ErrorKind::NotFound
                {
                    self.warnings
                        .push(format!("{}：{e}", dir.join(relative).display()));
                }
            }
            if depth > 1
                && *budget > 0
                && !excluded(&label)
                && entry.file_type().is_ok_and(|t| t.is_dir())
                && entry.metadata().is_ok_and(|m| real_dir(&m))
            {
                self.walk(&entry.path(), patterns, depth - 1, budget);
            }
        }
    }

    fn inspect(&mut self, dir: &Path, relative: &str, pattern: Pattern) -> io::Result<()> {
        let path = dir.join(relative);
        let mut prefix = dir.to_path_buf();
        for part in Path::new(relative).parent().unwrap().components() {
            prefix.push(part);
            if !real_dir(&fs::symlink_metadata(&prefix)?) {
                return Ok(());
            }
        }
        let meta = fs::symlink_metadata(&path)?;
        if meta.is_symlink() {
            let kind = match pattern {
                Pattern::Skills => Kind::Link,
                _ => Kind::Protected,
            };
            self.items.push(Trace { path, kind });
        } else if let Pattern::File(kind) = pattern {
            if meta.is_file() {
                self.items.push(Trace { path, kind });
            }
        } else if real_dir(&meta) {
            for entry in fs::read_dir(path)? {
                let entry = entry?;
                let name = entry.file_name();
                let label = name.to_string_lossy();
                if excluded(&label)
                    || label.split(['.', '-', '_']).any(|word| {
                        matches!(
                            word.to_ascii_lowercase().as_str(),
                            "auth" | "secret" | "secrets" | "credentials" | "token" | "tokens"
                        )
                    })
                {
                    continue;
                }
                let path = entry.path();
                let ty = entry.file_type()?;
                match pattern {
                    Pattern::Skills if ty.is_symlink() => {
                        self.items.push(Trace {
                            path,
                            kind: Kind::Link,
                        });
                    }
                    Pattern::Skills if ty.is_dir() && real_dir(&entry.metadata()?) => {
                        let path = path.join("SKILL.md");
                        if path.is_symlink() {
                            self.items.push(Trace {
                                path,
                                kind: Kind::Link,
                            });
                        }
                    }
                    Pattern::Rules(ext)
                        if path.extension().is_some_and(|x| x == ext)
                            && (ty.is_file() || ty.is_symlink()) =>
                    {
                        let kind = if ty.is_file() {
                            Kind::Rule
                        } else {
                            Kind::Protected
                        };
                        self.items.push(Trace { path, kind });
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(root: &Path, relative: &str) -> PathBuf {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "unchanged").unwrap();
        path
    }

    #[test]
    fn default_workspaces_match_only_the_selected_agent_and_known_files() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let repo = home.join("code/project");
        let rule = put(&repo, ".cursor/rules/tests.mdc");
        let config = put(&repo, ".cursor/settings.json");
        let legacy = put(&home, "Documents/GitHub/tools/.cursorrules");
        for name in [
            "src/main.rs",
            ".git/.cursorrules",
            "node_modules/lib/.cursorrules",
            "target/.cursorrules",
            ".cursor/rules/secrets.mdc",
            ".cursor/rules/demo.js",
            ".cursor/credentials.json",
            ".cursor/other.json",
            ".cursor/skills/init/SKILL.md",
            ".claude/settings.json",
            "CLAUDE.md",
            ".github/workflows/test.yml",
        ] {
            put(&repo, name);
        }
        put(&home, ".cursor/settings.json");
        let report = scan(&home, "Cursor", None);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(
            report.items,
            [
                Trace {
                    path: legacy,
                    kind: Kind::Rule
                },
                Trace {
                    path: rule,
                    kind: Kind::Rule
                },
                Trace {
                    path: config,
                    kind: Kind::Config
                },
            ]
        );
        assert!(scan(&home, "../Cursor", None).items.is_empty());
        assert!(scan(&home, "共享目录", None).items.is_empty());
    }

    #[test]
    fn external_worktree_requires_git_and_keeps_shared_instructions_protected() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let home = base.join("home");
        let project = base.join("external");
        put(&home, ".git");
        put(&home, ".codex/config.toml");
        let config = put(&project, ".codex/config.toml");
        let rule = put(&project, ".codex/rules/tools.rules");
        let shared = put(&project, "AGENTS.md");
        put(&project, ".codex/auth.json");
        put(&project, ".codex/credentials.json");
        put(&project, ".codex/rules/not-a-rule.md");
        assert!(scan(&home, "Codex", Some(&home)).items.is_empty());
        assert!(scan(&home, "Codex", Some(&project)).items.is_empty());
        put(&project, ".git");
        let report = scan(&home, "Codex", Some(&project));
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(
            report.items,
            [
                Trace {
                    path: config,
                    kind: Kind::Config
                },
                Trace {
                    path: rule,
                    kind: Kind::Rule
                },
                Trace {
                    path: shared,
                    kind: Kind::Protected
                },
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn whole_skills_alias_is_removable_but_its_children_and_linked_config_are_not() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let root = home.join("Projects/tool/.cursor");
        fs::create_dir_all(&root).unwrap();
        let shared = home.join("shared");
        fs::create_dir(&shared).unwrap();
        symlink("missing", shared.join("child")).unwrap();
        let config = root.join("settings.json");
        let skills = root.join("skills");
        symlink("missing", &config).unwrap();
        symlink(&shared, &skills).unwrap();
        let report = scan(&home, "Cursor", None);
        assert_eq!(
            report.items,
            [
                Trace {
                    path: config,
                    kind: Kind::Protected
                },
                Trace {
                    path: skills,
                    kind: Kind::Link
                },
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn finds_live_and_dangling_links_without_descending_into_linked_directories() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().canonicalize().unwrap();
        let repo = home.join("code/project");
        let skills = repo.join(".claude/skills");
        fs::create_dir_all(skills.join("manifest")).unwrap();
        let target = put(&home, "outside/SKILL.md");
        let instructions = put(&home, "outside/CLAUDE.md");
        put(&home, "outside/settings.json");
        fs::create_dir(home.join("outside/.git")).unwrap();
        symlink(home.join("outside"), repo.join("nested")).unwrap();
        symlink(home.join("outside"), home.join("code/.claude")).unwrap();
        symlink(&instructions, repo.join("CLAUDE.md")).unwrap();
        symlink(home.join("outside"), skills.join("live")).unwrap();
        symlink("missing", skills.join("broken")).unwrap();
        symlink(&target, skills.join("manifest/SKILL.md")).unwrap();
        symlink(&target, skills.join(".skilldeck-backup-1-2")).unwrap();
        let report = scan(&home, "Claude Code", None);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(
            report.items,
            [
                Trace {
                    path: skills.join("broken"),
                    kind: Kind::Link
                },
                Trace {
                    path: skills.join("live"),
                    kind: Kind::Link
                },
                Trace {
                    path: skills.join("manifest/SKILL.md"),
                    kind: Kind::Link
                },
                Trace {
                    path: repo.join("CLAUDE.md"),
                    kind: Kind::Protected
                },
            ]
        );
        assert!(
            scan(&home, "Claude Code", Some(&repo.join("nested")))
                .items
                .is_empty()
        );
        assert_eq!(
            fs::read_link(skills.join("broken")).unwrap(),
            Path::new("missing")
        );
        assert_eq!(fs::read_to_string(target).unwrap(), "unchanged");
    }
}
