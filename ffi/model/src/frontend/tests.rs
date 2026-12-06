use quote::quote;
use syn::parse_quote;

use super::*;
use crate::schema::{
    Bit, EnumValue, Execution, Field, FlagBit, FlagConstant, IdWidth, Overflow, Param, Pass, Phases, Platform, Prim,
    Repr, Role, Stream, TypeRef, Variant,
};

fn lowered(kind: ItemKind, args: TokenStream, item: &Item) -> Lowered {
    match lower(kind, args, item, "m") {
        Ok(lowered) => lowered,
        Err(error) => panic!("{}: {error}", quote!(#item)),
    }
}

fn kind_of(kind: ItemKind, args: TokenStream, item: &Item) -> TypeKind {
    let lowered = lowered(kind, args, item);
    assert_eq!(lowered.types.len(), 1);
    lowered.types[0].kind.clone()
}

fn field(name: &str, ty: TypeRef, bit: Bit) -> Field {
    Field { name: name.to_owned(), ty, bit, capacity: None, c: None, doc: Doc::default() }
}

fn r(id: &str) -> TypeRef {
    TypeRef::Ref(id.to_owned())
}

#[test]
fn data_items_lower_to_their_kinds() {
    let cases: Vec<(ItemKind, TokenStream, Item, TypeKind)> = vec![
        (
            ItemKind::Enumeration,
            quote!(),
            parse_quote! {
                /// A severity.
                #[repr(u32)]
                pub enum LogSeverity {
                    /// For information.
                    Info = 1,
                    Warning = 2,
                }
            },
            TypeKind::Enum {
                repr: Repr::U32,
                values: vec![
                    EnumValue {
                        name: "info".to_owned(),
                        value: 1,
                        c: String::new(),
                        doc: Doc { summary: "For information.".to_owned(), ..Doc::default() },
                    },
                    EnumValue { name: "warning".to_owned(), value: 2, c: String::new(), doc: Doc::default() },
                ],
            },
        ),
        (
            ItemKind::Flags,
            quote!(
                of = LogSeverity,
                offset = 0,
                constants(
                    /// The defaults.
                    DEFAULT = [Info, Warning],
                    ALL = [Info, Warning, Error]
                )
            ),
            parse_quote! {
                /// A set of severities.
                pub struct LogSeverities(u32);
            },
            TypeKind::Flags {
                of: Some("log_severity".to_owned()),
                offset: 0,
                repr: Repr::U32,
                bits: Vec::new(),
                constants: vec![
                    FlagConstant {
                        name: "default".to_owned(),
                        values: vec!["info".to_owned(), "warning".to_owned()],
                        c: String::new(),
                        doc: Doc { summary: "The defaults.".to_owned(), ..Doc::default() },
                    },
                    FlagConstant {
                        name: "all".to_owned(),
                        values: vec!["info".to_owned(), "warning".to_owned(), "error".to_owned()],
                        c: String::new(),
                        doc: Doc::default(),
                    },
                ],
            },
        ),
        (
            ItemKind::Record,
            quote!(sized),
            parse_quote! {
                /// What a result depends on.
                pub struct StyleExpressionInfo {
                    pub is_feature_constant: bool,
                    pub center: LatLng,
                }
            },
            TypeKind::Record {
                sized: true,
                fields: vec![
                    field("is_feature_constant", TypeRef::Prim(Prim::Bool), Bit::Absent),
                    field("center", r("lat_lng"), Bit::Absent),
                ],
            },
        ),
        (
            ItemKind::Options,
            quote!(),
            parse_quote! {
                /// The inputs.
                pub struct StyleExpressionInputs {
                    #[ffi(bit = 0)]
                    pub zoom: Option<f64>,
                    pub feature: Option<Json>,
                    #[ffi(bit = 3)]
                    pub canonical_tile_id: Option<CanonicalTileId>,
                    pub available_images: Vec<String>,
                    pub width: u32,
                    pub registry: Option<Registry>,
                }
            },
            TypeKind::Options {
                sized: true,
                fields: vec![
                    field("zoom", TypeRef::Optional(Box::new(TypeRef::Prim(Prim::F64))), Bit::Set(0)),
                    field("feature", TypeRef::Optional(Box::new(TypeRef::Json)), Bit::None(())),
                    field("canonical_tile_id", TypeRef::Optional(Box::new(r("canonical_tile_id"))), Bit::Set(3)),
                    field("available_images", TypeRef::List(Box::new(TypeRef::String)), Bit::None(())),
                    field("width", TypeRef::Prim(Prim::U32), Bit::None(())),
                    field("registry", TypeRef::Optional(Box::new(r("registry"))), Bit::None(())),
                ],
            },
        ),
        (
            ItemKind::Union,
            quote!(),
            parse_quote! {
                /// A render target.
                #[repr(u32)]
                pub enum RenderTarget {
                    #[ffi(platforms(macos, ios))]
                    MetalLayer(MetalLayerTarget) = 1,
                    Headless(HeadlessTarget) = 10,
                }
            },
            TypeKind::Union {
                repr: Repr::U32,
                sized: false,
                variants: vec![
                    Variant {
                        name: "metal_layer".to_owned(),
                        value: 1,
                        c: String::new(),
                        payload: Some(r("metal_layer_target")),
                        platforms: Some(vec![Platform::Ios, Platform::Macos]),
                        doc: Doc::default(),
                    },
                    Variant {
                        name: "headless".to_owned(),
                        value: 10,
                        c: String::new(),
                        payload: Some(r("headless_target")),
                        platforms: None,
                        doc: Doc::default(),
                    },
                ],
            },
        ),
        (
            ItemKind::Record,
            quote!(c_mask = "source_info"),
            parse_quote! {
                /// A source's state.
                pub struct SourceInfo {
                    #[ffi(bit = 0)]
                    pub zoom: Option<f64>,
                    pub attribution: Option<String>,
                    #[ffi(bit = 1)]
                    pub error: Option<ErrorKind>,
                }
            },
            TypeKind::Record {
                sized: false,
                fields: vec![
                    field("zoom", TypeRef::Optional(Box::new(TypeRef::Prim(Prim::F64))), Bit::Set(0)),
                    field("attribution", TypeRef::Optional(Box::new(TypeRef::String)), Bit::Absent),
                    field("error", TypeRef::Optional(Box::new(TypeRef::ErrorKind)), Bit::Set(1)),
                ],
            },
        ),
        (
            ItemKind::Options,
            quote!(unsized),
            parse_quote! {
                /// Padding.
                pub struct Padding {
                    #[ffi(bit = 0)]
                    pub top: Option<f64>,
                }
            },
            TypeKind::Options {
                sized: false,
                fields: vec![field("top", TypeRef::Optional(Box::new(TypeRef::Prim(Prim::F64))), Bit::Set(0))],
            },
        ),
        (
            ItemKind::Flags,
            quote!(
                bits(
                    /// Draws tile borders.
                    TILE_BORDERS = 0,
                    COLLISION = 33
                ),
                constants(ALL = [TILE_BORDERS, COLLISION])
            ),
            parse_quote! {
                /// Debug overlays.
                pub struct DebugOptions(u64);
            },
            TypeKind::Flags {
                of: None,
                offset: 0,
                repr: Repr::U64,
                bits: vec![
                    FlagBit {
                        name: "tile_borders".to_owned(),
                        bit: 0,
                        doc: Doc { summary: "Draws tile borders.".to_owned(), ..Doc::default() },
                    },
                    FlagBit { name: "collision".to_owned(), bit: 33, doc: Doc::default() },
                ],
                constants: vec![FlagConstant {
                    name: "all".to_owned(),
                    values: vec!["tile_borders".to_owned(), "collision".to_owned()],
                    c: String::new(),
                    doc: Doc::default(),
                }],
            },
        ),
        (
            ItemKind::Union,
            quote!(sized),
            parse_quote! {
                /// A platform.
                #[repr(u32)]
                pub enum Platform {
                    Default = 0,
                    Custom(CustomPlatform) = 1,
                }
            },
            TypeKind::Union {
                repr: Repr::U32,
                sized: true,
                variants: vec![
                    Variant {
                        name: "default".to_owned(),
                        value: 0,
                        c: String::new(),
                        payload: None,
                        platforms: None,
                        doc: Doc::default(),
                    },
                    Variant {
                        name: "custom".to_owned(),
                        value: 1,
                        c: String::new(),
                        payload: Some(r("custom_platform")),
                        platforms: None,
                        doc: Doc::default(),
                    },
                ],
            },
        ),
        (
            ItemKind::Newtype,
            quote!(),
            parse_quote! {
                /// A Vulkan handle.
                pub struct VulkanNonDispatchableHandle(pub u64);
            },
            TypeKind::Newtype { inner: TypeRef::Prim(Prim::U64) },
        ),
        (
            ItemKind::Newtype,
            quote!(),
            parse_quote! {
                /// A Vulkan handle, never 0.
                pub struct VulkanNonDispatchableHandle(pub NativeId<u64>);
            },
            TypeKind::Newtype { inner: TypeRef::NativeId(IdWidth::U64) },
        ),
        (
            ItemKind::Object,
            quote!(),
            parse_quote! {
                /// A parsed expression.
                #[derive(Clone)]
                pub struct StyleExpression(Arc<Parsed>);
            },
            TypeKind::Object { phases: Phases::One },
        ),
        (
            ItemKind::Callback,
            quote!(reentrant = false, stream(capacity = 1024, overflow = drop_oldest, item = LogMessage)),
            parse_quote! {
                /// Receives a log message.
                pub trait LogCallback: Send + Sync {
                    /// A message: its severity, code (`-1` for none) and text.
                    fn log(&self, severity: LogSeverity, code: i64, message: &str);
                }
            },
            TypeKind::Callback {
                method: "log".to_owned(),
                method_doc: Doc {
                    summary: "A message: its severity, code (`-1` for none) and text.".to_owned(),
                    ..Doc::default()
                },
                params: vec![
                    Param { name: "severity".to_owned(), ty: r("log_severity"), pass: Pass::Owned, c_count: None },
                    Param { name: "code".to_owned(), ty: TypeRef::Prim(Prim::I64), pass: Pass::Owned, c_count: None },
                    Param { name: "message".to_owned(), ty: TypeRef::String, pass: Pass::Lent, c_count: None },
                ],
                returns: None,
                reentrant: false,
                synchronous: false,
                stream: Some(Stream {
                    capacity: 1024,
                    overflow: Overflow::DropOldest,
                    item: "log_message".to_owned(),
                    batch: false,
                }),
                rules: None,
            },
        ),
        (
            ItemKind::Registration,
            quote!(),
            parse_quote! {
                /// A log callback.
                pub struct LogHandler {
                    pub callback: Box<dyn LogCallback>,
                    pub platform_severities: LogSeverities,
                }
            },
            TypeKind::Registration {
                callback: "log_callback".to_owned(),
                optional_callback: false,
                fields: vec![field("platform_severities", r("log_severities"), Bit::Absent)],
                revoke: None,
            },
        ),
        (
            ItemKind::Registration,
            quote!(),
            parse_quote! {
                /// A log callback, or none.
                pub struct LogHandler {
                    pub callback: Option<Box<dyn LogCallback>>,
                }
            },
            TypeKind::Registration {
                callback: "log_callback".to_owned(),
                optional_callback: true,
                fields: Vec::new(),
                revoke: None,
            },
        ),
        (
            ItemKind::Callback,
            quote!(synchronous, rules = RequestRules),
            parse_quote! {
                /// Decides whether a request may go to the network.
                pub trait RequestFilter: Send + Sync {
                    fn allows(&self, url: &str) -> bool;
                }
            },
            TypeKind::Callback {
                method: "allows".to_owned(),
                method_doc: Doc::default(),
                params: vec![Param { name: "url".to_owned(), ty: TypeRef::String, pass: Pass::Lent, c_count: None }],
                returns: Some(TypeRef::Prim(Prim::Bool)),
                reentrant: true,
                synchronous: true,
                stream: None,
                rules: Some("request_rules".to_owned()),
            },
        ),
    ];
    for (kind, args, item, expected) in cases {
        assert_eq!(kind_of(kind, args, &item), expected, "{}", quote!(#item));
    }
}

#[test]
fn a_remote_mirror_names_its_type() {
    let item: Item = parse_quote! {
        /// A maintenance action.
        #[repr(u32)]
        pub enum CacheDatabaseOperation {
            Clear = 1,
            Reset = 4,
        }
    };
    let lowered = lowered(ItemKind::Remote, quote!(mln_runtime::CacheDatabaseOperation), &item);
    let def = &lowered.types[0];
    assert_eq!(def.id, "cache_database_operation");
    assert_eq!(def.rust, "m::CacheDatabaseOperation");
    assert_eq!(def.remote.as_deref(), Some("mln_runtime::CacheDatabaseOperation"));
    assert!(matches!(&def.kind, TypeKind::Enum { values, .. } if values.len() == 2));

    let item: Item = parse_quote! {
        /// A size.
        pub struct LogicalSize {
            width: u32,
            height: u32,
        }
    };
    let def = &lowered_remote(&item);
    assert_eq!(
        def.kind,
        TypeKind::Record {
            sized: false,
            fields: vec![
                field("width", TypeRef::Prim(Prim::U32), Bit::Absent),
                field("height", TypeRef::Prim(Prim::U32), Bit::Absent),
            ],
        }
    );
}

fn lowered_remote(item: &Item) -> TypeDef {
    lowered(ItemKind::Remote, quote!(mln_style::size::Size), item).types.remove(0)
}

#[test]
fn exported_functions_take_their_roles_from_their_shapes() {
    let item: Item = parse_quote! {
        impl Runtime {
            /// Creates a runtime.
            pub fn new(options: RuntimeOptions) -> Result<Self, Error> {}
            /// Releases the runtime.
            pub fn release(&self) -> Result<Completion<()>, Error> {}
            /// Disposes of the runtime.
            pub fn dispose(&self) -> Result<(), Error> {}
            /// Runs a maintenance action.
            ///
            /// # Completion errors
            ///
            /// - [`ErrorKind::Unsupported`] when the runtime has no database.
            #[ffi(execution = operation)]
            pub fn run_cache_database_operation(&self, operation: CacheDatabaseOperation) -> Result<Completion<()>, Error> {}
            /// Reads the runtime's info.
            pub fn get_info(&self) -> RuntimeInfo {}
        }
    };
    let functions = lowered(ItemKind::Export, quote!(), &item).functions;
    let shapes: Vec<_> = functions
        .iter()
        .map(|function| (function.id.as_str(), function.role, function.execution, function.fallible))
        .collect();
    assert_eq!(
        shapes,
        [
            ("runtime.new", Role::Constructor, Execution::Immediate, true),
            ("runtime.release", Role::Release, Execution::Lifecycle, true),
            ("runtime.dispose", Role::Dispose, Execution::Immediate, true),
            ("runtime.run_cache_database_operation", Role::Method, Execution::Operation, true),
            ("runtime.get_info", Role::Method, Execution::Immediate, false),
        ]
    );
    assert_eq!(functions[0].result, Some(r("runtime")));
    assert_eq!(
        functions[3].params,
        [Param { name: "operation".to_owned(), ty: r("cache_database_operation"), pass: Pass::Owned, c_count: None }]
    );
    assert_eq!(functions[3].completion_errors.len(), 1);
    assert_eq!(functions[3].rust, "m::Runtime::run_cache_database_operation");
    assert!(functions.iter().all(|function| !function.consumes));

    let item: Item = parse_quote! {
        impl Session {
            /// Ends the session and merges it into `other`.
            pub fn merge_into(self, other: &Session, label: &str) -> Result<(), Error> {}
        }
    };
    let function = lowered(ItemKind::Export, quote!(), &item).functions.remove(0);
    assert_eq!((function.role, function.consumes), (Role::Method, true));

    let passes: Vec<_> = function.params.iter().map(|param| (param.ty.clone(), param.pass)).collect();
    assert_eq!(passes, [(r("session"), Pass::Lent), (TypeRef::String, Pass::Lent)]);

    let item: Item = parse_quote! {
        impl Frame {
            /// Ends the frame once the host is done with it.
            #[ffi(retires)]
            pub fn release(&self, sync: u64) -> Result<(), Error> {}
        }
    };
    let function = lowered(ItemKind::Export, quote!(), &item).functions.remove(0);
    assert_eq!((function.role, function.consumes, function.retires), (Role::Method, false, true));

    let item: Item = parse_quote! {
        /// Sends log messages to a handler.
        #[ffi(c_name = "log_set_callback")]
        pub fn set_callback(handler: LogHandler, #[ffi(c_count = "level_count")] r#levels: &[u32]) -> Result<(), Error> {}
    };
    let mut free = lowered(ItemKind::Export, quote!(), &item);
    let function = free.functions.remove(0);
    assert_eq!(
        (function.id.as_str(), function.name.as_str(), function.rust.as_str(), function.role),
        ("m::set_callback", "set_callback", "m::set_callback", Role::Free)
    );
    assert_eq!((function.params[1].name.as_str(), function.params[1].pass), ("levels", Pass::Lent));
    assert_eq!(function.params[0].pass, Pass::Owned);
    assert_eq!(free.overrides.symbols.get("m::set_callback").map(String::as_str), Some("log_set_callback"));
    let count = ("m::set_callback".to_owned(), "levels".to_owned());
    assert_eq!(free.overrides.counts.get(&count).map(String::as_str), Some("level_count"));
}

#[test]
fn items_give_their_c_overrides() {
    let object: Item = parse_quote! {
        /// A session.
        #[derive(Clone)]
        pub struct RenderSession(Arc<Inner>);
    };
    let object = lowered(ItemKind::Object, quote!(c_receiver = "handle"), &object);
    assert_eq!(object.overrides.receivers.get("render_session").map(String::as_str), Some("handle"));

    let options: Item = parse_quote! {
        /// Settings.
        pub struct CameraConfig {
            #[ffi(bit = 0)]
            pub zoom: Option<f64>,
            #[ffi(c_count = "stretch_x_count")]
            pub stretch_x: Vec<f32>,
        }
    };
    let function: Item = parse_quote! {
        impl Map {
            /// Reads the zoom.
            #[ffi(c_result = "zoom")]
            pub fn get_zoom(&self) -> f64 {}
        }
    };
    let function = lowered(ItemKind::Export, quote!(), &function);
    assert_eq!(function.overrides.results.get("map.get_zoom").map(String::as_str), Some("zoom"));
    let union: Item = parse_quote! {
        /// A platform.
        #[repr(u32)]
        pub enum Platform { Default = 0 }
    };
    let union = lowered(ItemKind::Union, quote!(c_kind = "open_gl_platform"), &union);
    assert_eq!(union.overrides.kinds.get("platform").map(String::as_str), Some("open_gl_platform"));
    let record: Item = parse_quote! {
        /// A coordinate.
        pub struct LatLng { pub latitude: f64 }
    };
    let record = lowered(ItemKind::Record, quote!(c_receiver = "coordinate"), &record);
    assert_eq!(record.overrides.receivers.get("lat_lng").map(String::as_str), Some("coordinate"));
    let flags: Item = parse_quote! {
        /// Overlays.
        pub struct DebugOptions(u32);
    };
    let flags = lowered(ItemKind::Flags, quote!(bits(A = 0), c_bit_prefix = "debug"), &flags);
    assert_eq!(flags.overrides.flag_prefixes.get("debug_options").map(String::as_str), Some("debug"));

    let options = lowered(ItemKind::Options, quote!(c_mask = "camera_config"), &options);
    assert_eq!(options.overrides.masks.get("camera_config").map(String::as_str), Some("camera_config"));
    let count = ("camera_config".to_owned(), "stretch_x".to_owned());
    assert_eq!(options.overrides.counts.get(&count).map(String::as_str), Some("stretch_x_count"));
}

#[test]
fn integer_constants_lower_with_their_values() {
    let cases: [(Item, Prim, i128); 3] = [
        (
            parse_quote! {
                /// The most textures in a ring.
                pub const TEXTURE_RING_MAX_DEPTH: u32 = 8;
            },
            Prim::U32,
            8,
        ),
        (
            parse_quote! {
                /// None.
                pub const NO_CODE: i64 = -1;
            },
            Prim::I64,
            -1,
        ),
        (
            parse_quote! {
                /// The most.
                pub const LARGEST: u64 = 18_446_744_073_709_551_615;
            },
            Prim::U64,
            u64::MAX.into(),
        ),
    ];
    for (item, ty, value) in cases {
        let constant = lowered(ItemKind::Constant, quote!(), &item).constants.remove(0);
        assert_eq!((constant.ty, constant.value), (ty, value), "{}", quote!(#item));
    }
    let item: Item = parse_quote! {
        /// The most textures in a ring.
        pub const TEXTURE_RING_MAX_DEPTH: u32 = 8;
    };
    let constant = lowered(ItemKind::Constant, quote!(), &item).constants.remove(0);
    assert_eq!(
        (constant.id.as_str(), constant.module.as_str(), constant.rust.as_str()),
        ("texture_ring_max_depth", "m", "m::TEXTURE_RING_MAX_DEPTH")
    );
}

#[test]
fn items_that_break_a_rule_are_errors() {
    let cases: Vec<(ItemKind, TokenStream, Item, &str)> = vec![
        (
            ItemKind::Enumeration,
            quote!(),
            parse_quote! { /// E.
            pub enum E { A = 1 } },
            "is `#[repr(u32)]`",
        ),
        (
            ItemKind::Enumeration,
            quote!(),
            parse_quote! { /// E.
            #[repr(u32)] pub enum E { A } },
            "explicit discriminant",
        ),
        (
            ItemKind::Enumeration,
            quote!(),
            parse_quote! { /// E.
            #[repr(u32)] pub enum E { A = 1, B = 1 } },
            "A has this value already",
        ),
        (
            ItemKind::Enumeration,
            quote!(),
            parse_quote! { /// E.
            #[repr(u32)] pub enum E { #[cfg(unix)] A = 1 } },
            "exists on every target",
        ),
        (ItemKind::Enumeration, quote!(), parse_quote! { #[repr(u32)] pub enum E { A = 1 } }, "one-sentence summary"),
        (
            ItemKind::Record,
            quote!(big),
            parse_quote! { /// R.
            pub struct R { pub a: u32 } },
            "takes `sized`, `c_mask` and `c_receiver`",
        ),
        (
            ItemKind::Record,
            quote!(),
            parse_quote! { /// R.
            pub struct R { a: u32 } },
            "a field must be `pub`",
        ),
        (
            ItemKind::Record,
            quote!(),
            parse_quote! { /// R.
            pub struct R<T> { pub a: T } },
            "can't be generic",
        ),
        (
            ItemKind::Record,
            quote!(),
            parse_quote! { /// R.
            pub struct R { pub a: Option<u32> } },
            "has `#[ffi(bit = n)]` unless",
        ),
        (
            ItemKind::Record,
            quote!(),
            parse_quote! { /// R.
            pub struct R { #[ffi(bit = 0)] pub a: u32 } },
            "only an `Option` field has a bit",
        ),
        (
            ItemKind::Record,
            quote!(),
            parse_quote! { /// R.
            pub struct R { pub a: Option<Option<ErrorKind>>, pub b: Vec<ErrorKind> } },
            "only as a record's `Option<ErrorKind>` field",
        ),
        (
            ItemKind::Options,
            quote!(),
            parse_quote! { /// O.
            pub struct O { pub error: Option<ErrorKind> } },
            "only as a record's `Option<ErrorKind>` field",
        ),
        (
            ItemKind::Options,
            quote!(),
            parse_quote! { /// O.
            pub struct O { pub zoom: Option<f64> } },
            "`#[ffi(bit = n)]` unless",
        ),
        (
            ItemKind::Options,
            quote!(),
            parse_quote! { /// O.
            pub struct O { #[ffi(bit = 0)] pub a: Option<f64>, #[ffi(bit = 0)] pub b: Option<f64> } },
            "a has bit 0 already",
        ),
        (
            ItemKind::Options,
            quote!(),
            parse_quote! { /// O.
            pub struct O { #[ffi(bit = 32)] pub a: Option<f64> } },
            "less than 32",
        ),
        (
            ItemKind::Options,
            quote!(),
            parse_quote! { /// O.
            pub struct O { #[ffi(bit = 1)] pub width: u32 } },
            "only an `Option` field has a bit",
        ),
        (
            ItemKind::Options,
            quote!(),
            parse_quote! { /// O.
            pub struct O { #[ffi(bit = 1)] pub images: Vec<String> } },
            "defaults to empty",
        ),
        (
            ItemKind::Flags,
            quote!(offset = 1),
            parse_quote! { /// F.
            pub struct F(u32); },
            "names its enum",
        ),
        (
            ItemKind::Flags,
            quote!(of = E),
            parse_quote! { /// F.
            pub struct F(u8); },
            "tuple struct of its bits",
        ),
        (
            ItemKind::Flags,
            quote!(of = E, constants(NONE = [A])),
            parse_quote! { /// F.
            pub struct F(u32); },
            "every flags type's own",
        ),
        (
            ItemKind::Union,
            quote!(),
            parse_quote! { /// U.
            #[repr(u32)] pub enum U { A(X, Y) = 1 } },
            "holds one payload",
        ),
        (
            ItemKind::Union,
            quote!(),
            parse_quote! { /// U.
            #[repr(u32)] pub enum U { #[ffi(platforms(amiga))] A(X) = 1 } },
            "unknown platform",
        ),
        (
            ItemKind::Newtype,
            quote!(),
            parse_quote! { /// N.
            pub struct N(pub String); },
            "one primitive",
        ),
        (
            ItemKind::Remote,
            quote!(Size),
            parse_quote! { /// S.
            pub struct Size { width: u32 } },
            "names the type's crate",
        ),
        (
            ItemKind::Export,
            quote!(),
            parse_quote! { impl R {
                /// Releases.
                pub fn release(&self) -> Result<Completion<()>, Error> {}
            } },
            "both `release` and `dispose`",
        ),
        (
            ItemKind::Export,
            quote!(),
            parse_quote! { impl R {
                /// Releases.
                pub fn release(&self) -> Result<(), Error> {}
                /// Disposes.
                pub fn dispose(&self) -> Result<(), Error> {}
            } },
            "`release` is `pub fn release(&self)",
        ),
        (
            ItemKind::Export,
            quote!(),
            parse_quote! { impl R {
                /// Reads.
                pub fn read(&self) -> Result<Completion<Json>, Error> {}
            } },
            "says how it runs",
        ),
        (
            ItemKind::Export,
            quote!(),
            parse_quote! { impl R {
                /// Reads.
                #[ffi(execution = query)]
                pub fn read(&self) -> Json {}
            } },
            "runs asynchronously",
        ),
        (
            ItemKind::Export,
            quote!(),
            parse_quote! { impl R {
                /// Reads.
                pub fn read(&self) -> Completion<Json> {}
            } },
            "only returned",
        ),
        (
            ItemKind::Export,
            quote!(),
            parse_quote! { impl R {
                /// Makes.
                pub fn make() -> u32 {}
            } },
            "is a constructor",
        ),
        (
            ItemKind::Export,
            quote!(),
            parse_quote! { impl R {
                /// Sets.
                pub fn set(&mut self) {}
            } },
            "takes `&self`",
        ),
        (
            ItemKind::Export,
            quote!(),
            parse_quote! { impl R {
                /// Reads.
                ///
                /// # Errors
                ///
                /// - [`ErrorKind::Busy`] when busy.
                pub fn read(&self) -> u32 {}
            } },
            "an infallible function has no `# Errors`",
        ),
        (
            ItemKind::Export,
            quote!(),
            parse_quote! { impl R {
                /// Reads.
                #[cfg(unix)]
                pub fn read(&self) {}
            } },
            "exists on every target",
        ),
        (
            ItemKind::Export,
            quote!(),
            parse_quote! { impl R {
                /// Reads.
                fn read(&self) {}
            } },
            "must be `pub`",
        ),
        (
            ItemKind::Export,
            quote!(),
            parse_quote! { /// Sets.
            #[ffi(c_name = "LogSet")] pub fn set() {} },
            "snake case",
        ),
        (
            ItemKind::Export,
            quote!(),
            parse_quote! { /// Sets.
            pub fn set(#[ffi(c_count = "x_count")] x: u32) {} },
            "only a list or bytes have a C count",
        ),
        (
            ItemKind::Record,
            quote!(),
            parse_quote! { /// R.
            pub struct R { #[ffi(c_count = "a_count")] pub a: u32 } },
            "only a list or bytes have a C count",
        ),
        (
            ItemKind::Constant,
            quote!(),
            parse_quote! { /// C.
            pub const C: f64 = 1.0; },
            "is an integer",
        ),
        (
            ItemKind::Constant,
            quote!(),
            parse_quote! { /// C.
            pub const C: u32 = 1 << 3; },
            "an integer literal",
        ),
        (
            ItemKind::Constant,
            quote!(),
            parse_quote! { /// C.
            pub const C: u8 = 256; },
            "doesn't fit a `u8`",
        ),
        (
            ItemKind::Constant,
            quote!(),
            parse_quote! { /// C.
            #[cfg(unix)] pub const C: u8 = 1; },
            "exists on every target",
        ),
        (
            ItemKind::Constant,
            quote!(),
            parse_quote! { /// C.
            pub const Big: u8 = 1; },
            "upper snake case",
        ),
        (ItemKind::Constant, quote!(), parse_quote! { pub const C: u8 = 1; }, "one-sentence summary"),
        (
            ItemKind::Constant,
            quote!(),
            parse_quote! { /// C.
            pub struct C; },
            "is on `pub const",
        ),
        (
            ItemKind::Record,
            quote!(),
            parse_quote! { /// Has `mln_r`.
            pub struct R { pub a: u32 } },
            "link the item instead",
        ),
        (
            ItemKind::Callback,
            quote!(reentrant = false),
            parse_quote! { /// C.
            pub trait C: Send + Sync { fn call(&self); } },
            "is `synchronous`, or queues",
        ),
        (
            ItemKind::Callback,
            quote!(synchronous, rules = R),
            parse_quote! { /// C.
            pub trait C { fn call(&self); } },
            "`pub trait X: Send + Sync`",
        ),
        (
            ItemKind::Callback,
            quote!(synchronous, rules = R),
            parse_quote! { /// C.
            pub trait C: Send + Sync { fn a(&self); fn b(&self); } },
            "has one method",
        ),
        (
            ItemKind::Callback,
            quote!(stream(capacity = 8, overflow = drop_newest, item = M)),
            parse_quote! { /// C.
            pub trait C: Send + Sync { fn call(&self) -> u32; } },
            "only a synchronous callback returns",
        ),
        (
            ItemKind::Registration,
            quote!(),
            parse_quote! { /// R.
            pub struct R { pub a: u32 } },
            "one `Box<dyn Callback>` or `Option<Box<dyn Callback>>` field",
        ),
        (
            ItemKind::Registration,
            quote!(),
            parse_quote! { /// R.
            pub struct R { pub handler: Box<dyn C> } },
            "callback field is named `callback`",
        ),
        (
            ItemKind::Callback,
            quote!(stream(capacity = 8, overflow = drop_newest, item = M)),
            parse_quote! { /// C.
            pub trait C: Send + Sync { fn call(&self, message: String); } },
            "a callback borrows its text, lists and bytes",
        ),
        (
            ItemKind::Callback,
            quote!(stream(capacity = 8, overflow = drop_newest, item = M)),
            parse_quote! { /// C.
            pub trait C: Send + Sync { fn call(&self, data: Vec<u8>); } },
            "take `&str` or `&[T]`",
        ),
        (
            ItemKind::Export,
            quote!(),
            parse_quote! { impl R {
                /// Releases.
                pub fn release(self) -> Result<Completion<()>, Error> {}
                /// Disposes.
                pub fn dispose(&self) -> Result<(), Error> {}
            } },
            "`release` is `pub fn release(&self)",
        ),
        (
            ItemKind::Export,
            quote!(),
            parse_quote! { /// Sets.
            pub fn set(kind: ErrorKind) {} },
            "only as a record's `Option<ErrorKind>` field",
        ),
        (
            ItemKind::Export,
            quote!(),
            parse_quote! { impl R {
                /// Reads.
                pub fn zoom(&self) -> f64 {}
            } },
            "`#[ffi(c_result = \"..\")]`",
        ),
        (
            ItemKind::Export,
            quote!(),
            parse_quote! { /// Reads.
            pub fn zoom() -> Option<f64> {} },
            "`#[ffi(c_result = \"..\")]`",
        ),
        (
            ItemKind::Export,
            quote!(),
            parse_quote! { /// Reads.
            #[ffi(c_result = "name")]
            pub fn name() -> String {} },
            "only a value that C returns through an out parameter",
        ),
        (
            ItemKind::Flags,
            quote!(bits(A = 32)),
            parse_quote! { /// F.
            pub struct F(u32); },
            "less than 32",
        ),
        (
            ItemKind::Flags,
            quote!(bits(A = 0, B = 0)),
            parse_quote! { /// F.
            pub struct F(u64); },
            "A has bit 0 already",
        ),
        (
            ItemKind::Flags,
            quote!(of = E),
            parse_quote! { /// F.
            pub struct F(u64); },
            "the flags of an enum are a `u32`",
        ),
        (
            ItemKind::Flags,
            quote!(bits(A = 0), constants(BOTH = [A, B])),
            parse_quote! { /// F.
            pub struct F(u32); },
            "names the flags' bits",
        ),
        (
            ItemKind::Union,
            quote!(),
            parse_quote! { /// U.
            #[repr(u32)] pub enum U { A(ErrorKind) = 1 } },
            "only as a record's `Option<ErrorKind>` field",
        ),
        (
            ItemKind::Export,
            quote!(),
            parse_quote! { /// Reads.
            pub fn read() -> Option<Vec<String>> {} },
            "an empty list is none",
        ),
        (
            ItemKind::Record,
            quote!(),
            parse_quote! { /// Has lifetimes.
            ///
            /// # Lifetimes
            ///
            /// Forever.
            pub struct R { pub a: u32 } },
            "a lifetime is a type fact",
        ),
        (
            ItemKind::Object,
            quote!(),
            parse_quote! { /// O.
            #[ffi::record] pub struct O(Arc<X>); },
            "one `#[ffi::*]` item attribute",
        ),
        (
            ItemKind::Object,
            quote!(),
            parse_quote! { /// O.
            pub struct O { inner: Arc<X> } },
            "a newtype of an `Arc`",
        ),
        (
            ItemKind::Object,
            quote!(),
            parse_quote! { /// O.
            pub struct O(Box<X>); },
            "a newtype of an `Arc`",
        ),
        (
            ItemKind::Export,
            quote!(),
            parse_quote! { impl Frame {
                /// Ends the frame.
                #[ffi(retires)]
                pub fn end(self) -> Result<(), Error> {}
            } },
            "only a `&self` method that returns a `Result`",
        ),
        (
            ItemKind::Export,
            quote!(),
            parse_quote! { impl Frame {
                /// Ends the frame.
                #[ffi(retires)]
                pub fn end(&self) {}
            } },
            "only a `&self` method that returns a `Result`",
        ),
        (
            ItemKind::Newtype,
            quote!(),
            parse_quote! { /// N.
            pub struct N(pub String); },
            "one primitive or platform object",
        ),
    ];
    for (kind, args, item, message) in cases {
        let error = match lower(kind, args, &item, "m") {
            Ok(lowered) => panic!("{} lowered to {lowered:?}", quote!(#item)),
            Err(error) => error.into_iter().map(|error| error.to_string()).collect::<Vec<_>>().join("\n"),
        };
        assert!(error.contains(message), "{}:\n{error}", quote!(#item));
    }
}

#[test]
fn helpers_are_stripped_and_item_attributes_recognized() {
    let mut item: Item = parse_quote! {
        /// O.
        pub struct O {
            #[ffi(bit = 0)]
            /// Zoom.
            pub zoom: Option<f64>,
        }
    };
    strip_helpers(&mut item);
    let expected: Item = parse_quote! {
        /// O.
        pub struct O {
            /// Zoom.
            pub zoom: Option<f64>,
        }
    };
    assert_eq!(quote!(#item).to_string(), quote!(#expected).to_string());
    let mut item: Item = parse_quote! {
        #[ffi(c_name = "log_set")]
        pub fn set(#[ffi(c_count = "level_count")] levels: &[u32]) {}
    };
    strip_helpers(&mut item);
    let expected: Item = parse_quote! {
        pub fn set(levels: &[u32]) {}
    };
    assert_eq!(quote!(#item).to_string(), quote!(#expected).to_string());

    let attr: Attribute = parse_quote!(#[ffi::record(sized)]);
    assert_eq!(item_attr(&attr).unwrap().unwrap(), ItemKind::Record);
    assert_eq!(attr_args(&attr).to_string(), "sized");
    let attr: Attribute = parse_quote!(#[ffi::recrod]);
    assert!(item_attr(&attr).unwrap().is_err());
    let attr: Attribute = parse_quote!(#[derive(Clone)]);
    assert!(item_attr(&attr).is_none());
}
