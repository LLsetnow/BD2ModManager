use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

fn clean_path_entry(raw: &Path) -> Option<PathBuf> {
    let text = raw.to_string_lossy();
    let trimmed = text.trim().trim_matches(|c: char| {
        matches!(c, '\u{feff}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    });
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("%PATH%") {
        return None;
    }
    Some(PathBuf::from(trimmed))
}

fn normalize_key(path: &Path) -> String {
    let text = path.to_string_lossy();
    let trimmed = text.trim_end_matches(['\\', '/']);
    #[cfg(windows)]
    {
        trimmed.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        trimmed.to_string()
    }
}

pub fn find_node_executable() -> Option<PathBuf> {
    let binary_name = if cfg!(windows) { "node.exe" } else { "node" };

    if let Some(raw_path) = std::env::var_os("PATH") {
        for entry in std::env::split_paths(&raw_path) {
            if let Some(cleaned) = clean_path_entry(&entry) {
                let candidate = cleaned.join(binary_name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    #[cfg(windows)]
    {
        let mut fallbacks = Vec::new();
        if let Some(nvm) = std::env::var_os("NVM_SYMLINK") {
            fallbacks.push(PathBuf::from(nvm).join(binary_name));
        }
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            fallbacks.push(PathBuf::from(pf).join("nodejs").join(binary_name));
        }
        if let Some(pf86) = std::env::var_os("ProgramFiles(x86)") {
            fallbacks.push(PathBuf::from(pf86).join("nodejs").join(binary_name));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            fallbacks.push(PathBuf::from(local).join("Volta").join("bin").join(binary_name));
        }
        fallbacks.push(PathBuf::from(r"C:\Program Files\nodejs").join(binary_name));
        fallbacks.push(PathBuf::from(r"E:\Program Files\nodejs").join(binary_name));
        for candidate in fallbacks {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

pub fn build_clean_dev_path(
    repo: &Path,
    node_dir: Option<&Path>,
    raw_path: Option<&OsStr>,
) -> OsString {
    let mut entries: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    let mut push_dir = |candidate: PathBuf| {
        if !candidate.is_dir() {
            return;
        }
        let key = normalize_key(&candidate);
        if seen.insert(key) {
            entries.push(candidate);
        }
    };

    push_dir(repo.join("node_modules").join(".bin"));
    if let Some(dir) = node_dir {
        push_dir(dir.to_path_buf());
    }
    if let Some(home) = dirs::home_dir() {
        push_dir(home.join(".cargo").join("bin"));
    }
    #[cfg(windows)]
    {
        let system_root = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        push_dir(system_root.join("System32"));
        push_dir(system_root);
    }

    if let Some(raw) = raw_path {
        for entry in std::env::split_paths(raw) {
            if let Some(cleaned) = clean_path_entry(&entry) {
                push_dir(cleaned);
            }
        }
    }

    std::env::join_paths(entries).unwrap_or_else(|_| raw_path.unwrap_or_default().to_os_string())
}

fn should_strip_parent_env(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "ELECTRON_RUN_AS_NODE" | "INIT_CWD" | "NODE_ENV" | "OUT_DIR"
    ) || upper.starts_with("NPM_")
        || upper.starts_with("PNPM_")
        || upper.starts_with("TAURI_")
        || upper.starts_with("CARGO_PKG_")
        || upper.starts_with("CARGO_MANIFEST_")
        || upper.starts_with("CARGO_BIN_")
        || upper.starts_with("CARGO_CRATE_")
}

pub fn prepare_dev_command(command: &mut Command, repo: &Path, node_dir: Option<&Path>) {
    command.current_dir(repo);

    for (key, _) in std::env::vars_os() {
        if let Some(name) = key.to_str() {
            if should_strip_parent_env(name) {
                command.env_remove(&key);
            }
        }
    }

    let clean_path = build_clean_dev_path(repo, node_dir, std::env::var_os("PATH").as_deref());
    command.env("PATH", clean_path);

    #[cfg(windows)]
    {
        let pathext = std::env::var("PATHEXT").unwrap_or_default();
        if !pathext.to_ascii_uppercase().contains(".CMD") {
            command.env(
                "PATHEXT",
                ".COM;.EXE;.BAT;.CMD;.VBS;.VBE;.JS;.JSE;.WSF;.WSH;.MSC",
            );
        }
    }
}

fn parse_dev_url_host_port(dev_url: &str) -> Option<(String, u16)> {
    let without_scheme = dev_url
        .trim()
        .strip_prefix("http://")
        .or_else(|| dev_url.trim().strip_prefix("https://"))?;
    let authority = without_scheme.split('/').next()?;
    let (host, port_str) = authority.rsplit_once(':')?;
    let port = port_str.parse::<u16>().ok()?;
    let host = host.trim_matches(|c| c == '[' || c == ']');
    if host.is_empty() {
        return None;
    }
    Some((host.to_string(), port))
}

pub fn is_tauri_dev_server_running(repo: &Path) -> bool {
    let conf_path = repo.join("src-tauri").join("tauri.conf.json");
    let dev_url = std::fs::read(conf_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
        .and_then(|json| {
            json.get("build")
                .and_then(|build| build.get("devUrl"))
                .and_then(|url| url.as_str())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "http://localhost:1420".into());

    let Some((host, port)) = parse_dev_url_host_port(&dev_url) else {
        return false;
    };
    let Ok(addrs) = (host.as_str(), port).to_socket_addrs() else {
        return false;
    };
    let timeout = Duration::from_millis(150);
    addrs
        .into_iter()
        .any(|addr: SocketAddr| TcpStream::connect_timeout(&addr, timeout).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prioritizes_node_dir_and_deduplicates_dirty_path() {
        let repo = tempfile::tempdir().unwrap();
        let node_dir = tempfile::tempdir().unwrap();
        let extra_dir = tempfile::tempdir().unwrap();
        let repo_bin = repo.path().join("node_modules").join(".bin");
        std::fs::create_dir_all(&repo_bin).unwrap();

        let dirty = std::env::join_paths([
            PathBuf::from("%PATH%"),
            PathBuf::from("nonexistent_dir_xyz"),
            extra_dir.path().to_path_buf(),
            extra_dir.path().to_path_buf(),
            node_dir.path().to_path_buf(),
        ])
        .unwrap();

        let cleaned = build_clean_dev_path(repo.path(), Some(node_dir.path()), Some(&dirty));
        let list: Vec<PathBuf> = std::env::split_paths(&cleaned).collect();
        assert_eq!(list[0], repo_bin);
        assert_eq!(list[1], node_dir.path());
        assert_eq!(
            list.iter().filter(|p| p.as_path() == extra_dir.path()).count(),
            1
        );
        assert!(!list.iter().any(|p| p == Path::new("%PATH%")));
    }

    #[test]
    fn parses_tauri_dev_url_host_and_port() {
        assert_eq!(
            parse_dev_url_host_port("http://localhost:1420"),
            Some(("localhost".into(), 1420))
        );
        assert_eq!(
            parse_dev_url_host_port("http://127.0.0.1:1421/"),
            Some(("127.0.0.1".into(), 1421))
        );
        assert_eq!(parse_dev_url_host_port("invalid"), None);
    }

    #[test]
    fn strips_parent_npm_and_cargo_env_vars() {
        assert!(should_strip_parent_env("npm_execpath"));
        assert!(should_strip_parent_env("NPM_LIFECYCLE_EVENT"));
        assert!(should_strip_parent_env("CARGO_MANIFEST_DIR"));
        assert!(should_strip_parent_env("TAURI_ENV_DEBUG"));
        assert!(should_strip_parent_env("ELECTRON_RUN_AS_NODE"));
        assert!(!should_strip_parent_env("PATH"));
        assert!(!should_strip_parent_env("SystemRoot"));
    }
}
