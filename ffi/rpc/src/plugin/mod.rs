//! Registration, calls and callbacks between the runtime and standalone plugins.

pub mod descriptor;
pub mod opcodes;
pub mod pod;
pub mod raw;
pub mod render;
pub mod wire;

pub use opcodes::{GuestOp, HostOp, guest, host};

/// Plugin ABI epoch (`MLN_PLUGIN_ABI_VERSION` in `maplibre_plugin_abi.h`).
/// It stays at zero until we guarantee ABI compatibility across releases.
pub const ABI_VERSION: u32 = 0;

/// `MLN_PLUGIN_DEFAULT_SYMBOL` from `maplibre_plugin_abi.h`.
pub const DEFAULT_SYMBOL: &str = "mln_plugin_entry";

/// `MLN_PLUGIN_TILE_EXTENT` from `maplibre_plugin_abi.h`.
pub const TILE_EXTENT: i32 = 8192;

/// `MLN_PLUGIN_WASM_BUFFER_ALIGN` from `maplibre_plugin_abi.h`.
pub const WASM_BUFFER_ALIGN: usize = 8;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::descriptor::{LayerDesc, ProgramDesc};
    use crate::plugin::pod::*;
    use crate::plugin::wire::*;
    use crate::{AbiError, decode_wire, encode_wire};

    #[test]
    fn plugin_input_rejects_unexpected_message_and_payload_bytes() {
        assert!(HostOp::ProgramCreate.validate_receiver(1).is_err());
        assert!(HostOp::ResourcesQuadIndexes.validate_receiver(0).is_err());
        assert!(host::input::ResourcesQuadIndexes(&[1], &[]).is_err());
        assert!(host::input::ClockNowNs(&[0], &[]).is_err());
        assert!(host::input::ClockNowNs(&[], &[0]).is_err());
        assert!(guest::input::LayerDestroyInstance(&[0], &[]).is_err());
        assert!(guest::input::LayerDestroyInstance(&[], &[0]).is_err());
        assert!(guest::input::ProjectionForward(&[0], &[0; 16]).is_err());
        assert!(guest::input::ProjectionForward(&[], &[0; 16]).is_ok());
    }

    #[test]
    fn registration_rejects_incomplete_and_extended_descriptors() {
        let layer = LayerDesc { name: "test.lend-a".into(), ..LayerDesc::default() };
        let mut bytes = encode_wire(&layer).unwrap();
        assert_eq!(decode_wire::<LayerDesc>(&bytes).unwrap(), layer);
        assert!(decode_wire::<LayerDesc>(&bytes[..bytes.len() - 1]).is_err());
        bytes.push(0);
        assert!(decode_wire::<LayerDesc>(&bytes).is_err());
    }

    #[test]
    fn shader_packs_cross_as_binary() {
        let pack = vec![0, 255, 128, 192, 254, 1];
        let program = ProgramDesc { spirv: Some(pack.clone()), ..ProgramDesc::default() };
        let bytes = encode_wire(&program).unwrap();
        assert!(bytes.windows(pack.len()).any(|window| window == pack));
        assert_eq!(decode_wire::<ProgramDesc>(&bytes).unwrap(), program);
    }

    #[test]
    fn tile_streams_split_mixed_payloads_and_reject_invalid_lengths() {
        let mut payload = &[1, 2, 3, 4, 5, 6, 7][..];
        assert_eq!(GeometryStream::Vertices { count: 2, stride: 2 }.take(&mut payload).unwrap(), &[1, 2, 3, 4]);
        assert_eq!(GeometryStream::Metadata { length: 1 }.take(&mut payload).unwrap(), &[5]);
        assert!(GeometryStream::Indexes { count: 2 }.take(&mut payload).is_err());
        assert!(GeometryStream::Vertices { count: 1, stride: 0 }.take(&mut payload).is_err());
        assert!(GeometryStream::Vertices { count: u32::MAX, stride: u32::MAX }.take(&mut payload).is_err());
        assert_eq!(GeometryStream::Indexes { count: 1 }.take(&mut payload).unwrap(), &[6, 7]);
        assert_eq!(payload, b"");
    }

    #[test]
    fn evaluation_round_trips_and_rejects_unknown_blends() {
        use mln_plugin::{Alignment, Color, Evaluation, LayerBlend, OverlapMode, PlacementParams, RenderPasses, Vec2};
        let eval = Evaluation {
            passes: RenderPasses::ALL,
            solid_color: Some(Color::rgba(0.25, 0.5, 0.75, 1.0)),
            drapes_by_bearing: true,
            drapes_by_zoom: false,
            needs_repaint: true,
            repaint_after_ns: Some(16_666_667),
            reads_collision_shapes: true,
            blend: LayerBlend::PlusLighter,
            casts_shadow: true,
            placement: Some(PlacementParams {
                overlap: OverlapMode::Cooperative,
                translate_px: Vec2::new(3.5, -2.0),
                translate_anchor: Alignment::Viewport,
                box_scale: 1.25,
                ignore_placement: true,
                pitch_with_map: false,
                rotate_with_map: true,
            }),
        };
        let bytes = encode_wire(&eval).unwrap();
        assert_eq!(decode_wire::<Evaluation>(&bytes).unwrap(), eval);
        assert!(decode_wire::<Evaluation>(&bytes[..bytes.len() - 1]).is_err());
        assert!(decode_wire::<LayerBlend>(&[LayerBlend::PlusLighter as u8 + 1]).is_err());
    }

    #[test]
    fn unknown_passes_and_depth_steps_are_rejected_on_decode() {
        use mln_plugin::{RenderPasses, SubLayer};
        assert_eq!(decode_wire::<RenderPasses>(&[3]).unwrap(), RenderPasses::ALL);
        assert!(decode_wire::<RenderPasses>(&[4]).is_err());
        assert_eq!(decode_wire::<SubLayer>(&[2]).unwrap(), SubLayer::L2);
        assert!(decode_wire::<SubLayer>(&[3]).is_err());
    }

    #[test]
    fn gpu_loans_reject_bad_sizes_and_frame_flags() {
        let loan = LendParametersPod {
            after_gpu: 0,
            frame: LendFramePod::default(),
            stage: LendStagePod::BeforePasses(LendEncoderPod::Metal(MetalEncoderPod { command_buffer: 1 })),
        };
        let bytes = loan.to_bytes().unwrap();
        assert!(LendParametersPod::from_bytes(&bytes[1..]).is_err());
        let mut short = bytes;
        short[..4].copy_from_slice(&16_u32.to_le_bytes());
        assert!(LendParametersPod::from_bytes(&short).is_err());
        for flag in [216, 217] {
            let mut invalid = bytes;
            invalid[flag] = 2;
            assert!(LendParametersPod::from_bytes(&invalid).is_err());
        }
    }

    #[test]
    fn lend_parameters_pod_round_trips_all_backends() {
        let frame = LendFramePod {
            center_latitude: 37.7749,
            center_longitude: -122.4194,
            zoom: 12.5,
            bearing_deg: 45.0,
            pitch_deg: 60.0,
            projection_matrix: [[1.0, 0.0, 0.0, 0.0], [0.0, 2.0, 0.0, 0.0], [0.0, 0.0, 3.0, 0.0], [4.0, 5.0, 6.0, 1.0]],
            near_distance: 10.0,
            far_distance: 10000.0,
            far_depth: 0.99,
            width: 1920,
            height: 1080,
            clip_depth_zero_to_one: true,
            globe: false,
        };
        let vk_ctx = VulkanContextPod {
            instance: 0x1000,
            physical_device: 0x2000,
            device: 0x3000,
            graphics_queue: 0x4000,
            get_instance_proc_addr: 0x5000,
            get_device_proc_addr: 0x6000,
            graphics_queue_family_index: 2,
        };

        let cases = [
            LendParametersPod {
                after_gpu: 99,
                frame,
                stage: LendStagePod::BeforePasses(LendEncoderPod::Metal(MetalEncoderPod { command_buffer: 0xdead })),
            },
            LendParametersPod {
                after_gpu: 100,
                frame,
                stage: LendStagePod::BeforePasses(LendEncoderPod::Vulkan(VulkanEncoderPod {
                    context: vk_ctx,
                    command_buffer: 0xbeef,
                })),
            },
            LendParametersPod {
                after_gpu: 0,
                frame,
                stage: LendStagePod::BeforePasses(LendEncoderPod::OpenGl(OpenGlEncoderPod { web_context: 7 })),
            },
            LendParametersPod {
                after_gpu: 1,
                frame,
                stage: LendStagePod::BeforePasses(LendEncoderPod::WebGpu(WebGpuEncoderPod { device: 3, encoder: 4 })),
            },
            LendParametersPod {
                after_gpu: 2,
                frame,
                stage: LendStagePod::BeforePasses(LendEncoderPod::D3d12(D3d12EncoderPod {
                    device: 0xaa,
                    command_list: 0xbb,
                })),
            },
            LendParametersPod {
                after_gpu: 3,
                frame,
                stage: LendStagePod::Pass {
                    layer_depth: 0.75,
                    pass: LendPassPod::Metal(MetalPassPod {
                        encoder: 0x11,
                        command_buffer: 0x22,
                        color_format: 80,
                        depth_format: 252,
                        stencil_format: 252,
                        sample_count: 4,
                    }),
                },
            },
            LendParametersPod {
                after_gpu: 4,
                frame,
                stage: LendStagePod::Pass {
                    layer_depth: 0.5,
                    pass: LendPassPod::Vulkan(VulkanPassPod {
                        context: vk_ctx,
                        command_buffer: 0x33,
                        render_pass: 0x44,
                        subpass: 1,
                        sample_count: 4,
                        color_format: 44,
                        depth_stencil_format: 129,
                    }),
                },
            },
            LendParametersPod {
                after_gpu: 5,
                frame,
                stage: LendStagePod::Pass {
                    layer_depth: 0.25,
                    pass: LendPassPod::OpenGl(OpenGlPassPod { framebuffer: 9, web_context: 10, web_framebuffer: 11 }),
                },
            },
            LendParametersPod {
                after_gpu: 6,
                frame,
                stage: LendStagePod::Pass {
                    layer_depth: 0.125,
                    pass: LendPassPod::WebGpu(WebGpuPassPod {
                        device: 12,
                        encoder: 13,
                        sample_count: 1,
                        color_format: "bgra8unorm".to_owned(),
                        depth_stencil_format: "depth24plus-stencil8".to_owned(),
                    }),
                },
            },
            LendParametersPod {
                after_gpu: 7,
                frame,
                stage: LendStagePod::Pass {
                    layer_depth: 0.9,
                    pass: LendPassPod::D3d12(D3d12PassPod {
                        device: 0x55,
                        command_list: 0x66,
                        render_target_view: 0x77,
                        depth_stencil_view: 0x88,
                        color_format: 87,
                        depth_stencil_format: 45,
                        sample_count: 4,
                    }),
                },
            },
        ];

        for case in cases {
            let bytes = case.to_bytes().unwrap();
            assert_eq!(bytes.len(), LendParametersPod::BYTE_SIZE);
            assert_eq!(LendParametersPod::from_bytes(&bytes).unwrap(), case);
        }
    }

    #[test]
    fn evaluation_requests_and_bulk_slices_round_trip() {
        let eval_req = LayerEvaluate { evaluate_cx: 10, evaluated: 20, time_point_ns: Some(-42) };
        assert_eq!(decode_wire::<LayerEvaluate>(&encode_wire(&eval_req).unwrap()).unwrap(), eval_req);

        let f64_pairs = [[37.5, -122.25], [f64::NAN, f64::NAN]];
        let decoded_f64 = decode_f64_pairs(&encode_f64_pairs(&f64_pairs)).unwrap();
        assert_eq!(decoded_f64[0], f64_pairs[0]);
        assert!(decoded_f64[1][0].is_nan() && decoded_f64[1][1].is_nan());

        let i16_pairs = [[-10, 8192], [0, 4096]];
        assert_eq!(decode_i16_pairs(&encode_i16_pairs(&i16_pairs)).unwrap(), i16_pairs);

        let u16s = [0u16, 1, 2, 65535];
        assert_eq!(decode_u16_slice(&encode_u16_slice(&u16s)).unwrap(), u16s);
    }

    #[test]
    fn wire_messages_round_trip() {
        let mesh = WireMeshDesc {
            program_handle: 42,
            projection_variant: WireProjectionVariant::Globe,
            extra_defines: vec!["FOO".to_owned()],
            paint_attributes_handle: Some(7),
            color_mode: WireColorMode::AlphaBlended,
            cull_face_mode: WireCullFaceMode {
                enabled: true,
                side: WireCullFaceSide::Back,
                winding: WireCullFaceWinding::Ccw,
            },
            draw_mode: WireDrawMode::Lines(2.5),
            vertex_bindings: vec![WireVertexBinding {
                buffer_handle: 9,
                stride: 16,
                first_vertex: 0,
                attributes: vec![WireVertexAttribute {
                    name: "a_pos".to_owned(),
                    format: WireAttributeFormat::Float2,
                    offset: 0,
                }],
            }],
            vertex_count: 100,
            instance_bindings: Vec::new(),
            indexes_handle: 10,
            ranges: vec![WireDrawRange {
                first_index: 0,
                index_count: 6,
                base_vertex: 0,
                first_instance: 0,
                instance_count: 1,
            }],
            texture_handles: vec![Some(11), None],
        };
        assert_eq!(decode_wire::<WireMeshDesc>(&encode_wire(&mesh).unwrap()).unwrap(), mesh);

        let expr_req = ExprEvalReq {
            overload_index: 1,
            args: vec![
                WireExprArg::Null,
                WireExprArg::Bool(true),
                WireExprArg::Number(3.25),
                WireExprArg::String("hi".to_owned()),
                WireExprArg::Color(WireColor { r: 1.0, g: 0.5, b: 0.0, a: 1.0 }),
                WireExprArg::ArrayJson("[1,2]".to_owned()),
                WireExprArg::ObjectJson(r#"{"a":1}"#.to_owned()),
            ],
            camera: Some(WireExprCamera {
                zoom: 5.0,
                center: crate::types::WireLatLng { latitude: 1.0, longitude: 2.0 },
                is_globe: true,
                ..WireExprCamera::default()
            }),
            tile: Some(WireCanonicalTileId { z: 4, x: 5, y: 6 }),
        };
        assert_eq!(decode_wire::<ExprEvalReq>(&encode_wire(&expr_req).unwrap()).unwrap(), expr_req);

        let expr_reply = ExprEvalReply::Ok(WireExprValue::Json("[1,2,3]".to_owned()));
        assert_eq!(decode_wire::<ExprEvalReply>(&encode_wire(&expr_reply).unwrap()).unwrap(), expr_reply);
    }

    #[test]
    fn borrowed_wire_codecs_match_owned_wire_encoding() {
        let owned = ExprEvalReq {
            overload_index: 2,
            args: vec![
                WireExprArg::Null,
                WireExprArg::Bool(true),
                WireExprArg::Number(42.5),
                WireExprArg::String("Market St".to_owned()),
                WireExprArg::Color(WireColor { r: 0.2, g: 0.4, b: 0.6, a: 0.8 }),
                WireExprArg::ArrayJson("[1,2]".to_owned()),
                WireExprArg::ObjectJson(r#"{"k":1}"#.to_owned()),
            ],
            camera: Some(WireExprCamera { zoom: 14.0, is_globe: false, ..WireExprCamera::default() }),
            tile: Some(WireCanonicalTileId { z: 14, x: 2621, y: 6332 }),
        };
        let expected = encode_wire(&owned).unwrap();
        let mut streamed = Vec::new();
        encode_expr_eval_req_into(
            &mut streamed,
            owned.overload_index,
            owned.args.len(),
            |w| -> Result<(), ()> {
                WireExprArgRef::Null.write(w);
                WireExprArgRef::Bool(true).write(w);
                WireExprArgRef::Number(42.5).write(w);
                WireExprArgRef::String("Market St").write(w);
                WireExprArgRef::Color(WireColor { r: 0.2, g: 0.4, b: 0.6, a: 0.8 }).write(w);
                WireExprArgRef::ArrayJson("[1,2]").write(w);
                WireExprArgRef::ObjectJson(r#"{"k":1}"#).write(w);
                Ok(())
            },
            owned.camera,
            owned.tile,
        )
        .unwrap()
        .unwrap();
        assert_eq!(streamed, expected);

        decode_expr_eval_req_borrowed(&streamed, |meta, args| {
            assert_eq!(meta.overload_index, 2);
            assert_eq!(meta.camera, owned.camera);
            assert_eq!(meta.tile, owned.tile);
            assert_eq!(args.len(), 7);
            assert_eq!(args[3], WireExprArgRef::String("Market St"));
            assert_eq!(args[5], WireExprArgRef::ArrayJson("[1,2]"));
            assert_eq!(args[6], WireExprArgRef::ObjectJson(r#"{"k":1}"#));
        })
        .unwrap();

        let set_block = DrawsSetBlockReq { target_handle: Some(7), program_handle: 9, buffer_name: "props".to_owned() };
        let mut block_buf = Vec::new();
        encode_draws_set_block_req_into(&mut block_buf, Some(7), 9, "props").unwrap();
        assert_eq!(block_buf, encode_wire(&set_block).unwrap());
        assert_eq!(decode_draws_set_block_req_borrowed(&block_buf).unwrap(), (Some(7), 9, "props"));

        let push = DrawsPushReq {
            target_handle: None,
            mesh_handle: 11,
            tile: None,
            options: mln_plugin::DrawOptions {
                order: 2,
                opaque: false,
                depth: mln_plugin::DepthMode::Layer { sub_layer: mln_plugin::SubLayer::L1, write: true },
                clip: true,
            },
            block_lengths: vec![4, 2],
        };
        let mut push_buf = Vec::new();
        encode_draws_push_req_into(&mut push_buf, None, 11, None, push.options, &[b"abcd", b"ef"]).unwrap();
        assert_eq!(push_buf, encode_wire(&push).unwrap());
        decode_draws_push_borrowed(&push_buf, b"abcdef", |target, mesh, tile, opts, slices| {
            assert_eq!(target, None);
            assert_eq!(mesh, 11);
            assert_eq!(tile, None);
            assert_eq!(opts, push.options);
            assert_eq!(slices, &[&b"abcd"[..], &b"ef"[..]]);
        })
        .unwrap();
    }

    #[test]
    fn ground_frames_pod_round_trip_and_validation() {
        let frames = [Some([1.25f32, -0.5, 0.5, -1.25]), None, Some([0.0, 2.0, -2.0, 0.0])];
        let encoded = encode_ground_frames(&frames);
        assert_eq!(encoded.len(), 48);
        assert_eq!(decode_ground_frames(&encoded).unwrap(), frames);

        // Non-finite inputs encode as None.
        let overflowed = encode_ground_frames(&[Some([f32::INFINITY, 0.0, 0.0, -1.0])]);
        assert_eq!(decode_ground_frames(&overflowed).unwrap(), vec![None]);

        // Bad stride and partially non-finite payloads are rejected.
        assert!(matches!(decode_ground_frames(&[0u8; 12]), Err(AbiError::InvalidPayloadStride { stride: 16, .. })));
        let mut partial = [0u8; 16];
        partial[0..4].copy_from_slice(&f32::NAN.to_le_bytes());
        partial[4..8].copy_from_slice(&1.0f32.to_le_bytes());
        assert!(matches!(decode_ground_frames(&partial), Err(AbiError::InvalidValue(_))));
    }

    #[cfg(not(any(target_os = "android", target_os = "ios", target_env = "ohos", target_family = "wasm")))]
    #[test]
    fn c_header_opcodes_and_constants_match_rust_definitions() {
        let manifest_dir = std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR");
        let header_path = std::path::Path::new(&manifest_dir).join("../c/include/maplibre_plugin_abi.h");
        let header = std::fs::read_to_string(&header_path).expect("read maplibre_plugin_abi.h");

        let parse_define_u32 = |name: &str| -> u32 {
            let prefix = format!("#define {name} ");
            let line = header
                .lines()
                .find(|line| line.trim_start().starts_with(&prefix))
                .unwrap_or_else(|| panic!("missing #define {name} in maplibre_plugin_abi.h"));
            let token = line
                .trim_start()
                .strip_prefix(&prefix)
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap()
                .trim_end_matches('u');
            token.parse().unwrap_or_else(|e| panic!("failed to parse {name}={token:?}: {e}"))
        };

        assert_eq!(parse_define_u32("MLN_PLUGIN_ABI_VERSION"), ABI_VERSION);
        assert_eq!(parse_define_u32("MLN_PLUGIN_TILE_EXTENT"), TILE_EXTENT as u32);
        assert_eq!(parse_define_u32("MLN_PLUGIN_WASM_BUFFER_ALIGN"), WASM_BUFFER_ALIGN as u32);

        let header = std::fs::read_to_string(header_path.with_file_name("maplibre_plugin_ops.h")).unwrap();
        let parse_hex = |val: &str| -> u32 {
            let trimmed = val.trim().trim_end_matches(',').trim_end_matches('u');
            let hex = trimmed.strip_prefix("0x").or_else(|| trimmed.strip_prefix("0X")).unwrap_or(trimmed);
            u32::from_str_radix(hex, 16).unwrap_or_else(|e| panic!("failed to parse hex {val:?}: {e}"))
        };

        let declarations = |prefix: &str| {
            let mut entries: Vec<_> = header
                .lines()
                .filter_map(|line| {
                    let (name, value) = line.trim().strip_prefix(prefix)?.split_once('=')?;
                    Some((parse_hex(value), name.trim().replace('_', "")))
                })
                .collect();
            entries.sort_unstable();
            entries
        };
        let mut hosts: Vec<_> =
            HostOp::ALL.iter().map(|op| (op.as_u32(), format!("{op:?}").to_ascii_uppercase())).collect();
        let mut guests: Vec<_> =
            GuestOp::ALL.iter().map(|op| (op.as_u32(), format!("{op:?}").to_ascii_uppercase())).collect();
        hosts.sort_unstable();
        guests.sort_unstable();
        assert_eq!(declarations("MLN_PLUGIN_HOST_OP_"), hosts);
        assert_eq!(declarations("MLN_PLUGIN_GUEST_OP_"), guests);
    }
}
