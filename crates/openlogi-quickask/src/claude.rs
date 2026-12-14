//! Running Claude Code in print mode and reading its streamed answer.
//!
//! The question goes to `claude -p` on stdin, so no quoting can mangle it, and
//! the answer streams back as newline-delimited JSON events
//! (`--output-format stream-json --include-partial-messages`).

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;

use serde_json::Value;

/// One step of an answer, as the window shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClaudeEvent {
    /// More answer text.
    Text(String),
    /// Claude started using a tool (reading files, searching the code).
    Tool(String),
    /// The answer is complete; `session` continues the conversation.
    Done { session: Option<String> },
    /// The run failed, with what it reported.
    Failed(String),
}

/// What to ask and where.
pub struct Request<'a> {
    /// The question.
    pub prompt: &'a str,
    /// The `--model` alias or name.
    pub model: &'a str,
    /// The repository to answer about, as the launcher sees its path.
    pub repository: Option<&'a str>,
    /// The session to continue, after a first answer.
    pub resume: Option<&'a str>,
}

const QUESTION_SYSTEM_PROMPT: &str = "Você está respondendo numa janela de pergunta rápida. \
     Responda em português do Brasil, de forma direta e curta, usando markdown. \
     Não crie nem edite arquivos.";

const REPOSITORY_SYSTEM_PROMPT: &str = "Você está respondendo perguntas sobre o código do \
     repositório atual. Leia os arquivos que precisar e responda em português do Brasil, de \
     forma direta, citando os caminhos dos arquivos relevantes. Não crie nem edite arquivos.";

/// Quote `text` for a POSIX shell.
fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// `path` as the shell that `launcher` starts can `cd` into it.
///
/// A folder picked in Windows arrives as a Windows path. WSL reaches a drive
/// under `/mnt/<letter>` and its own files without the `\\wsl.localhost\<distro>`
/// share prefix; Git Bash and the other shells take `C:/…` as it is.
pub fn repository_dir(path: &str, launcher: &[String]) -> String {
    let wsl = launcher.first().is_some_and(|program| {
        program.to_ascii_lowercase().ends_with("wsl.exe") || program == "wsl"
    });
    if !wsl {
        return path.replace('\\', "/");
    }
    let unix = path.replace('\\', "/");
    for share in ["//wsl.localhost/", "//wsl$/"] {
        if let Some(rest) = unix.strip_prefix(share) {
            return match rest.split_once('/') {
                Some((_distro, inside)) => format!("/{inside}"),
                None => "/".to_owned(),
            };
        }
    }
    let bytes = unix.as_bytes();
    if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        let drive = char::from(bytes[0]).to_ascii_lowercase();
        let rest = unix[2..].trim_start_matches('/');
        return format!("/mnt/{drive}/{rest}");
    }
    unix
}

/// `path` quoted for the shell, keeping a leading `~/` outside the quotes so
/// the shell still expands it to the home directory.
fn shell_directory(path: &str) -> String {
    match path.strip_prefix("~/") {
        Some(rest) => format!("~/{}", shell_quote(rest)),
        None if path == "~" => "~".to_owned(),
        None => shell_quote(path),
    }
}

/// The shell command line that runs `request`, for the launcher to execute.
pub fn shell_command(request: &Request<'_>) -> String {
    let directory = request
        .repository
        .map_or_else(|| "~".to_owned(), shell_directory);
    let system = if request.repository.is_some() {
        REPOSITORY_SYSTEM_PROMPT
    } else {
        QUESTION_SYSTEM_PROMPT
    };
    let mut command = format!(
        "cd {directory} && claude -p --output-format stream-json --verbose \
         --include-partial-messages --model {} --append-system-prompt {}",
        shell_quote(request.model),
        shell_quote(system),
    );
    if let Some(session) = request.resume {
        command.push_str(" --resume ");
        command.push_str(&shell_quote(session));
    }
    command
}

/// Folds stream-json lines into [`ClaudeEvent`]s.
#[derive(Default)]
pub struct StreamParser {
    /// Partial text arrived for the message being streamed, so its complete
    /// `assistant` copy must not be shown twice.
    streamed: bool,
    session: Option<String>,
}

impl StreamParser {
    /// The events one output line carries; a line that is not JSON carries none.
    pub fn line(&mut self, line: &str) -> Vec<ClaudeEvent> {
        let Ok(value) = serde_json::from_str::<Value>(line.trim()) else {
            return Vec::new();
        };
        if let Some(session) = value.get("session_id").and_then(Value::as_str) {
            self.session = Some(session.to_owned());
        }
        match value.get("type").and_then(Value::as_str) {
            Some("stream_event") => self.stream_event(&value["event"]),
            Some("assistant") if !self.streamed => assistant_text(&value).into_iter().collect(),
            Some("assistant") => {
                // The next message streams afresh.
                self.streamed = false;
                Vec::new()
            }
            Some("result") => {
                let failed = value
                    .get("is_error")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    || value.get("subtype").and_then(Value::as_str) != Some("success");
                if failed {
                    let reason = value
                        .get("result")
                        .and_then(Value::as_str)
                        .unwrap_or("Claude Code não conseguiu responder.");
                    vec![ClaudeEvent::Failed(reason.to_owned())]
                } else {
                    vec![ClaudeEvent::Done {
                        session: self.session.clone(),
                    }]
                }
            }
            _ => Vec::new(),
        }
    }

    fn stream_event(&mut self, event: &Value) -> Vec<ClaudeEvent> {
        match event.get("type").and_then(Value::as_str) {
            Some("content_block_delta") => {
                let delta = &event["delta"];
                match (
                    delta.get("type").and_then(Value::as_str),
                    delta.get("text").and_then(Value::as_str),
                ) {
                    (Some("text_delta"), Some(text)) => {
                        self.streamed = true;
                        vec![ClaudeEvent::Text(text.to_owned())]
                    }
                    _ => Vec::new(),
                }
            }
            Some("content_block_start") => {
                let block = &event["content_block"];
                if block.get("type").and_then(Value::as_str) == Some("tool_use") {
                    let name = block.get("name").and_then(Value::as_str).unwrap_or("tool");
                    vec![ClaudeEvent::Tool(name.to_owned())]
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        }
    }
}

/// The text blocks of a complete `assistant` message.
fn assistant_text(value: &Value) -> Option<ClaudeEvent> {
    let text: String = value["message"]["content"]
        .as_array()?
        .iter()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .collect();
    (!text.is_empty()).then_some(ClaudeEvent::Text(text))
}

/// Run `request` through `launcher` on the current thread, sending each event
/// to `events` until the run ends.
pub fn run(launcher: &[String], request: &Request<'_>, events: &Sender<ClaudeEvent>) {
    let Some((program, args)) = launcher.split_first() else {
        let _ = events.send(ClaudeEvent::Failed(
            "Nenhum launcher configurado em [quick_ask].".into(),
        ));
        return;
    };
    let mut command = Command::new(program);
    command
        .args(args)
        .arg(shell_command(request))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt as _;
        /// `CREATE_NO_WINDOW`: no console flashes up behind the window.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            let _ = events.send(ClaudeEvent::Failed(format!(
                "Não consegui iniciar `{program}`: {error}"
            )));
            return;
        }
    };
    if let Some(mut stdin) = child.stdin.take() {
        // Dropping stdin after the write closes it, which starts the run.
        let _ = stdin.write_all(request.prompt.as_bytes());
    }
    let mut parser = StreamParser::default();
    let mut finished = false;
    if let Some(stdout) = child.stdout.take() {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            for event in parser.line(&line) {
                finished |= matches!(event, ClaudeEvent::Done { .. } | ClaudeEvent::Failed(_));
                if events.send(event).is_err() {
                    let _ = child.kill();
                    return;
                }
            }
        }
    }
    let mut stderr = String::new();
    if let Some(mut pipe) = child.stderr.take() {
        let _ = pipe.read_to_string(&mut stderr);
    }
    let status = child.wait();
    if !finished {
        let detail = stderr.trim();
        let reason = if detail.is_empty() {
            match status {
                Ok(status) => format!("Claude Code terminou sem responder ({status})."),
                Err(error) => format!("Claude Code terminou sem responder: {error}"),
            }
        } else {
            format!("Claude Code terminou sem responder:\n\n```\n{detail}\n```")
        };
        let _ = events.send(ClaudeEvent::Failed(reason));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_reads_the_prompt_from_stdin_and_quotes_paths() {
        let command = shell_command(&Request {
            prompt: "ignored: it goes to stdin",
            model: "opus",
            repository: Some("/home/me/it's here"),
            resume: Some("abc"),
        });
        assert!(command.starts_with(r"cd '/home/me/it'\''s here' && claude -p "));
        assert!(command.contains("--model 'opus'"));
        assert!(command.ends_with("--resume 'abc'"));
        assert!(!command.contains("ignored"));
        assert!(
            shell_command(&Request {
                prompt: "",
                model: "opus",
                repository: None,
                resume: None,
            })
            .starts_with("cd ~ && ")
        );
    }

    #[test]
    fn picked_folders_reach_each_shell() {
        let wsl = vec!["wsl.exe".to_owned(), "-e".to_owned()];
        let bash = vec!["C:\\Program Files\\Git\\bin\\bash.exe".to_owned()];
        assert_eq!(
            repository_dir(r"C:\Users\cairo\feedoo", &wsl),
            "/mnt/c/Users/cairo/feedoo"
        );
        assert_eq!(
            repository_dir(r"\\wsl.localhost\Ubuntu-20.04\home\cairocruz\repo", &wsl),
            "/home/cairocruz/repo"
        );
        assert_eq!(repository_dir(r"\\wsl$\Ubuntu\srv", &wsl), "/srv");
        assert_eq!(repository_dir("~/projetos", &wsl), "~/projetos");
        assert_eq!(
            repository_dir(r"C:\Users\cairo\feedoo", &bash),
            "C:/Users/cairo/feedoo"
        );
    }

    #[test]
    fn home_relative_repositories_still_expand() {
        assert_eq!(shell_directory("~/projetos/it's"), r"~/'projetos/it'\''s'");
        assert_eq!(shell_directory("~"), "~");
        assert_eq!(shell_directory("/srv/repo"), "'/srv/repo'");
    }

    #[test]
    fn streamed_text_is_not_repeated_by_the_complete_message() {
        let mut parser = StreamParser::default();
        assert_eq!(
            parser.line(r#"{"type":"system","subtype":"init","session_id":"s1"}"#),
            vec![]
        );
        assert_eq!(
            parser.line(
                r#"{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Olá"}}}"#
            ),
            vec![ClaudeEvent::Text("Olá".into())]
        );
        assert_eq!(
            parser.line(
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Olá"}]}}"#
            ),
            vec![]
        );
        assert_eq!(
            parser.line(r#"{"type":"result","subtype":"success","is_error":false,"result":"Olá","session_id":"s1"}"#),
            vec![ClaudeEvent::Done {
                session: Some("s1".into())
            }]
        );
    }

    #[test]
    fn a_message_without_partials_is_shown_whole_and_failures_are_reported() {
        let mut parser = StreamParser::default();
        assert_eq!(
            parser.line(
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Read"},{"type":"text","text":"Pronto"}]}}"#
            ),
            vec![ClaudeEvent::Text("Pronto".into())]
        );
        assert_eq!(
            parser.line(
                r#"{"type":"stream_event","event":{"type":"content_block_start","content_block":{"type":"tool_use","name":"Grep"}}}"#
            ),
            vec![ClaudeEvent::Tool("Grep".into())]
        );
        assert_eq!(
            parser.line(r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":"Not logged in"}"#),
            vec![ClaudeEvent::Failed("Not logged in".into())]
        );
        assert_eq!(parser.line("bash: warning"), vec![]);
    }
}
