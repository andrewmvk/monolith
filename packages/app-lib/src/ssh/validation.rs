//! Validation and normalization of user-supplied SSH server fields.
use crate::ErrorKind;
use crate::ssh::remote_path;
use std::net::IpAddr;

const MAX_NAME_LEN: usize = 64;
const MAX_HOST_LEN: usize = 253;
const MAX_LABEL_LEN: usize = 63;
const MAX_USERNAME_LEN: usize = 128;
pub const MAX_REMOTE_PATH_LEN: usize = 4096;
const MAX_JOIN_ADDRESS_LEN: usize = 261;
const MAX_VERSION_LEN: usize = 32;
const MAX_LOADER_LEN: usize = 32;
const MAX_MODRINTH_ID_LEN: usize = 16;

pub(crate) fn invalid(
    field: &'static str,
    reason: &'static str,
) -> crate::Error {
    ErrorKind::SshInvalidInput { field, reason }.into()
}

pub fn validate_name(name: &str) -> crate::Result<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(invalid("name", "must not be empty"));
    }
    if name.chars().count() > MAX_NAME_LEN {
        return Err(invalid("name", "is too long"));
    }
    if name.chars().any(char::is_control) {
        return Err(invalid("name", "must not contain control characters"));
    }
    Ok(name.to_string())
}

/// Accepts an IPv4/IPv6 address (optionally in brackets) or a DNS hostname.
/// Returns the host without brackets.
pub fn validate_host(host: &str) -> crate::Result<String> {
    let host = host.trim();
    let host = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(host);

    if host.is_empty() {
        return Err(invalid("host", "must not be empty"));
    }
    if host.parse::<IpAddr>().is_ok() {
        return Ok(host.to_string());
    }
    if host.len() > MAX_HOST_LEN {
        return Err(invalid("host", "is too long"));
    }

    let hostname = host.strip_suffix('.').unwrap_or(host);
    for label in hostname.split('.') {
        let valid_chars = label.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')
        });
        if label.is_empty()
            || label.len() > MAX_LABEL_LEN
            || !valid_chars
            || label.starts_with('-')
            || label.ends_with('-')
        {
            return Err(invalid(
                "host",
                "must be an IP address or a valid hostname",
            ));
        }
    }
    Ok(host.to_string())
}

pub fn validate_port(port: u16) -> crate::Result<u16> {
    if port == 0 {
        return Err(invalid("port", "must be between 1 and 65535"));
    }
    Ok(port)
}

pub fn validate_username(username: &str) -> crate::Result<String> {
    let username = username.trim();
    if username.is_empty() {
        return Err(invalid("username", "must not be empty"));
    }
    if username.chars().count() > MAX_USERNAME_LEN {
        return Err(invalid("username", "is too long"));
    }
    if username
        .chars()
        .any(|ch| ch.is_control() || ch.is_whitespace())
    {
        return Err(invalid(
            "username",
            "must not contain spaces or control characters",
        ));
    }
    Ok(username.to_string())
}

/// Normalizes a remote POSIX path: it must be absolute, empty and `.`
/// segments are dropped and `..` segments, backslashes and null bytes are
/// rejected. The result never has a trailing slash, except for the root
/// itself.
pub fn normalize_remote_path(path: &str) -> crate::Result<String> {
    let path = path.trim();
    if !path.starts_with('/') {
        return Err(invalid("remote root", "must be an absolute path"));
    }
    let segments = remote_path::segments(path).map_err(|_| {
        invalid(
            "remote root",
            "must not contain '..', backslashes or null bytes, or be too long",
        )
    })?;
    Ok(format!("/{}", segments.join("/")))
}

/// Joins a folder and a name. The folder is the root `/`, empty for the
/// server's folder itself, or a path.
pub fn join_remote_path(folder: &str, name: &str) -> String {
    match folder {
        "" => name.to_owned(),
        "/" => format!("/{name}"),
        folder => format!("{folder}/{name}"),
    }
}

fn blank_to_none(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

/// The address players type to join, such as `mc.example.com` or
/// `mc.example.com:25566`. Only its shape is checked: it is shown to the user
/// and copied, never connected to.
pub fn validate_join_address(
    address: Option<&str>,
) -> crate::Result<Option<String>> {
    let Some(address) = blank_to_none(address) else {
        return Ok(None);
    };
    if address.len() > MAX_JOIN_ADDRESS_LEN {
        return Err(invalid("join address", "is too long"));
    }
    if address
        .chars()
        .any(|ch| ch.is_control() || ch.is_whitespace() || ch == '/')
    {
        return Err(invalid(
            "join address",
            "must not contain spaces or slashes",
        ));
    }
    Ok(Some(address.to_string()))
}

fn validate_version(
    version: Option<&str>,
    field: &'static str,
) -> crate::Result<Option<String>> {
    let Some(version) = blank_to_none(version) else {
        return Ok(None);
    };
    if !is_version(version) {
        return Err(invalid(field, "is not a valid version"));
    }
    Ok(Some(version.to_string()))
}

/// Whether `version` looks like a Minecraft or loader version: short, with
/// only letters, digits and `._-+`, and not `.` or `..`, which a URL would
/// read as a step in the path.
pub(crate) fn is_version(version: &str) -> bool {
    version.len() <= MAX_VERSION_LEN
        && !version.trim_matches('.').is_empty()
        && version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"._-+".contains(&byte))
}

/// Whether `id` looks like the id of a Modrinth project or version: base62,
/// and short.
pub(crate) fn is_modrinth_id(id: &str) -> bool {
    (1..=MAX_MODRINTH_ID_LEN).contains(&id.len())
        && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

pub fn validate_game_version(
    version: Option<&str>,
) -> crate::Result<Option<String>> {
    validate_version(version, "game version")
}

pub fn validate_loader_version(
    version: Option<&str>,
) -> crate::Result<Option<String>> {
    validate_version(version, "loader version")
}

/// Loaders are stored as lowercase ids such as `fabric` or `neoforge`.
pub fn validate_loader(loader: Option<&str>) -> crate::Result<Option<String>> {
    let Some(loader) = blank_to_none(loader) else {
        return Ok(None);
    };
    let valid_chars = loader.bytes().all(|byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
    });
    if loader.len() > MAX_LOADER_LEN || !valid_chars {
        return Err(invalid("loader", "is not a valid loader"));
    }
    Ok(Some(loader.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reason(result: crate::Result<String>) -> String {
        result.unwrap_err().to_string()
    }

    #[test]
    fn accepts_hosts() {
        for host in [
            "example.com",
            "mc.example.com.",
            "my_server-1.local",
            "localhost",
            "192.168.1.20",
            "::1",
            "2001:db8::1",
        ] {
            assert_eq!(validate_host(host).unwrap(), host);
        }
        assert_eq!(validate_host("  example.com ").unwrap(), "example.com");
        assert_eq!(validate_host("[2001:db8::1]").unwrap(), "2001:db8::1");
    }

    #[test]
    fn rejects_hosts() {
        let too_long_label = format!("{}.com", "a".repeat(64));
        let too_long_host = format!("{}.com", "a.".repeat(130));
        for host in [
            "",
            "   ",
            "-bad.example.com",
            "bad-.example.com",
            "exa mple.com",
            "example..com",
            "example.com/path",
            "user@example.com",
            "example.com:22",
            "fe80::1%eth0",
            &too_long_label,
            &too_long_host,
        ] {
            assert!(validate_host(host).is_err(), "{host:?} should be invalid");
        }
    }

    #[test]
    fn validates_ports() {
        assert!(validate_port(0).is_err());
        assert_eq!(validate_port(22).unwrap(), 22);
        assert_eq!(validate_port(65535).unwrap(), 65535);
    }

    #[test]
    fn validates_usernames() {
        assert_eq!(validate_username(" minecraft ").unwrap(), "minecraft");
        assert_eq!(validate_username("user@domain").unwrap(), "user@domain");
        assert!(validate_username("").is_err());
        assert!(validate_username("two words").is_err());
        assert!(validate_username("tab\tbed").is_err());
        assert!(validate_username(&"a".repeat(MAX_USERNAME_LEN + 1)).is_err());
    }

    #[test]
    fn validates_names() {
        assert_eq!(validate_name("  My server ").unwrap(), "My server");
        assert!(validate_name("   ").is_err());
        assert!(validate_name("line\nbreak").is_err());
        assert!(validate_name(&"a".repeat(MAX_NAME_LEN + 1)).is_err());
    }

    #[test]
    fn normalizes_remote_paths() {
        assert_eq!(normalize_remote_path("/").unwrap(), "/");
        assert_eq!(normalize_remote_path("//srv//mc/").unwrap(), "/srv/mc");
        assert_eq!(normalize_remote_path("/srv/./mc").unwrap(), "/srv/mc");
        assert_eq!(
            normalize_remote_path("/C:/servers").unwrap(),
            "/C:/servers"
        );
        assert!(reason(normalize_remote_path("srv/mc")).contains("absolute"));
        assert!(normalize_remote_path("C:\\servers").is_err());
        assert!(normalize_remote_path("/srv/../etc").is_err());
        assert!(normalize_remote_path("/srv\\mc").is_err());
        assert!(normalize_remote_path("/srv/\0").is_err());
        assert!(normalize_remote_path("").is_err());
    }

    #[test]
    fn joins_remote_paths() {
        assert_eq!(
            join_remote_path("/", "server-icon.png"),
            "/server-icon.png"
        );
        assert_eq!(
            join_remote_path("/srv/mc", "server-icon.png"),
            "/srv/mc/server-icon.png"
        );
        assert_eq!(join_remote_path("", "server-icon.png"), "server-icon.png");
        assert_eq!(join_remote_path("mods", "a.jar"), "mods/a.jar");
    }

    #[test]
    fn validates_join_addresses() {
        assert_eq!(validate_join_address(None).unwrap(), None);
        assert_eq!(validate_join_address(Some("  ")).unwrap(), None);
        assert_eq!(
            validate_join_address(Some(" mc.example.com:25566 ")).unwrap(),
            Some("mc.example.com:25566".to_string())
        );
        assert!(validate_join_address(Some("mc example.com")).is_err());
        assert!(validate_join_address(Some("tcp://mc.example.com")).is_err());
        assert!(
            validate_join_address(Some(&"a".repeat(MAX_JOIN_ADDRESS_LEN + 1)))
                .is_err()
        );
    }

    #[test]
    fn validates_game_versions() {
        assert_eq!(validate_game_version(None).unwrap(), None);
        assert_eq!(
            validate_game_version(Some(" 1.21.1 ")).unwrap(),
            Some("1.21.1".to_string())
        );
        assert!(validate_game_version(Some("24w14a")).is_ok());
        assert!(validate_game_version(Some("1.21 beta")).is_err());
        assert!(validate_game_version(Some("..")).is_err());
        assert!(validate_game_version(Some(".")).is_err());
        assert!(
            validate_game_version(Some(&"1".repeat(MAX_VERSION_LEN + 1)))
                .is_err()
        );
    }

    #[test]
    fn validates_loaders() {
        assert_eq!(validate_loader(None).unwrap(), None);
        assert_eq!(
            validate_loader(Some("NeoForge")).unwrap(),
            Some("neoforge".to_string())
        );
        assert!(validate_loader(Some("not a loader")).is_err());
    }
}
