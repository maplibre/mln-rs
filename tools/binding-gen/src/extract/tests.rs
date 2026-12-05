use super::*;
use crate::snapshot::{self, fixtures};

/// What extracting a fixture gives.
enum Expect {
    /// The model in the fixture's `expected.json`.
    Model,
    /// These errors, each found in one line of the output.
    Errors(&'static [&'static str]),
}

#[test]
fn fixture_surfaces_extract_to_their_models_or_errors() {
    let cases = [
        ("surface", Expect::Model),
        (
            "broken_items",
            Expect::Errors(&[
                "items.rs:3:16: the binding surface names items by their own names",
                "items.rs:9:5: each value has an explicit discriminant",
                "items.rs:15:15: an `Option` field has `#[ffi(bit = n)]` unless its type can hold none itself",
                "items.rs:19:12: an item of the binding surface has a doc comment",
                "items.rs:26:12: `logical_size` names a field in Rust's case, which each binding names in its own: \
                 link it, [`logical_size`](Self::logical_size)",
                "items.rs:29:9: `logical_size` names a field in Rust's case",
                "mod.rs:7:1: a module of the binding surface exists on every platform",
            ]),
        ),
        (
            "broken_references",
            Expect::Errors(&[
                "mod.rs:1:1: the surface's `mod.rs` declares its epoch",
                "b.rs:5:12: `Thing` names two items: types and constants share one namespace",
                "a.rs:11:12: `missing` isn't a type of the binding surface",
                "a.rs:17:12: a flags type is a set of an enumeration's values, and `point` is no enumeration",
                "a.rs:28:12: constant `all` names `debug`, which `severity` doesn't have",
                "a.rs:32:8: `a::move_point` takes or returns options `padding`, which are `#[ffi::options(unsized)]`",
                "a.rs:60:12: `settings` holds options `settings`, which cross inside the size of what holds them",
                "a.rs:36:12: `point`: a `point` can't hold none itself: give it `#[ffi(bit = n)]`",
                "a.rs:11:12: the intra-doc link `Nowhere` names no item of the binding surface",
                "a.rs:50:12: constant `any` names `none`, which has no bit with offset 1",
            ]),
        ),
        (
            "broken_names",
            Expect::Errors(&[
                "b.rs:5:12: `Twin` names two items: types and constants share one namespace",
                "c.rs:7:12: the intra-doc link `reset` names a function of each of a and b: link `a::reset`",
                "a.rs:16:12: the C count of the list `statuses` is named for the stem of its plural name",
                "a.rs:16:12: the C count of the list `status` is named for the stem of its plural name",
                "a.rs:25:12: the C mask of `camera_config` is named for the stem of its plural name",
                "b.rs:16:8: `a::reset` and `b::reset_first` both take the C name `mln_a_reset`",
                "a.rs:43:6: `expression` is named like the C receiver of `expression`'s functions, `expression`",
            ]),
        ),
        (
            "broken_passes",
            Expect::Errors(&[
                "a.rs:22:8: `point`: only an object is lent as `&Object`: pass a record by value",
                "a.rs:26:8: an `Option<mode>` parameter has no none of its own: options are their defaults",
                "a.rs:30:8: an `Option<mode>` result has no none of its own: options are their defaults",
                "a.rs:37:6: `work` has methods that take it after a release, so its dispose returns \
                 `Result<Completion<()>, Error>`",
                "a.rs:54:6: `job` has no methods that take it after a release, so its dispose returns `Result<(), \
                 Error>`",
                "a.rs:67:6: `ticket` has a release and a dispose, so no method retires it",
                "a.rs:67:6: `ticket.redeem` retires its object, so it returns no value that lends memory",
                "a.rs:85:12: `permit` is ended by methods with docs of their own, so its doc has no `# Release` \
                 section",
            ]),
        ),
        (
            "broken_delivery",
            Expect::Errors(&[
                "a.rs:18:11: `log_callback`'s stream item `log_message` has the callback's parameters as its fields, \
                 in their order",
                "a.rs:24:11: `code_callback`'s stream item names the `#[ffi::record]` that the stream yields, and \
                 `code_message` isn't one",
                "a.rs:30:11: `other_code_callback` batches its stream's items, so it takes one list of `log_message`",
                "a.rs:36:11: a callback's `rules` is a record or options type that implements the callback, and `mode` \
                 isn't",
                "a.rs:42:12: `code_handler`'s `revoke` names a function of the surface that takes no parameters and \
                 returns no value, and `a::set_code_handler` isn't one",
                "a.rs:49:8: `a::set_code_handler`'s doc names `handler`, whose fields some bindings take as arguments",
                "a.rs:49:8: `a::set_code_handler` takes a stream callback's registration, so it names the stream",
                "a.rs:53:8: `null` is how some bindings write none",
                "a.rs:58:8: `a::clear_codes` takes no stream callback's registration, so it has no stream to name",
                "a.rs:75:12: `limiter_handler` holds the fields of `limiter`'s rules beside its own and those of \
                 every registration, and `queue` is one of those already",
                "a.rs:75:12: `limiter_handler` holds the fields of `limiter`'s rules beside its own and those of \
                 every registration, and `mode` is one of those already",
                "a.rs:86:12: `optional_limiter`'s callback is never none, as `limits` stands in for it when a host \
                 gives no callback",
                "a.rs:86:12: `optional_limiter` holds the fields of `limiter`'s rules beside its own and those of \
                 every registration, and `queue` is one of those already",
                "a.rs:108:8: `a::set_code_picker` takes `code_picking`, whose synchronous callback `code_picker` has \
                 no rules",
                "a.rs:112:12: `pickers.picking` holds a registration, which a function takes, or an options type's \
                 `Option<..>` field without a bit",
                "a.rs:118:12: `watcher` holds a `Wake`, which is only an options field of its own, without a bit",
                "a.rs:124:8: `a::watch` takes or returns a `Wake`, which is only an options field",
                "a.rs:147:8: `a::set_mode_handler` takes `mode_handler`, whose revocation `a::clear_mode_handler` is a \
                 command, so it is a command too",
            ]),
        ),
        (
            "broken_lending",
            Expect::Errors(&[
                "a.rs:9:12: `levels`'s capacity `no_levels` is 0, but a capacity is from 1 to 65535, which every \
                 language can hold inline",
                "a.rs:16:12: `levels`'s capacity names a `#[ffi::constant]` of the surface, and `max_levels` isn't one",
                "a.rs:33:6: `session.names`'s `result_len` list holds values without text, bytes or lists of their own",
                "a.rs:33:6: `session.places`'s `result_len` list holds values without text, bytes or lists of their \
                 own",
                "a.rs:33:6: `session.places`'s `result_len` list holds values of a fixed size, not sized records",
                "a.rs:33:6: `session.finish` returns text, bytes, lists or objects inside a value, which a binding \
                 borrows from the receiver, but it consumes its receiver: take `&self`, or return the text itself",
                "a.rs:48:8: `a::place` returns text, bytes, lists or objects inside a value, which a binding borrows \
                 from the receiver of a method: make it a method, or return the text itself",
            ]),
        ),
    ];
    for (fixture, expect) in cases {
        let dir = fixtures().join(fixture);
        let extracted = extract(&dir, &dir);
        match expect {
            Expect::Model => {
                let api = extracted.unwrap_or_else(|errors| panic!("{fixture}:\n{errors}"));
                snapshot::check_file(&dir.join("expected.json"), &crate::api_json(&api));
            }
            Expect::Errors(messages) => {
                let errors = match extracted {
                    Ok(api) => panic!("{fixture} extracted: {api:?}"),
                    Err(errors) => errors.0,
                };
                for message in messages {
                    assert!(
                        errors.iter().any(|error| error.contains(message)),
                        "{fixture}: no error has `{message}`:\n{}",
                        errors.join("\n")
                    );
                }
                assert_eq!(errors.len(), messages.len(), "{fixture}:\n{}", errors.join("\n"));
            }
        }
    }
}
