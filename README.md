# Monolith

## About this fork

Monolith is an **unofficial, personal, non-commercial fork** of the [Modrinth](https://modrinth.com) desktop app. It is **not affiliated with, endorsed by or supported by Modrinth or Rinth, Inc.** It is built and shared by one person for personal use and for the players they invite, free of charge. Modrinth is the work of its authors; this fork would not exist without it, and all credit for the original app, its code and its design goes to them. The upstream project is [Modrinth/code](https://github.com/Modrinth/code).

Only the desktop app is of interest to the fork: the Tauri shell (`apps/app`), the Vue frontend (`apps/app-frontend`), the core library (`packages/app-lib`, crate `theseus`) and the shared packages the app uses (`packages/ui`, `packages/api-client`, `packages/modrinth-content-management`). The website, the backend API and the documentation site of the original monorepo are present but are not a goal of the fork.

### What is different from the original app

- **Offline account.** Play with a username only, with no Microsoft, Mojang or Modrinth login. The Modrinth onboarding checklist is removed.
- **CurseForge as a second content source.** Browse, search and install mods, modpacks, resource packs, shaders and data packs from CurseForge next to Modrinth.
- **Self-hosted servers over SSH.** Add your own Minecraft server and manage it with the same pages as Modrinth Hosting, without a Modrinth account: files, console, `server.properties`, content, backups, server software (Vanilla, Fabric, and the installers of Forge, NeoForge and Quilt) and modpack installation (Modrinth, CurseForge or a local file). The state of each file is kept on the server, so another computer sees the same state.
- **Invites and updates.** Share a server with players as an invite file. An invited player joins from the file and gets a normal game instance, then receives your updates, including chosen config files. Updates go through a small Cloudflare Worker that you deploy yourself.
- **Modpack history.** Change an installed modpack and still update it. The app keeps the original pack, lists your changes, merges new pack versions with them and undoes changes one at a time.
- **Shell mode.** Start, stop and restart a self-hosted server from the app, and open a terminal on the host.
- **Shared UI changes.** Props, slots and providers added to the built-in components of `packages/ui`, so a later rebrand reaches every screen. Keeping the website unchanged is not a requirement.
- **Zero-telemetry direction.** The fork adds no telemetry of its own. Some upstream reporting and the ads window are still present.
- **Still planned:** removing the remaining telemetry and ads, and a rebrand.

A guide for developers and agents is in [`FORK.md`](FORK.md).

### Keeping up with upstream

The fork is meant to follow newer Modrinth commits without losing its features. [`FORK.md`](FORK.md) lists where the fork touches upstream code and how to regenerate generated files.

### CurseForge (optional)

CurseForge support is switched off unless the build knows a CurseForge proxy. The API key is not in the app: it is a secret of a small Cloudflare Worker that you deploy yourself (`cloudflare/curseforge-proxy`, steps in [`FORK.md`](FORK.md)), and the app asks that worker instead of CurseForge.

1. Get your own key from CurseForge for this app. The key goes to the worker with `wrangler secret put` and nowhere else. **Never commit the key or paste it into an issue, a log or a document.**
2. Put the address of the worker in `packages/app-lib/.env` as `MONOLITH_CURSEFORGE_URL=<address>` and rebuild.

Without the address the app builds and runs normally, and the CurseForge source is disabled with an explanation. For local development only, a debug build also accepts `CURSEFORGE_API_KEY='<your key>'` in `.env` (in single quotes, the key contains `$` characters) and then talks to CurseForge directly. Release builds ignore that variable.

### Update service (optional)

Invite updates need a Cloudflare Worker that you deploy once (`cloudflare/update-worker`, steps in [`FORK.md`](FORK.md)). Put its address in `packages/app-lib/.env` as `MONOLITH_UPDATE_URL=<address>` and rebuild. Without it the app builds and runs normally, and publishing updates is switched off.

## About the original project

The sections below come from the upstream Modrinth monorepo README and still describe the repository layout.

### Modrinth monorepo

The Modrinth monorepo is the primary codebase for the Modrinth website, app, API and documentation. If you are not a developer and you have found this repository, the original app can be downloaded from the [Modrinth website](https://modrinth.com/app). Monolith is not distributed there.

## Development

This repository contains several projects. For detailed development information, refer to their guides (these are Modrinth's guides for the original projects):

| Project       | Directory       | Guide                                                     |
| ------------- | --------------- | --------------------------------------------------------- |
| Website       | `apps/frontend` | [Guide](https://docs.modrinth.com/contributing/knossos/)  |
| App           | `apps/app`      | [Guide](https://docs.modrinth.com/contributing/theseus/)  |
| API           | `apps/labrinth` | [Guide](https://docs.modrinth.com/contributing/labrinth/) |
| Documentation | `apps/docs`     | [Guide](https://docs.modrinth.com/contributing/docs/)     |

Shared libraries live in `packages/`.

### Building the app

Prerequisites: the Rust toolchain pinned in `rust-toolchain.toml`, Node.js with pnpm, a JDK (the app library builds small Java helper jars with Gradle on the first build, which is slow), and the Tauri system dependencies for your platform.

```bash
pnpm install
# create packages/app-lib/.env from one of the tracked templates next to it
# (.env.local, .env.staging, .env.prod, .env.prod-with-staging-archon); pick the one that fits
pnpm app:dev      # development build
pnpm app:build    # release build
```

Before changing anything, read [`AGENTS.md`](AGENTS.md) (and the one of the project you change). Lint and type checks for the frontend go through `pnpm prepr` (`pnpm prepr:frontend:app`, `pnpm prepr:frontend:lib`); Rust is checked with `cargo clippy -p theseus -p theseus_gui --all-targets` after `pnpm --filter @modrinth/app-frontend build`, and tested with `cargo test -p theseus --lib`.

## Contributing and support

This is a personal fork. For the original projects, see Modrinth's [contributing guidelines](https://docs.modrinth.com/contributing/getting-started/). If you fork this repository for your own purposes, review the [copying guidelines](COPYING.md).

Problems with Monolith should not be reported to Modrinth. Support for the original app is at the [Modrinth support page](https://support.modrinth.com) and its [Discord server](https://discord.modrinth.com).

## Security

If you find a vulnerability in the upstream code, follow Modrinth's [responsible disclosure guidelines](https://modrinth.com/legal/security).

## License

The app packages of this repository (`apps/app`, `apps/app-frontend`, `packages/app-lib`, `packages/ui` and others) are licensed under the **GNU General Public License, version 3 only** (GPL-3.0-only); see the `LICENSE` file in each package (for example `apps/app/LICENSE` and `packages/ui/LICENSE`) and its `COPYING.md`. All packages in this repository are licensed under their respective licenses; see the [copying guidelines](COPYING.md) for details.

Modrinth branding elements (including the wrench-in-labyrinth logo and the landing images) are the property of Rinth, Inc. (all rights reserved, 2020-2026) and are **not** licensed for use in forks; see [COPYING.md](COPYING.md). This fork's README therefore does not include Modrinth's cover images or statistics badges.
