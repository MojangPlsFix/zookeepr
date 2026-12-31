#!/usr/bin/env python3
"""The sounds of the notices (DECISIONS "Notices, sounds and a restart of an agent"): `ci/sounds.py build` writes
assets/sounds/, `check` compares it with what it would write. Needs NumPy, and nothing recorded: each sound is a short
score of struck materials and small throats, written for zookeepr by Claude and Astra. They are zookeepr's own, under its
licence (Apache-2.0).

Rendered at 44.1 kHz, where they were chosen by ear, and kept at half of that: above 8 kHz they hold nothing but rounding.
"""
import sys
import wave
import zlib
from pathlib import Path

import numpy as np

OUT = Path(__file__).resolve().parent.parent / 'assets/sounds'
RATE = 44100
TAU = np.pi * 2


def samples(ms):
    return round(ms * RATE / 1000)


def clock(ms):
    return np.arange(samples(ms)) * (1000 / RATE)


def curve(t, nodes):
    """Half-cosine transitions between (millisecond, value) knots."""
    times, values = np.asarray(nodes).T
    indices = np.arange(len(times))
    fraction, segment = np.modf(np.interp(t, times, indices))
    return np.interp(segment + .5 - .5 * np.cos(np.pi * fraction), indices, values)


def bump(f, centre, width):
    return np.exp(-.5 * ((f - centre) / width)**2)


def noise(rng, n, bands):
    """A breath, stroke or mouth transient; bands are (centre, sigma, gain)."""
    f = np.fft.rfftfreq(n, 1 / RATE)
    colour = sum(g * bump(f, c, w) for c, w, g in bands)
    sig = np.fft.irfft(np.fft.rfft(rng.standard_normal(n)) * colour, n)
    return sig / np.sqrt(np.mean(sig * sig))


# Measured in multiples of the struck note, relative gain, relative decay time.
# The materials share pitches with the calls, not necessarily their overtones.
WOOD = ((1, 1, 1), (2.99, .16, .43), (4.11, .38, .23), (8.84, .09, .12))
GOURD = ((1, 1, 1), (1.51, .29, .57), (2.35, .22, .39), (4.72, .12, .17))
TINE = ((1, 1, 1), (2, .19, .45), (3.03, .11, .54), (5.91, .21, .19), (6.28, .10, .12))
GLASS = ((1, 1, 1), (2.67, .22, .45), (4.96, .09, .31), (5.54, .06, .20))
VIBES = ((1, 1, 1), (3.99, .22, .33), (4.04, .11, .29), (9.87, .04, .12))
BOWL = ((1, 1, 1), (1.009, .39, .82), (2.71, .31, .75), (4.88, .16, .38), (7.95, .06, .19))
FELT = ((1, 1, 1), (2.002, .45, .68), (3.008, .22, .48), (4.02, .10, .29), (5.06, .04, .18))
POT = ((1, 1, 1), (1.96, .29, .37), (3.17, .18, .24), (5.42, .07, .14))


class Chime:
    def __init__(self, name, mood, line, ms):
        self.name, self.mood, self.line = name, mood, line
        # Every sound draws its own noise, the same one each time.
        stem = name.lower().replace(' ', '-')
        self.rng = np.random.default_rng(zlib.crc32(stem.encode()))
        self.file = stem.replace("'", '') + '.wav'
        self.x = np.zeros(samples(ms))

    def add(self, at, sig):
        start = samples(at)
        dest = self.x[start:start + len(sig)]
        dest += sig[:len(dest)]

    def tap(self, at, hz, gain, material, decay, attack=2, knock=.045, bend=.02):
        """Strike a modal resonator. Bend is the initial excess pitch."""
        t = clock(min(decay * 7, len(self.x) * 1000 / RATE - at))
        phase = TAU * hz * (t + bend * 12 * (1 - np.exp(-t / 12))) / 1000
        sig = np.zeros_like(t)
        for ratio, level, length in material:
            if ratio * hz < 7000:
                sig += level * np.exp(-t / (decay * length)) * np.sin(phase * ratio)
        if knock:
            n = min(len(t), samples(45))
            sig[:n] += knock * np.exp(-t[:n] / 6) * noise(self.rng, n, [(1300, 660, 1), (3300, 950, .4)])
        self.add(at, sig * gain * (1 - np.exp(-t / attack)))

    def call(self, at, notes, levels, mouth, *, slope=1.6, air=.045, vibrato=(6, .008),
             jitter=.002, pulse=(0, 0), twin=None, stripes=False):
        """Pitch and level curves drive one throat. Each mouth resonance moves
        from its first to its second frequency as the vowel changes. Pulse is
        (rate, depth); twin optionally adds a second, slightly divergent voice.
        """
        t = clock(levels[-1][0])
        env = curve(t, levels)
        wander = self.rng.normal(size=int(t[-1] / 7) + 2)
        drift = np.interp(t, np.arange(len(wander)) * 7, wander)
        mod = np.sin(TAU * vibrato[0] * t / 1000 + drift * .06)
        beat = (.5 - .5 * np.cos(TAU * pulse[0] * t / 1000 + .14 * drift)) ** 1.6
        freq = curve(t, notes) * (1 + jitter * drift + vibrato[1] * mod - pulse[1] * .023 * beat)
        phi = TAU / RATE * np.cumsum(freq)
        env *= (1 - pulse[1] * beat) * (1 + .02 * drift + .03 * mod)
        vowel = curve(t, ((0, 0), (t[-1] * .86, 1)))
        sig = np.zeros_like(t)
        if twin:
            second = phi + TAU / RATE * np.cumsum(curve(t, twin))
        for h in range(1, min(19, int(6900 / freq.min())) + 1):
            f = h * freq
            resonance = .27 + sum(g * bump(f, a + (b - a) * vowel, w) for a, b, w, g in mouth)
            level = resonance * np.clip((6900 - f) / 1600, 0, 1) / h**slope
            if stripes:
                # Swap bright even and hollow odd harmonics with each flutter.
                level *= 1 + (-1)**h * .52 * (2 * beat - 1)
            osc = np.sin(h * phi + .31 * h**1.5)
            if twin:
                osc += .47 * np.sin(h * second + h * .9)
            sig += level * osc
        if air:
            bands = [((a + b) / 2, w * 1.4, g) for a, b, w, g in mouth]
            sig += air * noise(self.rng, len(t), bands + [(3200, 1100, .32)])
        self.add(at, env * sig)

    def render(self):
        """16 bit samples at RATE."""
        # Short room, with a quiet, irregular build-up instead of a slap echo.
        t = clock(66)
        n = len(self.x) + len(t)
        ir = noise(self.rng, len(t), [(1100, 1550, 1)])
        ir *= np.exp(-t / 11) * np.clip((t - 5) / 7, 0, 1)
        ir *= .063 / np.linalg.norm(ir) * np.sqrt(1700 / (RATE / 2))
        ir[0] = 1
        f = np.fft.rfftfreq(n, 1 / RATE)
        band = curve(f, [(0, 0), (115, 0), (203, 1), (4850, 1), (6870, 0)])
        wet = np.fft.rfft(self.x, n) * np.fft.rfft(ir, n) * band
        x = np.fft.irfft(wet, n)[:len(self.x)]
        ramp = np.ones_like(x)
        ramp[:samples(1)] = np.linspace(0, 1, samples(1))**2
        ramp[-samples(18):] = .5 + .5 * np.cos(np.linspace(0, np.pi, samples(18)))
        x *= ramp
        x -= ramp * (x.sum() / ramp.sum())
        energy = np.cumsum(np.r_[0., x * x])
        width = samples(50)
        rms = np.sqrt(np.max(energy[width:] - energy[:-width]) / width)
        x *= .13 * 32768 / rms
        assert np.max(np.abs(x)) < .7 * 32768, self.name
        pcm = np.rint(x).astype('<i2')
        # Round the closest half-steps the other way to keep exact zero DC.
        error = int(pcm.sum())
        if error:
            count, sign = abs(error), int(np.sign(error))
            ix = np.argpartition(sign * (x - pcm), count)[:count]
            pcm[ix] -= sign
        return pcm


# Ratio, level, ring time relative to the fundamental.
STEEL = ((1, 1, 1), (1.51, .42, .61), (2.63, .28, .42), (3.87, .19, .23), (5.1, .10, .18))
SHELL = ((1, 1, 1), (1.83, .52, .69), (3.1, .23, .36), (5.92, .075, .23))
CROSS = ((1, 1, 1), (2.57, .31, .56), (4.95, .15, .29))
BAMBOO = ((1, 1, 1), (2, .14, .74), (3.93, .26, .38), (5.48, .052, .20))
MARIMBA = ((1, 1, 1), (3.93, .25, .38), (9.2, .05, .18))


def brush(chime, at, shape, bands):
    t = clock(shape[-1][0])
    chime.add(at, curve(t, shape) * noise(chime.rng, len(t), bands))


# The number of open harmonics changes through the call.
def reed(sound, at, notes, levels, colour, *, vib=.008, rate=6, jitter=.006,
         formants=(), air=.0):
    t = clock(levels[-1][0])
    f = curve(t, notes)
    wander = sound.rng.standard_normal(1 + int(t[-1] / 11) + 1)
    drift = np.interp(t, np.arange(len(wander)) * 11, wander)
    pitch = f * (1 + vib * np.sin(TAU * rate * t / 1000) + jitter * drift)
    phase = TAU * np.cumsum(pitch) / RATE + .7
    bright = curve(t, colour)
    voice = np.zeros_like(t)
    for h in range(1, min(16, int(6900 / f.min())) + 1):
        voice += np.sin(h * phase) * np.exp(-(h - 1) / bright) * np.clip((6900 - h * f) / 900, 0, 1)
    env = curve(t, levels)
    voice *= env
    if formants:
        n = len(t) * 2
        freq = np.fft.rfftfreq(n, 1 / RATE)
        mouth = .05 + sum(g * np.exp(-((freq - c) / width)**2) for c, width, g in formants)
        voice = np.fft.irfft(np.fft.rfft(voice, n) * mouth, n)[:len(t)]
    if air:
        voice += air * env * noise(sound.rng, len(t), [(930, 614, 1), (2280, 770, .46)])
    sound.add(at, voice)


def crossing():
    z = Chime('Zebra crossing', 'ask', 'Tick tick, now you may walk', 352)
    # The ticks are metronomic. Green is a little open pipe, not another tick.
    for at in (0, 79):
        z.tap(at, 831, .82, CROSS, 13, 1.1, .16)
        z.tap(at + 1, 415, .37, WOOD, 17, 1.8, .06)
    reed(z, 158, [(0, 1068), (9, 1111), (107, 1108)],
         [(0, 0), (8, .62), (51, .48), (107, 0)], [(0, .66), (87, .44)],
         vib=.002, jitter=.001, air=.018)
    z.tap(158, 554, .48, VIBES, 42, 4)
    return z


def giraffe():
    g = Chime('Giraffe', 'ask', 'Up, up, up the long neck', 369)
    # A ladder of hollow notes stretches out towards the top, like a reach.
    for at, f, gain, decay in [(0, 392, .55, 37), (33, 523, .51, 35), (70, 659, .56, 38),
                               (113, 784, .62, 42), (168, 1046, .64, 46)]:
        g.tap(at, f, gain, BAMBOO, decay, 3.5, .085, -.042)
    g.tap(162, 523, .31, GLASS, 45, 9)
    return g


def hippo():
    h = Chime('Hippo', 'ask', 'Two bubbles come up', 329)
    # The lower bubble carries water weight; the smaller one breaks a fifth higher.
    for at, f, gain, d in [(0, 392, .81, 93), (118, 587, .76, 119)]:
        h.call(at, [(0, .58*f), (d*.33, .71*f), (d*.69, f), (d, 1.13*f)],
               [(0, 0), (7, gain*.65), (d*.49, gain), (d, 0)],
               [(310, 580, 237, .92), (835, 1010, 358, .48)], slope=2.2, air=.021,
               vibrato=(4, .003))
        h.tap(at + d*.56, f, .43, GOURD, 31, 5, .016, -.18)
        brush(h, at, [(0, 0), (4, .06), (17, 0)], [(850, 300, 1), (1700, 650, .32)])
    return h


def elephant_bloom():
    e = Chime('Elephant Bloom', 'ask', 'A fluttering trumpet fans into a chord', 356)
    # Roll the attack, then leave just the open fifth under its upturned lip.
    e.call(0, [(0, 327), (26, 390), (48, 366), (108, 559), (140, 591), (198, 583)],
           [(0, 0), (11, .38), (31, .62), (46, .45), (88, .81), (128, .59), (198, 0)],
           [(440, 551, 290, .80), (900, 1430, 360, 1.5), (2040, 2360, 543, 1.18),
            (3060, 3470, 510, .44)], slope=1, pulse=(36, .34), air=.077,
           vibrato=(8, .013), jitter=.006)
    for at, f, gain in [(66, 294, .36), (98, 587, .53), (119, 880, .40)]:
        e.tap(at, f, gain, VIBES, 53, 14, .01, -.02)
    e.tap(19, 587, .24, TINE, 27, 3, .04)
    return e


def gecko():
    g = Chime('Gecko', 'ask', 'Little tongue clicks turn into thumb piano', 258)
    for at, f, gain, decay in [(0, 523, .74, 26), (90, 880, .84, 37)]:
        g.tap(at, f, gain, TINE, decay, 1.2, .21, .13)
        g.call(at, [(0, f * 1.98), (13, f * 1.54), (40, f * .98)],
               [(0, 0), (4, .53), (15, .38), (40, 0)],
               [(1050, 790, 520, .93), (2270, 1830, 360, .98)], slope=1.29, air=.19)
    return g


def owl():
    o = Chime('Owl', 'ask', 'Hoo-hoo on bamboo, a bell far away', 339)
    for at, f, d in [(0, 392, 73), (98, 440, 145)]:
        reed(o, at, [(0, f * .93), (.23 * d, f), (.79 * d, f * .99), (d, f * .96)],
             [(0, 0), (.17 * d, .86), (.56 * d, .72), (d, 0)],
             [(0, 1.21), (.36 * d, .76), (d, .43)], vib=.005, jitter=.003, air=.073)
        o.tap(at, f * 3, .30, MARIMBA, 21, 2)
    o.tap(143, 1318, .26, GLASS, 40, 4)
    return o


def keys():
    k = Chime("Zookeeper's keys", 'done', 'A small jingle: the gate is open', 319)
    # Glancing steel impacts, then the latch. A softer octave carries the weight.
    for at, f, level, length in [(0, 1397, .54, 31), (17, 1760, .31, 24),
                                 (61, 1568, .47, 28), (96, 1865, .29, 21)]:
        k.tap(at, f, level, STEEL, length, 1.6, .16, -.009)
    k.tap(12, 698, .31, STEEL, 49, 3, .04)
    k.tap(129, 932, .53, TINE, 39, 2, .09)
    k.tap(133, 466, .54, WOOD, 35, 2, .13)
    return k


def peanut():
    p = Chime('Peanut', 'done', 'Crack, and a happy pop', 238)
    # One shell breaks at two points, then the round kernel pops free.
    for at, f, level in [(0, 796, .61), (14, 1220, .44)]:
        p.tap(at, f, level, SHELL, 11, .75, .21, .18)
        brush(p, at, [(0, 0), (1, .21), (5, .083), (18, 0)],
              [(1450, 530, 1), (3260, 900, .62)])
    p.tap(75, 784, .92, POT, 34, 2.4, .029, -.58)
    p.tap(75, 392, .34, GOURD, 27, 3, .016, -.33)
    return p


def flamingo():
    f = Chime('Flamingo', 'done', 'One thin leg wobbles and stands', 332)
    # Damped oscillation of a single loaded glass stem. Its foot is stationary.
    t = clock(312)
    hz = 880 * (1 + .072 * np.exp(-t/69) * np.sin(TAU * 15 * t/1000))
    phase = TAU * np.cumsum(hz) / RATE
    wobble = np.sin(phase) + .21 * np.sin(2.67 * phase) * np.exp(-t/54)
    f.add(0, wobble * curve(t, [(0, 0), (7, .61), (56, .42), (116, .49),
                            (165, .31), (234, .095), (312, 0)]))
    f.tap(0, 440, .33, WOOD, 23, 3)
    f.tap(93, 440, .29, GLASS, 45, 12, .012)
    return f


def zebra():
    z = Chime('Zebra', 'done', 'Kwa-ha! Two hooves tap underneath', 292)
    for at, f, d in [(0, 520, 76), (85, 660, 95)]:
        reed(z, at, [(0, f * .8), (.31 * d, f * 1.25), (d, f * .72)],
             [(0, 0), (.10 * d, .68), (.47 * d, .43), (d, 0)], [(0, 2.4), (d, 1)],
             jitter=.026, vib=0, formants=[(700, 300, 1), (1500, 400, .6)])
    for at, f in [(29, 392), (122, 330)]:
        z.tap(at, f, .47, ((1, 1, 1), (2.6, .4, .53)), 20, 1.7, .29)
    z.tap(133, 784, .43, MARIMBA, 34, 2)
    return z


def woodpecker():
    w = Chime('Woodpecker', 'done', 'A hollow drumroll ends in rosewood', 274)
    for at, f, gain in [(0, 868, .78), (35, 829, .66), (71, 805, .56), (113, 719, .59)]:
        w.tap(at, f, gain, WOOD, 12, 1, .34, .068)
        w.tap(at + 1, 396, .31, GOURD, 16, 1.6, .08)
    w.tap(157, 523, .90, WOOD, 26, 1.5, .24)
    w.tap(158, 262, .39, FELT, 24, 3)
    w.tap(155, 523, .28, SHELL, 27, 3, .048)
    return w


def penguin():
    p = Chime('Penguin', 'done', 'Two reedy voices tuck into harmony', 310)
    # Diverging syringeal voices fuse into E and G just before the release.
    p.call(0, [(0, 362), (22, 415), (61, 394), (105, 337), (159, 330), (204, 322)],
           [(0, 0), (14, .46), (43, .40), (74, .11), (98, .57), (151, .36), (204, 0)],
           [(409, 484, 259, .75), (1030, 880, 275, 1.02), (1760, 1320, 380, .67)],
           slope=1.25, air=.068, vibrato=(8, .014), pulse=(23, .21),
           twin=[(0, 42), (71, 54), (134, 62), (204, 62)])
    p.tap(0, 784, .32, TINE, 22, 3)
    p.tap(96, 659, .46, TINE, 43, 4)
    p.tap(108, 494, .34, FELT, 37, 5)
    p.tap(88, 330, .27, BAMBOO, 28, 4, .035)
    return p


def sloth():
    s = Chime('Sloth', 'bad', 'A tiny yawn, then nothing', 386)
    # Mouth opens on the lift, closes down to a velvet nasal hum.
    s.call(0, [(0, 379), (66, 438), (121, 411), (200, 307), (299, 264)],
           [(0, 0), (20, .39), (73, .58), (123, .49), (210, .26), (299, 0)],
           [(596, 271, 275, .85), (1150, 712, 385, .94), (1970, 1050, 485, .44)],
           slope=1.54, vibrato=(5.4, .011), jitter=.006, air=.101)
    brush(s, 54, [(0, 0), (96, .035), (152, .057), (236, 0)], [(800, 425, 1), (2010, 525, .3)])
    s.tap(171, 294, .36, FELT, 45, 14, .012, .12)
    return s


def turtle():
    t = Chime('Turtle', 'bad', 'Knocks twice and goes back inside', 294)
    # Open shell, closed shell: the second knock loses almost all its top end.
    t.tap(0, 415, .75, SHELL, 30, 1.5, .15, .055)
    t.tap(121, 349, .67, SHELL, 21, 2, .06)
    t.tap(127, 233, .52, GOURD, 38, 4, .021, .04)
    brush(t, 138, [(0, 0), (12, .037), (56, 0)], [(510, 227, 1)])
    return t


def big_step():
    s = Chime('Big step', 'bad', 'An elephant sits down softly', 345)
    s.call(0, [(0, 318), (31, 246), (83, 201), (157, 189)],
           [(0, 0), (6, .61), (26, .74), (80, .36), (157, 0)],
           [(343, 268, 193, .89), (726, 515, 244, .74)], slope=1.28, air=.064)
    brush(s, 0, [(0, 0), (4, .13), (31, .045), (53, 0)], [(630, 486, 1)])
    # A little suspension in the cushion; avoid a subwoofer-only thud.
    s.tap(51, 466, .52, FELT, 57, 8, .02, -.088)
    s.tap(67, 554, .38, TINE, 46, 9, .015, -.046)
    return s


def cat_purr():
    cat = Chime('Cat Purr', 'bad', 'A velvet purr under muted piano', 341)
    cat.call(0, [(0, 252), (39, 265), (92, 233), (180, 218), (257, 210)],
             [(0, 0), (14, .52), (73, .49), (104, .28), (141, .52), (257, 0)],
             [(365, 259, 203, .79), (669, 602, 193, 1.27), (1890, 1220, 495, .46)],
             slope=1.27, air=.22, vibrato=(6.1, .011), jitter=.019, pulse=(25, .92))
    cat.tap(0, 392, .60, FELT, 35, 4, .032)
    cat.tap(91, 330, .52, FELT, 48, 5, .018)
    cat.tap(95, 494, .21, FELT, 37, 6, .012)
    return cat


# In the order the settings list them.
SOUNDS = (crossing, giraffe, hippo, elephant_bloom, gecko, owl,
          keys, peanut, flamingo, zebra, woodpecker, penguin,
          sloth, turtle, big_step, cat_purr)


def halved(pcm):
    """At half the rate, through a low-pass that ends at its new limit."""
    n = np.arange(-63, 64)
    taps = np.sinc(n * 19000 / RATE) * np.blackman(len(n))
    low = np.convolve(pcm, taps / taps.sum(), 'same')[::2]
    return np.rint(low).astype('<i2')


def write(path, pcm):
    with wave.open(str(path), 'wb') as w:
        w.setparams((1, 2, RATE // 2, 0, 'NONE', 'not compressed'))
        w.writeframes(pcm.tobytes())


def differs(path, pcm):
    """Whether the file holds something else. Another NumPy or processor may round a sample the other way."""
    if not path.is_file():
        return True
    with wave.open(str(path)) as w:
        there = np.frombuffer(w.readframes(w.getnframes()), '<i2')
    return len(there) != len(pcm) or np.abs(there.astype(int) - pcm).max() > 2


def main(command):
    OUT.mkdir(exist_ok=True)
    wrong = []
    for score in SOUNDS:
        sound = score()
        path, pcm = OUT / sound.file, halved(sound.render())
        if command == 'build':
            write(path, pcm)
        elif differs(path, pcm):
            wrong.append(path.name)
    if wrong:
        sys.exit(f'sounds: {", ".join(wrong)}: not what ci/sounds.py makes; run `ci/sounds.py build`')
    print(f'sounds: {len(SOUNDS)} ok')


if __name__ == '__main__':
    if sys.argv[1:] not in (['build'], ['check']):
        sys.exit(__doc__)
    main(sys.argv[1])
