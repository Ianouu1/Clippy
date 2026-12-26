"""Sons de Clippy, montés à partir d'instruments de Zenology (skill zenology-sons) repitchés, retournés et découpés : des familles douces, trois plus vives.
Usage : ~/.zenology/venv/Scripts/python.exe outils/sons/sons.py [famille…]      (Zenology ouvert la première fois seulement, prises gardées dans prises/)
Chaque famille : debut, fin, repere, erreur. Les douces (DOUX) entrent en fondu : les autres font sursauter."""
import sys
from pathlib import Path
import numpy as np
from pedalboard import Compressor, HighpassFilter, LowpassFilter, Reverb
from scipy.io import wavfile
from scipy.signal import fftconvolve, lfilter
sys.path.insert(0, str(Path.home() / ".claude/skills/zenology-sons/scripts"))
from zeno import SR, balaie, effets, enveloppe, glisse, hache, joue, place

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

envers = lambda x: x[:, ::-1]
fondu = lambda x, a, b: enveloppe(x, [(0, a), (x.shape[1] / SR, b)])

def gorge(x, voyelles, taille=1):
    """Fait parler un son : trois résonances de gorge qui bougent (taille > 1 : petite gorge). voyelles = [(seconde, lettre)]."""
    V = dict(o=(420, 800, 2500), a=(800, 1300, 2700), i=(300, 2300, 3100), u=(320, 700, 2300), e=(520, 1850, 2600))
    y = sum(g * balaie(x, [(t, V[v][k] * taille) for t, v in voyelles], "BPF24", .72, 3) for k, g in ((0, 1), (1, .9), (2, .5)))
    return y / np.abs(y).max() + .18 * x / np.abs(x).max()

def soufflet():
    """L'accordéon et le koto du drop de « Ctrl Z », joués trop vite et hachés : une petite machine qui inspire puis s'ouvre, et qui se referme d'un claquement."""
    A = lambda notes, d, g: coup("Accordion", [n - 12 for n in notes], d, [(t, h + 12) for t, h in g])           # joué une octave plus vite : timbre de jouet
    K = lambda n, d, h=0: coup("Koto", (n,), d, [(0, h), (d, h)], tombe=min(.12, d / 2))
    tape = coup("Taiko", (48,), .13, [(0, 14), (.05, 5), (.13, 0)], tombe=.07)
    ouvre = A((57, 64, 68, 71), .4, [(0, -3), (.05, 0), (.4, 0)]); ouvre = hache(ouvre, [(.055, 0, 1, 0), (.028, 0, 1, -60), (.3, .06, 1, 0)])
    ferme = hache(A((57, 64, 68, 71), .4, [(0, 0), (.4, 0)]), [(.11, 0, 1, 0), (.03, 0, 1, -60), (.05, .1, -1, -2), (.05, .1, -1.5, -4)])
    return dict(debut=monte((fondu(envers(K(76, .15, 12)), -14, 0), 0, -4), (ouvre, .175, 0), (K(69, .3), .175, -4), (K(80, .25, 12), .26, -10), (tape, .175, -3)),
                fin=monte((ferme, 0, 0), (K(80, .12), 0, -5), (glisse(ferme, [(0, 0), (.25, -14)]), 0, -6), (tape, .275, 1), (K(52, .1, -5), .275, -2)),
                repere=monte((K(83, .26), .03, 0), (envers(K(83, .035, 5)), 0, -5), (A((83,), .045, [(0, 0), (.045, 5)]), .03, -6), (coup("Bubble", (72,), .12, [(0, 7), (.1, 19)]), .045, -7)),
                erreur=monte((hache(A((57, 58, 64), .3, [(0, -2), (.3, -5)]), [(.07, 0, 1, 0), (.045, .07, 1, -60), (.13, .15, -1, 0)]), 0, 0), (tape, 0, -5), (tape, .115, -5)))

def lame():
    """Un sabre et un rideau de théâtre : la corde claque à trois vitesses, le gong est coupé à la main."""
    P = lambda n, d, g=((0, 0), (1, 0)): coup("Shamisen", (n,), d, list(g), tombe=min(.1, d / 2))
    gong = lambda d, h: coup("Gongs", (60,), d, [(0, h), (d, h - 1)], tombe=d * .5)
    tambour = coup("Taiko", (48,), .28, [(0, 9), (.05, 0), (.28, -3)], tombe=.16)
    corde = hache(P(57, .3), [(.055, 0, 1, -3), (.05, 0, 1.335, -2), (.045, 0, 1.5, -1), (.24, 0, 2.0, 0)])
    return dict(debut=monte((corde, 0, 0), (fondu(envers(gong(.15, 12)), -20, 0), 0, -7), (tambour, .15, -1), (gong(.3, 14), .15, -9), (P(69, .2, ((0, 12), (.2, 12.3))), .16, -10)),
                fin=monte((fondu(envers(P(69, .13)), -10, 0), 0, -3), (gong(.13, 7), 0, -8), (P(57, .26, ((0, 7), (.06, 0), (.26, -2))), .15, 0), (tambour, .15, 0), (hache(P(45, .1), [(.05, 0, 1.5, 0)]), .33, -4), (tambour[:, :int(.09 * SR)] * np.linspace(1, 0, int(.09 * SR)), .33, -3)),
                repere=monte((P(81, .22, ((0, -5), (.035, 0), (.12, 0), (.2, 2))), 0, 0), (coup("Music Box", (81,), .24, tombe=.15), .02, -6), (gong(.12, 24), 0, -13)),
                erreur=monte((P(50, .06, ((0, 0), (.06, -4))), 0, 0), (P(51, .14, ((0, 0), (.14, -9))), .11, 0), (tambour[:, :int(.1 * SR)], .11, -4)))

def gosier():
    """Une basse slappée qui parle : « ou-aï » quand ça tourne, « aï-ou » quand ça s'arrête, « ip ! » au repère, « on-on » si ça refuse."""
    B = lambda n, d, g=((0, 0), (1, 0)): coup("Slap Bass", (n, n + 12), d, list(g), tombe=.05)
    G = lambda d, a, b, n=72: coup("Bubble", (n,), d, [(0, a), (d, b)], tombe=.04)
    clic = lambda n: coup("Slap Bass", (n,), .025, [(0, 24), (.025, 12)], tombe=.015)
    return dict(debut=monte((gorge(B(50, .4, ((0, -5), (.1, 0), (.2, 0), (.26, 7))), [(0, "u"), (.12, "u"), (.24, "a"), (.36, "i")]), 0, 0), (clic(57), 0, -5), (G(.13, 0, 14), .22, -8), (coup("Koto", (81,), .16, tombe=.1), .24, -9)),
                fin=monte((gorge(B(57, .38, ((0, 0), (.1, 0), (.2, -7), (.38, -9))), [(0, "i"), (.08, "a"), (.2, "u"), (.38, "u")]), 0, 0), (clic(57), 0, -5), (G(.12, 10, -8), .2, -8), (coup("Taiko", (48,), .1, [(0, 10), (.1, 0)], tombe=.06), .33, -4)),
                repere=monte((gorge(B(57, .15, ((0, 8), (.05, 15), (.15, 17))), [(0, "e"), (.05, "i"), (.15, "i")]), 0, 0), (G(.16, 5, 17), .02, -4), (coup("Koto", (86,), .2, tombe=.14), .04, -7)),
                erreur=monte((gorge(B(43, .11, ((0, 2), (.11, 0))), [(0, "o"), (.11, "u")]), 0, 0), (gorge(B(43, .2, ((0, 0), (.2, -6))), [(0, "o"), (.2, "u")]), .15, 0), (clic(43), 0, -8), (clic(43), .15, -8)))

def note(preset, n, duree, entre=.03):
    """Note douce : entrée arrondie en `entre` secondes, puis extinction régulière, sans claquement."""
    x = prise(preset, n, v=80); x = x[:, :int(duree * SR)]; t = np.arange(x.shape[1]) / SR
    return x * np.sin(np.minimum(1, t / entre) * np.pi / 2) ** 2 * np.cos(t / t[-1] * np.pi / 2) ** 2

def feutre():
    """Deux lames de bois feutrées sur une nappe : une quinte qui monte au début, la même qui redescend à la fin."""
    M = lambda n, d=.6: note("Pop SynthMallet", n, d)
    fond = lambda n: note("Soft Saw Pad", n, .85, .25)
    return dict(debut=monte((M(65), 0, -3), (M(72, .75), .16, 0), (fond(53), 0, -14), (fond(60), 0, -16)),
                fin=monte((M(72), 0, -2), (M(65, .75), .16, 0), (fond(53), 0, -14)),
                repere=monte((M(77, .4), 0, 0),),
                erreur=monte((M(60, .3), 0, 0), (M(57, .5), .2, 0)))

def harpe():
    """Trois notes de harpe égrenées, vers le haut puis vers le bas."""
    H = lambda n, d=.7: note("AX Harp", n, d, .025)
    return dict(debut=monte((H(62), 0, -3), (H(66), .1, -2), (H(69, .8), .2, 0)),
                fin=monte((H(69), 0, -2), (H(66), .1, -2), (H(62, .8), .2, 0)),
                repere=monte((H(74, .45), 0, 0), (H(69, .4), 0, -8)),
                erreur=monte((H(62, .35), 0, 0), (H(58, .55), .2, 0)))

def boite():
    """Une boîte à musique jouée une octave trop bas, avec une bulle derrière."""
    B = lambda n, d=.65: note("Music Box", n, d, .025)
    G = lambda n: note("Bubble", n, .2, .03)
    return dict(debut=monte((B(67), 0, -2), (B(71, .8), .18, 0), (G(60), 0, -12)),
                fin=monte((B(71), 0, -2), (B(67, .8), .18, 0), (G(55), .18, -12)),
                repere=monte((B(74, .45), 0, 0), (G(67), 0, -12)),
                erreur=monte((B(62, .35), 0, 0), (B(59, .55), .2, 0)))

def parle(preset, n, duree, glisse_, voyelles, entre=.06):
    """La voix de gosier sans le claquement : entrée et sortie en fondu, glissés lents."""
    x = gorge(coup(preset, (n, n + 12), duree, glisse_, tombe=.05), voyelles); t = np.arange(x.shape[1]) / SR
    return x * np.sin(np.minimum(1, t / entre) * np.pi / 2) ** 2 * np.sin(np.minimum(1, (t[-1] - t) / (duree * .45)) * np.pi / 2) ** 2

def voix(preset, entre):
    """Les quatre mots de gosier : « ou-aï », « aï-ou », « i », « on-on »."""
    P = lambda *a: parle(preset, *a, entre)
    return dict(debut=P(50, .55, [(0, 0), (.16, 0), (.32, 7)], [(0, "u"), (.16, "u"), (.32, "a"), (.5, "i")]),
                fin=P(57, .55, [(0, 0), (.14, 0), (.32, -7)], [(0, "i"), (.12, "a"), (.32, "u"), (.55, "u")]),
                repere=P(57, .26, [(0, 10), (.09, 12)], [(0, "e"), (.09, "i"), (.26, "i")]),
                erreur=monte((P(50, .2, [(0, 0), (.2, -1)], [(0, "o"), (.2, "u")]), 0, 0), (P(50, .32, [(0, -2), (.32, -5)], [(0, "o"), (.32, "u")]), .22, 0)))

def murmure():
    """Gosier à voix basse : la même basse, sans clic ni taiko."""
    return voix("Slap Bass", .06)

def velours():
    """Gosier en retrait derrière deux lames de bois et une nappe, qui portent les mêmes notes que lui."""
    v = voix("Slap Bass", .06); M = lambda n, d=.6: note("Pop SynthMallet", n, d); fond = note("Soft Saw Pad", 62, .8, .2)
    return dict(debut=monte((v["debut"], 0, -7), (M(62), .02, -4), (M(69, .7), .24, 0), (fond, 0, -14)),
                fin=monte((v["fin"], 0, -7), (M(69), .02, -2), (M(62, .7), .24, 0), (fond, 0, -14)),
                repere=monte((v["repere"], 0, -7), (M(81, .4), .02, 0)),
                erreur=monte((v["erreur"], 0, -5), (M(62, .3), .02, -2), (M(57, .5), .24, 0)))

def ronron():
    """Le même mot dit par une nappe au lieu d'une basse slappée : plus rien ne claque."""
    return voix("Soft Saw Pad", .09)

def petit(n, duree, voyelles, glisse_=((0, 0), (1, 0))):
    """Gosier en petite créature : la basse jouée plus vite, une gorge plus petite, une entrée de 12 ms au lieu d'un claquement."""
    base = 57 if n >= 66 else 50; t = np.arange(int(duree * SR)) / SR
    x = gorge(coup("Slap Bass", (base, base + 12), duree, [(a, h + n - base) for a, h in glisse_], tombe=.03), voyelles, 1.3)
    return x * np.sin(np.minimum(1, t / .012) * np.pi / 2) ** 2 * np.sin(np.minimum(1, (duree - t) / (duree * .35)) * np.pi / 2) ** 2

bulle = lambda d, a, b: coup("Bubble", (72,), d, [(0, a), (d, b)], tombe=.05)

def bebe():
    """Le gosier d'origine, une octave plus haut : « ou-aï ! », « aï-ou », « ip ! », « on-on »."""
    return dict(debut=monte((petit(62, .36, [(0, "u"), (.13, "u"), (.2, "a"), (.32, "i")], [(0, -2), (.05, 0), (.13, 0), (.2, 7)]), 0, 0), (bulle(.13, 0, 12), .2, -11)),
                fin=monte((petit(69, .36, [(0, "i"), (.08, "a"), (.2, "u"), (.36, "u")], [(0, 0), (.1, 0), (.19, -7)]), 0, 0), (bulle(.12, 10, -2), .2, -11)),
                repere=petit(74, .17, [(0, "e"), (.05, "i"), (.17, "i")], [(0, -4), (.04, 0), (1, 0)]),
                erreur=monte((petit(62, .13, [(0, "o"), (.13, "u")]), 0, 0), (petit(58, .22, [(0, "o"), (.22, "u")], [(0, 0), (.22, -2)]), .17, 0)))

def hoquet():
    """Trois petites syllabes qui montent l'escalier, « ou-ou-aï ! », et le redescendent."""
    return dict(debut=monte((petit(62, .1, [(0, "u"), (.1, "o")]), 0, -2), (petit(66, .1, [(0, "u"), (.1, "o")]), .12, -1), (petit(69, .28, [(0, "a"), (.08, "a"), (.2, "i")], [(0, -2), (.04, 0), (1, 0)]), .24, 0)),
                fin=monte((petit(69, .1, [(0, "i"), (.1, "a")]), 0, 0), (petit(66, .1, [(0, "a"), (.1, "o")]), .12, -1), (petit(62, .28, [(0, "o"), (.1, "u")], [(0, 1), (.05, 0), (.28, -1)]), .24, 0)),
                repere=monte((petit(69, .08, [(0, "u"), (.08, "e")]), 0, -2), (petit(74, .18, [(0, "e"), (.05, "i")]), .09, 0)),
                erreur=monte((petit(62, .09, [(0, "o"), (.09, "o")]), 0, 0), (petit(62, .09, [(0, "o"), (.09, "o")]), .12, 0), (petit(57, .24, [(0, "o"), (.24, "u")], [(0, 0), (.24, -2)]), .24, 0)))

def choeur():
    """Trois petits gosiers partent de la même note et s'ouvrent en accord majeur ; à la fin l'accord se referme."""
    def trio(depart, arrivee, voy, d=.42):
        return monte(*((place(petit(a, d, voy, [(0, 0), (.13, 0), (.22, b - a), (1, b - a)]), [(0, c)]), .012 * i, 0) for i, (a, b, c) in enumerate(zip(depart, arrivee, (0, -.6, .6)))))
    return dict(debut=trio((62, 62, 62), (62, 66, 69), [(0, "u"), (.13, "u"), (.24, "a"), (.4, "i")]),
                fin=trio((62, 66, 69), (62, 62, 62), [(0, "i"), (.1, "a"), (.24, "u"), (.42, "u")]),
                repere=monte(*((place(petit(n, .2, [(0, "e"), (.06, "i")]), [(0, c)]), t, 0) for n, c, t in ((74, -.4, 0), (78, .4, .02)))),
                erreur=monte(*((petit(n, d, [(0, "o"), (d, "u")]), t, 0) for n, d, t in ((62, .13, 0), (57, .13, .01), (60, .24, .17), (55, .24, .18)))))

PETITS = (bebe, hoquet, choeur)
DOUX = (murmure, velours, ronron, feutre, harpe, boite)

def volume(x):
    """Volume perçu en dB : pondération K (celle des LUFS), 400 ms les plus fortes."""
    m = np.pad(x.mean(0), (0, SR // 2)); m = lfilter([1.53512485958697, -2.69169618940638, 1.19839281085285], [1, -1.69065929318241, .73248077421585], m)
    return 10 * np.log10(fftconvolve(lfilter([1, -2, 1], [1, -1.99004745483398, .99007225036621], m) ** 2, np.ones(19200) / 19200).max())

def ecrit(f, x, niveau, coupe=None):
    """Petite pièce autour, puis même volume perçu pour tous. coupe : aigus rabotés au-dessus, en Hz."""
    if coupe: x = effets(x, LowpassFilter(coupe), LowpassFilter(coupe))
    x = effets(x, HighpassFilter(90), Compressor(-16, 3, 2, 60), Reverb(room_size=.12, wet_level=.07, dry_level=.93), queue=.12)
    x = x * 10 ** ((niveau - volume(x)) / 20); assert np.abs(x).max() < .7, f
    x = x[:, :np.flatnonzero(np.abs(x).max(0) > 1e-3)[-1] + 1]; k = min(480, x.shape[1]); x[:, -k:] *= np.linspace(1, 0, k)
    assert np.isfinite(x).all() and .08 < x.shape[1] / SR < 1.3, (f, x.shape)
    f.parent.mkdir(exist_ok=True); wavfile.write(f, SR, (x.T * 32767).astype(np.int16)); return x

# Les anciens bips étaient à -22 (repère -24) : à volume mesuré égal, ces sons plus riches paraissent bien plus forts (avis de l'utilisateur), d'où 11 dB de moins (6 ne suffisaient pas).
if __name__ == "__main__":
    for famille in (*PETITS, *DOUX, soufflet, lame, gosier):
        if sys.argv[1:] and famille.__name__ not in sys.argv[1:]: continue
        suite = []
        for nom, x in famille().items():
            y = ecrit(ICI / famille.__name__ / f"{nom}.wav", x, (-35 if nom == "repere" else -33) - 3 * (famille in DOUX + PETITS), 3500 if famille in DOUX else 6500 if famille in PETITS else None); m = y.mean(0); suite.append(np.pad(y, ((0, 0), (0, int(.7 * SR)))))
            s = np.abs(np.fft.rfft(m)) ** 2; h = np.fft.rfftfreq(len(m), 1 / SR); part = lambda a, b: s[(h >= a) & (h < b)].sum() / s.sum()
            print(f"{famille.__name__:10} {nom:7} {len(m) / SR:.2f} s  crête {20 * np.log10(np.abs(m).max()):5.1f} dB  attaque {np.argmax(np.abs(m) > .3 * np.abs(m).max()) / 48:4.0f} ms  <300 {part(0, 300):.0%}  300-2k {part(300, 2000):.0%}  >2k {part(2000, 24000):.0%}")
        wavfile.write(ICI / f"ecoute {famille.__name__}.wav", SR, (np.concatenate([suite[k] for k in (0, 2, 1, 3)], 1).T * 32767).astype(np.int16))      # début, repère, fin, erreur
