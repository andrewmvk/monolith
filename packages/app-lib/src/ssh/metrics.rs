//! CPU, memory and storage of a self-hosted Minecraft server, read from the
//! host's `/proc` over the server's SFTP session. No shell is involved.
//!
//! The server is the Java process whose working folder is the server's
//! remote root, or that was started from a jar inside it. Its id is found
//! once by scanning `/proc` and then remembered; each poll checks that the
//! process still has the same start time before trusting it, so a reused id
//! is never mistaken for the server.
//!
//! CPU is the share of all of the host's CPU time the process used between
//! two polls: the process's `utime + stime` against the sum of the aggregate
//! `cpu` line of `/proc/stat`. Both are counted in the same clock ticks, so
//! the tick rate (`CLK_TCK`, 100 on Linux) cancels out and is not assumed.
//! CPU quotas of a container are not taken into account.
//!
//! Memory is the resident set (`VmRSS`) of the process against the host's
//! `MemTotal`, or against the cgroup memory limit when that is smaller.
use crate::ssh::sftp::{SftpClient, SystemFile};
use futures::stream::{self, StreamExt};
use std::time::{Duration, Instant};

const SCAN_CONCURRENCY: usize = 16;
/// How soon the process list is scanned again after a scan that found no
/// server process, by the number of scans in a row that found none. Scanning
/// a host with many processes is expensive, so a stopped server is looked
/// for less and less often.
const SCAN_BACKOFF: [Duration; 3] = [
    Duration::from_secs(10),
    Duration::from_secs(30),
    Duration::from_secs(60),
];
/// The shortest time between two storage walks.
const STORAGE_REFRESH: Duration = Duration::from_secs(60);
/// A walk may only take up a tenth of the time between two walks.
const STORAGE_REFRESH_PER_WALK: u32 = 10;
const KIB: u64 = 1024;

/// The CPU time a process and the host have used so far, in clock ticks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CpuSample {
    pub process_ticks: u64,
    pub total_ticks: u64,
}

/// The fields of `/proc/<pid>/stat` that are used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ProcessStat {
    /// Clock ticks after boot at which the process started.
    pub start_time: u64,
    /// `utime + stime`.
    pub ticks: u64,
}

/// Splits the contents of `/proc/<pid>/cmdline` into arguments.
fn parse_cmdline(raw: &[u8]) -> Vec<String> {
    let mut args: Vec<String> = raw
        .split(|byte| *byte == 0)
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect();
    if args.last().is_some_and(String::is_empty) {
        args.pop();
    }
    args
}

/// Whether the command is a Java launcher: `java`, `/usr/bin/java`,
/// `javaw.exe`.
fn is_java_command(args: &[String]) -> bool {
    args.first().is_some_and(|program| {
        let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
        name.to_ascii_lowercase().starts_with("java")
    })
}

fn is_jar_in_folder(argument: &str, folder: &str) -> bool {
    if !argument.starts_with('/')
        || !argument.to_ascii_lowercase().ends_with(".jar")
    {
        return false;
    }
    let folder = folder.trim_end_matches('/');
    argument
        .rsplit_once('/')
        .is_some_and(|(parent, _)| parent.trim_end_matches('/') == folder)
}

/// Whether a Java process belongs to the server in `root`: it either runs in
/// `root` or was started from a jar that lies directly in it.
fn matches_server(args: &[String], cwd: Option<&str>, root: &str) -> bool {
    let in_root = cwd.is_some_and(|cwd| {
        cwd.trim_end_matches('/') == root.trim_end_matches('/')
    });
    in_root || args.iter().any(|arg| is_jar_in_folder(arg, root))
}

/// The total CPU time of all cores, from the aggregate line of `/proc/stat`.
/// The guest columns are left out: the kernel counts them in `user` already.
fn parse_total_cpu_ticks(stat: &str) -> Option<u64> {
    let line = stat.lines().next()?;
    let mut fields = line.split_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }
    let ticks: Vec<u64> = fields
        .take(8)
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    (ticks.len() >= 4).then(|| ticks.iter().sum())
}

/// The start time and CPU time of a process, from `/proc/<pid>/stat`. The
/// name in the second field may hold spaces and parentheses, so the fields
/// are counted from the last `)`.
fn parse_process_stat(stat: &str) -> Option<ProcessStat> {
    let after_name = &stat[stat.rfind(')')? + 1..];
    let fields: Vec<&str> = after_name.split_whitespace().collect();
    let field = |number: usize| fields.get(number - 3)?.parse::<u64>().ok();
    Some(ProcessStat {
        start_time: field(22)?,
        ticks: field(14)?.checked_add(field(15)?)?,
    })
}

fn parse_kib_field(text: &str, name: &str) -> Option<u64> {
    let line = text.lines().find_map(|line| line.strip_prefix(name))?;
    let value = line.trim_start_matches(':').split_whitespace().next()?;
    value.parse::<u64>().ok()?.checked_mul(KIB)
}

/// `MemTotal` of `/proc/meminfo`, in bytes.
fn parse_mem_total(meminfo: &str) -> Option<u64> {
    parse_kib_field(meminfo, "MemTotal")
}

/// `VmRSS` of `/proc/<pid>/status`, in bytes.
fn parse_vm_rss(status: &str) -> Option<u64> {
    parse_kib_field(status, "VmRSS")
}

/// A cgroup memory limit in bytes. `max` and anything that is not a number
/// mean there is no limit.
fn parse_cgroup_limit(text: &str) -> Option<u64> {
    text.trim().parse().ok().filter(|limit| *limit > 0)
}

/// The share of the host's CPU time the process used between two samples,
/// from 0 to 100. `None` when the host's clock did not advance.
fn cpu_percent(previous: CpuSample, current: CpuSample) -> Option<f64> {
    let total = current.total_ticks.checked_sub(previous.total_ticks)?;
    if total == 0 {
        return None;
    }
    let process = current.process_ticks.saturating_sub(previous.process_ticks);
    Some((process as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
}

struct TrackedProcess {
    pid: u32,
    start_time: u64,
    sample: Option<CpuSample>,
}

#[derive(Default)]
struct StorageCache {
    bytes: Option<u64>,
    finished: Option<Instant>,
    took: Duration,
    walking: bool,
}

/// What is remembered between two polls of one server.
#[derive(Default)]
pub struct MetricsState {
    process: Option<TrackedProcess>,
    last_scan: Option<Instant>,
    empty_scans: usize,
    last_cpu: f64,
    storage: StorageCache,
}

impl MetricsState {
    fn scan_due(&self) -> bool {
        let wait = SCAN_BACKOFF[self.empty_scans.min(SCAN_BACKOFF.len() - 1)];
        self.last_scan
            .is_none_or(|scanned| scanned.elapsed() >= wait)
    }

    /// The storage used by the server as of the last finished walk.
    pub fn storage_bytes(&self) -> Option<u64> {
        self.storage.bytes
    }

    /// Whether a storage walk should start now. When it should, the caller
    /// owns the walk until it calls [`Self::finish_storage_walk`]. Walks
    /// are spaced out further the longer they take.
    pub fn begin_storage_walk(&mut self) -> bool {
        let cache = &mut self.storage;
        let wait = STORAGE_REFRESH.max(cache.took * STORAGE_REFRESH_PER_WALK);
        let due = cache
            .finished
            .is_none_or(|finished| finished.elapsed() >= wait);
        if cache.walking || !due {
            return false;
        }
        cache.walking = true;
        true
    }

    /// Ends a walk. A failed walk (`None`) keeps the previous size.
    pub fn finish_storage_walk(&mut self, bytes: Option<u64>, took: Duration) {
        let cache = &mut self.storage;
        cache.walking = false;
        cache.finished = Some(Instant::now());
        cache.took = took;
        if bytes.is_some() {
            cache.bytes = bytes;
        }
    }
}

/// The server's process and the host's memory at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HostReading {
    /// A process of the server was found.
    pub running: bool,
    pub cpu_percent: f64,
    pub ram_usage_bytes: u64,
    pub ram_total_bytes: u64,
}

async fn read_text(
    client: &SftpClient,
    file: SystemFile,
) -> crate::Result<Option<String>> {
    Ok(client
        .read_system_file(file)
        .await?
        .map(|raw| String::from_utf8_lossy(&raw).into_owned()))
}

async fn read_process_stat(
    client: &SftpClient,
    pid: u32,
) -> crate::Result<Option<ProcessStat>> {
    Ok(read_text(client, SystemFile::ProcessStat(pid))
        .await?
        .and_then(|text| parse_process_stat(&text)))
}

async fn memory_total(
    client: &SftpClient,
    host_total: u64,
) -> crate::Result<u64> {
    let mut total = host_total;
    for file in [SystemFile::CgroupMemoryMax, SystemFile::CgroupMemoryLimitV1] {
        if let Some(text) = read_text(client, file).await?
            && let Some(limit) = parse_cgroup_limit(&text)
            && limit < total
        {
            total = limit;
        }
    }
    Ok(total)
}

async fn find_server_process(
    client: &SftpClient,
) -> crate::Result<Option<(TrackedProcess, ProcessStat)>> {
    let Some(pids) = client.list_process_ids().await? else {
        return Ok(None);
    };
    let root = client.root();
    let matches: Vec<crate::Result<Option<u32>>> = stream::iter(pids)
        .map(|pid| async move {
            let Some(raw) = client
                .read_system_file(SystemFile::ProcessCmdline(pid))
                .await?
            else {
                return Ok(None);
            };
            let args = parse_cmdline(&raw);
            if !is_java_command(&args) {
                return Ok(None);
            }
            let cwd = client.read_process_cwd(pid).await?;
            Ok(matches_server(&args, cwd.as_deref(), root).then_some(pid))
        })
        .buffer_unordered(SCAN_CONCURRENCY)
        .collect()
        .await;

    let mut lowest: Option<u32> = None;
    for found in matches {
        if let Some(pid) = found? {
            lowest = Some(lowest.map_or(pid, |current| current.min(pid)));
        }
    }
    let Some(pid) = lowest else {
        return Ok(None);
    };
    Ok(read_process_stat(client, pid).await?.map(|stat| {
        let tracked = TrackedProcess {
            pid,
            start_time: stat.start_time,
            sample: None,
        };
        (tracked, stat)
    }))
}

/// Reads the CPU and memory of the server's process. `None` when the host
/// does not offer `/proc`, for example because it is not Linux or SFTP is
/// confined to a folder. A server that is not running is a reading with
/// zeros.
pub async fn collect(
    client: &SftpClient,
    state: &mut MetricsState,
) -> crate::Result<Option<HostReading>> {
    let Some(cpu_stat) = read_text(client, SystemFile::CpuStat).await? else {
        return Ok(None);
    };
    let Some(total_ticks) = parse_total_cpu_ticks(&cpu_stat) else {
        return Ok(None);
    };
    let Some(mem_total) = read_text(client, SystemFile::MemoryInfo)
        .await?
        .and_then(|text| parse_mem_total(&text))
    else {
        return Ok(None);
    };
    let ram_total_bytes = memory_total(client, mem_total).await?;

    let mut current = None;
    if let Some(tracked) = &state.process {
        match read_process_stat(client, tracked.pid).await? {
            Some(stat) if stat.start_time == tracked.start_time => {
                current = Some(stat);
            }
            _ => state.process = None,
        }
    }
    if state.process.is_none() && state.scan_due() {
        state.last_scan = Some(Instant::now());
        if let Some((tracked, stat)) = find_server_process(client).await? {
            state.empty_scans = 0;
            state.process = Some(tracked);
            current = Some(stat);
        } else {
            state.empty_scans += 1;
        }
    }

    let (Some(tracked), Some(stat)) = (state.process.as_mut(), current) else {
        state.last_cpu = 0.0;
        return Ok(Some(HostReading {
            running: false,
            cpu_percent: 0.0,
            ram_usage_bytes: 0,
            ram_total_bytes,
        }));
    };

    let sample = CpuSample {
        process_ticks: stat.ticks,
        total_ticks,
    };
    match tracked
        .sample
        .and_then(|previous| cpu_percent(previous, sample))
    {
        Some(percent) => {
            state.last_cpu = percent;
            tracked.sample = Some(sample);
        }
        None if tracked.sample.is_none() => {
            state.last_cpu = 0.0;
            tracked.sample = Some(sample);
        }
        None => {}
    }

    let ram_usage_bytes =
        read_text(client, SystemFile::ProcessStatus(tracked.pid))
            .await?
            .and_then(|text| parse_vm_rss(&text))
            .unwrap_or(0);
    Ok(Some(HostReading {
        running: true,
        cpu_percent: state.last_cpu,
        ram_usage_bytes,
        ram_total_bytes,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROC_STAT: &str = "cpu  4705 150 3120 169050 312 0 45 12 0 0\n\
        cpu0 1100 40 800 42000 80 0 20 3 0 0\n\
        intr 1234 5 6\n";

    const SERVER_STAT: &str = "4242 (java) S 1 4242 4242 0 -1 4194560 \
        98172 0 12 0 5300 700 0 0 20 0 41 0 2468013 6174015488 421337 \
        18446744073709551615 4194304 4196093 140726 0 0 0 0 0 0 0 0 0 17 2 0 \
        0 0 0 0\n";

    fn args(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|part| (*part).to_owned()).collect()
    }

    #[test]
    fn splits_a_cmdline_at_nul_bytes() {
        assert_eq!(
            parse_cmdline(b"java\0-Xmx4G\0-jar\0server.jar\0nogui\0"),
            args(&["java", "-Xmx4G", "-jar", "server.jar", "nogui"])
        );
        assert!(parse_cmdline(b"").is_empty());
        assert_eq!(parse_cmdline(b"java\0\0x\0"), args(&["java", "", "x"]));
    }

    #[test]
    fn recognises_java_launchers() {
        assert!(is_java_command(&args(&["java", "-jar", "a.jar"])));
        assert!(is_java_command(&args(&["/usr/lib/jvm/jdk-21/bin/java"])));
        assert!(is_java_command(&args(&["C:\\Java\\bin\\javaw.exe"])));
        assert!(!is_java_command(&args(&["bash", "start.sh", "java"])));
        assert!(!is_java_command(&args(&["screen", "-S", "java"])));
        assert!(!is_java_command(&[]));
    }

    #[test]
    fn matches_the_server_by_working_folder() {
        let java = args(&["java", "-jar", "paper.jar"]);
        assert!(matches_server(&java, Some("/srv/mc"), "/srv/mc"));
        assert!(matches_server(&java, Some("/srv/mc/"), "/srv/mc"));
        assert!(!matches_server(&java, Some("/srv/mc/world"), "/srv/mc"));
        assert!(!matches_server(&java, Some("/srv/other"), "/srv/mc"));
        assert!(!matches_server(&java, None, "/srv/mc"));
    }

    #[test]
    fn matches_the_server_by_jar_when_the_folder_is_unreadable() {
        let java = args(&["java", "-Xmx2G", "-jar", "/srv/mc/paper.jar"]);
        assert!(matches_server(&java, None, "/srv/mc"));
        assert!(matches_server(&java, Some("/"), "/srv/mc"));
        let elsewhere = args(&["java", "-jar", "/srv/mcx/paper.jar"]);
        assert!(!matches_server(&elsewhere, None, "/srv/mc"));
        let nested = args(&["java", "-jar", "/srv/mc/mods/lib.jar"]);
        assert!(!matches_server(&nested, None, "/srv/mc"));
        let relative = args(&["java", "-jar", "paper.jar"]);
        assert!(!matches_server(&relative, None, "/srv/mc"));
    }

    #[test]
    fn sums_the_aggregate_cpu_line() {
        assert_eq!(parse_total_cpu_ticks(PROC_STAT), Some(177_394));
        assert_eq!(parse_total_cpu_ticks("cpu0 1 2 3 4\n"), None);
        assert_eq!(parse_total_cpu_ticks("cpu 1 2 3 4\n"), Some(10));
        assert_eq!(parse_total_cpu_ticks("cpu a b c d\n"), None);
        assert_eq!(parse_total_cpu_ticks(""), None);
    }

    #[test]
    fn reads_the_process_stat() {
        let stat = parse_process_stat(SERVER_STAT).unwrap();
        assert_eq!(stat.ticks, 6000);
        assert_eq!(stat.start_time, 2_468_013);
    }

    #[test]
    fn counts_stat_fields_after_a_tricky_process_name() {
        let tricky = "7 (my (java) x) R 1 7 7 0 -1 0 0 0 0 0 10 5 0 0 20 0 1 \
            0 999 0 0 0\n";
        let stat = parse_process_stat(tricky).unwrap();
        assert_eq!(stat.ticks, 15);
        assert_eq!(stat.start_time, 999);
        assert_eq!(parse_process_stat("no parenthesis"), None);
        assert_eq!(parse_process_stat("1 (a) S 1 2"), None);
    }

    #[test]
    fn reads_memory_values_in_bytes() {
        let meminfo = "MemTotal:       16384000 kB\nMemFree:  100 kB\n";
        assert_eq!(parse_mem_total(meminfo), Some(16_384_000 * 1024));
        assert_eq!(parse_mem_total("MemFree: 1 kB\n"), None);
        let status = "Name:\tjava\nVmPeak:\t 9 kB\nVmRSS:\t  421336 kB\n";
        assert_eq!(parse_vm_rss(status), Some(421_336 * 1024));
        assert_eq!(parse_vm_rss("Name:\tjava\n"), None);
    }

    #[test]
    fn reads_cgroup_limits() {
        assert_eq!(parse_cgroup_limit("2147483648\n"), Some(2_147_483_648));
        assert_eq!(parse_cgroup_limit("max\n"), None);
        assert_eq!(parse_cgroup_limit("0"), None);
        assert_eq!(parse_cgroup_limit(""), None);
    }

    #[test]
    fn computes_cpu_as_a_share_of_the_host() {
        let first = CpuSample {
            process_ticks: 1000,
            total_ticks: 10_000,
        };
        let second = CpuSample {
            process_ticks: 1100,
            total_ticks: 10_400,
        };
        let percent = cpu_percent(first, second).unwrap();
        assert!((percent - 25.0).abs() < 1e-9);
        assert_eq!(cpu_percent(second, second), None);
        assert_eq!(cpu_percent(second, first), None);

        let burst = CpuSample {
            process_ticks: 5000,
            total_ticks: 10_100,
        };
        assert_eq!(cpu_percent(first, burst), Some(100.0));
    }

    #[test]
    fn spaces_out_storage_walks() {
        let mut state = MetricsState::default();
        assert!(state.begin_storage_walk());
        assert!(!state.begin_storage_walk());
        state.finish_storage_walk(Some(10), Duration::from_millis(5));
        assert_eq!(state.storage_bytes(), Some(10));
        assert!(!state.begin_storage_walk());

        state.finish_storage_walk(None, Duration::from_millis(5));
        assert_eq!(state.storage_bytes(), Some(10));
    }
}
