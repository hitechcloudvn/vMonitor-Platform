// Tổng quan, máy chủ, khám phá metric và dashboard.
import { h, get, post, patch, del, go, card, head, table, stat, statu, status, sev, meter, empty, load, range, rangePicker, fmt, parts, int, agoEl, time, btn, linkBtn, confirm, toast, formDialog, form, searchBox, can, seg, store, kv, debounce, icon, notice, INC } from './core.js';
import { lineChart, barChart, rank, tableBtn, LEVELS, LCOL, color } from './charts.js';
import { every } from './main.js';
import { marks, shareDialog } from './ops.js';

const P = pid => `/projects/${pid}`;
export const pivotLevels = d => { const m = new Map(); for (const r of d.rows) { const o = m.get(r.t) || { t: r.t }; o[r.level] = (o[r.level] || 0) + r.n; m.set(r.t, o); } return [...m.values()]; };
export const LV = { fatal: 'Sập', error: 'Lỗi', warn: 'Cảnh báo', info: 'Thông tin', debug: 'Gỡ lỗi', trace: 'Chi tiết' };
export const logBars = (d, r, o = {}) => barChart(pivotLevels(d), LEVELS, { names: LV, step: d.step, ...r, colors: LCOL, ...o });
/** Đơn vị hiển thị: data mapping của dự án được ưu tiên hơn đơn vị gốc. */
let maps = { pid: null };
export async function mappings(pid) { if (maps.pid !== pid) maps = { pid, list: Object.fromEntries((await get(P(pid) + '/mappings')).map(m => [m.field, m])) }; return maps.list; }
export const dropMappings = () => { maps = { pid: null }; };
const FMT = { percent: 'percent', number: '', text: '' };
export const unitOf = (name, unit, list) => list[name]?.format ? FMT[list[name].format] ?? list[name].format : unit;

export async function overview({ pid }) {
  const body = load(async () => {
    const d = await get(P(pid) + '/overview'), c = d.counts, day = { from: Date.now() - 864e5, to: Date.now() };
    const up = d.uptime.reduce((a, u) => [a[0] + u.good, a[1] + u.n], [0, 0]), errs = d.logs.rows.filter(r => ['error', 'fatal'].includes(r.level)).reduce((a, r) => a + r.n, 0), req = d.services.reduce((a, s) => [a[0] + s.n, a[1] + s.errors], [0, 0]);
    if (!c.hosts && !c.checks && !d.logs.rows.length && !d.services.length) return [h('div.grid',
      ...[['server', 'Máy chủ', 'Cài agent để theo dõi CPU, RAM, ổ đĩa, mạng và log.', 'connect'], ['globe', 'Website và API', 'Kiểm tra HTTP, TCP, Ping và chứng chỉ từ nhiều vị trí.', 'checks'], ['trace', 'Ứng dụng', 'Gửi trace, metric và log bằng OpenTelemetry.', 'connect']].map(([i, t, s, l]) => h('section.card.w4', h('div.body.stack', { style: { padding: '22px' } }, icon(i), h('h2', t), h('p.muted', s), h('div', linkBtn('Bắt đầu', `/p/${pid}/${l}`, { kind: 'primary' })))))), notice('none', 'Dự án chưa có dữ liệu. Sau khi kết nối, số liệu xuất hiện trong khoảng một phút.')];
    return [
      h('div.stats', stat('Sự cố đang mở', int(d.incidents.length), { href: `/p/${pid}/alerts/incidents`, note: d.incidents.some(i => i.severity === 'critical') ? 'Có sự cố nghiêm trọng' : `${c.rules} luật đang chạy` }),
        stat('Máy chủ hoạt động', `${c.hosts_up}/${c.hosts}`, { href: `/p/${pid}/hosts` }), stat('Bài kiểm tra lỗi', `${c.checks_down}/${c.checks}`, { href: `/p/${pid}/checks`, note: up[1] ? `Sẵn sàng ${fmt(100 * up[0] / up[1], 'percent')} trong 24 giờ` : '' }),
        stat('Request 24 giờ', fmt(req[0]), { href: `/p/${pid}/services`, note: req[0] ? `${fmt(100 * req[1] / req[0], 'percent')} lỗi` : '' }), stat('Log lỗi 24 giờ', fmt(errs), { href: `/p/${pid}/logs?q=${encodeURIComponent('level:error')}` })),
      h('div.grid', card('Sự cố đang mở', table([{ label: 'Mức', get: i => sev(i.severity), cls: 'fit' }, { label: 'Sự cố', get: i => h('a', { href: `#/p/${pid}/alerts/incidents/${i.id}` }, i.title) }, { label: 'Trạng thái', get: i => INC[i.status][1] }, { label: 'Bắt đầu', get: i => agoEl(i.opened_at), cls: 'fit' }], d.incidents.slice(0, 8), { onrow: i => go(`/p/${pid}/alerts/incidents/${i.id}`), empty: c.rules ? 'Không có sự cố nào đang mở.' : 'Chưa có luật cảnh báo nào.', action: !c.rules && linkBtn('Tạo luật cảnh báo', `/p/${pid}/alerts/rules`) }), { cls: 'w7 flush' }),
        card('Dịch vụ nhiều lỗi nhất', table([{ label: 'Dịch vụ', get: s => h('a', { href: `#/p/${pid}/services/${encodeURIComponent(s.service)}` }, s.service) }, { label: 'Lỗi', num: true, get: s => fmt(100 * s.errors / s.n, 'percent') }, { label: 'p95', num: true, get: s => fmt(s.p95, 'ms') }], [...d.services].sort((a, b) => b.errors / b.n - a.errors / a.n).slice(0, 6), { empty: 'Chưa có dữ liệu trace.' }), { cls: 'w5 flush' })),
      card('Log theo mức độ, 24 giờ', logBars(d.logs, day, { onpick: (a, b) => go(`/p/${pid}/logs?from=${a}&to=${b}`) })),
      !c.channels && notice('warning', 'Chưa có kênh nhận cảnh báo, sự cố sẽ không được gửi đi. ', h('a', { href: `#/p/${pid}/alerts/channels` }, 'Thêm kênh thông báo'))];
  }, 'stack');
  every(60000, () => body.reload(true));
  return [head('Tổng quan', store.project.description), body];
}

export async function hosts({ pid, role }) {
  const list = await get(P(pid) + '/hosts'), box = h('div');
  const draw = q => box.replaceChildren(table([
    { label: 'Máy chủ', get: x => [h('a.strong', { href: `#/p/${pid}/hosts/${encodeURIComponent(x.name)}` }, x.name), h('div.sub', x.meta?.os || '')] }, { label: 'Trạng thái', get: x => x.up ? status('good', 'Hoạt động') : status('critical', h('span', 'Mất kết nối ', agoEl(x.last_seen))) },
    { label: 'CPU', get: x => meter(x.cpu) }, { label: 'RAM', get: x => meter(x.memory, 85, 95) }, { label: 'Ổ đĩa đầy nhất', get: x => meter(x.disk) }, { label: 'Tải 1 phút', num: true, get: x => x.load == null ? '–' : fmt(x.load) },
    { label: 'Cấu hình', get: x => x.meta?.cores ? `${x.meta.cores} nhân, ${fmt(x.meta.memory, 'bytes')}` : '–' }, { label: 'IP', get: x => h('span.mono', (x.meta?.ips || [])[0] || '–') }],
    list.filter(x => (x.name + JSON.stringify(x.meta)).toLowerCase().includes(q.toLowerCase())), { onrow: x => go(`/p/${pid}/hosts/${encodeURIComponent(x.name)}`), empty: list.length ? 'Không có máy chủ khớp từ khóa.' : 'Chưa có máy chủ nào gửi dữ liệu.', action: !list.length && linkBtn('Cài agent', `/p/${pid}/connect`, { kind: 'primary' }) }));
  draw('');
  return [head('Máy chủ', null, linkBtn('Thêm máy chủ', `/p/${pid}/connect`, { ic: 'plus' })), list.length > 0 && searchBox('Tìm theo tên, IP, hệ điều hành', draw), h('section.card.flush', h('div.body', box))];
}

const HOSTC = [['CPU', 'system.cpu.usage'], ['RAM', 'system.memory.usage'], ['Tải hệ thống 1 phút', 'system.load.1m'], ['Ổ đĩa đã dùng', 'system.disk.usage', 'mount'], ['Đọc ổ đĩa', 'system.disk.read', 'device'], ['Ghi ổ đĩa', 'system.disk.write', 'device'], ['Mạng nhận', 'system.net.rx', 'interface'], ['Mạng gửi', 'system.net.tx', 'interface']];
export async function host({ pid, name, role }) {
  const x = (await get(P(pid) + '/hosts')).find(i => i.name === name);
  if (!x) return empty('Máy chủ này không còn trong danh sách.', linkBtn('Về danh sách', `/p/${pid}/hosts`));
  const grid = h('div.grid');
  const draw = () => grid.replaceChildren(...HOSTC.map(([t, m, g]) => chartCard(pid, { title: t, w: 6, query: { name: m, agg: g ? 'max' : 'avg', group_by: g ? [g] : [], filters: [{ label: 'host', value: name }] } })));
  draw();
  const M = x.meta || {};
  return [h('a', { href: `#/p/${pid}/hosts` }, '← Máy chủ'), head(name, null, x.up ? status('good', 'Hoạt động') : status('critical', 'Mất kết nối'), rangePicker(draw), linkBtn('Xem log', `/p/${pid}/logs?q=${encodeURIComponent('host:"' + name + '"')}`, { ic: 'log' }),
    can(role, 'editor') && !x.up && btn('Xóa', async () => { if (await confirm('Xóa máy chủ?', `"${name}" sẽ biến khỏi danh sách. Nếu agent chạy lại, máy chủ tự xuất hiện trở lại.`)) { await del(`${P(pid)}/hosts/${encodeURIComponent(name)}`); go(`/p/${pid}/hosts`); } }, { ic: 'trash', kind: 'danger' })),
    card(null, kv({ 'Hệ điều hành': M.os, Nhân: M.kernel, CPU: M.cpu && `${M.cpu} (${M.cores} nhân)`, RAM: M.memory && fmt(M.memory, 'bytes'), IP: (M.ips || []).join(', '), 'Phiên bản agent': M.agent_version, 'Dữ liệu gần nhất': time(x.last_seen) })), grid];
}

const AGG = [['avg', 'Trung bình'], ['max', 'Lớn nhất'], ['min', 'Nhỏ nhất'], ['sum', 'Tổng'], ['p95', 'Phân vị 95'], ['last', 'Mới nhất'], ['count', 'Số mẫu']];

/** Thẻ biểu đồ một truy vấn metric. */
export function chartCard(pid, w, right) {
  const slot = h('span'), body = load(async () => {
    const r = range.get(), [d, m, ev] = await Promise.all([post(P(pid) + '/query/metric', { ...r, query: w.query }), mappings(pid), marks(pid, r)]), unit = unitOf(w.query.name, d.unit, m) + (d.rate && !/\/s$/.test(d.unit) ? '/s' : '');
    const c = lineChart(d.series, { ...r, unit: unit === '1/s' ? '/s' : unit, step: d.step, threshold: w.threshold, label: w.title, marks: ev });
    slot.replaceChildren(...[tableBtn(c)].filter(Boolean));
    return [c, d.series.length > 8 && h('p.small.muted', `Đang hiện 8 trong ${d.series.length}${d.truncated ? '+' : ''} chuỗi. Thêm bộ lọc để thu hẹp.`)];
  });
  const el = card(w.title || w.query.name, body, { cls: 'w' + (w.w || 6), right: [slot, right] });
  el.reload = body.reload;
  return el;
}

/** Trình tạo truy vấn metric dùng chung cho khám phá, dashboard và luật cảnh báo. */
export function metricBuilder(pid, q, onchange, cat) {
  const st = { agg: 'avg', filters: [], group_by: [], ...q }, labels = {}, box = h('div.formgrid');
  const emit = () => onchange?.(st);
  const id = 'ml' + Math.random().toString(36).slice(2);
  const draw = async () => {
    let ls = [];
    if (st.name) { ls = labels[st.name] ??= await post(P(pid) + '/query/metric-labels', { from: Date.now() - 7 * 864e5, to: Date.now(), name: st.name }).catch(() => []); }
    box.replaceChildren(
      h('div.field', h('label', { for: id + 'n' }, 'Metric'), h('input.input', { id: id + 'n', list: id, value: st.name || '', placeholder: 'system.cpu.usage', required: true, onchange: e => { st.name = e.target.value.trim(); st.filters = []; st.group_by = []; draw(); emit(); } }), h('datalist', { id }, cat.map(m => h('option', { value: m.name })))),
      h('div.field', h('label', { for: id + 'a' }, 'Phép tính'), (() => { const s = h('select.input', { id: id + 'a', onchange: e => { st.agg = e.target.value; emit(); } }, AGG.map(([v, l]) => h('option', { value: v }, l))); s.value = st.agg; return s; })()),
      h('div.field.full', h('label', 'Tách theo nhãn'), h('div.row.wrap', ls.length ? ls.map(l => h('label.check', h('input', { type: 'checkbox', checked: st.group_by.includes(l.k), onchange: e => { st.group_by = e.target.checked ? [...st.group_by, l.k] : st.group_by.filter(x => x !== l.k); emit(); } }), l.k)) : h('span.muted', st.name ? 'Metric này không có nhãn.' : 'Chọn metric trước.'))),
      h('div.field.full', h('label', 'Bộ lọc'), st.filters.map((f, i) => h('div.row', (() => { const s = h('select.input', { 'aria-label': 'Nhãn', style: { 'max-width': '190px' }, onchange: e => { f.label = e.target.value; f.value = ''; draw(); emit(); } }, ls.map(l => h('option', { value: l.k }, l.k))); s.value = f.label; return s; })(),
        (() => { const s = h('select.input', { 'aria-label': 'Phép so sánh', style: { width: '90px' }, onchange: e => { f.not = e.target.value === '1'; emit(); } }, h('option', { value: '' }, 'là'), h('option', { value: '1' }, 'khác')); s.value = f.not ? '1' : ''; return s; })(),
        h('input.input', { 'aria-label': 'Giá trị', value: f.value, placeholder: 'web-*', list: id + i, onchange: e => { f.value = e.target.value; emit(); } }), h('datalist', { id: id + i }, (ls.find(l => l.k === f.label)?.values || []).map(v => h('option', { value: v }))),
        btn('', () => { st.filters.splice(i, 1); draw(); emit(); }, { ic: 'x', kind: 'quiet sm', title: 'Bỏ bộ lọc' }))), h('div', btn('Thêm bộ lọc', () => { if (ls[0]) { st.filters.push({ label: ls[0].k, value: '', not: false }); draw(); } }, { ic: 'plus', kind: 'sm', disabled: !ls.length }))));
  };
  draw();
  box.value = () => ({ name: st.name, agg: st.agg, group_by: st.group_by, filters: st.filters.filter(f => f.value) });
  return box;
}

export async function explorer({ pid, query, role }) {
  const cat = await get(P(pid) + '/metrics'), out = h('div.stack');
  if (!cat.length) return [head('Metric'), empty('Chưa có metric nào. Cài agent hoặc gửi metric qua OpenTelemetry, Prometheus.', linkBtn('Kết nối dữ liệu', `/p/${pid}/connect`, { kind: 'primary' }))];
  let q = { name: query.name || (cat.find(m => m.name === 'system.cpu.usage') || cat[0]).name, group_by: query.name ? [] : cat.some(m => m.name === 'system.cpu.usage') ? ['host'] : [] };
  const picked = new Set();
  const draw = debounce(() => {
    const v = b.value(); if (!v.name) return;
    const body = load(async () => {
      const r = range.get(), [d, m, ev] = await Promise.all([post(P(pid) + '/query/metric', { ...r, query: v }), mappings(pid), marks(pid, r)]), unit = unitOf(v.name, d.unit, m) + (d.rate && !/\/s$/.test(d.unit) ? '/s' : ''), idx = new Map(d.series.map((s, i) => [s.name, i]));
      if (![...picked].some(n => idx.has(n))) { picked.clear(); [...d.series].slice(0, 8).forEach(s => picked.add(s.name)); }
      const slot = h('div'), stats = s => { const v = s.points.map(p => p[1]); return { min: Math.min(...v), max: Math.max(...v), avg: v.reduce((a, b) => a + b, 0) / v.length, last: v[v.length - 1] }; };
      // Màu gắn với vị trí ổn định của chuỗi, không đổi khi bật tắt chuỗi khác.
      const plot = () => slot.replaceChildren(lineChart(d.series.filter(s => picked.has(s.name)).map(s => ({ ...s, color: color(idx.get(s.name) % 8) })), { ...r, unit, step: d.step, height: 300, marks: ev }));
      plot();
      return [card(v.name, slot, { right: d.rate && h('span.tag', 'Tốc độ mỗi giây') }), h('section.card.flush', h('div.body', table([
        { label: '', cls: 'fit', get: s => h('input', { type: 'checkbox', checked: picked.has(s.name), 'aria-label': 'Hiện ' + s.name, onchange: e => { if (e.target.checked && picked.size >= 8) { e.target.checked = false; return toast('Biểu đồ hiện tối đa 8 chuỗi, hãy bỏ bớt một chuỗi trước.', true); } e.target.checked ? picked.add(s.name) : picked.delete(s.name); plot(); } }) },
        { label: 'Chuỗi', get: s => s.name }, ...[['min', 'Nhỏ nhất'], ['avg', 'Trung bình'], ['max', 'Lớn nhất'], ['last', 'Mới nhất']].map(([k, l]) => ({ label: l, num: true, get: s => fmt(stats(s)[k], unit) }))], d.series, { empty: 'Không có dữ liệu trong khoảng này.' }))), d.truncated && notice('warning', 'Có hơn 60 chuỗi. Thêm bộ lọc để xem đầy đủ.')];
    }, 'stack');
    out.replaceChildren(body);
  }, 150);
  const b = metricBuilder(pid, q, () => { picked.clear(); draw(); }, cat);
  draw();
  return [head('Metric', `${cat.length} metric đang được thu thập`, rangePicker(draw), can(role, 'editor') && btn('Thêm vào dashboard', async () => {
    const ds = await get(P(pid) + '/dashboards');
    if (!ds.length) return toast('Chưa có dashboard, hãy tạo dashboard trước.', true);
    formDialog('Thêm vào dashboard', [{ name: 'id', label: 'Dashboard', type: 'select', options: ds.map(d => [d.id, d.name]) }, { name: 'title', label: 'Tiêu đề', value: b.value().name, required: true }], async v => { const d = await get(`${P(pid)}/dashboards/${v.id}`); d.widgets.push({ type: 'timeseries', title: v.title, w: 6, query: b.value() }); await patch(`${P(pid)}/dashboards/${v.id}`, d); toast('Đã thêm vào dashboard'); }, { submit: 'Thêm' });
  }, { ic: 'plus' }), can(role, 'editor') && linkBtn('Tạo luật cảnh báo', `/p/${pid}/alerts/rules`, { ic: 'bell' })), card(null, b), out];
}

// ---------- Dashboard ----------

const q = (name, o = {}) => ({ name, agg: 'avg', ...o });
const ts = (title, name, o) => ({ type: 'timeseries', title, w: 6, query: q(name, o) });
// Dashboard dựng sẵn, tự có khi dữ liệu tương ứng xuất hiện.
const PRESETS = [
  { id: 'sys', name: 'Hạ tầng máy chủ', description: 'CPU, RAM, ổ đĩa và mạng của mọi máy chủ', need: 'system.cpu.usage', widgets: [{ type: 'stat', title: 'CPU trung bình', w: 3, query: q('system.cpu.usage') }, { type: 'stat', title: 'RAM trung bình', w: 3, query: q('system.memory.usage') }, { type: 'stat', title: 'Ổ đĩa đầy nhất', w: 3, query: q('system.disk.usage', { agg: 'max' }) }, { type: 'log_count', title: 'Log lỗi', w: 3, log_query: 'level:error' }, ts('CPU theo máy chủ', 'system.cpu.usage', { group_by: ['host'] }), ts('RAM theo máy chủ', 'system.memory.usage', { group_by: ['host'] }), { type: 'top', title: 'Ổ đĩa đã dùng', w: 6, query: q('system.disk.usage', { agg: 'max', group_by: ['host', 'mount'] }) }, ts('Tải hệ thống', 'system.load.1m', { group_by: ['host'] }), ts('Mạng nhận', 'system.net.rx', { agg: 'sum', group_by: ['host'] }), ts('Mạng gửi', 'system.net.tx', { agg: 'sum', group_by: ['host'] })] },
  { id: 'log', name: 'Log', description: 'Lượng log, lỗi và nguồn phát sinh nhiều nhất', widgets: [{ type: 'log_hist', title: 'Log theo mức độ', w: 12, log_query: '' }, { type: 'log_top', title: 'Dịch vụ nhiều lỗi nhất', w: 6, log_query: 'level:error', group_by: 'service' }, { type: 'log_top', title: 'Nguồn log nhiều nhất', w: 6, log_query: '', group_by: 'source' }, { type: 'logs', title: 'Log lỗi gần đây', w: 12, log_query: 'level:error' }] },
];
export async function dashboards({ pid, role }) {
  const [list, cat] = await Promise.all([get(P(pid) + '/dashboards'), get(P(pid) + '/metrics')]), ok = store.project.quotas.custom_dashboards, names = new Set(cat.map(m => m.name));
  const create = () => formDialog('Tạo dashboard', [{ name: 'name', label: 'Tên', required: true, full: true }, { name: 'description', label: 'Mô tả', full: true }], async v => { const r = await post(P(pid) + '/dashboards', { ...v, widgets: [] }); go(`/p/${pid}/dashboards/${r.id}?edit=1`); }, { submit: 'Tạo dashboard' });
  return [head('Dashboard', null, can(role, 'editor') && ok && btn('Tạo dashboard', create, { ic: 'plus', kind: 'primary' })),
    !ok && notice('none', 'Gói hiện tại dùng dashboard dựng sẵn. ', h('a', { href: `#/o/${store.project.org_id}/plan` }, 'Nâng cấp gói'), ' để tạo dashboard riêng.'),
    h('section.card.flush', h('div.body', table([{ label: 'Tên', get: d => h('a.strong', { href: `#/p/${pid}/dashboards/${d.id}` }, d.name) }, { label: 'Mô tả', get: d => h('span.muted', d.description) }, { label: 'Cập nhật', get: d => d.need !== undefined || d.widgets?.length ? h('span.tag', 'Dựng sẵn') : agoEl(d.updated_at), cls: 'fit' }], [...list, ...PRESETS.filter(p => !p.need || names.has(p.need))], { onrow: d => go(`/p/${pid}/dashboards/${d.id}`) })))];
}

function widget(pid, w, tools) {
  const cls = 'w' + (w.w || 6), title = w.title, u = async (name, unit) => unitOf(name, unit, await mappings(pid));
  if (w.type === 'timeseries') return chartCard(pid, w, tools);
  const lq = o => ({ ...range.get(), query: w.log_query || '', ...o });
  const body = load(async () => {
    if (w.type === 'note') return h('p', { style: { 'white-space': 'pre-wrap' } }, w.text);
    if (w.type === 'stat') { const mins = Math.min(range.mins, 5), to = Date.now(), d = await post(P(pid) + '/query/metric-instant', { from: to - mins * 6e4, to, query: { ...w.query, group_by: [] } }), cat = await get(P(pid) + '/metrics'), k = cat.find(m => m.name === w.query.name)?.kind, un = await u(w.query.name, d.unit || ''), [a, b] = parts(d.values[0]?.value, un + (k && k !== 'gauge' && w.query.agg !== 'count' ? '/s' : '')); return h('div.stat', { style: { padding: 0, border: 0 } }, h('div.v', a, h('span.u', b)), h('div.n', `${mins} phút gần nhất`)); }
    if (w.type === 'top') { const d = await post(P(pid) + '/query/metric-instant', { ...range.max(36e5), query: w.query }); return rank(d.values.slice(0, 10), await u(w.query.name, d.unit || '')); }
    if (w.type === 'log_count') { const d = await post(P(pid) + '/query/logs-count', lq()); return h('div.stat', { style: { padding: 0, border: 0 } }, h('div.v', fmt(d.values[0]?.value || 0)), h('div.n', h('a', { href: `#/p/${pid}/logs?q=${encodeURIComponent(w.log_query || '')}` }, 'Xem log'))); }
    if (w.type === 'log_top') { const d = await post(P(pid) + '/query/logs-count', lq({ group_by: w.group_by })); return rank(d.values.slice(0, 10).map(v => ({ ...v, name: v.name.slice(v.name.indexOf('=') + 1) }))); }
    if (w.type === 'log_hist') return logBars(await post(P(pid) + '/query/logs-histogram', lq()), range.get());
    if (w.type === 'logs') { const { line } = await import('./logs.js'); const d = await post(P(pid) + '/query/logs', lq({ limit: 12 })); return d.length ? h('div.logs', d.map(l => line(pid, l))) : empty('Không có log khớp.'); }
    return empty('Loại widget không hỗ trợ.');
  });
  return card(title, body, { cls: cls + (w.type === 'logs' ? ' flush' : ''), right: tools });
}

export async function dashboard({ pid, id, query, role }) {
  const preset = PRESETS.find(p => p.id === id), d = preset ? structuredClone(preset) : await get(`${P(pid)}/dashboards/${id}`), cat = await get(P(pid) + '/metrics'), grid = h('div.grid'), bar = h('div.row.wrap');
  let edit = !!query.edit && can(role, 'editor') && !preset;
  const TYPES = [['timeseries', 'Biểu đồ đường'], ['stat', 'Con số metric'], ['top', 'Xếp hạng metric'], ['log_hist', 'Biểu đồ log theo mức độ'], ['log_count', 'Số lượng log'], ['log_top', 'Xếp hạng log'], ['logs', 'Danh sách log'], ['note', 'Ghi chú']];
  const isM = v => ['timeseries', 'stat', 'top'].includes(v.type), isL = v => v.type.startsWith('log');
  const editW = i => {
    const w = i == null ? { type: 'timeseries', w: 6 } : d.widgets[i], mb = metricBuilder(pid, w.query || {}, null, cat);
    formDialog(i == null ? 'Thêm widget' : 'Sửa widget', [{ name: 'type', label: 'Loại', type: 'select', options: TYPES, value: w.type }, { name: 'title', label: 'Tiêu đề', value: w.title, required: true }, { name: 'w', label: 'Độ rộng', type: 'select', options: [['3', 'Một phần tư'], ['4', 'Một phần ba'], ['6', 'Một nửa'], ['8', 'Hai phần ba'], ['12', 'Toàn bộ']], value: String(w.w || 6) },
      { name: 'threshold', label: 'Đường ngưỡng', type: 'number', value: w.threshold, show: v => v.type === 'timeseries' }, { name: 'query', type: 'custom', label: 'Truy vấn metric', el: mb, read: mb.value, show: isM }, { name: 'log_query', label: 'Tìm kiếm log', value: w.log_query, placeholder: 'level:error service:api', full: true, show: isL }, { name: 'group_by', label: 'Nhóm theo trường', value: w.group_by || 'service', show: v => v.type === 'log_top' }, { name: 'text', label: 'Nội dung', type: 'textarea', value: w.text, show: v => v.type === 'note' }],
      v => { if (isM(v) && !v.query.name) throw new Error('Chọn một metric.'); v.w = +v.w; if (v.threshold == null) delete v.threshold; i == null ? d.widgets.push(v) : d.widgets[i] = v; draw(); }, { submit: 'Xong', cls: 'wide' });
  };
  const move = (i, k) => { const [w] = d.widgets.splice(i, 1); d.widgets.splice(i + k, 0, w); draw(); };
  const draw = () => {
    grid.replaceChildren(...d.widgets.map((w, i) => widget(pid, w, edit && [i > 0 && btn('←', () => move(i, -1), { kind: 'quiet sm', title: 'Đưa lên trước' }), i < d.widgets.length - 1 && btn('→', () => move(i, 1), { kind: 'quiet sm', title: 'Đưa ra sau' }), btn('', () => editW(i), { ic: 'edit', kind: 'quiet sm', title: 'Sửa' }), btn('', () => { d.widgets.splice(i, 1); draw(); }, { ic: 'trash', kind: 'quiet sm', title: 'Bỏ' })])));
    if (!d.widgets.length) grid.replaceChildren(card(null, empty('Dashboard chưa có widget.', can(role, 'editor') && btn('Thêm widget', () => { edit = true; editW(); draw(); }, { ic: 'plus', kind: 'primary' }))));
    bar.replaceChildren(rangePicker(draw), ...(preset || !can(role, 'editor') ? [] : edit ? [btn('Thêm widget', () => editW(), { ic: 'plus' }), btn('Lưu dashboard', async () => { await patch(`${P(pid)}/dashboards/${id}`, d); edit = false; toast('Đã lưu dashboard'); draw(); }, { kind: 'primary' })]
      : [btn('Chỉnh sửa', () => { edit = true; draw(); }, { ic: 'edit' }), can(role, 'admin') && btn('Chia sẻ', () => shareDialog(pid, id), { ic: 'link' }), btn('Đổi tên', () => formDialog('Đổi tên dashboard', [{ name: 'name', label: 'Tên', value: d.name, required: true, full: true }, { name: 'description', label: 'Mô tả', value: d.description, full: true }], async v => { Object.assign(d, v); await patch(`${P(pid)}/dashboards/${id}`, d); title.replaceWith(title = h('h1', d.name)); })),
        btn('', async () => { if (await confirm('Xóa dashboard?', `"${d.name}" sẽ bị xóa cho mọi người trong dự án.`)) { await del(`${P(pid)}/dashboards/${id}`); go(`/p/${pid}/dashboards`); } }, { ic: 'trash', kind: 'danger', title: 'Xóa dashboard' })].filter(Boolean)));
  };
  let title = h('h1', d.name);
  draw();
  every(60000, () => { if (!edit && !document.querySelector('dialog')) draw(); });
  return [h('a', { href: `#/p/${pid}/dashboards` }, '← Dashboard'), h('header.pagehead', h('div.grow', title, h('p.muted', d.description)), bar), grid];
}
