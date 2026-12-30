#!/usr/bin/env python3
"""Tạo dữ liệu mẫu cho vMonitor: đại lý, khách hàng, metric, log, trace, RUM, bài kiểm tra, cảnh báo.

Chỉ dùng thư viện chuẩn. Chạy trên môi trường thử nghiệm, KHÔNG chạy trên hệ thống thật.
    VM_ADMIN_EMAIL=... VM_ADMIN_PASSWORD=... scripts/demo.py http://127.0.0.1:8080
"""
import gzip, json, math, os, random, secrets, sys, time, urllib.error, urllib.request

DEMO_PASSWORD = os.environ.get("VM_DEMO_PASSWORD") or secrets.token_urlsafe(12)
opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))


class ApiError(Exception):
    def __init__(self, status, body):
        super().__init__(f"HTTP {status}: {body}")
        self.status, self.body = status, body


class Client:
    def __init__(self, base, token=None):
        self.base, self.cookie, self.token = base.rstrip("/"), None, token

    def raw(self, method, path, body=None, headers=None):
        h = {"X-VM-Request": "1", **(headers or {})}
        h = {k: v for k, v in h.items() if v is not None}
        if self.cookie:
            h["Cookie"] = self.cookie
        if self.token:
            h["Authorization"] = f"Bearer {self.token}"
        if body is not None and not isinstance(body, bytes):
            body = json.dumps(body).encode()
            h.setdefault("Content-Type", "application/json")
        req = urllib.request.Request(self.base + path, data=body, headers=h, method=method)
        try:
            with opener.open(req, timeout=60) as r:
                return r.status, r.headers, r.read()
        except urllib.error.HTTPError as e:
            return e.code, e.headers, e.read()

    def call(self, method, path, body=None):
        s, _, b = self.raw(method, "/api/console" + path, body)
        if s >= 400:
            raise ApiError(s, b.decode(errors="replace"))
        return json.loads(b) if b else None

    def get(self, p): return self.call("GET", p)
    def post(self, p, b=None): return self.call("POST", p, b if b is not None else {})
    def patch(self, p, b): return self.call("PATCH", p, b)
    def delete(self, p, b=None): return self.call("DELETE", p, b)

    def login(self, email, password, code=""):
        s, h, b = self.raw("POST", "/api/console/auth/login", {"email": email, "password": password, "code": code})
        if s >= 400:
            raise ApiError(s, b.decode())
        r = json.loads(b)
        if not r.get("mfa_required"):
            self.cookie = h["Set-Cookie"].split(";")[0]
        return r


def ingest(base, key, path, body, headers=None):
    raw = body if isinstance(body, bytes) else json.dumps(body).encode()
    c = Client(base)
    s, _, b = c.raw("POST", path, gzip.compress(raw, 3), {"X-VM-Key": key, "Content-Type": "application/json", "Content-Encoding": "gzip", **(headers or {})})
    if s >= 400:
        raise ApiError(s, b.decode(errors="replace"))
    return json.loads(b) if b else {}


def invite(base, link, password=DEMO_PASSWORD):
    Client(base).post("/auth/set-password", {"token": link.rsplit("/", 1)[1], "password": password})


def user(base, email, password=DEMO_PASSWORD):
    c = Client(base)
    c.login(email, password)
    return c


now = lambda: int(time.time() * 1000)
HOSTS = ["web-01", "web-02", "api-01", "db-01"]


def metrics(base, key, hours=24, step=60, hosts=HOSTS):
    end = now()
    for hi, h in enumerate(hosts):
        samples, rnd = [], random.Random(h)
        total = 0
        for i in range(hours * 3600 // step):
            ts = end - (hours * 3600 - i * step) * 1000
            day = math.sin((ts / 3.6e6 + 7 - 8) / 24 * 2 * math.pi)
            cpu = 28 + 9 * hi + 16 * day + rnd.gauss(0, 3)
            if h == "db-01" and i * step > hours * 3600 - 1500:
                cpu = 94 + rnd.gauss(0, 1.5)
            cpu = max(2, min(99.5, cpu))
            mem = 46 + 9 * hi + 5 * day + rnd.gauss(0, .5)
            total += max(0, int((40 + 25 * day) * step * (1 + hi / 3) + rnd.gauss(0, 60)))
            add = lambda n, v, u="", k="gauge", **l: samples.append({"name": n, "value": round(v, 3), "ts": ts, "unit": u, "kind": k, "service": l.pop("service", ""), "labels": l})
            add("system.cpu.usage", cpu, "percent")
            add("system.memory.usage", mem, "percent")
            add("system.load.1m", cpu / 24)
            add("system.disk.usage", 38 + 13 * hi + i * step / 86400, "percent", mount="/", device="/dev/vda1")
            add("system.disk.read", max(0, 2e6 + 1.6e6 * day + rnd.gauss(0, 3e5)), "bytes/s", device="/dev/vda1", mount="/")
            add("system.disk.write", max(0, 5e6 + 3e6 * day + rnd.gauss(0, 6e5)), "bytes/s", device="/dev/vda1", mount="/")
            add("system.net.rx", max(0, 3e6 + 2.4e6 * day + rnd.gauss(0, 3e5)), "bytes/s", interface="eth0")
            add("system.net.tx", max(0, 8e6 + 6e6 * day + rnd.gauss(0, 8e5)), "bytes/s", interface="eth0")
            if h != "db-01":
                add("http.server.requests", total, "", "counter", service="cua-hang-web" if h.startswith("web") else "api-don-hang", method="GET")
        meta = {"os": "Ubuntu 24.04 LTS", "kernel": "6.8.0-45", "arch": "x86_64", "cpu": "Intel Xeon Gold 6338", "cores": 8, "memory": 16 * 2**30, "ips": [f"10.10.0.{11 + hi}"], "agent_version": "0.1.0"}
        for a in range(0, len(samples), 5000):
            r = ingest(base, key, "/ingest/v1/metrics", {"host": h, "meta": meta, "samples": samples[a:a + 5000]})
            assert r["rejected"] == 0, r


PATHS = ["/", "/san-pham/42", "/gio-hang", "/thanh-toan", "/api/v1/orders", "/tim-kiem?q=ao"]


def logs(base, key, n=4000, hours=24):
    rnd, end, out = random.Random(7), now(), []
    for _ in range(n):
        ts = end - int(rnd.random() ** 1.3 * hours * 3.6e6)
        h, r = rnd.choice(HOSTS), rnd.random()
        if r < .62:
            st = rnd.choices([200, 304, 404, 500], [88, 6, 4, 2])[0]
            out.append({"ts": ts, "host": rnd.choice(HOSTS[:2]), "source": "nginx", "service": "cua-hang-web", "level": "error" if st >= 500 else "warn" if st >= 400 else "info",
                        "message": f'113.161.{rnd.randrange(255)}.{rnd.randrange(255)} - - "GET {rnd.choice(PATHS)} HTTP/1.1" {st} {rnd.randrange(300, 90000)} {rnd.randrange(4, 900)}ms',
                        "http.status": st, "bytes": rnd.randrange(300, 90000), "duration_ms": rnd.randrange(4, 900)})
        elif r < .9:
            out.append({"ts": ts, "host": "api-01", "source": "app", "service": "api-don-hang", "level": rnd.choices(["info", "debug", "warn"], [80, 12, 8])[0],
                        "message": rnd.choice([f"Đơn hàng {rnd.randrange(10000, 99999)} đã được tạo", f"Đồng bộ kho cho SKU-{rnd.randrange(100, 999)} mất {rnd.randrange(10, 400)}ms", f"Gửi email xác nhận tới khách {rnd.randrange(1000, 9999)}"])})
        elif r < .96:
            out.append({"ts": ts, "host": "db-01", "source": "postgresql", "service": "postgres", "level": "warn", "message": f"slow query: {rnd.randrange(800, 6000)} ms statement: SELECT * FROM orders WHERE customer_id = {rnd.randrange(9999)}"})
        else:
            out.append({"ts": ts, "host": "api-01", "source": "app", "service": "api-don-hang", "level": "error", "message": f"Kết nối cổng thanh toán quá hạn sau 3000 ms, đơn {rnd.randrange(10000, 99999)}"})
    for a in range(0, len(out), 2000):
        r = ingest(base, key, "/ingest/v1/logs", out[a:a + 2000])
        assert r["rejected"] == 0, r


attr = lambda **k: [{"key": n.replace("__", "."), "value": {"intValue": str(v)} if isinstance(v, int) else {"stringValue": v}} for n, v in k.items()]


def traces(base, key, n=500, hours=24):
    """Mỗi trace: web → api → postgres/redis/cổng thanh toán, kèm lỗi và log liên kết."""
    rnd, end = random.Random(11), now()
    spans, loglist = {"cua-hang-web": [], "api-don-hang": [], "dich-vu-kho": []}, []
    for i in range(n):
        t0 = (end - int(rnd.random() * hours * 3.6e6) - 6000) * 10**6
        tid = f"{rnd.getrandbits(128):032x}"
        sid = lambda: f"{rnd.getrandbits(64):016x}"
        route = rnd.choices(["GET /san-pham/{id}", "POST /thanh-toan", "GET /gio-hang"], [6, 2, 3])[0]
        pay, fail = route.startswith("POST"), rnd.random() < .035
        ms = lambda a, b: int(rnd.lognormvariate(math.log(a), b) * 1e6)
        db, stock, gw = ms(14, .6), ms(22, .5), ms(180, .5) if pay else 0
        if fail and pay:
            gw = int(3e9)
        api = db + stock + gw + ms(8, .3)
        web = api + ms(12, .3)
        a, b = sid(), sid()

        def span(service, sid_, parent, name, kind, start, dur, attrs, err=None):
            s = {"traceId": tid, "spanId": sid_, "parentSpanId": parent, "name": name, "kind": kind, "startTimeUnixNano": str(start), "endTimeUnixNano": str(start + dur), "attributes": attr(**attrs), "status": {}}
            if err:
                s["status"] = {"code": 2, "message": err[1]}
                s["events"] = [{"name": "exception", "timeUnixNano": str(start + dur), "attributes": attr(exception__type=err[0], exception__message=err[1], exception__stacktrace=err[2])}]
            spans[service].append(s)

        err = None
        if fail:
            err = (("PaymentTimeoutError", f"Cổng thanh toán không phản hồi sau 3000 ms (đơn {rnd.randrange(10000, 99999)})", "PaymentTimeoutError: timeout\n    at PaymentGateway.charge (/app/src/payment/gateway.js:88:15)\n    at OrderService.checkout (/app/src/order/service.js:142:22)\n    at Router.handle (/app/src/http/router.js:41:9)")
                   if pay else ("ConnectionError", f"could not connect to server 10.10.0.14 port 5432 attempt {rnd.randrange(9)}", "ConnectionError: refused\n    at Pool.acquire (/app/src/db/pool.js:57:11)\n    at ProductRepo.find (/app/src/product/repo.js:23:5)"))
        code = 504 if fail and pay else 500 if fail else 200
        span("cua-hang-web", a, "", route, 2, t0, web, dict(http__request__method=route.split()[0], http__route=route.split()[1], http__response__status_code=code), None)
        c = sid()
        span("cua-hang-web", c, a, "HTTP " + route.split()[0], 3, t0 + int(4e6), api + int(3e6), dict(server__address="api-don-hang", http__response__status_code=code))
        span("api-don-hang", b, c, route.split()[0] + " /api/v1/" + ("orders" if pay else "products"), 2, t0 + int(6e6), api, dict(http__response__status_code=code), err)
        span("api-don-hang", sid(), b, "SELECT products" if not pay else "INSERT orders", 3, t0 + int(8e6), db, dict(db__system__name="postgresql", db__namespace="shop", server__address="db-01", db__query__text="SELECT * FROM products WHERE id = $1"))
        k = sid()
        span("api-don-hang", k, b, "stock.Check/Reserve", 3, t0 + int(8e6) + db, stock, dict(rpc__system="grpc", server__address="dich-vu-kho"))
        span("dich-vu-kho", sid(), k, "stock.Check/Reserve", 2, t0 + int(10e6) + db, max(stock - int(3e6), 10**6), dict(rpc__system="grpc"))
        if pay:
            span("api-don-hang", sid(), b, "POST /v2/charge", 3, t0 + int(8e6) + db + stock, gw, dict(server__address="pay.example.vn", http__request__method="POST"), None)
        if fail or i % 6 == 0:
            loglist.append({"timeUnixNano": str(t0 + api), "severityText": "ERROR" if fail else "INFO", "body": {"stringValue": err[1] if err else f"Đã xử lý {route}"}, "traceId": tid, "spanId": b, "attributes": attr(order__id=str(rnd.randrange(10000, 99999)))})
    lang = {"cua-hang-web": "nodejs", "api-don-hang": "nodejs", "dich-vu-kho": "go"}
    res = lambda s: {"attributes": attr(service__name=s, service__version="2.4.1" if s != "dich-vu-kho" else "1.9.0", telemetry__sdk__language=lang[s], host__name={"cua-hang-web": "web-01", "api-don-hang": "api-01", "dich-vu-kho": "api-01"}[s], deployment__environment__name="production")}
    for s, l in spans.items():
        ingest(base, key, "/v1/traces", {"resourceSpans": [{"resource": res(s), "scopeSpans": [{"spans": l}]}]})
    ingest(base, key, "/v1/logs", {"resourceLogs": [{"resource": res("api-don-hang"), "scopeLogs": [{"logRecords": loglist}]}]})
    return spans


def rum(base, key, sessions=220, hours=24):
    rnd, end = random.Random(5), now()
    uas = ["Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36",
           "Mozilla/5.0 (iPhone; CPU iPhone OS 18_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.1 Mobile/15E148 Safari/604.1",
           "Mozilla/5.0 (Linux; Android 14; SM-S918B) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Mobile Safari/537.36"]
    for i in range(sessions):
        t, ev = end - int(rnd.random() * hours * 3.6e6) - 60000, []
        for page in rnd.sample(["/", "/san-pham", "/gio-hang", "/thanh-toan"], rnd.randrange(1, 4)):
            base_ev = {"page": page, "ts": t}
            ev.append({"kind": "view", "name": page, **base_ev})
            for n, m, s in [("LCP", 1900, .35), ("INP", 120, .5), ("CLS", .06, .6), ("FCP", 1100, .3), ("TTFB", 320, .4), ("FID", 14, .5)]:
                ev.append({"kind": "vital", "name": n, "value": round(rnd.lognormvariate(math.log(m), s), 4), **base_ev})
            ev.append({"kind": "request", "name": "GET /api/v1/products", "value": rnd.randrange(40, 700), "status": 500 if rnd.random() < .03 else 200, **base_ev})
            if rnd.random() < .05:
                ev.append({"kind": "error", "name": "TypeError", "message": "Cannot read properties of undefined (reading 'price')", "stack": "TypeError: Cannot read properties of undefined\n    at renderCart (https://shop.example.vn/app.js:1:20433)\n    at onClick (https://shop.example.vn/app.js:1:9912)", **base_ev})
            t += rnd.randrange(8000, 40000)
        ingest(base, key, "/rum/v1/events", {"app": "Cửa hàng web", "release": "2.4.1", "platform": "browser", "session": f"s{i}-{rnd.getrandbits(32):x}", "events": ev}, {"User-Agent": rnd.choice(uas)})
    for i in range(sessions // 4):
        t = end - int(rnd.random() * hours * 3.6e6)
        ev = [{"kind": "view", "name": "Trang chủ", "page": "Trang chủ", "ts": t}]
        if rnd.random() < .06:
            ev.append({"kind": "crash", "name": "NullPointerException", "message": "Attempt to invoke virtual method on a null object", "stack": "java.lang.NullPointerException\n    at vn.shop.cart.CartActivity.onResume(CartActivity.kt:52)", "page": "Giỏ hàng", "ts": t + 9000})
        ingest(base, key, "/rum/v1/events", {"app": "Ứng dụng Android", "release": "5.2.0", "platform": "android", "device": "SM-S918B", "os": "Android 14", "session": f"m{i}-{rnd.getrandbits(32):x}", "events": ev})


def plan(c, org, code):
    return next(p["id"] for p in c.get(f"/orgs/{org}/prices") if p["code"] == code)


def seed(base, email, password):
    admin = Client(base)
    admin.login(email, password)
    tag = secrets.token_hex(3)
    r = admin.post("/orgs", {"name": "Đại lý Sao Việt", "kind": "reseller", "owner_email": f"daily-{tag}@demo.test", "owner_name": "Chủ đại lý", "tax_code": "0312345678"})
    reseller = r["id"]
    invite(base, r["invite_link"])
    admin.patch(f"/orgs/{reseller}", {"name": "Đại lý Sao Việt", "contact_email": f"daily-{tag}@demo.test", "contact_phone": "0281234567", "tax_code": "0312345678", "address": "TP. Hồ Chí Minh", "discount_percent": 20})
    rs = user(base, f"daily-{tag}@demo.test")
    rs.post(f"/orgs/{reseller}/brand", {"name": "Sao Việt Monitor", "color": "#0b7a75", "logo_url": "", "support_email": "hotro@demo.test"})
    rs.post(f"/orgs/{reseller}/prices", {"plan_id": plan(rs, reseller, "platform-pro"), "price_vnd": 4500000})
    r = rs.post("/orgs", {"name": "Công ty Thời trang An Nhiên", "kind": "client", "parent_id": reseller, "owner_email": f"khach-{tag}@demo.test", "owner_name": "Quản trị An Nhiên"})
    org = r["id"]
    invite(base, r["invite_link"])
    r2 = admin.post("/orgs", {"name": "Công ty Logistics Bình Minh", "kind": "client", "owner_email": f"binhminh-{tag}@demo.test"})
    invite(base, r2["invite_link"])
    kh = user(base, f"khach-{tag}@demo.test")
    sub = kh.post(f"/orgs/{org}/subscriptions", {"plan_id": plan(kh, org, "platform-pro"), "note": "Cần dùng cho hệ thống bán hàng"})
    rs.post(f"/orgs/{org}/subscriptions/{sub['id']}/activate")
    apm = kh.post(f"/orgs/{org}/subscriptions", {"plan_id": plan(kh, org, "apm-enterprise"), "note": "Dùng thử vAPM"})
    admin.post(f"/orgs/{org}/subscriptions/{apm['id']}/activate", {"price_vnd": 2000000})
    bm = user(base, f"binhminh-{tag}@demo.test")
    bm.post(f"/orgs/{r2['id']}/subscriptions", {"plan_id": plan(bm, r2["id"], "metric-growth"), "note": "Xin tư vấn thêm"})
    pid = kh.get(f"/orgs/{org}/projects")[0]["id"]
    kh.patch(f"/projects/{pid}/settings", {"name": "Hệ thống bán hàng", "description": "Website, API và cơ sở dữ liệu"})
    key = kh.post(f"/projects/{pid}/keys", {"name": "Máy chủ", "kind": "ingest"})["key"]
    rkey = kh.post(f"/projects/{pid}/keys", {"name": "Website", "kind": "rum"})["key"]
    metrics(base, key)
    logs(base, key)
    traces(base, key)
    rum(base, rkey)
    P = f"/projects/{pid}"
    mail = kh.post(f"{P}/channels", {"name": "Email đội vận hành", "config": {"kind": "email", "to": [f"vanhanh-{tag}@demo.test"]}})["id"]
    for m in [("bytes", "bytes", "Dung lượng"), ("duration_ms", "duration_ms", "Thời gian")]:
        kh.post(f"{P}/mappings", {"field": m[0], "format": m[1], "label": m[2]})
    rule = lambda name, config, sev="warning", **k: kh.post(f"{P}/rules", {"name": name, "config": config, "severity": sev, "channel_ids": [mail], **k})
    rule("CPU vượt 90%", {"kind": "metric", "query": {"name": "system.cpu.usage", "agg": "avg", "group_by": ["host"]}, "condition": "gt", "threshold": 90, "window_secs": 300}, "critical", message="Kiểm tra truy vấn chậm trên máy chủ.")
    rule("Nhiều log lỗi", {"kind": "log", "query": "level:error", "group_by": "service", "condition": "gt", "threshold": 200, "window_secs": 3600})
    rule("Máy chủ mất kết nối", {"kind": "host_down", "silent_secs": 1800}, "critical")
    rule("Tỷ lệ lỗi API", {"kind": "apm", "field": "error_rate", "service": "api-don-hang", "condition": "gt", "threshold": 20, "window_secs": 3600})
    kh.post(f"{P}/slos", {"name": "API đơn hàng thành công", "source": {"type": "service", "service": "api-don-hang", "latency_ms": 1000}, "target_percent": 97, "window_days": 30})
    kh.post(f"{P}/pipelines", {"name": "Tách log Nginx", "filter": "source:nginx", "processors": [
        {"type": "grok", "pattern": '%{IP:client.ip} - - "%{WORD:http.method} %{NOTSPACE:http.path} HTTP/%{NUMBER:http.version}" %{INT:http.status} %{INT:bytes} %{INT:duration_ms}ms'}, {"type": "mask", "preset": "email"}]})
    ts = lambda title, name, x=6, **q: {"type": "timeseries", "title": title, "w": x, "query": {"name": name, **q}}
    kh.post(f"{P}/dashboards", {"name": "Tổng quan bán hàng", "description": "Chỉ số chính của cửa hàng", "widgets": [
        {"type": "stat", "title": "CPU trung bình", "w": 3, "query": {"name": "system.cpu.usage", "agg": "avg"}}, {"type": "stat", "title": "RAM cao nhất", "w": 3, "query": {"name": "system.memory.usage", "agg": "max"}},
        {"type": "log_count", "title": "Log lỗi", "w": 3, "log_query": "level:error"}, {"type": "stat", "title": "Request mỗi giây", "w": 3, "query": {"name": "http.server.requests", "agg": "sum"}},
        ts("CPU theo máy chủ", "system.cpu.usage", group_by=["host"]), ts("Request mỗi giây", "http.server.requests", agg="sum", group_by=["service"]),
        {"type": "top", "title": "Ổ đĩa đầy nhất", "w": 6, "query": {"name": "system.disk.usage", "agg": "max", "group_by": ["host"]}}, {"type": "logs", "title": "Log lỗi gần đây", "w": 6, "log_query": "level:error"}]})
    hb = {n: kh.post(f"{P}/heartbeats", {"name": n, "period_secs": s, "grace_secs": 1800})["url"] for n, s in [("Sao lưu cơ sở dữ liệu", 86400), ("Đồng bộ kho hàng", 3600), ("Gửi hóa đơn", 86400)]}
    raw = Client("")
    for u, note in [(hb["Sao lưu cơ sở dữ liệu"], "Đã sao lưu 12 GB"), (hb["Đồng bộ kho hàng"], "1.204 sản phẩm")]:
        raw.raw("GET", u + "/start"); time.sleep(.2); raw.raw("POST", u, note.encode())
    iso = lambda s: time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() + s))
    sch = kh.post(f"{P}/oncall", {"name": "Trực hệ thống", "starts_at": iso(-3 * 86400), "rotation_secs": 604800, "members": [{"name": n, "email": f"{m}-{tag}@demo.test"} for n, m in [("Minh Anh", "minhanh"), ("Quốc Huy", "quochuy"), ("Thu Hà", "thuha")]]})["id"]
    pol = kh.post(f"{P}/escalations", {"name": "Sự cố khẩn", "repeats": 1, "steps": [{"after_mins": 5, "schedule_ids": [sch]}, {"after_mins": 15, "channel_ids": [mail]}]})["id"]
    rule("Tác vụ định kỳ hỏng", {"kind": "heartbeat"}, "critical", policy_id=pol)
    checks = [{"name": c["name"], "group": "Website", "check_id": c["id"]} for c in kh.get(f"{P}/checks")]
    ids = {h["name"]: h["id"] for h in kh.get(f"{P}/heartbeats")}
    page = kh.post(f"{P}/status-pages", {"slug": f"an-nhien-{tag}", "title": "Trạng thái An Nhiên", "description": "Website, thanh toán và giao hàng", "published": True, "components": [*checks, {"name": "Đồng bộ kho", "group": "Vận hành", "heartbeat_id": ids["Đồng bộ kho hàng"]}, {"name": "Tổng đài", "group": "Hỗ trợ"}]})["id"]
    kh.post(f"{P}/status-pages/{page}/posts", {"kind": "maintenance", "title": "Nâng cấp cơ sở dữ liệu", "impact": "minor", "message": "Đặt hàng có thể gián đoạn vài phút.", "starts_at": iso(86400), "ends_at": iso(90000)})
    for h, v in [(20, "2.3.1"), (6, "2.4.0")]:
        kh.post(f"{P}/events", {"kind": "deploy", "title": f"Phát hành {v}", "service": "api-don-hang", "version": v, "at": iso(-h * 3600)})
    kh.post(f"{P}/log-metrics", {"name": "log.loi", "query": "level:error", "agg": "count", "group_by": ["service"]})
    kh.post(f"{P}/views", {"kind": "logs", "name": "Lỗi API", "params": {"q": "level:error service:api-don-hang"}})
    kh.post(f"{P}/reports", {"name": "Báo cáo tuần", "freq": "weekly", "emails": [f"giamdoc-{tag}@demo.test"]})
    return {"admin": admin, "reseller": rs, "client": kh, "other": bm, "org": org, "other_org": r2["id"], "reseller_org": reseller, "project": pid, "key": key, "rum_key": rkey, "tag": tag, "channel": mail}


if __name__ == "__main__":
    base = sys.argv[1] if len(sys.argv) > 1 else "http://127.0.0.1:8080"
    d = seed(base, os.environ["VM_ADMIN_EMAIL"], os.environ["VM_ADMIN_PASSWORD"])
    print(f"Đã tạo dữ liệu mẫu. Mật khẩu chung: {DEMO_PASSWORD}")
    print(f"  Đại lý:     daily-{d['tag']}@demo.test\n  Khách hàng: khach-{d['tag']}@demo.test")
