//! The arguments of item attributes, and the `#[ffi(..)]` helpers.

use proc_macro2::{Span, TokenStream};
use syn::parse::{ParseStream, Parser};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::{Attribute, Ident, LitBool, LitInt, LitStr, Token, bracketed, parenthesized};

use super::{Errors, docs};
use crate::naming::snake;
use crate::schema::{Doc, Execution, Overflow, Platform, Stream};

/// A helper key, `#[ffi(key ..)]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    Bit,
    Platforms,
    Execution,
    CName,
    CCount,
    CResult,
    Capacity,
    ResultLen,
    Stream,
    ThreadBound,
    AfterRelease,
    Retires,
}

impl Key {
    const ALL: [Self; 12] = [
        Self::Bit,
        Self::Platforms,
        Self::Execution,
        Self::CName,
        Self::CCount,
        Self::CResult,
        Self::Capacity,
        Self::ResultLen,
        Self::Stream,
        Self::ThreadBound,
        Self::AfterRelease,
        Self::Retires,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Bit => "bit",
            Self::Platforms => "platforms",
            Self::Execution => "execution",
            Self::CName => "c_name",
            Self::CCount => "c_count",
            Self::CResult => "c_result",
            Self::Capacity => "capacity",
            Self::ResultLen => "result_len",
            Self::Stream => "stream",
            Self::ThreadBound => "thread_bound",
            Self::AfterRelease => "after_release",
            Self::Retires => "retires",
        }
    }
}

/// The helpers of a field, variant or function.
#[derive(Default)]
pub(crate) struct Helpers {
    /// `bit = n`: an options' or record's field's bit.
    pub(crate) bit: Option<(u32, Span)>,
    /// `platforms(..)`: the platforms that a function or variant is limited
    /// to.
    pub(crate) platforms: Option<Vec<Platform>>,
    /// `execution = ..`: how a function runs.
    pub(crate) execution: Option<(Execution, Span)>,
    /// `c_name = ".."`: a function's C symbol, without `mln_`.
    pub(crate) c_name: Option<(String, Span)>,
    /// `c_count = ".."`: the C member or parameter that holds a list's
    /// length.
    pub(crate) c_count: Option<(String, Span)>,
    /// `c_result = ".."`: the word of a function's C out parameter, as in
    /// `out_<word>`.
    pub(crate) c_result: Option<(String, Span)>,
    /// `capacity = CONST`: the constant that bounds a list field's length,
    /// whose items the record holds inline.
    pub(crate) capacity: Option<Ident>,
    /// `result_len = param`: the list parameter whose length a returned list
    /// has.
    pub(crate) result_len: Option<Ident>,
    /// `stream = ".."`: the name of the stream that a function which takes
    /// a stream callback's registration returns in bindings that hide the
    /// library's threads.
    pub(crate) stream: Option<(String, Span)>,
    /// `thread_bound`: a method that only the thread its object belongs to
    /// can call.
    pub(crate) thread_bound: bool,
    /// `after_release`: a method that its object takes while its release
    /// is pending.
    pub(crate) after_release: bool,
    /// `retires`: a method that ends its object once it succeeds.
    pub(crate) retires: bool,
}

/// Parses the helpers among `attrs`, rejecting the keys that `allowed`
/// leaves out, where `what` names what carries them.
pub(crate) fn helpers(attrs: &[Attribute], allowed: &[Key], what: &str, errors: &mut Errors) -> Helpers {
    let mut helpers = Helpers::default();
    for attr in attrs.iter().filter(|attr| attr.path().is_ident("ffi")) {
        let parsed = attr.parse_nested_meta(|meta| {
            let key = Key::ALL.into_iter().find(|key| meta.path.is_ident(key.name())).ok_or_else(|| {
                meta.error(
                    "unknown helper: use bit, platforms, execution, c_name, c_count, c_result, capacity, result_len, \
                     stream, thread_bound, after_release or retires",
                )
            })?;
            if !allowed.contains(&key) {
                return Err(meta.error(format!("{what} takes no `{}` helper", key.name())));
            }
            match key {
                Key::Bit => {
                    let bit: LitInt = meta.value()?.parse()?;
                    let value: u32 = bit.base10_parse()?;
                    if value >= 32 {
                        return Err(syn::Error::new_spanned(&bit, "a bit is less than 32"));
                    }
                    set(&mut helpers.bit, (value, bit.span()), &meta)?;
                }
                Key::Platforms => {
                    let content;
                    parenthesized!(content in meta.input);
                    let mut platforms = Vec::new();
                    for name in Punctuated::<Ident, Token![,]>::parse_terminated(&content)? {
                        let Some(known) = Platform::from_name(&name.to_string()) else {
                            let names: Vec<_> = Platform::ALL.iter().map(|(name, _)| *name).collect();
                            return Err(syn::Error::new_spanned(
                                name,
                                format!("unknown platform: use {}", names.join(", ")),
                            ));
                        };
                        if platforms.contains(&known) {
                            return Err(syn::Error::new_spanned(name, "platform listed twice"));
                        }
                        platforms.push(known);
                    }
                    if platforms.is_empty() {
                        return Err(meta.error("`platforms` lists at least one platform"));
                    }
                    platforms.sort_unstable();
                    set(&mut helpers.platforms, platforms, &meta)?;
                }
                Key::Execution => {
                    let ident: Ident = meta.value()?.parse()?;
                    let execution = match ident.to_string().as_str() {
                        "command" => Execution::Command,
                        "query" => Execution::Query,
                        "operation" => Execution::Operation,
                        "snapshot" => Execution::Snapshot,
                        _ => {
                            return Err(syn::Error::new_spanned(
                                &ident,
                                "unknown execution: use command, query, operation or snapshot",
                            ));
                        }
                    };
                    set(&mut helpers.execution, (execution, ident.span()), &meta)?;
                }
                Key::CName => {
                    let name = c_name(&meta.value()?.parse()?)?;
                    set(&mut helpers.c_name, name, &meta)?;
                }
                Key::CCount => {
                    let name = c_name(&meta.value()?.parse()?)?;
                    set(&mut helpers.c_count, name, &meta)?;
                }
                Key::CResult => {
                    let name = c_name(&meta.value()?.parse()?)?;
                    set(&mut helpers.c_result, name, &meta)?;
                }
                Key::Capacity => {
                    let constant: Ident = meta.value()?.parse()?;
                    set(&mut helpers.capacity, constant, &meta)?;
                }
                Key::ResultLen => {
                    let param: Ident = meta.value()?.parse()?;
                    set(&mut helpers.result_len, param, &meta)?;
                }
                Key::Stream => {
                    let name: LitStr = meta.value()?.parse()?;
                    if !is_snake(&name.value()) {
                        return Err(syn::Error::new_spanned(&name, "a stream's name is in snake case"));
                    }
                    set(&mut helpers.stream, (name.value(), name.span()), &meta)?;
                }
                Key::ThreadBound => flag(&mut helpers.thread_bound, &meta)?,
                Key::AfterRelease => flag(&mut helpers.after_release, &meta)?,
                Key::Retires => flag(&mut helpers.retires, &meta)?,
            }
            Ok(())
        });
        if let Err(error) = parsed {
            errors.push(error);
        }
    }
    helpers
}

/// A C name that an attribute gives: snake case, without the `mln_` that the
/// C API adds.
fn c_name(name: &LitStr) -> syn::Result<(String, Span)> {
    let value = name.value();
    if !is_snake(&value) {
        return Err(syn::Error::new_spanned(name, "a C name is in snake case"));
    }
    if value.starts_with("mln_") {
        return Err(syn::Error::new_spanned(name, "a C name leaves out the `mln_` that the C API adds"));
    }
    Ok((value, name.span()))
}

fn is_snake(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

fn set<T>(slot: &mut Option<T>, value: T, meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<()> {
    if slot.is_some() {
        return Err(meta.error("helper given twice"));
    }
    *slot = Some(value);
    Ok(())
}

/// Sets a flag helper, which takes no value.
fn flag(slot: &mut bool, meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<()> {
    if !meta.input.is_empty() && !meta.input.peek(Token![,]) {
        return Err(meta.error("this helper takes no value"));
    }
    if core::mem::replace(slot, true) {
        return Err(meta.error("helper given twice"));
    }
    Ok(())
}

/// `#[ffi::record]`'s arguments: `sized`, `c_mask = ".."` and
/// `c_receiver = ".."`, or nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordArgs {
    /// Whether the record begins with a size in C.
    pub sized: bool,
    /// The stem of the C names of the record's presence mask, instead of
    /// its id.
    pub c_mask: Option<String>,
    /// The word that names a value of the record in C, instead of its id's
    /// last word.
    pub c_receiver: Option<String>,
}

impl RecordArgs {
    /// # Errors
    ///
    /// When `args` aren't a record's arguments.
    pub fn parse(args: TokenStream) -> syn::Result<Self> {
        let mut parsed = Self::default();
        syn::meta::parser(|meta| {
            if meta.path.is_ident("sized") {
                parsed.sized = true;
            } else if meta.path.is_ident("c_mask") {
                parsed.c_mask = Some(c_name(&meta.value()?.parse()?)?.0);
            } else if meta.path.is_ident("c_receiver") {
                parsed.c_receiver = Some(c_name(&meta.value()?.parse()?)?.0);
            } else {
                return Err(meta.error("`#[ffi::record]` takes `sized`, `c_mask` and `c_receiver`"));
            }
            Ok(())
        })
        .parse2(args)?;
        Ok(parsed)
    }
}

/// `#[ffi::union]`'s arguments: `sized` and `c_kind = ".."`, or nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UnionArgs {
    /// Whether the union begins with a size in C.
    pub sized: bool,
    /// The C name of the union's kind enum, without `mln_`, instead of
    /// `<id>_kind`.
    pub c_kind: Option<String>,
}

impl UnionArgs {
    /// # Errors
    ///
    /// When `args` aren't a union's arguments.
    pub fn parse(args: TokenStream) -> syn::Result<Self> {
        let mut parsed = Self::default();
        syn::meta::parser(|meta| {
            if meta.path.is_ident("sized") {
                parsed.sized = true;
            } else if meta.path.is_ident("c_kind") {
                parsed.c_kind = Some(c_name(&meta.value()?.parse()?)?.0);
            } else {
                return Err(meta.error("`#[ffi::union]` takes `sized` and `c_kind`"));
            }
            Ok(())
        })
        .parse2(args)?;
        Ok(parsed)
    }
}

/// `#[ffi::object]`'s arguments: `c_receiver = ".."`, `c_release = ".."`,
/// or nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ObjectArgs {
    /// The name of the object's receiver in C, instead of its id's last
    /// word.
    pub c_receiver: Option<String>,
    /// The C symbol of a single-phase object's release without `mln_`,
    /// instead of `<id>_release`: the release of an object that a scope
    /// holds is named for the end of the scope.
    pub c_release: Option<String>,
}

impl ObjectArgs {
    /// # Errors
    ///
    /// When `args` aren't an object's arguments.
    pub fn parse(args: TokenStream) -> syn::Result<Self> {
        let mut parsed = Self::default();
        syn::meta::parser(|meta| {
            if meta.path.is_ident("c_receiver") {
                parsed.c_receiver = Some(c_name(&meta.value()?.parse()?)?.0);
                Ok(())
            } else if meta.path.is_ident("c_release") {
                parsed.c_release = Some(c_name(&meta.value()?.parse()?)?.0);
                Ok(())
            } else {
                Err(meta.error("`#[ffi::object]` takes `c_receiver`, `c_release` or nothing"))
            }
        })
        .parse2(args)?;
        Ok(parsed)
    }
}

/// `#[ffi::registration]`'s arguments: `revoke = path` or nothing.
#[derive(Clone, Default)]
pub struct RegistrationArgs {
    /// The function that revokes the registration: `name`, a free function
    /// of the module, or `Object::name`, a method.
    pub revoke: Option<syn::Path>,
}

impl RegistrationArgs {
    /// # Errors
    ///
    /// When `args` aren't a registration's arguments.
    pub fn parse(args: TokenStream) -> syn::Result<Self> {
        let mut parsed = Self::default();
        syn::meta::parser(|meta| {
            if meta.path.is_ident("revoke") {
                let path: syn::Path = meta.value()?.parse()?;
                if path.segments.is_empty() || path.segments.len() > 2 || path.leading_colon.is_some() {
                    return Err(syn::Error::new_spanned(
                        path,
                        "`revoke` names a function of the module, `name`, or a method, `Object::name`",
                    ));
                }
                parsed.revoke = Some(path);
                Ok(())
            } else {
                Err(meta.error("`#[ffi::registration]` takes `revoke` or nothing"))
            }
        })
        .parse2(args)?;
        Ok(parsed)
    }
}

/// `#[ffi::options]`'s arguments: `unsized` and `c_mask = ".."`, or
/// nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OptionsArgs {
    /// Whether the options begin with a size in C, unless `unsized` says
    /// that they are a field or a union payload, which has none.
    pub sized: bool,
    /// The stem of the C names of the options' presence mask, instead of the
    /// options' id without its plural `s`.
    pub c_mask: Option<String>,
}

impl Default for OptionsArgs {
    fn default() -> Self {
        Self { sized: true, c_mask: None }
    }
}

impl OptionsArgs {
    /// # Errors
    ///
    /// When `args` aren't the options' arguments.
    pub fn parse(args: TokenStream) -> syn::Result<Self> {
        let mut parsed = Self::default();
        syn::meta::parser(|meta| {
            if meta.path.is_ident("unsized") {
                parsed.sized = false;
            } else if meta.path.is_ident("c_mask") {
                parsed.c_mask = Some(c_name(&meta.value()?.parse()?)?.0);
            } else {
                return Err(meta.error("`#[ffi::options]` takes `unsized` and `c_mask`"));
            }
            Ok(())
        })
        .parse2(args)?;
        Ok(parsed)
    }
}

/// `#[ffi::flags(of = E, offset = N, constants(NAME = [A, B], ..))]`, or
/// `#[ffi::flags(bits(A = 0, B = 1, ..), constants(..))]` for flags that
/// name their own bits, with `c_bit_prefix = ".."` in either.
#[derive(Clone)]
pub struct FlagsArgs {
    /// The enum whose values are the bits, or `None` with `bits`.
    pub of: Option<Ident>,
    /// What each value's bit is shifted by less: bit = 1 << (value − offset).
    pub offset: u32,
    /// The flags' own bits, without an enum.
    pub bits: Vec<FlagBitArg>,
    pub constants: Vec<FlagConstantArg>,
    /// The stem of the flags' C names, instead of the enum's id or the
    /// flags' id without its plural `s`.
    pub c_bit_prefix: Option<String>,
}

/// A named bit of flags without an enum.
#[derive(Clone)]
pub struct FlagBitArg {
    /// The bit's doc comments, which may precede it in the arguments.
    pub attrs: Vec<Attribute>,
    pub name: Ident,
    pub bit: u32,
    pub span: Span,
}

impl FlagBitArg {
    pub(crate) fn doc(&self, errors: &mut Errors) -> Doc {
        docs::member(&self.attrs, &self.name, None, errors)
    }
}

/// A named set of a flags type's values.
#[derive(Clone)]
pub struct FlagConstantArg {
    /// The constant's doc comments, which may precede it in the arguments.
    pub attrs: Vec<Attribute>,
    pub name: Ident,
    /// The enum's variants in the set.
    pub values: Vec<Ident>,
}

impl FlagConstantArg {
    pub(crate) fn doc(&self, errors: &mut Errors) -> Doc {
        docs::member(&self.attrs, &self.name, None, errors)
    }
}

impl FlagsArgs {
    /// # Errors
    ///
    /// When `args` aren't the flags' arguments.
    pub fn parse(args: TokenStream) -> syn::Result<Self> {
        let span = args.span();
        let (mut of, mut offset, mut bits, mut constants, mut prefix) = (None, None, None, Vec::new(), None);
        syn::meta::parser(|meta| {
            if meta.path.is_ident("of") {
                of = Some(meta.value()?.parse::<Ident>()?);
            } else if meta.path.is_ident("offset") {
                offset = Some(meta.value()?.parse::<LitInt>()?.base10_parse::<u32>()?);
            } else if meta.path.is_ident("bits") {
                let content;
                parenthesized!(content in meta.input);
                bits = Some(parse_bits(&content)?);
            } else if meta.path.is_ident("constants") {
                let content;
                parenthesized!(content in meta.input);
                constants = parse_constants(&content)?;
            } else if meta.path.is_ident("c_bit_prefix") {
                prefix = Some(c_name(&meta.value()?.parse()?)?.0);
            } else {
                return Err(meta.error("`#[ffi::flags]` takes `of`, `offset`, `bits`, `constants` and `c_bit_prefix`"));
            }
            Ok(())
        })
        .parse2(args)?;
        match (&of, &bits) {
            (None, None) => {
                return Err(syn::Error::new(
                    span,
                    "`#[ffi::flags]` names its enum, `of = E`, or its own bits, `bits(A = 0, ..)`",
                ));
            }
            (Some(of), Some(_)) => {
                return Err(syn::Error::new_spanned(of, "flags name their enum or their own bits, not both"));
            }
            (None, Some(bits)) if bits.is_empty() => {
                return Err(syn::Error::new(span, "`bits` names at least one bit"));
            }
            (None, Some(_)) if offset.is_some() => {
                return Err(syn::Error::new(span, "only the flags of an enum have an `offset`"));
            }
            _ => {}
        }
        Ok(Self { of, offset: offset.unwrap_or(0), bits: bits.unwrap_or_default(), constants, c_bit_prefix: prefix })
    }
}

fn parse_bits(input: ParseStream<'_>) -> syn::Result<Vec<FlagBitArg>> {
    let mut bits = Vec::new();
    while !input.is_empty() {
        let attrs = input.call(Attribute::parse_outer)?;
        let name: Ident = input.parse()?;
        input.parse::<Token![=]>()?;
        let value: LitInt = input.parse()?;
        bits.push(FlagBitArg { attrs, name, bit: value.base10_parse()?, span: value.span() });
        if !input.is_empty() {
            input.parse::<Token![,]>()?;
        }
    }
    Ok(bits)
}

fn parse_constants(input: ParseStream<'_>) -> syn::Result<Vec<FlagConstantArg>> {
    let mut constants = Vec::new();
    while !input.is_empty() {
        let attrs = input.call(Attribute::parse_outer)?;
        let name: Ident = input.parse()?;
        input.parse::<Token![=]>()?;
        let content;
        bracketed!(content in input);
        let values = Punctuated::<Ident, Token![,]>::parse_terminated(&content)?.into_iter().collect();
        constants.push(FlagConstantArg { attrs, name, values });
        if !input.is_empty() {
            input.parse::<Token![,]>()?;
        }
    }
    Ok(constants)
}

/// `#[ffi::callback(..)]`'s arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallbackArgs {
    /// `reentrant = false` when the callback can't call the library.
    pub reentrant: bool,
    /// `synchronous`: the library waits for the callback's result.
    pub synchronous: bool,
    /// `stream(capacity = N, overflow = drop_oldest | drop_newest | fail,
    /// item = Name, batch)`.
    pub stream: Option<Stream>,
    /// `rules = Type`: a synchronous callback's rule table.
    pub rules: Option<Ident>,
}

impl CallbackArgs {
    /// # Errors
    ///
    /// When `args` aren't a callback's arguments, name neither or both of
    /// `synchronous` and `stream`, or give a synchronous callback no
    /// `rules` or a stream callback some.
    pub fn parse(args: TokenStream) -> syn::Result<Self> {
        let span = args.span();
        let mut parsed = Self { reentrant: true, synchronous: false, stream: None, rules: None };
        syn::meta::parser(|meta| {
            if meta.path.is_ident("reentrant") {
                parsed.reentrant = meta.value()?.parse::<LitBool>()?.value;
            } else if meta.path.is_ident("synchronous") {
                parsed.synchronous = true;
            } else if meta.path.is_ident("rules") {
                parsed.rules = Some(meta.value()?.parse::<Ident>()?);
            } else if meta.path.is_ident("stream") {
                let (mut capacity, mut overflow, mut item, mut batch) = (None, None, None, false);
                meta.parse_nested_meta(|stream| {
                    if stream.path.is_ident("capacity") {
                        let value: LitInt = stream.value()?.parse()?;
                        let value: u32 = value.base10_parse()?;
                        if value == 0 {
                            return Err(stream.error("a stream holds at least one call"));
                        }
                        capacity = Some(value);
                    } else if stream.path.is_ident("overflow") {
                        let ident: Ident = stream.value()?.parse()?;
                        overflow = Some(match ident.to_string().as_str() {
                            "drop_oldest" => Overflow::DropOldest,
                            "drop_newest" => Overflow::DropNewest,
                            "fail" => Overflow::Fail,
                            _ => return Err(syn::Error::new_spanned(ident, "use drop_oldest, drop_newest or fail")),
                        });
                    } else if stream.path.is_ident("item") {
                        item = Some(snake(&stream.value()?.parse::<Ident>()?.to_string()));
                    } else if stream.path.is_ident("batch") {
                        batch = true;
                    } else {
                        return Err(stream.error("`stream` takes `capacity`, `overflow`, `item` and `batch`"));
                    }
                    Ok(())
                })?;
                let (Some(capacity), Some(overflow)) = (capacity, overflow) else {
                    return Err(meta.error("`stream` names its `capacity` and its `overflow`"));
                };
                let Some(item) = item else {
                    return Err(meta.error(
                        "`stream` names the record that each queued call becomes, whose fields are the \
                         callback's parameters, or that a batch holds: `item = Name`",
                    ));
                };
                parsed.stream = Some(Stream { capacity, overflow, item, batch });
            } else {
                return Err(meta.error("`#[ffi::callback]` takes `reentrant`, `synchronous`, `rules` and `stream`"));
            }
            Ok(())
        })
        .parse2(args)?;
        if parsed.synchronous == parsed.stream.is_some() {
            return Err(syn::Error::new(
                span,
                "a callback is `synchronous`, or queues its calls in a `stream(capacity = N, overflow = .., item = \
                 Name)`",
            ));
        }
        // A synchronous callback without rules is checked against the
        // fields that register it, across the surface.
        match (&parsed.rules, parsed.synchronous) {
            (Some(rules), false) => {
                Err(syn::Error::new_spanned(rules, "only a synchronous callback has `rules`: a stream's calls wait"))
            }
            _ => Ok(parsed),
        }
    }
}

/// `#[ffi::remote(path)]`'s argument: the mirrored type's path.
#[derive(Clone)]
pub struct RemoteArgs {
    pub path: syn::Path,
}

impl RemoteArgs {
    /// # Errors
    ///
    /// When `args` isn't a path.
    pub fn parse(args: TokenStream) -> syn::Result<Self> {
        let span = args.span();
        let path: syn::Path = syn::parse2(args).map_err(|_| {
            syn::Error::new(span, "`#[ffi::remote]` names the mirrored type: `remote(crate::path::Type)`")
        })?;
        if path.segments.len() < 2 {
            return Err(syn::Error::new_spanned(path, "a remote path names the type's crate"));
        }
        Ok(Self { path })
    }
}

#[cfg(test)]
mod tests {
    use quote::quote;

    use super::*;

    #[test]
    fn item_attribute_arguments_parse() {
        assert!(RecordArgs::parse(quote!(sized)).unwrap().sized);
        assert!(!RecordArgs::parse(quote!()).unwrap().sized);
        let record = RecordArgs::parse(quote!(c_mask = "source_info", c_receiver = "coordinate")).unwrap();
        assert_eq!((record.c_mask.as_deref(), record.c_receiver.as_deref()), (Some("source_info"), Some("coordinate")));
        let union = UnionArgs::parse(quote!(sized, c_kind = "open_gl_platform")).unwrap();
        assert_eq!((union.sized, union.c_kind.as_deref()), (true, Some("open_gl_platform")));
        assert!(!OptionsArgs::parse(quote!(unsized)).unwrap().sized);
        assert!(OptionsArgs::parse(quote!()).unwrap().sized);
        assert_eq!(ObjectArgs::parse(quote!(c_receiver = "handle")).unwrap().c_receiver.as_deref(), Some("handle"));
        let scoped = ObjectArgs::parse(quote!(c_release = "frame_view_end")).unwrap();
        assert_eq!(scoped.c_release.as_deref(), Some("frame_view_end"));
        assert_eq!(ObjectArgs::parse(quote!()).unwrap(), ObjectArgs::default());
        assert_eq!(
            OptionsArgs::parse(quote!(c_mask = "camera_option")).unwrap().c_mask.as_deref(),
            Some("camera_option")
        );

        let flags = FlagsArgs::parse(quote!(
            of = LogSeverity,
            offset = 1,
            constants(
                /// Both.
                BOTH = [Info, Warning],
            )
        ))
        .unwrap();
        assert_eq!(
            (flags.of.as_ref().map(ToString::to_string), flags.offset, flags.constants.len()),
            (Some("LogSeverity".to_owned()), 1, 1)
        );
        assert_eq!(flags.constants[0].values.len(), 2);
        assert_eq!(flags.constants[0].attrs.len(), 1);
        assert_eq!(FlagsArgs::parse(quote!(of = E)).unwrap().offset, 0);
        let own = FlagsArgs::parse(quote!(
            bits(
                /// Panning.
                PAN = 0,
                ZOOM = 2,
            ),
            c_bit_prefix = "camera_change_part"
        ))
        .unwrap();
        assert!(own.of.is_none());
        let bits: Vec<(String, u32)> = own.bits.iter().map(|bit| (bit.name.to_string(), bit.bit)).collect();
        assert_eq!(bits, [("PAN".to_owned(), 0), ("ZOOM".to_owned(), 2)]);
        assert_eq!(own.bits[0].attrs.len(), 1);
        assert_eq!(own.c_bit_prefix.as_deref(), Some("camera_change_part"));

        let callback = CallbackArgs::parse(quote!(synchronous, rules = RequestRules)).unwrap();
        assert_eq!(
            callback,
            CallbackArgs {
                reentrant: true,
                synchronous: true,
                stream: None,
                rules: Some(Ident::new("RequestRules", Span::call_site()))
            }
        );
        let callback = CallbackArgs::parse(quote!(
            reentrant = false,
            stream(capacity = 4, overflow = drop_newest, item = LogMessage)
        ))
        .unwrap();
        assert_eq!(
            callback,
            CallbackArgs {
                reentrant: false,
                synchronous: false,
                stream: Some(Stream {
                    capacity: 4,
                    overflow: Overflow::DropNewest,
                    item: "log_message".to_owned(),
                    batch: false
                }),
                rules: None,
            }
        );

        let batched = CallbackArgs::parse(quote!(stream(capacity = 2, overflow = fail, item = Event, batch))).unwrap();
        assert_eq!(
            batched.stream,
            Some(Stream { capacity: 2, overflow: Overflow::Fail, item: "event".to_owned(), batch: true })
        );

        assert_eq!(RemoteArgs::parse(quote!(mln_style::size::Size)).unwrap().path.segments.len(), 3);
    }

    #[test]
    fn malformed_arguments_are_errors() {
        let cases = [
            (RecordArgs::parse(quote!(packed)).err(), "takes `sized`, `c_mask` and `c_receiver`"),
            (UnionArgs::parse(quote!(tag = "x")).err(), "takes `sized` and `c_kind`"),
            (OptionsArgs::parse(quote!(sized)).err(), "takes `unsized` and `c_mask`"),
            (ObjectArgs::parse(quote!(receiver = "x")).err(), "takes `c_receiver`, `c_release` or nothing"),
            (ObjectArgs::parse(quote!(c_receiver = "Handle")).err(), "snake case"),
            (OptionsArgs::parse(quote!(c_mask = "mln_camera_option")).err(), "leaves out the `mln_`"),
            (FlagsArgs::parse(quote!(offset = 1)).err(), "names its enum"),
            (FlagsArgs::parse(quote!(of = E, size = 8)).err(), "takes `of`, `offset`, `bits`"),
            (FlagsArgs::parse(quote!(of = E, bits(A = 0))).err(), "not both"),
            (FlagsArgs::parse(quote!(bits())).err(), "at least one bit"),
            (FlagsArgs::parse(quote!(bits(A = 0), offset = 1)).err(), "only the flags of an enum"),
            (FlagsArgs::parse(quote!(of = E, constants(ALL = Info))).err(), "expected square brackets"),
            (CallbackArgs::parse(quote!(reentrant = false)).err(), "is `synchronous`, or queues"),
            (
                CallbackArgs::parse(quote!(synchronous, stream(capacity = 1, overflow = drop_oldest, item = M))).err(),
                "is `synchronous`, or queues",
            ),
            (
                CallbackArgs::parse(quote!(stream(capacity = 0, overflow = drop_oldest, item = M))).err(),
                "at least one call",
            ),
            (
                CallbackArgs::parse(quote!(stream(capacity = 1, overflow = block, item = M))).err(),
                "drop_oldest, drop_newest or fail",
            ),
            (
                CallbackArgs::parse(quote!(stream(capacity = 1, item = M))).err(),
                "names its `capacity` and its `overflow`",
            ),
            (
                CallbackArgs::parse(quote!(stream(capacity = 1, overflow = drop_oldest))).err(),
                "the record that each queued call becomes",
            ),
            (
                CallbackArgs::parse(quote!(stream(capacity = 1, overflow = drop_oldest, item = M), rules = R)).err(),
                "only a synchronous callback has `rules`",
            ),
            (RemoteArgs::parse(quote!(Size)).err(), "names the type's crate"),
            (RemoteArgs::parse(quote!("Size")).err(), "names the mirrored type"),
        ];
        for (error, message) in cases {
            let error = error.map(|error| error.to_string()).unwrap_or_default();
            assert!(error.contains(message), "{message}: {error}");
        }
    }

    #[test]
    fn helpers_parse_where_they_are_allowed() {
        let attrs: Vec<Attribute> = vec![
            syn::parse_quote!(#[ffi(execution = query, platforms(macos, android))]),
            syn::parse_quote!(#[ffi(c_name = "log_set_callback")]),
        ];
        let mut errors = Errors::default();
        let parsed = helpers(&attrs, &[Key::Execution, Key::Platforms, Key::CName], "a function", &mut errors);
        assert_eq!(errors.len(), 0);
        assert_eq!(parsed.execution.map(|(execution, _)| execution), Some(Execution::Query));
        assert_eq!(parsed.platforms, Some(vec![Platform::Android, Platform::Macos]));
        assert_eq!(parsed.c_name.map(|(name, _)| name).as_deref(), Some("log_set_callback"));
        let parsed =
            helpers(&[syn::parse_quote!(#[ffi(c_count = "stretch_x_count")])], &[Key::CCount], "a field", &mut errors);
        assert_eq!(parsed.c_count.map(|(name, _)| name).as_deref(), Some("stretch_x_count"));

        let cases: [(Attribute, &str); 8] = [
            (syn::parse_quote!(#[ffi(bit = 1)]), "a function takes no `bit` helper"),
            (syn::parse_quote!(#[ffi(skip)]), "unknown helper"),
            (syn::parse_quote!(#[ffi(execution = lifecycle)]), "unknown execution"),
            (syn::parse_quote!(#[ffi(platforms(macos, macos))]), "listed twice"),
            (syn::parse_quote!(#[ffi(platforms())]), "at least one platform"),
            (syn::parse_quote!(#[ffi(name = "set")]), "unknown helper"),
            (syn::parse_quote!(#[ffi(c_name = "mln_log_set")]), "leaves out the `mln_`"),
            (syn::parse_quote!(#[ffi(c_count = "x")]), "a function takes no `c_count` helper"),
        ];
        for (attr, message) in cases {
            let mut errors = Errors::default();
            helpers(&[attr], &[Key::Execution, Key::Platforms, Key::CName], "a function", &mut errors);
            let error = errors.finish(()).unwrap_err().to_string();
            assert!(error.contains(message), "{message}: {error}");
        }
    }
}
