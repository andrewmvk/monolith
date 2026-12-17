//! API for interacting with Theseus
pub mod cache;
pub mod curseforge_content;
pub mod debug_info;
pub mod friends;
pub mod handler;
pub mod instance;
pub mod jre;
pub mod logs;
pub mod metadata;
pub mod minecraft_auth;
pub mod minecraft_skins;
pub mod mr_auth;
pub mod pack;
pub mod pack_history;
pub mod process;
pub mod reports;
pub mod server_address;
pub mod server_invite;
pub mod settings;
pub mod ssh_backups;
pub mod ssh_capabilities;
pub mod ssh_console;
pub mod ssh_content;
pub mod ssh_files;
pub mod ssh_install;
pub mod ssh_metrics;
pub mod ssh_process;
pub mod ssh_properties;
pub mod ssh_servers;
pub mod ssh_terminal;
pub mod tags;
pub mod upload;
pub mod users;
pub mod worlds;

pub mod data {
    pub use crate::state::{
        AccountType, AppliedContentSetPatch, CacheBehaviour, CacheValueType,
        CachedSharedInstanceSummary, ContentFile, ContentItem,
        ContentItemOwner, ContentItemProject, ContentItemVersion,
        CreateInstance, Credentials, Dependency, DirectoryInfo, EditInstance,
        Hooks, IconBackground, IconConfig, InstanceInstallCandidate,
        InstanceInstallTarget, InstanceLaunchOverridesPatch, InstanceLink,
        InstanceMetadata, InstanceSyncedOption, InstanceSyncedOptions,
        InstanceTabVisibility, JavaVersion, LinkedModpackInfo, MemorySettings,
        ModLoader, ModrinthCredentials, Organization, OwnerType,
        ProcessMetadata, Project, ProjectType, ProjectV3, SearchResult,
        SearchResults, SearchResultsV3, Settings, SharedInstanceAttachment,
        SharedInstanceRole, TeamMember, Theme, User, UserFriend, Version,
        WindowSize,
    };
    pub use ariadne::users::UserStatus;
    pub use modrinth_content_management::{
        ContentType, ResolutionPreferences, ResolveContentPlan,
        ResolveContentRequest,
    };
}

pub mod prelude {
    pub use crate::{
        State,
        data::*,
        event::CommandPayload,
        install, instance, jre, metadata, minecraft_auth, mr_auth, pack,
        process, settings,
        state::{ReleaseChannel, db_backup::app_db_backup_dir},
        util::{
            io::{IOError, canonicalize},
            network::{is_network_metered, tcp_listen_any_loopback},
        },
    };
}
