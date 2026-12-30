// Tìm kiếm log, mẫu log, pipeline, lưu trữ và data mapping.
import { h, get, post, patch, del, go, card, head, table, empty, load, range, rangePicker, fmt, int, time, date, agoEl, btn, linkBtn, confirm, toast, formDialog, form, dialog, searchBox, can, seg, store, kv, icon, notice, status, code, fail, ApiError, RANGES } from './core.js';
import { LV, logBars, mappings as loadMaps, dropMappings, unitOf } from './monitor.js';
import { refresh, every } from './main.js';
import { rank } from './charts.js';

const P = pid => `/projects/${pid}`;
const quote = v => /^[\w.\-]+$/.test(v) ? v : JSON.stringify(v);

export function detail(pid, l, addFilter) {
  const d = dialog('Chi tiết log', load(async () => {
    const m = await loadMaps(pid), show = (k, v) => { const f = m[k]; const num = f && !Number.isNaN(parseFloat(v)); return num ? h('span', { title: v }, fmt(+v, unitOf(k, '', m))) : v; };
    const rows = { source: l.source, host: l.host, service: l.service, ...l.attrs };
    return h('div.stack', h('div.row.wrap', h('span.tag', h('i.key.sq', { class: 'lv-' + l.level }), LV[l.level] || l.level), h('span', time(l.ts_ms)), !!l.rehydrated && h('span.tag', 'Nạp lại từ vStorage'), l.trace_id && h('a.btn.sm.right', { href: `#/p/${pid}/traces/${l.trace_id}` }, icon('trace'), 'Mở trace')),
      code(l.body, true), h('dl.kv', Object.entries(rows).filter(([, v]) => v).sort(([a], [b]) => a.localeCompare(b)).map(([k, v]) => [h('dt', m[k]?.label ? h('span', { title: k }, m[k].label) : k), h('dd.row', h('span', { style: { 'min-width': 0 } }, show(k, v)), addFilter && h('span.right.row', { style: { gap: 0 } }, btn('', () => { d.close(); addFilter(`${k}:${quote(v)}`); }, { ic: 'plus', kind: 'quiet sm', title: `Chỉ xem ${k} này` }), btn('', () => { d.close(); addFilter(`-${k}:${quote(v)}`); }, { ic: 'x', kind: 'quiet sm', title: `Loại trừ ${k} này` })))])));
  }), null, 'drawer');
}
export const line = (pid, l, add) => h('button.logline', { type: 'button', class: 'lv-' + l.level, onclick: () => detail(pid, l, add) }, h('i.bar'), h('span.muted.nowrap', time(l.ts_ms).replace(/\/\d{4}/, '')), h('span.lv', LV[l.level] || l.level), h('span.muted.trunc.src', l.service || l.source || l.host), h('span.msg', l.body));

const HELP = [['level:error', 'Theo mức độ'], ['service:api host:web-01', 'Nhiều điều kiện, đồng thời đúng'], ['"hết thời gian"', 'Cụm từ trong nội dung'], ['http.status:>=500', 'So sánh số'], ['-path:/health', 'Loại trừ'], ['(level:error OR level:fatal) host:db-*', 'Hoặc, ký tự đại diện'], ['user.id:*', 'Trường có tồn tại']];

export async function search({ pid, query, role }) {
  let q = query.q || '', live = null, last = [];
  if (query.from) range.abs = { from: +query.from, to: +query.to }; else if (query.mins) range.set(+query.mins);
  const input = h('input.input.mono', { type: 'search', value: q, placeholder: 'level:error service:api "hết thời gian"', 'aria-label': 'Tìm kiếm log', onkeydown: e => { if (e.key === 'Enter') run(); } });
  const err = h('div.errline', { role: 'alert' }), hist = h('div'), list = h('div'), facets = h('div.facets'), count = h('span.muted'), abs = h('span');
  const add = f => { input.value = [input.value.trim(), f].filter(Boolean).join(' '); run(); };
  const args = () => ({ ...range.get(), query: q });
  async function run() {
    q = input.value.trim(); err.textContent = '';
    history.replaceState(null, '', `#/p/${pid}/logs?` + new URLSearchParams({ ...(q && { q }), ...(range.abs || {}) }));
    abs.replaceChildren(...(range.abs ? [btn(`${time(range.abs.from, false)} – ${time(range.abs.to, false).slice(11)}`, () => { range.abs = null; run(); }, { ic: 'x', kind: 'sm', title: 'Bỏ khoảng đã chọn' })] : []));
    const a = args();
    list.replaceChildren(h('div.skeleton'));
    try {
      const [ls, hs] = await Promise.all([post(P(pid) + '/query/logs', { ...a, limit: 100 }), post(P(pid) + '/query/logs-histogram', a)]);
      last = ls; const n = hs.rows.reduce((x, r) => x + r.n, 0); count.textContent = `${int(n)} log`;
      hist.replaceChildren(logBars(hs, a, { height: 120, onpick: (from, to) => { range.abs = { from, to }; run(); } }));
      const rows = h('div.logs', ls.map(l => line(pid, l, add)));
      const more = ls.length === 100 && h('div.empty', btn('Tải thêm', async e => { const z = last[last.length - 1], x = await post(P(pid) + '/query/logs', { ...a, limit: 100, before_ts: z.ts_ms, before_id: z.id }); rows.append(...x.map(l => line(pid, l, add))); last = x.length ? x : last; if (x.length < 100) more.remove(); }));
      list.replaceChildren(...(ls.length ? [rows, more].filter(Boolean) : [empty(q ? 'Không có log khớp trong khoảng này. Thử mở rộng thời gian hoặc bỏ bớt điều kiện.' : 'Chưa có log trong khoảng này.', !q && linkBtn('Kết nối nguồn log', `/p/${pid}/connect`))]));
      post(P(pid) + '/query/logs-facets', a).then(f => drawFacets(f)).catch(() => {});
    } catch (e) { list.replaceChildren(); hist.replaceChildren(); if (e instanceof ApiError && e.status === 400) err.textContent = e.message; else fail(e); }
  }
  function drawFacets(f) {
    const g = new Map(); for (const x of f) (g.get(x.field) || g.set(x.field, []).get(x.field)).push(x);
    const first = ['level', 'service', 'source', 'host'], names = [...first.filter(k => g.has(k)), ...[...g.keys()].filter(k => !first.includes(k))];
    facets.replaceChildren(...names.slice(0, 40).map((k, i) => h('details', { open: i < 4 && innerWidth > 900 }, h('summary', { class: 'trunc', title: k }, { level: 'Mức độ', service: 'Dịch vụ', source: 'Nguồn', host: 'Máy chủ' }[k] || k), g.get(k).map(x => h('button', { type: 'button', title: `Lọc ${k}:${x.value}`, onclick: () => add(`${k}:${quote(x.value)}`) }, h('span.trunc', k === 'level' ? LV[x.value] || x.value : x.value), h('span', fmt(x.n)))))));
  }
  const liveBtn = btn('Theo dõi trực tiếp', () => {
    if (live) { live = null; liveBtn.classList.remove('primary'); return; }
    live = true; liveBtn.classList.add('primary'); range.abs = null;
    const tick = async () => { if (!live || !liveBtn.isConnected) return; try { const top = last[0], x = (await post(P(pid) + '/query/logs', { from: top ? top.ts_ms : Date.now() - 6e4, to: Date.now() + 6e4, query: q, limit: 200 })).filter(l => !last.some(o => o.id === l.id)); if (x.length) { let box = list.querySelector('.logs'); if (!box) list.replaceChildren(box = h('div.logs')); box.prepend(...x.map(l => line(pid, l, add))); last = [...x, ...last].slice(0, 1000); while (box.children.length > 1000) box.lastChild.remove(); } } catch (e) { fail(e); live = null; liveBtn.classList.remove('primary'); } setTimeout(tick, 2000); };
    tick();
  }, { ic: 'play' });
  const views = h('span.row'), sv = load(async () => {
    const l = (await get(P(pid) + '/views')).filter(v => v.kind === 'logs'), ed = can(role, 'editor');
    const sel = h('select.input', { 'aria-label': 'Bộ lọc đã lưu', style: { width: 'auto', 'max-width': '210px' }, onchange: () => { const v = l.find(x => x.id === sel.value); if (v) { input.value = v.params.q || ''; run(); } } }, h('option', { value: '' }, 'Bộ lọc đã lưu'), l.map(v => h('option', { value: v.id }, v.name)));
    views.replaceChildren(...[l.length > 0 && sel, ed && btn('Lưu bộ lọc', () => formDialog('Lưu bộ lọc', [{ name: 'name', label: 'Tên', required: true, full: true, value: l.find(x => x.id === sel.value)?.name, hint: 'Trùng tên sẽ ghi đè. Mọi người trong dự án đều dùng được.' }], async v => { await post(P(pid) + '/views', { kind: 'logs', name: v.name, params: { q: input.value.trim() } }); toast('Đã lưu bộ lọc'); sv.reload(); })), ed && l.length > 0 && btn('', async () => { const v = l.find(x => x.id === sel.value); if (!v) return toast('Chọn bộ lọc cần xóa trước.', true); await del(`${P(pid)}/views/${v.id}`); sv.reload(); }, { ic: 'trash', kind: 'quiet', title: 'Xóa bộ lọc đang chọn' })].filter(Boolean));
    return null;
  });
  run();
  const time_ = h('div.row', abs, rangePicker(run));
  return [head('Tìm kiếm log', null, time_), h('div.row.wrap', h('div.search', icon('search'), input), btn('Tìm', run, { kind: 'primary' }), liveBtn,
    views, btn('Xuất NDJSON', async () => { const r = await fetch(`/api/console${P(pid)}/query/logs-export`, { method: 'POST', headers: { 'X-VM-Request': '1', 'Content-Type': 'application/json' }, body: JSON.stringify(args()) }); if (!r.ok) throw new Error('Không xuất được log.'); const u = URL.createObjectURL(await r.blob()); h('a', { href: u, download: 'log.ndjson' }).click(); setTimeout(() => URL.revokeObjectURL(u), 5000); }, { ic: 'out' }),
    btn('', () => dialog('Cú pháp tìm kiếm', table([{ label: 'Ví dụ', get: x => h('code', x[0]) }, { label: 'Ý nghĩa', get: x => x[1] }], HELP)), { ic: 'help', kind: 'quiet', title: 'Cú pháp tìm kiếm' })), err,
    card(null, hist), h('div.logwrap', card('Bộ lọc nhanh', facets), h('section.card.flush', h('div.head', h('h2', 'Kết quả'), h('span.right', count)), h('div.body', list)))];
}

export async function patterns({ pid }) {
  let q = 'level:error OR level:warn';
  const input = h('input.input.mono', { type: 'search', value: q, 'aria-label': 'Lọc log', onkeydown: e => { if (e.key === 'Enter') draw(); } }), box = h('div');
  const draw = () => box.replaceChildren(load(async () => { const l = await post(P(pid) + '/query/logs-patterns', { ...range.get(), query: input.value }); return table([{ label: 'Số lần', num: true, get: x => int(x.n), cls: 'fit' }, { label: 'Mức', cls: 'fit', get: x => h('span.tag', h('i.key.sq', { class: 'lv-' + x.level }), LV[x.level] || x.level) }, { label: 'Nội dung mẫu', get: x => h('div', h('div.mono', { style: { 'word-break': 'break-word' } }, x.sample.slice(0, 260)), h('div.sub', x.source)) }, { label: 'Lần đầu', cls: 'fit', get: x => agoEl(x.first_ms) }, { label: 'Gần nhất', cls: 'fit', get: x => agoEl(x.last_ms) }], l, { empty: 'Không có log khớp trong khoảng này.', onrow: x => detail(pid, { ts_ms: x.last_ms, level: x.level, body: x.sample, source: x.source, attrs: {} }) }); }));
  draw();
  return [head('Mẫu log', 'Các log giống nhau được gom lại, bỏ qua phần thay đổi như số, ID và địa chỉ.', rangePicker(draw)), h('div.row', h('div.search', icon('search'), input), btn('Tìm', draw, { kind: 'primary' })), h('section.card.flush', h('div.body', box))];
}

// ---------- Pipeline ----------

const PROC = {
  json: ['Tách JSON', [['source', 'Trường nguồn', 'message']]], grok: ['Tách bằng mẫu Grok', [['source', 'Trường nguồn', 'message'], ['pattern', 'Mẫu', '%{IP:client.ip} %{WORD:http.method}']]], regex: ['Tách bằng biểu thức chính quy', [['source', 'Trường nguồn', 'message'], ['pattern', 'Biểu thức có nhóm đặt tên', '(?P<ma>\\d+)']]], kv: ['Tách cặp key=value', [['source', 'Trường nguồn', 'message']]],
  rename: ['Đổi tên trường', [['from', 'Từ', ''], ['to', 'Thành', '']]], remove: ['Bỏ trường', [['field', 'Trường', '']]], set: ['Gán giá trị', [['field', 'Trường', ''], ['value', 'Giá trị', '']]],
  convert: ['Chuyển kiểu dữ liệu', [['field', 'Trường', ''], ['to', 'Kiểu', [['integer', 'Số nguyên'], ['float', 'Số thực'], ['boolean', 'Đúng/sai'], ['bytes', 'Dung lượng (1.5GB)'], ['duration_ms', 'Thời lượng (250ms)'], ['percentage', 'Phần trăm (12%)'], ['lowercase', 'Chữ thường'], ['uppercase', 'Chữ hoa']]]]],
  date: ['Lấy thời gian từ trường', [['field', 'Trường', ''], ['format', 'Định dạng: iso8601, unix, unix_ms hoặc %d/%b/%Y', 'iso8601']]], mask: ['Che dữ liệu nhạy cảm', [['preset', 'Loại', [['email', 'Email'], ['phone', 'Số điện thoại'], ['card', 'Số thẻ'], ['custom', 'Biểu thức riêng']]], ['pattern', 'Biểu thức riêng', '']]], drop: ['Bỏ log khớp điều kiện', [['query', 'Điều kiện', 'level:debug']]],
};
function procEditor(list) {
  const box = h('div.stack.tight');
  const draw = () => box.replaceChildren(...list.map((p, i) => h('div.card', h('div.body.stack.tight', h('div.row', h('span.tag', i + 1), h('span.strong.grow', PROC[p.type][0]), i > 0 && btn('↑', () => { list.splice(i - 1, 0, ...list.splice(i, 1)); draw(); }, { kind: 'quiet sm', title: 'Đưa lên' }), btn('', () => { list.splice(i, 1); draw(); }, { ic: 'trash', kind: 'quiet sm', title: 'Bỏ bước' })),
    h('div.row.wrap', PROC[p.type][1].map(([k, l, d]) => { const id = 'pr' + i + k; const el = Array.isArray(d) ? h('select.input', { id, onchange: e => { p[k] = e.target.value; } }, d.map(([v, t]) => h('option', { value: v }, t))) : h('input.input.mono', { id, value: p[k] ?? '', placeholder: d, oninput: e => { p[k] = e.target.value; } }); if (Array.isArray(d)) el.value = p[k] ??= d[0][0]; return h('div.field.grow', { style: { 'min-width': k === 'pattern' ? '320px' : '130px' } }, h('label.small', { for: id }, l), el); }))))),
    (() => { const s = h('select.input', { 'aria-label': 'Thêm bước xử lý', onchange: e => { if (e.target.value) { list.push({ type: e.target.value }); draw(); } } }, h('option', { value: '' }, 'Thêm bước xử lý…'), Object.entries(PROC).map(([k, v]) => h('option', { value: k }, v[0]))); return s; })());
  draw();
  return box;
}
const clean = l => l.map(p => Object.fromEntries(Object.entries(p).filter(([k, v]) => k === 'type' || v !== '' || k === 'value')));

export async function pipelines({ pid, role }) {
  const ok = store.project.quotas.pipeline, ed = can(role, 'editor');
  const body = load(async () => {
    const l = await get(P(pid) + '/pipelines');
    const toggle = p => btn(p.enabled ? 'Tạm dừng' : 'Bật', async () => { await patch(`${P(pid)}/pipelines/${p.id}`, { ...p, enabled: !p.enabled }); body.reload(); }, { kind: 'sm' });
    return table([{ label: 'Thứ tự', num: true, cls: 'fit', get: p => p.position }, { label: 'Tên', get: p => [h('span.strong', p.name), h('div.sub.mono', p.filter || 'Áp dụng cho mọi log')] }, { label: 'Các bước', get: p => p.processors.map(x => PROC[x.type]?.[0] || x.type).join(' → ') }, { label: 'Trạng thái', get: p => p.enabled ? status('good', 'Đang chạy') : status('none', 'Tạm dừng') },
      { label: '', cls: 'fit', get: p => ed && h('div.row', toggle(p), btn('', () => edit(p), { ic: 'edit', kind: 'quiet sm', title: 'Sửa' }), btn('', async () => { if (await confirm('Xóa pipeline?', `Log mới sẽ không còn được xử lý bởi "${p.name}".`)) { await del(`${P(pid)}/pipelines/${p.id}`); body.reload(); } }, { ic: 'trash', kind: 'quiet sm', title: 'Xóa' })) }], l, { empty: 'Pipeline tách log thô thành các trường để tìm kiếm, cảnh báo và che dữ liệu nhạy cảm.' });
  });
  const edit = p => {
    const list = structuredClone(p?.processors || [{ type: 'json' }]), out = h('div'), sample = h('textarea.input.mono', { rows: 3, 'aria-label': 'Log mẫu', placeholder: 'Dán một dòng log thật vào đây' });
    const test = btn('Chạy thử', async () => { const r = await post(P(pid) + '/query/pipeline-test', { processors: clean(list), sample: sample.value }); out.replaceChildren(r.kept ? h('div.stack.tight', status('good', 'Log được giữ lại'), kv({ 'Nội dung': r.record.body, 'Mức độ': r.record.level, 'Thời gian': time(r.record.ts), ...r.record.attrs })) : status('warning', 'Log này sẽ bị bỏ')); });
    formDialog(p ? 'Sửa pipeline' : 'Tạo pipeline', [{ name: 'name', label: 'Tên', value: p?.name, required: true }, { name: 'position', label: 'Thứ tự chạy', type: 'number', value: p?.position ?? 0 }, { name: 'filter', label: 'Áp dụng cho log', value: p?.filter, placeholder: 'source:nginx', hint: 'Cùng cú pháp với tìm kiếm log. Để trống là mọi log.', full: true }, { name: 'processors', type: 'custom', label: 'Các bước xử lý', el: procEditor(list), read: () => clean(list) },
      { name: '_', type: 'custom', label: 'Thử với log mẫu', el: h('div.stack.tight', sample, h('div', test), out), read: () => null }],
      async v => { delete v._; v.enabled = p?.enabled ?? true; p ? await patch(`${P(pid)}/pipelines/${p.id}`, v) : await post(P(pid) + '/pipelines', v); toast('Đã lưu, áp dụng cho log mới trong vài giây'); body.reload(); }, { cls: 'wide', submit: 'Lưu pipeline' });
  };
  return [head('Pipeline', 'Tách trường, chuẩn hóa và che dữ liệu trước khi lưu. Chỉ tác động tới log mới.', ed && ok && btn('Tạo pipeline', () => edit(), { ic: 'plus', kind: 'primary' })), !ok && upgrade('Log Pipeline'), h('section.card.flush', h('div.body', body))];
}
export const upgrade = what => notice('none', `Gói hiện tại chưa bao gồm ${what}. `, h('a', { href: `#/o/${store.project.org_id}/plan` }, 'Xem các gói'));

// ---------- Lưu trữ ----------

export async function archive({ pid, role }) {
  const ok = store.project.quotas.archive, admin = can(role, 'admin'), J = { queued: ['none', 'Đang chờ'], running: ['warning', 'Đang nạp'], done: ['good', 'Hoàn tất'], failed: ['critical', 'Lỗi'] };
  const body = load(async () => {
    const d = await get(P(pid) + '/archive'), c = d.config, s = d.stats;
    const setup = () => formDialog(c ? 'Sửa kho lưu trữ' : 'Kết nối vStorage', [{ name: 'endpoint', label: 'Endpoint', value: c?.endpoint, placeholder: 'https://s3.vn-1.vstorage.example', required: true, full: true, hint: 'vStorage hoặc bất kỳ kho nào tương thích S3.' }, { name: 'region', label: 'Region', value: c?.region, required: true }, { name: 'bucket', label: 'Bucket', value: c?.bucket, required: true }, { name: 'prefix', label: 'Thư mục trong bucket', value: c?.prefix, full: true }, { name: 'access_key', label: 'Access key', required: !c }, { name: 'secret_key', label: 'Secret key', type: 'password', required: !c, hint: c && 'Để trống để giữ khóa cũ.' }, { name: 'enabled', label: 'Bật lưu trữ', type: 'checkbox', value: c?.enabled ?? true, full: true }],
      async v => { await post(P(pid) + '/archive', v); toast('Đã kết nối kho lưu trữ'); body.reload(); }, { submit: 'Kiểm tra và lưu' });
    if (!c) return card(null, empty('Log quá thời hạn lưu nóng sẽ bị xóa. Kết nối vStorage để giữ bản nén lâu dài và nạp lại khi cần điều tra.', ok && admin && btn('Kết nối vStorage', setup, { kind: 'primary' })));
    const iso = v => new Date(v).toISOString();
    const re = () => formDialog('Nạp lại log', [{ name: 'from', label: 'Từ', type: 'datetime-local', required: true }, { name: 'to', label: 'Đến', type: 'datetime-local', required: true, hint: 'Tối đa 31 ngày mỗi lần.' }, { name: 'query', label: 'Chỉ nạp log khớp', placeholder: 'service:api level:error', full: true }, { name: 'keep_days', label: 'Giữ trong (ngày)', type: 'number', value: 7, min: 1, required: true }], async v => { await post(P(pid) + '/rehydrations', { ...v, from: iso(v.from), to: iso(v.to) }); toast('Đã đưa vào hàng đợi'); body.reload(); }, { submit: 'Nạp lại', intro: 'Phần log vẫn còn trong hạn lưu nóng không cần nạp lại và sẽ được bỏ qua.' });
    return [c.last_error && notice('critical', 'Lần xuất gần nhất bị lỗi: ' + c.last_error), card('Kho lưu trữ', h('div.stack', kv({ 'Trạng thái': c.enabled ? status('good', 'Đang xuất mỗi giờ') : status('none', 'Tạm dừng'), Kho: `${c.bucket}${c.prefix ? '/' + c.prefix : ''} (${c.endpoint})`, 'Đã lưu đến': time(c.archived_until, false), 'Tổng cộng': `${int(s.row_count)} log trong ${int(s.files)} tệp, ${fmt(s.bytes, 'bytes')}`, 'Khoảng thời gian': s.first && `${date(s.first)} – ${date(s.last)}` })), { right: admin && [btn('Sửa', setup, { ic: 'edit', kind: 'sm' }), btn('Ngắt kết nối', async () => { if (await confirm('Ngắt kết nối vStorage?', 'Log mới sẽ không được lưu trữ dài hạn. Các tệp đã có trong bucket được giữ nguyên.', 'Ngắt kết nối')) { await del(P(pid) + '/archive'); body.reload(); } }, { kind: 'sm danger' })] }),
      card('Nạp lại log', table([{ label: 'Khoảng thời gian', get: j => `${time(j.from_ts, false)} – ${time(j.to_ts, false)}` }, { label: 'Điều kiện', get: j => h('code', j.query || 'tất cả') }, { label: 'Trạng thái', get: j => h('span', { title: j.error }, status(...J[j.status])) }, { label: 'Số log', num: true, get: j => int(j.row_count) }, { label: 'Người tạo', get: j => j.created_by }, { label: '', cls: 'fit', get: j => h('div.row', j.status === 'done' && btn('Xem log', () => { range.abs = { from: +new Date(j.from_ts), to: +new Date(j.to_ts) }; go(`/p/${pid}/logs?from=${range.abs.from}&to=${range.abs.to}${j.query ? '&q=' + encodeURIComponent(j.query) : ''}`); }, { kind: 'sm' }), ['done', 'failed'].includes(j.status) && can(role, 'editor') && btn('', async () => { await del(`${P(pid)}/rehydrations/${j.id}`); body.reload(); }, { ic: 'trash', kind: 'quiet sm', title: 'Xóa bản nạp lại' })) }], d.rehydrations, { empty: 'Chưa có lần nạp lại nào.' }), { cls: 'flush', right: can(role, 'editor') && store.project.quotas.rehydrate && btn('Nạp lại', re, { ic: 'refresh' }) })];
  }, 'stack');
  every(10000, () => { if (!document.querySelector('dialog')) body.reload(true); });
  return [head('Lưu trữ vStorage', `Log được tìm kiếm trực tiếp trong ${store.project.quotas.retention_log ?? 7} ngày, sau đó đọc lại từ kho lưu trữ.`), !ok && upgrade('lưu trữ dài hạn'), body];
}

const FORMATS = [['bytes', 'Dung lượng (B, KB, MB)'], ['bits', 'Bit'], ['percent', 'Phần trăm'], ['duration_ms', 'Thời lượng, mili giây'], ['duration_s', 'Thời lượng, giây'], ['date_ms', 'Ngày giờ, mili giây'], ['date_s', 'Ngày giờ, giây'], ['number', 'Số'], ['text', 'Văn bản']];
export async function mappings({ pid, role }) {
  const ed = can(role, 'editor');
  const add = m => formDialog(m ? 'Sửa cách hiển thị' : 'Thêm trường', [{ name: 'field', label: 'Trường log hoặc tên metric', value: m?.field, required: true, placeholder: 'http.response.size' }, { name: 'format', label: 'Hiển thị như', type: 'select', options: FORMATS, value: m?.format }, { name: 'label', label: 'Tên hiển thị', value: m?.label, full: true, placeholder: 'Dung lượng phản hồi' }], async v => { await post(P(pid) + '/mappings', v); dropMappings(); body.reload(); });
  const body = load(async () => table([{ label: 'Trường', get: m => h('code', m.field) }, { label: 'Tên hiển thị', get: m => m.label || '–' }, { label: 'Hiển thị như', get: m => FORMATS.find(f => f[0] === m.format)?.[1] }, { label: 'Ví dụ', get: m => m.format === 'text' ? '1536' : fmt(m.format === 'date_ms' ? Date.now() : m.format === 'date_s' ? Date.now() / 1000 : m.format === 'percent' ? 72.5 : 1536, m.format === 'number' ? '' : m.format) }, { label: '', cls: 'fit', get: m => ed && h('div.row', btn('', () => add(m), { ic: 'edit', kind: 'quiet sm', title: 'Sửa' }), btn('', async () => { await del(P(pid) + '/mappings', { field: m.field }); dropMappings(); body.reload(); }, { ic: 'trash', kind: 'quiet sm', title: 'Bỏ' })) }], await get(P(pid) + '/mappings'), { empty: 'Khai báo để số thô hiện thành đơn vị dễ đọc, ví dụ 1536 thành 1,5 KB.' }));
  return [head('Data mapping', 'Quy định cách hiển thị trường log và metric. Dữ liệu gốc không thay đổi.', ed && btn('Thêm trường', () => add(), { ic: 'plus', kind: 'primary' })), h('section.card.flush', h('div.body', body))];
}
