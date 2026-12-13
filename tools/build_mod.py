#!/usr/bin/env python3
"""Reconstruit le moteur de mods Allcords depuis un build Vencord vierge.

Le bundle Allcords (rust/src/vencord/browser.js et browser.css) n'est pas
modifié à la main : il est produit en appliquant les patchs de tools/patches.json
au build officiel « devbuild » de Vencord. Mettre le moteur à jour revient donc à
relancer ce script, et non à refaire les retouches une par une.

Usage :
    python tools/build_mod.py            # télécharge le build vierge, puis patche
    python tools/build_mod.py --from DIR # utilise browser.js/.css déjà présents dans DIR
    python tools/build_mod.py --check    # applique en mémoire et vérifie, sans écrire

Si un patch n'est plus trouvé (Vencord a changé un identifiant minifié), le script
s'arrête en nommant le patch à re-dériver, plutôt que de produire un bundle cassé.
"""
import argparse
import json
import os
import sys
import tempfile
import urllib.request

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
PATCHES = os.path.join(REPO, "tools", "patches.json")
OUT_DIR = os.path.join(REPO, "rust", "src", "vencord")

# Marqueurs vérifiés après patch : ce qui doit rester (le mod doit fonctionner)
# et ce qui ne doit plus apparaître (texte visible rebrandé/retiré).
MUST_KEEP = [
    "var Vencord=",            # le moteur s'auto-initialise
    "VencordNative",           # pont interne
    'window.VencordStyles',    # registre de styles
    '.encode("Vencord")',      # chiffrement des réglages — ne jamais toucher
    "github.com/Vendicated/Vencord",  # liens de mise à jour réels
    "Allcords Settings",       # onglet rebrandé
]
MUST_DROP = [
    "Vencord Cloud", "Vencord Donor", "Vencord Contributor",
    "Support the Project", "Quick Actions", "Vencord Notifications",
    "panelTitle:\"Allcords Cloud\"",  # l'onglet Cloud a été retiré
]


def fetch(url, dest):
    req = urllib.request.Request(url, headers={"User-Agent": "allcords-build"})
    with urllib.request.urlopen(req) as r, open(dest, "wb") as f:
        f.write(r.read())


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--from", dest="src", help="dossier contenant browser.js et browser.css vierges")
    ap.add_argument("--check", action="store_true", help="vérifier sans écrire")
    args = ap.parse_args()

    doc = json.load(open(PATCHES, encoding="utf-8"))
    patches = doc["patches"]

    # 1) Récupérer le build vierge.
    if args.src:
        js_path = os.path.join(args.src, "browser.js")
        css_path = os.path.join(args.src, "browser.css")
        if not (os.path.exists(js_path) and os.path.exists(css_path)):
            sys.exit(f"browser.js/browser.css introuvables dans {args.src}")
    else:
        tmp = tempfile.mkdtemp(prefix="allcords-vencord-")
        js_path = os.path.join(tmp, "browser.js")
        css_path = os.path.join(tmp, "browser.css")
        print("Téléchargement du build Vencord vierge…")
        fetch(doc["source"]["js"], js_path)
        fetch(doc["source"]["css"], css_path)

    # Lecture binaire puis décodage : on préserve exactement les octets (fins de
    # ligne CRLF comprises), les patchs n'en ajoutent pas.
    js = open(js_path, "rb").read().decode("utf-8")
    css = open(css_path, "rb").read().decode("utf-8")
    native_before = js.count("VencordNative")

    # 2) Appliquer les patchs, dans l'ordre.
    missing = []
    for e in patches:
        old, new = e["old"], e["new"]
        if old not in js:
            missing.append(e)
            continue
        js = js.replace(old, new) if e.get("all") else js.replace(old, new, 1)
    if missing:
        print(f"\n{len(missing)} patch(s) introuvable(s) — à re-dériver depuis la nouvelle version :")
        for e in missing:
            label = e.get("note") or e["old"][:70]
            print("  -", label)
        sys.exit("Arrêt : aucun fichier écrit.")

    # 3) Vérifier les invariants.
    problems = []
    # Les renommages ne touchent pas VencordNative ; seul le retrait des Quick
    # Actions en enlève deux (Edit QuickCSS, View Source Code). Toute autre baisse
    # signale une corruption d'identifiant.
    native_after = js.count("VencordNative")
    if not (native_before - 2 <= native_after <= native_before):
        problems.append(f"VencordNative inattendu ({native_before} -> {native_after})")
    for marker in MUST_KEEP:
        if marker not in js:
            problems.append(f"marqueur attendu absent : {marker!r}")
    for marker in MUST_DROP:
        if marker in js:
            problems.append(f"texte qui devrait avoir disparu : {marker!r}")
    if problems:
        print("\nVérifications échouées :")
        for p in problems:
            print("  -", p)
        sys.exit("Arrêt : aucun fichier écrit.")

    print(f"OK — {len(patches)} patchs appliqués ; VencordNative={js.count('VencordNative')} ; "
          f"JS {len(js)} o, CSS {len(css)} o (copie directe).")

    if args.check:
        print("Mode --check : rien n'a été écrit.")
        return

    # 4) Écrire le bundle Allcords (binaire : octets exacts).
    with open(os.path.join(OUT_DIR, "browser.js"), "wb") as f:
        f.write(js.encode("utf-8"))
    if doc.get("css_passthrough", True):
        with open(os.path.join(OUT_DIR, "browser.css"), "wb") as f:
            f.write(css.encode("utf-8"))
    print("Écrit dans", OUT_DIR)


if __name__ == "__main__":
    main()
