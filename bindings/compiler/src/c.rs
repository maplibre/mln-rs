//! C client type and codec names.
use heck::ToSnakeCase;

use super::{Schema, Type};
impl Schema {
    #[must_use]
    pub fn c_type(&self, ty: &Type, read: bool) -> String {
        match ty {
            Type::DefaultEmpty(_) | Type::Sequence(_) if read => "mln_wire_sequence".into(),
            _ if read && self.contains_sequence(ty) => format!("mln_view_{}", ty.symbol().to_snake_case()),
            Type::I32 => "int32_t".into(),
            Type::I64 => "int64_t".into(),
            Type::Platform(_) | Type::U32 => "uint32_t".into(),
            Type::U64 | Type::Handle(_) | Type::Transfer(_) | Type::Owned(_) => "uint64_t".into(),
            Type::Bool => "bool".into(),
            Type::F32 => "float".into(),
            Type::F64 => "double".into(),
            Type::Json | Type::DefaultText | Type::String | Type::Bytes => "mln_buffer_view".into(),
            Type::JsonInput => "mln_json_value".into(),
            _ => format!("mln_msg_{}", ty.symbol().to_snake_case()),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    Write,
    Read,
    Discard,
}

impl Codec {
    #[must_use]
    pub fn name(self, schema: &Schema, ty: &Type) -> String {
        let suffix = match (ty, self) {
            (Type::Owned(_), Self::Discard) => "owned".into(),
            (Type::Bytes, _) => "string".into(),
            (Type::Platform(_) | Type::U32 | Type::Bool, Self::Write) => "u64".into(),
            (Type::I32, Self::Write) => "i64".into(),
            _ => ty.symbol().to_snake_case(),
        };
        let action = match self {
            Self::Write => "write",
            Self::Discard if schema.contains_owner(ty) => "discard",
            _ => "read",
        };
        format!("mln_wire_{action}_{suffix}")
    }
}
