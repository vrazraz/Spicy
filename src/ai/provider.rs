use super::{review::parse, Error, Result, Worker};
use serde_json::{json, Value};
use std::{env, path::PathBuf, time::Duration};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use url::{Host, Url};

pub(super) const TIMEOUT: Duration = Duration::from_secs(100);
pub(super) const LIMIT: usize = 512 * 1024;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Agent {
    Codex,
    Claude,
    Grok,
    Ollama,
    Studio,
    Api,
}

impl Agent {
    pub fn name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
            Self::Grok => "Grok",
            Self::Ollama => "Ollama",
            Self::Studio => "LM Studio",
            Self::Api => "OpenAI API",
        }
    }
    pub fn http(self) -> bool {
        matches!(self, Self::Api | Self::Ollama | Self::Studio)
    }
}

// Credentials never go into Debug output, process arguments or preferences.
#[derive(Clone)]
pub struct Connection {
    pub agent: Agent,
    pub executable: Option<PathBuf>,
    pub base: String,
    pub model: String,
    pub key: String,
}

impl Connection {
    pub fn new(agent: Agent, executable: Option<PathBuf>) -> Self {
        let base = match agent {
            Agent::Ollama => "http://127.0.0.1:11434/v1",
            Agent::Studio => "http://127.0.0.1:1234/v1",
            Agent::Api => "https://api.openai.com/v1",
            _ => "",
        };
        Self {
            agent,
            executable,
            base: base.into(),
            key: String::new(),
            model: String::new(),
        }
    }
    pub(super) fn connect(&mut self, work: &Worker) -> Result<()> {
        self.model = self.model.trim().to_owned();
        if self.agent.http() {
            self.base = normalize(&self.base)?;
            if self.key.chars().any(char::is_control) {
                return Err(Error::NoLogin);
            }
            if self.model.is_empty() {
                if self.agent == Agent::Api {
                    return Err(Error::NoModel);
                }
                let models = self.http(None, work)?;
                self.model = models["data"]
                    .as_array()
                    .and_then(|res| {
                        res.iter()
                            .filter_map(|m| m["id"].as_str())
                            .find(|s| !s.is_empty() && !s.to_lowercase().contains("embed"))
                    })
                    .ok_or(Error::NoModel)?
                    .to_owned();
            }
        }
        if self.model.len() > 200
            || self.model.starts_with('-')
            || self.model.chars().any(|c| c.is_control() || c == '"')
        {
            return Err(Error::InvalidModel);
        }
        let pong = self.ask(
            r#"Connection test only. Do not use tools. Reply only with this JSON object: {"ok":true}"#,
            work,
        )?;
        if parse::<Value>(&pong)?["ok"] != true {
            return Err(Error::InvalidAnswer);
        }
        Ok(())
    }

    pub(super) fn ask(&self, prompt: &str, work: &Worker) -> Result<String> {
        work.check()?;
        let output = if self.agent.http() {
            let response = self.http(Some(prompt), work)?;
            response["choices"][0]["message"]["content"]
                .as_str()
                .ok_or(Error::InvalidAnswer)?
                .to_owned()
        } else {
            #[cfg(windows)]
            {
                super::windows::ask(self, prompt, work)?
            }
            #[cfg(not(windows))]
            {
                return Err(Error::Start);
            }
        };
        work.check()?;
        Ok(output)
    }

    fn http(&self, prompt: Option<&str>, work: &Worker) -> Result<Value> {
        let client = work.cancel.client.get_or_init(|| {
            let config = ureq::Agent::config_builder()
                .max_redirects(0)
                .timeout_resolve(Some(Duration::from_secs(8)))
                .timeout_connect(Some(Duration::from_secs(8)))
                .timeout_global(Some(TIMEOUT))
                .proxy(None)
                .tls_config(
                    TlsConfig::builder()
                        .provider(TlsProvider::NativeTls)
                        .root_certs(RootCerts::PlatformVerifier)
                        .build(),
                )
                .build();
            ureq::Agent::new_with_config(config)
        });
        // A drop racing with the first client initialization may have seen
        // an empty OnceLock. Check again before sending any data.
        work.check()?;
        let base = normalize(&self.base)?;
        let token = (!self.key.is_empty()).then(|| format!("Bearer {}", self.key));
        let response = if let Some(text) = prompt {
            let mut req = client
                .post(format!("{base}/chat/completions"))
                .header("Content-Type", "application/json");
            if let Some(key) = token {
                req = req.header("Authorization", key)
            }
            req.send(json!({"model":self.model,"stream":false,"messages":[{"role":"user","content":text}]}).to_string())
        } else {
            let mut req = client.get(format!("{base}/models"));
            if let Some(key) = token {
                req = req.header("Authorization", key)
            }
            req.call()
        };
        let mut res = response.map_err(|e| match e {
            ureq::Error::StatusCode(401 | 403) => Error::NoLogin,
            ureq::Error::StatusCode(429) => Error::Limit,
            ureq::Error::StatusCode(400 | 404 | 422) => Error::InvalidModel,
            ureq::Error::Timeout(_) => Error::Timeout,
            _ => Error::Unavailable,
        })?;
        if !res.status().is_success() {
            return Err(Error::Unavailable);
        }
        let body = res
            .body_mut()
            .with_config()
            .limit(LIMIT as u64)
            .read_to_vec()
            .map_err(|_| Error::TooLarge)?;
        serde_json::from_slice(&body).map_err(|_| Error::InvalidAnswer)
    }
}

fn normalize(value: &str) -> Result<String> {
    let url = Url::parse(value.trim()).map_err(|_| Error::InvalidAddress)?;
    let local = match url.host() {
        Some(Host::Domain("localhost")) => true,
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(_) => false,
        None => return Err(Error::InvalidAddress),
    };
    if !(url.scheme() == "https" || (local && url.scheme() == "http"))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(Error::InvalidAddress);
    }
    Ok(url
        .as_str()
        .trim_end_matches('/')
        .trim_end_matches("/chat/completions")
        .to_owned())
}

// Detection is lazy. Only inspect known installation locations and absolute
// PATH entries. Never run a discovered executable before the user connects.
pub fn detect() -> Vec<Connection> {
    let mut list = Vec::new();
    let mut folders = Vec::new();
    if let Some(home) = env::var_os("USERPROFILE").map(PathBuf::from) {
        folders.extend([
            home.join(".local/bin"),
            home.join(".grok/bin"),
            home.join(".cargo/bin"),
            home.join("scoop/apps/codex/current"),
        ]);
    }
    if let Some(appdata) = env::var_os("APPDATA").map(PathBuf::from) {
        let package = appdata.join("npm/node_modules/@openai/codex");
        for dir in [
            package.clone(),
            package.join("node_modules/@openai/codex-win32-x64"),
        ] {
            folders.push(dir.join("vendor/x86_64-pc-windows-msvc/codex"));
        }
    }
    if let Some(path) = env::var_os("PATH") {
        folders.extend(
            env::split_paths(&path)
                .filter(|p| p.is_absolute() && !p.to_string_lossy().starts_with(r"\\")),
        );
    }
    #[cfg(windows)]
    if let Some(dir) = super::windows::desktop_codex() {
        folders.insert(0, dir);
    }
    for (kind, name) in [
        (Agent::Codex, "codex.exe"),
        (Agent::Claude, "claude.exe"),
        (Agent::Grok, "grok.exe"),
    ] {
        if let Some(path) = folders.iter().map(|f| f.join(name)).find(|p| p.is_file()) {
            list.push(Connection::new(kind, Some(path)));
        }
    }
    for kind in [Agent::Ollama, Agent::Studio, Agent::Api] {
        list.push(Connection::new(kind, None));
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    #[test]
    fn credentials_and_paths_can_only_go_to_local_or_encrypted_endpoints() {
        for url in [
            "http://example.com",
            "http://localhost.evil.example/v1",
            "ftp://127.0.0.1",
            "https://u:p@example.com",
            "http://localhost:7777?token=x",
            "http://localhost@public.example/v1",
        ] {
            assert_eq!(normalize(url), Err(Error::InvalidAddress));
        }
        assert_eq!(
            normalize("http://127.0.0.1:1234/v1/chat/completions/").unwrap(),
            "http://127.0.0.1:1234/v1"
        );
        assert!(normalize("https://example.com/v1").is_ok());
    }
    #[test]
    fn local_server_selects_a_chat_model_sends_key_in_header_and_checks_answer() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut agent = Connection::new(Agent::Studio, None);
        agent.base = format!("http://{}/v1", listener.local_addr().unwrap());
        agent.key = "fake-secret".into();
        let server = std::thread::spawn(move || {
            for n in 0..2 {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(&socket);
                let mut headers = String::new();
                loop {
                    let mut line = String::new();
                    assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    headers.push_str(&line.to_lowercase());
                }
                assert!(headers.contains("authorization: bearer fake-secret"));
                let output = if n == 0 {
                    assert!(headers.starts_with("get /v1/models "));
                    json!({"data":[{"id":"embed-only"},{"id":"test-chat"}]})
                } else {
                    assert!(headers.starts_with("post /v1/chat/completions "));
                    let len = headers
                        .lines()
                        .find_map(|s| s.strip_prefix("content-length: "))
                        .unwrap()
                        .parse::<usize>()
                        .unwrap();
                    let mut body = vec![0; len];
                    reader.read_exact(&mut body).unwrap();
                    let text = String::from_utf8(body).unwrap();
                    assert!(!text.contains("fake-secret"));
                    let data: Value = serde_json::from_str(&text).unwrap();
                    assert_eq!(data["model"], "test-chat");
                    assert!(data["messages"][0]["content"]
                        .as_str()
                        .unwrap()
                        .starts_with("Connection test"));
                    json!({"choices":[{"message":{"content":"{\"ok\":true}"}}]})
                }
                .to_string();
                write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{output}",output.len()).unwrap();
            }
        });
        let worker = Worker {
            tx: crossbeam_channel::unbounded().0,
            ctx: Default::default(),
            cancel: Default::default(),
        };
        agent.connect(&worker).unwrap();
        assert_eq!(agent.model, "test-chat");
        server.join().unwrap();
    }
}
