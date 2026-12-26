"""The icon lint refuses two masters that draw the same picture under different names (#35680)."""
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

TOOLS = Path(__file__).resolve().parents[2] / 'crates/look/icons/design/tools'
PALETTE = '[roles.ink]\nlight = "#34465b"\ndark = "#dbe4ee"\n[roles.a2]\nlight = "#328bd3"\ndark = "#3287d1"\n'
CUBE = ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">\n<title>{title}</title>\n'
        '<path d="M8 18L32 32L32 59L8 45Z" fill="{fill}"/>\n'
        '<path {outline}/>\n</svg>\n')
OUTLINE = 'd="M8 18L32 5L56 18L56 45L32 59L8 45Z" fill="none" stroke="#34465b" stroke-width="2.55" stroke-linejoin="round" stroke-linecap="round"'
REORDERED = 'stroke-linecap="round" stroke-linejoin="round" stroke-width="2.55" stroke="#34465b" fill="none" d="M8 18L32 5L56 18L56 45L32 59L8 45Z" id="outline"'
# Two masks, each keeping one half of the face; {first} and {second} name them, {left} and
# {right} say which one each painted face is drawn through.
MASKED = ('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">\n<title>{title}</title>\n<defs>\n'
          '<mask id="{first}"><path d="M0 0L32 0L32 64L0 64Z" fill="white"/></mask>\n'
          '<mask id="{second}"><path d="M32 0L64 0L64 64L32 64Z" fill="white"/></mask>\n</defs>\n'
          '<path d="M8 18L56 18L56 45L8 45Z" fill="#328bd3" mask="url(#{left})"/>\n'
          '<path d="M8 18L56 18L56 45L8 45Z" fill="#34465b" mask="url(#{right})"/>\n</svg>\n')
OK = 'icons: 2 masters, palette, naming and element rules ok'


def lint(masters):
    """Run the lint on a design folder holding only `masters` ({name: svg}); its exit code and output.

    The folder sits where the lint looks for it in a checkout, with its own colour palette in the
    place of the repository's, so the lint judges only these masters."""
    with tempfile.TemporaryDirectory() as temporary:
        root = Path(temporary)
        design = root / 'crates/look/icons/design'
        (design / 'tools').mkdir(parents=True)
        for script in TOOLS.glob('*.py'):
            shutil.copy2(script, design / 'tools')
        (root / 'crates/color/inputs').mkdir(parents=True)
        (root / 'crates/color/inputs/palette.toml').write_text(PALETTE, encoding='utf-8')
        (design / 'aliases.toml').write_text('[alias]\n', encoding='utf-8')
        (design / 'svg/model').mkdir(parents=True)
        for name, svg in masters.items():
            (design / 'svg/model' / (name + '.svg')).write_text(svg, encoding='utf-8')
        run = subprocess.run([sys.executable, '-B', str(design / 'tools/lint_icons.py'), str(design)],
                             capture_output=True, text=True, check=False)
        return run.returncode, (run.stdout + run.stderr).strip()


class SameDrawingTest(unittest.TestCase):
    def test_a_copy_under_another_name_is_refused_and_names_both_masters(self):
        result = lint({
            'box': CUBE.format(title='Box', fill='#328bd3', outline=OUTLINE),
            'view_iso': CUBE.format(title='Isometric View', fill='#328bd3', outline=REORDERED),
        })
        self.assertEqual(result, (1, 'svg/model/view_iso.svg: draws the same picture as svg/model/box.svg; use an alias in aliases.toml'))

    def test_the_same_shape_in_another_colour_is_its_own_picture(self):
        result = lint({
            'box': CUBE.format(title='Box', fill='#328bd3', outline=OUTLINE),
            'view_front': CUBE.format(title='Front View', fill='#34465b', outline=OUTLINE),
        })
        self.assertEqual(result, (0, OK))

    def test_a_copy_with_its_masks_renamed_is_refused(self):
        result = lint({
            'halves': MASKED.format(title='Halves', first='l', second='r', left='l', right='r'),
            'split': MASKED.format(title='Split', first='west', second='east', left='west', right='east'),
        })
        self.assertEqual(result, (1, 'svg/model/split.svg: draws the same picture as svg/model/halves.svg; use an alias in aliases.toml'))

    def test_masks_that_trade_names_draw_another_picture(self):
        # The same elements and attribute values, but each face now goes through the other mask:
        # the colours trade sides.
        result = lint({
            'halves': MASKED.format(title='Halves', first='l', second='r', left='l', right='r'),
            'swapped': MASKED.format(title='Swapped', first='r', second='l', left='l', right='r'),
        })
        self.assertEqual(result, (0, OK))


if __name__ == '__main__':
    unittest.main()
