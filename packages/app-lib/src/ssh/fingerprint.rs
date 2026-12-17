//! Host-key fingerprints in the same `SHA256:<base64>` format as OpenSSH.
use crate::ssh::validation::invalid;
use russh::keys::ssh_key::{Fingerprint, HashAlg, PublicKey};
use std::str::FromStr;

pub fn fingerprint_of(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

/// Validates and canonicalizes a user- or frontend-supplied SHA-256
/// fingerprint.
pub fn parse_fingerprint(input: &str) -> crate::Result<String> {
    match Fingerprint::from_str(input.trim()) {
        Ok(fingerprint @ Fingerprint::Sha256(_)) => Ok(fingerprint.to_string()),
        _ => Err(invalid(
            "host key fingerprint",
            "must be a SHA256 fingerprint",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ED25519_PUBLIC_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAILM+rvN+ot98qgEN796jTiQfZfG1KaT0PtFDJ/XFSqti user@example.com";
    const ED25519_FINGERPRINT: &str =
        "SHA256:UCUiLr7Pjs9wFFJMDByLgc3NrtdU344OgUM45wZPcIQ";

    #[test]
    fn formats_like_openssh() {
        let key = PublicKey::from_openssh(ED25519_PUBLIC_KEY).unwrap();
        assert_eq!(fingerprint_of(&key), ED25519_FINGERPRINT);
    }

    #[test]
    fn parses_and_canonicalizes() {
        assert_eq!(
            parse_fingerprint(&format!("  {ED25519_FINGERPRINT}\n")).unwrap(),
            ED25519_FINGERPRINT
        );
    }

    #[test]
    fn rejects_malformed_fingerprints() {
        for input in [
            "",
            "SHA256:",
            "SHA256:too-short",
            "MD5:00:11:22:33:44:55:66:77:88:99:aa:bb:cc:dd:ee:ff",
            "UCUiLr7Pjs9wFFJMDByLgc3NrtdU344OgUM45wZPcIQ",
        ] {
            assert!(parse_fingerprint(input).is_err(), "{input:?}");
        }
    }
}
