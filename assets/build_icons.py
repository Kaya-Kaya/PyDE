"""Rebuild the committed font with Python and fonttools; not run by Cargo."""
import hashlib
import io
import re
import urllib.request
import zipfile
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont

# Representative full-size glyph widths in the pinned Nerd Fonts release:
# fa-gear (height), cod-info, md-language_python and dev-zsh. Keep each
# pack's internal proportions, including small marks such as carets.
PACK_SIZE = {'fa': 1890, 'cod': 1788, 'md': 1704, 'dev': 1638}
OPTICAL_SCALE = {
    'fa-terminal': 0.85,  # Wide prompt beside the narrower file-search icon.
}


def normalize(font, glyphs):
    em = font['head'].unitsPerEm
    metrics = font['hhea']
    center_y = (metrics.ascent + metrics.descent) / 2
    outlines = font['glyf']
    for name in glyphs:
        glyph = outlines[name]
        if glyph.isComposite():
            raise ValueError(f'Check composite icon before scaling: {name}')
        scale = em * 0.875 / PACK_SIZE[name.split('-', 1)[0]]
        scale *= OPTICAL_SCALE.get(name, 1.)
        # Keep unusually wide or tall symbols inside the shared em square.
        scale = min(scale, em / max(glyph.xMax - glyph.xMin, glyph.yMax - glyph.yMin))
        glyph.coordinates.translate((-(glyph.xMin + glyph.xMax) / 2,
                                     -(glyph.yMin + glyph.yMax) / 2))
        glyph.coordinates.scale((scale, scale))
        glyph.coordinates.translate((em / 2, center_y))
        glyph.coordinates.toInt()
        glyph.recalcBounds(outlines)
        font['hmtx'][name] = (em, glyph.xMin)


assets = Path(__file__).resolve().parent
source = (assets.parent / 'src/icons.rs').read_text()
points = {int(hexcode, 16) for hexcode in re.findall(r'\\u\{([a-f0-9]+)\}', source)}
url = 'https://github.com/ryanoasis/nerd-fonts/releases/download/v3.5.1/NerdFontsSymbolsOnly.zip'
with urllib.request.urlopen(url, timeout=30) as response:
    archive = response.read()
if hashlib.sha256(archive).hexdigest() != 'fdca3682534f6f65e1ccb2345b0362ccf67d9b8eca7c8025330946e93e2473bc':
    raise ValueError('Unexpected Nerd Fonts release checksum')
with zipfile.ZipFile(io.BytesIO(archive)) as package:
    font = TTFont(io.BytesIO(package.read('SymbolsNerdFont-Regular.ttf')), recalcTimestamp=False)
    license_text = package.read('LICENSE').decode()
for point in sorted(points):
    glyph = font.getBestCmap()[point]
    if not glyph.startswith(('fa-', 'cod-')) and glyph not in ('md-language_python', 'md-file_tree', 'md-folder_search_outline', 'md-tab', 'md-keyboard_tab', 'md-backspace', 'md-format_letter_matches', 'dev-jupyter', 'dev-zsh', 'dev-terminal'):
        raise ValueError(f'Check licensing before adding {glyph}')
    print(hex(point), glyph)
options = subset.Options()
options.hinting = False  # Original grid-fitting instructions use the old coordinates.
options.drop_tables.append('PfEd')
options.name_IDs = ['*']
options.glyph_names = True
subsetter = subset.Subsetter(options=options)
# GPUI on macOS requires an 'm' for font metrics, even for icon-only fonts.
for table in font['cmap'].tables:
    if table.isUnicode() and 0xf111 in table.cmap:
        table.cmap.setdefault(ord('m'), table.cmap[0xf111])
subsetter.populate(unicodes=points | {ord('m')})
subsetter.subset(font)
normalize(font, {font.getBestCmap()[point] for point in points})
names = font['name']
for record in list(names.names):
    if record.nameID in (1, 3, 4, 6, 16):
        names.setName('PydeIcons' if record.nameID == 6 else 'Pyde Icons', record.nameID,
                      record.platformID, record.platEncID, record.langID)
with urllib.request.urlopen('https://www.apache.org/licenses/LICENSE-2.0.txt', timeout=30) as response:
    apache = response.read()
if hashlib.sha256(apache).hexdigest() != 'cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30':
    raise ValueError('Unexpected Apache 2.0 license checksum')
license_text += '\nMaterial Design Icons by Pictogrammers (md-language_python, md-file_tree, md-folder_search_outline, md-tab, md-keyboard_tab, md-backspace, md-format_letter_matches):\n' + apache.decode()
license_text += '\nDevicon (dev-jupyter, dev-zsh, dev-terminal):\n' + (assets / 'devicon-LICENSE.txt').read_text()
names.setName(license_text, 13, 3, 1, 1033)
names.setName('Font Awesome Free by Fonticons, Inc. (https://fontawesome.com/), '
              'Codicons by Microsoft (https://github.com/microsoft/vscode-codicons), '
              'CC BY 4.0 https://creativecommons.org/licenses/by/4.0/; '
              'rescaled and centered subset of Symbols Nerd Font v3.5.1 for Pyde.', 10, 3, 1, 1033)
font.save(assets / 'pyde-icons.ttf')
