//! A small HTTP client on the service's one worker, for the programs that tell what goes on in the
//! hall.

use http_body_util::{BodyExt, Empty, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::client::conn::http1::{SendRequest, handshake};
use hyper::header::{AUTHORIZATION, HOST, HeaderValue};
use hyper::{Request, Response, StatusCode, Uri};
use hyper_util::rt::TokioIo;
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::task::JoinHandle;
use tokio::time::timeout;

/// They are in the same building, and an answer is a few words.
const SLOW: Duration = Duration::from_secs(3);
/// The longest answer, or one word of an endless one, in bytes.
pub const LONGEST: usize = 65_536;

/// One connection, kept for the next request.
pub struct Connection {
    host: String,
    sender: SendRequest<Empty<Bytes>>,
    driver: JoinHandle<()>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.driver.abort();
    }
}

async fn soon<T>(answer: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    let silent = |_| "no answer in time".to_owned();
    timeout(SLOW, answer).await.map_err(silent)?
}

impl Connection {
    /// `base` is `http://host:port`.
    pub async fn open(base: &str) -> Result<Self, String> {
        let uri: Uri = base.parse().map_err(|_| "this is no address")?;
        let host = uri.host().ok_or("the address has no host")?;
        if uri.scheme_str().is_some_and(|scheme| scheme != "http") {
            return Err("only http is spoken".into());
        }
        let port = uri.port_u16().unwrap_or(80);
        soon(async {
            let stream = TcpStream::connect((host.trim_matches(['[', ']']), port));
            let stream = stream.await.map_err(|e| e.to_string())?;
            let hands = handshake(TokioIo::new(stream)).await;
            let (sender, connection) = hands.map_err(|e| e.to_string())?;
            let driver = tokio::spawn(async move { drop(connection.await) });
            Ok(Self {
                host: format!("{host}:{port}"),
                sender,
                driver,
            })
        })
        .await
    }

    /// Ask for `path`. The body is still to come. An error never tells the key.
    pub async fn get(
        &mut self,
        path: &str,
        key: Option<&str>,
    ) -> Result<Response<Incoming>, String> {
        let mut request = Request::get(path).header(HOST, &self.host);
        if let Some(key) = key {
            let mut key = HeaderValue::from_str(&format!("Bearer {key}"))
                .map_err(|_| "the key cannot be one")?;
            key.set_sensitive(true);
            request = request.header(AUTHORIZATION, key);
        }
        let request = request.body(Empty::new()).map_err(|e| e.to_string())?;
        soon(async {
            self.sender.ready().await.map_err(|e| e.to_string())?;
            let answer = self.sender.send_request(request).await;
            answer.map_err(|e| e.to_string())
        })
        .await
    }

    /// Ask for a short text.
    pub async fn text(&mut self, path: &str) -> Result<(StatusCode, String), String> {
        let answer = self.get(path, None).await?;
        let status = answer.status();
        let body = Limited::new(answer.into_body(), LONGEST).collect();
        let body = soon(async { body.await.map_err(|e| e.to_string()) }).await?;
        Ok((
            status,
            String::from_utf8_lossy(&body.to_bytes()).into_owned(),
        ))
    }
}
