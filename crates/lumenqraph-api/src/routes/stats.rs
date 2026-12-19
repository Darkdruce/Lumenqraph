//! `GET /contracts/:contract_id/stats` — aggregated event statistics with time/ledger
//! bucketing and optional grouping by event_name.
//!
//! Returns pre-aggregated event counts bucketed by hour, day, or ledger range,
//! with optional grouping by event_name for multi-series visualization.

use axum::extract::{Query, State};
use axum::Json;
use serde::{Deserialize, Serialize};

use crate::error::{ApiError, ApiResult};
use crate::extract::ValidContractId;
use crate::state::AppState;

/// Maximum number of buckets that may be returned in a single response.
const MAX_BUCKETS: usize = 2_000;

#[derive(Deserialize)]
pub struct StatsQuery {
    /// Bucketing granularity: "hour", "day", or "ledger" (default: "day").
    #[serde(default = "default_bucket")]
    bucket: String,
    /// Resolution alias: "1m", "1h", "1d", "1w", "1M", "hour", "day" (preferred).
    resolution: Option<String>,
    /// Relative time window from now: e.g. "1h", "24h", "7d", "30d".
    window: Option<String>,
    /// Optional grouping: "event_name" to split counts by event type.
    group_by: Option<String>,
    /// Optional time range filter: minimum timestamp (RFC3339).
    from: Option<String>,
    /// Optional time range filter: maximum timestamp (RFC3339).
    to: Option<String>,
    /// Optional ledger range filter: minimum ledger (inclusive).
    from_ledger: Option<i64>,
    /// Optional ledger range filter: maximum ledger (inclusive).
    to_ledger: Option<i64>,
}

fn default_bucket() -> String {
    "day".to_string()
}

#[derive(Debug, PartialEq, Eq)]
enum Granularity {
    Trunc(&'static str),
    Ledger,
}

const INVALID_WINDOW_UNIT: &str =
    "Invalid window unit. Supported units: 'm' (minutes), 'h' (hours), 'd' (days), 'w' (weeks)";

fn parse_window(w: &str) -> Result<chrono::Duration, ApiError> {
    let w = w.trim();
    if w.is_empty() {
        return Err(ApiError::bad_request("Window parameter cannot be empty"));
    }
    // Split before the last character, not the last byte: a multi-byte final
    // character would make `split_at` panic on a non-boundary index (#573).
    let unit_start = w.char_indices().next_back().map_or(0, |(i, _)| i);
    let (num_str, unit) = w.split_at(unit_start);
    let num: i64 = num_str.parse().map_err(|_| {
        ApiError::bad_request("Invalid window format. Expected format like '7d', '24h', '30m'")
    })?;
    if num <= 0 {
        return Err(ApiError::bad_request("Window duration must be positive"));
    }
    // The fallible constructors: the panicking ones abort the request on a
    // window such as `9223372036854775807m`.
    let duration = match unit {
        "m" => chrono::Duration::try_minutes(num),
        "h" => chrono::Duration::try_hours(num),
        "d" => chrono::Duration::try_days(num),
        "w" => chrono::Duration::try_weeks(num),
        _ => return Err(ApiError::bad_request(INVALID_WINDOW_UNIT)),
    };
    duration.ok_or_else(|| ApiError::bad_request("Window duration is too large"))
}

/// Maps a truncation alias to its SQL unit. `1M` means month and `1m` means
/// minute, so `1M` is matched before the value is lowercased (#572).
fn parse_trunc_alias(value: &str) -> Option<&'static str> {
    if value == "1M" {
        return Some("month");
    }
    match value.to_ascii_lowercase().as_str() {
        "1m" | "minute" | "min" => Some("minute"),
        "1h" | "hour" => Some("hour"),
        "1d" | "day" => Some("day"),
        "1w" | "week" => Some("week"),
        "month" => Some("month"),
        _ => None,
    }
}

fn parse_granularity(resolution: Option<&str>, bucket: &str) -> Result<Granularity, ApiError> {
    let value = resolution.unwrap_or(bucket);
    if value.eq_ignore_ascii_case("ledger") {
        return Ok(Granularity::Ledger);
    }
    match parse_trunc_alias(value) {
        Some(trunc) => Ok(Granularity::Trunc(trunc)),
        None if resolution.is_some() => Err(ApiError::bad_request(
            "Invalid resolution parameter: must be '1m', '1h', '1d', '1w', '1M', 'minute', 'hour', 'day', 'week', 'month', or 'ledger'",
        )),
        None => Err(ApiError::bad_request(
            "Invalid bucket parameter: must be 'minute', 'hour', 'day', 'week', 'month', or 'ledger'",
        )),
    }
}

/// Validate a contract id before it is used in a query.
fn validate_contract_id(contract_id: &str) -> Result<(), ApiError> {
    let valid = !contract_id.is_empty()
        && contract_id.len() <= 128
        && contract_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == ':');
    if !valid {
        return Err(ApiError::bad_request(
            "Invalid contract_id: must be 1-128 characters of [A-Za-z0-9_-:]",
        ));
    }
    Ok(())
}

/// Number of buckets a truncation granularity would produce over a range.
fn trunc_bucket_count(
    trunc: &str,
    from: chrono::DateTime<chrono::Utc>,
    to: chrono::DateTime<chrono::Utc>,
) -> i64 {
    let secs = (to - from).num_seconds().max(0);
    let unit_secs = match trunc {
        "minute" => 60,
        "hour" => 3_600,
        "day" => 86_400,
        "week" => 604_800,
        "month" => 2_592_000,
        _ => 86_400,
    };
    secs / unit_secs + 1
}

#[derive(Serialize, Debug)]
pub struct StatsBucket {
    /// Bucket identifier: ISO8601 datetime (hour/day) or ledger number (ledger).
    pub bucket: String,
    /// Event count in this bucket (or total if grouped).
    pub count: i64,
    /// When group_by=event_name, contains event_name -> count mapping.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub breakdown: Option<std::collections::HashMap<String, i64>>,
}

#[derive(Serialize)]
pub struct StatsResponse {
    /// Aggregated event statistics.
    pub data: Vec<StatsBucket>,
    /// Total events across all buckets.
    pub total: i64,
}

pub async fn contract_stats(
    State(state): State<AppState>,
    ValidContractId(contract_id): ValidContractId,
    Query(q): Query<StatsQuery>,
) -> ApiResult<Json<StatsResponse>> {
    validate_contract_id(&contract_id)?;

    let granularity = parse_granularity(q.resolution.as_deref(), &q.bucket)?;

    // Validate group_by parameter
    if let Some(ref group_by) = q.group_by {
        if group_by != "event_name" {
            return Err(ApiError::bad_request(
                "Invalid group_by parameter: only 'event_name' is supported",
            ));
        }
    }

    // Parse and validate time range
    let mut from_datetime = if let Some(ref from) = q.from {
        Some(
            chrono::DateTime::parse_from_rfc3339(from)
                .map_err(|_| ApiError::bad_request("Invalid 'from' timestamp format (RFC3339)"))?
                .with_timezone(&chrono::Utc),
        )
    } else {
        None
    };

    let mut to_datetime = if let Some(ref to) = q.to {
        Some(
            chrono::DateTime::parse_from_rfc3339(to)
                .map_err(|_| ApiError::bad_request("Invalid 'to' timestamp format (RFC3339)"))?
                .with_timezone(&chrono::Utc),
        )
    } else {
        None
    };

    // If window is specified, compute relative time range
    if let Some(ref window) = q.window {
        let dur = parse_window(window)?;
        let to = to_datetime.unwrap_or_else(chrono::Utc::now);
        // `to - dur` panics when the result leaves chrono's date range.
        let from = to
            .checked_sub_signed(dur)
            .ok_or_else(|| ApiError::bad_request("Window duration is too large"))?;
        from_datetime = Some(from);
        to_datetime = Some(to);
    }

    // Validate time range consistency
    if let (Some(from), Some(to)) = (from_datetime, to_datetime) {
        if from > to {
            return Err(ApiError::bad_request("'from' must be before 'to'"));
        }
    }

    // Validate ledger range consistency
    if let (Some(from_ledger), Some(to_ledger)) = (q.from_ledger, q.to_ledger) {
        if from_ledger > to_ledger {
            return Err(ApiError::bad_request(
                "'from_ledger' must be <= 'to_ledger'",
            ));
        }
    }

    // Apply default ranges so unbounded history scans are not possible, and
    // enforce the MAX_BUCKETS cap before running any aggregation query.
    let mut from_ledger = q.from_ledger;
    let mut to_ledger = q.to_ledger;
    match granularity {
        Granularity::Trunc(trunc) => {
            let now = chrono::Utc::now();
            let default_from = match trunc {
                "hour" => now - chrono::Duration::days(7),
                "day" => now - chrono::Duration::days(90),
                _ => now - chrono::Duration::days(90),
            };
            let from = from_datetime.unwrap_or(default_from);
            let to = to_datetime.unwrap_or(now);
            from_datetime = Some(from);
            to_datetime = Some(to);
            if trunc_bucket_count(trunc, from, to) > MAX_BUCKETS as i64 {
                return Err(ApiError::bad_request(format!(
                    "Requested range exceeds the maximum of {} buckets; narrow the 'from'/'to' range or use a coarser bucket",
                    MAX_BUCKETS
                )));
            }
        }
        Granularity::Ledger => {
            let to = to_ledger.unwrap_or(i64::MAX);
            let from = from_ledger.unwrap_or_else(|| {
                if to == i64::MAX {
                    // No explicit upper bound: default to the last 10,000 ledgers.
                    // The query clamps this against the contract's max ledger.
                    0
                } else {
                    to.saturating_sub(10_000)
                }
            });
            if to != i64::MAX && to.saturating_sub(from) > MAX_BUCKETS as i64 {
                return Err(ApiError::bad_request(format!(
                    "Requested ledger range exceeds the maximum of {} buckets; narrow the 'from_ledger'/'to_ledger' range",
                    MAX_BUCKETS
                )));
            }
            from_ledger = Some(from);
            to_ledger = if to == i64::MAX { None } else { Some(to) };
        }
    }

    // Build and execute aggregation query
    let buckets = match granularity {
        Granularity::Trunc(trunc) => {
            if let Some(ref group_by) = q.group_by {
                if group_by == "event_name" {
                    query_stats_by_trunc_grouped(
                        &state,
                        &contract_id,
                        trunc,
                        from_datetime,
                        to_datetime,
                    )
                    .await?
                } else {
                    query_stats_by_trunc(&state, &contract_id, trunc, from_datetime, to_datetime)
                        .await?
                }
            } else {
                query_stats_by_trunc(&state, &contract_id, trunc, from_datetime, to_datetime)
                    .await?
            }
        }
        Granularity::Ledger => {
            if let Some(ref group_by) = q.group_by {
                if group_by == "event_name" {
                    query_stats_by_ledger_grouped(&state, &contract_id, from_ledger, to_ledger)
                        .await?
                } else {
                    query_stats_by_ledger(&state, &contract_id, from_ledger, to_ledger).await?
                }
            } else {
                query_stats_by_ledger(&state, &contract_id, from_ledger, to_ledger).await?
            }
        }
    };

    let total: i64 = buckets.iter().map(|b| b.count).sum();

    Ok(Json(StatsResponse {
        data: buckets,
        total,
    }))
}

async fn query_stats_by_trunc(
    state: &AppState,
    contract_id: &str,
    trunc: &str,
    from: Option<chrono::DateTime<chrono::Utc>>,
    to: Option<chrono::DateTime<chrono::Utc>>,
) -> ApiResult<Vec<StatsBucket>> {
    let sql = format!(
        "SELECT date_trunc('{trunc}', ledger_closed_at)::text as bucket, COUNT(*) as count
         FROM events
         WHERE contract_id = $1
           AND ($2::timestamptz IS NULL OR ledger_closed_at >= $2)
           AND ($3::timestamptz IS NULL OR ledger_closed_at <= $3)
         GROUP BY date_trunc('{trunc}', ledger_closed_at)
         ORDER BY date_trunc('{trunc}', ledger_closed_at) DESC"
    );
    let rows: Vec<(String, i64)> = sqlx::query_as(&sql)
        .bind(contract_id)
        .bind(from)
        .bind(to)
        .fetch_all(&state.pool)
        .await?;

    Ok(rows
        .into_iter()
        .map(|(bucket, count)| StatsBucket {
            bucket,
            count,
            breakdown: None,
        })
        .collect())
}

async fn query_stats_by_trunc_grouped(
    state: &AppState,
    contract_id: &str,
    trunc: &str,
    from: Option<chrono::DateTime<chrono::Utc>>,
    to: Option<chrono::DateTime<chrono::Utc>>,
) -> ApiResult<Vec<StatsBucket>> {
    let sql = format!(
        "SELECT date_trunc('{trunc}', ledger_closed_at)::text as bucket, event_name, COUNT(*) as count
         FROM events
         WHERE contract_id = $1
           AND ($2::timestamptz IS NULL OR ledger_closed_at >= $2)
           AND ($3::timestamptz IS NULL OR ledger_closed_at <= $3)
         GROUP BY date_trunc('{trunc}', ledger_closed_at), event_name
         ORDER BY date_trunc('{trunc}', ledger_closed_at) DESC, event_name"
    );
    let rows: Vec<(String, Option<String>, i64)> = sqlx::query_as(&sql)
        .bind(contract_id)
        .bind(from)
        .bind(to)
        .fetch_all(&state.pool)
        .await?;

    // Ordered so the response is newest-first like the ungrouped query: the
    // bucket strings share one timestamp format, so they sort chronologically.
    let mut result: std::collections::BTreeMap<
        String,
        (i64, std::collections::HashMap<String, i64>),
    > = std::collections::BTreeMap::new();

    for (bucket, event_name, count) in rows {
        let entry = result
            .entry(bucket)
            .or_insert((0, std::collections::HashMap::new()));
        entry.0 += count;
        if let Some(name) = event_name {
            *entry.1.entry(name).or_insert(0) += count;
        }
    }

    Ok(result
        .into_iter()
        .rev()
        .map(|(bucket, (total, breakdown))| StatsBucket {
            bucket,
            count: total,
            breakdown: if breakdown.is_empty() {
                None
            } else {
                Some(breakdown)
            },
        })
        .collect())
}

async fn query_stats_by_ledger(
    state: &AppState,
    contract_id: &str,
    from_ledger: Option<i64>,
    to_ledger: Option<i64>,
) -> ApiResult<Vec<StatsBucket>> {
    let rows: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT ledger, COUNT(*) as count
         FROM events
         WHERE contract_id = $1
           AND ($2::bigint IS NULL OR ledger >= $2)
           AND ($3::bigint IS NULL OR ledger <= $3)
         GROUP BY ledger
         ORDER BY ledger DESC",
    )
    .bind(contract_id)
    .bind(from_ledger)
    .bind(to_ledger)
    .fetch_all(&state.pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|(ledger, count)| StatsBucket {
            bucket: ledger.to_string(),
            count,
            breakdown: None,
        })
        .collect())
}

async fn query_stats_by_ledger_grouped(
    state: &AppState,
    contract_id: &str,
    from_ledger: Option<i64>,
    to_ledger: Option<i64>,
) -> ApiResult<Vec<StatsBucket>> {
    let rows: Vec<(i64, Option<String>, i64)> = sqlx::query_as(
        "SELECT ledger, event_name, COUNT(*) as count
         FROM events
         WHERE contract_id = $1
           AND ($2::bigint IS NULL OR ledger >= $2)
           AND ($3::bigint IS NULL OR ledger <= $3)
         GROUP BY ledger, event_name
         ORDER BY ledger DESC, event_name",
    )
    .bind(contract_id)
    .bind(from_ledger)
    .bind(to_ledger)
    .fetch_all(&state.pool)
    .await?;

    // Keyed by the numeric ledger so the response is newest-first like the
    // ungrouped query (sorting the strings would put "9" after "10").
    let mut result: std::collections::BTreeMap<
        i64,
        (i64, std::collections::HashMap<String, i64>),
    > = std::collections::BTreeMap::new();

    for (ledger, event_name, count) in rows {
        let entry = result
            .entry(ledger)
            .or_insert((0, std::collections::HashMap::new()));
        entry.0 += count;
        if let Some(name) = event_name {
            *entry.1.entry(name).or_insert(0) += count;
        }
    }

    Ok(result
        .into_iter()
        .rev()
        .map(|(ledger, (total, breakdown))| StatsBucket {
            bucket: ledger.to_string(),
            count: total,
            breakdown: if breakdown.is_empty() {
                None
            } else {
                Some(breakdown)
            },
        })
        .collect())
}

#[cfg(test)]
mod tests {
    //! Parser and validation tests run anywhere. The `#[ignore]`d aggregation
    //! tests need a migrated throwaway database:
    //!
    //!   TEST_DATABASE_URL=postgres://… cargo test -p lumenqraph-api -- --ignored

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use axum::routing::get;
    use axum::Router;
    use chrono::{Duration, TimeZone, Utc};
    use proptest::prelude::*;
    use serde_json::{json, Value};
    use sqlx::postgres::PgPoolOptions;
    use tower::ServiceExt;

    use super::*;
    use crate::error::ErrorCode;
    use crate::routes::test_support::Fixture;
    use crate::state::test_state;

    const CONTRACT: &str = "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAABSC4";

    /// The message of a 400 `bad_request`, asserting that is what `err` is.
    fn message(err: ApiError) -> String {
        match err {
            ApiError::Status(status, code, msg) => {
                assert_eq!(status, StatusCode::BAD_REQUEST);
                assert_eq!(code, ErrorCode::BadRequest);
                msg
            }
            other => panic!("expected a 400 bad_request, got {other:?}"),
        }
    }

    fn window_err(window: &str) -> String {
        message(parse_window(window).unwrap_err())
    }

    // ---- parse_window -------------------------------------------------------

    #[test]
    fn parse_window_accepts_every_unit() {
        let cases = [
            ("30m", Duration::minutes(30)),
            ("1m", Duration::minutes(1)),
            ("24h", Duration::hours(24)),
            ("7d", Duration::days(7)),
            ("2w", Duration::weeks(2)),
            (" 7d ", Duration::days(7)),
            ("+5d", Duration::days(5)),
            ("1000000w", Duration::weeks(1_000_000)),
        ];
        for (input, expected) in cases {
            assert_eq!(parse_window(input).unwrap(), expected, "`{input}`");
        }
    }

    #[test]
    fn parse_window_rejects_bad_input() {
        let cases = [
            ("", "cannot be empty"),
            ("   ", "cannot be empty"),
            ("0d", "must be positive"),
            ("-0m", "must be positive"),
            ("-1h", "must be positive"),
            ("d", "Invalid window format"),
            ("7", "Invalid window format"),
            ("7.5d", "Invalid window format"),
            ("7 d", "Invalid window format"),
            ("7dd", "Invalid window format"),
            ("sevend", "Invalid window format"),
            ("99999999999999999999d", "Invalid window format"),
            ("7D", "Invalid window unit"),
            ("7s", "Invalid window unit"),
            ("7y", "Invalid window unit"),
            // Months are a bucket resolution, not a window unit.
            ("1M", "Invalid window unit"),
        ];
        for (input, needle) in cases {
            let msg = window_err(input);
            assert!(msg.contains(needle), "`{input}` gave `{msg}`");
        }
    }

    #[test]
    fn parse_window_rejects_overflowing_durations_without_panicking() {
        for input in [
            "9223372036854775807m",
            "9223372036854775807h",
            "9223372036854775807d",
            "9223372036854775807w",
            "1000000000000000w",
        ] {
            assert!(window_err(input).contains("too large"), "`{input}`");
        }
    }

    #[test]
    fn parse_window_multibyte_last_char_is_an_error_not_a_panic() {
        // Regression test for #573: splitting at the last byte rather than the
        // last character panicked on a multi-byte final character.
        for input in ["7д", "7é", "1🙂", "д", "🙂🙂", "7\u{301}"] {
            assert!(window_err(input).contains("Invalid window"), "`{input}`");
        }
    }

    // ---- parse_trunc_alias / parse_granularity --------------------------------

    #[test]
    fn parse_trunc_alias_distinguishes_month_from_minute() {
        // Regression test for #572: `1M` was lowercased and read as minutes.
        assert_eq!(parse_trunc_alias("1M"), Some("month"));
        assert_eq!(parse_trunc_alias("1m"), Some("minute"));
    }

    #[test]
    fn parse_trunc_alias_table() {
        let cases = [
            ("1m", Some("minute")),
            ("minute", Some("minute")),
            ("min", Some("minute")),
            ("MINUTE", Some("minute")),
            ("1h", Some("hour")),
            ("1H", Some("hour")),
            ("hour", Some("hour")),
            ("Hour", Some("hour")),
            ("1d", Some("day")),
            ("1D", Some("day")),
            ("day", Some("day")),
            ("1w", Some("week")),
            ("1W", Some("week")),
            ("week", Some("week")),
            ("1M", Some("month")),
            ("month", Some("month")),
            ("MONTH", Some("month")),
            ("", None),
            ("ledger", None),
            ("2h", None),
            ("1y", None),
            ("1mo", None),
            (" 1h", None),
            ("hours", None),
        ];
        for (input, expected) in cases {
            assert_eq!(parse_trunc_alias(input), expected, "alias `{input}`");
        }
    }

    #[test]
    fn parse_granularity_prefers_resolution_over_bucket() {
        use Granularity::{Ledger, Trunc};

        let cases = [
            (None, "day", Trunc("day")),
            (None, "hour", Trunc("hour")),
            (None, "1M", Trunc("month")),
            (None, "ledger", Ledger),
            (None, "LEDGER", Ledger),
            (Some("1h"), "day", Trunc("hour")),
            (Some("1M"), "day", Trunc("month")),
            (Some("1m"), "day", Trunc("minute")),
            (Some("ledger"), "day", Ledger),
            (Some("Ledger"), "hour", Ledger),
            (Some("day"), "ledger", Trunc("day")),
            (Some("week"), "not-a-bucket", Trunc("week")),
        ];
        for (resolution, bucket, expected) in cases {
            let parsed = parse_granularity(resolution, bucket).unwrap();
            assert_eq!(parsed, expected, "{resolution:?} / {bucket}");
        }
    }

    #[test]
    fn parse_granularity_error_names_the_offending_parameter() {
        for bucket in ["", "year", "1y", "ledgers"] {
            let msg = message(parse_granularity(None, bucket).unwrap_err());
            assert!(msg.contains("Invalid bucket"), "{bucket}: {msg}");
        }
        // A bad resolution is reported even when the bucket is valid.
        for resolution in ["", "1y", "2h", "ledgers"] {
            let msg = message(parse_granularity(Some(resolution), "day").unwrap_err());
            assert!(msg.contains("Invalid resolution"), "{resolution}: {msg}");
        }
    }

    // ---- validate_contract_id / trunc_bucket_count ------------------------

    #[test]
    fn validate_contract_id_bounds() {
        assert!(validate_contract_id("CABC_1-2:3").is_ok());
        assert!(validate_contract_id(&"C".repeat(128)).is_ok());
        assert!(validate_contract_id("").is_err());
        assert!(validate_contract_id(&"C".repeat(129)).is_err());
        assert!(validate_contract_id("C'; DROP TABLE events; --").is_err());
        assert!(validate_contract_id("Cé").is_err());
    }

    fn buckets(trunc: &str, span: Duration) -> i64 {
        let from = Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap();
        trunc_bucket_count(trunc, from, from + span)
    }

    #[test]
    fn trunc_bucket_count_includes_both_ends() {
        assert_eq!(buckets("hour", Duration::zero()), 1);
        assert_eq!(buckets("hour", Duration::days(7)), 169);
        assert_eq!(buckets("hour", Duration::hours(1999)), MAX_BUCKETS as i64);
        assert_eq!(buckets("day", Duration::days(90)), 91);
        assert_eq!(buckets("minute", Duration::hours(1)), 61);
        assert_eq!(buckets("week", Duration::weeks(4)), 5);
        assert_eq!(buckets("month", Duration::days(60)), 3);
        // Unknown units fall back to days.
        assert_eq!(buckets("decade", Duration::days(2)), 3);
        // A reversed range is one bucket rather than a negative count.
        assert_eq!(buckets("day", Duration::days(-3)), 1);
    }

    // ---- handler validation (no database) ---------------------------------

    /// `GET uri` against a pool that never connects. Every request here must
    /// be rejected during validation, before any query runs.
    async fn offline_request(uri: &str) -> (StatusCode, Value) {
        let pool = PgPoolOptions::new()
            .acquire_timeout(std::time::Duration::from_millis(200))
            .connect_lazy("postgres://unused@127.0.0.1:1/unused")
            .unwrap();
        let app = Router::new()
            .route("/contracts/:contract_id/stats", get(contract_stats))
            .with_state(test_state(pool));
        let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
        let response = app.oneshot(request).await.unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), 1 << 20)
            .await
            .unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    #[tokio::test]
    async fn stats_rejects_invalid_parameters_before_querying() {
        let cases = [
            ("bucket=year", "Invalid bucket"),
            ("resolution=1y", "Invalid resolution"),
            ("resolution=1y&bucket=day", "Invalid resolution"),
            ("group_by=event_type", "group_by"),
            ("from=yesterday", "'from' timestamp"),
            ("to=2026-13-01T00:00:00Z", "'to' timestamp"),
            ("from=2026-02-01T00:00:00Z&to=2026-01-01T00:00:00Z", "'from' must be"),
            ("bucket=ledger&from_ledger=10&to_ledger=5", "'from_ledger' must be"),
            ("window=", "cannot be empty"),
            ("window=0d", "must be positive"),
            ("window=7x", "Invalid window unit"),
            ("window=%D0%B4", "Invalid window"),
            ("window=7%D0%B4", "Invalid window"),
            ("window=9223372036854775807m", "too large"),
            ("window=100000000w", "too large"),
            ("from=2020-01-01T00:00:00Z&to=2026-01-01T00:00:00Z", "2000 buckets"),
            ("bucket=hour&window=2000h", "2000 buckets"),
            ("bucket=minute", "2000 buckets"),
            ("bucket=ledger&from_ledger=0&to_ledger=2001", "2000 buckets"),
        ];
        for (query, needle) in cases {
            let uri = format!("/contracts/{CONTRACT}/stats?{query}");
            let (status, body) = offline_request(&uri).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "`{query}`: {body}");
            assert_eq!(body["code"], "bad_request", "`{query}`");
            let error = body["error"].as_str().unwrap_or_default();
            assert!(error.contains(needle), "`{query}`: {error}");
        }
    }

    #[tokio::test]
    async fn stats_rejects_invalid_contract_id() {
        let (status, body) = offline_request("/contracts/not-a-contract/stats").await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(body["code"], "invalid_contract_id");
    }

    // ---- aggregation (database) ---------------------------------------------

    /// `(bucket, count)` of every bucket in a stats response, in order.
    fn bucket_counts(body: &Value) -> Vec<(&str, i64)> {
        body["data"]
            .as_array()
            .expect("`data` array")
            .iter()
            .map(|b| (b["bucket"].as_str().unwrap(), b["count"].as_i64().unwrap()))
            .collect()
    }

    #[tokio::test]
    #[ignore]
    async fn stats_month_and_week_buckets_across_a_month_boundary() {
        let fx = Fixture::new("stats", 0xb0, contract_stats).await;
        // Saturday 31 January and Sunday 1 February 2026 share an ISO week.
        let jan_31 = Utc.with_ymd_and_hms(2026, 1, 31, 23, 59, 59).unwrap();
        let feb_1 = Utc.with_ymd_and_hms(2026, 2, 1, 0, 0, 0).unwrap();
        let feb_4 = feb_1 + Duration::days(3);
        fx.insert_event_at(1, 500, jan_31, "transfer").await;
        fx.insert_event_at(2, 501, feb_1, "transfer").await;
        fx.insert_event_at(3, 502, feb_4, "mint").await;
        let range = "from=2026-01-01T00:00:00Z&to=2026-03-01T00:00:00Z";

        let body = fx.get_ok(&format!("resolution=1M&{range}")).await.body;
        assert_eq!(
            body,
            json!({
                "data": [
                    { "bucket": "2026-02-01 00:00:00+00", "count": 2 },
                    { "bucket": "2026-01-01 00:00:00+00", "count": 1 }
                ],
                "total": 3
            })
        );

        let body = fx.get_ok(&format!("bucket=month&{range}")).await.body;
        assert_eq!(body["total"], 3);
        assert_eq!(body["data"].as_array().unwrap().len(), 2);

        let body = fx.get_ok(&format!("resolution=1w&{range}")).await.body;
        assert_eq!(
            bucket_counts(&body),
            [
                ("2026-02-02 00:00:00+00", 1),
                ("2026-01-26 00:00:00+00", 2),
            ]
        );

        let body = fx.get_ok(&format!("bucket=day&{range}")).await.body;
        assert_eq!(
            bucket_counts(&body),
            [
                ("2026-02-04 00:00:00+00", 1),
                ("2026-02-01 00:00:00+00", 1),
                ("2026-01-31 00:00:00+00", 1),
            ]
        );

        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn stats_group_by_event_name_breaks_down_each_bucket() {
        let fx = Fixture::new("stats", 0xb1, contract_stats).await;
        let day_1 = Utc.with_ymd_and_hms(2026, 3, 10, 8, 0, 0).unwrap();
        let day_2 = day_1 + Duration::days(1);
        fx.insert_event_at(1, 99, day_1, "transfer").await;
        fx.insert_event_at(2, 100, day_1, "transfer").await;
        fx.insert_event_at(3, 100, day_1, "mint").await;
        fx.insert_event_at(4, 101, day_2, "burn").await;

        let by_day = "group_by=event_name&from=2026-03-01T00:00:00Z&to=2026-03-31T00:00:00Z";
        let body = fx.get_ok(by_day).await.body;
        assert_eq!(
            body,
            json!({
                "data": [
                    {
                        "bucket": "2026-03-11 00:00:00+00",
                        "count": 1,
                        "breakdown": { "burn": 1 }
                    },
                    {
                        "bucket": "2026-03-10 00:00:00+00",
                        "count": 3,
                        "breakdown": { "mint": 1, "transfer": 2 }
                    }
                ],
                "total": 4
            })
        );

        // Ledger buckets are ordered numerically: 101, 100, 99 (not "99" first).
        let by_ledger = "bucket=ledger&group_by=event_name&from_ledger=99&to_ledger=101";
        let body = fx.get_ok(by_ledger).await.body;
        assert_eq!(bucket_counts(&body), [("101", 1), ("100", 2), ("99", 1)]);
        let breakdown = &body["data"][1]["breakdown"];
        assert_eq!(*breakdown, json!({ "mint": 1, "transfer": 1 }));
        assert_eq!(body["total"], 4);

        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn stats_ledger_buckets_honour_the_ledger_range() {
        let fx = Fixture::new("stats", 0xb2, contract_stats).await;
        let at = Utc.with_ymd_and_hms(2026, 4, 1, 0, 0, 0).unwrap();
        for (n, ledger) in [(1, 700), (2, 700), (3, 701), (4, 705), (5, 710)] {
            fx.insert_event_at(n, ledger, at, "transfer").await;
        }

        let body = fx.get_ok("bucket=ledger").await.body;
        assert_eq!(
            bucket_counts(&body),
            [("710", 1), ("705", 1), ("701", 1), ("700", 2)]
        );
        assert_eq!(body["total"], 5);

        let range = "bucket=ledger&from_ledger=701&to_ledger=705";
        let body = fx.get_ok(range).await.body;
        assert_eq!(bucket_counts(&body), [("705", 1), ("701", 1)]);

        let single = "resolution=ledger&from_ledger=700&to_ledger=700";
        let body = fx.get_ok(single).await.body;
        assert_eq!(bucket_counts(&body), [("700", 2)]);

        // A span of exactly 2,000 ledgers is still within the cap.
        let at_cap = "bucket=ledger&from_ledger=0&to_ledger=2000";
        let body = fx.get_ok(at_cap).await.body;
        assert_eq!(body["total"], 5);

        let body = fx.get_ok("bucket=ledger&from_ledger=800").await.body;
        assert_eq!(body, json!({ "data": [], "total": 0 }));

        fx.reset().await;
    }

    #[tokio::test]
    #[ignore]
    async fn stats_bucket_cap_boundary_and_relative_window() {
        let fx = Fixture::new("stats", 0xb3, contract_stats).await;
        let start = Utc.with_ymd_and_hms(2026, 5, 1, 0, 0, 0).unwrap();
        let last = start + Duration::hours(1999);
        fx.insert_event_at(1, 800, start, "transfer").await;
        fx.insert_event_at(2, 801, last, "transfer").await;

        // 2,000 hourly buckets, counting both ends, is exactly the cap.
        let at_cap = "bucket=hour&from=2026-05-01T00:00:00Z&to=2026-07-23T07:00:00Z";
        let body = fx.get_ok(at_cap).await.body;
        assert_eq!(body["total"], 2);
        assert_eq!(body["data"].as_array().unwrap().len(), 2);

        let over_cap = "bucket=hour&from=2026-05-01T00:00:00Z&to=2026-07-23T08:00:00Z";
        let reply = fx.get(over_cap).await;
        assert_eq!(reply.status, StatusCode::BAD_REQUEST);
        assert_eq!(reply.code(), Some("bad_request"));

        // `window` counts back from `to` when both are given.
        let window = "bucket=hour&window=1h&to=2026-07-23T07:00:00Z";
        let body = fx.get_ok(window).await.body;
        assert_eq!(bucket_counts(&body), [("2026-07-23 07:00:00+00", 1)]);

        fx.reset().await;
    }

    // ---- properties ---------------------------------------------------------

    proptest! {
        #[test]
        fn prop_parse_window_never_panics(raw in any::<String>()) {
            let _ = parse_window(&raw);
        }

        #[test]
        fn prop_parse_window_numeric_inputs_never_panic(
            num in any::<i64>(),
            unit in "[mhdwMsy]",
        ) {
            let _ = parse_window(&format!("{num}{unit}"));
        }

        #[test]
        fn prop_granularity_parsers_never_panic(raw in any::<String>()) {
            let _ = parse_trunc_alias(&raw);
            let _ = parse_granularity(Some(&raw), "day");
            let _ = parse_granularity(None, &raw);
        }
    }
}
