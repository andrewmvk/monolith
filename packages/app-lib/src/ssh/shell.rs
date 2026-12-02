use crate::ssh::exec::{ExecLimits, ExecOutput, tail_lines};
use crate::ssh::sftp::SftpClient;
use tokio_util::sync::CancellationToken;

const FAILURE_LINES: usize = 12;
const FAILURE_CHARS: usize = 1200;

pub fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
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
