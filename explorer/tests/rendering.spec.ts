import { test, expect } from '@playwright/test';
import {
  PAGE, C1, C2, HOSTILE, TX, fixtures, page as envelope, event, json, stubApi, watchCsp, cspViolations,
} from './fixtures';

// Issue #852: these tests stub every endpoint the explorer calls and assert on
// what it renders: data, tab switching, errors, empty states and escaping.
// The suite is served by scripts/serve.mjs with the API's CSP, so a blocked
// inline handler or inline script shows up here too.

const tab = (name: string) => `.tabs button[data-tab="${name}"]`;

test.describe('rendering API data (#852)', () => {
  test('health KPIs and the contract list come from the API', async ({ page }) => {
    await stubApi(page);
    await page.goto(PAGE);

    await expect(page.locator('#kLag')).toHaveText('3');
    await expect(page.locator('#kProcessed')).toHaveText('1,000');
    await expect(page.locator('#kTip')).toHaveText('1,003');
    await expect(page.locator('#statusText')).toHaveText('healthy · testnet');

    const items = page.locator('#clist li[data-cid]');
    await expect(items).toHaveCount(2);
    await expect(items.first()).toContainText(C1.slice(0, 10));
    await expect(items.first()).toContainText('42 events');
    await expect(items.nth(1)).toContainText(C2.slice(0, 10));
    // The first contract is selected automatically.
    await expect(items.first()).toHaveClass(/active/);
    await expect(page.locator('#detailTitle')).toContainText(C1);
  });

  test('events tab renders rows from the Page envelope', async ({ page }) => {
    // Fails if the explorer iterates the envelope instead of page.data (#636).
    await stubApi(page);
    await page.goto(PAGE);

    const rows = page.locator('#detail tbody tr');
    await expect(rows).toHaveCount(2);
    await expect(rows.nth(0)).toContainText('transfer');
    await expect(rows.nth(0)).toContainText('120');
    await expect(rows.nth(1)).toContainText('mint');
  });

  test('switching tabs renders each tab\'s data', async ({ page }) => {
    await stubApi(page);
    await page.goto(PAGE);
    await expect(page.locator('#detail tbody tr')).toHaveCount(2);

    await page.locator(tab('transfers')).click();
    await expect(page.locator(tab('transfers'))).toHaveClass(/active/);
    await expect(page.locator('#detail tbody tr')).toHaveCount(1);
    await expect(page.locator('#detail tbody')).toContainText('900');

    await page.locator(tab('state')).click();
    await expect(page.locator('#detail pre')).toContainText('current-admin');

    await page.locator(tab('holders')).click();
    await expect(page.locator('#detail tbody tr')).toHaveCount(2);

    await page.locator(tab('interface')).click();
    await expect(page.locator('#detail')).toContainText('balance(id: address) -> i128');

    await page.locator(tab('upgrades')).click();
    await expect(page.locator('#detail .timeline .tl-item')).toHaveCount(2);
    await expect(page.locator('#detail')).toContainText('1 breaking');
  });

  test('a slow tab does not overwrite the tab the user switched to', async ({ page }) => {
    let releaseTransfers: () => void = () => {};
    const transfersHeld = new Promise<void>((r) => { releaseTransfers = r; });
    await stubApi(page, {
      transfers: async (route) => { await transfersHeld; await json(route, fixtures.transfers); },
    });
    await page.goto(PAGE);
    await expect(page.locator('#detail tbody tr')).toHaveCount(2);

    await page.locator(tab('transfers')).click();
    await page.locator(tab('state')).click();
    await expect(page.locator('#detail pre')).toContainText('current-admin');
    releaseTransfers();
    // Give the late transfers response time to arrive; the state view must stay.
    await page.waitForTimeout(300);
    await expect(page.locator('#detail pre')).toContainText('current-admin');
  });
});

test.describe('errors and empty states (#852)', () => {
  for (const [status, message] of [[401, 'invalid API key'], [429, 'rate limit exceeded'], [500, 'internal error']] as const) {
    test(`HTTP ${status} from the API shows one banner with the server's message`, async ({ page }) => {
      await stubApi(page, {
        contracts: (route) => json(route, { code: 'x', error: message }, status, status === 429 ? { 'Retry-After': '30' } : {}),
      });
      await page.goto(PAGE);

      const banner = page.locator('#apiBanner');
      await expect(banner).toBeVisible();
      await expect(banner).toContainText(message);
      if (status === 429) await expect(banner).toContainText('retrying in 30 s');
      // The banner replaces the error toast (#850).
      await expect(page.locator('#toast')).not.toHaveClass(/show/);
    });
  }

  test('a failing tab shows the error in the detail pane', async ({ page }) => {
    await stubApi(page, { events: (route) => json(route, { error: 'events table unavailable' }, 500) });
    await page.goto(PAGE);
    await expect(page.locator('#detail .empty')).toHaveText('events table unavailable');
  });

  test('empty lists show empty states', async ({ page }) => {
    await stubApi(page, {
      contracts: (route) => json(route, envelope([])),
      events: (route) => json(route, envelope([])),
      state: (route) => json(route, { versions: [] }),
      data: (route) => json(route, { keys: [] }),
    });
    await page.goto(PAGE);
    await expect(page.locator('#clist')).toContainText('No contracts indexed yet.');
    await expect(page.locator('#detail .empty')).toContainText('No contract selected');

    await page.goto(`${PAGE}#contract=${C1}`);
    await expect(page.locator('#detail .empty')).toHaveText('Nothing here yet.');
    await page.locator(tab('state')).click();
    await expect(page.locator('#detail .empty')).toContainText('No state snapshots');
    await page.locator(tab('holders')).click();
    await expect(page.locator('#detail .empty')).toHaveText('Nothing here yet.');
  });
});

test.describe('escaping (#852)', () => {
  test('hostile strings from the API render as text', async ({ page }) => {
    await stubApi(page, {
      events: (route) => json(route, envelope([event(120, HOSTILE, { decoded_value: { memo: HOSTILE } })])),
      data: (route) => json(route, { keys: [{ key: ['Balance', HOSTILE], value: HOSTILE, ledger: 1, key_hash: 'e'.repeat(64) }] }),
      tx: (route) => json(route, { tx_hash: TX, count: 1, ...envelope([event(120, HOSTILE, { contract_id: HOSTILE })]) }),
    });
    await page.goto(PAGE);

    await expect(page.locator('#detail .pill').first()).toHaveText(HOSTILE);
    await expect(page.locator('#detail tbody')).toContainText(`"memo":${JSON.stringify(HOSTILE)}`);

    await page.locator(tab('holders')).click();
    await expect(page.locator('#detail tbody tr')).toHaveCount(1);
    // Quotes are escaped inside attributes too: the copy payload is the exact key.
    await expect(page.locator('#detail button.copy').first())
      .toHaveAttribute('data-copy', JSON.stringify(['Balance', HOSTILE]));

    await page.goto(`${PAGE}#tx=${TX}`);
    await expect(page.locator('#detail .pill').first()).toHaveText(HOSTILE);

    await expect(page.locator('#detail img, #detail script')).toHaveCount(0);
    expect(await page.evaluate(() => (window as unknown as { __xss?: number }).__xss)).toBeUndefined();
  });
});

test.describe('Content-Security-Policy (#852)', () => {
  test('the explorer runs under the API\'s CSP without violations', async ({ page }) => {
    await watchCsp(page);
    await stubApi(page);
    const response = await page.goto(PAGE);
    expect(response?.headers()['content-security-policy']).toContain("script-src 'self'");

    await expect(page.locator('#detail tbody tr')).toHaveCount(2);
    for (const name of ['transfers', 'state', 'holders', 'interface', 'upgrades']) {
      await page.locator(tab(name)).click();
      await expect(page.locator(tab(name))).toHaveClass(/active/);
      await expect(page.locator('#detail')).not.toContainText('Loading…');
    }

    // These links used inline onclick handlers, which the CSP blocks.
    await page.locator('#detail a[data-action="view-version"]').first().click();
    await expect(page.locator('#detail')).toContainText('legacy_fn');
    await page.locator('#detail a[data-action="show-current"]').click();
    await expect(page.locator('#detail')).toContainText('balance(id: address) -> i128');

    expect(await cspViolations(page)).toEqual([]);
  });
});
