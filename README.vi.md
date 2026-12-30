<p align="center"><img src="docs/presentation/images/banner-vi.png" alt="vMonitor Platform: Metric, log, kiểm tra website và trace trong một console, kèm cảnh báo và phần bán cho đại lý"></p>

# vMonitor Platform

[English](README.md) · **Tiếng Việt**

vMonitor Platform theo dõi máy chủ, log, website và ứng dụng. Một máy chủ Rust phục vụ console, REST API và mọi đường nhận dữ liệu: agent Linux, OpenTelemetry, Prometheus, syslog. Metric, log và trace nằm trong ClickHouse, tài khoản và cấu hình nằm trong PostgreSQL. Nền tảng có sẵn phần để nhà cung cấp bán dịch vụ giám sát: đại lý, gói, hạn mức, hoá đơn, thương hiệu riêng.

**Showcase**: [tính năng, luồng xử lý, thành phần](docs/presentation/SHOWCASE.vi.md) · **Bài giới thiệu**: [PowerPoint](docs/presentation/vmonitor-platform-vi.pptx), [PDF](docs/presentation/vmonitor-platform-vi.pdf)

<p align="center"><img src="docs/presentation/images/features-vi.png" alt="Làm được những gì: Metric; Log; Synthetic; vAPM; Cảnh báo; Kinh doanh"></p>

<p align="center">
<img src="docs/presentation/images/shot-overview.png" width="32%" alt="Tổng quan dự án, dữ liệu mẫu">
<img src="docs/presentation/images/shot-dashboards.png" width="32%" alt="Dashboard gồm metric và log lỗi gần đây">
<img src="docs/presentation/images/shot-map.png" width="32%" alt="Bản đồ dịch vụ dựng từ trace">
<img src="docs/presentation/images/shot-service.png" width="32%" alt="Một dịch vụ: lưu lượng, lỗi, thời gian xử lý">
<img src="docs/presentation/images/shot-rum.png" width="32%" alt="Đo trải nghiệm người dùng thật">
</p>

## Cách hoạt động

<p align="center"><img src="docs/presentation/images/flow-vi.png" alt="Dữ liệu gửi về → Máy chủ kiểm tra và lưu → Xét luật cảnh báo → Mở sự cố → Báo người trực"></p>

## Sản phẩm

| Sản phẩm | Làm được gì |
|---|---|
| **Metric** | Agent Linux, OpenTelemetry, Prometheus; dashboard, khám phá metric, mốc triển khai |
| **Log** | Tìm kiếm, theo dõi trực tiếp, gom mẫu, pipeline (JSON, Grok, regex, che dữ liệu), metric từ log, lưu trữ vStorage/S3 và nạp lại |
| **Synthetic** | HTTP, TCP, Ping, chứng chỉ SSL, liên kết hỏng, kịch bản nhiều bước; vị trí riêng; heartbeat; SLO; trang trạng thái |
| **vAPM** | Trace, bản đồ dịch vụ, nhóm lỗi, đo trải nghiệm người dùng thật |
| **Cảnh báo** | Ngưỡng, bất thường, SLO; leo thang theo lịch trực; Email, SMS, Slack, Teams, Telegram, Discord, Google Chat, PagerDuty, webhook |
| **Kinh doanh** | Quản trị nền tảng, đại lý, khách hàng; gói, hạn mức, hóa đơn, thương hiệu riêng |

## Chạy thử

Cần Docker có Compose. Sao chép cấu hình rồi điền `VM_MASTER_KEY`, `POSTGRES_PASSWORD` và `CLICKHOUSE_PASSWORD`:

```bash
cp .env.example .env
```

```bash
docker compose up -d
```

Tạo quản trị viên đầu tiên (thay email và mật khẩu, tối thiểu 10 ký tự):

```bash
VM_ADMIN_PASSWORD='mat-khau-cua-ban' docker compose run --rm -e VM_ADMIN_PASSWORD server create-admin --email admin@example.vn
```

Mở http://localhost:8080. Image trên ghcr.io có quyền truy cập riêng, không theo repo. Nếu không tải được image, chạy `docker compose up -d --build` để tự build từ mã nguồn.

## Tài liệu

- [Triển khai và vận hành](docs/trien-khai.md)
- [REST API](docs/rest-api.md)
- [Gửi dữ liệu](docs/gui-du-lieu.md)
- [Kiến trúc và quyết định thiết kế](docs/kien-truc.md)
- [Nhật ký thay đổi](CHANGELOG.md)

## Phát triển

```
crates/common   kiểu dữ liệu dùng chung
crates/server   API, nhận dữ liệu, cảnh báo, worker; console trong web/ (không cần bước build)
crates/agent    thu metric hệ thống, đọc log, syslog, Prometheus
crates/probe    chạy bài kiểm tra từ một vị trí
scripts/demo.py dữ liệu mẫu cho môi trường thử nghiệm
tests/          kiểm thử đầu cuối (e2e.py) và giao diện (ui.cjs)
```

```bash
cargo test --workspace
```

Cách dựng PostgreSQL, ClickHouse, Mailpit và S3 cho kiểm thử đầu cuối có trong [ci.yml](.github/workflows/ci.yml).

Phát hành: sửa `version` trong `Cargo.toml` và `CHANGELOG.md`, rồi đẩy thẻ `v<phiên bản>`. Workflow chạy lại mọi kiểm thử trước khi đăng tệp chạy và image.

## Giấy phép

Công khai mã nguồn, chỉ dùng cho mục đích phi thương mại, xem [LICENSE](LICENSE). Thành phần của bên thứ ba giữ giấy phép riêng của chúng.

## Tài liệu dự án

[Giấy phép](LICENSE) · [Chính sách bảo mật](SECURITY.md) · [Đóng góp](CONTRIBUTING.md) · [Quy tắc ứng xử](CODE_OF_CONDUCT.md) · [Hỗ trợ](SUPPORT.md) · [Nhật ký thay đổi](CHANGELOG.md)
