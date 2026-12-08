//! The scratch of tessellating a bucket's features.

#[cfg(not(target_family = "wasm"))]
use std::cell::Cell;

use mln_style::geometry::Point;

use crate::layers::line::mesh::LineScratch;

/// Triangulates polygons with earcut and holds the line mesher's scratch,
/// keeping their buffers from one feature to the next.
#[derive(Default)]
pub(crate) struct Tessellator {
    #[cfg(not(target_family = "wasm"))]
    earcut: earcut::Earcut<f64>,
    #[cfg(target_family = "wasm")]
    earcut: compact_earcut::Earcut,
    points: Vec<[f64; 2]>,
    holes: Vec<u32>,
    indices: Vec<u32>,
    pub(crate) line: LineScratch,
}

#[cfg(not(target_family = "wasm"))]
thread_local! {
    /// The tessellator that the buckets built on this thread share, while
    /// none of them holds it.
    static SHARED: Cell<Option<Tessellator>> = const { Cell::new(None) };
}

#[cfg(target_family = "wasm")]
static SHARED: mln_engine::exec::sync::LocalCell<Option<Tessellator>> = mln_engine::exec::sync::LocalCell::new(None);

impl Tessellator {
    /// Runs `f` with this thread's shared tessellator, so that the buckets a
    /// thread builds, of every tile it lays out, reuse its buffers rather
    /// than growing their own. It keeps buffers as large as the largest
    /// feature it has tessellated. While `f` holds it, a nested call gets a
    /// new one.
    pub(crate) fn with_shared<R>(f: impl FnOnce(&mut Tessellator) -> R) -> R {
        #[cfg(not(target_family = "wasm"))]
        let mut tessellator = SHARED.try_with(Cell::take).ok().flatten().unwrap_or_default();
        #[cfg(target_family = "wasm")]
        let mut tessellator = SHARED.take().unwrap_or_default();
        let result = f(&mut tessellator);
        #[cfg(not(target_family = "wasm"))]
        // A thread that is exiting drops it.
        let _ = SHARED.try_with(|shared| shared.set(Some(tessellator)));
        #[cfg(target_family = "wasm")]
        SHARED.set(Some(tessellator));
        result
    }

    /// Triangulates `polygon`, an outer ring followed by its holes.
    ///
    /// The indices point into the polygon's rings concatenated in order. A
    /// ring may repeat its first point at the end. A polygon whose outer
    /// ring is empty has no triangles.
    pub(crate) fn triangulate<T: Copy + Into<f64>, R: AsRef<[Point<T>]>>(&mut self, polygon: &[R]) -> &[[u32; 3]] {
        // earcut indexes out of bounds on an empty outer ring with holes.
        if polygon.first().is_none_or(|ring| ring.as_ref().is_empty()) {
            return &[];
        }
        self.holes.clear();
        self.points.clear();
        let mut n_vertices = 0;
        for ring in polygon {
            let ring = ring.as_ref();
            self.holes.push(n_vertices);
            n_vertices += ring.len() as u32;
            self.points.reserve(ring.len());
            for p in ring {
                self.points.push([p.x.into(), p.y.into()]);
            }
        }
        self.earcut_loaded()
    }

    /// Like [`triangulate`](Self::triangulate), but reverses each triangle's
    /// winding in place (`[a, b, c]` -> `[a, c, b]`).
    pub(crate) fn triangulate_reversed<T: Copy + Into<f64>, R: AsRef<[Point<T>]>>(
        &mut self,
        polygon: &[R],
    ) -> &[[u32; 3]] {
        let _ = self.triangulate(polygon);
        for tri in self.indices.as_chunks_mut::<3>().0 {
            tri.swap(1, 2);
        }
        self.indices.as_chunks().0
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn earcut_loaded(&mut self) -> &[[u32; 3]] {
        #[cfg(not(target_family = "wasm"))]
        self.earcut.earcut(self.points.iter().copied(), &self.holes[1..], &mut self.indices);
        #[cfg(target_family = "wasm")]
        self.earcut.earcut(&self.points, &self.holes[1..], &mut self.indices);
        self.indices.as_chunks().0
    }
}

/// Compact pure-Rust Earcut polygon triangulator used on `wasm32` to avoid
/// shipping the `earcut` crate's spatial-index machinery.
#[cfg(any(target_family = "wasm", test))]
mod compact_earcut {
    use core::cmp::Ordering;

    #[derive(Clone, Copy)]
    struct Node {
        idx: u32,
        xy: [f64; 2],
        prev: usize,
        next: usize,
        steiner: bool,
    }

    #[derive(Default)]
    pub(super) struct Earcut {
        nodes: Vec<Node>,
        queue: Vec<usize>,
        splits: Vec<usize>,
    }

    impl Earcut {
        pub(super) fn earcut(&mut self, points: &[[f64; 2]], hole_indices: &[u32], out: &mut Vec<u32>) {
            out.clear();
            self.nodes.clear();
            let outer_len = hole_indices.first().map_or(points.len(), |&h| (h as usize).min(points.len()));
            let Some(mut outer) = self.linked_list(points, 0, outer_len, true) else {
                return;
            };
            if self.nodes[outer].next == self.nodes[outer].prev {
                return;
            }
            if !hole_indices.is_empty() {
                outer = self.eliminate_holes(points, hole_indices, outer);
            }
            self.splits.clear();
            self.splits.push(outer);
            while let Some(root) = self.splits.pop() {
                self.earcut_linked(root, out);
            }
        }

        fn linked_list(&mut self, points: &[[f64; 2]], start: usize, end: usize, clockwise: bool) -> Option<usize> {
            let slice = points.get(start..end)?;
            if slice.is_empty() {
                return None;
            }
            let mut last = None;
            if clockwise == (signed_area(slice) > 0.0) {
                for (i, &xy) in slice.iter().enumerate() {
                    last = Some(self.insert_node((start + i) as u32, xy, last));
                }
            } else {
                for (i, &xy) in slice.iter().enumerate().rev() {
                    last = Some(self.insert_node((start + i) as u32, xy, last));
                }
            }
            if let Some(l) = last {
                let next = self.nodes[l].next;
                if l != next && self.nodes[l].xy == self.nodes[next].xy {
                    self.remove_node(l);
                    last = Some(next);
                }
            }
            last
        }

        fn insert_node(&mut self, idx: u32, xy: [f64; 2], last: Option<usize>) -> usize {
            let id = self.nodes.len();
            let (prev, next) = match last {
                Some(l) => {
                    let ln = self.nodes[l].next;
                    self.nodes[l].next = id;
                    self.nodes[ln].prev = id;
                    (l, ln)
                }
                None => (id, id),
            };
            self.nodes.push(Node { idx, xy, prev, next, steiner: false });
            id
        }

        fn remove_node(&mut self, id: usize) {
            let prev = self.nodes[id].prev;
            let next = self.nodes[id].next;
            self.nodes[prev].next = next;
            self.nodes[next].prev = prev;
        }

        fn filter_points(&mut self, start: usize, end: Option<usize>) -> (usize, bool) {
            let mut end = end.unwrap_or(start);
            let mut p = start;
            let mut removed = false;
            loop {
                let mut again = false;
                let node = self.nodes[p];
                if !node.steiner
                    && (node.xy == self.nodes[node.next].xy
                        || area(self.nodes[node.prev].xy, node.xy, self.nodes[node.next].xy) == 0.0)
                {
                    self.remove_node(p);
                    removed = true;
                    p = node.prev;
                    end = p;
                    if p == self.nodes[p].next {
                        break;
                    }
                    again = true;
                } else {
                    p = node.next;
                }
                if !again && p == end {
                    break;
                }
            }
            (end, removed)
        }

        fn eliminate_holes(&mut self, points: &[[f64; 2]], hole_indices: &[u32], mut outer: usize) -> usize {
            self.queue.clear();
            for (i, &h) in hole_indices.iter().enumerate() {
                let start = (h as usize).min(points.len());
                let end = hole_indices.get(i + 1).map_or(points.len(), |&nh| (nh as usize).min(points.len()));
                if let Some(list) = self.linked_list(points, start, end, false) {
                    if list == self.nodes[list].next {
                        self.nodes[list].steiner = true;
                    }
                    self.queue.push(self.get_leftmost(list));
                }
            }
            // Insertion sort avoids monomorphizing `slice::sort_unstable_by` on wasm32.
            for i in 1..self.queue.len() {
                let key = self.queue[i];
                let mut j = i;
                while j > 0 && compare_xy_slope(&self.nodes, self.queue[j - 1], key) == Ordering::Greater {
                    self.queue[j] = self.queue[j - 1];
                    j -= 1;
                }
                self.queue[j] = key;
            }
            for i in 0..self.queue.len() {
                let hole = self.queue[i];
                if let Some(bridge) = self.find_hole_bridge(hole, outer) {
                    let bridge_reverse = self.split_polygon(bridge, hole);
                    let (new_outer, _) = self.filter_points(bridge_reverse, Some(self.nodes[bridge_reverse].next));
                    let _ = self.filter_points(bridge, Some(self.nodes[bridge].next));
                    outer = new_outer;
                }
            }
            self.filter_points(outer, None).0
        }

        fn get_leftmost(&self, start: usize) -> usize {
            let mut p = start;
            let mut left = start;
            loop {
                let pxy = self.nodes[p].xy;
                let lxy = self.nodes[left].xy;
                if pxy[0] < lxy[0] || (pxy[0] == lxy[0] && pxy[1] < lxy[1]) {
                    left = p;
                }
                p = self.nodes[p].next;
                if p == start {
                    break;
                }
            }
            left
        }

        fn find_hole_bridge(&self, hole: usize, outer: usize) -> Option<usize> {
            let [hx, hy] = self.nodes[hole].xy;
            if self.nodes[hole].xy == self.nodes[outer].xy {
                return Some(outer);
            }
            let mut qx = f64::NEG_INFINITY;
            let mut m = None;
            let mut p = outer;
            loop {
                let pn = self.nodes[p].next;
                let pxy = self.nodes[p].xy;
                let nxy = self.nodes[pn].xy;
                if self.nodes[hole].xy == nxy {
                    return Some(pn);
                }
                if hy <= pxy[1] && hy >= nxy[1] && nxy[1] != pxy[1] {
                    let x = pxy[0] + (hy - pxy[1]) * (nxy[0] - pxy[0]) / (nxy[1] - pxy[1]);
                    if x <= hx && x > qx {
                        qx = x;
                        m = Some(if pxy[0] < nxy[0] { p } else { pn });
                        if x == hx {
                            return m;
                        }
                    }
                }
                p = pn;
                if p == outer {
                    break;
                }
            }
            let mut m = m?;
            let mxy = self.nodes[m].xy;
            let mut tan_min = f64::INFINITY;
            let (tri_a, tri_c) = if hy < mxy[1] { ([hx, hy], [qx, hy]) } else { ([qx, hy], [hx, hy]) };
            let mut p = outer;
            loop {
                let pn = self.nodes[p].next;
                let pxy = self.nodes[p].xy;
                if hx >= pxy[0] && pxy[0] >= mxy[0] && hx != pxy[0] && point_in_triangle(tri_a, mxy, tri_c, pxy) {
                    let tan = (hy - pxy[1]).abs() / (hx - pxy[0]);
                    let nxy = self.nodes[pn].xy;
                    if (self.locally_inside(p, hole) || (pxy[1] == hy && nxy[1] == hy && nxy[0] > hx))
                        && (tan < tan_min
                            || (tan == tan_min
                                && (pxy[0] > self.nodes[m].xy[0]
                                    || (pxy[0] == self.nodes[m].xy[0] && self.sector_contains_sector(m, p)))))
                    {
                        m = p;
                        tan_min = tan;
                    }
                }
                p = pn;
                if p == outer {
                    break;
                }
            }
            Some(m)
        }

        fn split_polygon(&mut self, a: usize, b: usize) -> usize {
            let a2 = self.nodes.len();
            let b2 = a2 + 1;
            let an = self.nodes[a].next;
            let bp = self.nodes[b].prev;
            let na = self.nodes[a];
            let nb = self.nodes[b];
            self.nodes[a].next = b;
            self.nodes[b].prev = a;
            self.nodes[an].prev = a2;
            self.nodes[bp].next = b2;
            self.nodes.push(Node { idx: na.idx, xy: na.xy, prev: b2, next: an, steiner: false });
            self.nodes.push(Node { idx: nb.idx, xy: nb.xy, prev: bp, next: a2, steiner: false });
            b2
        }

        fn earcut_linked(&mut self, mut ear: usize, out: &mut Vec<u32>) {
            let mut stop = ear;
            let mut cured = false;
            while self.nodes[ear].prev != self.nodes[ear].next {
                let prev = self.nodes[ear].prev;
                let next = self.nodes[ear].next;
                if self.is_ear(ear) {
                    out.extend([self.nodes[prev].idx, self.nodes[ear].idx, self.nodes[next].idx]);
                    self.remove_node(ear);
                    ear = next;
                    stop = next;
                    continue;
                }
                ear = next;
                if ear == stop {
                    let (filtered, removed) = self.filter_points(ear, None);
                    ear = filtered;
                    if removed {
                        stop = ear;
                        continue;
                    }
                    if !cured {
                        ear = self.cure_local_intersections(ear, out);
                        stop = ear;
                        cured = true;
                        continue;
                    }
                    self.split_earcut(ear);
                    break;
                }
            }
        }

        fn is_ear(&self, ear: usize) -> bool {
            let b = self.nodes[ear];
            let a = self.nodes[b.prev];
            let c = self.nodes[b.next];
            if area(a.xy, b.xy, c.xy) >= 0.0 {
                return false;
            }
            let min_x = a.xy[0].min(b.xy[0]).min(c.xy[0]);
            let max_x = a.xy[0].max(b.xy[0]).max(c.xy[0]);
            let min_y = a.xy[1].min(b.xy[1]).min(c.xy[1]);
            let max_y = a.xy[1].max(b.xy[1]).max(c.xy[1]);
            let mut p = c.next;
            while p != b.prev {
                let pn = self.nodes[p];
                if pn.xy[0] >= min_x
                    && pn.xy[0] <= max_x
                    && pn.xy[1] >= min_y
                    && pn.xy[1] <= max_y
                    && point_in_triangle_except_first(a.xy, b.xy, c.xy, pn.xy)
                    && area(self.nodes[pn.prev].xy, pn.xy, self.nodes[pn.next].xy) >= 0.0
                {
                    return false;
                }
                p = pn.next;
            }
            true
        }

        fn cure_local_intersections(&mut self, mut start: usize, out: &mut Vec<u32>) -> usize {
            let mut p = start;
            loop {
                let a = self.nodes[p].prev;
                let pn = self.nodes[p].next;
                let b = self.nodes[pn].next;
                let (pa, pp, ppn, pb) = (self.nodes[a].xy, self.nodes[p].xy, self.nodes[pn].xy, self.nodes[b].xy);
                if pa != pb && intersects(pa, pp, ppn, pb) && self.locally_inside(a, b) && self.locally_inside(b, a) {
                    out.extend([self.nodes[a].idx, self.nodes[p].idx, self.nodes[b].idx]);
                    self.remove_node(p);
                    self.remove_node(pn);
                    p = b;
                    start = b;
                    if self.nodes[p].prev == self.nodes[p].next {
                        break;
                    }
                } else {
                    p = pn;
                    if p == start {
                        break;
                    }
                }
            }
            self.filter_points(p, None).0
        }

        fn split_earcut(&mut self, start: usize) {
            let mut a = start;
            loop {
                let mut b = self.nodes[self.nodes[a].next].next;
                while b != self.nodes[a].prev {
                    if self.nodes[a].idx != self.nodes[b].idx && self.is_valid_diagonal(a, b) {
                        let c = self.split_polygon(a, b);
                        let (a_f, _) = self.filter_points(a, Some(self.nodes[a].next));
                        let (c_f, _) = self.filter_points(c, Some(self.nodes[c].next));
                        self.splits.push(c_f);
                        self.splits.push(a_f);
                        return;
                    }
                    b = self.nodes[b].next;
                }
                a = self.nodes[a].next;
                if a == start {
                    return;
                }
            }
        }

        fn is_valid_diagonal(&self, a: usize, b: usize) -> bool {
            let an = self.nodes[a].next;
            let ap = self.nodes[a].prev;
            let bp = self.nodes[b].prev;
            let bn = self.nodes[b].next;
            self.nodes[an].idx != self.nodes[b].idx
                && self.nodes[ap].idx != self.nodes[b].idx
                && !self.intersects_polygon(a, b)
                && ((self.locally_inside(a, b)
                    && self.locally_inside(b, a)
                    && self.middle_inside(a, b)
                    && (area(self.nodes[ap].xy, self.nodes[a].xy, self.nodes[bp].xy) != 0.0
                        || area(self.nodes[a].xy, self.nodes[bp].xy, self.nodes[b].xy) != 0.0))
                    || (self.nodes[a].xy == self.nodes[b].xy
                        && area(self.nodes[ap].xy, self.nodes[a].xy, self.nodes[an].xy) > 0.0
                        && area(self.nodes[bp].xy, self.nodes[b].xy, self.nodes[bn].xy) > 0.0))
        }

        fn intersects_polygon(&self, a: usize, b: usize) -> bool {
            let mut p = a;
            let (axy, bxy) = (self.nodes[a].xy, self.nodes[b].xy);
            loop {
                let pn = self.nodes[p].next;
                if self.nodes[p].idx != self.nodes[a].idx
                    && self.nodes[pn].idx != self.nodes[a].idx
                    && self.nodes[p].idx != self.nodes[b].idx
                    && self.nodes[pn].idx != self.nodes[b].idx
                    && intersects(self.nodes[p].xy, self.nodes[pn].xy, axy, bxy)
                {
                    return true;
                }
                p = pn;
                if p == a {
                    return false;
                }
            }
        }

        fn locally_inside(&self, a: usize, b: usize) -> bool {
            let na = self.nodes[a];
            let bxy = self.nodes[b].xy;
            let pxy = self.nodes[na.prev].xy;
            let nxy = self.nodes[na.next].xy;
            if area(pxy, na.xy, nxy) < 0.0 {
                area(na.xy, bxy, nxy) >= 0.0 && area(na.xy, pxy, bxy) >= 0.0
            } else {
                area(na.xy, bxy, pxy) < 0.0 || area(na.xy, nxy, bxy) < 0.0
            }
        }

        fn middle_inside(&self, a: usize, b: usize) -> bool {
            let x = f64::midpoint(self.nodes[a].xy[0], self.nodes[b].xy[0]);
            let y = f64::midpoint(self.nodes[a].xy[1], self.nodes[b].xy[1]);
            let mut inside = false;
            let mut p = a;
            loop {
                let pn = self.nodes[p].next;
                let pxy = self.nodes[p].xy;
                let nxy = self.nodes[pn].xy;
                if ((pxy[1] > y) != (nxy[1] > y))
                    && nxy[1] != pxy[1]
                    && x < (nxy[0] - pxy[0]) * (y - pxy[1]) / (nxy[1] - pxy[1]) + pxy[0]
                {
                    inside = !inside;
                }
                p = pn;
                if p == a {
                    return inside;
                }
            }
        }

        fn sector_contains_sector(&self, m: usize, p: usize) -> bool {
            let nm = self.nodes[m];
            let np = self.nodes[p];
            area(self.nodes[nm.prev].xy, nm.xy, self.nodes[np.prev].xy) < 0.0
                && area(self.nodes[np.next].xy, nm.xy, self.nodes[nm.next].xy) < 0.0
        }
    }

    fn compare_xy_slope(nodes: &[Node], a: usize, b: usize) -> Ordering {
        let axy = nodes[a].xy;
        let bxy = nodes[b].xy;
        let mut res = axy[0] - bxy[0];
        if res == 0.0 {
            res = axy[1] - bxy[1];
            if res == 0.0 {
                let ap = nodes[nodes[a].prev].xy;
                let bp = nodes[nodes[b].prev].xy;
                let a_slope = (ap[1] - axy[1]) / (ap[0] - axy[0]);
                let b_slope = (bp[1] - bxy[1]) / (bp[0] - bxy[0]);
                res = a_slope - b_slope;
            }
        }
        res.total_cmp(&0.0)
    }

    fn signed_area(pts: &[[f64; 2]]) -> f64 {
        let Some(&[mut bx, mut by]) = pts.last() else {
            return 0.0;
        };
        let mut sum = 0.0;
        for &[ax, ay] in pts {
            sum += (bx - ax) * (ay + by);
            (bx, by) = (ax, ay);
        }
        sum
    }

    fn area(p: [f64; 2], q: [f64; 2], r: [f64; 2]) -> f64 {
        (q[1] - p[1]) * (r[0] - q[0]) - (q[0] - p[0]) * (r[1] - q[1])
    }

    fn point_in_triangle(a: [f64; 2], b: [f64; 2], c: [f64; 2], p: [f64; 2]) -> bool {
        (c[0] - p[0]) * (a[1] - p[1]) >= (a[0] - p[0]) * (c[1] - p[1])
            && (a[0] - p[0]) * (b[1] - p[1]) >= (b[0] - p[0]) * (a[1] - p[1])
            && (b[0] - p[0]) * (c[1] - p[1]) >= (c[0] - p[0]) * (b[1] - p[1])
    }

    fn point_in_triangle_except_first(a: [f64; 2], b: [f64; 2], c: [f64; 2], p: [f64; 2]) -> bool {
        a != p && point_in_triangle(a, b, c, p)
    }

    fn sign(v: f64) -> i8 {
        if v > 0.0 {
            1
        } else if v < 0.0 {
            -1
        } else {
            0
        }
    }

    fn on_segment(p: [f64; 2], q: [f64; 2], r: [f64; 2]) -> bool {
        q[0] <= p[0].max(r[0]) && q[0] >= p[0].min(r[0]) && q[1] <= p[1].max(r[1]) && q[1] >= p[1].min(r[1])
    }

    fn intersects(p1: [f64; 2], q1: [f64; 2], p2: [f64; 2], q2: [f64; 2]) -> bool {
        let o1 = sign(area(p1, q1, p2));
        let o2 = sign(area(p1, q1, q2));
        let o3 = sign(area(p2, q2, p1));
        let o4 = sign(area(p2, q2, q1));
        (o1 != o2 && o3 != o4)
            || (o1 == 0 && on_segment(p1, p2, q1))
            || (o2 == 0 && on_segment(p1, q2, q1))
            || (o3 == 0 && on_segment(p2, p1, q2))
            || (o4 == 0 && on_segment(p2, q1, q2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(points: &[Point<i16>], triangles: &[[u32; 3]]) -> f64 {
        triangles
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| (f64::from(points[i as usize].x), f64::from(points[i as usize].y)));
                ((b.0 - a.0) * (c.1 - a.1) - (c.0 - a.0) * (b.1 - a.1)).abs() / 2.0
            })
            .sum()
    }

    #[test]
    fn holes_index_into_the_concatenated_rings() {
        let square = |min: i16, max: i16| {
            vec![
                Point::new(min, min),
                Point::new(max, min),
                Point::new(max, max),
                Point::new(min, max),
                Point::new(min, min),
            ]
        };
        // A closed outer ring, an empty ring and a closed hole.
        let polygon = [square(0, 10), Vec::new(), square(2, 8)];
        let mut tessellator = Tessellator::default();
        let triangles = tessellator.triangulate(&polygon);
        let points: Vec<Point<i16>> = polygon.concat();
        assert!(triangles.iter().flatten().all(|&i| (i as usize) < points.len()));
        assert_eq!(area(&points, triangles), 100.0 - 36.0);
    }

    #[test]
    fn an_empty_outer_ring_has_no_triangles() {
        let hole = vec![Point::new(2i16, 2), Point::new(8, 2), Point::new(8, 8)];
        let none: &[[u32; 3]] = &[];
        assert_eq!(Tessellator::default().triangulate(&[Vec::new(), hole]), none);
    }

    #[cfg(not(target_family = "wasm"))]
    #[test]
    fn compact_earcut_matches_earcut_across_polygons() {
        type Case = (&'static str, Vec<[f64; 2]>, Vec<u32>);
        let cases: &[Case] = &[
            ("empty", vec![], vec![]),
            ("degenerate_line", vec![[0.0, 0.0], [10.0, 0.0], [20.0, 0.0]], vec![]),
            ("square_cw", vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 0.0]], vec![]),
            ("square_ccw", vec![[0.0, 0.0], [0.0, 10.0], [10.0, 10.0], [10.0, 0.0]], vec![]),
            (
                "concave_l_shape",
                vec![[0.0, 0.0], [20.0, 0.0], [20.0, 5.0], [5.0, 5.0], [5.0, 20.0], [0.0, 20.0]],
                vec![],
            ),
            (
                "star",
                (0..10)
                    .map(|k| {
                        let a = f64::from(k) * core::f64::consts::PI / 5.0;
                        let r = if k % 2 == 0 { 100.0 } else { 40.0 };
                        [r * a.cos(), r * a.sin()]
                    })
                    .collect(),
                vec![],
            ),
            (
                "multi_holes_and_empty",
                vec![
                    [0.0, 0.0],
                    [100.0, 0.0],
                    [100.0, 100.0],
                    [0.0, 100.0],
                    [0.0, 0.0],
                    [10.0, 10.0],
                    [30.0, 10.0],
                    [30.0, 30.0],
                    [10.0, 30.0],
                    [10.0, 10.0],
                    [60.0, 60.0],
                    [60.0, 90.0],
                    [90.0, 90.0],
                    [90.0, 60.0],
                    [40.0, 20.0],
                    [50.0, 20.0],
                    [50.0, 80.0],
                    [40.0, 80.0],
                ],
                vec![5, 5, 10, 14],
            ),
            (
                "holes_sharing_leftmost_vertex",
                vec![
                    [0.0, 0.0],
                    [100.0, 0.0],
                    [100.0, 100.0],
                    [0.0, 100.0],
                    [20.0, 50.0],
                    [40.0, 20.0],
                    [50.0, 40.0],
                    [20.0, 50.0],
                    [50.0, 60.0],
                    [40.0, 80.0],
                ],
                vec![4, 7],
            ),
            ("self_intersecting_bowtie", vec![[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 10.0]], vec![]),
            (
                "collinear_vertices",
                vec![
                    [0.0, 0.0],
                    [5.0, 0.0],
                    [10.0, 0.0],
                    [10.0, 5.0],
                    [10.0, 10.0],
                    [5.0, 10.0],
                    [0.0, 10.0],
                    [0.0, 5.0],
                ],
                vec![],
            ),
        ];

        let mut reference = earcut::Earcut::<f64>::new();
        let mut compact = compact_earcut::Earcut::default();
        let mut ref_idx = Vec::new();
        let mut cmp_idx = Vec::new();
        let tri_area = |pts: &[[f64; 2]], idx: &[u32]| -> f64 {
            idx.as_chunks::<3>()
                .0
                .iter()
                .map(|&[a, b, c]| {
                    let (pa, pb, pc) = (pts[a as usize], pts[b as usize], pts[c as usize]);
                    ((pb[0] - pa[0]) * (pc[1] - pa[1]) - (pc[0] - pa[0]) * (pb[1] - pa[1])) * 0.5
                })
                .sum()
        };

        for (name, pts, holes) in cases {
            reference.earcut(pts.iter().copied(), holes, &mut ref_idx);
            compact.earcut(pts, holes, &mut cmp_idx);
            assert!(cmp_idx.len() % 3 == 0, "{name}: non-triangle count");
            assert!(cmp_idx.iter().all(|&i| (i as usize) < pts.len()), "{name}: OOB index");
            let ref_a = tri_area(pts, &ref_idx);
            let cmp_a = tri_area(pts, &cmp_idx);
            assert!((ref_a - cmp_a).abs() < 1e-6, "{name}: signed area mismatch ref={ref_a} cmp={cmp_a}");
            for &[a, b, c] in cmp_idx.as_chunks::<3>().0 {
                let (pa, pb, pc) = (pts[a as usize], pts[b as usize], pts[c as usize]);
                let signed = (pb[0] - pa[0]) * (pc[1] - pa[1]) - (pc[0] - pa[0]) * (pb[1] - pa[1]);
                assert!(signed >= -1e-9, "{name}: reversed triangle winding {signed}");
            }
        }
    }
}
