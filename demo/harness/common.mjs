// Shared helpers for harness scenarios. Scenario contract:
//   export default [{ name, label, run(ctx) -> Promise<{reached: boolean, note?: string}> }, ...]
// `label` (^[\w.-]{1,64}$) is the ground truth written into the record-mode lines: the demo proxy
// forwards the `dlabel` cookie as `X-Detomate-Label`, so every request of a run must carry
// `Cookie: dlabel=<label>` (browsers: `labelCookie(ctx)`; raw HTTP: `ctx.cookie`).
import { homedir } from 'node:os';
import { join } from 'node:path';

const PW = join(homedir(), '.cache', 'ms-playwright');
export const CHROME = join(PW, 'chromium-1243', 'chrome-linux64', 'chrome');
export const HEADLESS_SHELL = join(PW, 'chromium_headless_shell-1243', 'chrome-headless-shell-linux64', 'chrome-headless-shell');

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** A browser-ish cookie object for `context.addCookies` / `page.setCookie`. */
export const labelCookie = (ctx) => ({ name: 'dlabel', value: ctx.label, domain: new URL(ctx.base).hostname, path: '/' });

/** True when an HTML document is the demo site (not an interstitial, refusal or error page). */
export const isDemoSite = (html) => /<title>(Demo site|About|Contact)<\/title>/.test(html);

/** Pages every browser scenario should walk: home, then the widget form, then about. */
export const PAGES = ['/', '/form.html', '/about.html'];
