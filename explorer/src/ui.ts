import { getBase } from './api';
import type { Contract, EventRecord, EventFilters, DataEntry, Transfer, ContractFunction, ContractEvent, ContractStruct, ContractUnion, ContractEnum, VersionInfo, VersionDiff, DiffSection } from './types';

function $<T extends HTMLElement>(id: string): T {
  return document.getElementById(id) as T;
}

function fmt(n: unknown): string {
  return (n === null || n === undefined) ? '—' : Number(n).toLocaleString();
}

function fmtDate(s: string | undefined): string {
  if (!s) return '—';
  const d = new Date(s);
  return isNaN(d.getTime()) ? esc(s) : d.toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });
}

const ESCAPES: Record<string, string> = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' };

/** Escape text for HTML element content and for quoted attribute values. */
export function esc(s: unknown): string {
  return String(s).replace(/[&<>"']/g, c => ESCAPES[c]);
}

export function short(s: string, n = 12): string {
  return s.length > n * 2 ? s.slice(0, n) + '…' + s.slice(-n) : s;
}

function cell(v: unknown): string {
  if (v === null || v === undefined) return '<span class="muted">—</span>';
  if (typeof v === 'object') return `<code>${esc(JSON.stringify(v))}</code>`;
  return `<code>${esc(v)}</code>`;
}

const seNet = (): string => ($<HTMLSelectElement>('senet')).value;
const seUrl = (type: string, val: string): string => `https://stellar.expert/explorer/${seNet()}/${type}/${encodeURIComponent(val)}`;

export function seLink(type: string, val: string | null, n = 8): string {
  if (!val) return '<span class="muted">—</span>';
  return `<a class="ext" href="${seUrl(type, val)}" target="_blank" rel="noopener" title="${esc(val)}"><code>${esc(short(val, n))}</code> ↗</a>`;
}

export function toast(msg: string): void {
  const t = $<HTMLDivElement>('toast');
  t.textContent = msg;
  t.classList.add('show');
  setTimeout(() => t.classList.remove('show'), 3200);
}

export function updateHealth(data: Record<string, unknown>): void {
  const lag = data.lag_ledgers ?? data.lag ?? null;
  $<HTMLElement>('kLag').textContent = fmt(lag);
  $<HTMLElement>('kProcessed').textContent = fmt(data.last_processed_ledger);
  $<HTMLElement>('kTip').textContent = fmt(data.chain_tip_ledger ?? data.chain_tip);
  $<HTMLElement>('kEvents').textContent = fmt(data.events_ingested_total);
  $<HTMLElement>('kErrors').textContent = fmt(data.errors_total);

  let cls = 'good', label = 'healthy';
  if (lag === null) {
    cls = 'good';
    label = (data.status as string) || 'up';
  } else if ((lag as number) > 500) {
    cls = 'crit';
    label = 'far behind';
  } else if ((lag as number) > 50) {
    cls = 'warn';
    label = 'lagging';
  }
  const dot = $<HTMLElement>('statusDot');
  dot.className = 'dot ' + cls;
  const text = $<HTMLElement>('statusText');
  text.textContent = data.network ? `${label} · ${data.network}` : label;
}

export function updateNetworkLinks(network: string | undefined): void {
  if (network !== 'mainnet' && network !== 'testnet') return;
  localStorage.setItem('lq.base.' + network, getBase());
  const val = network === 'mainnet' ? 'public' : 'testnet';
  if (seNet() !== val) {
    $<HTMLSelectElement>('senet').value = val;
    toast(`This API indexes ${network} — links updated.`);
  }
}

// What the contract list last rendered. Polling calls updateContractList every
// 30 seconds; when nothing changed the DOM is left alone, so scroll position
// and focus survive (#850).
let lastContractList = '';

/**
 * Render the contract list. Clicks are handled by one delegate on #clist in
 * main.ts: `li[data-cid]` selects a contract and `li.more` loads the next page.
 */
export function updateContractList(contracts: Contract[], selected: string | null, hasMore = false): void {
  const ul = $<HTMLUListElement>('clist');
  const sig = JSON.stringify([seNet(), contracts, hasMore]);
  if (sig !== lastContractList) {
    lastContractList = sig;
    const scroll = ul.scrollTop;
    if (!contracts.length) {
      ul.innerHTML = '<li class="muted" style="cursor:default">No contracts indexed yet.</li>';
    } else {
      ul.innerHTML = contracts.map(c => `<li data-cid="${esc(c.contract_id)}" tabindex="0">
        <div class="cid">${esc(short(c.contract_id, 10))}
          <a class="ext" href="${seUrl('contract', c.contract_id)}" target="_blank" rel="noopener" title="View on Stellar.Expert">↗</a></div>
        <div class="meta">${fmt(c.event_count)} events · ledgers ${fmt(c.first_seen_ledger)}–${fmt(c.last_seen_ledger)}</div>
      </li>`).join('') + (hasMore ? '<li class="more" tabindex="0">Load more contracts</li>' : '');
    }
    ul.scrollTop = scroll;
  }
  markActiveContract(selected);
}

export function markActiveContract(cid: string | null): void {
  for (const li of document.querySelectorAll<HTMLElement>('#clist li[data-cid]')) {
    li.classList.toggle('active', li.dataset.cid === cid);
  }
}

/** Show or hide the persistent API-problem banner that replaces repeated toasts (#850). */
export function setBanner(msg: string | null): void {
  const b = $<HTMLElement>('apiBanner');
  if (msg === null) {
    b.hidden = true;
    b.textContent = '';
  } else {
    b.textContent = msg;
    b.hidden = false;
  }
}

/** "Load more" control under a paginated table. Clicks are handled by the #detail delegate in main.ts. */
export function loadMoreControl(hasMore: boolean): string {
  return hasMore ? '<div class="loadmore"><button id="loadMoreBtn" type="button">Load more</button></div>' : '';
}

export function setDetailTitle(cid: string): void {
  $<HTMLElement>('detailTitle').innerHTML = `Contract <a class="ext" href="${seUrl('contract', cid)}" target="_blank" rel="noopener"><code>${esc(cid)}</code> ↗</a>`;
}

export function setTxTitle(hash: string): void {
  $<HTMLElement>('detailTitle').innerHTML = `Transaction <a class="ext" href="${seUrl('tx', hash)}" target="_blank" rel="noopener"><code>${esc(hash)}</code> ↗</a>`;
}

export function setEventTitle(id: string): void {
  $<HTMLElement>('detailTitle').innerHTML = `Event <code>${esc(id)}</code>`;
}

export function table(rows: Array<Record<string, unknown>>, cols: Array<{ label: string; key?: string; render?: (r: Record<string, unknown>) => string }>): string {
  if (!rows || !rows.length) return '<div class="empty">Nothing here yet.</div>';
  let h = '<table><thead><tr>' + cols.map(c => `<th>${c.label}</th>`).join('') + '</tr></thead><tbody>';
  for (const r of rows) {
    h += '<tr>' + cols.map(c => `<td>${c.render ? c.render(r) : cell(r[c.key!])}</td>`).join('') + '</tr>';
  }
  return h + '</tbody></table>';
}

/** In-app link to a hash route, e.g. `#event=<id>`. Handled by the hashchange listener in main.ts. */
function routeLink(key: string, val: string, label: string): string {
  return `<a href="#${key}=${encodeURIComponent(val)}">${label}</a>`;
}

export function renderEventsTable(rows: EventRecord[], withContract = false): string {
  const cols: Array<{ label: string; key?: string; render?: (r: Record<string, unknown>) => string }> = [
    { label: 'Ledger', key: 'ledger' },
  ];
  if (withContract) {
    cols.push({ label: 'Contract', render: r => r.contract_id
      ? routeLink('contract', String(r.contract_id), `<code>${esc(short(String(r.contract_id), 6))}</code>`)
      : '<span class="muted">—</span>' });
  }
  return table(rows, [
    ...cols,
    { label: 'Event', render: r => {
      const pill = `<span class="pill">${esc(r.event_name ?? r.event_type)}</span>`;
      return r.event_id ? routeLink('event', String(r.event_id), pill) : pill;
    } },
    { label: 'Typed / decoded', render: r => `<code>${esc(JSON.stringify(r.enriched ?? r.decoded_value))}</code>` },
    { label: 'Tx', render: r => seLink('tx', r.tx_hash) },
  ]);
}

export function renderTransfersTable(rows: Transfer[]): string {
  return table(rows, [
    { label: 'Ledger', key: 'ledger' },
    { label: 'From', render: r => seLink('account', r.from_addr) },
    { label: 'To', render: r => seLink('account', r.to_addr) },
    { label: 'Amount', key: 'amount' },
  ]);
}

export function setContent(html: string): void {
  $<HTMLElement>('detail').innerHTML = html;
}

export function setLoading(): void {
  setContent('<div class="empty">Loading…</div>');
}

function typeRows(i: Record<string, unknown>): Array<[string, string]> {
  const rows: Array<[string, string]> = [];
  const tn = (t: unknown): string => (t && typeof t === 'object') ? JSON.stringify(t) : String(t ?? '?');

  for (const s of (i.structs || []) as ContractStruct[]) {
    rows.push([s.name, `struct ${s.name} { ${(s.fields || []).map(f => `${f.name}: ${tn(f.type)}`).join(', ')} }`]);
  }
  for (const u of (i.unions || []) as ContractUnion[]) {
    rows.push([u.name, `union ${u.name} { ${(u.cases || []).map(c =>
      (c.types && c.types.length) ? `${c.name}(${c.types.map(tn).join(', ')})` : c.name).join(', ')} }`]);
  }
  for (const e of (i.enums || []) as ContractEnum[]) {
    rows.push([e.name, `enum ${e.name} { ${(e.cases || []).map(c => `${c[0]} = ${c[1]}`).join(', ')} }`]);
  }
  return rows;
}

function fnSig(f: ContractFunction): string {
  const tn = (t: unknown): string => (t && typeof t === 'object') ? JSON.stringify(t) : String(t ?? '?');
  const ins = (f.inputs || []).map(a => `${a.name}: ${tn(a.type)}`).join(', ');
  const outs = f.outputs || [];
  const out = outs.length === 0 ? 'void' : outs.length === 1 ? tn(outs[0]) : `(${outs.map(tn).join(', ')})`;
  return `${f.name}(${ins}) -> ${out}`;
}

function evSig(e: ContractEvent): string {
  const tn = (t: unknown): string => (t && typeof t === 'object') ? JSON.stringify(t) : String(t ?? '?');
  const ps = (e.params || []).map(p => `${p.name}: ${tn(p.type)} @${p.location}`).join(', ');
  return `${e.name}(${ps}) [${e.data_format}]`;
}

function sigCell(sig: string, doc?: string): string {
  return `<code>${esc(sig)}</code>${doc ? `<div class="tl-note" style="margin-top:.15rem">${esc(doc)}</div>` : ''}`;
}

export function renderInterface(iface: Record<string, unknown>, version?: number, cid?: string): string {
  const i = (iface.interface as Record<string, unknown> | undefined) || iface;
  const fns = ((i.functions || []) as ContractFunction[])
    .map(f => `<tr><td><code>${esc(f.name)}</code></td><td>${sigCell(fnSig(f), f.doc)}</td></tr>`).join('');
  const evs = ((i.events || []) as ContractEvent[])
    .map(e => `<tr><td><code>${esc(e.name)}</code></td><td>${sigCell(evSig(e), e.doc)}</td></tr>`).join('');
  const tys = typeRows(i)
    .map(([name, sig]) => `<tr><td><code>${esc(name)}</code></td><td><code>${esc(sig)}</code></td></tr>`).join('');

  const sdkHref = `${getBase()}/contracts/${encodeURIComponent(cid ?? '')}/sdk?lang=ts${version ? `&version=${version}` : ''}`;
  const sdkLink = `<a href="${esc(sdkHref)}" download="${esc(cid ?? '')}${version ? `.v${version}` : ''}.ts" title="Typed, zero-dependency client generated from this interface">TypeScript client ⬇</a>`;
  const head = version
    ? `<div class="summary"><span>Interface at <strong>v${version}</strong></span>
         <span class="muted">·</span><span class="muted">observed ${fmtDate(iface.observed_at as string)}</span>
         <span class="muted">·</span><a href="#" data-action="show-current">show current</a>
         <span class="muted">·</span>${sdkLink}</div>`
    : `<div class="muted" style="padding:.4rem .6rem">${(i.functions||[]).length} functions · ${(i.events||[]).length} events · ${typeRows(i).length} types${iface.fetched_at ? ' · fetched ' + fmtDate(iface.fetched_at as string) : ''} · ${sdkLink}</div>`;
  const section = (label: string, col: string, rows: string) =>
    rows ? `<div style="height:.6rem"></div><table><thead><tr><th>${label}</th><th>${col}</th></tr></thead><tbody>${rows}</tbody></table>` : '';

  return (head +
     (fns ? `<table><thead><tr><th>Function</th><th>Signature</th></tr></thead><tbody>${fns}</tbody></table>` : '') +
     section('Event', 'Schema', evs) +
     section('Type', 'Definition', tys)) ||
    '<div class="empty">No interface indexed (Stellar Asset Contracts have none).</div>';
}

function diffLines(diff: VersionDiff): string {
  const out: string[] = [];
  for (const [kind, sec] of [['function', diff.functions], ['event', diff.events], ['type', diff.types]]) {
    if (!sec) continue;
    for (const sig of (sec as DiffSection).removed || []) out.push(`<li class="rm">− removed ${kind} ${esc(sig)}</li>`);
    for (const it of (sec as DiffSection).changed || []) {
      out.push(`<li class="ch">~ changed ${kind} ${esc(it.name)}</li>`);
      out.push(`<li class="rm sub">− ${esc(it.from)}</li>`);
      out.push(`<li class="add sub">+ ${esc(it.to)}</li>`);
    }
    for (const sig of (sec as DiffSection).added || []) out.push(`<li class="add">+ added ${kind} ${esc(sig)}</li>`);
  }
  return out.length
    ? `<ul class="changes">${out.join('')}</ul>`
    : '<div class="tl-note">Interface unchanged — code-only upgrade.</div>';
}

export function renderVersionItem(v: VersionInfo): string {
  const isBaseline = v.version === 1;
  const dot = v.breaking ? 'crit' : isBaseline ? '' : 'good';
  const badge = v.breaking
    ? '<span class="badge crit">breaking</span>'
    : isBaseline
      ? '<span class="badge mute">baseline</span>'
      : '<span class="badge good">compatible</span>';

  let body;
  if (isBaseline) {
    body = '<div class="tl-note">First interface observed — the baseline this history is measured from, not an upgrade.</div>';
  } else if (!v.diff) {
    body = '<div class="tl-note">Upgraded, but the previous interface could not be re-parsed — no diff available.</div>';
  } else {
    body = diffLines(v.diff);
  }

  const prev = v.previous_wasm_hash ? ` ← ${esc(short(v.previous_wasm_hash, 6))}` : '';
  return `<li class="tl-item">
    <span class="tl-dot ${dot}"></span>
    <div class="tl-head">
      <span class="ver">v${v.version}</span>
      ${badge}
      <span class="tl-when">${fmtDate(v.observed_at)}</span>
      <a href="#" data-action="view-version" data-version="${Number(v.version)}" title="Show the full interface at this version">interface</a>
    </div>
    <div class="tl-hash" title="${esc(v.wasm_hash || '')}">wasm ${esc(short(v.wasm_hash || '—', 6))}${prev}</div>
    ${body}
  </li>`;
}

export function renderUpgrades(versions: VersionInfo[]): string {
  const vs = versions || [];
  if (!vs.length) return '<div class="empty">No interface history for this contract.</div>';

  const upgrades = vs.filter(v => v.version > 1).length;
  const breaking = vs.filter(v => v.breaking).length;
  const summary = upgrades === 0
    ? '<span>No upgrades observed — this contract\'s interface hasn\'t changed since indexing began.</span>'
    : `<span><strong>${fmt(upgrades)}</strong> upgrade${upgrades === 1 ? '' : 's'} observed</span>
       <span class="muted">·</span>
       <span>${breaking ? `<span class="badge crit">${fmt(breaking)} breaking</span>` : '<span class="badge good">none breaking</span>'}</span>`;

  return `<div class="summary">${summary}</div>
     <ol class="timeline">${vs.map(v => renderVersionItem(v)).join('')}</ol>`;
}

// --- Events filter bar (#849) ------------------------------------------------

/** ISO timestamp -> value for <input type="datetime-local"> in local time. */
function toLocalInput(iso: string | undefined): string {
  if (!iso) return '';
  const d = new Date(iso);
  if (isNaN(d.getTime())) return '';
  const p = (n: number) => String(n).padStart(2, '0');
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}T${p(d.getHours())}:${p(d.getMinutes())}`;
}

/**
 * Filter form above the events table. `names` are the event names from the
 * contract's interface, offered as suggestions; any name can still be typed.
 * Submit and the Clear button are handled by delegates on #detail in main.ts.
 */
export function eventFilterBar(f: EventFilters, names: string[]): string {
  const opts = names.map(n => `<option value="${esc(n)}"></option>`).join('');
  return `<form id="eventFilters" class="rowbar filters" autocomplete="off">
    <label>Event <input name="event_name" list="eventNames" size="12" placeholder="any" value="${esc(f.event_name ?? '')}" /></label>
    <datalist id="eventNames">${opts}</datalist>
    <label>Ledger <input name="from_ledger" type="number" min="0" step="1" placeholder="from" value="${esc(f.from_ledger ?? '')}" /></label>
    <label>– <input name="to_ledger" type="number" min="0" step="1" placeholder="to" value="${esc(f.to_ledger ?? '')}" /></label>
    <label>Time <input name="since" type="datetime-local" value="${esc(toLocalInput(f.since))}" /></label>
    <label>– <input name="until" type="datetime-local" value="${esc(toLocalInput(f.until))}" /></label>
    <button type="submit">Apply</button>
    <button type="button" data-action="clear-filters">Clear</button>
  </form>`;
}

// --- State history (#849) ------------------------------------------------------

export function renderState(versions: Array<{ ledger: number; storage: unknown; captured_at: string }>, idx: number): string {
  const v = versions[idx];
  if (!v) return '<div class="empty">No state snapshots (enable STATE_INDEXING on the indexer).</div>';
  const picker = versions.length > 1
    ? `<label>Snapshot <select id="stateVersion">${versions.map((s, i) =>
        `<option value="${i}"${i === idx ? ' selected' : ''}>ledger ${fmt(s.ledger)}${i === 0 ? ' (latest)' : ''}</option>`).join('')}</select></label>`
    : '';
  return `<div class="rowbar muted">${picker}<span>Instance storage @ ledger ${fmt(v.ledger)} · captured ${esc(v.captured_at)}</span></div>
    <pre>${esc(JSON.stringify(v.storage, null, 2))}</pre>`;
}

// --- Holders / data keys (#851) ----------------------------------------------

const STRKEY = /^[GC][A-Z2-7]{55}$/;

/**
 * Render a decoded contract value compactly. Stellar addresses get the same
 * middle-ellipsis link as everywhere else (full value in the tooltip), so two
 * keys that differ only in the holder address never look the same.
 */
function renderJson(v: unknown): string {
  if (typeof v === 'string') {
    if (STRKEY.test(v)) return seLink(v[0] === 'C' ? 'contract' : 'account', v, 6);
    return esc(JSON.stringify(v));
  }
  if (Array.isArray(v)) return '[' + v.map(renderJson).join(', ') + ']';
  if (v && typeof v === 'object') {
    return '{' + Object.entries(v as Record<string, unknown>)
      .map(([k, x]) => `${esc(JSON.stringify(k))}: ${renderJson(x)}`).join(', ') + '}';
  }
  return esc(JSON.stringify(v) ?? 'null');
}

function copyButton(text: string, title: string): string {
  return `<button type="button" class="copy" data-copy="${esc(text)}" title="${esc(title)}">Copy</button>`;
}

/** Values longer than this are clamped to a few lines with an Expand toggle. */
const CLAMP_AT = 160;

export function renderHolders(rows: DataEntry[]): string {
  return table(rows as unknown as Array<Record<string, unknown>>, [
    { label: 'Holder / key', render: r => {
      const e = r as unknown as DataEntry;
      const full = JSON.stringify(e.key);
      const hash = e.ledger_key_hash || e.key_hash;
      return `<div class="key"><code title="${esc(full)}">${renderJson(e.key)}</code> ${copyButton(full, 'Copy the full key')}</div>`
        + (hash ? `<div class="keyhash muted" title="${esc(hash)}">hash <code>${esc(short(hash, 6))}</code></div>` : '');
    } },
    { label: 'Value', render: r => {
      const s = JSON.stringify((r as unknown as DataEntry).value) ?? 'null';
      if (s.length <= CLAMP_AT) return `<code>${esc(s)}</code>`;
      return `<div class="clamp"><code>${esc(s)}</code></div>
        <button type="button" class="linkish" data-action="toggle-clamp">Expand</button> ${copyButton(s, 'Copy the full value')}`;
    } },
    { label: 'Ledger', key: 'ledger' },
  ]);
}

export function moreKeysControl(show: boolean): string {
  return show ? '<div class="loadmore"><button id="moreKeysBtn" type="button">Show more keys</button></div>' : '';
}

// --- Single event (#849) -------------------------------------------------------

export function renderEvent(e: EventRecord): string {
  const parts: string[] = [];
  if (e.contract_id) parts.push(`contract ${routeLink('contract', e.contract_id, `<code>${esc(short(e.contract_id, 8))}</code>`)}`);
  parts.push(`ledger ${fmt(e.ledger)}`);
  if (e.tx_hash) parts.push(`tx ${routeLink('tx', e.tx_hash, `<code>${esc(short(e.tx_hash, 8))}</code>`)}`);
  return `<div class="summary"><span class="pill">${esc(e.event_name ?? e.event_type)}</span>${parts.map(p => `<span>${p}</span>`).join('<span class="muted">·</span>')}</div>
    <pre>${esc(JSON.stringify(e, null, 2))}</pre>`;
}
