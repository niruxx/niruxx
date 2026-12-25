#!/usr/bin/env python3
"""Draw live GitHub stats as a Plasma System Monitor window.

Usage: python3 assets/plasma/stats.py [username]
Writes stats.svg and stats-stacked.svg. .github/workflows/stats.yml runs it daily.

Only public data is read. GITHUB_TOKEN is optional and just raises the rate limit.
If any request fails the script stops before writing, so the last good images stay.
"""
import json
import os
import re
import sys
from concurrent.futures import ThreadPoolExecutor
from datetime import date, datetime, timedelta, timezone
from math import pi
from urllib.parse import quote
from urllib.request import Request, urlopen

sys.dont_write_bytecode = True
from generate import (BLUE, GREEN, LINE, MUTED, ORANGE, OUT, PURPLE, RED, TEAL, TEXT, VIEW, WINDOW, YELLOW,
                      at, gradient, line, rect, svg, text, window)

USER = sys.argv[1] if len(sys.argv) > 1 else "niruxx"
SOFT = "#cdd3d8"
LANG_COLORS = [BLUE, PURPLE, TEAL, YELLOW, ORANGE, "#7f8c8d"]


# --------------------------------------------------------------------- data

def fetch(url):
    headers = {"User-Agent": "profile-readme-stats"}
    if url.startswith("https://api.github.com/") and os.environ.get("GITHUB_TOKEN"):
        headers["Authorization"] = "Bearer " + os.environ["GITHUB_TOKEN"]
    with urlopen(Request(url, headers=headers), timeout=30) as r:
        return r.read().decode()


def api(path):
    return json.loads(fetch("https://api.github.com/" + path))


def year_of_days(year):
    """{date: contributions} from the public calendar on the profile page."""
    page = fetch(f"https://github.com/users/{USER}/contributions?from={year}-01-01&to={year}-12-31")
    ids = {}
    for cell in re.findall(r"<td[^>]*data-date[^>]*>", page):
        ids[re.search(r'\bid="([^"]+)"', cell)[1]] = date.fromisoformat(re.search(r'data-date="([^"]+)"', cell)[1])
    days = {}
    for cell, tip in re.findall(r'<tool-tip[^>]*\bfor="([^"]+)"[^>]*>([^<]*)', page):
        if cell in ids:
            count = re.match(r"\s*([\d,]+) contribution", tip)
            days[ids[cell]] = int(count[1].replace(",", "")) if count else 0
    if len(days) < 360:
        raise SystemExit(f"Could not read the {year} contribution calendar ({len(days)} days); images left as they were.")
    return days


def streaks(days):
    """((length, first, last) current, same for longest). A quiet today does not end a streak."""
    best = run = (0, None, None)
    last = max(days)
    for day in sorted(days):
        if days[day]:
            run = (run[0] + 1, run[1] or day, day)
            best = max(best, run, key=lambda s: s[0])
        elif day != last:
            run = (0, None, None)
    return run, best


def collect():
    today = datetime.now(timezone.utc).date()
    joined = date.fromisoformat(api(f"users/{USER}")["created_at"][:10])
    with ThreadPoolExecutor(4) as pool:
        years = pool.map(year_of_days, range(joined.year, today.year + 1))
        days = {d: n for y in years for d, n in y.items() if joined <= d <= today}
        repos, page = [], 1
        while batch := api(f"users/{USER}/repos?per_page=100&page={page}"):
            repos += batch
            page += 1
        own = [r for r in repos if not r["fork"]]
        sizes = {}
        for langs in pool.map(lambda r: api(f"repos/{USER}/{quote(r['name'])}/languages"), own):
            for name, size in langs.items():
                sizes[name] = sizes.get(name, 0) + size

    def count(kind, query):
        return api(f"search/{kind}?per_page=1&q={quote(query)}")["total_count"]

    now, best = streaks(days)
    weeks = [sum(days.get(today - timedelta(w * 7 + d), 0) for d in range(7)) for w in range(51, -1, -1)]
    return {
        "total": sum(days.values()), "since": min((d for d, n in days.items() if n), default=joined),
        "current": now, "longest": best, "weeks": weeks,
        "languages": sorted(sizes.items(), key=lambda s: -s[1]),
        "rows": [("commit", "Commits", count("commits", f"author:{USER}"), BLUE),
                 ("pull", "Pull requests", count("issues", f"author:{USER} type:pr"), PURPLE),
                 ("issue", "Issues", count("issues", f"author:{USER} type:issue"), GREEN),
                 ("star", "Stars earned", sum(r["stargazers_count"] for r in own), YELLOW),
                 ("repo", "Repositories", len(own), ORANGE)],
    }


# ------------------------------------------------------------------ drawing

CSS = """
  .card { animation: arrive .5s cubic-bezier(.2,.9,.3,1) backwards; }
  .plot { animation: draw 2.2s ease-in-out .4s backwards; }
  .area { animation: show 1s ease-out 1.8s backwards; }
  .pulse { transform-box: fill-box; transform-origin: center; animation: pulse 2s ease-out infinite; }
  .ring { animation: sweep 1.4s cubic-bezier(.3,.8,.3,1) .5s backwards; }
  .flame { transform-box: fill-box; transform-origin: 50% 100%; animation: flicker 1.1s ease-in-out infinite alternate; }
  .inner { animation-duration: .7s; }
  .shine { animation: glint 5s ease-in-out infinite; }
  .slice { animation: show .35s ease-out backwards; }
  .fill { transform-box: fill-box; transform-origin: 0 50%; animation: grow 1s cubic-bezier(.3,.8,.3,1) backwards; }
  @keyframes arrive { from { opacity: 0; transform: translateY(14px); } }
  @keyframes draw { from { stroke-dashoffset: 3000; } }
  @keyframes show { from { opacity: 0; } }
  @keyframes pulse { from { transform: scale(1); opacity: .7; } to { transform: scale(3.2); opacity: 0; } }
  @keyframes sweep { from { stroke-dasharray: 0 999; } }
  @keyframes flicker { from { transform: scale(1.05, .94) skewX(-2deg); } to { transform: scale(.96, 1.07) skewX(3deg); } }
  @keyframes glint { 0%, 60%, 100% { opacity: .25; } 75% { opacity: .9; } }
  @keyframes grow { from { transform: scaleX(0); } }
"""

GLYPHS = {
    "commit": '<circle cx="12" cy="12" r="4"/><path d="M2 12h6M16 12h6"/>',
    "pull": '<circle cx="6" cy="5" r="2.500"/><circle cx="6" cy="19" r="2.500"/><circle cx="18" cy="19" r="2.500"/><path d="M6 7.500v9M18 16.500V9q0-4-4-4h-2m3-3l-3 3 3 3"/>',
    "issue": '<circle cx="12" cy="12" r="9"/><path d="M12 7v6M12 16.500v.1"/>',
    "star": '<path d="M12 3l2.800 5.800 6.200.9-4.500 4.400 1.100 6.300-5.600-3-5.600 3 1.100-6.300L3 9.700l6.200-.9z"/>',
    "repo": '<path d="M5 4q0-2 2-2h12v20H7q-2 0-2-2zM5 18q0-2 2-2h12M10 6h5"/>',
}


def card(w, h, title, body, delay):
    return (f'<g class="card" style="animation-delay:{delay}s">' + rect(.5, .5, w - 1, h - 1, 8, WINDOW, f'stroke="{LINE}"')
            + text(18, 31, title, 19, TEXT, 'font-weight="bold"') + body + "</g>")


def day(d):
    return f"{d:%b} {d.day}"


def span(streak):
    length, first, last = streak
    if not length:
        return "Ready for a new one"
    if first.year != last.year:
        return f"{day(first)} ’{first:%y} – {day(last)} ’{last:%y}"
    this_year = last.year == datetime.now(timezone.utc).year
    dates = day(first) if length == 1 else f"{day(first)} – {day(last)}"
    return dates if this_year else f"{dates}, {last.year}"


def total_card(d, w, delay):
    left, right, top, bottom = 18, w - 26, 112, 184
    peak = max(max(d["weeks"]), 1)
    pts = [(left + i * (right - left) / (len(d["weeks"]) - 1), bottom - n / peak * (bottom - top))
           for i, n in enumerate(d["weeks"])]
    path = "M" + "L".join(f"{x:.1f} {y:.1f}" for x, y in pts)
    x, y = pts[-1]
    body = "".join([
        text(18, 84, f'{d["total"]:,}', 48, TEXT, 'font-weight="bold"'),
        text(w - 18, 31, f'since {d["since"]:%b %Y}', 17, SOFT, 'text-anchor="end"'),
        text(w - 18, 82, f'busiest week: {peak:,}', 17, SOFT, 'text-anchor="end"'),
        "".join(line(f"M{left} {gy}H{right}", LINE, 1, 'stroke-dasharray="2 5"') for gy in (top, (top + bottom) // 2, bottom)),
        f'<path class="area" d="{path}V{bottom}H{left}Z" fill="url(#plot)"/>',
        line(path, BLUE, 2.5, 'class="plot" stroke-dasharray="3000"'),
        f'<circle class="pulse" cx="{x:.1f}" cy="{y:.1f}" r="5" fill="{BLUE}"/><circle cx="{x:.1f}" cy="{y:.1f}" r="5" fill="#fff"/>',
        text(left, 205, "12 months ago", 15, MUTED), text(right, 205, "this week", 15, MUTED, 'text-anchor="end"'),
    ])
    return card(w, 214, "Total contributions", body, delay)


FLAME = ('<path class="flame" d="M0 -24C3 -12 15 -8 15 6A15 15 0 0 1 -15 6C-15 -1 -10 -4 -9 -11C-5 -9 -3 -7 -2 -4C1 -9 2 -16 0 -24Z" fill="url(#fire)"/>'
         '<path class="flame inner" d="M1 -4C3 2 8 4 8 11A8 8 0 0 1 -8 11C-8 6 -2 4 1 -4Z" fill="#ffe08a"/>')
TROPHY = ('<path d="M-13 -16H-20Q-20 -1 -9 0M13 -16H20Q20 -1 9 0" fill="none" stroke="#d99a20" stroke-width="3.500"/>'
          '<path d="M-13 -20H13V-6Q13 7 0 8Q-13 7 -13 -6Z" fill="url(#gold)"/>'
          '<path d="M-2.500 7h5v8h-5zM-10 15h20v5h-20z" fill="#d99a20"/>'
          '<path class="shine" d="M-7 -15V-6" stroke="#fff" stroke-width="3" stroke-linecap="round" opacity=".6"/>')


def streak_card(title, streak, share, color, emblem, w, delay):
    r, cx = 46, 66
    c = 2 * pi * r
    arc = (f'<circle class="ring" cx="{cx}" cy="102" r="{r}" fill="none" stroke="{color}" stroke-width="9" stroke-linecap="round" '
           f'stroke-dasharray="{share * c:.1f} 999" transform="rotate(-90 {cx} 102)"/>') if share else ""
    body = "".join([
        f'<circle cx="{cx}" cy="102" r="{r}" fill="none" stroke="{VIEW}" stroke-width="9"/>', arc, at(cx, 104, emblem),
        text(130, 112, f"{streak[0]:,}", 48, TEXT, 'font-weight="bold"'),
        text(131, 138, "day" if streak[0] == 1 else "days", 19, SOFT),
        text(w / 2, 190, span(streak), 17, SOFT, 'text-anchor="middle"'),
    ])
    return card(w, 214, title, body, delay)


def activity_card(d, w, delay):
    body = ""
    for i, (glyph, label, n, color) in enumerate(d["rows"]):
        y = 48 + i * 39
        if i % 2 == 0:
            body += rect(8, y, w - 16, 38, 5, VIEW, 'opacity=".55"')
        body += (f'<g transform="translate(20 {y + 7})" fill="none" stroke="{color}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{GLYPHS[glyph]}</g>'
                 + text(58, y + 26, label, 20) + text(w - 22, y + 27, f"{n:,}", 22, TEXT, 'text-anchor="end" font-weight="bold"'))
    return card(w, 252, "GitHub activity", body, delay)


def language_card(d, w, delay):
    langs = d["languages"]
    total = sum(n for _, n in langs) or 1
    shown = langs if len(langs) <= 6 else langs[:5] + [("Other", sum(n for _, n in langs[5:]))]
    cx, cy, r = 104, 146, 66
    c, start = 2 * pi * r, 0
    body = f'<circle cx="{cx}" cy="{cy}" r="{r}" fill="none" stroke="{VIEW}" stroke-width="26"/>'
    bar_x = 200
    for i, ((name, size), color) in enumerate(zip(shown, LANG_COLORS)):
        share = size / total
        y = 66 + i * 33
        body += (f'<circle class="slice" style="animation-delay:{.6 + i * .16:.2f}s" cx="{cx}" cy="{cy}" r="{r}" fill="none" stroke="{color}" '
                 f'stroke-width="26" stroke-dasharray="{max(share * c - 2, .5):.1f} 999" transform="rotate({start * 360 - 90:.1f} {cx} {cy})"/>'
                 + text(bar_x, y, name, 18) + text(w - 20, y, f"{share:.1%}", 18, SOFT, 'text-anchor="end"')
                 + rect(bar_x, y + 8, w - 20 - bar_x, 5, 2.5, VIEW)
                 + rect(bar_x, y + 8, round(max(share * (w - 20 - bar_x), 5), 1), 5, 2.5, color,
                        f'class="fill" style="animation-delay:{.6 + i * .12:.2f}s"'))
        start += share
    body += (text(cx, cy + 6, str(len(langs)), 32, TEXT, 'text-anchor="middle" font-weight="bold"')
             + text(cx, cy + 27, "languages", 15, SOFT, 'text-anchor="middle"'))
    return card(w, 252, "Most used languages", body, delay)


def draw(d, w, h, spots):
    share = d["current"][0] / d["longest"][0] if d["longest"][0] else 0
    (a, aw), (b, bw), (c, cw), (e, ew), (f, fw) = spots
    body = "".join([
        at(*a, total_card(d, aw, .1)),
        at(*b, streak_card("Current streak", d["current"], share, ORANGE, FLAME, bw, .2)),
        at(*c, streak_card("Longest streak", d["longest"], 1 if d["longest"][0] else 0, YELLOW, TROPHY, cw, .3)),
        at(*e, activity_card(d, ew, .4)), at(*f, language_card(d, fw, .5)),
    ])
    defs = (f'<linearGradient id="plot" x2="0" y2="1"><stop stop-color="{BLUE}" stop-opacity=".5"/><stop offset="1" stop-color="{BLUE}" stop-opacity=".03"/></linearGradient>'
            + gradient("fire", "#ffb03b", RED) + gradient("gold", "#ffe08a", "#f0a92e"))
    title = (f'GitHub stats: {d["total"]:,} contributions, current streak {d["current"][0]} days, longest streak {d["longest"][0]} days')
    return svg(w, h, title, CSS, window(w, h, "GitHub — System Monitor", body), defs)


if __name__ == "__main__":
    data = collect()
    wide = draw(data, 1080, 550, [((16, 58), 500), ((528, 58), 262), ((802, 58), 262), ((16, 284), 500), ((528, 284), 536)])
    tall = draw(data, 548, 1040, [((16, 58), 516), ((16, 284), 252), ((280, 284), 252), ((16, 510), 516), ((16, 774), 516)])
    (OUT / "stats.svg").write_text(wide)
    (OUT / "stats-stacked.svg").write_text(tall)
    print({k: v for k, v in data.items() if k != "weeks"})
