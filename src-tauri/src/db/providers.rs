use rusqlite::{params, Connection, OptionalExtension, Row};
use uuid::Uuid;

use super::{now_ms, Db};
use crate::error::{AppError, AppResult};
use crate::providers::{
    normalize_base_url, preset, ProviderProfile, ProviderProtocol, ProviderSaveReq,
};
use crate::secrets::SecretStore;

const SELECT: &str =
    "SELECT id, preset, name, base_url, protocol, enabled_models, supports_vision FROM providers";

fn row_profile(row: &Row<'_>) -> rusqlite::Result<ProviderProfile> {
    Ok(ProviderProfile {
        id: row.get(0)?,
        preset: row.get(1)?,
        name: row.get(2)?,
        base_url: row.get(3)?,
        protocol: if row.get::<_, String>(4)? == "anthropic" {
            ProviderProtocol::Anthropic
        } else {
            ProviderProtocol::Openai
        },
        enabled_models: super::json_column(row, 5)?,
        supports_vision: row.get(6)?,
        has_key: false,
    })
}

fn profile(connection: &Connection, id: &str) -> AppResult<ProviderProfile> {
    connection
        .query_row(&format!("{SELECT} WHERE id = ?1"), [id], row_profile)
        .optional()?
        .ok_or_else(|| AppError::new("provider_not_found", "Provider does not exist", false))
}

fn replace_key(secrets: &dyn SecretStore, id: &str, key: Option<&str>) -> AppResult<()> {
    match key.filter(|key| !key.is_empty()) {
        Some(key) => secrets.set_provider_key(id, key),
        None => secrets.delete_provider_key(id),
    }
}

impl Db {
    pub(crate) fn providers(&self, secrets: &dyn SecretStore) -> AppResult<Vec<ProviderProfile>> {
        let connection = self.lock()?;
        let mut query = connection.prepare(&format!("{SELECT} ORDER BY created_at_ms, rowid"))?;
        let mut profiles = query
            .query_map([], row_profile)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for profile in &mut profiles {
            profile.has_key = secrets.has_provider_key(&profile.id)?;
        }
        Ok(profiles)
    }

    pub(crate) fn provider_credentials(
        &self,
        secrets: &dyn SecretStore,
        id: &str,
    ) -> AppResult<(ProviderProfile, Option<String>)> {
        let connection = self.lock()?;
        Ok((profile(&connection, id)?, secrets.get_provider_key(id)?))
    }

    pub(crate) fn save_provider(
        &self,
        secrets: &dyn SecretStore,
        req: ProviderSaveReq,
    ) -> AppResult<ProviderProfile> {
        preset(&req.preset)?;
        let base_url = normalize_base_url(&req.base_url)?;
        let name = req.name.trim();
        if name.is_empty() {
            return Err(AppError::new(
                "provider_invalid",
                "Enter a provider name",
                false,
            ));
        }
        let enabled_models = serde_json::to_string(&req.enabled_models)
            .map_err(|_| AppError::internal("Cannot encode provider models"))?;
        let existing = req.id.is_some();
        let id = req.id.unwrap_or_else(|| Uuid::new_v4().to_string());
        let mut connection = self.lock()?;
        let tx = connection.transaction()?;
        if existing {
            profile(&tx, &id)?;
        }
        let old_key = if existing {
            secrets.get_provider_key(&id)?
        } else {
            None
        };
        tx.execute(
            "INSERT INTO providers (id, preset, name, base_url, protocol, enabled_models, supports_vision, created_at_ms, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)
             ON CONFLICT(id) DO UPDATE SET preset=excluded.preset, name=excluded.name, base_url=excluded.base_url,
                protocol=excluded.protocol, enabled_models=excluded.enabled_models,
                supports_vision=excluded.supports_vision, updated_at_ms=excluded.updated_at_ms",
            params![id, req.preset, name, base_url, req.protocol.as_str(), enabled_models, req.supports_vision, now_ms()],
        )?;
        let mut saved = profile(&tx, &id)?;
        if let Some(key) = req.api_key.as_deref() {
            replace_key(secrets, &id, Some(key))?;
            saved.has_key = !key.is_empty();
        } else {
            saved.has_key = old_key.is_some();
        }
        if let Err(error) = tx.commit() {
            if req.api_key.is_some() {
                replace_key(secrets, &id, old_key.as_deref())?;
            }
            return Err(error.into());
        }
        Ok(saved)
    }

    pub(crate) fn delete_provider(&self, secrets: &dyn SecretStore, id: &str) -> AppResult<()> {
        let mut connection = self.lock()?;
        let tx = connection.transaction()?;
        if tx.execute("DELETE FROM providers WHERE id = ?1", [id])? == 0 {
            return Ok(());
        }
        let key = secrets.get_provider_key(id)?;
        secrets.delete_provider_key(id)?;
        if let Err(error) = tx.commit() {
            if let Some(key) = key {
                secrets.set_provider_key(id, &key)?;
            }
            return Err(error.into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemorySecrets;

    fn request(id: Option<String>, key: Option<&str>) -> ProviderSaveReq {
        ProviderSaveReq {
            id,
            preset: "custom".into(),
            name: "Test provider".into(),
            base_url: "localhost:8080/v1/".into(),
            protocol: ProviderProtocol::Openai,
            enabled_models: vec!["model".into()],
            supports_vision: true,
            api_key: key.map(str::to_owned),
        }
    }

    #[test]
    fn provider_profiles_compute_has_key_without_storing_keys_in_sqlite() {
        let db = Db::open(std::path::Path::new(":memory:")).unwrap();
        let secrets = MemorySecrets::default();
        let profile = db
            .save_provider(&secrets, request(None, Some("secret-for-test")))
            .unwrap();
        assert!(Uuid::parse_str(&profile.id).is_ok());
        let profile_json = serde_json::to_value(&profile).unwrap();
        assert_eq!(profile_json["baseUrl"], "http://localhost:8080/v1");
        assert_eq!(profile_json["hasKey"], true);
        assert_eq!(profile_json["enabledModels"], serde_json::json!(["model"]));
        assert!(profile_json.get("apiKey").is_none());
        let id = profile.id;
        assert!(
            db.save_provider(&secrets, request(Some(id.clone()), None))
                .unwrap()
                .has_key
        );
        assert!(db.providers(&secrets).unwrap()[0].has_key);
        let raw: String = db.lock().unwrap().query_row(
            "SELECT id || preset || name || base_url || protocol || enabled_models FROM providers",
            [], |row| row.get(0)
        ).unwrap();
        assert!(!raw.contains("secret-for-test"));
        assert!(
            !db.save_provider(&secrets, request(Some(id.clone()), Some("")))
                .unwrap()
                .has_key
        );
        assert!(!db.providers(&secrets).unwrap()[0].has_key);
        db.save_provider(
            &secrets,
            request(Some(id.clone()), Some("secret-for-delete")),
        )
        .unwrap();
        db.delete_provider(&secrets, &id).unwrap();
        assert!(db.providers(&secrets).unwrap().is_empty());
        assert!(!secrets.has_provider_key(&id).unwrap());
    }
}
