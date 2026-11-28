use anyhow::{Context, Result};
use indexmap::IndexMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::types::Task;

fn primary_tasks_path() -> PathBuf {
    dirs::cache_dir()
        .unwrap_or_else(|| PathBuf::from("/home/user/.cache"))
        .join("gemini-cloud-agent")
        .join("tasks.json")
}

fn legacy_tasks_path() -> PathBuf {
    PathBuf::from("/home/user/nixos-config/modules/software/development/omp/cache/tasks.json")
}

/// Загружает задачи из кэша (с поддержкой обратной совместимости с tasks.json в репозитории).
pub fn load_tasks() -> IndexMap<String, Task> {
    let primary = primary_tasks_path();
    let legacy = legacy_tasks_path();

    let target_path = match (primary.exists(), legacy.exists()) {
        (true, _) => primary,
        (false, true) => legacy,
        (false, false) => return IndexMap::new(),
    };

    match fs::read_to_string(&target_path) {
        Ok(content) => serde_json::from_str(&content).unwrap_or_default(),
        Err(_) => IndexMap::new(),
    }
}

/// Сохраняет задачи в primary кэш, а также синхронизирует с legacy файлом, если его папка существует.
pub fn save_tasks(tasks: &IndexMap<String, Task>) -> Result<()> {
    let content =
        serde_json::to_string_pretty(tasks).context("Ошибка сериализации списка задач")?;

    let primary = primary_tasks_path();
    ensure_parent_dir(&primary)?;
    fs::write(&primary, &content).context("Не удалось записать задачи в primary кэш")?;

    sync_legacy_tasks(&content);
    Ok(())
}

fn ensure_parent_dir(path: &Path) -> Result<()> {
    match path.parent() {
        Some(parent) => fs::create_dir_all(parent).context("Не удалось создать директорию кэша"),
        None => Ok(()),
    }
}

/// Синхронизация с legacy файлом для бесшовной совместимости с Python-версией.
fn sync_legacy_tasks(content: &str) {
    let legacy = legacy_tasks_path();
    match legacy.parent() {
        Some(parent) if parent.exists() => {
            let _ = fs::write(&legacy, content);
        }
        _ => {}
    }
}

/// Возвращает ID последней созданной задачи (если список не пуст).
pub fn get_last_task_id(tasks: &IndexMap<String, Task>) -> Option<String> {
    tasks.last().map(|(id, _)| id.clone())
}
