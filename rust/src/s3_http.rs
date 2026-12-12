//! Share S3 request limits and preserve transient errors through object_store retries.

use std::collections::HashMap;
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::task::{Context, Poll};
use std::time::Duration;

use http_body::Body;
use object_store::client::{
    HttpClient, HttpConnector, HttpError, HttpErrorKind, HttpRequest, HttpResponse,
    HttpResponseBody, HttpService, ReqwestConnector,
};
use object_store::ClientOptions;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{sleep_until, Instant};

#[derive(Debug)]
struct Endpoint {
    requests: Arc<Semaphore>,
    resume_at: Mutex<Instant>,
}

impl Endpoint {
    fn shared(url: &str) -> Arc<Self> {
        static ENDPOINTS: OnceLock<Mutex<HashMap<String, Weak<Endpoint>>>> = OnceLock::new();
        let mut endpoints = ENDPOINTS.get_or_init(Mutex::default).lock().unwrap();
        endpoints.retain(|_, state| state.strong_count() > 0);
        if let Some(state) = endpoints.get(url).and_then(Weak::upgrade) {
            return state;
        }
        let state = Arc::new(Self {
            requests: Arc::new(Semaphore::new(8)),
            resume_at: Mutex::new(Instant::now()),
        });
        endpoints.insert(url.to_owned(), Arc::downgrade(&state));
        state
    }

    async fn acquire(&self) -> OwnedSemaphorePermit {
        loop {
            let permit = self
                .requests
                .clone()
                .acquire_owned()
                .await
                .expect("endpoint semaphore remains open");
            let until = *self.resume_at.lock().unwrap();
            if until <= Instant::now() {
                return permit;
            }
            drop(permit);
            sleep_until(until).await;
        }
    }

    fn slow_down(&self, response: &HttpResponse) {
        let delay = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok()?.parse::<u64>().ok())
            .map(|seconds| Duration::from_secs(seconds.min(30)))
            .unwrap_or(Duration::from_millis(100));
        let mut until = self.resume_at.lock().unwrap();
        *until = (*until).max(Instant::now() + delay);
    }
}

// A response can keep streaming after headers arrive. Release on error before
// object_store tries to resume the stream while still holding the failed body.
struct InFlight {
    inner: HttpResponseBody,
    permit: Option<OwnedSemaphorePermit>,
}

impl Body for InFlight {
    type Data = bytes::Bytes;
    type Error = HttpError;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
        let frame = Pin::new(&mut self.inner).poll_frame(cx);
        if matches!(frame, Poll::Ready(None | Some(Err(_)))) || self.inner.is_end_stream() {
            self.permit.take();
        }
        frame
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.inner.size_hint()
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }
}

#[derive(Debug)]
pub(crate) struct Connector {
    endpoint: Arc<Endpoint>,
    exclusive_completions: bool,
}

impl Connector {
    pub(crate) fn new(url: &str, exclusive_completions: bool) -> Self {
        Self {
            endpoint: Endpoint::shared(url),
            exclusive_completions,
        }
    }
}

impl HttpConnector for Connector {
    fn connect(&self, options: &ClientOptions) -> object_store::Result<HttpClient> {
        Ok(HttpClient::new(Service {
            endpoint: self.endpoint.clone(),
            inner: ReqwestConnector::default().connect(options)?,
            exclusive_completions: self.exclusive_completions,
        }))
    }
}

#[derive(Debug)]
struct Service {
    endpoint: Arc<Endpoint>,
    inner: HttpClient,
    exclusive_completions: bool,
}

#[async_trait::async_trait]
impl HttpService for Service {
    async fn call(&self, mut request: HttpRequest) -> Result<HttpResponse, HttpError> {
        let read = matches!(request.method().as_str(), "GET" | "HEAD");
        // object_store 0.14 exposes conditional completion only for server-side copies.
        // Its S3 client adds this header after signing, as we do on the exclusive writer client.
        if self.exclusive_completions
            && request.method() == "POST"
            && request
                .uri()
                .query()
                .is_some_and(|q| q.split('&').any(|p| p.starts_with("uploadId=")))
        {
            request
                .headers_mut()
                .insert("if-none-match", "*".parse().unwrap());
        }
        let head = request.method() == "HEAD";
        let permit = self.endpoint.acquire().await;
        let response = self.inner.execute(request).await?;
        if matches!(response.status().as_u16(), 429 | 503) {
            self.endpoint.slow_down(&response);
        }
        // object_store keeps HTTP status errors in a private type. Preserve
        // transient read failures as public HttpErrors before that conversion.
        if read {
            let status = response.status().as_u16();
            let kind = match status {
                408 | 504 => Some(HttpErrorKind::Timeout),
                429 | 500..=599 => Some(HttpErrorKind::Request),
                _ => None,
            };
            if let Some(kind) = kind {
                return Err(HttpError::new(
                    kind,
                    std::io::Error::other(format!("HTTP {status}")),
                ));
            }
        }
        if head || response.body().is_end_stream() {
            return Ok(response);
        }
        Ok(response.map(|inner| {
            HttpResponseBody::new(InFlight {
                inner,
                permit: Some(permit),
            })
        }))
    }
}
