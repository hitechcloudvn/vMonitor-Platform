# REST API

Trang tài liệu có gọi thử nằm tại `https://<máy chủ>/#/api`. Mô tả OpenAPI 3.1 ở `/api/v1/openapi.json`, dùng được với Postman, Insomnia và công cụ sinh client.

## Xác thực

Tạo token trong **Tài khoản và bảo mật > Token cá nhân** và gửi trong header:

```bash
curl https://vmonitor.example.vn/api/v1/me -H "Authorization: Bearer $VMONITOR_TOKEN"
```

- Token có quyền của người tạo. Token *chỉ đọc* gọi được `GET` và mọi đường dẫn `/query/`.
- Token giới hạn theo dự án chỉ gọi được `/projects/{id}/...` của dự án đó. Nên dùng loại này cho CI và script.
- Đăng nhập console bằng cookie không dùng được cho `/api/v1`.

## Quy ước

| Chủ đề | Quy ước |
|---|---|
| Giới hạn | 600 yêu cầu mỗi phút cho một token. Xem `X-RateLimit-Limit`, `X-RateLimit-Remaining`, `X-RateLimit-Reset`; khi vượt, API trả `429` và `Retry-After` |
| Lỗi | `{"error": "mã", "message": "mô tả"}`; `402` là vượt hạn mức của gói |
| Truy vết | Mỗi phản hồi có `X-Request-Id`, gửi kèm khi cần hỗ trợ |
| Thời gian | Trong `/query/` là mili giây từ 1970; các chỗ khác là RFC 3339 |

## Ví dụ

Truy vấn CPU trung bình theo máy chủ:

```bash
curl -X POST "$URL/api/v1/projects/$PROJECT/query/metric" -H "Authorization: Bearer $VMONITOR_TOKEN" -H "Content-Type: application/json" -d "{\"from\": $(( ($(date +%s) - 3600) * 1000 )), \"to\": $(date +%s)000, \"query\": {\"name\": \"system.cpu.usage\", \"agg\": \"avg\", \"group_by\": [\"host\"]}}"
```

Kiểm tra cấu hình trong Git trước khi áp dụng (`dry_run`):

```bash
jq '{dry_run: true, config: .}' vmonitor.json | curl -X POST "$URL/api/v1/projects/$PROJECT/config" -H "Authorization: Bearer $VMONITOR_TOKEN" -H "Content-Type: application/json" -d @-
```

## Đường dẫn dùng khóa khác

Các đường dẫn này không dùng token cá nhân:

| Đường dẫn | Khóa |
|---|---|
| `POST /ingest/v1/logs`, `/ingest/v1/events`, `/v1/{traces,metrics,logs}`, `/api/v1/write` | Khóa dự án `vmi_`, header `X-VM-Key` |
| `POST /rum/v1/events` | Khóa website `vmr_` |
| `/ping/{khóa}[/start\|/fail\|/{mã thoát}]` | Khóa nằm trong đường dẫn |
| `GET /api/public/status/{slug}` | Công khai |
