use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::db::Db;
use crate::error::{AppError, AppResult};

const MAX_NAME_CHARS: usize = 80;
const MAX_DESCRIPTION_CHARS: usize = 200;
const MAX_INSTRUCTIONS_BYTES: usize = 64 * 1024;
const MAX_SKILL_FILE_BYTES: usize = 256 * 1024;
const MAX_SKILL_PROMPT_CHARS: usize = 8000;
const SKILLS_SETTING: &str = "skills";

const PROMPT_HEADER: &str = "You have the following skills. Follow them when relevant.";
const PROMPT_OMITTED: &str =
    "\n\nAdditional selected skills were omitted because the context limit was reached.";

static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

/// The application data directory is resolved once during startup. Keeping it
/// process-wide lets chat prompt injection reach the same skills the commands
/// read without threading a new field through every existing call site.
pub(crate) fn set_data_dir(path: PathBuf) {
    let _ = DATA_DIR.set(path);
}

fn data_dir() -> Option<PathBuf> {
    DATA_DIR.get().cloned()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Global,
    Project,
}

impl Source {
    fn as_str(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project => "project",
        }
    }

    fn id(self, slug: &str) -> String {
        format!("{}:{slug}", self.as_str())
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SkillView {
    pub id: String,
    pub name: String,
    pub description: String,
    pub source: &'static str,
    pub enabled: bool,
    pub instructions: String,
    pub tokens: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SkillSave {
    pub id: Option<String>,
    pub name: String,
    pub description: String,
    pub instructions: String,
}

struct ParsedSkill {
    name: String,
    description: String,
    instructions: String,
}

fn invalid(code: &'static str, message: impl Into<String>) -> AppError {
    AppError::new(code, message, false)
}

fn io_error(context: &str, error: std::io::Error) -> AppError {
    invalid("skills_io", format!("{context}: {error}"))
}

fn not_found() -> AppError {
    invalid("skills_not_found", "The skill no longer exists")
}

fn project_readonly() -> AppError {
    invalid(
        "skills_project_readonly",
        "Project skills are read-only. Edit them in the workspace folder",
    )
}

fn token_count(instructions: &str) -> u32 {
    let chars = instructions.chars().count();
    u32::try_from(chars.div_ceil(4)).unwrap_or(u32::MAX)
}

/// Built-in starter skills. They are written once so users can edit or delete
/// them like any other global skill, and they stay disabled until enabled.
const BUILTINS: [(&str, &str, &str, &str); 3] = [
    (
        "code-review",
        "Code Review",
        "Review code for defects, edge cases, and missing tests.",
        "Review the code for correctness, clarity, and risk before suggesting changes.\n\n- Read the surrounding module and follow its conventions.\n- Check behavior against the inputs, edge cases, and error paths.\n- Flag real defects first: crashes, data loss, security, races, and silent failures.\n- Prefer the smallest fix that preserves the existing design.\n- Mention missing tests for changed behavior.\n- Separate blocking issues from optional polish.",
    ),
    (
        "git-commit",
        "Git Commit Helper",
        "Write a conventional commit message from the current diff.",
        "Turn the current diff into a clear conventional commit message.\n\n- Read the diff and group related changes into one logical commit.\n- Use Conventional Commits: feat, fix, refactor, perf, test, docs, build, chore.\n- Subject: imperative mood, lowercase, at most 72 characters, no trailing period.\n- Add a body only when the reason or tradeoff is not obvious; wrap at 72 columns.\n- Name affected modules or behaviors, not file-by-file mechanics.\n- Do not mention tooling, the assistant, or that tests were run unless relevant.",
    ),
    (
        "concise-explainer",
        "Concise Explainer",
        "Explain a technical idea clearly with a concrete example.",
        "Explain technical ideas in plain language without losing accuracy.\n\n- Start with a one-sentence answer in the reader's own terms.\n- Define a term only if the reader needs it to follow the next sentence.\n- Use a small concrete example, then connect it back to the original question.\n- Call out the common misconception when one is likely.\n- Prefer short sentences and active voice; skip filler and hype.\n- End with the practical takeaway or next step.",
    ),
];

pub(crate) fn sync_builtins(data_dir: &Path) -> AppResult<()> {
    let root = data_dir.join("skills");
    fs::create_dir_all(&root).map_err(|error| io_error("Create skills folder", error))?;
    for (slug, name, description, instructions) in BUILTINS {
        let folder = root.join(slug);
        if folder.exists() {
            continue;
        }
        fs::create_dir_all(&folder)
            .map_err(|error| io_error("Create starter skill folder", error))?;
        let content = render_skill(name, description, instructions);
        fs::write(folder.join("SKILL.md"), content)
            .map_err(|error| io_error("Write starter skill", error))?;
    }
    Ok(())
}

pub(crate) fn list(db: &Db) -> AppResult<Vec<SkillView>> {
    let enabled: HashSet<String> = enabled_ids(db)?.into_iter().collect();
    let mut skills = Vec::new();
    let mut seen = HashSet::new();

    if let Some(dir) = data_dir() {
        let root = dir.join("skills");
        scan(
            &root,
            Source::Global,
            &root,
            None,
            &enabled,
            &mut skills,
            &mut seen,
        );
    }

    if let Some(workspace) = db.tool_setting("workspace")? {
        let workspace = workspace.trim();
        if !workspace.is_empty() {
            if let Ok(root) = fs::canonicalize(workspace) {
                if root.is_dir() {
                    for relative in [".toku/skills", ".agents/skills"] {
                        scan(
                            &root.join(relative),
                            Source::Project,
                            &root,
                            Some(&root),
                            &enabled,
                            &mut skills,
                            &mut seen,
                        );
                    }
                }
            }
        }
    }

    Ok(skills)
}

fn scan(
    dir: &Path,
    source: Source,
    containment_root: &Path,
    guard_root: Option<&Path>,
    enabled: &HashSet<String>,
    out: &mut Vec<SkillView>,
    seen: &mut HashSet<String>,
) {
    if guard_root.is_some_and(|root| has_symlink_between(root, dir)) {
        return;
    }
    let Ok(dir) = fs::canonicalize(dir) else {
        return;
    };
    let Ok(containment) = fs::canonicalize(containment_root) else {
        return;
    };
    if !dir.starts_with(&containment) {
        return;
    }
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    let mut entries: Vec<_> = entries.filter_map(Result::ok).collect();
    entries.sort_by_key(|entry| entry.file_name());

    for entry in entries {
        let folder = entry.path();
        let Ok(metadata) = fs::symlink_metadata(&folder) else {
            continue;
        };
        if metadata.file_type().is_symlink() || !metadata.is_dir() {
            continue;
        }
        let file = folder.join("SKILL.md");
        let Ok(metadata) = fs::symlink_metadata(&file) else {
            continue;
        };
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            continue;
        }
        let Ok(file) = fs::canonicalize(&file) else {
            continue;
        };
        if !file.starts_with(&dir) || !file.starts_with(&containment) {
            continue;
        }
        let Ok(content) = fs::read_to_string(&file) else {
            continue;
        };
        if content.len() > MAX_SKILL_FILE_BYTES {
            continue;
        }
        let slug = folder
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if slug.is_empty() {
            continue;
        }
        let id = source.id(&slug);
        if !seen.insert(id.clone()) {
            continue;
        }
        let parsed = parse_skill(&content, &slug);
        out.push(SkillView {
            id: id.clone(),
            name: parsed.name,
            description: parsed.description,
            source: source.as_str(),
            enabled: enabled.contains(&id),
            tokens: token_count(&parsed.instructions),
            instructions: parsed.instructions,
        });
    }
}

fn has_symlink_between(root: &Path, path: &Path) -> bool {
    let Ok(relative) = path.strip_prefix(root) else {
        return true;
    };
    let mut current = root.to_path_buf();
    for component in relative.components() {
        current.push(component.as_os_str());
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() => return true,
            Ok(_) => {}
            Err(_) => return true,
        }
    }
    false
}

fn parse_skill(content: &str, fallback_name: &str) -> ParsedSkill {
    let text = content.strip_prefix('\u{feff}').unwrap_or(content);
    let mut name = None;
    let mut description = None;
    let mut frontmatter = Vec::new();
    let mut instructions = text.to_string();
    let mut lines = text.lines();

    if lines.next().is_some_and(|line| line.trim() == "---") {
        let mut body = Vec::new();
        let mut closed = false;
        for line in lines {
            if !closed {
                if line.trim() == "---" {
                    closed = true;
                } else {
                    frontmatter.push(line);
                }
            } else {
                body.push(line);
            }
        }
        if closed {
            instructions = body.join("\n");
            for line in frontmatter {
                let Some((key, value)) = line.split_once(':') else {
                    continue;
                };
                match key.trim().to_ascii_lowercase().as_str() {
                    "name" => name = Some(unquote(value)),
                    "description" => description = Some(unquote(value)),
                    _ => {}
                }
            }
        }
    }

    let instructions = instructions.trim().to_string();
    let name = name
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| fallback_name.to_string());
    let description = description
        .filter(|description| !description.is_empty())
        .unwrap_or_else(|| fallback_description(&instructions));
    ParsedSkill {
        name,
        description,
        instructions,
    }
}

fn unquote(value: &str) -> String {
    let value = value.trim();
    let bytes = value.as_bytes();
    if bytes.len() >= 2 {
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'"' && last == b'"') || (first == b'\'' && last == b'\'') {
            return value[1..value.len() - 1].trim().to_string();
        }
    }
    value.to_string()
}

fn fallback_description(instructions: &str) -> String {
    let line = instructions
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    line.chars().take(MAX_DESCRIPTION_CHARS).collect()
}

fn render_skill(name: &str, description: &str, instructions: &str) -> String {
    format!(
        "---\nname: {}\ndescription: {}\n---\n\n{}\n",
        yaml_string(name),
        yaml_string(description),
        instructions.trim()
    )
}

fn yaml_string(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

fn enabled_ids(db: &Db) -> AppResult<Vec<String>> {
    let Some(raw) = db.tool_setting(SKILLS_SETTING)? else {
        return Ok(Vec::new());
    };
    Ok(serde_json::from_str::<Vec<String>>(&raw).unwrap_or_default())
}

fn save_enabled(db: &Db, ids: &[String]) -> AppResult<()> {
    let mut unique = Vec::new();
    let mut seen = HashSet::new();
    for id in ids {
        if seen.insert(id.clone()) {
            unique.push(id.clone());
        }
    }
    let raw =
        serde_json::to_string(&unique).map_err(|error| AppError::internal(error.to_string()))?;
    db.set_tool_setting(SKILLS_SETTING, Some(&raw))
}

fn global_root() -> AppResult<PathBuf> {
    data_dir()
        .map(|dir| dir.join("skills"))
        .ok_or_else(|| invalid("skills_io", "The skills data folder is unavailable"))
}

fn validate_name(name: &str) -> AppResult<String> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > MAX_NAME_CHARS
        || name.contains('\n')
        || name.contains('\r')
    {
        return Err(invalid(
            "skills_name",
            "Skill names must be a single line of 80 characters or fewer",
        ));
    }
    Ok(name.to_string())
}

fn validate_description(description: &str) -> AppResult<String> {
    let description = description.trim();
    if description.chars().count() > MAX_DESCRIPTION_CHARS
        || description.contains('\n')
        || description.contains('\r')
    {
        return Err(invalid(
            "skills_description",
            "Skill descriptions must be a single line of 200 characters or fewer",
        ));
    }
    Ok(description.to_string())
}

fn validate_instructions(instructions: &str) -> AppResult<String> {
    let instructions = instructions.trim();
    if instructions.len() > MAX_INSTRUCTIONS_BYTES {
        return Err(invalid(
            "skills_instructions",
            "Skill instructions must be at most 64 KiB",
        ));
    }
    if instructions.contains('\0') {
        return Err(invalid(
            "skills_invalid",
            "Skill instructions contain unsupported characters",
        ));
    }
    Ok(instructions.to_string())
}

fn slugify(name: &str) -> String {
    let mut slug = String::new();
    for character in name.chars().flat_map(char::to_lowercase) {
        if character.is_ascii_alphanumeric() {
            slug.push(character);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_matches('-');
    let mut slug: String = slug.chars().take(48).collect();
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        "skill".into()
    } else {
        slug
    }
}

fn unique_slug(root: &Path, name: &str) -> String {
    let base = slugify(name);
    let mut candidate = base.clone();
    let mut index = 2;
    while root.join(&candidate).exists() {
        let suffix = format!("-{index}");
        let keep = 48usize.saturating_sub(suffix.len());
        let stem: String = base.chars().take(keep).collect();
        candidate = format!("{}{suffix}", stem.trim_end_matches('-'));
        index += 1;
    }
    candidate
}

fn safe_component(slug: &str) -> bool {
    let mut components = Path::new(slug).components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
}

fn split_id(id: &str) -> AppResult<(Source, &str)> {
    let Some((source, slug)) = id.split_once(':') else {
        return Err(not_found());
    };
    let source = match source {
        "global" => Source::Global,
        "project" => Source::Project,
        _ => return Err(not_found()),
    };
    if !safe_component(slug) {
        return Err(not_found());
    }
    Ok((source, slug))
}

pub(crate) fn save(db: &Db, request: SkillSave) -> AppResult<SkillView> {
    let name = validate_name(&request.name)?;
    let description = validate_description(&request.description)?;
    let instructions = validate_instructions(&request.instructions)?;

    let root = global_root()?;
    fs::create_dir_all(&root).map_err(|error| io_error("Create skills folder", error))?;
    let slug = match request.id {
        Some(id) => {
            let (source, slug) = split_id(&id)?;
            if source != Source::Global {
                return Err(project_readonly());
            }
            if !root.join(slug).is_dir() {
                return Err(not_found());
            }
            slug.to_string()
        }
        None => unique_slug(&root, &name),
    };

    let folder = root.join(&slug);
    fs::create_dir_all(&folder).map_err(|error| io_error("Create skill folder", error))?;
    let content = render_skill(&name, &description, &instructions);
    fs::write(folder.join("SKILL.md"), content).map_err(|error| io_error("Write skill", error))?;

    let enabled = enabled_ids(db)?.into_iter().collect::<HashSet<_>>();
    let id = Source::Global.id(&slug);
    Ok(SkillView {
        id: id.clone(),
        name,
        description,
        source: Source::Global.as_str(),
        enabled: enabled.contains(&id),
        tokens: token_count(&instructions),
        instructions,
    })
}

pub(crate) fn delete(db: &Db, id: &str) -> AppResult<()> {
    let (source, slug) = split_id(id)?;
    if source != Source::Global {
        return Err(project_readonly());
    }
    let root = global_root()?;
    let Ok(root) = fs::canonicalize(&root) else {
        return Err(not_found());
    };
    let folder = root.join(slug);
    let Ok(folder) = fs::canonicalize(&folder) else {
        return Err(not_found());
    };
    if folder == root || !folder.starts_with(&root) || !folder.is_dir() {
        return Err(not_found());
    }
    fs::remove_dir_all(&folder).map_err(|error| io_error("Delete skill", error))?;

    let mut enabled = enabled_ids(db)?;
    enabled.retain(|enabled| enabled != id);
    save_enabled(db, &enabled)
}

pub(crate) fn set_enabled(db: &Db, id: &str, enabled: bool) -> AppResult<()> {
    if !list(db)?.iter().any(|skill| skill.id == id) {
        return Err(not_found());
    }
    let mut ids = enabled_ids(db)?;
    ids.retain(|existing| existing != id);
    if enabled {
        ids.push(id.to_string());
    }
    save_enabled(db, &ids)
}

pub(crate) fn import(db: &Db, path: &str) -> AppResult<SkillView> {
    let metadata = fs::metadata(path).map_err(|error| io_error("Read skill file", error))?;
    if !metadata.is_file() {
        return Err(invalid("skills_import", "Choose a SKILL.md file"));
    }
    if metadata.len() > MAX_INSTRUCTIONS_BYTES as u64 {
        return Err(invalid(
            "skills_too_large",
            "SKILL.md files must be at most 64 KiB",
        ));
    }
    let bytes = fs::read(path).map_err(|error| io_error("Read skill file", error))?;
    if bytes.len() > MAX_INSTRUCTIONS_BYTES {
        return Err(invalid(
            "skills_too_large",
            "SKILL.md files must be at most 64 KiB",
        ));
    }
    let content = String::from_utf8(bytes).map_err(|_| {
        invalid(
            "skills_import",
            "The selected file is not valid UTF-8 Markdown",
        )
    })?;
    if content.contains('\0') {
        return Err(invalid(
            "skills_import",
            "The selected file does not look like Markdown text",
        ));
    }
    let fallback = Path::new(path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "skill".into());
    let parsed = parse_skill(&content, &fallback);
    save(
        db,
        SkillSave {
            id: None,
            name: parsed.name,
            description: parsed.description,
            instructions: parsed.instructions,
        },
    )
}

/// Builds the system turn injected into a chat request. Only enabled skills
/// that the user explicitly selected are included.
pub(crate) fn prompt_for(db: &Db, selected: &[String]) -> AppResult<Option<String>> {
    if selected.is_empty() {
        return Ok(None);
    }
    let selected: HashSet<&str> = selected.iter().map(String::as_str).collect();
    let skills = list(db)?;
    let mut text = String::from(PROMPT_HEADER);
    let mut included = 0;
    let mut omitted = false;
    let limit = MAX_SKILL_PROMPT_CHARS.saturating_sub(PROMPT_OMITTED.chars().count());

    for skill in skills
        .iter()
        .filter(|skill| skill.enabled && selected.contains(skill.id.as_str()))
    {
        let block = format!("\n\n## {}\n{}", skill.name, skill.instructions.trim());
        let next = text.chars().count() + block.chars().count();
        if next > limit {
            omitted = true;
            break;
        }
        text.push_str(&block);
        included += 1;
    }

    if included == 0 {
        return Ok(None);
    }
    if omitted {
        text.push_str(PROMPT_OMITTED);
    }
    Ok(Some(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_frontmatter_and_falls_back_for_missing_fields() {
        let parsed = parse_skill(
            "---\nname: \"Deep Work\"\ndescription: 'Focus without noise'\ntools: [Read, Edit]\n---\n\nDo one thing.\nThen stop.\n",
            "fallback",
        );
        assert_eq!(parsed.name, "Deep Work");
        assert_eq!(parsed.description, "Focus without noise");
        assert_eq!(parsed.instructions, "Do one thing.\nThen stop.");

        let fallback = parse_skill("# Heading\n\nFirst real line\n", "folder-slug");
        assert_eq!(fallback.name, "folder-slug");
        assert_eq!(fallback.description, "# Heading");
    }

    #[test]
    fn slugs_are_stable_and_sanitized() {
        assert_eq!(slugify("Code Review!"), "code-review");
        assert_eq!(slugify("  ---  "), "skill");
        assert!(slugify(&"a".repeat(120)).len() <= 48);
        assert!(safe_component("code-review"));
        assert!(!safe_component(".."));
        assert!(!safe_component("a/b"));
    }
}
