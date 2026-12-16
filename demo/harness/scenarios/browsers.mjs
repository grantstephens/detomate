// Real headless Chromium driven by public automation stacks. Every run is a fresh browser/profile
// with the label cookie set before the first navigation, walking PAGES and submitting the widget
// form. Labelled bot-<stack>: the ground truth is "automation framework", whatever it hides.
import { chromium as pw } from 'playwright-core';
import { chromium as rebrowser } from 'rebrowser-playwright-core';
import { chromium as patchright } from 'patchright-core';
import { chromium as pwExtra } from 'playwright-extra';
import puppeteer from 'puppeteer-core';
import puppeteerExtra from 'puppeteer-extra';
import Stealth from 'puppeteer-extra-plugin-stealth';
import { PAGES, labelCookie, sleep } from '../common.mjs';

const TITLES = /^(Demo site|About|Contact)$/;
const WIN_UA = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/153.0.0.0 Safari/537.36';
const ARGS = ['--no-sandbox'];

// Evaluate that tolerates the navigation the interstitial/widget triggers mid-call.
const safe = async (fn) => { try { return await fn(); } catch { return undefined; } };
const until = async (fn, ms) => {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    const v = await safe(fn);
    if (v) return v;
    await sleep(250);
  }
  return undefined;
};

/** Stack-independent walk; `page` only needs goto/title/evaluate/click/type (same in Playwright and Puppeteer). */
async function walk(page, ctx) {
  for (const path of PAGES) {
    await safe(() => page.goto(ctx.base + path, { waitUntil: 'domcontentloaded', timeout: 25000 }));
    if (!(await until(async () => TITLES.test(await page.title()), 25000))) {
      return { reached: false, note: `blocked at ${path}: ${(await safe(() => page.title())) || 'no title'}` };
    }
    if (path === '/form.html') {
      const filled = await until(() => page.evaluate(() => document.querySelector('input[name=detomate]')?.value), 25000);
      if (!filled) return { reached: false, note: 'widget never filled the field' };
      await page.click('textarea');
      await page.type('textarea', 'hello from the harness');
      await page.click('button[type=submit]');
      const ok = await until(async () => /verified/.test(await page.evaluate(() => document.body.innerText)), 25000);
      if (!ok) return { reached: false, note: 'form not verified' };
    }
  }
  return { reached: true };
}

/** Playwright-API stacks. `launcher` is a chromium object, `exe` the binary, `ctxOpts` for newContext. */
const playwrightStack = (name, launcher, exe, { headless = true, ctxOpts = {} } = {}) => ({
  name,
  label: `bot-${name}`,
  async run(ctx) {
    const browser = await launcher.launch({ executablePath: exe(ctx), headless, args: ARGS });
    try {
      const context = await browser.newContext(ctxOpts);
      await context.addCookies([labelCookie(ctx)]);
      // The widget fetches with credentials omitted, so the cookie never reaches it: label by header too.
      await context.setExtraHTTPHeaders({ 'X-Detomate-Label': ctx.label });
      return await walk(await context.newPage(), ctx);
    } finally {
      await browser.close().catch(() => {});
    }
  },
});

/** Puppeteer-API stacks. `lib` is puppeteer or puppeteer-extra. */
const puppeteerStack = (name, lib) => ({
  name,
  label: `bot-${name}`,
  async run(ctx) {
    const browser = await lib.launch({ executablePath: ctx.chrome, headless: true, args: ARGS });
    try {
      const page = await browser.newPage();
      await page.setCookie(labelCookie(ctx));
      await page.setExtraHTTPHeaders({ 'X-Detomate-Label': ctx.label });
      return await walk(page, ctx);
    } finally {
      await browser.close().catch(() => {});
    }
  },
});

puppeteerExtra.use(Stealth());
pwExtra.use(Stealth());

export default [
  // Default Playwright: old headless (chrome-headless-shell), HeadlessChrome UA, no tweaks.
  playwrightStack('playwright-headless-shell', pw, (c) => c.headlessShell),
  // Same API on full Chrome in the new headless mode (still advertises HeadlessChrome).
  playwrightStack('playwright-new-headless', pw, (c) => c.chrome),
  // Lazy "stealth": only the UA string and a desktop viewport are faked; everything else is stock.
  playwrightStack('playwright-spoofed-ua', pw, (c) => c.chrome, {
    ctxOpts: { userAgent: WIN_UA, viewport: { width: 1920, height: 1080 } },
  }),
  puppeteerStack('puppeteer-headless', puppeteer),
  // puppeteer-extra with the full stealth evasions bundle.
  puppeteerStack('puppeteer-stealth', puppeteerExtra),
  // playwright-extra with the same stealth plugin ported to Playwright.
  playwrightStack('playwright-extra-stealth', pwExtra, (c) => c.chrome),
  // Playwright fork that patches the Runtime.enable CDP leak.
  playwrightStack('rebrowser-playwright', rebrowser, (c) => c.chrome),
  // Playwright fork with CDP-leak and automation-flag patches.
  playwrightStack('patchright', patchright, (c) => c.chrome),
];
