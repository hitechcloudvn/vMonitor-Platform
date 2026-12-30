<p align="center"><img src="images/banner-vi.png" alt="vMonitor Platform"></p>

# Showcase: vMonitor Platform

[English](SHOWCASE.md) · **Tiếng Việt** · [Về README](../../README.vi.md)

Metric, log, kiểm tra website và trace trong một console, kèm cảnh báo và phần bán cho đại lý.

Tải về: [PowerPoint](vmonitor-platform-vi.pptx) · [PDF](vmonitor-platform-vi.pdf)

## Vì sao gom giám sát về một chỗ

| Trước đây | Với dự án này |
| --- | --- |
| Biểu đồ, log và trace nằm ở nhiều công cụ | Từ sự cố đi thẳng tới máy chủ, log và dịch vụ chậm trong cùng console |
| Cảnh báo rơi vào kênh không ai đọc | Leo thang theo lịch trực cho tới khi có người nhận xử lý |
| Khách hàng muốn có màn hình riêng | Mỗi tổ chức có dự án, thành viên và trang trạng thái của mình |

## Làm được những gì

<img src="images/features-vi.png" alt="Metric; Log; Synthetic; vAPM; Cảnh báo; Kinh doanh">

## Hình ảnh thực tế

**Tổng quan dự án, dữ liệu mẫu**

<img src="../../docs/presentation/images/shot-overview.png" alt="Tổng quan dự án, dữ liệu mẫu">

**Dashboard gồm metric và log lỗi gần đây**

<img src="../../docs/presentation/images/shot-dashboards.png" alt="Dashboard gồm metric và log lỗi gần đây">

**Bản đồ dịch vụ dựng từ trace**

<img src="../../docs/presentation/images/shot-map.png" alt="Bản đồ dịch vụ dựng từ trace">

**Một dịch vụ: lưu lượng, lỗi, thời gian xử lý**

<img src="../../docs/presentation/images/shot-service.png" alt="Một dịch vụ: lưu lượng, lỗi, thời gian xử lý">

**Đo trải nghiệm người dùng thật**

<img src="../../docs/presentation/images/shot-rum.png" alt="Đo trải nghiệm người dùng thật">

## Từ tín hiệu tới người xử lý

<img src="images/flow-vi.png" alt="Dữ liệu gửi về → Máy chủ kiểm tra và lưu → Xét luật cảnh báo → Mở sự cố → Báo người trực">

## Bố cục mã nguồn

| Thành phần | Nhiệm vụ |
| --- | --- |
| crates/common | Kiểu dữ liệu dùng chung |
| crates/server | API, nhận dữ liệu, cảnh báo, worker; console nằm trong web/, không cần bước build |
| crates/agent | Thu metric hệ thống, đọc log, syslog, Prometheus |
| crates/probe | Chạy bài kiểm tra từ một vị trí |
| scripts/demo.py | Dữ liệu mẫu cho môi trường thử nghiệm |
| tests | Kiểm thử đầu cuối (e2e.py) và giao diện (ui.cjs) |

## Chạy thử bằng Docker

1. Cài Docker có Compose, điền ba giá trị bí mật trong .env
2. Khởi động hệ thống và tạo quản trị viên đầu tiên
3. Trên bản thử, nạp dữ liệu mẫu bằng scripts/demo.py
4. Cài agent lên một máy chủ hoặc gửi dữ liệu OTLP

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

## Cần biết

- **Giao diện tiếng Việt.** Console và tài liệu hiện chỉ có tiếng Việt.
- **Một số hạn mức mới là đề xuất.** Rà lại hạn mức và giá trong các gói trước khi bán.
- **Image có quyền truy cập riêng.** Vào được repo chưa chắc tải được từ ghcr.io. Khi đó thêm --build để tự dựng từ mã nguồn.

## Xem trước bài giới thiệu

[<img src="images/deck-vi.png" alt="Xem trước bài giới thiệu">](vmonitor-platform-vi.pdf)
