use rusqlite::{params, OptionalExtension};

use super::{json_column, now_ms, Db};
use crate::error::{AppError, AppResult};
use crate::tools::mcp::{Config, McpTool, Record, Transport};

impl Db {
    pub(crate) fn tool_setting(&self, key: &str) -> AppResult<Option<String>> {
        Ok(self
            .lock()?
            .query_row(
                "SELECT value FROM tool_settings WHERE key = ?1",
                [key],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub(crate) fn set_tool_setting(&self, key: &str, value: Option<&str>) -> AppResult<()> {
        let connection = self.lock()?;
        if let Some(value) = value {
            connection.execute(
                "INSERT INTO tool_settings (key, value, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                (key, value, now_ms()),
            )?;
        } else {
            connection.execute("DELETE FROM tool_settings WHERE key = ?1", [key])?;
        }
        Ok(())
    }

    pub(crate) fn mcp_records(&self) -> AppResult<Vec<Record>> {
        let connection = self.lock()?;
        let mut statement = connection.prepare(
            "SELECT id, name, enabled, transport, command, args, url, env, headers, allowed_tools, tools, updated_at
             FROM mcp_servers ORDER BY name, id",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(Record {
                config: Config {
                    id: row.get(0)?,
                    name: row.get(1)?,
                    enabled: row.get(2)?,
                    transport: if row.get::<_, String>(3)? == "http" {
                        Transport::Http
                    } else {
                        Transport::Stdio
                    },
                    command: row.get(4)?,
                    args: json_column(row, 5)?,
                    url: row.get(6)?,
                    allowed_tools: json_column(row, 9)?,
                },
                env: json_column(row, 7)?,
                headers: json_column(row, 8)?,
                tools: json_column(row, 10)?,
                revision: row.get(11)?,
            })
        })?;
        rows.collect::<Result<_, _>>().map_err(Into::into)
    }

    pub(crate) fn mcp_save_record(&self, record: &Record) -> AppResult<()> {
        let config = &record.config;
        self.lock()?.execute(
            "INSERT INTO mcp_servers (id, name, enabled, transport, command, args, url, env, headers, allowed_tools, tools, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name, enabled=excluded.enabled, transport=excluded.transport,
                 command=excluded.command, args=excluded.args, url=excluded.url, env=excluded.env,
                 headers=excluded.headers, allowed_tools=excluded.allowed_tools, tools=excluded.tools, updated_at=excluded.updated_at",
            params![
                config.id, config.name, config.enabled, config.transport.as_str(), config.command, encode(&config.args)?,
                config.url, encode(&record.env)?, encode(&record.headers)?, encode(&config.allowed_tools)?,
                encode(&record.tools)?, record.revision,
            ],
        )?;
        Ok(())
    }

    pub(crate) fn mcp_delete_record(&self, id: &str) -> AppResult<()> {
        self.lock()?
            .execute("DELETE FROM mcp_servers WHERE id = ?1", [id])?;
        Ok(())
    }

    pub(crate) fn mcp_set_tools(&self, record: &Record, tools: &[McpTool]) -> AppResult<bool> {
        Ok(self.lock()?.execute(
            "UPDATE mcp_servers SET tools = ?3 WHERE id = ?1 AND updated_at = ?2",
            params![record.config.id, record.revision, encode(tools)?],
        )? != 0)
    }
}

fn encode(value: &(impl serde::Serialize + ?Sized)) -> AppResult<String> {
    serde_json::to_string(value).map_err(|error| AppError::internal(error.to_string()))
}
