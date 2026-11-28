//! The [`Mailer`] port over SMTP, with lettre's SMTP client on rustls.
//!
//! The mail settings are read again for every mail, so a change on the admin page applies
//! to the next one. TLS is 1.2 or later, and the server's certificate is always checked
//! against the bundled Mozilla roots: `starttls` refuses a server that does not offer
//! STARTTLS rather than going on in the clear, and `tls` speaks TLS from the first byte. A
//! password never goes over a plain connection to another host: a settings rule refuses
//! saving that, and each send checks it again, as saved values that break a rule only warn
//! when the server starts.
//!
//! A send goes step by step: connecting, to each of the host's addresses in turn; the TLS
//! handshake; the greeting; STARTTLS; signing in, by PLAIN or LOGIN, the mechanisms lettre
//! has for a password; and handing the mail over. Each step before the hand-over has
//! [`STEP_TIMEOUT`] to finish, the hand-over [`HAND_OVER_TIMEOUT`], and the whole send
//! [`SEND_TIMEOUT`]. A failure says, in plain words, which step failed and why: the
//! certificate's fault, the mechanisms the server offers instead, the greeting it refused.
//! The greeting names this end of the connection by its address, as `EHLO [192.0.2.10]`, as
//! RFC 5321 asks of a client without a name of its own: the public URL's host names the web
//! front, which may sit elsewhere, and servers that check the name look up a host name but
//! take an address.
//!
//! A mail server's permanent refusal of the recipient or the mail, a 55x answer while the
//! mail is handed over, is [`SendError::Rejected`], which ends the mail's job. Everything
//! else is retried, a refused greeting or sign-in among them, as fixing the settings or the
//! server lets the mail go. Errors carry what the server answered, on one line, with the
//! addresses in it redacted, and never the password.

use std::error::Error;
use std::fmt;
use std::io;
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::str::FromStr as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use lettre::Address;
use lettre::message::header::{Header, HeaderName, HeaderValue};
use lettre::message::{Mailbox, MultiPart};
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::transport::smtp::client::{
    AsyncSmtpConnection, AsyncTokioStream, Certificate, TlsParameters, TlsVersion,
};
use lettre::transport::smtp::commands::Ehlo;
use lettre::transport::smtp::extension::ClientId;
use lettre::transport::smtp::response::{Category, Response, Severity};
use neon_app::mail::compose::one_line;
use neon_app::mail::{Mailer, Outgoing, SendError};
use neon_app::settings::{INSTANCE_NAME, SettingsService, mail as keys};
use neon_domain::duration;
use neon_domain::mail::{Security, may_sign_in};
use neon_domain::settings::Secret;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::time::timeout;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName};
use tokio_rustls::rustls::{self, AlertDescription, CertificateError};
use tracing::debug;
use uuid::Uuid;

use crate::tls;

/// How long each step of a send before the hand-over may take: looking the host up,
/// connecting to one address, the TLS handshake, the greeting, STARTTLS, and signing in.
const STEP_TIMEOUT: Duration = Duration::from_secs(30);

/// How long handing the mail over may take, from `MAIL FROM` to the server's answer after
/// the mail's last line. A server may check a mail at length before it answers, and one
/// given up on while it does may deliver the mail all the same, so the next try would send it
/// twice. RFC 5321 asks a client to wait 10 minutes for that answer, longer than a job's run
/// may take, so this waits as long as [`SEND_TIMEOUT`] leaves room for.
const HAND_OVER_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// How long a whole send may take: less than the job worker gives a run, so a send that runs
/// out of time is recorded as failed, with why, rather than cancelled without a word.
const SEND_TIMEOUT: Duration = Duration::from_secs(9 * 60);

/// How long the goodbye, `QUIT`, may take once a send is over, its mail taken or not.
const QUIT_TIMEOUT: Duration = Duration::from_secs(5);

/// The mechanisms Neon signs in by, the first the server offers: lettre's for a password.
const MECHANISMS: [Mechanism; 2] = [Mechanism::Plain, Mechanism::Login];

/// The most of a server's answer an error keeps.
const MAX_ANSWER: usize = 300;

/// Sends mail through the SMTP server the settings name.
pub struct SmtpMailer {
    settings: Arc<SettingsService>,
    /// [`STEP_TIMEOUT`]; tests shorten it, as they do the next two.
    timeout: Duration,
    /// [`HAND_OVER_TIMEOUT`].
    hand_over: Duration,
    /// [`SEND_TIMEOUT`].
    deadline: Duration,
    /// Certificates trusted beside the bundled roots. Only tests add any.
    roots: Vec<CertificateDer<'static>>,
}

impl SmtpMailer {
    pub fn new(settings: Arc<SettingsService>) -> Self {
        Self {
            settings,
            timeout: STEP_TIMEOUT,
            hand_over: HAND_OVER_TIMEOUT,
            deadline: SEND_TIMEOUT,
            roots: Vec::new(),
        }
    }

    fn config(&self) -> Result<Config, SendError> {
        let settings = self.settings.current();
        let not_set = |what: &str| Err(SendError::NotConfigured(what.to_owned()));
        if !*settings.get(keys::ENABLED) {
            return not_set("mail.enabled is off");
        }
        let host = settings.get(keys::HOST);
        if host.is_empty() {
            return not_set("mail.host is not set");
        }
        let from = settings.get(keys::FROM);
        if from.is_empty() {
            return not_set("mail.from is not set");
        }
        let from = Address::from_str(from)
            .map_err(|_| failed("mail.from is not an address mail servers take"))?;
        let from_name = match settings.get(keys::FROM_NAME) {
            "" => settings.get(INSTANCE_NAME),
            name => name,
        };
        let security = Security::parse(settings.get(keys::TLS)).unwrap_or(Security::DEFAULT);
        let username = settings.get(keys::USERNAME);
        if !username.is_empty() && !may_sign_in(security, host) {
            return not_set(
                "mail.tls is none, so the password would cross the network in the clear: use \
                 starttls or tls",
            );
        }
        Ok(Config {
            host: host.to_owned(),
            port: u16::try_from(*settings.get(keys::PORT))
                .map_err(|_| failed("mail.port is not a port"))?,
            security,
            username: username.to_owned(),
            password: settings.get(keys::PASSWORD).clone(),
            from: Mailbox::new(Some(one_line(from_name)), from),
        })
    }

    /// The conversation with the mail server, from connecting to handing the mail over.
    async fn deliver(&self, config: &Config, message: &lettre::Message) -> Result<(), SendError> {
        let host = config.host.as_str();
        let (tcp, peer) = self.connect(host, config.port).await?;
        let hello = match tcp.local_addr() {
            Ok(local) => literal(local.ip()),
            Err(error) => return Err(failed(format!("the connection to {host} ended: {error}"))),
        };
        let spoke = Arc::new(AtomicBool::new(false));
        let stream: Box<dyn AsyncTokioStream> = match config.security {
            Security::Tls => {
                let tls = self.handshake(host, tcp).await?;
                Box::new(Watched::new(tls, peer, Arc::clone(&spoke)))
            }
            Security::StartTls | Security::None => {
                Box::new(Watched::new(tcp, peer, Arc::clone(&spoke)))
            }
        };
        let within = duration::format(self.timeout);
        let greeted = timeout(
            self.timeout,
            AsyncSmtpConnection::connect_with_transport(stream, &hello),
        )
        .await;
        // Nothing is written before the server's greeting, and EHLO is written after it.
        let after_greeting = spoke.load(Ordering::Relaxed);
        let mut connection = match greeted {
            Ok(Ok(connection)) => connection,
            Ok(Err(error)) if after_greeting => {
                return Err(failed(format!(
                    "the mail server refused the greeting EHLO {hello}: {}",
                    said(&error)
                )));
            }
            Ok(Err(error)) => {
                return Err(failed(format!(
                    "the mail server turned the connection away: {}",
                    said(&error)
                )));
            }
            Err(_) if after_greeting => {
                return Err(failed(format!(
                    "the mail server did not answer EHLO within {within}"
                )));
            }
            Err(_) if config.security == Security::Tls => {
                return Err(failed(format!(
                    "the mail server sent no greeting within {within}"
                )));
            }
            Err(_) => {
                return Err(failed(format!(
                    "the mail server sent no greeting within {within}: if it speaks TLS from \
                     the first byte, as on port 465, set mail.tls to tls"
                )));
            }
        };
        if config.security == Security::StartTls {
            self.start_tls(&mut connection, host, &hello).await?;
        }
        if !config.username.is_empty() {
            self.sign_in(&mut connection, &hello, config).await?;
        }
        let envelope = message.envelope();
        let raw = message.formatted();
        match timeout(self.hand_over, connection.send(envelope, &raw)).await {
            Ok(Ok(_)) => {
                quit(&mut connection).await;
                Ok(())
            }
            Ok(Err(error)) => Err(refusal(&error)),
            Err(_) => Err(failed(format!(
                "the mail server did not take the mail within {}",
                duration::format(self.hand_over)
            ))),
        }
    }

    /// A connection to `host` on `port`, at the first of its addresses that takes one, and
    /// that address. Each address has the step's time; the error names every one tried.
    async fn connect(&self, host: &str, port: u16) -> Result<(TcpStream, SocketAddr), SendError> {
        let within = duration::format(self.timeout);
        let addresses: Vec<SocketAddr> =
            match timeout(self.timeout, tokio::net::lookup_host((host, port))).await {
                Ok(Ok(found)) => found.collect(),
                Ok(Err(error)) => {
                    return Err(failed(format!(
                        "could not look up {host}: {}",
                        answer(&error)
                    )));
                }
                Err(_) => return Err(failed(format!("could not look up {host} within {within}"))),
            };
        let mut tried = Vec::with_capacity(addresses.len());
        for address in addresses {
            match timeout(self.timeout, TcpStream::connect(address)).await {
                Ok(Ok(stream)) => {
                    // Nagle would hold the end of the mail until the server acknowledged the
                    // rest.
                    stream.set_nodelay(true).map_err(|error| {
                        failed(format!("the connection to {address} ended: {error}"))
                    })?;
                    return Ok((stream, address));
                }
                Ok(Err(error)) => tried.push(unreachable(address, &error)),
                Err(_) => tried.push(format!("{address} did not answer within {within}")),
            }
        }
        if tried.is_empty() {
            return Err(failed(format!(
                "could not look up {host}: it has no address"
            )));
        }
        Err(failed(format!(
            "could not connect to {host} port {port}: {}",
            tried.join("; ")
        )))
    }

    /// TLS from the first byte over `tcp`, its certificate checked for `host`.
    async fn handshake(
        &self,
        host: &str,
        tcp: TcpStream,
    ) -> Result<TlsStream<TcpStream>, SendError> {
        let name = ServerName::try_from(host.to_owned()).map_err(|_| {
            failed(format!(
                "{host} is not a name a certificate can be checked for"
            ))
        })?;
        let connector = TlsConnector::from(Arc::new(tls::client_config(&self.roots)));
        match timeout(self.timeout, connector.connect(name, tcp)).await {
            Ok(Ok(stream)) => Ok(stream),
            Ok(Err(error)) => {
                let why = match tls_cause(&error) {
                    Some(cause) => explain(cause, host, Security::Tls),
                    None if error.kind() == io::ErrorKind::UnexpectedEof => {
                        "the mail server closed the connection".to_owned()
                    }
                    None => answer(&error),
                };
                Err(failed(format!("the TLS handshake failed: {why}")))
            }
            Err(_) => Err(failed(format!(
                "the mail server did not finish the TLS handshake within {}",
                duration::format(self.timeout)
            ))),
        }
    }

    /// Upgrades the connection with STARTTLS, or ends it unused when the server does not
    /// offer it, so nothing more goes in the clear.
    async fn start_tls(
        &self,
        connection: &mut AsyncSmtpConnection,
        host: &str,
        hello: &ClientId,
    ) -> Result<(), SendError> {
        if !connection.can_starttls() {
            quit(connection).await;
            return Err(failed(
                "the mail server does not offer STARTTLS, so nothing was sent: if it speaks TLS \
                 from the first byte, as on port 465, set mail.tls to tls",
            ));
        }
        let parameters = self.tls_parameters(host)?;
        match timeout(self.timeout, connection.starttls(parameters, hello)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(failed(match tls_cause(&error) {
                Some(cause) => format!(
                    "the TLS handshake failed: {}",
                    explain(cause, host, Security::StartTls)
                ),
                None => format!("STARTTLS failed: {}", said(&error)),
            })),
            Err(_) => Err(failed(format!(
                "the mail server did not finish STARTTLS within {}",
                duration::format(self.timeout)
            ))),
        }
    }

    /// lettre's TLS for STARTTLS, as [`tls::client_config`] has it for TLS from the start.
    fn tls_parameters(&self, host: &str) -> Result<TlsParameters, SendError> {
        let mut builder = TlsParameters::builder(host.to_owned());
        for root in &self.roots {
            let root =
                Certificate::from_der(root.to_vec()).map_err(|error| failed(answer(&error)))?;
            builder = builder.add_root_certificate(root);
        }
        builder
            .set_min_tls_version(TlsVersion::Tlsv12)
            .build_rustls()
            .map_err(|error| failed(answer(&error)))
    }

    /// Signs in by the first of [`MECHANISMS`] the server offers. lettre keeps only the
    /// mechanisms it has from the server's answer to EHLO, so a server that offers neither is
    /// asked again, for the error to name what it offers.
    async fn sign_in(
        &self,
        connection: &mut AsyncSmtpConnection,
        hello: &ClientId,
        config: &Config,
    ) -> Result<(), SendError> {
        if connection
            .server_info()
            .get_auth_mechanism(&MECHANISMS)
            .is_none()
        {
            let offered =
                match timeout(self.timeout, connection.command(Ehlo::new(hello.clone()))).await {
                    Ok(Ok(reply)) => Some(offered(&reply)),
                    Ok(Err(_)) | Err(_) => None,
                };
            quit(connection).await;
            return Err(failed(not_offered(offered.as_deref())));
        }
        let credentials =
            Credentials::new(config.username.clone(), config.password.expose().to_owned());
        match timeout(self.timeout, connection.auth(&MECHANISMS, &credentials)).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(error)) => Err(failed(format!(
                "the mail server refused the sign-in: {}",
                said(&error)
            ))),
            Err(_) => Err(failed(format!(
                "the mail server did not answer the sign-in within {}",
                duration::format(self.timeout)
            ))),
        }
    }
}

#[async_trait]
impl Mailer for SmtpMailer {
    async fn send(&self, mail: &Outgoing) -> Result<(), SendError> {
        let config = self.config()?;
        let message = message(&config, mail)?;
        let started = Instant::now();
        timeout(self.deadline, self.deliver(&config, &message))
            .await
            .map_err(|_| {
                failed(format!(
                    "the send did not finish within {}: no one step ran out of time, but \
                     together they took too long",
                    duration::format(self.deadline)
                ))
            })??;
        debug!(
            host = %config.host,
            took_ms = started.elapsed().as_secs_f64() * 1000.0,
            "the mail server took the mail"
        );
        Ok(())
    }
}

/// The mail settings of one send.
struct Config {
    host: String,
    port: u16,
    security: Security,
    username: String,
    password: Secret,
    from: Mailbox,
}

/// The connection's stream as lettre takes it, noting when anything is first written: lettre
/// writes nothing before the server's greeting, and EHLO right after it.
struct Watched<S> {
    inner: S,
    peer: SocketAddr,
    spoke: Arc<AtomicBool>,
}

impl<S> Watched<S> {
    fn new(inner: S, peer: SocketAddr, spoke: Arc<AtomicBool>) -> Self {
        Self { inner, peer, spoke }
    }
}

impl<S> fmt::Debug for Watched<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Watched")
            .field("peer", &self.peer)
            .finish_non_exhaustive()
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Watched<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_read(cx, buf)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Watched<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        self.spoke.store(true, Ordering::Relaxed);
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

impl<S> AsyncTokioStream for Watched<S>
where
    S: AsyncRead + AsyncWrite + Send + Sync + Unpin,
{
    fn peer_addr(&self) -> io::Result<SocketAddr> {
        Ok(self.peer)
    }
}

/// The greeting's name for this end of a connection from `address`: an address literal, as
/// `[192.0.2.10]` or `[IPv6:2001:db8::10]`.
fn literal(address: IpAddr) -> ClientId {
    match address {
        IpAddr::V4(v4) => ClientId::Ipv4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => ClientId::Ipv4(v4),
            None => ClientId::Ipv6(v6),
        },
    }
}

/// Says goodbye with `QUIT`, as lettre's own transport does, and closes the connection,
/// waiting [`QUIT_TIMEOUT`] at most for the server's answer: the send is over either way.
async fn quit(connection: &mut AsyncSmtpConnection) {
    let _ = timeout(QUIT_TIMEOUT, connection.abort()).await;
}

/// Why `address` took no connection, in a few words.
fn unreachable(address: SocketAddr, error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::ConnectionRefused => format!("{address} refused the connection"),
        io::ErrorKind::NetworkUnreachable | io::ErrorKind::HostUnreachable => {
            format!("{address} cannot be reached from this machine's network")
        }
        _ => format!("{address}: {}", answer(error)),
    }
}

/// The TLS error among `error`'s causes. An [`io::Error`] wrapping one does not give it as
/// its source, so each is opened.
fn tls_cause<'e>(error: &'e (dyn Error + 'static)) -> Option<&'e rustls::Error> {
    let mut next = Some(error);
    while let Some(cause) = next {
        if let Some(tls) = cause.downcast_ref::<rustls::Error>() {
            return Some(tls);
        }
        let wrapped = cause
            .downcast_ref::<io::Error>()
            .and_then(io::Error::get_ref)
            .and_then(|inner| inner.downcast_ref::<rustls::Error>());
        if wrapped.is_some() {
            return wrapped;
        }
        next = cause.source();
    }
    None
}

/// A failed TLS handshake with `host`, in plain words.
fn explain(error: &rustls::Error, host: &str, security: Security) -> String {
    match error {
        rustls::Error::InvalidCertificate(certificate) => match certificate {
            CertificateError::UnknownIssuer => "the certificate is not from an authority Neon \
                trusts: it is self-signed or from a private CA, or the server leaves out its \
                intermediate certificate"
                .to_owned(),
            CertificateError::NotValidForNameContext { presented, .. } if !presented.is_empty() => {
                format!("the certificate is for {}, not {host}", names(presented))
            }
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
                format!("the certificate is not for {host}")
            }
            CertificateError::Expired | CertificateError::ExpiredContext { .. } => {
                "the certificate has expired".to_owned()
            }
            CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => {
                "the certificate is not valid yet, or this machine's clock is behind".to_owned()
            }
            CertificateError::Revoked => "the certificate is revoked".to_owned(),
            other => format!("the certificate is refused: {other}"),
        },
        rustls::Error::PeerIncompatible(_)
        | rustls::Error::AlertReceived(
            AlertDescription::HandshakeFailure
            | AlertDescription::ProtocolVersion
            | AlertDescription::InsufficientSecurity,
        ) => format!(
            "the mail server shares no TLS version or cipher with Neon, which speaks TLS 1.2 \
             and 1.3 with AES-GCM or ChaCha20 ({error})"
        ),
        rustls::Error::InvalidMessage(_) | rustls::Error::InappropriateMessage { .. }
            if security == Security::Tls =>
        {
            "the mail server did not answer in TLS: if it speaks plain SMTP first, as on ports \
             587 and 25, set mail.tls to starttls"
                .to_owned()
        }
        other => other.to_string(),
    }
}

/// The names a certificate is for, as webpki gives them: `DnsName("mx.example.com")`,
/// `IpAddress(192.0.2.10)`.
fn names(presented: &[String]) -> String {
    let names: Vec<&str> = presented
        .iter()
        .map(|name| {
            name.strip_prefix("DnsName(\"")
                .and_then(|name| name.strip_suffix("\")"))
                .or_else(|| {
                    name.strip_prefix("IpAddress(")
                        .and_then(|name| name.strip_suffix(')'))
                })
                .unwrap_or(name)
        })
        .collect();
    list(&names)
}

/// The sign-in mechanisms an EHLO answer offers, as its AUTH line lists them.
fn offered(answer: &Response) -> Vec<String> {
    answer
        .message()
        .find_map(|line| {
            let mut words = line.split_whitespace();
            (words.next() == Some("AUTH")).then(|| words.map(str::to_owned).collect())
        })
        .unwrap_or_default()
}

/// Why a server that offers neither PLAIN nor LOGIN was not signed in to, by what it offers
/// when its answer said.
fn not_offered(offered: Option<&[String]>) -> String {
    match offered {
        Some([]) => "the mail server offers no sign-in on this connection: if it takes mail \
            without one, clear mail.username; some servers offer it only on another port"
            .to_owned(),
        Some(mechanisms) => format!(
            "the mail server offers sign-in by {} only, and Neon signs in by PLAIN or LOGIN, \
             which TLS keeps safe: allow one of them on the mail server",
            list(mechanisms)
        ),
        None => "the mail server offers neither PLAIN nor LOGIN, the mechanisms Neon signs in by"
            .to_owned(),
    }
}

/// `a`, `a and b`, `a, b and c`.
fn list<T: AsRef<str>>(items: &[T]) -> String {
    match items {
        [] => String::new(),
        [one] => one.as_ref().to_owned(),
        [rest @ .., last] => {
            let rest: Vec<&str> = rest.iter().map(AsRef::as_ref).collect();
            format!("{} and {}", rest.join(", "), last.as_ref())
        }
    }
}

fn failed(why: impl Into<String>) -> SendError {
    SendError::Failed(why.into())
}

/// The mail as SMTP carries it: plain text with an HTML alternative, a Message-ID on the
/// From address's domain, which names no machine, and marked as sent by a program, so
/// auto-responders leave it be (RFC 3834). Mail people may stop carries the address that
/// stops it, which mail clients post to in one click (RFC 2369, RFC 8058).
fn message(config: &Config, mail: &Outgoing) -> Result<lettre::Message, SendError> {
    let to = Address::from_str(&mail.to.address).map_err(|_| {
        SendError::Rejected("the recipient is not an address mail servers take".to_owned())
    })?;
    let id = format!(
        "<{}@{}>",
        Uuid::now_v7().simple(),
        config.from.email.domain()
    );
    let mut builder = lettre::Message::builder()
        .from(config.from.clone())
        .to(Mailbox::new(mail.to.name.clone(), to))
        .subject(mail.subject.as_str())
        .date_now()
        .message_id(Some(id))
        .header(AutoSubmitted);
    if let Some(url) = &mail.unsubscribe {
        builder = builder
            .header(ListUnsubscribe(url.clone()))
            .header(ListUnsubscribePost);
    }
    builder
        .multipart(MultiPart::alternative_plain_html(
            mail.text.clone(),
            mail.html.clone(),
        ))
        .map_err(|error| failed(format!("the mail could not be written: {error}")))
}

/// What a failure to hand the mail over means for it: a 55x answer refuses it for good,
/// anything else may pass.
fn refusal(error: &lettre::transport::smtp::Error) -> SendError {
    let refused = error.status().is_some_and(|code| {
        code.severity == Severity::PermanentNegativeCompletion
            && code.category == Category::MailSystem
    });
    if refused {
        SendError::Rejected(said(error))
    } else {
        failed(format!(
            "the mail server did not take the mail: {}",
            said(error)
        ))
    }
}

/// What stands in for an address in a server's answer.
const ADDRESS: &str = "[address]";

/// What the server said, as `535 5.7.8 Authentication credentials invalid`, when `error` is
/// its answer; otherwise the error, as [`answer`] gives it.
fn said(error: &lettre::transport::smtp::Error) -> String {
    match (error.status(), error.source()) {
        (Some(code), Some(text)) => tidy(&format!("{code} {text}")),
        _ => answer(error),
    }
}

/// An error with its causes, on one line and at most [`MAX_ANSWER`] characters, for logs
/// and the admin page, with every address redacted.
fn answer(error: &(dyn Error + 'static)) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let said = cause.to_string();
        // lettre's errors print their cause already.
        if !text.contains(&said) {
            text.push_str(": ");
            text.push_str(&said);
        }
        source = cause.source();
    }
    tidy(&text)
}

/// `text` on one line and at most [`MAX_ANSWER`] characters. Servers often name the
/// recipient in a refusal, as in `550 5.1.1 <bob@example.com>: Recipient address rejected`;
/// every address is redacted.
fn tidy(text: &str) -> String {
    let text = text
        .split_whitespace()
        .map(redact_address)
        .collect::<Vec<_>>()
        .join(" ");
    match text.char_indices().nth(MAX_ANSWER) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text,
    }
}

/// A word of a server's answer, with the address it holds, if any, replaced by
/// [`ADDRESS`] and the brackets and punctuation around it kept.
fn redact_address(word: &str) -> std::borrow::Cow<'_, str> {
    let around = |c: char| {
        matches!(
            c,
            '<' | '>' | '(' | ')' | '[' | ']' | '"' | '\'' | ':' | ';' | ','
        )
    };
    let core = word.trim_matches(around);
    let Some((local, domain)) = core.split_once('@') else {
        return word.into();
    };
    if local.is_empty() && domain.is_empty() {
        return word.into();
    }
    let start = word.len() - word.trim_start_matches(around).len();
    let end = start + core.len();
    format!("{}{ADDRESS}{}", &word[..start], &word[end..]).into()
}

/// `Auto-Submitted: auto-generated`.
#[derive(Clone)]
struct AutoSubmitted;

impl Header for AutoSubmitted {
    fn name() -> HeaderName {
        HeaderName::new_from_ascii_str("Auto-Submitted")
    }

    fn parse(_: &str) -> Result<Self, Box<dyn Error + Send + Sync>> {
        Ok(Self)
    }

    fn display(&self) -> HeaderValue {
        HeaderValue::new(Self::name(), "auto-generated".to_owned())
    }
}

/// `List-Unsubscribe: <url>`: where a mail client stops this kind of mail.
#[derive(Clone)]
struct ListUnsubscribe(String);

impl Header for ListUnsubscribe {
    fn name() -> HeaderName {
        HeaderName::new_from_ascii_str("List-Unsubscribe")
    }

    fn parse(value: &str) -> Result<Self, Box<dyn Error + Send + Sync>> {
        Ok(Self(
            value
                .trim()
                .trim_start_matches('<')
                .trim_end_matches('>')
                .to_owned(),
        ))
    }

    fn display(&self) -> HeaderValue {
        HeaderValue::new(Self::name(), format!("<{}>", self.0))
    }
}

/// `List-Unsubscribe-Post: List-Unsubscribe=One-Click`: the address takes a post, with no
/// page to confirm on.
#[derive(Clone)]
struct ListUnsubscribePost;

impl Header for ListUnsubscribePost {
    fn name() -> HeaderName {
        HeaderName::new_from_ascii_str("List-Unsubscribe-Post")
    }

    fn parse(_: &str) -> Result<Self, Box<dyn Error + Send + Sync>> {
        Ok(Self)
    }

    fn display(&self) -> HeaderValue {
        HeaderValue::new(Self::name(), "List-Unsubscribe=One-Click".to_owned())
    }
}

#[cfg(test)]
mod tests;
