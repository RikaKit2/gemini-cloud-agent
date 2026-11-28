use clap::{Parser, Subcommand};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const DEFAULT_AGENT: &str = "antigravity-preview-09-2026";
pub const RESEARCH_AGENT: &str = "deep-research-preview-04-2026";

#[derive(Parser, Debug)]
#[command(
    name = "gemini-cloud-agent",
    about = "Gemini Cloud Managed Agents CLI\nАвтономный запуск и опрос фоновых агентов (Antigravity & Deep Research) в облаке Google."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    #[command(about = "Запустить фоновую задачу в облачной песочнице")]
    Start {
        #[arg(help = "Текст задачи для агента")]
        prompt: String,

        #[arg(
            long,
            help = "Имя базового агента (по умолчанию: antigravity-preview-09-2026)"
        )]
        agent: Option<String>,

        #[arg(
            long,
            help = "Использовать агента глубокого ресёрча (deep-research-preview-04-2026)"
        )]
        research: bool,

        #[arg(
            long,
            help = "Переиспользовать существующую песочницу (environment_id)"
        )]
        env: Option<String>,

        #[arg(
            short = 'c',
            long = "continue",
            help = "Продолжить в песочнице последней задачи"
        )]
        r#continue: bool,

        #[arg(
            short = 'f',
            long = "file",
            help = "Загрузить локальный файл в песочницу (/workspace/<name>)"
        )]
        file: Vec<PathBuf>,

        #[arg(long, help = "Клонировать GitHub репозиторий в песочницу")]
        repo: Option<String>,

        #[arg(
            long,
            help = "Путь назначения в песочнице для репозитория (по умолчанию: /workspace/<имя>)"
        )]
        repo_target: Option<String>,

        #[arg(
            long,
            help = "Загрузить данные из Google Cloud Storage (gs://bucket/path)"
        )]
        gcs: Option<String>,

        #[arg(
            long,
            help = "Путь назначения в песочнице для GCS (по умолчанию: /workspace/data/)"
        )]
        gcs_target: Option<String>,

        #[arg(long, help = "Отключить исходящий сетевой доступ в песочнице")]
        disable_network: bool,

        #[arg(
            long,
            help = "Разрешить доступ к домену (можно указывать несколько раз)"
        )]
        allow_domain: Vec<String>,
    },

    #[command(about = "Проверить статус задачи")]
    Status {
        #[arg(help = "ID задачи (по умолчанию последняя)")]
        id: Option<String>,

        #[arg(
            short = 'w',
            long = "watch",
            help = "Следить за выполнением в реальном времени до завершения"
        )]
        watch: bool,
    },

    #[command(about = "Показать список всех задач")]
    List,

    #[command(about = "Вывести финальный текст выполненной задачи")]
    Get {
        #[arg(help = "ID задачи")]
        id: String,
    },

    #[command(about = "Скачать сгенерированные файлы из песочницы")]
    Download {
        #[arg(help = "ID задачи или environment_id")]
        id: String,

        #[arg(short, long, help = "Папка для сохранения")]
        output: Option<PathBuf>,

        #[arg(
            short = 'x',
            long = "extract",
            help = "Автоматически распаковать tar-архив после скачивания"
        )]
        extract: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Completed,
    Failed,
    Running,
    Other,
}

impl TaskState {
    pub fn from_status(status: &str) -> Self {
        match status.to_lowercase().as_str() {
            "completed" | "done" | "succeeded" => Self::Completed,
            "failed" | "error" | "cancelled" => Self::Failed,
            "running" | "in_progress" => Self::Running,
            _ => Self::Other,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed)
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Task {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default = "default_status")]
    pub status: String,
    pub created_at: String,
}

fn default_status() -> String {
    "unknown".to_string()
}

#[derive(Serialize, Debug, Clone)]
#[serde(untagged)]
pub enum EnvironmentSpec {
    Named(String),
    Custom(CustomEnvironment),
}

#[derive(Serialize, Debug, Clone)]
pub struct CustomEnvironment {
    #[serde(rename = "type")]
    pub env_type: String,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub sources: Vec<SourceSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub network: Option<NetworkSpec>,
}

#[derive(Serialize, Debug, Clone)]
#[serde(tag = "type")]
pub enum SourceSpec {
    #[serde(rename = "inline")]
    Inline { content: String, target: String },
    #[serde(rename = "repository")]
    Repository { source: String, target: String },
    #[serde(rename = "gcs")]
    Gcs { source: String, target: String },
}

#[derive(Serialize, Debug, Clone)]
#[serde(untagged)]
pub enum NetworkSpec {
    Disabled(String),
    Config(NetworkConfig),
}

#[derive(Serialize, Debug, Clone)]
pub struct NetworkConfig {
    pub allowlist: Vec<NetworkAllowlistRule>,
}

#[derive(Serialize, Debug, Clone)]
pub struct NetworkAllowlistRule {
    pub domain: String,
}

#[derive(Serialize, Debug)]
pub struct CreateInteractionRequest<'a> {
    pub agent: &'a str,
    pub environment: EnvironmentSpec,
    pub input: &'a str,
    pub background: bool,
}

#[derive(Deserialize, Debug, Clone)]
pub struct InteractionResponse {
    pub id: String,
    pub environment_id: Option<String>,
    pub environment: Option<String>,
    pub status: Option<String>,
    pub agent: Option<String>,
    pub steps: Option<Vec<Step>>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Step {
    #[serde(rename = "type")]
    pub step_type: Option<String>,
    pub name: Option<String>,
    pub arguments: Option<serde_json::Value>,
    pub content: Option<Vec<ContentItem>>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct ContentItem {
    #[serde(rename = "type")]
    pub content_type: Option<String>,
    pub text: Option<String>,
}

impl InteractionResponse {
    pub fn resolved_environment_id(&self) -> Option<&str> {
        self.environment_id
            .as_deref()
            .or(self.environment.as_deref())
    }

    pub fn extract_output_text(&self) -> Option<String> {
        let steps = self.steps.as_ref()?;
        let parts: Vec<&str> = steps
            .iter()
            .filter(|step| step.step_type.as_deref() == Some("model_output"))
            .flat_map(|step| step.content.as_deref().unwrap_or(&[]))
            .filter(|item| item.content_type.as_deref() == Some("text"))
            .filter_map(|item| item.text.as_deref())
            .collect();

        match parts.is_empty() {
            true => None,
            false => Some(parts.concat()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_environment_id_with_fallback() {
        let primary = InteractionResponse {
            id: "1".into(),
            environment_id: Some("env-a".into()),
            environment: Some("env-b".into()),
            status: None,
            agent: None,
            steps: None,
        };
        assert_eq!(primary.resolved_environment_id(), Some("env-a"));

        let fallback = InteractionResponse {
            id: "2".into(),
            environment_id: None,
            environment: Some("env-b".into()),
            status: None,
            agent: None,
            steps: None,
        };
        assert_eq!(fallback.resolved_environment_id(), Some("env-b"));
    }

    #[test]
    fn extracts_concatenated_model_output_text() {
        let resp = InteractionResponse {
            id: "1".into(),
            environment_id: None,
            environment: None,
            status: Some("completed".into()),
            agent: None,
            steps: Some(vec![
                Step {
                    step_type: Some("tool_call".into()),
                    name: Some("bash".into()),
                    arguments: None,
                    content: Some(vec![ContentItem {
                        content_type: Some("text".into()),
                        text: Some("ignored".into()),
                    }]),
                },
                Step {
                    step_type: Some("model_output".into()),
                    name: None,
                    arguments: None,
                    content: Some(vec![
                        ContentItem {
                            content_type: Some("text".into()),
                            text: Some("Hello, ".into()),
                        },
                        ContentItem {
                            content_type: Some("image".into()),
                            text: Some("skip".into()),
                        },
                        ContentItem {
                            content_type: Some("text".into()),
                            text: Some("world!".into()),
                        },
                    ]),
                },
            ]),
        };

        assert_eq!(resp.extract_output_text().as_deref(), Some("Hello, world!"));
    }

    #[test]
    fn classifies_task_states() {
        assert_eq!(TaskState::from_status("COMPLETED"), TaskState::Completed);
        assert!(TaskState::from_status("failed").is_terminal());
        assert_eq!(TaskState::from_status("in_progress"), TaskState::Running);
        assert!(!TaskState::from_status("in_progress").is_terminal());
        assert_eq!(TaskState::from_status("queued"), TaskState::Other);
    }
}
