//! The `start.sh` of a server that comes with an installer: it runs the
//! installer the first time the server starts, and then the server itself.
use super::installer::Installer;
use super::source::label;
use crate::ssh::shell::quote;

const HEADER: &str = "# Written by Monolith: ";

/// What a `start.sh` for the installer of Forge, NeoForge or Quilt needs to
/// know. The header of the script holds all of it, so that a script that
/// Monolith wrote can be told from one that the owner edited, and replaced
/// when the loader changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallerScript {
    installer: Installer,
    game_version: String,
    loader_version: String,
    installer_file: String,
}

impl InstallerScript {
    /// `None` when the server that the installer makes cannot be started
    /// from a script that Monolith knows how to write, such as Forge before
    /// Minecraft 1.17.
    pub fn new(
        installer: Installer,
        game_version: &str,
        loader_version: &str,
        installer_file: &str,
    ) -> Option<Self> {
        let known = installer == Installer::Quilt
            || installer.unix_args(game_version, loader_version).is_some();
        let plain = |value: &str| {
            !value.is_empty() && !value.contains(char::is_whitespace)
        };
        (known
            && plain(game_version)
            && plain(loader_version)
            && plain(installer_file))
        .then(|| Self {
            installer,
            game_version: game_version.to_owned(),
            loader_version: loader_version.to_owned(),
            installer_file: installer_file.to_owned(),
        })
    }

    /// The script, with Unix line endings.
    pub fn text(&self) -> String {
        let intro = format!(
            "#!/bin/sh\n{HEADER}{} {} {} {}\ncd \"$(dirname \"$0\")\" || exit 1\n",
            self.installer.loader(),
            self.game_version,
            self.loader_version,
            self.installer_file,
        );
        intro + &self.body()
    }

    /// The script that was written by [`Self::text`], read back from its
    /// header. `None` when `text` is not such a script.
    pub fn parse(text: &str) -> Option<Self> {
        let header = text.lines().nth(1)?.strip_prefix(HEADER)?;
        let mut fields = header.split(' ');
        let loader = fields.next()?;
        let installer =
            [Installer::Forge, Installer::NeoForge, Installer::Quilt]
                .into_iter()
                .find(|installer| installer.loader() == loader)?;
        let script = Self::new(
            installer,
            fields.next()?,
            fields.next()?,
            fields.next()?,
        )?;
        (fields.next().is_none() && script.text() == text).then_some(script)
    }

    fn body(&self) -> String {
        let name = label(self.installer.loader());
        let announce = quote(&format!(
            "Installing {name} {}, which only happens on the first start.",
            self.loader_version
        ));
        let installer = quote(&self.installer_file);
        let done = quote(&format!(
            ".monolith/installed-{}-{}",
            self.installer.loader(),
            self.loader_version
        ));
        let lines = match self
            .installer
            .unix_args(&self.game_version, &self.loader_version)
        {
            Some(args) => vec![
                format!(
                    "if [ ! -f {done} ] || [ ! -f {} ]; then",
                    quote(&args)
                ),
                format!("  echo {announce}"),
                format!("  java -jar {installer} --installServer || exit 1"),
                format!("  mkdir -p .monolith && : > {done}"),
                "fi".to_owned(),
                "[ -f user_jvm_args.txt ] || : > user_jvm_args.txt".to_owned(),
                format!(
                    "exec java @user_jvm_args.txt {} nogui",
                    quote(&format!("@{args}"))
                ),
            ],
            None => vec![
                format!(
                    "if [ ! -f {done} ] || [ ! -f quilt-server-launch.jar ]; then"
                ),
                format!("  echo {announce}"),
                format!(
                    "  java -jar {installer} install server {} {} --download-server --install-dir=. || exit 1",
                    quote(&self.game_version),
                    quote(&self.loader_version)
                ),
                format!("  mkdir -p .monolith && : > {done}"),
                "fi".to_owned(),
                "exec java -jar quilt-server-launch.jar nogui".to_owned(),
            ],
        };
        lines.join("\n") + "\n"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn neoforge() -> InstallerScript {
        InstallerScript::new(
            Installer::NeoForge,
            "1.21.1",
            "21.1.268",
            "neoforge-21.1.268-installer.jar",
        )
        .unwrap()
    }

    #[test]
    fn neoforge_installs_on_the_first_start_and_then_runs_from_its_arguments() {
        assert_eq!(
            neoforge().text(),
            "#!/bin/sh\n\
             # Written by Monolith: neoforge 1.21.1 21.1.268 neoforge-21.1.268-installer.jar\n\
             cd \"$(dirname \"$0\")\" || exit 1\n\
             if [ ! -f '.monolith/installed-neoforge-21.1.268' ] || [ ! -f 'libraries/net/neoforged/neoforge/21.1.268/unix_args.txt' ]; then\n\
             \x20 echo 'Installing NeoForge 21.1.268, which only happens on the first start.'\n\
             \x20 java -jar 'neoforge-21.1.268-installer.jar' --installServer || exit 1\n\
             \x20 mkdir -p .monolith && : > '.monolith/installed-neoforge-21.1.268'\n\
             fi\n\
             [ -f user_jvm_args.txt ] || : > user_jvm_args.txt\n\
             exec java @user_jvm_args.txt '@libraries/net/neoforged/neoforge/21.1.268/unix_args.txt' nogui\n"
        );
    }

    #[test]
    fn forge_uses_its_own_argument_file() {
        let script = InstallerScript::new(
            Installer::Forge,
            "1.20.1",
            "47.2.0",
            "forge-1.20.1-47.2.0-installer.jar",
        )
        .unwrap();
        assert!(script.text().contains(
            "'@libraries/net/minecraftforge/forge/1.20.1-47.2.0/unix_args.txt'"
        ));
        assert!(script.text().contains("--installServer"));
    }

    #[test]
    fn quilt_installs_its_launcher_and_runs_it() {
        let script = InstallerScript::new(
            Installer::Quilt,
            "1.21.1",
            "0.26.0",
            "quilt-installer-0.9.1.jar",
        )
        .unwrap();
        let text = script.text();
        assert!(text.contains(
            "if [ ! -f '.monolith/installed-quilt-0.26.0' ] || [ ! -f quilt-server-launch.jar ]; then"
        ));
        assert!(text.contains(
            "java -jar 'quilt-installer-0.9.1.jar' install server '1.21.1' '0.26.0' --download-server --install-dir=. || exit 1"
        ));
        assert!(
            text.ends_with("exec java -jar quilt-server-launch.jar nogui\n")
        );
    }

    #[test]
    fn the_installer_runs_again_until_it_has_finished_once() {
        let text = neoforge().text();
        let guard = text.lines().find(|line| line.starts_with("if ")).unwrap();
        assert!(guard.contains("installed-neoforge-21.1.268"));
        assert!(guard.contains("unix_args.txt"));
        let install = text.find("--installServer").unwrap();
        let marker = text.find(": > '.monolith/installed-").unwrap();
        assert!(install < marker);
    }

    #[test]
    fn a_script_has_no_carriage_returns() {
        assert!(!neoforge().text().contains('\r'));
    }

    #[test]
    fn old_forge_has_no_script() {
        assert_eq!(
            InstallerScript::new(
                Installer::Forge,
                "1.16.5",
                "36.2.39",
                "forge-1.16.5-36.2.39-installer.jar",
            ),
            None
        );
    }

    #[test]
    fn a_script_is_read_back_from_its_header() {
        let script = neoforge();
        assert_eq!(
            InstallerScript::parse(&script.text()),
            Some(script.clone())
        );

        let edited = script.text().replace("nogui", "nogui --port 1");
        assert_eq!(InstallerScript::parse(&edited), None);
        assert_eq!(
            InstallerScript::parse("#!/bin/sh\nexec java -jar a.jar\n"),
            None
        );
        assert_eq!(InstallerScript::parse(""), None);
    }
}
