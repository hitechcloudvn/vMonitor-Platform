# Nhật ký thay đổi

## 0.2.0

Bản phát hành đầu tiên của vMonitor Platform.

**Nền tảng**

- Metric, Log, Synthetic và vAPM trên một console, cho quản trị viên nền tảng, đại lý và khách hàng.
- Agent cho Linux, probe đặt được trong mạng riêng, nhận dữ liệu qua OpenTelemetry (HTTP và gRPC), Prometheus remote write, HTTP, syslog và SDK trình duyệt.
- Cảnh báo theo ngưỡng, bất thường và mức tiêu hao SLO; log pipeline; lưu trữ log dài hạn trên vStorage.
- Gói dịch vụ, hạn mức, hóa đơn, giá đại lý và thương hiệu riêng.

**Tính năng mới**

- REST API `/api/v1` với token theo dự án, giới hạn tần suất, OpenAPI 3.1 và trang tài liệu gọi thử được.
- Heartbeat cho cron, sao lưu và tác vụ nền.
- Lịch trực luân phiên, trực thay và chính sách leo thang.
- Trang trạng thái công khai có lịch sử 90 ngày, thông báo sự cố, bảo trì, huy hiệu và Atom.
- Kênh Microsoft Teams, Telegram, Discord, Google Chat và PagerDuty.
- Metric từ log, mốc triển khai trên biểu đồ, bộ lọc log đã lưu.
- Chia sẻ dashboard bằng liên kết, báo cáo vận hành qua email và CSV.
- Xuất và nhập cấu hình dự án dạng JSON.
