//! Numbers as people read them.

pub fn bytes(b: u64) -> String {
    let b = b as f64;
    const K: f64 = 1024.0;
    if b >= K * K * K * K {
        format!("{:.1} TB", b / K / K / K / K)
    } else if b >= K * K * K {
        format!("{:.1} GB", b / K / K / K)
    } else if b >= K * K {
        format!("{:.1} MB", b / K / K)
    } else {
        format!("{:.0} KB", (b / K).ceil())
    }
}

/// Zero reads as nothing happening rather than "0 KB".
pub fn byte_rate(v: f64) -> String {
    if v < 1.0 { "0 KB/s".into() } else { format!("{}/s", bytes(v as u64)) }
}

pub fn bit_rate(v: f64) -> String {
    let v = v + 0.0; // an empty sum is -0.0
    if v >= 1e9 {
        format!("{:.1} Gbps", v / 1e9)
    } else if v >= 1e6 {
        format!("{:.1} Mbps", v / 1e6)
    } else {
        format!("{:.0} Kbps", v / 1e3)
    }
}

pub fn percent(v: f32) -> String {
    format!("{v:.1}%")
}

/// 100 ns units as h:mm:ss
pub fn cpu_time(t: u64) -> String {
    let s = t / 10_000_000;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// d:hh:mm:ss
pub fn uptime(s: u64) -> String {
    format!("{}:{:02}:{:02}:{:02}", s / 86400, s / 3600 % 24, s / 60 % 60, s % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_step_up() {
        assert_eq!(bit_rate(std::iter::empty::<f64>().sum()), "0 Kbps");
        assert_eq!(bytes(1), "1 KB");
        assert_eq!(bytes(1536 * 1024), "1.5 MB");
        assert_eq!(bytes(16 << 30), "16.0 GB");
        assert_eq!(byte_rate(0.0), "0 KB/s");
        assert_eq!(bit_rate(2_500_000.0), "2.5 Mbps");
        assert_eq!(cpu_time(36_610_000_000), "1:01:01");
        assert_eq!(uptime(90061), "1:01:01:01");
    }
}
