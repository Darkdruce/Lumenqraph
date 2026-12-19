//! `GET /contracts/:contract_id/nfts` — materialized NFT event view for a
//! contract (mint/transfer/burn), newest first.
//! Optional filters: `?kind=` (mint|transfer|burn), `?from=`, `?to=`, `?token_id=`.
//!
//! Keyset pagination via `after=` (the `next_cursor` of the previous page).
//! `offset` is deprecated, capped at [`crate::pagination::MAX_OFFSET`], and
//! answered with a `Deprecation` header.

use axum::extract::{Query, State};
use lumenqraph_core::NftEvent;
use serde::Deserialize;

use crate::error::{ApiError, ApiResult};
use crate::extract::ValidContractId;
use crate::pagination::{LedgerCursor, Page, PageRequest};
use crate::state::AppState;

#[derive(Deserialize)]
pub struct NftsQuery {
    #[serde(default = "default_limit")]
    limit: i64,
    #[serde(default)]
    offset: i64,
    /// Opaque cursor from a previous response's `next_cursor`.
    after: Option<String>,
    /// Filter by event kind: "mint" | "transfer" | "burn".
    kind: Option<String>,
    from: Option<String>,
    to: Option<String>,
    token_id: Option<String>,
}

fn default_limit() -> i64 {
    50
}

/// Response envelope for `GET /contracts/:contract_id/nfts`.
pub type NftsResponse = Page<NftEvent>;

pub async fn list_nft_events(
    State(state): State<AppState>,
    ValidContractId(contract_id): ValidContractId,
    Query(q): Query<NftsQuery>,
) -> ApiResult<NftsResponse> {
    // Validate kind filter early.
    if let Some(ref kind) = q.kind {
        if !matches!(kind.as_str(), "mint" | "transfer" | "burn") {
            return Err(ApiError::bad_request(
                "kind must be one of: mint, transfer, burn",
            ));
        }
    }
    let page = PageRequest::<LedgerCursor>::parse(q.limit, 1000, q.offset, q.after.as_deref())?;
    let (after_ledger, after_event_id) = match page.after {
        Some(ref c) => (Some(c.ledger), Some(c.event_id.as_str())),
        None => (None, None),
    };

    let rows: Vec<NftEvent> = sqlx::query_as(
        "SELECT event_id, contract_id, event_kind, from_addr, to_addr,
                token_id, ledger, ledger_closed_at
         FROM nft_events
         WHERE contract_id = $1
           AND ($2::text IS NULL OR event_kind = $2)
           AND ($3::text IS NULL OR from_addr = $3)
           AND ($4::text IS NULL OR to_addr = $4)
           AND ($5::text IS NULL OR token_id = $5)
           AND ($6::bigint IS NULL OR ledger < $6 OR (ledger = $6 AND event_id < $7))
         ORDER BY ledger DESC, event_id DESC
         LIMIT $8 OFFSET $9",
    )
    .bind(&contract_id)
    .bind(&q.kind)
    .bind(&q.from)
    .bind(&q.to)
    .bind(&q.token_id)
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
    use serde_json::Value;

    use super::list_nft_events;
    use crate::routes::test_support::{newest_first, Fixture};

    /// Seed five NFT events (two share ledger 300) and return their event ids
    /// in the order the endpoint must return them.
    async fn seed(fx: &Fixture) -> Vec<String> {
        let rows: [(u32, i64, &str, Option<&str>, Option<&str>, &str); 5] = [
            (1, 300, "mint", None, Some("GALICE"), "1"),
            (2, 300, "mint", None, Some("GBOB"), "2"),
            (3, 301, "transfer", Some("GALICE"), Some("GBOB"), "1"),
            (4, 302, "transfer", Some("GBOB"), Some("GCAROL"), "2"),
            (5, 303, "burn", Some("GBOB"), None, "1"),
        ];
        let mut expected = Vec::new();
        for (n, ledger, kind, from, to, token_id) in rows {
            let event_id = fx.insert_event(n, ledger).await;
            sqlx::query(
                "INSERT INTO nft_events
                    (event_id, contract_id, event_kind, from_addr, to_addr, token_id,
                     ledger, ledger_closed_at)
                 SELECT event_id, contract_id, $2, $3, $4, $5, ledger, ledger_closed_at
                 FROM events WHERE event_id = $1",
            )
            .bind(&event_id)
            .bind(kind)
            .bind(from)
            .bind(to)
            .bind(token_id)
            .execute(&fx.pool)
            .await
            .unwrap();
            expected.push((ledger, event_id));
        }
        newest_first(expected)
    }

    async fn setup(tag: u8) -> (Fixture, Vec<String>) {
        let fx = Fixture::new("nfts", tag, list_nft_events).await;
        let expected = seed(&fx).await;
        (fx, expected)
    }

    #[tokio::test]
    #[ignore]
    async fn nfts_default_order_and_row_shape() {
        let (fx, expected) = setup(0x90).await;
        // Rows of another contract must never leak into this one's list.
        let other = Fixture::new("nfts", 0x9f, list_nft_events).await;
        seed(&other).await;

        fx.assert_default_order(&expected).await;
        let reply = fx.get_ok("").await;
        let newest = &reply.body["data"][0];
        assert_eq!(newest["contract_id"], fx.contract.as_str());
        assert_eq!(newest["event_kind"], "burn");
        assert_eq!(newest["from_addr"], "GBOB");
        assert_eq!(newest["to_addr"], Value::Null);
        assert_eq!(newest["token_id"], "1");

        other.reset().await;
        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn nfts_limit_is_clamped() {
        let (fx, expected) = setup(0x91).await;
        fx.assert_limit_clamped(&expected).await;
        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn nfts_pagination_walks_every_row_once() {
        let (fx, expected) = setup(0x92).await;
        fx.assert_walk("", 2, &expected).await;
        fx.assert_walk("", 1, &expected).await;
        let token_one = [fx.event_id(5), fx.event_id(3), fx.event_id(1)];
        fx.assert_walk("token_id=1", 2, &token_one).await;
        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn nfts_filter_by_kind_addresses_and_token() {
        let (fx, _) = setup(0x93).await;
        let id = |n| fx.event_id(n);

        assert_eq!(fx.ids("kind=mint").await, [id(2), id(1)]);
        assert_eq!(fx.ids("kind=transfer").await, [id(4), id(3)]);
        assert_eq!(fx.ids("kind=burn").await, [id(5)]);
        assert_eq!(fx.ids("from=GBOB").await, [id(5), id(4)]);
        assert_eq!(fx.ids("to=GBOB").await, [id(3), id(2)]);
        assert_eq!(fx.ids("token_id=2").await, [id(4), id(2)]);
        assert_eq!(fx.ids("kind=mint&token_id=1").await, [id(1)]);
        let all = "kind=transfer&from=GALICE&to=GBOB&token_id=1";
        assert_eq!(fx.ids(all).await, [id(3)]);

        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn nfts_empty_result_envelope() {
        let (fx, _) = setup(0x94).await;
        fx.assert_empty("token_id=999").await;
        fx.assert_empty("kind=burn&to=GALICE").await;
        fx.reset().await;
        // A contract with no rows at all.
        fx.assert_empty("").await;
    }

    #[tokio::test]
    #[ignore]
    async fn nfts_rejects_bad_cursor_and_flags_offset() {
        let (fx, expected) = setup(0x95).await;
        fx.assert_rejects_bad_cursor().await;
        fx.assert_offset_deprecated(&expected).await;
        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn nfts_rejects_invalid_contract_id_and_kind() {
        let fx = Fixture::new("nfts", 0x96, list_nft_events).await;
        fx.assert_rejects_invalid_contract().await;

        for kind in ["MINT", "swap", ""] {
            let reply = fx.get(&format!("kind={kind}")).await;
            assert_eq!(reply.status, StatusCode::BAD_REQUEST, "kind={kind}");
            assert_eq!(reply.code(), Some("bad_request"), "kind={kind}");
        }
    }
}
