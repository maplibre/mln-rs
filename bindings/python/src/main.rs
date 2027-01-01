//! Emit Python signatures and codec descriptors from the same field walk.
use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::Write as _;

use heck::{ToSnakeCase, ToUpperCamelCase};
use mln_bindgen::{Execution, Parameters, ResultShape, Schema, Shape, Target, Type};

fn python(ty: &Type) -> String {
    match ty {
        Type::Unit => "None".into(),
        Type::Bool => "bool".into(),
        Type::Handle(_) | Type::I32 | Type::U32 | Type::U64 | Type::I64 => "int".into(),
        Type::F32 | Type::F64 => "float".into(),
        Type::String | Type::DefaultText => "str".into(),
        Type::Json | Type::JsonInput => "object".into(),
        Type::Bytes => "bytes".into(),
        Type::Transfer(name) | Type::Owned(name) => format!("{name}Handle"),
        Type::Named(name) => name.clone(),
        Type::Optional(t) => format!("Optional[{}]", python(t)),
        Type::Sequence(t) | Type::DefaultEmpty(t) => format!("list[{}]", python(t)),
        Type::Platform(name) => name.to_upper_camel_case(),
    }
}

fn field_name(key: &str) -> String {
    match key.to_snake_case().as_str() {
        "from" => "from_".into(),
        name => name.into(),
    }
}

fn generate(schema: &Schema) -> Result<String, Box<dyn Error>> {
    let mut out = String::from(include_str!("../runtime.py"));
    writeln!(out, "\n_compatibility_id = {}", schema.compatibility_id()?)?;
    let mut descriptors = serde_json::to_value(&schema.types)?;
    let platform: BTreeMap<String, BTreeMap<String, u32>> = serde_json::from_str(include_str!("../../platform.json"))?;
    for name in &schema.platform {
        let base = if schema.flags.contains(name) { "IntFlag" } else { "IntEnum" };
        writeln!(out, "\nclass {}({base}):", name.to_upper_camel_case())?;
        for (key, value) in platform.get(name).ok_or("missing platform constant")? {
            writeln!(out, "    {} = {value}", key.to_snake_case().to_uppercase())?;
        }
    }
    writeln!(out, "\nclass Status(IntEnum):")?;
    for (key, value) in &schema.transport.statuses {
        writeln!(out, "    {} = {value}", key.to_snake_case().to_uppercase())?;
    }
    writeln!(out, "\nclass EventMask(IntFlag):")?;
    for (key, value) in &schema.event_mask {
        writeln!(out, "    {} = {value}", key.to_snake_case().to_uppercase())?;
    }
    for (name, shape) in &schema.types {
        match shape {
            Shape::Fields(fields) => {
                writeln!(out, "\n@dataclass(kw_only=True)\nclass {name}:")?;
                if let Some(doc) = schema.docs.get(name) {
                    writeln!(out, "    {doc:?}")?;
                }
                for (index, (key, ty)) in fields.iter().enumerate() {
                    if let Some(doc) = schema.member_doc(name, key) {
                        writeln!(out, "    #: {doc}")?;
                    }
                    descriptors[name]["fields"][index][0] = field_name(key).into();
                    let default = match ty {
                        Type::DefaultText => " = \"\"",
                        Type::Optional(inner) if matches!(**inner, Type::Json | Type::JsonInput) => " = UNSET",
                        Type::Optional(_) => " = None",
                        Type::DefaultEmpty(_) => " = field(default_factory=list)",
                        _ => "",
                    };
                    writeln!(out, "    {}: {}{default}", field_name(key), python(ty))?;
                }
                if fields.is_empty() {
                    writeln!(out, "    pass")?;
                }
            }
            Shape::Variants(tags) => {
                if let Some(doc) = schema.docs.get(name) {
                    writeln!(out, "#: {doc}")?;
                }
                let tags = tags.iter().filter(|(tag, _)| schema.supports(Target::Native, name, tag));
                for (tag, _) in tags.clone() {
                    if let Some(doc) = schema.member_doc(name, tag) {
                        writeln!(out, "#: {tag} — {doc}")?;
                    }
                }
                let values = tags
                    .map(|(tag, ty)| match ty {
                        Some(t) => format!("Variant[Literal[{tag:?}], {:?}]", python(t)),
                        None => format!("Literal[{tag:?}]"),
                    })
                    .collect::<Vec<_>>();
                writeln!(out, "{name} = Union[{}]", values.join(", "))?;
            }
        }
    }
    let routes: BTreeMap<_, _> = schema
        .owners_for(Target::Native)
        .flat_map(|(_, o)| &o.subscriptions)
        .map(|sub| (&sub.kind, sub.path.iter().map(|key| field_name(key)).collect::<Vec<_>>()))
        .collect();
    writeln!(out, "_routes = {}", serde_json::to_string(&routes)?)?;
    for (kind, base) in std::iter::once(("Global", "_Client"))
        .chain(schema.owners_for(Target::Native).map(|(s, _)| (s.as_str(), "_Owner")))
    {
        let class = if kind == "Global" { "Client".into() } else { format!("{kind}Handle") };
        writeln!(out, "\nclass {class}({base}):")?;
        if let Some(owner) = schema.owners.get(kind) {
            if owner.ready {
                writeln!(out, "    ready: asyncio.Future[Completion[None]]")?;
            }
            if !owner.subscriptions.is_empty() {
                let kinds =
                    owner.subscriptions.iter().map(|sub| format!("{:?}", sub.kind)).collect::<Vec<_>>().join(", ");
                writeln!(
                    out,
                    "    def on(self, kind: Literal[{kinds}], handler):\n        return self._subscribe(kind, handler)"
                )?;
            }
            let release = owner.release.as_ref().map_or("None".to_owned(), |s| format!("{:?}", s.to_snake_case()));
            writeln!(out, "    _release = {release}")?;
        }
        let mut discard = String::new();
        for m in schema.members(kind).chain(schema.members("Mailbox").filter(|_| kind == "Global")) {
            let mut params = vec!["self".to_owned()];
            let mut args = Vec::new();
            match (&m.parameters, &m.input) {
                (Parameters::Options, Type::Named(name)) => {
                    params.push(format!("options: Optional[{name}] = None"));
                    args.push(format!("value={name}() if options is None else options"));
                }
                (Parameters::Positional { required }, Type::Named(name)) => {
                    let Shape::Fields(fields) = &schema.types[name] else {
                        return Err("expected a parameter record".into());
                    };
                    let mut values = Vec::new();
                    for (index, (key, ty)) in fields.iter().enumerate() {
                        let field = field_name(key);
                        let default = if index < *required {
                            ""
                        } else {
                            match ty {
                                Type::Optional(inner) if matches!(**inner, Type::Json | Type::JsonInput) => " = UNSET",
                                Type::DefaultText => " = \"\"",
                                Type::DefaultEmpty(_) => {
                                    params.push(format!("{field}: Optional[{}] = None", python(ty)));
                                    values.push(format!("{field}=[] if {field} is None else {field}"));
                                    continue;
                                }
                                _ => " = None",
                            }
                        };
                        params.push(format!("{field}: {}{default}", python(ty)));
                        values.push(format!("{field}={field}"));
                    }
                    args.push(format!("value={name}({})", values.join(", ")));
                }
                (_, Type::Unit) => {}
                _ => {
                    params.push(format!("value: {}", python(&m.input)));
                    args.push("value=value".to_owned());
                }
            }
            if let Some(key) = m.payload {
                let ty = if m.json_payload { "object" } else { "bytes" };
                params.push(format!("{key}: {ty}"));
                args.push(format!("payload={key}"));
            }
            if m.platform_input() {
                params.push("graphics: RenderInput".into());
                args.push("graphics=graphics".into());
            }
            if schema.retains_receiver(m) {
                args.push("parent=self".into());
            }
            if m.execution == Execution::Command {
                writeln!(
                    discard,
                    "    def {}({}) -> None:\n        {:?}\n        self._owner._client._call({}, self._owner, discard=True, {})",
                    m.member.to_snake_case(),
                    params.join(", "),
                    m.docs,
                    m.opcode,
                    args.join(", ")
                )?;
            }
            let mut output = python(&m.output);
            if let Some(kind) = m.immediate {
                output = format!("{kind}Handle");
            } else if !m.synchronous() {
                if let (ResultShape::OptionalBulk, Type::Optional(t)) = (m.result, &m.output) {
                    output = format!("Optional[Bulk[{}]]", python(t));
                } else if m.result == ResultShape::Bulk {
                    output = format!("Bulk[{output}]");
                } else if m.result == ResultShape::Completion {
                    output = format!("Completion[{output}]");
                }
                output = format!("asyncio.Future[{output}]");
            }
            let (client, owner) = match m.receiver {
                "Global" => ("self", "None"),
                "Mailbox" => ("self", "self._mailbox"),
                _ => ("self._client", "self"),
            };
            writeln!(
                out,
                "    def {}({}) -> {output}:\n        {:?}\n        return {client}._call({}, {owner}, {})",
                m.member.to_snake_case(),
                params.join(", "),
                m.docs,
                m.opcode,
                args.join(", ")
            )?;
        }
        if !discard.is_empty() {
            writeln!(
                out,
                "    def discarding(self) -> _{kind}Commands:\n        return _{kind}Commands(self)\n\nclass _{kind}Commands:\n    def __init__(self, owner: {class}):\n        self._owner = owner\n{discard}"
            )?;
        }
    }
    writeln!(out, "\n_types = json.loads({:?})", descriptors.to_string())?;
    writeln!(out, "_methods = {{m['opcode']: m for m in json.loads({:?})}}", serde_json::to_string(&schema.methods)?)?;
    out.push_str("for _shape in _types.values():\n    if 'variants' in _shape:\n        _shape['variants'] = dict(_shape['variants'])\n");
    Ok(out)
}

fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args_os().nth(1).ok_or("expected output path")?;
    std::fs::write(path, generate(&mln_bindgen::compile()?)?)?;
    Ok(())
}
