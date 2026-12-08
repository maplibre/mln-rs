//! `ffi.dart`: the C API's declarations as `dart:ffi` gives them, from the
//! shared C ABI (`super::c_abi`) alone: a struct or union class for each C
//! struct, an alias of its native integer for each integer typedef, a
//! function pointer alias for each callback, and an `@Native` external for
//! each function. The handwritten runtime's `c.dart` declares C's own
//! primitives, which this file exports.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use mln_ffi_model::index::Index as Model;
use mln_ffi_model::schema::{IdWidth, Prim, TypeKind, TypeRef};

use crate::emit::c_abi::{self, CType, Member, ModuleFunction, Returns, Signature};

/// What a C typedef is in `dart:ffi`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Named {
    /// An integer: its native type, such as `Uint32`.
    Int(&'static str),
    /// A struct, or a union, of the generated file or of `c.dart`.
    Struct,
    /// A pointer: a function pointer, or a platform object's.
    Pointer,
    /// An opaque struct that only a pointer points to.
    Opaque,
}

/// The C typedefs that `c.dart` and this file declare, by name.
pub(crate) struct Types {
    pub(crate) named: BTreeMap<String, Named>,
}

/// The native integer of `prim` and the Dart type of its value.
pub(crate) fn prim(prim: Prim) -> (&'static str, &'static str) {
    match prim {
        Prim::Bool => ("Bool", "bool"),
        Prim::U8 => ("Uint8", "int"),
        Prim::U16 => ("Uint16", "int"),
        Prim::U32 => ("Uint32", "int"),
        Prim::U64 => ("Uint64", "int"),
        Prim::I8 => ("Int8", "int"),
        Prim::I16 => ("Int16", "int"),
        Prim::I32 => ("Int32", "int"),
        Prim::I64 => ("Int64", "int"),
        Prim::F32 => ("Float", "double"),
        Prim::F64 => ("Double", "double"),
        Prim::Usize => ("Size", "int"),
    }
}

/// The native type of a C scalar, by its C name.
fn scalar(name: &str) -> Result<(&'static str, &'static str), String> {
    Ok(match name {
        "bool" => ("Bool", "bool"),
        "uint8_t" => ("Uint8", "int"),
        "uint16_t" => ("Uint16", "int"),
        "uint32_t" => ("Uint32", "int"),
        "uint64_t" => ("Uint64", "int"),
        "int8_t" => ("Int8", "int"),
        "int16_t" => ("Int16", "int"),
        "int32_t" => ("Int32", "int"),
        "int64_t" => ("Int64", "int"),
        "float" => ("Float", "double"),
        "double" => ("Double", "double"),
        "size_t" => ("Size", "int"),
        "char" => ("Char", "int"),
        other => return Err(format!("no dart:ffi type for the C scalar `{other}`")),
    })
}

impl Types {
    /// The typedefs of `model` and of `c.dart`.
    pub(crate) fn new(model: &Model<'_>) -> Self {
        let mut named = BTreeMap::new();
        for name in ["mln_buffer_view", "mln_wake", "mln_completion", "mln_diagnostic", "mln_completion_result"] {
            named.insert(name.to_owned(), Named::Struct);
        }
        named.insert("mln_user_data_release".to_owned(), Named::Pointer);
        named.insert("mln_status".to_owned(), Named::Int("Int32"));
        named.insert("mln_delivery_queue".to_owned(), Named::Int("Uint64"));
        named.insert("mln_web_object".to_owned(), Named::Int("Uint32"));
        for def in &model.api.types {
            let int = |repr: mln_ffi_model::schema::Repr| prim(repr.prim()).0;
            let kind = match &def.kind {
                TypeKind::Object { .. } => Named::Int("Uint64"),
                TypeKind::Enum { repr, .. } | TypeKind::Flags { repr, .. } => Named::Int(int(*repr)),
                TypeKind::Newtype { inner } => match inner {
                    TypeRef::Prim(inner) => Named::Int(prim(*inner).0),
                    TypeRef::NativeId(IdWidth::U32) | TypeRef::WebObject => Named::Int("Uint32"),
                    TypeRef::NativeId(IdWidth::U64) => Named::Int("Uint64"),
                    _ => Named::Pointer,
                },
                TypeKind::Record { .. }
                | TypeKind::Options { .. }
                | TypeKind::Union { .. }
                | TypeKind::Registration { .. } => Named::Struct,
                TypeKind::Callback { .. } => Named::Pointer,
            };
            named.insert(def.c.name.clone(), kind);
            if let TypeKind::Union { repr, .. } = &def.kind {
                if let Some(kind) = &def.c.kind {
                    named.insert(kind.clone(), Named::Int(int(*repr)));
                }
                if let Some(data) = &def.c.data {
                    named.insert(data.clone(), Named::Struct);
                }
            }
            if let Some(mask) = &def.c.fields {
                named.insert(mask.clone(), Named::Int("Uint32"));
            }
            if let Some(list) = &def.c.list {
                named.insert(list.clone(), Named::Struct);
            }
            if c_abi::callback_out(model, def).ok().flatten().is_some_and(|out| out.name == "out_response") {
                named.insert(c_abi::response(def), Named::Opaque);
            }
        }
        Self { named }
    }

    fn named(&self, name: &str) -> Result<&Named, String> {
        self.named.get(name).ok_or_else(|| format!("no dart:ffi declaration of the C type `{name}`"))
    }

    /// The native type of `ty`, as a type argument, with `ffi` and `c` the
    /// prefixes of `dart:ffi` and of the C declarations.
    pub(crate) fn native(&self, ty: &CType, ffi: &str, c: &str) -> Result<String, String> {
        Ok(match ty {
            CType::Scalar(name, _) => format!("{ffi}{}", scalar(name)?.0),
            CType::Named(name) => {
                self.named(name)?;
                format!("{c}{name}")
            }
            CType::Void => format!("{ffi}Void"),
            CType::Pointer { to, .. } => format!("{ffi}Pointer<{}>", self.native(to, ffi, c)?),
            CType::Array { of, .. } => format!("{ffi}Array<{}>", self.native(of, ffi, c)?),
        })
    }

    /// The Dart type of a value of `ty`, as a parameter, field or result.
    pub(crate) fn dart(&self, ty: &CType, ffi: &str, c: &str) -> Result<String, String> {
        Ok(match ty {
            CType::Scalar(name, _) => scalar(name)?.1.to_owned(),
            CType::Named(name) => match self.named(name)? {
                Named::Int(_) => "int".to_owned(),
                Named::Struct | Named::Pointer | Named::Opaque => format!("{c}{name}"),
            },
            CType::Void => "void".to_owned(),
            CType::Pointer { .. } | CType::Array { .. } => self.native(ty, ffi, c)?,
        })
    }

    /// The annotation of a struct's field of `ty`, if its Dart type needs
    /// one, and `len` the value of an array's length.
    fn annotation(&self, ty: &CType, len: Option<i128>) -> Result<Option<String>, String> {
        Ok(match ty {
            CType::Scalar(name, _) => Some(format!("@{}()", scalar(name)?.0)),
            CType::Named(name) => match self.named(name)? {
                Named::Int(_) => Some(format!("@{name}()")),
                _ => None,
            },
            CType::Array { .. } => Some(format!("@Array({})", len.ok_or("an array without a length")?)),
            CType::Void | CType::Pointer { .. } => None,
        })
    }
}

/// A C name as a Dart identifier.
fn ident(name: &str) -> String {
    if super::names::reserved(name) { format!("{name}_") } else { name.to_owned() }
}

/// The text of `ffi.dart` for `model`.
///
/// # Errors
///
/// When a C form has no `dart:ffi` form.
pub(crate) fn file(model: &Model<'_>) -> Result<String, String> {
    let types = Types::new(model);
    let mut out = String::from(HEADER);
    let _ = writeln!(
        out,
        "\n/// The API epoch of the headers that the binding is generated from.\nconst int apiEpoch = {};",
        model.api.epoch
    );
    out.push_str(
        "\ntypedef mln_status = Int32;\ntypedef mln_delivery_queue = Uint64;\ntypedef mln_web_object = Uint32;\n",
    );
    // The lengths of fixed arrays, by their constants' C names.
    let lengths: BTreeMap<&str, i128> =
        model.api.constants.iter().map(|constant| (constant.c.as_str(), constant.value)).collect();
    let structure = |out: &mut String, name: &str, base: &str, members: &[Member]| -> Result<(), String> {
        let _ = writeln!(out, "\nfinal class {name} extends {base} {{");
        for member in members {
            let len = match &member.ty {
                CType::Array { len, .. } => {
                    Some(*lengths.get(len.as_str()).ok_or_else(|| format!("no constant `{len}`"))?)
                }
                _ => None,
            };
            if let Some(annotation) = types.annotation(&member.ty, len)? {
                let _ = writeln!(out, "  {annotation}");
            }
            let _ = writeln!(out, "  external {} {};", types.dart(&member.ty, "", "")?, ident(&member.name));
        }
        out.push_str("}\n");
        Ok(())
    };
    for module in &model.api.modules {
        for def in model.api.types.iter().filter(|def| def.module == module.name) {
            if c_abi::flattened_only(model, def) {
                continue;
            }
            let name = &def.c.name;
            match &def.kind {
                TypeKind::Object { .. } => {
                    let _ = writeln!(out, "\ntypedef {name} = Uint64;");
                }
                TypeKind::Enum { .. } | TypeKind::Flags { .. } => {
                    let Named::Int(int) = types.named(name)? else { continue };
                    let _ = writeln!(out, "\ntypedef {name} = {int};");
                }
                TypeKind::Newtype { .. } => match types.named(name)? {
                    Named::Int(int) => {
                        let _ = writeln!(out, "\ntypedef {name} = {int};");
                    }
                    _ => {
                        let _ = writeln!(out, "\ntypedef {name} = Pointer<Void>;");
                    }
                },
                TypeKind::Record { .. } | TypeKind::Options { .. } => {
                    let Ok(members) = c_abi::record_members(model, def) else { continue };
                    if let Some(mask) = &def.c.fields {
                        let _ = writeln!(out, "\ntypedef {mask} = Uint32;");
                    }
                    structure(&mut out, name, "Struct", &members)?;
                    if let Ok(members) = c_abi::list_members(model, def) {
                        let list = def.c.list.as_deref().unwrap_or_default();
                        structure(&mut out, list, "Struct", &members)?;
                    }
                }
                TypeKind::Union { .. } => {
                    let Ok((data, members)) = c_abi::union_members(model, def) else { continue };
                    if let Some(kind) = &def.c.kind {
                        let Named::Int(int) = types.named(kind)? else { continue };
                        let _ = writeln!(out, "\ntypedef {kind} = {int};");
                    }
                    if let Some(data_name) = &def.c.data {
                        structure(&mut out, data_name, "Union", &data)?;
                    }
                    structure(&mut out, name, "Struct", &members)?;
                    if let Ok(members) = c_abi::list_members(model, def) {
                        let list = def.c.list.as_deref().unwrap_or_default();
                        structure(&mut out, list, "Struct", &members)?;
                    }
                }
                TypeKind::Callback { .. } => {
                    let TypeKind::Callback { params, .. } = &def.kind else { continue };
                    let Ok(mut members) = c_abi::callback_params(model, params) else { continue };
                    let Ok(response) = c_abi::callback_out(model, def) else { continue };
                    if let Some(out_member) = &response {
                        if out_member.name == "out_response" {
                            let _ = writeln!(out, "\nfinal class {} extends Opaque {{}}", c_abi::response(def));
                        }
                        members.push(out_member.clone());
                    }
                    let returns = if c_abi::callback_returns_status(def) { "mln_status" } else { "Void" };
                    let params = members
                        .iter()
                        .map(|member| Ok(format!("{} {}", types.native(&member.ty, "", "")?, ident(&member.name))))
                        .collect::<Result<Vec<_>, String>>()?;
                    let _ = writeln!(
                        out,
                        "\ntypedef {name}Function = {returns} Function({});\ntypedef {name} = \
                         Pointer<NativeFunction<{name}Function>>;",
                        params.join(", ")
                    );
                    if response.as_ref().is_some_and(|out_member| out_member.name == "out_response")
                        && let Ok((function, signature, _)) = c_abi::response_function(model, def)
                    {
                        external(&mut out, &types, &function, &signature)?;
                    }
                }
                TypeKind::Registration { callback, fields, .. } => {
                    let TypeKind::Callback { synchronous, .. } = model.ty(callback)?.kind else { continue };
                    let Ok(members) = c_abi::registration_members(model, callback, synchronous, fields) else {
                        continue;
                    };
                    structure(&mut out, name, "Struct", &members)?;
                }
            }
        }
        for function in c_abi::module_functions(model, &module.name) {
            match function {
                ModuleFunction::Function(function) => {
                    if let Ok(signature) = c_abi::signature(model, function) {
                        external(&mut out, &types, &function.c, &signature)?;
                    }
                }
                ModuleFunction::Release(owner) => {
                    let (Some(release), Ok(signature)) = (&owner.c.release, c_abi::single_phase_release(owner)) else {
                        continue;
                    };
                    external(&mut out, &types, release, &signature)?;
                }
            }
        }
    }
    out.push_str(&super::status::conversions());
    Ok(out)
}

/// The `@Native` external of C function `name` of `signature`.
fn external(out: &mut String, types: &Types, name: &str, signature: &Signature) -> Result<(), String> {
    let (native_returns, dart_returns) = match &signature.returns {
        Returns::Status => ("mln_status".to_owned(), "int".to_owned()),
        Returns::Void => ("Void".to_owned(), "void".to_owned()),
        Returns::Value(ty) => (types.native(ty, "", "")?, types.dart(ty, "", "")?),
    };
    let natives =
        signature.params.iter().map(|member| types.native(&member.ty, "", "")).collect::<Result<Vec<_>, String>>()?;
    let params = signature
        .params
        .iter()
        .map(|member| Ok(format!("{} {}", types.dart(&member.ty, "", "")?, ident(&member.name))))
        .collect::<Result<Vec<_>, String>>()?;
    let _ = writeln!(
        out,
        "\n@Native<{native_returns} Function({})>()\nexternal {dart_returns} {name}({});",
        natives.join(", "),
        params.join(", ")
    );
    Ok(())
}

const HEADER: &str = "// Generated by `binding-gen emit dart`. Do not edit.
//
// The C API's declarations, as the binding calls them.
// ignore_for_file: camel_case_types, non_constant_identifier_names
// ignore_for_file: public_member_api_docs

@DefaultAsset(nativeAsset)
library;

import 'dart:ffi';

import 'package:maplibre_native/src/generated/status.dart';
import 'package:maplibre_native/src/runtime/c.dart';

export 'package:maplibre_native/src/runtime/c.dart';
";
