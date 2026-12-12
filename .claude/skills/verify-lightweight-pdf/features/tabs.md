# Open documents and switch tabs

## Sub-features

- Open multiple command-line file paths in one viewer window.
- Open a PDF with the picker.
- Select a tab by number or cycle between tabs.
- Close a tab or move it into another window.

## How to get to it (user POV)

Launch `lightweight-pdf-viewer file1.pdf file2.pdf`, or use Ctrl+O and select a file in the desktop picker. Select a tab in the top strip or press Ctrl+1 or Ctrl+2. Ctrl+Tab cycles forward and Ctrl+Shift+Tab cycles backward. Ctrl+W closes the active tab. Drag a tab out of the strip to create a window, or onto another window's strip to move it there.

## Driving it with X11

From the repository root, run the helper command under Launch in `SKILL.md`. Pass `--binary <path>` if the executable is outside the default Cargo target directory. The driver captures the starting page, the other tab after Ctrl+number, and the original tab after switching back. Each selection must show the expected fixture swatch in the window.

To cover the picker, launch empty, press Ctrl+O, select a scratch PDF, and verify it appears in the tab strip and renders. For tab dragging, capture the strips in both windows before and after dragging and verify the PDF renders in the destination.

## Gotchas

The automated scenario uses command-line file opening. Picker verification needs a working desktop portal or its dialog fallback inside the test session. Wait until each page is rendered, since the tab can become active before its tiles finish drawing.
