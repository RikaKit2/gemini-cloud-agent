use anyhow::{Context, Result, bail};
use std::fs::File;
use std::io;
use std::path::Path;
use ureq::Body;
use ureq::config::Config;
use ureq::http::Response;

use crate::types::{CreateInteractionRequest, EnvironmentSpec, InteractionResponse};

const BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";

pub struct Client {
    api_key: String,
    agent: ureq::Agent,
}

impl Client {
    pub fn new(api_key: String) -> Self {
        let agent = ureq::Agent::new_with_config(Config::default());
        Self { api_key, agent }
    }

    /// Запускает новую фоновую задачу в Google Interactions API.
    pub fn start_interaction(
        &self,
        agent_name: &str,
        env_spec: EnvironmentSpec,
        prompt: &str,
    ) -> Result<InteractionResponse> {
        let url = format!("{BASE_URL}/interactions");
        let req_body = CreateInteractionRequest {
            agent: agent_name,
            environment: env_spec,
            input: prompt,
            background: true,
        };
        let json_bytes =
            serde_json::to_vec(&req_body).context("Ошибка сериализации запроса создания задачи")?;

        let resp = self
            .agent
            .post(&url)
            .header("x-goog-api-key", &self.api_key)
            .header("Content-Type", "application/json")
            .send(&json_bytes[..])
            .context("Ошибка выполнения HTTP-запроса к Interactions API")?;

        parse_interaction_response(resp)
    }

    /// Получает статус и шаги выполнения задачи по её ID.
    pub fn get_interaction(&self, id: &str) -> Result<InteractionResponse> {
        let url = format!("{BASE_URL}/interactions/{id}");
        let resp = self
            .agent
            .get(&url)
            .header("x-goog-api-key", &self.api_key)
            .call()
            .with_context(|| format!("Ошибка выполнения запроса для задачи {id}"))?;

        parse_interaction_response(resp)
    }

    /// Скачивает архив артефактов песочницы.
    pub fn download_file(&self, env_id: &str, dest_path: &Path) -> Result<()> {
        let formatted_env_id = format_environment_id(env_id);
        let url = format!("{BASE_URL}/files/{formatted_env_id}:download?alt=media");
        let mut resp = self
            .agent
            .get(&url)
            .header("x-goog-api-key", &self.api_key)
            .call()
            .with_context(|| format!("Ошибка скачивания файлов окружения {env_id}"))?;

        let status = resp.status();
        match status.is_success() {
            true => {}
            false => {
                let body_str = resp.body_mut().read_to_string().unwrap_or_default();
                bail!("Ошибка скачивания {}: {}", status, body_str);
            }
        }

        let mut reader = resp.body_mut().as_reader();
        let mut file = File::create(dest_path)
            .with_context(|| format!("Не удалось создать файл {}", dest_path.display()))?;

        io::copy(&mut reader, &mut file).context("Ошибка сохранения файла архива")?;
        Ok(())
    }
}

fn format_environment_id(env_id: &str) -> String {
    match env_id.starts_with("environment-") {
        true => env_id.to_string(),
        false => format!("environment-{env_id}"),
    }
}

fn parse_interaction_response(mut resp: Response<Body>) -> Result<InteractionResponse> {
    let status = resp.status();
    let body_str = resp
        .body_mut()
        .read_to_string()
        .context("Не удалось прочитать тело ответа API")?;

    match status.is_success() {
        true => serde_json::from_str(&body_str)
            .with_context(|| format!("Не удалось распарсить ответ API: {body_str}")),
        false => bail!("Google API вернул ошибку {}: {}", status, body_str),
    }
}
