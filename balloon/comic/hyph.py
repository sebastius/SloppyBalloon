"""Liang hyphenation with the TeX patterns (hyph-utf8) for Dutch and US English."""
import os
import re

_DATA = os.path.join(os.path.dirname(os.path.dirname(__file__)), "data", "hyph")
_cache = {}

NL_WORDS = set("de het een en van ik je jij niet dat die op te wat met voor maar ook nog er zijn ben heb wel naar "
               "als dan kan moet om bij uit hoe waar zo al nu even gewoon geen wie mijn we wij hebben deze dit toch".split())
EN_WORDS = set("the a an and of i you not that this on to what with for but also it are have was be can just if "
               "how where now there my your they does don't it's i'm is anyone should would".split())


class Hyphenator:
    def __init__(self, lang):
        self.patterns = {}
        self.exceptions = {}
        with open(os.path.join(_DATA, f"hyph-{lang}.pat.txt"), encoding="utf-8") as f:
            for pat in f.read().split():
                letters = re.sub(r"\d", "", pat)
                points = [int(d or 0) for d in re.split(r"[^\d]", pat)]
                self.patterns[letters] = points
        p = os.path.join(_DATA, f"hyph-{lang}.hyp.txt")
        if os.path.exists(p):
            with open(p, encoding="utf-8") as f:
                for w in f.read().split():
                    pos, k = set(), 0
                    for ch in w:
                        if ch == "-":
                            pos.add(k)
                        else:
                            k += 1
                    self.exceptions[w.replace("-", "")] = pos
        self.maxlen = max(len(k) for k in self.patterns)

    def points(self, word):
        """Set of positions k (1..len-1) where word may be split as word[:k] + '-' + word[k:]."""
        w = word.lower()
        if w in self.exceptions:
            return set(self.exceptions[w])
        s = "." + w + "."
        pts = [0] * (len(s) + 1)
        for i in range(len(s)):
            for j in range(i + 1, min(len(s), i + self.maxlen) + 1):
                p = self.patterns.get(s[i:j])
                if p:
                    for k, v in enumerate(p):
                        if v > pts[i + k]:
                            pts[i + k] = v
        # pts[i] belongs to the gap before s[i]; s[0] is '.', so gap before w[k] is pts[k + 1]
        return {k for k in range(2, len(w) - 1) if pts[k + 1] % 2}


def get(lang):
    if lang not in _cache:
        _cache[lang] = Hyphenator(lang)
    return _cache[lang]


def guess_lang(text):
    score = 0
    for w in re.findall(r"[A-Za-z']{1,8}", text):
        w = w.lower()
        score += (w in NL_WORDS) - (w in EN_WORDS)
    return "en-us" if score < 0 else "nl"
