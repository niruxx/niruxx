#!/usr/bin/env python3
"""Generate the animated Plasma 6 / Breeze Dark SVGs used in the profile README.

Usage: python3 assets/plasma/generate.py
Edit the text below, rerun, and commit the SVGs. tux.svg is an input, not an output.

Every animation starts from a hidden state and ends on the drawn one, so readers
with reduced motion (or a renderer without CSS animation) see the finished frame.
"""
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
<defs>{defs}</defs>
{body}
</svg>
'''


def window(w, h, title, body):
    """A Breeze window: centred title, minimise / maximise / close on the right."""
    return "\n".join([
        rect(0, 0, w, h, 10, VIEW),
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


# 44px Breeze-style application icons, drawn around a 0..44 box
def tile(c1, glyph):
    return rect(0, 0, 44, 44, 9, c1) + rect(0, 40, 44, 4, 2, "#000", 'opacity=".22"') + glyph


ICONS = {
    "konsole": tile("#31363b", line("M11 14l8 8-8 8m12 0h10", TEXT, 3)),
    "dolphin": ('<path d="M3 9q0-4 4-4h10l5 5h15q4 0 4 4v22H3z" fill="#1d7fb8"/>'
                '<rect x="3" y="15" width="38" height="24" rx="4" fill="#3daee9"/>'
                '<path d="M16 32h12" stroke="#fff" stroke-width="3" stroke-linecap="round"/>'),
    "web": tile(BLUE, line("M16 14l-8 8 8 8M28 14l8 8-8 8M25 11l-6 22", "#fff", 3)),
    "design": tile(PURPLE, line("M10 34l3-10L29 8l7 7-16 16zM25 12l7 7", "#fff", 3)),
    "audio": tile(ORANGE, line("M17 31V13l16-3v18", "#fff", 3)
                  + '<circle cx="13" cy="31" r="4.5" fill="#fff"/><circle cx="29" cy="28" r="4.5" fill="#fff"/>'),
}


def icon(name, x, y, size=44):
    return f'<g transform="translate({x} {y}) scale({size / 44:.3f})">{ICONS[name]}</g>'


# ---------------------------------------------------------------- header.svg

def header():
    w, h = 1080, 520
    css = '''
  .window { transform-origin: 288px 164px; animation: open .45s cubic-bezier(.2,.9,.3,1) .5s backwards; }
  .panel { animation: rise .6s cubic-bezier(.2,.9,.3,1) backwards; }
  .key { animation: show .01s linear backwards; }
  .reply { animation: settle .4s ease-out 1.9s backwards; }
  .again { animation: show .01s linear 2.3s backwards; }
  .cursor { animation: blink 1.1s step-end infinite; }
  .running { transform-origin: 196px 0; animation: grow .3s ease-out .6s backwards; }
  .fold { animation: sway 18s ease-in-out infinite alternate; }
  .fold.b { animation-duration: 24s; animation-direction: alternate-reverse; }
  .bar { transform-origin: 0 38px; animation: meter .7s ease-in-out infinite alternate; }
  .track { transform-origin: 392px 0; animation: play 60s linear infinite; }
  @keyframes open { from { opacity: 0; transform: scale(.88); } }
  @keyframes rise { from { transform: translateY(90px); } }
  @keyframes show { from { opacity: 0; } }
  @keyframes settle { from { opacity: 0; transform: translateY(8px); } }
  @keyframes blink { 55% { opacity: 0; } }
  @keyframes grow { from { transform: scaleX(0); } }
  @keyframes sway { from { transform: translate(-22px, 12px); } to { transform: translate(22px, -12px); } }
  @keyframes meter { from { transform: scaleY(.35); } }
  @keyframes play { from { transform: scaleX(0); } }
'''
    grads = [("sky", "#101c3a", "#3c2a6b"), ("f1", "#5a3fa3", "#23306f"), ("f2", "#2f7fd0", "#28378a"),
             ("f3", "#3daee9", "#2456a6"), ("f4", "#1a3b78", "#0e1b3b")]
    defs = "".join(f'<linearGradient id="{i}" x2="1" y2="1"><stop stop-color="{a}"/>'
                   f'<stop offset="1" stop-color="{b}"/></linearGradient>' for i, a, b in grads)
    defs += f'<clipPath id="screen"><rect width="{w}" height="{h}" rx="16"/></clipPath>'

    wallpaper = "".join([
        rect(0, 0, w, h, 0, "url(#sky)"),
        '<circle cx="872" cy="150" r="112" fill="#f3a6c8" opacity=".32"/>',
        '<path class="fold" d="M-40 330L250 90 520 300 800 60 1130 270V560H-40Z" fill="url(#f1)" opacity=".75"/>',
        '<path class="fold b" d="M-40 420L210 270 470 400 770 190 1130 380V560H-40Z" fill="url(#f2)" opacity=".8"/>',
        '<path class="fold" d="M-40 500L330 340 610 470 900 300 1130 430V560H-40Z" fill="url(#f3)" opacity=".7"/>',
        '<path class="fold b" d="M-40 540L300 440 640 500 1130 400V570H-40Z" fill="url(#f4)"/>',
    ])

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
    body = "\n".join([
        '<g clip-path="url(#screen)">', wallpaper, tux,
        at(36, 36, '<g class="window">'
           + rect(-4, 2, 584, 334, 14, "#000", 'opacity=".25"') + terminal + "</g>"),
        at(12, 448, f'<g class="panel">{panel}</g>'), "</g>",
    ])
    return svg(w, h, "niruxxdaboi’s Plasma 6 desktop", css, body, defs)


# ------------------------------------------------ workspace.svg / stacked.svg

PANE_CSS = '''
  .key { animation: show .01s linear backwards; }
  .row { animation: settle .35s ease-out backwards; }
  .hover { animation: roam 12s cubic-bezier(.4,0,.2,1) infinite; }
  @keyframes show { from { opacity: 0; } }
  @keyframes settle { from { opacity: 0; transform: translateY(8px); } }
  @keyframes roam {
    0%, 20%, 100% { transform: translate(0, 0); }
    25%, 45% { transform: translate(170px, 0); }
    50%, 70% { transform: translate(170px, 98px); }
    75%, 95% { transform: translate(0, 98px); }
  }
'''

FETCH = [("OS", "Arch Linux"), ("DE", "KDE Plasma 6"), ("WM", "KWin"), ("Shell", "Zsh"), ("Web", "HTML + CSS")]
APPS = [("konsole", "Scripts", "Bash · Zsh"), ("design", "Design", "UI · UX"),
        ("audio", "Audio", "Late loops"), ("web", "Web", "HTML · CSS")]
SIDEBAR = ["Favorites", "All apps", "Internet", "Graphics", "System"]


def fastfetch():
    rows = [prompt(26, 82, 23), typed(82, 82, "fastfetch", 23, .4)]
    for i, (key, value) in enumerate(FETCH):
        y = 124 + i * 36
        rows.append(f'<g class="row" style="animation-delay:{1.4 + i * .1:.1f}s">'
                    + mono(28, y, key, 25, BLUE) + mono(164, y, value, 25) + "</g>")
    for i, c in enumerate([RED, ORANGE, YELLOW, GREEN, TEAL, BLUE, PURPLE, TEXT]):
        rows.append(rect(28 + i * 44, 295, 44, 16, 0, c, f'class="row" style="animation-delay:{1.9 + i * .06:.2f}s"'))
    return window(514, 328, "~ : fastfetch — Konsole", "".join(rows))


def kickoff():
    p = [rect(.5, .5, 513, 327, 10, WINDOW, f'stroke="{LINE}"'),
         f'<circle cx="38" cy="35" r="21" fill="{BLUE}"/>',
         text(38, 43, "n", 25, "#fff", 'text-anchor="middle" font-weight="bold"'),
         text(70, 42, "niruxxdaboi", 21, TEXT, 'font-weight="bold"'),
         rect(222, 16, 276, 38, 5, VIEW, f'stroke="{BLUE}"'),
         '<circle cx="241" cy="33" r="6" fill="none" stroke="#a9b1b8" stroke-width="2"/>',
         line("M246 38l5 5", MUTED), text(262, 42, "Search…", 19, MUTED),
         rect(1, 69, 512, 1, 0, LINE), rect(152, 70, 1, 210, 0, LINE), rect(1, 280, 512, 1, 0, LINE),
         rect(8, 77, 137, 36, 5, BLUE, f'fill-opacity=".3" stroke="{BLUE}"')]
    p += [text(20, 101 + i * 40, name, 19) for i, name in enumerate(SIDEBAR)]
    p.append(rect(162, 79, 166, 94, 6, BLUE, f'class="hover" fill-opacity=".26" stroke="{BLUE}"'))
    for i, (ic, name, sub) in enumerate(APPS):
        x, y = 162 + i % 2 * 170, 79 + i // 2 * 98
        p += [icon(ic, x + 61, y + 4, 40), text(x + 83, y + 64, name, 19, TEXT, 'text-anchor="middle" font-weight="bold"'),
              text(x + 83, y + 85, sub, 17, "#cdd3d8", 'text-anchor="middle"')]
    p += [rect(14, 281, 122, 3, 0, BLUE), text(20, 311, "Flamenco Shell", 18),
          line("M430 296v-2a6 6 0 0 1 12 0v4m-15 0h18v14h-18z"),
          line("M480 293v9m-6-6a10 10 0 1 0 12 0", RED)]
    return "".join(p)


def workspace():
    body = rect(0, 0, 1080, 364, 16, "#17243f") + at(18, 18, fastfetch()) + at(548, 18, kickoff())
    return svg(1080, 364, "fastfetch in Konsole beside the Kickoff launcher", PANE_CSS, body)


def stacked():
    body = rect(0, 0, 548, 706, 16, "#17243f") + at(17, 17, fastfetch()) + at(17, 361, kickoff())
    return svg(548, 706, "fastfetch in Konsole above the Kickoff launcher", PANE_CSS, body)


# --------------------------------------------------------------- storage.svg

def storage():
    css = '''
  .usage { transform-origin: 426px 0; animation: fill 1.3s cubic-bezier(.3,.8,.3,1) .2s backwards; }
  @keyframes fill { from { transform: scaleX(0); } }
'''
    body = "".join([
        rect(.5, .5, 1079, 95, 12, WINDOW, f'stroke="{LINE}"'),
        icon("dolphin", 24, 22, 52),
        text(96, 57, "Theme screenshots", 26, TEXT, 'font-weight="bold"'),
        rect(426, 41, 358, 14, 7, VIEW, f'stroke="{LINE}"'),
        rect(426, 41, 339, 14, 7, ORANGE, 'class="usage"'),
        text(808, 57, "14.2 / 15 GB  ·  95%", 23, "#d5dade"),
    ])
    return svg(1080, 96, "Theme screenshots: 14.2 of 15 GB used", css, body)


if __name__ == "__main__":
    for make in (header, workspace, stacked, storage):
        (OUT / f"{make.__name__}.svg").write_text(make())
