// Turnstile-compatible browser API (docs/contracts/shadow.md, section 3). Classic script: no dependencies,
// writes no cookie, uses no storage, never throws into the host page. It runs no check itself: each widget is
// an iframe on the service (`turnstile/v0/frame`, see frame.js) that posts its token back.
//   default                   window.turnstile; renders .cf-turnstile; ?render=explicit, ?onload=name
//   ?mode=alongside           window.detomate; invisible .detomate widgets next to the real Turnstile
//   ?mode=page&sitekey=...    one invisible frame per page load, unless the visitor opted out
(function () {
  'use strict';
  const SCRIPT = '/turnstile/v0/api.js';
  const TTL_MS = 290000; // the service accepts a token for 300 s
  const LOAD_MS = 30000; // a frame that has said nothing by then did not load
  const SIZES = { normal: ['300', '65'], flexible: ['100%', '65'], compact: ['150', '140'] };

  try {
    const win = window;
    const doc = document;
    const src = new URL(doc.currentScript.src);
    if (!src.pathname.endsWith(SCRIPT)) return;
    const service = src.origin;
    const frameUrl = `${service}${src.pathname.slice(0, -SCRIPT.length)}/turnstile/v0/frame`;
    const mode = src.searchParams.get('mode');

    const addFrame = (parent, size, query) => {
      const f = doc.createElement('iframe');
      f.setAttribute('src', `${frameUrl}?${new URLSearchParams({ host: win.location.hostname, ...query })}`);
      f.setAttribute('title', 'Browser check');
      f.setAttribute('referrerpolicy', 'origin'); // the frame addresses its messages to this origin
      f.style.border = '0';
      if (size === 'invisible') {
        f.setAttribute('aria-hidden', 'true');
        f.setAttribute('tabindex', '-1');
        f.style.position = 'absolute';
        f.style.width = f.style.height = '0';
        f.style.visibility = 'hidden';
      } else {
        const [width, height] = SIZES[size] || SIZES.normal;
        f.setAttribute('width', width);
        f.setAttribute('height', height);
        if (size === 'flexible') f.style.minWidth = '300px';
      }
      parent.appendChild(f);
      return f;
    };

    if (mode === 'page') {
      const sitekey = src.searchParams.get('sitekey');
      const nav = win.navigator;
      if (
        !sitekey || win.detomatePage || nav.globalPrivacyControl || nav.doNotTrack === '1' ||
        /(?:^|;)\s*detomate_optout(?:=|;|$)/.test(doc.cookie)
      ) {
        return;
      }
      win.detomatePage = true;
      const show = () => {
        try {
          addFrame(doc.body, 'invisible', { sitekey, id: 'page' });
        } catch (_e) {
          // Nothing to tell the page.
        }
      };
      const idle = () =>
        win.requestIdleCallback ? win.requestIdleCallback(show, { timeout: 5000 }) : win.setTimeout(show, 1000);
      if (doc.readyState === 'complete') idle();
      else win.addEventListener('load', idle, { once: true });
      return;
    }

    const alongside = mode === 'alongside';
    const name = alongside ? 'detomate' : 'turnstile';
    if (win[name] && win[name].render) return; // already there (this script twice, or the real one)

    const widgets = new Map(); // id -> widget
    let seq = 0;

    /** A parameter of `render`, else the container's data attribute (null when neither is set). */
    const option = (el, params, key) => (params[key] !== undefined ? params[key] : el.getAttribute(`data-${key}`));
    const element = (x) => (typeof x === 'string' ? doc.querySelector(x) : x);

    /** Call a host page function without letting it break us. */
    const invoke = (f, arg) => {
      if (typeof f === 'string') f = win[f];
      if (typeof f !== 'function') return;
      try {
        f(arg);
      } catch (e) {
        console.error(e);
      }
    };
    const notify = (w, key, arg) => invoke(option(w.el, w.params, key), arg);

    const setToken = (w, token) => {
      w.token = token;
      if (w.input) w.input.setAttribute('value', token);
    };

    const expire = (w) => {
      w.expired = true;
      load(w);
      notify(w, 'expired-callback');
    };

    /** A token older than its life: the timer pauses while the device sleeps, the clock does not. */
    const stale = (w) => w.token !== '' && Date.now() - w.at >= TTL_MS;

    /** (Re)load a widget's frame. A new element, not a new `src`: no history entry. */
    const load = (w) => {
      win.clearTimeout(w.timer);
      if (w.frame) w.frame.remove();
      setToken(w, '');
      w.frame = addFrame(w.el, w.size, {
        sitekey: option(w.el, w.params, 'sitekey'),
        id: w.id,
        action: option(w.el, w.params, 'action') || '',
        cdata: option(w.el, w.params, 'cdata') || '',
      });
      w.timer = win.setTimeout(quiet(() => notify(w, 'error-callback', 'load_timeout')), LOAD_MS);
    };

    /** The widget named by an id or a container; the first one when nothing is named. */
    const find = (x) => {
      if (x === undefined || x === null) return widgets.values().next().value;
      if (widgets.has(x)) return widgets.get(x);
      const el = element(x);
      for (const w of widgets.values()) if (w.el === el) return w;
      return undefined;
    };

    const render = (container, params = {}) => {
      const el = element(container);
      if (!el || !option(el, params, 'sitekey')) return undefined;
      for (const w of widgets.values()) if (w.el === el) return w.id;
      const w = {
        id: `detomate-widget-${++seq}`,
        el,
        params,
        // `theme` is accepted and has no effect: the frame has one look.
        size: alongside ? 'invisible' : option(el, params, 'size') || 'normal',
        frame: null,
        input: null,
        token: '',
        at: 0,
        expired: false,
        timer: 0,
      };
      if (String(option(el, params, 'response-field')) !== 'false') {
        w.input = doc.createElement('input');
        w.input.setAttribute('type', 'hidden');
        w.input.setAttribute(
          'name',
          alongside ? 'detomate-response' : option(el, params, 'response-field-name') || 'cf-turnstile-response',
        );
        el.appendChild(w.input);
      }
      widgets.set(w.id, w);
      load(w);
      return w.id;
    };

    const quiet = (f) => (...args) => {
      try {
        return f(...args);
      } catch (e) {
        console.warn(e);
        return undefined;
      }
    };

    const whenParsed = (f) => {
      if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', f, { once: true });
      else win.setTimeout(f, 0);
    };

    win.addEventListener('message', quiet((ev) => {
      const m = ev.data;
      if (ev.origin !== service || !m || m.detomate !== 1) return;
      const w = widgets.get(m.id);
      if (!w || !ev.source || ev.source !== w.frame.contentWindow) return;
      if (m.type === 'ready') {
        if (!w.token) win.clearTimeout(w.timer);
      } else if (m.type === 'token' && typeof m.token === 'string') {
        win.clearTimeout(w.timer);
        w.expired = false;
        w.at = Date.now();
        setToken(w, m.token);
        w.timer = win.setTimeout(quiet(() => expire(w)), TTL_MS);
        notify(w, 'callback', m.token);
      } else if (m.type === 'error') {
        if (!w.token) win.clearTimeout(w.timer);
        notify(w, 'error-callback', m.code);
      }
    }));

    // Back from the back-forward cache, the field may hold a token the form has already spent.
    win.addEventListener('pageshow', quiet((ev) => {
      if (!ev.persisted) return;
      for (const w of widgets.values()) if (w.token) expire(w);
    }));
    doc.addEventListener('visibilitychange', quiet(() => {
      if (doc.visibilityState !== 'visible') return;
      for (const w of widgets.values()) if (stale(w)) expire(w);
    }));

    win[name] = {
      render: quiet(render),
      reset: quiet((x) => {
        const w = find(x);
        if (!w) return;
        w.expired = false;
        load(w);
      }),
      remove: quiet((x) => {
        const w = find(x);
        if (!w) return;
        win.clearTimeout(w.timer);
        w.frame.remove();
        if (w.input) w.input.remove();
        widgets.delete(w.id);
      }),
      getResponse: quiet((x) => {
        const w = find(x);
        if (w && stale(w)) expire(w);
        return w?.token || undefined;
      }),
      isExpired: quiet((x) => find(x)?.expired === true),
      execute: quiet((x, params) => {
        const w = find(x);
        if (!w) render(x, params);
        else if (w.expired) {
          w.expired = false;
          load(w);
        }
      }),
      ready: quiet((f) => whenParsed(() => invoke(f))),
    };

    whenParsed(quiet(() => {
      if (src.searchParams.get('render') !== 'explicit') {
        for (const el of doc.querySelectorAll(alongside ? '.detomate' : '.cf-turnstile')) win[name].render(el);
      }
      invoke(src.searchParams.get('onload'));
    }));
  } catch (_e) {
    // Never break the host page.
  }
})();
