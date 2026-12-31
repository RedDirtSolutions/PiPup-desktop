use crate::props::ProtocolError;
use bytes::Bytes;
use futures_util::future::BoxFuture;
use http_body_util::{BodyExt, Full, Limited};
use hyper::{Response, body::Incoming, service::service_fn};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::Value;
use std::{
    collections::HashMap,
    convert::Infallible,
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};
use tokio::{net::TcpListener, sync::Semaphore};

#[derive(Debug, Clone, Default)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub query: HashMap<String, String>,
    /// Names are lower case.
    pub headers: HashMap<String, String>,
    pub body: Bytes,
    /// Numeric address of the sender, without interface scope or IPv4 mapping.
    pub remote_address: String,
}

impl Request {
    pub fn query(&self, key: &str) -> Option<&str> {
        self.query.get(key).map(String::as_str)
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }
}

#[derive(Debug, Clone)]
pub struct Reply {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn text(status: u16, message: &str) -> Self {
        Self { status, content_type: "text/plain; charset=utf-8", body: message.into() }
    }

    pub fn json(status: u16, value: &Value) -> Self {
        Self { status, content_type: "application/json", body: value.to_string().into_bytes() }
    }

    pub(crate) fn invalid(message: &str) -> Self {
        Self::text(400, &format!("invalid request: {message}"))
    }
}

/// `multipart/form-data`: text fields plus the uploaded snapshot.
#[derive(Default)]
pub(crate) struct MultipartForm {
    pub fields: HashMap<String, String>,
    pub files: HashMap<String, Arc<[u8]>>,
}

impl MultipartForm {
    pub fn parse(body: &[u8], content_type: &str) -> Result<Self, ProtocolError> {
        let wrong = |m: &str| ProtocolError(m.into());
        let boundary = parameter("boundary", content_type).filter(|b| !b.is_empty()).ok_or_else(|| wrong("multipart body without a boundary"))?;
        let delimiter = format!("\r\n--{boundary}").into_bytes();
        // a leading CRLF makes the first delimiter look like every other one
        let data = [b"\r\n", body].concat();
        let mut rest = &data[find(&data, &delimiter).ok_or_else(|| wrong("empty multipart body"))? + delimiter.len()..];
        let mut form = Self::default();
        while let Some(next) = find(rest, &delimiter) {
            let part = &rest[..next];
            rest = &rest[next + delimiter.len()..];
            let split = find(part, b"\r\n\r\n").ok_or_else(|| wrong("malformed multipart part"))?;
            let (head, content) = (String::from_utf8_lossy(&part[..split]), &part[split + 4..]);
            let is_disposition = |l: &&str| l.get(..20).is_some_and(|l| l.eq_ignore_ascii_case("content-disposition:"));
            let disposition = head.split("\r\n").find(is_disposition).unwrap_or("");
            let Some(name) = parameter("name", disposition) else { continue };
            if parameter("filename", disposition).is_some() {
                form.files.insert(name, content.into());
            } else {
                form.fields.insert(name, String::from_utf8_lossy(content).into_owned());
            }
        }
        Ok(form)
    }
}

fn find(data: &[u8], what: &[u8]) -> Option<usize> {
    // a snapshot is megabytes, so look for the first byte before comparing the rest
    let mut from = 0;
    while let Some(at) = data[from..].iter().position(|b| *b == what[0]) {
        if data[from + at..].starts_with(what) {
            return Some(from + at);
        }
        from += at + 1;
    }
    None
}

fn parameter(name: &str, header: &str) -> Option<String> {
    header.split(';').skip(1).find_map(|p| {
        let (key, value) = p.split_once('=')?;
        key.trim().eq_ignore_ascii_case(name).then(|| value.trim_matches([' ', '"', '\t']).to_owned())
    })
}

type Handler = Arc<dyn Fn(Request) -> BoxFuture<'static, Reply> + Send + Sync>;

/// The device's web server. It runs until it is dropped.
pub struct HttpServer {
    port: u16,
    task: tokio::task::AbortHandle,
}

const MAX_BODY: usize = 256 * 1024;
const MAX_UPLOAD: usize = 32 * 1024 * 1024;
const MAX_CONNECTIONS: usize = 64;
/// Longer than Home Assistant keeps idle connections (15 s), so it is never us who closes one just as it is being reused.
const KEEP_ALIVE: Duration = Duration::from_secs(75);

impl HttpServer {
    pub const DEFAULT_PORT: u16 = 7979;

    /// Tries the usual port first, then its neighbours, then any free one. Home Assistant follows the announced port.
    ///
    /// `only_this_pc` is for tests. `handler` is called on any thread.
    pub async fn start(
        preferred_port: u16,
        only_this_pc: bool,
        handler: impl Fn(Request) -> BoxFuture<'static, Reply> + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let neighbours = (0..5).filter_map(|n| preferred_port.checked_add(n)).filter(|p| *p != 0);
        let mut listener = Err(io::ErrorKind::AddrInUse.into());
        for port in neighbours.chain([0]) {
            listener = listen(port, only_this_pc);
            if listener.is_ok() {
                break;
            }
        }
        let listener = listener?;
        let port = listener.local_addr()?.port();
        let task = tokio::spawn(serve(listener, Arc::new(handler))).abort_handle();
        Ok(Self { port, task })
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for HttpServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn listen(port: u16, only_this_pc: bool) -> io::Result<TcpListener> {
    use socket2::{Domain, Protocol, Socket, Type};
    let bind = |address: IpAddr| -> io::Result<TcpListener> {
        let address = SocketAddr::new(address, port);
        let socket = Socket::new(Domain::for_address(address), Type::STREAM, Some(Protocol::TCP))?;
        if address.is_ipv6() {
            socket.set_only_v6(false)?;
        }
        // a restart must not have to wait for the last connections to be forgotten
        socket.set_reuse_address(true)?;
        socket.set_nonblocking(true)?;
        socket.bind(&address.into())?;
        socket.listen(128)?;
        TcpListener::from_std(socket.into())
    };
    if only_this_pc {
        return bind(Ipv4Addr::LOCALHOST.into());
    }
    match bind(Ipv6Addr::UNSPECIFIED.into()) {
        Err(e) if e.kind() != io::ErrorKind::AddrInUse => bind(Ipv4Addr::UNSPECIFIED.into()),
        other => other,
    }
}

async fn serve(listener: TcpListener, handler: Handler) {
    let free = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    // connections end together with the server
    let mut connections = tokio::task::JoinSet::new();
    loop {
        while connections.try_join_next().is_some() {}
        let Ok(permit) = free.clone().acquire_owned().await else { return };
        let (stream, remote) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(_) => {
                // out of file descriptors, most likely; do not spin
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let handler = handler.clone();
        connections.spawn(async move {
            let service = service_fn(move |r| {
                let handler = handler.clone();
                async move { Ok::<_, Infallible>(answer(r, remote.ip(), &handler).await) }
            });
            _ = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(KEEP_ALIVE)
                .serve_connection(TokioIo::new(stream), service)
                .await;
            drop(permit);
        });
    }
}

async fn answer(request: hyper::Request<Incoming>, remote: IpAddr, handler: &Handler) -> Response<Full<Bytes>> {
    let (reply, close) = match read(request, remote).await {
        Ok(request) => (handler(request).await, false),
        Err(refused) => (refused, true),
    };
    let mut response = Response::builder().status(reply.status).header("content-type", reply.content_type);
    if close {
        response = response.header("connection", "close");
    }
    response.body(Full::new(reply.body.into())).unwrap_or_default()
}

async fn read(request: hyper::Request<Incoming>, remote: IpAddr) -> Result<Request, Reply> {
    let too_large = || Reply::text(413, "body too large");
    let (head, body) = request.into_parts();
    let mut headers = HashMap::new();
    for (name, value) in &head.headers {
        let value = String::from_utf8_lossy(value.as_bytes());
        headers.entry(name.as_str().to_owned()).and_modify(|v: &mut String| *v = format!("{v}, {value}")).or_insert_with(|| value.into_owned());
    }
    let upload = headers.get("content-type").is_some_and(|t| t.to_ascii_lowercase().starts_with("multipart/form-data"));
    let most = if upload { MAX_UPLOAD } else { MAX_BODY };
    if headers.get("content-length").and_then(|l| l.parse::<usize>().ok()).is_some_and(|l| l > most) {
        return Err(too_large());
    }
    // nobody may hold a connection by sending a byte now and then
    let body = match tokio::time::timeout(Duration::from_secs(60), Limited::new(body, most).collect()).await {
        Ok(Ok(body)) => body.to_bytes(),
        Ok(Err(e)) if e.is::<http_body_util::LengthLimitError>() => return Err(too_large()),
        _ => return Err(Reply::invalid("bad request")),
    };
    let mut query = HashMap::new();
    for (key, value) in url::form_urlencoded::parse(head.uri.query().unwrap_or("").as_bytes()) {
        query.entry(key.into_owned()).or_insert_with(|| value.into_owned());
    }
    Ok(Request { method: head.method.to_string(), path: head.uri.path().to_owned(), query, headers, body, remote_address: normalized(remote) })
}

/// "10.0.0.5" for 10.0.0.5 and ::ffff:10.0.0.5 alike.
fn normalized(address: IpAddr) -> String {
    address.to_canonical().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multipart_keeps_binary_intact() {
        let image = [0xFF, 0xD8, 13, 10, 45, 45, 0, 13, 10];
        let mut body = b"--B\r\nContent-Disposition: form-data; name=\"title\"\r\n\r\nH\xc3\xa9\r\n--B\r\nContent-Disposition: form-data; name=\"image\"; filename=\"s.jpg\"\r\n\r\n".to_vec();
        body.extend(image);
        body.extend(b"\r\n--B--\r\n");
        let form = MultipartForm::parse(&body, "multipart/form-data; boundary=B").unwrap();
        assert_eq!(form.fields["title"], "Hé");
        assert_eq!(*form.files["image"], image);
        for bad in ["multipart/form-data", "multipart/form-data; boundary=C", "multipart/form-data; boundary="] {
            assert!(MultipartForm::parse(&body, bad).is_err());
        }
    }

    #[test]
    fn addresses_look_the_same_however_they_arrive() {
        assert_eq!(normalized("::ffff:10.0.0.5".parse().unwrap()), "10.0.0.5");
        assert_eq!(normalized("10.0.0.5".parse().unwrap()), "10.0.0.5");
        assert_eq!(normalized("fe80::1".parse().unwrap()), "fe80::1");
    }
}
