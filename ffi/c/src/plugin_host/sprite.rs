//! A sprite registration keeps its guest alive through the last worker call.

use std::sync::Arc;

use mln_plugin::{SpriteAsset, SpriteBitmap, SpriteCatalog, SpriteGlyph, SpritePlugin};
use mln_plugin_abi::json::{SpriteAssetJson, SpriteBitmapJson, SpriteCatalogJson};
use mln_plugin_abi::{GuestOp, decode_json, pod};
use mln_style::error::ErrorKind;

use super::{
    GuestTarget, HandleOwner, HostReply, abi_error, next_handle, parse_registration_target, with_registration,
};
use crate::error::Error;

pub(super) struct Plugin {
    name: String,
    registration: u64,
    target: Arc<GuestTarget>,
}

fn asset(value: SpriteAssetJson) -> SpriteAsset {
    SpriteAsset { url: value.url, parameters: value.parameters }
}

impl SpritePlugin for Plugin {
    fn name(&self) -> &str {
        &self.name
    }

    fn parse(&self, json: &str) -> mln_plugin::Result<SpriteCatalog> {
        self.target
            .invoke_isolated_with(GuestOp::SpriteParse, self.registration, json.as_bytes(), &[], |reply, _| {
                let catalog: SpriteCatalogJson = decode_json(reply).map_err(abi_error)?;
                Ok(SpriteCatalog {
                    assets: catalog.assets.into_iter().map(|(name, value)| (name, asset(value))).collect(),
                    template: catalog.template.map(asset),
                    glyphs: catalog
                        .glyphs
                        .into_iter()
                        .map(|(name, g)| (name, SpriteGlyph { font: g.font, text: g.text }))
                        .collect(),
                })
            })
            .map_err(|error| mln_plugin::Error::native(error.message()))
    }

    fn rasterize(&self, parameters: &str, data: &[u8], scale: u8) -> mln_plugin::Result<SpriteBitmap> {
        let mut request = vec![scale];
        request.extend_from_slice(parameters.as_bytes());
        self.target
            .invoke_isolated_with(GuestOp::SpriteRasterize, self.registration, &request, data, |reply, payload| {
                let meta: SpriteBitmapJson = decode_json(reply).map_err(abi_error)?;
                let len = meta.width.checked_mul(meta.height).and_then(|n| n.checked_mul(4));
                if len.map(|n| n as usize) != Some(payload.len()) {
                    return Err(Error::invalid_argument("invalid sprite pixel length"));
                }
                Ok(SpriteBitmap {
                    width: meta.width,
                    height: meta.height,
                    pixel_ratio: meta.pixel_ratio,
                    sdf: meta.sdf,
                    pixels: payload.to_vec(),
                })
            })
            .map_err(|error| mln_plugin::Error::native(error.message()))
    }
}

pub(super) fn register(owner: HandleOwner, req: &[u8], payload: &[u8]) -> Result<HostReply, Error> {
    let name = std::str::from_utf8(req).map_err(|_| Error::invalid_argument("invalid sprite type"))?.to_owned();
    mln_engine::RegistryBuilder::validate_sprite_type(&name).map_err(super::plugin_error)?;
    let registration = next_handle();
    let target = parse_registration_target(owner, payload, registration, true)?;
    let check = |builder: &mln_engine::RegistryBuilder, staged: &super::StagedLoad, name: &str| {
        if builder.has_sprite_type(name) || staged.sprites.iter().any(|sprite| sprite.name == name) {
            return Err(Error::new(ErrorKind::AlreadyExists, format!("sprite type '{name}' already registered")));
        }
        Ok(())
    };
    with_registration(|builder, staged| check(builder, staged, &name))?;
    Ok(HostReply::reply(pod::encode_u64(registration).to_vec()).with_on_commit(move || {
        with_registration(|builder, staged| {
            check(builder, staged, &name)?;
            target.accept();
            staged.targets.push(Arc::clone(&target));
            staged.sprites.push(Plugin { name, registration, target });
            Ok(())
        })
    }))
}
