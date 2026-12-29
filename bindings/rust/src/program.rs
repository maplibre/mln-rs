//! Memory-isolated Plugin ABI [`ProgramHandle`] implementation.

use core::any::Any;
use std::sync::Arc;

use mln_plugin::backend::ProgramHandle;
use mln_plugin::{Program, ProgramDesc, Result};
use mln_rpc::plugin::host;
use mln_rpc::plugin::wire::NameReq;

use crate::convert::program_desc_to_wire;
use crate::transport::HostClient;

#[derive(Debug)]
pub(crate) struct AbiProgram {
    host: HostClient,
    handle: u64,
}

impl AbiProgram {
    #[must_use]
    pub(crate) const fn handle(&self) -> u64 {
        self.handle
    }
}

impl Drop for AbiProgram {
    fn drop(&mut self) {
        self.host.release_handle(host::ProgramRelease, self.handle);
    }
}

impl ProgramHandle for AbiProgram {
    fn buffer_id(&self, name: &str) -> Result<u32> {
        let req = NameReq { name: name.to_owned() };
        let (reply, _) = self.host.call_wire(host::ProgramBufferId, self.handle, &req, &[])?;
        Ok(reply.value)
    }

    fn texture_slot(&self, name: &str) -> Result<u32> {
        let req = NameReq { name: name.to_owned() };
        let (reply, _) = self.host.call_wire(host::ProgramTextureSlot, self.handle, &req, &[])?;
        Ok(reply.value)
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

pub(crate) fn create_program(host: HostClient, desc: &ProgramDesc<'_>) -> Result<Program> {
    let (handle, _) = host.call_wire(host::ProgramCreate, 0, &program_desc_to_wire(desc), &[])?;
    Ok(Program::from_handle(Arc::new(AbiProgram { host, handle })))
}
