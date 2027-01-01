//! A header-only native consumer. Emit codecs only for reachable types, in
//! dependency order, so the C compiler never needs the Rust type layouts.

use std::collections::BTreeSet;
use std::error::Error;
use std::fmt::Write as _;

use heck::{ToShoutySnakeCase, ToSnakeCase};
use mln_bindgen::c::Codec;
use mln_bindgen::{Schema, Shape, Type};

struct Native<'a> {
    schema: &'a Schema,
    declared: BTreeSet<String>,
    codecs: BTreeSet<String>,
}

impl Native<'_> {
    fn emit(&mut self, out: &mut String, ty: &Type, mode: Codec) -> Result<String, Box<dyn Error>> {
        let read = mode != Codec::Write;
        let function = mode.name(self.schema, ty);
        if !matches!(ty, Type::Optional(_) | Type::DefaultEmpty(_) | Type::Sequence(_) | Type::Named(_)) {
            return Ok(function);
        }
        if !self.codecs.insert(function.clone()) {
            return Ok(function);
        }
        let name = self.schema.c_type(ty, read);
        let mut body = String::new();
        let mut decl = String::new();
        if let Type::Optional(item) = ty {
            let child = self.emit(out, item, mode)?;
            writeln!(decl, "typedef struct {{ bool present; {} value; }} {name};", self.schema.c_type(item, read))?;
            if read {
                writeln!(
                    body,
                    "  if (!mln_wire_read_bool(r, &v->present)) return false;\n  if (v->present) return {child}(r, &v->value);\n  memset(&v->value, 0, sizeof(v->value));\n  return true;"
                )?;
            } else {
                writeln!(body, "  return mln_wire_write_u64(c, v.present) && (!v.present || {child}(c, v.value));")?;
            }
        } else if let Type::DefaultEmpty(item) | Type::Sequence(item) = ty {
            let child = self.emit(out, item, mode)?;
            if read {
                // With no allocation, a sequence can borrow its message even
                // when followed by another field or nested in a record.
                // Even an incomplete collection can contain complete handles.
                let limit = if mode == Codec::Discard {
                    "if (!mln_wire_read_u64(r, &count)) return false;\n  if (count > r->length) count = r->length;"
                } else {
                    "if (!mln_wire_read_u64(r, &count) || count > r->length) return false;"
                };
                writeln!(
                    out,
                    r"static inline bool {function}(mln_wire_reader* r, mln_wire_sequence* v) {{
  uint64_t count;
  {limit}
  v->items = *r;
  v->count = (size_t)count;
  for (size_t i = 0; i < v->count; ++i) {{
    {} item;
    if (!{child}(r, &item)) return false;
  }}
  v->items.length -= r->length;
  return true;
}}",
                    self.schema.c_type(item, true)
                )?;
                return Ok(function);
            }
            writeln!(
                decl,
                "typedef struct {{ const {}* data; size_t count; }} {name};",
                self.schema.c_type(item, read)
            )?;
            writeln!(body, "  if ((v.count && !v.data) || !mln_wire_write_u64(c, v.count)) return false;")?;
            writeln!(
                body,
                "  for (size_t i = 0; i < v.count; ++i) {{\n    if (!{child}(c, v.data[i])) return false;\n  }}\n  return true;"
            )?;
        } else if let Type::Named(key) = ty {
            if let Some(doc) = self.schema.docs.get(key) {
                writeln!(decl, "/** {doc} */")?;
            }
            match &self.schema.types[key] {
                Shape::Variants(v) if v.iter().all(|(_, t)| t.is_none()) => {
                    let count = v.len();
                    writeln!(decl, "typedef uint32_t {name};")?;
                    if read {
                        writeln!(body, "  return mln_wire_read_u32(r, v) && *v < {count}u;")?;
                    } else {
                        writeln!(body, "  return mln_wire_write_u64(c, v);")?;
                    }
                }
                Shape::Variants(variants) => {
                    writeln!(decl, "typedef struct {{\n  uint32_t kind;\n  union {{")?;
                    if read {
                        writeln!(body, "  if (!mln_wire_read_u32(r, &v->kind)) return false;\n  switch (v->kind) {{")?;
                    } else {
                        writeln!(body, "  if (!mln_wire_write_u64(c, v.kind)) return false;\n  switch (v.kind) {{")?;
                    }
                    for (index, (key, field)) in variants.iter().enumerate() {
                        let Some(field) = field else {
                            writeln!(body, "    case {index}u: return true;")?;
                            continue;
                        };
                        let key = key.to_snake_case();
                        let child = self.emit(out, field, mode)?;
                        writeln!(decl, "    {} {key}_value;", self.schema.c_type(field, read))?;
                        let arg =
                            if read { format!("r, &v->data.{key}_value") } else { format!("c, v.data.{key}_value") };
                        writeln!(body, "    case {index}u: return {child}({arg});")?;
                    }
                    writeln!(decl, "  }} data;\n}} {name};")?;
                    writeln!(body, "    default: return false;\n  }}")?;
                }
                Shape::Fields(fields) => {
                    writeln!(decl, "typedef struct {{")?;
                    for (member, field) in fields {
                        if let Some(doc) = self.schema.member_doc(key, member) {
                            writeln!(decl, "  /** {doc} */")?;
                        }
                        let key = member.to_snake_case();
                        let child = self.emit(out, field, mode)?;
                        writeln!(decl, "  {} {key};", self.schema.c_type(field, read))?;
                        let arg = if read { format!("r, &v->{key}") } else { format!("c, v.{key}") };
                        writeln!(body, "  if (!{child}({arg})) return false;")?;
                    }
                    writeln!(decl, "}} {name};")?;
                    writeln!(body, "  return true;")?;
                }
            }
        }
        if self.declared.insert(name.clone()) {
            write!(out, "\n{decl}")?;
        }
        let params =
            if read { format!("mln_wire_reader* r, {name}* v") } else { format!("mln_rpc_client* c, {name} v") };
        writeln!(out, "static inline bool {function}({params}) {{\n{body}}}")?;
        Ok(function)
    }
}
pub(super) fn generate(schema: &Schema, out: &mut String) -> Result<(), Box<dyn Error>> {
    let mut native = Native { schema, declared: BTreeSet::new(), codecs: BTreeSet::new() };
    native.emit(out, &Type::Named("Envelope".into()), Codec::Read)?;
    native.emit(out, &Type::Named("Notice".into()), Codec::Read)?;
    for method in &schema.methods {
        let input = &method.input;
        let output = &method.output;
        let encode = native.emit(out, input, Codec::Write)?;
        let decode = native.emit(out, output, Codec::Read)?;
        // Replay only failed replies. The same decoder visits every complete
        // owner in the prefix, without a handle log on successful calls.
        let discard = if method.synchronous() && schema.contains_owner(output) {
            Some(native.emit(out, output, Codec::Discard)?)
        } else {
            None
        };
        let mut params = vec!["mln_rpc_client* c".into()];
        let handle = if method.receiver == "Global" {
            "0"
        } else {
            params.push("uint64_t handle".into());
            "handle"
        };
        if input != &Type::Unit {
            params.push(format!("{} input", schema.c_type(input, false)));
        }
        if let Some(payload) = method.payload {
            params.push(format!("mln_buffer_view {payload}"));
        }
        if method.platform_input() {
            params.push("const mln_render_input* graphics".into());
        }
        if !method.synchronous() {
            params.push("uint64_t mailbox".into());
            params.push("uint64_t correlation".into());
            if method.immediate() {
                params.push("uint64_t* out_handle".into());
            }
        } else if output != &Type::Unit {
            params.push(format!("{}* out", schema.c_type(output, true)));
        }
        params.push("mln_diagnostic* diagnostic".into());
        writeln!(out, "\nstatic inline mln_status mln_rpc_{}({}) {{", method.name.to_snake_case(), params.join(", "))?;
        if method.synchronous() && output != &Type::Unit {
            writeln!(out, "  if (!out) return MLN_STATUS_INVALID_ARGUMENT;")?;
        }
        writeln!(out, "  c->length = 0;")?;
        if input != &Type::Unit {
            writeln!(out, "  if (!{encode}(c, input)) return MLN_STATUS_INVALID_ARGUMENT;")?;
        }
        let payload = if let Some(name) = method.payload {
            writeln!(out, "  const mln_buffer_view request = {{c->data, c->length}};")?;
            name
        } else {
            writeln!(out, "  const mln_buffer_view request = {{c->data, c->length}}, empty = {{NULL, 0}};")?;
            "empty"
        };
        if !method.synchronous() {
            writeln!(
                out,
                "  return mln_call_async(MLN_OP_{}, {handle}, request, {payload}, {}, mailbox, correlation, {}, diagnostic);\n}}",
                method.name.to_shouty_snake_case(),
                if method.platform_input() { "graphics" } else { "NULL" },
                if method.immediate() { "out_handle" } else { "NULL" }
            )?;
            continue;
        }
        writeln!(
            out,
            "  const mln_status status = mln_call_sync(MLN_OP_{}, {handle}, request, {payload}, &c->reply, diagnostic);",
            method.name.to_shouty_snake_case()
        )?;
        writeln!(out, "  if (status != MLN_STATUS_OK) return status;")?;
        if output == &Type::Unit {
            writeln!(out, "  if (c->reply.message.length) return MLN_STATUS_NATIVE_ERROR;")?;
        } else {
            writeln!(out, "  mln_wire_reader r = {{c->reply.message.data, c->reply.message.length}};")?;
            writeln!(out, "  {} result;", schema.c_type(output, true))?;
            write!(out, "  if (!{decode}(&r, &result) || r.length) ")?;
            if let Some(discard) = discard {
                writeln!(out, "{{")?;
                writeln!(out, "    mln_wire_reader cleanup = {{c->reply.message.data, c->reply.message.length}};")?;
                writeln!(out, "    {discard}(&cleanup, &result);")?;
                writeln!(out, "    return MLN_STATUS_NATIVE_ERROR;\n  }}")?;
            } else {
                writeln!(out, "return MLN_STATUS_NATIVE_ERROR;")?;
            }
            writeln!(out, "  *out = result;")?;
        }
        writeln!(out, "  return MLN_STATUS_OK;\n}}")?;
    }
    Ok(())
}
