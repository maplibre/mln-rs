use mln_style::property::stage::{PropertySet, Stage, Unevaluated};

#[derive(Clone, Debug, Default, PartialEq, PropertySet)]
#[property_set(layout)]
pub struct Layout<S: Stage = Unevaluated> {
    #[property(data_driven, default = Vec::new())]
    pub groups: S::Unevaluated<Vec<String>>,
}

fn main() {}
