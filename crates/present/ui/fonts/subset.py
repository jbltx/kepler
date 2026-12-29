"""Makes the font of the screens: Ubuntu Light with only the characters below, for a smaller web page.

    python3 subset.py <Ubuntu-Light.ttf> <out.ttf>

Needs fontTools 4.61. The input is `fonts/Ubuntu-Light.ttf` of the crate `epaint_default_fonts`
0.38.1. The outlines and the advances stay. The hinting and the tables of OpenType layout go,
kerning included: ab_glyph uses none of them.

The Ubuntu Font Licence wants a modified font renamed, with "derivative" and a new name appended.
"""

import sys

from fontTools import subset
from fontTools.ttLib import TTFont

# Printable ASCII, a no-break space, and the punctuation that typed English text uses. The test
# `the_font_has_typed_english` in `src/paint.rs` has the same list.
CHARACTERS = [chr(c) for c in range(0x20, 0x7F)] + list("\u00a0\u00b0\u00b7\u00d7\u2013\u2014\u2018\u2019\u201c\u201d\u2022\u2026")
NAME = "Ubuntu Light derivative Kepler"


def main(source: str, out: str) -> None:
    font = TTFont(source)
    options = subset.Options()
    options.hinting = False
    options.layout_features = []
    options.drop_tables += ["GDEF", "GPOS", "GSUB"]
    options.name_IDs = [0, 1, 2, 3, 4, 5, 6, 13, 14]
    options.notdef_outline = True
    subsetter = subset.Subsetter(options)
    subsetter.populate(text="".join(CHARACTERS))
    subsetter.subset(font)
    names = font["name"]
    for record in names.names:
        if record.nameID in (1, 4):
            names.setName(NAME, record.nameID, record.platformID, record.platEncID, record.langID)
        elif record.nameID == 3:
            names.setName(f"{NAME} 0.83", 3, record.platformID, record.platEncID, record.langID)
        elif record.nameID == 6:
            names.setName("UbuntuLight-DerivativeKepler", 6, record.platformID, record.platEncID, record.langID)
    font.save(out)


if __name__ == "__main__":
    main(*sys.argv[1:])
