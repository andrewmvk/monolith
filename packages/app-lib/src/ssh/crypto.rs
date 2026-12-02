//! Encryption of saved SSH credentials with AES-256-GCM.
//!
//! The key is generated on first use and lives in its own file next to the
//! app database. It is never exported or sent anywhere. Each blob is
//! `version || nonce || ciphertext || tag`, and the server id is bound in as
//! associated data so a blob cannot be moved to another server's row.
use crate::ErrorKind;
use anyhow::Context;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use ring::rand::{SecureRandom, SystemRandom};
use secrecy::{ExposeSecret, SecretBox, SecretString};
use std::io::ErrorKind as IoErrorKind;
use std::path::Path;
use tokio::io::AsyncWriteExt;
use zeroize::Zeroizing;

const KEY_FILE_NAME: &str = "ssh-secrets.key";
const KEY_LEN: usize = 32;
const BLOB_VERSION: u8 = 1;
const AAD_PREFIX: &[u8] = b"monolith-ssh-secret-v1:";

pub struct SecretKey(SecretBox<[u8; KEY_LEN]>);

impl SecretKey {
    fn from_bytes(bytes: [u8; KEY_LEN]) -> Self {
        Self(SecretBox::new(Box::new(bytes)))
    }

    fn generate() -> crate::Result<Self> {
        let mut bytes = Zeroizing::new([0u8; KEY_LEN]);
        SystemRandom::new()
            .fill(bytes.as_mut())
            .map_err(|_| anyhow::anyhow!("failed to generate an SSH key"))?;
        Ok(Self::from_bytes(*bytes))
    }

    /// Loads the key file from `dir`, creating it if it does not exist yet.
    /// An unreadable or malformed key file is an error rather than a reason
    /// to regenerate, since that would orphan every saved credential.
    pub async fn load_or_create(dir: &Path) -> crate::Result<Self> {
        let path = dir.join(KEY_FILE_NAME);

        match tokio::fs::read(&path).await {
            Ok(bytes) => return Self::from_file_bytes(Zeroizing::new(bytes)),
            Err(error) if error.kind() == IoErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("failed to read {KEY_FILE_NAME}")
                });
            }
        }

        let key = Self::generate()?;
        let mut options = tokio::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);

        match options.open(&path).await {
            Ok(mut file) => {
                file.write_all(key.0.expose_secret())
                    .await
                    .context("failed to write the SSH key file")?;
                file.sync_all()
                    .await
                    .context("failed to write the SSH key file")?;
                Ok(key)
            }
            Err(error) if error.kind() == IoErrorKind::AlreadyExists => {
                let bytes =
                    tokio::fs::read(&path).await.with_context(|| {
                        format!("failed to read {KEY_FILE_NAME}")
                    })?;
                Self::from_file_bytes(Zeroizing::new(bytes))
            }
            Err(error) => Err(error)
                .with_context(|| format!("failed to create {KEY_FILE_NAME}")),
        }
    }

    fn from_file_bytes(bytes: Zeroizing<Vec<u8>>) -> crate::Result<Self> {
        let bytes: [u8; KEY_LEN] = bytes
            .as_slice()
            .try_into()
            .map_err(|_| ErrorKind::SshSecretUnreadable)?;
        Ok(Self::from_bytes(bytes))
    }

    fn cipher(&self) -> crate::Result<LessSafeKey> {
        let key = UnboundKey::new(&AES_256_GCM, self.0.expose_secret())
            .map_err(|_| anyhow::anyhow!("invalid SSH encryption key"))?;
        Ok(LessSafeKey::new(key))
    }

    fn aad(id: &str) -> Vec<u8> {
        [AAD_PREFIX, id.as_bytes()].concat()
    }

    pub fn encrypt(
        &self,
        id: &str,
        secret: &SecretString,
    ) -> crate::Result<Vec<u8>> {
        let mut nonce_bytes = [0u8; NONCE_LEN];
        SystemRandom::new()
            .fill(&mut nonce_bytes)
            .map_err(|_| anyhow::anyhow!("failed to generate a nonce"))?;

        let mut in_out =
            Zeroizing::new(secret.expose_secret().as_bytes().to_vec());
        self.cipher()?
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce_bytes),
                Aad::from(Self::aad(id)),
                &mut *in_out,
            )
            .map_err(|_| anyhow::anyhow!("failed to encrypt the secret"))?;

        let mut blob = Vec::with_capacity(1 + NONCE_LEN + in_out.len());
        blob.push(BLOB_VERSION);
        blob.extend_from_slice(&nonce_bytes);
        blob.extend_from_slice(&in_out);
        Ok(blob)
    }

    pub fn decrypt(
        &self,
        id: &str,
        blob: &[u8],
    ) -> crate::Result<SecretString> {
        let unreadable = || ErrorKind::SshSecretUnreadable;

        let (&version, rest) = blob.split_first().ok_or_else(unreadable)?;
        if version != BLOB_VERSION || rest.len() < NONCE_LEN {
            return Err(unreadable().into());
        }
        let (nonce, ciphertext) = rest.split_at(NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(nonce)
            .map_err(|_| unreadable())?;

        let mut in_out = Zeroizing::new(ciphertext.to_vec());
        let plaintext = self
            .cipher()?
            .open_in_place(nonce, Aad::from(Self::aad(id)), &mut in_out)
            .map_err(|_| unreadable())?;
        let plaintext =
            std::str::from_utf8(plaintext).map_err(|_| unreadable())?;
        Ok(SecretString::from(plaintext.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::tests::secret;

    fn key() -> SecretKey {
        SecretKey::from_bytes([7u8; KEY_LEN])
    }

    #[test]
    fn round_trips() {
        let key = key();
        for value in ["", "hunter2", "pässwörd with spaces and 日本語"] {
            let blob = key.encrypt("server-1", &secret(value)).unwrap();
            let decrypted = key.decrypt("server-1", &blob).unwrap();
            assert_eq!(decrypted.expose_secret(), value);
        }
    }

    #[test]
    fn blobs_do_not_contain_the_plaintext_and_use_fresh_nonces() {
        let key = key();
        let first = key.encrypt("server-1", &secret("hunter2")).unwrap();
        let second = key.encrypt("server-1", &secret("hunter2")).unwrap();

        assert_ne!(first, second);
        assert!(!first.windows(7).any(|window| window == b"hunter2"));
        assert_eq!(first[0], BLOB_VERSION);
    }

    #[test]
    fn detects_tampering_with_every_byte() {
        let key = key();
        let blob = key.encrypt("server-1", &secret("hunter2")).unwrap();

        for index in 0..blob.len() {
            let mut tampered = blob.clone();
            tampered[index] ^= 0x01;
            assert!(
                key.decrypt("server-1", &tampered).is_err(),
                "flipping byte {index} was not detected"
            );
        }
    }

    #[test]
    fn rejects_truncated_and_empty_blobs() {
        let key = key();
        let blob = key.encrypt("server-1", &secret("hunter2")).unwrap();

        assert!(key.decrypt("server-1", &[]).is_err());
        assert!(key.decrypt("server-1", &blob[..NONCE_LEN]).is_err());
        assert!(key.decrypt("server-1", &blob[..blob.len() - 1]).is_err());
    }

    #[test]
    fn rejects_the_wrong_key_and_the_wrong_server() {
        let key = key();
        let blob = key.encrypt("server-1", &secret("hunter2")).unwrap();

        let other = SecretKey::from_bytes([8u8; KEY_LEN]);
        assert!(other.decrypt("server-1", &blob).is_err());
        assert!(key.decrypt("server-2", &blob).is_err());
    }

    #[test]
    fn decryption_failures_use_the_unreadable_error_code() {
        let error = key().decrypt("server-1", b"garbage").unwrap_err();
        assert!(matches!(
            error.downcast_ref::<ErrorKind>(),
            Some(ErrorKind::SshSecretUnreadable)
        ));
    }

    #[tokio::test]
    async fn creates_and_reloads_the_key_file() {
        let dir = tempfile::tempdir().unwrap();

        let created = SecretKey::load_or_create(dir.path()).await.unwrap();
        let on_disk = std::fs::read(dir.path().join(KEY_FILE_NAME)).unwrap();
        assert_eq!(on_disk.len(), KEY_LEN);

        let reloaded = SecretKey::load_or_create(dir.path()).await.unwrap();
        let blob = created.encrypt("server-1", &secret("hunter2")).unwrap();
        assert_eq!(
            reloaded.decrypt("server-1", &blob).unwrap().expose_secret(),
            "hunter2"
        );
    }

    #[tokio::test]
    async fn never_regenerates_a_malformed_key_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(KEY_FILE_NAME);
        std::fs::write(&path, b"too short").unwrap();

        assert!(SecretKey::load_or_create(dir.path()).await.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"too short");
    }
}
