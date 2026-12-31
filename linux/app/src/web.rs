//! Requests to the addresses a sender puts in a popup.

use bytes::Bytes;
use percent_encoding::percent_decode_str;
use std::{sync::LazyLock, time::Duration};
use tokio::runtime::Runtime;
use url::Url;

/// Where everything that waits for the network runs. The rest of the app lives on GTK's thread.
pub static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("network").enable_all().build().expect("threads can be started")
});

/// Never answers from a cache: a snapshot has to be the current one.
static CLIENT: LazyLock<reqwest::Client> =
    LazyLock::new(|| reqwest::Client::builder().connect_timeout(Duration::from_secs(10)).build().expect("the web client can be made"));

const MAX_PICTURE: usize = 32 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(10);

/// An address without the login that was in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Address {
    pub url: Url,
    pub login: Option<(String, String)>,
}

impl Address {
    /// Takes apart addresses such as `rtsp://user:pass@camera/`.
    pub fn parse(text: &str, schemes: &[&str]) -> Option<Self> {
        let mut url = Url::parse(text.trim()).ok()?;
        if !schemes.contains(&url.scheme()) || !url.has_host() {
            return None;
        }
        let plain = |s: &str| percent_decode_str(s).decode_utf8_lossy().into_owned();
        let login = (!url.username().is_empty() || url.password().is_some()).then(|| (plain(url.username()), plain(url.password().unwrap_or(""))));
        url.set_username("").ok()?;
        url.set_password(None).ok()?;
        Some(Self { url, login })
    }

    pub fn web(text: &str) -> Option<Self> {
        Self::parse(text, &["http", "https"])
    }

    /// The login goes into a header.
    pub fn request(&self, method: reqwest::Method) -> reqwest::RequestBuilder {
        let request = CLIENT.request(method, self.url.clone()).header("Cache-Control", "no-cache");
        match &self.login {
            Some((user, password)) => request.basic_auth(user, Some(password)),
            None => request,
        }
    }
}

/// Runs something that needs the network, from GTK's thread.
pub async fn on_network<T: Send + 'static>(work: impl Future<Output = T> + Send + 'static) -> Option<T> {
    RUNTIME.spawn(work).await.ok()
}

pub async fn fetch(text: &str) -> Option<Bytes> {
    let request = Address::web(text)?.request(reqwest::Method::GET).timeout(TIMEOUT);
    on_network(async move { read(request.send().await.ok()?.error_for_status().ok()?).await }).await?
}

async fn read(mut reply: reqwest::Response) -> Option<Bytes> {
    let mut data = Vec::new();
    while let Some(part) = reply.chunk().await.ok()? {
        if data.len() + part.len() > MAX_PICTURE {
            return None;
        }
        data.extend_from_slice(&part);
    }
    Some(data.into())
}

/// Hands a camera's offer to its server and returns the answer, or what is wrong.
pub async fn exchange_offer(address: Address, offer: String) -> Result<String, String> {
    let request = address.request(reqwest::Method::POST).timeout(TIMEOUT).header("Content-Type", "application/sdp").body(offer);
    let answer = async move {
        let reply = request.send().await.map_err(|e| words(&e))?;
        if !reply.status().is_success() {
            return Err(format!("HTTP {}", reply.status().as_u16()));
        }
        reply.text().await.map_err(|e| words(&e))
    };
    on_network(answer).await.unwrap_or_else(|| Err("no answer".into()))
}

pub fn words(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "no answer".into()
    } else if error.is_connect() {
        "the server cannot be reached".into()
    } else {
        "the connection broke".into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logins_leave_the_address() {
        let a = Address::web("http://cam:p%40ss@host:81/x?y=1").unwrap();
        assert_eq!((a.url.as_str(), a.login), ("http://host:81/x?y=1", Some(("cam".into(), "p@ss".into()))));
        assert_eq!(Address::web("http://host/").unwrap().login, None);
        assert_eq!(Address::web("file:///etc/passwd"), None);
        assert_eq!(Address::web("nonsense"), None);
        let camera = Address::parse("rtsp://admin:a%3Ab@10.0.0.2:554/live", &["rtsp"]).unwrap();
        assert_eq!((camera.url.as_str(), camera.login.unwrap().1.as_str()), ("rtsp://10.0.0.2:554/live", "a:b"));
    }
}
