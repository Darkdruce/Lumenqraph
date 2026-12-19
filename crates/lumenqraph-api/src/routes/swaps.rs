//! `GET /contracts/:contract_id/swaps` — materialized AMM swap view for a
//! contract (sender/sell_token/buy_token/amounts), newest first.
//! Optional filters: `?sender=`, `?sell_token=`, `?buy_token=`.
//!
//! Keyset pagination via `after=` (the `next_cursor` of the previous page).
//! `offset` is deprecated, capped at [`crate::pagination::MAX_OFFSET`], and
//! answered with a `Deprecation` header.

use axum::extract::{Query, State};
use lumenqraph_core::AmmSwap;
use serde::Deserialize;

use crate::error::ApiResult;
use crate::extract::ValidContractId;
use crate::pagination::{LedgerCursor, Page, PageRequest};
use crate::state::AppState;

#[derive(Deserialize)]
pub struct SwapsQuery {
    #[serde(default = "default_limit")]
    limit: i64,
    #[serde(default)]
    offset: i64,
    /// Opaque cursor from a previous response's `next_cursor`.
    after: Option<String>,
    sender: Option<String>,
    sell_token: Option<String>,
    buy_token: Option<String>,
}

fn default_limit() -> i64 {
    50
}

/// Response envelope for `GET /contracts/:contract_id/swaps`.
pub type SwapsResponse = Page<AmmSwap>;

pub async fn list_swaps(
    State(state): State<AppState>,
    ValidContractId(contract_id): ValidContractId,
    Query(q): Query<SwapsQuery>,
) -> ApiResult<SwapsResponse> {
    let page = PageRequest::<LedgerCursor>::parse(q.limit, 1000, q.offset, q.after.as_deref())?;
    let (after_ledger, after_event_id) = match page.after {
        Some(ref c) => (Some(c.ledger), Some(c.event_id.as_str())),
        None => (None, None),
    };

    let rows: Vec<AmmSwap> = sqlx::query_as(
        "SELECT event_id, contract_id, sender, sell_token, buy_token,
                sell_amount, buy_amount, raw_event_name, ledger, ledger_closed_at
         FROM amm_swaps
         WHERE contract_id = $1
           AND ($2::text IS NULL OR sender = $2)
           AND ($3::text IS NULL OR sell_token = $3)
           AND ($4::text IS NULL OR buy_token = $4)
           AND ($5::bigint IS NULL OR ledger < $5 OR (ledger = $5 AND event_id < $6))
         ORDER BY ledger DESC, event_id DESC
         LIMIT $7 OFFSET $8",
    )
    .bind(&contract_id)
    .bind(&q.sender)
    .bind(&q.sell_token)
    .bind(&q.buy_token)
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

    use super::list_swaps;
    use crate::routes::test_support::{newest_first, Fixture};

    /// Seed five swaps (two share ledger 200) and return their event ids in
    /// the order the endpoint must return them.
    async fn seed(fx: &Fixture) -> Vec<String> {
        let rows: [(u32, i64, Option<&str>, &str, &str); 5] = [
            (1, 200, Some("GALICE"), "CUSDC", "CXLM"),
            (2, 200, Some("GBOB"), "CXLM", "CUSDC"),
            (3, 201, Some("GALICE"), "CXLM", "CEURC"),
            (4, 202, None, "CUSDC", "CEURC"),
            (5, 203, Some("GBOB"), "CUSDC", "CXLM"),
        ];
        let mut expected = Vec::new();
        for (n, ledger, sender, sell_token, buy_token) in rows {
            let event_id = fx.insert_event(n, ledger).await;
            sqlx::query(
                "INSERT INTO amm_swaps
                    (event_id, contract_id, sender, sell_token, buy_token, sell_amount,
                     buy_amount, raw_event_name, ledger, ledger_closed_at)
                 SELECT event_id, contract_id, $2, $3, $4, $5, $6, 'swap',
                        ledger, ledger_closed_at
                 FROM events WHERE event_id = $1",
            )
            .bind(&event_id)
            .bind(sender)
            .bind(sell_token)
            .bind(buy_token)
            .bind((n * 100).to_string())
            .bind((n * 99).to_string())
            .execute(&fx.pool)
            .await
            .unwrap();
            expected.push((ledger, event_id));
        }
        newest_first(expected)
    }

    async fn setup(tag: u8) -> (Fixture, Vec<String>) {
        let fx = Fixture::new("swaps", tag, list_swaps).await;
        let expected = seed(&fx).await;
        (fx, expected)
    }

    #[tokio::test]
    #[ignore]
    async fn swaps_default_order_and_row_shape() {
        let (fx, expected) = setup(0x80).await;
        // Rows of another contract must never leak into this one's list.
        let other = Fixture::new("swaps", 0x8f, list_swaps).await;
        seed(&other).await;

        fx.assert_default_order(&expected).await;
        let reply = fx.get_ok("").await;
        let newest = &reply.body["data"][0];
        assert_eq!(newest["contract_id"], fx.contract.as_str());
        assert_eq!(newest["sender"], "GBOB");
        assert_eq!(newest["sell_token"], "CUSDC");
        assert_eq!(newest["buy_token"], "CXLM");
        assert_eq!(newest["sell_amount"], "500");
        assert_eq!(newest["buy_amount"], "495");
        assert_eq!(newest["raw_event_name"], "swap");

        other.reset().await;
        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn swaps_limit_is_clamped() {
        let (fx, expected) = setup(0x81).await;
        fx.assert_limit_clamped(&expected).await;
        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn swaps_pagination_walks_every_row_once() {
        let (fx, expected) = setup(0x82).await;
        fx.assert_walk("", 2, &expected).await;
        fx.assert_walk("", 1, &expected).await;
        let sells_usdc = [fx.event_id(5), fx.event_id(4), fx.event_id(1)];
        fx.assert_walk("sell_token=CUSDC", 2, &sells_usdc).await;
        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn swaps_filter_by_sender_and_tokens() {
        let (fx, _) = setup(0x83).await;
        let id = |n| fx.event_id(n);

        assert_eq!(fx.ids("sender=GALICE").await, [id(3), id(1)]);
        assert_eq!(fx.ids("sender=GBOB").await, [id(5), id(2)]);
        assert_eq!(fx.ids("sell_token=CXLM").await, [id(3), id(2)]);
        assert_eq!(fx.ids("buy_token=CEURC").await, [id(4), id(3)]);
        let both = "sell_token=CUSDC&buy_token=CXLM";
        assert_eq!(fx.ids(both).await, [id(5), id(1)]);
        let all = "sender=GBOB&sell_token=CUSDC&buy_token=CXLM";
        assert_eq!(fx.ids(all).await, [id(5)]);

        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn swaps_empty_result_envelope() {
        let (fx, _) = setup(0x84).await;
        fx.assert_empty("sender=GNOBODY").await;
        fx.assert_empty("sell_token=CEURC").await;
        let no_match = "buy_token=CUSDC&sender=GALICE&sell_token=CUSDC";
        fx.assert_empty(no_match).await;
        fx.reset().await;
        // A contract with no rows at all.
        fx.assert_empty("").await;
    }

    #[tokio::test]
    #[ignore]
    async fn swaps_rejects_bad_cursor_and_flags_offset() {
        let (fx, expected) = setup(0x85).await;
        fx.assert_rejects_bad_cursor().await;
        fx.assert_offset_deprecated(&expected).await;
        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn swaps_rejects_invalid_contract_id() {
        let fx = Fixture::new("swaps", 0x86, list_swaps).await;
        fx.assert_rejects_invalid_contract().await;
    }
}
