//! The `org.maplibre.example.runoff` layer: rain that runs down the map's
//! terrain.
//!
//! A layer without a source. It keeps a square grid of water around
//! `runoff-center` ([`Sim`]), whose bed is the ground the map drew, rains on
//! it where the style says, and draws the water standing on the terrain.
//! Without terrain the bed is flat and the water spreads out.
//!
//! The style rains by changing properties: each change of `runoff-burst`
//! starts a burst of rain around `runoff-rain-center`, and `runoff-storm`
//! rains on the whole grid while it is above 0.

mod glsl;
mod msl;
mod program;
mod sim;
mod wgsl;

use mln_plugin::{
    Alignment, AttributeFormat, Color, ColorMode, CullFaceMode, DrawMode, DrawOptions, DrawRange, Draws, Error,
    EvaluateCx, EvaluatedLayer, Evaluation, Frame, GroundHeights, Host, IndexBuffer, LatLng, LayerDesc, LayerInput,
    LayerInstance, LayerPlugin, Mesh, MeshDesc, PointI16, PrepareCx, Program, ProjectionVariant, PropertyDefault,
    PropertyDesc, RenderPasses, Resources, Result, TerrainMode, TextureSlot, TileId, TileOrder, TileTransform,
    VertexAttribute, VertexBinding, VertexBuffer, View,
};

use self::program::{DRAWN_BURSTS, RunoffUbo, create_program};
use self::sim::Sim;

/// The style layer type name for [`RunoffPlugin`].
pub const LAYER_TYPE: &str = "org.maplibre.example.runoff";

const SLOT_CENTER: u32 = 0;
const SLOT_EXTENT: u32 = 1;
const SLOT_RAIN_CENTER: u32 = 2;
const SLOT_RAIN_RADIUS: u32 = 3;
const SLOT_RAIN_DEPTH: u32 = 4;
const SLOT_BURST: u32 = 5;
const SLOT_STORM: u32 = 6;
const SLOT_SPEED: u32 = 7;
const SLOT_DRAIN: u32 = 8;
const SLOT_OPACITY: u32 = 9;
const SLOT_SHALLOW_COLOR: u32 = 10;
const SLOT_DEEP_COLOR: u32 = 11;

const RUNOFF_PROPERTIES: &[PropertyDesc<'static>] = &[
    // The middle of the grid, and the meters across it. Changing either
    // starts the grid over, dry.
    PropertyDesc::paint("runoff-center", PropertyDefault::LatLng(LatLng::new(0.0, 0.0))).with_transitions(false),
    PropertyDesc::paint("runoff-extent", PropertyDefault::Float(6000.0)).with_transitions(false),
    // Where a burst rains, how far from there in meters, and the meters of
    // water it drops at its middle.
    PropertyDesc::paint("runoff-rain-center", PropertyDefault::LatLng(LatLng::new(0.0, 0.0))).with_transitions(false),
    PropertyDesc::paint("runoff-rain-radius", PropertyDefault::Float(500.0)).with_transitions(false),
    PropertyDesc::paint("runoff-rain-depth", PropertyDefault::Float(1.5)).with_transitions(false),
    // A count of bursts: each change rains one.
    PropertyDesc::paint("runoff-burst", PropertyDefault::Float(0.0)).with_transitions(false),
    // How hard it rains on the whole grid, from 0 to 1.
    PropertyDesc::paint("runoff-storm", PropertyDefault::Float(0.0)),
    // How fast the water runs, as a multiple of the layer's own pace.
    PropertyDesc::paint("runoff-speed", PropertyDefault::Float(1.0)).with_transitions(false),
    // A count of drains: each change removes all the water.
    PropertyDesc::paint("runoff-drain", PropertyDefault::Float(0.0)).with_transitions(false),
    PropertyDesc::paint("runoff-opacity", PropertyDefault::Float(1.0)),
    PropertyDesc::paint("runoff-shallow-color", PropertyDefault::Color(Color::rgba(0.42, 0.74, 0.88, 0.55))),
    PropertyDesc::paint("runoff-deep-color", PropertyDefault::Color(Color::rgba(0.06, 0.27, 0.52, 0.94))),
];

/// The cells on a side of the grid: as many as one draw's 16-bit indexes
/// reach.
const SIZE: usize = 255;
const EXTENT: f64 = 8192.0;

/// The seconds of water's time that pass in a second for each meter of a
/// cell's width, at a `runoff-speed` of 1: the water crosses a grid of any
/// extent in about the same time.
const PACE: f32 = 1.6;
/// The most steps of the water a frame takes.
const MAX_STEPS: usize = 4;
/// The meters of water each cell loses in a second of the water's time.
const LOSS: f32 = 1.2e-4;
/// How long a burst rains, in seconds.
const BURST_SECONDS: f32 = 3.5;
/// The most bursts that rain at once.
const MAX_BURSTS: usize = 8;
/// The meters of rain a second that a `runoff-storm` of 1 drops on each cell.
const STORM_RATE: f32 = 0.012;
/// The rows of the bed that a frame reads from the ground again.
const BED_ROWS: usize = 16;
/// The depth under which the grid counts as dry, in meters.
const DRY: f32 = 0.003;

/// Layer plugin for `org.maplibre.example.runoff`.
#[derive(Debug, Default)]
pub struct RunoffPlugin {
    program: Option<(Program, TextureSlot)>,
}

impl RunoffPlugin {
    /// Creates an uninitialized plugin ready to register.
    #[must_use]
    pub const fn new() -> Self {
        Self { program: None }
    }
}

/// Where the grid is on the map: in a tile that is at least as wide as it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placement {
    center: LatLng,
    extent: f32,
    zoom: u32,
    tile: [u32; 2],
    /// The first cell's place in the tile, in its units.
    origin: [i32; 2],
    /// A cell's width in the tile's units, a whole number of them.
    cell_units: i32,
    /// A cell's width in meters.
    cell_meters: f32,
}

impl Placement {
    /// The grid `extent` meters across around `center`, or `None` where
    /// `view`'s projection doesn't place it.
    fn new(view: View<'_>, center: LatLng, extent: f32) -> Option<Self> {
        let (wx, wy) = view.world_from_lat_lng(center.wrapped()).ok()?;
        let meters_per_world = view.ground_meters_per_world_unit_at(center);
        if !(wx.is_finite() && wy.is_finite() && meters_per_world > 0.0 && extent > 0.0) {
            return None;
        }
        // The deepest zoom whose tiles are as wide as the grid.
        let span = (f64::from(extent) / meters_per_world).clamp(1e-7, 1.0);
        let zoom = (-span.log2()).floor().clamp(0.0, 22.0) as u32;
        let tiles = f64::from(1u32 << zoom);
        let last = tiles as u32 - 1;
        let tile = [((wx * tiles).max(0.0) as u32).min(last), ((wy * tiles).max(0.0) as u32).min(last)];
        let cell_units = (span * tiles * EXTENT / (SIZE - 1) as f64).round().max(1.0) as i32;
        let half = cell_units * (SIZE as i32 - 1) / 2;
        let middle = [(wx * tiles - f64::from(tile[0])) * EXTENT, (wy * tiles - f64::from(tile[1])) * EXTENT];
        let origin = [middle[0].round() as i32 - half, middle[1].round() as i32 - half];
        let cell_meters = (f64::from(cell_units) / (tiles * EXTENT) * meters_per_world) as f32;
        Some(Self { center, extent, zoom, tile, origin, cell_units, cell_meters })
    }

    /// The grid's tile in the copy of the world nearest `view`'s center.
    fn tile_id(&self, view: View<'_>) -> TileId {
        let wrap = view
            .lat_lng_near_center(self.center)
            .and_then(|near| view.world_from_lat_lng(near))
            .map_or(0, |(wx, _)| if wx.is_finite() { wx.floor() as i32 } else { 0 });
        TileId::unwrapped(wrap, self.zoom, self.tile[0], self.tile[1])
    }

    /// Where the cell at `column` and `row` is in the tile, in its units.
    fn point(&self, column: usize, row: usize) -> [i32; 2] {
        [self.origin[0] + column as i32 * self.cell_units, self.origin[1] + row as i32 * self.cell_units]
    }

    /// The column and row of the grid that `at` is at.
    fn cell(&self, view: View<'_>, at: LatLng) -> Option<[f32; 2]> {
        let (wx, wy) = view.world_from_lat_lng(at.wrapped()).ok()?;
        let tiles = f64::from(1u32 << self.zoom);
        let x = (wx * tiles - f64::from(self.tile[0])) * EXTENT;
        let y = (wy * tiles - f64::from(self.tile[1])) * EXTENT;
        let cell = f64::from(self.cell_units);
        let at = [(x - f64::from(self.origin[0])) / cell, (y - f64::from(self.origin[1])) / cell];
        (at[0].is_finite() && at[1].is_finite()).then_some([at[0] as f32, at[1] as f32])
    }
}

/// A burst of rain.
#[derive(Clone, Copy, Debug)]
struct Burst {
    /// The column and row it rains around, and how many cells from there.
    at: [f32; 2],
    radius: f32,
    /// The meters of water it drops at its middle over its whole time.
    depth: f32,
    /// How long it has rained, in seconds.
    age: f32,
}

impl Burst {
    /// How hard it rains now, from 0 to 1: it sets in and lets up.
    fn strength(&self) -> f32 {
        let set_in = (self.age / 0.4).clamp(0.0, 1.0);
        let let_up = ((BURST_SECONDS - self.age) / 0.8).clamp(0.0, 1.0);
        set_in * let_up
    }
}

/// A vertex's water, as the program reads it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
struct WaterVertex {
    /// The depth, and the velocity east and south.
    water: [f32; 4],
    slope: [f32; 2],
}

/// The grid's water and where it is.
struct Grid {
    placement: Placement,
    sim: Sim,
    /// The cells' places in the tile, which the ground's heights are read at.
    points: Vec<PointI16>,
    /// The next row of the bed to read from the ground, and whether every
    /// row has been read.
    bed_row: usize,
    bed_read: bool,
}

impl Grid {
    fn new(placement: Placement) -> Self {
        let clamp = |v: i32| v.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        let points = (0..SIZE * SIZE)
            .map(|at| {
                let [x, y] = placement.point(at % SIZE, at / SIZE);
                PointI16::new(clamp(x), clamp(y))
            })
            .collect();
        Self { placement, sim: Sim::new(SIZE, placement.cell_meters), points, bed_row: 0, bed_read: false }
    }

    /// Reads rows of the bed from the ground `frame` drew, all of them the
    /// first time: the ground changes as its tiles load and as the view
    /// zooms, with nothing to say when.
    fn read_bed(&mut self, frame: Frame<'_>, tile: TileId) {
        let rows = if self.bed_read { BED_ROWS } else { SIZE };
        let bed = self.sim.bed_mut();
        for _ in 0..rows {
            let row = self.bed_row;
            self.bed_row = (row + 1) % SIZE;
            for column in 0..SIZE {
                let at = row * SIZE + column;
                let (Some(point), Some(bed)) = (self.points.get(at), bed.get_mut(at)) else {
                    continue;
                };
                let height = frame.ground_height(tile, f32::from(point.x), f32::from(point.y));
                // The ground reads 0 where the frame drew none, as past the
                // view's edge: keep what was there.
                if height != 0.0 || *bed == 0.0 {
                    *bed = height;
                }
            }
        }
        self.bed_read = true;
    }
}

/// Per-layer render-thread instance for [`RunoffPlugin`].
pub struct RunoffInstance {
    program: Program,
    ground_depth_slot: TextureSlot,
    grid: Option<Grid>,
    bursts: Vec<Burst>,
    /// The last values of `runoff-burst` and `runoff-drain`.
    burst_count: Option<f32>,
    drain_count: Option<f32>,
    /// The frame clock's last reading, and the seconds the water has run.
    last_ns: Option<i64>,
    seconds: f64,
    /// Whether the water moves, so that the layer draws frame after frame.
    active: bool,
    /// Whether the vertex buffer holds the water as it is.
    drawn_current: bool,
    scratch: Vec<WaterVertex>,
    cells: Option<VertexBuffer>,
    indexes: Option<IndexBuffer>,
    water: Option<VertexBuffer>,
    mesh: Option<(ProjectionVariant, Mesh)>,
    ground_heights: Option<GroundHeights>,
}

impl RunoffInstance {
    /// Makes the grid `placement`'s, dry, if it isn't.
    fn place(&mut self, placement: Option<Placement>) {
        if self.grid.as_ref().map(|grid| grid.placement) == placement {
            return;
        }
        self.grid = placement.map(Grid::new);
        self.bursts.clear();
        self.ground_heights = None;
        self.drawn_current = false;
    }

    /// The mesh of the grid for `variant`, with the buffers it reads.
    fn ensure_mesh(&mut self, res: &mut Resources<'_>, variant: ProjectionVariant) -> Result<()> {
        if matches!(&self.mesh, Some((made, _)) if *made == variant) {
            return Ok(());
        }
        if self.cells.is_none() {
            let cells: Vec<[i16; 2]> = (0..SIZE * SIZE).map(|at| [(at % SIZE) as i16, (at / SIZE) as i16]).collect();
            self.cells =
                Some(res.create_vertices(bytemuck::cast_slice(&cells), cells.len(), size_of::<[i16; 2]>() as u32)?);
        }
        if self.indexes.is_none() {
            let mut indexes = Vec::with_capacity((SIZE - 1) * (SIZE - 1) * 6);
            for row in 0..SIZE - 1 {
                for column in 0..SIZE - 1 {
                    let at = (row * SIZE + column) as u16;
                    let below = at + SIZE as u16;
                    indexes.extend([at, at + 1, below, at + 1, below + 1, below]);
                }
            }
            self.indexes = Some(res.create_indexes(&indexes)?);
        }
        if self.water.is_none() {
            self.scratch.resize(SIZE * SIZE, WaterVertex::default());
            self.water = Some(res.create_dynamic_vertices(
                bytemuck::cast_slice(&self.scratch),
                self.scratch.len(),
                size_of::<WaterVertex>() as u32,
            )?);
            self.drawn_current = false;
        }
        let (Some(cells), Some(indexes), Some(water)) = (&self.cells, &self.indexes, &self.water) else {
            return Err(Error::invalid_state("the grid's buffers were not made"));
        };

        let cell_attributes = [VertexAttribute::new("cell", AttributeFormat::Short2, 0)];
        let water_attributes = [
            VertexAttribute::new("water", AttributeFormat::Float4, 0),
            VertexAttribute::new("slope", AttributeFormat::Float2, size_of::<[f32; 4]>() as u32),
        ];
        let bindings = [
            VertexBinding {
                buffer: cells,
                stride: size_of::<[i16; 2]>() as u32,
                first_vertex: 0,
                attributes: &cell_attributes,
            },
            VertexBinding {
                buffer: water,
                stride: size_of::<WaterVertex>() as u32,
                first_vertex: 0,
                attributes: &water_attributes,
            },
        ];
        let mesh = res.create_mesh(&MeshDesc {
            program: &self.program,
            projection_variant: variant,
            extra_defines: &[],
            paint_attributes: None,
            color_mode: ColorMode::AlphaBlended,
            cull_face_mode: CullFaceMode::DISABLED,
            draw_mode: DrawMode::Triangles,
            vertex_bindings: &bindings,
            vertex_count: SIZE * SIZE,
            instance_bindings: &[],
            indexes,
            ranges: &[DrawRange::indexes(((SIZE - 1) * (SIZE - 1) * 6) as u32)],
            textures: &[],
        })?;
        self.mesh = Some((variant, mesh));
        // The new mesh reads the ground's heights from no buffer yet.
        self.ground_heights = None;
        Ok(())
    }

    /// Rains and moves the water on by `seconds` of the frame clock.
    fn advance(&mut self, evaluated: EvaluatedLayer<'_>, view: View<'_>, seconds: f32) {
        let Some(grid) = &mut self.grid else {
            return;
        };

        let drain = evaluated.paint_f32(SLOT_DRAIN).unwrap_or(0.0);
        if self.drain_count.replace(drain).is_some_and(|was| was != drain) {
            grid.sim.drain();
            self.bursts.clear();
            self.drawn_current = false;
        }

        let burst = evaluated.paint_f32(SLOT_BURST).unwrap_or(0.0);
        if self.burst_count.replace(burst).is_some_and(|was| was != burst)
            && let Ok(center) = evaluated.paint_lat_lng(SLOT_RAIN_CENTER)
            && let Some(at) = grid.placement.cell(view, center)
        {
            let radius = evaluated.paint_f32(SLOT_RAIN_RADIUS).unwrap_or(0.0) / grid.placement.cell_meters;
            let depth = evaluated.paint_f32(SLOT_RAIN_DEPTH).unwrap_or(0.0);
            if self.bursts.len() >= MAX_BURSTS {
                self.bursts.remove(0);
            }
            self.bursts.push(Burst { at, radius: radius.max(1.0), depth, age: 0.0 });
        }

        let storm = evaluated.paint_f32(SLOT_STORM).unwrap_or(0.0).clamp(0.0, 1.0);
        self.active = storm > 0.0 || !self.bursts.is_empty() || grid.sim.deepest() > DRY;
        if !self.active {
            return;
        }

        for burst in &mut self.bursts {
            let amount = burst.depth * burst.strength() * seconds / (BURST_SECONDS - 0.6);
            grid.sim.rain_around(burst.at[0], burst.at[1], burst.radius, amount);
            burst.age += seconds;
        }
        self.bursts.retain(|burst| burst.age < BURST_SECONDS);
        grid.sim.rain_everywhere(storm * STORM_RATE * seconds);

        let speed = evaluated.paint_f32(SLOT_SPEED).unwrap_or(1.0).clamp(0.0, 8.0);
        let run = seconds * speed * PACE * grid.sim.cell();
        if run > 0.0 {
            let stable = grid.sim.stable_step();
            let steps = ((run / stable).ceil() as usize).clamp(1, MAX_STEPS);
            let step = (run / steps as f32).min(stable);
            for _ in 0..steps {
                grid.sim.step(step, LOSS * step);
            }
        }
        self.seconds += f64::from(seconds);
        self.drawn_current = false;
    }

    /// Writes the water as it is to the vertex buffer the mesh reads.
    fn write_water(&mut self, res: &mut Resources<'_>) {
        let (Some(grid), Some(water)) = (&self.grid, &self.water) else {
            return;
        };
        if self.drawn_current {
            return;
        }
        self.scratch.resize(SIZE * SIZE, WaterVertex::default());
        for (at, vertex) in self.scratch.iter_mut().enumerate() {
            let surface = grid.sim.surface(at % SIZE, at / SIZE);
            *vertex = WaterVertex {
                water: [surface.depth, surface.velocity[0], surface.velocity[1], 0.0],
                slope: surface.slope,
            };
        }
        self.drawn_current = res.update_vertices(water, bytemuck::cast_slice(&self.scratch));
    }

    fn uniforms(&self, evaluated: EvaluatedLayer<'_>, frame: Frame<'_>, placement: &Placement) -> RunoffUbo {
        let info = frame.info();
        let view = frame.view().info();
        let color = |slot: u32, fallback: Color| {
            let color = evaluated.paint_color(slot).unwrap_or(fallback);
            [color.r, color.g, color.b, color.a]
        };
        // The camera looks along its bearing, down by its pitch.
        let bearing = -view.angle_rad;
        let (sin_pitch, cos_pitch) = view.pitch_rad.sin_cos();
        let eye = [(-bearing.sin() * sin_pitch) as f32, (bearing.cos() * sin_pitch) as f32, cos_pitch as f32];
        let storm = evaluated.paint_f32(SLOT_STORM).unwrap_or(0.0).clamp(0.0, 1.0);
        let speed = evaluated.paint_f32(SLOT_SPEED).unwrap_or(1.0).clamp(0.0, 8.0);

        let mut bursts = [[0.0; 4]; DRAWN_BURSTS];
        for (drawn, burst) in bursts.iter_mut().zip(self.bursts.iter().rev()) {
            *drawn = [burst.at[0], burst.at[1], burst.radius, burst.strength()];
        }
        RunoffUbo {
            grid: [placement.origin[0] as f32, placement.origin[1] as f32, placement.cell_units as f32, SIZE as f32],
            eye: [eye[0], eye[1], eye[2], 0.7 * storm],
            clock: [
                // Wrapped, so that an `f32` keeps the fractions of a second.
                (self.seconds % 3600.0) as f32,
                evaluated.paint_f32(SLOT_OPACITY).unwrap_or(1.0).clamp(0.0, 1.0),
                2.0 / info.pixels_to_gl_units[1].abs().max(1e-6),
                0.0,
            ],
            rate: [speed * PACE, 0.0, 0.0, 0.0],
            shallow: color(SLOT_SHALLOW_COLOR, Color::WHITE),
            deep: color(SLOT_DEEP_COLOR, Color::WHITE),
            bursts,
        }
    }
}

impl LayerPlugin for RunoffPlugin {
    type Instance = RunoffInstance;

    fn desc(&self) -> LayerDesc<'_> {
        LayerDesc {
            name: LAYER_TYPE,
            input: LayerInput::Frame,
            tile_order: TileOrder::ById,
            terrain_mode: TerrainMode::StandsHidingBehindGround,
            is_volume: false,
            properties: RUNOFF_PROPERTIES,
            reports_content_elevation: false,
            reads_style_images: false,
            participates_in_placement: false,
        }
    }

    fn init(&mut self, host: &Host<'_>) -> Result<()> {
        let program = create_program(host)?;
        let ground_depth_slot = program.texture_slot("ground_depth")?;
        self.program = Some((program, ground_depth_slot));
        Ok(())
    }

    fn create_instance(&self, _evaluated: EvaluatedLayer<'_>) -> Result<Self::Instance> {
        let (program, ground_depth_slot) = self
            .program
            .clone()
            .ok_or_else(|| Error::invalid_state("RunoffPlugin::init must run before create_instance"))?;
        Ok(RunoffInstance {
            program,
            ground_depth_slot,
            grid: None,
            bursts: Vec::new(),
            burst_count: None,
            drain_count: None,
            last_ns: None,
            seconds: 0.0,
            active: false,
            drawn_current: false,
            scratch: Vec::new(),
            cells: None,
            indexes: None,
            water: None,
            mesh: None,
            ground_heights: None,
        })
    }
}

impl LayerInstance for RunoffInstance {
    type TileResources = ();

    fn evaluate(&mut self, cx: EvaluateCx<'_>) -> Evaluation {
        let evaluated = cx.evaluated();
        let shows = evaluated.paint_f32(SLOT_OPACITY).unwrap_or(1.0) > 0.0
            && evaluated.paint_f32(SLOT_EXTENT).unwrap_or(0.0) > 0.0;
        if !shows {
            return Evaluation::passes(RenderPasses::NONE);
        }
        let rains = evaluated.paint_f32(SLOT_STORM).unwrap_or(0.0) > 0.0;
        Evaluation {
            passes: RenderPasses::TRANSLUCENT,
            needs_repaint: (self.active || rains) && cx.time_point_ns().is_some(),
            ..Evaluation::default()
        }
    }

    fn prepare(&mut self, cx: &mut PrepareCx<'_, Self::TileResources>, draws: &mut Draws<'_>) {
        let evaluated = cx.evaluated();
        let frame = cx.frame();
        let info = frame.info();
        let view = frame.view();
        let variant = cx.projection_variant();

        let center = evaluated.paint_lat_lng(SLOT_CENTER).unwrap_or_default();
        let extent = evaluated.paint_f32(SLOT_EXTENT).unwrap_or(0.0);
        // The same grid for as long as the style asks for the same one.
        let placed = self.grid.as_ref().map(|grid| grid.placement);
        if !placed.is_some_and(|placed| placed.center == center && placed.extent == extent) {
            self.place(Placement::new(view, center, extent));
        }
        let Some(placement) = self.grid.as_ref().map(|grid| grid.placement) else {
            return;
        };
        let tile = placement.tile_id(view);

        if info.has_ground
            && let Some(grid) = &mut self.grid
        {
            grid.read_bed(frame, tile);
        }

        // A frame without a clock, as a still image's, moves the water on by
        // one frame of a display's.
        let seconds = match (info.time_point_ns, self.last_ns) {
            (Some(now), Some(last)) => (now.saturating_sub(last) as f64 / 1e9).clamp(0.0, 0.1) as f32,
            (Some(_), None) => 0.0,
            (None, _) => 1.0 / 60.0,
        };
        self.last_ns = info.time_point_ns;
        self.advance(evaluated, view, seconds);
        if self.active {
            cx.request_repaint();
        }

        let ground_depth = frame.ground_depth_texture();
        let mut res = cx.resources();
        if self.ensure_mesh(&mut res, variant).is_err() {
            return;
        }
        self.write_water(&mut res);
        if self.ground_heights.is_none() {
            self.ground_heights = res.create_ground_heights().ok();
        }
        let (Some((_, mesh)), Some(grid)) = (&self.mesh, &self.grid) else {
            return;
        };
        if let Some(heights) = &mut self.ground_heights {
            let _ = heights.apply(mesh, &mut res, frame, tile, "ground_height", &grid.points);
        }
        let _ = mesh.set_texture(&mut res, self.ground_depth_slot, ground_depth.as_ref());

        let Ok(projection) =
            frame.tile_projection(tile, TileTransform { translate_anchor: Alignment::Map, ..TileTransform::default() })
        else {
            return;
        };
        let ubo = self.uniforms(evaluated, frame, &placement);
        let mut main = draws.main();
        let _ = main.set_block(&self.program, "props", bytemuck::bytes_of(&ubo));
        let _ = main.push_at(mesh, tile, &projection, DrawOptions::default(), &[]);
    }
}
