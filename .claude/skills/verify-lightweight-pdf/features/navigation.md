# Navigate and change the page view

## Sub-features

- Show page thumbnails and select a page.
- Jump to the first or last page.
- Zoom, fit to width, rotate, or switch page layout.

## How to get to it (user POV)

Open a PDF with distinct content on several pages. Press Ctrl+B to toggle thumbnails and click a thumbnail to visit that page. Use Space and Shift+Space to page down and up, or Ctrl+Up and Ctrl+Down to jump to the endpoints. Use Ctrl+= or Ctrl+- to zoom, Ctrl+0 to fit width, Ctrl+L or Ctrl+R to rotate, and Ctrl+Alt+1 through Ctrl+Alt+3 for single-page, two-page, and book layouts.

## Driving it with X11

Use the helper's `X11.key` to send `("Control_L", "b")` and capture the thumbnail sidebar before and after the toggle. Drive `("Control_L", "Down")` and `("Control_L", "Up")` and capture identifiable content on the last and first pages. Use `("Control_L", "r")` and confirm a fixture with a prominent top label rotates. Use `("Control_L", "Alt_L", "2")` and verify that two identifiable pages are laid out side by side.

## Gotchas

Use a multipage fixture with unique page labels and enough room to distinguish zoom and layout changes. A single-page fixture cannot verify page jumps or two-page layout.

## Returning to a recent zoom

With Balanced selected, open a vector PDF and alternate Ctrl+= and Ctrl+-
(Cmd on macOS). Let each scale become sharp before reversing. Check that
the same lines stay under the viewport centre and no tiles are missing.
Pause four seconds and repeat. Repeat with Low, where the previous scale
should be discarded immediately. The navigation tests check readiness
before and after the cache expires. For timed runs use the zoom revisit
workload in [the performance notes](../../../../docs/performance.md#returning-to-a-recent-zoom).

In Fast, warm three adjacent levels and reverse twice before three seconds
elapse. Both returns should be sharp. Switch to Balanced and confirm only
one previous level remains reusable. In Settings check that Page images
shows usage against the shared budget, including the percentage. On a Mac
with one open document window the targets are 16, 48 and 128 MiB. On Linux, check
for 8, 24 and 128 MiB even without a process footprint reading. Compare
clipped greyscale tiles and overlapping colour with the grey batch pixel test.
