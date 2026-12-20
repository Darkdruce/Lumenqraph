# Known gaps: closed issues that aren't fixed on `main`

Several issues were closed without a test proving the behaviour, while CI was red and couldn't catch the gap (#476). This page records each one, what `main` actually does, and the **open** issue that now tracks the work, so nobody plans around a feature that doesn't work yet.

If you fix one of these, update this table in the same PR, and include the behaviour-level test described in the [definition of done](../CONTRIBUTING.md#definition-of-done).

| Closed issue | What's on `main` | Open tracking issue |
| --- | --- | --- |
| #199, #198: duplicate migration version prefix and no-op GIN index | Two migrations share the `0011` prefix, and migration `0019` only re-creates `idx_events_enriched`, which `0004` already created | [#1124](https://github.com/Lumen-Scribe/Lumenqraph/issues/1124) |
| #106, #233: re-enrichment | `reenrich` still drops rows it cannot decode or write while reporting success, its batch update path is dead code, and `--force` never clears stale enrichment | [#1077](https://github.com/Lumen-Scribe/Lumenqraph/issues/1077), [#1080](https://github.com/Lumen-Scribe/Lumenqraph/issues/1080), [#1081](https://github.com/Lumen-Scribe/Lumenqraph/issues/1081) |
| #619: webhook delivery HTTP client | A TLS client and DNS resolution are built per delivery, so connections are not reused | [#868](https://github.com/Lumen-Scribe/Lumenqraph/issues/868) |
| #623: MCP HTTP authentication | Token comparison uses `==`, and `initialize` accepts an `Authorization` field inside JSON-RPC params | [#1125](https://github.com/Lumen-Scribe/Lumenqraph/issues/1125) |

_Audited against `main` at `43a914b`._
