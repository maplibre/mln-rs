//! Memory-isolated Plugin ABI adapter for [`mln_plugin::ProjectionPlugin`].

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use mln_plugin::{CrsPoint, Error, LatLng, ProjectionPlugin, Result};
use mln_plugin_abi::{GuestOp, HostOp, pod};

use crate::convert::{abi_err, projection_desc_to_json};
use crate::transport::{GuestRegistration, GuestReply, HostClient};

struct ProjReg<P: ProjectionPlugin> {
    plugin: P,
}

impl<P: ProjectionPlugin> GuestRegistration for ProjReg<P> {
    fn invoke(
        &self,
        _host: HostClient,
        op: GuestOp,
        _handle: u64,
        _request: &[u8],
        payload: &[u8],
    ) -> Result<GuestReply> {
        match op {
            GuestOp::ProjectionForward => {
                let in_pairs = pod::decode_f64_pairs(payload).map_err(abi_err)?;
                let coords: Vec<LatLng> = in_pairs.into_iter().map(|[lat, lng]| LatLng::new(lat, lng)).collect();
                let mut out = vec![CrsPoint::INVALID; coords.len()];
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    self.plugin.forward_batch(&coords, &mut out);
                }));
                if outcome.is_err() {
                    out.fill(CrsPoint::INVALID);
                }
                let out_pairs: Vec<[f64; 2]> = out.into_iter().map(|pt| [pt.x, pt.y]).collect();
                Ok(GuestReply::payload(pod::encode_f64_pairs(&out_pairs)))
            }
            GuestOp::ProjectionInverse => {
                let in_pairs = pod::decode_f64_pairs(payload).map_err(abi_err)?;
                let points: Vec<CrsPoint> = in_pairs.into_iter().map(|[x, y]| CrsPoint::new(x, y)).collect();
                let mut out = vec![LatLng::INVALID; points.len()];
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    self.plugin.inverse_batch(&points, &mut out);
                }));
                if outcome.is_err() {
                    out.fill(LatLng::INVALID);
                }
                let out_pairs: Vec<[f64; 2]> = out.into_iter().map(|ll| [ll.latitude, ll.longitude]).collect();
                Ok(GuestReply::payload(pod::encode_f64_pairs(&out_pairs)))
            }
            _ => Err(Error::unsupported("unsupported guest opcode for ProjectionPlugin")),
        }
    }
}

pub(crate) fn register_projection<P: ProjectionPlugin>(host: HostClient, plugin: P) -> Result<()> {
    let desc = projection_desc_to_json(&plugin.desc());
    let desc_json = mln_plugin_abi::encode_json(&desc).map_err(abi_err)?;
    host.register(HostOp::RegisterProjection, &desc_json, Arc::new(ProjReg { plugin }))?;
    Ok(())
}
