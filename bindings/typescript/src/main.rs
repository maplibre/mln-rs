//! Generate an ES module and TypeScript declarations. Only the codecs needed
//! in each direction are emitted. The schema stays on the build machine.

use std::collections::BTreeSet;
use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use mln_bindgen::{
    Consumption, Execution, Method, Parameters, PlatformInput, ResultShape, Schema, Shape, Target, Type,
};

fn typescript(schema: &Schema, ty: &Type) -> String {
    match ty {
        Type::Optional(item) => format!("{} | null", typescript(schema, item)),
        Type::DefaultEmpty(item) | Type::Sequence(item) => format!("Array<{}>", typescript(schema, item)),
        Type::Bytes => "Uint8Array".into(),
        Type::Unit => "void".into(),
        Type::I64 | Type::U64 => "bigint".into(),
        Type::Owned(kind) | Type::Transfer(kind) => format!("{kind}Handle"),
        Type::Handle(kind) => format!("HandleId<{kind:?}>"),
        Type::I32 | Type::U32 | Type::F32 | Type::F64 => "number".into(),
        Type::Json | Type::JsonInput => "unknown".into(),
        Type::Platform(group) => {
            if schema.flags.contains(group) {
                "number".into()
            } else {
                format!("(typeof platform.{group})[keyof typeof platform.{group}]")
            }
        }
        Type::String | Type::DefaultText => "string".into(),
        Type::Bool => "boolean".into(),
        Type::Named(name) => name.clone(),
    }
}

fn optional(ty: &Type) -> &'static str {
    if ty.optional() { "?" } else { "" }
}

fn declarations(schema: &Schema) -> Result<String, Box<dyn Error>> {
    let mut out = String::from("/// <reference lib=\"esnext.disposable\" />\n");
    for (name, shape) in &schema.types {
        if let Some(doc) = schema.docs.get(name) {
            writeln!(out, "/** {doc} */")?;
        }
        match shape {
            Shape::Fields(fields) => {
                writeln!(out, "export interface {name} {{")?;
                for (key, ty) in fields {
                    if !schema.supports(Target::Browser, name, key) {
                        continue;
                    }
                    if let Some(doc) = schema.member_doc(name, key) {
                        writeln!(out, "  /** {doc} */")?;
                    }
                    writeln!(out, "  {key}{}: {};", optional(ty), typescript(schema, ty))?;
                }
                writeln!(out, "}}")?;
            }
            Shape::Variants(variants) => {
                let mut options = Vec::new();
                for (tag, args) in variants {
                    if !schema.supports(Target::Browser, name, tag) {
                        continue;
                    }
                    let doc = schema.member_doc(name, tag).map_or_else(String::new, |doc| format!("/** {doc} */ "));
                    options.push(match args {
                        None => format!("{doc}{tag:?}"),
                        Some(arg) => format!("{doc}{{ kind: {tag:?}; value: {} }}", typescript(schema, arg)),
                    });
                }
                writeln!(out, "export type {name} = {};", options.join(" | "))?;
            }
        }
    }
    writeln!(out, "export const eventMask: {{")?;
    for key in schema.event_mask.keys() {
        writeln!(out, "  readonly {key}: bigint;")?;
    }
    writeln!(out, "}};")?;
    writeln!(out, "export interface Completion<T> {{ value: T; generation: bigint; renderUpdateGeneration: bigint }}")?;
    Ok(out)
}

fn primitive(ty: &Type) -> Option<&'static str> {
    match ty {
        Type::Bytes => Some("buffer"),
        Type::String => Some("text"),
        Type::Json => Some("json"),
        Type::JsonInput => Some("jsonInput"),
        Type::U64 | Type::Handle(_) => Some("u64"),
        Type::I64 => Some("i64"),
        Type::Platform(_) | Type::U32 => Some("u32"),
        Type::I32 => Some("i32"),
        Type::Bool => Some("bool"),
        Type::F32 => Some("f32"),
        Type::F64 => Some("f64"),
        _ => None,
    }
}

#[derive(Default)]
struct Codecs {
    emitted: BTreeSet<String>,
    code: String,
}

fn codec_symbol(ty: &Type) -> String {
    match ty {
        Type::DefaultText => "DefaultText".into(),
        Type::Json => "Json".into(),
        Type::JsonInput => "JsonInput".into(),
        Type::Owned(kind) => format!("Owned{kind}"),
        Type::Transfer(kind) => format!("Transfer{kind}"),
        Type::Optional(item) => format!("Option_{}", codec_symbol(item)),
        Type::DefaultEmpty(item) | Type::Sequence(item) => format!("Vec_{}", codec_symbol(item)),
        _ => ty.symbol(),
    }
}

impl Codecs {
    // Inline primitive and container codecs at the field. Only a codec used
    // as a callback or a named record/variant needs its own function.
    fn expression(&mut self, schema: &Schema, ty: &Type, read: bool, value: &str) -> Result<String, Box<dyn Error>> {
        if let Type::Owned(kind) = ty {
            if !read {
                return Err("returned handles require an output".into());
            }
            return Ok(format!("r.owned({kind}Handle)"));
        }
        if let Type::Transfer(kind) = ty {
            if read {
                return Err("transferred handles require an input".into());
            }
            return Ok(format!("w.transfer({value}, {kind}Handle)"));
        }
        if ty == &Type::DefaultText {
            return Ok(if read { "r.text()".into() } else { format!(r#"w.text({value} ?? "")"#) });
        }
        if let Some(method) = primitive(ty) {
            return Ok(if read { format!("r.{method}()") } else { format!("w.{method}({value})") });
        }
        if let Type::DefaultEmpty(item) = ty {
            let child = self.emit(schema, item, read)?;
            return Ok(if read {
                format!("r.sequence({child})")
            } else {
                format!("w.sequence({value} ?? [], {child})")
            });
        }
        if let Type::Optional(item) | Type::Sequence(item) = ty {
            let child = self.emit(schema, item, read)?;
            let method = match ty {
                Type::Optional(t) if matches!(**t, Type::Json | Type::JsonInput) => "optionalJson",
                Type::Optional(_) => "optional",
                _ => "sequence",
            };
            return Ok(if read { format!("r.{method}({child})") } else { format!("w.{method}({value}, {child})") });
        }
        let child = self.emit(schema, ty, read)?;
        Ok(if read { format!("{child}(r)") } else { format!("{child}(w, {value})") })
    }

    fn emit(&mut self, schema: &Schema, ty: &Type, read: bool) -> Result<String, Box<dyn Error>> {
        let prefix = if read { "read" } else { "write" };
        let symbol = codec_symbol(ty);
        let name = format!("{prefix}{symbol}");
        if !self.emitted.insert(name.clone()) {
            return Ok(name);
        }
        let mut body = String::new();
        let shape = match ty {
            Type::Named(key) => Some(schema.types.get(key).ok_or_else(|| format!("unknown type {key}"))?),
            _ => None,
        };
        match shape {
            None if ty == &Type::Unit => {
                // A unit reply still needs to reject trailing bytes.
            }
            None => {
                let expr = self.expression(schema, ty, read, "v")?;
                let prefix = if read { "return " } else { "" };
                write!(body, "{prefix}{expr};")?;
            }
            Some(Shape::Fields(fields)) => {
                if read {
                    writeln!(body, "return {{")?;
                }
                for (key, field) in fields {
                    if !schema.supports(Target::Browser, &symbol, key) {
                        if read {
                            writeln!(body, "    ...r.absent(),")?;
                        } else {
                            writeln!(body, "  w.absent(v.{key}, {key:?});")?;
                        }
                        continue;
                    }
                    let expr = self.expression(schema, field, read, &format!("v.{key}"))?;
                    if read {
                        writeln!(body, "    {key}: {expr},")?;
                    } else {
                        writeln!(body, "  {expr};")?;
                    }
                }
                if read {
                    write!(body, "  }};")?;
                }
            }
            Some(Shape::Variants(variants))
                if variants
                    .iter()
                    .all(|(tag, args)| args.is_none() && schema.supports(Target::Browser, &symbol, tag)) =>
            {
                let tags = format!("tags{symbol}");
                if self.emitted.insert(tags.clone()) {
                    let names = variants.iter().map(|(tag, _)| tag).collect::<Vec<_>>();
                    writeln!(self.code, "const {tags} = {};", serde_json::to_string(&names)?)?;
                }
                if read {
                    write!(body, "return r.tag({tags});")?;
                } else {
                    write!(body, "w.tag({tags}, v);")?;
                }
            }
            Some(Shape::Variants(variants)) => {
                if read {
                    writeln!(body, "switch (r.u32()) {{")?;
                } else {
                    writeln!(body, "switch (typeof v === 'string' ? v : v.kind) {{")?;
                }
                for (index, (tag, args)) in variants.iter().enumerate() {
                    if !schema.supports(Target::Browser, &symbol, tag) {
                        continue;
                    }
                    let child = args.as_ref().map(|arg| self.expression(schema, arg, read, "v.value")).transpose()?;
                    if read {
                        if let Some(child) = child {
                            writeln!(body, "    case {index}: return {{ kind: {tag:?}, value: {child} }};")?;
                        } else {
                            writeln!(body, "    case {index}: return {tag:?};")?;
                        }
                    } else {
                        write!(body, "    case {tag:?}: w.u32({index}); ")?;
                        if let Some(child) = child {
                            write!(body, "{child}; ")?;
                        }
                        writeln!(body, "return;")?;
                    }
                }
                write!(body, "    default: throw new TypeError('Unknown {symbol} variant');\n  }}")?;
            }
        }
        let params = if read { "r" } else { "w, v" };
        writeln!(self.code, "function {name}({params}) {{\n  {}\n}}", body.trim())?;
        Ok(name)
    }
}

// Lower parameters and the result once for the method body and declaration.
fn emit_method(
    m: &Method,
    schema: &Schema,
    codecs: &mut Codecs,
    js: &mut String,
    declarations: &mut String,
    discard: bool,
) -> Result<(), Box<dyn Error>> {
    let global = m.receiver == "Global";
    let mailbox = m.receiver == "Mailbox";
    let detached = m.detached;
    let rpc = if global || mailbox || detached { "rpc" } else { "this.rpc" };
    let handle = match m.receiver {
        "Global" => "0n",
        "Mailbox" => "handle",
        _ if detached => "handle",
        _ if matches!(m.consumes, Some(Consumption::ReleaseOnAcceptance | Consumption::OnDecode)) => "this",
        _ => "this.id",
    };
    let mut params: Vec<(&str, String)> = vec![];
    let mut expression = String::new();

    let (input, graphics) = match m.parameters {
        Parameters::Platform(PlatformInput::RenderAttach) => {
            params.push(("target", "RenderSurface".into()));
            params.push(("options?", "AttachOptions".into()));
            ("options?.device ?? 0n", "this.rpc.graphics(target, options ?? {}, this)")
        }
        Parameters::Platform(PlatformInput::RenderTarget) => {
            params.push(("target", "PresentationTarget".into()));
            ("undefined", "this.rpc.graphics(target)")
        }
        Parameters::Positional { .. } => {
            let Type::Named(record) = &m.input else { return Err("expected argument record".into()) };
            let Shape::Fields(fields) = &schema.types[record] else { return Err("expected fields".into()) };
            let mut keys = Vec::new();
            for (key, ty) in fields {
                if schema.supports(Target::Browser, record, key) {
                    keys.push(key.as_str());
                    params.push((key, typescript(schema, ty)));
                }
            }
            write!(expression, "{{ {} }}", keys.join(", "))?;
            (expression.as_str(), "null")
        }
        Parameters::Value | Parameters::Options => {
            let options = m.parameters == Parameters::Options;
            params.push((if options { "input?" } else { "input" }, typescript(schema, &m.input)));
            (if options { "input ?? {}" } else { "input" }, "null")
        }
        Parameters::None => ("undefined", "null"),
    };
    let writer = if m.input == Type::Unit { "null".into() } else { codecs.emit(schema, &m.input, false)? };
    let reader = codecs.emit(schema, &m.output, true)?;
    let wire_opcode = if m.json_payload {
        let pair = match m.name.as_str() {
            "setStyleJson" => "setStyleWire",
            "setGeoJsonSourceData" => "setGeoJsonSourceWire",
            other => return Err(format!("missing wire pair for json_payload method {other}").into()),
        };
        Some(schema.methods.iter().find(|other| other.name == pair).ok_or("missing wire opcode")?.opcode)
    } else {
        None
    };
    let (opcode, payload) = if let Some(key) = m.payload {
        params.push((key, if m.json_payload { "object | Uint8Array".into() } else { "Uint8Array".into() }));
        if let Some(wire_op) = wire_opcode {
            (
                format!("({key} instanceof Uint8Array ? {} : {wire_op})", m.opcode),
                format!("({key} instanceof Uint8Array ? {key} : {rpc}.jsonWire({key}))"),
            )
        } else {
            (m.opcode.to_string(), format!("{key} ?? undefined"))
        }
    } else {
        (m.opcode.to_string(), "null".into())
    };
    let args = format!("{opcode}, {handle}, {writer}, {input}, {reader}, {payload}");
    let parent = if schema.retains_receiver(m) { ", this" } else { "" };
    let call = if m.synchronous() {
        format!("{rpc}.sync({args}{parent})")
    } else {
        let signal = if discard {
            "discard"
        } else {
            params.push(("signal?", "AbortSignal".into()));
            "signal"
        };
        let bulk = serde_json::to_string(&m.reply_payload)?;
        let query = m.result == ResultShape::Value;
        format!("{rpc}.submit({args}, {signal}, {graphics}, {}, {bulk}, {query})", m.immediate())
    };
    let arguments = params.iter().map(|(key, _)| key.trim_end_matches('?')).collect::<Vec<_>>();
    if mailbox {
        let args = ["rpc", "handle"].into_iter().chain(arguments).collect::<Vec<_>>().join(", ");
        writeln!(js, "export function {}({args}) {{ return {call}; }}", m.name)?;
        return Ok(());
    }
    let mut result = typescript(schema, &m.output);
    let name = m.member.as_str();
    let mut body = format!("return {call};");
    if detached {
        writeln!(codecs.code, "export function {name}(rpc, handle) {{ return {call}; }}")?;
        body = format!("return {name}(this.rpc, this.teardownId);");
    }
    if let Some(kind) = m.immediate {
        result = format!("{kind}Handle");
        body = format!("const {{ handle, done }} = {call}; return new {result}({rpc}, handle, done{parent});");
    } else if m.consumes == Some(Consumption::OnSuccess) {
        body = format!("const value = {call}; this.consumed(); return value;");
    } else if !m.synchronous() {
        result = match m.result {
            ResultShape::Value => format!("Promise<{result}>"),
            ResultShape::Completion => format!("Promise<Completion<{result}>>"),
            ResultShape::Bulk | ResultShape::OptionalBulk => {
                let key = m.reply_payload.ok_or("missing bulk field")?;
                let absent = if m.result == ResultShape::OptionalBulk { " | null" } else { "" };
                format!("Promise<(NonNullable<{result}> & {{ {key}: Uint8Array }}){absent}>")
            }
            ResultShape::Ready => return Err("missing immediate owner".into()),
        };
    }
    let signature = params
        .iter()
        .enumerate()
        .map(|(index, (key, ty))| {
            let suffix = match m.parameters {
                Parameters::Positional { required }
                    if index >= required && *key != "signal?" && m.payload != Some(*key) =>
                {
                    "?"
                }
                _ => "",
            };
            format!("{key}{suffix}: {ty}")
        })
        .collect::<Vec<_>>()
        .join(", ");
    let arguments = arguments.join(", ");
    if discard {
        writeln!(declarations, "    {name}({signature}): void;")?;
        return writeln!(js, "    {name}: ({arguments}) => {call},").map_err(Into::into);
    }
    let comma = if global { "," } else { "" };
    writeln!(declarations, "  /** {} */\n  {name}({signature}): {result};", m.docs)?;
    writeln!(js, "  {name}({arguments}) {{ {body} }}{comma}")?;
    Ok(())
}

fn owners(schema: &Schema, codecs: &mut Codecs, js: &mut String, dts: &mut String) -> Result<(), Box<dyn Error>> {
    writeln!(dts, "export const status: {};", serde_json::to_string(&schema.transport.statuses)?)?;
    dts.push_str(include_str!("../owners.d.ts"));
    js.push_str("import { Owner, lifetime, discard } from './owner.js';\n");
    for (kind, plan) in schema.owners_for(Target::Browser) {
        let owner = format!("{kind}Handle");
        writeln!(js, "export class {owner} extends Owner {{")?;
        writeln!(dts, "export interface {owner} extends Owner<{kind:?}> {{")?;
        if plan.ready {
            writeln!(dts, "  readonly ready: Promise<Completion<void>>;")?;
        }
        let commands = schema.browser_members(kind).filter(|m| m.execution == Execution::Command).collect::<Vec<_>>();
        if !commands.is_empty() {
            writeln!(js, "  get discarding() {{ return {{")?;
            writeln!(dts, "  readonly discarding: {{")?;
            for m in commands {
                emit_method(m, schema, codecs, js, dts, true)?;
            }
            writeln!(js, "  }}; }}")?;
            writeln!(dts, "  }};")?;
        }
        if !plan.subscriptions.is_empty() {
            let kinds = plan.subscriptions.iter().map(|s| format!("{:?}", s.kind)).collect::<Vec<_>>().join(" | ");
            writeln!(dts, "  on<K extends {kinds}>(kind: K, handler: NoticeHandler<K>): () => void;")?;
            writeln!(js, "  on(kind, handler) {{ return this.subscribe(kind, handler); }}")?;
        }
        for m in schema.browser_members(kind) {
            emit_method(m, schema, codecs, js, dts, false)?;
        }
        writeln!(js, "}}")?;
        writeln!(dts, "}}")?;
    }
    writeln!(js, "export function noticeReceiver(notice) {{ switch (notice.kind) {{")?;
    for subscription in schema.owners_for(Target::Browser).flat_map(|(_, o)| &o.subscriptions) {
        writeln!(js, "case {:?}: return notice.value.{};", subscription.kind, subscription.path.join("."))?;
    }
    writeln!(js, "}} }}")?;
    js.push_str("export function bind(rpc) {\n return Object.assign(lifetime(rpc), {\n");
    dts.push_str("export interface Client extends ClientLifetime {\n");
    for (kind, plan) in schema.owners_for(Target::Browser) {
        if plan.platform.is_some() {
            writeln!(
                dts,
                "  /** Take ownership of a live {kind} from this Wasm instance. */\n  adopt{kind}(id: bigint): {kind}Handle;"
            )?;
            writeln!(js, "  adopt{kind}(id) {{ return new {kind}Handle(rpc, id); }},")?;
        }
    }
    for m in schema.browser_members("Global") {
        emit_method(m, schema, codecs, js, dts, false)?;
    }
    js.push_str(" });\n}\n");
    dts.push_str("}\n");
    Ok(())
}

fn generate(schema: &Schema, dir: &std::path::Path) -> Result<(), Box<dyn Error>> {
    let mut codecs = Codecs::default();
    let mut out = format!("export const compatibilityId = {}n;\n", schema.compatibility_id()?);
    out.push_str("export const eventMask = Object.freeze({\n");
    for (name, bits) in &schema.event_mask {
        writeln!(out, "  {name}: {bits}n,")?;
    }
    writeln!(
        out,
        "}});\nexport const status = Object.freeze({});",
        serde_json::to_string(&schema.transport.statuses)?
    )?;
    let envelopes = codecs.emit(schema, &Type::Sequence(Box::new(Type::Named("Envelope".into()))), true)?;
    let notice = codecs.emit(schema, &Type::Named("Notice".into()), true)?;
    writeln!(out, "export {{ {envelopes} as readEnvelopes, {notice} }};")?;
    let mut dts = declarations(schema)?;
    let platform: serde_json::Value = serde_json::from_str(include_str!("../../platform.json"))?;
    for group in &schema.platform {
        if !platform[group].is_object() {
            return Err(format!("missing platform constants {group}").into());
        }
    }
    writeln!(dts, "export const platform: {platform};")?;
    writeln!(out, "export const platform = Object.freeze({platform});")?;
    for m in schema.browser_members("Mailbox") {
        emit_method(m, schema, &mut codecs, &mut out, &mut dts, false)?;
    }
    owners(schema, &mut codecs, &mut out, &mut dts)?;
    out.push_str(&codecs.code);
    fs::create_dir_all(dir)?;
    fs::write(dir.join("api.d.ts"), dts)?;
    fs::write(dir.join("api.js"), out)?;
    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let dir = PathBuf::from(std::env::args_os().nth(1).ok_or("expected output directory")?);
    generate(&mln_bindgen::compile()?, &dir)
}
