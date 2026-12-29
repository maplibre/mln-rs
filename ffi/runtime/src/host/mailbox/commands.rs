//! Typed map operations. Commands report the generations they applied at,
//! queries the generations when their result was delivered.

use std::marker::PhantomData;
use std::sync::Arc;

use mln_rpc::api::{
    self, AddLayer, AddSource, AsyncService, LayerProperty, MoveLayer, SetLayerProperty, SetProperty, SourceUrl,
    StyleLayer, camera as wire,
};
use mln_wire::Wire;

use super::{Reply, Request, camera, images};
use crate::host::error::Error;
use crate::host::{map, offline};

fn text(value: String, name: &str) -> Result<String, Error> {
    if value.is_empty() {
        return Err(Error::invalid_argument(format!("{name} must not be empty")));
    }
    if value.contains('\0') {
        return Err(Error::invalid_argument(format!("{name} must not contain embedded NUL")));
    }
    Ok(value)
}

type Pending<T> = Option<Reply<T>>;

fn operation<T: Send + 'static, U: Wire + Send + 'static>(
    pending: Pending<U>,
    handle: u64,
    send: impl FnOnce(&crate::Runtime, crate::Reply<T>) -> Result<(), mln_style::error::Error>,
    convert: impl FnOnce(T) -> U + Send + 'static,
) -> Result<(), Error> {
    let sink = pending.ok_or_else(|| Error::invalid_argument("a runtime operation needs a mailbox"))?;
    let object = crate::host::runtime::resolve(handle)?;
    let reply = crate::Reply::callback(move |result| {
        sink.finish(result.map(convert).map_err(Error::from), crate::host::completion::Generations::default());
    });
    send(&object.runtime, reply)?;
    Ok(())
}

fn query<T: Wire + Send + 'static>(
    pending: Pending<T>,
    handle: u64,
    send: impl FnOnce(&crate::Map, crate::Reply<T>) -> Result<(), mln_style::error::Error>,
) -> Result<(), Error> {
    query_as(pending, handle, send, |value| value)
}

fn query_as<T: Send + 'static, U: Wire + Send + 'static>(
    pending: Pending<U>,
    handle: u64,
    send: impl FnOnce(&crate::Map, crate::Reply<T>) -> Result<(), mln_style::error::Error>,
    convert: impl FnOnce(T) -> U + Send + 'static,
) -> Result<(), Error> {
    let sink = pending.ok_or_else(|| Error::invalid_argument("a query needs a mailbox"))?;
    let object = map::resolve(handle)?;
    let map = object.map.clone();
    let reply = crate::Reply::callback(move |result| {
        sink.finish(result.map(convert).map_err(Error::from), map::snapshot_generations(&map));
    });
    send(&object.map, reply)?;
    Ok(())
}

fn command(
    pending: Pending<()>,
    handle: u64,
    send: impl FnOnce(&crate::Map, crate::Reply<crate::Applied>) -> Result<(), mln_style::error::Error>,
) -> Result<(), Error> {
    let object = map::resolve(handle)?;
    let reply = if let Some(sink) = pending {
        let map = object.map.clone();
        crate::Reply::callback(move |result| {
            let generations = map::generations(&map, result.as_ref().ok());
            sink.finish(result.map(drop).map_err(Error::from), generations);
        })
    } else {
        crate::host::completion::discard_reply()
    };
    send(&object.map, reply)?;
    Ok(())
}

/// A domain validation failure settles at this command's position in the map queue.
fn fail_in_order(reply: Pending<()>, handle: u64, error: Error) -> Result<(), Error> {
    let object = map::resolve(handle)?;
    let map = object.map.clone();
    object.map.with_core(
        |_| (),
        crate::Reply::callback(move |_| {
            if let Some(sink) = reply {
                sink.finish(Err(error), map::snapshot_generations(&map));
            } else {
                crate::host::completion::log_discarded(&error);
            }
        }),
    )?;
    Ok(())
}

fn json_input(input: api::JsonInput, name: &str) -> Result<mln_wire::json::JsonInput, Error> {
    match input {
        api::JsonInput::Text(value) => Ok(mln_wire::json::JsonInput::Text(text(value, name)?)),
        api::JsonInput::Wire(bytes) => {
            if bytes.is_empty() {
                return Err(Error::invalid_argument(format!("{name} must not be empty")));
            }
            Ok(mln_wire::json::JsonInput::Wire(bytes))
        }
    }
}

/// The state that the JSON object `json` holds, parsed on the parse thread.
fn feature_state(json: api::JsonInput) -> Result<crate::FeatureState, Error> {
    let input = match json {
        api::JsonInput::Text(text) => mln_wire::json::JsonInput::Text(text),
        api::JsonInput::Wire(wire) => mln_wire::json::JsonInput::Wire(wire),
    };
    if input.is_empty() {
        return Err(Error::invalid_argument("feature state must not be empty"));
    }
    crate::host::parse_thread::run(move || match input.parse() {
        Ok(mln_wire::json::Value::Object(members)) => Ok(members
            .into_iter()
            .map(|(key, member)| (key, mln_style::conversion::into_feature_value(member)))
            .collect()),
        Ok(_) => Err(Error::invalid_argument("feature state must be a JSON object")),
        Err(error) => Err(Error::invalid_argument(format!("feature state isn't valid JSON: {error}"))),
    })?
}

fn selector(input: api::FeatureSelector) -> crate::FeatureStateSelector {
    use mln_rpc::types::WireFeatureId;
    use mln_style::feature::Identifier;

    crate::FeatureStateSelector {
        source_id: input.source_id,
        source_layer_id: input.source_layer_id,
        feature_id: input.feature_id.map(|id| match id {
            WireFeatureId::String(s) => Identifier::String(s),
            WireFeatureId::U64(n) => Identifier::Uint(n),
            WireFeatureId::I64(n) => Identifier::Int(n),
            WireFeatureId::F64(n) => Identifier::Double(n),
        }),
        state_key: input.state_key,
    }
}

impl<'a> AsyncService for Request<'a> {
    type Graphics = crate::host::render_target::Graphics<'a>;
    type Error = Error;
    type Reply<T: Wire> = Pending<T>;

    fn has_reply(&self) -> bool {
        self.0.is_some()
    }

    fn bind<T: Wire>(self) -> Pending<T> {
        self.0.map(|submission| Reply {
            mailbox: Arc::clone(&submission.mailbox),
            correlation: submission.correlation,
            serial: submission.serial,
            value: PhantomData,
        })
    }

    fn camera(handle: u64, (): (), reply: Pending<wire::CameraState>) -> Result<(), Error> {
        query_as(reply, handle, crate::Map::camera, |value| wire::CameraState {
            generation: value.generation,
            camera: crate::host::view::wire_camera(value.camera),
        })
    }

    fn lat_lng_bounds_for_camera(
        handle: u64,
        input: wire::CameraOptions,
        reply: Pending<api::GeoBounds>,
    ) -> Result<(), Error> {
        let options = camera::options(input)?;
        query_as(
            reply,
            handle,
            |map, reply| map.lat_lng_bounds_for_camera(options, reply),
            crate::host::geo::wire_bounds,
        )
    }

    fn camera_for_area(handle: u64, input: wire::CameraFit, reply: Pending<wire::CameraOptions>) -> Result<(), Error> {
        let (area, fit) = camera::fit(input)?;
        query_as(reply, handle, |map, reply| map.camera_for(area, fit, reply), camera::wire_options)
    }

    fn update_camera(handle: u64, input: wire::CameraUpdate, reply: Pending<()>) -> Result<(), Error> {
        let update = camera::update(&input)?;
        let end = camera::end_notice(reply.as_ref(), handle, input.end_token)?;
        command(reply, handle, |map, reply| match end {
            Some(end) => map.update_camera_then(update, end, reply),
            None => map.update_camera(update, reply),
        })
    }

    fn apply_camera_delta(handle: u64, input: wire::CameraDelta, reply: Pending<()>) -> Result<(), Error> {
        let delta = camera::delta(input)?;
        let end = camera::end_notice(reply.as_ref(), handle, input.end_token)?;
        command(reply, handle, |map, reply| match end {
            Some(end) => map.apply_camera_delta_then(delta, end, reply),
            None => map.apply_camera_delta(delta, reply),
        })
    }

    fn fit_camera(handle: u64, input: wire::FitCamera, reply: Pending<()>) -> Result<(), Error> {
        let (area, fit) = camera::fit(input.fit)?;
        let update = crate::CameraFitUpdate {
            mode: camera::mode(input.mode),
            fit,
            animation: camera::animation(input.animation)?,
        };
        let end = camera::end_notice(reply.as_ref(), handle, input.end_token)?;
        command(reply, handle, |map, reply| match end {
            Some(end) => map.fit_camera_then(area, &update, end, reply),
            None => map.fit_camera(area, &update, reply),
        })
    }

    fn cancel_camera_transitions(handle: u64, id: Option<u64>, reply: Pending<()>) -> Result<(), Error> {
        command(reply, handle, |map, reply| match id {
            Some(id) => map.cancel_camera_transitions_with_id(id, reply),
            None => map.cancel_camera_transitions(reply),
        })
    }

    fn set_free_camera_options(handle: u64, input: wire::FreeCameraOptions, reply: Pending<()>) -> Result<(), Error> {
        let options = camera::free(input)?;
        command(reply, handle, |map, reply| map.set_free_camera_options(options, reply))
    }

    fn set_map_settings(handle: u64, input: api::settings::MapSettings, reply: Pending<()>) -> Result<(), Error> {
        let settings = crate::host::settings::decode(input)?;
        command(reply, handle, |map, reply| map.set_settings(&settings, reply))
    }

    fn resize(handle: u64, extent: api::LogicalExtent, reply: Pending<()>) -> Result<(), Error> {
        let size = mln_style::size::Size::new(extent.width, extent.height);
        let extent = crate::LogicalExtent::new(size, extent.scale_factor);
        command(reply, handle, |map, reply| map.resize(extent, reply))
    }

    fn request_repaint(handle: u64, (): (), reply: Pending<()>) -> Result<(), Error> {
        command(reply, handle, crate::Map::request_repaint)
    }

    fn read_texture(handle: u64, (): (), reply: Pending<api::PixelLayout>) -> Result<(), Error> {
        use mln_style::bitmap::PremultipliedImage;

        let sink = reply.ok_or_else(|| Error::invalid_argument("a query needs a mailbox"))?;
        let object = map::resolve(handle)?;
        let map = object.map.clone();
        let reply = crate::Reply::callback(move |result: Result<PremultipliedImage, _>| {
            let generations = map::snapshot_generations(&map);
            match result {
                Ok(image) => {
                    let layout = api::PixelLayout {
                        width: image.size.width,
                        height: image.size.height,
                        stride: image.size.width * PremultipliedImage::CHANNELS as u32,
                    };
                    sink.finish_with_payload(Ok(layout), generations, image.data.into());
                }
                Err(error) => sink.finish(Err(Error::from(error)), generations),
            }
        });
        object.map.read_texture(reply)?;
        Ok(())
    }

    fn attach_target(
        handle: u64,
        device: api::GpuDeviceHandle,
        graphics: Self::Graphics,
        reply: Pending<()>,
    ) -> Result<(), Error> {
        graphics.attach(handle, device.0, reply.ok_or_else(|| Error::invalid_argument("attach requires a mailbox"))?)
    }

    fn set_target(
        handle: u64,
        (): (),
        graphics: Self::Graphics,
        reply: Pending<Option<api::render::GpuSync>>,
    ) -> Result<(), Error> {
        graphics.replace(handle, reply.ok_or_else(|| Error::invalid_argument("replacement requires a mailbox"))?)
    }

    fn release_target(handle: u64, (): (), reply: Pending<Option<api::render::GpuSync>>) -> Result<(), Error> {
        query_as(reply, handle, crate::Map::release_target, |sync| sync.map(crate::host::acquired_frame::wire_sync))
    }

    fn detach_target(handle: u64, (): (), reply: Pending<()>) -> Result<(), Error> {
        query(reply, handle, crate::Map::detach_target)
    }

    fn render_barrier(handle: u64, (): (), reply: Pending<()>) -> Result<(), Error> {
        query(reply, handle, crate::Map::render_barrier)
    }

    fn reduce_memory_use(handle: u64, (): (), reply: Pending<()>) -> Result<(), Error> {
        query(reply, handle, crate::Map::reduce_memory_use)
    }

    fn clear_data(handle: u64, (): (), reply: Pending<()>) -> Result<(), Error> {
        query(reply, handle, crate::Map::clear_data)
    }

    fn request_still_image(handle: u64, (): (), reply: Pending<()>) -> Result<(), Error> {
        query(reply, handle, crate::Map::request_still_image)
    }

    fn create_map(handle: u64, input: api::CreateMap, reply: Pending<()>, created: &mut u64) -> Result<(), Error> {
        let sink = reply.ok_or_else(|| Error::invalid_argument("map creation needs a mailbox"))?;
        let reply = crate::Reply::callback(move |result: Result<crate::Applied, mln_style::error::Error>| {
            let generations = result.as_ref().map_or_else(
                |_| crate::host::completion::Generations::default(),
                |applied| crate::host::completion::Generations {
                    snapshot: applied.generation,
                    render_update: applied.render_update_generation,
                },
            );
            sink.finish(result.map(drop).map_err(Error::from), generations);
        });
        *created = map::create(handle, input, reply)?;
        Ok(())
    }

    fn release_map(handle: u64, (): (), reply: Pending<()>) -> Result<(), Error> {
        let sink = reply.ok_or_else(|| Error::invalid_argument("map release needs a mailbox"))?;
        map::release(handle, move |result| {
            sink.finish(result.map_err(Error::from), crate::host::completion::Generations::default());
        })
    }

    fn release_runtime(handle: u64, (): (), reply: Pending<()>) -> Result<(), Error> {
        let sink = reply.ok_or_else(|| Error::invalid_argument("runtime release needs a mailbox"))?;
        crate::host::runtime::release(handle, move |result| {
            sink.finish(result.map_err(Error::from), crate::host::completion::Generations::default());
        })
    }

    fn maintain_cache(handle: u64, input: api::CacheOperation, reply: Pending<()>) -> Result<(), Error> {
        use crate::CacheDatabaseOperation;
        let action = match input {
            api::CacheOperation::Clear => CacheDatabaseOperation::Clear,
            api::CacheOperation::Invalidate => CacheDatabaseOperation::Invalidate,
            api::CacheOperation::Pack => CacheDatabaseOperation::Pack,
            api::CacheOperation::Reset => CacheDatabaseOperation::Reset,
        };
        operation(reply, handle, |rt, reply| rt.run_cache_database_operation(action, reply), |()| ())
    }

    fn set_maximum_ambient_cache_size(handle: u64, bytes: u64, reply: Pending<()>) -> Result<(), Error> {
        operation(reply, handle, |rt, reply| rt.set_maximum_ambient_cache_size(bytes, reply), |()| ())
    }

    fn create_offline_region(handle: u64, input: api::CreateRegion, reply: Pending<api::Region>) -> Result<(), Error> {
        let definition = offline::definition(input.definition)?;
        operation(
            reply,
            handle,
            |rt, reply| rt.offline().create_region(definition, input.metadata, reply),
            offline::region,
        )
    }

    fn offline_regions(handle: u64, (): (), reply: Pending<Vec<api::Region>>) -> Result<(), Error> {
        operation(reply, handle, |rt, reply| rt.offline().regions(reply), offline::regions)
    }

    fn merge_offline_regions(handle: u64, path: String, reply: Pending<Vec<api::Region>>) -> Result<(), Error> {
        if path.contains('\0') {
            return Err(Error::invalid_argument("side database path must not contain embedded NUL"));
        }
        operation(reply, handle, |rt, reply| rt.offline().merge_regions(path, reply), offline::regions)
    }

    fn update_offline_region(handle: u64, input: api::RegionUpdate, reply: Pending<api::Region>) -> Result<(), Error> {
        let id = input.id;
        let update = offline::update(input)?;
        operation(reply, handle, |rt, reply| rt.offline().update_region(id, update, reply), offline::region)
    }

    fn offline_region_status(handle: u64, id: i64, reply: Pending<api::events::RegionStatus>) -> Result<(), Error> {
        operation(
            reply,
            handle,
            |rt, reply| rt.offline().region_status(id, reply),
            |status| crate::host::events::offline_status(&status),
        )
    }

    fn offline_region_expiry(handle: u64, id: i64, reply: Pending<api::RegionExpiry>) -> Result<(), Error> {
        operation(reply, handle, |rt, reply| rt.offline().region_expiry(id, reply), offline::expiry)
    }

    fn invalidate_offline_region(handle: u64, id: i64, reply: Pending<()>) -> Result<(), Error> {
        operation(reply, handle, |rt, reply| rt.offline().invalidate_region(id, reply), |()| ())
    }

    fn delete_offline_region(handle: u64, id: i64, reply: Pending<()>) -> Result<(), Error> {
        operation(reply, handle, |rt, reply| rt.offline().delete_region(id, reply), |()| ())
    }

    fn set_logging(_: u64, options: Option<api::events::LogOptions>, reply: Pending<()>) -> Result<(), Error> {
        let subscription = options
            .map(|options| {
                let sink = reply.as_ref().ok_or_else(|| Error::invalid_argument("log delivery needs a mailbox"))?;
                Ok::<_, Error>((super::Host(Arc::downgrade(&sink.mailbox)), options))
            })
            .transpose()?;
        crate::host::logging::replace(subscription);
        if let Some(reply) = reply {
            reply.finish(Ok(()), crate::host::completion::Generations::default());
        }
        Ok(())
    }

    fn register_tile_source(handle: u64, input: api::tiles::TileSource, reply: Pending<()>) -> Result<(), Error> {
        let sink = reply.ok_or_else(|| Error::invalid_argument("tile requests need a mailbox"))?;
        let host = super::Host(Arc::downgrade(&sink.mailbox));
        crate::host::plugin_source::register(handle, input, host)?;
        sink.finish(Ok(()), crate::host::completion::Generations::default());
        Ok(())
    }

    fn set_resource_provider(
        handle: u64,
        input: Option<api::resources::ResourceProvider>,
        reply: Pending<()>,
    ) -> Result<(), Error> {
        let sink = reply.ok_or_else(|| Error::invalid_argument("provider delivery needs a mailbox"))?;
        let host = super::Host(Arc::downgrade(&sink.mailbox));
        let provider = input.map(|config| crate::host::resources::provider(host, handle, config)).transpose()?;
        operation(
            Some(sink),
            handle,
            move |runtime, reply| match provider {
                Some(provider) => runtime.set_resource_provider(provider, reply),
                None => runtime.clear_resource_provider(reply),
            },
            |()| (),
        )
    }

    fn set_resource_transform(handle: u64, enabled: bool, reply: Pending<()>) -> Result<(), Error> {
        let sink = reply.ok_or_else(|| Error::invalid_argument("transform delivery needs a mailbox"))?;
        let host = super::Host(Arc::downgrade(&sink.mailbox));
        operation(
            Some(sink),
            handle,
            move |runtime, reply| {
                if enabled {
                    runtime.set_resource_transform(crate::host::transforms::transform(host, handle), reply)
                } else {
                    runtime.clear_resource_transform(reply)
                }
            },
            |()| (),
        )
    }

    fn set_runtime_events(handle: u64, enabled: bool, reply: Pending<()>) -> Result<(), Error> {
        let sink = reply.ok_or_else(|| Error::invalid_argument("event delivery needs a mailbox"))?;
        let object = crate::host::runtime::resolve(handle)?;
        let mailbox = Arc::downgrade(&sink.mailbox);
        let reply = crate::Reply::callback(move |result| {
            sink.finish(result.map_err(Error::from), crate::host::completion::Generations::default());
        });
        if enabled {
            let maps = Arc::clone(&object.maps);
            object.runtime.set_event_handler(
                move |events| {
                    let Some(mailbox) = mailbox.upgrade() else { return };
                    let notice = {
                        let handles = maps.lock();
                        crate::host::events::batch(events, handle, |id| handles.get(&id).copied().unwrap_or_default())
                    };
                    mailbox.notify(&notice);
                },
                reply,
            )?;
        } else {
            object.runtime.clear_event_handler(reply)?;
        }
        Ok(())
    }

    fn query_rendered_features(
        handle: u64,
        input: api::RenderedQuery,
        reply: Pending<Vec<api::RenderedFeature>>,
    ) -> Result<(), Error> {
        let geometry = crate::host::query::geometry(input.geometry);
        let filter = crate::host::query::filter(handle, input.options.filter)?;
        let options = crate::RenderedQueryOptions::new(input.options.layer_ids, filter);
        query_as(
            reply,
            handle,
            |map, reply| map.query_rendered_features(geometry, options, reply),
            |features| features.into_iter().map(crate::host::query::rendered).collect(),
        )
    }

    fn query_source_features(
        handle: u64,
        input: api::SourceQuery,
        reply: Pending<Vec<api::SourceFeature>>,
    ) -> Result<(), Error> {
        let filter = crate::host::query::filter(handle, input.options.filter)?;
        let options = crate::SourceQueryOptions::new(input.options.layer_ids, filter);
        query_as(
            reply,
            handle,
            |map, reply| map.query_source_features(input.source_id, options, reply),
            |features| features.into_iter().map(crate::host::query::source).collect(),
        )
    }

    fn cluster_features(handle: u64, input: api::ClusterQuery, reply: Pending<String>) -> Result<(), Error> {
        let api::Cluster { source_id, cluster_id } = input.cluster;
        query_as(
            reply,
            handle,
            |map, reply| match input.leaves {
                None => map.cluster_children(source_id, cluster_id, reply),
                Some(page) => map.cluster_leaves(
                    source_id,
                    cluster_id,
                    mln_builtins::sources::Page { limit: page.limit, offset: page.offset },
                    reply,
                ),
            },
            |features| crate::host::query::feature_collection(&features),
        )
    }

    fn cluster_expansion_zoom(handle: u64, input: api::Cluster, reply: Pending<u32>) -> Result<(), Error> {
        query_as(
            reply,
            handle,
            |map, reply| map.cluster_expansion_zoom(input.source_id, input.cluster_id, reply),
            u32::from,
        )
    }

    fn set_feature_state(handle: u64, input: api::SetFeatureState, reply: Pending<()>) -> Result<(), Error> {
        let state = feature_state(input.json)?;
        let selector = selector(input.selector);
        command(reply, handle, |map, reply| map.set_feature_state(&selector, state, reply))
    }

    fn feature_state(handle: u64, input: api::FeatureSelector, reply: Pending<String>) -> Result<(), Error> {
        let selector = selector(input);
        query_as(
            reply,
            handle,
            |map, reply| map.feature_state(&selector, reply),
            |state| mln_style::conversion::value_to_json(&mln_style::feature::Value::Object(state)).to_string(),
        )
    }

    fn remove_feature_state(handle: u64, input: api::FeatureSelector, reply: Pending<()>) -> Result<(), Error> {
        let selector = selector(input);
        command(reply, handle, |map, reply| map.remove_feature_state(&selector, reply))
    }

    fn set_style_json(handle: u64, (): (), json: &[u8], reply: Pending<()>) -> Result<(), Error> {
        let json = str::from_utf8(json).map_err(|_| Error::invalid_argument("style must be valid UTF-8"))?;
        if json.is_empty() || json.contains('\0') {
            return Err(Error::invalid_argument("style JSON must be nonempty and contain no embedded NUL"));
        }
        command(reply, handle, |map, reply| map.set_style_json(json, reply))
    }

    fn set_style_wire(handle: u64, (): (), wire: &[u8], reply: Pending<()>) -> Result<(), Error> {
        if wire.is_empty() {
            return Err(Error::invalid_argument("style JSON must not be empty"));
        }
        let input = mln_wire::json::JsonInput::Wire(wire.to_vec());
        command(reply, handle, |map, reply| map.set_style_json(input, reply))
    }

    fn set_style_url(handle: u64, url: String, reply: Pending<()>) -> Result<(), Error> {
        let url = text(url, "style URL")?;
        command(reply, handle, |map, reply| map.set_style_url(url, reply))
    }

    fn loaded_style_json(handle: u64, (): (), reply: Pending<String>) -> Result<(), Error> {
        query(reply, handle, crate::Map::loaded_style_json)
    }

    fn style_url(handle: u64, (): (), reply: Pending<Option<String>>) -> Result<(), Error> {
        query(reply, handle, crate::Map::style_url)
    }

    fn begin_command_group(handle: u64, (): (), reply: Pending<()>) -> Result<(), Error> {
        command(reply, handle, crate::Map::begin_command_group)
    }

    fn end_command_group(handle: u64, (): (), reply: Pending<()>) -> Result<(), Error> {
        command(reply, handle, crate::Map::end_command_group)
    }

    fn set_global_state_property(handle: u64, input: SetProperty, reply: Pending<()>) -> Result<(), Error> {
        if input.name.contains('\0') {
            return Err(Error::invalid_argument("property_name must not contain embedded NUL"));
        }
        let json = json_input(input.json, "value")?;
        command(reply, handle, |map, reply| map.set_global_state_property(input.name, json, reply))
    }

    fn global_state(handle: u64, (): (), reply: Pending<String>) -> Result<(), Error> {
        query(reply, handle, crate::Map::global_state)
    }

    fn set_style_root_property(handle: u64, input: SetProperty, reply: Pending<()>) -> Result<(), Error> {
        let name = text(input.name, "property_name")?;
        let json = json_input(input.json, "value")?;
        command(reply, handle, |map, reply| map.set_style_root_property(name, json, reply))
    }

    fn style_root_property(handle: u64, name: String, reply: Pending<Option<String>>) -> Result<(), Error> {
        let name = text(name, "property_name")?;
        query(reply, handle, |map, reply| map.style_root_property(name, reply))
    }

    fn set_style_layer_property(handle: u64, input: SetLayerProperty, reply: Pending<()>) -> Result<(), Error> {
        let id = text(input.layer_id, "layer_id")?;
        let name = text(input.name, "property_name")?;
        let json = json_input(input.json, "value")?;
        command(reply, handle, |map, reply| map.set_style_layer_property(id, name, json, reply))
    }

    fn style_layer_property(handle: u64, input: LayerProperty, reply: Pending<Option<String>>) -> Result<(), Error> {
        let id = text(input.layer_id, "layer_id")?;
        let name = text(input.name, "property_name")?;
        query(reply, handle, |map, reply| map.style_layer_property(id, name, reply))
    }

    fn style_layer_json(handle: u64, id: String, reply: Pending<Option<String>>) -> Result<(), Error> {
        let id = text(id, "layer_id")?;
        query(reply, handle, |map, reply| map.style_layer_json(id, reply))
    }

    fn style_source_json(handle: u64, id: String, reply: Pending<Option<String>>) -> Result<(), Error> {
        let id = text(id, "source_id")?;
        query(reply, handle, |map, reply| map.style_source_json(id, reply))
    }

    fn style_sources_json(handle: u64, (): (), reply: Pending<String>) -> Result<(), Error> {
        query(reply, handle, crate::Map::style_sources_json)
    }

    fn add_style_source(handle: u64, input: AddSource, reply: Pending<()>) -> Result<(), Error> {
        let id = text(input.source_id, "source_id")?;
        let json = json_input(input.json, "source_json")?;
        command(reply, handle, |map, reply| map.add_style_source_json(id, json, reply))
    }

    fn remove_style_source(handle: u64, id: String, reply: Pending<()>) -> Result<(), Error> {
        let id = text(id, "source_id")?;
        command(reply, handle, |map, reply| map.remove_style_source(id, reply))
    }

    fn add_style_layer(handle: u64, input: AddLayer, reply: Pending<()>) -> Result<(), Error> {
        let json = json_input(input.json, "layer_json")?;
        let before = input.before.map(|id| text(id, "before_layer_id")).transpose()?;
        command(reply, handle, |map, reply| map.add_style_layer_json(json, before, reply))
    }

    fn move_style_layer(handle: u64, input: MoveLayer, reply: Pending<()>) -> Result<(), Error> {
        let id = text(input.layer_id, "layer_id")?;
        let before = input.before.map(|id| text(id, "before_layer_id")).transpose()?;
        command(reply, handle, |map, reply| map.move_style_layer(id, before, reply))
    }

    fn remove_style_layer(handle: u64, id: String, reply: Pending<()>) -> Result<(), Error> {
        let id = text(id, "layer_id")?;
        command(reply, handle, |map, reply| map.remove_style_layer(id, reply))
    }

    fn remove_style_image(handle: u64, id: String, reply: Pending<()>) -> Result<(), Error> {
        let id = text(id, "image_id")?;
        command(reply, handle, |map, reply| map.remove_style_image(id, reply))
    }

    fn invalidate_source_tiles(
        handle: u64,
        input: api::InvalidateSourceTiles,
        reply: Pending<()>,
    ) -> Result<(), Error> {
        use mln_engine::source::TileSelection;
        let id = text(input.source_id, "source_id")?;
        let tiles = match input.tiles {
            api::TileSelection::All => Ok(TileSelection::All),
            api::TileSelection::Region(bounds) => crate::host::geo::bounds(bounds).map(TileSelection::Region),
            api::TileSelection::Tile(tile) => {
                crate::host::geo::canonical_tile_id(tile, "tile_id").map(TileSelection::Tile)
            }
        };
        match tiles {
            Ok(tiles) => command(reply, handle, |map, reply| map.invalidate_source_tiles(id, tiles, reply)),
            Err(error) => fail_in_order(reply, handle, error),
        }
    }

    fn invalidate_expression_functions(handle: u64, names: Vec<String>, reply: Pending<()>) -> Result<(), Error> {
        if names.iter().any(|name| name.is_empty() || name.contains('\0')) {
            return Err(Error::invalid_argument("function names must not be empty or contain NUL"));
        }
        command(reply, handle, |map, reply| map.invalidate_expression_functions(names, reply))
    }

    fn set_geo_json_source_data(handle: u64, id: String, geojson: &[u8], reply: Pending<()>) -> Result<(), Error> {
        let id = text(id, "source_id")?;
        if geojson.is_empty() {
            return Err(Error::invalid_argument("data text must not be empty"));
        }
        match String::from_utf8(geojson.to_vec()) {
            Ok(json) => command(reply, handle, |map, reply| map.set_geojson_source_data(id, json, reply)),
            Err(error) => {
                // Malformed documents fail in command order, even when the
                // bytes aren't UTF-8 and can't reach the runtime's JSON parser.
                let error = Error::invalid_argument(format!("GeoJSON data is not valid JSON: {}", error.utf8_error()));
                fail_in_order(reply, handle, error)
            }
        }
    }

    fn set_geo_json_source_wire(handle: u64, id: String, geojson: &[u8], reply: Pending<()>) -> Result<(), Error> {
        let id = text(id, "source_id")?;
        if geojson.is_empty() {
            return Err(Error::invalid_argument("data must not be empty"));
        }
        let input = mln_wire::json::JsonInput::Wire(geojson.to_vec());
        command(reply, handle, |map, reply| map.set_geojson_source_data(id, input, reply))
    }

    fn set_geo_json_source_url(handle: u64, input: SourceUrl, reply: Pending<()>) -> Result<(), Error> {
        let id = text(input.source_id, "source_id")?;
        let url = text(input.url, "data URL")?;
        command(reply, handle, |map, reply| map.set_geojson_source_url(id, url, reply))
    }

    fn style_layers(handle: u64, (): (), reply: Pending<Vec<StyleLayer>>) -> Result<(), Error> {
        query_as(reply, handle, crate::Map::style_layers, |layers| {
            layers
                .into_iter()
                .map(|layer| StyleLayer {
                    id: layer.id,
                    layer_type: layer.layer_type.into_owned(),
                    source_id: layer.source_id,
                    source_layer: layer.source_layer,
                    min_zoom: layer.min_zoom,
                    max_zoom: layer.max_zoom,
                    visible: layer.visible,
                })
                .collect()
        })
    }

    fn set_style_image(handle: u64, input: api::SetStyleImage, pixels: &[u8], reply: Pending<()>) -> Result<(), Error> {
        let id = text(input.frame.id, "image_id")?;
        let source = crate::host::style::rgba(input.frame.width, input.frame.height, input.frame.stride, pixels)?;
        let image = images::make(id, source.into(), input.options)?;
        command(reply, handle, |map, reply| map.set_style_image(image, reply))
    }

    fn set_dynamic_style_image(handle: u64, input: api::DynamicStyleImage, reply: Pending<()>) -> Result<(), Error> {
        let id = text(input.id, "image_id")?;
        let size = mln_style::size::Size::new(input.width, input.height);
        let image = images::make(id, mln_style::image::StyleImageSource::Dynamic(size), input.options)?;
        command(reply, handle, |map, reply| map.set_style_image(image, reply))
    }

    fn update_dynamic_images(handle: u64, input: api::DynamicImages, reply: Pending<()>) -> Result<(), Error> {
        let sink = reply.as_ref().ok_or_else(|| Error::invalid_argument("GPU image release requires a mailbox"))?;
        let build = crate::host::dynamic_images::prepare(input, super::Host(Arc::downgrade(&sink.mailbox)))?;
        command(reply, handle, |map, reply| map.update_dynamic_frames_with(reply, build))
    }

    fn update_style_image(handle: u64, input: api::ImageFrame, pixels: &[u8], reply: Pending<()>) -> Result<(), Error> {
        let id = text(input.id, "image_id")?;
        let pixels = crate::host::style::rgba(input.width, input.height, input.stride, pixels)?;
        let frame = mln_engine::image::ImageFrame::Pixels(pixels);
        command(reply, handle, |map, reply| map.update_style_image(id, frame, reply))
    }

    fn style_image(handle: u64, id: String, reply: Pending<Option<api::StyleImageInfo>>) -> Result<(), Error> {
        let id = text(id, "image_id")?;
        let sink = reply.ok_or_else(|| Error::invalid_argument("a query needs a mailbox"))?;
        let object = map::resolve(handle)?;
        let map = object.map.clone();
        let reply = crate::Reply::callback(move |result: Result<Option<Arc<mln_style::image::StyleImage>>, _>| {
            let generations = map::snapshot_generations(&map);
            match result {
                Ok(Some(image)) => {
                    let pixels = image.pixels().map_or(&[][..], |image| image.data.as_slice());
                    sink.finish_with_payload(Ok(Some(images::info(&image))), generations, pixels.into());
                }
                Ok(None) => sink.finish(Ok(None), generations),
                Err(error) => sink.finish(Err(Error::from(error)), generations),
            }
        });
        object.map.style_image(id, reply)?;
        Ok(())
    }

    fn set_style_source_options(handle: u64, input: api::SourceOptions, reply: Pending<()>) -> Result<(), Error> {
        let id = text(input.source_id, "source_id")?;
        let options =
            crate::SourceOptions { volatile: input.is_volatile, synchronous_tiling: input.synchronous_tiling };
        command(reply, handle, |map, reply| map.set_style_source_options(id, options, reply))
    }

    fn update_image_source(
        handle: u64,
        input: api::ImageSourceUpdate,
        pixels: &[u8],
        reply: Pending<()>,
    ) -> Result<(), Error> {
        let id = text(input.source_id, "source_id")?;
        let coordinates = input.coordinates.map(crate::host::style::corners).transpose()?;
        let content = match (input.url, input.image) {
            (Some(_), Some(_)) => {
                return Err(Error::invalid_argument("image source options must not set both a url and an image"));
            }
            (_, None) if !pixels.is_empty() => return Err(Error::invalid_argument("pixels require an image layout")),
            (Some(url), None) => Some(crate::ImageSourceContent::Url(text(url, "url")?)),
            (None, Some(image)) => Some(crate::ImageSourceContent::Image(crate::host::style::rgba(
                image.width,
                image.height,
                image.stride,
                pixels,
            )?)),
            (None, None) => None,
        };
        command(reply, handle, |map, reply| map.update_image_source(id, coordinates, content, reply))
    }

    fn update_video_source(handle: u64, input: api::VideoSourceUpdate, reply: Pending<()>) -> Result<(), Error> {
        #[cfg(feature = "video")]
        {
            let update = crate::host::style::video_update(&input)?;
            let id = text(input.source_id, "source_id")?;
            command(reply, handle, |map, reply| map.update_video_source(id, update, reply))
        }
        #[cfg(not(feature = "video"))]
        {
            let _ = (handle, input, reply);
            Err(Error::new(
                mln_style::error::ErrorKind::Unsupported,
                "video source support is not enabled in this build",
            ))
        }
    }
}
