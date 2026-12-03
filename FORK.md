# Monolith: fork guide

Monolith is an unofficial, personal, non-commercial fork of the Modrinth desktop app (upstream: `Modrinth/code`). Only the desktop app matters: `apps/app` (Tauri shell, crate `theseus_gui`), `apps/app-frontend` (Vue), `packages/app-lib` (crate `theseus`) and the shared packages it uses (`packages/ui`, `packages/api-client`, `packages/modrinth-content-management`). The website, Labrinth and the docs site are not a goal of the fork: a change in a shared package that also affects them is fine.

This file is a jump start for developers and agents: what the fork adds, where it lives and how to work on it. The code is the source of truth for behavior. [`README.md`](README.md) is the short product overview.

## Stack

The fork is a stack of branches on top of `main`. Each branch holds one feature and builds on the branches above it in this table.

| #   | Branch                     | Adds                                                                                 | Start reading at                                                                                              |
| --- | -------------------------- | ------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------- |
| 1   | `feat/offline-account`     | Offline account, no Getting started checklist                                        | `packages/app-lib/src/api/minecraft_auth.rs`, `apps/app-frontend/src/features/minecraft-accounts/`            |
| 2   | `feat/curseforge`          | CurseForge as a content source                                                       | `packages/app-lib/src/curseforge/`, `apps/app-frontend/src/features/curseforge/`                              |
| 3   | `feat/self-hosted-server`  | Self-hosted servers over SSH: files, console, properties, content, backups, installs | `packages/app-lib/src/ssh/`, `packages/app-lib/src/api/ssh_*`, `apps/app-frontend/src/features/ssh-servers/`  |
| 4   | `feat/invites-and-updates` | Invite files, Play tab, update service, config bundle                                | `packages/app-lib/src/invite/`, `cloudflare/update-worker/`, `apps/app-frontend/src/features/server-invites/` |

## Layout

New code sits next to upstream code. Upstream files are touched only to register new modules or to add optional hooks.

```
packages/app-lib/src/        curseforge/ ssh/ invite/ modpack_history/        new modules
packages/app-lib/src/api/    ssh_*.rs  ssh_content/  server_invite.rs  curseforge_content.rs  pack_history*
packages/app-lib/src/state/  ssh_*.rs  server_invites.rs  modpack_history.rs
packages/app-lib/migrations/ one migration per feature branch
apps/app/src/api/            Tauri commands of the new modules
apps/app-frontend/src/       features/<feature>/   platform/app-lib/<module>/ (invoke wrappers)
packages/ui/                 props, slots and providers of the shared components
cloudflare/update-worker/    update service (Cloudflare Worker, no dependencies)
```

## Rules

1. Self-hosted servers have their own routes and pages. They provide the same provider contracts (`files-tab`, `console`, `content-tab`, `server-settings`, `installation-settings`) as the Modrinth Hosting pages. The Archon types in `packages/api-client` are not changed.
2. Reuse the built-in Modrinth components of `packages/ui`. Do not copy them. The fork will be rebranded and redesigned later, and targeting the shared components makes that change reach every screen.
3. Change shared components and layouts in `packages/ui` when the app needs it. Nothing has to stay backward compatible for the website.
4. Fork features work without a Modrinth or Microsoft account.
5. Secrets stay out of the repo, logs and errors. SSH credentials and publishing keys are encrypted at rest. The CurseForge key is a build-time variable.
6. Add no telemetry. Skip existing reporting for fork data (invite instances, offline accounts).
7. Never edit a migration that is already applied on a user's database after release. Before release, each feature branch keeps exactly one migration.

## Self-hosted servers

- The state of a server lives on the server. The file name says whether the server uses a file (`.disabled` switches it off). The file `.monolith/manifest.json` keeps the side flags (server, players, both), the lock flag, what each file is and the modpack link. Every computer that connects to the server sees the same state. The manifest is read again before each write, and the last write wins.
- The local database only caches what was learned about each file (hashes, project and version ids, requirements). It stores no flags and no revision numbers.
- Backups are zip files on this computer. A backup holds the whole server folder without `logs`, `crash-reports` and `cache`. The user gives it a name and can restore, rename, export and delete it.
- The loader and the Minecraft version are saved when a modpack is installed (Modrinth, CurseForge or a local file) or when the user sets them in the Installation tab. Monolith does not read them from the server files.
- "Install on server" downloads Vanilla and Fabric jars. Paper, Purpur, Forge, NeoForge and Quilt can be chosen as the platform, but the user installs them. "Install from file" replaces the content with a local modpack.

## Invites and updates

- An invite is a player-only modpack with a `monolith-server.json` entry. The CurseForge content it cannot link is listed for the players to get by hand.
- The content revision of an invite or an update is the `revision` of the manifest on the server. An update is pending while that revision is above the one published last. Publishing with nothing changed raises the manifest revision first, so players still see the update (for example after a config file changed).

## Build and check

| Task                    | Command                                                                                                     |
| ----------------------- | ----------------------------------------------------------------------------------------------------------- |
| Run the app             | `pnpm app:dev` (needs `packages/app-lib/.env`, see the README)                                              |
| Frontend lint and types | `pnpm prepr:frontend:app`, `pnpm prepr:frontend:lib`                                                        |
| Rust lint               | `cargo clippy -p theseus -p theseus_gui --all-targets` (after `pnpm --filter @modrinth/app-frontend build`) |
| Rust tests              | `cargo test -p theseus --lib`                                                                               |
| Update worker tests     | `node --test "cloudflare/update-worker/*.test.js"`                                                          |

Toolchain: Rust `1.95.0` (`rust-toolchain.toml`), `pnpm@12.11.2`.

## Generated files

Never write these by hand. Run the command.

| Files                                            | Command                                                                                                               | When                           |
| ------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------- | ------------------------------ |
| `packages/app-lib/.sqlx/*`                       | in `packages/app-lib`: set `DATABASE_URL` to a scratch SQLite file, `cargo sqlx database setup`, `cargo sqlx prepare` | A query or a migration changed |
| `Cargo.lock`                                     | cargo                                                                                                                 | A dependency changed           |
| `apps/app-frontend/src/locales/en-US/index.json` | `pnpm intl:extract` in `apps/app-frontend`                                                                            | A UI string changed            |
| `packages/ui/src/locales/en-US/index.json`       | `pnpm intl:extract` in `packages/ui`                                                                                  | A UI string changed            |
| `apps/app-frontend/src/generated/app-events/*`   | `cargo run -p theseus --features export-ts --bin export_app_events`                                                   | The app event types changed    |

The Tauri command lists in `apps/app/build.rs` and `apps/app/capabilities/plugins.json` are maintained by hand. The Tauri build writes `apps/app/gen/schemas`.

## Build variables

Both are optional, live in `packages/app-lib/.env` (gitignored) and are read by `packages/app-lib/build.rs`. Put a value that contains `$` in single quotes. Adding a variable is a user step. Touch `.env` if cargo does not notice an edit.

| Variable              | Feature        | Without it                           |
| --------------------- | -------------- | ------------------------------------ |
| `CURSEFORGE_API_KEY`  | CurseForge     | CurseForge is off                    |
| `MONOLITH_UPDATE_URL` | Update service | Publishing and update checks are off |

## Update service setup

Done once by the owner:

1. `pnpm dlx wrangler login`
2. `pnpm dlx wrangler kv namespace create UPDATES`, then set the returned id as `id` of the `UPDATES` KV namespace in `cloudflare/update-worker/wrangler.toml`.
3. Set `namespace_id` of the two `[[ratelimits]]` blocks to two different positive integers, as strings, that no other rate limit of your account uses.
4. In `cloudflare/update-worker`: `pnpm dlx wrangler deploy`.
5. Put the printed `https://...workers.dev` address in `.env` as `MONOLITH_UPDATE_URL`, then rebuild.

The worker address is public. Anyone who finds it can register ids until the daily caps of the worker are used, which blocks new publishing until the next UTC day.

## Keeping up with upstream

The merge base with `main` is `c54f243e8ae1ee1015c680b0dbc24319d3278a03`. There is no `upstream` remote: add one for `Modrinth/code` before merging. Conflicts happen in the files that register things. After a merge, regenerate the generated files above.

| Where                                                                                                        | What the fork adds                                 |
| ------------------------------------------------------------------------------------------------------------ | -------------------------------------------------- |
| `apps/app/src/main.rs`, `apps/app/src/api/mod.rs`, `apps/app/build.rs`, `apps/app/capabilities/plugins.json` | Plugin and command registration                    |
| `packages/app-lib/src/lib.rs`, `src/api/mod.rs`, `src/state/mod.rs`, `src/error.rs`                          | Module registration, new state, new error variants |
| `apps/app-frontend/src/routes.js`, `App.vue`, `locales/en-US/index.json`                                     | Routes, global components, strings                 |
| `packages/ui/src/layouts/shared/*`                                                                           | Optional hooks for the server pages                |
