import numpy as np

from chibi_voice.tts import TAIL_KEEP_S, calm, speakable, trim_tail


def test_trim_tail_drops_the_silence_a_short_line_was_given():
    sr = 24000
    speech = np.sin(np.linspace(0, 2000, sr)).astype(np.float32) * 0.5  # 1 s
    out = trim_tail(np.concatenate([speech, np.zeros(sr // 2, np.float32)]), sr)
    assert abs(len(out) - (sr + TAIL_KEEP_S * sr)) <= sr * 0.011
    assert len(trim_tail(speech, sr)) == sr  # nothing to trim


def test_numbers_are_spoken_not_stopped_at():
    assert speakable("It is 3.5 percent.") == "It is three point five percent."
    assert speakable("Pi is 3.14.") == "Pi is three point one four."
    assert speakable("Use qwen3.5 now") == "Use qwen three point five now"
    assert speakable("Version 2.1.3 is out.") == "Version two point one point three is out."
    assert speakable("Costs $4.99, or $1.00.") == "Costs four dollars ninety nine cents, or one dollar."
    assert speakable("At 10:30, 9:05 and 7:00.") == "At ten thirty, nine oh five and seven o'clock."
    assert speakable("In 2026. Then 1,200 files at 50%.") == \
        "In twenty twenty six. Then one thousand two hundred files at fifty percent."


def test_digits_become_words_so_f5_gives_them_time():
    # the line that came out fast and noisy (2026-11-09): F5 sizes a line by its bytes
    said = speakable("Answer. Nvidia stock is at 186.64 USD, up 2.77% today as of 06 Nov 16:00 New York time.")
    assert said == ("Answer. Nvidia stock is at one hundred eighty six point six four US dollars, up two point "
                    "seven seven percent today as of six November sixteen o'clock New York time.")
    assert not any(c.isdigit() for c in said)
    assert "-" not in speakable("49, 186, 21st and 1947")  # F5 pauses at a hyphen: 'forty, nine'
    assert speakable("It is forty-nine, a well-known 21-29 range") == \
        "It is forty nine, a well known twenty one to twenty nine range"
    assert speakable("between 21-29 degrees, -5 at night, +2.4%") == \
        "between twenty one to twenty nine degrees, minus five at night, plus two point four percent"
    assert speakable("the 1st, 2nd, 3rd, 12th, 21st and 100th") == \
        "the first, second, third, twelfth, twenty first and one hundredth"
    assert speakable("In 1947, 1905, 2005 and 2000.") == \
        "In nineteen forty seven, nineteen oh five, two thousand five and two thousand."
    assert speakable("1 USD = 332.5 LKR on 9 Sept, agent 007") == \
        "one US dollar equals three hundred thirty two point five rupees on nine September, agent zero zero seven"
    assert speakable("3,000,000 and 1,2,3") == "three million and one,two,three"


def test_units_and_quotes_are_said_as_words():
    assert speakable("The wind is at 4 km/h.") == "The wind is at four kilometres per hour."
    assert speakable("10.9 GB of 15.2 GB, 1 GB free, 512 MB, 40 KB/s, 3.2 GHz") == \
        ("ten point nine gigabytes of fifteen point two gigabytes, one gigabyte free, five hundred twelve "
         "megabytes, forty kilobytes per second, three point two gigahertz")
    assert speakable("It is 28°C, 1 °C colder.") == "It is twenty eight degrees Celsius, one degree Celsius colder."
    assert speakable("At 6 pm or 9:30 AM") == "At six P M or nine thirty A M"
    assert speakable("directories like 'agent', 'assets', and \"docs\"; you've seen Saber's") == \
        "directories like agent, assets, and docs; you've seen Saber's"
    assert speakable("4 GBs and 5 Gbit and 2 mm2") == "four GBs and five Gbit and two mm two"  # unknown: left alone


def test_exclamations_become_calm():
    assert calm("Warning! Sir, your battery is critically low!") == \
        "Warning. Sir, your battery is critically low."
    assert calm("Really?!") == "Really?"
    assert calm("Wait... what…  now!!") == "Wait. what. now."
    assert calm("Answer. Tokyo.") == "Answer. Tokyo."
