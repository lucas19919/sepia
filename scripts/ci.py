"""What GitHub runs, and how the Rust tests are shared between its machines.

    python scripts/ci.py connectors       every connector test, a file to each core
    python scripts/ci.py share 3/12       what machine 3 of 12 would run, and nothing else
    python scripts/ci.py prepare 3/12     starts what it needs, beside the steps that follow
    python scripts/ci.py rust 3/12        builds and runs it
    python scripts/ci.py rust all         every Rust test, here
    python scripts/ci.py prove FOLDER 12  that the machines' reports together hold every test
    python scripts/ci.py times FOLDER     writes test-times.json from a full run's reports
    python scripts/ci.py build            builds what every machine starts from, and leaves in `target` what they need
    python scripts/ci.py image TAG        builds the quickstart image around the programs the tests build

On a pull request into `staging` only the tests the change can reach run (`reach`). Everything runs on every push to
`staging`, and on every pull request into `main`.
"""

import concurrent.futures
import json
import os
import random
import re
import shutil
import site
import subprocess
import sys
import time
import tomllib
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
TIMES = REPO / "scripts/test-times.json"
PYTHON = os.environ.get("SEPIA_PYTHON", sys.executable).split()
# A suite's tests are in tests/all.rs of these crates, a module to a file. The other crates' tests are quick, and run
# together with every crate's unit tests, as one piece.
SUITES = ("engine", "http", "worker")
UNITS = "units"
# What no Rust test reads. Before the tests run on GitHub it's deleted, so a test that does read it fails.
UNREAD = (
    *("app/", "docs/", ".githooks/", "README.md", "CHANGELOG.md", "CONTRIBUTING.md", "SECURITY.md", "CODE_OF_CONDUCT.md"),
    *("connectors/tests/", "scripts/test.sh", "scripts/hygiene.mjs", "scripts/update_test.py", ".github/workflows/update.yml"),
)
# What is read in there after all, by the engine's tests of its connectors: each has a logo, and German for its labels.
READ = ("app/src/logos/", "app/src/i18n/de/")
# The seconds of tests a machine is given, four of them running at once, and what a test takes until it has been timed.
SHARE = 160
UNKNOWN = 0.5
LOGS = Path(os.environ.get("RUNNER_TEMP", REPO / "target")) / "setup"
# What the tests need beside the build. These start before the build's cache is fetched, and run in the background.
SETUP = {
    "toolchain": "rustup toolchain install 1.98.1 --profile minimal && rustup default 1.98.1",
    # The databases' ports are kept back first, since Linux hands out ones in the same range to anything that connects.
    "stores": "sudo sysctl -q -w net.ipv4.ip_local_reserved_ports=55441,55442 && SEPIA_ERP_IMAGE=pgvector/pgvector:pg17 docker compose -f deploy/docker-compose.yml up -d --wait test-store sample-erp && sh samples/adventureworks/seed.sh",
}
# This one needs the Python packages, which come with the cache. It saves the first test that reads `unseen` from
# seeding it.
SAMPLES = {"samples": f"until [ -e {LOGS}/stores.done ]; do sleep 0.2; done; python3 samples/unseen/seed.py"}
BUILT = REPO / "target/built-from.txt"
# The worker's suites start it hundreds of times, and it loads the search model each time, which takes longer than all
# they check. On a pull request into `staging` they get a tiny one (tests/fakes/small_model.py). A full run doesn't.
SMALL = REPO / "target/small-models"


def run(*command, **more):
    return subprocess.run([str(c) for c in command], cwd=more.pop("cwd", REPO), **more)


def out(*command):
    return run(*command, check=True, capture_output=True, text=True, encoding="utf-8").stdout


# What a change can reach.


def changed():
    """The files a pull request into `staging` changes, or None when everything has to run."""
    if os.environ.get("GITHUB_EVENT_NAME") != "pull_request" or os.environ.get("GITHUB_BASE_REF") != "staging":
        return None
    # GitHub checks out the pull request merged into its base, so the first parent is the base.
    return out("git", "diff", "--name-only", "--no-renames", "HEAD^1", "HEAD").splitlines()


def crates():
    """Each crate, with the crates it's built from, however deep."""
    direct = {}
    for toml in sorted((REPO / "crates").glob("*/Cargo.toml")):
        spec = tomllib.loads(toml.read_text(encoding="utf-8"))
        tables = [spec, *spec.get("target", {}).values()]
        deps = [d for t in tables for k in ("dependencies", "dev-dependencies", "build-dependencies") for d in t.get(k, {}).values()]
        direct[toml.parent.name] = {Path(d["path"]).name for d in deps if isinstance(d, dict) and "path" in d}

    def deep(name, seen):
        for d in direct[name] - seen:
            seen.add(d)
            deep(d, seen)
        return seen

    return {name: deep(name, set()) for name in direct}


def suites(crate):
    """A crate's suites, each with the suites whose code it uses."""
    files = {p.stem: p for p in sorted((REPO / f"crates/{crate}/tests").glob("*.rs")) if p.stem != "all"}
    return {name: set(re.findall(r"crate::(\w+)", p.read_text(encoding="utf-8"))) & set(files) for name, p in files.items()}


def everything():
    # `every_file_is_a_suite` is in all.rs itself, so it's in no suite.
    return {UNITS} | {f"{c}/{s}" for c in SUITES for s in ["", *suites(c)]}


def reach(files):
    """What of `everything` the changed files can change. A file nobody thought of here reaches all of it."""
    if files is None:
        return everything()
    found, built_from = set(), crates()
    for file in files:
        if file.startswith(UNREAD):
            found |= {UNITS} if file.startswith(READ) else set()
            continue
        parts = file.split("/")
        if parts[0] != "crates" or len(parts) < 3 or parts[1] not in built_from:
            return everything()
        crate, suite = parts[1], parts[3][:-3] if len(parts) == 4 and parts[2] == "tests" and parts[3].endswith(".rs") else None
        if crate in SUITES and suite and suite != "all":
            uses = suites(crate)
            hit = {suite}
            while more := {s for s, used in uses.items() if used & hit} - hit:
                hit |= more
            found |= {f"{crate}/{s}" for s in hit if s in uses} | {f"{crate}/"}
            continue
        found.add(UNITS)
        found |= {f"{c}/{s}" for c in SUITES if c == crate or crate in built_from[c] for s in ["", *suites(c)]}
    return found


# Sharing it out.


def timed():
    return json.loads(TIMES.read_text(encoding="utf-8")) if TIMES.exists() else {}


def pieces(wanted):
    """What's wanted, in pieces no longer than a machine's share: each its name, which part of how many, and its
    seconds. A long suite is in several parts, and which tests are in each is settled once they're listed."""
    times, found = timed(), []
    for name in sorted(wanted):
        tests = times.get(name, {})
        seconds = sum(tests.values()) or 5
        parts = 1 if name == UNITS else min(max(1, len(tests)), int(seconds // SHARE) + 1)
        found += [(name, part, parts, seconds / parts) for part in range(parts)]
    return found


def share(which, of, wanted):
    """The pieces one machine runs. Every machine works out the same, so between them they run it all. When there's
    little to run, only the first few machines get any."""
    found = sorted(pieces(wanted), key=lambda p: (-p[3], p[0], p[1]))
    machines = min(of, max(1, round(sum(p[3] for p in found) / SHARE + 0.5)))
    loads = [[0.0, []] for _ in range(machines)]
    for piece in found:
        least = min(loads, key=lambda load: load[0])
        least[0] += piece[3]
        least[1].append(piece)
    return loads[which - 1][1] if which <= machines else []


def part_of(tests, times, part, parts):
    """The tests of one part of a suite, the longest first so the parts come out even."""
    loads = [[0.0, []] for _ in range(parts)]
    for test in sorted(tests, key=lambda t: (-times.get(t, UNKNOWN), t)):
        least = min(loads, key=lambda load: load[0])
        least[0] += times.get(test, UNKNOWN)
        least[1].append(test)
    return loads[part][1]


# Setting up.


def prepare(which, of):
    """Starts what this machine needs, and tells the workflow whether it has anything to do."""
    mine = share(which, of, reach(changed()))
    print("\n".join(f"{seconds:6.1f} s  {name}" for name, _, _, seconds in mine) or "Nothing for this machine: the change reaches too few tests to need it.")
    if mine:
        for file in out("git", "ls-files", *UNREAD).splitlines():
            if not file.startswith(READ):
                (REPO / file).unlink(missing_ok=True)
        start(SETUP)
    with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as answers:
        print(f"needed={str(bool(mine)).lower()}", file=answers)


def start(commands):
    LOGS.mkdir(parents=True, exist_ok=True)
    for name, command in commands.items():
        command = f"( {command} ) > {LOGS}/{name}.log 2>&1; echo $? > {LOGS}/{name}.tmp; mv {LOGS}/{name}.tmp {LOGS}/{name}.done"
        subprocess.Popen(["sh", "-c", command], cwd=REPO, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)


def ready(*names):
    """Waits for what `prepare` started. Where it wasn't run, everything is there already."""
    for name in names if LOGS.exists() else ():
        began = time.time()
        while not (LOGS / f"{name}.done").exists():
            if time.time() - began > 180:
                sys.exit(f"Setting up the {name} took over 3 minutes:\n{(LOGS / f'{name}.log').read_text(encoding='utf-8')}")
            time.sleep(0.1)
        if (LOGS / f"{name}.done").read_text().strip() != "0":
            sys.exit(f"The {name} couldn't be set up:\n{(LOGS / f'{name}.log').read_text(encoding='utf-8')}")
        print(f"The {name}: ready, after waiting {time.time() - began:.1f} s.")


def models():
    """The models Sepia runs itself, kept in `target` so they're cached with the build. What's there is checked."""
    kept, used = REPO / "target/models", REPO / "data/models"
    kept.mkdir(parents=True, exist_ok=True)
    if not used.exists():
        used.parent.mkdir(exist_ok=True)
        used.symlink_to(kept, target_is_directory=True)
    run("python3", "deploy/get_model.py", check=True)
    run("python3", "tests/fakes/small_model.py", SMALL, kept, check=True)


def packages(afresh=False):
    """The connectors' Python packages, kept in `target` too, since unpacking them takes a second and installing them
    ten. They're installed again when the requirements change, and by every `build`, so they stay current."""
    asked, kept = REPO / "connectors/requirements.txt", REPO / "target/packages"
    was = kept / asked.name
    if afresh or not was.exists() or was.read_bytes() != asked.read_bytes():
        shutil.rmtree(kept, ignore_errors=True)
        run("python3", "-m", "pip", "install", "-q", "--target", kept, "-r", asked, check=True)
        shutil.copy(asked, was)
    # Every Python started from here on finds them, whatever its environment.
    (Path(site.getsitepackages()[0]) / "sepia.pth").write_text(f"{kept}\n", encoding="utf-8")


def tree():
    return set(out("git", "ls-tree", "-r", "HEAD").splitlines())


def everything_built():
    """Builds all there is, and leaves in `target` what the next build starts from, with what it was made from. Cargo
    unpacks its sources again in a second, the objects are in the libraries made of them, and only a full run builds the
    examples."""
    run("cargo", "test", "--locked", "--workspace", "--no-run", check=True)
    run("cargo", "build", "--locked", "--workspace", "--bins", check=True)
    models()
    packages(afresh=True)
    BUILT.write_text("\n".join(sorted(tree())), encoding="utf-8")
    for left in (REPO / "target").rglob("*.o"):
        left.unlink()
    shutil.rmtree(REPO / "target/debug/examples", ignore_errors=True)
    shutil.rmtree(Path.home() / ".cargo/registry/src", ignore_errors=True)


def unchanged():
    """Gives each file the cached build was made from its age back, so cargo builds only what the change touches. A
    checkout makes every file new. A full run doesn't do this, and builds all of Sepia's own code again."""
    if BUILT.exists():
        same = tree() & set(BUILT.read_text(encoding="utf-8").splitlines())
        for line in same:
            path = REPO / line.split("\t", 1)[1]
            if path.is_file():
                os.utime(path, (1_600_000_000, 1_600_000_000))
        print(f"{len(same)} files are as they were in the cached build.")


# Running it.


def build(*targets):
    """Builds tests, and returns each crate's test programs."""
    command = ["cargo", "test", "--locked", "--workspace", "--no-run", "--message-format=json-render-diagnostics", *targets]
    built = run(*command, stdout=subprocess.PIPE, text=True, encoding="utf-8")
    if built.returncode:
        sys.exit("The tests didn't build: see above.")
    programs = {}
    for line in built.stdout.splitlines():
        message = json.loads(line) if line.startswith("{") else {}
        if message.get("executable") and message["profile"]["test"]:
            crate = Path(message["manifest_path"]).parent.name
            programs.setdefault(crate, []).append((message["target"]["name"], message["executable"]))
    return programs


def listed(program):
    return [line[: -len(": test")] for line in out(program, "--list").splitlines() if line.endswith(": test")]


def execute(crate, program, tests, threads):
    """Runs a program's tests in random order, and returns how long each took, and whether all passed. The seed is
    printed, and `SEPIA_TEST_SEED` runs the same order again."""
    # `cargo test` would set what .cargo/config.toml says, and the times are only shown when they're asked for this way.
    small = crate == "worker" and changed() is not None
    env = {"SEPIA_MODELS": str(SMALL if small else REPO / "data/models"), **os.environ, "RUSTC_BOOTSTRAP": "1"}
    seed = os.environ.get("SEPIA_TEST_SEED") or str(random.randrange(1_000_000))
    command = [program, "-Z", "unstable-options", "--report-time", "--shuffle-seed", seed, "--test-threads", str(threads), "--exact", *tests]
    process = subprocess.Popen(command, cwd=REPO / "crates" / crate, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace")
    took, counted = {}, None
    for line in process.stdout:
        print(f"{crate}: {line}", end="", flush=True)
        if m := re.match(r"test (\S+)(?: - should panic)? \.\.\. .*<([\d.]+)s>", line):
            took[m[1]] = float(m[2])
        if m := re.match(r"test result: \w+\. (\d+) passed; (\d+) failed; (\d+) ignored", line):
            counted = sum(map(int, m.groups()))
    ok = process.wait() == 0
    if counted != len(tests):
        print(f"{crate}: {len(tests)} tests were asked for, and {counted} answered.")
        ok = False
    return took, ok


def known_as(piece, crate, name, test):
    """The suite a test is in, and what it's called there."""
    if piece == UNITS:
        return UNITS, f"{crate}/{name}/{test}"
    return f"{crate}/{test.partition('::')[0] if '::' in test else ''}", test


def rust(which, of, report=None):
    mine = share(which, of, reach(changed()))
    answer = {"machine": which, "wanted": {}, "ran": {}, "times": {}}
    failed = []
    if mine:
        if changed() is not None:
            unchanged()
        if LOGS.exists():
            models()
            packages()
            start(SAMPLES)
        ready("toolchain")
        times = timed()
        units = any(name == UNITS for name, *_ in mine)
        suites_too = any(name != UNITS for name, *_ in mine)
        examples = ["--examples"] if changed() is None else []
        programs = build(*(["--lib", "--bins", "--tests", *examples] if units else ["--test", "all"]))
        ready(*SETUP, *SAMPLES)
        jobs = []
        if units:
            for crate, built in programs.items():
                jobs += [(UNITS, crate, name, program, listed(program)) for name, program in built if name != "all"]
        if suites_too:
            for crate in SUITES:
                program = next(p for name, p in programs[crate] if name == "all")
                tests, picked = listed(program), []
                for name, part, parts, _ in mine:
                    if name.partition("/")[0] == crate:
                        suite = name.partition("/")[2]
                        whole = [t for t in tests if (t.partition("::")[0] if "::" in t else "") == suite]
                        answer["wanted"][name] = whole
                        picked += part_of(whole, times.get(name, {}), part, parts)
                jobs += [(None, crate, "all", program, picked)] if picked else []

        def seconds(job):
            known = [known_as(*job[:3], test) for test in job[4]]
            return sum(times.get(suite, {}).get(test, 0) for suite, test in known)

        # Two programs at a time, the longest first, so a slow test at the end of one doesn't leave the machine idle.
        jobs = sorted((job for job in jobs if job[4]), key=seconds, reverse=True)
        with concurrent.futures.ThreadPoolExecutor(2) as pool:
            ended = list(pool.map(lambda job: execute(job[1], job[3], job[4], 3 if len(jobs) > 1 else 4), jobs))
        for (piece, crate, name, _, tests), (took, ok) in zip(jobs, ended):
            for test in tests:
                key, test_name = known_as(piece, crate, name, test)
                if piece:
                    answer["wanted"].setdefault(key, []).append(test_name)
                answer["ran"].setdefault(key, []).append(test_name)
                if test in took:
                    answer["times"].setdefault(key, {})[test_name] = took[test]
            if not ok:
                failed.append(f"{crate} ({name})")
        if units and run("cargo", "test", "--locked", "--workspace", "--doc").returncode:
            failed.append("the examples in the docs")
    else:
        print("Nothing for this machine: the change reaches too few tests to need it.")
    if report:
        Path(report).write_text(json.dumps(answer), encoding="utf-8")
    if failed:
        sys.exit("Failed: " + ", ".join(failed) + ".")


def reports(folder):
    return [json.loads(p.read_text(encoding="utf-8")) for p in sorted(Path(folder).rglob("*.json"))]


def prove(folder, of):
    """Fails unless every machine reported, and every test there is was run by one of them."""
    found, wrong = reports(folder), []
    wanted = reach(changed())
    missing = {which for which in range(1, of + 1) if share(which, of, wanted)} - {r["machine"] for r in found}
    if missing:
        wrong.append(f"no report from machine {', '.join(map(str, sorted(missing)))}")
    ran = {}
    for report in found:
        for name, tests in report["ran"].items():
            ran.setdefault(name, []).extend(tests)
    for name in sorted(wanted):
        whole = next((r["wanted"][name] for r in found if name in r["wanted"]), None)
        if whole is None:
            wrong.append(f"{name} was run by nobody")
        elif left := set(whole) - set(ran.get(name, [])):
            wrong.append(f"{name}: nobody ran {', '.join(sorted(left)[:5])}")
    print(f"{sum(map(len, ran.values()))} tests in {len(ran)} suites, on {sum(1 for r in found if r['ran'])} machines.")
    if wrong:
        sys.exit("Not every test ran:\n- " + "\n- ".join(wrong))


def write_times(folder):
    """Each test that took a tenth of a second or more, by suite."""
    times = {}
    for report in reports(folder):
        for name, took in report["times"].items():
            times.setdefault(name, {}).update({t: round(s, 1) for t, s in took.items() if s >= 0.1})
    text = json.dumps({n: dict(sorted(times[n].items())) for n in sorted(times)}, indent=1)
    TIMES.write_text(text + "\n", encoding="utf-8", newline="\n")
    print(f"{sum(sum(t.values()) for t in times.values()):.0f} s of tests in {len(times)} suites.")


# The quickstart image, with the programs the tests build in place of the ones its Dockerfile would build from nothing.


def around(tag, engine, worker):
    """The command that builds the image around two programs. A folder given as the stage's name stands in for it."""
    folder = REPO / "target/image/out"
    folder.mkdir(parents=True, exist_ok=True)
    for name, program in (("sepia-engine", engine), ("sepia-worker", worker)):
        shutil.copy2(program, folder / name) if program else (folder / name).write_text("not built yet")
    return f"docker build -f deploy/Dockerfile --build-context build={folder.parent} -t {tag} ."


def image(tag):
    unchanged()
    ready("toolchain")
    run("cargo", "build", "--locked", "--workspace", "--bins", check=True)
    ready("image")
    run("sh", "-c", around(tag, REPO / "target/debug/sepia-engine", REPO / "target/debug/sepia-worker"), check=True)


# The connectors.


def connectors():
    """Every connector test file in a process of its own, and every failure at the end."""
    files = sorted((REPO / "connectors/tests").glob("test_*.py"), key=lambda p: -p.stat().st_size)

    def one(file):
        start = time.time()
        done = run(*PYTHON, "-m", "unittest", f"tests.{file.stem}", cwd=REPO / "connectors", capture_output=True, text=True, encoding="utf-8", errors="replace")
        return file.stem, done, time.time() - start

    failed, count = [], 0
    with concurrent.futures.ThreadPoolExecutor(os.cpu_count()) as pool:
        for name, done, took in pool.map(one, files):
            ran = re.search(r"^Ran (\d+) test", done.stderr, re.M)
            count += int(ran[1]) if ran else 0
            print(f"{name}: {ran[0] if ran else 'nothing ran'} in {took:.1f} s, {done.stderr.strip().splitlines()[-1] if done.stderr.strip() else 'no answer'}")
            if done.returncode or not ran or ran[1] == "0":
                failed.append(f"== {name}\n{done.stdout}{done.stderr}")
    print(f"{count} tests in {len(files)} files.")
    if failed:
        sys.exit("\n".join(failed))


def main(args):
    # GitHub's Python sets this, and Cargo builds DuckDB again, for 20 minutes, when it isn't what it was.
    os.environ.pop("PKG_CONFIG_PATH", None)
    match args:
        case ["connectors"]:
            connectors()
        case ["share", which]:
            for name, part, parts, seconds in share(*map(int, which.split("/")), reach(changed())):
                print(f"{seconds:6.1f} s  {name}" + (f" (part {part + 1} of {parts})" if parts > 1 else ""))
        case ["prepare", which]:
            prepare(*map(int, which.split("/")))
        case ["prepare-image"]:
            # Everything in the image but the two programs, so only they are left to add once they're built.
            start({"toolchain": SETUP["toolchain"], "image": around("sepia:without-programs", None, None)})
        case ["image", tag]:
            image(tag)
        case ["rust", "all"]:
            rust(1, 1)
        case ["rust", which, *report]:
            rust(*map(int, which.split("/")), *report)
        case ["prove", folder, of]:
            prove(folder, int(of))
        case ["times", folder]:
            write_times(folder)
        case ["build"]:
            everything_built()
        case _:
            sys.exit(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
