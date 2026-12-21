# Known gaps: closed issues that aren't fixed on `main`

Several issues were closed without a test proving the behaviour, while CI was red and couldn't catch the gap (#476). This page records each one, what `main` actually does, and the **open** issue that now tracks the work, so nobody plans around a feature that doesn't work yet.

If you fix one of these, update this table in the same PR, and include the behaviour-level test described in the [definition of done](../CONTRIBUTING.md#definition-of-done).

| Closed issue | What's on `main` | Open tracking issue |
| --- | --- | --- |
| #199, #198: duplicate migration version prefix and no-op GIN index | Two migrations share the `0011` prefix, and migration `0019` only re-creates `idx_events_enriched`, which `0004` already created | [#1124](https://github.com/Lumen-Scribe/Lumenqraph/issues/1124) |
| #106, #233: re-enrichment | `reenrich` still drops rows it cannot decode or write while reporting success, its batch update path is dead code, and `--force` never clears stale enrichment | [#1077](https://github.com/Lumen-Scribe/Lumenqraph/issues/1077), [#1080](https://github.com/Lumen-Scribe/Lumenqraph/issues/1080), [#1081](https://github.com/Lumen-Scribe/Lumenqraph/issues/1081) |
| #619: webhook delivery HTTP client | A TLS client and DNS resolution are built per delivery, so connections are not reused | [#868](https://github.com/Lumen-Scribe/Lumenqraph/issues/868) |
| #623: MCP HTTP authentication | Token comparison uses `==`, and `initialize` accepts an `Authorization` field inside JSON-RPC params | [#1125](https://github.com/Lumen-Scribe/Lumenqraph/issues/1125) |
| #86, #87, #88: swap, NFT and liquidity verticals | Tables and endpoints exist, but the indexer only writes to them once the poller passes the `SpecCache`-backed resolver ([#731](https://github.com/Lumen-Scribe/Lumenqraph/issues/731)) and the projection INSERTs match the migrations ([#730](https://github.com/Lumen-Scribe/Lumenqraph/issues/730)); coverage is narrow and the endpoints remain experimental | [#599](https://github.com/Lumen-Scribe/Lumenqraph/issues/599) |
| #116: backfill a new webhook subscription | `since` is stored but never read by the enqueuer | None yet: [#116](https://github.com/Lumen-Scribe/Lumenqraph/issues/116) should be reopened |
| #117: prune `webhook_deliveries` | The prune function exists but is never spawned | [#567](https://github.com/Lumen-Scribe/Lumenqraph/issues/567), [#568](https://github.com/Lumen-Scribe/Lumenqraph/issues/568) |
| #100: proxy integration test | The test file contains only comments | None yet: [#100](https://github.com/Lumen-Scribe/Lumenqraph/issues/100) should be reopened |
| #264: webhook secret rotation | `rotate-secret` writes columns that don't exist, and the dispatcher never signs with the previous secret | [#564](https://github.com/Lumen-Scribe/Lumenqraph/issues/564) |
| #73: MSRV | The workspace doesn't compile on the declared MSRV (1.84); `Cargo.lock` needs 1.85 | [#532](https://github.com/Lumen-Scribe/Lumenqraph/issues/532) |
| #277: Horizon deep-backfill source | The Horizon source is removed: Horizon transaction records carry no contract events, and `order=asc` paging starts at genesis, so it never inserted anything. Use Galexie/data-lake or `stellar-rpc` for history | [#598](https://github.com/Lumen-Scribe/Lumenqraph/issues/598) |
| #385: token-transfer projection | `extract_transfer` now projects only SEP-41/SAC-shaped events and skips (and counts) non-conforming ones; rows written before the change may still contain non-token data | [#600](https://github.com/Lumen-Scribe/Lumenqraph/issues/600) |

_Audited against `main` at `43a914b`._
