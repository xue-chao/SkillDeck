use super::*;
use std::fmt::Write;
use std::io::Read;

const TAGS: &[(&str, &str)] = &[
    (
        "图像设计",
        "imagegen image-gen 图像 图片 绘画 设计稿 图片生成 image generation",
    ),
    (
        "视频动画",
        "ffmpeg video 视频 动画 remotion blender animation hyperframes",
    ),
    ("音频音乐", "music audio sound 音频 音乐 配音"),
    (
        "文档办公",
        "docx xlsx pptx pdf excel spreadsheet slides presentation 文档 表格 幻灯",
    ),
    (
        "代码开发",
        "code-review typescript python rust javascript refactor debugging 编程 代码 测试 github",
    ),
    ("界面设计", "frontend ui-ux web-design typography 前端 界面"),
    (
        "数据分析",
        "dataset analytics sql 数据分析 可视化 dashboard",
    ),
    ("信息检索", "research search browse 检索 搜索 调研"),
    (
        "协作通信",
        "email calendar gmail slack feishu 飞书 日历 邮件",
    ),
    (
        "系统自动化",
        "automation workflow deploy shell cli 自动化 部署",
    ),
    ("内容写作", "writing writer copywriting blog 文案 写作"),
    ("智能体工具", "skill agent plugin mcp 智能体 插件"),
];

pub fn classify(e: &catalog::Entry) -> &'static str {
    let mut buf = Vec::new();
    if let Ok(f) = fs::File::open(&e.path) {
        let _ = f.take(4096).read_to_end(&mut buf);
    }
    let meta = String::from_utf8_lossy(&buf).to_lowercase();
    let name = e.name.to_lowercase();
    let description = meta
        .lines()
        .find_map(|l| l.trim().strip_prefix("description:"))
        .unwrap_or("");
    let mut best = ("待分类", 0);
    for &(label, keys) in TAGS {
        let mut score = 0;
        for key in keys.split_whitespace() {
            if name.split(['-', '_', '.']).any(|x| x == key)
                || name == key
                || (key.len() > 5 && name.contains(key))
            {
                score += 6;
            }
            if description
                .split(|c: char| !c.is_alphanumeric())
                .any(|s| s == key)
                || (!key.is_ascii() && description.contains(key))
            {
                score += 1;
            }
        }
        if score > best.1 {
            best = (label, score)
        }
    }
    best.0
}

pub fn index(cat: &catalog::Catalog) -> Vec<&'static str> {
    let mut labels = vec!["待分类"; cat.entries.len()];
    std::thread::scope(|scope| {
        let size = cat.entries.len().div_ceil(6).max(32);
        for (chunk, out) in cat.entries.chunks(size).zip(labels.chunks_mut(size)) {
            scope.spawn(move || {
                for (entry, label) in chunk.iter().zip(out) {
                    *label = classify(entry);
                }
            });
        }
    });
    labels
}

pub fn repo(e: &catalog::Entry) -> &Path {
    e.path.parent().and_then(Path::parent).unwrap_or(&e.path)
}

#[derive(Default)]
pub struct MapState {
    pub atlas: atlas::Atlas,
    pub directory: Option<PathBuf>,
    pub trail: Vec<usize>,
    pub groups: Vec<Vec<usize>>,
}

// Each entry appears once in the central lane. An installation belongs to
// exactly one source. Narrowing by Agent restricts edges, not just skill IDs.
pub(super) struct Row {
    pub(super) id: usize,
    pub(super) refs: Vec<(usize, bool)>,
    incoming: usize,
    outgoing: usize,
}
impl Row {
    pub(super) fn soft(&self) -> usize {
        self.refs.iter().filter(|(_, soft)| *soft).count()
    }
}

pub(super) struct Selection {
    pub(super) rows: Vec<Row>,
    counts: [usize; 5],
}

pub(super) fn select(d: &Desktop, q: &str) -> Selection {
    let mut counts = [0; 5];
    let mut rows = Vec::new();
    for (id, e) in d.cat.entries.iter().enumerate() {
        if d.map
            .directory
            .as_deref()
            .is_some_and(|root| repo(e) != root)
        {
            continue;
        }
        let matches = q.is_empty()
            || d.tags[id].contains(q)
            || e.path.to_string_lossy().to_lowercase().contains(q);
        let refs: Vec<_> = e
            .refs
            .iter()
            .filter(|(a, _)| d.agent.is_none_or(|i| i == *a))
            .filter(|(a, p)| {
                matches
                    || d.cat.sources[*a].name.to_lowercase().contains(q)
                    || p.to_string_lossy().to_lowercase().contains(q)
            })
            .map(|(a, p)| (*a, d.links.contains(p)))
            .collect();
        if refs.is_empty() {
            continue;
        }
        let mut row = Row {
            id,
            refs,
            incoming: d.relations.incoming[id].len(),
            outgoing: d.relations.outgoing[id].len(),
        };
        let soft = row.soft();
        let flags = [
            true,
            soft > 0,
            soft < row.refs.len(),
            e.refs.len() > 1,
            row.incoming + row.outgoing > 0,
        ];
        for (n, yes) in counts.iter_mut().zip(flags) {
            *n += usize::from(yes)
        }
        if flags[d.tab] {
            if matches!(d.tab, 1 | 2) {
                row.refs.retain(|(_, soft)| *soft == (d.tab == 1));
            }
            rows.push(row)
        }
    }
    rows.sort_by_key(|row| {
        let e = &d.cat.entries[row.id];
        (
            std::cmp::Reverse(if d.tab == 4 {
                row.incoming + row.outgoing
            } else {
                e.refs.len()
            }),
            repo(e),
            &e.name,
        )
    });
    Selection { rows, counts }
}

fn node(col: i32, id: usize, title: String, subtitle: String, kind: i32, cmd: &str) -> MapNode {
    MapNode {
        col,
        id: id as i32,
        title: title.into(),
        subtitle: subtitle.into(),
        kind,
        cmd: cmd.into(),
        ..Default::default()
    }
}

pub fn suffix(path: &Path) -> String {
    let components: Vec<_> = path.iter().rev().take(3).collect();
    components
        .into_iter()
        .rev()
        .collect::<PathBuf>()
        .display()
        .to_string()
}

// A band only limits rendering work. It never partitions a skill's references.
const BAND: usize = 12;
fn band(d: &Desktop, rows: &[Row], groups: &mut Vec<Vec<usize>>) -> MapBand {
    use std::collections::BTreeMap;
    let mut sources = BTreeMap::<usize, Vec<(usize, bool)>>::new();
    let mut repos = Vec::new();
    let mut to_dir = Vec::new();
    for (i, r) in rows.iter().enumerate() {
        let root = repo(&d.cat.entries[r.id]);
        let k = repos
            .iter()
            .position(|&(p, _)| p == root)
            .unwrap_or_else(|| {
                repos.push((root, r.id));
                repos.len() - 1
            });
        to_dir.push(k);
        for &(source, soft) in &r.refs {
            sources.entry(source).or_default().push((i, soft))
        }
    }
    // Bundle only sources with identical incidence and edge type. Repeated
    // aliases still contribute to the count and are listed in the inspector.
    let mut lanes: Vec<(Vec<(usize, bool)>, Vec<usize>)> = vec![];
    let bundle = sources.len() > 6;
    for (a, targets) in sources {
        if bundle && let Some(l) = lanes.iter_mut().find(|l| l.0 == targets) {
            l.1.push(a);
        } else {
            lanes.push((targets, vec![a]))
        }
    }
    lanes.sort_by_key(|(targets, _)| {
        targets.iter().map(|(k, _)| k).sum::<usize>() * 100 / targets.len()
    });
    let height = rows.len().max(lanes.len()).max(1) * 48;
    let mut nodes = Vec::new();
    let mut svg = String::new();
    let green = if d.prefs.light { "#31995b" } else { "#95dc61" };
    let blue = if d.prefs.light { "#1971ad" } else { "#65bafa" };
    let point = |i: usize, n: usize| (i as f32 + 0.5) * height as f32 / n as f32;
    let mut add = |mut n: MapNode, y: f32| {
        n.pos = y / height as f32;
        nodes.push(n)
    };
    for (i, (targets, agents)) in lanes.iter().enumerate() {
        let y = point(i, lanes.len());
        let a = agents[0];
        let label = &d.cat.sources[a].name;
        let (title, id, cmd) = if agents.len() == 1 {
            (label.clone(), a, "agent")
        } else {
            groups.push(agents.clone());
            (
                format!("{}  +{}", label, agents.len() - 1),
                groups.len() - 1,
                "map-group",
            )
        };
        let soft_count = targets.iter().filter(|(_, soft)| *soft).count() * agents.len();
        let direct = targets.len() * agents.len() - soft_count;
        let subtitle = if agents.len() > 1 {
            format!(
                "{} 来源 · {} 软链 · {} 直接",
                agents.len(),
                soft_count,
                direct
            )
        } else if label.contains("插件")
            || label.starts_with("项目 ·")
            || label.starts_with("本地仓库")
        {
            suffix(&d.cat.sources[a].dir)
        } else {
            format!("{soft_count} 软链  ·  {direct} 直接")
        };
        add(
            node(0, id, title, subtitle, i32::from(soft_count > 0), cmd),
            y,
        );
        for &(k, soft) in targets {
            let (color, dash) = if soft { (blue, "5 4") } else { (green, "none") };
            let mid = point(k, rows.len());
            let _ = write!(
                svg,
                r#"<path stroke="{color}" stroke-dasharray="{dash}" d="M230 {y} C292 {y} 287 {mid} 345 {mid}"/>"#
            );
        }
    }
    for (i, &(path, id)) in repos.iter().enumerate() {
        let count = to_dir.iter().filter(|&&k| k == i).count();
        let label = d.path_label(path);
        let title = if label.chars().count() <= 25 {
            label
        } else {
            suffix(path)
        };
        add(
            node(
                2,
                id,
                title,
                format!("连接 {count} 份 · 查看目录"),
                0,
                "map-repo",
            ),
            point(i, repos.len()),
        );
    }
    for (i, r) in rows.iter().enumerate() {
        let e = &d.cat.entries[r.id];
        let mid = point(i, rows.len());
        let dest = point(to_dir[i], repos.len());
        let _ = write!(
            svg,
            r#"<path stroke="{green}" d="M655 {mid} C715 {mid} 707 {dest} 760 {dest}"/>"#
        );
        let mut n = node(
            1,
            r.id,
            e.name.clone(),
            d.tags[r.id].to_string(),
            2,
            "map-visit",
        );
        n.badge = if d.tab == 4 {
            format!("入 {}  出 {}", r.incoming, r.outgoing)
        } else if e.refs.len() > 1 {
            format!("共 {} 入口", e.refs.len())
        } else {
            String::new()
        }
        .into();
        n.related = r.incoming + r.outgoing > 0;
        add(n, mid);
    }
    MapBand {
        nodes: model(nodes),
        height: height as i32,
        wires: art::svg(
            1000,
            height as u32,
            &format!(r#"<g fill="none" stroke-width="1.5" opacity="0.82">{svg}</g>"#),
        ),
    }
}

impl Desktop {
    pub fn topology(&mut self, ui: &AppWindow, q: &str) {
        ui.set_items(model(vec![]));
        ui.set_page_info("".into());
        ui.set_can_step(self.map.trail.len() > 1);
        ui.set_focus_id(self.map.trail.last().map_or(-1, |i| *i as i32));
        if let Some(&id) = self.map.trail.last() {
            self.inspect(ui, id);
            return;
        }
        let Selection { rows, counts } = select(self, if self.overview { "" } else { q });
        ui.set_tabs(model(
            ["全部", "软链接", "直接安装", "多处安装", "技能引用"]
                .into_iter()
                .zip(counts)
                .map(|(label, n)| format!("{label}  {n}").into())
                .collect(),
        ));
        ui.set_overview(self.overview);
        ui.set_map_empty(rows.is_empty());
        if self.overview {
            self.atlas(ui, &rows, q);
        } else {
            let mut groups = vec![];
            let bands = rows
                .chunks(BAND)
                .map(|slice| band(self, slice, &mut groups))
                .collect();
            self.map.groups = groups;
            ui.set_bands(model(bands));
        }
        let scope = if let Some(a) = self.agent {
            self.cat.sources[a].name.clone()
        } else if let Some(root) = &self.map.directory {
            self.path_label(root)
        } else {
            "全部来源".into()
        };
        let dirs = rows
            .iter()
            .map(|r| repo(&self.cat.entries[r.id]))
            .collect::<HashSet<_>>()
            .len();
        let total: usize = rows.iter().map(|r| r.refs.len()).sum();
        let soft: usize = rows.iter().map(Row::soft).sum();
        let agents = rows
            .iter()
            .flat_map(|r| r.refs.iter().map(|x| x.0))
            .collect::<HashSet<_>>()
            .len();
        ui.set_map_scope(scope.into());
        ui.set_metrics(model(vec![
            format!("{agents} 个来源").into(),
            format!("{} 份技能", rows.len()).into(),
            format!("{dirs} 个实体目录").into(),
        ]));
        let mut status = format!(
            "当前范围  ·  {total} 条安装入口    {soft} 条软链接    {} 条直接安装",
            total - soft
        );
        if !self.cat.warnings.is_empty() {
            let _ = write!(
                status,
                "    ·  {} 项扫描提示，详见设置",
                self.cat.warnings.len()
            );
        }
        ui.set_status(status.into());
        ui.set_page_info(format!("{} / {} 份技能", rows.len(), self.cat.entries.len()).into());
    }

    fn inspect(&self, ui: &AppWindow, id: usize) {
        let e = &self.cat.entries[id];
        let mut refs = Vec::new();
        for (j, (a, path)) in e.refs.iter().enumerate() {
            let source = &self.cat.sources[*a];
            let soft = self.links.contains(path);
            let label = if soft { "软链" } else { "直接" };
            let mut n = node(
                0,
                j,
                source.name.clone(),
                self.path_label(path.parent().unwrap_or(path)),
                i32::from(soft),
                "map-location",
            );
            n.badge = label.into();
            refs.push(n)
        }
        refs.sort_by_key(|n| n.kind);
        let mut peers = Vec::new();
        for (ids, label, kind) in [
            (&self.relations.outgoing[id], "引用", 2),
            (&self.relations.incoming[id], "被引用", 3),
        ] {
            for &other in ids {
                let target = &self.cat.entries[other];
                let mut n = node(
                    2,
                    other,
                    target.name.clone(),
                    self.path_label(repo(target)),
                    kind,
                    "map-visit",
                );
                n.badge = label.into();
                peers.push(n)
            }
        }
        let soft = refs.iter().filter(|n| n.kind == 1).count();
        let info = format!(
            "{}  ·  {} 软链  ·  {} 直接",
            self.tags[id],
            soft,
            refs.len() - soft
        );
        ui.set_map_center(node(1, id, e.name.clone(), info, 2, "map-node"));
        ui.set_map_scope(self.path_label(&e.path).into());
        ui.set_map_refs(model(refs));
        ui.set_map_peers(model(peers));
        ui.set_status(
            "技能引用依据 SKILL.md 中的路径、/技能命令与 $名称推断，仅表示静态关联。".into(),
        );
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn project_and_central_links() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let home = tmp.path();
        let repo = home.join("central/team/paper");
        let entry = home.join("code/suite/.codex/skills");
        fs::create_dir_all(&repo)?;
        fs::create_dir_all(&entry)?;
        fs::write(
            repo.join("SKILL.md"),
            "---\ndescription: extract PDF tables\n---",
        )?;
        std::os::unix::fs::symlink(&repo, entry.join("invoice"))?;
        std::os::unix::fs::symlink("gone", entry.join("dangling"))?;
        let c = catalog::scan(home, &[("Team".into(), home.join("central"))]);
        assert_eq!(c.entries.len(), 1);
        assert_eq!(c.entries[0].refs.len(), 2);
        assert_eq!(link_index(&c, home).len(), 1);
        assert_eq!(index(&c), vec!["文档办公"]);
        assert!(c.warnings.is_empty());
        assert_eq!(c.broken.len(), 1);
        assert_eq!(c.broken[0].path, entry.join("dangling"));
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod regression {
    use super::*;
    use std::os::unix::fs::symlink;
    #[test]
    fn cursor_shows_all_eleven_even_with_thirty_four_installations() -> Result<()> {
        let root = tempfile::tempdir()?;
        let home = root.path();
        let cursor = home.join(".cursor/skills");
        fs::create_dir_all(cursor.join("local"))?;
        fs::write(cursor.join("local/SKILL.md"), "")?;
        let shared = home.join(".claude/skills");
        for i in 0..10 {
            let folder = shared.join(format!("item{i}"));
            fs::create_dir_all(&folder)?;
            fs::write(folder.join("SKILL.md"), "$local")?;
            symlink(&folder, cursor.join(format!("alias{i}")))?;
        }
        for i in 0..32 {
            let other = home.join(format!("Projects/test{i}/.codex/skills"));
            fs::create_dir_all(&other)?;
            symlink(shared.join("item0"), other.join("alias"))?;
        }
        let mut app = Desktop::load_at(home.into(), home.join("data"))?;
        let cursor_id = app
            .cat
            .sources
            .iter()
            .position(|s| s.name == "Cursor")
            .unwrap();
        app.agent = Some(cursor_id);
        let result = select(&app, "");
        assert_eq!(result.counts, [11, 10, 1, 10, 11]);
        assert_eq!(result.rows.len(), 11);
        assert_eq!(app.cat.entries[result.rows[0].id].refs.len(), 34);
        assert!(
            result
                .rows
                .iter()
                .all(|row| row.refs.len() == 1 && row.refs[0].0 == cursor_id)
        );
        assert_eq!(select(&app, "alias0").rows.len(), 1);
        app.tab = 1;
        assert_eq!(select(&app, "").rows.len(), 10);
        app.tab = 2;
        assert_eq!(select(&app, "").rows.len(), 1);
        app.tab = 0;
        app.agent = None;
        let all = select(&app, "");
        assert_eq!(all.rows[0].refs.len(), 34);
        assert_eq!(all.rows.iter().map(|r| r.refs.len()).sum::<usize>(), 53);
        assert_eq!(
            all.rows.iter().map(|r| r.id).collect::<HashSet<_>>().len(),
            11
        );
        Ok(())
    }
    #[test]
    fn indirect_link_in_manual_tree_is_not_direct() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let home = temp.path();
        let real = home.join("storage/bucket");
        fs::create_dir_all(real.join("a"))?;
        fs::write(real.join("a/SKILL.md"), "")?;
        fs::create_dir(home.join("extra"))?;
        symlink(&real, home.join("extra/alias"))?;
        let c = catalog::scan(home, &[("custom".into(), home.join("extra"))]);
        assert_eq!(
            link_index(&c, home),
            HashSet::from([home.join("extra/alias/a/SKILL.md")])
        );
        Ok(())
    }
}
