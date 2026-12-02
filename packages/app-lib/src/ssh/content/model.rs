//! The kinds of content a server folder holds and the flags kept for them.
use crate::curseforge::ProjectKind;
use crate::state::VersionEnvironment;
use modrinth_content_management::ContentType;
use serde::{Deserialize, Serialize};

/// Appended to a file name to take the file out of use without deleting it.
const DISABLED_SUFFIX: &str = ".disabled";

/// The folder the world is stored in when `server.properties` names none.
const DEFAULT_LEVEL_NAME: &str = "world";

/// The source of content that was identified by its hash.
pub const SOURCE_MODRINTH: &str = "modrinth";

/// The source of content that was installed from, or identified on,
/// CurseForge. Its project and version ids are the prefixed ones.
pub const SOURCE_CURSEFORGE: &str = "curseforge";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContentKind {
    Mod,
    Plugin,
    Datapack,
    /// Kept on the server for the players to download. The server never
    /// loads it, like the resource packs of a Modrinth Hosting server.
    ResourcePack,
    /// Same as [`Self::ResourcePack`], for shader packs.
    Shader,
}

impl ContentKind {
    pub const ALL: [Self; 5] = [
        Self::Mod,
        Self::Plugin,
        Self::Datapack,
        Self::ResourcePack,
        Self::Shader,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mod => "mod",
            Self::Plugin => "plugin",
            Self::Datapack => "datapack",
            Self::ResourcePack => "resourcepack",
            Self::Shader => "shader",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "mod" => Some(Self::Mod),
            "plugin" => Some(Self::Plugin),
            "datapack" => Some(Self::Datapack),
            "resourcepack" => Some(Self::ResourcePack),
            "shader" => Some(Self::Shader),
            _ => None,
        }
    }

    /// The kind of content of a CurseForge project, or `None` for a modpack.
    pub fn from_project_kind(kind: ProjectKind) -> Option<Self> {
        match kind {
            ProjectKind::Mod => Some(Self::Mod),
            ProjectKind::Plugin => Some(Self::Plugin),
            ProjectKind::DataPack => Some(Self::Datapack),
            ProjectKind::ResourcePack => Some(Self::ResourcePack),
            ProjectKind::Shader => Some(Self::Shader),
            ProjectKind::Modpack => None,
        }
    }

    /// Whether the content is only ever for the players: it is part of the
    /// pack they download and the server has no use for it.
    pub fn player_only(self) -> bool {
        matches!(self, Self::ResourcePack | Self::Shader)
    }

    /// The extension of the files of this kind, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Mod | Self::Plugin => "jar",
            Self::Datapack | Self::ResourcePack | Self::Shader => "zip",
        }
    }

    /// The folder of this kind in a modpack. Packs do not know the world's
    /// folder, so data packs sit in `datapacks`.
    pub fn pack_folder(self) -> &'static str {
        match self {
            Self::Mod => "mods",
            Self::Plugin => "plugins",
            Self::Datapack => "datapacks",
            Self::ResourcePack => "resourcepacks",
            Self::Shader => "shaderpacks",
        }
    }

    /// The folder of this kind, relative to the server's remote root.
    pub fn folder(self, level_name: &str) -> String {
        match self {
            Self::Datapack => format!("{level_name}/datapacks"),
            _ => self.pack_folder().to_owned(),
        }
    }

    /// Splits the name of a file of this kind into the name it has when
    /// active and whether it is disabled. Other files give `None`.
    pub fn split_file_name(self, name: &str) -> Option<(&str, bool)> {
        let (active, disabled) = split_disabled(name);
        let extension = format!(".{}", self.extension());
        (active.len() > extension.len()
            && active.to_ascii_lowercase().ends_with(&extension))
        .then_some((active, disabled))
    }
}

/// Where a piece of content is meant to be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    /// Active on the server, left out of the pack players download.
    Server,
    /// In the pack players download, but not active on the server.
    Client,
    Both,
}

impl Side {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::Client => "client",
            Self::Both => "both",
        }
    }

    pub fn from_db(value: &str) -> Self {
        match value {
            "server" => Self::Server,
            "client" => Self::Client,
            _ => Self::Both,
        }
    }
}

/// The flags of one piece of content.
///
/// What the user sees as "Enabled for" is `side`: the server, the players or
/// both. `enabled` switches the whole entry: when it is off the content is
/// active nowhere, on neither side, but `side` is kept so that switching it
/// on again restores where it was used. Choosing a side never changes
/// `enabled`.
///
/// The `.disabled` suffix of the file is only the way to keep the server
/// from loading the content. It is on the file of content that is switched
/// off and of content that is only for players, so the suffix alone does not
/// say which one it is; the manifest does (`client` and enabled, or off).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryState {
    pub side: Side,
    pub enabled: bool,
}

impl EntryState {
    /// The state of a file nothing is recorded about, whose name says
    /// whether the server uses it. A `.disabled` name could be content that
    /// is only for players or content that is switched off; with nothing to
    /// tell them apart it is taken as switched off (the `side` is kept, so
    /// switching it on restores it). Content that is always only for players
    /// follows its name.
    pub fn unrecorded(
        kind: ContentKind,
        side: Side,
        file_active: bool,
    ) -> Self {
        Self {
            side,
            enabled: file_active,
        }
        .for_kind(kind)
    }

    pub fn server_enabled(self) -> bool {
        self.enabled && self.side != Side::Client
    }

    pub fn player_enabled(self) -> bool {
        self.enabled && self.side != Side::Server
    }

    /// The state that has the content active on the given sides. Turning
    /// both off keeps `previous`.
    pub fn from_sides(server: bool, player: bool, previous: Side) -> Self {
        match (server, player) {
            (true, true) => Self {
                side: Side::Both,
                enabled: true,
            },
            (true, false) => Self {
                side: Side::Server,
                enabled: true,
            },
            (false, true) => Self {
                side: Side::Client,
                enabled: true,
            },
            (false, false) => Self {
                side: previous,
                enabled: false,
            },
        }
    }

    /// The state after the server's file turned out to be active or not,
    /// which is what the file system says and so wins over the stored flags.
    pub fn with_file(self, file_active: bool) -> Self {
        if self.server_enabled() == file_active {
            self
        } else {
            Self::from_sides(file_active, self.player_enabled(), self.side)
        }
    }

    /// Whether the file of content of `kind` has its active name. The
    /// server decides for most content; content that is only for players
    /// is switched on and off with its file, so that other computers see
    /// the same state.
    pub fn file_active(self, kind: ContentKind) -> bool {
        if kind.player_only() {
            self.enabled
        } else {
            self.server_enabled()
        }
    }

    /// [`Self::with_file`] for content of `kind`.
    pub fn with_file_of(self, kind: ContentKind, file_active: bool) -> Self {
        if kind.player_only() {
            Self::for_players(file_active)
        } else {
            self.with_file(file_active)
        }
    }

    /// The state of content that is only for players, switched on or off.
    pub fn for_players(enabled: bool) -> Self {
        Self {
            side: Side::Client,
            enabled,
        }
    }

    /// Keeps content that is only for players on the players' side, which
    /// is the only side it can have.
    pub fn for_kind(self, kind: ContentKind) -> Self {
        if kind.player_only() {
            Self::for_players(self.enabled)
        } else {
            self
        }
    }
}

impl From<ContentKind> for ContentType {
    fn from(kind: ContentKind) -> Self {
        match kind {
            ContentKind::Mod => Self::Mod,
            ContentKind::Plugin => Self::Plugin,
            ContentKind::Datapack => Self::DataPack,
            ContentKind::ResourcePack => Self::ResourcePack,
            ContentKind::Shader => Self::Shader,
        }
    }
}

impl From<ContentKind> for ProjectKind {
    fn from(kind: ContentKind) -> Self {
        match kind {
            ContentKind::Mod => Self::Mod,
            ContentKind::Plugin => Self::Plugin,
            ContentKind::Datapack => Self::DataPack,
            ContentKind::ResourcePack => Self::ResourcePack,
            ContentKind::Shader => Self::Shader,
        }
    }
}

/// The side new content gets when nothing else is known: plugins and data
/// packs belong to the server, resource packs and shaders to the players,
/// and mods follow what their project says.
pub fn derive_side(
    kind: ContentKind,
    environment: Option<VersionEnvironment>,
) -> Side {
    if kind.player_only() {
        return Side::Client;
    }
    if kind != ContentKind::Mod {
        return Side::Server;
    }
    match environment {
        Some(
            VersionEnvironment::ServerOnly
            | VersionEnvironment::DedicatedServerOnly,
        ) => Side::Server,
        Some(
            VersionEnvironment::ClientOnly
            | VersionEnvironment::SingleplayerOnly,
        ) => Side::Client,
        _ => Side::Both,
    }
}

fn split_disabled(name: &str) -> (&str, bool) {
    match name.strip_suffix(DISABLED_SUFFIX) {
        Some(active) if !active.is_empty() => (active, true),
        _ => (name, false),
    }
}

/// The path of the file of content whose path when active is `active_path`.
pub fn actual_path(active_path: &str, disabled: bool) -> String {
    if disabled {
        format!("{active_path}{DISABLED_SUFFIX}")
    } else {
        active_path.to_owned()
    }
}

/// The last segment of a `/` separated path.
pub fn file_name(path: &str) -> &str {
    path.rsplit_once('/').map_or(path, |(_, name)| name)
}

/// The folder name the world uses, or [`DEFAULT_LEVEL_NAME`] when the
/// configured one cannot be a single folder inside the server.
pub fn safe_level_name(configured: Option<&str>) -> String {
    match configured.map(str::trim) {
        Some(name)
            if !name.is_empty()
                && name != "."
                && name != ".."
                && !name.contains(['/', '\\', '\0']) =>
        {
            name.to_owned()
        }
        _ => DEFAULT_LEVEL_NAME.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIDES: [Side; 3] = [Side::Server, Side::Client, Side::Both];

    #[test]
    fn side_maps_to_the_server_and_player_toggles() {
        let state = |side, enabled| EntryState { side, enabled };
        assert!(state(Side::Both, true).server_enabled());
        assert!(state(Side::Both, true).player_enabled());
        assert!(state(Side::Server, true).server_enabled());
        assert!(!state(Side::Server, true).player_enabled());
        assert!(!state(Side::Client, true).server_enabled());
        assert!(state(Side::Client, true).player_enabled());
        assert!(!state(Side::Both, false).server_enabled());
        assert!(!state(Side::Both, false).player_enabled());
    }

    #[test]
    fn from_sides_round_trips_and_keeps_the_side_when_everything_is_off() {
        for server in [false, true] {
            for player in [false, true] {
                for previous in SIDES {
                    let state =
                        EntryState::from_sides(server, player, previous);
                    assert_eq!(state.server_enabled(), server);
                    assert_eq!(state.player_enabled(), player);
                    if !server && !player {
                        assert_eq!(state.side, previous);
                    }
                }
            }
        }
    }

    #[test]
    fn the_file_decides_whether_the_server_uses_the_content() {
        for side in SIDES {
            for enabled in [false, true] {
                let state = EntryState { side, enabled };
                for file_active in [false, true] {
                    let adjusted = state.with_file(file_active);
                    assert_eq!(adjusted.server_enabled(), file_active);
                    assert_eq!(
                        adjusted.player_enabled(),
                        state.player_enabled()
                    );
                }
            }
        }
    }

    #[test]
    fn a_matching_file_changes_nothing() {
        let state = EntryState {
            side: Side::Client,
            enabled: true,
        };
        assert_eq!(state.with_file(false), state);
        let off = EntryState {
            side: Side::Both,
            enabled: false,
        };
        assert_eq!(off.with_file(false), off);
    }

    #[test]
    fn plugins_and_data_packs_belong_to_the_server() {
        for kind in [ContentKind::Plugin, ContentKind::Datapack] {
            assert_eq!(
                derive_side(kind, Some(VersionEnvironment::ClientOnly)),
                Side::Server
            );
        }
    }

    #[test]
    fn resource_packs_and_shaders_belong_to_the_players() {
        for kind in [ContentKind::ResourcePack, ContentKind::Shader] {
            assert!(kind.player_only());
            assert_eq!(derive_side(kind, None), Side::Client);
            assert_eq!(
                derive_side(kind, Some(VersionEnvironment::ClientAndServer)),
                Side::Client
            );
        }
        for kind in
            [ContentKind::Mod, ContentKind::Plugin, ContentKind::Datapack]
        {
            assert!(!kind.player_only());
        }
    }

    #[test]
    fn content_for_players_follows_its_file_and_is_never_for_the_server() {
        let kind = ContentKind::ResourcePack;
        for side in SIDES {
            for enabled in [false, true] {
                let state = EntryState { side, enabled };
                for file_active in [false, true] {
                    let adjusted = state.with_file_of(kind, file_active);
                    assert_eq!(adjusted.side, Side::Client);
                    assert!(!adjusted.server_enabled());
                    assert_eq!(adjusted.player_enabled(), file_active);
                    assert_eq!(adjusted.file_active(kind), file_active);
                }
                assert_eq!(state.for_kind(kind).side, Side::Client);
                assert_eq!(state.for_kind(kind).enabled, enabled);
            }
        }
    }

    #[test]
    fn other_content_is_active_when_the_server_uses_it() {
        let state = EntryState {
            side: Side::Client,
            enabled: true,
        };
        assert!(!state.file_active(ContentKind::Mod));
        assert_eq!(state.with_file_of(ContentKind::Mod, true).side, Side::Both);
        assert_eq!(state.for_kind(ContentKind::Mod), state);
    }

    #[test]
    fn mods_follow_their_environment() {
        let mod_side = |environment| derive_side(ContentKind::Mod, environment);
        assert_eq!(mod_side(None), Side::Both);
        assert_eq!(
            mod_side(Some(VersionEnvironment::ClientAndServer)),
            Side::Both
        );
        assert_eq!(
            mod_side(Some(VersionEnvironment::DedicatedServerOnly)),
            Side::Server
        );
        assert_eq!(
            mod_side(Some(VersionEnvironment::ServerOnly)),
            Side::Server
        );
        assert_eq!(
            mod_side(Some(VersionEnvironment::ClientOnly)),
            Side::Client
        );
        assert_eq!(
            mod_side(Some(VersionEnvironment::ClientOnlyServerOptional)),
            Side::Both
        );
        assert_eq!(mod_side(Some(VersionEnvironment::Unknown)), Side::Both);
    }

    #[test]
    fn choosing_a_side_never_switches_the_content_off() {
        let chosen = [(true, false), (false, true), (true, true)];
        for start in SIDES {
            let mut previous = start;
            for (server, player) in chosen.into_iter().cycle().take(9) {
                let state = EntryState::from_sides(server, player, previous);
                assert!(state.enabled);
                assert_eq!(state.server_enabled(), server);
                assert_eq!(state.player_enabled(), player);
                assert_eq!(state.file_active(ContentKind::Mod), server);
                previous = state.side;
            }
        }
    }

    #[test]
    fn player_content_is_enabled_although_its_file_is_stopped() {
        let player = EntryState {
            side: Side::Client,
            enabled: true,
        };
        assert!(!player.file_active(ContentKind::Mod));
        assert!(player.enabled && player.player_enabled());
        assert_eq!(player.with_file_of(ContentKind::Mod, false), player);
    }

    #[test]
    fn the_enabled_switch_alone_turns_both_sides_off_and_back_on() {
        for side in SIDES {
            let on = EntryState {
                side,
                enabled: true,
            };
            let off = EntryState {
                side,
                enabled: false,
            };
            assert!(!off.server_enabled() && !off.player_enabled());
            assert!(!off.file_active(ContentKind::Mod));
            assert_eq!(on.side, off.side);
            assert_eq!(
                EntryState {
                    enabled: true,
                    ..off
                },
                on
            );
        }
    }

    #[test]
    fn turning_both_sides_off_switches_the_content_off_and_keeps_the_side() {
        for side in SIDES {
            let off = EntryState::from_sides(false, false, side);
            assert_eq!(
                off,
                EntryState {
                    side,
                    enabled: false
                }
            );
        }
    }

    #[test]
    fn a_stopped_file_nothing_is_known_about_is_taken_as_switched_off() {
        for side in SIDES {
            let bare = EntryState::unrecorded(ContentKind::Mod, side, false);
            assert_eq!(
                bare,
                EntryState {
                    side,
                    enabled: false
                }
            );
            let active = EntryState::unrecorded(ContentKind::Mod, side, true);
            assert_eq!(
                active,
                EntryState {
                    side,
                    enabled: true
                }
            );
        }
        let pack = EntryState::unrecorded(
            ContentKind::ResourcePack,
            Side::Both,
            false,
        );
        assert_eq!(pack, EntryState::for_players(false));
    }

    #[test]
    fn a_bare_disabled_suffix_is_a_name() {
        assert_eq!(split_disabled(".disabled"), (".disabled", false));
    }

    #[test]
    fn level_names_stay_inside_the_server() {
        assert_eq!(safe_level_name(Some("My World")), "My World");
        assert_eq!(safe_level_name(Some("  ")), "world");
        assert_eq!(safe_level_name(None), "world");
        assert_eq!(safe_level_name(Some("../etc")), "world");
        assert_eq!(safe_level_name(Some("a/b")), "world");
        assert_eq!(safe_level_name(Some("..")), "world");
    }

    #[test]
    fn folders_follow_the_world() {
        assert_eq!(ContentKind::Mod.folder("w"), "mods");
        assert_eq!(ContentKind::Plugin.folder("w"), "plugins");
        assert_eq!(ContentKind::Datapack.folder("w"), "w/datapacks");
        assert_eq!(ContentKind::ResourcePack.folder("w"), "resourcepacks");
        assert_eq!(ContentKind::Shader.folder("w"), "shaderpacks");
        assert_eq!(ContentKind::Datapack.pack_folder(), "datapacks");
    }

    #[test]
    fn content_files_are_recognised_by_kind_and_extension() {
        use ContentKind::{Datapack, Mod, Plugin};
        assert_eq!(Mod.split_file_name("a.jar"), Some(("a.jar", false)));
        assert_eq!(Plugin.split_file_name("A.JAR"), Some(("A.JAR", false)));
        assert_eq!(
            Mod.split_file_name("a.jar.disabled"),
            Some(("a.jar", true))
        );
        assert_eq!(
            Datapack.split_file_name("pack.zip.disabled"),
            Some(("pack.zip", true))
        );
        assert_eq!(Mod.split_file_name("a.zip"), None);
        assert_eq!(Mod.split_file_name(".jar"), None);
        assert_eq!(Mod.split_file_name("a.jar.bak"), None);
        assert_eq!(Mod.split_file_name("a.jar.monolith-part"), None);
    }

    #[test]
    fn the_actual_path_carries_the_disabled_suffix() {
        assert_eq!(actual_path("mods/a.jar", false), "mods/a.jar");
        assert_eq!(actual_path("mods/a.jar", true), "mods/a.jar.disabled");
    }
}
