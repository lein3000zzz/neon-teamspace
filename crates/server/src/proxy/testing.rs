//! For tests: an HTTP proxy on this machine's loopback that opens `CONNECT` tunnels to one
//! address whatever they name, keeping the head of each request, and a TLS front that ends
//! TLS for a name before another address.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio_rustls::rustls::{ClientConfig, ServerConfig};

use super::Proxies;

/// The head of a request the proxy got.
#[derive(Debug, Clone)]
pub(crate) struct Asked {
    pub(crate) method: String,
    /// What it asked to connect to, such as `api.github.com:443`.
    pub(crate) target: String,
    /// Its headers, the names in lowercase.
    pub(crate) headers: Vec<(String, String)>,
}

impl Asked {
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(had, _)| had == name)
            .map(|(_, value)| value.as_str())
    }
}

struct Shared {
    /// Where every tunnel goes.
    to: SocketAddr,
    /// The `Proxy-Authorization` it asks for, if any.
    authorization: Option<String>,
    /// An answer it gives every request instead of a tunnel.
    answer: Mutex<Option<Vec<u8>>>,
    asked: Mutex<Vec<Asked>>,
}

/// An HTTP proxy that tunnels to one address; see the module docs.
pub(crate) struct TestProxy {
    addr: SocketAddr,
    shared: Arc<Shared>,
    task: JoinHandle<()>,
}

impl TestProxy {
    /// A proxy that tunnels every `CONNECT` to `to`.
    pub(crate) async fn start(to: SocketAddr) -> Self {
        Self::spawn(to, None).await
    }

    /// One that asks for `user` and `password` first, and answers 407 without them.
    pub(crate) async fn with_credentials(to: SocketAddr, user: &str, password: &str) -> Self {
        use base64::Engine as _;
        let encoded =
            base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"));
        Self::spawn(to, Some(format!("Basic {encoded}"))).await
    }

    async fn spawn(to: SocketAddr, authorization: Option<String>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a free port");
        let addr = listener.local_addr().expect("bound");
        let shared = Arc::new(Shared {
            to,
            authorization,
            answer: Mutex::new(None),
            asked: Mutex::new(Vec::new()),
        });
        let serving = Arc::clone(&shared);
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::spawn(serve(stream, Arc::clone(&serving)));
            }
        });
        Self { addr, shared, task }
    }

    /// Answers every request with `raw`, its bytes as they are, and opens no tunnel.
    pub(crate) fn answer(&self, raw: &[u8]) {
        *self.shared.answer.lock().expect("lock") = Some(raw.to_vec());
    }

    /// Its URL, `http://` and its address.
    pub(crate) fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Its address.
    pub(crate) fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// The heads of the requests it got, in order.
    pub(crate) fn asked(&self) -> Vec<Asked> {
        self.shared.asked.lock().expect("lock").clone()
    }

    /// [`Proxies`] with this proxy for both kinds of destination, `NO_PROXY` set to
    /// `no_proxy`.
    pub(crate) fn proxies(&self, no_proxy: &str) -> Proxies {
        let url = self.url();
        Proxies::from_vars(|name| match name {
            "HTTPS_PROXY" | "HTTP_PROXY" => Some(url.clone()),
            "NO_PROXY" => Some(no_proxy.to_owned()),
            _ => None,
        })
        .expect("the proxy's URL")
    }
}

impl Drop for TestProxy {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Reads a request's head, keeps it, and tunnels, answers as told, or asks for credentials.
async fn serve(mut client: TcpStream, shared: Arc<Shared>) {
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        match client.read(&mut byte).await {
            Ok(1) => head.push(byte[0]),
            _ => return,
        }
    }
    let text = String::from_utf8_lossy(&head).into_owned();
    let mut lines = text.split("\r\n");
    let mut request = lines.next().unwrap_or_default().split(' ');
    let asked = Asked {
        method: request.next().unwrap_or_default().to_owned(),
        target: request.next().unwrap_or_default().to_owned(),
        headers: lines
            .filter_map(|line| line.split_once(':'))
            .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
            .collect(),
    };
    let authorized = shared
        .authorization
        .as_deref()
        .is_none_or(|wanted| asked.header("proxy-authorization") == Some(wanted));
    shared.asked.lock().expect("lock").push(asked);
    let answer = shared.answer.lock().expect("lock").clone();
    if let Some(answer) = answer {
        let _ = client.write_all(&answer).await;
        return;
    }
    if !authorized {
        let _ = client
            .write_all(
                b"HTTP/1.1 407 Proxy Authentication Required\r\n\
                  Proxy-Authenticate: Basic realm=\"test\"\r\nContent-Length: 0\r\n\r\n",
            )
            .await;
        return;
    }
    let Ok(mut upstream) = TcpStream::connect(shared.to).await else {
        let _ = client
            .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
            .await;
        return;
    };
    if client
        .write_all(b"HTTP/1.1 200 Connection established\r\n\r\n")
        .await
        .is_err()
    {
        return;
    }
    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
}

/// Ends TLS for a name, with a certificate of its own, before another address.
pub(crate) struct TlsFront {
    addr: SocketAddr,
    task: JoinHandle<()>,
}

impl TlsFront {
    /// A front for `name` before `to`, and a client configuration that trusts it beside the
    /// web PKI's roots.
    pub(crate) async fn start(name: &str, to: SocketAddr) -> (Self, ClientConfig) {
        let made = rcgen::generate_simple_self_signed(vec![name.to_owned()]).expect("a cert");
        let der = CertificateDer::from(made.cert.der().to_vec());
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der()));
        let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
        let server = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("versions")
            .with_no_client_auth()
            .with_single_cert(vec![der.clone()], key)
            .expect("a server config");
        let acceptor = TlsAcceptor::from(Arc::new(server));
        let mut client = crate::tls::client_config(&[der]);
        client.alpn_protocols = vec![b"http/1.1".to_vec()];

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a free port");
        let addr = listener.local_addr().expect("bound");
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let acceptor = acceptor.clone();
                tokio::spawn(async move {
                    let Ok(mut tls) = acceptor.accept(stream).await else {
                        return;
                    };
                    let Ok(mut upstream) = TcpStream::connect(to).await else {
                        return;
                    };
                    let _ = tokio::io::copy_bidirectional(&mut tls, &mut upstream).await;
                });
            }
        });
        (Self { addr, task }, client)
    }

    pub(crate) fn addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for TlsFront {
    fn drop(&mut self) {
        self.task.abort();
    }
}
