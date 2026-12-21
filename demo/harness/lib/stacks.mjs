// The browser automation stacks the harness drives, in one place so the demo scenarios and the
// bot matrix run exactly the same launchers. Every stack opens a FRESH browser and profile.
//
//   openStack(name, { chrome, headlessShell, proxy? }) -> { page, tag(cookie, label), close() }
//
// `proxy` is an optional `http://user:pass@host:port` (or socks5://) egress. `tag` sets the label
// cookie and the X-Detomate-Label header the demo proxy forwards; the production site ignores both.
import { chromium as pw } from 'playwright-core';
import { chromium as rebrowser } from 'rebrowser-playwright-core';
import { chromium as patchright } from 'patchright-core';
import { chromium as pwExtra } from 'playwright-extra';
import puppeteer from 'puppeteer-core';
import puppeteerExtra from 'puppeteer-extra';
import Stealth from 'puppeteer-extra-plugin-stealth';

const WIN_UA = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/153.0.0.0 Safari/537.36';
const ARGS = ['--no-sandbox'];

puppeteerExtra.use(Stealth());
pwExtra.use(Stealth());

const playwright = (launcher, exe, ctxOpts = {}) => ({ api: 'playwright', launcher, exe, ctxOpts });
const pptr = (lib) => ({ api: 'puppeteer', lib });

export const STACKS = {
  // Default Playwright: old headless (chrome-headless-shell), HeadlessChrome UA, no tweaks.
  'playwright-headless-shell': playwright(pw, (c) => c.headlessShell),
  // Same API on full Chrome in the new headless mode (still advertises HeadlessChrome).
  'playwright-new-headless': playwright(pw, (c) => c.chrome),
  // Lazy "stealth": only the UA string and a desktop viewport are faked; everything else is stock.
  'playwright-spoofed-ua': playwright(pw, (c) => c.chrome, { userAgent: WIN_UA, viewport: { width: 1920, height: 1080 } }),
  'puppeteer-headless': pptr(puppeteer),
  // puppeteer-extra with the full stealth evasions bundle.
  'puppeteer-stealth': pptr(puppeteerExtra),
  // playwright-extra with the same stealth plugin ported to Playwright.
  'playwright-extra-stealth': playwright(pwExtra, (c) => c.chrome),
  // Playwright fork that patches the Runtime.enable CDP leak.
  'rebrowser-playwright': playwright(rebrowser, (c) => c.chrome),
  // Playwright fork with CDP-leak and automation-flag patches.
  patchright: playwright(patchright, (c) => c.chrome),
  // The two forks above still announce HeadlessChrome. Add the lazy UA and viewport override, to
  // see whether the UA string was all that was holding them back.
  'rebrowser-spoofed-ua': playwright(rebrowser, (c) => c.chrome, { userAgent: WIN_UA, viewport: { width: 1920, height: 1080 } }),
  'patchright-spoofed-ua': playwright(patchright, (c) => c.chrome, { userAgent: WIN_UA, viewport: { width: 1920, height: 1080 } }),
};

export async function openStack(name, ctx) {
  const s = STACKS[name];
  if (!s) throw new Error(`unknown stack ${name}`);
  const proxy = ctx.proxy ? new URL(ctx.proxy) : null;
  if (s.api === 'playwright') {
    const browser = await s.launcher.launch({
      executablePath: s.exe(ctx),
      headless: true,
      args: ARGS,
      ...(proxy && {
        proxy: { server: `${proxy.protocol}//${proxy.host}`, username: decodeURIComponent(proxy.username), password: decodeURIComponent(proxy.password) },
      }),
    });
    try {
      const context = await browser.newContext(s.ctxOpts);
      const page = await context.newPage();
      return {
        page,
        tag: async (cookie, label) => {
          await context.addCookies([cookie]);
          // The widget fetches with credentials omitted, so the cookie never reaches it: label by header too.
          await context.setExtraHTTPHeaders({ 'X-Detomate-Label': label });
        },
        close: () => browser.close().catch(() => {}),
      };
    } catch (e) {
      await browser.close().catch(() => {});
      throw e;
    }
  }
  const browser = await s.lib.launch({
    executablePath: ctx.chrome,
    headless: true,
    args: proxy ? [...ARGS, `--proxy-server=${proxy.protocol}//${proxy.host}`] : ARGS,
  });
  try {
    const page = await browser.newPage();
    if (proxy?.username) await page.authenticate({ username: decodeURIComponent(proxy.username), password: decodeURIComponent(proxy.password) });
    return {
      page,
      tag: async (cookie, label) => {
        await page.setCookie(cookie);
        await page.setExtraHTTPHeaders({ 'X-Detomate-Label': label });
      },
      close: () => browser.close().catch(() => {}),
    };
  } catch (e) {
    await browser.close().catch(() => {});
    throw e;
  }
}
