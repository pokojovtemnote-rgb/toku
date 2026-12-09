use crate::engine::process::platform as process;
pub(crate) mod dispatch;
pub(crate) mod files;
pub(crate) mod mcp;
pub(crate) mod terminal;
pub(crate) mod web;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

use self::files::Edit;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Toggles {
    pub files: bool,
    pub terminal: bool,
    pub web: bool,
    pub mcp: bool,
}

#[derive(Clone, PartialEq, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase"
)]
pub(crate) enum Approval {
    Edit {
        edit_id: String,
        path: String,
        diff: String,
    },
    Terminal {
        command: String,
        cwd: String,
        danger: bool,
        unconfined: bool,
    },
    Mcp {
        server: String,
        tool: String,
    },
}

struct StoredEdit {
    workspace: PathBuf,
    root: files::Identity,
    edit: Edit,
}

#[derive(Default)]
pub(crate) struct ToolState {
    edits: Mutex<HashMap<String, StoredEdit>>,
    pub mcp_settings: Mutex<()>,
}

impl ToolState {
    pub(crate) fn lock_mcp(&self) -> AppResult<std::sync::MutexGuard<'_, ()>> {
        self.mcp_settings
            .lock()
            .map_err(|_| AppError::internal("MCP settings lock is poisoned"))
    }
    pub(crate) fn apply(
        &self,
        workspace: &Path,
        root: files::Workspace,
        edit: Edit,
    ) -> AppResult<()> {
        let mut edits = self
            .edits
            .lock()
            .map_err(|_| AppError::internal("Edit registry lock is poisoned"))?;
        if edits.len() >= 128 {
            return Err(AppError::new(
                "edit_limit",
                "Too many edits in this session",
                false,
            ));
        }
        let identity = root.identity()?;
        edit.apply(&root)?;
        edits.insert(
            edit.id.clone(),
            StoredEdit {
                workspace: workspace.to_owned(),
                root: identity,
                edit,
            },
        );
        Ok(())
    }

    pub(crate) fn rollback(&self, id: &str, workspace: Option<&Path>) -> AppResult<()> {
        let mut edits = self
            .edits
            .lock()
            .map_err(|_| AppError::internal("Edit registry lock is poisoned"))?;
        let stored = edits
            .get(id)
            .filter(|stored| Some(stored.workspace.as_path()) == workspace)
            .ok_or_else(|| {
                AppError::new(
                    "edit_not_found",
                    "This edit is no longer available to roll back",
                    false,
                )
            })?;
        let root = files::Workspace::open(&stored.workspace)?;
        if root.identity()? != stored.root {
            return Err(AppError::new(
                "edit_conflict",
                "The selected workspace has changed",
                false,
            ));
        }
        stored.edit.rollback(&root)?;
        edits.remove(id);
        Ok(())
    }
}
