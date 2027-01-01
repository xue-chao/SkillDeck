use super::*;
use crate::project_traces::{self, Kind};
use manage::Snapshot;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Cleanup {
    pub(super) agent: Option<String>,
    folder: Option<PathBuf>,
    rows: Vec<Item>,
    warnings: Vec<String>,
    candidates: Vec<PathBuf>,
    current: usize,
    outcome: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Item {
    owner: String,
    path: PathBuf,
    target: Option<PathBuf>,
    broken: bool,
    project: bool,
    kind: Kind,
}

pub(super) struct Edit {
    original: Snapshot,
    replacement: Option<Snapshot>,
    broken: bool,
}

impl Edit {
    fn from_item(item: &Item, replacement: Option<&Path>) -> Result<Self> {
        ensure!(item.kind != Kind::Protected, "此路径仅供查看");
        let original = Snapshot::capture(&item.path)?;
        ensure!(
            original.link == item.target && (item.kind == Kind::Link) == original.link.is_some(),
            "对象已改变，请重新扫描"
        );
        ensure!(
            item.kind == Kind::Link || item.path.symlink_metadata()?.is_file(),
            "配置或规则已经不是普通文件"
        );
        let replacement = replacement.map(Snapshot::capture).transpose()?;
        let edit = Self {
            original,
            replacement,
            broken: item.broken,
        };
        edit.validate()?;
        Ok(edit)
    }

    fn validate(&self) -> Result<()> {
        let path = &self.original.path;
        ensure!(
            Snapshot::capture(path)? == self.original,
            "预览后路径已改变，请重新扫描"
        );
        if self.original.link.is_some() {
            ensure!(
                path.try_exists()? != self.broken,
                "链接状态已改变，请重新扫描"
            );
        }
        if let Some(to) = &self.replacement {
            ensure!(
                self.broken && to.link.is_none() && *to == Snapshot::capture(&to.path)?,
                "修复目标已改变"
            );
            let manifest = if to.path.is_dir() {
                to.path.join("SKILL.md")
            } else {
                to.path.clone()
            };
            ensure!(
                manifest.symlink_metadata()?.is_file()
                    && manifest.file_name().is_some_and(|n| n == "SKILL.md"),
                "候选技能不可用"
            );
        }
        Ok(())
    }
}

pub(super) fn readonly(name: &str) -> bool {
    name.starts_with("Codex 插件")
        || name.starts_with("Claude 插件")
        || name == "Codex 内置"
        || name.starts_with("本地仓库 ·")
}

fn alias_above(path: &Path) -> bool {
    path.ancestors()
        .skip(1)
        .take_while(|p| p.components().count() > 2)
        .any(Path::is_symlink)
}

fn removable_directory(path: &Path, source: &catalog::Source) -> bool {
    let Some(dir) = path.parent() else {
        return false;
    };
    let no_git = matches!(
        dir.join(".git").symlink_metadata(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound
    );
    dir != source.dir
        && dir.starts_with(&source.dir)
        && !alias_above(dir)
        && !dir.is_symlink()
        && no_git
}

fn skill_link(path: &Path) -> Option<&Path> {
    let dir = path.parent()?;
    if dir.is_symlink() {
        Some(dir)
    } else if path.is_symlink() {
        Some(path)
    } else {
        None
    }
}

fn owner(source: &str) -> &str {
    source.strip_prefix("项目 · ").unwrap_or(source)
}

pub(super) fn agent_name(source: &str) -> Option<&str> {
    let label = owner(source);
    catalog::agent_paths()
        .any(|(a, _)| a == label && !a.starts_with("共享目录"))
        .then_some(label)
}

impl Item {
    fn label(&self) -> &'static str {
        match self.kind {
            Kind::Protected => "仅查看",
            Kind::Rule => "专属规则",
            Kind::Config => "专属配置",
            Kind::Link if self.broken => "失效链接",
            Kind::Link => "软链接",
        }
    }
    fn matches(&self, q: &str) -> bool {
        q.is_empty()
            || self.owner.to_lowercase().contains(q)
            || self.path.to_string_lossy().to_lowercase().contains(q)
            || self
                .target
                .as_ref()
                .is_some_and(|p| p.to_string_lossy().to_lowercase().contains(q))
    }
    fn tab(&self, n: usize) -> bool {
        match n {
            0 => self.broken,
            1 => self.target.is_some(),
            2 => self.project,
            _ => false,
        }
    }
}

fn collect(
    cat: &Catalog,
    home: &Path,
    agent: Option<&str>,
    folder: Option<&Path>,
) -> (Vec<Item>, Vec<String>) {
    let mut rows = BTreeMap::new();
    let mut warnings = Vec::new();
    let mut add_link = |idx: usize, path: &Path, broken: bool| {
        let src = &cat.sources[idx];
        if agent.is_some_and(|a| a != owner(&src.name)) || folder.is_some() {
            return;
        }
        let Ok(target) = fs::read_link(path) else {
            return;
        };
        let ro = readonly(&src.name)
            || alias_above(path)
            || (path == src.dir
                && !catalog::agent_paths()
                    .any(|(a, d)| a == owner(&src.name) && path.ends_with(d)));
        rows.entry(path.to_owned()).or_insert_with(|| Item {
            owner: owner(&src.name).into(),
            path: path.to_owned(),
            target: Some(target),
            broken,
            project: src.name.starts_with("项目 · "),
            kind: if ro { Kind::Protected } else { Kind::Link },
        });
    };
    for (idx, s) in cat.sources.iter().enumerate() {
        if folder.is_some()
            || agent.is_some_and(|a| a != owner(&s.name))
            || agent_name(&s.name).is_none()
        {
            continue;
        }
        if s.dir.is_symlink() {
            if let Ok(exists) = s.dir.try_exists() {
                add_link(idx, &s.dir, !exists);
            }
        } else if catalog::agent_paths().any(|(a, d)| a == owner(&s.name) && s.dir.ends_with(d))
            && !alias_above(&s.dir)
            && let Ok(list) = fs::read_dir(&s.dir)
        {
            // An installed directory link can still exist after its manifest is removed.
            for child in list.flatten() {
                if child.file_type().is_ok_and(|t| t.is_symlink())
                    && !child.file_name().to_string_lossy().starts_with('.')
                    && child.path().is_dir()
                {
                    add_link(idx, &child.path(), false);
                }
            }
        }
    }
    for e in &cat.entries {
        for (idx, path) in &e.refs {
            if let Some(link) = skill_link(path) {
                add_link(*idx, link, false);
            }
        }
    }
    for b in &cat.broken {
        add_link(b.source, &b.path, true);
    }
    if let Some(agent) = agent {
        let report = project_traces::scan(home, agent, folder);
        warnings = report.warnings;
        for t in report.items {
            let target = fs::read_link(&t.path).ok();
            let broken = target.is_some() && matches!(t.path.try_exists(), Ok(false));
            let kind = if alias_above(&t.path) {
                Kind::Protected
            } else {
                t.kind
            };
            rows.entry(t.path.clone())
                .and_modify(|r| {
                    r.project = true;
                    if kind == Kind::Protected {
                        r.kind = Kind::Protected;
                    }
                })
                .or_insert(Item {
                    owner: agent.to_string(),
                    path: t.path,
                    target,
                    broken,
                    project: true,
                    kind,
                });
        }
    }
    let mut out: Vec<_> = rows.into_values().collect();
    out.sort_by(|a, b| (!a.broken, &a.owner, &a.path).cmp(&(!b.broken, &b.owner, &b.path)));
    (out, warnings)
}

impl Desktop {
    pub(super) fn refresh_cleanup(&mut self) {
        let c = &mut self.cleanup;
        (c.rows, c.warnings) = collect(
            &self.cat,
            &self.home,
            c.agent.as_deref(),
            c.folder.as_deref(),
        );
        c.candidates.clear();
        c.outcome.clear();
    }

    pub(super) fn cleanup_title(&self) -> String {
        self.cleanup
            .agent
            .as_ref()
            .map_or_else(|| "链接与清理".into(), |agent| format!("{agent} 清理"))
    }

    pub(super) fn enter_cleanup(&mut self, ui: &AppWindow, agent: Option<String>) {
        let folder = if self.view == View::Cleanup && agent.is_some() {
            self.cleanup.folder.take()
        } else {
            None
        };
        self.view = View::Cleanup;
        self.cleanup = Cleanup {
            agent,
            folder,
            ..Default::default()
        };
        self.agent = None;
        self.pending = None;
        close(ui);
        self.reset(ui);
        self.refresh_cleanup();
        if self.cleanup.agent.is_some() {
            self.tab = if self.cleanup.folder.is_none()
                && self.cleanup.rows.iter().any(|r| r.target.is_some())
            {
                1
            } else {
                2
            };
        }
    }

    pub(super) fn cleanup_list(
        &self,
        ui: &AppWindow,
        q: &str,
    ) -> (Vec<SharedString>, Vec<SkillRow>) {
        let mut counts = [0; 3];
        let mut rows = Vec::new();
        let mut eligible = 0;
        for (id, item) in self.cleanup.rows.iter().enumerate() {
            if !item.matches(q) {
                continue;
            }
            for (n, c) in counts.iter_mut().enumerate() {
                *c += usize::from(item.tab(n));
            }
            if !item.tab(self.tab) {
                continue;
            }
            let active = item.kind != Kind::Protected;
            eligible += usize::from(active);
            let path = self.path_label(&item.path);
            let target = item.target.as_ref().map(|p| self.path_label(p));
            rows.push(SkillRow {
                id: id as i32,
                name: format!("{}  ·  {}", item.owner, item.label()).into(),
                agent: path.into(),
                recent: target.map_or_else(|| "".into(), |t| format!("→  {t}").into()),
                mark: if item.broken {
                    "!"
                } else if item.target.is_some() {
                    "↗"
                } else {
                    "≡"
                }
                .into(),
                tint: if item.broken {
                    slint::Color::from_rgb_u8(233, 139, 58)
                } else {
                    slint::Color::from_rgb_u8(83, 178, 152)
                },
                operation: if !active {
                    ""
                } else if item.target.is_some() {
                    "移除链接"
                } else {
                    "移入回收站"
                }
                .into(),
                repairable: active && item.broken,
                ..Default::default()
            });
        }
        ui.set_cleanup_count(eligible as i32);
        ui.set_cleanup_scoped(self.cleanup.agent.is_some());
        ui.set_cleanup_folder(
            self.cleanup
                .folder
                .as_ref()
                .map(|p| self.path_label(p))
                .unwrap_or_default()
                .into(),
        );
        ui.set_cleanup_issues(self.cleanup.warnings.len() as i32);
        if self.cleanup.outcome.is_empty() {
            ui.set_status(
                format!(
                    "{} 项可操作  ·  点按记录查看完整路径和目标  ·  操作可在回收站还原",
                    eligible
                )
                .into(),
            );
        } else {
            ui.set_status(self.cleanup.outcome.clone().into());
        }
        let labels = ["失效链接", "全部链接", "项目痕迹"];
        (
            labels
                .iter()
                .zip(counts)
                .map(|(s, n)| {
                    if *s == "项目痕迹" && self.cleanup.agent.is_none() {
                        "按项目查找".into()
                    } else {
                        format!("{s}  {n}").into()
                    }
                })
                .collect(),
            rows,
        )
    }

    pub(super) fn skill_operation(&self, id: usize) -> &'static str {
        let refs = self.eligible(id);
        match &refs[..] {
            [] => "",
            [i] if self.links.contains(&self.cat.entries[id].refs[*i].1) => "移除链接",
            [_] => "删除技能",
            _ => "选择移除",
        }
    }

    fn eligible(&self, id: usize) -> Vec<usize> {
        let e = &self.cat.entries[id];
        e.refs
            .iter()
            .enumerate()
            .filter_map(|(i, (idx, path))| {
                let s = &self.cat.sources[*idx];
                if self.agent.is_some_and(|a| a != *idx) || readonly(&s.name) {
                    return None;
                }
                if self.links.contains(path) {
                    return skill_link(path)
                        .filter(|link| !alias_above(link))
                        .map(|_| i);
                }
                (e.refs.len() == 1 && removable_directory(path, s)).then_some(i)
            })
            .collect()
    }

    pub(super) fn quick_remove(&mut self, ui: &AppWindow, id: usize) -> Result<()> {
        let e = self.cat.entries.get(id).context("技能不存在，请刷新")?;
        let refs = self.eligible(id);
        self.selected = id;
        match &refs[..] {
            [] => bail!("此技能只读或仍被其他来源引用"),
            [idx] => self.prepare(ui, *idx, false),
            _ => {
                let mut actions = vec![];
                for i in refs {
                    let (idx, path) = &e.refs[i];
                    actions.push(choice(
                        format!(
                            "{}  ·  {}",
                            self.cat.sources[*idx].name,
                            self.path_label(path)
                        ),
                        "remove",
                        i as i32,
                        3,
                    ));
                }
                actions.push(button("取消", "close"));
                dialog(
                    ui,
                    "选择要移除的链接",
                    format!(
                        "{} 有多个安装位置。只移除选中的链接，保留实体技能。",
                        e.name
                    ),
                    actions,
                );
                Ok(())
            }
        }
    }

    pub(super) fn prepare_skill_removal(&mut self, ui: &AppWindow, n: usize) -> Result<()> {
        let e = &self.cat.entries[self.selected];
        let (idx, path) = &e.refs[n];
        let source = &self.cat.sources[*idx];
        ensure!(!readonly(&source.name), "此来源仅供查看");
        let link = skill_link(path);
        let actual = link.unwrap_or(path.parent().context("无效路径")?);
        ensure!(!alias_above(actual), "上级目录是软链接，请从实体位置管理");
        ensure!(
            self.links.contains(path) == link.is_some(),
            "路径已改变，请重新扫描"
        );
        ensure!(
            link.is_some() || (e.refs.len() == 1 && removable_directory(path, source)),
            "共享源、Git 项目根目录或关联根目录不可直接移除"
        );
        let snap = Snapshot::capture(actual)?;
        ensure!(
            snap.link.is_some() == link.is_some(),
            "路径已改变，请重新扫描"
        );
        let action = if link.is_some() {
            "移除链接"
        } else {
            "删除技能"
        };
        let note = if let Some(target) = &snap.link {
            format!(
                "目标  {}\n只移除此入口，保留源文件。",
                self.path_label(target)
            )
        } else {
            "整个技能目录将移入回收站，包括其中的附属文件。".into()
        };
        dialog(
            ui,
            &format!("确认{action}"),
            format!(
                "{}  ·  {}\n\n{}\n{}\n\n可在回收站还原。",
                source.name,
                e.name,
                self.path_label(actual),
                note
            ),
            vec![
                button("取消", "close"),
                choice(format!("确认{action}"), "apply", 0, 3),
            ],
        );
        self.pending = Some(Change::Remove(path.clone(), snap));
        Ok(())
    }

    fn candidates(&self, item: &Item) -> Vec<PathBuf> {
        if !item.broken
            || item.kind != Kind::Link
            || self.cat.sources.iter().any(|s| s.dir == item.path)
        {
            return Vec::new();
        }
        if catalog::agent_paths().any(|(a, d)| a == item.owner && item.path.ends_with(d)) {
            return Vec::new();
        }
        self.cat.candidates_for_path(&item.path)
    }

    fn preview_edits(&mut self, ui: &AppWindow, edits: Vec<Edit>, skipped: usize) -> Result<()> {
        let count = edits.len();
        let repairing = edits.first().is_some_and(|e| e.replacement.is_some());
        if count == 0 {
            dialog(
                ui,
                "没有可操作的项目",
                format!("已跳过 {skipped} 项。只处理可写入口，批量修复还要求有唯一匹配的技能。"),
                vec![button("返回", "close")],
            );
            return Ok(());
        }
        let label = if repairing {
            "修复链接"
        } else if edits.iter().all(|e| e.original.link.is_some()) {
            "移除链接"
        } else {
            "清理项目痕迹"
        };
        let mut body = format!(
            "{}  ·  {count} 项将被处理，跳过 {skipped} 项。原件保存在回收站。\n{}",
            self.cleanup.agent.as_deref().unwrap_or("全部来源"),
            if repairing {
                "请核对每个新目标。还原会恢复原链接。"
            } else {
                "只移动下方列出的入口和文件。软链接指向的源文件会保留。"
            }
        );
        for (i, e) in edits.iter().enumerate() {
            body.push_str(&format!(
                "\n\n{}. {}",
                i + 1,
                self.path_label(&e.original.path)
            ));
            if let Some(old) = &e.original.link {
                body.push_str(&format!("\n原目标  {}", self.path_label(old)));
            }
            if let Some(new) = &e.replacement {
                body.push_str(&format!("\n新目标  {}", self.path_label(&new.path)));
            }
        }
        self.pending = Some(Change::Batch(edits));
        dialog(
            ui,
            &format!("确认{label}"),
            body,
            vec![
                button("取消", "close"),
                choice(
                    format!("确认{label}  ·  {count} 项"),
                    "apply",
                    0,
                    if repairing { 2 } else { 3 },
                ),
            ],
        );
        Ok(())
    }

    pub(super) fn execute_edits(&mut self, ui: &AppWindow, edits: Vec<Edit>) -> Result<()> {
        for edit in &edits {
            edit.validate()
                .with_context(|| self.path_label(&edit.original.path))?;
        }
        let mut errors = vec![];
        for edit in &edits {
            if let Err(err) = edit.validate().and_then(|_| {
                manage::detach(
                    &self.db,
                    &edit.original,
                    edit.replacement.as_ref().map(|s| s.path.as_path()),
                )
            }) {
                errors.push(format!("{}\n{err:#}", self.path_label(&edit.original.path)));
            }
        }
        close(ui);
        self.scan()?;
        self.page = 0;
        ui.invoke_reset_scroll();
        self.cleanup.outcome = format!(
            "操作完成  ·  成功 {} 项，失败 {} 项  ·  可在回收站还原",
            edits.len() - errors.len(),
            errors.len()
        );
        if !errors.is_empty() {
            dialog(
                ui,
                "部分操作未完成",
                format!("{}\n\n{}", self.cleanup.outcome, errors.join("\n\n")),
                vec![button("关闭", "close")],
            );
        }
        Ok(())
    }

    pub(super) fn cleanup_details(&mut self, ui: &AppWindow, id: usize) -> Result<()> {
        let item = self.cleanup.rows.get(id).context("请重新扫描")?;
        let mut body = format!(
            "{}  ·  {}\n\n位置\n{}",
            item.owner,
            item.label(),
            item.path.display()
        );
        if let Some(target) = &item.target {
            body.push_str(&format!("\n\n链接目标\n{}", target.display()));
            if target.is_relative() {
                body.push_str(&format!(
                    "\n\n相对于链接所在目录\n{}",
                    item.path
                        .parent()
                        .context("无上级目录")?
                        .join(target)
                        .display()
                ));
            }
        }
        let mut actions = vec![choice("打开所在目录", "clean-show", id as i32, 1)];
        if item.kind == Kind::Protected {
            body.push_str("\n\n共享文件、只读来源和间接引用仅供查看，不参与清理。");
        } else {
            if item.broken {
                actions.push(choice("查找修复目标", "clean-repair", id as i32, 2));
            }
            actions.push(choice(
                if item.target.is_some() {
                    "移除链接"
                } else {
                    "移入回收站"
                },
                "clean-remove",
                id as i32,
                3,
            ));
        }
        dialog(ui, "查看路径", body, actions);
        Ok(())
    }

    fn batch(&self, q: &str, repair: bool) -> Result<(Vec<Edit>, usize)> {
        ensure!(
            self.view == View::Cleanup && (self.tab == 0 || self.cleanup.agent.is_some()),
            "请先选择一个 Agent"
        );
        ensure!(!repair || self.tab == 0, "只能修复失效链接");
        let mut edits = vec![];
        let mut skipped = 0;
        for item in self
            .cleanup
            .rows
            .iter()
            .filter(|r| r.tab(self.tab) && r.matches(q))
        {
            if item.kind == Kind::Protected {
                skipped += 1;
                continue;
            }
            let targets = if repair {
                self.candidates(item)
            } else {
                vec![]
            };
            if repair && targets.len() != 1 {
                skipped += 1;
                continue;
            }
            edits.push(
                Edit::from_item(item, targets.first().map(PathBuf::as_path))
                    .with_context(|| self.path_label(&item.path))?,
            );
        }
        Ok((edits, skipped))
    }

    pub(super) fn cleanup_action(&mut self, ui: &AppWindow, cmd: &str, n: usize) -> Result<()> {
        let agents = || {
            let mut seen = HashSet::new();
            catalog::agent_paths()
                .map(|(name, _)| name)
                .filter(|name| !name.starts_with("共享目录") && seen.insert(*name))
                .collect::<Vec<_>>()
        };
        match cmd {
            "clean-global" => self.enter_cleanup(ui, None),
            "clean-source" => {
                let name = agent_name(&self.cat.sources.get(n).context("找不到来源")?.name)
                    .context("请选择独立的 Agent")?
                    .to_owned();
                self.enter_cleanup(ui, Some(name));
            }
            "clean-choose" | "clean-projects" => {
                let actions = agents()
                    .into_iter()
                    .enumerate()
                    .map(|(i, name)| {
                        choice(
                            name,
                            if cmd == "clean-projects" {
                                "clean-select-projects"
                            } else {
                                "clean-select"
                            },
                            i as i32,
                            1,
                        )
                    })
                    .collect();
                dialog(
                    ui,
                    "按 Agent 查找",
                    "查找该软件的技能链接和项目专属文件。选择后可继续限定项目或搜索路径。",
                    actions,
                );
            }
            "clean-select" | "clean-select-projects" => {
                let name = agents().get(n).context("找不到 Agent")?.to_string();
                self.enter_cleanup(ui, Some(name));
                if cmd == "clean-select-projects" {
                    self.tab = 2;
                }
            }
            "clean-folder" | "clean-default" => {
                ensure!(self.cleanup.agent.is_some(), "请先选择 Agent");
                self.cleanup.folder = if cmd == "clean-folder" {
                    let Some(p) = pick("选择包含 .git 的项目根目录") else {
                        return Ok(());
                    };
                    ensure!(
                        p.join(".git")
                            .symlink_metadata()
                            .is_ok_and(|m| m.is_dir() || m.is_file())
                            && !self.home.starts_with(&p),
                        "请选择含 .git 的项目根目录"
                    );
                    Some(p)
                } else {
                    None
                };
                self.reset(ui);
                self.tab = 2;
                self.refresh_cleanup();
            }
            "clean-warnings" => dialog(
                ui,
                "项目扫描提示",
                self.cleanup.warnings.join("\n"),
                vec![button("关闭", "close")],
            ),
            "clean-batch" | "clean-fix" => {
                let (edits, skipped) =
                    self.batch(ui.get_query().to_lowercase().trim(), cmd == "clean-fix")?;
                self.preview_edits(ui, edits, skipped)?;
            }
            "clean-show" | "clean-remove" | "clean-repair" | "clean-pick" => {
                let id = if cmd == "clean-pick" {
                    self.cleanup.current
                } else {
                    n
                };
                let item = self.cleanup.rows.get(id).context("请重新扫描")?;
                let edit = match cmd {
                    "clean-show" => return show_folder(item.path.parent().context("找不到目录")?),
                    "clean-remove" => Edit::from_item(item, None)?,
                    "clean-pick" => {
                        let target = self.cleanup.candidates.get(n).context("未找到候选")?;
                        ensure!(
                            self.candidates(item).contains(target),
                            "候选已改变，请重新扫描"
                        );
                        Edit::from_item(item, Some(target))?
                    }
                    _ => {
                        let choices = self.candidates(item);
                        if let [one] = &choices[..] {
                            Edit::from_item(item, Some(one))?
                        } else {
                            if choices.is_empty() {
                                dialog(
                                    ui,
                                    "未找到同名技能",
                                    "可在设置中添加包含原技能的目录，重新扫描后再修复。技能库根链接需要手动确认来源。",
                                    vec![button("返回", "close")],
                                );
                            } else {
                                let mut body = format!(
                                    "{}\n找到多个同名技能，请核对原件路径。",
                                    self.path_label(&item.path)
                                );
                                let mut options = vec![];
                                for (i, target) in choices.iter().enumerate() {
                                    body.push_str(&format!(
                                        "\n\n{}. {}",
                                        i + 1,
                                        self.path_label(target)
                                    ));
                                    options.push(choice(
                                        format!("选择目标 {}", i + 1),
                                        "clean-pick",
                                        i as i32,
                                        1,
                                    ));
                                }
                                self.cleanup.current = id;
                                self.cleanup.candidates = choices;
                                dialog(ui, "选择修复目标", body, options);
                            }
                            return Ok(());
                        }
                    }
                };
                self.preview_edits(ui, vec![edit], 0)?;
            }
            _ => bail!("未知清理操作"),
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn write(home: &Path, rel: &str) -> Result<PathBuf> {
        let file = home.join(rel);
        fs::create_dir_all(file.parent().unwrap())?;
        fs::write(&file, "test")?;
        Ok(file)
    }
    fn link(home: &Path, rel: &str, target: impl AsRef<Path>) -> Result<PathBuf> {
        let entry = home.join(rel);
        fs::create_dir_all(entry.parent().unwrap())?;
        symlink(target, &entry)?;
        Ok(entry)
    }
    fn load(home: &Path, agent: Option<&str>, tab: usize) -> Result<Desktop> {
        let mut d = Desktop::load_at(home.to_owned(), home.join("app"))?;
        d.view = View::Cleanup;
        d.cleanup.agent = agent.map(str::to_owned);
        d.tab = tab;
        d.refresh_cleanup();
        Ok(d)
    }
    #[test]
    fn bulk_repair_skips_ambiguous_and_missing_and_is_reversible() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = &temp.path().canonicalize()?;
        let src = write(home, ".qoderwork/skills/pack/skills/ljg-writes/SKILL.md")?;
        let bad = link(home, ".qoderwork/skills/ljg-writes", "../absent")?;
        link(home, ".qoder-cn/skills/duplicate", "missing")?;
        write(home, ".codex/skills/duplicate/SKILL.md")?;
        write(home, ".cursor/skills/duplicate/SKILL.md")?;
        link(home, ".qoderwork/skills/unknown", "missing")?;
        let mut d = load(home, None, 0)?;
        let (edits, skipped) = d.batch("", true)?;
        assert_eq!((edits.len(), skipped), (1, 2));
        let e = &edits[0];
        assert_eq!(e.original.path, bad);
        assert_eq!(fs::read_link(&bad)?, Path::new("../absent"));
        manage::detach(
            &d.db,
            &e.original,
            Some(&e.replacement.as_ref().unwrap().path),
        )?;
        assert_eq!(bad.join("SKILL.md").canonicalize()?, src);
        d.scan()?;
        assert_eq!(d.cat.broken.len(), 2);
        manage::restore(&d.db, d.history[0].id)?;
        assert_eq!(fs::read_link(&bad)?, Path::new("../absent"));
        assert!(src.exists());
        d.tab = 1;
        assert!(d.batch("", false).is_err());
        Ok(())
    }
    #[test]
    fn scoped_batch_obeys_tab_search_and_single_repository() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = &temp.path().canonicalize()?;
        let src = write(home, ".agents/skills/core/SKILL.md")?;
        let target = src.parent().unwrap();
        let other = link(home, ".qoder-cn/skills/core", target)?;
        let local = link(home, ".codex/skills/core", target)?;
        let repo = home.join("code/app");
        fs::create_dir_all(repo.join(".git"))?;
        let project = link(&repo, ".codex/skills/core", target)?;
        let config = write(&repo, ".codex/config.toml")?;
        let rule = write(&repo, ".codex/rules/build.rules")?;
        let shared = write(&repo, "AGENTS.md")?;
        let code = write(&repo, "src/main.rs")?;
        let unrelated = write(&repo, ".cursor/settings.json")?;
        let second = write(home, "code/other/.codex/config.toml")?;
        let mut d = load(home, Some("Codex"), 1)?;
        assert_eq!(d.batch("", false)?.0.len(), 2);
        assert_eq!(d.batch("code/app", false)?.0.len(), 1);
        d.tab = 2;
        assert_eq!(d.batch("", false)?.0.len(), 4);
        d.cleanup.folder = Some(repo);
        d.refresh_cleanup();
        let (edits, skipped) = d.batch("", false)?;
        assert_eq!((edits.len(), skipped), (3, 1));
        for e in edits {
            e.validate()?;
            manage::detach(&d.db, &e.original, None)?;
        }
        for p in [&project, &config, &rule] {
            assert!(p.symlink_metadata().is_err());
        }
        for p in [&other, &local, &src, &code, &shared, &unrelated, &second] {
            assert!(p.exists(), "{}", p.display());
        }
        for b in manage::history(&d.db)? {
            manage::restore(&d.db, b.id)?;
        }
        assert_eq!(fs::read_link(&project)?, target);
        assert!(config.exists() && rule.exists());
        Ok(())
    }
    #[test]
    fn a_reappeared_target_or_replaced_link_invalidates_the_preview() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = &temp.path().canonicalize()?;
        let path = link(home, ".cursor/skills/broken", "../absent")?;
        let d = load(home, Some("Cursor"), 0)?;
        let edits = d.batch("", false)?.0;
        write(home, ".cursor/absent/SKILL.md")?;
        assert!(edits[0].validate().is_err());
        fs::remove_file(&path)?;
        symlink("different", &path)?;
        assert!(edits[0].validate().is_err());
        assert!(d.batch("", false).is_err());
        Ok(())
    }
    #[test]
    fn quick_action_selects_links_and_protects_shared_sources() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = &temp.path().canonicalize()?;
        let src = write(home, ".agents/skills/core/SKILL.md")?;
        link(home, ".qoder-cn/skills/core", src.parent().unwrap())?;
        link(home, ".qoderwork/skills/core", src.parent().unwrap())?;
        write(home, ".cursor/skills/solo/SKILL.md")?;
        let mut d = load(home, None, 0)?;
        let id = d.cat.entries.iter().position(|e| e.name == "core").unwrap();
        let solo = d.cat.entries.iter().position(|e| e.name == "solo").unwrap();
        assert_eq!(d.skill_operation(solo), "删除技能");
        assert_eq!(d.skill_operation(id), "选择移除");
        d.agent = d.cat.sources.iter().position(|s| s.name == "Qoder CN");
        assert_eq!(d.skill_operation(id), "移除链接");
        d.agent = d.cat.sources.iter().position(|s| s.name == "共享目录");
        assert_eq!(d.skill_operation(id), "");
        Ok(())
    }
    #[test]
    fn repository_roots_and_changing_file_types_stay_safe() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let home = &tmp.path().canonicalize()?;
        let repo = write(home, ".cursor/skills/repo/SKILL.md")?;
        fs::create_dir(repo.parent().unwrap().join(".git"))?;
        let rule = write(home, "code/test/.cursor/rules/check.mdc")?;
        let d = load(home, Some("Cursor"), 2)?;
        assert_eq!(d.skill_operation(0), "");
        fs::remove_file(&rule)?;
        fs::create_dir(&rule)?;
        assert!(d.batch("", false).is_err());
        assert!(repo.exists());
        Ok(())
    }

    #[test]
    fn selected_external_project_can_repair_without_mixing_other_projects() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let base = tmp.path().canonicalize()?;
        let home = base.join("home");
        let repo = base.join("repo");
        fs::create_dir_all(repo.join(".git"))?;
        let src = write(&home, ".agents/skills/core/SKILL.md")?;
        link(&home, ".cursor/skills/core", "old")?;
        let file = link(&repo, ".cursor/skills/core/SKILL.md", "old")?;
        let mut d = load(&home, Some("Cursor"), 0)?;
        d.cleanup.folder = Some(repo);
        d.refresh_cleanup();
        let (edits, skipped) = d.batch("", true)?;
        assert_eq!((edits.len(), skipped), (1, 0));
        assert_eq!(edits[0].original.path, file);
        assert_eq!(edits[0].replacement.as_ref().unwrap().path, src);
        Ok(())
    }
}
