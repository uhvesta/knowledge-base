# Seti's glyphs (VS Code's theme-seti, MIT) as SVGs, and a Rust table from
# file names to them, for rb's editor. Needs fontTools.
#
#   python3 scripts/vscode-icons.py seti.woff vs-seti-icon-theme.json \
#     crates/kb-app/icons/seti crates/rb-app/src/ui/seti.rs
#
# then list the new SVGs in crates/kb-app/src/vscode_icons.rs.
import json, sys, os
from fontTools.ttLib import TTFont
from fontTools.pens.svgPathPen import SVGPathPen
from fontTools.pens.boundsPen import BoundsPen

woff, theme, out_icons, out_rs = sys.argv[1:5]
font = TTFont(woff)
cmap = font.getBestCmap()
gs = font.getGlyphSet()
upm = font['head'].unitsPerEm
d = json.load(open(theme))
defs = d['iconDefinitions']

languages = {
    'rust': ['rs'], 'markdown': ['md', 'markdown'], 'python': ['py', 'pyi'],
    'javascript': ['js', 'mjs', 'cjs'], 'javascriptreact': ['jsx'],
    'typescript': ['ts', 'mts', 'cts'], 'typescriptreact': ['tsx'],
    'json': ['json'], 'jsonc': ['jsonc'], 'jsonl': ['jsonl'], 'c': ['c', 'h'],
    'cpp': ['cpp', 'cc', 'cxx', 'hpp', 'hh', 'hxx'], 'csharp': ['cs'], 'css': ['css'],
    'go': ['go'], 'java': ['java'], 'html': ['html', 'htm'], 'shellscript': ['sh', 'bash', 'zsh'],
    'yaml': ['yaml', 'yml'], 'xml': ['xml'], 'sql': ['sql'], 'swift': ['swift'], 'ruby': ['rb'],
    'php': ['php'], 'lua': ['lua'], 'kotlin': ['kt', 'kts'], 'scss': ['scss'], 'sass': ['sass'],
    'less': ['less'], 'dart': ['dart'], 'vue': ['vue'], 'terraform': ['tf'], 'r': ['r'],
    'perl': ['pl'], 'powershell': ['ps1'], 'bat': ['bat', 'cmd'], 'haskell': ['hs'],
    'elixir': ['ex', 'exs'], 'clojure': ['clj'], 'fsharp': ['fs'], 'julia': ['jl'],
    'objective-c': ['m'], 'ocaml': ['ml'], 'properties': ['properties', 'ini', 'cfg'],
    'tex': ['tex'], 'makefile': ['mk'], 'dockerfile': ['dockerfile'], 'dotenv': ['env'],
}
names = {'dockerfile': 'dockerfile', 'makefile': 'makefile', '.gitignore': 'ignore', '.env': 'dotenv'}

ext = {}
for lang, exts in languages.items():
    if lang in d['languageIds']:
        for e in exts:
            ext.setdefault(e, d['languageIds'][lang])
for e, icon in d['fileExtensions'].items():
    ext[e.lower()] = icon
files = {k.lower(): v for k, v in d['fileNames'].items()}
for n, lang in names.items():
    if lang in d['languageIds']:
        files.setdefault(n, d['languageIds'][lang])
used = sorted(set(ext.values()) | set(files.values()) | {d['file']})

os.makedirs(out_icons, exist_ok=True)
glyphs = {}
for icon in used:
    ch = defs[icon]['fontCharacter']
    code = int(ch.replace('\\', ''), 16)
    name = cmap.get(code)
    if not name:
        continue
    pen = SVGPathPen(gs, ntos=lambda v: str(round(v)))
    gs[name].draw(pen)
    bp = BoundsPen(gs)
    gs[name].draw(bp)
    if not bp.bounds:
        continue
    key = name if name.startswith('seti') else f"u{code:04x}"
    if key not in glyphs:
        # Upside down, as fonts count up: flip, and keep the em square
        # around the glyph's own middle so a size draws it at font size.
        x0, y0, x1, y1 = bp.bounds
        cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
        svg = (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{cx - upm/2:.0f} {-cy - upm/2:.0f} {upm} {upm}">'
               f'<path transform="scale(1,-1)" fill="currentColor" d="{pen.getCommands()}"/></svg>\n')
        open(os.path.join(out_icons, f"{key}.svg"), 'w').write(svg)
        glyphs[key] = True
    defs[icon]['key'] = key

def color(icon):
    return int(defs[icon].get('fontColor', '#d4d7d6').lstrip('#'), 16)

rows = lambda table: "\n".join(
    f'    ("{k}", "{defs[v]["key"]}", 0x{color(v):06X}),' for k, v in sorted(table.items()) if 'key' in defs[v])
rs = f"""// Generated from VS Code's Seti file icons (extensions/theme-seti, MIT):
// which glyph and colour each file name or extension gets.

pub const DEFAULT: (&str, u32) = ("{defs[d['file']]['key']}", 0x{color(d['file']):06X});

pub const NAMES: &[(&str, &str, u32)] = &[
{rows(files)}
];

pub const EXTENSIONS: &[(&str, &str, u32)] = &[
{rows(ext)}
];

#[cfg(test)]
pub const GLYPHS: &[&str] = &[
{chr(10).join(f'    "{g}",' for g in sorted(glyphs))}
];
"""
open(out_rs, 'w').write(rs)
print(len(glyphs), "glyphs", len(ext), "extensions", len(files), "names")
