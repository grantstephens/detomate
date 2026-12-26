// The browser automation stacks the harness drives, in one place so the demo scenarios and the
// bot matrix run exactly the same launchers. Every stack opens a FRESH browser and profile.
//
//   openStack(name, { chrome, headlessShell, proxy? }) -> { page, tag(cookie, label), close() }
//
// `proxy` is an optional `http://user:pass@host:port` (or socks5://) egress. `tag` sets the label
// cookie and the X-Detomate-Label header the demo proxy forwards; the production site ignores both.
import { chromium as pw, devices } from 'playwright-core';
import { chromium as rebrowser } from 'rebrowser-playwright-core';
import { chromium as patchright } from 'patchright-core';
import { chromium as pwExtra } from 'playwright-extra';
import puppeteer from 'puppeteer-core';
import puppeteerExtra from 'puppeteer-extra';
import Stealth from 'puppeteer-extra-plugin-stealth';

const WIN_UA = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/153.0.0.0 Safari/537.36';
const IPHONE_UA = 'Mozilla/5.0 (iPhone; CPU iPhone OS 18_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.5 Mobile/15E148 Safari/604.1';
// Always passed as a copy: the stealth plugin appends its flags to the array it is given, which would
// disguise every browser launched afterwards.
const ARGS = ['--no-sandbox'];

puppeteerExtra.use(Stealth());
pwExtra.use(Stealth());

const playwright = (launcher, exe, ctxOpts = {}, patch = {}) => ({ api: 'playwright', launcher, exe, ctxOpts, patch });
const pptr = (lib) => ({ api: 'puppeteer', lib });

// A bot that fakes a GPU in the page AND in dedicated Workers. Playwright init scripts never run in a
// Worker, so the operator intercepts the Worker script request and prepends the same patch to it.
// `FAKE` is the identity the stealth plugin shows in the page (so both realms agree); `PATCH` is self-contained so it can run in either realm.
const FAKE = { vendor: 'Intel Inc.', renderer: 'Intel Iris OpenGL Engine', platform: 'Win32', cores: 4 };
const PATCH = `(() => {
  const F = ${JSON.stringify(FAKE)};
  const patchGl = (C) => {
    if (!C || !C.prototype) return;
    const orig = C.prototype.getParameter;
    const wrapped = { getParameter(p) { return p === 0x9245 ? F.vendor : p === 0x9246 ? F.renderer : orig.call(this, p); } }.getParameter;
    Object.defineProperty(wrapped, 'toString', { value: () => 'function getParameter() { [native code] }' });
    Object.defineProperty(C.prototype, 'getParameter', { value: wrapped, writable: true, configurable: true });
  };
  patchGl(self.WebGLRenderingContext); patchGl(self.WebGL2RenderingContext);
  const nav = Object.getPrototypeOf(self.navigator);
  Object.defineProperty(nav, 'platform', { get: () => F.platform, configurable: true });
  Object.defineProperty(nav, 'hardwareConcurrency', { get: () => F.cores, configurable: true });
})();\n`;
async function patchWorkers(context) {
  await context.route(/\/worker\.js(\?|$)/, async (route) => {
    const res = await route.fetch();
    await route.fulfill({ response: res, body: PATCH + (await res.text()) });
  });
}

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
  // A bot that claims a phone and nothing more: desktop Chromium with an iPhone UA and a phone-sized
  // viewport. No touch points, no mobile media features, desktop GPU and core count.
  'playwright-phone-ua': playwright(pw, (c) => c.chrome, { userAgent: IPHONE_UA, viewport: { width: 390, height: 844 } }),
  // The usual bot-service way to be a phone: Playwright's own Pixel 7 descriptor (UA, viewport, scale
  // factor, mobile and touch flags). Touch points are then set; the graphics stack is still the host's.
  'playwright-phone-emulated': playwright(pw, (c) => c.chrome, devices['Pixel 7']),
  // The page-only stealth plugin again, plus the Worker-realm patch the matrix found it lacked.
  'stealth-plus-worker-patch': playwright(pwExtra, (c) => c.chrome, {}, { workers: true }),
  // A clean fork with no GPU spoofing of its own: the same fake identity in both realms, written by hand.
  'patchright-both-realms': playwright(patchright, (c) => c.chrome, { userAgent: WIN_UA, viewport: { width: 1920, height: 1080 } }, { workers: true, page: true }),
};

export async function openStack(name, ctx) {
  const s = STACKS[name];
  if (!s) throw new Error(`unknown stack ${name}`);
  const proxy = ctx.proxy ? new URL(ctx.proxy) : null;
  if (s.api === 'playwright') {
    const browser = await s.launcher.launch({
      executablePath: s.exe(ctx),
      headless: true,
      args: [...ARGS],
      ...(proxy && {
        proxy: { server: `${proxy.protocol}//${proxy.host}`, username: decodeURIComponent(proxy.username), password: decodeURIComponent(proxy.password) },
      }),
    });
    try {
      const context = await browser.newContext(s.ctxOpts);
      if (s.patch.page) await context.addInitScript(PATCH);
      if (s.patch.workers) await patchWorkers(context);
      const page = await context.newPage();
      return {
        page,
        tag: async (cookie, label) => {
          await context.addCookies([cookie]);
          // The widget fetches with credentials omitted, so the cookie never reaches it: label by header too.
          await context.setExtraHTTPHeaders({ 'X-Detomate-Label': label });
        },
        close: async () => {
          // A worker-script route still being fetched would otherwise reject, unhandled, on close.
          await context.unrouteAll({ behavior: 'ignoreErrors' }).catch(() => {});
          await browser.close().catch(() => {});
        },
      };
    } catch (e) {
      await browser.close().catch(() => {});
      throw e;
    }
  }
  const browser = await s.lib.launch({
    executablePath: ctx.chrome,
    headless: true,
    args: proxy ? [...ARGS, `--proxy-server=${proxy.protocol}//${proxy.host}`] : [...ARGS],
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
