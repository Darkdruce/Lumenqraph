import { test, expect } from '@playwright/test';
import { PAGE, fixtures, json, stubApi, setHidden } from './fixtures';

// Issue #850: polling stops in hidden tabs, backs off after repeated failures,
// honours Retry-After, and reports failures with one banner instead of toasts.
// The page clock is faked, so these tests advance time instead of waiting.

test.describe('polling (#850)', () => {
  test('a hidden tab makes no requests and resumes when visible', async ({ page }) => {
    await page.clock.install();
    let requests = 0;
    await stubApi(page, {
      health: (route) => { requests++; return json(route, fixtures.health); },
      contracts: (route) => { requests++; return json(route, fixtures.contracts); },
    });
    await page.goto(PAGE);
    await expect(page.locator('#statusText')).toHaveText('healthy · testnet');
    await expect(page.locator('#clist li[data-cid]')).toHaveCount(2);
    const before = requests;

    await setHidden(page, true);
    await page.clock.runFor(5 * 60_000);
    expect(requests).toBe(before);

    await setHidden(page, false);
    await expect.poll(() => requests).toBeGreaterThan(before);
  });

  test('after three consecutive failures the interval grows; one banner, no toasts', async ({ page }) => {
    await page.clock.install();
    let health = 0;
    await stubApi(page, {
      health: (route) => { health++; return json(route, { error: 'database down' }, 503); },
    });
    await page.goto(PAGE);
    const banner = page.locator('#apiBanner');

    // Failures 1 and 2 keep the normal 10 s interval.
    await expect(banner).toContainText('database down (1 failed attempt) — retrying in 10 s');
    await page.clock.runFor(10_000);
    await expect(banner).toContainText('(2 failed attempts) — retrying in 10 s');
    await page.clock.runFor(10_000);
    // From the third failure on, the wait doubles.
    await expect(banner).toContainText('(3 failed attempts) — retrying in 20 s');
    expect(health).toBe(3);

    await page.clock.runFor(10_000);
    expect(health).toBe(3);
    await page.clock.runFor(10_000);
    await expect(banner).toContainText('(4 failed attempts) — retrying in 40 s');
    expect(health).toBe(4);

    await expect(page.locator('#toast')).not.toHaveClass(/show/);
    await expect(banner).toHaveCount(1);
  });

  test('Retry-After is honoured', async ({ page }) => {
    await page.clock.install();
    let health = 0;
    await stubApi(page, {
      health: (route) => { health++; return json(route, { error: 'rate limit exceeded' }, 429, { 'Retry-After': '60' }); },
    });
    await page.goto(PAGE);
    await expect(page.locator('#apiBanner')).toContainText('retrying in 1 min');

    await page.clock.runFor(30_000);
    expect(health).toBe(1);
    await page.clock.runFor(30_000);
    await expect.poll(() => health).toBe(2);
  });

  test('the banner goes away when the API recovers', async ({ page }) => {
    await page.clock.install();
    let fail = true;
    await stubApi(page, {
      health: (route) => fail ? json(route, { error: 'database down' }, 503) : json(route, fixtures.health),
    });
    await page.goto(PAGE);
    await expect(page.locator('#apiBanner')).toBeVisible();

    fail = false;
    await page.clock.runFor(10_000);
    await expect(page.locator('#apiBanner')).toBeHidden();
    await expect(page.locator('#statusText')).toHaveText('healthy · testnet');
  });

  test('polling does not rebuild an unchanged contract list', async ({ page }) => {
    await page.clock.install();
    let health = 0;
    let contracts = 0;
    await stubApi(page, {
      // A changing ledger number shows when each poll has been handled.
      health: (route) => { health++; return json(route, { ...fixtures.health, last_processed_ledger: 1000 + health }); },
      contracts: (route) => { contracts++; return json(route, fixtures.contracts); },
    });
    await page.goto(PAGE);
    await expect(page.locator('#clist li[data-cid]')).toHaveCount(2);
    await expect(page.locator('#kProcessed')).toHaveText('1,001');
    // Tag the rendered node; a full re-render would drop the tag.
    await page.locator('#clist li[data-cid]').first().evaluate((li) => li.setAttribute('data-probe', '1'));

    // Two plain polls, then the third also refreshes /contracts.
    await page.clock.runFor(10_000);
    await expect(page.locator('#kProcessed')).toHaveText('1,002');
    await page.clock.runFor(10_000);
    await expect(page.locator('#kProcessed')).toHaveText('1,003');
    const refreshed = page.waitForResponse(/\/contracts(\?.*)?$/);
    await page.clock.runFor(10_000);
    await refreshed;
    await expect(page.locator('#kProcessed')).toHaveText('1,004');
    expect(contracts).toBe(2);

    await page.waitForTimeout(200);
    await expect(page.locator('#clist li[data-probe="1"]')).toHaveCount(1);
  });
});
