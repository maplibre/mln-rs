//! Zig owners and typed completions over the raw C ABI.
use std::error::Error;
use std::fmt::Write as _;

use heck::{ToSnakeCase, ToUpperCamelCase};
use mln_bindgen::{Consumption, Execution, Method, ResultShape, Schema, Shape, Target, Type};

fn zig(ty: &Type, read: bool) -> String {
    match ty {
        Type::Unit => "void".into(),
        Type::Named(name) => format!("{}.{name}", if read { "View" } else { "Input" }),
        Type::Transfer(kind) => format!("*handles.{kind}"),
        Type::Owned(kind) => format!("handles.{kind}"),
        Type::Optional(inner) => format!("?{}", zig(inner, read)),
        Type::Sequence(inner) | Type::DefaultEmpty(inner) => {
            if read {
                format!("Sequence({})", zig(inner, true))
            } else {
                format!("[]const {}", zig(inner, false))
            }
        }
        Type::Bytes => "Bytes".into(),
        Type::JsonInput => "JsonInput".into(),
        Type::String | Type::DefaultText | Type::Json => "[]const u8".into(),
        Type::Bool
        | Type::U64
        | Type::Handle(_)
        | Type::I32
        | Type::U32
        | Type::F32
        | Type::F64
        | Type::I64
        | Type::Platform(_) => ty.symbol(),
    }
}

fn records(out: &mut String, schema: &Schema, read: bool) -> std::fmt::Result {
    writeln!(out, "pub const {} = struct {{", if read { "View" } else { "Input" })?;
    for (name, shape) in &schema.types {
        let input = schema.is_input(name);
        if (read && !schema.is_output(name)) || (!read && !input) {
            continue;
        }
        if read && input && !schema.contains_sequence(&Type::Named(name.clone())) {
            writeln!(out, "    pub const {name} = Input.{name};")?;
            continue;
        }
        if let Some(doc) = schema.docs.get(name) {
            writeln!(out, "    /// {doc}")?;
        }
        match shape {
            Shape::Fields(fields) => {
                writeln!(out, "    pub const {name} = struct {{")?;
                for (index, (key, ty)) in fields.iter().enumerate() {
                    if !schema.supports(Target::Native, name, key) {
                        writeln!(out, "        _reserved_{index}: Absent = .{{}},")?;
                        continue;
                    }
                    if let Some(doc) = schema.member_doc(name, key) {
                        writeln!(out, "        /// {doc}")?;
                    }
                    let default = match ty {
                        Type::Optional(_) => " = null",
                        Type::DefaultEmpty(_) if !read => " = &.{}",
                        Type::DefaultText => " = \"\"",
                        _ => "",
                    };
                    writeln!(out, "        @\"{}\": {}{default},", key.to_snake_case(), zig(ty, read))?;
                }
            }
            Shape::Variants(tags) => {
                let sum = tags.iter().any(|(_, ty)| ty.is_some());
                let fields = tags.iter().enumerate().filter(|(_, (key, _))| schema.supports(Target::Native, name, key));
                let restricted = fields.clone().count() != tags.len();
                let kind = if !sum {
                    "enum(u32)"
                } else if restricted {
                    writeln!(out, "    const {name}Tag = enum(u32) {{")?;
                    for (index, (key, _)) in fields.clone() {
                        writeln!(out, "        @\"{}\" = {index},", key.to_snake_case())?;
                    }
                    writeln!(out, "    }};")?;
                    &format!("union({name}Tag)")
                } else {
                    "union(enum)"
                };
                writeln!(out, "    pub const {name} = {kind} {{")?;
                for (index, (key, ty)) in fields {
                    if let Some(doc) = schema.member_doc(name, key) {
                        writeln!(out, "        /// {doc}")?;
                    }
                    let field = if sum {
                        format!(": {}", ty.as_ref().map_or_else(|| "void".into(), |t| zig(t, read)))
                    } else if restricted {
                        format!(" = {index}")
                    } else {
                        String::new()
                    };
                    writeln!(out, "        @\"{}\"{field},", key.to_snake_case())?;
                }
            }
        }
        writeln!(out, "    }};")?;
    }
    writeln!(out, "}};")
}

fn emit(out: &mut String, schema: &Schema, m: &Method, discard: bool) -> std::fmt::Result {
    let owner = !matches!(m.receiver, "Global" | "Mailbox");
    let client = if discard {
        "self.owner.client"
    } else if owner {
        "self.client"
    } else {
        "self"
    };
    let mut params = vec![if discard { "self: @This()" } else { "self: *@This()" }.to_owned()];
    let handle = if discard {
        "self.owner.id"
    } else if m.detached {
        "(if (self.id == 0) self.retiring else self.id)"
    } else {
        "self.id"
    };
    let handle = match m.receiver {
        "Global" => "0",
        "Mailbox" => "self.mailbox",
        _ => handle,
    };
    let input = if m.input == Type::Unit {
        "{}"
    } else {
        params.push(format!("input: {}", zig(&m.input, false)));
        "input"
    };
    let payload = m.payload.unwrap_or("&.{}");
    if m.payload.is_some() {
        params.push(format!("{payload}: []const u8"));
    }
    let graphics = if m.platform_input() {
        params.push("graphics: *const c.mln_render_input".into());
        "graphics"
    } else {
        "null"
    };
    let output = zig(&m.output, true);
    let result = if discard {
        "void".into()
    } else if m.synchronous() {
        output.clone()
    } else if let Some(kind) = m.immediate {
        kind.into()
    } else {
        let shape = match m.result {
            ResultShape::Value => "value",
            ResultShape::Ready | ResultShape::Completion => "completion",
            ResultShape::Bulk => "bulk",
            ResultShape::OptionalBulk => "optional_bulk",
        };
        format!("Ticket({output}, .{shape})")
    };
    writeln!(out, "    /// {}\n    pub fn {}({}) !{result} {{", m.docs, m.member, params.join(", "))?;
    if owner {
        writeln!(out, "        if ({handle} == 0) return error.Consumed;")?;
    }
    writeln!(out, "        const encoded = try {client}.request.encode({input});")?;
    let opcode = m.opcode;
    let args = format!("{opcode}, {handle}, encoded, {payload}");
    if m.synchronous() {
        if m.consumes == Some(Consumption::OnDecode) {
            writeln!(out, "        errdefer self.deinit();")?;
        }
        let call = format!("{client}.call({output}, {args})");
        if m.consumes.is_some() {
            writeln!(out, "        const value = try {call};\n        self.id = 0;\n        return value;")?;
        } else {
            writeln!(out, "        return {call};")?;
        }
    } else {
        let created = if m.immediate() {
            writeln!(out, "        var id: u64 = 0;")?;
            "&id"
        } else {
            "null"
        };
        writeln!(out, "        try {client}.submit({args}, {graphics}, {created}, {discard});")?;
        if m.release() {
            if schema.members(m.receiver).any(|other| other.detached) {
                writeln!(out, "        self.retiring = self.id;")?;
            }
            writeln!(out, "        self.id = 0;")?;
        }
        let ticket = format!(".{{ .client = {client}, .correlation = {client}.serial, .opcode = {opcode} }}");
        if m.immediate() {
            writeln!(out, "        if (id == 0) return error.InvalidHandle;")?;
            writeln!(out, "        return .{{ .client = {client}, .id = id, .ready = {ticket} }};")?;
        } else if !discard {
            writeln!(out, "        return {ticket};")?;
        }
    }
    writeln!(out, "    }}")
}

fn main() -> Result<(), Box<dyn Error>> {
    let schema = mln_bindgen::compile()?;
    let mut out = String::from(include_str!("../client.zig").strip_suffix("};\n").ok_or("expected Client definition")?);
    for m in schema.members("Global").chain(schema.members("Mailbox")) {
        emit(&mut out, &schema, m, false)?;
    }
    writeln!(out, "}};")?;
    out.push_str(include_str!("../wire.zig"));
    writeln!(out, "pub const compatibility_id: u64 = {};", schema.compatibility_id()?)?;
    writeln!(out, "pub const EventMask = struct {{")?;
    for (name, bits) in &schema.event_mask {
        writeln!(out, "    pub const {}: u64 = {bits};", name.to_snake_case())?;
    }
    writeln!(out, "}};")?;
    writeln!(out, "fn checkStatus(status:c.mln_status) !void {{ switch(status) {{ 0=>return,")?;
    for (name, code) in &schema.transport.statuses {
        if *code != 0 {
            writeln!(out, "{code}=>return error.{},", name.to_upper_camel_case())?;
        }
    }
    writeln!(out, "else=>return error.UnknownStatus, }} }}")?;
    for (kind, owner) in schema.owners_for(Target::Native) {
        writeln!(out, "pub const {kind} = struct {{\n    client: *Client,\n    id: u64,")?;
        if schema.members(kind).any(|m| m.detached) {
            writeln!(out, "    retiring: u64 = 0,")?;
        }
        if owner.ready {
            writeln!(out, "    ready: Ticket(void, .completion),")?;
        }
        writeln!(
            out,
            "    pub fn deinit(self: *@This()) void {{\n        if (self.id != 0) _ = c.mln_handle_dispose(self.id, null);\n        self.id = 0;\n    }}"
        )?;
        if schema.members(kind).any(|m| m.execution == Execution::Command) {
            writeln!(
                out,
                "    pub fn discarding(self:*@This()) Discarding {{return .{{.owner=self}};}}\n    pub const Discarding=struct {{owner:*{kind},"
            )?;
            for m in schema.members(kind).filter(|m| m.execution == Execution::Command) {
                emit(&mut out, &schema, m, true)?;
            }
            writeln!(out, "    }};")?;
        }
        for m in schema.members(kind) {
            emit(&mut out, &schema, m, false)?;
        }
        writeln!(out, "}};")?;
    }
    records(&mut out, &schema, false)?;
    records(&mut out, &schema, true)?;
    let path = std::env::args_os().nth(1).ok_or("expected output path")?;
    std::fs::write(path, out)?;
    Ok(())
}
