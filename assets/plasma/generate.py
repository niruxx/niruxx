#!/usr/bin/env python3
"""Generate the animated Plasma 6 / Breeze Dark SVGs used in the profile README.

Usage: python3 assets/plasma/generate.py
Edit the text below, re

Every animation starts from a hidden state and ends on the drawn one, so readers
with reduced motion (or a renderer without CSS animation) see the finished frame.
"""
import re
from math import pi
from pathlib import Path
from xml.sax.saxutils import escape

OUT = Path(__file__).resolve().parent

SANS = "'Noto Sans','Inter','Segoe UI','Helvetica Neue',Arial,'DejaVu Sans',sans-serif"
MONO = "Hack,'Noto Sans Mono','DejaVu Sans Mono',Menlo,Consolas,monospace"

# Breeze Dark
VIEW, WINDOW, HEADER = "#141618", "#202326", "#292c30"
LINE, TEXT, MUTED = "#4b5055", "#fcfcfc", "#a9b1b8"
BLUE, GREEN, ORANGE, RED = "#3daee9", "#27ae60", "#f67400", "#da4453"
PURPLE, TEAL, YELLOW = "#9b59b6", "#1abc9c", "#fdbc4b"


def rect(x, y, w, h, r=0, fill=WINDOW, extra=""):
    return f'<rect x="{x}" y="{y}" width="{w}" height="{h}" rx="{r}" fill="{fill}" {extra}/>'


def text(x, y, s, size, fill=TEXT, extra=""):
    return f'<text x="{x}" y="{y}" font-size="{size}" fill="{fill}" {extra}>{escape(s)}</text>'


def mono(x, y, s, size, fill=TEXT, extra=""):
    """Monospace text pinned to a 0.6em advance, whatever font the reader has."""
    length = round(len(s) * size * .6, 1)
    return text(x, y, s, size, fill, f'font-family="{MONO}" textLength="{length}" xml:space="preserve" {extra}')


def line(d, stroke=TEXT, width=2, extra=""):
    return (f'<path d="{d}" fill="none" stroke="{stroke}" stroke-width="{width}" '
            f'stroke-linecap="round" stroke-linejoin="round" {extra}/>')


def at(x, y, body, extra=""):
    return f'<g transform="translate({x} {y})" {extra}>{body}</g>'


def svg(w, h, title, css, body, defs=""):
    return f'''<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}" font-family="{SANS}">
<title>{escape(title)}</title>
<style>
@media (prefers-reduced-motion: no-preference) {{{css}}}
</style>
<defs>{DEFS}{defs}</defs>
{body}
</svg>
'''


def window(w, h, title, body):
    """A Breeze window: centred title, minimise / maximise / close on the right."""
    return "\n".join([
        rect(0, 0, w, h, 10, VIEW, 'fill-opacity=".94"'),
        f'<path d="M0 42V10Q0 0 10 0H{w - 10}Q{w} 0 {w} 10V42Z" fill="{HEADER}"/>',
        rect(0, 42, w, 1, 0, LINE),
        line("M15 16l5 5-5 5m8 0h6", BLUE),
        text(w / 2, 28, title, 18, TEXT, 'text-anchor="middle"'),
        line(f"M{w - 91} 19l5 5 5-5M{w - 61} 24l5-5 5 5", TEXT),
        f'<circle cx="{w - 24}" cy="21" r="10" fill="{TEXT}"/>',
        line(f"M{w - 28} 17l8 8m0-8l-8 8", HEADER),
        body,
        rect(.5, .5, w - 1, h - 1, 10, "none", f'stroke="{LINE}"'),
    ])


def prompt(x, y, size):
    return mono(x, y, "~", size, BLUE) + mono(x + size * 1.2, y, "❯", size, GREEN)


def typed(x, y, s, size, start):
    """One <text> per character, each switched on in turn."""
    return "".join(
        mono(round(x + i * size * .6, 1), y, c, size, TEXT,
             f'class="key" style="animation-delay:{start + i * .09:.2f}s"')
        for i, c in enumerate(s))


def gradient(name, a, b, x=0, y=1):
    return (f'<linearGradient id="{name}" x2="{x}" y2="{y}"><stop stop-color="{a}"/>'
            f'<stop offset="1" stop-color="{b}"/></linearGradient>')


LOGOS = dict(re.findall(r'id="(\w+)".*? d="([^"]+)"', (OUT / "logos.svg").read_text()))


def logo(name, x, y, size, fill, extra=""):
    return f'<path transform="translate({x} {y}) scale({size / 24:.3f})" fill="{fill}" d="{LOGOS[name]}" {extra}/>'


# Shared by every image: icon gradients, a soft shadow and the night wallpaper
DEFS = "".join([
    gradient("iKonsole", "#5a636c", "#23282d"), gradient("iWeb", "#5cc8ff", "#1c74c4"),
    gradient("iDesign", "#c98be8", "#7a3fa8"), gradient("iAudio", "#ffb04d", "#ee5d1c"),
    gradient("iFolder", "#74d0ff", "#2f93d6"),
    gradient("sky", "#0d1533", "#53388a", .5), gradient("moon", "#ffe9c9", "#f59ab5"),
    gradient("far", "#7a5cc0", "#3a3787"), gradient("mid", "#3f7fd6", "#26327f"),
    gradient("near", "#1c3a7a", "#0b1436"),
    '<filter id="shadow" x="-20%" y="-20%" width="140%" height="150%"><feGaussianBlur stdDeviation="11"/></filter>',
])


# 44px application icons
def tile(fill, glyph):
    return (rect(1, 3, 42, 41, 11, "#000", 'opacity=".3"') + rect(1, 1, 42, 41, 11, f"url(#{fill})")
            + line("M12 2.5H32", "#fff", 1.5, 'opacity=".55"') + glyph)


ICONS = {
    "konsole": tile("iKonsole", line("M11 14l8 8-8 8", BLUE, 3.5) + line("M23 30h10", "#fff", 3.5)),
    "dolphin": ('<path d="M3 10q0-4 4-4h10l5 5h15q4 0 4 4v20H3z" fill="#1b6fa8"/>'
                '<rect x="8" y="12" width="28" height="12" rx="2" fill="#eaf6ff"/>'
                '<rect x="2" y="17" width="40" height="23" rx="5" fill="url(#iFolder)"/>'
                + line("M7 18.5H37", "#fff", 1.5, 'opacity=".6"') + line("M17 33h10", "#fff", 3)),
    "web": tile("iWeb", line("M16 14l-8 8 8 8M28 14l8 8-8 8M25 12l-6 20", "#fff", 3)),
    "design": tile("iDesign", line("M10 33l3-10L27 9l7 7-14 14zM23 13l7 7", "#fff", 3)),
    "audio": tile("iAudio", line("M17 30V13l16-3v17", "#fff", 3)
                  + '<circle cx="13" cy="30" r="4.5" fill="#fff"/><circle cx="29" cy="27" r="4.5" fill="#fff"/>'),
}


def soft(x, y, w, h, r=14):
    return rect(x, y + 8, w, h, r, "#02040c", 'opacity=".55" filter="url(#shadow)"')


STARS = [(60, 26), (150, 14), (238, 24), (330, 12), (420, 28), (520, 16), (632, 60), (668, 24), (640, 170),
         (690, 118), (750, 40), (985, 34), (1040, 92), (1020, 170), (1058, 24), (930, 20), (655, 250), (1052, 240)]


def ridge(points, base, fill, shade, cls):
    """A folded-paper mountain range: every peak gets one shaded facet."""
    d = "M" + " L".join(f"{x} {y}" for x, y in points)
    facets = "".join(
        f'<path d="M{x} {y}L{points[i + 1][0]} {points[i + 1][1]}L{x + 26} {base}L{x - 30} {(y + base) // 2}Z" fill="#050a24" opacity="{shade}"/>'
        for i, (x, y) in enumerate(points[:-1]) if i % 2)
    return f'<g class="{cls}"><path d="{d} V{base}H{points[0][0]}Z" fill="url(#{fill})"/>{facets}</g>'


def wallpaper(w, h, stars=STARS):
    """Mountains hang off the bottom edge, so one scene fits any height."""
    b = h + 20
    return "".join([
        rect(0, 0, w, h, 0, "url(#sky)"),
        "".join(f'<circle class="star" style="animation-delay:-{i * .7 % 4:.1f}s" cx="{x}" cy="{y}" '
                f'r="{1.4 + i % 3 * .6:.1f}" fill="#fff" opacity=".85"/>'
                for i, (x, y) in enumerate(stars) if x < w and y < h),
        ridge([(-60, b - 150), (110, b - 300), (270, b - 170), (430, b - 320), (600, b - 190), (742, b - 290),
               (880, b - 170), (1010, b - 270), (1150, b - 160)], b, "far", .22, "drift"),
        ridge([(-60, b - 90), (60, b - 190), (240, b - 90), (350, b - 200), (560, b - 100), (668, b - 180),
               (830, b - 100), (960, b - 165), (1150, b - 80)], b, "mid", .25, "drift slow"),
    ])


SKY_CSS = '''
  .star { animation: twinkle 4s ease-in-out infinite; }
  .drift { animation: sway 20s ease-in-out infinite alternate; }
  .slow { animation-duration: 28s; animation-direction: alternate-reverse; }
  @keyframes twinkle { 50% { opacity: .2; } }
  @keyframes sway { from { transform: translateX(-20px); } to { transform: translateX(20px); } }
'''


def rounded(w, h, body, r=16):
    return f'<clipPath id="screen"><rect width="{w}" height="{h}" rx="{r}"/></clipPath><g clip-path="url(#screen)">{body}</g>'


def icon(name, x, y, size=44):
    return f'<g transform="translate({x} {y}) scale({size / 44:.3f})">{ICONS[name]}</g>'


# ---------------------------------------------------------------- header.svg

def header():
    w, h = 1080, 520
    css = SKY_CSS + '''
  .window { transform-origin: 288px 164px; animation: open .45s cubic-bezier(.2,.9,.3,1) .5s backwards; }
  .panel { animation: rise .6s cubic-bezier(.2,.9,.3,1) backwards; }
  .key { animation: show .01s linear backwards; }
  .reply { animation: settle .4s ease-out 1.9s backwards; }
  .again { animation: show .01s linear 2.3s backwards; }
  .cursor { animation: blink 1.1s step-end infinite; }
  .running { transform-origin: 196px 0; animation: grow .3s ease-out .6s backwards; }
  .comet { animation: comet 11s linear 3s infinite backwards; }
  .bar { transform-origin: 0 38px; animation: meter .7s ease-in-out infinite alternate; }
  .track { transform-origin: 392px 0; animation: play 60s linear infinite; }
  @keyframes open { from { opacity: 0; transform: scale(.88); } }
  @keyframes rise { from { transform: translateY(90px); } }
  @keyframes show { from { opacity: 0; } }
  @keyframes settle { from { opacity: 0; transform: translateY(8px); } }
  @keyframes blink { 55% { opacity: 0; } }
  @keyframes grow { from { transform: scaleX(0); } }
  @keyframes comet { 0%, 100% { opacity: 0; transform: translate(0, 0); } 1% { opacity: 1; } 9% { opacity: 0; transform: translate(-260px, 120px); } 10% { opacity: 0; } }
  @keyframes meter { from { transform: scaleY(.35); } }
  @keyframes play { from { transform: scaleX(0); } }
'''
    defs = ('<radialGradient id="halo"><stop offset=".55" stop-color="#ffc4b8" stop-opacity=".5"/>'
            '<stop offset="1" stop-color="#ffc4b8" stop-opacity="0"/></radialGradient>')
    moon = ('<circle cx="856" cy="212" r="250" fill="url(#halo)"/><circle cx="856" cy="212" r="160" fill="url(#moon)"/>'
            '<g fill="#e07f9d" opacity=".25"><circle cx="752" cy="170" r="16"/><circle cx="966" cy="296" r="20"/>'
            '<circle cx="776" cy="282" r="11"/><circle cx="978" cy="150" r="9"/></g>')
    scene = wallpaper(w, h)
    split = scene.index('<g class="drift">')
    scene = (scene[:split] + line("M1060 30l46-21", "#fff", 2.5, 'class="comet" opacity="0"') + moon + scene[split:]
             + '<path d="M-20 462C200 452 420 430 620 412S960 384 1100 392V540H-20Z" fill="url(#near)"/>'
             + line("M-20 462C200 452 420 430 620 412S960 384 1100 392", "#7fb6ff", 2, 'opacity=".35"'))

    terminal = window(576, 328, "~ : zsh — Konsole", "".join([
        prompt(28, 88, 24), typed(86, 88, "whoami", 24, 1.1),
        '<g class="reply">',
        text(25, 178, "niruxxdaboi", 72, TEXT, 'font-weight="bold"'),
        text(28, 230, "Linux tinkerer & web designer", 28, "#d5dade"),
        '</g><g class="again">',
        prompt(28, 292, 24),
        rect(86, 271, 14, 27, 1, TEXT, 'class="cursor"'), '</g>',
    ]))

    # Kickoff, two pinned launchers and the running Konsole
    panel = "".join([
        rect(0, 0, 1056, 60, 12, WINDOW, f'fill-opacity=".95" stroke="{LINE}"'),
        '<circle cx="34" cy="30" r="19" fill="#3daee9"/>',
        line("M37 19l11 11-11 11", "#fff", 4, 'transform="translate(-6)"'),
        '<circle cx="28" cy="22" r="2.8" fill="#fff"/><circle cx="24" cy="30" r="2.8" fill="#fff"/>'
        '<circle cx="28" cy="38" r="2.8" fill="#fff"/>',
        icon("dolphin", 72, 11, 38), icon("web", 124, 11, 38),
        rect(170, 1, 52, 58, 4, BLUE, 'opacity=".22"'),
        rect(170, 0, 52, 3, 1.5, BLUE, 'class="running"'),
        icon("konsole", 177, 11, 38), icon("design", 230, 11, 38),
        # media player
        rect(338, 8, 290, 44, 8, HEADER), icon("audio", 344, 12, 36),
        text(392, 32, "late night loops", 18),
        rect(392, 41, 176, 3, 1.5, LINE), rect(392, 41, 104, 3, 1.5, BLUE, 'class="track"'),
        "".join(rect(586 + i * 8, 38 - t, 4, t, 2, BLUE, f'class="bar" style="animation-delay:-{d}s"')
                for i, (t, d) in enumerate([(12, .1), (19, .5), (9, .3), (15, .62)])),
        # system tray
        line("M776 26h5l7-6v20l-7-6h-5zM794 25q4 5 0 10M799 21q8 9 0 18"),
        line("M826 26q12-11 24 0M831 32q7-6 14 0"), '<circle cx="838" cy="38" r="2.4" fill="#fcfcfc"/>',
        line("M876 22h22v16h-22zM901 27v6"), rect(879, 25, 13, 10, 1, GREEN),
        line("M922 33l6-6 6 6"),
        text(995, 28, "23:42", 20, TEXT, 'text-anchor="middle" font-weight="bold"'),
        text(995, 48, "Friday", 15, "#d5dade", 'text-anchor="middle"'),
    ])

    tux = (OUT / "tux.svg").read_text().replace("<svg ", '<svg x="656" y="78" ', 1)
    body = rounded(w, h, "\n".join([
        scene, tux,
        at(36, 36, f'<g class="window">{soft(0, 0, 576, 328)}{terminal}</g>'),
        at(12, 448, f'<g class="panel">{panel}</g>'),
    ]))
    return svg(w, h, "niruxxdaboi’s Plasma 6 desktop", css, body, defs)


# ------------------------------------------------ workspace.svg / stacked.svg

PANE_CSS = SKY_CSS + """
  .key { animation: show .01s linear backwards; }
  .row { animation: settle .35s ease-out backwards; }
  .trace { stroke-dasharray: 90; animation: trace 1.8s ease-in-out .9s backwards; }
  .ink { animation: show .8s ease-out 2.3s backwards; }
  .vinyl { transform-origin: 112px 76px; animation: spin 6s linear infinite; }
  .wave { animation: wave 1.1s ease-in-out infinite alternate; }
  .hop { animation: hop 6s ease-in-out infinite; }
  .hover { animation: roam 6s cubic-bezier(.4,0,.2,1) infinite; }
  @keyframes show { from { opacity: 0; } }
  @keyframes settle { from { opacity: 0; transform: translateY(8px); } }
  @keyframes trace { from { stroke-dashoffset: 90; } }
  @keyframes spin { to { transform: rotate(360deg); } }
  @keyframes wave { from { transform: scaleY(.45); } }
  @keyframes hop { 0%, 20%, 100% { transform: translateY(0); } 10% { transform: translateY(-6px); } }
  @keyframes roam {
    0%, 20%, 100% { transform: translateX(0); } 25%, 45% { transform: translateX(123px); }
    50%, 70% { transform: translateX(246px); } 75%, 95% { transform: translateX(369px); }
  }
"""

FETCH = [("OS", "Arch Linux"), ("DE", "KDE Plasma 6"), ("WM", "KWin"), ("Shell", "Zsh"), ("Web", "HTML + CSS")]
APPS = [("konsole", "Scripts", "Bash · Zsh"), ("design", "Design", "UI · UX"),
        ("web", "Web", "HTML · CSS"), ("audio", "Audio", "Late loops")]
WAVE = [10, 18, 28, 16, 34, 24, 40, 30, 18, 26, 38, 22, 32, 14, 24, 36, 28, 20, 34, 42, 26, 16, 30, 22, 12, 20, 28, 14, 8]


def fastfetch():
    rows = [prompt(24, 80, 22), typed(77, 80, "fastfetch", 22, .4),
            logo("arch", 26, 116, 148, "none", 'class="trace" stroke="#3daee9" stroke-width=".35"'),
            f'<g class="ink">{logo("arch", 26, 116, 148, "url(#archInk)")}</g>',
            '<g class="row" style="animation-delay:1.2s">',
            mono(200, 122, "niruxxdaboi", 22, BLUE, 'font-weight="bold"'), rect(200, 133, 145, 1.5, 0, LINE), "</g>"]
    for i, (key, value) in enumerate(FETCH):
        y = 163 + i * 28
        rows.append(f'<g class="row" style="animation-delay:{1.4 + i * .12:.2f}s">'
                    + mono(200, y, key, 21, BLUE) + mono(278, y, value, 21) + "</g>")
    for i, c in enumerate([RED, ORANGE, YELLOW, GREEN, TEAL, BLUE, PURPLE, TEXT]):
        rows.append(f'<circle class="row" style="animation-delay:{2.1 + i * .06:.2f}s" cx="{209 + i * 29}" cy="301" r="9" fill="{c}"/>')
    return soft(0, 0, 514, 328) + window(514, 328, "~ : fastfetch — Konsole", "".join(rows))


def card(w, h):
    return soft(0, 0, w, h) + rect(.5, .5, w - 1, h - 1, 12, WINDOW, f'fill-opacity=".93" stroke="{LINE}"')


def player():
    """The Plasma media player widget."""
    p = [card(514, 152),
         '<g class="vinyl"><circle cx="112" cy="76" r="56" fill="#0b0d10"/>',
         "".join(f'<circle cx="112" cy="76" r="{r}" fill="none" stroke="#343a42"/>' for r in (50, 43, 36, 29)),
         line("M150 44A50 50 0 0 1 161 66M74 108A50 50 0 0 1 63 86", "#8b98a8", 5, 'opacity=".5"'),
         f'<circle cx="112" cy="76" r="20" fill="{ORANGE}"/><circle cx="112" cy="76" r="4" fill="#0b0d10"/></g>',
         '<clipPath id="art"><rect x="16" y="16" width="96" height="120" rx="8"/></clipPath><g clip-path="url(#art)">',
         rect(16, 16, 96, 120, 0, "url(#sky)"), '<circle cx="70" cy="66" r="25" fill="url(#moon)"/>',
         '<path d="M6 118L42 74 68 104 92 80 126 116V140H6Z" fill="url(#far)"/>',
         '<path d="M6 130L56 102 82 122 122 104V140H6Z" fill="url(#mid)"/></g>',
         text(190, 44, "late night loops", 25, TEXT, 'font-weight="bold"'), text(190, 68, "Playing in Elisa", 17, "#cdd3d8")]
    for i, t in enumerate(WAVE):
        fill = BLUE if i < 17 else "#59636d"
        p.append(rect(190 + i * 6.5, 100 - t / 2, 3.5, t, 1.75, fill,
                      f'class="wave" style="transform-origin:0 100px;animation-delay:-{i * .37 % 2.2:.2f}s"'))
    p += [f'<circle cx="446" cy="76" r="25" fill="{BLUE}"/>', line("M440 67v18M452 67v18", "#fff", 5),
          '<path d="M408 67v18l-13-9zM484 67v18l13-9z" fill="#fcfcfc"/>',
          line("M393 67v18M499 67v18", TEXT, 3),
          text(190, 138, "2:47", 15, MUTED), text(377, 138, "4:20", 15, MUTED, 'text-anchor="end"')]
    return "".join(p)


def launcher():
    p = [card(514, 162), text(18, 30, "Favorites", 18, TEXT, 'font-weight="bold"'),
         text(496, 30, "Flamenco Shell", 17, "#cdd3d8", 'text-anchor="end"'),
         rect(12, 42, 121, 110, 8, BLUE, f'class="hover" fill-opacity=".25" stroke="{BLUE}"')]
    for i, (ic, name, sub) in enumerate(APPS):
        x = 72.5 + i * 123
        p += [f'<g class="hop" style="animation-delay:{i * 1.5 - .3:.1f}s">{icon(ic, x - 25, 49, 50)}</g>',
              text(x, 122, name, 19, TEXT, 'text-anchor="middle" font-weight="bold"'),
              text(x, 143, sub, 17, "#cdd3d8", 'text-anchor="middle"')]
    return "".join(p)


def panes(w, h, title, first, second, third):
    body = "".join([wallpaper(w, h), at(*first, fastfetch()), at(*second, player()), at(*third, launcher())])
    return svg(w, h, title, PANE_CSS, rounded(w, h, body), gradient("archInk", "#7fd8ff", "#1478b8"))


def workspace():
    return panes(1080, 364, "Konsole running fastfetch beside Plasma widgets", (18, 18), (548, 18), (548, 184))


def stacked():
    return panes(548, 706, "Konsole running fastfetch above Plasma widgets", (17, 17), (17, 361), (17, 527))


# --------------------------------------------------------------- storage.svg

TW, TH = 240, 134   # screenshot thumbnail


def mini(x, y, w, h, bar, bg, accent, r=5):
    """A tiny application window for the thumbnails."""
    rows = "".join(rect(x + 8, y + 20 + i * 9, (w - 16) * f, 4, 2, accent if i == 0 else "#8a94a0", 'opacity=".8"')
                   for i, f in enumerate((.5, .85, .65, .75, .4)) if 20 + i * 9 < h - 6)
    return (rect(x, y, w, h, r, bg) + f'<path d="M{x} {y + 12}v-{12 - r}q0-{r} {r}-{r}h{w - 2 * r}q{r} 0 {r} {r}v{12 - r}z" fill="{bar}"/>'
            + f'<circle cx="{x + w - 8}" cy="{y + 6}" r="2.5" fill="{accent}"/>' + rows)


def shot_plasma():
    return "".join([rect(0, 0, TW, TH, 0, "url(#sky)"), '<circle cx="180" cy="48" r="26" fill="url(#moon)"/>',
                    '<path d="M-10 110L50 50 100 96 160 60 250 112V140H-10Z" fill="url(#far)"/>',
                    '<path d="M-10 130L70 86 130 118 200 88 250 120V140H-10Z" fill="url(#mid)"/>',
                    f'<g class="pop" style="transform-origin:82px 58px">{mini(28, 20, 108, 76, HEADER, VIEW, BLUE)}</g>',
                    rect(24, 116, 192, 13, 4, WINDOW),
                    "".join(rect(30 + i * 13, 119, 8, 7, 2, c) for i, c in enumerate([BLUE, "#74d0ff", ORANGE, PURPLE])),
                    rect(186, 121, 24, 3, 1.5, TEXT)])


def shot_niri():
    """niri scrolls its columns sideways, so the thumbnail does too."""
    cols = "".join(mini(14 + i * 88, 24, 80, 98, "#373258", "#13121b", c) for i, c in
                   enumerate(["#beb5ff", "#f6afc4", "#9edccc", "#f9cf8f"]))
    return (rect(0, 0, TW, TH, 0, "url(#shotNiri)") + f'<g class="scroll">{cols}</g>'
            + rect(0, 0, TW, 14, 0, "#0b0a10") + rect(8, 4, 18, 6, 3, "#8c7cff") + rect(98, 4, 44, 6, 3, "#beb5ff"))


def shot_gtk():
    return "".join([rect(0, 0, TW, TH, 0, "url(#shotGtk)"), '<circle cx="40" cy="120" r="70" fill="#fff" opacity=".1"/>',
                    '<circle cx="205" cy="30" r="52" fill="#fff" opacity=".1"/>', rect(0, 0, TW, 12, 0, "#000"),
                    rect(106, 5, 28, 3, 1.5, "#fff"),
                    f'<g class="float">{mini(28, 30, 92, 84, "#48484d", "#2c2c30", "#62a0ea", 8)}'
                    f'{mini(112, 48, 100, 68, "#ededf0", "#fafafb", "#3584e4", 8)}</g>'])


def shot_flamenco():
    return "".join([rect(0, 0, TW, TH, 0, "url(#shotFlam)"),
                    '<path class="float" d="M-10 96Q60 40 120 88T250 60V140H-10Z" fill="#ffd166" opacity=".35"/>',
                    '<path d="M-10 118Q70 80 140 112T250 96V140H-10Z" fill="#5b1038" opacity=".6"/>',
                    rect(8, 6, 224, 13, 6.5, "#1d0f1c"), rect(14, 10, 20, 5, 2.5, "#ff8f6b"), rect(196, 10, 28, 5, 2.5, "#ffe3d3"),
                    '<g class="pop" style="transform-origin:190px 20px">', rect(146, 26, 84, 84, 9, "#1d0f1c"),
                    rect(153, 33, 33, 20, 5, "#ff8f6b"), rect(190, 33, 33, 20, 5, "#4b2940"),
                    rect(153, 58, 33, 20, 5, "#4b2940"), rect(190, 58, 33, 20, 5, "#ff8f6b"),
                    rect(153, 87, 70, 5, 2.5, "#4b2940"), rect(153, 87, 46, 5, 2.5, "#ffd166"),
                    rect(153, 98, 70, 5, 2.5, "#4b2940"), rect(153, 98, 28, 5, 2.5, "#ffd166"), "</g>",
                    mini(18, 34, 108, 76, "#3a1a33", "#241222", "#ffd166", 8)])


def arc(cx, cy, r, width, start, share, fill, extra):
    c = 2 * pi * r
    return (f'<circle cx="{cx}" cy="{cy}" r="{r}" fill="none" stroke="{fill}" stroke-width="{width}" '
            f'stroke-dasharray="{share * c - 2:.1f} {c:.1f}" transform="rotate({start * 360 - 90:.1f} {cx} {cy})" {extra}/>')


def storage():
    w, h = 1080, 464
    css = """
  .thumb { animation: arrive .5s cubic-bezier(.2,.9,.3,1) backwards; }
  .hover { animation: roam 12s cubic-bezier(.4,0,.2,1) infinite; }
  .usage { transform-origin: 22px 0; animation: fill 1.4s cubic-bezier(.3,.8,.3,1) .3s backwards; }
  .slice { animation: show .35s ease-out backwards; }
  .warn { animation: warn 1.4s ease-in-out infinite alternate; }
  .scroll { animation: scroll 9s cubic-bezier(.6,0,.2,1) infinite; }
  .float { animation: float 5s ease-in-out infinite alternate; }
  .pop { animation: pop 7s cubic-bezier(.2,.9,.3,1) infinite; }
  @keyframes arrive { from { opacity: 0; transform: translateY(16px); } }
  @keyframes fill { from { transform: scaleX(0); } }
  @keyframes show { from { opacity: 0; } }
  @keyframes warn { from { opacity: .45; } }
  @keyframes scroll { 0%, 25%, 100% { transform: translateX(0); } 33%, 58% { transform: translateX(-88px); } 66%, 92% { transform: translateX(-126px); } }
  @keyframes float { from { transform: translateY(3px); } to { transform: translateY(-4px); } }
  @keyframes pop { 0%, 88%, 100% { opacity: 1; transform: scale(1); } 93%, 95% { opacity: 0; transform: scale(.85); } }
  @keyframes roam {
    0%, 20%, 100% { transform: translate(0, 0); } 25%, 45% { transform: translate(264px, 0); }
    50%, 70% { transform: translate(264px, 198px); } 75%, 95% { transform: translate(0, 198px); }
  }
"""
    defs = (gradient("shotNiri", "#1f1853", "#7a68e0", 1) + gradient("shotGtk", "#1a5fb4", "#613583", 1)
            + gradient("shotFlam", "#d8344f", "#ff9a5a", 1)
            + f'<clipPath id="shot"><rect width="{TW}" height="{TH}" rx="7"/></clipPath>'
            f'<clipPath id="win"><rect width="{w}" height="{h}" rx="12"/></clipPath>')
    p = ['<g clip-path="url(#win)">', rect(0, 0, w, h, 0, VIEW), rect(0, 0, w, 54, 0, HEADER),
         rect(0, 54, 196, h, 0, WINDOW), rect(752, 54, 328, h, 0, WINDOW), "</g>",
         line("M0 54H1080M196 54V464M752 54V464", LINE, 1),
         # toolbar
         line("M30 19l-8 8 8 8M58 19l8 8-8 8"), rect(88, 10, 620, 34, 5, VIEW, f'stroke="{LINE}"'),
         icon("dolphin", 95, 14, 26), text(130, 34, "Pictures", 19, MUTED), line("M218 22l5 5-5 5", MUTED),
         text(234, 34, "Theme screenshots", 19, TEXT, 'font-weight="bold"'),
         '<circle cx="732" cy="25" r="7" fill="none" stroke="#fcfcfc" stroke-width="2"/>', line("M737 30l6 6"),
         text(870, 34, "Dolphin", 18, TEXT, 'text-anchor="middle"'),
         line("M984 25l5 5 5-5M1014 29l5-5 5 5"), f'<circle cx="1052" cy="27" r="11" fill="{TEXT}"/>',
         line("M1048 23l8 8m0-8l-8 8", HEADER),
         # places
         text(20, 86, "Places", 16, MUTED), rect(8, 136, 180, 36, 5, BLUE, f'fill-opacity=".3" stroke="{BLUE}"')]
    glyphs = ["M20 112l10-9 10 9M23 110v11h14v-11", "M20 145h20v17h-20zM20 158l6-6 5 5 3-3 6 6",
              "M30 184v13m-6-6l6 6 6-6M21 202h18", "M20 226h8l3 3h9v13h-20z"]
    for i, (name, d) in enumerate(zip(["Home", "Pictures", "Downloads", "Projects"], glyphs)):
        p += [line(d, TEXT if i == 1 else "#cdd3d8"), text(54, 119 + i * 41, name, 19)]
    p += [text(20, 290, "Devices", 16, MUTED), rect(21, 306, 24, 18, 3, "none", 'stroke="#cdd3d8" stroke-width="2"'),
          line("M26 318h7M40 318h.1", "#cdd3d8"), text(54, 322, "Pictures disk", 18),
          rect(22, 338, 152, 9, 4.5, VIEW, f'stroke="{LINE}"'), rect(22, 338, 144, 9, 4.5, ORANGE, 'class="usage"'),
          text(22, 372, "0.8 GB free", 17, "#cdd3d8"),
          # screenshots
          rect(206, 64, 264, 190, 8, BLUE, f'class="hover" fill-opacity=".22" stroke="{BLUE}"')]
    shots = [("plasma.png", shot_plasma), ("niri.png", shot_niri), ("gtk.png", shot_gtk), ("flamenco.png", shot_flamenco)]
    for i, (name, draw) in enumerate(shots):
        x, y = 218 + i % 2 * 264, 76 + i // 2 * 198
        p.append(at(x, y, f'<g class="thumb" style="animation-delay:{.2 + i * .15:.2f}s"><g clip-path="url(#shot)">{draw()}</g>'
                    + rect(0, 0, TW, TH, 7, "none", 'stroke="#fff" stroke-opacity=".22"')
                    + text(TW / 2, 163, name, 19, TEXT, 'text-anchor="middle"') + "</g>"))
    # Filelight-style usage map: inner ring adds up to 95%
    cx, cy, start = 916, 206, 0
    p += [f'<circle cx="{cx}" cy="{cy}" r="82" fill="none" stroke="{VIEW}" stroke-width="28"/>']
    slices = [(.27, BLUE), (.22, PURPLE), (.18, TEAL), (.15, YELLOW), (.13, ORANGE)]
    for i, (share, c) in enumerate(slices):
        delay = f'style="animation-delay:{.4 + i * .18:.2f}s"'
        p.append(arc(cx, cy, 82, 28, start, share, c, f'class="slice" {delay}'))
        for k, (a, b) in enumerate([(0, .42), (.46, .26), (.78, .2)]):
            p.append(arc(cx, cy, 107 + k % 2 * 3, 14 + k % 2 * 6, start + a * share, b * share, c,
                         f'class="slice" opacity="{.75 - k * .15:.2f}" style="animation-delay:{1.2 + i * .12 + k * .05:.2f}s"'))
        start += share
    p += [text(cx, cy + 9, "95%", 42, TEXT, 'text-anchor="middle" font-weight="bold"'),
          text(cx, cy + 34, "full", 19, "#cdd3d8", 'text-anchor="middle"'),
          text(cx, 366, "14.2 GB of 15 GB", 25, TEXT, 'text-anchor="middle" font-weight="bold"'),
          rect(782, 390, 268, 46, 8, ORANGE, f'fill-opacity=".18" stroke="{ORANGE}"'),
          f'<g class="warn"><path d="M808 402l12 21h-24z" fill="{ORANGE}" stroke="{ORANGE}" stroke-width="3" stroke-linejoin="round"/></g>',
          line("M808 409v6M808 420v.1", VIEW, 2.5), text(832, 420, "Too many screenshots", 19),
          rect(.5, .5, w - 1, h - 1, 12, "none", f'stroke="{LINE}"')]
    return svg(w, h, "Theme screenshots in Dolphin: 14.2 of 15 GB used", css, "\n".join(p), defs)


# --------------------------------------------------------------- distros.svg

DISTROS = [("arch", "Arch Linux", "Rolling release", "#1793d1", "#5cc8ff"),
           ("debian", "Debian", "Rock solid", "#a80030", "#ff829b"),
           ("fedora", "Fedora", "Leading edge", "#294172", "#6db7ea")]


def distros():
    css = """
  .bob { animation: bob 4s ease-in-out infinite; }
  .ghost { animation: ghost 14s ease-in-out infinite alternate; }
  .sheen { animation: sheen 8s ease-in-out infinite backwards; }
  @keyframes bob { 50% { transform: translateY(-6px); } }
  @keyframes ghost { from { transform: translate(8px, 6px) rotate(-3deg); } to { transform: translate(-10px, -6px) rotate(4deg); } }
  @keyframes sheen { from { transform: translateX(0); } 30%, 100% { transform: translateX(560px); } }
"""
    defs = '<clipPath id="card"><rect width="346" height="136" rx="12"/></clipPath>'
    body = []
    for i, (key, name, tag, dark, light) in enumerate(DISTROS):
        defs += (f'<linearGradient id="c{i}" x2="1" y2=".6"><stop stop-color="{dark}"/><stop offset=".85" stop-color="{WINDOW}"/></linearGradient>')
        body.append(at(i * 367, 0, "".join([
            '<g clip-path="url(#card)">', rect(0, 0, 346, 136, 0, f"url(#c{i})"),
            f'<g class="ghost" style="transform-origin:290px 70px">{logo(key, 220, 0, 140, light, 'opacity=".13"')}</g>',
            f'<path class="sheen" style="animation-delay:{i * .5}s" d="M-130 0h60l-50 136h-60z" fill="#fff" opacity=".1"/></g>',
            rect(20, 28, 80, 80, 18, VIEW, 'fill-opacity=".75"'),
            f'<g class="bob" style="animation-delay:-{i * 1.3:.1f}s">{logo(key, 36, 44, 48, light)}</g>',
            text(118, 66, name, 31, TEXT, 'font-weight="bold"'), text(119, 97, tag, 21, "#d5dade"),
            rect(.5, .5, 345, 135, 12, "none", f'stroke="{light}" stroke-opacity=".35"')])))
    return svg(1080, 136, "Arch Linux, Debian and Fedora", css, "\n".join(body), defs)


if __name__ == "__main__":
    for make in (header, workspace, stacked, storage, distros):
        (OUT / f"{make.__name__}.svg").write_text(make())
