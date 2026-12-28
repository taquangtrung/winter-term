# Bundled icon artwork

We draw Winter's icons ourselves. They are not under Winter's MIT license, and commercial use is not allowed. `build.rs` packs them into the binary.

## License

Copyright (c) 2026 Trung Ta. The icons in the sets below, except the logos, are licensed under [CC BY-NC 4.0](LICENSE): share and adapt them with credit, but not for commercial purposes. For commercial use, ask the author first.

## The sets

| Set | Holds |
|---|---|
| `apps/` | Logos of the coding agents a terminal runs |
| `file/` | File and folder types |
| `git/` | Working-tree states, colored by state |
| `gutter/` | Gutter marks, colored by meaning |
| `symbols/` | One-color symbols of the bars, panels, pickers, and notices |
| `tabs/` | The tabs of Winter's pages and tools, in color |

## Logos

The logos in `apps/` and `file/` belong to their owners and are covered by neither license. [`BRANDS.md`](BRANDS.md) names the owner and source of each.

One icon in `apps/` is our own: `summer.svg`, a smiling sun in black sunglasses, which marks the Summer agent.

## Adding an icon

Put its SVG in its set's folder. For a file or folder type, also add its names to the tables in `src/icons/map.rs`, in sorted order; a folder needs a second SVG ending in `-open`. Add a logo's owner and source to [`BRANDS.md`](BRANDS.md).
