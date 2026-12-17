//! Which file of a project replaces the one that is installed.
use modrinth_content_management::{Version, VersionType};

/// The newest version that runs on `game_version` with one of `loaders`,
/// which the caller has already widened to the loaders that run the same
/// content, among those as stable as the installed one or more: a release is only
/// replaced by a release, a beta by a beta or a release.
pub(crate) fn newest_compatible<'a>(
    versions: &'a [Version],
    game_version: &str,
    loaders: &[String],
    installed_type: VersionType,
) -> Option<&'a Version> {
    versions
        .iter()
        .filter(|version| version.version_type <= installed_type)
        .filter(|version| {
            version
                .game_versions
                .iter()
                .any(|candidate| candidate == game_version)
        })
        .filter(|version| {
            loaders.is_empty()
                || version.loaders.iter().any(|loader| {
                    loaders
                        .iter()
                        .any(|wanted| wanted.eq_ignore_ascii_case(loader))
                })
        })
        .max_by_key(|version| version.date_published)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::DateTime;

    fn version(
        id: &str,
        day: i64,
        version_type: VersionType,
        game_version: &str,
        loader: &str,
    ) -> Version {
        Version {
            id: id.to_owned(),
            project_id: "cf:1".to_owned(),
            date_published: DateTime::from_timestamp(day * 86_400, 0).unwrap(),
            version_type,
            dependencies: Vec::new(),
            game_versions: vec![game_version.to_owned()],
            loaders: vec![loader.to_owned()],
        }
    }

    #[test]
    fn picks_the_newest_that_fits_the_server() {
        let versions = vec![
            version("old", 1, VersionType::Release, "1.20.1", "fabric"),
            version("new", 3, VersionType::Release, "1.20.1", "fabric"),
            version("forge", 4, VersionType::Release, "1.20.1", "forge"),
            version("other", 5, VersionType::Release, "1.21", "fabric"),
        ];
        let newest = newest_compatible(
            &versions,
            "1.20.1",
            &["fabric".to_owned()],
            VersionType::Release,
        );
        assert_eq!(newest.map(|version| version.id.as_str()), Some("new"));
    }

    #[test]
    fn a_release_is_not_replaced_by_a_beta() {
        let versions = vec![
            version("stable", 1, VersionType::Release, "1.20.1", "fabric"),
            version("beta", 2, VersionType::Beta, "1.20.1", "fabric"),
        ];
        let fabric = ["fabric".to_owned()];
        assert_eq!(
            newest_compatible(
                &versions,
                "1.20.1",
                &fabric,
                VersionType::Release
            )
            .map(|version| version.id.as_str()),
            Some("stable")
        );
        assert_eq!(
            newest_compatible(&versions, "1.20.1", &fabric, VersionType::Beta)
                .map(|version| version.id.as_str()),
            Some("beta")
        );
    }

    #[test]
    fn loaders_are_compared_by_name_and_nothing_fits_an_empty_list() {
        let versions =
            vec![version("a", 1, VersionType::Release, "1.20.1", "Spigot")];
        assert!(
            newest_compatible(
                &versions,
                "1.20.1",
                &["spigot".to_owned()],
                VersionType::Release
            )
            .is_some()
        );
        assert!(
            newest_compatible(
                &versions,
                "1.20.1",
                &["forge".to_owned()],
                VersionType::Release
            )
            .is_none()
        );
        assert!(
            newest_compatible(&versions, "1.19", &[], VersionType::Release)
                .is_none()
        );
    }
}
