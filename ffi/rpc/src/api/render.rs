//! Rendering state and host-driven frame requests.

use mln_wire::Wire;

use super::LogicalExtent;
use super::events::FrameMode;
use super::view::MapView;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum RenderState {
    Attaching,
    Attached,
    Detaching,
    Detached,
    Failed,
    Abandoned,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct RenderSnapshot {
    pub state: RenderState,
    pub extent: LogicalExtent,
    /// Increases on attach, resize and target replacement.
    pub generation: u64,
    pub frame_generation: u64,
    pub acquired_frame_count: u32,
    /// Zero and an empty message until rendering fails.
    pub failure_status: i32,
    pub failure_message: String,
    pub has_target: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum DemandMode {
    /// Finish with no update if the map has not changed.
    #[default]
    IfChanged,
    /// Draw even when nothing changed.
    Force,
    /// Keep the demand pending until the next update.
    WaitForUpdate,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct FrameDemand {
    pub mode: DemandMode,
    /// Returned with the frame result. The two highest values are reserved for still and paced frames.
    pub token: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum GraphicsDriver {
    CoreWorker,
    CallerThread,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct RenderCapabilities {
    pub driver: GraphicsDriver,
    pub texture_ring_depth: u32,
    pub frame_acquisition: bool,
    pub readback: bool,
    pub presentation: bool,
    /// Native GPU sync kind returned with frames.
    #[wire(describe = crate::schema::GpuSyncKind)]
    pub producer_sync_kind: u32,
    /// Bit set of native GPU sync kinds accepted on release.
    #[wire(describe = crate::schema::GpuSyncKindFlag)]
    pub consumer_sync_kinds: u32,
    /// Native texture export kind, or zero when the target does not export.
    #[wire(describe = crate::schema::GpuExportKind)]
    pub export_kind: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum FrameDisposition {
    Rendered,
    NoUpdate,
    /// The target could not accept a frame. Request another when it becomes available.
    TargetNotReady,
    Superseded,
    /// See the render snapshot for the cause.
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct Vector4 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub w: f64,
}

/// A column-major matrix.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct Matrix4 {
    pub x: Vector4,
    pub y: Vector4,
    pub z: Vector4,
    pub w: Vector4,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum ClipDepthRange {
    ZeroToOne,
    NegativeOneToOne,
}

/// Where a frame drew the map, and the depth that it wrote there.
///
/// World coordinates are Web Mercator's. x runs from 0 at 180° west to 1 at
/// 180° east, and on past both into the copies of the world beside the first.
/// y runs from 0 at the north edge of the Mercator world, about 85.05° north, to
/// 1 at its south edge. z is the altitude in meters above sea level, at the
/// scale of the heights of the map's 3D layers, and the map draws its ground at
/// 0.
///
/// When the frame drew the map in a registered projection, such as `identity`,
/// x and y are that projection's instead, and the world has no copies: (0, 0)
/// is the top-left corner of the projection's tile 0/0/0, and (1, 1) its
/// bottom-right corner. For `identity`, the tile spans -90° to 90° of longitude
/// and of latitude.
///
/// `matrix` takes a world point to the clip coordinates where the frame drew
/// it, with the camera's focus, roll, field of view, and center altitude, and
/// the map's viewport. Clip y points up, as the map draws with OpenGL, Metal,
/// and WebGPU. The map negates clip y with Vulkan, so negate it there too. At
/// high zooms, single precision can't tell nearby world points apart: subtract
/// an origin near your geometry from its coordinates in double precision, and
/// fold the origin into the matrix, before you convert to float.
///
/// Clip z follows `clip_depth_range`, the convention of the device's graphics
/// API. With the API's default depth range of 0 to 1, a fragment that you draw
/// through `matrix` gets the depth that the map's 3D layers, such as fill
/// extrusions, wrote at the same place: 0 at `near_distance` from the camera,
/// up to `far_depth` at `far_distance`. Depth-tested against the frame's depth,
/// your fragments hide behind the map's 3D layers where those stand in front of
/// them.
///
/// The frame's depth starts at 1. The map's 3D layers write the depth of each of
/// their fragments. A 2D layer below every 3D layer of the style that draws
/// opaque fragments, such as an opaque fill, writes one depth over all of them,
/// wherever they are: the higher the layer, the lower its depth, and every one
/// between `far_depth` and 1. Backgrounds, translucent fragments, and the 2D
/// layers above a 3D layer, such as labels, write no depth. So what you draw
/// through `matrix`, even on the ground, lies in front of every 2D layer.
///
/// While `globe` is true, the frame drew the map onto a globe, and its 2D layers
/// wrote no depth. `matrix` then is the map's Mercator one, which doesn't place
/// points on the globe.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct FrameTransform {
    pub matrix: Matrix4,
    pub clip_depth_range: ClipDepthRange,
    /// Distances along the view in map pixels at the camera zoom.
    pub near_distance: f64,
    pub far_distance: f64,
    pub far_depth: f64,
    pub globe: bool,
}

#[derive(Clone, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct FrameResult {
    pub disposition: FrameDisposition,
    /// Host token, `u64::MAX` for a still image, or `u64::MAX - 1` for a paced frame.
    pub token: u64,
    /// A rendered frame includes a command when this reaches its reply's `render_update_generation`.
    pub map_update_generation: u64,
    pub generation: u64,
    pub frame_generation: u64,
    pub needs_repaint: bool,
    pub mode: FrameMode,
    /// The exact view drawn, absent when the demand rendered nothing.
    pub view: Option<MapView>,
    pub transform: Option<FrameTransform>,
}

/// Physical dimensions and ring slot of an acquired texture.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct FrameInfo {
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    pub slot: u32,
}

/// The host owns this frame until it releases or discards the handle.
#[derive(Clone, Copy, Debug, PartialEq, Wire)]
#[wire(schema = crate::schema)]
pub struct FrameLease {
    pub handle: super::AcquiredFrameHandle,
    pub frame_generation: u64,
    /// Wait before reading the texture. The frame lends this sync object.
    pub producer_sync: GpuSync,
    /// Absent for frames without a texture.
    pub info: Option<FrameInfo>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum AbandonMode {
    /// Destroy graphics objects when safe on the calling thread.
    ReleaseIfSafe,
    /// Make no graphics calls. Use when the host has already destroyed its graphics context.
    KeepGraphics,
}

/// How to reuse a frame without transferring a native synchronization object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum ConsumerCompletion {
    /// The host has finished reading the texture.
    CpuComplete,
    /// The host submitted its reads to the same GPU queue.
    QueueOrder,
}

/// A borrowed GPU completion point. The host must duplicate a sync file before
/// passing it to an API that takes ownership.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct GpuSync {
    /// Native sync kind from the platform header.
    #[wire(describe = crate::schema::GpuSyncKind)]
    pub kind: u32,
    pub handle: u64,
    pub value: u64,
}

/// What drives the map's next frame after a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum FramePacing {
    Off,
    /// Follow the main display, optionally limiting demands to this many frames per second.
    #[wire(requires = crate::schema::Platform::Native)]
    Display(Option<u32>),
    /// Follow a view pacer on macOS, iOS or tvOS. The map retains its own reference.
    #[wire(requires = crate::schema::Platform::Apple)]
    Pacer(super::FramePacerHandle),
}

/// The device's backend and supported combinations of native graphics objects.
/// Flags use the values in the graphics platform headers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct GpuDeviceCapabilities {
    #[wire(describe = crate::schema::RenderBackend)]
    pub backend: u32,
    #[wire(describe = crate::schema::RenderTargetKindFlag)]
    pub target_kinds: u32,
    /// Kinds that the device can actually allocate and export.
    #[wire(describe = crate::schema::GpuExportKindFlag)]
    pub export_kinds: u32,
    #[wire(describe = crate::schema::GpuSyncKindFlag)]
    pub sync_kinds: u32,
    /// Depth formats accepted with borrowed textures.
    #[wire(describe = crate::schema::DepthStencilFormatFlag)]
    pub depth_stencil_formats: u32,
    /// Export kinds that also share depth when requested.
    #[wire(describe = crate::schema::GpuExportKindFlag)]
    pub depth_export_kinds: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct DmaBufFormat {
    pub fourcc: u32,
    pub modifier: u64,
}

/// How another API or process can access the texture.
#[derive(Clone, Debug, Default, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub enum TextureExport {
    #[default]
    None,
    #[wire(requires = crate::schema::Platform::Native)]
    IoSurface,
    /// Extra hardware buffer usage bits in addition to GPU sampling.
    #[wire(requires = crate::schema::Platform::Native)]
    AndroidHardwareBuffer(u64),
    /// Acceptable formats in preference order.
    #[wire(requires = crate::schema::Platform::Native)]
    DmaBuf(Vec<DmaBufFormat>),
    #[wire(requires = crate::schema::Platform::Native)]
    OpaqueFd,
    #[wire(requires = crate::schema::Platform::Native)]
    DxgiSharedHandle,
}

/// Dimensions in physical pixels. Both must be positive.
#[derive(Clone, Debug, PartialEq, Eq, Wire)]
#[wire(schema = crate::schema)]
pub struct CreateGpuTexture {
    pub width: u32,
    pub height: u32,
    pub export_mode: TextureExport,
}
