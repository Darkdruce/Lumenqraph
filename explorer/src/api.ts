import type {
  Health, Contract, EventRecord, EventFilters, Transfer, ContractState, ContractData,
  InterfaceInfo, InterfaceHistory, Page, TxEvents,
} from './types';

export function getBase(): string {
  return (document.getElementById('base') as HTMLInputElement).value.replace(/\/+$/, '');
}

export function getHeaders(): Record<string, string> {
  const key = (document.getElementById('key') as HTMLInputElement).value;
  return key ? { 'x-api-key': key } : {};
}

/** A failed API call. `status` is 0 when the request never got a response. */
export class ApiError extends Error {
  constructor(message: string, readonly status: number, readonly retryAfterMs: number | null = null) {
    super(message);
    this.name = 'ApiError';
  }
}

/** Parse a Retry-After header (delta-seconds or an HTTP date) into milliseconds. */
function parseRetryAfter(value: string | null): number | null {
  if (!value) return null;
  const secs = Number(value);
  if (Number.isFinite(secs)) return Math.max(0, secs * 1000);
  const at = Date.parse(value);
  return Number.isNaN(at) ? null : Math.max(0, at - Date.now());
}

export async function get<T>(path: string, signal?: AbortSignal): Promise<T> {
  let r: Response;
  try {
    r = await fetch(getBase() + path, { headers: getHeaders(), signal });
  } catch (e) {
    if (signal?.aborted) throw e;
    throw new ApiError('API unreachable', 0);
  }
  if (!r.ok) {
    let msg = 'HTTP ' + r.status;
    try {
      const b = await r.json() as { error?: string };
      if (b.error) msg = b.error;
    } catch {
      // Ignore JSON parse errors, use HTTP status text
    }
    throw new ApiError(msg, r.status, parseRetryAfter(r.headers.get('retry-after')));
  }
  return r.json() as Promise<T>;
}

export async function health(signal?: AbortSignal): Promise<Health> {
  return get('/health', signal);
}

/** Append query parameters, skipping any that are undefined or empty. */
function withQuery(path: string, params: Record<string, string | number | undefined>): string {
  const parts = Object.entries(params)
    .filter(([, v]) => v !== undefined && v !== '')
    .map(([k, v]) => `${encodeURIComponent(k)}=${encodeURIComponent(String(v))}`);
  return parts.length ? `${path}?${parts.join('&')}` : path;
}

const contractPath = (contractId: string, rest: string): string =>
  `/contracts/${encodeURIComponent(contractId)}${rest}`;

// The list endpoints return the Page<T> envelope, not a bare array (#127, #445).
// Callers render `page.data` and follow `page.next_cursor` for more rows.

export async function listContracts(after?: string, signal?: AbortSignal): Promise<Page<Contract>> {
  return get(withQuery('/contracts', { after }), signal);
}

export async function listEvents(
  contractId: string,
  opts: { limit?: number; after?: string; filters?: EventFilters } = {},
): Promise<Page<EventRecord>> {
  const f = opts.filters ?? {};
  return get(withQuery(contractPath(contractId, '/events'), {
    limit: opts.limit ?? 50,
    after: opts.after,
    event_name: f.event_name,
    from_ledger: f.from_ledger,
    to_ledger: f.to_ledger,
    since: f.since,
    until: f.until,
  }));
}

export async function listTransfers(contractId: string, limit = 50, after?: string): Promise<Page<Transfer>> {
  return get(withQuery(contractPath(contractId, '/transfers'), { limit, after }));
}

/** Instance-storage snapshots, newest first. The API caps `limit` at 200. */
export async function getState(contractId: string, limit = 1): Promise<ContractState> {
  return get(withQuery(contractPath(contractId, '/state'), { limit }));
}

/** Latest value per data key. The API has no cursor here and caps `limit` at 1000. */
export async function getData(contractId: string, limit = 200, label = ''): Promise<ContractData> {
  return get(withQuery(contractPath(contractId, '/data'), { label, limit }));
}

export async function getInterface(contractId: string, version?: number): Promise<InterfaceInfo> {
  return get(withQuery(contractPath(contractId, '/interface'), { version: version || undefined }));
}

export async function getInterfaceHistory(contractId: string): Promise<InterfaceHistory> {
  return get(withQuery(contractPath(contractId, '/interface/history'), { limit: 100 }));
}

export async function getEvent(eventId: string): Promise<EventRecord> {
  return get(`/events/${encodeURIComponent(eventId)}`);
}

export async function transactionEvents(txHash: string, after?: string): Promise<TxEvents> {
  return get(withQuery(`/transactions/${encodeURIComponent(txHash)}/events`, { limit: 100, after }));
}
