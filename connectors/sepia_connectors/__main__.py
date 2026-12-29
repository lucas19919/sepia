"""Runs one connector operation, and prints one line of JSON.

Every connector speaks the same verbs (`base.VERBS`): `discover`, `read_changes`, `stream`, `watch`, `write`, `probe`
and `provision`. `check` and `read` are what they were called before, and still work: `check` is `probe`, and `read` is
a whole table's `read_changes`. `verbs` says which a connector speaks.

python -m sepia_connectors probe --connector postgres --dsn-env ERP_DSN
python -m sepia_connectors verbs --connector lake
python -m sepia_connectors read_changes --connector mail --dsn-env MAIL_DSN --profile connectors/mail.yaml --cursor 1:41 --after 2026-11-01
python -m sepia_connectors stream --connector lake --dsn-env LAKE_DSN --out file    # {"path": ...} on stdin
python -m sepia_connectors check --connector postgres --dsn-env ERP_DSN
python -m sepia_connectors discover --connector postgres --dsn-env ERP_DSN
python -m sepia_connectors read --connector postgres --dsn-env ERP_DSN --entity schema.table --out file.parquet
python -m sepia_connectors sample --connector postgres --dsn-env ERP_DSN --out-dir folder --limit 20000
python -m sepia_connectors write --connector stripe --dsn-env BILLING_DSN    # the request comes on stdin
python -m sepia_connectors read --connector rest --dsn-env SUPPLIER_DSN --profile connectors/supplier.yaml --entity api.messages --out f.parquet
python -m sepia_connectors read --connector files --dsn-env LISTS_DSN --entity files.prices --out f.parquet --track _file_modified
python -m sepia_connectors read --connector stripe --dsn-env BILLING_DSN --entity v1.customers --out f.parquet --track created --cursor '{...}'
python -m sepia_connectors write --connector mail --dsn-env MAIL_DSN --profile connectors/mail.yaml    # the message comes on stdin
python -m sepia_connectors write --connector webhook --dsn-env DELIVERY_DSN --profile connectors/delivery.yaml    # the call comes on stdin
python -m sepia_connectors stream --connector lake --dsn-env LAKE_DSN    # {"path": ...} on stdin; its text, as the document engine reads it
python -m sepia_connectors render --out file.pdf    # a document's template and what fills it on stdin (render.py)
python -m sepia_connectors serve       # one source's operations, a line each as {"args": [...], "input": "..."}, until stdin closes
"""

import argparse
import contextlib
import dataclasses
import importlib
import io
import json
import os
import sys
import urllib.parse
from pathlib import Path

from . import base
from .base import Connector

# Each connector's module and class. Only the one asked for is imported, so a write to Stripe or by mail doesn't wait
# for pyarrow, numpy and psycopg, which only reads need.
# `rest` is a system described by its own profile, so it needs `--profile`, and so does `mail`, whose messages are in it.
# `hubspot`, `mysql` and `mssql` read HubSpot's CRM, a MySQL database and a SQL Server one. `files` reads a folder,
# and takes a profile if the source has one. `lake` lists an S3-compatible bucket, and fetches one file only when
# Sepia's guard has let someone open it. `webhook` only calls an outside service, as its profile says.
CONNECTORS = {
    "postgres": ("postgres", "Postgres"),
    "stripe": ("stripe", "Stripe"),
    "salesforce": ("salesforce", "Salesforce"),
    "hubspot": ("hubspot", "HubSpot"),
    "mysql": ("mysql", "MySQL"),
    "mssql": ("mssql", "MSSQL"),
    "rest": ("rest", "Declared"),
    "mail": ("mail", "Mail"),
    "files": ("files", "Files"),
    "lake": ("lake", "Lake"),
    "webhook": ("webhook", "Webhook"),
    "restic": ("restic", "Restic"),
}
# Errors whose words are our own, so they hold no login, nothing a source or a server said, and no value from a file:
# each by its module and name.
OURS = (("base", "OwnError"), ("rest", "RestError"), ("mail", "MailError"), ("files", "FileError"), ("documents", "DocumentError"), ("scans", "ScanError"), ("lake", "LakeError"), ("webhook", "WebhookError"), ("restic", "ResticError"))


def _say(answer: dict, dsn_env: str | None = None):
    """Prints an operation's answer. A refresh token the system rotated while it ran goes with it, as `rotated`, for the
    worker to seal in the source's login and take out before anything reads the answer, whether the operation worked or
    not, because the old token may already have stopped working. A served process uses the new token from then on."""
    token = base.rotated()
    if token:
        answer = {**answer, "rotated": {"refresh_token": token}}
        if dsn_env and os.environ.get(dsn_env):
            os.environ[dsn_env] = with_refresh_token(os.environ[dsn_env], token)
    print(json.dumps(answer))


def with_refresh_token(login: str, token: str) -> str:
    """A login with its `refresh_token` replaced, and everything else as it was. The worker does the same in Rust."""
    head, mark, rest = login.partition("?")
    if not mark:
        return login
    query, hashmark, fragment = rest.partition("#")
    parts = [f"refresh_token={urllib.parse.quote(token, safe='-._~')}" if part.split("=", 1)[0] == "refresh_token" else part for part in query.split("&")]
    return f"{head}?{'&'.join(parts)}{hashmark}{fragment}"


def _class(module: str, name: str):
    return getattr(importlib.import_module(f".{module}", __package__), name)


def _ours(error: Exception) -> bool:
    """Whether an error is one of our own. A module that was never imported can't have raised one."""
    for module, name in OURS:
        loaded = sys.modules.get(f"{__package__}.{module}")
        if loaded is not None and isinstance(error, getattr(loaded, name)):
            return True
    return False


def _profile(path: str) -> dict:
    return _class("rest", "load_profile")(path)


def open_connector(name: str, dsn: str, timezone: str = "UTC", profile: str | None = None) -> Connector:
    if name not in CONNECTORS:
        raise ValueError(f"there's no connector called {name}")
    if name == "rest":
        if not profile:
            raise ValueError("the rest connector reads what it can do from the system's profile, and none was given")
        if timezone.upper() != "UTC":
            raise ValueError("the rest connector only reads UTC")
        return _class(*CONNECTORS[name])(dsn, _profile(profile))
    if name == "mail":
        if not profile:
            raise ValueError("the mail connector reads its messages from the system's profile, and none was given")
        scheme = dsn.split(":", 1)[0].lower()
        if scheme in ("jmap", "jmaps"):
            return _class("jmap", "Jmap")(dsn, _profile(profile))
        if scheme in ("gmail", "gmails"):
            return _class("gmail", "Gmail")(dsn, _profile(profile))
        if scheme in ("m365", "m365s"):
            return _class("m365", "M365")(dsn, _profile(profile))
        return _class(*CONNECTORS[name])(dsn, _profile(profile))
    if name == "postgres":
        return _class(*CONNECTORS[name])(dsn, timezone)
    if name == "webhook":
        return _class(*CONNECTORS[name])(dsn, _profile(profile) if profile else None)
    if name == "files":
        if timezone.upper() != "UTC":
            raise ValueError("the files connector only reads UTC")
        return _class(*CONNECTORS[name])(dsn, _profile(profile) if profile else None)
    if timezone.upper() != "UTC":
        raise ValueError(f"the {name} connector only reads UTC")
    if name == "lake":
        return _class(*CONNECTORS[name])(dsn, _profile(profile) if profile else None)
    return _class(*CONNECTORS[name])(dsn)


def stream(args, dsn: str) -> int:
    """Opens one file of a lake, for someone Sepia's guard has let through, and prints its text as the document engine
    reads it, never its bytes. With `--out`, its bytes go in that file too, for Sepia to stream. The path comes on stdin,
    because a file's path is the firm's data and a process's arguments can be read by anyone on the machine."""
    try:
        path = json.load(sys.stdin)["path"]
        connector = open_connector(args.connector, dsn, profile=args.profile)
        if "stream" not in type(connector).verbs():
            raise ValueError(f"the {args.connector} connector has no files to open")
        data, meta = connector.stream(path)
        if args.out:
            args.out.parent.mkdir(parents=True, exist_ok=True)
            args.out.write_bytes(data)
        from .documents import DocumentError, extract_bytes

        try:
            document = extract_bytes(data, meta["name"], meta["kind"], max_chars=args.max_chars, overlap=args.overlap)
            text = None
        except DocumentError as e:
            # A picture or an archive has no text to read; it can still be opened as it is.
            document, text = None, str(e)
        _say({"ok": True, "file": meta, "document": document, "no_text": text}, args.dsn_env)
        return 0
    except Exception as e:
        _say({"ok": False, "error": _without_login(e, dsn)}, args.dsn_env)
        return 1


def write(args) -> int:
    """Sends one write. Until the connector is asked, nothing can have gone anywhere, so a failure before that
    is a plain no. After that, a failure means it may have happened."""
    try:
        request = json.load(sys.stdin)
        connector = open_connector(args.connector, os.environ[args.dsn_env], profile=args.profile)
    except KeyError:
        print(json.dumps({"outcome": "rejected", "message": f"the environment variable {args.dsn_env} isn't set, so this wasn't sent"}))
        return 0
    except Exception as e:
        print(json.dumps({"outcome": "rejected", "message": f"this wasn't sent: {_safe(e)}"}))
        return 0
    try:
        _say(connector.write(request["operation"], request["params"], request["key"]), args.dsn_env)
    except Exception as e:
        _say({"outcome": "unsure", "message": _safe(e)}, args.dsn_env)
    return 0


def _safe(error: Exception) -> str:
    """What can go in a message people and agents read. Only our own errors are known to hold no login, and an
    error from a library can quote a header it was given."""
    return f"{type(error).__name__}: {error}" if _ours(error) else type(error).__name__


# The Postgres errors whose words are about the connection, the login, or the names in a query: which class each is by the
# first two characters of its code. Any other can quote a value from the table it was reading.
SAYS_NO_VALUE = ("08", "25", "28", "3D", "3F", "42", "53", "54", "57", "58")


def _without_login(error: Exception, dsn: str) -> str:
    """What a failed read can say. Our own errors hold no login and no value. A library's error can quote either, such as
    the text that wasn't a number, so only Postgres's are said, and only those that quote no value, without their detail.
    They can still quote a part of the login, such as the user and host of a refused connection, or a password it couldn't
    parse, so each part comes out, and if the login can't be taken apart, only the kind of error is said."""
    if _ours(error):
        return f"{type(error).__name__}: {error}"
    try:
        import psycopg
        from psycopg.conninfo import conninfo_to_dict

        code = error.sqlstate if isinstance(error, psycopg.Error) else None
        told = code[:2] in SAYS_NO_VALUE if code else isinstance(error, (psycopg.OperationalError, psycopg.InterfaceError))
        if not told:
            return type(error).__name__
        parts = {str(value) for value in conninfo_to_dict(dsn).values() if value is not None and str(value)}
    except Exception:
        return type(error).__name__
    text = (error.diag.message_primary if code else None) or str(error)
    for part in sorted(parts | {dsn}, key=len, reverse=True):
        text = text.replace(part, "…")
    return f"{type(error).__name__}: {text}"


def serve() -> int:
    """Answers one source's operations one after another, so the worker starts Python and imports its libraries once a
    source rather than once a call. Each line in is {"args": [...], "input": "..."}: the arguments the operation takes
    on its own, and what it would read on stdin, such as a write's request or the path of a file to stream. Each line
    out is {"code": its exit code, "out": what it printed, "err": what it wrote to stderr}, which is what its own process
    would have given. Each operation opens its connector afresh, as its own process would.

    While an operation goes on, a line may come before its answer: {} once it has got somewhere, {"at": a message} as it
    starts on one of a mailbox's, or {"at": null} once that's read (`base.still_going` and `base.reading`), and
    {"rotated": ...} with a new refresh token, as in the answer, in case it's ended before that.

    The login is only ever the environment variable the worker set for this process, which serves one source alone. A
    line that isn't a request ends the process, saying nothing, and the worker starts another."""
    answers = sys.stdout.buffer

    def say(what: dict):
        answers.write((json.dumps(what) + "\n").encode("utf-8"))
        answers.flush()

    for line in sys.stdin.buffer:
        try:
            request = json.loads(line.decode("utf-8")) if line.strip() else None
            if request is None:
                continue
            args, given = request["args"], request.get("input") or ""
            if not isinstance(args, list) or not all(isinstance(a, str) for a in args) or not isinstance(given, str):
                return 2
        except (ValueError, KeyError, TypeError):
            return 2
        printed, said = io.StringIO(), io.StringIO()
        stdin = sys.stdin
        sys.stdin = io.StringIO(given)
        base.telling(say)
        try:
            with contextlib.redirect_stdout(printed), contextlib.redirect_stderr(said):
                try:
                    code = main(args)
                except SystemExit as e:
                    # argparse stops this way on arguments it can't take, having said why on stderr.
                    code = e.code if isinstance(e.code, int) else (0 if e.code is None else 1)
                except Exception as e:
                    _say({"ok": False, "error": type(e).__name__})
                    code = 1
        finally:
            sys.stdin = stdin
        say({"code": code, "out": printed.getvalue(), "err": said.getvalue()})
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(prog="sepia_connectors")
    parser.add_argument(
        "operation",
        choices=["probe", "discover", "read_changes", "stream", "watch", "write", "provision", "verbs", "sample", "holds", "extract", "pages", "render", "check", "read"],
    )
    parser.add_argument("--connector")
    parser.add_argument("--dsn-env", help="the environment variable holding the login")
    parser.add_argument("--path", type=Path, help="for `extract`: local file path to parse into citation chunks, and for `pages`: the file whose scanned pages are drawn")
    parser.add_argument("--read-pages", type=Path, help="for `extract`: a JSON file of what was read on its scanned pages, by page number")
    parser.add_argument("--pages", help="for `pages`: which to draw, by number, separated by commas")
    parser.add_argument("--max-chars", type=int, default=900)
    parser.add_argument("--overlap", type=int, default=120)
    parser.add_argument("--entity")
    parser.add_argument("--out", type=Path, help="where a read writes its table, or a stream the file's bytes")
    parser.add_argument("--out-dir", type=Path)
    parser.add_argument("--limit", type=int)
    parser.add_argument("--timezone", default="UTC", help="the zone the source keeps its times in")
    parser.add_argument("--track", help="a column that grows whenever a row changes, to read changes by")
    parser.add_argument("--cursor", help="read only what changed since this cursor, which the connector gave after its last read")
    parser.add_argument("--after", help="for a mailbox's `read_changes` with no cursor: read messages from this day, YYYY-MM-DD")
    parser.add_argument("--profile", help="the system's profile, for a connector that reads what it can do from it")
    parser.add_argument("--only", help="for `sample`: only these entities, schema.name, as a JSON list, or separated by commas")
    parser.add_argument("--accounts", help="for a mailbox that reads several of a server's mailboxes: their addresses, separated by commas")
    parser.add_argument("--pass-over", help="for a mailbox: the messages earlier reads stopped on, as a JSON list of what `reading` said, each given as unreadable")
    args = parser.parse_args(argv)
    if args.operation == "render":
        if not args.out:
            print(json.dumps({"ok": False, "errors": [{"message": "--out is required for render", "fix": "Say where the document goes."}]}))
            return 1
        from .render import main as render

        return render(args.out)
    if args.operation == "extract":
        try:
            if not args.path:
                raise ValueError("--path is required for extract")
            from .documents import extract_file

            read = {int(page): text for page, text in json.loads(args.read_pages.read_text(encoding="utf-8")).items()} if args.read_pages else None
            print(json.dumps({"ok": True, **extract_file(args.path, max_chars=args.max_chars, overlap=args.overlap, read=read)}))
            return 0
        except Exception as e:
            print(json.dumps({"ok": False, "error": _safe(e)}))
            return 1
    if args.operation == "pages":
        try:
            if not args.path or not args.out_dir or not args.pages:
                raise ValueError("--path, --out-dir and --pages are required for pages")
            from .scans import draw

            print(json.dumps({"ok": True, **draw(args.path, args.out_dir, [int(n) for n in args.pages.split(",")])}))
            return 0
        except Exception as e:
            print(json.dumps({"ok": False, "error": _safe(e)}))
            return 1
    # The names each verb had before, which still work.
    args.operation = {"check": "probe"}.get(args.operation, args.operation)
    if args.operation == "verbs":
        if args.connector not in CONNECTORS:
            print(json.dumps({"ok": False, "error": f"there's no connector called {args.connector}"}))
            return 1
        print(json.dumps({"ok": True, "verbs": _class(*CONNECTORS[args.connector]).verbs()}))
        return 0
    if not args.connector or not args.dsn_env:
        print(json.dumps({"ok": False, "error": "--connector and --dsn-env are required"}))
        return 1
    if args.operation == "write":
        return write(args)
    try:
        dsn = os.environ[args.dsn_env]
    except KeyError:
        print(json.dumps({"ok": False, "error": f"the environment variable {args.dsn_env} isn't set"}))
        return 1
    if args.operation == "stream":
        return stream(args, dsn)
    try:
        connector = open_connector(args.connector, dsn, args.timezone, args.profile)
        if args.accounts is not None and hasattr(connector, "accounts"):
            connector.accounts = [a.strip() for a in args.accounts.split(",") if a.strip()]
        if args.pass_over and hasattr(connector, "pass_over"):
            connector.pass_over = set(json.loads(args.pass_over))
        if args.operation == "probe":
            result = connector.probe(say=lambda e: _without_login(e, dsn))
            if not result.get("ok"):
                _say(result, args.dsn_env)
                return 1
        elif args.operation == "discover":
            result = {"ok": True, "entities": [dataclasses.asdict(e) for e in connector.discover()]}
        elif args.operation == "watch":
            result = {"ok": True, **connector.watch(args.cursor)}
        elif args.operation == "provision":
            result = {"ok": True, **connector.provision(json.load(sys.stdin) if not sys.stdin.isatty() else {})}
        elif args.operation == "read_changes" and not args.entity:
            # A mailbox's messages past a place, given back inline.
            if not hasattr(connector, "inbox"):
                raise ValueError(f"the {args.connector} connector has no messages to read")
            result = {"ok": True, **connector.read_changes(None, None, None, None, args.cursor, after=args.after)}
        elif args.operation == "sample":
            args.out_dir.mkdir(parents=True, exist_ok=True)
            only = None
            if args.only:
                # A table's name may hold a comma, so the worker gives them as a JSON list.
                listed = json.loads(args.only) if args.only.startswith("[") else args.only.split(",")
                only = {name.strip() for name in listed if name.strip()}
            result = {"ok": True, "entities": connector.sample(args.out_dir, args.limit, only)}
        elif args.operation == "holds":
            # On stdin, because these are values from a source, and a command line can be read by others.
            found = []
            for ask in json.load(sys.stdin):
                base.still_going()
                try:
                    found.append(connector.holds(ask["schema"], ask["name"], ask["column"], [str(v) for v in ask["values"]]))
                except Exception:  # A column that can't be looked up says nothing, and the others still do.
                    found.append(None)
            result = {"ok": True, "found": found}
        else:
            schema, name = args.entity.split(".", 1)
            cursor = args.cursor
            if cursor and not args.track:
                raise ValueError("a read from a cursor needs --track, the column its binding reads changes by")
            if args.track:
                # By what changed since the cursor, or whole with none, or whole again when it has expired.
                changes = connector.read_changes(schema, name, args.out, args.track, cursor)
                result = {"ok": True, "rows": changes.rows, "cursor": changes.cursor, "high_water": changes.cursor, "whole": changes.whole, "expired": changes.expired}
            else:
                result = {"ok": True, "rows": connector.read(schema, name, args.out)}
    except Exception as e:  # The worker decides what to do, so every failure has to reach it as JSON.
        _say({"ok": False, "error": _without_login(e, dsn)}, args.dsn_env)
        return 1
    _say(result, args.dsn_env)
    return 0


def _end(code: int):
    """Ends the process at once, now its answer is out. On Python's own way out, Arrow waits for its threads, and one that
    lets go of a CSV just then waits for Python, which no longer answers it, so the process would never end."""
    sys.stdout.flush()
    sys.stderr.flush()
    os._exit(code)


if __name__ == "__main__":
    _end(serve() if sys.argv[1:] == ["serve"] else main())
