#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod app_update;
mod art;
mod atlas;
mod cleanup;
mod display;
mod native;
mod project_traces;
mod relations;
mod topology;
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Local};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use skilldeck::{
    catalog::{self, Catalog},
    manage, usage,
};
use slint::{ComponentHandle, Image, ModelRc, SharedString, VecModel};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

slint::include_modules!();

fn model<T: 'static + Clone>(items: Vec<T>) -> ModelRc<T> {
    Rc::new(VecModel::from(items)).into()
}
fn choice(label: impl Into<SharedString>, cmd: &str, id: i32, style: i32) -> Action {
    Action {
        label: label.into(),
        cmd: cmd.into(),
        id,
        style,
    }
}
fn button(label: &str, cmd: &str) -> Action {
    choice(label, cmd, -1, 1)
}
fn dialog(ui: &AppWindow, title: &str, body: impl Into<SharedString>, actions: Vec<Action>) {
    ui.set_chart(Image::default());
    ui.set_update_progress(-1);
    let confirm = actions.len() == 2 && actions.iter().any(|a| a.cmd == "apply");
    ui.set_confirming(confirm);
    let body = body.into();
    let height = if confirm {
        let lines = body
            .lines()
            .map(|line| line.chars().count() / 44 + 1)
            .sum::<usize>();
        (194.0 + lines as f32 * 22.0).clamp(320.0, 650.0)
    } else {
        650.0
    };
    ui.set_dialog_height(height);
    ui.set_dialog(title.into());
    ui.set_body(body);
    ui.set_actions(model(actions));
}
fn close(ui: &AppWindow) {
    ui.set_dialog("".into())
}
fn pick(title: &str) -> Option<PathBuf> {
    rfd::FileDialog::new().set_title(title).pick_folder()
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Settings {
    light: bool,
    grid: bool,
    enabled: bool,
    #[serde(default)]
    native: bool,
    extras: Vec<(String, PathBuf)>,
    favorites: HashSet<PathBuf>,
    updates: Option<PathBuf>,
    app_update: app_update::Preferences,
}
#[derive(Default, PartialEq, Copy, Clone)]
enum View {
    #[default]
    Library,
    Analysis,
    Sources,
    Trash,
    Map,
    Cleanup,
}
enum Change {
    Remove(PathBuf, manage::Snapshot),
    Batch(Vec<cleanup::Edit>),
    Update(PathBuf, PathBuf),
    Restore(i64),
}
struct Desktop {
    home: PathBuf,
    db_file: PathBuf,
    db: Connection,
    prefs: Settings,
    cat: Catalog,
    tags: Vec<&'static str>,
    links: HashSet<PathBuf>,
    overview: bool,
    map: topology::MapState,
    relations: relations::Relations,
    history: Vec<manage::Backup>,
    stats: HashMap<PathBuf, usage::Stat>,
    upgrades: HashMap<usize, PathBuf>,
    view: View,
    cleanup: cleanup::Cleanup,
    agent: Option<usize>,
    days: u32,
    tab: usize,
    sort: usize,
    page: usize,
    pages: usize,
    selected: usize,
    pending: Option<Change>,
    status: String,
    updater: app_update::Updater,
    importing: bool,
    result: Option<std::sync::mpsc::Receiver<Result<Vec<String>>>>,
}

fn read_version(path: &Path) -> Option<Vec<u32>> {
    use std::io::Read;
    let file = fs::File::open(path).ok()?;
    let mut s = Vec::new();
    file.take(8192).read_to_end(&mut s).ok()?;
    let src = String::from_utf8_lossy(&s);
    let mut lines = src.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    let raw = lines
        .take_while(|l| l.trim() != "---")
        .find_map(|l| l.trim().strip_prefix("version:"))?;
    let mut version = raw
        .trim()
        .trim_matches(['\'', '"'])
        .trim_start_matches('v')
        .split('.')
        .map(str::parse)
        .collect::<Result<Vec<u32>, _>>()
        .ok()?;
    while version.last() == Some(&0) {
        version.pop();
    }
    Some(version)
}
fn connect(path: &Path) -> Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(4))?;
    db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE IF NOT EXISTS preferences(id INTEGER PRIMARY KEY, data TEXT NOT NULL);")?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS judgments(id INTEGER PRIMARY KEY,path TEXT,result INTEGER);",
    )?;
    usage::init(&db)?;
    manage::init(&db)?;
    Ok(db)
}

impl Desktop {
    fn load() -> Result<Self> {
        let test_home = std::env::var_os("SKILLDECK_HOME").map(PathBuf::from);
        let home = test_home
            .clone()
            .or_else(dirs::home_dir)
            .context("找不到主目录")?;
        let folder = test_home
            .unwrap_or_else(|| dirs::data_local_dir().unwrap_or_else(|| home.clone()))
            .join("SkillDeck");
        Self::load_at(home, folder)
    }
    fn load_at(home: PathBuf, folder: PathBuf) -> Result<Self> {
        fs::create_dir_all(&folder)?;
        let db_file = folder.join("skilldeck.sqlite3");
        let db = connect(&db_file)?;
        let prefs = db
            .query_row("SELECT data FROM preferences WHERE id=1", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()?
            .map(|s| serde_json::from_str(&s))
            .transpose()?
            .unwrap_or_default();
        let mut app = Self {
            home,
            db_file,
            db,
            prefs,
            cat: Default::default(),
            tags: vec![],
            links: HashSet::new(),
            overview: false,
            map: Default::default(),
            relations: Default::default(),
            history: vec![],
            stats: HashMap::new(),
            upgrades: HashMap::new(),
            view: View::Library,
            cleanup: Default::default(),
            agent: None,
            days: 30,
            tab: 0,
            sort: 0,
            page: 0,
            pages: 1,
            selected: 0,
            pending: None,
            status: String::new(),
            updater: Default::default(),
            importing: false,
            result: None,
        };
        app.scan()?;
        Ok(app)
    }
    fn save(&self) -> Result<()> {
        self.db.execute(
            "INSERT OR REPLACE INTO preferences VALUES(1,?)",
            [serde_json::to_string(&self.prefs)?],
        )?;
        Ok(())
    }
    fn load_stats(&mut self) -> Result<()> {
        self.stats = if self.prefs.enabled {
            if self.prefs.native {
                native::read(&self.home, &self.cat, self.days)?
            } else {
                usage::stats(&self.db, self.days)?
            }
        } else {
            HashMap::new()
        };
        Ok(())
    }
    fn scan(&mut self) -> Result<()> {
        let active = self
            .agent
            .and_then(|i| self.cat.sources.get(i))
            .map(|s| s.dir.clone());
        self.cat = catalog::scan(&self.home, &self.prefs.extras);
        self.links = link_index(&self.cat, &self.home);
        self.tags = topology::index(&self.cat);
        self.relations = relations::index(&self.cat);
        self.map = Default::default();
        self.agent = self
            .cat
            .sources
            .iter()
            .position(|s| Some(&s.dir) == active.as_ref());
        self.history = manage::history(&self.db)?;
        if let Err(err) = self.load_stats() {
            self.stats.clear();
            self.cat.warnings.push(format!("统计读取失败 {err}"));
        }
        self.upgrades.clear();
        if let Some(root) = &self.prefs.updates {
            for (id, e) in self.cat.entries.iter().enumerate() {
                let next = root.join(&e.name);
                if let Some(v) = read_version(&next.join("SKILL.md")) {
                    if read_version(&e.path).is_some_and(|old| v > old) {
                        self.upgrades.insert(id, next);
                    }
                }
            }
        }
        self.status = format!(
            "本机扫描完成  ·  {} 条目录记录，{} 份独立技能",
            self.cat.sources.iter().map(|x| x.count).sum::<usize>(),
            self.cat.entries.len()
        );
        if !self.cat.warnings.is_empty() {
            self.status = format!("{} 个目录读取异常，可在设置中查看", self.cat.warnings.len());
        }
        self.broken_status();
        if self.view == View::Cleanup {
            self.refresh_cleanup();
        }
        Ok(())
    }
    fn broken_status(&mut self) {
        if !self.cat.broken.is_empty() {
            self.status.push_str(&format!(
                "  ·  {} 个失效链接，见「链接与清理」",
                self.cat.broken.len()
            ));
        }
    }
    fn import(&mut self, ui: &AppWindow) {
        if self.importing || self.prefs.native || !self.prefs.enabled {
            return;
        }
        self.importing = true;
        let home = self.home.clone();
        let db = self.db_file.clone();
        let cat = self.cat.clone();
        let weak = ui.as_weak();
        let (tx, rx) = std::sync::mpsc::channel();
        self.result = Some(rx);
        std::thread::spawn(move || {
            let result = connect(&db).and_then(|mut db| usage::ingest(&mut db, &home, &cat));
            let _ = tx.send(result);
            let _ =
                weak.upgrade_in_event_loop(|ui| ui.global::<P>().invoke_act("finish".into(), -1));
        });
    }
    fn path_label(&self, p: &Path) -> String {
        p.strip_prefix(&self.home)
            .map(|x| format!("~/{}", x.display()))
            .unwrap_or_else(|_| p.display().to_string())
    }
    fn reset(&mut self, ui: &AppWindow) {
        self.map = Default::default();
        self.tab = 0;
        self.page = 0;
        ui.set_query("".into());
        ui.invoke_reset_scroll()
    }
    fn settings(&self, ui: &AppWindow) {
        let mut opts = vec![
            button(
                if !ui.get_update_badge().is_empty() {
                    "查看 SkillDeck 更新"
                } else {
                    "检查 SkillDeck 更新"
                },
                "app-open",
            ),
            button(
                if self.prefs.enabled {
                    "暂停使用统计"
                } else {
                    "接入本地使用统计"
                },
                "stats",
            ),
            button("管理失效链接", "clean-global"),
            button("添加技能目录", "add"),
            button("选择本地更新库", "updates"),
        ];
        if self.prefs.updates.is_some() {
            opts.push(button("断开更新库", "unwatch"))
        }
        for (i, (name, _)) in self.prefs.extras.iter().enumerate() {
            opts.push(choice(
                format!("取消关联  ·  {name}"),
                "unlink",
                i as i32,
                1,
            ))
        }
        let mut text = format!(
            "SkillDeck  {}\n本地数据库  {}\n\n更新库内按技能名建子目录，SKILL.md 顶部需带 version 字段。仅比较数字版本，更新前会保留旧版。\n当前更新库  {}",
            env!("CARGO_PKG_VERSION"),
            self.path_label(&self.db_file),
            self.prefs
                .updates
                .as_ref()
                .map(|p| self.path_label(p))
                .unwrap_or("未设置".into())
        );
        if !self.cat.warnings.is_empty() {
            text.push_str(&format!("\n{} 条扫描提示", self.cat.warnings.len()));
            opts.push(button("查看扫描提示", "warnings"));
        }
        dialog(ui, "设置与数据", text, opts)
    }

    fn details(&mut self, ui: &AppWindow, id: usize) -> Result<()> {
        match self.view {
            View::Cleanup => return self.cleanup_details(ui, id),
            View::Trash => {
                let b = &self.history[id];
                self.pending = Some(Change::Restore(b.id));
                dialog(
                    ui,
                    "还原备份",
                    format!(
                        "原始路径\n{}\n\n{}",
                        self.path_label(&b.original),
                        if b.exact && b.updated {
                            "将撤销这次修复，恢复原来的失效链接。如果当前链接已经改变，将停止还原。"
                        } else {
                            "原位置已有文件时将停止还原，不会覆盖。"
                        }
                    ),
                    vec![choice("确认还原", "apply", 0, 2), button("取消", "close")],
                );
            }
            View::Sources => {
                let s = &self.cat.sources[id];
                let mut actions = if s.dir.is_dir() {
                    vec![choice("查看技能", "agent", id as i32, 2)]
                } else {
                    vec![choice("关联本地技能目录", "bind", id as i32, 2)]
                };
                if cleanup::agent_name(&s.name).is_some() {
                    actions.push(choice("查找并清理此 Agent", "clean-source", id as i32, 1));
                }
                dialog(
                    ui,
                    &s.name,
                    format!(
                        "{}\n\n{}",
                        self.path_label(&s.dir),
                        if s.dir.is_dir() {
                            format!(
                                "共 {} 条安装记录，含软链接。目录存在不代表应用已安装。",
                                s.count
                            )
                        } else {
                            "尚未发现该目录。请选择包含各技能子文件夹的目录。".into()
                        }
                    ),
                    actions,
                );
            }
            _ => {
                self.selected = id;
                let e = &self.cat.entries[id];
                let stat = self.stats.get(&e.path);
                let mut text = if let Some(st) = stat {
                    if self.prefs.native {
                        format!(
                            "Codex 原生事件 · 近 {} 天\n{} 个触发轮次 · {} 个会话\n仅显式 {}  ·  仅隐式 {}  ·  同轮两者 {}\n隐式含命令推断，不能证明任务完成。",
                            self.days, st.calls, st.sessions, st.modes[0], st.modes[1], st.modes[2]
                        )
                    } else {
                        format!(
                            "近 {} 天    {} 次估算请求    会话覆盖率 {:.1}%\n{} / {} 个相关会话使用过此技能。最近调用 {}。\n\n仅统计已识别的请求，按技能文件合并来源。",
                            self.days,
                            st.calls,
                            st.hits as f64 * 100. / st.sessions.max(1) as f64,
                            st.hits,
                            st.sessions,
                            display::recent(st.last)
                        )
                    }
                } else {
                    "用量未知。没有可用的会话统计，不能判断该技能是否闲置。".to_string()
                };
                text.push_str(&format!(
                    "\n\n{} 个安装位置 · 选择一个位置进行更新或移除。",
                    e.refs.len()
                ));
                text.push_str(&format!(
                    "\n能力推断  {}  ·  实体  {}",
                    self.tags[id],
                    self.path_label(&e.path)
                ));
                let mut options = vec![button(
                    if self.prefs.favorites.contains(&e.path) {
                        "★  取消收藏"
                    } else {
                        "☆  添加收藏"
                    },
                    "fav",
                )];
                let op = self.skill_operation(id);
                if !op.is_empty() {
                    options.insert(0, choice(op, "quick-remove", id as i32, 3));
                }
                options.push(choice("查看关系图谱", "map-focus", id as i32, 1));
                options.push(choice("标注任务 · 查看自动召回率", "labels", id as i32, 1));
                for (i, (source, path)) in e.refs.iter().enumerate() {
                    let s = &self.cat.sources[*source];
                    let label = if self.links.contains(path) {
                        "链接"
                    } else {
                        "本地"
                    };
                    options.push(choice(
                        format!("{}  ·  {}  ·  {}", s.name, label, self.path_label(path)),
                        "location",
                        i as i32,
                        1,
                    ));
                }
                if stat.is_some_and(|st| st.calls > 0) {
                    options.push(choice("查看每日记录", "daily", id as i32, 1));
                }
                dialog(ui, &e.name, text, options);
                if let Some(st) = stat {
                    ui.set_chart(art::plot(&st.daily, self.prefs.light, false))
                }
            }
        }
        Ok(())
    }
    fn location(&self, ui: &AppWindow, n: usize) {
        let e = &self.cat.entries[self.selected];
        let (idx, path) = &e.refs[n];
        let link = is_link(path);
        let through_alias = path
            .ancestors()
            .skip(2)
            .take_while(|p| *p != self.home && p.components().count() > 2)
            .any(Path::is_symlink);
        let mut opts = vec![choice("在文件管理器中显示", "show", n as i32, 1)];
        if cleanup::readonly(&self.cat.sources[*idx].name)
            || path.parent() == Some(self.cat.sources[*idx].dir.as_path())
        {
            dialog(
                ui,
                "只读来源",
                format!(
                    "{}\n\n仓库、插件缓存、内置技能和直接关联的根目录仅供查看。",
                    self.path_label(path)
                ),
                opts,
            );
            return;
        }
        if through_alias || (!link && self.links.contains(path)) {
            dialog(
                ui,
                "上级目录为软链接",
                format!(
                    "{}\n\n操作此入口会影响源目录。请从实体位置管理。",
                    self.path_label(path)
                ),
                opts,
            );
            return;
        }
        if !link {
            opts.push(choice(
                if self.upgrades.contains_key(&self.selected) {
                    "安装更新库中的新版本"
                } else {
                    "选择本地新版目录…"
                },
                "update",
                n as i32,
                1,
            ));
        }
        let notes = if link || e.refs.len() == 1 {
            opts.push(choice(
                if link {
                    "仅移除这条链接"
                } else {
                    "移入回收站"
                },
                "remove",
                n as i32,
                3,
            ));
            if link {
                "移除只影响这个链接。更新请在源目录进行。"
            } else {
                "移除会保留可还原备份。"
            }
        } else {
            "此目录被多个来源引用。更新会影响全部引用。请先移除其他链接，再移除此目录。"
        };
        opts.push(choice("返回技能详情", "detail", self.selected as i32, 1));
        dialog(
            ui,
            &self.cat.sources[*idx].name,
            format!("{}\n\n{}", self.path_label(path), notes),
            opts,
        )
    }
    fn prepare(&mut self, ui: &AppWindow, n: usize, update: bool) -> Result<()> {
        let e = &self.cat.entries[self.selected];
        let path = &e.refs[n].1;
        ensure!(path.canonicalize()? == e.path, "路径已改变，请重新扫描");
        if update {
            let Some(new) = self
                .upgrades
                .get(&self.selected)
                .cloned()
                .or_else(|| pick("选择含 SKILL.md 的新版技能目录"))
            else {
                return Ok(());
            };
            dialog(
                ui,
                "确认更新",
                format!(
                    "当前技能\n{}\n\n新版本来自\n{}\n\n请核对目录。将完整替换当前技能并保留备份，影响 {} 个引用。",
                    self.path_label(path),
                    self.path_label(&new),
                    e.refs.len()
                ),
                vec![
                    choice("更新并保留旧版", "apply", 0, 2),
                    button("取消", "close"),
                ],
            );
            self.pending = Some(Change::Update(path.clone(), new));
        } else {
            return self.prepare_skill_removal(ui, n);
        }
        Ok(())
    }
    fn apply(&mut self, ui: &AppWindow) -> Result<()> {
        let op = self.pending.take().context("操作已过期")?;
        match op {
            Change::Remove(ref p, _) | Change::Update(ref p, _) => {
                let fresh = catalog::scan(&self.home, &self.prefs.extras);
                let old = &self.cat.entries[self.selected];
                ensure!(
                    fresh.entries.iter().any(|x| x.path == old.path
                        && x.refs == old.refs
                        && x.refs.iter().any(|r| r.1 == *p)),
                    "技能引用已改变，请重新扫描"
                );
                match op {
                    Change::Update(ref p, ref new) => manage::update(&self.db, p, new)?,
                    Change::Remove(_, ref snapshot) => manage::detach(&self.db, snapshot, None)?,
                    _ => unreachable!(),
                }
            }
            Change::Batch(edits) => return self.execute_edits(ui, edits),
            Change::Restore(id) => manage::restore(&self.db, id)?,
        }
        close(ui);
        self.scan()?;
        self.status = "操作完成 · 已刷新技能库".into();
        Ok(())
    }
    fn act(&mut self, ui: &AppWindow, cmd: &str, arg: i32) -> Result<()> {
        let n = arg.max(0) as usize;
        match cmd {
            "close" => {
                self.pending = None;
                close(ui);
                return Ok(());
            }
            "warnings" => dialog(
                ui,
                "扫描提示",
                self.cat.warnings.join("\n"),
                vec![button("关闭", "close")],
            ),
            "quick-remove" => return self.quick_remove(ui, n),
            cmd if cmd.starts_with("clean-") => return self.cleanup_action(ui, cmd, n),
            "view" if n == 5 => self.enter_cleanup(ui, None),
            "view" => {
                if n == 4 && self.view != View::Map {
                    self.overview = true;
                }
                self.view = match n {
                    1 => View::Analysis,
                    2 => View::Sources,
                    3 => View::Trash,
                    4 => View::Map,
                    _ => View::Library,
                };
                self.agent = None;
                self.reset(ui);
            }
            "agent"
                if self.view == View::Cleanup
                    && cleanup::agent_name(&self.cat.sources[n].name).is_some() =>
            {
                return self.cleanup_action(ui, "clean-source", n);
            }
            "agent" => {
                close(ui);
                if !self.cat.sources[n].dir.is_dir() {
                    let s = &self.cat.sources[n];
                    let mut actions = vec![choice("选择技能目录", "bind", arg, 2)];
                    if cleanup::agent_name(&s.name).is_some() {
                        actions.push(choice("查找并清理此 Agent", "clean-source", arg, 1));
                    }
                    dialog(
                        ui,
                        &s.name,
                        "暂未找到本地技能目录。请选择包含各技能子文件夹的目录。豆包工作请选 .user_skills。",
                        actions,
                    );
                    return Ok(());
                }
                self.agent = Some(n);
                self.overview = false;
                if self.view != View::Map {
                    self.view = View::Library;
                }
                self.reset(ui);
            }
            "clear" if !matches!(self.view, View::Map | View::Cleanup) => self.reset(ui),
            "clear" => {
                self.map.trail.clear();
                ui.set_query("".into());
                self.page = 0;
                ui.invoke_reset_scroll();
            }
            "settings" => {
                self.settings(ui);
                return Ok(());
            }
            "theme" => {
                self.prefs.light = n == 1;
                ui.set_ridge(art::ridge(self.prefs.light));
                self.save()?;
            }
            "layout" => {
                self.prefs.grid = !self.prefs.grid;
                self.save()?;
                ui.invoke_reset_scroll();
            }
            "stats" => {
                let mut opts = vec![
                    choice("Codex · 原生触发轮次", "meter", 1, 2),
                    choice("历史日志 · 请求估算", "meter", 2, 1),
                    button("如何采集与测召回率", "guide"),
                ];
                if self.prefs.enabled {
                    opts.push(choice("暂停读取统计", "meter", 0, 1))
                }
                dialog(
                    ui,
                    "统计来源",
                    format!(
                        "当前 · {}\n\n原生模式读取 ~/.skilldeck/codex-activations.sqlite3。仅汇总唯一匹配的 Codex 用户技能，同轮去重。未接入或同名不明显示未知。\n\n估算模式扫描 Codex、Claude Code 会话日志和标准事件。覆盖率为命中会话占比。两种来源分开统计，均不代表任务成功。",
                        if !self.prefs.enabled {
                            "未开启"
                        } else if self.prefs.native {
                            "原生触发"
                        } else {
                            "请求估算"
                        }
                    ),
                    opts,
                );
                return Ok(());
            }
            "guide" => {
                dialog(
                    ui,
                    "采集与评测",
                    "在终端运行 python3 scripts/skill_meter.py start 进入带采集的 Codex CLI。退出后点击扫描目录。仅覆盖从这个入口启动的会话。\n\n自动召回率需要预先标注应触发任务，排除手动和未知。点开技能详情 → 标注任务，记录自动命中与漏用。",
                    vec![button("返回", "stats")],
                );
                return Ok(());
            }
            "meter" => {
                ensure!(!self.importing, "请等待本轮导入完成");
                self.prefs.enabled = n != 0;
                self.prefs.native = n == 1;
                self.stats.clear();
                self.save()?;
                close(ui);
                self.load_stats()?;
                self.import(ui);
                self.status = if n == 1 {
                    "原生模式 · 从采集入口启动 Codex CLI 后扫描同步"
                } else if n == 0 {
                    "已暂停统计"
                } else {
                    "日志估算模式"
                }
                .into();
            }
            "scan" => {
                self.scan()?;
                ui.invoke_reset_scroll();
                self.import(ui);
            }
            "finish" => {
                self.importing = false;
                let warnings = self.result.take().context("导入任务不存在")?.recv()??;
                self.load_stats()?;
                self.status = if warnings.is_empty() {
                    "本地日志已同步".into()
                } else {
                    self.cat.warnings.extend(warnings.clone());
                    format!("{} · 详见设置", warnings[0])
                };
                self.broken_status();
            }
            "add" | "bind" => {
                if let Some(path) = pick("选择技能、技能库或含技能的项目文件夹") {
                    ensure!(
                        !self.cat.sources.iter().any(|s| s.dir == path),
                        "该目录已在清单内"
                    );
                    let name = if cmd == "bind" {
                        self.cat.sources[n].name.clone()
                    } else {
                        format!(
                            "自定义 · {}",
                            path.parent()
                                .and_then(Path::file_name)
                                .unwrap_or_default()
                                .to_string_lossy()
                        )
                    };
                    self.prefs.extras.push((name, path.clone()));
                    self.save()?;
                    close(ui);
                    self.scan()?;
                    if self.view != View::Map {
                        self.view = View::Library;
                    }
                    self.agent = self.cat.sources.iter().position(|s| s.dir == path);
                    self.reset(ui);
                }
            }
            "unlink" => {
                self.prefs.extras.remove(n);
                self.save()?;
                self.scan()?;
                close(ui);
                self.reset(ui);
            }
            "updates" | "unwatch" => {
                self.prefs.updates = if cmd == "updates" {
                    let Some(p) = pick("选择本地更新库") else {
                        return Ok(());
                    };
                    Some(p)
                } else {
                    None
                };
                self.save()?;
                close(ui);
                self.scan()?;
            }
            "period" => {
                dialog(
                    ui,
                    "统计范围",
                    "按本地自然日统计，包含今天。",
                    [7, 30, 90]
                        .into_iter()
                        .map(|d| choice(format!("近 {d} 天"), "days", d, 1))
                        .collect(),
                );
                return Ok(());
            }
            "days" => {
                self.days = n as u32;
                close(ui);
                self.load_stats()?;
                self.page = 0;
                ui.invoke_reset_scroll();
            }
            "tab" if self.view == View::Cleanup && n == 2 && self.cleanup.agent.is_none() => {
                return self.cleanup_action(ui, "clean-projects", 0);
            }
            "tab" => {
                self.map.trail.clear();
                self.tab = n;
                self.page = 0;
                ui.invoke_reset_scroll();
            }
            "page" => {
                self.page = self
                    .page
                    .saturating_add_signed(arg as isize)
                    .min(self.pages - 1);
                ui.invoke_reset_scroll();
            }
            "sort" => {
                dialog(
                    ui,
                    "排序方式",
                    "未知项始终排在末尾。",
                    self.sorts()
                        .iter()
                        .enumerate()
                        .map(|(i, k)| choice(*k, "order", i as i32, 1))
                        .collect(),
                );
                return Ok(());
            }
            "order" => {
                self.sort = n;
                self.page = 0;
                close(ui);
                ui.invoke_reset_scroll();
            }
            "labels" | "judge" => {
                if cmd == "labels" {
                    self.selected = n;
                }
                let e = &self.cat.entries[self.selected];
                if cmd == "judge" {
                    if n == 4 {
                        self.db.execute("DELETE FROM judgments WHERE id=(SELECT MAX(id) FROM judgments WHERE path=?1)",[e.path.to_string_lossy()])?;
                    } else {
                        ensure!(n < 4, "标注无效");
                        self.db.execute(
                            "INSERT INTO judgments(path,result) VALUES(?,?)",
                            rusqlite::params![e.path.to_string_lossy(), n],
                        )?;
                    }
                }
                let mut counts = [0u32; 4];
                for i in 0..4 {
                    counts[i] = self.db.query_row(
                        "SELECT count(*) FROM judgments WHERE path=? AND result=?",
                        rusqlite::params![e.path.to_string_lossy(), i],
                        |r| r.get(0),
                    )?;
                }
                let rate = |hits: u32, other: u32| {
                    if hits + other == 0 {
                        "未知".to_string()
                    } else {
                        format!(
                            "{:.1}%  ({}/{})",
                            100. * hits as f64 / (hits + other) as f64,
                            hits,
                            hits + other
                        )
                    }
                };
                let mut opts = vec![];
                for (i, t) in [
                    "应触发 · 已自动触发",
                    "应触发 · 未触发",
                    "不应触发 · 误触发",
                    "不应触发 · 未触发",
                ]
                .iter()
                .enumerate()
                {
                    opts.push(choice(
                        format!("＋   {t}    ·    {}", counts[i]),
                        "judge",
                        i as i32,
                        1,
                    ));
                }
                if counts.iter().sum::<u32>() > 0 {
                    opts.push(choice("撤销上一条标注", "judge", 4, 3));
                }
                opts.push(choice("返回技能详情", "detail", self.selected as i32, 1));
                dialog(
                    ui,
                    "自动召回评测",
                    format!(
                        "{}   ·   累计 {} 个标注任务\n\n自动召回率  {}\n精确率  {}\n\n每次点击记一项独立任务。请预先判断是否应触发，排除手动点名、无权限或证据不足的任务。",
                        e.name,
                        counts.iter().sum::<u32>(),
                        rate(counts[0], counts[1]),
                        rate(counts[0], counts[2])
                    ),
                    opts,
                );
                return Ok(());
            }
            "capabilities" => {
                let mut counts = std::collections::BTreeMap::new();
                for (i, e) in self.cat.entries.iter().enumerate() {
                    if self.agent.is_none_or(|a| e.refs.iter().any(|r| r.0 == a))
                        && self
                            .map
                            .directory
                            .as_deref()
                            .is_none_or(|root| topology::repo(e) == root)
                    {
                        *counts.entry(self.tags[i]).or_insert(0) += 1;
                    }
                }
                let options = counts
                    .into_iter()
                    .map(|(t, n)| {
                        choice(
                            format!("{t}    ·    {n} 份技能"),
                            "tag",
                            self.tags.iter().position(|x| *x == t).unwrap() as i32,
                            1,
                        )
                    })
                    .collect();
                dialog(
                    ui,
                    "能力分布",
                    "按技能名与说明本地匹配，每份技能取一个主要类别。选择类别筛选当前来源。",
                    options,
                );
                return Ok(());
            }
            "tag" => {
                close(ui);
                self.tab = 0;
                ui.invoke_reset_scroll();
                ui.set_query(self.tags[n].into());
            }
            "map-mode" => {
                self.overview = n == 1;
                ui.invoke_reset_scroll();
            }
            "map-focus" | "map-visit" => {
                close(ui);
                if self.view != View::Map {
                    self.view = View::Map;
                    self.agent = None;
                    self.reset(ui);
                }
                if let Some(pos) = self.map.trail.iter().position(|i| *i == n) {
                    self.map.trail.truncate(pos + 1);
                } else {
                    self.map.trail.push(n);
                }
                ui.invoke_reset_inspector();
            }
            "map-back" => {
                self.map.trail.pop();
                ui.invoke_reset_inspector();
            }
            "map-list" => {
                self.map.trail.clear();
            }
            "map-group" => {
                let ops = self.map.groups[n]
                    .iter()
                    .map(|&a| {
                        let s = &self.cat.sources[a];
                        choice(
                            format!("{}   ·   {}", s.name, self.path_label(&s.dir)),
                            "agent",
                            a as i32,
                            1,
                        )
                    })
                    .collect();
                dialog(
                    ui,
                    "来源组",
                    "下列来源在此处连接到相同的技能。点击来源可查看该来源的全部技能。",
                    ops,
                );
                return Ok(());
            }
            "map-location" => {
                let &id = self.map.trail.last().context("请选择技能")?;
                let e = &self.cat.entries[id];
                let (a, path) = &e.refs[n];
                let mut text = format!("安装入口\n{}\n", self.path_label(path));
                for p in path.ancestors().take_while(|p| *p != self.home) {
                    if let Ok(target) = fs::read_link(p) {
                        text.push_str(&format!(
                            "\n软链接\n{}  →  {}\n",
                            self.path_label(p),
                            target.display()
                        ));
                    }
                }
                text.push_str(&format!("\n实体文件\n{}", self.path_label(&e.path)));
                dialog(
                    ui,
                    &self.cat.sources[*a].name,
                    text,
                    vec![
                        choice("筛选这个来源", "agent", *a as i32, 1),
                        choice("定位实体目录", "map-open", id as i32, 2),
                    ],
                );
                return Ok(());
            }
            "map-node" => {
                let e = &self.cat.entries[n];
                let mut text = format!(
                    "能力推断   {}\n\n实体文件\n{}\n\n全部安装入口",
                    self.tags[n],
                    self.path_label(&e.path)
                );
                for (a, p) in &e.refs {
                    text.push_str(&format!(
                        "\n\n{}   ·   {}\n{}",
                        self.cat.sources[*a].name,
                        if self.links.contains(p) {
                            "软链接"
                        } else {
                            "实体路径"
                        },
                        self.path_label(p)
                    ));
                }
                dialog(
                    ui,
                    &e.name,
                    text,
                    vec![
                        choice("定位实体目录", "map-open", arg, 2),
                        choice("管理这份技能", "detail", arg, 1),
                    ],
                );
                return Ok(());
            }
            "map-open" => {
                show_folder(self.cat.entries[n].path.parent().context("路径异常")?)?;
                return Ok(());
            }
            "map-repo" => {
                let root = topology::repo(&self.cat.entries[n]);
                dialog(
                    ui,
                    "实体目录",
                    self.path_label(root),
                    vec![
                        choice("只看此目录", "map-filter", arg, 2),
                        choice("在文件管理器中显示", "map-folder", arg, 1),
                    ],
                );
                return Ok(());
            }
            "map-folder" => {
                show_folder(topology::repo(&self.cat.entries[n]))?;
                return Ok(());
            }
            "map-filter" => {
                close(ui);
                self.agent = None;
                self.reset(ui);
                self.map.directory = Some(topology::repo(&self.cat.entries[n]).to_owned());
            }
            "detail" => return self.details(ui, n),
            "star" | "fav" => {
                let id = if cmd == "fav" { self.selected } else { n };
                let path = self.cat.entries[id].path.clone();
                if !self.prefs.favorites.remove(&path) {
                    self.prefs.favorites.insert(path);
                }
                self.save()?;
                if cmd == "fav" {
                    self.details(ui, id)?;
                }
            }
            "daily" => {
                let skill = &self.cat.entries[n];
                let stat = self.stats.get(&skill.path).context("暂无统计")?;
                let today = Local::now().date_naive();
                let rows = stat
                    .daily
                    .iter()
                    .rev()
                    .enumerate()
                    .map(|(day, c)| {
                        format!("{}       {} 次", today - chrono::Days::new(day as u64), c)
                    })
                    .collect::<Vec<_>>();
                dialog(
                    ui,
                    &skill.name,
                    rows.join("\n"),
                    vec![choice("返回详情", "detail", arg, 1)],
                );
                return Ok(());
            }
            "location" => {
                self.location(ui, n);
                return Ok(());
            }
            "show" => {
                let p = &self.cat.entries[self.selected].refs[n].1;
                show_folder(p.parent().context("找不到目录")?)?;
                return Ok(());
            }
            "remove" | "update" => return self.prepare(ui, n, cmd == "update"),
            "apply" => self.apply(ui)?,
            _ => bail!("未知操作"),
        }
        Ok(())
    }
}
fn is_link(path: &Path) -> bool {
    path.is_symlink() || path.parent().is_some_and(Path::is_symlink)
}
fn show_folder(p: &Path) -> Result<()> {
    let op = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer.exe"
    } else {
        "xdg-open"
    };
    std::process::Command::new(op).arg(p).spawn()?;
    Ok(())
}

fn link_index(cat: &Catalog, home: &Path) -> HashSet<PathBuf> {
    let inherited: Vec<_> = cat
        .sources
        .iter()
        .map(|s| {
            s.dir
                .ancestors()
                .take_while(|p| *p != home && p.components().count() > 2)
                .any(Path::is_symlink)
        })
        .collect();
    cat.entries
        .iter()
        .flat_map(|e| &e.refs)
        .filter(|(a, p)| {
            inherited[*a]
                || p.ancestors()
                    .take_while(|dir| *dir != cat.sources[*a].dir)
                    .any(Path::is_symlink)
        })
        .map(|(_, p)| p.clone())
        .collect()
}
fn main() -> Result<()> {
    if std::env::args_os().nth(1).as_deref() == Some("--version".as_ref()) {
        println!("SkillDeck {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if app_update::install::handle_startup()? {
        return Ok(());
    }
    if std::env::args().any(|s| s == "--scan") {
        let home = std::env::var_os("SKILLDECK_HOME")
            .map(PathBuf::from)
            .or_else(dirs::home_dir)
            .context("HOME")?;
        let timer = std::time::Instant::now();
        let cat = catalog::scan(&home, &[]);
        let links = link_index(&cat, &home);
        let tags = topology::index(&cat);
        let relations = relations::index(&cat);
        let ms = timer.elapsed().as_millis();
        println!(
            "{} static references",
            relations.outgoing.iter().map(Vec::len).sum::<usize>()
        );
        for s in &cat.sources {
            if s.count > 0 {
                println!("{}\t{}", s.name, s.count)
            }
        }
        println!(
            "{} distinct skills, {} broken links, {} warnings",
            cat.entries.len(),
            cat.broken.len(),
            cat.warnings.len()
        );
        println!(
            "{} links / {} refs, {} tagged, {ms} ms",
            links.len(),
            cat.sources.iter().map(|s| s.count).sum::<usize>(),
            tags.iter().filter(|t| **t != "待分类").count()
        );
        return Ok(());
    }
    let state = Rc::new(RefCell::new(Desktop::load()?));
    if std::env::args().any(|s| s == "--sync") {
        let mut s = state.borrow_mut();
        let mut db = connect(&s.db_file)?;
        for msg in usage::ingest(&mut db, &s.home, &s.cat)? {
            eprintln!("{msg}")
        }
        s.prefs.enabled = true;
        s.prefs.native = false;
        s.save()?;
        s.load_stats()?;
        println!(
            "{} skills with session data, {} calls in 30 days",
            s.stats.len(),
            s.stats.values().map(|x| x.calls).sum::<u64>()
        );
        return Ok(());
    }
    let ui = AppWindow::new()?;
    ui.global::<P>().set_mono(
        if cfg!(target_os = "macos") {
            "Menlo"
        } else if cfg!(windows) {
            "Consolas"
        } else {
            "DejaVu Sans Mono"
        }
        .into(),
    );
    ui.set_ridge(art::ridge(state.borrow().prefs.light));
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.global::<P>().on_act(move |cmd, arg| {
        if let Some(ui) = weak.upgrade() {
            let Ok(mut s) = shared.try_borrow_mut() else {
                return;
            };
            if s.updater.installing() && cmd != "app-event" {
                return;
            }
            if cmd.starts_with("app-") {
                if let Err(e) = s.update_action(&ui, cmd.as_str()) {
                    if cmd == "app-event" && ui.get_dialog() != app_update::TITLE {
                        eprintln!("{e:#}");
                    } else {
                        dialog(
                            &ui,
                            "无法完成更新操作",
                            format!("{e:#}"),
                            vec![button("返回", "app-open")],
                        );
                    }
                }
                return;
            }
            if let Some(action) = cmd.strip_prefix("atlas-") {
                s.navigate(&ui, action, 0.5, 0.5, arg as f32);
                return;
            }
            if let Err(e) = s.act(&ui, cmd.as_str(), arg) {
                dialog(
                    &ui,
                    "无法完成操作",
                    format!("{e:#}"),
                    vec![button("关闭", "close")],
                );
            }
            s.render(&ui)
        }
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.global::<P>().on_navigate(move |action, x, y, amount| {
        if let Some(ui) = weak.upgrade() {
            if let Ok(mut d) = shared.try_borrow_mut() {
                d.navigate(&ui, action.as_str(), x, y, amount);
            }
        }
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_search(move |_| {
        if let Some(ui) = weak.upgrade() {
            if let Ok(mut s) = shared.try_borrow_mut() {
                s.page = 0;
                s.map.trail.clear();
                ui.invoke_reset_scroll();
                s.render(&ui)
            }
        }
    });
    if std::env::args().any(|a| a == "--map") {
        let mut d = state.borrow_mut();
        d.view = View::Map;
        d.overview = std::env::args().any(|a| a == "--atlas")
            || !std::env::args().any(|a| a.starts_with("--source=") || a == "--flow");
        for arg in std::env::args() {
            if let Some(name) = arg.strip_prefix("--locate=") {
                d.overview = true;
                ui.set_query(name.into());
            }
            if let Some(name) = arg.strip_prefix("--source=") {
                d.agent = Some(
                    d.cat
                        .sources
                        .iter()
                        .position(|s| s.name == name)
                        .context("未找到来源")?,
                );
            }
            if let Some(name) = arg.strip_prefix("--skill=") {
                let id = d
                    .cat
                    .entries
                    .iter()
                    .position(|e| {
                        e.name == name && d.agent.is_none_or(|a| e.refs.iter().any(|r| r.0 == a))
                    })
                    .context("未找到技能")?;
                d.map.trail.push(id);
            }
        }
    }
    if std::env::args().any(|a| a == "--cleanup") {
        let source =
            std::env::args().find_map(|arg| arg.strip_prefix("--source=").map(str::to_owned));
        if let Some(name) = &source {
            ensure!(
                cleanup::agent_name(name) == Some(name.as_str()),
                "未知 Agent"
            );
        }
        state.borrow_mut().enter_cleanup(&ui, source);
    }
    state.borrow_mut().render(&ui);
    state.borrow().refresh_update_badge(&ui);
    if std::env::args().any(|a| a == "--updates") {
        state.borrow().show_update(&ui);
    }
    let shared = state.clone();
    ui.window().on_close_requested(move || {
        if shared.try_borrow().is_ok_and(|s| s.updater.installing()) {
            slint::CloseRequestResponse::KeepWindowShown
        } else {
            slint::CloseRequestResponse::HideWindow
        }
    });
    let timer = slint::Timer::default();
    if let Some(output) = std::env::var_os("SKILLDECK_PREVIEW") {
        let weak = ui.as_weak();
        slint::Timer::single_shot(Duration::from_millis(850), move || {
            if let Some(ui) = weak.upgrade() {
                let save = || -> Result<()> {
                    let pixels = ui.window().take_snapshot()?;
                    let mut encoder = png::Encoder::new(
                        fs::File::create_new(output)?,
                        pixels.width(),
                        pixels.height(),
                    );
                    encoder.set_color(png::ColorType::Rgba);
                    encoder.set_depth(png::BitDepth::Eight);
                    encoder
                        .write_header()?
                        .write_image_data(pixels.as_bytes())?;
                    Ok(())
                };
                if let Err(e) = save() {
                    eprintln!("{e:#}");
                }
                let _ = ui.hide();
            }
        });
    } else {
        if let Some(notice) = app_update::install::take_notice() {
            dialog(
                &ui,
                "SkillDeck 软件更新结果",
                notice,
                vec![button("关闭", "close")],
            );
        }
        let weak = ui.as_weak();
        let tick = move || {
            if let Some(ui) = weak.upgrade() {
                ui.global::<P>().invoke_act("app-tick".into(), -1);
            }
        };
        slint::Timer::single_shot(Duration::from_secs(3), tick.clone());
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_secs(15 * 60),
            tick,
        );
    }
    if app_update::install::awaiting_confirmation() {
        // A visible, renderable window is the handoff point for the old helper.
        let weak = ui.as_weak();
        slint::Timer::single_shot(Duration::from_millis(450), move || {
            if let Some(ui) = weak.upgrade()
                && (ui.window().take_snapshot().is_err()
                    || app_update::install::confirm_startup().is_err())
            {
                let _ = ui.hide();
            }
        });
    }
    ui.run()?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compare_only_declared_numeric_versions() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("SKILL.md");
        fs::write(&path, "---\nversion: 1.9.0\n---\n")?;
        let before = read_version(&path).unwrap();
        fs::write(&path, "---\nversion: 'v1.10.0'\n---\n")?;
        assert!(read_version(&path).unwrap() > before);
        fs::write(&path, "---\nname: test\n---\nversion: 2.0\n")?;
        assert!(read_version(&path).is_none());
        Ok(())
    }
}
