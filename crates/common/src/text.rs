//! Tiện ích xử lý chuỗi an toàn với UTF-8.

/// Cắt chuỗi tối đa `max` byte, không cắt giữa một ký tự UTF-8.
pub fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_utf8_boundary() {
        assert_eq!(truncate("giám sát", 4), "gi\u{e1}");
        assert_eq!(truncate("giám sát", 3), "gi");
        assert_eq!(truncate("ok", 10), "ok");
    }
}
