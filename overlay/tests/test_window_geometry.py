"""The overlay window must never cover its monitor exactly (see short_of_monitor)."""
from PySide6.QtCore import QRect

from chibi_overlay.win32 import short_of_monitor


def test_the_window_stops_one_px_short_of_the_monitors_bottom():
    assert short_of_monitor(QRect(2560, 94, 1920, 1080)) == QRect(2560, 94, 1920, 1079)
