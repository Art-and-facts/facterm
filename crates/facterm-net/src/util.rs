//! Small shared helpers (time formatting, resolution, timeouts, validation).

use crate::{NetError, Result};
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Milliseconds as a float, rounded to 0.001 ms.
pub(crate) fn ms(d: Duration) -> f64 {
    (d.as_secs_f64() * 1_000_000.0).round() / 1000.0
}

/// Seconds since the Unix epoch, now.
pub(crate) fn now_unix() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
        Err(_) => 0,
    }
}

/// Days since 1970-01-01 for a proleptic Gregorian date (H. Hinnant).
pub(crate) fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(m);
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Inverse of [`days_from_civil`].
pub(crate) fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// `YYYY-MM-DDTHH:MM:SSZ` for a Unix timestamp.
pub(crate) fn format_rfc3339(t: i64) -> String {
    let days = t.div_euclid(86_400);
    let secs = t.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

/// Run `fut` with a time limit, mapping elapsed time to [`NetError::Timeout`].
pub(crate) async fn with_timeout<T>(
    limit: Duration,
    what: &str,
    fut: impl Future<Output = Result<T>>,
) -> Result<T> {
    match tokio::time::timeout(limit, fut).await {
        Ok(r) => r,
        Err(_) => Err(NetError::Timeout(format!(
            "{what} after {} ms",
            limit.as_millis()
        ))),
    }
}

/// Strip optional `[...]` brackets around an IPv6 literal.
pub(crate) fn strip_brackets(host: &str) -> &str {
    host.strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host)
}

/// Validate a target host: an IP literal, or a host name made of
/// `[A-Za-z0-9.-]`, not starting with `-`, at most 253 characters.
///
/// This is the guard applied before any value reaches a command line.
pub fn validate_host(host: &str) -> Result<String> {
    let h = strip_brackets(host.trim());
    if h.is_empty() {
        return Err(NetError::InvalidInput("empty host".into()));
    }
    if let Ok(ip) = h.parse::<IpAddr>() {
        return Ok(ip.to_string());
    }
    if h.len() > 253 {
        return Err(NetError::InvalidInput(
            "host name longer than 253 characters".into(),
        ));
    }
    if h.starts_with('-') {
        return Err(NetError::InvalidInput(
            "host must not start with '-'".into(),
        ));
    }
    if !h
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return Err(NetError::InvalidInput(format!(
            "invalid host {h:?}: only letters, digits, '.' and '-' are allowed"
        )));
    }
    if h.split('.').any(|l| l.len() > 63) {
        return Err(NetError::InvalidInput(
            "DNS label longer than 63 characters".into(),
        ));
    }
    Ok(h.to_string())
}

/// Resolve `host:port` with the OS resolver (IP literals are not looked up).
pub(crate) async fn resolve(host: &str, port: u16, limit: Duration) -> Result<Vec<SocketAddr>> {
    let h = strip_brackets(host.trim());
    if let Ok(ip) = h.parse::<IpAddr>() {
        return Ok(vec![SocketAddr::new(ip, port)]);
    }
    let h = validate_host(h)?;
    with_timeout(limit, "name resolution", async {
        let addrs: Vec<SocketAddr> = tokio::net::lookup_host((h.as_str(), port))
            .await
            .map_err(|e| NetError::Io(format!("cannot resolve {h}: {e}")))?
            .collect();
        let mut out: Vec<SocketAddr> = Vec::with_capacity(addrs.len());
        for a in addrs {
            if !out.contains(&a) {
                out.push(a);
            }
        }
        if out.is_empty() {
            return Err(NetError::Io(format!("{h} has no address")));
        }
        Ok(out)
    })
    .await
}

/// Hex with `:` separators, upper case (fingerprints, serials).
pub(crate) fn hex_colon(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 3);
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 {
            s.push(':');
        }
        s.push_str(&format!("{b:02X}"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_roundtrip() {
        for d in [-800_000i64, -1, 0, 1, 10_957, 19_000, 56_000, 2_000_000] {
            let (y, m, dd) = civil_from_days(d);
            assert_eq!(days_from_civil(y, m, dd), d);
        }
        assert_eq!(days_from_civil(2000, 1, 1), 10_957);
        assert_eq!(format_rfc3339(946_684_800), "2000-01-01T00:00:00Z");
        assert_eq!(format_rfc3339(951_782_400), "2000-02-29T00:00:00Z");
    }

    #[test]
    fn host_validation() {
        assert_eq!(validate_host("example.com").unwrap(), "example.com");
        assert_eq!(validate_host("[2001:db8::1]").unwrap(), "2001:db8::1");
        assert_eq!(validate_host(" 10.0.0.1 ").unwrap(), "10.0.0.1");
        assert!(validate_host("-oProxyCommand").is_err());
        assert!(validate_host("a b").is_err());
        assert!(validate_host("a;rm -rf").is_err());
        assert!(validate_host("").is_err());
        assert!(validate_host(&"a".repeat(254)).is_err());
        assert!(validate_host(&format!("{}.com", "a".repeat(64))).is_err());
        assert!(validate_host("héhé.fr").is_err());
    }

    #[test]
    fn hex() {
        assert_eq!(hex_colon(&[0x01, 0xab]), "01:AB");
        assert_eq!(hex_colon(&[]), "");
    }
}
