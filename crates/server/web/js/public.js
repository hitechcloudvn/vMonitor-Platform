// Trang không cần đăng nhập: dashboard được chia sẻ và tài liệu REST API.
import { h, api, store, card, empty, load, fmt, parts, range, rangePicker, btn, code, status, time, notice, icon } from './core.js';
import { lineChart, rank } from './charts.js';
import { logBars, unitOf } from './monitor.js';
import { logo, every } from './main.js';

const pub = async p => { const r = await fetch('/api/public' + p), d = await r.json().catch(() => ({})); if (!r.ok) throw Object.assign(new Error(r.status === 404 ? 'Liên kết không tồn tại, đã bị thu hồi hoặc hết hạn.' : d.message || 'Không tải được dữ liệu.'), { status: r.status }); return d; };

export function share({ token }) {
  const U = '/dashboards/' + encodeURIComponent(token);
  const el = load(async () => {
    const d = await pub(U).catch(e => { throw Object.assign(e, { shown: true }); }), map = Object.fromEntries(d.mappings.map(m => [m.field, m])), grid = h('div.grid');
    document.title = d.name; if (d.brand?.name) store.brand = d.brand;
    const body = (w, i) => load(async () => {
      if (w.type === 'note') return h('p', { style: { 'white-space': 'pre-wrap' } }, w.text);
      const r = range.get(), x = await pub(`${U}/widgets/${i}?mins=${range.mins}`), unit = unitOf(w.metric, x.unit || '', map);
      if (w.type === 'timeseries') return lineChart(x.series, { ...r, unit: unit + (x.rate && !/\/s$/.test(x.unit) ? '/s' : ''), step: x.step, threshold: w.threshold, label: w.title });
      if (w.type === 'log_hist') return logBars(x, r);
      if (['top', 'log_top'].includes(w.type)) return rank(x.values.map(v => ({ ...v, name: v.name.slice(v.name.indexOf('=') + 1) })), w.type === 'top' ? unit : '');
      const [a, b] = w.type === 'log_count' ? [fmt(x.values[0]?.value || 0), ''] : parts(x.values[0]?.value, unit + (x.kind && x.kind !== 'gauge' && x.agg !== 'count' ? '/s' : ''));
      return h('div.stat', { style: { padding: 0, border: 0 } }, h('div.v', a, h('span.u', b)));
    });
    const draw = () => grid.replaceChildren(...d.widgets.map((w, i) => card(w.title, body(w, i), { cls: 'w' + (w.w || 6) })));
    draw(); every(60000, draw);
    return [h('header.pagehead', h('span.brand', { style: { padding: 0 } }, logo()), h('div.grow', h('h1', d.name), h('p.muted', d.description)), rangePicker(draw)), d.widgets.length ? grid : empty('Dashboard chưa có widget nào chia sẻ được.')];
  }, 'stack');
  return h('main.page', { style: { margin: '0 auto' } }, el);
}

const VERB = { get: 'GET', post: 'POST', patch: 'PATCH', delete: 'DELETE' };
export function apiDocs() {
  let token = '', q = '';
  const pid = localStorage.getItem('project') || '';
  const el = load(async () => {
    const doc = await (await fetch('/api/v1/openapi.json')).json(), base = location.origin + '/api/v1', list = h('div.stack');
    const op = (path, m, o) => {
      const ex = o.requestBody?.content['application/json'].example, vals = {}, out = h('div'), ta = ex && h('textarea.input.mono', { rows: Math.min(14, JSON.stringify(ex, null, 2).split('\n').length + 1), 'aria-label': 'Nội dung gửi', value: JSON.stringify(ex, null, 2) });
      const inputs = o.parameters.map(p => { vals[p.name] = p.name === 'pid' ? pid : ''; return h('div.field', h('label', p.name + (p.required ? '' : ' (tùy chọn)')), h('input.input.mono', { 'aria-label': p.name, value: vals[p.name], placeholder: p.example ?? (p.schema.format === 'uuid' ? 'UUID' : ''), oninput: e => { vals[p.name] = e.target.value.trim(); } })); });
      const url = () => { const s = path.replace(/\{(\w+)\}/g, (_, n) => vals[n] ? encodeURIComponent(vals[n]) : `{${n}}`), qs = new URLSearchParams(o.parameters.filter(p => p.in === 'query' && vals[p.name]).map(p => [p.name, vals[p.name]])).toString(); return s + (qs && '?' + qs); };
      const run = async () => {
        if (!token) throw new Error('Dán token ở đầu trang trước khi gọi thử.');
        if (url().includes('{')) throw new Error('Điền đủ các tham số trong đường dẫn.');
        const t0 = performance.now(), r = await fetch('/api/v1' + url(), { method: VERB[m], headers: { Authorization: 'Bearer ' + token, ...(ta && { 'Content-Type': 'application/json' }) }, body: ta ? ta.value : undefined }), text = await r.text();
        let shown = text; try { shown = JSON.stringify(JSON.parse(text), null, 2); } catch { /* không phải JSON */ }
        out.replaceChildren(h('div.row', status(r.ok ? 'good' : 'critical', `HTTP ${r.status}`), h('span.muted.small', `${Math.round(performance.now() - t0)} ms, còn ${r.headers.get('x-ratelimit-remaining') ?? '–'} lượt gọi trong phút này`)), code(shown.length > 20000 ? shown.slice(0, 20000) + '\n…' : shown || '(trống)'));
      };
      let made = false;
      const d = h('details.op', { ontoggle: () => { if (!d.open || made) return; made = true; d.append(h('div.stack', { style: { padding: '4px 16px 16px' } }, inputs.length > 0 && h('div.formgrid', inputs), ta && h('div.field', h('label', 'Nội dung gửi'), ta), code(`curl -X ${VERB[m]} "${base}${path}" \\\n  -H "Authorization: Bearer $VMONITOR_TOKEN"${ex ? ` \\\n  -H "Content-Type: application/json" \\\n  -d '${JSON.stringify(ex)}'` : ''}`, true), h('div', btn(m === 'get' || path.includes('/query/') ? 'Gọi thử' : 'Gọi thử, có thay đổi dữ liệu', run, { ic: 'play', kind: m === 'delete' ? 'danger' : '' })), out)); } },
        h('summary', h('span.verb', { class: m }, VERB[m]), h('code', path), h('span.muted', o.summary)));
      return d;
    };
    const draw = () => {
      const s = q.toLowerCase(), g = new Map(doc.tags.map(t => [t.name, []]));
      for (const [p, ms] of Object.entries(doc.paths)) for (const [m, o] of Object.entries(ms)) if ((p + ' ' + o.summary + ' ' + o.tags[0]).toLowerCase().includes(s)) g.get(o.tags[0]).push(op(p, m, o));
      const some = [...g].filter(([, l]) => l.length);
      list.replaceChildren(...(some.length ? some.map(([t, l]) => card(t, l, { cls: 'flush' })) : [empty('Không có API nào khớp từ khóa.')]));
    };
    draw();
    return [h('header.pagehead', h('span.brand', { style: { padding: 0 } }, logo()), h('div.grow', h('h1', 'REST API'), h('p.muted', `Phiên bản ${doc.info.version}`)), h('a.btn', { href: '/api/v1/openapi.json', target: '_blank' }, 'Tải OpenAPI 3.1'), h('a.btn', { href: '#/' }, 'Về console')),
      card('Bắt đầu', h('div.stack', h('p', 'Tạo token trong mục Tài khoản và bảo mật. Token chỉ đọc gọi được GET và mọi đường dẫn /query/. Nên giới hạn token trong một dự án khi dùng cho CI hoặc script.'), code(`curl ${base}/me -H "Authorization: Bearer $VMONITOR_TOKEN"`, true),
        h('p.muted', 'Mỗi token gọi tối đa 600 lần mỗi phút. Khi vượt giới hạn, API trả 429 kèm header Retry-After. Lỗi luôn có dạng {"error": "mã", "message": "mô tả"}. Thời gian trong /query/ tính bằng mili giây từ 1970, các chỗ khác dùng RFC 3339.'),
        h('div.field', h('label', { for: 'apitoken' }, 'Token để gọi thử'), h('input.input.mono', { id: 'apitoken', type: 'password', autocomplete: 'off', placeholder: 'vmt_…', oninput: e => { token = e.target.value.trim(); } }), h('div.hint', 'Chỉ giữ trong trang này, mất khi tải lại.')))),
      h('div.search', icon('search'), h('input.input', { type: 'search', placeholder: 'Tìm API theo đường dẫn hoặc mô tả', 'aria-label': 'Tìm API', oninput: e => { q = e.target.value; draw(); } })), list];
  }, 'stack');
  return h('main.page', { style: { margin: '0 auto', 'max-width': '1100px' } }, el);
}
