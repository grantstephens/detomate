// Real headless Chromium driven by public automation stacks. Every run is a fresh browser/profile
// with the label cookie set before the first navigation, walking PAGES and submitting the widget
// form. Labelled bot-<stack>: the ground truth is "automation framework", whatever it hides.
import { STACKS, openStack } from '../lib/stacks.mjs';
import { PAGES, labelCookie, sleep } from '../common.mjs';

const TITLES = /^(Demo site|About|Contact)$/;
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

/** One scenario per stack in lib/stacks.mjs (see there for what each one is). */
export default Object.keys(STACKS).map((name) => ({
  name,
  label: `bot-${name}`,
  async run(ctx) {
    const stack = await openStack(name, ctx);
    try {
      await stack.tag(labelCookie(ctx), ctx.label);
      return await walk(stack.page, ctx);
    } finally {
      await stack.close();
    }
  },
}));
