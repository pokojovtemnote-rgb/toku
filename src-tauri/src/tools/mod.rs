use crate::engine::process::platform as process;
pub(crate) mod dispatch;
pub(crate) mod files;
pub(crate) mod mcp;
pub(crate) mod terminal;
pub(crate) mod web;

use std::collections::VecDeque;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use tokio::sync::{OwnedRwLockReadGuard, RwLock};
use tokio_util::sync::CancellationToken;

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

const ROLLBACK_LIMIT: usize = 128;

struct StoredEdit {
    workspace: PathBuf,
    root: files::Identity,
    edit: Edit,
}

#[derive(Default)]
pub(crate) struct ToolState {
    edits: Mutex<VecDeque<StoredEdit>>,
    pub mcp_settings: Mutex<()>,
    mcp_operations: Arc<RwLock<()>>,
    mcp_shutdown: CancellationToken,
}

impl ToolState {
    pub(crate) async fn run_mcp<T, F: Future<Output = AppResult<T>>>(
        &self,
        operation: impl FnOnce(OwnedRwLockReadGuard<()>) -> F,
    ) -> AppResult<T> {
        let active = self.mcp_operations.clone().read_owned().await;
        tokio::select! {
            biased;
            _ = self.mcp_shutdown.cancelled() => Err(AppError::new("app_shutting_down", "The application is shutting down", false)),
            result = operation(active) => result,
        }
    }

    pub(crate) async fn shutdown_mcp(&self) {
        self.mcp_shutdown.cancel();
        // A cancelled HTTP session keeps its guard until its DELETE completes.
        let _idle = self.mcp_operations.write().await;
    }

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
        let identity = root.identity()?;
        edit.apply(&root)?;
        if edits.len() == ROLLBACK_LIMIT {
            edits.pop_front();
        }
        edits.push_back(StoredEdit {
            workspace: workspace.to_owned(),
            root: identity,
            edit,
        });
        Ok(())
    }

    pub(crate) fn rollback(&self, id: &str) -> AppResult<()> {
        let mut edits = self
            .edits
            .lock()
            .map_err(|_| AppError::internal("Edit registry lock is poisoned"))?;
        let index = edits
            .iter()
            .position(|stored| stored.edit.id == id)
            .ok_or_else(|| {
                AppError::new(
                    "edit_not_found",
                    "This edit is no longer available to roll back",
                    false,
                )
            })?;
        let stored = &edits[index];
        let root = files::Workspace::open(&stored.workspace)?;
        if root.identity()? != stored.root {
            return Err(AppError::new(
                "edit_conflict",
                "The selected workspace has changed",
                false,
            ));
        }
        stored.edit.rollback(&root)?;
        edits.remove(index);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_edits_evict_the_oldest_rollback_record() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path().canonicalize().unwrap();
        let state = ToolState::default();
        let mut ids = Vec::new();
        for index in 0..129 {
            let root = files::Workspace::open(&workspace).unwrap();
            let edit = root.create(&format!("edit-{index}.txt"), "data").unwrap();
            ids.push(edit.id.clone());
            state.apply(&workspace, root, edit).unwrap();
        }
        assert_eq!(state.rollback(&ids[0]).unwrap_err().code, "edit_not_found");
        assert!(dir.path().join("edit-0.txt").exists());
        state.rollback(ids.last().unwrap()).unwrap();
        assert!(!dir.path().join("edit-128.txt").exists());
    }
}
