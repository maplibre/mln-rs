//! The Go declarations of the model's types and constants.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use mln_ffi_model::schema::{
    Constant, Doc, EnumValue, Field, FlagBit, FlagConstant, Param, Pass, Phases, Repr, TypeDef, TypeKind, TypeRef,
    Variant,
};

use super::code::{Body, CELL};
use super::convert::{CValue, Conv, assign, ctype, prim};
use super::docs::{self, Extra};
use super::{Emitter, Item, names};
use crate::emit::c_abi::{self, CType, Place};
use crate::emit::text::{join_and, words};

impl Emitter<'_, '_> {
    pub(crate) fn doc(&self, name: &str, doc: &Doc, extra: &Extra<'_>, indent: usize) -> String {
        docs::comment(self.model, &self.links, Some(name), doc, extra, indent)
    }

    pub(crate) fn constant(&self, constant: &Constant) -> Item {
        let name = names::pascal(&constant.id);
        let mut source = self.doc(&name, &constant.doc, &Extra::default(), 0);
        let ty = prim(constant.ty);
        let _ = writeln!(source, "const {name} {ty} = {}", constant.value);
        Item { source, dump: vec![format!("const {name} {ty} = {}", constant.value)] }
    }

    pub(crate) fn ty(&self, def: &TypeDef) -> Result<Vec<Item>, String> {
        Ok(match &def.kind {
            TypeKind::Enum { values, .. } => vec![self.enumeration(def, values)],
            TypeKind::Flags { of, offset, repr, bits, constants } => {
                vec![self.flags(def, of.as_deref(), *offset, *repr, bits, constants)?]
            }
            // C calls a stream's callback with its items' fields, and a
            // registration holds its rules' fields.
            TypeKind::Record { .. } | TypeKind::Options { .. } if self.rules_only(def) => Vec::new(),
            TypeKind::Record { fields, sized } | TypeKind::Options { fields, sized } => {
                vec![self.record(def, *sized, fields)?]
            }
            TypeKind::Union { variants, .. } => vec![self.union(def, variants)?],
            TypeKind::Newtype { inner } => vec![self.newtype(def, inner)?],
            TypeKind::Callback { .. } => self.callback(def)?,
            TypeKind::Registration { callback, optional_callback, fields, .. } => {
                vec![self.registration(def, callback, *optional_callback, fields)?]
            }
            TypeKind::Object { phases } => self.object(def, *phases)?,
        })
    }

    /// Whether `def` is the rules of a synchronous callback and nothing
    /// else, which its registrations hold the fields of.
    fn rules_only(&self, def: &TypeDef) -> bool {
        let rules = self
            .api()
            .types
            .iter()
            .any(|other| matches!(&other.kind, TypeKind::Callback { rules: Some(rules), .. } if *rules == def.id));
        rules && c_abi::flattened_only(self.model, def)
    }

    fn enumeration(&self, def: &TypeDef, values: &[EnumValue]) -> Item {
        let name = names::pascal(&def.id);
        let extra = Extra {
            notes: vec!["A newer library can return values that this binding doesn't name.".to_owned()],
            ..Extra::default()
        };
        let mut source = self.doc(&name, &def.doc, &extra, 0);
        let mut dump = vec![format!("type {name} uint32")];
        let _ = write!(source, "type {name} uint32\n\nconst (\n");
        for value in values {
            let constant = format!("{name}{}", names::pascal(&value.name));
            source.push_str(&self.doc(&constant, &value.doc, &Extra::default(), 1));
            let _ = writeln!(source, "\t{constant}{CELL}{name}{CELL}= {}", value.value);
            dump.push(format!("const {constant} {name} = {}", value.value));
        }
        source.push_str(")\n\n");
        let receiver = names::receiver(&def.id);
        let _ = write!(
            source,
            "// String returns the name of the {}, or its number for a value that this\n// binding doesn't \
             name.\nfunc ({receiver} {name}) String() string {{\n\tswitch {receiver} {{\n",
            words(&def.id)
        );
        for value in values {
            let _ = write!(source, "\tcase {name}{}:\n\t\treturn \"{}\"\n", names::pascal(&value.name), value.name);
        }
        let _ = write!(source, "\t}}\n\treturn \"{name}(\" + strconv.FormatUint(uint64({receiver}), 10) + \")\"\n}}\n");
        dump.push(format!("func ({receiver} {name}) String() string"));
        Item { source, dump }
    }

    fn flags(
        &self,
        def: &TypeDef,
        of: Option<&str>,
        offset: u32,
        repr: Repr,
        own: &[FlagBit],
        constants: &[FlagConstant],
    ) -> Result<Item, String> {
        let name = names::pascal(&def.id);
        let width = repr.bits();
        let mut bits: BTreeMap<u32, (&str, &Doc)> = BTreeMap::new();
        if let Some(of) = of {
            let TypeKind::Enum { values, .. } = &self.model.ty(of)?.kind else {
                return Err(format!("`{}` is a set of `{of}`, which is no enum", def.id));
            };
            for value in values {
                let Some(bit) = value.value.checked_sub(offset) else { continue };
                if bit >= width {
                    return Err(format!("`{}.{}` takes bit {bit}, past a uint{width}'s", def.id, value.name));
                }
                bits.insert(bit, (&value.name, &value.doc));
            }
        } else {
            for bit in own {
                bits.insert(bit.bit, (&bit.name, &bit.doc));
            }
        }
        let mut source = self.doc(&name, &def.doc, &Extra::default(), 0);
        let mut dump = vec![format!("type {name} uint{width}")];
        let _ = write!(source, "type {name} uint{width}\n\nconst (\n");
        for (bit, (value, doc)) in &bits {
            let constant = format!("{name}{}", names::pascal(value));
            source.push_str(&self.doc(&constant, doc, &Extra::default(), 1));
            let _ = writeln!(source, "\t{constant}{CELL}{name}{CELL}= 1 << {bit}");
            dump.push(format!("const {constant} {name} = 1 << {bit}"));
        }
        for constant in constants {
            let ident = format!("{name}{}", names::pascal(&constant.name));
            let set: Vec<String> =
                constant.values.iter().map(|value| format!("{name}{}", names::pascal(value))).collect();
            let set = if set.is_empty() { "0".to_owned() } else { set.join(" | ") };
            source.push_str(&self.doc(&ident, &constant.doc, &Extra::default(), 1));
            let _ = writeln!(source, "\t{ident}{CELL}{name}{CELL}= {set}");
            dump.push(format!("const {ident} {name} = {set}"));
        }
        source.push_str(")\n");
        Ok(Item { source, dump })
    }

    fn newtype(&self, def: &TypeDef, inner: &TypeRef) -> Result<Item, String> {
        let name = names::pascal(&def.id);
        let ty = match inner {
            TypeRef::Prim(_) | TypeRef::NativeId(_) | TypeRef::NativePointer => self.go_type(inner)?,
            TypeRef::WebObject => "WebObject".to_owned(),
            _ => return Err(format!("`{}`: the Go emitter has no form for a newtype of {inner:?}", def.id)),
        };
        let mut source = self.doc(&name, &def.doc, &Extra::default(), 0);
        let _ = writeln!(source, "type {name} {ty}");
        Ok(Item { source, dump: vec![format!("type {name} {ty}")] })
    }

    /// The struct of a record's or options' fields, or of a registration's,
    /// as `fields` lists them with their Go types.
    fn fields(&self, fields: &[(&Field, String)], indent: usize) -> (String, Vec<String>) {
        let pad = "\t".repeat(indent);
        let mut source = String::new();
        let mut dump = Vec::new();
        for (field, ty) in fields {
            let name = names::pascal(&field.name);
            source.push_str(&self.doc(&name, &field.doc, &Extra::default(), indent));
            let _ = writeln!(source, "{pad}{name}{CELL}{ty}");
            dump.push(format!("\t{name} {ty}"));
        }
        (source, dump)
    }

    fn record(&self, def: &TypeDef, sized: bool, fields: &[Field]) -> Result<Item, String> {
        let name = names::pascal(&def.id);
        let c_type = format!("C.{}", def.c.name);
        c_abi::record_members(self.model, def)?;
        let typed: Vec<(&Field, String)> =
            fields.iter().map(|field| Ok((field, self.go_type(&field.ty)?))).collect::<Result<_, String>>()?;
        let mut source = self.doc(&name, &def.doc, &Extra::default(), 0);
        let (members, mut dump) = self.fields(&typed, 1);
        let _ = write!(source, "type {name} struct {{\n{members}}}\n");
        dump.insert(0, format!("type {name} struct {{"));
        dump.push("}".to_owned());
        let ty = TypeRef::Ref(def.id.clone());
        if self.encoded.contains(&def.id) {
            let fails = self.encode_fails(&ty);
            let returns = if fails { format!("({c_type}, error)") } else { c_type.clone() };
            let fail = if fails { "return raw, err" } else { "" };
            let mut body = Body::new(1);
            body.line(format!("var raw {c_type}"));
            if sized {
                body.line("raw.size = C.uint32_t(unsafe.Sizeof(raw))");
            }
            let mut fields_body = Body::new(1);
            for field in fields {
                self.field_to_c(&mut fields_body, &def.id, field, &format!("v.{}", names::pascal(&field.name)), fail)?;
            }
            let text = fields_body.text();
            if text.contains("err = ") && fails {
                body.line("var err error");
            }
            body.extend(fields_body);
            body.line(if fails { "return raw, nil" } else { "return raw" });
            let _ = write!(
                source,
                "\n// toC returns the C value of v, whose text and lists are in a's memory.\nfunc (v {name}) toC(a \
                 *arena) {returns} {{\n{}}}\n",
                body.text()
            );
        }
        if self.decoded.contains(&def.id) {
            let fails = self.decode_fails(&ty);
            let returns = if fails { format!("({name}, error)") } else { name.clone() };
            let fail = if fails { "return v, err" } else { "" };
            let mut fields_body = Body::new(1);
            for field in fields {
                self.field_from_c(
                    &mut fields_body,
                    &def.id,
                    field,
                    &format!("v.{}", names::pascal(&field.name)),
                    fail,
                )?;
            }
            let mut body = Body::new(1);
            body.line(format!("var v {name}"));
            if fields_body.text().contains("err = ") {
                body.line("var err error");
            }
            body.extend(fields_body);
            body.line(if fails { "return v, nil" } else { "return v" });
            let unexported = names::unexported(&name);
            let _ = write!(
                source,
                "\n// {unexported}FromC returns the Go value of raw, a copy of what it holds.\nfunc \
                 {unexported}FromC(raw *{c_type}) {returns} {{\n{}}}\n",
                body.text()
            );
        }
        Ok(Item { source, dump })
    }

    fn union(&self, def: &TypeDef, variants: &[Variant]) -> Result<Item, String> {
        let name = names::pascal(&def.id);
        let c_type = format!("C.{}", def.c.name);
        c_abi::union_members(self.model, def)?;
        let marker = format!("is{name}");
        let mut source = self.doc(&name, &def.doc, &Extra::default(), 0);
        let mut dump = vec![format!("type {name} interface {{"), format!("\t{marker}()"), "}".to_owned()];
        let mut variant_types = Vec::new();
        let _ = write!(
            source,
            "//\n// The {} is one of {}.\ntype {name} interface {{\n\t{marker}()\n}}\n",
            words(&def.id),
            join_and(
                &variants
                    .iter()
                    .map(|variant| self.variant_type(def, variant).map(|ty| format!("[{ty}]")))
                    .collect::<Result<Vec<_>, _>>()?
            )
        );
        for variant in variants {
            let ty = self.variant_type(def, variant)?;
            let own = match &variant.payload {
                Some(TypeRef::Ref(id)) => ty != names::pascal(id),
                _ => true,
            };
            if own {
                let underlying = match &variant.payload {
                    Some(payload) => self.go_type(payload)?,
                    None => "struct{}".to_owned(),
                };
                let extra = Extra { platforms: variant.platforms.as_deref(), ..Extra::default() };
                source.push('\n');
                source.push_str(&self.doc(&ty, &variant.doc, &extra, 0));
                let _ = writeln!(source, "type {ty} {underlying}");
                dump.push(format!("type {ty} {underlying}"));
            }
            variant_types.push(ty);
        }
        source.push('\n');
        for ty in &variant_types {
            let _ = writeln!(source, "func ({ty}) {marker}(){CELL}{{}}");
            dump.push(format!("func ({ty}) {marker}()"));
        }
        let unexported = names::unexported(&name);
        let sized = matches!(def.kind, TypeKind::Union { sized: true, .. });
        if self.encoded.contains(&def.id) {
            let mut body = Body::new(1);
            body.line(format!("var raw {c_type}"));
            if sized {
                body.line("raw.size = C.uint32_t(unsafe.Sizeof(raw))");
            }
            body.line("switch v := v.(type) {");
            for (variant, ty) in variants.iter().zip(&variant_types) {
                body.open(format!("case {ty}:"));
                body.line(format!("raw.kind = C.{}", variant.c));
                if let Some(payload) = &variant.payload {
                    let c_payload = ctype(&c_abi::value(self.model, payload, Place::Field)?);
                    let value = if self.go_type(payload)? == *ty {
                        "v".to_owned()
                    } else {
                        format!("{}(v)", self.go_type(payload)?)
                    };
                    let conv = self.encode(payload, &value)?;
                    let data = format!("*(*{c_payload})(unsafe.Pointer(&raw.data))");
                    if conv.fails {
                        body.line(format!("data, err := {}", conv.expr));
                        body.open("if err != nil {");
                        body.line("return raw, err");
                        body.end();
                        body.line(format!("{data} = data"));
                    } else {
                        body.line(format!("{data} = {}", conv.expr));
                    }
                }
                body.dedent();
            }
            body.open("default:");
            body.line(format!("return raw, errNil(\"{name}\")"));
            body.close("}");
            body.line("return raw, nil");
            let _ = write!(
                source,
                "\n// {unexported}ToC returns the C value of v, whose text and lists are in a's\n// memory.\nfunc \
                 {unexported}ToC(v {name}, a *arena) ({c_type}, error) {{\n{}}}\n",
                body.text()
            );
        }
        if self.decoded.contains(&def.id) {
            let mut body = Body::new(1);
            body.line("switch raw.kind {");
            for (variant, ty) in variants.iter().zip(&variant_types) {
                body.open(format!("case C.{}:", variant.c));
                match &variant.payload {
                    Some(payload) => {
                        let c_payload = ctype(&c_abi::value(self.model, payload, Place::Field)?);
                        let data = CValue::pointer(format!("(*{c_payload})(unsafe.Pointer(&raw.data))"));
                        let conv = self.decode(payload, &data, false)?;
                        let wrap = |value: &str| {
                            if self.go_type(payload).is_ok_and(|go| go == *ty) {
                                value.to_owned()
                            } else {
                                format!("{ty}({value})")
                            }
                        };
                        if conv.fails {
                            body.line(format!("value, err := {}", conv.expr));
                            body.open("if err != nil {");
                            body.line("return nil, err");
                            body.end();
                            body.line(format!("return {}, nil", wrap("value")));
                        } else {
                            body.line(format!("return {}, nil", wrap(&conv.expr)));
                        }
                    }
                    None => body.line(format!("return {ty}{{}}, nil")),
                }
                body.dedent();
            }
            body.line("}");
            body.line(format!("return nil, errUnknownKind(\"{name}\")"));
            let _ = write!(
                source,
                "\n// {unexported}FromC returns the Go value of raw, a copy of what it holds, or\n// an error for a \
                 kind that this binding doesn't know, of a newer library's.\nfunc {unexported}FromC(raw \
                 *{c_type}) ({name}, error) {{\n{}}}\n",
                body.text()
            );
        }
        Ok(Item { source, dump })
    }

    /// A callback's Go side: the trampoline that C calls, and for a
    /// synchronous callback, the func type that its registration holds.
    fn callback(&self, def: &TypeDef) -> Result<Vec<Item>, String> {
        let TypeKind::Callback { method, method_doc, params, returns, synchronous, stream, .. } = &def.kind else {
            return Err(format!("`{}` is no callback", def.id));
        };
        let mut c_params = c_abi::callback_params(self.model, params)?;
        let out = c_abi::callback_out(self.model, def)?;
        c_params.extend(out.clone());
        let returns_status = c_abi::callback_returns_status(def);
        let trampoline = trampoline_name(&def.id);
        let go_params: Vec<String> = c_params.iter().map(|member| names::param(&member.name)).collect();
        let declaration = format!(
            "// extern {} {trampoline}({});",
            if returns_status { "mln_status" } else { "void" },
            c_params.iter().map(|member| strip_const(&member.ty.c())).collect::<Vec<_>>().join(", ")
        );
        let signature: Vec<String> =
            c_params.iter().zip(&go_params).map(|(member, name)| format!("{name} {}", ctype(&member.ty))).collect();
        let mut items = Vec::new();
        let mut body = Body::new(1);
        let c_name = &def.c.name;
        if returns_status {
            body.line(format!("status = C.{}", c_abi::status(mln_ffi_model::schema::ErrorKind::Failed)));
        }
        body.line(format!("defer recoverCallback(\"{c_name}\")"));
        let fail = if returns_status { "return status" } else { "return" };
        if let Some(stream) = stream {
            let item = names::pascal(&stream.item);
            body.line(format!("sink := userDataValue(userData).(*streamSink[{item}])"));
            if stream.batch {
                let [param] = params.as_slice() else {
                    return Err(format!("`{}`: a batch stream's callback takes one list", def.id));
                };
                let TypeRef::List(item_ty) = &param.ty else {
                    return Err(format!("`{}`: a batch stream's callback takes one list", def.id));
                };
                let list = names::param(&param.name);
                let c_item = ctype(&c_abi::value(self.model, item_ty, Place::Field)?);
                let conv = self.decode(item_ty, &CValue::value("raw"), false)?;
                body.open(format!("for i := range int({list}.count) {{"));
                body.line(format!(
                    "raw := itemAt[{c_item}](unsafe.Pointer({list}.items), i, uintptr({list}.item_size))"
                ));
                if conv.fails {
                    body.line(format!("item, err := {}", conv.expr));
                    body.open("if err != nil {");
                    body.line("sink.fail(err)");
                    body.line("return");
                    body.end();
                    body.line("sink.push(item)");
                } else {
                    body.line(format!("sink.push({})", conv.expr));
                }
                body.end();
            } else {
                body.line(format!("var item {item}"));
                let mut decode = Body::new(1);
                for param in params {
                    let target = format!("item.{}", names::pascal(&param.name));
                    self.callback_param(&mut decode, param, &target, "sink.fail(err)\nreturn")?;
                }
                if decode.text().contains("err = ") {
                    body.line("var err error");
                }
                body.extend(decode);
                body.line("sink.push(item)");
            }
        } else if *synchronous {
            let func = names::pascal(&def.id);
            let returns_go = match returns {
                Some(ty) => format!(" {}", self.go_type(ty)?),
                None => String::new(),
            };
            let func_params: Vec<String> = params
                .iter()
                .map(|param| Ok(format!("{} {}", names::param(&param.name), self.go_type(&param.ty)?)))
                .collect::<Result<_, String>>()?;
            let mut notes = Vec::new();
            notes.push(
                "The library calls it on its own threads, and waits for it to return, so it returns soon and is \
                 safe to call from several goroutines at once. A panic counts as a failure, which the library \
                 answers as it would without the callback."
                    .to_owned(),
            );
            let lent: Vec<String> = params
                .iter()
                .filter(|param| param.pass == Pass::Lent && self.is_object(&param.ty))
                .map(|param| names::param(&param.name))
                .collect();
            if !lent.is_empty() {
                notes.push(format!("{} lives only until it returns.", join_and(&lent)));
            }
            let mut source = self.doc(&func, &def.doc, &Extra { notes, function: true, ..Extra::default() }, 0);
            if !method_doc.summary.is_empty() {
                source.push_str("//\n");
                source.push_str(&docs::comment(self.model, &self.links, None, method_doc, &Extra::default(), 0));
            }
            let func_type = format!("func({}){returns_go}", func_params.join(", "));
            let _ = writeln!(source, "type {func} {func_type}");
            items.push(Item { source, dump: vec![format!("type {func} {func_type}")] });
            body.line(format!("callback := userDataValue(userData).({func})"));
            let mut decode = Body::new(1);
            let mut args = Vec::new();
            for param in params {
                let local = format!("go{}", names::pascal(&param.name));
                let mut read = Body::new(1);
                self.callback_param(&mut read, param, &local, fail)?;
                // A value that one assignment reads is declared by it.
                let text = read.text();
                let assignment = format!("\t{local} = ");
                match text.strip_prefix(&assignment) {
                    Some(value) if text.lines().count() == 1 => decode.line(format!("{local} := {}", value.trim_end())),
                    _ => {
                        decode.line(format!("var {local} {}", self.go_type(&param.ty)?));
                        decode.extend(read);
                    }
                }
                args.push(local);
            }
            if decode.text().contains("err = ") {
                body.line("var err error");
            }
            body.extend(decode);
            let call = format!("callback({})", args.join(", "));
            match (returns, &out) {
                (Some(ty), Some(out)) if out.name == "out_response" => self.answer(&mut body, def, ty, &call)?,
                (Some(ty), Some(out)) => {
                    let conv = self.encode(ty, "result")?;
                    body.line(format!("result := {call}"));
                    if conv.expr.contains("a.") {
                        body.line("a := new(arena)");
                        body.line("defer a.free()");
                    }
                    assign(&mut body, &format!("*{}", names::param(&out.name)), &conv, fail);
                }
                _ => body.line(call),
            }
            if returns_status {
                body.line("return C.MLN_STATUS_OK");
            }
            let _ = method;
        } else {
            return Err(format!(
                "`{}`: the Go emitter has no form for a callback that is neither a stream nor synchronous",
                def.id
            ));
        }
        let results = if returns_status { " (status C.mln_status)" } else { "" };
        let source = format!(
            "{declaration}\n//export {trampoline}\nfunc {trampoline}({}){results} {{\n{}}}\n",
            signature.join(", "),
            body.text()
        );
        items.push(Item { source, dump: Vec::new() });
        Ok(items)
    }

    /// The statements of a trampoline that set `target` from `param`, a
    /// callback's parameter, which the library gives or lends.
    fn callback_param(&self, body: &mut Body, param: &Param, target: &str, fail: &str) -> Result<(), String> {
        let name = names::param(&param.name);
        let owned = param.pass == Pass::Owned;
        match &param.ty {
            TypeRef::List(item) => {
                let view = matches!(&**item, TypeRef::Ref(id) if self.model.ty(id)?.c.list.is_some());
                let conv = self.item_from_c(item)?;
                let helper = if conv.fails { "goListErr" } else { "goList" };
                let expr = if view {
                    format!(
                        "{helper}(unsafe.Pointer({name}.items), {name}.count, uintptr({name}.item_size), {})",
                        conv.expr
                    )
                } else {
                    let count = names::param(
                        param.c_count.as_deref().ok_or_else(|| format!("`{}` has no C count", param.name))?,
                    );
                    let c_item = ctype(&c_abi::value(self.model, item, Place::Field)?);
                    format!("{helper}(unsafe.Pointer({name}), {count}, sizeOf[{c_item}](), {})", conv.expr)
                };
                assign(body, target, &Conv { expr, fails: conv.fails }, fail);
            }
            TypeRef::Bytes => {
                let count =
                    names::param(param.c_count.as_deref().ok_or_else(|| format!("`{}` has no C count", param.name))?);
                body.line(format!("{target} = goBytes({name}, {count})"));
            }
            TypeRef::Optional(inner) if !c_abi::holds_none(self.model, inner)? => {
                body.open(format!("if {name} != nil {{"));
                let conv = self.decode(inner, &CValue::pointer(&name), owned)?;
                if self.none_in_value(inner) {
                    assign(body, target, &conv, fail);
                } else if conv.fails {
                    body.line(format!("value, err := {}", conv.expr));
                    body.open("if err != nil {");
                    body.line(fail);
                    body.end();
                    body.line(format!("{target} = &value"));
                } else {
                    body.line(format!("{target} = new({})", conv.expr));
                }
                body.end();
            }
            ty => {
                let pointer = matches!(c_abi::value(self.model, ty, Place::CallbackParam)?, CType::Pointer { .. })
                    && !matches!(ty, TypeRef::NativePointer);
                let raw = if pointer { CValue::pointer(&name) } else { CValue::value(&name) };
                assign(body, target, &self.decode(ty, &raw, owned)?, fail);
            }
        }
        Ok(())
    }

    /// The statements of a trampoline that answer synchronous callback
    /// `def` through its response with `call`'s result of `ty`.
    fn answer(&self, body: &mut Body, def: &TypeDef, ty: &TypeRef, call: &str) -> Result<(), String> {
        let (function, _, answering) = c_abi::response_function(self.model, def)?;
        body.line("a := new(arena)");
        body.line("defer a.free()");
        match answering {
            c_abi::Answering::Push => {
                let TypeRef::List(item) = ty else { return Err(format!("`{}` pushes no list", def.id)) };
                body.open(format!("for _, item := range {call} {{"));
                let conv = self.encode(item, "item")?;
                if conv.fails {
                    body.line(format!("raw, err := {}", conv.expr));
                    body.open("if err != nil {");
                    body.line("return");
                    body.end();
                } else {
                    body.line(format!("raw := {}", conv.expr));
                }
                body.open(format!(
                    "if status := C.{function}(outResponse, cValue(a, raw), nil); status != C.MLN_STATUS_OK {{"
                ));
                body.line("return status");
                body.end();
                body.end();
            }
            c_abi::Answering::Set => {
                let conv = self.encode(ty, "result")?;
                body.line(format!("result := {call}"));
                let pointer = matches!(c_abi::value(self.model, ty, Place::Param)?, CType::Pointer { .. })
                    && !matches!(ty, TypeRef::Optional(inner) if c_abi::holds_none(self.model, inner).unwrap_or(false));
                if conv.fails {
                    body.line(format!("raw, err := {}", conv.expr));
                    body.open("if err != nil {");
                    body.line("return");
                    body.end();
                } else {
                    body.line(format!("raw := {}", conv.expr));
                }
                let arg = if pointer { "cValue(a, raw)" } else { "raw" };
                body.open(format!("if status := C.{function}(outResponse, {arg}, nil); status != C.MLN_STATUS_OK {{"));
                body.line("return status");
                body.end();
            }
        }
        Ok(())
    }

    fn registration(
        &self,
        def: &TypeDef,
        callback: &str,
        optional_callback: bool,
        fields: &[Field],
    ) -> Result<Item, String> {
        let name = names::pascal(&def.id);
        let c_type = format!("C.{}", def.c.name);
        let callback_def = self.model.ty(callback)?;
        let TypeKind::Callback { synchronous, stream, method, .. } = &callback_def.kind else {
            return Err(format!("`{}` registers `{callback}`, which is no callback", def.id));
        };
        c_abi::registration_members(self.model, callback, *synchronous, fields)?;
        let rules = c_abi::rules_fields(self.model, callback)?;
        let mut typed: Vec<(&Field, String)> = Vec::new();
        for field in rules.iter().chain(fields) {
            typed.push((field, self.go_type(&field.ty)?));
        }
        let mut source = self.doc(&name, &def.doc, &Extra::default(), 0);
        let mut dump = vec![format!("type {name} struct {{")];
        let _ = writeln!(source, "type {name} struct {{");
        let callback_field = "Callback";
        let _ = method;
        let trampoline = trampoline_name(callback);
        let c_callback = &callback_def.c.name;
        if stream.is_none() {
            let func = names::pascal(callback);
            let doc = if optional_callback {
                format!("{callback_field} is the callback that the library calls, or nil for none.")
            } else if rules.is_empty() {
                format!("{callback_field} is the callback that the library calls.")
            } else {
                format!(
                    "{callback_field} is the callback that the library calls, or nil for the rules that follow, which stand in for it."
                )
            };
            for paragraph in crate::emit::text::reflow(&doc, 76) {
                for line in paragraph {
                    let _ = writeln!(source, "\t// {line}");
                }
            }
            let _ = writeln!(source, "\t{callback_field}{CELL}{func}");
            dump.push(format!("\t{callback_field} {func}"));
        }
        let (members, field_dump) = self.fields(&typed, 1);
        source.push_str(&members);
        source.push_str("}\n");
        dump.extend(field_dump);
        dump.push("}".to_owned());
        let mut body = Body::new(1);
        body.line(format!("var raw {c_type}"));
        body.line("raw.size = C.uint32_t(unsafe.Sizeof(raw))");
        let mut fields_body = Body::new(1);
        for field in fields {
            self.field_to_c(
                &mut fields_body,
                &def.id,
                field,
                &format!("v.{}", names::pascal(&field.name)),
                "return raw, err",
            )?;
        }
        let (params, doc) = if stream.is_some() {
            body.line(format!("raw.callback = C.{c_callback}(C.{trampoline})"));
            body.line("raw.user_data = sink");
            body.line("raw.release_user_data = C.mln_user_data_release(C.mlnGoReleaseUserData)");
            (
                "a *arena, sink unsafe.Pointer",
                "toC returns the C registration of v, which calls the callback with sink, user\n// data that a's call gives the library.",
            )
        } else {
            let mut rules_body = Body::new(2);
            for rule in &rules {
                self.field_to_c(
                    &mut rules_body,
                    &def.id,
                    rule,
                    &format!("v.{}", names::pascal(&rule.name)),
                    "return raw, err",
                )?;
            }
            body.open(format!("if v.{callback_field} != nil {{"));
            body.line(format!("raw.callback = C.{c_callback}(C.{trampoline})"));
            body.line(format!("raw.user_data = a.give(newUserData(v.{callback_field}))"));
            body.line("raw.release_user_data = C.mln_user_data_release(C.mlnGoReleaseUserData)");
            if !optional_callback && rules.is_empty() {
                body.close("} else {");
                body.indent();
                body.line(format!("return raw, errNil(\"{name}.{callback_field}\")"));
            } else if !rules.is_empty() {
                body.close("} else {");
                body.indent();
                body.extend(rules_body);
            }
            body.end();
            ("a *arena", "toC returns the C registration of v, whose user data a's call gives the\n// library.")
        };
        if fields_body.text().contains("err = ") || body.text().contains("err = ") {
            body.line("var err error");
        }
        body.extend(fields_body);
        body.line("return raw, nil");
        let _ = write!(
            source,
            "\n// extern void mlnGoReleaseUserData(void*);\n// {doc}\nfunc (v {name}) toC({params}) ({c_type}, error) {{\n{}}}\n",
            body.text()
        );
        source = source.replacen("\n// toC", &format!("\n{}\n// toC", self.extern_of(callback)?), 1);
        Ok(Item { source, dump })
    }

    /// The marker of the extern declaration of `callback`'s trampoline,
    /// which a file that takes its address declares in its preamble.
    pub(crate) fn extern_of(&self, callback: &str) -> Result<String, String> {
        let def = self.model.ty(callback)?;
        let TypeKind::Callback { params, .. } = &def.kind else { return Err(format!("`{callback}` is no callback")) };
        let mut c_params = c_abi::callback_params(self.model, params)?;
        c_params.extend(c_abi::callback_out(self.model, def)?);
        let returns = if c_abi::callback_returns_status(def) { "mln_status" } else { "void" };
        Ok(format!(
            "// extern {returns} {}({});",
            trampoline_name(callback),
            c_params.iter().map(|member| strip_const(&member.ty.c())).collect::<Vec<_>>().join(", ")
        ))
    }

    fn object(&self, def: &TypeDef, phases: Phases) -> Result<Vec<Item>, String> {
        let name = names::pascal(&def.id);
        let c_type = format!("C.{}", def.c.name);
        let unexported = names::unexported(&name);
        let receiver = names::receiver(&def.id);
        let lends = self.api().functions.iter().any(|function| {
            function.owner.as_deref() == Some(def.id.as_str()) && c_abi::lent_result(self.model, function)
        });
        // How the object is torn down: the C API's release or dispose, or a
        // method that retires the object without parameters. A wrapper that
        // has one holds an owner token, whose finalize tears the handle down
        // as these do once the wrapper is unreachable.
        let release = match (phases, &def.c.release) {
            (Phases::Two, _) => {
                let dispose = self
                    .api()
                    .functions
                    .iter()
                    .find(|function| {
                        function.owner.as_deref() == Some(&def.id)
                            && function.role == mln_ffi_model::schema::Role::Dispose
                    })
                    .ok_or_else(|| format!("`{}` is torn down in two phases but has no dispose", def.id))?;
                Some(format!("C.{}(handle, nil)", dispose.c))
            }
            (Phases::One, Some(release)) => Some(format!("C.{release}(handle)")),
            (Phases::One, None) => self
                .api()
                .functions
                .iter()
                .find(|function| {
                    function.owner.as_deref() == Some(&def.id) && function.retires && function.params.is_empty()
                })
                .map(|function| format!("C.{}(handle, nil)", function.c)),
        };
        let mut notes = Vec::new();
        match (phases, &release) {
            (Phases::Two, _) => notes.push(format!(
                "Its [{name}.Release] or [{name}.Dispose] tears it down, and a {} that becomes unreachable is disposed of.",
                words(&def.id)
            )),
            (Phases::One, Some(_)) if def.c.release.is_some() => notes.push(format!(
                "Its [{name}.Close] releases it, and a {} that becomes unreachable is released.",
                words(&def.id)
            )),
            _ => {}
        }
        let mut source = self.doc(&name, &def.doc, &Extra { notes, ..Extra::default() }, 0);
        let _ = write!(source, "type {name} struct {{\n\thandle{CELL}{c_type}\n");
        if release.is_some() {
            let _ = writeln!(source, "\towner{CELL}*ownerToken");
        }
        let _ = writeln!(source, "\tcleanup{CELL}runtime.Cleanup");
        if lends {
            let _ = write!(
                source,
                "\t// mu makes one call at a time of the methods whose results the library\n\t// lends from the {}.\n\tmu sync.Mutex\n",
                words(&def.id)
            );
        }
        source.push_str("}\n");
        let mut dump = vec![format!("type {name} struct {{ /* unexported fields */ }}")];
        let _ = write!(source, "\nvar {unexported}Objects objects[{name}]\n");
        let _ = write!(
            source,
            "\n// new{name} returns the wrapper of handle, a new {} of the caller's.\nfunc new{name}(handle {c_type}) *{name} {{\n",
            words(&def.id)
        );
        if release.is_some() {
            let _ = writeln!(source, "\t{receiver} := &{name}{{handle: handle, owner: own(uint64(handle))}}");
            let _ = writeln!(
                source,
                "\t{receiver}.cleanup = runtime.AddCleanup({receiver}, release{name}, {receiver}.owner)"
            );
        } else {
            let _ = writeln!(source, "\t{receiver} := &{name}{{handle: handle}}");
        }
        let _ = write!(source, "\t{unexported}Objects.add(uint64(handle), {receiver})\n\treturn {receiver}\n}}\n");
        if release.is_some() {
            let _ = write!(
                source,
                "\n// release{name} disposes of owner's handle once its wrapper is unreachable.\nfunc release{name}(owner *ownerToken) {{\n\t{unexported}Objects.remove(owner.handle)\n\towner.finalize()\n}}\n"
            );
        }
        let _ = write!(
            source,
            "\n// {unexported}Of returns the wrapper of handle, which the library lends: the\n// caller's own, or one that leaves it the library's. 0 is nil.\nfunc {unexported}Of(handle {c_type}) *{name} {{\n\tif handle == 0 {{\n\t\treturn nil\n\t}}\n\tif {receiver} := {unexported}Objects.find(uint64(handle)); {receiver} != nil {{\n\t\treturn {receiver}\n\t}}\n\treturn &{name}{{handle: handle}}\n}}\n"
        );
        let _ = write!(
            source,
            "\n// retire stops the release of {receiver}'s handle, which a call ended.\nfunc ({receiver} *{name}) retire() {{\n\t{receiver}.cleanup.Stop()\n{}\t{unexported}Objects.forget(uint64({receiver}.handle), {receiver})\n}}\n",
            if release.is_some() { format!("\t{receiver}.owner.retire()\n") } else { String::new() }
        );
        let _ = write!(
            source,
            "\n// raw returns {receiver}'s handle, or 0 for nil.\nfunc ({receiver} *{name}) raw() {c_type} {{\n\tif {receiver} == nil {{\n\t\treturn 0\n\t}}\n\treturn {receiver}.handle\n}}\n"
        );
        // The object's own module's functions, then those of impls in other
        // modules.
        let own = self
            .api()
            .functions
            .iter()
            .filter(|function| function.owner.as_deref() == Some(def.id.as_str()) && function.module == def.module);
        let others = self
            .api()
            .functions
            .iter()
            .filter(|function| function.owner.as_deref() == Some(def.id.as_str()) && function.module != def.module);
        let mut items = vec![Item { source, dump: Vec::new() }];
        for function in own.chain(others) {
            if self.skipped.contains_key(&function.id) {
                continue;
            }
            let item = self.function(function, Some(def))?;
            items.push(item);
        }
        if phases == Phases::One && def.c.release.is_some() {
            let release = def.c.release.as_deref().unwrap_or_default();
            let body = def.doc.sections.release.clone().unwrap_or_default();
            let doc = Doc { summary: format!("Releases the {}.", words(&def.id)), body, ..Doc::default() };
            let mut source = self.doc(
                "Close",
                &doc,
                &Extra {
                    notes: vec!["Close takes the object once: no other call takes it after.".to_owned()],
                    ..Extra::default()
                },
                0,
            );
            let _ = write!(
                source,
                "func ({receiver} *{name}) Close() {{\n\t{receiver}.retire()\n\tC.{release}({receiver}.handle)\n}}\n"
            );
            items.push(Item { source, dump: vec![format!("func ({receiver} *{name}) Close()")] });
        }
        for item in &mut items {
            dump.append(&mut item.dump);
        }
        items[0].dump = dump;
        Ok(items)
    }
}

/// The trampoline of callback `id`, which C calls: `mlnGo<Callback>`.
pub(crate) fn trampoline_name(id: &str) -> String {
    format!("mlnGo{}", names::pascal(id))
}

/// A C declaration's type without `const`, as cgo declares an exported
/// function's parameters.
fn strip_const(c: &str) -> String {
    c.replace("const ", "")
}
