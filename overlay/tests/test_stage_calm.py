"""Stage.calm: when the windows (and the 3D renderer) may drop to 30 fps."""
from chibi_overlay.body.brain import Mood

from test_stage_outfit import st  # noqa: F401  (the fixture)


def _settle(s):
    s.physics.airborne = False
    s.transform_t0 = None
    s.particles = []
    s.lip = 0.0
    s.brain.mood = Mood.IDLE


def test_idle_and_still_is_calm(st):  # noqa: F811
    _settle(st)
    assert st.calm


def test_anything_moving_is_not_calm(st):  # noqa: F811
    for mood in (Mood.WALKING, Mood.WANDER, Mood.TALKING, Mood.THINKING, Mood.DANCING, Mood.HELD, Mood.FALLING):
        _settle(st)
        st.brain.mood = mood
        assert not st.calm, mood
    for poke in (lambda s: setattr(s, "dragging", True), lambda s: setattr(s, "lip", 0.3),
                 lambda s: setattr(s.physics, "airborne", True), lambda s: setattr(s, "transform_t0", 1.0),
                 lambda s: setattr(s, "listening", True), lambda s: setattr(s, "press", (0, 0, 0.0))):
        _settle(st)
        st.dragging, st.listening, st.press = False, False, None
        poke(st)
        assert not st.calm


def test_godot_frame_carries_the_rate(st):  # noqa: F811
    from chibi_overlay import godot3d

    class W:
        stage = st

    m = godot3d.GodotModel.__new__(godot3d.GodotModel)
    m.widget, m.fb, m.offset, m.scale = W(), (1920, 1080), (0.0, 0.0), 1.0
    m._last_feet, m.motion, m.expression, m.facing_left, m.params, m.gaze = None, "Idle", "", False, {}, None
    _settle(st)
    assert m.frame()["fps"] == 30
    st.brain.mood = Mood.TALKING
    assert m.frame()["fps"] == 60
