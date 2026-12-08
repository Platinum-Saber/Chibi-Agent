from typing import get_args

import pytest
from pydantic import ValidationError

from chibi_shared import protocol as p

SAMPLES = [
    p.Hello(role="voice", token="x"), p.Welcome(), p.Quit(),
    p.MoodReq(mood="thinking", priority=1, ttl_ms=500), p.FormReq(form="serious", sticky=True),
    p.Bubble(text="Answer.", stream=True, done=False), p.Hud(title="Report", items=["a"], progress=0.5),
    p.Confirm(call_id="c1", tool="run_shell", summary="Run a command", detail="Get-Process"),
    p.Cloud(items=["Reminder"]), p.Visibility(hidden=True, reason="fullscreen"),
    p.Hand(x=10.0, y=20.0, pinch=True, hand=1), p.Pose(name="wave"),
    p.MoodAck(req_id="r", accepted=False), p.ConfirmResult(call_id="c1", ok=True),
    p.Touch(t="poke", x=1, y=2), p.Touch(t="drop", x=1, y=2, speed=900), p.React(event="poke", picked=False),
    p.TextInput(text="hi"), p.FileDrop(paths=["C:/a.txt"]), p.Fullscreen(active=True, exe="game.exe"),
    p.Command(name="memory_delete", arg="3"), p.State(muted=True, gaming=False, autostart=True, google_accounts=["a@x.com", "b@y.lk"], notif_access="allowed"),
    p.Command(name="notif_access"),
    p.Command(name="google_signout", arg="a@x.com"),
    p.MemoryItems(items=[(1, "Saber likes tea.")]),
    p.VoiceTune(engine="kokoro", voice="bf_emma", speed=1.0), p.VoiceSet(engine="f5", voice="", speed=0.9, nfe=8), p.BodyReq(body="3d"), p.CharacterGet(), p.ClipsReload(), p.CharacterPatch(patch={"behaviour": {"effects": False}}), p.CharacterState(character={"outfit": "chibi"}, outfit="chibi", body="2d"), p.Command(name="voice_test", arg="Yes, Sir."),
    p.OutfitReq(outfit="coat"), p.OutfitState(outfit="robe", outfits=["robe", "coat"]),
    p.OutfitState(outfit="robe", outfits=["robe"], ok=False, error="no outfit 'cape'"),
    p.Ptt(down=True), p.Transcript(text="hello", ms=180), p.Speak(utt_id="u", text="Hi.", clip="answer"),
    p.SpeakState(utt_id="u", state="end"), p.Stop(), p.Load(t="unload", what="tts"), p.Lip(rms=0.3),
]


def test_every_message_type_has_a_sample():
    union = get_args(get_args(p.Message)[0])  # Annotated[Union[...], Field]
    assert set(union) == {type(m) for m in SAMPLES}


@pytest.mark.parametrize("msg", SAMPLES, ids=lambda m: m.t)
def test_round_trip(msg):
    assert p.decode(p.encode(msg)) == msg


def test_unknown_type_rejected():
    with pytest.raises(ValidationError):
        p.decode('{"t": "launch_missiles", "id": "x", "ts": 0}')


def test_extra_fields_rejected():
    with pytest.raises(ValidationError):
        p.decode('{"t": "stop", "id": "x", "ts": 0, "evil": 1}')


def test_hand_gone_from_the_agent_decodes():
    # the agent's hand-gone message has no hand id; its own string `id` must not land in one
    m = p.decode('{"id": "4fdb731da02644e1a47db98f5631963e", "ts": 1, "t": "hand", "visible": false}')
    assert isinstance(m, p.Hand) and not m.visible and m.hand == 0
    m = p.decode('{"id": "ab", "ts": 1, "t": "hand", "hand": 3, "x": 5, "y": 6, "pinch": true, "visible": true}')
    assert m.hand == 3 and m.pinch


def test_a_validation_error_is_a_value_error():
    # wsclient skips unreadable messages by catching ValueError
    import pytest
    with pytest.raises(ValueError):
        p.decode('{"id": "ab", "ts": 1, "t": "hand", "hand": "x"}')
