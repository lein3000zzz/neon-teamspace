//! The SMTP adapter against a fake SMTP server: plain, STARTTLS and TLS from the start, with
//! and without signing in, by each mechanism a server may offer, through certificate chains
//! whole and cut short, with the greetings and the silences that end a send, and refusing whom
//! it is told to.

use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use neon_app::crypto::{Envelope, Keyring};
use neon_app::jobs::WorkerConfig;
use neon_app::mail::Recipient;
use neon_app::settings::{Change, registry};
use neon_domain::settings::Pinned;
use rcgen::{
    BasicConstraints, CertificateParams, CertifiedIssuer, DnType, IsCa, KeyPair, KeyUsagePurpose,
};
use serde_json::{Value as Json, json};
use sqlx::PgPool;
use tokio::io::{
    AsyncBufReadExt as _, AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _, BufReader,
};
use tokio::net::{TcpListener, TcpStream};
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

use super::*;

const PASSWORD: &str = "s3cret-smtp-password";

/// What the fake server saw.
#[derive(Debug, Default, Clone)]
struct Seen {
    greetings: Vec<String>,
    /// The mechanism of each sign-in.
    mechanisms: Vec<String>,
    /// `user:password` of each sign-in.
    sign_ins: Vec<String>,
    signed_in_without_tls: bool,
    upgraded: bool,
    messages: Vec<String>,
}

/// The names a fake server takes in a greeting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Names {
    Any,
    /// Address literals, such as `[192.0.2.1]`, alone: a name is refused as one the DNS does
    /// not know, as Postfix's `reject_unknown_helo_hostname` refuses it.
    Literals,
    None,
}

/// Where a fake server falls silent, holding the connection open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Silent {
    Never,
    /// Before the TLS handshake of TLS from the start.
    Handshake,
    /// Before its greeting.
    Greeting,
    /// After the mail, instead of answering `QUIT`.
    Quit,
}

/// An SMTP server for tests. It offers sign-in by `mechanisms`, of which it takes PLAIN and
/// LOGIN; STARTTLS when it has a certificate; TLS from the start when `implicit`; and a 550
/// for the recipient it refuses.
struct Fake {
    tls: Option<TlsAcceptor>,
    implicit: bool,
    mechanisms: &'static str,
    names: Names,
    /// Answers a connection with a 554 rather than a greeting.
    turn_away: bool,
    silent: Silent,
    /// How long it checks a mail, having taken it, before it answers the mail's last line.
    answers_mail_after: Duration,
    refuse: Option<&'static str>,
    /// Answers every `RCPT TO` with this, as a relay whose checks of the greeting run when
    /// the mail is addressed, as Postfix's do unless told otherwise.
    addressed: Option<&'static str>,
    seen: Mutex<Seen>,
}

impl Fake {
    async fn start(self) -> (u16, Arc<Self>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        let port = listener.local_addr().expect("an address").port();
        let fake = Arc::new(self);
        let serving = Arc::clone(&fake);
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let fake = Arc::clone(&serving);
                tokio::spawn(async move { fake.connection(stream).await });
            }
        });
        (port, fake)
    }

    async fn connection(&self, stream: TcpStream) {
        let acceptor = self.tls.clone();
        if self.implicit {
            let Some(acceptor) = acceptor else { return };
            if self.silent == Silent::Handshake {
                return hold(stream).await;
            }
            if let Ok(tls) = acceptor.accept(stream).await {
                self.session(tls, true, true).await;
            }
            return;
        }
        let Some(plain) = self.session(stream, false, true).await else {
            return;
        };
        let Some(acceptor) = acceptor else { return };
        if let Ok(tls) = acceptor.accept(plain).await {
            self.seen().upgraded = true;
            self.session(tls, true, false).await;
        }
    }

    /// Serves commands until the client quits, or hands the stream back for STARTTLS.
    async fn session<S: AsyncRead + AsyncWrite + Unpin>(
        &self,
        stream: S,
        secure: bool,
        greet: bool,
    ) -> Option<S> {
        let mut stream = BufReader::new(stream);
        if greet {
            if self.turn_away {
                say(&mut stream, "554 5.7.1 No SMTP service for you").await;
                return None;
            }
            if self.silent == Silent::Greeting {
                hold(stream).await;
                return None;
            }
            say(&mut stream, "220 fake ESMTP").await;
        }
        loop {
            let command = read(&mut stream).await?;
            let upper = command.to_ascii_uppercase();
            if upper.starts_with("EHLO") || upper.starts_with("HELO") {
                self.seen().greetings.push(command.clone());
                let name = command.get(5..).unwrap_or_default().trim();
                if self.refuses(name) {
                    let refusal =
                        format!("550 5.7.1 <{name}>: Helo command rejected: Host not found");
                    say(&mut stream, &refusal).await;
                    continue;
                }
                let mut lines = vec!["250-fake".to_owned()];
                if self.tls.is_some() && !secure {
                    lines.push("250-STARTTLS".to_owned());
                }
                if !self.mechanisms.is_empty() {
                    lines.push(format!("250-AUTH {}", self.mechanisms));
                }
                lines.push("250 8BITMIME".to_owned());
                for line in lines {
                    say(&mut stream, &line).await;
                }
            } else if upper == "STARTTLS" {
                say(&mut stream, "220 go ahead").await;
                return Some(stream.into_inner());
            } else if upper.starts_with("AUTH ") {
                let mut words = command["AUTH ".len()..].split_whitespace();
                let mechanism = words.next().unwrap_or_default().to_ascii_uppercase();
                let offered = self.mechanisms.split_whitespace().any(|m| m == mechanism);
                let credentials = match mechanism.as_str() {
                    "PLAIN" if offered => {
                        let parts: Vec<String> = decode(words.next().unwrap_or_default())
                            .split('\0')
                            .map(str::to_owned)
                            .collect();
                        match parts.as_slice() {
                            [_, user, password] => Some((user.clone(), password.clone())),
                            _ => Some((parts.join(":"), String::new())),
                        }
                    }
                    "LOGIN" if offered => {
                        say(&mut stream, "334 VXNlcm5hbWU6").await;
                        let user = decode(&read(&mut stream).await?);
                        say(&mut stream, "334 UGFzc3dvcmQ6").await;
                        let password = decode(&read(&mut stream).await?);
                        Some((user, password))
                    }
                    _ => None,
                };
                let Some((user, password)) = credentials else {
                    say(&mut stream, "504 5.5.4 Unrecognized authentication type").await;
                    continue;
                };
                {
                    let mut seen = self.seen();
                    seen.mechanisms.push(mechanism);
                    seen.sign_ins.push(format!("{user}:{password}"));
                    seen.signed_in_without_tls |= !secure;
                }
                if user == "neon" && password == PASSWORD {
                    say(&mut stream, "235 2.7.0 Authentication successful").await;
                } else {
                    say(&mut stream, "535 5.7.8 Authentication credentials invalid").await;
                }
            } else if upper.starts_with("MAIL FROM") {
                say(&mut stream, "250 2.1.0 Ok").await;
            } else if upper.starts_with("RCPT TO") {
                if let Some(answer) = self.addressed {
                    say(&mut stream, answer).await;
                } else if let Some(refused) =
                    self.refuse.filter(|refused| command.contains(refused))
                {
                    let refusal = format!("550 5.1.1 <{refused}>: No such user here");
                    say(&mut stream, &refusal).await;
                } else {
                    say(&mut stream, "250 2.1.5 Ok").await;
                }
            } else if upper == "DATA" {
                say(&mut stream, "354 End data with <CR><LF>.<CR><LF>").await;
                let mut data = String::new();
                loop {
                    let mut line = String::new();
                    if stream.read_line(&mut line).await.ok()? == 0 {
                        return None;
                    }
                    if line == ".\r\n" {
                        break;
                    }
                    data.push_str(&line);
                }
                self.seen().messages.push(data);
                tokio::time::sleep(self.answers_mail_after).await;
                say(&mut stream, "250 2.0.0 Ok: queued").await;
            } else if upper == "QUIT" {
                if self.silent == Silent::Quit {
                    hold(stream).await;
                    return None;
                }
                say(&mut stream, "221 2.0.0 Bye").await;
                return None;
            } else {
                say(&mut stream, "250 2.0.0 Ok").await;
            }
        }
    }

    fn refuses(&self, name: &str) -> bool {
        match self.names {
            Names::Any => false,
            Names::Literals => !name.starts_with('['),
            Names::None => true,
        }
    }

    fn seen(&self) -> std::sync::MutexGuard<'_, Seen> {
        self.seen.lock().expect("seen lock")
    }
}

async fn say<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut BufReader<S>, line: &str) {
    let writer = stream.get_mut();
    let _ = writer.write_all(format!("{line}\r\n").as_bytes()).await;
    let _ = writer.flush().await;
}

/// A line from the client, without its line ending. `None` once it is gone.
async fn read<S: AsyncRead + AsyncWrite + Unpin>(stream: &mut BufReader<S>) -> Option<String> {
    let mut line = String::new();
    if stream.read_line(&mut line).await.ok()? == 0 {
        return None;
    }
    Some(line.trim_end().to_owned())
}

fn decode(encoded: &str) -> String {
    let bytes = STANDARD.decode(encoded.trim()).unwrap_or_default();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Keeps a connection open without a word, reading what comes, until the client gives up.
async fn hold<S: AsyncRead + Unpin>(mut stream: S) {
    let mut buffer = [0; 1024];
    while matches!(stream.read(&mut buffer).await, Ok(read) if read > 0) {}
}

/// An acceptor serving `chain`, leaf first, with the leaf's key.
fn acceptor(chain: Vec<CertificateDer<'static>>, key: PrivatePkcs8KeyDer<'static>) -> TlsAcceptor {
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("versions")
        .with_no_client_auth()
        .with_single_cert(chain, PrivateKeyDer::Pkcs8(key))
        .expect("a server config");
    TlsAcceptor::from(Arc::new(config))
}

/// A certificate for 127.0.0.1, an acceptor serving it, and the certificate to trust it.
fn self_signed() -> (TlsAcceptor, CertificateDer<'static>) {
    let made = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_owned()]).expect("a cert");
    let der = made.cert.der().clone();
    let key = PrivatePkcs8KeyDer::from(made.signing_key.serialize_der());
    (acceptor(vec![der.clone()], key), der)
}

/// A test CA, an intermediate CA it signed, and a certificate for `names` that the
/// intermediate signed: what a server with a public CA's certificate has.
struct Pki {
    root: CertificateDer<'static>,
    intermediate: CertificateDer<'static>,
    leaf: CertificateDer<'static>,
    key: PrivatePkcs8KeyDer<'static>,
}

impl Pki {
    fn new(names: &[&str]) -> Self {
        let authority = |name: &str, constraints| {
            let mut params = CertificateParams::new(Vec::<String>::new()).expect("params");
            params.is_ca = IsCa::Ca(constraints);
            params.distinguished_name.push(DnType::CommonName, name);
            params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
            params
        };
        let root = CertifiedIssuer::self_signed(
            authority("Neon test root", BasicConstraints::Unconstrained),
            KeyPair::generate().expect("a key"),
        )
        .expect("a root");
        let intermediate = CertifiedIssuer::signed_by(
            authority("Neon test intermediate", BasicConstraints::Constrained(0)),
            KeyPair::generate().expect("a key"),
            &root,
        )
        .expect("an intermediate");
        let key = KeyPair::generate().expect("a key");
        let names: Vec<String> = names.iter().map(|name| (*name).to_owned()).collect();
        let leaf = CertificateParams::new(names)
            .expect("params")
            .signed_by(&key, &intermediate)
            .expect("a leaf");
        Self {
            root: root.der().clone(),
            intermediate: intermediate.der().clone(),
            leaf: leaf.der().clone(),
            key: PrivatePkcs8KeyDer::from(key.serialize_der()),
        }
    }

    /// Serves the leaf and the intermediate after it, as servers should.
    fn whole(&self) -> TlsAcceptor {
        acceptor(
            vec![self.leaf.clone(), self.intermediate.clone()],
            self.key.clone_key(),
        )
    }

    /// Serves the leaf alone, as a server whose intermediate was left out of its files.
    fn leaf_alone(&self) -> TlsAcceptor {
        acceptor(vec![self.leaf.clone()], self.key.clone_key())
    }
}

/// A plain server that offers PLAIN and takes any greeting.
fn plain() -> Fake {
    Fake {
        tls: None,
        implicit: false,
        mechanisms: "PLAIN",
        names: Names::Any,
        turn_away: false,
        silent: Silent::Never,
        answers_mail_after: Duration::ZERO,
        refuse: None,
        addressed: None,
        seen: Mutex::default(),
    }
}

/// A server speaking TLS from the first byte with `acceptor`, as on port 465.
fn implicit(acceptor: TlsAcceptor) -> Fake {
    Fake {
        tls: Some(acceptor),
        implicit: true,
        ..plain()
    }
}

fn envelope() -> Envelope {
    let key = format!("k1:{}", STANDARD.encode([5u8; 32]));
    Envelope::new(Keyring::parse(&[key]).expect("a key"))
}

/// A mailer whose settings point at the fake on `port`, secured with `tls`.
async fn mailer(pool: PgPool, port: u16, tls: &str, sign_in: Option<&str>) -> SmtpMailer {
    mailer_for(pool, "127.0.0.1", port, tls, sign_in).await
}

/// A mailer whose settings point at `host` and `port`, secured with `tls`.
async fn mailer_for(
    pool: PgPool,
    host: &str,
    port: u16,
    tls: &str,
    sign_in: Option<&str>,
) -> SmtpMailer {
    let (settings, _) = SettingsService::load(pool, registry(), Pinned::default(), envelope())
        .await
        .expect("settings load");
    let mut changes: Vec<(&str, Json)> = vec![
        ("mail.enabled", json!(true)),
        ("mail.host", json!(host)),
        ("mail.port", json!(port)),
        ("mail.tls", json!(tls)),
        ("mail.from", json!("neon@example.com")),
    ];
    if let Some(password) = sign_in {
        changes.push(("mail.username", json!("neon")));
        changes.push(("mail.password", json!(password)));
    }
    settings
        .update(
            changes
                .into_iter()
                .map(|(key, value)| (key.to_owned(), Change::Set(value))),
            None,
        )
        .await
        .expect("valid settings");
    let mut mailer = SmtpMailer::new(Arc::new(settings));
    mailer.timeout = Duration::from_secs(5);
    mailer.hand_over = Duration::from_secs(10);
    mailer.deadline = Duration::from_secs(15);
    mailer
}

/// Trusts `root` beside the bundled roots.
fn trust(mailer: &mut SmtpMailer, root: &CertificateDer<'static>) {
    mailer.roots.push(root.clone());
}

/// Sends `mail`, failing the test if the send does not end by itself.
async fn send(mailer: &SmtpMailer, mail: &Outgoing) -> Result<(), SendError> {
    tokio::time::timeout(Duration::from_secs(20), mailer.send(mail))
        .await
        .expect("the send ends by itself rather than waiting for good")
}

/// The message of a failure that is tried again.
fn retried(result: Result<(), SendError>) -> String {
    match result {
        Err(SendError::Failed(said)) => said,
        other => panic!("not a failure that is tried again: {other:?}"),
    }
}

fn hello() -> Outgoing {
    Outgoing {
        to: Recipient::new("ada@example.com", Some("Ada".into())),
        subject: "Hello".into(),
        text: "Plain words.".into(),
        html: "<p>HTML words.</p>".into(),
        unsubscribe: None,
    }
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_plain_send_writes_both_parts_and_the_headers(pool: PgPool) {
    let (port, fake) = plain().start().await;

    mailer(pool, port, "none", None)
        .await
        .send(&hello())
        .await
        .expect("sent");

    let seen = fake.seen().clone();
    assert_eq!(seen.messages.len(), 1);
    let data = &seen.messages[0];
    let header = |name: &str| {
        data.lines()
            .find(|line| line.starts_with(&format!("{name}: ")))
            .unwrap_or_else(|| panic!("no {name} header in {data}"))
            .to_owned()
    };
    assert!(header("From").contains("Neon Teamspace"), "{data}");
    assert!(header("From").contains("<neon@example.com>"), "{data}");
    assert_eq!(header("To"), "To: Ada <ada@example.com>");
    assert_eq!(header("Subject"), "Subject: Hello");
    assert_eq!(header("Auto-Submitted"), "Auto-Submitted: auto-generated");
    let id = header("Message-ID");
    assert!(
        id.starts_with("Message-ID: <") && id.ends_with("@example.com>"),
        "{id}"
    );
    assert!(data.contains("multipart/alternative"), "{data}");
    assert!(data.contains("text/plain") && data.contains("Plain words."));
    assert!(data.contains("text/html") && data.contains("<p>HTML words.</p>"));
    assert!(header("Date").len() > "Date: ".len());
    assert!(
        !data.contains("List-Unsubscribe"),
        "mail people may not stop has no way to: {data}"
    );
}

/// The greeting names this end of the connection by its address, which RFC 5321 asks of a
/// client without a name of its own, so a server that looks names up takes it.
#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn the_greeting_names_this_end_of_the_connection(pool: PgPool) {
    let (port, fake) = Fake {
        names: Names::Literals,
        ..plain()
    }
    .start()
    .await;

    send(&mailer(pool, port, "none", None).await, &hello())
        .await
        .expect("sent");

    let seen = fake.seen().clone();
    assert_eq!(seen.greetings, ["EHLO [127.0.0.1]"]);
    assert_eq!(seen.messages.len(), 1);
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_refused_greeting_is_named_and_tried_again(pool: PgPool) {
    let (port, fake) = Fake {
        names: Names::None,
        ..plain()
    }
    .start()
    .await;

    let said = retried(send(&mailer(pool, port, "none", Some(PASSWORD)).await, &hello()).await);

    assert!(
        said.contains("refused the greeting EHLO [127.0.0.1]"),
        "{said}"
    );
    assert!(said.contains("550 5.7.1"), "{said}");
    let seen = fake.seen().clone();
    assert!(seen.sign_ins.is_empty());
    assert!(seen.messages.is_empty());
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_server_that_turns_the_connection_away_is_tried_again(pool: PgPool) {
    let (port, fake) = Fake {
        turn_away: true,
        ..plain()
    }
    .start()
    .await;

    let said = retried(send(&mailer(pool, port, "none", None).await, &hello()).await);

    assert!(said.contains("turned the connection away"), "{said}");
    assert!(said.contains("554 5.7.1 No SMTP service for you"), "{said}");
    assert!(fake.seen().greetings.is_empty());
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn mail_people_may_stop_says_where_in_one_click(pool: PgPool) {
    let (port, fake) = plain().start().await;
    let url = "https://neon.example.com/api/v1/unsubscribe?token=u.k.m";
    let mail = Outgoing {
        unsubscribe: Some(url.to_owned()),
        ..hello()
    };

    mailer(pool, port, "none", None)
        .await
        .send(&mail)
        .await
        .expect("sent");

    let seen = fake.seen().clone();
    let data = &seen.messages[0];
    let header = |name: &str| {
        data.lines()
            .find(|line| line.starts_with(&format!("{name}: ")))
            .unwrap_or_else(|| panic!("no {name} header in {data}"))
            .to_owned()
    };
    assert_eq!(
        header("List-Unsubscribe"),
        format!("List-Unsubscribe: <{url}>")
    );
    assert_eq!(
        header("List-Unsubscribe-Post"),
        "List-Unsubscribe-Post: List-Unsubscribe=One-Click"
    );
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn the_from_name_stays_on_its_line(pool: PgPool) {
    let (port, fake) = plain().start().await;
    let mailer = mailer(pool, port, "none", None).await;
    mailer
        .settings
        .update(
            [(
                "instance.name".to_owned(),
                Change::Set(json!("Neon\r\nBcc: everyone@example.com")),
            )],
            None,
        )
        .await
        .expect("saved");

    mailer.send(&hello()).await.expect("sent");

    let data = fake.seen().messages[0].clone();
    assert!(!data.lines().any(|line| line.starts_with("Bcc:")), "{data}");
    // The name has specials, so it arrives as an RFC 2047 encoded word.
    let from = data
        .lines()
        .find(|line| line.starts_with("From: "))
        .expect("a From header");
    let encoded = from
        .split("=?utf-8?b?")
        .nth(1)
        .and_then(|rest| rest.split("?=").next())
        .unwrap_or_else(|| panic!("not an encoded word: {from}"));
    let name = STANDARD.decode(encoded).expect("base64");
    assert_eq!(
        String::from_utf8_lossy(&name),
        "Neon Bcc: everyone@example.com"
    );
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn it_signs_in_and_never_repeats_the_password(pool: PgPool) {
    let (port, fake) = plain().start().await;

    // To this host, a plain connection may carry the password.
    mailer(pool.clone(), port, "none", Some(PASSWORD))
        .await
        .send(&hello())
        .await
        .expect("sent");
    assert_eq!(fake.seen().sign_ins, [format!("neon:{PASSWORD}")]);

    let error = mailer(pool, port, "none", Some("a-wrong-password"))
        .await
        .send(&hello())
        .await
        .expect_err("refused");
    let SendError::Failed(said) = &error else {
        panic!("a sign-in refused is for an admin to fix, and retried: {error:?}");
    };
    assert!(said.contains("refused the sign-in"), "{said}");
    assert!(said.contains("535"), "{said}");
    assert!(!said.contains("a-wrong-password"), "{said}");
    assert_eq!(fake.seen().messages.len(), 1);
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_server_offering_only_login_is_signed_in_with_it(pool: PgPool) {
    let pki = Pki::new(&["127.0.0.1"]);
    let (port, fake) = Fake {
        mechanisms: "LOGIN",
        ..implicit(pki.whole())
    }
    .start()
    .await;
    let mut mailer = mailer(pool, port, "tls", Some(PASSWORD)).await;
    trust(&mut mailer, &pki.root);

    send(&mailer, &hello()).await.expect("sent");

    let seen = fake.seen().clone();
    assert_eq!(seen.mechanisms, ["LOGIN"]);
    assert_eq!(seen.sign_ins, [format!("neon:{PASSWORD}")]);
    assert_eq!(seen.messages.len(), 1);
}

/// lettre signs in by PLAIN or LOGIN alone. A server that offers neither is told apart from
/// a wrong password, by the mechanisms it does offer.
#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_server_offering_only_challenge_mechanisms_names_them(pool: PgPool) {
    let pki = Pki::new(&["127.0.0.1"]);
    let (port, fake) = Fake {
        mechanisms: "SCRAM-SHA-256 SCRAM-SHA-1 CRAM-MD5",
        ..implicit(pki.whole())
    }
    .start()
    .await;
    let mut mailer = mailer(pool, port, "tls", Some(PASSWORD)).await;
    trust(&mut mailer, &pki.root);

    let said = retried(send(&mailer, &hello()).await);

    assert!(
        said.contains("SCRAM-SHA-256, SCRAM-SHA-1 and CRAM-MD5"),
        "{said}"
    );
    assert!(said.contains("PLAIN or LOGIN"), "{said}");
    let seen = fake.seen().clone();
    assert!(seen.sign_ins.is_empty(), "no password sent");
    assert!(seen.messages.is_empty());
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_server_offering_no_sign_in_says_so(pool: PgPool) {
    let pki = Pki::new(&["127.0.0.1"]);
    let (port, fake) = Fake {
        mechanisms: "",
        ..implicit(pki.whole())
    }
    .start()
    .await;
    let mut mailer = mailer(pool, port, "tls", Some(PASSWORD)).await;
    trust(&mut mailer, &pki.root);

    let said = retried(send(&mailer, &hello()).await);

    assert!(said.contains("offers no sign-in"), "{said}");
    assert!(said.contains("mail.username"), "{said}");
    assert!(fake.seen().messages.is_empty());
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_refused_recipient_is_rejected_for_good(pool: PgPool) {
    let (port, fake) = Fake {
        refuse: Some("nobody@example.com"),
        ..plain()
    }
    .start()
    .await;
    let mail = Outgoing {
        to: Recipient::new("nobody@example.com", None),
        ..hello()
    };

    let error = mailer(pool, port, "none", None)
        .await
        .send(&mail)
        .await
        .expect_err("refused");

    let SendError::Rejected(said) = &error else {
        panic!("a 550 is permanent: {error:?}");
    };
    assert!(
        said.contains("550") && said.contains("5.1.1 <[address]>: No such user here"),
        "{said}"
    );
    assert!(!said.contains("nobody@"), "{said}");
    assert!(fake.seen().messages.is_empty());
}

/// A relay that checks the greeting's name when the mail is addressed refuses it there, for
/// now or for good, and the failure carries its words, which name the greeting.
#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_greeting_refused_as_the_mail_is_addressed_carries_the_relays_words(pool: PgPool) {
    for (answer, for_good) in [
        (
            "450 4.7.1 <[127.0.0.1]>: Helo command rejected: Host not found",
            false,
        ),
        (
            "554 5.7.1 <[127.0.0.1]>: Helo command rejected: no address literals",
            true,
        ),
    ] {
        let (port, fake) = Fake {
            addressed: Some(answer),
            ..plain()
        }
        .start()
        .await;

        let result = send(&mailer(pool.clone(), port, "none", None).await, &hello()).await;

        let said = match result {
            Err(SendError::Failed(said)) if !for_good => said,
            Err(SendError::Rejected(said)) if for_good => said,
            other => panic!("{answer}: {other:?}"),
        };
        assert!(said.contains("Helo command rejected"), "{said}");
        assert!(said.contains(&answer[..9]), "{said}");
        if !for_good {
            assert!(
                said.starts_with("the mail server did not take the mail"),
                "{said}"
            );
        }
        assert!(fake.seen().messages.is_empty());
    }
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn an_address_mail_servers_do_not_take_is_rejected(pool: PgPool) {
    let (port, fake) = plain().start().await;
    let mail = Outgoing {
        to: Recipient::new("not an address", None),
        ..hello()
    };

    let error = mailer(pool, port, "none", None)
        .await
        .send(&mail)
        .await
        .expect_err("refused");

    assert!(matches!(error, SendError::Rejected(_)), "{error:?}");
    assert!(fake.seen().greetings.is_empty(), "never connected");
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn starttls_refuses_a_server_that_does_not_offer_it(pool: PgPool) {
    let (port, fake) = plain().start().await;

    let error = mailer(pool, port, "starttls", Some(PASSWORD))
        .await
        .send(&hello())
        .await
        .expect_err("no STARTTLS");

    let SendError::Failed(said) = &error else {
        panic!("{error:?}");
    };
    assert!(said.contains("STARTTLS"), "{said}");
    let seen = fake.seen().clone();
    assert!(seen.sign_ins.is_empty(), "no password in the clear");
    assert!(seen.messages.is_empty(), "no mail in the clear");
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn starttls_checks_the_certificate_then_signs_in_over_tls(pool: PgPool) {
    let (acceptor, trusted) = self_signed();
    let (port, fake) = Fake {
        tls: Some(acceptor),
        ..plain()
    }
    .start()
    .await;

    let untrusted = mailer(pool.clone(), port, "starttls", Some(PASSWORD))
        .await
        .send(&hello())
        .await
        .expect_err("a certificate nobody vouches for");
    let SendError::Failed(said) = &untrusted else {
        panic!("{untrusted:?}");
    };
    assert!(said.contains("TLS handshake failed"), "{said}");
    assert!(said.contains("certificate"), "{said}");
    assert!(fake.seen().sign_ins.is_empty());

    let mut mailer = mailer(pool, port, "starttls", Some(PASSWORD)).await;
    trust(&mut mailer, &trusted);
    mailer.send(&hello()).await.expect("sent");

    let seen = fake.seen().clone();
    assert!(seen.upgraded);
    // The refused try's greeting, then this send's, before STARTTLS and again after it.
    assert_eq!(seen.greetings, ["EHLO [127.0.0.1]"; 3]);
    assert_eq!(seen.sign_ins.len(), 1);
    assert!(!seen.signed_in_without_tls);
    assert_eq!(seen.messages.len(), 1);
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn tls_from_the_start_checks_the_certificate_too(pool: PgPool) {
    let (acceptor, trusted) = self_signed();
    let (port, fake) = implicit(acceptor).start().await;

    let untrusted = mailer(pool.clone(), port, "tls", None)
        .await
        .send(&hello())
        .await
        .expect_err("untrusted");
    let SendError::Failed(said) = &untrusted else {
        panic!("{untrusted:?}");
    };
    assert!(said.contains("certificate"), "{said}");

    let mut mailer = mailer(pool, port, "tls", None).await;
    trust(&mut mailer, &trusted);
    mailer.send(&hello()).await.expect("sent");
    assert_eq!(fake.seen().messages.len(), 1);
}

/// The owner's setup: port 465, TLS from the first byte, a CA's chain, and a sign-in.
#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn tls_from_the_start_signs_in_and_sends_through_a_chain(pool: PgPool) {
    let pki = Pki::new(&["127.0.0.1"]);
    let (port, fake) = implicit(pki.whole()).start().await;
    let mut mailer = mailer(pool, port, "tls", Some(PASSWORD)).await;
    trust(&mut mailer, &pki.root);

    send(&mailer, &hello()).await.expect("sent");

    let seen = fake.seen().clone();
    assert_eq!(seen.greetings, ["EHLO [127.0.0.1]"]);
    assert_eq!(seen.mechanisms, ["PLAIN"]);
    assert_eq!(seen.sign_ins, [format!("neon:{PASSWORD}")]);
    assert!(!seen.signed_in_without_tls);
    assert_eq!(seen.messages.len(), 1);
}

/// Go, browsers on some systems, and rustls all refuse a chain without its intermediate; the
/// failure says that may be why.
#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_chain_without_its_intermediate_is_refused_and_says_why(pool: PgPool) {
    let pki = Pki::new(&["127.0.0.1"]);
    let (port, fake) = implicit(pki.leaf_alone()).start().await;
    let mut mailer = mailer(pool, port, "tls", Some(PASSWORD)).await;
    trust(&mut mailer, &pki.root);

    let said = retried(send(&mailer, &hello()).await);

    assert!(said.contains("TLS handshake failed"), "{said}");
    assert!(said.contains("intermediate"), "{said}");
    assert!(
        fake.seen().sign_ins.is_empty(),
        "no password to an unchecked server"
    );
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_certificate_for_another_host_names_both(pool: PgPool) {
    let pki = Pki::new(&["mx.example.net"]);
    let (port, fake) = implicit(pki.whole()).start().await;
    let mut mailer = mailer(pool, port, "tls", Some(PASSWORD)).await;
    trust(&mut mailer, &pki.root);

    let said = retried(send(&mailer, &hello()).await);

    assert!(
        said.contains("the certificate is for mx.example.net, not 127.0.0.1"),
        "{said}"
    );
    assert!(fake.seen().sign_ins.is_empty());
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn tls_against_a_plain_port_says_to_use_starttls(pool: PgPool) {
    let (port, fake) = plain().start().await;

    let said = retried(send(&mailer(pool, port, "tls", Some(PASSWORD)).await, &hello()).await);

    assert!(said.contains("TLS handshake failed"), "{said}");
    assert!(said.contains("mail.tls to starttls"), "{said}");
    assert!(fake.seen().sign_ins.is_empty());
}

/// Port 465 with `starttls`: each side waits for the other to speak first.
#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn starttls_against_a_tls_port_says_to_use_tls(pool: PgPool) {
    let pki = Pki::new(&["127.0.0.1"]);
    let (port, fake) = implicit(pki.whole()).start().await;
    let mut mailer = mailer(pool, port, "starttls", Some(PASSWORD)).await;
    trust(&mut mailer, &pki.root);
    mailer.timeout = Duration::from_secs(1);

    let said = retried(send(&mailer, &hello()).await);

    assert!(said.contains("no greeting within 1s"), "{said}");
    assert!(said.contains("mail.tls to tls"), "{said}");
    assert!(fake.seen().sign_ins.is_empty());
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_server_silent_in_the_handshake_is_given_up_on(pool: PgPool) {
    let pki = Pki::new(&["127.0.0.1"]);
    let (port, _fake) = Fake {
        silent: Silent::Handshake,
        ..implicit(pki.whole())
    }
    .start()
    .await;
    let mut mailer = mailer(pool, port, "tls", Some(PASSWORD)).await;
    trust(&mut mailer, &pki.root);
    mailer.timeout = Duration::from_secs(1);

    let said = retried(send(&mailer, &hello()).await);

    assert!(said.contains("TLS handshake"), "{said}");
    assert!(said.contains("within 1s"), "{said}");
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_server_that_never_greets_is_given_up_on(pool: PgPool) {
    let pki = Pki::new(&["127.0.0.1"]);
    let (port, fake) = Fake {
        silent: Silent::Greeting,
        ..implicit(pki.whole())
    }
    .start()
    .await;
    let mut mailer = mailer(pool, port, "tls", Some(PASSWORD)).await;
    trust(&mut mailer, &pki.root);
    mailer.timeout = Duration::from_secs(1);

    let said = retried(send(&mailer, &hello()).await);

    assert!(said.contains("no greeting within 1s"), "{said}");
    assert!(!said.contains("mail.tls to tls"), "it is set so: {said}");
    assert!(fake.seen().greetings.is_empty());
}

/// A relay may check a mail at length before it answers the mail's last line, and one given
/// up on then may deliver it all the same, to have it sent again by the next try. That answer
/// is waited for longer than any other step's.
#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_slow_answer_to_the_mail_is_waited_for_and_the_mail_goes_once(pool: PgPool) {
    let (port, fake) = Fake {
        answers_mail_after: Duration::from_secs(2),
        ..plain()
    }
    .start()
    .await;
    let mut mailer = mailer(pool, port, "none", None).await;
    mailer.timeout = Duration::from_secs(1);

    send(&mailer, &hello()).await.expect("sent");

    assert_eq!(fake.seen().messages.len(), 1);
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_server_that_never_answers_the_mail_is_given_up_on(pool: PgPool) {
    let (port, _fake) = Fake {
        answers_mail_after: Duration::from_secs(60),
        ..plain()
    }
    .start()
    .await;
    let mut mailer = mailer(pool, port, "none", None).await;
    mailer.hand_over = Duration::from_secs(1);

    let said = retried(send(&mailer, &hello()).await);

    assert!(said.contains("did not take the mail within 1s"), "{said}");
}

/// Once the mail is taken, the goodbye is not waited for long, whatever a step may take.
#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_server_silent_after_taking_the_mail_is_left_soon(pool: PgPool) {
    let (port, fake) = Fake {
        silent: Silent::Quit,
        ..plain()
    }
    .start()
    .await;
    let mut mailer = mailer(pool, port, "none", None).await;
    mailer.timeout = Duration::from_secs(60);
    let started = Instant::now();

    send(&mailer, &hello()).await.expect("sent");

    assert!(started.elapsed() < QUIT_TIMEOUT + Duration::from_secs(2));
    assert_eq!(fake.seen().messages.len(), 1);
}

/// Steps that each finish in time may still add up past the job worker's limit on a run,
/// which cancels the send before its failure is recorded: the send gives up first, and says
/// so.
#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_send_past_its_deadline_is_given_up_on_and_says_so(pool: PgPool) {
    let (port, _fake) = Fake {
        silent: Silent::Greeting,
        ..plain()
    }
    .start()
    .await;
    let mut mailer = mailer(pool, port, "none", None).await;
    mailer.deadline = Duration::from_secs(1);

    let said = retried(send(&mailer, &hello()).await);

    assert!(said.contains("the send did not finish within 1s"), "{said}");
}

#[test]
fn a_send_ends_before_the_job_worker_cancels_it() {
    assert!(SEND_TIMEOUT < WorkerConfig::default().run_timeout);
    // Looking the host up, connecting, the TLS handshake or STARTTLS, the greeting and signing
    // in, then the hand-over and the goodbye: a send to a host whose first address answers has
    // room for every step's whole time.
    assert!(5 * STEP_TIMEOUT + HAND_OVER_TIMEOUT + QUIT_TIMEOUT < SEND_TIMEOUT);
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn settings_are_read_again_for_every_mail(pool: PgPool) {
    let (first_port, first) = plain().start().await;
    let (second_port, second) = plain().start().await;
    let mailer = mailer(pool, first_port, "none", None).await;
    mailer.send(&hello()).await.expect("sent");

    mailer
        .settings
        .update(
            [("mail.port".to_owned(), Change::Set(json!(second_port)))],
            None,
        )
        .await
        .expect("saved");
    mailer.send(&hello()).await.expect("sent");
    mailer
        .settings
        .update(
            [("mail.enabled".to_owned(), Change::Set(json!(false)))],
            None,
        )
        .await
        .expect("saved");
    let off = mailer.send(&hello()).await.expect_err("off");

    assert_eq!(first.seen().messages.len(), 1);
    assert_eq!(second.seen().messages.len(), 1);
    assert_eq!(off, SendError::NotConfigured("mail.enabled is off".into()));
}

/// `localhost` has an IPv6 and an IPv4 address on most systems; the fake listens on the IPv4
/// one alone.
#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_host_is_reached_at_whichever_address_answers(pool: PgPool) {
    let pki = Pki::new(&["localhost"]);
    let (port, fake) = implicit(pki.whole()).start().await;
    let mut mailer = mailer_for(pool, "localhost", port, "tls", Some(PASSWORD)).await;
    trust(&mut mailer, &pki.root);

    send(&mailer, &hello()).await.expect("sent");

    assert_eq!(fake.seen().messages.len(), 1);
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn an_unreachable_server_is_tried_again_later_and_named(pool: PgPool) {
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
        listener.local_addr().expect("an address").port()
    };

    let said = retried(
        send(
            &mailer_for(pool, "localhost", port, "none", None).await,
            &hello(),
        )
        .await,
    );

    assert!(
        said.contains(&format!("could not connect to localhost port {port}")),
        "{said}"
    );
    assert!(
        said.contains(&format!("127.0.0.1:{port} refused the connection")),
        "{said}"
    );
}

/// Saved values the rule refuses, as a rule made stricter, or a value the environment
/// pins, can leave them: the server starts with a warning, and sends no password.
#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_password_never_crosses_the_network_in_the_clear(pool: PgPool) {
    for (key, value) in [
        ("mail.enabled", json!(true)),
        ("mail.host", json!("smtp.example.com")),
        ("mail.tls", json!("none")),
        ("mail.username", json!("neon")),
        ("mail.from", json!("neon@example.com")),
    ] {
        neon_store::settings::upsert(&pool, key, &value, None)
            .await
            .expect("saved");
    }
    let (settings, warnings) =
        SettingsService::load(pool, registry(), Pinned::default(), envelope())
            .await
            .expect("the server starts");
    assert_eq!(
        warnings.iter().map(|w| w.key.as_str()).collect::<Vec<_>>(),
        ["mail.tls"]
    );

    let error = SmtpMailer::new(Arc::new(settings))
        .send(&hello())
        .await
        .expect_err("refused before connecting");

    let SendError::NotConfigured(said) = &error else {
        panic!("not sent: {error:?}");
    };
    assert!(said.contains("in the clear"), "{said}");
}

#[test]
fn answers_name_no_address() {
    let refusal = std::io::Error::other(
        "550 5.1.1 <bob@example.com>: Recipient address rejected; (from neon@example.com) a@b",
    );

    assert_eq!(
        answer(&refusal),
        "550 5.1.1 <[address]>: Recipient address rejected; (from [address]) [address]"
    );
    let plain = std::io::Error::other("421 4.7.0 try again @ 10:00");
    assert_eq!(answer(&plain), "421 4.7.0 try again @ 10:00");
}

#[test]
fn answers_fit_on_one_short_line() {
    let long = std::io::Error::other(format!("first\nsecond {}", "x".repeat(400)));

    let said = answer(&long);

    assert!(said.starts_with("first second x"), "{said}");
    assert!(!said.contains('\n'));
    assert_eq!(said.chars().count(), MAX_ANSWER + 1);
}
