# Draws the moving picture at the top of the README from the program's own views with made-up data.
# A pointer clicks the bar and every window opens where the program opens it (needs Pillow and numpy):
#   python scripts/readme_demo.py target/release/echo-aide.exe docs/images/demo.webp [--sheet sheet.png] [--at 1.5,4.2 folder]
import argparse
import math
import os
import struct
import subprocess
import tempfile
from concurrent.futures import ProcessPoolExecutor
from io import BytesIO
from pathlib import Path

import numpy as np
from PIL import Image, ImageChops, ImageDraw, ImageFilter, ImageFont

U = 1.25  # the texts and shots below are laid out for 1280x720 and drawn this much larger
W, H = round(1280 * U), round(720 * U)
FPS = 25
S = 3  # pixels of a rendered view per DIP; the camera comes close, so more than the screen needs
# The desktop, in DIPs: as wide as the rendered bar.
DW = 2545 / 1.5
DH = DW * H / W
BAR_H = 100 / 1.5
BAR_TOP = DH - BAR_H + 14 / 3
GAP = 8
RADIUS = 18  # popups::RADIUS
FULL = 1280 / DW
PAD = 56  # room for the shadow round a window, DIPs

# Where things stand on the `bar-clip` view, DIPs from its left edge.
ICON_Y = DH - BAR_H + 36.5
SEARCH, MIC, TIMER, WEATHER, QUICK, CLIP = 374, 908, 962, 1340, 1411, 1618
PILL = (696, 932)

SEMI, REGULAR = "C:/Windows/Fonts/seguisb.ttf", "C:/Windows/Fonts/segoeui.ttf"
TYPED = "weather"
END = 24.5
QUALITY = 88


def make_wallpapers():
    w2, h2 = W * 2, H * 2
    yy, xx = np.mgrid[0:h2, 0:w2].astype(np.float32)
    x = xx / float(w2)
    y = yy / float(h2)

    u = 0.82 * x - 0.57 * y
    v = 0.57 * x + 0.82 * y

    bands = (
        (0.16, 0.055, 2.5, 0.4, 0.024, 4.3, 1.1, 0.050, 0.23, 0.42),
        (0.40, 0.068, 2.2, 1.7, 0.020, 3.9, 2.5, 0.055, 0.25, 0.44),
        (0.64, 0.075, 2.7, 3.0, 0.022, 4.6, 0.3, 0.052, 0.26, 0.46),
        (0.88, 0.062, 2.4, 4.4, 0.026, 4.1, 2.0, 0.048, 0.24, 0.44),
        (1.12, 0.058, 2.9, 5.5, 0.018, 4.8, 3.7, 0.046, 0.22, 0.40),
    )

    band_ds = []
    for v0, a1, f1, p1, a2, f2, p2, rim_w, body_w, fade_w in bands:
        v_edge = v0 + a1 * np.sin(f1 * u + p1) + a2 * np.cos(f2 * u + p2)
        d = v - v_edge
        band_ds.append((d, rim_w, body_w, fade_w))

    left_shade = 1.0 - 0.54 * np.exp(
        -(((x - 0.14) / 0.30) ** 2 + ((y - 0.42) / 0.46) ** 2)
    )
    u_glow = 0.65 + 0.35 * np.clip(np.sin(2.1 * u + 0.8), 0.0, 1.0)

    specs = {
        "dark": {
            "bg0": np.array([10.0, 11.0, 26.0], dtype=np.float32),
            "bg1": np.array([26.0, 22.0, 68.0], dtype=np.float32),
            "bg2": np.array([14.0, 38.0, 92.0], dtype=np.float32),
            "bands": (
                ((116.0, 96.0, 232.0), (54.0, 42.0, 152.0), (14.0, 14.0, 36.0)),
                ((148.0, 112.0, 248.0), (84.0, 48.0, 178.0), (18.0, 14.0, 44.0)),
                ((120.0, 154.0, 255.0), (52.0, 86.0, 206.0), (12.0, 20.0, 52.0)),
                ((144.0, 134.0, 255.0), (74.0, 64.0, 194.0), (14.0, 18.0, 46.0)),
                ((86.0, 212.0, 224.0), (24.0, 126.0, 156.0), (8.0, 24.0, 42.0)),
            ),
            "dim_left": True,
        },
        "light": {
            "bg0": np.array([234.0, 237.0, 249.0], dtype=np.float32),
            "bg1": np.array([224.0, 229.0, 248.0], dtype=np.float32),
            "bg2": np.array([216.0, 232.0, 248.0], dtype=np.float32),
            "bands": (
                ((249.0, 250.0, 255.0), (212.0, 214.0, 246.0), (190.0, 196.0, 234.0)),
                ((251.0, 249.0, 255.0), (222.0, 210.0, 246.0), (198.0, 190.0, 232.0)),
                ((248.0, 252.0, 255.0), (204.0, 222.0, 248.0), (184.0, 204.0, 236.0)),
                ((250.0, 251.0, 255.0), (214.0, 218.0, 248.0), (192.0, 198.0, 235.0)),
                ((244.0, 254.0, 255.0), (196.0, 234.0, 238.0), (178.0, 216.0, 224.0)),
            ),
            "dim_left": False,
        },
        "midnight": {
            "bg0": np.array([4.0, 7.0, 17.0], dtype=np.float32),
            "bg1": np.array([8.0, 18.0, 48.0], dtype=np.float32),
            "bg2": np.array([8.0, 32.0, 68.0], dtype=np.float32),
            "bands": (
                ((74.0, 146.0, 232.0), (20.0, 52.0, 128.0), (5.0, 10.0, 26.0)),
                ((96.0, 184.0, 244.0), (24.0, 74.0, 154.0), (6.0, 13.0, 32.0)),
                ((116.0, 214.0, 248.0), (28.0, 96.0, 176.0), (6.0, 16.0, 36.0)),
                ((82.0, 168.0, 238.0), (20.0, 64.0, 142.0), (5.0, 12.0, 30.0)),
                ((94.0, 224.0, 236.0), (18.0, 110.0, 144.0), (4.0, 16.0, 30.0)),
            ),
            "dim_left": True,
        },
    }

    walls = {}
    gx = x[..., None]
    gy = y[..., None]
    for name, cfg in specs.items():
        img = (
            cfg["bg0"] * (1.0 - gx) * (1.0 - gy)
            + cfg["bg1"] * gx * (1.0 - gy * 0.5)
            + cfg["bg2"] * gy * (0.4 + 0.6 * gx)
        )
        norm_w = (1.0 - gx) * (1.0 - gy) + gx * (1.0 - gy * 0.5) + gy * (0.4 + 0.6 * gx)
        img = img / np.maximum(norm_w, 1e-4)

        for (d, rim_w, body_w, fade_w), (rim_c, mid_c, shd_c) in zip(
            band_ds, cfg["bands"]
        ):
            rim_arr = np.array(rim_c, dtype=np.float32)
            mid_arr = np.array(mid_c, dtype=np.float32)
            shd_arr = np.array(shd_c, dtype=np.float32)

            edge_t = np.clip((d + 0.0022) / 0.0044, 0.0, 1.0)
            edge_alpha = edge_t * edge_t * (3.0 - 2.0 * edge_t)
            dp = np.maximum(d, 0.0)
            tail_fade = np.exp(-((dp / fade_w) ** 2.2))
            alpha = (edge_alpha * tail_fade)[..., None]

            rim = (np.exp(-dp / rim_w) ** 1.25 * u_glow)[..., None]
            mid = np.exp(-dp / body_w)[..., None]
            band_col = shd_arr + (mid_arr - shd_arr) * mid + (rim_arr - mid_arr) * rim
            img = img * (1.0 - alpha) + band_col * alpha

        if cfg["dim_left"]:
            ls = left_shade[..., None]
            img = cfg["bg0"] * (1.0 - ls) + img * ls

        arr_u8 = np.clip(img, 0.0, 255.0).astype(np.uint8)
        walls[name] = Image.fromarray(arr_u8).convert("RGBA")
    return walls


def clamp(v, lo=0.0, hi=1.0):
    return max(lo, min(hi, v))


def ease(u):
    """Starts and stops softly, like a hand or a camera."""
    u = clamp(u)
    return u * u * u * (u * (6 * u - 15) + 10)


def spring(t, response=0.42, damping=0.8):
    if t <= 0:
        return 0.0
    if t > response * 1.7:
        return 1.0  # settled: identical frames cost nothing in the file
    w0 = 2 * math.pi / response
    k = math.sqrt(1 - damping * damping)
    return 1 - math.exp(-damping * w0 * t) * (math.cos(w0 * k * t) + damping / k * math.sin(w0 * k * t))


def rounded(im, radius, below=0):
    """Cuts the corners off; `below` lets the lower ones fall outside the picture."""
    mask = Image.new("L", (im.width * 2, im.height * 2), 0)
    box = (0, 0, im.width * 2 - 1, (im.height + below) * 2 - 1)
    ImageDraw.Draw(mask).rounded_rectangle(box, radius * 2, fill=255)
    out = im.convert("RGBA")
    out.putalpha(mask.resize(im.size, Image.LANCZOS))
    return out


def faded(im, alpha):
    if alpha >= 0.999:
        return im
    out = im.copy()
    out.putalpha(im.getchannel("A").point(lambda v: int(v * alpha)))
    return out


class Window:
    """A picture on the desktop with its shadow, placed in DIPs."""

    def __init__(self, im, x, y, origin=None):
        self.x, self.y, self.w, self.h = x, y, im.width / S, im.height / S
        self.origin = origin or (x + self.w / 2, y + self.h)
        self.im = self.with_shadow(im)

    @staticmethod
    def with_shadow(im):
        p = PAD * S
        size = (im.width + 2 * p, im.height + 2 * p)
        # The blur is wide, so a quarter of the size is enough for it.
        small = Image.new("L", (size[0] // 4, size[1] // 4), 0)
        small.paste(im.getchannel("A").resize((im.width // 4, im.height // 4)), (p // 4, p // 4 + 4 * S))
        small = small.filter(ImageFilter.GaussianBlur(5 * S)).point(lambda v: v * 150 // 255)
        out = Image.new("RGBA", size, (0, 0, 0, 0))
        out.putalpha(small.resize(size, Image.BICUBIC))
        out.alpha_composite(im, (p, p))
        return out


class Camera:
    def __init__(self, x, y, zoom):
        zoom *= U
        w, h = W / zoom, H / zoom
        self.zoom = zoom
        self.left = clamp(x - w / 2, 0, DW - w)
        self.top = clamp(y - h / 2, 0, DH - h)

    def at(self, x, y):
        return (x - self.left) * self.zoom, (y - self.top) * self.zoom

    def draw(self, frame, im, x, y, w, h, alpha=1.0):
        """Resamples only what is in sight, at fractions of a pixel, so slow moves do not shake."""
        if alpha <= 0.003:
            return
        x0, y0 = self.at(x, y)
        x1, y1 = self.at(x + w, y + h)
        l, t, r, b = max(0, math.ceil(x0)), max(0, math.ceil(y0)), min(W, math.floor(x1)), min(H, math.floor(y1))
        if r <= l or b <= t:
            return
        kx, ky = im.width / (x1 - x0), im.height / (y1 - y0)
        box = ((l - x0) * kx, (t - y0) * ky, min(im.width, (r - x0) * kx), min(im.height, (b - y0) * ky))
        part = im.resize((r - l, b - t), Image.BICUBIC, box=box)
        if im.mode == "RGB":
            frame.paste(part, (l, t))
        else:
            frame.alpha_composite(faded(part, alpha), (l, t))


# --- The script. Times in seconds. ---

# (from, until, x, y, zoom): the camera travels between two shots.
WIDE = (DW / 2, DH / 2, FULL)
SHOTS = (
    (0.0, 1.7, *WIDE),
    (2.60, 5.0, 700, DH, 0.86),
    (5.80, 9.9, 900, DH, 1.75),
    (10.60, 12.0, 640, DH, 0.97),
    (12.70, 14.0, 1010, DH, 1.6),
    (14.60, 15.8, 1330, DH, 1.75),
    (16.50, 18.4, DW, DH, 1.06),
    (19.20, 22.8, 1400, DH, 1.6),
    (23.70, END, *WIDE),
)
# (arrives, x, y, clicks)
OPEN_IN_CHAT = (PILL[0] + 361, BAR_TOP - GAP - 175 + 21)
POINTER = (
    (0.6, DW * 0.42, DH * 0.72, False),
    (2.40, SEARCH + 2, ICON_Y + 3, True),
    (5.70, MIC + 1, ICON_Y + 3, True),
    (9.70, OPEN_IN_CHAT[0] + 8, OPEN_IN_CHAT[1] + 4, True),
    (12.60, TIMER + 2, ICON_Y + 3, True),
    (14.50, WEATHER + 2, ICON_Y + 3, True),
    (16.40, CLIP + 2, ICON_Y + 3, True),
    (19.00, QUICK + 2, ICON_Y + 3, True),
    (20.10, QUICK + 150, ICON_Y - 300, False),
)
CLICK = 0.12  # after the pointer arrives
# (from, until, keys, title, line, x, top)
CAPTIONS = (
    (2.80, 5.4, ("Win",), "Find\nanything", "Apps, files, settings,\nsums and commands", 64, 190),
    (6.10, 9.6, ("Ctrl", "Space"), "Just ask", "Type or talk. Cloud AI or a model on your PC", 64, 70),
    (10.50, 12.3, (), "Go on\nin the chat", "With files, screenshots\nand a history", 48, 200),
    (12.90, 14.2, (), "Timer and\nPomodoro", "One of about 40 widgets", 64, 190),
    (14.80, 16.0, (), "Everything opens\nwith a click", "Weather, rates, news, system load", 64, 110),
    (16.70, 18.7, ("Win", "V"), "Everything\nyou copied", "Texts, links,\npictures and files", 48, 190),
    (19.40, 20.5, (), "Quick settings", "Sound, Wi-Fi, Bluetooth, brightness", 64, 190),
    (20.60, 23.2, (), "Three themes", "Dark, Light, Midnight", 64, 190),
)
WIPES = ((20.7, "light"), (21.8, "midnight"))
WIPE = 0.8
# Moments to begin a whole new frame; between them the parts of the film are made side by side.
CUTS = (3.8, 5.8, 7.2, 8.0, 9.0, 10.6, 11.0, 13.5, 15.4, 17.3, 19.9, 21.6, 22.7)
LISTEN, THINK, ANSWER, IDLE = 5.85, 7.2, 7.8, 8.9


class Film:
    def __init__(self, exe):
        self.exe = os.path.abspath(exe)
        self.home = tempfile.TemporaryDirectory()
        self.walls = {name: im.convert("RGB") for name, im in make_wallpapers().items()}
        self.bars = {}
        for theme in ("dark", "light", "midnight"):
            bar = self.shot("bar-clip", theme)
            self.bars[theme] = rounded(bar.crop((0, S * 14 // 3, bar.width, bar.height)), 12 * S, below=40 * S)
        self.pointer_im = self.draw_pointer()
        self.fonts = {(f, s): ImageFont.truetype(f, s * U) for f, s in
                      ((SEMI, 44), (REGULAR, 21), (SEMI, 14), (SEMI, 76), (REGULAR, 25))}
        self.make_windows()
        self.make_pills()
        self.make_title()

    def shot(self, view, *options):
        path = os.path.join(self.home.name, "view.png")
        options = [o for o in options if o != "dark"]
        env = dict(os.environ, ECHO_TEST="1", ECHO_HOME=self.home.name)
        subprocess.run([self.exe, "--render", view, path, f"scale={S}", *options],
                       env=env, check=True, timeout=60, capture_output=True)
        with Image.open(path) as im:
            return im.convert("RGBA")

    def popup(self, view, x, *options):
        """A window of the bar: over the middle of its button, whole on the screen."""
        im = self.shot(view, *options)
        im = rounded(im.crop((4 * S, 4 * S, im.width - 4 * S, im.height - 4 * S)), RADIUS * S)
        w, h = im.width / S, im.height / S
        return Window(im, clamp(x - w / 2, GAP, DW - GAP - w), BAR_TOP - GAP - h, (x, BAR_TOP))

    def make_windows(self):
        self.timer = self.popup("bar-timer", TIMER)
        self.weather = self.popup("popup-weather", WEATHER)
        self.quick = {t: self.popup("quick", QUICK, t) for t in self.bars}
        clip = rounded(self.shot("clipboard"), 16 * S)
        w, h = clip.width / S, clip.height / S
        self.clip = Window(clip, clamp(CLIP - w / 2, 0, DW - w - GAP), BAR_TOP - GAP - h, (CLIP, BAR_TOP))
        self.search = []
        for n in range(1, len(TYPED) + 1):
            im = rounded(self.shot("spotlight", f"query={TYPED[:n]}"), 16 * S)
            w, h = im.width / S, im.height / S
            # Spotlight opens in the middle of the screen, not at its button.
            self.search.append(Window(im, (DW - w) / 2, (DH - 64 - h) / 2, (SEARCH, BAR_TOP)))
        chat = rounded(self.shot("chat", "size=860x640"), 12 * S)
        w, h = chat.width / S, chat.height / S
        middle = sum(PILL) / 2
        self.chat = Window(chat, middle - w / 2, BAR_TOP - GAP - h, (middle, BAR_TOP))
        answer = self.shot("pill-answer")
        self.answer_im = rounded(answer.crop((12 * S, 12 * S, 452 * S, 187 * S)), 16 * S)
        self.answers = {}

    def answer(self, shown):
        """The answer card with its text down to `shown` (0..1), as it streams in."""
        key = round(shown * 40)
        if key not in self.answers:
            im = self.answer_im.copy()
            top, bottom = 42 * S, im.height - 4 * S
            edge = top + (bottom - top) * key / 40
            y = np.arange(im.height, dtype=float)
            hide = np.clip((y - edge) / (9 * S) + 1, 0, 1) * (y >= top) * (y < bottom)
            if key == 40:
                hide[:] = 0
            mask = np.repeat((hide * 255).astype("uint8")[:, None], im.width, 1)
            mask[:, : 6 * S] = mask[:, -6 * S:] = 0
            plain = Image.new("RGBA", im.size, im.getpixel((im.width // 2, im.height - 5 * S)))
            im = Image.composite(plain, im, Image.fromarray(mask))
            self.answers[key] = Window(im, PILL[0], BAR_TOP - GAP - im.height / S, (sum(PILL) / 2, BAR_TOP))
        return self.answers[key]

    def make_pills(self):
        """The pill of the bar with the words of its other states: same shape, icon and microphone."""
        top = 14 / 3
        box = tuple(round(v * S) for v in (PILL[0], 14 - top, PILL[1], 60 - top))
        self.pill_box = box
        own = self.bars["dark"].crop(box)
        self.pills = {}
        x0, x1 = 38 * S, 200 * S
        # The empty pill, from the colours just left of the words.
        empty = own.copy()
        empty.paste(own.crop((x0 - 2, 0, x0 - 1, own.height)).resize((x1 - x0, own.height)), (x0, 0))
        for state in ("listening", "thinking"):
            im = self.shot(f"pill-{state}")
            words = im.crop((46 * S, 10 * S, 200 * S, 37 * S))
            fill = im.getpixel((190 * S, 14 * S))
            # Only the light words move over, not the colour behind them.
            light = ImageChops.difference(words.convert("RGB"), Image.new("RGB", words.size, fill[:3])).convert("L")
            out = empty.copy()
            out.paste((238, 240, 250, 255), (42 * S, (own.height - words.height) // 2), light.point(lambda v: min(255, int(v * 1.25))))
            self.pills[state] = out

    def bar(self, t, theme):
        if theme != "dark" or not LISTEN <= t < IDLE:
            return self.bars[theme]
        bar = self.bars["dark"].copy()
        pill = self.pills["listening" if t < THINK else "thinking"].copy()
        if t < THINK:
            level = 0.5 + 0.26 * math.sin(t * 9.1) + 0.2 * math.sin(t * 17.3 + 1)
            x, y = 24 * S, pill.height - 6 * S
            ImageDraw.Draw(pill).rounded_rectangle((x, y, x + (188 * clamp(level, 0.05)) * S, y + 2 * S), S, fill=(129, 140, 248, 255))
        elif t < ANSWER:
            pill = Image.blend(self.bars["dark"].crop(self.pill_box), pill, 0.75 + 0.25 * math.cos((t - THINK) * 9))
        bar.paste(pill, self.pill_box[:2])
        return bar

    def draw_pointer(self):
        """An ordinary arrow, drawn large and scaled down."""
        k = 12
        shape = [(0, 0), (0, 16.5), (3.9, 12.9), (6.4, 18.8), (9.1, 17.6), (6.6, 11.9), (11.8, 11.6)]
        points = [((x + 5) * k, (y + 4) * k) for x, y in shape]
        im = Image.new("RGBA", (24 * k, 30 * k), (0, 0, 0, 0))
        shade = Image.new("L", im.size, 0)
        ImageDraw.Draw(shade).polygon([(x + k, y + 2 * k) for x, y in points], fill=120)
        im.putalpha(shade.filter(ImageFilter.GaussianBlur(1.4 * k)))
        d = ImageDraw.Draw(im)
        d.polygon(points, fill=(255, 255, 255, 255))
        d.line(points + points[:2], fill=(16, 16, 24, 255), width=int(1.3 * k), joint="curve")
        return im

    def make_title(self):
        logo = Image.open(Path(__file__).resolve().parent.parent / "docs/images/logo.png").convert("RGBA")
        logo = logo.resize((round(88 * U), round(88 * U)), Image.LANCZOS)
        big, small = self.fonts[SEMI, 76], self.fonts[REGULAR, 25]
        im = Image.new("RGBA", (W, round(190 * U)), (0, 0, 0, 0))
        d = ImageDraw.Draw(im)
        name, line = "Echo Aide", "Taskbar, search and AI assistant for Windows 11"
        x = (W - 112 * U - big.getlength(name)) / 2
        im.alpha_composite(logo, (int(x), round(14 * U)))
        d.text((x + 112 * U, 58 * U), name, font=big, fill="white", anchor="lm")
        d.text((W / 2, 148 * U), line, font=small, fill=(255, 255, 255, 215), anchor="mm")
        self.title = im

    # --- One moment. ---

    def camera(self, t):
        for a, b in zip(SHOTS, SHOTS[1:]):
            if t < b[0]:
                u = ease((t - a[1]) / (b[0] - a[1]))
                zoom = math.exp(math.log(a[4]) + (math.log(b[4]) - math.log(a[4])) * u)
                return Camera(a[2] + (b[2] - a[2]) * u, a[3] + (b[3] - a[3]) * u, zoom)
        return Camera(*SHOTS[-1][2:])

    def pointer(self, t):
        """Where the pointer is, and how long ago it clicked (None: not lately)."""
        x, y = POINTER[0][1:3]
        clicked = None
        for before, now in zip(POINTER, POINTER[1:]):
            distance = math.hypot(now[1] - before[1], now[2] - before[2])
            took = clamp(0.35 + distance / 1400, 0.45, 0.85)
            u = ease((t - now[0] + took) / took)
            if u > 0:
                x = before[1] + (now[1] - before[1]) * u
                # A hand moves in a slight arc.
                y = before[2] + (now[2] - before[2]) * u - math.sin(math.pi * u) * min(40, distance * 0.08)
            if now[3] and 0 <= t - now[0] - CLICK < 0.5:
                clicked = t - now[0] - CLICK
        return x, y, clicked

    def window(self, frame, cam, win, t, opens, closes, alpha=1.0):
        """Grows out of its button and goes back to it."""
        if t < opens or t > closes + 0.16:
            return
        p = spring(t - opens, 0.36, 0.82)
        k, a = 0.55 + 0.45 * p, clamp((t - opens) / 0.12)
        if t > closes:
            u = (t - closes) / 0.16
            k, a = 1 - 0.12 * u, 1 - u
        ox, oy = win.origin
        x, y = ox + (win.x - PAD - ox) * k, oy + (win.y - PAD - oy) * k
        cam.draw(frame, win.im, x, y, (win.w + 2 * PAD) * k, (win.h + 2 * PAD) * k, a * alpha)

    def lit(self, frame, cam, x, w, t, opens, closes, theme):
        """The button under the pointer, brighter while its window is open."""
        near = clamp((t - opens + CLICK + 0.1) / 0.1) * clamp((closes + 0.1 - t) / 0.15)
        if near <= 0:
            return
        press = 0.88 if 0 <= t - opens + CLICK < CLICK + 0.04 else 1.0
        im = Image.new("RGBA", (int(w * 4), 176), (0, 0, 0, 0))
        ink = (70, 60, 200, 40) if theme == "light" else (165, 180, 252, 52)
        ImageDraw.Draw(im).rounded_rectangle((2, 2, im.width - 3, 173), 48, fill=ink, outline=(*ink[:3], 110), width=4)
        cam.draw(frame, im, x - w * press / 2, ICON_Y - 22 * press, w * press, 44 * press, near)

    def caption(self, frame, t, theme):
        for start, end, keys, title, line, x, y in CAPTIONS:
            a = clamp((t - start) / 0.28) * clamp((end - t) / 0.18)
            if a <= 0:
                continue
            ink = (20, 24, 46) if theme == "light" else (255, 255, 255)
            layer = Image.new("RGBA", (W, H), (*ink, 0))
            d = ImageDraw.Draw(layer)
            x, y = x * U, (y + 16 * (1 - ease((t - start) / 0.4))) * U
            if keys:
                left, font = x, self.fonts[SEMI, 14]
                for key in keys:
                    w = font.getlength(key) + 24 * U
                    d.rounded_rectangle((left, y, left + w, y + 30 * U), 8 * U, fill=(*ink, 30), outline=(*ink, 120))
                    d.text((left + w / 2, y + 20 * U), key, font=font, fill=(*ink, 255), anchor="ms")
                    left += w + 8 * U
                y += 46 * U
            d.multiline_text((x, y), title, font=self.fonts[SEMI, 44], fill=(*ink, 255), spacing=2 * U)
            y += (60 * (title.count("\n") + 1) + 6) * U
            d.multiline_text((x + 1, y), line, font=self.fonts[REGULAR, 21], fill=(*ink, 215), spacing=6 * U)
            if theme != "light":
                # Keeps the words readable where the wallpaper is bright.
                shade = Image.new("RGBA", (W, H), (6, 6, 20, 0))
                shade.putalpha(layer.getchannel("A").resize((W // 4, H // 4)).filter(ImageFilter.GaussianBlur(4))
                               .resize((W, H)).point(lambda v: min(150, int(v * 1.6 * a))))
                frame.alpha_composite(shade)
            frame.alpha_composite(faded(layer, a))

    def scene(self, t, theme):
        cam = self.camera(t)
        frame = Image.new("RGBA", (W, H))
        cam.draw(frame, self.walls[theme], 0, 0, DW, DH)
        title = clamp((t - 0.25) / 0.4) * clamp((1.95 - t) / 0.3)
        if title > 0:
            frame.alpha_composite(faded(self.title, title), (0, round((225 - 14 * spring(t - 0.25, 0.6)) * U)))
        self.caption(frame, t, theme)

        rise = spring(t - 0.4, 0.5) if t < 3 else 1 - ease((t - END + 0.5) / 0.45)
        bar = self.bar(t, theme)
        down = (1 - rise) * (BAR_H + 6)
        cam.draw(frame, bar, 0, BAR_TOP + down, DW, bar.height / S)

        opened = [p[0] + CLICK + 0.04 for p in POINTER if p[3]]
        search, mic, chat, timer, weather, clip, quick = opened
        for x, w, start, end in ((SEARCH, 44, search, 5.4), (TIMER, 44, timer, 14.1),
                                 (WEATHER, 58, weather, 16.0), (CLIP, 40, clip, 18.6), (QUICK, 74, quick, 23.1)):
            self.lit(frame, cam, x, w, t, start, end, theme)
        letters = int(clamp((t - search - 0.45) / 0.1 + 1, 1, len(TYPED)))
        self.window(frame, cam, self.search[letters - 1], t, search, 5.4)
        self.window(frame, cam, self.answer(clamp((t - ANSWER - 0.15) / 1.0)), t, ANSWER, chat)
        self.window(frame, cam, self.chat, t, chat, 12.3)
        self.window(frame, cam, self.timer, t, timer, 14.1)
        self.window(frame, cam, self.weather, t, weather, 16.0)
        self.window(frame, cam, self.clip, t, clip, 18.6)
        self.window(frame, cam, self.quick[theme], t, quick, 23.1)
        return frame, cam

    def frame(self, t):
        theme, wipe = "dark", None
        for start, name in WIPES:
            if t >= start + WIPE:
                theme = name
            elif t >= start:
                wipe = (name, (t - start) / WIPE)
        frame, cam = self.scene(t, theme)
        if wipe:
            other, _ = self.scene(t, wipe[0])
            x, y = cam.at(QUICK, BAR_TOP - 200)
            yy, xx = np.mgrid[0:H, 0:W]
            edge = np.hypot(xx - x, yy - y) - 1500 * U * ease(wipe[1])
            frame.paste(other, (0, 0), Image.fromarray((np.clip(0.5 - edge / 3, 0, 1) * 255).astype("uint8")))
        if t > 23.2:
            back = ease((t - 23.2) / 0.6)
            if back > 0:
                frame = Image.blend(frame, self.scene(t, "dark")[0], back)
        self.draw_click(frame, cam, t)
        return frame.convert("RGB")

    def draw_click(self, frame, cam, t):
        x, y, clicked = self.pointer(t)
        a = clamp((t - 1.5) / 0.3) * clamp((23.1 - t) / 0.3)
        if a <= 0:
            return
        px, py = cam.at(x, y)
        if clicked is not None:
            u = clicked / 0.5
            r = 6 + 26 * (1 - (1 - u) ** 3)
            ring = Image.new("RGBA", (280, 280), (190, 200, 255, 0))
            c = 140
            ImageDraw.Draw(ring).ellipse((c - r * 4, c - r * 4, c + r * 4, c + r * 4), fill=(190, 200, 255, int(90 * (1 - u))),
                                         outline=(225, 230, 255, int(255 * (1 - u))), width=9)
            put(frame, ring.resize((round(70 * U),) * 2, Image.LANCZOS), px - 35 * U, py - 35 * U)
        size = 0.86 if clicked is not None and clicked < 0.1 else 1.0
        k = 1.5 * U * size
        im = self.pointer_im
        w, h = round(24 * k), round(30 * k)
        put(frame, faded(im.resize((w, h), Image.LANCZOS), a), px - 5 * k, py - 4 * k)


def put(frame, im, x, y):
    """Pastes a small picture that may hang over the edge."""
    x, y = round(x), round(y)
    l, t = max(0, -x), max(0, -y)
    r, b = min(im.width, W - x), min(im.height, H - y)
    if r > l and b > t:
        frame.alpha_composite(im.crop((l, t, r, b)), (x + l, y + t))


def save_sheet(film, path):
    times = [i * 0.75 for i in range(int(END / 0.75))]
    sheet = Image.new("RGB", (4 * 640, -(-len(times) // 4) * 360))
    d = ImageDraw.Draw(sheet)
    for i, t in enumerate(times):
        x, y = i % 4 * 640, i // 4 * 360
        sheet.paste(film.frame(t).resize((640, 360), Image.LANCZOS), (x, y))
        d.text((x + 8, y + 6), f"{t:.2f}", font=film.fonts[SEMI, 14], fill="yellow")
    sheet.save(path)


def start_worker(exe):
    global worker_film
    worker_film = Film(exe)


BLOCK = 16


def u24(value):
    return struct.pack("<I", value)[:3]


def encode_frame(pixels, changed, duration):
    """One frame of the file: only the changed blocks, the others stay see-through."""
    rows, cols = np.flatnonzero(changed.any(1)), np.flatnonzero(changed.any(0))
    top, left = rows[0] * BLOCK, cols[0] * BLOCK
    bottom, right = min(H, (rows[-1] + 1) * BLOCK), min(W, (cols[-1] + 1) * BLOCK)
    part = pixels[top:bottom, left:right].copy()
    if changed.all():
        im = Image.fromarray(part)
    else:
        alpha = changed.repeat(BLOCK, 0).repeat(BLOCK, 1)[top:bottom, left:right]
        # The codec smooths over the edges of blocks, so the unseen neighbours keep their colours too.
        near = np.pad(changed, 1)
        near = sum(np.roll(near, (y, x), (0, 1)) for y in (-1, 0, 1) for x in (-1, 0, 1))[1:-1, 1:-1] > 0
        part[~near.repeat(BLOCK, 0).repeat(BLOCK, 1)[top:bottom, left:right]] = 24
        im = Image.fromarray(part)
        im.putalpha(Image.fromarray(alpha.astype("uint8") * 255))
    out = BytesIO()
    im.save(out, "WEBP", quality=QUALITY, method=4, exact=True)
    data = b"".join(chunk for name, chunk in chunks(out.getvalue()) if name in (b"ALPH", b"VP8 "))
    place = u24(left // 2) + u24(top // 2) + u24(right - left - 1) + u24(bottom - top - 1)
    data = place + u24(duration) + b"\0" + data
    return b"ANMF" + struct.pack("<I", len(data)) + data


def encode_part(first, end):
    """The frames from `first` up to `end`.

    A block is stored again as soon as it differs from what the file shows, not from the frame
    before: WebP's own encoder does the latter, and slow movement leaves blocky traces.
    """
    shown, frames = None, []  # frames: [pixels, changed blocks, duration]
    high, wide = -(-H // BLOCK), -(-W // BLOCK)
    for i in range(first, end):
        now = np.asarray(worker_film.frame(i / FPS))
        if shown is None:
            changed = np.ones((high, wide), bool)
            shown = now.copy()
        else:
            differs = np.zeros((high * BLOCK, wide * BLOCK), bool)
            differs[:H, :W] = (np.abs(now.astype("int16") - shown) > 1).any(2)
            changed = differs.reshape(high, BLOCK, wide, BLOCK).any((1, 3))
        if not changed.any():
            frames[-1][2] += 1000 // FPS
            continue
        where = changed.repeat(BLOCK, 0).repeat(BLOCK, 1)[:H, :W]
        shown[where] = now[where]
        frames.append([now, changed, 1000 // FPS])
    return [encode_frame(*frame) for frame in frames]


def chunks(webp):
    at = 12
    while at < len(webp):
        size = struct.unpack_from("<I", webp, at + 4)[0]
        end = at + 8 + size + size % 2
        yield webp[at : at + 4], webp[at:end]
        at = end


def save_film(exe, path):
    cuts = [0, *(round(t * FPS) for t in CUTS), round(END * FPS)]
    with ProcessPoolExecutor(10, initializer=start_worker, initargs=(exe,)) as pool:
        frames = [frame for part in pool.map(encode_part, cuts, cuts[1:]) for frame in part]
    # An animation with transparency, its size, no background, repeated for ever.
    head = b"VP8X" + struct.pack("<II", 10, 0x12) + u24(W - 1) + u24(H - 1)
    head += b"ANIM" + struct.pack("<IIH", 6, 0, 0)
    body = b"WEBP" + head + b"".join(frames)
    Path(path).write_bytes(b"RIFF" + struct.pack("<I", len(body)) + body)
    print(f"{len(frames)} frames, {END:.1f} s, {len(body) / 1e6:.1f} MB")


def main():
    args = argparse.ArgumentParser()
    args.add_argument("exe")
    args.add_argument("out")
    args.add_argument("--sheet")
    args.add_argument("--at", nargs=2, metavar=("TIMES", "FOLDER"))
    args = args.parse_args()
    if not (args.sheet or args.at):
        return save_film(args.exe, args.out)
    film = Film(args.exe)
    if args.sheet:
        save_sheet(film, args.sheet)
    if args.at:
        os.makedirs(args.at[1], exist_ok=True)
        for t in args.at[0].split(","):
            film.frame(float(t)).save(os.path.join(args.at[1], f"{float(t):05.2f}.png"))


if __name__ == "__main__":
    main()
