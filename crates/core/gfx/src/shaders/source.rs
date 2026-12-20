//! A program's shader sources and compiled Vulkan modules. A build keeps
//! each language only with its feature. The offline compiler enables `glsl`
//! and the Vulkan renderer enables `spirv`.

use std::borrow::Cow;

use crate::shaders::block::{Block, BlockRef, Member};

/// Compile-time builder for [`Sources`] with static shader sources.
///
/// Built from [`Sources::builder()`] (or [`StaticSources::NONE`]) and
/// finalized with [`build`](StaticSources::build).
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct StaticSources {
    pub wgsl: Option<&'static WgslSource>,
    pub msl: Option<&'static MslSource>,
    pub hlsl: Option<&'static HlslSource>,
    /// A Vulkan shader pack produced by `mln_glsl`.
    pub spirv: Option<&'static [u8]>,
    pub glsl: Option<&'static GlslSource>,
    pub glsl_es: Option<&'static GlslEsSource>,
    /// The defines that the text tests and a draw adds to its key
    /// ([`ShaderKey::with_define`](crate::gpu::ShaderKey::with_define)),
    /// besides those of the program's items that only some variants read
    /// ([`Variants::Defined`](crate::shaders::program::Variants::Defined)).
    pub defines: &'static [&'static str],
}

impl StaticSources {
    /// No text in any language.
    pub const NONE: StaticSources =
        StaticSources { wgsl: None, msl: None, hlsl: None, spirv: None, glsl: None, glsl_es: None, defines: &[] };

    /// It, with `source` as its WGSL where the `wgsl` feature is on.
    #[must_use]
    pub const fn wgsl(self, source: &'static WgslSource) -> StaticSources {
        if cfg!(feature = "wgsl") { StaticSources { wgsl: Some(source), ..self } } else { self }
    }

    /// It, with `source` as its MSL where the `msl` feature is on.
    #[must_use]
    pub const fn msl(self, source: &'static MslSource) -> StaticSources {
        if cfg!(feature = "msl") { StaticSources { msl: Some(source), ..self } } else { self }
    }

    /// It, with `source` as its HLSL where the `hlsl` feature is on.
    #[must_use]
    pub const fn hlsl(self, source: &'static HlslSource) -> StaticSources {
        if cfg!(feature = "hlsl") { StaticSources { hlsl: Some(source), ..self } } else { self }
    }

    /// Attach the offline Vulkan modules on builds that use them.
    #[must_use]
    pub const fn spirv(self, bytes: &'static [u8]) -> StaticSources {
        if cfg!(feature = "spirv") { StaticSources { spirv: Some(bytes), ..self } } else { self }
    }

    /// It, with `source` as its GLSL where the `glsl` feature is on.
    #[must_use]
    pub const fn glsl(self, source: &'static GlslSource) -> StaticSources {
        if cfg!(feature = "glsl") { StaticSources { glsl: Some(source), ..self } } else { self }
    }

    /// It, with `source` as its GLSL ES where the `glsl-es` feature is on.
    #[must_use]
    pub const fn glsl_es(self, source: &'static GlslEsSource) -> StaticSources {
        if cfg!(feature = "glsl-es") { StaticSources { glsl_es: Some(source), ..self } } else { self }
    }

    /// It, with `defines` as the defines its text tests.
    #[must_use]
    pub const fn defines(self, defines: &'static [&'static str]) -> StaticSources {
        StaticSources { defines, ..self }
    }

    /// Finalizes into a [`Sources`] value.
    #[must_use]
    pub const fn build(self) -> Sources {
        Sources {
            wgsl: match self.wgsl {
                Some(v) => Some(Cow::Borrowed(v)),
                None => None,
            },
            msl: match self.msl {
                Some(v) => Some(Cow::Borrowed(v)),
                None => None,
            },
            hlsl: match self.hlsl {
                Some(v) => Some(Cow::Borrowed(v)),
                None => None,
            },
            spirv: match self.spirv {
                Some(v) => Some(Cow::Borrowed(v)),
                None => None,
            },
            glsl: match self.glsl {
                Some(v) => Some(Cow::Borrowed(v)),
                None => None,
            },
            glsl_es: match self.glsl_es {
                Some(v) => Some(Cow::Borrowed(v)),
                None => None,
            },
            defines: self.defines,
        }
    }
}

/// A program's shaders for each backend, and the defines of the
/// variants that the text alone tells apart.
///
/// Built-in `static` programs construct it from [`Sources::builder()`]
/// followed by `.build()`, which keeps each language's text only where its
/// feature is enabled. Runtime programs construct it from [`Sources::NONE`]
/// with the `with_*` setters. A backend requires the source or modules for
/// its own language.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct Sources {
    pub wgsl: Option<Cow<'static, WgslSource>>,
    pub msl: Option<Cow<'static, MslSource>>,
    pub hlsl: Option<Cow<'static, HlslSource>>,
    /// A Vulkan shader pack produced by `mln_glsl`.
    pub spirv: Option<Cow<'static, [u8]>>,
    pub glsl: Option<Cow<'static, GlslSource>>,
    pub glsl_es: Option<Cow<'static, GlslEsSource>>,
    /// The defines that the text tests and a draw adds to its key
    /// ([`ShaderKey::with_define`](crate::gpu::ShaderKey::with_define)),
    /// besides those of the program's items that only some variants read
    /// ([`Variants::Defined`](crate::shaders::program::Variants::Defined)).
    pub defines: &'static [&'static str],
}

impl Sources {
    /// Whether this build compiles WGSL sources (`wgsl` feature).
    pub const WGSL_ENABLED: bool = cfg!(feature = "wgsl");
    /// Whether this build compiles MSL sources (`msl` feature).
    pub const MSL_ENABLED: bool = cfg!(feature = "msl");
    /// Whether this build compiles HLSL sources (`hlsl` feature).
    pub const HLSL_ENABLED: bool = cfg!(feature = "hlsl");
    pub const SPIRV_ENABLED: bool = cfg!(feature = "spirv");
    /// Whether this build compiles GLSL sources (`glsl` feature).
    pub const GLSL_ENABLED: bool = cfg!(feature = "glsl");
    /// Whether this build compiles GLSL ES sources (`glsl-es` feature).
    pub const GLSL_ES_ENABLED: bool = cfg!(feature = "glsl-es");

    /// No text in any language.
    pub const NONE: Sources =
        Sources { wgsl: None, msl: None, hlsl: None, spirv: None, glsl: None, glsl_es: None, defines: &[] };

    /// Starts a compile-time builder for static shader sources.
    #[must_use]
    pub const fn builder() -> StaticSources {
        StaticSources::NONE
    }

    /// It, with owned `source` as its WGSL where the `wgsl` feature is on.
    #[must_use]
    pub fn with_wgsl(mut self, source: WgslSource) -> Sources {
        if cfg!(feature = "wgsl") {
            self.wgsl = Some(Cow::Owned(source));
        }
        self
    }

    /// It, with owned `source` as its MSL where the `msl` feature is on.
    #[must_use]
    pub fn with_msl(mut self, source: MslSource) -> Sources {
        if cfg!(feature = "msl") {
            self.msl = Some(Cow::Owned(source));
        }
        self
    }

    /// It, with owned `source` as its HLSL where the `hlsl` feature is on.
    #[must_use]
    pub fn with_hlsl(mut self, source: HlslSource) -> Sources {
        if cfg!(feature = "hlsl") {
            self.hlsl = Some(Cow::Owned(source));
        }
        self
    }

    /// Attach owned offline Vulkan modules on builds that use them.
    #[must_use]
    pub fn with_spirv(mut self, bytes: Vec<u8>) -> Sources {
        if cfg!(feature = "spirv") {
            self.spirv = Some(Cow::Owned(bytes));
        }
        self
    }

    /// Returns a copy without any offline Vulkan modules.
    #[must_use]
    pub fn without_spirv(mut self) -> Sources {
        self.spirv = None;
        self
    }

    /// It, with owned `source` as its GLSL where the `glsl` feature is on.
    #[must_use]
    pub fn with_glsl(mut self, source: GlslSource) -> Sources {
        if cfg!(feature = "glsl") {
            self.glsl = Some(Cow::Owned(source));
        }
        self
    }

    /// It, with owned `source` as its GLSL ES where the `glsl-es` feature is on.
    #[must_use]
    pub fn with_glsl_es(mut self, source: GlslEsSource) -> Sources {
        if cfg!(feature = "glsl-es") {
            self.glsl_es = Some(Cow::Owned(source));
        }
        self
    }
}

/// A program's WGSL, which `mln_webgpu` and `mln_wgpu` compile.
///
/// Each stage follows the engine's prelude, the declarations of what the
/// program reads, which the backend writes from the program, with the
/// vertex stage's input in the vertex stage, and the program's own
/// prelude, and is preprocessed with the variant's defines (`#ifdef`,
/// `#ifndef`, `#else` and `#endif`).
#[derive(Clone, Debug)]
pub struct WgslSource {
    pub vertex: Option<Cow<'static, str>>,
    pub fragment: Option<Cow<'static, str>>,
    /// What both stages read after the declarations.
    pub prelude: Option<Cow<'static, str>>,
}

/// A program's MSL, which `mln_mtl` compiles: its main functions and what
/// they call.
///
/// Each main function's parameters end with a placeholder,
/// `MLN_VERTEX_BINDINGS` or `MLN_FRAGMENT_BINDINGS`, where the backend puts
/// the parameters of what its stage reads. The variant's defines are the
/// library's preprocessor macros.
#[derive(Clone, Debug)]
pub struct MslSource {
    pub vertex_main_function: Cow<'static, str>,
    pub fragment_main_function: Cow<'static, str>,
    pub source: Cow<'static, str>,
    /// Whether its library compiles with fast math, Metal's default, which
    /// lets the compiler fuse and reorder floating-point operations.
    pub fast_math: bool,
}

/// A program's HLSL for D3D12. Each stage has a `main` entry point after
/// the variant's declarations, the engine's helpers and `shared`.
#[derive(Clone, Debug)]
pub struct HlslSource {
    /// The interface between the vertex and pixel stages.
    pub shared: Cow<'static, str>,
    /// Ordered sections following the shared interface in each stage.
    pub vertex: Cow<'static, [Cow<'static, str>]>,
    pub fragment: Cow<'static, [Cow<'static, str>]>,
}

/// A program's GLSL, which `mln_glsl` composes
/// for Vulkan. Its stages read the program's buffers,
/// textures and attributes by the names of the declarations that the
/// backend writes from the program.
#[derive(Clone, Debug)]
pub struct GlslSource {
    pub vertex: Cow<'static, str>,
    pub fragment: Cow<'static, str>,
}

impl GlslSource {
    /// This static GLSL as a [`GlslEsSource`] with `declarations`.
    #[must_use]
    pub const fn es(&self, declarations: &'static GlslEsDeclarations) -> GlslEsSource {
        let is_borrowed = matches!((&self.vertex, &self.fragment), (Cow::Borrowed(_), Cow::Borrowed(_)));
        assert!(is_borrowed, "GlslSource::es requires static borrowed sources");
        let (vertex, fragment) = match (&self.vertex, &self.fragment) {
            (Cow::Borrowed(vertex), Cow::Borrowed(fragment)) => (*vertex, *fragment),
            _ => ("", ""),
        };
        GlslEsSource {
            vertex: Cow::Borrowed(vertex),
            fragment: Cow::Borrowed(fragment),
            declarations: Cow::Borrowed(declarations),
        }
    }
}

/// A program's GLSL ES 3.00, which `mln_gl` composes for OpenGL ES, and as
/// GLSL 3.30 for desktop OpenGL: its stages, which read what the program's
/// GL ES declarations name, and how those declarations qualify what it reads.
#[derive(Clone, Debug)]
pub struct GlslEsSource {
    pub vertex: Cow<'static, str>,
    pub fragment: Cow<'static, str>,
    pub declarations: Cow<'static, GlslEsDeclarations>,
}

/// Block-member precision override entry in [`GlslEsDeclarations`].
pub type GlslEsMemberPrecision = (BlockRef, Precision, Cow<'static, [Cow<'static, str>]>);

/// Attribute precision override entry in [`GlslEsDeclarations`].
pub type GlslEsAttributePrecision = (Precision, Cow<'static, [Cow<'static, str>]>);

/// The precisions that GL ES reads a program's values at. They are
/// MapLibre's, which keep paint values that don't need more in `lowp` or
/// `mediump` registers on phones' GPUs. Only GL ES has precision
/// qualifiers. What they don't name is `highp`, but a pad, which no shader
/// reads, is `lowp`, and a sampler has GL ES's default, `lowp`.
#[derive(Clone, Debug)]
pub struct GlslEsDeclarations {
    /// The members of the program's blocks that GL ES reads at less than
    /// `highp`, but pads, by block.
    pub members: Cow<'static, [GlslEsMemberPrecision]>,
    /// The attributes that GL ES reads at less than `highp`.
    pub attributes: Cow<'static, [GlslEsAttributePrecision]>,
    /// The textures that GL ES samples at `highp`, such as DEMs, whose
    /// texels encode heights in their bytes.
    pub highp_samplers: Cow<'static, [Cow<'static, str>]>,
}

impl GlslEsDeclarations {
    /// Every value at `highp` and every sampler at GL ES's default.
    pub const DEFAULT: GlslEsDeclarations = GlslEsDeclarations {
        members: Cow::Borrowed(&[]),
        attributes: Cow::Borrowed(&[]),
        highp_samplers: Cow::Borrowed(&[]),
    };

    /// Declarations that qualify only `highp_samplers` at `highp`.
    #[must_use]
    pub const fn highp_samplers(highp_samplers: &'static [Cow<'static, str>]) -> GlslEsDeclarations {
        GlslEsDeclarations {
            members: Cow::Borrowed(&[]),
            attributes: Cow::Borrowed(&[]),
            highp_samplers: Cow::Borrowed(highp_samplers),
        }
    }

    /// Declared precision override for `member` of `block`, if any.
    #[must_use]
    pub fn member_precision(&self, block: &Block, member: &Member) -> Option<Precision> {
        self.members
            .iter()
            .find(|(of, _, names)| of.name == block.name && names.iter().any(|name| name == &member.name))
            .map(|(_, precision, _)| *precision)
    }

    /// Declared precision override for the attribute `name`, if any.
    #[must_use]
    pub fn attribute_precision(&self, name: &str) -> Option<Precision> {
        self.attributes
            .iter()
            .find(|(_, names)| names.iter().any(|n| n.as_ref() == name))
            .map(|(precision, _)| *precision)
    }

    /// Whether the sampler for texture `name` is declared `highp`.
    #[must_use]
    pub fn is_highp_sampler(&self, name: &str) -> bool {
        self.highp_samplers.iter().any(|n| n.as_ref() == name)
    }
}

/// A GL ES precision qualifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Precision {
    Low,
    Medium,
    High,
}

impl Precision {
    /// Its qualifier.
    #[must_use]
    pub const fn qualifier(self) -> &'static str {
        match self {
            Precision::Low => "lowp",
            Precision::Medium => "mediump",
            Precision::High => "highp",
        }
    }
}
