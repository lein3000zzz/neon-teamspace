//! Large answers on their way: an answer built whole in memory, such as a large page's
//! markdown or a version of it, stays there until its client has taken the last of it, and a
//! client that reads slowly keeps it so as long as it likes. Each client has at most
//! [`PER_CLIENT`] answers of [`LARGE`] or more on their way at once; one more is answered
//! with `503 busy` instead, and its answer dropped. A client is the person a request
//! authenticated as, their agents with them, or else the source it came from, an IPv4
//! address or an IPv6 /64. Answers streamed as they are made, such as files and exports,
//! hold little of themselves at once, and are not counted.
//!
//! A request that changes something and may answer large, as an edit of a page's content
//! answers its markdown, takes its turn before it changes anything, through
//! [`AnsweredFor::turn_ahead`]: refused then, it changed nothing, and is safe to send again.
//! Its answer keeps the turn while it is large, and gives it back at once otherwise.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use axum::body::{Body, HttpBody as _};
use axum::extract::{ConnectInfo, Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use http_body_util::BodyExt as _;
use neon_domain::network::client_source;
use tracing::warn;
use uuid::Uuid;

use super::error::ApiError;
use super::web::WebConfig;

/// The size from which an answer counts as large.
pub(crate) const LARGE: u64 = 256 * 1024;

/// How many large answers one client has on their way at once.
pub(crate) const PER_CLIENT: usize = 8;

/// When a client refused one more should try again.
const BUSY_RETRY: Duration = Duration::from_secs(1);

/// The large answers on their way, by client.
#[derive(Debug)]
pub struct LargeAnswers {
    per_client: usize,
    running: Arc<Mutex<HashMap<String, usize>>>,
}

impl LargeAnswers {
    pub fn new(per_client: usize) -> Self {
        Self {
            per_client: per_client.max(1),
            running: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// A turn of `client`'s, while they have fewer answers on their way than they may.
    fn turn(&self, client: String) -> Option<Turn> {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        let count = running.entry(client.clone()).or_default();
        if *count >= self.per_client {
            return None;
        }
        *count += 1;
        Some(Turn {
            running: Arc::clone(&self.running),
            client,
        })
    }
}

impl Default for LargeAnswers {
    fn default() -> Self {
        Self::new(PER_CLIENT)
    }
}

/// A large answer's place among its client's, given back as the answer is dropped: once
/// sent, or once its connection is gone.
#[derive(Debug)]
struct Turn {
    running: Arc<Mutex<HashMap<String, usize>>>,
    client: String,
}

impl Turn {
    /// Passes an error of the answer's body on, so the body's adapter holds the turn.
    fn pass<E>(&self, error: E) -> E {
        error
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = running.get_mut(&self.client) {
            *count -= 1;
            if *count == 0 {
                running.remove(&self.client);
            }
        }
    }
}

/// Whom a request's answer is for, which authentication notes: the person it authenticated
/// as, or else the source it came from; and a turn the request took ahead of its work.
#[derive(Debug, Clone)]
pub(crate) struct AnsweredFor {
    person: Arc<OnceLock<Uuid>>,
    source: String,
    answers: Arc<LargeAnswers>,
    ahead: Arc<Mutex<Option<Turn>>>,
}

impl AnsweredFor {
    fn new(answers: Arc<LargeAnswers>, source: String) -> Self {
        Self {
            person: Arc::default(),
            source,
            answers,
            ahead: Arc::default(),
        }
    }

    /// Notes the person an authenticated request is theirs: an agent's owner, or the
    /// person themselves.
    pub(crate) fn note(&self, person: Uuid) {
        let _ = self.person.set(person);
    }

    /// The client the answer is for, as the module docs say.
    fn client(&self) -> String {
        match self.person.get() {
            Some(person) => format!("person:{person}"),
            None => format!("source:{}", self.source),
        }
    }

    /// Takes a turn of the client's for an answer that may be large, before the request
    /// does its work, as the module docs describe: refused with `busy` while the client has
    /// as many large answers on their way as they may. Call it once authenticated.
    pub(crate) fn turn_ahead(&self) -> Result<(), ApiError> {
        let mut ahead = self.ahead.lock().unwrap_or_else(PoisonError::into_inner);
        if ahead.is_none() {
            *ahead = Some(self.answers.turn(self.client()).ok_or_else(busy)?);
        }
        Ok(())
    }

    /// The turn taken ahead, if any.
    fn taken(&self) -> Option<Turn> {
        self.ahead
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }
}

/// The refusal of a client with as many large answers on their way as they may.
fn busy() -> ApiError {
    warn!("too many large answers on their way to one client");
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "busy",
        "too many large answers are on their way to you: read them, then ask again",
    )
    .with_retry_after(BUSY_RETRY)
}

/// Counts each large answer against its client's, as the module docs describe.
pub(super) async fn hold_large_answers(
    State((answers, web)): State<(Arc<LargeAnswers>, Arc<WebConfig>)>,
    mut request: Request,
    next: Next,
) -> Response {
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(addr)| addr.ip());
    let source = client_source(&web.client_ip(peer, request.headers()));
    let answered_for = AnsweredFor::new(Arc::clone(&answers), source);
    request.extensions_mut().insert(answered_for.clone());
    let response = next.run(request).await;
    // A turn taken ahead goes back here when the answer is small.
    let ahead = answered_for.taken();
    if response.body().size_hint().lower() < LARGE {
        return response;
    }
    let turn = match ahead {
        Some(turn) => turn,
        None => match answers.turn(answered_for.client()) {
            Some(turn) => turn,
            None => return busy().into_response(),
        },
    };
    response.map(|body| Body::new(body.map_err(move |error| turn.pass(error))))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use axum::http::Method;
    use axum::routing::{get, patch};
    use axum::{Extension, Router, middleware};
    use tower::ServiceExt as _;

    use super::*;

    fn app(answers: Arc<LargeAnswers>) -> Router {
        app_counting(answers, Arc::default())
    }

    /// The app, with `/change` and `/change-small`, which take their turn ahead, then count
    /// in `made` the changes they make.
    fn app_counting(answers: Arc<LargeAnswers>, made: Arc<AtomicUsize>) -> Router {
        let web = Arc::new(WebConfig::new(None, Vec::new()));
        let change = |large: bool| {
            let made = Arc::clone(&made);
            move |Extension(answered_for): Extension<AnsweredFor>| async move {
                answered_for.turn_ahead()?;
                made.fetch_add(1, Ordering::SeqCst);
                let size = if large { LARGE as usize } else { 1 };
                Ok::<_, ApiError>(vec![b'x'; size])
            }
        };
        Router::new()
            .route("/large", get(|| async { vec![b'x'; LARGE as usize] }))
            .route("/small", get(|| async { "small" }))
            .route("/change", patch(change(true)))
            .route("/change-small", patch(change(false)))
            .layer(middleware::from_fn_with_state(
                (answers, web),
                hold_large_answers,
            ))
    }

    async fn ask(app: &Router, path: &str) -> Response {
        send(app, Method::GET, path).await
    }

    async fn send(app: &Router, method: Method, path: &str) -> Response {
        app.clone()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri(path)
                    .body(Body::empty())
                    .expect("a request"),
            )
            .await
            .expect("answered")
    }

    #[tokio::test]
    async fn a_change_that_may_answer_large_is_refused_before_it_is_made() {
        let made = Arc::new(AtomicUsize::new(0));
        let app = app_counting(Arc::new(LargeAnswers::new(2)), Arc::clone(&made));
        let first = ask(&app, "/large").await;
        let second = ask(&app, "/large").await;
        assert_eq!(second.status(), StatusCode::OK);

        // With the client's turns taken, the change is refused before it is made, so it is
        // safe to send again.
        let refused = send(&app, Method::PATCH, "/change").await;
        assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(refused.headers().contains_key("retry-after"));
        assert_eq!(made.load(Ordering::SeqCst), 0);

        // With one free, it is made, and its large answer keeps the turn until it is read.
        drop(first);
        let changed = send(&app, Method::PATCH, "/change").await;
        assert_eq!(changed.status(), StatusCode::OK);
        assert_eq!(made.load(Ordering::SeqCst), 1);
        assert_eq!(
            ask(&app, "/large").await.status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        let read = changed.into_body().collect().await.expect("read");
        assert_eq!(read.to_bytes().len(), LARGE as usize);

        // A small answer gives its turn back at once.
        let small = send(&app, Method::PATCH, "/change-small").await;
        assert_eq!(small.status(), StatusCode::OK);
        assert_eq!(made.load(Ordering::SeqCst), 2);
        let third = ask(&app, "/large").await;
        assert_eq!(third.status(), StatusCode::OK);
        drop((second, third, small));
    }

    #[tokio::test]
    async fn a_client_has_a_few_large_answers_on_their_way_at_once() {
        let app = app(Arc::new(LargeAnswers::new(2)));
        let first = ask(&app, "/large").await;
        let second = ask(&app, "/large").await;
        assert_eq!(first.status(), StatusCode::OK);
        assert_eq!(second.status(), StatusCode::OK);
        // Its size is still told.
        assert_eq!(first.body().size_hint().exact(), Some(LARGE));

        let refused = ask(&app, "/large").await;
        assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(refused.headers().contains_key("retry-after"));
        // Small answers are not counted.
        assert_eq!(ask(&app, "/small").await.status(), StatusCode::OK);

        // An answer read to its end gives its turn back.
        let read = first.into_body().collect().await.expect("read");
        assert_eq!(read.to_bytes().len(), LARGE as usize);
        let third = ask(&app, "/large").await;
        assert_eq!(third.status(), StatusCode::OK);
        assert_eq!(
            ask(&app, "/large").await.status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        // One dropped unread, as when its connection is gone, does too.
        drop(second);
        assert_eq!(ask(&app, "/large").await.status(), StatusCode::OK);
        drop(third);
    }
}
