#!/usr/bin/env python3
"""Generate the fixture scenarios used by the Cadence GUI (fixture mode) and by the core's
contract tests.

Every scenario directory contains `dashboard.json` (contract section 6, `engine` = EngineOutput of
crates/cld-engine/src/types.rs, verbatim field names) and one file per `cld api` method
(contract section 7). Methods whose answer depends on an argument also get variant files named
`<method>.<value>.json` (e.g. `breakdown.project.json`, `forecast-log.<window_end>.json`); the
GUI looks for the variant first, then `<method>.json`.

`day-set` is a write: in fixture mode the GUI answers it with `day-set.json` and then shows the
canned week `dashboard.<mode>.json` of the requested mode (the same scenario recomputed with the
weekend "à fond", with three days "absent", or with every day normal again; when that file does
not exist the canned week is `dashboard.json` itself). Those files are complete dashboards too.

All data is synthetic (no user data). Deterministic: same output on every run.

    python3 fixtures/gen.py            # writes fixtures/<scenario>/*.json next to this script
"""
from __future__ import annotations

from decimal import ROUND_HALF_UP, Decimal

import json
import math
import random
from pathlib import Path

HERE = Path(__file__).resolve().parent
H = 3600
W = 7 * 24 * H
WINDOW_END = 1795118400          # Thu 2026-11-19 20:00 UTC
WINDOW_START = WINDOW_END - W    # Thu 2026-11-12 20:00 UTC
UTC_OFFSET = 3600                # Europe/Paris in November (CET)
FAMILIES = ["fable", "opus", "sonnet", "haiku", "other"]
PTS_PER_USD = 0.1
LIVE_PPH = [2.4, 1.3, 0.8, 4.6, 0.3]   # points per hour of the live sessions
LIVE_NL = 0.6                          # non-local points per hour
INTENSE_FACTOR = 2.0                   # hour weight of a day marked "à fond" (EngineConfig.intense_factor)
AWAY_FACTOR = 0.05                     # hour weight of a day marked "absent" (EngineConfig.away_factor)

FAMILY_LABEL = {"fable": "Fable", "opus": "Opus", "sonnet": "Sonnet", "haiku": "Haiku", "other": "Autre"}
EFFORT_LABEL = {"low": "faible", "medium": "moyen", "high": "élevé", "xhigh": "très élevé",
                "max": "max", "unknown": "inconnu"}
MODEL_IDS = {"fable": "claude-fable-5-2", "opus": "claude-opus-4-8", "sonnet": "claude-sonnet-4-9",
             "haiku": "claude-haiku-4-5", "other": "claude-other"}
PROJECTS = [("Miam", "/home/user/Dev/miam"), ("Atelier", "/home/user/Dev/atelier"),
            ("Carnet", "/home/user/Dev/carnet"), ("Site perso", "/home/user/Dev/site"),
            ("Scripts", "/home/user/Dev/scripts"), ("Thèse", "/home/user/Documents/these")]
TITLES = ["Refonte du tableau de bord", "Migration vers SQLite", "Tests de l'API recettes",
          "Correction du calendrier", "Script de sauvegarde", "Chapitre 3 : relecture",
          "Nouveau thème sombre", "Optimisation des requêtes", "Export PDF", "Revue de code",
          "Flotte d'agents : audit", "Documentation utilisateur"]
ENTRYPOINTS = ["claude-desktop", "cli", "sdk-ts", "claude-vscode"]
WEEKDAYS_FR = ["lundi", "mardi", "mercredi", "jeudi", "vendredi", "samedi", "dimanche"]
WEEKDAYS_SHORT = ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."]
MONTHS_SHORT = ["janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.",
                "oct.", "nov.", "déc."]


# ------------------------------------------------------------------------------------------------
# small helpers
# ------------------------------------------------------------------------------------------------

def r1(x: float) -> float:
    return round(float(x), 1)


def r2(x: float) -> float:
    return round(float(x), 2)


def r3(x: float) -> float:
    return round(float(x), 3)


def local_parts(ts: int) -> tuple[int, int, int, int, int]:
    """(weekday 0=Monday, hour, day, month, minute) in Europe/Paris (CET, fixed for November)."""
    import datetime as dt
    d = dt.datetime.fromtimestamp(ts + UTC_OFFSET, tz=dt.timezone.utc)
    return d.weekday(), d.hour, d.day, d.month, d.minute


def fr_abs(ts: int) -> str:
    wd, hour, day, month, minute = local_parts(ts)
    t = f"{hour} h" if minute == 0 else f"{hour} h {minute:02d}"
    return f"{WEEKDAYS_SHORT[wd]} {day} {MONTHS_SHORT[month - 1]} à {t}"


def fr_rel(seconds: int) -> str:
    seconds = max(0, seconds)
    d, rem = divmod(seconds, 86400)
    h, rem = divmod(rem, 3600)
    m = rem // 60
    if d:
        return f"dans {d} j {h} h"
    if h:
        return f"dans {h} h {m:02d}" if m else f"dans {h} h"
    return f"dans {m} min"


def fr_num(x: float, nd: int = 0) -> str:
    # Round half away from zero, like the app's formatter (Python's format rounds half to even).
    q = Decimal(1).scaleb(-nd)
    s = str(Decimal(repr(x)).quantize(q, rounding=ROUND_HALF_UP))
    return s.replace(".", ",")


def fr_amount(x: float) -> str:
    """Engine wording for an amount of points: "12", "6,5", "7" (fmt_fr::amount)."""
    if abs(x) >= 9.95:
        return fr_num(x)
    s = fr_num(x, 1)
    return s[:-2] if s.endswith(",0") else s


def fr_points(x: float) -> str:
    return f"{fr_amount(x)} {'point' if abs(x) < 1.95 else 'points'}"


def fr_list(names: list[str]) -> str:
    return names[0] if len(names) == 1 else ", ".join(names[:-1]) + " et " + names[-1]


def fr_pct(x: float) -> str:
    """Engine wording for a demand: "plus de 200 %" above 200."""
    return "plus de 200 %" if x > 200 else f"{fr_num(x)} %"


def rhythm(hour_ts: int) -> float:
    """Habitual intensity of one clock hour (arbitrary units)."""
    wd, hour, *_ = local_parts(hour_ts)
    if hour < 2:
        base = 0.7
    elif hour < 8:
        base = 0.04
    elif hour < 10:
        base = 0.35
    elif hour < 13:
        base = 0.8
    elif hour < 14:
        base = 0.5
    elif hour < 19:
        base = 1.0
    elif hour < 20:
        base = 0.6
    else:
        base = 1.15
    if wd >= 5:
        base *= 1.35
    elif 8 <= hour < 17:
        base *= 0.55   # busy daytime (classes)
    return base


def window_hours(start: int) -> list[int]:
    return [start + i * H for i in range(168)]


# ------------------------------------------------------------------------------------------------
# scenario parameters
# ------------------------------------------------------------------------------------------------

SCENARIOS = {
    # `grants` = limit resets the user holds: (kind, hours from the window end to the expiry, or None
    # when unknown). Here one weekly reset that outlives the week: nothing to do with it yet.
    "on_track": dict(elapsed_h=90.3, used=56.2, p10=86.0, p50=94.0, p90=102.5, p_hit=0.16,
                     fable_ratio=0.88, live=3, regime="busy", hist="normal",
                     tone="ok", code="on_track", plan="keep", fable_est=False,
                     grants=[("weekly", 240)]),
    "will_hit": dict(elapsed_h=62.4, used=58.2, p10=104.0, p50=118.0, p90=133.0, p_hit=0.93,
                     fable_ratio=1.12, live=5, regime="free", hist="heavy",
                     tone="danger", code="will_hit", plan="keep", fable_est=True),
    # The week the real data showed: 46 % burned in three hours by a fleet of agents, demand
    # projected far above 100 (exercises the clamped chart axis and the "100 % atteint" gauge).
    "overshoot": dict(elapsed_h=3.2, used=46.0, p10=113.0, p50=160.0, p90=283.0, p_hit=0.97,
                      fable_ratio=1.05, live=5, regime="busy", hist="normal",
                      tone="danger", code="will_hit", plan="keep", fable_est=False),
    "under_use": dict(elapsed_h=100.6, used=27.6, p10=47.0, p50=56.0, p90=68.0, p_hit=0.0,
                      fable_ratio=0.7, live=1, regime="busy", hist="light",
                      tone="opportunity", code="under_use", plan="downgrade", fable_est=True),
    # Ten hours before the weekly reset, with a Fable reset that expires four hours before it:
    # it is used now or lost.
    "burn_before_reset": dict(elapsed_h=158.2, used=70.8, p10=73.5, p50=76.0, p90=80.5, p_hit=0.0,
                              fable_ratio=0.95, live=2, regime="normal", hist="normal",
                              tone="opportunity", code="burn_before_reset", plan="keep",
                              fable_est=False, grants=[("scoped:fable", -4)]),
    "first_run": dict(elapsed_h=90.3, used=50.4, p10=50.4, p50=50.4, p90=50.4, p_hit=0.0,
                      fable_ratio=0.88, live=0, regime="normal", hist="none",
                      tone="info", code="no_data", plan="insufficient_data", fable_est=False),
    "stale": dict(elapsed_h=96.0, used=44.0, p10=80.0, p50=89.0, p90=99.0, p_hit=0.08,
                  fable_ratio=0.9, live=0, regime="busy", hist="normal",
                  tone="ok", code="on_track", plan="keep", fable_est=False, stale_h=6.6),
    # Day modes (the user's intent per day). `modes` = {local day of the month: "intense" | "away"};
    # p10/p50/p90 describe the usual rhythm and are then weighted by the modes, like the engine does.
    # Friday evening of a light week, the weekend marked "à fond"; today already above its budget
    # (`today_x` multiplies today's consumption), so the following days give some back.
    "push_weekend": dict(elapsed_h=21.2, used=17.4, p10=57.0, p50=66.0, p90=76.0, p_hit=0.1,
                         fable_ratio=0.9, live=2, regime="busy", hist="light",
                         tone="ok", code="on_track", plan="keep", fable_est=False,
                         modes={14: "intense", 15: "intense"}, today_x=2.3),
    # Saturday late morning of a heavy week, Monday to Wednesday marked "absent": what those days
    # would have taken is free for the weekend.
    "away_days": dict(elapsed_h=38.5, used=27.0, p10=92.0, p50=103.0, p90=118.0, p_hit=0.6,
                      fable_ratio=0.95, live=1, regime="busy", hist="normal",
                      tone="opportunity", code="under_use", plan="keep", fable_est=False,
                      modes={16: "away", 17: "away", 18: "away"}, today_x=0.9),
}

# Deliberate fill-ups (points burned on purpose in the last hours before a reset), by history
# profile: {index of the past window (0 = the most recent): points}. final_pct includes them.
HIST_FILLUPS = {
    "normal": {0: 22.0, 3: 35.0, 5: 28.0},
    "heavy": {7: 18.0},
    "light": {1: 12.0, 4: 15.0},
    "none": {},
}

HIST_FINALS = {
    "normal": [91, 100, 72, 95, 64, 88, 100, 97, 79, 86, 93, 58],
    "heavy": [100, 100, 112, 97, 100, 94, 100, 88, 100, 99, 104, 92],
    "light": [44, 38, 46, 29, 47, 33, 52, 41, 36, 45, 25, 39],
    "none": [],
}


class Gen:
    def __init__(self, name: str, p: dict, modes: dict | None = None):
        self.name = name
        self.p = p
        # Day modes of the scenario, and the ones in force. They differ only in the canned answers
        # of `day-set`, where the user has just changed a day.
        self.day_modes0 = dict(p.get("modes", {}))
        self.day_modes = dict(self.day_modes0 if modes is None else modes)
        self.rng = random.Random(hash(name) % 100003 + 7)
        self.rng = random.Random(sum(map(ord, name)) * 7919)
        self.now = int(WINDOW_START + p["elapsed_h"] * H)
        self.first_run = name == "first_run"
        self.stale = "stale_h" in p
        self.last_sample = self.now - int(p.get("stale_h", 0.07) * H)
        self.hours = window_hours(WINDOW_START)
        self.elapsed_full = int((self.now - WINDOW_START) // H)
        self.day_start = self.now - ((self.now + UTC_OFFSET - 4 * H) % 86400)   # last rollover (4 h)
        self.day_end = min(self.day_start + 86400, WINDOW_END)
        self.rh = [rhythm(h) for h in self.hours]          # usual rhythm
        self.prof = self.profile(self.day_modes)           # pace profile, day modes applied

    # --------------------------------------------------------------------------------------------
    @staticmethod
    def day_key(ts: int) -> int:
        """Local day of the month of the user's day containing `ts` (days roll over at 4 h)."""
        return local_parts(ts - 4 * H)[2]

    def profile(self, modes: dict) -> list[float]:
        """Hourly pace profile with the day modes applied (engine spec, day modes): an "away" hour
        weighs AWAY_FACTOR, an "intense" one INTENSE_FACTOR after its 8 h to 24 h hours have been
        raised to at least the mean hourly share (an intense day gets a real budget even on a day
        the user is usually inactive)."""
        mean = sum(self.rh) / len(self.rh)
        out = []
        for h, x in zip(self.hours, self.rh):
            mode = modes.get(self.day_key(h), "normal")
            if mode == "intense":
                if 8 <= local_parts(h)[1] < 24:
                    x = max(x, mean)
                x *= INTENSE_FACTOR
            elif mode == "away":
                x *= AWAY_FACTOR
            out.append(x)
        return out

    def share(self, prof: list[float], a: float, b: float) -> float:
        """Weight of a profile over [a, b), hours counted pro rata at both ends."""
        s = 0.0
        for h, x in zip(self.hours, prof):
            lo, hi = max(a, h), min(b, h + H)
            if hi > lo:
                s += x * (hi - lo) / H
        return s

    # --------------------------------------------------------------------------------------------
    def hourly_pts(self) -> list[float]:
        """Points consumed per elapsed hour (local + non-local), summing to `used`."""
        w = [rhythm(h) * (0.4 + 1.2 * self.rng.random()) for h in self.hours[: self.elapsed_full + 1]]
        if self.name == "burn_before_reset":
            # quiet week, last day busier
            w = [x * (0.6 if i < 120 else 1.3) for i, x in enumerate(w)]
        frac = (self.now - (WINDOW_START + self.elapsed_full * H)) / H
        w[-1] *= frac
        if "today_x" in self.p:
            # a day spent faster or slower than planned (exercises "dépensé sur prévu")
            w = [x * (self.p["today_x"] if h + H > self.day_start else 1.0) for h, x in zip(self.hours, w)]
        s = sum(w) or 1.0
        target = self.p["used"] if not self.stale else self.p["used"]
        return [x / s * target for x in w]

    def cumulative_at(self, pts: list[float], ts: int) -> float:
        if ts <= WINDOW_START:
            return 0.0
        if ts >= self.now:
            return sum(pts)
        i = int((ts - WINDOW_START) // H)
        done = sum(pts[:i])
        if i < len(pts):
            # the last hour is only partly elapsed: its points were consumed before `now`
            span = min(H, self.now - (WINDOW_START + i * H))
            done += pts[i] * min(1.0, ((ts - WINDOW_START) % H) / span)
        return done

    # --------------------------------------------------------------------------------------------
    def meter(self, key: str, label: str, ratio: float, pts: list[float]) -> dict:
        p = self.p
        rng = self.rng
        sample_end = self.last_sample
        actual = []
        t = WINDOW_START + 600
        while t <= sample_end:
            wd, hour, *_ = local_parts(t)
            # the desktop app was closed between 2 h and 9 h: no samples
            if not (2 <= hour < 9):
                actual.append([float(t), r1(self.cumulative_at(pts, t) * ratio)])
            t += 900
        if self.first_run:
            actual = actual[::4]
        used = actual[-1][1] if actual else 0.0
        used_est = used if self.stale else r1(self.p["used"] * ratio)
        if self.stale:
            used_est = r1(used + 0.4)
        scale = ratio
        prof, rh = self.prof, self.rh
        # Day modes weight the remaining demand hour by hour: away days lower the projection,
        # intense days raise it. k = 1 when every remaining day is normal.
        rest_usual = self.share(rh, self.now, WINDOW_END)
        k = self.share(prof, self.now, WINDOW_END) / rest_usual if rest_usual > 0 else 1.0
        p10, p50, p90 = (used_est + (p[q] * scale - used_est) * k for q in ("p10", "p50", "p90"))
        if key != "weekly_all":
            p10, p50, p90 = max(p10, used), max(p50, used), max(p90, used)
        p_hit = p["p_hit"] if key == "weekly_all" else min(1.0, p["p_hit"] * 1.1)
        if self.day_modes or self.day_modes0:
            # the scenario's own probability describes the usual rhythm: derive it from the
            # weighted quantiles instead (normal approximation)
            sigma = max(1.5, (p90 - p10) / 2.563)
            p_hit = 0.5 * (1 + math.erf((p50 - 100) / sigma / math.sqrt(2)))
            p_hit = 0.0 if p_hit < 0.005 else min(1.0, p_hit)
        # Being blocked = reaching 100 more than 2 h before the reset; same verdict as the engine
        # (forecast.rs, `outcome`).
        left_h = (WINDOW_END - self.now) / H
        p_block = p_hit * 0.97 if left_h > 2 else 0.0
        if used_est >= 99.5:
            outcome = "blocked" if left_h > 2 else "full"
        elif self.first_run:
            outcome = "unknown"
        elif p_block >= 0.5:
            outcome = "will_block"
        elif p_block >= 0.2 and left_h > 24:
            outcome = "may_block"
        else:
            outcome = "full" if p_hit >= 0.5 else "room"
        method = "none" if self.first_run else "analog"
        if key != "weekly_all" and p["fable_est"] and not self.first_run:
            # a scoped meter without history of its own: projected from the weekly meter's forecast
            method = "parent"
        if self.first_run:
            p10 = p50 = p90 = used_est
        # ideal (pace profile with the day modes) and typical (usual rhythm) curves over the window
        tot, tot_u = sum(prof), sum(rh)
        cum, cum_u, ideal, typical = 0.0, 0.0, [], []
        target = 97.0
        typ_final = (HIST_FINALS[p["hist"]] or [0])
        typ_final = sorted(typ_final)[len(typ_final) // 2] * ratio
        for h, x, xu in zip(self.hours, prof, rh):
            cum += x
            cum_u += xu
            ideal.append([float(h + H), r1(target * cum / tot)])
            typical.append([float(h + H), r1(min(100.0, typ_final * (cum_u / tot_u) ** 1.08))])
        ideal.insert(0, [float(WINDOW_START), 0.0])
        typical.insert(0, [float(WINDOW_START), 0.0])
        ideal_now = target * sum(prof[: self.elapsed_full]) / tot
        # fan from now
        fan = []
        if method != "none":
            rest = [x for x in prof[self.elapsed_full:]]
            rtot = sum(rest) or 1.0
            acc = 0.0
            fan.append([float(self.now), r1(used_est), r1(used_est), r1(used_est)])
            for i, h in enumerate(self.hours[self.elapsed_full + 1:]):
                acc += rest[i]
                f = acc / rtot
                spread = math.sqrt(f)
                fan.append([float(h), r1(used_est + (p10 - used_est) * f * (0.85 + 0.15 * spread)),
                            r1(used_est + (p50 - used_est) * f),
                            r1(used_est + (p90 - used_est) * f * (1.1 - 0.1 * spread))])
            fan.append([float(WINDOW_END), r1(p10), r1(p50), r1(p90)])
        # hit times
        hit50 = hit10 = None
        if method != "none" and p50 >= 100:
            for ts, a, b, c in fan:
                if hit10 is None and c >= 100:
                    hit10 = int(ts)
                if hit50 is None and b >= 100:
                    hit50 = int(ts)
        if method != "none" and p90 >= 100 and hit10 is None:
            for ts, a, b, c in fan:
                if c >= 100:
                    hit10 = int(ts)
                    break
        # hourly local / non-local
        hourly = []
        nl_share = 0.22 if self.name != "will_hit" else 0.31
        for i, h in enumerate(self.hours[: self.elapsed_full]):
            v = pts[i] * ratio
            nl = v * nl_share * (0.3 + 1.4 * rng.random()) if v > 0.05 else 0.0
            nl = min(nl, v)
            hourly.append([float(h), r2(v - nl), r2(nl)])
        local_tot = sum(x[1] for x in hourly)
        nl_tot = sum(x[2] for x in hourly)
        if key == "weekly_all":
            fam_share = {"fable": 0.58, "opus": 0.27, "sonnet": 0.11, "haiku": 0.03, "other": 0.01}
        else:
            fam_share = {"fable": 1.0}
        split = [{"family": f, "pts": r1(local_tot * s), "cost_usd": r2(local_tot * s / PTS_PER_USD / ratio)}
                 for f, s in fam_share.items()]
        split.append({"family": "non_local", "pts": r1(nl_tot), "cost_usd": 0.0})
        # burn
        # burn = what the live sessions consume (+ non-local), as the core computes it
        n_live = p["live"]
        live_rate = (sum(LIVE_PPH[:n_live]) * (1.25 if self.name == "will_hit" else 1.0) + LIVE_NL) if n_live else 0.0
        b15 = live_rate * ratio
        b60 = b15 * 0.82
        naive = None
        if b60 > 0:
            eta = self.now + int((100 - used_est) / b60 * H)
            if eta < WINDOW_END:
                naive = eta
        day_start, day_end = self.day_start, self.day_end
        spent_today = (self.cumulative_at(pts, self.now) - self.cumulative_at(pts, day_start)) * ratio
        pts_today = r1(spent_today)
        pts_24 = r1((self.cumulative_at(pts, self.now) - self.cumulative_at(pts, self.now - 86400)) * ratio)
        # pace
        target_pct = 97.0
        delta = used_est - ideal_now
        status = "ahead" if delta > 3 else ("behind" if delta < -3 else "on_track")
        remaining_days = max(0.2, (WINDOW_END - self.now) / 86400)
        # today_budget_pts is what can still be spent before the next rollover (engine contract),
        # not the day's whole allotment: what is left before the target, shared out by the pace
        # profile between the rest of today and the following days.
        left = max(0.0, target_pct - used_est)
        s_rest, s_fut = self.share(prof, self.now, day_end), self.share(prof, day_end, WINDOW_END)
        budget = left * s_rest / (s_rest + s_fut) if s_rest + s_fut > 0 else left
        # The plan as it stood at the day rollover: the same sharing (same day modes, like the
        # engine), from the meter at that moment. Budget against planned therefore shows what
        # today's spending has changed, and nothing else.
        left0 = max(0.0, target_pct - (used_est - spent_today))
        s0_today = self.share(prof, max(day_start, WINDOW_START), day_end)
        planned_today = left0 * s0_today / (s0_today + s_fut) if s0_today + s_fut > 0 else left0
        expected_h = remaining_days * 7.5 * k
        throttle = None
        needed = None
        if method != "none" and p50 > used_est:
            throttle = r2((target_pct - used_est) / max(0.1, p50 - used_est))
            needed = r2((target_pct - used_est) / expected_h)
        if self.name == "burn_before_reset":
            expected_h = 6.0 * k
            needed = r2((target_pct - used_est) / 10.0)
            throttle = r2((target_pct - used_est) / max(0.1, p50 - used_est))
        expected_err = None if (self.first_run or method == "parent") else r1(14.0 - 1.2 * min(8, p["elapsed_h"] / 24) * 1.3)
        n_an = 0 if self.first_run else len(HIST_FINALS[p["hist"]])
        conf = "low" if self.first_run else ("medium" if p["elapsed_h"] < 72 else "high")
        stale = self.stale
        estimated = key != "weekly_all" and p["fable_est"]
        if estimated:
            actual = []
        remaining_days = max(0.05, (WINDOW_END - self.now) / 86400)
        max_per_day = max(0.0, (target_pct - used_est) / remaining_days)
        runway_usual = r1((hit50 - self.now) / 86400) if hit50 else None
        # not defined during the first 24 hours after a reset (engine contract)
        runway_recent = None
        if (pts_24 > 0 and used_est + pts_24 * remaining_days >= 100 and key == "weekly_all"
                and self.now - WINDOW_START >= 86400):
            runway_recent = r1((100 - used_est) / pts_24)
        days = [] if self.first_run else self.day_plan(pts, ratio, used_est, p50, budget, target_pct,
                                                       left0, planned_today)
        return {
            "key": key,
            "label": label,
            "window_start": WINDOW_START,
            "window_end": WINDOW_END,
            "elapsed_frac": r3((self.now - WINDOW_START) / W),
            "used_pct": r1(used),
            "used_pct_est": r1(used_est),
            "demand_so_far": r1(used_est),
            "last_reset_ts": WINDOW_START,
            "estimated": estimated,
            "last_sample_ts": 0 if estimated else int(sample_end),
            "stale": stale,
            "burn": {
                "pts_per_h_15m": r2(b15),
                "pts_per_h_60m": r2(b60),
                "pts_today": pts_today,
                "pts_last_24h": pts_24,
                "naive_hit_ts": naive,
            },
            "forecast": {
                "method": method,
                "p10": r1(p10),
                "p50": r1(p50),
                "p90": r1(p90),
                "p_hit": r2(p_hit),
                "p_block": r2(p_block),
                "outcome": outcome,
                "hit_ts_p50": hit50,
                "hit_ts_p10": hit10,
                "waste_pts_p50": r1(max(0.0, 100 - p50)),
                "n_analogs": n_an,
                "n_eff": r1(n_an * 0.55),
                "confidence": conf,
                "expected_abs_error": expected_err,
            },
            "pace": {
                "target_pct": target_pct,
                "ideal_now_pct": r1(ideal_now),
                "delta_pts": r1(delta),
                "status": status,
                "today_budget_pts": r1(budget),
                "today_spent_pts": pts_today,
                "today_planned_pts": 0.0 if self.first_run else r1(planned_today),
                "throttle": throttle,
                "needed_pts_per_session_h": needed,
                "expected_session_h_remaining": r1(expected_h),
                "max_pts_per_day": r1(max_per_day),
                "days_remaining": r1(remaining_days),
                "runway_days_usual": runway_usual,
                "runway_days_recent": runway_recent,
            },
            "series": {
                "actual": actual,
                "ideal": ideal,
                "typical": [] if self.first_run else typical,
                "fan": fan,
                "hourly": hourly,
            },
            "split": split,
            "days": days,
            "resets": [],
        }

    def reset_gain(self, prof, used: float, at: int) -> float:
        """Points a weekly limit reset used at `at` adds to what can be consumed before the slot:
        `then + after - 100`, with a weekly capacity of 160 points spread by the rhythm."""
        total = sum(prof) or 1.0
        before = self.share(prof, self.now, at) / total
        after = self.share(prof, at, WINDOW_END) / total
        then = min(100.0, used + 160.0 * before)
        return max(0.0, min(100.0, then + min(100.0, 160.0 * after) - 100.0))

    def day_plan(self, pts, ratio, used_est, p50, today_budget, target_pct, left0, planned_today) -> list[dict]:
        """One entry per local day (rollover at 4 h) from the window start to the reset."""
        prof = self.prof
        # Past days ignore the day modes (contract): marking a day never moves one that is over.
        rhythm = self.rh    # the usual rhythm, without the day modes
        bounds = [WINDOW_START]
        t = self.day_start
        while t > WINDOW_START:
            t -= 86400
        t += 86400 if t <= WINDOW_START else 0
        while t < WINDOW_END:
            bounds.append(t)
            t += 86400
        bounds.append(WINDOW_END)
        today_idx = max(i for i in range(len(bounds) - 1) if bounds[i] <= self.now)
        # today: spent so far + what is still spendable; the following days share the rest
        spent_today = (self.cumulative_at(pts, self.now) - self.cumulative_at(pts, bounds[today_idx])) * ratio
        fut_start = bounds[today_idx + 1]
        left_for_future = max(0.0, target_pct - used_est - today_budget)
        fut_w = self.share(prof, fut_start, WINDOW_END) or 1.0
        plan_w = self.share(prof, bounds[today_idx], WINDOW_END) or 1.0    # from the rollover on
        exp_total = max(0.0, p50 - used_est)
        rest_w = self.share(prof, self.now, WINDOW_END) or 1.0
        out = []
        for i in range(len(bounds) - 1):
            a, b = bounds[i], bounds[i + 1]
            label = WEEKDAYS_SHORT[local_parts(a - 4 * H)[0]] + " " + str(self.day_key(a))
            actual = (self.cumulative_at(pts, min(b, self.now)) - self.cumulative_at(pts, a)) * ratio if a < self.now else 0.0
            if i < today_idx:
                # past days: what could be spent that morning, and what was really consumed
                when = "past"
                used_then = self.cumulative_at(pts, a) * ratio
                budget = planned = max(0.0, target_pct - used_then) * self.share(rhythm, a, b) / (self.share(rhythm, a, WINDOW_END) or 1.0)
                expected = actual
            elif i == today_idx:
                when, budget, planned = "today", spent_today + today_budget, planned_today
                expected = exp_total * self.share(prof, self.now, b) / rest_w
            else:
                when = "future"
                budget = left_for_future * self.share(prof, a, b) / fut_w
                planned = left0 * self.share(prof, a, b) / plan_w
                expected = exp_total * self.share(prof, a, b) / rest_w
            # same rules as the engine, with one point of tolerance. Past days: actual against
            # that budget. Today: against what was planned at its start, never "under" before
            # the day is over.
            status = ""
            if when == "past":
                status = "over" if actual > 1.15 * budget + 1.0 else ("under" if actual < 0.6 * budget - 1.0 else "ok")
                if status == "under" and self.day_modes.get(self.day_key(a)) == "away":
                    status = "ok"
            elif when == "today":
                status = "over" if actual > 1.15 * planned + 1.0 else "ok"
            out.append({"start": a, "end": b, "label": label, "when": when,
                        "mode": self.day_modes.get(self.day_key(a), "normal"),
                        "actual_pts": r1(actual), "budget_pts": r1(budget), "planned_pts": r1(planned),
                        "expected_pts": r1(expected), "status": status, "reset_used": False,
                        "_e": expected, "_b": budget, "_a": actual,
                        # what a weekly limit reset used at the start of that day would add, with
                        # the engine's capacity formula (grants.rs) and a capacity of 160 a week
                        "planned_reset": False,
                        "reset_gain_pts": 0.0 if when == "past" else r1(self.reset_gain(prof, used_est, max(a, self.now)))})
        # end-of-day meters
        used_b = used_e = 0.0
        for d in out:
            if d["when"] == "past":
                d["end_pct_budget"] = r1(min(used_b + d["_b"], 100.0))
                used_b += d["_a"]
                d["end_pct_expected"] = r1(min(used_b, 100.0))
            elif d["when"] == "today":
                used_b = used_est + today_budget
                used_e = used_est + d["_e"]
                d["end_pct_budget"] = r1(used_b)
                d["end_pct_expected"] = r1(used_e)
            else:
                used_b += d["_b"]
                used_e += d["_e"]
                d["end_pct_budget"] = r1(used_b)
                d["end_pct_expected"] = r1(used_e)
        for d in out:
            for key in ("_e", "_b", "_a"):
                d.pop(key)
        return out

    # --------------------------------------------------------------------------------------------
    def windows(self, current: dict) -> list[dict]:
        out = []
        finals = HIST_FINALS[self.p["hist"]]
        rng = random.Random(len(self.name) * 31 + 5)
        # current window first
        cur_curve = []
        for k in range(29):
            ts = WINDOW_START + k * 6 * H
            if ts <= self.now:
                cur_curve.append(r1(self.cumulative_at(self._pts, ts)))
        out.append(self.window_summary(WINDOW_START, False, current["used_pct_est"], cur_curve,
                                       self.p["regime"], rng, observed=0.92))
        for k, final in enumerate(finals):
            start = WINDOW_START - (k + 1) * W
            capped = final >= 100 and k % 3 != 2
            extra = 1 if final > 100 else 0
            shape = 1.0 + 0.5 * rng.random()
            curve = []
            for i in range(29):
                f = (i / 28) ** shape
                v = final * f
                if extra and i > 14:
                    v = v  # demand keeps counting across the off-cycle reset
                if capped and i >= 25:
                    v = min(100.0, max(v, 100.0))
                curve.append(r1(min(v, 100.0) if not extra else v))
            regime = "free" if k in (2, 3) else ("busy" if k % 2 == 0 else "normal")
            observed = 0.18 if k >= 9 else (0.62 if k >= 6 else 0.94)
            fill = min(float(final), HIST_FILLUPS[self.p["hist"]].get(k, 0.0))
            if fill > 0:
                capped = False
                organic = final - fill
                # the fill-up is a steep ramp over the last day
                curve = [r1(min(organic, organic * ((i / 28) ** shape)) if i <= 25 else
                            organic + fill * (i - 25) / 3) for i in range(29)]
            out.append(self.window_summary(start, True, float(final), curve, regime, rng, observed,
                                           capped=capped, extra=extra, fillup=fill))
        return out

    def window_summary(self, start, complete, final, curve, regime, rng, observed, capped=False,
                       extra=0, fillup=0.0):
        nl = final * (0.18 + 0.2 * rng.random())
        local = final - nl
        fams = {"fable": 0.55 + 0.1 * rng.random(), "opus": 0.25, "sonnet": 0.12, "haiku": 0.03}
        fs = sum(fams.values())
        by_family = [{"family": f, "pts": r1(local * v / fs), "cost_usd": r2(local * v / fs / PTS_PER_USD)}
                     for f, v in fams.items()]
        by_family.append({"family": "non_local", "pts": r1(nl), "cost_usd": 0.0})
        daily = []
        for d in range(7):
            a = curve[min(len(curve) - 1, d * 4)] if curve else 0.0
            b = curve[min(len(curve) - 1, d * 4 + 4)] if curve else 0.0
            if not complete and d * 4 >= len(curve):
                break
            daily.append(r1(max(0.0, b - a)))
        if complete:
            while len(daily) < 7:
                daily.append(0.0)
        return {
            "start": start,
            "end": start + W,
            "complete": complete,
            "final_pct": r1(final),
            "peak_pct": r1(min(100.0, max(curve) if curve else 0.0)),
            "extra_resets": extra,
            "given_back_pts": 74.0 if extra else 0.0,
            "observed_frac": observed,
            "estimated": observed < 0.25,
            "capped": capped,
            "fillup_pts": r1(fillup),
            "regime": regime,
            "day_share": r2(0.35 + 0.2 * rng.random() if regime == "busy" else 0.15 + 0.2 * rng.random()),
            "cost_usd": r2(local / PTS_PER_USD),
            "non_local_pts": r1(nl),
            "by_family": by_family,
            "session_hours": r1(final * 0.62 + 4 * rng.random()),
            "daily_pts": daily,
            "curve": curve,
            "scoped": [{"meter": "weekly_scoped:fable", "pct": r1(min(100.0, final * 0.9))}],
        }

    # --------------------------------------------------------------------------------------------
    def modes(self, meters: list[dict]) -> dict:
        if self.first_run:
            return {"rows": [], "recommended": None, "current": None, "mix": None,
                    "parallelism": 0.0, "note": "Pas encore assez d'historique pour estimer les modes."}
        m_all, m_fab = meters[0], meters[1]
        rem_all = max(0.0, 97 - m_all["used_pct_est"] - (m_all["forecast"]["p50"] - m_all["used_pct_est"]) * 0.0)
        rem_fab = max(0.0, 97 - m_fab["used_pct_est"])
        specs = [("fable", "max", 3.2, 3.5), ("fable", "high", 2.0, 2.2), ("fable", "medium", 1.3, 1.4),
                 ("opus", "max", 2.2, None), ("opus", "high", 1.4, None), ("opus", "medium", 0.9, None),
                 ("sonnet", "high", 0.5, None), ("sonnet", "medium", 0.3, None)]
        rows = []
        exp_h = m_all["pace"]["expected_session_h_remaining"]
        for i, (fam, eff, ra, rf) in enumerate(specs):
            rates = [{"meter": "weekly_all", "pts_per_h": ra}]
            hours = rem_all / ra
            if rf is not None:
                rates.append({"meter": "weekly_scoped:fable", "pts_per_h": rf})
                hours = min(hours, rem_fab / rf)
            ratio = hours / max(0.1, exp_h)
            verdict = "ok" if ratio >= 1.0 else ("tight" if ratio >= 0.6 else "no")
            proj = [{"meter": "weekly_all", "pct": r1(m_all["used_pct_est"] + ra * exp_h)}]
            if rf is not None:
                proj.append({"meter": "weekly_scoped:fable", "pct": r1(m_fab["used_pct_est"] + rf * exp_h)})
            rows.append({
                "mode": f"{fam}:{eff}",
                "label": f"{FAMILY_LABEL[fam]} · effort {EFFORT_LABEL[eff]}",
                "family": fam,
                "effort": eff,
                "rates": rates,
                "basis_session_hours": r1([38.0, 61.0, 22.0, 9.0, 27.0, 14.0, 6.0, 2.5][i]),
                "estimated": i in (3, 7),
                "hours_affordable": r1(hours),
                "projected_final": proj,
                "verdict": verdict,
                "exhausts_ts": None if verdict == "ok" else int(self.now + hours / 1.6 * H * 3),
                "share_recent": r2([0.22, 0.31, 0.12, 0.04, 0.14, 0.09, 0.06, 0.02][i]),
            })
        rec = next((r["mode"] for r in rows if r["verdict"] == "ok"), None)
        rec_row = next((r for r in rows if r["mode"] == rec), None)
        mix = None
        top = rows[0]
        if rec and top["verdict"] != "ok":
            ph = r1(top["hours_affordable"] * 0.6)
            fb = rec_row
            fh = r1(max(0.0, exp_h - ph))
            mix = {"primary": top["mode"], "primary_hours": ph, "fallback": fb["mode"],
                   "fallback_hours": fh,
                   "text": f"≈ {fr_num(ph)} h de {top['label']}, puis {fb['label']}"}
        elif rec:
            mix = {"primary": rec, "primary_hours": r1(exp_h), "fallback": rec, "fallback_hours": 0.0,
                   "text": f"Tu peux rester sur {rec_row['label']} jusqu'au reset"}
        return {"rows": rows, "recommended": rec, "current": "fable:high", "mix": mix,
                "parallelism": 1.7 if self.p["live"] < 4 else 3.4,
                "note": f"Heures permises : ce que le budget restant paie dans ce mode. Tient : tes ≈ {fr_num(exp_h)} h de "
                        "session habituelles d'ici le reset restent sous la cible. Taux mesurés sur tes "
                        "4 dernières semaines ; ≈ = extrapolé."}

    # --------------------------------------------------------------------------------------------
    def plan(self) -> dict:
        finals = HIST_FINALS[self.p["hist"]]
        if not finals:
            return {"verdict": "insufficient_data", "target_plan": None,
                    "title": "Pas encore assez de semaines",
                    "body": "Il faut au moins 4 semaines observées pour juger l'abonnement. "
                            "Reviens dans quelques semaines.",
                    "confidence": "low", "windows_used": 0, "mean_final_pct": 0.0,
                    "median_final_pct": 0.0, "max_final_pct": 0.0, "capped_windows": 0,
                    "mean_unused_pct": 0.0, "unused_eur_per_month": 0.0, "value_usd_30d": 412.0,
                    "roi": 1.9, "usd_per_point": None, "weekly_allowance_usd": None,
                    "by_plan": [], "by_regime": []}
        n = len(finals)
        mean = sum(finals) / n
        med = sorted(finals)[n // 2]
        unused = sum(max(0, 100 - f) for f in finals) / n
        price = 200.0
        by_plan = []
        for pid, label, pr, ratio in [("pro", "Pro", 20.0, 0.1), ("max", "Max", 100.0, 0.5),
                                      ("ultra", "Ultra", 200.0, 1.0)]:
            sims = sorted(f / ratio for f in finals)
            blocked = sum(1 for s in sims if s >= 100)
            p90 = sims[int(0.9 * (n - 1))]
            fits = blocked / n <= 0.1 and p90 <= 95
            by_plan.append({
                "plan": pid, "label": label, "price_eur": pr, "capacity_ratio": ratio,
                "mean_pct": r1(min(sum(min(s, 100) for s in sims) / n, 100)),
                "p90_pct": r1(min(p90, 100.0)),
                "blocked_windows": blocked, "windows": n,
                "typical_block": None if blocked == 0 else ("mardi vers 18 h" if ratio < 0.2 else "dimanche vers 15 h"),
                "monthly_delta_eur": r1(pr - price), "fits": fits, "is_current": pid == "ultra",
            })
        busy = [f for i, f in enumerate(finals) if i not in (2, 3)]
        free = [f for i, f in enumerate(finals) if i in (2, 3)]
        busy_mean, free_mean = sum(busy) / len(busy), sum(free) / len(free)
        max_blocked = next(sp["blocked_windows"] for sp in by_plan if sp["plan"] == "max")
        v = self.p["plan"]
        if v == "downgrade":
            title = "Max suffirait"
            body = (f"Tu utilises en moyenne {fr_num(mean)} % de ta semaine : environ {fr_num(unused)} % "
                    f"restent inutilisés, soit {fr_num(price * unused / 100 * 4.33 / 4.33)} € par mois. "
                    "Sur Max, aucune de tes semaines récentes n'aurait été bloquée plus d'une fois.")
            target = "max"
            conf = "medium"
        elif self.p["hist"] == "heavy":
            # Same rule as the engine: limit reached in >= 30 % of the windows and no larger plan.
            v = "extra_usage"
            capped = sum(1 for f in finals if f >= 100)
            title = "Active l'usage supplémentaire"
            body = (f"Tu as atteint la limite {capped} semaines sur {n} et aucun plan plus grand n'est disponible. "
                    f"En moyenne tu finis à {fr_num(busy_mean)} % en semaine de cours et {fr_num(free_mean)} % en vacances.")
            target = None
            conf = "high"
        else:
            title = "Garde Ultra"
            body = (f"Tu finis en moyenne à {fr_num(mean)} % (en semaine de cours {fr_num(busy_mean)} %, "
                    f"en vacances {fr_num(free_mean)} %). "
                    f"Il reste environ {fr_num(unused)} % inutilisés, soit {fr_num(price * unused / 100)} € par mois. "
                    f"Max t'aurait bloqué {max_blocked} semaines sur {n}.")
            target = None
            conf = "high"
        return {
            "verdict": v, "target_plan": target, "title": title, "body": body, "confidence": conf,
            "windows_used": n, "mean_final_pct": r1(mean), "median_final_pct": r1(med),
            "max_final_pct": r1(max(finals)), "capped_windows": sum(1 for f in finals if f >= 100),
            "mean_unused_pct": r1(unused), "unused_eur_per_month": r1(price * unused / 100),
            "value_usd_30d": r1(mean * 10 * 4.3 * 0.78), "roi": r2(mean * 10 * 4.3 * 0.78 * 0.92 / price),
            "usd_per_point": 10.2, "weekly_allowance_usd": 1020.0,
            "by_plan": by_plan,
            "by_regime": [
                {"regime": "busy", "label": "Semaine de cours", "windows": len(busy),
                 "mean_final_pct": r1(sum(busy) / len(busy)), "max_final_pct": r1(max(busy))},
                {"regime": "free", "label": "Vacances", "windows": len(free),
                 "mean_final_pct": r1(sum(free) / len(free)), "max_final_pct": r1(max(free))},
            ],
        }

    # --------------------------------------------------------------------------------------------
    def advice_code(self, m: dict) -> str:
        """The scenario's own advice, except in a canned `day-set` answer (the user has just
        changed a day): there the situation follows the forecast recomputed with the new modes."""
        base = self.p["code"]
        if self.day_modes == self.day_modes0 or base in ("no_data", "burn_before_reset"):
            return base
        f = m["forecast"]
        if f["outcome"] == "will_block":
            return "will_hit"
        if f["outcome"] == "may_block":
            return "may_hit"
        return "under_use" if f["waste_pts_p50"] >= 15 else "on_track"

    def day_sentences(self, m: dict) -> list[str]:
        """Advice actions about the day plan, with the engine's rules and wording (advice.rs):
        what today's spending does to the following days, then the days marked "à fond"."""
        days, pace, out = m["days"], m["pace"], []

        def weekday(d):
            return WEEKDAYS_FR[local_parts(d["start"] - 4 * H)[0]]

        today = next((d for d in days if d["when"] == "today"), None)
        fut = [d for d in days if d["when"] == "future" and d["mode"] != "away"]
        if today and fut:
            over = pace["today_spent_pts"] - today["planned_pts"]
            was = sum(d["planned_pts"] for d in fut) / len(fut)
            now = sum(d["budget_pts"] for d in fut) / len(fut)
            freed = sum(d["budget_pts"] - d["planned_pts"] for d in fut)
            nxt = fut[0]
            if over >= 1.0 and now <= was - 0.5 and fr_amount(was) != fr_amount(now):
                out.append(f"Tu as dépassé de {fr_points(over)} aujourd'hui : les jours suivants "
                           f"passent en moyenne de {fr_amount(was)} à {fr_points(now)}")
            elif over < 0 and freed >= 1.0 and fr_amount(nxt["budget_pts"]) != fr_amount(nxt["planned_pts"]):
                when = "demain" if nxt["start"] == today["end"] else weekday(nxt)
                out.append(f"Tu as {fr_points(freed)} d'avance : {when} passe à {fr_amount(nxt['budget_pts'])}")
        intense = [d for d in days if d["when"] != "past" and d["mode"] == "intense"]
        room = sum(pace["today_budget_pts"] if d["when"] == "today" else d["budget_pts"] for d in intense)
        if intense and room >= 1.0:
            names = ["aujourd'hui" if d["when"] == "today" else weekday(d) for d in intense]
            out.append(f"{fr_list(names).capitalize()} à fond : tu peux y mettre {fr_points(room)}")
        return out

    def grant_rows(self) -> list[dict]:
        """The limit resets the scenario's user holds, as `cld api reset-list` answers them."""
        rows = []
        for i, (kind, hours) in enumerate(self.p.get("grants", []), start=1):
            label = "Reset hebdomadaire" if kind == "weekly" else "Reset " + FAMILY_LABEL[kind.split(":")[1]]
            rows.append({"id": i, "kind": kind, "label": label,
                         "expires_at": None if hours is None else WINDOW_END + hours * H,
                         "created_at": WINDOW_START - 3 * 86400, "used_at": None, "planned_day": None,
                         "state": "available"})
        return rows

    def resets(self, meters: list[dict]) -> dict:
        """`engine.resets`, with the engine's rules and wording (grants.rs) for the two cases the
        scenarios show: a weekly reset with nothing pressing, a Fable reset about to expire."""
        m = meters[0]
        fable = next((x for x in meters if x["key"] == "weekly_scoped:fable"), None)
        grants = []
        for g in self.grant_rows():
            x = g["expires_at"]
            if g["kind"] == "weekly":
                gives = [{"meter": k["key"], "pct": k["used_pct_est"]} for k in meters if not k["estimated"]]
                action, summary = "hold", "à garder"
                advice = "Rien ne presse : garde-le pour une semaine où tu atteins la limite."
                if x:
                    advice += f" Il expire {fr_abs(x)}."
                use_by = None
            else:
                back = min(0.5 * fable["used_pct_est"], m["used_pct_est"])
                gives = [{"meter": fable["key"], "pct": fable["used_pct_est"]}, {"meter": m["key"], "pct": r2(back)}]
                rel = fr_rel(x - self.now)
                action, summary = "now", f"à utiliser maintenant, il expire {rel}"
                advice = (f"Il expire {rel} : utilise-le maintenant, il remet le compteur Fable à zéro et rend "
                          f"{fr_points(back)} à la semaine. Sinon il est perdu.")
                use_by = x
            grants.append({"id": g["id"], "kind": g["kind"], "label": g["label"], "expires_at": x,
                           "gives_back": gives, "action": action, "summary": summary, "advice": advice,
                           "use_by": use_by, "planned_at": None, "plan": None})
        if not grants:
            headline = ""
        elif grants[0]["action"] != "hold":
            headline = f"{grants[0]['label']} {grants[0]['summary']}"
        else:
            exp = min((g["expires_at"] for g in grants if g["expires_at"]), default=None)
            headline = (f"{len(grants)} reset{'s' if len(grants) > 1 else ''} en réserve"
                        + (f", le premier expire {fr_abs(exp)}" if exp else ""))
        return {"grants": grants, "headline": headline}

    @staticmethod
    def amend(advice: dict, resets: dict) -> dict:
        """Like grants.rs: a reset to use now or soon is the first thing to do."""
        g = next((g for g in resets["grants"] if g["action"] in ("now", "soon")), None)
        if g and advice["code"] not in ("no_data", "limit_reached"):
            advice["actions"] = ([f"{g['label']} en réserve : {g['summary']}"] + advice["actions"])[:3]
        return advice

    def advice(self, meters: list[dict], modes: dict) -> dict:
        m = meters[0]
        f = m["forecast"]
        code = self.advice_code(m)
        rec_label = next((r["label"] for r in modes["rows"] if r["mode"] == modes["recommended"]), "—")
        reset_rel = fr_rel(WINDOW_END - self.now)
        reset_abs = fr_abs(WINDOW_END)
        budget_action = f"Budget pour aujourd'hui : {fr_points(m['pace']['today_budget_pts'])}"
        extra = self.day_sentences(m)

        def acts(*usual, last=budget_action):
            # like the engine: the usual actions, then the day-plan sentences, then the plain
            # budget (or the mix of modes); three at most
            return [a for a in (*usual, *extra, last) if a][:3]

        if code == "on_track":
            return {"tone": "ok", "code": code, "meter": "weekly_all", "title": "Bon rythme",
                    "body": f"Projection : {fr_num(f['p50'])} % en fin de semaine (entre {fr_num(f['p10'])} "
                            f"et {fr_num(f['p90'])}). Reset {reset_rel}.",
                    "actions": acts(f"Mode conseillé : {rec_label}")}
        if code == "may_hit":
            return {"tone": "warn", "code": code, "meter": "weekly_all",
                    "title": f"Risque d'être bloqué : {fr_num(f['p_block'] * 100)} %",
                    "body": f"Projection : {fr_pct(f['p50'])} en fin de semaine (entre {fr_pct(f['p10'])} "
                            f"et {fr_pct(f['p90'])}), soit {fr_num(f['p_block'] * 100)} % de risque "
                            "d'être bloqué avant le reset.",
                    "actions": acts(f"Mode conseillé : {rec_label}")}
        if code == "will_hit":
            hit = f["hit_ts_p50"]
            wd, hour, *_ = local_parts(hit)
            thr = m["pace"]["throttle"] or 0.8
            return {"tone": "danger", "code": code, "meter": "weekly_all",
                    "title": f"100 % atteint {WEEKDAYS_FR[wd]} vers {hour} h",
                    "body": f"À ton rythme habituel tu demanderais {fr_pct(f['p50'])} d'ici le reset "
                            f"(entre {fr_pct(f['p10'])} et {fr_pct(f['p90'])}).",
                    "actions": acts(f"Réduis ton rythme de {fr_num((1 - thr) * 100)} %",
                                    f"Mode conseillé : {rec_label}")}
        if code == "under_use":
            return {"tone": "opportunity", "code": code, "meter": "weekly_all",
                    "title": f"Tu vas laisser environ {fr_num(f['waste_pts_p50'])} % inutilisés",
                    "body": f"Projection en fin de semaine : {fr_num(f['p50'])} % (entre {fr_num(f['p10'])} "
                            f"et {fr_num(f['p90'])}).",
                    "actions": acts(f"Tu peux consommer {fr_num(m['pace']['throttle'] or 1, 1)}× ton rythme habituel",
                                    f"Mode conseillé : {rec_label}",
                                    last=(modes.get("mix") or {}).get("text", ""))}
        if code == "burn_before_reset":
            u = m["used_pct_est"]
            need = (97 - u) / ((WINDOW_END - self.now) / H)
            return {"tone": "opportunity", "code": code, "meter": "weekly_all",
                    "title": f"{fr_num(100 - u)} points à utiliser avant {reset_abs}",
                    "body": f"À ton rythme tu en utiliserais environ {fr_num(f['p50'] - u)} : "
                            f"{fr_num(f['waste_pts_p50'])} seraient perdus au reset. Vise 100 %.",
                    "actions": [f"Il faut environ {fr_num(need, 1)} points par heure : 2 sessions "
                                f"Fable · effort max en parallèle jusqu'au reset"]}
        return {"tone": "info", "code": "no_data", "meter": "weekly_all",
                "title": "Import de l'historique en cours",
                "body": "Cadence lit tes transcriptions et l'historique du quota. Les prévisions "
                        "apparaîtront dès que l'import sera terminé.",
                "actions": []}

    # --------------------------------------------------------------------------------------------
    def rates(self) -> list[dict]:
        if self.first_run:
            return [{"meter": "weekly_all", "stage": "prior",
                     "pts_per_usd": [{"family": f, "pts_per_usd": 0.1, "fitted": False} for f in FAMILIES],
                     "pooled_pts_per_usd": 0.1, "blocks": 0, "mape": None, "non_local_share": 0.0},
                    {"meter": "weekly_scoped:fable", "stage": "prior",
                     "pts_per_usd": [{"family": "fable", "pts_per_usd": 0.2, "fitted": False}],
                     "pooled_pts_per_usd": 0.2, "blocks": 0, "mape": None, "non_local_share": 0.0}]
        return [
            {"meter": "weekly_all", "stage": "per_family",
             "pts_per_usd": [{"family": "fable", "pts_per_usd": 0.094, "fitted": True},
                             {"family": "opus", "pts_per_usd": 0.101, "fitted": True},
                             {"family": "sonnet", "pts_per_usd": 0.098, "fitted": False},
                             {"family": "haiku", "pts_per_usd": 0.098, "fitted": False},
                             {"family": "other", "pts_per_usd": 0.098, "fitted": False}],
             "pooled_pts_per_usd": 0.098, "blocks": 41, "mape": 0.18, "non_local_share": 0.24},
            {"meter": "weekly_scoped:fable", "stage": "pooled",
             "pts_per_usd": [{"family": "fable", "pts_per_usd": 0.19, "fitted": True}],
             "pooled_pts_per_usd": 0.19, "blocks": 17, "mape": 0.26, "non_local_share": 0.2},
        ]

    def accuracy(self) -> dict:
        if self.p["hist"] in ("none",):
            return {"evaluated_windows": 0, "rows": [], "skill_vs_linear": None,
                    "note": "Aucune semaine complète à évaluer pour l'instant."}
        rows = []
        for i, off in enumerate([24, 48, 72, 96, 120, 144]):
            mae = 14.5 - i * 2.1
            rows.append({"offset_h": off, "mae": r1(mae), "bias": r1(1.8 - i * 0.4),
                         "coverage_80": r2(0.7 + i * 0.03), "mae_linear": r1(mae * (1.55 - i * 0.05)),
                         "mae_typical": r1(mae * 1.25), "n": 11})
        return {"evaluated_windows": 11, "rows": rows, "skill_vs_linear": 1.42,
                "note": "Backtest sur 11 semaines : la prévision fait 42 % d'erreur en moins qu'une "
                        "règle de trois à 72 h."}

    # --------------------------------------------------------------------------------------------
    def live(self, meters) -> dict:
        n = self.p["live"]
        rng = random.Random(n * 17 + 3)
        sessions = []
        modes = ["fable:max", "fable:high", "opus:high", "fable:high", "sonnet:medium"]
        for i in range(n):
            agents = [4, 1, 0, 12, 2][i]
            pph = LIVE_PPH[i]
            if self.name == "will_hit":
                pph *= 1.25
            proj = PROJECTS[i % len(PROJECTS)]
            sessions.append({
                "session": f"5e1f{i:02d}a0-0000-4000-8000-00000000{i:04d}",
                "title": TITLES[[0, 3, 7, 10, 4][i]],
                "project": proj[0],
                "entrypoint": ENTRYPOINTS[i % 2],
                "mode": modes[i],
                "agents": agents,
                "pts_per_h": r1(pph),
                "cost_usd_10m": r2(pph / PTS_PER_USD / 6),
                "requests_10m": 18 + agents * 9 + int(rng.random() * 10),
                "last_ts": self.now - int(rng.random() * 240),
            })
        local = sum(s["pts_per_h"] for s in sessions)
        nl = LIVE_NL if n else 0.0
        return {"window_minutes": 10, "local_pts_per_h": r1(local), "meter_pts_per_h": r1(local + nl),
                "non_local_pts_per_h": nl, "sessions": sessions}

    # --------------------------------------------------------------------------------------------
    def dashboard(self) -> dict:
        p = self.p
        self._pts = self.hourly_pts()
        meters = [self.meter("weekly_all", "Hebdo · tous modèles", 1.0, self._pts),
                  self.meter("weekly_scoped:fable", "Hebdo · Fable", p["fable_ratio"], self._pts)]
        modes = self.modes(meters)
        regime_label = {"busy": "Semaine de cours", "free": "Vacances", "normal": "Semaine normale",
                        "away": "Absence"}[p["regime"]]
        windows = self.windows(meters[0]) if not self.first_run else [
            self.window_summary(WINDOW_START, False, meters[0]["used_pct_est"],
                                [r1(self.cumulative_at(self._pts, WINDOW_START + k * 6 * H))
                                 for k in range(29) if WINDOW_START + k * 6 * H <= self.now],
                                "normal", random.Random(1), observed=0.4)]
        warnings = []
        if self.stale:
            warnings.append("Dernière mesure du quota il y a plus de 6 h : la prévision repose sur des "
                            "données anciennes.")
        if self.first_run:
            warnings.append("Historique insuffisant : prévision indisponible.")
        engine = {
            "generated_at": self.now,
            "engine_version": "0.1.0",
            "meters": meters,
            "regime": {"current": p["regime"], "p_busy": {"busy": 0.86, "free": 0.07, "normal": 0.5}[p["regime"]],
                       "label": regime_label,
                       "basis": "single" if self.first_run else ("calendar" if p["regime"] == "free" else "detected"),
                       "clusters": None if self.first_run else {
                           "busy_day_share": 0.41, "free_day_share": 0.22, "busy_mean_final": 84.0,
                           "free_mean_final": 98.0, "n_busy": 8, "n_free": 4}},
            "advice": self.amend(self.advice(meters, modes), self.resets(meters)),
            "resets": self.resets(meters),
            "modes": modes,
            "plan": self.plan(),
            "rates": self.rates(),
            "windows": windows,
            "accuracy": self.accuracy(),
            "warnings": warnings,
        }
        events_total = 4200 if self.first_run else 56120
        quota_ts = self.last_sample
        problems = []
        if self.stale:
            problems.append({"id": "daemon_stopped", "title": "Le collecteur est arrêté",
                             "detail": "Aucune mesure depuis 6 h 36. Les chiffres affichés datent de "
                                       + fr_abs(self.last_sample) + "."})
        if self.first_run:
            problems.append({"id": "no_live_source", "title": "Aucune source en direct",
                             "detail": "Le module Claude n'a encore rien envoyé : le quota vient de "
                                       "l'historique de Claude Desktop (toutes les 15 min)."})
        today_pts = meters[0]["burn"]["pts_today"]
        # Wall-clock hours of today with the user typing prompts, and with agents working alone
        # (a fleet of agents runs mostly without the user).
        session_h = r1(today_pts * 0.6)
        fleet = p["live"] >= 4
        active_h = min((self.now - max(self.day_start, WINDOW_START)) / H * 0.6,
                       session_h / (3.4 if fleet else 1.7))
        human_h = r1(active_h * (0.3 if fleet else 0.62))
        autonomous_h = r1(max(0.0, active_h - human_h))
        top_projects = []
        if today_pts > 0:
            shares = [0.52, 0.29, 0.19]
            for (name, _), s in zip(PROJECTS, shares):
                top_projects.append({"project": name, "pts": r1(today_pts * s * 0.78),
                                     "cost_usd": r2(today_pts * s * 0.78 / PTS_PER_USD), "share": s})
        alerts = []
        if self.name == "will_hit":
            alerts = [{"id": "p_hit:weekly_all:1794600000", "ts": self.now - 5400, "tone": "danger",
                       "title": "100 % atteint mercredi vers 17 h à ce rythme",
                       "body": "Prévision 118 % (104–133)."},
                      {"id": "burst:1794700000", "ts": self.now - 1500, "tone": "warn",
                       "title": "6,1 points en 10 minutes",
                       "body": "Session la plus active : Flotte d'agents : audit (12 agents)."}]
        elif self.name == "burn_before_reset":
            alerts = [{"id": "reset_reminder:6h", "ts": self.now - 1200, "tone": "opportunity",
                       "title": "24 points à utiliser avant " + fr_abs(WINDOW_END),
                       "body": "Le reset approche : ce qui reste sera perdu."}]
        return {
            "schema": 1,
            "generated_at": self.now,
            "app_version": "0.1.0",
            "lang": "fr",
            "tz": "Europe/Paris",
            "account": {"plan_id": "ultra", "plan_label": "Ultra", "price_eur": 200.0,
                        "extra_usage_enabled": False, "org": "a1b2c3d4e5f6"},
            "collector": {
                "daemon_running": not self.stale,
                "last_cycle_ts": self.now - (int(6.6 * H) if self.stale else 25),
                "last_quota_ts": quota_ts,
                "quota_sources": [] if self.first_run else [
                    {"source": "mod", "last_ts": quota_ts, "meters": ["weekly_all", "weekly_scoped:fable"]},
                    {"source": "desktop_history", "last_ts": quota_ts - 420, "meters": ["weekly_all"]}],
                "events_total": events_total,
                "sessions_total": 180 if self.first_run else 1432,
                "first_event_ts": WINDOW_START - 26 * W,
                "last_event_ts": self.now - 30,
                "db_bytes": 9_400_000 if self.first_run else 48_300_000,
                "initial_import": {"done": not self.first_run,
                                   "files_done": 412 if self.first_run else 1630,
                                   "files_total": 1630},
                "problems": problems,
            },
            "engine": engine,
            "today": {"date": "2026-11-%02d" % local_parts(self.now - 4 * H)[2],
                      "pts": today_pts, "cost_usd": r2(today_pts * 0.78 / PTS_PER_USD),
                      "session_hours": session_h, "requests": int(today_pts * 61),
                      "output_tokens": int(today_pts * 61 * 1450),
                      "human_hours": human_h, "autonomous_hours": autonomous_h,
                      "top_projects": top_projects},
            "live": self.live(meters),
            "alerts": alerts,
        }

    # --------------------------------------------------------------------------------------------
    def api(self, dash: dict) -> dict[str, object]:
        """Every `cld api` method (contract section 7)."""
        scale = 0.08 if self.first_run else 1.0
        frm, to = self.now - 30 * 86400, self.now
        rng = random.Random(99)
        out: dict[str, object] = {}

        def row(key, label, pts, share_h=0.62):
            cost = pts / PTS_PER_USD
            out_t = int(cost * 2600)
            return {"key": key, "label": label, "pts": r1(pts), "cost_usd": r2(cost),
                    "input": int(cost * 900), "output": out_t, "cache_write": int(cost * 52000),
                    "cache_read": int(cost * 610000), "requests": int(cost * 4.1),
                    "session_hours": r1(pts * share_h), "human_hours": r1(pts * share_h * 0.36),
                    "autonomous_hours": r1(pts * share_h * 0.24), "share": 0.0}

        total_pts = 300.0 * scale
        groups = {
            "family": [("fable", "Fable", 0.58), ("opus", "Opus", 0.27), ("sonnet", "Sonnet", 0.11),
                       ("haiku", "Haiku", 0.03), ("other", "Autre", 0.01)],
            "model": [(MODEL_IDS["fable"], "Fable 5.2", 0.58), (MODEL_IDS["opus"], "Opus 4.8", 0.25),
                      ("claude-opus-4-7", "Opus 4.7", 0.02), (MODEL_IDS["sonnet"], "Sonnet 4.9", 0.11),
                      (MODEL_IDS["haiku"], "Haiku 4.5", 0.03), ("claude-other", "Autre", 0.01)],
            "effort": [("max", "Max", 0.24), ("xhigh", "Très élevé", 0.12), ("high", "Élevé", 0.38),
                       ("medium", "Moyen", 0.19), ("low", "Faible", 0.04), ("unknown", "Inconnu", 0.03)],
            "mode": [("fable:high", "Fable · effort élevé", 0.31), ("fable:max", "Fable · effort max", 0.22),
                     ("opus:high", "Opus · effort élevé", 0.14), ("fable:medium", "Fable · effort moyen", 0.12),
                     ("opus:medium", "Opus · effort moyen", 0.09), ("sonnet:high", "Sonnet · effort élevé", 0.07),
                     ("opus:max", "Opus · effort max", 0.03), ("sonnet:medium", "Sonnet · effort moyen", 0.02)],
            "project": [(p, n, s) for (n, p), s in zip(PROJECTS, [0.34, 0.22, 0.17, 0.12, 0.09, 0.06])],
            "entrypoint": [("claude-desktop", "Claude Desktop", 0.61), ("cli", "Terminal (CLI)", 0.27),
                           ("sdk-ts", "SDK / agents", 0.08), ("claude-vscode", "VS Code", 0.04)],
            "session": [(f"5e1f{i:02d}a0-0000-4000-8000-00000000{i:04d}", TITLES[i], s)
                        for i, s in enumerate([0.12, 0.1, 0.09, 0.08, 0.07, 0.06, 0.05, 0.05, 0.04, 0.04])],
        }
        for by, items in groups.items():
            rows = []
            for key, label, s in items:
                r = row(key, label, total_pts * s)
                r["share"] = s
                rows.append(r)
            tot = row("total", "Total (estimé, local uniquement)", total_pts)
            tot["share"] = 1.0
            del tot["key"], tot["label"], tot["share"], tot["human_hours"], tot["autonomous_hours"]
            doc = {"from": frm, "to": to, "by": by, "total": tot, "rows": rows,
                   "note": "Points estimés depuis les jetons locaux ; l'usage hors de cette machine n'est pas compté."}
            out[f"breakdown.{by}"] = doc
        out["breakdown"] = out["breakdown.project"]

        # day / hour / weekday_hour breakdowns
        day_rows = []
        for d in range(30):
            ts = self.now - (30 - d) * 86400
            v = total_pts / 30 * (0.4 + 1.2 * rng.random())
            r = row(str(ts - ts % 86400), fr_abs(ts).split(" à ")[0], v)
            r["share"] = r2(v / total_pts)
            day_rows.append(r)
        out["breakdown.day"] = {"from": frm, "to": to, "by": "day", "total": out["breakdown"]["total"],
                                "rows": day_rows, "note": ""}

        # timeline over the current window, hourly
        hourly = dash["engine"]["meters"][0]["series"]["hourly"]
        pts_tl = []
        for hour_ts, local, nl in hourly:
            fam = {"fable": r2(local * 0.58), "opus": r2(local * 0.27), "sonnet": r2(local * 0.11),
                   "haiku": r2(local * 0.03), "other": r2(local * 0.01)}
            pts_tl.append({"ts": int(hour_ts), "pts": r2(local), "non_local_pts": r2(nl), "by_family": fam,
                           "cost_usd": r2(local / PTS_PER_USD), "requests": int(local * 52)})
        out["timeline"] = {"bucket": "hour", "points": pts_tl}
        out["timeline.hour"] = out["timeline"]
        days = []
        for d in range(7):
            chunk = pts_tl[d * 24:(d + 1) * 24]
            if not chunk:
                break
            loc = sum(x["pts"] for x in chunk)
            nl = sum(x["non_local_pts"] for x in chunk)
            days.append({"ts": chunk[0]["ts"], "pts": r2(loc), "non_local_pts": r2(nl),
                         "by_family": {f: r2(sum(x["by_family"][f] for x in chunk)) for f in FAMILIES},
                         "cost_usd": r2(loc / PTS_PER_USD), "requests": int(loc * 52)})
        out["timeline.day"] = {"bucket": "day", "points": days}

        # sessions
        srows = []
        n_s = 3 if self.first_run else 12
        for i in range(n_s):
            start = self.now - int((i * 0.9 + 0.3) * 86400) - int(rng.random() * 20000)
            hours = r1(0.4 + 4 * rng.random())
            pts = r1((14 - i) * 1.3 * (0.6 + 0.6 * rng.random()) * scale)
            fam, eff = [("fable", "high"), ("fable", "max"), ("opus", "high"), ("fable", "medium"),
                        ("opus", "medium"), ("sonnet", "high")][i % 6]
            srows.append({"session": f"5e1f{i:02d}a0-0000-4000-8000-00000000{i:04d}", "title": TITLES[i],
                          "project": PROJECTS[i % len(PROJECTS)][0], "entrypoint": ENTRYPOINTS[i % 3],
                          "mode": f"{fam}:{eff}", "start": start, "end": start + int(hours * H * 1.3),
                          "session_hours": hours, "agents": [0, 4, 1, 12, 0, 2][i % 6],
                          "requests": int(pts * 40), "pts": pts, "cost_usd": r2(pts / PTS_PER_USD),
                          "output": int(pts / PTS_PER_USD * 2600)})
        srows.sort(key=lambda r: -r["pts"])
        out["sessions"] = {"rows": srows}

        # heatmap: 7 x 24 mean points per local weekday (0 = Monday) and hour
        cells = []
        for wd in range(7):
            line = []
            for hr in range(24):
                ts = 1794873600 + wd * 86400 + hr * H - UTC_OFFSET  # a Monday 00:00 local
                v = rhythm(ts) * 1.1 * (0.75 + 0.5 * rng.random()) * (scale if self.first_run else 1)
                line.append(r2(v))
            cells.append(line)
        out["heatmap"] = {"weeks": 1 if self.first_run else 8, "cells": cells,
                          "max": r2(max(max(c) for c in cells))}

        # tokens
        fam_tok = []
        tot = {"input": 0, "output": 0, "cache_write_5m": 0, "cache_write_1h": 0, "cache_read": 0,
               "requests": 0, "cost_usd": 0.0}
        for f, s in [("fable", 0.58), ("opus", 0.27), ("sonnet", 0.11), ("haiku", 0.03), ("other", 0.01)]:
            c = total_pts / PTS_PER_USD * s
            d = {"family": f, "input": int(c * 900), "output": int(c * 2600), "cache_write_5m": int(c * 31000),
                 "cache_write_1h": int(c * 21000), "cache_read": int(c * 610000), "requests": int(c * 4.1),
                 "cost_usd": r2(c)}
            fam_tok.append(d)
            for k in tot:
                tot[k] += d[k]
        tot["cost_usd"] = r2(tot["cost_usd"])
        cr = tot["cache_read"] / (tot["cache_read"] + tot["input"] + tot["cache_write_5m"] + tot["cache_write_1h"])
        out["tokens"] = {"from": frm, "to": to, "total": tot, "by_family": fam_tok,
                         "cache_hit_ratio": r3(cr),
                         "avg_output_per_request": int(tot["output"] / max(1, tot["requests"]))}

        # forecast-log, one per recent window (+ current)
        windows = dash["engine"]["windows"]
        for w in windows[:6]:
            pts_log = []
            final = w["final_pct"]
            end = w["end"]
            limit = self.now if not w["complete"] else end
            t = w["start"] + 6 * H
            k = 0
            while t < limit:
                f = (t - w["start"]) / W
                used = final * f ** 1.15 if w["complete"] else self.cumulative_at(self._pts, t)
                noise = (1 - f) * 22
                bias = math.sin(k * 0.7) * (1 - f) * 9
                p50 = (final if w["complete"] else dash["engine"]["meters"][0]["forecast"]["p50"]) + bias
                p50 = max(p50, used)
                pts_log.append({"ts": int(t), "used": r1(used), "p10": r1(max(used, p50 - noise)),
                                "p50": r1(p50), "p90": r1(p50 + noise * 1.1),
                                "p_hit": r2(min(1.0, max(0.0, (p50 + noise - 100) / (2 * noise + 1)))),
                                "method": "analog" if k > 3 else "linear"})
                t += 6 * H
                k += 1
            doc = {"meter": "weekly_all", "window_start": w["start"], "window_end": end,
                   "complete": w["complete"], "final_pct": final if w["complete"] else None,
                   "points": pts_log}
            out[f"forecast-log.{end}"] = doc
            if "forecast-log" not in out and w["complete"]:
                out["forecast-log"] = doc
        if "forecast-log" not in out:
            out["forecast-log"] = out[f"forecast-log.{windows[0]['end']}"]

        # doctor
        checks = [
            {"id": "daemon", "ok": not self.stale, "title": "Collecteur",
             "detail": "Actif, dernier cycle il y a 25 s." if not self.stale else "Arrêté depuis 6 h 36.",
             "fix": None if not self.stale else "systemctl --user start cld-help.service"},
            {"id": "mod", "ok": not self.first_run, "title": "Module Claude",
             "detail": "Installé, dernière mesure il y a 4 min." if not self.first_run else
             "Pas encore de mesure reçue du module.",
             "fix": None if not self.first_run else "Ouvre Claude Desktop puis la page Usage une fois."},
            {"id": "desktop_history", "ok": True, "title": "Historique Claude Desktop",
             "detail": "2 880 mesures sur 30 jours.", "fix": None},
            {"id": "transcripts", "ok": not self.first_run, "title": "Transcriptions",
             "detail": ("Import en cours : 412 / 1 630 fichiers." if self.first_run else
                        "1 630 fichiers, 56 120 requêtes uniques."),
             "fix": None},
            {"id": "database", "ok": True, "title": "Base de données",
             "detail": "48,3 Mo, intégrité vérifiée." if not self.first_run else "9,4 Mo.", "fix": None},
            {"id": "freshness", "ok": not self.stale, "title": "Fraîcheur du quota",
             "detail": "Dernière mesure il y a 4 min." if not self.stale else "Dernière mesure il y a 6 h 36.",
             "fix": None if not self.stale else "Démarre le collecteur, puis ouvre Claude."},
        ]
        out["doctor"] = {"checks": checks}

        config = {
            "tz": "Europe/Paris", "safety_margin_pts": 3.0, "day_start_hour": 4, "busy_hours": [8, 17],
            "plan": "ultra",
            "plans": {"pro": {"label": "Pro", "price_eur": 20.0, "capacity": 1.0},
                      "max": {"label": "Max", "price_eur": 100.0, "capacity": 5.0},
                      "ultra": {"label": "Ultra", "price_eur": 200.0, "capacity": 10.0}},
            "prices": {"fable": [8.0, 40.0, 10.0, 16.0, 0.2], "opus": [4.0, 20.0, 5.0, 8.0, 0.2],
                       "sonnet": [2.0, 10.0, 2.5, 4.0, 0.1], "haiku": [0.1, 0.5, 0.125, 0.2, 0.01]},
            "usd_to_eur": 0.92, "default_pts_per_usd": 0.1, "inform_claude": True,
            "notify": {"enabled": True, "thresholds": True, "threshold_values": [80.0, 90.0, 95.0, 100.0],
                       "p_hit": True, "burst": True, "burst_pts": 4.0, "burst_cooldown_min": 30,
                       "reset_reminder": True, "reset_reminder_hours": [24, 6, 2], "waste_min_pts": 5.0,
                       "reset_done": True},
            "gui": {"close_to_tray": True},
            "scoped_families": ["fable"], "tz_effective": "Europe/Paris",
            "claude_dir": "~/.claude", "claude_desktop_dir": "~/.config/Claude",
            "claude_json": "~/.claude.json", "claude_switch_dir": "~/.claude-switch",
        }
        for p in config["plans"].values():
            p["selectable"] = True
        out["config-get"] = config
        out["config-set"] = config
        cal = {"rows": [
            {"id": 1, "start_ts": 1797375600, "end_ts": 1798498800, "regime": "free",
             "label": "Vacances de Noël"},
            {"id": 2, "start_ts": 1801177200, "end_ts": 1802386800, "regime": "free",
             "label": "Vacances d'hiver"},
        ]}
        if self.name == "will_hit":
            cal["rows"].insert(0, {"id": 3, "start_ts": WINDOW_START - 86400, "end_ts": WINDOW_END + 86400,
                                   "regime": "free", "label": "Pont du 11 novembre"})
        out["calendar-list"] = cal
        out["calendar-add"] = cal
        out["calendar-remove"] = cal
        # Day modes of the current window (`cld api day-list`), and the answer of `day-set`. In
        # fixture mode the GUI then shows the canned week `dashboard.<mode>.json`.
        out["day-list"] = {"rows": [{"date": "2026-11-%02d" % day, "mode": mode}
                                    for day, mode in sorted(self.day_modes.items())]}
        out["day-set"] = {"ok": True}
        # Limit resets held (`cld api reset-list`); in fixture mode the GUI simulates the writes.
        held = {"rows": self.grant_rows()}
        for method in ("reset-list", "reset-add", "reset-remove", "reset-use", "reset-plan"):
            out[method] = held
        out["dashboard"] = dash
        return out

    # --------------------------------------------------------------------------------------------
    def canned_modes(self) -> dict[str, dict]:
        """Day modes of the canned weeks shown after `day-set` in fixture mode, by requested mode:
        "intense" = this scenario with the weekend "à fond" (or, when the weekend is over, today
        and tomorrow), "away" = with three days "absent" (Monday to Wednesday when they are still
        ahead, otherwise the last days of the week), "normal" = every day normal again. A canned
        week keeps the scenario's days of the other kind, so the two can be combined."""
        bounds = [self.day_start]
        while bounds[-1] + 86400 < WINDOW_END:
            bounds.append(bounds[-1] + 86400)
        ahead = [(self.day_key(t), local_parts(t)[0]) for t in bounds]     # (day, weekday), today first
        future = ahead[1:]
        intense = [d for d, wd in ahead if wd >= 5] or [d for d, _ in ahead[:2]]
        away = [d for d, wd in future if wd in (0, 1, 2)]
        if len(away) < 3:
            away = [d for d, _ in future[1:]][-3:] or [d for d, _ in ahead[-1:]]
        keep = lambda kind: {d: m for d, m in self.day_modes0.items() if m == kind}
        return {"normal": {},
                "intense": {**keep("away"), **{d: "intense" for d in intense if d not in keep("away")}},
                "away": {**keep("intense"), **{d: "away" for d in away if d not in keep("intense")}}}


def main() -> None:
    for name, params in SCENARIOS.items():
        g = Gen(name, params)
        dash = g.dashboard()
        d = HERE / name
        d.mkdir(exist_ok=True)
        files = g.api(dash)
        files.pop("dashboard")
        (d / "dashboard.json").write_text(json.dumps(dash, ensure_ascii=False, indent=1) + "\n")
        for method, doc in files.items():
            (d / f"{method}.json").write_text(json.dumps(doc, ensure_ascii=False, indent=1) + "\n")
        # Canned weeks for `day-set` (compact: they are complete dashboards). None when the
        # scenario has no day plan, or when the canned week is the scenario itself.
        canned = 0
        for mode, modes in (g.canned_modes().items() if dash["engine"]["meters"][0]["days"] else ()):
            f = d / f"dashboard.{mode}.json"
            if modes == g.day_modes0:
                f.unlink(missing_ok=True)
                continue
            doc = Gen(name, params, modes).dashboard()
            f.write_text(json.dumps(doc, ensure_ascii=False, separators=(",", ":")) + "\n")
            canned += 1
        print(f"{name}: {len(files) + 1} files, {canned} canned weeks")


if __name__ == "__main__":
    main()
