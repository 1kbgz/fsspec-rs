//! Preserve transient HTTP response categories through object_store's retry errors.

use object_store::client::{
    HttpClient, HttpConnector, HttpError, HttpErrorKind, HttpRequest, HttpResponse, HttpService,
    ReqwestConnector,
};
use object_store::ClientOptions;

#[derive(Debug)]
pub(crate) struct Connector {
    pub(crate) exclusive_completions: bool,
}

impl HttpConnector for Connector {
    fn connect(&self, options: &ClientOptions) -> object_store::Result<HttpClient> {
        Ok(HttpClient::new(Service {
            inner: ReqwestConnector::default().connect(options)?,
            exclusive_completions: self.exclusive_completions,
        }))
    }
}

#[derive(Debug)]
struct Service {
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
        let response = self.inner.execute(request).await?;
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
        Ok(response)
    }
}
