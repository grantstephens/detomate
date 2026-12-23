/* Site behaviour, same-origin, no inline handlers (the CSP forbids them).
 *
 * 1. Measurement: unless the visitor opted out, load the Detomate widget in the background,
 *    once per browser per 12 hours. Nothing is shown. The 12 hours start when a run FINISHES
 *    (the widget fires `detomate:pass`), not when it starts: a visitor who clicks on within
 *    a second or two aborts the run, and that must not cost them their measurement. Aborted
 *    runs are retried on later pages, at most 3 starts per hour.
 * 2. Buttons: <button data-dlabel="human-desktop|human-phone|human-tablet"> asks the service for a signed
 *    label (POST /__detomate/api/label; the service answers 204 and sets the `dlabel` cookie itself, this
 *    script never writes a label), <button data-dlabel="clear"> removes the cookie, and
 *    <button data-optout="on|off"> sets or clears `detomate_optout`. A <span data-status> near the
 *    button gets a short confirmation. A label is a visitor's own statement: anyone can ask for one.
 * 3. Copy buttons on code blocks (added here, so they only exist when JavaScript runs).
 * 4. Calibration in one press (/calibrate/): ONE press of <button data-calibrate="start"> sets the self-label
 *    (device class detected, shown on the button) and then walks this tab through a fixed list of
 *    pages by itself, waiting on the first page for the background measurement to finish. The press
 *    is the human gesture: opening the link alone never labels anyone, so a crawler that follows
 *    the link is not recorded as a person. Progress lives in sessionStorage (`detomate-calibration`, one
 *    tab, gone when the tab closes); calibration stops if the visitor leaves the planned path, opts
 *    out, or presses Stop.
 *    /calibrate/start/ starts the same calibration with no press for a visitor who has NOT opted out: a
 *    short visible countdown (3 s, Stop cancels it), then it moves on by itself. With no human gesture
 *    there the label is `calibrate-<device>` (followed the link; NOT claimed to be a person), and it is
 *    upgraded to `human-<device>` when a real (trusted) tap, click, key press or wheel event is seen
 *    while calibration runs. The button press on /calibrate/ is itself that gesture and labels
 *    `human-<device>` at once, with GPC or DNT paused for that run (only the opt-out cookie stops the button).
 *    A visitor who HAS opted out (cookie or GPC) is never started by the link itself: it shows a notice
 *    and a "Start anyway" button, and only a press starts the countdown.
 *    The run ends on the thank-you page, which offers one last step: after a 5 second countdown (Go now /
 *    Skip) the tab goes to /block-test/, where the guard enforces. The guard reads the same signed label,
 *    so its record line says whether a labelled person was refused. A calibration pause of an opt-out
 *    (cookie detomate_calibrating) is kept for that step and ends when the result is shown.
 *    Labels come from POST /__detomate/api/label; if that call fails the run goes on unlabelled.
 * 5. Visitor statistics: the owner's own Umami server (a7s.hub13.xyz, same domain, no third party)
 *    is loaded here, not as a static tag, so that it obeys exactly the same opt-out rules as the
 *    measurement: the opt-out cookie, Global Privacy Control and Do Not Track. Pressing "Don't
 *    measure me" also sets Umami's own off switch (`umami.disabled`) so it stops at once.
 * 6. An invitation to calibrate (<aside data-calibrate-invite hidden> on the home page, how-it-works and the
 *    field notes): shown by this script only to a visitor who has not opted out (cookie or GPC; Do Not Track
 *    does not count here, see calibrationBlock(); neither does the calibration override), has no label cookie yet and has not run calibration in this
 *    tab. "Not now" (<button data-invite-dismiss>) hides it for 14 days; the only thing kept is that
 *    date, in localStorage (`detomate-invite-until`). It links to /calibrate/ and starts nothing itself.
 */
(function () {
  'use strict';

  var doc = document;
  var win = window;
  var nav = navigator;
  var OPTOUT_COOKIE = 'detomate_optout';
  var LABEL_COOKIE = 'dlabel';
  var OPTOUT_MAX_AGE = 31536000; // one year
  var LABEL_URL = '/__detomate/api/label'; // the service signs the label and sets the cookie (Max-Age 24 hours)
  var LABEL_TIMEOUT_MS = 3000; // longest wait for that call before a run goes on without a label
  var LABEL_KEY = 'detomate-label'; // sessionStorage: the label the service last accepted in this tab
  var MEASURED_KEY = 'detomate-measured';
  var TRIES_KEY = 'detomate-tries'; // "<starts>:<window start ms>"
  var MEASURE_EVERY_MS = 12 * 60 * 60 * 1000;
  var TRIES_WINDOW_MS = 60 * 60 * 1000;
  var MAX_TRIES = 3;
  var CALIBRATION_KEY = 'detomate-calibration'; // sessionStorage: {"n": next stop index, "t": started ms}
  // Six slide pages (hidden: not in the menu or sitemap), reachable only through the run itself.
  var CALIBRATION_STOPS = [1, 2, 3, 4, 5, 6].map(function (n) {
    return '/calibrate/slides/' + n + '/';
  });
  var CALIBRATION_END = '/calibrate/?calibration=done';
  // The last step of a run: the block test, where a second Detomate instance (the guard) enforces and so
  // gives the false-refusal figure that the labelled visit above is for. Offered on the thank-you page
  // with a short countdown and a Skip button.
  var GUARD_PATH = '/block-test/';
  var GUARD_KEY = 'detomate-guard-pending'; // sessionStorage: this tab was sent to the block test by calibration
  var GUARD_DONE_KEY = 'detomate-guard-done'; // sessionStorage: this tab already got the offer
  var GUARD_DELAY_MS = 5000;
  var OVERRIDE_COOKIE = 'detomate_calibrating';
  var OVERRIDE_MAX_AGE = 180; // seconds: longer than a run, short enough to lapse if the tab is closed
  var CALIBRATION_DONE_KEY = 'detomate-calibration-done'; // sessionStorage: this tab already ran calibration
  var CALIBRATION_AUTO_DELAY_MS = 3000; // visible countdown on /calibrate/start/ before the run starts
  var CALIBRATION_LABELS = {
    'calibrate-desktop': 'a visitor on a desktop or laptop who followed the calibration link',
    'calibrate-phone': 'a visitor on a phone who followed the calibration link',
    'calibrate-tablet': 'a visitor on a tablet who followed the calibration link',
  };
  var CALIBRATION_MAX_AGE_MS = 15 * 60 * 1000;
  var CALIBRATION_FIRST_WAIT_MS = 25000; // longest wait on the first stop for the measurement to finish
  var CALIBRATION_AFTER_DONE_MS = 800; // pause after the measurement finished, before moving on
  var CALIBRATION_DWELL_MS = 6000; // reading time when a slide does not say (`data-slide-ms`)
  var INVITE_KEY = 'detomate-invite-until'; // localStorage: ms timestamp until which "Not now" hides the invitation
  var INVITE_HIDE_MS = 14 * 24 * 60 * 60 * 1000;
  var UMAMI_SRC = 'https://a7s.hub13.xyz/script.js';
  var UMAMI_ID = 'a58bfa8e-5c6a-49b7-b2b9-81e478658664';
  var UMAMI_OFF_KEY = 'umami.disabled'; // Umami's documented switch: while set, its tracker sends nothing
  var WIDGET_SRC = '/__detomate/a/widget.js';
  var IDLE_TIMEOUT_MS = 1500;
  var LABELS = {
    'human-desktop': 'a person on a desktop or laptop',
    'human-phone': 'a person on a phone',
    'human-tablet': 'a person on a tablet',
  };

  doc.documentElement.classList.add('js');

  // ---- cookies --------------------------------------------------------------
  function readCookie(name) {
    var parts = doc.cookie ? doc.cookie.split('; ') : [];
    for (var i = 0; i < parts.length; i++) {
      var eq = parts[i].indexOf('=');
      if (eq > 0 && parts[i].slice(0, eq) === name) return parts[i].slice(eq + 1);
    }
    return null;
  }

  function writeCookie(name, value, maxAge) {
    doc.cookie = name + '=' + value + '; Path=/; Max-Age=' + maxAge + '; SameSite=Lax; Secure';
  }

  // ---- opt-out signals --------------------------------------------------------
  // Why this browser must not be measured, or '' when nothing says so. The server checks
  // the cookie, Sec-GPC and DNT request headers as well.
  function optOutSignal() {
    var cookie = readCookie(OPTOUT_COOKIE);
    if (cookie !== null && cookie !== '') return 'cookie';
    if (nav.globalPrivacyControl === true) return 'gpc';
    if (nav.doNotTrack === '1' || win.doNotTrack === '1' || nav.msDoNotTrack === '1') return 'dnt';
    return '';
  }

  // What stops CALIBRATION: the opt-out cookie or Global Privacy Control. Do Not Track alone does not. It has
  // no agreed meaning, a great many browsers send it by default, and a visitor who opens the calibration link
  // or presses its button is asking for exactly this measurement. The run says so on screen and sets the
  // `detomate_calibrating` cookie, which pauses DNT for the run only (the server honours it too). Everything
  // outside a calibration run, and the Umami statistics, still treat DNT as an opt-out.
  function calibrationBlock() {
    var signal = optOutSignal();
    return signal === 'dnt' ? '' : signal;
  }

  // The Detomate measurement's view of the opt-out: the visitor's signals, except during a calibration
  // run they started from /calibrate/start/ (announced on that page, cancellable, a few minutes at most;
  // the cookie is `detomate_calibrating`, and the server honours it too). The visitor's opt-out itself
  // is never changed. The Umami statistics use optOutSignal() directly and are never overridden.
  function optOutReason() {
    if (readCookie(OVERRIDE_COOKIE) === '1') return '';
    return optOutSignal();
  }

  // ---- measurement widget -------------------------------------------------------
  // Starts allowed in the current hour: MAX_TRIES minus the starts already made in it.
  function triesLeft(now) {
    var parts = String(win.localStorage.getItem(TRIES_KEY) || '').split(':');
    var count = Number(parts[0]);
    var since = Number(parts[1]);
    if (!(count > 0) || !(since > 0) || now < since || now - since >= TRIES_WINDOW_MS) return MAX_TRIES;
    return MAX_TRIES - count;
  }

  function dueForMeasurement() {
    try {
      var now = Date.now();
      var last = Number(win.localStorage.getItem(MEASURED_KEY));
      if (last > 0 && now - last >= 0 && now - last < MEASURE_EVERY_MS) return false;
      return triesLeft(now) > 0;
    } catch (e) {
      return false; // storage blocked: the once-per-12-hours rule cannot be kept, so do not measure
    }
  }

  function recordStart() {
    var now = Date.now();
    var parts = String(win.localStorage.getItem(TRIES_KEY) || '').split(':');
    var since = Number(parts[1]);
    var fresh = !(since > 0) || now < since || now - since >= TRIES_WINDOW_MS;
    win.localStorage.setItem(TRIES_KEY, (fresh ? 1 : Number(parts[0]) + 1) + ':' + (fresh ? now : since));
  }

  function injectWidget() {
    if (optOutReason() || !dueForMeasurement()) return;
    try {
      recordStart();
    } catch (e) {
      return;
    }
    // The 12 hours begin only when the run completes; the widget announces that on its host.
    doc.addEventListener(
      'detomate:pass',
      function () {
        try {
          win.localStorage.setItem(MEASURED_KEY, String(Date.now()));
        } catch (e) {
          /* storage went away: the next page measures again, which is harmless */
        }
      },
      { once: true },
    );
    var script = doc.createElement('script');
    script.type = 'module';
    script.src = WIDGET_SRC;
    // Cookies go to this site's own nginx only, which forwards nothing but the validated label, so the
    // check's probe and heavy lines carry the same ground-truth label as the page lines.
    script.setAttribute('data-credentials', 'same-origin');
    // In <head> so the widget's status text and hidden field never render on the page.
    doc.head.appendChild(script);
  }

  function scheduleMeasurement() {
    // A speculatively prerendered page runs scripts before the visitor is there. Wait for them.
    if (doc.prerendering) {
      doc.addEventListener('prerenderingchange', scheduleMeasurement, { once: true });
      return;
    }
    // The calibration start page only counts down. The checks run on slide 1, where the text explains
    // them and the run waits for them; running them here too would be cut off by the redirect.
    if (doc.querySelector('[data-calibrate-auto]')) return;
    if (optOutReason() || !dueForMeasurement()) return;
    function afterLoad() {
      if (typeof win.requestIdleCallback === 'function') {
        win.requestIdleCallback(injectWidget, { timeout: IDLE_TIMEOUT_MS });
      } else {
        win.setTimeout(injectWidget, IDLE_TIMEOUT_MS);
      }
    }
    if (doc.readyState === 'complete') afterLoad();
    else win.addEventListener('load', afterLoad, { once: true });
  }

  // ---- visitor statistics (Umami, the owner's own server) ---------------------------------
  function loadAnalytics() {
    // A prerendered page runs scripts before the visitor is there: wait until it is shown.
    if (doc.prerendering) {
      doc.addEventListener('prerenderingchange', loadAnalytics, { once: true });
      return;
    }
    if (optOutSignal()) return; // never overridden by calibration
    var script = doc.createElement('script');
    script.defer = true;
    script.src = UMAMI_SRC;
    script.setAttribute('data-website-id', UMAMI_ID);
    script.setAttribute('data-do-not-track', 'true'); // belt and braces: Umami also checks DNT itself
    doc.head.appendChild(script);
  }

  // ---- calibration run -------------------------------------------------------------------
  // phone / tablet / desktop from the primary pointer and the short screen side (CSS pixels).
  function deviceClass() {
    var coarse = false;
    try {
      coarse = !!(win.matchMedia && win.matchMedia('(pointer: coarse)').matches);
    } catch (e) {
      coarse = false;
    }
    var short = Math.min(win.screen ? win.screen.width : 0, win.screen ? win.screen.height : 0);
    if (coarse && short > 0 && short < 600) return 'human-phone';
    if (coarse) return 'human-tablet';
    return 'human-desktop';
  }

  // Asks the service for a signed label: `label` is "human-<device>" or "calibrate-<device>". Resolves true
  // when the service accepted it (it sets the dlabel cookie itself), false on any failure, a refusal
  // (for instance the hourly limit) or after LABEL_TIMEOUT_MS. Never rejects: callers carry on unlabelled.
  function requestLabel(label) {
    var m = /^(human|calibrate)-(phone|tablet|desktop)$/.exec(label);
    if (!m || typeof win.fetch !== 'function') return Promise.resolve(false);
    return new Promise(function (resolve) {
      var timer = win.setTimeout(function () {
        resolve(false);
      }, LABEL_TIMEOUT_MS);
      win
        .fetch(LABEL_URL, {
          method: 'POST',
          credentials: 'same-origin',
          cache: 'no-store',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ kind: m[1], device: m[2] }),
        })
        .then(
          function (res) {
            win.clearTimeout(timer);
            if (res.ok) rememberLabel(label);
            resolve(res.ok);
          },
          function () {
            win.clearTimeout(timer);
            resolve(false);
          },
        );
    });
  }

  function rememberLabel(label) {
    try {
      if (label) win.sessionStorage.setItem(LABEL_KEY, label);
      else win.sessionStorage.removeItem(LABEL_KEY);
    } catch (e) {
      /* no storage: only the thank-you text is less specific */
    }
  }

  function calibrationRead() {
    try {
      var s = JSON.parse(win.sessionStorage.getItem(CALIBRATION_KEY) || 'null');
      if (s && Number.isInteger(s.n) && s.n >= 0 && s.n < CALIBRATION_STOPS.length && Date.now() - s.t < CALIBRATION_MAX_AGE_MS && Date.now() >= s.t) return s;
    } catch (e) {
      /* blocked or malformed: no calibration run */
    }
    return null;
  }

  function calibrationWrite(state) {
    try {
      if (state) win.sessionStorage.setItem(CALIBRATION_KEY, JSON.stringify(state));
      else win.sessionStorage.removeItem(CALIBRATION_KEY);
      return true;
    } catch (e) {
      return false;
    }
  }

  function clearOverride() {
    writeCookie(OVERRIDE_COOKIE, '', 0);
  }

  // `verified`: a human gesture was seen, so the label is human-<device>, else calibrate-<device>.
  // `override`: the visitor's opt-out is paused for this run (see optOutReason).
  function beginCalibration(verified) {
    var human = deviceClass();
    if (!calibrationWrite({ n: 0, t: Date.now(), g: verified })) return false;
    // Any signal still present here was either confirmed by the visitor ("Start anyway") or is Do Not Track
    // alone, which calibration ignores: pause it for this run only.
    if (optOutSignal() !== '') writeCookie(OVERRIDE_COOKIE, '1', OVERRIDE_MAX_AGE);
    rememberLabel('');
    // Wait for the answer so the cookie is in place for the first slide; a failed call is not an error.
    function go() {
      win.location.assign(CALIBRATION_STOPS[0]);
    }
    requestLabel(verified ? human : human.replace(/^human-/, 'calibrate-')).then(go, go);
    return true;
  }

  function startCalibration(button) {
    // Only the opt-out cookie, the visitor's own choice on this site, stops the button. Global Privacy Control and
    // Do Not Track are browser-wide signals (some privacy browsers, Tor Browser among them, may send them by
    // default), and pressing a button labelled "Start calibration" is the clear request they would otherwise
    // need: beginCalibration pauses them for this one run, and the banner says so.
    if (optOutSignal() === 'cookie') {
      say(button, 'You opted out on this site, so calibration would measure nothing. Remove the opt-out below if you want to help.');
      return;
    }
    // Pressing the button is the human gesture.
    if (!beginCalibration(true)) say(button, 'Your browser blocks the storage calibration needs. Browse a few pages yourself instead, or use the buttons below.');
  }

  // Calls `onGesture` once, at the first trusted tap, click, key press or wheel turn. Scripted
  // dispatch (isTrusted false) never counts; tools that drive a real browser can still fake one,
  // which is why the label is only ever a self-declaration.
  function watchGesture(onGesture) {
    var events = ['pointerdown', 'touchstart', 'keydown', 'wheel'];
    function handler(event) {
      if (!event.isTrusted) return;
      for (var i = 0; i < events.length; i++) doc.removeEventListener(events[i], handler, true);
      onGesture();
    }
    for (var i = 0; i < events.length; i++) doc.addEventListener(events[i], handler, { capture: true, passive: true });
  }

  function calibrationBanner(state) {
    var bar = doc.createElement('div');
    bar.className = 'calibrate-bar';
    bar.setAttribute('role', 'status');
    bar.setAttribute('aria-live', 'polite');
    var text = doc.createElement('span');
    text.textContent = 'Calibrating, slide ' + (state.n + 1) + ' of ' + CALIBRATION_STOPS.length + '. It moves on by itself. ' + (readCookie(OVERRIDE_COOKIE) === '1' ? 'Your opt-out is paused until it ends. ' : '');
    var stop = doc.createElement('button');
    stop.type = 'button';
    stop.setAttribute('data-calibrate-stop', '');
    stop.textContent = 'Stop calibration';
    bar.appendChild(text);
    bar.appendChild(stop);
    var track = doc.createElement('div');
    track.className = 'calibrate-progress';
    track.setAttribute('aria-hidden', 'true');
    var fill = doc.createElement('span');
    track.appendChild(fill);
    bar.appendChild(track);
    doc.body.appendChild(bar);
    bar.fill = fill;
    return bar;
  }

  // Fills the progress strip over `ms` milliseconds (CSSOM, so the CSP needs no inline style).
  function calibrationProgress(bar, ms) {
    if (!bar || !bar.fill) return;
    bar.fill.style.transition = 'width ' + ms + 'ms linear';
    win.requestAnimationFrame(function () {
      win.requestAnimationFrame(function () {
        bar.fill.style.width = '100%';
      });
    });
  }

  function stopCalibration() {
    calibrationWrite(null);
    clearOverride();
    var bar = doc.querySelector('.calibrate-bar');
    if (bar) bar.remove();
  }

  function pathOf(stop) {
    return stop.split('?')[0];
  }

  // Runs on every page: when calibration is running and this is the page it expects, wait, then move on.
  function resumeCalibration() {
    var state = calibrationRead();
    if (!state) {
      calibrationWrite(null); // a stale or malformed record must not linger
      return;
    }
    if (optOutReason() || win.location.pathname !== pathOf(CALIBRATION_STOPS[state.n])) {
      calibrationWrite(null); // opted out, or the visitor left the planned path: calibration is over
      clearOverride();
      return;
    }
    var bar = calibrationBanner(state);
    var verified = state.g === true;
    if (!verified) {
      watchGesture(function () {
        verified = true;
        requestLabel(deviceClass()); // calibrate-<device> becomes human-<device> (the service keeps the run)
        calibrationWrite({ n: state.n, t: state.t, g: true });
      });
    }
    var firstWait = state.n === 0 && dueForMeasurement(); // the widget is about to run on this page
    var moved = false;
    function advance() {
      if (moved || !calibrationRead()) return;
      moved = true;
      var next = state.n + 1;
      if (next >= CALIBRATION_STOPS.length) {
        // The run is over, but the opt-out pause (if there is one) stays until the block-test step has run or
        // been skipped: it lapses by itself after OVERRIDE_MAX_AGE seconds either way.
        calibrationWrite(null);
        try {
          win.sessionStorage.setItem(CALIBRATION_DONE_KEY, '1');
        } catch (e) {
          /* no storage: /calibrate/start/ could start again, harmless */
        }
        win.location.assign(CALIBRATION_END);
      } else {
        calibrationWrite({ n: next, t: state.t, g: verified });
        win.location.assign(CALIBRATION_STOPS[next]);
      }
    }
    // Reading time of this slide, then move on. On the first slide the measurement is what the page
    // is for (leaving early aborts it), so it also waits for the widget to announce it finished,
    // giving up after CALIBRATION_FIRST_WAIT_MS.
    var slide = doc.querySelector('[data-slide-ms]');
    var dwell = slide ? Number(slide.getAttribute('data-slide-ms')) : NaN;
    if (!(dwell >= 2000 && dwell <= 30000)) dwell = CALIBRATION_DWELL_MS;
    var read = false;
    var checked = !firstWait;
    var status = doc.querySelector('[data-calibrate-status]');
    function ready() {
      if (read && checked) advance();
    }
    if (status) {
      status.textContent = firstWait ? 'Running the checks now\u2026' : 'The checks for this browser are already done.';
    }
    if (firstWait) {
      doc.addEventListener('detomate:pass', function () {
        if (status) status.textContent = 'The checks have finished.';
        checked = true;
        win.setTimeout(ready, CALIBRATION_AFTER_DONE_MS);
      }, { once: true });
      win.setTimeout(function () {
        checked = true;
        ready();
      }, CALIBRATION_FIRST_WAIT_MS);
    }
    calibrationProgress(bar, dwell);
    win.setTimeout(function () {
      read = true;
      ready();
    }, dwell);
  }

  function showCalibrationEnd() {
    if (!/(^|[?&])calibration=done($|&)/.test(win.location.search)) return;
    var button = doc.querySelector('button[data-calibrate]');
    var label = '';
    try {
      label = win.sessionStorage.getItem(LABEL_KEY) || '';
    } catch (e) {
      label = '';
    }
    var what = LABELS[label] || CALIBRATION_LABELS[label];
    if (!button) return;
    if (what) say(button, 'Thanks, that is calibration done. For the next 24 hours your visits are labelled as ' + what + '. The label is your own statement, not a check. Press "Clear my label" below to remove it.');
    else say(button, 'Thanks, that is calibration done. The label could not be set (the service did not accept it), so your visits stay unlabelled.');
    offerGuardStep(button);
  }

  // Keeps a calibration pause of the visitor's opt-out alive for the block-test step.
  function holdOverride() {
    if (readCookie(OVERRIDE_COOKIE) === '1') writeCookie(OVERRIDE_COOKIE, '1', OVERRIDE_MAX_AGE);
  }

  // The last step: after a short, visible countdown the tab goes to /block-test/, where the guard checks it
  // under the same calibration label. Skip ends the run here. A tab that already had the offer is not offered
  // again (Back to this page must not loop).
  function offerGuardStep(button) {
    var holder = button.parentNode;
    if (!holder || !holder.parentNode || doc.querySelector('[data-calibrate-guard]')) return;
    try {
      if (win.sessionStorage.getItem(GUARD_DONE_KEY)) return;
    } catch (e) {
      return; // no storage: no hand-off either
    }
    var box = doc.createElement('p');
    box.setAttribute('data-calibrate-guard', '');
    box.setAttribute('role', 'status');
    var text = doc.createElement('span');
    var go = doc.createElement('button');
    go.type = 'button';
    go.textContent = 'Go now';
    var skip = doc.createElement('button');
    skip.type = 'button';
    skip.textContent = 'Skip';
    box.appendChild(text);
    box.appendChild(go);
    box.appendChild(skip);
    holder.parentNode.insertBefore(box, holder.nextSibling);
    var left = Math.round(GUARD_DELAY_MS / 1000);
    var timer = 0;
    function leave() {
      win.clearTimeout(timer);
      try {
        win.sessionStorage.setItem(GUARD_DONE_KEY, '1');
        win.sessionStorage.setItem(GUARD_KEY, '1');
      } catch (e) {
        /* checked above: storage works */
      }
      holdOverride();
      win.location.assign(GUARD_PATH);
    }
    go.addEventListener('click', leave);
    skip.addEventListener('click', function () {
      win.clearTimeout(timer);
      try {
        win.sessionStorage.setItem(GUARD_DONE_KEY, '1');
      } catch (e) {
        /* nothing to remember */
      }
      clearOverride();
      box.textContent = 'Skipped. That is fine, thank you for the calibration.';
    });
    function tick() {
      if (left <= 0) {
        leave();
        return;
      }
      text.textContent = 'One last step, in ' + left + (left === 1 ? ' second' : ' seconds') + ': the block test. It is the one page here where Detomate enforces, so it checks this device and can refuse it. A refusal is useful data, not a fault in you or your device. ';
      if (!doc.hidden) left--; // a background tab does not navigate away unseen
      timer = win.setTimeout(tick, 1000);
    }
    tick();
  }

  // /calibrate/start/: no press needed, unless the visitor opted out. Without an opt-out signal: a visible
  // countdown, then calibration starts by itself. With one (cookie or GPC; DNT alone does not count, the countdown says it is ignored): nothing starts by itself,
  // because inactivity is not agreement; the page says so and offers a "Start anyway" button, and only a
  // press of it starts the countdown (the same 3 seconds, with Stop). The opt-out itself is never changed.
  function autoCalibration() {
    var box = doc.querySelector('[data-calibrate-auto]');
    if (!box) return;
    if (doc.prerendering) {
      doc.addEventListener('prerenderingchange', autoCalibration, { once: true });
      return;
    }
    function say2(text) {
      box.textContent = text;
    }
    var overriding = calibrationBlock() !== ''; // cookie or GPC: needs the visitor's "Start anyway"
    var ignoringDnt = !overriding && optOutSignal() === 'dnt'; // DNT alone: ignored for this run, and said so
    try {
      if (win.sessionStorage.getItem(CALIBRATION_DONE_KEY)) {
        say2('You already ran calibration in this tab. Thank you. Open the link in a new tab to do it again.');
        return;
      }
    } catch (e) {
      say2('Your browser blocks the storage calibration needs, so it was not started.');
      return;
    }
    if (calibrationRead()) return; // already running

    function countdown(gesture) {
      var left = Math.round(CALIBRATION_AUTO_DELAY_MS / 1000);
      var timer = 0;
      watchGesture(function () {
        gesture = true;
      });
      var text = doc.createElement('span');
      var stop = doc.createElement('button');
      stop.type = 'button';
      stop.textContent = 'Stop';
      stop.addEventListener('click', function () {
        win.clearTimeout(timer);
        say2(overriding ? 'Stopped. Your opt-out stays in force. Nothing was started or labelled. Reload this page to see the button again.' : 'Stopped. Nothing was started or labelled. Reload this page to start calibration, or browse normally.');
      });
      box.textContent = '';
      box.appendChild(text);
      box.appendChild(stop);
      function tick() {
        if (left <= 0) {
          if (!beginCalibration(gesture)) say2('Your browser blocks the storage calibration needs, so it was not started.');
          return;
        }
        text.textContent = overriding
          ? 'Your opt-out is paused for this one run, because you pressed Start anyway. It starts in ' + left + (left === 1 ? ' second' : ' seconds') + '; press Stop to keep your opt-out as it is. '
          : ignoringDnt
            ? 'Your browser sends Do Not Track, which calibration ignores for this one run. It starts in ' + left + (left === 1 ? ' second' : ' seconds') + '; press Stop to cancel. '
            : 'Calibration starts by itself in ' + left + (left === 1 ? ' second. ' : ' seconds. ');
        left--;
        timer = win.setTimeout(tick, 1000);
      }
      tick();
    }

    if (!overriding) {
      countdown(false);
      return;
    }
    var notice = doc.createElement('span');
    notice.textContent = 'Your browser asks not to be measured, or you opted out here, so calibration does not start by itself. If you want to help anyway, press Start anyway: it pauses your opt-out for this one run only (a 3 second countdown first, and Stop keeps your opt-out). ';
    var go = doc.createElement('button');
    go.type = 'button';
    go.textContent = 'Start anyway';
    go.addEventListener('click', function (event) {
      countdown(event.isTrusted); // the press is the human gesture
    });
    box.textContent = '';
    box.appendChild(notice);
    box.appendChild(go);
  }

  function calibrationButtons() {
    var buttons = doc.querySelectorAll('button[data-calibrate="start"]');
    for (var i = 0; i < buttons.length; i++) {
      buttons[i].textContent = 'Start calibration (you will be labelled as ' + LABELS[deviceClass()] + ')';
    }
  }

  // ---- buttons --------------------------------------------------------------------
  function statusFor(button) {
    var node = button.parentElement;
    for (var depth = 0; node && depth < 4; depth++, node = node.parentElement) {
      var found = node.querySelector('[data-status]');
      if (found) return found;
    }
    return null;
  }

  function say(button, text) {
    var el = statusFor(button);
    if (el) el.textContent = text;
  }

  function onLabel(button) {
    var value = button.getAttribute('data-dlabel');
    if (value === 'clear') {
      writeCookie(LABEL_COOKIE, '', 0);
      rememberLabel('');
      say(button, 'Label cleared. Your visits are not labelled.');
    } else if (Object.prototype.hasOwnProperty.call(LABELS, value)) {
      say(button, 'Asking for the label\u2026');
      requestLabel(value).then(function (ok) {
        say(button, ok ? 'Done. For the next 24 hours your visits to this site are labelled as ' + LABELS[value] + '. The label is your own statement; nothing checks it.' : 'The label could not be set (the service did not accept it, for instance after too many tries this hour). Your visits stay unlabelled.');
      });
    }
  }

  function onOptOut(button) {
    var value = button.getAttribute('data-optout');
    if (value === 'on') {
      writeCookie(OPTOUT_COOKIE, '1', OPTOUT_MAX_AGE);
      try {
        win.localStorage.removeItem(MEASURED_KEY);
        win.localStorage.setItem(UMAMI_OFF_KEY, '1'); // stops Umami now, not only from the next page
      } catch (e) {
        /* nothing stored, nothing to remove */
      }
      stopCalibration();
      say(button, 'Done. This browser will not be measured.');
    } else if (value === 'off') {
      writeCookie(OPTOUT_COOKIE, '', 0);
      try {
        win.localStorage.removeItem(UMAMI_OFF_KEY);
      } catch (e) {
        /* nothing to remove */
      }
      say(button, 'Opt-out removed. This browser can be measured again.');
    }
  }

  doc.addEventListener('click', function (event) {
    var target = event.target instanceof Element ? event.target : null;
    if (!target) return;
    var calibrationStart = target.closest('button[data-calibrate="start"]');
    if (calibrationStart) return startCalibration(calibrationStart);
    if (target.closest('button[data-calibrate-stop]')) return stopCalibration();
    var invite = target.closest('button[data-invite-dismiss]');
    if (invite) return dismissInvite(invite);
    var label = target.closest('button[data-dlabel]');
    if (label) return onLabel(label);
    var optout = target.closest('button[data-optout]');
    if (optout) onOptOut(optout);
  });

  // ---- the invitation to calibrate --------------------------------------------------------
  function inviteWanted() {
    if (calibrationBlock() !== '') return false; // the visitor's own opt-out (not DNT), never the calibration override
    if (readCookie(LABEL_COOKIE)) return false; // already labelled (24 hours)
    try {
      if (win.sessionStorage.getItem(CALIBRATION_DONE_KEY)) return false;
      var until = Number(win.localStorage.getItem(INVITE_KEY));
      if (until > Date.now()) return false;
    } catch (e) {
      /* storage blocked: show it, "Not now" then only lasts for this page */
    }
    return true;
  }

  function showInvites() {
    var boxes = doc.querySelectorAll('[data-calibrate-invite]');
    if (!boxes.length || !inviteWanted()) return;
    for (var i = 0; i < boxes.length; i++) boxes[i].hidden = false;
  }

  function dismissInvite(button) {
    var box = button.closest('[data-calibrate-invite]');
    if (box) box.hidden = true;
    try {
      win.localStorage.setItem(INVITE_KEY, String(Date.now() + INVITE_HIDE_MS));
    } catch (e) {
      /* nothing stored: it returns on the next page */
    }
  }

  // Show the current state next to the buttons, so a returning visitor sees it.
  function showCurrentState() {
    var i, el;
    var labelButtons = doc.querySelectorAll('button[data-dlabel]');
    var current = String(readCookie(LABEL_COOKIE) || '').split('.')[0]; // <kind>-<device>.<run>.<mac>
    for (i = 0; i < labelButtons.length; i++) {
      el = statusFor(labelButtons[i]);
      if (el && !el.textContent && current && Object.prototype.hasOwnProperty.call(LABELS, current)) {
        el.textContent = 'Current label: ' + LABELS[current] + '.';
      }
    }
    var optButtons = doc.querySelectorAll('button[data-optout]');
    var reason = optOutReason();
    var text = {
      cookie: 'You have opted out in this browser.',
      gpc: 'Your browser sends a Global Privacy Control signal, so it is not measured.',
      dnt: 'Your browser sends a Do Not Track signal, so it is not measured. (Calibration ignores this signal, for its own run only.)',
    }[reason];
    for (i = 0; i < optButtons.length; i++) {
      el = statusFor(optButtons[i]);
      if (el && !el.textContent && text) el.textContent = text;
    }
    calibrationButtons();
    showCalibrationEnd();
    showInvites();
    var statuses = doc.querySelectorAll('[data-status]');
    for (i = 0; i < statuses.length; i++) {
      statuses[i].setAttribute('role', 'status');
      statuses[i].setAttribute('aria-live', 'polite');
    }
  }

  // ---- code copy buttons ----------------------------------------------------------
  function copyText(text, pre) {
    if (nav.clipboard && typeof nav.clipboard.writeText === 'function' && win.isSecureContext) {
      return nav.clipboard.writeText(text);
    }
    return new Promise(function (resolve, reject) {
      var range = doc.createRange();
      range.selectNodeContents(pre);
      var selection = win.getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
      var ok = false;
      try {
        ok = doc.execCommand('copy');
      } catch (e) {
        ok = false;
      }
      if (ok) resolve();
      else reject(new Error('copy failed'));
    });
  }

  function addCopyButtons() {
    var blocks = doc.querySelectorAll('main pre');
    Array.prototype.forEach.call(blocks, function (pre) {
      if (!pre.querySelector('code') || (pre.parentElement && pre.parentElement.classList.contains('codeblock'))) return;
      var wrap = doc.createElement('div');
      wrap.className = 'codeblock';
      pre.parentNode.insertBefore(wrap, pre);
      wrap.appendChild(pre);
      var button = doc.createElement('button');
      button.type = 'button';
      button.className = 'copy';
      button.textContent = 'Copy';
      button.setAttribute('aria-label', 'Copy code to clipboard');
      var timer = 0;
      button.addEventListener('click', function () {
        copyText(pre.textContent.replace(/\n$/, ''), pre).then(
          function () {
            button.textContent = 'Copied';
          },
          function () {
            button.textContent = 'Select and copy';
          },
        );
        win.clearTimeout(timer);
        timer = win.setTimeout(function () {
          button.textContent = 'Copy';
        }, 2000);
      });
      wrap.appendChild(button);
    });
  }

  // ---- the guarded test page ---------------------------------------------------------
  // /block-test/ is served only after the guard (a second service instance that enforces) let the
  // visitor in. nginx puts what the guard said in X-Detomate-* response headers; one more request
  // to the same page reads them back. Nothing is sent anywhere else.
  function guardResult() {
    var box = doc.querySelector('[data-guard-result]');
    if (!box || typeof win.fetch !== 'function') return;
    // Sent here by the last step of a calibration run: the visit carries the run's label, and an opt-out is
    // paused for it (the pause cookie is still set). Read both now; the pause ends after the result is read.
    var fromCalibration = false;
    try {
      fromCalibration = win.sessionStorage.getItem(GUARD_KEY) === '1';
      win.sessionStorage.removeItem(GUARD_KEY);
    } catch (e) {
      fromCalibration = false;
    }
    var paused = readCookie(OVERRIDE_COOKIE) === '1';
    function say(text) {
      // An opted-out visitor is checked like anyone, but nothing about the visit is recorded, unless a
      // calibration run paused the opt-out.
      box.textContent =
        text +
        (optOutSignal() && !paused ? ' You opted out, so this visit was checked but nothing about it was recorded.' : '') +
        (fromCalibration ? ' This was the last step of calibration: the guard recorded this visit with your calibration label, so the result counts as data. Thank you.' : '');
      if (fromCalibration) clearOverride();
    }
    win
      .fetch(win.location.pathname, { method: 'HEAD', cache: 'no-store', credentials: 'same-origin' })
      .then(function (res) {
        var h = function (name) {
          return res.headers.get(name) || '';
        };
        if (res.status !== 200) {
          say('Could not read the result (the page answered ' + res.status + ').');
        } else if (h('x-detomate-trust')) {
          var reasons = h('x-detomate-reasons');
          say(
            'Cleared at the first look, no challenge needed. Trust ' + h('x-detomate-trust') + ', automation score ' + h('x-detomate-auto') +
              ', bot ' + h('x-detomate-bot') + ', proxy ' + h('x-detomate-proxy') + '. ' +
              (reasons ? 'What moved it: ' + reasons.split(',').join(', ') + '.' : 'Nothing moved it.'),
          );
        } else if (h('x-detomate-pass')) {
          say('Passed. You were challenged first and cleared it; the pass cookie is valid for an hour (trust band ' + h('x-detomate-band') + ' of 3).');
        } else {
          say('The guard did not report a decision for this request.');
        }
      })
      .then(null, function () {
        say('Could not read the result.');
      });
  }

  function init() {
    showCurrentState();
    guardResult();
    addCopyButtons();
    resumeCalibration();
    autoCalibration();
  }

  if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', init, { once: true });
  else init();
  loadAnalytics();
  scheduleMeasurement();
})();
