import { test, expect } from '@playwright/test';
import { PAGE, C1, HOLDER_A, HOLDER_B, fixtures, json, stubApi } from './fixtures';

// Issue #851: Holders keys used to be cut to 28 characters of JSON, so keys for
// different holders looked identical and nothing could be copied.

const HOLDERS = `${PAGE}#contract=${C1}&tab=holders`;

test.describe('Holders tab (#851)', () => {
  test.beforeEach(async ({ page }) => {
    // Capture clipboard writes instead of touching the real clipboard.
    await page.addInitScript(() => {
      const w = window as unknown as { __copied: string | null };
      w.__copied = null;
      Object.defineProperty(navigator, 'clipboard', {
        configurable: true,
        value: { writeText: async (t: string) => { w.__copied = t; } },
      });
    });
  });

  test('keys for different holders are visually distinct', async ({ page }) => {
    await stubApi(page);
    await page.goto(HOLDERS);
    const keys = page.locator('#detail tbody tr td:first-child .key code');
    await expect(keys).toHaveCount(2);

    const [a, b] = await keys.allInnerTexts();
    expect(a).not.toBe(b);
    // Addresses use the middle-ellipsis link with the full address on hover.
    await expect(page.locator(`#detail a.ext[title="${HOLDER_A}"]`)).toHaveCount(1);
    await expect(page.locator(`#detail a.ext[title="${HOLDER_B}"]`)).toHaveCount(1);
    expect(a).toContain(HOLDER_A.slice(-5));
    expect(b).toContain(HOLDER_B.slice(-5));
  });

  test('hovering a key shows the full value and Copy copies it', async ({ page }) => {
    await stubApi(page);
    await page.goto(HOLDERS);
    const full = JSON.stringify(['Balance', HOLDER_A]);
    const firstKey = page.locator('#detail tbody tr').first();
    await expect(firstKey.locator('.key code')).toHaveAttribute('title', full);

    await firstKey.locator('button.copy').click();
    await expect(firstKey.locator('button.copy')).toHaveText('Copied');
    expect(await page.evaluate(() => (window as unknown as { __copied: string | null }).__copied)).toBe(full);
  });

  test('the key hash is shown, shortened, with the full hash on hover', async ({ page }) => {
    await stubApi(page);
    await page.goto(HOLDERS);
    const hash = page.locator('#detail tbody tr').first().locator('.keyhash');
    const full = fixtures.data.keys[0].ledger_key_hash;
    await expect(hash).toHaveAttribute('title', full);
    await expect(hash).toContainText(full.slice(0, 6));
    await expect(hash).not.toContainText(full);
  });

  test('long values are clamped with an Expand toggle', async ({ page }) => {
    const big = { owners: Array.from({ length: 40 }, (_, i) => `owner-${i}`) };
    await stubApi(page, {
      data: (route) => json(route, { keys: [{ key: ['Config'], value: big, ledger: 1, key_hash: 'f'.repeat(64) }] }),
    });
    await page.goto(HOLDERS);

    const clamp = page.locator('#detail .clamp');
    await expect(clamp).toHaveCount(1);
    await expect(clamp).not.toHaveClass(/open/);
    await page.locator('#detail [data-action="toggle-clamp"]').click();
    await expect(clamp).toHaveClass(/open/);
    await expect(page.locator('#detail [data-action="toggle-clamp"]')).toHaveText('Collapse');
  });

  test('"Show more keys" raises the limit when a full page came back', async ({ page }) => {
    const total = 250;
    await stubApi(page, {
      data: (route, url) => {
        const limit = Number(url.searchParams.get('limit'));
        const n = Math.min(limit, total);
        return json(route, {
          keys: Array.from({ length: n }, (_, i) => ({ key: ['Balance', `holder-${i}`], value: String(i), ledger: 1 })),
        });
      },
    });
    await page.goto(HOLDERS);
    await expect(page.locator('#detail tbody tr')).toHaveCount(200);

    const req = page.waitForRequest((r) => r.url().includes('/data') && r.url().includes('limit=400'));
    await page.locator('#moreKeysBtn').click();
    await req;
    await expect(page.locator('#detail tbody tr')).toHaveCount(total);
    await expect(page.locator('#moreKeysBtn')).toHaveCount(0);
  });
});
