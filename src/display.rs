use super::*;
use std::cmp::Reverse;
pub const SORTS: [&str; 6] = [
    "估算请求 ↓",
    "估算请求 ↑",
    "覆盖率 ↓",
    "覆盖率 ↑",
    "最近记录",
    "名称 A-Z",
];
const PAGE: usize = 18;
fn tint(i: usize) -> slint::Color {
    slint::Color::from_argb_encoded(
        [
            0xffbc9bff, 0xff70e6bc, 0xff72beff, 0xff92ec61, 0xffffb262, 0xff91caee, 0xffea91ce,
        ][i % 7],
    )
}
pub fn recent(t: i64) -> String {
    if t == 0 {
        return "无记录".into();
    }
    let minutes = (Local::now().timestamp() - t).max(0) / 60;
    match minutes {
        0 => "刚刚".into(),
        1..60 => format!("{minutes} 分钟前"),
        60..1440 => format!("{} 小时前", minutes / 60),
        _ => format!("{} 天前", minutes / 1440),
    }
}
fn source_mark(name: &str) -> String {
    match name {
        "千问办公" => "✧",
        "WorkBuddy" => "W",
        "豆包工作" => "豆",
        "QClaw" => "◉",
        "Codex" => ">_",
        "Qoder" | "Qoder CN" | "QoderWork" => "Q",
        "Claude Code" => "✳",
        "Cursor" => "◈",
        "Gemini CLI" => "✦",
        "CodeBuddy" => "C",
        "GitHub Copilot" => "GH",
        _ => return name.chars().take(1).collect(),
    }
    .into()
}
fn matches(name: &str, query: &str) -> bool {
    let alias = match name {
        "千问办公" => "qwenwork qwen work cn qianwen 国产办公",
        "WorkBuddy" => "workbuydi work buddy 腾讯 国产办公",
        "豆包工作" => "豆包办公 doubaowork doubao work 国产办公",
        "QoderWork" | "QClaw" => "国产办公",
        _ => "",
    };
    name.to_lowercase().contains(query) || alias.contains(query)
}
impl Desktop {
    pub(super) fn sorts(&self) -> [&'static str; 6] {
        if self.prefs.native {
            [
                "触发轮次 ↓",
                "触发轮次 ↑",
                "会话数 ↓",
                "会话数 ↑",
                "最近触发",
                "名称 A-Z",
            ]
        } else {
            SORTS
        }
    }
    fn side(&self, ui: &AppWindow) {
        let menus = [
            ("技能库", "◇", self.cat.entries.len()),
            ("使用分析", "↗", 0),
            (
                "来源管理",
                "≡",
                self.cat.sources.iter().filter(|s| s.dir.is_dir()).count(),
            ),
            ("回收站", "♲", self.history.len()),
            ("关系图谱", "⌘", 0),
            ("链接与清理", "↗", self.cat.broken.len()),
        ];
        ui.set_menus(model(
            menus
                .iter()
                .enumerate()
                .map(|(i, (name, mark, count))| SourceRow {
                    id: i as i32,
                    name: (*name).into(),
                    badge: (*mark).into(),
                    count: if *count > 0 {
                        count.to_string().into()
                    } else {
                        Default::default()
                    },
                    ..Default::default()
                })
                .collect(),
        ));
        let sources = self
            .cat
            .sources
            .iter()
            .enumerate()
            .map(|(i, s)| SourceRow {
                id: i as i32,
                name: s.name.clone().into(),
                badge: source_mark(&s.name).into(),
                path: s.dir.display().to_string().into(),
                tint: tint(i),
                heading: match s.name.as_str() {
                    "千问办公" => "国产办公",
                    "Codex" => "开发工具",
                    "共享目录" => "更多来源",
                    _ => "",
                }
                .into(),
                count: if s.count == 0 && !s.dir.is_dir() {
                    "待关联".into()
                } else {
                    s.count.to_string().into()
                },
            })
            .collect();
        ui.set_sources(model(sources));
    }
    pub fn render(&mut self, ui: &AppWindow) {
        ui.global::<P>().set_light(self.prefs.light);
        self.side(ui);
        ui.set_view(self.view as i32);
        ui.set_grid(self.prefs.grid);
        ui.set_agent(self.agent.map_or(-1, |i| i as i32));
        ui.set_enabled_stats(self.prefs.enabled);
        ui.set_current_tab(self.tab as i32);
        ui.set_agent_cleanable(
            self.agent
                .is_some_and(|idx| cleanup::agent_name(&self.cat.sources[idx].name).is_some()),
        );
        let title = self.cleanup_title();
        ui.set_heading(
            match self.view {
                View::Library => self.agent.map_or("技能库", |i| &self.cat.sources[i].name),
                View::Analysis => "使用分析",
                View::Sources => "来源管理",
                View::Trash => "回收站",
                View::Map => "关系图谱",
                View::Cleanup => &title,
            }
            .into(),
        );
        ui.set_native_mode(self.prefs.native);
        ui.set_sort(self.sorts()[self.sort].into());
        ui.set_span(format!("近 {} 天", self.days).into());
        ui.set_status(if self.importing {
            "正在后台同步本地统计…".into()
        } else {
            self.status.clone().into()
        });
        let query = ui.get_query().to_lowercase();
        let q = query.trim();
        if self.view == View::Map {
            self.topology(ui, q);
            return;
        }
        let (tabs, items) = match self.view {
            View::Cleanup => self.cleanup_list(ui, q),
            View::Sources => {
                let mut counts = [0; 3];
                let mut out = vec![];
                for (i, s) in self.cat.sources.iter().enumerate() {
                    if !matches(&s.name, q) && !s.dir.to_string_lossy().to_lowercase().contains(q) {
                        continue;
                    }
                    let ready = s.dir.is_dir();
                    let tab = if ready { 1 } else { 2 };
                    counts[0] += 1;
                    counts[tab] += 1;
                    if self.tab != 0 && self.tab != tab {
                        continue;
                    }
                    out.push(SkillRow {
                        id: i as i32,
                        name: s.name.clone().into(),
                        agent: self.path_label(&s.dir).into(),
                        mark: source_mark(&s.name).into(),
                        operation: if cleanup::agent_name(&s.name).is_some() {
                            "查找清理"
                        } else {
                            ""
                        }
                        .into(),
                        tint: tint(i),
                        recent: if ready {
                            format!("{} 条记录", s.count).into()
                        } else {
                            "待关联".into()
                        },
                        ..Default::default()
                    });
                }
                (tab_names(&["全部来源", "已关联", "待关联"], &counts), out)
            }
            View::Trash => {
                let mut out = vec![];
                let mut counts = [0; 3];
                for (i, b) in self.history.iter().enumerate() {
                    let name = if b.exact {
                        Some(b.original.as_path())
                    } else {
                        b.original.parent()
                    }
                    .and_then(Path::file_name)
                    .unwrap_or_default()
                    .to_string_lossy();
                    if !b.original.to_string_lossy().to_lowercase().contains(q) {
                        continue;
                    }
                    let tab = if b.updated { 2 } else { 1 };
                    counts[0] += 1;
                    counts[tab] += 1;
                    if self.tab != 0 && self.tab != tab {
                        continue;
                    }
                    let stamp = DateTime::from_timestamp(b.timestamp, 0)
                        .map(|d| d.with_timezone(&Local).format("%m-%d %H:%M").to_string())
                        .unwrap_or_default();
                    out.push(SkillRow {
                        id: i as i32,
                        name: name.as_ref().into(),
                        agent: self.path_label(&b.original).into(),
                        mark: if b.updated { "↑" } else { "↶" }.into(),
                        tint: tint(i),
                        recent: format!("{stamp}   还原").into(),
                        ..Default::default()
                    });
                }
                (
                    tab_names(&["全部备份", "已移除", "更新或修复前"], &counts),
                    out,
                )
            }
            _ => self.library(ui, q),
        };
        let len = items.len();
        self.pages = len.div_ceil(PAGE).max(1);
        self.page = self.page.min(self.pages - 1);
        let paged = items
            .into_iter()
            .skip(self.page * PAGE)
            .take(PAGE)
            .map(|mut s| {
                if matches!(self.view, View::Library | View::Analysis) {
                    s.operation = self.skill_operation(s.id as usize).into();
                    if let Some(st) = self.stats.get(&self.cat.entries[s.id as usize].path) {
                        s.trend = art::plot(&st.daily, self.prefs.light, false)
                    }
                }
                s
            })
            .collect();
        ui.set_tabs(model(tabs));
        ui.set_items(model(paged));
        ui.set_page_info(format!("共 {len} 项    {} / {}", self.page + 1, self.pages).into());
    }
    fn library(&self, ui: &AppWindow, q: &str) -> (Vec<SharedString>, Vec<SkillRow>) {
        let mut daily = vec![0u32; self.days as usize];
        let mut active = 0;
        let mut known = 0;
        let mut calls = 0;
        let mut source_ids = HashSet::new();
        let mut total = 0;
        let mut counts = [0; 5];
        let mut rows = vec![];
        for (id, e) in self.cat.entries.iter().enumerate() {
            let source = if let Some(i) = self.agent {
                if !e.refs.iter().any(|r| r.0 == i) {
                    continue;
                }
                i
            } else {
                e.refs[0].0
            };
            if !self.tags[id].contains(q)
                && !e.name.to_lowercase().contains(q)
                && !e.refs.iter().any(|(i, p)| {
                    matches(&self.cat.sources[*i].name, q)
                        || p.parent()
                            .and_then(Path::file_name)
                            .is_some_and(|x| x.to_string_lossy().to_lowercase().contains(q))
                })
            {
                continue;
            }
            for (i, _) in &e.refs {
                if self.agent.is_none_or(|idx| idx == *i) {
                    source_ids.insert(*i);
                }
            }
            total += 1;
            let st = self.stats.get(&e.path).filter(|s| s.sessions > 0);
            let star = self.prefs.favorites.contains(&e.path);
            let upgrade = self.upgrades.contains_key(&id);
            if let Some(s) = st {
                known += 1;
                active += usize::from(s.calls > 0);
                calls += s.calls;
                for (v, k) in daily.iter_mut().zip(&s.daily) {
                    *v += k
                }
            }
            let flags = [
                true,
                star,
                st.is_some_and(|s| s.calls == 0),
                upgrade,
                st.is_none(),
            ];
            for (n, yes) in counts.iter_mut().zip(flags) {
                *n += usize::from(yes);
            }
            if !flags[self.tab] {
                continue;
            }
            let ratio = st
                .filter(|_| !self.prefs.native)
                .map(|s| s.hits as f64 / s.sessions as f64);
            let agent = &self.cat.sources[source].name;
            let more = e.refs.len() - 1;
            let row = SkillRow {
                id: id as i32,
                name: e.name.clone().into(),
                agent: if more > 0 {
                    format!("{agent} +{more}").into()
                } else {
                    agent.clone().into()
                },
                star,
                upgrade,
                mark: ["</>", "$_", "✧", "{}", "◇", "✎", "⌘"][id % 7].into(),
                tint: tint(id),
                calls: st.map_or_else(|| "—".into(), |s| s.calls.to_string().into()),
                rate: if self.prefs.native {
                    st.map_or_else(|| "—".into(), |s| s.sessions.to_string().into())
                } else {
                    ratio.map_or_else(|| "—".into(), |v| format!("{:.1}%", 100. * v).into())
                },
                ratio: ratio.unwrap_or_default() as f32,
                operation: Default::default(),
                repairable: false,
                trend: Image::default(),
                recent: st.map_or_else(|| "未知".into(), |s| recent(s.last).into()),
            };
            let score = st.map_or(0, |s| match self.sort {
                0 | 1 => s.calls,
                2 | 3 if self.prefs.native => s.sessions,
                2 | 3 => (ratio.unwrap_or_default() * 1e9) as u64,
                4 => s.last as u64,
                _ => 0,
            });
            rows.push((row, st.is_none() && self.sort != 5, score));
        }
        rows.sort_by(|(a, ua, x), (b, ub, y)| {
            ua.cmp(ub)
                .then_with(|| {
                    if self.sort % 2 == 0 {
                        Reverse(x).cmp(&Reverse(y))
                    } else {
                        x.cmp(y)
                    }
                })
                .then_with(|| a.name.as_str().cmp(b.name.as_str()))
        });
        let display_count = |v: u64| {
            if known > 0 {
                v.to_string()
            } else {
                "—".into()
            }
        };
        ui.set_metrics(model(vec![
            total.to_string().into(),
            format!("来自 {} 个目录", source_ids.len()).into(),
            display_count(calls).into(),
            if known > 0 {
                format!("日均 {:.1} 次", calls as f64 / self.days as f64).into()
            } else {
                "暂无调用记录".into()
            },
            display_count(active as u64).into(),
            if known > 0 {
                format!("{} 个用量未知", total - known).into()
            } else {
                "尚无统计样本".into()
            },
        ]));
        if self.view == View::Analysis {
            ui.set_graph(art::plot(&daily, self.prefs.light, true));
            ui.set_graph_caption(if known > 0 {
                format!(
                    "近 {} 天    ·    单日峰值 {} 次    ·    {} 个技能有记录",
                    self.days,
                    daily.iter().max().unwrap_or(&0),
                    known
                )
                .into()
            } else {
                "接入本地统计后显示趋势".into()
            });
        }
        (
            tab_names(&["全部", "已收藏", "无记录", "可更新", "未知"], &counts),
            rows.into_iter().map(|r| r.0).collect(),
        )
    }
}
fn tab_names(labels: &[&str], counts: &[usize]) -> Vec<SharedString> {
    labels
        .iter()
        .zip(counts)
        .map(|(l, n)| format!("{l}  {n}").into())
        .collect()
}
