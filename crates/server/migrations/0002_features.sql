-- REST API: token có thể giới hạn trong một dự án.
ALTER TABLE api_tokens ADD COLUMN project_id uuid REFERENCES projects(id) ON DELETE CASCADE;

ALTER TABLE channels DROP CONSTRAINT channels_kind_check;
ALTER TABLE channels ADD CONSTRAINT channels_kind_check
    CHECK (kind IN ('email','sms','slack','webhook','teams','telegram','discord','google_chat','pagerduty'));
ALTER TABLE alert_rules DROP CONSTRAINT alert_rules_kind_check;
ALTER TABLE alert_rules ADD CONSTRAINT alert_rules_kind_check
    CHECK (kind IN ('metric','host_down','log','apm','check','rum','slo','heartbeat'));

-- Tác vụ định kỳ tự báo về; quá hạn nghĩa là không chạy.
CREATE TABLE heartbeats (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name text NOT NULL,
    key_hash bytea NOT NULL UNIQUE,
    key_enc bytea NOT NULL,
    period_secs int NOT NULL CHECK (period_secs BETWEEN 60 AND 2678400),
    grace_secs int NOT NULL DEFAULT 300 CHECK (grace_secs BETWEEN 30 AND 604800),
    enabled boolean NOT NULL DEFAULT true,
    last_ping_at timestamptz,
    last_ok_at timestamptz,
    started_at timestamptz,
    failed boolean NOT NULL DEFAULT false,
    last_duration_ms bigint,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (project_id, name)
);
CREATE TABLE heartbeat_pings (
    id bigserial PRIMARY KEY,
    heartbeat_id uuid NOT NULL REFERENCES heartbeats(id) ON DELETE CASCADE,
    at timestamptz NOT NULL DEFAULT now(),
    kind text NOT NULL CHECK (kind IN ('ok','start','fail')),
    duration_ms bigint,
    note text NOT NULL DEFAULT ''
);
CREATE INDEX heartbeat_pings_hb ON heartbeat_pings(heartbeat_id, id DESC);

-- Lịch trực và chính sách leo thang.
CREATE TABLE oncall_schedules (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name text NOT NULL,
    starts_at timestamptz NOT NULL,
    rotation_secs int NOT NULL CHECK (rotation_secs BETWEEN 3600 AND 7776000),
    members jsonb NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (project_id, name)
);
CREATE TABLE oncall_overrides (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    schedule_id uuid NOT NULL REFERENCES oncall_schedules(id) ON DELETE CASCADE,
    member jsonb NOT NULL,
    starts_at timestamptz NOT NULL,
    ends_at timestamptz NOT NULL,
    CHECK (ends_at > starts_at)
);
CREATE TABLE escalation_policies (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name text NOT NULL,
    steps jsonb NOT NULL,
    repeats int NOT NULL DEFAULT 0 CHECK (repeats BETWEEN 0 AND 10),
    UNIQUE (project_id, name)
);
ALTER TABLE alert_rules ADD COLUMN policy_id uuid REFERENCES escalation_policies(id) ON DELETE SET NULL;
ALTER TABLE incidents ADD COLUMN escalation_step int NOT NULL DEFAULT 0;
ALTER TABLE incidents ADD COLUMN next_escalation_at timestamptz;
CREATE INDEX incidents_escalation ON incidents(next_escalation_at) WHERE status = 'open' AND next_escalation_at IS NOT NULL;
-- Thông báo gửi thẳng cho người trực thì không có kênh, đích nằm trong target.
ALTER TABLE notifications ALTER COLUMN channel_id DROP NOT NULL;
ALTER TABLE notifications ADD COLUMN target jsonb;
ALTER TABLE notifications ADD CONSTRAINT notifications_dest CHECK ((channel_id IS NULL) <> (target IS NULL));

-- Trang trạng thái công khai.
CREATE TABLE status_pages (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    slug text NOT NULL UNIQUE CHECK (slug ~ '^[a-z0-9][a-z0-9-]{2,48}[a-z0-9]$'),
    title text NOT NULL,
    description text NOT NULL DEFAULT '',
    published boolean NOT NULL DEFAULT false,
    components jsonb NOT NULL DEFAULT '[]',
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE status_posts (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    page_id uuid NOT NULL REFERENCES status_pages(id) ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('incident','maintenance')),
    title text NOT NULL,
    impact text NOT NULL DEFAULT 'minor' CHECK (impact IN ('none','minor','major')),
    status text NOT NULL CHECK (status IN ('investigating','identified','monitoring','resolved','scheduled','in_progress','completed')),
    starts_at timestamptz NOT NULL DEFAULT now(),
    ends_at timestamptz,
    updates jsonb NOT NULL DEFAULT '[]'
);
CREATE INDEX status_posts_page ON status_posts(page_id, starts_at DESC);

-- Mốc sự kiện hiển thị trên biểu đồ: triển khai, đổi cấu hình, ghi chú.
CREATE TABLE events (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    at timestamptz NOT NULL DEFAULT now(),
    kind text NOT NULL CHECK (kind IN ('deploy','config','note')),
    title text NOT NULL,
    text text NOT NULL DEFAULT '',
    service text NOT NULL DEFAULT '',
    version text NOT NULL DEFAULT '',
    url text NOT NULL DEFAULT '',
    created_by text NOT NULL DEFAULT ''
);
CREATE INDEX events_project ON events(project_id, at DESC);

CREATE TABLE saved_views (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    kind text NOT NULL CHECK (kind IN ('logs','traces','metric')),
    name text NOT NULL,
    params jsonb NOT NULL DEFAULT '{}',
    created_by text NOT NULL DEFAULT '',
    UNIQUE (project_id, kind, name)
);

CREATE TABLE dashboard_shares (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    dashboard_id uuid NOT NULL REFERENCES dashboards(id) ON DELETE CASCADE,
    token_hash bytea NOT NULL UNIQUE,
    prefix text NOT NULL,
    expires_at timestamptz,
    created_by text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL DEFAULT now()
);

-- Metric sinh từ log.
CREATE TABLE log_metrics (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name text NOT NULL,
    query text NOT NULL DEFAULT '',
    field text NOT NULL DEFAULT '',
    agg text NOT NULL CHECK (agg IN ('count','sum','avg','max')),
    group_by text[] NOT NULL DEFAULT '{}',
    unit text NOT NULL DEFAULT '',
    enabled boolean NOT NULL DEFAULT true,
    UNIQUE (project_id, name)
);

CREATE TABLE reports (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    name text NOT NULL,
    freq text NOT NULL CHECK (freq IN ('daily','weekly','monthly')),
    emails text[] NOT NULL,
    enabled boolean NOT NULL DEFAULT true,
    next_at timestamptz NOT NULL,
    last_at timestamptz,
    last_error text NOT NULL DEFAULT ''
);
