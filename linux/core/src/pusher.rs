use futures_util::future::BoxFuture;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};
use tokio::runtime::Handle;
use url::Url;

/// Posts a JSON body. Gives the status, or what went wrong.
pub type Transport = Arc<dyn Fn(Url, Vec<u8>) -> BoxFuture<'static, Result<u16, String>> + Send + Sync>;

/// How the most recent attempt went.
#[derive(Debug, Clone)]
pub struct Report {
    pub event: &'static str,
    pub status: Option<u16>,
    pub error: Option<String>,
    pub at: Instant,
}

/// Sends state changes to Home Assistant's webhook, in order and one at a time.
///
/// Home Assistant also reads `/state` every minute, so a push that cannot be delivered is retried once and then dropped.
#[derive(Clone)]
pub struct Pusher {
    shared: Arc<Shared>,
    runtime: Handle,
}

struct Shared {
    transport: Transport,
    retry_delay: Duration,
    queue: Mutex<Queue>,
}

#[derive(Default)]
struct Queue {
    pending: VecDeque<Push>,
    draining: bool,
    last: Option<Report>,
}

struct Push {
    url: Url,
    event: &'static str,
    body: Vec<u8>,
}

const MAX_PENDING: usize = 16;

impl Pusher {
    pub fn new(runtime: Handle) -> Self {
        let client = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).timeout(Duration::from_secs(5)).build();
        let post: Transport = Arc::new(move |url, body| {
            let client = client.as_ref().map(Clone::clone).map_err(ToString::to_string);
            Box::pin(async move {
                let request = client?.post(url).header("content-type", "application/json").body(body);
                match request.send().await {
                    Ok(reply) => Ok(reply.status().as_u16()),
                    Err(e) if e.is_timeout() => Err("no answer".into()),
                    // the webhook's address is a secret, and this text is shown
                    Err(e) => Err(cause(&e.without_url())),
                }
            })
        });
        Self::with_transport(runtime, post, Duration::from_secs(2))
    }

    pub fn with_transport(runtime: Handle, transport: Transport, retry_delay: Duration) -> Self {
        Self { shared: Arc::new(Shared { transport, retry_delay, queue: Mutex::default() }), runtime }
    }

    pub fn last(&self) -> Option<Report> {
        self.shared.queue().last.clone()
    }

    pub fn push(&self, url: Url, event: &'static str, body: Vec<u8>) {
        let mut queue = self.shared.queue();
        if queue.pending.len() >= MAX_PENDING {
            queue.pending.pop_front();
        }
        queue.pending.push_back(Push { url, event, body });
        if !std::mem::replace(&mut queue.draining, true) {
            self.runtime.spawn(self.shared.clone().drain());
        }
    }

    /// Button presses use the same transport, but are never retried: a press must not arrive twice.
    pub fn send_once(&self, url: Url, body: Vec<u8>) {
        self.runtime.spawn((self.shared.transport)(url, body));
    }
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn take(&self) -> Option<Push> {
        let mut queue = self.queue();
        let push = queue.pending.pop_front();
        queue.draining = push.is_some();
        push
    }

    async fn drain(self: Arc<Self>) {
        while let Some(push) = self.take() {
            // a 4xx would be refused again, and a newer push already carries newer state
            if self.attempt(&push).await || !self.queue().pending.is_empty() {
                continue;
            }
            tokio::time::sleep(self.retry_delay).await;
            if self.queue().pending.is_empty() {
                self.attempt(&push).await;
            }
        }
    }

    /// Whether Home Assistant has answered for good.
    async fn attempt(&self, push: &Push) -> bool {
        let answer = (self.transport)(push.url.clone(), push.body.clone()).await;
        let error = match &answer {
            Ok(200..=299) => None,
            Ok(status) => Some(format!("HTTP {status}")),
            Err(e) => Some(e.clone()),
        };
        let status = answer.ok();
        self.queue().last = Some(Report { event: push.event, status, error, at: Instant::now() });
        matches!(status, Some(200..=499))
    }
}

/// The innermost reason, which is the one a person can use.
fn cause(error: &dyn std::error::Error) -> String {
    let mut e = error;
    while let Some(inner) = e.source() {
        e = inner;
    }
    e.to_string()
}
