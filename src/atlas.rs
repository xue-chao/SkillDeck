use super::*;
use std::fmt::Write;
mod layout;

const WIDTH: f32 = 1000.;
const HEIGHT: f32 = 500.;
type Point = (f32, f32);

#[derive(PartialEq, Eq, Clone, Copy)]
enum Node {
    Skill(usize),
    // A directly installed skill's source and physical directory often coincide.
    Hub {
        source: Option<usize>,
        repo_entry: Option<usize>,
    },
}
#[derive(PartialEq, Eq, Clone, Copy, Debug)]
enum Kind {
    Direct,
    Soft,
    Storage,
    Reference,
}

#[derive(PartialEq, Eq, Clone, Copy)]
struct Edge {
    from: usize,
    to: usize,
    kind: Kind,
}
impl Edge {
    fn peer(self, id: usize) -> Option<usize> {
        if self.from == id {
            Some(self.to)
        } else if self.to == id {
            Some(self.from)
        } else {
            None
        }
    }
}

#[derive(Default, PartialEq)]
struct Graph {
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    owners: Vec<Option<usize>>,
}

impl Graph {
    fn build(cat: &Catalog, rows: &[topology::Row], relations: &relations::Relations) -> Self {
        let mut graph = Self::default();
        let mut hubs = HashMap::new();
        let mut skills = HashMap::new();
        let mut hub = |path: &Path, nodes: &mut Vec<Node>| {
            *hubs.entry(path.to_owned()).or_insert_with(|| {
                nodes.push(Node::Hub {
                    source: None,
                    repo_entry: None,
                });
                nodes.len() - 1
            })
        };
        for r in rows {
            let owner = hub(topology::repo(&cat.entries[r.id]), &mut graph.nodes);
            if let Node::Hub { repo_entry, .. } = &mut graph.nodes[owner] {
                *repo_entry = Some(r.id);
            }
            for &(a, _) in &r.refs {
                let idx = hub(&cat.sources[a].dir, &mut graph.nodes);
                if let Node::Hub { source, .. } = &mut graph.nodes[idx] {
                    *source = Some(a);
                }
            }
        }
        graph.owners.resize(graph.nodes.len(), None);
        for r in rows {
            let id = graph.nodes.len();
            skills.insert(r.id, id);
            graph.nodes.push(Node::Skill(r.id));
            let owner = hubs[topology::repo(&cat.entries[r.id])];
            graph.owners.push(Some(owner));
            let mut stored = false;
            for &(a, soft) in &r.refs {
                let from = hubs[&cat.sources[a].dir];
                stored |= from == owner && !soft;
                graph.edges.push(Edge {
                    from,
                    to: id,
                    kind: if soft { Kind::Soft } else { Kind::Direct },
                });
            }
            if !stored {
                graph.edges.push(Edge {
                    from: id,
                    to: owner,
                    kind: Kind::Storage,
                });
            }
        }
        for r in rows {
            for target in &relations.outgoing[r.id] {
                if let Some(&to) = skills.get(target) {
                    graph.edges.push(Edge {
                        from: skills[&r.id],
                        to,
                        kind: Kind::Reference,
                    });
                }
            }
        }
        graph
    }
}

#[derive(Clone, Copy)]
struct Camera {
    zoom: f32,
    x: f32,
    y: f32,
}
impl Default for Camera {
    fn default() -> Self {
        Self {
            zoom: 1.,
            x: 0.,
            y: 0.,
        }
    }
}
impl Camera {
    fn project(self, p: Point) -> Point {
        (p.0 * self.zoom + self.x, p.1 * self.zoom + self.y)
    }
    fn adjust(&mut self, x: f32, y: f32, delta: f32) {
        let z = (self.zoom * 2f32.powf(delta)).clamp(1., 32.);
        self.x += (x * WIDTH - self.x) * (1. - z / self.zoom);
        self.y += (y * HEIGHT - self.y) * (1. - z / self.zoom);
        self.zoom = z;
        self.clamp();
    }
    fn clamp(&mut self) {
        self.x = self.x.clamp(WIDTH * (1. - self.zoom), 0.);
        self.y = self.y.clamp(HEIGHT * (1. - self.zoom), 0.);
    }
    fn center(&mut self, p: Point) {
        self.x = WIDTH * 0.5 - self.zoom * p.0;
        self.y = HEIGHT * 0.5 - self.zoom * p.1;
        self.clamp();
    }
}

#[derive(Default)]
pub struct Atlas {
    graph: Graph,
    points: Vec<Point>,
    labels: Vec<(usize, AtlasLabel)>,
    names: Vec<String>,
    degree: Vec<usize>,
    camera: Camera,
    size: Point,
    pin: Option<usize>,
    hover: Option<usize>,
    query: String,
    hits: Vec<usize>,
    hit: usize,
}

impl Desktop {
    fn atlas_node(&self, node: Node) -> (String, String) {
        match node {
            Node::Skill(id) => {
                let e = &self.cat.entries[id];
                (e.name.clone(), self.path_label(&e.path))
            }
            Node::Hub {
                source: Some(a), ..
            } => {
                let src = &self.cat.sources[a];
                (
                    src.name.trim_start_matches("本地仓库 · ").to_string(),
                    self.path_label(&src.dir),
                )
            }
            Node::Hub {
                source: None,
                repo_entry,
            } => {
                let root = topology::repo(&self.cat.entries[repo_entry.unwrap()]);
                (topology::suffix(root), self.path_label(root))
            }
        }
    }

    pub fn atlas(&mut self, ui: &AppWindow, rows: &[topology::Row], q: &str) {
        let graph = Graph::build(&self.cat, rows, &self.relations);
        let fresh = self.map.atlas.graph != graph;
        if fresh {
            let links = graph
                .edges
                .iter()
                .map(|e| (e.from, e.to))
                .collect::<Vec<_>>();
            let points = layout::place(&graph.owners, &links);
            let names = graph
                .nodes
                .iter()
                .map(|&node| self.atlas_node(node).0)
                .collect();
            let mut degree = vec![0; points.len()];
            for (a, b) in links {
                degree[a] += 1;
                degree[b] += 1;
            }
            self.map.atlas = Atlas {
                graph,
                points,
                names,
                degree,
                size: self.map.atlas.size,
                ..Default::default()
            };
        }
        if fresh || self.map.atlas.query != q {
            let mut hits = vec![];
            if !q.is_empty() {
                for (i, &node) in self.map.atlas.graph.nodes.iter().enumerate() {
                    let (name, path) = self.atlas_node(node);
                    let name = name.to_lowercase();
                    let rank = if name == q {
                        0
                    } else if name.starts_with(q) {
                        1
                    } else if name.contains(q) {
                        2
                    } else if path.to_lowercase().contains(q)
                        || matches!(node,Node::Skill(id) if self.tags[id].contains(q) || self.cat.entries[id].refs.iter().any(|(_,p)|p.to_string_lossy().to_lowercase().contains(q)))
                    {
                        3
                    } else {
                        continue;
                    };
                    hits.push((rank, i));
                }
                hits.sort_unstable();
            }
            let a = &mut self.map.atlas;
            a.query = q.into();
            a.hits = hits.into_iter().map(|(_, i)| i).collect();
            a.hit = 0;
            a.camera = Camera::default();
            a.trace(a.hits.first().copied());
        }
        self.update_atlas(ui);
    }
    fn update_atlas(&mut self, ui: &AppWindow) {
        let a = &self.map.atlas;
        let refs = a
            .graph
            .edges
            .iter()
            .filter(|e| e.kind == Kind::Reference)
            .count();
        let summary = if a.query.is_empty() {
            format!(
                "{} 个技能  ·  {} 条图内引用",
                a.graph.owners.iter().flatten().count(),
                refs
            )
        } else if a.hits.is_empty() {
            "未找到节点，仍显示全图".into()
        } else {
            format!("匹配节点  {} / {}", a.hit + 1, a.hits.len())
        };
        ui.set_atlas_caption(summary.into());
        ui.set_atlas_matches(a.hits.len() as i32);
        let mut pin = MapNode {
            id: -1,
            ..Default::default()
        };
        let mut peers = vec![];
        if let Some(id) = a.pin {
            let node = a.graph.nodes[id];
            let (name, path) = self.atlas_node(node);
            let (action, target, label) = match node {
                Node::Skill(i) => ("map-visit", i, "查看全部安装与引用"),
                Node::Hub {
                    source: Some(i), ..
                } => ("agent", i, "查看来源安装图"),
                Node::Hub {
                    repo_entry: Some(i),
                    ..
                } => ("map-repo", i, "查看实体目录"),
                _ => unreachable!(),
            };
            pin = MapNode {
                id: target as i32,
                title: name.into(),
                subtitle: path.into(),
                cmd: action.into(),
                badge: label.into(),
                col: id as i32,
                ..Default::default()
            };
            for &e in &a.graph.edges {
                let Some(other) = e.peer(id) else { continue };
                let (kind, badge) = match e.kind {
                    Kind::Direct => (0, "直接"),
                    Kind::Soft => (1, "软链"),
                    Kind::Storage => (3, "存储"),
                    Kind::Reference if e.from == id => (2, "引用 →"),
                    Kind::Reference => (2, "← 被引"),
                };
                peers.push(MapNode {
                    id: other as i32,
                    title: a.names[other].as_str().into(),
                    badge: badge.into(),
                    kind,
                    ..Default::default()
                });
            }
            peers.sort_by_key(|p| (p.kind != 2, p.kind, p.title.to_string()));
        }
        ui.set_atlas_skill(pin);
        ui.set_atlas_peers(model(peers));
        self.map.atlas.paint(ui, self.prefs.light);
    }
    pub fn navigate(&mut self, ui: &AppWindow, action: &str, x: f32, y: f32, n: f32) {
        let light = self.prefs.light;
        let a = &mut self.map.atlas;
        match action {
            "hover" => {
                let hit = a.nearest(x, y);
                if hit != a.hover {
                    a.hover = hit;
                    ui.set_atlas_hint(
                        hit.map(|id| format!("{}  ·  {} 条连线", a.names[id], a.degree[id]))
                            .unwrap_or_default()
                            .into(),
                    );
                    a.overlay(ui, light);
                }
                return;
            }
            "peer" if a.pin.is_some() => {
                a.hover = (n >= 0. && (n as usize) < a.points.len()).then_some(n as usize);
                a.overlay(ui, light);
                return;
            }
            "resize" => {
                if x <= 0. || y <= 0. {
                    return;
                }
                a.size = (x, y);
                a.label(ui);
                a.overlay(ui, light);
                return;
            }
            "zoom" => a.camera.adjust(x, y, n),
            "pan" => {
                if a.camera.zoom == 1. {
                    return;
                }
                a.camera.x += x * WIDTH;
                a.camera.y += y * HEIGHT;
                a.camera.clamp();
            }
            "reset" => {
                a.camera = Camera::default();
                a.pin = None;
            }
            "select" => {
                a.trace(a.nearest(x, y));
            }
            "clear" => a.pin = None,
            "next" if !a.hits.is_empty() => {
                a.hit = (a.hit + 1) % a.hits.len();
                a.trace(Some(a.hits[a.hit]));
            }
            "jump" if (n as usize) < a.points.len() => {
                a.trace(Some(n as usize));
            }
            _ => return,
        }
        if matches!(action, "zoom" | "pan") {
            a.paint(ui, light);
        } else {
            self.update_atlas(ui);
        }
    }
}

impl Atlas {
    // Preserve the layout when tracing. Fit the selected node and every
    // incident edge in the viewport, including distant reference targets.
    fn trace(&mut self, id: Option<usize>) {
        self.pin = id;
        let Some(id) = id else { return };
        let (mut left, mut top) = self.points[id];
        let (mut right, mut bottom) = (left, top);
        for other in self.graph.edges.iter().filter_map(|e| e.peer(id)) {
            let (x, y) = self.points[other];
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
        }
        let scale = (WIDTH * 0.51 / (right - left)).min(HEIGHT * 0.76 / (bottom - top));
        self.camera.zoom = scale.clamp(1., 12.);
        self.camera
            .center(((left + right) / 2., (top + bottom) / 2.));
    }
    fn nearest(&self, x: f32, y: f32) -> Option<usize> {
        if !(0.0..=1.).contains(&x) || !(0.0..=1.).contains(&y) {
            return None;
        }
        let (w, h) = self.viewport();
        if let Some((i, _)) = self
            .labels
            .iter()
            .find(|(_, l)| (x - l.x).abs() * w <= l.span / 2. && (y - l.y).abs() * h <= 10.)
        {
            return Some(*i);
        }
        self.points
            .iter()
            .enumerate()
            .filter_map(|(i, &p)| {
                let (u, v) = self.camera.project(p);
                let d = (x * WIDTH - u).hypot(y * HEIGHT - v);
                (d <= self.radius(i) + 4.).then_some((i, d))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|p| p.0)
    }
    fn radius(&self, i: usize) -> f32 {
        let scale = self.camera.zoom.sqrt().min(2.);
        if self.graph.owners[i].is_none() {
            (4.2 + (self.degree[i] as f32).sqrt() * 0.32).min(7.5) * scale
        } else if self.degree[i] > 1 {
            3.0 * scale
        } else {
            2.05 * scale
        }
    }
    fn viewport(&self) -> Point {
        if self.size.0 > 0. {
            self.size
        } else {
            (WIDTH, HEIGHT)
        }
    }
    // Route labels to the margins when several endpoints share a small area.
    // Keeping the endpoints fixed lets the user follow an edge across zooms.
    fn side_labels(&mut self, neighbors: &HashSet<usize>) -> bool {
        let (w, h) = self.viewport();
        let mut peers = neighbors
            .iter()
            .map(|&i| {
                let (x, y) = self.camera.project(self.points[i]);
                (i, x, y)
            })
            .collect::<Vec<_>>();
        if peers.len() < 3
            || peers.len().div_ceil(2) as f32 * 25. > h - 16.
            || peers
                .iter()
                .any(|&(_, x, y)| !(225.0..=775.).contains(&x) || !(0.0..=HEIGHT).contains(&y))
        {
            return false;
        }
        peers.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        let half = peers.len().div_ceil(2);
        let span = (w * 0.195).min(184.);
        for (side, set) in peers.chunks_mut(half).enumerate() {
            set.sort_by(|a, b| a.2.total_cmp(&b.2));
            let step = ((h - 20.) / set.len() as f32).min(64.);
            let start = (h - step * set.len() as f32) / 2.;
            for (k, &(i, _, _)) in set.iter().enumerate() {
                let offset = (span / 2. + 10.) / w;
                self.labels.push((
                    i,
                    AtlasLabel {
                        x: if side == 0 { offset } else { 1. - offset },
                        y: (start + step * (k as f32 + 0.5)) / h,
                        span,
                        title: self.names[i].as_str().into(),
                        hub: self.graph.owners[i].is_none(),
                        picked: false,
                    },
                ));
            }
        }
        true
    }
    fn label(&mut self, ui: &AppWindow) {
        let (w, h) = self.viewport();
        let mut ids: Vec<_> = (0..self.points.len()).collect();
        let mut neighbors = HashSet::new();
        if let Some(id) = self.pin {
            neighbors.extend(self.graph.edges.iter().filter_map(|e| e.peer(id)));
        }
        ids.sort_by_key(|&i| {
            (
                Some(i) != self.pin,
                !neighbors.contains(&i),
                self.graph.owners[i].is_some(),
                std::cmp::Reverse(self.degree[i]),
            )
        });
        self.labels.clear();
        let side_labels = self.side_labels(&neighbors);
        for i in ids {
            let hub = self.graph.owners[i].is_none();
            let picked = self.pin == Some(i);
            let peer = neighbors.contains(&i);
            if self.pin.is_some() && !picked && (!peer || side_labels) {
                continue;
            }
            let dense = self.points.len() as f32 / self.camera.zoom.powi(2);
            if !peer && !picked && dense > 45. && (!hub || (dense > 250. && self.degree[i] < 12)) {
                continue;
            }
            let (x, y) = self.camera.project(self.points[i]);
            if !(0.0..=WIDTH).contains(&x) || !(0.0..=HEIGHT).contains(&y) {
                continue;
            }
            let text = &self.names[i];
            let span = (text
                .chars()
                .map(|c| if c.is_ascii() { 7.4 } else { 12. })
                .sum::<f32>()
                + 16.)
                .min(184.)
                .min(w);
            let x = (x / WIDTH * w).clamp(span / 2., (w - span / 2.).max(span / 2.));
            let y = y / HEIGHT * h;
            let offset = self.radius(i) * h / HEIGHT + 14.;
            for yy in [y - offset, y + offset] {
                if yy < 11. || yy > h - 11. {
                    continue;
                }
                if self.labels.iter().any(|(_, l)| {
                    (l.y * h - yy).abs() < 23. && (l.x * w - x).abs() < (span + l.span) / 2. + 4.
                }) {
                    continue;
                }
                self.labels.push((
                    i,
                    AtlasLabel {
                        x: x / w,
                        y: yy / h,
                        span,
                        title: text.as_str().into(),
                        hub,
                        picked,
                    },
                ));
                break;
            }
        }
        ui.set_atlas_labels(model(self.labels.iter().map(|(_, l)| l.clone()).collect()));
    }

    fn paint(&mut self, ui: &AppWindow, light: bool) {
        self.hover = None;
        ui.set_atlas_hint("".into());
        ui.set_atlas_zoom((self.camera.zoom * 100.).round() as i32);
        ui.set_atlas_image(self.draw(light, None));
        self.label(ui);
        self.overlay(ui, light);
    }
    fn overlay(&self, ui: &AppWindow, light: bool) {
        let active = self.pin.or(self.hover);
        ui.set_atlas_overlay(
            active
                .map(|id| self.draw(light, Some(id)))
                .unwrap_or_default(),
        );
    }
    fn draw(&self, light: bool, focus: Option<usize>) -> Image {
        let (green, blue, gold, violet, ink) = if light {
            ("#238449", "#0378bc", "#b0620c", "#8846da", "#151b21")
        } else {
            ("#92ec79", "#56c4ff", "#ffc068", "#c18aff", "#ffffff")
        };
        let focused = focus.is_some();
        let mut edges = [String::new(), String::new(), String::new(), String::new()];
        let mut arrows = String::new();
        let mut visible = vec![!focused; self.points.len()];
        let mut tones = HashMap::new();
        for &e in &self.graph.edges {
            if let Some(id) = focus {
                let Some(peer) = e.peer(id) else { continue };
                let tone = match e.kind {
                    Kind::Direct => green,
                    Kind::Soft => blue,
                    Kind::Reference => violet,
                    Kind::Storage => gold,
                };
                tones.insert(peer, tone);
            }
            visible[e.from] = true;
            visible[e.to] = true;
            let (x, y) = self.camera.project(self.points[e.from]);
            let (u, v) = self.camera.project(self.points[e.to]);
            if x.max(u) < 0. || x.min(u) > WIDTH || y.max(v) < 0. || y.min(v) > HEIGHT {
                continue;
            }
            let line = &mut edges[e.kind as usize];
            if e.kind == Kind::Reference {
                let (cx, cy) = (
                    (x + u) * 0.5 + (v - y) * 0.12,
                    (y + v) * 0.5 - (u - x) * 0.12,
                );
                let _ = write!(line, "M{x:.2} {y:.2} Q{cx:.2} {cy:.2} {u:.2} {v:.2}");
                let d = (u - cx).hypot(v - cy).max(0.01);
                let (dx, dy) = ((u - cx) / d, (v - cy) / d);
                let r = self.radius(e.to) + 0.5;
                let (tx, ty) = (u - r * dx, v - r * dy);
                let size = if focused || self.camera.zoom > 2. {
                    5.
                } else {
                    3.
                };
                let _ = write!(
                    arrows,
                    "M{tx} {ty}l{} {}l{} {}z",
                    size * (-dx + dy * 0.6),
                    size * (-dy - dx * 0.6),
                    -size * dy * 1.2,
                    size * dx * 1.2
                );
            } else {
                let _ = write!(line, "M{x:.2} {y:.2}L{u:.2} {v:.2}");
            }
        }
        let mut svg = String::new();
        if focused && self.pin.is_some() {
            let (w, _) = self.viewport();
            for (i, label) in &self.labels {
                if label.picked {
                    continue;
                }
                let (x, y) = self.camera.project(self.points[*i]);
                let end_x = label.x * WIDTH;
                let end_y = label.y * HEIGHT;
                if (x - end_x).abs() < label.span * WIDTH / w / 2. {
                    continue;
                }
                let end_x = end_x + (x - end_x).signum() * label.span * WIDTH / w / 2.;
                let color = tones.get(i).copied().unwrap_or(ink);
                let (alpha, width) = if self.hover == Some(*i) {
                    (1., 2.5)
                } else if color == blue {
                    (0.48, 1.1)
                } else {
                    (0.9, 1.6)
                };
                let _ = write!(
                    svg,
                    r#"<path d="M{x} {y} L{end_x} {end_y}" stroke="{color}" stroke-width="{width}" opacity="{alpha}"/>"#
                );
            }
        }
        for (kind, color, opacity, dash) in [
            (Kind::Direct, green, 0.28, "none"),
            (Kind::Storage, gold, 0.64, "none"),
            (Kind::Soft, blue, 0.32, "4 3"),
            (Kind::Reference, violet, 0.82, "none"),
        ] {
            let d = &edges[kind as usize];
            if d.is_empty() {
                continue;
            }
            let alpha = if focused { 0.96 } else { opacity };
            let width = if focused {
                1.8
            } else if kind == Kind::Direct {
                0.85
            } else {
                1.2
            };
            let _ = write!(
                svg,
                r#"<path d="{d}" fill="none" stroke="{color}" stroke-width="{width}" stroke-opacity="{alpha}" stroke-dasharray="{dash}"/>"#
            );
        }
        if !arrows.is_empty() {
            let _ = write!(svg, r#"<path d="{arrows}" fill="{violet}"/>"#);
        }
        let mut dots = String::new();
        let mut hubs = String::new();

        for (i, &p) in self.points.iter().enumerate() {
            if !visible[i] {
                continue;
            }
            let (x, y) = self.camera.project(p);
            let r = self.radius(i);
            if x < -r || x > WIDTH + r || y < -r || y > HEIGHT + r {
                continue;
            }
            if self.graph.owners[i].is_none() {
                let _ = write!(hubs, "M{x:.2} {:.2}l{r} {r}l-{r} {r}l-{r} -{r}z", y - r);
            } else {
                let _ = write!(
                    dots,
                    "M{:.2} {y:.2}a{r} {r} 0 1 0 {} 0a{r} {r} 0 1 0 -{} 0z",
                    x - r,
                    2. * r,
                    2. * r
                );
            }
        }
        for (path, color) in [(dots, green), (hubs, gold)] {
            if !path.is_empty() {
                let _ = write!(svg, r#"<path d="{path}" fill="{color}"/>"#);
            }
        }
        if let Some(i) = focus {
            if let Some(peer) = self
                .hover
                .filter(|&j| self.pin.is_some() && tones.contains_key(&j))
            {
                let (u, v) = self.camera.project(self.points[peer]);
                let _ = write!(
                    svg,
                    r#"<circle cx="{u}" cy="{v}" r="{}" fill="none" stroke="{ink}" stroke-width="2"/>"#,
                    self.radius(peer) + 4.
                );
            }
            let (x, y) = self.camera.project(self.points[i]);
            let _ = write!(
                svg,
                r#"<circle cx="{x}" cy="{y}" r="{}" fill="none" stroke="{ink}" stroke-width="1.6"/>"#,
                self.radius(i) + 3.
            );
        }
        art::svg(1000, 500, &svg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    #[test]
    fn network_preserves_aliases_external_targets_and_direction() -> Result<()> {
        let root = tempfile::tempdir()?;
        let home = root.path().canonicalize()?;
        let hub = home.join(".codex/skills");
        let store = home.join("external/central");
        for dir in [hub.join("first"), hub.join("last"), store.clone()] {
            fs::create_dir_all(&dir)?;
            fs::write(dir.join("SKILL.md"), "")?;
        }
        fs::write(hub.join("first/SKILL.md"), "$last")?;
        for alias in ["alias1", "alias2"] {
            std::os::unix::fs::symlink(&store, hub.join(alias))?;
        }
        let d = Desktop::load_at(home.clone(), home.join("data"))?;
        let rows = topology::select(&d, "").rows;
        let g = Graph::build(&d.cat, &rows, &d.relations);
        assert_eq!(g.owners.iter().flatten().count(), 3);
        assert_eq!(g.nodes.len(), 5);
        let count = |k| g.edges.iter().filter(|e| e.kind == k).count();
        assert_eq!(count(Kind::Soft), 2);
        assert_eq!(count(Kind::Direct), 2);
        assert_eq!(count(Kind::Storage), 1);
        assert_eq!(count(Kind::Reference), 1);
        let edge = g.edges.iter().find(|e| e.kind == Kind::Reference).unwrap();
        assert_eq!(d.atlas_node(g.nodes[edge.from]).0, "first");
        assert_eq!(d.atlas_node(g.nodes[edge.to]).0, "last");
        let layout = layout::place(
            &g.owners,
            &g.edges.iter().map(|e| (e.from, e.to)).collect::<Vec<_>>(),
        );
        let mut a = Atlas {
            graph: g,
            points: layout,
            ..Default::default()
        };
        for i in 0..a.points.len() {
            a.trace(Some(i));
            for neighbor in a.graph.edges.iter().filter_map(|e| e.peer(i)) {
                let (x, y) = a.camera.project(a.points[neighbor]);
                assert!((0.0..=WIDTH).contains(&x) && (0.0..=HEIGHT).contains(&y));
            }
        }
        Ok(())
    }

    #[test]
    fn zoom_keeps_the_pointer_over_the_same_skill_and_can_reset() {
        let point = (730., 190.);
        let mut c = Camera::default();
        for step in [1., 1., 0.5, -1., -5.] {
            c.adjust(point.0 / WIDTH, point.1 / HEIGHT, step);
            let (x, y) = c.project(point);
            assert!((x - point.0).abs() < 0.001 && (y - point.1).abs() < 0.001);
        }
        assert_eq!(c.zoom, 1.);
        assert_eq!(c.project((0., 0.)), (0., 0.));
    }
}
