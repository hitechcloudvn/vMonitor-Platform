// Biểu đồ SVG: đường, cột chồng theo thời gian, thanh xếp hạng, sparkline.
import { h, s, fmt, parts, time, dialog, table, btn } from './core.js';

export const color = i => `var(--s${i + 1})`;
export const LEVELS = ['trace', 'debug', 'info', 'warn', 'error', 'fatal'];
export const LCOL = { trace: 'var(--quiet)', debug: 'var(--quiet)', info: 'var(--s1)', warn: 'var(--warning)', error: 'var(--critical)', fatal: '#7d1416' };

function ticks(max, bytes) {
  if (!(max > 0)) return [0, 1];
  const unit = bytes ? Math.pow(1024, Math.floor(Math.log(max) / Math.log(1024))) : 1;
  const m = max / unit, p = Math.pow(10, Math.floor(Math.log10(m / 4))), step = [1, 2, 2.5, 5, 10].map(x => x * p).find(x => m / x <= 4.5) * unit;
  const out = []; for (let v = 0; v < max + step * .999; v += step) out.push(v);
  return out;
}
function tlabels(from, to, n) {
  const span = to - from, steps = [1, 2, 5, 10, 15, 30, 60, 120, 180, 360, 720, 1440, 2880, 10080].map(m => m * 6e4);
  const st = steps.find(x => span / x <= n) || 14 * 864e5, off = new Date(from).getTimezoneOffset() * 6e4, out = [];
  for (let t = Math.ceil((from - off) / st) * st + off; t <= to; t += st) { const d = new Date(t), hm = String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0'), dm = d.getDate() + '/' + (d.getMonth() + 1); out.push([t, st >= 864e5 || (span > 864e5 && hm === '00:00') ? dm : hm]); }
  return out;
}

/** Vẽ lại khi đổi kích thước; draw(width) trả về node. */
function responsive(el, draw) {
  let w = 0;
  new ResizeObserver(([e]) => { const n = Math.round(e.contentRect.width); if (n > 40 && n !== w) { w = n; draw(n); } }).observe(el);
  return el;
}
const legend = items => items.length > 1 && h('div.legend', items.map(([n, c, sq]) => h('span', h('i.key', { class: sq ? 'sq' : '', style: { background: c } }), h('span.trunc', { title: n, style: { 'max-width': '260px' } }, n))));

function frame(w, H, { from, to, max, unit, thr }) {
  const L = 54, R = 12, T = 8, B = 22, tk = ticks(Math.max(max, thr ?? 0) * 1.04, /^bytes|^by/i.test(unit || '')), top = tk[tk.length - 1];
  const x = t => L + (t - from) / (to - from) * (w - L - R), y = v => T + (1 - v / top) * (H - T - B);
  const g = s('svg', { viewBox: `0 0 ${w} ${H}`, height: H, role: 'img' },
    tk.map(v => [s('line', { class: v ? 'gl' : 'ax', x1: L, x2: w - R, y1: y(v), y2: y(v) }), s('text', { x: L - 8, y: y(v) + 4, 'text-anchor': 'end' }, fmt(v, unit))]),
    tlabels(from, to, Math.max(2, Math.floor((w - L) / 80))).map(([t, l]) => s('text', { x: x(t), y: H - 5, 'text-anchor': 'middle' }, l)));
  return { g, x, y, L, R, T, B, top };
}
function hover(root, g, box, { w, H, from, to }, at) {
  const line = s('line', { class: 'cross', y1: box.T, y2: H - box.B, visibility: 'hidden' }), dots = s('g'), tip = h('div.tip', { hidden: true });
  g.append(line, dots); root.append(tip);
  const move = px => {
    const t = from + (px - box.L) / (w - box.L - box.R) * (to - from), r = at(Math.max(from, Math.min(to, t)));
    if (!r) return hide();
    const X = box.x(r.t); line.setAttribute('x1', X); line.setAttribute('x2', X); line.setAttribute('visibility', 'visible');
    dots.replaceChildren(...(r.dots || []).map(([v, c]) => s('circle', { cx: X, cy: box.y(v), r: 4, fill: c, stroke: 'var(--surface)', 'stroke-width': 2 })));
    tip.hidden = false; tip.replaceChildren(h('div.t', time(r.t)), ...r.lines.map(([n, c, v, sq]) => h('div.l', h('i.key', { class: sq ? 'sq' : '', style: { background: c } }), h('span.trunc', n), h('b', v))));
    const tw = tip.offsetWidth; tip.style.left = (X + 14 + tw > w ? Math.max(0, X - tw - 14) : X + 14) + 'px'; tip.style.top = '6px';
  };
  const hide = () => { tip.hidden = true; line.setAttribute('visibility', 'hidden'); dots.replaceChildren(); };
  const hit = s('rect', { x: box.L, y: 0, width: Math.max(1, w - box.L - box.R), height: H - box.B, fill: 'transparent', tabindex: 0, 'aria-label': 'Dùng phím mũi tên để xem từng thời điểm' });
  let kx = w - box.R;
  hit.addEventListener('pointermove', e => { const b = g.getBoundingClientRect(); move((e.clientX - b.left) * w / b.width); });
  hit.addEventListener('pointerleave', hide); hit.addEventListener('blur', hide);
  hit.addEventListener('keydown', e => { if (e.key === 'ArrowLeft' || e.key === 'ArrowRight') { e.preventDefault(); kx = Math.max(box.L, Math.min(w - box.R, kx + (e.key === 'ArrowLeft' ? -8 : 8))); move(kx); } });
  g.append(hit);
}

/** series: [{name, points:[[ms, v]], color?}], tối đa 8 chuỗi. */
export function lineChart(series, { unit = '', from, to, height = 210, threshold, step = 60, label, marks = [] } = {}) {
  series = series.slice(0, 8);
  const all = series.flatMap(x => x.points), root = h('div'), plot = h('div.chart');
  if (!all.length) return h('div.empty', { style: { height: height + 'px', 'justify-content': 'center' } }, 'Không có dữ liệu trong khoảng này.');
  from ??= Math.min(...all.map(p => p[0])); to ??= Math.max(...all.map(p => p[0])); if (to <= from) from = to - 60000;
  const max = all.reduce((m, p) => Math.max(m, p[1]), 0), col = i => series[i].color || color(i), gap = Math.max(step * 1000 * 3.5, 180000);
  responsive(plot, w => {
    const b = frame(w, height, { from, to, max, unit, thr: threshold });
    b.g.setAttribute('aria-label', label || series.map(x => x.name).join(', '));
    series.forEach((x, i) => {
      let d = '', prev = null;
      for (const [t, v] of x.points) { d += (prev == null || t - prev > gap ? 'M' : 'L') + b.x(t).toFixed(1) + ' ' + b.y(Math.max(0, v)).toFixed(1); prev = t; }
      if (series.length === 1 && x.points.length > 1) b.g.append(s('path', { d: d + `L${b.x(prev)} ${b.y(0)}L${b.x(x.points[0][0])} ${b.y(0)}Z`, fill: col(i), opacity: d.lastIndexOf('M') === 0 ? .1 : 0 }));
      b.g.append(s('path', { d, fill: 'none', stroke: col(i), 'stroke-width': 2, 'stroke-linejoin': 'round', 'stroke-linecap': 'round' }));
      if (x.points.length === 1) b.g.append(s('circle', { cx: b.x(x.points[0][0]), cy: b.y(x.points[0][1]), r: 4, fill: col(i) }));
    });
    if (threshold != null) b.g.append(s('line', { class: 'thr', x1: b.L, x2: w - b.R, y1: b.y(threshold), y2: b.y(threshold) }), s('text', { x: w - b.R, y: b.y(threshold) - 5, 'text-anchor': 'end' }, 'Ngưỡng ' + fmt(threshold, unit)));
    const mk = marks.filter(m => m.t >= from && m.t <= to);
    mk.forEach(m => b.g.append(s('line', { class: 'mk', x1: b.x(m.t), x2: b.x(m.t), y1: b.T, y2: height - b.B }), s('path', { class: 'mkh', d: `M${b.x(m.t) - 5} ${b.T - 6}h10l-5 7z` })));
    plot.replaceChildren(b.g);
    const near = (pts, t) => { let lo = 0, hi = pts.length - 1; while (lo < hi) { const m = lo + hi >> 1; pts[m][0] < t ? lo = m + 1 : hi = m; } const a = pts[lo], c = pts[lo - 1]; return c && Math.abs(c[0] - t) < Math.abs(a[0] - t) ? c : a; };
    hover(plot, b.g, b, { w, H: height, from, to }, t => {
      const ps = series.map(x => x.points.length ? near(x.points, t) : null), T = ps.filter(Boolean).reduce((a, p) => a == null || Math.abs(p[0] - t) < Math.abs(a - t) ? p[0] : a, null);
      const on = ps.map((p, i) => [p, i]).filter(([p]) => p && Math.abs(p[0] - T) < gap / 2);
      return { t: T, dots: on.map(([p, i]) => [Math.max(0, p[1]), col(i)]), lines: [...on.sort((a, c) => c[0][1] - a[0][1]).map(([p, i]) => [series[i].name, col(i), fmt(p[1], unit)]), ...mk.filter(m => Math.abs(b.x(m.t) - b.x(t)) < 9).slice(0, 4).map(m => [m.name, 'var(--ink-2)', time(m.t, false).slice(11), true])] };
    });
  });
  root.append(plot, ...[legend(series.map((x, i) => [x.name, col(i)]))].filter(Boolean));
  root.table = () => dataTable(series.map(x => x.name), series.map(x => new Map(x.points)), unit);
  return root;
}

/** Cột chồng: rows [{t: giây, key: n}], keys theo thứ tự cố định. */
export function barChart(rows, keys, { step, from, to, height = 150, names = {}, colors = {}, unit = '', onpick } = {}) {
  keys = keys.filter(k => rows.some(r => r[k]));
  const root = h('div'), plot = h('div.chart'), col = k => colors[k] || color(keys.indexOf(k));
  if (!rows.length || !keys.length) return h('div.empty', { style: { height: height + 'px', 'justify-content': 'center' } }, 'Không có dữ liệu trong khoảng này.');
  const sum = r => keys.reduce((a, k) => a + (r[k] || 0), 0), max = Math.max(...rows.map(sum));
  responsive(plot, w => {
    const b = frame(w, height, { from, to, max, unit }), bw = Math.min(24, Math.max(1.5, (b.x(from + step * 1000) - b.x(from)) - 2));
    for (const r of rows) {
      const cx = b.x(r.t * 1000 + step * 500), x0 = Math.max(b.L, cx - bw / 2), act = keys.filter(k => r[k]);
      if (cx < b.L || cx > w - b.R + bw) continue;
      let base = 0;
      act.forEach((k, i) => {
        const y1 = b.y(base), y0 = b.y(base += r[k]), hgt = Math.max(1, y1 - y0 - (i ? 2 : 0)), rr = i === act.length - 1 ? Math.min(4, bw / 2, hgt) : 0;
        const Y = y1 - (i ? 2 : 0);
        b.g.append(s('path', { fill: col(k), d: `M${x0} ${Y}V${Y - hgt + rr}q0 ${-rr} ${rr} ${-rr}h${bw - 2 * rr}q${rr} 0 ${rr} ${rr}V${Y}Z` }));
      });
    }
    plot.replaceChildren(b.g);
    const at = t => rows.reduce((a, r) => !a || Math.abs(r.t * 1000 + step * 500 - t) < Math.abs(a.t * 1000 + step * 500 - t) ? r : a, null);
    hover(plot, b.g, b, { w, H: height, from, to }, t => { const r = at(t); return r && { t: r.t * 1000, lines: [...keys].reverse().filter(k => r[k]).map(k => [names[k] || k, col(k), fmt(r[k], unit), true]) }; });
    if (onpick) { const hit = b.g.lastChild; hit.style.cursor = 'pointer'; hit.addEventListener('click', e => { const q = b.g.getBoundingClientRect(), t = from + ((e.clientX - q.left) * w / q.width - b.L) / (w - b.L - b.R) * (to - from), r = at(t); if (r) onpick(r.t * 1000, (r.t + step) * 1000); }); }
  });
  root.append(plot, ...[legend(keys.map(k => [names[k] || k, col(k), true]))].filter(Boolean));
  root.table = () => dataTable(keys.map(k => names[k] || k), keys.map(k => new Map(rows.map(r => [r.t * 1000, r[k] || 0]))), unit);
  return root;
}
function dataTable(names, maps, unit) {
  const ts = [...new Set(maps.flatMap(m => [...m.keys()]))].sort((a, b) => b - a).slice(0, 500);
  dialog('Bảng số liệu', table([{ label: 'Thời điểm', get: t => time(t) }, ...names.map((n, i) => ({ label: n, num: true, get: t => maps[i].has(t) ? fmt(maps[i].get(t), unit) : '–' }))], ts), null, 'wide');
}
export const tableBtn = c => c.table && btn('', () => c.table(), { ic: 'board', kind: 'quiet sm', title: 'Xem dạng bảng' });

/** Thanh ngang xếp hạng, một màu vì độ dài đã mang giá trị. */
export function rank(items, unit = '', onclick) {
  if (!items.length) return h('div.empty', 'Không có dữ liệu trong khoảng này.');
  const max = Math.max(...items.map(i => i.value), 1e-9), tot = /%|percent/.test(unit) ? 100 : max;
  return h('div.bars', items.map(i => h('div.b', h('span.trunc', { title: i.name }, onclick || i.href ? h('a', { href: i.href ? '#' + i.href : '#', onclick: onclick && (e => { e.preventDefault(); onclick(i); }) }, i.name || '(trống)') : i.name || '(trống)'), h('div', h('i', { style: { width: Math.max(.5, i.value / tot * 100) + '%' }, title: fmt(i.value, unit) })), h('span.num', fmt(i.value, unit)))));
}
export function spark(points, c = 'var(--s1)', w = 110, H = 26) {
  if (points.length < 2) return h('span.muted', '–');
  const mx = Math.max(...points, 1e-9), d = points.map((v, i) => (i ? 'L' : 'M') + (i / (points.length - 1) * (w - 2) + 1).toFixed(1) + ' ' + (H - 2 - v / mx * (H - 4)).toFixed(1)).join('');
  return s('svg', { width: w, height: H, viewBox: `0 0 ${w} ${H}`, 'aria-hidden': 'true' }, s('path', { d, fill: 'none', stroke: c, 'stroke-width': 1.5, 'stroke-linejoin': 'round' }));
}
export { parts };
