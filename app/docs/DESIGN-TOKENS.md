# Design tokens

Source of truth: `src/styles/tokens.css`. Values match `../prototype/src/muster/Muster.css` (the approved prototype).

## Color (dark)

| Token | Value | Use |
| --- | --- | --- |
| `--mu-bg-0` | `#0f1214` | Window, gaps between panels, inputs |
| `--mu-bg-1` | `#161a1d` | Panel surface |
| `--mu-bg-2` | `#1d2226` | Hover, raised rows |
| `--mu-bg-3` | `#272d32` | Badges, skeletons |
| `--mu-line` | `#262c31` | Dividers |
| `--mu-line-2` | `#363e45` | Control borders |
| `--mu-text` | `#e4e9eb` | Primary text |
| `--mu-text-2` | `#b4bdc3` | Secondary text (raised for contrast in this pass) |
| `--mu-text-3` | `#97a1a9` | Meta, captions |
| `--mu-accent` | `oklch(0.78 0.11 192)` | Selection, primary action. Hue switchable: teal 192, amber 72, violet 292, lime 135, rose 12 |
| `--mu-accent-soft` | accent at 15% | Selected backgrounds |
| `--mu-ok` / `--mu-warn` / `--mu-err` / `--mu-live` | `oklch(0.76 0.13 155)` / `oklch(0.8 0.12 80)` / `oklch(0.7 0.16 25)` / `oklch(0.66 0.19 22)` | Status. Colorblind-safe mode swaps ok→blue, err/live→orange |

Light, OLED and high-contrast overrides are in `tokens.css`.

## Type

Geist (UI), Geist Mono (hostnames, times, counts, code). Scale: 10.5 / 12 / 13 (base) / 14 / 18 / 26 px. Section labels: 10.5px, 600, uppercase, 0.06em tracking.

## Shape and spacing

Radius 3 / 4 / 6 px. Density sets `--mu-row-py` (2 / 5 / 8 px), `--mu-control-h` (24 / 28 / 32 px) and `--mu-gap` (3 / 4 / 6 px). Selection = 2px accent edge (top for tabs, left for rows). Focus = 2px accent outline. Elevation only for floating surfaces (`--mu-shadow`).

## Iconography

Lucide, 15–20px, stroke default. One icon per channel type (`features/channels/channelTypes.ts`). Icon-only buttons always have a label (tooltip + accessible name).
