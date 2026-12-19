//! Keyset (cursor) pagination utilities shared by every list endpoint.
//!
//! List endpoints page newest-first with an opaque `after` cursor. For the
//! materialized event views the cursor is base64 of `(ledger, event_id)`; for
//! webhook deliveries it is base64 of the row `id`. Keyset paging costs the
//! same on page 1 and page 10,000, unlike `OFFSET`, which scans and discards
//! every skipped row.
//!
//! `offset` is still accepted for backward compatibility, but it is:
//!
//! - capped at [`MAX_OFFSET`] rows (400 beyond that), and
//! - deprecated: responses to offset requests carry a `Deprecation: true`
//!   header and a `Warning` header pointing at the `after` cursor.
//!
//! Every list endpoint answers with the same envelope ([`Page`]):
//!
//! ```json
//! { "data": [...], "has_more": true, "next_cursor": "MTIzfGFiYw==" }
//! ```

use axum::http::{HeaderName, HeaderValue};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use serde::Serialize;

use crate::error::ApiError;

/// Deepest `offset` still served. Deeper pages must use the `after` cursor.
pub const MAX_OFFSET: i64 = 10_000;

/// Value of the `Warning` header sent with offset-paginated responses.
const OFFSET_DEPRECATION_WARNING: &str =
    "299 - \"offset pagination is deprecated; use the 'after' cursor from next_cursor\"";

/// Encode an opaque cursor payload as URL-safe base64 without padding.
///
/// The output only contains `[A-Za-z0-9_-]`, so it survives being pasted into a
/// query string without percent-encoding.
fn encode_payload(payload: &str) -> String {
    URL_SAFE_NO_PAD.encode(payload)
}

/// Decode an opaque cursor payload.
///
/// Accepts the URL-safe alphabet and, for backward compatibility, the standard
/// alphabet that cursors issued before the switch still use.
fn decode_payload(raw: &str) -> Result<String, &'static str> {
    let bytes = URL_SAFE_NO_PAD
        .decode(raw)
        .or_else(|_| STANDARD.decode(raw))
        .map_err(|_| "invalid cursor")?;
    String::from_utf8(bytes).map_err(|_| "invalid cursor")
}

/// Encode a cursor from (ledger, event_id) position.
pub fn encode_cursor(ledger: i64, event_id: &str) -> String {
    encode_payload(&format!("{ledger}|{event_id}"))
}

/// Decode a cursor to (ledger, event_id).
///
/// - `Ok(None)` — no cursor supplied; callers should start from the newest page.
/// - `Ok(Some((ledger, id)))` — valid cursor, decoded successfully.
/// - `Err` — cursor was present but malformed; callers must surface an error to
///   the client rather than silently restarting from page 1.
pub fn decode_cursor(cursor: Option<&str>) -> Result<Option<(i64, String)>, &'static str> {
    let Some(raw) = cursor else { return Ok(None) };
    let s = decode_payload(raw)?;
    let (ledger, id) = s.split_once('|').ok_or("invalid cursor")?;
    let ledger = ledger.parse::<i64>().map_err(|_| "invalid cursor")?;
    Ok(Some((ledger, id.to_string())))
}

/// Encode a cursor from a (last_seen_ledger, contract_id) position.
///
/// Used by the `contracts` connection, which orders by
/// `last_seen_ledger DESC, contract_id`.
pub fn encode_contract_cursor(last_seen_ledger: i64, contract_id: &str) -> String {
    encode_payload(&format!("{last_seen_ledger}|{contract_id}"))
}

/// Decode a cursor to (last_seen_ledger, contract_id).
///
/// Same wire format as [`decode_cursor`], so both share one implementation.
pub fn decode_contract_cursor(cursor: Option<&str>) -> Result<Option<(i64, String)>, &'static str> {
    decode_cursor(cursor)
}

/// A keyset position that round-trips through an opaque `after` string.
pub trait Cursor: Sized {
    fn encode(&self) -> String;
    fn decode(raw: &str) -> Result<Self, &'static str>;
}

/// `(ledger, event_id)` position, used by all event-derived views.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerCursor {
    pub ledger: i64,
    pub event_id: String,
}

impl LedgerCursor {
    pub fn new(ledger: i64, event_id: &str) -> Self {
        Self {
            ledger,
            event_id: event_id.to_string(),
        }
    }
}

impl Cursor for LedgerCursor {
    fn encode(&self) -> String {
        encode_cursor(self.ledger, &self.event_id)
    }

    fn decode(raw: &str) -> Result<Self, &'static str> {
        let (ledger, event_id) = decode_cursor(Some(raw))?.ok_or("invalid cursor")?;
        Ok(Self { ledger, event_id })
    }
}

/// Monotonic row-id position, used for tables keyed by a `BIGSERIAL` id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdCursor(pub i64);

impl Cursor for IdCursor {
    fn encode(&self) -> String {
        encode_payload(&self.0.to_string())
    }

    fn decode(raw: &str) -> Result<Self, &'static str> {
        let s = decode_payload(raw)?;
        s.parse::<i64>().map(IdCursor).map_err(|_| "invalid cursor")
    }
}

/// A validated page request: clamped `limit`, capped `offset`, decoded cursor.
///
/// When a cursor is supplied `offset` is ignored (forced to 0).
#[derive(Debug)]
pub struct PageRequest<C> {
    pub limit: i64,
    pub offset: i64,
    pub after: Option<C>,
}

impl<C: Cursor> PageRequest<C> {
    /// Validate raw query parameters.
    ///
    /// `limit` is clamped to `1..=max_limit`. An `offset` above [`MAX_OFFSET`]
    /// without a cursor is rejected; a malformed cursor is rejected.
    pub fn parse(
        limit: i64,
        max_limit: i64,
        offset: i64,
        after: Option<&str>,
    ) -> Result<Self, ApiError> {
        let limit = limit.clamp(1, max_limit);
        let after = after
            .map(C::decode)
            .transpose()
            .map_err(|e| ApiError::bad_request(format!("invalid cursor: {e}")))?;
        let offset = if after.is_some() { 0 } else { offset.max(0) };
        if offset > MAX_OFFSET {
            return Err(ApiError::bad_request(format!(
                "offset pagination is limited to {MAX_OFFSET} rows. For deeper pages, use \
                 cursor pagination with the 'after' parameter (see API documentation)."
            )));
        }
        Ok(Self {
            limit,
            offset,
            after,
        })
    }

    /// Row count to request from the database: one extra sentinel row tells us
    /// whether another page exists without a `COUNT(*)`.
    pub fn fetch_limit(&self) -> i64 {
        self.limit + 1
    }

    /// Whether this request uses deprecated offset pagination.
    pub fn uses_offset(&self) -> bool {
        self.after.is_none() && self.offset > 0
    }

    /// Trim the sentinel row and build the response envelope. `cursor_of`
    /// extracts the keyset position of a row.
    pub fn finish<T>(&self, mut rows: Vec<T>, cursor_of: impl Fn(&T) -> C) -> Page<T> {
        let has_more = rows.len() as i64 > self.limit;
        if has_more {
            rows.truncate(self.limit as usize);
        }
        let next_cursor = if has_more {
            rows.last().map(|r| cursor_of(r).encode())
        } else {
            None
        };
        Page {
            data: rows,
            has_more,
            next_cursor,
            offset_deprecated: self.uses_offset(),
        }
    }
}

/// Uniform list response envelope.
#[derive(Debug, Serialize)]
pub struct Page<T> {
    /// The rows in this page.
    pub data: Vec<T>,
    /// Whether more rows are available after this page.
    pub has_more: bool,
    /// Opaque cursor to pass as `after` for the next page. Null on the last page.
    pub next_cursor: Option<String>,
    /// Whether the request used deprecated offset pagination (drives headers).
    #[serde(skip)]
    pub offset_deprecated: bool,
}

impl<T: Serialize> IntoResponse for Page<T> {
    fn into_response(self) -> Response {
        let deprecated = self.offset_deprecated;
        respond(self, deprecated)
    }
}

/// Serialize `body` as JSON, adding the offset deprecation headers when
/// `offset_deprecated` is set. Used by endpoints that wrap [`Page`] in a larger
/// body.
pub fn respond<B: Serialize>(body: B, offset_deprecated: bool) -> Response {
    let mut response = Json(body).into_response();
    if offset_deprecated {
        let headers = response.headers_mut();
        headers.insert(
            HeaderName::from_static("deprecation"),
            HeaderValue::from_static("true"),
        );
        if let Ok(value) = HeaderValue::from_str(OFFSET_DEPRECATION_WARNING) {
            headers.insert(HeaderName::from_static("warning"), value);
        }
    }
    response
}

#[cfg(test)]
mod tests {
    use axum::http::StatusCode;
    use base64::engine::general_purpose::URL_SAFE;
    use proptest::prelude::*;
    use serde_json::Value;

    use super::*;
    use crate::error::ErrorCode;

    /// Assert `err` is a 400 `bad_request` whose message contains `needle`.
    fn assert_bad_request(err: ApiError, needle: &str) {
        match err {
            ApiError::Status(status, code, msg) => {
                assert_eq!(status, StatusCode::BAD_REQUEST);
                assert_eq!(code, ErrorCode::BadRequest);
                assert!(msg.contains(needle), "message `{msg}` lacks `{needle}`");
            }
            other => panic!("expected a 400 bad_request, got {other:?}"),
        }
    }

    async fn body_json(response: Response) -> Value {
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    // ---- encode / decode -------------------------------------------------

    #[test]
    fn encode_cursor_is_url_safe_and_unpadded() {
        // Payloads whose standard encoding would need `+`, `/` or `=` padding.
        for (ledger, id) in [(1, "?>?"), (123, "ÿÿÿ"), (9_999_999, "a~b~c")] {
            let cursor = encode_cursor(ledger, id);
            assert!(
                cursor
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
                "cursor `{cursor}` is not URL-safe"
            );
        }
    }

    #[test]
    fn decode_cursor_round_trips_table() {
        let cases: &[(i64, &str)] = &[
            (0, ""),
            (1, "abc"),
            (123, "0000123-0000000001"),
            (i64::MAX, "max"),
            (i64::MIN, "min"),
            (-42, "negative-ledger"),
            (7, "a|b"),
            (7, "|leading|and|trailing|"),
            (7, "ünïcødé ✓"),
            (7, "with spaces and = + / signs"),
        ];
        for &(ledger, id) in cases {
            let encoded = encode_cursor(ledger, id);
            assert_eq!(
                decode_cursor(Some(&encoded)),
                Ok(Some((ledger, id.to_string()))),
                "round trip of ({ledger}, {id:?})"
            );
        }
    }

    #[test]
    fn decode_cursor_none_means_first_page() {
        assert_eq!(decode_cursor(None), Ok(None));
        assert_eq!(decode_contract_cursor(None), Ok(None));
    }

    #[test]
    fn decode_cursor_splits_on_first_pipe_only() {
        // The ledger can never contain `|`, so everything after the first one
        // belongs to the event id.
        let raw = URL_SAFE_NO_PAD.encode("10|evt|with|pipes");
        assert_eq!(
            decode_cursor(Some(&raw)),
            Ok(Some((10, "evt|with|pipes".to_string())))
        );
    }

    #[test]
    fn decode_cursor_accepts_legacy_standard_base64() {
        // Cursors issued before the URL-safe switch used the padded standard
        // alphabet. Pick payloads whose standard encoding has `+`, `/` or `=`
        // so that only the fallback can decode them.
        for (ledger, id) in [(1_i64, "?>?"), (2, "ÿÿ"), (3, "ab"), (4, "x~y")] {
            let payload = format!("{ledger}|{id}");
            let legacy = STANDARD.encode(payload.as_bytes());
            assert!(
                legacy.contains(|c| matches!(c, '+' | '/' | '=')),
                "test payload `{payload}` must exercise the legacy alphabet, got `{legacy}`"
            );
            assert_eq!(
                decode_cursor(Some(&legacy)),
                Ok(Some((ledger, id.to_string()))),
                "legacy cursor `{legacy}`"
            );
        }
    }

    #[test]
    fn decode_cursor_rejects_malformed_input() {
        let non_utf8 = URL_SAFE_NO_PAD.encode([0xff, 0xfe, b'|', b'x']);
        let missing_separator = URL_SAFE_NO_PAD.encode("12345");
        let non_numeric_ledger = URL_SAFE_NO_PAD.encode("abc|evt");
        let empty_ledger = URL_SAFE_NO_PAD.encode("|evt");
        let float_ledger = URL_SAFE_NO_PAD.encode("1.5|evt");
        let padded_ledger = URL_SAFE_NO_PAD.encode(" 1|evt");
        let overflow_ledger = URL_SAFE_NO_PAD.encode("99999999999999999999|evt");
        // Padded URL-safe is neither unpadded URL-safe nor standard base64.
        let padded_url_safe = URL_SAFE.encode("1|>>?");

        let cases: &[(&str, &str)] = &[
            ("", "empty"),
            ("!!!!", "non-base64 characters"),
            ("a", "impossible base64 length"),
            ("MTIz fGFi", "embedded space"),
            (&non_utf8, "non-UTF-8 payload"),
            (&missing_separator, "missing separator"),
            (&non_numeric_ledger, "non-numeric ledger"),
            (&empty_ledger, "empty ledger"),
            (&float_ledger, "fractional ledger"),
            (&padded_ledger, "whitespace in ledger"),
            (&overflow_ledger, "ledger overflows i64"),
            (&padded_url_safe, "padded URL-safe alphabet"),
        ];
        for &(raw, why) in cases {
            assert_eq!(
                decode_cursor(Some(raw)),
                Err("invalid cursor"),
                "{why}: `{raw}` must be rejected, not treated as page one (#24)"
            );
        }
    }

    #[test]
    fn contract_cursor_shares_the_event_cursor_format() {
        let encoded = encode_contract_cursor(55, "CABC");
        assert_eq!(encoded, encode_cursor(55, "CABC"));
        assert_eq!(
            decode_contract_cursor(Some(&encoded)),
            Ok(Some((55, "CABC".to_string())))
        );
        assert_eq!(decode_contract_cursor(Some("!!")), Err("invalid cursor"));
    }

    // ---- Cursor implementations -----------------------------------------

    #[test]
    fn ledger_cursor_round_trips_and_rejects_garbage() {
        let cursor = LedgerCursor::new(77, "evt|77");
        assert_eq!(LedgerCursor::decode(&cursor.encode()), Ok(cursor));
        assert_eq!(LedgerCursor::decode(""), Err("invalid cursor"));
        assert_eq!(LedgerCursor::decode("!!"), Err("invalid cursor"));
    }

    #[test]
    fn id_cursor_round_trips_and_rejects_garbage() {
        for id in [0, 1, -1, i64::MAX, i64::MIN] {
            assert_eq!(IdCursor::decode(&IdCursor(id).encode()), Ok(IdCursor(id)));
        }
        let legacy = STANDARD.encode("12345678");
        assert_eq!(IdCursor::decode(&legacy), Ok(IdCursor(12_345_678)));
        assert_eq!(IdCursor::decode(""), Err("invalid cursor"));
        assert_eq!(
            IdCursor::decode(&URL_SAFE_NO_PAD.encode("12|x")),
            Err("invalid cursor")
        );
        assert_eq!(
            IdCursor::decode(&URL_SAFE_NO_PAD.encode("abc")),
            Err("invalid cursor")
        );
    }

    // ---- PageRequest ------------------------------------------------------

    fn ledger_page(
        limit: i64,
        offset: i64,
        after: Option<&str>,
    ) -> Result<PageRequest<LedgerCursor>, ApiError> {
        PageRequest::parse(limit, 100, offset, after)
    }

    fn id_page(limit: i64, offset: i64) -> PageRequest<IdCursor> {
        PageRequest::parse(limit, 100, offset, None).unwrap()
    }

    fn header<'a>(response: &'a Response, name: &str) -> Option<&'a str> {
        response.headers().get(name).and_then(|v| v.to_str().ok())
    }

    #[test]
    fn page_request_clamps_limit() {
        for (limit, expected) in [
            (-5, 1),
            (0, 1),
            (1, 1),
            (50, 50),
            (100, 100),
            (101, 100),
            (i64::MAX, 100),
        ] {
            let page = ledger_page(limit, 0, None).unwrap();
            assert_eq!(page.limit, expected, "limit={limit}");
            assert_eq!(page.fetch_limit(), expected + 1);
        }
    }

    #[test]
    fn page_request_offset_handling() {
        let page = ledger_page(10, -3, None).unwrap();
        assert_eq!(page.offset, 0, "negative offsets are treated as 0");
        assert!(!page.uses_offset());

        let page = ledger_page(10, 0, None).unwrap();
        assert!(!page.uses_offset(), "offset=0 is not offset pagination");

        let page = ledger_page(10, 20, None).unwrap();
        assert_eq!(page.offset, 20);
        assert!(page.uses_offset());

        let page = ledger_page(10, MAX_OFFSET, None).unwrap();
        assert_eq!(page.offset, MAX_OFFSET, "the cap itself is still served");
    }

    #[test]
    fn page_request_rejects_offset_above_cap() {
        for offset in [MAX_OFFSET + 1, i64::MAX] {
            let err = ledger_page(10, offset, None).unwrap_err();
            assert_bad_request(err, "offset pagination is limited");

            let response = ledger_page(10, offset, None).unwrap_err().into_response();
            assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        }
    }

    #[test]
    fn page_request_cursor_overrides_offset() {
        let after = encode_cursor(9, "evt");
        let page = ledger_page(10, MAX_OFFSET * 10, Some(&after)).unwrap();
        assert_eq!(page.offset, 0, "offset is ignored once a cursor is given");
        assert_eq!(page.after, Some(LedgerCursor::new(9, "evt")));
        assert!(!page.uses_offset());
    }

    #[test]
    fn page_request_rejects_malformed_cursor() {
        for raw in ["", "!!!", "a"] {
            let err = ledger_page(10, 0, Some(raw)).unwrap_err();
            assert_bad_request(err, "invalid cursor");
        }
        let err = PageRequest::<IdCursor>::parse(10, 100, 0, Some("!!!"));
        assert_bad_request(err.unwrap_err(), "invalid cursor");
    }

    #[test]
    fn finish_trims_sentinel_row_and_sets_cursor() {
        let out = id_page(2, 0).finish(vec![30_i64, 20, 10], |r| IdCursor(*r));
        assert_eq!(out.data, vec![30, 20]);
        assert!(out.has_more);
        assert_eq!(out.next_cursor, Some(IdCursor(20).encode()));
        assert!(!out.offset_deprecated);
    }

    #[test]
    fn finish_last_page_has_no_cursor() {
        let page = id_page(2, 0);
        for rows in [vec![], vec![1_i64], vec![2, 1]] {
            let len = rows.len();
            let out = page.finish(rows, |r| IdCursor(*r));
            assert_eq!(out.data.len(), len);
            assert!(!out.has_more);
            assert_eq!(out.next_cursor, None);
        }
    }

    #[test]
    fn finish_flags_offset_requests() {
        let out = id_page(2, 4).finish(vec![1_i64], |r| IdCursor(*r));
        assert!(out.offset_deprecated);
    }

    // ---- Page / respond ---------------------------------------------------

    #[tokio::test]
    async fn page_response_has_envelope_without_internal_flag() {
        let page = Page {
            data: vec![1, 2],
            has_more: true,
            next_cursor: Some("abc".to_string()),
            offset_deprecated: false,
        };
        let response = page.into_response();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(header(&response, "deprecation"), None);
        assert_eq!(header(&response, "warning"), None);
        let body = body_json(response).await;
        assert_eq!(
            body,
            serde_json::json!({ "data": [1, 2], "has_more": true, "next_cursor": "abc" })
        );
    }

    #[tokio::test]
    async fn empty_page_serializes_null_cursor() {
        let page: Page<i32> = Page {
            data: vec![],
            has_more: false,
            next_cursor: None,
            offset_deprecated: false,
        };
        let body = body_json(page.into_response()).await;
        assert_eq!(
            body,
            serde_json::json!({ "data": [], "has_more": false, "next_cursor": null })
        );
    }

    #[test]
    fn offset_page_response_carries_deprecation_headers() {
        let page = id_page(10, 5).finish(vec![1_i64], |r| IdCursor(*r));
        let response = page.into_response();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(header(&response, "deprecation"), Some("true"));
        let warning = header(&response, "warning").expect("Warning header");
        assert!(warning.starts_with("299 "), "warning `{warning}`");
        assert!(warning.contains("after"), "warning `{warning}`");
    }

    #[test]
    fn respond_adds_headers_only_when_deprecated() {
        let plain = respond(serde_json::json!({ "x": 1 }), false);
        assert_eq!(header(&plain, "deprecation"), None);
        assert_eq!(header(&plain, "warning"), None);

        let deprecated = respond(serde_json::json!({ "x": 1 }), true);
        assert_eq!(header(&deprecated, "deprecation"), Some("true"));
        assert!(header(&deprecated, "warning").is_some());
    }

    #[test]
    fn deprecation_warning_is_a_valid_header_value() {
        assert!(HeaderValue::from_str(OFFSET_DEPRECATION_WARNING).is_ok());
    }

    // ---- properties ---------------------------------------------------------

    proptest! {
        #[test]
        fn prop_ledger_cursor_round_trips(ledger in any::<i64>(), id in any::<String>()) {
            let encoded = encode_cursor(ledger, &id);
            prop_assert_eq!(decode_cursor(Some(&encoded)), Ok(Some((ledger, id.clone()))));
            prop_assert_eq!(
                LedgerCursor::decode(&LedgerCursor::new(ledger, &id).encode()),
                Ok(LedgerCursor::new(ledger, &id))
            );
        }

        #[test]
        fn prop_id_cursor_round_trips(id in any::<i64>()) {
            prop_assert_eq!(IdCursor::decode(&IdCursor(id).encode()), Ok(IdCursor(id)));
        }

        #[test]
        fn prop_decode_never_panics(raw in any::<String>()) {
            let _ = decode_cursor(Some(&raw));
            let _ = IdCursor::decode(&raw);
        }
    }
}
