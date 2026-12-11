use std::path::Path;
use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::desktop::DesktopSettings;
use crate::error::AppError;
use crate::secrets::SecretStore;

mod chats;
mod models;
mod providers;
mod tools;
pub(crate) use models::not_found;

const SETTINGS_KEY: &str = "app";
const DESKTOP_SETTINGS_KEY: &str = "desktop";
const CURRENT_SCHEMA_VERSION: i64 = 6;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub revision: u64,
    pub ctx_limit: Option<u32>,
    pub preferred_backend: Option<String>,
    pub web_provider: Option<String>,
    pub reduced_motion_override: Option<String>,
    pub last_model_id: Option<String>,
    pub hf_token: String,
    #[serde(default)]
    pub onboarding_completed: bool,
    pub ui_scale: String,
    pub language: Option<String>,
    pub web_images: bool,
    pub auto_update_check: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            revision: 1,
            ctx_limit: None,
            preferred_backend: None,
            web_provider: None,
            reduced_motion_override: None,
            last_model_id: None,
            hf_token: String::new(),
            onboarding_completed: false,
            ui_scale: "normal".into(),
            language: None,
            web_images: true,
            auto_update_check: true,
        }
    }
}

pub struct Db {
    connection: Mutex<Connection>,
}

impl Db {
    pub fn open(path: &Path) -> Result<Self, AppError> {
        let connection = Connection::open(path)?;
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;

        let db = Self {
            connection: Mutex::new(connection),
        };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> Result<(), AppError> {
        let mut connection = self.lock()?;
        let tx = connection.transaction()?;
        let version: i64 = tx.query_row("PRAGMA user_version", [], |row| row.get(0))?;

        if version < 1 {
            tx.execute_batch(include_str!("../../migrations/0001_settings.sql"))?;
        }
        if version < 2 {
            tx.execute_batch(include_str!("../../migrations/0002_models.sql"))?;
        }
        if version < 3 {
            tx.execute_batch(include_str!("../../migrations/0003_phase5.sql"))?;
        }
        if version < 4 {
            models::repair_quantization(&tx)?;
        }
        if version < 5 {
            tx.execute_batch(include_str!("../../migrations/0004_phase6.sql"))?;
        }
        if version < 6 {
            let mut statement = tx.prepare("PRAGMA table_info(messages)")?;
            let columns = statement
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            drop(statement);
            if !columns.iter().any(|name| name == "tool_steps") {
                tx.execute_batch(include_str!("../../migrations/0005_tool_steps.sql"))?;
            }
        }
        if version < CURRENT_SCHEMA_VERSION {
            tx.pragma_update(None, "user_version", CURRENT_SCHEMA_VERSION)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn load_desktop_settings(&self) -> Result<DesktopSettings, AppError> {
        let raw: Option<String> = self
            .lock()?
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                [DESKTOP_SETTINGS_KEY],
                |row| row.get(0),
            )
            .optional()?;
        raw.map_or_else(
            || Ok(DesktopSettings::default()),
            |json| serde_json::from_str(&json).map_err(|error| AppError::db(error.to_string())),
        )
    }

    pub(crate) fn save_desktop_settings(&self, settings: DesktopSettings) -> Result<(), AppError> {
        let json = serde_json::to_string(&settings)
            .map_err(|error| AppError::internal(error.to_string()))?;
        self.lock()?.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            (DESKTOP_SETTINGS_KEY, json, now_ms()),
        )?;
        Ok(())
    }

    pub fn load_settings(&self) -> Result<Settings, AppError> {
        let mut settings = self.read_settings()?;
        settings.hf_token.clear();
        Ok(settings)
    }

    fn read_settings(&self) -> Result<Settings, AppError> {
        let connection = self.lock()?;
        let raw: Option<String> = connection
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                [SETTINGS_KEY],
                |row| row.get(0),
            )
            .optional()?;

        match raw {
            Some(json) => Ok(settings_from_json(&json).unwrap_or_default()),
            None => Ok(Settings::default()),
        }
    }

    pub fn migrate_hf_token(&self, secrets: &dyn SecretStore) -> Result<(), AppError> {
        let connection = self.lock()?;
        if let Some(token) = legacy_hf_token(&connection)? {
            // A prior migration may have written the credential before a DB failure.
            if !secrets.has_hf_token()? {
                secrets.set_hf_token(Some(&token))?;
            }
            Self::clear_legacy_hf_token(&connection)?;
        }
        Ok(())
    }

    pub fn set_hf_token(
        &self,
        secrets: &dyn SecretStore,
        token: Option<&str>,
    ) -> Result<bool, AppError> {
        let connection = self.lock()?;
        let token = token.map(str::trim).filter(|token| !token.is_empty());
        secrets.set_hf_token(token)?;
        Self::clear_legacy_hf_token(&connection)?;
        Ok(token.is_some())
    }

    fn clear_legacy_hf_token(connection: &Connection) -> Result<(), AppError> {
        connection.execute(
            "UPDATE settings SET value = json_set(value, '$.hfToken', '')
             WHERE key = ?1 AND json_valid(value)",
            [SETTINGS_KEY],
        )?;
        Ok(())
    }

    pub fn save_settings(&self, mut settings: Settings) -> Result<Settings, AppError> {
        settings.hf_token.clear();
        settings.revision = settings.revision.saturating_add(1);
        let json = serde_json::to_string(&settings)
            .map_err(|error| AppError::internal(error.to_string()))?;
        let now = now_ms();

        let connection = self.lock()?;
        if legacy_hf_token(&connection)?.is_some() {
            return Err(AppError::new("keyring_unavailable", "Move the existing Hugging Face token into the system credential store before changing settings", true));
        }
        connection.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            (SETTINGS_KEY, json, now),
        )?;

        Ok(settings)
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, Connection>, AppError> {
        self.connection
            .lock()
            .map_err(|_| AppError::internal("database lock is poisoned"))
    }
}

fn legacy_hf_token(connection: &Connection) -> Result<Option<String>, AppError> {
    let token: Option<String> = connection.query_row(
        "SELECT CASE WHEN json_valid(value) THEN
           CASE WHEN json_type(value, '$.hfToken') = 'text' THEN json_extract(value, '$.hfToken') END
         END FROM settings WHERE key = ?1",
        [SETTINGS_KEY],
        |row| row.get::<_, Option<String>>(0),
    ).optional()?.flatten();
    Ok(token.filter(|token| !token.is_empty()))
}

fn settings_from_json(raw: &str) -> serde_json::Result<Settings> {
    let mut value: serde_json::Value = serde_json::from_str(raw)?;
    if let Some(fields) = value.as_object_mut() {
        let legacy = fields.remove("preferredCtx");
        if let Some(legacy) = legacy.filter(|value| value.as_u64().is_some_and(|ctx| ctx != 8192)) {
            fields.entry("ctxLimit").or_insert(legacy);
        }
    }
    serde_json::from_value(value)
}

pub(crate) fn now_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn json_column<T: serde::de::DeserializeOwned>(
    row: &rusqlite::Row<'_>,
    index: usize,
) -> rusqlite::Result<T> {
    serde_json::from_str(&row.get::<_, String>(index)?).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            index,
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

pub(crate) fn json_column_opt(
    row: &rusqlite::Row<'_>,
    index: usize,
) -> rusqlite::Result<Option<serde_json::Value>> {
    let raw: Option<String> = row.get(index)?;
    raw.map(|raw| {
        serde_json::from_str(&raw).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(
                index,
                rusqlite::types::Type::Text,
                Box::new(error),
            )
        })
    })
    .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemorySecrets;

    #[test]
    fn migrates_legacy_hf_token_and_cannot_repopulate_it_through_settings() {
        let db = Db::open(Path::new(":memory:")).unwrap();
        let secrets = MemorySecrets::default();
        db.lock()
            .unwrap()
            .execute(
                "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, 0)",
                (
                    SETTINGS_KEY,
                    r#"{"revision":7,"hfToken":"legacy","onboardingCompleted":true}"#,
                ),
            )
            .unwrap();
        assert!(db.load_settings().unwrap().hf_token.is_empty());
        assert_eq!(
            db.save_settings(Settings::default()).unwrap_err().code,
            "keyring_unavailable"
        );
        db.migrate_hf_token(&secrets).unwrap();
        assert_eq!(secrets.hf_token().unwrap().as_deref(), Some("legacy"));
        let mut settings = db.read_settings().unwrap();
        assert_eq!(settings.revision, 7);
        assert!(settings.onboarding_completed);
        assert!(settings.hf_token.is_empty());
        settings.hf_token = "ignored".into();
        assert!(db.save_settings(settings).unwrap().hf_token.is_empty());
        assert!(db.read_settings().unwrap().hf_token.is_empty());
        assert!(!db.set_hf_token(&secrets, None).unwrap());
        assert!(!secrets.has_hf_token().unwrap());
    }

    #[test]
    fn onboarding_defaults_to_false_for_legacy_settings() {
        let settings = settings_from_json(r#"{"revision":7,"hfToken":"legacy"}"#).unwrap();
        let json = serde_json::to_value(settings).unwrap();
        assert_eq!(json["onboardingCompleted"], false);
        assert_eq!(json["revision"], 7);
        assert_eq!(json["hfToken"], "legacy");
    }

    #[test]
    fn onboarding_completion_survives_reopening_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("app.db");
        let db = Db::open(&path).unwrap();
        let settings = settings_from_json(r#"{"onboardingCompleted":true}"#).unwrap();
        db.save_settings(settings).unwrap();
        drop(db);

        let reopened = Db::open(&path).unwrap();
        let json = serde_json::to_value(reopened.load_settings().unwrap()).unwrap();
        assert_eq!(json["onboardingCompleted"], true);
    }

    #[test]
    fn settings_migrate_legacy_context_and_respect_explicit_auto() {
        for (raw, expected) in [
            (r#"{"preferredCtx":8192}"#, serde_json::Value::Null),
            (r#"{"preferredCtx":16384}"#, 16384.into()),
            (
                r#"{"preferredCtx":16384,"ctxLimit":null}"#,
                serde_json::Value::Null,
            ),
            (r#"{"preferredCtx":16384,"ctxLimit":2048}"#, 2048.into()),
            (r#"{"ctxLimit":8192}"#, 8192.into()),
            ("{}", serde_json::Value::Null),
        ] {
            let settings = settings_from_json(raw).unwrap();
            let serialized = serde_json::to_value(settings).unwrap();
            assert_eq!(serialized.get("ctxLimit"), Some(&expected), "{raw}");
            assert!(serialized.get("preferredCtx").is_none());
        }
    }
}

#[cfg(test)]
mod desktop_tests {
    use super::*;
    use crate::desktop::{DesktopSettings, HotkeyPreset};

    #[test]
    fn desktop_settings_default_and_round_trip_independent_of_app_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.db");
        let db = Db::open(&path).unwrap();
        let initial = db.load_desktop_settings().unwrap();
        assert_eq!(initial.hotkey_preset, HotkeyPreset::Alt);
        assert!(initial.hotkey_enabled);
        assert!(!initial.close_to_tray);

        let prefs = DesktopSettings {
            hotkey_enabled: false,
            hotkey_preset: HotkeyPreset::CtrlShift,
            close_to_tray: true,
        };
        db.save_desktop_settings(prefs).unwrap();
        db.save_settings(Settings {
            language: Some("ru".into()),
            ..Settings::default()
        })
        .unwrap();
        drop(db);

        let db = Db::open(&path).unwrap();
        assert_eq!(db.load_desktop_settings().unwrap(), prefs);
        assert_eq!(db.load_settings().unwrap().language.as_deref(), Some("ru"));
    }
}
