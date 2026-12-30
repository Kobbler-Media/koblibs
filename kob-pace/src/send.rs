use std::time::Duration;

use reqwest::{RequestBuilder, Response, Url};

use crate::{Pace, Paused, Rate};

#[derive(Debug, thiserror::Error)]
pub enum SendError {
    #[error(transparent)]
    Paused(#[from] Paused),
    #[error(transparent)]
    Http(reqwest::Error),
}

/// A site's name for [`Pace`], when it has no better one.
pub fn host(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default();
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_string(),
    }
}

/// Nothing on this machine needs sparing.
pub fn rate_for(url: &Url, rate: Rate) -> Rate {
    match url.host_str() {
        Some("localhost" | "127.0.0.1" | "[::1]") => Rate::UNLIMITED,
        _ => rate,
    }
}

impl Pace {
    /// Sends in turn, under the service's own name or else its host's. An answer of 429 comes
    /// back as the pause it starts. A request with a timeout of its own waits out no pause longer
    /// than that. Errors leave out the address, which can hold a key.
    pub async fn send(
        &self,
        request: RequestBuilder,
        service: Option<&str>,
        rate: Rate,
        patience: Duration,
    ) -> Result<Response, SendError> {
        let http = |error: reqwest::Error| SendError::Http(error.without_url());
        let (client, request) = request.build_split();
        let request = request.map_err(http)?;
        let rate = rate_for(request.url(), rate);
        let patience = request.timeout().map_or(patience, |own| patience.min(*own));
        let service = service.map_or_else(|| host(request.url()), str::to_string);
        self.turn(&service, rate, patience).await?;
        let response = client.execute(request).await.map_err(http)?;
        match self.note(&service, response.status(), response.headers()) {
            Some(paused) => Err(paused.into()),
            None => Ok(response),
        }
    }
}
