# Lightweight PDF

A tabbed PDF viewer for macOS and Linux.

Open as many PDFs as you like. Tabs you aren't looking at use almost no memory or CPU.

![Lightweight PDF showing NASA's Earth at Night, with two more PDFs open in tabs](docs/screenshot.jpg)

## Why

Most PDF apps are heavy. This one does one thing: shows PDFs, quickly and cheaply.

- **Tabs.** Keep a stack of PDFs open in one window.
- **Idle tabs cost almost nothing.** When you switch away from a tab, it keeps a small compressed snapshot of what was on screen and closes the document. Switching back shows the snapshot straight away while the pages redraw.
- **Visible windows stay readable.** Every window keeps its current rendered pages, including when another app has focus.
- **Light on memory.** Tabs share a cache for rendered page images. Each open window with a document adds to the budget. The viewer keeps visible pages sharp and releases older images as you scroll.
- **Light on CPU.** Nothing redraws unless something changes. On macOS, pages are drawn with the same built-in PDF engine that Preview uses. On Linux, Poppler renders the visible page regions.
- **Made for long documents.** Follow a link, an outline entry or a search match, then press ⌘[ to go back to where you were. ⌥⌘G goes to a page by number.
- **Follows the file.** A PDF rebuilt by LaTeX or Typst, or exported again, is shown as it now is, on the page you were on.
- **Desktop integration.** Drag and drop PDFs on either platform. On macOS you can also use the native menu bar and Finder’s “Open With”.

[How the viewer works](docs/how-it-works.md) follows a page from the PDF file to the screen and explains why a grey page can use a quarter of the texture memory of a colour page.

## Install

### macOS

Install with [Homebrew](https://brew.sh) on Apple silicon or Intel:

```sh
brew install --cask dappner/tap/lightweight-pdf-viewer
```

Or [download the macOS release](https://github.com/Dappner/lightweight-pdf-viewer/releases/latest), unzip it and drag **Lightweight PDF** into Applications. Both downloads are signed with Developer ID and notarized by Apple.

To make it your default PDF app, select a PDF in Finder, open **Get Info**, choose Lightweight PDF under **Open with**, then click **Change All**.

#### Build from source

You need [Rust](https://rustup.rs) and the Xcode Command Line Tools (`xcode-select --install`).

```sh
git clone https://github.com/Dappner/lightweight-pdf-viewer.git
cd lightweight-pdf-viewer
./scripts/bundle.sh --install
```

This builds `Lightweight PDF.app` and puts it in `~/Applications`.

Or run it straight from source:

```sh
cargo run --release -- some.pdf another.pdf
```

### Linux

Install Rust 1.90 or newer, pkg-config, the Wayland client development headers, and the Poppler command-line tools (`poppler-utils` on Debian/Ubuntu or `poppler` on Arch). From the checkout, run:

```sh
cargo run --release -- first.pdf second.pdf
```

The Linux viewer opens PDFs in tabs and supports page navigation, zoom, rotation, and thumbnails. Use Ctrl+O to open another PDF, Ctrl+1 through Ctrl+9 to switch tabs, and Ctrl+B to toggle thumbnails. The file picker uses the desktop portal or Zenity. Settings are stored under `$XDG_CONFIG_HOME/lightweight-pdf-viewer/config.json`, defaulting to `~/.config/lightweight-pdf-viewer/config.json`.

Text search and selection, embedded links and outlines, saving PDF annotations, printing, and opening standalone images currently require macOS.

## Using it

Open PDFs with ⌘O, by dragging them onto the window, or from Finder. Drag the sidebar's edge to resize it.

Drag a tab onto another window's tab strip to move it there. Dropping it away from an existing strip opens a new window; a window's last tab closes its source window when moved into another one.

Jumping around a document remembers where you were: after following a link, picking an outline entry or a thumbnail, going to a page, to the first or last page, or to a search match, ⌘[ goes back and ⌘] forward again, as in a browser (a mouse's side buttons do the same). Scrolling isn't a jump. Stepping through search matches counts as one, so ⌘[ returns to where you started searching.

When a file changes on disk, its tab shows the new version within a second or two, at the same page and zoom, keeping the old pages on screen until the new ones have loaded. The app checks the file of each tab on screen once a second; background tabs catch up when you switch to them. A tab with highlights or text boxes not yet saved keeps showing the file as it was until you save or revert them.

The app reopens the windows and tabs you had open last time, including whether each window's sidebar was open or collapsed. Settings live in `~/Library/Application Support/Lightweight PDF/config.json`; set `"restore_tabs": false` there to start empty instead.

Choose **Memory** in Settings or set `"memory"` to `"low"`, `"balanced"` or
`"fast"` in the config file. Cache changes in Settings apply immediately. Restart to
change the number of render workers and the allocator settings.

| Preset | Page image budget per Mac window | Previous zoom levels | Other behaviour |
| --- | ---: | ---: | --- |
| Low | 16 MiB | 0 | Releases old tiles as soon as the new zoom is sharp. |
| Balanced (default) | 48 MiB | 1 | Keeps nearby pages and briefly retains the last tab. |
| Fast | 128 MiB | 2 | Keeps more parsed pages and can draw three pages at once. |

**Page images** shows cached tiles and thumbnails as a percentage of the shared
budget across document windows. A small PDF can describe a whole page of text
with very few bytes. Drawing it at Retina resolution can take several MiB.
Visible tiles can exceed 100% to keep text readable. Old zoom levels stay
eligible for reuse for up to three seconds within the budget. Memory pressure
disables that reuse. See the [Mac measurements](docs/performance.md#zoom-presets-and-tile-batching).

On Linux, Low and Balanced request smaller Vulkan allocations and budget 8 MiB and 24 MiB per window for cached page images. Visible pages stay readable even when they exceed that budget. See the [Linux memory measurements](docs/performance.md#linux-pdf-viewing-memory).

Searching a document saves its text in `~/Library/Caches/Lightweight PDF/Search/`, so the next search of it, even after a relaunch, skips reading the PDF's text again. A textbook takes 2–5 MB. `"search_cache": { "max_mb": 256, "max_days": 30 }` sets how much is kept: documents not searched for `max_days` are deleted, and the least recently searched go first once the folder is over `max_mb`. `"max_mb": 0` turns it off. Edit → Clear Search Cache deletes it all.

| Shortcut | Action |
| --- | --- |
| ⌘O | Open |
| ⌘K | Open a recent file (type to filter; most-used and latest first) |
| ⌘W | Close tab |
| ⌘P | Print, with highlights and text boxes not yet saved |
| ⌘1 … ⌘9 | Go to tab (⌘9 is the last tab) |
| ⌘⇧[ / ⌘⇧] or ⌃⇧Tab / ⌃Tab | Previous / next tab |
| ⌘B | Show or hide page thumbnails |
| ⌘= / ⌘- | Zoom in / out |
| ⌘0 | Fit page width |
| ⌘F | Find text (Enter / ⇧Enter or ⌘G / ⌘⇧G for next / previous match, Esc to close) |
| Space / ⇧Space | Page down / up |
| ⌘↑ / ⌘↓ | First / last page |
| ⌥⌘G | Go to a page by number (or click the page number in the tab bar) |
| ⌘[ / ⌘] | Back / forward through the places you jumped from |

## Benchmark

A headless benchmark opens real PDFs through the app and reports speed and memory:

```sh
cargo bench --bench session -- a.pdf b.pdf
```

Set `BENCH_MEMORY=low|balanced|fast` to pick the memory setting and `BENCH_PPP=2` for Retina. It takes about 30 seconds, plus the search phase: a search in every tab, which fails if a tab you've left keeps its search's text after a few seconds (another 10–40 seconds, depending on how long the books take to read). `BENCH_FULL=1` runs each scenario more times and scrolls the whole last document (about 2.5 minutes).

Text search has its own, which searches each PDF end to end and fails if memory goes over budget or isn't given back when the search closes (a few seconds to half a minute per file):

```sh
cargo bench --bench search -- a.pdf b.pdf
```

`cargo bench --bench search_spike` measures PDFKit itself (text extraction, highlight geometry, contention with rendering), which the search design is based on.

`cargo bench --bench render_spike` measures CoreGraphics' rendering options the same way. [docs/performance.md](docs/performance.md) records what has been tried to make rendering faster and lighter, and what it measured.

## Requirements

macOS 11 or later, or a Linux desktop with Poppler and a Vulkan or OpenGL ES driver.

## Contributing

Issues and pull requests are welcome; see [CONTRIBUTING.md](CONTRIBUTING.md).

## License

MIT; see [LICENSE](LICENSE). `src/case_folding.rs` is generated from Unicode's CaseFolding.txt, under the [Unicode License v3](https://www.unicode.org/license.txt).
