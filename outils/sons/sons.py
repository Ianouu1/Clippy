"""Sons de Clippy, montés à partir d'instruments de Zenology (skill zenology-sons) repitchés et découpés : une basse slappée qui parle d'une petite voix.
Usage : ~/.zenology/venv/Scripts/python.exe outils/sons/sons.py      (Zenology ouvert la première fois seulement, prises gardées dans prises/)
Sons : debut, fin, repere, erreur. Entrée de 12 ms : une attaque immédiate fait sursauter."""
import sys
from pathlib import Path
import numpy as np
from pedalboard import Compressor, HighpassFilter, LowpassFilter, Reverb
from scipy.io import wavfile
from scipy.signal import fftconvolve, lfilter
sys.path.insert(0, str(Path.home() / ".claude/skills/zenology-sons/scripts"))
from zeno import SR, balaie, effets, enveloppe, glisse, joue

ICI = Path(__file__).resolve().parent

def prise(preset, note, duree=.6, v=110):
    """Une note de l'instrument, sans le silence du début, crête à 1."""
    f = ICI / f"prises/{preset} {note} {v}.npy"
    if not f.exists():
        f.parent.mkdir(exist_ok=True)
        np.save(f, joue(preset, [(0, duree, note, v)], duree + .5).astype(np.float32))
    x = np.load(f).astype(float); m = np.abs(x).max(); assert m > 1e-4, f
    return x[:, max(0, np.argmax(np.abs(x).max(0) > .06 * m) - 60):] / m

def coup(preset, notes, duree, courbe=None, v=110, tombe=.03):
    """Accord coupé net à `duree` ; courbe = glissé [(seconde, demi-tons)]."""
    L = [prise(preset, n, v=v) for n in notes]; k = min(x.shape[1] for x in L); x = sum(x[:, :k] for x in L) / len(L) ** .7
    if courbe: x = glisse(x, courbe)
    return enveloppe(x[:, :int(duree * SR)], [(0, 0), (duree - tombe, 0), (duree, -60)])

def monte(*calques):
    """calques = (son, début s, gain dB)."""
    out = np.zeros((2, max(int(a * SR) + x.shape[1] for x, a, g in calques)))
    for x, a, g in calques: i = int(a * SR); out[:, i:i + x.shape[1]] += x * 10 ** (g / 20)
    return out

def gorge(x, voyelles, taille=1):
    """Fait parler un son : trois résonances de gorge qui bougent (taille > 1 : petite gorge). voyelles = [(seconde, lettre)]."""
    V = dict(o=(420, 800, 2500), a=(800, 1300, 2700), i=(300, 2300, 3100), u=(320, 700, 2300), e=(520, 1850, 2600))
    y = sum(g * balaie(x, [(t, V[v][k] * taille) for t, v in voyelles], "BPF24", .72, 3) for k, g in ((0, 1), (1, .9), (2, .5)))
    return y / np.abs(y).max() + .18 * x / np.abs(x).max()

def petit(n, duree, voyelles, glisse_=((0, 0), (1, 0))):
    """Gosier en petite créature : la basse jouée plus vite, une gorge plus petite, une entrée de 12 ms au lieu d'un claquement."""
    base = 57 if n >= 66 else 50; t = np.arange(int(duree * SR)) / SR
    x = gorge(coup("Slap Bass", (base, base + 12), duree, [(a, h + n - base) for a, h in glisse_], tombe=.03), voyelles, 1.3)
    return x * np.sin(np.minimum(1, t / .012) * np.pi / 2) ** 2 * np.sin(np.minimum(1, (duree - t) / (duree * .35)) * np.pi / 2) ** 2

bulle = lambda d, a, b: coup("Bubble", (72,), d, [(0, a), (d, b)], tombe=.05)

def bebe():
    """Les quatre mots de Clippy : « ou-aï ! », « aï-ou », « ip ! », « on-on »."""
    return dict(debut=monte((petit(62, .36, [(0, "u"), (.13, "u"), (.2, "a"), (.32, "i")], [(0, -2), (.05, 0), (.13, 0), (.2, 7)]), 0, 0), (bulle(.13, 0, 12), .2, -11)),
                fin=monte((petit(69, .36, [(0, "i"), (.08, "a"), (.2, "u"), (.36, "u")], [(0, 0), (.1, 0), (.19, -7)]), 0, 0), (bulle(.12, 10, -2), .2, -11)),
                repere=petit(74, .17, [(0, "e"), (.05, "i"), (.17, "i")], [(0, -4), (.04, 0), (1, 0)]),
                erreur=monte((petit(62, .13, [(0, "o"), (.13, "u")]), 0, 0), (petit(58, .22, [(0, "o"), (.22, "u")], [(0, 0), (.22, -2)]), .17, 0)))

def volume(x):
    """Volume perçu en dB : pondération K (celle des LUFS), 400 ms les plus fortes."""
    m = np.pad(x.mean(0), (0, SR // 2)); m = lfilter([1.53512485958697, -2.69169618940638, 1.19839281085285], [1, -1.69065929318241, .73248077421585], m)
    return 10 * np.log10(fftconvolve(lfilter([1, -2, 1], [1, -1.99004745483398, .99007225036621], m) ** 2, np.ones(19200) / 19200).max())

def ecrit(f, x, niveau):
    """Petite pièce autour, puis même volume perçu pour tous."""
    x = effets(x, LowpassFilter(6500), LowpassFilter(6500))
    x = effets(x, HighpassFilter(90), Compressor(-16, 3, 2, 60), Reverb(room_size=.12, wet_level=.07, dry_level=.93), queue=.12)
    x = x * 10 ** ((niveau - volume(x)) / 20); assert np.abs(x).max() < .7, f
    x = x[:, :np.flatnonzero(np.abs(x).max(0) > 1e-3)[-1] + 1]; k = min(480, x.shape[1]); x[:, -k:] *= np.linspace(1, 0, k)
    assert np.isfinite(x).all() and .08 < x.shape[1] / SR < 1.3, (f, x.shape)
    f.parent.mkdir(exist_ok=True); wavfile.write(f, SR, (x.T * 32767).astype(np.int16)); return x

# Les anciens bips étaient à -22 (repère -24) : à volume mesuré égal, ces sons plus riches paraissent bien plus forts (avis de l'utilisateur), d'où 14 dB de moins.
if __name__ == "__main__":
    suite = []
    for nom, x in bebe().items():
        y = ecrit(ICI / f"bebe/{nom}.wav", x, -38 if nom == "repere" else -36); m = y.mean(0); suite.append(np.pad(y, ((0, 0), (0, int(.7 * SR)))))
        print(f"{nom:7} {len(m) / SR:.2f} s  crête {20 * np.log10(np.abs(m).max()):5.1f} dB  attaque {np.argmax(np.abs(m) > .3 * np.abs(m).max()) / 48:4.0f} ms")
    wavfile.write(ICI / "ecoute bebe.wav", SR, (np.concatenate([suite[k] for k in (0, 2, 1, 3)], 1).T * 32767).astype(np.int16))      # début, repère, fin, erreur
