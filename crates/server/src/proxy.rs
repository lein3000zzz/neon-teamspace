//! Outgoing HTTP through a proxy, as the standard variables ask, read once as the server
//! starts into [`Proxies`]: `HTTPS_PROXY` for `https` destinations, `HTTP_PROXY` for `http`
//! ones, and `NO_PROXY` for the hosts that stay direct. Each is also read in lowercase, the
//! uppercase name first, and a blank value counts as unset. The clients that reach outside
//! the stack connect through them: the release check, the S3 store, and `https` webhooks to
//! public addresses, as the `webhooks` module says. The updater client never does, and mail
//! is not HTTP.
//!
//! - A proxy is an `http://` URL, port 80 unless it names one, with `user:password@` sent as
//!   `Proxy-Authorization: Basic`. A value without a scheme is taken as `http://`. `https://`
//!   and SOCKS proxies are refused, and the server does not start with one.
//! - Every connection through a proxy is a `CONNECT` tunnel, to `http` destinations as to
//!   `https` ones, so the request inside is the one a direct connection carries, and TLS ends
//!   at the destination, never at the proxy.
//! - `NO_PROXY` lists entries separated by commas, as [`NoProxy`] reads them.
//!
//! Messages and logs name a proxy by its host and port, never by its credentials.

use std::borrow::Cow;
use std::fmt;
use std::io;
use std::net::IpAddr;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ipnet::IpNet;
use neon_domain::settings::Secret;
use percent_encoding::percent_decode_str;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpStream;
use url::{Host, Url};

/// The variables, each name first in capitals, as it wins, then in lowercase.
pub const HTTPS_PROXY: [&str; 2] = ["HTTPS_PROXY", "https_proxy"];
pub const HTTP_PROXY: [&str; 2] = ["HTTP_PROXY", "http_proxy"];
pub const NO_PROXY: [&str; 2] = ["NO_PROXY", "no_proxy"];

/// The most of a proxy's answer to `CONNECT` that is read, until the blank line ending it.
const MAX_ANSWER_HEAD: usize = 8 * 1024;

/// The proxies the variables name, and the hosts that skip them. The default has none, and
/// connects directly.
#[derive(Debug, Clone, Default)]
pub struct Proxies {
    https: Option<Proxy>,
    http: Option<Proxy>,
    bypass: NoProxy,
}

/// A variable that names no proxy the server can use. The messages name the variable, and
/// never its value, which may hold a password.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProxyError {
    #[error("{0} is not a proxy's URL, such as http://proxy.internal:3128")]
    NotAUrl(&'static str),
    #[error(
        "{0}: {1}:// proxies are not supported, only http:// ones; https destinations stay \
         encrypted end to end through those"
    )]
    Scheme(&'static str, String),
}

impl Proxies {
    /// Reads the process's environment.
    ///
    /// # Errors
    ///
    /// When `HTTPS_PROXY` or `HTTP_PROXY` names no proxy the server can use.
    pub fn from_env() -> Result<Self, ProxyError> {
        Self::from_vars(|name| std::env::var(name).ok())
    }

    /// Reads the variables `var` gives.
    ///
    /// # Errors
    ///
    /// As [`Proxies::from_env`].
    pub fn from_vars(var: impl Fn(&str) -> Option<String>) -> Result<Self, ProxyError> {
        let read = |names: [&'static str; 2]| {
            names.into_iter().find_map(|name| {
                var(name)
                    .map(|value| value.trim().to_owned())
                    .filter(|value| !value.is_empty())
                    .map(|value| (name, value))
            })
        };
        let proxy = |names| {
            read(names)
                .map(|(name, value)| Proxy::parse(name, &value))
                .transpose()
        };
        Ok(Self {
            https: proxy(HTTPS_PROXY)?,
            http: proxy(HTTP_PROXY)?,
            bypass: read(NO_PROXY)
                .map(|(_, value)| NoProxy::parse(&value))
                .unwrap_or_default(),
        })
    }

    /// The proxy of `https` destinations, if any.
    pub fn https(&self) -> Option<&Proxy> {
        self.https.as_ref()
    }

    /// The proxy of `http` destinations, if any.
    pub fn http(&self) -> Option<&Proxy> {
        self.http.as_ref()
    }

    /// The hosts that stay direct.
    pub fn bypass(&self) -> &NoProxy {
        &self.bypass
    }

    /// The proxy a connection to `host`, a URL's host as written, goes through for an
    /// `https` destination when `secure`, or an `http` one; `None` to connect directly.
    pub fn proxy_for(&self, secure: bool, host: &str) -> Option<&Proxy> {
        let proxy = if secure {
            self.https.as_ref()
        } else {
            self.http.as_ref()
        }?;
        (!self.bypass.matches(host)).then_some(proxy)
    }

    /// The proxy a request to `url` goes through, as [`Proxies::proxy_for`] has it; `None`
    /// for a URL that is neither `http` nor `https`.
    pub fn for_url(&self, url: &Url) -> Option<&Proxy> {
        let secure = match url.scheme() {
            "https" => true,
            "http" => false,
            _ => return None,
        };
        self.proxy_for(secure, url.host_str()?)
    }

    /// A TCP connection to `host` and `port`, for an `https` destination when `secure`:
    /// through its proxy, or directly when it has none. `host` is a name or an address, an
    /// IPv6 one with or without brackets.
    ///
    /// # Errors
    ///
    /// When the destination, or its proxy, cannot be reached, or the proxy refuses it.
    pub async fn connect(&self, secure: bool, host: &str, port: u16) -> io::Result<TcpStream> {
        match self.proxy_for(secure, host) {
            Some(proxy) => Ok(proxy.tunnel(&authority(host, port)).await?),
            None => TcpStream::connect((unbracketed(host), port)).await,
        }
    }
}

/// An HTTP proxy, which opens tunnels with `CONNECT`.
#[derive(Clone)]
pub struct Proxy {
    /// A name or an address, an IPv6 one without brackets.
    host: String,
    port: u16,
    /// `Basic` and the credentials, for `Proxy-Authorization`.
    authorization: Option<Secret>,
}

impl Proxy {
    /// The proxy of the variable `name`'s value.
    fn parse(name: &'static str, value: &str) -> Result<Self, ProxyError> {
        let value: Cow<'_, str> = if value.contains("://") {
            value.into()
        } else {
            format!("http://{value}").into()
        };
        let url = Url::parse(&value).map_err(|_| ProxyError::NotAUrl(name))?;
        if url.scheme() != "http" {
            return Err(ProxyError::Scheme(name, url.scheme().to_owned()));
        }
        let host = match url.host() {
            Some(Host::Domain(domain)) => domain.to_owned(),
            Some(Host::Ipv4(ip)) => ip.to_string(),
            Some(Host::Ipv6(ip)) => ip.to_string(),
            None => return Err(ProxyError::NotAUrl(name)),
        };
        let authorization = (!url.username().is_empty() || url.password().is_some()).then(|| {
            let user = percent_decode_str(url.username()).decode_utf8_lossy();
            let password = url
                .password()
                .map(|password| percent_decode_str(password).decode_utf8_lossy())
                .unwrap_or_default();
            Secret::new(format!(
                "Basic {}",
                STANDARD.encode(format!("{user}:{password}"))
            ))
        });
        Ok(Self {
            host,
            port: url.port_or_known_default().unwrap_or(80),
            authorization,
        })
    }

    /// Where it listens, `host:port`, as messages name it.
    pub fn address(&self) -> String {
        authority(&self.host, self.port)
    }

    /// Whether it is given credentials.
    pub fn has_credentials(&self) -> bool {
        self.authorization.is_some()
    }

    /// A connection to `target`, `host:port` with an IPv6 host in brackets, through a tunnel
    /// the proxy opens with `CONNECT`. The proxy resolves a name; an address it connects to
    /// as it is.
    ///
    /// # Errors
    ///
    /// When the proxy cannot be reached, refuses the tunnel, or answers something other than
    /// HTTP/1.
    pub async fn tunnel(&self, target: &str) -> Result<TcpStream, TunnelError> {
        let proxy = self.address();
        let mut stream = TcpStream::connect((self.host.as_str(), self.port))
            .await
            .map_err(|source| TunnelError::Unreachable {
                proxy: proxy.clone(),
                source,
            })?;
        // Small writes, such as a TLS handshake's, go out at once, as on a direct connection.
        stream
            .set_nodelay(true)
            .map_err(|source| TunnelError::Unreachable {
                proxy: proxy.clone(),
                source,
            })?;
        let mut head = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n");
        if let Some(authorization) = &self.authorization {
            head.push_str("Proxy-Authorization: ");
            head.push_str(authorization.expose());
            head.push_str("\r\n");
        }
        head.push_str("\r\n");
        stream
            .write_all(head.as_bytes())
            .await
            .map_err(|source| TunnelError::Unreachable {
                proxy: proxy.clone(),
                source,
            })?;
        let (status, more) = answer(&mut stream)
            .await
            .map_err(|why| TunnelError::Protocol {
                proxy: proxy.clone(),
                why,
            })?;
        match status {
            200..=299 if more => Err(TunnelError::Protocol {
                proxy,
                why: "it sent data before the tunnel carried any",
            }),
            200..=299 => Ok(stream),
            407 => Err(TunnelError::Credentials { proxy }),
            status => Err(TunnelError::Refused {
                proxy,
                target: target.to_owned(),
                status,
            }),
        }
    }
}

/// Its address, and whether it has credentials, never what they are.
impl fmt::Debug for Proxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Proxy")
            .field("address", &self.address())
            .field("credentials", &self.has_credentials())
            .finish()
    }
}

/// `http://` and its address, without its credentials.
impl fmt::Display for Proxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "http://{}", self.address())
    }
}

/// Why a tunnel through a proxy did not open. The messages name the proxy by its address.
#[derive(Debug, thiserror::Error)]
pub enum TunnelError {
    #[error("the proxy at {proxy} could not be reached")]
    Unreachable {
        proxy: String,
        #[source]
        source: io::Error,
    },
    #[error(
        "the proxy at {proxy} answered 407: it asks for credentials, or refused those its URL \
         gives"
    )]
    Credentials { proxy: String },
    #[error("the proxy at {proxy} would not connect to {target}: it answered {status}")]
    Refused {
        proxy: String,
        target: String,
        status: u16,
    },
    #[error("the proxy at {proxy} broke the exchange: {why}")]
    Protocol { proxy: String, why: &'static str },
}

impl TunnelError {
    /// Whether another destination through the same proxy would fail the same way.
    pub fn is_the_proxys(&self) -> bool {
        matches!(self, Self::Unreachable { .. } | Self::Credentials { .. })
    }

    /// What went wrong, without the destination, for logs that may not name it.
    pub fn reason(&self) -> Cow<'static, str> {
        match self {
            Self::Unreachable { .. } => "unreachable".into(),
            Self::Credentials { .. } => "407".into(),
            Self::Refused { status, .. } => status.to_string().into(),
            Self::Protocol { why, .. } => (*why).into(),
        }
    }
}

impl From<TunnelError> for io::Error {
    fn from(error: TunnelError) -> Self {
        let kind = match &error {
            TunnelError::Unreachable { source, .. } => source.kind(),
            TunnelError::Credentials { .. } => io::ErrorKind::PermissionDenied,
            TunnelError::Refused { .. } => io::ErrorKind::ConnectionRefused,
            TunnelError::Protocol { .. } => io::ErrorKind::InvalidData,
        };
        io::Error::new(kind, error)
    }
}

/// Reads the proxy's answer to `CONNECT` until the blank line ending its head, and gives its
/// status, and whether more came after the head.
async fn answer(stream: &mut TcpStream) -> Result<(u16, bool), &'static str> {
    let mut head = Vec::new();
    let mut chunk = [0_u8; 1024];
    loop {
        let read = stream
            .read(&mut chunk)
            .await
            .map_err(|_| "reading its answer failed")?;
        if read == 0 {
            return Err("it closed the connection without answering");
        }
        head.extend_from_slice(&chunk[..read]);
        if let Some(end) = head.windows(4).position(|window| window == b"\r\n\r\n") {
            return Ok((status(&head[..end])?, head.len() > end + 4));
        }
        if head.len() > MAX_ANSWER_HEAD {
            return Err("its answer's head is too long");
        }
    }
}

/// The status of an answer's head: `HTTP/1.1 200 Connection established` gives 200.
fn status(head: &[u8]) -> Result<u16, &'static str> {
    const NOT_HTTP: &str = "its answer is not HTTP/1";
    let line = head.split(|&byte| byte == b'\n').next().unwrap_or_default();
    let line = std::str::from_utf8(line).map_err(|_| NOT_HTTP)?;
    let mut parts = line.trim_end_matches('\r').splitn(3, ' ');
    if !parts
        .next()
        .is_some_and(|version| version.starts_with("HTTP/1."))
    {
        return Err(NOT_HTTP);
    }
    parts
        .next()
        .filter(|code| code.len() == 3 && code.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|code| code.parse().ok())
        .ok_or(NOT_HTTP)
}

/// `host:port`, with an IPv6 host in brackets.
fn authority(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// An IPv6 host without its brackets; any other as it is.
fn unbracketed(host: &str) -> &str {
    host.strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(host)
}

/// The hosts `NO_PROXY` keeps direct. Its entries are separated by commas, with spaces
/// around them ignored, each one of:
///
/// - `*`, every host;
/// - a name, such as `example.com`, `.example.com` or `*.example.com`, all three the same:
///   the name itself and every name under it, such as `api.example.com`, but not
///   `notexample.com`; without regard to case or a trailing dot;
/// - an IP address, such as `127.0.0.1`, `::1` or `[::1]`, which a host written as that
///   address matches;
/// - a CIDR range, such as `192.168.0.0/16` or `fd00::/8`, which a host written as an address
///   in it matches.
///
/// A port after an entry, such as `example.com:8080` or `[::1]:8080`, is ignored: the entry
/// matches the host on every port. An entry matches the host as the URL writes it, never the
/// addresses a name resolves to, so a range keeps only hosts written as addresses direct.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoProxy {
    entries: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Entry {
    Every,
    /// Lowercase, without a dot at either end.
    Name(String),
    Address(IpAddr),
    Range(IpNet),
}

impl NoProxy {
    /// The entries of a `NO_PROXY` value; ones that are blank are skipped.
    pub fn parse(value: &str) -> Self {
        Self {
            entries: value.split(',').filter_map(Entry::parse).collect(),
        }
    }

    /// Whether `host`, a URL's host as written, stays direct.
    pub fn matches(&self, host: &str) -> bool {
        let host = unbracketed(host);
        match host.parse::<IpAddr>() {
            Ok(ip) => self.entries.iter().any(|entry| match entry {
                Entry::Every => true,
                Entry::Address(address) => *address == ip,
                Entry::Range(range) => range.contains(&ip),
                Entry::Name(_) => false,
            }),
            Err(_) => {
                let name = host.trim_end_matches('.').to_ascii_lowercase();
                self.entries.iter().any(|entry| match entry {
                    Entry::Every => true,
                    Entry::Name(entry) => {
                        name == *entry
                            || name
                                .strip_suffix(entry.as_str())
                                .is_some_and(|before| before.ends_with('.'))
                    }
                    Entry::Address(_) | Entry::Range(_) => false,
                })
            }
        }
    }
}

/// Its entries as they are matched, separated by commas.
impl fmt::Display for NoProxy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (at, entry) in self.entries.iter().enumerate() {
            if at > 0 {
                f.write_str(",")?;
            }
            match entry {
                Entry::Every => f.write_str("*")?,
                Entry::Name(name) => f.write_str(name)?,
                Entry::Address(address) => write!(f, "{address}")?,
                Entry::Range(range) => write!(f, "{range}")?,
            }
        }
        Ok(())
    }
}

impl Entry {
    fn parse(raw: &str) -> Option<Self> {
        let raw = raw.trim();
        if raw.is_empty() {
            return None;
        }
        if raw == "*" {
            return Some(Self::Every);
        }
        if let Ok(range) = raw.parse::<IpNet>() {
            return Some(Self::Range(range));
        }
        if let Ok(address) = raw.parse::<IpAddr>() {
            return Some(Self::Address(address));
        }
        // [::1] or [::1]:8080.
        if let Some(inner) = raw.strip_prefix('[') {
            let (address, _) = inner.split_once(']')?;
            return address.parse().ok().map(Self::Address);
        }
        // A name or an IPv4 address, and a port, which is ignored.
        let host = match raw.rsplit_once(':') {
            Some((host, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => {
                host
            }
            _ => raw,
        };
        if let Ok(address) = host.parse::<IpAddr>() {
            return Some(Self::Address(address));
        }
        let name = host
            .strip_prefix("*.")
            .or_else(|| host.strip_prefix('.'))
            .unwrap_or(host)
            .trim_end_matches('.')
            .to_ascii_lowercase();
        (!name.is_empty()).then_some(Self::Name(name))
    }
}

#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;
