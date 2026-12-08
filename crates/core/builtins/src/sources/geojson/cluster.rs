//! Point clustering, for GeoJSON sources with `cluster: true`.
//!
//! [`Clusters`] groups points into clusters for each zoom up to a maximum.
//! At each zoom, from the maximum down, it visits the points and clusters of
//! the zoom above in order; one that no cluster took yet, together with the
//! others within the radius that no cluster took, becomes a cluster at their
//! weighted center, if they hold at least the minimum number of points. A
//! cluster's children are therefore the points and clusters it took at the
//! zoom above.

use std::sync::Arc;

use geo_types::{Coord, Geometry, Point};
use mln_style::crs::WorldMapping;
use mln_style::feature::{Feature, Identifier, PropertyMap, Value};

use crate::sources::geojson::TileFeatures;

/// How points cluster.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Options {
    /// The highest zoom with clusters. Past it, every point stands alone.
    /// At most [`MAX_ZOOM`]; a higher one counts as [`MAX_ZOOM`].
    pub max_zoom: u8,
    /// How close points must be to cluster, in tile units.
    pub radius: f64,
    /// The size of a tile, in tile units.
    pub extent: u16,
    /// The fewest points that make a cluster.
    pub min_points: usize,
    /// Whether the points' ids are their indices, as a GeoJSON source's
    /// `generateId` gives them: the clusters' feature ids then start past
    /// the last point's, as supercluster's do. Their `cluster_id`s don't.
    pub generate_id: bool,
}

/// The highest [`Options::max_zoom`]: a cluster ID holds the zoom of its
/// children in five bits.
pub const MAX_ZOOM: u8 = 30;

/// The most points that can be clustered: a cluster ID holds the index of a
/// point at a zoom in the bits its zoom leaves.
pub const MAX_POINTS: usize = 1 << 27;

/// Computes a cluster's properties from its points' properties, as a GeoJSON
/// source's `clusterProperties` do.
pub trait Aggregate {
    /// The properties that a point with `properties` contributes.
    fn map(&self, properties: &PropertyMap) -> PropertyMap;

    /// Folds `other`, the contribution of a point or of a cluster, into
    /// `accumulated`.
    fn reduce(&self, accumulated: &mut PropertyMap, other: &PropertyMap);
}

/// Why points can't be clustered, or a cluster can't be found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    NotAPoint(usize),
    TooManyPoints,
    NoSuchCluster,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        #[cfg(target_family = "wasm")]
        {
            f.write_str("cluster error")
        }
        #[cfg(not(target_family = "wasm"))]
        {
            match self {
                Error::NotAPoint(index) => write!(f, "feature {index} is not a point"),
                Error::TooManyPoints => write!(f, "more than {MAX_POINTS} points to cluster"),
                Error::NoSuchCluster => f.write_str("no cluster with the specified id"),
            }
        }
    }
}

impl std::error::Error for Error {}

/// A cluster's ID: the zoom of its children, and the index there of the
/// child it started from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ClusterId(u32);

impl ClusterId {
    /// The ID of a cluster at `zoom` that started from the point or cluster
    /// at `origin` in the zoom above.
    fn new(origin: usize, zoom: u8) -> Self {
        debug_assert!(origin < MAX_POINTS && zoom <= MAX_ZOOM);
        ClusterId(((origin as u32) << 5) | u32::from(zoom + 1))
    }

    fn origin(self) -> usize {
        (self.0 >> 5) as usize
    }

    fn child_zoom(self) -> usize {
        (self.0 & 0b11111) as usize
    }
}

/// A point or a cluster at one zoom.
#[derive(Clone, Debug)]
struct Node {
    /// The position, in the world square.
    pos: Coord,
    kind: Kind,
    /// The cluster that took this node at the zoom below, if one did.
    parent: Option<ClusterId>,
    /// What the node contributes to its cluster's properties, when there's
    /// an [`Aggregate`].
    properties: Option<Arc<PropertyMap>>,
}

#[derive(Clone, Copy, Debug)]
enum Kind {
    /// The point of the feature at this index.
    Point(u32),
    Cluster {
        id: ClusterId,
        num_points: u32,
    },
}

impl Node {
    fn num_points(&self) -> u32 {
        match self.kind {
            Kind::Point(_) => 1,
            Kind::Cluster { num_points, .. } => num_points,
        }
    }
}

const KD_NODE_SIZE: usize = 64;

/// Partitions `[left..=right]` so index `k` holds the `k`-th smallest value in `primary`.
fn select_axis(
    primary: &mut [f64],
    secondary: &mut [f64],
    ids: &mut [u32],
    k: usize,
    mut left: usize,
    mut right: usize,
) {
    let swap = |p: &mut [f64], s: &mut [f64], ids: &mut [u32], i: usize, j: usize| {
        p.swap(i, j);
        s.swap(i, j);
        ids.swap(i, j);
    };
    while right > left {
        #[cfg(not(target_family = "wasm"))]
        if right - left > 600 {
            let n = (right - left + 1) as f64;
            let m = (k - left + 1) as f64;
            let z = n.ln();
            let s = 0.5 * (2.0 * z / 3.0).exp();
            let sd = 0.5 * (z * s * (n - s) / n).sqrt() * if m - n / 2.0 < 0.0 { -1.0 } else { 1.0 };
            let new_left = left.max((k as f64 - m * s / n + sd).floor() as usize);
            let new_right = right.min((k as f64 + (n - m) * s / n + sd).floor() as usize);
            select_axis(primary, secondary, ids, k, new_left, new_right);
        }
        let t = primary[k];
        let mut i = left;
        let mut j = right;
        swap(primary, secondary, ids, left, k);
        if primary[right] > t {
            swap(primary, secondary, ids, left, right);
        }
        while i < j {
            swap(primary, secondary, ids, i, j);
            i += 1;
            j -= 1;
            while primary[i] < t {
                i += 1;
            }
            while primary[j] > t {
                j -= 1;
            }
        }
        if primary[left] == t {
            swap(primary, secondary, ids, left, j);
        } else {
            j += 1;
            swap(primary, secondary, ids, j, right);
        }
        if j <= k {
            left = j + 1;
        }
        if k <= j {
            right = j.saturating_sub(1);
        }
    }
}

/// Static 2D k-d tree over `f64` point coordinates (kdbush layout).
struct KdTree {
    xs: Vec<f64>,
    ys: Vec<f64>,
    ids: Vec<u32>,
}

impl KdTree {
    fn new(nodes: &[Node]) -> Self {
        let n = nodes.len();
        let mut xs = Vec::with_capacity(n);
        let mut ys = Vec::with_capacity(n);
        let mut ids = Vec::with_capacity(n);
        for (i, node) in nodes.iter().enumerate() {
            xs.push(node.pos.x);
            ys.push(node.pos.y);
            ids.push(i as u32);
        }
        let mut tree = KdTree { xs, ys, ids };
        if n > KD_NODE_SIZE {
            tree.sort_kd(0, n - 1, false);
        }
        tree
    }

    fn sort_kd(&mut self, left: usize, right: usize, axis_y: bool) {
        if right - left <= KD_NODE_SIZE {
            return;
        }
        let m = usize::midpoint(left, right);
        if axis_y {
            select_axis(&mut self.ys, &mut self.xs, &mut self.ids, m, left, right);
        } else {
            select_axis(&mut self.xs, &mut self.ys, &mut self.ids, m, left, right);
        }
        self.sort_kd(left, m - 1, !axis_y);
        self.sort_kd(m + 1, right, !axis_y);
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn query(
        &self,
        min_x: f64,
        min_y: f64,
        max_x: f64,
        max_y: f64,
        circle: Option<(f64, f64, f64)>,
        out: &mut Vec<u32>,
    ) {
        out.clear();
        if self.ids.is_empty() {
            return;
        }
        let matches = |x: f64, y: f64| match circle {
            Some((qx, qy, r2)) => {
                let (dx, dy) = (x - qx, y - qy);
                dx * dx + dy * dy <= r2
            }
            None => x >= min_x && x <= max_x && y >= min_y && y <= max_y,
        };
        let mut stack = vec![(0usize, self.ids.len() - 1, false)];
        while let Some((left, right, axis_y)) = stack.pop() {
            if right - left <= KD_NODE_SIZE {
                for i in left..=right {
                    if matches(self.xs[i], self.ys[i]) {
                        out.push(self.ids[i]);
                    }
                }
                continue;
            }
            let m = usize::midpoint(left, right);
            let (x, y) = (self.xs[m], self.ys[m]);
            if matches(x, y) {
                out.push(self.ids[m]);
            }
            let (lo, hi, mid) = if axis_y { (min_y, max_y, y) } else { (min_x, max_x, x) };
            if lo <= mid {
                stack.push((left, m - 1, !axis_y));
            }
            if hi >= mid {
                stack.push((m + 1, right, !axis_y));
            }
        }
    }
}

/// The nodes of one zoom, and their index.
struct Level {
    nodes: Vec<Node>,
    /// Indexes `nodes` by position.
    tree: KdTree,
}

impl Level {
    fn new(nodes: Vec<Node>) -> Self {
        let tree = KdTree::new(&nodes);
        Level { nodes, tree }
    }

    /// Appends the indices of the nodes within `r` of `pos` into `out` (cleared first).
    fn within_into(&self, pos: Coord, r: f64, out: &mut Vec<u32>) {
        self.tree.query(pos.x - r, pos.y - r, pos.x + r, pos.y + r, Some((pos.x, pos.y, r * r)), out);
    }

    /// Appends the indices of the nodes in the box from `min` to `max` into `out` (cleared first).
    fn range_into(&self, min: Coord, max: Coord, out: &mut Vec<u32>) {
        self.tree.query(min.x, min.y, max.x, max.y, None, out);
    }
}

struct InputPoint {
    point: Point<f64>,
    properties: Arc<PropertyMap>,
    id: Identifier,
}

/// Points, clustered for each zoom in the world square that a mapping puts
/// them in.
pub struct Clusters {
    features: Vec<InputPoint>,
    options: Options,
    /// How the points' lng/lat maps to the world square they cluster in.
    world: WorldMapping,
    /// The nodes of each zoom from 0 to `max_zoom + 1`, where every point
    /// stands alone.
    levels: Vec<Level>,
}

impl std::fmt::Debug for Clusters {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        #[cfg(target_family = "wasm")]
        {
            f.write_str("Clusters")
        }
        #[cfg(not(target_family = "wasm"))]
        {
            f.debug_struct("Clusters")
                .field("points", &self.features.len())
                .field("options", &self.options)
                .finish_non_exhaustive()
        }
    }
}

impl Clusters {
    /// Clusters `features`, which must all be points in lng/lat, at their
    /// places in the world square of `world`, with cluster properties from
    /// `aggregate`. A point that `world` has no place for is left out, as
    /// is one outside the square of a world that doesn't wrap.
    pub fn new(
        features: Vec<Feature<f64>>,
        world: &WorldMapping,
        options: Options,
        aggregate: Option<&dyn Aggregate>,
    ) -> Result<Self, Error> {
        if features.len() > MAX_POINTS {
            return Err(Error::TooManyPoints);
        }
        let options = Options { max_zoom: options.max_zoom.min(MAX_ZOOM), ..options };
        let mut wrapped = Vec::with_capacity(features.len());
        let mut coords = Vec::with_capacity(features.len());
        for (i, f) in features.into_iter().enumerate() {
            let Some(Geometry::Point(p)) = f.geometry else {
                return Err(Error::NotAPoint(i));
            };
            coords.push(mln_style::crs::CrsLatLng::new(p.y(), p.x()));
            wrapped.push(InputPoint { point: p, properties: Arc::new(f.properties), id: f.id });
        }
        let features = wrapped;
        let mut places = vec![[0.0; 2]; coords.len()];
        world.world_from_lat_lngs(&coords, &mut places);
        let valid = world.valid_world_box();
        let wraps = world.wraps();
        let mut points = Vec::with_capacity(places.len());
        for (i, ([x, y], f)) in places.into_iter().zip(&features).enumerate() {
            let pos = Coord { x, y };
            let placed = pos.x.is_finite()
                && pos.y.is_finite()
                && (wraps || (valid.min.x..=valid.max.x).contains(&pos.x))
                && (valid.min.y..=valid.max.y).contains(&pos.y);
            if placed {
                let properties = aggregate.map(|a| Arc::new(a.map(&f.properties)));
                points.push(Node { pos, kind: Kind::Point(i as u32), parent: None, properties });
            }
        }

        let mut levels = Vec::with_capacity(usize::from(options.max_zoom) + 2);
        let mut above = Level::new(points);
        for zoom in (0..=options.max_zoom).rev() {
            let r = options.radius / (f64::from(options.extent) * 2f64.powi(i32::from(zoom)));
            let level = cluster(&mut above, zoom, r, options.min_points, aggregate);
            levels.push(std::mem::replace(&mut above, level));
        }
        levels.push(above);
        levels.reverse();
        Ok(Clusters { features, options, world: world.clone(), levels })
    }

    /// The points and clusters of tile `x`, `y` at zoom `z`, with those
    /// within the radius of its edges. In a world that wraps, a tile at the
    /// antimeridian also has those across it; in one that doesn't, a tile
    /// outside the world square is empty.
    #[must_use]
    pub fn tile(&self, z: u8, x: u32, y: u32) -> TileFeatures {
        let level = &self.levels[usize::from(z.min(self.options.max_zoom + 1))];
        let z2 = 2f64.powi(i32::from(z));
        let extent = f64::from(self.options.extent);
        let r = self.options.radius / extent;
        let (x, y) = (f64::from(x), f64::from(y));
        let wrap = self.world.wraps();
        if !wrap && (x >= z2 || y >= z2) {
            return TileFeatures::new();
        }
        let (top, bottom) = ((y - r) / z2, (y + 1.0 + r) / z2);

        let mut features = TileFeatures::new();
        let mut ids = Vec::new();
        let mut spans = [((x - r) / z2, (x + 1.0 + r) / z2, x); 3];
        let mut count = 1;
        if wrap && x == 0.0 {
            spans[count] = (1.0 - r / z2, 1.0, z2);
            count += 1;
        }
        if wrap && x == z2 - 1.0 {
            spans[count] = (0.0, r / z2, -1.0);
            count += 1;
        }
        for &(min_x, max_x, tile_x) in &spans[..count] {
            level.range_into(Coord { x: min_x, y: top }, Coord { x: max_x, y: bottom }, &mut ids);
            for &id in &ids {
                let node = &level.nodes[id as usize];
                let point = Point::new(
                    (extent * (node.pos.x * z2 - tile_x)).round() as i16,
                    (extent * (node.pos.y * z2 - y)).round() as i16,
                );
                features.push(self.tile_feature(node, point));
            }
        }
        features
    }

    /// The points and clusters that cluster `cluster_id` took at the zoom
    /// above its own.
    pub fn children(&self, cluster_id: u32) -> Result<Vec<Feature<f64>>, Error> {
        let nodes = self.child_nodes(ClusterId(cluster_id))?;
        let mut out = Vec::with_capacity(nodes.len());
        for node in nodes {
            out.push(self.geojson(node));
        }
        Ok(out)
    }

    /// Up to `limit` of the points in cluster `cluster_id`, after skipping
    /// `offset` of them.
    pub fn leaves(&self, cluster_id: u32, limit: usize, offset: usize) -> Result<Vec<Feature<f64>>, Error> {
        let mut leaves = Vec::new();
        let mut skip = offset;
        self.append_leaves(ClusterId(cluster_id), limit, &mut skip, &mut leaves)?;
        Ok(leaves)
    }

    /// The zoom at which cluster `cluster_id` splits into more than one
    /// point or cluster.
    pub fn expansion_zoom(&self, cluster_id: u32) -> Result<u8, Error> {
        let mut id = ClusterId(cluster_id);
        loop {
            let children = self.child_nodes(id)?;
            let zoom = id.child_zoom();
            match children[..] {
                [&Node { kind: Kind::Cluster { id: child, .. }, .. }] if zoom <= usize::from(self.options.max_zoom) => {
                    id = child;
                }
                // At most MAX_ZOOM + 1.
                _ => return Ok(zoom as u8),
            }
        }
    }

    /// The nodes whose parent is cluster `id`.
    fn child_nodes(&self, id: ClusterId) -> Result<Vec<&Node>, Error> {
        let zoom = id.child_zoom();
        let level = self.levels.get(zoom).filter(|_| zoom > 0).ok_or(Error::NoSuchCluster)?;
        let origin = level.nodes.get(id.origin()).ok_or(Error::NoSuchCluster)?;
        let r = self.options.radius / (f64::from(self.options.extent) * 2f64.powi(zoom as i32 - 1));
        let mut ids = Vec::new();
        level.within_into(origin.pos, r, &mut ids);
        let mut children = Vec::new();
        for i in ids {
            let node = &level.nodes[i as usize];
            if node.parent == Some(id) {
                children.push(node);
            }
        }
        if children.is_empty() { Err(Error::NoSuchCluster) } else { Ok(children) }
    }

    /// Appends the points of cluster `id` to `leaves` until it holds
    /// `limit`, skipping the first `skip` of them.
    fn append_leaves(
        &self,
        id: ClusterId,
        limit: usize,
        skip: &mut usize,
        leaves: &mut Vec<Feature<f64>>,
    ) -> Result<(), Error> {
        for child in self.child_nodes(id)? {
            if leaves.len() >= limit {
                break;
            }
            match child.kind {
                Kind::Cluster { id, num_points } => {
                    if *skip >= num_points as usize {
                        *skip -= num_points as usize;
                    } else {
                        self.append_leaves(id, limit, skip, leaves)?;
                    }
                }
                Kind::Point(_) if *skip > 0 => *skip -= 1,
                Kind::Point(_) => leaves.push(self.geojson(child)),
            }
        }
        Ok(())
    }

    /// The feature id of cluster `id`.
    fn feature_id(&self, id: ClusterId) -> Identifier {
        let points = if self.options.generate_id { self.features.len() as u64 } else { 0 };
        Identifier::Uint(u64::from(id.0) + points)
    }

    /// A node as a tile's feature at `point`.
    fn tile_feature(&self, node: &Node, point: Point<i16>) -> Feature<i16, Arc<PropertyMap>> {
        let geometry = Some(Geometry::Point(point));
        match node.kind {
            Kind::Point(i) => {
                let feature = &self.features[i as usize];
                Feature { geometry, properties: Arc::clone(&feature.properties), id: feature.id.clone() }
            }
            Kind::Cluster { id, num_points } => Feature {
                geometry,
                properties: Arc::new(cluster_properties(id, num_points, node.properties.as_deref())),
                id: self.feature_id(id),
            },
        }
    }

    /// The lng/lat of a place in the world square.
    fn lng_lat(&self, pos: Coord) -> Coord {
        let mut coords = [mln_style::crs::CrsLatLng::INVALID];
        self.world.lat_lngs_from_world(&[[pos.x, pos.y]], &mut coords);
        Coord { x: coords[0].longitude, y: coords[0].latitude }
    }

    /// A node as a GeoJSON feature: a point's input feature, or a cluster's
    /// center, in lng/lat, and properties.
    fn geojson(&self, node: &Node) -> Feature<f64> {
        match node.kind {
            Kind::Point(i) => {
                let f = &self.features[i as usize];
                Feature {
                    geometry: Some(Geometry::Point(f.point)),
                    properties: PropertyMap::clone(&f.properties),
                    id: f.id.clone(),
                }
            }
            Kind::Cluster { id, num_points } => Feature {
                geometry: Some(Geometry::Point(Point(self.lng_lat(node.pos)))),
                properties: cluster_properties(id, num_points, node.properties.as_deref()),
                id: self.feature_id(id),
            },
        }
    }
}

/// Clusters the nodes of the zoom above `zoom`, setting their parents.
fn cluster(above: &mut Level, zoom: u8, r: f64, min_points: usize, aggregate: Option<&dyn Aggregate>) -> Level {
    let mut taken = vec![false; above.nodes.len()];
    let mut nodes = Vec::new();
    let mut raw_neighbors = Vec::new();
    for i in 0..above.nodes.len() {
        if taken[i] {
            continue;
        }
        taken[i] = true;
        let origin = &above.nodes[i];
        above.within_into(origin.pos, r, &mut raw_neighbors);
        let mut num_points = origin.num_points();
        let mut neighbor_count = 0usize;
        for &n in &raw_neighbors {
            let n = n as usize;
            if !taken[n] {
                num_points += above.nodes[n].num_points();
                neighbor_count += 1;
            }
        }

        if neighbor_count == 0 || (num_points as usize) < min_points {
            // Nothing to merge, or too few points: they stay as they are.
            nodes.push(Node { parent: None, ..origin.clone() });
            for &n in &raw_neighbors {
                let n = n as usize;
                if !taken[n] {
                    taken[n] = true;
                    nodes.push(Node { parent: None, ..above.nodes[n].clone() });
                }
            }
            continue;
        }

        let id = ClusterId::new(i, zoom);
        let mut weighted = origin.pos * f64::from(origin.num_points());
        let mut properties = aggregate.map(|_| origin.properties.as_deref().cloned().unwrap_or_default());
        above.nodes[i].parent = Some(id);
        for &n in &raw_neighbors {
            let n = n as usize;
            if taken[n] {
                continue;
            }
            taken[n] = true;
            let node = &mut above.nodes[n];
            node.parent = Some(id);
            weighted = weighted + node.pos * f64::from(node.num_points());
            if let (Some(aggregate), Some(properties), Some(other)) = (aggregate, &mut properties, &node.properties) {
                aggregate.reduce(properties, other);
            }
        }
        nodes.push(Node {
            pos: weighted / f64::from(num_points),
            kind: Kind::Cluster { id, num_points },
            parent: None,
            properties: properties.map(Arc::new),
        });
    }
    Level::new(nodes)
}

/// A cluster's properties: `cluster`, `cluster_id`, `point_count` and
/// `point_count_abbreviated`, and those it aggregated.
fn cluster_properties(id: ClusterId, num_points: u32, aggregated: Option<&PropertyMap>) -> PropertyMap {
    let mut properties = PropertyMap::new();
    properties.insert("cluster".to_owned(), Value::Bool(true));
    properties.insert("cluster_id".to_owned(), Value::Uint(u64::from(id.0)));
    properties.insert("point_count".to_owned(), Value::Uint(u64::from(num_points)));
    properties.insert("point_count_abbreviated".to_owned(), abbreviate(num_points));
    if let Some(aggregated) = aggregated {
        for (key, value) in aggregated {
            if !properties.contains_key(key) {
                properties.insert(key.clone(), value.clone());
            }
        }
    }
    properties
}

fn push_u32(out: &mut String, mut n: u32) {
    let mut buf = [0u8; 10];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    for &b in &buf[i..] {
        out.push(b as char);
    }
}

/// `count` for a label, `point_count_abbreviated`: the number below 1,000, then
/// text such as "1.2k" and, from 10,000 on, "12k".
fn abbreviate(count: u32) -> Value {
    if count < 1000 {
        return Value::Uint(u64::from(count));
    }
    let mut s = String::with_capacity(8);
    if count >= 10_000 {
        push_u32(&mut s, ((u64::from(count) + 500) / 1000) as u32);
    } else {
        let tenths = (count + 50) / 100;
        push_u32(&mut s, tenths / 10);
        let rem = tenths % 10;
        if rem != 0 {
            s.push('.');
            s.push((b'0' + rem as u8) as char);
        }
    }
    s.push('k');
    Value::String(s)
}

#[cfg(test)]
mod tests;
