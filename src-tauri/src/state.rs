use std::path::PathBuf;
use std::sync::Arc;

use crate::chat::ChatRuntime;
use crate::db::Db;
use crate::download::Downloads;
use crate::engine::{install::EngineStore, EngineRuntime};
use crate::secrets::SecretStore;

pub struct AppState {
    pub db: Db,
    pub engine: EngineRuntime,
    pub engine_store: EngineStore,
    pub models_dir: PathBuf,
    pub downloads: Downloads,
    pub secrets: Arc<dyn SecretStore>,
    pub chat: ChatRuntime,
    pub tools: crate::tools::ToolState,
}
