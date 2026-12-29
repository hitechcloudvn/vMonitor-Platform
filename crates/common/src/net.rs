//! Phân loại địa chỉ IP dùng cho chống SSRF.

use std::net::{IpAddr, Ipv4Addr};

fn v4_public(ip: &Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.is_documentation()
        || o[0] == 0
        || o[0] >= 240
        || (o[0] == 100 && (64..128).contains(&o[1]))   // CGNAT
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 198 && (18..20).contains(&o[1])))
}

/// `true` nếu IP định tuyến được trên Internet công cộng.
pub fn is_public(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v4_public(v),
        IpAddr::V6(v) => {
            if let Some(m) = v.to_ipv4_mapped() {
                return v4_public(&m);
            }
            let s = v.segments();
            // NAT64 và 6to4 nhúng địa chỉ IPv4 bên trong.
            if s[0] == 0x64 && s[1] == 0xff9b {
                let o = v.octets();
                return v4_public(&Ipv4Addr::new(o[12], o[13], o[14], o[15]));
            }
            if s[0] == 0x2002 {
                let o = v.octets();
                return v4_public(&Ipv4Addr::new(o[2], o[3], o[4], o[5]));
            }
            // Chỉ 2000::/3 là unicast toàn cầu; loại dải tài liệu 2001:db8::/32.
            (s[0] & 0xe000) == 0x2000 && !(s[0] == 0x2001 && s[1] == 0xdb8)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify() {
        for p in ["8.8.8.8", "2606:4700::1111", "64:ff9b::808:808"] {
            assert!(is_public(&p.parse().unwrap()), "{p}");
        }
        for p in [
            "127.0.0.1", "10.0.0.1", "172.16.0.1", "192.168.1.1", "169.254.169.254", "100.64.0.1",
            "0.0.0.0", "::1", "::", "fe80::1", "fd00::1", "::ffff:127.0.0.1", "64:ff9b::7f00:1",
            "2002:7f00:1::", "224.0.0.1", "255.255.255.255",
        ] {
            assert!(!is_public(&p.parse().unwrap()), "{p}");
        }
    }
}
