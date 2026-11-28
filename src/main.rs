mod api;
mod auth;
mod storage;
mod types;

use anyhow::{Context, Result, bail};
use chrono::Utc;
use clap::Parser;
use indexmap::IndexMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use crate::types::{
    Cli, Commands, CustomEnvironment, DEFAULT_AGENT, EnvironmentSpec, InteractionResponse,
    NetworkAllowlistRule, NetworkConfig, NetworkSpec, RESEARCH_AGENT, SourceSpec, Step, Task,
    TaskState,
};

const MAX_INLINE_FILE_BYTES: u64 = 75 * 1024;
const WATCH_POLL_INTERVAL_SECS: u64 = 3;

struct StartEnvironmentArgs {
    env_opt: Option<String>,
    continue_last: bool,
    files: Vec<PathBuf>,
    repo: Option<String>,
    repo_target: Option<String>,
    gcs: Option<String>,
    gcs_target: Option<String>,
    disable_network: bool,
    allow_domains: Vec<String>,
}

enum StepDisplayFormat {
    WatchStream,
    StatusSummary,
}

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::Start {
            prompt,
            agent,
            research,
            env,
            r#continue,
            file,
            repo,
            repo_target,
            gcs,
            gcs_target,
            disable_network,
            allow_domain,
        } => {
            let env_args = StartEnvironmentArgs {
                env_opt: env,
                continue_last: r#continue,
                files: file,
                repo,
                repo_target,
                gcs,
                gcs_target,
                disable_network,
                allow_domains: allow_domain,
            };
            cmd_start(prompt, agent, research, env_args)
        }
        Commands::Status { id, watch } => cmd_status(id, watch),
        Commands::List => {
            cmd_list();
            Ok(())
        }
        Commands::Get { id } => cmd_get(id),
        Commands::Download {
            id,
            output,
            extract,
        } => cmd_download(id, output, extract),
    }
}

fn resolve_agent_name(research: bool, agent_opt: Option<&str>) -> &str {
    match research {
        true => RESEARCH_AGENT,
        false => agent_opt.unwrap_or(DEFAULT_AGENT),
    }
}

fn cmd_start(
    prompt: String,
    agent_opt: Option<String>,
    research: bool,
    env_args: StartEnvironmentArgs,
) -> Result<()> {
    let agent_name = resolve_agent_name(research, agent_opt.as_deref()).to_string();
    let tasks = storage::load_tasks();
    let env_spec = build_environment_spec(env_args, &tasks)?;

    let api_key = auth::get_api_key()?;
    let client = api::Client::new(api_key);

    println!("🚀 Запуск облачного агента [{agent_name}] в песочнице Google...");
    let interaction = client.start_interaction(&agent_name, env_spec, &prompt)?;

    let task_id = interaction.id.clone();
    let env_id = interaction
        .resolved_environment_id()
        .unwrap_or("remote")
        .to_string();

    record_started_task(tasks, &task_id, &env_id, &agent_name, prompt, interaction)?;
    print_started_summary(&task_id, &env_id);
    Ok(())
}

fn build_environment_spec(
    mut args: StartEnvironmentArgs,
    tasks: &IndexMap<String, Task>,
) -> Result<EnvironmentSpec> {
    let env_opt = args.env_opt.take();
    match (args.continue_last, env_opt) {
        (true, _) => resolve_last_environment(tasks),
        (false, Some(env_id)) => {
            println!("🔄 Подключение к существующей песочнице [{env_id}]...");
            Ok(EnvironmentSpec::Named(env_id))
        }
        (false, None) => build_fresh_environment(args),
    }
}

fn resolve_last_environment(tasks: &IndexMap<String, Task>) -> Result<EnvironmentSpec> {
    let last_env = tasks
        .values()
        .rev()
        .find_map(|t| t.environment_id.clone())
        .context("Не найдено предыдущей задачи с сохраненным environment_id для продолжения.")?;
    println!("🔄 Продолжение диалога в существующей песочнице [{last_env}]...");
    Ok(EnvironmentSpec::Named(last_env))
}

fn build_fresh_environment(args: StartEnvironmentArgs) -> Result<EnvironmentSpec> {
    let has_custom = !args.files.is_empty()
        || args.repo.is_some()
        || args.gcs.is_some()
        || args.disable_network
        || !args.allow_domains.is_empty();

    match has_custom {
        false => Ok(EnvironmentSpec::Named("remote".to_string())),
        true => {
            let mut sources = Vec::new();
            append_inline_files(args.files, &mut sources)?;
            append_repo_source(args.repo, args.repo_target, &mut sources);
            append_gcs_source(args.gcs, args.gcs_target, &mut sources);
            let network = build_network_spec(args.disable_network, args.allow_domains);

            Ok(EnvironmentSpec::Custom(CustomEnvironment {
                env_type: "remote".to_string(),
                sources,
                network,
            }))
        }
    }
}

fn append_inline_files(files: Vec<PathBuf>, sources: &mut Vec<SourceSpec>) -> Result<()> {
    for file_path in files {
        let metadata = fs::metadata(&file_path)
            .with_context(|| format!("Не удалось прочитать файл {}", file_path.display()))?;
        match metadata.len() > MAX_INLINE_FILE_BYTES {
            true => bail!(
                "Файл {} (размер {} байт) превышает лимит Google API для inline источников (75 КБ)",
                file_path.display(),
                metadata.len()
            ),
            false => {}
        }

        let content = fs::read_to_string(&file_path)
            .with_context(|| format!("Не удалось прочитать содержимое {}", file_path.display()))?;
        let file_name = file_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("input.txt");
        let target = format!("/workspace/{file_name}");
        println!("📄 Внедрение файла: {} -> {target}", file_path.display());
        sources.push(SourceSpec::Inline { content, target });
    }
    Ok(())
}

fn append_repo_source(
    repo: Option<String>,
    repo_target: Option<String>,
    sources: &mut Vec<SourceSpec>,
) {
    match repo {
        Some(repo_url) => {
            let target = repo_target.unwrap_or_else(|| default_repo_target(&repo_url));
            println!("📦 Внедрение репозитория: {repo_url} -> {target}");
            sources.push(SourceSpec::Repository {
                source: repo_url,
                target,
            });
        }
        None => {}
    }
}

fn default_repo_target(repo_url: &str) -> String {
    let name = repo_url
        .trim_end_matches('/')
        .split('/')
        .next_back()
        .unwrap_or("repo")
        .trim_end_matches(".git");
    format!("/workspace/{name}")
}

fn append_gcs_source(
    gcs: Option<String>,
    gcs_target: Option<String>,
    sources: &mut Vec<SourceSpec>,
) {
    match gcs {
        Some(gcs_url) => {
            let target = gcs_target.unwrap_or_else(|| "/workspace/data/".to_string());
            println!("☁️ Внедрение данных из GCS: {gcs_url} -> {target}");
            sources.push(SourceSpec::Gcs {
                source: gcs_url,
                target,
            });
        }
        None => {}
    }
}

fn build_network_spec(disable_network: bool, allow_domains: Vec<String>) -> Option<NetworkSpec> {
    match (disable_network, allow_domains.is_empty()) {
        (true, _) => {
            println!("🔒 Исходящая сеть в песочнице отключена.");
            Some(NetworkSpec::Disabled("disabled".to_string()))
        }
        (false, false) => {
            println!("🌐 Белый список доменов: {:?}", allow_domains);
            let allowlist = allow_domains
                .into_iter()
                .map(|domain| NetworkAllowlistRule { domain })
                .collect();
            Some(NetworkSpec::Config(NetworkConfig { allowlist }))
        }
        (false, true) => None,
    }
}

fn record_started_task(
    mut tasks: IndexMap<String, Task>,
    task_id: &str,
    env_id: &str,
    agent_name: &str,
    prompt: String,
    interaction: InteractionResponse,
) -> Result<()> {
    let status = interaction.status.unwrap_or_else(|| "running".to_string());
    tasks.insert(
        task_id.to_string(),
        Task {
            id: task_id.to_string(),
            environment_id: Some(env_id.to_string()),
            agent: Some(agent_name.to_string()),
            prompt: Some(prompt),
            status,
            created_at: Utc::now().to_rfc3339(),
        },
    );
    storage::save_tasks(&tasks)
}

fn print_started_summary(task_id: &str, env_id: &str) {
    println!("\n✅ Задача успешно отправлена на серверы Google!");
    println!("🆔 Task ID: {task_id}");
    println!("📦 Environment: {env_id}");
    println!("💤 Ноутбук можно закрывать. Агент продолжит работу автономно.");
    println!("👉 Для проверки статуса выполните: gemini-cloud-agent status {task_id}");
}

fn cmd_status(id_opt: Option<String>, watch: bool) -> Result<()> {
    let tasks = storage::load_tasks();

    let task_id = match id_opt {
        Some(id) => id,
        None => match storage::get_last_task_id(&tasks) {
            Some(last_id) => last_id,
            None => {
                println!("Нет сохраненных задач.");
                return Ok(());
            }
        },
    };

    let api_key = auth::get_api_key()?;
    let client = api::Client::new(api_key);

    match watch {
        true => watch_task(&client, &task_id),
        false => {
            let res = client.get_interaction(&task_id)?;
            update_stored_task(&task_id, &res)?;
            print_status_summary(&task_id, &res);
            Ok(())
        }
    }
}

fn watch_task(client: &api::Client, task_id: &str) -> Result<()> {
    println!("👀 Наблюдение за задачей [{task_id}] (опрос каждые 3 сек, Ctrl+C для выхода)...");
    let mut last_steps_count = 0;

    loop {
        let res = client.get_interaction(task_id)?;
        let status = res.status.as_deref().unwrap_or("unknown");

        last_steps_count = print_new_steps(res.steps.as_deref(), last_steps_count);

        match TaskState::from_status(status).is_terminal() {
            true => {
                println!("\n🏁 Финальный статус: {status}");
                update_stored_task(task_id, &res)?;
                print_task_result(task_id, &res);
                return Ok(());
            }
            false => thread::sleep(Duration::from_secs(WATCH_POLL_INTERVAL_SECS)),
        }
    }
}

fn print_new_steps(steps_opt: Option<&[Step]>, last_steps_count: usize) -> usize {
    match steps_opt {
        Some(steps) if steps.len() > last_steps_count => {
            for (i, step) in steps.iter().enumerate().skip(last_steps_count) {
                print_step(i, step, StepDisplayFormat::WatchStream);
            }
            steps.len()
        }
        _ => last_steps_count,
    }
}

fn print_step(index: usize, step: &Step, format: StepDisplayFormat) {
    let step_type = step.step_type.as_deref().unwrap_or("step");
    let max_chars = match format {
        StepDisplayFormat::WatchStream => 120,
        StepDisplayFormat::StatusSummary => 100,
    };

    match &step.name {
        Some(name) => {
            let args_snippet = format_step_args(step, max_chars);
            match format {
                StepDisplayFormat::WatchStream => {
                    println!("  [{index}] 🔧 {name}: {args_snippet}");
                }
                StepDisplayFormat::StatusSummary => {
                    println!("  [{index}] 🔧 tool={name} {args_snippet}");
                }
            }
        }
        None => println!("  [{index}] 💭 {step_type}"),
    }
}

fn format_step_args(step: &Step, max_chars: usize) -> String {
    match &step.arguments {
        Some(val) => truncate_chars(&val.to_string(), max_chars),
        None => String::new(),
    }
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    match input.chars().count() > max_chars {
        true => {
            let prefix: String = input.chars().take(max_chars).collect();
            format!("{prefix}...")
        }
        false => input.to_string(),
    }
}

fn update_stored_task(task_id: &str, res: &InteractionResponse) -> Result<()> {
    let mut tasks = storage::load_tasks();
    let status = res.status.as_deref().unwrap_or("unknown");
    let agent = res.agent.as_deref().unwrap_or("unknown");

    match tasks.get_mut(task_id) {
        Some(task) => {
            task.status = status.to_string();
            match res.resolved_environment_id() {
                Some(env_id) => task.environment_id = Some(env_id.to_string()),
                None => {}
            }
        }
        None => {
            tasks.insert(
                task_id.to_string(),
                Task {
                    id: task_id.to_string(),
                    environment_id: res.resolved_environment_id().map(str::to_string),
                    agent: Some(agent.to_string()),
                    prompt: None,
                    status: status.to_string(),
                    created_at: Utc::now().to_rfc3339(),
                },
            );
        }
    }

    storage::save_tasks(&tasks)
}

fn print_status_summary(task_id: &str, res: &InteractionResponse) {
    let status = res.status.as_deref().unwrap_or("unknown");
    let agent = res.agent.as_deref().unwrap_or("unknown");
    let env_id = res.resolved_environment_id().unwrap_or("unknown");

    println!("📌 Task ID: {task_id}");
    println!("📦 Окружение: {env_id}");
    println!("Статус: {status}");
    println!("Агент: {agent}");

    match &res.steps {
        Some(steps) if !steps.is_empty() => {
            println!("\n--- ТАЙМЛАЙН ВЫПОЛНЕНИЯ ({}) ---", steps.len());
            for (i, step) in steps.iter().enumerate() {
                print_step(i, step, StepDisplayFormat::StatusSummary);
            }
        }
        _ => {}
    }

    match TaskState::from_status(status) {
        TaskState::Completed => {
            println!("\n🎉 Задача завершена!");
            print_task_result(task_id, res);
        }
        TaskState::Running => {
            println!("⏳ Агент всё ещё работает в облаке Google...");
            println!("👉 Для живого наблюдения запустите: gemini-cloud-agent status {task_id} -w");
        }
        TaskState::Failed | TaskState::Other => {
            println!("Текущее состояние: {status}");
        }
    }
}

fn print_task_result(task_id: &str, res: &InteractionResponse) {
    match res.extract_output_text() {
        Some(output_text) => {
            println!("\n--- РЕЗУЛЬТАТ РАБОТЫ ---\n");
            println!("{output_text}");
        }
        None => {
            println!("Текстовый вывод пуст. Возможно, результат записан в файлы песочницы.");
            println!("Выполните: gemini-cloud-agent download {task_id}");
        }
    }
}

fn cmd_list() {
    let tasks = storage::load_tasks();
    match tasks.is_empty() {
        true => {
            println!("Список задач пуст.");
        }
        false => {
            println!(
                "{:<40} {:<12} {:<28} ДАТА СОЗДАНИЯ",
                "TASK ID", "СТАТУС", "АГЕНТ"
            );
            println!("{}", "-".repeat(105));

            for (t_id, t) in tasks.iter().rev() {
                let agent = t.agent.as_deref().unwrap_or("");
                let created_at = match t.created_at.get(..19) {
                    Some(prefix) => prefix,
                    None => &t.created_at,
                };
                println!("{:<40} {:<12} {:<28} {}", t_id, t.status, agent, created_at);
            }
        }
    }
}

fn cmd_get(id: String) -> Result<()> {
    let api_key = auth::get_api_key()?;
    let client = api::Client::new(api_key);

    let res = client.get_interaction(&id)?;
    match res.extract_output_text() {
        Some(output) => println!("{output}"),
        None => println!("Вывод отсутствует или задача еще выполняется."),
    }

    Ok(())
}

fn cmd_download(id: String, output: Option<PathBuf>, extract: bool) -> Result<()> {
    let tasks = storage::load_tasks();
    let env_id = tasks
        .get(&id)
        .and_then(|t| t.environment_id.as_deref())
        .unwrap_or(&id);

    let out_dir = output.unwrap_or_else(|| PathBuf::from("./downloaded_artifacts"));
    fs::create_dir_all(&out_dir)
        .with_context(|| format!("Не удалось создать папку {}", out_dir.display()))?;

    let archive_path = out_dir.join(format!("snapshot_{env_id}.tar"));

    let api_key = auth::get_api_key()?;
    let client = api::Client::new(api_key);

    println!("📥 Скачивание снимка песочницы [{env_id}]...");
    client.download_file(env_id, &archive_path)?;
    println!("✅ Архив сохранен: {}", archive_path.display());

    match extract {
        true => extract_archive(&archive_path, &out_dir),
        false => {
            println!(
                "👉 Распаковать: tar -xf {} -C {}",
                archive_path.display(),
                out_dir.display()
            );
            Ok(())
        }
    }
}

fn extract_archive(archive_path: &Path, out_dir: &Path) -> Result<()> {
    println!("📂 Распаковка архива в {}...", out_dir.display());
    let status = Command::new("tar")
        .arg("-xf")
        .arg(archive_path)
        .arg("-C")
        .arg(out_dir)
        .status()
        .context("Не удалось запустить команду tar для распаковки архива")?;

    match status.success() {
        true => {
            println!("✨ Файлы успешно распакованы в {}", out_dir.display());
            Ok(())
        }
        false => bail!("Команда tar завершилась с кодом ошибки: {status}"),
    }
}
