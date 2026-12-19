import { injectStyles } from './styles';
import * as api from './api';
import * as ui from './ui';
import type { Contract, ContractState, DataEntry, EventFilters, EventRecord, Transfer } from './types';

// What the detail pane shows: a contract (with tabs), one transaction's events,
// or a single event. Kept in the URL hash so views can be shared (#849).
type View = 'contract' | 'tx' | 'event';
const TABS = ['events', 'transfers', 'state', 'holders', 'interface', 'upgrades'];

let view: View = 'contract';
let selected: string | null = null;
let tab = 'events';
let routeId: string | null = null;   // tx hash or event id when view is 'tx' or 'event'
let filters: EventFilters = {};       // events-tab filters for the selected contract
let mounts: Record<string, string> = {};
let ifaceVersion: number | null = null;

// Every detail load takes a token; a response is rendered only if no newer load
// started meanwhile, so a slow tab cannot overwrite the one the user switched to.
let viewToken = 0;

// Contract list, paged by `next_cursor`. Polling refreshes the first page
// without discarding pages the user has already loaded.
let contractRows: Contract[] = [];
let contractCursor: string | null = null;
let contractHasMore = false;
let contractsLoaded = false;

// The events, transfers or transaction-events table, paged the same way.
interface Listing {
  kind: 'events' | 'transfers' | 'tx';
  key: string;               // contract id, or tx hash for 'tx'
  filters: EventFilters;
  rows: Array<EventRecord | Transfer>;
  cursor: string | null;
  hasMore: boolean;
}
let listing: Listing | null = null;
let listingNames: string[] = [];

// Event names from each contract's interface, offered in the filter bar.
const eventNames = new Map<string, string[]>();

// State tab: recent instance-storage snapshots; one is shown at a time.
const STATE_HISTORY = 20;
let stateVersions: ContractState['versions'] = [];

// Holders tab: /data has no cursor, so "Show more keys" raises the limit up to
// the API's cap and re-reads.
const HOLDERS_PAGE = 200;
const HOLDERS_MAX = 1000;
let holdersLimit = HOLDERS_PAGE;

function $<T extends HTMLElement>(id: string): T {
  return document.getElementById(id) as T;
}

function errMsg(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

function errorHtml(e: unknown): string {
  return `<div class="empty">${ui.esc(errMsg(e))}</div>`;
}

// --- Polling (#850) ------------------------------------------------------------
// /health every 10 s and /contracts every third tick, only while the tab is
// visible. After three consecutive failures the interval doubles per failure
// (capped), a Retry-After header is honoured, and one persistent banner
// replaces the toasts.
const POLL_MS = 10_000;
const MAX_POLL_MS = 5 * 60_000;
const CONTRACTS_EVERY = 3;
const BACKOFF_AFTER = 3;

let pollTimer: ReturnType<typeof setTimeout> | null = null;
let pollAbort: AbortController | null = null;
let pollTick = 0;
let pollFailures = 0;
let nextPollAt = 0;

function nextPollDelay(failures: number, retryAfterMs: number | null): number {
  const backoff = failures < BACKOFF_AFTER
    ? POLL_MS
    : Math.min(POLL_MS * 2 ** (failures - BACKOFF_AFTER + 1), MAX_POLL_MS);
  return Math.max(backoff, retryAfterMs ?? 0);
}

function fmtDelay(ms: number): string {
  return ms >= 60_000 ? `${Math.round(ms / 60_000)} min` : `${Math.round(ms / 1000)} s`;
}

function stopPolling(): void {
  if (pollTimer) clearTimeout(pollTimer);
  pollTimer = null;
  if (pollAbort) pollAbort.abort();
  pollAbort = null;
}

function schedulePoll(delay: number, refreshContracts = false): void {
  if (pollTimer) clearTimeout(pollTimer);
  nextPollAt = Date.now() + delay;
  pollTimer = setTimeout(() => {
    pollTimer = null;
    poll(refreshContracts || ++pollTick % CONTRACTS_EVERY === 0);
  }, delay);
}

async function poll(refreshContracts: boolean): Promise<void> {
  // A hidden tab makes no requests; visibilitychange resumes polling.
  if (document.hidden) return;
  const ctrl = new AbortController();
  pollAbort = ctrl;
  const jobs = [loadHealth(ctrl.signal)];
  if (refreshContracts || !contractsLoaded) jobs.push(loadContracts(ctrl.signal));
  const results = await Promise.allSettled(jobs);
  // Superseded by connect() or by the tab being hidden.
  if (ctrl.signal.aborted) return;
  pollAbort = null;

  const failed = results.find((r): r is PromiseRejectedResult => r.status === 'rejected');
  if (!failed) {
    pollFailures = 0;
    ui.setBanner(null);
    schedulePoll(POLL_MS);
    return;
  }
  pollFailures++;
  const err: unknown = failed.reason;
  const delay = nextPollDelay(pollFailures, err instanceof api.ApiError ? err.retryAfterMs : null);
  const attempts = `${pollFailures} failed attempt${pollFailures === 1 ? '' : 's'}`;
  ui.setBanner(`API problem: ${errMsg(err)} (${attempts}) — retrying in ${fmtDelay(delay)}.`);
  schedulePoll(delay);
}

function visibilityChanged(): void {
  if (document.hidden) {
    stopPolling();
  } else if (!pollTimer && !pollAbort) {
    // Resume, but keep any backoff or Retry-After wait that is still running.
    schedulePoll(Math.max(0, nextPollAt - Date.now()), true);
  }
}

async function loadHealth(signal: AbortSignal): Promise<void> {
  try {
    const h = await api.health(signal);
    ui.updateHealth(h);
    if (h.mounts) mounts = { ...mounts, ...h.mounts };
    ui.updateNetworkLinks(h.network);
  } catch (e) {
    if (!signal.aborted) {
      $<HTMLElement>('statusDot').className = 'dot crit';
      $<HTMLElement>('statusText').textContent = 'unreachable';
    }
    throw e;
  }
}

function renderContracts(): void {
  ui.updateContractList(contractRows, selected, contractHasMore);
}

async function loadContracts(signal: AbortSignal): Promise<void> {
  const page = await api.listContracts(undefined, signal);
  // Keep rows from pages loaded earlier. Only the first page is refreshed.
  const extra = contractRows.filter(r => !page.data.some(f => f.contract_id === r.contract_id));
  if (extra.length === 0) {
    contractCursor = page.next_cursor;
    contractHasMore = page.has_more;
  }
  contractRows = [...page.data, ...extra];
  contractsLoaded = true;
  renderContracts();
  if (view === 'contract' && !selected && contractRows[0]) selectContract(contractRows[0].contract_id, false);
}

async function loadMoreContracts(): Promise<void> {
  if (!contractHasMore || !contractCursor) return;
  try {
    const page = await api.listContracts(contractCursor);
    const seen = new Set(contractRows.map(r => r.contract_id));
    contractRows = [...contractRows, ...page.data.filter(r => !seen.has(r.contract_id))];
    contractCursor = page.next_cursor;
    contractHasMore = page.has_more;
    renderContracts();
  } catch (e) {
    ui.toast('Contracts: ' + errMsg(e));
  }
}

// --- URL hash (#849) -------------------------------------------------------------
// #contract=<id>[&tab=<tab>][&event_name=…&from_ledger=…&to_ledger=…&since=…&until=…][&version=<n>]
// #tx=<hash>
// #event=<id>

const FILTER_KEYS: Array<keyof EventFilters> = ['event_name', 'from_ledger', 'to_ledger', 'since', 'until'];

function cleanFilters(f: EventFilters): EventFilters {
  const out: EventFilters = {};
  for (const k of FILTER_KEYS) if (f[k]) out[k] = f[k];
  return out;
}

function hasFilters(f: EventFilters): boolean {
  return FILTER_KEYS.some(k => f[k]);
}

function currentHash(): string {
  const p = new URLSearchParams();
  if (view === 'tx' && routeId) {
    p.set('tx', routeId);
  } else if (view === 'event' && routeId) {
    p.set('event', routeId);
  } else if (selected) {
    p.set('contract', selected);
    if (tab !== 'events') p.set('tab', tab);
    if (tab === 'events') for (const k of FILTER_KEYS) if (filters[k]) p.set(k, filters[k]!);
    if (tab === 'interface' && ifaceVersion) p.set('version', String(ifaceVersion));
  }
  const s = p.toString();
  return s ? '#' + s : '';
}

/** Write the current view to the URL. `push` adds a history entry (user navigation). */
function syncHash(push: boolean): void {
  const h = currentHash();
  if (h === location.hash) return;
  const url = h || location.pathname + location.search;
  if (push) history.pushState(null, '', url);
  else history.replaceState(null, '', url);
}

/** Show the view named by the URL hash. Returns false when the hash names none. */
function applyHash(): boolean {
  const raw = location.hash.replace(/^#/, '');
  if (!raw) return false;
  if (location.hash === currentHash()) return true;
  const p = new URLSearchParams(raw);
  const tx = p.get('tx');
  const ev = p.get('event');
  const cid = p.get('contract');
  if (tx) { showTx(tx, false); return true; }
  if (ev) { showEvent(ev, false); return true; }
  if (!cid) return false;

  const t = p.get('tab') ?? 'events';
  view = 'contract';
  selected = cid;
  tab = TABS.includes(t) ? t : 'events';
  filters = {};
  for (const k of FILTER_KEYS) filters[k] = p.get(k) ?? undefined;
  filters = cleanFilters(filters);
  ifaceVersion = Number(p.get('version')) || null;
  activateTabButton(tab);
  ui.markActiveContract(cid);
  ui.setDetailTitle(cid);
  syncHash(false);
  loadTab();
  return true;
}

// --- Detail views ------------------------------------------------------------------

function activateTabButton(t: string | null): void {
  document.querySelectorAll<HTMLElement>('.tabs button').forEach(b => b.classList.toggle('active', b.dataset.tab === t));
}

function selectContract(cid: string, push = true): void {
  view = 'contract';
  selected = cid;
  routeId = null;
  ifaceVersion = null;
  filters = {};
  ui.markActiveContract(cid);
  activateTabButton(tab);
  ui.setDetailTitle(cid);
  syncHash(push);
  loadTab();
}

function setTab(t: string): void {
  view = 'contract';
  routeId = null;
  ifaceVersion = null;
  tab = t;
  activateTabButton(t);
  if (selected) ui.setDetailTitle(selected);
  syncHash(true);
  loadTab();
}

function viewVersion(n: number): void {
  view = 'contract';
  ifaceVersion = n;
  tab = 'interface';
  activateTabButton('interface');
  syncHash(true);
  loadTab();
}

function renderListing(): void {
  if (!listing) return;
  const more = ui.loadMoreControl(listing.hasMore);
  if (listing.kind === 'transfers') {
    ui.setContent(ui.renderTransfersTable(listing.rows as Transfer[]) + more);
  } else if (listing.kind === 'tx') {
    ui.setContent(ui.renderEventsTable(listing.rows as EventRecord[], true) + more);
  } else {
    const body = !listing.rows.length && hasFilters(listing.filters)
      ? '<div class="empty">No events match these filters.</div>'
      : ui.renderEventsTable(listing.rows as EventRecord[]);
    ui.setContent(ui.eventFilterBar(listing.filters, listingNames) + body + more);
  }
}

async function loadMoreRows(): Promise<void> {
  const current = listing;
  if (!current || !current.hasMore || !current.cursor) return;
  const btn = document.getElementById('loadMoreBtn') as HTMLButtonElement | null;
  if (btn) btn.disabled = true;
  try {
    const page = current.kind === 'events'
      ? await api.listEvents(current.key, { after: current.cursor, filters: current.filters })
      : current.kind === 'transfers'
        ? await api.listTransfers(current.key, 50, current.cursor)
        : await api.transactionEvents(current.key, current.cursor);
    // The user may have switched contract or tab while this request was in flight.
    if (listing !== current) return;
    current.rows = [...current.rows, ...page.data];
    current.cursor = page.next_cursor;
    current.hasMore = page.has_more;
    renderListing();
  } catch (e) {
    ui.toast('Load more: ' + errMsg(e));
    if (btn) btn.disabled = false;
  }
}

/** Event names from the contract's interface; [] when it has none or the call fails. */
async function eventNamesFor(cid: string): Promise<string[]> {
  const cached = eventNames.get(cid);
  if (cached) return cached;
  let names: string[] = [];
  try {
    const iface = await api.getInterface(cid);
    const i = iface.interface ?? iface;
    names = [...new Set((i.events ?? []).map(e => e.name))].sort();
  } catch {
    // No interface (e.g. a Stellar Asset Contract): the field stays free text.
  }
  eventNames.set(cid, names);
  return names;
}

function renderHolders(rows: DataEntry[]): void {
  const capped = rows.length >= HOLDERS_MAX;
  ui.setContent(ui.renderHolders(rows)
    + ui.moreKeysControl(rows.length >= holdersLimit && !capped)
    + (capped ? `<div class="muted rowbar">Showing the first ${HOLDERS_MAX.toLocaleString()} keys, the most this view can list.</div>` : ''));
}

async function moreKeys(): Promise<void> {
  if (!selected || tab !== 'holders') return;
  const cid = selected;
  const token = viewToken;
  const btn = document.getElementById('moreKeysBtn') as HTMLButtonElement | null;
  if (btn) btn.disabled = true;
  const limit = Math.min(holdersLimit * 2, HOLDERS_MAX);
  try {
    const d = await api.getData(cid, limit);
    if (token !== viewToken) return;
    holdersLimit = limit;
    renderHolders(d.keys ?? []);
  } catch (e) {
    ui.toast('Holders: ' + errMsg(e));
    if (btn) btn.disabled = false;
  }
}

async function loadTab(): Promise<void> {
  if (!selected) { ui.setContent('<div class="empty">No contract selected.</div>'); return; }
  const cid = selected;
  const t = tab;
  const token = ++viewToken;
  const current = (): boolean => token === viewToken;
  ui.setLoading();
  try {
    if (t === 'events') {
      const f = { ...filters };
      const [page, names] = await Promise.all([api.listEvents(cid, { filters: f }), eventNamesFor(cid)]);
      if (!current()) return;
      listing = { kind: 'events', key: cid, filters: f, rows: page.data, cursor: page.next_cursor, hasMore: page.has_more };
      listingNames = names;
      renderListing();
    } else if (t === 'transfers') {
      const page = await api.listTransfers(cid);
      if (!current()) return;
      listing = { kind: 'transfers', key: cid, filters: {}, rows: page.data, cursor: page.next_cursor, hasMore: page.has_more };
      renderListing();
    } else if (t === 'state') {
      const s = await api.getState(cid, STATE_HISTORY);
      if (!current()) return;
      stateVersions = s.versions ?? [];
      ui.setContent(ui.renderState(stateVersions, 0));
    } else if (t === 'holders') {
      holdersLimit = HOLDERS_PAGE;
      const d = await api.getData(cid, holdersLimit);
      if (!current()) return;
      renderHolders(d.keys ?? []);
    } else if (t === 'interface') {
      const version = ifaceVersion ?? undefined;
      const iface = await api.getInterface(cid, version);
      if (!current()) return;
      ui.setContent(ui.renderInterface(iface as unknown as Record<string, unknown>, version, cid));
    } else if (t === 'upgrades') {
      const h = await api.getInterfaceHistory(cid);
      if (!current()) return;
      ui.setContent(ui.renderUpgrades(h.versions || []));
    }
  } catch (e) {
    if (current()) ui.setContent(errorHtml(e));
  }
}

async function showTx(hash: string, push: boolean): Promise<void> {
  view = 'tx';
  routeId = hash;
  activateTabButton(null);
  ui.setTxTitle(hash);
  syncHash(push);
  const token = ++viewToken;
  ui.setLoading();
  try {
    const page = await api.transactionEvents(hash);
    if (token !== viewToken) return;
    listing = { kind: 'tx', key: hash, filters: {}, rows: page.data, cursor: page.next_cursor, hasMore: page.has_more };
    renderListing();
  } catch (e) {
    if (token === viewToken) ui.setContent(errorHtml(e));
  }
}

async function showEvent(id: string, push: boolean): Promise<void> {
  view = 'event';
  routeId = id;
  activateTabButton(null);
  ui.setEventTitle(id);
  syncHash(push);
  const token = ++viewToken;
  ui.setLoading();
  try {
    const e = await api.getEvent(id);
    if (token !== viewToken) return;
    ui.setContent(ui.renderEvent(e));
  } catch (e) {
    if (token === viewToken) ui.setContent(errorHtml(e));
  }
}

// --- Global search (#849) ----------------------------------------------------------

const CONTRACT_RE = /^C[A-Z2-7]{55}$/;
const TX_RE = /^[0-9a-f]{64}$/i;
const EVENT_RE = /^\d+-\d+$/;

function search(): void {
  const q = $<HTMLInputElement>('search').value.trim();
  if (!q) return;
  if (CONTRACT_RE.test(q.toUpperCase())) selectContract(q.toUpperCase());
  else if (TX_RE.test(q)) showTx(q.toLowerCase(), true);
  else if (EVENT_RE.test(q)) showEvent(q, true);
  else ui.toast('Enter a contract ID (C…), a 64-character transaction hash or an event ID (digits-digits).');
}

function decodeAny(): void {
  const cid = ($<HTMLInputElement>('anyCid')).value.trim();
  if (!cid) return;
  tab = 'interface';
  selectContract(cid);
}

function applyFilters(form: HTMLFormElement): void {
  const fd = new FormData(form);
  const val = (k: string): string => String(fd.get(k) ?? '').trim();
  // datetime-local is in the browser's time zone; the API wants RFC 3339.
  const iso = (v: string): string => {
    if (!v) return '';
    const d = new Date(v);
    return isNaN(d.getTime()) ? '' : d.toISOString();
  };
  const next = cleanFilters({
    event_name: val('event_name'),
    from_ledger: val('from_ledger'),
    to_ledger: val('to_ledger'),
    since: iso(val('since')),
    until: iso(val('until')),
  });
  if (next.from_ledger && next.to_ledger && Number(next.from_ledger) > Number(next.to_ledger)) {
    ui.toast('The ledger range is reversed: "from" is after "to".');
    return;
  }
  filters = next;
  syncHash(true);
  loadTab();
}

async function copyText(btn: HTMLButtonElement): Promise<void> {
  const text = btn.dataset.copy ?? '';
  let ok = false;
  try {
    await navigator.clipboard.writeText(text);
    ok = true;
  } catch {
    // Clipboard API unavailable (insecure context, permissions): fall back.
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.style.position = 'fixed';
    ta.style.opacity = '0';
    document.body.appendChild(ta);
    ta.select();
    try { ok = document.execCommand('copy'); } catch { ok = false; }
    ta.remove();
  }
  if (!ok) { ui.toast('Copy failed'); return; }
  btn.textContent = 'Copied';
  setTimeout(() => { btn.textContent = 'Copy'; }, 1500);
}

// --- Connection settings -----------------------------------------------------------

function getSeNet(): string {
  return ($<HTMLSelectElement>('senet')).value;
}

function mountBase(path: string): string {
  const b = api.getBase();
  if (!b) return path;
  try { return new URL(b, location.href).origin + path; } catch { return path; }
}

function netChanged(): void {
  const want = getSeNet() === 'public' ? 'mainnet' : 'testnet';
  const saved = localStorage.getItem('lq.base.' + want);
  if (saved !== null && saved !== api.getBase()) {
    ($<HTMLInputElement>('base')).value = saved;
    ui.toast(`Switching to the ${want} API…`);
  } else if (saved === null && mounts[want]) {
    ($<HTMLInputElement>('base')).value = mountBase(mounts[want]);
    ui.toast(`Switching to the ${want} API…`);
  } else if (saved === null) {
    ui.toast(`No ${want} API known yet — enter its URL in the API base field.`);
  }
  connect();
}

function baseChanged(): void {
  connect();
}

// --- API key storage (issue #638) -------------------------------------------
// The API key is never persisted by default. It is kept in sessionStorage (gone
// when the tab closes). It is written to localStorage only when the user
// explicitly ticks "Remember on this device".
const SESSION_KEY = 'lq.key';                // sessionStorage: this tab's key
const REMEMBERED_KEY = 'lq.key.remembered';  // localStorage: key, only if opted in
const REMEMBER_FLAG = 'lq.key.remember';     // localStorage: '1' when opted in

function restoreKey(): void {
  const keyInput = $<HTMLInputElement>('key');
  const rememberInput = $<HTMLInputElement>('rememberKey');
  let value = '';
  try {
    // Older builds kept the key in localStorage for every user. Drop that copy;
    // users who want it kept must opt in again.
    localStorage.removeItem('lq.key');
    const opted = localStorage.getItem(REMEMBER_FLAG) === '1';
    rememberInput.checked = opted;
    value = (opted ? localStorage.getItem(REMEMBERED_KEY) : null)
      ?? sessionStorage.getItem(SESSION_KEY)
      ?? '';
  } catch {
    // Storage unavailable (e.g. blocked site data): start with an empty key.
  }
  keyInput.value = value;
}

function saveKey(): void {
  const value = ($<HTMLInputElement>('key')).value;
  const remember = ($<HTMLInputElement>('rememberKey')).checked;
  try {
    if (value) sessionStorage.setItem(SESSION_KEY, value);
    else sessionStorage.removeItem(SESSION_KEY);

    if (remember) {
      localStorage.setItem(REMEMBER_FLAG, '1');
      if (value) localStorage.setItem(REMEMBERED_KEY, value);
      else localStorage.removeItem(REMEMBERED_KEY);
    } else {
      localStorage.removeItem(REMEMBER_FLAG);
      localStorage.removeItem(REMEMBERED_KEY);
    }
  } catch {
    // Storage unavailable: the key still works for this page load.
  }
}

function rememberChanged(): void {
  saveKey();
}

function forgetKey(): void {
  ($<HTMLInputElement>('key')).value = '';
  ($<HTMLInputElement>('rememberKey')).checked = false;
  saveKey();
  ui.toast('API key forgotten');
  connect();
}

/** (Re)connect to the API base: reset the contract list and restart polling. */
function connect(): void {
  localStorage.setItem('lq.base', api.getBase());
  saveKey();
  stopPolling();
  pollTick = 0;
  pollFailures = 0;
  nextPollAt = 0;
  contractRows = [];
  contractCursor = null;
  contractHasMore = false;
  contractsLoaded = false;
  eventNames.clear();
  ui.setBanner(null);
  poll(true);
}

// --- Wiring --------------------------------------------------------------------------

window.addEventListener('DOMContentLoaded', () => {
  injectStyles();

  // Restore previous settings
  ($<HTMLInputElement>('base')).value = localStorage.getItem('lq.base') ?? '';
  restoreKey();

  ($<HTMLInputElement>('base')).addEventListener('change', baseChanged);
  ($<HTMLInputElement>('key')).addEventListener('change', connect);
  ($<HTMLInputElement>('rememberKey')).addEventListener('change', rememberChanged);
  ($<HTMLButtonElement>('forgetKey')).addEventListener('click', forgetKey);
  ($<HTMLSelectElement>('senet')).addEventListener('change', netChanged);

  for (const btn of document.querySelectorAll<HTMLElement>('.tabs button')) {
    btn.addEventListener('click', () => setTab(btn.dataset.tab ?? 'events'));
  }

  // The contract list is re-rendered by polling, so one delegate handles it.
  // Links inside a row (Stellar.Expert) keep their default behaviour.
  const clist = $<HTMLUListElement>('clist');
  const activateRow = (target: HTMLElement): void => {
    if (target.closest('a')) return;
    const li = target.closest<HTMLElement>('li');
    if (!li) return;
    if (li.dataset.cid) selectContract(li.dataset.cid);
    else if (li.classList.contains('more')) loadMoreContracts();
  };
  clist.addEventListener('click', (e) => activateRow(e.target as HTMLElement));
  clist.addEventListener('keydown', (e) => {
    if ((e.key === 'Enter' || e.key === ' ') && (e.target as HTMLElement).tagName === 'LI') {
      e.preventDefault();
      activateRow(e.target as HTMLElement);
    }
  });

  // #detail is re-rendered for every view, so its controls use delegates too.
  // No inline handlers anywhere: the API serves a CSP with script-src 'self'.
  const detail = $<HTMLElement>('detail');
  detail.addEventListener('click', (e: Event) => {
    const target = e.target as HTMLElement;
    if (target.closest('#loadMoreBtn')) { loadMoreRows(); return; }
    if (target.closest('#moreKeysBtn')) { moreKeys(); return; }
    const copy = target.closest<HTMLButtonElement>('button.copy');
    if (copy) { copyText(copy); return; }
    const action = target.closest<HTMLElement>('[data-action]');
    if (!action) return;
    switch (action.dataset.action) {
      case 'toggle-clamp': {
        const box = action.previousElementSibling;
        if (box) action.textContent = box.classList.toggle('open') ? 'Collapse' : 'Expand';
        break;
      }
      case 'clear-filters':
        filters = {};
        syncHash(true);
        loadTab();
        break;
      case 'show-current':
        e.preventDefault();
        setTab('interface');
        break;
      case 'view-version':
        e.preventDefault();
        viewVersion(Number(action.dataset.version));
        break;
    }
  });
  detail.addEventListener('submit', (e: Event) => {
    const form = e.target as HTMLFormElement;
    if (form.id !== 'eventFilters') return;
    e.preventDefault();
    applyFilters(form);
  });
  detail.addEventListener('change', (e: Event) => {
    const target = e.target as HTMLElement;
    if (target.id === 'stateVersion') {
      ui.setContent(ui.renderState(stateVersions, Number((target as HTMLSelectElement).value)));
    }
  });

  ($<HTMLFormElement>('searchForm')).addEventListener('submit', (e) => {
    e.preventDefault();
    search();
  });
  ($<HTMLButtonElement>('decodeBtn')).addEventListener('click', decodeAny);
  ($<HTMLInputElement>('anyCid')).addEventListener('keydown', (e) => {
    if (e.key === 'Enter') decodeAny();
  });

  // Shared links, in-page route links (#event=…, #tx=…) and back/forward.
  window.addEventListener('hashchange', () => { applyHash(); });
  window.addEventListener('popstate', () => { applyHash(); });
  document.addEventListener('visibilitychange', visibilityChanged);

  applyHash();
  connect();
});

export {};
