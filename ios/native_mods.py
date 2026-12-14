#!/usr/bin/env python3
"""Native mods for the iPhone build (docs/native-mods.md): the ones queued in the app's launcher.

The iPhone can't compile code, so its launcher keeps the native mods the player picked in
Documents/native-mods.json. This script, run by build.sh before Xcode builds, reads that list from
the connected device (or the copy kept from last time), downloads each .hnmod from the registry,
checks its size and SHA-256 against the list, and applies the mixin bundles to a copy of this
source with horizon-mixins (https://github.com/horizon-rust/horizon-mixins, built once into
WORK/tools). A mod that doesn't apply is left out and said so; the rest are built in.

Output for build.sh, on the last lines:
    HORIZON_SOURCE=<the source to build>        (this checkout when no mod is built in)
    HORIZON_NATIVE_MODS=<id@version,...>        (what the app's launcher shows as built in)

    ios/native_mods.py --source DIR --work DIR [--device ID --bundle ID]
"""
import argparse
import hashlib
import io
import json
import os
import re
import shutil
import subprocess
import tomllib
import sys
import tarfile
import tempfile
import urllib.request
import zipfile

MIXINS_GIT = "https://github.com/horizon-rust/horizon-mixins"
INDEX_URL = "https://horizon-rust.github.io/horizon-mods/index.json"
MIXINS_REV = "a2af5c0dd4117d51ecd70066ba7a00b4a2c10dab"
MAX_FILE = 64 << 20
# What the copy never takes: build output, git, Xcode's output, links (horizon-mixins refuses them).
SKIP_TOP = {"target", ".git", "ios/build", "ios/tools/horizon-mixins"}
# horizon-mixins' source, kept in this repo (MIT; its own repository is gone): the Mac runners and
# the mod compiler build it from here.
VENDORED = os.path.join(os.path.dirname(os.path.abspath(__file__)), "tools", "horizon-mixins")


def say(line):
    print(line, file=sys.stderr, flush=True)


def pull_queue(args, keep):
    """The phone's queue, else the one kept from the last build (or the one the phone sent)."""
    if args.device and args.bundle:
        with tempfile.TemporaryDirectory() as tmp:
            dest = os.path.join(tmp, "native-mods.json")
            r = subprocess.run(
                ["xcrun", "devicectl", "device", "copy", "from", "--device", args.device,
                 "--domain-type", "appDataContainer", "--domain-identifier", args.bundle,
                 "--source", "Documents/native-mods.json", "--destination", dest],
                capture_output=True, text=True)
            if r.returncode == 0 and os.path.isfile(dest):
                shutil.copy(dest, keep)
                say("Native mods: read the queue from the phone.")
            else:
                say("Native mods: no queue on the phone (none picked, or the app isn't installed yet).")
                if not os.path.isfile(keep):
                    return []
    if not os.path.isfile(keep):
        return []
    try:
        queue = json.load(open(keep))
    except ValueError:
        return []
    return [q for q in queue if re.fullmatch(r"[a-z0-9_]{1,64}", q.get("id", ""))]


def hooks_api(source):
    text = open(os.path.join(source, "crates/horizon-client/src/game/native_hooks.rs")).read()
    m = re.search(r"pub\(crate\) const NATIVE_HOOKS_API: u32 = (\d+);", text)
    return int(m.group(1)) if m else 0


def fetch(entry, cache):
    """The .hnmod for a queued entry, checked against the size and hash the registry listed. An
    entry with `path` is a mod kept in this repo (ios/local-mods/<id>/, its horizon-mixin.toml and
    helpers): it is packed into a bundle here instead of downloaded."""
    if "path" in entry:
        return pack_local(entry)
    path = os.path.join(cache, f"{entry['id']}-{entry['sha256'][:16]}.hnmod")
    if not os.path.isfile(path):
        url = entry["url"]
        if not url.startswith("https://github.com/"):
            raise ValueError(f"not a registry address: {url}")
        with urllib.request.urlopen(url, timeout=60) as r:
            data = r.read(MAX_FILE + 1)
        if len(data) > MAX_FILE:
            raise ValueError("larger than the registry allows")
        tmp = path + ".partial"
        open(tmp, "wb").write(data)
        os.replace(tmp, path)
    data = open(path, "rb").read()
    if len(data) != entry["size"] or hashlib.sha256(data).hexdigest() != entry["sha256"]:
        os.remove(path)
        raise ValueError("its size or SHA-256 isn't the one the registry listed")
    return data


def pack_local(entry):
    here = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), entry["path"])
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as z:
        z.writestr("horizon-native.json", json.dumps({"id": entry["id"]}))
        for root, dirs, files in os.walk(here):
            dirs[:] = [d for d in dirs if not d.startswith(".")]
            for f in sorted(files):
                if f.endswith(".md"):
                    continue
                full = os.path.join(root, f)
                z.write(full, f"mixins/{entry['id']}/{os.path.relpath(full, here)}")
    return buf.getvalue()


def patch(entry, out):
    """Horizon's own fixes for a mod version (ios/mod-patches/<id>-<version>/*.patch, applied in
    name order): API changes since the revision it was made on, and the touch controls it needs."""
    here = os.path.join(os.path.dirname(os.path.abspath(__file__)), "mod-patches",
                        f"{entry['id']}-{entry['version']}")
    if not os.path.isdir(here):
        return
    for name in sorted(os.listdir(here)):
        if not name.endswith(".patch"):
            continue
        r = subprocess.run(["patch", "-p1", "--batch", "--forward", "--silent", "-d", out,
                            "-i", os.path.join(here, name)], capture_output=True, text=True)
        if r.returncode != 0:
            raise ValueError(f"Horizon's patch {name} doesn't fit: {(r.stdout + r.stderr).strip()[:200]}")


def unpack(entry, data, into, revision, api):
    """The bundle's mixins/<id>/ into `into`/<id>, pinned to the revision this source is."""
    mod_id = entry["id"]
    z = zipfile.ZipFile(io.BytesIO(data))
    native = json.loads(z.read("horizon-native.json"))
    if native.get("id") != mod_id:
        raise ValueError("the file is another mod")
    needs = native.get("hooks")
    if needs is not None and needs > api:
        raise ValueError(f"needs native hook points {needs}, this Horizon has {api}")
    prefix = f"mixins/{mod_id}/"
    out = os.path.join(into, mod_id)
    shutil.rmtree(out, ignore_errors=True)
    for name in z.namelist():
        if name.endswith("/") or not name.startswith(prefix):
            continue
        rel = name[len(prefix):]
        if rel.startswith("/") or ".." in rel.split("/"):
            raise ValueError(f"bad path {name}")
        target = os.path.join(out, rel)
        os.makedirs(os.path.dirname(target), exist_ok=True)
        open(target, "wb").write(z.read(name))
    manifest = os.path.join(out, "horizon-mixin.toml")
    text = open(manifest).read()
    text = re.sub(r'(?m)^horizon_revision\s*=.*$', f'horizon_revision = "{revision}"', text)
    open(manifest, "w").write(text)
    patch(entry, out)
    gate(out, mod_id)
    return out


# Hooks that run whether the mod is on or not: its row and settings page in Options > Mods, and
# the allocator set up before any settings are read.
UNGATED = ("::native_mods", "::native_settings", "::native_settings_click", "configure_allocator")


GATE_CRATES = ("horizon_client", "horizon_client_lib", "horizon_client_render")


def gate(out, mod_id):
    """Starts each of the mod's hook helpers with `native_gate("<id>")`: a built-in mod the player
    switched off does nothing, whatever the mod itself checks (the phone can't rebuild without it).
    The helper then lets the original code run: `return;`, `ControlFlow::Continue(())`, or the
    value it was given back for RETURN / MODIFY_VARIABLE injections."""
    manifest = os.path.join(out, "horizon-mixin.toml")
    for inj in tomllib.load(open(manifest, "rb")).get("injection", []):
        target, helper = inj.get("target", ""), inj.get("helper")
        if not helper or target.endswith(UNGATED):
            continue
        # Crates under horizon-client-render (horizon-optifine, …) can't reach the gate; a mod's
        # hooks there only serve what its gated client hooks set up.
        if target.split("::", 1)[0] not in GATE_CRATES:
            continue
        path = os.path.join(out, helper)
        code = open(path).read()
        if f'native_gate("{mod_id}")' in code:
            continue  # one helper used by several injections
        m = re.search(r"(?m)^(?:pub(?:\([^)]*\))?\s+)?fn\s+\w+", code)
        if not m:
            raise ValueError(f"hook helper {helper} has no top-level fn")
        brace = code.index("{", code.index(")", m.end()))
        signature = code[m.end():brace]
        ret = signature.split("->", 1)[1].strip() if "->" in signature else ""
        if not ret:
            back = "return;"
        elif "ControlFlow" in ret.split("<", 1)[0]:
            back = "return ::core::ops::ControlFlow::Continue(());"
        else:
            given = [b["name"] for b in inj.get("bindings", []) if b.get("value") == "$value"]
            if not given:
                raise ValueError(f"hook helper {helper} returns {ret} but gets no $value")
            back = f"return {given[0]};"
        crate_path = "crate" if target.startswith("horizon_client_render::") else "::horizon_client_render"
        check = f'\n    if !{crate_path}::mod_list::native_gate("{mod_id}") {{\n        {back}\n    }}'
        open(path, "w").write(code[:brace + 1] + check + code[brace + 1:])


def copy_source(source, to, revision):
    """This checkout without build output and links, as horizon-mixins wants it."""
    shutil.rmtree(to, ignore_errors=True)
    for root, dirs, files in os.walk(source):
        rel = os.path.relpath(root, source)
        rel = "" if rel == "." else rel
        dirs[:] = [d for d in dirs
                   if os.path.join(rel, d) not in SKIP_TOP
                   and not os.path.islink(os.path.join(root, d))]
        os.makedirs(os.path.join(to, rel), exist_ok=True)
        for f in files:
            p = os.path.join(root, f)
            if not os.path.islink(p):
                shutil.copy2(p, os.path.join(to, rel, f))
    open(os.path.join(to, ".horizon-revision"), "w").write(revision)


def sync(new, stage):
    """`stage` made to hold `new`'s files, writing only what changed (Cargo goes by file times)."""
    keep = set()
    for root, dirs, files in os.walk(new):
        rel = os.path.relpath(root, new)
        for f in files:
            r = os.path.normpath(os.path.join(rel, f))
            keep.add(r)
            src, dst = os.path.join(new, r), os.path.join(stage, r)
            a = open(src, "rb").read()
            if not os.path.isfile(dst) or open(dst, "rb").read() != a:
                os.makedirs(os.path.dirname(dst), exist_ok=True)
                open(dst, "wb").write(a)
    for root, dirs, files in os.walk(stage):
        rel = os.path.relpath(root, stage)
        if rel.split(os.sep)[0] == "target":
            dirs[:] = []
            continue
        for f in files:
            r = os.path.normpath(os.path.join(rel, f))
            if r not in keep:
                os.remove(os.path.join(stage, r))


def tool(work):
    exe = os.path.join(work, "tools", MIXINS_REV[:12], "bin", "horizon-mixins")
    if not os.path.isfile(exe):
        say("Native mods: building horizon-mixins (once)…")
        where = (["--path", os.path.join(VENDORED, "crates", "horizon-mixins-cli")]
                 if os.path.isdir(VENDORED) else ["--git", MIXINS_GIT, "--rev", MIXINS_REV, "horizon-mixins-cli"])
        subprocess.run(["cargo", "install", "--locked", *where,
                        "--root", os.path.dirname(os.path.dirname(exe))],
                       check=True, stdout=sys.stderr)
    return exe


def apply(exe, source, mods, out):
    shutil.rmtree(out, ignore_errors=True)
    r = subprocess.run([exe, "apply", "--workspace", source, "--mods", mods, "--out", out],
                       capture_output=True, text=True)
    if r.returncode != 0:
        try:
            return json.loads(r.stdout or r.stderr).get("message", "didn't apply")
        except ValueError:
            return (r.stderr or r.stdout).strip().splitlines()[-1:] or ["didn't apply"]
    return None


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--source", required=True)
    p.add_argument("--work", required=True)
    p.add_argument("--device")
    p.add_argument("--bundle")
    p.add_argument("--queue", help="the queue as a file (the phone sent it), instead of reading the phone")
    p.add_argument("--extra", help="more queued mods (a phone's, sent to the mod compiler): added to --queue, "
                   "replacing a mod of the same id")
    args = p.parse_args()
    source = os.path.abspath(args.source)
    work = os.path.abspath(args.work)
    os.makedirs(work, exist_ok=True)
    revision = open(os.path.join(source, "ios", "horizon-revision.txt")).read().strip()
    keep = os.path.join(work, "queue.json")
    if args.queue:
        queue = json.load(open(args.queue))
        if args.extra:
            # Only registry downloads: a `path` (this repo's own mods) never comes from outside.
            extra = [e for e in json.load(open(args.extra)) if "path" not in e and "url" in e]
            ids = {e["id"] for e in extra}
            queue = [e for e in queue if e["id"] not in ids] + extra
        with open(keep, "w") as f:
            json.dump(queue, f)
        args.device = None
    queue = pull_queue(args, keep)
    if not queue:
        say("Native mods: none queued.")
        print(f"HORIZON_SOURCE={source}")
        print("HORIZON_NATIVE_MODS=")
        print("HORIZON_NATIVE_CREDITS=[]")
        return
    api = hooks_api(source)
    cache = os.path.join(work, "downloads")
    os.makedirs(cache, exist_ok=True)
    clean = os.path.join(work, "source")
    copy_source(source, clean, revision)
    exe = tool(work)
    # Each mod on its own first, so one that doesn't fit leaves the others in.
    ok = []
    for entry in queue:
        try:
            data = fetch(entry, cache)
            single = os.path.join(work, "single")
            shutil.rmtree(single, ignore_errors=True)
            unpack(entry, data, single, revision, api)
            problem = apply(exe, clean, single, os.path.join(work, "try"))
            if problem:
                raise ValueError(problem)
            ok.append((entry, data))
            say(f"Native mods: {entry['name']} {entry['version']} applies.")
        except Exception as e:  # noqa: BLE001 - one mod's problem never stops the build
            say(f"Native mods: {entry.get('name', entry['id'])} left out: {e}")
    shutil.rmtree(os.path.join(work, "try"), ignore_errors=True)
    if not ok:
        print(f"HORIZON_SOURCE={source}")
        print("HORIZON_NATIVE_MODS=")
        print("HORIZON_NATIVE_CREDITS=[]")
        return
    mods = os.path.join(work, "mods")
    shutil.rmtree(mods, ignore_errors=True)
    for entry, data in ok:
        unpack(entry, data, mods, revision, api)
    fresh = os.path.join(work, "stage.new")
    problem = apply(exe, clean, mods, fresh)
    if problem:
        say(f"Native mods: together they don't apply ({problem}); building without them.")
        print(f"HORIZON_SOURCE={source}")
        print("HORIZON_NATIVE_MODS=")
        print("HORIZON_NATIVE_CREDITS=[]")
        return
    stage = os.path.join(work, "stage")
    sync(fresh, stage)
    shutil.rmtree(fresh, ignore_errors=True)
    built = ",".join(f"{e['id']}@{e['version']}" for e, _ in ok)
    credits = mod_credits([e for e, _ in ok])
    say(f"Native mods built in: {built}")
    print(f"HORIZON_SOURCE={stage}")
    print(f"HORIZON_NATIVE_MODS={built}")
    print(f"HORIZON_NATIVE_CREDITS={json.dumps(credits, separators=(',', ':'))}")


def mod_credits(entries):
    """Who made each built-in mod and what it does, from the registry's index (name, authors,
    license, source, summary, description), and
    whether Horizon's patches changed it: the app's About tab and CREDITS.md list them."""
    try:
        with urllib.request.urlopen(INDEX_URL, timeout=30) as r:
            projects = {p["id"]: p for p in json.load(r)["projects"]}
    except Exception:  # noqa: BLE001 - credits fall back to the kept copy
        projects = {}
    # The registry's entries as they were when it was online (it has since gone): a mod it no
    # longer lists, or all of them while it's down, still gets its authors, license and text.
    kept = os.path.join(os.path.dirname(os.path.abspath(__file__)), "mod-registry.json")
    if os.path.isfile(kept):
        for mod_id, p in json.load(open(kept)).items():
            projects.setdefault(mod_id, p)
    here = os.path.join(os.path.dirname(os.path.abspath(__file__)), "mod-patches")
    out = []
    for e in entries:
        p = projects.get(e["id"], {})
        out.append({
            "id": e["id"],
            "name": p.get("name", e.get("name", e["id"])),
            "version": e["version"],
            "authors": p.get("authors", []),
            "license": p.get("license", "see its source"),
            "source": p.get("source", ""),
            # The launcher shows these on the mod's row and page.
            "summary": p.get("summary", ""),
            "description": p.get("description", ""),
            "modified": os.path.isdir(os.path.join(here, f"{e['id']}-{e['version']}")),
        })
    return out


if __name__ == "__main__":
    main()
