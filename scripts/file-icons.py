#!/usr/bin/env python3
"""Packs the icons of the files for talo-app, from two published icon themes, both MIT:

    file-icons.py <@pierre/vscode-icons> <material-icon-theme>

Each argument is the folder `package` of the extracted npm package. Pierre's icons go first; Material's
are for every other language and tool. Writes in crates/talo-app/assets/file-icons:

    icons.txt   an icon per line: its name, a tab, its SVG
    names.txt   a kind of file per line: `name` or `end`, that, its icon on dark and on light
"""

import json
import re
import shutil
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent / "crates/talo-app/assets/file-icons"

# Icons that Pierre has only in gray, in colours of its own palette: on dark, on light.
GRAYS = ("#adadb1", "#6C6C71")
TINTS = {
    "lang-markdown": ("#5ecc71", "#199f43"),
    "server-duo": ("#d568ea", "#a631be"),
    "image-duo": ("#ff678d", "#d32a61"),
}


def tint(stem, text):
    for gray, colour in zip(GRAYS, TINTS.get(stem.removesuffix("-light"), ())):
        text = text.replace(gray, colour)
    return text


def main():
    pierre, material = map(Path, sys.argv[1:3])
    themes = [
        ("material", material, material / "dist/material-icons.json"),
        # The last one wins.
        ("pierre", pierre, pierre / "icons/theme-complete.json"),
    ]
    icons, kinds = {}, {}
    for title, package, path in themes:
        theme = json.loads(path.read_text())

        def icon(name):
            svg = (path.parent / theme["iconDefinitions"][name]["iconPath"]).resolve()
            svg.relative_to(package.resolve())
            text = re.sub(r"<!--.*?-->|<\?.*?\?>", "", svg.read_text(), flags=re.S)
            icons[f"{title}-{svg.stem}"] = " ".join(tint(svg.stem, text).split())
            return f"{title}-{svg.stem}"

        light = theme.get("light", {})
        kinds[("end", "")] = (icon(theme["file"]), icon(light.get("file", theme["file"])))
        for kind, field in [("name", "fileNames"), ("end", "fileExtensions")]:
            for name, dark in theme[field].items():
                if name.lower().startswith("readme"):
                    continue  # It goes by its end, as any other document.
                on_light = light.get(field, {}).get(name, dark)
                kinds[(kind, name.lower())] = (icon(dark), icon(on_light))
        for license in package.glob("LICENSE*"):
            shutil.copyfile(license, HERE / f"LICENSE-{title}")
    used = {name for pair in kinds.values() for name in pair}
    lines = [f"{name}\t{icons[name]}\n" for name in sorted(used)]
    (HERE / "icons.txt").write_text("".join(lines))
    lines = ["\t".join([*key, *kinds[key]]) + "\n" for key in sorted(kinds)]
    (HERE / "names.txt").write_text("".join(lines))
    print(len(used), "icons,", len(kinds), "kinds of file")


main()
