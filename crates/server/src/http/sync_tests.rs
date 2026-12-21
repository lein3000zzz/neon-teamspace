//! Real-time sync over real WebSockets: clients with documents of their own converging, a
//! viewer's change refused, the upgrade's checks, content kept across restarts and
//! compaction, access changes, an agent's owner's among them, ended sessions and tokens and
//! the trash's purge closing or limiting connections, and the limits.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use axum::Router;
use axum::http::header::{COOKIE, ORIGIN};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode};
use futures_util::{SinkExt as _, StreamExt as _};
use neon_app::crypto::Envelope;
use neon_app::sync::{Limits as SyncLimits, READ_ONLY};
use neon_blocks::{Block, EDITOR_SCHEMA, SequentialIds};
use serde_json::json;
use sqlx::PgPool;
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio::time::{sleep, timeout};
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::{self, Message as Frame};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use yrs::sync::{Awareness, Message, SyncMessage};
use yrs::updates::decoder::Decode as _;
use yrs::updates::encoder::Encode as _;
use yrs::{
    Doc, ReadTxn as _, StateVector, Text as _, Transact as _, Update, XmlFragment as _,
    XmlFragmentRef, XmlOut,
};

use super::agents_tests::{Bearer, agent, agent_token};
use super::auth_tests::{admin, user};
use super::oauth_tests::{REDIRECT, code, exchange, register, request, tokens, verifier};
use super::pages_tests::{create, general, guest};
use super::tests::state_for;
use super::workspaces_tests::{Browser, Team, id, team};
use super::*;

/// Long enough for any step here; reaching it means something never came.
const PATIENCE: Duration = Duration::from_secs(10);

/// Limits that log at once and never unload or ping while a test runs.
fn quick() -> SyncLimits {
    SyncLimits {
        persist_delay: Duration::from_millis(5),
        idle_unload: Duration::from_secs(3600),
        ..SyncLimits::default()
    }
}

async fn state_of(pool: PgPool, limits: SyncLimits) -> AppState {
    state_for(
        pool,
        Envelope::default(),
        WebConfig::new(None, Vec::new()),
        limits,
    )
    .await
}

/// The router of a state, listening on a free port of loopback.
pub(super) struct Server {
    pub(super) addr: SocketAddr,
    stop: CancellationToken,
    task: JoinHandle<()>,
}

impl Server {
    pub(super) async fn start(app: Router) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("a free port");
        let addr = listener.local_addr().expect("bound");
        let stop = CancellationToken::new();
        let task = tokio::spawn({
            let stop = stop.clone();
            async move {
                axum::serve(listener, app)
                    .with_graceful_shutdown(stop.cancelled_owned())
                    .await
                    .expect("serves");
            }
        });
        Self { addr, stop, task }
    }

    /// Stops listening, and waits until the server let go of its router.
    pub(super) async fn stop(mut self) {
        self.stop.cancel();
        timeout(PATIENCE, &mut self.task)
            .await
            .expect("the server stops")
            .expect("the server's task ends");
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // A test that failed: its runtime ends with it.
        self.task.abort();
    }
}

/// Ends what a test started: its clients' sockets, the live documents, which are saved,
/// and the servers. Nothing then holds the test's database pool, which its end closes:
/// a live document left running would keep the pool's connections from the other tests.
async fn finish(state: &AppState, servers: impl IntoIterator<Item = Server>, peers: Vec<Peer>) {
    drop(peers);
    state.sync.shutdown().await;
    for server in servers {
        server.stop().await;
    }
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

/// Opens a page's WebSocket with `headers`, as the web app's editor of this version does,
/// or answers the status the upgrade got instead.
async fn open(
    addr: SocketAddr,
    page: &str,
    headers: &[(&str, &str)],
) -> Result<Socket, StatusCode> {
    open_at(
        addr,
        &format!("/ws/pages/{page}?schema={EDITOR_SCHEMA}"),
        headers,
    )
    .await
}

/// Opens the WebSocket at `path` with `headers`, or answers the status the upgrade got
/// instead.
async fn open_at(
    addr: SocketAddr,
    path: &str,
    headers: &[(&str, &str)],
) -> Result<Socket, StatusCode> {
    let mut request = format!("ws://{addr}{path}")
        .into_client_request()
        .expect("a request");
    for (name, value) in headers {
        request.headers_mut().insert(
            HeaderName::from_bytes(name.as_bytes()).expect("a header name"),
            HeaderValue::from_str(value).expect("a header value"),
        );
    }
    match timeout(PATIENCE, tokio_tungstenite::connect_async(request))
        .await
        .expect("the handshake ends")
    {
        Ok((socket, _)) => Ok(socket),
        Err(tungstenite::Error::Http(response)) => Err(response.status()),
        Err(error) => panic!("the handshake failed: {error}"),
    }
}

/// What a peer saw of one message from the server.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Event {
    /// The server's sync step 2: the peer has everything the server had.
    Synced,
    Updated,
    Awareness,
    /// An auth message: permission denied for this reason, or granted.
    Told(Option<String>),
    /// A close frame with this code.
    Closed(Option<u16>),
    /// The connection ended without a close frame.
    Ended,
    Other,
}

/// A client with a document of its own, as the browser's y-websocket provider is: it
/// answers the server's sync step 1, applies the server's updates and sends its own.
pub(super) struct Peer {
    socket: Socket,
    doc: Doc,
    fragment: XmlFragmentRef,
    ids: SequentialIds,
}

impl Peer {
    /// Opens the page with a session cookie and syncs.
    pub(super) async fn join(addr: SocketAddr, page: &str, cookie: &str, name: &str) -> Self {
        let socket = open(addr, page, &[(COOKIE.as_str(), cookie)])
            .await
            .expect("the upgrade works");
        let mut peer = Self::over(socket, name);
        peer.sync().await;
        peer
    }

    fn over(socket: Socket, name: &str) -> Self {
        let doc = Doc::new();
        let fragment = neon_blocks::fragment(&doc);
        Self {
            socket,
            doc,
            fragment,
            ids: SequentialIds::new(name),
        }
    }

    async fn send(&mut self, message: &Message) {
        self.socket
            .send(Frame::Binary(message.encode_v1().into()))
            .await
            .expect("sent");
    }

    /// Sends sync step 1 and reads until the server answers it.
    async fn sync(&mut self) {
        let state_vector = self.doc.transact().state_vector();
        self.send(&Message::Sync(SyncMessage::SyncStep1(state_vector)))
            .await;
        self.until("the server's sync step 2", |_, event| {
            *event == Event::Synced
        })
        .await;
    }

    /// Reads and handles what the server sends until `done` holds.
    async fn until(&mut self, what: &str, mut done: impl FnMut(&Doc, &Event) -> bool) -> Event {
        let waited = timeout(PATIENCE, async {
            loop {
                let event = self.read().await;
                if done(&self.doc, &event) {
                    return event;
                }
                assert!(
                    !matches!(event, Event::Closed(_) | Event::Ended),
                    "closed while waiting for {what}: {event:?}"
                );
            }
        })
        .await;
        waited.unwrap_or_else(|_| {
            panic!(
                "waited too long for {what}; the text is {:?}",
                text_of(&self.doc)
            )
        })
    }

    async fn read(&mut self) -> Event {
        match self.socket.next().await {
            Some(Ok(Frame::Binary(data))) => self.handle(&data).await,
            Some(Ok(Frame::Close(frame))) => Event::Closed(frame.map(|frame| frame.code.into())),
            Some(Ok(_)) => Event::Other,
            Some(Err(_)) | None => Event::Ended,
        }
    }

    async fn handle(&mut self, data: &[u8]) -> Event {
        match Message::decode_v1(data).expect("a y-sync message") {
            Message::Sync(SyncMessage::SyncStep1(state_vector)) => {
                let update = self.doc.transact().encode_state_as_update_v1(&state_vector);
                self.send(&Message::Sync(SyncMessage::SyncStep2(update)))
                    .await;
                Event::Other
            }
            Message::Sync(SyncMessage::SyncStep2(update)) => {
                self.apply(&update);
                Event::Synced
            }
            Message::Sync(SyncMessage::Update(update)) => {
                self.apply(&update);
                Event::Updated
            }
            Message::Auth(reason) => Event::Told(reason),
            Message::Awareness(_) => Event::Awareness,
            _ => Event::Other,
        }
    }

    fn apply(&self, update: &[u8]) {
        let update = Update::decode_v1(update).expect("an update");
        self.doc
            .transact_mut()
            .apply_update(update)
            .expect("applies");
    }

    /// Adds a paragraph, as typing in the editor does, and sends the update.
    pub(super) async fn write(&mut self, text: &str) {
        let update = {
            let mut txn = self.doc.transact_mut();
            neon_blocks::append(
                &mut txn,
                &self.fragment,
                &[Block::paragraph(text)],
                &mut self.ids,
                neon_blocks::Deadline::NONE,
            )
            .expect("a document");
            txn.encode_update_v1()
        };
        self.send(&Message::Sync(SyncMessage::Update(update))).await;
    }

    /// Types `text` at the end of the first block's text, as a person typing there does,
    /// one key at a time, sending each without waiting for anything back.
    pub(super) async fn type_into_first(&mut self, text: &str) {
        for key in text.chars() {
            let update = {
                let mut txn = self.doc.transact_mut();
                let Some(XmlOut::Element(group)) = self.fragment.first_child() else {
                    panic!("the document has blocks");
                };
                let Some(XmlOut::Element(container)) = group.get(&txn, 0) else {
                    panic!("a first block");
                };
                let Some(XmlOut::Element(content)) = container.get(&txn, 0) else {
                    panic!("its content");
                };
                let Some(XmlOut::Text(run)) = content.get(&txn, 0) else {
                    panic!("its text");
                };
                let end = run.len(&txn);
                run.insert(&mut txn, end, &key.to_string());
                txn.encode_update_v1()
            };
            self.send(&Message::Sync(SyncMessage::Update(update))).await;
        }
    }

    /// The document's text as the peer has it.
    pub(super) fn text(&self) -> String {
        text_of(&self.doc)
    }

    /// Reads until the document's text is `text`, if it is not yet.
    pub(super) async fn until_text(&mut self, text: &str) {
        if text_of(&self.doc) != text {
            self.until(&format!("the text {text:?}"), |doc, _| text_of(doc) == text)
                .await;
        }
    }

    /// Reads until the server closes the connection, and returns its close code.
    async fn closed(&mut self) -> Option<u16> {
        match self
            .until("the connection to close", |_, event| {
                matches!(event, Event::Closed(_) | Event::Ended)
            })
            .await
        {
            Event::Closed(code) => code,
            _ => None,
        }
    }
}

fn text_of(doc: &Doc) -> String {
    neon_blocks::read_doc(doc)
        .expect("the document reads as blocks")
        .plain_text()
}

/// The page's document as the database has it: its snapshot with the updates after it, read
/// at one moment.
async fn saved(pool: &PgPool, page: Uuid) -> Doc {
    let doc = Doc::new();
    let saved = neon_store::documents::saved(pool, page)
        .await
        .expect("read");
    {
        let mut txn = doc.transact_mut();
        for update in saved
            .snapshot
            .map(|snapshot| snapshot.state)
            .into_iter()
            .chain(saved.updates.into_iter().map(|logged| logged.update))
        {
            txn.apply_update(Update::decode_v1(&update).expect("decodes"))
                .expect("applies");
        }
    }
    doc
}

/// The page's latest snapshot alone, without the updates logged after it; `None` before the
/// first.
async fn snapshot_of(pool: &PgPool, page: Uuid) -> Option<Doc> {
    let snapshot = neon_store::documents::snapshot(pool, page)
        .await
        .expect("read")?;
    let doc = Doc::new();
    doc.transact_mut()
        .apply_update(Update::decode_v1(&snapshot.state).expect("decodes"))
        .expect("applies");
    Some(doc)
}

/// Whether the page's latest snapshot alone holds every change `written` counts. A snapshot
/// is saved in one transaction with what it records on the page, its text among them, so
/// once it holds a change they do too; the log after it tells nothing of them.
async fn compacted(pool: &PgPool, page: Uuid, written: &StateVector) -> bool {
    snapshot_of(pool, page)
        .await
        .is_some_and(|snapshot| snapshot.transact().state_vector() == *written)
}

/// The text search reads of the page.
async fn search_text(pool: &PgPool, page: Uuid) -> Option<String> {
    sqlx::query_scalar("SELECT search_text FROM pages WHERE id = $1")
        .bind(page)
        .fetch_one(pool)
        .await
        .expect("read")
}

async fn logged_updates<'c>(executor: impl sqlx::PgExecutor<'c>, page: Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM page_updates WHERE page_id = $1")
        .bind(page)
        .fetch_one(executor)
        .await
        .expect("counted")
}

async fn has_snapshot(pool: &PgPool, page: Uuid) -> bool {
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM page_snapshots WHERE page_id = $1)")
        .bind(page)
        .fetch_one(pool)
        .await
        .expect("read")
}

/// Whether a statement recording what a snapshot says of a page waits for a lock: on the
/// page's row, which a test holds.
async fn waits_for_a_page_row(pool: &PgPool) -> bool {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM pg_stat_activity
                        WHERE datname = current_database() AND wait_event_type = 'Lock'
                          AND query LIKE 'UPDATE pages%')",
    )
    .fetch_one(pool)
    .await
    .expect("read")
}

type Held = std::sync::Mutex<Option<sqlx::Transaction<'static, sqlx::Postgres>>>;

/// The next change to a page stopped at the two moments a slow server shows it at: while
/// the log's table is held the change cannot be logged, so the log is empty though the
/// change was made; while the page's row is held the snapshot that takes it in cannot
/// record its text, so it is not saved though the change is logged.
#[derive(Default)]
struct Stall {
    log: Held,
    row: Held,
}

impl Stall {
    /// Holds the log's table and the page's row, until each is let go.
    async fn hold(&self, pool: &PgPool, page: Uuid) {
        let mut log = pool.begin().await.expect("a transaction");
        sqlx::query("LOCK TABLE page_updates IN SHARE MODE")
            .execute(&mut *log)
            .await
            .expect("locked");
        let mut row = pool.begin().await.expect("a transaction");
        sqlx::query("SELECT 1 FROM pages WHERE id = $1 FOR NO KEY UPDATE")
            .bind(page)
            .execute(&mut *row)
            .await
            .expect("locked");
        *self.log.lock().expect("held") = Some(log);
        *self.row.lock().expect("held") = Some(row);
    }

    /// Lets changes be logged, if they were held.
    async fn let_log(&self) {
        Self::let_go(&self.log).await;
    }

    /// Lets the snapshot record the page's text, if it was held.
    async fn let_row(&self) {
        Self::let_go(&self.row).await;
    }

    async fn let_go(held: &Held) {
        let taken = held.lock().expect("held").take();
        if let Some(transaction) = taken {
            transaction.rollback().await.expect("let go");
        }
    }
}

/// A wait for a [`Stall`]ed change to be saved, its reads made through a pool of their own,
/// [`watched`]: the third lets the change be logged first, and the fifth and each after it
/// let the snapshot record it. A wait that reads the snapshot alone goes on until the
/// snapshot holds the change. One whose reads are not of one moment ends too soon: one that
/// finds the log empty in its second read, and the snapshot and the log after it holding
/// every change in its next, ends while the snapshot still lacks the last.
struct Waiting {
    page: Uuid,
    stall: Stall,
    waiting: AtomicBool,
    /// Those made while waiting.
    reads: AtomicUsize,
}

impl Waiting {
    fn new(page: Uuid) -> Self {
        Self {
            page,
            stall: Stall::default(),
            waiting: AtomicBool::new(false),
            reads: AtomicUsize::new(0),
        }
    }

    fn start(&self) {
        self.reads.store(0, Ordering::SeqCst);
        self.waiting.store(true, Ordering::SeqCst);
    }

    fn stop(&self) {
        self.waiting.store(false, Ordering::SeqCst);
    }

    /// Before a read on `conn`, while waiting.
    async fn read(&self, conn: &mut sqlx::PgConnection) {
        if !self.waiting.load(Ordering::SeqCst) {
            return;
        }
        match self.reads.fetch_add(1, Ordering::SeqCst) + 1 {
            3 => {
                self.stall.let_log().await;
                while logged_updates(&mut *conn, self.page).await == 0 {
                    sleep(Duration::from_millis(5)).await;
                }
            }
            5.. => self.stall.let_row().await,
            _ => {}
        }
    }
}

/// A pool of one connection to `pool`'s database, whose every read `waiting` sees first.
/// The connection is opened by the first read, which it does not see.
async fn watched(pool: &PgPool, waiting: Arc<Waiting>) -> PgPool {
    sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .before_acquire(move |conn, _| {
            let waiting = Arc::clone(&waiting);
            Box::pin(async move {
                waiting.read(conn).await;
                Ok(true)
            })
        })
        .connect_with((*pool.connect_options()).clone())
        .await
        .expect("a pool")
}

/// Waits until `check` holds, polling.
async fn eventually<F, Fut>(what: &str, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    timeout(PATIENCE, async {
        while !check().await {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("waited too long for {what}"));
}

fn uuid(text: &str) -> Uuid {
    text.parse().expect("an id")
}

/// Ada's team, a page in General, and a server.
struct Room<'a> {
    team: Team<'a>,
    page: String,
    server: Server,
}

async fn room<'a>(state: &AppState, app: &'a Router) -> Room<'a> {
    let team = team(state, app).await;
    let general = general(&team.ada, &team.workspace).await;
    let page = create(
        &team.ada,
        &team.workspace,
        json!({"teamspace_id": general}),
        "Notes",
    )
    .await;
    let server = Server::start(app.clone()).await;
    Room { team, page, server }
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn two_clients_converge_on_concurrent_edits(pool: PgPool) {
    let state = state_of(pool.clone(), quick()).await;
    let app = router(state.clone(), false);
    let room = room(&state, &app).await;
    let addr = room.server.addr;
    let mut ada = Peer::join(addr, &room.page, room.team.ada.cookie(), "ada").await;
    ada.write("Agenda").await;
    // Ada's update and Dee's join travel over separate sockets, so Dee's first sync may be
    // answered before the server applies the update; the update then follows.
    let mut dee = Peer::join(addr, &room.page, room.team.dee.cookie(), "dee").await;
    dee.until_text("Agenda").await;

    // Both type at once, each before seeing the other's change.
    ada.write("from Ada").await;
    dee.write("from Dee").await;
    ada.until("Dee's paragraph", |doc, _| {
        text_of(doc).contains("from Dee")
    })
    .await;
    dee.until("Ada's paragraph", |doc, _| {
        text_of(doc).contains("from Ada")
    })
    .await;

    let text = text_of(&ada.doc);
    assert_eq!(text, text_of(&dee.doc));
    let mut lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.remove(0), "Agenda");
    lines.sort_unstable();
    assert_eq!(lines, ["from Ada", "from Dee"]);
    assert_eq!(
        ada.doc.transact().state_vector(),
        dee.doc.transact().state_vector()
    );

    // The log has every change, each with its author.
    let page = uuid(&room.page);
    eventually("the updates to be logged", || async {
        text_of(&saved(&pool, page).await) == text
    })
    .await;
    let authors: Vec<Option<Uuid>> =
        sqlx::query_scalar("SELECT DISTINCT author_id FROM page_updates WHERE page_id = $1")
            .bind(page)
            .fetch_all(&pool)
            .await
            .expect("read");
    assert_eq!(authors.len(), 2, "{authors:?}");
    finish(&state, [room.server], vec![ada, dee]).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_viewer_s_changes_are_refused(pool: PgPool) {
    let state = state_of(pool.clone(), quick()).await;
    let app = router(state.clone(), false);
    let room = room(&state, &app).await;
    let ws = &room.team.workspace;
    user(&state, "gus@example.com").await;
    let gus = guest(&app, &room.team.ada, ws, "gus@example.com").await;
    let gus_id = gus.get("/api/v1/account/me").await.body["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let shared = room
        .team
        .ada
        .post(
            &format!("/api/v1/pages/{}/shares", room.page),
            json!({"user_id": gus_id, "access": "can_view"}),
        )
        .await;
    assert_eq!(shared.status, StatusCode::CREATED, "{}", shared.body);
    let addr = room.server.addr;
    let mut ada = Peer::join(addr, &room.page, room.team.ada.cookie(), "ada").await;
    ada.write("Plan").await;

    // The viewer syncs, its answer to the server's sync step 1 changing nothing, and gets
    // the editor's changes as they come.
    let mut viewer = Peer::join(addr, &room.page, gus.cookie(), "gus").await;
    viewer.until_text("Plan").await;
    // Nor is all it holds, deletions included, as a client sends after reconnecting.
    let everything = viewer
        .doc
        .transact()
        .encode_state_as_update_v1(&StateVector::default());
    viewer
        .send(&Message::Sync(SyncMessage::SyncStep2(everything)))
        .await;
    ada.write("Budget").await;
    viewer.until_text("Plan\nBudget").await;

    viewer.write("Mine now").await;
    assert_eq!(viewer.closed().await, Some(4403));
    // A read-only token is refused alike, and nothing it sent reached the others.
    let token = room.team.ada.token(&["read"]).await;
    let socket = open(addr, &room.page, &[("authorization", &token)])
        .await
        .expect("a read token opens the page");
    let mut reader = Peer::over(socket, "token");
    reader.sync().await;
    reader.write("By token").await;
    assert_eq!(reader.closed().await, Some(4403));

    ada.write("Done").await;
    let mut late = Peer::join(addr, &room.page, room.team.dee.cookie(), "dee").await;
    late.until_text("Plan\nBudget\nDone").await;
    let page = uuid(&room.page);
    eventually("the updates to be logged", || async {
        text_of(&saved(&pool, page).await) == "Plan\nBudget\nDone"
    })
    .await;
    finish(&state, [room.server], vec![ada, viewer, reader, late]).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn upgrades_need_the_origin_a_session_and_a_page_to_see(pool: PgPool) {
    let state = state_of(pool, quick()).await;
    let app = router(state.clone(), false);
    let room = room(&state, &app).await;
    let addr = room.server.addr;
    let cookie = room.team.ada.cookie();
    let page = room.page.as_str();
    let own = format!("http://{addr}");

    // Cross-site WebSocket hijacking: a page elsewhere opening a socket with the cookie.
    for origin in ["https://evil.example", "null", "http://127.0.0.1:1"] {
        assert_eq!(
            open(
                addr,
                page,
                &[(COOKIE.as_str(), cookie), (ORIGIN.as_str(), origin)]
            )
            .await
            .err(),
            Some(StatusCode::FORBIDDEN),
            "{origin}"
        );
    }
    for headers in [
        vec![(COOKIE.as_str(), cookie), (ORIGIN.as_str(), own.as_str())],
        vec![(COOKIE.as_str(), cookie)],
    ] {
        let socket = open(addr, page, &headers).await.expect("opens");
        Peer::over(socket, "ada").sync().await;
    }
    assert_eq!(
        open(addr, page, &[]).await.err(),
        Some(StatusCode::UNAUTHORIZED)
    );
    assert_eq!(
        open(
            addr,
            &Uuid::now_v7().to_string(),
            &[(COOKIE.as_str(), cookie)]
        )
        .await
        .err(),
        Some(StatusCode::NOT_FOUND)
    );
    assert_eq!(
        open(addr, "not-an-id", &[(COOKIE.as_str(), cookie)])
            .await
            .err(),
        Some(StatusCode::BAD_REQUEST)
    );
    // Another member's private page is hidden, as over the API.
    let private = create(
        &room.team.ada,
        &room.team.workspace,
        json!({"private": true}),
        "Diary",
    )
    .await;
    assert_eq!(
        open(addr, &private, &[(COOKIE.as_str(), room.team.dee.cookie())])
            .await
            .err(),
        Some(StatusCode::NOT_FOUND)
    );
    // A plain GET is told to upgrade, in the error shape.
    let plain = room.team.ada.get(&format!("/ws/pages/{page}")).await;
    assert_eq!(plain.status, StatusCode::UPGRADE_REQUIRED);
    assert_eq!(plain.code(), "upgrade_required");
    finish(&state, [room.server], Vec::new()).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn an_editor_older_than_the_servers_is_turned_away_before_the_document(pool: PgPool) {
    let state = state_of(pool, quick()).await;
    let app = router(state.clone(), false);
    let room = room(&state, &app).await;
    let addr = room.server.addr;
    let cookie = [(COOKIE.as_str(), room.team.ada.cookie())];
    let page = room.page.as_str();
    let mut ada = Peer::join(addr, page, room.team.ada.cookie(), "ada").await;
    ada.write("Plan").await;

    // The web app's editor of a release before, which names no version, or an older one:
    // closed at once, with nothing of the document sent first.
    let older = EDITOR_SCHEMA - 1;
    for query in [
        String::new(),
        "?comments=true".to_owned(),
        format!("?comments=true&schema={older}"),
    ] {
        let path = format!("/ws/pages/{page}{query}");
        let socket = open_at(addr, &path, &cookie).await.expect("upgraded");
        let mut old = Peer::over(socket, "old");
        assert_eq!(old.read().await, Event::Closed(Some(4426)), "{query}");
        assert_eq!(old.text(), "", "{query}");
    }
    // Not upgraded, it is told to upgrade, as any request is.
    let plain = room.team.ada.get(&format!("/ws/pages/{page}")).await;
    assert_eq!(plain.code(), "upgrade_required");

    // The editor of this version, or a later one, syncs.
    for version in [EDITOR_SCHEMA, EDITOR_SCHEMA + 1] {
        let path = format!("/ws/pages/{page}?schema={version}");
        let socket = open_at(addr, &path, &cookie).await.expect("upgraded");
        let mut current = Peer::over(socket, "current");
        current.sync().await;
        current.until_text("Plan").await;
    }
    // Other clients, on an API token, need name no version.
    let token = room.team.ada.token(&["read"]).await;
    let path = format!("/ws/pages/{page}");
    let socket = open_at(addr, &path, &[("authorization", &token)])
        .await
        .expect("a token opens the page");
    let mut reader = Peer::over(socket, "token");
    reader.sync().await;
    reader.until_text("Plan").await;
    finish(&state, [room.server], vec![ada, reader]).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn content_survives_a_restart(pool: PgPool) {
    // Every second logged update compacts, so the log holds updates after a snapshot.
    let limits = SyncLimits {
        compact_updates: 2,
        ..quick()
    };
    let first = state_of(pool.clone(), limits).await;
    let app = router(first.clone(), false);
    let room = room(&first, &app).await;
    let page = uuid(&room.page);
    let cookie = room.team.ada.cookie().to_owned();
    let mut ada = Peer::join(room.server.addr, &room.page, &cookie, "ada").await;
    for (n, line) in ["One", "Two", "Three"].into_iter().enumerate() {
        ada.write(line).await;
        // One update logged at a time.
        let expected = n + 1;
        eventually("the update to be logged", || async {
            text_of(&saved(&pool, page).await).lines().count() == expected
        })
        .await;
    }
    assert!(has_snapshot(&pool, page).await);
    assert_eq!(logged_updates(&pool, page).await, 1);

    // A server that never saw the page loads it from the snapshot and the update after
    // it, as one would after the first died.
    let second = state_of(pool.clone(), limits).await;
    let second_server = Server::start(router(second.clone(), false)).await;
    let mut again = Peer::join(second_server.addr, &room.page, &cookie, "ada-2").await;
    assert_eq!(text_of(&again.doc), "One\nTwo\nThree");

    // Stopping saves the document, and closes its connections to reconnect.
    again.write("Four").await;
    eventually("the update to be logged", || async {
        text_of(&saved(&pool, page).await).ends_with("Four")
    })
    .await;
    second.sync.shutdown().await;
    assert_eq!(again.closed().await, Some(1012));
    assert_eq!(logged_updates(&pool, page).await, 0);
    let third = state_of(pool.clone(), limits).await;
    let third_server = Server::start(router(third.clone(), false)).await;
    let reloaded = Peer::join(third_server.addr, &room.page, &cookie, "ada-3").await;
    assert_eq!(text_of(&reloaded.doc), "One\nTwo\nThree\nFour");
    finish(&first, [room.server], vec![ada]).await;
    finish(&second, [second_server], vec![again]).await;
    finish(&third, [third_server], vec![reloaded]).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn compaction_keeps_the_content_identical(database: PgPool) {
    // Every logged update compacts.
    let limits = SyncLimits {
        compact_updates: 1,
        ..quick()
    };
    let state = state_of(database.clone(), limits).await;
    let app = router(state.clone(), false);
    let room = room(&state, &app).await;
    let page = uuid(&room.page);
    // The test's own reads, which the wait below makes, go through `pool`.
    let waiting = Arc::new(Waiting::new(page));
    let pool = watched(&database, Arc::clone(&waiting)).await;
    let mut ada = Peer::join(room.server.addr, &room.page, room.team.ada.cookie(), "ada").await;
    let mut dee = Peer::join(room.server.addr, &room.page, room.team.dee.cookie(), "dee").await;
    ada.write("Kickoff").await;
    dee.until_text("Kickoff").await;
    let deleted = {
        // Dee deletes the first block: the snapshot keeps deletions too.
        let mut txn = dee.doc.transact_mut();
        let document = neon_blocks::read(&txn, &dee.fragment).expect("blocks");
        let mut rest = document.clone();
        rest.blocks.clear();
        rest.blocks.push(Block::paragraph("Replaced"));
        neon_blocks::replace(&mut txn, &dee.fragment, &rest, &mut dee.ids);
        txn.encode_update_v1()
    };
    dee.send(&Message::Sync(SyncMessage::Update(deleted))).await;
    ada.until_text("Replaced").await;
    ada.write("Second").await;
    dee.until("Second", |doc, _| text_of(doc).ends_with("Second"))
        .await;
    let second = ada.doc.transact().state_vector();
    eventually("a snapshot to take the second line in", || async {
        compacted(&pool, page, &second).await
    })
    .await;

    // The last change is stalled as on a slow server, and moves on only as the wait reads:
    // see Waiting.
    waiting.stall.hold(&database, page).await;
    ada.write("Third").await;
    dee.until("Third", |doc, _| text_of(doc).ends_with("Third"))
        .await;
    // Updates are logged in short batches, and a snapshot takes them in after: the log can be
    // empty while the last change is still on its way, and hold it while the snapshot that
    // takes it in is still being saved. Wait until the snapshot alone holds everything Ada
    // wrote; then it took in every update logged.
    let written = ada.doc.transact().state_vector();
    waiting.start();
    eventually("a snapshot to take every update in", || async {
        compacted(&pool, page, &written).await
    })
    .await;
    waiting.stop();
    assert_eq!(
        logged_updates(&pool, page).await,
        0,
        "the wait ended before the snapshot took the last change in"
    );

    // The snapshot is the document, to the last deletion: nothing is missing either way.
    let snapshot = snapshot_of(&pool, page).await.expect("a snapshot");
    assert_eq!(text_of(&snapshot), "Replaced\nSecond\nThird");
    assert_eq!(
        neon_blocks::read_doc(&snapshot).expect("blocks"),
        neon_blocks::read_doc(&ada.doc).expect("blocks")
    );
    assert_eq!(
        snapshot.transact().state_vector(),
        ada.doc.transact().state_vector()
    );
    let missing = ada
        .doc
        .transact()
        .encode_state_as_update_v1(&snapshot.transact().state_vector());
    let missing = Update::decode_v1(&missing).expect("an update");
    assert!(missing.insertions(true).is_empty());
    assert_eq!(
        missing
            .delete_set()
            .diff(&snapshot.transact().snapshot().delete_set),
        yrs::IdSet::new()
    );
    // It records the page's text and its last editor.
    let (text, editor): (Option<String>, Option<Uuid>) =
        sqlx::query_as("SELECT search_text, last_edited_by FROM pages WHERE id = $1")
            .bind(page)
            .fetch_one(&pool)
            .await
            .expect("read");
    assert_eq!(text.as_deref(), Some("Replaced\nSecond\nThird"));
    let ada_id = room.team.ada.get("/api/v1/account/me").await.body["id"]
        .as_str()
        .map(uuid);
    assert_eq!(editor, ada_id);
    finish(&state, [room.server], vec![ada, dee]).await;
    pool.close().await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_page_s_text_moves_on_with_its_snapshot_not_its_log(pool: PgPool) {
    // Every logged update compacts.
    let limits = SyncLimits {
        compact_updates: 1,
        ..quick()
    };
    let state = state_of(pool.clone(), limits).await;
    let app = router(state.clone(), false);
    let room = room(&state, &app).await;
    let page = uuid(&room.page);
    let mut ada = Peer::join(room.server.addr, &room.page, room.team.ada.cookie(), "ada").await;
    ada.write("First").await;
    let first = ada.doc.transact().state_vector();
    eventually("the first snapshot", || async {
        compacted(&pool, page, &first).await
    })
    .await;
    assert_eq!(
        search_text(&pool, page).await.as_deref(),
        Some("First"),
        "the snapshot took the change in before the page's text did"
    );

    // The next change, stalled: first it is not logged, then not saved.
    let stall = Stall::default();
    stall.hold(&pool, page).await;
    ada.write("Second").await;
    let written = ada.doc.transact().state_vector();
    assert!(has_snapshot(&pool, page).await);
    assert_eq!(logged_updates(&pool, page).await, 0);
    stall.let_log().await;
    eventually("the snapshot to wait for the page's row", || async {
        waits_for_a_page_row(&pool).await
    })
    .await;
    // The snapshot and the log after it hold every change, but the snapshot alone does not
    // yet, nor the text it records: a look at the two together is no sign that it was saved.
    assert!(
        !compacted(&pool, page, &written).await,
        "the snapshot took the change in before the page's text did"
    );
    assert_eq!(saved(&pool, page).await.transact().state_vector(), written);
    assert_eq!(logged_updates(&pool, page).await, 1);
    assert_eq!(search_text(&pool, page).await.as_deref(), Some("First"));

    // Saved, the snapshot holds the change, and the text with it.
    stall.let_row().await;
    eventually("the snapshot to take the change in", || async {
        compacted(&pool, page, &written).await
    })
    .await;
    assert_eq!(
        search_text(&pool, page).await.as_deref(),
        Some("First\nSecond")
    );
    assert_eq!(logged_updates(&pool, page).await, 0);
    finish(&state, [room.server], vec![ada]).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn access_changes_reach_open_connections_at_once(pool: PgPool) {
    let state = state_of(pool.clone(), quick()).await;
    let app = router(state.clone(), false);
    let room = room(&state, &app).await;
    let ws = &room.team.workspace;
    user(&state, "gus@example.com").await;
    let gus = guest(&app, &room.team.ada, ws, "gus@example.com").await;
    let gus_id = gus.get("/api/v1/account/me").await.body["id"]
        .as_str()
        .expect("an id")
        .to_owned();
    let share = format!("/api/v1/pages/{}/shares", room.page);
    let shared = room
        .team
        .ada
        .post(&share, json!({"user_id": gus_id, "access": "can_edit"}))
        .await;
    assert_eq!(shared.status, StatusCode::CREATED, "{}", shared.body);
    let addr = room.server.addr;
    let mut ada = Peer::join(addr, &room.page, room.team.ada.cookie(), "ada").await;
    let mut editor = Peer::join(addr, &room.page, gus.cookie(), "gus").await;
    editor.write("By Gus").await;
    ada.until_text("By Gus").await;

    // Down to viewing: the connection stays, read-only, and is told so.
    let changed = room
        .team
        .ada
        .send(
            Method::PATCH,
            &format!("{share}/{gus_id}"),
            Some(json!({"access": "can_view"})),
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.body);
    editor
        .until("read-only", |_, event| {
            *event == Event::Told(Some(READ_ONLY.to_owned()))
        })
        .await;
    ada.write("By Ada").await;
    editor.until_text("By Gus\nBy Ada").await;
    // Back to editing, told as permission granted.
    let changed = room
        .team
        .ada
        .send(
            Method::PATCH,
            &format!("{share}/{gus_id}"),
            Some(json!({"access": "can_edit"})),
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.body);
    editor
        .until("edit access", |_, event| *event == Event::Told(None))
        .await;
    editor.write("Gus again").await;
    ada.until_text("By Gus\nBy Ada\nGus again").await;

    // The share removed, the guest may not see the page: the socket closes.
    let removed = room
        .team
        .ada
        .send(Method::DELETE, &format!("{share}/{gus_id}"), None)
        .await;
    assert_eq!(removed.status, StatusCode::NO_CONTENT, "{}", removed.body);
    assert_eq!(editor.closed().await, Some(4404));
    assert_eq!(
        open(addr, &room.page, &[(COOKIE.as_str(), gus.cookie())])
            .await
            .err(),
        Some(StatusCode::NOT_FOUND)
    );

    // Trashing the page leaves its editors viewing it, and closes it to the rest.
    let mut dee = Peer::join(addr, &room.page, room.team.dee.cookie(), "dee").await;
    let trashed = room
        .team
        .ada
        .post(&format!("/api/v1/pages/{}/trash", room.page), json!({}))
        .await;
    assert_eq!(trashed.status, StatusCode::OK, "{}", trashed.body);
    for peer in [&mut ada, &mut dee] {
        peer.until("read-only", |_, event| {
            *event == Event::Told(Some(READ_ONLY.to_owned()))
        })
        .await;
    }
    // Dee leaving the workspace loses the page.
    let left = room
        .team
        .dee
        .post(&format!("/api/v1/workspaces/{ws}/leave"), json!({}))
        .await;
    assert_eq!(left.status, StatusCode::NO_CONTENT, "{}", left.body);
    assert_eq!(dee.closed().await, Some(4404));
    finish(&state, [room.server], vec![ada, editor, dee]).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn connections_keep_to_their_limits(pool: PgPool) {
    let limits = SyncLimits {
        max_message: 2048,
        messages_per_second: 1,
        message_burst: 5,
        ..quick()
    };
    let state = state_of(pool, limits).await;
    let app = router(state.clone(), false);
    let room = room(&state, &app).await;
    let addr = room.server.addr;
    let cookie = room.team.ada.cookie().to_owned();
    let connect = || async {
        let socket = open(addr, &room.page, &[(COOKIE.as_str(), cookie.as_str())])
            .await
            .expect("opens");
        let mut peer = Peer::over(socket, "ada");
        peer.sync().await;
        peer
    };

    let mut big = connect().await;
    big.socket
        .send(Frame::Binary(vec![0; 4096].into()))
        .await
        .expect("sent");
    assert_eq!(big.closed().await, Some(1009));

    let mut text = connect().await;
    text.socket
        .send(Frame::Text("hello".into()))
        .await
        .expect("sent");
    assert_eq!(text.closed().await, Some(1003));

    let mut garbage = connect().await;
    garbage
        .socket
        .send(Frame::Binary(vec![0, 9, 9].into()))
        .await
        .expect("sent");
    assert_eq!(garbage.closed().await, Some(1007));

    // The burst is five messages, sync step 1 one of them.
    let mut chatty = connect().await;
    for _ in 0..8 {
        let awareness = Awareness::new(Doc::new()).update().expect("an update");
        if chatty
            .socket
            .send(Frame::Binary(
                Message::Awareness(awareness).encode_v1().into(),
            ))
            .await
            .is_err()
        {
            break;
        }
    }
    assert_eq!(chatty.closed().await, Some(4429));
    finish(&state, [room.server], vec![big, text, garbage, chatty]).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn clients_that_stop_answering_are_dropped(pool: PgPool) {
    let limits = SyncLimits {
        ping_interval: Duration::from_millis(100),
        ..quick()
    };
    let state = state_of(pool, limits).await;
    let app = router(state.clone(), false);
    let room = room(&state, &app).await;
    let mut peer = Peer::join(room.server.addr, &room.page, room.team.ada.cookie(), "ada").await;

    // Reading answers pings; a client that reads nothing answers none.
    sleep(Duration::from_millis(500)).await;
    let mut pings = 0;
    let ending = loop {
        match peer.socket.next().await {
            Some(Ok(Frame::Ping(_))) => pings += 1,
            Some(Ok(Frame::Close(frame))) => break Some(frame),
            Some(Ok(_)) => {}
            Some(Err(_)) | None => break None,
        }
    };
    assert!(pings >= 1, "the server pinged");
    assert_eq!(ending, None, "dropped without a close");
    finish(&state, [room.server], vec![peer]).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn a_page_opened_by_a_bearer_token_follows_its_scope(pool: PgPool) {
    let state = state_of(pool.clone(), quick()).await;
    let app = router(state.clone(), false);
    let room = room(&state, &app).await;
    let addr = room.server.addr;
    let token = room.team.ada.token(&["write"]).await;
    let socket = open(addr, &room.page, &[("authorization", &token)])
        .await
        .expect("a write token opens the page");
    let mut agent = Peer::over(socket, "agent");
    agent.sync().await;
    agent.write("From an agent").await;
    let mut ada = Peer::join(addr, &room.page, room.team.ada.cookie(), "ada").await;
    ada.until_text("From an agent").await;
    assert_eq!(
        open(addr, &room.page, &[("authorization", "Bearer nw_unknown")])
            .await
            .err(),
        Some(StatusCode::UNAUTHORIZED)
    );
    finish(&state, [room.server], vec![agent, ada]).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn an_agent_s_connections_follow_its_owner_s_access(pool: PgPool) {
    let state = state_of(pool, quick()).await;
    let app = router(state.clone(), false);
    let room = room(&state, &app).await;
    let ws = &room.team.workspace;
    let addr = room.server.addr;
    let scout = agent(&room.team.dee, ws, "Scout").await;
    let worker = Bearer::new(
        &app,
        agent_token(&room.team.dee, ws, &scout, &["write"]).await,
    );

    // In General, where both are, it edits.
    let socket = open(addr, &room.page, &[("authorization", worker.header())])
        .await
        .expect("its token opens the page");
    let mut scout_here = Peer::over(socket, "scout");
    scout_here.sync().await;
    scout_here.write("By Scout").await;
    let mut ada = Peer::join(addr, &room.page, room.team.ada.cookie(), "ada").await;
    ada.until_text("By Scout").await;

    // In Ops, which both joined, it edits until Dee leaves Ops: then it views.
    let ops = room
        .team
        .cy
        .post(
            &format!("/api/v1/workspaces/{ws}/teamspaces"),
            json!({"name": "Ops", "access": "open"}),
        )
        .await;
    assert_eq!(ops.status, StatusCode::CREATED, "{}", ops.body);
    let ops = id(&ops);
    let plan = create(&room.team.cy, ws, json!({"teamspace_id": ops}), "Plan").await;
    for joined in [
        room.team
            .dee
            .post(
                &format!("/api/v1/workspaces/{ws}/teamspaces/{ops}/join"),
                json!({}),
            )
            .await,
        worker
            .post(
                &format!("/api/v1/workspaces/{ws}/teamspaces/{ops}/join"),
                json!({}),
            )
            .await,
    ] {
        assert_eq!(joined.status, StatusCode::OK, "{}", joined.body);
    }
    let socket = open(addr, &plan, &[("authorization", worker.header())])
        .await
        .expect("its token opens the plan");
    let mut scout_ops = Peer::over(socket, "scout-ops");
    scout_ops.sync().await;
    let left = room
        .team
        .dee
        .post(
            &format!("/api/v1/workspaces/{ws}/teamspaces/{ops}/leave"),
            json!({}),
        )
        .await;
    assert_eq!(left.status, StatusCode::NO_CONTENT, "{}", left.body);
    scout_ops
        .until("read-only", |_, event| {
            *event == Event::Told(Some(READ_ONLY.to_owned()))
        })
        .await;

    // Dee leaves the workspace: the agent is suspended, and its connections close. A look
    // that left Ops began may still be running and find the page out of reach before the
    // token's refusal does, so either code closes them.
    let left = room
        .team
        .dee
        .post(&format!("/api/v1/workspaces/{ws}/leave"), json!({}))
        .await;
    assert_eq!(left.status, StatusCode::NO_CONTENT, "{}", left.body);
    for closed in [scout_here.closed().await, scout_ops.closed().await] {
        assert!(matches!(closed, Some(4401 | 4404)), "{closed:?}");
    }
    assert_eq!(
        open(addr, &room.page, &[("authorization", worker.header())])
            .await
            .err(),
        Some(StatusCode::FORBIDDEN)
    );
    finish(&state, [room.server], vec![ada, scout_here, scout_ops]).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn turning_agents_off_closes_their_connections(pool: PgPool) {
    let state = state_of(pool, quick()).await;
    admin(&state).await;
    let app = router(state.clone(), false);
    let room = room(&state, &app).await;
    let ws = &room.team.workspace;
    let addr = room.server.addr;
    let scout = agent(&room.team.cy, ws, "Scout").await;
    let worker = Bearer::new(
        &app,
        agent_token(&room.team.cy, ws, &scout, &["write"]).await,
    );
    let socket = open(addr, &room.page, &[("authorization", worker.header())])
        .await
        .expect("its token opens the page");
    let mut scout = Peer::over(socket, "scout");
    scout.sync().await;
    let mut ada = Peer::join(addr, &room.page, room.team.ada.cookie(), "ada").await;

    let root = Browser::sign_in(&app, "admin@example.com").await;
    let off = root
        .send(
            Method::PATCH,
            "/api/v1/admin/settings",
            Some(json!({"changes": {"mcp.identities": ["user"]}})),
        )
        .await;
    assert_eq!(off.status, StatusCode::OK, "{}", off.body);
    assert_eq!(scout.closed().await, Some(4401));
    // People's connections stay.
    ada.write("Still here").await;
    let mut cy = Peer::join(addr, &room.page, room.team.cy.cookie(), "cy").await;
    cy.until_text("Still here").await;
    finish(&state, [room.server], vec![scout, ada, cy]).await;
}

/// The id of the account a browser is signed in to.
async fn me(browser: &Browser<'_>) -> String {
    browser.get("/api/v1/account/me").await.body["id"]
        .as_str()
        .expect("an id")
        .to_owned()
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn ended_sessions_and_tokens_close_their_connections(pool: PgPool) {
    let state = state_of(pool, quick()).await;
    admin(&state).await;
    let app = router(state.clone(), false);
    let room = room(&state, &app).await;
    let addr = room.server.addr;
    let mut ada = Peer::join(addr, &room.page, room.team.ada.cookie(), "ada").await;

    // Signing out closes the session's connections, and only them.
    let bob = Browser::sign_in(&app, "bob@example.com").await;
    let mut signed_out = Peer::join(addr, &room.page, bob.cookie(), "bob").await;
    let mut bob_elsewhere = Peer::join(addr, &room.page, room.team.bob.cookie(), "bob-2").await;
    let out = bob.post("/api/v1/auth/logout", json!({})).await;
    assert_eq!(out.status, StatusCode::NO_CONTENT, "{}", out.body);
    assert_eq!(signed_out.closed().await, Some(4401));

    // Revoking a token closes what it opened.
    let token = room.team.ada.token(&["write"]).await;
    let socket = open(addr, &room.page, &[("authorization", &token)])
        .await
        .expect("a write token opens the page");
    let mut agent = Peer::over(socket, "agent");
    agent.sync().await;
    let tokens = room.team.ada.get("/api/v1/account/tokens").await;
    let token_id = tokens.body["tokens"][0]["id"].as_str().expect("an id");
    let revoked = room
        .team
        .ada
        .send(
            Method::DELETE,
            &format!("/api/v1/account/tokens/{token_id}"),
            None,
        )
        .await;
    assert_eq!(revoked.status, StatusCode::NO_CONTENT, "{}", revoked.body);
    assert_eq!(agent.closed().await, Some(4401));

    // An admin disabling an account closes every connection of it.
    let mut dee = Peer::join(addr, &room.page, room.team.dee.cookie(), "dee").await;
    let dee_id = me(&room.team.dee).await;
    let admin = Browser::sign_in(&app, "admin@example.com").await;
    let disabled = admin
        .send(
            Method::PATCH,
            &format!("/api/v1/admin/users/{dee_id}"),
            Some(json!({"disabled": true})),
        )
        .await;
    assert_eq!(disabled.status, StatusCode::OK, "{}", disabled.body);
    assert_eq!(dee.closed().await, Some(4401));

    // The others' connections stay open, and work.
    bob_elsewhere.write("Still here").await;
    ada.until_text("Still here").await;
    finish(
        &state,
        [room.server],
        vec![ada, signed_out, bob_elsewhere, agent, dee],
    )
    .await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn connections_are_looked_at_again_now_and_then(pool: PgPool) {
    let limits = SyncLimits {
        revalidate_interval: Duration::from_millis(100),
        ..quick()
    };
    let state = state_of(pool.clone(), limits).await;
    let app = router(state.clone(), false);
    let room = room(&state, &app).await;
    let mut dee = Peer::join(room.server.addr, &room.page, room.team.dee.cookie(), "dee").await;

    // Ended without telling anyone, as when it expires, the session's connection closes
    // at the next look.
    let dee_id = uuid(&me(&room.team.dee).await);
    sqlx::query("DELETE FROM sessions WHERE user_id = $1")
        .bind(dee_id)
        .execute(&pool)
        .await
        .expect("deleted");
    assert_eq!(dee.closed().await, Some(4401));
    finish(&state, [room.server], vec![dee]).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn purging_the_trash_closes_its_pages(pool: PgPool) {
    let state = state_of(pool.clone(), quick()).await;
    let app = router(state.clone(), false);
    let room = room(&state, &app).await;
    let addr = room.server.addr;
    let mut ada = Peer::join(addr, &room.page, room.team.ada.cookie(), "ada").await;
    let trashed = room
        .team
        .ada
        .post(&format!("/api/v1/pages/{}/trash", room.page), json!({}))
        .await;
    assert_eq!(trashed.status, StatusCode::OK, "{}", trashed.body);
    ada.until("read-only", |_, event| {
        *event == Event::Told(Some(READ_ONLY.to_owned()))
    })
    .await;

    // Long enough in the trash, the page goes for good, and so does its connection.
    sqlx::query("UPDATE pages SET trashed_at = trashed_at - interval '400 days' WHERE id = $1")
        .bind(uuid(&room.page))
        .execute(&pool)
        .await
        .expect("aged");
    assert_eq!(state.pages.purge_trash().await.expect("purged"), 1);
    assert_eq!(ada.closed().await, Some(4404));
    finish(&state, [room.server], vec![ada]).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn one_connection_too_many_is_refused_before_its_upgrade(pool: PgPool) {
    let limits = SyncLimits {
        connections_per_user: 1,
        ..quick()
    };
    let state = state_of(pool, limits).await;
    let app = router(state.clone(), false);
    let room = room(&state, &app).await;
    let addr = room.server.addr;
    let cookie = [(COOKIE.as_str(), room.team.ada.cookie())];
    let first = Peer::join(addr, &room.page, room.team.ada.cookie(), "ada").await;

    assert_eq!(
        open(addr, &room.page, &cookie).await.err(),
        Some(StatusCode::TOO_MANY_REQUESTS)
    );
    // Another person still opens the page, and Ada again once her first is closed.
    let dee = Peer::join(addr, &room.page, room.team.dee.cookie(), "dee").await;
    drop(first);
    let mut again = None;
    for _ in 0..200 {
        if let Ok(socket) = open(addr, &room.page, &cookie).await {
            again = Some(Peer::over(socket, "ada-2"));
            break;
        }
        sleep(Duration::from_millis(20)).await;
    }
    let mut again = again.expect("room for Ada's next connection");
    again.sync().await;
    finish(&state, [room.server], vec![dee, again]).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn consenting_again_with_fewer_scopes_reaches_open_connections(pool: PgPool) {
    let state = state_of(pool, quick()).await;
    let app = router(state.clone(), false);
    let room = room(&state, &app).await;
    let ws = &room.team.workspace;
    let addr = room.server.addr;
    let client = register(&app, &[REDIRECT]).await;
    let verifier = verifier('v');
    let asked = request(&client, &verifier, None);
    let first = code(&room.team.ada, &asked, ws, None, &["read", "write"]).await;
    let connected = tokens(&client, &exchange(&app, &client, &first, &verifier).await);
    let bearer = format!("Bearer {}", connected.access);
    let socket = open(addr, &room.page, &[("authorization", &bearer)])
        .await
        .expect("its access token opens the page");
    let mut connection = Peer::over(socket, "app");
    connection.sync().await;
    connection.write("By the app").await;
    let mut dee = Peer::join(addr, &room.page, room.team.dee.cookie(), "dee").await;
    dee.until_text("By the app").await;

    // Ada allows the client again, to read alone: its connection reads alone at once.
    code(&room.team.ada, &asked, ws, None, &["read"]).await;
    connection
        .until("read-only", |_, event| {
            *event == Event::Told(Some(READ_ONLY.to_owned()))
        })
        .await;
    connection.write("No more").await;
    assert_eq!(connection.closed().await, Some(4403));
    dee.write("Still mine").await;
    let mut ada = Peer::join(addr, &room.page, room.team.ada.cookie(), "ada").await;
    ada.until_text("By the app\nStill mine").await;
    finish(&state, [room.server], vec![connection, dee, ada]).await;
}

#[sqlx::test(migrator = "neon_store::MIGRATOR")]
async fn dropping_people_from_mcp_identities_closes_the_connections_of_tokens_acting_as_them(
    pool: PgPool,
) {
    let state = state_of(pool, quick()).await;
    admin(&state).await;
    let app = router(state.clone(), false);
    let room = room(&state, &app).await;
    let ws = &room.team.workspace;
    let addr = room.server.addr;
    let client = register(&app, &[REDIRECT]).await;
    let verifier = verifier('v');
    let asked = request(&client, &verifier, None);
    let approved = code(&room.team.ada, &asked, ws, None, &["read", "write"]).await;
    let connected = tokens(
        &client,
        &exchange(&app, &client, &approved, &verifier).await,
    );
    let bearer = format!("Bearer {}", connected.access);
    let socket = open(addr, &room.page, &[("authorization", &bearer)])
        .await
        .expect("its access token opens the page");
    let mut connection = Peer::over(socket, "app");
    connection.sync().await;
    let mut ada = Peer::join(addr, &room.page, room.team.ada.cookie(), "ada").await;

    let root = Browser::sign_in(&app, "admin@example.com").await;
    let agents_only = root
        .send(
            Method::PATCH,
            "/api/v1/admin/settings",
            Some(json!({"changes": {"mcp.identities": ["agent"]}})),
        )
        .await;
    assert_eq!(agents_only.status, StatusCode::OK, "{}", agents_only.body);
    assert_eq!(connection.closed().await, Some(4401));
    // Ada's own connection stays, and works.
    ada.write("Still here").await;
    let mut dee = Peer::join(addr, &room.page, room.team.dee.cookie(), "dee").await;
    dee.until_text("Still here").await;
    finish(&state, [room.server], vec![connection, ada, dee]).await;
}
