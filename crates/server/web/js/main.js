// Định tuyến và khung giao diện.
import { h, icon, store, get, post, go, btn, empty, fail, add, load, ROLE, ApiError } from './core.js';
import * as auth from './auth.js';
import * as mon from './monitor.js';
import * as logs from './logs.js';
import * as syn from './synthetic.js';
import * as apm from './apm.js';
import * as alerts from './alerts.js';
import * as org from './org.js';
import * as ops from './ops.js';
import * as open from './public.js';
import * as admin from './admin.js';

const app = document.getElementById('app');

const PUBLIC = [['/login', auth.login], ['/forgot', auth.forgot], ['/set-password/:token', auth.setPassword], ['/share/:token', open.share], ['/api', open.apiDocs]];
const ROUTES = [
  ['/p/:pid/overview', mon.overview], ['/p/:pid/hosts', mon.hosts], ['/p/:pid/hosts/:name', mon.host], ['/p/:pid/metrics', mon.explorer], ['/p/:pid/dashboards', mon.dashboards], ['/p/:pid/dashboards/:id', mon.dashboard],
  ['/p/:pid/logs', logs.search], ['/p/:pid/patterns', logs.patterns], ['/p/:pid/pipelines', logs.pipelines], ['/p/:pid/archive', logs.archive], ['/p/:pid/mappings', logs.mappings],
  ['/p/:pid/checks', syn.checks], ['/p/:pid/checks/:id', syn.check], ['/p/:pid/slos', syn.slos],
  ['/p/:pid/services', apm.services], ['/p/:pid/services/:name', apm.service], ['/p/:pid/map', apm.map], ['/p/:pid/traces', apm.traces], ['/p/:pid/traces/:id', apm.trace], ['/p/:pid/errors', apm.errors], ['/p/:pid/errors/:fp', apm.error], ['/p/:pid/rum', apm.rum],
  ['/p/:pid/alerts/incidents', alerts.incidents], ['/p/:pid/alerts/incidents/:id', alerts.incident], ['/p/:pid/alerts/rules', alerts.rules], ['/p/:pid/alerts/channels', alerts.channels], ['/p/:pid/alerts/silences', alerts.silences],
  ['/p/:pid/heartbeats', ops.heartbeats], ['/p/:pid/heartbeats/:id', ops.heartbeat], ['/p/:pid/alerts/oncall', ops.oncall], ['/p/:pid/status-pages', ops.statusPages], ['/p/:pid/status-pages/:id', ops.statusPage], ['/p/:pid/events', ops.events], ['/p/:pid/log-metrics', ops.logMetrics], ['/p/:pid/reports', ops.reports],
  ['/p/:pid/connect', org.connect], ['/p/:pid/settings', org.projectSettings],
  ['/o/:oid/projects', org.projects], ['/o/:oid/members', org.members], ['/o/:oid/groups', org.groups], ['/o/:oid/plan', org.plan], ['/o/:oid/invoices', org.invoices], ['/o/:oid/invoices/:id', org.invoice], ['/o/:oid/locations', org.locations], ['/o/:oid/audit', org.audit], ['/o/:oid/profile', org.profile],
  ['/r/:oid/overview', org.reseller], ['/r/:oid/clients', org.clients], ['/r/:oid/prices', org.prices], ['/r/:oid/invoices', org.invoices], ['/r/:oid/invoices/:id', org.invoice], ['/r/:oid/members', org.members], ['/r/:oid/brand', org.brand], ['/r/:oid/audit', org.audit], ['/r/:oid/profile', org.profile],
  ['/admin/overview', admin.overview], ['/admin/orgs', admin.orgs], ['/admin/pending', admin.pending], ['/admin/plans', admin.plans], ['/admin/invoices', admin.invoices], ['/admin/locations', admin.locations], ['/admin/users', admin.users], ['/admin/members', admin.staff], ['/admin/settings', admin.settings], ['/admin/audit', admin.audit],
  ['/account', auth.account],
];
const NAV = {
  p: [['overview', 'Tổng quan', 'home'], ['alerts/incidents', 'Sự cố', 'bell'],
    'Hạ tầng', ['hosts', 'Máy chủ', 'server'], ['metrics', 'Metric', 'chart'], ['dashboards', 'Dashboard', 'board'], ['events', 'Mốc sự kiện', 'pin'],
    'Log', ['logs', 'Tìm kiếm log', 'log'], ['patterns', 'Mẫu log', 'board'], ['pipelines', 'Pipeline', 'flow'], ['log-metrics', 'Metric từ log', 'chart'], ['archive', 'Lưu trữ vStorage', 'box'],
    'Synthetic', ['checks', 'Bài kiểm tra', 'globe'], ['heartbeats', 'Heartbeat', 'refresh'], ['slos', 'SLO/SLA', 'target'], ['status-pages', 'Trang trạng thái', 'check'], ['reports', 'Báo cáo', 'bill'],
    'vAPM', ['services', 'Dịch vụ', 'store'], ['map', 'Bản đồ dịch vụ', 'flow'], ['traces', 'Trace', 'trace'], ['errors', 'Lỗi', 'bug'], ['rum', 'Trải nghiệm người dùng', 'user'],
    'Cảnh báo', ['alerts/rules', 'Luật cảnh báo', 'shield'], ['alerts/channels', 'Kênh thông báo', 'bell'], ['alerts/oncall', 'Trực và leo thang', 'users'], ['alerts/silences', 'Tạm tắt cảnh báo', 'moon'],
    'Thiết lập', ['connect', 'Kết nối dữ liệu', 'key'], ['mappings', 'Data mapping', 'link'], ['settings', 'Dự án', 'gear']],
  o: [['projects', 'Dự án', 'board'], ['plan', 'Gói và lượng dùng', 'box'], ['invoices', 'Hóa đơn', 'bill'], 'Phân quyền', ['members', 'Thành viên', 'users'], ['groups', 'Nhóm quyền', 'shield'], 'Thiết lập', ['locations', 'Vị trí giám sát riêng', 'pin'], ['profile', 'Thông tin tổ chức', 'gear'], ['audit', 'Nhật ký hoạt động', 'log']],
  r: [['overview', 'Tổng quan', 'home'], ['clients', 'Khách hàng', 'users'], ['prices', 'Bảng giá', 'store'], ['invoices', 'Hóa đơn', 'bill'], 'Thiết lập', ['members', 'Thành viên', 'users'], ['brand', 'Thương hiệu', 'edit'], ['profile', 'Thông tin đại lý', 'gear'], ['audit', 'Nhật ký hoạt động', 'log']],
  admin: [['overview', 'Tổng quan', 'home'], 'Kinh doanh', ['orgs', 'Khách hàng và đại lý', 'users'], ['pending', 'Yêu cầu chờ duyệt', 'check'], ['plans', 'Gói dịch vụ', 'store'], ['invoices', 'Hóa đơn', 'bill'], 'Vận hành', ['locations', 'Vị trí giám sát', 'pin'], ['users', 'Người dùng', 'user'], ['members', 'Quản trị viên', 'shield'], ['settings', 'Cấu hình', 'gear'], ['audit', 'Nhật ký', 'log']],
};

function match(list, path) {
  for (const [p, fn] of list) {
    const re = new RegExp('^' + p.replace(/:(\w+)/g, '(?<$1>[^/]+)') + '$'), m = path.match(re);
    if (m) return { fn, params: Object.fromEntries(Object.entries(m.groups || {}).map(([k, v]) => [k, decodeURIComponent(v)])) };
  }
}
export function home() {
  const m = store.me, r = m.orgs.find(o => o.kind === 'reseller' && o.role !== 'member');
  if (m.platform_role && m.platform_role !== 'member') return '/admin/overview';
  if (r) return `/r/${r.id}/overview`;
  const last = localStorage.getItem('project'), p = m.projects.find(p => p.id === last) || m.projects[0];
  if (p) return `/p/${p.id}/overview`;
  return m.orgs[0] ? `/o/${m.orgs[0].id}/projects` : '/account';
}

function applyBrand(b) {
  store.brand = b || {};
  const st = document.documentElement.style;
  if (/^#[0-9a-f]{6}$/i.test(b?.color || '')) {
    const c = [1, 3, 5].map(i => parseInt(b.color.slice(i, i + 2), 16) / 255).map(v => v <= .04045 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4), lum = .2126 * c[0] + .7152 * c[1] + .0722 * c[2];
    st.setProperty('--accent', b.color); st.setProperty('--accent-ink', lum > .3 ? '#191919' : '#fff');
    // Màu chữ được kéo về phía mực của giao diện để luôn đủ tương phản.
    st.setProperty('--accent-text', `color-mix(in oklab, ${b.color} 62%, var(--ink))`);
  }
  document.title = b?.name || 'vMonitor Platform';
}
export const logo = () => store.brand.logo_url ? h('img', { src: store.brand.logo_url, alt: store.brand.name || 'Logo' }) : [h('img', { src: '/favicon.svg', alt: '', width: 28, height: 28 }), store.brand.name || 'vMonitor'];

function theme(t) { if (t) localStorage.setItem('theme', t); document.documentElement.dataset.theme = localStorage.getItem('theme') || (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light'); }
theme();

function popup(label, items) {
  const el = h('div.pop'), close = e => { if (!e || !el.contains(e.target) || e.type === 'hashchange') { m?.remove(); m = null; b.setAttribute('aria-expanded', 'false'); removeEventListener('click', close, true); } };
  let m = null;
  const b = h('button.btn.quiet', { 'aria-haspopup': 'true', 'aria-expanded': 'false', onclick: () => { if (m) return close(); m = h('div.menu', items()); el.append(m); b.setAttribute('aria-expanded', 'true'); m.addEventListener('click', () => setTimeout(close)); addEventListener('click', close, true); } }, label);
  el.addEventListener('keydown', e => { if (e.key === 'Escape') { close(); b.focus(); } });
  el.append(b);
  return el;
}
function workspaces() {
  const m = store.me, out = [];
  if (m.platform_role && m.platform_role !== 'member') out.push(h('a', { href: '#/admin/overview' }, icon('shield'), 'Quản trị nền tảng'));
  for (const o of m.orgs.filter(o => o.kind === 'reseller' && o.role !== 'member')) out.push(h('a', { href: `#/r/${o.id}/overview` }, icon('store'), o.name));
  if (m.projects.length) { if (out.length) out.push(h('hr')); out.push(...m.projects.slice(0, 30).map(p => h('a', { href: `#/p/${p.id}/overview` }, icon('chart'), h('span', p.name, h('div.small.muted', p.org_name))))); }
  const mine = m.orgs.filter(o => o.kind === 'client' && o.role !== 'member');
  if (mine.length) out.push(h('hr'), ...mine.map(o => h('a', { href: `#/o/${o.id}/projects` }, icon('users'), 'Tổ chức ' + o.name)));
  return out;
}

let token = 0;
let timers = [];
/** Lặp lại một việc cho đến khi rời trang. */
export const every = (ms, f) => timers.push(setInterval(() => { if (!document.hidden) f(); }, ms));

async function render() {
  const my = ++token, [path, qs] = location.hash.slice(1).split('?'), query = Object.fromEntries(new URLSearchParams(qs));
  timers.forEach(clearInterval); timers = [];
  document.querySelectorAll('dialog').forEach(d => d.close());
  const pub = match(PUBLIC, path);
  if (pub) return app.replaceChildren(pub.fn({ ...pub.params, query }));
  if (!store.me) {
    try { store.me = await get('/me'); applyBrand(store.me.brand?.color || store.me.brand?.name ? store.me.brand : store.brand); }
    catch (e) { if (e.status === 401) { store.after = path && path !== '/' ? path : null; return go('/login'); } return app.replaceChildren(empty(e.message, btn('Thử lại', render))); }
  }
  if (my !== token) return;
  const r = match(ROUTES, path);
  if (!path || path === '/') return go(home());
  if (!r) return app.replaceChildren(h('div.auth', empty('Không tìm thấy trang này.', btn('Về trang chính', () => go(home()), { kind: 'primary' }))));
  const [, scope, id] = path.split('/'), sub = path.split('/').slice(scope === 'admin' ? 2 : 3).join('/');
  try {
    if (scope === 'p' && store.project?.id !== id) { store.project = await get(`/projects/${id}/settings`); localStorage.setItem('project', id); }
    if ((scope === 'o' || scope === 'r') && store.org?.id !== id) store.org = await get(`/orgs/${id}`);
  } catch (e) { if (my === token) { app.replaceChildren(h('div.auth', empty(e.status === 404 ? 'Không tìm thấy, hoặc bạn chưa được cấp quyền.' : e.message, btn('Về trang chính', () => { localStorage.removeItem('project'); go(home()); }, { kind: 'primary' })))); } return; }
  if (my !== token) return;
  const base = scope === 'admin' ? '/admin' : `/${scope}/${id}`, ctx = scope === 'p' ? store.project : scope === 'admin' ? null : store.org;
  const side = h('nav.side', { 'aria-label': 'Điều hướng' }, h('a.brand', { href: '#' + home() }, logo()),
    scope === 'account' ? workspaces().map(a => { if (a.tagName === 'A') a.className = 'nav'; return a; }) : NAV[scope].map(n => typeof n === 'string' ? h('div.navgroup', n) : h('a.nav', { href: `#${base}/${n[0]}`, class: sub === n[0] || sub.startsWith(n[0] + '/') ? 'on' : '', 'data-nav': n[0], 'aria-current': sub === n[0] ? 'page' : null }, icon(n[2]), n[1])));
  const where = scope === 'p' ? [ctx.name, ctx.org_name] : scope === 'admin' ? ['Quản trị nền tảng'] : ctx ? [ctx.name, ctx.kind === 'reseller' ? 'Đại lý' : 'Tổ chức'] : ['Tài khoản'];
  const top = h('header.topbar', h('button.btn.quiet.icon.burger', { 'aria-label': 'Mở menu', onclick: () => side.classList.toggle('open') }, icon('menu')),
    popup([h('span.trunc', where[0]), where[1] && h('span.muted.hide-sm', where[1]), icon('down')], workspaces), h('div.grow'),
    ctx?.support && scope !== 'p' && h('span.tag.hide-sm', 'Đang hỗ trợ khách hàng'),
    scope === 'p' && h('a.btn.quiet.hide-sm', { href: `#/o/${ctx.org_id}/projects` }, icon('users'), 'Tổ chức'),
    btn('', () => theme(document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark'), { ic: 'moon', kind: 'quiet', title: 'Đổi nền sáng/tối' }),
    popup([icon('user'), h('span.hide-sm.trunc', store.me.name || store.me.email)], () => [h('a', { href: '#/account' }, icon('gear'), 'Tài khoản và bảo mật'), h('a', { href: '#/api' }, icon('link'), 'REST API'), h('button', { onclick: () => post('/auth/logout').then(() => { store.me = store.project = store.org = null; store.after = null; go('/login'); }).catch(fail) }, icon('out'), 'Đăng xuất')]));
  const page = h('main.page');
  const main = h('div.main', { onclick: e => { if (!e.target.closest('.burger')) side.classList.remove('open'); } }, top,
    ctx && (ctx.status === 'suspended' || ctx.org_status === 'suspended') && h('div', { style: { padding: '12px 24px 0' } }, h('div.notice', 'Tổ chức đang tạm ngưng: dữ liệu mới không được tiếp nhận. Liên hệ đơn vị cung cấp để mở lại.')), page);
  app.replaceChildren(h('div.shell', side, main));
  scrollTo(0, 0);
  if (scope === 'p') { const bell = () => get(`/projects/${id}/incidents?status=active`).then(l => { const a = side.querySelector('[data-nav="alerts/incidents"]'); a.querySelector('.badge')?.remove(); if (l.length) a.append(h('span.badge', { 'aria-label': `${l.length} sự cố đang mở` }, l.length > 99 ? '99+' : l.length)); }).catch(() => {}); bell(); every(30000, bell); }
  if (scope === 'admin') get('/admin/pending').then(l => l.length && side.querySelector('[data-nav=pending]').append(h('span.badge', l.length))).catch(() => {});
  try { add(page, await r.fn({ ...r.params, id: r.params.id, scope, base, query, role: ctx?.role || store.me.platform_role })); }
  catch (e) { if (!(e instanceof ApiError)) console.error(e); page.replaceChildren(empty(e.message, btn('Thử lại', render))); }
}
export const refresh = () => render();

addEventListener('hashchange', render);
get('/branding').then(applyBrand).catch(() => {}).finally(render);
