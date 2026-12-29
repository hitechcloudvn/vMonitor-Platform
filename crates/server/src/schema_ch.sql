CREATE TABLE IF NOT EXISTS metrics (
    project_id UUID,
    name LowCardinality(String),
    host LowCardinality(String),
    service LowCardinality(String),
    series UInt64,
    labels Map(LowCardinality(String), String),
    kind LowCardinality(String),
    ts DateTime64(3, 'UTC') CODEC(DoubleDelta, ZSTD(1)),
    value Float64 CODEC(Gorilla, ZSTD(1)),
    expires DateTime('UTC')
) ENGINE = MergeTree PARTITION BY toDate(ts)
ORDER BY (project_id, name, series, ts)
TTL expires DELETE;

CREATE TABLE IF NOT EXISTS logs (
    project_id UUID,
    ts DateTime64(3, 'UTC') CODEC(DoubleDelta, ZSTD(1)),
    id UUID,
    level LowCardinality(String),
    level_num UInt8,
    source LowCardinality(String),
    host LowCardinality(String),
    service LowCardinality(String),
    body String CODEC(ZSTD(3)),
    attrs Map(LowCardinality(String), String) CODEC(ZSTD(3)),
    trace_id String,
    span_id String,
    pattern UInt64,
    rehydration Nullable(UUID),
    expires DateTime('UTC'),
    INDEX body_ngram lower(body) TYPE ngrambf_v1(4, 32768, 3, 0) GRANULARITY 1,
    INDEX trace_bf trace_id TYPE bloom_filter(0.01) GRANULARITY 1
) ENGINE = MergeTree PARTITION BY toDate(ts)
ORDER BY (project_id, ts, id)
TTL expires DELETE;

CREATE TABLE IF NOT EXISTS spans (
    project_id UUID,
    start DateTime64(6, 'UTC') CODEC(DoubleDelta, ZSTD(1)),
    duration_us UInt64,
    trace_id String,
    span_id String,
    parent_id String,
    service LowCardinality(String),
    name LowCardinality(String),
    kind LowCardinality(String),
    error UInt8,
    status_message String,
    http_status UInt16,
    peer LowCardinality(String),
    peer_type LowCardinality(String),
    is_entry UInt8,
    attrs Map(LowCardinality(String), String) CODEC(ZSTD(3)),
    resource Map(LowCardinality(String), String) CODEC(ZSTD(3)),
    events String CODEC(ZSTD(3)),
    expires DateTime('UTC'),
    INDEX trace_bf trace_id TYPE bloom_filter(0.01) GRANULARITY 1
) ENGINE = MergeTree PARTITION BY toDate(start)
ORDER BY (project_id, service, start)
TTL expires DELETE;

CREATE TABLE IF NOT EXISTS errors (
    project_id UUID,
    ts DateTime64(3, 'UTC'),
    fingerprint UInt64,
    origin LowCardinality(String),
    service LowCardinality(String),
    type String,
    message String,
    stack String CODEC(ZSTD(3)),
    operation String,
    trace_id String,
    span_id String,
    release LowCardinality(String),
    expires DateTime('UTC')
) ENGINE = MergeTree PARTITION BY toDate(ts)
ORDER BY (project_id, fingerprint, ts)
TTL expires DELETE;

CREATE TABLE IF NOT EXISTS rum (
    project_id UUID,
    ts DateTime64(3, 'UTC'),
    app LowCardinality(String),
    platform LowCardinality(String),
    release LowCardinality(String),
    kind LowCardinality(String),
    name String,
    value Float64,
    page String,
    session String,
    browser LowCardinality(String),
    os LowCardinality(String),
    device LowCardinality(String),
    status UInt16,
    trace_id String,
    attrs Map(LowCardinality(String), String),
    expires DateTime('UTC')
) ENGINE = MergeTree PARTITION BY toDate(ts)
ORDER BY (project_id, app, kind, ts)
TTL expires DELETE;

CREATE TABLE IF NOT EXISTS check_results (
    project_id UUID,
    check_id UUID,
    location_id UUID,
    run_id UUID,
    ts DateTime64(3, 'UTC'),
    ok UInt8,
    duration_ms Float64,
    dns_ms Float64,
    connect_ms Float64,
    tls_ms Float64,
    ttfb_ms Float64,
    download_ms Float64,
    status UInt16,
    error String,
    resolved_ip String,
    attempts UInt8,
    steps String,
    expires DateTime('UTC')
) ENGINE = ReplacingMergeTree PARTITION BY toDate(ts)
ORDER BY (project_id, check_id, ts, location_id, run_id)
TTL expires DELETE;
