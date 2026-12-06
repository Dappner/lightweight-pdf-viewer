# Reopen recent files and restore a session

## Sub-features

- Recover open tabs and the active selection after a relaunch.
- Filter the recent file list and reopen a document.

## How to get to it (user POV)

Open two PDFs, select a tab, and exit normally. Launch the viewer without file arguments to restore the session. Press Ctrl+K to open the recent file list, type part of a filename, and press Enter to open the selected result.

## Driving it with X11

Launch the binary with two scratch PDFs, select the first with `("Control_L", "1")`, and capture its page. Check `$XDG_CONFIG_HOME/lightweight-pdf-viewer/config.json` for both fixture paths and the active selection. Close the window through the desktop, relaunch without arguments on the same X display and profile, and capture the first tab and its rendered page after restore. Drive `("Control_L", "k")`, type part of the other fixture's name, and press Enter. Verify that document becomes active and renders.

## Gotchas

Keep the same isolated profile across both launches and keep the PDF fixtures available through the relaunch. Leave the viewer's restore-tabs setting enabled. Ctrl+W closes a tab and changes the saved session, so exit through the window manager instead.
