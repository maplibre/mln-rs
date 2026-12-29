//! Static descriptions for binding generation. Type references follow the
//! same Rust resolution, aliases and feature selection as the codec.
use mln_wire::Wire;

pub type Member<T> = (&'static str, T, &'static str, Option<Platform>);

/// Which hosts can supply a value. All builds use the same wire tags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "bindings", derive(serde::Serialize), serde(rename_all = "camelCase"))]
pub enum Platform {
    All,
    Native,
    Browser,
    Apple,
}

pub type Variant = Member<Option<Type>>;

pub trait Message: Wire {
    const TYPE: Type;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Unit,
    Bool,
    U8,
    I16,
    I32,
    I64,
    U32,
    U64,
    F32,
    F64,
    String,
    Json,
    JsonInput,
    DefaultEmpty(&'static Type),
    DefaultText,
    Flags(&'static str),
    Platform(&'static str),
    Request(&'static str),
    Handle(&'static str),
    Transfer(&'static str),
    Owned(&'static str),
    Optional(&'static Type),
    Sequence(&'static Type),
    Record(&'static str, &'static str, &'static [Member<Type>]),
    Variants(&'static str, &'static str, &'static [Variant]),
}

macro_rules! scalars {
    ($($ty:ty => $name:ident),*) => {$(
        impl Message for $ty {
            const TYPE: Type = Type::$name;
        }
    )*};
}

scalars!( () => Unit, bool => Bool, u8 => U8, i16 => I16, i32 => I32, i64 => I64,
    u32 => U32, u64 => U64, f32 => F32, f64 => F64, String => String);

impl<T: Message> Message for Option<T> {
    const TYPE: Type = Type::Optional(&T::TYPE);
}

impl<T: Message> Message for Vec<T> {
    const TYPE: Type = Type::Sequence(&T::TYPE);
}

#[cfg(feature = "application")]
pub(crate) use descriptions::*;

#[cfg(feature = "application")]
mod descriptions {
    use super::{Message, Type};
    /// A refinement is available only on the specified wire representation.
    pub(crate) trait Describe<T: Message> {
        const TYPE: Type;
    }

    pub(crate) struct Json;

    impl Describe<String> for Json {
        const TYPE: Type = Type::Json;
    }

    impl Describe<Option<String>> for Json {
        const TYPE: Type = Type::Optional(&Type::Json);
    }

    pub(crate) struct DefaultEmpty;

    impl<T: Message> Describe<Vec<T>> for DefaultEmpty {
        const TYPE: Type = Type::DefaultEmpty(&T::TYPE);
    }

    impl Describe<String> for DefaultEmpty {
        const TYPE: Type = Type::DefaultText;
    }

    macro_rules! platform {
        ($kind:ident: $($name:ident),*) => {$(
            pub(crate) struct $name;
            impl Describe<u32> for $name {
                const TYPE: Type = Type::$kind(stringify!($name));
            }
        )*};
    }

    platform!(Platform: GpuSyncKind, GpuExportKind, RenderBackend);
    platform!(Flags: RenderBackendFlag, OpenGlContextProviderFlag, GpuSyncKindFlag,
        GpuExportKindFlag, RenderTargetKindFlag, DepthStencilFormatFlag);
}
