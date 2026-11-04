#!/usr/bin/env python3
"""Generate the animated libadwaita/GTK-style SVG windows used in the profile README.

Usage: python3 assets/gtk/generate.py assets/gtk
Edit the text in the sections below, rerun, and commit the SVGs.
"""
import os, sys
from xml.sax.saxutils import escape as esc

OUT = sys.argv[1]
os.makedirs(OUT, exist_ok=True)

SANS = "'Adwaita Sans','Cantarell','Inter','Segoe UI','Ubuntu','Roboto','Helvetica Neue',Arial,sans-serif"
MONO = "'Adwaita Mono','Source Code Pro','DejaVu Sans Mono','JetBrains Mono',Menlo,Consolas,'Liberation Mono',monospace"

W = 860          # window width (every window shares it, so the README lines up)
M = 10           # margin around the window for the shadow
HB = 46          # headerbar height
FS, CW, LH = 14, 8.4, 22   # terminal font size, char width (forced via textLength), line height
PAD = 22         # terminal inner padding
TYPE_CPS = 20    # typing speed, chars per second

# GNOME Console / Adwaita dark palette
FG, DIM = "#ffffff", "#9a9996"
GREEN, BLUE, YELLOW, ORANGE, RED, PURPLE, TEAL, GREY = (
    "#8ff0a4", "#99c1f1", "#f9f06b", "#ffbe6f", "#f66151", "#dc8add", "#93ddc2", "#deddda")


def base_css(h):
    return f"""
  .win{{transform-box:view-box;transform-origin:{M + W/2}px {h/2}px;
        animation:open .5s cubic-bezier(.05,.7,.1,1) both}}
  @keyframes open{{from{{opacity:0;transform:translateY(10px) scale(.96)}}to{{opacity:1;transform:none}}}}
  .sans{{font-family:{SANS}}}
  .mono{{font-family:{MONO};font-size:{FS}px;white-space:pre}}
  .t{{font-weight:700;font-size:14px}}
  .st{{font-size:12px}}
  .fade{{opacity:0;animation:fade .35s ease-out both}}
  @keyframes fade{{from{{opacity:0;transform:translateX(-6px)}}to{{opacity:1;transform:none}}}}
  .cur{{animation:blink 1.1s steps(1) infinite both}}
  @keyframes blink{{0%{{opacity:1}}50%{{opacity:0}}}}
  @media (prefers-reduced-motion:reduce){{*{{animation-duration:0s!important;animation-delay:0s!important;animation-iteration-count:1!important}}}}
"""


def window(h, title, subtitle, css, body, theme="dark", extra_defs=""):
    """Wrap `body` in a libadwaita window of total body height h."""
    total = HB + h
    H = total + 2 * M + 6
    if theme == "dark":
        hb, bg, border, tfg, sfg, btn = "#303030", "#1e1e1e", "rgba(255,255,255,.08)", "#ffffff", "rgba(255,255,255,.55)", "rgba(255,255,255,.1)"
        theme_css = ""
    else:  # light by default, dark when the viewer's system prefers it
        hb, bg, border, tfg, sfg, btn = "#ebebeb", "#fafafa", "rgba(0,0,0,.1)", "#2e3436", "rgba(0,0,0,.55)", "rgba(0,0,0,.08)"
        theme_css = """
  @media (prefers-color-scheme:dark){
    .hb{fill:#303030}.bg{fill:#222226}.bd{stroke:rgba(255,255,255,.08)}
    .tfg{fill:#fff}.sfg{fill:rgba(255,255,255,.55)}.btn{fill:rgba(255,255,255,.1)}.x{stroke:#fff}
    .card{fill:#36363a}.sep{stroke:rgba(255,255,255,.07)}.rt{fill:#fff}.rs{fill:rgba(255,255,255,.6)}
    .pill{fill:rgba(255,255,255,.1)}.pt{fill:rgba(255,255,255,.8)}.chev{stroke:rgba(255,255,255,.5)}
    .gh{fill:#fff}.gd{fill:rgba(255,255,255,.6)}
  }"""
    cx = M + W - 23
    cy = M + HB / 2
    tx = M + W / 2
    title_y = cy - (2 if subtitle else -5)
    sub = (f'<text class="sans st sfg" x="{tx}" y="{cy + 14}" text-anchor="middle" fill="{sfg}">{esc(subtitle)}</text>'
           if subtitle else "")
    return f"""<svg xmlns="http://www.w3.org/2000/svg" width="{W + 2*M}" height="{H}" viewBox="0 0 {W + 2*M} {H}">
<defs>
  <filter id="sh" x="-5%" y="-5%" width="110%" height="115%">
    <feDropShadow dx="0" dy="3" stdDeviation="4" flood-color="#000" flood-opacity=".28"/>
  </filter>
  <clipPath id="wc"><rect x="{M}" y="{M}" width="{W}" height="{total}" rx="12"/></clipPath>
  {extra_defs}
  <style>{base_css(H)}{css}{theme_css}
  </style>
</defs>
<g class="win">
  <rect x="{M}" y="{M}" width="{W}" height="{total}" rx="12" fill="{bg}" filter="url(#sh)"/>
  <g clip-path="url(#wc)">
    <rect class="bg" x="{M}" y="{M}" width="{W}" height="{total}" fill="{bg}"/>
    <rect class="hb" x="{M}" y="{M}" width="{W}" height="{HB}" fill="{hb}"/>
    {body}
  </g>
  <rect class="bd" x="{M + .5}" y="{M + .5}" width="{W - 1}" height="{total - 1}" rx="11.5" fill="none" stroke="{border}"/>
  <text class="sans t tfg" x="{tx}" y="{title_y}" text-anchor="middle" fill="{tfg}">{esc(title)}</text>
  {sub}
  <circle class="btn" cx="{cx}" cy="{cy}" r="12" fill="{btn}"/>
  <path class="x" d="M{cx-4} {cy-4}L{cx+4} {cy+4}M{cx+4} {cy-4}L{cx-4} {cy+4}" stroke="{tfg}" stroke-width="1.6" stroke-linecap="round"/>
</g>
</svg>
"""


class Term:
    """Builds terminal content with a running timeline."""

    def __init__(self, start=0.6):
        self.t = start
        self.row = 0
        self.parts = []
        self.css = []
        self.n = 0
        self.x0 = M + PAD
        self.y0 = M + HB + PAD + FS

    def y(self, row=None):
        return self.y0 + (self.row if row is None else row) * LH

    def text(self, s, x, y, fill=FG, weight=None, cls="", delay=None):
        """Monospace text forced to an exact width so typing/cursor maths line up."""
        lead = len(s) - len(s.lstrip(" "))
        s2 = s.lstrip(" ")
        if not s2:
            return ""
        x += lead * CW
        fw = f' font-weight="{weight}"' if weight else ""
        st = f' style="animation-delay:{delay:.2f}s"' if delay is not None else ""
        return (f'<text class="mono {cls}" x="{x:.1f}" y="{y}" fill="{fill}"{fw}{st} xml:space="preserve" '
                f'textLength="{len(s2) * CW:.1f}" lengthAdjust="spacingAndGlyphs">{esc(s2)}</text>')

    def prompt(self, x, y, delay):
        return self.text("$", x, y, GREEN, 700, "fade", delay)

    def cmd(self, s, pause_after=0.35):
        """A typed command line: prompt appears, then text types out behind a moving cursor."""
        if self.n:
            self.t += .45  # let the previous output land before the next command
        y = self.y()
        self.parts.append(self.prompt(self.x0, y, self.t))
        x = self.x0 + 2 * CW
        n = len(s)
        dur = n / TYPE_CPS
        i = self.n = self.n + 1
        self.parts.append(self.text(s, x, y, FG))
        # cover rect (terminal bg) + cursor slide right in character steps, revealing the text
        self.parts.append(
            f'<g class="ty{i}"><rect x="{x}" y="{y - FS}" width="{CW}" height="{FS + 5}" fill="{FG}" class="cb{i}"/>'
            f'<rect x="{x + CW}" y="{y - FS - 1}" width="{n * CW + 2}" height="{FS + 7}" fill="#1e1e1e"/></g>')
        self.parts.append(
            f'<rect x="{x}" y="{y - FS}" width="{n * CW + CW}" height="{FS + 5}" fill="#1e1e1e" class="pre{i}"/>')
        self.css.append(
            f".ty{i}{{animation:ty{i} {dur:.2f}s steps({n}) {self.t + .15:.2f}s both}}"
            f"@keyframes ty{i}{{from{{transform:translateX(0)}}to{{transform:translateX({n * CW:.1f}px)}}}}"
            f".cb{i}{{animation:hide .01s {self.t + .15 + dur + pause_after:.2f}s both}}"
            f".pre{i}{{animation:hide .01s {self.t + .15:.2f}s both}}")
        self.t += .15 + dur + pause_after
        self.row += 1

    def out(self, segs, step=.07, row_advance=1, x=None):
        """Output line(s), fading in. segs: list of (text, fill, weight)."""
        y = self.y()
        cx = self.x0 if x is None else x
        for s, fill, *w in segs:
            self.parts.append(self.text(s, cx, y, fill, w[0] if w else None, "fade", self.t))
            cx += len(s) * CW
        self.t += step
        self.row += row_advance

    def final_prompt(self):
        self.t += .3
        y = self.y()
        self.parts.append(self.prompt(self.x0, y, self.t))
        self.parts.append(
            f'<g class="fade" style="animation-delay:{self.t:.2f}s"><rect class="cur" x="{self.x0 + 2*CW}" y="{y - FS}" '
            f'width="{CW}" height="{FS + 5}" fill="{FG}"/></g>')
        self.row += 1

    def height(self):
        return PAD * 2 + (self.row - 1) * LH + FS + 6

    def svg(self, title, subtitle=None):
        return window(self.height(), title, subtitle,
                      ".hide{}@keyframes hide{to{visibility:hidden}}" + "".join(self.css),
                      "\n    ".join(p for p in self.parts if p))


# ── header: whoami ──────────────────────────────────────────────────────────
t = Term()
t.cmd("whoami")
t.out([("niruxxdaboi", GREEN, 700), (" — a friendly nerd who likes to tinker", FG)])
t.cmd("cat ~/.interests")
t.out([("Linux", YELLOW), (" + ", DIM), ("Windows", BLUE), (" + ", DIM), ("Open Source", GREEN),
       ("  ·  ", DIM), ("UI/UX addict", PURPLE), ("  ·  ", DIM), ("now pairing with Claude Code", ORANGE)])
t.out([("# Arch, Ubuntu, Debian, Fedora — pick one, I've probably broken it", DIM)])
t.final_prompt()
open(f"{OUT}/header.svg", "w").write(t.svg("niruxxdaboi@localhost: ~", "Console"))

# ── about: neofetch ─────────────────────────────────────────────────────────
t = Term()
t.cmd("neofetch --mini", .25)
tux = [("      .--.", GREY), ("     |o_o |", GREY), ("     |:_/ |", GREY), ("    //   \\ \\", FG),
       ("   (|     | )", FG), ("  /'\\_   _/`\\", YELLOW), ("  \\___)=(___/", YELLOW)]
info = [
    [("niruxxdaboi", GREEN, 700), ("@", FG), ("localhost", GREEN, 700)],
    [("─" * 21, DIM)],
    [("OS", BLUE, 700), (": Arch Linux + Windows 11 (dual-boot)", FG)],
    [("Shell", BLUE, 700), (": zsh", FG)],
    [("WM/DE", BLUE, 700), (": pixel-perfect or bust", FG)],
    [("Uptime", BLUE, 700), (": however long it takes to fix one more thing", FG)],
    [("Co-pilot", BLUE, 700), (": Claude Code", FG)],
    [("Location", BLUE, 700), (": between a terminal and a design file", FG)],
]
top = t.row
ix = t.x0 + 18 * CW
t0 = t.t
for i, (s, c) in enumerate(tux):
    t.parts.append(t.text(s, t.x0, t.y(top + i), c, 700, "fade", t0))
for i, segs in enumerate(info):
    t.row = top + i
    t.out(segs, step=.08, x=ix)
# colour blocks
t.row = top + len(info) + .35
by = t.y() - FS
for i, c in enumerate(["#3d3846", RED, GREEN, YELLOW, BLUE, PURPLE, TEAL, GREY]):
    t.parts.append(f'<rect class="fade" style="animation-delay:{t.t + i * .05:.2f}s" x="{ix + i * 3 * CW:.1f}" '
                   f'y="{by}" width="{3 * CW:.1f}" height="{FS + 4}" fill="{c}"/>')
t.t += .5
t.row += 1.6
t.final_prompt()
open(f"{OUT}/neofetch.svg", "w").write(t.svg("neofetch", "Console"))

# ── footer: storage ─────────────────────────────────────────────────────────
t = Term()
t.cmd("df -h ~/Pictures")
t.out([("Filesystem      Size   Used  Avail  Use%  Mounted on", DIM, 700)])
t.out([("/dev/sda1        15G  14.2G   0.8G   ", FG), ("95%", RED, 700), ("  /home/niruxxdaboi/Pictures", BLUE)])
# GtkLevelBar
t.row += .25
ly = t.y() - FS + 4
lw = 52 * CW
fill_start = t.t
t.parts.append(f'<rect class="fade" style="animation-delay:{fill_start:.2f}s" x="{t.x0}" y="{ly}" width="{lw:.1f}" height="8" rx="4" fill="rgba(255,255,255,.12)"/>')
t.parts.append(f'<rect class="lvl" x="{t.x0}" y="{ly}" width="{lw * .95:.1f}" height="8" rx="4" fill="url(#lg)"/>')
t.css.append(f".lvl{{transform-box:fill-box;transform-origin:left;animation:lvl 1.4s cubic-bezier(.2,.8,.2,1) {fill_start:.2f}s both}}"
             "@keyframes lvl{from{transform:scaleX(0)}to{transform:scaleX(1)}}")
t.parts.append(t.text("14.2 / 15 GB", t.x0 + lw + 2 * CW, t.y(), DIM, None, "fade", fill_start + 1.2))
t.t += 1.4
t.row += 1
t.out([("# mostly screenshots of terminal themes I'll never actually use", DIM)])
t.t += .3
t.row += .4
t.cmd('echo "thanks for stopping by — grab a terminal, let\'s build something cool"')
t.out([("thanks for stopping by — grab a terminal, let's build something cool", FG)])
t.final_prompt()
svg = t.svg("Disk Usage", "Console")
svg = svg.replace("<defs>", '<defs>\n  <linearGradient id="lg" x1="0" x2="1"><stop offset="0" stop-color="#ffbe6f"/>'
                  '<stop offset=".7" stop-color="#ff7800"/><stop offset="1" stop-color="#e01b24"/></linearGradient>', 1)
open(f"{OUT}/storage.svg", "w").write(svg)

# ── interests: GTK boxed list (light, follows dark mode) ─────────────────────
rows = [
    ("svg:<path d=\"M28 20a8 8 0 1 1-2.3-5.7\" stroke=\"#fff\" stroke-width=\"2.4\" fill=\"none\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/><path d=\"M20.7 14.3H25.7V9.3\" stroke=\"#fff\" stroke-width=\"2.4\" fill=\"none\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>", "#e66100", "Distro Hopper", "Ubuntu, Arch, Debian, Fedora — if it boots, I've probably broken it at least once.", ["3 devices", "updated daily"]),
    (">_", "#1c71d8", "Bash / Zsh Scripting", "Automating the boring stuff, one shell script at a time.", ["∞ aliases", "0 regrets"]),
    ("{ }", "#c88800", "Programming & Modding", "If it has settings, I've probably poked at them.", ["config files", "heavily edited"]),
    ("svg:<rect x=\"11\" y=\"12\" width=\"18\" height=\"16\" rx=\"3\" stroke=\"#fff\" stroke-width=\"2.4\" fill=\"none\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/><path d=\"M11 17.5h18M17 17.5V28\" stroke=\"#fff\" stroke-width=\"2.4\" fill=\"none\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>", "#813d9c", "UI/UX Addict", "I notice bad spacing before I notice bad code.", ["1px off", "still bothers me"]),
    ("svg:<path d=\"M20 9.5Q21.2 18.8 30.5 20Q21.2 21.2 20 30.5Q18.8 21.2 9.5 20Q18.8 18.8 20 9.5Z\" fill=\"#fff\"/>", "#c64600", "AI-Assisted Workflows", "Pairing with Claude to plan, refactor, and ship — the ideas stay mine, the busywork doesn't.", ["1 co-pilot", "zero context switches"]),
]
RH, GX = 86, M + 28
GW = W - 56
gy = M + HB + 28
parts = [
    f'<text class="sans gh" x="{GX + 4}" y="{gy + 6}" font-size="15" font-weight="700" fill="#2e3436">Albums</text>',
    f'<text class="sans gd" x="{GX + 4}" y="{gy + 26}" font-size="13" fill="rgba(0,0,0,.55)">Things I keep coming back to</text>',
]
ly = gy + 42
lh = RH * len(rows)
parts.append(f'<rect class="card" x="{GX}" y="{ly}" width="{GW}" height="{lh}" rx="12" fill="#ffffff" '
             f'stroke="rgba(0,0,0,.06)"/>')
css = [".row{opacity:0;animation:row .5s cubic-bezier(.05,.7,.1,1) both}"
       "@keyframes row{from{opacity:0;transform:translateY(12px)}to{opacity:1;transform:none}}"
       ".ic{transform-box:fill-box;transform-origin:center;animation:pop .6s cubic-bezier(.3,1.6,.5,1) both}"
       "@keyframes pop{from{transform:scale(.4)}to{transform:none}}"]
for i, (glyph, color, title, desc, tags) in enumerate(rows):
    ry = ly + i * RH
    d = .45 + i * .12
    g = [f'<g class="row" style="animation-delay:{d:.2f}s">']
    if i:
        g.append(f'<line class="sep" x1="{GX}" x2="{GX + GW}" y1="{ry}" y2="{ry}" stroke="rgba(0,0,0,.08)"/>')
    ix, iy = GX + 18, ry + RH / 2 - 20
    g.append(f'<g class="ic" style="animation-delay:{d + .1:.2f}s"><rect x="{ix}" y="{iy}" width="40" height="40" rx="10" fill="{color}"/>'
             + (f'<g transform="translate({ix} {iy})">{glyph[4:]}</g>' if glyph.startswith("svg:") else
                f'<text x="{ix + 20}" y="{iy + 26}" text-anchor="middle" font-family="{MONO}" font-size="17" font-weight="700" fill="#fff">{esc(glyph)}</text>')
             + '</g>')
    tx = ix + 58
    g.append(f'<text class="sans rt" x="{tx}" y="{ry + 26}" font-size="15" font-weight="600" fill="#2e3436">{esc(title)}</text>')
    g.append(f'<text class="sans rs" x="{tx}" y="{ry + 46}" font-size="13" fill="rgba(0,0,0,.6)">{esc(desc)}</text>')
    px = tx
    for tag in tags:
        pw = len(tag) * 6.6 + 18
        g.append(f'<rect class="pill" x="{px:.1f}" y="{ry + 56}" width="{pw:.1f}" height="20" rx="10" fill="rgba(0,0,0,.06)"/>'
                 f'<text class="pt" x="{px + 9:.1f}" y="{ry + 70}" font-family="{MONO}" font-size="11" fill="rgba(0,0,0,.7)" '
                 f'textLength="{len(tag) * 6.6:.1f}" lengthAdjust="spacingAndGlyphs">{esc(tag)}</text>')
        px += pw + 6
    cxv, cyv = GX + GW - 24, ry + RH / 2
    g.append(f'<path class="chev" d="M{cxv - 3} {cyv - 6}L{cxv + 3} {cyv}L{cxv - 3} {cyv + 6}" fill="none" '
             f'stroke="rgba(0,0,0,.45)" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>')
    g.append("</g>")
    parts.append("".join(g))
body_h = (ly + lh + 28) - (M + HB)
open(f"{OUT}/albums.svg", "w").write(window(body_h, "Interests", f"{len(rows)} albums", "".join(css), "\n    ".join(parts), theme="light"))
print("ok")
