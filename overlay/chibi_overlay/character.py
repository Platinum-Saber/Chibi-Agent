"""Kryo's character customization: %APPDATA%\\ChibiAgent\\character.toml, written by the Customize window.

It sits beside the hand-edited user config.toml (which it never touches) and
layers over the repo's rig maps and defaults:

    outfit = "casual_coat"            # the outfit she wears at start

    [behaviour]                       # eye follow, blink, idle moments, sleep, effects
    gaze = true
    sleep_after_s = 60.0

    [outfits.casual_coat]             # per outfit: size, walking speed and mood -> clip overrides
    height_dip = 320
    walk_px_s = 90                    # px/s at 100 % scaling (walking home and wandering)
    [outfits.casual_coat.moods]
    walking = { motion = "Dance", expression = "happy" }

    [voice]                           # only when saved: overrides config.toml's [voice] F5 defaults
    engine = "kokoro"                 # "f5" (her cloned voice) or "kokoro" (preset voices)
    voice = "bf_emma"                 # f5: a reference .wav path ("" = config's); kokoro: a voice id
    speed = 0.9

    [sequences.Walk]                  # sprite sequences (chibi_overlay/sprites.py)
    frames = [["poses/walk_contact_left", 0.15], ["poses/walk_pass_left", 0.15]]
    loop = true

Pure Python; the stage applies it, the sprite models take the sequences and behaviour.
"""
from __future__ import annotations

import json
import logging
import re
import tomllib
from dataclasses import asdict, dataclass, field, fields, replace
from pathlib import Path

from .body.motion import Clip, RigMap

log = logging.getLogger(__name__)
FILE_NAME = "character.toml"


@dataclass
class Behaviour:
    gaze: bool = True           # eyes move at all (sprite packs with gaze art)
    look_at: str = "clicks"     # what she looks at: "clicks" (where Kryo last clicked), "cursor" or "off"
    look_hold_s: float = 4.0    # how long she keeps looking at a click
    gaze_reach: float = 0.45    # x her canvas width: how far out the cursor counts as fully to one side
    blink_min_s: float = 2.0
    blink_max_s: float = 6.0
    moment_min_s: float = 8.0   # gap between idle moments (wave, stretch, sit, wander...)
    moment_max_s: float = 20.0
    sleep_after_s: float = 60.0  # untouched this long: she falls asleep
    effects: bool = True        # zzz, sparkles, notes, hearts, "!"
    sounds: bool = True         # UI sounds (tray -> Sound effects); her voice reactions follow Mute voice
    home_x: float = -1.0        # her home spot on the taskbar (Alt+drag her there), desktop px; -1: the default
    home_y: float = -1.0
    dance_words: str = ""       # extra words/artists (comma-separated) that make a track "excited" (body/music.py)
    panel_font: str = ""        # her text panel's font family; "" = the default (hud.PANEL_FONTS)
    panel_font_size: float = 11.5


@dataclass
class VoiceSettings:
    engine: str = "f5"  # "f5" | "kokoro"
    voice: str = ""     # f5: reference .wav path ("" = config.toml's); kokoro: voice id
    speed: float = 0.90
    nfe: int = 8        # f5 only


@dataclass
class OutfitTweaks:
    height_dip: int | None = None
    mask: bool = False  # drawn outfits: the mask worn on her head (off for now: sprites.MASK_ENABLED)
    sword: bool = True  # drawn outfits: the sheathed sword at her hip
    walk: str = ""      # drawn outfits: the walk set (a folder with walk.json); "" = the newest
    moods: dict[str, dict] = field(default_factory=dict)    # mood -> {motion, expression}
    moments: dict[str, dict] = field(default_factory=dict)  # moment -> {motion, expression}
    walk_px_s: int | None = None  # walking speed in DIPs/s; None: the rig map's (or the stage default)


@dataclass(frozen=True)
class WheelSlot:
    """One of the pose wheel's 8 slots (Raphael Studio's Wheel tab; character.toml [wheel] slots)."""
    label: str
    plays: str                    # perform:<stage.PERFORM key> | clip:<clips.gd slot> | take:<file under anims/mixamo>
    hold_s: float | None = None   # clip/take: how long she plays it (None: stage.WHEEL_HOLD_S)
    fallback_2d: str = ""         # clip/take on the 2D art: a rig-map mood to play instead ("" = happy)
    icon: str = ""                # a PNG (the studio renders one); "" = the perform key's built-in icon


WHEEL_SLOTS = 8
# today's wheel, clockwise from the top (wheel.POSES)
DEFAULT_WHEEL = tuple(WheelSlot(label, f"perform:{key}") for key, label in (
    ("wave", "Wave"), ("cheer", "Cheer"), ("think", "Think"), ("look_around", "Look around"),
    ("stretch", "Stretch"), ("dance", "Dance"), ("sit", "Sit"), ("sleep", "Sleep")))
_PLAYS = re.compile(r"^(perform|clip|take):\S.*$")


@dataclass
class Character:
    outfit: str | None = None
    behaviour: Behaviour = field(default_factory=Behaviour)
    outfits: dict[str, OutfitTweaks] = field(default_factory=dict)
    sequences: dict[str, dict] = field(default_factory=dict)  # name -> {frames, loop, effect}
    voice: VoiceSettings | None = None  # None: config.toml's [voice] as is
    wheel: tuple[WheelSlot, ...] | None = None  # None: DEFAULT_WHEEL

    @property
    def wheel_slots(self) -> tuple[WheelSlot, ...]:
        return self.wheel or DEFAULT_WHEEL

    def tweaks(self, outfit: str) -> OutfitTweaks:
        return self.outfits.setdefault(outfit, OutfitTweaks())


# --- applying ---------------------------------------------------------------------------------------
def _clip(d: dict) -> Clip:
    return Clip(d.get("motion") or None, d.get("index"), d.get("expression") or None)


def apply_to_map(rig: RigMap, tw: OutfitTweaks | None) -> RigMap:
    """The outfit's rig map with Kryo's size and clip overrides on top."""
    if tw is None:
        return rig
    height = int(tw.height_dip) if tw.height_dip else rig.height_dip
    return replace(
        rig,
        height_dip=height,
        walk_speed=tw.walk_px_s / height if tw.walk_px_s else rig.walk_speed,
        moods={**rig.moods, **{k: _clip(v) for k, v in tw.moods.items()}},
        moments={**rig.moments, **{k: _clip(v) for k, v in tw.moments.items()}},
    )


# --- reading ----------------------------------------------------------------------------------------
def _behaviour(d: dict) -> Behaviour:
    b = Behaviour()
    for f in fields(Behaviour):
        if f.name in d:
            default = getattr(b, f.name)
            try:
                if f.name in ("dance_words", "panel_font"):
                    setattr(b, f.name, str(d[f.name]))
                elif isinstance(default, str):
                    if d[f.name] in ("clicks", "cursor", "off"):
                        setattr(b, f.name, d[f.name])
                else:
                    setattr(b, f.name, bool(d[f.name]) if isinstance(default, bool) else float(d[f.name]))
            except (TypeError, ValueError):
                log.warning("character.toml: bad behaviour.%s = %r", f.name, d[f.name])
    return b


def _clips(d) -> dict[str, dict]:
    if not isinstance(d, dict):
        return {}
    return {k: {kk: v[kk] for kk in ("motion", "expression", "index") if kk in v}
            for k, v in d.items() if isinstance(v, dict)}


def _positive_int(v) -> int | None:
    return int(v) if isinstance(v, (int, float)) and not isinstance(v, bool) and v > 0 else None


# Outfits renamed for v0.1.1: saved settings under the old names carry over
RENAMED = {"casual_coat": "chibi", "teen_3d": "rimuru", "teen_3d_ruby": "raphael"}


def parse(d: dict) -> Character:
    outfits = {}
    saved = d.get("outfits") or {}
    for name, t in saved.items():
        if name in RENAMED and RENAMED[name] in saved:  # already saved under the new name
            continue
        name = RENAMED.get(name, name)
        if isinstance(t, dict):
            h = t.get("height_dip")
            outfits[name] = OutfitTweaks(int(h) if isinstance(h, (int, float)) and h > 0 else None,
                                         bool(t.get("mask", False)), bool(t.get("sword", True)),
                                         str(t.get("walk", "")),
                                         _clips(t.get("moods")), _clips(t.get("moments")),
                                         _positive_int(t.get("walk_px_s")))
    seqs = {}
    for name, t in (d.get("sequences") or {}).items():
        if isinstance(t, dict) and isinstance(t.get("frames"), list):
            frames = [[str(f[0]), float(f[1])] for f in t["frames"]
                      if isinstance(f, list) and len(f) == 2 and isinstance(f[1], (int, float))]
            seqs[name] = {"frames": frames, "loop": bool(t.get("loop", False)), "effect": t.get("effect") or ""}
            for k in ("prop", "seat"):  # absent: the built-in choice; "": none
                if isinstance(t.get(k), str):
                    seqs[name][k] = t[k]
    outfit = RENAMED.get(d.get("outfit"), d.get("outfit"))
    return Character(outfit if isinstance(outfit, str) and outfit else None,
                     _behaviour(d.get("behaviour") or {}), outfits, seqs, _voice(d.get("voice")),
                     _wheel(d.get("wheel")))


def _wheel(d) -> tuple[WheelSlot, ...] | None:
    """[wheel] slots: exactly 8 {label, plays, hold_s?, fallback_2d?, icon?}; anything else -> the default."""
    if not isinstance(d, dict) or "slots" not in d:
        return None
    slots = d["slots"]
    if not isinstance(slots, list) or len(slots) != WHEEL_SLOTS:
        raise ValueError(f"[wheel] slots must be {WHEEL_SLOTS} slots")
    out = []
    for s in slots:
        if not isinstance(s, dict) or not isinstance(s.get("label"), str) or not _PLAYS.match(str(s.get("plays", ""))):
            raise ValueError(f"bad wheel slot {s!r}: needs label and plays = perform:/clip:/take:")
        hold = s.get("hold_s")
        if hold is not None and (isinstance(hold, bool) or not isinstance(hold, (int, float)) or not 0.5 <= hold <= 600):
            raise ValueError(f"bad wheel slot hold_s {hold!r} (0.5-600 s)")
        out.append(WheelSlot(s["label"].strip()[:24] or "?", s["plays"], float(hold) if hold is not None else None,
                             str(s.get("fallback_2d", "")), str(s.get("icon", ""))))
    return tuple(out)


def _voice(d) -> VoiceSettings | None:
    if not isinstance(d, dict):
        return None
    v = VoiceSettings()
    if d.get("engine") in ("f5", "kokoro"):
        v.engine = d["engine"]
    if isinstance(d.get("voice"), str):
        v.voice = d["voice"]
    try:
        v.speed = float(d.get("speed", v.speed))
        v.nfe = int(d.get("nfe", v.nfe))
    except (TypeError, ValueError):
        log.warning("character.toml: bad voice speed/nfe")
    return v


def load_safe(d: dict) -> Character:
    """parse(), but a bad [wheel] falls back to the default wheel instead of failing everything."""
    try:
        return parse(d)
    except ValueError as e:
        log.warning("character.toml: %s; the default wheel", e)
        return parse({k: v for k, v in d.items() if k != "wheel"})


def load(path: Path) -> Character:
    """Kryo's saved customization, or the defaults when there is none (or it can't be read)."""
    try:
        return load_safe(tomllib.loads(path.read_text(encoding="utf-8")))
    except FileNotFoundError:
        return Character()
    except (OSError, ValueError) as e:  # tomllib.TOMLDecodeError is a ValueError
        log.warning("character.toml unreadable, using defaults: %s", e)
        return Character()


# --- writing (a small TOML writer: strings, numbers, bools, lists, inline tables) --------------------
_BARE = re.compile(r"^[A-Za-z0-9_-]+$")


def _key(k: str) -> str:
    return k if _BARE.match(k) else json.dumps(k)


def _value(v) -> str:
    if isinstance(v, bool):
        return "true" if v else "false"
    if isinstance(v, (int, float)):
        return repr(round(v, 4)) if isinstance(v, float) else str(v)
    if isinstance(v, str):
        return json.dumps(v, ensure_ascii=False)  # JSON string escapes are valid TOML basic strings
    if isinstance(v, (list, tuple)):
        return "[" + ", ".join(_value(x) for x in v) + "]"
    if isinstance(v, dict):
        return "{ " + ", ".join(f"{_key(k)} = {_value(x)}" for k, x in v.items() if x is not None) + " }"
    raise TypeError(f"can't write {type(v).__name__} to TOML")


def dumps(ch: Character) -> str:
    out = ["# Raphael's customization, written by tray -> Customize Raphael. Edits here are kept",
           "# until the next Save from that window.", ""]
    if ch.outfit:
        out += [f"outfit = {_value(ch.outfit)}", ""]
    out.append("[behaviour]")
    out += [f"{k} = {_value(v)}" for k, v in asdict(ch.behaviour).items()]
    for name, tw in ch.outfits.items():
        out += ["", f"[outfits.{_key(name)}]"]
        if tw.height_dip:
            out.append(f"height_dip = {int(tw.height_dip)}")
        if tw.walk_px_s:
            out.append(f"walk_px_s = {int(tw.walk_px_s)}")
        out += [f"mask = {_value(tw.mask)}", f"sword = {_value(tw.sword)}"]
        if tw.walk:
            out.append(f"walk = {_value(tw.walk)}")
        for table in ("moods", "moments"):
            clips = getattr(tw, table)
            if clips:
                out += ["", f"[outfits.{_key(name)}.{table}]"]
                out += [f"{_key(k)} = {_value(v)}" for k, v in clips.items()]
    if ch.voice is not None:
        out += ["", "[voice]"] + [f"{k} = {_value(v)}" for k, v in asdict(ch.voice).items()]
    if ch.wheel is not None:
        out += ["", "[wheel]", "slots = ["]
        out += [f"  {_value({k: v for k, v in asdict(s).items() if v not in (None, '')})}," for s in ch.wheel]
        out.append("]")
    for name, s in ch.sequences.items():
        out += ["", f"[sequences.{_key(name)}]", f"frames = {_value(s.get('frames', []))}",
                f"loop = {_value(bool(s.get('loop', False)))}"]
        if s.get("effect"):
            out.append(f"effect = {_value(s['effect'])}")
        for k in ("prop", "seat"):
            if k in s:
                out.append(f"{k} = {_value(s[k])}")
    return "\n".join(out) + "\n"


def save(ch: Character, path: Path) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_suffix(".tmp")
    tmp.write_text(dumps(ch), encoding="utf-8")
    tmp.replace(path)
