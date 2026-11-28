//! Redaction of terminal output before it is sent to an AI provider.
//! Fixes the baseline §10.1 leaks: Cisco hash types, key=value, `-p` false
//! positives, paths treated as tokens, missing IPv6 and SNMP communities.

use regex::{Captures, Regex};
use std::net::{IpAddr, Ipv6Addr};
use std::sync::LazyLock;

const PW: &str = "[REDACTED_PASSWORD]";

macro_rules! re {
    ($name:ident, $pat:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pat).expect("valid regex"));
    };
}

re!(PEM, r"-----BEGIN [^-]+-----[\s\S]*?-----END [^-]+-----");
// A key cut by the context window: an END with its base64 lines, a BEGIN
// with what follows, or bare runs of base64 lines (the middle of a key).
re!(
    PEM_END,
    r"(?m)(?:^[A-Za-z0-9+/=]{16,}[ \t]*\r?\n)*^-----END [^-]+-----"
);
re!(
    PEM_BEGIN,
    r"-----BEGIN [^-]+-----(?:\r?\n[A-Za-z0-9+/=]{16,}[ \t]*)*"
);
re!(
    B64_RUN,
    r"(?m)(?:^[A-Za-z0-9+/]{40,}={0,2}[ \t]*(?:\r?\n|\z)){2,}"
);
// Line-oriented secret forms; `(?m)` so `^` is a line start. Each keeps its
// first group and replaces the value (an optional Cisco type digit is dropped
// with it, so `secret 5 <hash>` leaks nothing).
re!(
    CISCO_SECRET,
    r"(?mi)((?:^|[ \t])(?:enable[ \t]+)?(?:secret|password)(?:[ \t]+level[ \t]+\d+)?|username[ \t]+\S+(?:[ \t]+privilege[ \t]+\d+)?[ \t]+(?:secret|password))[ \t]+(?:[0-9][ \t]+)?\S+"
);
re!(
    KEY_STRING,
    r"(?i)(key-string|pre-shared-key(?:[ \t]+(?:local|remote))?|authentication-key(?:[ \t]+\d+[ \t]+md5)?|message-digest-key[ \t]+\d+[ \t]+md5|standby[ \t]+\d+[ \t]+authentication(?:[ \t]+text)?|vrrp[ \t]+\d+[ \t]+authentication[ \t]+text|wpa-psk[ \t]+(?:ascii|hex)|encrypted-password|simple-password)[ \t]+(?:[0-9][ \t]+)?\S+"
);
re!(BARE_KEY, r"(?mi)((?:^|[ \t])key)[ \t]+(?:[0-9][ \t]+)?\S+");
re!(SNMP, r"(?i)((?:snmp-server|snmp)[ \t]+community)[ \t]+\S+");
re!(
    SNMP_HOST,
    r"(?i)(snmp-server[ \t]+host[ \t]+\S+(?:[ \t]+(?:informs|traps))?(?:[ \t]+version[ \t]+(?:1|2c|3[ \t]+(?:auth|noauth|priv)))?)[ \t]+\S+"
);
re!(SNMP_USER_LINE, r"(?mi)^[ \t]*snmp-server[ \t]+user\b.*$");
re!(
    SNMP_AUTH_PRIV,
    r"(?i)\b(auth[ \t]+(?:md5|sha\S*)|priv[ \t]+(?:3des|des\S*|aes(?:[ \t]+\d+)?))[ \t]+\S+"
);
re!(JUNIPER_9, r#"\$9\$[^\s";]+"#);
re!(
    KEY_VALUE,
    r"(?i)\b([A-Za-z0-9_.-]*(?:passw(?:or)?d|passwd|pwd|secret|psk|token|api[_-]?key|passphrase)[A-Za-z0-9_.-]*)(\s*[:=][ \t]*)([^\s\[]\S*)"
);
re!(SSHPASS, r"(?i)\b(sshpass[ \t]+-p)[ \t]*\S+");
re!(
    MYSQL_P,
    r"(?i)\b((?:mysql|mysqldump|mariadb|psql)\b[^\n]*?[ \t]-p)([^\s-]\S*)"
);
re!(TOKEN, r"\b[A-Za-z0-9+=_-]{32,}\b");
re!(IPV4, r"\b(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})\b");
re!(
    IPV6,
    r"(?i)(?:^|[^0-9a-z:])((?:[0-9a-f]{0,4}:){2,7}[0-9a-f]{0,4})"
);

fn keep_first(repl: &'static str) -> impl Fn(&Captures) -> String {
    move |c: &Captures| format!("{} {repl}", &c[1])
}

/// Mask secrets, long tokens and public addresses.
pub fn redact(text: &str) -> String {
    let s = PEM.replace_all(text, "[REDACTED_CRYPTO_KEY]");
    let s = PEM_END.replace_all(&s, "[REDACTED_CRYPTO_KEY]");
    let s = PEM_BEGIN.replace_all(&s, "[REDACTED_CRYPTO_KEY]");
    let s = B64_RUN.replace_all(&s, "[REDACTED_CRYPTO_KEY]\n");
    let s = SNMP_USER_LINE.replace_all(&s, |c: &Captures| {
        SNMP_AUTH_PRIV
            .replace_all(&c[0], keep_first(PW))
            .into_owned()
    });
    let s = SNMP_HOST.replace_all(&s, keep_first("[REDACTED_COMMUNITY]"));
    let s = JUNIPER_9.replace_all(&s, PW);
    let s = KEY_STRING.replace_all(&s, keep_first(PW));
    let s = SNMP.replace_all(&s, keep_first("[REDACTED_COMMUNITY]"));
    let s = CISCO_SECRET.replace_all(&s, keep_first(PW));
    let s = BARE_KEY.replace_all(&s, keep_first(PW));
    let s = SSHPASS.replace_all(&s, keep_first(PW));
    let s = MYSQL_P.replace_all(&s, |c: &Captures| format!("{}{PW}", &c[1]));
    let s = KEY_VALUE.replace_all(&s, |c: &Captures| format!("{}{}{PW}", &c[1], &c[2]));
    let s = TOKEN.replace_all(&s, |c: &Captures| {
        // Already-masked placeholders are not tokens.
        if c[0].contains("REDACTED") {
            c[0].to_string()
        } else {
            "[REDACTED_TOKEN]".to_string()
        }
    });
    let s = IPV4.replace_all(&s, |c: &Captures| {
        let o: Vec<u32> = (1..=4).map(|i| c[i].parse().unwrap_or(999)).collect();
        if o.iter().any(|&x| x > 255) {
            return c[0].to_string();
        }
        let private = o[0] == 10
            || (o[0] == 172 && (16..=31).contains(&o[1]))
            || (o[0] == 192 && o[1] == 168);
        let v = (o[0] << 24) | (o[1] << 16) | (o[2] << 8) | o[3];
        // Netmasks (255.255.255.0) and wildcard masks (0.0.0.255) are not addresses.
        let mask = v.leading_ones() + v.trailing_zeros() == 32
            || v.leading_zeros() + v.trailing_ones() == 32;
        if private || mask {
            c[0].to_string()
        } else {
            "[REDACTED_IP]".to_string()
        }
    });
    let s = IPV6.replace_all(&s, |c: &Captures| {
        let whole = &c[0];
        let addr = &c[1];
        let lead = &whole[..whole.len() - addr.len()];
        // "2001:db8::1:" (address then a colon, as in "Nbr 2001:db8::1: up").
        let (core, tail) = match addr.strip_suffix(':') {
            Some(a) if !addr.ends_with("::") => (a, ":"),
            _ => (addr, ""),
        };
        match core.parse::<Ipv6Addr>() {
            Ok(ip) if is_global_v6(ip) => format!("{lead}[REDACTED_IP]{tail}"),
            _ => whole.to_string(),
        }
    });
    s.into_owned()
}

fn is_global_v6(ip: Ipv6Addr) -> bool {
    let first = ip.segments()[0];
    // 2000::/3 global unicast (documentation space included: it looks real).
    (0x2000..=0x3fff).contains(&first)
        && !matches!(IpAddr::V6(ip), IpAddr::V6(x) if x.is_loopback())
}

/// The last `n` lines of `text`, then at most `max_chars` (from the end).
pub fn tail_lines(text: &str, n: usize, max_chars: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.len().saturating_sub(n);
    let joined = lines[start..].join("\n");
    if joined.len() <= max_chars {
        return joined;
    }
    let mut cut = joined.len() - max_chars;
    while !joined.is_char_boundary(cut) {
        cut += 1;
    }
    // Start at a line boundary when possible.
    let rest = &joined[cut..];
    match rest.find('\n') {
        Some(i) if i + 1 < rest.len() => rest[i + 1..].to_string(),
        _ => rest.to_string(),
    }
}
