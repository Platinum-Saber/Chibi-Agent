"""WebSocket messages between agent, overlay and voice (docs/architecture.md -> IPC).

Every frame is one JSON object: {"t": <type>, "id": <uuid>, "ts": <ms>, ...payload}.
Bump VERSION when a message changes shape; `hello` carries it and the agent
refuses a client on another version.
"""
from __future__ import annotations

import time
import uuid
from typing import Annotated, Literal, Union

from pydantic import BaseModel, ConfigDict, Field, TypeAdapter

VERSION = 4  # 2: tray commands, state, memory items (M6); 3: Google sign-in (M5); 4: outfits
# (voice_tune / voice_test / react / restart / Speak.only_cached were added without a bump: new types
# or optional fields, no existing shape changed)

Role = Literal["overlay", "voice"]
Form = Literal["chibi", "serious"]
Mood = Literal[
    "idle", "listening", "thinking", "talking", "happy", "working", "confirm",
    "briefing", "alert", "surprised", "pout", "upset", "sleepy",
]


def _now_ms() -> int:
    return int(time.time() * 1000)


class Msg(BaseModel):
    model_config = ConfigDict(extra="forbid", frozen=True)
    id: str = Field(default_factory=lambda: uuid.uuid4().hex)
    ts: int = Field(default_factory=_now_ms)


# --- handshake (client -> agent, agent -> client) ---------------------------------
class Hello(Msg):
    t: Literal["hello"] = "hello"
    role: Role
    token: str
    version: int = VERSION


class Welcome(Msg):
    t: Literal["welcome"] = "welcome"


class Quit(Msg):
    t: Literal["quit"] = "quit"


# --- agent -> overlay -----------------------------------------------------------
class MoodReq(Msg):
    t: Literal["mood"] = "mood"
    mood: Mood
    priority: int = 0
    ttl_ms: int = 0


class FormReq(Msg):
    t: Literal["form"] = "form"
    form: Form
    sticky: bool = False


class OutfitReq(Msg):
    """Change into another outfit (a name from `outfit_state.outfits`); she keeps form and mood.
    `keep` (Raphael Studio): also make it the outfit she starts in (character.toml)."""
    t: Literal["outfit"] = "outfit"
    outfit: str
    keep: bool = False


class BodyReq(Msg):
    """Her 2D art or her 3D model (Raphael Studio, as the tray's switch); remembered in character.toml."""
    t: Literal["body"] = "body"
    body: Literal["2d", "3d"]


class ClipsReload(Msg):
    """Raphael Studio changed her 3D clips (clip_sources.cfg or a new take): the overlay tells its
    Godot renderers to load them again (raphael.gd load_sources)."""
    t: Literal["clips_reload"] = "clips_reload"


class CharacterGet(Msg):
    """Raphael Studio asks for her customization (answered with `character_state`)."""
    t: Literal["character_get"] = "character_get"


class CharacterPatch(Msg):
    """Raphael Studio changes part of her customization: merged into character.toml's tables (the same
    shape: behaviour, outfits.<name>), checked by character.parse, applied live and saved."""
    t: Literal["character_patch"] = "character_patch"
    patch: dict = {}


class CharacterState(Msg):
    """Her customization as character.toml's tables, what she wears and her body (overlay -> agent -> studio)."""
    t: Literal["character_state"] = "character_state"
    character: dict = {}
    outfit: str = ""
    body: str = ""
    ok: bool = True
    error: str = ""


class Bubble(Msg):
    t: Literal["bubble"] = "bubble"
    text: str
    stream: bool = False
    done: bool = True


class Hud(Msg):
    t: Literal["hud"] = "hud"
    title: str
    items: list[str] = []
    progress: float | None = None


class Confirm(Msg):
    t: Literal["confirm"] = "confirm"
    call_id: str
    tool: str
    summary: str
    detail: str = ""


class Cloud(Msg):
    t: Literal["cloud"] = "cloud"
    items: list[str] = []


class Hand(Msg):
    """The webcam hand cursor (raphael-vision via the agent's gestures.rs), desktop px. Pinching
    over her picks her up like a mouse press; opening the hand lets go (a fast move throws her)."""
    t: Literal["hand"] = "hand"
    visible: bool = True
    x: float = 0.0
    y: float = 0.0
    pinch: bool = False
    hand: int = 0  # the tracked hand (not `id`: every message's own id is a string)


class Pose(Msg):
    """Play one of the pose wheel's performances (stage.PERFORM), e.g. waving back at a wave."""
    t: Literal["pose"] = "pose"
    name: str


class Visibility(Msg):
    t: Literal["visibility"] = "visibility"
    hidden: bool
    reason: str = ""


# --- overlay -> agent -----------------------------------------------------------
class MoodAck(Msg):
    t: Literal["mood_ack"] = "mood_ack"
    req_id: str
    accepted: bool


class ConfirmResult(Msg):
    t: Literal["confirm_result"] = "confirm_result"
    call_id: str
    ok: bool


class Touch(Msg):
    t: Literal["poke", "hold", "drop"]
    x: float
    y: float
    speed: float = 0.0


class React(Msg):
    """Something happened to her body (poked, picked up, fell asleep, a wheel pose...): the agent
    may answer with a short voice reaction (chibi_shared.reactions). `picked`: Saber chose it on
    the pose wheel, so it always gets a line; automatic idle moments only sometimes."""
    t: Literal["react"] = "react"
    event: str
    picked: bool = False


class TextInput(Msg):
    t: Literal["text_input"] = "text_input"
    text: str


class FileDrop(Msg):
    t: Literal["file_drop"] = "file_drop"
    paths: list[str]


class Fullscreen(Msg):
    t: Literal["fullscreen"] = "fullscreen"
    active: bool
    exe: str = ""


class OutfitState(Msg):
    """What she wears and can wear: on connect, after each change, and as a refusal (ok=False)."""
    t: Literal["outfit_state"] = "outfit_state"
    outfit: str
    outfits: list[str] = []
    ok: bool = True
    error: str = ""
    body: str = ""                # "2d" / "3d": the body she wears now (Raphael Studio)
    form: str = ""                # "chibi" / "serious"
    kinds: dict[str, str] = {}    # outfit -> "2d" / "3d"


CommandName = Literal[
    "toggle_visible", "mute", "unmute", "gaming_on", "gaming_off", "memory_list", "memory_delete",
    "open_settings", "autostart_on", "autostart_off", "google_signin", "google_signout", "notif_access", "quit",
    "restart",  # quit, then a fresh agent (which restarts the overlay and voice)
    "voice_test",  # arg: a line for her to say in the current voice (Customize window)
]


class VoiceTune(Msg):
    """Her voice, chosen in the Customize window (overlay -> agent -> voice). The agent keeps
    the last one and resends it when the voice process (re)connects."""
    t: Literal["voice_tune"] = "voice_tune"
    engine: Literal["f5", "kokoro"] = "f5"
    voice: str = ""      # f5: a reference .wav path ("" = config.toml's); kokoro: a voice id (bf_emma)
    speed: float = 0.90
    nfe: int = 8         # f5 only: diffusion steps (quality vs speed)


class VoiceSet(Msg):
    """Her voice, chosen in Raphael Studio (studio -> agent -> overlay): the overlay keeps it in
    character.toml, so it sends it again as `voice_tune` every time it connects."""
    t: Literal["voice_set"] = "voice_set"
    engine: Literal["f5", "kokoro"] = "f5"
    voice: str = ""
    speed: float = 0.90
    nfe: int = 8


class Command(Msg):
    """A tray-menu action (overlay -> agent)."""
    t: Literal["command"] = "command"
    name: CommandName
    arg: str = ""


# --- agent -> overlay: tray support -------------------------------------------------
class State(Msg):
    """What the tray's check marks show; sent on connect and on every change."""
    t: Literal["state"] = "state"
    muted: bool = False
    gaming: bool = False
    vision: bool = False  # webcam gestures on (raphael-vision)
    autostart: bool = False
    google_accounts: list[str] = []  # signed-in Google accounts (M5)
    notif_access: str = "unknown"  # Windows notification access: allowed | denied | unspecified | unknown


class MemoryItems(Msg):
    t: Literal["memory_items"] = "memory_items"
    items: list[tuple[int, str]] = []


# --- agent <-> voice ------------------------------------------------------------
class Ptt(Msg):
    t: Literal["ptt"] = "ptt"
    down: bool


class Transcript(Msg):
    t: Literal["transcript"] = "transcript"
    text: str
    ms: int


class Speak(Msg):
    t: Literal["speak"] = "speak"
    utt_id: str
    text: str
    clip: str | None = None  # name of a pre-rendered clip to play instead of synthesising
    only_cached: bool = False  # a reaction: play the clip if it's rendered, else skip (never synthesise)


class SpeakState(Msg):
    t: Literal["speak_state"] = "speak_state"
    utt_id: str
    state: Literal["start", "end", "cancel"]


class Stop(Msg):
    t: Literal["stop"] = "stop"


class Load(Msg):
    t: Literal["load", "unload"]
    what: Literal["stt", "tts", "all"] = "all"
    # "memory": memory relief (agent memrelief.py). Only F5 goes (Kokoro stays) and it
    # reloads by itself when speech needs it; gaming mode's plain unload stays unloaded.
    reason: str = ""


# --- voice -> overlay (relayed by the agent) -------------------------------------
class Lip(Msg):
    t: Literal["lip"] = "lip"
    rms: float


Message = Annotated[
    Union[Hello, Welcome, Quit, MoodReq, FormReq, OutfitReq, Bubble, Hud, Confirm, Cloud, Visibility, Hand, Pose,
          MoodAck, ConfirmResult, Touch, React, TextInput, FileDrop, Fullscreen, OutfitState, Command, State,
          MemoryItems, VoiceTune, VoiceSet, BodyReq, CharacterGet, CharacterPatch, CharacterState, ClipsReload,
          Ptt, Transcript, Speak, SpeakState, Stop, Load, Lip],
    Field(discriminator="t"),
]
_adapter: TypeAdapter[Message] = TypeAdapter(Message)


def encode(msg: Msg) -> str:
    return msg.model_dump_json()


def decode(raw: str | bytes) -> Message:
    return _adapter.validate_json(raw)
