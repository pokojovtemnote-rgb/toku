use crate::error::{AppError, AppResult};

const HF_USER: &str = "huggingface";

pub(crate) trait SecretStore: Send + Sync {
    fn get(&self, user: &str) -> AppResult<Option<String>>;
    fn set(&self, user: &str, secret: &str) -> AppResult<()>;
    fn delete(&self, user: &str) -> AppResult<()>;

    fn set_provider_key(&self, id: &str, key: &str) -> AppResult<()> {
        self.set(id, key)
    }

    fn get_provider_key(&self, id: &str) -> AppResult<Option<String>> {
        self.get(id)
    }

    fn delete_provider_key(&self, id: &str) -> AppResult<()> {
        self.delete(id)
    }

    fn has_provider_key(&self, id: &str) -> AppResult<bool> {
        self.get_provider_key(id).map(|key| key.is_some())
    }

    fn set_hf_token(&self, token: Option<&str>) -> AppResult<()> {
        match token.map(str::trim).filter(|token| !token.is_empty()) {
            Some(token) => self.set(HF_USER, token),
            None => self.delete(HF_USER),
        }
    }

    fn hf_token(&self) -> AppResult<Option<String>> {
        self.get(HF_USER)
    }

    fn has_hf_token(&self) -> AppResult<bool> {
        self.hf_token().map(|token| token.is_some())
    }
}

pub(crate) struct Keyring {
    service: String,
}

impl Keyring {
    pub(crate) fn new(data_dir_override: Option<&std::path::Path>) -> Self {
        use sha2::{Digest, Sha256};

        let service = match data_dir_override {
            Some(path) => {
                let digest = Sha256::digest(path.as_os_str().as_encoded_bytes());
                let hex = format!("{digest:x}");
                format!("toku-qa-{}", &hex[..24])
            }
            None => "toku".into(),
        };
        Self { service }
    }
}

impl SecretStore for Keyring {
    fn get(&self, user: &str) -> AppResult<Option<String>> {
        match entry(&self.service, user)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(_) => Err(unavailable()),
        }
    }

    fn set(&self, user: &str, secret: &str) -> AppResult<()> {
        entry(&self.service, user)?
            .set_password(secret)
            .map_err(|_| unavailable())
    }

    fn delete(&self, user: &str) -> AppResult<()> {
        match entry(&self.service, user)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(_) => Err(unavailable()),
        }
    }
}

fn entry(service: &str, user: &str) -> AppResult<keyring::Entry> {
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    return keyring::Entry::new(service, user).map_err(|_| unavailable());
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        let _ = (service, user);
        Err(unavailable())
    }
}

fn unavailable() -> AppError {
    AppError::new(
        "keyring_unavailable",
        "The operating system credential store is unavailable",
        true,
    )
}

#[cfg(test)]
#[derive(Default)]
pub(crate) struct MemorySecrets(std::sync::Mutex<std::collections::HashMap<String, String>>);

#[cfg(test)]
impl SecretStore for MemorySecrets {
    fn get(&self, user: &str) -> AppResult<Option<String>> {
        Ok(self.0.lock().unwrap().get(user).cloned())
    }

    fn set(&self, user: &str, secret: &str) -> AppResult<()> {
        self.0.lock().unwrap().insert(user.into(), secret.into());
        Ok(())
    }

    fn delete(&self, user: &str) -> AppResult<()> {
        self.0.lock().unwrap().remove(user);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn data_directory_overrides_use_distinct_stable_keyring_namespaces() {
        let a = Keyring::new(Some(Path::new("scratch-a"))).service;
        let b = Keyring::new(Some(Path::new("scratch-b"))).service;
        assert_eq!(Keyring::new(None).service, "toku");
        assert!(a.starts_with("toku-qa-"));
        assert_ne!(a, b);
        assert_eq!(a, Keyring::new(Some(Path::new("scratch-a"))).service);
    }
}
