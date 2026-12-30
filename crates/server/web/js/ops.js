// Heartbeat, lịch trực, trang trạng thái, mốc sự kiện, metric từ log, báo cáo và cấu hình dạng mã.
import { h, get, post, patch, del, go, card, head, table, stat, statu, status, empty, load, range, fmt, int, time, agoEl, btn, linkBtn, confirm, toast, fail, formDialog, dialog, can, seg, store, notice, code, copyBtn } from './core.js';
import { every, refresh } from './main.js';
import { LV } from './monitor.js';

const P = pid => `/projects/${pid}`;
const list = t => (t || '').split(/[\n,;]/).map(x => x.trim()).filter(Boolean);
const local = t => new Date(t - new Date(t).getTimezoneOffset() * 6e4).toISOString().slice(0, 16);
const iso = v => new Date(v).toISOString();
const page = (...c) => h('section.card.flush', h('div.body', c));
const trash = (title, text, fn, label) => btn('', async () => { if (await confirm(title, text, label)) await fn(); }, { ic: 'trash', kind: 'quiet sm', title: label || 'Xóa' });

// ---------- Heartbeat ----------

const HB = { ok: ['good', 'Đúng hạn'], running: ['good', 'Đang chạy'], new: ['none', 'Chưa báo về'], paused: ['none', 'Tạm dừng'], late: ['critical', 'Quá hạn'], failed: ['critical', 'Báo lỗi'] };
const PERIOD = [[300, '5 phút'], [900, '15 phút'], [3600, '1 giờ'], [21600, '6 giờ'], [43200, '12 giờ'], [86400, '1 ngày'], [604800, '1 tuần'], [2592000, '30 ngày']];
const nearest = (opts, v) => opts.some(o => o[0] === v) ? opts : [...opts, [v, fmt(v, 's')]].sort((a, b) => a[0] - b[0]);
function editHeartbeat(pid, x, done) {
  formDialog(x ? 'Sửa heartbeat' : 'Tạo heartbeat', [{ name: 'name', label: 'Tên', value: x?.name, required: true, full: true, placeholder: 'Sao lưu cơ sở dữ liệu' },
    { name: 'period', label: 'Chạy mỗi', type: 'select', options: nearest(PERIOD, x?.period_secs || 86400).map(([v, l]) => [String(v), l]), value: String(x?.period_secs || 86400) },
    { name: 'grace', label: 'Cho phép trễ (phút)', type: 'number', min: 1, required: true, value: (x?.grace_secs || 1800) / 60, hint: 'Sau thời gian này mới tính là quá hạn.' }],
  async v => { const b = { name: v.name, period_secs: +v.period, grace_secs: Math.round(v.grace * 60), enabled: x?.enabled ?? true }; const r = x ? await patch(`${P(pid)}/heartbeats/${x.id}`, b) : await post(P(pid) + '/heartbeats', b); done(r); }, { submit: x ? 'Lưu' : 'Tạo heartbeat' });
}
export function heartbeats({ pid, role }) {
  const ed = can(role, 'editor'), add = () => editHeartbeat(pid, null, r => go(`/p/${pid}/heartbeats/${r.id}`));
  const body = load(async () => table([{ label: 'Trạng thái', cls: 'fit', get: x => status(...HB[x.state]) }, { label: 'Tác vụ', get: x => h('a.strong', { href: `#/p/${pid}/heartbeats/${x.id}` }, x.name) }, { label: 'Chạy mỗi', get: x => fmt(x.period_secs, 's') }, { label: 'Lần báo gần nhất', get: x => agoEl(x.last_ping_at) }, { label: 'Thời gian chạy', num: true, get: x => x.last_duration_ms == null ? '–' : fmt(x.last_duration_ms, 'ms') }],
    await get(P(pid) + '/heartbeats'), { onrow: x => go(`/p/${pid}/heartbeats/${x.id}`), empty: 'Cron, sao lưu và tác vụ nền tự báo về sau mỗi lần chạy. Nếu không thấy báo đúng hạn, vMonitor mở sự cố.', action: ed && btn('Tạo heartbeat', add, { kind: 'primary' }) }));
  every(20000, () => body.reload(true));
  return [head('Heartbeat', 'Phát hiện tác vụ định kỳ không chạy, chạy trễ hoặc lỗi.', ed && btn('Tạo heartbeat', add, { ic: 'plus', kind: 'primary' })), page(body)];
}
export async function heartbeat({ pid, id, role }) {
  const x = await get(`${P(pid)}/heartbeats/${id}`), ed = can(role, 'editor'), K = { ok: ['good', 'Xong'], start: ['none', 'Bắt đầu'], fail: ['critical', 'Lỗi'] };
  every(20000, () => { if (!document.querySelector('dialog')) refresh(); });
  return [h('a', { href: `#/p/${pid}/heartbeats` }, '← Heartbeat'), head(x.name, `Chạy mỗi ${fmt(x.period_secs, 's')}, cho phép trễ ${fmt(x.grace_secs, 's')}`, status(...HB[x.state]),
    ed && btn(x.enabled ? 'Tạm dừng' : 'Bật', async () => { await patch(`${P(pid)}/heartbeats/${id}`, { ...x, enabled: !x.enabled }); refresh(); }), ed && btn('Sửa', () => editHeartbeat(pid, x, refresh), { ic: 'edit' }), ed && trash('Xóa heartbeat?', `Địa chỉ báo về của "${x.name}" sẽ ngừng hoạt động.`, async () => { await del(`${P(pid)}/heartbeats/${id}`); go(`/p/${pid}/heartbeats`); })),
  x.url && card('Báo về vMonitor', h('div.stack', h('p.muted', 'Gọi địa chỉ này khi tác vụ chạy xong. Ai có địa chỉ đều báo về được, vì vậy hãy giữ kín.'), code(`# Trong crontab: báo mã thoát của lệnh, 0 là thành công\n0 2 * * * /opt/backup.sh; curl -fsS -m 10 --retry 3 ${x.url}/$?`, true),
    h('p.muted', 'Muốn đo thời gian chạy, gọi thêm địa chỉ bắt đầu trước khi chạy:'), code(`curl -fsS -m 10 ${x.url}/start\n/opt/backup.sh && curl -fsS -m 10 -d "Đã sao lưu 12 GB" ${x.url} || curl -fsS -m 10 ${x.url}/fail`, true))),
  card('Lịch sử báo về', table([{ label: 'Lúc', cls: 'fit', get: p => time(p.at) }, { label: 'Kết quả', cls: 'fit', get: p => status(...(K[p.kind] || K.ok)) }, { label: 'Thời gian chạy', num: true, get: p => p.duration_ms == null ? '–' : fmt(p.duration_ms, 'ms') }, { label: 'Ghi chú', get: p => p.note }], x.pings, { empty: 'Chưa nhận lần báo nào.' }), { cls: 'flush' })];
}

// ---------- Trực và leo thang ----------

const ROT = [[43200, '12 giờ'], [86400, '1 ngày'], [604800, '1 tuần'], [1209600, '2 tuần']];
/** Danh sách sửa được nhiều dòng; draw(item) trả về các ô nhập. */
function rows(items, draw, blank, addLabel) {
  const box = h('div.stack.tight'), paint = () => box.replaceChildren(...items.map((it, i) => h('div.row', draw(it, i, paint), btn('', () => { items.splice(i, 1); paint(); }, { ic: 'x', kind: 'quiet sm', title: 'Bỏ dòng này' }))), h('div', btn(addLabel, () => { items.push(blank()); paint(); }, { ic: 'plus', kind: 'sm' })));
  paint();
  return box;
}
const cell = (o, k, label, p = {}) => h('input.input', { 'aria-label': label, placeholder: label, value: o[k] || '', oninput: e => { o[k] = e.target.value; }, ...p });
const pick = (o, k, label, opts, on) => { const el = h('select.input', { 'aria-label': label, onchange: e => { o[k] = e.target.value; on?.(); } }, opts.map(([v, l]) => h('option', { value: v }, l))); el.value = o[k] ?? ''; return el; };

function editSchedule(pid, x, done) {
  const ms = structuredClone(x?.members || [{ name: store.me.name || store.me.email, email: store.me.email, phone: '' }]);
  formDialog(x ? 'Sửa lịch trực' : 'Tạo lịch trực', [{ name: 'name', label: 'Tên', value: x?.name, required: true, full: true, placeholder: 'Trực hệ thống' }, { name: 'starts', label: 'Ca đầu bắt đầu', type: 'datetime-local', required: true, value: local(x ? +new Date(x.starts_at) : new Date().setHours(8, 0, 0, 0)) }, { name: 'rot', label: 'Đổi ca mỗi', type: 'select', options: nearest(ROT, x?.rotation_secs || 604800).map(([v, l]) => [String(v), l]), value: String(x?.rotation_secs || 604800) },
    { name: 'members', type: 'custom', label: 'Người trực, theo thứ tự luân phiên', el: rows(ms, m => [cell(m, 'name', 'Tên'), cell(m, 'email', 'Email', { type: 'email' }), cell(m, 'phone', 'Số điện thoại')], () => ({}), 'Thêm người'), read: () => ms, hint: 'Báo qua email và SMS nếu có số điện thoại.' }],
  async v => { const b = { name: v.name, starts_at: iso(v.starts), rotation_secs: +v.rot, members: ms.map(m => ({ name: m.name || '', email: m.email || '', phone: m.phone || '' })) }; x ? await patch(`${P(pid)}/oncall/${x.id}`, b) : await post(P(pid) + '/oncall', b); done(); }, { cls: 'wide', submit: x ? 'Lưu' : 'Tạo lịch trực' });
}
function editPolicy(pid, x, sch, chs, done) {
  const st = (x?.steps || [{ after_mins: 5, schedule_ids: sch.slice(0, 1).map(s => s.id) }]).map(s => ({ after_mins: s.after_mins, to: s.schedule_ids?.[0] ? 's' + s.schedule_ids[0] : s.channel_ids?.[0] ? 'c' + s.channel_ids[0] : '', rest: s }));
  const opts = [['', 'Chọn nơi báo'], ...sch.map(s => ['s' + s.id, 'Người trực: ' + s.name]), ...chs.map(c => ['c' + c.id, 'Kênh: ' + c.name])];
  formDialog(x ? 'Sửa chính sách leo thang' : 'Tạo chính sách leo thang', [{ name: 'name', label: 'Tên', value: x?.name, required: true, placeholder: 'Sự cố khẩn' }, { name: 'repeats', label: 'Lặp lại toàn bộ (lần)', type: 'number', min: 0, max: 10, value: x?.repeats ?? 1 },
    { name: 'steps', type: 'custom', label: 'Các bước, dừng khi có người nhận xử lý', el: rows(st, (s, i) => [h('span.muted.nowrap', i ? 'Sau thêm' : 'Sau'), cell(s, 'after_mins', 'Số phút', { type: 'number', min: 0, style: { width: '84px' }, value: String(s.after_mins ?? '') }), h('span.muted', 'phút, báo'), h('div.grow', pick(s, 'to', 'Nơi báo', opts, () => { s.rest = null; }))], () => ({ after_mins: 10, to: '' }), 'Thêm bước'), read: () => st }],
  async v => {
    if (st.some(s => !s.to)) throw new Error('Chọn nơi báo cho mọi bước.');
    const steps = st.map(s => ({ after_mins: +s.after_mins, ...(s.rest ? { schedule_ids: s.rest.schedule_ids, channel_ids: s.rest.channel_ids } : s.to[0] === 's' ? { schedule_ids: [s.to.slice(1)] } : { channel_ids: [s.to.slice(1)] }) }));
    const b = { name: v.name, repeats: v.repeats || 0, steps }; x ? await patch(`${P(pid)}/escalations/${x.id}`, b) : await post(P(pid) + '/escalations', b); done();
  }, { cls: 'wide', submit: x ? 'Lưu' : 'Tạo chính sách' });
}
export function oncall({ pid, role }) {
  const ed = can(role, 'editor'), again = () => body.reload(), span = u => `${time(u.from || u.starts_at, false)} – ${time(u.to || u.ends_at, false)}`;
  const swap = x => { const o = {}; formDialog('Trực thay', [{ name: 'who', label: 'Người trực thay', type: 'custom', el: h('div.row', cell(o, 'name', 'Tên'), cell(o, 'email', 'Email', { type: 'email' }), cell(o, 'phone', 'Số điện thoại')), read: () => o }, { name: 'a', label: 'Từ', type: 'datetime-local', value: local(Date.now()), required: true }, { name: 'b', label: 'Đến', type: 'datetime-local', value: local(Date.now() + 864e5), required: true }], async v => { await post(`${P(pid)}/oncall/${x.id}/overrides`, { member: { name: o.name || '', email: o.email || '', phone: o.phone || '' }, starts_at: iso(v.a), ends_at: iso(v.b) }); again(); }, { submit: 'Đặt trực thay', cls: 'wide' }); };
  const body = load(async () => {
    const [sch, pol, chs] = await Promise.all([get(P(pid) + '/oncall'), get(P(pid) + '/escalations'), get(P(pid) + '/channels')]), nm = (l, id) => l.find(x => x.id === id)?.name || 'đã xóa';
    return [sch.length ? h('div.grid', sch.map(x => card(x.name, h('div.stack', h('div', h('div.muted.small', 'Đang trực'), h('div', { style: { 'font-size': '1.3rem', 'font-weight': 600 } }, x.on_duty?.name || 'Chưa bắt đầu'), h('div.muted', [x.on_duty?.email, x.on_duty?.phone].filter(Boolean).join(', '))),
      h('div', h('h3', 'Các ca tới'), h('div.stack.tight', { style: { 'margin-top': '6px' } }, x.upcoming.map(u => h('div.row', h('span.grow', u.name), h('span.muted.small', span(u)))))),
      x.overrides.length > 0 && h('div', h('h3', 'Trực thay'), x.overrides.map(o => h('div.row', h('span.grow', o.member.name), h('span.muted.small', span(o)), ed && btn('', async () => { await del(`${P(pid)}/oncall/${x.id}/overrides/${o.id}`); again(); }, { ic: 'x', kind: 'quiet sm', title: 'Bỏ trực thay' }))))),
    { cls: 'w6', right: ed && [btn('Trực thay', () => swap(x), { kind: 'sm' }), btn('', () => editSchedule(pid, x, again), { ic: 'edit', kind: 'quiet sm', title: 'Sửa' }), trash('Xóa lịch trực?', `"${x.name}" sẽ bị xóa cùng các ca trực thay.`, async () => { await del(`${P(pid)}/oncall/${x.id}`); again(); })] })))
      : card(null, empty('Chưa có lịch trực. Lịch trực cho biết ai chịu trách nhiệm ở từng thời điểm.', ed && btn('Tạo lịch trực', () => editSchedule(pid, null, again), { kind: 'primary' }))),
    card('Chính sách leo thang', table([{ label: 'Tên', get: p => h('span.strong', p.name) }, { label: 'Các bước', get: p => h('div.stack.tight', p.steps.map(s => h('div', `Sau ${s.after_mins} phút: ${[...(s.schedule_ids || []).map(i => 'người trực ' + nm(sch, i)), ...(s.channel_ids || []).map(i => 'kênh ' + nm(chs, i))].join(', ')}`))) }, { label: 'Lặp lại', get: p => p.repeats ? `${p.repeats} lần` : 'Không' }, { label: '', cls: 'fit', get: p => ed && h('div.row', btn('', () => editPolicy(pid, p, sch, chs, again), { ic: 'edit', kind: 'quiet sm', title: 'Sửa' }), trash('Xóa chính sách?', `Các luật đang dùng "${p.name}" sẽ không còn leo thang.`, async () => { await del(`${P(pid)}/escalations/${p.id}`); again(); })) }], pol, { empty: 'Nếu không ai nhận xử lý, vMonitor báo tiếp cho người hoặc kênh kế tiếp. Chọn chính sách trong từng luật cảnh báo.' }), { cls: 'flush', right: ed && (sch.length || chs.length) && btn('Tạo chính sách', () => editPolicy(pid, null, sch, chs, again), { ic: 'plus' }) })];
  }, 'stack');
  return [head('Trực và leo thang', 'Biết ai đang trực và báo tiếp khi chưa có người nhận xử lý.', ed && btn('Tạo lịch trực', () => editSchedule(pid, null, again), { ic: 'plus', kind: 'primary' })), body];
}

// ---------- Trang trạng thái ----------

export const PS = { investigating: 'Đang kiểm tra', identified: 'Đã rõ nguyên nhân', monitoring: 'Đang theo dõi', resolved: 'Đã khắc phục', scheduled: 'Đã lên lịch', in_progress: 'Đang bảo trì', completed: 'Đã hoàn thành' };
const IMPACT = [['none', 'Không ảnh hưởng'], ['minor', 'Một phần'], ['major', 'Nghiêm trọng']];
async function editPage(pid, x, done) {
  const [cs, hs] = await Promise.all([get(P(pid) + '/checks'), get(P(pid) + '/heartbeats')]);
  const items = (x?.components || cs.slice(0, 10).map(c => ({ name: c.name, check_id: c.id }))).map(c => ({ name: c.name, group: c.group, src: c.check_id ? 'c' + c.check_id : c.heartbeat_id ? 'h' + c.heartbeat_id : 'm' + (c.manual || 'up') }));
  const opts = [...cs.map(c => ['c' + c.id, 'Bài kiểm tra: ' + c.name]), ...hs.map(c => ['h' + c.id, 'Heartbeat: ' + c.name]), ['mup', 'Đặt tay: hoạt động'], ['mdegraded', 'Đặt tay: gián đoạn một phần'], ['mdown', 'Đặt tay: ngừng hoạt động']];
  formDialog(x ? 'Sửa trang trạng thái' : 'Tạo trang trạng thái', [{ name: 'title', label: 'Tiêu đề', value: x?.title, required: true, placeholder: 'Trạng thái dịch vụ An Phát' }, { name: 'slug', label: 'Đường dẫn', value: x?.slug, required: true, placeholder: 'an-phat', hint: `${location.origin}/status/…` }, { name: 'description', label: 'Mô tả', value: x?.description, full: true },
    { name: 'c', type: 'custom', label: 'Thành phần', el: rows(items, c => [cell(c, 'name', 'Tên hiển thị'), cell(c, 'group', 'Nhóm'), pick(c, 'src', 'Nguồn trạng thái', opts)], () => ({ src: 'mup' }), 'Thêm thành phần'), read: () => items, hint: 'Người xem chỉ thấy tên hiển thị, không thấy URL hay nội dung lỗi.' }, { name: 'published', label: 'Công bố trang này', type: 'checkbox', value: x?.published ?? false, full: true }],
  async v => { const b = { title: v.title, slug: v.slug.trim(), description: v.description, published: v.published, components: items.map(c => ({ name: c.name || '', group: c.group || '', ...({ c: { check_id: c.src.slice(1) }, h: { heartbeat_id: c.src.slice(1) }, m: { manual: c.src.slice(1) } }[c.src[0]]) })) }; const r = x ? await patch(`${P(pid)}/status-pages/${x.id}`, b) : await post(P(pid) + '/status-pages', b); done(r); }, { cls: 'wide', submit: x ? 'Lưu' : 'Tạo trang' });
}
export function statusPages({ pid, role }) {
  const ed = can(role, 'editor'), add = () => editPage(pid, null, r => go(`/p/${pid}/status-pages/${r.id}`));
  return [head('Trang trạng thái', 'Trang công khai để khách hàng tự xem dịch vụ có hoạt động không.', ed && btn('Tạo trang', add, { ic: 'plus', kind: 'primary' })), page(load(async () => table([{ label: 'Trang', get: x => h('a.strong', { href: `#/p/${pid}/status-pages/${x.id}` }, x.title) }, { label: 'Địa chỉ', get: x => x.published ? h('a', { href: '/status/' + x.slug, target: '_blank' }, '/status/' + x.slug) : h('span.muted', '/status/' + x.slug) }, { label: 'Hiển thị', get: x => x.published ? status('good', 'Đang công bố') : status('none', 'Bản nháp') }, { label: 'Thành phần', num: true, get: x => x.components }, { label: 'Thông báo đang mở', num: true, get: x => x.open_posts }],
    await get(P(pid) + '/status-pages'), { onrow: x => go(`/p/${pid}/status-pages/${x.id}`), empty: 'Trang trạng thái lấy kết quả từ bài kiểm tra và heartbeat, giảm số yêu cầu hỗ trợ khi có sự cố.', action: ed && btn('Tạo trang', add, { kind: 'primary' }) })))];
}
export async function statusPage({ pid, id, role }) {
  const x = await get(`${P(pid)}/status-pages/${id}`), ed = can(role, 'editor'), url = `${location.origin}/status/${x.slug}`, U = `${P(pid)}/status-pages/${id}`;
  const add = () => formDialog('Đăng thông báo', [{ name: 'kind', label: 'Loại', type: 'select', options: [['incident', 'Sự cố'], ['maintenance', 'Bảo trì']] }, { name: 'impact', label: 'Mức ảnh hưởng', type: 'select', options: IMPACT, value: 'minor' }, { name: 'title', label: 'Tiêu đề', required: true, full: true, placeholder: 'Thanh toán phản hồi chậm' }, { name: 'a', label: 'Bắt đầu', type: 'datetime-local', value: local(Date.now() + 36e5), required: true, show: v => v.kind === 'maintenance' }, { name: 'b', label: 'Kết thúc', type: 'datetime-local', value: local(Date.now() + 108e5), required: true, show: v => v.kind === 'maintenance' }, { name: 'message', label: 'Nội dung', type: 'textarea', required: true }],
    async v => { await post(U + '/posts', { kind: v.kind, impact: v.impact, title: v.title, message: v.message, ...(v.a && { starts_at: iso(v.a), ends_at: iso(v.b) }) }); refresh(); }, { submit: 'Đăng' });
  const update = p => formDialog('Cập nhật thông báo', [{ name: 'status', label: 'Trạng thái', type: 'select', options: (p.kind === 'maintenance' ? ['scheduled', 'in_progress', 'completed'] : ['investigating', 'identified', 'monitoring', 'resolved']).map(k => [k, PS[k]]), value: p.status }, { name: 'impact', label: 'Mức ảnh hưởng', type: 'select', options: IMPACT, value: p.impact }, { name: 'message', label: 'Nội dung', type: 'textarea', required: true }], async v => { await patch(`${U}/posts/${p.id}`, v); refresh(); }, { submit: 'Đăng cập nhật' });
  return [h('a', { href: `#/p/${pid}/status-pages` }, '← Trang trạng thái'), head(x.title, x.description, x.published ? status('good', 'Đang công bố') : status('none', 'Bản nháp'), x.published && h('a.btn', { href: url, target: '_blank' }, 'Mở trang'), ed && btn('Sửa', () => editPage(pid, x, refresh), { ic: 'edit' }), ed && btn('Đăng thông báo', add, { kind: 'primary' }), ed && trash('Xóa trang trạng thái?', `Địa chỉ /status/${x.slug} sẽ ngừng hoạt động.`, async () => { await del(U); go(`/p/${pid}/status-pages`); })),
    !x.published && notice('none', 'Trang đang là bản nháp, người ngoài chưa xem được. Bấm "Sửa" để công bố.'),
    card('Thông báo', table([{ label: 'Trạng thái', cls: 'fit', get: p => status(['resolved', 'completed'].includes(p.status) ? 'good' : p.status === 'scheduled' ? 'none' : p.impact === 'major' ? 'critical' : 'warning', PS[p.status]) }, { label: 'Tiêu đề', get: p => [h('span.strong', p.title), h('div.sub', p.updates[p.updates.length - 1]?.message)] }, { label: 'Bắt đầu', cls: 'fit', get: p => time(p.starts_at, false) }, { label: 'Kết thúc', cls: 'fit', get: p => p.ends_at ? time(p.ends_at, false) : '–' }, { label: '', cls: 'fit', get: p => ed && h('div.row', btn('Cập nhật', () => update(p), { kind: 'sm' }), trash('Xóa thông báo?', 'Thông báo biến mất khỏi trang công khai.', async () => { await del(`${U}/posts/${p.id}`); refresh(); })) }], x.posts, { empty: 'Chưa đăng thông báo nào.' }), { cls: 'flush' }),
    card('Thành phần', table([{ label: 'Tên hiển thị', get: c => c.name }, { label: 'Nhóm', get: c => c.group }, { label: 'Nguồn', get: c => c.check_id ? 'Bài kiểm tra' : c.heartbeat_id ? 'Heartbeat' : 'Đặt tay' }], x.components, { empty: 'Chưa có thành phần.' }), { cls: 'flush' }),
    x.published && card('Nhúng vào website', h('div.stack', code(`<a href="${url}"><img src="${location.origin}/api/public/status/${x.slug}/badge.svg" alt="Trạng thái dịch vụ"></a>`, true), h('p.muted', 'Dữ liệu JSON: ', h('a', { href: `/api/public/status/${x.slug}`, target: '_blank' }, `/api/public/status/${x.slug}`), '. Nguồn cấp Atom: ', h('a', { href: `/api/public/status/${x.slug}/feed.xml`, target: '_blank' }, 'feed.xml'))))];
}

// ---------- Mốc sự kiện ----------

const EK = { deploy: 'Triển khai', config: 'Cấu hình', note: 'Ghi chú' };
export function events({ pid, role }) {
  const ed = can(role, 'editor');
  const add = () => formDialog('Ghi mốc sự kiện', [{ name: 'kind', label: 'Loại', type: 'select', options: Object.entries(EK) }, { name: 'at', label: 'Lúc', type: 'datetime-local', value: local(Date.now()), required: true }, { name: 'title', label: 'Tiêu đề', required: true, full: true, placeholder: 'Phát hành 2.4.0' }, { name: 'service', label: 'Dịch vụ' }, { name: 'version', label: 'Phiên bản' }, { name: 'url', label: 'Liên kết', type: 'url', full: true }, { name: 'text', label: 'Chi tiết', type: 'textarea', rows: 2 }], async v => { await post(P(pid) + '/events', { ...v, at: iso(v.at) }); dropMarks(); body.reload(); }, { submit: 'Ghi mốc' });
  const body = load(async () => table([{ label: 'Lúc', cls: 'fit', get: e => time(e.at, false) }, { label: 'Loại', cls: 'fit', get: e => h('span.tag', EK[e.kind]) }, { label: 'Sự kiện', get: e => [e.url ? h('a.strong', { href: e.url, target: '_blank', rel: 'noreferrer' }, e.title) : h('span.strong', e.title), e.text && h('div.sub', e.text)] }, { label: 'Dịch vụ', get: e => e.service }, { label: 'Phiên bản', get: e => e.version }, { label: 'Người ghi', get: e => e.created_by }, { label: '', cls: 'fit', get: e => ed && trash('Xóa mốc sự kiện?', `"${e.title}" sẽ biến khỏi mọi biểu đồ.`, async () => { await del(`${P(pid)}/events/${e.id}`); dropMarks(); body.reload(); }) }], await get(`${P(pid)}/events?from=${Date.now() - 90 * 864e5}`), { empty: 'Ghi lại lần triển khai và thay đổi để thấy ngay trên biểu đồ điều gì đã làm số liệu thay đổi.' }));
  return [head('Mốc sự kiện', 'Hiện thành vạch dọc trên biểu đồ metric và dịch vụ.', ed && btn('Ghi mốc', add, { ic: 'plus', kind: 'primary' })), page(body),
    card('Báo tự động từ CI/CD', h('div.stack', h('p.muted', 'Dùng khóa gửi dữ liệu của dự án, đặt ở bước cuối của quy trình triển khai.'), code(`curl -fsS -X POST ${location.origin}/ingest/v1/events \\\n  -H "X-VM-Key: $VMONITOR_KEY" -H "Content-Type: application/json" \\\n  -d '{"kind":"deploy","title":"Phát hành 2.4.0","service":"web","version":"2.4.0"}'`, true)))];
}
let cache = {};
/** Mốc sự kiện để vẽ lên biểu đồ; giữ 30 giây để nhiều biểu đồ dùng chung một lần gọi. */
export async function marks(pid, r, service = '') {
  const k = [pid, service, Math.round(r.from / 3e4), Math.round(r.to / 3e4)].join();
  if (cache.k !== k) cache = { k, v: get(`${P(pid)}/events?from=${r.from}&to=${r.to}&service=${encodeURIComponent(service)}`).then(l => l.map(e => ({ t: +new Date(e.at), name: [e.title, e.service, e.version && !e.title.includes(e.version) && e.version].filter(Boolean).join(', ') }))).catch(() => []) };
  return cache.v;
}
const dropMarks = () => { cache = {}; };

// ---------- Metric từ log ----------

const LA = { count: 'Đếm số log', sum: 'Tổng của trường', avg: 'Trung bình của trường', max: 'Lớn nhất của trường' };
export function logMetrics({ pid, role }) {
  const ed = can(role, 'editor');
  const edit = x => formDialog(x ? 'Sửa metric từ log' : 'Tạo metric từ log', [{ name: 'name', label: 'Tên metric', value: x?.name, required: true, placeholder: 'log.don_hang.gia_tri' }, { name: 'query', label: 'Log khớp', value: x?.query, placeholder: 'service:thanh-toan level:error' }, { name: 'agg', label: 'Cách tính', type: 'select', options: Object.entries(LA), value: x?.agg }, { name: 'field', label: 'Trường số', value: x?.field, required: true, placeholder: 'thoi_gian_ms', show: v => v.agg !== 'count' }, { name: 'group_by', label: 'Tách theo trường', value: x?.group_by?.join(', '), placeholder: 'service, ma_loi', hint: 'Tối đa 5 trường ít giá trị.' }, { name: 'unit', label: 'Đơn vị', value: x?.unit, placeholder: 'ms, bytes, vnd' }],
    async v => { const b = { ...v, field: v.field || '', group_by: list(v.group_by), enabled: x?.enabled ?? true }; x ? await patch(`${P(pid)}/log-metrics/${x.id}`, b) : await post(P(pid) + '/log-metrics', b); body.reload(); toast(x ? 'Đã lưu' : 'Metric có dữ liệu từ log tiếp theo'); }, { submit: x ? 'Lưu' : 'Tạo metric' });
  const body = load(async () => table([{ label: 'Metric', get: x => h('a.strong', { href: `#/p/${pid}/metrics?name=${encodeURIComponent(x.name)}` }, x.name) }, { label: 'Log khớp', get: x => x.query ? h('code', x.query) : 'Mọi log' }, { label: 'Cách tính', get: x => LA[x.agg] + (x.field ? ' ' + x.field : '') }, { label: 'Tách theo', get: x => x.group_by.join(', ') }, { label: 'Trạng thái', get: x => x.enabled ? status('good', 'Đang bật') : status('none', 'Tạm dừng') }, { label: '', cls: 'fit', get: x => ed && h('div.row', btn(x.enabled ? 'Tạm dừng' : 'Bật', async () => { await patch(`${P(pid)}/log-metrics/${x.id}`, { ...x, enabled: !x.enabled }); body.reload(); }, { kind: 'sm' }), btn('', () => edit(x), { ic: 'edit', kind: 'quiet sm', title: 'Sửa' }), trash('Ngừng tạo metric này?', 'Số liệu đã có vẫn giữ theo thời hạn lưu metric.', async () => { await del(`${P(pid)}/log-metrics/${x.id}`); body.reload(); })) }], await get(P(pid) + '/log-metrics'), { empty: 'Biến log thành số liệu theo phút để vẽ biểu đồ và cảnh báo dài hạn, kể cả khi log gốc đã hết hạn lưu.', action: ed && btn('Tạo metric từ log', () => edit(), { kind: 'primary' }) }));
  return [head('Metric từ log', null, ed && btn('Tạo metric từ log', () => edit(), { ic: 'plus', kind: 'primary' })), page(body)];
}

// ---------- Báo cáo ----------

const FREQ = { daily: 'Hằng ngày', weekly: 'Thứ Hai hằng tuần', monthly: 'Ngày 1 hằng tháng' };
export function reports({ pid, role }) {
  const ed = can(role, 'editor'); let days = 7;
  const edit = x => formDialog(x ? 'Sửa lịch gửi' : 'Đặt lịch gửi báo cáo', [{ name: 'name', label: 'Tên', value: x?.name || 'Báo cáo vận hành', required: true }, { name: 'freq', label: 'Gửi vào 8 giờ sáng', type: 'select', options: Object.entries(FREQ), value: x?.freq || 'weekly' }, { name: 'emails', label: 'Người nhận', type: 'textarea', rows: 2, required: true, value: x?.emails.join(', ') || store.me.email, hint: 'Phân cách bằng dấu phẩy hoặc xuống dòng.' }],
    async v => { const b = { ...v, emails: list(v.emails), enabled: x?.enabled ?? true }; x ? await patch(`${P(pid)}/reports/${x.id}`, b) : await post(P(pid) + '/reports', b); sch.reload(); }, { submit: 'Lưu lịch' });
  const body = load(async () => {
    const r = await get(`${P(pid)}/report?days=${days}`), i = r.incidents, up = r.uptime.reduce((a, u) => [a[0] + u.uptime * u.runs, a[1] + u.runs], [0, 0]);
    return [h('div.stats', up[1] ? statu('Độ sẵn sàng', up[0] / up[1], 'percent') : stat('Độ sẵn sàng', '–'), stat('Sự cố', int(i.total), { note: `${i.critical} nghiêm trọng, ${i.open} còn mở` }), statu('Nhận xử lý trung bình', i.mtta_secs, 's'), statu('Khôi phục trung bình', i.mttr_secs, 's'), stat('Lần triển khai', int(r.deploys))),
      h('div.grid', card('Độ sẵn sàng từng bài kiểm tra', table([{ label: 'Bài kiểm tra', get: u => u.name }, { label: 'Uptime', num: true, get: u => fmt(u.uptime, 'percent') }, { label: 'Số lần', num: true, get: u => int(u.runs) }, { label: 'Trung bình', num: true, get: u => fmt(u.avg_ms, 'ms') }, { label: 'p95', num: true, get: u => fmt(u.p95_ms, 'ms') }], r.uptime, { empty: 'Chưa có bài kiểm tra.' }), { cls: 'w7 flush', right: h('a.btn.sm', { href: `/api/console${P(pid)}/report.csv?days=${days}`, download: '' }, 'Tải CSV theo ngày') }),
        card('Cảnh báo nhiều nhất', table([{ label: 'Luật', get: u => u.name }, { label: 'Số lần', num: true, get: u => int(u.n) }], r.top_rules, { empty: 'Không có sự cố trong kỳ.' }), { cls: 'w5 flush' }),
        card('Dịch vụ', table([{ label: 'Dịch vụ', get: s => s.service }, { label: 'Request', num: true, get: s => fmt(s.n) }, { label: 'Lỗi', num: true, get: s => fmt(s.n ? 100 * s.errors / s.n : 0, 'percent') }, { label: 'p95', num: true, get: s => fmt(s.p95, 'ms') }], r.services, { empty: 'Chưa có dữ liệu trace.' }), { cls: 'w7 flush' }),
        card('Log', table([{ label: 'Mức', get: l => LV[l.level] || l.level }, { label: 'Số log', num: true, get: l => fmt(l.n) }], r.logs, { empty: 'Không có log trong kỳ.' }), { cls: 'w5 flush' }))];
  }, 'stack');
  const sch = load(async () => table([{ label: 'Tên', get: x => h('span.strong', x.name) }, { label: 'Gửi', get: x => FREQ[x.freq] }, { label: 'Người nhận', get: x => x.emails.join(', ') }, { label: 'Lần tới', get: x => x.enabled ? time(x.next_at, false) : status('none', 'Tạm dừng') }, { label: 'Lần gần nhất', get: x => x.last_error ? h('span', { title: x.last_error }, status('critical', 'Gửi lỗi')) : agoEl(x.last_at) }, { label: '', cls: 'fit', get: x => ed && h('div.row', btn('Gửi ngay', async () => { await post(`${P(pid)}/reports/${x.id}/send`); toast('Đã gửi báo cáo'); }, { kind: 'sm' }), btn(x.enabled ? 'Tạm dừng' : 'Bật', async () => { await patch(`${P(pid)}/reports/${x.id}`, { ...x, enabled: !x.enabled }); sch.reload(); }, { kind: 'sm' }), btn('', () => edit(x), { ic: 'edit', kind: 'quiet sm', title: 'Sửa' }), trash('Xóa lịch gửi?', `"${x.name}" sẽ không được gửi nữa.`, async () => { await del(`${P(pid)}/reports/${x.id}`); sch.reload(); })) }], await get(P(pid) + '/reports'), { empty: 'Chưa có lịch gửi nào.' }));
  return [head('Báo cáo', null, seg([[1, '1 ngày'], [7, '7 ngày'], [30, '30 ngày'], [90, '90 ngày']], days, v => { days = v; body.reload(); }), btn('In', () => print(), { kind: '' })), body, card('Gửi qua email định kỳ', sch, { cls: 'flush', right: ed && btn('Đặt lịch', () => edit(), { ic: 'plus' }) })];
}

// ---------- Cấu hình dạng mã ----------

const CKIND = { mappings: 'Data mapping', pipelines: 'Pipeline', log_metrics: 'Metric từ log', dashboards: 'Dashboard', heartbeats: 'Heartbeat', views: 'Bộ lọc đã lưu', rules: 'Luật cảnh báo' };
export function configCard(pid, role) {
  const save = async () => { const u = URL.createObjectURL(new Blob([JSON.stringify(await get(P(pid) + '/config'), null, 2)], { type: 'application/json' })); h('a', { href: u, download: 'vmonitor.json' }).click(); setTimeout(() => URL.revokeObjectURL(u), 5000); };
  const load_ = () => {
    const ta = h('textarea.input.mono', { rows: 12, 'aria-label': 'Nội dung cấu hình', placeholder: '{"version": 1, "rules": []}' }), out = h('div'), file = h('input', { type: 'file', accept: '.json,application/json', 'aria-label': 'Chọn tệp cấu hình', onchange: async e => { ta.value = await e.target.files[0]?.text() || ''; run(true).catch(fail); } });
    const run = async dry => {
      let c; try { c = JSON.parse(ta.value); } catch { throw new Error('Nội dung không phải JSON hợp lệ.'); }
      const r = (await post(P(pid) + '/config', { dry_run: dry, config: c })).results, bad = r.filter(x => x.error).length;
      out.replaceChildren(notice(bad ? 'warning' : 'good', `${dry ? 'Kiểm tra' : 'Đã nhập'} ${r.length} mục, ${bad} lỗi.`), table([{ label: 'Loại', get: x => CKIND[x.kind] }, { label: 'Tên', get: x => x.name }, { label: dry ? 'Sẽ làm' : 'Đã làm', get: x => x.error ? status('critical', x.error) : status('good', x.action === 'create' ? 'Tạo mới' : 'Cập nhật') }], r, { empty: 'Tệp không có mục nào.' }));
    };
    dialog('Nhập cấu hình', h('div.stack', h('p.muted', 'Mục trùng tên được cập nhật, mục mới được tạo, không mục nào bị xóa. Kênh thông báo và bài kiểm tra phải có sẵn.'), file, ta, out), [btn('Kiểm tra', () => run(true)), btn('Nhập', () => run(false), { kind: 'primary' })], 'wide');
  };
  return card('Cấu hình dạng mã', h('div.row.wrap', h('p.grow', 'Xuất dashboard, luật cảnh báo, pipeline và thiết lập khác ra JSON để lưu vào Git hoặc sao chép sang dự án khác. Tệp không chứa khóa hay mật khẩu.'), btn('Xuất JSON', save, { ic: 'out' }), can(role, 'editor') && btn('Nhập JSON', load_)));
}

// ---------- Chia sẻ dashboard ----------

export function shareDialog(pid, id) {
  const U = `${P(pid)}/dashboards/${id}/shares`, box = h('div');
  const body = load(async () => table([{ label: 'Liên kết', get: s => h('code', s.prefix + '…') }, { label: 'Người tạo', get: s => s.created_by }, { label: 'Hết hạn', get: s => s.expires_at ? time(s.expires_at, false) : 'Không' }, { label: '', cls: 'fit', get: s => btn('Thu hồi', async () => { await del(`${U}/${s.id}`); body.reload(); }, { kind: 'sm danger' }) }], await get(U), { empty: 'Chưa có liên kết nào.' }));
  const sel = h('select.input', { 'aria-label': 'Hiệu lực', style: { width: 'auto' } }, [['7', '7 ngày'], ['30', '30 ngày'], ['365', '1 năm'], ['', 'Không hết hạn']].map(([v, l]) => h('option', { value: v }, l)));
  dialog('Chia sẻ dashboard', h('div.stack', h('p.muted', 'Ai có liên kết đều xem được số liệu mà không cần đăng nhập. Danh sách log không được chia sẻ.'), h('div.row', sel, btn('Tạo liên kết', async () => { const r = await post(U, { expires_at: sel.value ? new Date(Date.now() + sel.value * 864e5).toISOString() : null }); box.replaceChildren(h('div.row', h('input.input.mono', { readonly: true, value: r.url, 'aria-label': 'Liên kết chia sẻ', onfocus: e => e.target.select() }), copyBtn(r.url)), h('p.small.muted', 'Sao chép ngay, liên kết đầy đủ chỉ hiện một lần.')); body.reload(); }, { kind: 'primary' })), box, body), null, 'wide');
}
