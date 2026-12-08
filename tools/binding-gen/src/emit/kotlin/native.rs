//! Kotlin/Native's Kotlin: `NativeApi`'s `actual`, which calls the C
//! library through cinterop's bindings of the C headers, the codecs between
//! the public values and their C structs, and the C callbacks of the model's
//! callbacks (`Trampolines`), which `staticCFunction` makes.
//!
//! cinterop reads the same headers as jextract does for the JVM, so the
//! emitter never lays out a struct: a struct is cinterop's `CStructVar`,
//! whose members are its properties, a scalar member's value and a struct
//! member's own `CStructVar`. A value in C memory is a variable, `UIntVar`
//! or a struct, which the codecs read and write; a call's memory is its
//! `Call`'s arena, which ends with the call. The C names that the code uses
//! are imported one by one, as ktlint's style has it.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::PathBuf;

use mln_ffi_model::c;
use mln_ffi_model::schema::{Field, Function, IdWidth, Param, Pass, Prim, Role, TypeDef, TypeKind, TypeRef};

use super::c_abi::{self, Answering, CType, Returns, ValueCount};
use super::common::Shape;
use super::{C_PACKAGE, Emitter, HEADER, PACKAGE, PACKAGE_DIR, names, wrap};
use crate::Output;

/// C's own structs that the binding reads or writes, beside the model's.
const C_STRUCTS: &[&str] =
    &["mln_buffer_view", "mln_completion", "mln_completion_result", "mln_diagnostic", "mln_wake"];

impl Emitter<'_, '_> {
    /// The native source set's files.
    pub(super) fn native_files(&self) -> Result<Vec<Output>, String> {
        let dir = PathBuf::from("nativeMain").join(PACKAGE_DIR);
        let mut api =
            String::from("\n/** The library's functions, through cinterop. */\ninternal actual object NativeApi {\n");
        let mut first = true;
        for function in &self.api().functions {
            if self.skipped_functions.contains_key(&function.id) {
                continue;
            }
            if !first {
                api.push('\n');
            }
            first = false;
            api.push_str(&self.native_function(function)?);
        }
        for def in self.single_phase_releases() {
            let release = def.c.release.as_deref().unwrap_or_default();
            let receiver = names::camel(c_abi::receiver(def)?);
            let _ = write!(
                api,
                "\n    actual fun {}({receiver}: {}) {{\n        {receiver}.handle.releaseWith {{ {release}(it.toULong()) }}\n    }}\n",
                Self::release_name(release),
                names::ty(&def.id)
            );
        }
        api.push_str("}\n");
        let mut codecs = String::new();
        for def in &self.api().types {
            if self.skipped_types.contains_key(&def.id) {
                continue;
            }
            codecs.push_str(&self.native_codecs(def)?);
        }
        let trampolines = self.native_trampolines()?;
        let opaque = self.responses();
        Ok(vec![
            Output { path: dir.join("NativeApi.native.kt"), contents: native_file(&api, &opaque) },
            Output { path: dir.join("Codecs.native.kt"), contents: native_file(&codecs, &opaque) },
            Output { path: dir.join("Trampolines.native.kt"), contents: native_file(&trampolines, &opaque) },
        ])
    }

    /// Checks that the native codecs that `function`'s values need exist.
    pub(super) fn native_function_codecs(&self, function: &Function) -> Result<(), String> {
        self.native_function(function)?;
        let mut encoded = BTreeSet::new();
        let mut decoded = BTreeSet::new();
        for param in &function.params {
            self.reach(&param.ty, &mut encoded)?;
        }
        match &function.result {
            Some(TypeRef::Completion(Some(value))) => self.reach(value, &mut decoded)?,
            Some(TypeRef::Completion(None) | TypeRef::Started(_)) | None => {}
            Some(result) => self.reach(result, &mut decoded)?,
        }
        for callback in self.callbacks(function) {
            self.native_trampoline(self.model.ty(&callback)?)?;
            for registration in &self.api().types {
                if let TypeKind::Registration { callback: of, fields, .. } = &registration.kind
                    && *of == callback
                {
                    self.native_registration(registration, of, fields)?;
                }
            }
        }
        for id in &encoded {
            self.native_encoder(self.model.ty(id)?)?;
        }
        for id in &decoded {
            self.native_decoder(self.model.ty(id)?)?;
        }
        Ok(())
    }

    /// The native codecs of `def` that calls need.
    fn native_codecs(&self, def: &TypeDef) -> Result<String, String> {
        let mut out = String::new();
        match &def.kind {
            TypeKind::Enum { .. } => {
                let name = names::ty(&def.id);
                let _ = write!(
                    out,
                    "\ninternal fun decode{name}(raw: UInt): {name} =\n    {name}.entries.firstOrNull {{ it.value == raw }}\n        ?: throw unknownValue(\"{name}\", raw.toLong())\n"
                );
            }
            TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Union { .. } => {
                if self.encoded.contains(&def.id) {
                    out.push_str(&self.native_encoder(def)?);
                }
                if self.decoded.contains(&def.id) {
                    out.push_str(&self.native_decoder(def)?);
                }
            }
            TypeKind::Registration { callback, fields, .. }
                if self.native_trampoline(self.model.ty(callback)?).is_ok() && self.native_registered(def) =>
            {
                out.push_str(&self.native_registration(def, callback, fields)?);
            }
            _ => {}
        }
        Ok(out)
    }

    /// Whether a function that the binding keeps takes registration `def`.
    fn native_registered(&self, def: &TypeDef) -> bool {
        self.api().functions.iter().any(|function| {
            !self.skipped_functions.contains_key(&function.id)
                && self
                    .callbacks(function)
                    .iter()
                    .any(|callback| matches!(&def.kind, TypeKind::Registration { callback: of, .. } if of == callback))
        })
    }

    /// The opaque responses of the synchronous callbacks, which the headers
    /// only declare.
    fn responses(&self) -> BTreeSet<String> {
        self.api()
            .types
            .iter()
            .filter(|def| matches!(def.kind, TypeKind::Callback { synchronous: true, .. }))
            .map(c_abi::response)
            .collect()
    }

    /// Whether C type name `name` is a struct, which cinterop gives as a
    /// `CStructVar`, rather than a scalar's typedef.
    fn c_struct(&self, name: &str) -> bool {
        C_STRUCTS.contains(&name)
            || self.api().types.iter().any(|def| {
                (def.c.name == name
                    && matches!(
                        def.kind,
                        TypeKind::Record { .. }
                            | TypeKind::Options { .. }
                            | TypeKind::Union { .. }
                            | TypeKind::Registration { .. }
                    ))
                    || def.c.list.as_deref() == Some(name)
            })
    }

    /// The Kotlin type of a C value of `ty`, as cinterop gives a callback's
    /// parameter: a struct by value is a `CValue`, and a pointer a nullable
    /// `CPointer` of its variable.
    fn kn_type(&self, ty: &CType) -> String {
        match ty {
            CType::Scalar(c, _) => scalar_kotlin(c).to_owned(),
            CType::Named(name) if self.c_struct(name) => format!("CValue<{name}>"),
            CType::Named(name) => name.clone(),
            CType::Pointer { to, .. } => match &**to {
                CType::Void => "COpaquePointer?".to_owned(),
                to => format!("CPointer<{}>?", self.kn_var(to)),
            },
            CType::Void => "Unit".to_owned(),
            CType::Array { of, .. } => format!("CPointer<{}>", self.kn_var(of)),
        }
    }

    /// The variable of a C value of `ty`, which a pointer points at.
    fn kn_var(&self, ty: &CType) -> String {
        match ty {
            CType::Scalar(c, _) => format!("{}Var", scalar_kotlin(c)),
            // A struct, or the opaque struct of a response.
            CType::Named(name) if self.c_struct(name) || self.responses().contains(name) => name.clone(),
            CType::Named(name) => format!("{name}Var"),
            CType::Pointer { .. } => "COpaquePointerVar".to_owned(),
            CType::Void => "CPointed".to_owned(),
            CType::Array { of, .. } => self.kn_var(of),
        }
    }

    /// Whether a value of `ty` is a struct in C, which a struct holds by
    /// value.
    fn kn_is_struct(&self, ty: &TypeRef) -> Result<bool, String> {
        Ok(match ty {
            TypeRef::String | TypeRef::Json | TypeRef::Wake => true,
            TypeRef::Ref(id) => {
                matches!(
                    self.model.ty(id)?.kind,
                    TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Union { .. }
                )
            }
            _ => false,
        })
    }

    /// The variable of a C value of `ty` in a struct or an array: a
    /// scalar's `Var`, or the struct.
    fn kn_slot(&self, ty: &TypeRef) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(prim) => format!("{}Var", prim_kotlin(*prim)),
            TypeRef::String | TypeRef::Json => "mln_buffer_view".to_owned(),
            TypeRef::NativePointer => "COpaquePointerVar".to_owned(),
            TypeRef::NativeId(IdWidth::U32) | TypeRef::WebObject => "UIntVar".to_owned(),
            TypeRef::NativeId(IdWidth::U64) => "ULongVar".to_owned(),
            TypeRef::ErrorKind => "IntVar".to_owned(),
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                match &def.kind {
                    TypeKind::Object { .. } => "ULongVar".to_owned(),
                    TypeKind::Enum { .. } => "UIntVar".to_owned(),
                    TypeKind::Flags { repr, .. } => if repr.bits() == 64 { "ULongVar" } else { "UIntVar" }.to_owned(),
                    TypeKind::Newtype { inner } => self.kn_slot(inner)?,
                    TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Union { .. } => def.c.name.clone(),
                    _ => return Err(format!("no C variable of a `{id}`")),
                }
            }
            other => return Err(format!("no C variable of a {other:?}")),
        })
    }

    /// The C value of scalar `value` of `ty`, as cinterop takes it.
    fn kn_c_value(&self, ty: &TypeRef, value: &str) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(_) | TypeRef::NativeId(_) => value.to_owned(),
            TypeRef::WebObject => format!("webObjectId({value})"),
            TypeRef::NativePointer => format!("{value}.toCPointer<CPointed>()"),
            TypeRef::ErrorKind => format!("statusOf({value})"),
            TypeRef::Ref(id) => match &self.model.ty(id)?.kind {
                TypeKind::Object { .. } => format!("handle({value}.handle)"),
                TypeKind::Enum { .. } => format!("{value}.value"),
                TypeKind::Flags { .. } => format!("{value}.bits"),
                TypeKind::Newtype { inner } => self.kn_c_value(inner, &format!("{value}.value"))?,
                _ => return Err(format!("`{id}` is no scalar")),
            },
            other => return Err(format!("{other:?} is no scalar")),
        })
    }

    /// The Kotlin value of scalar C value `raw` of `ty`; an object's is
    /// lent unless `owned`.
    fn kn_kotlin_value(&self, ty: &TypeRef, raw: &str, owned: bool) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(_) | TypeRef::NativeId(_) => raw.to_owned(),
            TypeRef::WebObject => format!("webObjectOf({raw})"),
            TypeRef::NativePointer => format!("{raw}.toLong()"),
            TypeRef::ErrorKind => format!("(kindOf({raw}) ?: ErrorKind.FAILED)"),
            TypeRef::Ref(id) => {
                let name = names::ty(id);
                match &self.model.ty(id)?.kind {
                    TypeKind::Object { .. } => {
                        let how = if owned { "own" } else { "lent" };
                        format!("Objects.{how}({raw}.toLong()) {{ {name}(it) }}")
                    }
                    TypeKind::Enum { .. } => format!("decode{name}({raw})"),
                    TypeKind::Flags { .. } => format!("{name}({raw})"),
                    TypeKind::Newtype { inner } => format!("{name}({})", self.kn_kotlin_value(inner, raw, owned)?),
                    _ => return Err(format!("`{id}` is no scalar")),
                }
            }
            other => return Err(format!("{other:?} is no scalar")),
        })
    }

    /// The Kotlin value of the struct of `ty` in variable `var`.
    fn kn_read_struct(&self, ty: &TypeRef, var: &str) -> Result<String, String> {
        Ok(match ty {
            TypeRef::String => format!("readText({var})"),
            TypeRef::Json => format!("readJson({var})"),
            TypeRef::Ref(id) => {
                if !self.decoded.contains(id) {
                    return Err(format!("no decoding of `{id}`"));
                }
                format!("decode{}({var})", names::ty(id))
            }
            other => return Err(format!("no decoding of a {other:?}")),
        })
    }

    /// The statement that writes `value` of `ty` to the struct in variable
    /// `var`, in `Call`'s scope.
    fn kn_write_struct(ty: &TypeRef, var: &str, value: &str) -> Result<String, String> {
        Ok(match ty {
            TypeRef::String => format!("writeText({var}, {value})"),
            TypeRef::Json => format!("writeJson({var}, {value})"),
            TypeRef::Wake => format!("writeWake({var}, {value})"),
            TypeRef::Ref(id) => format!("encode{}({var}, {value})", names::ty(id)),
            other => return Err(format!("no encoding of a {other:?}")),
        })
    }

    /// The Kotlin value of an item of `ty` in variable `slot`.
    fn kn_read_slot(&self, ty: &TypeRef, slot: &str) -> Result<String, String> {
        if self.kn_is_struct(ty)? {
            return self.kn_read_struct(ty, slot);
        }
        self.kn_kotlin_value(ty, &format!("{slot}.value"), false)
    }

    /// The statement that writes `value` of `ty` to variable `slot`.
    fn kn_write_slot(&self, ty: &TypeRef, slot: &str, value: &str) -> Result<String, String> {
        if self.kn_is_struct(ty)? {
            return Self::kn_write_struct(ty, slot, value);
        }
        Ok(format!("{slot}.value = {}", self.kn_c_value(ty, value)?))
    }

    /// The lambda that writes each item of `ty` to its slot of an array.
    fn kn_slot_writer(&self, ty: &TypeRef) -> Result<String, String> {
        Ok(format!("{{ slot: {}, item -> {} }}", self.kn_slot(ty)?, self.kn_write_slot(ty, "slot", "item")?))
    }

    /// The encoder of `def`: `encode<Name>`, which writes a value to its
    /// struct, and `new<Name>`, which allocates one in the call's memory.
    fn native_encoder(&self, def: &TypeDef) -> Result<String, String> {
        let name = names::ty(&def.id);
        let s = &def.c.name;
        let mut body = Vec::new();
        match &def.kind {
            TypeKind::Record { sized, fields } | TypeKind::Options { sized, fields } => {
                if *sized {
                    body.push(format!("segment.size = sizeOf<{s}>().toUInt()"));
                }
                let masked = def.c.fields.is_some();
                if masked {
                    body.push("var mask = 0u".to_owned());
                }
                for field in fields {
                    body.extend(self.kn_write_field(def, field, &format!("value.{}", names::camel(&field.name)))?);
                }
                if masked {
                    body.push("segment.fields = mask".to_owned());
                }
            }
            TypeKind::Union { sized, variants, .. } => {
                if *sized {
                    body.push(format!("segment.size = sizeOf<{s}>().toUInt()"));
                }
                let mut arms = Vec::new();
                for variant in variants {
                    let variant_name = names::pascal(&variant.name);
                    let mut statements = vec![format!("segment.kind = {}u", variant.value)];
                    if let Some(payload) = &variant.payload {
                        if def.c.data.is_none() {
                            return Err(format!("`{}` has no data", def.id));
                        }
                        statements.push(self.kn_write_member("segment.data", &variant.name, payload, "value.value")?);
                    }
                    let statements = statements.join("\n            ");
                    arms.push(format!("        is {name}.{variant_name} -> {{\n            {statements}\n        }}"));
                }
                body.push(format!("when (value) {{\n{}\n    }}", arms.join("\n")));
            }
            _ => return Err(format!("`{}` has no encoder", def.id)),
        }
        Ok(format!(
            "\ninternal fun Call.encode{name}(\n    segment: {s},\n    value: {name},\n) {{\n    {}\n}}\n\ninternal fun Call.new{name}(value: {name}): {s} = arena.alloc<{s}>().also {{ encode{name}(it, value) }}\n",
            body.join("\n    ")
        ))
    }

    /// The statement that writes `value` of `ty` to member `member` of the
    /// struct in variable `segment`.
    fn kn_write_member(&self, segment: &str, member: &str, ty: &TypeRef, value: &str) -> Result<String, String> {
        let member = &names::member(member);
        if self.kn_is_struct(ty)? {
            return Self::kn_write_struct(ty, &format!("{segment}.{member}"), value);
        }
        if let TypeRef::Ref(id) = ty
            && let TypeKind::Registration { .. } = &self.model.ty(id)?.kind
        {
            return Ok(format!("{segment}.{member} = new{}({value}).ptr", names::ty(id)));
        }
        Ok(format!("{segment}.{member} = {}", self.kn_c_value(ty, value)?))
    }

    /// The statements that write field `field` of `def` from `value`.
    fn kn_write_field(&self, def: &TypeDef, field: &Field, value: &str) -> Result<Vec<String>, String> {
        let member = &names::member(&field.name);
        let count = field.c.as_ref().and_then(|c| c.count.as_deref());
        let (inner, optional) = match &field.ty {
            TypeRef::Optional(inner) => (&**inner, true),
            ty => (ty, false),
        };
        let bit = field.bit.get();
        // An optional's value, which a bit marks or a value that holds none
        // holds itself.
        let present = |statements: Vec<String>| -> Vec<String> {
            if !optional {
                return statements;
            }
            let mut block = vec![format!("{value}?.let {{ value ->")];
            block.extend(statements.iter().map(|line| format!("    {line}")));
            if let Some(bit) = bit {
                block.push(format!("    mask = mask or (1u shl {bit})"));
            }
            block.push("}".to_owned());
            block
        };
        let item_value = if optional { "value".to_owned() } else { value.to_owned() };
        if optional && bit.is_none() && *inner == TypeRef::Json {
            return Ok(vec![format!("writeJson(segment.{member}, {value})")]);
        }
        let statements = match inner {
            TypeRef::List(item) => {
                let count = count.ok_or_else(|| format!("the list `{}` has no C count", field.name))?;
                let writer = self.kn_slot_writer(item)?;
                let mut statements = if let Some(capacity) = &field.capacity {
                    let len = self.model.constant(capacity).ok_or_else(|| format!("no constant `{capacity}`"))?;
                    vec![format!("writeArray(segment.{member}, {item_value}, {}) {writer}", len.value)]
                } else {
                    vec![format!("segment.{member} = array({item_value}) {writer}")]
                };
                statements.push(format!("segment.{count} = {item_value}.size.toULong()"));
                if let Some(stride) = field.c.as_ref().and_then(|c| c.stride.as_deref()) {
                    statements.push(format!("segment.{stride} = sizeOf<{}>().toUInt()", self.kn_slot(item)?));
                }
                statements
            }
            TypeRef::Bytes => {
                let count = count.ok_or_else(|| format!("the bytes `{}` have no C count", field.name))?;
                vec![
                    format!("segment.{member} = bytes({item_value})"),
                    format!("segment.{count} = {item_value}.size.toULong()"),
                ]
            }
            ty => {
                if optional && bit.is_none() && *ty == TypeRef::ErrorKind {
                    return Ok(vec![format!("segment.{member} = statusOf({value})")]);
                }
                if optional && bit.is_none() && !c_abi::holds_none(self.model, ty)? {
                    if let TypeRef::Ref(id) = ty
                        && matches!(self.model.ty(id)?.kind, TypeKind::Registration { .. })
                    {
                        return Ok(vec![format!("segment.{member} = {value}?.let {{ new{}(it).ptr }}", names::ty(id))]);
                    }
                    return Err(format!("`{}.{}` is optional without a bit", def.id, field.name));
                }
                vec![self.kn_write_member("segment", &field.name, ty, &item_value)?]
            }
        };
        Ok(present(statements))
    }

    /// The decoder of `def`, `decode<Name>`, which reads a value from its
    /// struct.
    fn native_decoder(&self, def: &TypeDef) -> Result<String, String> {
        let name = names::ty(&def.id);
        let s = &def.c.name;
        let body = match &def.kind {
            TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
                let mut lines = Vec::new();
                if def.c.fields.is_some() {
                    lines.push("val mask = segment.fields".to_owned());
                }
                let mut args = Vec::new();
                for field in fields {
                    args.push(format!("{} = {}", names::camel(&field.name), self.kn_read_field(def, field)?));
                }
                if fields.is_empty() {
                    lines.push(format!("return {name}"));
                } else {
                    lines.push(wrap(&format!("return {name}("), &args, ")", 4));
                }
                lines.join("\n    ")
            }
            TypeKind::Union { variants, .. } => {
                let mut arms = Vec::new();
                for variant in variants {
                    let variant_name = names::pascal(&variant.name);
                    let value = match &variant.payload {
                        Some(payload) => {
                            if def.c.data.is_none() {
                                return Err(format!("`{}` has no data", def.id));
                            }
                            let read = self.kn_read_member("segment.data", &variant.name, payload)?;
                            format!("{name}.{variant_name}({read})")
                        }
                        None => format!("{name}.{variant_name}"),
                    };
                    arms.push(format!("        {}u -> {value}", variant.value));
                }
                format!(
                    "return when (val kind = segment.kind) {{\n{}\n        else -> throw unknownValue(\"{name}\", kind.toLong())\n    }}",
                    arms.join("\n")
                )
            }
            _ => return Err(format!("`{}` has no decoder", def.id)),
        };
        Ok(format!("\ninternal fun decode{name}(segment: {s}): {name} {{\n    {body}\n}}\n"))
    }

    /// The Kotlin value of member `member` of type `ty` of the struct in
    /// variable `segment`.
    fn kn_read_member(&self, segment: &str, member: &str, ty: &TypeRef) -> Result<String, String> {
        let member = &names::member(member);
        if self.kn_is_struct(ty)? {
            return self.kn_read_struct(ty, &format!("{segment}.{member}"));
        }
        self.kn_kotlin_value(ty, &format!("{segment}.{member}"), false)
    }

    /// The Kotlin value of field `field` of `def` in variable `segment`.
    fn kn_read_field(&self, def: &TypeDef, field: &Field) -> Result<String, String> {
        let member = &names::member(&field.name);
        let count = field.c.as_ref().and_then(|c| c.count.as_deref());
        let stride = field.c.as_ref().and_then(|c| c.stride.as_deref());
        let (inner, optional) = match &field.ty {
            TypeRef::Optional(inner) => (&**inner, true),
            ty => (ty, false),
        };
        let value = match inner {
            TypeRef::List(item) => {
                let count = count.ok_or_else(|| format!("the list `{}` has no C count", field.name))?;
                let slot = self.kn_slot(item)?;
                let read = self.kn_read_slot(item, "it")?;
                let step = match stride {
                    Some(stride) => format!(", segment.{stride}.toLong()"),
                    None => String::new(),
                };
                format!("readList<{slot}>(segment.{member}, segment.{count}{step}).map {{ {read} }}")
            }
            TypeRef::Bytes => {
                let count = count.ok_or_else(|| format!("the bytes `{}` have no C count", field.name))?;
                format!("readBytes(segment.{member}, segment.{count})")
            }
            TypeRef::Json if optional => format!("readJson(segment.{member})"),
            TypeRef::Wake => return Err(format!("`{}` holds a wake, which the binding doesn't decode", def.id)),
            ty => self.kn_read_member("segment", &field.name, ty)?,
        };
        if !optional || *inner == TypeRef::Json {
            return Ok(value);
        }
        if let Some(bit) = field.bit.get() {
            return Ok(format!("if ((mask and (1u shl {bit})) != 0u) {value} else null"));
        }
        // A value that holds none itself.
        Ok(match inner {
            TypeRef::String => format!("readTextOrNull(segment.{member})"),
            // Success, which no error is.
            TypeRef::ErrorKind => format!("kindOf(segment.{member})"),
            TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Object { .. }) => {
                format!(
                    "segment.{member}.takeIf {{ it != 0uL }}?.let {{ raw -> Objects.lent(raw.toLong()) {{ {}(it) }} }}",
                    names::ty(id)
                )
            }
            TypeRef::NativePointer => format!("segment.{member}.toLong().takeIf {{ it != 0L }}"),
            TypeRef::NativeId(_) => format!("segment.{member}.takeIf {{ it.toLong() != 0L }}"),
            TypeRef::WebObject => format!("segment.{member}.takeIf {{ it != 0u }}?.let {{ webObjectOf(it) }}"),
            TypeRef::Ref(id) if self.model.ty(id)?.kind.is_platform_newtype() => {
                let TypeKind::Newtype { inner: raw } = &self.model.ty(id)?.kind else {
                    return Err(format!("`{id}` is no newtype"));
                };
                let read = self.kn_kotlin_value(raw, &format!("segment.{member}"), false)?;
                format!("{read}.takeIf {{ it.toLong() != 0L }}?.let {{ {}(it) }}", names::ty(id))
            }
            _ => return Err(format!("`{}.{}` is optional without a bit", def.id, field.name)),
        })
    }

    /// The registration encoder of `def`, `new<Name>`, which registers its
    /// target, a callback or a stream's sink, with the callback's C
    /// callback.
    fn native_registration(&self, def: &TypeDef, callback: &str, fields: &[Field]) -> Result<String, String> {
        let name = names::ty(&def.id);
        let s = &def.c.name;
        let callback_def = self.model.ty(callback)?;
        let TypeKind::Callback { synchronous, .. } = &callback_def.kind else {
            return Err(format!("`{callback}` is no callback"));
        };
        let mut params = vec!["target: Any".to_owned()];
        let mut body = vec![
            format!("val segment = arena.alloc<{s}>()"),
            format!("segment.size = sizeOf<{s}>().toUInt()"),
            format!("segment.callback = Trampolines.{}", trampoline_name(callback)),
            "segment.user_data = userData(target)".to_owned(),
            "segment.release_user_data = UserData.release".to_owned(),
        ];
        if !synchronous {
            body.push("segment.queue = 0uL".to_owned());
        }
        if fields.iter().any(|field| field.bit.get().is_some()) {
            return Err(format!("`{}` has a field with a bit", def.id));
        }
        for field in fields {
            let field_name = names::camel(&field.name);
            params.push(format!("{field_name}: {}", self.kt(&field.ty)?));
            body.extend(self.kn_write_field(def, field, &field_name)?);
        }
        Ok(format!(
            "\ninternal fun Call.new{name}(\n    {},\n): {s} {{\n    {}\n    return segment\n}}\n",
            params.join(",\n    "),
            body.join("\n    ")
        ))
    }

    /// The C callbacks of the callbacks that kept functions register.
    fn native_trampolines(&self) -> Result<String, String> {
        let mut out = String::from(
            "\n/** The C callbacks of the model's callbacks, which call their targets. */\ninternal object Trampolines {\n",
        );
        let mut first = true;
        for def in &self.api().types {
            if !matches!(def.kind, TypeKind::Callback { .. }) || self.skipped_types.contains_key(&def.id) {
                continue;
            }
            let used = self.api().types.iter().any(|registration| {
                matches!(&registration.kind, TypeKind::Registration { callback, .. } if *callback == def.id)
                    && self.native_registered(registration)
            });
            if !used {
                continue;
            }
            if !first {
                out.push('\n');
            }
            first = false;
            out.push_str(&self.native_trampoline(def)?);
        }
        out.push_str("}\n");
        Ok(out)
    }

    /// The C callback of callback `def`, a static C function.
    fn native_trampoline(&self, def: &TypeDef) -> Result<String, String> {
        let TypeKind::Callback { method, params, returns, synchronous, stream, .. } = &def.kind else {
            return Err(format!("`{}` is no callback", def.id));
        };
        let members = c_abi::callback_params(self.model, params)?;
        let out_member = c_abi::callback_out(self.model, def)?;
        let mut lambda_params: Vec<String> = members
            .iter()
            .map(|member| {
                let name = names::camel(&member.name).replace('`', "");
                let name = if name == "userData" { name } else { format!("c{}", names::pascal(&name)) };
                format!("{name}: {}", self.kn_type(&member.ty))
            })
            .collect();
        if let Some(out) = &out_member {
            lambda_params.push(format!("{}: {}", names::camel(&out.name), self.kn_type(&out.ty)));
        }
        // Each parameter's Kotlin value.
        let mut values = Vec::new();
        for param in params {
            let member = members
                .iter()
                .find(|member| member.name == param.name)
                .ok_or_else(|| format!("`{}` has no C parameter `{}`", def.id, param.name))?;
            values.push((param.name.clone(), self.kn_callback_param(param, &member.ty)?));
        }
        let body = if *synchronous {
            let target = names::ty(&def.id);
            let args: Vec<String> = values.iter().map(|(_, value)| value.clone()).collect();
            let invoke = format!("target.{}({})", names::camel(method), args.join(", "));
            match (returns, &out_member) {
                (None, _) => format!("callVoid<{target}>(userData) {{ target -> {invoke} }}"),
                (Some(returns), Some(out)) if out.name == "out_result" => {
                    if self.kn_is_struct(returns)? {
                        return Err(format!("`{}` returns a struct", def.id));
                    }
                    let write = format!("outResult!!.pointed.value = {}", self.kn_c_value(returns, "result")?);
                    format!(
                        "answer<{target}>(userData) {{ target ->\n                val result = {invoke}\n                {write}\n                0\n            }}"
                    )
                }
                (Some(returns), Some(_)) => {
                    let (function, signature, answering) = c_abi::response_function(self.model, def)?;
                    let answer = match (answering, returns) {
                        (Answering::Push, TypeRef::List(item)) => {
                            let TypeRef::Ref(id) = &**item else {
                                return Err(format!("`{}` answers with items that the binding can't encode", def.id));
                            };
                            if !self.encoded.contains(id) {
                                return Err(format!("`{}` answers with items that the binding can't encode", def.id));
                            }
                            format!(
                                "call {{ scope ->\n                    for (item in result) {{\n                        val status = {function}(outResponse, scope.new{}(item).ptr, scope.diagnostic)\n                        if (status != 0) return@answer status\n                    }}\n                    0\n                }}",
                                names::ty(id)
                            )
                        }
                        (Answering::Set, value) => {
                            let ctype = signature
                                .params
                                .iter()
                                .find(|member| member.name == "value")
                                .map(|member| member.ty.clone())
                                .ok_or_else(|| format!("`{function}` takes no value"))?;
                            let arg = self.kn_param_value(value, "result", "scope", &ctype)?;
                            format!("call {{ scope -> {function}(outResponse, {arg}, scope.diagnostic) }}")
                        }
                        _ => return Err(format!("`{}` answers in a way that the binding doesn't", def.id)),
                    };
                    format!(
                        "answer<{target}>(userData) {{ target ->\n                val result = {invoke}\n                {answer}\n            }}"
                    )
                }
                (Some(_), None) => return Err(format!("`{}` returns nowhere", def.id)),
            }
        } else {
            let stream = stream.as_ref().ok_or_else(|| format!("`{}` has no stream", def.id))?;
            let item = names::ty(&stream.item);
            if stream.batch {
                let [(_, value)] = values.as_slice() else {
                    return Err(format!("`{}` batches its items in more than one parameter", def.id));
                };
                format!("deliverAll<{item}>(userData) {{ {value} }}")
            } else {
                let TypeKind::Record { fields, .. } = &self.model.ty(&stream.item)?.kind else {
                    return Err(format!("`{}` is no record", stream.item));
                };
                let mut args = Vec::new();
                for field in fields {
                    let value = values
                        .iter()
                        .find(|(name, _)| *name == field.name)
                        .map(|(_, value)| value.clone())
                        .ok_or_else(|| {
                            format!("`{}` has no parameter of `{}`'s `{}`", def.id, stream.item, field.name)
                        })?;
                    args.push(format!("{} = {value}", names::camel(&field.name)));
                }
                format!(
                    "deliver<{item}>(userData) {{\n                {}\n            }}",
                    wrap(&format!("{item}("), &args, ")", 16)
                )
            }
        };
        let name = trampoline_name(&def.id);
        Ok(format!(
            "    val {name}: {} =\n        staticCFunction {{ {} ->\n            {body}\n        }}\n",
            def.c.name,
            lambda_params.join(", ")
        ))
    }

    /// The Kotlin value of callback parameter `param`, of C type `ty`, from
    /// its C members, which the trampoline's lambda names `c<Name>`.
    fn kn_callback_param(&self, param: &Param, ty: &CType) -> Result<String, String> {
        let raw = format!("c{}", names::pascal(&param.name));
        let owned = param.pass == Pass::Owned;
        let by_value = matches!(ty, CType::Named(_));
        Ok(match &param.ty {
            TypeRef::List(item) => {
                let slot = self.kn_slot(item)?;
                let read = self.kn_read_slot(item, "it")?;
                match &**item {
                    TypeRef::Ref(id) if self.model.ty(id)?.c.list.is_some() => format!(
                        "{raw}!!.pointed.let {{ view -> readList<{slot}>(view.items, view.count, view.item_size.toLong()).map {{ {read} }} }}"
                    ),
                    _ => {
                        let count = param.c_count.as_deref().ok_or_else(|| format!("`{}` has no count", param.name))?;
                        format!("readList<{slot}>({raw}, c{}).map {{ {read} }}", names::pascal(count))
                    }
                }
            }
            TypeRef::Bytes => {
                let count = param.c_count.as_deref().ok_or_else(|| format!("`{}` has no count", param.name))?;
                format!("readBytes({raw}, c{})", names::pascal(count))
            }
            TypeRef::Optional(inner) => {
                if c_abi::holds_none(self.model, inner)? {
                    match &**inner {
                        TypeRef::String => format!("{raw}.useContents {{ readTextOrNull(this) }}"),
                        TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Object { .. }) => format!(
                            "{raw}.takeIf {{ it != 0uL }}?.let {{ raw -> {} }}",
                            self.kn_kotlin_value(inner, "raw", owned)?
                        ),
                        other => return Err(format!("no optional {other:?} in a callback yet")),
                    }
                } else {
                    format!("{raw}?.pointed?.let {{ slot -> {} }}", self.kn_read_slot(inner, "slot")?)
                }
            }
            value if self.kn_is_struct(value)? => {
                if by_value {
                    format!("{raw}.useContents {{ {} }}", self.kn_read_struct(value, "this")?)
                } else {
                    self.kn_read_struct(value, &format!("{raw}!!.pointed"))?
                }
            }
            value => self.kn_kotlin_value(value, &raw, owned)?,
        })
    }

    /// The C argument of C type `ty` of a parameter of model type `model_ty`
    /// of Kotlin value `value`, in call `scope`.
    fn kn_param_value(&self, model_ty: &TypeRef, value: &str, scope: &str, ty: &CType) -> Result<String, String> {
        // A struct in the call's memory, as C takes it: by value or by
        // pointer.
        let pass = |var: String| -> String {
            if matches!(ty, CType::Pointer { .. }) { format!("{var}.ptr") } else { format!("{var}.readValue()") }
        };
        Ok(match model_ty {
            TypeRef::String => format!("{scope}.text({value})"),
            TypeRef::Json => format!("{scope}.json({value})"),
            TypeRef::Optional(inner) => match &**inner {
                TypeRef::String => format!("{scope}.text({value})"),
                TypeRef::Json => format!("{scope}.json({value})"),
                TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Object { .. }) => {
                    format!("({value}?.let {{ {scope}.handle(it.handle) }} ?: 0uL)")
                }
                TypeRef::Ref(id)
                    if self.kn_is_struct(inner)?
                        || matches!(self.model.ty(id)?.kind, TypeKind::Registration { .. }) =>
                {
                    format!("{value}?.let {{ {scope}.new{}(it).ptr }}", names::ty(id))
                }
                other => return Err(format!("no optional {other:?} parameter yet")),
            },
            TypeRef::Ref(id) => match &self.model.ty(id)?.kind {
                TypeKind::Record { .. }
                | TypeKind::Options { .. }
                | TypeKind::Union { .. }
                | TypeKind::Registration { .. } => pass(format!("{scope}.new{}({value})", names::ty(id))),
                TypeKind::Object { .. } => format!("{scope}.handle({value}.handle)"),
                _ => self.kn_c_value(model_ty, value)?,
            },
            other => self.kn_c_value(other, value)?,
        })
    }

    /// `NativeApi`'s native `actual` of `function`.
    pub(super) fn native_function(&self, function: &Function) -> Result<String, String> {
        let shape = self.shape(function)?;
        let (params, returns) = self.native_signature(function)?;
        let name = Self::native_name(function);
        let signature = c_abi::signature(self.model, function)?;
        let receiver = self.receiver(function)?;
        let returns = if returns.is_empty() { ": Unit".to_owned() } else { returns };
        let head = wrap(&format!("    actual fun {name}("), &params, &format!("){returns}"), 4);
        if function.role == Role::Dispose {
            let (receiver, _) = receiver.ok_or_else(|| format!("`{}` has no receiver", function.id))?;
            return Ok(format!(
                "{head} {{\n        {receiver}.handle.disposeWith {{ {}(it.toULong(), null) }}\n    }}\n",
                function.c
            ));
        }
        if let Returns::Value(_) = &signature.returns {
            let result = function.result.as_ref().ok_or_else(|| format!("`{}` returns nothing", function.id))?;
            let value = self.kn_kotlin_value(result, &format!("{}()", function.c), false)?;
            return Ok(format!("{head} =\n        {value}\n"));
        }
        // The statements before the call, its arguments by C name, and the
        // value after it.
        let mut before: Vec<String> = Vec::new();
        let mut args: Vec<String> = Vec::new();
        let mut value: Option<String> = None;
        let mut text: Option<(&str, bool)> = None;
        let stream_param = match shape {
            Shape::Stream { param, .. } => Some(param),
            _ => None,
        };
        let receiver_member = match &function.owner {
            Some(owner) => c_abi::receiver(self.model.ty(owner)?).ok(),
            None => None,
        };
        for member in &signature.params {
            let arg = if let Some((receiver_name, _)) = &receiver
                && Some(member.name.as_str()) == receiver_member
            {
                format!("scope.handle({receiver_name}.handle)")
            } else if member.name == "out_diagnostic" {
                "scope.diagnostic".to_owned()
            } else if member.name == "completion" {
                match shape {
                    Shape::Completion(Some(value)) => {
                        let decode = self.kn_completion_decode(value)?;
                        format!("scope.completion(completion) {{ result -> {decode} }}")
                    }
                    _ => "scope.completion(completion) { }".to_owned(),
                }
            } else if let Some(param) = function.params.iter().find(|param| param.name == member.name) {
                let param_name = names::camel(&param.name);
                if Some(param.name.as_str()) == stream_param {
                    let TypeRef::Ref(registration) = &param.ty else { return Err("stream".to_owned()) };
                    let TypeKind::Registration { fields, .. } = &self.model.ty(registration)?.kind else {
                        return Err("stream".to_owned());
                    };
                    let mut register = vec!["sink".to_owned()];
                    register.extend(fields.iter().map(|field| names::camel(&field.name)));
                    format!("scope.new{}({}).ptr", names::ty(registration), register.join(", "))
                } else {
                    match &param.ty {
                        TypeRef::List(item) => format!("scope.array({param_name}) {}", self.kn_slot_writer(item)?),
                        TypeRef::Bytes => format!("scope.bytes({param_name})"),
                        ty => self.kn_param_value(ty, &param_name, "scope", &member.ty)?,
                    }
                }
            } else if let Some(param) =
                function.params.iter().find(|param| param.c_count.as_deref() == Some(member.name.as_str()))
            {
                format!("{}.size.toULong()", names::camel(&param.name))
            } else if member.name.starts_with("out_") || member.name.ends_with("_capacity") {
                // The result's out parameters.
                if let Some(word) = c_abi::returned_text(function) {
                    let json = word == "json";
                    let optional = matches!(function.result, Some(TypeRef::Optional(_)));
                    text = Some((if json { "json" } else { "text" }, optional));
                    if member.name == format!("out_{word}") {
                        "buffer".to_owned()
                    } else if member.name == format!("{word}_capacity") {
                        "capacity".to_owned()
                    } else {
                        "length".to_owned()
                    }
                } else {
                    let (decoded, statements, arg) = self.kn_out_param(function, shape, member)?;
                    before.extend(statements);
                    if let Some(decoded) = decoded {
                        value = Some(decoded);
                    }
                    arg
                }
            } else {
                return Err(format!("`{}`: no Kotlin argument for C's `{}`", function.id, member.name));
            };
            args.push(arg);
        }
        let invocation = wrap(&format!("{}(", function.c), &args, ")", 12);
        let mut after = Vec::new();
        if function.role == Role::Release || function.consumes || function.retires {
            let (receiver_name, _) = receiver.as_ref().ok_or_else(|| format!("`{}` has no receiver", function.id))?;
            after.push(format!("{receiver_name}.handle.retire()"));
        }
        for param in function.params.iter().filter(|param| param.pass == Pass::Consumed) {
            let question = if matches!(param.ty, TypeRef::Optional(_)) { "?" } else { "" };
            after.push(format!("{}{question}.handle{question}.retire()", names::camel(&param.name)));
        }
        let lent = c_abi::lent_result(self.model, function);
        let mut body = String::new();
        let pad = "        ";
        for statement in &before {
            let _ = writeln!(body, "{pad}    {statement}");
        }
        if let Some((kind, optional)) = text {
            let read = match (kind, optional) {
                ("json", _) => "readJsonResult",
                (_, true) => "readTextResultOrNull",
                _ => "readTextResult",
            };
            let _ = writeln!(body, "{pad}    val result = scope.{read} {{ buffer, capacity, length ->");
            let _ = writeln!(body, "{pad}        {}", invocation.replace('\n', "\n    "));
            let _ = writeln!(body, "{pad}    }}");
            value = Some("result".to_owned());
        } else if lent {
            let (receiver_name, _) = receiver.as_ref().ok_or_else(|| format!("`{}` has no receiver", function.id))?;
            let decoded = value.take().ok_or_else(|| format!("`{}` lends no value", function.id))?;
            let _ = writeln!(body, "{pad}    val result = synchronized({receiver_name}.handle) {{");
            let _ = writeln!(
                body,
                "{pad}        scope.check(\n{pad}            {}\n{pad}        )",
                invocation.replace('\n', "\n    ")
            );
            let _ = writeln!(body, "{pad}        {decoded}");
            let _ = writeln!(body, "{pad}    }}");
            value = Some("result".to_owned());
        } else {
            let _ = writeln!(body, "{pad}    scope.check(\n{pad}        {invocation}\n{pad}    )");
            if let Some(decoded) = value.take() {
                let _ = writeln!(body, "{pad}    val result = {decoded}");
                value = Some("result".to_owned());
            }
        }
        let _ = writeln!(body, "{pad}    scope.commit()");
        for statement in &after {
            let _ = writeln!(body, "{pad}    {statement}");
        }
        if let Some(value) = &value {
            let _ = writeln!(body, "{pad}    {value}");
        }
        Ok(format!("{head} =\n        call {{ scope ->\n{body}        }}\n"))
    }

    /// The decoding of a completion's value of `ty` from its C result,
    /// `result`.
    fn kn_completion_decode(&self, ty: &TypeRef) -> Result<String, String> {
        let value = c_abi::completion_value(self.model, ty)?;
        let (item, json_optional) = match ty {
            TypeRef::Optional(inner) => (&**inner, **inner == TypeRef::Json),
            TypeRef::List(inner) => (&**inner, false),
            TypeRef::Bytes => return Ok("completionBytes(result)".to_owned()),
            ty => (ty, false),
        };
        let slot = self.kn_slot(item)?;
        let read = self.kn_read_slot(item, "it")?;
        let items = format!("completionItems<{slot}>(result)");
        Ok(match value.count {
            ValueCount::One => format!("{items}.first().let {{ {read} }}"),
            ValueCount::Optional if json_optional => format!("{items}.firstOrNull()?.let {{ {read} }} ?: JsonNull"),
            ValueCount::Optional => format!("{items}.firstOrNull()?.let {{ {read} }}"),
            ValueCount::List => format!("{items}.map {{ {read} }}"),
        })
    }

    /// The out parameter `member` of `function`'s result: its decoded value,
    /// if it's the value, the statements that allocate it and the argument.
    fn kn_out_param(
        &self,
        function: &Function,
        shape: Shape<'_>,
        member: &c_abi::Member,
    ) -> Result<(Option<String>, Vec<String>, String), String> {
        let word = c_abi::result_word(self.model, function)?;
        let local = format!("out{}", names::pascal(&member.name));
        let pointer = format!("{local}.ptr");
        if member.name == c::has(word) {
            return Ok((None, vec![format!("val {local} = scope.arena.alloc<BooleanVar>()")], pointer));
        }
        let result = function.result.as_ref().ok_or_else(|| format!("`{}` returns nothing", function.id))?;
        let (inner, optional) = match result {
            TypeRef::Optional(inner) | TypeRef::Started(inner) => (&**inner, matches!(result, TypeRef::Optional(_))),
            ty => (ty, false),
        };
        let has = format!("out{}", names::pascal(&c::has(word)));
        match (shape, inner) {
            (Shape::Started(_), _) => Ok((
                Some(format!("ObjectHandle.own({local}.value.toLong())")),
                vec![format!("val {local} = scope.arena.alloc<ULongVar>()")],
                pointer,
            )),
            (_, TypeRef::List(item)) => {
                let slot = self.kn_slot(item)?;
                let read = self.kn_read_slot(item, "it")?;
                if let Some(input) = &function.result_len {
                    let input_param = function
                        .params
                        .iter()
                        .find(|param| param.name == *input)
                        .ok_or_else(|| format!("`{}` has no `{input}`", function.id))?;
                    let count = format!("{}.size", names::camel(&input_param.name));
                    Ok((
                        Some(format!("readList<{slot}>({local}, {count}.toULong()).map {{ {read} }}")),
                        vec![format!("val {local} = scope.arena.allocArray<{slot}>(maxOf({count}, 1))")],
                        local,
                    ))
                } else {
                    let TypeRef::Ref(id) = &**item else {
                        return Err(format!("`{}` returns a list without a view", function.id));
                    };
                    let list = self.model.ty(id)?.c.list.clone().ok_or_else(|| format!("`{id}` has no C list view"))?;
                    Ok((
                        Some(format!(
                            "readList<{slot}>({local}.items, {local}.count, {local}.item_size.toLong()).map {{ {read} }}"
                        )),
                        vec![
                            format!("val {local} = scope.arena.alloc<{list}>()"),
                            format!("{local}.size = sizeOf<{list}>().toUInt()"),
                        ],
                        pointer,
                    ))
                }
            }
            (_, ty) => {
                let constructor = function.role == Role::Constructor;
                let mut statements = Vec::new();
                let decoded = match ty {
                    TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Object { .. }) => {
                        statements.push(format!("val {local} = scope.arena.alloc<ULongVar>()"));
                        let raw = format!("{local}.value");
                        if constructor {
                            format!("ObjectHandle.own({raw}.toLong())")
                        } else if optional {
                            format!(
                                "{raw}.takeIf {{ it != 0uL }}?.let {{ raw -> Objects.own(raw.toLong()) {{ {}(it) }} }}",
                                names::ty(id)
                            )
                        } else {
                            format!("Objects.own({raw}.toLong()) {{ {}(it) }}", names::ty(id))
                        }
                    }
                    TypeRef::Ref(id) if self.kn_is_struct(ty)? => {
                        let def = self.model.ty(id)?;
                        let s = &def.c.name;
                        statements.push(format!("val {local} = scope.arena.alloc<{s}>()"));
                        if matches!(
                            def.kind,
                            TypeKind::Record { sized: true, .. }
                                | TypeKind::Options { sized: true, .. }
                                | TypeKind::Union { sized: true, .. }
                        ) {
                            statements.push(format!("{local}.size = sizeOf<{s}>().toUInt()"));
                        }
                        self.kn_read_struct(ty, &local)?
                    }
                    ty => {
                        statements.push(format!("val {local} = scope.arena.alloc<{}>()", self.kn_slot(ty)?));
                        self.kn_read_slot(ty, &local)?
                    }
                };
                let decoded = if optional && !c_abi::holds_none(self.model, ty)? {
                    format!("if ({has}.value) {decoded} else null")
                } else {
                    decoded
                };
                Ok((Some(decoded), statements, pointer))
            }
        }
    }

    /// The C enums that cinterop gives as their values' typedefs rather
    /// than as Kotlin enums, so that a value crosses as its integer: every
    /// enum that the binding reads or writes.
    pub(super) fn non_strict_enums(&self) -> Vec<String> {
        let mut enums = BTreeSet::from(["mln_status".to_owned()]);
        for def in &self.api().types {
            match &def.kind {
                TypeKind::Enum { .. } => {
                    enums.insert(def.c.name.clone());
                }
                TypeKind::Union { .. } => {
                    if let Some(kind) = &def.c.kind {
                        enums.insert(kind.clone());
                    }
                }
                _ => {}
            }
        }
        enums.into_iter().collect()
    }
}

/// The name of callback `id`'s C callback in `Trampolines`.
fn trampoline_name(id: &str) -> String {
    names::camel(id).trim_matches('`').to_owned()
}

/// The Kotlin type of C scalar `c`, as cinterop maps it.
fn scalar_kotlin(c: &str) -> &'static str {
    match c {
        "bool" => "Boolean",
        "uint8_t" => "UByte",
        "uint16_t" => "UShort",
        "uint32_t" => "UInt",
        "uint64_t" | "size_t" => "ULong",
        "int8_t" => "Byte",
        "int16_t" => "Short",
        "int32_t" => "Int",
        "int64_t" => "Long",
        "float" => "Float",
        _ => "Double",
    }
}

/// The Kotlin type of a primitive, as cinterop maps its C type.
fn prim_kotlin(prim: Prim) -> &'static str {
    match c_abi::scalar(prim) {
        CType::Scalar(c, _) => scalar_kotlin(c),
        _ => "Double",
    }
}

/// The declarations of kotlinx.cinterop and the atomicfu locks that
/// generated code names, each imported where a file names it.
const CINTEROP: &[&str] = &[
    "BooleanVar",
    "ByteVar",
    "COpaquePointer",
    "COpaquePointerVar",
    "CPointed",
    "CPointer",
    "CValue",
    "DoubleVar",
    "FloatVar",
    "IntVar",
    "LongVar",
    "ShortVar",
    "UByteVar",
    "UIntVar",
    "ULongVar",
    "UShortVar",
    "alloc",
    "allocArray",
    "pointed",
    "ptr",
    "readValue",
    "sizeOf",
    "staticCFunction",
    "toCPointer",
    "toLong",
    "useContents",
    "value",
];

/// A file of the native source set: the header, the package, the imports
/// that `body` uses, cinterop's and the C library's among them, and `body`.
/// The C names in `opaque` are structs that the headers only declare.
fn native_file(body: &str, opaque: &BTreeSet<String>) -> String {
    let words = words(body);
    let mut imports = BTreeSet::new();
    for name in CINTEROP {
        if words.contains(*name) {
            imports.insert(format!("kotlinx.cinterop.{name}"));
        }
    }
    if words.contains("synchronized") {
        imports.insert("kotlinx.atomicfu.locks.synchronized".to_owned());
    }
    for (name, import) in
        [("JsonElement", "kotlinx.serialization.json.JsonElement"), ("JsonNull", "kotlinx.serialization.json.JsonNull")]
    {
        if words.contains(name) {
            imports.insert(import.to_owned());
        }
    }
    // The C library's declarations: a name of cinterop's for a C name, but
    // a member of a struct, which follows a dot.
    let bytes = body.as_bytes();
    let mut index = 0;
    while let Some(found) = body[index..].find("mln_") {
        let start = index + found;
        let end = start
            + body[start..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(body.len() - start);
        let before = if start > 0 { bytes[start - 1] } else { b' ' };
        if before != b'.' && !(before as char).is_ascii_alphanumeric() && before != b'_' {
            let name = &body[start..end];
            // A struct that the headers only declare, as a response, which
            // cinterop names among its forward declarations.
            let package = if opaque.contains(name) { "cnames.structs" } else { C_PACKAGE };
            imports.insert(format!("{package}.{name}"));
        }
        index = end;
    }
    let mut out = format!("{HEADER}\npackage {PACKAGE}\n");
    if !imports.is_empty() {
        out.push('\n');
        for import in &imports {
            let _ = writeln!(out, "import {import}");
        }
    }
    out.push_str(body);
    out
}

/// The identifiers that `body` names, members after a dot among them, as
/// an extension property of cinterop's is.
fn words(body: &str) -> BTreeSet<&str> {
    let mut out = BTreeSet::new();
    let mut rest = body;
    let mut offset = 0;
    while let Some(start) = rest.find(|c: char| c.is_ascii_alphabetic() || c == '_') {
        let begin = offset + start;
        let tail = &body[begin..];
        let len = tail.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(tail.len());
        out.insert(&body[begin..begin + len]);
        offset = begin + len;
        rest = &body[offset..];
    }
    out
}
