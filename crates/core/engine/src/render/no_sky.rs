// Sky and atmosphere in a build without the `sky` feature.

use std::sync::Arc;

use mln_gfx::gpu::Gpu;
use mln_style::expression::Dependency;
use mln_style::sky::Sky;
use mln_style::{PropertyEvaluationParameters, TransitionParameters};

use crate::draw::draws::SingleDraw;
use crate::render::paint_parameters::PaintParameters;

#[derive(Clone, Default)]
pub(crate) struct EvaluatedSky;

pub(crate) struct RenderSky {
    #[expect(dead_code, reason = "same field as with the sky feature")]
    pub(crate) sky: Arc<Sky>,
    evaluated: EvaluatedSky,
}

#[expect(dead_code, reason = "same methods as with the sky feature")]
impl RenderSky {
    #[must_use]
    pub(crate) fn new(sky: Arc<Sky>) -> Self {
        RenderSky { sky, evaluated: EvaluatedSky }
    }

    pub(crate) fn transition(&mut self, _parameters: &TransitionParameters) {}

    pub(crate) fn evaluate(&mut self, _parameters: &PropertyEvaluationParameters) {}

    pub(crate) fn dependencies(&self) -> Dependency {
        Dependency::default()
    }

    pub(crate) fn has_transition(&self) -> bool {
        false
    }

    pub(crate) fn evaluated(&self) -> &EvaluatedSky {
        &self.evaluated
    }
}

#[derive(Default)]
pub(crate) struct SkyPass;

impl SkyPass {
    #[inline]
    pub(crate) fn update(
        &mut self,
        _gpu: &mut dyn Gpu,
        _parameters: &mut PaintParameters<'_>,
        _evaluated: Option<&EvaluatedSky>,
    ) {
    }

    #[inline]
    #[must_use]
    pub(crate) fn sky(&mut self) -> Option<&mut SingleDraw> {
        None
    }

    #[inline]
    #[must_use]
    pub(crate) fn atmosphere(&mut self) -> Option<&mut SingleDraw> {
        None
    }

    #[inline]
    #[expect(dead_code, reason = "same method as with the sky feature")]
    pub(crate) fn render_sky(&mut self, _gpu: &mut dyn Gpu, _parameters: &mut PaintParameters<'_>, _layer: u32) {}

    #[inline]
    #[expect(dead_code, reason = "same method as with the sky feature")]
    pub(crate) fn render_atmosphere(
        &mut self,
        _gpu: &mut dyn Gpu,
        _parameters: &mut PaintParameters<'_>,
        _layer: u32,
    ) {
    }

    #[inline]
    #[must_use]
    pub(crate) fn has_atmosphere(&self) -> bool {
        false
    }
}
