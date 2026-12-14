# Monolith compared with the Modrinth App

Monolith is an unofficial, personal, non-commercial fork of the Modrinth desktop app (upstream: `Modrinth/code`). It keeps the launcher: instances, Modrinth content, skins, worlds, servers and the Play button. This page lists what it adds or changes. [`README.md`](README.md) is the short product overview and `apps/app-frontend/DESIGN.md` describes the visual identity.

Only the desktop app is part of monolith: `apps/app` (Tauri shell), `apps/app-frontend` (Vue), `packages/app-lib` (Rust core) and the shared packages they use. The website, Labrinth and the docs site of the original repository are not maintained here.

## At a glance

| Area                | Modrinth App                                 | Monolith                                                                                  |
| ------------------- | -------------------------------------------- | ----------------------------------------------------------------------------------------- |
| Accounts            | Microsoft account to play                    | Microsoft or an offline account; no Modrinth account needed for any fork feature          |
| Content sources     | Modrinth                                     | Modrinth and CurseForge                                                                   |
| Servers             | Modrinth Hosting                             | Modrinth Hosting and your own servers over SSH                                            |
| Sharing             | Shared instances on Modrinth                 | Invite files that join a player to a self-hosted server in one click                      |
| Updating a modpack  | Replaces your content                        | Shows what changed, keeps your edits and can undo the update                              |
| Switching off a mod | Switches off that file                       | Follows dependencies and asks before it switches off or removes related content           |
| Loading             | Spinners and blank boxes                     | Skeletons that have the shape of what is loading                                          |
| Telemetry           | Sentry, analytics, survey, download metadata | None; the ads window stays                                                                |
| Look                | Modrinth identity                            | Monolith identity: mark and wordmark, Rubik and Geist, mint and dark teal, dark and light |

Mentions of the Modrinth service itself (Modrinth Hosting, Modrinth accounts, Modrinth projects) are unchanged, because they describe that service and not this app.

## Accounts

- An offline account lets you launch the game without signing in to Microsoft. It is a normal entry in the account list.
- The "Getting started" checklist is gone.
- Every feature below works without a Modrinth or Microsoft account.

## CurseForge

CurseForge is a content source next to Modrinth: browse, search, install, update and switch off CurseForge mods, packs and other content, in instances and on servers. CurseForge modpacks can be installed as instances. Requests go through a small proxy that holds the API key, so the key is never inside the app. Without the proxy address in the build, CurseForge is off.

## Self-hosted servers

A server you run yourself is added by its SSH address and gets its own pages with the same layout as a Modrinth Hosting server: overview, console, files, content, properties, backups, installation and settings.

- The state of a server lives on the server. The file name says whether the server uses a file (`.disabled` switches it off). The file `.monolith/manifest.json` keeps the side flags (server, players, both), the lock flag, what each file is and the modpack link. Every computer that connects to the server sees the same state.
- Backups are zip files on your computer. A backup holds the whole server folder without `logs`, `crash-reports` and `cache`. You name it, restore it, rename it, export it and delete it.
- The loader and the Minecraft version are saved when a modpack is installed (Modrinth, CurseForge or a local file) or when you set them in the Installation tab.
- "Install on server" downloads Vanilla and Fabric jars. For Forge, NeoForge and Quilt it downloads the official installer, which you run on the host. Paper and Purpur can be chosen as the platform, but you install them. "Install from file" replaces the content with a local modpack.
- Credentials are encrypted at rest.

### Shell mode

Shell mode is on for a server while the SSH account may run commands. Monolith asks the host, and asks again when a command is refused. Without it every other server feature works as before.

- Start, stop and restart buttons, a host terminal, and a `start.sh` next to an installed jar. Monolith runs nothing else on the host.
- "Install modpack" starts from scratch: the server must be stopped, a backup is saved first, and everything is deleted except the settings, the operator, whitelist and ban lists, and `.monolith`. Updating a linked pack only replaces the content that came with it.
- A fresh install turns RCON on with a random password in `server.properties`, so the console and the stop button work without a setup step. A password that is already set is left alone.

## Invites and updates

- An invite is a player-only modpack with a `monolith-server.json` entry. Open it and Monolith creates the instance for the player. The CurseForge content it cannot link is listed for the player to get by hand.
- The Play tab of an invited instance keeps the player in sync with the server.
- An update is pending while the content revision of the server is above the one published last. Publishing with nothing changed raises the revision first, so players still see the update (for example after a config file changed).
- Updates are published through a small update service. Without its address in the build, publishing and update checks are off.

## Content dependencies

- Switching content off or removing it asks first when other content depends on it. Content that needs it is switched off or removed with it, and content that only it needed is switched off.
- Servers take the links from the `requires` of each file. Instances take them from the required dependencies of the Modrinth version of each item, so rows show the same "requires" and "required by" pills everywhere.
- On an invited instance, content that only the player runs and content the server runs do not follow each other. Content the invite locks never changes with a chain.
- "Skip non-essential warnings" turns the chain off.

## Modpack history

- The history of an instance or a server is kept on your computer. A server also keeps a copy in `.monolith` on the server, so another computer sees it.
- When a modpack update changes something both the pack and you changed (the version of a mod, where it is enabled, a setting), the update modal shows what it was, your value and the pack's, and asks which to keep. Your value is the default.
- Everything you changed that the update leaves alone is listed with what you did: you disabled or removed a mod, pinned a version, moved it to the other side, edited a file or changed a setting (with the old and new value; secrets stay hidden). Where the modpack has a version to offer (a mod or file you removed, a disabled state, side or pinned version, an edited pack file) you can keep your change or take the modpack's. Mods and files you added yourself stay and have no choice.
- The change list marks a version change as an upgrade (up arrow, green) or a downgrade (down arrow, orange).
- Before a modpack update changes a server, Monolith saves a backup named "Before modpack update <version>". If the update fails, the backup is restored.

## Loading skeletons

Every screen that fetches data shows a skeleton with the same shape as the final content: the same container, grid, paddings and block sizes. Lists and browse results show it during the first load and when the project type or page changes. A new filter or query keeps the old results until the new ones arrive.

## Identity

- Name: monolith. Logo: a mint-capped dark-teal slab, drawn in Blender.
- Fonts: Rubik for the wordmark, titles and headings; Geist for text; Geist Mono for the console, logs, paths and versions. They are bundled, so the app needs no font download.
- Colors: mint `#17C086` for actions and selection, dark teal `#0D3840` for structure, and neutrals tinted with the teal. Only the dark and light themes exist.
- Flat, tonal surfaces instead of boxes inside boxes; concentric corner radii; one focus style.

## Privacy

Monolith has no telemetry: Sentry error reporting, analytics events, the Modrinth survey and the download metadata sent to Modrinth are removed, and the telemetry setting is gone. The ads window stays, because the ads support Modrinth. Offline accounts, invite instances and other fork data are never reported. Secrets (SSH credentials, publishing keys) are encrypted at rest, and the CurseForge key lives only in the proxy.
