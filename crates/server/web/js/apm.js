// APM: dịch vụ, bản đồ, trace, lỗi và trải nghiệm người dùng.
import { h, s, get, post, go, card, head, table, stat, statu, empty, load, range, rangePicker, fmt, int, time, agoEl, btn, linkBtn, status, notice, kv, code, seg, icon, searchBox } from './core.js';
import { lineChart, barChart, rank, tableBtn, color } from './charts.js';
import { line } from './logs.js';
import { marks } from './ops.js';

const P = pid => `/projects/${pid}`;
const PEER = { db: 'Cơ sở dữ liệu', messaging: 'Hàng đợi' };
// Lưu lượng thấp hiển thị theo phút để không ra số lẻ khó đọc.
const flow = (n, secs) => n / secs >= 1 ? [fmt(n / secs), 'req/giây'] : [fmt(n / secs * 60), 'req/phút'];
const LANG = { nodejs: 'Node.js', go: 'Go', java: 'Java', dotnet: '.NET', php: 'PHP', python: 'Python', ruby: 'Ruby', rust: 'Rust', cpp: 'C++', webjs: 'JavaScript' };
const rate = x => x.n ? 100 * x.errors / x.n : 0;
const errCell = x => h('span', { class: rate(x) >= 5 ? 'errline strong' : '' }, fmt(rate(x), 'percent'));
const svcHref = (pid, n) => `/p/${pid}/services/${encodeURIComponent(n)}`;
const noTrace = pid => empty('Chưa có trace trong khoảng này. Gắn OpenTelemetry vào ứng dụng để thấy dịch vụ, độ trễ và lỗi.', linkBtn('Hướng dẫn kết nối', `/p/${pid}/connect`, { kind: 'primary' }));

export function services({ pid }) {
  const body = load(async () => {
    const r = range.max(31 * 864e5), l = await post(P(pid) + '/query/services', r), secs = (r.to - r.from) / 1000;
    if (!l.length) return card(null, noTrace(pid));
    return h('section.card.flush', h('div.body', table([{ label: 'Dịch vụ', get: x => [h('a.strong', { href: '#' + svcHref(pid, x.service) }, x.service), h('div.sub', LANG[x.language] || x.language)] }, { label: 'Lưu lượng', num: true, get: x => flow(x.n, secs).join(' ') }, { label: 'Tỷ lệ lỗi', num: true, get: errCell }, { label: 'Trung vị', num: true, get: x => fmt(x.p50, 'ms') }, { label: 'p95', num: true, get: x => fmt(x.p95, 'ms') }, { label: 'p99', num: true, get: x => fmt(x.p99, 'ms') }, { label: 'Apdex', num: true, get: x => fmt(x.apdex) }], l, { onrow: x => go(svcHref(pid, x.service)) })));
  });
  return [head('Dịch vụ', null, rangePicker(() => body.reload()), linkBtn('Bản đồ dịch vụ', `/p/${pid}/map`, { ic: 'flow' })), body];
}

export function service({ pid, name }) {
  const body = load(async () => {
    const r = range.max(31 * 864e5), [ev, d, errs] = await Promise.all([marks(pid, r, name), post(P(pid) + '/query/service', { ...r, name }), post(P(pid) + '/query/errors', { ...r, service: name })]), t = d.total, secs = (r.to - r.from) / 1000;
    if (!t?.n) return card(null, noTrace(pid));
    const S = (k, f) => d.series.map(x => [x.t * 1000, f ? f(x) : x[k]]), o = { ...r, step: d.step, marks: ev };
    const c1 = lineChart([{ name: 'Request mỗi phút', points: S('n', x => x.n / d.step * 60) }], { ...o, unit: '' }), c2 = lineChart([{ name: 'Tỷ lệ lỗi', points: S('', rate), color: 'var(--critical)' }], { ...o, unit: 'percent' }), c3 = lineChart([['p50', 'Trung vị'], ['p95', 'p95'], ['p99', 'p99']].map(([k, n]) => ({ name: n, points: S(k) })), { ...o, unit: 'ms' });
    const red = [{ label: 'Lượt', num: true, get: x => fmt(x.n) }, { label: 'Lỗi', num: true, get: errCell }, { label: 'p50', num: true, get: x => fmt(x.p50, 'ms') }, { label: 'p95', num: true, get: x => fmt(x.p95, 'ms') }];
    return [h('div.stats', stat('Lưu lượng', flow(t.n, secs)[0], { unit: flow(t.n, secs)[1] }), statu('Tỷ lệ lỗi', rate(t), 'percent', { note: `${fmt(t.errors)} lỗi` }), statu('p95', t.p95, 'ms'), stat('Apdex', fmt(t.apdex), { note: 'Ngưỡng hài lòng 500 ms' })),
      h('div.grid', card('Request mỗi phút', c1, { cls: 'w4', right: tableBtn(c1) }), card('Tỷ lệ lỗi', c2, { cls: 'w4', right: tableBtn(c2) }), card('Thời gian xử lý', c3, { cls: 'w4', right: tableBtn(c3) })),
      card('Chức năng', table([{ label: 'Tên', get: x => h('span.mono', x.name) }, ...red, { label: 'p99', num: true, get: x => fmt(x.p99, 'ms') }, { label: 'Tổng thời gian', num: true, get: x => fmt(x.avg * x.n, 'ms') }], d.operations, { onrow: x => go(`/p/${pid}/traces?service=${encodeURIComponent(name)}&operation=${encodeURIComponent(x.name)}`) }), { cls: 'flush' }),
      h('div.grid', card('Phụ thuộc', table([{ label: 'Gọi tới', get: x => [x.peer, h('div.sub', PEER[x.peer_type] || 'Dịch vụ hoặc máy chủ khác')] }, ...red], d.dependencies, { empty: 'Dịch vụ này không gọi ra ngoài.' }), { cls: 'w6 flush' }), card('Phiên bản', table([{ label: 'Phiên bản', get: x => x.release || 'Không khai báo' }, ...red], d.releases), { cls: 'w6 flush' })),
      card('Lỗi', errTable(pid, errs), { cls: 'flush' })];
  }, 'stack');
  return [h('a', { href: `#/p/${pid}/services` }, '← Dịch vụ'), head(name, null, rangePicker(() => body.reload()), linkBtn('Trace', `/p/${pid}/traces?service=${encodeURIComponent(name)}`, { ic: 'trace' }), linkBtn('Log', `/p/${pid}/logs?q=${encodeURIComponent(`service:"${name}"`)}`, { ic: 'log' })), body];
}

export function map({ pid }) {
  const body = load(async () => {
    const r = range.max(864e5 - 1000), d = await post(P(pid) + '/query/service-map', r);
    if (!d.services.length) return card(null, noTrace(pid));
    const nodes = new Map(d.services.map(x => [x.service, { id: x.service, sub: `${fmt(rate(x), 'percent')} lỗi, p95 ${fmt(x.p95, 'ms')}`, bad: rate(x) >= 5, svc: true }]));
    for (const e of d.external) if (!nodes.has(e.target)) nodes.set(e.target, { id: e.target, sub: PEER[e.peer_type] || 'Bên ngoài' });
    for (const e of d.edges) for (const k of [e.source, e.target]) if (!nodes.has(k)) nodes.set(k, { id: k, sub: '', svc: true });
    const seen = new Set(), edges = [...d.edges, ...d.external].filter(e => { const k = e.source + '\0' + e.target; return e.source !== e.target && !seen.has(k) && seen.add(k); });
    // Xếp tầng theo đường đi dài nhất; giới hạn số vòng lặp nên chu trình không gây treo.
    const lv = new Map([...nodes.keys()].map(k => [k, 0]));
    for (let i = 0, ch = true; ch && i < Math.min(nodes.size, 12); i++) { ch = false; for (const e of edges) if (lv.get(e.target) <= lv.get(e.source) && lv.get(e.source) < 11) { lv.set(e.target, lv.get(e.source) + 1); ch = true; } }
    const cols = []; for (const [k, l] of lv) (cols[l] ||= []).push(nodes.get(k)); const C = cols.filter(Boolean), W = 196, H = 54, GX = 108, GY = 26, hgt = Math.max(...C.map(c => c.length)) * (H + GY) + 20;
    C.forEach((c, x) => c.forEach((n, y) => { n.x = 10 + x * (W + GX); n.y = (hgt - c.length * (H + GY) + GY) / 2 + y * (H + GY); }));
    const mx = Math.max(...edges.map(e => e.n), 1), w = C.length * (W + GX) - GX + 20, cut = t => t.length > 24 ? t.slice(0, 23) + '…' : t;
    const g = s('svg', { width: w, height: hgt, viewBox: `0 0 ${w} ${hgt}`, role: 'group', 'aria-label': 'Bản đồ dịch vụ' }, s('defs', {}, ['var(--quiet)', 'var(--critical)'].map((c, i) => s('marker', { id: 'ar' + i, viewBox: '0 0 8 8', refX: 7, refY: 4, markerWidth: 7, markerHeight: 7, markerUnits: 'userSpaceOnUse', orient: 'auto' }, s('path', { d: 'M0 0 8 4 0 8z', fill: c })))),
      edges.map(e => { const a = nodes.get(e.source), b = nodes.get(e.target), back = b.x <= a.x, bad = rate(e) >= 5, x1 = back ? a.x : a.x + W, x2 = back ? b.x + W : b.x, y1 = a.y + H / 2, y2 = b.y + H / 2, k = (x2 - x1) / 2;
        return [s('path', { class: 'edge' + (bad ? ' bad' : ''), 'stroke-width': 1.2 + 3 * e.n / mx, 'marker-end': `url(#ar${+bad})`, d: `M${x1} ${y1}C${x1 + k} ${y1} ${x2 - k} ${y2} ${x2 - (back ? -2 : 2)} ${y2}` }, s('title', {}, `${e.source} → ${e.target}: ${fmt(e.n)} lượt, ${fmt(rate(e), 'percent')} lỗi, p95 ${fmt(e.p95, 'ms')}`)), s('text', { class: 'el', x: x1 + (x2 - x1) * .5, y: (y1 + y2) / 2 - 5, 'text-anchor': 'middle' }, `${fmt(e.n)} · ${fmt(e.p95, 'ms')}`)]; }),
      [...nodes.values()].map(n => s('g', { class: 'node' + (n.bad ? ' bad' : ''), transform: `translate(${n.x} ${n.y})`, tabindex: n.svc ? 0 : null, role: n.svc ? 'link' : null, onclick: () => n.svc && go(svcHref(pid, n.id)), onkeydown: e => { if (e.key === 'Enter' && n.svc) go(svcHref(pid, n.id)); } }, s('title', {}, n.id), s('rect', { width: W, height: H, rx: n.svc ? 9 : 2, 'stroke-dasharray': n.svc ? null : '4 3' }), s('text', { x: 14, y: 23 }, cut(n.id)), s('text', { class: 'sub', x: 14, y: 40 }, (n.bad ? '▲ ' : '') + n.sub))));
    return [card(null, h('div.map', g)), h('p.small.muted', 'Khung liền là dịch vụ, khung đứt là thành phần bên ngoài. Trên mỗi đường là số lượt gọi và p95. Màu đỏ cùng dấu ▲ là tỷ lệ lỗi từ 5% trở lên.'),
      card('Các kết nối', table([{ label: 'Từ', get: e => e.source }, { label: 'Đến', get: e => e.target }, { label: 'Lượt gọi', num: true, get: e => fmt(e.n) }, { label: 'Lỗi', num: true, get: errCell }, { label: 'p95', num: true, get: e => fmt(e.p95, 'ms') }], edges), { cls: 'flush' })];
  }, 'stack');
  return [head('Bản đồ dịch vụ', range.mins > 1440 ? 'Bản đồ hiển thị tối đa 24 giờ gần nhất.' : null, rangePicker(() => body.reload())), body];
}

export async function traces({ pid, query }) {
  const f = { service: query.service || '', operation: query.operation || '', errors: query.errors === '1', sort: query.sort || '', min_ms: null, trace_id: '' };
  const sv = await post(P(pid) + '/query/services', range.max(31 * 864e5)), box = h('div');
  const draw = () => box.replaceChildren(load(async () => table([{ label: 'Trace', get: t => [h('a.strong', { href: `#/p/${pid}/traces/${t.trace_id}` }, t.name), h('div.sub', t.service)] }, { label: 'Thời gian xử lý', num: true, get: t => fmt(t.duration_ms, 'ms') }, { label: 'Kết quả', get: t => t.errors ? status('critical', `${t.errors} span lỗi`) : status('good', 'Thành công') }, { label: 'Span', num: true, get: t => t.spans }, { label: 'Dịch vụ', num: true, get: t => t.services }, { label: 'Mã HTTP', num: true, get: t => t.http_status || '–' }, { label: 'Thời điểm', get: t => time(t.ts), cls: 'fit' }],
    await post(P(pid) + '/query/traces', { ...range.max(31 * 864e5), ...f }), { onrow: t => go(`/p/${pid}/traces/${t.trace_id}`), empty: 'Không có trace khớp bộ lọc trong khoảng này.' })));
  const sel = h('select.input', { 'aria-label': 'Dịch vụ', style: { width: '200px' }, onchange: e => { f.service = e.target.value; draw(); } }, h('option', { value: '' }, 'Mọi dịch vụ'), sv.map(x => h('option', { value: x.service }, x.service))); sel.value = f.service;
  draw();
  return [head('Trace', null, rangePicker(draw)), h('div.row.wrap', sel, h('input.input', { style: { width: '230px' }, 'aria-label': 'Tên chức năng', placeholder: 'Tên chức năng', value: f.operation, onchange: e => { f.operation = e.target.value.trim(); draw(); } }), h('input.input', { type: 'number', min: 0, style: { width: '150px' }, 'aria-label': 'Lâu hơn (ms)', placeholder: 'Lâu hơn (ms)', onchange: e => { f.min_ms = e.target.value === '' ? null : +e.target.value; draw(); } }), h('input.input.mono', { style: { width: '280px' }, 'aria-label': 'Trace ID', placeholder: 'Trace ID', onchange: e => { f.trace_id = e.target.value.trim(); draw(); } }), seg([[false, 'Tất cả'], [true, 'Chỉ lỗi']], f.errors, v => { f.errors = v; draw(); }), seg([['', 'Mới nhất'], ['slowest', 'Chậm nhất']], f.sort, v => { f.sort = v; draw(); })), h('section.card.flush', h('div.body', box))];
}

const arr = v => { try { return typeof v === 'string' ? JSON.parse(v || '[]') : v || []; } catch { return []; } };
export async function trace({ pid, id }) {
  const d = await get(`${P(pid)}/traces/${id}`), sp = d.spans, by = new Map(sp.map(x => [x.span_id, x])), kids = new Map(), root = [];
  for (const x of sp) { x.start_us = +x.start_us; x.duration_us = +x.duration_us; if (by.has(x.parent_id) && x.parent_id !== x.span_id) (kids.get(x.parent_id) || kids.set(x.parent_id, []).get(x.parent_id)).push(x); else root.push(x); }
  const t0 = Math.min(...sp.map(x => x.start_us)), t1 = Math.max(...sp.map(x => x.start_us + x.duration_us)), T = Math.max(1, t1 - t0), sv = [...new Set(sp.map(x => x.service))].sort(), col = n => { const i = sv.indexOf(n); return i < 8 ? color(i) : 'var(--quiet)'; }, side = h('div');
  const show = (x, el) => { wf.querySelectorAll('.on').forEach(e => e.classList.remove('on')); el?.classList.add('on'); const ev = arr(x.events); side.replaceChildren(card(x.name, h('div.stack', h('div.wrapst', x.error ? status('critical', h('span', x.status_message || 'Lỗi')) : status('good', 'Thành công')), kv({ 'Dịch vụ': h('a', { href: '#' + svcHref(pid, x.service) }, x.service), 'Loại': x.kind, 'Bắt đầu sau': fmt((x.start_us - t0) / 1000, 'ms'), 'Thời gian': fmt(x.duration_us / 1000, 'ms'), 'Gọi tới': x.peer, 'Span ID': h('code', x.span_id) }), ev.map(e => h('div.stack.tight', h('h3', e.name === 'exception' ? 'Ngoại lệ' : e.name), e.attrs?.['exception.type'] && h('div', h('b', e.attrs['exception.type']), ' ', e.attrs['exception.message']), e.attrs?.['exception.stacktrace'] ? code(e.attrs['exception.stacktrace']) : e.name !== 'exception' && kv(e.attrs || {}))), h('h3', 'Thuộc tính'), kv(x.attrs || {}), h('h3', 'Tài nguyên'), kv(x.resource || {})))); };
  const rows = [], walk = (l, dep) => l.sort((a, b) => a.start_us - b.start_us).forEach(x => { const a = (x.start_us - t0) / T * 100, w = x.duration_us / T * 100, el = h('button.s', { type: 'button', onclick: () => show(x, el) }, h('span.n', { style: { 'padding-left': 14 + Math.min(dep, 14) * 14 + 'px' } }, h('i.key.sq', { style: { background: col(x.service) } }), !!x.error && status('critical', h('span', { style: { position: 'absolute', opacity: 0 } }, 'lỗi')), h('span.trunc', { title: `${x.service}: ${x.name}` }, x.name)), h('span.t', h('i', { style: { left: a + '%', width: Math.min(w, 100 - a) + '%', background: col(x.service) } }), h('b', { style: a + w > 78 ? { right: 100 - a + '%', 'margin-right': '6px' } : { left: a + w + '%', 'margin-left': '6px' } }, fmt(x.duration_us / 1000, 'ms')))); rows.push([x, el]); walk(kids.get(x.span_id) || [], dep + 1); });
  const wf = h('div.wf'); walk(root, 0); wf.append(...rows.map(r => r[1])); const first = rows.find(r => r[0].error && !(kids.get(r[0].span_id) || []).some(k => k.error)) || rows[0]; show(...first);
  const missing = root.length > 1 || (root[0].parent_id && !by.has(root[0].parent_id));
  return [h('a', { href: `#/p/${pid}/traces` }, '← Trace'), head(root[0].name, h('span', h('code', id), ' lúc ', time(t0 / 1000))), h('div.stats', statu('Tổng thời gian', T / 1000, 'ms'), stat('Span', int(sp.length)), stat('Dịch vụ', int(sv.length)), stat('Span lỗi', int(sp.filter(x => x.error).length))), missing && notice('warning', 'Một số span cha không có trong dữ liệu, có thể do lấy mẫu hoặc chưa gửi tới.'),
    h('div.grid', card('Dòng thời gian', [h('div.legend', { style: { padding: '0 16px 10px', margin: 0 } }, sv.map(n => h('span', h('i.key.sq', { style: { background: col(n) } }), n))), wf], { cls: 'w8 flush' }), h('div.w4', side)), card(`Log liên quan (${d.logs.length})`, d.logs.length ? h('div.logs', d.logs.map(l => line(pid, l))) : empty('Không có log nào mang trace ID này.'), { cls: 'flush' })];
}

const ORIGIN = { span: 'Trace', log: 'Log', browser: 'Trình duyệt', android: 'Android', ios: 'iOS' };
const errTable = (pid, l) => table([{ label: 'Lỗi', get: e => [h('a.strong', { href: `#/p/${pid}/errors/${e.fingerprint}` }, e.type || 'Lỗi'), h('div.sub', { style: { 'word-break': 'break-word' } }, e.message.slice(0, 200))] }, { label: 'Nơi phát sinh', get: e => [e.service, h('div.sub', ORIGIN[e.origin] || e.origin)] }, { label: 'Số lần', num: true, get: e => fmt(e.n) }, { label: 'Lần đầu', get: e => agoEl(e.first_ms), cls: 'fit' }, { label: 'Gần nhất', get: e => agoEl(e.last_ms), cls: 'fit' }], l, { empty: 'Không có lỗi nào trong khoảng này.', onrow: e => go(`/p/${pid}/errors/${e.fingerprint}`) });
export function errors({ pid }) {
  let list = [], q = ''; const box = h('div'), draw = () => box.replaceChildren(errTable(pid, list.filter(e => `${e.type} ${e.message} ${e.service}`.toLowerCase().includes(q))));
  const body = load(async () => { list = await post(P(pid) + '/query/errors', range.max(31 * 864e5)); draw(); return box; });
  return [head('Lỗi', 'Lỗi cùng nguyên nhân được gom thành một nhóm, kể cả khi số đơn hay địa chỉ khác nhau.', rangePicker(() => body.reload())), searchBox('Tìm theo loại lỗi, nội dung, dịch vụ', v => { q = v.toLowerCase(); draw(); }), h('section.card.flush', h('div.body', body))];
}
export function error({ pid, fp }) {
  const body = load(async () => { const r = range.max(31 * 864e5), d = await post(P(pid) + '/query/error', { ...r, fingerprint: fp }), x = d.samples[0]; if (!x) return card(null, empty('Không có lần xuất hiện nào trong khoảng này. Thử mở rộng thời gian.'));
    return [h('div', h('h1', x.type || 'Lỗi'), h('p.muted', x.message)), card('Số lần xuất hiện', barChart(d.series.map(p => ({ t: p.t, n: p.n })), ['n'], { step: d.step, ...r, names: { n: 'Số lần' }, colors: { n: 'var(--critical)' } })),
      h('div.grid', card('Vị trí trong mã nguồn', x.stack ? code(x.stack) : empty('Lỗi này không kèm stack trace.'), { cls: 'w8' }), card('Lần gần nhất', h('div.stack', kv({ 'Thời điểm': time(x.ts_ms), 'Dịch vụ': x.service, 'Nơi phát sinh': ORIGIN[x.origin] || x.origin, 'Chức năng': x.operation, 'Phiên bản': x.release }), x.trace_id && linkBtn('Mở trace', `/p/${pid}/traces/${x.trace_id}`, { ic: 'trace' })), { cls: 'w4' })),
      card('Các lần gần đây', table([{ label: 'Thời điểm', get: i => time(i.ts_ms) }, { label: 'Nội dung', get: i => i.message.slice(0, 160) }, { label: 'Chức năng', get: i => i.operation }, { label: 'Phiên bản', get: i => i.release || '–' }, { label: '', cls: 'fit', get: i => i.trace_id && h('a', { href: `#/p/${pid}/traces/${i.trace_id}` }, 'Trace') }], d.samples), { cls: 'flush' })]; }, 'stack');
  return [h('div.row', h('a', { href: `#/p/${pid}/errors` }, '← Lỗi'), h('span.right', rangePicker(() => body.reload()))), body];
}

// Ngưỡng tốt/kém theo tài liệu Core Web Vitals của Google.
const VT = { LCP: ['Hiển thị nội dung chính', 2500, 4000, 'ms'], INP: ['Phản hồi thao tác', 200, 500, 'ms'], CLS: ['Xê dịch bố cục', .1, .25, ''], FCP: ['Hiển thị đầu tiên', 1800, 3000, 'ms'], TTFB: ['Phản hồi máy chủ', 800, 1800, 'ms'], FID: ['Trễ thao tác đầu', 100, 300, 'ms'] };
const vs = (k, v) => v <= VT[k][1] ? ['good', 'Tốt'] : v <= VT[k][2] ? ['warning', 'Cần cải thiện'] : ['critical', 'Kém'];
export function rum({ pid, query }) {
  let app = query.app || '';
  const body = load(async () => {
    const r = range.max(31 * 864e5), d = await post(P(pid) + '/query/rum', { ...r, name: app }), t = d.total;
    if (!d.apps.length) return card(null, empty('Chưa có dữ liệu người dùng. Dán một thẻ script vào website để đo tốc độ tải, lỗi JavaScript và lời gọi API thật.', linkBtn('Lấy mã nhúng', `/p/${pid}/connect`, { kind: 'primary' })));
    const val = d.vitals.filter(v => VT[v.name]).sort((a, b) => Object.keys(VT).indexOf(a.name) - Object.keys(VT).indexOf(b.name)), o = { ...r, step: d.step };
    const v = (k, x) => x == null || !x ? '–' : h('span', { title: vs(k, x)[1] }, status(vs(k, x)[0], fmt(x, VT[k][3]))), series = k => ({ name: k, points: d.vital_series.filter(x => x.name === k).map(x => [x.t * 1000, x.p75]) });
    const DN = { browser: 'Trình duyệt', os: 'Hệ điều hành', device: 'Thiết bị', release: 'Phiên bản' };
    return [d.apps.length > 1 && h('div.row', h('span.muted', 'Ứng dụng'), seg([['', 'Tất cả'], ...d.apps.map(a => [a.app, a.app])], app, x => { app = x; body.reload(); })),
      h('div.stats', stat('Lượt xem', fmt(t.views)), stat('Phiên', fmt(t.sessions)), statu('Phiên gặp lỗi', t.sessions ? 100 * t.error_sessions / t.sessions : null, 'percent', { note: `${fmt(t.errors)} lỗi` }), statu('Lời gọi API lỗi', t.requests ? 100 * t.failed_requests / t.requests : null, 'percent', { note: `${fmt(t.requests)} lời gọi` })),
      val.length > 0 && card('Tốc độ trải nghiệm, phân vị 75', h('div.stats', { style: { border: 0 } }, val.map(x => h('div.stat', h('div.k', VT[x.name][0]), h('div.v', fmt(x.p75, VT[x.name][3])), h('div.n.row', x.name, status(...vs(x.name, x.p75))))))),
      h('div.grid', card('Lượt xem và lỗi', barChart(d.series, ['views', 'errors'], { ...o, height: 200, names: { views: 'Lượt xem', errors: 'Lỗi' }, colors: { views: 'var(--s1)', errors: 'var(--critical)' } }), { cls: 'w6' }), card('LCP và TTFB, phân vị 75', lineChart([series('LCP'), series('TTFB')].filter(s => s.points.length), { ...o, unit: 'ms' }), { cls: 'w6' })),
      card('Trang', table([{ label: 'Trang', get: p => p.page || '(trống)' }, { label: 'Lượt xem', num: true, get: p => fmt(p.views) }, { label: 'Lỗi', num: true, get: p => fmt(p.errors) }, { label: 'LCP', get: p => v('LCP', p.lcp) }, { label: 'INP', get: p => v('INP', p.inp) }, { label: 'CLS', get: p => v('CLS', p.cls) }], d.pages), { cls: 'flush' }),
      h('div.grid', card('Lời gọi API', table([{ label: 'API', get: x => h('span.mono', x.name) }, { label: 'Lượt', num: true, get: x => fmt(x.n) }, { label: 'p95', num: true, get: x => fmt(x.p95, 'ms') }, { label: 'Lỗi', num: true, get: x => fmt(100 * x.failed / x.n, 'percent') }], d.requests, { empty: 'Chưa ghi nhận lời gọi API.' }), { cls: 'w6 flush' }), card('Người dùng theo', h('div.grid', Object.entries(DN).map(([k, l]) => h('div.w6.stack.tight', h('h3', l), rank(d.dims.filter(x => x.dim === k).slice(0, 5).map(x => ({ name: x.value, value: x.sessions })))))), { cls: 'w6' })),
      h('div', linkBtn('Xem lỗi trình duyệt và di động', `/p/${pid}/errors`, { ic: 'bug' }))];
  }, 'stack');
  return [head('Trải nghiệm người dùng', 'Số liệu đo từ trình duyệt và ứng dụng của người dùng thật.', rangePicker(() => body.reload())), body];
}
