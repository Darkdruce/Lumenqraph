# Lumenqraph Monitoring

This directory contains Prometheus alert rules and Grafana dashboards for monitoring Lumenqraph deployments.

## Files

- **`prometheus_alerts.yml`** - Prometheus alert rules for indexer health, error rates, and lag
- **`grafana_dashboard.json`** - Grafana dashboard visualizing key metrics

## Quick Start

### Using Docker Compose

Add to your `docker-compose.yml`:

```yaml
prometheus:
  image: prom/prometheus:latest
  ports:
    - "9090:9090"
  volumes:
    - ./monitoring/prometheus.yml:/etc/prometheus/prometheus.yml
    - ./monitoring/prometheus_alerts.yml:/etc/prometheus/prometheus_alerts.yml
  command:
    - '--config.file=/etc/prometheus/prometheus.yml'
    - '--storage.tsdb.path=/prometheus'

grafana:
  image: grafana/grafana:latest
  ports:
    - "3000:3000"
  environment:
    - GF_SECURITY_ADMIN_PASSWORD=admin
  volumes:
    - grafana_data:/var/lib/grafana
  depends_on:
    - prometheus

volumes:
  grafana_data:
```

### Prometheus Configuration

`monitoring/prometheus.yml` already scrapes all three services (API, indexer and webhooks) plus Prometheus itself, using docker-compose service names. Use it as-is with the compose snippet above, or adapt the targets for bare metal:

| Job | Default target | Service setting |
|-----|----------------|-----------------|
| `lumenqraph-api` | `api:8080` | `API_BIND_ADDR` |
| `lumenqraph-indexer` | `indexer:9090` | `INDEXER_HTTP_BIND_ADDR` (must be `0.0.0.0:9090` inside compose) |
| `lumenqraph-webhooks` | `webhooks:9091` | `WEBHOOKS_METRICS_BIND_ADDR` (must be `0.0.0.0:9091` inside compose) |

The indexer and webhooks default to `127.0.0.1`, which is unreachable from another container. `docker-compose.full.yml` sets both to `0.0.0.0` on the private compose network without publishing the ports. If the indexer sets `METRICS_BEARER_TOKEN`, uncomment the `authorization` block in the indexer job.

To send alerts to Alertmanager, set the `alerting.alertmanagers` targets in `prometheus.yml` (the file has a commented example).

### Importing the Grafana Dashboard

1. **Open Grafana** (default: `http://localhost:3000`, admin/admin)
2. **Add Prometheus data source**:
   - Click "Configuration" → "Data Sources" → "Add data source"
   - Select "Prometheus"
   - URL: `http://prometheus:9090`
   - Click "Save & Test"

3. **Import dashboard**:
   - Click "+" (Create) → "Import"
   - Upload `grafana_dashboard.json` or paste the JSON directly
   - Select the Prometheus data source
   - Click "Import"

## Metrics Overview

### Indexer Metrics

- **`lumenqraph_indexer_lag_ledgers`** - Ledgers behind chain tip (lower is better)
- **`lumenqraph_indexer_last_processed_ledger`** - Most recent ledger processed
- **`lumenqraph_indexer_chain_tip_ledger`** - Latest ledger on chain
- **`lumenqraph_indexer_events_ingested_total`** - Events ingested by the indexer process (cumulative). The API also exposes `lumenqraph_indexer_events_ingested_total`, derived from the database.
- **`lumenqraph_indexer_errors_total`** - Total indexer poll-cycle errors (cumulative)
- **`lumenqraph_indexer_transfer_projection_skipped_total`** - Cumulative count of
  transfer-like events skipped by the SEP-41 projection gate (#600). A
  non-zero, rising value means events are being dropped before projection;
  investigate the gate's classification rules.
- **`lumenqraph_indexer_webhook_deliveries_dropped_by_retention_total`** - Cumulative
  count of `webhook_deliveries` rows dropped by the retention job (#601). A
  rising value means deliveries are being lost to retention before they are
  dispatched; consider raising the retention window or draining the backlog.

Both counters are exported on the indexer `/metrics` endpoint and have
dedicated Grafana dashboard panels.

### API Metrics

- **`lumenqraph_api_requests_total`** - Total HTTP requests served (cumulative)

### Data Metrics

- **`lumenqraph_api_events_stored`** - Total events stored in database

### Webhook Metrics

Exposed by the `lumenqraph-webhooks` service on its own `/metrics` endpoint
(default `127.0.0.1:9091`, `WEBHOOKS_METRICS_BIND_ADDR`; use `0.0.0.0:9091` when Prometheus scrapes from another container):

- **`lumenqraph_webhooks_pending_deliveries`** - Deliveries in the `pending`
  state (queue depth), refreshed once per dispatcher tick. A sustained rise
  means the dispatcher is falling behind a slow or unresponsive subscriber.
- **`lumenqraph_webhooks_oldest_pending_age_seconds`** - Age of the oldest
  pending delivery.
- **`lumenqraph_webhooks_delivered_deliveries`** / **`lumenqraph_webhooks_failed_deliveries`**
  - Retained delivery outcomes. Retention can reduce these gauges.

## Metric inventory

| Metric | Type | Unit | Owner |
| --- | --- | --- | --- |
| `lumenqraph_api_audit_dropped_total` | counter | count | API |
| `lumenqraph_api_call_cache_evictions_total` | counter | count | API |
| `lumenqraph_api_call_cache_hits_total` | counter | count | API |
| `lumenqraph_api_call_cache_misses_total` | counter | count | API |
| `lumenqraph_api_call_cache_size` | gauge | count | API |
| `lumenqraph_api_events_stored` | gauge | count | API |
| `lumenqraph_api_http_request_duration_ms` | histogram | milliseconds | API |
| `lumenqraph_api_rate_limit_backend_errors_total` | counter | count | API |
| `lumenqraph_api_requests_total` | counter | count | API |
| `lumenqraph_api_sse_active_streams` | gauge | count | API |
| `lumenqraph_api_sse_broadcast_lagged_total` | counter | count | API |
| `lumenqraph_api_sse_broadcast_receivers` | gauge | count | API |
| `lumenqraph_api_sse_listener_up` | gauge | boolean (0 or 1) | API |
| `lumenqraph_db_pool_acquire_duration_seconds` | histogram | seconds | All |
| `lumenqraph_db_pool_acquire_timeouts_total` | counter | count | All |
| `lumenqraph_db_pool_connections` | gauge | count | All |
| `lumenqraph_indexer_chain_tip_ledger` | gauge | ledgers | Indexer |
| `lumenqraph_indexer_consecutive_errors` | gauge | count | Indexer |
| `lumenqraph_indexer_enrichment_rate` | gauge | fraction (0–1) | Indexer |
| `lumenqraph_indexer_errors_total` | counter | count | Indexer |
| `lumenqraph_indexer_events_enriched_total` | counter | count | Indexer |
| `lumenqraph_indexer_events_ingested_total` | counter | count | Indexer |
| `lumenqraph_indexer_events_not_enriched_total` | counter | count | Indexer |
| `lumenqraph_indexer_heartbeat_timestamp_seconds` | gauge | unix seconds | Indexer |
| `lumenqraph_indexer_lag_ledgers` | gauge | ledgers | Indexer |
| `lumenqraph_indexer_lag_seconds` | gauge | seconds (estimated) | Indexer |
| `lumenqraph_indexer_last_processed_ledger` | gauge | ledgers | Indexer |
| `lumenqraph_indexer_open_missed_ranges` | gauge | count | Indexer |
| `lumenqraph_indexer_permanent_missed_ranges` | gauge | count | Indexer |
| `lumenqraph_indexer_recoverable_missed_ranges` | gauge | count | Indexer |
| `lumenqraph_indexer_rpc_calls_total` | counter | count | Indexer |
| `lumenqraph_indexer_rpc_errors_32001_total` | counter | count | Indexer |
| `lumenqraph_indexer_rpc_errors_total` | counter | count | Indexer |
| `lumenqraph_indexer_rpc_failovers_total` | counter | count | Indexer |
| `lumenqraph_indexer_rpc_oldest_ledger` | gauge | ledgers | Indexer |
| `lumenqraph_indexer_seconds_since_update` | gauge | count | Indexer |
| `lumenqraph_indexer_spec_cache_size` | gauge | count | Indexer |
| `lumenqraph_indexer_spec_fetch_failures_total` | counter | count | Indexer |
| `lumenqraph_indexer_timestamp_parse_errors_total` | counter | count | Indexer |
| `lumenqraph_indexer_transfer_projection_skipped_total` | counter | count | Indexer |
| `lumenqraph_indexer_webhook_deliveries_dropped_by_retention_total` | counter | count | Indexer |
| `lumenqraph_webhooks_delivered_deliveries` | gauge | count | Webhooks |
| `lumenqraph_webhooks_delivered_last_min` | gauge | deliveries in the last minute | Webhooks |
| `lumenqraph_webhooks_deliveries_pruned_total` | counter | count | Webhooks |
| `lumenqraph_webhooks_delivery_attempts_total` | counter | count | Webhooks |
| `lumenqraph_webhooks_delivery_latency_last_seconds` | gauge | seconds | Webhooks |
| `lumenqraph_webhooks_delivery_latency_seconds_total` | counter | seconds | Webhooks |
| `lumenqraph_webhooks_failed_deliveries` | gauge | count | Webhooks |
| `lumenqraph_webhooks_failed_last_min` | gauge | deliveries in the last minute | Webhooks |
| `lumenqraph_webhooks_oldest_pending_age_seconds` | gauge | seconds | Webhooks |
| `lumenqraph_webhooks_pending_deliveries` | gauge | count | Webhooks |
| `lumenqraph_webhooks_pending_expired_total` | counter | count | Webhooks |

The indexer endpoint now owns all cursor and poll metrics. Update queries using
the old API cursor series or the old singular webhook prefix to the names above.
The stored-event and retained webhook delivery counts can fall after retention,
so use them as gauges. Use the cursor lag (ledgers) for chain progress and
seconds since update for cursor freshness.

## Alert Rules

Names below mirror `prometheus_alerts.yml` exactly (the source of truth). Keep
both files in sync when adding or renaming alerts.

### Critical Alerts

- **LumenqraphAPIDown** - `up{job="lumenqraph-api"}` down for 2+ minutes
- **LumenqraphIndexerDown** - `up{job="lumenqraph-indexer"}` down for 2+ minutes
- **LumenqraphWebhooksDown** - `up{job="lumenqraph-webhooks"}` down for 2+ minutes
- **LumenqraphIndexerMetricsAbsent** - `lumenqraph_indexer_last_processed_ledger{job="lumenqraph-indexer"}` series absent for 2+ minutes
- **LumenqraphIndexerHeartbeatStale** - Indexer poll-loop heartbeat (`lumenqraph_indexer_heartbeat_timestamp_seconds`) stale for 4+ minutes
- **LumenqraphIndexerStalled** - No events ingested in 5+ minutes while lag exists, or the cursor has not advanced (`lumenqraph_indexer_seconds_since_progress`) in 5+ minutes
- **LumenqraphIndexerLagCritical** - Lag > 500 ledgers for 2+ minutes
- **LumenqraphWebhookBacklogCritical** - Oldest pending webhook delivery older than 1 hour for 5+ minutes
- **LumenqraphUnrecoverableMissedRanges** - At least one ledger gap is outside current RPC retention
- **LumenqraphRPCRetentionMarginLow** - Cursor is fewer than 20 ledgers ahead of the RPC retention floor (or behind it)
- **LumenqraphConsecutiveErrors** - Consecutive poll failures reached the circuit-breaker threshold
- **LumenqraphSSEListenerDown** - API SSE listener down for 2+ minutes

### Warning Alerts

- **LumenqraphIndexerLagHigh** - Lag > 100 ledgers for 5+ minutes
- **LumenqraphIndexerErrorRateHigh** - Error rate > 0.01/s over 5 minutes
- **LumenqraphLargeLagGrowth** - Lag grew > 1000 ledgers/hour
- **LumenqraphWebhookBacklogHigh** - Oldest pending webhook delivery older than 5 minutes
- **LumenqraphUnrecoveredMissedRanges** - Ledger gaps remained unrecovered for 15 minutes
- **LumenqraphRPCFailovers** - Indexer switched RPC providers in the last 10 minutes
- **LumenqraphAuditDrops** - Audit records dropped in the last 5 minutes
- **LumenqraphRateLimitBackendErrors** - Rate-limit backend errors in the last 5 minutes
- **LumenqraphSpecFetchFailures** - Contract spec fetch failures in the last 5 minutes
- **LumenqraphTimestampParseErrors** - Ledger timestamp parse failures in the last 5 minutes
- **LumenqraphEnrichmentRateLow** - Fewer than 50% of events enriched while ingesting

### Alert runbooks

#### LumenqraphAPIDown

Confirm the API target is healthy and inspect application logs, database connectivity, and recent deploys.

#### LumenqraphIndexerDown

Confirm the indexer process and database are available; inspect crash logs and restart only after identifying the cause.

#### LumenqraphWebhooksDown

Confirm the webhooks worker and its database connection are healthy; inspect delivery-worker logs.

#### LumenqraphIndexerMetricsAbsent

Check the indexer metrics endpoint and scrape target, then inspect whether the indexer process is running.

#### LumenqraphIndexerHeartbeatStale

Inspect the indexer poll loop, RPC availability, and database latency; restore the heartbeat before investigating downstream lag.

#### LumenqraphIndexerStalled

Check RPC errors, database locks, and the indexer cursor; resolve the blocking dependency before replaying ingestion.

#### LumenqraphIndexerLagCritical

Check RPC and database health, then scale or restart the indexer only after confirming it can safely resume from its cursor.

#### LumenqraphWebhookBacklogCritical

Check worker capacity and endpoint failures; preserve pending rows and resolve the slow or failing subscriber.


#### LumenqraphIndexerLagHigh

Review RPC latency, database load, and cursor progress before the lag reaches the critical threshold.

#### LumenqraphIndexerErrorRateHigh

Inspect recent indexer errors and RPC responses; verify whether failures are transient or data-specific.

#### LumenqraphLargeLagGrowth

Compare ingestion rate with chain growth and check for a recent deployment or provider degradation.

#### LumenqraphIngestRateLow

Check poll-loop health, RPC responses, and whether the source chain has produced new events.

#### LumenqraphAPINoRequests

Verify traffic, ingress routing, and client health; distinguish an expected quiet period from an outage.

#### LumenqraphWebhookBacklogHigh

Review pending delivery age and endpoint response failures; increase worker capacity if the backlog is growing.

#### LumenqraphUnrecoveredMissedRanges

Inspect missed-range recovery logs and RPC availability; confirm the recovery queue is progressing.

#### LumenqraphUnrecoverableMissedRanges

Treat as a data-integrity incident: preserve logs, identify the affected ledger range, and coordinate a replay.

#### LumenqraphRPCRetentionMarginLow

Check the configured RPC retention window and indexer progress; prioritize catch-up before the margin is exhausted.

#### LumenqraphRPCFailovers

Inspect provider health and failover frequency; verify the active RPC endpoint and configured fallback list.

#### LumenqraphAuditDrops

Inspect audit queue capacity and database errors; determine whether security events are being lost.

#### LumenqraphRateLimitBackendErrors

Check the rate-limit backend and Redis connectivity; confirm protection has not silently degraded.

#### LumenqraphSpecFetchFailures

Inspect contract-spec source endpoints and cache errors; retry only after confirming the source is available.

#### LumenqraphTimestampParseErrors

Inspect malformed timestamps and the upstream payloads that produced them; preserve examples for correction.

#### LumenqraphConsecutiveErrors

Review the indexer error stream and dependencies, then resolve the common failure before restarting.

#### LumenqraphSSEListenerDown

Check SSE listener health, network connectivity, and client subscriptions; restore the listener and verify delivery.

#### LumenqraphEnrichmentRateLow

Inspect enrichment inputs, queue depth, and recent schema changes for a sustained drop.


## Validating the Configuration

CI (`monitoring-config` job) runs these checks; run them locally before changing the files:

```bash
# Alert and scrape consistency: every metric in an alert expression must be
# emitted by a service that has a scrape job.
python3 scripts/check_alert_metrics.py

# Prometheus syntax checks, pinned to the same image as CI
docker run --rm -v "$PWD/monitoring:/etc/prometheus:ro" \
  --entrypoint promtool prom/prometheus:v2.54.1 \
  check config /etc/prometheus/prometheus.yml
docker run --rm -v "$PWD/monitoring:/etc/prometheus:ro" \
  --entrypoint promtool prom/prometheus:v2.54.1 \
  check rules /etc/prometheus/prometheus_alerts.yml
docker run --rm -v "$PWD/monitoring:/etc/prometheus:ro" \
  --entrypoint promtool prom/prometheus:v2.54.1 \
  test rules /etc/prometheus/prometheus_alerts.test.yml
```

## Customization

### Adjusting Alert Thresholds

Edit `prometheus_alerts.yml` to adjust:
- Lag thresholds (currently 100/500 ledgers)
- Duration before firing (varies by rule)
- Error rate thresholds (currently 1%)

### Adding More Panels

The Grafana dashboard can be extended by:
1. Opening it in edit mode in Grafana
2. Adding new panels with additional metrics
3. Exporting the updated JSON back to this directory

## Production Recommendations

1. **Set up AlertManager** for alert routing/aggregation
2. **Configure persistent storage** for Prometheus data
3. **Use external Grafana instance** for high availability
4. **Set up log aggregation** (ELK/Loki) for detailed debugging
5. **Monitor Prometheus itself** with additional scrape jobs
6. **Establish on-call rotation** for critical alerts

## Integration with CI/CD

Store these files in your repository and:
- Deploy Prometheus with the alert rules via your deployment pipeline
- Use Grafana provisioning API to auto-import the dashboard
- Version control all monitoring configurations

## Troubleshooting

**Metrics not appearing in Grafana?**
- Verify Prometheus can reach `/metrics` endpoint
- Check Prometheus targets at `http://prometheus:9090/targets`

**Alerts not firing?**
- Check Prometheus rule evaluation at `http://prometheus:9090/alerts`
- Verify alert thresholds match your environment

**Dashboard showing no data?**
- Ensure Prometheus data source is configured correctly
- Check time range selection in dashboard
- Verify metrics are being scraped (check Prometheus targets)

## Duration histograms (#758)

The indexer `/metrics` exports fixed-bucket histograms (5ms–30s):

- `lumenqraph_indexer_cycle_duration_seconds{phase}`: poll cycle time; `phase` is `events`, `reorg` or `total`.
- `lumenqraph_indexer_rpc_request_duration_seconds{method, endpoint_host}`: RPC latency per method, including retries.
- `lumenqraph_indexer_db_write_duration_seconds{table}`: database write latency (`indexer_cursor`).

The "Poll cycle phase breakdown" Grafana panel plots p95 per phase.
