// Lõi giao diện: dựng DOM an toàn (không dùng innerHTML), gọi API, định dạng, biểu mẫu.

const SVG = 'http://www.w3.org/2000/svg';

function apply(el, props, kids) {
  for (const [k, v] of Object.entries(props || {})) {
    if (v == null || v === false) continue;
    if (k.startsWith('on')) el.addEventListener(k.slice(2), v);
    else if (k === 'style' && typeof v === 'object') for (const [p, x] of Object.entries(v)) el.style.setProperty(p, x);
    else if (k === 'value' && 'value' in el) el.value = v;
    else if (k === 'checked') el.checked = v;
    else el.setAttribute(k, v === true ? '' : v);
  }
  add(el, kids);
  return el;
}
export function add(el, kids) {
  for (const c of [kids].flat(Infinity)) if (c != null && c !== false && c !== '') el.append(c.nodeType ? c : String(c));
  return el;
}
export const h = (tag, props, ...kids) => {
  const [t, ...cls] = tag.split('.');
  const el = document.createElement(t || 'div');
  if (cls.length) el.className = cls.join(' ');
  if (props && (props.nodeType || typeof props !== 'object' || Array.isArray(props))) return add(el, [props, ...kids]);
  if (props && 'class' in props) { el.classList.add(...String(props.class || '').split(' ').filter(Boolean)); props = { ...props, class: null }; }
  return apply(el, props, kids);
};
export const s = (tag, props, ...kids) => apply(document.createElementNS(SVG, tag), props, kids);

const PATHS = {
  home: 'M3 9.500 9 4l6 5.500V15a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1z', server: 'M3 4h12v4.500H3zM3 10h12v4.500H3zM6 6.200h.01M6 12.200h.01', chart: 'M3 3v12h12M6 11l3-3.500 2.500 2L15 5',
  board: 'M3 3h5v7H3zM10 3h5v4h-5zM10 9h5v6h-5zM3 12h5v3H3z', log: 'M3 4h12M3 7.300h8M3 10.600h12M3 14h6', globe: 'M9 2.500a6.500 6.500 0 1 0 0 13 6.500 6.500 0 0 0 0-13M2.500 9h13M9 2.500c4 4 4 9 0 13M9 2.500c-4 4-4 9 0 13',
  target: 'M9 2.500a6.500 6.500 0 1 0 0 13 6.500 6.500 0 0 0 0-13M9 6a3 3 0 1 0 0 6 3 3 0 0 0 0-6M9 9h.01', trace: 'M3 4h8M6 8h7M8 12h7', bug: 'M6 7a3 3 0 0 1 6 0v4a3 3 0 0 1-6 0zM3 5l3 2M15 5l-3 2M2.500 9.500H6M12 9.500h3.500M3 14l3-2M15 14l-3-2',
  user: 'M9 9a3 3 0 1 0 0-6 3 3 0 0 0 0 6M3.500 15c.6-3 2.700-4 5.500-4s4.900 1 5.500 4', users: 'M7 8.500a2.500 2.500 0 1 0 0-5 2.500 2.500 0 0 0 0 5M2.500 14.500c.4-2.700 2-3.700 4.500-3.700s4.100 1 4.500 3.700M12 4a2.300 2.300 0 0 1 0 4.500M13.300 11c1.400.5 2.100 1.600 2.300 3.500',
  bell: 'M9 2.500c-2.800 0-4.300 2-4.300 4.500 0 3.500-1.700 5-1.700 5h12s-1.700-1.500-1.700-5c0-2.500-1.500-4.500-4.300-4.500M7.500 14.500c.8 1 2.200 1 3 0', key: 'M11.500 3a3.500 3.500 0 1 0 .01 7 3.500 3.500 0 0 0 0-7M9 9l-6 6M5 13l1.500 1.500',
  gear: 'M9 6.500a2.500 2.500 0 1 0 0 5 2.500 2.500 0 0 0 0-5M9 2.500v2M9 13.500v2M2.500 9h2M13.500 9h2M4.400 4.400l1.400 1.400M12.200 12.200l1.400 1.400M13.600 4.400l-1.400 1.400M5.800 12.200l-1.400 1.400',
  box: 'M9 2.500 15 6v6l-6 3.500L3 12V6zM3 6l6 3.500L15 6M9 9.500v6', bill: 'M4 2.500h10v13l-2-1.300-1.500 1.300L9 14.200l-1.500 1.300L6 14.200l-2 1.300zM6.500 6h5M6.500 9h5', plus: 'M9 3.500v11M3.500 9h11', x: 'M4.500 4.500l9 9M13.500 4.500l-9 9',
  search: 'M8 3a5 5 0 1 0 0 10A5 5 0 0 0 8 3M12 12l3.500 3.500', refresh: 'M15 9a6 6 0 1 1-1.800-4.200M15 3v3.500h-3.500', check: 'M3.500 9.500 7 13l7.500-8', menu: 'M3 5h12M3 9h12M3 13h12', down: 'M5 7l4 4 4-4', link: 'M7.500 10.500a3 3 0 0 0 4.200 0l2.300-2.300a3 3 0 0 0-4.200-4.200L9 4.800M10.500 7.500a3 3 0 0 0-4.200 0L4 9.800A3 3 0 0 0 8.200 14l.8-.8',
  copy: 'M6.500 6.500h8v8h-8zM4 11.500H3.500v-8h8V4', trash: 'M3.500 5h11M7 5V3h4v2M5 5l.7 10h6.600L13 5', edit: 'M3 15l.8-3L12 3.800 14.200 6 6 14.200z', play: 'M5.500 3.500 14 9l-8.500 5.500z', moon: 'M14.500 11A6.500 6.500 0 0 1 7 3.500a6 6 0 1 0 7.500 7.500', out: 'M7 3H3.500v12H7M11 6l3 3-3 3M14 9H7',
  flow: 'M3 5h4v3H3zM11 10h4v3h-4zM7 6.500h2.500v5H11', shield: 'M9 2.500l5.500 2v4c0 3.500-2.300 6-5.500 7-3.200-1-5.500-3.500-5.500-7v-4z', store: 'M3 7l1-4h10l1 4M3 7v8h12V7M3 7c0 2 3 2 3 0 0 2 3 2 3 0 0 2 3 2 3 0 0 2 3 2 3 0', help: 'M9 2.500a6.500 6.500 0 1 0 0 13 6.500 6.500 0 0 0 0-13M7 7c.2-2.600 4-2.200 4 0 0 1.500-2 1.500-2 3M9 12.300h.01', pin: 'M9 2.500c-2.800 0-4.500 2-4.500 4.500C4.500 10.500 9 15.500 9 15.500s4.500-5 4.500-8.500c0-2.500-1.700-4.500-4.500-4.500M9 5.500a1.700 1.700 0 1 0 0 3.400 1.700 1.700 0 0 0 0-3.400',
};
export const icon = n => s('svg', { viewBox: '0 0 18 18', width: 18, height: 18, fill: 'none', stroke: 'currentColor', 'stroke-width': 1.5, 'stroke-linecap': 'round', 'stroke-linejoin': 'round', 'aria-hidden': 'true' }, s('path', { d: PATHS[n] }));
// Biểu tượng trạng thái có hình dạng khác nhau để không phụ thuộc màu.
const ST = { good: 'M8 1a7 7 0 1 0 0 14A7 7 0 0 0 8 1m3.600 5.300-4.200 4.600L4.500 8.200l1-1.100 1.800 1.700 3.200-3.500z', warning: 'M8 1.500 15.500 14.500H.5zM7.200 6v4h1.600V6zm0 5.200v1.500h1.600v-1.500z', critical: 'M5 1h6l4 4v6l-4 4H5l-4-4V5zm2.200 3v5h1.600V4zm0 6.300v1.600h1.600v-1.600z', none: 'M8 1a7 7 0 1 0 0 14A7 7 0 0 0 8 1M4.500 7.200h7v1.600h-7z' };
ST.serious = ST.warning;
export const status = (kind, text) => h('span', { class: 'st ' + kind }, s('svg', { viewBox: '0 0 16 16', 'aria-hidden': 'true' }, s('path', { d: ST[kind], fill: 'currentColor', 'fill-rule': 'evenodd' })), text);

// ---------- API ----------

export class ApiError extends Error {
  constructor(status, body) { super(body.message || 'Không thực hiện được yêu cầu'); this.status = status; this.code = body.error; }
}
export const store = { me: null, brand: {}, project: null, org: null };

export async function api(method, path, body) {
  let r;
  try {
    r = await fetch('/api/console' + path, { method, headers: { 'X-VM-Request': '1', ...(body !== undefined && { 'Content-Type': 'application/json' }) }, body: body === undefined ? undefined : JSON.stringify(body) });
  } catch { throw new ApiError(0, { message: 'Mất kết nối tới máy chủ. Kiểm tra mạng rồi thử lại.' }); }
  const data = (r.headers.get('content-type') || '').includes('json') ? await r.json() : null;
  if (r.status === 401 && data?.error === 'unauthorized' && store.me) { store.me = null; go('/login'); }
  if (!r.ok) throw new ApiError(r.status, data || {});
  return data;
}
export const get = p => api('GET', p), post = (p, b = {}) => api('POST', p, b), patch = (p, b) => api('PATCH', p, b), del = (p, b) => api('DELETE', p, b);
export const go = p => { location.hash = '#' + p; };

// ---------- Khoảng thời gian ----------

export const RANGES = [[15, '15 phút'], [60, '1 giờ'], [360, '6 giờ'], [1440, '24 giờ'], [10080, '7 ngày'], [43200, '30 ngày']];
export const range = {
  mins: +(sessionStorage.getItem('mins') || 1440), abs: null,
  get() { if (this.abs) return { ...this.abs }; const to = Date.now(); return { from: to - this.mins * 60000, to }; },
  set(m) { this.mins = m; this.abs = null; sessionStorage.setItem('mins', m); },
  max(ms) { const r = this.get(); return r.to - r.from > ms ? { from: r.to - ms, to: r.to } : r; },
};

// ---------- Định dạng ----------

const nf = (d = 1) => new Intl.NumberFormat('vi-VN', { maximumFractionDigits: d });
const scale = (v, base, u, d = 1) => { let i = 0, a = v; while (Math.abs(a) >= base && i < u.length - 1) { a /= base; i++; } return [nf(Math.abs(a) >= 100 || !i ? 0 : d).format(a), u[i]]; };
const BY = ['B', 'KB', 'MB', 'GB', 'TB', 'PB'];
const sig = v => nf(Math.abs(v) >= 100 ? 0 : Math.abs(v) >= 1 ? 2 : 4).format(v);
export function parts(v, unit = '') {
  if (v == null || Number.isNaN(+v)) return ['–', ''];
  v = +v;
  const u = unit.toLowerCase();
  if (['percent', '%'].includes(u)) return [nf(Math.abs(v) >= 99.9 && v !== 100 ? 3 : 1).format(v), '%'];
  if (['bytes', 'by', 'byte'].includes(u)) return scale(v, 1024, BY);
  if (['bytes/s', 'by/s'].includes(u)) return scale(v, 1024, BY.map(x => x + '/s'));
  if (u === 'bits') return scale(v, 1000, ['b', 'Kb', 'Mb', 'Gb', 'Tb']);
  if (['ms', 'duration_ms'].includes(u)) return dur(v);
  if (['s', 'duration_s', 'seconds'].includes(u)) return dur(v * 1000);
  if (u === 'us') return dur(v / 1000);
  if (u === 'ns') return dur(v / 1e6);
  if (u === 'date_ms' || u === 'date_s') return [time(u === 'date_s' ? v * 1000 : v), ''];
  if (u === 'vnd') return [nf(0).format(v), '₫'];
  const x = Math.abs(v) >= 1e6 ? scale(v, 1000, ['', 'nghìn', 'tr', 'tỷ']) : [sig(v), ''];
  return [x[0], [x[1], u === '1' ? '' : unit].filter(Boolean).join(' ')];
}
function dur(ms) {
  const a = Math.abs(ms);
  if (a === 0) return ['0', 'ms'];
  if (a < 1) return [nf(0).format(ms * 1000), 'µs'];
  if (a < 1000) return [nf(a < 10 ? 1 : 0).format(ms), 'ms'];
  if (a < 6e4) return [nf(2).format(ms / 1000), 'giây'];
  if (a < 36e5) return [nf(1).format(ms / 6e4), 'phút'];
  if (a < 864e5) return [nf(1).format(ms / 36e5), 'giờ'];
  return [nf(1).format(ms / 864e5), 'ngày'];
}
export const fmt = (v, u) => { const [a, b] = parts(v, u); return b ? (b === '%' ? a + b : a + ' ' + b) : a; };
export const int = v => v == null ? '–' : nf(0).format(v);
export const vnd = v => v == null ? 'Theo báo giá' : fmt(v, 'vnd');
const p2 = n => String(n).padStart(2, '0');
export const time = (t, sec = true) => { if (!t) return '–'; const d = new Date(t); return `${p2(d.getDate())}/${p2(d.getMonth() + 1)}/${d.getFullYear()} ${p2(d.getHours())}:${p2(d.getMinutes())}${sec ? ':' + p2(d.getSeconds()) : ''}`; };
export const date = t => t ? time(t).slice(0, 10) : '–';
export const ago = t => {
  if (!t) return 'chưa có';
  const x = (Date.now() - new Date(t)) / 1000;
  if (x < 0) return time(t, false);
  return x < 60 ? 'vừa xong' : x < 3600 ? `${Math.floor(x / 60)} phút trước` : x < 86400 ? `${Math.floor(x / 3600)} giờ trước` : `${Math.floor(x / 86400)} ngày trước`;
};
export const agoEl = t => h('span.nowrap', { title: t ? time(t) : '' }, ago(t));

export const ROLE = { owner: 'Chủ sở hữu', admin: 'Quản trị', editor: 'Biên tập', viewer: 'Chỉ xem', member: 'Theo nhóm' };
export const SEV = { critical: ['critical', 'Nghiêm trọng'], warning: ['warning', 'Cảnh báo'], info: ['none', 'Thông tin'] };
export const sev = v => status(...(SEV[v] || SEV.info));
export const INC = { open: ['critical', 'Đang mở'], ack: ['warning', 'Đang xử lý'], resolved: ['good', 'Đã khôi phục'] };
export const PRODUCT = { platform: 'vMonitor Platform', metric: 'Metric', log: 'Log', synthetic: 'Synthetic', apm: 'vAPM' };
const RL = ['viewer', 'editor', 'admin', 'owner'];
export const can = (role, min) => RL.indexOf(role) >= RL.indexOf(min);

// ---------- Thành phần ----------

export function toast(msg, bad) {
  const el = h('div.toast', { class: bad ? 'bad' : '', role: bad ? 'alert' : null }, msg);
  document.getElementById('toasts').append(el);
  setTimeout(() => el.remove(), bad ? 7000 : 3500);
}
export const fail = e => { if (!(e instanceof ApiError)) console.error(e); toast(e.message, true); };

/** Nút tự khóa khi đang chạy và báo lỗi. */
export function btn(label, onclick, { kind = '', ic, title, type = 'button', disabled } = {}) {
  const b = h('button.btn', { type, class: kind + (ic && !label ? ' icon' : ''), title: title || null, 'aria-label': !label ? title : null, disabled, onclick: async e => {
    if (!onclick) return;
    b.disabled = true;
    try { await onclick(e); } catch (x) { fail(x); } finally { b.disabled = false; }
  } }, ic && icon(ic), label);
  return b;
}
export const linkBtn = (label, href, { kind = '', ic } = {}) => h('a.btn', { href: '#' + href, class: kind }, ic && icon(ic), label);
export const card = (title, body, { right, cls = '' } = {}) => h('section.card', { class: cls }, (title || right) && h('div.head', title && h('h2', title), right && h('div.row.right', right)), h('div.body', body));
export const empty = (text, action) => h('div.empty', h('p', text), action);
export const head = (title, sub, ...actions) => h('header.pagehead', h('div.grow', h('h1', title), sub && h('p.muted', sub)), actions);
export const stat = (k, v, { unit, note, href, st } = {}) => h(href ? 'a.stat' : 'div.stat', href ? { href: '#' + href } : {}, h('div.k', k), h('div.v', st ? status(st, v) : v, unit && h('span.u', unit)), note && h('div.n', note));
export const statu = (k, v, u, o = {}) => { const [a, b] = parts(v, u); return stat(k, a, { unit: b, ...o }); };
export const notice = (kind, ...t) => h('div.notice', status(kind, ''), h('div', t));

export function table(cols, rows, { empty: e = 'Chưa có dữ liệu.', onrow, action } = {}) {
  if (!rows.length) return empty(e, action);
  return h('div.tablewrap', h('table', h('thead', h('tr', cols.map(c => h('th', { class: c.num ? 'num' : '', scope: 'col' }, c.label)))),
    h('tbody', rows.map(r => h('tr', onrow ? { class: 'link', tabindex: 0, onclick: ev => { if (!ev.target.closest('a,button,input,select')) onrow(r); }, onkeydown: ev => { if (ev.key === 'Enter' && ev.target === ev.currentTarget) onrow(r); } } : {},
      cols.map(c => h('td', { class: (c.num ? 'num ' : '') + (c.cls || '') }, c.get(r))))))));
}
export const kv = o => h('dl.kv', Object.entries(o).filter(([, v]) => v != null && v !== '').map(([k, v]) => [h('dt', k), h('dd', v)]));
export const meter = (v, warn = 80, crit = 90, bare) => v == null ? '–' : h(bare ? 'div' : 'div.cellmeter', !bare && h('span.num', fmt(v, 'percent')), h('div.meter', { class: v >= crit ? 'critical' : v >= warn ? 'warning' : '' }, h('i', { style: { width: Math.min(100, Math.max(v > 0 ? 1 : 0, v)) + '%' } })));
export const copyBtn = text => btn('', async () => { await navigator.clipboard.writeText(text); toast('Đã sao chép'); }, { ic: 'copy', kind: 'quiet sm', title: 'Sao chép' });
export const code = (text, wrap) => h('div', { style: { position: 'relative' } }, h('pre.code', { class: wrap ? 'wrap' : '' }, text), h('div', { style: { position: 'absolute', top: '4px', right: '4px' } }, copyBtn(text)));

export function dialog(title, body, foot, cls = '') {
  const d = h('dialog', { class: cls, 'aria-label': title, onclose: () => d.remove(), onclick: e => { if (e.target === d) d.close(); } },
    h('div.dhead', h('h2.grow', title), btn('', () => d.close(), { ic: 'x', kind: 'quiet sm', title: 'Đóng' })), h('div.dbody', body), foot && h('div.dfoot', foot));
  document.body.append(d);
  d.showModal();
  return d;
}
export const confirm = (title, text, label = 'Xóa') => new Promise(res => {
  let ok = false;
  const d = dialog(title, h('p', text), [btn('Giữ lại', () => d.close()), btn(label, () => { ok = true; d.close(); }, { kind: 'danger' })]);
  d.addEventListener('close', () => res(ok));
});
/** Hiện giá trị bí mật một lần duy nhất. */
export const secret = (title, note, value) => new Promise(res => { const d = dialog(title, h('div.stack', h('p', note), code(value, true)), btn('Đã lưu lại', () => d.close(), { kind: 'primary' })); d.addEventListener('close', res); });

let uid = 0;
/** Tạo ô nhập. f: {name,label,type,options,value,hint,full,required,placeholder,show(values)} */
function control(f) {
  const id = 'f' + ++uid, p = { id, name: f.name, placeholder: f.placeholder, required: f.required, 'aria-describedby': f.hint ? id + 'h' : null };
  let el, read;
  if (f.type === 'select') { el = h('select.input', p, f.options.map(([v, l]) => h('option', { value: v }, l))); el.value = f.value ?? f.options[0]?.[0] ?? ''; read = () => el.value; }
  else if (f.type === 'textarea') { el = h('textarea.input', { ...p, value: f.value ?? '', rows: f.rows || 4, class: f.mono ? 'mono' : '' }); read = () => el.value; }
  else if (f.type === 'checkbox') { const i = h('input', { type: 'checkbox', checked: f.value, id }); return { el: h('div.field', { class: f.full ? 'full' : '' }, h('label.check', i, h('span', f.label, f.hint && h('div.hint', f.hint)))), read: () => i.checked, input: i }; }
  else if (f.type === 'multi') {
    const sel = new Set(f.value || []);
    el = h('div.checks', { id, role: 'group' }, f.options.length ? f.options.map(([v, l]) => h('label.check', h('input', { type: 'checkbox', checked: sel.has(v), onchange: e => e.target.checked ? sel.add(v) : sel.delete(v) }), h('span', l))) : h('span.muted', f.none || 'Chưa có lựa chọn nào.'));
    read = () => [...sel];
  } else if (f.type === 'custom') { el = f.el; read = f.read; }
  else { el = h('input.input', { ...p, type: f.type || 'text', value: f.value ?? '', min: f.min, max: f.max, step: f.type === 'number' ? 'any' : null, autocomplete: f.autocomplete || 'off', list: f.list ? id + 'l' : null }); read = () => f.type === 'number' ? (el.value === '' ? null : +el.value) : el.value; }
  return { el: h('div.field', { class: f.full || ['textarea', 'multi', 'custom'].includes(f.type) ? 'full' : '' }, h('label', { for: id }, f.label), el, f.list && h('datalist', { id: id + 'l' }, f.list.map(v => h('option', { value: v }))), f.hint && h('div.hint', { id: id + 'h' }, f.hint)), read, input: el };
}
/** Biểu mẫu: trả về node; onsubmit(values). */
export function form(fields, onsubmit, { submit = 'Lưu', extra, cancel, danger } = {}) {
  const cs = fields.filter(Boolean).map(f => ({ f, ...control(f) }));
  const err = h('span.errline.grow', { role: 'alert' });
  const values = () => Object.fromEntries(cs.filter(c => !c.f.show || c.f.show(cur())).map(c => [c.f.name, c.read()]));
  const cur = () => Object.fromEntries(cs.map(c => [c.f.name, c.read()]));
  const sync = () => { const v = cur(); for (const c of cs) if (c.f.show) { const on = c.f.show(v); c.el.hidden = !on; c.el.style.display = on ? '' : 'none'; c.el.querySelectorAll('input,select,textarea').forEach(i => { i.disabled = !on; }); } };
  const b = h('button.btn', { type: 'submit', class: danger ? 'danger' : 'primary' }, submit);
  const el = h('form', { onsubmit: async e => {
    e.preventDefault(); err.textContent = ''; b.disabled = true;
    try { await onsubmit(values()); } catch (x) { if (!(x instanceof ApiError)) console.error(x); err.textContent = x.message; } finally { b.disabled = false; }
  }, oninput: sync, onchange: sync }, h('div.formgrid', cs.map(c => c.el)), h('div.dfoot', { style: { padding: '16px 0 0' } }, err, extra && extra(values), cancel, b));
  sync();
  el.values = values; el.ctl = n => cs.find(c => c.f.name === n)?.input;
  return el;
}
export function formDialog(title, fields, onsubmit, o = {}) {
  const f = form(fields, async v => { const r = await onsubmit(v); if (r !== false) d.close(); }, o);
  const d = dialog(title, [o.intro && h('p.muted', { style: { 'margin-bottom': '12px' } }, o.intro), f], null, o.cls);
  return d;
}
export const debounce = (f, ms = 250) => { let t; return (...a) => { clearTimeout(t); t = setTimeout(() => f(...a), ms); }; };
/** Vùng tự tải: hiện khung chờ, lỗi có nút thử lại. */
export function load(fn, cls = '') {
  const el = h('div', { class: cls }), sk = h('div.skeleton');
  el.reload = async quiet => {
    if (!quiet || !el.firstChild) el.replaceChildren(sk);
    try { const r = await fn(); el.replaceChildren(...[r].flat(Infinity).filter(Boolean)); }
    catch (e) { if (!(e instanceof ApiError)) console.error(e); el.replaceChildren(empty(e.message, e.status === 402 ? null : btn('Thử lại', () => el.reload()))); }
  };
  el.done = el.reload();
  return el;
}
export const searchBox = (placeholder, oninput, value = '') => h('div.search', icon('search'), h('input.input', { type: 'search', placeholder, 'aria-label': placeholder, value, oninput: e => oninput(e.target.value) }));
export const seg = (opts, value, on) => { const el = h('div.seg', { role: 'group' }, opts.map(([v, l]) => h('button', { type: 'button', class: v === value ? 'on' : '', 'aria-pressed': String(v === value), onclick: e => { el.querySelectorAll('button').forEach(b => { b.classList.toggle('on', b === e.currentTarget); b.setAttribute('aria-pressed', b === e.currentTarget); }); on(v); } }, l))); return el; };
export const rangePicker = on => {
  const el = h('select.input', { 'aria-label': 'Khoảng thời gian', style: { width: 'auto' }, onchange: e => { range.set(+e.target.value); on(); } }, RANGES.map(([m, l]) => h('option', { value: m }, l + ' qua')));
  el.value = range.mins;
  return h('div.row', el, btn('', on, { ic: 'refresh', title: 'Tải lại' }));
};
