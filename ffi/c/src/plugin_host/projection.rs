//! Custom planar CRS projection registration and coordinate conversion
//! (`HOST_OP_REGISTER_PROJECTION`, `GUEST_OP_PROJECTION_FORWARD`,
//! `GUEST_OP_PROJECTION_INVERSE`).

use std::sync::Arc;

use mln_plugin_abi::json::{DistanceMetricJson, ProjectionDescJson};
use mln_plugin_abi::{GuestOp, decode_descriptor};
use mln_style::crs::{Crs, CrsBounds, CrsConverter, CrsLatLng, CrsPoint, DistanceMetric, TileMatrixSet};
#[cfg(not(target_family = "wasm"))]
use mln_style::expression::functions::RegisterError;

use crate::error::Error;
use crate::plugin_host::{
    GuestTarget, HandleOwner, HostReply, ScratchBuf, abi_error, next_handle, parse_registration_target,
    with_registration,
};
use crate::process_exit;

struct PluginProjectionConverter {
    registration_id: u64,
    target: Arc<GuestTarget>,
}

impl PluginProjectionConverter {
    #[inline(never)]
    fn invoke_pairs(
        &self,
        op: GuestOp,
        len: usize,
        encode: &mut dyn FnMut(&mut Vec<u8>),
        decode: &mut dyn FnMut(usize, Option<(f64, f64)>),
    ) -> bool {
        if len == 0 || process_exit::exiting() {
            return false;
        }
        let mut payload = ScratchBuf::take();
        let buf = payload.vec_mut();
        buf.reserve(len * 16);
        encode(buf);
        self.target
            .invoke_isolated_with(op, self.registration_id, &[], &payload, |_, reply_payload| {
                let (chunks, rem) = reply_payload.as_chunks::<16>();
                if !rem.is_empty() {
                    return Err(crate::error::c_err!(InvalidArgument, "invalid projection payload stride"));
                }
                for i in 0..len {
                    let pair = chunks.get(i).map(|c| {
                        let a = f64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]);
                        let b = f64::from_le_bytes([c[8], c[9], c[10], c[11], c[12], c[13], c[14], c[15]]);
                        (a, b)
                    });
                    decode(i, pair);
                }
                Ok(())
            })
            .is_ok()
    }
}

impl CrsConverter for PluginProjectionConverter {
    fn forward(&self, coords: &[CrsLatLng], out: &mut [CrsPoint]) {
        let len = coords.len().min(out.len());
        if len == 0 {
            return;
        }
        let ok = self.invoke_pairs(
            GuestOp::ProjectionForward,
            len,
            &mut |buf| {
                for c in &coords[..len] {
                    buf.extend_from_slice(&c.latitude.to_le_bytes());
                    buf.extend_from_slice(&c.longitude.to_le_bytes());
                }
            },
            &mut |i, pair| out[i] = pair.map_or(CrsPoint::INVALID, |(x, y)| CrsPoint::new(x, y)),
        );
        if !ok {
            out[..len].fill(CrsPoint::INVALID);
        }
    }

    fn inverse(&self, points: &[CrsPoint], out: &mut [CrsLatLng]) {
        let len = points.len().min(out.len());
        if len == 0 {
            return;
        }
        let ok = self.invoke_pairs(
            GuestOp::ProjectionInverse,
            len,
            &mut |buf| {
                for p in &points[..len] {
                    buf.extend_from_slice(&p.x.to_le_bytes());
                    buf.extend_from_slice(&p.y.to_le_bytes());
                }
            },
            &mut |i, pair| out[i] = pair.map_or(CrsLatLng::INVALID, |(lat, lng)| CrsLatLng::new(lat, lng)),
        );
        if !ok {
            out[..len].fill(CrsLatLng::INVALID);
        }
    }
}

#[cfg(not(target_family = "wasm"))]
fn map_register_error(err: RegisterError) -> Error {
    match err {
        RegisterError::Duplicate(name) => {
            crate::error::c_fmt!(AlreadyExists, "projection '{name}' is already registered")
        }
        other => crate::error::c_fmt!(InvalidArgument, "{other}"),
    }
}

#[cfg(target_family = "wasm")]
use crate::registry::map_register_error;

fn ensure_projection_available(
    builder: &mln_engine::RegistryBuilder,
    staged: &crate::plugin_host::StagedLoad,
    name: &str,
) -> Result<(), Error> {
    if builder.has_projection(name) || staged.has_projection(name) {
        return Err(crate::error::c_fmt!(AlreadyExists, "projection '{name}' is already registered"));
    }
    Ok(())
}

#[inline(never)]
pub(crate) fn register_projection(
    owner: HandleOwner,
    req: &[u8],
    payload: &[u8],
    out: &mut HostReply,
) -> Result<(), Error> {
    let desc: ProjectionDescJson = decode_descriptor(req).map_err(abi_error)?;
    let registration_id = next_handle();
    let target = parse_registration_target(owner, payload, registration_id, true)?;

    let tile_matrix_set = TileMatrixSet::new(
        CrsPoint::new(desc.tile_matrix_set.origin.x, desc.tile_matrix_set.origin.y),
        desc.tile_matrix_set.extent_at_zoom0,
    );
    let valid_bounds = match desc.valid_bounds {
        Some(b) => CrsBounds::new(CrsPoint::new(b.min.x, b.min.y), CrsPoint::new(b.max.x, b.max.y)),
        None => tile_matrix_set.full_bounds(),
    };
    let distance_metric = match desc.distance_metric {
        DistanceMetricJson::Spherical { radius_m } => DistanceMetric::Spherical { radius_m },
        DistanceMetricJson::Planar => DistanceMetric::Planar,
    };

    let crs = Crs {
        name: desc.name,
        converter: Box::new(PluginProjectionConverter { registration_id, target: Arc::clone(&target) }),
        tile_matrix_set,
        valid_bounds,
        latitude_range: desc.latitude_range,
        meters_per_unit: desc.meters_per_unit,
        wraps: desc.wraps,
        distance_metric,
    };
    crs.validate().map_err(map_register_error)?;

    with_registration(|builder, staged| ensure_projection_available(builder, staged, &crs.name))?;

    out.set_u64_pod(registration_id);
    out.set_on_commit(move || {
        with_registration(|builder, staged| {
            ensure_projection_available(builder, staged, &crs.name)?;
            target.accept();
            staged.stage_projection(crs, target);
            Ok(())
        })
    });
    Ok(())
}
