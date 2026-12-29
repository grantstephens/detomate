// The challenge document of the Turnstile-compatible API (docs/contracts/shadow.md, section 3): runs the widget
// flow of loader.js and posts the token of whatever terminal reply arrives to the embedding page (api.js).
import { browserEnv, run } from './loader.js';

/** The embedding page's origin, for `postMessage`; `*` when the browser does not tell (the token is single-use and bound to the hostname). */
function embedderOrigin(win) {
  const ancestor = win.location.ancestorOrigins?.[0];
  if (ancestor && ancestor !== 'null') return ancestor;
  try {
    const origin = new URL(win.document.referrer).origin;
    if (origin !== 'null') return origin;
  } catch (_e) {
    // No referrer.
  }
  return '*';
}

/**
 * Run the flow for the frame document `win`, loaded from `url`. Resolves like `run`: to the terminal
 * `next`, or `failed`.
 */
export function boot(win, env, url) {
  const q = new URLSearchParams(win.location.search);
  const doc = env.document;
  const target = embedderOrigin(win);
  const post = (message) => win.parent.postMessage({ detomate: 1, id: q.get('id') || '', ...message }, target);
  const api = new URL('../', url);
  post({ type: 'ready' }); // the frame loaded: api.js stops waiting for it

  // The document is small and fixed: keep the status line and a retry button inside 65 px.
  doc.body.setAttribute('style', 'margin:0;padding:8px;font:14px/1.4 system-ui,sans-serif');
  const line = doc.querySelector('[role="status"]');
  line.setAttribute('style', 'margin:0');
  let button = null;
  const ui = {
    stage() {},
    status(text) {
      if (button) button.remove();
      button = null;
      line.textContent = text;
    },
    retry(text, onRetry, code) {
      ui.status(text);
      button = doc.createElement('button');
      button.setAttribute('type', 'button');
      button.textContent = 'Try again';
      button.addEventListener('click', onRetry);
      line.parentNode.insertBefore(button, line.nextSibling);
      post({ type: 'error', code });
    },
  };

  const cfg = {
    mode: 'widget',
    api: api.href.replace(/\/$/, ''),
    origin: api.origin,
    credentials: 'omit',
    anchor: null,
    // The service signs when and to whom it served this document; it goes back with `start`.
    stamp: doc.querySelector('meta[name="detomate-stamp"]')?.getAttribute('content') || undefined,
    turnstile: {
      sitekey: q.get('sitekey') || '',
      host: q.get('host') || '',
      action: q.get('action') || '',
      cdata: q.get('cdata') || '',
    },
    reply(next) {
      if (typeof next.response !== 'string') {
        ui.retry('The check did not complete.', () => run(cfg, env, ui), 'bad_response');
        return 'failed';
      }
      const would = next.next === 'pass' ? 'pass' : 'refuse';
      // A shadow site refuses nothing, and the frame cannot tell: never claim a refusal here.
      ui.status(would === 'pass' ? 'Verified.' : 'Check complete.');
      post({ type: 'token', token: next.response, would });
      return next.next;
    },
  };
  return run(cfg, env, ui);
}

if (typeof window !== 'undefined') boot(window, browserEnv(import.meta.url), import.meta.url);
