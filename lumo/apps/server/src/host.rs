use lumo_wire::{AgentStatus, Directories};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

pub fn data_root(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Lumo/data")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| home.join(".local/share"))
            .join("lumo")
    }
}

pub fn list(input: String) -> io::Result<Directories> {
    let raw = Path::new(&input);
    if !raw.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let path = raw.canonicalize()?;
    let mut entries = Vec::new();
    for item in fs::read_dir(&path)? {
        let item = item?;
        if !item.file_type()?.is_dir() {
            continue;
        }
        if let Ok(s) = item.path().into_os_string().into_string() {
            entries.push(s);
        }
        if entries.len() > 300 {
            break;
        }
    }
    let truncated = entries.len() > 300;
    entries.truncate(300);
    entries.sort();
    let parent = path.parent().and_then(Path::to_str).map(str::to_owned);
    Ok(Directories {
        path: path
            .into_os_string()
            .into_string()
            .map_err(|_| io::ErrorKind::InvalidData)?,
        parent,
        entries,
        truncated,
    })
}

pub async fn executable() -> Result<PathBuf, AgentStatus> {
    // A missing interpreter and a missing CLI can both produce ENOENT on spawn.
    let search = std::env::var_os("PATH").unwrap_or_default();
    let mut found = false;
    let mut executable = None;
    for dir in std::env::split_paths(&search).filter(|p| p.is_absolute()) {
        let path = dir.join("codex");
        match tokio::fs::metadata(&path).await {
            Ok(meta) => {
                use std::os::unix::fs::PermissionsExt;
                found = true;
                if meta.is_file() && meta.permissions().mode() & 0o111 != 0 {
                    executable = Some(path);
                    break;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(_) => found = true,
        }
    }
    executable.ok_or(if found {
        AgentStatus::Unavailable
    } else {
        AgentStatus::Missing
    })
}
pub async fn codex(disabled: bool, home: &Path) -> AgentStatus {
    use AgentStatus::*;
    if disabled {
        return Disabled;
    }
    let executable = match executable().await {
        Ok(p) => p,
        Err(s) => return s,
    };
    let mut command = tokio::process::Command::new(executable);
    command
        .args(["login", "status"])
        .current_dir(home)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    match tokio::time::timeout(Duration::from_secs(3), command.output()).await {
        Ok(Ok(out)) if out.status.success() => Ready,
        Ok(Ok(out))
            if [&out.stdout, &out.stderr].iter().any(|s| {
                String::from_utf8_lossy(s)
                    .to_lowercase()
                    .contains("not logged in")
            }) =>
        {
            SignedOut
        }
        _ => Unavailable,
    }
}
