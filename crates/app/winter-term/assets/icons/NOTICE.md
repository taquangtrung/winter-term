# Bundled icon artwork

Winter ships third-party icon artwork under `apps/` and `file/`. `build.rs` packs it into the binary; nothing here is Winter's own work except where noted.

## `apps/`: third-party program logos

`antigravity.svg`, `claude.svg`, `copilot.svg`, `gemini.svg`, and `pi-code.svg` identify the coding agent running in a terminal tab or status segment. These marks and logos are the trademarks and property of their respective owners (Google, Anthropic, GitHub, and Pi), are excluded from Winter's MIT license, and are used solely for identification with no affiliation or endorsement implied. `summer.svg`, a smiling sun in black sunglasses, marks the Summer agent and is Winter's own work.

## `file/`: file and folder type icons

1481 SVG icons, and the extension, filename, and folder-name tables generated
from them into `src/icons/map.rs`.

Most of these are from [vscode-icons](https://github.com/vscode-icons/vscode-icons), Copyright The vscode-icons Contributors, under the MIT License, whose text is in [`file/LICENSE`](file/LICENSE). They keep the project's naming convention: `file_*.svg`, with a `<title>file_type_*</title>` inside. The few that vscode-icons does not have were drawn by Winter's author for an earlier VS Code icon theme in the same style.

## `git/`: working-tree status icons

8 SVG icons, drawn by Winter's author for an earlier VS Code extension, as their Inkscape editing metadata shows.

## `gutter/`: gutter marks

`marked.svg`, drawn in a listing's gutter beside an entry marked for an operation, and `edited.svg`, beside a name changed in edit mode and not saved yet. Winter's own work.

## `symbols/`: UI and code symbols

50 monochrome SVG symbols used across the status bar, headers, panels, pickers, and notices. Winter's own work.

## `tabs/`: tab icons

The icons worn by the tabs of Winter's pages and tools (Settings, Keys, the System pages, Agents, the agenda's views, and the rest), in color. Winter's own work.

## `winter-terminal.svg`

Winter's own icon, also packed as `app/winter-terminal` and drawn on every terminal tab.

## Regenerating the lookup tables

```bash
scripts/gen-icon-map.py <icon-theme.json> > crates/app/winter-term/src/icons/map.rs
```
