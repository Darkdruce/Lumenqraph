import type { Page, Route } from '@playwright/test';

// Shared API stubs for the explorer tests (#852). Every endpoint the explorer
// calls is served from these fixtures with page.route, so tests check what the
// page renders from real response shapes without a running indexer.

export const PAGE = '/explorer/index.html';

// Strkey-shaped IDs (C/G + 55 base32 characters).
export const C1 = 'CAAAA' + 'B'.repeat(51);
export const C2 = 'CCCCC' + 'D'.repeat(51);
// Two holders that share a long prefix: the old 28-character key truncation
// rendered both as `["Balance","GAAAAAAAAAAAAAAA` (#851).
export const HOLDER_A = 'G' + 'A'.repeat(50) + 'QWERT';
export const HOLDER_B = 'G' + 'A'.repeat(50) + 'ZXCVB';
export const TX = 'ab'.repeat(32);
export const EVENT_ID = '0015250934946869248-0000000000';

/** Markup that must always be shown as text, never parsed. */
export const HOSTILE = `<img src=x onerror="window.__xss=1">"'><script>window.__xss=2</script>`;

export const contract = (contract_id: string, event_count = 2) => ({
  contract_id,
  event_count,
  first_seen_ledger: 1,
  last_seen_ledger: 100,
});

export const event = (ledger: number, event_name = 'transfer', extra: Record<string, unknown> = {}) => ({
  event_id: `${String(ledger).padStart(19, '0')}-0000000000`,
  contract_id: C1,
  ledger,
  event_name,
  event_type: 'contract',
  enriched: null,
  decoded_value: { amount: ledger },
  tx_hash: TX,
  ...extra,
});

export const transfer = (ledger: number) => ({
  ledger,
  from_addr: HOLDER_A,
  to_addr: HOLDER_B,
  amount: String(ledger * 10),
});

export const page = <T>(data: T[], next_cursor: string | null = null) => ({
  data,
  has_more: next_cursor !== null,
  next_cursor,
});

export const fixtures = {
  health: {
    status: 'ok', network: 'testnet', lag_ledgers: 3,
    last_processed_ledger: 1000, chain_tip_ledger: 1003,
    events_ingested_total: 12345, errors_total: 0,
  },
  contracts: page([contract(C1, 42), contract(C2, 7)]),
  events: page([event(120, 'transfer'), event(110, 'mint')]),
  transfers: page([transfer(90)]),
  state: {
    versions: [
      { ledger: 900, captured_at: '2026-12-01T10:00:00Z', storage: { admin: 'current-admin' } },
      { ledger: 500, captured_at: '2026-11-01T10:00:00Z', storage: { admin: 'previous-admin' } },
    ],
  },
  data: {
    keys: [
      { key: ['Balance', HOLDER_A], value: '1000', ledger: 950, ledger_key_hash: 'a1'.repeat(32), key_hash: 'b1'.repeat(32), label: 'balance' },
      { key: ['Balance', HOLDER_B], value: '2000', ledger: 951, ledger_key_hash: 'a2'.repeat(32), key_hash: 'b2'.repeat(32), label: 'balance' },
    ],
  },
  interface: {
    interface: {
      functions: [{ name: 'balance', inputs: [{ name: 'id', type: 'address' }], outputs: ['i128'] }],
      events: [
        { name: 'transfer', params: [], data_format: 'single-value' },
        { name: 'mint', params: [], data_format: 'single-value' },
      ],
    },
    fetched_at: '2026-12-01T10:00:00Z',
  },
  interfaceAtV1: {
    interface: { functions: [{ name: 'legacy_fn', inputs: [], outputs: [] }], events: [] },
    observed_at: '2026-10-01T10:00:00Z',
  },
  history: {
    versions: [
      { version: 1, wasm_hash: 'c'.repeat(64), observed_at: '2026-10-01T10:00:00Z', breaking: false },
      {
        version: 2, wasm_hash: 'd'.repeat(64), previous_wasm_hash: 'c'.repeat(64),
        observed_at: '2026-11-01T10:00:00Z', breaking: true,
        diff: { functions: { removed: ['legacy_fn() -> void'], added: ['balance(id: address) -> i128'] } },
      },
    ],
  },
  txEvents: { tx_hash: TX, count: 1, ...page([event(120, 'transfer')]) },
  event: event(120, 'transfer', { event_id: EVENT_ID }),
};

export type Handler = (route: Route, url: URL) => Promise<void> | void;
export type Endpoint =
  | 'health' | 'contracts' | 'events' | 'transfers' | 'state' | 'data'
  | 'interface' | 'history' | 'tx' | 'event';

// Each regex matches one endpoint only; they all allow a query string.
const PATTERNS: Record<Endpoint, RegExp> = {
  health: /\/health(\?.*)?$/,
  contracts: /\/contracts(\?.*)?$/,
  events: /\/contracts\/[^/]+\/events(\?.*)?$/,
  transfers: /\/contracts\/[^/]+\/transfers(\?.*)?$/,
  state: /\/contracts\/[^/]+\/state(\?.*)?$/,
  data: /\/contracts\/[^/]+\/data(\?.*)?$/,
  interface: /\/contracts\/[^/]+\/interface(\?.*)?$/,
  history: /\/contracts\/[^/]+\/interface\/history(\?.*)?$/,
  tx: /\/transactions\/[^/]+\/events(\?.*)?$/,
  event: /\/events\/[^/?]+(\?.*)?$/,
};

export const json = (route: Route, body: unknown, status = 200, headers: Record<string, string> = {}) =>
  route.fulfill({ status, contentType: 'application/json', headers, body: JSON.stringify(body) });

const DEFAULTS: Record<Endpoint, Handler> = {
  health: (r) => json(r, fixtures.health),
  contracts: (r) => json(r, fixtures.contracts),
  events: (r) => json(r, fixtures.events),
  transfers: (r) => json(r, fixtures.transfers),
  state: (r) => json(r, fixtures.state),
  data: (r) => json(r, fixtures.data),
  interface: (r, url) => json(r, url.searchParams.get('version') === '1' ? fixtures.interfaceAtV1 : fixtures.interface),
  history: (r) => json(r, fixtures.history),
  tx: (r) => json(r, fixtures.txEvents),
  event: (r) => json(r, fixtures.event),
};

/** Serve every API endpoint from fixtures; `overrides` replace single endpoints. */
export async function stubApi(page: Page, overrides: Partial<Record<Endpoint, Handler>> = {}): Promise<void> {
  for (const key of Object.keys(PATTERNS) as Endpoint[]) {
    const handler = overrides[key] ?? DEFAULTS[key];
    await page.route(PATTERNS[key], (route) => handler(route, new URL(route.request().url())));
  }
}

/** Record CSP violations from page load on; read them with cspViolations(). */
export async function watchCsp(page: Page): Promise<void> {
  await page.addInitScript(() => {
    const w = window as unknown as { __csp: string[] };
    w.__csp = [];
    document.addEventListener('securitypolicyviolation', (e) => {
      w.__csp.push(`${e.violatedDirective} ${e.blockedURI}`);
    });
  });
}

export function cspViolations(page: Page): Promise<string[]> {
  return page.evaluate(() => (window as unknown as { __csp: string[] }).__csp);
}

/** Make the page report itself hidden or visible and fire visibilitychange. */
export async function setHidden(page: Page, hidden: boolean): Promise<void> {
  await page.evaluate((h) => {
    Object.defineProperty(document, 'hidden', { configurable: true, get: () => h });
    Object.defineProperty(document, 'visibilityState', { configurable: true, get: () => (h ? 'hidden' : 'visible') });
    document.dispatchEvent(new Event('visibilitychange'));
  }, hidden);
}
