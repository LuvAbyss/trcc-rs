"""Generate crates/trcc-led/src/gen.rs from the decompiled TRCC sources.

    python -I tools/gen_led.py <decomp-root> crates/trcc-led/src/gen.rs

<decomp-root> holds TRCC.LED/FormLED.cs and TRCC.DCUserControl/UCScreenLED.cs. Everything that is
pure data (LED index fields per style, default on-states, preview rectangles, zone maps from
`LedValToScreenLed`, wire order from `SendHidVal`) is extracted; the 7-segment functions of
UCScreenLED are translated statement by statement. The script fails loudly on any line it does not
understand, so a silent mis-parse cannot reach the tables.
"""
import re
import sys

root, out_path = sys.argv[1], sys.argv[2]
U = open(root + '/TRCC.DCUserControl/UCScreenLED.cs', encoding='utf-8').read().split('\n')
F = open(root + '/TRCC.LED/FormLED.cs', encoding='utf-8').read().split('\n')


def find(lines, sig):
    hits = [i for i, l in enumerate(lines) if sig in l]
    assert len(hits) == 1, (sig, hits)
    return hits[0]


def block(lines, start):
    """Lines of the brace block that starts at or after `start` (exclusive of the braces' line)."""
    i = start
    while '{' not in lines[i]:
        i += 1
    depth, out = 0, []
    for j in range(i, len(lines)):
        depth += lines[j].count('{') - lines[j].count('}')
        out.append((j, lines[j]))
        if depth == 0:
            return out
    raise AssertionError('unterminated block')


# ---------------------------------------------------------------- UCScreenLED index fields
defaults = {}
for l in U[99:470]:
    m = re.match(r'\s*public int (\w+) = (\d+);', l)
    if m:
        defaults[m.group(1)] = int(m.group(2))
FIELDS = list(defaults)

RESET = {1: 'ReSetUCScreenLED1', 2: 'ReSetUCScreenLED2', 3: 'ReSetUCScreenLED3', 4: 'ReSetUCScreenLED4',
         5: 'ReSetUCScreenLED5', 6: 'ReSetUCScreenLED6', 7: 'ReSetUCScreenLED7', 8: 'ReSetUCScreenLED8',
         9: 'ReSetUCScreenLED9', 10: 'ReSetUCScreenLED10', 11: 'ReSetUCScreenLEDLF15', 12: 'ReSetUCScreenLEDLF13'}
SUFFIX = {s: str(s) for s in range(1, 11)} | {11: 'LF15', 12: 'LF13'}


def ids_for(style):
    vals = dict(defaults)
    for _, l in block(U, find(U, 'public void %s()' % RESET[style])):
        m = re.match(r'\s*(\w+) = (\d+);', l)
        if m and m.group(1) in vals:
            vals[m.group(1)] = int(m.group(2))
    return vals


def array_init(name):
    """Flattened literal initializer of `name = new T[..] { ... };` in UCScreenLED."""
    i = [k for k, l in enumerate(U) if re.search(r'\b%s = new' % name, l)]
    assert len(i) == 1, name
    text = []
    for _, l in block(U, i[0]):
        text.append(l)
    body = ' '.join(text)
    body = body[body.index('{') + 1: body.rindex('}')]
    return re.findall(r'true|false|-?\d+', body)


styles = {}
for s in range(1, 13):
    on = [v == 'true' for v in array_init('isOn' + SUFFIX[s])]
    pos = [int(v) for v in array_init('ledPosition' + SUFFIX[s])]
    assert len(pos) % 4 == 0
    styles[s] = dict(ids=ids_for(s), on=on, pos=[pos[k:k + 4] for k in range(0, len(pos), 4)])

# ---------------------------------------------------------------- RGBTable (verify the hue formula)
rgb = []
i0 = find(F, 'private readonly byte[,] RGBTable')
for _, l in block(F, i0):
    m = re.match(r'\s*\{ (\d+), (\d+), (\d+) \},?', l)
    if m:
        rgb.append(tuple(int(x) for x in m.groups()))
assert len(rgb) == 768


def hue(i):
    s, f = divmod(i, 128)
    f *= 2
    return [(255, f, 0), (255 - f, 255, 0), (0, 255, f), (0, 255 - f, 255), (f, 0, 255), (255, 0, 255 - f)][s]


rgb_formula = all(hue(i) == rgb[i] for i in range(768))

# ---------------------------------------------------------------- LedValToScreenLed
lv = block(F, find(F, 'private void LedValToScreenLed()'))
style = None
chan = None
mode = None
zone_map = {}   # style -> {led: (buf, zone)}
chans = {}      # style -> {chan: {mode: {led: src}}}
COLOR = re.compile(r'ucScreenLED1\.ledColor\[ucScreenLED1\.(\w+), (\d)\] = \(byte\)\(\(float\)(.+) \* num\d*\);$')
for j, l in lv[1:-1]:
    s = l.strip()
    m = re.match(r'(else )?if \(nowLedStyle == (\d+)\)$', s)
    if m:
        style, chan, mode = int(m.group(2)), None, None
        continue
    if s == 'else' and l.startswith('\t\telse'):
        style, chan, mode = 1, None, None
        continue
    m = re.match(r'switch \(myLedMode(\d)\)$', s)
    if m:
        chan = int(m.group(1))
        continue
    m = re.match(r'case (\d):$', s)
    if m:
        mode = int(m.group(1))
        continue
    m = COLOR.match(s)
    if m:
        name, c, expr = m.group(1), int(m.group(2)), m.group(3)
        led = styles[style]['ids'][name]
        if chan is None:
            mm = re.match(r'\(int\)(ledVal\w*)\[(\d+), %d\]$' % c, expr)
            assert mm, (j, s)
            src = (mm.group(1), int(mm.group(2)))
            d = zone_map.setdefault(style, {})
        else:
            comp = 'RGB'[c]
            if expr == 'rgb%s1_%d' % (comp, chan):
                src = ('rgb',)
            elif expr == '(rgb%s1_%d * ledHuxi)' % (comp, chan):
                src = ('huxi',)
            else:
                mm = re.match(r'\(int\)(ledQicai|ledWendu|ledFuzai)\[%d\]$' % c, expr)
                if mm:
                    src = (mm.group(1),)
                else:
                    mm = re.match(r'\(int\)(ledValCaihong7?)\[(\d+), %d\]$' % c, expr)
                    assert mm, (j, s)
                    src = ('caihong', int(mm.group(2)))
            d = chans.setdefault(style, {}).setdefault(chan, {}).setdefault(mode, {})
        assert d.get(led, src) == src, (j, s)
        d[led] = src
        continue
    if re.match(r'(float )?num\d* (/)?= ', s) or s in ('{', '}', 'break;') or s.startswith('for (int i') \
            or 'ucScreenLED1.isOn[0] = myOnOff != 0' in s or re.match(r'ucScreenLED1\.ledColor\[(i|0), \d\]', s):
        continue
    raise AssertionError('LedValToScreenLed: unhandled line %d: %s' % (j + 1, s))

MODE_SRC = {1: 'rgb', 2: 'huxi', 3: 'ledQicai', 4: 'caihong', 5: 'ledWendu', 6: 'ledFuzai'}
chan_leds = {}  # style -> [[(led, caihong zone)] per channel]
for st, cs in chans.items():
    out = []
    for c in sorted(cs):
        modes = cs[c]
        assert sorted(modes) == [1, 2, 3, 4, 5, 6], (st, c, sorted(modes))
        leds = sorted(modes[1])
        for md, d in modes.items():
            assert sorted(d) == leds, (st, c, md)
            assert all(v[0] == MODE_SRC[md] for v in d.values()), (st, c, md)
        out.append([(led, modes[4][led][1]) for led in leds])
    chan_leds[st] = out

MAIN = {1: 'ledVal', 3: 'ledVal', 4: 'ledVal4', 5: 'ledVal5', 6: 'ledVal6', 8: 'ledVal8', 9: 'ledVal9',
        10: 'ledVal10', 11: 'ledValLF15', 12: 'ledValLF13'}
for st, d in zone_map.items():
    assert all(v[0] == MAIN[st] for v in d.values()), st
# style 8: every LED shows zone 0 (`for` loop); style 12: one preview LED = zone 0
zone_map[8] = {i: ('ledVal8', 0) for i in range(len(styles[8]['on']))}
zone_map[12] = {0: ('ledValLF13', 0)}

# ---------------------------------------------------------------- SendHidVal wire order
sv = block(F, find(F, 'private void SendHidVal()'))
wire = {}       # (style, sub) -> [entry]
style, sub, gate, in_else = None, 0, None, False
SECOND = {'ledVal5_1': 'Zone2'}
for j, l in sv[1:-1]:
    s = l.strip()
    m = re.match(r'if \(nowLedStyle == (\d+)\)$', s)
    if m:
        style, sub = int(m.group(1)), 0
        continue
    if s == 'if (nowLedStyleSub != 1)':
        sub = 1
        continue
    m = re.match(r'if \(ucScreenLED1\.isOn\[ucScreenLED1\.(\w+)\]\)$', s)
    if m and style is not None and ' * 3' not in s:
        gate = styles[style]['ids'][m.group(1)]
        continue
    m = re.match(r'\w+\[num\d*\+\+\] = \w+\[ucScreenLED1\.(\w+) \* 3\];$', s)
    if m:
        wire.setdefault((style, sub), []).append(('Led', styles[style]['ids'][m.group(1)]))
        continue
    m = re.match(r'\w+\[num\d*\+\+\] = \(byte\)\(\(float\)\(int\)(\w+)\[(\d+), 0\] \* num\d*( \* num)?\);$', s)
    if m:
        kind = SECOND.get(m.group(1), 'Zone')
        if gate is not None:
            wire.setdefault((style, sub), []).append(('Gated', gate, int(m.group(2))))
        else:
            wire.setdefault((style, sub), []).append((kind, int(m.group(2))))
        continue
    if s == 'else' and gate is not None:
        in_else = True
        continue
    m = re.match(r'\w+\[num\d*\+\+\] = 0;$', s)
    if m:
        assert in_else, ('literal outside a gated else', j + 1)
        continue
    if s == '}' and in_else and l.startswith('\t\t\t}'):
        gate, in_else = None, False
        continue
# styles 1 and 12 stream their LEDs in logical order (loops at the end of SendHidVal)
wire[(1, 0)] = [('Led', i) for i in range(30)]
wire[(12, 0)] = [('Zone', i) for i in range(62)]
for (st, sb), w in wire.items():
    assert all(e[0] != 'Led' or e[1] < len(styles[st]['on']) for e in w), (st, sb)

# ---------------------------------------------------------------- 7-segment functions
NUMERALS = [
    ('public void SetMyNumeral(int val)', 'numeral', 'val: i32'),
    ('public void SetMyNumeral(int cpuTemp, int cpuUse, int gpuTemp, int gpuUse)', 'numeral_cpu_gpu',
     'cpuTemp: i32, cpuUse: i32, gpuTemp: i32, gpuUse: i32'),
    ('public void SetMyNumeral(int watt, int temp, int use)', 'numeral_watt_temp_use', 'watt: i32, temp: i32, use_: i32'),
    ('public void SetMyNumeral(int mode, int val)', 'numeral_mode', 'mode: i32, val: i32'),
    ('public void SetMyNumeralHardDisk(int mode, int val)', 'numeral_disk', 'mode: i32, val: i32'),
    ('public void SetMyNumeral(int temp, int watt, int mhz, byte use)', 'numeral_temp_watt_mhz_use',
     'temp: i32, watt: i32, mhz: i32, use_: i32'),
    ('public void SetMyNumeralNew(int cpuTemp, int gpuTemp)', 'numeral_new_cpu_gpu', 'cpuTemp: i32, gpuTemp: i32'),
    ('public void SetMyNumeralNew(int val)', 'numeral_new', 'val: i32'),
    ('public void SetMyTimer(int M, int d, int h, int m, int w)', 'timer', 'M: i32, d: i32, h: i32, m: i32, w: i32'),
]


def expr(e):
    e = re.sub(r'\buse\b', 'use_', e)
    assert re.fullmatch(r'[\w\s%/*+\-<>=&|!()]+', e), e
    return e


def translate(sig, name, params):
    body = block(U, find(U, sig))
    out = ['pub fn %s(ids: &Ids, on: &mut [bool], %s) {' % (name, params)]
    # stack of open constructs: 'blk' (plain braces), 'match', 'arm'
    stack = []
    pending_if = False
    for j, l in body[1:-1]:
        s = l.strip()
        ind = '    ' * (len(stack) + 1)
        if not s:
            continue
        m = re.match(r'isOn\[(\w+)\] = (true|false);$', s)
        if m:
            idx = m.group(1)
            idx = idx if idx.isdigit() else 'ids.%s' % idx
            out.append('%sset(on, %s, %s);' % (ind, idx, m.group(2)))
            continue
        m = re.match(r'(int )?(num\d*) = (.+);$', s)
        if m:
            out.append('%s%s%s = %s;' % (ind, 'let mut ' if m.group(1) else '', m.group(2), expr(m.group(3))))
            continue
        m = re.match(r'switch \((\w+)\)$', s)
        if m:
            out.append('%smatch %s' % (ind, m.group(1)))
            stack.append('match?')
            continue
        m = re.match(r'(else )?if \((.+)\)$', s)
        if m:
            out.append('%s%sif %s' % (ind, 'else ' if m.group(1) else '', expr(m.group(2))))
            stack.append('if?')
            continue
        if s == 'else':
            out.append('%selse' % ind)
            stack.append('if?')
            continue
        if s == '{':
            kind = stack.pop()
            assert kind in ('match?', 'if?'), (j, s, kind)
            out.append('%s{' % ('    ' * (len(stack) + 1)))
            stack.append(kind[:-1])
            continue
        m = re.match(r'case (-?\d+):$', s)
        if m or s == 'default:':
            if stack[-1] == 'arm':
                stack.pop()
                out.append('%s}' % ('    ' * (len(stack) + 1)))
            out.append('%s%s => {' % ('    ' * (len(stack) + 1), m.group(1) if m else '_'))
            stack.append('arm')
            continue
        if s == 'break;':
            assert stack[-1] == 'arm', (j, s)
            stack.pop()
            out.append('%s}' % ('    ' * (len(stack) + 1)))
            continue
        if s == 'return;':
            out.append('%sreturn;' % ind)
            continue
        if s == '}':
            if stack[-1] == 'arm':
                stack.pop()
                out.append('%s}' % ('    ' * (len(stack) + 1)))
            kind = stack.pop()
            ind = '    ' * (len(stack) + 1)
            if kind == 'match':
                out.append('%s    #[allow(unreachable_patterns)]' % ind)
                out.append('%s    _ => {}' % ind)
            out.append('%s}' % ind)
            continue
        raise AssertionError('numeral: unhandled line %d: %s' % (j + 1, s))
    assert not stack, stack
    out.append('}')
    return out


# ---------------------------------------------------------------- emit
o = []
w = o.append
w('// @generated by tools/gen_led.py from the decompiled TRCC sources. Do not edit.')
w('#![allow(non_snake_case, unused_mut, unused_assignments, clippy::all)]')
w('')
w('use crate::{Ids, StyleDef, Wire};')
w('')
w('/// `RGBTable` (FormLED.cs:79) matches the closed-form hue wheel: %s.' % rgb_formula)
w('pub const RGB_TABLE_IS_FORMULA: bool = %s;' % ('true' if rgb_formula else 'false'))
if not rgb_formula:
    w('pub static RGB_TABLE: [[u8; 3]; 768] = [%s];' % ', '.join('[%d, %d, %d]' % t for t in rgb))
w('')


def fmt_ids(ids):
    return 'Ids { %s }' % ', '.join('%s: %d' % (k, ids[k]) for k in FIELDS)


def fmt_wire(e):
    if e[0] == 'Gated':
        return 'Wire::Gated(%d, %d)' % (e[1], e[2])
    return 'Wire::%s(%d)' % e


for s in range(1, 13):
    st = styles[s]
    zm = zone_map.get(s, {})
    w('pub static STYLE%d: StyleDef = StyleDef {' % s)
    w('    style: %d,' % s)
    w('    ids: %s,' % fmt_ids(st['ids']))
    w('    on: &[%s],' % ', '.join('true' if v else 'false' for v in st['on']))
    w('    pos: &[%s],' % ', '.join('[%s]' % ', '.join(map(str, p)) for p in st['pos']))
    w('    zones: &[%s],' % ', '.join('(%d, %d)' % (led, z[1]) for led, z in sorted(zm.items())))
    w('    channels: &[%s],' % ', '.join(
        '&[%s]' % ', '.join('(%d, %d)' % p for p in ch) for ch in chan_leds.get(s, [])))
    subs = [wire[k] for k in sorted(wire) if k[0] == s]
    w('    wire: &[%s],' % ', '.join('&[%s]' % ', '.join(fmt_wire(e) for e in ws) for ws in subs))
    w('};')
    w('')

w('pub(crate) fn set(on: &mut [bool], i: usize, v: bool) {')
w('    if let Some(s) = on.get_mut(i) {')
w('        *s = v;')
w('    }')
w('}')
w('')
for sig, name, params in NUMERALS:
    o.extend(translate(sig, name, params))
    w('')

# Ids struct
ids_src = ['// @generated by tools/gen_led.py. Do not edit.', '',
           '/// `UCScreenLED` index fields: logical LED number of each named element, per style.',
           '#[allow(non_snake_case)]', '#[derive(Debug, Clone, Copy)]', 'pub struct Ids {']
ids_src += ['    pub %s: usize,' % k for k in FIELDS] + ['}', '']
open(out_path, 'w', encoding='utf-8', newline='\n').write('\n'.join(o))
open(out_path.replace('gen.rs', 'ids.rs'), 'w', encoding='utf-8', newline='\n').write('\n'.join(ids_src))
print('styles', {s: (len(styles[s]['on']), len(zone_map.get(s, {})), [len(c) for c in chan_leds.get(s, [])],
                     [len(wire[k]) for k in sorted(wire) if k[0] == s]) for s in styles})
print('rgb formula', rgb_formula)
