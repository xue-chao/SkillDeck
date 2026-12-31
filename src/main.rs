#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod art;
mod display;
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
    ui.set_dialog(title.into());
    ui.set_body(body.into());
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
    extras: Vec<(String, PathBuf)>,
    favorites: HashSet<PathBuf>,
    updates: Option<PathBuf>,
}
#[derive(Default, PartialEq, Copy, Clone)]
enum View {
    #[default]
    Library,
    Analysis,
    Sources,
    Trash,
}
enum Change {
    Remove(PathBuf),
    Update(PathBuf, PathBuf),
    Restore(i64),
}
struct Desktop {
    home: PathBuf,
    db_file: PathBuf,
    db: Connection,
    prefs: Settings,
    cat: Catalog,
    history: Vec<manage::Backup>,
    stats: HashMap<PathBuf, usage::Stat>,
    upgrades: HashMap<usize, PathBuf>,
    view: View,
    agent: Option<usize>,
    days: u32,
    tab: usize,
    sort: usize,
    page: usize,
    pages: usize,
    selected: usize,
    pending: Option<Change>,
    status: String,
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
            history: vec![],
            stats: HashMap::new(),
            upgrades: HashMap::new(),
            view: View::Library,
            agent: None,
            days: 30,
            tab: 0,
            sort: 0,
            page: 0,
            pages: 1,
            selected: 0,
            pending: None,
            status: String::new(),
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
            usage::stats(&self.db, self.days)?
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
        self.agent = self
            .cat
            .sources
            .iter()
            .position(|s| Some(&s.dir) == active.as_ref());
        self.history = manage::history(&self.db)?;
        self.load_stats()?;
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
        Ok(())
    }
    fn import(&mut self, ui: &AppWindow) {
        if self.importing || !self.prefs.enabled {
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
        self.tab = 0;
        self.page = 0;
        ui.set_query("".into());
        ui.invoke_reset_scroll()
    }
    fn settings(&self, ui: &AppWindow) {
        let mut opts = vec![
            button(
                if self.prefs.enabled {
                    "暂停使用统计"
                } else {
                    "接入本地使用统计"
                },
                "stats",
            ),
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
            text.push_str("\n");
            text.push_str(&self.cat.warnings.join("\n"))
        }
        dialog(ui, "设置与数据", text, opts)
    }

    fn details(&mut self, ui: &AppWindow, id: usize) -> Result<()> {
        match self.view {
            View::Trash => {
                let b = &self.history[id];
                self.pending = Some(Change::Restore(b.id));
                dialog(
                    ui,
                    "还原备份",
                    format!(
                        "原始路径\n{}\n\n如果原位置已有技能，请先将当前版本移入回收站。不会覆盖已有文件。",
                        self.path_label(&b.original)
                    ),
                    vec![choice("确认还原", "apply", 0, 2), button("取消", "close")],
                );
            }
            View::Sources => {
                let s = &self.cat.sources[id];
                let actions = if s.dir.is_dir() {
                    vec![choice("查看技能", "agent", id as i32, 2)]
                } else {
                    vec![choice("关联本地技能目录", "bind", id as i32, 2)]
                };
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
                    format!(
                        "近 {} 天    {} 次调用    会话召回率 {:.1}%\n{} / {} 个相关会话使用过此技能。最近调用 {}。\n\n仅统计已识别的请求，按技能文件合并来源。",
                        self.days,
                        st.calls,
                        st.hits as f64 * 100. / st.sessions.max(1) as f64,
                        st.hits,
                        st.sessions,
                        display::recent(st.last)
                    )
                } else {
                    "用量未知。没有可用的会话统计，不能判断该技能是否闲置。".to_string()
                };
                text.push_str(&format!(
                    "\n\n{} 个安装位置 · 选择一个位置进行更新或移除。",
                    e.refs.len()
                ));
                let mut options = vec![button(
                    if self.prefs.favorites.contains(&e.path) {
                        "★  取消收藏"
                    } else {
                        "☆  添加收藏"
                    },
                    "fav",
                )];
                for (i, (source, path)) in e.refs.iter().enumerate() {
                    let s = &self.cat.sources[*source];
                    let label = if is_link(path) { "链接" } else { "本地" };
                    options.push(choice(
                        format!("{}  ·  {}  ·  {}", s.name, label, self.path_label(path)),
                        "location",
                        i as i32,
                        1,
                    ));
                }
                if stat.is_some_and(|st| st.calls > 0) {
                    options.push(choice("查看每日调用记录", "daily", id as i32, 1));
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
        let mut opts = vec![choice("在文件管理器中显示", "show", n as i32, 1)];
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
            ensure!(e.refs.len() == 1 || is_link(path), "共享源不可直接移除");
            dialog(
                ui,
                "确认移除",
                format!(
                    "{}\n\n{}。可以从回收站还原。",
                    self.path_label(path),
                    if is_link(path) {
                        "只移除此安装链接，保留源文件"
                    } else {
                        "将技能目录移入回收站"
                    }
                ),
                vec![choice("确认移除", "apply", 0, 3), button("取消", "close")],
            );
            self.pending = Some(Change::Remove(path.clone()));
        }
        Ok(())
    }
    fn apply(&mut self, ui: &AppWindow) -> Result<()> {
        let op = self.pending.take().context("操作已过期")?;
        match &op {
            Change::Remove(p) | Change::Update(p, _) => {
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
                    _ => manage::remove(&self.db, p)?,
                }
            }
            Change::Restore(id) => manage::restore(&self.db, *id)?,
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
            "view" => {
                self.view = match n {
                    1 => View::Analysis,
                    2 => View::Sources,
                    3 => View::Trash,
                    _ => View::Library,
                };
                self.agent = None;
                self.reset(ui);
            }
            "agent" => {
                close(ui);
                if !self.cat.sources[n].dir.is_dir() {
                    let s = &self.cat.sources[n];
                    dialog(
                        ui,
                        &s.name,
                        "暂未找到本地技能目录。请选择包含各技能子文件夹的目录。豆包工作请选 .user_skills。",
                        vec![choice("选择技能目录", "bind", arg, 2)],
                    );
                    return Ok(());
                }
                self.agent = Some(n);
                self.view = View::Library;
                self.reset(ui);
            }
            "clear" => self.reset(ui),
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
                let (msg, verb) = if self.prefs.enabled {
                    (
                        "暂停后不再读取日志，已导入的统计留在本地数据库中。",
                        "暂停统计",
                    )
                } else {
                    (
                        "开启后会在本机读取 Codex 和 Claude Code 的 JSONL 会话日志，以及 ~/.skilldeck/events.jsonl。仅保存匹配路径、时间与会话标识摘要，不保存对话正文。\n\n会话召回率 = 发生过调用的会话数 ÷ 相关来源的已记录会话数。只识别明确的技能请求，实际用量可能更高。其他 Agent 需写入标准事件。\n\n首次开启和点击扫描时增量导入日志。",
                        "启用并导入",
                    )
                };
                dialog(
                    ui,
                    "本地使用统计",
                    msg,
                    vec![choice(verb, "toggle", 0, 2), button("取消", "close")],
                );
                return Ok(());
            }
            "toggle" => {
                ensure!(!self.importing, "请等待本轮导入完成");
                self.prefs.enabled = !self.prefs.enabled;
                self.save()?;
                close(ui);
                self.load_stats()?;
                self.import(ui);
            }
            "scan" => {
                self.scan()?;
                self.import(ui);
                if !self.cat.warnings.is_empty() {
                    dialog(
                        ui,
                        "部分目录未读取",
                        self.cat.warnings.join("\n"),
                        vec![button("知道了", "close")],
                    )
                }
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
            }
            "add" | "bind" => {
                if let Some(path) = pick("选择包含各技能子目录的文件夹") {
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
                    self.view = View::Library;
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
            "tab" => {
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
                    display::SORTS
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

fn main() -> Result<()> {
    let state = Rc::new(RefCell::new(Desktop::load()?));
    if std::env::args().any(|s| s == "--sync") {
        let mut s = state.borrow_mut();
        let mut db = connect(&s.db_file)?;
        for msg in usage::ingest(&mut db, &s.home, &s.cat)? {
            eprintln!("{msg}")
        }
        s.prefs.enabled = true;
        s.save()?;
        s.load_stats()?;
        println!(
            "{} skills with session data, {} calls in 30 days",
            s.stats.len(),
            s.stats.values().map(|x| x.calls).sum::<u64>()
        );
        return Ok(());
    }
    if std::env::args().any(|s| s == "--scan") {
        let s = state.borrow();
        for source in &s.cat.sources {
            if source.count > 0 {
                println!("{}\t{}", source.name, source.count)
            }
        }
        println!(
            "{} distinct skills, {} warnings",
            s.cat.entries.len(),
            s.cat.warnings.len()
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
    ui.on_search(move |_| {
        if let Some(ui) = weak.upgrade() {
            if let Ok(mut s) = shared.try_borrow_mut() {
                s.page = 0;
                ui.invoke_reset_scroll();
                s.render(&ui)
            }
        }
    });
    state.borrow_mut().render(&ui);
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
