<p align="center"><img src="images/banner-en.png" alt="vMonitor Platform"></p>

# vMonitor Platform: showcase

**English** · [Tiếng Việt](SHOWCASE.vi.md) · [Back to README](../../README.md)

Metrics, logs, uptime checks and traces in one console, with alerts and a reseller billing side.

Download: [PowerPoint](vmonitor-platform-en.pptx) · [PDF](vmonitor-platform-en.pdf)

## Why one platform for monitoring

| Before | With this project |
| --- | --- |
| Graphs, logs and traces sit in different tools | An incident links to the host, its logs and the slow service in one console |
| Alerts go to a channel nobody reads | Escalation follows an on-call schedule until someone acknowledges |
| Customers ask for their own view | Each organisation has projects, members and its own status pages |

## What it can do

<img src="images/features-en.png" alt="Metrics; Logs; Synthetic checks; vAPM; Alerting; Business side">

## Screenshots

**Project overview, sample data**

<img src="../../docs/presentation/images/shot-overview.png" alt="Project overview, sample data">

**A dashboard with metrics and recent error logs**

<img src="../../docs/presentation/images/shot-dashboards.png" alt="A dashboard with metrics and recent error logs">

**Service map built from traces**

<img src="../../docs/presentation/images/shot-map.png" alt="Service map built from traces">

**One service: rate, errors, latency**

<img src="../../docs/presentation/images/shot-service.png" alt="One service: rate, errors, latency">

**Real user monitoring**

<img src="../../docs/presentation/images/shot-rum.png" alt="Real user monitoring">

## From a signal to a person

<img src="images/flow-en.png" alt="Data arrives → Server checks and stores → Rules are evaluated → Incident opens → On-call person is notified">

## How the code is organised

| Part | What it does |
| --- | --- |
| crates/common | Shared data types |
| crates/server | API, data intake, alerts and workers; the console is in web/ and needs no build step |
| crates/agent | Collects system metrics, log files, syslog and Prometheus targets |
| crates/probe | Runs checks from one location |
| scripts/demo.py | Sample data for a test environment |
| tests | End-to-end tests (e2e.py) and interface tests (ui.cjs) |

## Try it with Docker

1. Install Docker with Compose and fill in three secrets in .env
2. Start the stack and create the first administrator
3. Load sample data with scripts/demo.py on a test installation
4. Install the agent on one server or send OTLP data

```bash
# fill in VM_MASTER_KEY, POSTGRES_PASSWORD, CLICKHOUSE_PASSWORD
cp .env.example .env
docker compose up -d

# first administrator, password of 10 characters or more
VM_ADMIN_PASSWORD='your-password' docker compose run --rm \
  -e VM_ADMIN_PASSWORD server create-admin \
  --email admin@example.vn

# then open http://localhost:8080
```

## Good to know

- **Interface in Vietnamese.** The console and the documents are in Vietnamese.
- **Some plan quotas are proposals.** Check quotas and prices in the plans before selling them.
- **Images have their own access rules.** Access to the repository does not give access to ghcr.io. Use --build to build from source.

## Deck preview

[<img src="images/deck-en.png" alt="Deck preview">](vmonitor-platform-en.pdf)
