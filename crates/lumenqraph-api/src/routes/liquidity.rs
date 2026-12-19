//! `GET /contracts/:contract_id/liquidity` — materialized liquidity event view
//! for a contract (add/remove), newest first.
//! Optional filters: `?kind=` (add|remove), `?provider=`.
//!
//! Keyset pagination via `after=` (the `next_cursor` of the previous page).
//! `offset` is deprecated, capped at [`crate::pagination::MAX_OFFSET`], and
//! answered with a `Deprecation` header.

use axum::extract::{Query, State};
use lumenqraph_core::LiquidityEvent;
use serde::Deserialize;

use crate::error::{ApiError, ApiResult};
use crate::extract::ValidContractId;
use crate::pagination::{LedgerCursor, Page, PageRequest};
use crate::state::AppState;

#[derive(Deserialize)]
pub struct LiquidityQuery {
    #[serde(default = "default_limit")]
    limit: i64,
    #[serde(default)]
    offset: i64,
    /// Opaque cursor from a previous response's `next_cursor`.
    after: Option<String>,
    /// Filter by event kind: "add" | "remove".
    kind: Option<String>,
    provider: Option<String>,
}

fn default_limit() -> i64 {
    50
}

/// Response envelope for `GET /contracts/:contract_id/liquidity`.
pub type LiquidityResponse = Page<LiquidityEvent>;

pub async fn list_liquidity_events(
    State(state): State<AppState>,
    ValidContractId(contract_id): ValidContractId,
    Query(q): Query<LiquidityQuery>,
) -> ApiResult<LiquidityResponse> {
    // Validate kind filter early.
    if let Some(ref kind) = q.kind {
        if !matches!(kind.as_str(), "add" | "remove") {
            return Err(ApiError::bad_request("kind must be one of: add, remove"));
        }
    }
    let page = PageRequest::<LedgerCursor>::parse(q.limit, 1000, q.offset, q.after.as_deref())?;
    let (after_ledger, after_event_id) = match page.after {
        Some(ref c) => (Some(c.ledger), Some(c.event_id.as_str())),
        None => (None, None),
    };

    let rows: Vec<LiquidityEvent> = sqlx::query_as(
        "SELECT event_id, contract_id, event_kind, provider, amount_a, amount_b,
                shares, raw_event_name, extra_amounts, ledger, ledger_closed_at
         FROM liquidity_events
         WHERE contract_id = $1
           AND ($2::text IS NULL OR event_kind = $2)
           AND ($3::text IS NULL OR provider = $3)
           AND ($4::bigint IS NULL OR ledger < $4 OR (ledger = $4 AND event_id < $5))
         ORDER BY ledger DESC, event_id DESC
         LIMIT $6 OFFSET $7",
    )
    .bind(&contract_id)
    .bind(&q.kind)
    .bind(&q.provider)
    .bind(after_ledger)
    .bind(after_event_id)
    .bind(page.fetch_limit())
    .bind(page.offset)
    .fetch_all(&state.pool)
    .await?;

    Ok(page.finish(rows, |r| LedgerCursor::new(r.ledger, &r.event_id)))
}

#[cfg(test)]
mod tests {
    //! Handler-level tests. They need a migrated throwaway database:
    //!
    //!   TEST_DATABASE_URL=postgres://… cargo test -p lumenqraph-api -- --ignored

    use axum::http::StatusCode;
    use serde_json::json;

    use super::list_liquidity_events;
    use crate::routes::test_support::{newest_first, Fixture};

    /// Seed five liquidity events (two share ledger 400) and return their
    /// event ids in the order the endpoint must return them.
    async fn seed(fx: &Fixture) -> Vec<String> {
        let rows: [(u32, i64, &str, Option<&str>); 5] = [
            (1, 400, "add", Some("GALICE")),
            (2, 400, "add", Some("GBOB")),
            (3, 401, "remove", Some("GALICE")),
            (4, 402, "add", None),
            (5, 403, "remove", Some("GBOB")),
        ];
        let mut expected = Vec::new();
        for (n, ledger, kind, provider) in rows {
            let event_id = fx.insert_event(n, ledger).await;
            sqlx::query(
                "INSERT INTO liquidity_events
                    (event_id, contract_id, event_kind, provider, amount_a, amount_b,
                     shares, raw_event_name, extra_amounts, ledger, ledger_closed_at)
                 SELECT event_id, contract_id, $2, $3, $4, $5, $6, $2, $7,
                        ledger, ledger_closed_at
                 FROM events WHERE event_id = $1",
            )
            .bind(&event_id)
            .bind(kind)
            .bind(provider)
            .bind((n * 10).to_string())
            .bind((n * 20).to_string())
            .bind((n * 5).to_string())
            .bind(json!([(n * 30).to_string()]))
            .execute(&fx.pool)
            .await
            .unwrap();
            expected.push((ledger, event_id));
        }
        newest_first(expected)
    }

    async fn setup(tag: u8) -> (Fixture, Vec<String>) {
        let fx = Fixture::new("liquidity", tag, list_liquidity_events).await;
        let expected = seed(&fx).await;
        (fx, expected)
    }

    #[tokio::test]
    #[ignore]
    async fn liquidity_default_order_and_row_shape() {
        let (fx, expected) = setup(0xa0).await;
        // Rows of another contract must never leak into this one's list.
        let other = Fixture::new("liquidity", 0xaf, list_liquidity_events).await;
        seed(&other).await;

        fx.assert_default_order(&expected).await;
        let reply = fx.get_ok("").await;
        let newest = &reply.body["data"][0];
        assert_eq!(newest["contract_id"], fx.contract.as_str());
        assert_eq!(newest["event_kind"], "remove");
        assert_eq!(newest["provider"], "GBOB");
        assert_eq!(newest["amount_a"], "50");
        assert_eq!(newest["amount_b"], "100");
        assert_eq!(newest["shares"], "25");
        assert_eq!(newest["raw_event_name"], "remove");
        assert_eq!(newest["extra_amounts"], json!(["150"]));

        other.reset().await;
        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn liquidity_limit_is_clamped() {
        let (fx, expected) = setup(0xa1).await;
        fx.assert_limit_clamped(&expected).await;
        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn liquidity_pagination_walks_every_row_once() {
        let (fx, expected) = setup(0xa2).await;
        fx.assert_walk("", 2, &expected).await;
        fx.assert_walk("", 1, &expected).await;
        let adds = [fx.event_id(4), fx.event_id(2), fx.event_id(1)];
        fx.assert_walk("kind=add", 2, &adds).await;
        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn liquidity_filter_by_kind_and_provider() {
        let (fx, _) = setup(0xa3).await;
        let id = |n| fx.event_id(n);

        assert_eq!(fx.ids("kind=add").await, [id(4), id(2), id(1)]);
        assert_eq!(fx.ids("kind=remove").await, [id(5), id(3)]);
        assert_eq!(fx.ids("provider=GALICE").await, [id(3), id(1)]);
        assert_eq!(fx.ids("provider=GBOB").await, [id(5), id(2)]);
        assert_eq!(fx.ids("kind=add&provider=GBOB").await, [id(2)]);

        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn liquidity_empty_result_envelope() {
        let (fx, _) = setup(0xa4).await;
        fx.assert_empty("provider=GNOBODY").await;
        fx.assert_empty("kind=remove&provider=GCAROL").await;
        fx.reset().await;
        // A contract with no rows at all.
        fx.assert_empty("").await;
    }

    #[tokio::test]
    #[ignore]
    async fn liquidity_rejects_bad_cursor_and_flags_offset() {
        let (fx, expected) = setup(0xa5).await;
        fx.assert_rejects_bad_cursor().await;
        fx.assert_offset_deprecated(&expected).await;
        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn liquidity_rejects_invalid_contract_id_and_kind() {
        let fx = Fixture::new("liquidity", 0xa6, list_liquidity_events).await;
        fx.assert_rejects_invalid_contract().await;

        for kind in ["ADD", "deposit", ""] {
            let reply = fx.get(&format!("kind={kind}")).await;
            assert_eq!(reply.status, StatusCode::BAD_REQUEST, "kind={kind}");
            assert_eq!(reply.code(), Some("bad_request"), "kind={kind}");
        }
    }
}
