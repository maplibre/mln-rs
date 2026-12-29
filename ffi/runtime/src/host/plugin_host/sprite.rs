//! Standalone sprite preparation and renderer-owned draw callbacks.

use std::sync::Arc;

use mln_engine::draw::{Group, Resources};
use mln_engine::plugin::host::{SpriteProvider, SpriteRenderer, SpriteResult};
use mln_plugin::{PreparedSprite, SpriteRequest, StyleImageInfo};
use mln_rpc::plugin::guest;
use mln_rpc::plugin::wire::{SpriteRenderReq, WireSpriteInfo, WireSpriteRequest};
use mln_style::error::ErrorKind;

use super::resources::HostResources;
use super::{
    BorrowedEntry, CallScope, GuestTarget, HandleOwner, HostReply, next_handle, parse_registration_target,
    plugin_error, with_registration,
};
use crate::host::error::Error;

pub(crate) struct Plugin {
    name: String,
    registration: u64,
    target: Arc<GuestTarget>,
}

fn native(e: Error) -> mln_plugin::Error {
    mln_plugin::Error::native(e.into_message())
}

impl SpriteProvider for Plugin {
    fn name(&self) -> &str {
        &self.name
    }

    fn prepare(&self, r: SpriteRequest<'_>) -> mln_plugin::Result<PreparedSprite> {
        let req = WireSpriteRequest {
            name: r.name.to_owned(),
            options: r.options.to_owned(),
            density: r.density,
            file: r.data.is_some(),
        };
        let buf = guest::SpritePrepare.request(&req).map_err(Error::from).map_err(native)?;
        let scope = CallScope::enter();
        self.target
            .invoke_scoped_with(
                &scope,
                guest::SpritePrepare.opcode(),
                self.registration,
                &buf,
                r.data.unwrap_or_default(),
                |reply, data| {
                    let m: WireSpriteInfo = mln_rpc::decode_wire(reply).map_err(Error::from)?;
                    let info =
                        StyleImageInfo { width: m.width, height: m.height, pixel_ratio: m.pixel_ratio, sdf: m.sdf };
                    if data.len() > 64 * 1024 * 1024 {
                        return Err(Error::invalid_argument("sprite payload too large"));
                    }
                    Ok(if m.render {
                        PreparedSprite::Render { info, recipe: data.to_vec() }
                    } else {
                        PreparedSprite::Pixels { info, rgba: data.to_vec() }
                    })
                },
            )
            .map_err(native)
    }

    fn create(&self, info: StyleImageInfo, recipe: &[u8]) -> mln_plugin::Result<Box<dyn SpriteRenderer>> {
        let req = WireSpriteInfo {
            width: info.width,
            height: info.height,
            pixel_ratio: info.pixel_ratio,
            sdf: info.sdf,
            render: true,
        };
        let scope = CallScope::enter();
        let id = self
            .target
            .invoke_wire(&scope, guest::SpriteCreateInstance, self.registration, &req, recipe)
            .map_err(native)?;
        if id == 0 {
            return Err(mln_plugin::Error::invalid_argument("null sprite instance"));
        }
        Ok(Box::new(Instance {
            target: Arc::clone(&self.target),
            id,
            len: info.width as usize * info.height as usize * 4,
        }))
    }
}

struct Instance {
    target: Arc<GuestTarget>,
    id: u64,
    len: usize,
}

impl Drop for Instance {
    fn drop(&mut self) {
        if !crate::host::process_exit::exiting() {
            crate::host::export::catch_and_log(|| {
                let scope = CallScope::enter();
                let _ = self.target.invoke_wire(&scope, guest::SpriteDestroyInstance, self.id, &(), &[]);
            });
        }
    }
}

impl SpriteRenderer for Instance {
    fn render(
        &mut self,
        time_ns: Option<i64>,
        res: &mut Resources<'_>,
        group: &mut Group,
    ) -> mln_plugin::Result<SpriteResult> {
        let allocator = HostResources::from_sprite(res);
        let scope = CallScope::enter();
        let resources = scope.register(BorrowedEntry::Resources(core::ptr::from_ref(&allocator)));
        let draws = scope.register(BorrowedEntry::SpriteGroup(core::ptr::from_mut(group)));
        let req = SpriteRenderReq { resources, draws, time_ns };
        let buf = guest::SpriteRender.request(&req).map_err(Error::from).map_err(native)?;
        self.target
            .invoke_scoped_with(&scope, guest::SpriteRender.opcode(), self.id, &buf, &[], |reply, data| {
                if !data.is_empty() && data.len() != self.len {
                    return Err(Error::invalid_argument("invalid sprite frame size"));
                }
                let delay: Option<u64> =
                    if reply.is_empty() { None } else { mln_rpc::decode_wire(reply).map_err(Error::from)? };
                Ok(SpriteResult { pixels: (!data.is_empty()).then(|| data.to_vec()), delay })
            })
            .map_err(native)
    }
}

pub(super) fn register(owner: HandleOwner, name: String, payload: &[u8]) -> Result<HostReply<u64>, Error> {
    mln_engine::RegistryBuilder::validate_sprite_type(&name).map_err(plugin_error)?;
    let registration = next_handle();
    let target = parse_registration_target(owner, payload, registration, true)?;
    let check = |builder: &mln_engine::RegistryBuilder, staged: &super::StagedLoad, name: &str| {
        if builder.has_sprite_type(name) || staged.has_sprite_type(name) {
            return Err(Error::new(ErrorKind::AlreadyExists, format!("sprite type '{name}' already registered")));
        }
        Ok(())
    };
    with_registration(|builder, staged| check(builder, staged, &name))?;
    Ok(HostReply::wire(&registration)?.with_on_commit(move || {
        with_registration(|builder, staged| {
            check(builder, staged, &name)?;
            target.accept();
            staged.stage_sprite(Plugin { name, registration, target: Arc::clone(&target) }, target);
            Ok(())
        })
    }))
}
