-- Dữ liệu quản trị của vMonitor Platform. Telemetry nằm ở ClickHouse.

CREATE TABLE orgs (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    parent_id uuid REFERENCES orgs(id),
    kind text NOT NULL CHECK (kind IN ('platform','reseller','client')),
    name text NOT NULL,
    slug text NOT NULL UNIQUE,
    status text NOT NULL DEFAULT 'active' CHECK (status IN ('active','suspended','closed')),
    contact_email text NOT NULL DEFAULT '',
    contact_phone text NOT NULL DEFAULT '',
    tax_code text NOT NULL DEFAULT '',
    address text NOT NULL DEFAULT '',
    external_ref text NOT NULL DEFAULT '',
    brand jsonb NOT NULL DEFAULT '{}',
    custom_domain text UNIQUE,
    discount_percent numeric(5,2) NOT NULL DEFAULT 0 CHECK (discount_percent BETWEEN 0 AND 100),
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX one_platform ON orgs(kind) WHERE kind = 'platform';
CREATE INDEX orgs_parent ON orgs(parent_id);

CREATE TABLE users (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    email text NOT NULL,
    name text NOT NULL DEFAULT '',
    password_hash text,
    status text NOT NULL DEFAULT 'active' CHECK (status IN ('active','disabled')),
    totp_secret bytea,
    totp_enabled boolean NOT NULL DEFAULT false,
    totp_last_step bigint NOT NULL DEFAULT 0,
    failed_logins int NOT NULL DEFAULT 0,
    locked_until timestamptz,
    last_login_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX users_email ON users(lower(email));

CREATE TABLE memberships (
    org_id uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    -- 'member' không có quyền mặc định, chỉ nhận quyền theo nhóm.
    role text NOT NULL CHECK (role IN ('owner','admin','editor','viewer','member')),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (org_id, user_id)
);
CREATE INDEX memberships_user ON memberships(user_id);

CREATE TABLE projects (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    name text NOT NULL,
    description text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (org_id, name)
);

CREATE TABLE groups (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    name text NOT NULL,
    UNIQUE (org_id, name)
);
CREATE TABLE group_members (
    group_id uuid NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    PRIMARY KEY (group_id, user_id)
);
CREATE TABLE group_grants (
    group_id uuid NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('admin','editor','viewer')),
    PRIMARY KEY (group_id, project_id)
);

CREATE TABLE sessions (
    token_hash bytea PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    ip text NOT NULL DEFAULT '',
    user_agent text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT now(),
    expires_at timestamptz NOT NULL
);
CREATE INDEX sessions_user ON sessions(user_id);

CREATE TABLE api_tokens (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name text NOT NULL,
    prefix text NOT NULL,
    token_hash bytea NOT NULL UNIQUE,
    scope text NOT NULL CHECK (scope IN ('read','write')),
    expires_at timestamptz,
    last_used_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE password_links (
    token_hash bytea PRIMARY KEY,
    user_id uuid NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    expires_at timestamptz NOT NULL
);

CREATE TABLE ingest_keys (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name text NOT NULL,
    -- 'rum' là khóa công khai nhúng trong trình duyệt, chỉ ghi được dữ liệu RUM.
    kind text NOT NULL CHECK (kind IN ('ingest','rum')),
    prefix text NOT NULL,
    key_hash bytea NOT NULL UNIQUE,
    public_key text,
    allowed_origins text[] NOT NULL DEFAULT '{}',
    last_used_at timestamptz,
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE plans (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    product text NOT NULL CHECK (product IN ('platform','metric','log','synthetic','apm')),
    code text NOT NULL UNIQUE,
    name text NOT NULL,
    price_vnd bigint,
    quotas jsonb NOT NULL DEFAULT '{}',
    features jsonb NOT NULL DEFAULT '[]',
    recommended boolean NOT NULL DEFAULT false,
    active boolean NOT NULL DEFAULT true,
    sort int NOT NULL DEFAULT 0
);
CREATE TABLE reseller_prices (
    reseller_id uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    plan_id uuid NOT NULL REFERENCES plans(id) ON DELETE CASCADE,
    price_vnd bigint NOT NULL CHECK (price_vnd >= 0),
    PRIMARY KEY (reseller_id, plan_id)
);
CREATE TABLE subscriptions (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    plan_id uuid NOT NULL REFERENCES plans(id),
    status text NOT NULL CHECK (status IN ('pending','active','suspended','cancelled')),
    price_override bigint CHECK (price_override >= 0),
    quotas_override jsonb NOT NULL DEFAULT '{}',
    note text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT now(),
    started_at timestamptz,
    period_end timestamptz,
    auto_renew boolean NOT NULL DEFAULT true
);
CREATE INDEX subscriptions_org ON subscriptions(org_id);

CREATE SEQUENCE invoice_seq;
CREATE TABLE invoices (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    number text NOT NULL UNIQUE,
    org_id uuid NOT NULL REFERENCES orgs(id),
    status text NOT NULL DEFAULT 'unpaid' CHECK (status IN ('unpaid','paid','void')),
    subtotal_vnd bigint NOT NULL,
    vat_percent numeric(5,2) NOT NULL,
    vat_vnd bigint NOT NULL,
    total_vnd bigint NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    due_at timestamptz NOT NULL,
    paid_at timestamptz,
    payment_ref text NOT NULL DEFAULT ''
);
CREATE INDEX invoices_org ON invoices(org_id, created_at DESC);
CREATE TABLE invoice_items (
    id bigserial PRIMARY KEY,
    invoice_id uuid NOT NULL REFERENCES invoices(id) ON DELETE CASCADE,
    subscription_id uuid REFERENCES subscriptions(id) ON DELETE SET NULL,
    description text NOT NULL,
    period_start timestamptz NOT NULL,
    period_end timestamptz NOT NULL,
    list_vnd bigint NOT NULL,
    amount_vnd bigint NOT NULL,
    UNIQUE (subscription_id, period_start)
);

CREATE TABLE usage_daily (
    org_id uuid NOT NULL REFERENCES orgs(id) ON DELETE CASCADE,
    project_id uuid NOT NULL,
    day date NOT NULL,
    kind text NOT NULL,
    amount bigint NOT NULL DEFAULT 0,
    PRIMARY KEY (org_id, project_id, day, kind)
);

CREATE TABLE hosts (
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name text NOT NULL,
    meta jsonb NOT NULL DEFAULT '{}',
    first_seen timestamptz NOT NULL DEFAULT now(),
    last_seen timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, name)
);
CREATE TABLE metric_catalog (
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name text NOT NULL,
    unit text NOT NULL DEFAULT '',
    kind text NOT NULL DEFAULT 'gauge',
    description text NOT NULL DEFAULT '',
    last_seen timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, name)
);
CREATE TABLE log_sources (
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name text NOT NULL,
    last_seen timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (project_id, name)
);

CREATE TABLE locations (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    org_id uuid REFERENCES orgs(id) ON DELETE CASCADE, -- NULL: vị trí công cộng
    name text NOT NULL,
    region text NOT NULL DEFAULT '',
    token_hash bytea NOT NULL UNIQUE,
    enabled boolean NOT NULL DEFAULT true,
    version text NOT NULL DEFAULT '',
    last_seen timestamptz,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE checks (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name text NOT NULL,
    kind text NOT NULL,
    target text NOT NULL,
    spec_enc bytea NOT NULL, -- mã hóa vì header/body có thể chứa bí mật
    interval_secs int NOT NULL CHECK (interval_secs >= 10),
    timeout_ms int NOT NULL DEFAULT 10000 CHECK (timeout_ms BETWEEN 500 AND 60000),
    retries int NOT NULL DEFAULT 1 CHECK (retries BETWEEN 0 AND 5),
    retry_delay_ms int NOT NULL DEFAULT 1000 CHECK (retry_delay_ms BETWEEN 0 AND 30000),
    enabled boolean NOT NULL DEFAULT true,
    run_seq bigint NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX checks_project ON checks(project_id);
CREATE TABLE check_locations (
    check_id uuid NOT NULL REFERENCES checks(id) ON DELETE CASCADE,
    location_id uuid NOT NULL REFERENCES locations(id) ON DELETE CASCADE,
    last_at timestamptz,
    ok boolean,
    error text NOT NULL DEFAULT '',
    duration_ms double precision,
    cert_days_left int,
    fail_count int NOT NULL DEFAULT 0,
    failing_since timestamptz,
    PRIMARY KEY (check_id, location_id)
);
CREATE INDEX check_locations_loc ON check_locations(location_id);

CREATE TABLE channels (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name text NOT NULL,
    kind text NOT NULL CHECK (kind IN ('email','sms','slack','webhook')),
    config_enc bytea NOT NULL,
    summary text NOT NULL DEFAULT '',
    enabled boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE alert_rules (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name text NOT NULL,
    kind text NOT NULL CHECK (kind IN ('metric','host_down','log','apm','check','rum','slo')),
    config jsonb NOT NULL,
    severity text NOT NULL CHECK (severity IN ('critical','warning','info')),
    for_secs int NOT NULL DEFAULT 0 CHECK (for_secs BETWEEN 0 AND 86400),
    renotify_secs int NOT NULL DEFAULT 0 CHECK (renotify_secs >= 0),
    notify_resolved boolean NOT NULL DEFAULT true,
    message text NOT NULL DEFAULT '',
    enabled boolean NOT NULL DEFAULT true,
    last_eval_at timestamptz,
    last_error text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE rule_channels (
    rule_id uuid NOT NULL REFERENCES alert_rules(id) ON DELETE CASCADE,
    channel_id uuid NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    PRIMARY KEY (rule_id, channel_id)
);
CREATE TABLE incidents (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    rule_id uuid REFERENCES alert_rules(id) ON DELETE SET NULL,
    group_key text NOT NULL DEFAULT '',
    title text NOT NULL,
    detail text NOT NULL DEFAULT '',
    severity text NOT NULL,
    status text NOT NULL DEFAULT 'open' CHECK (status IN ('open','ack','resolved')),
    value double precision,
    opened_at timestamptz NOT NULL DEFAULT now(),
    acked_at timestamptz,
    acked_by text,
    resolved_at timestamptz,
    last_notified_at timestamptz
);
CREATE INDEX incidents_project ON incidents(project_id, opened_at DESC);
CREATE UNIQUE INDEX incidents_live ON incidents(rule_id, group_key) WHERE status <> 'resolved';
CREATE TABLE incident_events (
    id bigserial PRIMARY KEY,
    incident_id uuid NOT NULL REFERENCES incidents(id) ON DELETE CASCADE,
    at timestamptz NOT NULL DEFAULT now(),
    kind text NOT NULL,
    actor text NOT NULL DEFAULT '',
    message text NOT NULL DEFAULT ''
);
CREATE TABLE alert_states (
    rule_id uuid NOT NULL REFERENCES alert_rules(id) ON DELETE CASCADE,
    group_key text NOT NULL,
    state text NOT NULL CHECK (state IN ('ok','pending','firing')),
    value double precision,
    since timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (rule_id, group_key)
);
CREATE TABLE notifications (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    channel_id uuid NOT NULL REFERENCES channels(id) ON DELETE CASCADE,
    incident_id uuid REFERENCES incidents(id) ON DELETE CASCADE,
    event text NOT NULL,
    payload jsonb NOT NULL,
    status text NOT NULL DEFAULT 'queued' CHECK (status IN ('queued','sent','failed')),
    attempts int NOT NULL DEFAULT 0,
    next_at timestamptz NOT NULL DEFAULT now(),
    error text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT now(),
    sent_at timestamptz
);
CREATE INDEX notifications_due ON notifications(next_at) WHERE status = 'queued';
CREATE INDEX notifications_project ON notifications(project_id, created_at DESC);
CREATE TABLE silences (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    rule_id uuid REFERENCES alert_rules(id) ON DELETE CASCADE,
    group_match text NOT NULL DEFAULT '',
    reason text NOT NULL DEFAULT '',
    starts_at timestamptz NOT NULL,
    ends_at timestamptz NOT NULL,
    created_by text NOT NULL DEFAULT '',
    CHECK (ends_at > starts_at)
);

CREATE TABLE dashboards (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name text NOT NULL,
    description text NOT NULL DEFAULT '',
    widgets jsonb NOT NULL DEFAULT '[]',
    updated_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE pipelines (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name text NOT NULL,
    position int NOT NULL DEFAULT 0,
    filter text NOT NULL DEFAULT '',
    processors jsonb NOT NULL DEFAULT '[]',
    enabled boolean NOT NULL DEFAULT true
);
CREATE TABLE field_mappings (
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    field text NOT NULL,
    format text NOT NULL,
    label text NOT NULL DEFAULT '',
    PRIMARY KEY (project_id, field)
);
CREATE TABLE slos (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name text NOT NULL,
    source jsonb NOT NULL,
    target_percent double precision NOT NULL CHECK (target_percent > 0 AND target_percent < 100),
    window_days int NOT NULL CHECK (window_days BETWEEN 1 AND 90),
    created_at timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE archive_configs (
    project_id uuid PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
    enabled boolean NOT NULL DEFAULT true,
    endpoint text NOT NULL,
    region text NOT NULL,
    bucket text NOT NULL,
    prefix text NOT NULL DEFAULT '',
    credentials_enc bytea NOT NULL,
    archived_until timestamptz NOT NULL DEFAULT date_trunc('hour', now()),
    last_error text NOT NULL DEFAULT ''
);
CREATE TABLE archive_files (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    hour timestamptz NOT NULL,
    object_key text NOT NULL,
    row_count bigint NOT NULL,
    byte_count bigint NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (project_id, object_key)
);
CREATE TABLE rehydrations (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    from_ts timestamptz NOT NULL,
    to_ts timestamptz NOT NULL,
    query text NOT NULL DEFAULT '',
    keep_days int NOT NULL DEFAULT 3 CHECK (keep_days BETWEEN 1 AND 30),
    status text NOT NULL DEFAULT 'queued' CHECK (status IN ('queued','running','done','failed')),
    row_count bigint NOT NULL DEFAULT 0,
    error text NOT NULL DEFAULT '',
    created_by text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT now(),
    finished_at timestamptz
);

CREATE TABLE settings (key text PRIMARY KEY, value jsonb, value_enc bytea);
CREATE TABLE audit_logs (
    id bigserial PRIMARY KEY,
    at timestamptz NOT NULL DEFAULT now(),
    org_id uuid,
    user_id uuid,
    actor text NOT NULL DEFAULT '',
    ip text NOT NULL DEFAULT '',
    action text NOT NULL,
    target text NOT NULL DEFAULT '',
    detail jsonb NOT NULL DEFAULT '{}'
);
CREATE INDEX audit_org ON audit_logs(org_id, id DESC);

-- Bảng giá công bố trên hitechcloud.vn (chưa gồm VAT). -1 nghĩa là không giới hạn.
INSERT INTO plans(product, code, name, price_vnd, recommended, sort, quotas, features) VALUES
('platform','platform-start','vMonitor Start',490000,false,1,
 '{"checks":10,"hosts":5,"metrics":50,"log_gb":0,"log_sources":0,"alert_rules":10,"users":3,"locations":2,"min_interval_secs":300,"retention_metric":7,"retention_check":7}',
 '["HTTP/HTTPS, TCP và Ping checks","Dashboard metric cơ bản","Cảnh báo qua Email và Webhook","Tối đa 3 tài khoản vận hành"]'),
('platform','platform-growth','vMonitor Growth',1490000,true,2,
 '{"checks":50,"hosts":25,"metrics":250,"log_gb":100,"log_sources":50,"alert_rules":50,"users":10,"locations":5,"min_interval_secs":60,"retention_metric":15,"retention_check":15,"retention_log":15,"sms":1,"slack":1,"private_locations":2}',
 '["Metric và Log trên cùng dashboard","Cảnh báo qua Email, SMS, Slack và Webhook","Theo dõi website, API và server","Tối đa 10 tài khoản vận hành"]'),
('platform','platform-pro','vMonitor Pro',3990000,false,3,
 '{"checks":150,"hosts":75,"metrics":1000,"log_gb":500,"log_sources":200,"alert_rules":150,"users":50,"locations":10,"min_interval_secs":30,"retention_metric":30,"retention_check":30,"retention_log":30,"sms":1,"slack":1,"private_locations":10,"scenario":1,"pipeline":1,"iam_groups":1,"custom_dashboards":1,"archive":1,"rehydrate":1,"slo":1,"advanced_alerts":1}',
 '["Synthetic Monitoring theo kịch bản","Log Pipeline parse và refine dữ liệu","IAM theo nhóm, vai trò và dự án","Dashboard tùy chỉnh cho nhiều đội"]'),
('platform','platform-enterprise','vMonitor Enterprise',NULL,false,4,
 '{"checks":-1,"hosts":-1,"metrics":-1,"log_gb":-1,"log_sources":-1,"alert_rules":-1,"users":-1,"locations":-1,"min_interval_secs":10,"retention_metric":90,"retention_check":90,"retention_log":90,"retention_trace":30,"spans_million":-1,"rum_events_million":-1,"sms":1,"slack":1,"private_locations":-1,"scenario":1,"pipeline":1,"iam_groups":1,"custom_dashboards":1,"archive":1,"rehydrate":1,"slo":1,"advanced_alerts":1}',
 '["Giám sát cloud, hybrid và on-premise","Data Mapping nâng cao theo dữ liệu đặc thù","Tích hợp hệ thống thông báo và ITSM","Tư vấn kiến trúc observability riêng"]'),
('metric','metric-start','Metric Start',390000,false,1,
 '{"metrics":50,"hosts":5,"checks":10,"alert_rules":10,"users":3,"locations":2,"min_interval_secs":300,"retention_metric":7,"retention_check":7}',
 '["Dashboard metric cơ bản","Cảnh báo qua Email và Webhook","Giám sát CPU, RAM, Disk, Network","Phù hợp website và server nhỏ"]'),
('metric','metric-growth','Metric Growth',990000,true,2,
 '{"metrics":250,"hosts":25,"checks":50,"alert_rules":50,"users":10,"locations":5,"min_interval_secs":60,"retention_metric":15,"retention_check":15,"sms":1,"slack":1,"custom_dashboards":1}',
 '["Dashboard tùy chỉnh theo nhóm dịch vụ","Cảnh báo Email, SMS, Slack và Webhook","Metric Agent cho cloud và on-premise","Theo dõi website, API và application"]'),
('metric','metric-pro','Metric Pro',2490000,false,3,
 '{"metrics":1000,"hosts":100,"checks":150,"alert_rules":150,"users":50,"locations":10,"min_interval_secs":30,"retention_metric":30,"retention_check":30,"sms":1,"slack":1,"custom_dashboards":1,"scenario":1,"iam_groups":1,"advanced_alerts":1,"slo":1}',
 '["Synthetic Monitoring theo kịch bản","Phân quyền dashboard theo đội vận hành","Quy tắc cảnh báo nâng cao","Báo cáo hiệu suất và tối ưu tài nguyên"]'),
('metric','metric-enterprise','Metric Enterprise',NULL,false,4,
 '{"metrics":-1,"hosts":-1,"checks":-1,"alert_rules":-1,"users":-1,"locations":-1,"min_interval_secs":10,"retention_metric":90,"retention_check":90,"sms":1,"slack":1,"custom_dashboards":1,"scenario":1,"iam_groups":1,"advanced_alerts":1,"slo":1,"private_locations":-1}',
 '["Giám sát hybrid cloud và multi-cloud","Thiết kế dashboard theo KPI doanh nghiệp","Tích hợp hệ thống cảnh báo nội bộ","SLA và hỗ trợ triển khai theo yêu cầu"]'),
('log','log-start','Log Start',590000,false,1,
 '{"log_gb":50,"log_sources":10,"alert_rules":10,"users":3,"retention_log":7}',
 '["Log Search cơ bản","Dashboard tổng quan","Thông báo Email và Webhook","Phù hợp server và ứng dụng nhỏ"]'),
('log','log-growth','Log Growth',1490000,true,2,
 '{"log_gb":250,"log_sources":50,"alert_rules":50,"users":10,"retention_log":15,"sms":1,"slack":1,"archive":1,"pipeline":1}',
 '["Log Search nâng cao","Lưu trữ dài hạn trên vStorage","Thông báo Email, SMS, Slack và Webhook","Phù hợp team DevOps đang tăng trưởng"]'),
('log','log-pro','Log Pro',3990000,false,3,
 '{"log_gb":1000,"log_sources":200,"alert_rules":150,"users":50,"retention_log":30,"sms":1,"slack":1,"archive":1,"rehydrate":1,"pipeline":1,"iam_groups":1,"custom_dashboards":1,"advanced_alerts":1}',
 '["Phân tích log đa ứng dụng","Nạp lại dữ liệu từ vStorage","Phân quyền workspace theo nhóm","Phù hợp hệ thống sản xuất quy mô lớn"]'),
('log','log-enterprise','Log Enterprise',NULL,false,4,
 '{"log_gb":-1,"log_sources":-1,"alert_rules":-1,"users":-1,"retention_log":90,"sms":1,"slack":1,"archive":1,"rehydrate":1,"pipeline":1,"iam_groups":1,"custom_dashboards":1,"advanced_alerts":1}',
 '["Thiết kế pipeline log riêng","Tích hợp SIEM và hệ thống nội bộ","Chính sách lưu trữ theo tuân thủ","SLA và hỗ trợ triển khai theo yêu cầu"]'),
('synthetic','synthetic-start','Synthetic Start',390000,false,1,
 '{"checks":25,"locations":2,"min_interval_secs":300,"retention_check":7,"alert_rules":10,"users":3}',
 '["Kiểm tra Ping, TCP và HTTP(s)","Dashboard uptime cơ bản","Cảnh báo qua Email và Webhook","Phù hợp website và API nhỏ"]'),
('synthetic','synthetic-growth','Synthetic Growth',990000,true,2,
 '{"checks":100,"locations":5,"min_interval_secs":60,"retention_check":15,"alert_rules":50,"users":10,"sms":1,"slack":1,"private_locations":2}',
 '["Giám sát public và private endpoint","Thông báo Email, SMS, Slack và Webhook","Phân tích latency và network timing","Phù hợp team vận hành đang tăng trưởng"]'),
('synthetic','synthetic-pro','Synthetic Pro',2490000,false,3,
 '{"checks":300,"locations":10,"min_interval_secs":30,"retention_check":30,"alert_rules":150,"users":50,"sms":1,"slack":1,"private_locations":10,"slo":1,"scenario":1,"advanced_alerts":1}',
 '["Private location cho hệ thống nội bộ","Báo cáo SLO/SLA theo dịch vụ","Rule cảnh báo nâng cao","Phù hợp hệ thống sản xuất quan trọng"]'),
('synthetic','synthetic-enterprise','Synthetic Enterprise',NULL,false,4,
 '{"checks":-1,"locations":-1,"min_interval_secs":10,"retention_check":90,"alert_rules":-1,"users":-1,"sms":1,"slack":1,"private_locations":-1,"slo":1,"scenario":1,"advanced_alerts":1}',
 '["Thiết kế kịch bản giám sát riêng","Tích hợp quy trình vận hành nội bộ","Theo dõi đa vùng và hybrid cloud","SLA và hỗ trợ triển khai theo yêu cầu"]'),
('apm','apm-enterprise','vAPM',NULL,false,1,
 '{"spans_million":100,"rum_events_million":10,"retention_trace":15,"metrics":500,"hosts":25,"log_gb":50,"log_sources":50,"retention_metric":15,"retention_log":15,"alert_rules":50,"users":20,"sms":1,"slack":1,"slo":1,"advanced_alerts":1,"custom_dashboards":1}',
 '["Distributed tracing và service map","Gom nhóm lỗi đến mức code","Browser và Mobile monitoring","Liên kết trace với log","Giá theo khảo sát"]');
