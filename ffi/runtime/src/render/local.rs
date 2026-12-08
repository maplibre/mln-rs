//! A render target built on the thread that renders: a [`RenderTarget`]'s
//! device and surface made into the backend's objects, which belong to that
//! thread.
//!
//! [`RenderTarget`]: super::RenderTarget

// The matches over the backends' enums list a variant per backend that the
// build's features and target have, so whether their `_` arm is unreachable,
// or matches a single variant, and whether a `let` of one variant is
// irrefutable, depends on the build.
#![allow(
    unreachable_patterns,
    irrefutable_let_patterns,
    clippy::match_wildcard_for_single_variants,
    reason = "the backends' variants depend on the build's features and target"
)]

use std::sync::Arc;

use mln_engine::{Renderer, UpdateParameters};
#[cfg(not(target_family = "wasm"))]
use mln_gfx::ExportedFrame;
#[cfg(not(target_family = "wasm"))]
use mln_gfx::Window;
use mln_gfx::gpu::Gpu;
#[cfg(any(not(target_family = "wasm"), has_webgl))]
use mln_gfx::offscreen_target::OffscreenTarget;
use mln_gfx::rendering_stats::RenderingStats;
#[cfg(not(target_family = "wasm"))]
use mln_gfx::ring::Exporter;
#[cfg(any(not(target_family = "wasm"), has_webgl))]
use mln_gfx::ring::{self, RingBackend};
use mln_gfx::{
    ConsumerSync, ExportKind, ExportedRing, FrameImage, FrameTarget, GpuSync, Handoff, RendererBackend, SyncKind,
};
use mln_style::bitmap::PremultipliedImage;
use mln_style::error::Error;
use mln_style::size::Size;

#[cfg(not(has_webgl))]
use super::target::DeviceOptions;
use super::target::{BorrowedRing, Device, FrameTexture, RingKind, Surface, SurfaceKind, SurfaceOverlay};
use super::{backends, gfx_error, gfx_size};

/// A target of the backend `B` that a session draws into.
#[cfg(not(any(all(has_wasm_webgpu, not(has_webgl)), all(has_webgl, not(has_wasm_webgpu)))))]
pub(super) type Target<B> = Box<dyn FrameTarget<Gpu = <B as RendererBackend>::Gpu>>;
#[cfg(all(has_wasm_webgpu, not(has_webgl)))]
pub(super) type Target<B> = <B as LocalBackend>::SurfaceTarget;
#[cfg(all(has_webgl, not(has_wasm_webgpu)))]
pub(super) type Target<B> = <B as LocalBackend>::SurfaceTarget;

/// Frames given back to the host: a ring of its textures, on the backend
/// `B`.
#[cfg(any(not(target_family = "wasm"), has_webgl))]
pub(super) trait Borrowed<B: LocalBackend>: FrameTarget<Gpu = B::Gpu> {
    fn select(&mut self, slot: usize);
    fn release(&mut self, gpu: &mut B::Gpu, slot: usize, consumer: ConsumerSync) -> Result<(), mln_gfx::Error>;
    fn discard(&mut self, gpu: &mut B::Gpu, slot: usize);
    /// Renders into `textures` from now on, and returns the sync after
    /// which the host may use the textures that it let go of.
    fn replace(&mut self, gpu: &mut B::Gpu, textures: B::RingTextures) -> Result<GpuSync, mln_gfx::Error>;
    /// Lets go of its textures, and returns the sync after which the host
    /// may use them. It keeps what the sync names until the next release or
    /// replacement, or until it goes, and draws no frame until then.
    fn release_textures(&mut self, gpu: &mut B::Gpu) -> Result<GpuSync, mln_gfx::Error>;
}

/// Frames queued for the host: a ring of the target's own images, which it
/// exports, on the backend `B`.
#[cfg(not(target_family = "wasm"))]
pub(super) trait Exported<B: RendererBackend>: FrameTarget<Gpu = B::Gpu> {
    fn select(&mut self, slot: usize);
    fn release(&mut self, gpu: &mut B::Gpu, slot: usize, consumer: ConsumerSync) -> Result<(), mln_gfx::Error>;
    fn discard(&mut self, gpu: &mut B::Gpu, slot: usize);
    fn resize_images(&mut self, backend: &mut B, size: mln_gfx::Size, held: &[usize]) -> Result<bool, mln_gfx::Error>;
    fn renew_images(&mut self, backend: &mut B, size: mln_gfx::Size) -> Result<(), mln_gfx::Error>;
    fn release_images(&mut self, gpu: &mut B::Gpu);
    fn size(&self) -> Option<mln_gfx::Size>;
    fn image(&self, slot: usize) -> Option<ExportedFrame>;
}

#[cfg(any(not(target_family = "wasm"), has_webgl))]
impl<R: RingBackend + 'static> Borrowed<R::Renderer> for ring::BorrowedTarget<R>
where
    R::Renderer: LocalBackend<RingTextures = R::Textures>,
{
    fn select(&mut self, slot: usize) {
        ring::BorrowedTarget::select(self, slot);
    }
    fn release(&mut self, gpu: &mut R::Gpu, slot: usize, consumer: ConsumerSync) -> Result<(), mln_gfx::Error> {
        ring::BorrowedTarget::release(self, gpu, slot, consumer)
    }
    fn discard(&mut self, gpu: &mut R::Gpu, slot: usize) {
        ring::BorrowedTarget::discard(self, gpu, slot);
    }
    fn replace(&mut self, gpu: &mut R::Gpu, textures: R::Textures) -> Result<GpuSync, mln_gfx::Error> {
        ring::BorrowedTarget::replace(self, gpu, textures)
    }
    fn release_textures(&mut self, gpu: &mut R::Gpu) -> Result<GpuSync, mln_gfx::Error> {
        ring::BorrowedTarget::release_textures(self, gpu)
    }
}

#[cfg(not(target_family = "wasm"))]
impl<E: Exporter> Exported<<E::Ring as RingBackend>::Renderer> for ring::ExportedTarget<E> {
    fn select(&mut self, slot: usize) {
        ring::ExportedTarget::select(self, slot);
    }
    fn release(
        &mut self,
        gpu: &mut <E::Ring as RingBackend>::Gpu,
        slot: usize,
        consumer: ConsumerSync,
    ) -> Result<(), mln_gfx::Error> {
        ring::ExportedTarget::release(self, gpu, slot, consumer)
    }
    fn discard(&mut self, gpu: &mut <E::Ring as RingBackend>::Gpu, slot: usize) {
        ring::ExportedTarget::discard(self, gpu, slot);
    }
    fn resize_images(
        &mut self,
        backend: &mut <E::Ring as RingBackend>::Renderer,
        size: mln_gfx::Size,
        held: &[usize],
    ) -> Result<bool, mln_gfx::Error> {
        ring::ExportedTarget::resize(self, backend, size, held)
    }
    fn renew_images(
        &mut self,
        backend: &mut <E::Ring as RingBackend>::Renderer,
        size: mln_gfx::Size,
    ) -> Result<(), mln_gfx::Error> {
        ring::ExportedTarget::renew(self, backend, size, &[])
    }
    fn release_images(&mut self, gpu: &mut <E::Ring as RingBackend>::Gpu) {
        ring::ExportedTarget::release_images(self, gpu);
    }
    fn size(&self) -> Option<mln_gfx::Size> {
        ring::ExportedTarget::size(self)
    }
    fn image(&self, slot: usize) -> Option<ExportedFrame> {
        ring::ExportedTarget::image(self, slot)
    }
}

/// What a [`BackendGfx`] draws into, which it makes on its backend.
#[cfg(not(target_family = "wasm"))]
pub(super) enum FramesInit<'a> {
    Offscreen(mln_gfx::Size),
    Borrowed(BorrowedRing, SyncKind),
    Exported { device: &'a Device, ring: &'a ExportedRing, kind: ExportKind, size: mln_gfx::Size, producer: SyncKind },
    Surface(Surface, Option<SurfaceOverlay>, mln_gfx::Size),
}

/// What a [`BackendGfx`] draws into, which it makes on its backend.
#[cfg(target_family = "wasm")]
pub(super) enum FramesInit<'a> {
    Offscreen(mln_gfx::Size),
    #[cfg(has_webgl)]
    Borrowed(BorrowedRing, SyncKind),
    Surface(Surface, Option<SurfaceOverlay>, mln_gfx::Size),
    _Phantom(core::marker::PhantomData<&'a ()>),
}

fn no_ring() -> Error {
    crate::rt_err!(Unsupported, "the session's backend renders into no ring of this kind")
}

pub(super) fn no_surface() -> Error {
    crate::rt_err!(Unsupported, "the session's backend presents to no surface of this kind")
}

/// A backend of the build, and the targets that the session makes on it.
/// A kind of target that a backend has none of fails with `Unsupported`.
pub(super) trait LocalBackend: RendererBackend + Sized {
    /// The host's textures of a ring that the backend renders into.
    type RingTextures;

    /// Concrete surface target on single-backend `wasm32` builds.
    #[cfg(any(all(has_wasm_webgpu, not(has_webgl)), all(has_webgl, not(has_wasm_webgpu))))]
    type SurfaceTarget: FrameTarget<Gpu = Self::Gpu>;

    /// Concrete borrowed ring target on WebGL2-only `wasm32`.
    #[cfg(all(has_webgl, not(has_wasm_webgpu)))]
    type BorrowedTarget: Borrowed<Self>;

    /// The backend's textures of `ring`, `None` for another backend's.
    #[cfg_attr(
        all(target_family = "wasm", not(has_webgl)),
        expect(dead_code, reason = "browser WebGPU has no borrowed rings")
    )]
    fn ring_textures(ring: RingKind) -> Option<Self::RingTextures>;

    /// The backend, by its type.
    fn by_type(&self) -> BackendRef<'_>;

    /// A target on the backend that renders into the ring of `textures`,
    /// handing frames over with sync of the kind `producer`.
    #[cfg(any(not(target_family = "wasm"), all(has_webgl, has_wasm_webgpu)))]
    fn borrowed(&mut self, textures: Self::RingTextures, producer: SyncKind) -> Result<Box<dyn Borrowed<Self>>, Error> {
        let _ = (textures, producer);
        Err(no_ring())
    }

    /// Concrete borrowed ring target on WebGL2-only `wasm32`.
    #[cfg(all(has_webgl, not(has_wasm_webgpu)))]
    fn borrowed(&mut self, textures: Self::RingTextures, producer: SyncKind) -> Result<Self::BorrowedTarget, Error>;

    /// A target on the backend that renders into a ring of `ring.depth`
    /// images of `size` pixels, which it exports as `kind`, and hands frames
    /// over with sync of the kind `producer`.
    #[cfg(not(target_family = "wasm"))]
    fn exported(
        &mut self,
        device: &Device,
        ring: &ExportedRing,
        kind: ExportKind,
        size: mln_gfx::Size,
        producer: SyncKind,
    ) -> Result<Box<dyn Exported<Self>>, Error> {
        let _ = (device, ring, kind, size, producer);
        Err(crate::rt_err!(Unsupported, "the session's backend exports no ring"))
    }

    /// A target on the backend that presents to `surface`, at `size`
    /// pixels, with `overlay` drawn over its frames. Fails with
    /// `Unsupported` when only a backend of the target's own can present to
    /// it: see [`surface_backend`].
    fn surface(
        &mut self,
        surface: Surface,
        overlay: Option<SurfaceOverlay>,
        size: mln_gfx::Size,
    ) -> Result<Target<Self>, Error> {
        let _ = (surface, overlay, size);
        Err(no_surface())
    }
}

/// What a session draws with and into, whatever its backend: the methods of
/// [`LocalTarget`] that reach the backend, each one dynamic call.
pub(super) trait Gfx {
    fn backend(&self) -> BackendRef<'_>;
    fn frames(&self) -> FramesKind;
    fn renderer(&self) -> Option<&Renderer>;
    fn renderer_mut(&mut self) -> Option<&mut Renderer>;
    fn renderer_or(&mut self, make: &mut dyn FnMut(&dyn Gpu) -> Renderer) -> &mut Renderer;
    fn with_gpu(&mut self, f: &mut dyn FnMut(&mut dyn Gpu, Option<&mut Renderer>));
    fn tear_down_renderer(&mut self) -> Option<RenderingStats>;
    fn render(&mut self, update: &Arc<UpdateParameters>) -> Option<Result<Handoff, Error>>;
    fn ready_for_frame(&mut self) -> bool;
    fn with_frame(&mut self, draw: &mut dyn FnMut(&mut dyn Gpu, &FrameImage));
    fn select_slot(&mut self, slot: usize) -> Result<(), Error>;
    fn release_slot(&mut self, slot: usize, consumer: ConsumerSync) -> Result<(), Error>;
    fn discard_slot(&mut self, slot: usize) -> Result<(), Error>;
    #[cfg(not(target_family = "wasm"))]
    fn exported_size(&self) -> Option<mln_gfx::Size>;
    #[cfg(not(target_family = "wasm"))]
    fn resize_exported(&mut self, size: mln_gfx::Size, held: &[usize]) -> Result<bool, Error>;
    #[cfg(not(target_family = "wasm"))]
    fn restore_exported(&mut self, size: mln_gfx::Size) -> Result<(), Error>;
    #[cfg(not(target_family = "wasm"))]
    fn exported_image(&self, slot: usize) -> Option<ExportedFrame>;
    #[cfg(any(not(target_family = "wasm"), has_webgl))]
    fn set_ring(&mut self, ring: BorrowedRing) -> Result<GpuSync, Error>;
    fn resize(&mut self, size: mln_gfx::Size);
    fn read_image(&mut self) -> Result<PremultipliedImage, Error>;
    fn release_surface(&mut self) -> Result<Option<GpuSync>, Error>;
    fn set_surface(
        &mut self,
        surface: Surface,
        overlay: Option<SurfaceOverlay>,
        size: mln_gfx::Size,
    ) -> Result<(), Error>;
}

/// What a session draws into.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FramesKind {
    Offscreen,
    Presenting,
    Borrowed {
        released: bool,
    },
    #[cfg(not(target_family = "wasm"))]
    Exported,
}

/// What a session draws with and into, stored concretely on single-backend
/// `wasm32` builds to eliminate the `dyn Gfx` vtable and allow dead-stripping
/// unused `LocalTarget` methods, and behind `Box<dyn Gfx>` otherwise.
#[cfg(all(has_wasm_webgpu, not(has_webgl)))]
pub(super) type GfxHandle = Box<BackendGfx<mln_webgpu::RendererBackend>>;
#[cfg(all(has_webgl, not(has_wasm_webgpu)))]
pub(super) type GfxHandle = Box<BackendGfx<mln_gl::RendererBackend>>;
#[cfg(not(any(all(has_wasm_webgpu, not(has_webgl)), all(has_webgl, not(has_wasm_webgpu)))))]
pub(super) type GfxHandle = Box<dyn Gfx>;

/// A backend's GPU objects, which the session owns by value: the backend,
/// the target it draws into, and the renderer that draws, once there is
/// one. Each call that reaches the backend's `Gpu` lends it, for its scope,
/// to the renderer and the target. Dropping it tears the renderer and the
/// target down on the `Gpu`, and drops the target before the backend.
pub(super) struct BackendGfx<B: LocalBackend> {
    // Fields drop in order: the target's native objects, such as a swap
    // chain, go while the backend's device and `Gpu` live.
    frames: Frames<B>,
    // Always moved out in `Drop::drop` before `tear_down`, so `ManuallyDrop`
    // avoids emitting unreachable `drop_in_place::<Option<Renderer>>` glue.
    renderer: core::mem::ManuallyDrop<Option<Renderer>>,
    backend: B,
}

/// What a [`BackendGfx`] draws into.
enum Frames<B: LocalBackend> {
    /// Offscreen FBO target for pixel readback (unsupported on browser WebGPU).
    #[cfg(any(not(target_family = "wasm"), has_webgl))]
    Offscreen(OffscreenTarget<B::Gpu>),
    /// `None` once the surface is released.
    Presenting(Option<Target<B>>),
    /// `released` once the target let go of the ring's textures, which it
    /// keeps without them until it gets new ones.
    #[cfg(any(not(target_family = "wasm"), all(has_webgl, has_wasm_webgpu)))]
    Borrowed { target: Box<dyn Borrowed<B>>, released: bool, producer: SyncKind },
    #[cfg(all(has_webgl, not(has_wasm_webgpu)))]
    Borrowed { target: B::BorrowedTarget, released: bool, producer: SyncKind },
    #[cfg(not(target_family = "wasm"))]
    Exported(Box<dyn Exported<B>>),
}

impl<B: LocalBackend> Frames<B> {
    /// The target to draw into, or `None` while there is no surface or ring.
    #[cfg(not(any(all(has_wasm_webgpu, not(has_webgl)), all(has_webgl, not(has_wasm_webgpu)))))]
    fn target(&mut self) -> Option<&mut dyn FrameTarget<Gpu = B::Gpu>> {
        match self {
            #[cfg(any(not(target_family = "wasm"), has_webgl))]
            Frames::Offscreen(target) => Some(target),
            Frames::Presenting(target) => Some(&mut **target.as_mut()?),
            #[cfg(any(not(target_family = "wasm"), has_webgl))]
            Frames::Borrowed { target, released: false, .. } => Some(&mut **target),
            #[cfg(any(not(target_family = "wasm"), has_webgl))]
            Frames::Borrowed { released: true, .. } => None,
            #[cfg(not(target_family = "wasm"))]
            Frames::Exported(target) => Some(&mut **target),
        }
    }

    #[cfg(all(has_wasm_webgpu, not(has_webgl)))]
    fn begin_frame(&mut self, gpu: &mut B::Gpu) -> Option<FrameImage> {
        let Frames::Presenting(target) = self;
        target.as_mut()?.begin_frame(gpu)
    }

    #[cfg(all(has_wasm_webgpu, not(has_webgl)))]
    fn end_frame(&mut self, gpu: &mut B::Gpu) -> Result<Handoff, mln_gfx::Error> {
        let Frames::Presenting(target) = self;
        match target.as_mut() {
            Some(target) => target.end_frame(gpu),
            None => Ok(Handoff::Dropped),
        }
    }

    #[cfg(all(has_wasm_webgpu, not(has_webgl)))]
    fn resize(&mut self, gpu: &mut B::Gpu, size: mln_gfx::Size) {
        let Frames::Presenting(target) = self;
        if let Some(target) = target.as_mut() {
            target.resize(gpu, size);
        }
    }

    #[cfg(all(has_wasm_webgpu, not(has_webgl)))]
    fn tear_down(&mut self, gpu: &mut B::Gpu) {
        let Frames::Presenting(target) = self;
        if let Some(target) = target.as_mut() {
            target.tear_down(gpu);
        }
    }

    #[cfg(all(has_wasm_webgpu, not(has_webgl)))]
    fn has_target(&self) -> bool {
        let Frames::Presenting(target) = self;
        target.is_some()
    }

    #[cfg(all(has_webgl, not(has_wasm_webgpu)))]
    fn has_target(&self) -> bool {
        match self {
            Frames::Offscreen(_) | Frames::Borrowed { released: false, .. } => true,
            Frames::Presenting(target) => target.is_some(),
            Frames::Borrowed { released: true, .. } => false,
        }
    }

    #[cfg(all(has_webgl, not(has_wasm_webgpu)))]
    fn begin_frame(&mut self, gpu: &mut B::Gpu) -> Option<FrameImage> {
        match self {
            Frames::Offscreen(target) => target.begin_frame(gpu),
            Frames::Presenting(target) => target.as_mut()?.begin_frame(gpu),
            Frames::Borrowed { target, released: false, .. } => target.begin_frame(gpu),
            Frames::Borrowed { released: true, .. } => None,
        }
    }

    #[cfg(all(has_webgl, not(has_wasm_webgpu)))]
    fn end_frame(&mut self, gpu: &mut B::Gpu) -> Result<Handoff, mln_gfx::Error> {
        match self {
            Frames::Offscreen(target) => target.end_frame(gpu),
            Frames::Presenting(Some(target)) => target.end_frame(gpu),
            Frames::Borrowed { target, released: false, .. } => target.end_frame(gpu),
            Frames::Presenting(None) | Frames::Borrowed { released: true, .. } => Ok(Handoff::Dropped),
        }
    }

    #[cfg(all(has_webgl, not(has_wasm_webgpu)))]
    fn resize(&mut self, gpu: &mut B::Gpu, size: mln_gfx::Size) {
        match self {
            Frames::Offscreen(target) => target.resize(gpu, size),
            Frames::Presenting(Some(target)) => target.resize(gpu, size),
            Frames::Borrowed { target, released: false, .. } => target.resize(gpu, size),
            Frames::Presenting(None) | Frames::Borrowed { released: true, .. } => {}
        }
    }

    #[cfg(all(has_webgl, not(has_wasm_webgpu)))]
    fn tear_down(&mut self, gpu: &mut B::Gpu) {
        match self {
            Frames::Offscreen(target) => target.tear_down(gpu),
            Frames::Presenting(Some(target)) => target.tear_down(gpu),
            Frames::Borrowed { target, .. } => target.tear_down(gpu),
            Frames::Presenting(None) => {}
        }
    }

    /// The ring that the frames draw into.
    #[cfg(any(not(target_family = "wasm"), all(has_webgl, has_wasm_webgpu)))]
    fn ring(&mut self) -> Result<&mut dyn Borrowed<B>, Error> {
        match self {
            Frames::Borrowed { target, released: false, .. } => Ok(&mut **target),
            Frames::Borrowed { released: true, .. } => Err(crate::rt_err!(InvalidState, "the ring was released")),
            _ => Err(crate::rt_err!(Unsupported, "the target has no ring")),
        }
    }

    /// The ring that the frames draw into on WebGL2-only `wasm32`.
    #[cfg(all(has_webgl, not(has_wasm_webgpu)))]
    fn ring(&mut self) -> Result<&mut B::BorrowedTarget, Error> {
        match self {
            Frames::Borrowed { target, released: false, .. } => Ok(target),
            Frames::Borrowed { released: true, .. } => Err(crate::rt_err!(InvalidState, "the ring was released")),
            _ => Err(crate::rt_err!(Unsupported, "the target has no ring")),
        }
    }
}

/// `backend`, and what `init` says it draws into, made on it.
pub(super) fn gfx<B: LocalBackend>(mut backend: B, init: FramesInit<'_>) -> Result<Box<BackendGfx<B>>, Error> {
    let frames = match init {
        #[cfg(any(not(target_family = "wasm"), has_webgl))]
        FramesInit::Offscreen(size) => Frames::Offscreen(OffscreenTarget::new(size)),
        #[cfg(all(target_family = "wasm", not(has_webgl)))]
        FramesInit::Offscreen(size) => {
            let _ = size;
            return Err(crate::rt_err!(Unsupported, "the browser WebGPU build renders into canvases only"));
        }
        #[cfg(any(not(target_family = "wasm"), has_webgl))]
        FramesInit::Borrowed(ring, producer) => {
            let textures = B::ring_textures(ring.kind).ok_or_else(no_ring)?;
            Frames::Borrowed { target: backend.borrowed(textures, producer)?, released: false, producer }
        }
        #[cfg(not(target_family = "wasm"))]
        FramesInit::Exported { device, ring, kind, size, producer } => {
            Frames::Exported(backend.exported(device, ring, kind, size, producer)?)
        }
        FramesInit::Surface(surface, overlay, size) => {
            Frames::Presenting(Some(backend.surface(surface, overlay, size)?))
        }
        #[cfg(target_family = "wasm")]
        FramesInit::_Phantom(_) => return Err(crate::rt_err!(Unsupported, "not supported on this platform")),
    };
    Ok(Box::new(BackendGfx { backend, frames, renderer: core::mem::ManuallyDrop::new(None) }))
}

/// `backend`, presenting with `target`.
#[cfg_attr(
    not(any(feature = "gl", has_vulkan)),
    expect(dead_code, reason = "only Vulkan and OpenGL make backends of a surface's own")
)]
#[cfg(not(any(all(has_wasm_webgpu, not(has_webgl)), all(has_webgl, not(has_wasm_webgpu)))))]
pub(super) fn presenting<B: LocalBackend>(
    backend: B,
    target: impl FrameTarget<Gpu = B::Gpu> + 'static,
) -> Box<BackendGfx<B>> {
    Box::new(BackendGfx {
        backend,
        frames: Frames::Presenting(Some(Box::new(target))),
        renderer: core::mem::ManuallyDrop::new(None),
    })
}

/// `backend`, presenting with its concrete surface `target` on single-backend `wasm32`.
#[cfg(all(has_webgl, not(has_wasm_webgpu)))]
pub(super) fn presenting<B: LocalBackend>(backend: B, target: Target<B>) -> Box<BackendGfx<B>> {
    Box::new(BackendGfx {
        backend,
        frames: Frames::Presenting(Some(target)),
        renderer: core::mem::ManuallyDrop::new(None),
    })
}

impl<B: LocalBackend> Gfx for BackendGfx<B> {
    fn backend(&self) -> BackendRef<'_> {
        self.backend.by_type()
    }

    fn frames(&self) -> FramesKind {
        match &self.frames {
            #[cfg(any(not(target_family = "wasm"), has_webgl))]
            Frames::Offscreen(_) => FramesKind::Offscreen,
            Frames::Presenting(_) => FramesKind::Presenting,
            #[cfg(any(not(target_family = "wasm"), has_webgl))]
            Frames::Borrowed { released, .. } => FramesKind::Borrowed { released: *released },
            #[cfg(not(target_family = "wasm"))]
            Frames::Exported(_) => FramesKind::Exported,
        }
    }

    fn renderer(&self) -> Option<&Renderer> {
        self.renderer.as_ref()
    }

    fn renderer_mut(&mut self) -> Option<&mut Renderer> {
        self.renderer.as_mut()
    }

    fn renderer_or(&mut self, make: &mut dyn FnMut(&dyn Gpu) -> Renderer) -> &mut Renderer {
        let BackendGfx { backend, renderer, .. } = self;
        renderer.get_or_insert_with(|| make(&*backend.gpu()))
    }

    fn with_gpu(&mut self, f: &mut dyn FnMut(&mut dyn Gpu, Option<&mut Renderer>)) {
        f(&mut *self.backend.gpu(), self.renderer.as_mut());
    }

    fn tear_down_renderer(&mut self) -> Option<RenderingStats> {
        let renderer = self.renderer.take()?;
        Some(renderer.tear_down(&mut *self.backend.gpu()))
    }

    fn render(&mut self, update: &Arc<UpdateParameters>) -> Option<Result<Handoff, Error>> {
        let renderer = self.renderer.as_mut()?;
        #[cfg(not(any(all(has_wasm_webgpu, not(has_webgl)), all(has_webgl, not(has_wasm_webgpu)))))]
        let target = self.frames.target()?;
        #[cfg(any(all(has_wasm_webgpu, not(has_webgl)), all(has_webgl, not(has_wasm_webgpu))))]
        if !self.frames.has_target() {
            return None;
        }
        let mut gpu = self.backend.gpu();
        let gpu = &mut *gpu;
        let frame = renderer.update(gpu, update)?;
        #[cfg(not(any(all(has_wasm_webgpu, not(has_webgl)), all(has_webgl, not(has_wasm_webgpu)))))]
        let image = target.begin_frame(gpu)?;
        #[cfg(any(all(has_wasm_webgpu, not(has_webgl)), all(has_webgl, not(has_wasm_webgpu))))]
        let image = self.frames.begin_frame(gpu)?;
        let drawn = renderer.render(gpu, &image, frame);
        #[cfg(not(any(all(has_wasm_webgpu, not(has_webgl)), all(has_webgl, not(has_wasm_webgpu)))))]
        let handoff = target.end_frame(gpu);
        #[cfg(any(all(has_wasm_webgpu, not(has_webgl)), all(has_webgl, not(has_wasm_webgpu))))]
        let handoff = self.frames.end_frame(gpu);
        #[cfg_attr(target_family = "wasm", expect(clippy::clone_on_copy, reason = "non-Copy on native"))]
        let result = handoff.clone().map_err(gfx_error);
        renderer.finish_frame(gpu, drawn, handoff);
        Some(result)
    }

    fn ready_for_frame(&mut self) -> bool {
        #[cfg(not(any(all(has_wasm_webgpu, not(has_webgl)), all(has_webgl, not(has_wasm_webgpu)))))]
        {
            let Some(target) = self.frames.target() else { return false };
            target.begin_frame(&mut self.backend.gpu()).is_some()
        }
        #[cfg(any(all(has_wasm_webgpu, not(has_webgl)), all(has_webgl, not(has_wasm_webgpu))))]
        self.frames.begin_frame(&mut self.backend.gpu()).is_some()
    }

    fn with_frame(&mut self, draw: &mut dyn FnMut(&mut dyn Gpu, &FrameImage)) {
        #[cfg(not(any(all(has_wasm_webgpu, not(has_webgl)), all(has_webgl, not(has_wasm_webgpu)))))]
        let Some(target) = self.frames.target() else { return };
        let mut gpu = self.backend.gpu();
        #[cfg(not(any(all(has_wasm_webgpu, not(has_webgl)), all(has_webgl, not(has_wasm_webgpu)))))]
        let image = target.begin_frame(&mut gpu);
        #[cfg(any(all(has_wasm_webgpu, not(has_webgl)), all(has_webgl, not(has_wasm_webgpu))))]
        let image = self.frames.begin_frame(&mut gpu);
        if let Some(image) = image {
            draw(&mut *gpu, &image);
        }
    }

    fn select_slot(&mut self, slot: usize) -> Result<(), Error> {
        #[cfg(all(target_family = "wasm", not(has_webgl)))]
        {
            let _ = slot;
            Err(crate::rt_err!(Unsupported, "the target has no ring"))
        }
        #[cfg(any(not(target_family = "wasm"), has_webgl))]
        {
            match &mut self.frames {
                #[cfg(not(target_family = "wasm"))]
                Frames::Exported(target) => target.select(slot),
                frames => frames.ring()?.select(slot),
            }
            Ok(())
        }
    }

    fn release_slot(&mut self, slot: usize, consumer: ConsumerSync) -> Result<(), Error> {
        #[cfg(all(target_family = "wasm", not(has_webgl)))]
        {
            let _ = (slot, consumer);
            Err(crate::rt_err!(Unsupported, "the target has no ring"))
        }
        #[cfg(any(not(target_family = "wasm"), has_webgl))]
        {
            let gpu = &mut *self.backend.gpu();
            match &mut self.frames {
                #[cfg(not(target_family = "wasm"))]
                Frames::Exported(target) => target.release(gpu, slot, consumer),
                frames => frames.ring()?.release(gpu, slot, consumer),
            }
            .map_err(gfx_error)
        }
    }

    fn discard_slot(&mut self, slot: usize) -> Result<(), Error> {
        #[cfg(all(target_family = "wasm", not(has_webgl)))]
        {
            let _ = slot;
            Err(crate::rt_err!(Unsupported, "the target has no ring"))
        }
        #[cfg(any(not(target_family = "wasm"), has_webgl))]
        {
            let gpu = &mut *self.backend.gpu();
            match &mut self.frames {
                #[cfg(not(target_family = "wasm"))]
                Frames::Exported(target) => target.discard(gpu, slot),
                frames => frames.ring()?.discard(gpu, slot),
            }
            Ok(())
        }
    }

    #[cfg(not(target_family = "wasm"))]
    fn exported_size(&self) -> Option<mln_gfx::Size> {
        match &self.frames {
            Frames::Exported(target) => target.size(),
            _ => None,
        }
    }

    #[cfg(not(target_family = "wasm"))]
    fn resize_exported(&mut self, size: mln_gfx::Size, held: &[usize]) -> Result<bool, Error> {
        match &mut self.frames {
            Frames::Exported(target) => target.resize_images(&mut self.backend, size, held).map_err(gfx_error),
            _ => Err(crate::rt_err!(Unsupported, "the target exports no ring")),
        }
    }

    #[cfg(not(target_family = "wasm"))]
    fn restore_exported(&mut self, size: mln_gfx::Size) -> Result<(), Error> {
        match &mut self.frames {
            Frames::Exported(target) => target.renew_images(&mut self.backend, size).map_err(gfx_error),
            _ => Err(crate::rt_err!(Unsupported, "the target exports no ring")),
        }
    }

    #[cfg(not(target_family = "wasm"))]
    fn exported_image(&self, slot: usize) -> Option<ExportedFrame> {
        match &self.frames {
            Frames::Exported(target) => target.image(slot),
            _ => None,
        }
    }

    #[cfg(any(not(target_family = "wasm"), has_webgl))]
    fn set_ring(&mut self, ring: BorrowedRing) -> Result<GpuSync, Error> {
        let Frames::Borrowed { target, released, producer } = &mut self.frames else {
            return Err(crate::rt_err!(Unsupported, "the target has no ring"));
        };
        let textures = B::ring_textures(ring.kind).ok_or_else(no_ring)?;
        if !*released {
            return target.replace(&mut self.backend.gpu(), textures).map_err(gfx_error);
        }
        // The released target, which kept what its release's sync names
        // until now, goes once its frames are done.
        let next = self.backend.borrowed(textures, *producer)?;
        std::mem::replace(target, next).tear_down(&mut self.backend.gpu());
        *released = false;
        Ok(GpuSync::of(SyncKind::CpuComplete))
    }

    fn resize(&mut self, size: mln_gfx::Size) {
        #[cfg(not(any(all(has_wasm_webgpu, not(has_webgl)), all(has_webgl, not(has_wasm_webgpu)))))]
        if let Some(target) = self.frames.target() {
            target.resize(&mut self.backend.gpu(), size);
        }
        #[cfg(any(all(has_wasm_webgpu, not(has_webgl)), all(has_webgl, not(has_wasm_webgpu))))]
        self.frames.resize(&mut self.backend.gpu(), size);
    }

    fn read_image(&mut self) -> Result<PremultipliedImage, Error> {
        match &mut self.frames {
            #[cfg(any(not(target_family = "wasm"), has_webgl))]
            Frames::Offscreen(target) => {
                let pixels = target.read_image(&mut self.backend.gpu()).map_err(gfx_error)?;
                Ok(PremultipliedImage::from_vec(Size::new(pixels.size.width, pixels.size.height), pixels.data))
            }
            Frames::Presenting(_) => Err(crate::rt_err!(Unsupported, "a surface session can't read its frames back")),
            #[cfg(not(target_family = "wasm"))]
            Frames::Borrowed { .. } | Frames::Exported(_) => {
                Err(crate::rt_err!(Unsupported, "a ring's frames are the host's to read"))
            }
            #[cfg(all(target_family = "wasm", has_webgl))]
            Frames::Borrowed { .. } => Err(crate::rt_err!(Unsupported, "a ring's frames are the host's to read")),
        }
    }

    fn release_surface(&mut self) -> Result<Option<GpuSync>, Error> {
        let gpu = &mut *self.backend.gpu();
        match &mut self.frames {
            Frames::Presenting(target) => {
                if let Some(mut target) = target.take() {
                    target.tear_down(gpu);
                }
                Ok(None)
            }
            #[cfg(any(not(target_family = "wasm"), has_webgl))]
            Frames::Borrowed { released: true, .. } => Ok(Some(GpuSync::of(SyncKind::CpuComplete))),
            #[cfg(any(not(target_family = "wasm"), has_webgl))]
            Frames::Borrowed { target, released, .. } => {
                let sync = target.release_textures(gpu).map_err(gfx_error)?;
                *released = true;
                Ok(Some(sync))
            }
            #[cfg(any(not(target_family = "wasm"), has_webgl))]
            Frames::Offscreen(_) => Ok(None),
            #[cfg(not(target_family = "wasm"))]
            Frames::Exported(target) => {
                target.release_images(gpu);
                Ok(None)
            }
        }
    }

    fn set_surface(
        &mut self,
        surface: Surface,
        overlay: Option<SurfaceOverlay>,
        size: mln_gfx::Size,
    ) -> Result<(), Error> {
        let target = self.backend.surface(surface, overlay, size)?;
        if let Frames::Presenting(old) = &mut self.frames
            && let Some(mut old) = old.take()
        {
            old.tear_down(&mut self.backend.gpu());
        }
        self.frames = Frames::Presenting(Some(target));
        Ok(())
    }
}

impl<B: LocalBackend> Drop for BackendGfx<B> {
    fn drop(&mut self) {
        let renderer = self.renderer.take();
        let mut gpu = self.backend.gpu();
        if let Some(renderer) = renderer {
            renderer.tear_down(&mut *gpu);
        }
        #[cfg(any(all(has_wasm_webgpu, not(has_webgl)), all(has_webgl, not(has_wasm_webgpu))))]
        self.frames.tear_down(&mut gpu);
        #[cfg(not(any(all(has_wasm_webgpu, not(has_webgl)), all(has_webgl, not(has_wasm_webgpu)))))]
        {
            // A released ring keeps the objects that its release's sync names.
            #[cfg(any(not(target_family = "wasm"), has_webgl))]
            if let Frames::Borrowed { target, .. } = &mut self.frames {
                target.tear_down(&mut gpu);
                return;
            }
            if let Some(target) = self.frames.target() {
                target.tear_down(&mut gpu);
            }
        }
    }
}

/// A backend on `device`, and what `init` says it draws into.
fn new_gfx(device: &Device, init: FramesInit<'_>) -> Result<GfxHandle, Error> {
    match device {
        #[cfg(feature = "webgpu")]
        Device::WebGpu(device) => Ok(backends::webgpu::new_gfx(device, init)?),
        #[cfg(has_metal)]
        Device::Metal(device) => Ok(backends::metal::new_gfx(device, init)?),
        #[cfg(has_vulkan)]
        Device::Vulkan(device) => Ok(backends::vulkan::new_gfx(device, init)?),
        #[cfg(has_d3d12)]
        Device::D3d12(device) => Ok(backends::d3d12::new_gfx(device, init)?),
        #[cfg(has_native_gl)]
        Device::Gl(device) => Ok(backends::gl::new_gfx_native(device, init)?),
        #[cfg(has_webgl)]
        Device::WebGl(device) => Ok(backends::gl::new_gfx_webgl(device.as_ref(), init)?),
    }
}

/// The overlay of the backend that `own` picks out of `overlay`. Fails with
/// `Unsupported` for another backend's.
#[cfg_attr(
    not(any(feature = "webgpu", has_metal, has_vulkan, has_d3d12, has_gl_window)),
    expect(dead_code, reason = "a build without a backend that takes overlays uses none")
)]
pub(super) fn overlay_of<T>(
    overlay: Option<SurfaceOverlay>,
    own: impl FnOnce(SurfaceOverlay) -> Result<T, SurfaceOverlay>,
) -> Result<Option<T>, Error> {
    overlay
        .map(own)
        .transpose()
        .map_err(|_| crate::rt_err!(Unsupported, "the surface's overlay is for another backend than the session's"))
}

/// A backend of the target's own on `device` and a target that presents to
/// `surface` with `overlay` drawn over its frames, for the backends whose
/// context or device is made for the window: Vulkan's, whose instance and
/// device take the window's surface extensions, and OpenGL ES's, whose
/// context is of the window's display.
fn surface_backend(
    device: &Device,
    surface: Surface,
    overlay: Option<SurfaceOverlay>,
    size: mln_gfx::Size,
) -> Result<GfxHandle, Error> {
    let cap_frame_rate = surface.cap_frame_rate;
    match (device, surface.kind) {
        #[cfg(has_vulkan)]
        (Device::Vulkan(device), SurfaceKind::Window(window)) => {
            Ok(backends::vulkan::window_surface_gfx(device, window, overlay, size, cap_frame_rate)?)
        }
        #[cfg(has_vulkan)]
        (Device::Vulkan(device), kind @ SurfaceKind::Vulkan(_)) => {
            Ok(backends::vulkan::host_surface_gfx(device, kind, overlay, size, cap_frame_rate)?)
        }
        #[cfg(has_native_gl)]
        (Device::Gl(device), SurfaceKind::Gl(host)) => {
            Ok(backends::gl::host_surface_gfx(device, host, overlay.as_ref(), size)?)
        }
        #[cfg(has_gl_window)]
        (Device::Gl(_), SurfaceKind::Window(window)) => {
            Ok(backends::gl::window_surface_gfx(window, overlay, size, cap_frame_rate)?)
        }
        #[cfg(has_webgl)]
        (Device::WebGl(wrapped), SurfaceKind::WebCanvas { canvas, .. }) => {
            Ok(backends::gl::web_canvas_gfx(wrapped.as_ref(), canvas, size)?)
        }
        (_, kind) => new_gfx(device, FramesInit::Surface(Surface { kind, cap_frame_rate }, overlay, size)),
    }
}

/// A target's backend, by its type, for a host that reads what the backend
/// tells of its device.
#[non_exhaustive]
pub enum BackendRef<'a> {
    #[cfg(feature = "webgpu")]
    WebGpu(&'a mln_webgpu::RendererBackend),
    #[cfg(has_metal)]
    Metal(&'a mln_mtl::RendererBackend),
    #[cfg(has_vulkan)]
    Vulkan(&'a mln_vulkan::RendererBackend),
    #[cfg(has_d3d12)]
    D3d12(&'a mln_d3d12::RendererBackend),
    #[cfg(feature = "gl")]
    Gl(&'a mln_gl::RendererBackend),
}

/// A render target built on this thread: the backend, on the target's
/// device, the frames it draws into, and the renderer that draws them,
/// which the target owns and lends the backend's `Gpu` to.
pub struct LocalTarget {
    device: Device,
    gfx: GfxHandle,
    /// The window that a surface target presents to, if it presents to one.
    #[cfg(not(target_family = "wasm"))]
    window: Option<Arc<dyn Window>>,
}

impl LocalTarget {
    /// An offscreen target of `size` pixels on `device`, or on a device that
    /// [`Device::new`] makes when that is `None`.
    ///
    /// Fails as [`Device::new`] does, and with the backend's error when it
    /// can't render on the device.
    pub fn offscreen(device: Option<Device>, size: Size) -> Result<LocalTarget, Error> {
        let device = match device {
            Some(device) => device,
            #[cfg(has_webgl)]
            None => Device::WebGl(None),
            #[cfg(not(has_webgl))]
            None => Device::new(DeviceOptions::default())?,
        };
        let gfx = new_gfx(&device, FramesInit::Offscreen(gfx_size(size)))?;
        Ok(LocalTarget {
            device,
            gfx,
            #[cfg(not(target_family = "wasm"))]
            window: None,
        })
    }

    /// A target of `size` pixels that presents to `surface`, with `overlay`
    /// drawn over its frames, on `device` or, when that is `None`, on the
    /// device the surface's kind takes
    /// ([`RenderTarget::Surface`](super::RenderTarget::Surface)).
    ///
    /// Fails with [`ErrorKind::InvalidArgument`](mln_style::error::ErrorKind) for a
    /// surface that the host made without the host's device, with
    /// [`ErrorKind::InvalidState`](mln_style::error::ErrorKind) for a window or
    /// surface without an area to present to, such as a minimized window,
    /// with [`ErrorKind::Unsupported`](mln_style::error::ErrorKind) when the device
    /// can't present to the surface or draw the overlay, and with the error
    /// of the device or the window's surface.
    pub fn surface(
        surface: Surface,
        overlay: Option<SurfaceOverlay>,
        device: Option<Device>,
        size: Size,
    ) -> Result<LocalTarget, Error> {
        surface.check_area()?;
        #[cfg(not(target_family = "wasm"))]
        let window = surface.host_window();
        let device = match device {
            Some(device) => device,
            None => default_surface_device(&surface)?,
        };
        let gfx = surface_backend(&device, surface, overlay, gfx_size(size))?;
        Ok(LocalTarget {
            device,
            gfx,
            #[cfg(not(target_family = "wasm"))]
            window,
        })
    }

    /// A target of `size` pixels on `device` that renders into the host's
    /// `ring`, and hands each frame over with sync of the kind `producer`.
    ///
    /// Fails with [`ErrorKind::Unsupported`](mln_style::error::ErrorKind) when the
    /// device can't render into the ring with `producer`, and with the
    /// backend's error.
    pub fn borrowed(device: Device, ring: BorrowedRing, producer: SyncKind) -> Result<LocalTarget, Error> {
        #[cfg(all(target_family = "wasm", not(has_webgl)))]
        {
            let _ = (device, ring, producer);
            Err(no_ring())
        }
        #[cfg(any(not(target_family = "wasm"), has_webgl))]
        {
            let gfx = new_gfx(&device, FramesInit::Borrowed(ring, producer))?;
            Ok(LocalTarget {
                device,
                gfx,
                #[cfg(not(target_family = "wasm"))]
                window: None,
            })
        }
    }

    /// A target on `device` that renders into a ring of `ring.depth` images
    /// of `size` pixels, which it exports as `kind`, one that
    /// [`Device::export_plan`] picked, and hands each frame over with sync of
    /// the kind `producer`.
    ///
    /// Fails with [`ErrorKind::Unsupported`](mln_style::error::ErrorKind) when the
    /// device can't export `kind` or hand frames over with `producer`, and
    /// with the backend's error.
    pub fn exported(
        device: Device,
        ring: &ExportedRing,
        kind: ExportKind,
        size: Size,
        producer: SyncKind,
    ) -> Result<LocalTarget, Error> {
        #[cfg(target_family = "wasm")]
        {
            let _ = (device, ring, kind, size, producer);
            Err(crate::rt_err!(Unsupported, "the session's backend exports no ring"))
        }
        #[cfg(not(target_family = "wasm"))]
        {
            let gfx =
                new_gfx(&device, FramesInit::Exported { device: &device, ring, kind, size: gfx_size(size), producer })?;
            Ok(LocalTarget { device, gfx, window: None })
        }
    }

    /// The device the target renders on.
    #[must_use]
    pub fn device(&self) -> &Device {
        &self.device
    }

    /// The backend the target and its renderer draw with.
    #[must_use]
    pub fn backend(&self) -> BackendRef<'_> {
        self.gfx.backend()
    }

    /// Runs `f` with the backend's `Gpu`, as when the host waits for the
    /// frames drawn so far.
    pub fn with_gpu(&mut self, mut f: impl FnMut(&mut dyn Gpu)) {
        self.gfx.with_gpu(&mut |gpu, _| f(gpu));
    }

    /// The renderer that draws into the target, which `make` makes with the
    /// backend's `Gpu` unless the target has one: the renderer draws with
    /// that `Gpu` only.
    pub fn renderer_or(&mut self, mut make: impl FnMut(&dyn Gpu) -> Renderer) -> &mut Renderer {
        self.gfx.renderer_or(&mut make)
    }

    /// The renderer that draws into the target, if it has one.
    #[must_use]
    pub fn renderer(&self) -> Option<&Renderer> {
        self.gfx.renderer()
    }

    /// The renderer that draws into the target, if it has one.
    pub fn renderer_mut(&mut self) -> Option<&mut Renderer> {
        self.gfx.renderer_mut()
    }

    /// Runs `f` with the target's renderer and the backend's `Gpu`, which the
    /// renderer's calls that make, draw or free its GPU objects take, or
    /// returns `None` without a renderer.
    pub fn with_renderer<R>(&mut self, f: impl FnOnce(&mut Renderer, &mut dyn Gpu) -> R) -> Option<R> {
        self.gfx.renderer()?;
        let (mut f, mut result) = (Some(f), None);
        self.gfx.with_gpu(&mut |gpu, renderer| {
            if let (Some(renderer), Some(f)) = (renderer, f.take()) {
                result = Some(f(renderer, gpu));
            }
        });
        result
    }

    /// Tears the renderer down on the backend's `Gpu`, if the target has
    /// one, and returns its rendering stats as it leaves them.
    pub fn tear_down_renderer(&mut self) -> Option<RenderingStats> {
        self.gfx.tear_down_renderer()
    }

    /// Draws `update` with the target's renderer into a frame: the target
    /// begins the frame, the renderer draws into it, and the target ends
    /// it. Returns where the frame went, or `None` when nothing was drawn:
    /// there is no renderer, the target had nothing to draw into, or there
    /// was nothing to draw.
    pub fn render(&mut self, update: &Arc<UpdateParameters>) -> Option<Result<Handoff, Error>> {
        self.gfx.render(update)
    }

    /// Runs `draw` with the backend's `Gpu` and the textures of the target's
    /// frame, to draw into them alongside the map. The frame is the one the
    /// next render draws into, which the target begins unless it has
    /// begun it. `None` when the target has nothing to draw into now.
    pub fn with_frame<R>(&mut self, draw: impl FnOnce(&mut dyn Gpu, &FrameImage) -> R) -> Option<R> {
        let (mut draw, mut result) = (Some(draw), None);
        self.gfx.with_frame(&mut |gpu, image| result = draw.take().map(|draw| draw(gpu, image)));
        result
    }

    /// Whether the target can take a frame now: its window, if any, has an
    /// area to present to, and it begins a frame, which a surface needs a
    /// texture for, and which the next render draws into.
    pub fn ready_for_frame(&mut self) -> bool {
        self.window_has_area() && self.gfx.ready_for_frame()
    }

    /// Whether the target can take a frame as far as its window says: it
    /// presents to no window, or to one with an area to present to
    /// ([`mln_gfx::window::has_area`]).
    #[must_use]
    #[cfg_attr(target_family = "wasm", expect(clippy::unused_self, reason = "checks native window area"))]
    pub fn window_has_area(&self) -> bool {
        #[cfg(target_family = "wasm")]
        {
            true
        }
        #[cfg(not(target_family = "wasm"))]
        self.window.as_deref().is_none_or(mln_gfx::window::has_area)
    }

    /// Whether frames are presented to a window or surface.
    #[must_use]
    pub fn is_presenting(&self) -> bool {
        self.gfx.frames() == FramesKind::Presenting
    }

    /// Whether frames go to the host's ring.
    #[must_use]
    pub fn is_borrowed(&self) -> bool {
        matches!(self.gfx.frames(), FramesKind::Borrowed { .. })
    }

    /// Whether the target is a ring that let go of its textures.
    #[must_use]
    pub fn ring_released(&self) -> bool {
        self.gfx.frames() == FramesKind::Borrowed { released: true }
    }

    /// Whether frames are read back rather than presented.
    #[must_use]
    pub fn is_offscreen(&self) -> bool {
        self.gfx.frames() == FramesKind::Offscreen
    }

    /// Has the next frame render into the ring's texture at `slot`.
    pub fn select_slot(&mut self, slot: usize) -> Result<(), Error> {
        self.gfx.select_slot(slot)
    }

    /// The host gave the ring's texture at `slot` back: the next frame
    /// rendered into it waits for `consumer`.
    pub fn release_slot(&mut self, slot: usize, consumer: ConsumerSync) -> Result<(), Error> {
        self.gfx.release_slot(slot, consumer)
    }

    /// The host gave up the ring's texture at `slot`, which the target
    /// renders into no more.
    pub fn discard_slot(&mut self, slot: usize) -> Result<(), Error> {
        self.gfx.discard_slot(slot)
    }

    /// The size in pixels of an exported ring's images, or `None` for
    /// another target or a ring that let go of its images.
    #[must_use]
    #[cfg_attr(target_family = "wasm", expect(clippy::unused_self, reason = "exported rings are native-only"))]
    pub fn exported_size(&self) -> Option<Size> {
        #[cfg(target_family = "wasm")]
        {
            None
        }
        #[cfg(not(target_family = "wasm"))]
        self.gfx.exported_size().map(|size| Size::new(size.width, size.height))
    }

    /// Renders an exported ring's next frames into images of `size` pixels.
    /// The frames that the host holds, at `held` slots, keep their images.
    /// Returns whether the ring has new images, which it doesn't when they
    /// have `size` already.
    ///
    /// Fails with [`ErrorKind::Unsupported`](mln_style::error::ErrorKind) for a
    /// target that isn't an exported ring, and with the backend's error, when
    /// the ring keeps its images.
    #[cfg_attr(target_family = "wasm", expect(clippy::unused_self, reason = "exported rings are native-only"))]
    pub fn resize_exported(&mut self, size: Size, held: &[usize]) -> Result<bool, Error> {
        #[cfg(target_family = "wasm")]
        {
            let _ = (size, held);
            Err(crate::rt_err!(Unsupported, "the target exports no ring"))
        }
        #[cfg(not(target_family = "wasm"))]
        self.gfx.resize_exported(gfx_size(size), held)
    }

    /// Gives an exported ring new images of `size` pixels, which frames draw
    /// into from now on, also after it let go of its images. The host holds
    /// none of its frames.
    ///
    /// Fails with [`ErrorKind::Unsupported`](mln_style::error::ErrorKind) for a
    /// target that isn't an exported ring, and with the backend's error, when
    /// the ring keeps the images it had, if any.
    #[cfg_attr(target_family = "wasm", expect(clippy::unused_self, reason = "exported rings are native-only"))]
    pub fn restore_exported(&mut self, size: Size) -> Result<(), Error> {
        #[cfg(target_family = "wasm")]
        {
            let _ = size;
            Err(crate::rt_err!(Unsupported, "the target exports no ring"))
        }
        #[cfg(not(target_family = "wasm"))]
        self.gfx.restore_exported(gfx_size(size))
    }

    /// The exported image of the frame at `slot`, of the size it has.
    #[must_use]
    #[cfg_attr(target_family = "wasm", expect(clippy::unused_self, reason = "exported rings are native-only"))]
    pub fn exported_texture(&self, slot: usize) -> Option<FrameTexture> {
        #[cfg(target_family = "wasm")]
        {
            let _ = slot;
            None
        }
        #[cfg(not(target_family = "wasm"))]
        {
            let image = self.gfx.exported_image(slot)?;
            Some(FrameTexture::exported(image, &self.device))
        }
    }

    /// Renders into `ring` from now on, in place of the ring's textures, and
    /// returns the sync after which the host may use the textures that it
    /// let go of: of the target's producer kind, or
    /// [`SyncKind::CpuComplete`] when it had none since a release.
    ///
    /// Fails with [`ErrorKind::Unsupported`](mln_style::error::ErrorKind) for a
    /// target that isn't a ring, or a ring of another format, and with the
    /// backend's error. The target then keeps its textures.
    #[cfg(any(not(target_family = "wasm"), has_webgl))]
    pub(crate) fn set_ring(&mut self, ring: BorrowedRing) -> Result<GpuSync, Error> {
        self.gfx.set_ring(ring)
    }

    /// Draws the next frame at `size` pixels.
    pub fn resize(&mut self, size: Size) {
        self.gfx.resize(gfx_size(size));
    }

    /// The last frame's pixels.
    ///
    /// Fails with [`ErrorKind::Unsupported`](mln_style::error::ErrorKind) for a
    /// target that presents its frames, with
    /// [`ErrorKind::InvalidState`](mln_style::error::ErrorKind) before a frame, and
    /// with [`ErrorKind::Failed`](mln_style::error::ErrorKind) where the backend
    /// reads nothing back.
    pub fn read_image(&mut self) -> Result<PremultipliedImage, Error> {
        self.gfx.read_image()
    }

    /// Lets go of a surface target's surface, or of a ring's textures, and
    /// returns, for a ring, the sync after which the host may use them. The
    /// backend and its renderer stay.
    ///
    /// Fails with [`ErrorKind::Failed`](mln_style::error::ErrorKind) when a ring
    /// can't submit its work on the textures, which it keeps then.
    pub(crate) fn release_surface(&mut self) -> Result<Option<GpuSync>, Error> {
        let sync = self.gfx.release_surface()?;
        #[cfg(not(target_family = "wasm"))]
        if self.is_presenting() {
            self.window = None;
        }
        Ok(sync)
    }

    /// Presents to `surface` at `size` pixels from now on, with `overlay`
    /// drawn over its frames, in place of the surface the target has, if
    /// any: on the same backend where it can present to `surface`, and on a
    /// new one of the device otherwise, which the target then returns true
    /// for, and which draws no overlay. The renderer on the old backend is
    /// torn down with it, and the target has none until one is made again
    /// on the new backend ([`renderer_or`](Self::renderer_or)).
    ///
    /// Fails with [`ErrorKind::Unsupported`](mln_style::error::ErrorKind) for an
    /// offscreen target or when the device can't present to `surface`, and
    /// as [`surface`](Self::surface) does. The target then keeps what it
    /// had.
    pub fn set_surface(
        &mut self,
        surface: Surface,
        overlay: Option<SurfaceOverlay>,
        size: Size,
    ) -> Result<bool, Error> {
        if !self.is_presenting() {
            return Err(crate::rt_err!(Unsupported, "only a surface target presents to another surface"));
        }
        surface.check_area()?;
        #[cfg(not(target_family = "wasm"))]
        let window = surface.host_window();
        #[cfg(not(target_family = "wasm"))]
        let retry = surface.clone_window();
        let size = gfx_size(size);
        let new_backend = match self.gfx.set_surface(surface, overlay, size) {
            Ok(()) => false,
            #[cfg(not(target_family = "wasm"))]
            Err(error) if error.kind == mln_style::error::ErrorKind::Unsupported => {
                let surface = retry.ok_or(error)?;
                self.gfx = surface_backend(&self.device, surface, None, size)?;
                true
            }
            Err(error) => return Err(error),
        };
        #[cfg(not(target_family = "wasm"))]
        {
            self.window = window;
        }
        Ok(new_backend)
    }
}

/// The device a surface renders on without the host's: the native one where
/// its backend takes the surface's kind.
#[cfg_attr(has_webgl, expect(clippy::unnecessary_wraps, reason = "other backends can fail"))]
fn default_surface_device(surface: &Surface) -> Result<Device, Error> {
    match surface.kind {
        #[cfg(not(target_family = "wasm"))]
        SurfaceKind::Window(_) => Device::new(DeviceOptions::default()),
        #[cfg(has_metal)]
        SurfaceKind::MetalLayer(_) => Device::with_backend(super::target::BackendType::Metal, DeviceOptions::default()),
        #[cfg(has_native_webgpu)]
        SurfaceKind::Wgpu(_) => {
            Err(crate::rt_err!(InvalidArgument, "a surface that the host made needs the host's device"))
        }
        #[cfg(has_vulkan)]
        SurfaceKind::Vulkan(_) => {
            Err(crate::rt_err!(InvalidArgument, "a surface that the host made needs the host's device"))
        }
        #[cfg(has_native_gl)]
        SurfaceKind::Gl(_) => {
            Err(crate::rt_err!(InvalidArgument, "a surface that the host made needs the host's device"))
        }
        #[cfg(has_d3d12)]
        SurfaceKind::D3d12Composition { .. } => {
            Device::with_backend(super::target::BackendType::D3D12, DeviceOptions::default())
        }
        // A WebGPU build asked the browser for a device before the build.
        #[cfg(has_webgl)]
        SurfaceKind::WebCanvas { .. } => Ok(Device::WebGl(None)),
        #[cfg(all(target_family = "wasm", not(feature = "gl")))]
        SurfaceKind::WebCanvas { .. } => {
            Err(crate::rt_err!(InvalidState, "the browser's WebGPU device isn't there yet"))
        }
    }
}
