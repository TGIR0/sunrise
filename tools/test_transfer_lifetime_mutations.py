"""Runtime transfer proof in an exclusive checkout; set SUNRISE_TEST_RESOURCES.

Compile errors are not kills. Each mutant changes one production site; originals
are restored even on interruption. Logs are private build output under target.
"""
import argparse
import os
from pathlib import Path
import re
import signal
import subprocess


def terminate(signum, _frame):
    raise SystemExit(128 + signum)


signal.signal(signal.SIGTERM, terminate)
join = Path('crates/sunrise-sim/src/join_seq.rs')
travel = Path('crates/sunrise-gameplay/src/game/world/server_travel.rs')
levels = Path('crates/sunrise-gameplay/src/game/world/levels.rs')
originals = {p: p.read_text() for p in (join, travel, levels)}
logs = Path('target/transfer-lifetime-proof')
commands = {
    'removal': ['cargo', 'test', '-p', 'sunrise-gameplay', '--lib'],
    'arrival': ['cargo', 'test', '-p', 'sunrise-client', '--lib', '--no-default-features'],
}
removal = 'transfer_removal_retires_before_returning_the_vehicle'
arrival = 'transfer_arrival_rebinds_only_bound_owners_with_the_same_id'
cases = [
    ('omit-removal-retire', join, 'entity.attachment_lifetime().retire();', ';', removal),
    ('wrong-arrival-epoch', levels, 'level.epoch(), id',
     'mod_api::WorldEpoch::new(level.epoch().get() + 1), id', arrival),
    ('wrong-destination-index', levels, 'self.common.attachment_indexes.entry(self.common.dim)',
     'self.common.attachment_indexes.entry(Dim::Overworld)', arrival),
    ('keep-source-join', travel,
     'v.set_join_seq(sunrise_sim::join_seq::JoinSeq::UNJOINED);', ';', arrival),
]
for short, name, variant, family in [
    ('b', 'boat', 'Boat', 'boats'),
    ('c', 'cart', 'Cart', 'carts'),
    ('m', 'mob', 'Mob', 'mobs'),
]:
    line = f'self.rebind_transferred_entity({name}.id, {name});'
    cases.append((f'omit-arrival-{short}', levels, line, ';', arrival))
    line = f'OffLevel::{variant}({name}) => self.common.entities.{family}.push({name}),'
    cases.append((f'clone-arrival-{short}', levels, line,
                  f'OffLevel::{variant}({name}) => self.common.entities.{family}.push({name}.clone()),', arrival))


def run(label, test, ignored=False, kill=False):
    command = commands['removal' if test == removal else 'arrival']
    args = command + [test, '--', '--nocapture'] + (['--ignored'] if ignored else [])
    result = subprocess.run(args, capture_output=True, text=True)
    output = result.stdout + result.stderr
    (logs / (label + '.log')).write_text(output)
    if kill:
        assert result.returncode != 0 and 'test result: FAILED' in output, output
    else:
        assert result.returncode == 0 and '1 passed' in output, output


def baseline(label):
    run(label + '-removal', removal)
    run(label + '-arrival', arrival, ignored=True)


def locate_anchor(content, needle, start=0):
    tokens = re.findall(r'\w+|[^\w\s]', needle)
    pattern = re.compile(r'\s*'.join(
        rf'\b{re.escape(token)}\b' if token[0].isalnum() or token[0] == '_' else re.escape(token)
        for token in tokens
    ))
    match = pattern.search(content, start)
    if match is None:
        raise ValueError(f'source anchor not found: {needle!r}')
    return match.span()


def mutation_span(label, content, needle):
    start = 0
    if label in ('wrong-arrival-epoch', 'wrong-destination-index'):
        start, _ = locate_anchor(content, 'fn rebind_transferred_entity(')
    return locate_anchor(content, needle, start)


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument('--only', choices=[case[0] for case in cases])
parser.add_argument('--check-anchors', action='store_true', help='Check source anchors without building')
args = parser.parse_args()
selected = args.only
if selected:
    cases = [case for case in cases if case[0] == selected]
if args.check_anchors:
    for label, path, old, _, _ in cases:
        mutation_span(label, originals[path], old)
    print(f'{len(cases)} source anchors matched')
    raise SystemExit(0)
if not os.environ.get('SUNRISE_TEST_RESOURCES'):
    raise SystemExit('Set SUNRISE_TEST_RESOURCES')
logs.mkdir(parents=True, exist_ok=True)
baseline('baseline')
try:
    for label, path, old, new, test in cases:
        content = originals[path]
        start, end = mutation_span(label, content, old)
        path.write_text(content[:start] + new + content[end:])
        run(label, test, ignored=test == arrival, kill=True)
        print(label + ': runtime kill', flush=True)
        path.write_text(content)
finally:
    for path, content in originals.items():
        path.write_text(content)
baseline('restored')
print(f'{len(cases)} runtime kills; restored tests passed')
