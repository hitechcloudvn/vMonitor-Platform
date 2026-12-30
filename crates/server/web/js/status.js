// Trang trạng thái công khai. Tách khỏi console để tải nhanh và không cần đăng nhập.
import { h, status, time, fmt } from './core.js';

const slug = location.pathname.split('/')[2], root = document.getElementById('status');
document.documentElement.dataset.theme = matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
const ALL = { up: ['good', 'Mọi dịch vụ đang hoạt động'], degraded: ['warning', 'Một phần dịch vụ đang gián đoạn'], down: ['critical', 'Dịch vụ đang gián đoạn nghiêm trọng'], maintenance: ['none', 'Đang bảo trì theo kế hoạch'] };
const ONE = { up: ['good', 'Hoạt động'], degraded: ['warning', 'Gián đoạn một phần'], down: ['critical', 'Ngừng hoạt động'], unknown: ['none', 'Chưa có dữ liệu'] };
const PS = { investigating: 'Đang kiểm tra', identified: 'Đã rõ nguyên nhân', monitoring: 'Đang theo dõi', resolved: 'Đã khắc phục', scheduled: 'Đã lên lịch', in_progress: 'Đang bảo trì', completed: 'Đã hoàn thành' };
const DAY = 86400, VN = 7 * 3600;

function history(days) {
  const today = Math.floor((Date.now() / 1000 + VN) / DAY) * DAY - VN, m = new Map(days.map(d => [d[0], d])), n = days.reduce((a, d) => a + d[1], 0), ok = days.reduce((a, d) => a + d[2], 0);
  const bars = Array.from({ length: 90 }, (_, i) => { const t = today - (89 - i) * DAY, d = m.get(t), r = d && d[2] / d[1], day = time(t * 1000).slice(0, 10); return h('i', { class: !d ? 'none' : r >= .999 ? '' : r >= .95 ? 'part' : 'bad', title: d ? `${day}: ${fmt(100 * r, 'percent')}` : `${day}: chưa có dữ liệu` }); });
  return [h('div.bars', { role: 'img', 'aria-label': n ? `Sẵn sàng ${fmt(100 * ok / n, 'percent')} trong 90 ngày` : 'Chưa có dữ liệu' }, bars), h('div.leg', h('span', '90 ngày trước'), n > 0 && h('span', `${fmt(100 * ok / n, 'percent')} thành công`), h('span', 'Hôm nay'))];
}
const post = p => h('div.post', h('div.row.wrap', h('h3.grow', p.title), status(!p.active && p.status !== 'scheduled' ? 'good' : p.status === 'scheduled' ? 'none' : p.impact === 'major' ? 'critical' : 'warning', PS[p.status])), p.kind === 'maintenance' && h('p.muted', `${time(p.starts_at, false)} đến ${time(p.ends_at, false)}`),
  [...p.updates].reverse().map(u => h('div.up', h('div.small.muted', `${PS[u.status]}, ${time(u.at, false)}`), u.message)));
const box = (title, list) => list.length > 0 && h('section.stack.tight', title && h('h2', title), h('div.card', list));

async function draw() {
  try {
    const r = await fetch('/api/public/status/' + encodeURIComponent(slug));
    if (r.status === 404) return root.replaceChildren(h('h1', 'Không tìm thấy trang trạng thái'), h('p.muted', 'Trang chưa được công bố hoặc địa chỉ không đúng.'));
    if (!r.ok) throw new Error();
    const d = await r.json(), g = new Map(), open = d.posts.filter(p => p.active || p.status === 'scheduled'), past = d.posts.filter(p => !open.includes(p));
    document.title = d.title;
    for (const c of d.components) (g.get(c.group) || g.set(c.group, []).get(c.group)).push(h('div.comp', h('div.row', h('span.strong.grow', c.name), status(...ONE[c.status])), c.days && history(c.days)));
    root.replaceChildren(...[h('header.top', d.brand?.logo_url && h('img', { src: d.brand.logo_url, alt: d.brand.name || '' }), h('div', h('h1', d.title), d.description && h('p.muted', d.description))), h('div.now', { role: 'status' }, status(...ALL[d.overall])),
      box('Đang diễn ra và sắp tới', open.map(post)), ...[...g].map(([k, l]) => box(k, l)), box('Đã xử lý trong 30 ngày', past.map(post)),
      h('footer', h('span.grow', `Cập nhật ${time(d.updated_at)}`), h('a', { href: `/api/public/status/${slug}/feed.xml` }, 'Theo dõi bằng Atom'))].filter(Boolean));
  } catch { if (!root.firstChild) root.replaceChildren(h('h1', 'Chưa tải được trạng thái'), h('p.muted', 'Trang sẽ tự thử lại sau 30 giây.')); }
}
draw(); setInterval(() => { if (!document.hidden) draw(); }, 30000);
