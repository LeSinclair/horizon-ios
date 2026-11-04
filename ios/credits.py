#!/usr/bin/env python3
"""The credits and licenses an iPhone build carries (Files › On My iPhone › Horizon › Credits) and
a release publishes beside its .ipa:

    CREDITS.md               who made what: Horizon, the port, the built-in mods, sounds, fonts, art
    THIRD_PARTY_LICENSES.txt every Rust crate in the iOS build, with its license texts
    NOTICES.md               Horizon's THIRD_PARTY_NOTICES.md
    LICENSE-Horizon.txt, the font licenses and Kenney's

    ios/credits.py --source DIR --out DIR [--mods JSON]

`--mods` is native_mods.py's HORIZON_NATIVE_CREDITS (a JSON list), or a file holding it.
"""
import argparse
import json
import os
import shutil
import subprocess
import sys

LICENSE_NAMES = ("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE", "COPYRIGHT")


def crates(source):
    """Every package the iOS app links (horizon-client, iOS target, its features), by name."""
    r = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--filter-platform", "aarch64-apple-ios",
         "--manifest-path", os.path.join(source, "Cargo.toml"),
         "--no-default-features", "--features", "horizon-client/audio"],
        capture_output=True, text=True, check=True)
    meta = json.loads(r.stdout)
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    root = next(p["id"] for p in meta["packages"] if p["name"] == "horizon-client")
    seen, todo = set(), [root]
    while todo:
        pid = todo.pop()
        if pid in seen:
            continue
        seen.add(pid)
        for dep in nodes[pid]["deps"]:
            # Build-only and dev-only edges don't end up in the app.
            kinds = {k.get("kind") for k in dep.get("dep_kinds", [])}
            if kinds and kinds <= {"dev", "build"}:
                continue
            todo.append(dep["pkg"])
    return sorted((packages[p] for p in seen), key=lambda p: (p["name"], p["version"]))


def license_texts(package):
    folder = os.path.dirname(package["manifest_path"])
    texts = []
    try:
        names = sorted(os.listdir(folder))
    except OSError:
        return texts
    for name in names:
        if name.upper().startswith(LICENSE_NAMES):
            path = os.path.join(folder, name)
            if os.path.isfile(path):
                try:
                    texts.append((name, open(path, encoding="utf-8", errors="replace").read().strip()))
                except OSError:
                    pass
    if not texts and package.get("license_file"):
        path = os.path.join(folder, package["license_file"])
        if os.path.isfile(path):
            texts.append((os.path.basename(path), open(path, errors="replace").read().strip()))
    return texts


def third_party(source, out):
    pkgs = [p for p in crates(source) if not p["manifest_path"].startswith(os.path.abspath(source))]
    groups = {}
    for p in pkgs:
        key = tuple(t for _, t in license_texts(p)) or ("(no license file shipped; license: "
                                                         + (p.get("license") or "unknown") + ")",)
        groups.setdefault(key, []).append(p)
    with open(os.path.join(out, "THIRD_PARTY_LICENSES.txt"), "w") as f:
        f.write("Third-party Rust crates in Horizon for iPhone and iPad\n")
        f.write("=" * 56 + "\n\n")
        f.write(f"{len(pkgs)} crates. Each block lists crates that ship the same license text, then it.\n\n")
        for texts, members in sorted(groups.items(), key=lambda g: g[1][0]["name"]):
            f.write("-" * 72 + "\n")
            for p in members:
                who = ", ".join(p.get("authors") or [])
                f.write(f"{p['name']} {p['version']}  ({p.get('license') or 'see text'})"
                        f"{'  ' + p['repository'] if p.get('repository') else ''}"
                        f"{'  by ' + who if who else ''}\n")
            f.write("\n")
            for t in texts:
                f.write(t + "\n\n")
    return len(pkgs)


def standard_apache():
    """The Apache License 2.0's text, as a crate in Cargo's cache ships it."""
    import glob
    for path in glob.glob(os.path.expanduser("~/.cargo/registry/src/*/*/LICENSE-APACHE*")):
        text = open(path, errors="replace").read()
        if "Apache License" in text and "Version 2.0" in text:
            return text.strip()
    return None


def mod_licenses(mods, out):
    """Each mod's own license text from its source repository (MIT and the others ask that it
    travel with the code): MOD_LICENSES.txt. Returns the mods whose text wasn't found."""
    import re
    import urllib.request
    missing = []
    with open(os.path.join(out, "MOD_LICENSES.txt"), "w") as f:
        f.write("Licenses of the built-in mods, from their source repositories\n")
        f.write("=" * 62 + "\n\n")
        for m in mods:
            src = m.get("source", "")
            hit = re.match(r"https://github\.com/([^/]+)/([^/]+)(?:/tree/([^/]+)/(.*))?", src)
            text = None
            if hit:
                owner, repo, branch, sub = hit.groups()
                repo = repo.removesuffix(".git")
                branches = [branch] if branch else ["main", "master"]
                folders = ([sub.strip("/")] if sub else []) + [""]
                for b in branches:
                    for folder in folders:
                        for name in ("LICENSE", "LICENSE.md", "LICENSE.txt", "COPYING", "LICENCE"):
                            path = "/".join(x for x in (folder, name) if x)
                            url = f"https://raw.githubusercontent.com/{owner}/{repo}/{b}/{path}"
                            try:
                                with urllib.request.urlopen(url, timeout=20) as r:
                                    text = r.read().decode("utf-8", "replace").strip()
                                break
                            except Exception:  # noqa: BLE001 - try the next name
                                continue
                        if text:
                            break
                    if text:
                        break
            f.write("-" * 72 + "\n")
            f.write(f"{m['name']} {m['version']} ({m['license']}) {src}\n\n")
            if not text and "Apache-2.0" in m.get("license", ""):
                text = standard_apache()
                if text:
                    text = ("(The repository has no license file; the registry lists Apache-2.0, whose text "
                            "follows.)\n\n" + text)
            if text:
                f.write(text + "\n\n")
            else:
                missing.append(m["name"])
                f.write(f"(No license file found in its repository; the registry lists it as {m['license']}.)\n\n")
    return missing


def credits_md(mods, crate_count, out):
    lines = [
        "# Horizon for iPhone and iPad: credits",
        "",
        "## Horizon",
        "",
        "Minecraft: Java Edition 26.3 rewritten in Rust, by **Ludovic Marie and the Horizon contributors**,",
        "under the MIT License (LICENSE-Horizon.txt). Source: https://github.com/horizon-rust/horizon",
        "",
        "**iPhone and iPad port, in-app launcher, touch controls, touch support for mods, startup intro and",
        "loading screens: LeSinclair**, under the same MIT License.",
        "",
        "Not an official Minecraft product. Not approved by or associated with Mojang or Microsoft.",
        "Minecraft is a trademark of Mojang AB. This app contains no Minecraft game files: players use the",
        "files of their own copy of Minecraft: Java Edition.",
        "",
    ]
    if mods:
        lines += [f"## Built-in mods ({len(mods)})", "",
                  "From Horizon's mod registry (https://github.com/horizon-rust/horizon-mods), compiled into",
                  "this build. Each keeps its own license and authors:", ""]
        for m in mods:
            authors = ", ".join(m.get("authors") or []) or "its author"
            mod_note = " Modified for this build: fixes for this Horizon version (ios/mod-patches)." if m.get("modified") else ""
            lines.append(f"- **{m['name']}** {m['version']} by {authors}. {m['license']}. {m['source']}{mod_note}")
        copyleft = [m["name"] for m in mods if "GPL" in m.get("license", "")]
        lines += [""]
        if copyleft:
            lines += [
                f"{', '.join(copyleft)} are under the GNU GPL/LGPL: the app as a whole is offered under",
                "those licenses' terms for their parts, and the complete source of this build (Horizon, the",
                "port and every mod, as compiled) is published with the release (horizon-ios-source.tar.gz).",
                "",
            ]
    lines += [
        "## Sounds, fonts and art",
        "",
        "- Interface Sounds by **Kenney** (https://kenney.nl), CC0 1.0 (LICENSE-Kenney-Interface-Sounds.txt).",
        "- **Geist** and **Geist Mono** by The Geist Project Authors (Vercel), **Pixelify Sans** by The Pixelify Sans",
        "  Project Authors, **Bricolage Grotesque** by The Bricolage Grotesque Project Authors: SIL Open Font",
        "  License 1.1 (OFL-*.txt).",
        "- **Pixelarticons** by Gerrit Halfmann, MIT.",
        "- Frame generation shaders ported from the **AMD FidelityFX SDK**, MIT. AMD and FidelityFX are AMD's",
        "  trademarks; Horizon is not affiliated with AMD.",
        "- **wgpu** and **naga** by the gfx-rs developers, MIT or Apache-2.0 (with fixes, see NOTICES.md).",
        "",
        "## Open source",
        "",
        "The built-in mods' own license texts are in MOD_LICENSES.txt.",
        f"The app links {crate_count} Rust crates; their licenses and notices are in THIRD_PARTY_LICENSES.txt.",
        "",
    ]
    with open(os.path.join(out, "CREDITS.md"), "w") as f:
        f.write("\n".join(lines))


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--source", required=True)
    p.add_argument("--out", required=True)
    p.add_argument("--mods", default="[]")
    args = p.parse_args()
    source = os.path.abspath(args.source)
    os.makedirs(args.out, exist_ok=True)
    text = open(args.mods).read() if os.path.isfile(args.mods) else args.mods
    mods = json.loads(text or "[]")
    count = third_party(source, args.out)
    missing = mod_licenses(mods, args.out) if mods else []
    credits_md(mods, count, args.out)
    if missing:
        print("No license file found for: " + ", ".join(missing), file=sys.stderr)
    copies = {
        "LICENSE": "LICENSE-Horizon.txt",
        "THIRD_PARTY_NOTICES.md": "NOTICES.md",
        "crates/horizon-theme/fonts/OFL-Geist.txt": "OFL-Geist.txt",
        "crates/horizon-theme/fonts/OFL-PixelifySans.txt": "OFL-PixelifySans.txt",
        "crates/horizon-theme/fonts/OFL-BricolageGrotesque.txt": "OFL-BricolageGrotesque.txt",
        "crates/horizon-client-render/assets/ui-sounds/LICENSE-Kenney-Interface-Sounds.txt":
            "LICENSE-Kenney-Interface-Sounds.txt",
    }
    for src, name in copies.items():
        path = os.path.join(source, src)
        if os.path.isfile(path):
            shutil.copy(path, os.path.join(args.out, name))
    print(f"Credits for {len(mods)} mods and {count} crates in {args.out}")


if __name__ == "__main__":
    sys.exit(main())
