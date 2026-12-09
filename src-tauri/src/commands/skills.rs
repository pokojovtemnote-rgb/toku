use tauri::State;

use crate::error::AppResult;
use crate::skills::{self, SkillSave, SkillView};
use crate::state::AppState;

#[tauri::command]
pub fn skills_list(state: State<'_, AppState>) -> AppResult<Vec<SkillView>> {
    skills::list(&state.db)
}

#[tauri::command]
pub fn skills_save(req: SkillSave, state: State<'_, AppState>) -> AppResult<SkillView> {
    skills::save(&state.db, req)
}

#[tauri::command]
pub fn skills_delete(id: String, state: State<'_, AppState>) -> AppResult<()> {
    skills::delete(&state.db, &id)
}

#[tauri::command]
pub fn skills_set_enabled(id: String, enabled: bool, state: State<'_, AppState>) -> AppResult<()> {
    skills::set_enabled(&state.db, &id, enabled)
}

#[tauri::command]
pub fn skills_import(path: String, state: State<'_, AppState>) -> AppResult<SkillView> {
    skills::import(&state.db, &path)
}
