#!/usr/bin/env python3
"""A mob keeps a departed player as its target until its own goals let go: the target timeline against vanilla 26.3.

Vanilla 26.3's dedicated server and Sunrise's (`sunrise-client --dedicated --nogui`, built with `state-digest`) each
serve a copy of one flat world vanilla generated first. LocatorBarClient joins Steve and Alex over real connections
(vanilla's own protocol code). With ticks frozen, eight zombies stand on a platform, unable to move, Steve 6 to 10
blocks from them and Alex further away but in range. The randoms are pinned on both servers right before the zombies
are summoned (`seed-sync` on vanilla's console through tools/seed_agent.py's agent, `digest-sync` on Sunrise's): each
zombie draws the same numbers and has the same entity id on both, so `NearestAttackableTargetGoal`'s interval roll and
`Mob.serverAiStep`'s `(tickCount + id) % 2` cadence line up. Ticks are then stepped one at a time. The zombies pick
Steve up; then Steve leaves, in a case of its own each:

- disconnect: his client closes its connection (`PlayerList.remove` on the server's own path);
- transfer_near: the console sends him to the Nether 6 blocks (by coordinates) from the zombies
  (`ServerPlayer.teleport` across levels): the goals keep him, out of sight, until they forget him;
- transfer_far: the same, 200 blocks away, beyond the follow range.

After every stepped tick the console asks each zombie who it targets (`execute as <zombie> on target at @s`, then the
block under that player: a diamond block under Alex, any other block under Steve, here or in the Nether), with no
selector on the target itself. As in vanilla, `on target` names no removed entity: a disconnected player reads as
no target. Each zombie's whole timeline, from its summon to the end of the case, must be the same
on both servers, tick for tick. Vanilla's run must also show what the case is for: every zombie on Steve before he
leaves, and, in each case, at least one zombie that goes from Steve straight to Alex in one pass (the same-pass pickup)
and one that does not.

    python3 tools/test_departed_target_parity.py [--binary PATH] [--case NAME]
"""
import argparse
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
from tools import lab, seed_agent, test_locator_bar_parity as net, test_rust_parity as base
from tools.test_dedicated_server_parity import Server

NAME = 'departed-target-parity'
PROPERTIES = dict(net.PROPERTIES, **{'gamemode': 'survival', 'difficulty': 'easy', 'spawn-monsters': 'false',
                                      'max-players': '4'})
PLAYERS = ['Steve', 'Alex']
# The platform's top; players and zombies stand on it, and on the same height in the Nether.
Y = 11
ZOMBIES = [(-7 + 2 * k, k) for k in range(8)]  # (x, index); z 0.5, on the platform
STEVE = (0.5, 6.5)
ALEX = (0.5, 14.5)
NETHER_SPOTS = {'transfer_near': (0.5, 6.5), 'transfer_far': (0.5, 206.5)}
CASES = ('disconnect', 'transfer_near', 'transfer_far')
# The randoms both servers pin before the zombies (docs/parity-workflow.md "Randoms that repeat"): per case.
PINS = {'disconnect': (41270, 4127000, 4127), 'transfer_near': (41271, 4127100, 4128),
        'transfer_far': (41273, 4127300, 4130)}
ACQUIRE_TICKS = 100  # stepped before Steve leaves
AFTER_TICKS = 120  # stepped after
TARGET = re.compile(r'#z(\d) has (\d+) \[dt\]')
CODES = {0: '-', 1: 'Steve', 2: 'Alex'}


class Console:
    """The server's console: a batch of commands, then the lines up to a `say` marker after them."""

    def __init__(self, server):
        self.server, self.n = server, 0

    def __call__(self, *commands, timeout=60):
        self.n += 1
        mark = f'DEPARTMARK{self.n}X'
        start = len(self.server.lines)
        for command in commands:
            self.server.console(command)
        self.server.console('say ' + mark)
        end = time.time() + timeout
        while time.time() < end:
            lines = self.server.lines[start:]
            for i, line in enumerate(lines):
                if mark in line:
                    return lines[:i]
            if self.server.process.poll() is not None:
                raise AssertionError(f'{self.server.log_path.name}: the server exited')
            time.sleep(0.02)
        raise AssertionError(f'{self.server.log_path.name}: no reply to {commands[:1]} in {timeout} s')

    def gametime(self):
        for line in self('time query gametime'):
            found = re.search(r'time is (\d+)', line)
            if found:
                return int(found.group(1))
        raise AssertionError(f'{self.server.log_path.name}: cannot read the game time')

    def step(self):
        before = self.gametime()
        self('tick step 1')
        end = time.time() + 60
        while time.time() < end:
            now = self.gametime()
            if now == before + 1:
                return
            if now > before + 1:
                raise AssertionError(f'{self.server.log_path.name}: one tick step ran {now - before} ticks')
            time.sleep(0.02)
        raise AssertionError(f'{self.server.log_path.name}: tick step 1 did not finish')

    def targets(self):
        """Each zombie's target now: '-', 'Steve' or 'Alex'."""
        commands = []
        for _, k in ZOMBIES:
            on = f'execute as @e[tag=z{k},limit=1] on target at @s'
            commands += [f'scoreboard players set #z{k} dt 0',
                         f'{on} unless block ~ ~-1 ~ minecraft:diamond_block run scoreboard players set #z{k} dt 1',
                         f'{on} if block ~ ~-1 ~ minecraft:diamond_block run scoreboard players set #z{k} dt 2',
                         f'scoreboard players get #z{k} dt']
        found = {}
        for line in self(*commands):
            got = TARGET.search(line)
            if got:
                found[int(got.group(1))] = CODES[int(got.group(2))]
        if sorted(found) != [k for _, k in ZOMBIES]:
            raise AssertionError(f'{self.server.log_path.name}: no target read for zombies '
                                 f'{sorted(set(k for _, k in ZOMBIES) - set(found))}')
        return [found[k] for _, k in ZOMBIES]


def overworld(command):
    # Sunrise keeps the level an `execute in` named for the next plain command: name the level every time.
    return 'execute in minecraft:overworld run ' + command


def nether(command):
    return 'execute in minecraft:the_nether run ' + command


def scene(console):
    """The platform, the marker blocks and the Nether's landing spots, with the players on their spots."""
    lines = console(
        'gamerule spawn_mobs false', 'gamerule advance_time false', 'gamerule advance_weather false',
        'gamerule random_tick_speed 0', 'time set 18000', 'weather clear',
        overworld('forceload add -32 -16 31 31'), nether('forceload add -32 -16 31 223'),
        overworld(f'fill -10 {Y - 1} -3 10 {Y - 1} 18 minecraft:stone'),
        overworld(f'fill -10 {Y} -3 10 {Y + 4} 18 minecraft:air'),
        overworld(f'setblock {int(ALEX[0] // 1)} {Y - 1} {int(ALEX[1] // 1)} minecraft:diamond_block'),
        overworld(f'setblock {int(STEVE[0] // 1)} {Y - 1} {int(STEVE[1] // 1)} minecraft:gold_block'),
        'scoreboard objectives add dt dummy',
    )
    for x, z in NETHER_SPOTS.values():
        bx, bz = int(x // 1), int(z // 1)
        console(nether(f'fill {bx - 2} {Y} {bz - 2} {bx + 2} {Y + 3} {bz + 2} minecraft:air'),
                nether(f'fill {bx - 2} {Y - 1} {bz - 2} {bx + 2} {Y - 1} {bz + 2} minecraft:emerald_block'))
    for player in PLAYERS:
        console(f'effect give {player} minecraft:resistance infinite 4 true',
                f'effect give {player} minecraft:saturation infinite 0 true')
    console(overworld(f'tp Steve {STEVE[0]} {Y} {STEVE[1]} 180 0'), overworld(f'tp Alex {ALEX[0]} {Y} {ALEX[1]} 180 0'))
    return lines


def pin(console, label, case):
    """Pins the randoms and the entity counter; fails unless the server says the pin took."""
    u, e, s = PINS[case]
    command = 'seed-sync' if label == 'vanilla' else 'digest-sync'
    lines = console(f'{command} {u} {e} {s}')
    if not any(f'{command} done' in l for l in lines) or any(f'{command} failed' in l or f'{command}:' in l
                                                             for l in lines):
        raise AssertionError(f'{label}: the random pin did not take: {lines[-5:]}')


def summon(console):
    """The zombies, in one console batch right after the pin. An entity summoned with data skips finalizeSpawn, so
    none draws from the level's random; with no movement speed none walks."""
    console(*(overworld(f'summon minecraft:zombie {x + 0.5} {Y} 0.5 {{Tags:["z","z{k}"],Rotation:[0f,0f],'
                        'PersistenceRequired:1b,attributes:[{id:"minecraft:movement_speed",base:0.0d}]}')
              for x, k in ZOMBIES))
    uuids = []
    for _, k in ZOMBIES:
        found = [l for l in console(f'data get entity @e[tag=z{k},limit=1] UUID') if 'entity data' in l]
        if not found:
            raise AssertionError(f'zombie {k} was not summoned')
        uuids.append(found[0].split('entity data:', 1)[1].strip())
    return uuids


def depart(label, server, console, client, case):
    if case == 'disconnect':
        start = len(server.lines)
        client.tell('quit Steve')
        server.wait_for(r'Steve left the game', timeout=60, after=start)
    else:
        x, z = NETHER_SPOTS[case]
        lines = console(f'execute in minecraft:the_nether run tp Steve {x} {Y} {z} 180 0')
        if not any('Teleported Steve' in l for l in lines):
            raise AssertionError(f'{label}: Steve was not sent to the Nether: {lines[-3:]}')


def run_case(label, server_command, client_command, build, world, case, env=None):
    directory = build / f'{label}-{case}'
    port = net.server_dir(directory, world)
    (directory / 'server.properties').write_text(
        ''.join(f'{k}={v}\n' for k, v in dict(PROPERTIES, **{'server-port': str(port)}).items()), encoding='iso-8859-1')
    server = Server(server_command, directory, f'{label}-{case}', env=env)
    timeline = []
    try:
        server.wait_for(r'Done \(')
        with (build / f'{label}-{case}-client.log').open('w') as log:
            client = net.Client(client_command, port, build / f'{label}-{case}.txt', log)
            try:
                for player in PLAYERS:
                    client.tell(f'join {player}')
                    server.wait_for(rf'{player} joined the game', timeout=120)
                console = Console(server)
                console('tick freeze')
                scene(console)
                pin(console, label, case)
                uuids = summon(console)
                timeline.append(('summoned', console.targets()))
                for tick in range(1, ACQUIRE_TICKS + AFTER_TICKS + 1):
                    if tick == ACQUIRE_TICKS + 1:
                        depart(label, server, console, client, case)
                        timeline.append(('departed', console.targets()))
                    console.step()
                    timeline.append((tick, console.targets()))
                client.end()
            finally:
                client.kill()
    finally:
        server.stop()
    return uuids, timeline


def proof_problems(case, timeline):
    """Why vanilla's run does not show what the case is for, or []. A full selector pass comes every other tick
    (`Mob.serverAiStep`), so the first one after Steve leaves is within two ticks of it. `on target` skips a removed
    entity (`ExecuteCommand.expandOneToOneEntityRelation`): after a disconnect every zombie reads '-' at once, and
    a zombie on Alex by the second tick picked him up in the pass that let Steve go. A player in another level is
    not removed, so after a transfer that pass shows as Steve, then Alex, with no '-' between."""
    reads = dict(timeline)
    problems = []
    if any(t != 'Steve' for t in reads[ACQUIRE_TICKS]):
        problems.append(f'not every zombie targets Steve before he leaves: {reads[ACQUIRE_TICKS]}')
    after = [targets for when, targets in timeline if when == 'departed' or (isinstance(when, int) and when > ACQUIRE_TICKS)]
    picked, let_go = False, False
    for k in range(len(ZOMBIES)):
        seq = [targets[k] for targets in after]
        if case == 'disconnect':
            if seq[0] != '-':
                problems.append(f'zombie {k} still names Steve after he left: {seq[:3]}')
            picked |= 'Alex' in seq[1:3]
            let_go |= seq[1:3] == ['-', '-']
        else:
            first = next((t for t in seq if t != 'Steve'), None)
            picked |= first == 'Alex'
            let_go |= first == '-'
    if not picked:
        problems.append('no zombie picks Alex up in the pass that lets Steve go')
    if not let_go:
        problems.append('every zombie picks Alex up at once: a pass that lets go without a pickup is not covered')
    return problems


def table(timeline):
    return [f'{when}: ' + ' '.join(f'z{k}={t}' for (_, k), t in zip(ZOMBIES, targets)) for when, targets in timeline]


def main():
    parser = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    parser.add_argument('--binary', type=Path, help='an existing state-digest sunrise-client')
    parser.add_argument('--case', action='append', choices=CASES)
    args = parser.parse_args()
    lock, jars, libraries = base.verify_artifacts()
    build = lab.LOCAL / NAME
    shutil.rmtree(build, ignore_errors=True)
    build.mkdir(parents=True)
    java_major = lock['minecraft']['java_major']
    dependencies = os.pathsep.join(map(str, [jars['server'], *libraries]))
    classes = build / 'classes'
    classes.mkdir()
    subprocess.run(['javac', '--release', str(java_major), '-proc:none', '-nowarn', '-sourcepath',
                    lab.ROOT / 'mods/sunrise/src/test/java', '-cp', dependencies, '-d', classes,
                    lab.ROOT / 'mods/sunrise/src/test/java/dev/sunriselab/parity/LocatorBarClient.java'],
                   cwd=lab.ROOT, check=True, capture_output=True)
    agent = seed_agent.java_option(build, java_major, options=('console-sync',))
    vanilla_server = ['java', '-Xmx2g', '-Duser.timezone=UTC', agent, '-cp', dependencies, 'net.minecraft.server.Main',
                      'nogui']
    if args.binary:
        binary = args.binary.resolve(strict=True)
    else:
        subprocess.run(['cargo', 'build', '--locked', '--profile', 'fast', '-p', 'sunrise-game', '--bin',
                        'sunrise-client', *lab.VANILLA_GAME[:-1], f'{lab.VANILLA_FEATURES},sunrise-client/state-digest'],
                       cwd=lab.ROOT, check=True)
        binary = lab.binary(lab.cargo_target() / 'fast', 'sunrise-client').resolve(strict=True)
    sunrise_server = [binary, '--resources', lab.RESOURCES, '--dedicated', '--nogui']
    client = ['java', '-Xmx1g', '-cp', str(classes) + os.pathsep + dependencies, 'dev.sunriselab.parity.LocatorBarClient']
    world = net.generate_world(vanilla_server, build)
    failed = []
    for case in args.case or CASES:
        vanilla_uuids, vanilla = run_case('vanilla', vanilla_server, client, build, world, case)
        (build / f'vanilla-{case}.timeline').write_text('\n'.join(table(vanilla)) + '\n')
        problems = proof_problems(case, vanilla)
        if problems:
            failed.append(case)
            print(f'{case}: vanilla run is no proof: ' + '; '.join(problems) + ' (pick other PINS)', flush=True)
            continue
        sunrise_uuids, sunrise = run_case('sunrise', sunrise_server, client, build, world, case,
                                          env=dict(os.environ, **seed_agent.ENV))
        (build / f'sunrise-{case}.timeline').write_text('\n'.join(table(sunrise)) + '\n')
        if sunrise_uuids != vanilla_uuids:
            failed.append(case)
            print(f'{case}: the zombies differ before any tick (the pins did not line up): '
                  f'vanilla {vanilla_uuids}, sunrise {sunrise_uuids}', flush=True)
            continue
        diff = [(v, s) for v, s in zip(table(vanilla), table(sunrise)) if v != s]
        if diff or len(vanilla) != len(sunrise):
            failed.append(case)
            print(f'{case}: the timelines differ from {diff[0][0].split(":")[0] if diff else "the end"}:', flush=True)
            for v, s in diff[:6]:
                print(f'  vanilla {v}\n  sunrise {s}')
        else:
            print(f'{case}: the same timeline on both servers ({len(vanilla)} reads)', flush=True)
    print('departed target: ' + (f'FAILED {failed}' if failed else 'every case matches vanilla') + f' (logs in {build})')
    return 1 if failed else 0


if __name__ == '__main__':
    sys.exit(main())
