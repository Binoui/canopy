"""Cut one weight out of the variable Inter. The desktop's text system cannot vary it.

uvx --from fonttools python static-weights.py InterVariable.ttf 550 Medium Inter-Medium.ttf
uvx --from fonttools python static-weights.py InterVariable.ttf 650 SemiBold Inter-SemiBold.ttf
"""
import sys
from fontTools.ttLib import TTFont
from fontTools.varLib.instancer import instantiateVariableFont

source, weight, style, out = sys.argv[1], int(sys.argv[2]), sys.argv[3], sys.argv[4]
font = instantiateVariableFont(TTFont(source), {"wght": weight, "opsz": 14})
names = font["name"]
family = names.getDebugName(16) or names.getDebugName(1)
for record in list(names.names):
    if record.nameID not in (0, 1, 2, 3, 4, 5, 6, 13, 14):
        names.removeNames(nameID=record.nameID)
for number, text in {
    1: f"{family} {style}", 2: "Regular", 3: f"{family}-{style}", 4: f"{family} {style}",
    6: f"{family.replace(' ', '')}-{style}", 16: family, 17: style,
}.items():
    names.setName(text, number, 3, 1, 0x409)
font["OS/2"].usWeightClass = weight
for table in ("STAT", "avar", "HVAR", "MVAR"):
    if table in font:
        del font[table]
font.save(out)
print(out, family, weight)
