//! Custom planar CRS projection registration and coordinate conversion
//! (`HOST_OP_REGISTER_PROJECTION`, `GUEST_OP_PROJECTION_FORWARD`,
//! `GUEST_OP_PROJECTION_INVERSE`).

use std::sync::Arc;

use mln_plugin_abi::json::{DistanceMetricJson, ProjectionDescJson};
use mln_plugin_abi::{GuestOp, decode_json, pod};
use mln_style::crs::{Crs, CrsBounds, CrsConverter, CrsLatLng, CrsPoint, DistanceMetric, TileMatrixSet};
use mln_style::error::ErrorKind;
use mln_style::expression::functions::RegisterError;

use crate::error::Error;
use crate::plugin_host::{
    GuestTarget, HostReply, abi_error, next_handle, parse_registration_target, with_registration,
};
use crate::process_exit;

struct PluginProjectionConverter {
    registration_id: u64,
    target: Arc<GuestTarget>,
}

impl CrsConverter for PluginProjectionConverter {
    fn forward(&self, coords: &[CrsLatLng], out: &mut [CrsPoint]) {
        let len = coords.len().min(out.len());
        if len == 0 {
            return;
        }
        if process_exit::exiting() {
            out[..len].fill(CrsPoint::INVALID);
            return;
        }
        let pairs: Vec<[f64; 2]> = coords[..len].iter().map(|c| [c.latitude, c.longitude]).collect();
        let payload = pod::encode_f64_pairs(&pairs);
        let Ok(reply) = self.target.invoke(GuestOp::ProjectionForward, self.registration_id, &[], &payload) else {
            out[..len].fill(CrsPoint::INVALID);
            return;
        };
        let Ok(decoded) = pod::decode_f64_pairs(&reply.payload) else {
            out[..len].fill(CrsPoint::INVALID);
            return;
        };
        for (i, dst) in out[..len].iter_mut().enumerate() {
            *dst = match decoded.get(i) {
                Some(&[x, y]) => CrsPoint::new(x, y),
                None => CrsPoint::INVALID,
            };
        }
    }

    fn inverse(&self, points: &[CrsPoint], out: &mut [CrsLatLng]) {
        let len = points.len().min(out.len());
        if len == 0 {
            return;
        }
        if process_exit::exiting() {
            out[..len].fill(CrsLatLng::INVALID);
            return;
        }
        let pairs: Vec<[f64; 2]> = points[..len].iter().map(|p| [p.x, p.y]).collect();
        let payload = pod::encode_f64_pairs(&pairs);
        let Ok(reply) = self.target.invoke(GuestOp::ProjectionInverse, self.registration_id, &[], &payload) else {
            out[..len].fill(CrsLatLng::INVALID);
            return;
        };
        let Ok(decoded) = pod::decode_f64_pairs(&reply.payload) else {
            out[..len].fill(CrsLatLng::INVALID);
            return;
        };
        for (i, dst) in out[..len].iter_mut().enumerate() {
            *dst = match decoded.get(i) {
                Some(&[lat, lng]) => CrsLatLng::new(lat, lng),
                None => CrsLatLng::INVALID,
            };
        }
    }
}

fn map_register_error(err: RegisterError) -> Error {
    match err {
        RegisterError::Duplicate(name) => {
            Error::new(ErrorKind::AlreadyExists, format!("projection '{name}' is already registered"))
        }
        other => Error::invalid_argument(other.to_string()),
    }
}

pub(crate) fn register_projection(req: &[u8], payload: &[u8]) -> Result<HostReply, Error> {
    let desc: ProjectionDescJson = decode_json(req).map_err(abi_error)?;
    let registration_id = next_handle();
    let target = parse_registration_target(payload, registration_id, true)?;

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

    with_registration(|builder, keep_alive| {
        builder.add_projection(crs).map_err(map_register_error)?;
        target.accept();
        keep_alive.push(target);
        Ok(HostReply::reply(pod::encode_u64(registration_id).to_vec()))
    })
}
