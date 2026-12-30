# Triển khai và vận hành

## Thành phần

| Thành phần | Vai trò | Ghi chú |
|---|---|---|
| `vmonitor-server` | Console, API, nhận dữ liệu, worker | Chạy được nhiều bản; worker tự khóa để không làm trùng |
| PostgreSQL 16 | Tài khoản, cấu hình, gói, hóa đơn, sự cố | Sao lưu bắt buộc |
| ClickHouse 25.8 | Metric, log, trace, kết quả kiểm tra | Chiếm phần lớn dung lượng đĩa |
| `vmonitor-probe` | Chạy bài kiểm tra | Mỗi vị trí một hoặc nhiều bản |
| `vmonitor-agent` | Cài trên máy của khách | |

Schema của cả hai cơ sở dữ liệu tự cập nhật khi server khởi động.

## Biến môi trường của server

| Biến | Mặc định | Ý nghĩa |
|---|---|---|
| `VM_DATABASE_URL` | bắt buộc | Chuỗi kết nối PostgreSQL |
| `VM_MASTER_KEY` | bắt buộc | 32 byte dạng hex, mã hóa bí mật trong cơ sở dữ liệu. Tạo bằng `vmonitor-server gen-key` |
| `VM_PUBLIC_URL` | `http://localhost:8080` | Địa chỉ console, dùng trong email và liên kết. Dùng `https` để cookie được bảo vệ |
| `VM_LISTEN` | `0.0.0.0:8080` | Console, API, OTLP/HTTP |
| `VM_GRPC_LISTEN` | `0.0.0.0:4317` | OTLP/gRPC, để trống để tắt |
| `VM_CLICKHOUSE_URL`, `_USER`, `_PASSWORD`, `_DB` | `http://127.0.0.1:8123`, `default`, trống, `vmonitor` | Kết nối ClickHouse |
| `VM_TRUST_PROXY` | `false` | Tin `X-Forwarded-For`. Chỉ bật khi đứng sau proxy của bạn |
| `VM_ALLOW_PRIVATE_EGRESS` | `false` | Cho webhook và vStorage gọi IP nội bộ |
| `VM_WORKERS` | `true` | Tắt trên các bản chỉ dùng để nhận dữ liệu |
| `VM_LOG`, `VM_LOG_FORMAT` | `info`, chữ thường | `VM_LOG_FORMAT=json` để xuất log JSON |

SMTP, SMS và thông tin chuyển khoản đặt trong **Quản trị nền tảng > Cấu hình**.

## Chạy thật

1. Đặt server sau reverse proxy có HTTPS, mẫu ở [deploy/nginx.conf](../deploy/nginx.conf). Đặt `VM_TRUST_PROXY=true`.
2. Đổi `VM_VERSION` trong `.env` thành phiên bản cụ thể, không dùng `latest`.
3. Cất `VM_MASTER_KEY` ở nơi khác với bản sao lưu cơ sở dữ liệu. Mất khóa thì mật khẩu SMTP, kênh thông báo và khóa vStorage phải nhập lại.
4. Cấu hình SMTP rồi bấm gửi thử, sau đó tạo vị trí giám sát công cộng và chạy probe.
5. Kiểm tra sức khỏe tại `/healthz`: trả 503 khi PostgreSQL hoặc ClickHouse lỗi.

### Vị trí giám sát công cộng

Tạo trong **Quản trị nền tảng > Vị trí giám sát**, sao chép token rồi chạy trên máy ở vị trí đó:

```bash
docker run -d --name vmonitor-probe --restart unless-stopped --cap-add NET_RAW -e VM_SERVER=https://vmonitor.example.vn -e VM_LOCATION_TOKEN=vml_... ghcr.io/hitechcloudvn/vmonitor-platform-probe:latest
```

### Chạy bằng systemd

Gói `vmonitor-v*-linux-x86_64.tar.gz` trong mỗi bản phát hành có tệp chạy tĩnh cùng [vmonitor-agent.service](../deploy/vmonitor-agent.service) và [vmonitor-probe.service](../deploy/vmonitor-probe.service). Chép tệp chạy vào `/usr/local/bin`, tệp service vào `/etc/systemd/system`, rồi bật service.

## Sao lưu và nâng cấp

```bash
docker compose exec -T postgres pg_dump -U vmonitor -Fc vmonitor > vmonitor.dump
```

ClickHouse chứa dữ liệu đo có thời hạn; sao lưu bằng snapshot đĩa hoặc lệnh `BACKUP` nếu cần. Trước khi nâng cấp, sao lưu PostgreSQL, đổi `VM_VERSION`, rồi:

```bash
docker compose pull && docker compose up -d
```

Schema chỉ đi tới. Muốn quay về phiên bản cũ, khôi phục bản sao lưu lấy trước khi nâng cấp.

## Giới hạn đã biết

- Bản phát hành chỉ có Linux x86_64.
- Log đến muộn hơn lúc xuất kho của ngày đó không được bổ sung vào vStorage.
- Uptime là tỷ lệ lần kiểm tra thành công, không phải số phút gián đoạn.
- Di động gửi sự kiện qua HTTP; chưa có SDK Android/iOS riêng.
- Hóa đơn được xác nhận thủ công, chưa nối cổng thanh toán.
- Xuất cấu hình dạng mã chưa gồm bài kiểm tra, kênh thông báo và lịch trực.
