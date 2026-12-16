//! Shallow water running over a height field, on a square grid of cells.
//!
//! Each cell holds a depth of water over its bed and sends water to its four
//! neighbors through virtual pipes. A pipe's flow speeds up with the drop
//! between the two water surfaces and is capped at what bed friction allows a
//! sheet that deep to carry (Manning's formula), so thin films creep down
//! slopes while deep channels run fast. Water leaves through the grid's edges.

/// Gravity, in m/s².
const GRAVITY: f32 = 9.81;

/// The reciprocal of Manning's roughness: how fast a sheet of water runs for
/// its depth and slope.
const CONVEYANCE: f32 = 28.0;

/// How fast a pipe's flow decays, per second, so that pools settle.
const DRAG: f32 = 0.04;

/// The depth under which a cell counts as dry, in meters.
const DRY: f32 = 1e-4;

/// How far the bed drops past the grid's edge, in cell widths.
const EDGE_FALL: f32 = 0.25;

/// A cell's outflow to its neighbors, in m³/s.
#[derive(Clone, Copy, Debug, Default)]
struct Outflow {
    west: f32,
    east: f32,
    north: f32,
    south: f32,
}

impl Outflow {
    fn total(self) -> f32 {
        self.west + self.east + self.north + self.south
    }

    fn scaled(self, by: f32) -> Self {
        Self { west: self.west * by, east: self.east * by, north: self.north * by, south: self.south * by }
    }
}

/// What a cell's water shows: its depth, how it moves and how its surface
/// tilts. `x` goes east and `y` south, as the grid's columns and rows do.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Surface {
    /// Meters of water over the bed.
    pub(crate) depth: f32,
    /// The water's velocity, in m/s.
    pub(crate) velocity: [f32; 2],
    /// The rise of the water's surface per meter east and per meter south.
    pub(crate) slope: [f32; 2],
}

/// A square grid of `size` by `size` cells of water over a bed.
pub(crate) struct Sim {
    size: usize,
    /// The width of a cell, in meters.
    cell: f32,
    bed: Vec<f32>,
    depth: Vec<f32>,
    outflow: Vec<Outflow>,
    /// The deepest water after the last step, in meters.
    deepest: f32,
}

impl Sim {
    /// A dry grid of `size` by `size` cells, each `cell` meters wide, over a
    /// flat bed.
    pub(crate) fn new(size: usize, cell: f32) -> Self {
        let cells = size * size;
        Self {
            size,
            cell: cell.max(1e-3),
            bed: vec![0.0; cells],
            depth: vec![0.0; cells],
            outflow: vec![Outflow::default(); cells],
            deepest: 0.0,
        }
    }

    /// The width of a cell, in meters.
    pub(crate) const fn cell(&self) -> f32 {
        self.cell
    }

    /// The deepest water after the last step, in meters.
    pub(crate) const fn deepest(&self) -> f32 {
        self.deepest
    }

    /// The bed's height at each cell, row by row, in meters.
    pub(crate) fn bed_mut(&mut self) -> &mut [f32] {
        &mut self.bed
    }

    /// Removes all the water.
    pub(crate) fn drain(&mut self) {
        self.depth.fill(0.0);
        self.outflow.fill(Outflow::default());
        self.deepest = 0.0;
    }

    /// Rains `amount` meters of water on the cell at column `x` and row `y`,
    /// falling off to nothing `radius` cells away.
    pub(crate) fn rain_around(&mut self, x: f32, y: f32, radius: f32, amount: f32) {
        if radius.is_nan() || radius <= 0.0 || amount.is_nan() || amount <= 0.0 {
            return;
        }
        let last = self.size.saturating_sub(1) as f32;
        let span = |center: f32| {
            let from = (center - radius).floor().clamp(0.0, last) as usize;
            let to = (center + radius).ceil().clamp(0.0, last) as usize;
            from..=to
        };
        for row in span(y) {
            for column in span(x) {
                let distance = (column as f32 - x).hypot(row as f32 - y) / radius;
                if distance < 1.0
                    && let Some(depth) = self.depth.get_mut(row * self.size + column)
                {
                    let falloff = 1.0 - distance * distance;
                    *depth += amount * falloff * falloff;
                }
            }
        }
    }

    /// Rains `amount` meters of water on every cell.
    pub(crate) fn rain_everywhere(&mut self, amount: f32) {
        if amount > 0.0 {
            for depth in &mut self.depth {
                *depth += amount;
            }
        }
    }

    /// The longest step that keeps the water stable, in seconds.
    pub(crate) fn stable_step(&self) -> f32 {
        // Neither a wave nor the fastest sheet crosses half a cell in a step.
        let depth = self.deepest.max(1.0);
        let wave = (GRAVITY * depth).sqrt();
        let sheet = CONVEYANCE * depth.cbrt().powi(2);
        0.5 * self.cell / (wave + sheet)
    }

    /// Moves the water on by `dt` seconds, of which each cell's water loses
    /// `loss` meters to the ground and the air.
    pub(crate) fn step(&mut self, dt: f32, loss: f32) {
        if dt.is_nan() || dt <= 0.0 {
            return;
        }
        let size = self.size;
        let cell = self.cell;
        let area = cell * cell;
        let decay = 1.0 / (1.0 + dt * DRAG);

        for row in 0..size {
            for column in 0..size {
                let at = row * size + column;
                let depth = self.depth[at];
                if depth <= DRY {
                    self.outflow[at] = Outflow::default();
                    continue;
                }
                let surface = self.bed[at] + depth;
                // Past the grid's edge, the water falls away down a dry bed.
                let neighbor = |inside: bool, other: usize| {
                    if inside { self.bed[other] + self.depth[other] } else { self.bed[at] - EDGE_FALL * cell }
                };
                // The fastest a sheet this deep runs down a drop of 1 m a
                // cell, as a flow through the cell's side.
                let carried = cell * depth * CONVEYANCE * depth.cbrt().powi(2) / cell.sqrt();
                let pipe = |flow: f32, to: f32| {
                    let drop = surface - to;
                    if drop <= 0.0 {
                        return 0.0;
                    }
                    (flow * decay + dt * GRAVITY * cell * drop).min(carried * drop.sqrt())
                };
                let was = self.outflow[at];
                let mut now = Outflow {
                    west: pipe(was.west, neighbor(column > 0, at.wrapping_sub(1))),
                    east: pipe(was.east, neighbor(column + 1 < size, at + 1)),
                    north: pipe(was.north, neighbor(row > 0, at.wrapping_sub(size))),
                    south: pipe(was.south, neighbor(row + 1 < size, at + size)),
                };
                // A cell gives at most half the water it holds in a step:
                // one that emptied would fill and empty by turns.
                let leaving = now.total() * dt;
                let spare = 0.5 * depth * area;
                if leaving > spare {
                    now = now.scaled(spare / leaving);
                }
                self.outflow[at] = now;
            }
        }

        let mut deepest = 0.0f32;
        for row in 0..size {
            for column in 0..size {
                let at = row * size + column;
                let mut arriving = 0.0;
                if column > 0 {
                    arriving += self.outflow[at - 1].east;
                }
                if column + 1 < size {
                    arriving += self.outflow[at + 1].west;
                }
                if row > 0 {
                    arriving += self.outflow[at - size].south;
                }
                if row + 1 < size {
                    arriving += self.outflow[at + size].north;
                }
                let change = dt * (arriving - self.outflow[at].total()) / area;
                let depth = (self.depth[at] + change - loss).max(0.0);
                self.depth[at] = depth;
                deepest = deepest.max(depth);
            }
        }
        self.deepest = deepest;
    }

    /// The water at column `x` and row `y`.
    pub(crate) fn surface(&self, x: usize, y: usize) -> Surface {
        let size = self.size;
        if x >= size || y >= size {
            return Surface::default();
        }
        let at = y * size + x;
        let depth = self.depth[at];
        if depth <= DRY {
            return Surface { depth: self.shown_depth(x, y), ..Surface::default() };
        }

        let own = self.outflow[at];
        let from = |inside: bool, other: usize| if inside { self.outflow[other] } else { Outflow::default() };
        let west = from(x > 0, at.wrapping_sub(1));
        let east = from(x + 1 < size, at + 1);
        let north = from(y > 0, at.wrapping_sub(size));
        let south = from(y + 1 < size, at + size);
        // The flow through the cell: the mean of what crosses its two sides
        // on each axis, over the side's wet area.
        let through = self.cell * depth.max(0.05);
        let limit = 60.0;
        let velocity = [
            (0.5 * (west.east - own.west + own.east - east.west) / through).clamp(-limit, limit),
            (0.5 * (north.south - own.north + own.south - south.north) / through).clamp(-limit, limit),
        ];

        // A dry neighbor has no water surface, so it tilts nothing.
        let height = self.bed[at] + depth;
        let level = |inside: bool, other: usize| {
            if inside && self.depth[other] > DRY { self.bed[other] + self.depth[other] } else { height }
        };
        let slope = [
            (level(x + 1 < size, at + 1) - level(x > 0, at.wrapping_sub(1))) / (2.0 * self.cell),
            (level(y + 1 < size, at + size) - level(y > 0, at.wrapping_sub(size))) / (2.0 * self.cell),
        ];
        Surface { depth: self.shown_depth(x, y), velocity, slope }
    }

    /// The depth the cell at column `x` and row `y` shows: its own, evened
    /// out with its neighbors', so that a channel one cell wide doesn't show
    /// its cells.
    fn shown_depth(&self, x: usize, y: usize) -> f32 {
        let size = self.size;
        let at = y * size + x;
        let own = self.depth[at];
        let of = |inside: bool, other: usize| if inside { self.depth[other] } else { own };
        let around = of(x > 0, at.wrapping_sub(1))
            + of(x + 1 < size, at + 1)
            + of(y > 0, at.wrapping_sub(size))
            + of(y + 1 < size, at + size);
        0.5 * own + 0.125 * around
    }

    /// The water the grid holds, in m³.
    #[cfg(test)]
    fn volume(&self) -> f32 {
        self.depth.iter().sum::<f32>() * self.cell * self.cell
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grid whose bed drops `drop` meters a cell toward the east.
    fn slope(size: usize, drop: f32) -> Sim {
        let mut sim = Sim::new(size, 10.0);
        for (at, bed) in sim.bed_mut().iter_mut().enumerate() {
            *bed = (size - at % size) as f32 * drop;
        }
        sim
    }

    fn run(sim: &mut Sim, steps: usize) {
        for _ in 0..steps {
            sim.step(sim.stable_step(), 0.0);
        }
    }

    #[test]
    fn water_in_a_basin_keeps_its_volume() {
        let mut sim = Sim::new(32, 10.0);
        for (at, bed) in sim.bed_mut().iter_mut().enumerate() {
            let (x, y) = ((at % 32) as f32 - 15.5, (at / 32) as f32 - 15.5);
            *bed = 0.2 * (x * x + y * y);
        }
        sim.rain_around(12.0, 18.0, 5.0, 2.0);
        let rained = sim.volume();
        assert!(rained > 0.0);
        run(&mut sim, 400);
        assert!((sim.volume() - rained).abs() < 1e-3 * rained, "{} of {rained}", sim.volume());
    }

    #[test]
    fn water_runs_downhill() {
        let mut sim = slope(32, 2.0);
        sim.rain_around(4.0, 16.0, 3.0, 1.0);
        run(&mut sim, 60);
        let center = |sim: &Sim| {
            let (mut sum, mut weight) = (0.0, 0.0);
            for x in 0..32 {
                for y in 0..32 {
                    let depth = sim.surface(x, y).depth;
                    sum += depth * x as f32;
                    weight += depth;
                }
            }
            sum / weight
        };
        assert!(center(&sim) > 8.0, "{}", center(&sim));
        assert!(sim.surface(8, 16).velocity[0] >= 0.0);
    }

    #[test]
    fn water_leaves_through_the_edges() {
        let mut sim = slope(16, 3.0);
        sim.rain_everywhere(0.5);
        run(&mut sim, 2000);
        assert!(sim.deepest() < 0.01, "{}", sim.deepest());
    }

    #[test]
    fn a_pool_comes_to_rest_level() {
        let mut sim = Sim::new(16, 10.0);
        // Walls all around keep the water in.
        for (at, bed) in sim.bed_mut().iter_mut().enumerate() {
            let (x, y) = (at % 16, at / 16);
            *bed = if x == 0 || y == 0 || x == 15 || y == 15 { 50.0 } else { 0.0 };
        }
        sim.rain_around(4.0, 4.0, 3.0, 3.0);
        run(&mut sim, 4000);
        let depths: Vec<f32> =
            (2..14).flat_map(|y| (2..14).map(move |x| (x, y))).map(|(x, y)| sim.surface(x, y).depth).collect();
        let (low, high) = depths.iter().fold((f32::MAX, f32::MIN), |(low, high), &d| (low.min(d), high.max(d)));
        assert!(high - low < 0.02, "{low}..{high}");
        assert!(low > 0.0);
    }

    #[test]
    fn the_ground_takes_up_what_is_lost() {
        let mut sim = Sim::new(8, 10.0);
        sim.rain_everywhere(0.1);
        for _ in 0..10 {
            sim.step(0.1, 0.02);
        }
        assert_eq!(sim.deepest(), 0.0);
    }

    #[test]
    fn a_dry_grid_shows_no_water() {
        let sim = Sim::new(8, 10.0);
        assert_eq!(sim.surface(3, 3), Surface::default());
        assert_eq!(sim.surface(99, 3), Surface::default());
    }
}
