# Kiến trúc và quyết định thiết kế

```
agent, OTel SDK, Prometheus, SDK web ──► nhận dữ liệu ─► pipeline ─► ClickHouse ◄─ truy vấn ◄─ console, REST API
probe ◄── bài kiểm tra ── server ──► PostgreSQL (tài khoản, cấu hình, sự cố)
                             └─ worker: cảnh báo, leo thang, thông báo, báo cáo, hóa đơn, vStorage
```

## Quyết định chính

- **Chuẩn mở trước.** Ứng dụng gửi bằng [OTLP](https://opentelemetry.io/docs/specs/otlp/), không cần thư viện riêng, nên khách không bị khóa vào nền tảng.
- **ClickHouse cho dữ liệu đo, PostgreSQL cho dữ liệu quản trị.** Đây là lựa chọn phổ biến của các nền tảng quan sát mã nguồn mở gần đây ([so sánh](https://uptrace.dev/opentelemetry/backend-comparison), [so sánh](https://openobserve.ai/blog/openobserve-vs-signoz/)).
- **Bài kiểm tra xác nhận từ nhiều vị trí** trước khi báo, tương tự [Datadog](https://docs.datadoghq.com/synthetics/guide/how-synthetics-monitors-trigger-alerts/), để giảm báo sai.
- **Metric từ log** tính lúc nhận, mỗi nhóm một mẫu mỗi phút, nên vẫn còn sau khi log gốc hết hạn.
- **Leo thang dừng khi có người nhận xử lý**; thông báo khôi phục gửi tới cả những nơi đã được leo thang.
- **Trang trạng thái và dashboard chia sẻ không lộ nội bộ**: chỉ có tên thành phần; widget công khai chỉ chạy truy vấn đã lưu và không trả log thô.
- **REST API dùng chung phần xử lý với console**, nên mọi việc làm được trên console đều làm được qua API. Kiểm thử bắt buộc mỗi đường dẫn phải có trong OpenAPI.

## Phân quyền

Nền tảng → đại lý → khách hàng → dự án. Vai trò tăng dần: theo nhóm, chỉ xem, biên tập, quản trị, chủ sở hữu. Nhóm quyền cấp vai trò trên từng dự án. Cấp trên hỗ trợ được khách hàng của mình; mọi thao tác ghi vào nhật ký.

## Giả định cần HiTechCloud xác nhận

- Giá gói lấy từ trang giới thiệu tháng 12/2026. Một số hạn mức không công bố (số vị trí, thời hạn lưu, hạn mức vAPM) là đề xuất, sửa trong **Quản trị nền tảng > Gói dịch vụ**.
- Các kênh chat mới (Teams, Telegram, Discord, Google Chat, PagerDuty) đi cùng quyền lợi Slack của gói.
- Heartbeat tính chung hạn mức với bài kiểm tra.
