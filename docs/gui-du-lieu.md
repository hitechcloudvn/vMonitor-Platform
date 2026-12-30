# Gửi dữ liệu

Mục **Kết nối dữ liệu** trong console có sẵn lệnh kèm khóa của dự án. Tóm tắt:

| Nguồn | Cách gửi |
|---|---|
| Máy chủ Linux | `vmonitor-agent`, cấu hình mẫu [agent.example.toml](../deploy/agent.example.toml) |
| Ứng dụng | OpenTelemetry OTLP/HTTP tới `https://<máy chủ>`, hoặc OTLP/gRPC cổng 4317; header `x-vm-key` |
| Prometheus | `remote_write` tới `/api/v1/write`, hoặc để agent đọc `/metrics` |
| Log bất kỳ | `POST /ingest/v1/logs`: mảng JSON, NDJSON hoặc văn bản |
| Thiết bị mạng | Syslog tới agent |
| Website | Thẻ `<script>` của SDK trình duyệt |
| Triển khai (CI/CD) | `POST /ingest/v1/events` |
| Cron, sao lưu | Gọi địa chỉ heartbeat sau khi chạy |

Heartbeat trong crontab, báo mã thoát của lệnh:

```
0 2 * * * /opt/backup.sh; curl -fsS -m 10 --retry 3 https://vmonitor.example.vn/ping/<khóa>/$?
```
