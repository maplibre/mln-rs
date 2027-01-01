//! Flatten the typed RPC service for language emitters and check its closure.

pub mod c;
mod source;

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fmt::Write as _;

use heck::ToLowerCamelCase;
use mln_rpc::api;
use mln_rpc::schema::{Message, Platform};
use serde::Serialize;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Type {
    Unit,
    Bool,
    I32,
    I64,
    U32,
    U64,
    F32,
    F64,
    String,
    Json,
    JsonInput,
    Platform(String),
    DefaultEmpty(Box<Type>),
    DefaultText,
    Bytes,
    Handle(String),
    Transfer(String),
    Owned(String),
    Optional(Box<Type>),
    Sequence(Box<Type>),
    Named(String),
}

impl Type {
    #[must_use]
    pub fn optional(&self) -> bool {
        matches!(self, Self::Optional(_) | Self::DefaultEmpty(_) | Self::DefaultText)
    }

    /// Stable suffix for generated codec identifiers. Handles use the u64 codec.
    #[must_use]
    pub fn symbol(&self) -> String {
        match self {
            Self::Unit => "Unit".into(),
            Self::Handle(_) | Self::Transfer(_) | Self::Owned(_) | Self::U64 => "u64".into(),
            Self::Bool => "bool".into(),
            Self::I32 => "i32".into(),
            Self::I64 => "i64".into(),
            Self::Platform(_) | Self::U32 => "u32".into(),
            Self::F32 => "f32".into(),
            Self::F64 => "f64".into(),
            Self::Json | Self::String | Self::DefaultText => "String".into(),
            Self::JsonInput => "JsonInput".into(),
            Self::Bytes => "Vec_u8".into(),
            Self::Named(name) => name.clone(),
            Self::Optional(item) => format!("Option_{}", item.symbol()),
            Self::DefaultEmpty(item) | Self::Sequence(item) => format!("Vec_{}", item.symbol()),
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Shape {
    Fields(Vec<(String, Type)>),
    Variants(Vec<(String, Option<Type>)>),
}

pub use mln_rpc::api::{Consumption, Execution, PlatformInput};

/// The public result of a call, independent of the transport envelope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ResultShape {
    Value,
    Completion,
    Bulk,
    OptionalBulk,
    Ready,
}

/// How a language projects the input onto method parameters.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Parameters {
    None,
    Value,
    Options,
    Positional { required: usize },
    Platform(PlatformInput),
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Subscription {
    pub kind: String,
    /// Path from the notice value to the receiving owner's ID.
    pub path: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Method {
    pub name: String,
    pub docs: String,
    pub requires: Option<api::Requirement>,
    pub errors: Vec<String>,
    pub opcode: u32,
    pub receiver: &'static str,
    pub input: Type,
    pub output: Type,
    pub member: String,
    pub detached: bool,
    pub parameters: Parameters,
    pub result: ResultShape,
    pub json_payload: bool,
    pub payload: Option<&'static str>,
    pub execution: Execution,
    pub reply_payload: Option<&'static str>,
    pub immediate: Option<&'static str>,
    pub consumes: Option<Consumption>,
}

impl Method {
    #[must_use]
    pub fn platform_input(&self) -> bool {
        matches!(self.parameters, Parameters::Platform(_))
    }

    /// A release retires an owner on submission, before its completion.
    #[must_use]
    pub fn release(&self) -> bool {
        self.consumes == Some(Consumption::ReleaseOnAcceptance)
    }

    #[must_use]
    pub fn synchronous(&self) -> bool {
        self.execution == Execution::Sync
    }

    #[must_use]
    pub fn immediate(&self) -> bool {
        self.immediate.is_some()
    }
}

#[derive(Debug, Serialize)]
pub struct Transport {
    pub epoch: u32,
    pub statuses: BTreeMap<String, i32>,
}

#[derive(Debug, Default, Serialize)]
pub struct Owner {
    /// The platform supplies handles with no application constructor.
    pub platform: Option<Platform>,
    pub ready: bool,
    pub release: Option<String>,
    pub subscriptions: Vec<Subscription>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Schema {
    pub docs: BTreeMap<String, &'static str>,
    pub member_platforms: BTreeMap<String, Platform>,
    pub platform: BTreeSet<String>,
    pub flags: BTreeSet<String>,
    pub types: BTreeMap<String, Shape>,
    pub methods: Vec<Method>,
    pub owners: BTreeMap<String, Owner>,
    pub event_mask: BTreeMap<String, String>,
    pub transport: Transport,
}

/// Inspect the complete type, including payloads of variants and containers.
fn contains(types: &BTreeMap<String, Shape>, ty: &Type, matches: impl Fn(&Type) -> bool + Copy) -> bool {
    let visit = |item: &Type| contains(types, item, matches);
    matches(ty)
        || match ty {
            Type::Optional(item) | Type::Sequence(item) | Type::DefaultEmpty(item) => visit(item),
            Type::Named(name) => match &types[name] {
                Shape::Fields(fields) => fields.iter().any(|(_, t)| visit(t)),
                Shape::Variants(tags) => tags.iter().any(|(_, t)| t.as_ref().is_some_and(visit)),
            },
            _ => false,
        }
}

fn operation(m: &api::Method, types: &mut source::Types) -> Result<Method> {
    let input = types.resolve(m.input)?;
    let output = types.resolve(m.output)?;
    let execution = m.execution;
    let sync = execution == Execution::Sync;
    let consumes = m.consumes;
    match consumes {
        None => {}
        Some(Consumption::OnSuccess | Consumption::OnDecode) if sync => {}
        Some(Consumption::ReleaseOnAcceptance)
            if execution == Execution::Operation && input == Type::Unit && output == Type::Unit => {}
        _ => return Err(format!("invalid consumption point for {}", m.name).into()),
    }
    let owned = |ty: &Type| contains(&types.types, ty, |t| matches!(t, Type::Owned(_)));
    let transfer = |ty: &Type| contains(&types.types, ty, |t| matches!(t, Type::Transfer(_)));
    if owned(&input)
        || transfer(&output)
        || (!sync && owned(&output))
        || (execution != Execution::Operation && transfer(&input))
        || (sync && m.reply_payload.is_some())
        || (consumes.is_some() && (m.receiver == "Global" || m.immediate.is_some() || owned(&output)))
        || (m.immediate.is_some() && (sync || output != Type::Unit))
    {
        return Err(format!("invalid ownership or reply for {}", m.name).into());
    }
    let native = m.native;
    match (native, &input, sync) {
        (None, _, _) | (Some(PlatformInput::RenderTarget), Type::Unit, false) => {}
        (Some(PlatformInput::RenderAttach), Type::Handle(kind), false) if kind == "GpuDevice" => {}
        _ => return Err(format!("unsupported platform argument for {}", m.name).into()),
    }
    if m.detached && (!sync || consumes.is_some() || m.receiver == "Global") {
        return Err(format!("invalid teardown borrow on {}", m.name).into());
    }
    let fields = match &input {
        Type::Named(name) => match &types.types[name] {
            Shape::Fields(fields) => Some(fields),
            Shape::Variants(_) => None,
        },
        _ => None,
    };
    let parameters = if let Some(platform) = native {
        Parameters::Platform(platform)
    } else if m.positional {
        let fields = fields.ok_or("positional arguments need a record")?;
        let required = fields.iter().rposition(|(_, ty)| !ty.optional()).map_or(0, |n| n + 1);
        Parameters::Positional { required: if m.payload.is_some() { fields.len() } else { required } }
    } else if input == Type::Unit {
        Parameters::None
    } else if m.payload.is_none() && fields.is_some_and(|f| f.iter().all(|(_, t)| t.optional())) {
        Parameters::Options
    } else {
        Parameters::Value
    };
    if m.reply_payload.is_some() {
        let metadata = if let Type::Optional(inner) = &output { inner.as_ref() } else { &output };
        let Type::Named(name) = metadata else { return Err("bulk replies require record metadata".into()) };
        let Shape::Fields(fields) = &types.types[name] else {
            return Err("bulk replies require record metadata".into());
        };
        if fields.iter().any(|(key, _)| Some(key.as_str()) == m.reply_payload) {
            return Err(format!("duplicate bulk field on {}", m.name).into());
        }
    }
    let result = if m.immediate.is_some() {
        ResultShape::Ready
    } else if m.reply_payload.is_some() {
        if matches!(output, Type::Optional(_)) { ResultShape::OptionalBulk } else { ResultShape::Bulk }
    } else if execution == Execution::Command || (execution == Execution::Operation && output == Type::Unit) {
        ResultShape::Completion
    } else {
        ResultShape::Value
    };
    let member = if consumes == Some(Consumption::ReleaseOnAcceptance) {
        "release".to_owned()
    } else {
        m.member.unwrap_or(m.name).to_lower_camel_case()
    };
    let mut errors = Vec::new();
    for status in m.errors {
        let &(name, _) = mln_rpc::raw::STATUSES.iter().find(|(_, code)| code == status).ok_or("unknown error")?;
        errors.push(name.trim_start_matches("STATUS_").to_lower_camel_case());
    }
    let mut docs = m.docs.trim().to_owned();
    if let Some(requirement) = m.requires {
        docs.push_str(match requirement {
            api::Requirement::AmbientCache => " Requires a native memory or SQLite cache.",
            api::Requirement::CacheDatabase => " Requires a native SQLite cache.",
            api::Requirement::DisplayPacing => " Requires a native display pacer.",
        });
    }
    if !errors.is_empty() {
        write!(docs, " May report {}.", errors.join(", "))?;
    }
    Ok(Method {
        requires: m.requires,
        errors,
        name: m.name.to_lower_camel_case(),
        docs,
        opcode: m.opcode,
        receiver: m.receiver,
        input,
        output,
        member,
        detached: m.detached,
        parameters,
        result,
        json_payload: m.json_payload,
        payload: m.payload,
        execution,
        reply_payload: m.reply_payload,
        immediate: m.immediate,
        consumes,
    })
}

fn event_masks(types: &BTreeMap<String, Shape>) -> Result<BTreeMap<String, String>> {
    let Some(Shape::Variants(tags)) = types.get("EventKind") else { return Err("missing EventKind".into()) };
    let mut masks = BTreeMap::new();
    let (mut maps, mut offline) = (0, 0);
    for (index, (name, _)) in tags.iter().enumerate() {
        let bit = 1_u64.checked_shl(u32::try_from(index + 1)?).ok_or("event mask overflow")?;
        match api::events::EVENT_SOURCES.get(index).ok_or("missing event source")? {
            api::events::EventSource::Map => maps |= bit,
            api::events::EventSource::Runtime => offline |= bit,
        }
        masks.insert(name.clone(), bit.to_string());
    }
    for (name, value) in [("none", 0), ("allMapEvents", maps), ("allRuntimeEvents", offline), ("all", maps | offline)] {
        masks.insert(name.into(), value.to_string());
    }
    Ok(masks)
}

/// A notice's borrowed receiver selects the subscription. Owned requests
/// inside the same message belong to the recipient and never route delivery.
fn subscriptions(types: &BTreeMap<String, Shape>, owners: &mut BTreeMap<String, Owner>) -> Result<()> {
    fn receiver<'a>(ty: &'a Type, types: &'a BTreeMap<String, Shape>) -> Result<Option<(&'a str, Vec<String>)>> {
        if let Type::Handle(kind) = ty {
            return Ok(Some((kind, Vec::new())));
        }
        let Type::Named(name) = ty else { return Ok(None) };
        let Shape::Fields(fields) = &types[name] else { return Ok(None) };
        let mut found = None;
        for (field, child) in fields {
            if let Some((kind, mut path)) = receiver(child, types)? {
                path.insert(0, field.clone());
                if found.replace((kind, path)).is_some() {
                    return Err(format!("ambiguous notice receiver in {name}").into());
                }
            }
        }
        Ok(found)
    }
    let Shape::Variants(notices) = &types["Notice"] else { return Err("expected notice variants".into()) };
    for (kind, value) in notices {
        if let Some(value) = value
            && let Some((owner, path)) = receiver(value, types)?
        {
            owners
                .get_mut(owner)
                .ok_or("unknown notice owner")?
                .subscriptions
                .push(Subscription { kind: kind.clone(), path });
        }
    }
    Ok(())
}

/// Embed the same transport identifier in each independently built platform library.
pub fn write_compatibility_id() -> Result<()> {
    let id = compile()?.compatibility_id()?;
    let path = std::path::PathBuf::from(std::env::var_os("OUT_DIR").ok_or("missing OUT_DIR")?);
    std::fs::write(path.join("compatibility.rs"), format!("u64::from_le_bytes({:?})", id.to_le_bytes()))?;
    Ok(())
}

pub fn compile() -> Result<Schema> {
    let mut source = source::Types::default();
    source.resolve(api::Envelope::TYPE)?;
    source.resolve(api::events::Notice::TYPE)?;

    let mut names = BTreeSet::new();
    let mut members = BTreeSet::new();
    let mut codes = BTreeSet::new();
    let mut owners = BTreeMap::<String, Owner>::new();
    let mut answers = BTreeSet::new();
    let mut methods = Vec::new();
    for method in api::methods() {
        let m = operation(method, &mut source)?;
        if !members.insert((m.receiver, m.member.clone())) {
            return Err(format!("duplicate public member {}.{}", m.receiver, m.member).into());
        }
        if !names.insert(m.name.clone()) || !codes.insert(m.opcode) || m.opcode == 0 {
            return Err(format!("duplicate operation or reserved opcode for {}", m.name).into());
        }
        if m.consumes == Some(Consumption::OnDecode) && !answers.insert(m.receiver) {
            return Err(format!("duplicate answer for {}", m.receiver).into());
        }
        if let Some(kind) = m.immediate {
            owners.entry(kind.into()).or_default().ready = true;
        }
        methods.push(m);
    }
    let types = source.types;
    let event_mask = event_masks(&types)?;
    let mut statuses = BTreeMap::new();
    for &(name, code) in mln_rpc::raw::STATUSES {
        let key = name.strip_prefix("STATUS_").ok_or("invalid status name")?.to_lower_camel_case();
        if statuses.insert(key, code).is_some() {
            return Err(format!("duplicate status {name}").into());
        }
    }
    let transport = Transport { epoch: api::ABI_VERSION, statuses };
    if source.requests != answers {
        return Err("each request delivered by notice needs a matching answer".into());
    }
    for kind in source.owned {
        owners.entry(kind.into()).or_default();
    }
    for &(kind, platform) in api::PLATFORM_HANDLES {
        if owners.insert(kind.into(), Owner { platform: Some(platform), ..Owner::default() }).is_some() {
            return Err(format!("platform handle {kind} already has a creator").into());
        }
    }
    for kind in source.handles {
        if !owners.contains_key(kind) {
            return Err(format!("missing origin for {kind}").into());
        }
    }
    for m in &methods {
        if matches!(m.receiver, "Global" | "Mailbox") {
            continue;
        }
        let owner = owners.get_mut(m.receiver).ok_or_else(|| format!("unknown receiver {}", m.receiver))?;
        if m.release() && owner.release.replace(m.member.clone()).is_some() {
            return Err(format!("multiple release methods for {}", m.receiver).into());
        }
    }
    subscriptions(&types, &mut owners)?;
    Ok(Schema {
        docs: source.docs,
        member_platforms: source.member_platforms,
        platform: source.platform,
        flags: source.flags,
        types,
        methods,
        owners,
        event_mask,
        transport,
    })
}

/// Native distributions expose Apple integration when built on Apple platforms.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Native,
    Browser,
}

impl Target {
    fn supports(self, platform: Platform) -> bool {
        match platform {
            Platform::All => true,
            Platform::Browser => self == Self::Browser,
            Platform::Native | Platform::Apple => self == Self::Native,
        }
    }
}

impl Schema {
    pub fn owners_for(&self, target: Target) -> impl Iterator<Item = (&String, &Owner)> {
        self.owners.iter().filter(move |(_, owner)| owner.platform.is_none_or(|p| target.supports(p)))
    }

    #[must_use]
    pub fn supports(&self, target: Target, name: &str, key: &str) -> bool {
        self.member_platforms.get(&format!("{name}.{key}")).is_none_or(|&p| target.supports(p))
    }

    #[must_use]
    pub fn member_doc(&self, name: &str, key: &str) -> Option<&str> {
        self.docs.get(&format!("{name}.{key}")).copied()
    }

    /// Epoch zero requires an exact match. FNV-1a over the ordered model is
    /// deterministic across host toolchains and adds no schema to the binary.
    pub fn compatibility_id(&self) -> Result<u64> {
        Ok(if self.transport.epoch == 0 {
            let mut model = serde_json::to_value(self)?;
            // Documentation changes do not affect interoperability.
            model["docs"] = serde_json::Value::Null;
            if let Some(methods) = model["methods"].as_array_mut() {
                for method in methods {
                    method["docs"] = serde_json::Value::Null;
                }
            }
            serde_json::to_vec(&model)?
                .into_iter()
                .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3))
        } else {
            u64::from(self.transport.epoch)
        })
    }

    /// Named records and variants that can occur in an application request.
    #[must_use]
    pub fn is_input(&self, name: &str) -> bool {
        self.methods.iter().any(|m| contains(&self.types, &m.input, |ty| matches!(ty, Type::Named(n) if n == name)))
    }

    /// Replies include mailbox envelopes and unsolicited notices.
    #[must_use]
    pub fn is_output(&self, name: &str) -> bool {
        let reads = |root: &Type| contains(&self.types, root, |ty| matches!(ty, Type::Named(n) if n == name));
        reads(&Type::Named("Envelope".into()))
            || reads(&Type::Named("Notice".into()))
            || self.methods.iter().any(|m| reads(&m.output))
    }

    /// A borrowed sequence view and an input array need different representations.
    #[must_use]
    pub fn contains_sequence(&self, ty: &Type) -> bool {
        contains(&self.types, ty, |t| matches!(t, Type::DefaultEmpty(_) | Type::Sequence(_)))
    }

    #[must_use]
    pub fn contains_owner(&self, ty: &Type) -> bool {
        contains(&self.types, ty, |t| matches!(t, Type::Owned(_)))
    }

    #[must_use]
    pub fn transfers(&self, ty: &Type) -> bool {
        contains(&self.types, ty, |t| matches!(t, Type::Transfer(_)))
    }

    /// A child can still need the receiver's callbacks when the application
    /// no longer holds the receiver itself. Keep them until the child retires.
    #[must_use]
    pub fn retains_receiver(&self, method: &Method) -> bool {
        self.owners.get(method.receiver).is_some_and(|owner| !owner.subscriptions.is_empty())
            && (method.immediate() || self.contains_owner(&method.output))
    }

    pub fn browser_members<'a>(&'a self, kind: &'a str) -> impl Iterator<Item = &'a Method> {
        self.members(kind).filter(|m| m.requires.is_none_or(api::Requirement::browser))
    }

    pub fn members<'a>(&'a self, kind: &'a str) -> impl Iterator<Item = &'a Method> {
        self.methods.iter().filter(move |m| m.receiver == kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ownership_cannot_transfer_before_an_async_operation_is_accepted() {
        let mut method = api::Method {
            name: "release",
            member: None,
            detached: false,
            opcode: 1,
            receiver: "Resource",
            input: mln_rpc::schema::Type::Unit,
            output: mln_rpc::schema::Type::Unit,
            positional: false,
            json_payload: false,
            payload: None,
            reply_payload: None,
            docs: "",
            requires: None,
            errors: &[],
            execution: Execution::Operation,
            consumes: Some(Consumption::OnDecode),
            immediate: None,
            native: None,
        };
        let mut types = source::Types::default();
        assert!(operation(&method, &mut types).is_err());
        method.consumes = Some(Consumption::ReleaseOnAcceptance);
        assert!(operation(&method, &mut types).unwrap().release());
        method.immediate = Some("Other");
        assert!(operation(&method, &mut types).is_err());
    }

    #[test]
    fn compatibility_follows_the_contract_independently_of_documentation() {
        let mut schema = compile().unwrap();
        let id = schema.compatibility_id().unwrap();
        assert!(schema.member_doc("FramePacing", "pacer").is_some());
        schema.docs.clear();
        schema.methods[0].docs.clear();
        assert_eq!(schema.compatibility_id().unwrap(), id);
        schema.methods[0].opcode += 1;
        if schema.transport.epoch == 0 {
            assert_ne!(schema.compatibility_id().unwrap(), id);
        }
    }

    #[test]
    fn optional_buffers_remain_distinct_from_sequences_of_numbers() {
        let mut types = source::Types::default();
        assert_eq!(types.resolve(Option::<Vec<u8>>::TYPE).unwrap(), Type::Optional(Box::new(Type::Bytes)));
        assert_eq!(types.resolve(Vec::<u32>::TYPE).unwrap(), Type::Sequence(Box::new(Type::U32)));
    }

    #[test]
    fn frame_ownership_is_part_of_the_value_even_in_a_collection() {
        let mut types = source::Types::default();
        types.resolve(Vec::<api::render::FrameLease>::TYPE).unwrap();
        let Shape::Fields(fields) = &types.types["FrameLease"] else { panic!() };
        assert!(fields.contains(&("handle".into(), Type::Owned("AcquiredFrame".into()))));
    }
}
