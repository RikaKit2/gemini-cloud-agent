use anyhow::{Result, bail};
use std::env;
use std::process::Command;

/// Безопасно извлекает API-ключ из переменной окружения GEMINI_API_KEY
/// или из Secret Service (KeePassXC) через `secret-tool lookup api gemini`.
pub fn get_api_key() -> Result<String> {
    match key_from_env() {
        Some(key) => Ok(key),
        None => match key_from_secret_tool() {
            Some(key) => Ok(key),
            None => bail!(
                "ОШИБКА: Не удалось получить GEMINI_API_KEY.\n\
                Убедитесь, что KeePassXC запущен с Secret Service или задайте GEMINI_API_KEY в окружении."
            ),
        },
    }
}

fn non_empty_trimmed(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    match trimmed.is_empty() {
        true => None,
        false => Some(trimmed.to_string()),
    }
}

fn key_from_env() -> Option<String> {
    match env::var("GEMINI_API_KEY") {
        Ok(key) => non_empty_trimmed(&key),
        Err(_) => None,
    }
}

fn key_from_secret_tool() -> Option<String> {
    match Command::new("secret-tool")
        .args(["lookup", "api", "gemini"])
        .output()
    {
        Ok(output) if output.status.success() => {
            let raw = String::from_utf8_lossy(&output.stdout);
            non_empty_trimmed(&raw)
        }
        Ok(_) => None,
        Err(err) => {
            eprintln!("Предупреждение: не удалось вызвать secret-tool: {err}");
            None
        }
    }
}
