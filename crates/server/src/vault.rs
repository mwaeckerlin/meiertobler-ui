//! Keeps the SmartGuard login of the recorder in the database. The password is encrypted with
//! AES-256-GCM; the key is a file in the data directory and never enters the database, so a copy
//! of the database alone does not hold the password.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

/// The name of the key file in the data directory.
pub const KEY_FILE: &str = "recorder.key";

const KEY_BYTES: usize = 32;

pub struct Vault {
    key: LessSafeKey,
}

/// Why the key of the data directory cannot be used; `code` names the case for the interface:
/// `directory_missing`, `not_writable`, `key_invalid` or `key_unreadable`.
#[derive(Clone, Debug, PartialEq)]
pub struct VaultError {
    pub code: &'static str,
    pub message: String,
}

impl std::fmt::Display for VaultError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

fn random(bytes: &mut [u8]) {
    getrandom::fill(bytes).expect("the operating system provides random numbers");
}

fn key_of(bytes: &[u8]) -> Result<LessSafeKey, String> {
    UnboundKey::new(&AES_256_GCM, bytes).map(LessSafeKey::new).map_err(|_| "the key has the wrong length".to_owned())
}

impl Vault {
    /// Opens the key file of the data directory, and creates it with mode 0600 on first use.
    pub fn open(directory: &Path) -> Result<Vault, VaultError> {
        let file: PathBuf = directory.join(KEY_FILE);
        let error = |code: &'static str, message: String| VaultError { code, message };
        match std::fs::read_to_string(&file) {
            Ok(text) => {
                let text = text.trim();
                let invalid = || error("key_invalid", format!("the key file {} holds no hexadecimal key of {KEY_BYTES} bytes", file.display()));
                if text.len() != 2 * KEY_BYTES || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(invalid());
                }
                let bytes = (0..text.len() / 2)
                    .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16))
                    .collect::<Result<Vec<u8>, _>>()
                    .map_err(|_| invalid())?;
                Ok(Vault { key: key_of(&bytes).map_err(|m| error("key_invalid", m))? })
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let mut bytes = [0u8; KEY_BYTES];
                random(&mut bytes);
                let mut created = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&file).map_err(|e| {
                    let code = if e.kind() == std::io::ErrorKind::NotFound { "directory_missing" } else { "not_writable" };
                    error(code, format!("the key file {} cannot be created: {e}", file.display()))
                })?;
                if let Err(e) = created.write_all(crate::trust::hex(&bytes).as_bytes()) {
                    // a partial key file would be refused at the next start
                    let _ = std::fs::remove_file(&file);
                    return Err(error("not_writable", format!("the key file {} cannot be written: {e}", file.display())));
                }
                Ok(Vault { key: key_of(&bytes).map_err(|m| error("key_invalid", m))? })
            }
            Err(e) => Err(error("key_unreadable", format!("the key file {} cannot be read: {e}", file.display()))),
        }
    }

    /// A vault with a key given directly, for the tests.
    pub fn with_key(bytes: &[u8; KEY_BYTES]) -> Vault {
        Vault { key: key_of(bytes).expect("a key of 32 bytes") }
    }

    /// The password encrypted for one user; the user name is part of what the encryption protects.
    pub fn seal(&self, username: &str, password: &str) -> String {
        let mut nonce = [0u8; NONCE_LEN];
        random(&mut nonce);
        let mut buffer = password.as_bytes().to_vec();
        self.key
            .seal_in_place_append_tag(Nonce::assume_unique_for_key(nonce), Aad::from(username.as_bytes()), &mut buffer)
            .expect("AES-256-GCM encrypts a short text");
        let mut sealed = nonce.to_vec();
        sealed.extend_from_slice(&buffer);
        STANDARD.encode(sealed)
    }

    /// The password of `seal`, or why it cannot be decrypted: another key, another user, or damage.
    pub fn unseal(&self, username: &str, sealed: &str) -> Result<String, String> {
        let bytes = STANDARD.decode(sealed).map_err(|_| "the stored password is no base64 text".to_owned())?;
        if bytes.len() < NONCE_LEN {
            return Err("the stored password is too short".into());
        }
        let (nonce, rest) = bytes.split_at(NONCE_LEN);
        let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| "the stored password has no valid nonce".to_owned())?;
        let mut buffer = rest.to_vec();
        let plain = self
            .key
            .open_in_place(nonce, Aad::from(username.as_bytes()), &mut buffer)
            .map_err(|_| "the stored password does not decrypt with the key of this installation".to_owned())?;
        String::from_utf8(plain.to_vec()).map_err(|_| "the stored password is no text".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn directory(name: &str) -> PathBuf {
        let directory = std::env::temp_dir().join(format!("meiertobler-ui-vault-{name}-{}", crate::session::random_token()));
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn a_password_comes_back_and_is_not_readable_in_the_sealed_text() {
        let vault = Vault::with_key(&[7u8; 32]);
        let sealed = vault.seal("installer", "Secret-1!ä");
        assert!(!sealed.contains("Secret"), "{sealed}");
        assert_eq!(vault.unseal("installer", &sealed).unwrap(), "Secret-1!ä");
        assert_ne!(vault.seal("installer", "Secret-1!ä"), sealed, "every sealing has its own nonce");
    }

    #[test]
    fn another_key_another_user_or_damage_is_refused() {
        let vault = Vault::with_key(&[7u8; 32]);
        let sealed = vault.seal("installer", "Secret-1!");
        assert!(Vault::with_key(&[8u8; 32]).unseal("installer", &sealed).is_err());
        assert!(vault.unseal("someone", &sealed).is_err());
        assert!(vault.unseal("installer", "not base64 !").is_err());
        assert!(vault.unseal("installer", "AAAA").is_err());
        let mut damaged = STANDARD.decode(&sealed).unwrap();
        let last = damaged.len() - 1;
        damaged[last] ^= 1;
        assert!(vault.unseal("installer", &STANDARD.encode(damaged)).is_err());
    }

    #[test]
    fn an_unusable_data_directory_names_its_case() {
        use std::os::unix::fs::PermissionsExt;
        let directory = directory("unusable");
        let missing = Vault::open(&directory.join("absent")).err().expect("a missing directory is refused");
        assert_eq!(missing.code, "directory_missing", "{missing}");
        // the key file is a directory: it exists and cannot be read
        std::fs::create_dir(directory.join(KEY_FILE)).unwrap();
        let unreadable = Vault::open(&directory).err().expect("an unreadable key file is refused");
        assert_eq!(unreadable.code, "key_unreadable", "{unreadable}");
        std::fs::remove_dir(directory.join(KEY_FILE)).unwrap();
        // a directory the user cannot write; a user who can write it anyway (root) cannot show the case
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o555)).unwrap();
        if std::fs::File::create(directory.join("probe")).is_err() {
            let unwritable = Vault::open(&directory).err().expect("an unwritable directory is refused");
            assert_eq!(unwritable.code, "not_writable", "{unwritable}");
            assert!(!directory.join(KEY_FILE).exists(), "no key file is left behind");
        }
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o755)).unwrap();
        let _ = std::fs::remove_file(directory.join("probe"));
        std::fs::remove_dir_all(&directory).unwrap();
    }

    #[test]
    fn the_key_file_is_created_private_and_reopened_with_the_same_key() {
        use std::os::unix::fs::PermissionsExt;
        let directory = directory("file");
        let first = Vault::open(&directory).unwrap();
        let mode = std::fs::metadata(directory.join(KEY_FILE)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let sealed = first.seal("installer", "Secret-1!");
        let second = Vault::open(&directory).unwrap();
        assert_eq!(second.unseal("installer", &sealed).unwrap(), "Secret-1!", "a restart keeps the key");
        let key = std::fs::read_to_string(directory.join(KEY_FILE)).unwrap();
        let refusal = |text: &str| {
            std::fs::write(directory.join(KEY_FILE), text).unwrap();
            let refused = Vault::open(&directory).err().expect("the key file is refused");
            assert_eq!(refused.code, "key_invalid");
            refused.message
        };
        assert!(refusal("abcd").contains("hexadecimal"));
        assert!(refusal(&"zz".repeat(32)).contains("hexadecimal"));
        assert!(refusal(&format!("{key}a")).contains("hexadecimal"), "a 65th character is no key");
        assert!(refusal(&key[..63]).contains("hexadecimal"), "an odd length is no key");
        assert!(refusal(&"é".repeat(32)).contains("hexadecimal"));
        // upper case and a trailing line end are the same key
        std::fs::write(directory.join(KEY_FILE), format!("{}\n", key.to_uppercase())).unwrap();
        assert_eq!(Vault::open(&directory).unwrap().unseal("installer", &sealed).unwrap(), "Secret-1!");
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
