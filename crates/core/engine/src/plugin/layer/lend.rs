//! Borrow a backend's native handles only for the duration of the plugin call.

use std::sync::Arc;

use mln_gfx::gpu::ClipDepthRange;
use mln_plugin::backend::{AfterGpuHandle, AfterGpuRefBackend};
use mln_plugin::{AfterGpuRef, LatLng, LendAt, LendFrame, LendParameters, LendStage};

use crate::draw::{AfterGpu, GpuEnd, Lent, SendAfterGpu};

impl Lent<'_> {
    /// The camera, projection, and attachment dimensions of the lent commands.
    #[must_use]
    pub fn plugin_frame(&self) -> LendFrame {
        let Self { frame, transform, .. } = self;
        let view = frame.view().map_view(f64::from(frame.pixel_ratio()));
        let projection_matrix = [
            transform.matrix.col(0).to_array(),
            transform.matrix.col(1).to_array(),
            transform.matrix.col(2).to_array(),
            transform.matrix.col(3).to_array(),
        ];
        LendFrame {
            center: LatLng::new(view.camera.center.latitude(), view.camera.center.longitude()),
            zoom: view.camera.zoom,
            bearing_deg: view.camera.bearing,
            pitch_deg: view.camera.pitch,
            projection_matrix,
            near_distance: transform.near_distance,
            far_distance: transform.far_distance,
            far_depth: transform.far_depth,
            width: frame.size().width,
            height: frame.size().height,
            clip_depth_zero_to_one: matches!(transform.clip_depth_range, ClipDepthRange::ZeroToOne),
            globe: transform.globe,
        }
    }

    /// Borrow the native encoder or pass and its cleanup queue.
    #[must_use]
    pub fn plugin_parameters(&self) -> Option<LendParameters<'_>> {
        let stage = self.raw.plugin_stage(self.layer_depth.unwrap_or_default())?;
        let at = match stage {
            LendStage::BeforePasses { .. } => LendAt::BeforePasses,
            LendStage::Pass { .. } => LendAt::Pass,
        };
        Some(LendParameters::new(at, self.plugin_frame(), stage, Some(AfterGpuRef::from_backend(self.after_gpu))))
    }
}

fn outcome(end: GpuEnd) -> mln_plugin::GpuEnd {
    match end {
        GpuEnd::Finished => mln_plugin::GpuEnd::Completed,
        GpuEnd::Lost => mln_plugin::GpuEnd::ContextLost,
    }
}

impl AfterGpuRefBackend for AfterGpu {
    fn clone_handle(&self) -> mln_plugin::Result<mln_plugin::AfterGpu> {
        Ok(mln_plugin::AfterGpu::from_handle(Arc::new(self.send_handle())))
    }
    fn push(&self, callback: Box<dyn FnOnce(mln_plugin::GpuEnd) + Send>) -> mln_plugin::Result<()> {
        self.push(move |end| callback(outcome(end)));
        Ok(())
    }
}

impl std::fmt::Debug for SendAfterGpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SendAfterGpu").finish_non_exhaustive()
    }
}

impl AfterGpuHandle for SendAfterGpu {
    fn push(&self, callback: Box<dyn FnOnce(mln_plugin::GpuEnd) + Send>) -> mln_plugin::Result<()> {
        self.push(move |end| callback(outcome(end)));
        Ok(())
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}
