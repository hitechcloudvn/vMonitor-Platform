#!/usr/bin/env python3
"""Kiểm thử đầu cuối trên server thật với PostgreSQL, ClickHouse, Mailpit và kho S3.

Biến môi trường: E2E_URL, VM_ADMIN_EMAIL, VM_ADMIN_PASSWORD, E2E_SMTP (host:port), E2E_MAIL_API, E2E_S3, E2E_S3_KEY, E2E_S3_SECRET,
E2E_PSQL (lệnh psql, dùng để tua thời gian cho lưu trữ), E2E_BIN (thư mục chứa binary probe và agent).
"""
import http.server, json, os, re, shlex, socket, subprocess, sys, tempfile, threading, time, traceback, urllib.parse
from concurrent.futures import ThreadPoolExecutor

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "..", "scripts"))
import demo
from demo import ApiError, Client, ingest, now

BASE = os.environ.get("E2E_URL", "http://127.0.0.1:18080")
BIN = os.environ.get("E2E_BIN", "target/debug")
E = lambda k, d="": os.environ.get(k, d)
H, D = 3_600_000, 86_400_000
last = lambda ms=D: {"from": now() - ms, "to": now() + 60_000}
hooks, target_ok, procs = [], {"ok": True}, []


class Hook(http.server.BaseHTTPRequestHandler):
    """Vừa là đích webhook vừa là website để probe kiểm tra."""
    def do_POST(self):
        hooks.append((self.headers, json.loads(self.rfile.read(int(self.headers["Content-Length"])))))
        self.send_response(200); self.end_headers()

    def do_GET(self):
        body = b'{"token":"abc","ok":true}'
        self.send_response(200 if target_ok["ok"] else 503); self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)

    def log_message(self, *a): pass


srv = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Hook)
threading.Thread(target=srv.serve_forever, daemon=True).start()
SITE = f"http://127.0.0.1:{srv.server_port}"


def wait(what, f, secs=45):
    end = time.time() + secs
    while time.time() < end:
        v = f()
        if v:
            return v
        time.sleep(.5)
    raise AssertionError(f"hết thời gian chờ: {what}")


def denied(status, f, *a):
    try:
        f(*a)
    except ApiError as e:
        assert e.status in (status if isinstance(status, tuple) else (status,)), e
        return
    raise AssertionError(f"đáng lẽ bị chặn {status}: {a}")


def psql(sql):
    return subprocess.run([*shlex.split(E("E2E_PSQL")), "-At", "-c", sql], check=True, capture_output=True, text=True).stdout.strip()


print("Tạo dữ liệu mẫu...", flush=True)
admin = Client(BASE)
admin.login(E("VM_ADMIN_EMAIL"), E("VM_ADMIN_PASSWORD"))
if E("E2E_SMTP"):
    h, p = E("E2E_SMTP").split(":")
    admin.post("/admin/settings/smtp", {"host": h, "port": int(p), "security": "none", "username": "", "password": "", "from": "vMonitor <canhbao@demo.test>"})
d = demo.seed(BASE, E("VM_ADMIN_EMAIL"), E("VM_ADMIN_PASSWORD"))
kh, P, org = d["client"], f"/projects/{d['project']}", d["org"]


def t_overview():
    o = kh.get(f"{P}/overview")
    assert o["counts"]["hosts_up"] == 4 and len(o["services"]) == 3 and o["logs"]["rows"], o["counts"]
    hs = kh.get(f"{P}/hosts")
    assert len(hs) == 4 and all(h[k] is not None for h in hs for k in ("cpu", "memory", "disk", "load")), hs[0]


def t_metrics():
    r = kh.post(f"{P}/query/metric", {**last(), "query": {"name": "system.cpu.usage", "agg": "avg", "group_by": ["host"]}})
    assert len(r["series"]) == 4 and r["unit"] == "percent" and len(r["series"][0]["points"]) > 50, r
    r = kh.post(f"{P}/query/metric", {**last(), "query": {"name": "http.server.requests", "agg": "sum"}})
    vals = [v for _, v in r["series"][0]["points"]]
    assert r["rate"] and 30 < sum(vals) / len(vals) < 400, ("tốc độ phải tính theo giây", vals[:5])
    i = kh.post(f"{P}/query/metric-instant", {**last(600_000), "query": {"name": "system.cpu.usage", "agg": "avg", "group_by": ["host"], "filters": [{"label": "host", "value": "db-*"}]}})
    assert len(i["values"]) == 1 and i["values"][0]["value"] > 85, i
    l = {x["k"]: x["values"] for x in kh.post(f"{P}/query/metric-labels", {**last(), "name": "http.server.requests"})}
    assert set(l["service"]) == {"cua-hang-web", "api-don-hang"} and "method" in l, l


def t_logs():
    a = kh.post(f"{P}/query/logs", {**last(), "query": "source:nginx http.status:>=500", "limit": 50})
    assert a and all(int(x["attrs"]["http.status"]) >= 500 for x in a), a[:1]
    n = kh.post(f"{P}/query/logs-count", {**last(2 * D), "query": ""})["values"][0]["value"]
    seen, before = set(), {}
    while True:
        pg = kh.post(f"{P}/query/logs", {**last(2 * D), "query": "", "limit": 1000, **before})
        ids = {x["id"] for x in pg}
        assert not ids & seen, "phân trang bị trùng"
        seen |= ids
        if len(pg) < 1000:
            break
        before = {"before_ts": pg[-1]["ts_ms"], "before_id": pg[-1]["id"]}
    assert abs(len(seen) - n) <= 5, (len(seen), n)
    assert kh.post(f"{P}/query/logs", {**last(), "query": '"cổng thanh toán" AND level:error -service:nginx'})
    pat = kh.post(f"{P}/query/logs-patterns", {**last(), "query": "source:postgresql"})
    assert len(pat) == 1 and pat[0]["n"] > 100, pat
    f = kh.post(f"{P}/query/logs-facets", {**last(), "query": ""})
    assert {"level", "service", "http.status"} <= {x["field"] for x in f}
    s, h, b = kh.raw("POST", f"/api/console{P}/query/logs-export", {**last(), "query": "level:error"})
    assert s == 200 and len(b.splitlines()) > 50
    denied(400, kh.post, f"{P}/query/logs", {**last(), "query": 'a:"b'})


def t_pipeline():
    line = '113.161.1.2 - - "GET /khach?email=an@demo.test HTTP/1.1" 502 1234 87ms'
    ingest(BASE, d["key"], "/ingest/v1/logs?source=nginx&host=web-09", line.encode(), {"Content-Type": "text/plain"})
    r = wait("log qua pipeline", lambda: kh.post(f"{P}/query/logs", {**last(), "query": "host:web-09"}))[0]
    assert r["attrs"]["http.status"] == "502" and r["attrs"]["client.ip"] == "113.161.1.2" and "an@demo.test" not in r["body"], r
    t = kh.post(f"{P}/query/pipeline-test", {"processors": [{"type": "json"}, {"type": "convert", "field": "size", "to": "bytes"}], "sample": '{"size":"1.5GB"}'})
    assert t["kept"] and t["record"]["attrs"]["size"] == "1610612736", t


def t_apm():
    s = {x["service"]: x for x in kh.post(f"{P}/query/services", last())}
    assert set(s) == {"cua-hang-web", "api-don-hang", "dich-vu-kho"} and s["api-don-hang"]["errors"] > 0 and s["dich-vu-kho"]["language"] == "go", s
    v = kh.post(f"{P}/query/service", {**last(), "name": "api-don-hang"})
    assert v["operations"] and v["series"] and {"postgresql"} & {x["peer_type"] for x in v["dependencies"]} | {x["peer"] for x in v["dependencies"]}, v["dependencies"]
    m = kh.post(f"{P}/query/service-map", {"from": now() - D + 120_000, "to": now()})
    assert {(e["source"], e["target"]) for e in m["edges"]} == {("cua-hang-web", "api-don-hang"), ("api-don-hang", "dich-vu-kho")}, m["edges"]
    assert "pay.example.vn" in {e["target"] for e in m["external"]}, m["external"]
    t = kh.post(f"{P}/query/traces", {**last(), "service": "api-don-hang", "errors": True, "sort": "slowest"})
    assert t and t[0]["services"] == 3 and t[0]["name"].startswith(("GET /", "POST /")) and t[0]["service"] == "cua-hang-web", t[0]
    one = kh.get(f"{P}/traces/{t[0]['trace_id']}")
    assert len(one["spans"]) == t[0]["spans"] and one["logs"], "trace phải kèm log liên kết"
    e = kh.post(f"{P}/query/errors", last())
    pay = [x for x in e if x["type"] == "PaymentTimeoutError"]
    assert len(pay) == 1 and len([x for x in e if x["type"] == "ConnectionError"]) == 1, "lỗi cùng nguyên nhân phải gom một nhóm"
    ed = kh.post(f"{P}/query/error", {**last(), "fingerprint": pay[0]["fingerprint"]})
    assert "gateway.js" in ed["samples"][0]["stack"] and ed["series"]


def t_rum():
    r = kh.post(f"{P}/query/rum", {**last(), "name": "Cửa hàng web"})
    assert len(r["apps"]) == 2 and r["total"]["views"] > 200 and {v["name"] for v in r["vitals"]} >= {"LCP", "INP", "CLS"} and r["pages"] and r["requests"], r["total"]
    assert {"Chrome", "Safari"} <= {x["value"] for x in r["dims"]}
    s, h, _ = Client(BASE).raw("OPTIONS", f"/rum/v1/events?key={d['rum_key']}", None, {"Origin": "https://shop.example.vn", "Access-Control-Request-Method": "POST", "Access-Control-Request-Headers": "content-type"})
    assert s in (200, 204) and h["Access-Control-Allow-Origin"], "trình duyệt cần CORS"
    denied(401, ingest, BASE, d["rum_key"], "/ingest/v1/metrics", {"host": "x", "samples": []})


def t_otlp_metrics_prom():
    t = str(now() * 10**6)
    ingest(BASE, d["key"], "/v1/metrics", {"resourceMetrics": [{"resource": {"attributes": demo.attr(service__name="otel-svc", host__name="web-01")}, "scopeMetrics": [{"metrics": [
        {"name": "queue.size", "unit": "1", "gauge": {"dataPoints": [{"timeUnixNano": t, "asDouble": 7}]}},
        {"name": "http.duration", "unit": "ms", "histogram": {"aggregationTemporality": 2, "dataPoints": [{"timeUnixNano": t, "count": "3", "sum": 30, "bucketCounts": ["1", "2"], "explicitBounds": [10]}]}}]}]}]})
    r = kh.post(f"{P}/query/metric-instant", {**last(600_000), "query": {"name": "queue.size", "agg": "last"}})
    assert r["values"][0]["value"] == 7, r


def t_tenancy():
    bm, rs = d["other"], d["reseller"]
    for path in (f"{P}/overview", f"/orgs/{org}", f"/orgs/{org}/invoices", f"{P}/keys"):
        denied(404, bm.get, path)
    denied(404, bm.post, f"{P}/query/logs", last())
    denied(403, bm.get, "/admin/overview"); denied(403, rs.get, "/admin/users"); denied(403, kh.post, "/orgs", {"name": "x", "kind": "client", "owner_email": "x@demo.test"})
    denied((403, 404), rs.get, f"/orgs/{d['other_org']}")
    assert rs.get(f"/orgs/{org}")["support"], "đại lý vào hộ phải được đánh dấu"
    assert any(a["action"] == "org.support_access" for a in kh.get(f"/orgs/{org}/audit"))
    denied(403, kh.post, f"/orgs/{org}/subscriptions/{kh.get(f'/orgs/{org}/subscriptions')[0]['id']}/activate")
    s, _, _ = Client(BASE).raw("GET", f"/api/console{P}/overview")
    assert s == 401
    c = Client(BASE); c.cookie = kh.cookie
    s, _, _ = c.raw("POST", f"/api/console{P}/keys", {"name": "x", "kind": "ingest"}, {"X-VM-Request": None})
    assert s in (400, 403), ("thiếu header chống CSRF phải bị chặn", s)
    tok = kh.post("/me/tokens", {"name": "chỉ đọc", "scope": "read"})["token"]
    ro = Client(BASE, tok)
    assert ro.get(f"{P}/hosts")
    denied(403, ro.post, f"{P}/keys", {"name": "x", "kind": "ingest"})


def t_groups():
    tag = d["tag"]
    m = kh.post(f"/orgs/{org}/members", {"email": f"nv-{tag}@demo.test", "name": "Nhân viên", "role": "member"})
    demo.invite(BASE, m["invite_link"])
    nv = demo.user(BASE, f"nv-{tag}@demo.test")
    denied((403, 404), nv.get, f"{P}/overview")
    kh.post(f"/orgs/{org}/groups", {"name": "Trực ca", "members": [m["id"]], "grants": [{"project_id": d["project"], "role": "viewer"}]})
    assert nv.get(f"{P}/overview")
    denied(403, nv.post, f"{P}/channels", {"name": "x", "config": {"kind": "email", "to": ["a@demo.test"]}})
    denied(403, nv.get, f"/orgs/{org}/audit")


def t_billing():
    rs = d["reseller"]
    inv = rs.get(f"/orgs/{d['reseller_org']}/invoices")
    subs = sorted(i["subtotal_vnd"] for i in inv)
    assert subs == [1_600_000, 3_192_000], ("đại lý trả giá sỉ −20%", subs)
    one = rs.get(f"/orgs/{d['reseller_org']}/invoices/{inv[0]['id']}")
    assert one["items"] and one["total_vnd"] == one["subtotal_vnd"] + one["vat_vnd"]
    s = rs.get(f"/orgs/{d['reseller_org']}/reseller-stats")
    assert s["clients"] == 1 and s["cost_vnd"] == 4_792_000 and s["retail_vnd"] == 6_500_000, s
    assert next(x for x in kh.get(f"/orgs/{org}/subscriptions") if x["plan"] == "vMonitor Pro")["price_vnd"] == 4_500_000
    admin.post(f"/admin/invoices/{inv[0]['id']}/status", {"status": "paid", "payment_ref": "FT123"})
    denied(400, admin.post, f"/admin/invoices/{inv[0]['id']}/status", {"status": "void"})
    q = kh.get(f"/orgs/{org}/usage")
    assert q["quotas"]["spans_million"] == 100 and q["used"]["hosts"] >= 4 and wait("ghi lượng dùng", lambda: kh.get(f"/orgs/{org}/usage")["month"]["log_bytes"]), q
    denied(402, d["other"].post, f"/projects/{d['other'].get('/me')['projects'][0]['id']}/dashboards", {"name": "x", "widgets": []})


def t_alerts():
    kh.post(f"{P}/channels", {"name": "Hook", "config": {"kind": "webhook", "url": SITE, "secret": "bi-mat"}})
    hook = next(c["id"] for c in kh.get(f"{P}/channels") if c["name"] == "Hook")
    body = lambda thr: {"name": "Hàng đợi", "severity": "critical", "channel_ids": [hook], "config": {"kind": "metric", "query": {"name": "queue.depth", "agg": "last"}, "condition": "gt", "threshold": thr, "window_secs": 60}}
    send = lambda v: ingest(BASE, d["key"], "/ingest/v1/metrics", {"host": "web-01", "samples": [{"name": "queue.depth", "value": v}]})
    send(50)
    pv = kh.post(f"{P}/query/rule-preview", body(10)["config"])
    assert pv[0]["hit"] and pv[0]["value"] == 50, pv
    rid = kh.post(f"{P}/rules", body(10))["id"]
    ours = lambda ev: next((x for x in hooks if "Hàng đợi" in json.dumps(x[1], ensure_ascii=False) and ev in json.dumps(x[1])), None)
    h, _ = wait("webhook mở sự cố", lambda: ours("firing"))
    assert any(k.lower().startswith("x-vm") for k in h.keys()), list(h.keys())
    inc = next(i for i in kh.get(f"{P}/incidents?status=active") if "Hàng đợi" in i["title"])
    kh.post(f"{P}/incidents/{inc['id']}/ack"); kh.post(f"{P}/incidents/{inc['id']}/comment", {"message": "Đang xử lý"})
    send(1)
    wait("webhook khôi phục", lambda: ours("resolved"))
    det = kh.get(f"{P}/incidents/{inc['id']}")
    assert det["status"] == "resolved" and {"ack", "comment"} <= {e["kind"] for e in det["events"]}, det["events"]
    kh.delete(f"{P}/rules/{rid}")
    wait("sự cố CPU của db-01", lambda: any("CPU" in i["title"] for i in kh.get(f"{P}/incidents?status=active")))
    if E("E2E_MAIL_API"):
        def mail():
            s, _, b = Client(E("E2E_MAIL_API")).raw("GET", "/api/v1/search?" + urllib.parse.urlencode({"query": f"to:vanhanh-{d['tag']}@demo.test"}))
            return [m for m in json.loads(b)["messages"] if "CPU" in m["Subject"]]
        wait("email cảnh báo", mail)


def t_synthetic():
    pub = admin.post("/admin/locations", {"name": f"Hà Nội {d['tag']}", "region": "vn-north"})
    loc = kh.post(f"/orgs/{org}/locations", {"name": "Văn phòng", "region": "nội bộ"})
    for l in (pub, loc):
        procs.append(subprocess.Popen([f"{BIN}/vmonitor-probe"], env={**os.environ, "VM_SERVER": BASE, "VM_LOCATION_TOKEN": l["token"]}, stdout=open(f"{TMP}/probe.log", "a"), stderr=subprocess.STDOUT))
    wait("probe trực tuyến", lambda: sum(l["online"] for l in kh.get(f"{P}/locations") if l["id"] in (pub["id"], loc["id"])) == 2)
    denied(404, d["other"].get, f"/orgs/{org}/locations")
    mk = lambda name, spec: kh.post(f"{P}/checks", {"name": name, "spec": spec, "interval_secs": 30, "retries": 0, "location_ids": [loc["id"]]})["id"]
    http_ = mk("Trang chủ", {"kind": "http", "url": SITE + "/", "assertions": [{"target": "status", "op": "eq", "value": "200"}, {"target": "json", "op": "eq", "path": "/ok", "value": "true"}]})
    mk("Cổng TCP", {"kind": "tcp", "host": "127.0.0.1", "port": srv.server_port})
    mk("Kịch bản đăng nhập", {"kind": "scenario", "steps": [{"name": "lấy token", "url": SITE + "/", "extract": [{"name": "t", "from": "json", "path": "/token"}]}, {"name": "dùng token", "url": SITE + "/x?t={{t}}"}]})
    denied(402, kh.post, f"{P}/checks", {"name": "x", "spec": {"kind": "tcp", "host": "a.vn", "port": 1}, "interval_secs": 10, "location_ids": [loc["id"]]})
    cs = wait("kết quả đầu tiên", lambda: (lambda c: c if all(x["locations"][0]["ok"] is True for x in c) else None)(kh.get(f"{P}/checks")), 60)
    assert len(cs) == 3 and cs[0]["uptime_24h"]["good"] >= 1, cs
    bad = kh.post(f"{P}/checks", {"name": "SSRF", "spec": {"kind": "http", "url": SITE}, "interval_secs": 30, "retries": 0, "location_ids": [pub["id"]]})["id"]
    r = wait("vị trí công cộng chặn địa chỉ nội bộ", lambda: (lambda l: l["last_at"] and l)(kh.get(f"{P}/checks/{bad}")["locations"][0]))
    assert r["ok"] is False and "nội bộ" in r["error"], r
    kh.delete(f"{P}/checks/{bad}")
    kh.post(f"{P}/rules", {"name": "Website lỗi", "severity": "critical", "channel_ids": [], "config": {"kind": "check", "check_id": http_}})
    slo = kh.post(f"{P}/slos", {"name": "Trang chủ", "source": {"type": "check", "check_id": http_}, "target_percent": 99.9, "window_days": 30})["id"]
    target_ok["ok"] = False
    kh.post(f"{P}/checks/{http_}/run")
    wait("sự cố website", lambda: any("Website lỗi" in i["title"] or "Trang chủ" in i["title"] for i in kh.get(f"{P}/incidents?status=active")), 60)
    target_ok["ok"] = True
    kh.post(f"{P}/checks/{http_}/run")
    wait("website khôi phục", lambda: any("Trang chủ" in i["title"] + i["detail"] or i["rule"] == "Website lỗi" for i in kh.get(f"{P}/incidents?status=resolved")), 60)
    h = kh.post(f"{P}/query/check-history/{http_}", last())
    assert {r["ok"] for r in h["recent"]} == {True, False} and h["timing"] and h["locations"], h["recent"][:2]
    s = kh.get(f"{P}/slos/{slo}")["status"]
    assert s["attained"] < 100 and s["budget_left"] < 0 and s["burn_1h"] > 1, s


def t_agent():
    # Dùng dự án khác để máy của agent không lẫn vào số liệu mà các bài chạy song song đang kiểm tra.
    pid = kh.post(f"/orgs/{org}/projects", {"name": "Agent"})["id"]
    P, key = f"/projects/{pid}", kh.post(f"/projects/{pid}/keys", {"name": "agent", "kind": "ingest"})["key"]
    log = f"{TMP}/app.log"
    open(log, "w").write("dòng cũ\n")
    port = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); port.bind(("127.0.0.1", 0)); sp = port.getsockname()[1]; port.close()
    open(f"{TMP}/agent.toml", "w").write(f'server="{BASE}"\nhostname="agent-host"\nstate_dir="{TMP}/state"\n[labels]\nmoi_truong="thu"\n[metrics]\ninterval_secs=10\n[[logs]]\npath="{TMP}/app*.log"\nservice="ung-dung"\nmultiline_start="^\\\\d{{4}}-"\n[syslog]\nudp="127.0.0.1:{sp}"\n')
    procs.append(subprocess.Popen([f"{BIN}/vmonitor-agent", "-c", f"{TMP}/agent.toml"], env={**os.environ, "VM_KEY": key}, stdout=open(f"{TMP}/agent.log", "w"), stderr=subprocess.STDOUT))
    wait("host từ agent", lambda: next((h for h in kh.get(f"{P}/hosts") if h["name"] == "agent-host" and h["cpu"] is not None and h["meta"].get("cores")), None))
    open(log, "a").write("2025-01-01 ERROR hỏng rồi\n  at a.b(c)\n  at d.e(f)\n2025-01-01 INFO ổn\n")
    socket.socket(socket.AF_INET, socket.SOCK_DGRAM).sendto(b"<131>Oct 11 22:14:15 fw01 fw: chan goi tin", ("127.0.0.1", sp))
    r = wait("log từ agent", lambda: kh.post(f"{P}/query/logs", {**last(), "query": "service:ung-dung level:error"}))
    assert len(r) == 1 and "d.e(f)" in r[0]["body"], r
    r = wait("syslog", lambda: kh.post(f"{P}/query/logs", {**last(), "query": "source:syslog host:fw01"}))
    assert r[0]["level"] == "error" and r[0]["service"] == "fw", r


def t_archive():
    if not (E("E2E_S3") and E("E2E_PSQL")):
        return "bỏ qua (chưa đặt E2E_S3, E2E_PSQL)"
    s3 = ["curl", "-sS", "--noproxy", "*", "--fail", "-X", "PUT", "--aws-sigv4", "aws:amz:vn-1:s3", "--user", f"{E('E2E_S3_KEY')}:{E('E2E_S3_SECRET')}", f"{E('E2E_S3')}/vm-e2e"]
    subprocess.run(s3, capture_output=True)
    # Dùng tổ chức khác vì bài này đổi thời hạn lưu log của cả tổ chức.
    kh, org = d["other"], d["other_org"]
    sub = kh.post(f"/orgs/{org}/subscriptions", {"plan_id": demo.plan(kh, org, "log-growth")})["id"]
    admin.post(f"/orgs/{org}/subscriptions/{sub}/activate", {"quotas": {"rehydrate": 1}})
    pid, old = kh.get(f"/orgs/{org}/projects")[0]["id"], now() - 3 * D
    P, key = f"/projects/{pid}", kh.post(f"/projects/{pid}/keys", {"name": "log", "kind": "ingest"})["key"]
    ingest(BASE, key, "/ingest/v1/logs", [{"ts": old + i, "message": f"log cũ {i}", "source": "luu-tru", "level": "error" if i % 2 else "info"} for i in range(300)])
    cfg = {"enabled": True, "endpoint": E("E2E_S3"), "region": "vn-1", "bucket": "vm-e2e", "prefix": "logs"}
    denied(400, kh.post, f"{P}/archive", {**cfg, "access_key": "sai", "secret_key": "sai"})
    kh.post(f"{P}/archive", {**cfg, "access_key": E("E2E_S3_KEY"), "secret_key": E("E2E_S3_SECRET")})
    psql(f"update archive_configs set archived_until = date_trunc('hour', to_timestamp({old // 1000}) - interval '1 hour') where project_id = '{pid}'")
    def done():
        a = kh.get(f"{P}/archive")
        assert not a["config"]["last_error"], a["config"]
        return a["stats"]["row_count"] >= 300 and a
    wait("xuất log ra S3", done, 150)
    # Hạ thời hạn nóng còn 1 ngày để dữ liệu 3 ngày trước thuộc phần nạp lại.
    psql(f"update subscriptions set quotas_override = coalesce(quotas_override, '{{}}') || '{{\"retention_log\": 1}}' where org_id = '{org}'")
    wait("hạn mức mới", lambda: kh.get(f"/orgs/{org}/usage")["quotas"]["retention_log"] == 1, 60)
    iso = lambda ms: time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(ms / 1000))
    kh.post(f"{P}/rehydrations", {"from": iso(old - H), "to": iso(old + H), "query": "source:luu-tru level:error", "keep_days": 3})
    r = wait("nạp lại", lambda: next((x for x in kh.get(f"{P}/archive")["rehydrations"] if x["status"] in ("done", "failed")), None), 40)
    assert r["status"] == "done" and r["row_count"] == 150, r
    v = kh.post(f"{P}/query/logs", {"from": old - H, "to": old + H, "query": "source:luu-tru", "limit": 1000})
    assert sum(x["rehydrated"] in (True, 1) for x in v) == 150, len(v)


def fresh(name, plans=("platform-pro",), **quotas):
    """Khách hàng riêng cho bài kiểm thử cần thay đổi nhiều cấu hình."""
    tag = f"{name}-{d['tag']}"
    o = admin.post("/orgs", {"kind": "client", "name": f"Kiểm thử {tag}", "owner_email": f"{tag}@demo.test"})["id"]
    for p in plans:
        sub = admin.post(f"/orgs/{o}/subscriptions", {"plan_id": demo.plan(admin, o, p)})["id"]
        admin.post(f"/orgs/{o}/subscriptions/{sub}/activate", {"quotas": quotas})
    pid = admin.get(f"/orgs/{o}/projects")[0]["id"]
    return o, pid, f"/projects/{pid}"


def rest(token, method, path, body=None):
    s, h, b = Client(BASE, token).raw(method, "/api/v1" + path, body, {"X-VM-Request": None})
    return s, h, json.loads(b) if b[:1] in (b"{", b"[") else b


def t_rest_api():
    o, pid, P = fresh("api")
    _, other, _ = fresh("api2")
    rw = admin.post("/me/tokens", {"name": "rw", "scope": "write"})["token"]
    ro = admin.post("/me/tokens", {"name": "ro", "scope": "read"})["token"]
    one = admin.post("/me/tokens", {"name": "một dự án", "scope": "write", "project_id": pid})["token"]
    s, h, me = rest(rw, "GET", "/me")
    assert s == 200 and int(h["X-RateLimit-Remaining"]) < 600 and h["X-Request-Id"], (s, me)
    # Cookie không dùng được cho REST API, token sai bị từ chối.
    c = Client(BASE); c.cookie = admin.cookie
    assert c.raw("GET", "/api/v1/me")[0] == 401 and rest("vmt_sai", "GET", "/me")[0] == 401
    assert rest(ro, "GET", f"{P}/checks")[0] == 200 and rest(ro, "POST", f"{P}/query/uptime", last())[0] == 200
    assert rest(ro, "POST", f"{P}/events", {"title": "x"})[0] == 403
    # Token một dự án không ra được ngoài dự án đó.
    assert rest(one, "POST", f"{P}/events", {"title": "x"})[0] == 200
    for path in (f"/projects/{other}/checks", "/me", "/orgs", f"/orgs/{o}/members", "/admin/overview"):
        assert rest(one, "GET", path)[0] == 403, path
    # Mỗi ví dụ trong tài liệu phải đúng cấu trúc mà server nhận.
    _, _, doc = rest(None, "GET", "/openapi.json")
    assert doc["openapi"] == "3.1.0" and len(doc["paths"]) > 80
    nil, calls = "00000000-0000-0000-0000-000000000000", []
    for path, item in doc["paths"].items():
        for m, op in item.items():
            url = re.sub(r"\{\w+\}", nil, path.replace("{pid}", pid).replace("/orgs/{id}", f"/orgs/{o}"))
            if m == "delete" or path.startswith("/admin") and m != "get" or path == "/orgs" and m == "post":
                continue
            calls.append((m.upper(), url, op.get("requestBody", {}).get("content", {}).get("application/json", {}).get("example")))
    with ThreadPoolExecutor(6) as ex:
        res = list(ex.map(lambda c: (c, rest(rw, c[0], c[1], c[2])), calls))
    wrong = [(c[0], c[1], s, b) for c, (s, _, b) in res if s in (405, 415, 422) or s >= 500 or (s == 404 and nil not in c[1] + json.dumps(c[2]))]
    assert not wrong and len(calls) > 100, wrong[:5]


def t_heartbeat():
    o, pid, P = fresh("hb")
    ping = lambda u, body=None: Client("").raw("POST" if body else "GET", u, body)[0]
    hb = admin.post(f"{P}/heartbeats", {"name": "Sao lưu", "period_secs": 3600})
    rule = admin.post(f"{P}/rules", {"name": "Tác vụ hỏng", "severity": "critical", "config": {"kind": "heartbeat"}})
    state = lambda: admin.get(f"{P}/heartbeats/{hb['id']}")
    assert state()["state"] == "new"
    assert ping(hb["url"] + "/start") == 200 and state()["state"] == "running"
    time.sleep(.3)
    assert ping(hb["url"], "xong 12 GB".encode()) == 200
    h = state()
    assert h["state"] == "ok" and h["last_duration_ms"] >= 300 and h["pings"][0]["note"] == "xong 12 GB", h
    assert ping(hb["url"] + "/1") == 200 and state()["state"] == "failed"
    wait("sự cố heartbeat", lambda: any("Sao lưu" in i["title"] for i in admin.get(f"{P}/incidents?status=active")))
    assert ping(hb["url"] + "/0") == 200
    wait("heartbeat khôi phục", lambda: not admin.get(f"{P}/incidents?status=active"))
    if E("E2E_PSQL"):
        psql(f"update heartbeats set last_ok_at = now() - interval '2 hours', last_ping_at = now() - interval '2 hours' where id = '{hb['id']}'")
        assert state()["state"] == "late"
        wait("sự cố quá hạn", lambda: any("Quá hạn" in i["detail"] for i in admin.get(f"{P}/incidents?status=active")))
    assert ping(BASE + "/ping/khong-co") == 404 and ping(hb["url"] + "/la") == 400


def t_escalation():
    o, pid, P = fresh("oc")
    mk = lambda n, kind: admin.post(f"{P}/channels", {"name": n, "config": {"kind": kind, "url": f"{SITE}/{kind}-{d['tag']}"}})["id"]
    first, second = mk("Teams", "teams"), mk("Discord", "discord")
    mail = f"truc-{d['tag']}@demo.test"
    sch = admin.post(f"{P}/oncall", {"name": "Chính", "starts_at": "2025-01-06T01:00:00Z", "rotation_secs": 86400, "members": [{"name": "An", "email": "an@demo.test"}, {"name": "Bình", "email": "binh@demo.test"}]})["id"]
    iso = lambda ms: time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(ms / 1000))
    admin.post(f"{P}/oncall/{sch}/overrides", {"member": {"name": "Chi", "email": mail}, "starts_at": iso(now() - H), "ends_at": iso(now() + H)})
    s = admin.get(f"{P}/oncall")[0]
    assert s["on_duty"]["name"] == "Chi" and len(s["upcoming"]) == 6 and s["upcoming"][0]["name"] in ("An", "Bình"), s
    denied(400, admin.post, f"{P}/escalations", {"name": "x", "steps": [{"after_mins": 0}]})
    pol = admin.post(f"{P}/escalations", {"name": "Khẩn", "steps": [{"after_mins": 0, "schedule_ids": [sch]}, {"after_mins": 1, "channel_ids": [second]}]})["id"]
    denied(400, admin.delete, f"{P}/oncall/{sch}")
    hb = admin.post(f"{P}/heartbeats", {"name": "Việc", "period_secs": 3600})
    Client("").raw("GET", hb["url"] + "/fail")
    admin.post(f"{P}/rules", {"name": "Việc hỏng", "severity": "critical", "channel_ids": [first], "policy_id": pol, "config": {"kind": "heartbeat"}})
    got = lambda kind: [b for h, b in hooks if kind == ("teams" if b.get("type") == "message" else "discord" if "embeds" in b else "")]
    wait("Teams nhận cảnh báo", lambda: got("teams"))
    assert got("teams")[0]["attachments"][0]["content"]["type"] == "AdaptiveCard"
    inc = admin.get(f"{P}/incidents?status=active")[0]["id"]
    ev = lambda: [e for e in admin.get(f"{P}/incidents/{inc}")["events"] if e["kind"] == "escalated"]
    wait("báo người trực thay", lambda: any("Chi" in e["message"] for e in ev()))
    if E("E2E_MAIL_API"):
        wait("email cho người trực", lambda: json.loads(Client(E("E2E_MAIL_API")).raw("GET", "/api/v1/search?" + urllib.parse.urlencode({"query": f"to:{mail}"}))[2])["messages"])
    assert not got("discord"), "bước hai phải chờ đủ một phút"
    if E("E2E_PSQL"):
        psql(f"update incidents set next_escalation_at = now() where id = '{inc}'")
    wait("bước hai tới Discord", lambda: got("discord"), 90)
    admin.post(f"{P}/incidents/{inc}/ack")
    n = len(ev())
    Client("").raw("GET", hb["url"])
    wait("Discord cũng được báo khôi phục", lambda: any("PHỤC HỒI" in b["embeds"][0]["title"] for b in got("discord")))
    assert len(ev()) == n == 2, ev()


def t_status_page():
    o, pid, P = fresh("st")
    slug, anon = f"kt-{d['tag']}", Client(BASE)
    hb = admin.post(f"{P}/heartbeats", {"name": "Bí mật nội bộ", "period_secs": 3600})
    page = {"slug": slug, "title": "Trạng thái", "components": [{"name": "Thanh toán", "heartbeat_id": hb["id"]}, {"name": "Tổng đài"}]}
    pg = admin.post(f"{P}/status-pages", page)["id"]
    get = lambda x="": anon.raw("GET", f"/api/public/status/{slug}{x}")
    assert get()[0] == 404, "trang chưa công bố phải ẩn"
    denied(400, admin.post, f"{P}/status-pages", {**page, "slug": "Sai Tên"})
    denied(409, admin.post, f"{P}/status-pages", page)
    Client("").raw("GET", hb["url"] + "/fail")
    admin.patch(f"{P}/status-pages/{pg}", {**page, "published": True})
    s, h, b = get()
    v = json.loads(b)
    assert v["overall"] == "degraded" and [c["status"] for c in v["components"]] == ["down", "up"] and "Bí mật nội bộ" not in b.decode(), v
    Client("").raw("GET", hb["url"])
    post = admin.post(f"{P}/status-pages/{pg}/posts", {"kind": "incident", "title": "Chậm & lỗi", "impact": "major", "message": "Đang xem"})["id"]
    v = json.loads(get()[2])
    assert v["overall"] == "down" and v["posts"][0]["active"], v
    denied(400, admin.patch, f"{P}/status-pages/{pg}/posts/{post}", {"status": "completed", "message": "x"})
    admin.patch(f"{P}/status-pages/{pg}/posts/{post}", {"status": "resolved", "message": "Xong"})
    v = json.loads(get()[2])
    assert v["overall"] == "up" and len(v["posts"][0]["updates"]) == 2, v
    assert b"<svg" in get("/badge.svg")[2] and "Chậm &amp; lỗi" in get("/feed.xml")[2].decode()
    s, _, b = anon.raw("GET", f"/status/{slug}")
    assert s == 200 and b"status.js" in b


def t_extras():
    o, pid, P = fresh("ex")
    key = admin.post(f"{P}/keys", {"name": "k", "kind": "ingest"})["key"]
    admin.post(f"{P}/log-metrics", {"name": "log.thanh_toan", "query": "service:pay", "field": "ms", "agg": "avg", "group_by": ["service"], "unit": "ms"})
    admin.post(f"{P}/log-metrics", {"name": "log.loi", "query": "level:error", "agg": "count", "group_by": ["ma"]})
    denied(400, admin.post, f"{P}/log-metrics", {"name": "x", "agg": "sum"})
    logs = [{"level": "error" if i % 2 else "info", "service": "pay", "ms": i * 10, "ma": f"E{i % 4}", "message": f"giao dịch {i}"} for i in range(20)]
    ingest(BASE, key, "/ingest/v1/logs?source=app", logs)
    q = lambda n, agg, g: {x["name"]: x["value"] for x in admin.post(f"{P}/query/metric-instant", {**last(600_000), "query": {"name": n, "agg": agg, "group_by": g}})["values"]}
    assert wait("metric từ log", lambda: q("log.thanh_toan", "avg", ["service"])) == {"service=pay": 95.0}
    r = wait("đếm từ log", lambda: q("log.loi", "sum", ["ma"]))
    assert set(r) == {"ma=E1", "ma=E3"} and len(set(r.values())) == 1, r

    ingest(BASE, key, "/ingest/v1/events", {"title": "Phát hành 2.4.0", "service": "pay", "version": "2.4.0"})
    assert admin.get(f"{P}/events?service=pay")[0]["created_by"] == "CI/CD" and not admin.get(f"{P}/events?from=1&to=2")
    denied(400, admin.post, f"{P}/events", {"title": "x", "url": "javascript:alert(1)"})
    admin.post(f"{P}/views", {"kind": "logs", "name": "Lỗi", "params": {"q": "level:error"}})
    admin.post(f"{P}/views", {"kind": "logs", "name": "Lỗi", "params": {"q": "level:fatal"}})
    assert [v["params"]["q"] for v in admin.get(f"{P}/views")] == ["level:fatal"]

    dash = admin.post(f"{P}/dashboards", {"name": "D", "widgets": [{"type": "timeseries", "title": "ms", "query": {"name": "log.thanh_toan", "agg": "avg"}}, {"type": "logs", "log_query": ""}, {"type": "log_top", "log_query": "level:error", "group_by": "ma"}]})["id"]
    sh = admin.post(f"{P}/dashboards/{dash}/shares", {})
    tok, anon = sh["url"].split("/share/")[1], Client(BASE)
    pub = lambda p="": (lambda r: (r[0], json.loads(r[2])))(anon.raw("GET", f"/api/public/dashboards/{tok}{p}"))
    s, v = pub()
    assert s == 200 and [w["type"] for w in v["widgets"]] == ["timeseries", "log_top"] and "level:error" not in json.dumps(v), v
    assert pub("/widgets/0?mins=60")[1]["series"][0]["points"] and len(pub("/widgets/1?mins=60")[1]["values"]) == 2 and pub("/widgets/9?mins=60")[0] == 404
    admin.delete(f"{P}/dashboards/{dash}/shares/{sh['id']}")
    assert pub()[0] == 404

    rep = admin.post(f"{P}/reports", {"name": "Tuần", "freq": "weekly", "emails": [f"sep-{d['tag']}@demo.test"]})
    r = admin.get(f"{P}/report?days=1")
    assert {x["level"]: x["n"] for x in r["logs"]} == {"error": 10, "info": 10} and r["deploys"] == 1, r
    assert admin.raw("GET", f"/api/console{P}/report.csv")[2].startswith("\ufeffngay,".encode())
    if E("E2E_MAIL_API"):
        admin.post(f"{P}/reports/{rep['id']}/send")
        wait("email báo cáo", lambda: json.loads(Client(E("E2E_MAIL_API")).raw("GET", "/api/v1/search?" + urllib.parse.urlencode({"query": f"to:sep-{d['tag']}@demo.test"}))[2])["messages"])

    # Xuất cấu hình rồi nhập sang dự án khác; nhập lại lần hai chỉ cập nhật.
    ch = admin.post(f"{P}/channels", {"name": "Hook", "config": {"kind": "webhook", "url": SITE, "secret": "bi-mat-xyz"}})["id"]
    admin.post(f"{P}/heartbeats", {"name": "Đêm", "period_secs": 86400})
    hid = admin.get(f"{P}/heartbeats")[0]["id"]
    admin.post(f"{P}/rules", {"name": "R", "severity": "warning", "channel_ids": [ch], "config": {"kind": "heartbeat", "heartbeat_id": hid}})
    cfg = admin.get(f"{P}/config")
    assert "bi-mat-xyz" not in json.dumps(cfg) and cfg["rules"][0]["heartbeat"] == "Đêm" and hid not in json.dumps(cfg), cfg["rules"]
    _, _, Q = fresh("ex2")
    err = lambda r: [x for x in r["results"] if x["error"]]
    dry = admin.post(f"{Q}/config", {"dry_run": True, "config": cfg})
    assert not admin.get(f"{Q}/dashboards") and len(err(dry)) == 1, dry
    r = admin.post(f"{Q}/config", {"config": cfg})
    assert [x["name"] for x in err(r)] == ["R"] and "Hook" in err(r)[0]["error"], err(r)
    admin.post(f"{Q}/channels", {"name": "Hook", "config": {"kind": "webhook", "url": SITE}})
    r = admin.post(f"{Q}/config", {"config": cfg})
    assert not err(r) and {x["action"] for x in r["results"] if x["kind"] == "dashboards"} == {"update"}, r
    assert {k: v for k, v in admin.get(f"{Q}/config").items()} == cfg


def t_console_static():
    s, h, b = Client(BASE).raw("GET", "/")
    assert s == 200 and b"<!doctype html" in b.lower()[:50] and "default-src 'self'" in h["Content-Security-Policy"]
    for a in set(re.findall(rb'(?:src|href)="(/?[\w./-]+)"', b)):
        s, _, _ = Client(BASE).raw("GET", "/" + a.decode().lstrip("/"))
        assert s == 200, a


def t_admin():
    o = admin.get("/admin/overview")
    assert o["clients"] >= 2 and o["storage"] and o["mrr_vnd"] > 0
    assert any(x["org"].startswith("Công ty Logistics") for x in admin.get("/admin/pending"))
    for p in ("plans", "invoices", "users", "locations", "audit", "settings"):
        assert admin.get(f"/admin/{p}") is not None


def run(t):
    t0 = time.time()
    try:
        note = t() or ""
        return t.__name__, True, f"{time.time() - t0:.1f}s {note}"
    except Exception:
        return t.__name__, False, traceback.format_exc()


with tempfile.TemporaryDirectory() as TMP:
    tests = [f for n, f in sorted(globals().items()) if n.startswith("t_") and (len(sys.argv) < 2 or n in sys.argv[1:])]
    bad = 0
    try:
        with ThreadPoolExecutor(8) as ex:
            for n, ok, note in ex.map(run, tests):
                bad += not ok
                print(f"{'ĐẠT ' if ok else 'LỖI '} {n}: {note}", flush=True)
    finally:
        for p in procs:
            p.terminate()
        if bad:
            for f in ("probe.log", "agent.log"):
                if os.path.exists(f"{TMP}/{f}"):
                    print(f"--- {f}\n" + open(f"{TMP}/{f}").read()[-1500:])
print(f"{bad} lỗi" if bad else "Tất cả kiểm thử đều đạt")
sys.exit(bool(bad))
