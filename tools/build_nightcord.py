#!/usr/bin/env python3
"""Reconstruit le moteur de mods Allcords depuis l'extension Chrome de Nightcord.

Le bundle Allcords (rust/src/vencord/browser.js et browser.css) n'est pas modifié à
la main : il est produit depuis l'archive officielle `extension-chrome.zip` de
Nightcord, dont l'empreinte SHA-256 est vérifiée, en :
  1. retirant entièrement les plugins listés dans tools/patches-nightcord.json
     (leur code, leur enregistrement et leur initialisation) ;
  2. appliquant les patchs texte (CSS injectée par Allcords, libellés) ;
  3. vérifiant la syntaxe (node --check) et qu'aucun identifiant retiré n'est
     encore utilisé ailleurs.

Usage :
    python tools/build_nightcord.py              # télécharge l'archive, puis construit
    python tools/build_nightcord.py --zip FICHIER # utilise une archive déjà téléchargée
    python tools/build_nightcord.py --check      # construit et vérifie, sans écrire

Pour changer de version : mettre à jour "source" (version, zip, sha256) dans
patches-nightcord.json ; si un patch ou un plugin n'est plus trouvé, le script
s'arrête en le nommant, sans rien écrire.
"""
import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import urllib.request
import zipfile

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CONFIG = os.path.join(REPO, "tools", "patches-nightcord.json")
OUT_DIR = os.path.join(REPO, "rust", "src", "vencord")

MUST_KEEP = [
    "var Vencord=",
    "VencordNative",
    "Allcords Settings",
]

ID = r"[A-Za-z_$][\w$]*"


def fail(msg):
    sys.exit(f"Arrêt : {msg} (aucun fichier écrit).")


# --- Lecture JS minimale ------------------------------------------------------------
# blank() rend une copie de même longueur où le contenu des chaînes, gabarits, regex
# et commentaires est remplacé par des espaces (les expressions ${...} des gabarits
# sont gardées). Sur cette copie, accolades et identifiants se lisent sans piège.

REGEX_PREFIX = set("(,=:[!&|?{};+-*%<>~^")
REGEX_KEYWORDS = ("return", "typeof", "case", "do", "else", "in", "of", "void", "delete", "throw", "new")


def regex_allowed(s, i):
    j = i - 1
    while j >= 0 and s[j] in " \t\r\n":
        j -= 1
    if j < 0 or s[j] in REGEX_PREFIX:
        return True
    for kw in REGEX_KEYWORDS:
        if s.endswith(kw, 0, j + 1) and (j - len(kw) < 0 or not re.match(r"[\w$]", s[j - len(kw)])):
            return True
    return False


def blank(s, spans=None):
    out = list(s)
    stack = []  # '`' gabarit ou '{' (bloc / expression de gabarit)
    i, n = 0, len(s)

    def clear(a, b):
        for k in range(a, b):
            if out[k] != "\n":
                out[k] = " "

    while i < n:
        c = s[i]
        if stack and stack[-1] == "`":
            if c == "\\":
                clear(i, min(i + 2, n)); i += 2; continue
            if c == "`":
                stack.pop(); i += 1; continue
            if c == "$" and i + 1 < n and s[i + 1] == "{":
                stack.append("{"); i += 2; continue
            if spans is not None:
                if spans and spans[-1][1] == i and spans[-1][2] == "`":
                    spans[-1][1] = i + 1
                else:
                    spans.append([i, i + 1, "`"])
            clear(i, i + 1); i += 1; continue
        if c in "\"'":
            j = i + 1
            while j < n and s[j] != c:
                j += 2 if s[j] == "\\" else 1
            if spans is not None:
                spans.append([i + 1, j, c])
            clear(i + 1, j); i = j + 1; continue
        if c == "`":
            stack.append("`"); i += 1; continue
        if c == "/" and i + 1 < n and s[i + 1] == "/":
            j = s.find("\n", i); j = n if j < 0 else j
            clear(i, j); i = j; continue
        if c == "/" and i + 1 < n and s[i + 1] == "*":
            j = s.index("*/", i) + 2
            clear(i, j); i = j; continue
        if c == "/" and regex_allowed(s, i):
            j = i + 1; in_class = False
            while j < n:
                d = s[j]
                if d == "\\":
                    j += 2; continue
                if d == "[": in_class = True
                elif d == "]": in_class = False
                elif d == "/" and not in_class: break
                j += 1
            clear(i + 1, j); i = j + 1; continue
        if c == "{":
            stack.append("{")
        elif c == "}" and stack:
            stack.pop()
        i += 1
    return "".join(out)


def match_brace(b, start):
    """Sur le texte blanchi : index juste après l'accolade qui ferme b[start]."""
    depth = 0
    for i in range(start, len(b)):
        if b[i] == "{":
            depth += 1
        elif b[i] == "}":
            depth -= 1
            if depth == 0:
                return i + 1
    fail("accolade non refermée")


def statement_end(b, brace):
    """`=b(()=>{...})` suivi éventuellement de `;` : fin de l'instruction."""
    end = match_brace(b, brace)
    if b[end] != ")":
        fail("forme d'initialisation inattendue")
    end += 1
    return end + 1 if b.startswith(";", end) else end


# --- Retrait d'un plugin -----------------------------------------------------------

def top_level_names(b_module):
    """Noms déclarés au premier niveau du module (fonctions et var)."""
    flat, i, n = [], 0, len(b_module)
    while i < n:
        if b_module[i] == "{":
            j = match_brace(b_module, i)
            flat.append("{}")
            i = j
            continue
        flat.append(b_module[i]); i += 1
    top = "".join(flat)
    names = set(re.findall(r"(?:^|[;}\s])(?:async )?function\*? ?(%s)\(" % ID, top))
    for decl in re.findall(r"(?:^|[;}\s])var ([^;=]*(?:=\{\})?(?:,[^;=]*(?:=\{\})?)*)", top):
        for part in decl.split(","):
            name = part.split("=")[0].strip()
            if re.fullmatch(ID, name):
                names.add(name)
    names |= set(re.findall(r"(%s)=b\(\(\)=>\{\}" % ID, top))
    return names


def remove_plugin(js, entry):
    name = entry["name"]
    hits = [m.start() for m in re.finditer(r'=k\(\{name:"%s"' % re.escape(name), js)]
    if len(hits) > 1:
        # Deux plugins du même nom : on garde celui dont le dossier est indiqué.
        def folder_of(pos):
            var = re.search(r"(%s)$" % ID, js[:pos]).group(1)
            m = re.search(r"\[%s\.name\]:\{folderName:\"[^\"]*/([^\"/]*)\"" % re.escape(var), js)
            return m and m.group(1)
        hits = [h for h in hits if folder_of(h) == entry["folder"]]
    if len(hits) != 1:
        fail(f"plugin {name} : {len(hits)} définition(s) trouvée(s), 1 attendue")
    pos = hits[0]
    plugin_var = re.search(r"(%s)$" % ID, js[:pos]).group(1)
    b = blank(js)

    # L'instruction `var ...,init=b(()=>{ ... P=k({name:"X"...}) ... });` qui le contient.
    found = None
    for m in reversed(list(re.finditer(r"var (?:%s,)*(%s)=b\(\(\)=>\{" % (ID, ID), b[:pos]))):
        end = statement_end(b, m.end() - 1)
        if end > pos:
            found = (m.start(), end, m.group(1))
            break
    if not found:
        fail(f"plugin {name} : initialisation introuvable")
    var_start, end, init = found

    # Début du module : fin de l'instruction `=b(()=>{...})` qui précède.
    mod_start = 0
    # (un module CommonJS `X=Xa(e=>{...})` placé juste avant compte aussi comme frontière)
    for m in reversed(list(re.finditer(r"=(?:b\(\(\)=>|Xa\(%s=>)\{" % ID, b[:var_start]))):
        e = statement_end(b, m.end() - 1)
        if e <= var_start:
            mod_start = e
            break
    names = top_level_names(b[mod_start:end])
    size = end - mod_start
    js = js[:mod_start] + js[end:]

    # Enregistrement dans la liste des plugins et dans la carte des dossiers.
    reg = "[%s.name]:%s," % (plugin_var, plugin_var)
    if js.count(reg) != 1:
        fail(f"plugin {name} : enregistrement introuvable")
    js = js.replace(reg, "", 1)
    folder = re.compile(r"\[%s\.name\]:\{folderName:\"[^\"]*/%s\",userPlugin:!1\}," % (re.escape(plugin_var), re.escape(entry["folder"])))
    js, k = folder.subn("", js)
    if k != 1:
        fail(f"plugin {name} : entrée de dossier introuvable")
    # Appel d'initialisation dans la liste de démarrage.
    js, k = re.subn(r"(?<=[;(])%s\(\);" % re.escape(init), "", js)
    # Un module annexe du plugin peut aussi l'appeler (il devient orphelin et part ensuite).
    if k != entry.get("init_calls", 1):
        fail(f"plugin {name} : appel d'initialisation {init}() trouvé {k} fois")

    # Description longue dans la table `Nom:`...``.
    js, k = re.subn(r"(?<=[,{])%s:`(?:[^`\\]|\\.)*`," % re.escape(name), "", js)
    if k > 1:
        fail(f"plugin {name} : {k} descriptions longues")
    return js, names | {init}, size


INIT_DEF = re.compile(r"(?:var |,)(%s)=b\(\(\)=>\{" % ID)


def module_bounds(b, init):
    """(début, fin) du module dont l'initialisation est `init=b(()=>{...})`."""
    m = re.search(r"var (?:%s,)*%s=b\(\(\)=>\{" % (ID, re.escape(init)), b)
    if not m:
        return None
    end = statement_end(b, m.end() - 1)
    start = 0
    for p in reversed(list(re.finditer(r"=b\(\(\)=>\{", b[: m.start()]))):
        e = statement_end(b, p.end() - 1)
        if e <= m.start():
            start = e
            break
    return start, end


def orphan_inits(js, b=None):
    """Modules dont la fonction d'initialisation n'est appelée nulle part."""
    b = b if b is not None else blank(js)
    called = set(re.findall(r"(?<![\w$.])(%s)\(\)" % ID, b))
    return set(INIT_DEF.findall(b)) - called


def drop_orphans(js, before):
    """Retire les modules devenus orphelins (le code annexe des plugins retirés)."""
    dropped, keep = [], set(before)
    while True:
        b = blank(js)
        new = sorted(orphan_inits(js, b) - keep)
        if not new:
            return js, dropped
        idents = None
        for init in new:
            bounds = module_bounds(b, init)
            if not bounds:
                keep.add(init)
                continue
            start, end = bounds
            names = top_level_names(b[start:end])
            if idents is None:
                from collections import Counter
                idents = Counter(re.findall(r"(?<![\w$.])(%s)(?![\w$])" % ID, b))
            inside = Counter(re.findall(r"(?<![\w$.])(%s)(?![\w$])" % ID, b[start:end]))
            if any(idents[n] > inside[n] for n in names):
                keep.add(init)  # encore utilisé ailleurs : on garde
                continue
            js = js[:start] + js[end:]
            dropped.append((init, end - start))
            break  # positions changées : on recommence


def still_referenced(js, names):
    """Identifiants retirés encore utilisés hors chaînes, propriétés et clés d'objet."""
    b = blank(js)
    left = []
    for n in sorted(names):
        for m in re.finditer(r"(?<![\w$.])%s(?![\w$])" % re.escape(n), b):
            after = b[m.end():m.end() + 1]
            before = b[max(0, m.start() - 1):m.start()]
            if after == ":" and before in ",{":
                continue  # clé d'objet
            left.append(f"{n}@{m.start()}")
            break
    return left


# --- Nom visible : Allcords ----------------------------------------------------------

BRAND = re.compile(r"NightCord|Nightcord|NIGHTCORD")


def logo_b64(name):
    import base64
    return base64.b64encode(open(os.path.join(REPO, "tools", name), "rb").read()).decode()


def rebrand(js, cfg):
    """Remplace Nightcord par Allcords dans les textes affichés uniquement.

    Ne touche pas : clés de stockage, classes CSS, chemins et adresses (sans espace
    ou en minuscules), ni les crédits d'auteur (authors:[{name:"Nightcord",...}] et
    « ported/modified by Nightcord »), que la licence de Nightcord exige."""
    rb = cfg["rebrand"]
    for old, new in rb["tokens"].items():
        js = re.sub(r"(?<![\w$])%s(?![\w$])" % re.escape(old), new, js)
    payloads = set(re.findall(r'"data:image/png;base64,([A-Za-z0-9+/=]+)"', js))
    for sha, logo in rb["images"].items():
        hit = [m for m in payloads if hashlib.sha256(m.encode()).hexdigest() == sha]
        if not hit:
            fail(f"image à remplacer introuvable ({sha[:12]}…)")
        js = js.replace(hit[0], logo_b64(logo))
    for url, logo in rb["image_urls"].items():
        if js.count(url) != 1:
            fail(f"image {url} trouvée {js.count(url)} fois")
        js = js.replace(url, "data:image/png;base64," + logo_b64(logo))

    spans = []
    blank(js, spans)
    keep = [re.compile(k) for k in rb["keep_text"]]
    changed = 0
    for a, b, quote in reversed(spans):
        text = js[a:b]
        if not BRAND.search(text):
            continue
        visible = bool(re.search(r"\s", text)) or text in ("Nightcord", "NightCord") or text.startswith("Nightcord#")
        if not visible:
            continue
        if text == "Nightcord" and js[a - 6:a] == 'name:"' and js.startswith('",id:', b):
            continue  # crédit d'auteur d'un plugin
        if any(k.search(text) for k in keep):
            continue
        new = text.replace("Nightcord's", "Allcords'")
        new = BRAND.sub(lambda m: "ALLCORDS" if m.group(0).isupper() else "Allcords", new)
        js = js[:a] + new + js[b:]
        changed += 1
    for old, new in rb["text"].items():
        if old not in js:
            fail(f"texte à renommer introuvable : {old}")
        js = js.replace(old, new)
    return js, changed


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--zip", help="archive extension-chrome.zip déjà téléchargée")
    ap.add_argument("--check", action="store_true", help="vérifier sans écrire")
    args = ap.parse_args()
    cfg = json.load(open(CONFIG, encoding="utf-8"))
    src = cfg["source"]

    tmp = tempfile.mkdtemp(prefix="allcords-nightcord-")
    try:
        zip_path = args.zip
        if not zip_path:
            zip_path = os.path.join(tmp, "extension-chrome.zip")
            print(f"Téléchargement de Nightcord {src['version']}…")
            req = urllib.request.Request(src["zip"], headers={"User-Agent": "allcords-build"})
            with urllib.request.urlopen(req) as r, open(zip_path, "wb") as f:
                f.write(r.read())
        digest = hashlib.sha256(open(zip_path, "rb").read()).hexdigest()
        if digest != src["sha256"]:
            fail(f"empreinte SHA-256 inattendue ({digest})")
        with zipfile.ZipFile(zip_path) as z:
            js = z.read(src["js"]).decode("utf-8")
            css = z.read(src["css"]).decode("utf-8")
        js = js.replace("\r\n", "\n")
        css = css.replace("\r\n", "\n")
        size_before = len(js)

        orphans_before = orphan_inits(js)
        removed_names = set()
        for entry in cfg["remove_plugins"]:
            js, names, size = remove_plugin(js, entry)
            removed_names |= names
            # Modules annexes qui s'appellent entre eux (cycle) : jamais orphelins, on les nomme.
            for init in entry.get("drop_modules", []):
                bounds = module_bounds(blank(js), init)
                if not bounds:
                    fail(f"plugin {entry['name']} : module annexe {init} introuvable")
                start, end = bounds
                removed_names |= top_level_names(blank(js)[start:end]) | {init}
                js = js[:start] + js[end:]
                js, k = re.subn(r"(?<=[;(])%s\(\);" % re.escape(init), "", js)
                size += end - start
            print(f"  retiré : {entry['name']} ({size} o, {len(names)} identifiants)")
        js, dropped = drop_orphans(js, set(orphans_before))
        print(f"  modules annexes devenus inutiles retirés : {len(dropped)} ({sum(d[1] for d in dropped)} o)")

        js, changed = rebrand(js, cfg)
        print(f"  textes renommés en Allcords : {changed}")

        missing = []
        for p in cfg["patches"]:
            if p["old"] not in js:
                missing.append(p.get("note") or p["old"][:70])
                continue
            new = re.sub(r"\{\{file:([\w.-]+)\}\}", lambda m: open(os.path.join(REPO, "tools", m.group(1)), encoding="utf-8").read().replace("\r\n", "\n").strip().rstrip(";"), p["new"])
            new = re.sub(r"\{\{png:([\w.-]+)\}\}", lambda m: "data:image/png;base64," + logo_b64(m.group(1)), new)
            js = js.replace(p["old"], new) if p.get("all") else js.replace(p["old"], new, 1)
        if missing:
            fail("patch(s) introuvable(s) : " + " ; ".join(missing))

        # Scripts Allcords ajoutés après le moteur (ex. message de bienvenue).
        for name in cfg.get("append", []):
            extra = open(os.path.join(REPO, "tools", name), encoding="utf-8").read().replace("\r\n", "\n")
            extra = re.sub(r"\{\{png:([\w.-]+)\}\}", lambda m: "data:image/png;base64," + logo_b64(m.group(1)), extra)
            js += "\n" + extra

        problems = []
        for marker in MUST_KEEP:
            if marker not in js:
                problems.append(f"marqueur attendu absent : {marker!r}")
        for marker in cfg["must_drop"]:
            if marker in js:
                problems.append(f"texte qui devrait avoir disparu : {marker!r}")
        for entry in cfg["remove_plugins"]:
            if re.search(r'name:"%s"' % entry["name"], js):
                problems.append(f"plugin encore défini : {entry['name']}")
        left = still_referenced(js, removed_names)
        if left:
            problems.append("identifiants retirés encore utilisés : " + ", ".join(left))

        check = os.path.join(tmp, "check.js")
        open(check, "w", encoding="utf-8").write(js)
        node = shutil.which("node")
        if not node:
            problems.append("node introuvable : vérification de syntaxe impossible")
        else:
            r = subprocess.run([node, "--check", check], capture_output=True, text=True)
            if r.returncode != 0:
                problems.append("syntaxe JS invalide : " + (r.stderr.strip().splitlines() or ["?"])[-1])
        if problems:
            print("\nVérifications échouées :")
            for p in problems:
                print("  -", p)
            fail("bundle refusé")

        print(f"OK — Nightcord {src['version']} : {len(cfg['remove_plugins'])} plugins retirés, "
              f"{len(cfg['patches'])} patchs ; JS {size_before} -> {len(js)} o, CSS {len(css)} o.")
        if args.check:
            print("Mode --check : rien n'a été écrit.")
            return
        header = (f"// Allcords mod engine: Nightcord {src['version']} (GPL-3.0-or-later)\n"
                  f"// {cfg['credits']}\n"
                  "// Built by tools/build_nightcord.py; removed plugins: "
                  + ", ".join(e["name"] for e in cfg["remove_plugins"]) + ".\n")
        with open(os.path.join(OUT_DIR, "browser.js"), "wb") as f:
            f.write((header + js).encode("utf-8"))
        with open(os.path.join(OUT_DIR, "browser.css"), "wb") as f:
            f.write(css.encode("utf-8"))
        print("Écrit dans", OUT_DIR)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
