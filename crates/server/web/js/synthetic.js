// Bài kiểm tra Synthetic và SLO/SLA.
import { h, get, post, patch, del, go, card, head, table, stat, statu, empty, load, range, rangePicker, fmt, int, time, agoEl, btn, linkBtn, confirm, toast, formDialog, can, store, status, notice, kv, seg } from './core.js';
import { lineChart, barChart, tableBtn, color } from './charts.js';
import { upgrade } from './logs.js';
import { every, refresh } from './main.js';

const P = pid => `/projects/${pid}`;
export const KIND = { http: 'HTTP(S)', tcp: 'TCP', ping: 'Ping', ssl: 'Chứng chỉ TLS', links: 'Liên kết hỏng', scenario: 'Kịch bản' };
const IV = [[10, '10 giây'], [30, '30 giây'], [60, '1 phút'], [300, '5 phút'], [600, '10 phút'], [1800, '30 phút'], [3600, '1 giờ'], [86400, '1 ngày']];
const state = c => { const l = c.locations; if (!c.enabled) return ['none', 'Tạm dừng']; if (!l.some(x => x.last_at)) return ['none', 'Đang chờ kết quả']; const bad = l.filter(x => x.ok === false && x.last_at); return !bad.length ? ['good', 'Hoạt động'] : bad.length < l.length ? ['warning', `Lỗi ở ${bad.length}/${l.length} vị trí`] : ['critical', 'Lỗi']; };
const lines = t => (t || '').split('\n').map(x => x.trim()).filter(Boolean);
const heads = t => Object.fromEntries(lines(t).map(l => { const i = l.indexOf(':'); if (i < 1) throw new Error(`Header "${l}" cần dạng Tên: giá trị`); return [l.slice(0, i).trim(), l.slice(i + 1).trim()]; }));
const headText = o => Object.entries(o || {}).map(([k, v]) => `${k}: ${v}`).join('\n');

const T = [['status', 'Mã trạng thái'], ['latency_ms', 'Thời gian phản hồi (ms)'], ['body', 'Nội dung'], ['json', 'Giá trị JSON'], ['header', 'Header']], O = [['eq', 'bằng'], ['ne', 'khác'], ['lt', 'nhỏ hơn'], ['gt', 'lớn hơn'], ['contains', 'chứa'], ['not_contains', 'không chứa'], ['matches', 'khớp biểu thức'], ['exists', 'có tồn tại']];
const sel = (opts, v, on, label) => { const e = h('select.input', { 'aria-label': label, onchange: x => on(x.target.value) }, opts.map(([a, b]) => h('option', { value: a }, b))); e.value = v; return e; };
function assertEditor(list) {
  const box = h('div.stack.tight');
  const draw = () => box.replaceChildren(...list.map((a, i) => h('div.row.wrap', h('div', { style: { width: '190px' } }, sel(T, a.target, v => { a.target = v; draw(); }, 'Đối tượng')), ['json', 'header'].includes(a.target) && h('input.input.mono', { style: { width: '150px' }, 'aria-label': 'Đường dẫn', placeholder: a.target === 'json' ? '/data/status' : 'content-type', value: a.path || '', oninput: e => { a.path = e.target.value; } }), h('div', { style: { width: '150px' } }, sel(O, a.op, v => { a.op = v; draw(); }, 'Phép so sánh')), a.op !== 'exists' && h('input.input.grow', { style: { width: '120px' }, 'aria-label': 'Giá trị', value: a.value || '', oninput: e => { a.value = e.target.value; } }), btn('', () => { list.splice(i, 1); draw(); }, { ic: 'x', kind: 'quiet sm', title: 'Bỏ điều kiện' }))),
    h('div', btn('Thêm điều kiện', () => { list.push({ target: 'status', op: 'eq', value: '200', path: '' }); draw(); }, { ic: 'plus', kind: 'sm' })));
  draw(); return box;
}
function stepEditor(steps) {
  const box = h('div.stack.tight');
  const draw = () => box.replaceChildren(...steps.map((s, i) => h('div.card', h('div.body.stack.tight', h('div.row', h('span.tag', i + 1), h('input.input.grow', { 'aria-label': 'Tên bước', placeholder: 'Đăng nhập', value: s.name || '', oninput: e => { s.name = e.target.value; } }), btn('', () => { steps.splice(i, 1); draw(); }, { ic: 'trash', kind: 'quiet sm', title: 'Bỏ bước' })),
    h('div.row', h('div', { style: { width: '104px' } }, sel(['GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'HEAD'].map(m => [m, m]), s.method ||= 'GET', v => { s.method = v; }, 'Phương thức')), h('input.input.mono.grow', { 'aria-label': 'URL', placeholder: 'https://api.example.vn/me?token={{token}}', value: s.url || '', oninput: e => { s.url = e.target.value; } })),
    h('div.row.top.wrap', h('textarea.input.mono.grow', { rows: 2, 'aria-label': 'Header', placeholder: 'Authorization: Bearer {{token}}', oninput: e => { s.h = e.target.value; }, value: s.h ??= headText(s.headers) }), h('textarea.input.mono.grow', { rows: 2, 'aria-label': 'Nội dung gửi', placeholder: '{"user":"demo"}', oninput: e => { s.body = e.target.value || null; }, value: s.body || '' })),
    h('div.small.muted', 'Điều kiện đạt'), assertEditor(s.assertions ||= []), h('div.small.muted', 'Lưu biến cho bước sau, dùng lại bằng {{tên}}'),
    ...(s.extract ||= []).map((x, j) => h('div.row', h('input.input.mono', { 'aria-label': 'Tên biến', placeholder: 'token', value: x.name, oninput: e => { x.name = e.target.value; } }), sel([['json', 'từ JSON'], ['header', 'từ header'], ['regex', 'từ biểu thức']], x.from, v => { x.from = v; }, 'Lấy từ'), h('input.input.mono', { 'aria-label': 'Đường dẫn', placeholder: '/data/token', value: x.path, oninput: e => { x.path = e.target.value; } }), btn('', () => { s.extract.splice(j, 1); draw(); }, { ic: 'x', kind: 'quiet sm', title: 'Bỏ biến' }))), h('div', btn('Thêm biến', () => { s.extract.push({ name: '', from: 'json', path: '' }); draw(); }, { ic: 'plus', kind: 'sm' }))))),
    h('div', btn('Thêm bước', () => { steps.push({}); draw(); }, { ic: 'plus', kind: 'sm' })));
  draw(); return box;
}

async function editCheck(pid, c, done) {
  const locs = await get(P(pid) + '/locations'), Q = store.project.quotas, s = structuredClone(c?.spec || {}), steps = s.steps?.length ? s.steps : [{}], asserts = s.assertions || (c ? [] : [{ target: 'status', op: 'lt', value: '400', path: '' }]), is = (...k) => v => k.includes(v.kind), min = Math.max(10, Q.min_interval_secs || 300);
  const kinds = Object.entries(KIND).filter(([k]) => Q.scenario || !['links', 'scenario'].includes(k));
  formDialog(c ? 'Sửa bài kiểm tra' : 'Tạo bài kiểm tra', [
    { name: 'name', label: 'Tên', value: c?.name, required: true, placeholder: 'Trang chủ' }, { name: 'kind', label: 'Loại', type: 'select', options: kinds, value: s.kind || 'http' },
    { name: 'url', label: 'URL', value: s.url, placeholder: 'https://example.vn', required: true, full: true, show: is('http', 'links') }, { name: 'host', label: 'Tên miền hoặc IP', value: s.host, placeholder: 'example.vn', required: true, show: is('tcp', 'ping', 'ssl') }, { name: 'port', label: 'Cổng', type: 'number', value: s.port ?? 443, required: true, show: is('tcp', 'ssl') },
    { name: 'count', label: 'Số gói Ping', type: 'number', value: s.count ?? 3, show: is('ping') }, { name: 'min_days', label: 'Báo lỗi khi còn dưới (ngày)', type: 'number', value: s.min_days ?? 14, show: is('ssl') }, { name: 'max_links', label: 'Số liên kết tối đa', type: 'number', value: s.max_links ?? 50, show: is('links') },
    { name: 'method', label: 'Phương thức', type: 'select', options: ['GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'HEAD', 'OPTIONS'].map(m => [m, m]), value: s.method || 'GET', show: is('http') }, { name: 'asserts', label: 'Đạt khi', type: 'custom', el: assertEditor(asserts), read: () => asserts, show: is('http') },
    { name: 'headers', label: 'Header', type: 'textarea', rows: 2, mono: true, value: headText(s.headers), placeholder: 'Authorization: Bearer …', hint: 'Mỗi dòng một header. Được mã hóa khi lưu.', show: is('http') }, { name: 'body', label: 'Nội dung gửi', type: 'textarea', rows: 2, mono: true, value: s.body, show: v => v.kind === 'http' && !['GET', 'HEAD'].includes(v.method) },
    { name: 'verify_tls', label: 'Kiểm tra chứng chỉ TLS hợp lệ', type: 'checkbox', value: s.verify_tls ?? true, show: is('http') }, { name: 'follow_redirects', label: 'Đi theo chuyển hướng', type: 'checkbox', value: s.follow_redirects ?? true, show: is('http') },
    { name: 'steps', label: 'Các bước', type: 'custom', el: stepEditor(steps), read: () => steps, show: is('scenario') },
    { name: 'interval_secs', label: 'Tần suất', type: 'select', options: IV.filter(([v]) => v >= min || v === c?.interval_secs).map(([v, l]) => [String(v), l]), value: String(c?.interval_secs ?? Math.max(min, 60)), hint: min > 60 ? `Gói hiện tại cho phép nhanh nhất ${fmt(min, 's')}.` : null }, { name: 'timeout_s', label: 'Thời gian chờ tối đa (giây)', type: 'number', value: (c?.timeout_ms ?? 10000) / 1000, min: 1, max: 60 },
    { name: 'retries', label: 'Số lần thử lại trước khi báo lỗi', type: 'number', value: c?.retries ?? 1, min: 0, max: 5 },
    { name: 'location_ids', label: 'Vị trí giám sát', type: 'multi', options: locs.map(l => [l.id, h('span', l.name, ' ', h('span.muted', [l.region, l.private && 'riêng', !l.online && 'đang ngoại tuyến'].filter(Boolean).join(', ')))]), value: c ? c.locations.map(l => l.id) : locs.filter(l => l.online).slice(0, 1).map(l => l.id), none: 'Chưa có vị trí nào. Thêm vị trí riêng trong phần Tổ chức.' }],
    async v => {
      if (!v.location_ids.length) throw new Error('Chọn ít nhất một vị trí giám sát.');
      const spec = { http: () => ({ url: v.url, method: v.method, headers: heads(v.headers), body: v.body || null, verify_tls: v.verify_tls, follow_redirects: v.follow_redirects, assertions: v.asserts }), tcp: () => ({ host: v.host, port: v.port }), ping: () => ({ host: v.host, count: v.count }), ssl: () => ({ host: v.host, port: v.port, min_days: v.min_days }), links: () => ({ url: v.url, max_links: v.max_links }), scenario: () => ({ steps: v.steps.map(({ h: t, ...x }, i) => ({ ...x, name: x.name || `Bước ${i + 1}`, url: x.url || '', headers: heads(t) })) }) }[v.kind]();
      const b = { name: v.name, spec: { kind: v.kind, ...spec }, interval_secs: +v.interval_secs, timeout_ms: Math.round(v.timeout_s * 1000), retries: v.retries, location_ids: v.location_ids };
      const r = c ? await patch(`${P(pid)}/checks/${c.id}`, b) : await post(P(pid) + '/checks', b);
      toast('Đã lưu, kết quả đầu tiên có sau vài giây'); done(r);
    }, { cls: 'wide', submit: c ? 'Lưu' : 'Tạo bài kiểm tra' });
}

export async function checks({ pid, role }) {
  const body = load(async () => {
    const l = await get(P(pid) + '/checks'), good = l.reduce((a, c) => c.uptime_24h ? [a[0] + c.uptime_24h.good, a[1] + c.uptime_24h.n] : a, [0, 0]), down = l.filter(c => state(c)[0] === 'critical').length;
    if (!l.length) return card(null, empty('Kiểm tra website, API, cổng dịch vụ và chứng chỉ từ nhiều vị trí, trước khi khách hàng gặp lỗi.', can(role, 'editor') && btn('Tạo bài kiểm tra', () => editCheck(pid, null, () => body.reload()), { kind: 'primary' })));
    const order = { critical: 0, warning: 1, good: 2, none: 3 };
    return [h('div.stats', stat('Bài kiểm tra', int(l.length)), stat('Đang lỗi', int(down)), statu('Tỷ lệ sẵn sàng 24 giờ', good[1] ? 100 * good[0] / good[1] : null, 'percent')),
      h('section.card.flush', h('div.body', table([{ label: 'Trạng thái', get: c => status(...state(c)), cls: 'fit' }, { label: 'Bài kiểm tra', get: c => [h('a.strong', { href: `#/p/${pid}/checks/${c.id}` }, c.name), h('div.sub.trunc', { style: { 'max-width': '420px' } }, c.target)] }, { label: 'Loại', get: c => KIND[c.kind] }, { label: 'Tần suất', get: c => fmt(c.interval_secs, 's') }, { label: 'Sẵn sàng 24 giờ', num: true, get: c => c.uptime_24h ? fmt(100 * c.uptime_24h.good / c.uptime_24h.n, 'percent') : '–' }, { label: 'Phản hồi TB', num: true, get: c => fmt(c.uptime_24h?.avg_ms, 'ms') }, { label: 'Vị trí', get: c => c.locations.map(x => x.name).join(', ') }],
        l.sort((a, b) => order[state(a)[0]] - order[state(b)[0]] || a.name.localeCompare(b.name)), { onrow: c => go(`/p/${pid}/checks/${c.id}`) })))];
  }, 'stack');
  every(15000, () => { if (!document.querySelector('dialog')) body.reload(true); });
  return [head('Bài kiểm tra', null, can(role, 'editor') && btn('Tạo bài kiểm tra', () => editCheck(pid, null, () => body.reload()), { ic: 'plus', kind: 'primary' })), body];
}

function strip(d, r) {
  const n = 60, w = (r.to - r.from) / n, b = Array.from({ length: n }, (_, i) => ({ t: r.from + i * w, n: 0, f: 0 }));
  for (const x of d.series) { const i = Math.floor((x.t * 1000 + d.step * 500 - r.from) / w); if (b[i]) { b[i].n += x.n; b[i].f += x.fails; } }
  return h('div.upstrip', { role: 'img', 'aria-label': 'Tình trạng theo thời gian' }, b.map(x => h('i', { class: !x.n ? '' : !x.f ? 'ok' : x.f < x.n ? 'part' : 'down', title: `${time(x.t, false)}: ${!x.n ? 'không có dữ liệu' : `${x.n - x.f}/${x.n} lần đạt`}` })));
}

export async function check({ pid, id, role }) {
  let c = await get(`${P(pid)}/checks/${id}`);
  const ed = can(role, 'editor'), names = Object.fromEntries(c.locations.map(l => [l.id, l.name])), st = h('span', status(...state(c)));
  const body = load(async () => {
    const r = range.get(), [d, n] = await Promise.all([post(`${P(pid)}/query/check-history/${id}`, r), get(`${P(pid)}/checks/${id}`)]); c = n; st.replaceChildren(status(...state(c)));
    const tot = d.locations.reduce((a, l) => [a[0] + l.good, a[1] + l.n], [0, 0]), days = c.locations.map(l => l.cert_days_left).filter(x => x != null), by = c.locations.map(l => ({ name: l.name, points: d.series.filter(s => s.location_id === l.id).map(s => [s.t * 1000, s.ms]) })).filter(s => s.points.length);
    const TK = { dns: 'DNS', connect: 'Kết nối', tls: 'TLS', ttfb: 'Chờ phản hồi', download: 'Tải về' }, lat = lineChart(by, { ...r, unit: 'ms', step: d.step });
    return [h('div.stats', statu('Tỷ lệ sẵn sàng', tot[1] ? 100 * tot[0] / tot[1] : null, 'percent', { note: `${int(tot[1] - tot[0])} lần lỗi trong ${int(tot[1])} lần chạy` }), statu('Phản hồi trung bình', d.locations.length ? d.locations.reduce((a, l) => a + l.avg_ms * l.n, 0) / tot[1] : null, 'ms'), statu('Phản hồi p95', d.locations.length ? Math.max(...d.locations.map(l => l.p95_ms)) : null, 'ms'), days.length > 0 && stat('Chứng chỉ TLS còn', int(Math.min(...days)), { unit: 'ngày' })),
      card('Tình trạng', h('div.stack.tight', strip(d, r), h('div.row.small.muted', h('span', time(r.from, false)), h('span.right', 'Hiện tại')))),
      h('div.grid', card('Thời gian phản hồi theo vị trí', lat, { cls: ['http', 'links'].includes(c.kind) ? 'w6' : '', right: tableBtn(lat) }), ['http', 'links'].includes(c.kind) && card('Thời gian từng giai đoạn', barChart(d.timing, Object.keys(TK), { step: d.step * 3, ...r, names: TK, unit: 'ms', height: 210 }), { cls: 'w6' })),
      card('Theo vị trí', table([{ label: 'Vị trí', get: l => l.name }, { label: 'Hiện tại', get: l => l.last_at ? l.ok ? status('good', 'Đạt') : status('critical', 'Lỗi') : status('none', 'Đang chờ') }, { label: 'Lần cuối', get: l => agoEl(l.last_at) }, { label: 'Sẵn sàng', num: true, get: l => { const x = d.locations.find(y => y.location_id === l.id); return x ? fmt(100 * x.good / x.n, 'percent') : '–'; } }, { label: 'p95', num: true, get: l => fmt(d.locations.find(y => y.location_id === l.id)?.p95_ms, 'ms') }, { label: 'Lỗi gần nhất', get: l => l.ok ? '' : l.error }], c.locations), { cls: 'flush' }),
      card('Kết quả gần đây', table([{ label: 'Thời điểm', get: x => time(x.ts_ms), cls: 'fit' }, { label: 'Kết quả', get: x => x.ok ? status('good', 'Đạt') : status('critical', 'Lỗi') }, { label: 'Vị trí', get: x => names[x.location_id] || '–' }, { label: 'Thời gian', num: true, get: x => fmt(x.duration_ms, 'ms') }, { label: 'Mã', num: true, get: x => x.status || '–' }, { label: 'Chi tiết', get: x => [x.error && h('div', x.error), stepsOf(x)] }], d.recent.slice(0, 50), { empty: 'Chưa có kết quả trong khoảng này.' }), { cls: 'flush' })];
  }, 'stack');
  every(15000, () => { if (!document.querySelector('dialog')) body.reload(true); });
  return [h('a', { href: `#/p/${pid}/checks` }, '← Bài kiểm tra'), h('header.pagehead', h('div.grow', h('h1', c.name), h('p.muted', `${KIND[c.kind]}: ${c.target}, mỗi ${fmt(c.interval_secs, 's')}`)), st, rangePicker(() => body.reload()),
    ed && [btn('Chạy ngay', async () => { await post(`${P(pid)}/checks/${id}/run`); toast('Đã gửi yêu cầu, kết quả có sau vài giây'); setTimeout(() => body.reload(true), 8000); }, { ic: 'play' }), btn(c.enabled ? 'Tạm dừng' : 'Bật lại', async () => { await post(`${P(pid)}/checks/${id}/enabled`, { enabled: !c.enabled }); refresh(); }), btn('', () => editCheck(pid, c, refresh), { ic: 'edit', title: 'Sửa' }), btn('', async () => { if (await confirm('Xóa bài kiểm tra?', `"${c.name}" và luật cảnh báo riêng của nó sẽ ngừng hoạt động.`)) { await del(`${P(pid)}/checks/${id}`); go(`/p/${pid}/checks`); } }, { ic: 'trash', kind: 'danger', title: 'Xóa' })]), body];
}
const stepsOf = x => { let s = x.steps; try { s = typeof s === 'string' ? JSON.parse(s) : s; } catch { s = []; } return s?.length > 0 && h('div.small.muted', s.map((i, n) => [n > 0 && ' → ', h('span', { class: i.ok ? '' : 'errline', title: i.error }, `${i.name} (${fmt(i.duration_ms, 'ms')})`)])); };

export async function slos({ pid, role }) {
  const ok = store.project.quotas.slo, ed = can(role, 'editor');
  const create = async () => { const [cs, sv] = await Promise.all([get(P(pid) + '/checks'), post(P(pid) + '/query/services', range.max(7 * 864e5))]);
    formDialog('Tạo SLO', [{ name: 'name', label: 'Tên', required: true, full: true, placeholder: 'API thanh toán sẵn sàng' }, { name: 'type', label: 'Đo bằng', type: 'select', options: [['check', 'Bài kiểm tra Synthetic'], ['service', 'Dịch vụ APM']] }, { name: 'check_id', label: 'Bài kiểm tra', type: 'select', options: cs.map(c => [c.id, c.name]), show: v => v.type === 'check' }, { name: 'service', label: 'Dịch vụ', type: 'select', options: sv.map(s => [s.service, s.service]), show: v => v.type === 'service' }, { name: 'target_percent', label: 'Mục tiêu (%)', type: 'number', value: 99.9, required: true }, { name: 'window_days', label: 'Khoảng đánh giá', type: 'select', options: [['7', '7 ngày'], ['30', '30 ngày'], ['90', '90 ngày']], value: '30' }, { name: 'latency_ms', label: 'Chỉ tính đạt khi phản hồi dưới (ms)', type: 'number', full: true, hint: 'Để trống nếu chỉ tính thành công hay thất bại.' }],
      async v => { await post(P(pid) + '/slos', { name: v.name, target_percent: v.target_percent, window_days: +v.window_days, source: { type: v.type, latency_ms: v.latency_ms, ...(v.type === 'check' ? { check_id: v.check_id } : { service: v.service }) } }); body.reload(); }, { submit: 'Tạo SLO' }); };
  const body = load(async () => { const l = await get(P(pid) + '/slos'); return l.length ? l.map(s => { const x = s.status, a = x.attained, k = a == null ? 'none' : a < s.target_percent ? 'critical' : x.budget_left < 25 ? 'warning' : 'good';
    return card(s.name, h('div.stack', h('div.stats', stat('Kết quả', status(k, a == null ? 'Chưa có dữ liệu' : a < s.target_percent ? 'Không đạt' : x.budget_left < 25 ? 'Sắp vượt ngân sách' : 'Đạt')), statu('Thực tế', a, 'percent', { note: `Mục tiêu ${fmt(s.target_percent, 'percent')} trong ${s.window_days} ngày` }), statu('Ngân sách lỗi còn lại', x.budget_left, 'percent', { note: a != null ? `${int(x.total - x.good)} lỗi trong ${fmt(x.total)} lượt` : '' }), stat('Tốc độ tiêu hao 1 giờ', x.burn_1h == null ? '–' : fmt(x.burn_1h) + '×', { note: x.burn_1h > 1 ? 'Nhanh hơn mức cho phép' : 'Trong mức cho phép' })),
      h('div.upstrip', { role: 'img', 'aria-label': 'Kết quả từng ngày' }, Array.from({ length: s.window_days }, (_, i) => { const t = Math.floor(Date.now() / 864e5) - s.window_days + 1 + i, d = x.daily.find(y => Math.floor(y.t / 86400) === t), p = d && 100 * d.good / d.n; return h('i', { class: !d ? '' : p >= s.target_percent ? 'ok' : p >= s.target_percent - (100 - s.target_percent) * 4 ? 'part' : 'down', title: `${new Date(t * 864e5).toLocaleDateString('vi-VN')}: ${d ? fmt(p, 'percent') : 'không có dữ liệu'}` }); }))),
      { right: ed && btn('', async () => { if (await confirm('Xóa SLO?', `Báo cáo "${s.name}" sẽ bị xóa. Dữ liệu gốc không bị ảnh hưởng.`)) { await del(`${P(pid)}/slos/${s.id}`); body.reload(); } }, { ic: 'trash', kind: 'quiet sm', title: 'Xóa' }) }); }) : card(null, empty('SLO đặt mục tiêu chất lượng và cho biết còn được phép lỗi bao nhiêu trong kỳ.', ok && ed && btn('Tạo SLO', create, { kind: 'primary' }))); }, 'stack');
  return [head('SLO/SLA', null, btn('In báo cáo', () => print(), { ic: 'bill' }), ok && ed && btn('Tạo SLO', create, { ic: 'plus', kind: 'primary' })), !ok && upgrade('báo cáo SLO/SLA'), body];
}
