---
name: verify-lightweight-pdf
description: Verify Lightweight PDF's Linux desktop viewer in an isolated X11 session. Use after changes to document rendering, tabs, keyboard shortcuts, navigation, or startup.
---

# Verify Lightweight PDF

## Launch

From the repository root, build the desktop binary and run the tab smoke scenario.

```sh
cargo build --workspace
proof_dir="$(mktemp -d -t lightweight-pdf-proof.XXXXXX)"
.claude/skills/verify-lightweight-pdf/drive.py tabs --evidence "$proof_dir/tabs"
```

The driver requires Python 3, Poppler utilities (`pdfinfo`, `pdftoppm`), Xvfb with XTEST, X11 and XTest shared libraries, ImageMagick's `import` and `magick` (or `convert`), and a working Vulkan driver. Use Mesa's lavapipe software driver on machines without a usable GPU. If lavapipe is installed in a custom location, set `VK_DRIVER_FILES` to its ICD JSON and include its library directory in `LD_LIBRARY_PATH` for the driver invocation. The executable defaults to `target/debug/lightweight-pdf-viewer`. Pass `--binary` for a custom Cargo target directory.

The helper uses Xvfb's automatically assigned display and fresh XDG config, state, cache, data, and runtime directories. It launches the same binary and PDF arguments a user would run. The first ready state is a window titled `Lightweight PDF` showing one of two rendered fixture pages.

## Doctor

The driver checks that the launched viewer is still alive, looks for its title on the isolated X display, and checks that `/proc/<pid>/exe` resolves to the requested executable. Check the `Doctor passed` line in `actions.log`. If it never appears, read `viewer.log` and `xvfb.log` in the evidence directory. A window without a rendered page still fails the scenario.

## Drive

Read [the feature map](features/README.md) before choosing a scenario. The `tabs` scenario opens two generated PDFs through the binary's command-line file arguments, waits for the first document to render, then drives the normal Linux Ctrl+number shortcuts via XTEST. It checks for each expected PDF swatch in a fresh window capture after switching away and back. The feature map gives the user paths for extending coverage. The helper exposes X11 window discovery, key input, window capture, and a poll loop for scenarios that need those operations.

## Evidence

The directory passed with `--evidence` must not exist yet. The driver writes `actions.log`, `viewer.log`, `xvfb.log`, a screenshot before the first input, and a screenshot after each tab selection. Inspect the screenshots alongside the logged actions and measured red and blue pixel ratios. Capture the relevant persisted files on flows that save state, and check their content before cleanup. Use scratch documents for any action that can modify a PDF.

## Cleanup

The helper terminates the viewer and Xvfb using the child process handles it created, including after scenario failures. The XDG profile and generated fixtures are temporary. Evidence remains in the supplied directory. If the harness is forcibly killed, recover the viewer PID from `actions.log` and confirm the executable before terminating it.

## Helpers

Run `.claude/skills/verify-lightweight-pdf/drive.py --help` for options or use the command under Launch. Use `/dev:maintain-verification-skill` when updating these scenarios or the feature map.
