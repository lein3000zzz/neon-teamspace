//! The transport against a receiver on loopback, and against resolvers and dialers that say
//! what they were asked.

use std::sync::Mutex;
use std::time::Instant;

use neon_domain::webhooks::Blocked;
use tokio::net::TcpListener;
use tokio_rustls::rustls::pki_types::ServerName;

use super::receiver::{Receiver, Reply, ScriptedResolver};
use super::*;
use crate::proxy::testing::{TestProxy, TlsFront};
use crate::tls::server_name;

/// Connects as the system does, after noting each address it is asked for; or refuses
/// every one, when told to.
#[derive(Default)]
struct RecordingDialer {
    dialed: Mutex<Vec<SocketAddr>>,
    refuse: bool,
}

impl RecordingDialer {
    fn refusing() -> Arc<Self> {
        Arc::new(Self {
            dialed: Mutex::new(Vec::new()),
            refuse: true,
        })
    }

    fn dialed(&self) -> Vec<SocketAddr> {
        self.dialed.lock().expect("lock").clone()
    }
}

#[async_trait]
impl Dial for RecordingDialer {
    async fn dial(&self, address: SocketAddr) -> io::Result<TcpStream> {
        self.dialed.lock().expect("lock").push(address);
        if self.refuse {
            Err(io::Error::new(io::ErrorKind::ConnectionRefused, "refused"))
        } else {
            TcpStream::connect(address).await
        }
    }
}

fn request(url: &str) -> Outgoing {
    Outgoing {
        url: Url::parse(url).expect("a URL"),
        headers: vec![
            ("Content-Type", "application/json".to_owned()),
            ("Neon-Webhook-Event", "webhook.test".to_owned()),
        ],
        body: Bytes::from_static(br#"{"version":1}"#),
    }
}

fn public(port: u16) -> SocketAddr {
    SocketAddr::from(([93, 184, 215, 14], port))
}

#[tokio::test]
async fn private_addresses_are_refused_unless_allowed() {
    let receiver = Receiver::start().await;
    let transport = HttpTransport::default();

    let refused = transport.send(request(&receiver.url("/hook")), false).await;
    assert_eq!(refused, Err(SendError::Refused(Blocked::Loopback)));
    assert!(receiver.received().is_empty(), "nothing was sent");

    let answer = transport
        .send(request(&receiver.url("/hook?x=1")), true)
        .await
        .expect("delivered");
    assert_eq!(answer.status, 200);
    let received = receiver.wait_for(1).await;
    let got = &received[0];
    assert_eq!(got.method, Method::POST);
    assert_eq!(got.path, "/hook");
    assert_eq!(got.header("user-agent"), Some(USER_AGENT));
    assert_eq!(got.header("content-type"), Some("application/json"));
    assert_eq!(got.header("neon-webhook-event"), Some("webhook.test"));
    assert_eq!(
        got.header("host"),
        Some(receiver.addr().to_string().as_str())
    );
    assert_eq!(got.body.as_ref(), br#"{"version":1}"#);
}

#[tokio::test]
async fn literal_addresses_in_every_form_are_checked() {
    let receiver = Receiver::start().await;
    let port = receiver.addr().port();
    let transport = HttpTransport::default();

    for host in [
        "127.0.0.1",
        "2130706433",
        "0x7f.1",
        "[::ffff:127.0.0.1]",
        "[::1]",
        "0.0.0.0",
        "169.254.169.254",
        "[fd00:ec2::254]",
    ] {
        let url = format!("http://{host}:{port}/");
        let refused = transport.send(request(&url), false).await;
        assert!(
            matches!(refused, Err(SendError::Refused(_))),
            "{host}: {refused:?}"
        );
    }
    // Even allowed private addresses never open the metadata service or 0.0.0.0.
    for host in ["0.0.0.0", "169.254.169.254"] {
        let url = format!("http://{host}:{port}/");
        let refused = transport.send(request(&url), true).await;
        assert!(
            matches!(refused, Err(SendError::Refused(_))),
            "{host}: {refused:?}"
        );
    }
    assert!(receiver.received().is_empty());
}

#[tokio::test]
async fn a_name_is_resolved_once_and_only_the_address_checked_is_dialed() {
    let receiver = Receiver::start().await;
    let port = receiver.addr().port();
    // A name that answers a public address first, then the receiver's: the rebinding.
    let resolver = ScriptedResolver::new(vec![vec![public(port)], vec![receiver.addr()]]);
    let dialer = RecordingDialer::refusing();
    let transport = HttpTransport::new(resolver.clone(), dialer.clone());
    let url = format!("http://hooks.example.com:{port}/in");

    let sent = transport.send(request(&url), false).await;

    assert_eq!(sent, Err(SendError::Connect));
    assert_eq!(
        resolver.asked(),
        [("hooks.example.com".to_owned(), port)],
        "one lookup"
    );
    assert_eq!(dialer.dialed(), [public(port)], "the checked address alone");
    assert!(receiver.received().is_empty());

    // The next delivery looks again, gets the private address, and refuses it before any
    // connection.
    let again = transport.send(request(&url), false).await;
    assert_eq!(again, Err(SendError::Refused(Blocked::Loopback)));
    assert_eq!(dialer.dialed(), [public(port)]);
    assert!(receiver.received().is_empty());
}

#[tokio::test]
async fn a_private_address_among_those_resolved_refuses_them_all() {
    let resolver = ScriptedResolver::new(vec![vec![
        public(443),
        SocketAddr::from(([10, 0, 0, 7], 443)),
    ]]);
    let dialer = RecordingDialer::refusing();
    let transport = HttpTransport::new(resolver.clone(), dialer.clone());

    for url in [
        "https://mixed.example.com/",
        "http://mixed.example.com:443/",
    ] {
        assert_eq!(
            transport
                .check(&Url::parse(url).expect("a URL"), false)
                .await,
            Err(SendError::Refused(Blocked::Private)),
            "{url}"
        );
        assert_eq!(
            transport.send(request(url), false).await,
            Err(SendError::Refused(Blocked::Private))
        );
    }
    assert!(dialer.dialed().is_empty());

    let nowhere = HttpTransport::new(ScriptedResolver::new(Vec::new()), dialer.clone());
    assert_eq!(
        nowhere
            .check(
                &Url::parse("https://missing.example.com/").expect("a URL"),
                false
            )
            .await,
        Err(SendError::Unresolvable)
    );
}

#[tokio::test]
async fn a_name_resolving_to_the_receiver_reaches_it_once_private_addresses_are_allowed() {
    let receiver = Receiver::start().await;
    let resolver = ScriptedResolver::new(vec![vec![receiver.addr()]]);
    let dialer = Arc::new(RecordingDialer::default());
    let transport = HttpTransport::new(resolver, dialer.clone());
    let url = format!("http://receiver.test:{}/hook", receiver.addr().port());

    let answer = transport
        .send(request(&url), true)
        .await
        .expect("delivered");

    assert_eq!(answer.status, 200);
    assert_eq!(dialer.dialed(), [receiver.addr()]);
    let received = receiver.wait_for(1).await;
    assert_eq!(
        received[0].header("host"),
        Some(format!("receiver.test:{}", receiver.addr().port()).as_str())
    );
}

#[tokio::test]
async fn redirects_are_answers_and_never_followed() {
    let receiver = Receiver::start().await;
    receiver.always(Reply {
        status: 302,
        headers: vec![("location", receiver.url("/elsewhere"))],
        body: b"moved".to_vec(),
    });
    let transport = HttpTransport::default();

    let answer = transport
        .send(request(&receiver.url("/hook")), true)
        .await
        .expect("answered");

    assert_eq!(answer.status, 302);
    assert_eq!(answer.excerpt.as_deref(), Some("moved"));
    let received = receiver.received();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].path, "/hook");
}

#[tokio::test]
async fn only_the_start_of_a_large_answer_is_read() {
    let receiver = Receiver::start().await;
    receiver.always(Reply {
        status: 500,
        headers: Vec::new(),
        body: vec![b'x'; 8 * MAX_ANSWER],
    });
    let transport = HttpTransport::default();

    let answer = transport
        .send(request(&receiver.url("/hook")), true)
        .await
        .expect("answered");

    assert_eq!(answer.status, 500);
    let excerpt = answer.excerpt.expect("an excerpt");
    assert_eq!(excerpt.len(), neon_app::webhooks::transport::MAX_EXCERPT);
    assert!(excerpt.chars().all(|c| c == 'x'));
}

#[tokio::test]
async fn a_receiver_that_never_answers_times_out() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a free port");
    let addr = listener.local_addr().expect("bound");
    // Takes the connection and says nothing.
    let silent = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((stream, _)) = listener.accept().await {
            held.push(stream);
        }
    });
    let transport =
        HttpTransport::default().timeouts(Duration::from_millis(500), Duration::from_millis(500));
    let started = Instant::now();

    let sent = transport
        .send(request(&format!("http://{addr}/hook")), true)
        .await;

    assert_eq!(sent, Err(SendError::Timeout));
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    silent.abort();
}

#[tokio::test]
async fn a_send_that_times_out_stops_driving_its_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a free port");
    let addr = listener.local_addr().expect("bound");
    // Takes the connection and reads nothing, so writing a large body stalls.
    let silent = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((stream, _)) = listener.accept().await {
            held.push(stream);
        }
    });
    let metrics = tokio::runtime::Handle::current().metrics();
    let tasks = metrics.num_alive_tasks();
    let transport =
        HttpTransport::default().timeouts(Duration::from_millis(500), Duration::from_millis(500));
    let large = Outgoing {
        body: Bytes::from(vec![b' '; 64 * 1024 * 1024]),
        ..request(&format!("http://{addr}/hook"))
    };

    let sent = transport.send(large, true).await;

    assert_eq!(sent, Err(SendError::Timeout));
    let stopped = tokio::time::timeout(Duration::from_secs(5), async {
        while metrics.num_alive_tasks() > tasks {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await;
    assert!(stopped.is_ok(), "the connection's task outlived the send");
    silent.abort();
}

/// Never answers, as a resolver whose name server is a tarpit.
struct StalledResolver;

#[async_trait]
impl Resolve for StalledResolver {
    async fn resolve(&self, _host: &str, _port: u16) -> io::Result<Vec<SocketAddr>> {
        std::future::pending().await
    }
}

#[tokio::test]
async fn a_name_that_never_resolves_is_given_up_on_in_time() {
    let transport = HttpTransport::new(Arc::new(StalledResolver), Arc::new(SystemDialer))
        .timeouts(Duration::from_millis(200), Duration::from_secs(60));
    let url = Url::parse("https://hooks.example.com/hook").expect("a URL");

    let checked = tokio::time::timeout(Duration::from_secs(30), transport.check(&url, false))
        .await
        .expect("the check ends");

    assert_eq!(checked, Err(SendError::Unresolvable));
}

#[tokio::test]
async fn a_closed_port_fails_to_connect() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a free port");
    let addr = listener.local_addr().expect("bound");
    drop(listener);
    let transport = HttpTransport::default();

    let sent = transport
        .send(request(&format!("http://{addr}/hook")), true)
        .await;

    assert_eq!(sent, Err(SendError::Connect));
}

#[tokio::test]
async fn https_needs_a_certificate_the_web_trusts() {
    let receiver = Receiver::start().await;
    let transport = HttpTransport::default();
    // The receiver speaks plain HTTP, which no TLS handshake gets past.
    let url = format!("https://{}/hook", receiver.addr());

    let sent = transport.send(request(&url), true).await;

    assert_eq!(sent, Err(SendError::Tls));
}

#[test]
fn certificates_are_checked_against_the_urls_host() {
    let name = |url: &str| server_name(&Url::parse(url).expect("a URL"));

    assert_eq!(
        name("https://hooks.example.com./x"),
        ServerName::try_from("hooks.example.com").ok()
    );
    assert!(matches!(
        name("https://203.0.113.9/"),
        Some(ServerName::IpAddress(_))
    ));
    assert!(matches!(
        name("https://[2001:db8::1]/"),
        Some(ServerName::IpAddress(_))
    ));
    assert_eq!(
        host_header(&Url::parse("https://example.com:8443/x").expect("a URL")),
        Some("example.com:8443".to_owned())
    );
    assert_eq!(
        host_header(&Url::parse("https://example.com:443/x").expect("a URL")),
        Some("example.com".to_owned())
    );
}

/// The proxy for both kinds of URL, with `no_proxy` as `NO_PROXY`.
fn through(proxy: &TestProxy, no_proxy: &str) -> Arc<Proxies> {
    Arc::new(proxy.proxies(no_proxy))
}

#[tokio::test]
async fn through_a_proxy_a_delivery_goes_to_the_address_checked_named_as_an_address() {
    let receiver = Receiver::start().await;
    let (front, trusted) = TlsFront::start("hooks.example.com", receiver.addr()).await;
    let port = 8443;
    // The proxy sends every tunnel to the receiver's TLS front, whatever address it is asked
    // for.
    let proxy = TestProxy::start(front.addr()).await;
    let resolver = ScriptedResolver::new(vec![vec![public(port)]]);
    let dialer = RecordingDialer::refusing();
    let transport = HttpTransport::new(resolver.clone(), dialer.clone())
        .through(through(&proxy, ""))
        .trusting(trusted);
    let url = format!("https://hooks.example.com:{port}/in?x=1");

    let answer = transport
        .send(request(&url), false)
        .await
        .expect("delivered");

    assert_eq!(answer.status, 200);
    assert_eq!(
        resolver.asked(),
        [("hooks.example.com".to_owned(), port)],
        "the server resolves the name, once"
    );
    let asked = proxy.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].method, "CONNECT");
    assert_eq!(
        asked[0].target,
        public(port).to_string(),
        "the proxy is given the address checked, never the name"
    );
    assert!(dialer.dialed().is_empty(), "no direct connection");
    let got = receiver.wait_for(1).await;
    assert_eq!(got[0].path, "/in");
    assert_eq!(got[0].query.as_deref(), Some("x=1"));
    assert_eq!(
        got[0].header("host"),
        Some(format!("hooks.example.com:{port}").as_str())
    );
    assert_eq!(got[0].header("proxy-authorization"), None);
}

#[tokio::test]
async fn through_a_proxy_http_webhooks_are_sent_directly() {
    let receiver = Receiver::start().await;
    let port = receiver.addr().port();
    // A proxy for http destinations too, which would carry the delivery to the receiver.
    let proxy = TestProxy::start(receiver.addr()).await;
    let resolver = ScriptedResolver::new(vec![vec![public(port)]]);
    let dialer = RecordingDialer::refusing();
    let transport =
        HttpTransport::new(resolver.clone(), dialer.clone()).through(through(&proxy, ""));
    let url = format!("http://hooks.example.com:{port}/in");

    assert_eq!(
        transport.send(request(&url), false).await,
        Err(SendError::Connect)
    );
    assert_eq!(
        dialer.dialed(),
        [public(port)],
        "directly, the address checked"
    );
    assert!(proxy.asked().is_empty(), "the proxy never heard of it");
    assert!(receiver.received().is_empty());
}

#[tokio::test]
async fn through_a_proxy_tls_checks_the_url_s_host() {
    let receiver = Receiver::start().await;
    let (front, trusted) = TlsFront::start("hooks.example.com", receiver.addr()).await;
    let proxy = TestProxy::start(front.addr()).await;
    let resolver = ScriptedResolver::new(vec![vec![public(443)]]);
    let transport = HttpTransport::new(resolver.clone(), RecordingDialer::refusing())
        .through(through(&proxy, ""))
        .trusting(trusted);

    let answer = transport
        .send(request("https://hooks.example.com/in"), false)
        .await
        .expect("delivered");

    assert_eq!(answer.status, 200);
    assert_eq!(proxy.asked()[0].target, "93.184.215.14:443");
    let got = receiver.wait_for(1).await;
    assert_eq!(got[0].header("host"), Some("hooks.example.com"));

    // A certificate for another name is refused, as without a proxy.
    let (elsewhere, trusted_elsewhere) =
        TlsFront::start("elsewhere.example.com", receiver.addr()).await;
    let other = TestProxy::start(elsewhere.addr()).await;
    let transport = HttpTransport::new(resolver, RecordingDialer::refusing())
        .through(through(&other, ""))
        .trusting(trusted_elsewhere);
    assert_eq!(
        transport
            .send(request("https://hooks.example.com/in"), false)
            .await,
        Err(SendError::Tls)
    );
    assert_eq!(receiver.received().len(), 1);
}

#[tokio::test]
async fn through_a_proxy_private_targets_are_refused_before_the_proxy_hears_of_them() {
    let receiver = Receiver::start().await;
    let port = receiver.addr().port();
    let (front, trusted) = TlsFront::start("rebind.example.com", receiver.addr()).await;
    let proxy = TestProxy::start(front.addr()).await;
    let proxies = through(&proxy, "");

    let literal = HttpTransport::default().through(Arc::clone(&proxies));
    for host in [
        "127.0.0.1",
        "2130706433",
        "0x7f.1",
        "[::ffff:127.0.0.1]",
        "[::1]",
        "10.0.0.7",
        "192.168.1.13",
        "169.254.169.254",
        "[fd00:ec2::254]",
    ] {
        for scheme in ["http", "https"] {
            let url = format!("{scheme}://{host}:{port}/");
            let refused = literal.send(request(&url), false).await;
            assert!(
                matches!(refused, Err(SendError::Refused(_))),
                "{url}: {refused:?}"
            );
        }
    }

    let private = HttpTransport::new(
        ScriptedResolver::new(vec![vec![
            public(443),
            SocketAddr::from(([192, 168, 1, 13], 443)),
        ]]),
        RecordingDialer::refusing(),
    )
    .through(Arc::clone(&proxies));
    assert_eq!(
        private
            .send(request("https://intranet.example.com/"), false)
            .await,
        Err(SendError::Refused(Blocked::Private))
    );

    // A name that answers a public address first and the receiver's after, as DNS
    // rebinding does: the proxy hears of the public one alone.
    let resolver = ScriptedResolver::new(vec![vec![public(port)], vec![front.addr()]]);
    let rebinding = HttpTransport::new(resolver, RecordingDialer::refusing())
        .through(Arc::clone(&proxies))
        .trusting(trusted);
    let url = format!("https://rebind.example.com:{port}/in");
    rebinding
        .send(request(&url), false)
        .await
        .expect("delivered to the public address");
    assert_eq!(
        rebinding.send(request(&url), false).await,
        Err(SendError::Refused(Blocked::Loopback))
    );

    let targets: Vec<String> = proxy
        .asked()
        .into_iter()
        .map(|asked| asked.target)
        .collect();
    assert_eq!(targets, [public(port).to_string()]);
    assert_eq!(receiver.received().len(), 1);
}

#[tokio::test]
async fn hosts_no_proxy_names_are_delivered_directly_and_checked_the_same() {
    let receiver = Receiver::start().await;
    let proxy = TestProxy::start(receiver.addr()).await;
    let resolver = ScriptedResolver::new(vec![vec![public(443)], vec![receiver.addr()]]);
    let dialer = RecordingDialer::refusing();
    let transport = HttpTransport::new(resolver, dialer.clone()).through(through(&proxy, ".test"));
    let url = "https://receiver.test/hook";

    assert_eq!(
        transport.send(request(url), false).await,
        Err(SendError::Connect)
    );
    assert_eq!(
        dialer.dialed(),
        [public(443)],
        "directly, the address checked"
    );
    assert_eq!(
        transport.send(request(url), false).await,
        Err(SendError::Refused(Blocked::Loopback))
    );
    assert_eq!(dialer.dialed(), [public(443)]);
    assert!(proxy.asked().is_empty(), "the proxy heard of neither");
}

#[tokio::test]
async fn addresses_only_allow_private_admits_are_reached_directly_never_through_the_proxy() {
    let receiver = Receiver::start().await;
    let (front, trusted) = TlsFront::start("hooks.example.com", receiver.addr()).await;
    // A proxy that tunnels to the same receiver: only who connects tells them apart.
    let proxy = TestProxy::start(front.addr()).await;
    let resolver = ScriptedResolver::new(vec![vec![front.addr()]]);
    let dialer = Arc::new(RecordingDialer::default());
    let transport = HttpTransport::new(resolver, dialer.clone())
        .through(through(&proxy, ""))
        .trusting(trusted);
    let url = format!("https://hooks.example.com:{}/in", front.addr().port());

    assert_eq!(
        transport.send(request(&url), false).await,
        Err(SendError::Refused(Blocked::Loopback))
    );
    let answer = transport
        .send(request(&url), true)
        .await
        .expect("delivered");

    assert_eq!(answer.status, 200);
    assert_eq!(dialer.dialed(), [front.addr()], "directly, from the server");
    let got = receiver.wait_for(1).await;
    assert_eq!(
        got[0].header("host"),
        Some(format!("hooks.example.com:{}", front.addr().port()).as_str())
    );

    // A private address beside a public one sends them all directly.
    let lan = SocketAddr::from(([192, 168, 1, 13], 443));
    let refusing = RecordingDialer::refusing();
    let mixed = HttpTransport::new(
        ScriptedResolver::new(vec![vec![public(443), lan]]),
        refusing.clone(),
    )
    .through(through(&proxy, ""));
    assert_eq!(
        mixed
            .send(request("https://mixed.example.com/in"), true)
            .await,
        Err(SendError::Connect)
    );
    assert_eq!(refusing.dialed(), [public(443), lan]);

    // And so does a private address written in the URL.
    let literal = HttpTransport::new(ScriptedResolver::new(Vec::new()), refusing.clone())
        .through(through(&proxy, ""));
    for url in ["https://10.0.0.7/in", "http://192.168.1.13:8080/in"] {
        assert_eq!(
            literal.send(request(url), true).await,
            Err(SendError::Connect),
            "{url}"
        );
    }
    assert_eq!(
        refusing.dialed()[2..],
        [
            SocketAddr::from(([10, 0, 0, 7], 443)),
            SocketAddr::from(([192, 168, 1, 13], 8080)),
        ]
    );
    assert!(proxy.asked().is_empty(), "the proxy never heard of them");
}

#[tokio::test]
async fn a_proxy_that_refuses_fails_the_delivery_to_connect() {
    let receiver = Receiver::start().await;
    let proxy = TestProxy::start(receiver.addr()).await;
    proxy.answer(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n");
    let second = SocketAddr::from(([93, 184, 215, 15], 443));
    let resolver = ScriptedResolver::new(vec![vec![public(443), second]]);
    let transport = HttpTransport::new(resolver.clone(), RecordingDialer::refusing())
        .through(through(&proxy, ""));

    assert_eq!(
        transport
            .send(request("https://hooks.example.com/"), false)
            .await,
        Err(SendError::Connect)
    );
    let targets: Vec<String> = proxy
        .asked()
        .into_iter()
        .map(|asked| asked.target)
        .collect();
    assert_eq!(
        targets,
        [public(443).to_string(), second.to_string()],
        "each address checked, in order"
    );

    // A proxy that cannot be reached fails it the same way.
    let closed = TcpListener::bind("127.0.0.1:0").await.expect("a free port");
    let nowhere = closed.local_addr().expect("bound");
    drop(closed);
    let url = format!("http://{nowhere}");
    let unreachable =
        Proxies::from_vars(|name| (name == "HTTPS_PROXY").then(|| url.clone())).expect("proxies");
    let transport =
        HttpTransport::new(resolver, RecordingDialer::refusing()).through(Arc::new(unreachable));
    assert_eq!(
        transport
            .send(request("https://hooks.example.com/"), false)
            .await,
        Err(SendError::Connect)
    );
    assert!(receiver.received().is_empty());
}
