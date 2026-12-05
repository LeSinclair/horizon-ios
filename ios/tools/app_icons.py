#!/usr/bin/env python3
"""The launcher's alternate home screen icons (About › App icon): Horizon's mark (two bars over a
horizon line) in other colours, as Assets.xcassets/AppIcon-<Name>.appiconset (1024 px, opaque).
The same table is `APP_ICONS` in crates/horizon-client/src/launcher.rs (the picker draws them).
Run after changing a colour: python3 ios/tools/app_icons.py"""
import json
import os

from PIL import Image, ImageDraw

# name: background, upper bars, lower bars (the reflection), the horizon line
ICONS = {
    "Light": ("#FAF9F5", "#262624", "#A9A69C", "#9A86FF"),
    "Terracotta": ("#262624", "#FAF9F5", "#6E6B63", "#D97757"),
    "Sunset": ("#2B1A2E", "#FFD9AE", "#7A4E6B", "#FF7A59"),
    "Grass": ("#3E6B2A", "#EAF6DC", "#6B4A2E", "#9BDB57"),
    "Ocean": ("#0E2233", "#E6F4FF", "#4A6B85", "#3FC1E8"),
    "Blossom": ("#2A1625", "#FFE6F2", "#7D5470", "#FF7EB6"),
    "Mono": ("#000000", "#FFFFFF", "#5A5A5A", "#BDBDBD"),
}

here = os.path.dirname(os.path.abspath(__file__))
assets = os.path.join(here, "..", "Assets.xcassets")
for name, (bg, top, bottom, line) in ICONS.items():
    im = Image.new("RGB", (1024, 1024), bg)
    d = ImageDraw.Draw(im)
    for x in (256, 640):
        d.rectangle([x, 192, x + 127, 447], fill=top)
        d.rectangle([x, 512, x + 127, 767], fill=bottom)
    d.rectangle([0, 448, 1023, 511], fill=line)
    folder = os.path.join(assets, f"AppIcon-{name}.appiconset")
    os.makedirs(folder, exist_ok=True)
    im.save(os.path.join(folder, "AppIcon-1024.png"), optimize=True)
    with open(os.path.join(folder, "Contents.json"), "w") as f:
        json.dump({"images": [{"filename": "AppIcon-1024.png", "idiom": "universal", "platform": "ios", "size": "1024x1024"}],
                   "info": {"author": "xcode", "version": 1}}, f, indent=2)
        f.write("\n")
print("made", len(ICONS), "icons")
