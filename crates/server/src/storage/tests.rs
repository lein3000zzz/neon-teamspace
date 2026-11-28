//! The store's client against a receiver on loopback, directly and through a proxy.

use object_store::client::HttpRequestBody;

use super::*;
use crate::proxy::testing::TestProxy;
use crate::webhooks::receiver::Receiver;

async fn get(connector: &S3Connector, url: &str) -> u16 {
    let client = connector
        .connect(&ClientOptions::default())
        .expect("a client");
    let request = axum::http::Request::builder()
        .method("GET")
        .uri(url)
        .body(HttpRequestBody::empty())
        .expect("a request");
    client
        .execute(request)
        .await
        .expect("an answer")
        .status()
        .as_u16()
}

#[tokio::test]
async fn the_store_is_reached_through_the_proxy_unless_no_proxy_names_it() {
    let receiver = Receiver::start().await;
    let proxy = TestProxy::start(receiver.addr()).await;
    let connector = S3Connector::through(Arc::new(proxy.proxies("127.0.0.1,seaweedfs")));

    assert_eq!(
        get(&connector, "http://s3.example.test:9000/neon/key").await,
        200
    );
    let asked = proxy.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].target, "s3.example.test:9000");
    let got = receiver.received();
    assert_eq!(got[0].path, "/neon/key");
    assert_eq!(got[0].header("host"), Some("s3.example.test:9000"));

    assert_eq!(
        get(&connector, &receiver.url("/neon/direct")).await,
        200,
        "an endpoint NO_PROXY names is reached directly"
    );
    assert_eq!(proxy.asked().len(), 1);
    assert_eq!(receiver.received().len(), 2);
}

#[tokio::test]
async fn without_proxies_the_store_is_reached_directly() {
    let receiver = Receiver::start().await;

    assert_eq!(
        get(&S3Connector::default(), &receiver.url("/neon/key")).await,
        200
    );
    assert_eq!(receiver.received()[0].path, "/neon/key");
}
