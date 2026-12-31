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
        "ffmpeg video 视频 动画 remotion blender animation",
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

fn coord(i: usize, len: usize) -> f32 {
    (i as f32 + 0.5) / len as f32
}

impl Desktop {
    pub fn topology(&mut self, ui: &AppWindow, q: &str) {
        let mut counts = [0; 4];
        let mut entries = Vec::new();
        for (id, e) in self.cat.entries.iter().enumerate() {
            let flags = [
                true,
                e.refs.iter().any(|(_, p)| self.links.contains(p)),
                e.refs.iter().any(|(_, p)| !self.links.contains(p)),
                e.refs.len() > 1,
            ];
            if self.agent.is_some_and(|a| !e.refs.iter().any(|r| r.0 == a)) {
                continue;
            }
            if !q.is_empty()
                && !self.tags[id].contains(q)
                && !e.path.to_string_lossy().to_lowercase().contains(q)
                && !e.refs.iter().any(|(i, p)| {
                    self.cat.sources[*i].name.to_lowercase().contains(q)
                        || p.to_string_lossy().to_lowercase().contains(q)
                })
            {
                continue;
            }
            for (n, yes) in counts.iter_mut().zip(flags) {
                *n += usize::from(yes)
            }
            if flags[self.tab] {
                entries.push(id)
            }
        }
        entries.sort_by_key(|i| {
            let e = &self.cat.entries[*i];
            (
                !e.refs.iter().any(|(_, p)| self.links.contains(p)),
                std::cmp::Reverse(e.refs.len()),
                repo(e),
                &e.name,
            )
        });
        ui.set_tabs(model(
            ["全部", "含软链接", "含实体", "多处引用"]
                .into_iter()
                .zip(counts)
                .map(|(t, n)| format!("{t}  {n}").into())
                .collect(),
        ));
        let mut pages = vec![Vec::new()];
        let mut seen = HashSet::new();
        for &i in &entries {
            for (j, (a, _)) in self.cat.entries[i].refs.iter().enumerate() {
                if (j == 0 && pages.last().unwrap().len() >= 6)
                    || (!seen.contains(a) && seen.len() >= 7)
                {
                    pages.push(Vec::new());
                    seen.clear();
                }
                seen.insert(*a);
                let page = pages.last_mut().unwrap();
                if page.last().map(|(id, _)| *id) != Some(i) {
                    page.push((i, Vec::new()));
                }
                page.last_mut().unwrap().1.push(j);
            }
        }
        self.pages = pages.len();
        self.page = self.page.min(self.pages - 1);
        let page = &pages[self.page];
        let mut agents = Vec::new();
        let mut repos = Vec::new();
        for &(id, ref refs) in page {
            let e = &self.cat.entries[id];
            for j in refs {
                let a = e.refs[*j].0;
                if !agents.contains(&a) {
                    agents.push(a)
                }
            }
            if !repos
                .iter()
                .any(|&i: &usize| repo(&self.cat.entries[i]) == repo(e))
            {
                repos.push(id)
            }
        }
        let mut lines = String::new();
        let mut nodes = Vec::new();
        let mut node = |col: i32, id: usize, y: f32, label: String, sub: String| {
            nodes.push(MapNode {
                col,
                id: id as i32,
                pos: y,
                title: label.into(),
                subtitle: sub.into(),
            })
        };
        for (k, &a) in agents.iter().enumerate() {
            let s = &self.cat.sources[a];
            node(
                0,
                a,
                coord(k, agents.len()),
                s.name.clone(),
                format!("{} 条安装记录", s.count),
            );
        }
        for (k, &id) in repos.iter().enumerate() {
            let root = repo(&self.cat.entries[id]);
            let n = self.cat.entries.iter().filter(|e| repo(e) == root).count();
            let path = self.path_label(root);
            let short = path
                .split('/')
                .rev()
                .take(2)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect::<Vec<_>>()
                .join("/");
            node(
                2,
                id,
                coord(k, repos.len()),
                short,
                format!("{n} 份实体 · 点击定位"),
            );
        }
        let green = if self.prefs.light {
            "#248548"
        } else {
            "#a2f85c"
        };
        let blue = if self.prefs.light {
            "#1476b8"
        } else {
            "#66bffd"
        };
        for (k, (id, refs)) in page.iter().enumerate() {
            let e = &self.cat.entries[*id];
            let y = coord(k, page.len());
            let mid = y * 600.;
            let target = coord(
                repos
                    .iter()
                    .position(|&i| repo(&self.cat.entries[i]) == repo(e))
                    .unwrap(),
                repos.len(),
            ) * 600.;
            let _ = write!(
                lines,
                r#"<path stroke="{green}" d="M 630 {mid} C 700 {mid} 680 {target} 750 {target}"/>"#
            );
            let soft = e
                .refs
                .iter()
                .filter(|(_, path)| self.links.contains(path))
                .count();
            for &j in refs {
                let (a, path) = &e.refs[j];
                let from = coord(agents.iter().position(|i| i == a).unwrap(), agents.len()) * 600.;
                let (color, dash) = if self.links.contains(path) {
                    (blue, "6 5")
                } else {
                    (green, "none")
                };
                let _ = write!(
                    lines,
                    r#"<path stroke="{color}" stroke-dasharray="{dash}" d="M 210 {from} C 280 {from} 290 {mid} 350 {mid}"/>"#
                );
            }
            node(
                1,
                *id,
                y,
                e.name.clone(),
                format!(
                    "{}  ·  共 {} 软链  {} 实体",
                    self.tags[*id],
                    soft,
                    e.refs.len() - soft
                ),
            );
        }
        ui.set_network(art::svg(
            1000,
            600,
            &format!(r#"<g fill="none" stroke-width="2">{lines}</g>"#),
        ));
        ui.set_nodes(model(nodes));
        ui.set_page_info(
            format!(
                "{} 份技能    {} / {}",
                entries.len(),
                self.page + 1,
                self.pages
            )
            .into(),
        );
        ui.set_status(
            format!(
                "共 {} 条软链接 · {} 个实体目录 · {} ms   |   点击技能查看完整路径",
                self.links.len(),
                self.cat
                    .entries
                    .iter()
                    .map(repo)
                    .collect::<HashSet<_>>()
                    .len(),
                self.scan_ms
            )
            .into(),
        );
        ui.set_items(model(vec![]));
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
        assert_eq!(c.warnings.len(), 1);
        Ok(())
    }
}
