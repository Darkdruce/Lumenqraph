//! `GET /contracts/:contract_id/transfers` — the materialized token-transfer
//! view for a contract (from/to/amount), newest first. Optional `?from=`/`?to=`
//! address filters.
//!
//! Keyset pagination via `after=` (the `next_cursor` of the previous page).
//! `offset` is deprecated, capped at [`crate::pagination::MAX_OFFSET`], and
//! answered with a `Deprecation` header.

use axum::extract::{Query, State};
use lumenqraph_core::TokenTransfer;
use serde::Deserialize;

use crate::error::ApiResult;
use crate::extract::ValidContractId;
use crate::pagination::{LedgerCursor, Page, PageRequest};
use crate::state::AppState;

#[derive(Deserialize)]
pub struct TransfersQuery {
    #[serde(default = "default_limit")]
    limit: i64,
    #[serde(default)]
    offset: i64,
    /// Opaque cursor from a previous response's `next_cursor`.
    after: Option<String>,
    from: Option<String>,
    to: Option<String>,
}

fn default_limit() -> i64 {
    50
}

/// Response envelope for `GET /contracts/:contract_id/transfers`.
pub type TransfersResponse = Page<TokenTransfer>;

pub async fn list_transfers(
    State(state): State<AppState>,
    ValidContractId(contract_id): ValidContractId,
    Query(q): Query<TransfersQuery>,
) -> ApiResult<TransfersResponse> {
    let page = PageRequest::<LedgerCursor>::parse(q.limit, 1000, q.offset, q.after.as_deref())?;
    let (after_ledger, after_event_id) = match page.after {
        Some(ref c) => (Some(c.ledger), Some(c.event_id.as_str())),
        None => (None, None),
    };

    let transfers: Vec<TokenTransfer> = sqlx::query_as(
        "SELECT event_id, contract_id, from_addr, to_addr, amount::text AS amount, kind, ledger, ledger_closed_at
         FROM token_transfers
         WHERE contract_id = $1
           AND ($2::text IS NULL OR from_addr = $2)
           AND ($3::text IS NULL OR to_addr = $3)
           AND ($4::bigint IS NULL OR ledger < $4 OR (ledger = $4 AND event_id < $5))
         ORDER BY ledger DESC, event_id DESC
         LIMIT $6 OFFSET $7",
    )
    .bind(&contract_id)
    .bind(&q.from)
    .bind(&q.to)
    .bind(after_ledger)
    .bind(after_event_id)
    .bind(page.fetch_limit())
    .bind(page.offset)
    .fetch_all(&state.pool)
    .await?;

    Ok(page.finish(transfers, |t| LedgerCursor::new(t.ledger, &t.event_id)))
}

#[cfg(test)]
mod tests {
    //! Handler-level tests. They need a migrated throwaway database:
    //!
    //!   TEST_DATABASE_URL=postgres://… cargo test -p lumenqraph-api -- --ignored

    use serde_json::Value;

    use super::list_transfers;
    use crate::routes::test_support::{newest_first, Fixture};

    /// Seed five transfers (two share ledger 100) and return their event ids
    /// in the order the endpoint must return them.
    async fn seed(fx: &Fixture) -> Vec<String> {
        let rows: [(u32, i64, Option<&str>, Option<&str>, &str); 5] = [
            (1, 100, Some("GALICE"), Some("GBOB"), "transfer"),
            (2, 100, Some("GBOB"), Some("GALICE"), "transfer"),
            (3, 101, Some("GALICE"), Some("GCAROL"), "transfer"),
            (4, 102, None, Some("GALICE"), "mint"),
            (5, 103, Some("GCAROL"), None, "burn"),
        ];
        let mut expected = Vec::new();
        for (n, ledger, from, to, kind) in rows {
            let event_id = fx.insert_event(n, ledger).await;
            sqlx::query(
                "INSERT INTO token_transfers
                    (event_id, contract_id, from_addr, to_addr, amount, kind,
                     ledger, ledger_closed_at)
                 SELECT event_id, contract_id, $2, $3, $4, $5, ledger, ledger_closed_at
                 FROM events WHERE event_id = $1",
            )
            .bind(&event_id)
            .bind(from)
            .bind(to)
            .bind((n * 10).to_string())
            .bind(kind)
            .execute(&fx.pool)
            .await
            .unwrap();
            expected.push((ledger, event_id));
        }
        newest_first(expected)
    }

    async fn setup(tag: u8) -> (Fixture, Vec<String>) {
        let fx = Fixture::new("transfers", tag, list_transfers).await;
        let expected = seed(&fx).await;
        (fx, expected)
    }

    #[tokio::test]
    #[ignore]
    async fn transfers_default_order_and_row_shape() {
        let (fx, expected) = setup(0x70).await;
        // Rows of another contract must never leak into this one's list.
        let other = Fixture::new("transfers", 0x7f, list_transfers).await;
        seed(&other).await;

        fx.assert_default_order(&expected).await;
        let reply = fx.get_ok("").await;
        let newest = &reply.body["data"][0];
        assert_eq!(newest["contract_id"], fx.contract.as_str());
        assert_eq!(newest["from_addr"], "GCAROL");
        assert_eq!(newest["to_addr"], Value::Null);
        assert_eq!(newest["amount"], "50");
        assert_eq!(newest["kind"], "burn");
        assert_eq!(newest["ledger"], 103);

        other.reset().await;
        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn transfers_limit_is_clamped() {
        let (fx, expected) = setup(0x71).await;
        fx.assert_limit_clamped(&expected).await;
        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn transfers_pagination_walks_every_row_once() {
        let (fx, expected) = setup(0x72).await;
        fx.assert_walk("", 2, &expected).await;
        fx.assert_walk("", 1, &expected).await;
        let from_alice = [fx.event_id(3), fx.event_id(1)];
        fx.assert_walk("from=GALICE", 1, &from_alice).await;
        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn transfers_filter_by_from_and_to() {
        let (fx, _) = setup(0x73).await;
        let id = |n| fx.event_id(n);

        assert_eq!(fx.ids("from=GALICE").await, [id(3), id(1)]);
        assert_eq!(fx.ids("from=GCAROL").await, [id(5)]);
        assert_eq!(fx.ids("to=GALICE").await, [id(4), id(2)]);
        assert_eq!(fx.ids("to=GBOB").await, [id(1)]);
        assert_eq!(fx.ids("from=GALICE&to=GCAROL").await, [id(3)]);
        assert!(fx.ids("from=GALICE&to=GALICE").await.is_empty());

        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn transfers_empty_result_envelope() {
        let (fx, _) = setup(0x74).await;
        fx.assert_empty("from=GNOBODY").await;
        fx.assert_empty("to=GNOBODY").await;
        fx.reset().await;
        // A contract with no rows at all.
        fx.assert_empty("").await;
    }

    #[tokio::test]
    #[ignore]
    async fn transfers_rejects_bad_cursor_and_flags_offset() {
        let (fx, expected) = setup(0x75).await;
        fx.assert_rejects_bad_cursor().await;
        fx.assert_offset_deprecated(&expected).await;
        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn transfers_rejects_invalid_contract_id() {
        let fx = Fixture::new("transfers", 0x76, list_transfers).await;
        fx.assert_rejects_invalid_contract().await;
    }
}
