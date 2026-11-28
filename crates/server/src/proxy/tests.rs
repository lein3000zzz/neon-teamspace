//! Reading the variables, matching `NO_PROXY`, and tunnels through a proxy on loopback.

use std::collections::HashMap;
use std::net::SocketAddr;

use tokio::net::TcpListener;

use super::testing::TestProxy;
use super::*;

fn read(vars: &[(&str, &str)]) -> Result<Proxies, ProxyError> {
    let vars: HashMap<String, String> = vars
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    Proxies::from_vars(|name| vars.get(name).cloned())
}

fn address(proxy: Option<&Proxy>) -> Option<String> {
    proxy.map(Proxy::address)
}

#[test]
fn without_variables_everything_connects_directly() {
    let proxies = read(&[]).expect("read");

    assert!(proxies.https().is_none());
    assert!(proxies.http().is_none());
    assert_eq!(proxies.bypass(), &NoProxy::default());
    assert!(proxies.proxy_for(true, "api.github.com").is_none());
    assert!(proxies.proxy_for(false, "seaweedfs").is_none());
}

#[test]
fn each_scheme_has_its_own_proxy() {
    let proxies = read(&[
        ("HTTPS_PROXY", "http://192.168.1.10:3128"),
        ("HTTP_PROXY", "http://plain.internal:8080/"),
    ])
    .expect("read");

    assert_eq!(
        address(proxies.proxy_for(true, "api.github.com")).as_deref(),
        Some("192.168.1.10:3128")
    );
    assert_eq!(
        address(proxies.proxy_for(false, "example.com")).as_deref(),
        Some("plain.internal:8080")
    );

    let https_only = read(&[("HTTPS_PROXY", "http://192.168.1.10:3128")]).expect("read");
    assert!(
        https_only.proxy_for(false, "example.com").is_none(),
        "HTTPS_PROXY says nothing of http destinations"
    );
    let url = |raw: &str| Url::parse(raw).expect("a URL");
    assert!(https_only.for_url(&url("https://example.com/")).is_some());
    assert!(https_only.for_url(&url("http://example.com/")).is_none());
    assert!(https_only.for_url(&url("ftp://example.com/")).is_none());
}

#[test]
fn the_uppercase_name_wins_and_blank_is_unset() {
    let both = read(&[
        ("HTTPS_PROXY", "http://upper:1"),
        ("https_proxy", "http://lower:2"),
        ("NO_PROXY", "upper.example"),
        ("no_proxy", "lower.example"),
    ])
    .expect("read");
    assert_eq!(address(both.https()).as_deref(), Some("upper:1"));
    assert!(both.bypass().matches("upper.example"));
    assert!(!both.bypass().matches("lower.example"));

    let lower = read(&[
        ("https_proxy", "http://lower:2"),
        ("http_proxy", "http://lower:3"),
        ("no_proxy", "lower.example"),
    ])
    .expect("read");
    assert_eq!(address(lower.https()).as_deref(), Some("lower:2"));
    assert_eq!(address(lower.http()).as_deref(), Some("lower:3"));
    assert!(lower.bypass().matches("lower.example"));

    let blank = read(&[
        ("HTTPS_PROXY", ""),
        ("https_proxy", "http://lower:2"),
        ("HTTP_PROXY", "  "),
        ("NO_PROXY", ""),
        ("no_proxy", "lower.example"),
    ])
    .expect("read");
    assert_eq!(
        address(blank.https()).as_deref(),
        Some("lower:2"),
        "a blank uppercase variable is unset, so the lowercase one counts"
    );
    assert!(blank.http().is_none(), "blank is unset");
    assert!(blank.bypass().matches("lower.example"));
}

#[test]
fn proxy_urls_are_http_with_optional_credentials() {
    let plain = read(&[("HTTPS_PROXY", "192.168.1.10:3128")]).expect("read");
    let proxy = plain.https().expect("a proxy");
    assert_eq!(proxy.address(), "192.168.1.10:3128", "no scheme is http://");
    assert!(!proxy.has_credentials());

    let default_port = read(&[("HTTPS_PROXY", "http://proxy.internal")]).expect("read");
    assert_eq!(
        default_port.https().expect("a proxy").address(),
        "proxy.internal:80"
    );

    let ipv6 = read(&[("HTTPS_PROXY", "http://[fd00::10]:3128")]).expect("read");
    assert_eq!(ipv6.https().expect("a proxy").address(), "[fd00::10]:3128");

    let upper = read(&[("HTTPS_PROXY", "HTTP://Proxy.Internal:3128")]).expect("read");
    assert_eq!(
        upper.https().expect("a proxy").address(),
        "proxy.internal:3128"
    );

    let with = read(&[(
        "HTTPS_PROXY",
        "http://neon:p%40ss%3Aword@proxy.internal:3128",
    )])
    .expect("read");
    let proxy = with.https().expect("a proxy");
    assert!(proxy.has_credentials());
    assert_eq!(
        proxy.authorization.as_ref().map(Secret::expose),
        // neon:p@ss:word
        Some("Basic bmVvbjpwQHNzOndvcmQ=")
    );
    let user_only = read(&[("HTTPS_PROXY", "http://neon@proxy.internal:3128")]).expect("read");
    assert_eq!(
        user_only
            .https()
            .and_then(|proxy| proxy.authorization.as_ref())
            .map(Secret::expose),
        // neon:
        Some("Basic bmVvbjo=")
    );
}

#[test]
fn credentials_are_never_shown() {
    let proxies = read(&[
        ("HTTPS_PROXY", "http://neon:hunter2@proxy.internal:3128"),
        ("NO_PROXY", "localhost"),
    ])
    .expect("read");
    let proxy = proxies.https().expect("a proxy");

    for shown in [
        format!("{proxies:?}"),
        format!("{proxy:?}"),
        proxy.to_string(),
        proxy.address(),
    ] {
        assert!(!shown.contains("hunter2"), "{shown}");
        assert!(!shown.contains("neon:"), "{shown}");
    }
    assert_eq!(proxy.to_string(), "http://proxy.internal:3128");
}

#[test]
fn proxies_the_server_cannot_use_stop_it_without_showing_the_value() {
    for (value, error) in [
        (
            "https://neon:hunter2@proxy.internal:3128",
            ProxyError::Scheme("HTTPS_PROXY", "https".to_owned()),
        ),
        (
            "socks5://neon:hunter2@proxy.internal:1080",
            ProxyError::Scheme("HTTPS_PROXY", "socks5".to_owned()),
        ),
        (
            "http://neon:hunter2@proxy internal:3128",
            ProxyError::NotAUrl("HTTPS_PROXY"),
        ),
        ("http://:3128", ProxyError::NotAUrl("HTTPS_PROXY")),
    ] {
        let refused = read(&[("HTTPS_PROXY", value)]).expect_err(value);
        assert_eq!(refused, error, "{value}");
        assert!(!refused.to_string().contains("hunter2"), "{refused}");
    }

    let lower = read(&[("http_proxy", "https://proxy.internal")]).expect_err("https");
    assert_eq!(
        lower.to_string(),
        "http_proxy: https:// proxies are not supported, only http:// ones; https destinations \
         stay encrypted end to end through those"
    );
}

#[test]
fn no_proxy_matches_names_and_the_names_under_them() {
    let no = NoProxy::parse("example.com, .internal.test,*.corp.test, Seaweedfs, ts.net.");

    for host in [
        "example.com",
        "api.example.com",
        "a.b.example.com",
        "EXAMPLE.com",
        "example.com.",
        "internal.test",
        "s3.internal.test",
        "corp.test",
        "git.corp.test",
        "seaweedfs",
        "SEAWEEDFS",
        "node.tail1234.ts.net",
    ] {
        assert!(no.matches(host), "{host} stays direct");
    }
    for host in [
        "notexample.com",
        "example.com.evil.test",
        "example.co",
        "seaweedfs.example",
        "xseaweedfs",
        "postgres",
        "93.184.215.14",
    ] {
        assert!(!no.matches(host), "{host} goes through the proxy");
    }
}

#[test]
fn no_proxy_matches_addresses_and_ranges() {
    let no = NoProxy::parse(
        "127.0.0.1,::1,100.64.0.0/10, fd7a:115c:a1e0::/48 ,192.168.1.0/24,[fd00::7]:8080",
    );

    for host in [
        "127.0.0.1",
        "::1",
        "[::1]",
        "100.101.102.103",
        "[fd7a:115c:a1e0::1]",
        "192.168.1.254",
        "[fd00::7]",
    ] {
        assert!(no.matches(host), "{host} stays direct");
    }
    for host in [
        "127.0.0.2",
        "192.168.2.1",
        "100.128.0.1",
        "[fd00::8]",
        // A name is never matched by the addresses it might resolve to.
        "localhost",
        "router.lan",
    ] {
        assert!(!no.matches(host), "{host} goes through the proxy");
    }
    assert!(
        !NoProxy::parse("localhost").matches("127.0.0.1"),
        "nor an address by a name"
    );
}

#[test]
fn no_proxy_ignores_ports_and_blank_entries() {
    let no = NoProxy::parse(" , seaweedfs:8333,,10.0.0.5:9000, ,");

    assert!(no.matches("seaweedfs"), "on any port");
    assert!(no.matches("10.0.0.5"));
    assert!(!no.matches("10.0.0.6"));
    assert_eq!(no.to_string(), "seaweedfs,10.0.0.5");
    assert_eq!(NoProxy::parse(" , ,"), NoProxy::default());
    assert!(!NoProxy::parse("").matches("anything"));
}

#[test]
fn no_proxy_star_keeps_every_host_direct() {
    for value in ["*", "example.com, *"] {
        let no = NoProxy::parse(value);
        for host in [
            "api.github.com",
            "93.184.215.14",
            "[2001:db8::1]",
            "seaweedfs",
        ] {
            assert!(no.matches(host), "{value}: {host}");
        }
    }
    let proxies = read(&[("HTTPS_PROXY", "http://proxy:3128"), ("NO_PROXY", "*")]).expect("read");
    assert!(proxies.proxy_for(true, "api.github.com").is_none());
}

#[test]
fn no_proxy_applies_to_both_schemes() {
    let proxies = read(&[
        ("HTTPS_PROXY", "http://proxy:3128"),
        ("HTTP_PROXY", "http://proxy:3128"),
        ("NO_PROXY", "seaweedfs,.internal"),
    ])
    .expect("read");

    assert!(proxies.proxy_for(false, "seaweedfs").is_none());
    assert!(proxies.proxy_for(true, "s3.internal").is_none());
    assert!(proxies.proxy_for(true, "api.github.com").is_some());
    assert!(proxies.proxy_for(false, "example.com").is_some());
}

#[test]
fn answers_are_read_by_their_status_line() {
    assert_eq!(status(b"HTTP/1.1 200 Connection established"), Ok(200));
    assert_eq!(status(b"HTTP/1.0 200\r\nVia: x"), Ok(200));
    assert_eq!(
        status(b"HTTP/1.1 407 Proxy Authentication Required"),
        Ok(407)
    );
    let heads: [&[u8]; 5] = [
        b"HTTP/2 200",
        b"SSH-2.0-OpenSSH_9.9",
        b"HTTP/1.1 20 OK",
        b"HTTP/1.1 2000 OK",
        b"",
    ];
    for head in heads {
        assert!(status(head).is_err(), "{}", String::from_utf8_lossy(head));
    }
    assert_eq!(authority("::1", 443), "[::1]:443");
    assert_eq!(authority("[::1]", 443), "[::1]:443");
    assert_eq!(authority("example.com", 80), "example.com:80");
}

/// Echoes what each connection sends.
async fn echo() -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a free port");
    let addr = listener.local_addr().expect("bound");
    let task = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut read, mut write) = stream.split();
                let _ = tokio::io::copy(&mut read, &mut write).await;
            });
        }
    });
    (addr, task)
}

async fn round_trip(stream: &mut TcpStream) -> Vec<u8> {
    stream.write_all(b"ping").await.expect("written");
    let mut back = [0_u8; 4];
    stream.read_exact(&mut back).await.expect("read");
    back.to_vec()
}

#[tokio::test]
async fn a_tunnel_carries_bytes_to_the_destination_the_proxy_reaches() {
    let (echo, task) = echo().await;
    let proxy = TestProxy::start(echo).await;
    let proxies = proxy.proxies("");

    let mut stream = proxies
        .connect(true, "echo.example.test", 443)
        .await
        .expect("a tunnel");
    assert_eq!(round_trip(&mut stream).await, b"ping");

    let mut plain = proxies.connect(false, "::1", 8080).await.expect("a tunnel");
    assert_eq!(round_trip(&mut plain).await, b"ping");

    let asked = proxy.asked();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[0].method, "CONNECT");
    assert_eq!(asked[0].target, "echo.example.test:443");
    assert_eq!(asked[0].header("host"), Some("echo.example.test:443"));
    assert_eq!(asked[0].header("proxy-authorization"), None);
    assert_eq!(asked[1].target, "[::1]:8080");
    task.abort();
}

#[tokio::test]
async fn a_tunnel_sends_the_credentials_the_proxy_asks_for() {
    let (echo, task) = echo().await;
    let proxy = TestProxy::with_credentials(echo, "neon", "p@ss:word").await;
    let url = format!("http://neon:p%40ss%3Aword@{}", proxy.addr());
    let with = read(&[("HTTPS_PROXY", url.as_str())]).expect("read");

    let mut stream = with
        .connect(true, "echo.example.test", 443)
        .await
        .expect("a tunnel");
    assert_eq!(round_trip(&mut stream).await, b"ping");
    assert_eq!(
        proxy.asked()[0].header("proxy-authorization"),
        Some("Basic bmVvbjpwQHNzOndvcmQ=")
    );

    let url = format!("http://neon:hunter2@{}", proxy.addr());
    let wrong = read(&[("HTTPS_PROXY", url.as_str())]).expect("read");
    let refused = wrong
        .https()
        .expect("a proxy")
        .tunnel("echo.example.test:443")
        .await
        .expect_err("refused");
    assert!(
        matches!(refused, TunnelError::Credentials { .. }),
        "{refused}"
    );
    assert!(refused.is_the_proxys());
    assert_eq!(
        refused.to_string(),
        format!(
            "the proxy at {} answered 407: it asks for credentials, or refused those its URL gives",
            proxy.addr()
        )
    );
    assert!(!refused.to_string().contains("hunter2"));
    task.abort();
}

#[tokio::test]
async fn a_proxy_that_refuses_or_misbehaves_opens_no_tunnel() {
    let (echo, task) = echo().await;
    let proxy = TestProxy::start(echo).await;
    let tunnel = || async {
        proxy
            .proxies("")
            .https()
            .expect("a proxy")
            .tunnel("blocked.example.test:443")
            .await
            .expect_err("no tunnel")
    };

    proxy.answer(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 6\r\n\r\nno way");
    let refused = tunnel().await;
    assert!(
        matches!(refused, TunnelError::Refused { status: 403, .. }),
        "{refused}"
    );
    assert!(!refused.is_the_proxys());
    assert_eq!(
        refused.to_string(),
        format!(
            "the proxy at {} would not connect to blocked.example.test:443: it answered 403",
            proxy.addr()
        )
    );
    assert_eq!(refused.reason(), "403");

    let broken: [(&[u8], &str); 4] = [
        (
            b"HTTP/1.1 200 OK\r\n\r\nearly",
            "it sent data before the tunnel carried any",
        ),
        (b"SSH-2.0-OpenSSH_9.9\r\n\r\n", "its answer is not HTTP/1"),
        (
            b"HTTP/1.1 200 OK\r\n",
            "it closed the connection without answering",
        ),
        (
            &[b'x'; MAX_ANSWER_HEAD + 2048],
            "its answer's head is too long",
        ),
    ];
    for (answer, why) in broken {
        proxy.answer(answer);
        let broken = tunnel().await;
        assert!(
            matches!(broken, TunnelError::Protocol { why: said, .. } if said == why),
            "{broken}"
        );
    }

    let closed = TcpListener::bind("127.0.0.1:0").await.expect("a free port");
    let nowhere = closed.local_addr().expect("bound");
    drop(closed);
    let url = format!("http://{nowhere}");
    let unreachable = read(&[("HTTPS_PROXY", url.as_str())])
        .expect("read")
        .connect(true, "example.test", 443)
        .await
        .expect_err("no proxy there");
    assert_eq!(
        unreachable.to_string(),
        format!("the proxy at {nowhere} could not be reached")
    );
    task.abort();
}

#[tokio::test]
async fn hosts_no_proxy_names_connect_directly() {
    let (echo, task) = echo().await;
    let proxy = TestProxy::start(echo).await;
    let proxies = proxy.proxies("127.0.0.1");

    let mut stream = proxies
        .connect(false, "127.0.0.1", echo.port())
        .await
        .expect("connected");
    assert_eq!(round_trip(&mut stream).await, b"ping");

    assert!(proxy.asked().is_empty(), "the proxy saw nothing");
    task.abort();
}
