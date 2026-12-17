/* Site behaviour, same-origin, no inline handlers (the CSP forbids them).
 *
 * 1. Measurement: unless the visitor opted out, load the Detomate widget in the background,
 *    once per browser per 12 hours. Nothing is shown. The 12 hours start when a run FINISHES
 *    (the widget fires `detomate:pass`), not when it starts: a visitor who clicks on within
 *    a second or two aborts the run, and that must not cost them their measurement. Aborted
 *    runs are retried on later pages, at most 3 starts per hour.
 * 2. Buttons: <button data-dlabel="human-desktop|human-phone|human-tablet|clear"> sets or
 *    clears the `dlabel` cookie, <button data-optout="on|off"> sets or clears `detomate_optout`.
 *    A <span data-status> near the button gets a short confirmation.
 * 3. Copy buttons on code blocks (added here, so they only exist when JavaScript runs).
 */
(function () {
  'use strict';

  var doc = document;
  var win = window;
  var nav = navigator;
  var OPTOUT_COOKIE = 'detomate_optout';
  var LABEL_COOKIE = 'dlabel';
  var OPTOUT_MAX_AGE = 31536000; // one year
  var LABEL_MAX_AGE = 86400; // 24 hours
  var MEASURED_KEY = 'detomate-measured';
  var TRIES_KEY = 'detomate-tries'; // "<starts>:<window start ms>"
  var MEASURE_EVERY_MS = 12 * 60 * 60 * 1000;
  var TRIES_WINDOW_MS = 60 * 60 * 1000;
  var MAX_TRIES = 3;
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
  function optOutReason() {
    var cookie = readCookie(OPTOUT_COOKIE);
    if (cookie !== null && cookie !== '') return 'cookie';
    if (nav.globalPrivacyControl === true) return 'gpc';
    if (nav.doNotTrack === '1' || win.doNotTrack === '1' || nav.msDoNotTrack === '1') return 'dnt';
    return '';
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
    // In <head> so the widget's status text and hidden field never render on the page.
    doc.head.appendChild(script);
  }

  function scheduleMeasurement() {
    // A speculatively prerendered page runs scripts before the visitor is there. Wait for them.
    if (doc.prerendering) {
      doc.addEventListener('prerenderingchange', scheduleMeasurement, { once: true });
      return;
    }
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
      say(button, 'Label cleared. Your visits are not labelled.');
    } else if (Object.prototype.hasOwnProperty.call(LABELS, value)) {
      writeCookie(LABEL_COOKIE, value, LABEL_MAX_AGE);
      say(button, 'Done. For the next 24 hours your visits to this site are labelled as ' + LABELS[value] + '.');
    }
  }

  function onOptOut(button) {
    var value = button.getAttribute('data-optout');
    if (value === 'on') {
      writeCookie(OPTOUT_COOKIE, '1', OPTOUT_MAX_AGE);
      try {
        win.localStorage.removeItem(MEASURED_KEY);
      } catch (e) {
        /* nothing stored, nothing to remove */
      }
      say(button, 'Done. This browser will not be measured.');
    } else if (value === 'off') {
      writeCookie(OPTOUT_COOKIE, '', 0);
      say(button, 'Opt-out removed. This browser can be measured again.');
    }
  }

  doc.addEventListener('click', function (event) {
    var target = event.target instanceof Element ? event.target : null;
    if (!target) return;
    var label = target.closest('button[data-dlabel]');
    if (label) return onLabel(label);
    var optout = target.closest('button[data-optout]');
    if (optout) onOptOut(optout);
  });

  // Show the current state next to the buttons, so a returning visitor sees it.
  function showCurrentState() {
    var i, el;
    var labelButtons = doc.querySelectorAll('button[data-dlabel]');
    var current = readCookie(LABEL_COOKIE);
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
      dnt: 'Your browser sends a Do Not Track signal, so it is not measured.',
    }[reason];
    for (i = 0; i < optButtons.length; i++) {
      el = statusFor(optButtons[i]);
      if (el && !el.textContent && text) el.textContent = text;
    }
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

  function init() {
    showCurrentState();
    addCopyButtons();
  }

  if (doc.readyState === 'loading') doc.addEventListener('DOMContentLoaded', init, { once: true });
  else init();
  scheduleMeasurement();
})();
