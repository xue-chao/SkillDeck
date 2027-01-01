use std::f32::consts::PI;

type Point = (f32, f32);
const CENTER: Point = (500., 250.);
const GOLDEN_ANGLE: f32 = 2.3999631;

fn spoke_radius(index: usize) -> f32 {
    (index as f32 + 3.7).sqrt() * 0.65
}

fn centroid(points: impl Iterator<Item = Point>) -> Option<Point> {
    let mut sum = (0., 0.);
    let mut n = 0.;
    for (x, y) in points {
        sum.0 += x;
        sum.1 += y;
        n += 1.;
    }
    (n > 0.).then(|| (sum.0 / n, sum.1 / n))
}

// A cell stores the largest circle that still fits there. Packing cost depends
// on the number of hubs, not the number of skill-to-skill links.
struct Packing(Vec<(f32, f32, f32)>);

impl Packing {
    fn new() -> Self {
        let mut free = Vec::with_capacity(237 * 113);
        for iy in -56..=56 {
            for ix in -118..=118 {
                let x = ix as f32 * 4.;
                let y = iy as f32 * 4.;
                let room = (476. - x.abs()).min(226. - y.abs());
                free.push((x + CENTER.0, y + CENTER.1, room));
            }
        }
        Self(free)
    }

    fn insert(&mut self, target: Point, radius: f32) -> (Point, f32) {
        let mut best = f32::INFINITY;
        let mut center = target;
        let mut size = radius;
        for &(x, y, room) in &self.0 {
            let distance = (x - target.0).powi(2) * 0.65 + (y - target.1).powi(2);
            let score = distance + (radius - room).max(0.) * 1e6;
            if score < best {
                best = score;
                center = (x, y);
                size = room.min(radius);
            }
        }
        for (x, y, room) in &mut self.0 {
            let d = ((*x - center.0).powi(2) + (*y - center.1).powi(2)).sqrt();
            *room = room.min(d - size);
        }
        (center, size)
    }
}

pub(super) fn place(owners: &[Option<usize>], edges: &[(usize, usize)]) -> Vec<Point> {
    if owners.is_empty() {
        return vec![];
    }
    let mut children = vec![vec![]; owners.len()];
    let mut hubs = vec![];
    for (i, owner) in owners.iter().enumerate() {
        if let Some(h) = *owner {
            children[h].push(i)
        } else {
            hubs.push(i)
        }
    }
    let mut adj = vec![vec![]; owners.len()];
    let mut related = vec![vec![]; owners.len()];
    for &(i, j) in edges {
        let a = owners[i].unwrap_or(i);
        let b = owners[j].unwrap_or(j);
        if a != b {
            adj[a].push(b);
            adj[b].push(a);
            related[i].push(b);
            related[j].push(a);
        } else if i != a && j != b {
            related[i].push(j);
            related[j].push(i);
        }
    }

    let mut coords = vec![CENTER; owners.len()];
    let mut radii = vec![0.; owners.len()];
    let mut area = 0.;
    for &h in &hubs {
        let n = children[h].len();
        radii[h] = if n == 0 {
            1.4
        } else {
            1.1 + spoke_radius(n - 1)
        };
        area += PI * radii[h] * radii[h];
    }
    let scale = (295000. / area).sqrt();
    let mut packing = Packing::new();
    let mut affinity = vec![0; owners.len()];
    let mut placed = vec![false; owners.len()];
    let mut spacing = vec![0.; owners.len()];
    // Start at the busiest hub, then pack its closest satellites first.
    while !hubs.is_empty() {
        let best = (0..hubs.len())
            .max_by_key(|&k| {
                let h = hubs[k];
                let weight = (affinity[h] as f32 * 100. / radii[h].sqrt()) as usize;
                (weight, adj[h].len(), children[h].len())
            })
            .unwrap();
        let h = hubs.swap_remove(best);
        let neighbors = adj[h]
            .iter()
            .copied()
            .filter(|&a| placed[a])
            .map(|a| coords[a]);
        let target = centroid(std::iter::once(CENTER).chain(neighbors)).unwrap();
        let (center, size) = packing.insert(target, (radii[h] * scale).min(215.));
        coords[h] = center;
        spacing[h] = size / radii[h];
        placed[h] = true;
        for &a in &adj[h] {
            affinity[a] += 1;
        }
    }

    // A golden-angle spiral spaces spokes evenly without aligned rows.
    for (h, group) in children.iter_mut().enumerate() {
        if group.is_empty() {
            continue;
        }
        let mut slots = Vec::with_capacity(group.len());
        for k in 0..group.len() {
            let angle = (k + h) as f32 * GOLDEN_ANGLE;
            let r = spoke_radius(k) * spacing[h];
            slots.push((coords[h].0 + r * angle.cos(), coords[h].1 + r * angle.sin()));
        }
        group.sort_by_key(|&i| std::cmp::Reverse(related[i].len()));
        for &i in group.iter() {
            let neighbors = related[i]
                .iter()
                .copied()
                .filter(|&a| placed[a])
                .map(|a| coords[a]);
            let mut pos = slots.len() - 1;
            if let Some((u, v)) = centroid(neighbors) {
                let mut best = f32::INFINITY;
                for (k, &(x, y)) in slots.iter().enumerate() {
                    let score = (x - u).powi(2) + (y - v).powi(2);
                    if score < best {
                        best = score;
                        pos = k;
                    }
                }
            }
            coords[i] = slots.swap_remove(pos);
            placed[i] = true;
        }
    }
    coords
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_nodes_remain_selectable_in_large_mixed_catalog() {
        let mut owners = vec![None; 100];
        let mut edges = vec![];
        for hub in 0..100 {
            let n = match hub {
                0..=4 => 164,
                5..=9 => 60,
                10..=44 => 0,
                _ => 1,
            };
            for _ in 0..n {
                edges.push((hub, owners.len()));
                owners.push(Some(hub));
            }
        }
        for source in 10..=44 {
            for skill in 100..110 {
                edges.push((source, skill));
            }
        }
        edges.extend([(100, 101), (101, 100), (100, 400)]);
        let points = place(&owners, &edges);
        assert_eq!(points.len(), owners.len());
        assert_eq!(place(&owners, &edges), points);
        let radius = |i: usize| if owners[i].is_none() { 6. } else { 2. };
        for (i, &(x, y)) in points.iter().enumerate() {
            assert!((24.0..=976.).contains(&x) && (24.0..=476.).contains(&y));
            for (j, &(u, v)) in points[..i].iter().enumerate() {
                assert!(
                    (x - u).hypot(y - v) > radius(i) + radius(j),
                    "overlap at {i} and {j}"
                );
            }
        }
    }

    #[test]
    fn empty_and_single_skill_filters() {
        assert!(place(&[], &[]).is_empty());
        let points = place(&[Some(1), None], &[(0, 1)]);
        assert_eq!(points.len(), 2);
        assert_ne!(points[0], points[1]);
    }
}
