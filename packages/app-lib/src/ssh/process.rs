use crate::ErrorKind;
use crate::ssh::exec::{ExecLimits, ExecOutput};
use crate::ssh::install::start_script::InstallerScript;
use crate::ssh::sftp::SftpClient;
use crate::ssh::shell::{failure_detail, quote, run_script};
use std::time::Duration;
use tokio::time::{Instant, sleep};
use tokio_util::sync::CancellationToken;

pub const PID_FILE: &str = ".monolith/server.pid";
pub const OUTPUT_FILE: &str = "logs/monolith.out";
pub const START_SCRIPT: &str = "start.sh";
pub const START_SCRIPT_MODE: u32 = 0o755;
const START_SCRIPT_MAX_BYTES: u64 = 4096;
pub const OUTPUT_HEAD_LINES: u32 = 5;
pub const OUTPUT_TAIL_LINES: u32 = 20;
const OUTPUT_LINE_CHARS: usize = 240;
const OUTPUT_SKIPPED: &str = "...";
const OUTPUT_MARKER: &str = "MONOLITH-OUTPUT";
const OUTPUT_CAP_KIB: u32 = 1024;
const BOOTED_LINE: &str = "Done (";
const EULA_LINE: &str = "agree to the eula";

const START_SCRIPTS: [&str; 2] = [START_SCRIPT, "run.sh"];
const START_JARS: [&str; 7] = [
    "fabric-server-launch.jar",
    "quilt-server-launch.jar",
    "server.jar",
    "paper.jar",
    "purpur.jar",
    "spigot.jar",
    "minecraft_server.jar",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartFile {
    Script(String),
    Jar(String),
}

fn is_installer_jar(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".jar") && lower.contains("installer")
}

/// Whether `name` can be a server jar: any jar that is not an installer.
fn is_server_jar(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".jar") && !is_installer_jar(name)
}

/// What starts the server: a start script, else a jar that Monolith installs
/// by name, else the only server jar in the folder.
pub fn pick_start_file(names: &[String]) -> Option<StartFile> {
    let has = |wanted: &str| names.iter().any(|name| name == wanted);
    START_SCRIPTS
        .into_iter()
        .find(|name| has(name))
        .map(|name| StartFile::Script(name.to_owned()))
        .or_else(|| {
            START_JARS
                .into_iter()
                .find(|name| has(name))
                .map(|name| StartFile::Jar(name.to_owned()))
        })
        .or_else(|| {
            let mut jars = names.iter().filter(|name| is_server_jar(name));
            match (jars.next(), jars.next()) {
                (Some(jar), None) => Some(StartFile::Jar(jar.clone())),
                _ => None,
            }
        })
}

/// What the server folder offers to start the server with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartSearch {
    Found(StartFile),
    /// Only an installer jar, which sets a server up and does not start one.
    InstallerOnly(String),
    Nothing,
}

pub fn search_start_file(names: &[String]) -> StartSearch {
    match pick_start_file(names) {
        Some(file) => StartSearch::Found(file),
        None => names
            .iter()
            .find(|name| is_installer_jar(name))
            .map_or(StartSearch::Nothing, |installer| {
                StartSearch::InstallerOnly(installer.clone())
            }),
    }
}

async fn file_names(client: &SftpClient) -> crate::Result<Vec<String>> {
    Ok(client
        .list("/")
        .await?
        .into_iter()
        .filter(|entry| entry.is_file())
        .map(|entry| entry.name)
        .collect())
}

pub async fn find_start_file(
    client: &SftpClient,
) -> crate::Result<StartSearch> {
    Ok(search_start_file(&file_names(client).await?))
}

fn jar_command(jar_name: &str) -> String {
    format!("exec java -jar {} nogui", quote(jar_name))
}

pub fn start_script_text(jar_name: &str) -> String {
    format!(
        "#!/bin/sh\ncd \"$(dirname \"$0\")\" || exit 1\n{}\n",
        jar_command(jar_name)
    )
}

/// A `start.sh` that Monolith writes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartScript {
    Jar(String),
    Installer(InstallerScript),
}

impl StartScript {
    pub fn text(&self) -> String {
        match self {
            Self::Jar(jar_name) => start_script_text(jar_name),
            Self::Installer(script) => script.text(),
        }
    }

    /// The script that `text` is, when Monolith wrote it, for whatever jar
    /// or installer.
    fn written_by_monolith(text: &str) -> Option<Self> {
        InstallerScript::parse(text)
            .map(Self::Installer)
            .or_else(|| {
                let jar_name = text
                    .split_once("exec java -jar '")?
                    .1
                    .strip_suffix("' nogui\n")?;
                (text == start_script_text(jar_name))
                    .then(|| Self::Jar(jar_name.to_owned()))
            })
    }
}

/// Writes `start.sh` for a server jar. See [`ensure_script`].
pub async fn ensure_start_script(
    client: &SftpClient,
    jar_name: &str,
) -> crate::Result<bool> {
    ensure_script(client, &StartScript::Jar(jar_name.to_owned())).await
}

/// Writes `start.sh`, executable, with Unix line endings. A `start.sh` that
/// Monolith wrote for another jar or loader is replaced, so that a changed
/// loader starts the new one; one that the owner wrote or edited is never
/// touched. Returns whether it was written.
pub async fn ensure_script(
    client: &SftpClient,
    script: &StartScript,
) -> crate::Result<bool> {
    let wanted = script.text();
    if client.file_status(START_SCRIPT).await?.is_some() {
        let replaceable = client
            .read_limited(START_SCRIPT, START_SCRIPT_MAX_BYTES)
            .await
            .ok()
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .is_some_and(|text| {
                text != wanted
                    && StartScript::written_by_monolith(&text).is_some()
            });
        if !replaceable {
            return Ok(false);
        }
    }
    client
        .write_file_with_mode(
            START_SCRIPT,
            wanted.as_bytes(),
            Some(START_SCRIPT_MODE),
        )
        .await?;
    Ok(true)
}

/// The shell commands that make a script run on Unix when it was saved with
/// Windows line endings, which a shell reads as part of each command.
fn strip_carriage_returns(path: &str) -> String {
    format!(
        "if grep -q \"$(printf '\\r')\" {path} 2>/dev/null; then \
         tr -d '\\r' < {path} > {path}.lf 2>/dev/null && cat {path}.lf > {path} 2>/dev/null; \
         rm -f {path}.lf; fi"
    )
}

fn run_command(start: &StartFile) -> String {
    let inner = match start {
        StartFile::Script(name) => {
            let path = quote(&format!("./{name}"));
            format!(
                "{}; if [ -x {path} ]; then exec {path}; else exec sh {path}; fi",
                strip_carriage_returns(&path)
            )
        }
        StartFile::Jar(name) => jar_command(name),
    };
    format!("exec sh -c {}", quote(&inner))
}

/// The script that starts the server detached from the SSH session, through
/// the login shell so that the PATH of the profile applies.
pub fn launch_script(start: &StartFile) -> String {
    let run = quote(&run_command(start));
    let log = quote(OUTPUT_FILE);
    let pid = quote(PID_FILE);
    format!(
        "mkdir -p .monolith logs && rm -f {pid}\n\
         : > {log}\n\
         login=\"${{SHELL:-sh}}\"\n\
         run={run}\n\
         if command -v setsid >/dev/null 2>&1; then\n\
         setsid nohup \"$login\" -lc \"$run\" </dev/null >>{log} 2>&1 &\n\
         else\n\
         nohup \"$login\" -lc \"$run\" </dev/null >>{log} 2>&1 &\n\
         fi\n\
         echo $! > {pid}\n"
    )
}

/// The shell script that finds the server's processes. It prints `PID n` for
/// the process in the PID file and `PROC n command` for each Java process of
/// the user that runs in the server folder and names a file of that folder in
/// its command line, so that other Java programs of the user are not taken for
/// the server. One `ls` reads the folder of every process, and the output
/// file is emptied when it passes [`OUTPUT_CAP_KIB`]. A PID file that no
/// longer leads to the server is removed.
const SCAN_SCRIPT: &str = r#"here=$(pwd -P)
base=${here%/}
pidfile=__PID_FILE__
output=__OUTPUT_FILE__
ties() {
  while IFS= read -r word; do
    word=${word#@}
    case "$word" in
      ''|-*) ;;
      /*) case "$word" in "$base"/*) [ -f "$word" ] && return 0;; esac;;
      *) [ -f "$word" ] && return 0;;
    esac
  done
  return 1
}
pid=''
[ -f "$pidfile" ] && read -r pid < "$pidfile"
case "$pid" in ''|*[!0-9]*) pid='';; esac
if [ -n "$pid" ]; then
  mine=''
  if kill -0 "$pid" 2>/dev/null; then
    if [ -d "/proc/$pid" ]; then
      [ "$(readlink "/proc/$pid/cwd" 2>/dev/null)" = "$here" ] && mine=1
    else
      ps -o command= -p "$pid" 2>/dev/null | tr ' ' '\n' | ties && mine=1
    fi
  fi
  if [ -n "$mine" ]; then echo "PID $pid"; else rm -f "$pidfile"; fi
fi
ls -l /proc/[0-9]*/cwd 2>/dev/null | grep -F -- " -> $here" | while IFS= read -r line; do
  [ "${line#* -> }" = "$here" ] || continue
  d=${line%% -> *}
  d=${d##* }
  d=${d%/cwd}
  [ -O "$d" ] || continue
  tr '\000' '\n' < "$d/cmdline" 2>/dev/null | ties || continue
  printf 'PROC %s %s\n' "${d#/proc/}" "$(tr '\000' ' ' < "$d/cmdline" 2>/dev/null)"
done
[ -f "$output" ] && [ -n "$(find "$output" -size +__OUTPUT_CAP__k 2>/dev/null)" ] && : > "$output"
true
"#;

pub fn scan_script() -> String {
    SCAN_SCRIPT
        .replace("__PID_FILE__", &quote(PID_FILE))
        .replace("__OUTPUT_FILE__", &quote(OUTPUT_FILE))
        .replace("__OUTPUT_CAP__", &OUTPUT_CAP_KIB.to_string())
}

/// Prints what the server printed: all of it when it is short, else its first
/// [`OUTPUT_HEAD_LINES`] lines, a line with [`OUTPUT_SKIPPED`], and its last
/// [`OUTPUT_TAIL_LINES`] lines. The first lines are what a script that fails
/// at once prints, and the last ones what a server that crashes prints.
fn output_script() -> String {
    let log = quote(OUTPUT_FILE);
    let kept = OUTPUT_HEAD_LINES + OUTPUT_TAIL_LINES;
    format!(
        "lines=$(wc -l 2>/dev/null < {log} | tr -d ' ' || echo 0)\n\
         if [ \"${{lines:-0}}\" -gt {kept} ] 2>/dev/null; then\n\
         head -n {OUTPUT_HEAD_LINES} {log} 2>/dev/null\n\
         printf '%s\\n' '{OUTPUT_SKIPPED}'\n\
         tail -n {OUTPUT_TAIL_LINES} {log} 2>/dev/null\n\
         else\n\
         cat {log} 2>/dev/null\n\
         fi\n"
    )
}

pub fn start_probe_script() -> String {
    format!(
        "{}printf '%s\\n' '{OUTPUT_MARKER}'\n{}true\n",
        scan_script(),
        output_script()
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerProcess {
    pub pid: u32,
    pub command: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProcessScan {
    pub pid_file: Option<u32>,
    pub processes: Vec<ServerProcess>,
}

fn is_java(command: &str) -> bool {
    command
        .split_whitespace()
        .next()
        .and_then(|program| program.rsplit('/').next())
        .is_some_and(|name| name.starts_with("java"))
}

pub fn parse_scan(output: &str) -> ProcessScan {
    let mut scan = ProcessScan::default();
    for line in output.lines() {
        if let Some(pid) = line.strip_prefix("PID ") {
            if let Ok(pid) = pid.trim().parse() {
                scan.pid_file = Some(pid);
            }
        } else if let Some(rest) = line.strip_prefix("PROC ") {
            let (pid, command) = rest.split_once(' ').unwrap_or((rest, ""));
            if let Ok(pid) = pid.parse() {
                scan.processes.push(ServerProcess {
                    pid,
                    command: command.trim().to_owned(),
                });
            }
        }
    }
    scan
}

/// How a start is going, from the process and the end of what it printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartProgress {
    Booting,
    Booted,
    Exited { output: String },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartProbe {
    pub targets: Targets,
    pub output: String,
}

impl StartProbe {
    pub fn progress(&self) -> StartProgress {
        if !self.targets.is_running() {
            return StartProgress::Exited {
                output: self.output.clone(),
            };
        }
        if self.output.lines().any(|line| line.contains(BOOTED_LINE)) {
            StartProgress::Booted
        } else {
            StartProgress::Booting
        }
    }
}

/// The lines of `output` without blank ones and with long lines cut, so that
/// one runaway line cannot hide the rest.
fn tidy_output(output: &str) -> String {
    output
        .lines()
        .map(str::trim_end)
        .filter(|line| !line.trim().is_empty())
        .map(|line| match line.char_indices().nth(OUTPUT_LINE_CHARS) {
            Some((end, _)) => format!("{}...", &line[..end]),
            None => line.to_owned(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn parse_start_probe(text: &str) -> StartProbe {
    let (scan_text, output) =
        text.split_once(OUTPUT_MARKER).unwrap_or((text, ""));
    StartProbe {
        targets: targets_of(&parse_scan(scan_text)),
        output: tidy_output(output),
    }
}

/// Whether the server printed that it did not start because the EULA is not
/// accepted.
pub fn eula_refused(output: &str) -> bool {
    output.to_lowercase().contains(EULA_LINE)
}

/// The processes that belong to the server: the one in the PID file, and the
/// Java processes whose working folder is the server folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Targets {
    pub group: Option<u32>,
    pub java: Vec<u32>,
}

impl Targets {
    pub fn is_running(&self) -> bool {
        self.group.is_some() || !self.java.is_empty()
    }
}

pub fn targets_of(scan: &ProcessScan) -> Targets {
    let mut java: Vec<u32> = scan
        .processes
        .iter()
        .filter(|process| is_java(&process.command))
        .map(|process| process.pid)
        .filter(|pid| Some(*pid) != scan.pid_file)
        .collect();
    java.sort_unstable();
    java.dedup();
    Targets {
        group: scan.pid_file,
        java,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Term,
    Kill,
}

impl Signal {
    fn flag(self) -> &'static str {
        match self {
            Self::Term => "-TERM",
            Self::Kill => "-KILL",
        }
    }
}

pub fn signal_script(signal: Signal, targets: &Targets) -> String {
    let flag = signal.flag();
    let group = targets.group.map(|pid| {
        format!(
            "kill {flag} -- -{pid} 2>/dev/null || kill {flag} {pid} 2>/dev/null\n"
        )
    });
    let java = targets
        .java
        .iter()
        .map(|pid| format!("kill {flag} {pid} 2>/dev/null\n"));
    group
        .into_iter()
        .chain(java)
        .chain(["true\n".to_owned()])
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopMethod {
    Rcon,
    Signal,
}

pub fn stop_method(rcon_configured: bool) -> StopMethod {
    if rcon_configured {
        StopMethod::Rcon
    } else {
        StopMethod::Signal
    }
}

pub async fn scan(client: &SftpClient) -> crate::Result<ProcessScan> {
    let output = execute(client, &scan_script(), ExecLimits::PROBE).await?;
    Ok(parse_scan(&output.text()))
}

pub async fn targets(client: &SftpClient) -> crate::Result<Targets> {
    Ok(targets_of(&scan(client).await?))
}

/// Runs `script` in the server folder. A script that exits with a status
/// other than zero fails with what it printed.
async fn execute(
    client: &SftpClient,
    script: &str,
    limits: ExecLimits,
) -> crate::Result<ExecOutput> {
    let output =
        run_script(client, script, limits, &CancellationToken::new()).await?;
    match output.exit_code {
        Some(code) if code != 0 => Err(ErrorKind::SshCommandFailed {
            code,
            output: failure_detail(&output),
        }
        .into()),
        _ => Ok(output),
    }
}

pub async fn launch(
    client: &SftpClient,
    start: &StartFile,
) -> crate::Result<()> {
    execute(client, &launch_script(start), ExecLimits::PROBE).await?;
    Ok(())
}

pub async fn send_signal(
    client: &SftpClient,
    signal: Signal,
    targets: &Targets,
) -> crate::Result<()> {
    if !targets.is_running() {
        return Ok(());
    }
    execute(client, &signal_script(signal, targets), ExecLimits::PROBE).await?;
    Ok(())
}

pub async fn probe_start(client: &SftpClient) -> crate::Result<StartProbe> {
    let output =
        execute(client, &start_probe_script(), ExecLimits::PROBE).await?;
    Ok(parse_start_probe(&output.text()))
}

/// Polls `still_running` until it says no, or `cap` has passed. Returns
/// whether the server is gone.
pub async fn wait_until_gone<F, Fut>(
    mut still_running: F,
    cap: Duration,
    interval: Duration,
) -> crate::Result<bool>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = crate::Result<bool>>,
{
    let deadline = Instant::now() + cap;
    loop {
        if !still_running().await? {
            return Ok(true);
        }
        if Instant::now() >= deadline {
            return Ok(false);
        }
        sleep(interval).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ssh::install::installer::Installer;

    fn unquote(text: &str) -> String {
        let mut out = String::new();
        let mut quoted = false;
        let mut characters = text.chars();
        while let Some(character) = characters.next() {
            match (quoted, character) {
                (false, '\'') => quoted = true,
                (true, '\'') => quoted = false,
                (false, '\\') => out.extend(characters.next()),
                (_, other) => out.push(other),
            }
        }
        out
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn a_start_script_wins_over_a_run_script_and_jars() {
        let all = names(&["server.jar", "run.sh", "start.sh", "mods"]);
        assert_eq!(
            pick_start_file(&all),
            Some(StartFile::Script("start.sh".into()))
        );
        assert_eq!(
            pick_start_file(&names(&["server.jar", "run.sh"])),
            Some(StartFile::Script("run.sh".into()))
        );
    }

    #[test]
    fn jars_are_tried_in_a_fixed_order() {
        assert_eq!(
            pick_start_file(&names(&[
                "server.jar",
                "fabric-server-launch.jar"
            ])),
            Some(StartFile::Jar("fabric-server-launch.jar".into()))
        );
        assert_eq!(
            pick_start_file(&names(&["spigot.jar", "server.jar"])),
            Some(StartFile::Jar("server.jar".into()))
        );
        assert_eq!(
            pick_start_file(&names(&["minecraft_server.jar"])),
            Some(StartFile::Jar("minecraft_server.jar".into()))
        );
    }

    #[test]
    fn a_hand_downloaded_jar_starts_the_server_when_it_is_the_only_one() {
        assert_eq!(
            pick_start_file(&names(&["paper-1.21.1-123.jar", "mods"])),
            Some(StartFile::Jar("paper-1.21.1-123.jar".into()))
        );
        assert_eq!(
            pick_start_file(&names(&["a.jar", "paper.jar"])),
            Some(StartFile::Jar("paper.jar".into()))
        );
    }

    #[test]
    fn nothing_that_only_looks_like_a_start_file_counts() {
        assert_eq!(
            pick_start_file(&names(&["Start.sh", "a.jar", "b.jar", "mods"])),
            None
        );
        assert_eq!(
            pick_start_file(&names(&["forge-1.20.1-47.2.0-installer.jar"])),
            None
        );
        assert_eq!(pick_start_file(&names(&["notes.txt", "mods"])), None);
        assert_eq!(pick_start_file(&[]), None);
    }

    #[test]
    fn a_lone_installer_is_named_and_does_not_start_the_server() {
        assert_eq!(
            search_start_file(&names(&[
                "mods",
                "neoforge-21.1.268-installer.jar"
            ])),
            StartSearch::InstallerOnly(
                "neoforge-21.1.268-installer.jar".into()
            )
        );
        assert_eq!(
            search_start_file(&names(&["notes.txt"])),
            StartSearch::Nothing
        );
        assert_eq!(
            search_start_file(&names(&[
                "neoforge-21.1.268-installer.jar",
                "start.sh"
            ])),
            StartSearch::Found(StartFile::Script("start.sh".into()))
        );
    }

    #[test]
    fn a_script_is_run_directly_or_through_sh() {
        let script = launch_script(&StartFile::Script("start.sh".into()));
        assert!(script.contains("command -v setsid"));
        assert!(script.contains("setsid nohup \"$login\" -lc \"$run\""));
        assert!(script.contains("\nnohup \"$login\" -lc \"$run\""));
        assert!(script.contains("</dev/null >>'logs/monolith.out' 2>&1 &"));
        assert!(script.contains("echo $! > '.monolith/server.pid'"));
        assert!(script.contains("'./start.sh'"));
        assert!(script.contains("login=\"${SHELL:-sh}\""));
    }

    #[test]
    fn a_script_with_windows_line_endings_is_repaired_before_it_runs() {
        let script = launch_script(&StartFile::Script("start.sh".into()));
        assert!(script.contains("tr -d"));
        let inner = unquote(
            run_command(&StartFile::Script("start.sh".into()))
                .strip_prefix("exec sh -c ")
                .unwrap(),
        );
        assert!(inner.contains("grep -q \"$(printf '\\r')\" './start.sh'"));
        assert!(inner.contains("tr -d '\\r' < './start.sh' > './start.sh'.lf"));
        assert!(inner.contains("cat './start.sh'.lf > './start.sh'"));
        assert!(inner.ends_with(
            "if [ -x './start.sh' ]; then exec './start.sh'; else exec sh './start.sh'; fi"
        ));
    }

    #[test]
    fn a_jar_is_started_with_java() {
        let script = launch_script(&StartFile::Jar("server.jar".into()));
        assert!(script.contains("exec java -jar"));
        assert!(script.contains("server.jar"));
        assert!(script.contains("nogui"));
    }

    #[test]
    fn the_run_command_is_one_quoted_argument_of_the_login_shell() {
        let command = run_command(&StartFile::Script("run.sh".into()));
        assert!(command.starts_with("exec sh -c '"));
        assert!(command.ends_with('\''));
        let name = "a'; rm -rf ~; '.jar";
        let hostile = run_command(&StartFile::Jar(name.into()));
        let inner = unquote(hostile.strip_prefix("exec sh -c ").unwrap());
        assert_eq!(inner, format!("exec java -jar {} nogui", quote(name)));
        assert_eq!(unquote(&quote(name)), name);
    }

    #[test]
    fn the_scan_is_read_from_its_lines() {
        let output = "Welcome to the host\nPID 4242\nPROC 4243 /usr/bin/java -Xmx2G -jar server.jar nogui\nPROC 4300 sh start.sh\nPROC x bad\nPID zzz\n";
        let scan = parse_scan(output);
        assert_eq!(scan.pid_file, Some(4242));
        assert_eq!(scan.processes.len(), 2);
        assert_eq!(scan.processes[0].pid, 4243);
        assert!(scan.processes[0].command.starts_with("/usr/bin/java"));
    }

    #[test]
    fn only_java_in_the_folder_and_the_saved_pid_are_targets() {
        let scan = parse_scan(
            "PID 10\nPROC 10 sh start.sh\nPROC 11 /opt/jdk/bin/java -jar a.jar\nPROC 12 bash\nPROC 11 java\n",
        );
        let found = targets_of(&scan);
        assert_eq!(found.group, Some(10));
        assert_eq!(found.java, vec![11]);
        assert!(found.is_running());

        assert!(!targets_of(&parse_scan("PROC 12 bash\n")).is_running());
        assert!(!targets_of(&parse_scan("")).is_running());
        let by_hand = targets_of(&parse_scan("PROC 77 java -jar server.jar\n"));
        assert_eq!(by_hand.group, None);
        assert_eq!(by_hand.java, vec![77]);
    }

    #[test]
    fn a_program_called_javascript_tooling_is_not_java_unless_it_starts_with_java()
     {
        assert!(is_java("java -jar a.jar"));
        assert!(is_java("/usr/lib/jvm/java-21/bin/java -jar a.jar"));
        assert!(!is_java("node java.js"));
        assert!(!is_java(""));
    }

    #[test]
    fn signals_name_only_the_matched_processes() {
        let found = Targets {
            group: Some(10),
            java: vec![11, 12],
        };
        let term = signal_script(Signal::Term, &found);
        assert_eq!(
            term,
            "kill -TERM -- -10 2>/dev/null || kill -TERM 10 2>/dev/null\nkill -TERM 11 2>/dev/null\nkill -TERM 12 2>/dev/null\ntrue\n"
        );
        let kill = signal_script(
            Signal::Kill,
            &Targets {
                group: None,
                java: vec![5],
            },
        );
        assert_eq!(kill, "kill -KILL 5 2>/dev/null\ntrue\n");
    }

    #[test]
    fn rcon_stops_when_it_is_configured_and_a_signal_otherwise() {
        assert_eq!(stop_method(true), StopMethod::Rcon);
        assert_eq!(stop_method(false), StopMethod::Signal);
    }

    #[test]
    fn a_start_is_read_from_the_process_and_the_output() {
        let booting = parse_start_probe(
            "PID 10\nPROC 11 /usr/bin/java -jar server.jar\nMONOLITH-OUTPUT\nLoading libraries\n",
        );
        assert_eq!(booting.progress(), StartProgress::Booting);

        let booted = parse_start_probe(
            "PID 10\nMONOLITH-OUTPUT\nDone (4.2s)! For help, type \"help\"\n",
        );
        assert_eq!(booted.progress(), StartProgress::Booted);

        let exited = parse_start_probe(
            "MONOLITH-OUTPUT\nLoading libraries\nYou need to agree to the EULA\n",
        );
        assert_eq!(
            exited.progress(),
            StartProgress::Exited {
                output: "Loading libraries\nYou need to agree to the EULA"
                    .to_owned()
            }
        );
    }

    #[test]
    fn a_start_without_output_marker_has_no_output() {
        let probe = parse_start_probe("PID 10\n");
        assert_eq!(probe.output, "");
        assert_eq!(probe.progress(), StartProgress::Booting);
    }

    #[test]
    fn the_eula_is_found_in_any_case() {
        assert!(eula_refused(
            "[ERROR] You need to agree to the EULA in order to run the server."
        ));
        assert!(eula_refused("you need to AGREE TO THE EULA"));
        assert!(!eula_refused("Address already in use"));
    }

    #[test]
    fn the_launch_clears_the_output_of_the_last_start() {
        let script = launch_script(&StartFile::Script("start.sh".into()));
        assert!(script.contains(": > 'logs/monolith.out'"));
    }

    #[test]
    fn the_scan_reads_every_folder_with_one_listing_and_ties_a_process_to_the_server()
     {
        let script = scan_script();
        assert!(!script.contains("__"));
        assert_eq!(script.matches("ls -l /proc/[0-9]*/cwd").count(), 1);
        assert!(script.contains("pidfile='.monolith/server.pid'"));
        assert!(script.contains("output='logs/monolith.out'"));
        assert!(script.contains("-size +1024k"));
        assert!(script.contains("ties()"));
        assert!(script.contains("rm -f \"$pidfile\""));
        assert!(script.contains("ps -o command= -p"));
    }

    #[test]
    fn the_start_probe_reads_the_scan_and_the_ends_of_the_output() {
        let script = start_probe_script();
        assert!(script.starts_with(&scan_script()));
        assert!(script.contains("MONOLITH-OUTPUT"));
        assert!(script.contains("head -n 5 'logs/monolith.out'"));
        assert!(script.contains("tail -n 20 'logs/monolith.out'"));
        assert!(script.contains("-gt 25"));
    }

    #[test]
    fn the_output_keeps_its_first_lines_and_cuts_only_long_lines() {
        let long = "x".repeat(OUTPUT_LINE_CHARS + 50);
        let probe = parse_start_probe(&format!(
            "MONOLITH-OUTPUT\n./start.sh: 2: set: Illegal option -\n\n{long}\n...\nlast\n"
        ));
        let lines: Vec<&str> = probe.output.lines().collect();
        assert_eq!(lines[0], "./start.sh: 2: set: Illegal option -");
        assert_eq!(lines[1], format!("{}...", "x".repeat(OUTPUT_LINE_CHARS)));
        assert_eq!(lines[2..], ["...", "last"]);
    }

    #[test]
    fn a_script_monolith_wrote_is_told_from_one_the_owner_wrote() {
        let installer = InstallerScript::new(
            Installer::NeoForge,
            "1.21.1",
            "21.1.268",
            "neoforge-21.1.268-installer.jar",
        )
        .unwrap();
        let script = StartScript::Installer(installer);
        assert_eq!(
            StartScript::written_by_monolith(&script.text()),
            Some(script)
        );
        assert_eq!(
            StartScript::written_by_monolith(&start_script_text("server.jar")),
            Some(StartScript::Jar("server.jar".into()))
        );
        assert_eq!(
            StartScript::written_by_monolith(
                "#!/bin/sh\nexec java -jar a.jar\n"
            ),
            None
        );
    }

    #[test]
    fn the_start_script_runs_the_jar_and_quotes_it() {
        assert_eq!(
            start_script_text("fabric-server-launch.jar"),
            "#!/bin/sh\ncd \"$(dirname \"$0\")\" || exit 1\nexec java -jar 'fabric-server-launch.jar' nogui\n"
        );
    }

    #[tokio::test]
    async fn waiting_ends_when_the_server_is_gone() {
        let polls = std::sync::atomic::AtomicU32::new(0);
        let gone = wait_until_gone(
            || {
                let seen =
                    polls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                async move { Ok(seen < 2) }
            },
            Duration::from_secs(5),
            Duration::from_millis(5),
        )
        .await
        .unwrap();
        assert!(gone);
        assert_eq!(polls.load(std::sync::atomic::Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn waiting_gives_up_after_the_cap() {
        let gone = wait_until_gone(
            || async { Ok(true) },
            Duration::from_millis(30),
            Duration::from_millis(10),
        )
        .await
        .unwrap();
        assert!(!gone);
    }
}
