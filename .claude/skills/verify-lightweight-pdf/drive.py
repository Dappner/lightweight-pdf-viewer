#!/usr/bin/env python3
"""Run the real Lightweight PDF viewer on a private Linux X11 desktop."""

import argparse
import ctypes as C
import os
from pathlib import Path
import select
import shutil
import subprocess
import tempfile
import time

XID = C.c_ulong
DISPLAY = C.c_void_p


def bind(library, name, result, *arguments):
    function = getattr(library, name)
    function.restype = result
    function.argtypes = arguments
    return function


class X11:
    def __init__(self, display_name):
        xlib = C.CDLL("libX11.so.6")
        xinput = C.CDLL("libXtst.so.6")
        open_display = bind(xlib, "XOpenDisplay", DISPLAY, C.c_char_p)
        self.display = open_display(display_name.encode())
        if not self.display:
            raise RuntimeError(f"Cannot open X display {display_name}")
        self.root = bind(xlib, "XDefaultRootWindow", XID, DISPLAY)(self.display)
        self.close = bind(xlib, "XCloseDisplay", C.c_int, DISPLAY)
        self.query_tree = bind(xlib, "XQueryTree", C.c_int, DISPLAY, XID,
                               C.POINTER(XID), C.POINTER(XID), C.POINTER(C.POINTER(XID)),
                               C.POINTER(C.c_uint))
        self.fetch_name = bind(xlib, "XFetchName", C.c_int, DISPLAY, XID, C.POINTER(C.c_char_p))
        self.free = bind(xlib, "XFree", C.c_int, C.c_void_p)
        self.focus = bind(xlib, "XSetInputFocus", C.c_int, DISPLAY, XID, C.c_int, XID)
        self.sync = bind(xlib, "XSync", C.c_int, DISPLAY, C.c_int)
        self.keysym = bind(xlib, "XStringToKeysym", XID, C.c_char_p)
        self.keycode = bind(xlib, "XKeysymToKeycode", C.c_ubyte, DISPLAY, XID)
        self.fake_key = bind(xinput, "XTestFakeKeyEvent", C.c_int, DISPLAY, C.c_uint, C.c_int, XID)

    def windows(self):
        root, parent, children, count = XID(), XID(), C.POINTER(XID)(), C.c_uint()
        self.query_tree(self.display, self.root, C.byref(root), C.byref(parent),
                        C.byref(children), C.byref(count))
        windows = []
        try:
            for window in children[:count.value]:
                name = C.c_char_p()
                self.fetch_name(self.display, window, C.byref(name))
                if name:
                    windows.append((window, name.value.decode(errors="replace")))
                    self.free(name)
        finally:
            if children:
                self.free(children)
        return windows

    def key(self, window, *symbols):
        self.focus(self.display, window, 2, 0)
        keycodes = [self.keycode(self.display, self.keysym(symbol.encode())) for symbol in symbols]
        if not all(keycodes):
            raise RuntimeError(f"Unmapped X11 key sequence {symbols}")
        for keycode in keycodes:
            self.fake_key(self.display, keycode, 1, 0)
        for keycode in reversed(keycodes):
            self.fake_key(self.display, keycode, 0, 0)
        self.sync(self.display, 0)


def write_pdf(path, color, title):
    # A text label and large unique swatch make a tile unmistakable at any zoom.
    stream = (f"{color} rg 30 30 540 710 re f\n"
              f"1 1 1 rg BT /F1 36 Tf 48 650 Td ({title}) Tj ET\n").encode()
    objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 770] "
        b"/Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>",
        f"<< /Length {len(stream)} >>\nstream\n".encode() + stream + b"endstream",
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ]
    pdf = bytearray(b"%PDF-1.4\n")
    offsets = []
    for number, obj in enumerate(objects, 1):
        offsets.append(len(pdf))
        pdf.extend(f"{number} 0 obj\n".encode() + obj + b"\nendobj\n")
    xref = len(pdf)
    pdf.extend(f"xref\n0 {len(objects) + 1}\n0000000000 65535 f \n".encode())
    for offset in offsets:
        pdf.extend(f"{offset:010} 00000 n \n".encode())
    pdf.extend(f"trailer\n<< /Root 1 0 R /Size {len(objects) + 1} >>\n"
               f"startxref\n{xref}\n%%EOF\n".encode())
    path.write_bytes(pdf)


def stop(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()


def wait_for(check, label, process):
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError(f"Viewer exited with status {process.returncode}. See viewer.log.")
        result = check()
        if result:
            return result
        time.sleep(0.25)
    raise RuntimeError(f"Timed out waiting for {label}")


def capture(env, window, path, image_tool):
    subprocess.run(["import", "-window", hex(window), str(path)], env=env, check=True, timeout=8)
    rgb = subprocess.check_output(
        [image_tool, str(path), "-scale", "100x100!", "-depth", "8", "rgb:-"], timeout=8
    )
    red = blue = 0
    for r, g, b in zip(rgb[::3], rgb[1::3], rgb[2::3]):
        red += r > 130 and r > g + 65 and r > b + 65
        blue += b > 130 and b > g + 65 and b > r + 65
    return {"red": red / 10000, "blue": blue / 10000}


def verify(binary, evidence, image_tool):
    actions = evidence / "actions.log"

    def record(message):
        print(message, flush=True)
        with actions.open("a") as log:
            print(message, file=log)

    with tempfile.TemporaryDirectory(prefix="verify-lightweight-pdf-") as scratch:
        profile = Path(scratch)
        for directory in ("config", "cache", "data", "state", "runtime"):
            (profile / directory).mkdir(mode=0o700)
        paths = [profile / "Red fixture.pdf", profile / "Blue fixture.pdf"]
        write_pdf(paths[0], "0.82 0.10 0.12", "RED FIXTURE")
        write_pdf(paths[1], "0.12 0.20 0.82", "BLUE FIXTURE")
        with (evidence / "xvfb.log").open("w") as xvfb_log:
            read_fd, write_fd = os.pipe()
            try:
                server = subprocess.Popen(
                    ["Xvfb", "-displayfd", str(write_fd), "-screen", "0", "1440x1000x24", "-nolisten", "tcp"],
                    pass_fds=(write_fd,), stdout=xvfb_log, stderr=subprocess.STDOUT,
                )
            except BaseException:
                os.close(read_fd)
                raise
            finally:
                os.close(write_fd)
        try:
            try:
                if not select.select([read_fd], [], [], 10)[0]:
                    raise RuntimeError("Xvfb did not report a display. See xvfb.log.")
                display_number = os.read(read_fd, 128).strip().decode()
                if not display_number.isdecimal():
                    raise RuntimeError("Xvfb exited without reporting a display. See xvfb.log.")
            finally:
                os.close(read_fd)
            env = os.environ.copy()
            env.pop("WAYLAND_DISPLAY", None)
            env.pop("XAUTHORITY", None)
            env.update(
                DISPLAY=f":{display_number}",
                XDG_CONFIG_HOME=str(profile / "config"),
                XDG_CACHE_HOME=str(profile / "cache"),
                XDG_DATA_HOME=str(profile / "data"),
                XDG_STATE_HOME=str(profile / "state"),
                XDG_RUNTIME_DIR=str(profile / "runtime"),
            )
            record(f"Launch {binary} with red and blue PDF fixtures on {env['DISPLAY']}")
            with (evidence / "viewer.log").open("w") as log:
                app = subprocess.Popen([binary, *paths], env=env, stdout=log, stderr=subprocess.STDOUT)
            try:
                x11 = X11(env["DISPLAY"])
                try:
                    window = wait_for(
                        lambda: next((wid for wid, title in x11.windows() if "Lightweight PDF" in title), None),
                        "Lightweight PDF window", app,
                    )
                    actual_binary = Path(f"/proc/{app.pid}/exe").resolve(strict=True)
                    if actual_binary != binary:
                        raise RuntimeError(f"Unexpected viewer binary {actual_binary}")
                    record(f"Doctor passed for PID {app.pid}, X11 window {window:#x}")

                    def expect(filename, color):
                        def visible():
                            ratios = capture(env, window, evidence / filename, image_tool)
                            if ratios[color] > 0.12 and ratios[{"red": "blue", "blue": "red"}[color]] < 0.10:
                                return ratios
                            return None
                        record(f"{filename} after {color} page became visible {wait_for(visible, color, app)}")

                    before = evidence / "00-before-switch.png"

                    def initial_page():
                        ratios = capture(env, window, before, image_tool)
                        return ratios if max(ratios.values()) > 0.12 else None

                    ratios = wait_for(initial_page, "initial PDF render", app)
                    initial = max(ratios, key=ratios.get)
                    other = {"red": "blue", "blue": "red"}[initial]
                    record(f"00-before-switch.png initial {initial} page {ratios}")
                    for number, color in enumerate((other, initial), 1):
                        tab_key = "1" if color == "red" else "2"
                        record(f"Press Ctrl+{tab_key} to select the {color} fixture")
                        x11.key(window, "Control_L", tab_key)
                        expect(f"0{number}-{color}.png", color)
                finally:
                    x11.close(x11.display)
            finally:
                stop(app)
        finally:
            stop(server)
    for name in ("viewer.log", "xvfb.log", "actions.log", "00-before-switch.png"):
        if not (evidence / name).is_file():
            raise RuntimeError(f"Missing evidence after cleanup: {name}")
    record("Viewer and Xvfb stopped, scratch profile removed, evidence retained")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scenario", choices=["tabs"])
    parser.add_argument("--binary", type=Path, default=Path("target/debug/lightweight-pdf-viewer"))
    parser.add_argument("--evidence", type=Path, required=True)
    args = parser.parse_args()
    image_tool = shutil.which("magick") or shutil.which("convert")
    if not shutil.which("Xvfb") or not shutil.which("import") or not image_tool:
        parser.error("Xvfb and ImageMagick (import and magick or convert) are required")
    binary = args.binary.resolve()
    if not os.access(binary, os.X_OK):
        parser.error(f"Build the viewer first or supply --binary. No executable at {binary}")
    args.evidence.mkdir(parents=True, exist_ok=False)
    verify(binary, args.evidence.resolve(), image_tool)


if __name__ == "__main__":
    main()
