use std::{
    ffi::{CStr, CString, OsStr},
    io::{self, Read},
    os::{
        fd::AsRawFd,
        unix::{ffi::OsStrExt, fs::MetadataExt, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, Stdio},
    sync::LazyLock,
    time::{Duration, Instant},
};

use regex::Regex;

use super::protocol::terminal_answer;

const MAX_RUN_BYTES: usize = 65_536;
const MAX_RUN_TIME: Duration = Duration::from_secs(45);

pub(super) struct Runner<'a> {
    executable: &'a Path,
    home: PathBuf,
    provider: &'a str,
    model: &'a str,
}

impl<'a> Runner<'a> {
    pub(super) fn new(
        executable: &'a Path,
        home: &Path,
        provider: &'a str,
        model: &'a str,
    ) -> Option<Self> {
        static MODEL: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9][A-Za-z0-9_./-]{0,127}\z").unwrap());

        if !executable.is_absolute()
            || !executable.is_file()
            || !home.is_absolute()
            || !matches!(provider, "openai-codex" | "nous")
            || !MODEL.is_match(model)
        {
            return None;
        }
        let filename = CString::new(executable.as_os_str().as_bytes()).ok()?;
        if unsafe { libc::access(filename.as_ptr(), libc::X_OK) } != 0 {
            return None;
        }

        let owner = owner_home()?;
        let home = dedicated_home(home, &owner)?;
        Some(Self {
            executable,
            home,
            provider,
            model,
        })
    }

    pub(super) fn run(&self, prompt: &str) -> Option<String> {
        self.run_with_timeout(prompt, MAX_RUN_TIME)
    }

    pub(super) fn run_with_timeout(&self, prompt: &str, duration: Duration) -> Option<String> {
        let deadline = Instant::now() + duration;
        let mut command = Command::new(self.executable);
        command
            .args([
                "chat",
                "--safe-mode",
                "--toolsets=",
                "--max-turns",
                "1",
                "--format",
                "stream-json",
                "--provider",
                self.provider,
                "--model",
                self.model,
            ])
            .arg(format!("--query={prompt}"))
            .current_dir(&self.home)
            .env_clear()
            .env("PATH", "/bin:/usr/bin")
            .env("HOME", &self.home)
            .env("HERMES_HOME", &self.home)
            .env("LANG", "C.UTF-8")
            .env("TERM", "dumb")
            .env("NO_COLOR", "1")
            .env("HERMES_REDACT_SECRETS", "1")
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // Establish a fresh session in the child before exec, using only
        // async-signal-safe POSIX operations.
        unsafe {
            command.pre_exec(|| {
                if libc::setsid() == -1 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(())
                }
            });
        }
        let mut child = command.spawn().ok()?;
        let raw = child
            .stdout
            .take()
            .and_then(|stdout| read_cli(stdout, deadline));
        if let Some(raw) = raw
            && let Some(success) = wait_for_exit(&mut child, deadline)
        {
            return if success { terminal_answer(&raw) } else { None };
        }

        // The unreaped child still owns this process-group ID.
        unsafe { libc::kill(-(child.id() as libc::pid_t), libc::SIGKILL) };
        let _ = child.wait();
        None
    }
}

fn owner_home() -> Option<PathBuf> {
    let uid = unsafe { libc::geteuid() };
    let mut buffer = vec![0; 16_384];
    loop {
        let mut passwd = std::mem::MaybeUninit::uninit();
        let mut found = std::ptr::null_mut();
        let status = unsafe {
            libc::getpwuid_r(
                uid,
                passwd.as_mut_ptr(),
                buffer.as_mut_ptr(),
                buffer.len(),
                &mut found,
            )
        };
        if status == libc::ERANGE {
            buffer.resize(buffer.len().checked_mul(2)?, 0);
            continue;
        }
        if status != 0 || found.is_null() {
            return None;
        }
        // POSIX keeps the strings in buffer until we copy the home path.
        let home = unsafe { CStr::from_ptr((*found).pw_dir) };
        return Path::new(OsStr::from_bytes(home.to_bytes()))
            .canonicalize()
            .ok();
    }
}

pub(super) fn dedicated_home(home: &Path, owner: &Path) -> Option<PathBuf> {
    let home = super::local_path(home);
    let st = home.symlink_metadata().ok()?;
    if !st.is_dir() || !super::owned_by_operator(&st) || st.mode() & 0o077 != 0 {
        return None;
    }
    let home = home.canonicalize().ok()?;
    let default = owner.join(".hermes");
    let resolved_default = match default.canonicalize() {
        Ok(resolved) => resolved,
        Err(e) if e.kind() == io::ErrorKind::NotFound => default.clone(),
        Err(_) => return None,
    };
    (home != owner && !home.starts_with(default) && !home.starts_with(resolved_default))
        .then_some(home)
}

fn read_cli(mut stdout: ChildStdout, deadline: Instant) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut buffer = [0; 8192];
    let mut fd = libc::pollfd {
        fd: stdout.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        let remaining = deadline.checked_duration_since(Instant::now())?;
        let millis = (remaining.as_millis() + 1).min(i32::MAX as u128) as i32;
        let ready = unsafe { libc::poll(&mut fd, 1, millis) };
        if ready == 0 {
            return None;
        }
        if ready < 0 {
            if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return None;
        }
        let cap = buffer.len().min(MAX_RUN_BYTES + 1 - bytes.len());
        let count = match stdout.read(&mut buffer[..cap]) {
            Ok(0) => return Some(bytes),
            Ok(count) => count,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        };
        bytes.extend_from_slice(&buffer[..count]);
        if bytes.len() > MAX_RUN_BYTES {
            return None;
        }
    }
}

fn wait_for_exit(child: &mut Child, deadline: Instant) -> Option<bool> {
    loop {
        let remaining = deadline.checked_duration_since(Instant::now())?;
        if let Some(status) = child.try_wait().ok()? {
            return Some(status.success());
        }
        std::thread::sleep(remaining.min(Duration::from_millis(10)));
    }
}
