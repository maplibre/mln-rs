//! The binding's values: the Dart types of enums, flags, newtypes, records,
//! options and unions, and the private functions that write each into its
//! C struct and read it back.
//!
//! The generated code's locals start with `$`, which no name of the model's
//! does, so that they never shadow a parameter or field.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use mln_ffi_model::schema::{
    Doc, EnumValue, Field, FlagBit, FlagConstant, Function, TypeDef, TypeKind, TypeRef, Variant,
};

use super::docs::Extra;
use super::{Emitter, Item, names};
use crate::emit::c_abi::{self, Place};
use crate::emit::text::platform_list;

/// Whether an object that a value names is the caller's own, which the
/// library made for it, or one that the library lends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Objects {
    Owned,
    Lent,
}

/// When a field or parameter may be left out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Default {
    Required,
    /// Null, for a nullable value.
    Null,
    /// A constant: an empty list, or the defaults of options.
    Value(String),
}

/// A union variant's class: its payload's, or one of its own.
pub(super) struct VariantClass {
    pub(super) name: String,
    /// Whether the variant's class is its payload's record.
    pub(super) record: bool,
}

impl Emitter<'_, '_> {
    /// The Dart type of a value of `ty`.
    pub(super) fn dart_type(&self, ty: &TypeRef) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(prim) => super::ffi::prim(*prim).1.to_owned(),
            TypeRef::String => "String".to_owned(),
            TypeRef::Json => "Object?".to_owned(),
            TypeRef::Bytes => "List<int>".to_owned(),
            TypeRef::List(inner) => format!("List<{}>", self.dart_type(inner)?),
            TypeRef::Optional(inner) => {
                let inner = self.dart_type(inner)?;
                if inner.ends_with('?') { inner } else { format!("{inner}?") }
            }
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                if let Some(reason) = self.skipped_types.get(id) {
                    return Err(format!("`{id}` is left out: {reason}"));
                }
                match &def.kind {
                    TypeKind::Callback { .. } | TypeKind::Registration { .. } => {
                        return Err(format!("the Dart emitter has no value of the callback `{id}`"));
                    }
                    _ => names::ty(id),
                }
            }
            TypeRef::NativePointer => "ffi.Pointer<ffi.Void>".to_owned(),
            TypeRef::NativeId(_) => "int".to_owned(),
            TypeRef::WebObject => "WebObject".to_owned(),
            TypeRef::ErrorKind => "ErrorKind".to_owned(),
            TypeRef::Wake => "Signal?".to_owned(),
            TypeRef::Completion(_) | TypeRef::Started(_) => {
                return Err(format!("the Dart emitter has no value of {ty:?}"));
            }
        })
    }

    /// When a field of `ty` may be left out: a nullable one is null, and in
    /// options, a list is empty and nested options take their defaults.
    pub(super) fn default(&self, ty: &TypeRef, options: bool) -> Result<Default, String> {
        Ok(match ty {
            TypeRef::Optional(_) | TypeRef::Wake | TypeRef::Json => Default::Null,
            TypeRef::List(_) | TypeRef::Bytes if options => Default::Value("const []".to_owned()),
            TypeRef::Ref(id) if options && matches!(self.model.ty(id)?.kind, TypeKind::Options { .. }) => {
                if self.has_defaults(id)? {
                    Default::Value(format!("const {}()", names::ty(id)))
                } else {
                    Default::Required
                }
            }
            _ => Default::Required,
        })
    }

    /// Whether every field of options `id` has a default.
    fn has_defaults(&self, id: &str) -> Result<bool, String> {
        let TypeKind::Options { fields, .. } = &self.model.ty(id)?.kind else { return Ok(false) };
        for field in fields.iter().filter(|field| !self.supplied(&field.ty)) {
            if self.default(&field.ty, true)? == Default::Required {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether an options field of `ty` is one that the binding leaves
    /// none and doesn't expose: a registration, whose callback the library
    /// would call on its own thread while it waits.
    pub(super) fn supplied(&self, ty: &TypeRef) -> bool {
        matches!(ty, TypeRef::Optional(inner) if matches!(&**inner, TypeRef::Ref(id)
            if matches!(self.model.ty(id).map(|def| &def.kind), Ok(TypeKind::Registration { .. }))))
    }

    /// A named parameter of `field`, as a constructor or function takes it:
    /// `required T name`, `T? name` or `T name = default`, with `this.` for
    /// a constructor's field.
    pub(super) fn named_param(
        &self,
        name: &str,
        ty: &TypeRef,
        default: &Default,
        this: bool,
    ) -> Result<String, String> {
        let dart = self.dart_type(ty)?;
        let prefix = if this { "this." } else { "" };
        let typed = if this { format!("{prefix}{name}") } else { format!("{dart} {name}") };
        Ok(match default {
            Default::Required => format!("required {typed}"),
            Default::Null => typed,
            Default::Value(value) => format!("{typed} = {value}"),
        })
    }

    /// The declaration of `def`, with the static methods `statics` of its
    /// module's free functions, which its class holds.
    pub(super) fn ty_with(&self, def: &TypeDef, statics: Option<&[&Function]>) -> Result<Item, String> {
        match &def.kind {
            TypeKind::Enum { values, .. } => self.enumeration(def, values),
            TypeKind::Flags { .. } => self.flags(def),
            TypeKind::Newtype { inner } => self.newtype(def, inner),
            TypeKind::Record { fields, .. } => self.record(def, fields, false, statics),
            TypeKind::Options { fields, .. } => self.record(def, fields, true, statics),
            TypeKind::Union { variants, .. } => self.union(def, variants, statics),
            TypeKind::Object { phases } => self.object(def, *phases, statics),
            TypeKind::Callback { .. } | TypeKind::Registration { .. } => Ok(Item::default()),
        }
    }

    /// The declaration of `def`, which fails when it has no Dart form.
    pub(super) fn ty(&self, def: &TypeDef) -> Result<Item, String> {
        if let TypeKind::Registration { callback, .. } = &def.kind
            && let Some(reason) = self.skipped_types.get(callback)
        {
            return Err(format!("`{callback}` is left out: {reason}"));
        }
        self.ty_with(def, None)
    }

    pub(super) fn type_doc(&self, def: &TypeDef, notes: Vec<String>) -> String {
        self.doc(&or_words(&def.doc, "A", &def.id), &Extra { notes, ..Extra::default() }, 0)
    }

    fn enumeration(&self, def: &TypeDef, values: &[EnumValue]) -> Result<Item, String> {
        let name = names::ty(&def.id);
        let mut source =
            self.type_doc(def, vec!["A newer library can return values that this binding doesn't name.".to_owned()]);
        let head = format!("extension type const {name}._(int raw) implements Object {{");
        let _ = writeln!(source, "{head}");
        let mut dump = vec![head];
        let mut members = Vec::new();
        for value in values {
            let member = names::member(&value.name);
            if ["raw", "values", "name"].contains(&member.as_str()) {
                return Err(format!("`{}.{}`: the Dart enum declares `{member}` itself", def.id, value.name));
            }
            source.push_str(&self.doc(&or_words(&value.doc, "The value", &value.name), &Extra::default(), 2));
            let line = format!("  static const {name} {member} = {name}._({});", value.value);
            let _ = writeln!(source, "{line}\n");
            dump.push(line);
            members.push((member, value.value));
        }
        let list: Vec<&str> = members.iter().map(|(member, _)| member.as_str()).collect();
        let _ = writeln!(
            source,
            "  /// The values that this binding names.\n  static const List<{name}> values = [{}];\n",
            list.join(", ")
        );
        dump.push(format!("  static const List<{name}> values;"));
        source.push_str(
            "  /// The value's name, or its number for a value that this binding doesn't\n  /// name.\n  String get \
             name => switch (raw) {\n",
        );
        for (member, value) in &members {
            let _ = writeln!(source, "    {value} => '{member}',");
        }
        source.push_str("    _ => '$raw',\n  };\n}\n");
        dump.push("  String get name;".to_owned());
        dump.push("}".to_owned());
        Ok(Item { source, dump })
    }

    fn flags(&self, def: &TypeDef) -> Result<Item, String> {
        let TypeKind::Flags { of, offset, repr, bits, constants } = &def.kind else {
            return Err(format!("`{}` is no flags", def.id));
        };
        let name = names::ty(&def.id);
        let width = repr.bits();
        // Each bit's name and doc, by bit.
        let mut by_bit: BTreeMap<u32, (&str, &Doc)> = BTreeMap::new();
        if let Some(of) = of {
            let TypeKind::Enum { values, .. } = &self.model.ty(of)?.kind else {
                return Err(format!("`{}` is a set of `{of}`, which is no enum", def.id));
            };
            for value in values {
                let Some(bit) = value.value.checked_sub(*offset) else { continue };
                if bit >= width {
                    return Err(format!("`{}.{}` takes bit {bit}, past a u{width}'s", def.id, value.name));
                }
                by_bit.insert(bit, (&value.name, &value.doc));
            }
        } else {
            for FlagBit { name, bit, doc } in bits {
                by_bit.insert(*bit, (name, doc));
            }
        }
        let mut source = self.type_doc(def, Vec::new());
        let head = format!("extension type const {name}(int bits) implements Object {{");
        let _ = writeln!(source, "{head}");
        let mut dump = vec![head];
        let own = ["bits", "without", "contains", "isEmpty", "none"];
        source.push_str("  /// No flag.\n");
        let line = format!("  static const {name} none = {name}(0);");
        let _ = writeln!(source, "{line}\n");
        dump.push(line);
        let mut by_name: BTreeMap<&str, u32> = BTreeMap::new();
        for (bit, (value, doc)) in &by_bit {
            let member = names::member(value);
            if own.contains(&member.as_str()) {
                return Err(format!("`{}.{value}`: the Dart flags declare `{member}` themselves", def.id));
            }
            source.push_str(&self.doc(&or_words(doc, "The flag", value), &Extra::default(), 2));
            let line = format!("  static const {name} {member} = {name}(1 << {bit});");
            let _ = writeln!(source, "{line}\n");
            dump.push(line);
            by_name.insert(value, *bit);
        }
        for FlagConstant { name: constant, values, doc, .. } in constants {
            let member = names::flag_set(constant);
            if by_name.contains_key(constant.as_str()) || own.contains(&member.as_str()) {
                return Err(format!("`{}.{constant}` names both a bit and a set", def.id));
            }
            let mut set = Vec::new();
            for value in values {
                let bit = by_name
                    .get(value.as_str())
                    .ok_or_else(|| format!("`{}.{constant}` names no bit `{value}`", def.id))?;
                set.push(format!("1 << {bit}"));
            }
            // The bits of the set's flags: a const can't read another's
            // `bits`.
            let set = if set.is_empty() { "0".to_owned() } else { set.join(" | ") };
            source.push_str(&self.doc(&or_words(doc, "The flags", constant), &Extra::default(), 2));
            let line = format!("  static const {name} {member} = {name}({set});");
            let _ = writeln!(source, "{line}\n");
            dump.push(line);
        }
        let _ = writeln!(
            source,
            "  /// The flags that either holds.\n  {name} operator |({name} other) => {name}(bits | other.bits);\n\n  \
             /// The flags that both hold.\n  {name} operator &({name} other) => {name}(bits & other.bits);\n\n  /// \
             These flags without `other`'s.\n  {name} without({name} other) => {name}(bits & ~other.bits);\n\n  \
             /// Whether these flags hold each of `other`'s.\n  bool contains({name} other) => bits & other.bits == \
             other.bits;\n\n  /// Whether no flag is set.\n  bool get isEmpty => bits == 0;\n}}"
        );
        dump.extend([
            format!("  {name} operator |({name} other);"),
            format!("  {name} operator &({name} other);"),
            format!("  {name} without({name} other);"),
            format!("  bool contains({name} other);"),
            "  bool get isEmpty;".to_owned(),
            "}".to_owned(),
        ]);
        Ok(Item { source, dump })
    }

    fn newtype(&self, def: &TypeDef, inner: &TypeRef) -> Result<Item, String> {
        let name = names::ty(&def.id);
        let ty = match inner {
            TypeRef::Prim(prim) => super::ffi::prim(*prim).1.to_owned(),
            TypeRef::NativeId(_) | TypeRef::WebObject => "int".to_owned(),
            TypeRef::NativePointer => "ffi.Pointer<ffi.Void>".to_owned(),
            _ => return Err(format!("`{}`: the Dart emitter has no newtype of {inner:?}", def.id)),
        };
        let mut source = self.type_doc(def, Vec::new());
        let line = format!("extension type const {name}({ty} value) implements Object {{}}");
        let _ = writeln!(source, "{line}");
        Ok(Item { source, dump: vec![line] })
    }

    /// The unions whose variant's class is `def`, a record.
    fn unions_of(&self, def: &TypeDef) -> Vec<String> {
        let mut out = Vec::new();
        for union in &self.api().types {
            let TypeKind::Union { variants, .. } = &union.kind else { continue };
            if self.skipped_types.contains_key(&union.id) {
                continue;
            }
            if variants.iter().any(|variant| {
                variant.payload.as_ref() == Some(&TypeRef::Ref(def.id.clone()))
                    && self.variant_class(union, variant).is_ok_and(|class| class.record)
            }) {
                out.push(names::ty(&union.id));
            }
        }
        out
    }

    /// A record's class, or with `options` an options type's, whose fields
    /// have their defaults.
    fn record(
        &self,
        def: &TypeDef,
        fields: &[Field],
        options: bool,
        statics: Option<&[&Function]>,
    ) -> Result<Item, String> {
        let name = names::ty(&def.id);
        let fields: Vec<&Field> = fields.iter().filter(|field| !self.supplied(&field.ty)).collect();
        let unions = self.unions_of(def);
        let implements = if unions.is_empty() { String::new() } else { format!(" implements {}", unions.join(", ")) };
        let mut source = self.type_doc(def, Vec::new());
        let head = format!("final class {name}{implements} {{");
        let _ = writeln!(source, "{head}");
        let mut dump = vec![head];
        let mut params = Vec::new();
        let mut dump_params = Vec::new();
        for field in &fields {
            let member = names::member(&field.name);
            let default = self.default(&field.ty, options)?;
            params.push(self.named_param(&member, &field.ty, &default, true)?);
            dump_params.push(self.named_param(&member, &field.ty, &default, false)?);
        }
        let constructor = if params.is_empty() {
            format!("const {name}()")
        } else {
            format!("const {name}({{{}}})", params.join(", "))
        };
        let _ = writeln!(
            source,
            "  /// A {} of the fields' values.\n  {constructor};",
            if options { "set of options" } else { "value" }
        );
        dump.push(if dump_params.is_empty() {
            format!("  const {name}();")
        } else {
            format!("  const {name}({{{}}});", dump_params.join(", "))
        });
        for field in &fields {
            let member = names::member(&field.name);
            if ["copyWith"].contains(&member.as_str()) {
                return Err(format!("`{}.{}`: the Dart class declares `{member}` itself", def.id, field.name));
            }
            source.push('\n');
            source.push_str(&self.doc(&or_words(&field.doc, "The", &field.name), &Extra::default(), 2));
            let line = format!("  final {} {member};", self.dart_type(&field.ty)?);
            let _ = writeln!(source, "{line}");
            dump.push(line);
        }
        Self::value_members(
            &mut source,
            &name,
            &fields.iter().map(|field| names::member(&field.name)).collect::<Vec<_>>(),
        );
        if let Some(statics) = statics {
            for function in statics {
                let item = self.function(function)?;
                source.push('\n');
                source.push_str(&item.source);
                dump.extend(item.dump);
            }
        }
        source.push_str("}\n");
        dump.push("}".to_owned());
        Ok(Item { source, dump })
    }

    /// `==`, `hashCode` and `toString` of a value class of `fields`.
    fn value_members(source: &mut String, name: &str, fields: &[String]) {
        let equal: Vec<String> = fields.iter().map(|field| format!("rt.valueEquals({field}, other.{field})")).collect();
        let equal = if equal.is_empty() { String::new() } else { format!(" &&\n      {}", equal.join(" &&\n      ")) };
        let hashes: Vec<String> = fields.iter().map(|field| format!("rt.valueHash({field})")).collect();
        let shown: Vec<String> = fields.iter().map(|field| format!("{field}: ${field}")).collect();
        let _ = writeln!(
            source,
            "\n  @override\n  bool operator ==(Object other) =>\n      other is {name}{equal};\n\n  @override\n  int \
             get hashCode => Object.hashAll([{}]);\n\n  @override\n  String toString() => '{name}({})';",
            hashes.join(", "),
            shown.join(", ")
        );
    }

    /// The class of `union`'s `variant`: the payload's record when no
    /// other variant carries it, or `<Variant><Union>`.
    pub(super) fn variant_class(&self, union: &TypeDef, variant: &Variant) -> Result<VariantClass, String> {
        let TypeKind::Union { variants, .. } = &union.kind else {
            return Err(format!("`{}` isn't a union", union.id));
        };
        if let Some(TypeRef::Ref(id)) = &variant.payload {
            let def = self.model.ty(id)?;
            let shared = variants.iter().filter(|other| other.payload == variant.payload).count() > 1;
            if matches!(def.kind, TypeKind::Record { .. }) && !shared {
                return Ok(VariantClass { name: names::ty(id), record: true });
            }
        }
        Ok(VariantClass { name: format!("{}{}", names::pascal(&variant.name), names::ty(&union.id)), record: false })
    }

    fn union(&self, def: &TypeDef, variants: &[Variant], statics: Option<&[&Function]>) -> Result<Item, String> {
        let name = names::ty(&def.id);
        c_abi::union_members(self.model, def)?;
        let mut source = self.type_doc(def, Vec::new());
        let head = format!("sealed class {name} {{");
        let _ = writeln!(source, "{head}");
        let mut dump = vec![head];
        if let Some(statics) = statics {
            for (index, function) in statics.iter().enumerate() {
                let item = self.function(function)?;
                if index > 0 {
                    source.push('\n');
                }
                source.push_str(&item.source);
                dump.extend(item.dump);
            }
        }
        source.push_str("}\n");
        dump.push("}".to_owned());
        for variant in variants {
            let class = self.variant_class(def, variant)?;
            if class.record {
                continue;
            }
            if self.api().types.iter().any(|other| names::ty(&other.id) == class.name) {
                return Err(format!("`{}`'s variant class `{}` names another type", def.id, class.name));
            }
            let mut notes = Vec::new();
            if let Some(platforms) = &variant.platforms {
                notes.push(format!("Only on {}.", platform_list(platforms)));
            }
            source.push('\n');
            source.push_str(&self.doc(
                &or_words(&variant.doc, "The variant", &variant.name),
                &Extra { notes, ..Extra::default() },
                0,
            ));
            let class_name = &class.name;
            let head = format!("final class {class_name} implements {name} {{");
            let _ = writeln!(source, "{head}");
            dump.push(head);
            match &variant.payload {
                None => {
                    let _ = writeln!(source, "  /// The variant.\n  const {class_name}();");
                    dump.push(format!("  const {class_name}();"));
                    Self::value_members(&mut source, class_name, &[]);
                }
                Some(payload) => {
                    let ty = self.dart_type(payload)?;
                    let _ = writeln!(
                        source,
                        "  /// The variant of `value`.\n  const {class_name}(this.value);\n\n  /// The variant's \
                         value.\n  final {ty} value;"
                    );
                    dump.push(format!("  const {class_name}({ty} value);"));
                    dump.push(format!("  final {ty} value;"));
                    Self::value_members(&mut source, class_name, &["value".to_owned()]);
                }
            }
            source.push_str("}\n");
            dump.push("}".to_owned());
        }
        Ok(Item { source, dump })
    }

    /// The C struct type of `def` in `api.dart`.
    fn c_struct(def: &TypeDef) -> String {
        format!("c.{}", def.c.name)
    }

    /// The private function that writes a value of record, options or
    /// union `def` into its C struct: `_encode<Type>($e, $out, value)`, or
    /// for options, their fields as named arguments.
    pub(super) fn encoder(&self, def: &TypeDef) -> Result<String, String> {
        let name = names::pascal(&def.id);
        let c_type = Self::c_struct(def);
        let mut out = String::new();
        match &def.kind {
            TypeKind::Record { sized, fields } => {
                c_abi::record_members(self.model, def)?;
                let _ =
                    writeln!(out, "void _encode{name}(rt.Encoder $e, {c_type} $out, {} $value) {{", names::ty(&def.id));
                if *sized {
                    let _ = writeln!(out, "  $out.size = ffi.sizeOf<{c_type}>();");
                }
                for field in fields {
                    let value = format!("$value.{}", names::member(&field.name));
                    for line in self.write_field(def, field, &value)? {
                        let _ = writeln!(out, "  {line}");
                    }
                }
                out.push_str("}\n");
            }
            TypeKind::Options { sized, fields } => {
                c_abi::record_members(self.model, def)?;
                let params: Vec<String> = fields
                    .iter()
                    .filter(|field| !self.supplied(&field.ty))
                    .map(|field| Ok(format!("required {} {}", self.dart_type(&field.ty)?, names::member(&field.name))))
                    .collect::<Result<_, String>>()?;
                let params = if params.is_empty() { String::new() } else { format!(", {{{}}}", params.join(", ")) };
                let _ = writeln!(out, "void _encode{name}(rt.Encoder $e, {c_type} $out{params}) {{");
                if *sized {
                    let _ = writeln!(out, "  $out.size = ffi.sizeOf<{c_type}>();");
                }
                for field in fields.iter().filter(|field| !self.supplied(&field.ty)) {
                    for line in self.write_field(def, field, &names::member(&field.name))? {
                        let _ = writeln!(out, "  {line}");
                    }
                }
                out.push_str("}\n");
            }
            TypeKind::Union { sized, variants, .. } => {
                c_abi::union_members(self.model, def)?;
                let _ =
                    writeln!(out, "void _encode{name}(rt.Encoder $e, {c_type} $out, {} $value) {{", names::ty(&def.id));
                if *sized {
                    let _ = writeln!(out, "  $out.size = ffi.sizeOf<{c_type}>();");
                }
                out.push_str("  switch ($value) {\n");
                for variant in variants {
                    let class = self.variant_class(def, variant)?;
                    let target = format!("$out.data.{}", variant.name);
                    match &variant.payload {
                        None => {
                            let _ = writeln!(out, "    case {}():\n      $out.kind = {};", class.name, variant.value);
                        }
                        Some(payload) => {
                            let value = if class.record { "$variant" } else { "$variant.value" };
                            let _ = writeln!(
                                out,
                                "    case final {} $variant:\n      $out.kind = {};",
                                class.name, variant.value
                            );
                            for line in self.write_value(payload, value, &target)? {
                                let _ = writeln!(out, "      {line}");
                            }
                        }
                    }
                }
                out.push_str("  }\n}\n");
            }
            _ => return Err(format!("the Dart emitter encodes no `{}`", def.id)),
        }
        Ok(out)
    }

    /// The private function that reads a value of record, options or union
    /// `def` from its C struct: `_decode<Type>($raw)`.
    pub(super) fn decoder(&self, def: &TypeDef) -> Result<String, String> {
        let name = names::pascal(&def.id);
        let ty = names::ty(&def.id);
        let c_type = Self::c_struct(def);
        let mut out = String::new();
        match &def.kind {
            TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
                c_abi::record_members(self.model, def)?;
                if matches!(def.kind, TypeKind::Options { .. }) && !self.option_classes.contains(&def.id) {
                    return Err(format!("the Dart emitter has no class of options `{}`", def.id));
                }
                let _ = writeln!(out, "{ty} _decode{name}({c_type} $raw) => {ty}(");
                for field in fields.iter().filter(|field| !self.supplied(&field.ty)) {
                    let value = self.read_field(def, field)?;
                    let _ = writeln!(out, "  {}: {value},", names::member(&field.name));
                }
                out.push_str(");\n");
            }
            TypeKind::Union { variants, .. } => {
                c_abi::union_members(self.model, def)?;
                let _ = writeln!(out, "{ty} _decode{name}({c_type} $raw) => switch ($raw.kind) {{");
                for variant in variants {
                    let class = self.variant_class(def, variant)?;
                    let value = match &variant.payload {
                        None => format!("const {}()", class.name),
                        Some(payload) => {
                            let read = self.read(payload, &format!("$raw.data.{}", variant.name), Objects::Lent)?;
                            if class.record { read } else { format!("{}({read})", class.name) }
                        }
                    };
                    let _ = writeln!(out, "  {} => {value},", variant.value);
                }
                let _ = writeln!(
                    out,
                    "  final $kind => throw FailedException(\n    'the library returned a {ty} of kind ${{$kind}}, which \
                     this binding doesn\\'t know',\n  ),\n}};"
                );
            }
            _ => return Err(format!("the Dart emitter decodes no `{}`", def.id)),
        }
        Ok(out)
    }

    /// The mask of `field`'s bit, `1 << bit`, if it has one.
    fn bit(field: &Field) -> Option<String> {
        field.bit.get().map(|bit| format!("1 << {bit}"))
    }

    /// The statements that write `value`, a Dart value of `field` of
    /// `def`, into the struct `$out`.
    pub(super) fn write_field(&self, def: &TypeDef, field: &Field, value: &str) -> Result<Vec<String>, String> {
        let member = format!("$out.{}", field.name);
        let count = || {
            field
                .c
                .as_ref()
                .and_then(|c| c.count.as_deref())
                .ok_or_else(|| format!("`{}.{}` has no C count", def.id, field.name))
        };
        if let Some(mask) = Self::bit(field) {
            let TypeRef::Optional(inner) = &field.ty else {
                return Err(format!("`{}.{}` has a bit but isn't optional", def.id, field.name));
            };
            let local = format!("${}", names::member(&field.name).trim_end_matches('_'));
            let mut lines = vec![format!("if ({value} case final {local}?) {{"), format!("  $out.fields |= {mask};")];
            let inner_lines = match &**inner {
                TypeRef::List(_) | TypeRef::Bytes => self.write_list(&field.ty, &local, &member, count()?, field)?,
                inner => self.write_value(inner, &local, &member)?,
            };
            lines.extend(inner_lines.into_iter().map(|line| format!("  {line}")));
            lines.push("}".to_owned());
            return Ok(lines);
        }
        match &field.ty {
            TypeRef::Wake => Ok(vec![
                format!("if ({value} case final $wake?) {{"),
                format!("  rt.encodeWake($e, {member}, $wake);"),
                "}".to_owned(),
            ]),
            TypeRef::List(item) if field.capacity.is_some() => {
                let capacity = field.capacity.as_deref().unwrap_or_default();
                let capacity = self.model.constant(capacity).ok_or_else(|| format!("no constant `{capacity}`"))?.value;
                let mut lines = vec![
                    format!("$e.checkCapacity({value}, {capacity}, '{}');", names::member(&field.name)),
                    format!("for (var $i = 0; $i < {value}.length; $i++) {{"),
                ];
                let item_lines = self.write_value(item, &format!("{value}[$i]"), &format!("{member}[$i]"))?;
                lines.extend(item_lines.into_iter().map(|line| format!("  {line}")));
                lines.push("}".to_owned());
                lines.push(format!("$out.{} = {value}.length;", count()?));
                Ok(lines)
            }
            TypeRef::List(_) | TypeRef::Bytes => self.write_list(&field.ty, value, &member, count()?, field),
            TypeRef::Optional(inner) => Ok(vec![self.write_none(inner, value, &member)?]),
            ty => self.write_value(ty, value, &member),
        }
    }

    /// The statement that writes `value`, an optional Dart value of `inner`
    /// whose C form holds none itself, to `target`.
    fn write_none(&self, inner: &TypeRef, value: &str, target: &str) -> Result<String, String> {
        Ok(match inner {
            TypeRef::String => format!("$e.optionalText({target}, {value});"),
            TypeRef::Json => format!("$e.optionalJson({target}, {value});"),
            TypeRef::NativePointer => format!("{target} = {value} ?? ffi.nullptr;"),
            TypeRef::NativeId(_) => format!("{target} = {value} ?? 0;"),
            TypeRef::WebObject => format!("{target} = {value}?.id ?? 0;"),
            TypeRef::ErrorKind => format!("{target} = c.statusOf({value});"),
            TypeRef::Ref(id) => match &self.model.ty(id)?.kind {
                TypeKind::Object { .. } => format!("{target} = {value}?._handle.handle ?? 0;"),
                kind if kind.is_platform_newtype() => {
                    let none = if matches!(kind, TypeKind::Newtype { inner: TypeRef::NativePointer }) {
                        "ffi.nullptr"
                    } else {
                        "0"
                    };
                    format!("{target} = {value}?.value ?? {none};")
                }
                _ => return Err(format!("the Dart emitter writes no optional `{id}` without a bit")),
            },
            other => return Err(format!("the Dart emitter writes no optional {other:?} without a bit")),
        })
    }

    /// The statements that write list or bytes `value` to pointer `target`
    /// and its count, and stride, of `field`.
    fn write_list(
        &self,
        ty: &TypeRef,
        value: &str,
        target: &str,
        count: &str,
        field: &Field,
    ) -> Result<Vec<String>, String> {
        let ty = match ty {
            TypeRef::Optional(inner) => &**inner,
            ty => ty,
        };
        let mut lines = match ty {
            TypeRef::Bytes => vec![format!("{target} = $e.bytes({value});")],
            TypeRef::List(item) => {
                let c_item = self.c_value(item, Place::Field)?;
                let native = self.native(&c_item)?;
                let field_name = target.rsplit_once('.').map_or(target, |(_, name)| name);
                let local = format!("${}Items", names::member(field_name).trim_end_matches('_'));
                let mut lines = vec![
                    format!("final {local} = {value}.isEmpty ? ffi.nullptr : $e<{native}>({value}.length);"),
                    format!("for (var $i = 0; $i < {value}.length; $i++) {{"),
                ];
                let item_lines = self.write_value(item, &format!("{value}[$i]"), &format!("{local}[$i]"))?;
                lines.extend(item_lines.into_iter().map(|line| format!("  {line}")));
                lines.push("}".to_owned());
                lines.push(format!("{target} = {local};"));
                lines
            }
            other => return Err(format!("{other:?} is no list")),
        };
        let parent = target.rsplit_once('.').map_or("$out", |(parent, _)| parent);
        lines.push(format!("{parent}.{count} = {value}.length;"));
        if let (Some(stride), TypeRef::List(item)) = (field.c.as_ref().and_then(|c| c.stride.as_deref()), ty) {
            let native = self.native(&self.c_value(item, Place::Field)?)?;
            lines.push(format!("{parent}.{stride} = ffi.sizeOf<{native}>();"));
        }
        Ok(lines)
    }

    /// The statements that write `value`, a Dart value of `ty` that is one
    /// C member, to `target`, a field or an item of a pointer or array.
    pub(super) fn write_value(&self, ty: &TypeRef, value: &str, target: &str) -> Result<Vec<String>, String> {
        let line = match ty {
            TypeRef::Prim(_) | TypeRef::NativeId(_) | TypeRef::NativePointer => format!("{target} = {value};"),
            TypeRef::String => format!("$e.text({target}, {value});"),
            TypeRef::Json => format!("$e.json({target}, {value});"),
            TypeRef::WebObject => format!("{target} = {value}.id;"),
            TypeRef::ErrorKind => format!("{target} = c.statusOf({value});"),
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                match &def.kind {
                    TypeKind::Enum { .. } => format!("{target} = {value}.raw;"),
                    TypeKind::Newtype { .. } => format!("{target} = {value}.value;"),
                    TypeKind::Flags { .. } => format!("{target} = {value}.bits;"),
                    TypeKind::Object { .. } => format!("{target} = {value}._handle.handle;"),
                    TypeKind::Record { .. } | TypeKind::Union { .. } => {
                        self.need_encode(id);
                        format!("_encode{}($e, {target}, {value});", names::pascal(id))
                    }
                    TypeKind::Options { fields, .. } => {
                        self.need_encode(id);
                        let args: Vec<String> = fields
                            .iter()
                            .filter(|field| !self.supplied(&field.ty))
                            .map(|field| {
                                let member = names::member(&field.name);
                                format!("{member}: {value}.{member}")
                            })
                            .collect();
                        let args = if args.is_empty() { String::new() } else { format!(", {}", args.join(", ")) };
                        format!("_encode{}($e, {target}{args});", names::pascal(id))
                    }
                    _ => return Err(format!("the Dart emitter writes no `{id}` in place")),
                }
            }
            other => return Err(format!("the Dart emitter writes no {other:?} in place")),
        };
        Ok(vec![line])
    }

    /// The Dart value of `field` of `def` in the C struct `$raw`.
    fn read_field(&self, def: &TypeDef, field: &Field) -> Result<String, String> {
        let member = format!("$raw.{}", field.name);
        let count = || {
            field
                .c
                .as_ref()
                .and_then(|c| c.count.as_deref())
                .ok_or_else(|| format!("`{}.{}` has no C count", def.id, field.name))
        };
        if let (Some(mask), TypeRef::Optional(inner)) = (Self::bit(field), &field.ty) {
            let value = match &**inner {
                TypeRef::List(_) | TypeRef::Bytes => self.read_list(def, field, inner, &member, count()?)?,
                inner => self.read(inner, &member, Objects::Lent)?,
            };
            return Ok(format!("$raw.fields & ({mask}) != 0 ? {value} : null"));
        }
        match &field.ty {
            TypeRef::Wake => Err("the Dart emitter reads no wake".to_owned()),
            TypeRef::List(item) if field.capacity.is_some() => {
                let value = self.read(item, &format!("{member}[$i]"), Objects::Lent)?;
                Ok(format!("[for (var $i = 0; $i < $raw.{}; $i++) {value}]", count()?))
            }
            TypeRef::List(_) | TypeRef::Bytes => self.read_list(def, field, &field.ty, &member, count()?),
            ty => self.read(ty, &member, Objects::Lent),
        }
    }

    /// The Dart value of list or bytes `member` of type `ty`, `field` of
    /// `def`, whose count is `$raw.<count>`.
    fn read_list(
        &self,
        def: &TypeDef,
        field: &Field,
        ty: &TypeRef,
        member: &str,
        count: &str,
    ) -> Result<String, String> {
        match ty {
            TypeRef::Bytes => Ok(format!("rt.bytesOf({member}, $raw.{count})")),
            TypeRef::List(item) => {
                let c_item = self.c_value(item, Place::Field)?;
                let at = match field.c.as_ref().and_then(|c| c.stride.as_deref()) {
                    Some(stride) => format!("rt.itemAt<{}>({member}, $raw.{stride}, $i).ref", self.native(&c_item)?),
                    None => format!("{member}[$i]"),
                };
                let value = self.read(item, &at, Objects::Lent)?;
                Ok(format!("[for (var $i = 0; $i < $raw.{count}; $i++) {value}]"))
            }
            other => Err(format!("`{}.{}`: {other:?} is no list", def.id, field.name)),
        }
    }

    /// The Dart value of `raw`, a C member of `ty`, whose objects are
    /// `objects`.
    pub(super) fn read(&self, ty: &TypeRef, raw: &str, objects: Objects) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(_) | TypeRef::NativeId(_) | TypeRef::NativePointer => raw.to_owned(),
            TypeRef::String => format!("rt.textOf({raw})"),
            TypeRef::Json => format!("rt.jsonOf({raw})"),
            TypeRef::WebObject => format!("WebObject({raw})"),
            TypeRef::ErrorKind => format!("c.errorKindOf({raw}) ?? ErrorKind.failed"),
            TypeRef::Optional(inner) => match &**inner {
                TypeRef::String => format!("rt.optionalTextOf({raw})"),
                TypeRef::Json => format!("rt.optionalJsonOf({raw})"),
                TypeRef::NativePointer => format!("{raw} == ffi.nullptr ? null : {raw}"),
                TypeRef::NativeId(_) => format!("{raw} == 0 ? null : {raw}"),
                TypeRef::WebObject => format!("{raw} == 0 ? null : WebObject({raw})"),
                TypeRef::ErrorKind => format!("c.errorKindOf({raw})"),
                TypeRef::Ref(id) => match &self.model.ty(id)?.kind {
                    TypeKind::Object { .. } => match objects {
                        Objects::Owned => format!("{raw} == 0 ? null : {}._({raw})", names::ty(id)),
                        Objects::Lent => format!("rt.NativeHandle.lookup<{}>({raw})", names::ty(id)),
                    },
                    TypeKind::Newtype { inner: TypeRef::NativePointer } => {
                        format!("{raw} == ffi.nullptr ? null : {}({raw})", names::ty(id))
                    }
                    kind if kind.is_platform_newtype() => format!("{raw} == 0 ? null : {}({raw})", names::ty(id)),
                    _ => return Err(format!("the Dart emitter reads no optional `{id}` without a bit")),
                },
                other => return Err(format!("the Dart emitter reads no optional {other:?} without a bit")),
            },
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                let name = names::ty(id);
                match &def.kind {
                    TypeKind::Enum { .. } => format!("{name}._({raw})"),
                    TypeKind::Newtype { .. } | TypeKind::Flags { .. } => format!("{name}({raw})"),
                    TypeKind::Object { .. } => match objects {
                        Objects::Owned => format!("{name}._({raw})"),
                        Objects::Lent => format!("rt.NativeHandle.lent<{name}>({raw})"),
                    },
                    TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Union { .. } => {
                        self.need_decode(id);
                        format!("_decode{}({raw})", names::pascal(id))
                    }
                    _ => return Err(format!("the Dart emitter reads no `{id}`")),
                }
            }
            other => return Err(format!("the Dart emitter reads no {other:?}")),
        })
    }
}

/// `doc`, or for an empty one, a summary that names the item: `what` and
/// the words of `name`, such as "The zoom".
pub(super) fn or_words(doc: &Doc, what: &str, name: &str) -> Doc {
    if !doc.summary.is_empty() {
        return doc.clone();
    }
    Doc { summary: format!("{what} {}.", crate::emit::text::words(name)), ..doc.clone() }
}
