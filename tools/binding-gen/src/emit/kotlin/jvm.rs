//! The JVM's Kotlin: `NativeApi`'s `actual`, which calls the C library
//! through java.lang.foreign with jextract's bindings of the C headers,
//! the codecs between the public values and their C structs, and the C
//! callbacks of the model's callbacks (`Trampolines`).
//!
//! A struct's members are jextract's accessors of the C names that the
//! model's C projection gives, so that the emitter never lays out a struct:
//! a scalar member's getter and setter, and a struct member's getter, which
//! is its slice of the struct. A call's memory is its `Call`'s arena, which
//! ends with the call.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::PathBuf;

use mln_ffi_model::c;
use mln_ffi_model::schema::{Field, Function, IdWidth, Pass, Prim, Role, TypeDef, TypeKind, TypeRef};

use super::c_abi::{self, Answering, Returns, ValueCount};
use super::common::Shape;
use super::{C_CLASS, C_PACKAGE, Emitter, HEADER, PACKAGE, PACKAGE_DIR, names, wrap};
use crate::Output;

impl Emitter<'_, '_> {
    /// The JVM source set's files.
    pub(super) fn jvm_files(&self) -> Result<Vec<Output>, String> {
        let dir = PathBuf::from("jvmMain").join(PACKAGE_DIR);
        let mut api = String::from(
            "\n/** The library's functions, through java.lang.foreign. */\ninternal actual object NativeApi {\n",
        );
        let mut first = true;
        for function in &self.api().functions {
            if self.skipped_functions.contains_key(&function.id) {
                continue;
            }
            if !first {
                api.push('\n');
            }
            first = false;
            api.push_str(&self.jvm_function(function)?);
        }
        for def in self.single_phase_releases() {
            let release = def.c.release.as_deref().unwrap_or_default();
            let receiver = names::camel(c_abi::receiver(def)?);
            let _ = write!(
                api,
                "\n    actual fun {}({receiver}: {}) {{\n        {receiver}.handle.releaseWith {{ {C_CLASS}.{release}(it) }}\n    }}\n",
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
            codecs.push_str(&self.codecs(def)?);
        }
        let trampolines = self.trampolines()?;
        Ok(vec![
            Output { path: dir.join("NativeApi.jvm.kt"), contents: jvm_file(&api) },
            Output { path: dir.join("Codecs.jvm.kt"), contents: jvm_file(&codecs) },
            Output { path: dir.join("Trampolines.jvm.kt"), contents: jvm_file(&trampolines) },
        ])
    }

    /// Checks that the codecs that `function`'s values need exist.
    pub(super) fn function_codecs(&self, function: &Function) -> Result<(), String> {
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
            let def = self.model.ty(&callback)?;
            self.trampoline(def)?;
            for registration in &self.api().types {
                if let TypeKind::Registration { callback: of, fields, .. } = &registration.kind
                    && *of == callback
                {
                    self.registration(registration, of, fields)?;
                }
            }
        }
        for id in &encoded {
            self.encoder(self.model.ty(id)?)?;
        }
        for id in &decoded {
            self.decoder(self.model.ty(id)?)?;
        }
        Ok(())
    }

    /// The codecs of `def` that calls need.
    fn codecs(&self, def: &TypeDef) -> Result<String, String> {
        let mut out = String::new();
        match &def.kind {
            TypeKind::Enum { .. } => {
                let name = names::ty(&def.id);
                let _ = write!(
                    out,
                    "\ninternal fun decode{name}(raw: Int): {name} =\n    {name}.entries.firstOrNull {{ it.value == raw.toUInt() }}\n        ?: throw unknownValue(\"{name}\", raw.toLong())\n"
                );
            }
            TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Union { .. } => {
                if self.encoded.contains(&def.id) {
                    out.push_str(&self.encoder(def)?);
                }
                if self.decoded.contains(&def.id) {
                    out.push_str(&self.decoder(def)?);
                }
            }
            TypeKind::Registration { callback, fields, .. }
                if self.trampoline(self.model.ty(callback)?).is_ok() && self.registered(def) =>
            {
                out.push_str(&self.registration(def, callback, fields)?);
            }
            _ => {}
        }
        Ok(out)
    }

    /// Whether a function that the binding keeps takes registration `def`.
    fn registered(&self, def: &TypeDef) -> bool {
        self.api().functions.iter().any(|function| {
            !self.skipped_functions.contains_key(&function.id)
                && self
                    .callbacks(function)
                    .iter()
                    .any(|callback| matches!(&def.kind, TypeKind::Registration { callback: of, .. } if of == callback))
        })
    }

    /// The C struct of record, options or union `id`.
    fn struct_name(&self, id: &str) -> Result<String, String> {
        Ok(self.model.ty(id)?.c.name.clone())
    }

    /// Whether a value of `ty` is a struct in C, which a struct holds by
    /// value and its getter gives as a slice.
    fn is_struct(&self, ty: &TypeRef) -> Result<bool, String> {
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

    /// The memory layout of a C value of `ty` in a struct or an array.
    fn layout(&self, ty: &TypeRef) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(prim) => prim_layout(*prim).to_owned(),
            TypeRef::String | TypeRef::Json => "mln_buffer_view.layout()".to_owned(),
            TypeRef::NativePointer => "ValueLayout.ADDRESS".to_owned(),
            TypeRef::NativeId(IdWidth::U32) | TypeRef::WebObject | TypeRef::ErrorKind => {
                "ValueLayout.JAVA_INT".to_owned()
            }
            TypeRef::NativeId(IdWidth::U64) => "ValueLayout.JAVA_LONG".to_owned(),
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                match &def.kind {
                    TypeKind::Object { .. } => "ValueLayout.JAVA_LONG".to_owned(),
                    TypeKind::Enum { .. } => "ValueLayout.JAVA_INT".to_owned(),
                    TypeKind::Flags { repr, .. } => {
                        if repr.bits() == 64 { "ValueLayout.JAVA_LONG" } else { "ValueLayout.JAVA_INT" }.to_owned()
                    }
                    TypeKind::Newtype { inner } => self.layout(inner)?,
                    TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Union { .. } => {
                        format!("{}.layout()", def.c.name)
                    }
                    _ => return Err(format!("no layout of a `{id}`")),
                }
            }
            other => return Err(format!("no layout of a {other:?}")),
        })
    }

    /// The C value of scalar `value` of `ty`, as jextract takes it.
    fn c_value(&self, ty: &TypeRef, value: &str) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(prim) => match prim {
                Prim::U8 => format!("{value}.toByte()"),
                Prim::U16 => format!("{value}.toShort()"),
                Prim::U32 => format!("{value}.toInt()"),
                Prim::U64 | Prim::Usize => format!("{value}.toLong()"),
                _ => value.to_owned(),
            },
            TypeRef::NativePointer => format!("MemorySegment.ofAddress({value})"),
            TypeRef::NativeId(IdWidth::U32) => format!("{value}.toInt()"),
            TypeRef::WebObject => format!("webObjectId({value}).toInt()"),
            TypeRef::NativeId(IdWidth::U64) => format!("{value}.toLong()"),
            TypeRef::ErrorKind => format!("statusOf({value})"),
            TypeRef::Ref(id) => match &self.model.ty(id)?.kind {
                TypeKind::Object { .. } => format!("handle({value}.handle)"),
                TypeKind::Enum { .. } => format!("{value}.value.toInt()"),
                TypeKind::Flags { repr, .. } => {
                    format!("{value}.bits.{}", if repr.bits() == 64 { "toLong()" } else { "toInt()" })
                }
                TypeKind::Newtype { inner } => self.c_value(inner, &format!("{value}.value"))?,
                _ => return Err(format!("`{id}` is no scalar")),
            },
            other => return Err(format!("{other:?} is no scalar")),
        })
    }

    /// The Kotlin value of scalar C value `raw` of `ty`; an object's is
    /// lent unless `owned`.
    fn kotlin_value(&self, ty: &TypeRef, raw: &str, owned: bool) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(prim) => match prim {
                Prim::U8 => format!("{raw}.toUByte()"),
                Prim::U16 => format!("{raw}.toUShort()"),
                Prim::U32 => format!("{raw}.toUInt()"),
                Prim::U64 | Prim::Usize => format!("{raw}.toULong()"),
                _ => raw.to_owned(),
            },
            TypeRef::NativePointer => format!("{raw}.address()"),
            TypeRef::NativeId(IdWidth::U32) => format!("{raw}.toUInt()"),
            TypeRef::WebObject => format!("webObjectOf({raw}.toUInt())"),
            TypeRef::NativeId(IdWidth::U64) => format!("{raw}.toULong()"),
            TypeRef::ErrorKind => format!("(kindOf({raw}) ?: ErrorKind.FAILED)"),
            TypeRef::Ref(id) => {
                let name = names::ty(id);
                match &self.model.ty(id)?.kind {
                    TypeKind::Object { .. } => {
                        let how = if owned { "own" } else { "lent" };
                        format!("Objects.{how}({raw}) {{ {name}(it) }}")
                    }
                    TypeKind::Enum { .. } => format!("decode{name}({raw})"),
                    TypeKind::Flags { repr, .. } => {
                        format!("{name}({raw}.{})", if repr.bits() == 64 { "toULong()" } else { "toUInt()" })
                    }
                    TypeKind::Newtype { inner } => format!("{name}({})", self.kotlin_value(inner, raw, owned)?),
                    _ => return Err(format!("`{id}` is no scalar")),
                }
            }
            other => return Err(format!("{other:?} is no scalar")),
        })
    }

    /// The Kotlin value of the struct of `ty` at `segment`.
    fn read_struct(&self, ty: &TypeRef, segment: &str) -> Result<String, String> {
        Ok(match ty {
            TypeRef::String => format!("readText({segment})"),
            TypeRef::Json => format!("readJson({segment})"),
            TypeRef::Ref(id) => {
                if !self.decoded.contains(id) && !self.decoding(id) {
                    return Err(format!("no decoding of `{id}`"));
                }
                format!("decode{}({segment})", names::ty(id))
            }
            other => return Err(format!("no decoding of a {other:?}")),
        })
    }

    /// Whether `id` is decoded somewhere, as planning finds.
    fn decoding(&self, id: &str) -> bool {
        self.decoded.contains(id)
    }

    /// The statement that writes `value` of `ty` to the struct at
    /// `segment`, in `Call`'s scope.
    fn write_struct(ty: &TypeRef, segment: &str, value: &str) -> Result<String, String> {
        Ok(match ty {
            TypeRef::String => format!("writeText({segment}, {value})"),
            TypeRef::Json => format!("writeJson({segment}, {value})"),
            TypeRef::Wake => format!("writeWake({segment}, {value})"),
            TypeRef::Ref(_) => format!("encode{}({segment}, {value})", Self::kt_name(ty)?),
            other => return Err(format!("no encoding of a {other:?}")),
        })
    }

    /// The Kotlin name of a record's, options' or union's type.
    fn kt_name(ty: &TypeRef) -> Result<String, String> {
        match ty {
            TypeRef::Ref(id) => Ok(names::ty(id)),
            other => Err(format!("{other:?} has no name")),
        }
    }

    /// The Kotlin value of an item of `ty` at segment `slot`.
    fn read_slot(&self, ty: &TypeRef, slot: &str) -> Result<String, String> {
        if self.is_struct(ty)? {
            return self.read_struct(ty, slot);
        }
        self.kotlin_value(ty, &format!("{slot}.get({}, 0L)", self.layout(ty)?), false)
    }

    /// The statement that writes `value` of `ty` to segment `slot`.
    fn write_slot(&self, ty: &TypeRef, slot: &str, value: &str) -> Result<String, String> {
        if self.is_struct(ty)? {
            return Self::write_struct(ty, slot, value);
        }
        Ok(format!("{slot}.set({}, 0L, {})", self.layout(ty)?, self.c_value(ty, value)?))
    }

    /// The encoder of `def`: `encode<Name>`, which writes a value to its
    /// struct, and `new<Name>`, which allocates one in the call's memory.
    fn encoder(&self, def: &TypeDef) -> Result<String, String> {
        let name = names::ty(&def.id);
        let s = &def.c.name;
        let mut body = Vec::new();
        match &def.kind {
            TypeKind::Record { sized, fields } | TypeKind::Options { sized, fields } => {
                if *sized {
                    body.push(format!("{s}.size(segment, {s}.sizeof().toInt())"));
                }
                let masked = def.c.fields.is_some();
                if masked {
                    body.push("var mask = 0".to_owned());
                }
                for field in fields {
                    body.extend(self.write_field(def, field, &format!("value.{}", names::camel(&field.name)))?);
                }
                if masked {
                    body.push(format!("{s}.fields(segment, mask)"));
                }
            }
            TypeKind::Union { sized, variants, .. } => {
                if *sized {
                    body.push(format!("{s}.size(segment, {s}.sizeof().toInt())"));
                }
                let mut arms = Vec::new();
                for variant in variants {
                    let variant_name = names::pascal(&variant.name);
                    let mut statements = vec![format!("{s}.kind(segment, {})", variant.value)];
                    if let Some(payload) = &variant.payload {
                        let data = def.c.data.as_ref().ok_or_else(|| format!("`{}` has no data", def.id))?;
                        statements.push(self.write_member(
                            data,
                            "{s}.data(segment)",
                            &variant.name,
                            payload,
                            "value.value",
                        )?);
                    }
                    let statements = statements.join("\n            ").replace("{s}", s);
                    arms.push(format!("        is {name}.{variant_name} -> {{\n            {statements}\n        }}"));
                }
                body.push(format!("when (value) {{\n{}\n    }}", arms.join("\n")));
            }
            _ => return Err(format!("`{}` has no encoder", def.id)),
        }
        Ok(format!(
            "\ninternal fun Call.encode{name}(\n    segment: MemorySegment,\n    value: {name},\n) {{\n    {}\n}}\n\ninternal fun Call.new{name}(value: {name}): MemorySegment = {s}.allocate(arena).also {{ encode{name}(it, value) }}\n",
            body.join("\n    ")
        ))
    }

    /// The statement that writes `value` of `ty` to member `member` of
    /// struct `owner` at `segment`.
    fn write_member(
        &self,
        owner: &str,
        segment: &str,
        member: &str,
        ty: &TypeRef,
        value: &str,
    ) -> Result<String, String> {
        let member = &names::member(member);
        if self.is_struct(ty)? {
            return Self::write_struct(ty, &format!("{owner}.{member}({segment})"), value);
        }
        if let TypeRef::Ref(id) = ty
            && let TypeKind::Registration { .. } = &self.model.ty(id)?.kind
        {
            return Ok(format!("{owner}.{member}({segment}, new{}({value}))", names::ty(id)));
        }
        Ok(format!("{owner}.{member}({segment}, {})", self.c_value(ty, value)?))
    }

    /// The statements that write field `field` of `def` from `value`.
    fn write_field(&self, def: &TypeDef, field: &Field, value: &str) -> Result<Vec<String>, String> {
        let s = &def.c.name;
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
            match (optional, bit) {
                (true, Some(bit)) => {
                    let mut block = vec![format!("{value}?.let {{ value ->")];
                    block.extend(statements.iter().map(|line| format!("    {line}")));
                    block.push(format!("    mask = mask or (1 shl {bit})"));
                    block.push("}".to_owned());
                    block
                }
                (true, None) => {
                    let mut block = vec![format!("{value}?.let {{ value ->")];
                    block.extend(statements.iter().map(|line| format!("    {line}")));
                    block.push("}".to_owned());
                    block
                }
                (false, _) => statements,
            }
        };
        let item_value = if optional { "value".to_owned() } else { value.to_owned() };
        // A registration whose callback is optional, as an options field:
        // null for none.
        if optional && bit.is_none() && *inner == TypeRef::Json {
            return Ok(vec![format!("writeJson({s}.{member}({}), {value})", "segment")]);
        }
        let statements = match inner {
            TypeRef::List(item) => {
                let count = count.ok_or_else(|| format!("the list `{}` has no C count", field.name))?;
                let layout = self.layout(item)?;
                let write = self.write_slot(item, "slot", "item")?;
                if let Some(capacity) = &field.capacity {
                    let len = self.model.constant(capacity).ok_or_else(|| format!("no constant `{capacity}`"))?;
                    vec![
                        format!(
                            "writeArray({s}.{member}(segment), {item_value}, {layout}, {}) {{ slot, item -> {write} }}",
                            len.value
                        ),
                        format!("{s}.{count}(segment, {item_value}.size.toLong())"),
                    ]
                } else {
                    vec![
                        format!("{s}.{member}(segment, array({item_value}, {layout}) {{ slot, item -> {write} }})"),
                        format!("{s}.{count}(segment, {item_value}.size.toLong())"),
                    ]
                }
            }
            TypeRef::Bytes => {
                let count = count.ok_or_else(|| format!("the bytes `{}` have no C count", field.name))?;
                vec![
                    format!("{s}.{member}(segment, bytes({item_value}))"),
                    format!("{s}.{count}(segment, {item_value}.size.toLong())"),
                ]
            }
            ty => {
                if optional && bit.is_none() && *ty == TypeRef::ErrorKind {
                    return Ok(vec![format!("{s}.{member}(segment, statusOf({value}))")]);
                }
                if optional && bit.is_none() && !c_abi::holds_none(self.model, ty)? {
                    if let TypeRef::Ref(id) = ty
                        && matches!(self.model.ty(id)?.kind, TypeKind::Registration { .. })
                    {
                        return Ok(vec![format!(
                            "{s}.{member}(segment, {value}?.let {{ new{}(it) }} ?: MemorySegment.NULL)",
                            names::ty(id)
                        )]);
                    }
                    return Err(format!("`{}.{}` is optional without a bit", def.id, field.name));
                }
                vec![self.write_member(s, "segment", member, ty, &item_value)?]
            }
        };
        let mut statements = statements;
        if let Some(stride) = field.c.as_ref().and_then(|c| c.stride.as_deref()) {
            let TypeRef::List(item) = inner else {
                return Err(format!("`{}.{}` has a stride and no items", def.id, field.name));
            };
            statements.push(format!("{s}.{stride}(segment, {}.byteSize().toInt())", self.layout(item)?));
        }
        Ok(present(statements))
    }

    /// The decoder of `def`, `decode<Name>`, which reads a value from its
    /// struct.
    fn decoder(&self, def: &TypeDef) -> Result<String, String> {
        let name = names::ty(&def.id);
        let s = &def.c.name;
        let body = match &def.kind {
            TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
                let mut lines = Vec::new();
                if def.c.fields.is_some() {
                    lines.push(format!("val mask = {s}.fields(segment)"));
                }
                let mut args = Vec::new();
                for field in fields {
                    args.push(format!("{} = {}", names::camel(&field.name), self.read_field(def, field)?));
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
                            let data = def.c.data.as_ref().ok_or_else(|| format!("`{}` has no data", def.id))?;
                            let read = self.read_member(data, &format!("{s}.data(segment)"), &variant.name, payload)?;
                            format!("{name}.{variant_name}({read})")
                        }
                        None => format!("{name}.{variant_name}"),
                    };
                    arms.push(format!("        {} -> {value}", variant.value));
                }
                format!(
                    "return when (val kind = {s}.kind(segment)) {{\n{}\n        else -> throw unknownValue(\"{name}\", kind.toLong())\n    }}",
                    arms.join("\n")
                )
            }
            _ => return Err(format!("`{}` has no decoder", def.id)),
        };
        Ok(format!("\ninternal fun decode{name}(segment: MemorySegment): {name} {{\n    {body}\n}}\n"))
    }

    /// The Kotlin value of member `member` of type `ty` of struct `owner` at
    /// `segment`.
    fn read_member(&self, owner: &str, segment: &str, member: &str, ty: &TypeRef) -> Result<String, String> {
        let member = &names::member(member);
        if self.is_struct(ty)? {
            return self.read_struct(ty, &format!("{owner}.{member}({segment})"));
        }
        self.kotlin_value(ty, &format!("{owner}.{member}({segment})"), false)
    }

    /// The Kotlin value of field `field` of `def` at `segment`.
    fn read_field(&self, def: &TypeDef, field: &Field) -> Result<String, String> {
        let s = &def.c.name;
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
                let layout = self.layout(item)?;
                let read = self.read_slot(item, "it")?;
                let step = match stride {
                    Some(stride) => format!("{s}.{stride}(segment).toLong()"),
                    None => format!("{layout}.byteSize()"),
                };
                format!("readList({s}.{member}(segment), {s}.{count}(segment), {step}) {{ {read} }}")
            }
            TypeRef::Bytes => {
                let count = count.ok_or_else(|| format!("the bytes `{}` have no C count", field.name))?;
                format!("readBytes({s}.{member}(segment), {s}.{count}(segment))")
            }
            TypeRef::Json if optional => format!("readJson({s}.{member}(segment))"),
            TypeRef::Wake => return Err(format!("`{}` holds a wake, which the binding doesn't decode", def.id)),
            ty => self.read_member(s, "segment", member, ty)?,
        };
        if !optional || *inner == TypeRef::Json {
            return Ok(value);
        }
        if let Some(bit) = field.bit.get() {
            return Ok(format!("if ((mask and (1 shl {bit})) != 0) {value} else null"));
        }
        // A value that holds none itself.
        Ok(match inner {
            TypeRef::String => format!("readTextOrNull({s}.{member}(segment))"),
            // Success, which no error is.
            TypeRef::ErrorKind => format!("kindOf({s}.{member}(segment))"),
            TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Object { .. }) => {
                format!(
                    "{s}.{member}(segment).takeIf {{ it != 0L }}?.let {{ raw -> Objects.lent(raw) {{ {}(it) }} }}",
                    names::ty(id)
                )
            }
            TypeRef::NativePointer => format!("{s}.{member}(segment).takeIf {{ it.address() != 0L }}?.address()"),
            TypeRef::NativeId(_) | TypeRef::WebObject => {
                format!(
                    "{s}.{member}(segment).takeIf {{ it.toLong() != 0L }}?.let {{ {} }}",
                    self.kotlin_value(inner, "it", false)?
                )
            }
            TypeRef::Ref(id) if self.model.ty(id)?.kind.is_platform_newtype() => {
                let TypeKind::Newtype { inner: raw } = &self.model.ty(id)?.kind else {
                    return Err(format!("`{id}` is no newtype"));
                };
                let read = match raw {
                    TypeRef::NativePointer => format!("{s}.{member}(segment).address()"),
                    raw => self.kotlin_value(raw, &format!("{s}.{member}(segment)"), false)?,
                };
                format!("({read}).takeIf {{ it.toLong() != 0L }}?.let {{ {}(it) }}", names::ty(id))
            }
            _ => return Err(format!("`{}.{}` is optional without a bit", def.id, field.name)),
        })
    }

    /// The registration encoder of `def`, `new<Name>`, which registers its
    /// target, a callback or a stream's sink, with the callback's C
    /// callback.
    fn registration(&self, def: &TypeDef, callback: &str, fields: &[Field]) -> Result<String, String> {
        let name = names::ty(&def.id);
        let s = &def.c.name;
        let callback_def = self.model.ty(callback)?;
        let TypeKind::Callback { synchronous, .. } = &callback_def.kind else {
            return Err(format!("`{callback}` is no callback"));
        };
        let mut params = vec!["target: Any".to_owned()];
        let mut body = vec![
            format!("val segment = {s}.allocate(arena)"),
            format!("{s}.size(segment, {s}.sizeof().toInt())"),
            format!("{s}.callback(segment, Trampolines.{})", trampoline_name(callback)),
            format!("{s}.user_data(segment, userData(target))"),
            format!("{s}.release_user_data(segment, UserData.release)"),
        ];
        if !synchronous {
            body.push(format!("{s}.queue(segment, 0L)"));
        }
        let fake = TypeDef { c: def.c.clone(), ..def.clone() };
        for field in fields {
            let field_name = names::camel(&field.name);
            params.push(format!("{field_name}: {}", self.kt(&field.ty)?));
            body.extend(self.write_field(&fake, field, &field_name)?);
        }
        if fields.iter().any(|field| field.bit.get().is_some()) {
            return Err(format!("`{}` has a field with a bit", def.id));
        }
        Ok(format!(
            "\ninternal fun Call.new{name}(\n    {},\n): MemorySegment {{\n    {}\n    return segment\n}}\n",
            params.join(",\n    "),
            body.join("\n    ")
        ))
    }

    /// The C callbacks of the callbacks that kept functions register.
    fn trampolines(&self) -> Result<String, String> {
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
                    && self.registered(registration)
            });
            if !used {
                continue;
            }
            if !first {
                out.push('\n');
            }
            first = false;
            out.push_str(&self.trampoline(def)?);
        }
        out.push_str("}\n");
        Ok(out)
    }

    /// The C callback of callback `def`, a lazily made upcall stub.
    fn trampoline(&self, def: &TypeDef) -> Result<String, String> {
        let TypeKind::Callback { method, params, returns, synchronous, stream, .. } = &def.kind else {
            return Err(format!("`{}` is no callback", def.id));
        };
        let members = c_abi::callback_params(self.model, params)?;
        let out_member = c_abi::callback_out(self.model, def)?;
        let mut lambda_params: Vec<String> =
            members.iter().map(|member| names::camel(&member.name).replace('`', "")).collect();
        let lambda_params_fixed: Vec<String> = lambda_params
            .iter()
            .map(|name| if name == "userData" { "userData".to_owned() } else { format!("c{}", names::pascal(name)) })
            .collect();
        lambda_params = lambda_params_fixed;
        if let Some(out) = &out_member {
            lambda_params.push(names::camel(&out.name));
        }
        // Each parameter's Kotlin value.
        let mut values = Vec::new();
        for param in params {
            values.push((param.name.clone(), self.callback_param(param)?));
        }
        let c_name = &def.c.name;
        let body = if *synchronous {
            let target = names::ty(&def.id);
            let args: Vec<String> = values.iter().map(|(_, value)| value.clone()).collect();
            let invoke = format!("target.{}({})", names::camel(method), args.join(", "));
            match (returns, &out_member) {
                (None, _) => format!("callVoid<{target}>(userData) {{ target -> {invoke} }}"),
                (Some(returns), Some(out)) if out.name == "out_result" => {
                    let layout = self.layout(returns)?;
                    let write = if self.is_struct(returns)? {
                        return Err(format!("`{}` returns a struct", def.id));
                    } else {
                        format!(
                            "outResult.reinterpret({layout}.byteSize()).set({layout}, 0L, {})",
                            self.c_value(returns, "result")?
                        )
                    };
                    format!(
                        "answer<{target}>(userData) {{ target ->\n                    val result = {invoke}\n                    {write}\n                    {OK}\n                }}",
                        OK = 0
                    )
                }
                (Some(returns), Some(_)) => {
                    let (function, _, answering) = c_abi::response_function(self.model, def)?;
                    let answer = match (answering, returns) {
                        (Answering::Push, TypeRef::List(item)) => {
                            let TypeRef::Ref(id) = &**item else {
                                return Err(format!("`{}` answers with items that the binding can't encode", def.id));
                            };
                            if !self.encoding(id) {
                                return Err(format!("`{}` answers with items that the binding can't encode", def.id));
                            }
                            format!(
                                "call {{ scope ->\n                        for (item in result) {{\n                            val status = {C_CLASS}.{function}(outResponse, scope.new{}(item), scope.diagnostic)\n                            if (status != 0) return@answer status\n                        }}\n                        0\n                    }}",
                                names::ty(id)
                            )
                        }
                        (Answering::Set, value) => {
                            let arg = self.param_value(value, "result", "scope")?;
                            format!("call {{ scope -> {C_CLASS}.{function}(outResponse, {arg}, scope.diagnostic) }}")
                        }
                        _ => return Err(format!("`{}` answers in a way that the binding doesn't", def.id)),
                    };
                    format!(
                        "answer<{target}>(userData) {{ target ->\n                    val result = {invoke}\n                    {answer}\n                }}"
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
                    "deliver<{item}>(userData) {{\n                    {}\n                }}",
                    wrap(&format!("{item}("), &args, ")", 20)
                )
            }
        };
        let name = trampoline_name(&def.id);
        Ok(format!(
            "    val {name}: MemorySegment by lazy {{\n        {c_name}.allocate(\n            {{ {} ->\n                {body}\n            }},\n            Arena.global(),\n        )\n    }}\n",
            lambda_params.join(", ")
        ))
    }

    /// Whether `id` has an encoder.
    fn encoding(&self, id: &str) -> bool {
        self.encoded.contains(id)
    }

    /// The Kotlin value of callback parameter `param`, from its C members,
    /// which the trampoline's lambda names `c<Name>`.
    fn callback_param(&self, param: &mln_ffi_model::schema::Param) -> Result<String, String> {
        let raw = format!("c{}", names::pascal(&param.name));
        let owned = param.pass == Pass::Owned;
        Ok(match &param.ty {
            TypeRef::List(item) => match &**item {
                TypeRef::Ref(id) if let Some(list) = &self.model.ty(id)?.c.list => {
                    let read = self.read_slot(item, "it")?;
                    format!(
                        "readListView({raw}.reinterpret({list}.sizeof()), {list}::items, {list}::count, {list}::item_size) {{ {read} }}"
                    )
                }
                item => {
                    let count = param.c_count.as_deref().ok_or_else(|| format!("`{}` has no count", param.name))?;
                    let layout = self.layout(item)?;
                    let read = self.read_slot(item, "it")?;
                    format!("readList({raw}, c{}, {layout}.byteSize()) {{ {read} }}", names::pascal(count))
                }
            },
            TypeRef::Bytes => {
                let count = param.c_count.as_deref().ok_or_else(|| format!("`{}` has no count", param.name))?;
                format!("readBytes({raw}, c{})", names::pascal(count))
            }
            TypeRef::Optional(inner) => {
                if c_abi::holds_none(self.model, inner)? {
                    match &**inner {
                        TypeRef::String => format!("readTextOrNull({raw})"),
                        TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Object { .. }) => format!(
                            "{raw}.takeIf {{ it != 0L }}?.let {{ raw -> {} }}",
                            self.kotlin_value(inner, "raw", owned)?
                        ),
                        other => return Err(format!("no optional {other:?} in a callback yet")),
                    }
                } else {
                    let layout = self.layout(inner)?;
                    let read = self.read_slot(inner, &format!("{raw}.reinterpret({layout}.byteSize())"))?;
                    format!("(if ({raw}.address() == 0L) null else {read})")
                }
            }
            ty if self.is_struct(ty)? => {
                let sized = match ty {
                    TypeRef::Ref(id) => matches!(
                        self.model.ty(id)?.kind,
                        TypeKind::Record { sized: true, .. } | TypeKind::Union { sized: true, .. }
                    ),
                    _ => false,
                };
                if sized {
                    let TypeRef::Ref(id) = ty else { return Err(format!("{ty:?} is no struct")) };
                    let s = self.struct_name(id)?;
                    self.read_struct(ty, &format!("{raw}.reinterpret({s}.sizeof())"))?
                } else {
                    self.read_struct(ty, &raw)?
                }
            }
            ty => self.kotlin_value(ty, &raw, owned)?,
        })
    }

    /// The C argument of a parameter of `ty` of Kotlin value `value`, in
    /// call `scope`.
    fn param_value(&self, ty: &TypeRef, value: &str, scope: &str) -> Result<String, String> {
        Ok(match ty {
            TypeRef::String => format!("{scope}.text({value})"),
            TypeRef::Json => format!("{scope}.json({value})"),
            TypeRef::Optional(inner) => match &**inner {
                TypeRef::String => format!("{scope}.text({value})"),
                TypeRef::Json => format!("{scope}.json({value})"),
                TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Object { .. }) => {
                    format!("({value}?.let {{ {scope}.handle(it.handle) }} ?: 0L)")
                }
                TypeRef::Ref(id) if self.is_struct(inner)? => {
                    format!("({value}?.let {{ {scope}.new{}(it) }} ?: MemorySegment.NULL)", names::ty(id))
                }
                TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Registration { .. }) => {
                    format!("({value}?.let {{ {scope}.new{}(it) }} ?: MemorySegment.NULL)", names::ty(id))
                }
                other => return Err(format!("no optional {other:?} parameter yet")),
            },
            TypeRef::Ref(id) => match &self.model.ty(id)?.kind {
                TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Union { .. } => {
                    format!("{scope}.new{}({value})", names::ty(id))
                }
                TypeKind::Registration { .. } => format!("{scope}.new{}({value})", names::ty(id)),
                TypeKind::Object { .. } => format!("{scope}.handle({value}.handle)"),
                _ => self.c_value(ty, value)?,
            },
            ty => self.c_value(ty, value)?,
        })
    }

    /// `NativeApi`'s `actual` of `function`.
    pub(super) fn jvm_function(&self, function: &Function) -> Result<String, String> {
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
                "{head} {{\n        {receiver}.handle.disposeWith {{ {C_CLASS}.{}(it, MemorySegment.NULL) }}\n    }}\n",
                function.c
            ));
        }
        if let Returns::Value(_) = &signature.returns {
            let result = function.result.as_ref().ok_or_else(|| format!("`{}` returns nothing", function.id))?;
            let value = self.kotlin_value(result, &format!("{C_CLASS}.{}()", function.c), false)?;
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
        for member in &signature.params {
            let arg = if let Some((receiver_name, _)) = &receiver
                && Some(member.name.as_str())
                    == c_abi::receiver(self.model.ty(function.owner.as_deref().unwrap_or_default())?).ok()
            {
                format!("scope.handle({receiver_name}.handle)")
            } else if member.name == "out_diagnostic" {
                "scope.diagnostic".to_owned()
            } else if member.name == "completion" {
                match shape {
                    Shape::Completion(Some(value)) => {
                        let decode = self.completion_decode(value)?;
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
                    format!("scope.new{}({})", names::ty(registration), register.join(", "))
                } else {
                    match &param.ty {
                        TypeRef::List(item) => {
                            let layout = self.layout(item)?;
                            let write = self.write_slot(item, "slot", "item")?;
                            format!("scope.array({param_name}, {layout}) {{ slot, item -> {write} }}")
                        }
                        TypeRef::Bytes => format!("scope.bytes({param_name})"),
                        ty => self.param_value(ty, &param_name, "scope")?,
                    }
                }
            } else if let Some(param) =
                function.params.iter().find(|param| param.c_count.as_deref() == Some(member.name.as_str()))
            {
                format!("{}.size.toLong()", names::camel(&param.name))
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
                    let (decoded, statements, arg) = self.out_param(function, shape, member)?;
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
        let invocation = wrap(&format!("{C_CLASS}.{}(", function.c), &args, ")", 12);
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
    fn completion_decode(&self, ty: &TypeRef) -> Result<String, String> {
        let value = c_abi::completion_value(self.model, ty)?;
        let (item, json_optional) = match ty {
            TypeRef::Optional(inner) => (&**inner, **inner == TypeRef::Json),
            TypeRef::List(inner) => (&**inner, false),
            TypeRef::Bytes => return Ok("completionBytes(result)".to_owned()),
            ty => (ty, false),
        };
        let read = self.read_slot(item, "it")?;
        Ok(match value.count {
            ValueCount::One => format!("completionItems(result).first().let {{ {read} }}"),
            ValueCount::Optional if json_optional => {
                format!("completionItems(result).firstOrNull()?.let {{ {read} }} ?: JsonNull")
            }
            ValueCount::Optional => format!("completionItems(result).firstOrNull()?.let {{ {read} }}"),
            ValueCount::List => format!("completionItems(result).map {{ {read} }}"),
        })
    }

    /// The out parameter `member` of `function`'s result: its decoded value,
    /// if it's the value, the statements that allocate it and the argument.
    fn out_param(
        &self,
        function: &Function,
        shape: Shape<'_>,
        member: &c_abi::Member,
    ) -> Result<(Option<String>, Vec<String>, String), String> {
        let word = c_abi::result_word(self.model, function)?;
        let local = format!("out{}", names::pascal(&member.name));
        if member.name == c::has(word) {
            return Ok((None, vec![format!("val {local} = scope.arena.allocate(ValueLayout.JAVA_BOOLEAN)")], local));
        }
        let result = function.result.as_ref().ok_or_else(|| format!("`{}` returns nothing", function.id))?;
        let (inner, optional) = match result {
            TypeRef::Optional(inner) | TypeRef::Started(inner) => (&**inner, matches!(result, TypeRef::Optional(_))),
            ty => (ty, false),
        };
        let has = format!("out{}", names::pascal(&c::has(word)));
        match (shape, inner) {
            (Shape::Started(_), _) => Ok((
                Some(format!("ObjectHandle.own({local}.get(ValueLayout.JAVA_LONG, 0L))")),
                vec![format!("val {local} = scope.arena.allocate(ValueLayout.JAVA_LONG)")],
                local,
            )),
            (_, TypeRef::List(item)) => {
                if let Some(input) = &function.result_len {
                    let input_param = function
                        .params
                        .iter()
                        .find(|param| param.name == *input)
                        .ok_or_else(|| format!("`{}` has no `{input}`", function.id))?;
                    let count = format!("{}.size.toLong()", names::camel(&input_param.name));
                    let layout = self.layout(item)?;
                    let read = self.read_slot(item, "it")?;
                    Ok((
                        Some(format!("readList({local}, {count}, {layout}.byteSize()) {{ {read} }}")),
                        vec![format!("val {local} = scope.arena.allocate({layout}, maxOf({count}, 1L))")],
                        local,
                    ))
                } else {
                    let TypeRef::Ref(id) = &**item else {
                        return Err(format!("`{}` returns a list without a view", function.id));
                    };
                    let list = self.model.ty(id)?.c.list.clone().ok_or_else(|| format!("`{id}` has no C list view"))?;
                    let read = self.read_slot(item, "it")?;
                    Ok((
                        Some(format!(
                            "readListView({local}, {list}::items, {list}::count, {list}::item_size) {{ {read} }}"
                        )),
                        vec![
                            format!("val {local} = {list}.allocate(scope.arena)"),
                            format!("{list}.size({local}, {list}.sizeof().toInt())"),
                        ],
                        local,
                    ))
                }
            }
            (_, ty) => {
                let constructor = function.role == Role::Constructor;
                let mut statements = Vec::new();
                let decoded = match ty {
                    TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Object { .. }) => {
                        statements.push(format!("val {local} = scope.arena.allocate(ValueLayout.JAVA_LONG)"));
                        let raw = format!("{local}.get(ValueLayout.JAVA_LONG, 0L)");
                        if constructor {
                            format!("ObjectHandle.own({raw})")
                        } else if optional {
                            format!(
                                "{raw}.takeIf {{ it != 0L }}?.let {{ raw -> Objects.own(raw) {{ {}(it) }} }}",
                                names::ty(id)
                            )
                        } else {
                            format!("Objects.own({raw}) {{ {}(it) }}", names::ty(id))
                        }
                    }
                    TypeRef::Ref(id)
                        if self.is_struct(ty)? || matches!(self.model.ty(id)?.kind, TypeKind::Options { .. }) =>
                    {
                        let def = self.model.ty(id)?;
                        let s = &def.c.name;
                        statements.push(format!("val {local} = {s}.allocate(scope.arena)"));
                        if matches!(
                            def.kind,
                            TypeKind::Record { sized: true, .. }
                                | TypeKind::Options { sized: true, .. }
                                | TypeKind::Union { sized: true, .. }
                        ) {
                            statements.push(format!("{s}.size({local}, {s}.sizeof().toInt())"));
                        }
                        self.read_struct(ty, &local)?
                    }
                    ty => {
                        let layout = self.layout(ty)?;
                        statements.push(format!("val {local} = scope.arena.allocate({layout})"));
                        self.read_slot(ty, &local)?
                    }
                };
                let decoded = if optional && !c_abi::holds_none(self.model, ty)? {
                    format!("if ({has}.get(ValueLayout.JAVA_BOOLEAN, 0L)) {decoded} else null")
                } else {
                    decoded
                };
                Ok((Some(decoded), statements, local))
            }
        }
    }
}

/// The name of callback `id`'s C callback in `Trampolines`.
fn trampoline_name(id: &str) -> String {
    names::camel(id).trim_matches('`').to_owned()
}

/// The layout of a primitive.
fn prim_layout(prim: Prim) -> &'static str {
    match prim {
        Prim::Bool => "ValueLayout.JAVA_BOOLEAN",
        Prim::U8 | Prim::I8 => "ValueLayout.JAVA_BYTE",
        Prim::U16 | Prim::I16 => "ValueLayout.JAVA_SHORT",
        Prim::U32 | Prim::I32 => "ValueLayout.JAVA_INT",
        Prim::U64 | Prim::I64 | Prim::Usize => "ValueLayout.JAVA_LONG",
        Prim::F32 => "ValueLayout.JAVA_FLOAT",
        Prim::F64 => "ValueLayout.JAVA_DOUBLE",
    }
}

/// A file of the JVM source set: the header, the package, the imports that
/// `body` uses, of jextract's classes among them, and `body`.
fn jvm_file(body: &str) -> String {
    let mut imports = BTreeSet::new();
    for (name, import) in [
        ("MemorySegment", "java.lang.foreign.MemorySegment"),
        ("ValueLayout.", "java.lang.foreign.ValueLayout"),
        ("Arena.global", "java.lang.foreign.Arena"),
        ("JsonElement", "kotlinx.serialization.json.JsonElement"),
        ("JsonNull", "kotlinx.serialization.json.JsonNull"),
    ] {
        if body.contains(name) {
            imports.insert(import.to_owned());
        }
    }
    if body.contains(&format!("{C_CLASS}.")) {
        imports.insert(format!("{C_PACKAGE}.{C_CLASS}"));
    }
    // jextract's struct and callback classes: a C name before a member.
    let bytes = body.as_bytes();
    let mut index = 0;
    while let Some(found) = body[index..].find("mln_") {
        let start = index + found;
        let end = start
            + body[start..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(body.len() - start);
        let before = if start > 0 { bytes[start - 1] } else { b' ' };
        let after = bytes.get(end).copied();
        if before != b'.'
            && !(before as char).is_ascii_alphanumeric()
            && before != b'_'
            && matches!(after, Some(b'.' | b':'))
        {
            imports.insert(format!("{C_PACKAGE}.{}", &body[start..end]));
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
