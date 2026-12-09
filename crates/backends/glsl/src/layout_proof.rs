use mln_gfx::shaders::bindings::{BufferBinding, TextureSlot};

use super::DescriptorSetType::{DrawableImage, DrawableUniform, Global, Layer};
use super::*;

fn any_buffer() -> BufferBinding {
    let id = BufferBinding::new(kani::any());
    kani::assume(id.is_some());
    id.unwrap_or(VERTEX_DRAW_ID.into())
}

fn any_slot() -> TextureSlot {
    let slot = TextureSlot::try_from(kani::any::<u32>());
    kani::assume(slot.is_ok());
    slot.unwrap_or_default()
}

/// Each binding a buffer or texture has in a set names it in that set.
#[kani::proof]
fn each_binding_names_its_buffer_or_texture() {
    let id = any_buffer();
    let bindings = [
        (Global, global_uniform_binding(id)),
        (Layer, layer_storage_binding(id)),
        (Layer, layer_uniform_binding(id)),
        (DrawableUniform, drawable_uniform_binding(id)),
        (DrawableUniform, drawable_vertex_binding(id)),
    ];
    for (set, binding) in bindings {
        if let Some(binding) = binding {
            assert!(resource(set.set_index(), binding) == Some((set, Resource::Buffer(id))));
        }
    }
    let slot = any_slot();
    let image = DrawableImage.set_index();
    assert!(resource(image, image_texture_binding(slot)) == Some((DrawableImage, Resource::Texture(slot))));
    assert!(resource(image, image_sampler_binding(slot)) == Some((DrawableImage, Resource::Sampler(slot))));
}

/// Any set and binding that `resource` names something for is that set's
/// binding of it: `resource` names nothing past the bindings the sets have.
#[kani::proof]
fn every_named_binding_is_the_binding_of_what_it_names() {
    let (set, binding): (u32, u32) = kani::any();
    let Some((set_type, named)) = resource(set, binding) else { return };
    assert!(set_type.set_index() == set);
    let binding = Some(binding);
    let is_its_binding = match (set_type, named) {
        (Global, Resource::Buffer(id)) => global_uniform_binding(id) == binding,
        (Layer, Resource::Buffer(id)) => layer_storage_binding(id) == binding || layer_uniform_binding(id) == binding,
        (DrawableUniform, Resource::Buffer(id)) => {
            drawable_uniform_binding(id) == binding || drawable_vertex_binding(id) == binding
        }
        (DrawableImage, Resource::Texture(slot)) => Some(image_texture_binding(slot)) == binding,
        (DrawableImage, Resource::Sampler(slot)) => Some(image_sampler_binding(slot)) == binding,
        _ => false,
    };
    assert!(is_its_binding);
}

/// Every binding of a set's buffers, and of the image set's textures and
/// samplers, names something in that set: a set has no gaps.
#[kani::proof]
fn every_binding_of_a_set_names_something() {
    let (set, binding): (usize, u32) = kani::any();
    kani::assume(set < DescriptorSetType::COUNT);
    let set_type = DescriptorSetType::ALL[set];
    let bindings = match set_type {
        DrawableImage => IMAGE_SAMPLER_START + IMAGE_TEXTURE_COUNT,
        _ => set_type.buffer_shape().len(),
    };
    kani::assume((binding as usize) < bindings);
    assert!(resource(set_type.set_index(), binding).is_some_and(|(named_set, _)| named_set == set_type));
}
