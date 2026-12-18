use crate::ssh::exec::{ExecLimits, ExecOutput, tail_lines};
use crate::ssh::sftp::SftpClient;
use std::borrow::Cow;
use tokio_util::sync::CancellationToken;

const FAILURE_LINES: usize = 12;
const FAILURE_CHARS: usize = 1200;

pub fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// The bytes to write for the file at `path`. A shell script gets Unix line
/// endings, since a shell reads the `\r` of `set -e\r\n` as part of the
/// command and fails on it, which is what an editor on Windows saves.
pub fn with_script_line_endings<'a>(
    path: &str,
    contents: &'a [u8],
) -> Cow<'a, [u8]> {
    let is_script = path
        .rsplit('/')
        .next()
        .is_some_and(|name| name.to_ascii_lowercase().ends_with(".sh"));
    if !is_script || !contents.windows(2).any(|pair| pair == b"\r\n") {
        return Cow::Borrowed(contents);
    }
    let mut unix = Vec::with_capacity(contents.len());
    for (index, byte) in contents.iter().enumerate() {
        let before_newline = contents.get(index + 1) == Some(&b'\n');
        if !(*byte == b'\r' && before_newline) {
            unix.push(*byte);
        }
    }
    Cow::Owned(unix)
}

pub fn in_directory(directory: &str, script: &str) -> String {
    let body = format!("cd {} && {script}", quote(directory));
    format!("sh -c {}", quote(&body))
}

pub fn failure_detail(output: &ExecOutput) -> String {
    tail_lines(&output.text(), FAILURE_LINES, FAILURE_CHARS)
}

pub async fn run_script(
    client: &SftpClient,
    script: &str,
    limits: ExecLimits,
    cancel: &CancellationToken,
) -> crate::Result<ExecOutput> {
    client
        .exec(&in_directory(client.root(), script), limits, cancel)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_keeps_every_character_literal() {
        assert_eq!(quote("plain"), "'plain'");
        assert_eq!(quote("a b"), "'a b'");
        assert_eq!(quote("it's"), r"'it'\''s'");
        assert_eq!(
            quote("$(rm -rf ~); `x` \"y\" \\"),
            "'$(rm -rf ~); `x` \"y\" \\'"
        );
        assert_eq!(quote(""), "''");
    }

    #[test]
    fn a_shell_script_is_saved_with_unix_line_endings() {
        let windows =
            b"#!/usr/bin/env bash\r\nset -e\r\nexec java -jar a.jar\r\n";
        let unix = b"#!/usr/bin/env bash\nset -e\nexec java -jar a.jar\n";
        for path in ["start.sh", "bin/RUN.SH", "a/b/c.sh"] {
            assert_eq!(
                &*with_script_line_endings(path, windows),
                unix,
                "{path}"
            );
        }
        assert_eq!(
            &*with_script_line_endings("start.sh", b"a\rb\r\r\nc"),
            b"a\rb\r\nc"
        );
    }

    #[test]
    fn other_files_and_clean_scripts_are_written_as_they_are() {
        let windows = b"a\r\nb\r\n";
        assert!(matches!(
            with_script_line_endings("server.properties", windows),
            Cow::Borrowed(_)
        ));
        assert!(matches!(
            with_script_line_endings("scripts/start.sh.txt", windows),
            Cow::Borrowed(_)
        ));
        assert!(matches!(
            with_script_line_endings("start.sh", b"a\nb\n"),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn a_script_runs_in_the_server_folder_through_sh() {
        assert_eq!(
            in_directory("/srv/mc", "./start.sh"),
            "sh -c 'cd '\\''/srv/mc'\\'' && ./start.sh'"
        );
    }

    #[test]
    fn a_folder_with_quotes_stays_one_argument() {
        let wrapped = in_directory("/srv/o'neil; rm x", "true");
        assert_eq!(
            wrapped,
            "sh -c 'cd '\\''/srv/o'\\''\\'\\'''\\''neil; rm x'\\'' && true'"
        );
    }
}
