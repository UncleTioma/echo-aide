use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubnetInfo {
    pub ip: String,
    pub cidr: u8,
    pub subnet_mask: String,
    pub hex_mask: String,
    pub wildcard_mask: String,
    pub network_address: String,
    pub broadcast_address: String,
    pub first_usable_host: String,
    pub last_usable_host: String,
    pub total_hosts: u64,
    pub usable_hosts: u64,
    pub ip_class: String,
    pub ip_type: String,
    pub binary_ip: [String; 4],
    pub binary_mask: [String; 4],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubnetSplitItem {
    pub index: usize,
    pub network_address: String,
    pub cidr: u8,
    pub subnet_mask: String,
    pub host_range: String,
    pub usable_hosts: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubnetSplitResult {
    pub items: Vec<SubnetSplitItem>,
    pub total_subnets: usize,
    pub total_pages: usize,
    pub current_page: usize,
    pub page_size: usize,
}

pub fn parse_ipv4(ip: &str) -> Option<[u8; 4]> {
    let mut parts = ip.trim().split('.');
    let mut octets = [0u8; 4];
    for slot in &mut octets {
        let part = parts.next()?;
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *slot = part.parse::<u8>().ok()?;
    }
    if parts.next().is_some() {
        return None;
    }
    Some(octets)
}

pub fn octets_to_string(octets: [u8; 4]) -> String {
    format!("{}.{}.{}.{}", octets[0], octets[1], octets[2], octets[3])
}

pub fn octets_to_u32(octets: [u8; 4]) -> u32 {
    u32::from_be_bytes(octets)
}

pub fn u32_to_octets(num: u32) -> [u8; 4] {
    num.to_be_bytes()
}

pub fn cidr_to_mask_u32(cidr: u8) -> u32 {
    match cidr {
        0 => 0,
        1..=31 => !0u32 << (32 - cidr),
        _ => u32::MAX,
    }
}

pub fn cidr_to_subnet_mask(cidr: u8) -> String {
    octets_to_string(u32_to_octets(cidr_to_mask_u32(cidr)))
}

pub fn ip_class(first_octet: u8) -> &'static str {
    match first_octet {
        1..=126 => "A",
        127 => "A (Loopback)",
        128..=191 => "B",
        192..=223 => "C",
        224..=239 => "D (Multicast)",
        240..=255 => "E (Experimental)",
        0 => "Unknown",
    }
}

pub fn ip_type(octets: [u8; 4]) -> &'static str {
    match octets {
        [10, ..] => "Private (RFC 1918 - Class A)",
        [172, b, ..] if (16..=31).contains(&b) => "Private (RFC 1918 - Class B)",
        [192, 168, ..] => "Private (RFC 1918 - Class C)",
        [127, ..] => "Loopback (127.0.0.0/8)",
        [169, 254, ..] => "APIPA / Link-Local (169.254.0.0/16)",
        [a, ..] if (224..=239).contains(&a) => "Multicast",
        _ => "Public (Public Internet)",
    }
}

fn to_binary_octets(octets: [u8; 4]) -> [String; 4] {
    octets.map(|o| format!("{o:08b}"))
}

pub fn calculate_subnet(input: &str, explicit_cidr: Option<u8>) -> Option<SubnetInfo> {
    let trimmed = input.trim();
    let (ip_part, cidr) = if let Some((ip, rest)) = trimmed.split_once('/') {
        if rest.contains('/') {
            return None;
        }
        let parsed = rest.trim().parse::<u8>().ok().filter(|c| (1..=32).contains(c))?;
        (ip.trim(), parsed)
    } else {
        (trimmed, explicit_cidr.unwrap_or(24).clamp(1, 32))
    };

    let octets = parse_ipv4(ip_part)?;
    let ip_num = octets_to_u32(octets);
    let mask_num = cidr_to_mask_u32(cidr);
    let wildcard_num = !mask_num;
    let network_num = ip_num & mask_num;
    let broadcast_num = network_num | wildcard_num;

    let total_hosts = 1u64 << (32 - cidr);
    let (usable_hosts, first_usable_num, last_usable_num) = match cidr {
        32 => (1, network_num, network_num),
        31 => (2, network_num, broadcast_num),
        _ => (total_hosts - 2, network_num.saturating_add(1), broadcast_num.saturating_sub(1)),
    };

    let mask_octets = u32_to_octets(mask_num);
    Some(SubnetInfo {
        ip: octets_to_string(octets),
        cidr,
        subnet_mask: octets_to_string(mask_octets),
        hex_mask: format!("0x{mask_num:08X}"),
        wildcard_mask: octets_to_string(u32_to_octets(wildcard_num)),
        network_address: octets_to_string(u32_to_octets(network_num)),
        broadcast_address: octets_to_string(u32_to_octets(broadcast_num)),
        first_usable_host: octets_to_string(u32_to_octets(first_usable_num)),
        last_usable_host: octets_to_string(u32_to_octets(last_usable_num)),
        total_hosts,
        usable_hosts,
        ip_class: ip_class(octets[0]).into(),
        ip_type: ip_type(octets).into(),
        binary_ip: to_binary_octets(octets),
        binary_mask: to_binary_octets(mask_octets),
    })
}

pub fn split_subnet_paginated(
    network_address: &str,
    current_cidr: u8,
    target_cidr: u8,
    page: usize,
    page_size: usize,
) -> SubnetSplitResult {
    let page_size = page_size.max(1);
    let Some(octets) = parse_ipv4(network_address) else {
        return SubnetSplitResult {
            items: Vec::new(),
            total_subnets: 0,
            total_pages: 0,
            current_page: 1,
            page_size,
        };
    };
    if current_cidr < 1 || target_cidr <= current_cidr || target_cidr > 32 {
        return SubnetSplitResult {
            items: Vec::new(),
            total_subnets: 0,
            total_pages: 0,
            current_page: 1,
            page_size,
        };
    }

    let base_network = octets_to_u32(octets) & cidr_to_mask_u32(current_cidr);
    let total_subnets = 1usize << (target_cidr - current_cidr);
    let subnet_size = 1u64 << (32 - target_cidr);
    let target_mask = cidr_to_subnet_mask(target_cidr);
    let total_pages = total_subnets.div_ceil(page_size).max(1);
    let valid_page = page.clamp(1, total_pages);
    let start_index = (valid_page - 1) * page_size;
    let end_index = total_subnets.min(start_index + page_size);

    let mut items = Vec::with_capacity(end_index.saturating_sub(start_index));
    for i in start_index..end_index {
        let net_num = (u64::from(base_network) + (i as u64) * subnet_size) as u32;
        let bcast_num = (u64::from(net_num) + subnet_size - 1) as u32;
        let (host_range, usable_hosts) = match target_cidr {
            32 => (octets_to_string(u32_to_octets(net_num)), 1),
            31 => (
                format!(
                    "{} - {}",
                    octets_to_string(u32_to_octets(net_num)),
                    octets_to_string(u32_to_octets(bcast_num))
                ),
                2,
            ),
            _ => (
                format!(
                    "{} - {}",
                    octets_to_string(u32_to_octets(net_num.saturating_add(1))),
                    octets_to_string(u32_to_octets(bcast_num.saturating_sub(1)))
                ),
                subnet_size - 2,
            ),
        };
        items.push(SubnetSplitItem {
            index: i + 1,
            network_address: octets_to_string(u32_to_octets(net_num)),
            cidr: target_cidr,
            subnet_mask: target_mask.clone(),
            host_range,
            usable_hosts,
        });
    }

    SubnetSplitResult {
        items,
        total_subnets,
        total_pages,
        current_page: valid_page,
        page_size,
    }
}

pub fn format_count(n: u64) -> String {
    let digits = n.to_string();
    let chunks: Vec<&str> = digits
        .as_bytes()
        .rchunks(3)
        .rev()
        .filter_map(|c| std::str::from_utf8(c).ok())
        .collect();
    chunks.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_and_rejects_bad_ipv4() {
        assert_eq!(parse_ipv4("192.168.1.1"), Some([192, 168, 1, 1]));
        assert_eq!(parse_ipv4(" 0.0.0.0 "), Some([0, 0, 0, 0]));
        assert_eq!(parse_ipv4("255.255.255.255"), Some([255, 255, 255, 255]));
        for bad in ["", "192.168.1", "192.168.1.1.1", "256.0.0.1", "-1.0.0.0", "+1.0.0.0", "1.2.3.a"] {
            assert_eq!(parse_ipv4(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn subnet_24_and_12_and_p2p_30_31_32() {
        let s24 = calculate_subnet("192.168.1.42/24", None).unwrap();
        assert_eq!(s24.ip, "192.168.1.42");
        assert_eq!(s24.cidr, 24);
        assert_eq!(s24.subnet_mask, "255.255.255.0");
        assert_eq!(s24.hex_mask, "0xFFFFFF00");
        assert_eq!(s24.wildcard_mask, "0.0.0.255");
        assert_eq!(s24.network_address, "192.168.1.0");
        assert_eq!(s24.broadcast_address, "192.168.1.255");
        assert_eq!(s24.first_usable_host, "192.168.1.1");
        assert_eq!(s24.last_usable_host, "192.168.1.254");
        assert_eq!(s24.total_hosts, 256);
        assert_eq!(s24.usable_hosts, 254);
        assert_eq!(s24.ip_class, "C");
        assert_eq!(s24.ip_type, "Private (RFC 1918 - Class C)");
        assert_eq!(s24.binary_ip, ["11000000", "10101000", "00000001", "00101010"]);
        assert_eq!(s24.binary_mask, ["11111111", "11111111", "11111111", "00000000"]);

        let s12 = calculate_subnet("172.20.5.9/12", None).unwrap();
        assert_eq!(s12.network_address, "172.16.0.0");
        assert_eq!(s12.broadcast_address, "172.31.255.255");
        assert_eq!(s12.subnet_mask, "255.240.0.0");
        assert_eq!(s12.total_hosts, 1_048_576);
        assert_eq!(s12.usable_hosts, 1_048_574);
        assert_eq!(s12.ip_class, "B");
        assert_eq!(s12.ip_type, "Private (RFC 1918 - Class B)");

        let s30 = calculate_subnet("10.10.10.1/30", None).unwrap();
        assert_eq!(s30.network_address, "10.10.10.0");
        assert_eq!(s30.first_usable_host, "10.10.10.1");
        assert_eq!(s30.last_usable_host, "10.10.10.2");
        assert_eq!(s30.broadcast_address, "10.10.10.3");
        assert_eq!(s30.usable_hosts, 2);

        let s31 = calculate_subnet("10.0.0.5/31", None).unwrap();
        assert_eq!(s31.network_address, "10.0.0.4");
        assert_eq!(s31.broadcast_address, "10.0.0.5");
        assert_eq!(s31.first_usable_host, "10.0.0.4");
        assert_eq!(s31.last_usable_host, "10.0.0.5");
        assert_eq!(s31.usable_hosts, 2);
        assert_eq!(s31.total_hosts, 2);

        let s32 = calculate_subnet("8.8.8.8/32", None).unwrap();
        assert_eq!(s32.network_address, "8.8.8.8");
        assert_eq!(s32.broadcast_address, "8.8.8.8");
        assert_eq!(s32.first_usable_host, "8.8.8.8");
        assert_eq!(s32.last_usable_host, "8.8.8.8");
        assert_eq!(s32.usable_hosts, 1);
        assert_eq!(s32.total_hosts, 1);
        assert_eq!(s32.ip_type, "Public (Public Internet)");

        let s1 = calculate_subnet("10.0.0.1/1", None).unwrap();
        assert_eq!(s1.subnet_mask, "128.0.0.0");
        assert_eq!(s1.total_hosts, 2_147_483_648);
        assert_eq!(s1.usable_hosts, 2_147_483_646);
    }

    #[test]
    fn rejects_invalid_cidr_and_bad_queries() {
        for bad in [
            "192.168.1.1/0",
            "192.168.1.1/33",
            "192.168.1.1/abc",
            "192.168.1.1/24/8",
            "not-an-ip",
            "",
        ] {
            assert_eq!(calculate_subnet(bad, None), None, "{bad:?}");
        }
        let default_24 = calculate_subnet("10.0.0.1", None).unwrap();
        assert_eq!(default_24.cidr, 24);
        assert_eq!(default_24.network_address, "10.0.0.0");
    }

    #[test]
    fn class_and_type_boundaries() {
        assert_eq!(ip_type([10, 255, 0, 1]), "Private (RFC 1918 - Class A)");
        assert_eq!(ip_type([172, 15, 0, 1]), "Public (Public Internet)");
        assert_eq!(ip_type([172, 16, 0, 1]), "Private (RFC 1918 - Class B)");
        assert_eq!(ip_type([172, 31, 255, 255]), "Private (RFC 1918 - Class B)");
        assert_eq!(ip_type([172, 32, 0, 1]), "Public (Public Internet)");
        assert_eq!(ip_type([192, 168, 0, 1]), "Private (RFC 1918 - Class C)");
        assert_eq!(ip_type([127, 0, 0, 1]), "Loopback (127.0.0.0/8)");
        assert_eq!(ip_type([169, 254, 10, 1]), "APIPA / Link-Local (169.254.0.0/16)");
        assert_eq!(ip_type([224, 0, 0, 1]), "Multicast");
        assert_eq!(ip_class(0), "Unknown");
        assert_eq!(ip_class(127), "A (Loopback)");
        assert_eq!(ip_class(239), "D (Multicast)");
        assert_eq!(ip_class(240), "E (Experimental)");
    }

    #[test]
    fn split_subnet_and_pagination() {
        let split = split_subnet_paginated("192.168.1.0", 24, 26, 1, 50);
        assert_eq!(split.total_subnets, 4);
        assert_eq!(split.total_pages, 1);
        assert_eq!(split.items.len(), 4);
        assert_eq!(split.items[0].network_address, "192.168.1.0");
        assert_eq!(split.items[0].host_range, "192.168.1.1 - 192.168.1.62");
        assert_eq!(split.items[0].usable_hosts, 62);
        assert_eq!(split.items[3].network_address, "192.168.1.192");

        let paged = split_subnet_paginated("10.0.0.0", 16, 24, 6, 50);
        assert_eq!(paged.total_subnets, 256);
        assert_eq!(paged.total_pages, 6);
        assert_eq!(paged.current_page, 6);
        assert_eq!(paged.items.len(), 6);
        assert_eq!(paged.items[0].index, 251);
        assert_eq!(paged.items[0].network_address, "10.0.250.0");

        let empty = split_subnet_paginated("10.0.0.0", 24, 24, 1, 50);
        assert!(empty.items.is_empty());
        assert_eq!(format_count(16_777_214), "16 777 214");
    }
}
