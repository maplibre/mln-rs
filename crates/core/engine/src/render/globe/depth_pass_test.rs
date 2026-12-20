use std::collections::BTreeMap;

use mln_gfx::color_mode::ColorMode;
use mln_gfx::cull_face_mode::CullFaceMode;
use mln_gfx::projection_variant::ProjectionVariant;
use mln_style::tile_id::CanonicalTileID;

use super::{GlobeGroundMeshes, MAX_MESHES, MeshKey, evict_meshes};
use crate::draw::objects::{Mesh, Textures};
use crate::draw::vertex_attribute::Uniforms;
use crate::shaders::programs;
use crate::tests::with_context;

fn key(index: usize) -> MeshKey {
    (index as u8, false, false)
}

#[test]
fn eviction_keeps_the_frames_meshes_and_those_drawn_most_recently() {
    // (each mesh's last frame, the frame, the meshes kept by index)
    let over = MAX_MESHES + 4;
    let cases: [(Vec<u64>, u64, Vec<usize>); 3] = [
        ((1..=10).collect(), 10, (0..10).collect()),
        ((1..=over as u64).collect(), over as u64, (4..over).collect()),
        (vec![5; over], 5, (0..over).collect()),
    ];
    for (last_drawn, frame, kept) in cases {
        let mut meshes: BTreeMap<MeshKey, u64> =
            last_drawn.iter().enumerate().map(|(index, &last)| (key(index), last)).collect();
        evict_meshes(&mut meshes, frame, |&last| last);
        let expected: Vec<MeshKey> = kept.into_iter().map(key).collect();
        assert_eq!(meshes.into_keys().collect::<Vec<_>>(), expected, "last drawn {last_drawn:?}, frame {frame}");
    }
}

#[test]
fn depth_and_shadow_meshes_share_one_cached_geometry_entry() {
    with_context(|_gpu, context| {
        let mut cache = GlobeGroundMeshes::default();
        let depth_shader = context.shader_key(&programs::GLOBE_DEPTH, Uniforms::default(), ProjectionVariant::Globe);
        let shadow_shader = context.shader_key(&programs::CLIPPING_MASK, Uniforms::default(), ProjectionVariant::Globe);
        let tile = CanonicalTileID::new(2, 1, 1);

        cache.begin_frame(true);
        let depth_seq = cache.depth_mesh(context, &depth_shader, &tile).seq();
        let shadow_seq = cache
            .shadow_mesh(context, &tile, |ctx, geometry| {
                Mesh::new(
                    ctx,
                    shadow_shader.clone(),
                    ColorMode::disabled(),
                    CullFaceMode::back_ccw(),
                    geometry,
                    Textures::default(),
                )
            })
            .seq();
        cache.finish_frame();

        assert_ne!(depth_seq, shadow_seq);
        assert_eq!(cache.entries.len(), 1);

        // Clearing shadow meshes keeps the shared geometry and depth mesh alive.
        cache.clear_shadow();
        cache.begin_frame(true);
        assert_eq!(cache.depth_mesh(context, &depth_shader, &tile).seq(), depth_seq);
        cache.finish_frame();
        assert_eq!(cache.entries.len(), 1);

        // Clearing both depth and shadow drops the entry on finish_frame.
        cache.clear_depth();
        cache.clear_shadow();
        cache.finish_frame();
        assert!(cache.entries.is_empty());
    });
}
