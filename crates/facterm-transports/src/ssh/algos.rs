//! Algorithm sets: modern by default, plus SHA-1 / CBC when a session opts in.

use russh::keys::Algorithm;
use russh::{Preferred, cipher, kex, mac};
use std::borrow::Cow;

/// The algorithm preferences for a connection.
pub fn preferred(legacy: bool) -> Preferred {
    let base = Preferred::default();
    // ssh-rsa with SHA-1 signatures is legacy-only.
    let mut key: Vec<Algorithm> = base
        .key
        .iter()
        .filter(|a| !matches!(a, Algorithm::Rsa { hash: None }))
        .cloned()
        .collect();
    let mut kex_list: Vec<kex::Name> = base.kex.to_vec();
    let mut ciphers: Vec<cipher::Name> = base.cipher.to_vec();
    let mut macs: Vec<mac::Name> = base.mac.to_vec();
    if legacy {
        key.push(Algorithm::Rsa { hash: None });
        // Real algorithms go before the extension pseudo-names.
        let at = kex_list
            .iter()
            .position(|k| *k == kex::EXTENSION_SUPPORT_AS_CLIENT)
            .unwrap_or(kex_list.len());
        for (i, k) in [kex::DH_G14_SHA1, kex::DH_GEX_SHA1, kex::DH_G1_SHA1]
            .into_iter()
            .enumerate()
        {
            kex_list.insert(at + i, k);
        }
        ciphers.extend([
            cipher::AES_256_CBC,
            cipher::AES_192_CBC,
            cipher::AES_128_CBC,
            cipher::TRIPLE_DES_CBC,
        ]);
        macs.extend([mac::HMAC_SHA1_ETM, mac::HMAC_SHA1]);
    }
    Preferred {
        kex: Cow::Owned(kex_list),
        key: Cow::Owned(key),
        cipher: Cow::Owned(ciphers),
        mac: Cow::Owned(macs),
        ..base
    }
}

/// Every algorithm name in a preference set (for tests and diagnostics).
pub fn names(p: &Preferred) -> Vec<String> {
    let mut v: Vec<String> = p.kex.iter().map(|k| k.as_ref().to_string()).collect();
    v.extend(p.key.iter().map(|k| k.to_string()));
    v.extend(p.cipher.iter().map(|c| c.as_ref().to_string()));
    v.extend(p.mac.iter().map(|m| m.as_ref().to_string()));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modern_has_no_sha1_or_cbc() {
        let n = names(&preferred(false));
        for bad in [
            "ssh-rsa",
            "diffie-hellman-group14-sha1",
            "diffie-hellman-group1-sha1",
            "aes128-cbc",
            "3des-cbc",
            "hmac-sha1",
        ] {
            assert!(!n.iter().any(|x| x == bad), "{bad} in modern set");
        }
        assert!(n.iter().any(|x| x == "curve25519-sha256"));
        assert!(n.iter().any(|x| x == "rsa-sha2-256"));
    }

    #[test]
    fn legacy_adds_sha1_and_cbc() {
        let n = names(&preferred(true));
        for want in [
            "ssh-rsa",
            "diffie-hellman-group14-sha1",
            "diffie-hellman-group1-sha1",
            "aes128-cbc",
            "3des-cbc",
            "hmac-sha1",
            "curve25519-sha256",
        ] {
            assert!(
                n.iter().any(|x| x == want),
                "{want} missing from legacy set"
            );
        }
        // Extension pseudo-names stay after the real algorithms.
        let kex: Vec<String> = preferred(true)
            .kex
            .iter()
            .map(|k| k.as_ref().to_string())
            .collect();
        let g1 = kex
            .iter()
            .position(|k| k == "diffie-hellman-group1-sha1")
            .unwrap();
        let ext = kex.iter().position(|k| k == "ext-info-c").unwrap();
        assert!(g1 < ext);
    }
}
