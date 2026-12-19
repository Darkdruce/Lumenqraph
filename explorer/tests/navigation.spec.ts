import { test, expect } from '@playwright/test';
import { PAGE, C1, C2, TX, EVENT_ID, stubApi } from './fixtures';

// Issue #849: event filters, state history, global search, and view state in
// the URL hash so views can be shared. (Load-more paging is in pagination.spec.ts.)

test.describe('filters, search and shareable URLs (#849)', () => {
  test('event filters are sent to the API and kept in the URL', async ({ page }) => {
    await stubApi(page);
    await page.goto(PAGE);
    await expect(page.locator('#detail tbody tr')).toHaveCount(2);

    // Names from the contract's interface are offered as suggestions.
    await expect(page.locator('#eventNames option')).toHaveCount(2);
    await expect(page.locator('#eventNames option[value="mint"]')).toHaveCount(1);

    const form = page.locator('#eventFilters');
    await form.locator('input[name="event_name"]').fill('mint');
    await form.locator('input[name="from_ledger"]').fill('100');
    await form.locator('input[name="to_ledger"]').fill('200');
    const filtered = page.waitForRequest((req) => {
      const u = new URL(req.url());
      return u.pathname.endsWith('/events')
        && u.searchParams.get('event_name') === 'mint'
        && u.searchParams.get('from_ledger') === '100'
        && u.searchParams.get('to_ledger') === '200';
    });
    await form.locator('button[type="submit"]').click();
    await filtered;

    const hash = new URLSearchParams(new URL(page.url()).hash.slice(1));
    expect(hash.get('contract')).toBe(C1);
    expect(hash.get('event_name')).toBe('mint');
    expect(hash.get('from_ledger')).toBe('100');
    expect(hash.get('to_ledger')).toBe('200');

    // Opening the URL again (shared link) restores the same filtered view.
    const again = page.waitForRequest((req) => req.url().includes('/events') && req.url().includes('event_name=mint'));
    await page.reload();
    await again;
    await expect(page.locator('#eventFilters input[name="event_name"]')).toHaveValue('mint');
    await expect(page.locator('#eventFilters input[name="from_ledger"]')).toHaveValue('100');

    // Clear drops the filters from the request and the URL.
    const cleared = page.waitForRequest((req) => req.url().includes('/events') && !req.url().includes('event_name'));
    await page.locator('#eventFilters [data-action="clear-filters"]').click();
    await cleared;
    expect(new URL(page.url()).hash).toBe(`#contract=${C1}`);
  });

  test('a time range is sent as RFC 3339', async ({ page }) => {
    await stubApi(page);
    await page.goto(PAGE);
    await expect(page.locator('#detail tbody tr')).toHaveCount(2);

    await page.locator('#eventFilters input[name="since"]').fill('2026-12-01T10:00');
    const req = page.waitForRequest((r) => r.url().includes('/events') && r.url().includes('since='));
    await page.locator('#eventFilters button[type="submit"]').click();
    const since = new URL((await req).url()).searchParams.get('since') ?? '';
    expect(since).toMatch(/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?Z$/);
  });

  test('a shared URL opens the same contract and tab', async ({ page }) => {
    await stubApi(page);
    const req = page.waitForRequest((r) => r.url().includes(`/contracts/${C2}/transfers`));
    await page.goto(`${PAGE}#contract=${C2}&tab=transfers`);
    await req;
    await expect(page.locator('.tabs button[data-tab="transfers"]')).toHaveClass(/active/);
    await expect(page.locator('#detailTitle')).toContainText(C2);
    await expect(page.locator(`#clist li[data-cid="${C2}"]`)).toHaveClass(/active/);
  });

  test('switching tabs updates the URL, and Back returns to the previous view', async ({ page }) => {
    await stubApi(page);
    await page.goto(PAGE);
    await expect(page.locator('#detail tbody tr')).toHaveCount(2);

    await page.locator('.tabs button[data-tab="holders"]').click();
    await expect(page).toHaveURL(new RegExp(`#contract=${C1}&tab=holders$`));

    await page.goBack();
    await expect(page).toHaveURL(new RegExp(`#contract=${C1}$`));
    await expect(page.locator('.tabs button[data-tab="events"]')).toHaveClass(/active/);
    await expect(page.locator('#detail tbody tr')).toHaveCount(2);
  });

  test('searching a transaction hash shows its events', async ({ page }) => {
    await stubApi(page);
    await page.goto(PAGE);
    await expect(page.locator('#detail tbody tr')).toHaveCount(2);

    const req = page.waitForRequest((r) => r.url().includes(`/transactions/${TX}/events`));
    await page.locator('#search').fill(TX.toUpperCase());
    await page.locator('#search').press('Enter');
    await req;

    await expect(page.locator('#detailTitle')).toContainText(TX);
    await expect(page.locator('#detail tbody tr')).toHaveCount(1);
    await expect(page.locator('#detail tbody')).toContainText('transfer');
    await expect(page).toHaveURL(new RegExp(`#tx=${TX}$`));
  });

  test('searching an event ID shows the event, which links to its contract', async ({ page }) => {
    await stubApi(page);
    await page.goto(PAGE);
    await expect(page.locator('#detail tbody tr')).toHaveCount(2);

    const req = page.waitForRequest((r) => r.url().includes(`/events/${EVENT_ID}`));
    await page.locator('#search').fill(EVENT_ID);
    await page.locator('#searchForm button[type="submit"]').click();
    await req;
    await expect(page.locator('#detail pre')).toContainText(EVENT_ID);

    await page.locator(`#detail a[href="#contract=${C1}"]`).click();
    await expect(page.locator('#detailTitle')).toContainText(C1);
    await expect(page.locator('#detail tbody tr')).toHaveCount(2);
  });

  test('searching a contract ID selects it', async ({ page }) => {
    await stubApi(page);
    await page.goto(PAGE);
    await page.locator('#search').fill(C2);
    await page.locator('#search').press('Enter');
    await expect(page.locator('#detailTitle')).toContainText(C2);
    await expect(page).toHaveURL(new RegExp(`#contract=${C2}$`));
  });

  test('unrecognised search input explains what is accepted', async ({ page }) => {
    await stubApi(page);
    await page.goto(PAGE);
    await page.locator('#search').fill('not-an-id');
    await page.locator('#search').press('Enter');
    await expect(page.locator('#toast')).toContainText('transaction hash');
  });

  test('the state tab can show earlier snapshots', async ({ page }) => {
    await stubApi(page);
    const req = page.waitForRequest((r) => r.url().includes('/state') && r.url().includes('limit=20'));
    await page.goto(`${PAGE}#contract=${C1}&tab=state`);
    await req;
    await expect(page.locator('#detail pre')).toContainText('current-admin');

    await page.locator('#stateVersion').selectOption({ index: 1 });
    await expect(page.locator('#detail pre')).toContainText('previous-admin');
    await expect(page.locator('#detail')).toContainText('ledger 500');
  });
});
