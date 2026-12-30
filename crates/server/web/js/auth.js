// Đăng nhập, đặt mật khẩu và trang tài khoản.
import { h, store, get, post, patch, del, go, form, formDialog, card, head, table, btn, code, secret, confirm, toast, agoEl, status, time, load } from './core.js';
import { logo, home, refresh } from './main.js';

const box = (...c) => h('div.auth', h('div.card', h('div.brand', logo()), h('div.stack', c)));

export function login() {
  let creds;
  const next = async r => {
    if (r.mfa_required) return el.replaceChildren(box(h('h1', 'Xác thực hai lớp'), h('p.muted', 'Nhập mã 6 số trong ứng dụng xác thực.'), form([{ name: 'code', label: 'Mã xác thực', full: true, required: true, autocomplete: 'one-time-code' }], async v => next(await post('/auth/login', { ...creds, code: v.code.trim() })), { submit: 'Xác nhận' })));
    store.me = await get('/me');
    const to = store.after || home(); store.after = null; store.me = null;
    go(to);
  };
  const el = h('div', box(h('h1', 'Đăng nhập'),
    form([{ name: 'email', label: 'Email', type: 'email', full: true, required: true, autocomplete: 'username' }, { name: 'password', label: 'Mật khẩu', type: 'password', full: true, required: true, autocomplete: 'current-password' }],
      async v => { creds = v; await next(await post('/auth/login', v)); }, { submit: 'Đăng nhập' }),
    h('a.small', { href: '#/forgot' }, 'Quên mật khẩu?'), store.brand.support_email && h('p.small.muted', 'Hỗ trợ: ', h('a', { href: 'mailto:' + store.brand.support_email }, store.brand.support_email))));
  return el;
}
export function forgot() {
  const el = h('div', box(h('h1', 'Quên mật khẩu'), h('p.muted', 'Nhập email tài khoản để nhận liên kết đặt lại mật khẩu.'),
    form([{ name: 'email', label: 'Email', type: 'email', full: true, required: true }], async v => { const r = await post('/auth/forgot', v); el.replaceChildren(box(h('h1', 'Kiểm tra hộp thư'), h('p', r.message), h('a', { href: '#/login' }, 'Về trang đăng nhập'))); }, { submit: 'Gửi liên kết' }), h('a.small', { href: '#/login' }, 'Về trang đăng nhập')));
  return el;
}
export function setPassword({ token }) {
  return box(h('h1', 'Đặt mật khẩu'), form([{ name: 'password', label: 'Mật khẩu mới', type: 'password', full: true, required: true, hint: 'Ít nhất 10 ký tự.', autocomplete: 'new-password' }, { name: 'again', label: 'Nhập lại mật khẩu', type: 'password', full: true, required: true, autocomplete: 'new-password' }],
    async v => { if (v.password !== v.again) throw new Error('Hai mật khẩu không giống nhau.'); await post('/auth/set-password', { token, password: v.password }); toast('Đã đặt mật khẩu, mời đăng nhập'); go('/login'); }, { submit: 'Đặt mật khẩu' }));
}

const askPassword = (title, fn, submit) => formDialog(title, [{ name: 'password', label: 'Mật khẩu hiện tại', type: 'password', full: true, required: true, autocomplete: 'current-password' }], fn, { submit });

export function account() {
  const m = store.me;
  const enable = () => askPassword('Bật xác thực hai lớp', async v => {
    const r = await post('/me/totp', v);
    formDialog('Quét khóa vào ứng dụng xác thực', [{ type: 'custom', name: '_', label: 'Khóa bí mật', el: h('div.stack.tight', code(r.secret.replace(/(.{4})/g, '$1 ').trim(), true), h('a', { href: r.uri }, 'Mở bằng ứng dụng trên thiết bị này')), read: () => null, hint: 'Nhập khóa này vào Google Authenticator, Authy hoặc ứng dụng tương tự.' }, { name: 'code', label: 'Mã 6 số', required: true, full: true, autocomplete: 'one-time-code' }],
      async x => { await post('/me/totp/confirm', { code: x.code.trim() }); toast('Đã bật xác thực hai lớp'); store.me = null; refresh(); }, { submit: 'Xác nhận' });
  }, 'Tiếp tục');
  const tokens = load(async () => table([{ label: 'Tên', get: t => t.name }, { label: 'Token', get: t => h('code', t.prefix + '…') }, { label: 'Quyền', get: t => t.scope === 'read' ? 'Chỉ đọc' : 'Đọc và ghi' }, { label: 'Phạm vi', get: t => t.project || 'Mọi dự án' }, { label: 'Hết hạn', get: t => t.expires_at ? time(t.expires_at, false) : 'Không' }, { label: 'Dùng gần nhất', get: t => agoEl(t.last_used_at) },
    { label: '', cls: 'fit', get: t => btn('', async () => { if (await confirm('Thu hồi token?', `Ứng dụng đang dùng token "${t.name}" sẽ mất quyền truy cập ngay.`, 'Thu hồi')) { await del('/me/tokens/' + t.id); tokens.reload(); } }, { ic: 'trash', kind: 'quiet sm', title: 'Thu hồi' }) }], await get('/me/tokens'), { empty: 'Token cá nhân dùng để gọi API của vMonitor từ script hoặc CI.' }));
  const sessions = load(async () => table([{ label: 'Thiết bị', get: s => h('div', { style: { 'max-width': '520px' } }, h('div.trunc', { title: s.user_agent }, s.user_agent || 'Không rõ')) }, { label: 'IP', get: s => s.ip }, { label: 'Đăng nhập', get: s => agoEl(s.created_at) }, { label: '', get: s => s.current && h('span.tag', 'Phiên này') }], await get('/me/sessions')));
  return [head('Tài khoản và bảo mật', m.email),
    h('div.grid',
      card('Thông tin', form([{ name: 'name', label: 'Tên hiển thị', value: m.name, full: true, required: true }], async v => { await patch('/me', v); m.name = v.name; toast('Đã lưu'); }), { cls: 'w6' }),
      card('Đổi mật khẩu', form([{ name: 'current', label: 'Mật khẩu hiện tại', type: 'password', full: true, required: true, autocomplete: 'current-password' }, { name: 'password', label: 'Mật khẩu mới', type: 'password', full: true, required: true, hint: 'Ít nhất 10 ký tự. Các phiên khác sẽ bị đăng xuất.', autocomplete: 'new-password' }], async v => { await post('/me/password', v); toast('Đã đổi mật khẩu'); sessions.reload(); }, { submit: 'Đổi mật khẩu' }), { cls: 'w6' })),
    card('Xác thực hai lớp', h('div.row.wrap', m.totp_enabled ? status('good', 'Đang bật') : status('none', 'Chưa bật'), h('span.muted.grow', 'Yêu cầu thêm mã từ điện thoại khi đăng nhập.'), m.totp_enabled ? btn('Tắt', () => askPassword('Tắt xác thực hai lớp', async v => { await del('/me/totp', v); toast('Đã tắt xác thực hai lớp'); store.me = null; refresh(); }, 'Tắt')) : btn('Bật xác thực hai lớp', enable, { kind: 'primary' }))),
    card('Token cá nhân', tokens, { cls: 'flush', right: [h('a.btn.quiet', { href: '#/api' }, 'Tài liệu REST API'), btn('Tạo token', () => formDialog('Tạo token cá nhân', [{ name: 'name', label: 'Tên', required: true, placeholder: 'Terraform' }, { name: 'scope', label: 'Quyền', type: 'select', options: [['read', 'Chỉ đọc'], ['write', 'Đọc và ghi']] }, { name: 'project_id', label: 'Phạm vi', type: 'select', options: [['', 'Mọi dự án của bạn'], ...m.projects.map(p => [p.id, p.name])] }, { name: 'days', label: 'Hiệu lực', type: 'select', options: [['30', '30 ngày'], ['90', '90 ngày'], ['365', '1 năm'], ['', 'Không hết hạn']] }],
      async v => { const r = await post('/me/tokens', { name: v.name, scope: v.scope, project_id: v.project_id || null, expires_at: v.days ? new Date(Date.now() + v.days * 864e5).toISOString() : null }); tokens.reload(); secret('Token đã tạo', 'Sao chép ngay, token này chỉ hiện một lần.', r.token); }, { submit: 'Tạo token' }), { ic: 'plus' })] }),
    card('Phiên đăng nhập', sessions, { cls: 'flush', right: btn('Đăng xuất các phiên khác', async () => { const r = await del('/me/sessions'); toast(`Đã đăng xuất ${r.revoked} phiên`); sessions.reload(); }) })];
}
