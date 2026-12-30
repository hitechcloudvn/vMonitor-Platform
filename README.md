<p align="center"><img src="docs/presentation/images/banner-en.png" alt="vMonitor Platform: Metrics, logs, uptime checks and traces in one console, with alerts and a reseller billing side"></p>

# vMonitor Platform

**English** · [Tiếng Việt](README.vi.md)

vMonitor Platform watches servers, logs, websites and applications. One Rust server provides the console, the REST API and every data intake: a Linux agent, OpenTelemetry, Prometheus and syslog. Metrics, logs and traces are stored in ClickHouse; accounts and settings in PostgreSQL. It also has what a provider needs to sell monitoring: resellers, plans, quotas, invoices and private branding.

**Showcase**: [features, flow, components](docs/presentation/SHOWCASE.md) · **Overview deck**: [PowerPoint](docs/presentation/vmonitor-platform-en.pptx), [PDF](docs/presentation/vmonitor-platform-en.pdf)

<p align="center"><img src="docs/presentation/images/features-en.png" alt="What it can do: Metrics; Logs; Synthetic checks; vAPM; Alerting; Business side"></p>

<p align="center">
<img src="docs/presentation/images/shot-overview.png" width="32%" alt="Project overview, sample data">
<img src="docs/presentation/images/shot-dashboards.png" width="32%" alt="A dashboard with metrics and recent error logs">
<img src="docs/presentation/images/shot-map.png" width="32%" alt="Service map built from traces">
<img src="docs/presentation/images/shot-service.png" width="32%" alt="One service: rate, errors, latency">
<img src="docs/presentation/images/shot-rum.png" width="32%" alt="Real user monitoring">
</p>

## How it works

<p align="center"><img src="docs/presentation/images/flow-en.png" alt="Data arrives → Server checks and stores → Rules are evaluated → Incident opens → On-call person is notified"></p>

## Products

| Product | What it does |
|---|---|
| **Metric** | Linux agent, OpenTelemetry, Prometheus; dashboards, metric explorer, deployment marks |
| **Log** | Search, live tail, pattern grouping, pipelines (JSON, Grok, regex, data masking), metrics from logs, archive to vStorage or S3 and reload |
| **Synthetic** | HTTP, TCP, ping, SSL certificates, broken links, multi-step scripts; private locations; heartbeats; SLOs; status pages |
| **vAPM** | Traces, service map, error groups, real user monitoring |
| **Alerting** | Threshold, anomaly and SLO rules; escalation by on-call schedule; email, SMS, Slack, Teams, Telegram, Discord, Google Chat, PagerDuty, webhook |
| **Business** | Platform administration, resellers, customers; plans, quotas, invoices, private branding |

## Try it

You need Docker with Compose. Copy the configuration and fill in `VM_MASTER_KEY`, `POSTGRES_PASSWORD` and `CLICKHOUSE_PASSWORD`:

```bash
cp .env.example .env
```

```bash
docker compose up -d
```

Create the first administrator. Replace the email and the password, which needs at least 10 characters:

```bash
VM_ADMIN_PASSWORD='your-password' docker compose run --rm -e VM_ADMIN_PASSWORD server create-admin --email admin@example.vn
```

Open http://localhost:8080. The image on ghcr.io has its own access rules, separate from the repository. If you cannot pull it, run `docker compose up -d --build` to build it from source.

## Documentation

These documents are in Vietnamese.

- [Deployment and operation](docs/trien-khai.md)
- [REST API](docs/rest-api.md)
- [Sending data](docs/gui-du-lieu.md)
- [Architecture and design decisions](docs/kien-truc.md)
- [Changelog](CHANGELOG.md)

## Development

```
crates/common   shared data types
crates/server   API, data intake, alerts, workers; console in web/ (no build step)
crates/agent    collects system metrics, reads logs, syslog, Prometheus
crates/probe    runs checks from one location
scripts/demo.py sample data for a test environment
tests/          end-to-end tests (e2e.py) and interface tests (ui.cjs)
```

```bash
cargo test --workspace
```

[ci.yml](.github/workflows/ci.yml) shows how to set up PostgreSQL, ClickHouse, Mailpit and S3 for the end-to-end tests.

To release, change `version` in `Cargo.toml` and `CHANGELOG.md`, then push a `v<version>` tag. The workflow runs all tests again before it publishes the binaries and the image.

## Licence

Source available for non-commercial use, see [LICENSE](LICENSE). Third-party components keep their own licences.

## Project documents

[License](LICENSE) · [Security policy](SECURITY.md) · [Contributing](CONTRIBUTING.md) · [Code of conduct](CODE_OF_CONDUCT.md) · [Support](SUPPORT.md) · [Changelog](CHANGELOG.md)
