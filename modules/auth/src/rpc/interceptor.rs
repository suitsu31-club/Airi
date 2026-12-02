//! [`AuthLayer`]: authenticates every gRPC call and puts its
//! [`Caller`](rebac::Caller) in the request extensions, where
//! `base::rpc::caller` reads it.
//!
//! A tower layer rather than a tonic `Interceptor`: those are synchronous,
//! and authenticating reads Redis and PostgreSQL. The credential comes from
//! `authorization: Bearer <credential>`, which the layer removes, so no
//! handler and no log sees it.
//!
//! | Listener | Without a credential | With an invalid one |
//! |----------|----------------------|---------------------|
//! | `api`    | `UNAUTHENTICATED`    | `UNAUTHENTICATED`   |
//! | `edge`   | passes, no `Caller`  | `UNAUTHENTICATED`   |

use crate::services::authenticate::{Authenticate, Authenticator, Rejection};
use kanau::processor::Processor;
use std::task::{Context, Poll};
use tonic::Status;
use tonic::body::Body;
use tonic::codegen::{BoxFuture, Service, http};

/// The layer of both gRPC listeners.
#[derive(Clone)]
pub struct AuthLayer {
    authenticator: Authenticator,
    required: bool,
}

impl AuthLayer {
    /// The api listener: a call without a credential is `UNAUTHENTICATED`.
    pub const fn required(authenticator: Authenticator) -> Self {
        Self {
            authenticator,
            required: true,
        }
    }

    /// The edge listener: the web server may call without an end user.
    pub const fn optional(authenticator: Authenticator) -> Self {
        Self {
            authenticator,
            required: false,
        }
    }
}

impl<S> tower::Layer<S> for AuthLayer {
    type Service = Authenticated<S>;

    fn layer(&self, inner: S) -> Self::Service {
        Authenticated {
            inner,
            authenticator: self.authenticator.clone(),
            required: self.required,
        }
    }
}

/// The service [`AuthLayer`] wraps around a router.
#[derive(Clone)]
pub struct Authenticated<S> {
    inner: S,
    authenticator: Authenticator,
    required: bool,
}

impl<S, B> Service<http::Request<B>> for Authenticated<S>
where
    S: Service<http::Request<B>, Response = http::Response<Body>> + Clone + Send + 'static,
    S::Future: Send + 'static,
    B: Send + 'static,
{
    type Response = http::Response<Body>;
    type Error = S::Error;
    type Future = BoxFuture<Self::Response, Self::Error>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, mut request: http::Request<B>) -> Self::Future {
        // The clone that was polled ready is the one to call.
        let clone = self.inner.clone();
        let mut inner = std::mem::replace(&mut self.inner, clone);
        let authenticator = self.authenticator.clone();
        let required = self.required;
        Box::pin(async move {
            let presented = bearer(request.headers());
            // Removed, so that no handler and no log sees it.
            request.headers_mut().remove(http::header::AUTHORIZATION);
            let token = match presented {
                Ok(Some(token)) => token,
                Ok(None) if required => {
                    return Ok(Status::unauthenticated("no credential").into_http());
                }
                Ok(None) => return inner.call(request).await,
                Err(reason) => {
                    tracing::debug!(?reason, "rejected an authorization header");
                    return Ok(Status::unauthenticated("invalid credential").into_http());
                }
            };
            match authenticator.process(Authenticate { bearer: token }).await {
                Ok(caller) => {
                    request.extensions_mut().insert(caller);
                    inner.call(request).await
                }
                Err(error) => Ok(Status::from(error).into_http()),
            }
        })
    }
}

/// The credential of an `authorization: Bearer <credential>` header;
/// `None` without the header. `Malformed` for a value that is not visible
/// ASCII, another scheme, or a credential that is empty or holds spaces.
fn bearer(headers: &http::HeaderMap) -> Result<Option<String>, Rejection> {
    let Some(value) = headers.get(http::header::AUTHORIZATION) else {
        return Ok(None);
    };
    let value = value.to_str().map_err(|_| Rejection::Malformed)?;
    let (scheme, credential) = value.split_once(' ').ok_or(Rejection::Malformed)?;
    if !scheme.eq_ignore_ascii_case("bearer")
        || credential.is_empty()
        || credential.contains(|c: char| c.is_ascii_whitespace())
    {
        return Err(Rejection::Malformed);
    }
    Ok(Some(credential.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(value: &[u8]) -> Result<Option<String>, Rejection> {
        let mut headers = http::HeaderMap::new();
        headers.insert(
            http::header::AUTHORIZATION,
            http::HeaderValue::from_bytes(value).unwrap(),
        );
        bearer(&headers)
    }

    #[test]
    fn only_a_bearer_credential_is_read() {
        assert_eq!(bearer(&http::HeaderMap::new()), Ok(None));
        assert_eq!(header(b"Bearer abc"), Ok(Some("abc".into())));
        assert_eq!(header(b"bearer abc"), Ok(Some("abc".into())));
        assert_eq!(header(b"Basic abc"), Err(Rejection::Malformed));
        assert_eq!(header(b"Bearer "), Err(Rejection::Malformed));
        assert_eq!(header(b"Bearer a b"), Err(Rejection::Malformed));
        assert_eq!(header(b"Bearer"), Err(Rejection::Malformed));
        assert_eq!(header("Bearer é".as_bytes()), Err(Rejection::Malformed));
    }
}
