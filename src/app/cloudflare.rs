//! Cloudflare's own addresses, to recognise requests it passes on.
//!
//! When a site is behind Cloudflare, every request arrives from one of
//! Cloudflare's servers, with the visitor's address in the
//! `CF-Connecting-IP` header. Anyone can send that header, so Bloogla only
//! believes it when the request really comes from these addresses.
//!
//! The list comes from <https://www.cloudflare.com/ips/> and is built into
//! Bloogla (the server never fetches it). It rarely changes; check it before
//! each release.

use std::net::IpAddr;

/// Cloudflare's IPv4 ranges: the first address and the prefix length.
const IPV4_RANGES: &[([u8; 4], u32)] = &[
    ([173, 245, 48, 0], 20),
    ([103, 21, 244, 0], 22),
    ([103, 22, 200, 0], 22),
    ([103, 31, 4, 0], 22),
    ([141, 101, 64, 0], 18),
    ([108, 162, 192, 0], 18),
    ([190, 93, 240, 0], 20),
    ([188, 114, 96, 0], 20),
    ([197, 234, 240, 0], 22),
    ([198, 41, 128, 0], 17),
    ([162, 158, 0, 0], 15),
    ([104, 16, 0, 0], 13),
    ([104, 24, 0, 0], 14),
    ([172, 64, 0, 0], 13),
    ([131, 0, 72, 0], 22),
];

/// Cloudflare's IPv6 ranges: the first 16-bit groups and the prefix length.
const IPV6_RANGES: &[([u16; 2], u32)] = &[
    ([0x2400, 0xcb00], 32),
    ([0x2606, 0x4700], 32),
    ([0x2803, 0xf800], 32),
    ([0x2405, 0xb500], 32),
    ([0x2405, 0x8100], 32),
    ([0x2a06, 0x98c0], 29),
    ([0x2c0f, 0xf248], 32),
];

/// Whether `ip` is one of Cloudflare's servers.
pub fn is_cloudflare(ip: IpAddr) -> bool {
    // An address is in a range when its first `prefix` bits are the same:
    // shifting both right by the rest of the bits keeps only those.
    match ip {
        IpAddr::V4(ip) => {
            let ip = u32::from(ip);
            IPV4_RANGES.iter().any(|(start, prefix)| {
                let shift = 32 - prefix;
                ip >> shift == u32::from_be_bytes(*start) >> shift
            })
        }
        IpAddr::V6(ip) => {
            let ip = u128::from(ip);
            IPV6_RANGES.iter().any(|([high, low], prefix)| {
                let start = (u128::from(*high) << 112) | (u128::from(*low) << 96);
                let shift = 128 - prefix;
                ip >> shift == start >> shift
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_cloudflare;

    #[test]
    fn knows_cloudflare_s_addresses_and_only_those() {
        for ip in [
            "173.245.48.1",
            "104.16.0.0",
            "104.23.255.255",
            "162.159.200.7",
            "2606:4700::6810:84e5",
            "2a06:98c7:ffff::1",
        ] {
            assert!(is_cloudflare(ip.parse().unwrap()), "{ip}");
        }
        for ip in [
            "104.28.0.0",
            "8.8.8.8",
            "127.0.0.1",
            "203.0.113.7",
            "173.245.64.0",
            "2a06:98c8::1",
            "::1",
        ] {
            assert!(!is_cloudflare(ip.parse().unwrap()), "{ip}");
        }
    }
}
