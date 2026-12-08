//! Conversions between a value's Go form and its C form, as Go expressions
//! and statements of the generated source.

use mln_ffi_model::schema::{Field, IdWidth, Phases, Prim, TypeKind, TypeRef};

use super::code::Body;
use super::{Emitter, names};
use crate::emit::c_abi::{self, CType, Place};

/// A Go expression that converts a value, and whether it returns an error
/// beside it, as `(value, error)`.
#[derive(Clone, Debug)]
pub(crate) struct Conv {
    pub(crate) expr: String,
    pub(crate) fails: bool,
}

impl Conv {
    pub(crate) fn ok(expr: impl Into<String>) -> Self {
        Self { expr: expr.into(), fails: false }
    }

    pub(crate) fn fallible(expr: impl Into<String>) -> Self {
        Self { expr: expr.into(), fails: true }
    }
}

/// A C value that Go code reads: an expression of the value, or of a
/// pointer to it.
#[derive(Clone, Debug)]
pub(crate) struct CValue {
    pub(crate) expr: String,
    pub(crate) pointer: bool,
}

impl CValue {
    pub(crate) fn value(expr: impl Into<String>) -> Self {
        Self { expr: expr.into(), pointer: false }
    }

    pub(crate) fn pointer(expr: impl Into<String>) -> Self {
        Self { expr: expr.into(), pointer: true }
    }

    /// The value itself.
    pub(crate) fn get(&self) -> String {
        if self.pointer { format!("*{}", self.expr) } else { self.expr.clone() }
    }

    /// A pointer to the value.
    pub(crate) fn addr(&self) -> String {
        if self.pointer { self.expr.clone() } else { format!("&{}", self.expr) }
    }
}

/// A C type as cgo names it in Go.
pub(crate) fn ctype(ty: &CType) -> String {
    match ty {
        CType::Scalar(c, _) => format!("C.{c}"),
        CType::Named(name) => format!("C.{name}"),
        CType::Array { of, len } => format!("[C.{len}]{}", ctype(of)),
        CType::Void => "unsafe.Pointer".to_owned(),
        CType::Pointer { to, .. } => match &**to {
            CType::Void => "unsafe.Pointer".to_owned(),
            to => format!("*{}", ctype(to)),
        },
    }
}

/// A primitive's Go type.
pub(crate) fn prim(prim: Prim) -> &'static str {
    match prim {
        Prim::Bool => "bool",
        Prim::U8 => "uint8",
        Prim::U16 => "uint16",
        Prim::U32 => "uint32",
        Prim::U64 => "uint64",
        Prim::I8 => "int8",
        Prim::I16 => "int16",
        Prim::I32 => "int32",
        Prim::I64 => "int64",
        Prim::F32 => "float32",
        Prim::F64 => "float64",
        Prim::Usize => "uint",
    }
}

/// Adds the statements that set `target` to `conv`'s value, and return
/// with `fail` when it fails, which needs `err` declared.
pub(crate) fn assign(body: &mut Body, target: &str, conv: &Conv, fail: &str) {
    if conv.fails {
        body.open(format!("if {target}, err = {}; err != nil {{", conv.expr));
        body.line(fail);
        body.end();
    } else {
        body.line(format!("{target} = {}", conv.expr));
    }
}

impl Emitter<'_, '_> {
    /// The kind of the type that `ty` names, when it names one.
    pub(crate) fn kind(&self, ty: &TypeRef) -> Option<&TypeKind> {
        match ty {
            TypeRef::Ref(id) => self.model.ty(id).ok().map(|def| &def.kind),
            _ => None,
        }
    }

    pub(crate) fn is_object(&self, ty: &TypeRef) -> bool {
        matches!(self.kind(ty), Some(TypeKind::Object { .. }))
    }

    pub(crate) fn is_registration(&self, ty: &TypeRef) -> bool {
        matches!(self.kind(ty), Some(TypeKind::Registration { .. }))
    }

    /// Whether the Go form of an optional `inner` holds none itself: nil,
    /// or 0 for a platform object's integer.
    pub(crate) fn none_in_value(&self, inner: &TypeRef) -> bool {
        match inner {
            TypeRef::Json
            | TypeRef::Bytes
            | TypeRef::List(_)
            | TypeRef::NativePointer
            | TypeRef::NativeId(_)
            | TypeRef::WebObject
            | TypeRef::ErrorKind
            | TypeRef::Wake => true,
            TypeRef::Ref(_) => {
                self.is_object(inner)
                    || self.kind(inner).is_some_and(TypeKind::is_platform_newtype)
                    || matches!(self.kind(inner), Some(TypeKind::Union { .. }))
            }
            _ => false,
        }
    }

    /// The Go type of a value of `ty`.
    pub(crate) fn go_type(&self, ty: &TypeRef) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(value) => prim(*value).to_owned(),
            TypeRef::String => "string".to_owned(),
            TypeRef::Json => "json.RawMessage".to_owned(),
            TypeRef::Bytes => "[]byte".to_owned(),
            TypeRef::List(item) => format!("[]{}", self.go_type(item)?),
            TypeRef::Optional(inner) if self.none_in_value(inner) => self.go_type(inner)?,
            TypeRef::Optional(inner) => format!("*{}", self.go_type(inner)?),
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                match def.kind {
                    TypeKind::Object { .. } => format!("*{}", names::pascal(id)),
                    TypeKind::Callback { .. } => {
                        return Err(format!("`{id}` is a callback, which only its registration holds"));
                    }
                    _ => names::pascal(id),
                }
            }
            TypeRef::NativePointer => "unsafe.Pointer".to_owned(),
            TypeRef::NativeId(IdWidth::U32) => "uint32".to_owned(),
            TypeRef::NativeId(IdWidth::U64) => "uint64".to_owned(),
            TypeRef::WebObject => "WebObject".to_owned(),
            TypeRef::ErrorKind => "error".to_owned(),
            TypeRef::Wake => "chan<- struct{}".to_owned(),
            TypeRef::Completion(_) => return Err("a completion is no value".to_owned()),
            TypeRef::Started(object) => format!("*Started[{}]", self.go_type(object)?),
        })
    }

    /// The zero value of a value of `ty`'s Go type.
    pub(crate) fn zero(&self, ty: &TypeRef) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(Prim::Bool) => "false".to_owned(),
            TypeRef::Prim(_) | TypeRef::NativeId(_) | TypeRef::WebObject => "0".to_owned(),
            TypeRef::String => "\"\"".to_owned(),
            TypeRef::Optional(inner) if !self.none_in_value(inner) => "nil".to_owned(),
            TypeRef::Optional(inner) => self.zero(inner)?,
            TypeRef::Ref(id) => match self.model.ty(id)?.kind {
                TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Registration { .. } => {
                    format!("{}{{}}", names::pascal(id))
                }
                TypeKind::Enum { .. } | TypeKind::Flags { .. } | TypeKind::Newtype { .. } => "0".to_owned(),
                _ => "nil".to_owned(),
            },
            _ => "nil".to_owned(),
        })
    }

    /// Whether a value of `ty`'s items cross as numbers, which the runtime
    /// converts without a function of their own.
    pub(crate) fn numeric(&self, ty: &TypeRef) -> bool {
        match ty {
            TypeRef::Prim(Prim::Bool) => false,
            TypeRef::Prim(_) | TypeRef::NativeId(_) | TypeRef::WebObject => true,
            TypeRef::Ref(_) => {
                matches!(self.kind(ty), Some(TypeKind::Enum { .. } | TypeKind::Flags { .. }))
                    || matches!(self.kind(ty), Some(TypeKind::Newtype { inner }) if self.numeric(inner))
            }
            _ => false,
        }
    }

    /// Whether converting a Go value of `ty` to C can fail: a union that is
    /// nil, a list longer than its capacity, or a registration without its
    /// callback.
    pub(crate) fn encode_fails(&self, ty: &TypeRef) -> bool {
        fn walk(emitter: &Emitter<'_, '_>, ty: &TypeRef, seen: &mut Vec<String>) -> bool {
            match ty {
                TypeRef::List(inner) | TypeRef::Optional(inner) => walk(emitter, inner, seen),
                TypeRef::Ref(id) if !seen.contains(id) => {
                    seen.push(id.clone());
                    match emitter.model.ty(id).map(|def| &def.kind) {
                        Ok(TypeKind::Union { .. } | TypeKind::Registration { .. }) => true,
                        Ok(TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. }) => {
                            fields.iter().any(|field| field.capacity.is_some() || walk(emitter, &field.ty, seen))
                        }
                        _ => false,
                    }
                }
                _ => false,
            }
        }
        walk(self, ty, &mut Vec::new())
    }

    /// Whether decoding a C value of `ty` can fail: a union may be of a
    /// kind that this binding doesn't know, of a newer library's.
    pub(crate) fn decode_fails(&self, ty: &TypeRef) -> bool {
        fn walk(emitter: &Emitter<'_, '_>, ty: &TypeRef, seen: &mut Vec<String>) -> bool {
            match ty {
                TypeRef::List(inner) | TypeRef::Optional(inner) | TypeRef::Completion(Some(inner)) => {
                    walk(emitter, inner, seen)
                }
                TypeRef::Ref(id) if !seen.contains(id) => {
                    seen.push(id.clone());
                    match emitter.model.ty(id).map(|def| &def.kind) {
                        Ok(TypeKind::Union { .. }) => true,
                        Ok(TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. }) => {
                            fields.iter().any(|field| walk(emitter, &field.ty, seen))
                        }
                        _ => false,
                    }
                }
                _ => false,
            }
        }
        walk(self, ty, &mut Vec::new())
    }

    /// The C value of `value`, a Go value of `ty` that is one C member in a
    /// struct, with arena `a` for what it points to.
    pub(crate) fn encode(&self, ty: &TypeRef, value: &str) -> Result<Conv, String> {
        Ok(match ty {
            TypeRef::Prim(_) | TypeRef::NativeId(_) => {
                Conv::ok(format!("{}({value})", ctype(&c_abi::value(self.model, ty, Place::Field)?)))
            }
            TypeRef::String => Conv::ok(format!("a.view({value})")),
            TypeRef::Json => Conv::ok(format!("a.json({value})")),
            TypeRef::NativePointer => Conv::ok(value),
            TypeRef::WebObject => Conv::ok(format!("C.mln_web_object({value})")),
            TypeRef::ErrorKind => Conv::ok(format!("statusOf({value})")),
            TypeRef::Optional(inner) if self.none_in_value(inner) && !self.is_registration(inner) => match &**inner {
                TypeRef::Ref(_) if matches!(self.kind(inner), Some(TypeKind::Union { .. })) => {
                    return Err("an optional union without a bit has no C form".to_owned());
                }
                inner => self.encode(inner, value)?,
            },
            TypeRef::Optional(inner) if matches!(**inner, TypeRef::String) => {
                Conv::ok(format!("a.optionalView({value})"))
            }
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                let c_name = &def.c.name;
                match &def.kind {
                    TypeKind::Enum { .. } | TypeKind::Flags { .. } | TypeKind::Newtype { .. } => {
                        Conv::ok(format!("C.{c_name}({value})"))
                    }
                    TypeKind::Object { .. } => Conv::ok(format!("{value}.raw()")),
                    TypeKind::Record { .. } | TypeKind::Options { .. } => {
                        let expr = format!("{}.toC(a)", value.strip_prefix('*').unwrap_or(value));
                        if self.encode_fails(ty) { Conv::fallible(expr) } else { Conv::ok(expr) }
                    }
                    TypeKind::Union { .. } => {
                        Conv::fallible(format!("{}ToC({value}, a)", names::unexported(&names::pascal(id))))
                    }
                    TypeKind::Registration { .. } => {
                        Conv::fallible(format!("{}.toC(a)", value.strip_prefix('*').unwrap_or(value)))
                    }
                    TypeKind::Callback { .. } => return Err(format!("the Go emitter converts no `{id}` in place")),
                }
            }
            other => return Err(format!("the Go emitter has no single C member for {other:?}")),
        })
    }

    /// The function that converts a Go item of `ty` to its C form, as a
    /// list's conversion takes it: `func(item T) R`, or `(R, error)`.
    pub(crate) fn item_to_c(&self, ty: &TypeRef) -> Result<Conv, String> {
        let conv = self.encode(ty, "item")?;
        let c_item = ctype(&c_abi::value(self.model, ty, Place::Field)?);
        let go_item = self.go_type(ty)?;
        Ok(if conv.fails {
            Conv::fallible(format!("func(item {go_item}) ({c_item}, error) {{\n\treturn {}\n}}", conv.expr))
        } else {
            Conv::ok(format!("func(item {go_item}) {c_item} {{\n\treturn {}\n}}", conv.expr))
        })
    }

    /// Adds the statements that set the C members `pointer` and `count` to
    /// list or bytes `value` of `ty`, in arena `a`.
    pub(crate) fn list_to_c(
        &self,
        body: &mut Body,
        ty: &TypeRef,
        value: &str,
        (pointer, count): (&str, &str),
        fail: &str,
    ) -> Result<(), String> {
        match ty {
            TypeRef::Bytes => body.line(format!("{pointer}, {count} = a.bytes({value})")),
            TypeRef::List(item) if self.numeric(item) => {
                let c_item = ctype(&c_abi::value(self.model, item, Place::Field)?);
                body.line(format!("{pointer}, {count} = cNumbers[{c_item}](a, {value})"));
            }
            TypeRef::List(item) => {
                let conv = self.item_to_c(item)?;
                if conv.fails {
                    body.open(format!(
                        "if {pointer}, {count}, err = cListErr(a, {value}, {}); err != nil {{",
                        conv.expr
                    ));
                    body.line(fail);
                    body.end();
                } else {
                    body.line(format!("{pointer}, {count} = cList(a, {value}, {})", conv.expr));
                }
            }
            other => return Err(format!("{other:?} is no list")),
        }
        Ok(())
    }

    /// The Go value of the C value `raw` of `ty`, as a member of a struct,
    /// whose objects the library lends unless `owned`.
    pub(crate) fn decode(&self, ty: &TypeRef, raw: &CValue, owned: bool) -> Result<Conv, String> {
        let value = raw.get();
        Ok(match ty {
            TypeRef::Prim(prim_ty) => Conv::ok(format!("{}({value})", prim(*prim_ty))),
            TypeRef::NativeId(_) => Conv::ok(format!("{}({value})", self.go_type(ty)?)),
            TypeRef::String => Conv::ok(format!("goString({value})")),
            TypeRef::Json => Conv::ok(format!("goJSON({value})")),
            TypeRef::NativePointer => Conv::ok(value),
            TypeRef::WebObject => Conv::ok(format!("WebObject({value})")),
            TypeRef::ErrorKind => Conv::ok(format!("statusError({value}, \"\")")),
            TypeRef::Optional(inner) if matches!(**inner, TypeRef::String) => {
                Conv::ok(format!("goOptionalString({value})"))
            }
            TypeRef::Optional(inner) if self.none_in_value(inner) => self.decode(inner, raw, owned)?,
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                let name = names::pascal(id);
                match &def.kind {
                    TypeKind::Enum { .. } | TypeKind::Flags { .. } | TypeKind::Newtype { .. } => {
                        Conv::ok(format!("{name}({value})"))
                    }
                    TypeKind::Object { .. } if owned => Conv::ok(format!("new{name}({value})")),
                    TypeKind::Object { .. } => Conv::ok(format!("{}Of({value})", names::unexported(&name))),
                    TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Union { .. } => {
                        let expr = format!("{}FromC({})", names::unexported(&name), raw.addr());
                        if self.decode_fails(ty) { Conv::fallible(expr) } else { Conv::ok(expr) }
                    }
                    _ => return Err(format!("the Go emitter decodes no `{id}`")),
                }
            }
            other => return Err(format!("the Go emitter decodes no {other:?}")),
        })
    }

    /// The function that decodes a C item of `ty` that a pointer points
    /// to, as a list's decoding takes it: `func(raw *R) T`, or `(T,
    /// error)`.
    pub(crate) fn item_from_c(&self, ty: &TypeRef) -> Result<Conv, String> {
        let conv = self.decode(ty, &CValue::pointer("raw"), false)?;
        let c_item = self.c_item(ty)?;
        let go_item = self.go_type(ty)?;
        // A record's or union's decoder is the function itself.
        if let Some(function) = conv.expr.strip_suffix("(raw)")
            && conv.expr.ends_with("FromC(raw)")
        {
            return Ok(Conv { expr: function.to_owned(), fails: conv.fails });
        }
        Ok(if conv.fails {
            Conv::fallible(format!("func(raw *{c_item}) ({go_item}, error) {{\n\treturn {}\n}}", conv.expr))
        } else {
            Conv::ok(format!("func(raw *{c_item}) {go_item} {{\n\treturn {}\n}}", conv.expr))
        })
    }

    /// The C type of an item of `ty` in a list or a completion's value,
    /// where options are their struct.
    pub(crate) fn c_item(&self, ty: &TypeRef) -> Result<String, String> {
        if let TypeRef::Ref(id) = ty
            && let TypeKind::Options { .. } = &self.model.ty(id)?.kind
        {
            return Ok(format!("C.{}", self.model.ty(id)?.c.name));
        }
        Ok(ctype(&c_abi::value(self.model, ty, Place::Field)?))
    }

    /// The statements of a `toC` that set `field`'s members of `raw` from
    /// `value`.
    pub(crate) fn field_to_c(
        &self,
        body: &mut Body,
        owner: &str,
        field: &Field,
        value: &str,
        fail: &str,
    ) -> Result<(), String> {
        let member = format!("raw.{}", names::member(&field.name));
        let c = field.c.as_ref();
        let count = || {
            c.and_then(|c| c.count.as_deref())
                .map(|count| format!("raw.{}", names::member(count)))
                .ok_or_else(|| format!("`{owner}.{}` has no C count", field.name))
        };
        if field.bit.get().is_some() {
            let TypeRef::Optional(inner) = &field.ty else {
                return Err(format!("`{owner}.{}` has a bit but isn't optional", field.name));
            };
            let bit = c
                .and_then(|c| c.bit.as_deref())
                .ok_or_else(|| format!("`{owner}.{}` has a bit but no C name for it", field.name))?;
            body.open(format!("if {value} != nil {{"));
            body.line(format!("raw.fields |= C.{bit}"));
            let inner_value = if self.none_in_value(inner) { value.to_owned() } else { format!("*{value}") };
            match &**inner {
                TypeRef::List(_) | TypeRef::Bytes => {
                    self.list_to_c(body, inner, &inner_value, (&member, &count()?), fail)?;
                }
                inner_ty => assign(body, &member, &self.encode(inner_ty, &inner_value)?, fail),
            }
            body.end();
            return Ok(());
        }
        match &field.ty {
            TypeRef::Wake => body.line(format!("{member} = wakeToC(a, {value})")),
            TypeRef::Optional(inner) if self.is_registration(inner) => {
                let TypeRef::Ref(id) = &**inner else { return Err("a registration that names no type".to_owned()) };
                let c_name = &self.model.ty(id)?.c.name;
                body.open(format!("if {value} != nil {{"));
                body.line(format!("var registration C.{c_name}"));
                assign(body, "registration", &Conv::fallible(format!("{value}.toC(a)")), fail);
                body.line(format!("{member} = cValue(a, registration)"));
                body.end();
            }
            TypeRef::List(item) if field.capacity.is_some() => {
                let count = count()?;
                body.open(format!("if len({value}) > len({member}) {{"));
                let name = names::pascal(&field.name);
                body.line(fail.replace("err", &format!("errCapacity(\"{name}\", len({member}))")));
                body.end();
                let conv = self.encode(item, "item")?;
                body.open(format!("for i, item := range {value} {{"));
                assign(body, &format!("{member}[i]"), &conv, fail);
                body.end();
                body.line(format!("{count} = C.size_t(len({value}))"));
            }
            TypeRef::List(item) => {
                self.list_to_c(body, &field.ty, value, (&member, &count()?), fail)?;
                if let Some(stride) = c.and_then(|c| c.stride.as_deref()) {
                    let c_item = ctype(&c_abi::value(self.model, item, Place::Field)?);
                    body.line(format!("raw.{} = C.uint32_t(sizeOf[{c_item}]())", names::member(stride)));
                }
            }
            TypeRef::Bytes => self.list_to_c(body, &field.ty, value, (&member, &count()?), fail)?,
            TypeRef::Optional(inner) if !self.none_in_value(inner) && !matches!(**inner, TypeRef::String) => {
                return Err(format!("`{owner}.{}`: an optional {inner:?} without a bit has no C form", field.name));
            }
            ty => assign(body, &member, &self.encode(ty, value)?, fail),
        }
        Ok(())
    }

    /// The statements of a `fromC` that set `target` from `field`'s members
    /// of `raw`, a pointer.
    pub(crate) fn field_from_c(
        &self,
        body: &mut Body,
        owner: &str,
        field: &Field,
        target: &str,
        fail: &str,
    ) -> Result<(), String> {
        let member = format!("raw.{}", names::member(&field.name));
        let c = field.c.as_ref();
        let count = || {
            c.and_then(|c| c.count.as_deref())
                .map(|count| format!("raw.{}", names::member(count)))
                .ok_or_else(|| format!("`{owner}.{}` has no C count", field.name))
        };
        if field.bit.get().is_some() {
            let TypeRef::Optional(inner) = &field.ty else {
                return Err(format!("`{owner}.{}` has a bit but isn't optional", field.name));
            };
            let bit = c
                .and_then(|c| c.bit.as_deref())
                .ok_or_else(|| format!("`{owner}.{}` has a bit but no C name for it", field.name))?;
            body.open(format!("if raw.fields&C.{bit} != 0 {{"));
            if self.none_in_value(inner) {
                self.value_from_c(body, inner, &member, count, target, fail)?;
            } else {
                let conv = self.decode(inner, &CValue::value(&member), false)?;
                if conv.fails {
                    body.line(format!("value, err := {}", conv.expr));
                    body.open("if err != nil {");
                    body.line(fail);
                    body.end();
                    body.line(format!("{target} = &value"));
                } else {
                    body.line(format!("{target} = new({})", conv.expr));
                }
            }
            body.end();
            return Ok(());
        }
        if let (TypeRef::List(item), Some(_)) = (&field.ty, &field.capacity) {
            let conv = self.item_from_c(item)?;
            let helper = if conv.fails { "goListOfErr" } else { "goListOf" };
            assign(
                body,
                target,
                &Conv { expr: format!("{helper}(fixed({member}[:], {}), {})", count()?, conv.expr), fails: conv.fails },
                fail,
            );
            return Ok(());
        }
        if let (TypeRef::List(item), Some(stride)) = (&field.ty, c.and_then(|c| c.stride.as_deref())) {
            let conv = self.item_from_c(item)?;
            let helper = if conv.fails { "goListErr" } else { "goList" };
            let stride = format!("uintptr(raw.{})", names::member(stride));
            assign(
                body,
                target,
                &Conv {
                    expr: format!("{helper}(unsafe.Pointer({member}), {}, {stride}, {})", count()?, conv.expr),
                    fails: conv.fails,
                },
                fail,
            );
            return Ok(());
        }
        self.value_from_c(body, &field.ty, &member, count, target, fail)
    }

    /// The statements that set `target` from the members of a value of
    /// `ty`: `member`, and for a list or bytes, `count`'s.
    fn value_from_c(
        &self,
        body: &mut Body,
        ty: &TypeRef,
        member: &str,
        count: impl Fn() -> Result<String, String>,
        target: &str,
        fail: &str,
    ) -> Result<(), String> {
        match ty {
            TypeRef::Bytes => body.line(format!("{target} = goBytes({member}, {})", count()?)),
            TypeRef::List(item) => {
                let conv = self.item_from_c(item)?;
                let c_item = ctype(&c_abi::value(self.model, item, Place::Field)?);
                let helper = if conv.fails { "goListErr" } else { "goList" };
                assign(
                    body,
                    target,
                    &Conv {
                        expr: format!(
                            "{helper}(unsafe.Pointer({member}), {}, sizeOf[{c_item}](), {})",
                            count()?,
                            conv.expr
                        ),
                        fails: conv.fails,
                    },
                    fail,
                );
            }
            TypeRef::Wake => return Err("the Go emitter decodes no wake".to_owned()),
            ty => assign(body, target, &self.decode(ty, &CValue::value(member), false)?, fail),
        }
        Ok(())
    }

    /// The phases of the object that `ty` names, if it names one.
    pub(crate) fn phases(&self, ty: &TypeRef) -> Option<Phases> {
        match self.kind(ty) {
            Some(TypeKind::Object { phases }) => Some(*phases),
            _ => None,
        }
    }
}
