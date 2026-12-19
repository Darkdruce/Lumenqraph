//! Shared fixtures for the database-backed route tests.
//!
//! The materialized vertical list endpoints (`transfers`, `swaps`, `nfts`,
//! `liquidity`) all have the same shape: a contract filter, optional column
//! filters and keyset pagination over `(ledger DESC, event_id DESC)`. The
//! envelope, limit, cursor, offset and contract-id checks therefore live here,
//! and each vertical's test module only seeds rows and checks its own filters.
//! Adding a fifth vertical means writing its seed function and calling these
//! helpers.
//!
//! Every test owns its contract id (and event-id namespace), so tests can run
//! concurrently against one database without seeing each other's rows.
//!
//! The tests need a migrated throwaway database. Run them with:
//!
//!   TEST_DATABASE_URL=postgres://… cargo test -p lumenqraph-api -- --ignored

use std::collections::HashSet;

use axum::body::Body;
use axum::handler::Handler;
use axum::http::{HeaderMap, Request, StatusCode};
use axum::routing::get;
use axum::Router;
use chrono::{DateTime, Utc};
use serde_json::Value;
use sqlx::postgres::PgConnectOptions;
use sqlx::PgPool;
use tower::ServiceExt;

use crate::state::{test_state, AppState};

/// `ledger_closed_at` given to seeded events that do not set one explicitly.
pub fn closed_at_for_ledger(ledger: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(1_700_000_000 + ledger * 5, 0).expect("valid timestamp")
}

/// A decoded JSON response.
pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Value,
}

impl Reply {
    /// `event_id` of every row in `data`, in response order.
    pub fn ids(&self) -> Vec<String> {
        self.body["data"]
            .as_array()
            .expect("`data` array")
            .iter()
            .map(|row| row["event_id"].as_str().expect("event_id").to_string())
            .collect()
    }

    pub fn has_more(&self) -> bool {
        self.body["has_more"].as_bool().expect("`has_more` bool")
    }

    pub fn next_cursor(&self) -> Option<&str> {
        self.body["next_cursor"].as_str()
    }

    /// The stable error `code` of an error response.
    pub fn code(&self) -> Option<&str> {
        self.body["code"].as_str()
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }
}

/// One test's contract, event-id namespace and router.
pub struct Fixture {
    pub pool: PgPool,
    pub contract: String,
    route: &'static str,
    prefix: String,
    app: Router,
}

impl Fixture {
    /// Connect to `TEST_DATABASE_URL`, serve `handler` at
    /// `/contracts/:contract_id/<route>`, and clear any rows an aborted earlier
    /// run left behind for this fixture's contract.
    ///
    /// `tag` picks the contract id; it must be unique across the test suite.
    pub async fn new<H, T>(route: &'static str, tag: u8, handler: H) -> Self
    where
        H: Handler<T, AppState>,
        T: 'static,
    {
        let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
        // UTC so `date_trunc(...)::text` buckets do not depend on the server.
        let options = url
            .parse::<PgConnectOptions>()
            .unwrap()
            .options([("timezone", "UTC")]);
        let pool = PgPool::connect_with(options).await.unwrap();
        let path = format!("/contracts/:contract_id/{route}");
        let app = Router::new()
            .route(&path, get(handler))
            .with_state(test_state(pool.clone()));
        let fixture = Self {
            pool,
            contract: stellar_strkey::Contract([tag; 32]).to_string(),
            route,
            prefix: format!("api-test-{route}-{tag:02x}"),
            app,
        };
        fixture.reset().await;
        fixture
    }

    /// Delete this fixture's events. Materialized rows go with them through
    /// their `ON DELETE CASCADE` foreign key.
    pub async fn reset(&self) {
        sqlx::query("DELETE FROM events WHERE contract_id = $1")
            .bind(&self.contract)
            .execute(&self.pool)
            .await
            .unwrap();
    }

    /// The event id of the `n`th seeded row.
    pub fn event_id(&self, n: u32) -> String {
        format!("{}-{n:02}", self.prefix)
    }

    /// Insert the parent `events` row that a materialized row references and
    /// return its event id.
    pub async fn insert_event(&self, n: u32, ledger: i64) -> String {
        let at = closed_at_for_ledger(ledger);
        self.insert_event_at(n, ledger, at, self.route).await
    }

    /// [`Self::insert_event`] with an explicit close time and event name.
    pub async fn insert_event_at(
        &self,
        n: u32,
        ledger: i64,
        closed_at: DateTime<Utc>,
        event_name: &str,
    ) -> String {
        let event_id = self.event_id(n);
        sqlx::query(
            "INSERT INTO events
                (event_id, contract_id, ledger, ledger_closed_at, event_type, topics,
                 event_name, value, tx_hash, in_successful_call, paging_token)
             VALUES ($1, $2, $3, $4, 'contract', '[]', $5, '', 'tx', true, $1)",
        )
        .bind(&event_id)
        .bind(&self.contract)
        .bind(ledger)
        .bind(closed_at)
        .bind(event_name)
        .execute(&self.pool)
        .await
        .unwrap();
        event_id
    }

    /// `GET /contracts/<contract>/<route>?<query>`.
    pub async fn get(&self, query: &str) -> Reply {
        let uri = format!("/contracts/{}/{}?{query}", self.contract, self.route);
        self.get_uri(&uri).await
    }

    async fn get_uri(&self, uri: &str) -> Reply {
        let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Reply {
            status,
            headers,
            body,
        }
    }

    /// `GET` with `query`, asserting a 200.
    pub async fn get_ok(&self, query: &str) -> Reply {
        let reply = self.get(query).await;
        assert_eq!(
            reply.status,
            StatusCode::OK,
            "query `{query}` failed: {}",
            reply.body
        );
        reply
    }

    /// The `event_id`s a request with `query` returns, asserting a 200.
    pub async fn ids(&self, query: &str) -> Vec<String> {
        self.get_ok(query).await.ids()
    }

    // ---- assertions shared by every vertical list endpoint ----------------

    /// No query: every row newest first on one page, with no deprecation
    /// headers.
    pub async fn assert_default_order(&self, expected: &[String]) {
        let reply = self.get_ok("").await;
        assert_eq!(reply.ids(), expected, "default order");
        assert!(!reply.has_more());
        assert_eq!(reply.next_cursor(), None);
        assert_eq!(reply.header("deprecation"), None);
        assert_eq!(reply.header("warning"), None);
    }

    /// `limit` is clamped to `1..=1000` instead of being rejected.
    pub async fn assert_limit_clamped(&self, expected: &[String]) {
        for limit in ["0", "-7", "1"] {
            let reply = self.get_ok(&format!("limit={limit}")).await;
            assert_eq!(reply.ids(), &expected[..1], "limit={limit}");
            assert!(reply.has_more(), "limit={limit}");
            assert!(reply.next_cursor().is_some(), "limit={limit}");
        }
        let reply = self.get_ok("limit=1000000").await;
        assert_eq!(reply.ids(), expected, "limit above the cap");
        assert!(!reply.has_more());
    }

    /// Walk every page at `limit` by following `next_cursor`, and assert that
    /// each expected row is seen exactly once and in order. `query` holds any
    /// filters.
    pub async fn assert_walk(&self, query: &str, limit: usize, expected: &[String]) {
        let mut seen = Vec::new();
        let mut after: Option<String> = None;
        for _ in 0..=expected.len() {
            let page_query = match &after {
                Some(cursor) => format!("{query}&limit={limit}&after={cursor}"),
                None => format!("{query}&limit={limit}"),
            };
            let reply = self.get_ok(&page_query).await;
            let ids = reply.ids();
            assert!(ids.len() <= limit, "page larger than limit={limit}");
            seen.extend(ids);
            match reply.next_cursor() {
                Some(cursor) => {
                    assert!(reply.has_more(), "a cursor implies has_more");
                    after = Some(cursor.to_string());
                }
                None => {
                    assert!(!reply.has_more(), "has_more without a cursor");
                    break;
                }
            }
        }
        let unique: HashSet<&String> = seen.iter().collect();
        assert_eq!(unique.len(), seen.len(), "duplicate row: {seen:?}");
        assert_eq!(seen, expected, "walk `{query}` with limit={limit}");
    }

    /// The empty envelope: no rows, `has_more: false`, `next_cursor: null`.
    pub async fn assert_empty(&self, query: &str) {
        let reply = self.get_ok(query).await;
        assert_eq!(
            reply.body,
            serde_json::json!({ "data": [], "has_more": false, "next_cursor": null }),
            "query `{query}`"
        );
    }

    /// A malformed `:contract_id` is a 400 `invalid_contract_id`.
    pub async fn assert_rejects_invalid_contract(&self) {
        for bad in [
            "not-a-contract",
            "CAAAA",
            // A contract strkey with a corrupted checksum.
            "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABSC5",
            // A valid account strkey is not a contract id.
            "GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF",
        ] {
            let uri = format!("/contracts/{bad}/{}", self.route);
            let reply = self.get_uri(&uri).await;
            assert_eq!(reply.status, StatusCode::BAD_REQUEST, "contract `{bad}`");
            assert_eq!(reply.code(), Some("invalid_contract_id"), "`{bad}`");
        }
    }

    /// A malformed `after` cursor is a 400, never a silent restart from page
    /// one (#24).
    pub async fn assert_rejects_bad_cursor(&self) {
        // The last one is valid base64 of "not-a-cursor" (no `|` separator).
        for after in ["!!!", "a", "bm90LWEtY3Vyc29y"] {
            let reply = self.get(&format!("after={after}")).await;
            assert_eq!(reply.status, StatusCode::BAD_REQUEST, "after={after}");
            assert_eq!(reply.code(), Some("bad_request"), "after={after}");
        }
    }

    /// `offset` still pages but is flagged deprecated, and is capped.
    pub async fn assert_offset_deprecated(&self, expected: &[String]) {
        let reply = self.get_ok("offset=1&limit=2").await;
        assert_eq!(reply.ids(), &expected[1..3]);
        assert_eq!(reply.header("deprecation"), Some("true"));
        assert!(reply.header("warning").is_some());

        let reply = self.get("offset=10001").await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST);
        assert_eq!(reply.code(), Some("bad_request"));
    }
}

/// Expected response order of `(ledger, event_id)` rows: newest ledger first,
/// ties broken by descending event id, as in the handlers' `ORDER BY`.
pub fn newest_first(mut rows: Vec<(i64, String)>) -> Vec<String> {
    rows.sort_by(|a, b| b.cmp(a));
    rows.into_iter().map(|(_, id)| id).collect()
}
