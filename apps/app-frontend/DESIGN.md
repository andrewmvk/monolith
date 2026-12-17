# Design System: monolith

monolith is a calm, dense launcher shaped like its logo: a mint-capped dark-teal slab. Structure comes from tonal steps and spacing, not from boxes inside boxes. Dark and light themes only.

Tokens live in `packages/assets/styles/variables.scss`; Tailwind names in `packages/tooling-config/tailwind/tailwind-preset.ts`.

## Color

Primary is mint `#17C086` (`oklch(71.6% 0.152 162.3)`, `mint-500`): action and interaction (solid buttons, selection, focus ring, toggle-on, progress). Secondary is dark teal `#0D3840` (`oklch(31.6% 0.048 212.6)`, `teal-900`): structure and calm emphasis (tonal buttons, the hue source of every neutral, ink on mint).

| Ramp   | 50                 | 100                | 200                | 300                | 400                | 500                    | 600                | 700                | 800                | 900                    | 950              |
| ------ | ------------------ | ------------------ | ------------------ | ------------------ | ------------------ | ---------------------- | ------------------ | ------------------ | ------------------ | ---------------------- | ---------------- |
| `mint` | `97.5% .018 162.3` | `95.5% .034 162.3` | `91.5% .064 162.3` | `86.5% .099 162.3` | `80.5% .134 162.3` | **`71.6% .152 162.3`** | `62.5% .135 162.3` | `53% .116 162.3`   | `44% .095 162.3`   | `36% .073 162.3`       | `27% .052 162.3` |
| `teal` | `97.5% .005 212.6` | `94.5% .009 212.6` | `89.5% .014 212.6` | `82% .024 212.6`   | `72% .034 212.6`   | `62% .042 212.6`       | `52% .048 212.6`   | `44.5% .048 212.6` | `38.5% .048 212.6` | **`31.6% .048 212.6`** | `22% .039 212.6` |

Semantic ramps (`red`, `orange`, `green`, `blue`, `purple`) share one lightness ladder and are defined in OKLCH. Success green is yellower (hue 142) than the brand mint on purpose.

Neutrals are teal-tinted at hue 213 and chroma 0.004 to 0.018 (shared DNA with the secondary). Surfaces: `surface-1` page, `2` raised content, `3` bands, inputs and popovers, `4` controls and hairlines, `5` strong strokes. `surface-shell` is the title bar, rail and sidebar ground; `surface-control` is the field and neutral-button fill and flips per theme.

Brand roles: `bg-brand` (mint fill, both themes), `text-brand-ink` (ink on mint), `text-brand-strong` (mint as text, darkens in light), `bg-brand-soft` with `text-brand-soft-ink` (selected and tonal), `bg-brand-secondary` and its soft variant (teal).

## Typography

Rubik (`font-display`) for the wordmark, titles and headings; Geist (`font-sans`) for text; Geist Mono (`font-mono`) for console, logs, paths, ids and versions. Fonts are vendored in `packages/assets/fonts`. Weights: 400 text, 500 controls and labels, 600 headings and emphasis; `font-bold` and `font-extrabold` alias to 600.

The wordmark is the mark plus "monolith" in Rubik 600 with a soft top-down gradient from mint to the neutral foreground (`--wordmark-gradient`).

## Shape and space

Concentric radii: `rounded` 4 (badges, checkboxes), `rounded-md` 6, `rounded-lg` 8 (controls), `rounded-xl` 12 (cards, popovers), `rounded-2xl` 16 (modals, content frame). A child uses its parent's radius minus the padding, floored at 4. 4px spacing grid; card padding 16, gaps 16 between cards and 24 between sections; control heights 28, 32, 36, 40, 48.

## Components

- Buttons: primary (mint fill, teal ink), secondary (`color="teal"`), neutral (tonal), tonal (`colored-text`), outlined, quiet. No rings, gradients or stacked shadows.
- Fields: `rounded-lg`, `surface-control` fill, 2px mint focus ring, red tint when invalid.
- Cards: `rounded-xl bg-surface-2 p-4`, no border. Floating layers (menus, popovers, toasts, modals) carry `--shadow-floating` and at most one hairline.
- Selected states (tabs, chips, nav rail, list rows): `bg-brand-soft` with `text-brand-soft-ink`.

## Rules

1. One separation signal per container: a tonal step or a hairline, never both, never a border inside a bordered parent.
2. No card inside a card; use spacing, `divide-y` hairlines or a tonal band.
3. Opacity modifiers do not work on variable colors; use the highlight and `-bg` tokens or `color-mix(in oklab, ...)`.
4. One focus style: `focus-visible:ring-2 focus-visible:ring-brand-shadow`.
