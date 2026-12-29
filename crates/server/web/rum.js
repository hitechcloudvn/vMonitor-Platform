// vMonitor RUM: đo trải nghiệm thật của người dùng. Không thu thập nội dung nhập liệu, cookie hay query string.
(function () {
  'use strict';
  var el = document.currentScript, w = window, d = document;
  if (!el || w.vmonitor || !w.PerformanceObserver) return;
  var D = el.dataset, base = new URL(el.src).origin, url = base + '/rum/v1/events?key=' + encodeURIComponent(D.key || '');
  if (D.sample && Math.random() * 100 >= +D.sample) { w.vmonitor = { action: function () {}, error: function () {} }; return; }
  var hex = function (n) { var a = crypto.getRandomValues(new Uint8Array(n)), s = ''; for (var i = 0; i < n; i++) s += (a[i] + 256).toString(16).slice(1); return s; };
  var sid; try { sid = sessionStorage.getItem('_vm') || hex(12); sessionStorage.setItem('_vm', sid); } catch (e) { sid = hex(12); }
  var q = [], page = location.pathname, seen = 0, trace = (D.trace || '').split(/[\s,]+/).filter(Boolean).concat(location.origin);
  function push(kind, name, value, x) {
    var e = { kind: kind, name: String(name || '').slice(0, 300), value: Math.round((value || 0) * 1000) / 1000, ts: Date.now(), page: page };
    for (var k in x) e[k] = x[k];
    q.push(e); if (q.length >= 50) flush();
  }
  function flush() {
    if (!q.length) return;
    var b = JSON.stringify({ app: D.app || location.hostname, release: D.release || '', platform: 'browser', session: sid, events: q.splice(0, 200) });
    // text/plain không kích hoạt preflight nên gửi được cả khi trang đang đóng.
    if (!(navigator.sendBeacon && navigator.sendBeacon(url, new Blob([b], { type: 'text/plain' })))) rawFetch(url, { method: 'POST', body: b, keepalive: true, headers: { 'Content-Type': 'text/plain' } }).catch(function () {});
  }
  function error(err, attrs) {
    if (++seen > 50) return; // Chặn vòng lặp lỗi làm đầy hạn mức.
    var e = err && err.message !== undefined ? err : { name: 'Error', message: String(err) };
    push('error', e.name || 'Error', 0, { message: String(e.message).slice(0, 2000), stack: String(e.stack || '').slice(0, 8000), attrs: attrs || {} });
  }
  function obs(type, cb, o) { try { new PerformanceObserver(function (l) { l.getEntries().forEach(cb); }).observe(Object.assign({ type: type, buffered: true }, o)); } catch (e) { /* trình duyệt không hỗ trợ */ } }

  var lcp = 0, cls = 0, win = 0, first = 0, last = 0, slow = {}, sent = false, hiddenAt = d.visibilityState === 'hidden' ? 0 : Infinity;
  obs('largest-contentful-paint', function (e) { if (e.startTime < hiddenAt) lcp = e.startTime; });
  // CLS: tổng lớn nhất trong một cửa sổ 5 giây, theo định nghĩa của web-vitals.
  obs('layout-shift', function (e) { if (e.hadRecentInput) return; if (e.startTime - last > 1000 || e.startTime - first > 5000) { win = 0; first = e.startTime; } win += e.value; last = e.startTime; cls = Math.max(cls, win); });
  obs('event', function (e) { if (e.interactionId) slow[e.interactionId] = Math.max(slow[e.interactionId] || 0, e.duration); }, { durationThreshold: 40 });
  obs('first-input', function (e) { push('vital', 'FID', e.processingStart - e.startTime); if (e.interactionId) slow[e.interactionId] = Math.max(slow[e.interactionId] || 0, e.duration); });
  obs('paint', function (e) { if (e.name === 'first-contentful-paint' && e.startTime < hiddenAt) push('vital', 'FCP', e.startTime); });
  function vitals() {
    if (sent) return; sent = true;
    if (lcp) { push('vital', 'LCP', lcp); push('vital', 'CLS', cls); }
    var v = Object.keys(slow).map(function (k) { return slow[k]; }).sort(function (a, b) { return b - a; });
    if (v.length) push('vital', 'INP', v[Math.min(v.length - 1, Math.floor(v.length / 50))]);
  }
  function load() { setTimeout(function () { var n = performance.getEntriesByType('navigation')[0]; if (n && n.responseStart > 0) push('vital', 'TTFB', n.responseStart); if (n && n.loadEventEnd) push('vital', 'LOAD', n.loadEventEnd); flush(); }); }
  if (d.readyState === 'complete') load(); else addEventListener('load', load);
  function view() { push('view', d.title || location.pathname, 0); }
  function route() { if (location.pathname !== page) { page = location.pathname; view(); } }
  ['pushState', 'replaceState'].forEach(function (m) { var f = history[m]; history[m] = function () { var r = f.apply(this, arguments); route(); return r; }; });
  addEventListener('popstate', route);
  addEventListener('visibilitychange', function () { if (d.visibilityState === 'hidden') { hiddenAt = Math.min(hiddenAt, performance.now()); vitals(); flush(); } }, true);
  addEventListener('pagehide', function () { vitals(); flush(); });
  setInterval(flush, 10000);

  addEventListener('error', function (e) { if (e.error || e.message) error(e.error || { name: 'Error', message: e.message, stack: e.filename ? e.filename + ':' + e.lineno + ':' + e.colno : '' }); else if (e.target && e.target !== w && (e.target.src || e.target.href)) error({ name: 'ResourceError', message: 'Không tải được ' + String(e.target.src || e.target.href).split('?')[0] }); }, true);
  addEventListener('unhandledrejection', function (e) { error(e.reason instanceof Error ? e.reason : { name: 'UnhandledRejection', message: String(e.reason) }); });

  // Đo lời gọi API; chỉ gắn traceparent cho origin đã khai báo để không làm hỏng CORS của bên thứ ba.
  var tp = function () { var id = hex(16); return { id: id, h: '00-' + id + '-' + hex(8) + '-01' }; };
  function done(method, u, t, status, id) {
    // Số, UUID trong đường dẫn được gộp lại để không tạo vô số tên API.
    var p = u.pathname.replace(/[0-9a-f]{8}-[0-9a-f-]{27,}|[0-9a-f]{16,}|\d+/gi, ':id');
    push('request', method + ' ' + (u.origin === location.origin ? '' : u.host) + p, performance.now() - t, { status: status, trace_id: id || '' });
  }
  var abs = function (u) { try { return new URL(u, location.href); } catch (e) { return null; } }, ours = function (u) { return !u || u.origin === base && u.pathname === '/rum/v1/events' || !/^http/.test(u.protocol); };
  var rawFetch = w.fetch && w.fetch.bind(w);
  if (rawFetch) w.fetch = function (input, init) {
    var isReq = typeof Request !== 'undefined' && input instanceof Request, u = abs(isReq ? input.url : input), t = performance.now(), m = ((init && init.method) || (isReq && input.method) || 'GET').toUpperCase(), id;
    if (ours(u)) return rawFetch(input, init);
    if (trace.indexOf(u.origin) >= 0) { var x = tp(), hd = new Headers((init && init.headers) || (isReq ? input.headers : undefined)); if (!hd.has('traceparent')) { hd.set('traceparent', x.h); id = x.id; init = Object.assign({}, init, { headers: hd }); } }
    return rawFetch(input, init).then(function (r) { done(m, u, t, r.status, id); return r; }, function (e) { if (!e || e.name !== 'AbortError') done(m, u, t, 0, id); throw e; });
  };
  var X = w.XMLHttpRequest && XMLHttpRequest.prototype;
  if (X) {
    var open = X.open, send = X.send, abort = X.abort;
    X.open = function (m, u) { this._vm = { m: String(m).toUpperCase(), u: abs(u) }; return open.apply(this, arguments); };
    X.abort = function () { if (this._vm) this._vm.x = true; return abort.apply(this, arguments); };
    X.send = function () { var s = this, v = s._vm; if (v && !ours(v.u)) { v.t = performance.now(); if (trace.indexOf(v.u.origin) >= 0) { var x = tp(); try { s.setRequestHeader('traceparent', x.h); v.id = x.id; } catch (e) { /* bỏ qua */ } } s.addEventListener('loadend', function () { if (!v.x) done(v.m, v.u, v.t, s.status, v.id); }, { once: true }); } return send.apply(s, arguments); };
  }
  w.vmonitor = { action: function (n, a) { push('action', n, 0, { attrs: a || {} }); }, error: error, flush: flush };
  view();
})();
