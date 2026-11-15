"""Changing outfits on the stage: queued, played behind the puff, keeps form/mood/facing."""
from pathlib import Path

import pytest

from chibi_overlay import outfits, stage as stage_mod
from chibi_overlay.body.brain import Mood
from chibi_overlay.body.physics import Rect
from chibi_overlay.env import Ground
from chibi_shared.protocol import FormReq, OutfitReq, OutfitState

PKG = Path(__file__).resolve().parents[1]


class FakeGround(Ground):
    def __init__(self, own):
        self.own = own
        self.mons = [(Rect(0, 0, 1920, 1080), Rect(0, 0, 1920, 1040), True)]
        self.window = None
        self.feet_y = 0.0

    def refresh(self):
        pass


class FakeMedia:
    playing = False
    now = None

    def stop(self):
        pass


class FakeLink:
    def __init__(self):
        self.sent = []

    def send(self, msg):
        self.sent.append(msg)

    def states(self):
        return [m for m in self.sent if isinstance(m, OutfitState)]


@pytest.fixture
def st(monkeypatch, tmp_path):
    monkeypatch.setattr(stage_mod, "Ground", FakeGround)
    monkeypatch.setattr(stage_mod, "MediaWatcher", FakeMedia)
    for n in ("haru", "mao"):
        (tmp_path / f"{n}.model3.json").write_text("{}")
    w = outfits.parse({
        "outfit": "robe", "chibi_map": "rigs/haru.toml", "serious_map": "rigs/mao.toml",
        "outfits": {
            "robe": {"chibi_rig": str(tmp_path / "haru.model3.json"), "serious_rig": str(tmp_path / "mao.model3.json")},
            "coat": {"chibi_rig": str(tmp_path / "mao.model3.json"), "chibi_map": "rigs/mao.toml",
                     "serious_rig": str(tmp_path / "haru.model3.json"), "serious_map": "rigs/haru.toml"},
            "cape": {"chibi_rig": str(tmp_path / "gone.model3.json"), "serious_rig": str(tmp_path / "mao.model3.json")},
        },
    })
    s = stage_mod.Stage(w, PKG, 1.0, FakeLink(), own_windows=set())
    s.size = {"chibi": (140.0, 40.0), "serious": (420.0, 90.0)}
    return s


def _run_puff(s):
    """Tick until the puff has started, then step it to the end."""
    s.tick((0, 0))
    assert s.transform_t0 is not None
    s.transform_t0 -= stage_mod.TRANSFORM_S / 2  # jump to the midpoint
    s._step_transform(s.transform_t0 + stage_mod.TRANSFORM_S / 2, 0.0)
    s.transform_t0 -= stage_mod.TRANSFORM_S
    # + a margin: with a large time.monotonic() (days of uptime) t0 + T - t0 can round below T
    s._step_transform(s.transform_t0 + stage_mod.TRANSFORM_S + 1e-3, 0.0)


def test_starts_in_the_configured_outfit(st):
    assert st.outfit == "robe"
    assert st.rig_paths["chibi"].endswith("haru.model3.json")
    assert st.rigs["serious"].height_dip == 420


def test_announces_what_she_wears(st):
    st.send_outfit_state()
    (m,) = st.link.states()
    assert m.ok and m.outfit == "robe" and m.outfits == ["robe", "coat", "cape"]


def test_unknown_outfit_is_refused(st):
    st.on_message(OutfitReq(outfit="tuxedo"))
    (m,) = st.link.states()
    assert not m.ok and "tuxedo" in m.error and m.outfit == "robe"
    assert st._outfit_next is None


def test_missing_model_is_refused(st):
    st.request_outfit("cape")
    (m,) = st.link.states()
    assert not m.ok and "gone.model3.json" in m.error
    assert st._outfit_next is None


def test_same_outfit_just_acks(st):
    st.request_outfit("robe")
    (m,) = st.link.states()
    assert m.ok and m.outfit == "robe"
    assert st._outfit_next is None


def test_switch_happens_behind_the_puff_and_keeps_her_state(st):
    st.facing_left = True
    st.brain.mood = Mood.HAPPY
    gen = st.outfit_gen
    st.on_message(OutfitReq(outfit="coat"))
    assert st.outfit == "robe" and not st.link.states()  # queued, not yet worn

    st.tick((0, 0))
    assert st.transform_t0 is not None and st.outfit == "robe"  # the puff has started
    st.transform_t0 -= stage_mod.TRANSFORM_S / 2 + 0.01
    st._step_transform(st.transform_t0 + stage_mod.TRANSFORM_S / 2 + 0.01, 0.0)

    assert st.outfit == "coat" and st.outfit_gen == gen + 1
    assert st.rig_paths["chibi"].endswith("mao.model3.json")
    assert st.rigs["chibi"].height_dip == 420
    assert st.geom == {}  # the windows re-measure the new models
    assert st.form == "chibi" and st.facing_left
    (m,) = st.link.states()
    assert m.ok and m.outfit == "coat"


def test_switch_waits_while_she_is_dragged(st):
    st.request_outfit("coat")
    st.dragging = True
    st.tick((0, 0))
    assert st.transform_t0 is None and st._outfit_next is not None
    st.dragging = False
    _run_puff(st)
    assert st.outfit == "coat" and st.transform_t0 is None


def test_switch_keeps_the_serious_form(st):
    st.on_message(FormReq(form="serious", sticky=True))
    _run_puff(st)  # the form transform
    assert st.form == "serious"
    st.request_outfit("coat")
    _run_puff(st)
    assert st.form == "serious" and st.outfit == "coat"


def test_chibi_only_never_turns_serious(st):
    st.chibi_only_cfg = True
    st.brain.mood = Mood.WORKING
    st.serious_until = 1e12
    st.on_message(FormReq(form="serious", sticky=True))
    st.tick((0, 0))
    assert st.transform_t0 is None and st.form == "chibi"


def test_work_doesnt_transform_her_unless_auto_serious(st):
    st.brain.mood = Mood.WORKING
    st.serious_until = 1e12
    st.tick((0, 0))
    assert st.transform_t0 is None and st.form == "chibi"  # Saber: no transform while conversing
    assert st.panels_on_chibi  # so her task panel and confirm buttons show beside the chibi
    st.auto_serious = True
    st.tick((0, 0))
    assert st.transform_t0 is not None and not st.panels_on_chibi


def test_asked_for_she_still_changes_form(st):
    st.on_message(FormReq(form="serious", sticky=True))  # "serious mode"
    _run_puff(st)
    assert st.form == "serious"


def test_one_model_in_both_forms_never_transforms(st, tmp_path):
    from dataclasses import replace
    o = st.wardrobe.outfits[st.outfit]
    st.wardrobe.outfits[st.outfit] = replace(o, rigs={"chibi": o.rigs["chibi"], "serious": o.rigs["chibi"]})
    st.on_message(FormReq(form="serious", sticky=True))
    st.tick((0, 0))
    assert st.chibi_only and st.transform_t0 is None and st.form == "chibi"



def test_she_looks_where_you_click_then_ahead(st, monkeypatch):
    st.tick((100, 200), pressed=False)
    assert st.gaze_target() is None
    st.tick((300, 400), pressed=True)
    assert st.gaze_target() == (300, 400)
    st.tick((500, 500), pressed=True)  # still held: not a new click
    assert st.gaze_target() == (300, 400)
    later = st.look_at[2] + st.character.behaviour.look_hold_s + 0.1
    monkeypatch.setattr(stage_mod.time, "monotonic", lambda: later)
    assert st.gaze_target() is None
    st.character.behaviour.look_at = "cursor"
    assert st.gaze_target() == st.cursor


def test_excited_music_picks_the_excited_dance(st):
    from chibi_overlay.body.music import Track
    from chibi_overlay.body.motion import Clip
    rig = st.rigs["chibi"]
    st.rigs = {**st.rigs, "chibi": type(rig)(rig.height_dip, {**rig.moods, "dancing": Clip("DanceVibe"),
                                                                "dancing_excited": Clip("DanceExcited")}, rig.moments)}
    st.brain.mood = Mood.DANCING
    st.media.playing, st.media.now = True, Track("Clair de Lune", "Debussy")
    assert st.clip("chibi").motion == "DanceVibe"
    st.media.now = Track("Levels", "Avicii")
    assert st.clip("chibi").motion == "DanceExcited"
    st.character.behaviour.dance_words = "debussy"
    st.media.now = Track("Clair de Lune", "Debussy")
    assert st.clip("chibi").motion == "DanceExcited"
    st.brain.mood = Mood.IDLE
    assert st.clip("chibi").motion != "DanceExcited"


def test_a_long_press_giggles_once_and_a_poke_reacts(st):
    import time
    from chibi_shared.protocol import React
    st.press = (500.0, 500.0, time.monotonic() - stage_mod.LONG_PRESS_S - 0.1)
    st.tick((500, 500), pressed=True)
    st.tick((500, 500), pressed=True)
    assert [m.event for m in st.link.sent if isinstance(m, React)] == ["giggle"]  # HAPPY itself stays quiet
    st.press = None
    st.brain.poke(int(time.monotonic() * 1000) + 5000)
    st.tick((500, 500))
    assert [m.event for m in st.link.sent if isinstance(m, React)] == ["giggle", "poke"]


def test_alt_drag_moves_her_home_and_it_is_saved(st, monkeypatch, tmp_path):
    from chibi_overlay import character
    monkeypatch.setattr(stage_mod.paths, "DATA", tmp_path)
    default = st.home
    st.press_at(st.physics.x, st.physics.y - 50, alt=True)
    st.move_to(700, 400)
    st.release_at(700, 400)
    assert st.home[1] == 1040 and abs(st.home[0] - st.physics.x) < 1 and st.home != default  # on the taskbar line
    saved = character.load(tmp_path / character.FILE_NAME).behaviour
    assert (saved.home_x, saved.home_y) == st.home
    st.apply_character(character.load(tmp_path / character.FILE_NAME))
    assert st.home == (saved.home_x, saved.home_y)  # kept across a restart


def test_a_plain_drag_keeps_her_home_and_a_stale_spot_is_ignored(st):
    from chibi_overlay import character
    default = st.home
    st.press_at(st.physics.x, st.physics.y - 50)
    st.move_to(700, 400)
    st.release_at(700, 400)
    assert st.home == default
    ch = character.Character()
    ch.behaviour.home_x, ch.behaviour.home_y = 5000.0, 1040.0  # a monitor that's gone
    st.apply_character(ch)
    assert st.home == default


def test_a_home_spot_left_of_the_primary_monitor_is_kept(st):
    from chibi_overlay import character
    st.ground.mons.append((Rect(-1920, 0, 0, 1080), Rect(-1920, 0, 0, 1040), False))
    ch = character.Character()
    ch.behaviour.home_x, ch.behaviour.home_y = -500.0, 1040.0
    st.apply_character(ch)
    assert st.home == (-500.0, 1040.0)


def test_unplugging_her_monitor_brings_her_home_and_keeps_the_saved_spot(st, monkeypatch):
    from chibi_overlay import character, env
    laptop = (Rect(0, 0, 1920, 1080), Rect(0, 0, 1920, 1040), True)
    outer = (Rect(1920, 0, 3840, 1080), Rect(1920, 0, 3840, 1040), False)
    monkeypatch.setattr(env, "monitors", lambda: [laptop, outer])
    st.monitors_changed()
    ch = character.Character()
    ch.behaviour.home_x, ch.behaviour.home_y = 3000.0, 1040.0
    st.apply_character(ch)
    st.physics.place(*st.home)

    monkeypatch.setattr(env, "monitors", lambda: [laptop])
    st.monitors_changed()
    assert st.feet == st.home == st.ground.home()
    assert len(st.physics.monitors) == 1
    assert ch.behaviour.home_x == 3000.0

    monkeypatch.setattr(env, "monitors", lambda: [laptop, outer])
    st.monitors_changed()
    assert st.home == (3000.0, 1040.0)  # plugged back in: her spot again


def test_a_moment_with_no_monitors_keeps_the_list(st, monkeypatch):
    from chibi_overlay import env
    before = list(st.ground.mons)
    monkeypatch.setattr(env, "monitors", lambda: [])
    st.monitors_changed()
    assert st.ground.mons == before


def test_a_reaction_doesnt_bring_back_her_last_words(st):
    import time
    from chibi_shared.protocol import Bubble, Lip
    st.on_message(Bubble(text="Answer. It is 17:09.", stream=False, done=True))
    now = time.monotonic()
    st.ov.bubble_until = now - 1  # the reply's panel has expired
    st.reacting_until = now + 2   # she was just picked up: "Where are we going?"
    st.on_message(Lip(rms=0.4))
    assert st.ov.bubble_until < now  # still gone
    st.reacting_until = 0.0
    st.on_message(Lip(rms=0.4))
    assert st.ov.bubble_until < now  # expired words don't come back for later speech either
    st.on_message(Bubble(text="Answer. Two.", stream=False, done=False))
    st.on_message(Lip(rms=0.4))
    assert st.ov.bubble_until > now  # a live reply stays up while she speaks it


def test_a_voice_from_the_studio_is_kept_in_character_toml(st, monkeypatch, tmp_path):
    from chibi_overlay import character
    from chibi_shared.protocol import VoiceSet
    monkeypatch.setattr(stage_mod.paths, "DATA", tmp_path)
    st.on_message(VoiceSet(engine="kokoro", voice="bf_emma", speed=1.05, nfe=8))
    assert st.character.voice == character.VoiceSettings("kokoro", "bf_emma", 1.05, 8)
    saved = character.load(tmp_path / character.FILE_NAME)
    assert saved.voice == character.VoiceSettings("kokoro", "bf_emma", 1.05, 8)


def test_studio_reads_and_patches_her_customization(st, monkeypatch, tmp_path):
    from chibi_overlay import character
    from chibi_shared.protocol import CharacterGet, CharacterPatch, CharacterState
    monkeypatch.setattr(stage_mod.paths, "DATA", tmp_path)
    st.on_message(CharacterGet())
    (m,) = [x for x in st.link.sent if isinstance(x, CharacterState)]
    assert m.ok and m.outfit == "robe" and m.body == "2d" and "behaviour" in m.character
    st.on_message(CharacterPatch(patch={"behaviour": {"effects": False}, "outfits": {"robe": {"height_dip": 400, "sword": False}}}))
    m = [x for x in st.link.sent if isinstance(x, CharacterState)][-1]
    assert m.ok, m.error
    assert st.character.behaviour.effects is False
    assert st.character.outfits["robe"].height_dip == 400 and st.character.outfits["robe"].sword is False
    assert st.rigs["chibi"].height_dip == 400  # applied live
    saved = character.load(tmp_path / character.FILE_NAME)
    assert saved.outfits["robe"].height_dip == 400 and saved.behaviour.effects is False


def test_studio_patch_outside_behaviour_and_outfits_is_refused(st, monkeypatch, tmp_path):
    from chibi_shared.protocol import CharacterPatch, CharacterState
    monkeypatch.setattr(stage_mod.paths, "DATA", tmp_path)
    st.on_message(CharacterPatch(patch={"voice": {"engine": "kokoro"}}))
    m = [x for x in st.link.sent if isinstance(x, CharacterState)][-1]
    assert not m.ok and "only behaviour" in m.error


def test_studio_outfit_keep_and_body(st, monkeypatch, tmp_path):
    from chibi_overlay import character
    from chibi_shared.protocol import BodyReq
    monkeypatch.setattr(stage_mod.paths, "DATA", tmp_path)
    st.on_message(OutfitReq(outfit="coat", keep=True))
    assert st.character.outfit == "coat"
    assert character.load(tmp_path / character.FILE_NAME).outfit == "coat"
    st.on_message(OutfitReq(outfit="tuxedo", keep=True))  # unknown: not kept
    assert st.character.outfit == "coat"
    st.on_message(BodyReq(body="3d"))  # no 3D outfit in this wardrobe
    m = st.link.states()[-1]
    assert not m.ok and "other body" in m.error
    assert m.body == "2d" and m.kinds == {"robe": "2d", "coat": "2d", "cape": "2d"} and m.form in ("chibi", "serious")


def test_studio_clips_reload_reaches_every_renderer(st, monkeypatch):
    from chibi_overlay import godot3d
    from chibi_shared.protocol import ClipsReload

    class B:
        ready = True

        def __init__(self):
            self.sent = []

        def send(self, m):
            self.sent.append(m)

    a, b, down = B(), B(), B()
    down.ready = False
    monkeypatch.setattr(godot3d.Bridge, "_open", {"x": a, "y": b, "z": down})
    st.on_message(ClipsReload())
    assert a.sent == b.sent == [{"t": "clips_reload"}] and down.sent == []


def test_wheel_slot_plays_a_clip_in_3d_and_the_fallback_in_2d(st, monkeypatch):
    from chibi_overlay import character
    slots = list(character.DEFAULT_WHEEL[:7]) + [character.WheelSlot("Bow", "take:emotes/Bow.fbx", 3.0, "happy")]
    st.character.wheel = tuple(slots)
    assert st.perform_slot(7)
    rig = st.rigs["chibi"]
    assert st.clip("chibi") == rig.moods["happy"]  # the 2D art: the slot's fallback mood
    monkeypatch.setattr(type(st), "body", property(lambda self: "3d"))
    assert st.clip("chibi").motion == "Wheel8"  # the 3D body: the studio's [Wheel8] cfg section
    st.brain.since += 1  # anything else happening ends it
    assert st.clip("chibi").motion != "Wheel8" and st._wheel_clip is None


def test_wheel_perform_slot_and_the_wheel_shows_the_characters_slots(st):
    from chibi_overlay import character
    st.character.wheel = tuple([character.WheelSlot("Hi", "perform:wave")] * 8)
    st.open_wheel()
    assert [p.label for p in st.wheel.slots] == ["Hi"] * 8
    assert st.perform_slot(0) and st.brain.performing
