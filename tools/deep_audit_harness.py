"""Headless Sway + Wayland Virtual Pointer + Animation Filmstrip/GIF harness for Markview deep UI audits."""
import json
import os
import signal
import socket
import struct
import subprocess
import time
from pathlib import Path
from PIL import Image, ImageDraw

BIN = "/working_dir/c_eadd5b5df48caaf0/target/release/markview"
DOCS = "/working_dir/c_eadd5b5df48caaf0/markview/tools/screenshots/demo/docs"
LIBRARY = [
    "Welcome to markview.md",
    "Diagrams.md",
    "Photo grid.md",
    "Tables.md",
    "Math notes.md",
    "Release notes.md",
    "Meeting notes.md",
    "Trip planning.md",
    "Reading list.md",
]


class VirtualPointer:
    """Minimal pure-Python Wayland client binding zwlr_virtual_pointer_v1."""

    BTN_LEFT = 272
    BTN_RIGHT = 273

    def __init__(self, sock_path: str, width: int = 1280, height: int = 800):
        self.w = width
        self.h = height
        self.s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.s.connect(sock_path)
        self.t0 = time.monotonic()
        self._bind_vp()

    def _ms(self) -> int:
        return int((time.monotonic() - self.t0) * 1000) & 0xFFFFFFFF

    def _send(self, obj_id: int, opcode: int, payload: bytes = b""):
        size = 8 + len(payload)
        self.s.sendall(struct.pack("<IHH", obj_id, opcode, size) + payload)

    @staticmethod
    def _wl_str(b: bytes) -> bytes:
        b = b + b"\x00"
        pad = (4 - (len(b) % 4)) % 4
        return struct.pack("<I", len(b)) + b + b"\x00" * pad

    def _bind_vp(self):
        self._send(1, 1, struct.pack("<I", 2))  # get_registry -> 2
        self._send(1, 0, struct.pack("<I", 3))  # sync -> 3
        buf = b""
        vp_mgr = None
        done = False
        while not done:
            buf += self.s.recv(4096)
            while len(buf) >= 8:
                oid, op, sz = struct.unpack_from("<IHH", buf, 0)
                if len(buf) < sz:
                    break
                body = buf[8:sz]
                buf = buf[sz:]
                if oid == 2 and op == 0:
                    name, slen = struct.unpack_from("<II", body, 0)
                    iface = body[8 : 8 + slen - 1].decode()
                    ver = struct.unpack_from("<I", body, 8 + ((slen + 3) & ~3))[0]
                    if iface == "zwlr_virtual_pointer_manager_v1":
                        vp_mgr = (name, iface, ver)
                elif oid == 3 and op == 0:
                    done = True
        if not vp_mgr:
            raise RuntimeError("zwlr_virtual_pointer_manager_v1 not advertised")
        name, iface, ver = vp_mgr
        self._send(2, 0, struct.pack("<I", name) + self._wl_str(iface.encode()) + struct.pack("<II", min(ver, 2), 4))
        self._send(4, 0, struct.pack("<II", 0, 5))  # create_virtual_pointer(seat=null, id=5)

    def move(self, x: int, y: int):
        # opcode 1: motion_absolute(time, x, y, x_extent, y_extent)
        self._send(5, 1, struct.pack("<IIIII", self._ms(), int(x), int(y), self.w, self.h))
        self._send(5, 4)  # frame

    def button(self, btn: int, pressed: bool):
        # opcode 2: button(time, button, state: 1=pressed, 0=released)
        self._send(5, 2, struct.pack("<III", self._ms(), btn, 1 if pressed else 0))
        self._send(5, 4)  # frame

    def click(self, x: int, y: int, wait: float = 0.5):
        self.move(x, y)
        time.sleep(0.06)
        self.button(self.BTN_LEFT, True)
        time.sleep(0.06)
        self.button(self.BTN_LEFT, False)
        time.sleep(wait)

    def double_click(self, x: int, y: int, wait: float = 0.5):
        self.move(x, y)
        time.sleep(0.05)
        for _ in range(2):
            self.button(self.BTN_LEFT, True)
            time.sleep(0.04)
            self.button(self.BTN_LEFT, False)
            time.sleep(0.06)
        time.sleep(wait)

    def drag(self, x0: int, y0: int, x1: int, y1: int, steps: int = 12, wait: float = 0.6):
        self.move(x0, y0)
        time.sleep(0.08)
        self.button(self.BTN_LEFT, True)
        time.sleep(0.05)
        for i in range(1, steps + 1):
            nx = int(x0 + (x1 - x0) * i / steps)
            ny = int(y0 + (y1 - y0) * i / steps)
            self.move(nx, ny)
            time.sleep(0.02)
        self.button(self.BTN_LEFT, False)
        time.sleep(wait)

    def close(self):
        try:
            self.s.close()
        except OSError:
            pass


class SwayHarness:
    def __init__(self, tag: str = "audit", width: int = 1280, height: int = 800):
        self.w = width
        self.h = height
        self.rt = Path(f"/tmp/xdg_rt_{tag}_{os.getpid()}")
        self.home = Path(f"/tmp/mv_home_{tag}_{os.getpid()}")
        self.cfg = Path(f"/tmp/sway_{tag}_{os.getpid()}.conf")
        self.rt.mkdir(parents=True, exist_ok=True)
        os.chmod(self.rt, 0o700)
        self.home.mkdir(parents=True, exist_ok=True)
        self.cfg.write_text(
            f"output HEADLESS-1 resolution {width}x{height} scale 1\n"
            "default_border none\n"
            'for_window [app_id=".*"] border none\n'
        )
        base_env = dict(
            os.environ,
            XDG_RUNTIME_DIR=str(self.rt),
            WLR_BACKENDS="headless",
            WLR_LIBINPUT_NO_DEVICES="1",
            WLR_RENDERER="pixman",
            NO_AT_BRIDGE="1",
            VK_ICD_FILENAMES="/usr/share/vulkan/icd.d/lvp_icd.x86_64.json",
            LIBGL_ALWAYS_SOFTWARE="1",
        )
        self.sway = subprocess.Popen(
            ["sway", "-c", str(self.cfg)],
            env=base_env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        wl_sock = None
        sway_sock = None
        for _ in range(40):
            time.sleep(0.15)
            socks = [x.name for x in self.rt.iterdir() if x.name.startswith("wayland-") and not x.name.endswith(".lock")]
            ssocks = [x for x in self.rt.iterdir() if x.name.startswith("sway-ipc.")]
            if socks and ssocks:
                wl_sock, sway_sock = socks[0], str(ssocks[0])
                break
        if not wl_sock:
            raise RuntimeError("Sway failed to start")
        self.env = dict(
            base_env,
            WAYLAND_DISPLAY=wl_sock,
            SWAYSOCK=sway_sock,
            HOME=str(self.home),
            XDG_CONFIG_HOME=str(self.home / ".config"),
            XDG_DATA_HOME=str(self.home / ".local/share"),
            XDG_CACHE_HOME=str(self.home / ".cache"),
        )
        self.ptr = VirtualPointer(str(self.rt / wl_sock), width, height)
        time.sleep(0.25)

    def write_settings(self, layout="sidebar", dark=False, accent="zeron", reduce_motion=True, **extra):
        cfg = {
            "layout_version": 2,
            "dark": dark,
            "accent": accent,
            "layout": layout,
            "sidebar_open": True,
            "library": [f"{DOCS}/{n}" for n in LIBRARY],
            "reduce_motion": reduce_motion,
        }
        cfg.update(extra)
        p = self.home / ".config/markview/settings.json"
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(json.dumps(cfg, indent=2))
        subprocess.run(f"rm -rf '{self.home}/.local/share/markview'", shell=True)

    def launch(self, *args, wait: float = 2.0):
        proc = subprocess.Popen(
            [BIN, *args],
            env=self.env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            start_new_session=True,
        )
        time.sleep(wait)
        return proc

    def kill(self, proc):
        try:
            os.killpg(proc.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        time.sleep(0.25)

    def key_ctrl(self, k: str, wait: float = 0.7):
        subprocess.run(["wtype", "-M", "ctrl", "-k", k, "-m", "ctrl"], env=self.env)
        time.sleep(wait)

    def key(self, k: str, wait: float = 0.3):
        subprocess.run(["wtype", "-k", k], env=self.env)
        time.sleep(wait)

    def type(self, text: str, wait: float = 0.6):
        subprocess.run(["wtype", text], env=self.env)
        time.sleep(wait)

    def shot(self, path: str | Path) -> Path:
        p = Path(path)
        p.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(["grim", str(p)], env=self.env, check=True)
        return p

    def record_burst(self, out_dir: Path, prefix: str, trigger_fn, frames: int = 12, interval: float = 0.04, crop_box=None):
        """Trigger an animation and capture a rapid frame burst, saving GIF + filmstrip PNG."""
        out_dir = Path(out_dir)
        out_dir.mkdir(parents=True, exist_ok=True)
        captured = []
        t_start = time.monotonic()
        # Capture frame 0 before trigger
        f0 = out_dir / f"{prefix}_f00.png"
        self.shot(f0)
        captured.append((0, f0))
        trigger_fn()
        for i in range(1, frames):
            t_ms = int((time.monotonic() - t_start) * 1000)
            fi = out_dir / f"{prefix}_f{i:02d}.png"
            self.shot(fi)
            captured.append((t_ms, fi))
            time.sleep(interval)
        imgs = []
        for t_ms, fp in captured:
            im = Image.open(fp).convert("RGB")
            if crop_box:
                im = im.crop(crop_box)
            imgs.append((t_ms, im))
        # Save animated GIF
        gif_path = out_dir / f"{prefix}.gif"
        imgs[0][1].save(
            gif_path,
            save_all=True,
            append_images=[im for _, im in imgs[1:]],
            duration=110,
            loop=0,
        )
        # Save 6-frame filmstrip sheet for visual spring/easing audit
        picks = [imgs[0], imgs[1], imgs[2], imgs[len(imgs)//3], imgs[(2*len(imgs))//3], imgs[-1]]
        fw, fh = picks[0][1].size
        scale = min(1.0, 420 / fw)
        tw, th = int(fw * scale), int(fh * scale)
        pad, cap = 12, 24
        cols, rows = 3, 2
        strip = Image.new("RGB", (pad * (cols + 1) + tw * cols, pad * (rows + 1) + (th + cap) * rows), (18, 20, 26))
        draw = ImageDraw.Draw(strip)
        for idx, (t_ms, im) in enumerate(picks):
            r, c = divmod(idx, cols)
            x, y = pad + c * (tw + pad), pad + r * (th + cap + pad)
            strip.paste(im.resize((tw, th), Image.LANCZOS), (x, y))
            draw.rectangle([x, y + th, x + tw, y + th + cap], fill=(30, 32, 42))
            draw.text((x + 8, y + th + 6), f"Frame {idx} · t={t_ms}ms", fill=(230, 232, 240))
        strip_path = out_dir / f"{prefix}_filmstrip.png"
        strip.save(strip_path)
        return gif_path, strip_path

    def close(self):
        self.ptr.close()
        try:
            os.killpg(self.sway.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass


def crop_macro(src: str | Path, dst: str | Path, box: tuple[int, int, int, int], scale: int = 3) -> Path:
    im = Image.open(src).convert("RGB").crop(box)
    im = im.resize((im.width * scale, im.height * scale), Image.NEAREST)
    Path(dst).parent.mkdir(parents=True, exist_ok=True)
    im.save(dst)
    return Path(dst)
