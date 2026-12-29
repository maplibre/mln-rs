//! Request ownership and HTTP validation for the host's network transform.

use std::sync::Arc;

use mln_engine::storage::ResourceError;
use mln_engine::storage::resource::Kind;
use mln_engine::storage::resource_transform::{FinishedCallback, Transformed};
use mln_engine::storage::response::Reason;
use mln_rpc::api::events::{Notice, TransformTask};
use mln_rpc::api::resources::{HttpHeader, RequestChanges, TransformAnswer, TransformRequest};
use parking_lot::Mutex;

use crate::host::error::Error;
use crate::host::handles::{HandleKind, HandleTable};
use crate::host::mailbox::Host;
use crate::host::resources;

/// A transform's request that waits for the host's answer.
struct PendingTransform(Mutex<Option<FinishedCallback>>);

impl Drop for PendingTransform {
    fn drop(&mut self) {
        if let Some(finished) = self.0.get_mut().take() {
            finished(Err(ResourceError::new(
                Reason::Other,
                "the resource transform released the request without an answer",
            )));
        }
    }
}

static TRANSFORM_REQUESTS: HandleTable<PendingTransform> = HandleTable::new(HandleKind::ResourceTransformRequest);

/// Ends `request`, which fails it if no answer came first, as
/// `mln_handle_dispose()` does.
pub(crate) fn dispose(request: u64) -> Result<(), Error> {
    TRANSFORM_REQUESTS.retire(request).map(drop)
}

pub(crate) fn transform(host: Host, runtime: u64) -> impl Fn(Kind, &str, FinishedCallback) + Send + Sync + 'static {
    move |kind, url, finished| {
        let pending = Arc::new(PendingTransform(Mutex::new(Some(finished))));
        let Ok(handle) = TRANSFORM_REQUESTS.insert(pending) else { return };
        host.request(
            handle,
            &Notice::TransformRequest(TransformTask {
                request: mln_rpc::api::ResourceTransformRequestHandle(handle),
                input: TransformRequest {
                    runtime: mln_rpc::api::RuntimeHandle(runtime),
                    resource_type: resources::resource_type(kind),
                    url: url.to_owned(),
                },
            }),
            &[],
        );
    }
}

pub(crate) fn answer(handle: u64, answer: TransformAnswer) -> Result<(), Error> {
    // Removing first makes invalid answers terminal too. Drop fails any
    // request still waiting for its callback.
    let pending = TRANSFORM_REQUESTS.remove(handle)?;
    let result = match answer {
        TransformAnswer::Send(changes) => Ok(validate(changes)?),
        TransformAnswer::Fail(error) => Err(resources::failure(error, "resource transform failed")),
    };
    let finished = pending.0.lock().take().ok_or_else(|| Error::invalid_state("transform already answered"))?;
    finished(result);
    Ok(())
}

fn validate(changes: RequestChanges) -> Result<Transformed, Error> {
    if changes.url.as_deref().is_some_and(|url| url.contains('\0')) {
        return Err(Error::invalid_argument("url must not contain embedded NUL"));
    }
    let headers = changes
        .headers
        .into_iter()
        .enumerate()
        .map(|(index, header)| {
            http_header(header).map_err(|error| Error::invalid_argument(format!("header {index}: {}", error.message())))
        })
        .collect::<Result<_, _>>()?;
    Ok(Transformed { url: changes.url.filter(|url| !url.is_empty()), headers })
}

/// Never include a header value in a diagnostic.
fn http_header(HttpHeader { name, value }: HttpHeader) -> Result<(String, String), Error> {
    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)) {
        return Err(Error::invalid_argument("HTTP header name is not a valid field name"));
    }
    if !value.bytes().all(|b| b == b'\t' || (b >= 0x20 && b != 0x7f)) {
        return Err(Error::invalid_argument("HTTP header value contains a disallowed control byte"));
    }
    if crate::is_managed_http_header(&name) {
        return Err(Error::invalid_argument(format!(
            "HTTP header {name:?} is managed by the library or the platform transport"
        )));
    }
    Ok((name, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refused_headers_identify_the_field_without_disclosing_its_value() {
        for (name, value) in [
            ("Bad Name", "secret"),
            ("", "secret"),
            ("Authorization", "secret\r\n"),
            ("range", "secret"),
            ("X", "secret\0"),
        ] {
            let changes = RequestChanges {
                url: None,
                headers: vec![
                    HttpHeader { name: "X-Token".into(), value: "a b".into() },
                    HttpHeader { name: name.into(), value: value.into() },
                ],
            };
            let error = validate(changes).unwrap_err();
            assert!(error.message().starts_with("header 1:"), "{error}");
            assert!(!error.message().contains("secret"), "{error}");
        }
    }
}
