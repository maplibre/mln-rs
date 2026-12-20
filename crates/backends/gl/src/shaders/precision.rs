// The precision that GL ES reads each block member, attribute and sampler
// at, as the program's GL ES declarations say (`GlslEsDeclarations`): what
// they don't name is `highp`, but a pad, which no shader reads, is `lowp`,
// and a sampler has GL ES's default, `lowp`.

use mln_gfx::shaders::block::{Block, Member};
use mln_gfx::shaders::program::{Attribute, ProgramTexture};
use mln_gfx::shaders::source::GlslEsDeclarations;
use mln_gfx::shaders::source::Precision::{self, High, Low};

/// Whether `member` is a pad, which fills a gap in its block.
pub(crate) fn is_pad(member: &Member) -> bool {
    member.name.starts_with("pad")
}

/// The precision of `member` of `block`, of a program of `declarations`.
pub(crate) fn member(declarations: &GlslEsDeclarations, block: &Block, member: &Member) -> Precision {
    if is_pad(member) {
        return Low;
    }
    declarations.member_precision(block, member).unwrap_or(High)
}

/// The precision of `attribute`, of a program of `declarations`.
pub(crate) fn attribute(declarations: &GlslEsDeclarations, attribute: &Attribute) -> Precision {
    declarations.attribute_precision(&attribute.name).unwrap_or(High)
}

/// The precision of the sampler of `texture`, of a program of
/// `declarations`, where it isn't GL ES's default.
pub(crate) fn sampler(declarations: &GlslEsDeclarations, texture: &ProgramTexture) -> Option<Precision> {
    declarations.is_highp_sampler(&texture.name).then_some(High)
}

#[cfg(test)]
mod tests {
    use mln_builtins::shaders::every_program;
    use mln_gfx::shaders::program::{PAINT_PARAMS, ProgramBuffer};

    /// Every member, attribute and texture a program's declarations name is
    /// one of the program's, so that none of them goes stale.
    #[test]
    fn the_declarations_name_what_their_programs_have() {
        for program in every_program() {
            let Some(source) = program.sources.glsl_es.as_deref() else {
                continue;
            };
            let declarations = &source.declarations;
            let blocks: Vec<_> =
                std::iter::once(&PAINT_PARAMS).chain(program.buffers.iter()).filter_map(ProgramBuffer::block).collect();
            for (block, _, names) in declarations.members.iter() {
                assert!(blocks.contains(&block.as_ref()), "{}: {} is none of its blocks", program.name, block.name);
                for name in names.iter() {
                    assert!(block.members.iter().any(|member| member.name == *name), "{}::{name}", block.name);
                }
            }
            for (_, names) in declarations.attributes.iter() {
                for name in names.iter() {
                    assert!(
                        program.locations().any(|(_, _, attribute)| attribute.name == *name),
                        "{}: {name}",
                        program.name
                    );
                }
            }
            for name in declarations.highp_samplers.iter() {
                assert!(program.textures.iter().any(|texture| texture.name == *name), "{}: {name}", program.name);
            }
        }
    }
}
