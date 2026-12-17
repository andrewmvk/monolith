# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

People who play modded Minecraft on their own computer and, optionally, on servers they host themselves. They launch and manage instances, browse and install content from Modrinth and CurseForge, and run self-hosted servers over SSH (files, console, content, backups). They open the app often and in short sessions to press Play, and occasionally for long sessions of setup and maintenance. Many use it next to a running game, in dim rooms, for hours.

## Product Purpose

monolith is an unofficial, personal, non-commercial fork of the Modrinth desktop app. It keeps the launcher's feature set and adds offline accounts, CurseForge as a content source, self-hosted servers over SSH, invite files, modpack history and loading skeletons. Success is a launcher that gets the player into the game or into a server in a few clicks and stays out of the way afterwards.

## Positioning

A launcher that treats self-hosted servers and offline play as first-class, works without a Modrinth or Microsoft account, and sends no telemetry.

## Operating Context

Tauri desktop app (Vue 3, Tailwind 3, `packages/ui` shared components). The shared components also feed the Modrinth website, but only the desktop app matters for this fork. Dark and light themes only.

## Capabilities and Constraints

- Mentions of the external Modrinth service ("Modrinth Hosting", Modrinth account, Modrinth projects) stay as they are. Only the app's own name changes to "monolith".
- Reuse the shared components of `packages/ui`; do not copy them.
- Fork features must work without a Modrinth or Microsoft account.
- No telemetry is added.

## Brand Commitments

- Name: "monolith", always lowercase in the wordmark.
- Logo: a mint-green capped dark-teal slab, rendered in Blender (`render-5-no-shadow.png`).
- Fonts: Rubik for the wordmark, titles and headings; Geist for text; Geist Mono for console and logs.
- Colors: dark teal `#0D3840` and green mint `#17C086`.
- Themes: dark and light only.

## Product Principles

1. Playing comes first: the path to the game is always the shortest path on screen.
2. Calm by default: structure comes from space and surface steps, not from boxes inside boxes.
3. One system: every control, card and menu shares the same weights, radii and spacing.
4. The fork stays honest about what it is: unofficial, local-first, no account required.
