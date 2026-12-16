# Rendering performance

What has been tried to make rendering cheaper on Apple Silicon, what it measured, and what was kept. Read this before changing how tiles are drawn or stored: the rejected experiments are as useful as the kept ones.

Unless noted, numbers are from an M1 Pro (8 performance + 2 efficiency cores) on AC power, September 2026, rendering at Retina scale.

## Measuring

| Command | What it answers |
| --- | --- |
| `cargo bench --bench render_spike -- a.pdf …` | CoreGraphics alone: cost per page of each rendering option, and how many tiles have no colour. `RENDER_ONLY=variants\|quality\|qos\|parallel\|gray` runs one mode. |
| `BENCH_PPP=2 cargo bench --bench session -- a.pdf …` | The whole app, headless: time to sharp when opening, switching tabs, scrolling and zooming; CPU; footprint; texture memory. |

Run the session benchmark at least twice before believing a difference of a few milliseconds or megabytes: single runs vary by that much. With two or more files its search phase often fails its search-worker checks on `main`; that is an existing bug, unrelated to rendering.

## Kept

### One CoreGraphics draw per row of tiles

CoreGraphics walks a page's whole content stream on every draw, however small the clip. Drawing each 512 px tile separately therefore repeated that walk once per tile. The render thread now draws each run of adjacent wanted tiles in a row into one strip and slices it into tiles (`render_tiles` in `src/renderer.rs`).

- CPU per page: 37–72% of before (`render_spike`, four PDFs).
- Session benchmark: scrolling to sharp 57 / 130 ms → 45 / 78 ms (p50 / max), scrolling CPU 2.39 → 1.92 s, opening a document 71 → 61 ms.
- Cost: a strip is held while it is sliced, about 3 MB more peak footprint.
- Sliced tiles differ from tiles drawn alone by at most one level where images are resampled, plus a few pixels at a clip edge. The render test (`RENDER_TEST_PDF`) allows 0.01% of pixels to differ by more than one level.

### Several render threads, `fast` preset only

Each render thread takes one page's work from the shared queue and opens its own copy of the document (`Tuning::render_threads` in `src/memory.rs`). `fast` uses three; `low` and `balanced` use one.

- With two threads: scrolling to sharp p50 46 → 27–31 ms, p95 66 → 49–58 ms; two-window scrolling 52 → 31 ms; zoom 251 → 220 ms.
- Cost: up to ~13 MB more peak footprint (a second copy of CoreGraphics' per-document caches), and opening is ~5% slower because both threads open the document.
- Not on `balanced`: the default preset should not pay that memory.

### Single-channel textures for grey tiles

A tile whose every pixel is opaque with R = G = B is sent from the render thread as one byte a pixel and kept on the GPU as an R8 texture: a quarter of the memory. On Apple Silicon GPU memory is system memory. See `src/grey.rs`.

egui only uploads RGBA textures, so grey tiles are drawn with an egui-wgpu paint callback. Its shader, `src/grey.wgsl`, is egui-wgpu 0.33's `egui.wgsl` with only `sample_texture` changed to read one channel. The callback also copies egui's quad, sampler, blend state and uniforms, and draws in the whole screen's viewport rather than the rounded one egui gives callbacks. Only exact grey qualifies, so nothing draws differently:

- `grey_tiles_draw_exactly_as_rgba` draws a noise tile both ways on the real GPU (1:1, off the pixel grid, scaled up and down, clipped; gamma and sRGB targets) and requires identical bytes. Darkening the shader by 0.2% makes it fail.
- Screenshots of the app with grey tiles on and off had 0 differing pixels on four PDFs, including a page mixing text and colour figures at 272% zoom.

How many tiles are grey (`render_spike` gray mode, every page):

| Kind of PDF | Grey tiles | Texture memory vs RGBA |
| --- | --- | --- |
| Exam supplement, insurance certificate | 94–100% | 25–30% |
| 8-page text document | 88% | 35% |
| Thesis, course outline | 66–72% | 47–56% |
| Signed lease | 52% | 62% |
| Insurance policy | 27% | 80% |
| Colour slide decks | 0% | 100% |

In the session benchmark (`balanced`), texture memory when opening went 12.6 → 3.2 MB for a thesis, 25.2 → 6.3 MB for an exam supplement and 25.2 → 10.8 MB for lecture notes with figures; after a 3× zoom, 29.3 → 9.5 MB. Speed and process footprint were unchanged. The grey check costs 0.04 ms per 512 px tile.

Balanced allows 48 MiB per window while scrolling on macOS. The idle policy below can release older tiles when reading pauses.

When upgrading egui-wgpu, diff `grey.wgsl` against the new `egui.wgsl` and the callback against its `Renderer`; the GPU test fails if they drift apart.

### Compact tiles directly from the strip

Uniform tiles now use a single colour on macOS as well as Linux. For other tiles the
worker reads the strip directly, avoiding a temporary 1 MiB RGBA copy per full grey
tile. ARM64 NEON loads 16 pixels at once with LD4, checks RGB equality and opacity,
and stores the red channel. A colour or translucent pixel triggers the RGBA fallback.
Other CPUs and partial vectors use portable Rust.

On an M1 Pro, the headless session benchmark at 2× with the balanced preset gave
these medians over three runs per build. The generated 100-page PDF repeated four
letter pages with 46, 24, 4 and 45 lines of Helvetica and a large blue rectangle on
the fourth page. One baseline run overlapped compilation and was slower than the
other two, which both used 0.48 s of scrolling CPU.

- CPU for 114 scroll steps fell from 0.48 to 0.37 s, or 0.92 to 0.68 s with all text selected.
- Median time to sharp per scroll step fell from 3.6 to 2.8 ms.
- Estimated textures immediately after zoom fell from 20.8 to 2.5 MB on the
  solid-fill page. Both builds reached the 48 MB cache budget over a long scroll.
  Headless process footprint showed no consistent reduction.

### Reuse render strips during scrolling

Each worker reuses one buffer across rows, then frees it after 50 ms of idle
time. Empty render queues no longer wake sleeping workers. A completed row
reaches the UI under one lock with one repaint request. Single tiles keep
their own allocation so a small texture cannot retain a wide strip.

Compared with the compact-tile build above on the same fixture, three-run
medians for 114 scroll steps changed as follows.

- Median time to sharp fell from 2.8 to 1.5 ms. CPU fell from 0.37 to 0.25 s.
- With all text selected, CPU fell from 0.68 to 0.45 s. The benchmark waits
  for sharp tiles only, so text extraction can still be running at phase end.
- Median peak footprint across the session rose from 11.2 to 13.7 MB. After
  the background wait it was 5.6 MB, previously 5.5 MB. Wider windows or
  multiple render workers can hold more scratch memory during scrolling.

Keyboard and menu zoom and layout changes now settle after 50 ms. Pinch and
wheel zoom retain 150 ms to avoid redrawing intermediate scales. Keyboard zoom
to sharp fell from 158.1 to 56.2 ms, mostly from the shorter wait. Key presses
more than 50 ms apart can now render intermediate scales.

### Read line bounds for fully selected pages

For Select All and whole pages inside a drag, the worker caches the page string
and PDFKit's selection bounds by line. A partial selection or pointer hit test
requests the original UTF-16 character geometry. A queued request can be upgraded
in place, and a late line result cannot replace a character layer. The line path
falls back to individual characters when PDFKit returns no lines for nonblank text.

On the same M1 Pro, `cargo bench --workspace --bench text_spike -- text.pdf`
measured both methods on a generated 100-page letter document with 46 lines of
Helvetica per page (3,387 UTF-16 units on average). Each pass opened its own
documents, parsed every page, retained all results and reopened every 16 pages.
All three runs took 0.69 s for character bounds and 0.19 s for line bounds.
The text took 0.32 MB in both passes. Rectangle payload fell from 5.17 to
0.07 MB. This compares PDFKit extraction alone. The viewer keeps a bounded
cache and normally reads just the pages on screen.

Two headless session runs per build on the mixed fixture above, alternating
build order, measured 0.46–0.48 s of CPU before and 0.40 s after for 114
steps with Select All. Peak cached text layers fell from 1.33–1.36 MB to
0.09 MB. Peak process footprint in that phase was similar at 10.6–10.8 MB.

### On-demand page sizes and annotation checks

For macOS PDFs over 128 pages the worker reads eight page sizes up front. The
eighth stands in for unknown pages. The canvas and thumbnail sidebar request
exact sizes as needed, with two extra pages on either side of the canvas
prefetch range measured after pixel work. Without that lookahead the first
scroll through blank pages needed another UI frame per step. A jump replaces
the pending work. Pages never approached incur no further sizing work.

Mixed-size documents can change scrollbar proportions as new sizes arrive.
The view anchors the reading position and updates a fitted zoom if it discovers
a wider page. Short documents retain exact initial fit. Linux already has
sizes from Poppler. On macOS, an absent or empty annotation array also skips
the PDFKit page lookup for links and the geometry setup for editable overlays.

The headless session benchmark on an M1 Pro (balanced, 2×) used two synthetic
10,000-page PDFs with identical blank letter pages. One baseline run and two
final runs per file measured the following.

| Page tree | Time to first sharp view, before → after | Peak opening footprint, before → after |
| --- | --- | --- |
| All pages under the root | 3,786 → 74–96 ms | 37.4 → 7.9 MB |
| 100 groups of 100 pages | 158 → 60–64 ms | 38.0 → 8.0 MB |

The median page-down step stayed at 0.7 ms for both files. These are stress
tests of page lookup. The 100-page mixed fixture used 0.26 s of scrolling CPU
versus 0.25–0.26 s before, so there was no measurable CPU gain from skipping
annotation lookups on that document.

## Tried and rejected

| Experiment | Result |
| --- | --- |
| 256 px tiles | 1.6–3.6× the CPU per page: more draws, each walking the whole page. |
| 1024 px tiles | As cheap as row draws (36–75% of before), but a page's first tile arrives up to 2.2× later, and textures are coarser. |
| One draw per whole page | Cheapest (19–62% of before), but no tile shows until the whole page is drawn (up to 42 ms for the first tile). |
| Default, Medium or Low interpolation instead of High | At most 5% faster; Medium and Low change up to 0.8% of pixels, by as much as 109 levels. |
| Opaque context (`NoneSkipLast`) | 0–31% slower, not faster. |
| Render thread QoS (user-initiated, utility, background) | No measurable difference on AC power. |
| Two render threads on `balanced` | Kept for `fast` only; see above. |

## Open

- Native two-window presentation: the October 18 live resize capture found 1,033
  of 1,660 main-thread samples in `CAMetalLayer nextDrawable`, with the PDF worker
  idle throughout. Zooming showed the same path (871 of 1,258 main-thread samples;
  PDF worker idle in 1,234 of 1,253 samples). The native benchmark below reproduced
  the stalls and verified the presentation change.
- Thread QoS on battery power is unmeasured; see the TODO on `Renderer::spawn`.
- The snapshot's QOI encode runs on the render thread (TODO on `render_snapshot`).

## Repeated searches and tab switches

The find field waits 25 ms after typing when every page is in the worker's
text cache. Otherwise it waits 100 ms. Restoring a search or evicting a page
can leave a fully scanned document with missing text, so the worker tracks
resident pages separately. Clearing the field takes effect immediately.

A tab can reuse a compressed snapshot or a pending render when the document
ID, output dimensions and every page placement match. A superseded result
cannot replace a newer one. Once sharp tiles cover the viewport, each active
tab keeps at most 1 MiB of compressed data and releases the decoded texture.
This trades some resident memory for fewer CoreGraphics draws and QOI encodes.

In the December 12 headless session at 2× with three generated 100-page PDFs
(text, mixed and colour), median saved-text search fell from 101.3 to 26.0 ms
with zero extractions. Median time to sharp across 20 tab switches fell from
8.5 to 5.3 ms with first-frame coverage on all 20. Retained snapshots rose
from 396 to 773 KiB. Peak process footprint during switching went from 14.0
to 11.7 MB, excluding real GPU allocations. Switching CPU time varied from
0.84 s in the first optimized run to 1.13 s with the final viewport check,
against 1.17 s before. The CPU difference needs more runs to quantify.

## Idle textures and queue allocations

Low and Balanced schedule a one-time trim five seconds after the last new
texture was inserted or used. The target is half the combined active budget.
The cache protects each window's latest tiles, including the nearby prefetch
region, and outstanding visible requests. Those protections can put it over
the target. A mouse move over the same page doesn't restart the timer. The
next scroll can use the entire budget immediately. Fast keeps its full budget.

The headless session reports texture payload sizes from cache accounting.
Its renderer drops texture uploads, so these numbers don't measure physical
GPU or process memory. After scrolling, it allows prefetch to settle, pauses
for six seconds, checks the page is still sharp and times Page Up.

Two Balanced runs at 2× on the three generated 100-page PDFs above dropped
from 48.0 to 23.5 MiB and from 47.8 to 23.1 MiB. Neither pause rendered any
new tiles. Page Up was sharp in 0.2 and 0.1 ms. CPU time for 114 scroll steps
was 0.23 and 0.26 s against 0.24 s before. This workload showed no consistent
scrolling CPU improvement.

Each window reuses its request buffers. The merged request list, awaited
set, worker queue and deduplication sets also retain capacity. Visible requests
across all windows still precede thumbnails and prefetch, with the focused
window first within each category.

Search builds an ordered index of counted, resident pages on the first text
cache overflow. The farthest page from the current focus is always one of
the two endpoints. Subsequent evictions take logarithmic time in the number
of indexed pages. A new query clears eligibility until pages are counted
again. A page larger than the budget bypasses storage without displacing
other pages.

## Scrolling and macOS memory pressure

When scrolling vertically, the canvas requests extra tiles in the direction
of travel only. A reversal switches sides immediately. A jump longer than
1.5 screen heights or a changing zoom restores both margins. A render worker
rechecks each row after drawing, before it converts or copies any pixels.
Cancelled tiles release their busy flag under the same lock so a reversal
can request them immediately.

On macOS, a libdispatch memory pressure source wakes the root viewport when
the pressure level changes. Warning pauses prefetch and targets half the
active cache budget. Critical releases all unprotected textures. Both protect
visible and awaited tiles and thumbnails across windows. Normal restores the
selected preset. The tests simulate transitions and verify the native source
lifecycle without forcing the system into low memory.

## Unfocused windows

Open windows retain their rendered pages under every memory preset. Losing keyboard
focus no longer triggers app-wide tile release: a window may still be visible on
another monitor. The cache continues to protect the tiles used by each window's
latest frame and evict older pages under its budget. Inactive tabs still release
their caches after the tab-switch grace period.

Removing app-wide background sleep also removes its unsafe snapshot-to-tile handoff.
Tab-switch snapshots accept late results after switching back, preserve the previous
fallback if a replacement fails, and remain visible when sharp tiles fail to render.
Scrolling or zooming invalidates a snapshot because its geometry no longer matches.

## Native resize and zoom regression benchmark

`benches/native_windows.rs` opens two real windows with generated PDFs, alternates
paired window sizes, zooms each window, then closes. It measures root UI callback
intervals (including event-loop/presentation delays) and callback durations separately.
It also records action counts, observed window sizes and process footprint. Settings
and PDFs in the user's session are untouched. This opens and moves desktop windows:
warn the user before running it while they are working.

On macOS 27.0 / Apple Silicon, October 18 (one run per configuration):

| Configuration | Resize p95 / max UI interval | Second-window zoom max | After-zoom max |
| --- | --- | --- | --- |
| Transaction resize workaround, 2 buffers/window | 1009 / 1021 ms | 1024 ms | 1005 ms |
| Workaround disabled, 2 buffers/window | 19 / 28 ms | 15 ms | 11 ms |
| Workaround disabled, 3 buffers/window | 14 / 26 ms | 16 ms | 12 ms |

The old path completed only 11 resize steps in six seconds; the fixed path completed
157. Reports: [before](benchmarks/2026-10-18-native-windows/before.json),
[fixed](benchmarks/2026-10-18-native-windows/fixed.json),
[three buffers](benchmarks/2026-10-18-native-windows/three.json).

The enabled `macos-window-resize-jitter-fix` uses transaction-based Metal presentation,
but eframe 0.33.3 tracks only the last resized viewport. Interleaved window resizes
can replace that tracking slot without clearing the previous surface's transaction
mode. Disable this optional workaround and select the Metal backend explicitly.
Keep two buffers per window: three modestly improved resize p95 in this run but was
not needed to remove the second-long stalls. Possible tradeoff: visual jitter while
manually resizing, which the disabled workaround was intended to suppress. These
results measure this synthetic workload, not every PDF or tiling manager gesture.

Run after announcing the temporary desktop disruption:

```sh
BENCH_REPORT=/tmp/pdf-native-fixed.json cargo bench --bench native_windows
python3 scripts/check-native.py /tmp/pdf-native-fixed.json
# Reproduce the old path for comparison:
BENCH_REPORT=/tmp/pdf-native-before.json cargo bench --bench native_windows --features egui-wgpu/macos-window-resize-jitter-fix
python3 scripts/check-native.py /tmp/pdf-native-fixed.json --before /tmp/pdf-native-before.json
# Optional three-buffer comparison:
BENCH_FRAME_LATENCY=2 BENCH_REPORT=/tmp/pdf-native-three.json cargo bench --bench native_windows
```

The checker rejects insufficient activity or a UI update gap over 500 ms by default;
`--max-ui-ms` adjusts that explicit threshold. The benchmark has a 60-second watchdog
so a presentation hang terminates the temporary process instead of leaving it running.

## Dropping tabs into another window

While a tab is dragged, sample the native pointer and button state before egui handles
the frame. `egui-winit` clears its pointer on `CursorLeft` and can omit a subsequent
mouse-up outside the source window. Supply the current coordinates and a release
when necessary so the ordinary drag response and screen-coordinate drop hit test
complete. Poll only during tab drags. The headless regression covers losing the pointer
and dropping into another strip from either the main or a secondary window, including
closing the emptied source and rerouting the destination viewport.

## Linux PDF viewing memory

On an Intel Alder Lake-UP3 integrated GPU (i915, native Wayland), wgpu's Vulkan
`MemoryUsage` allocation policy saved 120 MiB of driver-resident memory for the
Low and Balanced presets. The default performance policy starts with a 128 MiB
block. The smaller policy starts with 8 MiB and grows on demand. Fast retains
the performance policy.

| Workload | Previous resident GPU memory | Smaller allocations |
| --- | ---: | ---: |
| Empty window | 176.75 MiB | 56.51 MiB |
| 25-page color and text PDF open | 184.76 MiB | 64.53 MiB |

Each value is the median of three launches of the same debug build with only
the allocation hint varied, using a fresh profile, a 461 × 490 window and the
default backend selection. Samples were taken 3.5 seconds after launch. On
i915, sum the `drm-resident-*` fields in `/proc/<pid>/fdinfo` once per unique
DRM client ID. Process RSS from `smaps_rollup` was about 88 MiB in both PDF
runs. Driver residency and process RSS have different accounting and should
be reported separately.

Linux keeps 8 MiB of cached page images per window on Low and 24 MiB on
Balanced, with visible tiles protected on all presets. Scrolling back beyond
the smaller cache can require another rasterization. Uniform tiles use one
color and the existing egui atlas. For other tiles, Poppler's packed RGB
output streams directly into the destination through 12 KiB of scratch space.

A separate X11 software-rendering test measured the full set of changes while
browsing four 90-page grayscale image PDFs on Balanced. Each run opened a
fresh profile, paged forward, zoomed six steps, scrolled, and switched tabs.
Peak combined proportional set size (PSS) for the viewer and its active
Poppler children was 224.5–226.5 MiB before and 212.4–217.8 MiB after (two
runs per build). The sampler read Linux process accounting about every 20 ms
and identified Poppler children by executable name. Shorter peaks can be missed.

## Returning to a recent zoom

In the initial experiment, Balanced and Fast left the previous zoom’s tiles in the normal eviction queue
for up to three seconds on the active canvas. They use the existing texture
budget. Low and macOS memory pressure disable this reuse. A return can bypass
the 50 ms command or 150 ms gesture delay only if every visible page has known
geometry and its target tiles are still cached. A miss takes the usual route
through CoreGraphics on macOS. No extra PDF engine or GPU pipeline is required.

```sh
BENCH_PPP=2 BENCH_REVISIT=1 cargo bench --workspace --locked --bench session -- /path/to/fixture.pdf
```

The benchmark scrolls through the document, zooms in three times, pauses
200 ms for prefetch, then alternates zoom out and in 12 times. It waits for
sharp tiles and another 80 ms between commands. On an M1 Pro, Balanced,
1000 × 1000 pt at 2×, these are the means of two runs per build. The baseline
used ebbe460 with the same benchmark added. Each pair is baseline → reuse.

| Synthetic PDF | Median to sharp (ms) | Process CPU for 24 commands (s) | Render outputs | Max textures sampled at sharp (MiB) | Textures after 5.5 s (MiB) |
| --- | ---: | ---: | ---: | ---: | ---: |
| Mixed text and fills | 62.45 → 0.55 | 0.690 → 0.105 | 1,020 → 9 | 12.5 → 26.9 | 10.7 → 10.45 |
| Colour fill | 59.30 → 0.55 | 0.520 → 0.100 | 1,020 → 9 | 13.7 → 30.4 | 11.95 → 12.05 |
| Image-only | 109.50 → 0.50 | 3.010 → 0.130 | 1,067 → 14 | 5.5 → 14.5 | 7.5 → 7.5 |

The first two PDFs have 100 letter pages. Mixed repeats the four-page pattern
described under compact tiles. Colour uses 46 lines and a blue rectangle on
every page. Image-only uses eight JPEG pages rasterized from a 46-line text
fixture at 144 dpi. The headless test measures app readiness before display.
Its CPU time includes polling while waiting. Texture sizes are cache accounting,
not process footprint. The workload favours reuse. First-time zooms and
ordinary scrolling showed no consistent benefit. On the mixed PDF, median
scroll time was 1.60 → 1.65 ms and new keyboard zooms took 57.05 → 57.40 ms.

The separate native Metal two-window benchmark resizes both windows and
zooms four steps in and out. Both builds passed the stall check twice.
Peak sampled physical footprint was 68.8 and 69.3 MiB before, 71.7 and
70.3 MiB after. Zoom UI interval p95 was 9.4–9.5 ms before and 9.6–9.8 ms
after. The longest zoom interval was 23.2 ms before and 31.1 ms after.
Whole-process CPU seconds moved in opposite directions in the two pairs
(7.33 → 8.87, then 9.63 → 9.14 in reverse launch order). The first baseline
overlapped workspace checks. There is no clear general CPU win in this
workload. The benefit measured above is specific to returning to cached scales.

## Zoom presets and tile batching

December 2026, M1 Pro. The zoom-only workload uses the first page of the
100-page mixed fixture described above at 1000 × 1000 points and 2×. After
three zoom-in commands it alternates between two levels, lets the old levels
expire, then repeats two steps down and two up. Each phase uses 24 commands.
Run with each of `low`, `balanced` and `fast`.

```sh
BENCH_MEMORY=fast BENCH_ZOOM_ONLY=1 BENCH_PPP=2 cargo bench --workspace --locked --bench session -- mixed.pdf
cargo test --workspace --locked --release --lib grey_callback_benchmark -- --ignored --nocapture
```

Two runs per preset. Times are the range of run medians to sharp in the
headless harness. Cache figures are the largest amount sampled when a zoom
became sharp in the three-level workload. Prefetch can still add tiles later.
The budget includes page images and thumbnails across the open windows.
It excludes file bytes, parsed data, window buffers and other process memory.

| Preset | Two levels (ms) | Three levels (ms) | Cache at sharp | Share of budget | After 5.5 s |
| --- | ---: | ---: | ---: | ---: | ---: |
| Low | 55.1–62.2 | 54.4–61.7 | 6.5 MiB | 41% of 16 MiB | 7.5 MiB |
| Balanced | 0.5–0.6 | 57.0–60.5 | 15.5 MiB | 32% of 48 MiB | 7.5 MiB |
| Fast | 0.1–0.4 | 0.1 | 26.6 MiB | 21% of 128 MiB | 10.5 MiB |

The same workload with Fast retaining one previous level took 53.0–53.1 ms
at three levels and used 19.5–19.6 MiB at sharp. Keeping two reduced image
outputs from 526 to 106. The first two misses after the pause still took
about 54–63 ms. Some runs overlapped compilation or tests. These measurements
show cache reuse, not display latency or a general speedup on new pages.

Consecutive grey tiles now share a paint callback. They retain their individual
textures and draw calls. A colour or solid tile flushes the batch to preserve
paint order. This changes no cache budget and is enabled for every preset.

The offscreen Metal benchmark uses a 2048 × 2048 target and 512 × 512 grey
tiles. It compares one callback per tile to one per group in ABBA order,
with 10 warmup frames and 101 timed frames per case. Across three runs,
the median of six medians for 16 tiles went from 94 to 75 µs through submission
and 1.614 to 1.595 ms through GPU completion. At 64 tiles the corresponding
times were 199 to 108 µs and 1.725 to 1.633 ms. Both paths use the same quad
construction. Readbacks matched exactly. The test excludes PDF rasterization
and window presentation.

A native Metal two-window smoke run with the combined changes on Balanced
passed the stall check. Both windows had a 9.7 ms p95 UI interval during
zoom, compared with 9.6 ms in the prior repeat. Sampled peak physical
footprint was 73.3 MiB versus 70.3 MiB. One run cannot isolate that
difference or establish an end-to-end gain.
