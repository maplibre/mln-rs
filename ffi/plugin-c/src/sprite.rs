//! Sprite calls use JSON for catalog and image metadata, bytes for pixels.

use std::sync::Arc;

use mln_plugin::{Error, Result, SpriteAsset, SpritePlugin};
use mln_plugin_abi::json::{SpriteAssetJson, SpriteBitmapJson, SpriteCatalogJson, SpriteGlyphJson};
use mln_plugin_abi::{GuestOp, HostOp, encode_json};

use crate::convert::abi_err;
use crate::transport::{GuestRegistration, GuestReply, HostClient, ReplyBytes};

struct Registration<P>(P);

fn asset(value: SpriteAsset) -> SpriteAssetJson {
    SpriteAssetJson { url: value.url, parameters: value.parameters }
}

impl<P: SpritePlugin> GuestRegistration for Registration<P> {
    fn invoke(&self, _: HostClient, op: GuestOp, _: u64, request: &[u8], payload: &[u8]) -> Result<GuestReply> {
        let text = |bytes| std::str::from_utf8(bytes).map_err(|_| Error::invalid_argument("expected UTF-8"));
        match op {
            GuestOp::SpriteParse => {
                let catalog = self.0.parse(text(request)?)?;
                let reply = SpriteCatalogJson {
                    assets: catalog.assets.into_iter().map(|(name, value)| (name, asset(value))).collect(),
                    template: catalog.template.map(asset),
                    glyphs: catalog
                        .glyphs
                        .into_iter()
                        .map(|(name, g)| (name, SpriteGlyphJson { font: g.font, text: g.text }))
                        .collect(),
                };
                Ok(GuestReply::reply(encode_json(&reply).map_err(abi_err)?))
            }
            GuestOp::SpriteRasterize => {
                let Some((&scale @ (1 | 2 | 4 | 8), parameters)) = request.split_first() else {
                    return Err(Error::invalid_argument("invalid sprite scale"));
                };
                let image = self.0.rasterize(text(parameters)?, payload, scale)?;
                let reply = SpriteBitmapJson {
                    width: image.width,
                    height: image.height,
                    pixel_ratio: image.pixel_ratio,
                    sdf: image.sdf,
                };
                Ok(GuestReply {
                    reply: ReplyBytes::Owned(encode_json(&reply).map_err(abi_err)?),
                    payload: ReplyBytes::Owned(image.pixels),
                })
            }
            _ => Err(Error::unsupported("unsupported sprite operation")),
        }
    }
}

pub(crate) fn register<P: SpritePlugin>(host: HostClient, plugin: P) -> Result<()> {
    let name = plugin.name().to_owned();
    host.register(HostOp::RegisterSprite, name.as_bytes(), Arc::new(Registration(plugin)))?;
    Ok(())
}
