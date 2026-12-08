//! Direct browser WebGL2 backend for `wasm32-unknown-unknown`.

pub mod canvas_target;
mod gpu;
mod js;
mod web_borrowed;

pub use self::canvas_target::{CanvasTarget, WebCanvas};
pub use self::gpu::{CustomLayerEncoder, CustomLayerPass, GlGpu, GlScope, RendererBackend};
pub use self::web_borrowed::{BorrowedTarget, BorrowedTextures, WebGlDevice, WebGlRing, WebTexture};
