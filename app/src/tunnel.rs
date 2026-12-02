//! SSH tunnels through the Mac's own `ssh`, so ~/.ssh/config, the SSH agent, keys and
//! known_hosts all work as they do in Terminal.
//!
//! The app doesn't run `ssh` directly. It runs a copy of itself with `--ssh-guard`,
//! which starts `ssh` and stops it as soon as the app's end of a pipe closes. That
//! way the tunnel also closes when the app quits or crashes, instead of being left
//! running.
//!
//! A saved SSH password (or key passphrase) reaches `ssh` through `SSH_ASKPASS`, which
//! points back at this binary. In that mode the binary prints the password and exits.

use crate::model::Ssh;
use std::io::{BufRead, BufReader, Read};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const GUARD_ARG: &str = "--ssh-guard";
const SECRET_ENV: &str = "TABLEMUX_SSH_SECRET";
/// How long `ssh` may take to log in and open the forward.
const READY_TIMEOUT: Duration = Duration::from_secs(25);

/// Handles the two helper modes before any window opens. Returns normally only when
/// this process is the app itself.
pub fn run_helper_modes() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some(GUARD_ARG) {
        guard(&args[2..]);
    }
    if let Ok(secret) = std::env::var(SECRET_ENV) {
        // Started by ssh as SSH_ASKPASS: answer the prompt and exit.
        println!("{secret}");
        std::process::exit(0);
    }
}

/// Runs `ssh` and stops it when stdin closes. Exits with ssh's exit code.
fn guard(args: &[String]) -> ! {
    let mut child = match Command::new(ssh_program()).args(args).stdin(Stdio::null()).spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("Couldn't start ssh: {e}");
            std::process::exit(255);
        }
    };
    let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let closed2 = closed.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 64];
        let mut stdin = std::io::stdin();
        while matches!(stdin.read(&mut buf), Ok(n) if n > 0) {}
        closed2.store(true, std::sync::atomic::Ordering::SeqCst);
    });
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            std::process::exit(status.code().unwrap_or(255));
        }
        if closed.load(std::sync::atomic::Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            std::process::exit(0);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn ssh_program() -> &'static str {
    if std::path::Path::new("/usr/bin/ssh").exists() { "/usr/bin/ssh" } else { "ssh" }
}

/// An open tunnel. Dropping it closes the tunnel.
pub struct Tunnel {
    guard: Child,
    stdin: Option<ChildStdin>,
    /// Local port on 127.0.0.1 that leads to the database.
    pub port: u16,
    stderr: Arc<Mutex<String>>,
}

impl Tunnel {
    /// Opens a tunnel to `db_host:db_port` as seen from the SSH server. `db_host` may
    /// also be a Unix socket folder on that server, such as /var/run/postgresql.
    pub fn open(ssh: &Ssh, db_host: &str, db_port: u16) -> Result<Tunnel, String> {
        if ssh.host.trim().is_empty() {
            return Err("Enter the SSH host.".into());
        }
        let port = free_port()?;
        let exe = std::env::current_exe().map_err(|e| format!("Couldn't find the app to start ssh: {e}"))?;
        let mut cmd = Command::new(&exe);
        cmd.arg(GUARD_ARG)
            .args(ssh_args(ssh, port, db_host, db_port))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .env_remove(SECRET_ENV);
        if !ssh.password.is_empty() {
            cmd.env(SECRET_ENV, &ssh.password)
                .env("SSH_ASKPASS", &exe)
                .env("SSH_ASKPASS_REQUIRE", "force")
                // older ssh versions only use SSH_ASKPASS when DISPLAY is set
                .env("DISPLAY", std::env::var("DISPLAY").unwrap_or_else(|_| ":0".into()));
        }
        let mut guard = cmd.spawn().map_err(|e| format!("Couldn't start ssh: {e}"))?;
        let stdin = guard.stdin.take();
        let stderr = Arc::new(Mutex::new(String::new()));
        if let Some(err) = guard.stderr.take() {
            let buf = stderr.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    if let Ok(mut b) = buf.lock() {
                        b.push_str(&line);
                        b.push('\n');
                    }
                }
            });
        }
        let mut t = Tunnel { guard, stdin, port, stderr };
        t.wait_ready(&ssh.host)?;
        Ok(t)
    }

    /// Waits until the local end accepts connections, which ssh only does once it has
    /// logged in.
    fn wait_ready(&mut self, host: &str) -> Result<(), String> {
        let addr = SocketAddr::from(([127, 0, 0, 1], self.port));
        let start = Instant::now();
        loop {
            if let Ok(Some(_)) = self.guard.try_wait() {
                // let the stderr reader catch the last lines
                std::thread::sleep(Duration::from_millis(50));
                return Err(ssh_error(&self.output(), host));
            }
            if TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok() {
                return Ok(());
            }
            if start.elapsed() > READY_TIMEOUT {
                return Err(format!("SSH: {host} didn't open the tunnel within {} seconds.", READY_TIMEOUT.as_secs()));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn is_alive(&mut self) -> bool {
        matches!(self.guard.try_wait(), Ok(None))
    }

    /// Why the SSH server couldn't reach the database, if ssh said so.
    pub fn forward_error(&self) -> Option<String> {
        // e.g. "channel 2: open failed: connect failed: Connection refused"
        let out = self.output();
        let line = out.lines().rev().find(|l| l.contains("open failed"))?;
        let reason = line.rsplit(": ").next().unwrap_or(line).trim();
        Some(reason.to_string())
    }

    fn output(&self) -> String {
        self.stderr.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        // Closing stdin tells the guard to stop ssh.
        self.stdin.take();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            if !matches!(self.guard.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.guard.kill();
        let _ = self.guard.wait();
    }
}

fn free_port() -> Result<u16, String> {
    let l = TcpListener::bind("127.0.0.1:0").map_err(|e| format!("Couldn't find a free local port: {e}"))?;
    l.local_addr().map(|a| a.port()).map_err(|e| e.to_string())
}

/// Arguments for `ssh`, without the program name.
pub fn ssh_args(ssh: &Ssh, local_port: u16, db_host: &str, db_port: u16) -> Vec<String> {
    let db_host = db_host.trim();
    let remote = if db_host.starts_with('/') {
        // Unix socket on the SSH server
        format!("{}/.s.PGSQL.{db_port}", db_host.trim_end_matches('/'))
    } else {
        let h = if db_host.is_empty() { "127.0.0.1" } else { db_host };
        let h = if h.contains(':') { format!("[{h}]") } else { h.to_string() };
        format!("{h}:{db_port}")
    };
    let mut a: Vec<String> = vec!["-N".into(), "-T".into()];
    for o in [
        "ExitOnForwardFailure=yes",
        // Trust a server the first time, refuse it if its key changes later.
        "StrictHostKeyChecking=accept-new",
        "ConnectTimeout=15",
        "ServerAliveInterval=30",
        "ServerAliveCountMax=3",
        "NumberOfPasswordPrompts=1",
        // A shared master connection from ~/.ssh/config would outlive the tunnel.
        "ControlMaster=no",
        "ControlPath=none",
    ] {
        a.push("-o".into());
        a.push(o.into());
    }
    if ssh.password.is_empty() {
        // No saved password: fail at once instead of waiting for a prompt nobody sees.
        a.push("-o".into());
        a.push("BatchMode=yes".into());
    }
    a.push("-L".into());
    a.push(format!("127.0.0.1:{local_port}:{remote}"));
    if ssh.port != 0 {
        a.push("-p".into());
        a.push(ssh.port.to_string());
    }
    if !ssh.user.trim().is_empty() {
        a.push("-l".into());
        a.push(ssh.user.trim().into());
    }
    if !ssh.key_file.trim().is_empty() {
        a.push("-i".into());
        a.push(expand_home(ssh.key_file.trim()));
        a.push("-o".into());
        a.push("IdentitiesOnly=yes".into());
    }
    a.push("--".into());
    a.push(ssh.host.trim().into());
    a
}

pub fn expand_home(path: &str) -> String {
    match (path.strip_prefix("~/"), dirs::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest).to_string_lossy().into_owned(),
        _ => path.to_string(),
    }
}

/// Private keys in ~/.ssh: files that have a matching `.pub` file.
pub fn find_keys() -> Vec<String> {
    let Some(dir) = dirs::home_dir().map(|h| h.join(".ssh")) else { return Vec::new() };
    let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut keys: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.ends_with(".pub") && dir.join(format!("{n}.pub")).is_file())
        .map(|n| format!("~/.ssh/{n}"))
        .collect();
    keys.sort();
    keys
}

/// The useful part of ssh's error output, without its notices.
fn ssh_error(output: &str, host: &str) -> String {
    let lines: Vec<&str> = output
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("Warning: Permanently added") && !l.starts_with("**"))
        .collect();
    let text = lines.join("\n");
    if text.is_empty() {
        format!("SSH: the connection to {host} closed before the tunnel opened.")
    } else if text.contains("REMOTE HOST IDENTIFICATION HAS CHANGED") || text.contains("Host key verification failed") {
        format!(
            "SSH: the key of {host} doesn't match the one in ~/.ssh/known_hosts. If the server was \
             reinstalled, remove the old key with: ssh-keygen -R {host}"
        )
    } else {
        format!("SSH: {text}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ssh(host: &str) -> Ssh {
        Ssh { enabled: true, host: host.into(), ..Default::default() }
    }

    fn after(a: &[String], flag: &str) -> Option<String> {
        a.iter().position(|x| x == flag).and_then(|i| a.get(i + 1)).cloned()
    }

    #[test]
    fn args_forward_to_the_database_host() {
        let mut s = ssh("bastion");
        s.port = 2222;
        s.user = "deploy".into();
        let a = ssh_args(&s, 50000, "db.internal", 5432);
        assert_eq!(after(&a, "-L").as_deref(), Some("127.0.0.1:50000:db.internal:5432"));
        assert_eq!(after(&a, "-p").as_deref(), Some("2222"));
        assert_eq!(after(&a, "-l").as_deref(), Some("deploy"));
        assert!(a.contains(&"BatchMode=yes".to_string()));
        // the host comes last, after "--", so it can't be read as an option
        assert_eq!(&a[a.len() - 2..], &["--".to_string(), "bastion".to_string()]);
    }

    #[test]
    fn args_leave_ssh_config_defaults_alone() {
        let a = ssh_args(&ssh("prod"), 1, "", 5432);
        assert!(after(&a, "-p").is_none());
        assert!(after(&a, "-l").is_none());
        assert!(after(&a, "-i").is_none());
        assert_eq!(after(&a, "-L").as_deref(), Some("127.0.0.1:1:127.0.0.1:5432"));
    }

    #[test]
    fn args_handle_sockets_ipv6_keys_and_passwords() {
        let mut s = ssh("h");
        s.key_file = "/k/id_ed25519".into();
        s.password = "secret".into();
        let a = ssh_args(&s, 1, "/var/run/postgresql/", 5433);
        assert_eq!(after(&a, "-L").as_deref(), Some("127.0.0.1:1:/var/run/postgresql/.s.PGSQL.5433"));
        assert_eq!(after(&a, "-i").as_deref(), Some("/k/id_ed25519"));
        assert!(!a.contains(&"BatchMode=yes".to_string()));
        assert!(!a.iter().any(|x| x.contains("secret")));
        let a = ssh_args(&ssh("h"), 1, "::1", 5432);
        assert_eq!(after(&a, "-L").as_deref(), Some("127.0.0.1:1:[::1]:5432"));
    }

    #[test]
    fn errors_drop_notices_and_explain_changed_keys() {
        let out = "Warning: Permanently added 'h' (ED25519) to the list of known hosts.\nuser@h: Permission denied (publickey).\n";
        assert_eq!(ssh_error(out, "h"), "SSH: user@h: Permission denied (publickey).");
        assert!(ssh_error("Host key verification failed.\n", "h").contains("ssh-keygen -R h"));
    }
}
